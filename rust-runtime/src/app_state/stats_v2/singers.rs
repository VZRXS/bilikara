// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What happens to the singers and unsent songs of this Host when the cloud
//! image changes. Deletions by old ID always come before joining by name:
//! afterwards an old song would carry the ID of somebody who still exists.
use super::*;

impl Account {
    fn sung(b: &Batch, singer: &str) -> bool {
        b.parents.profiles.iter().any(|p| p.singer_id == singer)
            || b.events.iter().any(|e| e.singer_id == singer)
    }
    /// Takes songs out of their envelopes. Never for a batch that may have
    /// arrived in the current epoch, unless the Worker refused it.
    fn reopen(&mut self, which: impl Fn(&Batch) -> bool) {
        for b in std::mem::take(&mut self.sealed) {
            if which(&b) {
                self.delivery.reseal = true;
                self.draft
                    .extend(b.events.into_iter().map(|e| (e.event_id.clone(), e)));
            } else {
                self.sealed.push(b);
            }
        }
    }
    /// Puts songs from now on under another singer.
    fn hand_over(&mut self, from: &str, to: &str) {
        self.reopen(|b| Self::sung(b, from));
        for e in self.draft.values_mut().filter(|e| e.singer_id == from) {
            e.sung_by(to);
        }
        for id in self.bindings.values_mut().filter(|id| id.as_str() == from) {
            *id = to.to_owned();
        }
    }
    /// Removes a deleted singer. Returns the number of unsent songs.
    pub(super) fn remove_singer(&mut self, singer: &str) -> usize {
        let before = self.unsent().count();
        self.draft.retain(|_, e| e.singer_id != singer);
        self.sealed.retain(|b| !Self::sung(b, singer));
        self.awaiting_pull.retain(|b| !Self::sung(b, singer));
        self.profiles.remove(singer);
        self.delivery.old_names.remove(singer);
        self.bindings.retain(|_, id| id != singer);
        before - self.unsent().count()
    }
    /// Removes everybody that the confirmation concerned.
    pub(super) fn clear(&mut self) {
        let leaving = self.profiles.iter().filter(|(_, p)| p.leaving);
        for id in leaving.map(|(id, _)| id.clone()).collect::<Vec<_>>() {
            self.remove_singer(&id);
        }
        self.awaiting_pull.clear();
    }
    /// The user confirmed the deletion of this singer, or of everybody. Their
    /// songs up to now go with it. Later ones belong to somebody new.
    pub(super) fn leave(&mut self, singer: Option<&String>) {
        for (id, p) in &mut self.profiles {
            p.leaving |= singer.is_none_or(|s| s == id);
        }
        let profiles = &self.profiles;
        self.bindings.retain(|_, id| !profiles[id].leaving);
    }
    /// The singers in the cloud that this accepted deletion takes.
    pub(super) fn removed_by(&self, e: &delivery::Erase) -> Vec<delivery::Waiting> {
        let all = e.kind == "account";
        let one = |id: &String| e.kind == "profile" && e.key.as_ref() == Some(id);
        let singers = self.profiles.iter();
        let gone = singers.filter(|(id, p)| one(id) || all && p.leaving && (!p.local() || p.sent));
        gone.take(delivery::UNMET_LIMIT)
            .map(|(id, _)| delivery::Waiting {
                key: Some(id.clone()),
                confirmed_ms: e.confirmed_ms,
                ..Default::default()
            })
            .collect()
    }
    /// The Worker refused the deletion, and the user has to confirm it again.
    pub(super) fn refuse_erase(&mut self, mut erase: delivery::Erase, reason: delivery::Failure) {
        erase.refused = Some(reason);
        let singer = erase.key.as_ref();
        let queue = &self.delivery.queue;
        let queued = |id: &String| {
            let mut queue = queue.iter();
            queue.any(|w| w.key.as_ref().is_none_or(|k| k == id))
        };
        for (id, p) in &mut self.profiles {
            p.leaving &= singer.is_some_and(|s| s != id) || queued(id);
        }
        self.delivery.rejected_erase = Some(erase);
    }
    pub(super) fn unsent(&self) -> impl Iterator<Item = &Event> {
        self.draft
            .values()
            .chain(self.sealed.iter().flat_map(|b| &b.events))
    }
    /// Every song of each singer, in the cloud or still here. This is what a
    /// deletion of that singer takes away.
    pub(super) fn plays(&self) -> BTreeMap<&str, u64> {
        let mut plays: BTreeMap<_, _> = self
            .totals
            .iter()
            .map(|(id, n)| (id.as_str(), *n))
            .collect();
        let accepted = self.awaiting_pull.iter().flat_map(|b| &b.events);
        for e in self.unsent().chain(accepted) {
            // The image has it, only the reply to this Host was lost.
            if !self.confirmed.contains_key(&e.event_id) {
                *plays.entry(&e.singer_id).or_default() += 1;
            }
        }
        plays
    }
    fn give_up(&mut self, singer: &str) {
        let songs = self.remove_singer(singer) as u64;
        self.delivery.dropped = self.delivery.dropped.saturating_add(songs);
    }
    /// All songs of a singer that never reached the cloud were refused. The
    /// ID may have been deleted there, so the next song needs a new one.
    pub(super) fn renew_singer(&mut self, singer: &str) -> Result<(), &'static str> {
        let batches = self.sealed.iter().chain(&self.awaiting_pull);
        if !self.profiles.get(singer).is_some_and(Profile::local)
            || batches.into_iter().any(|b| Self::sung(b, singer))
        {
            return Ok(());
        }
        if self.draft.values().any(|e| e.singer_id == singer) {
            let id = user_sync::id().ok_or("random_unavailable")?;
            let mut p = self.profiles[singer].clone();
            p.sent = false;
            p.granted_ms = 0;
            self.profiles.insert(id.clone(), p);
            self.hand_over(singer, &id);
        }
        self.drop_unused();
        Ok(())
    }

    /// The first image of a new epoch. Something was deleted since this Host
    /// last read the account, or it never read it before.
    pub(super) fn settle(
        &mut self,
        epoch: &str,
        cloud: &BTreeMap<String, Profile>,
    ) -> Result<(), &'static str> {
        // Someone who is still to be deleted is nobody to join, and whoever
        // sings under that name now is new.
        let clearing = self.delivery.clearing();
        let leaving = |id: &String| {
            let mut unmet = self.delivery.unmet.iter();
            self.profiles.get(id).is_some_and(|p| p.leaving)
                || unmet.any(|w| w.key.as_ref() == Some(id))
        };
        let names: BTreeSet<_> = cloud
            .iter()
            .filter(|(id, _)| !clearing && !leaving(id))
            .map(|(_, p)| user_sync::past_name_key(&p.display_name))
            .collect();
        let missing: Vec<_> = self
            .staying()
            .filter(|(id, _)| !cloud.contains_key(*id))
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect();
        for (id, p) in missing {
            // `drop_orphans` gives up whoever an earlier image had.
            let known = self.awaiting_pull.iter().any(|b| Self::sung(b, &id));
            // Nobody can tell whether an unsent song belongs to a singer of
            // this name who was deleted, so it never joins one that exists.
            let taken = !p.sent && names.contains(&user_sync::past_name_key(&p.display_name));
            if known || taken {
                self.give_up(&id);
            } else if let Some(p) = self.profiles.get_mut(&id) {
                p.apart = true;
            }
        }
        // The image alone says whether these survived.
        self.awaiting_pull.clear();
        for b in std::mem::take(&mut self.sealed) {
            let [p] = b.parents.profiles.as_slice() else {
                continue;
            };
            if b.registers() {
                continue;
            }
            let leaving = self.profiles.get(&p.singer_id).is_some_and(|p| p.leaving);
            if !b.events.is_empty() {
                self.delivery.reseal = true;
                self.draft
                    .extend(b.events.into_iter().map(|e| (e.event_id.clone(), e)));
            } else if cloud
                .get(&p.singer_id)
                .is_some_and(|c| c.profile_rev == p.expected_profile_rev)
            {
                self.sealed.push(Batch::new(epoch, b.parents, vec![])?);
            } else {
                self.delivery.rename_conflict |= !leaving;
            }
        }
        self.delivery.reseal |= !self.draft.is_empty();
        Ok(())
    }

    /// A new singer whose name another Host has already added is the same
    /// person, as in v1.
    pub(super) fn join_names(&mut self) {
        let mut cloud = BTreeMap::<String, Vec<String>>::new();
        let mut local = BTreeMap::<String, Vec<String>>::new();
        for (id, p) in self.staying() {
            let list = if !p.local() {
                &mut cloud
            } else if !p.sent && !p.apart {
                &mut local
            } else {
                continue;
            };
            list.entry(user_sync::past_name_key(&p.display_name))
                .or_default()
                .push(id.clone());
        }
        for (name, from) in local {
            let ([from], Some([to])) = (from.as_slice(), cloud.get(&name).map(Vec::as_slice))
            else {
                continue;
            };
            // Two people in the room chose to be told apart.
            let both = |id: &String| self.bindings.values().any(|v| v == id);
            if both(from) && both(to) {
                continue;
            }
            let last = self.profiles[from].last_used_ms;
            self.hand_over(from, to);
            self.profiles.remove(from);
            if let Some(p) = self.profiles.get_mut(to) {
                p.last_used_ms = p.last_used_ms.max(last);
            }
        }
    }
    /// Songs whose singer is not in a complete image can never be accepted.
    pub(super) fn drop_orphans(&mut self) {
        let gone: BTreeSet<_> = self
            .unsent()
            .map(|e| &e.singer_id)
            .filter(|id| !self.profiles.contains_key(*id))
            .cloned()
            .collect();
        for id in gone {
            self.give_up(&id);
        }
        self.drop_unused();
    }

    /// A new name for a singer that the Worker has never heard of. Batches
    /// with the old name were not sent, so they are written again.
    pub(super) fn rename_local(&mut self, singer: &str, name: String) {
        self.keep_apart(&name);
        self.reopen(|b| Self::sung(b, singer));
        if let Some(p) = self.profiles.get_mut(singer) {
            p.display_name = name;
            p.apart = true;
        }
    }
    /// Someone else is given this name. New singers who already have it here
    /// must not join them.
    pub(super) fn keep_apart(&mut self, name: &str) {
        for p in self.profiles.values_mut().filter(|p| p.local()) {
            p.apart |= user_sync::past_name_key(&p.display_name) == name;
        }
    }
}

impl Account {
    /// The names that v1 still has for this singer from before a rename. The
    /// records stay theirs if somebody else takes the name.
    pub(super) fn left_names(&self, singer: &str) -> impl Iterator<Item = &String> {
        let left = self.delivery.old_names.get(singer).map(|o| &o.left);
        left.into_iter().flatten()
    }
    /// Whether somebody else gave this name up and left its v1 records behind.
    pub(super) fn claimed(&self, name: &str, except: &str) -> bool {
        let mut old = self.delivery.old_names.iter();
        old.any(|(id, o)| id != except && o.left.contains(name))
    }
    /// Whether the v1 records of this name are those of this singer. They belong
    /// to one who gave the name up, else to whoever has it.
    pub(super) fn owns(&self, singer: &str, name: &str) -> bool {
        let named = |p: &Profile| user_sync::past_name_key(&p.display_name) == name;
        self.left_names(singer).any(|n| n == name)
            || (!self.claimed(name, singer)
                && (self.profiles.get(singer).is_some_and(named) || !self.has_name(name, singer)))
    }
    /// Names that this Host has asked for and has not read back.
    pub(super) fn new_names(&self, singer: &str) -> impl Iterator<Item = String> {
        let batches = self.sealed.iter().chain(&self.awaiting_pull);
        let renames = batches.filter(|b| b.events.is_empty() && b.parents.consents.is_empty());
        let singers = renames.flat_map(|b| &b.parents.profiles);
        singers
            .filter(move |p| p.singer_id == singer)
            .map(|p| user_sync::past_name_key(&p.display_name))
    }
    /// Somebody else has this name.
    pub(super) fn has_name(&self, name: &str, except: &str) -> bool {
        let mut others = self.profiles.iter().filter(|(id, _)| *id != except);
        others.any(|(_, p)| user_sync::past_name_key(&p.display_name) == name)
    }
}

/// v1 keeps the previous names and the songs from before the upgrade, and a
/// deletion finds them by name. So they follow a new name of the statistics,
/// whichever Host chose it, in the same checkpoint. A name that cannot follow
/// yet is tried again with every later change of either store. `old` is what
/// the names were before this change. Returns whether v1 has something to send.
pub(super) fn follow_names(
    old: &Account,
    new: &mut Arc<Account>,
    v1: &mut user_sync::Store,
    now: u64,
) -> bool {
    let key = |p: &Profile| user_sync::past_name_key(&p.display_name);
    let renamed: Vec<_> = old
        .profiles
        .iter()
        .filter_map(|(id, p)| {
            let (from, to) = (key(p), key(new.profiles.get(id)?));
            (from != to).then(|| (id.clone(), from))
        })
        .collect();
    if renamed.is_empty() && new.delivery.old_names.values().all(|o| o.left.is_empty()) {
        return false;
    }
    let mut old_names = new.delivery.old_names.clone();
    for (id, from) in renamed {
        // Whoever had the same name and keeps it keeps the records, too.
        let has = |a: &Account, i| a.profiles.get(i).is_some_and(|p| key(p) == from);
        let mut others = old.profiles.keys().filter(|i| **i != id);
        let kept = others.any(|i| has(old, i) && has(new, i));
        let mut claims = old_names.iter().filter(|(i, _)| **i != id);
        let claimed = claims.any(|(_, o)| o.left.contains(&from));
        let entry = old_names.entry(id).or_default();
        entry.renamed = false;
        if !kept && !claimed {
            entry.left.insert(from.clone());
        }
        entry.name = from;
    }
    // A deletion in v1 finds its singers by name as well.
    let settled = v1.names_settled() && !new.delivery.deleting();
    let mut moved = false;
    let all = old_names.clone();
    let left_too =
        |name: &String, id: &String| all.iter().any(|(i, o)| i != id && o.left.contains(name));
    if settled {
        for (id, entry) in &mut old_names {
            let Some(to) = new.profiles.get(id).map(key) else {
                continue;
            };
            let names = v1.names();
            entry
                .left
                .retain(|name| *name != to && names.contains(name));
            // The old songs may belong to somebody else of the old name, and
            // must not become those of somebody else who has the new one.
            if names.contains(&to) || new.has_name(&to, id) {
                continue;
            }
            let clear = |name: &String| {
                !old.has_name(name, id) && !new.has_name(name, id) && !left_too(name, id)
            };
            for name in entry
                .left
                .iter()
                .filter(|n| clear(n))
                .cloned()
                .collect::<Vec<_>>()
            {
                entry.left.remove(&name);
                v1.rename_all(&name, &to, now);
                (entry.name, entry.renamed, moved) = (name, true, true);
            }
        }
    }
    old_names.retain(|_, o| o.renamed || !o.left.is_empty());
    if old_names != new.delivery.old_names {
        Arc::make_mut(new).delivery.old_names = old_names;
    }
    moved
}
impl AppStateData {
    pub(in crate::app_state) fn stats_follow_names(&mut self) -> bool {
        let stats = self.stats_v2.as_mut();
        let uid = self.user_sync.active.as_ref();
        let Some(a) = stats.zip(uid).and_then(|(s, uid)| s.accounts.get_mut(uid)) else {
            return false;
        };
        if !self.user_sync.enabled() {
            return false;
        }
        let old = a.clone();
        let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
        follow_names(&old, a, &mut self.user_sync, now)
    }
}
