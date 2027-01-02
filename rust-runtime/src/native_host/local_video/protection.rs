// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared preflight for managed trees and non-truncating save targets. Do
//! not reopen a registered source on a control, import or startup path: the
//! disk may be offline. Compare the target with the stored object ancestry.
use super::{
    Library, Reason,
    desktop::{self, Grant, Kind, NativePath, Object},
    storage,
};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Operation {
    // Storage scratch paths can hold renamed originals with no extension.
    Tree,
    Replace,
    // Several native data roots may coexist during a desktop import.
    Import,
    ReadSource,
    Save,
}

mod recovery;
pub(crate) use recovery::{Cleanup, startup};

/// Only metadata from the tree about to change is read. A remounted Unix
/// hard link still has the original inode, size and mtime even when its
/// directory entry has another name. Never walk an offline grant at startup.
#[derive(Default)]
struct Originals {
    exact: HashMap<Object, Vec<String>>,
    #[cfg(unix)]
    versions: HashMap<u64, Vec<(desktop::Version, String)>>,
}

impl Originals {
    // Index by inode on ordinary Unix filesystems. FAT can renumber every
    // inode at mount time, so shortlist by size and verify metadata below.
    #[cfg(unix)]
    fn hint(object: Object, _size: u64) -> u64 {
        #[cfg(target_os = "linux")]
        if object.fat() {
            return _size;
        }
        object.inode()
    }

    fn grant(&mut self, root: &storage::Root) {
        self.exact
            .entry(root.grant.key())
            .or_default()
            .push(root.root_id.clone());
    }

    fn row(&mut self, root: &storage::Root, version: desktop::Version) {
        self.exact
            .entry(version.object)
            .or_default()
            .push(root.root_id.clone());
        #[cfg(unix)]
        self.versions
            .entry(Self::hint(version.object, version.size))
            .or_default()
            .push((version, root.root_id.clone()));
    }

    fn owners<'a>(
        &'a self,
        key: Object,
        _meta: &'a fs::Metadata,
    ) -> impl Iterator<Item = &'a String> {
        let exact = self.exact.get(&key).into_iter().flatten();
        #[cfg(unix)]
        return exact.chain(
            self.versions
                .get(&Self::hint(key, _meta.len()))
                .into_iter()
                .flatten()
                .filter_map(move |(version, root)| {
                    (_meta.is_file() && version.object != key && version.same_unix_file(key, _meta))
                        .then_some(root)
                }),
        );
        #[cfg(windows)]
        exact
    }
}

struct Boundary {
    chain: Vec<Object>,
    exact: bool,
    file: Option<FileTarget>,
    location: PathBuf,
}

struct FileTarget {
    object: Object,
    token: Object,
    linked: bool,
    #[cfg(unix)]
    metadata: fs::Metadata,
}

impl FileTarget {
    #[cfg(any(windows, test))]
    fn of(file: &fs::File) -> Result<Self, Reason> {
        let object = desktop::object(file)?;
        #[cfg(unix)]
        let metadata = file.metadata().map_err(Reason::read)?;
        Ok(Self {
            object,
            #[cfg(windows)]
            token: object,
            #[cfg(unix)]
            token: desktop::save_token(&metadata),
            linked: desktop::multiple_links(file)?,
            #[cfg(unix)]
            metadata,
        })
    }

    #[cfg(unix)]
    fn at(path: &Path, meta: &fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            object: desktop::path_object(path, meta),
            token: desktop::save_token(meta),
            linked: meta.nlink() > 1,
            metadata: meta.clone(),
        }
    }

    fn matches(&self, version: desktop::Version) -> bool {
        if self.object == version.object {
            return true;
        }
        #[cfg(unix)]
        return version.same_unix_file(self.object, &self.metadata);
        #[cfg(windows)]
        false
    }
}

#[cfg(windows)]
fn metadata_handle(path: &Path) -> Result<fs::File, Reason> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };
    fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| Reason::ReadFailed)
}

fn identity(path: &Path, _meta: &fs::Metadata) -> Result<Object, Reason> {
    #[cfg(unix)]
    return Ok(desktop::path_object(path, _meta));
    #[cfg(windows)]
    desktop::object(&metadata_handle(path)?).map_err(|_| Reason::ReadFailed)
}

impl Boundary {
    fn resolve(path: &Path) -> Result<Self, Reason> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(Reason::ReadFailed);
        }
        // For a new file use the nearest existing parent. A broken link is
        // never equivalent to an absent component.
        let mut existing = path;
        let canonical = loop {
            match fs::symlink_metadata(existing) {
                Ok(_) => break existing.canonicalize().map_err(|_| Reason::ReadFailed)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    existing = existing.parent().ok_or(Reason::ReadFailed)?;
                }
                Err(_) => return Err(Reason::ReadFailed),
            }
        };
        let mut chain = Vec::new();
        let exact = existing == path;
        let mut file = None;
        for parent in canonical.ancestors() {
            let meta = fs::symlink_metadata(parent).map_err(|_| Reason::ReadFailed)?;
            if redirect(&meta) {
                return Err(Reason::ReadFailed);
            }
            if exact && parent == canonical && meta.is_file() {
                #[cfg(windows)]
                let target = FileTarget::of(&metadata_handle(parent)?)?;
                #[cfg(unix)]
                let target = FileTarget::at(parent, &meta);
                chain.push(target.object);
                file = Some(target);
            } else {
                chain.push(identity(parent, &meta)?);
            }
        }
        Ok(Self {
            chain,
            exact,
            file,
            location: canonical,
        })
    }

    fn overlaps(&self, grant: &Grant) -> bool {
        if self.chain.contains(&grant.key()) || (self.exact && grant.chain.contains(&self.chain[0]))
        {
            return true;
        }
        // A remounted path is protected before its background revalidation.
        // Check the real ancestor and its identity, including a FAT volume
        // that may have just renumbered all its inodes.
        #[cfg(unix)]
        return self
            .location
            .ancestors()
            .zip(&self.chain)
            .any(|(p, k)| p == grant.path.0 && grant.key().may_be_original(*k))
            || (self.exact
                && grant
                    .path
                    .0
                    .ancestors()
                    .zip(grant.chain.iter().rev())
                    .any(|(p, k)| p == self.location && self.chain[0].may_be_original(*k)));
        #[cfg(windows)]
        false
    }
}

pub(super) struct Managed {
    boundaries: Vec<Boundary>,
    data_parent: Option<Object>,
    installation_parent: Option<Object>,
}

fn executable_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if let Some(bundle) = exe
        .ancestors()
        .filter(|p| p.extension().is_some_and(|e| e == "app"))
        .last()
    {
        return Some(bundle.to_owned());
    }
    // A development executable has no established installation tree.
    // Its own file still prevents selecting a volume containing it.
    Some(exe)
}

impl Managed {
    pub(super) fn new(data: &Path, installation: Option<&Path>) -> Result<Self, Reason> {
        Self::resolve(data, installation, true)
    }

    // Admission must establish every boundary. At startup an unreadable
    // optional area defers that cleanup, without disabling unrelated roots.
    fn resolve(data: &Path, installation: Option<&Path>, strict: bool) -> Result<Self, Reason> {
        let mut boundaries = vec![Boundary::resolve(data)?];
        let data_parent = boundaries[0].chain.get(1).copied();
        let mut collect = |path: &Path| match Boundary::resolve(path) {
            Ok(boundary) => {
                let parent = boundary.chain.get(1).copied();
                boundaries.push(boundary);
                Ok(parent)
            }
            Err(e) if strict => Err(e),
            Err(_) => Ok(None),
        };
        for path in [
            data.join("cache"),
            data.join("media"),
            data.join("logs"),
            data.join("upgrade-backups"),
            crate::update_installer::native::reports(data),
            data.with_file_name(format!(
                "{}.desktop",
                data.file_name()
                    .ok_or(Reason::ReadFailed)?
                    .to_string_lossy()
            )),
        ] {
            collect(&path)?;
        }
        if let Some(parent) = data.parent() {
            collect(&parent.join("legacy-backup"))?;
        }
        let installation = installation.map(Path::to_owned).or_else(executable_root);
        let mut installation_parent = None;
        if let Some(root) = installation {
            installation_parent = collect(&root)?;
        }
        Ok(Self {
            boundaries,
            data_parent,
            installation_parent,
        })
    }

    pub(super) fn admit(&self, grant: &Grant) -> Result<(), Reason> {
        if self
            .boundaries
            .iter()
            .any(|boundary| boundary.overlaps(grant))
        {
            return Err(Reason::Overlap);
        }
        // Import backups and previous/incoming update trees are siblings,
        // never reserve their entire parent directory.
        for (parent, part) in grant
            .chain
            .iter()
            .zip(grant.path.0.components().filter_map(|c| {
                if let Component::Normal(n) = c {
                    Some(n)
                } else {
                    None
                }
            }))
        {
            let name = part.to_string_lossy().to_ascii_lowercase();
            let transaction = [".bilikara-import-", ".bilikara-imported-"]
                .iter()
                .any(|prefix| name.strip_prefix(prefix).is_some_and(super::valid_id));
            if transaction
                || (self.data_parent == Some(*parent) && name == "legacy-backup")
                || (self.installation_parent == Some(*parent)
                    && (name.starts_with("update-")
                        || name.contains(".previous-update-")
                        || name.contains(".incoming-update-")))
            {
                return Err(Reason::Overlap);
            }
        }
        Ok(())
    }

    /// An external filename can also belong to a file in the cache. Only
    /// multi-link selections need a walk of the managed trees, once per
    /// batch, still on the bounded trial thread before enabling storage.
    pub(super) fn trial(
        &self,
        kind: Kind,
        paths: Vec<NativePath>,
        cancel: &AtomicBool,
    ) -> Result<Vec<Grant>, Reason> {
        let mut grants = Vec::with_capacity(paths.len());
        let mut linked = HashSet::new();
        for path in paths {
            if cancel.load(Ordering::Acquire) {
                return Err(Reason::Offline);
            }
            let (grant, file) = Grant::trial_open(kind, path)?;
            self.admit(&grant)?;
            if kind == Kind::Files {
                #[cfg(windows)]
                let _read = super::readers::source_io()?;
                if desktop::multiple_links(&file)? {
                    linked.insert(grant.key());
                }
            }
            grants.push(grant);
        }
        if !linked.is_empty() {
            let trees = self
                .boundaries
                .iter()
                .rev()
                .filter(|b| b.exact && b.file.is_none())
                .map(|b| b.location.clone())
                .collect();
            walk_targets(trees, &linked, Some(cancel))?;
        }
        Ok(grants)
    }
}

pub(crate) fn check_path(
    data_dir: &Path,
    target: &Path,
    operation: Operation,
) -> Result<(), Reason> {
    check_paths(data_dir, &[target], operation)
}

pub(crate) fn check_paths(
    data_dir: &Path,
    targets: &[&Path],
    operation: Operation,
) -> Result<(), Reason> {
    inspect(data_dir, targets, operation, None).map(drop)
}

/// The native save adapter checks the returned identity against its own
/// non-truncating handle before shortening an existing file. Never exposed
/// as a web command, even to the main document.
pub(super) fn save(
    data_dir: &Path,
    target: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<serde_json::Value, Reason> {
    let checked = inspect(data_dir, &[target], Operation::Save, Some(cancel))?;
    Ok(serde_json::json!({"ok":true,"guarded":checked.guarded,"identity":checked.identity}))
}

#[derive(Default)]
struct Checked {
    guarded: bool,
    identity: Option<Object>,
}

fn inspect(
    data_dir: &Path,
    targets: &[&Path],
    operation: Operation,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Checked, Reason> {
    let registry = match storage::load(data_dir) {
        Ok(table) => table,
        Err(_) if matches!(operation, Operation::Replace | Operation::Import) => {
            recovery::conservative(data_dir, targets, operation)?;
            return Ok(Checked::default());
        }
        Err(_) if matches!(operation, Operation::ReadSource | Operation::Save) => {
            return Ok(Checked::default());
        }
        Err(_) => return Err(Reason::ReadFailed),
    };
    if registry.archived && matches!(operation, Operation::Replace | Operation::Import) {
        recovery::conservative(data_dir, targets, operation)?;
    }
    if registry.roots.is_empty() {
        return Ok(Checked::default());
    }
    let mut identity = None;
    let mut trees = Vec::new();
    for target in targets {
        let boundary = Boundary::resolve(target)?;
        if registry
            .roots
            .iter()
            .any(|root| boundary.overlaps(&root.grant))
        {
            return Err(Reason::Overlap);
        }
        if operation != Operation::Save && boundary.exact && boundary.file.is_none() {
            // The caller chose this boundary. Check the actual directory
            // even when it is reached through a junction, never a child link.
            trees.push(boundary.location);
        } else if let Some(file) = boundary.file {
            let (token, incomplete) = verify_file(data_dir, &registry, &file, cancel)?;
            if incomplete
                && matches!(operation, Operation::Replace | Operation::Import)
                && recovery::DataRoots::new(data_dir, targets, operation)
                    .unknown_video(&boundary.location)
            {
                return Err(Reason::PossibleOriginal);
            }
            identity = Some(token);
        }
    }
    if !trees.is_empty() {
        check_descendants(data_dir, &registry, trees, operation)?;
    }
    Ok(Checked {
        guarded: true,
        identity,
    })
}

/// A root can be moved *into* a tree after registration. Its saved parent
/// chain then describes only the old location. Walk the trees about to be
/// moved, never the grants. Include hidden children and hard links. Moving
/// a link itself does not move its target, so never descend through it.
fn check_descendants(
    data_dir: &Path,
    registry: &storage::Registry,
    pending: Vec<PathBuf>,
    operation: Operation,
) -> Result<(), Reason> {
    let mut protected = Originals::default();
    let older = storage::OlderIndexes::default();
    let mut incomplete = false;
    for root in &registry.roots {
        protected.grant(root);
        let index = storage::load_index(data_dir, root).unwrap_or_else(|_| {
            incomplete = true;
            older.get(data_dir, root).unwrap_or_default()
        });
        for entry in index.values() {
            protected.row(root, entry.version);
        }
    }
    if incomplete && operation == Operation::Tree {
        return Err(Reason::ReadFailed);
    }
    let known = (incomplete && matches!(operation, Operation::Replace | Operation::Import))
        .then(|| recovery::DataRoots::new(data_dir, &pending, operation));
    walk(pending, None, |path, object, meta| {
        if protected.owners(object, meta).next().is_some() {
            return Err(Reason::Overlap);
        }
        if meta.is_file()
            && known
                .as_ref()
                .is_some_and(|roots| roots.unknown_video(path))
        {
            return Err(Reason::PossibleOriginal);
        }
        Ok(())
    })
}

fn walk_targets(
    pending: Vec<PathBuf>,
    protected: &HashSet<Object>,
    cancel: Option<&AtomicBool>,
) -> Result<(), Reason> {
    walk(pending, cancel, |_, key, _| {
        if protected.contains(&key) {
            Err(Reason::Overlap)
        } else {
            Ok(())
        }
    })
}

fn walk(
    mut pending: Vec<PathBuf>,
    cancel: Option<&AtomicBool>,
    mut visit: impl FnMut(&Path, Object, &fs::Metadata) -> Result<(), Reason>,
) -> Result<(), Reason> {
    let mut visited = HashSet::new();
    while let Some(parent) = pending.pop() {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(Reason::Offline);
        }
        let meta = fs::symlink_metadata(&parent).map_err(|_| Reason::ReadFailed)?;
        if redirect(&meta) {
            continue;
        }
        let key = identity(&parent, &meta)?;
        visit(&parent, key, &meta)?;
        if !visited.insert(key) {
            continue;
        }
        for child in fs::read_dir(&parent).map_err(|_| Reason::ReadFailed)? {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                return Err(Reason::Offline);
            }
            let path = child.map_err(|_| Reason::ReadFailed)?.path();
            let meta = fs::symlink_metadata(&path).map_err(|_| Reason::ReadFailed)?;
            if redirect(&meta) {
                continue;
            }
            if meta.is_dir() {
                pending.push(path);
            } else if meta.is_file() {
                let key = identity(&path, &meta)?;
                visit(&path, key, &meta)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn redirect(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(unix)]
    {
        meta.is_symlink()
    }
}

/// For tests: whether an open file is a registered original, whatever its path.
/// Android compares the document that a person chose with the grants instead.
#[cfg(test)]
pub(crate) fn check_file(data_dir: &Path, file: &fs::File) -> Result<(), Reason> {
    let Ok(registry) = storage::load(data_dir) else {
        return Ok(());
    };
    if registry.roots.is_empty() {
        return Ok(());
    }
    verify_file(
        data_dir,
        &registry,
        &FileTarget::of(file)?,
        Some(&std::sync::atomic::AtomicBool::new(false)),
    )
    .map(drop)
}

fn verify_file(
    data_dir: &Path,
    registry: &storage::Registry,
    file: &FileTarget,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(Object, bool), Reason> {
    let key = file.object;
    let older = storage::OlderIndexes::default();
    let mut incomplete = false;
    for root in &registry.roots {
        if key == root.grant.key()
            || storage::load_index(data_dir, root)
                .unwrap_or_else(|_| {
                    incomplete = true;
                    older.get(data_dir, root).unwrap_or_default()
                })
                .values()
                .any(|entry| file.matches(entry.version))
        {
            return Err(Reason::Overlap);
        }
    }
    // An unindexed hard link may predate a scan or be created during it.
    // Only the detached save worker may visit source trees here. Startup,
    // update and import never wait for an offline grant.
    if let Some(cancel) = cancel
        && file.linked
    {
        for root in &registry.roots {
            if root.grant.kind == desktop::Kind::Tree && root.grant.key().same_volume(key) {
                root.grant
                    .enumerate(
                        || {
                            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                                Err(Reason::ReadFailed)
                            } else {
                                Ok(())
                            }
                        },
                        |candidate| {
                            if candidate.version.object == key {
                                Err(Reason::Overlap)
                            } else {
                                Ok(())
                            }
                        },
                    )
                    .map_err(|e| {
                        if e == Reason::Overlap {
                            e
                        } else {
                            Reason::ReadFailed
                        }
                    })?;
            }
        }
    }
    Ok((file.token, incomplete))
}

/// Sibling staging and rollback names follow update_installer::apply::Plan.
/// Only the Host knows about sources. No grant enters the helper command,
/// update plan, workspace, error text, or log.
pub(crate) fn update(
    data: &Path,
    installation: &Path,
    workspace: Option<&Path>,
) -> Result<(), Reason> {
    let reports = crate::update_installer::native::reports(data);
    // Portable data is already inside the installation being replaced.
    // With external data only the report and the operation's workspace
    // are touched. The rest of that library is not an update target.
    let mut paths = vec![installation, &reports];
    let sibling = |suffix: &str, operation: &std::ffi::OsStr| {
        let mut name = installation.file_name().unwrap_or_default().to_owned();
        name.push(suffix);
        name.push(operation);
        installation.with_file_name(name)
    };
    let (incoming, previous);
    if let Some(work) = workspace {
        let operation = work.file_name().ok_or(Reason::ReadFailed)?;
        incoming = sibling(".incoming-", operation);
        previous = sibling(".previous-", operation);
        paths.extend([work, incoming.as_path(), previous.as_path()]);
    }
    check_paths(data, &paths, Operation::Replace)
}
