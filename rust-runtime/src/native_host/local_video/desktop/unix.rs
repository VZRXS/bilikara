// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! openat and fdopendir keep even a renamed parent anchored. Preserve raw
//! names throughout; display strings are never used to reopen a file.
use super::*;
#[cfg(target_os = "macos")]
pub(super) mod cloud;
mod volume;
use std::{
    ffi::{CStr, CString},
    os::{
        fd::{AsRawFd, FromRawFd, IntoRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::MetadataExt,
        },
    },
};
#[cfg(all(test, target_os = "linux"))]
pub(in crate::native_host::local_video) use volume::with_test_mount;

pub(super) fn encode(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

pub(super) fn decode(raw: &[u8]) -> Option<PathBuf> {
    (!raw.contains(&0)).then(|| OsString::from_vec(raw.to_vec()).into())
}

fn traversal(read: bool) -> libc::c_int {
    if !read {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        return libc::O_PATH | libc::O_DIRECTORY;
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        return libc::O_SEARCH;
    }
    libc::O_RDONLY
}

pub(super) fn anchor(path: &Path, enumerate: bool) -> Result<File, Reason> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options()
        .read(true)
        .custom_flags(traversal(enumerate))
        .open(path)
        .map_err(Reason::read)
}

#[cfg(any(test, target_os = "android", target_os = "ios"))]
pub(super) fn own_directory(path: &Path) -> Result<File, Reason> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(Reason::read)
}

pub(super) fn child(parent: &File, name: &OsStr, read: bool) -> Result<File, Reason> {
    let name = CString::new(name.as_bytes()).map_err(|_| Reason::InvalidRequest)?;
    // SAFETY: valid borrowed directory and nul-terminated single component.
    // O_NONBLOCK also avoids waiting on a FIFO substituted after enumeration.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            traversal(read)
                | libc::O_CLOEXEC
                | libc::O_NOFOLLOW
                | libc::O_NONBLOCK
                | libc::O_NOCTTY,
        )
    };
    if fd < 0 {
        return Err(Reason::read(io::Error::last_os_error()));
    }
    // SAFETY: successful openat transferred one owned descriptor.
    let file = unsafe { File::from_raw_fd(fd) };
    let metadata = file.metadata().map_err(Reason::read)?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(Reason::Unseekable);
    }
    #[cfg(target_os = "macos")]
    if cloud::evicted(std::os::macos::fs::MetadataExt::st_flags(&metadata)) {
        return Err(Reason::NotDownloaded);
    }
    Ok(file)
}

pub(in crate::native_host::local_video) fn object(file: &File) -> Result<Object, Reason> {
    let meta = file.metadata().map_err(Reason::read)?;
    Ok(volume::key(
        volume::on_file(file, meta.dev()),
        meta.ino(),
        meta.dev(),
    ))
}

pub(in crate::native_host::local_video) fn path_object(
    path: &Path,
    meta: &std::fs::Metadata,
) -> Object {
    volume::key(volume::on_path(path, meta.dev()), meta.ino(), meta.dev())
}

/// The shell compares this short-lived token to the descriptor it just opened.
/// It is never persisted or used as a volume ID across a restart.
pub(in crate::native_host::local_video) fn save_token(meta: &std::fs::Metadata) -> Object {
    Object {
        volume: meta.dev(),
        id: u128::from(meta.ino()).to_le_bytes(),
    }
}

pub(in crate::native_host::local_video) fn multiple_links(file: &File) -> Result<bool, Reason> {
    Ok(file.metadata().map_err(Reason::read)?.nlink() > 1)
}

pub(in crate::native_host::local_video) fn open_cover(
    dir: &File,
    name: &str,
    _: bool,
) -> Result<File, Reason> {
    child(dir, OsStr::new(name), true)
}

pub(in crate::native_host::local_video) fn can_create_cover(dir: &File, _directory: bool) -> bool {
    dir.metadata().is_ok_and(|m| !m.permissions().readonly())
        // SAFETY: a retained directory, constant path and access mask.
        && unsafe { libc::faccessat(dir.as_raw_fd(), c".".as_ptr(), libc::W_OK | libc::X_OK, 0) } == 0
}

pub(in crate::native_host::local_video) fn create_cover(
    dir: &File,
    name: &str,
) -> Result<File, Reason> {
    let name = CString::new(name).map_err(|_| Reason::InvalidRequest)?;
    // SAFETY: one generated component and a live directory handle. Never
    // follow a symlink or truncate any object already in this directory.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_int,
        )
    };
    if fd < 0 {
        return Err(Reason::write(io::Error::last_os_error()));
    }
    // SAFETY: openat transferred the new descriptor to us.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(in crate::native_host::local_video) fn publish_cover(
    dir: &File,
    temp: &str,
    file: &File,
    name: &str,
) -> Result<(), Reason> {
    if multiple_links(file)? || object(&open_cover(dir, temp, false)?)? != object(file)? {
        return Err(Reason::SourceChanged);
    }
    let source = CString::new(temp).map_err(|_| Reason::InvalidRequest)?;
    let destination = CString::new(name).map_err(|_| Reason::InvalidRequest)?;
    let fd = dir.as_raw_fd();
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: two NUL-terminated generated names relative to the same
    // live directory. Never fall back to replacing a concurrent writer.
    let ok = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            fd,
            source.as_ptr(),
            fd,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        ) == 0
    };
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    // SAFETY: equivalent exclusive publication on Darwin.
    let ok = unsafe {
        libc::renameatx_np(
            fd,
            source.as_ptr(),
            fd,
            destination.as_ptr(),
            libc::RENAME_EXCL,
        ) == 0
    };
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios"
    )))]
    let ok = false;
    if ok {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    #[cfg(target_os = "linux")]
    if matches!(
        error.raw_os_error(),
        Some(libc::EINVAL | libc::EOPNOTSUPP | libc::ENOSYS)
    ) {
        return publish_link(dir, &source, file, &destination);
    }
    Err(Reason::write(error))
}

// Some Linux mounts (including WSL's Windows drives) reject RENAME_NOREPLACE.
// Use the desktop file publisher's exclusive hard-link operation, anchored
// to the same directory handle. No overwrite, plain rename or partial copy.
#[cfg(target_os = "linux")]
fn publish_link(dir: &File, source: &CStr, file: &File, target: &CStr) -> Result<(), Reason> {
    if multiple_links(file)?
        || object(&child(dir, OsStr::from_bytes(source.to_bytes()), true)?)? != object(file)?
    {
        return Err(Reason::SourceChanged);
    }
    let fd = dir.as_raw_fd();
    // SAFETY: both generated components are relative to the retained directory.
    // Zero flags never follow a substituted symlink. EEXIST is final.
    if unsafe { libc::linkat(fd, source.as_ptr(), fd, target.as_ptr(), 0) } != 0 {
        return Err(Reason::write(io::Error::last_os_error()));
    }
    finish_cover_link(dir, source, file, target)
}

#[cfg(target_os = "linux")]
pub(in crate::native_host::local_video) fn recover_cover_link(
    dir: &File,
    pending: &str,
    file: &File,
    target: &str,
) -> Result<(), Reason> {
    let source = CString::new(pending).map_err(|_| Reason::InvalidRequest)?;
    let target = CString::new(target).map_err(|_| Reason::InvalidRequest)?;
    finish_cover_link(dir, &source, file, &target)
}

#[cfg(target_os = "linux")]
fn finish_cover_link(dir: &File, source: &CStr, file: &File, target: &CStr) -> Result<(), Reason> {
    let id = object(file)?;
    let fd = dir.as_raw_fd();
    let same = |name: &CStr| {
        let handle = child(dir, OsStr::from_bytes(name.to_bytes()), true)?;
        object(&handle)
    };
    // No caller can publish the index reference before the private name is
    // gone. Stop if a third link or a replacement appeared in the meantime.
    if file.metadata().map_err(Reason::read)?.nlink() != 2
        || same(source)? != id
        || same(target)? != id
    {
        return Err(Reason::SourceChanged);
    }
    // SAFETY: unlink only the checked temporary name in this directory.
    if unsafe { libc::unlinkat(fd, source.as_ptr(), 0) } != 0 {
        return Err(Reason::write(io::Error::last_os_error()));
    }
    if multiple_links(file)? || same(target)? != id {
        return Err(Reason::SourceChanged);
    }
    Ok(())
}

pub(in crate::native_host::local_video) fn retire_cover(
    dir: &File,
    name: &str,
    file: &File,
) -> Result<(), Reason> {
    let current = open_cover(dir, name, false)?;
    if multiple_links(file)? || object(&current)? != object(file)? {
        return Err(Reason::SourceChanged);
    }
    let name = CString::new(name).map_err(|_| Reason::InvalidRequest)?;
    // SAFETY: same held directory and single verified name. unlinkat with
    // zero flags cannot descend into a directory or follow a link.
    if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
        return Err(Reason::write(io::Error::last_os_error()));
    }
    Ok(())
}

struct Stream(*mut libc::DIR);
impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the stream and closes it exactly once.
        unsafe {
            libc::closedir(self.0);
        }
    }
}

pub(super) fn trial_directory(dir: &File) -> Result<(), Reason> {
    names(dir, false, |_, _| ControlFlow::Break(()))
}

#[allow(clippy::unnecessary_cast)] // dev_t has different widths across platforms
pub(super) fn names(
    dir: &File,
    pictures: bool,
    mut visit: impl FnMut(&OsStr, Result<Child, Reason>) -> ControlFlow<()>,
) -> Result<(), Reason> {
    let fd = child(dir, OsStr::new("."), true)?.into_raw_fd();
    // SAFETY: fresh directory descriptor with independent offset.
    let raw = unsafe { libc::fdopendir(fd) };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        // SAFETY: fdopendir didn't take ownership on failure.
        unsafe {
            libc::close(fd);
        }
        return Err(Reason::read(error));
    }
    let stream = Stream(raw);
    let device = dir.metadata().map_err(Reason::read)?.dev();
    let volume = volume::on_file(dir, device);
    loop {
        // SAFETY: errno is thread-local. readdir returns a pointer valid until
        // this stream is advanced or closed; copy/consume it within the loop.
        let entry = unsafe {
            #[cfg(target_os = "linux")]
            {
                *libc::__errno_location() = 0;
            }
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            {
                *libc::__error() = 0;
            }
            #[cfg(target_os = "android")]
            {
                *libc::__errno() = 0;
            }
            libc::readdir(stream.0)
        };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(0) {
                Ok(())
            } else {
                Err(Reason::read(error))
            };
        }
        // SAFETY: POSIX guarantees a nul-terminated name for this entry.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        let leaf = OsStr::from_bytes(name.to_bytes());
        if ignored(leaf) {
            continue;
        }
        // Never open special files based on the extension. Some volumes
        // report DT_UNKNOWN, so check the object relative to the same handle.
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: live parent/name, exact stat storage, no symlink traversal.
        if unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            if visit(leaf, Err(Reason::read(io::Error::last_os_error()))).is_break() {
                return Ok(());
            }
            continue;
        }
        // SAFETY: initialized by fstatat on success.
        let stat = unsafe { stat.assume_init() };
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if stat.st_flags & libc::UF_HIDDEN != 0 {
            continue;
        }
        let kind = stat.st_mode & libc::S_IFMT;
        #[cfg(target_os = "macos")]
        if cloud::evicted(stat.st_flags) {
            let wanted = kind == libc::S_IFDIR
                || kind == libc::S_IFREG && video_candidate(&leaf.to_string_lossy());
            if wanted && visit(leaf, Err(Reason::NotDownloaded)).is_break() {
                return Ok(());
            }
            continue;
        }
        if pictures && kind == libc::S_IFREG && device == stat.st_dev as u64 && picture(leaf) {
            if visit(leaf, Ok(Child::Picture)).is_break() {
                return Ok(());
            }
            continue;
        }
        if kind != libc::S_IFDIR
            && (kind != libc::S_IFREG || !video_candidate(&leaf.to_string_lossy()))
        {
            continue;
        }
        // This is only a hint to mark this walk partial. The later probe
        // still opens the file with O_NOFOLLOW and rechecks all identities.
        // SAFETY: live directory descriptor, validated name from readdir.
        let access = unsafe {
            libc::faccessat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::R_OK,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        let item = if access != 0 {
            Err(Reason::read(io::Error::last_os_error()))
        } else {
            observed(dir, leaf, volume, device, &stat)
        };
        if visit(leaf, item).is_break() {
            return Ok(());
        }
    }
}

#[allow(clippy::unnecessary_cast)] // widths differ across Linux, Android and Darwin
fn observed(
    dir: &File,
    name: &OsStr,
    volume: volume::Volume,
    device: u64,
    stat: &libc::stat,
) -> Result<Child, Reason> {
    if device != stat.st_dev as u64 {
        // A nested mount is not on its parent's volume. Traverse only real
        // directories here. An individual bind-mounted file needs a new grant.
        return if stat.st_mode & libc::S_IFMT == libc::S_IFDIR {
            object(&child(dir, name, false)?).map(Child::Directory)
        } else {
            Err(Reason::SourceChanged)
        };
    }
    let object = volume::key(volume, stat.st_ino as u64, device);
    if stat.st_mode & libc::S_IFMT == libc::S_IFDIR {
        return Ok(Child::Directory(object));
    }
    let sec = stat.st_mtime as i64;
    let delta = std::time::Duration::from_secs(sec.unsigned_abs());
    let modified = if sec < 0 {
        UNIX_EPOCH.checked_sub(delta)
    } else {
        UNIX_EPOCH.checked_add(delta)
    }
    .and_then(|time| time.checked_add(std::time::Duration::from_nanos(stat.st_mtime_nsec as u64)))
    .map(stamp);
    Ok(Child::Video(Version {
        object,
        size: stat.st_size.try_into().map_err(|_| Reason::ReadFailed)?,
        modified,
        created: None,
    }))
}

pub(super) fn lower_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: on Linux PRIO_PROCESS with 0 affects this worker thread only.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
    #[cfg(target_os = "macos")]
    // SAFETY: PRIO_DARWIN_THREAD with 0 targets only the calling thread.
    unsafe {
        libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG);
    }
}

#[cfg(test)]
#[test]
fn an_own_directory_opens_without_its_parents_and_never_through_a_link() {
    let base = std::env::temp_dir().join(crate::native_host::local_video::id().unwrap());
    let data = base.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let file = own_directory(&data).unwrap();
    assert!(
        object(&file).unwrap()
            == object(&open_path(&data.canonicalize().unwrap(), None).unwrap().1).unwrap()
    );
    std::os::unix::fs::symlink(&data, base.join("link")).unwrap();
    assert!(own_directory(&base.join("link")).is_err());
    std::fs::remove_dir_all(base).unwrap();
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn exclusive_link_publication_consumes_only_its_own_temporary_name() {
    use crate::native_host::local_video::{cover::DIRECTORY, id};
    use std::{fs, io::Write};
    let data = std::env::temp_dir().join(id().unwrap());
    let path = data.join(DIRECTORY);
    fs::create_dir_all(&path).unwrap();
    let dir = cover_directory(&path).unwrap();
    let mut file = create_cover(&dir, ".owned.pending").unwrap();
    file.write_all(b"complete").unwrap();
    file.sync_all().unwrap();
    fs::write(path.join("taken.jpg"), b"keep").unwrap();
    let own = c".owned.pending";
    assert!(publish_link(&dir, own, &file, c"taken.jpg").is_err());
    assert_eq!(fs::read(path.join("taken.jpg")).unwrap(), b"keep");
    assert!(publish_link(&dir, c"taken.jpg", &file, c"new.jpg").is_err());
    assert!(!path.join("new.jpg").exists());
    fs::hard_link(path.join(".owned.pending"), path.join("alias")).unwrap();
    assert!(publish_link(&dir, own, &file, c"new.jpg").is_err());
    fs::remove_file(path.join("alias")).unwrap();
    publish_link(&dir, own, &file, c"new.jpg").unwrap();
    assert_eq!(file.metadata().unwrap().nlink(), 1);
    assert!(!path.join(".owned.pending").exists());
    assert_eq!(fs::read(path.join("new.jpg")).unwrap(), b"complete");
    assert_eq!(fs::read(path.join("taken.jpg")).unwrap(), b"keep");
    fs::remove_dir_all(data).unwrap();
}
