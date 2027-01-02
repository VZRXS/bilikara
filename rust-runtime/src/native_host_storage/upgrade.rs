// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Statistics upgrades and their expiring rollback copies. The local-video
//! upgrade shares the copy operation but owns a separate permanent inventory.
use super::*;
mod at_start;
#[cfg(test)]
mod kept_copies;
mod local;
#[cfg(test)]
mod side_files;
#[cfg(test)]
mod start_tests;
#[cfg(test)]
pub(crate) mod stored_format;

#[cfg(feature = "native-host")]
pub(crate) use super::upgrade_files::unfinished;
#[cfg(test)]
use at_start::JOURNAL;
pub(crate) use at_start::Reason;

/// A copy still names singers that were deleted after the upgrade.
const KEEP_SECONDS: u64 = 30 * 24 * 60 * 60;

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    ExitBeforeReplace,
    PartialCopy,
    DamagedSource {
        manifest: bool,
    },
    PartialRecord,
    CorruptPending,
    CorruptBackup,
    StampMismatch,
    ChangedAfterRename {
        same_size: bool,
    },
    Crash,
    Publish,
    /// Damages a new record and loses an old one before the read-back.
    Unreadable,
    /// Every file can be read, but they do not hold what was written.
    Different,
    /// Damages a record that has just been put back.
    LostAgain,
}

/// For an upgrade that runs while a library is being opened: what the storage
/// starts with, and the step at which it stops, as if the power were cut, or
/// fails once.
#[cfg(test)]
#[derive(Default)]
struct Injected {
    fault: Option<Fault>,
    stop: Option<usize>,
    fail: Option<(usize, io::ErrorKind)>,
    steps: Vec<String>,
    #[cfg(windows)]
    lock_after_backup: bool,
    #[cfg(windows)]
    manifest_lock: Option<fs::File>,
}
#[cfg(test)]
thread_local! {
    static INJECTED: std::cell::RefCell<Injected> = std::cell::RefCell::default();
}
#[cfg(test)]
pub(super) fn injected_fault() -> Option<Fault> {
    INJECTED.with(|v| v.borrow().fault)
}

#[cfg(test)]
pub(super) fn require_fixture(directory: &Path) -> Result<(), NativeStorageError> {
    let invalid = || {
        NativeStorageError::new(
            "native_storage_path",
            "Expected isolated statistics test directory",
        )
    };
    let root = std::env::temp_dir().canonicalize().map_err(|_| invalid())?;
    let path = directory.canonicalize().map_err(|_| invalid())?;
    let relative = path.strip_prefix(root).map_err(|_| invalid())?;
    let mut components = relative.iter();
    if !components
        .next()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("stats-v2-test-"))
        .is_some_and(crate::app_state::user_sync::uuid4)
        || components.next() != Some(std::ffi::OsStr::new("data"))
        || components.next().is_some()
    {
        return Err(invalid());
    }
    Ok(())
}

/// A verified copy of the checkpoint, and whether this call made it.
#[derive(Debug)]
pub(super) struct Backup {
    name: String,
    created: bool,
}

fn invalid_copy() -> NativeStorageError {
    NativeStorageError::new(
        "native_storage_invalid",
        "Cannot validate pre-upgrade data; originals preserved",
    )
}

/// Only byte copying, validation, and the space budget are shared. In
/// particular this type has no access to an inventory, journal or expiry.
struct CopySource<'a> {
    checkpoint: &'a Checkpoint,
    bytes: &'a [u8],
    available: u64,
}

impl CopySource<'_> {
    fn verify(&self, path: &Path, digest: &str) -> Result<(), NativeStorageError> {
        let (saved, original) =
            NativeHostStorage::read_checkpoint(path)?.ok_or_else(invalid_copy)?;
        if original != self.bytes
            || saved.state != self.checkpoint.state
            || rollback_digest(path).as_deref() != Some(digest)
        {
            return Err(invalid_copy());
        }
        Ok(())
    }

    fn check_space(&self, copy_size: u64) -> Result<(), NativeStorageError> {
        let need = copy_size
            .saturating_add(self.bytes.len() as u64)
            .saturating_add(MAX_CHECKPOINT_BYTES);
        let available = self.available;
        if available >= need {
            return Ok(());
        }
        let mut err = NativeStorageError::io("Back up storage", io::ErrorKind::StorageFull.into());
        err.message = format!(
            "Rollback requires {need} bytes; {available} available. Original data preserved."
        );
        err.details["required_bytes"] = json!(need);
        err.details["available_bytes"] = json!(available);
        Err(err)
    }
}

impl NativeHostStorage {
    pub(super) fn backup_before_upgrade(
        &self,
        checkpoint: &Checkpoint,
        bytes: &[u8],
    ) -> Result<Backup, NativeStorageError> {
        let space = fs2::available_space(&self.directory)
            .map_err(|e| NativeStorageError::space_query("Check rollback space", e))?;
        self.backup_with_space(checkpoint, bytes, space)
    }

    fn backup_with_space(
        &self,
        checkpoint: &Checkpoint,
        bytes: &[u8],
        available: u64,
    ) -> Result<Backup, NativeStorageError> {
        if !matches!(checkpoint.schema_version, 1..=4 | 6 | 7) {
            return Err(invalid_copy());
        }
        crate::app_state::validate_upgrade(&checkpoint.state).map_err(|_| invalid_copy())?;
        let source = CopySource {
            checkpoint,
            bytes,
            available,
        };
        let parent = &self.copies();
        let stem = format!(
            "pre-stats-v{}-{:x}-",
            checkpoint.schema_version,
            Sha256::digest(bytes)
        );
        let copies = self.published_copies().map_err(|_| invalid_copy())?;
        let next = copies
            .last()
            .map_or(0, |v| v.sequence)
            .checked_add(1)
            .ok_or_else(invalid_copy)?;
        let mark = |name: &str, stamp: &str| {
            retention::publish(
                &parent.join(format!(".{name}.owner")),
                format!("{MARKER} {name} {next} {stamp} 0").as_bytes(),
            )
            .map_err(|e| NativeStorageError::io("Mark automatic copy", e))
        };
        for copy in copies.iter().rev() {
            let path = &copy.path;
            let name = path.file_name().ok_or_else(invalid_copy)?.to_string_lossy();
            if let Some(rest) = name.strip_prefix(&stem) {
                source.check_space(0)?;
                if !copy.matches_metadata() || source.verify(path, &rest[..64]).is_err() {
                    self.note_changed_copy();
                    continue;
                }
                mark(&name, &copy.stamp)?;
                return Ok(Backup {
                    name: name.into_owned(),
                    created: false,
                });
            }
        }
        self.stage_copy(&source, &stem, mark)
    }

    fn stage_copy(
        &self,
        source: &CopySource<'_>,
        stem: &str,
        mark: impl Fn(&str, &str) -> Result<(), NativeStorageError>,
    ) -> Result<Backup, NativeStorageError> {
        let parent = &self.copies();
        let files = archive_files(source.checkpoint);
        let fingerprint = |to: Option<&Path>| {
            tree::archive(&self.directory, to, &files).map_err(|e| {
                let mut error = invalid_copy();
                error.space_failure = e.space_failure;
                error
            })
        };
        let (digest, size) = fingerprint(None)?;
        source.check_space(size)?;
        if matches!(fs::symlink_metadata(parent), Err(e) if e.kind() == io::ErrorKind::NotFound) {
            tree::create_private(parent)
                .map_err(|e| NativeStorageError::io("Create copy directory", e))?;
            sync_directory(&self.directory)?;
        }
        let id = format!("{:x}", Sha256::digest(&digest));
        // Never claim a manual directory, a modified copy or a sidecar
        // belonging to an interrupted or unrecognised writer.
        let mut name = format!("{stem}{id}");
        let (backup, stage) = loop {
            let backup = parent.join(&name);
            let stage = parent.join(format!(".{name}.staging"));
            let vacant = |p: &Path| -> Result<bool, NativeStorageError> {
                match fs::symlink_metadata(p) {
                    Ok(_) => Ok(false),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
                    Err(_) => Err(invalid_copy()),
                }
            };
            if vacant(&parent.join(format!(".{name}.owner")))?
                && vacant(&backup)?
                && vacant(&stage)?
                && vacant(&parent.join(format!(".{name}.pending")))?
            {
                break (backup, stage);
            }
            let nonce = crate::app_state::user_sync::id().ok_or_else(invalid_copy)?;
            name = format!("{stem}{id}-{}", nonce.replace('-', ""));
        };
        mark(&name, "staging")?;
        #[cfg(test)]
        self.crash_point("copy_marked")?;
        tree::create_private(&stage)
            .map_err(|e| NativeStorageError::io("Create rollback copy", e))?;
        #[cfg(test)]
        {
            self.crash_point("copy_started")?;
            if self.fault == Some(Fault::PartialCopy) {
                let bytes = source.bytes;
                fs::write(stage.join(CHECKPOINT_FILE), &bytes[..bytes.len() / 2]).unwrap();
                return Err(NativeStorageError::io(
                    "Copy checkpoint",
                    io::ErrorKind::StorageFull.into(),
                ));
            }
        }
        if fingerprint(Some(&stage))?.0 != digest {
            return Err(invalid_copy());
        }
        #[cfg(test)]
        self.crash_point("copy_staged")?;
        let stamp = tree::rollback_stamp(&stage).map_err(|_| invalid_copy())?;
        source.verify(&stage, &id)?;
        if fingerprint(None)?.0 != digest {
            return Err(invalid_copy());
        }
        mark(&name, &stamp)?;
        #[cfg(test)]
        self.crash_point("copy_verified")?;
        fs::rename(&stage, &backup)
            .map_err(|e| NativeStorageError::io("Publish rollback copy", e))?;
        if let Err(error) = self.sync_copy(parent) {
            // This attempt has not returned a durable copy to its caller.
            // Keep the ownership marker for interrupted-stage cleanup. If
            // even the rename back fails, a retry must verify the full copy.
            if matches!(fs::symlink_metadata(&stage), Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                let _ = fs::rename(&backup, &stage);
            }
            return Err(error);
        }
        Ok(Backup {
            name,
            created: true,
        })
    }

    fn sync_copy(&self, parent: &Path) -> Result<(), NativeStorageError> {
        #[cfg(test)]
        self.crash_point("copy_renamed")?;
        sync_directory(parent)
    }
}

/// The checkpoint and the records it names, and not what else lies there.
fn archive_files(checkpoint: &Checkpoint) -> BTreeSet<PathBuf> {
    let records = Path::new("host-records");
    let mut files: BTreeSet<_> = checkpoint
        .records
        .values()
        .flatten()
        .map(|name| records.join(name))
        .collect();
    if !files.is_empty() {
        files.insert(records.into());
    }
    files.insert(CHECKPOINT_FILE.into());
    files
}

// The name, a sequence number, the state of the tree and since when the
// library has been in use beside it (Unix seconds, 0 before that).
const MARKER: &str = "stats-upgrade-3";
const MARKER_LIMIT: u64 = 320;

#[derive(Debug)]
struct OwnedCopy {
    sequence: u64,
    path: PathBuf,
    stamp: String,
    since: u64,
}

impl OwnedCopy {
    fn text(&self, stamp: &str, since: u64) -> String {
        let name = self.path.file_name().unwrap().to_string_lossy();
        format!("{MARKER} {name} {} {stamp} {since}", self.sequence)
    }

    /// Replaces the marker, unless somebody else wrote it in the meantime.
    fn mark(&self, stamp: &str, since: u64) -> bool {
        let parent = self.path.parent().expect("owned copy");
        let name = self.path.file_name().unwrap().to_string_lossy();
        let marker = parent.join(format!(".{name}.owner"));
        read_marker(&marker).is_ok_and(|s| s == self.text(&self.stamp, self.since))
            && retention::publish(&marker, self.text(stamp, since).as_bytes()).is_ok()
    }

    fn matches_metadata(&self) -> bool {
        if self.stamp == "changed" || !fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_dir()) {
            return false;
        }
        // Avoid read_checkpoint here: it also restores every record.
        let manifest = self.path.join(CHECKPOINT_FILE);
        if !fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file()) {
            return false;
        }
        let Ok(bytes) = NativeHostStorage::read_backup(&manifest) else {
            return false;
        };
        let name = self.path.file_name().unwrap().to_string_lossy();
        let digest = format!("{:x}", Sha256::digest(bytes));
        name.split('-').nth(3) == Some(digest.as_str())
            && tree::rollback_stamp(&self.path).is_ok_and(|stamp| stamp == self.stamp)
    }

    // An edit can preserve both length and mtime. Remember only a proven
    // mismatch, never a sharing violation or transient read failure. Do not
    // touch the rollback directory or claim a removed/replaced owner marker.
    fn remember_change(&self) {
        if self.stamp != "changed" && !self.mark("changed", self.since) {
            eprintln!("[native-storage] cannot record changed rollback, will recheck");
        }
    }
}

/// Call only for a marker validated by its own inventory. A marker can
/// contain the final stamp before rename. Keep it until staging is gone.
fn clean_interrupted(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let parent = path.parent().expect("owned copy");
    let name = path.file_name().unwrap().to_string_lossy();
    let stage = parent.join(format!(".{name}.staging"));
    match fs::symlink_metadata(&stage) {
        Ok(meta) if meta.is_dir() => {
            let data = parent.parent().expect("copies of a library");
            if !originals::disposable(data, &stage) {
                return Err(io::ErrorKind::ResourceBusy.into());
            }
            remove_tree(&stage)?;
        }
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    fs::remove_file(parent.join(format!(".{name}.owner")))
}

fn rollback_digest(path: &Path) -> Option<String> {
    // Exclude media that an older Host downloaded there from the hash, but refuse a copy that gained
    // a cache since the metadata check, even if it is empty.
    let (digest, _) = tree::snapshot(path, None, true).ok()?;
    matches!(fs::symlink_metadata(path.join("cache")), Err(e) if e.kind() == io::ErrorKind::NotFound)
        .then(|| format!("{:x}", Sha256::digest(digest)))
}

/// For a staging directory of this Host. A copy has the permissions of its
/// library, perhaps without the right to remove anything from a directory.
fn remove_tree(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    allow_removal(path);
    fs::remove_dir_all(path)
}

/// Follows no link. What cannot be changed here fails in the removal itself.
#[cfg(unix)]
fn allow_removal(directory: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            allow_removal(&entry.path());
        }
    }
}

fn verified_copy(copy: &OwnedCopy) -> bool {
    let path = &copy.path;
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let checkpoint = NativeHostStorage::read_checkpoint(path);
    let Some(digest) = rollback_digest(path) else {
        return false;
    };
    let name = path.file_name().unwrap().to_string_lossy();
    if name.split('-').nth(4) != Some(digest.as_str()) {
        copy.remember_change();
        return false;
    }
    let Ok(Some((c, bytes))) = checkpoint else {
        return false;
    };
    name.starts_with(&format!(
        "pre-stats-v{}-{:x}-",
        c.schema_version,
        Sha256::digest(bytes)
    )) && matches!(fs::symlink_metadata(path.join("cache")), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

// Sidecar ownership keeps the rollback tree byte-for-byte usable by an old
// Host. A similarly named manual directory has no matching ownership record.
fn read_marker(path: &Path) -> io::Result<String> {
    regular_sidecar(path)?;
    String::from_utf8(read_limited(path, MARKER_LIMIT)?)
        .map_err(|_| io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
fn owned_copies(parent: &Path) -> io::Result<Vec<OwnedCopy>> {
    scan_markers(parent, || {})
}

fn scan_markers(parent: &Path, invalid: impl Fn()) -> io::Result<Vec<OwnedCopy>> {
    let mut out = Vec::new();
    match fs::symlink_metadata(parent) {
        Ok(meta) if meta.is_dir() => (),
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    }
    for e in fs::read_dir(parent)? {
        let e = e?;
        let entry = e.file_name();
        let s = entry.to_string_lossy();
        let Some(name) = s.strip_prefix('.').and_then(|s| s.strip_suffix(".owner")) else {
            continue;
        };
        let fields: Vec<_> = name.split('-').collect();
        if !matches!(fields.len(), 5 | 6)
            || fields
                .get(5)
                .is_some_and(|s| s.len() != 32 || !s.bytes().all(|c| c.is_ascii_hexdigit()))
            || fields[0] != "pre"
            || fields[1] != "stats"
            || !matches!(fields[2], "v1" | "v2" | "v3" | "v4" | "v6" | "v7")
            || !fields[3..5]
                .iter()
                .all(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            continue;
        }
        // A missing or unreadable marker gives us no claim on this copy.
        // It must not prevent opening the Host or finding a verified replacement.
        let Ok(text) = read_marker(&e.path()) else {
            invalid();
            continue;
        };
        let fields = text
            .strip_prefix(&format!("{MARKER} {name} "))
            .map(|s| s.split(' ').collect::<Vec<_>>());
        let Some((sequence, stamp, since)) = fields.and_then(|f| match f[..] {
            [n, stamp, since] => Some((n.parse::<u64>().ok()?, stamp, since.parse::<u64>().ok()?)),
            _ => None,
        }) else {
            invalid();
            continue;
        };
        if sequence == 0
            || sequence == u64::MAX
            || (!matches!(stamp, "staging" | "changed")
                && (stamp.len() != 64 || !stamp.bytes().all(|b| b.is_ascii_hexdigit())))
        {
            invalid();
            continue;
        }
        out.push(OwnedCopy {
            sequence,
            path: parent.join(name),
            stamp: stamp.into(),
            since,
        });
    }
    out.sort_by_key(|c| c.sequence);
    Ok(out)
}

impl NativeHostStorage {
    fn copies(&self) -> PathBuf {
        self.directory.join(COPIES)
    }

    fn scan_copies(&self) -> io::Result<Vec<OwnedCopy>> {
        scan_markers(&self.copies(), || {
            if !self.integrity.unreadable_owner.replace(true) {
                eprintln!("[native-storage] invalid rollback marker; leaving copy unclaimed");
            }
        })
    }

    fn published_copies(&self) -> io::Result<Vec<OwnedCopy>> {
        let mut copies = self.scan_copies()?;
        copies.retain(|copy| {
            copy.stamp != "staging" && fs::symlink_metadata(&copy.path).is_ok_and(|m| m.is_dir())
        });
        Ok(copies)
    }

    /// What a copy or its removal left unfinished. The Host opens anyway.
    pub(super) fn clear_staging(&self) {
        let done = self.scan_copies().is_ok_and(|copies| {
            copies
                .iter()
                .filter(|copy| clean_interrupted(&copy.path).is_err())
                .count()
                == 0
        });
        if !done && !self.integrity.cleanup_deferred.replace(true) {
            eprintln!("[native-storage] interrupted rollback cleanup deferred until next open");
        }
    }

    /// Starts the clock of a new copy once the library has been read, and
    /// removes a copy when its time is over. An upgrade that did not succeed
    /// leaves no copy for longer either; the next attempt starts the clock
    /// again. One that somebody used or edited stays, and the diagnostics say so.
    pub(super) fn expire_copies(&self, now: u64) {
        let Ok(copies) = self.published_copies() else {
            return;
        };
        for copy in copies.iter().filter(|copy| copy.stamp != "changed") {
            if copy.since == 0 || copy.since > now {
                // Also when the computer's clock was ahead at that time.
                if !copy.mark(&copy.stamp, now) {
                    eprintln!("[native-storage] cannot record the age of a rollback copy");
                }
            } else if now - copy.since >= KEEP_SECONDS {
                // A moved or imported library has other file times. Only the
                // content tells whether this is still the copy made here.
                if verified_copy(copy) {
                    self.remove_copy(copy);
                } else {
                    self.note_changed_copy();
                }
            }
        }
        // Succeeds only when it is empty.
        let _ = fs::remove_dir(self.copies());
    }

    fn remove_copy(&self, copy: &OwnedCopy) {
        let parent = &self.copies();
        let path = &copy.path;
        let name = path.file_name().unwrap().to_string_lossy();
        let stage = parent.join(format!(".{name}.staging"));
        // Callers have made or verified this copy. An unreadable private
        // table does not extend the life of its records.
        if originals::original_at(&self.directory, path) == Some(true) {
            self.integrity.cleanup_deferred.set(true);
            return;
        }
        if !matches!(fs::symlink_metadata(&stage),Err(e) if e.kind()==io::ErrorKind::NotFound)
            || fs::rename(path, &stage).is_err()
            || sync_directory(parent).is_err()
        {
            return;
        }
        // clear_staging resumes deletion after a crash, never interpreting
        // a partly removed directory as a usable rollback copy.
        if remove_tree(&stage).is_ok() && sync_directory(parent).is_ok() {
            let _ = fs::remove_file(parent.join(format!(".{name}.owner")));
        }
    }

    pub(super) fn retire_older_copies(&self) {
        let Ok(saved) = self.published_copies() else {
            return;
        };
        let mut candidates = Vec::new();
        for copy in saved {
            if copy.matches_metadata() {
                candidates.push(copy);
            } else {
                self.note_changed_copy();
            }
        }
        if candidates.len() <= 2 {
            return;
        }
        // Only a real retirement warrants a full read. Prove both survivors
        // are good first, even when a same-size edit kept the old timestamp.
        let mut retained = 0;
        while let Some(copy) = candidates.pop() {
            if !verified_copy(&copy) {
                self.note_changed_copy();
                continue;
            }
            retained += 1;
            if retained == 2 {
                break;
            }
        }
        // Retire oldest first. Check each candidate immediately before moving it.
        for copy in &candidates {
            if !verified_copy(copy) {
                self.note_changed_copy();
                continue;
            }
            self.remove_copy(copy);
        }
    }
    fn note_changed_copy(&self) {
        if !self.integrity.changed_copy.replace(true) {
            eprintln!(
                "[native-storage] rollback copy changed or incomplete; preserving it outside rotation"
            );
        }
    }
    #[cfg(test)]
    pub(super) fn crash_point(&self, point: &str) -> Result<(), NativeStorageError> {
        if self.fault == Some(Fault::Crash)
            && std::env::var("BILIKARA_TEST_CRASH_STEP").as_deref() == Ok(point)
        {
            fs::write(self.directory.join("kill-ready"), point).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(20));
            panic!("parent did not kill the fixture");
        }
        let (stop, fail) = INJECTED.with(|v| {
            let mut v = v.borrow_mut();
            let step = v.steps.len();
            v.steps.push(point.into());
            #[cfg(windows)]
            if v.lock_after_backup && point == "local_copy_checked" {
                use std::os::windows::fs::OpenOptionsExt;
                v.manifest_lock = Some(
                    fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(self.directory.join(CHECKPOINT_FILE))
                        .unwrap(),
                );
            }
            let fail = v.fail.filter(|(at, _)| *at == step).map(|(_, kind)| kind);
            (v.stop == Some(step), fail)
        });
        if stop {
            panic!("stopped at {point}");
        }
        fail.map_or(Ok(()), |kind| {
            Err(NativeStorageError::io("Injected", kind.into()))
        })
    }
}

#[cfg(test)]
use crate::app_state::AppState;
use serde_json::json;
use std::collections::BTreeSet;

#[cfg(test)]
pub(crate) struct Fixture(PathBuf);
#[cfg(test)]
impl Fixture {
    pub(crate) fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stats-v2-test-{}",
            crate::app_state::user_sync::id().unwrap()
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("data")).unwrap();
        Self(path)
    }
    pub(crate) fn dir(&self) -> PathBuf {
        self.0.join("data")
    }
    pub(crate) fn bytes(&self) -> Vec<u8> {
        fs::read(self.dir().join(CHECKPOINT_FILE)).unwrap()
    }
    fn manifest(&self) -> Checkpoint {
        serde_json::from_slice(&self.bytes()).unwrap()
    }
    /// Where the upgrade keeps its copies.
    fn copies(&self) -> PathBuf {
        self.dir().join(COPIES)
    }
    fn backup(&self) -> PathBuf {
        fs::read_dir(self.copies())
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("pre-stats-v"))
            .unwrap()
            .path()
    }

    /// The fingerprint that a copy of the current checkpoint must have.
    fn archive(&self) -> Vec<u8> {
        let files = archive_files(&self.manifest());
        tree::archive(&self.dir(), None, &files).unwrap().0
    }
    /// Rolls the library back by hand, the pieces before the manifest.
    fn put_back(&self, copy: &Path) {
        for piece in fs::read_dir(copy.join("host-records")).unwrap() {
            let piece = piece.unwrap();
            fs::copy(
                piece.path(),
                self.dir().join("host-records").join(piece.file_name()),
            )
            .unwrap();
        }
        fs::copy(copy.join(CHECKPOINT_FILE), self.dir().join(CHECKPOINT_FILE)).unwrap();
    }

    pub(crate) fn seed(&self, version: u32) -> AppStateSeed {
        self.seed_with(version, |_| {})
    }

    pub(crate) fn seed_with(
        &self,
        version: u32,
        prepare: impl FnOnce(&mut AppStateSeed),
    ) -> AppStateSeed {
        let mut seed:AppStateSeed=serde_json::from_value(json!({
            "session_started_at":1, "session_played_file":"test.json","updated_at":5,
            "session_users":["Alice"],
            "gatcha_pool_preferences":{"old":{"flag":true}},
            "session_played": (1..=2).map(|n| json!({
                "item_id":format!("old-{n}"), "key":format!("BV0000000001_p{n}"), "display_title":"Legacy",
                "title":"Legacy", "part_title":"","original_url":"","resolved_url":"","bvid":"BV0000000001",
                "page":n,"aid":1,"cid":n,"played_at":2,"ended_at":3,"threshold_reached":true
            })).collect::<Vec<_>>()
        })).unwrap();
        if version == 4 {
            let singer = "11111111-0000-4000-8000-000000000000";
            let songs: Vec<_> = (1..=21)
                .map(|n| {
                    json!({
                        "event_id":format!("11111111-0000-4000-8000-{n:012}"),
                        "singer_id":singer,"bvid":"BV0000000001","page":n,"ended_at":3000
                    })
                })
                .collect();
            let rows = json!({"singers":[{"singer_id":singer,"display_name":"Alice","name_updated_at":1,"last_used_at":1}],
                "songs":songs,"sources":[],"favlists":[]});
            seed.user_sync = serde_json::from_value(
                json!({"accounts":{"42":{"view":rows,"sealed":[rows],"disabled":true}}}),
            )
            .unwrap();
        }
        prepare(&mut seed);
        let path = self.dir().join(CHECKPOINT_FILE);
        if version == 1 {
            fs::write(
                path,
                serde_json::to_vec(&json!({"schema_version":1,"state":seed})).unwrap(),
            )
            .unwrap();
        } else {
            let (mut store, _) = NativeHostStorage::open(&self.dir()).unwrap();
            store.save(seed.clone()).unwrap();
            if version == 2 {
                let mut c = self.manifest();
                c.schema_version = 2;
                c.records.remove("gatcha_pool_preferences");
                c.state.gatcha_pool_preferences = seed.gatcha_pool_preferences.clone();
                fs::write(path, serde_json::to_vec(&c).unwrap()).unwrap();
            }
        }
        let nested = self.dir().join("cache").join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("sample.bin"), [0, 255, 32]).unwrap();
        fs::write(self.dir().join("host-network.json"), b"{}").unwrap();
        assert_eq!(self.manifest().schema_version, version);
        seed
    }
    /// An upgraded library. Its account has songs that wait to be sent.
    pub(crate) fn seed_v5(&self, songs: usize) -> AppStateSeed {
        let mut seed = self.seed(4);
        let id = |n: usize| format!("22222222-0000-4000-8000-{n:012}");
        let draft: BTreeMap<_, _> = (1..=songs)
            .map(|n| {
                let song = json!({
                    "event_id":id(n), "session_id":id(900_000), "partial_session":false,
                    "singer_id":id(0), "consent_id":id(0), "consent_rev":"1",
                    "bvid":"BV1z84y1p7oS", "page":1, "started_ms":1000, "ended_ms":2000,
                    "end_offset_min":540, "tzid":"Asia/Tokyo", "qualified":true,
                    "rule":"progress_50_v1", "origin":"native_v2"
                });
                (id(n), song)
            })
            .collect();
        let mut account = json!(crate::app_state::stats_v2::Account::default());
        account["epoch"] = json!("3");
        account["rev"] = json!("8");
        account["profiles"][id(0)] =
            json!({"display_name":"Alice","profile_rev":"1","last_used_ms":1000});
        account["draft"] = json!(draft);
        account["allow_remote_account_records"] = json!(true);
        let mut store = json!(crate::app_state::stats_v2::Store::default());
        store["accounts"]["42"] = account;
        seed.stats_v2 = Some(serde_json::from_value(store).unwrap());
        let (mut db, _) = self.open();
        db.save(seed.clone()).unwrap();
        assert_eq!(self.manifest().schema_version, 5);
        seed
    }
    fn open(&self) -> (NativeHostStorage, AppStateSeed) {
        let (storage, seed) = NativeHostStorage::open_mode(&self.dir(), Mode::IsolatedV5).unwrap();
        (storage, seed.unwrap())
    }
}
/// A record of the empty history in this copy: two bytes that a test can edit.
#[cfg(test)]
fn small_piece(copy: &Path) -> PathBuf {
    let bytes = fs::read(copy.join(CHECKPOINT_FILE)).unwrap();
    let saved: Checkpoint = serde_json::from_slice(&bytes).unwrap();
    let piece = copy.join("host-records").join(&saved.records["history"][0]);
    assert_eq!(fs::read(&piece).unwrap(), b"[]");
    piece
}
#[cfg(test)]
impl Drop for Fixture {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        // A second panic would end the program and hide the first one.
        if !std::thread::panicking() {
            removed.unwrap();
        }
    }
}

#[test]
fn stats_v2_upgrade_complete_tree_and_legacy_recovery() {
    for version in 1..=4 {
        let dir = Fixture::new();
        let seed = dir.seed(version);
        let original = dir.bytes();
        let stamp = dir.archive();
        let mut app = AppState::default();
        let init = app.initialize_mode(&dir.dir(), seed.clone(), Mode::IsolatedV5);
        assert!(init.error().is_none(), "{:?}", init.error());
        let backup = dir.backup();
        assert_eq!(tree::data_tree(&backup, None, true).unwrap(), stamp);
        // One copy, with an end. A second one beside the checkpoint would pin
        // the old account records for good.
        let second = format!("host-state.v{version}.backup.json");
        assert!(!dir.dir().join(second).exists());
        let c = dir.manifest();
        assert_eq!((c.schema_version, c.records.len()), (5, 9));
        assert!(c.records.contains_key("stats_v2") && c.records.contains_key("user_sync"));
        assert!(!String::from_utf8_lossy(&dir.bytes()).contains("session_id"));
        drop(app);
        let (storage, loaded) = dir.open();
        assert_eq!(loaded.session_played, seed.session_played);
        assert_eq!(loaded.user_sync, seed.user_sync);
        if version == 4 {
            assert_eq!(loaded.user_sync.accounts["42"].view.songs.len(), 21);
            assert_eq!(loaded.session_played.len(), 2);
        }
        let store = loaded.stats_v2.unwrap();
        assert!(store.room.partial_since_upgrade && store.room.rows.is_empty());
        assert!(store.accounts.is_empty());
        drop(storage);
        let v5 = dir.bytes();
        let (db, again) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(again.unwrap().stats_v2, Some(store));
        drop(db);
        assert_eq!(dir.bytes(), v5);
        let copy = dir.0.join("restore");
        fs::create_dir(&copy).unwrap();
        tree::data_tree(&backup, Some(&copy), true).unwrap();
        let (_legacy, restored) = NativeHostStorage::open(&copy).unwrap();
        assert_eq!(restored, Some(seed.clone()));
        assert_eq!(fs::read(copy.join(CHECKPOINT_FILE)).unwrap(), original);
        assert_eq!(tree::data_tree(&backup, None, true).unwrap(), stamp);
    }
}

#[test]
fn stats_v2_legacy_defaults_and_unknown_or_incomplete_records() {
    for version in [3, 4] {
        let dir = Fixture::new();
        let seed = dir.seed(version);
        let mut app = AppState::default();
        assert!(
            app.initialize_mode(&dir.dir(), seed.clone(), Mode::Stored)
                .error()
                .is_none()
        );
        drop(app);
        assert_eq!(dir.manifest().schema_version, version);
        assert!(!dir.manifest().records.contains_key("stats_v2"));
        assert_eq!(dir.manifest().records.len(), (version + 4) as usize);
        let mut c = dir.manifest();
        for unsupported in [0, 9] {
            c.schema_version = unsupported;
            let bytes = serde_json::to_vec(&c).unwrap();
            fs::write(dir.dir().join(CHECKPOINT_FILE), &bytes).unwrap();
            assert!(NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).is_err());
            assert_eq!(dir.bytes(), bytes);
        }
        c.schema_version = version;
        c.records.remove("session_played");
        let bytes = serde_json::to_vec(&c).unwrap();
        fs::write(dir.dir().join(CHECKPOINT_FILE), &bytes).unwrap();
        assert!(NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).is_err());
        assert_eq!(dir.bytes(), bytes);
    }
}

#[test]
fn stats_v2_no_space_interruption_or_corruption_preserves_committed_generation() {
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let old = dir.bytes();
    let stable = tree::data_tree(&dir.dir(), None, true).unwrap();
    let (legacy, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    assert!(NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).is_err());
    let (c, bytes) = NativeHostStorage::read_checkpoint(&dir.dir())
        .unwrap()
        .unwrap();
    let err = legacy.backup_with_space(&c, &bytes, 0).unwrap_err();
    assert!(err.details["required_bytes"].as_u64().unwrap() > bytes.len() as u64);
    assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), stable);
    drop(legacy);
    for fault in [Fault::PartialRecord, Fault::Publish] {
        let (mut storage, mut loaded) = dir.open();
        assert_eq!(loaded, seed);
        storage.fault = Some(fault);
        loaded.stats_v2 = Some(Default::default());
        loaded.gatcha_pool_preferences.clear();
        assert!(storage.save(loaded).is_err());
        drop(storage);
        assert_eq!(dir.bytes(), old);
        fs::write(dir.dir().join("host-state.pending"), b"{").unwrap();
        assert_eq!(
            NativeHostStorage::read_checkpoint(&dir.dir())
                .unwrap()
                .unwrap()
                .0
                .state,
            seed
        );
    }
    let (mut storage, mut loaded) = dir.open();
    loaded.stats_v2 = Some(Default::default());
    storage.save(loaded.clone()).unwrap();

    let part = dir
        .dir()
        .join("host-records")
        .join(&dir.manifest().records["stats_v2"][0]);
    let original = fs::read(&part).unwrap();
    fs::write(&part, b"bad").unwrap();
    assert!(storage.load().is_err());
    loaded.updated_at += 1.;
    loaded.gatcha_pool_preferences.clear();
    storage.save(loaded.clone()).unwrap();
    assert_eq!(fs::read(&part).unwrap(), original);
    assert_eq!(storage.load().unwrap(), Some(loaded));
    let good = dir.bytes();
    for field in ["stats_v2", "user_sync"] {
        let mut c: Checkpoint = serde_json::from_slice(&good).unwrap();
        c.records.remove(field);
        let invalid = serde_json::to_vec(&c).unwrap();
        fs::write(dir.dir().join(CHECKPOINT_FILE), &invalid).unwrap();
        assert!(storage.load().is_err());
        assert_eq!(dir.bytes(), invalid);
    }
}

#[test]
fn stats_v2_gc_keeps_every_rollback_even_after_same_version_reupgrade() {
    let dir = Fixture::new();
    let original = dir.seed(4);
    let first = dir.bytes();
    let (mut storage, mut seed) = dir.open();
    seed.stats_v2 = Some(Default::default());
    seed.gatcha_pool_preferences.clear();
    storage.save(seed).unwrap();
    drop(storage);
    dir.put_back(&dir.backup());
    assert_eq!(dir.bytes(), first);
    let (mut legacy, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
    assert_eq!(loaded, Some(original.clone()));
    let mut changed = original.clone();
    changed
        .gatcha_pool_preferences
        .insert("new".into(), json!([1, 2]));
    legacy.save(changed.clone()).unwrap();
    drop(legacy);
    let second = dir.bytes();
    let (mut storage, mut next) = dir.open();
    assert_eq!(next, changed);
    next.stats_v2 = Some(Default::default());
    next.gatcha_pool_preferences.clear();
    storage.save(next).unwrap();
    let copies = owned_copies(&dir.copies()).unwrap();
    assert_eq!(copies.len(), 2);
    for (copy, (bytes, expected)) in copies.iter().zip([(first, original), (second, changed)]) {
        let (saved, original) = NativeHostStorage::read_checkpoint(&copy.path)
            .unwrap()
            .unwrap();
        assert_eq!((saved.state, original), (expected, bytes));
    }
}

#[test]
fn stats_v2_rejects_bad_old_parts_before_upgrade() {
    let dir = Fixture::new();
    dir.seed(4);
    let part = dir
        .dir()
        .join("host-records")
        .join(&dir.manifest().records["user_sync"][0]);
    fs::write(&part, b"broken").unwrap();
    let before = tree::data_tree(&dir.dir(), None, true).unwrap();
    assert!(NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).is_err());
    assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn stats_v2_process_exit_before_replace_leaves_legacy_readable() {
    const ENV: &str = "BILIKARA_TEST_STATS_CRASH";
    if let Some(dir) = std::env::var_os(ENV) {
        let dir = PathBuf::from(dir);
        require_fixture(&dir).unwrap();
        assert_eq!(fs::read(dir.join("crash-test")).unwrap(), b"fixture");
        let (mut writer, seed) = NativeHostStorage::open_mode(&dir, Mode::IsolatedV5).unwrap();
        let mut seed = seed.unwrap();
        seed.stats_v2 = Some(Default::default());
        writer.fault = Some(Fault::ExitBeforeReplace);
        writer.save(seed).unwrap();
        panic!("checkpoint was published");
    }
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let old = dir.bytes();
    fs::write(dir.dir().join("crash-test"), b"fixture").unwrap();
    let status=std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "native_host_storage::upgrade::stats_v2_process_exit_before_replace_leaves_legacy_readable"])
        .env(ENV,dir.dir()).status().unwrap();
    assert_eq!(status.code(), Some(91));
    let temp = fs::read(dir.dir().join("host-state.pending")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Checkpoint>(&temp)
            .unwrap()
            .schema_version,
        5
    );
    assert_eq!(dir.bytes(), old);
    let (legacy, restored) = NativeHostStorage::open(&dir.dir()).unwrap();
    assert_eq!(restored, Some(seed.clone()));
    drop(legacy);
    let (mut writer, mut loaded) = dir.open();
    assert_eq!(loaded, seed);
    loaded.stats_v2 = Some(Default::default());
    writer.save(loaded).unwrap();
    assert_eq!(dir.manifest().schema_version, 5);
    assert_eq!(fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap(), old);
}

#[test]
fn stats_v2_isolated_mode_rejects_non_fixture_paths_before_locking() {
    let dir = Fixture::new();
    let sibling = dir.0.join("other");
    fs::create_dir(&sibling).unwrap();
    for path in [&dir.0, &sibling] {
        for mode in [Mode::IsolatedV5, Mode::Upgrade(None)] {
            let error = NativeHostStorage::open_mode(path, mode).unwrap_err();
            assert_eq!(error.kind, "native_storage_path");
            assert!(!path.join("host-state.lock").exists());
        }
    }
}

#[test]
fn stats_v2_unreadable_backup_defers_collection() {
    let dir = Fixture::new();
    dir.seed(4);
    let (mut storage, mut seed) = dir.open();
    let part = dir
        .dir()
        .join("host-records")
        .join(format!("{:x}.part", Sha256::digest(b"old")));
    fs::write(&part, b"old").unwrap();
    let backup = dir.dir().join("host-state.v4.stale.backup.json");
    fs::write(&backup, b"{").unwrap();
    seed.stats_v2 = Some(Default::default());
    storage.save(seed.clone()).unwrap();
    assert_eq!(fs::read(&part).unwrap(), b"old");
    assert_eq!(fs::read(&backup).unwrap(), b"{");
    fs::remove_file(backup).unwrap();
    seed.gatcha_pool_preferences.clear();
    storage.save(seed).unwrap();
    assert!(!part.exists());
}

#[test]
fn stats_v2_retry_one_verified_copy_without_media() {
    let dir = Fixture::new();
    dir.seed(4);
    for i in 0..5 {
        fs::write(
            dir.dir().join("host-network.json"),
            format!("{{\"n\":{i}}}"),
        )
        .unwrap();
        let _ = dir.open();
    }
    assert_eq!(
        fs::read_dir(dir.copies())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .count(),
        1
    );
    assert!(!dir.backup().join("cache").exists());
    assert!(!dir.backup().join("host-network.json").exists());
}

#[test]
fn stats_v2_unclaimed_and_changed_copies_survive_retries_and_retirement() {
    for damage in [
        "missing",
        "truncated",
        "non-utf8",
        "max-sequence",
        "changed",
    ] {
        let dir = Fixture::new();
        let mut seed = dir.seed(4);
        drop(dir.open());
        let original = dir.backup();
        let name = original.file_name().unwrap().to_string_lossy();
        let marker = dir.copies().join(format!(".{name}.owner"));
        let before = tree::data_tree(&original, None, true).unwrap();
        match damage {
            "missing" => fs::remove_file(&marker).unwrap(),
            "truncated" => fs::write(&marker, b"stats-upgrade-3").unwrap(),
            "non-utf8" => fs::write(&marker, [0xff, 0xfe]).unwrap(),
            "max-sequence" => {
                let stamp = tree::rollback_stamp(&original).unwrap();
                fs::write(&marker, format!("{MARKER} {name} {} {stamp} 0", u64::MAX)).unwrap();
            }
            // Even a byte-perfect tree cannot override a previous changed verdict.
            _ => owned_copies(&dir.copies()).unwrap()[0].remember_change(),
        }
        let expected = fs::read(&marker).ok();
        if damage == "changed" {
            let text = String::from_utf8(expected.clone().unwrap()).unwrap();
            assert!(text.contains(" changed "), "{text}");
        }
        let check = |count| {
            assert_eq!(fs::read(&marker).ok(), expected);
            assert_eq!(tree::data_tree(&original, None, true).unwrap(), before);
            assert_eq!(
                fs::read_dir(dir.copies())
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|e| e.file_name().to_string_lossy().starts_with("pre-stats-"))
                    .count(),
                count,
                "{damage}"
            );
        };
        for _ in 0..5 {
            drop(dir.open());
            check(2);
        }
        // Force a real rotation, then repeat ordinary cold opens.
        for volume in [21, 22] {
            seed.player_settings.volume_percent = volume;
            NativeHostStorage::open(&dir.dir())
                .unwrap()
                .0
                .save(seed.clone())
                .unwrap();
            drop(dir.open());
        }
        check(4);
        let (mut db, mut state) = dir.open();
        state.stats_v2 = Some(Default::default());
        db.save(state).unwrap();
        drop(db);
        for _ in 0..5 {
            drop(dir.open());
            check(3);
        }
    }
}

#[test]
fn stats_v2_upgrade_does_not_overwrite_an_unmarked_identical_name() {
    let dir = Fixture::new();
    dir.seed(4);
    let id = Sha256::digest(dir.archive());
    let manual = dir.copies().join(format!(
        "pre-stats-v4-{:x}-{id:x}",
        Sha256::digest(dir.bytes())
    ));
    fs::create_dir_all(&manual).unwrap();
    fs::write(manual.join("personal"), b"manual").unwrap();
    for _ in 0..3 {
        drop(dir.open());
    }
    assert_eq!(owned_copies(&dir.copies()).unwrap().len(), 1);
    assert_eq!(fs::read(manual.join("personal")).unwrap(), b"manual");
}

#[test]
fn stats_v2_upgrade_interrupted_retirement_cleans_only_the_owned_tombstone() {
    let dir = Fixture::new();
    dir.seed(4);
    let (mut db, mut s) = dir.open();
    s.stats_v2 = Some(Default::default());
    db.save(s).unwrap();
    drop(db);
    let backup = dir.backup();
    let name = backup.file_name().unwrap().to_string_lossy();
    let stage = dir.copies().join(format!(".{name}.staging"));
    fs::rename(&backup, &stage).unwrap();
    fs::remove_file(stage.join(CHECKPOINT_FILE)).unwrap();
    drop(dir.open());
    assert!(!stage.exists());
    assert!(!dir.copies().join(format!(".{name}.owner")).exists());
}

#[test]
fn legacy_backup_refs_cached_once_even_with_large_inline_v1() {
    let dir = Fixture::new();
    let mut seed = dir.seed(3);
    fs::write(
        dir.dir().join("host-state.v1.backup.json"),
        vec![b' '; 1_000_000],
    )
    .unwrap();
    fs::write(dir.dir().join("host-state.v3.backup.json"), dir.bytes()).unwrap();
    BACKUP_READS.with(|n| n.set(0));
    let (mut storage, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    let at_open = BACKUP_READS.with(|n| n.get());
    for i in 0..4 {
        seed.gatcha_pool_preferences
            .insert("rolling".into(), json!(i));
        storage.save(seed.clone()).unwrap();
    }
    assert_eq!(BACKUP_READS.with(|n| n.get()), at_open);
    assert_eq!(at_open, 1);
}

#[test]
fn legacy_bad_backup_bounds_new_records_across_restarts() {
    let dir = Fixture::new();
    let mut seed = dir.seed(3);
    let records = dir.dir().join("host-records");
    let old = records.join(format!("{:x}.part", Sha256::digest(b"old")));
    fs::write(&old, b"old").unwrap();
    fs::write(dir.dir().join("host-state.v3.backup.json"), b"{").unwrap();
    for round in 0..4 {
        let (mut storage, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        #[cfg(feature = "native-host")]
        assert_eq!(
            storage.health().unwrap()["unreadable_rollback_manifest"],
            true
        );
        for i in 0..60 {
            seed.gatcha_pool_preferences
                .insert("rolling".into(), json!([round, i]));
            storage.save(seed.clone()).unwrap();
            if i % 15 == 0 {
                storage.preserve_checkpoint(3, &dir.bytes()).unwrap();
            }
            assert!(fs::read_dir(&records).unwrap().count() <= 12);
        }
    }
    assert_eq!(
        fs::read(dir.dir().join("host-state.v3.backup.json")).unwrap(),
        b"{"
    );
    assert_eq!(fs::read(old).unwrap(), b"old");
    let mut versions = 0;
    for entry in fs::read_dir(dir.dir()).unwrap().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .ends_with(".backup.json")
            && entry.file_name() != "host-state.v3.backup.json"
        {
            let mut c: Checkpoint =
                serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap();
            NativeHostStorage::restore_records(&dir.dir(), &mut c, &mut Default::default())
                .unwrap();
            versions += 1;
        }
    }
    assert_eq!(versions, 2);
}

#[test]
fn legacy_rotation_preserves_same_length_edits_to_indexed_backups() {
    let dir = Fixture::new();
    let mut seed = dir.seed(3);
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    db.preserve_checkpoint(3, &dir.bytes()).unwrap();
    let mut publish = |volume| {
        seed.player_settings.volume_percent = volume;
        db.save(seed.clone()).unwrap();
        let bytes = dir.bytes();
        db.preserve_checkpoint(3, &bytes).unwrap();
        format!("{:x}", Sha256::digest(bytes))
    };
    let old = publish(31);
    let path = dir.dir().join(format!("host-state.v3.{old}.backup.json"));
    let mut edited = fs::read(&path).unwrap();
    edited[0] ^= 1;
    overwrite_preserving_stamp(&path, &edited);
    let keep = [publish(32), publish(33)];
    let index = fs::read(dir.dir().join("host-state.v3.automatic.json")).unwrap();
    assert_eq!(serde_json::from_slice::<Vec<String>>(&index).unwrap(), keep);
    assert_eq!(fs::read(path).unwrap(), edited);
}

#[test]
fn legacy_auto_backups_keep_first_and_two_latest() {
    let dir = Fixture::new();
    let mut seed = dir.seed(3);
    let (mut storage, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    for n in 0..8 {
        seed.gatcha_pool_preferences
            .insert("rolling".into(), json!(n));
        storage.save(seed.clone()).unwrap();
        storage.preserve_checkpoint(3, &dir.bytes()).unwrap();
    }
    let saved: Vec<_> = fs::read_dir(dir.dir())
        .unwrap()
        .flatten()
        .filter(|p| p.file_name().to_string_lossy().ends_with(".backup.json"))
        .collect();
    assert_eq!(saved.len(), 3);
    assert!(
        saved
            .iter()
            .any(|p| fs::read(p.path()).unwrap() == dir.bytes())
    );
}

#[test]
fn stats_v2_retire_only_on_verified_cold_open() {
    let dir = Fixture::new();
    let manual = dir.copies().join("pre-stats-v4-manual");
    fs::create_dir_all(&manual).unwrap();
    let mut seed = dir.seed(4);
    let mut originals: Vec<Vec<u8>> = Vec::new();
    for n in 0..3 {
        if let Some(previous) = originals.last() {
            let copies = owned_copies(&dir.copies()).unwrap();
            dir.put_back(&copies.last().unwrap().path);
            assert_eq!(&dir.bytes(), previous);
        }
        let (mut old, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        seed.gatcha_pool_preferences
            .insert("upgrade".into(), json!(n));
        old.save(seed.clone()).unwrap();
        drop(old);
        originals.push(dir.bytes());
        let (mut writer, mut next) = dir.open();
        if n == 2 {
            // A third verified copy must not cause early retirement, even
            // when the upgrade cannot afford to proceed after staging it.
            let (c, bytes) = NativeHostStorage::read_checkpoint(&dir.dir())
                .unwrap()
                .unwrap();
            let err = writer.backup_with_space(&c, &bytes, 0).unwrap_err();
            assert_eq!(err.details["available_bytes"], 0);
            assert_eq!(owned_copies(&dir.copies()).unwrap().len(), 3);
            assert_eq!(dir.bytes(), bytes);
        }
        next.stats_v2 = Some(Default::default());
        writer.fault = Some(Fault::Publish);
        assert!(writer.save(next.clone()).is_err());
        drop(writer);
        assert_eq!(owned_copies(&dir.copies()).unwrap().len(), n + 1);
        let (mut writer, _) = dir.open();
        writer.save(next).unwrap();
        drop(writer);
        assert_eq!(owned_copies(&dir.copies()).unwrap().len(), n + 1);
        drop(dir.open());
        let saved = owned_copies(&dir.copies()).unwrap();
        assert_eq!(saved.len(), (n + 1).min(2));
        for (copy, expected) in saved.iter().rev().zip(originals.iter().rev()) {
            let path = &copy.path;
            assert_eq!(&fs::read(path.join(CHECKPOINT_FILE)).unwrap(), expected);
            assert!(!path.join("cache").exists());
        }
        assert!(manual.exists());
    }
}

#[test]
fn stats_v2_legacy_cacheless_rollback_requeues_media() {
    let dir = Fixture::new();
    let mut seed = dir.seed(4);
    seed.player_settings.volume_percent = 37;
    seed.history.push(serde_json::from_value(json!({"key":"song","display_title":"Song","original_url":"https://example.test/1","resolved_url":"https://example.test/1","requested_at":1})).unwrap());
    seed.playlist.push(serde_json::from_value(json!({
        "id":"cached","original_url":"https://example.test/1","resolved_url":"https://example.test/1",
        "bvid":"BV1z84y1p7oS","page":1,"aid":1,"cid":2,"title":"Song","part_title":"P1","display_title":"Song","cover_url":"",
        "embed_url":"","requester_name":"Alice","cache_status":"ready","cache_progress":100.0
    })).unwrap());
    NativeHostStorage::open(&dir.dir())
        .unwrap()
        .0
        .save(seed.clone())
        .unwrap();
    drop(dir.open());
    let copy = dir.0.join("legacy-restore");
    fs::create_dir(&copy).unwrap();
    tree::data_tree(&dir.backup(), Some(&copy), true).unwrap();
    assert!(!copy.join("cache").exists());
    let mut app = AppState::default();
    let r = app.initialize_mode(&copy, seed.clone(), Mode::Stored);
    assert!(r.error().is_none(), "{:?}", r.error());
    drop(app);
    let restored = NativeHostStorage::open(&copy).unwrap().1.unwrap();
    assert_eq!(restored.history, seed.history);
    assert_eq!(restored.playlist[0].id, "cached");
    assert_eq!(restored.playlist[0].cache_status, "pending");
    assert_eq!(restored.player_settings.volume_percent, 37);
}

#[test]
fn stats_v2_rechecks_rollback_content_before_reusing_matching_manifest() {
    for damage in 0..4 {
        let dir = Fixture::new();
        let mut seed = dir.seed(4);
        drop(dir.open());
        let backup = dir.backup();
        match damage {
            0 => {
                let (mut legacy, loaded) = NativeHostStorage::open(&backup).unwrap();
                assert_eq!(loaded, Some(seed.clone()));
                seed.player_settings.volume_percent = 37;
                legacy.save(seed).unwrap();
            }
            1 => {
                overwrite_preserving_stamp(&small_piece(&backup), b"{}");
                assert!(owned_copies(&dir.copies()).unwrap()[0].matches_metadata());
            }
            2 => fs::remove_dir_all(backup.join("host-records")).unwrap(),
            _ => {
                fs::create_dir(backup.join("cache")).unwrap();
                fs::write(backup.join("cache/track"), b"old host download").unwrap();
            }
        }
        let changed = tree::data_tree(&backup, None, true).unwrap();
        let expected = dir.archive();
        let original = dir.bytes();
        for attempt in 0..5 {
            let (mut db, mut state) = dir.open();
            if attempt == 0 {
                assert!(db.integrity.changed_copy.get());
            }
            assert_eq!(dir.bytes(), original);
            let copies = owned_copies(&dir.copies()).unwrap();
            assert_eq!(copies.len(), 2);
            let good = &copies.last().unwrap().path;
            assert_ne!(good, &backup);
            assert_eq!(tree::data_tree(good, None, true).unwrap(), expected);
            assert_eq!(tree::data_tree(&backup, None, true).unwrap(), changed);
            if attempt == 4 {
                state.stats_v2 = Some(Default::default());
                db.save(state.clone()).unwrap();
                drop(db);
                assert_eq!(dir.open().1, state);
                assert_eq!(tree::data_tree(&backup, None, true).unwrap(), changed);
            }
        }
    }
}

#[test]
fn stats_v2_reuse_refreshes_the_last_two_verified_copies() {
    let dir = Fixture::new();
    let mut seed = dir.seed(4);
    let mut expected = Vec::new();
    for n in [1, 2, 1, 3] {
        seed.player_settings.volume_percent = n;
        NativeHostStorage::open(&dir.dir())
            .unwrap()
            .0
            .save(seed.clone())
            .unwrap();
        expected.push(dir.bytes());
        drop(dir.open());
    }
    assert_eq!(expected[0], expected[2]);
    let (mut db, mut s) = dir.open();
    s.stats_v2 = Some(Default::default());
    db.save(s).unwrap();
    drop(db);
    drop(dir.open());
    let saved: Vec<_> = owned_copies(&dir.copies())
        .unwrap()
        .into_iter()
        .map(|copy| fs::read(copy.path.join(CHECKPOINT_FILE)).unwrap())
        .collect();
    assert_eq!(saved, expected[2..]);
}

#[cfg(test)]
fn overwrite_preserving_stamp(path: &Path, bytes: &[u8]) {
    let before = fs::metadata(path).unwrap();
    assert_eq!(before.len(), bytes.len() as u64);
    fs::write(path, bytes).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();
}

#[test]
fn stats_v2_cold_open_checks_rollback_metadata_without_opening_payloads() {
    let dir = Fixture::new();
    dir.seed(4);
    let (mut db, mut state) = dir.open();
    state.stats_v2 = Some(Default::default());
    db.save(state).unwrap();
    drop(db);
    let backup = dir.backup();
    let reopen = |changed| {
        tree::CONTENT_OPENS.with(|n| n.set(0));
        let (storage, _) = dir.open();
        assert_eq!(tree::CONTENT_OPENS.with(|n| n.get()), 0);
        assert_eq!(storage.integrity.changed_copy.get(), changed);
        assert!(backup.exists());
    };
    reopen(false);
    // A restored Host may download media here without changing its manifest.
    let cache = backup.join("cache");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("track"), b"downloaded").unwrap();
    reopen(true);
    assert_eq!(fs::read(cache.join("track")).unwrap(), b"downloaded");
    fs::remove_dir_all(cache).unwrap();
    reopen(false);
    let side = small_piece(&backup);
    let modified = fs::metadata(&side).unwrap().modified().unwrap();
    let touch = |when| {
        File::options()
            .write(true)
            .open(&side)
            .unwrap()
            .set_modified(when)
            .unwrap()
    };
    touch(modified - std::time::Duration::from_secs(60));
    reopen(true);
    fs::write(&side, b"longer").unwrap();
    touch(modified);
    reopen(true);
    fs::write(&side, b"[]").unwrap();
    touch(modified);
    reopen(false);
    // Even with identical length and timestamp the manifest must be read.
    let manifest = backup.join(CHECKPOINT_FILE);
    let mut bytes = fs::read(&manifest).unwrap();
    bytes[0] ^= 1;
    overwrite_preserving_stamp(&manifest, &bytes);
    reopen(true);
    assert_eq!(fs::read(manifest).unwrap(), bytes);
}

#[test]
fn stats_v2_used_copies_never_force_repeated_payload_reads() {
    for (used, hidden) in [(1, false), (3, false), (1, true), (3, true)] {
        let dir = Fixture::new();
        let mut seed = dir.seed(4);
        for n in 1..=3 {
            seed.player_settings.volume_percent = n;
            NativeHostStorage::open(&dir.dir())
                .unwrap()
                .0
                .save(seed.clone())
                .unwrap();
            drop(dir.open());
        }
        let (mut db, mut state) = dir.open();
        state.stats_v2 = Some(Default::default());
        db.save(state).unwrap();
        drop(db);
        let copies = owned_copies(&dir.copies()).unwrap();
        assert_eq!(copies.len(), 3);
        let pieces: Vec<_> = copies.iter().map(|copy| small_piece(&copy.path)).collect();
        for (copy, piece) in copies[..used].iter().zip(&pieces) {
            if hidden {
                overwrite_preserving_stamp(piece, b"{}");
                assert!(copy.matches_metadata());
                continue;
            }
            let cache = copy.path.join("cache");
            fs::create_dir(&cache).unwrap();
            let file = File::create_new(cache.join("track")).unwrap();
            #[cfg(windows)]
            mark_sparse(&file);
            file.set_len(1 << 30).unwrap();
        }
        for turn in 0..5 {
            tree::CONTENT_BYTES.with(|n| n.set(0));
            let (storage, _) = dir.open();
            assert!(storage.integrity.changed_copy.get());
            let bytes = tree::CONTENT_BYTES.with(|n| n.get());
            if hidden && turn == 0 {
                assert!(bytes > 0);
            } else {
                assert_eq!(bytes, 0, "{used} used, hidden {hidden}, open {turn}");
            }
            assert_eq!(owned_copies(&dir.copies()).unwrap().len(), 3);
            for (copy, piece) in copies[..used].iter().zip(&pieces) {
                if hidden {
                    assert_eq!(fs::read(piece).unwrap(), b"{}");
                    continue;
                }
                assert_eq!(
                    fs::metadata(copy.path.join("cache/track")).unwrap().len(),
                    1 << 30
                );
            }
        }
    }
}

#[cfg(all(test, windows))]
fn mark_sparse(file: &File) {
    use std::os::windows::io::AsRawHandle;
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
    let mut returned = 0;
    // SAFETY: FSCTL_SET_SPARSE takes no buffer and the handle is synchronous.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            0x900c4,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", io::Error::last_os_error());
}

#[test]
fn stats_v2_retirement_rechecks_tree_digest_and_excludes_changed_copies() {
    let dir = Fixture::new();
    let mut seed = dir.seed(4);
    for n in 1..=4 {
        seed.player_settings.volume_percent = n;
        NativeHostStorage::open(&dir.dir())
            .unwrap()
            .0
            .save(seed.clone())
            .unwrap();
        drop(dir.open());
    }
    let copies = owned_copies(&dir.copies()).unwrap();
    let edit: Vec<_> = copies.iter().map(|copy| small_piece(&copy.path)).collect();
    for n in [0, 3] {
        // Both the oldest and newest look unchanged to the startup filter.
        overwrite_preserving_stamp(&edit[n], b"{}");
        assert!(copies[n].matches_metadata());
    }
    let (mut db, mut s) = dir.open();
    s.stats_v2 = Some(Default::default());
    db.save(s).unwrap();
    drop(db);
    drop(dir.open());
    for n in [0, 3] {
        assert_eq!(fs::read(&edit[n]).unwrap(), b"{}");
    }
    assert!(!copies[1].path.exists());
    assert!(copies[2].path.exists());
}

#[test]
fn legacy_detects_a_replaced_backup_while_running() {
    let dir = Fixture::new();
    let mut s = dir.seed(3);
    let backup = dir.dir().join("host-state.v3.backup.json");
    fs::write(&backup, dir.bytes()).unwrap();
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    s.gatcha_pool_preferences.insert("added".into(), json!(1));
    db.save(s.clone()).unwrap();
    let mut bytes = dir.bytes();
    bytes.extend_from_slice(b"   ");
    fs::write(&backup, &bytes).unwrap();
    s.gatcha_pool_preferences.clear();
    db.save(s).unwrap();
    let mut saved: Checkpoint = serde_json::from_slice(&bytes).unwrap();
    NativeHostStorage::restore_records(&dir.dir(), &mut saved, &mut Default::default()).unwrap();
    assert_eq!(saved.state.gatcha_pool_preferences["added"], json!(1));
}

#[test]
fn legacy_pin_count_bounded_by_active_unreadable_manifests_after_faults() {
    let dir = Fixture::new();
    let mut s = dir.seed(3);
    let mut random = 7u32;
    let mut db = NativeHostStorage::open(&dir.dir()).unwrap().0;
    for i in 0..55 {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        let target = dir
            .dir()
            .join(format!("host-state.v3.{}.backup.json", random % 3));
        match random >> 30 {
            0 => {
                let _ = fs::remove_file(&target);
            }
            1 => fs::write(&target, dir.bytes()).unwrap(),
            _ => fs::write(&target, vec![b'{'; i + 1]).unwrap(),
        }
        if i % 7 == 0 {
            drop(db);
            db = NativeHostStorage::open(&dir.dir()).unwrap().0;
        }
        s.gatcha_pool_preferences.insert("i".into(), json!(i));
        db.save(s.clone()).unwrap();
        let count = fs::read_dir(dir.dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".pins"))
            .count();
        assert!(count <= 3, "{count} pins for at most three bad manifests");
    }
}

#[test]
fn stats_v2_interrupted_upgrade_only_cleans_marked_staging() {
    let dir = Fixture::new();
    dir.seed(4);
    drop(dir.open());
    let backup = dir.backup();
    let stage = dir.copies().join(format!(
        ".{}.staging",
        backup.file_name().unwrap().to_string_lossy()
    ));
    fs::rename(backup, &stage).unwrap();
    fs::write(stage.join(CHECKPOINT_FILE), b"{").unwrap();
    let manual = dir.copies().join(format!(
        ".pre-stats-v4-{}-{}.staging",
        "0".repeat(64),
        "1".repeat(64)
    ));
    fs::create_dir(&manual).unwrap();
    drop(dir.open());
    assert!(!stage.exists());
    assert!(manual.exists());
    assert_eq!(owned_copies(&dir.copies()).unwrap().len(), 1);
    assert_eq!(
        fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap(),
        dir.bytes()
    );
}
