// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Internal switches for the ways a composited cast is made. Rust reads them
//! once per published output; the companion only sees what the request allows.
use bilikara_rust::composite_ladder::Level;
use bilikara_rust::overlay_ladder::OverlayLevel;
use std::ffi::OsStr;
use std::sync::atomic::{AtomicU8, Ordering};

/// Transcode paths with a switch. The GPU goes first wherever there is a backend
/// for it, in every package.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    /// Work on the GPU where the platform has a backend, one level after the
    /// other (`composite_ladder`).
    pub gpu: bool,
    /// Offer NV12 to Windows' hardware H.264 encoder. The GPU needs it too:
    /// pauses and cards of the same stream come from system memory and must
    /// reach the same encoder.
    pub mf_nv12: bool,
    /// The level a test begins at instead of the best one.
    pub level: Option<Level>,
}
impl Switches {
    pub fn read() -> Self {
        let on = |name: &str, usual| enabled(std::env::var_os(name).as_deref(), usual);
        let gpu = on("BILIKARA_CAST_GPU", GPU_FIRST);
        Self {
            gpu,
            mf_nv12: gpu || on("BILIKARA_CAST_MF_NV12", false),
            level: std::env::var("BILIKARA_CAST_GPU_LEVEL")
                .ok()
                .and_then(|name| Level::from_name(&name)),
        }
    }
}
/// The systems with a backend behind `composite_gpu.h`. Android shares textures by
/// itself, and Linux has none.
const GPU_FIRST: bool = cfg!(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios"
));
/// `on` and `off` decide; anything else keeps what is usual.
fn enabled(value: Option<&OsStr>, usual: bool) -> bool {
    match value.and_then(OsStr::to_str) {
        Some("on") => true,
        Some("off") => false,
        _ => usual,
    }
}

/// The lowest level an output of this process had to step down to: a new one
/// does not start above it before the Host restarts.
static CEILING: AtomicU8 = AtomicU8::new(OverlayLevel::ALL.len() as u8 - 1);

/// Where the next output starts to bring its overlay onto the picture.
/// `BILIKARA_CAST_GPU_LEVEL` names a level for tests, even one that failed.
pub(crate) fn overlay_level() -> OverlayLevel {
    let value = |name| std::env::var_os(name);
    first_level(
        value("BILIKARA_CAST_GPU_LEVEL").as_deref(),
        value("BILIKARA_CAST_SKIA").as_deref(),
        value("BILIKARA_CAST_LAYERS").as_deref(),
        OverlayLevel::ALL[usize::from(CEILING.load(Ordering::Relaxed))],
        cfg!(feature = "cast-skia"),
    )
}
pub(crate) fn overlay_ceiling(level: OverlayLevel) {
    CEILING.fetch_min(level as u8, Ordering::Relaxed);
}
fn first_level(
    forced: Option<&OsStr>,
    skia: Option<&OsStr>,
    layers: Option<&OsStr>,
    ceiling: OverlayLevel,
    built: bool,
) -> OverlayLevel {
    let forced = forced.and_then(|name| {
        let named = |level: &OverlayLevel| name == level.name();
        OverlayLevel::ALL.into_iter().find(named)
    });
    let off = |value: Option<&OsStr>| value.is_some_and(|v| v == "off");
    let best = match built && !off(skia) {
        true => OverlayLevel::Skia,
        false => OverlayLevel::Regional,
    };
    let level = forced.unwrap_or(ceiling).min(best);
    match off(layers) {
        true => OverlayLevel::Whole,
        false => level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use OverlayLevel::*;

    #[test]
    fn only_a_build_with_skia_starts_there_and_a_failed_level_is_not_tried_again() {
        let [off, on] = ["off", "on"].map(|v| Some(OsStr::new(v)));
        for (forced, skia, layers, ceiling, built, expected) in [
            (None, None, None, Skia, false, Regional),
            (None, None, None, Skia, true, Skia),
            // The switch cannot add what the build does not contain.
            (None, on, None, Skia, false, Regional),
            (None, off, None, Skia, true, Regional),
            (None, None, None, Regional, true, Regional),
            (None, None, None, Whole, false, Whole),
            (None, None, off, Skia, true, Whole),
            (Some("skia"), None, None, Whole, true, Skia),
            (Some("skia"), None, None, Whole, false, Regional),
            (Some("gles2_whole"), None, None, Skia, true, Whole),
            (Some("gpu_full"), None, None, Skia, true, Skia),
        ] {
            let level = first_level(forced.map(OsStr::new), skia, layers, ceiling, built);
            assert_eq!(
                level, expected,
                "{forced:?} {skia:?} {layers:?} {ceiling:?} {built}"
            );
        }
    }

    #[test]
    fn a_switch_decides_and_anything_else_keeps_what_is_usual() {
        for usual in [false, true] {
            assert_eq!(enabled(None, usual), usual);
            assert!(enabled(Some(OsStr::new("on")), usual));
            assert!(!enabled(Some(OsStr::new("off")), usual));
            for unknown in ["", "1", "ON", "true"] {
                let value = Some(OsStr::new(unknown));
                assert_eq!(enabled(value, usual), usual, "{unknown}");
            }
        }
    }
}
