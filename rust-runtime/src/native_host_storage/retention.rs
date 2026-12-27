// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Cache immutable rollback manifests. A damaged manifest pins only the files
//! present when the damage was found, including across process restarts.
use super::*;
use std::time::SystemTime;

#[derive(Default, Debug)]
pub(super) struct Retention {
    backups: BTreeMap<String, Backup>,
    pub(super) degraded: bool,
}

#[derive(Debug)]
struct Backup {
    stamp: (u64, SystemTime),
    names: HashSet<String>,
    pin: Option<String>,
}

fn piece(name: &str) -> bool {
    name.len() == 69
        && name.ends_with(".part")
        && name.as_bytes()[..64].iter().all(u8::is_ascii_hexdigit)
}

fn pinned(root: &Path, key: &str) -> io::Result<HashSet<String>> {
    let path = root.join(format!("host-records-{key}.pins"));
    let read = || -> io::Result<HashSet<String>> {
        regular_sidecar(&path)?;
        let bytes = NativeHostStorage::read_backup(&path)?;
        let (digest, names): (String, Vec<String>) = serde_json::from_slice(&bytes)?;
        if names.iter().any(|s| !piece(s))
            || digest != format!("{:x}", Sha256::digest(serde_json::to_vec(&names)?))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(names.into_iter().collect())
    };
    if let Ok(names) = read() {
        return Ok(names);
    }
    let mut names = Vec::new();
    match fs::read_dir(root.join("host-records")) {
        Ok(files) => {
            for entry in files {
                let name = entry?.file_name().to_string_lossy().into_owned();
                if piece(&name) {
                    names.push(name)
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&names)?));
    publish_sidecar(root, &path, &serde_json::to_vec(&(digest, names))?)?;
    read()
}

impl Retention {
    fn refresh(&mut self, root: &Path) -> io::Result<()> {
        let mut active = HashSet::new();
        let mut old_pins = Vec::new();
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(key) = name
                .strip_prefix("host-records-")
                .and_then(|s| s.strip_suffix(".pins"))
                && key.len() == 64
                && key.bytes().all(|b| b.is_ascii_hexdigit())
                && entry.file_type()?.is_file()
            {
                old_pins.push((key.to_owned(), entry.path()));
                continue;
            }
            if !name.starts_with("host-state.v")
                || name.starts_with("host-state.v1.")
                || !name.ends_with(".backup.json")
            {
                continue;
            }
            active.insert(name.clone());
            let meta = fs::symlink_metadata(entry.path())?;
            let stamp = (meta.len(), meta.modified()?);
            if self
                .backups
                .get(&name)
                .is_some_and(|old| old.stamp == stamp)
            {
                continue;
            }
            let saved = meta
                .is_file()
                .then(|| NativeHostStorage::read_backup(&entry.path()).ok())
                .flatten()
                .and_then(|bytes| serde_json::from_slice::<Checkpoint>(&bytes).ok())
                .filter(|c| {
                    matches!(c.schema_version, 2..=5)
                        && c.records.len() == c.schema_version as usize + 4
                        && c.records
                            .values()
                            .all(|v| !v.is_empty() && v.iter().all(|s| piece(s)))
                });
            let (names, pin) = if let Some(saved) = saved {
                (saved.records.into_values().flatten().collect(), None)
            } else {
                let key = format!(
                    "{:x}",
                    Sha256::digest(format!("{name}:{stamp:?}").as_bytes())
                );
                (pinned(root, &key)?, Some(key))
            };
            self.backups.insert(name, Backup { names, stamp, pin });
        }
        self.backups.retain(|k, _| active.contains(k));
        // Every new pin has been published and read back. An interrupted
        // scan leaves the old pins in place. A missing pin is reconstructed
        // before collection can resume on the next open.
        for (key, path) in old_pins {
            if !self.backups.values().any(|b| b.pin.as_ref() == Some(&key)) {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }
    pub(super) fn scan(&mut self, root: &Path) -> bool {
        let safe = self.refresh(root).is_ok();
        let degraded = !safe || self.backups.values().any(|b| b.pin.is_some());
        if degraded && !self.degraded {
            eprintln!(
                "[native-storage] rollback manifest unreadable; protecting existing pieces, deferring GC if protection cannot be recorded"
            );
        }
        self.degraded = degraded;
        safe
    }
    pub(super) fn collect(&mut self, root: &Path, checkpoint: &Checkpoint) {
        if !self.scan(root) {
            return;
        }
        let retained: HashSet<&str> = checkpoint
            .records
            .values()
            .flatten()
            .map(String::as_str)
            .collect();
        let Ok(entries) = fs::read_dir(root.join("host-records")) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if piece(&name)
                && !retained.contains(name.as_str())
                && !self.backups.values().any(|b| b.names.contains(&name))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

// A stale or busy staging name must not block a different publication.
// Create exclusively so no pre-existing staging entry is ever truncated.
pub(super) fn publish_backup(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_pending(path, bytes, false)
}

pub(super) fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_pending(path, bytes, true)
}

fn write_pending(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
    regular_sidecar(path)?;
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut pending = path.with_extension("pending");
    if !matches!(fs::symlink_metadata(&pending), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        let nonce = crate::app_state::user_sync::id().ok_or(io::ErrorKind::Other)?;
        pending = parent.join(format!(".rollback-{nonce}.pending"));
    }
    let mut file = private_options()
        .write(true)
        .create_new(true)
        .open(&pending)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if read_limited(&pending, bytes.len() as u64)? != bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if !replace
            && !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(&pending, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&pending);
    } else if sync_directory(parent).is_err() {
        return Err(io::Error::other("Cannot sync rollback directory"));
    }
    result
}

// A qualified manifest may have a numeric suffix after a name collision.
// Never use unchecked index strings to select paths for deletion.
fn backup_digest(id: &str) -> Option<&str> {
    let digest = if let Some((digest, slot)) = id.split_once('-') {
        let n = slot.parse::<u32>().ok()?;
        if n == 0 || n.to_string() != slot {
            return None;
        }
        digest
    } else {
        id
    };
    (digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())).then_some(digest)
}

fn read_index(path: &Path) -> io::Result<Vec<String>> {
    regular_sidecar(path)?;
    let bytes = match read_limited(path, 512) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let ids: Vec<String> =
        serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData)?;
    if ids.len() > 2
        || ids.iter().any(|id| backup_digest(id).is_none())
        || (ids.len() == 2 && ids[0] == ids[1])
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(ids)
}

impl NativeHostStorage {
    // Called only after the required manifest has been durably published
    // and checked. Losing tracking must cost space, never a failed upgrade.
    pub(super) fn remember_backup(&self, version: u32, newest: String) {
        let root = &self.directory;
        let path = root.join(format!("host-state.v{version}.automatic.json"));
        let note = || {
            if !self.integrity.unreadable_index.replace(true) {
                eprintln!("[native-storage] rollback index unavailable; keeping untracked backups");
            }
        };
        let mut recent = match read_index(&path) {
            Ok(ids) => ids,
            Err(e) => {
                note();
                if e.kind() != io::ErrorKind::InvalidData {
                    return;
                }
                Vec::new()
            }
        };
        recent.retain(|id| id != &newest);
        recent.push(newest);
        let evict = (recent.len() > 2).then(|| recent.remove(0));
        if serde_json::to_vec(&recent)
            .map_err(io::Error::from)
            .and_then(|data| publish(&path, &data))
            .is_err()
        {
            note();
            return;
        }
        if let Some(id) = evict {
            let old = root.join(format!("host-state.v{version}.{id}.backup.json"));
            if fs::symlink_metadata(&old).is_ok_and(|m| m.is_file())
                && NativeHostStorage::read_backup(&old).is_ok_and(|bytes| {
                    backup_digest(&id) == Some(format!("{:x}", Sha256::digest(bytes)).as_str())
                })
                && fs::remove_file(old).is_err()
            {
                note();
            }
        }
    }
}
