//! Internal switches for transcode paths that no device has confirmed yet.
//! Rust reads them once per published output; the companion only sees what
//! the request allows.
pub use crate::experimental_libav::live_audio::composite::Switches;
use std::ffi::OsStr;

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

#[cfg(test)]
mod tests {
    use super::*;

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
