// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A receiver that waits for more after the last picture of a song.
//!
//! A live stream names no length. Some receivers take its end for a slow
//! network and say TRANSITIONING for ever, or STOPPED later with a clock at
//! zero. This keeps whether the receiver played its way into the last seconds
//! and has stood still there since. The monitor adds what the Host sent.
use super::*;

#[derive(Default)]
pub(super) struct TailWait {
    last: Option<(f64, Instant)>,
    /// It came to `last` by playing. A seek or a reconnect that starts there
    /// and loads for long looks the same otherwise.
    played: bool,
    waiting: bool,
    still: TailRun,
}

impl TailWait {
    /// One reply. `position` is a settled reading of its own in song time.
    pub(super) fn observe(
        &mut self,
        state: Option<TransportState>,
        position: Option<f64>,
        end: &EndDuration,
        at: Instant,
    ) {
        let waiting = match state {
            None => return, // No answer: the age of the last one decides.
            Some(TransportState::Playing) => false,
            Some(TransportState::Transitioning) if self.last.is_some() => true,
            Some(_) => return *self = Self::default(),
        };
        let Some(position) = position else {
            return *self = Self::default();
        };
        self.played = self.last.is_some_and(|(old, seen)| {
            let moved = position - old;
            // Whole seconds and a late reply, as for an ordinary end.
            let most = at.saturating_duration_since(seen).as_secs_f64() + 2.0;
            recent_end_sample(at, seen)
                && (moved > 0.0 && moved <= most || moved == 0.0 && self.played)
        });
        self.last = Some((position, at));
        self.waiting = waiting;
        let there = self.played && end.in_tail(position);
        self.still.observe(there.then_some(position), at);
    }

    /// It waits in the last seconds.
    pub(super) fn there(&self) -> bool {
        self.waiting && self.still.count > 0
    }

    /// Long enough to be the end and no pause in the network.
    pub(super) fn over(&self, now: Instant) -> bool {
        self.there() && self.still.frozen(now)
    }

    /// Its next answer, given by `now`, was a stop.
    pub(super) fn gave_up(&self, now: Instant) -> bool {
        self.there() && self.still.recent(now).is_some()
    }
}

/// Whether everything from the last seconds on was sent. A receiver that
/// jumped never asks for what it skipped, so a file is often not complete.
pub(super) fn rest_sent(sent_from: Option<f64>, origin: f64, end: f64) -> bool {
    end > origin
        && sent_from
            .is_some_and(|from| from <= ((end - END_GRACE_MAX - origin) / (end - origin)).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use TransportState::{Paused, Playing, Stopped, Transitioning, Unknown};

    const END: f64 = 200.0;

    fn after(replies: &[(f64, TransportState, Option<f64>)]) -> (TailWait, Instant) {
        let began = Instant::now();
        let end = EndDuration::select(END, None);
        let mut wait = TailWait::default();
        let mut now = began;
        for &(at, state, position) in replies {
            now = began + Duration::from_secs_f64(at);
            wait.observe(Some(state), position, &end, now);
        }
        (wait, now)
    }
    fn over(replies: &[(f64, TransportState, Option<f64>)]) -> bool {
        let (wait, now) = after(replies);
        wait.over(now)
    }
    /// Playing up to `position`, then waiting there from second 4 to `last`.
    fn waits(position: f64, last: u32) -> Vec<(f64, TransportState, Option<f64>)> {
        let mut replies = vec![
            (0.0, Playing, Some(position - 3.0)),
            (2.0, Playing, Some(position - 1.0)),
        ];
        replies.extend(
            (4..=last)
                .step_by(2)
                .map(|at| (f64::from(at), Transitioning, Some(position))),
        );
        replies
    }

    #[test]
    fn a_song_that_played_out_and_waits_is_over() {
        assert!(over(&waits(END, 10)));
        assert!(!over(&waits(END, 8)));
        // Standing still counts from the first reading there.
        let mut replies = waits(END, 10);
        replies[1] = (2.0, Playing, Some(END));
        assert!(over(&replies[..5]));
        // A receiver that changes its mind stands still all the same.
        replies[3].1 = Playing;
        assert!(over(&replies[..5]));
        // While it says PLAYING the ordinary rule decides.
        replies[4].1 = Playing;
        assert!(!over(&replies[..5]));
    }

    #[test]
    fn waiting_elsewhere_is_no_end() {
        assert!(!over(&waits(100.0, 40)));
        assert!(!over(&waits(END - 6.5, 40)));
        assert!(over(&waits(END - 5.0, 10)));
        // The song goes on, and so does the clock.
        let mut replies = waits(END - 4.0, 8);
        replies.push((10.0, Playing, Some(END - 3.0)));
        replies.push((12.0, Transitioning, Some(END - 3.0)));
        assert!(!over(&replies));
    }

    #[test]
    fn a_start_near_the_end_has_to_play_first() {
        let still = |from: u32| {
            (from..=from + 20)
                .step_by(2)
                .map(|at| (f64::from(at), Transitioning, Some(END - 3.0)))
        };
        // It loads from the start, was seen to play once, or jumped there.
        assert!(!over(&still(0).collect::<Vec<_>>()));
        let mut replies = vec![(0.0, Playing, Some(END - 3.0))];
        replies.extend(still(2));
        assert!(!over(&replies));
        let mut replies = vec![(0.0, Playing, Some(50.0)), (2.0, Playing, Some(52.0))];
        replies.extend(still(4));
        assert!(!over(&replies));
        // Backwards is a jump too.
        let mut replies = vec![(0.0, Playing, Some(END - 2.0)), (2.0, Playing, Some(END))];
        replies.extend(still(4));
        assert!(!over(&replies));
    }

    #[test]
    fn only_trusted_answers_count() {
        for (state, position) in [
            (Transitioning, None),
            (Playing, None),
            (Paused, Some(END)),
            (Unknown, Some(END)),
            (Stopped, None),
        ] {
            let mut replies = waits(END, 10);
            replies.push((12.0, state, position));
            replies.push((14.0, Transitioning, Some(END)));
            assert!(!over(&replies), "{state:?} {position:?}");
        }
        // Without an answer nothing is known, and an old one says nothing.
        let end = EndDuration::select(END, None);
        let (mut wait, now) = after(&waits(END, 10));
        wait.observe(None, None, &end, now);
        assert!(wait.over(now) && wait.gave_up(now));
        let later = now + Duration::from_secs(7);
        assert!(!wait.over(later) && !wait.gave_up(later));
        // A stop straight after PLAYING is judged as before.
        let (wait, now) = after(&waits(END, 3));
        assert!(!wait.gave_up(now));
        let (wait, now) = after(&waits(END, 4));
        assert!(wait.gave_up(now) && !wait.over(now));
    }

    #[test]
    fn the_last_seconds_have_to_be_sent() {
        assert!(!rest_sent(None, 0.0, END));
        assert!(rest_sent(Some(0.0), 0.0, END));
        assert!(rest_sent(Some(0.96), 0.0, END));
        // A look at the end for the length.
        assert!(!rest_sent(Some(0.98), 0.0, END));
        // A file that holds only the rest is needed as a whole.
        assert!(!rest_sent(Some(0.1), END - 4.0, END));
        assert!(rest_sent(Some(0.0), END - 4.0, END));
        assert!(!rest_sent(Some(0.0), END, END));
    }
}
