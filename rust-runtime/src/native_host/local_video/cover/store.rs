// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A recoverable, private cache. Only the coordinator writes files. A path
//! or a cache hit is never sufficient to authorize an HTTP response.
use super::{Inventory, MAX_JPEG, Picture, Stored, checksum};
use crate::native_host::local_video::{
    Library, Reason, desktop,
    protection::redirect,
    scan::{Batch, Change, Work},
    storage::{Entry, Index},
    valid_id,
};
use bilikara_rust::local_library::MAX_VIDEOS;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

pub(in crate::native_host::local_video) const DIRECTORY: &str = "local-video-covers";
const MARKER: &str = ".bilikara-local-covers-v1";

// The marker is bound to the directory object, not its replaceable path.
fn marker(dir: &File) -> Option<[u8; 32]> {
    let id = desktop::object(dir).ok()?;
    Some(checksum("directory", &serde_json::to_vec(&id).ok()?))
}

fn contents(file: &File, limit: usize) -> Option<Vec<u8>> {
    let meta = file.metadata().ok()?;
    if !meta.is_file() || redirect(&meta) || meta.len() > limit as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == meta.len()).then_some(bytes)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

// A stale temporary name alone is not proof of ownership. A completed
// temporary file can be retired only in the same directory, with the same
// nonce and exact contents. Leave old, truncated and copied files untouched.
fn pending_name(dir: &File, nonce: &str, bytes: &[u8]) -> Option<String> {
    let owner = format!("pending/{}/{nonce}", hex(&marker(dir)?));
    let digest = checksum(&owner, bytes);
    Some(format!(".bilikara-{nonce}-{}.pending", hex(&digest)))
}

fn pending_id(name: &str) -> Option<&str> {
    let stem = name.strip_prefix(".bilikara-")?.strip_suffix(".pending")?;
    let (id, digest) = stem.split_once('-')?;
    (valid_id(id) && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(id)
}

fn retire_pending(dir: &File, name: &str, scope: Option<&str>) -> Option<()> {
    let nonce = pending_id(name)?;
    let file = desktop::open_cover(dir, name, true).ok()?;
    let bytes = contents(&file, MAX_JPEG)?;
    (pending_name(dir, nonce, &bytes)? == name).then_some(())?;
    let image = if bytes == marker(dir)? {
        None
    } else {
        Some(Stored::for_id(
            nonce.to_owned(),
            &bytes,
            scope.map(str::to_owned),
        )?)
    };
    if !desktop::multiple_links(&file).ok()? {
        return desktop::retire_cover(dir, name, &file).ok();
    }
    // A crash between linkat and unlinkat can leave the final name and
    // the temporary name on a single inode. Never guess the other name.
    #[cfg(target_os = "linux")]
    {
        let target = image.map_or_else(|| MARKER.to_owned(), |key| key.name());
        desktop::recover_cover_link(dir, name, &file, &target).ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = image;
        None
    }
}

fn publish(
    dir: &File,
    name: &str,
    bytes: &[u8],
    before_commit: impl FnOnce() -> Result<(), Reason>,
) -> Result<File, Reason> {
    // Use the freshly generated image ID as its nonce. This also makes
    // the exact destination recoverable after an interrupted linkat.
    let nonce = Stored::parse(name).map_or_else(super::id, |key| Ok(key.id))?;
    let pending = pending_name(dir, &nonce, bytes).ok_or(Reason::WriteFailed)?;
    let mut file = desktop::create_cover(dir, &pending)?;
    let result = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(Reason::write)
        .and_then(|()| before_commit())
        .and_then(|()| desktop::publish_cover(dir, &pending, &file, name));
    if result.is_err() {
        let _ = desktop::retire_cover(dir, &pending, &file);
    }
    result.map(|()| file)
}

impl Stored {
    fn name(&self) -> String {
        format!("{}-{}.jpg", self.stem(), hex(&self.digest))
    }

    fn parse(name: &str) -> Option<Self> {
        let (stem, digest) = name.strip_suffix(".jpg")?.split_once('-')?;
        let (scope, id) = match stem.split_once('.') {
            Some((scope, id)) if valid_id(scope) => (Some(scope.to_owned()), id),
            Some(_) => return None,
            None => (None, stem),
        };
        if !valid_id(id) || digest.len() != 64 || !digest.is_ascii() {
            return None;
        }
        let mut value = Self {
            id: id.into(),
            digest: [0; 32],
            scope,
        };
        for (i, b) in value.digest.iter_mut().enumerate() {
            *b = u8::from_str_radix(&digest[2 * i..2 * i + 2], 16).ok()?;
        }
        (value.name() == name).then_some(value)
    }
}

// File IDs can be reused after removal. Without a birth time or the
// original directory and binding we can only reclaim intact JPEGs.
fn owner(dir: &File, name: &str, file: &File) -> Option<String> {
    let object = desktop::object(file).ok()?;
    let created = file.metadata().ok()?.created().ok()?;
    let proof = serde_json::to_vec(&(desktop::object(dir).ok()?, object, created)).ok()?;
    Some(hex(&checksum(name, &proof)[..16]))
}

fn retire_damaged(dir: &File, key: &Stored, proof: &str) -> Option<()> {
    let name = key.name();
    let file = desktop::open_cover(dir, &name, true).ok()?;
    if desktop::multiple_links(&file).ok()? || owner(dir, &name, &file)? != proof {
        return None;
    }
    // Do not retire an oversized file or mistake a transient sharing
    // violation for a corrupt image.
    let bytes = contents(&file, MAX_JPEG)?;
    (checksum(&key.stem(), &bytes) != key.digest).then_some(())?;
    desktop::retire_cover(dir, &name, &file).ok()
}

fn verified(dir: &File, key: &Stored, retire: bool) -> Option<Vec<u8>> {
    if !key.valid() {
        return None;
    }
    let name = key.name();
    let file = desktop::open_cover(dir, &name, retire).ok()?;
    if desktop::multiple_links(&file).ok()? {
        return None;
    }
    let bytes = contents(&file, MAX_JPEG)?;
    if checksum(&key.stem(), &bytes) != key.digest {
        return None;
    }
    if retire {
        desktop::retire_cover(dir, &name, &file).ok()?;
    }
    Some(bytes)
}
pub(in crate::native_host::local_video) fn read(data: &Path, key: &Stored) -> Option<Vec<u8>> {
    verified(
        &desktop::cover_directory(&data.join(DIRECTORY)).ok()?,
        key,
        false,
    )
}

pub(in crate::native_host::local_video) struct Store {
    dir: PathBuf,
    anchor: Option<desktop::Object>,
    scope: Option<String>,
    present: HashSet<Stored>,
    pending: Vec<String>,
    writable: bool,
    owned: bool,
    needs_proof: bool,
}

impl Store {
    pub(in crate::native_host::local_video) fn open(data: &Path) -> Self {
        let dir = data.join(DIRECTORY);
        let mut store = Self {
            dir,
            anchor: None,
            scope: None,
            present: HashSet::new(),
            pending: Vec::new(),
            writable: false,
            owned: false,
            needs_proof: false,
        };
        store.writable = store.inspect().unwrap_or(false);
        store
    }

    fn inspect(&mut self) -> Option<bool> {
        match fs::symlink_metadata(&self.dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Some(desktop::can_create_cover(
                    &desktop::cover_parent(&self.dir).ok()?,
                    true,
                ));
            }
            Ok(meta) if meta.is_dir() && !redirect(&meta) => {}
            _ => return None,
        }
        let handle = desktop::cover_directory(&self.dir).ok()?;
        self.anchor = Some(desktop::object(&handle).ok()?);
        // A copied data directory has a different object identity. Leave its
        // marker and all inherited images in place. Only this object's own
        // namespace participates in rotation, capacity and garbage collection.
        #[cfg(target_os = "linux")]
        let mut linked_marker = None;
        match desktop::open_cover(&handle, MARKER, false) {
            Ok(file) => {
                let original: [u8; 32] = contents(&file, 32)?.try_into().ok()?;
                let current = marker(&handle)?;
                if desktop::multiple_links(&file).ok()? {
                    #[cfg(not(target_os = "linux"))]
                    return None;
                    #[cfg(target_os = "linux")]
                    {
                        use std::os::unix::fs::MetadataExt;
                        if original != current || file.metadata().ok()?.nlink() != 2 {
                            return None;
                        }
                        linked_marker = Some((desktop::object(&file).ok()?, current));
                    }
                }
                if current != original {
                    self.scope = Some(hex(&current[..16]));
                }
                self.owned = true;
            }
            Err(Reason::LocalMissing) => {}
            Err(_) => return None,
        }
        let mut complete = true;
        for entry in fs::read_dir(&self.dir).ok()? {
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let name = entry.file_name();
            let name = name.to_str().unwrap_or_default();
            if name == MARKER {
                continue;
            }
            if pending_id(name).is_some() {
                if self.pending.len() < MAX_VIDEOS
                    && entry.file_type().is_ok_and(|kind| kind.is_file())
                {
                    self.pending.push(name.to_owned());
                }
                continue;
            }
            if let Some(key) = Stored::parse(name)
                && key.scope == self.scope
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                if self.present.len() < MAX_VIDEOS {
                    self.present.insert(key);
                } else {
                    complete = false;
                }
            }
            // Without a marker only desktop metadata may precede the first cover.
            // Anything else belongs to somebody else, and nothing is written.
            self.needs_proof |= !name
                .strip_prefix('.')
                .and_then(|s| s.strip_suffix(".pending"))
                .is_some_and(valid_id)
                && ![".DS_Store", "desktop.ini", "Thumbs.db"]
                    .iter()
                    .any(|meta| name.eq_ignore_ascii_case(meta));
        }
        // Only the exact interrupted marker publication can explain two
        // links. A marker with an unrelated alias still disables writes.
        #[cfg(target_os = "linux")]
        if let Some((object, bytes)) = linked_marker {
            self.pending.iter().find_map(|name| {
                let nonce = pending_id(name)?;
                (pending_name(&handle, nonce, &bytes)? == *name).then_some(())?;
                let other = desktop::open_cover(&handle, name, false).ok()?;
                (desktop::object(&other).ok()? == object).then_some(())
            })?;
        }
        self.needs_proof &= !self.owned;
        Some(complete && desktop::can_create_cover(&handle, false))
    }

    // Consult only the in-memory grant identities under the application lock.
    pub(in crate::native_host::local_video) fn protect(&mut self, library: &Library) {
        if library.damaged
            || library.roots().any(|(root, slot)| {
                slot.blocking_issue() == Some(Reason::Overlap)
                    || self.anchor.is_some_and(|id| root.grant.chain.contains(&id))
            })
        {
            self.writable = false;
        }
    }

    fn current(&self) -> Option<File> {
        let dir = desktop::cover_directory(&self.dir).ok()?;
        (self.writable && desktop::object(&dir).ok()? == self.anchor?).then_some(dir)
    }

    pub(in crate::native_host::local_video) fn prepare(
        &mut self,
        work: &mut Work,
        mut checkpoint: impl FnMut(&Work) -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        work.skip_covers
            .store(!self.writable || self.needs_proof, Ordering::Release);
        let mut inherited = None;
        let mut last = None;
        let mut images = HashSet::new();
        for key in work.images() {
            if work.failed_covers.contains(&key.id) {
                continue;
            }
            let reusable = if key.scope == self.scope {
                self.present.contains(key)
            } else {
                // A name alone cannot establish that the copy completed.
                // Yield during long verifications just as for a source walk.
                if last.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(40)) {
                    checkpoint(work)?;
                    last = Some(Instant::now());
                }
                inherited
                    .get_or_insert_with(|| self.current())
                    .as_ref()
                    .is_some_and(|dir| verified(dir, key, false).is_some())
            };
            if reusable {
                images.insert(key.clone());
            }
        }
        work.stored = Arc::new(Inventory {
            images,
            scope: self.scope.clone(),
        });
        Ok(())
    }

    fn claim(&mut self, dir: &File) -> Result<(), Reason> {
        let contents = marker(dir).ok_or(Reason::WriteFailed)?;
        publish(dir, MARKER, &contents, || Ok(()))?;
        self.owned = true;
        Ok(())
    }

    fn write(
        &mut self,
        work: &Work,
        entry: &Entry,
        Picture { key, jpeg }: Picture,
    ) -> Result<Option<String>, Reason> {
        if !self.writable || self.needs_proof || key.scope != self.scope || jpeg.len() > MAX_JPEG {
            return Err(Reason::WriteFailed);
        }
        if self.anchor.is_none() {
            fs::create_dir(&self.dir).map_err(Reason::write)?;
            self.anchor = Some(desktop::object(&desktop::cover_directory(&self.dir)?)?);
        }
        let dir = self.current().ok_or(Reason::SourceChanged)?;
        if !self.owned {
            super::super::source::keep_private(&self.dir)?;
            self.claim(&dir)?;
        }
        let previous = work
            .previous
            .get(&entry.locator.relative)
            .and_then(|e| e.cover.as_ref());
        let replaces = previous
            .and_then(super::Record::image)
            .filter(|old| self.present.contains(*old));
        let failed = replaces
            .filter(|old| work.failed_covers.contains(&old.id))
            .zip(previous.and_then(|record| record.owner.as_deref()));
        let full = self.present.len() >= MAX_VIDEOS;
        if full && replaces.is_none() {
            return Ok(None);
        }
        let name = key.name();
        let file = publish(&dir, &name, &jpeg, || {
            // Only rotate this binding's verified image after the new JPEG
            // has been written and flushed successfully.
            if full {
                let old = replaces.ok_or(Reason::WriteFailed)?;
                verified(&dir, old, true)
                    .map(drop)
                    .or_else(|| failed.and_then(|(key, proof)| retire_damaged(&dir, key, proof)))
                    .ok_or(Reason::WriteFailed)?;
                self.present.remove(old);
            }
            Ok(())
        })?;
        if !full
            && let Some((old, proof)) = failed
            && retire_damaged(&dir, old, proof).is_some()
        {
            self.present.remove(old);
        }
        let proof = owner(&dir, &name, &file);
        self.present.insert(key);
        Ok(proof)
    }
    // A full/read-only cache must not disable a playable video. Leave the
    // binding eligible for reconstruction during a later refresh.
    pub(in crate::native_host::local_video) fn stage(&mut self, work: &Work, batch: &mut Batch) {
        let mut changes = Vec::new();
        for change in std::mem::take(&mut batch.changes) {
            let change = match change {
                Change::Picture(mut entry, picture) => {
                    match self.write(work, &entry, picture) {
                        Ok(Some(proof)) => {
                            if Arc::get_mut(&mut entry).is_none() {
                                entry = Arc::new(entry.revised(entry.result, entry.issue));
                            }
                            if let Some(record) =
                                Arc::get_mut(&mut entry).and_then(|row| row.cover.as_mut())
                            {
                                record.owner = Some(proof);
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            self.writable = false;
                            work.skip_covers.store(true, Ordering::Release);
                        }
                    }
                    Change::Put(entry)
                }
                other => other,
            };
            match change {
                // At capacity an entire directory may have been renamed.
                // Release only confirmed removals, before their replacements.
                Change::Forget {
                    ref root_id,
                    ref path,
                } => {
                    if self.writable
                        && self.owned
                        && root_id == &work.root_id
                        && let Some(key) = work.previous.get(path).and_then(|old| old.image())
                        && self.present.contains(key)
                        && let Some(dir) = self.current()
                        && verified(&dir, key, true).is_some()
                    {
                        self.present.remove(key);
                    }
                    changes.push(change);
                }
                Change::Put(entry)
                    if entry.image().is_some_and(|key| {
                        !self.present.contains(key) && !work.stored.images.contains(key)
                    }) =>
                {
                    let mut row = entry.revised(entry.result, entry.issue);
                    // Preserve any previously accepted binding on a read-only
                    // disk. Never carry an old picture across a video change.
                    row.cover = work
                        .previous
                        .get(&entry.locator.relative)
                        .filter(|old| old.file_id == entry.file_id && old.version == entry.version)
                        .and_then(|old| old.cover.clone());
                    changes.push(Change::Put(Arc::new(row)));
                }
                other => changes.push(other),
            }
        }
        batch.changes = changes;
    }

    pub(in crate::native_host::local_video) fn collect(
        &mut self,
        indexes: Vec<Arc<Index>>,
        mut interrupted: impl FnMut() -> bool,
    ) {
        if !self.writable || (self.pending.is_empty() && (!self.owned || self.present.is_empty())) {
            return;
        }
        let Some(dir) = self.current() else {
            return;
        };
        // The marker itself can be the interrupted first publication.
        while let Some(name) = self.pending.last() {
            if interrupted() {
                return;
            }
            let _ = retire_pending(&dir, name, self.scope.as_deref());
            self.pending.pop();
        }
        if !self.owned || self.present.is_empty() {
            return;
        }
        let live: HashSet<_> = indexes
            .iter()
            .flat_map(|index| index.values())
            .filter_map(|e| e.image())
            .collect();
        let mut paused = false;
        self.present.retain(|key| {
            if paused || live.contains(key) {
                return true;
            }
            paused = interrupted();
            paused || verified(&dir, key, true).is_none()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_pending_files_in_their_original_directory_are_swept() {
        let data = std::env::temp_dir().join(super::super::id().unwrap());
        let path = data.join(DIRECTORY);
        fs::create_dir_all(&path).unwrap();
        let handle = desktop::cover_directory(&path).unwrap();
        let original = b"\xff\xd8flushed before publication\xff\xd9";
        let stage = |bytes: &[u8]| {
            let name = pending_name(&handle, &super::super::id().unwrap(), bytes).unwrap();
            let mut file = desktop::create_cover(&handle, &name).unwrap();
            file.write_all(bytes).unwrap();
            file.sync_all().unwrap();
            path.join(name)
        };
        // A crash before publishing even the first marker must be recoverable.
        let first = stage(&marker(&handle).unwrap());
        Store::open(&data).collect(vec![], || false);
        assert!(!first.exists());
        #[cfg(not(target_os = "linux"))]
        publish(&handle, MARKER, &marker(&handle).unwrap(), || Ok(())).unwrap();
        #[cfg(target_os = "linux")]
        {
            // A linkat fallback can be interrupted during marker or image
            // publication. A link outside the cache is never ours to remove.
            let temp = stage(&marker(&handle).unwrap());
            let destination = path.join(MARKER);
            fs::hard_link(&temp, &destination).unwrap();
            Store::open(&data).collect(vec![], || false);
            assert!(!temp.exists());
            assert_eq!(fs::read(&destination).unwrap(), marker(&handle).unwrap());
            let alias = data.join("private");
            fs::hard_link(&destination, &alias).unwrap();
            assert!(!Store::open(&data).writable);
            fs::remove_file(&alias).unwrap();

            let jpeg = b"\xff\xd8image\xff\xd9";
            let key = Stored::new(jpeg, None).unwrap();
            let name = pending_name(&handle, &key.id, jpeg).unwrap();
            let temporary = path.join(name);
            let picture = path.join(key.name());
            fs::write(&temporary, jpeg).unwrap();
            fs::hard_link(&temporary, &picture).unwrap();
            fs::hard_link(&temporary, &alias).unwrap();
            Store::open(&data).collect(vec![], || false);
            for file in [&temporary, &picture, &alias] {
                assert_eq!(fs::read(file).unwrap(), jpeg);
            }
            fs::remove_file(&alias).unwrap();
            // Stop after finishing the link, before collecting orphans.
            let mut interrupted = false;
            Store::open(&data).collect(vec![], || std::mem::replace(&mut interrupted, true));
            assert!(!temporary.exists());
            assert_eq!(read(&data, &key).unwrap(), jpeg);
            Store::open(&data).collect(vec![], || false);
            assert!(!picture.exists());
        }
        let pending = stage(original);
        let bad = stage(original);
        fs::write(&bad, b"partial").unwrap();
        let foreign = stage(b"personal text");
        let linked = stage(original);
        let alias = data.join("alias");
        fs::hard_link(&linked, &alias).unwrap();
        let old = path.join(format!(".{}.pending", super::super::id().unwrap()));
        fs::write(&old, original).unwrap();
        let copy = data.join("copy");
        fs::create_dir(&copy).unwrap();
        let copied = copy.join(DIRECTORY);
        fs::create_dir(&copied).unwrap();
        let other = copied.join(pending.file_name().unwrap());
        fs::copy(&pending, &other).unwrap();
        fs::copy(path.join(MARKER), copied.join(MARKER)).unwrap();
        Store::open(&copy).collect(vec![], || false);
        let mut store = Store::open(&data);
        store.collect(vec![], || true);
        assert!(pending.is_file());
        store.collect(vec![], || false);
        assert!(!pending.exists());
        assert_eq!(fs::read(&bad).unwrap(), b"partial");
        assert_eq!(fs::read(foreign).unwrap(), b"personal text");
        for file in [linked, alias, old, other] {
            assert_eq!(fs::read(file).unwrap(), original);
        }
        drop(handle);
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn publish_never_replaces_a_colliding_file_or_leaves_a_partial_file() {
        let data = std::env::temp_dir().join(super::super::id().unwrap());
        let path = data.join(DIRECTORY);
        fs::create_dir_all(&path).unwrap();
        let handle = desktop::cover_directory(&path).unwrap();
        let name = "already-present.jpg";
        fs::write(path.join(name), b"original").unwrap();
        assert!(publish(&handle, name, b"new", || Ok(())).is_err());
        assert_eq!(fs::read(path.join(name)).unwrap(), b"original");
        assert!(publish(&handle, "new.jpg", b"partial", || Err(Reason::WriteFailed)).is_err());
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        drop(handle);
        fs::remove_dir_all(data).unwrap();
    }
}
