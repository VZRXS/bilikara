// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Only v5 and v8. Stamps and the sweep cursor are process-local. The durable
//! authority is still the content-addressed manifest, fully read on open.
use super::*;
use std::{
    cell::{Cell, RefCell},
    time::SystemTime,
};
mod pending;
const SWEEP: u8 = 16;
const EVIDENCE: usize = 8;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug)]
struct Stamp {
    len: u64,
    modified: SystemTime,
    slot: u8,
}
fn stamp(path: &Path, slot: u8) -> io::Result<Stamp> {
    let m = fs::symlink_metadata(path)?;
    from_metadata(&m, slot)
}
fn from_metadata(m: &fs::Metadata, slot: u8) -> io::Result<Stamp> {
    if !m.is_file() || m.file_type().is_symlink() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Stamp {
        len: m.len(),
        modified: m.modified()?,
        slot,
    })
}

#[derive(Default, Debug)]
pub(super) struct Integrity {
    verified: RefCell<BTreeMap<String, Stamp>>,
    #[cfg(any(test, feature = "native-host"))]
    pub(super) changed_copy: Cell<bool>,
    #[cfg(any(test, feature = "native-host"))]
    pub(super) unreadable_owner: Cell<bool>,
    #[cfg(any(test, feature = "native-host"))]
    pub(super) cleanup_deferred: Cell<bool>,
    pub(super) unreadable_index: Cell<bool>,
    stamp_rechecks: Cell<u64>,
    #[cfg(test)]
    full_comparisons: u64,
    published: BTreeMap<String, Stamp>,
    round: u8,
    slot: u8,
    retry: bool,
    pub(super) repaired: Cell<u64>,
    evidence_failed: Cell<u64>,
}
#[derive(Debug)]
pub(super) struct Generation(BTreeMap<String, Stamp>, u8);

impl NativeHostStorage {
    #[cfg(feature = "native-host")]
    pub(crate) fn health(&self) -> Option<serde_json::Value> {
        let i = &self.integrity;
        (self.retention.degraded
            || i.changed_copy.get()
            || i.unreadable_owner.get()
            || i.cleanup_deferred.get()
            || i.unreadable_index.get()
            || i.stamp_rechecks.get() != 0
            || i.retry
            || i.repaired.get() > 0
            || i.evidence_failed.get() > 0
            || self.upgrade_failure.is_some())
        .then(|| {
            let mut report = serde_json::json!({
                "unreadable_rollback_manifest":self.retention.degraded,
                "protected_existing_records":self.retention.degraded,
                "repaired_pieces":i.repaired.get(),
                "repair_pending":i.retry,
                "pending_stamp_rechecks":i.stamp_rechecks.get(),
                "preserved_changed_rollback":i.changed_copy.get(),
                "unreadable_rollback_owner":i.unreadable_owner.get(),
                "unreadable_rollback_index":i.unreadable_index.get(),
                "evidence_copy_failures":i.evidence_failed.get(),
                "evidence_limit":EVIDENCE
            });
            if i.cleanup_deferred.get() {
                report["rollback_cleanup_deferred"] = true.into();
            }
            if let Some(reason) = self.upgrade_failure {
                report["upgrade_failure"] = reason.code().into();
            }
            report
        })
    }

    pub(super) fn known(&self, name: &str) -> bool {
        self.integrity.published.contains_key(name)
    }

    pub(super) fn prepare_generation(
        &self,
        c: &Checkpoint,
    ) -> Result<Generation, NativeStorageError> {
        let directory = self.record_directory()?;
        let mut map = BTreeMap::new();
        let mut slot = self.integrity.slot;
        let verified = self.integrity.verified.take();
        for name in c.records.values().flatten() {
            if map.contains_key(name) {
                continue;
            }
            let s = if let Some(s) = self.integrity.published.get(name) {
                *s
            } else {
                // New content has just been compared with the exact bytes or
                // fsynced and verified. Retain a stable slot across generations.
                let s = match verified.get(name) {
                    Some(s) => Stamp { slot, ..*s },
                    None => stamp(&directory.join(name), slot)
                        .map_err(|e| NativeStorageError::io("Inspect new record", e))?,
                };
                slot = (slot + 1) % SWEEP;
                s
            };
            map.insert(name.clone(), s);
        }
        Ok(Generation(map, slot))
    }

    pub(super) fn install_generation(&mut self, g: Generation) {
        self.integrity.published = g.0;
        self.integrity.slot = g.1;
    }

    pub(crate) fn verify_all(&mut self) -> Result<(), NativeStorageError> {
        self.check_integrity(true)
    }

    pub(super) fn check_integrity(&mut self, full: bool) -> Result<(), NativeStorageError> {
        self.ensure_writable()?;
        if !self.stats_format || self.integrity.published.is_empty() {
            return Ok(());
        }
        let dir = self.record_directory()?;
        let mut suspect = self.integrity.retry;
        for (name, old) in &self.integrity.published {
            let same = stamp(&dir.join(name), old.slot)
                .is_ok_and(|m| m.len == old.len && m.modified == old.modified);
            if !same
                || ((full || old.slot == self.integrity.round)
                    && Self::read_piece(&dir, name).is_err())
            {
                suspect = true;
                break;
            }
        }
        if suspect {
            #[cfg(test)]
            {
                self.integrity.full_comparisons += 1;
            }
            // Re-encode the last committed state, not the mutation currently
            // being attempted. Bypassing all cached names compares every
            // segment and repairs all damaged pieces, even outside this slot.
            self.integrity.retry = true;
            let missing = || {
                NativeStorageError::new(
                    "native_storage_invalid",
                    "No verified in-memory copy for this record; restore the pre-upgrade backup",
                )
            };
            let mut c = Checkpoint {
                schema_version: self.version_for(STATS_VERSION),
                state: self.last_state.clone().ok_or_else(missing)?,
                records: Default::default(),
            };
            let cached = std::mem::take(&mut self.parts);
            // Preserve page boundaries, never cached file names.
            self.parts.layouts.clone_from(&cached.layouts);
            let result = self.split_records(&mut c);
            self.parts = cached;
            result?;
            let regenerated: HashSet<_> = c.records.values().flatten().collect();
            for (name, old) in &mut self.integrity.published {
                if !regenerated.contains(name) {
                    return Err(missing());
                }
                Self::read_piece(&dir, name)?;
                *old = stamp(&dir.join(name), old.slot)
                    .map_err(|e| NativeStorageError::io("Inspect restored record", e))?;
            }
            self.integrity.retry = false;
            #[cfg(test)]
            self.crash_point("all_replaced")?;
        }
        self.integrity.round = (self.integrity.round + 1) % SWEEP;
        Ok(())
    }

    pub(super) fn preserve_damage(&self, dir: &Path, name: &str) {
        if let Err(e) = copy_damage(dir, name) {
            self.integrity
                .evidence_failed
                .set(self.integrity.evidence_failed.get().saturating_add(1));
            eprintln!(
                "[native-storage] damaged record evidence unavailable: {:?}",
                e.kind()
            );
        }
    }

    pub(super) fn begin_pieces(&self) {
        self.integrity.verified.borrow_mut().clear();
    }
}

fn copy_damage(dir: &Path, name: &str) -> io::Result<()> {
    let path = dir.join(name);
    regular_sidecar(&path)?;
    let mut old = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file = entry.file_name();
        if let Some((hash, time)) = file.to_string_lossy().split_once(".corrupt-")
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && entry.file_type()?.is_file()
            && let Ok(n) = time.parse::<u128>()
        {
            old.push((n, entry.path()));
        }
    }
    old.sort();
    for (_, path) in old.iter().take(old.len().saturating_sub(EVIDENCE - 1)) {
        fs::remove_file(path)?;
    }
    let ts = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut file = private_options()
        .create_new(true)
        .write(true)
        .open(dir.join(format!("{}.corrupt-{ts}", &name[..64])))?;
    let mut input = private_options().read(true).open(path)?;
    io::copy(&mut input, &mut file)?;
    Ok(())
}

pub(super) fn replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    for ms in [2, 5, 10] {
        match fs::rename(from, to) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(std::time::Duration::from_millis(ms))
            }
            r => return r,
        }
    }
    fs::rename(from, to)
}
