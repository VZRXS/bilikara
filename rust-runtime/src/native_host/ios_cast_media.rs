//! Only the app's embedded framework can supply iOS receiver media. Local
//! WebKit and cache/loudness routing keep their own existing capabilities.
use std::path::{Path, PathBuf};

#[cfg(target_os = "ios")]
use std::sync::OnceLock;

const FRAMEWORK_BINARY: &str = "Frameworks/BilikaraMedia.framework/BilikaraMedia";

fn bundle_binary(bundle: &Path) -> Result<PathBuf, &'static str> {
    if !bundle.is_absolute() || bundle.extension().and_then(|ext| ext.to_str()) != Some("app") {
        return Err("companion_load_failed");
    }
    let bundle = bundle.canonicalize().map_err(|_| "companion_load_failed")?;
    let binary = bundle.join(FRAMEWORK_BINARY);
    let resolved = binary.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "companion_not_available"
        } else {
            "companion_load_failed"
        }
    })?;
    if binary != resolved || !resolved.is_file() {
        return Err("companion_load_failed");
    }
    Ok(resolved)
}

#[cfg(target_os = "ios")]
static COMPANION: OnceLock<Result<PathBuf, &'static str>> = OnceLock::new();

/// The native application passes the directory containing its installed
/// executable once before the Host starts. Missing optional media stays local.
#[cfg(target_os = "ios")]
pub fn configure_ios_cast_media(bundle: &Path) {
    use crate::experimental_libav::{LibavMetadataProbe, ProbeError};

    COMPANION.get_or_init(|| {
        let binary = bundle_binary(bundle)?;
        // SAFETY: the signed app's bundled code, never a media or HTTP path.
        let probe = unsafe { LibavMetadataProbe::load(&binary) }.map_err(|error| match error {
            ProbeError::NegotiationFailed(_) => "companion_negotiation_failed",
            _ => "companion_load_failed",
        })?;
        if !probe.cast_mux_available() {
            return Err("companion_remux_unavailable");
        }
        Ok(binary)
    });
}

#[cfg(target_os = "ios")]
pub(super) fn companion() -> Result<&'static Path, &'static str> {
    COMPANION
        .get()
        .ok_or("companion_not_available")?
        .as_ref()
        .map(PathBuf::as_path)
        .map_err(|reason| *reason)
}

#[cfg(all(test, unix))]
#[test]
fn embedded_cast_framework_rejects_an_external_binary() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("bilikara-ios-cast-{}-{unique}", std::process::id()));
    let bundle = directory.join("bilikara.app");
    let binary = bundle.join(FRAMEWORK_BINARY);
    std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
    assert_eq!(bundle_binary(&bundle), Err("companion_not_available"));
    let outside = directory.join("foreign-library");
    std::fs::write(&outside, b"fixture").unwrap();
    std::os::unix::fs::symlink(&outside, &binary).unwrap();
    assert_eq!(bundle_binary(&bundle), Err("companion_load_failed"));
    std::fs::remove_file(&binary).unwrap();
    std::fs::write(&binary, b"fixture").unwrap();
    assert_eq!(
        bundle_binary(&bundle).unwrap(),
        binary.canonicalize().unwrap()
    );
    std::fs::remove_dir_all(directory).unwrap();
}
