// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Grant resolution stays inside the private index. Cache jobs only carry
//! the public file ID and a version, never a locator or the original name.
use super::{
    Library, Reason,
    desktop::{Grant, Version},
    source::Source,
    storage::Entry,
};
use crate::PlaylistItem;
use std::{
    fs::File,
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Revision(Version);
#[cfg(test)]
impl Revision {
    pub(crate) fn of(file: &File) -> Self {
        Self(Version::of(file).unwrap())
    }
}

pub(crate) fn single_file(file: &File) -> bool {
    file.metadata()
        .is_ok_and(|meta| meta.is_file() && !super::protection::redirect(&meta))
        && super::desktop::multiple_links(file) == Ok(false)
}

impl std::fmt::Debug for Revision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Revision")
    }
}

pub(crate) struct Input {
    grant: Arc<Grant>,
    entry: Arc<Entry>,
    pub(crate) revoked: Arc<AtomicBool>,
}

impl Library {
    #[cfg(test)]
    pub(crate) fn test_library(data: &std::path::Path) -> Self {
        Library::load(data).unwrap()
    }
    #[cfg(test)]
    pub(crate) fn first_test_input(&self) -> Input {
        self.test_input(0)
    }

    #[cfg(test)]
    pub(crate) fn test_input(&self, index: usize) -> Input {
        let (root, slot) = self.roots().nth(index).unwrap();
        Input {
            grant: root.grant.clone(),
            entry: slot.index.values().next().unwrap().clone(),
            revoked: slot.revoked.clone(),
        }
    }
    #[cfg(test)]
    pub(crate) fn test_remove_grant(&mut self, dir: &std::path::Path, index: usize) {
        self.remove(dir, &self.ids()[index]).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn test_set_lan(&mut self, dir: &std::path::Path, enabled: bool) {
        self.set_allow_lan(dir, enabled).unwrap();
    }

    pub(crate) fn lan_enabled(&self) -> bool {
        self.registry.allow_lan && !self.damaged
    }

    pub(crate) fn has_sources(&self) -> bool {
        !self.registry.roots.is_empty()
    }

    /// As with search, prefer a readable binding, then the earliest grant
    /// and the first native relative name. Keep a blocked binding so that
    /// a temporary failure cannot make a known selection disappear.
    fn binding(&self, file_id: &str) -> Option<(Input, Option<Reason>)> {
        let mut blocked = None;
        for (root, slot) in self.roots() {
            let issue = slot.blocking_issue();
            let Some((entry, failure)) = slot
                .index
                .values()
                .filter(|entry| entry.file_id == file_id)
                .map(|entry| (entry, entry.state(issue).1))
                .min_by_key(|&(entry, failure)| (failure.is_some(), &entry.locator.relative))
            else {
                continue;
            };
            // A private file is probed only for a frame. A failed thumbnail
            // read cannot veto a new cache open with its own version checks.
            let (entry, failure) = if root.private && issue != Some(Reason::Overlap) {
                (
                    Arc::new(entry.revised(super::probe::ProbeResult::Checking, None)),
                    None,
                )
            } else {
                (entry.clone(), failure)
            };
            let input = Input {
                grant: root.grant.clone(),
                entry,
                revoked: slot.revoked.clone(),
            };
            if failure.is_none() {
                return Some((input, None));
            }
            blocked.get_or_insert((input, failure));
        }
        blocked
    }

    /// Cache jobs must still pass the full read and version checks.
    pub(crate) fn input(&self, file_id: &str) -> Result<Input, Reason> {
        if self.damaged {
            return Err(Reason::Damaged);
        }
        match self.binding(file_id) {
            None => Err(Reason::LocalMissing),
            Some((_, Some(reason))) => Err(reason),
            Some((input, None)) => Ok(input),
        }
    }

    /// Admission returns metadata only. It cannot lend an unavailable input
    /// to the cache worker or bypass its authorization.
    pub(super) fn selection(&self, file_id: &str) -> Result<PlaylistItem, super::ApiError> {
        if self.damaged {
            return Err(Reason::Damaged.into());
        }
        let Some((input, _)) = self.binding(file_id) else {
            return Err(super::ApiError::new(404, "not_found", "not_found"));
        };
        match input.entry.result.unplayable() {
            true => Err(super::ApiError::new(422, "unsupported", "unsupported")),
            false => Ok(input.item()?),
        }
    }

    pub(crate) fn verified_input(
        &self,
        file_id: &str,
        revision: Revision,
    ) -> Result<Input, Reason> {
        let input = self.input(file_id).map_err(|e| match e {
            Reason::LocalMissing => Reason::PermissionLost,
            other => other,
        })?;
        if input.revision() != revision {
            return Err(Reason::SourceChanged);
        }
        Ok(input)
    }
}

impl Input {
    pub(crate) fn revision(&self) -> Revision {
        Revision(self.entry.version)
    }

    pub(crate) fn item(&self) -> Result<PlaylistItem, Reason> {
        let display = self.entry.text(&self.grant);
        let mut item = PlaylistItem::registered_local(
            &self.entry.file_id,
            &display.stem,
            &display.artist,
            self.entry.state(None).2,
        )
        .map_err(|_| Reason::BackendFailure)?;
        item.local_size = Some(self.length());
        Ok(item)
    }

    pub(crate) fn open(&self) -> Result<Source, Reason> {
        let file = self.grant.open(&self.entry.locator)?;
        self.check(&file)?;
        Ok(file)
    }

    pub(crate) fn length(&self) -> u64 {
        self.entry.version.size
    }

    fn check(&self, file: &Source) -> Result<(), Reason> {
        if self.grant.live_version(file)? != self.entry.version {
            return Err(Reason::SourceChanged);
        }
        if self.length() == 0 {
            return Err(Reason::Damaged);
        }
        Ok(())
    }

    /// Check both the borrowed handle and a fresh walk of the grant. An
    /// unlinked handle can still read the old bytes after a replacement.
    pub(crate) fn recheck(&self, file: &Source) -> Result<(), Reason> {
        self.check(file)?;
        self.open().map(|_| ()).map_err(|e| match e {
            Reason::LocalMissing => Reason::SourceChanged,
            other => other,
        })
    }
}
