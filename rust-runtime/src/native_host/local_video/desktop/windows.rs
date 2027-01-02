// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A path is used only to open the volume/share root. Every subsequent
//! component and directory listing is relative to a retained handle.
use super::super::readers::source_io;
use super::*;
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::{MetadataExt, OpenOptionsExt},
    io::{AsRawHandle, FromRawHandle},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_NO_RECALL,
            FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT,
            FileRenameInformation, NtCreateFile, NtSetInformationFile,
        },
    },
    Win32::{
        Foundation::{
            ERROR_NO_MORE_FILES, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, UNICODE_STRING,
        },
        Storage::FileSystem::*,
        System::IO::IO_STATUS_BLOCK,
    },
};

pub(super) fn encode(path: &Path) -> Vec<u8> {
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

pub(super) fn decode(raw: &[u8]) -> Option<PathBuf> {
    let mut chunks = raw.chunks_exact(2);
    let units: Vec<_> = chunks
        .by_ref()
        .map(|v| u16::from_le_bytes([v[0], v[1]]))
        .collect();
    (chunks.remainder().is_empty() && !units.contains(&0))
        .then(|| OsString::from_wide(&units).into())
}

pub(super) fn anchor(path: &Path, enumerate: bool) -> Result<File, Reason> {
    use std::path::Prefix::*;
    match path.components().next() {
        Some(Component::Prefix(prefix))
            if matches!(
                prefix.kind(),
                Disk(_) | VerbatimDisk(_) | UNC(_, _) | VerbatimUNC(_, _)
            ) => {}
        _ => return Err(Reason::InvalidRequest),
    }
    let file = File::options()
        .access_mode(
            FILE_READ_ATTRIBUTES
                | FILE_TRAVERSE
                | SYNCHRONIZE
                | if enumerate { FILE_LIST_DIRECTORY } else { 0 },
        )
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
        .map_err(Reason::read)?;
    checked(file)
}

fn checked(file: File) -> Result<File, Reason> {
    let attrs = file.metadata().map_err(Reason::read)?.file_attributes();
    if attrs & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0 {
        return Err(Reason::NotDownloaded);
    }
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Reason::PermissionLost);
    }
    Ok(file)
}

pub(super) fn child(parent: &File, name: &OsStr, read: bool) -> Result<File, Reason> {
    let access = if read {
        FILE_GENERIC_READ
    } else {
        FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE
    };
    relative(parent, name, access, FILE_OPEN, 0)
}

pub(in crate::native_host::local_video) fn open_cover(
    dir: &File,
    name: &str,
    retire: bool,
) -> Result<File, Reason> {
    relative(
        dir,
        OsStr::new(name),
        FILE_GENERIC_READ | if retire { DELETE } else { 0 },
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE,
    )
}

pub(in crate::native_host::local_video) fn create_cover(
    dir: &File,
    name: &str,
) -> Result<File, Reason> {
    relative(
        dir,
        OsStr::new(name),
        FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES | DELETE,
        FILE_CREATE,
        FILE_NON_DIRECTORY_FILE,
    )
}

pub(in crate::native_host::local_video) fn can_create_cover(dir: &File, directory: bool) -> bool {
    // An empty NT relative name opens the retained directory itself. This
    // checks the ACL without creating a file or resolving its path again.
    // ReOpenFile rejects these directory handles even on a writable volume.
    let permission = if directory {
        FILE_ADD_SUBDIRECTORY
    } else {
        FILE_ADD_FILE
    };
    relative(
        dir,
        OsStr::new(""),
        permission | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_OPEN,
        0,
    )
    .is_ok()
}

pub(in crate::native_host::local_video) fn publish_cover(
    dir: &File,
    _: &str,
    file: &File,
    name: &str,
) -> Result<(), Reason> {
    if multiple_links(file)? {
        return Err(Reason::SourceChanged);
    }
    let units: Vec<_> = name.encode_utf16().collect();
    let bytes = units.len() * size_of::<u16>();
    let length = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName) + bytes;
    let mut buffer = vec![
        0usize;
        length
            .max(size_of::<FILE_RENAME_INFORMATION>())
            .div_ceil(size_of::<usize>())
    ];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    let mut result = IO_STATUS_BLOCK::default();
    // SAFETY: the zeroed, pointer-aligned storage includes the trailing UTF-16
    // name. ReplaceIfExists stays false. Both handles outlive this call.
    let status = unsafe {
        (*info).RootDirectory = dir.as_raw_handle();
        (*info).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(
            units.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            units.len(),
        );
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut result,
            info.cast(),
            length as u32,
            FileRenameInformation,
        )
    };
    if status < 0 {
        // SAFETY: converts a numeric NT status to an OS error.
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(Reason::write(io::Error::from_raw_os_error(code as i32)));
    }
    Ok(())
}

pub(in crate::native_host::local_video) fn retire_cover(
    _: &File,
    _: &str,
    file: &File,
) -> Result<(), Reason> {
    if multiple_links(file)? {
        return Err(Reason::SourceChanged);
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: use the verified file handle itself, never a new path lookup.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(Reason::write(io::Error::last_os_error()));
    }
    Ok(())
}

fn relative(
    parent: &File,
    name: &OsStr,
    access: u32,
    disposition: u32,
    flags: u32,
) -> Result<File, Reason> {
    let mut units: Vec<_> = name.encode_wide().collect();
    let length = u16::try_from(units.len() * 2).map_err(|_| Reason::InvalidRequest)?;
    // Keep a valid buffer even for a zero-length directory reopen.
    if units.is_empty() {
        units.push(0);
    }
    let component = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: units.as_mut_ptr(),
    };
    let attrs = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &component,
        Attributes: OBJ_CASE_INSENSITIVE,
        ..Default::default()
    };
    let mut handle = std::ptr::null_mut();
    let mut result = IO_STATUS_BLOCK::default();
    // SAFETY: one validated counted component, its parent handle and the
    // stack outputs live for this synchronous operation. Source grants always
    // use FILE_OPEN. Only new derived covers may use exclusive FILE_CREATE.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attrs,
            &mut result,
            std::ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            disposition,
            flags | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT | FILE_OPEN_NO_RECALL,
            std::ptr::null(),
            0,
        )
    };
    if status < 0 {
        // SAFETY: a Windows status code, no borrowed output.
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(Reason::read(io::Error::from_raw_os_error(code as i32)));
    }
    // SAFETY: successful NtCreateFile returned the sole owned handle.
    checked(unsafe { File::from_raw_handle(handle) })
}

pub(in crate::native_host::local_video) fn object(file: &File) -> Result<Object, Reason> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the type and size match FileIdInfo and the file remains open.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    } != 0
        && (info.FileId.Identifier != [0; 16] || info.VolumeSerialNumber != 0 && volume_root(file))
    {
        return Ok(Object {
            volume: info.VolumeSerialNumber,
            id: info.FileId.Identifier,
        });
    }
    // Some network filesystems implement the older 64-bit file index only.
    let mut legacy = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: same retained file, exact output type.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut legacy) } == 0 {
        return Err(Reason::read(io::Error::last_os_error()));
    }
    let index = (u64::from(legacy.nFileIndexHigh) << 32) | u64::from(legacy.nFileIndexLow);
    if index == 0 && !(legacy.dwVolumeSerialNumber != 0 && volume_root(file)) {
        return Err(Reason::Unseekable);
    }
    Ok(Object {
        volume: legacy.dwVolumeSerialNumber.into(),
        id: u128::from(index).to_le_bytes(),
    })
}

/// FAT and exFAT, the usual formats of USB drives, give their root directory the
/// number 0. Anywhere else 0 means that the filesystem numbers nothing.
fn volume_root(file: &File) -> bool {
    // The length in bytes, then the name below the volume. Longer names than
    // the root's do not fit and fail.
    let mut info = [0_u32; 2];
    // SAFETY: a live handle and an aligned buffer of the advertised size.
    let read = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileNameInfo,
            info.as_mut_ptr().cast(),
            size_of_val(&info) as u32,
        )
    } != 0;
    read && info == [2, u32::from(b'\\')]
}

pub(in crate::native_host::local_video) fn multiple_links(file: &File) -> Result<bool, Reason> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle remains live, with a correctly sized output buffer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(Reason::ReadFailed);
    }
    Ok(info.nNumberOfLinks > 1)
}

fn read_page(dir: &File, restart: bool, buffer: &mut [u64]) -> Result<bool, Reason> {
    let class = if restart {
        FileIdBothDirectoryRestartInfo
    } else {
        FileIdBothDirectoryInfo
    };
    // SAFETY: aligned storage of the advertised size, valid directory handle.
    if unsafe {
        GetFileInformationByHandleEx(
            dir.as_raw_handle(),
            class,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(buffer) as u32,
        )
    } != 0
    {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
        Ok(false)
    } else {
        Err(Reason::read(error))
    }
}

pub(super) fn trial_directory(dir: &File) -> Result<(), Reason> {
    read_page(dir, true, &mut vec![0_u64; 8192])?;
    Ok(())
}

// A placeholder can also be a reparse point. Silently skipping a directory
// or video here would make a partial enumeration look complete.
fn listed_child(name: &OsStr, attrs: u32) -> Result<Option<bool>, Reason> {
    if ignored(name) {
        return Ok(None);
    }
    let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
    if attrs
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN)
        != 0
        && (is_dir || video_candidate(&name.to_string_lossy()))
    {
        return Err(Reason::NotDownloaded);
    }
    Ok((attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0).then_some(is_dir))
}

pub(super) fn names(
    dir: &File,
    pictures: bool,
    mut visit: impl FnMut(&OsStr, Result<Child, Reason>) -> ControlFlow<()>,
) -> Result<(), Reason> {
    use std::mem::offset_of;
    let mut buffer = vec![0_u64; 8192];
    let length = buffer.len() * size_of::<u64>();
    let mut restart = true;
    // Each page and each source lookup ends before calling the consumer.
    while {
        let _read = source_io()?;
        read_page(dir, restart, &mut buffer)?
    } {
        restart = false;
        let mut pos = 0;
        loop {
            if pos + size_of::<FILE_ID_BOTH_DIR_INFO>() > length {
                return Err(Reason::ReadFailed);
            }
            // SAFETY: the complete fixed-size prefix is in the buffer, which
            // contains integers only. Validate both variable lengths below.
            let info = unsafe {
                buffer
                    .as_ptr()
                    .cast::<u8>()
                    .add(pos)
                    .cast::<FILE_ID_BOTH_DIR_INFO>()
                    .read_unaligned()
            };
            let start = pos + offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            let bytes = info.FileNameLength as usize;
            let next = info.NextEntryOffset as usize;
            if bytes == 0
                || !bytes.is_multiple_of(2)
                || start + bytes > length
                || (next != 0 && (pos + next < start + bytes || !next.is_multiple_of(8)))
            {
                return Err(Reason::ReadFailed);
            }
            if info.FileAttributes
                & (FILE_ATTRIBUTE_HIDDEN
                    | FILE_ATTRIBUTE_SYSTEM
                    | FILE_ATTRIBUTE_TEMPORARY
                    | FILE_ATTRIBUTE_DEVICE)
                == 0
            {
                // SAFETY: offset and length are even, aligned and bounded above.
                let units = unsafe {
                    std::slice::from_raw_parts(
                        buffer.as_ptr().cast::<u16>().add(start / 2),
                        bytes / 2,
                    )
                };
                let name = OsString::from_wide(units);
                let entry = match listed_child(&name, info.FileAttributes) {
                    Ok(Some(false))
                        if pictures
                            && picture(&name)
                            && info.FileAttributes
                                & (FILE_ATTRIBUTE_OFFLINE
                                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                                    | FILE_ATTRIBUTE_RECALL_ON_OPEN)
                                == 0 =>
                    {
                        Some(Ok(Child::Picture))
                    }
                    Ok(Some(is_dir)) if is_dir || video_candidate(&name.to_string_lossy()) => {
                        let _read = source_io()?;
                        Some(child(dir, &name, true).and_then(|file| {
                            if is_dir {
                                object(&file).map(Child::Directory)
                            } else {
                                Version::of(&file).map(Child::Video)
                            }
                        }))
                    }
                    Err(error) => Some(Err(error)),
                    _ => None,
                };
                if let Some(entry) = entry
                    && visit(&name, entry).is_break()
                {
                    return Ok(());
                }
            }
            if next == 0 {
                break;
            }
            pos += next;
        }
    }
    Ok(())
}

pub(super) fn lower_priority() {
    use windows_sys::Win32::System::Threading::*;
    // SAFETY: pseudo-handle for this worker only, never the Host process.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[test]
fn cover_preflight_accepts_directory_handles_without_creating_probe_files() {
    use crate::native_host::local_video::{cover::DIRECTORY, id};
    use std::fs;
    let data = std::env::temp_dir().join(id().unwrap());
    let path = data.join(DIRECTORY);
    fs::create_dir(&data).unwrap();
    let parent = cover_parent(&path).unwrap();
    assert!(can_create_cover(&parent, true));
    assert_eq!(fs::read_dir(&data).unwrap().count(), 0);
    fs::create_dir(&path).unwrap();
    let handle = cover_directory(&path).unwrap();
    assert!(can_create_cover(&handle, false));
    assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
    drop(handle);
    drop(parent);
    fs::remove_dir(path).unwrap();
    fs::remove_dir(data).unwrap();
}

#[test]
fn unavailable_placeholders_interrupt_enumeration_before_missing_is_inferred() {
    let link = FILE_ATTRIBUTE_REPARSE_POINT;
    let video = OsStr::new("song.mp4");
    assert_eq!(listed_child(video, link), Ok(None));
    assert_eq!(listed_child(video, 0), Ok(Some(false)));
    for flag in [
        FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,
    ] {
        assert_eq!(listed_child(video, link | flag), Err(Reason::NotDownloaded));
        assert_eq!(
            listed_child(OsStr::new("dir"), flag | FILE_ATTRIBUTE_DIRECTORY),
            Err(Reason::NotDownloaded)
        );
        assert_eq!(listed_child(OsStr::new("note.txt"), link | flag), Ok(None));
        assert_eq!(listed_child(OsStr::new(".tmp.mp4"), flag), Ok(None));
    }
}
