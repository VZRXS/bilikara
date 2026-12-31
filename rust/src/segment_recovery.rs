// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Relative range speeds for one representation. All times exclude local pacing.
use std::collections::VecDeque;
use std::time::Duration;

// Allow a new connection to ramp up. A fourfold gap filters ordinary sharing
// and jitter; three seconds of savings leaves room for a fresh handshake.
const OBSERVE: Duration = Duration::from_secs(2);
const SPEED_GAP: f64 = 4.;
// Once connected, a helper need not repay another handshake.
const KEEP_HELPER_GAP: f64 = 2.;
// Detect a shared decline before either peer reaches the handoff threshold.
// Their sliding windows can enter and leave the dip a few reads apart.
const SHARED_GAP: f64 = 2.;
const MIN_SAVING: f64 = 3.;
// Twelve quarter-second samples smooth out short bursts without letting a
// fast opening hide a slow tail. Record only active network time.
const WINDOW: Duration = Duration::from_secs(3);
const STEP: Duration = Duration::from_millis(250);
// Only helpers which actually deliver bytes count here.
pub const MAX_HANDOFFS: usize = 2;

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub received: u64,
    pub remaining: u64,
    pub active: Duration,
    pub silent: Duration,
    pub earlier_rate: u64,
}

#[derive(Default)]
pub struct Window {
    points: VecDeque<(Duration, u64)>,
    bytes: u64,
    last: Duration,
}

impl Window {
    pub fn record(&mut self, now: Duration, bytes: u64) {
        self.bytes += bytes;
        self.last = now;
        if self
            .points
            .back()
            .is_none_or(|&(t, _)| now.saturating_sub(t) >= STEP)
        {
            self.points.push_back((now, self.bytes));
            while self
                .points
                .get(1)
                .is_some_and(|&(t, _)| now.saturating_sub(t) >= WINDOW)
            {
                self.points.pop_front();
            }
        }
    }

    pub fn sample(&self, now: Duration, remaining: u64) -> Sample {
        let (start, before) = self
            .points
            .iter()
            .rev()
            .copied()
            .find(|&(t, _)| now.saturating_sub(t) >= WINDOW)
            .unwrap_or_default();
        Sample {
            received: self.bytes - before,
            remaining,
            active: now.saturating_sub(start).min(WINDOW),
            silent: now.saturating_sub(self.last),
            earlier_rate: if start >= STEP {
                (before as f64 / start.as_secs_f64()) as u64
            } else {
                0
            },
        }
    }
}

impl Sample {
    pub fn rate(&self) -> f64 {
        self.received as f64 / self.active.as_secs_f64().max(0.001)
    }
}

/// A slow start alone is not a shared decline: a silent backup in that
/// situation should give way to the next route without a file-wide delay.
/// A single tail can be the last observable part of a shared slowdown.
pub fn shared_drop(samples: &[Sample]) -> bool {
    let mut observed = samples.iter().filter(|s| s.active >= OBSERVE).peekable();
    observed.peek().is_some()
        && observed.all(|s| s.silent >= OBSERVE || s.rate() * SHARED_GAP < s.earlier_rate as f64)
}

/// Compare concurrent reads only after the helper has had time to ramp up.
/// No data yet is governed by the separate first-byte timeout.
pub fn helper_faster(original: Sample, helper: Sample) -> Option<bool> {
    if helper.active < OBSERVE {
        return None;
    }
    Some(helper.rate() > 0. && helper.rate() >= original.rate() * KEEP_HELPER_GAP)
}

/// Index in the supplied eligible samples. Completed speeds are bytes/s from
/// this file only. Use the median so one unusually fast range cannot set the bar.
pub fn slowest(samples: &[Sample], completed: &[u64], idle: Duration) -> Option<usize> {
    let mut rates = completed.to_vec();
    rates.sort_unstable();
    let reference = *rates.get(rates.len() / 2)? as f64;
    if reference == 0. {
        return None;
    }
    samples
        .iter()
        .enumerate()
        .filter_map(|(index, s)| {
            if s.active < OBSERVE || s.remaining == 0 {
                return None;
            }
            let rate = s.rate();
            let replacement = s.remaining as f64 / reference;
            // A previously fast response can stop near the end. Compare the
            // remaining idle timeout with the cost of fetching just that tail.
            let saving = if s.silent >= OBSERVE {
                idle.saturating_sub(s.silent).as_secs_f64() - replacement
            } else if rate * SPEED_GAP < reference {
                s.remaining as f64 / rate - replacement
            } else {
                return None;
            };
            (saving >= MIN_SAVING).then_some((index, saving))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_drop_still_selects_the_largest_saving() {
        let mut window = Window::default();
        for i in 1..=40 {
            window.record(STEP * i, if i <= 28 { 250_000 } else { 5000 });
        }
        let late = window.sample(STEP * 40, 1_000_000);
        assert_eq!(late.rate(), 20_000.);
        let idle = Duration::from_secs(25);
        assert_eq!(slowest(&[late], &[1_000_000], idle), Some(0));
        let longer = Sample {
            remaining: 2_000_000,
            ..late
        };
        assert_eq!(slowest(&[late, longer], &[1_000_000], idle), Some(1));
        assert!(shared_drop(&[late, longer]));
        assert!(shared_drop(&[late]));
        assert!(!shared_drop(&[]));
        let recovering = Sample {
            received: 900_000,
            ..late
        };
        assert!(shared_drop(&[late, recovering]));
        let steady = Sample {
            earlier_rate: 20_000,
            ..late
        };
        assert!(!shared_drop(&[steady, steady]));
        assert!(!shared_drop(&[late, longer, steady]));
        let stalled = Sample {
            silent: OBSERVE,
            ..steady
        };
        assert!(shared_drop(&[stalled, stalled]));
        assert!(slowest(&[stalled, stalled], &[1_000_000], idle).is_some());
        assert_eq!(helper_faster(steady, late), Some(false));
        assert_eq!(helper_faster(steady, recovering), Some(true));
        assert_eq!(
            helper_faster(
                steady,
                Sample {
                    active: STEP,
                    ..late
                }
            ),
            None
        );
    }

    #[test]
    fn keeping_an_open_helper_requires_less_gain_than_starting_one() {
        let original = Sample {
            received: 100,
            remaining: 1000,
            active: OBSERVE,
            silent: Duration::ZERO,
            earlier_rate: 0,
        };
        let keep = |received| {
            helper_faster(
                original,
                Sample {
                    received,
                    ..original
                },
            )
        };
        assert_eq!(keep(199), Some(false));
        assert_eq!(keep(200), Some(true));
        assert_eq!(slowest(&[original], &[150], Duration::from_secs(25)), None);
    }

    #[test]
    fn relative_speed_requires_a_reference_and_meaningful_savings() {
        let idle = Duration::from_secs(25);
        let slow = Sample {
            received: 200,
            remaining: 1000,
            active: OBSERVE,
            silent: Duration::ZERO,
            earlier_rate: 0,
        };
        assert_eq!(slowest(&[slow], &[], idle), None);
        assert_eq!(slowest(&[slow], &[90, 100, 5000], idle), None);
        assert_eq!(slowest(&[slow], &[400], idle), None);
        assert_eq!(
            slowest(
                &[Sample {
                    remaining: 20,
                    ..slow
                }],
                &[1000],
                idle
            ),
            None
        );
        assert_eq!(
            slowest(
                &[
                    slow,
                    Sample {
                        received: 50,
                        ..slow
                    }
                ],
                &[1000],
                idle
            ),
            Some(1)
        );
        let stalled = Sample {
            received: 5000,
            silent: OBSERVE,
            ..slow
        };
        assert_eq!(slowest(&[stalled], &[1000], idle), Some(0));
        assert_eq!(slowest(&[stalled], &[10], idle), None);
        assert_eq!(
            slowest(
                &[Sample {
                    active: OBSERVE / 2,
                    ..slow
                }],
                &[1000],
                idle
            ),
            None
        );
    }
}
