// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Cover inputs belong to one authorized binding. A hard link can share video
//! facts, but never another grant's permission to look up a neighboring image.
mod image;
mod store;
pub(super) use store::{DIRECTORY, Store, read};

use super::{
    Reason,
    desktop::{Grant, Kind, Locator, Version},
    id,
    probe::{Probe, ProbeResult},
    source::Source,
    storage::Entry,
};
use bilikara_rust::local_library::MAX_VIDEOS;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    io::Read,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_JPEG: usize = 24 << 10;
const ALGORITHM: u8 = 1;

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stored {
    pub id: String,
    digest: [u8; 32],
    // Only a relocated store needs a new namespace. Omit it on existing
    // records so loading a pre-move index preserves its exact checksum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
}

impl Stored {
    fn valid(&self) -> bool {
        super::valid_id(&self.id) && self.scope.as_deref().is_none_or(super::valid_id)
    }

    fn stem(&self) -> String {
        match &self.scope {
            Some(scope) => format!("{scope}.{}", self.id),
            None => self.id.clone(),
        }
    }

    fn new(jpeg: &[u8], scope: Option<String>) -> Option<Self> {
        Self::for_id(id().ok()?, jpeg, scope)
    }

    fn for_id(id: String, jpeg: &[u8], scope: Option<String>) -> Option<Self> {
        if jpeg.len() > MAX_JPEG
            || !jpeg.starts_with(&[0xff, 0xd8])
            || !jpeg.ends_with(&[0xff, 0xd9])
        {
            return None;
        }
        let mut key = Self {
            id,
            digest: [0; 32],
            scope,
        };
        key.digest = checksum(&key.stem(), jpeg);
        Some(key)
    }
}

#[derive(Default)]
pub(super) struct Inventory {
    images: HashSet<Stored>,
    scope: Option<String>,
}

fn checksum(id: &str, jpeg: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"local-video-cover-v1")
        .chain_update(id)
        .chain_update(jpeg)
        .finalize()
        .into()
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    algorithm: u8,
    sides: [Option<Version>; 2],
    // None records a completed negative result for this precise input.
    image: Option<Stored>,
    // A fallback image may be shown while a higher-priority sidecar is
    // temporarily unreadable. A later scan must still retry that sidecar.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retry: bool,
    // This proof is private to the writer. It never authorizes a read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
}

impl Record {
    pub(super) fn retry_sidecar(&self) -> bool {
        self.retry
    }

    pub(super) fn image(&self) -> Option<&Stored> {
        self.image.as_ref().filter(|_| self.algorithm == ALGORITHM)
    }

    pub(super) fn valid(&self) -> bool {
        self.image.as_ref().is_none_or(Stored::valid)
            && self
                .owner
                .as_deref()
                .is_none_or(|id| self.image.is_some() && super::valid_id(id))
    }
}

// Keep exact native stems and extension spelling. Never convert a display
// title back to a path or open unrelated pictures in a photo-heavy directory.
// A document is opened by its own ID, never by a changed extension.
type Name = (OsString, Option<String>);

#[derive(Default)]
pub(super) struct Pictures {
    names: HashMap<PathBuf, [Option<Name>; 2]>,
    restricted: bool,
    pub overflow: bool,
}

impl Pictures {
    pub(super) fn observe(&mut self, path: PathBuf, document: Option<String>) {
        let Some(ext) = path.extension() else { return };
        let i = usize::from(ext.eq_ignore_ascii_case("png"));
        let stem = path.with_extension("");
        if self.names.len() >= 2 * MAX_VIDEOS && !self.names.contains_key(&stem) {
            self.overflow = true;
            return;
        }
        let pair = if self.restricted {
            let Some(pair) = self.names.get_mut(&stem) else {
                return;
            };
            pair
        } else {
            self.names.entry(stem).or_default()
        };
        if pair[i].as_ref().is_none_or(|(old, _)| ext < old) {
            pair[i] = Some((ext.to_owned(), document));
        }
    }

    pub(super) fn restrict(&mut self, seen: &HashSet<super::desktop::NativePath>) {
        self.names = seen
            .iter()
            .map(|key| (key.0.with_extension(""), [None, None]))
            .collect();
        self.restricted = true;
        self.overflow = false;
    }

    pub(super) fn inputs(&self, grant: &Grant, entry: &Entry) -> Inputs {
        let locator = &entry.locator;
        let mut inputs = Inputs::default();
        if grant.kind != Kind::Tree {
            return inputs;
        }
        if let Some(pair) = self.names.get(&locator.relative.0.with_extension("")) {
            for (i, extension) in pair.iter().enumerate() {
                let Some((ext, document)) = extension else {
                    continue;
                };
                let mut source = locator.clone();
                source.relative.0.set_extension(ext);
                source.document.clone_from(document);
                inputs.sources[i] = Some(source);
            }
        }
        inputs
    }
}

#[derive(Clone, Default)]
pub(super) struct Inputs {
    sources: [Option<Locator>; 2],
    sides: [Option<Version>; 2],
    pub side_only: bool,
}

pub(super) struct Picture {
    key: Stored,
    jpeg: Vec<u8>,
}

impl Inputs {
    // Stat neighbors only on the bounded file worker. Listing their names
    // alone cannot distinguish a cache hit from a transient open failure.
    pub(super) fn observe(&self, grant: &Grant) -> Self {
        let mut result = self.clone();
        for (i, source) in self.sources.iter().enumerate() {
            if let Some(path) = source {
                result.sides[i] = grant
                    .open(path)
                    .and_then(|file| grant.live_version(&file))
                    .ok();
            }
        }
        result
    }

    pub(super) fn current(&self, entry: &Entry, stored: &Inventory) -> bool {
        entry.cover.as_ref().is_some_and(|old| {
            old.algorithm == ALGORITHM
                && !old.retry
                && old.sides == self.sides
                && self
                    .sources
                    .iter()
                    .zip(self.sides)
                    .all(|(path, version)| path.is_none() || version.is_some())
                && self.sides.iter().flatten().all(|v| v.reusable())
                && old
                    .image
                    .as_ref()
                    .is_none_or(|image| stored.images.contains(image))
        })
    }

    fn side(
        &self,
        grant: &Grant,
        i: usize,
        adapter: &dyn Probe,
        cancel: &AtomicBool,
        decode: impl FnOnce(&[u8], bool, &AtomicBool) -> Option<Vec<u8>>,
    ) -> Result<Option<Vec<u8>>, Reason> {
        let Some(source) = self.sources[i].as_ref() else {
            return Ok(None);
        };
        let version = self.sides[i].ok_or(Reason::ReadFailed)?;
        if !(1..=image::MAX_INPUT).contains(&version.size) || cancel.load(Ordering::Acquire) {
            return Ok(None);
        }
        let file = grant.open(source)?;
        if grant.live_version(&file)? != version {
            return Err(Reason::Writing);
        }
        let mut bytes = vec![0; version.size as usize];
        let mut offset = 0;
        while offset < bytes.len() {
            if cancel.load(Ordering::Acquire) {
                return Ok(None);
            }
            let end = bytes.len().min(offset + 64 * 1024);
            let read = {
                #[cfg(windows)]
                let _read = super::readers::source_io()?;
                (&*file).read(&mut bytes[offset..end])
            };
            match read {
                Ok(0) => return Err(Reason::Writing),
                Ok(n) => {
                    offset += n;
                    adapter.sidecar_read(n);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Reason::read(error)),
            }
        }
        let jpeg = decode(&bytes, i == 0, cancel);
        if cancel.load(Ordering::Acquire) {
            return Err(Reason::SourceChanged);
        }
        if grant.live_version(&file)? != version
            || grant.live_version(&grant.open(source)?)? != version
        {
            return Err(Reason::Writing);
        }
        Ok(jpeg)
    }

    pub(super) fn make(
        &self,
        work: &super::scan::Work,
        adapter: &dyn Probe,
        video: &Source,
        result: ProbeResult,
    ) -> (Option<Record>, Option<Picture>, Option<Reason>) {
        let mut failure = None;
        let cancel = &*work.interrupt;
        let mut retry = false;
        let mut jpeg =
            (0..2).find_map(
                |i| match self.side(&work.grant, i, adapter, cancel, image::shrink) {
                    Ok(image) => image,
                    Err(_) => {
                        retry = true;
                        None
                    }
                },
            );
        if cancel.load(Ordering::Acquire) {
            return (None, None, None);
        }
        if !self.side_only
            && jpeg.is_none()
            && let Some(track) = result.video()
        {
            jpeg = match adapter.thumbnail(video, video.offset(), video.length(), track, cancel) {
                Ok(image) => image,
                Err(reason) => {
                    // Only a final verdict may become a negative cache hit.
                    if reason.temporary_read() || reason == Reason::MissingComponent {
                        return (None, None, Some(reason));
                    }
                    failure = Some(reason);
                    None
                }
            };
        }
        let picture = if let Some(jpeg) = jpeg {
            let Some(key) = Stored::new(&jpeg, work.stored.scope.clone()) else {
                return (None, None, Some(Reason::BackendFailure));
            };
            Some(Picture { key, jpeg })
        } else {
            None
        };
        let image = picture.as_ref().map(|p| p.key.clone());
        (
            Some(Record {
                algorithm: ALGORITHM,
                sides: self.sides,
                image,
                retry,
                owner: None,
            }),
            picture,
            failure,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_host::local_video::desktop::NativePath;
    use std::fs;

    #[test]
    fn sidecar_must_still_match_its_open_handle_and_name_after_decode() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(id().unwrap());
        fs::create_dir(&dir).unwrap();
        let grant = Grant::trial(Kind::Tree, NativePath(dir.clone())).unwrap();
        let path = dir.join("one.jpg");
        let source = Locator {
            relative: NativePath("one.jpg".into()),
            parents: Vec::new(),
            document: None,
        };
        let cancel = AtomicBool::new(false);
        for replace in [false, true] {
            fs::write(&path, b"picture").unwrap();
            let version = grant.open(&source).unwrap().version().unwrap();
            let inputs = Inputs {
                sources: [Some(source.clone()), None],
                sides: [Some(version), None],
                side_only: false,
            };
            let result = inputs.side(
                &grant,
                0,
                &super::super::probe::PendingProbe,
                &cancel,
                |bytes, _, _| {
                    assert_eq!(bytes, b"picture");
                    if replace {
                        fs::rename(&path, dir.join("previous.jpg")).unwrap();
                    }
                    fs::write(&path, b"new picture").unwrap();
                    Some(vec![1, 2, 3])
                },
            );
            assert!(matches!(result, Err(Reason::Writing)));
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
