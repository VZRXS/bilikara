// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! How the Android compositor brings the overlay onto the picture, best first,
//! and what follows a failure. The platform only runs the level it is given
//! and says what failed.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverlayLevel {
    /// GLES 2, the whole picture uploaded for every change.
    Whole,
    /// GLES 2, only what changed uploaded.
    #[default]
    Regional,
    /// Drawn on the GPU by Skia, with the video blurred behind panels.
    Skia,
}
impl OverlayLevel {
    pub const ALL: [Self; 3] = [Self::Whole, Self::Regional, Self::Skia];
    pub fn name(self) -> &'static str {
        match self {
            Self::Whole => "gles2_whole",
            Self::Regional => "gles2_regional",
            Self::Skia => "skia",
        }
    }
}

/// The first Android version Skia is used on.
pub const SKIA_API_LEVEL: i32 = 26;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayFault {
    /// The system is older than the level supports.
    SystemVersion,
    Initialization,
    Draw,
    /// The graphics context is gone, whoever used it.
    ContextLost,
    Upload,
}
impl OverlayFault {
    pub const ALL: [Self; 5] = [
        Self::SystemVersion,
        Self::Initialization,
        Self::Draw,
        Self::ContextLost,
        Self::Upload,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::SystemVersion => "system_version",
            Self::Initialization => "initialization",
            Self::Draw => "draw",
            Self::ContextLost => "gpu_context_lost",
            Self::Upload => "upload",
        }
    }
}

/// The level after `fault` on `ran`; `None` leaves only another codec pair.
/// A lost context is created once more at the same level: `losses` counts them
/// in this output, this one included. Below Skia it says nothing about the
/// overlay, so the level stays.
pub fn next_overlay_level(
    ran: OverlayLevel,
    fault: OverlayFault,
    losses: u32,
) -> Option<OverlayLevel> {
    match (ran, fault) {
        (OverlayLevel::Skia, OverlayFault::ContextLost) if losses <= 1 => Some(ran),
        (OverlayLevel::Skia, _) => Some(OverlayLevel::Regional),
        (_, OverlayFault::ContextLost) => Some(ran),
        (OverlayLevel::Regional, _) => Some(OverlayLevel::Whole),
        (OverlayLevel::Whole, _) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::OverlayFault::*;
    use super::OverlayLevel::*;
    use super::*;

    #[test]
    fn every_failure_has_one_step_and_none_goes_up() {
        for (ran, fault, losses, expected) in [
            (Skia, SystemVersion, 0, Some(Regional)),
            (Skia, Initialization, 0, Some(Regional)),
            (Skia, Draw, 0, Some(Regional)),
            (Skia, ContextLost, 1, Some(Skia)),
            (Skia, ContextLost, 2, Some(Regional)),
            (Skia, Upload, 0, Some(Regional)),
            (Regional, Upload, 0, Some(Whole)),
            (Regional, ContextLost, 5, Some(Regional)),
            (Whole, ContextLost, 5, Some(Whole)),
            (Whole, Upload, 0, None),
        ] {
            assert_eq!(next_overlay_level(ran, fault, losses), expected);
        }
        for ran in OverlayLevel::ALL {
            for fault in OverlayFault::ALL {
                for losses in 0..4 {
                    let next = next_overlay_level(ran, fault, losses);
                    assert!(next.is_none_or(|next| next <= ran), "{ran:?} {fault:?}");
                    assert!(
                        next != Some(ran) || fault == ContextLost,
                        "only a lost context may repeat: {ran:?} {fault:?}"
                    );
                }
            }
        }
    }
}
