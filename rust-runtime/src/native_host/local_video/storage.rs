// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Private sidecars. A registry commits a set of complete immutable indexes.
//! A failed write never exposes a partially granted selection.
use super::{
    Reason,
    desktop::{Grant, Kind, Locator, NativePath, Version},
    id,
    probe::{ProbeResult, ProbeVersion},
    valid_id,
};
use crate::native_host_storage::{regular_sidecar, sync_directory};
use bilikara_rust::local_library::{MAX_VIDEOS, SearchFields, split_name, valid_label};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

mod generations;
pub(super) use generations::{
    ARCHIVE, BEFORE_GRANT, DAMAGED, OlderIndexes, PREVIOUS, load, quarantine_index, recover,
    repair, reset,
};

#[cfg(test)]
pub(super) use generations::quarantine;

pub(super) const TABLE: &str = "local-videos.json";
const TABLE_LIMIT: usize = 32 << 20;
const INDEX_LIMIT: usize = 128 << 20;
const INDEX_PREFIX: &str = "local-video-index-";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registry {
    #[serde(rename = "sharing")]
    pub allow_lan: bool,
    pub archived: bool,
    // Keep the original encoding/checksum until the first successful add.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archive_acknowledged: bool,
    pub roots: Vec<Root>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            allow_lan: true,
            archived: false,
            archive_acknowledged: false,
            roots: Vec::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Root {
    pub root_id: String,
    pub private: bool,
    pub updated_at: Option<u64>,
    pub grant: Arc<Grant>,
    pub index_id: Option<String>,
}

pub(super) type Index = HashMap<NativePath, Arc<Entry>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub file_id: String,
    pub locator: Locator,
    pub version: Version,
    pub result: ProbeResult,
    pub issue: Option<Reason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_version: Option<ProbeVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<super::cover::Record>,
    #[serde(skip)]
    pub display: OnceLock<Display>,
}

pub(super) struct Display {
    pub stem: String,
    pub shared: SearchFields,
    pub title: String,
    pub artist: String,
    pub folder: String,
    pub search: SearchFields,
}

impl Entry {
    pub(super) fn text(&self, grant: &Grant) -> &Display {
        self.display.get_or_init(|| {
            let filename = grant.filename(&self.locator).to_string_lossy();
            let filename = bilikara_rust::local_library::display_text(&filename);
            let (title, artist) = split_name(&filename).unwrap_or(("…", ""));
            let folder = grant.folder(&self.locator);
            let search = SearchFields::new(title, artist, &filename, &folder);
            let stem = filename
                .rsplit_once('.')
                .map_or(filename.as_ref(), |(s, _)| s)
                .trim();
            let stem = if valid_label(stem) && !stem.is_empty() {
                stem
            } else {
                "…"
            };
            Display {
                shared: SearchFields::new(stem, "", "", ""),
                stem: stem.into(),
                title: title.into(),
                artist: artist.into(),
                folder,
                search,
            }
        })
    }

    pub(super) fn revised(&self, result: ProbeResult, issue: Option<Reason>) -> Self {
        Self {
            file_id: self.file_id.clone(),
            locator: self.locator.clone(),
            version: self.version,
            result,
            issue,
            probe_version: self.probe_version,
            cover: if issue == Some(Reason::LocalMissing) {
                None
            } else {
                self.cover.clone()
            },
            display: OnceLock::new(),
        }
    }

    pub(super) fn state(
        &self,
        root_issue: Option<Reason>,
    ) -> (&'static str, Option<Reason>, Option<u64>) {
        let issue = root_issue.or(self.issue);
        if issue.is_some() {
            return ("unavailable", issue, None);
        }
        match self.result {
            ProbeResult::Checking => ("checking", None, None),
            ProbeResult::Available { duration_ms, .. } => ("available", None, duration_ms),
            ProbeResult::Unsupported {
                reason,
                duration_ms,
                ..
            } => ("unavailable", Some(reason), duration_ms),
            ProbeResult::Unavailable(reason) => ("unavailable", Some(reason), None),
        }
    }

    pub(super) fn image(&self) -> Option<&super::cover::Stored> {
        self.cover.as_ref()?.image()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedIndex {
    root_id: String,
    entries: Vec<Arc<Entry>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    schema_version: u32,
    sha256: String,
    data: T,
}

fn checksum<T: Serialize>(data: &T) -> Result<String, Reason> {
    let bytes = serde_json::to_vec(data).map_err(|_| Reason::BackendFailure)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn encode<T: Serialize>(data: &T, limit: usize) -> Result<Vec<u8>, Reason> {
    let bytes = serde_json::to_vec(&Envelope {
        schema_version: 1,
        sha256: checksum(data)?,
        data,
    })
    .map_err(|_| Reason::WriteFailed)?;
    if bytes.len() > limit {
        return Err(Reason::TooManyFiles);
    }
    Ok(bytes)
}

fn read<T: Serialize + DeserializeOwned>(path: &Path, limit: usize) -> Result<Option<T>, Reason> {
    regular_sidecar(path).map_err(|_| Reason::ReadFailed)?;
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Reason::ReadFailed),
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit as u64)
    {
        return Err(Reason::ReadFailed);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Reason::ReadFailed)?;
    if bytes.len() > limit {
        return Err(Reason::ReadFailed);
    }
    let envelope: Envelope<T> = serde_json::from_slice(&bytes).map_err(|_| {
        // A newer reader may understand this intact document. Never
        // quarantine it merely because this version cannot deserialize it.
        #[derive(Deserialize)]
        struct Header {
            schema_version: u32,
        }
        if serde_json::from_slice::<Header>(&bytes).is_ok_and(|h| h.schema_version > 1) {
            Reason::ReadFailed
        } else {
            Reason::Damaged
        }
    })?;
    if envelope.schema_version != 1 {
        return Err(Reason::ReadFailed);
    }
    if checksum(&envelope.data)? != envelope.sha256 {
        return Err(Reason::Damaged);
    }
    Ok(Some(envelope.data))
}

fn registry(path: &Path) -> Result<Option<Registry>, Reason> {
    let Some(registry) = read::<Registry>(path, TABLE_LIMIT)? else {
        return Ok(None);
    };
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    if registry.roots.len() > MAX_VIDEOS
        || registry.roots.iter().any(|root| {
            !valid_id(&root.root_id)
                || !ids.insert(&root.root_id)
                || !root.grant.valid()
                || !keys.insert(root.grant.key())
                || root.private && root.grant.kind != Kind::Files
                || root.updated_at.is_some_and(|t| t >= 1 << 53)
                || root
                    .index_id
                    .as_ref()
                    .is_some_and(|v| !valid_id(v) || !ids.insert(v))
        })
    {
        return Err(Reason::Damaged);
    }
    Ok(Some(registry))
}

pub(super) fn index_path(directory: &Path, id: &str) -> PathBuf {
    debug_assert!(valid_id(id));
    directory.join(format!("{INDEX_PREFIX}{id}.json"))
}

pub(super) fn load_index(directory: &Path, root: &Root) -> Result<Index, Reason> {
    let Some(key) = &root.index_id else {
        return Ok(Index::new());
    };
    let saved =
        read::<SavedIndex>(&index_path(directory, key), INDEX_LIMIT)?.ok_or(Reason::ReadFailed)?;
    if saved.root_id != root.root_id
        || saved.entries.len() > MAX_VIDEOS
        || (root.grant.kind == Kind::Files && saved.entries.len() != 1)
    {
        return Err(Reason::ReadFailed);
    }
    let mut index = Index::with_capacity(saved.entries.len());
    for entry in saved.entries {
        if !valid_id(&entry.file_id)
            || !root.grant.accepts(&entry.locator)
            || entry.cover.as_ref().is_some_and(|cover| !cover.valid())
            || index
                .insert(entry.locator.relative.clone(), entry)
                .is_some()
        {
            return Err(Reason::ReadFailed);
        }
    }
    Ok(index)
}

/// Only exclusive files that this transaction created can be unlinked on
/// failure. In particular never truncate an existing .pending file or hard link.
struct Created(PathBuf, bool);
impl Drop for Created {
    fn drop(&mut self) {
        if self.1 {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn create(path: PathBuf, bytes: &[u8]) -> Result<Created, Reason> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(Reason::write)?;
    let created = Created(path, true);
    super::source::keep_private(&created.0)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(Reason::write)?;
    Ok(created)
}

pub(super) struct Transaction {
    pub next: Registry,
    created: Vec<Created>,
}

impl Transaction {
    pub(super) fn new(current: &Registry) -> Self {
        Self {
            next: current.clone(),
            created: vec![],
        }
    }

    pub(super) fn index(&mut self, dir: &Path, root_id: &str, index: &Index) -> Result<(), Reason> {
        let root = self
            .next
            .roots
            .iter_mut()
            .find(|r| r.root_id == root_id)
            .ok_or(Reason::LocalMissing)?;
        let saved = SavedIndex {
            root_id: root_id.into(),
            entries: index.values().cloned().collect(),
        };
        let key = id()?;
        self.created.push(create(
            index_path(dir, &key),
            &encode(&saved, INDEX_LIMIT)?,
        )?);
        root.index_id = Some(key);
        Ok(())
    }

    pub(super) fn remove(&mut self, root_id: &str) -> Result<(), Reason> {
        let pos = self
            .next
            .roots
            .iter()
            .position(|r| r.root_id == root_id)
            .ok_or(Reason::LocalMissing)?;
        self.next.roots.remove(pos);
        Ok(())
    }

    pub(super) fn reauthorize(&mut self, at: usize, grant: Grant) -> bool {
        let root = &mut self.next.roots[at];
        // A single selection has an empty relative path. Its selected name
        // and parent chain are therefore part of the binding, too.
        let changed = grant.kind == super::desktop::Kind::Files
            && (grant.path.0.file_name() != root.grant.path.0.file_name()
                || grant.chain != root.grant.chain);
        if changed {
            root.index_id = None;
        }
        root.grant = Arc::new(grant);
        changed
    }

    /// Caller owns the library writer and the native storage lease.
    pub(super) fn publish(mut self, dir: &Path, current: &Registry) -> Result<Registry, Reason> {
        if self.next.archived && !self.next.roots.is_empty() {
            self.next.archive_acknowledged = true;
        }
        let expired = generations::publish(dir, current, &self.next)?;
        for created in &mut self.created {
            // The table now owns these files, not the staging transaction.
            created.1 = false;
        }
        for obsolete in expired {
            let path = index_path(dir, &obsolete);
            if regular_sidecar(&path).is_ok() {
                let _ = fs::remove_file(path);
            }
        }
        Ok(self.next)
    }
}
