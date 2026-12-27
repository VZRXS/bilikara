// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Audio-consumption timeline shared by macOS, iOS and Windows native local playback.

pub(crate) const RATE: i64 = 48_000;

/// One device-clock sample from a platform audio sink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AudioReading {
    /// Frames of this sink's submitted PCM that the device reports as rendered.
    Played(i64),
    /// No reading this time; keep the last consumed position.
    Unavailable,
    /// The sink's timeline is no longer continuous (device invalidated, route
    /// or default-device change, AudioQueue discontinuity). Rebuild the sink at
    /// the last consumed position.
    Lost,
}

impl AudioReading {
    pub(crate) fn from_raw(value: i64) -> Self {
        match value {
            0.. => Self::Played(value),
            -2 => Self::Lost,
            _ => Self::Unavailable,
        }
    }
}

// Same signed mapping as Android: audio source = program clock - offset;
// negative delay begins with audio lead and a held first video frame. EOS
// waits for both the video end and the delayed audio tail.
#[derive(Debug)]
pub(crate) struct Timeline {
    pub(crate) base: i64,
    pub(crate) cursor: i64,
    pub(crate) end: i64,
    pub(crate) played: i64,
    pub(crate) submitted: i64,
    /// Device time rendered while no submitted PCM was available (underrun
    /// silence). It is never program time.
    pub(crate) skew: i64,
}
impl Timeline {
    pub(crate) fn new(position: i64, duration: i64, audio_end: i64, offset: i64) -> Self {
        let position = position.clamp(0, duration);
        let base = if position == 0 {
            0.min(offset)
        } else {
            position
        };
        let end = duration.max((if audio_end > 0 { audio_end } else { duration }) + offset);
        Self {
            base,
            cursor: base,
            end,
            played: 0,
            submitted: 0,
            skew: 0,
        }
    }
    /// Apply one device reading. A device clock that runs past the submitted
    /// PCM rendered silence during an underrun; that interval is recorded as
    /// skew so later readings map to the PCM actually heard.
    pub(crate) fn update_clock(&mut self, reported: i64) -> bool {
        let before = self.played;
        if reported >= 0 {
            let effective = reported.saturating_sub(self.skew);
            if effective > self.submitted {
                self.skew += effective - self.submitted;
            }
            let effective = reported.saturating_sub(self.skew);
            self.played = self.played.max(effective.min(self.submitted));
        }
        self.played > before
    }
    pub(crate) fn clock(&self) -> i64 {
        self.base + self.played
    }
    pub(crate) fn position(&self, duration: i64) -> i64 {
        self.clock().clamp(0, duration)
    }
    pub(crate) fn drained(&self) -> bool {
        self.cursor >= self.end && self.played >= self.submitted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_delay_keeps_one_program_clock_and_waits_for_audio_tail() {
        let positive = Timeline::new(0, 10 * RATE, 10 * RATE, RATE / 2);
        assert_eq!(positive.base, 0);
        assert_eq!(positive.cursor - RATE / 2, -RATE / 2);
        assert_eq!(positive.end, 10 * RATE + RATE / 2);
        let mut negative = Timeline::new(0, 10 * RATE, 10 * RATE, -RATE / 2);
        assert_eq!(negative.base, -RATE / 2);
        assert_eq!(negative.cursor + RATE / 2, 0);
        negative.submitted = RATE;
        assert!(negative.update_clock(RATE / 4));
        assert_eq!(negative.position(10 * RATE), 0);
        assert!(negative.update_clock(RATE));
        assert_eq!(negative.position(10 * RATE), RATE / 2);
        assert!(!negative.update_clock(RATE / 2));
        assert!(!negative.drained());
    }

    #[test]
    fn seeks_rebase_the_clock_and_audible_end_requires_device_drain() {
        let mut clock = Timeline::new(RATE, 3 * RATE, 4 * RATE, RATE / 2);
        assert_eq!(clock.clock(), RATE);
        assert_eq!(clock.end, 4 * RATE + RATE / 2);
        clock.cursor = clock.end;
        clock.submitted = clock.end - clock.base;
        assert!(!clock.update_clock(-1));
        assert!(clock.update_clock(clock.submitted - 1));
        assert_eq!(clock.position(3 * RATE), 3 * RATE);
        assert!(!clock.drained());
        assert!(clock.update_clock(clock.submitted + RATE));
        assert_eq!(clock.played, clock.submitted);
        assert!(clock.drained());
    }

    #[test]
    fn underrun_silence_is_not_counted_as_program_audio() {
        let mut clock = Timeline::new(0, 10 * RATE, 10 * RATE, 0);
        clock.submitted = RATE;
        assert!(clock.update_clock(RATE));
        // The device renders half a second of silence before new PCM arrives.
        assert!(!clock.update_clock(RATE + RATE / 2));
        assert_eq!(clock.skew, RATE / 2);
        clock.submitted = 2 * RATE;
        // A quarter second of the new PCM is audible, not the whole submission.
        assert!(clock.update_clock(RATE + RATE / 2 + RATE / 4));
        assert_eq!(clock.played, RATE + RATE / 4);
        assert_eq!(clock.position(10 * RATE), RATE + RATE / 4);
    }

    #[test]
    fn raw_device_readings_distinguish_loss_from_a_missing_sample() {
        assert_eq!(AudioReading::from_raw(7), AudioReading::Played(7));
        assert_eq!(AudioReading::from_raw(-1), AudioReading::Unavailable);
        assert_eq!(AudioReading::from_raw(-2), AudioReading::Lost);
    }
}
