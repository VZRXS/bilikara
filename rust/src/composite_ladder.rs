// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Where the parts of a composited cast run on libav's platforms (Windows,
//! macOS and iOS), and where to go when one of them fails.
//!
//! A level is three choices: the decoder, the compositor and what the encoder
//! is given. A failure replaces the part it names, first by another GPU
//! arrangement; the processor composes only when no graphics device is left.
//! The companion runs the level it is asked for and says what failed.

/// Runs of one start, the first included: every level below another once, one
/// repetition on a new device and one on another adapter.
pub const MAX_ATTEMPTS: usize = 7;

/// Best first. An output only ever moves down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Hardware decoder, GPU, textures into the hardware encoder.
    GpuFull = 1,
    /// The same, with the composed picture read back for the encoder.
    GpuReadback,
    /// Software decoder, its pictures uploaded, textures into the encoder.
    GpuUpload,
    /// Uploaded and read back.
    GpuCompose,
    /// No graphics device; the hardware encoder reads memory.
    CpuHardwareEncode,
    /// Nothing but the processor.
    CpuSoftwareEncode,
}
impl Level {
    pub const ALL: [Self; 6] = [
        Self::GpuFull,
        Self::GpuReadback,
        Self::GpuUpload,
        Self::GpuCompose,
        Self::CpuHardwareEncode,
        Self::CpuSoftwareEncode,
    ];
    /// In diagnostics and for `BILIKARA_CAST_GPU_LEVEL`.
    pub fn name(self) -> &'static str {
        match self {
            Self::GpuFull => "gpu_full",
            Self::GpuReadback => "gpu_readback",
            Self::GpuUpload => "gpu_upload",
            Self::GpuCompose => "gpu_compose",
            Self::CpuHardwareEncode => "cpu_hw_encode",
            Self::CpuSoftwareEncode => "cpu_sw_encode",
        }
    }
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.name() == name)
    }
    /// The companion's number.
    pub fn from_wire(value: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.wire() == value)
    }
    pub fn wire(self) -> u32 {
        self as u32
    }
    /// Pictures are composed on a graphics device.
    pub fn uses_gpu(self) -> bool {
        self < Self::CpuHardwareEncode
    }
    pub fn decodes_in_hardware(self) -> bool {
        matches!(self, Self::GpuFull | Self::GpuReadback)
    }
}

/// What a run failed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cause {
    /// No graphics device, or one that lacks what the shaders need.
    Unavailable,
    /// The hardware decoder refused this video, or the device its pictures.
    Decoder,
    /// The encoder never took one of the GPU's own pictures.
    Texture,
    /// No encoder that reads memory opened.
    EncoderRefused,
    /// It worked and then failed.
    EncoderFailed,
    /// It stopped taking pictures.
    EncoderStalled,
    /// Another profile or a higher level than what is already published.
    Parameters,
    DeviceLost,
    /// No memory, or no free picture in a pool.
    Resources,
    /// The device did not finish a picture in time.
    DeviceTimeout,
    /// Pauses and cards of a GPU output come from memory as NV12, which this
    /// encoder does not take.
    MemoryInput,
    /// Only the system's software encoder opened.
    NoHardwareEncoder,
}
impl Cause {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Decoder => "decoder",
            Self::Texture => "encoder_texture",
            Self::EncoderRefused => "encoder_refused",
            Self::EncoderFailed => "encoder_failed",
            Self::EncoderStalled => "encoder_stalled",
            Self::Parameters => "parameters",
            Self::DeviceLost => "device_lost",
            Self::Resources => "resources",
            Self::DeviceTimeout => "device_timeout",
            Self::MemoryInput => "encoder_memory_input",
            Self::NoHardwareEncoder => "no_hardware_encoder",
        }
    }
}

/// A level on one of the machine's graphics adapters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub level: Level,
    /// The second hardware adapter instead of the first. At most two are ever
    /// asked, and a level without a device has none.
    pub second: bool,
}
impl From<Level> for Place {
    fn from(level: Level) -> Self {
        Self {
            level,
            second: false,
        }
    }
}

/// One move, or the repetition on a new device where both places are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub from: Place,
    pub to: Place,
    pub cause: Cause,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Situation {
    /// The receiver already plays this output: its encoder has to stay.
    pub published: bool,
    /// The time to start is used up; only what needs no trial is left.
    pub hurried: bool,
    /// `GpuCompose` was measured on this machine and is not slower than
    /// `CpuHardwareEncode`. Without a measurement the processor composes.
    pub compose_pays: bool,
    /// The machine has another hardware adapter.
    pub other_adapter: bool,
    /// Pictures of this output already came out at the place that failed.
    pub proved: bool,
}

/// Where an output begins: at the best level, or the one a test asks for, but
/// never above what last worked in this process.
pub fn start(asked: Option<Level>, worked: Option<Place>) -> Place {
    let level = asked.max(worked.map(|place| place.level));
    let level = level.unwrap_or(Level::GpuFull);
    Place {
        level,
        second: level.uses_gpu() && worked.is_some_and(|place| place.second),
    }
}

/// Where later outputs begin after a call that never came back. Its thread still
/// holds the device and the encoder, so they stay away from both. A system whose
/// only H.264 encoder is the hardware's has nothing to compose with then: there
/// they stay away from the device alone, and open an encoder of their own.
pub fn after_lost_call(software_h264: bool) -> Level {
    if software_h264 {
        Level::CpuSoftwareEncode
    } else {
        Level::CpuHardwareEncode
    }
}

/// The place to run after `at` failed, or `None` when only the rules for a
/// failed song are left. `taken` are the steps of this output so far.
///
/// Before a level that needs a device is given up for a reason that may be the
/// adapter's, the other adapter gets the same level once. Unless that works,
/// the first one's failure counts as if the other had never been asked.
pub fn next(at: Place, cause: Cause, taken: &[Step], now: Situation) -> Option<Place> {
    let trial = taken
        .last()
        .filter(|step| !now.proved && step.to.second && !step.from.second);
    let (at, cause) = trial.map_or((at, cause), |step| (step.from, step.cause));
    let level = below(at.level, cause, taken, now)?;
    let of_adapter = matches!(
        cause,
        Cause::Unavailable
            | Cause::Decoder
            | Cause::Texture
            | Cause::DeviceLost
            | Cause::Resources
            | Cause::DeviceTimeout
    );
    if at.level.uses_gpu()
        && level != at.level
        && of_adapter
        && now.other_adapter
        && !now.hurried
        && !at.second
        && !taken.iter().any(|step| step.to.second)
    {
        return Some(Place {
            level: at.level,
            second: true,
        });
    }
    Some(Place {
        level,
        second: at.second && level.uses_gpu(),
    })
}

/// The level for whatever adapter is left.
fn below(level: Level, cause: Cause, taken: &[Step], now: Situation) -> Option<Level> {
    use Level::*;
    let compose = if now.compose_pays {
        GpuCompose
    } else {
        CpuHardwareEncode
    };
    let to = match (cause, level) {
        (_, CpuSoftwareEncode) => return None,
        (Cause::NoHardwareEncoder, _) => CpuSoftwareEncode,
        (Cause::EncoderFailed | Cause::EncoderStalled, CpuHardwareEncode) if !now.published => {
            CpuSoftwareEncode
        }
        // Its encoders were all asked, or the published one has to go on.
        (_, CpuHardwareEncode) => return None,
        (Cause::Decoder, GpuFull) => GpuUpload,
        (Cause::Decoder, GpuReadback) => compose,
        // Whatever broke may have been the textures.
        (Cause::Texture | Cause::EncoderFailed | Cause::EncoderStalled, GpuFull) => GpuReadback,
        (Cause::Texture | Cause::EncoderFailed | Cause::EncoderStalled, GpuUpload) => compose,
        // Memory did not help this encoder.
        (Cause::EncoderFailed | Cause::EncoderStalled, _) if !now.published => CpuSoftwareEncode,
        (Cause::DeviceLost | Cause::Resources | Cause::DeviceTimeout, _)
            if !taken.iter().any(|step| step.from == step.to) =>
        {
            level
        }
        _ => CpuHardwareEncode,
    };
    Some(if now.hurried && to.uses_gpu() {
        CpuHardwareEncode
    } else {
        to
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Cause::*;
    use Level::*;

    const CAUSES: [Cause; 12] = [
        Unavailable,
        Decoder,
        Texture,
        EncoderRefused,
        EncoderFailed,
        EncoderStalled,
        Parameters,
        DeviceLost,
        Resources,
        DeviceTimeout,
        MemoryInput,
        NoHardwareEncoder,
    ];
    const NEW: Situation = Situation {
        published: false,
        hurried: false,
        compose_pays: false,
        other_adapter: false,
        proved: false,
    };
    const PAYS: Situation = Situation {
        compose_pays: true,
        ..NEW
    };
    const PUBLISHED: Situation = Situation {
        published: true,
        ..NEW
    };

    const TWO: Situation = Situation {
        other_adapter: true,
        ..NEW
    };
    fn after(level: Level, cause: Cause, taken: &[Step], now: Situation) -> Option<Level> {
        let to = next(level.into(), cause, taken, now)?;
        assert!(!to.second, "nobody spoke of a second adapter");
        Some(to.level)
    }

    #[test]
    fn a_lost_call_leaves_a_level_that_the_system_can_encode() {
        assert_eq!(after_lost_call(true), CpuSoftwareEncode);
        assert_eq!(after_lost_call(false), CpuHardwareEncode);
    }

    /// Every cell of the first move of an output, by level from the best.
    #[test]
    fn each_failure_replaces_the_part_it_names() {
        let gone = None;
        let cpu = Some(CpuHardwareEncode);
        let software = Some(CpuSoftwareEncode);
        for (cause, now, expected) in [
            (Unavailable, NEW, [cpu, cpu, cpu, cpu, gone]),
            (Decoder, NEW, [Some(GpuUpload), cpu, cpu, cpu, gone]),
            (
                Decoder,
                PAYS,
                [Some(GpuUpload), Some(GpuCompose), cpu, cpu, gone],
            ),
            (Texture, NEW, [Some(GpuReadback), cpu, cpu, cpu, gone]),
            (
                Texture,
                PAYS,
                [Some(GpuReadback), cpu, Some(GpuCompose), cpu, gone],
            ),
            (EncoderRefused, NEW, [cpu, cpu, cpu, cpu, gone]),
            (
                EncoderFailed,
                NEW,
                [Some(GpuReadback), software, cpu, software, software],
            ),
            (
                EncoderStalled,
                PAYS,
                [
                    Some(GpuReadback),
                    software,
                    Some(GpuCompose),
                    software,
                    software,
                ],
            ),
            // The published encoder goes on, by the rules for a failed song.
            (
                EncoderFailed,
                PUBLISHED,
                [Some(GpuReadback), cpu, cpu, cpu, gone],
            ),
            (
                EncoderStalled,
                PUBLISHED,
                [Some(GpuReadback), cpu, cpu, cpu, gone],
            ),
            (Parameters, PUBLISHED, [cpu, cpu, cpu, cpu, gone]),
            (MemoryInput, NEW, [cpu, cpu, cpu, cpu, gone]),
            (NoHardwareEncoder, NEW, [software; 5]),
        ] {
            for (level, expected) in Level::ALL.into_iter().zip(expected) {
                assert_eq!(
                    after(level, cause, &[], now),
                    expected,
                    "{level:?} {cause:?} {now:?}"
                );
            }
        }
        for cause in CAUSES {
            for now in [NEW, PAYS, PUBLISHED] {
                assert_eq!(after(CpuSoftwareEncode, cause, &[], now), None);
            }
        }
    }

    #[test]
    fn a_device_is_recreated_once_per_output() {
        for cause in [DeviceLost, Resources, DeviceTimeout] {
            for level in [GpuFull, GpuReadback, GpuUpload, GpuCompose] {
                assert_eq!(after(level, cause, &[], NEW), Some(level));
                let again = Step {
                    from: level.into(),
                    to: level.into(),
                    cause,
                };
                assert_eq!(after(level, cause, &[again], NEW), Some(CpuHardwareEncode));
                // Another level does not earn a second one.
                let moved = Step {
                    from: GpuFull.into(),
                    to: GpuUpload.into(),
                    cause: Decoder,
                };
                assert_eq!(after(GpuUpload, cause, &[moved], NEW), Some(GpuUpload));
                assert_eq!(
                    after(GpuUpload, cause, &[again, moved], NEW),
                    Some(CpuHardwareEncode)
                );
            }
        }
    }

    /// The other adapter gets the same level once. If it does not work there
    /// either, the way down is the first one's; if it does, it stays.
    #[test]
    fn a_second_adapter_is_asked_once_before_a_level_is_given_up() {
        let second = |level| Place {
            level,
            second: true,
        };
        let step = |from: Place, to: Place, cause| Step { from, to, cause };
        for (cause, below) in [
            (Unavailable, CpuHardwareEncode),
            (Decoder, GpuUpload),
            (Texture, GpuReadback),
        ] {
            let trial = second(GpuFull);
            assert_eq!(next(GpuFull.into(), cause, &[], TWO), Some(trial));
            let taken = [step(GpuFull.into(), trial, cause)];
            for failed in CAUSES {
                assert_eq!(next(trial, failed, &taken, TWO), Some(below.into()));
            }
            let proved = Situation {
                proved: true,
                ..TWO
            };
            assert_eq!(
                next(trial, Decoder, &taken, proved),
                Some(second(GpuUpload))
            );
            assert_eq!(
                next(trial, Unavailable, &taken, proved),
                Some(CpuHardwareEncode.into()),
                "a level without a device has no adapter"
            );
        }
        // A lost device is recreated on its own adapter first.
        let first: Place = GpuUpload.into();
        let again = step(first, first, DeviceLost);
        assert_eq!(next(first, DeviceLost, &[], TWO), Some(first));
        assert_eq!(
            next(first, DeviceLost, &[again], TWO),
            Some(second(GpuUpload))
        );
        let trial = step(first, second(GpuUpload), DeviceLost);
        assert_eq!(
            next(second(GpuUpload), DeviceLost, &[again, trial], TWO),
            Some(CpuHardwareEncode.into())
        );
        // The encoder's own failures are not an adapter's, nor is there time.
        assert_eq!(
            next(GpuFull.into(), EncoderStalled, &[], TWO),
            Some(GpuReadback.into())
        );
        let late = Situation {
            hurried: true,
            ..TWO
        };
        assert_eq!(
            next(GpuFull.into(), Decoder, &[], late),
            Some(CpuHardwareEncode.into())
        );
    }

    /// Whatever fails in whatever order, an output never moves up and ends
    /// within the attempts of one start.
    #[test]
    fn every_order_of_failures_ends() {
        fn walk(at: Place, taken: &mut Vec<Step>, now: Situation, longest: &mut usize) {
            *longest = (*longest).max(taken.len() + 1);
            for cause in CAUSES {
                let Some(to) = next(at, cause, taken, now) else {
                    continue;
                };
                assert!(to.level >= at.level, "{at:?} {cause:?} {to:?}");
                assert!(to.level.uses_gpu() || !to.second);
                taken.push(Step {
                    from: at,
                    to,
                    cause,
                });
                walk(to, taken, now, longest);
                taken.pop();
            }
        }
        for bits in 0..16 {
            let now = Situation {
                published: bits & 1 != 0,
                hurried: false,
                compose_pays: bits & 2 != 0,
                other_adapter: bits & 4 != 0,
                proved: bits & 8 != 0,
            };
            let mut longest = 0;
            walk(GpuFull.into(), &mut Vec::new(), now, &mut longest);
            assert!(longest <= MAX_ATTEMPTS, "{now:?}: {longest}");
            if now.compose_pays && now.other_adapter && !now.published {
                assert_eq!(longest, MAX_ATTEMPTS, "the bound is exact");
            }
        }
    }

    #[test]
    fn no_time_left_means_no_further_trial_on_the_gpu() {
        let late = Situation {
            hurried: true,
            compose_pays: true,
            ..TWO
        };
        for level in Level::ALL {
            for cause in CAUSES {
                assert!(after(level, cause, &[], late).is_none_or(|to| !to.uses_gpu()));
            }
        }
        assert_eq!(
            after(CpuHardwareEncode, EncoderStalled, &[], late),
            Some(CpuSoftwareEncode)
        );
    }

    #[test]
    fn an_output_starts_no_better_than_the_last_one_that_worked() {
        let at = |level, second| Place { level, second };
        for (asked, worked, begins) in [
            (None, None, at(GpuFull, false)),
            (Some(GpuUpload), None, at(GpuUpload, false)),
            (None, Some(at(GpuReadback, true)), at(GpuReadback, true)),
            (
                Some(GpuFull),
                Some(at(GpuUpload, false)),
                at(GpuUpload, false),
            ),
            (
                Some(CpuSoftwareEncode),
                Some(at(GpuFull, true)),
                at(CpuSoftwareEncode, false),
            ),
        ] {
            assert_eq!(start(asked, worked), begins);
        }
    }

    #[test]
    fn names_and_numbers_are_stable() {
        for (level, number) in Level::ALL.into_iter().zip(1..) {
            assert_eq!(level.wire(), number);
            assert_eq!(Level::from_wire(number), Some(level));
            assert_eq!(Level::from_name(level.name()), Some(level));
        }
        assert_eq!((Level::from_wire(0), Level::from_wire(7)), (None, None));
        assert_eq!(Level::from_name("gpu"), None);
        let names: std::collections::HashSet<_> = CAUSES.iter().map(|c| c.name()).collect();
        assert_eq!(names.len(), CAUSES.len());
    }
}
