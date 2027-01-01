// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Offline import boundaries. The destination's local authority stays on
//! this device. An external selection can never supply a grant or index.
use super::{protection::Operation, storage};
use crate::native_host_storage::{
    sync_directory,
    tree::{data_tree, directory},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, File},
    path::Path,
};

pub(crate) fn guard(data: &Path, paths: &[&Path]) -> Result<(), String> {
    super::protection::check_paths(data, paths, Operation::Import).map_err(|e| e.code().to_owned())
}

pub(crate) fn guard_source(data: &Path, source: &Path, removing: bool) -> Result<(), String> {
    let op = if removing {
        Operation::Import
    } else {
        Operation::ReadSource
    };
    super::protection::check_path(data, source, op).map_err(|e| e.code().to_owned())
}

fn private(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    name == storage::TABLE
        || name == super::cover::DIRECTORY
        || name == storage::PREVIOUS
        || name == storage::BEFORE_GRANT
        || name == storage::DAMAGED
        || name.starts_with(storage::ARCHIVE)
        || name.starts_with("local-video-index-")
        || name.starts_with(".local-videos-") && name.ends_with(".pending")
}

/// Both destinations are newly created private directories. Don't follow a
/// changed input and never overwrite a sibling, even on a case-folding disk.
fn copy_regular(from: &Path, to: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(from).map_err(|_| "read_failed")?;
    if !meta.is_file() {
        return Err("read_failed".into());
    }
    let mut input = File::options();
    input.read(true);
    let mut output = File::options();
    output.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        input.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        output.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        input.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut input = input.open(from).map_err(|_| "read_failed")?;
    if !input.metadata().is_ok_and(|m| m.is_file()) {
        return Err("read_failed".into());
    }
    let mut output = output.open(to).map_err(|_| "write_failed")?;
    std::io::copy(&mut input, &mut output).map_err(|_| "write_failed")?;
    output.sync_all().map_err(|_| "write_failed")?;
    fs::set_permissions(to, meta.permissions()).map_err(|_| "write_failed".to_owned())
}

/// Preserve the original whole-tree copy and fingerprint for ordinary native
/// imports. For a library with private sidecars, hash each retained child by
/// the original walker, including permissions, contents, names and file type.
/// The before, copy, after and cleanup stamps use the same selection.
pub(crate) fn native_tree(data: &Path, to: Option<&Path>) -> Result<Vec<u8>, String> {
    let Ok(root) = fs::symlink_metadata(data) else {
        return data_tree(data, to, true);
    };
    if !root.is_dir() {
        return data_tree(data, to, true);
    }
    let mut children = fs::read_dir(data).map_err(|_| "Cannot read native source; ensure cloud files are available locally; source unchanged")?
        .map(|e| e.map(|e| e.file_name())).collect::<Result<Vec<_>,_>>()
        .map_err(|_| "Cannot enumerate native source")?;
    if !children.iter().any(|name| private(name)) {
        return data_tree(data, to, true);
    }
    children.sort();
    let mut hash = Sha256::new();
    hash.update(b"native-import-without-local-grants-v1");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        hash.update(root.permissions().mode().to_le_bytes());
    }
    for name in children {
        if name == "host-state.lock" {
            continue;
        }
        let path = data.join(&name);
        let meta = fs::symlink_metadata(&path).map_err(|_| "read_failed")?;
        if meta.is_symlink() || !(meta.is_dir() || meta.is_file()) {
            return Err("read_failed".into());
        }
        // Include private bytes in change detection for --remove-source, but
        // never copy them or make import success depend on their schema.
        let target = to.filter(|_| !private(&name)).map(|dir| dir.join(&name));
        let stamp = if let Some(target) = target.as_deref() {
            if meta.is_dir() {
                directory(target)?;
                data_tree(&path, Some(target), false)?
            } else {
                copy_regular(&path, target)?;
                data_tree(target, None, false)?
            }
        } else {
            data_tree(&path, None, false)?
        };
        hash.update((name.as_encoded_bytes().len() as u64).to_le_bytes());
        hash.update(name.as_encoded_bytes());
        hash.update(stamp);
    }
    if let Some(to) = to {
        fs::set_permissions(to, root.permissions()).map_err(|_| "write_failed")?;
        sync_directory(to).map_err(|_| "write_failed")?;
    }
    Ok(hash.finalize().to_vec())
}

pub(crate) fn retain_local(data: &Path, stage: &Path) -> Result<(), String> {
    // Preserve both local generations, unparseable evidence and a persistent
    // damaged marker. Copying bytes must not depend on parsing a private index.
    let children = match fs::read_dir(data) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("read_failed".into()),
    };
    let mut copied = false;
    for child in children {
        let child = child.map_err(|_| "read_failed")?;
        let name = child.file_name();
        if private(&name)
            && !name.eq_ignore_ascii_case(super::cover::DIRECTORY)
            && !name.to_string_lossy().ends_with(".pending")
        {
            copy_regular(&child.path(), &stage.join(name))?;
            copied = true;
        }
    }
    if copied {
        sync_directory(stage).map_err(|_| "write_failed")?;
    }
    Ok(())
}
