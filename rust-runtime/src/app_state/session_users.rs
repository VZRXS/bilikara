// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Session names are presentation; stable singer IDs own ordering and edits.
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionUserEntry {
    pub id: String,
    pub name: String,
    pub join_order: u64,
    #[serde(default)]
    pub away: bool,
}

/// Who is away, by user ID, each with the songs that had a place of their own
/// when they left and, for each of those, the songs before it. In memory only:
/// after a start everybody counts as present.
pub(super) type Away = HashMap<String, Vec<(String, Vec<String>)>>;

// Keep the high-water mark even when the newest (or last) member leaves.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionJoinOrder {
    next: u64,
    by_id: HashMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SessionUserEdit {
    Rename {
        user_id: String,
        name: String,
    },
    Remove {
        user_ids: Vec<String>,
    },
    Reorder {
        user_ids: Vec<String>,
        before_user_id: Option<String>,
    },
    SetAway {
        user_id: String,
        away: bool,
    },
}

impl AppStateData {
    pub(super) fn sync_user_ids(
        &mut self,
        namespace: &[u8; IDENTITY_NAMESPACE_BYTES],
    ) -> Result<(), ExecuteError> {
        self.session_user_ids
            .retain(|name, _| self.session_users.contains(name));
        let order = &mut self.session_join_order;
        order
            .by_id
            .retain(|id, _| self.session_user_ids.values().any(|current| current == id));
        for name in &self.session_users {
            let id = self
                .session_user_ids
                .entry(name.clone())
                .or_insert_with(|| {
                    let mut hash = Sha256::new();
                    hash.update(namespace);
                    hash.update(self.session_generation.to_le_bytes());
                    hash.update(self.revision.to_le_bytes());
                    hash.update(name.as_bytes());
                    format!("{:x}", hash.finalize())
                });
            if !order.by_id.contains_key(id) {
                if order.next >= MAX_SAFE_JSON_INTEGER {
                    return Err(rejected(
                        "session_user_order_exhausted",
                        "本场加入序号已用尽",
                    ));
                }
                order.by_id.insert(id.clone(), order.next);
                order.next += 1;
            }
        }
        let active_ids: HashSet<&str> =
            self.session_user_ids.values().map(String::as_str).collect();
        self.away.retain(|id, _| active_ids.contains(id.as_str()));
        Ok(())
    }

    fn leave(&mut self, user_id: &str) {
        let placed = self
            .playlist
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item.queue_slot_type != "cycle"
                    && self.requester_user_ids.get(&item.id).map(String::as_str) == Some(user_id)
            })
            .map(|(index, item)| {
                let before = &self.playlist[..index];
                (
                    item.id.clone(),
                    before.iter().map(|item| item.id.clone()).collect(),
                )
            })
            .collect();
        self.away.insert(user_id.to_owned(), placed);
    }

    /// Whether the song waits until its singer is back: all that stood in the
    /// queue and every later ordinary request, but not what somebody has given
    /// a place since.
    pub(super) fn waits_for_singer(&self, item: &PlaylistItem) -> bool {
        self.requester_user_ids
            .get(&item.id)
            .and_then(|user| self.away.get(user))
            .is_some_and(|placed| {
                item.queue_slot_type == "cycle" || placed.iter().any(|(id, _)| *id == item.id)
            })
    }

    pub(super) fn placed_by_hand(&mut self, item_id: &str) {
        for placed in self.away.values_mut() {
            placed.retain(|(id, _)| id != item_id);
        }
    }

    /// Whether nobody is left once this user goes.
    #[cfg(feature = "native-host")]
    pub(super) fn last_to_leave(&self, user_id: &str) -> bool {
        !self.away.contains_key(user_id)
            && self
                .user_entries()
                .iter()
                .all(|user| user.away || user.id == user_id)
    }

    pub(super) fn user_name_for_id(&self, id: &str) -> Option<&str> {
        self.session_users
            .iter()
            .find(|name| {
                self.session_user_ids
                    .get(*name)
                    .is_some_and(|candidate| candidate == id)
            })
            .map(String::as_str)
    }

    pub(super) fn user_entries(&self) -> Vec<SessionUserEntry> {
        self.session_users
            .iter()
            .filter_map(|name| {
                let id = self.session_user_ids.get(name)?;
                let away = self.away.contains_key(id);
                Some(SessionUserEntry {
                    id: id.clone(),
                    name: name.clone(),
                    join_order: *self.session_join_order.by_id.get(id)?,
                    away,
                })
            })
            .collect()
    }

    pub(super) fn users_version(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(self.session_user_epoch.as_bytes());
        hash.update(self.session_generation.to_le_bytes());
        for user in self.user_entries() {
            hash.update(user.id.as_bytes());
            hash.update((user.name.len() as u64).to_le_bytes());
            hash.update(user.name.as_bytes());
        }
        format!("{:x}", hash.finalize())
    }

    // Legacy checkpoints acquire IDs once. Thereafter an item's association
    // survives a rename or a removal, even if its old name is reused.
    pub(super) fn restore_requester_ids(&mut self) {
        for item in self.current_item.iter().chain(self.playlist.iter()).chain(
            self.backup
                .iter()
                .flat_map(|backup| backup.current_item.iter().chain(backup.playlist.iter())),
        ) {
            if let Some(id) = self.session_user_ids.get(&item.requester_name) {
                self.requester_user_ids
                    .entry(item.id.clone())
                    .or_insert_with(|| id.clone());
            }
        }
    }

    pub(super) fn requester_order_key(&self, item: &PlaylistItem) -> String {
        self.requester_user_ids
            .get(&item.id)
            .cloned()
            .unwrap_or_else(|| {
                // Never make an unowned legacy record belong to a later namesake.
                format!(
                    "legacy:{}",
                    normalize_session_user_name(&item.requester_name)
                )
            })
    }

    pub(super) fn snapshot_item(&self, item: &PlaylistItem) -> PlaylistItem {
        let mut projected = item.clone();
        projected.requester_user_id = self
            .requester_user_ids
            .get(&item.id)
            .filter(|id| self.session_join_order.by_id.contains_key(*id))
            .cloned();
        projected
    }
}

pub(super) fn validate_user_ids(seed: &AppStateSeed) -> Result<(), ExecuteError> {
    let valid_id = |id: &str| id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit());
    let mut ids = HashSet::new();
    if seed
        .session_user_ids
        .iter()
        .any(|(name, id)| !seed.session_users.contains(name) || !valid_id(id) || !ids.insert(id))
        || seed.requester_user_ids.len() > (MAX_ITEMS + 1) * 2
        || seed
            .requester_user_ids
            .iter()
            .any(|(item, id)| !valid_string(item, MAX_ITEM_ID_BYTES, false) || !valid_id(id))
    {
        return Err(rejected(
            "invalid_initial_state",
            "invalid session user identities",
        ));
    }
    if let Some(order) = &seed.session_join_order {
        let mut seen = HashSet::new();
        if order.next > MAX_SAFE_JSON_INTEGER
            || order.by_id.len() != seed.session_users.len()
            || order
                .by_id
                .iter()
                .any(|(id, n)| !ids.contains(id) || *n >= order.next || !seen.insert(*n))
        {
            return Err(rejected(
                "invalid_initial_state",
                "invalid session join order",
            ));
        }
    }
    Ok(())
}

/// Rotating songs take their turns again. One with a place of its own goes
/// back behind those that were before it and still wait.
fn come_back(data: &mut AppStateData, user_id: &str) -> Result<(), ExecuteError> {
    let mut placed = data.away.remove(user_id).unwrap_or_default();
    placed.retain(|(id, _)| data.playlist.iter().any(|item| item.id == *id));
    let (mut returning, others) = std::mem::take(&mut data.playlist)
        .into_iter()
        .partition::<Vec<_>, _>(|item| placed.iter().any(|(id, _)| *id == item.id));
    data.playlist = others;
    rebuild_playlist_order(data, None)?;
    for (id, before) in placed {
        let index = data
            .playlist
            .iter()
            .rposition(|item| before.contains(&item.id) && !data.waits_for_singer(item))
            .map_or(0, |index| index + 1);
        let item = returning.iter().position(|item| item.id == id);
        let item = returning.swap_remove(item.expect("partitioned above"));
        data.playlist.insert(index, item);
    }
    Ok(())
}

pub(super) fn apply_edit(
    data: &mut AppStateData,
    expected_version: &str,
    edit: SessionUserEdit,
) -> Result<MutationResult, ExecuteError> {
    if expected_version != data.users_version() {
        return Err(rejected("session_users_changed", "用户列表已更新，请重试"));
    }
    match edit {
        SessionUserEdit::Rename { user_id, name } => {
            let current = data
                .user_name_for_id(&user_id)
                .ok_or_else(|| rejected("session_user_not_found", "用户已移除"))?
                .to_owned();
            rename(data, &current, &name)
        }
        SessionUserEdit::Remove { user_ids } => {
            validate_selection(data, &user_ids)?;
            let removed_names: Vec<_> = data
                .session_users
                .iter()
                .filter(|name| user_ids.contains(&data.session_user_ids[*name]))
                .cloned()
                .collect();
            data.session_users
                .retain(|name| !user_ids.contains(&data.session_user_ids[name]));
            data.session_user_ids
                .retain(|name, _| data.session_users.contains(name));
            data.away.retain(|id, _| !user_ids.contains(id));
            rebuild_playlist_order(data, None)?;
            Ok(MutationResult::changed(
                json!({"changed":true,"removed_names":removed_names}),
                true,
            ))
        }
        SessionUserEdit::SetAway { user_id, away } => {
            if data.user_name_for_id(&user_id).is_none() {
                return Err(rejected("session_user_not_found", "用户已移除"));
            }
            if data.away.contains_key(&user_id) == away {
                return Ok(MutationResult::unchanged(
                    json!({"changed": false, "user_id": user_id, "away": away}),
                ));
            }
            if away {
                data.leave(&user_id);
                rebuild_playlist_order(data, None)?;
            } else {
                come_back(data, &user_id)?;
            }
            Ok(MutationResult::changed(
                json!({"changed": true, "user_id": user_id, "away": away}),
                true,
            ))
        }
        SessionUserEdit::Reorder {
            user_ids,
            before_user_id,
        } => {
            validate_selection(data, &user_ids)?;
            if before_user_id
                .as_ref()
                .is_some_and(|id| user_ids.contains(id) || data.user_name_for_id(id).is_none())
            {
                return Err(rejected("invalid_session_user", "调整位置的目标无效"));
            }
            let original = data.session_users.clone();
            let (selected, mut remaining): (Vec<_>, Vec<_>) = original
                .iter()
                .cloned()
                .partition(|name| user_ids.contains(&data.session_user_ids[name]));
            let index = before_user_id
                .as_ref()
                .and_then(|id| {
                    remaining
                        .iter()
                        .position(|name| &data.session_user_ids[name] == id)
                })
                .unwrap_or(remaining.len());
            remaining.splice(index..index, selected);
            if remaining == original {
                return Ok(MutationResult::unchanged(mutation_value(false)));
            }
            data.session_users = remaining;
            rebuild_playlist_order(data, None)?;
            Ok(MutationResult::changed(mutation_value(true), true))
        }
    }
}

fn validate_selection(data: &AppStateData, ids: &[String]) -> Result<(), ExecuteError> {
    let unique: HashSet<_> = ids.iter().collect();
    if ids.is_empty()
        || ids.len() > MAX_SESSION_USERS
        || unique.len() != ids.len()
        || ids.iter().any(|id| data.user_name_for_id(id).is_none())
    {
        return Err(rejected(
            "session_user_not_found",
            "所选用户已移除，请重新选择",
        ));
    }
    Ok(())
}

pub(super) fn rename(
    data: &mut AppStateData,
    current_name: &str,
    new_name: &str,
) -> Result<MutationResult, ExecuteError> {
    let current = normalize_session_user_name(current_name);
    let renamed = normalize_session_user_name(new_name);
    let index = data
        .session_users
        .iter()
        .position(|user| user == &current)
        .ok_or_else(|| rejected("session_user_not_found", "session user does not exist"))?;
    if renamed.is_empty() {
        return Err(rejected(
            "invalid_session_user",
            "user name cannot be empty",
        ));
    }
    if renamed != current && data.session_users.contains(&renamed) {
        return Err(rejected("duplicate_session_user", "该用户已存在"));
    }
    if renamed == current {
        return Ok(MutationResult::unchanged(json!({"name":renamed})));
    }
    let id = data
        .session_user_ids
        .remove(&current)
        .ok_or_else(|| rejected("session_user_not_found", "session user identity is missing"))?;
    data.session_users[index] = renamed.clone();
    data.session_user_ids.insert(renamed.clone(), id.clone());
    for name in data.remote_identities.values_mut() {
        if name == &current {
            name.clone_from(&renamed);
        }
    }
    if let Some(config) = data
        .gatcha_pool_preferences
        .remove(&format!("user:{current}"))
    {
        data.gatcha_pool_preferences
            .insert(format!("user:{renamed}"), config);
    }
    // A requester label is an immutable request-time record. No queue rebuild
    // is needed: grouping follows IDs, and renaming preserves roster order.
    Ok(MutationResult::changed(
        json!({"name":renamed, "user_id":id, "previous_name":current}),
        true,
    ))
}
