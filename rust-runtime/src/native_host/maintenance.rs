// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Remove only native-owned, no-longer-referenced immutable cache generations.
//! No recursive deletion of the cache root and no following directory symlinks.
use super::*;

#[cfg(test)]
pub(super) fn collect(root: &Path, include_staging: bool) -> std::io::Result<usize> {
    collect_checked(root, include_staging, &Default::default())
}

pub(super) fn collect_checked(
    root: &Path,
    include_staging: bool,
    cleanup: &local_video::protection::Cleanup,
) -> std::io::Result<usize> {
    reclaim_derived(root, include_staging, cleanup);
    if include_staging {
        with_app(|app| {
            app.open_artifact_lifetime(root).map_err(storage_error)?;
            Ok(())
        })
        .map_err(|_| std::io::Error::other("native cache recovery failed"))?;
        let mut collected = 0;
        for area in [".retired", "artifacts", ".staging"] {
            if !cleanup.enter(&root.join(area)) {
                continue;
            }
            crate::app_state::artifact_lifetime::recover_native_artifacts(root, area, |path| {
                cleanup.permits(path)
            })?;
            collected += crate::app_state::artifact_lifetime::collect_artifacts(None)?;
        }
        return Ok(collected);
    }
    crate::app_state::artifact_lifetime::collect_artifacts(None)
}

/// Audio for headphones and, when the Host starts, what a cast left behind that
/// ended with the process. Files in use have a lease and stay.
fn reclaim_derived(root: &Path, starting: bool, cleanup: &local_video::protection::Cleanup) {
    use crate::experimental_libav::cast_mux::CastSession;
    CastSession::recover_checked(root, true, |path| cleanup.permits(path));
    if starting {
        CastSession::recover_checked(root, false, |path| cleanup.permits(path));
    }
}

fn storage_error(_: std::io::Error) -> ApiError {
    ApiError::new(503, "cache_storage", "无法回收旧媒体缓存")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_removes_what_an_ended_cast_left() {
        let root = std::env::temp_dir().join(format!("bilikara-reclaim-{}", std::process::id()));
        let left = |area: &str| root.join(area).join("0123456789abcdef0123456789abcdef");
        for area in [".cast", ".ear"] {
            std::fs::create_dir_all(left(area)).unwrap();
            std::fs::write(left(area).join("song.part"), b"media").unwrap();
        }
        reclaim_derived(&root, false, &Default::default());
        assert_eq!(
            (left(".ear").exists(), left(".cast").exists()),
            (false, true)
        );
        reclaim_derived(&root, true, &Default::default());
        assert!(!left(".cast").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
