// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The names people used before: those of v1, which holds 30, and everyone the
//! account statistics know. v1 alone answers without admission.
use super::*;
use crate::native_host::ApiError;
use std::cmp::Reverse;
use user_sync::{Singer, past_name_key};

pub(crate) struct PastName<'a> {
    pub name: &'a str,
    /// The v1 record of this name, if there is one.
    pub singer: Option<&'a Singer>,
    /// The member of the room who already has this name.
    pub member: Option<&'a str>,
    last_used: u64,
}

impl Account {
    /// Names that v1 still has, although their singer is being deleted or has
    /// another name by now. `None` while the whole account is being deleted.
    fn retired(&self) -> Option<BTreeSet<String>> {
        let mut names = self.deleted_names()?;
        let old = self.delivery.old_names.values();
        names.extend(old.flat_map(|o| o.left.clone()));
        Some(names)
    }
    /// The names whose v1 records go with the unfinished deletions. `None` for
    /// all of them.
    fn deleted_names(&self) -> Option<BTreeSet<String>> {
        let d = &self.delivery;
        if d.clearing() {
            return None;
        }
        let erase = d.erase.iter().map(|e| (&e.key, &e.name, &e.old_names));
        let queue = d.queue.iter().map(|w| (&w.key, &w.name, &w.old_names));
        let confirmed: Vec<_> = erase.chain(queue).collect();
        let sure = confirmed.iter().filter_map(|(id, name, _)| {
            let id: &Option<String> = id;
            id.as_ref().zip(name.as_ref())
        });
        let current = sure.map(|(id, n)| (id, past_name_key(n)));
        let current = current.filter(|(id, n)| !self.claimed(n, id));
        let mut names: BTreeSet<_> = current.map(|(_, n)| n).collect();
        if let Some(legacy) = &d.legacy {
            names.extend(legacy.names.clone()?);
        }
        for (id, _, old) in confirmed {
            let id = id.as_deref().unwrap_or_default();
            names.extend(old.iter().filter(|n| self.owns(id, n)).cloned());
        }
        Some(names)
    }
    /// Whether an unfinished deletion takes the older records of this name.
    /// Whoever has the name and stays is still to be listed.
    pub(super) fn going(&self) -> impl Fn(&str) -> bool {
        let names = self.deleted_names();
        let stay = self.staying().map(|(_, p)| past_name_key(&p.display_name));
        let stay: BTreeSet<_> = stay.collect();
        move |name| {
            let name = past_name_key(name);
            names.as_ref().is_none_or(|n| n.contains(&name)) && !stay.contains(&name)
        }
    }
    /// The singers to choose from, the last one to sing first.
    fn choices(&self) -> Vec<(&String, &Profile)> {
        let mut list: Vec<_> = self.staying().collect();
        list.sort_by_key(|(id, p)| Reverse((p.last_used_ms, *id)));
        list
    }
}

/// Each name once, the last used first.
fn merge<'a>(
    data: &'a AppStateData,
    v1: Option<&'a user_sync::Account>,
    stats: Option<&'a Account>,
) -> Vec<PastName<'a>> {
    let retired = stats.map_or_else(|| Some(BTreeSet::new()), Account::retired);
    let retired = |name: &String| retired.as_ref().is_none_or(|names| names.contains(name));
    let member = |bindings: &'a BTreeMap<String, String>, who: &str| {
        let mut members = bindings.iter().filter(|(_, id)| *id == who);
        members.find_map(|(m, _)| data.user_name_for_id(m).map(|_| m.as_str()))
    };
    let mut names = BTreeMap::<String, PastName>::new();
    let of_v1 = v1
        .into_iter()
        .flat_map(|a| a.view.singers.iter().map(move |s| (a, s)));
    let mut older: Vec<_> = of_v1.collect();
    older.sort_by(|(_, a), (_, b)| {
        (b.last_used_at, &b.singer_id).cmp(&(a.last_used_at, &a.singer_id))
    });
    for (v1, s) in older {
        let name = past_name_key(&s.display_name);
        let leaving = v1.pending_delete.as_ref();
        if leaving.is_some_and(|d| d.is_empty() || *d == s.singer_id) || retired(&name) {
            continue;
        }
        // As in v1: a record that somebody here already has, else the latest.
        let member = member(&v1.bindings, &s.singer_id);
        let entry = names.entry(name).or_insert(PastName {
            name: &s.display_name,
            singer: Some(s),
            member,
            last_used: s.last_used_at,
        });
        if entry.member.is_none() && member.is_some() {
            (entry.singer, entry.member) = (Some(s), member);
        }
    }
    for (id, p) in stats.into_iter().flat_map(Account::choices) {
        let member = member(&stats.unwrap().bindings, id);
        let entry = names
            .entry(past_name_key(&p.display_name))
            .or_insert(PastName {
                name: &p.display_name,
                singer: None,
                member: None,
                last_used: 0,
            });
        entry.member = entry.member.or(member);
        entry.last_used = entry.last_used.max(p.last_used_ms);
    }
    let mut names: Vec<_> = names.into_values().collect();
    names.sort_by_key(|n| Reverse(n.last_used));
    names
}

impl Store {
    /// The next songs of this member count for the singer of this name.
    /// False if the member already is somebody else.
    fn bind(&mut self, uid: &str, member: &str, name: &str, taken: bool, now: u64) -> bool {
        let Some(a) = self.accounts.get_mut(uid).map(Arc::make_mut) else {
            return false;
        };
        let id = match a.bindings.get(member) {
            Some(id) if a.named(id, name) => id.clone(),
            None if !taken => {
                let mut choices = a.choices().into_iter();
                let Some((id, _)) = choices.find(|(_, p)| past_name_key(&p.display_name) == name)
                else {
                    return false;
                };
                id.clone()
            }
            _ => return false,
        };
        if let Some(p) = a.profiles.get_mut(&id) {
            p.last_used_ms = p.last_used_ms.max(now);
        }
        a.bindings.insert(member.to_owned(), id);
        self.touch();
        true
    }
}
impl Account {
    fn named(&self, id: &str, name: &str) -> bool {
        let p = self.profiles.get(id);
        p.is_some_and(|p| past_name_key(&p.display_name) == name)
    }
    /// Whether the songs of this member go to a singer of another name.
    pub(in crate::app_state) fn sings_as_other(&self, member: &str, name: &str) -> bool {
        let id = self.bindings.get(member);
        id.is_some_and(|id| !self.named(id, &past_name_key(name)))
    }
}

impl AppState {
    pub(in crate::app_state) fn merged_names(&self) -> Option<Vec<PastName<'_>>> {
        if !self.stats_enabled() {
            return None;
        }
        let data = self.data.as_ref()?;
        let sync = &data.user_sync;
        let uid = sync.active.as_ref().filter(|_| sync.enabled())?;
        let stats = data.stats_v2.as_ref()?.accounts.get(uid);
        // Before the first v1 record the statistics may already know people.
        let v1 = sync.accounts.get(uid).map(Arc::as_ref);
        Some(merge(data, v1, stats.map(Arc::as_ref)))
    }
    /// `past_names` of the Host. A row without `singer_id` is chosen by name.
    pub(crate) fn host_past_names(&self) -> Option<Value> {
        let names = self.merged_names()?;
        let row = |n: PastName| {
            let mut row = n.singer.map_or_else(
                || json!({"display_name":n.name}),
                |s| json!({"singer_id":s.singer_id,"display_name":n.name}),
            );
            row["last_used_at"] = json!(n.last_used);
            row["member"] = json!(n.member);
            row
        };
        Some(names.into_iter().map(row).collect())
    }
    /// Chooses a previous name for a member, or lets a new member join.
    pub(crate) fn sync_bind_name(
        &mut self,
        name: &str,
        version: &str,
        member: Option<&str>,
        now: u64,
    ) -> Result<(), ApiError> {
        let mut next = self.bind_checked(version)?;
        let key = past_name_key(name);
        let names = self.merged_names().unwrap_or_default();
        let chosen = names.into_iter().find(|n| past_name_key(n.name) == key);
        let chosen = chosen.ok_or_else(|| ApiError::invalid("Unknown singer"))?;
        if let Some(id) = chosen.singer.map(|s| s.singer_id.clone()) {
            return self.sync_bind(&id, version, member, now);
        }
        let name = chosen.name.to_owned();
        let member = self.bind_member(&mut next, &name, member)?;
        let uid = next.user_sync.active.clone().unwrap_or_default();
        let v1 = next.user_sync.accounts.get(&uid);
        let taken = v1.is_some_and(|a| a.bindings.contains_key(&member));
        let stats = next.stats_v2.as_mut();
        if !stats.is_some_and(|s| s.bind(&uid, &member, &key, taken, now)) {
            return Err(ApiError::new(409, "already_bound", "成员已绑定其他档案"));
        }
        next.revision += 1;
        self.persist_native(&next)
            .map_err(|_| ApiError::new(503, "user_sync_save_failed", "账号同步保存失败"))?;
        self.observe_stats(&next);
        self.data = Some(next);
        self.native_session.revision += 1;
        Ok(())
    }
}
