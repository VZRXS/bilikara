// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A permanent copy has no sequence, timer or journal. Never hand one to
//! the statistics recovery or retirement code, even if its source was v5.
use super::*;
#[cfg(feature = "native-host")]
mod diagnostics;
#[cfg(test)]
mod tests;

const LOCAL_MARKER: &str = "local-upgrade-1";

struct LocalCopy {
    name: String,
    digest: String,
    stamp: String,
}

impl LocalCopy {
    fn read(parent: &Path, name: &str) -> Option<Self> {
        let hex = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
        let fields: Vec<_> = name.split('-').collect();
        let [
            "pre",
            "local",
            "v3" | "v4" | "v5",
            manifest,
            digest,
            ref rest @ ..,
        ] = fields[..]
        else {
            return None;
        };
        if !hex(manifest, 64)
            || !hex(digest, 64)
            || !(rest.is_empty() || (rest.len() == 1 && hex(rest[0], 32)))
        {
            return None;
        }
        let marker = read_marker(&parent.join(format!(".{name}.owner"))).ok()?;
        let stamp = marker.strip_prefix(&format!("{LOCAL_MARKER} {name} "))?;
        if stamp != "staging" && !hex(stamp, 64) {
            return None;
        }
        Some(Self {
            name: name.into(),
            digest: digest.into(),
            stamp: stamp.into(),
        })
    }

    fn reconcile_staging(
        &self,
        parent: &Path,
        recover: impl FnOnce() -> bool,
    ) -> Result<(), NativeStorageError> {
        let path = parent.join(&self.name);
        if self.stamp != "staging" {
            let stage = parent.join(format!(".{}.staging", self.name));
            // Keep the final marker even if the published directory was lost.
            if matches!(fs::symlink_metadata(&stage), Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                return Ok(());
            }
            // The new checkpoint may have survived without the backup rename.
            // Never discard a possible last copy, even if it cannot be read.
            if recover() {
                if !self.intact_at(&stage) {
                    return Err(invalid_copy());
                }
                crate::file_publication::publish_directory_no_replace(&stage, &path)
                    .map_err(|e| NativeStorageError::io("Finish permanent backup", e))?;
                return sync_directory(parent);
            }
        }
        clean_interrupted(&path).map_err(|e| NativeStorageError::io("Clean interrupted backup", e))
    }

    fn finalized(&self, path: &Path) -> bool {
        self.stamp != "staging"
            && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
            && matches!(fs::symlink_metadata(path.join("host-state.lock")), Err(e) if e.kind() == io::ErrorKind::NotFound)
    }

    fn intact(&self, parent: &Path) -> bool {
        self.intact_at(&parent.join(&self.name))
    }

    fn intact_at(&self, path: &Path) -> bool {
        if !self.finalized(path) {
            return false;
        }
        let Ok(Some((saved, bytes))) = NativeHostStorage::read_checkpoint(path) else {
            return false;
        };
        // Copying a library to another device may change file timestamps.
        // Verify the original manifest hash and the complete content digest.
        self.name.starts_with(&format!(
            "pre-local-v{}-{:x}-",
            saved.schema_version,
            Sha256::digest(bytes)
        )) && crate::app_state::validate_upgrade(&saved.state).is_ok()
            && rollback_digest(path).as_deref() == Some(self.digest.as_str())
    }

    fn verify(&self, parent: &Path, source: &CopySource<'_>) -> Result<(), NativeStorageError> {
        let path = parent.join(&self.name);
        if !self.finalized(&path)
            || !tree::rollback_stamp(&path).is_ok_and(|stamp| stamp == self.stamp)
        {
            return Err(invalid_copy());
        }
        source.verify(&path, &self.digest)
    }
}

/// A different owner or an unknown name never grants authority over a path.
fn local_copies(parent: &Path) -> io::Result<Vec<LocalCopy>> {
    match fs::symlink_metadata(parent) {
        Ok(meta) if meta.is_dir() => (),
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    }
    let mut copies = Vec::new();
    for e in fs::read_dir(parent)? {
        let entry = e?.file_name();
        if let Some(name) = entry
            .to_str()
            .and_then(|s| s.strip_prefix('.'))
            .and_then(|s| s.strip_suffix(".owner"))
            && let Some(copy) = LocalCopy::read(parent, name)
        {
            copies.push(copy);
        }
    }
    Ok(copies)
}

impl NativeHostStorage {
    pub(in crate::native_host_storage) fn clear_local_staging(&self) {
        let parent = self.copies();
        let cleaned = local_copies(&parent).is_ok_and(|copies| {
            // Ordinary opens must not read entire rollback copies. Only check
            // the inventory if we find a stage with a final ownership stamp.
            let recover = std::cell::LazyCell::new(|| {
                self.stored_version.is_some_and(has_local_records)
                    && !copies.iter().any(|copy| copy.intact(&parent))
            });
            // A busy staging tree must not prevent cleanup of another.
            let mut complete = true;
            for copy in &copies {
                complete &= copy.reconcile_staging(&parent, || *recover).is_ok();
            }
            complete
        });
        if !cleaned && !self.integrity.cleanup_deferred.replace(true) {
            eprintln!("[native-storage] interrupted permanent backup cleanup deferred");
        }
    }

    fn backup_before_local(&self, source: &CopySource<'_>) -> Result<(), NativeStorageError> {
        let version = source.checkpoint.schema_version;
        if !matches!(version, CHECKPOINT_VERSION..=STATS_VERSION) {
            return Err(invalid_copy());
        }
        let parent = self.copies();
        let stem = format!("pre-local-v{version}-{:x}-", Sha256::digest(source.bytes));
        for copy in local_copies(&parent)
            .map_err(|e| NativeStorageError::io("List permanent backups", e))?
        {
            copy.reconcile_staging(&parent, || false)?;
            if copy.name.starts_with(&stem) && copy.verify(&parent, source).is_ok() {
                source.check_space(0)?;
                return sync_directory(&parent);
            }
        }

        let mark = |name: &str, stamp: &str| {
            let marker = parent.join(format!(".{name}.owner"));
            let text = format!("{LOCAL_MARKER} {name} {stamp}");
            if stamp == "staging" {
                retention::publish_backup(&marker, text.as_bytes())
            } else if read_marker(&marker)
                .is_ok_and(|s| s == format!("{LOCAL_MARKER} {name} staging"))
            {
                retention::publish(&marker, text.as_bytes())
            } else {
                return Err(invalid_copy());
            }
            .map_err(|e| NativeStorageError::io("Mark permanent backup", e))
        };
        let backup = self.stage_copy(source, &stem, mark)?;
        #[cfg(test)]
        {
            self.crash_point("local_copy_published")?;
            if self.fault == Some(Fault::CorruptBackup) {
                fs::write(parent.join(&backup.name).join(CHECKPOINT_FILE), b"damaged").unwrap();
            }
        }
        LocalCopy::read(&parent, &backup.name)
            .ok_or_else(invalid_copy)?
            .verify(&parent, source)
    }
}

fn mismatch() -> NativeStorageError {
    let mut error = NativeStorageError::new(
        "native_storage_invalid",
        "Cannot verify local-video checkpoint; remaining files preserved",
    );
    error.details["recovery"] = json!(RECOVERY);
    error
}

impl NativeHostStorage {
    /// Call under the AppState mutation lock, after the queue save and
    /// before registering a source. Only a never-saved library uses initial.
    /// Returns its verified version (6, 7 or 8), also on repeated calls.
    #[cfg_attr(not(test), allow(dead_code))] // The source registration comes later.
    pub(crate) fn enable_local_videos(
        &mut self,
        initial: &AppStateSeed,
    ) -> Result<u32, LocalVideoEnableError> {
        self.try_enable_local_videos(initial)
            .map_err(|source| match self.write_blocked {
                None => LocalVideoEnableError::UnchangedRetryable(source),
                Some(WriteBlock::DamagedSource) => LocalVideoEnableError::UnchangedBlocked(source),
                Some(WriteBlock::CommittedUnverified(version)) => {
                    LocalVideoEnableError::CommittedUnverified { version, source }
                }
            })
    }

    fn try_enable_local_videos(
        &mut self,
        initial: &AppStateSeed,
    ) -> Result<u32, NativeStorageError> {
        self.ensure_writable()?;
        match fs::symlink_metadata(self.directory.join(at_start::JOURNAL)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(NativeStorageError::io("Inspect statistics upgrade", e)),
            Ok(_) => {
                return Err(NativeStorageError::new(
                    "native_storage_invalid",
                    "Finish statistics recovery before enabling local videos",
                ));
            }
        }
        let saved = self.local_source()?;
        let (old, bytes) = match saved {
            Some((old, _)) if old.schema_version < CHECKPOINT_VERSION => {
                self.save(old.state)?;
                self.local_source()?.ok_or_else(mismatch)?
            }
            Some(saved) => saved,
            None => {
                crate::app_state::validate_upgrade(initial).map_err(|_| mismatch())?;
                self.save(initial.clone())?;
                self.local_source()?.ok_or_else(mismatch)?
            }
        };
        if has_local_records(old.schema_version) {
            return Ok(old.schema_version);
        }
        match self.switch_to_local(&old, &bytes) {
            Ok(version) => {
                self.last_state = Some(old.state);
                self.write_blocked = None;
                Ok(version)
            }
            Err(error) => {
                // A full disk or interrupted copy is retryable. If the
                // source itself changed during the attempt, do not let
                // another save or integrity repair overwrite the evidence.
                if self.write_blocked.is_none() {
                    match self.local_source() {
                        Ok(Some((live, raw))) if raw == bytes && live.state == old.state => (),
                        Ok(_) => {
                            self.write_blocked = Some(WriteBlock::DamagedSource);
                            return Err(mismatch());
                        }
                        Err(recheck) if self.write_blocked.is_some() => return Err(recheck),
                        // A sharing conflict or a temporary denial is not
                        // evidence that the original was changed.
                        Err(_) => (),
                    }
                }
                Err(error)
            }
        }
    }

    fn switch_to_local(
        &mut self,
        old: &Checkpoint,
        bytes: &[u8],
    ) -> Result<u32, NativeStorageError> {
        #[cfg(test)]
        self.crash_point("local_source_checked")?;
        let available = fs2::available_space(&self.directory)
            .map_err(|e| NativeStorageError::space_query("Check permanent backup space", e))?;
        self.backup_before_local(&CopySource {
            checkpoint: old,
            bytes,
            available,
        })?;
        #[cfg(test)]
        self.crash_point("local_copy_checked")?;

        // Keep every existing reference, including non-canonical encodings
        // and the exact page boundaries of the two statistics records.
        let mut next: Checkpoint = serde_json::from_slice(bytes).map_err(|_| mismatch())?;
        next.schema_version += LOCAL_OFFSET;
        let directory = self.record_directory()?;
        self.begin_pieces();
        self.split_queue(&directory, &mut next)?;
        sync_directory(&directory)?;
        #[cfg(test)]
        self.crash_point("local_records_synced")?;
        let generation = self
            .stats_format
            .then(|| self.prepare_generation(&next))
            .transpose()?;
        let manifest = self.directory.join(CHECKPOINT_FILE);
        self.publish_checkpoint(&next, |pending| {
            #[cfg(test)]
            if let Some(Fault::DamagedSource { manifest: header }) = self.fault {
                if header {
                    fs::write(&manifest, b"torn").unwrap();
                } else {
                    fs::write(directory.join(&old.records["session_played"][0]), b"torn").unwrap();
                }
            }
            self.check_local_output(pending, &next, &old.state)?;
            if Self::read_backup(&manifest)
                .map_err(|e| NativeStorageError::io("Recheck original checkpoint", e))?
                != bytes
            {
                return Err(mismatch());
            }
            #[cfg(test)]
            self.crash_point("local_pending_checked")?;
            Ok(())
        })?;

        // No rollback after the atomic switch. A failed sync or read-back
        // leaves this writer fenced. Reopen from whichever manifest survived.
        self.write_blocked = Some(WriteBlock::CommittedUnverified(next.schema_version));
        self.stored_version = Some(next.schema_version);
        self.sync_checkpoint()?;
        #[cfg(test)]
        {
            self.crash_point("local_read_back")?;
            if self.fault == Some(Fault::Unreadable) {
                fs::write(directory.join(&next.records["playlist"][0]), b"torn").unwrap();
            }
        }
        self.check_local_output(&manifest, &next, &old.state)?;
        #[cfg(test)]
        self.crash_point("local_accepted")?;
        if let Some(generation) = generation {
            self.install_generation(generation);
        }
        Ok(next.schema_version)
    }

    fn local_source(&mut self) -> Result<Option<(Checkpoint, Vec<u8>)>, NativeStorageError> {
        let result = Self::read_checkpoint(&self.directory).and_then(|saved| {
            if saved.as_ref().map(|(c, _)| c.schema_version) != self.stored_version {
                return Err(mismatch());
            }
            if let Some((checkpoint, _)) = &saved {
                let state = &checkpoint.state;
                if self.last_state.as_ref().is_some_and(|last| last != state)
                    || crate::app_state::validate_upgrade(state).is_err()
                {
                    return Err(mismatch());
                }
            }
            Ok(saved)
        });
        if let Err(error) = &result
            && (at_start::damaged(error) || error.kind == "native_storage_version")
        {
            self.write_blocked = Some(WriteBlock::DamagedSource);
        }
        result
    }

    fn check_local_output(
        &self,
        path: &Path,
        expected: &Checkpoint,
        original: &AppStateSeed,
    ) -> Result<(), NativeStorageError> {
        let (read, _) = Self::read_manifest(&self.directory, path, &mut Default::default())?
            .ok_or_else(mismatch)?;
        #[cfg(test)]
        let read = {
            let mut read = read;
            if self.fault == Some(Fault::Different) && path.ends_with(CHECKPOINT_FILE) {
                read.state.updated_at += 1.0;
            }
            read
        };
        if read.schema_version != expected.schema_version
            || read.records != expected.records
            || read.state != *original
        {
            return Err(mismatch());
        }
        Ok(())
    }
}
