// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Local application payload telemetry. Only the Host preference enables the I/O taps.
//! Sampling piggybacks on receiver health reads and on Host requests; no worker or probe socket.
use super::*;
use std::{collections::VecDeque, sync::Mutex, time::Instant};

pub(crate) use Direction::*;
#[derive(Clone, Copy)]
pub(crate) enum Direction {
    RemoteUp,
    RemoteDown,
    CastUp,
    CastDown,
    Download,
}

const WINDOW: usize = 10;
const MIN_SAMPLES: usize = 3;
// A LAN control reply taking 250 ms is perceptible. Require a slow median or
// repeated missed replies (at least two and >=20%) to avoid a one-off warning.
const SLOW_MS: u64 = 250;
const LOSS_PERCENT: usize = 20;
const STALE: Duration = Duration::from_secs(45);

#[derive(Default)]
struct Probe {
    operation: u64,
    at: Option<Instant>,
    samples: VecDeque<Option<u64>>,
}
impl Probe {
    fn observe(
        &mut self,
        operation: u64,
        stage: Option<&crate::dlna::StageResult>,
        timed_out: bool,
    ) {
        // A SOAP fault still proves a round trip. A cancelled/preempted read
        // never enters the window. Count only a deadline expiry as a lost reply.
        let rtt = match stage {
            Some(stage)
                if stage.http_status.is_some()
                    && !stage
                        .result
                        .as_ref()
                        .is_err_and(|e| e.is_network() || e.is_cancelled()) =>
            {
                Some(stage.elapsed.as_millis() as u64)
            }
            Some(stage)
                if stage
                    .result
                    .as_ref()
                    .is_err_and(|e| e.code == crate::dlna::ErrorCode::Timeout) =>
            {
                None
            }
            None if timed_out => None,
            _ => return,
        };
        self.push(operation, rtt, Instant::now());
    }

    fn push(&mut self, operation: u64, rtt: Option<u64>, now: Instant) {
        if self.operation != operation || self.at.is_some_and(|at| now.duration_since(at) > STALE) {
            self.samples.clear();
        }
        self.operation = operation;
        self.at = Some(now);
        if self.samples.len() == WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(rtt);
    }

    fn view(&self, operation: u64, now: Instant) -> Value {
        if self.operation != operation || !self.at.is_some_and(|at| now.duration_since(at) <= STALE)
        {
            return Value::Null;
        }
        let mut rtts: Vec<_> = self.samples.iter().flatten().copied().collect();
        rtts.sort_unstable();
        let count = self.samples.len();
        let lost = count - rtts.len();
        let loss = lost * 100 / count;
        let median = rtts.get(rtts.len() / 2).map(|upper| {
            let lower = rtts[(rtts.len() - 1) / 2];
            lower + (upper - lower) / 2
        });
        json!({"rtt_ms":median, "loss_percent":loss, "lost":lost, "samples":count,
            "poor":count >= MIN_SAMPLES && (median.is_some_and(|ms| ms >= SLOW_MS) ||
                (lost >= 2 && loss >= LOSS_PERCENT))})
    }
}

struct Sample {
    bytes: [u64; 5],
    rates: Option<[u64; 5]>,
    since: Instant,
    probe: Probe,
    lan_rtt: Option<(Instant, u64)>,
}
impl Sample {
    fn new(now: Instant) -> Self {
        Self {
            bytes: [0; 5],
            rates: None,
            since: now,
            probe: Probe::default(),
            lan_rtt: None,
        }
    }
    fn add(&mut self, direction: Direction, bytes: u64) {
        let total = &mut self.bytes[direction as usize];
        *total = total.saturating_add(bytes);
    }

    fn rates(&mut self, now: Instant) -> Option<[u64; 5]> {
        let interval = now.duration_since(self.since);
        if interval >= Duration::from_secs(1) {
            self.rates = Some(
                self.bytes
                    .map(|bytes| (bytes as f64 / interval.as_secs_f64()).round() as u64),
            );
            self.bytes = [0; 5];
            self.since = now;
        }
        self.rates
    }
}

// A process-wide NativeHost owns this tap just as it owns the cache workers.
// Disabled paths do one atomic load, with no clock, locks, allocation or timers.
struct Tap {
    on: AtomicBool,
    sample: Mutex<Option<Sample>>,
}
static TAP: Tap = Tap {
    on: AtomicBool::new(false),
    sample: Mutex::new(None),
};
impl Tap {
    fn with(&self, f: impl FnOnce(&mut Sample)) {
        if self.on.load(Ordering::Acquire)
            && let Some(s) = self
                .sample
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
        {
            f(s);
        }
    }
    fn enable(&self, enabled: bool) {
        let mut sample = self.sample.lock().unwrap_or_else(|e| e.into_inner());
        *sample = enabled.then(|| Sample::new(Instant::now()));
        self.on.store(enabled, Ordering::Release);
    }
}
pub(crate) fn enabled() -> bool {
    TAP.on.load(Ordering::Acquire)
}
pub(super) fn configure(enabled: bool) {
    TAP.enable(enabled);
}
pub(crate) fn add(direction: Direction, bytes: u64) {
    TAP.with(|s| s.add(direction, bytes));
}
pub(super) fn observe(operation: u64, stage: Option<&crate::dlna::StageResult>, timed_out: bool) {
    TAP.with(|s| {
        s.probe.observe(operation, stage, timed_out);
    });
}
// An active LAN ear listener times its existing clock read and sends the
// elapsed milliseconds in the next request. Ordinary SSE has no round trip.
pub(super) fn lan_reply(ms: u64) {
    TAP.with(|s| s.lan_rtt = Some((Instant::now(), ms)));
}
pub(super) fn read(session: &crate::app_state::native_session::NativeSession) -> Value {
    let mut view = Value::Null;
    TAP.with(|s| {
        let now = Instant::now();
        let rates = s.rates(now);
        let rate = |direction: Direction| rates.map(|r| r[direction as usize]);
        let download = matches!(session.cache_policy.download_source.as_str(), "native" | "downkyi")
            .then(|| rate(Download)).flatten();
        view = json!({
            "remote_up": rate(RemoteUp), "remote_down": rate(RemoteDown),
            "cast_up": rate(CastUp), "cast_down": rate(CastDown),
            "download": download,
            "lan_rtt_ms": s.lan_rtt.filter(|(at,_)| now.duration_since(*at) <= Duration::from_secs(90)).map(|(_,ms)| ms),
            "receiver":s.probe.view(session.cast.operation, now)
        });
    });
    view
}
/// The WebView owns the DataChannel socket. It submits only the byte deltas
/// of successful sends and received frames since its previous local read.
pub(super) fn channel(identity: &Identity, body: &Value) -> Result<Value, ApiError> {
    with_app(|app| {
        app.native_authorize(identity, true)?;
        let bytes = |key: &str| {
            body[key]
                .as_u64()
                .filter(|n| *n <= (1u64 << 48))
                .ok_or_else(|| ApiError::invalid("Invalid DataChannel byte count"))
        };
        let (up, down) = (bytes("up")?, bytes("down")?);
        if app.native().network_diagnostics {
            add(RemoteUp, up);
            add(RemoteDown, down);
        }
        Ok(read(app.native()))
    })
}

pub(super) fn change(
    context: &HostContext,
    identity: &Identity,
    body: &Value,
) -> Result<Value, ApiError> {
    with_app(|app| {
        app.native_authorize(identity, true)?;
        let enabled = body["enabled"]
            .as_bool()
            .ok_or_else(|| ApiError::invalid("enabled must be a boolean"))?;
        let s = app.native();
        if enabled != s.network_diagnostics {
            preferences::save(
                &context.directory,
                &s.cache_policy,
                s.ui_language,
                s.cast.auto_discovery,
                enabled,
                &s.user_sync_base_url,
            )?;
            s.network_diagnostics = enabled;
            configure(enabled);
            s.revision += 1;
        }
        app.native_snapshot(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_tap_does_no_work_and_discards_old_samples() {
        let tap = Tap {
            on: AtomicBool::new(false),
            sample: Mutex::new(None),
        };
        tap.with(|_| panic!("disabled"));
        tap.enable(true);
        tap.with(|s| {
            s.add(RemoteUp, 20);
            s.add(RemoteUp, 10);
            s.add(RemoteDown, 90);
            s.add(CastUp, 60);
            s.add(CastDown, 3);
            s.add(Download, 9);
            assert_eq!(s.rates(s.since + Duration::from_millis(500)), None);
            let at = s.since + Duration::from_secs(3);
            assert_eq!(s.rates(at), Some([10, 30, 20, 1, 3]));
            assert_eq!(s.rates(at), Some([10, 30, 20, 1, 3]));
            assert_eq!(s.rates(at + Duration::from_secs(1)), Some([0; 5]));
        });
        tap.enable(false);
        tap.with(|_| panic!("disabled"));
        tap.enable(true);
        tap.with(|s| assert_eq!(s.rates, None));
    }
    #[test]
    fn completed_soap_faults_are_replies_but_timeouts_and_cancelled_polls_are_distinct() {
        use crate::dlna::{
            Disposition, DlnaError, ErrorCode, Stage, StageResult, dlna_policy::SoapAction,
        };
        let mut probe = Probe::default();
        let error = |code| Err(DlnaError::new(code));
        let mut stage = StageResult {
            stage: Stage::Action(SoapAction::GetTransportInfo),
            elapsed: Duration::from_millis(13),
            attempt: 1,
            http_status: Some(500),
            result: error(ErrorCode::HttpStatus),
            disposition: Disposition::Applied,
            nonconforming_body: None,
            context: None,
        };
        probe.observe(1, Some(&stage), false);
        stage.result = error(ErrorCode::Cancelled);
        probe.observe(1, Some(&stage), false);
        probe.observe(1, None, false);
        stage.result = error(ErrorCode::Timeout);
        probe.observe(1, Some(&stage), false);
        probe.observe(1, None, true);
        let view = probe.view(1, Instant::now());
        assert_eq!(view["samples"], 3);
        assert_eq!(view["lost"], 2);
        assert_eq!(view["rtt_ms"], 13);
        assert_eq!(view["poor"], true);
    }
    #[test]
    fn receiver_window_requires_repeated_evidence_and_expires() {
        let now = Instant::now();
        let mut probe = Probe::default();
        for rtt in [Some(10), Some(11), None] {
            probe.push(1, rtt, now);
        }
        assert_eq!(probe.view(1, now)["poor"], false);
        probe.push(1, None, now);
        assert_eq!(probe.view(1, now)["loss_percent"], 50);
        assert_eq!(probe.view(1, now)["poor"], true);
        for _ in 0..WINDOW {
            probe.push(1, Some(SLOW_MS), now);
        }
        assert_eq!(probe.view(1, now)["loss_percent"], 0);
        assert_eq!(probe.view(1, now)["poor"], true);
        assert!(probe.view(2, now).is_null());
        assert!(
            probe
                .view(1, now + STALE + Duration::from_secs(1))
                .is_null()
        );
        probe.push(2, Some(12), now);
        assert_eq!(probe.view(2, now)["samples"], 1);
    }
}
