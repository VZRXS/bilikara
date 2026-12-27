// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::ApiError;
use user_sync::{Rows, Store};

impl AppState {
    pub(crate) fn sync_store(&self) -> Result<&Store, ApiError> {
        self.data
            .as_ref()
            .map(|d| &d.user_sync)
            .ok_or_else(|| ApiError::invalid("Host not ready"))
    }
    /// Whether a room member with this id is present (previous-name choices).
    pub(crate) fn sync_member_present(&self, member: &str) -> bool {
        self.data
            .as_ref()
            .is_some_and(|data| data.user_name_for_id(member).is_some())
    }
    pub(crate) fn sync_runtime(&mut self) -> Result<&mut Store, ApiError> {
        self.data
            .as_mut()
            .map(|d| &mut d.user_sync)
            .ok_or_else(|| ApiError::invalid("Host not ready"))
    }
    // Login credentials have already changed. A failed checkpoint must not
    // leave a usable permission or let a later login claim the old play.
    pub(crate) fn fence_sync_identity(&mut self, incoming: Option<&str>) -> Result<(), ApiError> {
        let data = self
            .data
            .as_mut()
            .ok_or_else(|| ApiError::invalid("Host not ready"))?;
        if (incoming.is_none() || data.user_sync.active.as_deref() != incoming)
            && let Some(stats) = &mut data.stats_v2
        {
            stats.reset_sharing();
        }
        data.user_sync.active = None;
        data.user_sync.status = "conflict".into();
        Ok(())
    }
    pub(crate) fn sync_change<T>(
        &mut self,
        f: impl FnOnce(&mut Store) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let mut next = self
            .data
            .clone()
            .ok_or_else(|| ApiError::invalid("Host not ready"))?;
        let open = next.user_sync.pending_target().map(str::to_owned);
        let result = f(&mut next.user_sync)?;
        if let Some(stats) = &mut next.stats_v2 {
            stats.sync_identity(&next.user_sync);
            if let Some(id) = open {
                stats.v1_settled(&next.user_sync, &id);
            }
        }
        // Names of v1 that could not follow the statistics may be able to now.
        let names = self.stats_enabled() && next.stats_follow_names();
        if !next.user_sync.durable_eq(self.sync_store()?)
            || next.stats_v2.as_ref() != self.stats_v2_store()
        {
            self.persist_native(&next)
                .map_err(|_| ApiError::new(503, "user_sync_save_failed", "账号同步保存失败"))?;
        }
        self.observe_stats(&next);
        self.data = Some(next);
        self.native_session.revision += 1;
        if names {
            self.stats_keep_names();
        }
        Ok(result)
    }
    /// The state to bind a member in, if the page has seen its members.
    pub(super) fn bind_checked(&self, version: &str) -> Result<AppStateData, ApiError> {
        let next = self
            .data
            .clone()
            .ok_or_else(|| ApiError::invalid("Host not ready"))?;
        if !next.user_sync.enabled()
            || next.native_session_choice_pending
            || next.users_version() != version
        {
            return Err(ApiError::new(
                409,
                "session_users_changed",
                "请刷新本场用户",
            ));
        }
        Ok(next)
    }
    /// The chosen member, or a new one of this name.
    pub(super) fn bind_member(
        &self,
        next: &mut AppStateData,
        name: &str,
        member: Option<&str>,
    ) -> Result<String, ApiError> {
        let room_name = normalize_session_user_name(name);
        Ok(if let Some(id) = member {
            if next.user_name_for_id(id).is_none() {
                return Err(ApiError::invalid("Unknown room member"));
            }
            id.to_owned()
        } else {
            if next.session_users.contains(&room_name)
                || next.session_users.len() >= MAX_SESSION_USERS
            {
                return Err(ApiError::new(
                    409,
                    "select_member",
                    "请选择已有成员或先改名",
                ));
            }
            next.session_users.push(room_name.clone());
            let ns = self
                .identity_namespace
                .as_ref()
                .map_err(|_| ApiError::invalid("Identity unavailable"))?;
            next.sync_user_ids(ns)
                .map_err(|_| ApiError::invalid("本场加入序号已用尽"))?;
            next.session_user_ids[&room_name].clone()
        })
    }
    pub(crate) fn sync_bind(
        &mut self,
        singer_id: &str,
        version: &str,
        member: Option<&str>,
        now: u64,
    ) -> Result<(), ApiError> {
        let mut next = self.bind_checked(version)?;
        let singer = next
            .user_sync
            .account_mut()
            .and_then(|a| a.view.singers.iter().find(|s| s.singer_id == singer_id))
            .cloned()
            .ok_or_else(|| ApiError::invalid("Unknown singer"))?;
        let id = self.bind_member(&mut next, &singer.display_name, member)?;
        // A singer whom v1 does not have is known to the statistics only.
        let other = self.stats_enabled()
            && next
                .stats_v2
                .as_ref()
                .zip(next.user_sync.active.as_ref())
                .and_then(|(s, uid)| s.accounts.get(uid))
                .is_some_and(|a| a.sings_as_other(&id, &singer.display_name));
        let a = next.user_sync.account_mut().unwrap();
        if other
            || a.bindings
                .get(&id)
                .is_some_and(|profile| profile != singer_id)
        {
            return Err(ApiError::new(409, "already_bound", "成员已绑定其他档案"));
        }
        a.bindings.insert(id, singer_id.to_owned());
        let mut s = singer;
        s.last_used_at = s.last_used_at.max(now);
        a.record(Rows {
            singers: vec![s],
            ..Rows::default()
        });
        next.revision += 1;
        self.persist_native(&next)
            .map_err(|_| ApiError::new(503, "user_sync_save_failed", "账号同步保存失败"))?;
        self.data = Some(next);
        self.native_session.revision += 1;
        Ok(())
    }
}
