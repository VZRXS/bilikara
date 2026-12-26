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
    pub(crate) fn sync_change<T>(
        &mut self,
        f: impl FnOnce(&mut Store) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let mut next = self
            .data
            .clone()
            .ok_or_else(|| ApiError::invalid("Host not ready"))?;
        let result = f(&mut next.user_sync)?;
        if !next.user_sync.durable_eq(self.sync_store()?) {
            self.persist_native(&next)
                .map_err(|_| ApiError::new(503, "user_sync_save_failed", "账号同步保存失败"))?;
        }
        self.note_account_records(&next);
        self.data = Some(next);
        self.native_session.revision += 1;
        Ok(result)
    }
    pub(crate) fn sync_bind(
        &mut self,
        singer_id: &str,
        version: &str,
        member: Option<&str>,
        now: u64,
    ) -> Result<(), ApiError> {
        let mut next = self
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
        let singer = next
            .user_sync
            .account_mut()
            .and_then(|a| a.view.singers.iter().find(|s| s.singer_id == singer_id))
            .cloned()
            .ok_or_else(|| ApiError::invalid("Unknown singer"))?;
        let room_name = normalize_session_user_name(&singer.display_name);
        let id = if let Some(id) = member {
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
        };
        let a = next.user_sync.account_mut().unwrap();
        if a.bindings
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
        self.note_account_records(&next);
        self.data = Some(next);
        self.native_session.revision += 1;
        Ok(())
    }
}
