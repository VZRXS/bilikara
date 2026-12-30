// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a song that does not make way for the next one leaves in the
//! diagnostics. It only watches: nothing here ends a song or keeps it.
use super::*;
use diagnostics::{ClockLost, Overdue, TakenOver};

/// Longer than every rule for the end of a song takes. The polls that are kept
/// reach back half a minute, and people export much later.
const OVERDUE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Unfinished {
    other: bool,
    lost: bool,
    /// The song reached its last seconds, by the position that is shown.
    since: Option<Instant>,
    told: bool,
    check: Option<EndCheck>,
}

/// One poll, after every decision about it.
pub(super) struct Seen {
    pub at: Instant,
    pub state: Option<TransportState>,
    /// Nobody holds the song back, and it is where it was sent to.
    pub running: bool,
    pub position: f64,
    pub end: f64,
    /// What the receiver said itself, in song time.
    pub reading: Option<f64>,
    /// Good enough to judge the end by.
    pub trusted: bool,
    pub position_error: Option<&'static str>,
    pub delivery_complete: bool,
}

impl Unfinished {
    /// Another player's media, or ours. Kept from the moment it changed. An
    /// answer that names neither changes nothing.
    pub(super) fn track(
        &mut self,
        trace: &SessionTrace,
        output: u64,
        ours: bool,
        place: Option<&'static str>,
        state: Option<TransportState>,
        to_end: f64,
    ) {
        let Some(place) = place else {
            self.other &= !ours;
            return;
        };
        if !std::mem::replace(&mut self.other, true) {
            trace.taken_over(output, TakenOver::new(state, to_end, place));
        }
    }

    /// The time since the start says no more where the song is.
    pub(super) fn clock(
        &mut self,
        trace: &SessionTrace,
        output: u64,
        lost: bool,
        state: Option<TransportState>,
        position: f64,
    ) {
        if lost && !self.lost {
            trace.clock_lost(output, ClockLost::new(state, position));
        }
        self.lost = lost;
    }

    pub(super) fn rejected(&mut self, check: EndCheck) {
        self.check = Some(check);
    }

    pub(super) fn poll(&mut self, trace: &SessionTrace, output: u64, seen: Seen) {
        // Somebody may also have gone back with the receiver's own remote control.
        let there = seen.end > 0.0 && seen.position >= seen.end - END_GRACE_MAX;
        if !seen.running || !there {
            self.since = None;
            self.check = None;
            return;
        }
        let since = *self.since.get_or_insert(seen.at);
        let over = seen.at.saturating_duration_since(since) >= OVERDUE;
        if over && !std::mem::replace(&mut self.told, true) {
            trace.overdue(
                output,
                Overdue::new(
                    seen.state,
                    seen.reading.map(|p| seen.end - p),
                    seen.trusted,
                    seen.position_error,
                    seen.delivery_complete,
                    !self.lost,
                    self.check,
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output() -> (SessionTrace, u64) {
        let trace = SessionTrace::new(platform(), diagnostics::TargetKind::Generic, "1", "1");
        let renderer = crate::dlna::session_fixture::renderer(
            "http://127.0.0.1:12345/description",
            "<root><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><UDN>uuid:cast-fixture</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/av</controlURL></service></serviceList></device></root>",
        );
        let trace = trace.unwrap();
        let config = OutputConfig {
            cell: None,
            reason: diagnostics::DeliveryReason::Manual,
            mode: diagnostics::Mode::Live,
            mime: diagnostics::Mime::Ts,
            preflight: Default::default(),
        };
        let id = trace.begin_output(&renderer.context, config);
        (trace, id)
    }
    fn kept(trace: &SessionTrace, fact: &str) -> Value {
        trace.report().diagnostics()["cast"]["recent_outputs"][0][fact].clone()
    }

    #[test]
    fn a_takeover_keeps_its_first_moment_until_our_media_is_back() {
        let ((trace, id), mut watch) = (output(), Unfinished::default());
        let playing = Some(TransportState::Playing);
        watch.track(&trace, id, false, Some("internet"), playing, 90.0);
        // One question was refused, or the answer named nothing.
        watch.track(&trace, id, false, None, None, 60.0);
        watch.track(&trace, id, false, Some("internet"), playing, 50.0);
        assert_eq!(kept(&trace, "taken_over")["seconds_to_end"], 90.0);
        watch.track(&trace, id, true, None, playing, 40.0);
        watch.track(&trace, id, false, Some("receiver"), playing, 30.0);
        assert_eq!(kept(&trace, "taken_over")["seconds_to_end"], 30.0);
        assert_eq!(kept(&trace, "taken_over")["place"], "receiver");
    }

    #[test]
    fn a_song_that_went_back_from_its_end_is_not_overdue() {
        let ((trace, id), mut watch) = (output(), Unfinished::default());
        let start = Instant::now();
        let mut poll = |seconds: u64, position: f64| {
            let seen = Seen {
                at: start + Duration::from_secs(seconds),
                state: Some(TransportState::Playing),
                running: true,
                position,
                end: 200.0,
                reading: Some(position),
                trusted: true,
                position_error: None,
                delivery_complete: true,
            };
            watch.poll(&trace, id, seen);
            kept(&trace, "overdue")
        };
        assert_eq!(poll(0, 196.0), Value::Null);
        for seconds in [10, 20, 60] {
            assert_eq!(poll(seconds, seconds as f64), Value::Null);
        }
        assert_eq!(poll(100, 195.0), Value::Null);
        assert_eq!(poll(114, 200.0), Value::Null);
        assert_eq!(poll(115, 200.0)["seconds_to_end"], 0.0);
    }
}
