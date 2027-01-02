// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Turns an older library into v5 or v8 while it is being opened, under its lock and
//! before anybody uses it. Whatever goes wrong, the older checkpoint is in
//! place again before the Host continues.
use super::*;

/// Names the copy that belongs to an upgrade in progress. The file is gone
/// before the first change of the upgraded library.
pub(super) use super::super::upgrade_files::JOURNAL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    StorageFull,
    PermissionDenied,
    Busy,
    Other,
}

impl Reason {
    fn of(error: &NativeStorageError) -> Self {
        // Another program holds the file, on Windows.
        if cfg!(windows) && matches!(error.details["os_error"].as_i64(), Some(32 | 33)) {
            return Self::Busy;
        }
        match error.details["io_kind"].as_str() {
            Some("StorageFull" | "QuotaExceeded") => Self::StorageFull,
            Some("PermissionDenied" | "ReadOnlyFilesystem") => Self::PermissionDenied,
            Some("ResourceBusy") => Self::Busy,
            _ => Self::Other,
        }
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::StorageFull => "storage_full",
            Self::PermissionDenied => "permission_denied",
            Self::Busy => "busy",
            Self::Other => "other",
        }
    }
}

type Loaded = Result<Option<AppStateSeed>, NativeStorageError>;

/// The older checkpoint as the verified copy holds it.
struct Older {
    checkpoint: Checkpoint,
    bytes: Vec<u8>,
    copy: PathBuf,
}

fn mismatch() -> NativeStorageError {
    NativeStorageError::new(
        "native_storage_invalid",
        "The upgraded checkpoint does not hold the same records",
    )
}

/// An incomplete or altered file, and not one that cannot be read right now.
pub(super) fn damaged(error: &NativeStorageError) -> bool {
    error.kind == "native_storage_invalid" || error.details["io_kind"] == "NotFound"
}

impl NativeHostStorage {
    pub(crate) fn upgrade_failure(&self) -> Option<Reason> {
        self.upgrade_failure
    }

    /// Finishes or undoes what an earlier start left, then upgrades if asked.
    /// At most one attempt fails in one start.
    pub(in crate::native_host_storage) fn upgrade_at_start(
        &mut self,
        loaded: Loaded,
        mode: Mode,
        layouts: &mut stats_parts::Layouts,
    ) -> Loaded {
        let journal = self.directory.join(JOURNAL);
        let foreign = self.foreign_journal(&journal);
        let loaded = if !foreign && fs::symlink_metadata(&journal).is_ok() {
            let settled = self.finish_interrupted(loaded, layouts);
            // What a refused start leaves may still help somebody.
            if settled.is_ok() {
                self.clear_pending();
            }
            settled
        } else {
            loaded
        }?;
        let asked = |old: &AppStateSeed| match mode {
            Mode::Upgrade(None) => true,
            Mode::Upgrade(Some(uid)) => {
                old.user_sync.accounts.get(uid).is_some_and(|a| !a.disabled)
            }
            _ => false,
        };
        match loaded {
            Some(old)
                if asked(&old) && old.stats_v2.is_none() && self.upgrade_failure.is_none() =>
            {
                // The journal and its scratch file have fixed names.
                if foreign || self.held_pending.contains(&MANIFEST_PENDING) {
                    self.upgrade_failure = Some(Reason::Other);
                    return Ok(Some(old));
                }
                self.upgrade(old, layouts).map(Some)
            }
            loaded => Ok(loaded),
        }
    }

    /// A registered original under the journal's name is no journal. Its
    /// content comes first: a file system can give a new journal the number
    /// of a deleted video, and recovery from an interrupted upgrade must
    /// still work. If the private table cannot tell either, a real one is at
    /// most a marker long.
    fn foreign_journal(&self, journal: &Path) -> bool {
        if read_marker(journal).is_ok_and(|name| name.starts_with("pre-stats-")) {
            return false;
        }
        let foreign = originals::original_at(&self.directory, journal).unwrap_or_else(|| {
            !fs::symlink_metadata(journal).is_ok_and(|m| m.len() <= MARKER_LIMIT)
        });
        if foreign {
            self.integrity.cleanup_deferred.set(true);
        }
        foreign
    }

    fn upgrade(
        &mut self,
        old: AppStateSeed,
        layouts: &mut stats_parts::Layouts,
    ) -> Result<AppStateSeed, NativeStorageError> {
        let (older, copy) = match self.prepare() {
            Ok(prepared) => prepared,
            Err(error) => {
                self.abandon(&error, None);
                return Ok(old);
            }
        };
        let next = crate::app_state::upgraded(&older.checkpoint.state);
        let target = self.version_for(STATS_VERSION);
        self.stats_format = true;
        // Collects no records. The older checkpoint may still need them.
        if let Err(error) = self.write(next.clone()) {
            self.abandon(&error, Some(&copy));
            return Ok(old);
        }
        let error = match self.read_back(&next, target).and_then(|read| {
            self.forget_journal()?;
            Ok(read)
        }) {
            Ok(read) => {
                *layouts = read;
                self.parts = Default::default();
                return Ok(next);
            }
            Err(error) => error,
        };
        // The host does not start unless the older checkpoint is back.
        self.put_back(&older)?;
        self.note_failure(&error);
        *layouts = Default::default();
        Ok(older.checkpoint.state)
    }

    fn prepare(&self) -> Result<(Older, Backup), NativeStorageError> {
        let (checkpoint, bytes) = Self::read_checkpoint(&self.directory)?.ok_or_else(mismatch)?;
        if self.stored_version != Some(checkpoint.schema_version) {
            return Err(mismatch());
        }
        let copy = self.backup_before_upgrade(&checkpoint, &bytes)?;
        let journal = (|| {
            #[cfg(test)]
            self.crash_point("copied")?;
            publish_sidecar(
                &self.directory,
                &self.directory.join(JOURNAL),
                copy.name.as_bytes(),
            )
            .map_err(|e| NativeStorageError::io("Record the upgrade", e))?;
            #[cfg(test)]
            self.crash_point("journal")?;
            sync_directory(&self.directory)
        })();
        if let Err(error) = journal {
            self.abandon_copy(&copy);
            return Err(error);
        }
        let older = Older {
            checkpoint,
            bytes,
            copy: self.copies().join(&copy.name),
        };
        Ok((older, copy))
    }

    fn read_back(
        &self,
        next: &AppStateSeed,
        target: u32,
    ) -> Result<stats_parts::Layouts, NativeStorageError> {
        #[cfg(test)]
        {
            self.crash_point("read_back")?;
            if self.fault == Some(Fault::Unreadable) {
                self.damage_for_test();
            }
        }
        #[cfg(test)]
        let next = &{
            let mut next = next.clone();
            if self.fault == Some(Fault::Different) {
                next.updated_at += 1.0;
            }
            next
        };
        let mut layouts = stats_parts::Layouts::default();
        match Self::read_with_layouts(&self.directory, &mut layouts)? {
            Some((c, _)) if c.schema_version == target && c.state == *next => Ok(layouts),
            _ => Err(mismatch()),
        }
    }

    fn forget_journal(&self) -> Result<(), NativeStorageError> {
        #[cfg(test)]
        self.crash_point("accepted")?;
        match fs::remove_file(self.directory.join(JOURNAL)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(NativeStorageError::io("Finish the upgrade", e));
            }
            _ => (),
        }
        // Whatever is saved from now on reaches the disk after this removal.
        if sync_directory(&self.directory).is_err() {
            eprintln!("[native-storage] upgrade finished; directory sync failed");
        }
        Ok(())
    }

    /// The checkpoint was not replaced. A copy made for this attempt has no
    /// use; an attempt at every start must not fill the disk with them.
    fn abandon(&mut self, error: &NativeStorageError, copy: Option<&Backup>) {
        self.older_format();
        self.clear_staging();
        self.clear_pending();
        if let Some(copy) = copy {
            self.abandon_copy(copy);
        }
        self.note_failure(error);
    }

    fn abandon_copy(&self, backup: &Backup) {
        // One that stays is harmless beside an older checkpoint.
        let _ = self.forget_journal();
        if backup.created
            && let Some(copy) = self.named_copy(&backup.name)
        {
            self.remove_copy(&copy);
        }
    }

    fn older_format(&mut self) {
        self.stats_format = false;
        self.last_state = None;
        self.parts = Default::default();
        self.integrity = Default::default();
    }

    fn note_failure(&mut self, error: &NativeStorageError) {
        let reason = Reason::of(error);
        eprintln!(
            "[native-storage] upgrade not completed ({}); older format kept",
            reason.code()
        );
        self.upgrade_failure = Some(reason);
    }

    fn named_copy(&self, name: &str) -> Option<OwnedCopy> {
        self.published_copies()
            .ok()?
            .into_iter()
            .find(|copy| copy.path.file_name().is_some_and(|n| n == name))
    }

    /// The copy that an upgrade in progress would go back to. The clock of a
    /// copy starts with the first complete start after it was made. One whose
    /// clock runs belongs to an upgrade that ended, and the library has been
    /// used since: a journal beside it came back from somewhere else.
    fn unfinished_copy(&self) -> Option<Older> {
        let name = read_marker(&self.directory.join(JOURNAL)).unwrap_or_default();
        let mut copies = self.published_copies().ok()?;
        copies.retain(|copy| copy.since == 0);
        // A damaged journal names none. The last one is the copy it was for.
        let copy = if name.starts_with("pre-stats-") {
            copies
                .into_iter()
                .find(|copy| copy.path.file_name().is_some_and(|n| n == name.as_str()))
        } else {
            copies.pop()
        }
        .filter(verified_copy)?;
        let (checkpoint, bytes) = Self::read_checkpoint(&copy.path).ok()??;
        Some(Older {
            checkpoint,
            bytes,
            copy: copy.path,
        })
    }

    /// The power went, or an attempt could not even be undone.
    fn finish_interrupted(&mut self, loaded: Loaded, layouts: &mut stats_parts::Layouts) -> Loaded {
        let error = match loaded {
            // Complete, in either format. Somebody may have used it since, so
            // no copy replaces it.
            Ok(Some(complete)) => {
                let _ = self.forget_journal();
                return Ok(Some(complete));
            }
            // Never an empty library: there was one when the journal was made.
            Ok(None) => {
                let mut error = NativeStorageError::new(
                    "native_storage_invalid",
                    "The checkpoint of an unfinished upgrade is missing; remaining files preserved",
                );
                error.details["recovery"] = json!(RECOVERY);
                error
            }
            Err(error) if !damaged(&error) => return Err(error),
            Err(error) => error,
        };
        let Some(older) = self.unfinished_copy() else {
            return Err(error);
        };
        if self.older_program_saved(&older) {
            return Err(error);
        }
        self.put_back(&older)?;
        self.note_failure(&error);
        *layouts = Default::default();
        Ok(Some(older.checkpoint.state))
    }

    /// An older program knows neither the journal nor the copy. What it saved
    /// is newer than the copy, even if it is damaged now.
    fn older_program_saved(&self, older: &Older) -> bool {
        // Only the exact source or the target of this upgrade may be
        // restored. In particular, v6/v7 are newer than v5 numerically but
        // still pre-statistics. A journal for v5 cannot undo a local library.
        let target = if has_local_records(older.checkpoint.schema_version) {
            STATS_VERSION + LOCAL_OFFSET
        } else {
            STATS_VERSION
        };
        // A malformed song or record map must not hide a readable version.
        #[derive(Deserialize)]
        struct Header {
            schema_version: u32,
        }
        Self::read_backup(&self.directory.join(CHECKPOINT_FILE)).is_ok_and(|bytes| {
            bytes != older.bytes
                && serde_json::from_slice::<Header>(&bytes)
                    .is_ok_and(|c| c.schema_version != target)
        })
    }

    /// Puts the older checkpoint back: first its records, then the one file
    /// that names them. Until that file is replaced the journal and the copy
    /// stay, so the next start can do all of it again.
    fn put_back(&mut self, older: &Older) -> Result<(), NativeStorageError> {
        self.older_format();
        self.stored_version = Some(older.checkpoint.schema_version);
        let result = (|| {
            let from = older.copy.join("host-records");
            let records = self.record_directory()?;
            for name in older.checkpoint.records.values().flatten() {
                let piece = Self::read_piece(&from, name)?;
                // Compares it, and writes it only where it is lost or damaged.
                self.write_pieces(&records, &piece)?;
                Self::read_piece(&records, name)?;
            }
            sync_directory(&records)?;
            self.publish_manifest(&older.bytes)?;
            #[cfg(test)]
            if self.fault == Some(Fault::LostAgain) {
                let name = older.checkpoint.records.values().flatten().next().unwrap();
                fs::write(records.join(name), b"torn").unwrap();
            }
            match Self::read_checkpoint(&self.directory)? {
                Some((c, read)) if read == older.bytes && c.state == older.checkpoint.state => {
                    Ok(())
                }
                _ => Err(mismatch()),
            }
        })();
        result.map_err(|mut error| {
            error.details["recovery"] = json!(RECOVERY);
            error
        })?;
        // Beside an older checkpoint the journal says nothing any more.
        let _ = self.forget_journal();
        Ok(())
    }

    fn publish_manifest(&self, bytes: &[u8]) -> Result<(), NativeStorageError> {
        let pending = self.pending_file(&self.directory, MANIFEST_PENDING)?;
        check_regular_or_missing(&pending)?;
        let write = || -> io::Result<()> {
            let mut file = private_options()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&pending)?;
            file.write_all(bytes)?;
            file.sync_all()
        };
        write().map_err(|e| NativeStorageError::io("Write the older checkpoint", e))?;
        #[cfg(test)]
        self.crash_point("older_written")?;
        integrity::replace(&pending, &self.directory.join(CHECKPOINT_FILE))
            .map_err(|e| NativeStorageError::io("Put the older checkpoint back", e))?;
        #[cfg(test)]
        self.crash_point("older_replaced")?;
        sync_directory(&self.directory)
    }

    #[cfg(test)]
    fn damage_for_test(&self) {
        let records = self.directory.join("host-records");
        let bytes = fs::read(self.directory.join(CHECKPOINT_FILE)).unwrap();
        let c: Checkpoint = serde_json::from_slice(&bytes).unwrap();
        fs::write(records.join(&c.records["stats_v2"][0]), b"torn").unwrap();
        // The older account record, which v5 stores in another shape.
        let copy = self.published_copies().unwrap().pop().unwrap();
        let bytes = fs::read(copy.path.join(CHECKPOINT_FILE)).unwrap();
        let old: Checkpoint = serde_json::from_slice(&bytes).unwrap();
        if let Some(names) = old.records.get("user_sync") {
            fs::remove_file(records.join(&names[0])).unwrap();
        }
    }
}
