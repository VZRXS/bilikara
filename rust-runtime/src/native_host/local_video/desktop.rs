// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Desktop read grants. No type in this module owns a path to remove on Drop.
use super::{Reason, source::Source};
use bilikara_rust::local_library::{valid_label, video_candidate};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
#[cfg(target_os = "linux")]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Seek},
    ops::ControlFlow,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as os;
mod document;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

#[cfg(target_os = "macos")]
pub(super) use os::cloud::never_fetch;
#[cfg(target_os = "linux")]
pub(super) use os::recover_cover_link;
#[cfg(all(test, target_os = "linux"))]
pub(super) use os::with_test_mount;
pub(super) use os::{can_create_cover, create_cover, open_cover, publish_cover, retire_cover};
pub(super) use os::{multiple_links, object};

/// Resolve the trusted data root, then open the derived directory as a
/// separate no-follow component. All leaf I/O stays on this handle.
pub(super) fn cover_parent(path: &Path) -> Result<File, Reason> {
    let data = path
        .parent()
        .ok_or(Reason::InvalidRequest)?
        .canonicalize()
        .map_err(Reason::read)?;
    // An app may not open the directories above its own on a phone.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    return os::own_directory(&data);
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    open_path(&data, None).map(|(_, file)| file)
}

pub(super) fn cover_directory(path: &Path) -> Result<File, Reason> {
    let parent = cover_parent(path)?;
    let dir = os::child(&parent, OsStr::new(super::cover::DIRECTORY), true)?;
    if !dir.metadata().is_ok_and(|m| m.is_dir()) {
        return Err(Reason::ReadFailed);
    }
    Ok(dir)
}
#[cfg(unix)]
pub(super) use os::{path_object, save_token};

pub(super) fn lower_priority() {
    os::lower_priority();
}

/// No Debug, Display or lossy UTF-8 round trip on a private locator.
#[derive(Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub(super) struct NativePath(pub PathBuf);

impl std::borrow::Borrow<Path> for NativePath {
    fn borrow(&self) -> &Path {
        &self.0
    }
}

impl Serialize for NativePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        serializer.serialize_str(&STANDARD.encode(os::encode(&self.0)))
    }
}
impl<'de> Deserialize<'de> for NativePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let value = String::deserialize(deserializer)?;
        STANDARD
            .decode(value)
            .ok()
            .and_then(|raw| os::decode(&raw))
            .map(Self)
            .ok_or_else(|| serde::de::Error::custom("invalid locator"))
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Tree,
    Files,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Object {
    volume: u64,
    id: [u8; 16],
}

impl Object {
    #[cfg(unix)]
    pub(super) fn inode(self) -> u64 {
        u64::from_le_bytes(self.id[..8].try_into().unwrap())
    }

    #[cfg(unix)]
    pub(super) fn same_inode(self, other: Self) -> bool {
        self.inode() == other.inode()
    }

    /// Used only to collect evidence for a full remount check, never by
    /// open_path or child lookups on an already authorized handle.
    #[cfg(unix)]
    pub(super) fn rebinds(self, other: Self) -> bool {
        #[cfg(target_os = "linux")]
        if self.fat() || other.fat() {
            // Linux can reuse the mount ID immediately after an unmount.
            // Even identical inodes cannot stand in for a missing serial.
            return self.same_fat_volume(other);
        }
        self.same_inode(other)
    }

    #[cfg(unix)]
    pub(super) fn may_be_original(self, other: Self) -> bool {
        #[cfg(target_os = "linux")]
        if self.fat() && other.fat() {
            // An uncertain ID can stop a destructive operation. It cannot
            // authorize reusing the grant or a saved file ID.
            return self.same_fat_volume(other)
                || self.volume == 0
                || other.volume == 0
                || self.same_inode(other);
        }
        self.same_inode(other)
    }

    #[cfg(all(test, unix))]
    pub(super) fn simulate_remount(&mut self, volume: u64) {
        self.volume = volume;
    }

    pub(super) fn same_volume(self, other: Self) -> bool {
        self.volume == other.volume && (!cfg!(unix) || self.id[8..] == other.id[8..])
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub kind: Kind,
    pub path: NativePath,
    /// From the filesystem/share root up to and including the selected object.
    pub chain: Vec<Object>,
    // Mount IDs and inodes can repeat after a reboot. The persisted chain
    // cannot prove we have seen this root in the current Host lifetime.
    #[cfg(target_os = "linux")]
    #[serde(skip)]
    serial_seen: Arc<AtomicBool>,
    /// Only on a phone, where the system opens the object. The path is then
    /// its name and the chain its one identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<document::Binding>,
}

// Only the durable authorization participates in registry comparisons.
impl PartialEq for Grant {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.path == other.path
            && self.chain == other.chain
            && self.document == other.document
    }
}
impl Eq for Grant {}

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Locator {
    pub relative: NativePath,
    pub parents: Vec<Object>,
    /// Opaque ID of a video inside a document grant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Version {
    pub object: Object,
    pub size: u64,
    modified: Option<(bool, u64, u32)>,
    created: Option<(bool, u64, u32)>,
}

fn stamp(time: SystemTime) -> (bool, u64, u32) {
    let (before, d) = match time.duration_since(UNIX_EPOCH) {
        Ok(d) => (false, d),
        Err(e) => (true, e.duration()),
    };
    (before, d.as_secs(), d.subsec_nanos())
}

impl Version {
    #[cfg(unix)]
    pub(super) fn same_unix_file(self, object: Object, meta: &std::fs::Metadata) -> bool {
        self.object.may_be_original(object)
            && self.size == meta.len()
            && self.modified.is_some()
            && self.modified == meta.modified().ok().map(stamp)
    }

    pub(super) fn same_record(self, other: Self) -> bool {
        if self.object == other.object {
            return true;
        }
        #[cfg(unix)]
        return self.same_remounted_version(other);
        #[cfg(windows)]
        false
    }

    #[cfg(unix)]
    pub(super) fn same_remounted_version(self, other: Self) -> bool {
        self.object.rebinds(other.object)
            && self.size == other.size
            && self.modified.is_some()
            && self.modified == other.modified
    }

    pub(super) fn of(file: &File) -> Result<Self, Reason> {
        let meta = file.metadata().map_err(Reason::read)?;
        if !meta.is_file() {
            return Err(Reason::SourceChanged);
        }
        Ok(Self {
            object: object(file)?,
            size: meta.len(),
            modified: meta.modified().ok().map(stamp),
            #[cfg(windows)]
            created: meta.created().ok().map(stamp),
            #[cfg(unix)]
            created: None,
        })
    }

    pub(super) fn reusable(self) -> bool {
        self.modified.is_some() && self.size != 0
    }
}

enum Child {
    Directory(Object),
    Video(Version),
    Picture,
}

fn picture(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("png"))
}

fn ignored(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    bytes.starts_with(b".")
        || [
            b"System Volume Information".as_slice(),
            b"$RECYCLE.BIN",
            b"lost+found",
        ]
        .iter()
        .any(|system| bytes.eq_ignore_ascii_case(system))
}

pub(super) struct Candidate {
    pub locator: Locator,
    pub version: Version,
}

#[cfg(target_os = "linux")]
impl Candidate {
    /// Only the ordinary scan may keep a live grant's known serial. Remount
    /// verification must see what the filesystem actually reported.
    pub(super) fn on_live_mount(mut self, grant: &Grant) -> Self {
        if !grant.serial_seen.load(Ordering::Acquire) {
            return self;
        }
        let root = grant.key();
        for parent in &mut self.locator.parents {
            *parent = parent.on_live_mount(root);
        }
        self.version.object = self.version.object.on_live_mount(root);
        self
    }
}

fn component(name: &OsStr) -> bool {
    let value = name.as_encoded_bytes();
    !value.is_empty()
        && value != b"."
        && value != b".."
        && !value.contains(&0)
        && !value.contains(&b'/')
        && (!cfg!(windows) || (!value.contains(&b'\\') && !value.contains(&b':')))
}

fn parts(path: &Path, absolute: bool) -> Result<(PathBuf, Vec<&OsStr>), Reason> {
    if path.is_absolute() != absolute {
        return Err(Reason::InvalidRequest);
    }
    let mut anchor = PathBuf::new();
    let mut names = Vec::new();
    for part in path.components() {
        match part {
            Component::Prefix(_) | Component::RootDir if absolute && names.is_empty() => {
                anchor.push(part)
            }
            Component::Normal(name) if component(name) => names.push(name),
            _ => return Err(Reason::InvalidRequest),
        }
    }
    Ok((anchor, names))
}

fn open_path(path: &Path, expected: Option<&Grant>) -> Result<(Vec<Object>, File), Reason> {
    let (anchor, names) = parts(path, true)?;
    let mut file = os::anchor(&anchor, names.is_empty())?;
    let mut chain = Vec::with_capacity(names.len() + 1);
    for index in 0..=names.len() {
        let key = object(&file)?;
        if expected.is_some_and(|saved| saved.chain.get(index) != Some(&saved.live_object(key))) {
            return Err(Reason::SourceChanged);
        }
        chain.push(key);
        if let Some(name) = names.get(index) {
            file = os::child(&file, name, index + 1 == names.len())?;
        }
    }
    if expected.is_some_and(|saved| saved.chain.len() != chain.len()) {
        return Err(Reason::SourceChanged);
    }
    Ok((chain, file))
}

impl Grant {
    /// Construct only from a successful filesystem observation, never from
    /// saved metadata. Deserialization starts with no live evidence.
    fn opened(kind: Kind, path: NativePath, chain: Vec<Object>) -> Self {
        #[cfg(target_os = "linux")]
        let seen = chain.last().is_some_and(|key| key.fat() && key.volume != 0);
        Self {
            kind,
            path,
            chain,
            #[cfg(target_os = "linux")]
            serial_seen: Arc::new(AtomicBool::new(seen)),
            document: None,
        }
    }

    pub(super) fn live_object(&self, observed: Object) -> Object {
        #[cfg(target_os = "linux")]
        if observed.volume == 0 && self.serial_seen.load(Ordering::Acquire) {
            return observed.on_live_mount(self.key());
        }
        observed
    }

    // A picker can verify a saved grant before its first scheduled scan.
    // Do not transfer proof between different paths, mounts or roots.
    #[cfg(target_os = "linux")]
    pub(super) fn confirm_trial(&self, picked: &Self) {
        if picked.serial_seen.load(Ordering::Acquire) && self == picked {
            self.serial_seen.store(true, Ordering::Release);
        }
    }

    #[cfg(unix)]
    fn live_chain(&self, chain: &[Object]) -> bool {
        self.chain.len() == chain.len()
            && self
                .chain
                .iter()
                .zip(chain)
                .all(|(old, now)| *old == self.live_object(*now))
    }

    #[cfg(unix)]
    pub(super) fn same_live_grant(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.path == other.path
            && self.document == other.document
            && self.live_chain(&other.chain)
    }

    /// Only an explicit picker result can move a grant to another mount
    /// point. Match the directory *inside* the same identified volume.
    #[cfg(target_os = "linux")]
    pub(super) fn same_fat_folder(&self, other: &Self) -> bool {
        fn on_volume(grant: &Grant) -> impl Iterator<Item = Component<'_>> {
            let root = grant.key();
            let depth = grant
                .chain
                .iter()
                .rev()
                .take_while(|object| object.same_volume(root))
                .count();
            // The first object on the volume is the mount point itself.
            grant.path.0.components().rev().take(depth - 1)
        }
        self.kind == Kind::Tree
            && other.kind == Kind::Tree
            && self.key().same_fat_volume(other.key())
            && on_volume(self).eq(on_volume(other))
    }

    // A remounted FAT filesystem may also renumber its inodes. The scan
    // verifies every saved relative path and file version before rebinding.
    pub(super) fn same_binding(&self, other: &Self) -> bool {
        if self == other {
            return true;
        }
        #[cfg(unix)]
        return self.kind == other.kind
            && self.path == other.path
            && self.chain.len() == other.chain.len()
            && self
                .chain
                .iter()
                .zip(&other.chain)
                .all(|(a, b)| a.rebinds(*b));
        #[cfg(windows)]
        false
    }

    fn read_root(&self, strict: bool) -> Result<(Vec<Object>, File), Reason> {
        #[cfg(windows)]
        let _read = super::readers::source_io()?;
        let result = open_path(&self.path.0, strict.then_some(self))
            .map_err(|e| {
                if e == Reason::LocalMissing {
                    Reason::Offline
                } else {
                    e
                }
            })
            .and_then(|(chain, file)| {
                if file.metadata().map_err(Reason::read)?.is_dir() != (self.kind == Kind::Tree) {
                    return Err(Reason::SourceChanged);
                }
                Ok((chain, file))
            });
        #[cfg(target_os = "linux")]
        if self.key().fat() && self.key().volume != 0 {
            match &result {
                Ok((chain, _)) if *chain == self.chain => {
                    self.serial_seen.store(true, Ordering::Release)
                }
                Ok((chain, _)) if self.live_chain(chain) => {}
                _ => self.serial_seen.store(false, Ordering::Release),
            }
        }
        result
    }

    #[cfg(unix)]
    fn observed_grant(&self) -> Result<Self, Reason> {
        let (chain, _) = self.read_root(false)?;
        Ok(Self::opened(self.kind, self.path.clone(), chain))
    }

    /// A picker may move an offline grant but may not take over a mounted
    /// folder. A mount awaiting its first rescan can still occupy the old
    /// path. An unknown serial there does not prove that the card left.
    #[cfg(target_os = "linux")]
    pub(super) fn fat_folder_present(&self) -> Result<bool, Reason> {
        let now = match self.observed_grant() {
            Ok(now) => now,
            Err(Reason::Offline | Reason::SourceChanged) => return Ok(false),
            Err(reason) => return Err(reason),
        };
        Ok(self.same_live_grant(&now)
            || self.same_fat_folder(&now)
            || (now.key().fat() && now.key().volume == 0))
    }

    #[cfg(unix)]
    pub(super) fn remounted(&self, has_records: bool) -> Result<Option<Self>, Reason> {
        if let Some(binding) = &self.document {
            return self.renewed(binding);
        }
        let grant = self.observed_grant()?;
        // FAT's mountpoint can still have inode 1 and the same mount
        // ID after a replug that renumbered every file in the index.
        #[cfg(target_os = "linux")]
        let fat = self.key().fat();
        #[cfg(not(target_os = "linux"))]
        let fat = false;
        if self.same_live_grant(&grant) {
            if !has_records || (self.key().volume != 0 && !fat) {
                return Ok(None);
            }
        } else if !self.same_binding(&grant) {
            return Err(Reason::SourceChanged);
        }
        Ok(Some(grant))
    }

    #[cfg(test)]
    pub(super) fn trial(kind: Kind, path: NativePath) -> Result<Self, Reason> {
        Self::trial_open(kind, path).map(|(grant, _)| grant)
    }

    pub(super) fn trial_open(kind: Kind, path: NativePath) -> Result<(Self, File), Reason> {
        #[cfg(windows)]
        let _read = super::readers::source_io()?;
        // Accept a redirected home or Videos ancestor only when the user
        // explicitly picks a new grant. Preserve the leaf no-link policy.
        parts(&path.0, true)?;
        let meta = std::fs::symlink_metadata(&path.0).map_err(Reason::read)?;
        if super::protection::redirect(&meta) {
            return Err(Reason::PermissionLost);
        }
        let path = NativePath(path.0.canonicalize().map_err(Reason::read)?);
        let (chain, mut file) = open_path(&path.0, None)?;
        let meta = file.metadata().map_err(Reason::read)?;
        match kind {
            Kind::Tree if meta.is_dir() => {
                // Verify the directory stream itself, independently of which
                // children happen to be locally available on its first page.
                os::trial_directory(&file)?;
            }
            Kind::Files if meta.is_file() => {
                if !path
                    .0
                    .file_name()
                    .is_some_and(|n| video_candidate(&n.to_string_lossy()))
                {
                    return Err(Reason::UnsupportedFormat);
                }
                file.read(&mut [0_u8; 1]).map_err(Reason::read)?;
                file.rewind().map_err(|_| Reason::Unseekable)?;
            }
            _ => return Err(Reason::Unseekable),
        }
        Ok((Self::opened(kind, path, chain), file))
    }

    pub(super) fn valid(&self) -> bool {
        if let Some(binding) = &self.document {
            return self.valid_document(binding);
        }
        parts(&self.path.0, true).is_ok_and(|(_, names)| {
            (self.kind == Kind::Tree || !names.is_empty()) && names.len() + 1 == self.chain.len()
        })
    }

    pub(super) fn key(&self) -> Object {
        *self.chain.last().expect("validated grant")
    }

    pub(super) fn root(&self) -> Result<File, Reason> {
        self.read_root(true).map(|(_, file)| file)
    }

    pub(super) fn accepts(&self, locator: &Locator) -> bool {
        if self.document.is_some() {
            return self.accepts_document(locator);
        }
        locator.document.is_none()
            && match self.kind {
                Kind::Files => {
                    locator.relative.0.as_os_str().is_empty() && locator.parents.is_empty()
                }
                Kind::Tree => parts(&locator.relative.0, false)
                    .is_ok_and(|(_, names)| names.len() == locator.parents.len() + 1),
            }
    }

    pub(super) fn filename<'a>(&'a self, locator: &'a Locator) -> &'a OsStr {
        let path = if self.kind == Kind::Tree {
            &locator.relative.0
        } else {
            &self.path.0
        };
        path.file_name().unwrap_or_default()
    }

    pub(super) fn folder(&self, locator: &Locator) -> String {
        if self.kind == Kind::Files {
            return String::new();
        }
        let parent = if self.document.is_some() {
            Self::document_folder(&locator.relative.0)
        } else {
            locator.relative.0.parent()
        };
        parent
            .and_then(Path::file_name)
            .map(|name| {
                bilikara_rust::local_library::display_text(&name.to_string_lossy()).into_owned()
            })
            .filter(|name| valid_label(name))
            .unwrap_or_default()
    }

    /// Borrow only for a synchronous read. All ancestor identities are
    /// checked before opening their children, never after following a link.
    pub(super) fn open(&self, locator: &Locator) -> Result<Source, Reason> {
        if !self.accepts(locator) {
            return Err(Reason::InvalidRequest);
        }
        if let Some(binding) = &self.document {
            return self.open_document(binding, locator);
        }
        let mut file = self.root()?;
        #[cfg(windows)]
        let _read = super::readers::source_io()?;
        for (i, name) in parts(&locator.relative.0, false)?.1.into_iter().enumerate() {
            file = os::child(&file, name, true)?;
            if let Some(expected) = locator.parents.get(i)
                && *expected != self.live_object(object(&file)?)
            {
                return Err(Reason::SourceChanged);
            }
        }
        Source::file(file)
    }

    /// Normalize versions only for reads under an already checked grant.
    /// The remount evidence pass always uses the raw filesystem observation.
    pub(super) fn live_version(&self, file: &Source) -> Result<Version, Reason> {
        #[cfg(windows)]
        let _read = super::readers::source_io()?;
        let mut version = file.version()?;
        if self.document.is_some() {
            return Ok(version);
        }
        version.object = self.live_object(version.object);
        Ok(version)
    }

    fn directory(&self, root: &File, relative: &Path, parents: &[Object]) -> Result<File, Reason> {
        #[cfg(windows)]
        let _read = super::readers::source_io()?;
        let mut dir = root.try_clone().map_err(Reason::read)?;
        for (name, key) in parts(relative, false)?.1.into_iter().zip(parents) {
            dir = os::child(&dir, name, true)?;
            // Both observations come from this walk. Either one may lack
            // the serial, unlike a parent from a persisted locator.
            if self.live_object(*key) != self.live_object(object(&dir)?) {
                return Err(Reason::SourceChanged);
            }
        }
        Ok(dir)
    }

    /// A save check cannot conclude that a hard link is unrelated from
    /// incomplete evidence. Scans, in contrast, can retain partial progress.
    pub(super) fn enumerate(
        &self,
        checkpoint: impl FnMut() -> Result<(), Reason>,
        mut visit: impl FnMut(Candidate) -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        self.walk(checkpoint, |item| visit(item.map_err(|(_, e)| e)?))
    }

    pub(super) fn walk(
        &self,
        checkpoint: impl FnMut() -> Result<(), Reason>,
        visit: impl FnMut(Result<Candidate, (NativePath, Reason)>) -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        self.walk_with_pictures(checkpoint, visit, None)
    }

    pub(super) fn walk_with_pictures(
        &self,
        mut checkpoint: impl FnMut() -> Result<(), Reason>,
        mut visit: impl FnMut(Result<Candidate, (NativePath, Reason)>) -> Result<(), Reason>,
        mut pictures: Option<&mut super::cover::Pictures>,
    ) -> Result<(), Reason> {
        if let Some(binding) = &self.document {
            return self.walk_documents(binding, checkpoint, visit, pictures);
        }
        checkpoint()?;
        let root = self.root()?;
        if self.kind == Kind::Files {
            visit(Ok(Candidate {
                locator: Locator::whole(),
                version: {
                    #[cfg(windows)]
                    let _read = super::readers::source_io()?;
                    Version::of(&root)?
                },
            }))?;
            drop(root);
            return self.root().map(drop);
        }
        let mut pending = vec![(PathBuf::new(), Vec::new())];
        while let Some((relative, parents)) = pending.pop() {
            checkpoint()?;
            let dir = match self.directory(&root, &relative, &parents) {
                Ok(dir) => dir,
                Err(reason) if !parents.is_empty() => {
                    visit(Err((NativePath(relative), reason)))?;
                    continue;
                }
                Err(reason) => return Err(reason),
            };
            // Propagate consumer errors (including cancellation and the
            // library limit) separately from a directory stream error.
            let mut consumer = Ok(());
            let listed = os::names(&dir, pictures.is_some(), |name, child| {
                consumer = (|| {
                    checkpoint()?;
                    if !component(name) {
                        return visit(Err((NativePath(relative.clone()), Reason::PermissionLost)));
                    }
                    let path = relative.join(name);
                    match child {
                        Ok(Child::Picture) => {
                            if let Some(images) = pictures.as_deref_mut() {
                                images.observe(path, None);
                            }
                            Ok(())
                        }
                        Ok(Child::Directory(key))
                            if key == self.key() || parents.contains(&key) =>
                        {
                            visit(Err((NativePath(path), Reason::Overlap)))
                        }
                        Ok(Child::Directory(key)) => {
                            let mut next = parents.clone();
                            next.push(key);
                            pending.push((path, next));
                            Ok(())
                        }
                        Ok(Child::Video(version)) => visit(Ok(Candidate {
                            locator: Locator {
                                relative: NativePath(path),
                                parents: parents.clone(),
                                document: None,
                            },
                            version,
                        })),
                        Err(reason) => visit(Err((NativePath(path), reason))),
                    }
                })();
                if consumer.is_ok() {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            });
            consumer?;
            if parents.is_empty() {
                listed?;
            } else if let Err(error) =
                listed.and_then(|()| self.directory(&root, &relative, &parents).map(drop))
            {
                visit(Err((NativePath(relative), error)))?;
            }
        }
        // A complete listing on the held handle alone cannot prove that
        // the user-selected root still names the same directory.
        drop(root);
        checkpoint()?;
        self.root().map(drop)
    }
}
