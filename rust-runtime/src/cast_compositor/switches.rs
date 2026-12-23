//! Internal switches for transcode paths that no device has confirmed yet.
//! Rust reads them once per published output; the companion only sees what
//! the request allows.
use bilikara_rust::composite_ladder::Level;
use bilikara_rust::overlay_ladder::OverlayLevel;
use std::ffi::OsStr;
use std::sync::atomic::{AtomicU8, Ordering};

/// Transcode paths no device has confirmed yet; all off by default.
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
        let on = |name: &str, built| enabled(std::env::var_os(name).as_deref(), built);
        // Phones and an application started from a file manager have no handy
        // environment: a test build can carry the default.
        let gpu = on(
            "BILIKARA_CAST_GPU",
            option_env!("BILIKARA_CAST_GPU_DEFAULT"),
        );
        Self {
            gpu,
            mf_nv12: gpu || on("BILIKARA_CAST_MF_NV12", None),
            level: std::env::var("BILIKARA_CAST_GPU_LEVEL")
                .ok()
                .and_then(|name| Level::from_name(&name)),
        }
    }
}
/// `on` and `off` decide; anything else keeps what the build says.
fn enabled(value: Option<&OsStr>, built: Option<&str>) -> bool {
    match value.and_then(OsStr::to_str) {
        Some("on") => true,
        Some("off") => false,
        _ => built == Some("on"),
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
    fn an_explicit_off_wins_and_nothing_is_on_by_itself() {
        let on = Some(OsStr::new("on"));
        let off = Some(OsStr::new("off"));
        assert!(!enabled(None, None));
        assert!(enabled(on, None) && enabled(None, Some("on")));
        assert!(!enabled(off, None) && !enabled(off, Some("on")));
        for unknown in ["", "1", "ON", "true"] {
            assert!(!enabled(Some(OsStr::new(unknown)), None), "{unknown}");
            assert!(!enabled(None, Some(unknown)), "{unknown}");
            assert!(enabled(Some(OsStr::new(unknown)), Some("on")), "{unknown}");
        }
    }
}
