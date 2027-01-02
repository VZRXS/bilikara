// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

impl NativeHostStorage {
    pub(crate) fn local_backup_check(&self) -> Option<LocalBackupCheck> {
        self.stored_version
            .is_some_and(has_local_records)
            .then(|| LocalBackupCheck(self.copies()))
    }
}

impl LocalBackupCheck {
    /// An empty or unreadable inventory cannot establish a rollback point.
    /// Report a damaged owned copy even if a second copy still verifies.
    pub(crate) fn verified(self) -> bool {
        let parent = self.0;
        local_copies(&parent).is_ok_and(|copies| {
            !copies.is_empty() && copies.iter().all(|copy| copy.intact(&parent))
        })
    }
}
