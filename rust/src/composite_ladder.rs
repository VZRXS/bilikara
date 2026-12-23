//! Where the parts of a composited cast run on libav's platforms (Windows,
//! macOS and iOS), and where to go when one of them fails.
//!
//! A level is three choices: the decoder, the compositor and what the encoder
//! is given. A failure replaces the part it names, first by another GPU
//! arrangement; the processor composes only when no graphics device is left.
//! The companion runs the level it is asked for and says what failed.

/// Runs of one start, the first included: every level below another once, and
/// one repetition on a new device.
pub const MAX_ATTEMPTS: usize = 6;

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

/// One move, or the repetition on a new device where both levels are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub from: Level,
    pub to: Level,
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
}

/// Where an output begins: at the best level, or the one a test asks for, but
/// never above what last worked in this process.
pub fn start(asked: Option<Level>, worked: Option<Level>) -> Level {
    asked.max(worked).unwrap_or(Level::GpuFull)
}

/// The level to run after `level` failed, or `None` when only the rules for a
/// failed song are left. `taken` are the steps of this output so far.
pub fn next(level: Level, cause: Cause, taken: &[Step], now: Situation) -> Option<Level> {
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
    };
    const PAYS: Situation = Situation {
        compose_pays: true,
        ..NEW
    };
    const PUBLISHED: Situation = Situation {
        published: true,
        ..NEW
    };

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
                    next(level, cause, &[], now),
                    expected,
                    "{level:?} {cause:?} {now:?}"
                );
            }
        }
        for cause in CAUSES {
            for now in [NEW, PAYS, PUBLISHED] {
                assert_eq!(next(CpuSoftwareEncode, cause, &[], now), None);
            }
        }
    }

    #[test]
    fn a_device_is_recreated_once_per_output() {
        for cause in [DeviceLost, Resources, DeviceTimeout] {
            for level in [GpuFull, GpuReadback, GpuUpload, GpuCompose] {
                assert_eq!(next(level, cause, &[], NEW), Some(level));
                let again = Step {
                    from: level,
                    to: level,
                    cause,
                };
                assert_eq!(next(level, cause, &[again], NEW), Some(CpuHardwareEncode));
                // Another level does not earn a second one.
                let moved = Step {
                    from: GpuFull,
                    to: GpuUpload,
                    cause: Decoder,
                };
                assert_eq!(next(GpuUpload, cause, &[moved], NEW), Some(GpuUpload));
                assert_eq!(
                    next(GpuUpload, cause, &[again, moved], NEW),
                    Some(CpuHardwareEncode)
                );
            }
        }
    }

    /// Whatever fails in whatever order, an output never moves up and ends
    /// within the attempts of one start.
    #[test]
    fn every_order_of_failures_ends() {
        fn walk(level: Level, taken: &mut Vec<Step>, now: Situation, longest: &mut usize) {
            *longest = (*longest).max(taken.len() + 1);
            for cause in CAUSES {
                let Some(to) = next(level, cause, taken, now) else {
                    continue;
                };
                assert!(to >= level, "{level:?} {cause:?} {to:?}");
                taken.push(Step {
                    from: level,
                    to,
                    cause,
                });
                walk(to, taken, now, longest);
                taken.pop();
            }
        }
        for published in [false, true] {
            for compose_pays in [false, true] {
                let mut longest = 0;
                let now = Situation {
                    published,
                    hurried: false,
                    compose_pays,
                };
                walk(GpuFull, &mut Vec::new(), now, &mut longest);
                assert!(longest <= MAX_ATTEMPTS, "{now:?}: {longest}");
                if compose_pays && !published {
                    assert_eq!(longest, MAX_ATTEMPTS, "the bound is exact");
                }
            }
        }
    }

    #[test]
    fn no_time_left_means_no_further_trial_on_the_gpu() {
        let late = Situation {
            hurried: true,
            compose_pays: true,
            published: false,
        };
        for level in Level::ALL {
            for cause in CAUSES {
                assert!(next(level, cause, &[], late).is_none_or(|to| !to.uses_gpu()));
            }
        }
        assert_eq!(
            next(CpuHardwareEncode, EncoderStalled, &[], late),
            Some(CpuSoftwareEncode)
        );
    }

    #[test]
    fn an_output_starts_no_better_than_the_last_one_that_worked() {
        assert_eq!(start(None, None), GpuFull);
        assert_eq!(start(Some(GpuUpload), None), GpuUpload);
        assert_eq!(start(None, Some(GpuReadback)), GpuReadback);
        assert_eq!(start(Some(GpuFull), Some(GpuUpload)), GpuUpload);
        assert_eq!(
            start(Some(CpuSoftwareEncode), Some(GpuFull)),
            CpuSoftwareEncode
        );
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
