// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Videos that only the system of a phone can open. The shell lists and opens
//! them with a grant whose content is opaque here. Everything else, including
//! every decision about a listing or a changed file, stays in this library.
use super::{Reason, desktop::Version, readers};
use std::{
    fs::File,
    io::{Seek, SeekFrom},
    ops::{ControlFlow, Deref, DerefMut},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

/// Set once the caller has given up. A late answer is dropped, never used.
pub type Cancel = Arc<AtomicBool>;

/// Never carries a system message, name, address or number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    /// The storage is not there now. Nothing is known about its videos.
    Offline,
    /// The system took the grant back.
    PermissionLost,
    /// A pipe or a virtual document: nothing that can be read twice.
    Unseekable,
    NotDownloaded,
    /// This one object is gone, and its storage is there.
    Missing,
    TooMany,
    Read,
}

impl From<Failure> for Reason {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Cancelled => Self::SourceChanged,
            Failure::Offline => Self::Offline,
            Failure::PermissionLost => Self::PermissionLost,
            Failure::Unseekable => Self::Unseekable,
            Failure::NotDownloaded => Self::NotDownloaded,
            Failure::Missing => Self::LocalMissing,
            Failure::TooMany => Self::TooManyFiles,
            Failure::Read => Self::ReadFailed,
        }
    }
}

#[derive(Clone)]
pub struct Document {
    /// Finds the object again under the same grant. Opaque here.
    pub id: String,
    /// The same for one object after a restart and under every grant.
    pub identity: String,
    pub name: String,
    pub directory: bool,
    pub size: Option<u64>,
    pub modified_ms: Option<i64>,
    /// Listed, and not readable now.
    pub issue: Option<Failure>,
}

pub struct Root {
    pub document: Document,
    /// The system asked to replace the saved grant by this one.
    pub renewed: Option<String>,
}

pub struct Opened {
    pub file: File,
    pub offset: u64,
    pub length: Option<u64>,
    /// Access that must outlive the file. Released right after it closes.
    pub lease: Option<Box<dyn Send>>,
}

/// Blocking calls from disposable reader threads, never under a Host lock.
pub trait LocalSource: Send + Sync {
    /// Promote temporary picker access on exchange, before publication.
    /// A failed or retired exchange is settled by the next retain call.
    fn persist(&self, _token: &str) -> Result<(), Failure> {
        Ok(())
    }

    fn root(&self, token: &str, cancel: &Cancel) -> Result<Root, Failure>;
    /// `Ok` states that the listing is complete, or that `visit` ended it.
    fn children(
        &self,
        token: &str,
        directory: &str,
        cancel: &Cancel,
        visit: &mut dyn FnMut(Document) -> ControlFlow<()>,
    ) -> Result<(), Failure>;
    fn stat(&self, token: &str, document: &str, cancel: &Cancel) -> Result<Document, Failure>;
    fn open(&self, token: &str, document: &str, cancel: &Cancel) -> Result<Opened, Failure>;
    /// Every grant still in use. The shell gives back all others.
    fn retain(&self, tokens: &[String]);
    /// Called for a new private file, or the directory of the covers, while
    /// it is still empty. `false` ends that write and publishes nothing.
    fn exclude_from_backup(&self, _path: &std::path::Path) -> bool {
        true
    }
}

static PLATFORM: OnceLock<Arc<dyn LocalSource>> = OnceLock::new();
static FOREGROUND: AtomicBool = AtomicBool::new(true);
static DEPARTURES: AtomicUsize = AtomicUsize::new(0);

/// Before the mobile Host starts. Without it nothing about local videos is
/// read, written or offered there.
pub fn configure(source: Arc<dyn LocalSource>) -> bool {
    PLATFORM.set(source).is_ok()
}

/// Unit tests share one process with ordinary mobile Hosts.
#[cfg(test)]
pub(super) static TEST_HOST: AtomicBool = AtomicBool::new(false);

pub(crate) fn installed() -> bool {
    #[cfg(test)]
    if !TEST_HOST.load(Ordering::Acquire) {
        return false;
    }
    PLATFORM.get().is_some()
}

pub(super) fn platform() -> Result<&'static dyn LocalSource, Reason> {
    PLATFORM
        .get()
        .map(|source| &**source)
        .ok_or(Reason::PermissionLost)
}

/// Grants and what is derived from originals stay out of a system's backup.
pub(super) fn keep_private(path: &std::path::Path) -> Result<(), Reason> {
    match PLATFORM.get() {
        Some(source) if installed() && !source.exclude_from_backup(path) => {
            Err(Reason::WriteFailed)
        }
        _ => Ok(()),
    }
}

/// Reading an original belongs to the foreground. Prepared songs do not ask.
pub(crate) fn foreground() -> bool {
    FOREGROUND.load(Ordering::Acquire)
}

/// What an original is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A listing, a scan, a cover, a check or the trial of a selection.
    Browse,
    /// Preparing a requested song.
    Split,
}

/// The terms of one access. They are fixed when it is admitted and never
/// follow from what would be allowed now.
#[derive(Clone, Copy, Debug)]
pub struct Admission {
    pub purpose: Purpose,
    /// Only the split of the current song or the next one. Every other access
    /// ends when the App leaves the screen, for good.
    pub crosses_departure: bool,
    departures: usize,
}

impl Admission {
    pub(super) fn new(purpose: Purpose, crosses_departure: bool, departures: usize) -> Self {
        Self {
            purpose,
            crosses_departure,
            departures,
        }
    }

    /// Whether a departure has not ended it. A grant that is taken back, or a
    /// song that goes, ends every access through `Cancel` and its release.
    pub fn stands(&self) -> bool {
        self.crosses_departure || foreground() && departures() == self.departures
    }
}

/// For a [`LocalSource`], on the thread that calls it. Ask once at the start
/// of a call and keep the answer beside the file.
pub fn admission() -> Admission {
    super::pace::admission()
}

/// Milliseconds that go on while the device sleeps.
pub(crate) fn uptime_ms() -> u64 {
    #[cfg(unix)]
    {
        // On Apple systems this one goes on, and there is no BOOTTIME.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
        let mut now = std::mem::MaybeUninit::<libc::timespec>::zeroed();
        // SAFETY: the call only fills this plain structure.
        if unsafe { libc::clock_gettime(CLOCK, now.as_mut_ptr()) } == 0 {
            // SAFETY: all zeroes are valid, and the call has succeeded.
            let now = unsafe { now.assume_init() };
            return now.tv_sec as u64 * 1_000 + now.tv_nsec as u64 / 1_000_000;
        }
    }
    crate::native_host::host_mono_ms() as u64
}

/// A scan that began before the last departure is over, however short the
/// absence was: the system may have ended its reads already.
pub(crate) fn departures() -> usize {
    DEPARTURES.load(Ordering::Acquire)
}

pub(super) fn set_foreground(on: bool) -> bool {
    // The flag first: whoever reads the new count must not still see the App.
    // Every call counts, also without a change.
    let before = FOREGROUND.swap(on, Ordering::AcqRel);
    if !on {
        DEPARTURES.fetch_add(1, Ordering::AcqRel);
    }
    before != on
}

#[cfg(test)]
pub(in crate::native_host) fn foreground_for_test(on: bool) {
    set_foreground(on);
}

/// One open original. The file closes before the lease ends.
pub(crate) struct Source {
    file: File,
    offset: u64,
    length: u64,
    document: Option<Snapshot>,
    _lease: Option<Box<dyn Send>>,
}

struct Snapshot {
    version: Version,
    size: u64,
    modified: Option<std::time::SystemTime>,
}

impl Source {
    pub(super) fn file(file: File) -> Result<Self, Reason> {
        let length = file.metadata().map_err(Reason::read)?.len();
        Ok(Self {
            file,
            offset: 0,
            length,
            document: None,
            _lease: None,
        })
    }

    /// Check what the shell handed over instead of trusting its description.
    pub(super) fn document(
        mut opened: Opened,
        version: impl FnOnce(u64) -> Version,
    ) -> Result<Self, Reason> {
        // Keep it whole until it is accepted: a refused one closes its file
        // before its lease ends, in the order of its fields.
        let (file, offset) = (&mut opened.file, opened.offset);
        let meta = file.metadata().map_err(Reason::read)?;
        if !meta.is_file() || !read_only(file) {
            return Err(Reason::Unseekable);
        }
        let available = meta.len().checked_sub(offset).ok_or(Reason::Unseekable)?;
        let length = opened.length.unwrap_or(available);
        if length > available {
            // Fewer bytes than the shell announced: still being copied.
            return Err(Reason::Writing);
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|_| Reason::Unseekable)?;
        Ok(Self {
            offset,
            length,
            document: Some(Snapshot {
                version: version(length),
                size: meta.len(),
                modified: meta.modified().ok(),
            }),
            file: opened.file,
            _lease: opened.lease,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    pub(crate) fn length(&self) -> u64 {
        self.length
    }

    /// Of the open object. A document keeps the version its system reported
    /// for as long as the descriptor itself shows no change.
    pub(super) fn version(&self) -> Result<Version, Reason> {
        let Some(saved) = &self.document else {
            return Version::of(&self.file);
        };
        let meta = self.file.metadata().map_err(Reason::read)?;
        if meta.len() != saved.size || meta.modified().ok() != saved.modified {
            return Err(Reason::SourceChanged);
        }
        Ok(saved.version)
    }
}

impl Deref for Source {
    type Target = File;
    fn deref(&self) -> &File {
        &self.file
    }
}
impl DerefMut for Source {
    fn deref_mut(&mut self) -> &mut File {
        &mut self.file
    }
}

#[cfg(unix)]
fn read_only(file: &File) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: a query on a borrowed, open descriptor.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    flags >= 0 && flags & libc::O_ACCMODE == libc::O_RDONLY
}

#[cfg(windows)]
fn read_only(_: &File) -> bool {
    true // Only the tests of this platform have a source of documents.
}

/// The flag of the reader thread this runs on.
pub(super) fn cancel() -> Cancel {
    readers::current()
}
