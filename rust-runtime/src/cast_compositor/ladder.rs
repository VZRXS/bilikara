//! The level (`composite_ladder`) an output of the companion's transcoder runs
//! at, kept over its segments, and the last one that worked in this process.
use super::switches::Switches;
use bilikara_rust::composite_ladder::{Cause, Level, MAX_ATTEMPTS, Situation, Step, next, start};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

/// The companion's number of a level; 0 before any worked.
pub(super) type Worked = Arc<AtomicU32>;

/// Shared by every output of the Host until it restarts.
pub(super) fn process() -> Worked {
    static WORKED: OnceLock<Worked> = OnceLock::new();
    WORKED.get_or_init(Worked::default).clone()
}

pub(super) struct Ladder {
    level: Level,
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
        let last = Level::from_wire(worked.load(Ordering::Acquire));
        Self {
            level: if switches.gpu {
                start(switches.level, last)
            } else {
                Level::CpuHardwareEncode
            },
            steps: Vec::new(),
            active: switches.gpu,
            forced: switches.level.is_some(),
            worked,
        }
    }
    pub(super) fn level(&self) -> Level {
        self.level
    }
    /// Moves on after a failure; `None` leaves it to the rules for a failed
    /// song.
    pub(super) fn step(&mut self, cause: Cause, mut now: Situation) -> Option<Step> {
        if !self.active || self.steps.len() >= MAX_ATTEMPTS {
            return None;
        }
        now.compose_pays |= self.forced;
        let step = Step {
            from: self.level,
            to: next(self.level, cause, &self.steps, now)?,
            cause,
        };
        self.level = step.to;
        self.steps.push(step);
        Some(step)
    }
    /// A song's pictures came out at `level`, which the companion may have
    /// lowered itself for want of a hardware encoder.
    pub(super) fn proved(&mut self, level: Level) -> Option<Step> {
        if !self.active {
            return None;
        }
        let step = (level > self.level)
            .then(|| self.step(Cause::NoHardwareEncoder, Situation::default()))
            .flatten();
        self.worked.store(self.level.wire(), Ordering::Release);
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
        assert_eq!(off.level(), Level::CpuHardwareEncode);
        assert_eq!(off.step(Cause::EncoderFailed, Situation::default()), None);
        assert_eq!(off.proved(Level::CpuSoftwareEncode), None);
        assert_eq!(off.level(), Level::CpuHardwareEncode);
        assert_eq!(worked.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_new_output_starts_where_the_last_one_worked() {
        let worked = Worked::default();
        let mut first = Ladder::new(GPU, worked.clone());
        assert_eq!(first.level(), Level::GpuFull);
        let step = first.step(Cause::Decoder, Situation::default()).unwrap();
        assert_eq!((step.from, step.to), (Level::GpuFull, Level::GpuUpload));
        // It has not worked yet.
        assert_eq!(Ladder::new(GPU, worked.clone()).level(), Level::GpuFull);
        assert_eq!(first.proved(Level::GpuUpload), None);
        let mut second = Ladder::new(GPU, worked.clone());
        assert_eq!(second.level(), Level::GpuUpload);
        // A test may ask for less than that, not for more.
        for (asked, begins) in [
            (Level::GpuFull, Level::GpuUpload),
            (Level::CpuHardwareEncode, Level::CpuHardwareEncode),
        ] {
            let forced = Switches {
                level: Some(asked),
                ..GPU
            };
            assert_eq!(Ladder::new(forced, worked.clone()).level(), begins);
        }
        // The companion found no hardware encoder for the level it ran.
        second.step(Cause::Unavailable, Situation::default());
        let step = second.proved(Level::CpuSoftwareEncode).unwrap();
        assert_eq!(step.cause, Cause::NoHardwareEncoder);
        assert_eq!(second.level(), Level::CpuSoftwareEncode);
        assert_eq!(
            Ladder::new(GPU, worked).level(),
            Level::CpuSoftwareEncode,
            "until the Host restarts"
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
        assert_eq!((taken, ladder.level()), (2, Level::CpuHardwareEncode));
    }
}
