// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Same complete-directory walk for offline import and checkpoint rollback.
use super::*;
use std::collections::BTreeSet;

#[cfg(test)]
thread_local! {
    pub(super) static CONTENT_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static CONTENT_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

const CREATE_DIRECTORY: &str = "Cannot create private import staging directory";

/// Keep the existing offline import text while retaining a typed write
/// failure for callers that stage an upgrade backup.
#[derive(Debug)]
pub(super) struct WalkError {
    message: &'static str,
    pub(super) space_failure: bool,
}

impl WalkError {
    fn write(message: &'static str, error: io::Error) -> Self {
        Self {
            message,
            space_failure: out_of_space(&error),
        }
    }
}

impl From<&'static str> for WalkError {
    fn from(message: &'static str) -> Self {
        Self {
            message,
            space_failure: false,
        }
    }
}

#[cfg(feature = "native-host")]
pub(crate) fn directory(path: &Path) -> Result<(), String> {
    create_private(path).map_err(|_| CREATE_DIRECTORY.into())
}

pub(super) fn create_private(path: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path)
}

pub(crate) fn data_tree(
    data: &Path,
    copy_to: Option<&Path>,
    skip_storage_lock: bool,
) -> Result<Vec<u8>, String> {
    walk::<false>(data, copy_to, (skip_storage_lock, false), None)
        .map(|v| v.0)
        .map_err(|e| e.message.to_owned())
}

pub(crate) fn snapshot(
    data: &Path,
    copy_to: Option<&Path>,
    skip_storage_lock: bool,
) -> Result<(Vec<u8>, u64), String> {
    walk::<false>(data, copy_to, (skip_storage_lock, true), None).map_err(|e| e.message.to_owned())
}

/// Only the named files, and the directories on the way to them. A copy of
/// them has the same fingerprint under `snapshot`.
pub(super) fn archive(
    data: &Path,
    copy_to: Option<&Path>,
    files: &BTreeSet<PathBuf>,
) -> Result<(Vec<u8>, u64), WalkError> {
    walk::<false>(data, copy_to, (true, true), Some(files))
}

// This fingerprint is only a cheap filter. Never authorize reuse or deletion
// from timestamps, even if the filesystem provides nanosecond precision.
pub(super) fn rollback_stamp(data: &Path) -> Result<String, String> {
    walk::<true>(data, None, (true, false), None)
        .map(|(digest, _)| format!("{:x}", Sha256::digest(digest)))
        .map_err(|e| e.message.to_owned())
}

fn walk<const STAMPS: bool>(
    data: &Path,
    copy_to: Option<&Path>,
    skip: (bool, bool),
    only: Option<&BTreeSet<PathBuf>>,
) -> Result<(Vec<u8>, u64), WalkError> {
    #[allow(clippy::too_many_arguments)]
    fn visit<const STAMPS: bool>(
        root: &Path,
        relative: &Path,
        to: Option<&Path>,
        depth: usize,
        hash: &mut Sha256,
        size: &mut u64,
        skip: (bool, bool),
        only: Option<&BTreeSet<PathBuf>>,
    ) -> Result<(), WalkError> {
        if depth > 64 {
            return Err("Native data nesting exceeds the import limit; source unchanged".into());
        }
        let path = if relative.as_os_str().is_empty() {
            // A final separator would dereference a Windows junction.
            match (root.parent(), root.file_name()) {
                (Some(parent), Some(leaf)) => parent.join(leaf),
                _ => root.to_path_buf(),
            }
        } else {
            root.join(relative)
        };
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| "Cannot inspect native source; source unchanged")?;
        // std treats name surrogates (including Windows junctions) as
        // links. Non-redirecting cloud attributes are safe to read.
        if meta.file_type().is_symlink() || (!meta.is_file() && !meta.is_dir()) {
            return Err(
                "Native source contains a link or junction or special file; source unchanged"
                    .into(),
            );
        }
        hash.update((relative.as_os_str().as_encoded_bytes().len() as u64).to_le_bytes());
        hash.update(relative.as_os_str().as_encoded_bytes());
        hash.update([u8::from(meta.is_dir())]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            hash.update((meta.permissions().mode() & 0o777).to_le_bytes());
        }
        if meta.is_dir() {
            if let Some(to) = to
                && !relative.as_os_str().is_empty()
            {
                create_private(&to.join(relative))
                    .map_err(|e| WalkError::write(CREATE_DIRECTORY, e))?;
            }
            let mut children = fs::read_dir(&path)
                .map_err(|_| "Cannot read native source; ensure cloud files are available locally; source unchanged")?
                .map(|entry| entry.map(|e| e.file_name()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Cannot enumerate native source")?;
            children.sort();
            for child in children {
                if STAMPS && relative.as_os_str().is_empty() && child == "cache" {
                    // A rollback never contains this at creation. The old Host
                    // used this directory, so don't even enumerate its media.
                    return Err("Media added to rollback copy".into());
                }
                if relative.as_os_str().is_empty()
                    && ((skip.0 && child == "host-state.lock") || (skip.1 && child == "cache"))
                {
                    continue;
                }
                let child = relative.join(child);
                if only.is_some_and(|files| !files.contains(&child)) {
                    continue;
                }
                visit::<STAMPS>(root, &child, to, depth + 1, hash, size, skip, only)?;
            }
        } else {
            *size = size.saturating_add(meta.len());
            hash.update(meta.len().to_le_bytes());
            if STAMPS {
                let modified = meta
                    .modified()
                    .map_err(|_| "Cannot inspect rollback timestamp")?
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|_| "Invalid rollback timestamp")?;
                hash.update(modified.as_nanos().to_le_bytes());
                return Ok(());
            }
            #[cfg(test)]
            CONTENT_OPENS.with(|n| n.set(n.get() + 1));
            let mut input = private_options()
                .read(true)
                .open(&path)
                .map_err(|_| "Cannot read native source; ensure cloud files are available locally; source unchanged")?;
            let mut output = to
                .map(|to| {
                    private_options()
                        .write(true)
                        .create_new(true)
                        .open(to.join(relative))
                })
                .transpose()
                .map_err(|e| WalkError::write("Cannot stage native data", e))?;
            let mut buffer = vec![0_u8; 65536];
            loop {
                let length = input
                    .read(&mut buffer)
                    .map_err(|_| "Cannot read native source; ensure cloud files are available locally; source unchanged")?;
                if length == 0 {
                    break;
                }
                #[cfg(test)]
                CONTENT_BYTES.with(|n| n.set(n.get() + length as u64));
                hash.update(&buffer[..length]);
                if let Some(file) = &mut output {
                    file.write_all(&buffer[..length])
                        .map_err(|e| WalkError::write("Cannot copy native source", e))?;
                }
            }
            if let Some(file) = output {
                file.sync_all()
                    .map_err(|e| WalkError::write("Cannot persist copied native data", e))?;
            }
        }
        if let Some(to) = to {
            fs::set_permissions(to.join(relative), meta.permissions())
                .map_err(|e| WalkError::write("Cannot preserve native data permissions", e))?;
            if meta.is_dir() {
                sync_directory(&to.join(relative)).map_err(|e| WalkError {
                    message: "Cannot persist native directory",
                    space_failure: e.is_space_failure(),
                })?;
            }
        }
        Ok(())
    }
    let mut size = 0;
    let mut hash = Sha256::new();
    visit::<STAMPS>(
        data,
        Path::new(""),
        copy_to,
        0,
        &mut hash,
        &mut size,
        skip,
        only,
    )?;
    Ok((hash.finalize().to_vec(), size))
}

#[cfg(any(windows, unix))]
#[test]
fn import_rejects_redirects_at_root_and_below() {
    let source = upgrade::Fixture::new();
    let outside = upgrade::Fixture::new();
    fs::write(outside.dir().join("original"), b"original").unwrap();
    let link = source.dir().join("link");
    #[cfg(windows)]
    {
        let status=std::process::Command::new("powershell.exe")
            .args(["-NoProfile","-NonInteractive","-Command","$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:BILIKARA_FIXTURE_LINK -Target $env:BILIKARA_FIXTURE_TARGET | Out-Null"])
            .env("BILIKARA_FIXTURE_LINK",&link)
            .env("BILIKARA_FIXTURE_TARGET",outside.dir()).status().unwrap();
        assert!(status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.dir(), &link).unwrap();
    for root in [link.clone(), link.join(""), source.dir()] {
        assert!(
            data_tree(&root, None, false)
                .unwrap_err()
                .contains("contains a link or junction")
        );
    }
    assert_eq!(
        fs::read(outside.dir().join("original")).unwrap(),
        b"original"
    );
}

#[cfg(windows)]
#[test]
fn import_accepts_non_redirecting_tags_on_root_and_child() {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            h: *mut core::ffi::c_void,
            code: u32,
            input: *const u8,
            len: u32,
            output: *mut u8,
            out_len: u32,
            returned: *mut u32,
            overlapped: *mut core::ffi::c_void,
        ) -> i32;
    }
    // Synthetic third-party GUID tag with the directory bit set. Like
    // cloud metadata it is not a name surrogate. No cloud driver needed.
    let mark = |path: &Path, tag: u32| {
        let file = File::options()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .unwrap();
        let mut buf = tag.to_le_bytes().to_vec();
        buf.extend(4u16.to_le_bytes());
        buf.extend(0u16.to_le_bytes());
        buf.extend([7; 16]);
        buf.extend([1; 4]);
        let mut returned = 0;
        // SAFETY: valid synchronous handle, input buffer and output count.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                0x900a4,
                buf.as_ptr(),
                buf.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
    };
    for root in [true, false] {
        let src = upgrade::Fixture::new();
        src.seed(3);
        let dest = upgrade::Fixture::new();
        let target = if root {
            src.dir()
        } else {
            src.dir().join("cache")
        };
        mark(&target, 0x1000_1234);
        let digest = data_tree(&src.dir(), Some(&dest.dir()), true).unwrap();
        assert_eq!(data_tree(&dest.dir(), None, true).unwrap(), digest);
    }
    let src = upgrade::Fixture::new();
    src.seed(3);
    let network = src.dir().join("host-network.json");
    mark(&network, 0x1234);
    let err = data_tree(&src.dir(), None, true).unwrap_err();
    assert!(err.contains("available locally") && err.contains("source unchanged"));
    assert_eq!(fs::symlink_metadata(network).unwrap().len(), 2);
}
