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
    /// Another player's media, or ours. Kept from the moment it changed.
    pub(super) fn track(
        &mut self,
        trace: &SessionTrace,
        output: u64,
        place: Option<&'static str>,
        state: Option<TransportState>,
        to_end: f64,
    ) {
        let Some(place) = place else {
            self.other = false;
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
        if !seen.running {
            self.since = None;
            self.check = None;
            return;
        }
        if self.since.is_none() && seen.end > 0.0 && seen.position >= seen.end - END_GRACE_MAX {
            self.since = Some(seen.at);
        }
        let over = self
            .since
            .is_some_and(|since| seen.at.saturating_duration_since(since) >= OVERDUE);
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
