// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Private Wi-Fi observations and time-bounded Host projections.
use super::*;
use crate::network_platform::{self, Capability, Scan, ScanStatus};
use std::time::Instant;

#[derive(Default)]
pub(crate) struct State {
    pub(super) capability: Capability,
    scan: Option<Scan>,
    detecting: bool,
    progress: Option<(Value, Option<Instant>)>,
    pub(super) last_result: Value,
}

impl State {
    pub(super) fn same_ssid(&self, now: Instant) -> Value {
        self.scan
            .as_ref()
            .map(|s| {
                json!({
                    "source": s.source, "status":s.status, "ap_count":self.ap_count(),
                    "strongest_band":s.strongest_band,"current_band":s.current_band,
                    "age_ms":now.saturating_duration_since(s.observed_at).as_millis() as u64
                })
            })
            .unwrap_or(Value::Null)
    }
    pub(super) fn ap_count(&self) -> Option<u16> {
        self.scan
            .as_ref()
            .filter(|s| s.status == ScanStatus::Ok)
            .and_then(|s| s.ap_count)
    }
    pub(super) fn progress(&self, now: Instant) -> Value {
        self.progress
            .as_ref()
            .filter(|(_, expires)| expires.is_none_or(|end| end > now))
            .map(|(v, _)| v.clone())
            .unwrap_or(Value::Null)
    }
    pub(super) fn set_progress(&mut self, value: Value) {
        let expires = (value["phase"] == "done").then(|| Instant::now() + Duration::from_secs(60));
        if expires.is_some() {
            self.last_result = value["result"].clone();
        }
        self.progress = Some((value, expires));
    }
    pub(super) fn expire(&mut self, now: Instant) -> bool {
        if self
            .progress
            .as_ref()
            .and_then(|(_, end)| *end)
            .is_some_and(|end| end <= now)
        {
            self.progress = None;
            true
        } else {
            false
        }
    }
}

fn begin() -> Result<(), ApiError> {
    with_app(|app| {
        let state = &mut app.native().network.wifi;
        if state.detecting {
            return Err(ApiError::new(
                409,
                "network_detect_busy",
                "Wi-Fi detection in progress",
            ));
        }
        state.detecting = true;
        Ok(())
    })
}

fn finish(scan: Option<Scan>) {
    let capability = network_platform::wifi().map(|platform| platform.capability());
    let _ = with_app(|app| {
        let session = app.native();
        let wifi = &mut session.network.wifi;
        wifi.detecting = false;
        if let Some(scan) = scan {
            if let Some(capability) = capability {
                wifi.capability = capability;
            }
            wifi.scan = Some(scan);
            session.cast.update_discovery_hint(wifi.ap_count());
            session.revision += 1;
        }
        Ok(())
    });
}

pub(super) fn detect(context: &HostContext) -> Result<Value, ApiError> {
    let platform = network_platform::wifi().ok_or_else(|| {
        ApiError::new(
            501,
            "network_switch_unsupported",
            "Wi-Fi detection unavailable",
        )
    })?;
    begin()?;
    if context
        .spawn("same-ssid-detection", move || {
            finish(Some(
                platform.detect(Instant::now() + Duration::from_secs(10)),
            ));
        })
        .is_err()
    {
        finish(None);
        return Err(ApiError::new(503, "stopped", "Host stopped"));
    }
    Ok(json!({"accepted":true}))
}

pub(super) fn detect_for_discovery(deadline: Instant) -> bool {
    if let Some(platform) = network_platform::wifi()
        && begin().is_ok()
    {
        let scan = platform.detect(deadline);
        let fresh = scan.status == ScanStatus::Ok && scan.ap_count.is_some_and(|n| n >= 2);
        finish(Some(scan));
        return fresh;
    }
    false
}
