// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Capture the stamp of the bytes we verified, never a later occupant of
//! the destination path. Same-directory rename preserves this stamp.
use super::*;
use std::io::Seek;

#[cfg(windows)]
fn identity(file: &File) -> io::Result<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns this live handle; info is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

#[cfg(windows)]
fn after_close(file: File, path: &Path) -> io::Result<fs::Metadata> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    };
    let id = identity(&file)?;
    drop(file);
    // Request metadata only, without following a substituted link.
    let current = File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if identity(&current)? != id {
        return Err(io::ErrorKind::InvalidData.into());
    }
    current.metadata()
}

#[cfg(not(windows))]
fn after_close(file: File, path: &Path) -> io::Result<fs::Metadata> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(unix)]
    let before = file.metadata()?;
    drop(file);
    let m = fs::symlink_metadata(path)?;
    #[cfg(unix)]
    if (before.dev(), before.ino()) != (m.dev(), m.ino()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(m)
}

fn verify(file: &mut File, chunk: &[u8], name: &str) -> io::Result<Stamp> {
    let mut read = Vec::with_capacity(chunk.len() + 1);
    file.rewind()?;
    Read::by_ref(file)
        .take(chunk.len() as u64 + 1)
        .read_to_end(&mut read)?;
    let m = from_metadata(&file.metadata()?, 0)?;
    if read != chunk
        || m.len != chunk.len() as u64
        || format!("{:x}.part", Sha256::digest(&read)) != name
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(m)
}

impl NativeHostStorage {
    pub(in crate::native_host_storage) fn verify_pending(
        &self,
        mut file: File,
        path: &Path,
        chunk: &[u8],
        name: &str,
    ) -> Result<(), NativeStorageError> {
        #[cfg(test)]
        if self.fault == Some(upgrade::Fault::CorruptPending) {
            file.set_len(0).unwrap();
        }
        let error = |e: io::Error| {
            if e.kind() == io::ErrorKind::InvalidData {
                NativeStorageError::new(
                    "native_storage_invalid",
                    "Pending record verification failed; previous checkpoint retained",
                )
            } else {
                NativeStorageError::io("Check pending record", e)
            }
        };
        let mut checked = verify(&mut file, chunk, name).map_err(error)?;
        let meta = after_close(file, path).map_err(error)?;
        let observed = from_metadata(&meta, 0).map_err(error)?;
        #[cfg(test)]
        if self.fault == Some(upgrade::Fault::StampMismatch) {
            checked.modified = SystemTime::UNIX_EPOCH;
        }
        if checked.len != observed.len || checked.modified != observed.modified {
            let count = &self.integrity.stamp_rechecks;
            count.set(count.get().saturating_add(1));
            eprintln!("[native-storage] pending file attributes changed at close; verifying again");
            let mut input = private_options().read(true).open(path).map_err(error)?;
            checked = verify(&mut input, chunk, name).map_err(error)?;
        }
        self.integrity
            .verified
            .borrow_mut()
            .insert(name.to_owned(), checked);
        Ok(())
    }
}
