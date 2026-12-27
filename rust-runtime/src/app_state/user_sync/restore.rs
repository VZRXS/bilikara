// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Reconcile provisional singer IDs before applying the 30-profile view limit.
//! All mutations are made on sync_change's candidate checkpoint.
use super::*;
use std::collections::BTreeSet;
use std::time::Duration;

/// How long a request without an answer may still reach the service.
const LATE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Guards {
    upload: Option<(Instant, BTreeSet<String>)>,
    /// Every upload that got no answer, also when a repeat of it went through.
    unanswered: Vec<(Instant, BTreeSet<String>)>,
    renamed: BTreeSet<String>,
    /// Renames that the cloud has not confirmed.
    renaming: BTreeSet<String>,
    deleted: BTreeSet<String>,
}

fn attempt(rows: &Rows, at: Instant) -> (Instant, BTreeSet<String>) {
    let ids = rows
        .singers
        .iter()
        .map(|p| &p.singer_id)
        .chain(rows.songs.iter().map(|e| &e.singer_id))
        .cloned()
        .collect();
    (at, ids)
}

impl Store {
    // Capture the saved needs_pull before login or enable can overwrite it.
    // Only the head batch can have been in flight when the process stopped.
    pub(crate) fn loaded_accounts(&mut self, at: Instant) {
        let guards = Arc::make_mut(&mut self.restore_guards);
        for (uid, a) in &self.accounts {
            let state = guards.entry(uid.clone()).or_default();
            if let Some(first) = a.sealed.front() {
                if !a.needs_pull {
                    state.upload = Some(attempt(first, at));
                }
                // An open deletion keeps that batch from being sent again, so
                // a pull that is still due does not show that it never left.
                if !a.needs_pull || a.pending_delete.is_some() {
                    state.unanswered.push(attempt(first, at));
                }
            }
            // The checkpoint does not say when the target was last sent. That may
            // have been just before the stop, also when a repeat went through.
            if let Some(target) = &a.pending_delete {
                state.unanswered.push((at, [target.clone()].into()));
            }
            state.renamed.extend(
                a.view
                    .singers
                    .iter()
                    .filter(|p| p.name_updated_at > p.last_used_at)
                    .map(|p| p.singer_id.clone()),
            );
            state.renaming.extend(
                a.unsent_singers()
                    .filter(|p| p.name_updated_at > p.last_used_at)
                    .map(|p| p.singer_id.clone()),
            );
        }
    }

    fn guards(&mut self) -> &mut Guards {
        Arc::make_mut(&mut self.restore_guards)
            .entry(self.active.clone().unwrap())
            .or_default()
    }

    pub(crate) fn mark_upload(&mut self, at: Instant) {
        let first = self.accounts[self.active.as_ref().unwrap()].sealed.front();
        let upload = first.map(|batch| attempt(batch, at));
        let guards = self.guards();
        guards
            .unanswered
            .retain(|(sent, _)| at.saturating_duration_since(*sent) <= LATE);
        guards.unanswered.extend(upload.clone());
        guards.upload = upload;
    }

    /// The last upload was answered.
    pub(crate) fn upload_resolved(&mut self) {
        self.guards().upload = None;
        self.guards().unanswered.pop();
    }

    /// The last upload found no connection, so it cannot arrive later.
    pub(crate) fn upload_not_sent(&mut self) {
        self.guards().unanswered.pop();
    }

    /// Until when an upload without an answer may still bring a deleted
    /// profile back. For the whole account that is any upload.
    pub(crate) fn held_until(&self, now: Instant) -> Option<Instant> {
        let id = self.pending_target()?;
        let guards = self.restore_guards.get(self.active.as_ref()?)?;
        let late = guards
            .unanswered
            .iter()
            .filter(|(_, ids)| id.is_empty() || ids.contains(id));
        let until = *late.map(|(at, _)| at).max()? + LATE + Duration::from_millis(1);
        (now < until).then_some(until)
    }

    /// Leave the deletion open and look again when no such upload is left.
    pub(crate) fn hold_delete(&mut self, now: Instant) -> bool {
        let until = self.held_until(now);
        if until.is_some() {
            self.deletion.next = until;
        }
        until.is_some()
    }

    /// The wait for a late upload ends now.
    #[cfg(test)]
    pub(crate) fn end_wait(&mut self) {
        let now = Instant::now();
        let left = self.held_until(now).unwrap() - now;
        self.age_uploads(left);
    }

    /// Tests do not wait for two minutes.
    #[cfg(test)]
    pub(crate) fn age_uploads(&mut self, by: Duration) {
        for (at, _) in &mut self.guards().unanswered {
            *at = at.checked_sub(by).unwrap();
        }
    }

    pub(crate) fn rename_profile(&mut self, id: &str, name: &str, now: u64) -> bool {
        if !self.account_mut().unwrap().rename(id, name, now) {
            return false;
        }
        self.guards().renamed.insert(id.into());
        self.guards().renaming.insert(id.into());
        true
    }

    /// The cloud has the names of this batch.
    pub(crate) fn names_sent(&mut self, batch: &Rows) {
        let view = &self.accounts[self.active.as_ref().unwrap()].view;
        let newer = |s: &Singer| {
            let now = view.singers.iter().find(|v| v.singer_id == s.singer_id);
            now.is_some_and(|v| v.name_updated_at > s.name_updated_at)
        };
        let sent: Vec<_> = batch.singers.iter().filter(|s| !newer(s)).collect();
        let guards = self.guards();
        for s in sent {
            guards.renaming.remove(&s.singer_id);
        }
    }

    /// Previous names can only follow a rename of the account statistics when
    /// they are read and nothing else is being changed.
    pub(crate) fn names_settled(&self) -> bool {
        let Some(uid) = &self.active else {
            return false;
        };
        self.accounts.get(uid).is_some_and(|a| {
            a.pending_delete.is_none()
                && !a.needs_pull
                && !self.restore_guards.get(uid).is_some_and(|g| {
                    a.unsent_singers()
                        .any(|s| g.renaming.contains(&s.singer_id))
                })
        })
    }

    pub(crate) fn names(&self) -> BTreeSet<String> {
        let a = self.active.as_ref().and_then(|uid| self.accounts.get(uid));
        let singers = a.into_iter().flat_map(|a| &a.view.singers);
        singers.map(|s| past_name_key(&s.display_name)).collect()
    }

    /// Renames every singer of this name. They get a batch of their own,
    /// because the draft waits for the end of the session.
    pub(crate) fn rename_all(&mut self, from: &str, to: &str, now: u64) {
        let Some(a) = self.account_mut() else {
            return;
        };
        let mut rows = Rows::default();
        for s in &a.view.singers {
            if past_name_key(&s.display_name) == from {
                rows.singers.push(Singer {
                    display_name: to.into(),
                    name_updated_at: now.max(s.name_updated_at + 1),
                    ..s.clone()
                });
            }
        }
        if rows.singers.is_empty() {
            return;
        }
        for s in &rows.singers {
            a.view.singer(s);
        }
        a.sealed.push_back(rows.clone());
        let guards = self.guards();
        for s in rows.singers {
            guards.renamed.insert(s.singer_id.clone());
            guards.renaming.insert(s.singer_id);
        }
    }

    pub(super) fn remember_deleted(&mut self) {
        let id = self.pending_target().unwrap();
        if id.is_empty() {
            let a = &self.accounts[self.active.as_ref().unwrap()];
            let ids = a
                .view
                .singers
                .iter()
                .map(|p| p.singer_id.clone())
                .collect::<Vec<_>>();
            self.guards().deleted.extend(ids);
            self.guards().upload = None;
        } else {
            let id = id.to_owned();
            self.guards().deleted.insert(id);
        }
    }

    /// Before `cloud` is restored after a clear that came to nothing. The clear
    /// can have emptied the service all the same, so whoever is singing or has
    /// sung here without an upload goes up again. In every other restore a
    /// confirmed profile that is missing was deleted on another device.
    pub(crate) fn keep_unsent(&mut self, cloud: &Rows) {
        let uid = self.active.clone().unwrap();
        let singing = self.items.values().filter(|item| item.uid == uid);
        let singing = singing.map(|item| item.singer_id.clone()).collect();
        self.account_mut().unwrap().keep_unsent(cloud, singing);
    }

    pub(crate) fn restore_account(&mut self, cloud: Rows, started: Instant, checking_delete: bool) {
        if self.pending_target().is_some() {
            return;
        }
        let uid = self.active.clone().unwrap();
        if !checking_delete {
            let guards = self.restore_guards.get(&uid);
            let changes = self
                .accounts
                .get(&uid)
                .map(|a| a.matches(&cloud, guards, started))
                .unwrap_or_default();
            if !changes.is_empty() {
                let a = self.account_mut().unwrap();
                a.remap(&changes);
                for item in self.items.values_mut().filter(|item| item.uid == uid) {
                    if let Some(p) = changes.get(&item.singer_id) {
                        item.singer_id.clone_from(&p.singer_id);
                    }
                }
            }
        }
        let upgraded = self.upgraded;
        let a = self.account_mut().unwrap();
        if upgraded {
            a.drop_new_names(&cloud);
        }
        a.restore(cloud);
    }

    /// After the upgrade a name goes up only to a service that has just listed
    /// it. Otherwise it would bring back who was deleted on another device.
    pub(crate) fn names_need_pull(&self) -> bool {
        let a = self.active.as_ref().and_then(|uid| self.accounts.get(uid));
        self.upgraded && a.is_some_and(|a| a.sealed.iter().any(|b| !b.singers.is_empty()))
    }
}

impl Account {
    fn unsent_singers(&self) -> impl Iterator<Item = &Singer> {
        let batches = self.sealed.iter().chain([&self.draft]);
        batches.flat_map(|b| &b.singers)
    }

    /// Drops waiting names that `cloud` does not have. Only the songs from
    /// before the upgrade still make a singer there.
    fn drop_new_names(&mut self, cloud: &Rows) {
        let songs = self.pending_songs().map(|song| &song.singer_id);
        let listed = cloud.singers.iter().map(|p| &p.singer_id);
        let keep: BTreeSet<_> = songs.chain(listed).cloned().collect();
        for batch in self.sealed.iter_mut().chain([&mut self.draft]) {
            batch.singers.retain(|p| keep.contains(&p.singer_id));
        }
    }

    fn keep_unsent(&mut self, cloud: &Rows, mut ids: BTreeSet<String>) {
        ids.extend(self.pending_songs().map(|song| song.singer_id.clone()));
        for p in &cloud.singers {
            ids.remove(&p.singer_id);
        }
        // A restore drops a confirmed profile that the service no longer has.
        self.confirmed_singers.retain(|id| !ids.contains(id));
        let mut rows = Rows::default();
        for p in self.view.singers.iter() {
            if ids.contains(&p.singer_id) {
                rows.singer(p);
            }
        }
        if rows.count() == 0 {
            return;
        }
        // The service needs the profile before the first of its songs.
        if let Some(mut first) = self.sealed.pop_front() {
            first.merge(&rows);
            for batch in first.batches().into_iter().rev() {
                self.sealed.push_front(batch);
            }
        } else {
            self.draft.merge(&rows);
        }
    }

    pub(super) fn matches(
        &self,
        cloud: &Rows,
        guards: Option<&Guards>,
        started: Instant,
    ) -> BTreeMap<String, Singer> {
        let batches = || self.sealed.iter().chain(std::iter::once(&self.draft));
        let mut local = BTreeMap::new();
        let mut pending_renames = BTreeSet::new();
        // One provisional profile can span several sessions. Count IDs, not rows.
        for p in batches().flat_map(|b| &b.singers) {
            if let Some(remote) = cloud.singers.iter().find(|c| c.singer_id == p.singer_id) {
                // A later request can hide a rename from the restart heuristic.
                // Do not remap a newcomer onto the target's stale cloud name.
                if p.name_updated_at > remote.name_updated_at {
                    pending_renames.insert(p.singer_id.as_str());
                }
            } else if !self.was_confirmed(&p.singer_id) {
                local.insert(&p.singer_id, p);
            }
        }
        if local.is_empty() {
            return BTreeMap::new();
        }
        let mut by_name = BTreeMap::<String, Vec<&Singer>>::new();
        for p in local.values() {
            by_name
                .entry(past_name_key(&p.display_name))
                .or_default()
                .push(p);
        }
        let protected = |id: &str| {
            guards.is_some_and(|g| {
                g.renamed.contains(id)
                    || g.deleted.contains(id)
                    || g.upload.as_ref().is_some_and(|(at, ids)| {
                        started.saturating_duration_since(*at) <= LATE && ids.contains(id)
                    })
            })
        };
        let mut changes = BTreeMap::new();
        for (key, profiles) in by_name {
            let [source] = profiles.as_slice() else {
                continue;
            };
            let mut candidates = cloud
                .singers
                .iter()
                .filter(|p| past_name_key(&p.display_name) == key);
            let Some(target) = candidates.next() else {
                continue;
            };
            let from = &source.singer_id;
            let to = &target.singer_id;
            if candidates.next().is_some()
                || protected(from)
                || protected(to)
                || pending_renames.contains(to.as_str())
                || (self.bindings.values().any(|id| id == from)
                    && self.bindings.values().any(|id| id == to))
            {
                continue;
            }
            let mut updated = target.clone();
            updated.last_used_at = updated.last_used_at.max(source.last_used_at);
            changes.insert(from.clone(), updated);
        }
        if !changes.is_empty() {
            let owners: BTreeMap<_, _> = cloud
                .songs
                .iter()
                .map(|e| (&e.event_id, &e.singer_id))
                .collect();
            for event in batches().flat_map(|b| &b.songs) {
                if let Some(p) = changes.get(&event.singer_id)
                    && owners
                        .get(&event.event_id)
                        .is_some_and(|owner| **owner != p.singer_id)
                {
                    changes.remove(&event.singer_id);
                }
            }
        }
        changes
    }

    fn remap(&mut self, changes: &BTreeMap<String, Singer>) {
        for id in self.bindings.values_mut() {
            if let Some(p) = changes.get(id) {
                id.clone_from(&p.singer_id);
            }
        }
        self.draft.remap(changes);
        for mut b in std::mem::take(&mut self.sealed) {
            let updated = b.remap(changes);
            // An NFC-equivalent cloud spelling can have a different byte length.
            if updated && serde_json::to_vec(&b.merge_body()).unwrap().len() > 128 * 1024 {
                self.sealed.extend(b.batches());
            } else if b.count() > 0 {
                self.sealed.push_back(b);
            }
        }
    }
}

impl Rows {
    fn remap(&mut self, changes: &BTreeMap<String, Singer>) -> bool {
        for song in &mut self.songs {
            if let Some(p) = changes.get(&song.singer_id) {
                song.singer_id.clone_from(&p.singer_id);
            }
        }
        if !self
            .singers
            .iter()
            .any(|p| changes.contains_key(&p.singer_id))
        {
            return false;
        }
        let old = std::mem::take(&mut self.singers);
        for p in old {
            if let Some(target) = changes
                .get(&p.singer_id)
                .or_else(|| changes.values().find(|t| t.singer_id == p.singer_id))
            {
                let mut row = target.clone();
                row.last_used_at = row.last_used_at.max(p.last_used_at);
                self.singer(&row);
            } else {
                self.singer(&p);
            }
        }
        true
    }
}
