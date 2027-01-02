// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Descriptor-relative walks from the exact grant, never from '/' or a
//! display name. Shared by iOS and the Unix tests of the shell.
use super::{
    activity::Read,
    files::{Result, Target, join, relative},
};
use bilikara_runtime::native_host::local_source::{Document, Failure};
use std::{
    ffi::{CStr, CString},
    fs::File,
    io,
    mem::MaybeUninit,
    os::{
        fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
};

pub(super) fn failure(error: io::Error) -> Failure {
    match error.raw_os_error() {
        Some(libc::EACCES | libc::EPERM | libc::ELOOP) => Failure::PermissionLost,
        Some(
            libc::ENODEV
            | libc::ENXIO
            | libc::ESTALE
            | libc::ETIMEDOUT
            | libc::EIO
            | libc::ENETDOWN
            | libc::ENETUNREACH
            | libc::EHOSTUNREACH,
        ) => Failure::Offline,
        Some(libc::ENOENT | libc::ENOTDIR) => Failure::Missing,
        Some(libc::ESPIPE) => Failure::Unseekable,
        _ => Failure::Read,
    }
}

fn last() -> Failure {
    failure(io::Error::last_os_error())
}

fn open_at(dir: RawFd, name: &CStr, directory: bool) -> Result<File> {
    let flags = libc::O_RDONLY
        | libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC
        | libc::O_NOCTTY
        | if directory { libc::O_DIRECTORY } else { 0 };
    // SAFETY: the borrowed directory and NUL-terminated name outlive openat.
    let fd = unsafe { libc::openat(dir, name.as_ptr(), flags) };
    if fd < 0 {
        return Err(last());
    }
    // SAFETY: openat transferred one owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn stat_at(dir: RawFd, name: &CStr) -> Result<libc::stat> {
    let mut stat = MaybeUninit::uninit();
    // SAFETY: fstatat initializes the output on success. It must not follow
    // an alias substituted between the directory read and this call.
    unsafe {
        if libc::fstatat(
            dir,
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        ) != 0
        {
            return Err(last());
        }
        Ok(stat.assume_init())
    }
}

fn opened(file: &File) -> Result<libc::stat> {
    let mut stat = MaybeUninit::uninit();
    // SAFETY: the file stays open. Use the native fields on both sides of
    // the comparison, including Darwin's signed device number.
    unsafe {
        if libc::fstat(file.as_raw_fd(), stat.as_mut_ptr()) != 0 {
            return Err(last());
        }
        Ok(stat.assume_init())
    }
}

struct Leaf {
    parent: Option<File>,
    name: CString,
}

impl Leaf {
    fn at(target: &Target<'_>) -> Result<Self> {
        if !target.base.is_absolute() {
            return Err(Failure::PermissionLost);
        }
        let mut leaf = Self {
            parent: None,
            name: CString::new(target.base.as_os_str().as_bytes()).map_err(|_| Failure::Read)?,
        };
        if relative(&target.path)? != "." {
            for part in target.path.split('/') {
                leaf.parent = Some(open_at(leaf.dir(), &leaf.name, true)?);
                leaf.name = CString::new(part).map_err(|_| Failure::PermissionLost)?;
            }
        }
        Ok(leaf)
    }

    fn dir(&self) -> RawFd {
        self.parent
            .as_ref()
            .map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd)
    }

    fn stat(&self) -> Result<libc::stat> {
        let stat = stat_at(self.dir(), &self.name)?;
        if stat.st_mode & libc::S_IFMT == libc::S_IFLNK {
            return Err(Failure::PermissionLost);
        }
        Ok(stat)
    }
}

/// Do not even ask a provider to coordinate a path reached through a link.
pub(super) fn checked_path(target: &Target<'_>) -> Result<PathBuf> {
    Leaf::at(target)?.stat()?;
    Ok(target.joined_path())
}

#[derive(Default)]
pub(super) struct Resource {
    pub volume: Option<String>,
    pub not_downloaded: bool,
}

fn document(id: &str, path: &Path, stat: &libc::stat, resource: Resource) -> Result<Document> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Failure::Read)?;
    let placeholder = name
        .strip_prefix('.')
        .and_then(|s| s.strip_suffix(".icloud"));
    let directory = stat.st_mode & libc::S_IFMT == libc::S_IFDIR;
    let regular = stat.st_mode & libc::S_IFMT == libc::S_IFREG;
    let issue = if regular && (placeholder.is_some() || resource.not_downloaded) {
        Some(Failure::NotDownloaded)
    } else if !directory && !regular {
        Some(Failure::Unseekable)
    } else {
        None
    };
    let volume = resource
        .volume
        .unwrap_or_else(|| format!("dev-{}", stat.st_dev));
    let modified_ms = stat
        .st_mtime
        .checked_mul(1000)
        .and_then(|ms| ms.checked_add(stat.st_mtime_nsec / 1_000_000));
    Ok(Document {
        id: id.to_owned(),
        identity: format!("ios:{volume}:{}", stat.st_ino),
        name: placeholder.unwrap_or(name).to_owned(),
        directory,
        size: if regular && issue.is_none() {
            u64::try_from(stat.st_size).ok()
        } else {
            None
        },
        modified_ms,
        issue,
    })
}

pub(super) fn info(
    target: &Target<'_>,
    resource: impl FnOnce(&Path) -> Result<Resource>,
) -> Result<Document> {
    let stat = Leaf::at(target)?.stat()?;
    let path = target.joined_path();
    document(target.id, &path, &stat, resource(&path)?)
}

pub(super) fn open(target: &Target<'_>) -> Result<File> {
    let leaf = Leaf::at(target)?;
    let stat = leaf.stat()?;
    if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(Failure::Unseekable);
    }
    let file = open_at(leaf.dir(), &leaf.name, false)?;
    let actual = opened(&file)?;
    if actual.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(Failure::Unseekable);
    }
    if (actual.st_dev, actual.st_ino) != (stat.st_dev, stat.st_ino) {
        return Err(Failure::Read);
    }
    Ok(file)
}

struct Directory(*mut libc::DIR);
impl Drop for Directory {
    fn drop(&mut self) {
        // SAFETY: acquired once with fdopendir. closedir also closes the fd.
        unsafe { libc::closedir(self.0) };
    }
}

impl Directory {
    fn next(&mut self) -> Result<Option<&CStr>> {
        // SAFETY: this stream belongs only to this thread. readdir's answer
        // is borrowed only until the next call. A partial listing is an error.
        unsafe {
            #[cfg(target_vendor = "apple")]
            let errno = libc::__error();
            #[cfg(target_os = "linux")]
            let errno = libc::__errno_location();
            *errno = 0;
            let entry = libc::readdir(self.0);
            if entry.is_null() {
                return if *errno == 0 { Ok(None) } else { Err(last()) };
            }
            Ok(Some(CStr::from_ptr((*entry).d_name.as_ptr())))
        }
    }
}

pub(super) fn list(
    target: &Target<'_>,
    read: &Read,
    resource: impl Fn(&Path) -> Result<Resource>,
) -> Result<Vec<Document>> {
    read.check()?;
    let leaf = Leaf::at(target)?;
    read.check()?;
    let file = open_at(leaf.dir(), &leaf.name, true)?;
    read.check()?;
    let before = opened(&file)?;
    let fd = file.as_raw_fd();
    // SAFETY: fdopendir consumes the descriptor only on success.
    let raw = unsafe { libc::fdopendir(fd) };
    if raw.is_null() {
        return Err(last());
    }
    let mut directory = Directory(raw);
    let fd = file.into_raw_fd();
    let base = target.joined_path();
    let mut rows = Vec::new();
    let mut budget = 64_usize << 20;
    loop {
        read.check()?;
        let Some(entry) = directory.next()? else {
            break;
        };
        // A name that has no ID here cannot be added. It does not take the
        // rest of its folder with it.
        let Ok(name) = entry.to_str() else {
            continue;
        };
        if matches!(name, "." | "..") {
            continue;
        }
        let id = join(target.id, name);
        let Ok(relative) = relative(&id) else {
            continue;
        };
        // A provider can block in readdir, even on an already open folder.
        read.check()?;
        let stat = stat_at(fd, entry)?;
        if stat.st_mode & libc::S_IFMT == libc::S_IFLNK {
            continue;
        }
        read.check()?;
        let child = base.join(name);
        let row = document(relative, &child, &stat, resource(&child)?)?;
        budget = budget
            .checked_sub(size_of::<Document>() + row.id.len() + row.name.len() + row.identity.len())
            .ok_or(Failure::TooMany)?;
        rows.push(row);
    }
    read.check()?;
    let after = leaf.stat()?;
    if after.st_dev != before.st_dev
        || after.st_ino != before.st_ino
        || after.st_mtime != before.st_mtime
        || after.st_mtime_nsec != before.st_mtime_nsec
    {
        return Err(Failure::Read);
    }
    Ok(rows)
}
