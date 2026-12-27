// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::network_platform::{self, Association, Candidate, Capability, SwitchError};
use std::time::Instant;
#[cfg(test)]
mod tests;

const SEARCH_BUDGET: Duration = Duration::from_secs(180);
const CONNECT: Duration = Duration::from_secs(15);
const IP: Duration = Duration::from_secs(10);
const SEARCH: Duration = Duration::from_secs(15);

pub(super) fn outcome(
    cancelled: bool,
    complete: bool,
    renderer: bool,
    gated: bool,
) -> &'static str {
    if cancelled {
        "cancelled"
    } else if !complete {
        "failed"
    } else if renderer {
        "found"
    } else if gated {
        "gated_only"
    } else {
        "empty"
    }
}

fn candidates(mut entries: Vec<Candidate>, original: [u8; 6]) -> Vec<[u8; 6]> {
    entries.sort_unstable_by_key(|ap| (std::cmp::Reverse(ap.rssi_dbm), ap.bssid));
    let mut visited =
        std::collections::BTreeSet::from([network_platform::physical_ap_key(original)]);
    entries
        .into_iter()
        .filter(|ap| visited.insert(network_platform::physical_ap_key(ap.bssid)))
        .take(4)
        .map(|ap| ap.bssid)
        .collect()
}

trait Search {
    fn now(&self) -> Instant;
    fn progress(
        &self,
        phase: &str,
        attempt: usize,
        total: usize,
        result: Option<&str>,
        error: Option<SwitchError>,
    );
    fn connect(
        &mut self,
        bssid: [u8; 6],
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<(), SwitchError>;
    async fn find(&mut self, deadline: Instant, cancel: &CancellationToken) -> bool;
}

async fn run(
    service: &mut impl Search,
    original: [u8; 6],
    aps: &[[u8; 6]],
    deadline: Instant,
    cancel: &CancellationToken,
) {
    let total = aps.len();
    let mut attempt = 0;
    let mut last_error = None;
    for &ap in aps {
        // Reserve the last connection window for returning to the original AP.
        let attempts_end = deadline - CONNECT;
        if cancel.is_cancelled() || service.now() >= attempts_end {
            break;
        }
        attempt += 1;
        service.progress("connecting", attempt, total, None, None);
        match service.connect(ap, (service.now() + CONNECT).min(attempts_end), cancel) {
            Ok(()) => {
                if !cancel.is_cancelled() {
                    service.progress("searching", attempt, total, None, None);
                    if service.find(attempts_end, cancel).await && !cancel.is_cancelled() {
                        service.progress("done", attempt, total, Some("found"), None);
                        return;
                    }
                }
            }
            Err(e) => {
                last_error = Some(e);
                if matches!(
                    e,
                    SwitchError::Permission | SwitchError::Unsupported | SwitchError::LocationOff
                ) {
                    break;
                }
            }
        }
    }
    let mut result = if cancel.is_cancelled() {
        "cancelled"
    } else if attempt == 0 {
        "failed"
    } else {
        "restored"
    };
    if attempt > 0 {
        service.progress("restoring", attempt, total, None, None);
        if let Err(e) = service.connect(
            original,
            (service.now() + CONNECT).min(deadline),
            &CancellationToken::new(),
        ) {
            last_error = Some(e);
            result = "restore_failed";
        }
    }
    service.progress("done", attempt, total, Some(result), last_error);
}

fn publish(
    phase: &str,
    attempt: usize,
    total: usize,
    result: Option<&str>,
    error: Option<SwitchError>,
) {
    let _ = with_app(|app| {
        app.native().network.wifi.set_progress(json!({"phase":phase,"attempt":attempt,"total":total,"result":result,"error":error.map(SwitchError::code)}));
        app.native().revision += 1;
        Ok(())
    });
}

struct Live<'a> {
    association: Box<dyn Association>,
    context: &'a HostContext,
    id: u64,
    trace: &'a SessionTrace,
    connection: u64,
    generation: u64,
}

impl Search for Live<'_> {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn progress(
        &self,
        phase: &str,
        attempt: usize,
        total: usize,
        result: Option<&str>,
        error: Option<SwitchError>,
    ) {
        publish(phase, attempt, total, result, error);
    }
    fn connect(
        &mut self,
        bssid: [u8; 6],
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<(), SwitchError> {
        self.generation = self.context.subscribe_network().borrow().generation;
        tokio::task::block_in_place(|| self.association.connect(bssid, deadline, cancel))
    }
    async fn find(&mut self, deadline: Instant, cancel: &CancellationToken) -> bool {
        let mut network = self.context.subscribe_network();
        let ip_end = deadline.min(Instant::now() + IP);
        loop {
            if cancel.is_cancelled() || Instant::now() >= ip_end {
                return false;
            }
            let change = *network.borrow_and_update();
            if change.generation > self.generation
                && change.lan_available
                && change.last_reason != network::RefreshReason::Manual
            {
                break;
            }
            tokio::select! {
                _ = cancel.cancelled() => return false,
                _ = network.changed()=>{},
                _ = tokio::time::sleep(Duration::from_millis(250))=>{}
            }
        }
        if tokio::task::block_in_place(|| {
            network::refresh_now(self.context, network::RefreshReason::Switch)
        })
        .is_err()
        {
            return false;
        }
        let mut gated = Vec::new();
        let result = crate::dlna::discovery::discover_for(
            SEARCH.min(deadline.saturating_duration_since(Instant::now())),
            cancel,
            |event| {
                self.trace.discovery(self.connection, &event);
                if let crate::dlna::discovery::DiscoveryUpdate::AuthorizationRequired(rows) = event
                {
                    gated = rows;
                }
            },
        )
        .await;
        let Ok(renderers) = result.result else {
            return false;
        };
        if cancel.is_cancelled() || (renderers.is_empty() && gated.is_empty()) {
            return false;
        }
        with_app(|app| {
            let state = &mut app.native().cast;
            if state.operation != self.id {
                return Ok(false);
            }
            state.discovery_outcome = Some(outcome(
                false,
                true,
                !renderers.is_empty(),
                !gated.is_empty(),
            ));
            state.discovery_hint = None;
            renderers.iter().for_each(|r| state.meet(r));
            state.renderers = renderers;
            state.authorization_required = gated;
            app.native().revision += 1;
            Ok(true)
        })
        .unwrap_or(false)
    }
}

pub(super) async fn on_empty(
    context: &HostContext,
    id: u64,
    cancel: &CancellationToken,
    trace: &SessionTrace,
    connection: u64,
) {
    let Some(platform) = network_platform::wifi() else {
        return;
    };
    let deadline = Instant::now() + SEARCH_BUDGET;
    if !tokio::task::block_in_place(|| network_switch::detect_for_discovery(Instant::now() + IP)) {
        return;
    }
    let enabled = with_app(|app| {
        let s = app.native();
        Ok(s.cast.operation == id
            && s.cast.phase == Phase::Discovering
            && !s.cast.connected
            && s.cast.reconnect.is_none()
            && s.network.preferences.auto_switch_same_ssid
            && s.network.wifi.capability == Capability::Supported
            && s.network.wifi.ap_count().is_some_and(|n| n >= 2))
    })
    .unwrap_or(false);
    if !enabled || cancel.is_cancelled() {
        return;
    }
    publish("scanning", 0, 0, None, None);
    match tokio::task::block_in_place(|| platform.association(Instant::now() + IP)) {
        Ok(association) => {
            let original = association.original();
            let aps = candidates(association.candidates(), original);
            let mut service = Live {
                association,
                context,
                id,
                trace,
                connection,
                generation: 0,
            };
            run(&mut service, original, &aps, deadline, cancel).await;
        }
        Err(e) => publish(
            "done",
            0,
            0,
            Some(if cancel.is_cancelled() {
                "cancelled"
            } else {
                "failed"
            }),
            Some(e),
        ),
    }
}
