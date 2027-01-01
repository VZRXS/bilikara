// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Read-only startup routing shared by the desktop shell and the Host.
//! No copy selection, recovery or deletion is authorized here.
use std::{fs, io, path::Path};

pub(crate) const COPIES: &str = "upgrade-backups";
pub(crate) const JOURNAL: &str = "host-state.upgrade";
pub(crate) const CHECKPOINT_FILE: &str = "host-state.json";

/// Keep the Host on the original directory for journal recovery or a
/// protected missing checkpoint. Access errors must not redirect it either.
pub(crate) fn unfinished(directory: &Path) -> bool {
    if !matches!(fs::symlink_metadata(directory.join(JOURNAL)), Err(e) if e.kind() == io::ErrorKind::NotFound)
    {
        return true;
    }
    match fs::symlink_metadata(directory.join(CHECKPOINT_FILE)) {
        Ok(_) => false,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            has_upgrade_files(directory).unwrap_or(true)
        }
        Err(_) => true,
    }
}

/// Evidence only, never authority to restore or remove anything. A manual
/// directory or an interrupted first save alone is not an upgraded library.
pub(super) fn has_upgrade_files(directory: &Path) -> io::Result<bool> {
    let parent = directory.join(COPIES);
    match fs::symlink_metadata(&parent) {
        Ok(meta) if meta.is_dir() => (),
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    }
    for entry in fs::read_dir(parent)? {
        let entry = entry?.file_name();
        let text = entry.to_string_lossy();
        let name = text.trim_start_matches('.');
        if (name.starts_with("pre-local-v") || name.starts_with("pre-stats-v"))
            && name
                .split('-')
                .nth(3)
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
