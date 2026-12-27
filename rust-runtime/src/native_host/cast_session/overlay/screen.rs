// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The up-next screen in time, as the Audience page runs it: it fades in over
//! the picture of the next song, counts down, and fades out over the song.
//! Time is output time, see `motion`.

use super::motion::{Tween, ease};

/// The page's fade of the whole screen, and how far its content rises.
pub(in crate::native_host::cast_session) const FADE_US: u32 = 500_000;
pub(super) const RISE: f32 = 20.;
/// The page repaints the countdown this often, and the ring follows.
pub(super) const TICK_US: i64 = 100_000;
const RING_US: f32 = 260_000.;

/// What the countdown shows: the share left of the ring, and the number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Count {
    pub share: f32,
    pub seconds: u32,
}

/// `stroke-dashoffset 260ms ease`, aimed anew with every repaint. It starts
/// empty: the page keeps the hidden screen at the end of its last countdown.
#[derive(Clone, Copy, Debug)]
pub(super) struct Countdown {
    /// On this countdown's own clock.
    clock_us: i64,
    deadline_us: i64,
    total_us: i64,
    tick_us: i64,
    from: f32,
    to: f32,
    since_us: i64,
    seconds: u32,
}
impl Countdown {
    pub fn new(remaining_us: i64, total_us: i64) -> Self {
        Self {
            clock_us: 0,
            deadline_us: remaining_us,
            total_us: total_us.max(1),
            tick_us: 0,
            from: 0.,
            to: 0.,
            since_us: 0,
            seconds: 0,
        }
    }
    /// The producer started over in the middle; the deadline stays its own.
    pub fn aim(&mut self, remaining_us: i64) {
        self.deadline_us = self.clock_us + remaining_us;
    }
    fn share(&self) -> f32 {
        let part = (self.clock_us - self.since_us) as f32 / RING_US;
        self.from + (self.to - self.from) * ease(part.min(1.))
    }
    /// Without `eased` the ring jumps to its place with every repaint.
    pub fn advance(&mut self, step_us: u32, eased: bool) {
        let end = self.clock_us + i64::from(step_us);
        while self.tick_us <= end {
            self.clock_us = self.tick_us.max(self.clock_us);
            let left = (self.deadline_us - self.clock_us).max(0);
            self.seconds = (left as u64).div_ceil(1_000_000) as u32;
            let to = (left as f64 / self.total_us as f64).min(1.) as f32;
            if to != self.to {
                self.from = if eased { self.share() } else { to };
                (self.to, self.since_us) = (to, self.clock_us);
            }
            self.tick_us += TICK_US;
        }
        self.clock_us = end;
    }
    pub fn now(&self) -> Count {
        Count {
            share: self.share(),
            seconds: self.seconds,
        }
    }
    /// The same moment with the ring already in its place.
    pub fn settled(&self) -> Self {
        let mut still = Self::new(self.left_us(), self.total_us);
        still.advance(0, false);
        still
    }
    pub fn left_us(&self) -> i64 {
        self.deadline_us - self.clock_us
    }
}

/// The screen at one moment. The rest of its course follows from it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Course {
    pub shown: bool,
    pub presence: Presence,
    pub clock: Countdown,
}
impl Course {
    pub fn advance(&mut self, step_us: u32, animated: bool) {
        self.clock.advance(step_us, animated);
        let step = animated.then_some(step_us);
        self.presence.advance(self.shown, step);
    }
}

/// How visible the screen is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Presence {
    level: Tween,
}
impl Presence {
    pub fn hidden() -> Self {
        Self {
            level: Tween::still(0.),
        }
    }
    /// One `step` towards being shown or gone; `None` jumps there.
    pub fn advance(&mut self, shown: bool, step: Option<u32>) {
        self.level.turn(f32::from(u8::from(shown)), FADE_US);
        self.level.advance(step);
    }
    pub fn level(&self) -> f32 {
        self.level.value()
    }
    pub fn moving(&self) -> bool {
        !self.level.done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_US: u32 = 33_333;

    #[test]
    fn the_ring_fills_with_the_fade_then_lags_and_ends_empty() {
        let mut count = Countdown::new(5_500_000, 5_000_000);
        let mut seen = Vec::new();
        for _ in 0..195 {
            count.advance(FRAME_US, true);
            seen.push(count.now());
        }
        let at = |ms: usize| seen[ms * 1000 / FRAME_US as usize - 1];
        // The number counts the fade as well, then stays at zero.
        for (ms, seconds) in [
            (100, 6),
            (400, 6),
            (700, 5),
            (1700, 4),
            (5450, 1),
            (6000, 0),
        ] {
            assert_eq!(at(ms).seconds, seconds, "{ms} ms");
        }
        // It fills while the screen appears and then lags a steady 0.18 s.
        assert!(at(100).share > 0.2 && at(100).share < 0.9);
        assert!((at(400).share - 1.).abs() < 1e-3);
        for ms in [1500, 2500, 3500, 5000] {
            let linear = (5500. - ms as f32) / 5000.;
            let lag = (at(ms).share - linear) * 5.;
            assert!((0.12..0.24).contains(&lag), "{ms} ms: {lag} s");
        }
        assert!(at(5800).share < 1e-3, "empty at the end");
        // It never turns back and never jumps.
        for pair in seen[12..].windows(2) {
            let step = pair[0].share - pair[1].share;
            assert!((-1e-4..0.02).contains(&step), "{step}");
        }
    }

    #[test]
    fn a_restarted_segment_keeps_its_deadline_and_reduced_motion_only_jumps() {
        let mut count = Countdown::new(3_000_000, 3_000_000);
        count.advance(1_000_000, true);
        let before = count.now();
        count.aim(2_000_000);
        assert_eq!(count.now(), before);
        count.advance(1_000_000, true);
        assert_eq!(count.now().seconds, 1);
        let mut jumps = Countdown::new(1_000_000, 1_000_000);
        jumps.advance(50_000, false);
        assert_eq!(
            jumps.now(),
            Count {
                share: 1.,
                seconds: 1
            }
        );
        jumps.advance(100_000, false);
        assert!((jumps.now().share - 0.9).abs() < 1e-4);
        assert_eq!(
            Countdown::new(5_000_000, 8_000_000).settled().now(),
            Count {
                share: 0.625,
                seconds: 5
            }
        );
    }

    /// A painter that runs ahead asks for any time at once.
    #[test]
    fn one_long_step_leads_where_many_short_ones_do() {
        for shown in [true, false] {
            let mut course = Course {
                shown: true,
                presence: Presence::hidden(),
                clock: Countdown::new(2_500_000, 2_000_000),
            };
            course.advance(270_000, true);
            course.shown = shown;
            let from = course;
            for n in 1..=90 {
                course.advance(FRAME_US, true);
                let mut once = from;
                once.advance(FRAME_US * n, true);
                assert_eq!(once.clock.now(), course.clock.now(), "{n}");
                assert_eq!(once.presence.level(), course.presence.level(), "{n}");
            }
        }
    }

    #[test]
    fn a_screen_that_turns_back_continues_from_where_it_is() {
        let mut presence = Presence::hidden();
        for _ in 0..6 {
            presence.advance(true, Some(FRAME_US));
        }
        let level = presence.level();
        assert!(level > 0.2 && level < 0.9 && presence.moving());
        presence.advance(false, Some(FRAME_US));
        assert!(presence.level() < level && presence.level() > level - 0.2);
        presence.advance(false, None);
        assert_eq!((presence.level(), presence.moving()), (0., false));
    }
}
