// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The level (`composite_ladder`) an output of the companion's transcoder runs
//! at, kept over its segments, and the last one that worked in this process.
use super::switches::Switches;
use bilikara_rust::composite_ladder::{
    Cause, Level, MAX_ATTEMPTS, Place, Situation, Step, next, start,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

/// The companion's number of a level, plus 256 on the second adapter; 0 before
/// any worked.
pub(super) type Worked = Arc<AtomicU32>;

/// Shared by every output of the Host until it restarts.
pub(super) fn process() -> Worked {
    static WORKED: OnceLock<Worked> = OnceLock::new();
    WORKED.get_or_init(Worked::default).clone()
}

pub(super) struct Ladder {
    place: Place,
    /// Pictures of this output came out there.
    proved: bool,
    steps: Vec<Step>,
    /// Without the switch everything runs as before there were levels.
    active: bool,
    /// A test that chooses the level also gets the one nothing measures yet.
    forced: bool,
    worked: Worked,
}
impl Default for Ladder {
    fn default() -> Self {
        Self::new(Switches::default(), Worked::default())
    }
}
impl Ladder {
    pub(super) fn new(switches: Switches, worked: Worked) -> Self {
        let last = worked.load(Ordering::Acquire);
        let last = Level::from_wire(last & 255).map(|level| Place {
            level,
            second: last > 255,
        });
        Self {
            place: if switches.gpu {
                start(switches.level, last)
            } else {
                Level::CpuHardwareEncode.into()
            },
            proved: false,
            steps: Vec::new(),
            active: switches.gpu,
            forced: switches.level.is_some(),
            worked,
        }
    }
    /// For the next output with the same parts: it starts where this one is.
    pub(super) fn following(&self) -> Self {
        Self {
            place: self.place,
            proved: false,
            steps: Vec::new(),
            active: self.active,
            forced: self.forced,
            worked: self.worked.clone(),
        }
    }
    pub(super) fn place(&self) -> Place {
        self.place
    }
    /// Moves on after a failure; `None` leaves it to the rules for a failed
    /// song.
    pub(super) fn step(&mut self, cause: Cause, mut now: Situation) -> Option<Step> {
        if !self.active || self.steps.len() >= MAX_ATTEMPTS {
            return None;
        }
        now.compose_pays |= self.forced;
        now.proved = self.proved;
        let step = Step {
            from: self.place,
            to: next(self.place, cause, &self.steps, now)?,
            cause,
        };
        self.place = step.to;
        self.proved = false;
        self.steps.push(step);
        Some(step)
    }
    /// A call never came back. Its thread still holds the device and the encoder,
    /// so later outputs stay away from both until the Host restarts.
    pub(super) fn lost(&mut self) {
        if self.active {
            self.place = Level::CpuSoftwareEncode.into();
            let level = self.place.level.wire();
            self.worked.store(level, Ordering::Release);
        }
    }
    /// A song's pictures came out at `level`, which the companion may have
    /// lowered itself for want of a hardware encoder.
    pub(super) fn proved(&mut self, level: Level) -> Option<Step> {
        if !self.active {
            return None;
        }
        let step = (level > self.place.level)
            .then(|| self.step(Cause::NoHardwareEncoder, Situation::default()))
            .flatten();
        self.proved = true;
        let place = self.place.level.wire() + 256 * u32::from(self.place.second);
        self.worked.store(place, Ordering::Release);
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPU: Switches = Switches {
        gpu: true,
        mf_nv12: true,
        level: None,
    };

    #[test]
    fn nothing_moves_without_the_switch() {
        let worked = Worked::default();
        let mut off = Ladder::new(
            Switches {
                level: Some(Level::GpuFull),
                ..Default::default()
            },
            worked.clone(),
        );
        assert_eq!(off.place().level, Level::CpuHardwareEncode);
        assert_eq!(off.step(Cause::EncoderFailed, Situation::default()), None);
        assert_eq!(off.proved(Level::CpuSoftwareEncode), None);
        assert_eq!(off.place().level, Level::CpuHardwareEncode);
        assert_eq!(worked.load(Ordering::Acquire), 0);
    }

    #[test]
    fn after_a_call_that_never_came_back_only_the_processor_is_asked() {
        let worked = Worked::default();
        let mut first = Ladder::new(GPU, worked.clone());
        assert_eq!(first.proved(Level::GpuFull), None);
        first.lost();
        let software = Place::from(Level::CpuSoftwareEncode);
        assert_eq!(first.following().place(), software, "a new address");
        assert_eq!(Ladder::new(GPU, worked.clone()).place(), software);
        // Without the switch there is no level to remember.
        let untouched = Worked::default();
        Ladder::new(Switches::default(), untouched.clone()).lost();
        assert_eq!(untouched.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_new_output_starts_where_the_last_one_worked() {
        let worked = Worked::default();
        let mut first = Ladder::new(GPU, worked.clone());
        assert_eq!(first.place().level, Level::GpuFull);
        let step = first.step(Cause::Decoder, Situation::default()).unwrap();
        assert_eq!(
            (step.from, step.to),
            (Level::GpuFull.into(), Level::GpuUpload.into())
        );
        // It has not worked yet.
        assert_eq!(
            Ladder::new(GPU, worked.clone()).place().level,
            Level::GpuFull
        );
        assert_eq!(first.proved(Level::GpuUpload), None);
        let mut second = Ladder::new(GPU, worked.clone());
        assert_eq!(second.place().level, Level::GpuUpload);
        // A test may ask for less than that, not for more.
        for (asked, begins) in [
            (Level::GpuFull, Level::GpuUpload),
            (Level::CpuHardwareEncode, Level::CpuHardwareEncode),
        ] {
            let forced = Switches {
                level: Some(asked),
                ..GPU
            };
            assert_eq!(Ladder::new(forced, worked.clone()).place().level, begins);
        }
        // The companion found no hardware encoder for the level it ran.
        second.step(Cause::Unavailable, Situation::default());
        let step = second.proved(Level::CpuSoftwareEncode).unwrap();
        assert_eq!(step.cause, Cause::NoHardwareEncoder);
        assert_eq!(second.place().level, Level::CpuSoftwareEncode);
        assert_eq!(
            Ladder::new(GPU, worked).place().level,
            Level::CpuSoftwareEncode,
            "until the Host restarts"
        );
    }

    #[test]
    fn an_adapter_that_worked_is_remembered_and_one_that_did_not_is_left() {
        let two = Situation {
            other_adapter: true,
            ..Default::default()
        };
        let second = Place {
            level: Level::GpuFull,
            second: true,
        };
        let worked = Worked::default();
        let mut output = Ladder::new(GPU, worked.clone());
        assert_eq!(output.step(Cause::Texture, two).unwrap().to, second);
        assert_eq!(output.proved(Level::GpuFull), None);
        assert_eq!(Ladder::new(GPU, worked).place(), second);
        // It worked, so a later failure is its own.
        assert_eq!(
            output.step(Cause::Texture, two).unwrap().to,
            Place {
                level: Level::GpuReadback,
                second: true
            }
        );
        let mut output = Ladder::new(GPU, Worked::default());
        output.step(Cause::Decoder, two);
        assert_eq!(
            output.step(Cause::Texture, two).unwrap().to,
            Level::GpuUpload.into(),
            "the first adapter had no decoder"
        );
    }

    #[test]
    fn one_output_takes_a_bounded_number_of_steps() {
        let mut ladder = Ladder::new(GPU, Worked::default());
        let mut taken = 0;
        while ladder
            .step(Cause::DeviceLost, Situation::default())
            .is_some()
        {
            taken += 1;
        }
        assert_eq!((taken, ladder.place().level), (2, Level::CpuHardwareEncode));
    }
}
