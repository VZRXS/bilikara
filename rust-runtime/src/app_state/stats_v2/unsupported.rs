// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! An upgraded library at a service that is not known to take its records.
//! Nothing of v2 is sent there. The songs wait here for a service that is.
use super::*;

impl AppState {
    pub(crate) fn stats_unsupported(&self) -> bool {
        self.stats_v2_store().is_some()
            && !self.stats_enabled()
            && self.sync_store().is_ok_and(|s| !s.root.is_empty())
    }
    /// For the pages of the Host itself: the reason, and what switching sync
    /// off would drop.
    pub(in crate::app_state) fn project_unsupported(&self, value: &mut Value) {
        if !self.stats_unsupported() {
            return;
        }
        value["stats_v2_status"] = json!("unsupported");
        let account = self
            .sync_store()
            .ok()
            .and_then(|s| s.active.as_ref())
            .and_then(|uid| self.stats_v2_store()?.accounts.get(uid));
        if let (Some(count), Some(a)) = (value.get_mut("unsent_songs"), account) {
            *count = json!(count.as_u64().unwrap_or_default() + a.unsent().count() as u64);
        }
    }
}
