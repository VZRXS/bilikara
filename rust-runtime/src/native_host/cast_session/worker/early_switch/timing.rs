// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.
//! A receiver clock for one publication only. Never substitute the display clock.
use std::time::{Duration, Instant};

const MAX_AGE: Duration = Duration::from_millis(1500);
const LEAD: f64 = 1.;
const FAST_WINDOW: Duration = Duration::from_secs(8);
/// A pause made with the receiver's own remote control is seen a poll late.
const PAUSE_ERROR: f64 = 2.;

/// The end to aim at. After STOPPED the shorter of two durations can explain
/// the end of a song. Before our own Pause that choice could cut the song
/// short, so the later one counts, within the same five seconds of agreement.
/// Less than a second more is a receiver that rounds up to whole seconds: the
/// media still ends where the Host measured it.
pub(super) fn endpoint(host: f64, receiver: Option<f64>) -> f64 {
    receiver
        .filter(|r| (1.0..=5.0).contains(&(r - host)))
        .unwrap_or(host)
}

#[derive(Default)]
pub(super) struct Clock {
    last: Option<(Instant, f64)>,
    advancing: bool,
    fast_since: Option<Instant>,
    target: Option<(Instant, Instant)>,
}

impl Clock {
    pub fn observe(&mut self, at: Instant, position: f64, end: f64) -> bool {
        self.target = None;
        if !(position > 0. && position < end && end.is_finite()) {
            *self = Self::default();
            return false;
        }
        match self.last {
            Some((_, old)) if position == old => {}
            previous => {
                self.advancing = previous.is_some_and(|(when, old)| {
                    let elapsed = at.saturating_duration_since(when);
                    elapsed <= Duration::from_secs(4)
                        && position > old
                        && position - old <= elapsed.as_secs_f64() + 1.
                });
                self.last = Some((at, position));
            }
        }
        let left = end - position;
        if left > 6. {
            self.fast_since = None;
            return false;
        }
        let (anchor, _) = self.last.unwrap();
        if self.advancing && left <= LEAD + MAX_AGE.as_secs_f64() {
            self.target = Some((
                anchor + Duration::from_secs_f64((left - LEAD).max(0.)),
                anchor + MAX_AGE.min(Duration::from_secs_f64(left)),
            ));
        }
        at.duration_since(*self.fast_since.get_or_insert(at)) < FAST_WINDOW
    }

    pub fn is_empty(&self) -> bool {
        self.last.is_none()
    }

    pub fn advancing(&self) -> bool {
        self.advancing
    }

    /// When to end the song, unless the reading behind it is too old by now.
    pub fn target(&self, now: Instant) -> Option<Instant> {
        self.target
            .filter(|(_, limit)| now <= *limit)
            .map(|(at, _)| at)
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.target(now).is_some_and(|at| now >= at)
    }
}

/// Some receivers count a pause as playing time. Theirs is a clock that is
/// ahead of the picture afterwards, and would end the song by that much too
/// early. A live stream has a clock of its own that stands still in a pause.
#[derive(Default)]
pub(super) struct Pauses {
    stream: u64,
    paused: bool,
    lead: Option<f64>,
    ran_on: bool,
}

impl Pauses {
    /// `lead`: how far the receiver is ahead of the clock of the stream.
    pub fn steady(&mut self, stream: u64, paused: bool, lead: Option<f64>) -> bool {
        if self.stream != stream {
            *self = Self {
                stream,
                ..Default::default()
            };
        }
        self.paused |= paused;
        if let Some(lead) = lead.filter(|_| !paused) {
            let before = self.lead.unwrap_or(0.);
            self.ran_on |= self.paused && lead > before + PAUSE_ERROR;
            // Several pauses must not add up unnoticed.
            self.lead = Some(if self.paused { before.min(lead) } else { lead });
        }
        !self.ran_on
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_clock_that_runs_on_in_a_pause_is_not_believed_again() {
        // Without a pause a lead means nothing, whatever it is.
        let mut clock = Pauses::default();
        for lead in [Some(-1.), None, Some(9.), Some(8.5)] {
            assert!(clock.steady(1, false, lead));
        }
        assert!(clock.steady(1, true, Some(60.)));
        assert!(clock.steady(1, false, Some(9.)));
        assert!(!clock.steady(1, false, Some(11.)));
        assert!(!clock.steady(1, false, Some(8.)));
        // A new stream starts over.
        assert!(clock.steady(2, false, Some(20.)));

        // Short pauses add up, and one before the first reading counts too.
        let mut clock = Pauses::default();
        assert!(clock.steady(1, true, None));
        assert!(clock.steady(1, false, Some(-1.)));
        assert!(clock.steady(1, false, Some(0.8)));
        assert!(clock.steady(1, true, None));
        assert!(!clock.steady(1, false, Some(1.2)));
    }

    #[test]
    fn a_later_receiver_duration_counts_within_the_tolerance() {
        for (r, expected) in [
            (None, 30.),
            (Some(29.), 30.),
            (Some(30.7), 30.),
            (Some(31.), 31.),
            (Some(35.), 35.),
            (Some(35.01), 30.),
            (Some(20.), 30.),
        ] {
            assert_eq!(endpoint(30., r), expected);
        }
    }

    #[test]
    fn quantized_receiver_never_loses_more_than_the_bounded_tail() {
        let base = Instant::now();
        for end in [240., 240.3, 240.7] {
            for rounding in [
                f64::floor as fn(f64) -> f64,
                f64::ceil,
                std::convert::identity,
            ] {
                let mut clock = Clock::default();
                let mut triggered = false;
                for ms in (0..6000).step_by(10) {
                    let now = base + Duration::from_millis(ms);
                    let real = 235.01 + ms as f64 / 1000.;
                    if ms % 250 == 0 {
                        clock.observe(now, rounding(real), end);
                    }
                    if clock.is_due(now) {
                        let rounding_loss = (rounding(real) - real).ceil().max(0.);
                        assert!(end - real <= 1.001 + rounding_loss);
                        assert!(real < end);
                        triggered = true;
                        break;
                    }
                }
                assert!(triggered, "{end}");
            }
        }
    }

    #[test]
    fn stalled_after_report_never_refreshes_the_anchor() {
        let now = Instant::now();
        for (real, report) in [(27.5, 27.5), (27.01, 28.)] {
            let mut clock = Clock::default();
            let end = report + 2.5;
            clock.observe(now - Duration::from_secs(1), report - 1., end);
            clock.observe(now, report, end);
            for ms in [250, 500, 750, 1000, 1250] {
                let at = now + Duration::from_millis(ms);
                clock.observe(at, report, end);
                assert!(!clock.is_due(at));
            }
            assert!(clock.is_due(now + MAX_AGE));
            assert!(end - real <= if real == report { 2.5 } else { 3.5 });
            let expired = now + MAX_AGE + Duration::from_millis(1);
            clock.observe(expired, report, end);
            assert!(!clock.is_due(expired));
        }
    }

    #[test]
    fn jumps_resets_and_late_first_readings_do_not_arm() {
        let now = Instant::now();
        for (before, after) in [(2., 29.), (29., 29.), (29.9, 29.), (28., 30.), (29., 30.1)] {
            let mut clock = Clock::default();
            clock.observe(now - Duration::from_secs(1), before, 30.);
            clock.observe(now, after, 30.);
            assert!(!clock.is_due(now));
        }
    }
}
