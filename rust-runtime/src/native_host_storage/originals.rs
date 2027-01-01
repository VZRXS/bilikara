// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A registered video or folder can be moved onto one of our scratch names
//! while the Host is closed. Recovery runs under the storage lock before the
//! library is loaded, so ask about each exact target before removing or
//! truncating it. A private table that cannot be read never stops the Host:
//! what cannot be checked is kept.
use super::*;

pub(super) const MANIFEST_PENDING: &str = "host-state.pending";
pub(super) const RECORD_PENDING: &str = "record.pending";

/// Whether this target is or contains a registered original. None if that
/// cannot be told. A missing target needs no private table at all.
pub(super) fn original_at(directory: &Path, target: &Path) -> Option<bool> {
    if matches!(fs::symlink_metadata(target), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        return Some(false);
    }
    #[cfg(feature = "native-host")]
    {
        use crate::native_host::local_video::{
            Reason,
            protection::{Operation, check_path},
        };
        match check_path(directory, target, Operation::Tree) {
            Ok(()) => Some(false),
            Err(Reason::Overlap) => Some(true),
            Err(_) => None,
        }
    }
    #[cfg(not(feature = "native-host"))]
    {
        let _ = directory;
        Some(false)
    }
}

pub(super) fn disposable(directory: &Path, target: &Path) -> bool {
    original_at(directory, target) == Some(false)
}

impl NativeHostStorage {
    /// Both names are truncated by every save, not only cleared at the start.
    /// Decide once, before the first use.
    pub(super) fn hold_occupied_pending(&mut self) {
        let records = self.directory.join("host-records");
        self.held_pending = [
            (MANIFEST_PENDING, self.directory.join(MANIFEST_PENDING)),
            (RECORD_PENDING, records.join(RECORD_PENDING)),
        ]
        .into_iter()
        .filter(|(_, path)| !disposable(&self.directory, path))
        .map(|(name, _)| name)
        .collect();
        #[cfg(any(test, feature = "native-host"))]
        if !self.held_pending.is_empty() && !self.integrity.cleanup_deferred.replace(true) {
            eprintln!("[native-storage] occupied pending name kept; using another");
        }
    }

    /// The scratch file for a write in this directory.
    pub(super) fn pending_file(
        &self,
        directory: &Path,
        name: &'static str,
    ) -> Result<PathBuf, NativeStorageError> {
        if !self.held_pending.contains(&name) {
            return Ok(directory.join(name));
        }
        let nonce = crate::app_state::user_sync::id().ok_or_else(|| {
            NativeStorageError::io("Name pending file", io::ErrorKind::Other.into())
        })?;
        Ok(directory.join(format!(".{nonce}.{name}")))
    }
}

#[cfg(all(test, feature = "native-host"))]
mod tests;
