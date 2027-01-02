// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Private, restart-safe statistics. Only the playback lifecycle owns room rows.
//! Public history, queue projections and the v1 account store never carry v2 IDs.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use user_sync::{decimal, uuid4};

#[cfg(feature = "native-host")]
pub(crate) mod access;
#[cfg(feature = "native-host")]
pub(crate) mod cloud;
pub(crate) mod delivery;
#[cfg(feature = "native-host")]
mod past_names;
#[cfg(feature = "native-host")]
pub(crate) mod revisions;
#[cfg(feature = "native-host")]
pub(crate) mod schedule;
#[cfg(feature = "native-host")]
mod singers;
#[cfg(feature = "native-host")]
mod unsupported;
// Kept off the legacy device endpoint until the v2 client is complete.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod policy;
#[cfg(test)]
mod tests;

/// The Worker keeps this many singers per account. Singers of this Host that
/// it does not know yet have a second allowance, so that a full account still
/// has a place for them until someone is deleted.
pub(crate) const PROFILE_LIMIT: usize = 200;
/// The one grant of a singer has the ID of that singer.
const CONSENT_REV: &str = "1";
const POLICY_VERSION: &str = "v2.2";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Store {
    format: u8,
    pub accounts: BTreeMap<String, Arc<Account>>,
    archives: BTreeMap<String, Arc<Room>>,
    pub room: Arc<Room>,
    backup: Option<Arc<Room>>,
    pub access_revision: u64,
    pub revision: u64,
    pub error: Option<Problem>,
    #[serde(default)]
    pub idle: delivery::IdleMark,
}
impl Default for Store {
    fn default() -> Self {
        Self {
            format: 1,
            accounts: Default::default(),
            archives: Default::default(),
            room: Default::default(),
            backup: None,
            access_revision: 1,
            revision: 1,
            error: None,
            idle: Default::default(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Problem {
    RandomUnavailable,
    ClockReversed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Room {
    pub session_id: String,
    pub partial_since_upgrade: bool,
    pub rows: BTreeMap<String, Play>,
    open: Option<String>,
    // Old queues without a persisted requester binding cannot acquire one by name.
    unbound: BTreeSet<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Play {
    pub event_id: String,
    pub item_id: String,
    pub incarnation: String,
    pub playback_generation: u64,
    pub member_id: Option<String>,
    pub requester_name: String,
    pub key: String,
    pub title: String,
    pub cover_url: String,
    pub owner_name: String,
    pub bvid: String,
    pub page: i64,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub end_offset_min: Option<i16>,
    pub tzid: Option<String>,
    pub qualified: bool,
    // The account that was signed in at the start, while the play is open.
    owner: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Account {
    pub epoch: Option<String>,
    pub rev: Option<String>,
    pub confirmed: Arc<BTreeMap<String, Event>>,
    pub profiles: BTreeMap<String, Profile>,
    /// Room member -> singer, for the members of the current session.
    pub bindings: BTreeMap<String, String>,
    pub draft: BTreeMap<String, Event>,
    pub sealed: Vec<Batch>,
    pub awaiting_pull: Vec<Batch>,
    pub hidden_events: BTreeSet<String>,
    pub cursor: Option<String>,
    pub cut: Option<(u64, String)>,
    pub totals: BTreeMap<String, u64>,
    pub confirmed_plays: u64,
    pub last_pull_ms: Option<u64>,
    pub last_ack_ms: Option<u64>,
    pub allow_remote_account_records: bool,
    #[serde(default)]
    pub delivery: delivery::Delivery,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    pub display_name: String,
    /// "0" for a singer that only this Host knows.
    pub profile_rev: String,
    pub last_used_ms: u64,
    /// Zero until the grant is written with the first songs.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub granted_ms: u64,
    /// A request with this ID has been sent and may have arrived.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sent: bool,
    /// Renamed here, or with songs from before a deletion. Another singer of
    /// this name in the cloud is then somebody else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apart: bool,
    /// The user has confirmed the deletion. Later songs under this name belong
    /// to a new singer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leaving: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Batch {
    pub batch_id: String,
    pub epoch: String,
    pub events: Vec<Event>,
    pub receipt_rev: Option<String>,
    #[serde(default)]
    pub parents: delivery::Parents,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Event {
    pub event_id: String,
    pub session_id: String,
    pub partial_session: bool,
    pub singer_id: String,
    pub consent_id: String,
    pub consent_rev: String,
    pub bvid: String,
    pub page: u16,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub end_offset_min: Option<i16>,
    pub tzid: Option<String>,
    pub qualified: bool,
    pub rule: String,
    pub origin: String,
}
fn is_zero(n: &u64) -> bool {
    *n == 0
}
fn rev(s: &str) -> bool {
    s.parse::<i64>().is_ok_and(|n| n >= 0 && n.to_string() == s)
}
fn ms(t: f64) -> u64 {
    (t * 1000.0) as u64
}
fn song(bv: &str, page: i64) -> bool {
    bv.len() == 12
        && bv.starts_with("BV")
        && bv[2..].bytes().all(|b| b.is_ascii_alphanumeric())
        && (1..=10000).contains(&page)
}
impl Event {
    fn valid(&self) -> bool {
        [self.event_id.as_str(), &self.session_id, &self.singer_id]
            .into_iter()
            .all(uuid4)
            && self.consent_id == self.singer_id
            && self.consent_rev == CONSENT_REV
            && self.qualified
            && self.rule == "progress_50_v1"
            && self.origin == "native_v2"
            && song(&self.bvid, i64::from(self.page))
            && self.started_ms > 0
            && self.started_ms <= self.ended_ms
            && self.ended_ms <= MAX_SAFE_JSON_INTEGER
            && self
                .end_offset_min
                .is_none_or(|n| (-840..=840).contains(&n))
    }
}
impl Profile {
    /// Only this Host knows the singer.
    pub(crate) fn local(&self) -> bool {
        self.profile_rev == "0"
    }
}
impl Account {
    // Project only metadata. The event payloads have their own durable pieces.
    pub(crate) fn without_event_parts(&self) -> Self {
        Self {
            epoch: self.epoch.clone(),
            rev: self.rev.clone(),
            confirmed: Default::default(),
            profiles: self.profiles.clone(),
            bindings: self.bindings.clone(),
            draft: Default::default(),
            sealed: Default::default(),
            awaiting_pull: Default::default(),
            hidden_events: self.hidden_events.clone(),
            cursor: self.cursor.clone(),
            cut: self.cut.clone(),
            totals: self.totals.clone(),
            confirmed_plays: self.confirmed_plays,
            last_pull_ms: self.last_pull_ms,
            last_ack_ms: self.last_ack_ms,
            allow_remote_account_records: self.allow_remote_account_records,
            delivery: self.delivery.clone(),
        }
    }
    fn valid(&self) -> bool {
        self.epoch.as_deref().is_none_or(|e| rev(e) && e != "0")
            && self.rev.as_deref().is_none_or(rev)
            && self.profiles.values().filter(|p| p.local()).count() <= PROFILE_LIMIT
            && self.profiles.values().filter(|p| !p.local()).count() <= PROFILE_LIMIT
            && self.profiles.iter().all(|(k, p)| {
                uuid4(k)
                    && user_sync::name_ok(&p.display_name)
                    && rev(&p.profile_rev)
                    && p.last_used_ms <= MAX_SAFE_JSON_INTEGER
                    && p.granted_ms <= MAX_SAFE_JSON_INTEGER
            })
            && self
                .bindings
                .iter()
                .all(|(member, singer)| !member.is_empty() && self.profiles.contains_key(singer))
            && self.confirmed.len() <= 10000
            && self
                .confirmed
                .iter()
                .all(|(k, e)| k == &e.event_id && e.valid())
            && self
                .draft
                .iter()
                .all(|(k, e)| k == &e.event_id && e.valid())
            && self.delivery.valid()
            && self
                .sealed
                .iter()
                .chain(&self.awaiting_pull)
                .all(Batch::valid)
    }
}
impl Room {
    fn valid(&self) -> bool {
        (uuid4(&self.session_id) || (self.session_id.is_empty() && self.rows.is_empty()))
            && self
                .open
                .as_ref()
                .is_none_or(|id| self.rows.get(id).is_some_and(|p| p.ended_ms.is_none()))
            && self.rows.iter().all(|(id, p)| {
                uuid4(id)
                    && id == &p.event_id
                    && !p.item_id.is_empty()
                    && p.end_offset_min.is_none_or(|n| (-840..=840).contains(&n))
                    && p.owner.as_deref().is_none_or(decimal)
                    && (!p.key.starts_with("local:")
                        || (bilikara_rust::media_source::is_local_key(&p.key)
                            && p.owner.is_none()
                            && p.bvid.is_empty()
                            && p.page == 1
                            && p.cover_url.is_empty()
                            && p.owner_name.is_empty()
                            && super::local_source::valid_title(&p.title)))
            })
    }
}
impl Store {
    pub(crate) fn contains_local_records(&self) -> bool {
        std::iter::once(&self.room)
            .chain(self.archives.values())
            .chain(&self.backup)
            .any(|room| room.rows.values().any(|p| p.key.starts_with("local:")))
    }

    pub(crate) fn valid(&self) -> bool {
        self.format == 1
            && self.idle.last_event.as_deref().is_none_or(uuid4)
            && self.room.valid()
            && self.archives.values().all(|r| r.valid())
            && self.backup.as_ref().is_none_or(|r| r.valid())
            && self
                .accounts
                .iter()
                .all(|(uid, a)| decimal(uid) && a.valid())
    }
    pub(super) fn unique(&mut self) -> Option<String> {
        for _ in 0..4 {
            let Some(id) = user_sync::id() else { break };
            if self
                .archives
                .values()
                .chain(self.backup.iter())
                .chain(std::iter::once(&self.room))
                .any(|r| r.session_id == id || r.rows.contains_key(&id))
            {
                continue;
            }
            if !self.accounts.values().any(|a| {
                a.profiles.contains_key(&id)
                    || a.confirmed.contains_key(&id)
                    || a.draft.contains_key(&id)
                    || a.sealed
                        .iter()
                        .chain(&a.awaiting_pull)
                        .any(|b| b.batch_id == id || b.events.iter().any(|e| e.event_id == id))
            }) {
                return Some(id);
            }
        }
        self.error = Some(Problem::RandomUnavailable);
        None
    }
    pub(super) fn initialize(&mut self, partial: bool) {
        if self.room.session_id.is_empty()
            && let Some(id) = self.unique()
        {
            let room = Arc::make_mut(&mut self.room);
            room.session_id = id;
            room.partial_since_upgrade |= partial;
        }
    }
    // A raw directory copy has no reliable device identity. Reconfirm on
    // every cold start, including same-UID logins and offline installs.
    pub(crate) fn reset_sharing(&mut self) {
        self.invalidate_owner();
        for a in self
            .accounts
            .values_mut()
            .filter(|a| a.allow_remote_account_records)
        {
            Arc::make_mut(a).allow_remote_account_records = false;
            self.access_revision = self.access_revision.saturating_add(1);
        }
    }
    pub(super) fn retain_previous(&mut self, previous: Option<&SessionArchiveSeed>) {
        self.archives
            .retain(|name, _| previous.is_some_and(|p| p.file_name == *name));
    }
    pub(super) fn rotate(&mut self, file: &str, archive: bool, partial: bool) {
        self.archives.clear();
        if archive {
            self.archives.insert(file.to_owned(), self.room.clone());
        }
        self.room = Arc::default();
        self.initialize(partial);
        self.touch();
    }
    pub(super) fn restore_previous(&mut self, file: &str) {
        self.room = self.archives.remove(file).unwrap_or_default();
        self.initialize(true);
        self.touch();
    }
    pub(super) fn backup(&mut self, exists: bool) {
        self.backup = exists.then(|| self.room.clone());
    }
    pub(super) fn restore_backup(&mut self, partial: bool) {
        self.room = self.backup.clone().unwrap_or_default();
        self.initialize(partial);
        self.touch();
    }
    pub(super) fn touch(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
    /// `id` was open in v1 until now. Once it is gone, a deletion here must not
    /// ask for it again: another Host may use that ID or account from then on.
    #[cfg(feature = "native-host")]
    pub(super) fn v1_settled(&mut self, sync: &user_sync::Store, id: &str) {
        let removed = sync.pending_target().is_none() && sync.deletion.result == Some("removed");
        let account = sync.active.as_ref().filter(|_| removed);
        let Some(a) = account.and_then(|uid| self.accounts.get_mut(uid)) else {
            return;
        };
        let wanted = |ids: &BTreeSet<String>| id.is_empty() || ids.contains(id);
        let legacy = a.delivery.legacy.as_ref();
        if !legacy.is_some_and(|l| l.ids.as_ref().is_some_and(wanted)) {
            return;
        }
        if let Some(legacy) = &mut Arc::make_mut(a).delivery.legacy
            && let Some(ids) = &mut legacy.ids
        {
            // No ID is the whole account.
            ids.retain(|v| !id.is_empty() && v != id);
            legacy.failures = 0;
        }
    }
    #[cfg(any(test, feature = "native-host"))]
    pub(super) fn sync_identity(&mut self, sync: &user_sync::Store) {
        let active = sync.active.as_ref().filter(|_| sync.records_locally());
        for (uid, a) in &mut self.accounts {
            if Some(uid) != active && a.allow_remote_account_records {
                Arc::make_mut(a).allow_remote_account_records = false;
                self.access_revision = self.access_revision.saturating_add(1);
            }
            // Switching sync off also withdraws what it has not sent yet.
            // Signing out does not: those songs wait for the same account.
            if sync.accounts.get(uid).is_some_and(|v1| v1.disabled) && a.has_unsent() {
                Arc::make_mut(a).forget_unsent();
            }
        }
        if std::iter::once(&self.room)
            .chain(&self.backup)
            .chain(self.archives.values())
            .any(|r| {
                r.open
                    .as_ref()
                    .and_then(|id| r.rows.get(id))
                    .and_then(|p| p.owner.as_ref())
                    .is_some_and(|uid| Some(uid) != active)
            })
        {
            self.invalidate_owner();
        }
    }
    pub(super) fn remove_key(&mut self, key: &str) {
        let room = Arc::make_mut(&mut self.room);
        room.rows.retain(|_, p| p.key != key);
        room.open = room.open.take().filter(|id| room.rows.contains_key(id));
        self.touch();
    }
    pub(super) fn mark_unbound(&mut self, id: &str) {
        Arc::make_mut(&mut self.room).unbound.insert(id.to_owned());
    }
    pub(super) fn protect_legacy_backup(
        &mut self,
        backup: &BackupSeed,
        ids: &HashMap<String, String>,
    ) {
        if self.backup.is_none() {
            let mut room = Room {
                partial_since_upgrade: true,
                ..Default::default()
            };
            for item in backup.current_item.iter().chain(&backup.playlist) {
                if !ids.contains_key(&item.id) {
                    room.unbound.insert(item.id.clone());
                }
            }
            self.backup = Some(Arc::new(room));
        }
    }
    pub(super) fn retain_unbound(&mut self, live: &HashSet<String>) {
        if self.room.unbound.iter().any(|id| !live.contains(id)) {
            Arc::make_mut(&mut self.room)
                .unbound
                .retain(|id| live.contains(id));
        }
    }
    pub(super) fn admitted(&mut self, id: &str) {
        if self.room.unbound.contains(id) {
            Arc::make_mut(&mut self.room).unbound.remove(id);
        }
    }
    /// Previous names stay bound to the members of one session.
    pub(super) fn retain_bindings(&mut self, present: impl Fn(&str) -> bool) {
        for a in self.accounts.values_mut() {
            if a.bindings.keys().any(|member| !present(member)) {
                Arc::make_mut(a)
                    .bindings
                    .retain(|member, _| present(member));
            }
        }
    }
    /// The singer of a finished song, by the rules of the v1 account: the
    /// singer this member already has, else the one of that name, else a new
    /// one. This needs no reply from the cloud, so nobody has to wait for it.
    fn singer(
        &mut self,
        sync: &user_sync::Store,
        uid: &str,
        member: &str,
        requester: &str,
        end: u64,
    ) -> Option<String> {
        let name = sync.member_name(uid, member).unwrap_or(requester);
        let name = user_sync::past_name_key(name);
        let known = self.accounts.get(uid);
        let id = if let Some(id) = known.and_then(|a| a.singer_of(member, &name)) {
            id.to_owned()
        } else {
            if !user_sync::name_ok(&name)
                || known.is_some_and(|a| a.staying().count() >= PROFILE_LIMIT)
            {
                return None;
            }
            let id = self.unique()?;
            let a = Arc::make_mut(self.accounts.entry(uid.to_owned()).or_default());
            a.profiles.insert(
                id.clone(),
                Profile {
                    display_name: name,
                    profile_rev: "0".into(),
                    last_used_ms: end,
                    ..Default::default()
                },
            );
            id
        };
        let a = Arc::make_mut(self.accounts.get_mut(uid)?);
        a.bindings.insert(member.to_owned(), id.clone());
        let p = a.profiles.get_mut(&id)?;
        p.last_used_ms = p.last_used_ms.max(end);
        Some(id)
    }
    #[cfg(feature = "native-host")]
    fn playing(&self) -> impl Iterator<Item = &Play> {
        let rooms = std::iter::once(&self.room)
            .chain(&self.backup)
            .chain(self.archives.values());
        rooms.filter_map(|r| r.rows.get(r.open.as_ref()?))
    }
    /// The singer whom this song would count for. `None` for somebody new.
    #[cfg(feature = "native-host")]
    fn sung_by(&self, sync: &user_sync::Store, uid: &str, p: &Play) -> Option<&str> {
        let member = p.member_id.as_ref()?;
        let name = sync.member_name(uid, member).unwrap_or(&p.requester_name);
        let a = self.accounts.get(uid)?;
        a.singer_of(member, &user_sync::past_name_key(name))
    }
    /// The song that is playing while its singer is deleted does not count.
    #[cfg(feature = "native-host")]
    pub(super) fn disown(&mut self, sync: &user_sync::Store, uid: &str, singer: &str) {
        let theirs = |p| self.sung_by(sync, uid, p) == Some(singer);
        let playing = self.playing().any(theirs);
        if playing {
            self.invalidate_owner();
        }
    }
    /// The songs that are playing and count for this account, of everybody whom
    /// it does not know yet. That of a deleted singer has no owner any more.
    #[cfg(feature = "native-host")]
    fn newcomers(&self, sync: &user_sync::Store, uid: &str) -> impl Iterator<Item = &Play> {
        let songs = self
            .playing()
            .filter(move |p| p.owner.as_deref() == Some(uid));
        songs.filter(|p| p.started_ms > 0).filter(move |p| {
            let who = self.sung_by(sync, uid, p);
            let known = who.and_then(|id| self.accounts.get(uid)?.profiles.get(id));
            known.is_none_or(Profile::local)
        })
    }
    /// The Worker takes no older songs of anybody it hears of after the deletion
    /// of a singer. Somebody new may be singing right now, so it has to hear of
    /// them first. Nobody can compare the times: they come from two clocks.
    #[cfg(feature = "native-host")]
    fn introduce(&mut self, sync: &user_sync::Store, uid: &str) -> Result<(), &'static str> {
        let deletes = |a: &Arc<Account>| {
            let erase = a.delivery.erase.as_ref();
            erase.is_some_and(|e| e.kind == "profile")
        };
        if !self.accounts.get(uid).is_some_and(deletes) {
            return Ok(());
        }
        let new: Vec<_> = self.newcomers(sync, uid).cloned().collect();
        for p in new {
            if let Some(member) = &p.member_id
                && let Some(id) = self.singer(sync, uid, member, &p.requester_name, p.started_ms)
                && let Some(a) = self.accounts.get_mut(uid)
            {
                Arc::make_mut(a).introduce(&id, p.started_ms)?;
            }
        }
        Ok(())
    }
    /// A song that would count for this account is playing.
    #[cfg(feature = "native-host")]
    fn playing_for(&self, uid: &str) -> bool {
        self.playing().any(|p| p.owner.as_deref() == Some(uid))
    }
    pub(super) fn invalidate_owner(&mut self) {
        for room in std::iter::once(&mut self.room)
            .chain(&mut self.backup)
            .chain(self.archives.values_mut())
        {
            if let Some(id) = room.open.clone()
                && let Some(p) = Arc::make_mut(room).rows.get_mut(&id)
            {
                p.owner = None;
            }
        }
    }
    pub(super) fn start(
        &mut self,
        sync: &user_sync::Store,
        member: Option<&str>,
        item: &PlaylistItem,
        key: &str,
        generation: u64,
        now: f64,
    ) {
        self.initialize(false);
        if self.room.session_id.is_empty() {
            return;
        }
        let Some(event_id) = self.unique() else {
            return;
        };
        let member = member.filter(|m| !m.is_empty() && !self.room.unbound.contains(&item.id));
        let owner = member
            .and(sync.active.as_ref())
            .filter(|_| !item.media_source.is_local() && sync.records_locally())
            .cloned();
        let room = Arc::make_mut(&mut self.room);
        room.open = Some(event_id.clone());
        room.rows.insert(
            event_id.clone(),
            Play {
                event_id,
                item_id: item.id.clone(),
                incarnation: item.item_incarnation_id.clone(),
                playback_generation: generation,
                member_id: member.map(str::to_owned),
                requester_name: item.requester_name.clone(),
                key: key.to_owned(),
                title: if item.title.is_empty() {
                    item.display_title.clone()
                } else {
                    item.title.clone()
                },
                cover_url: item.cover_url.clone(),
                owner_name: item.owner_name.clone(),
                bvid: item.bvid.clone(),
                page: item.page,
                started_ms: ms(now),
                ended_ms: None,
                end_offset_min: None,
                tzid: None,
                qualified: false,
                owner,
            },
        );
        self.touch();
    }
    pub(super) fn rebind(&mut self, item: Option<&PlaylistItem>, generation: u64) {
        let Some(id) = self.room.open.clone() else {
            return;
        };
        let room = Arc::make_mut(&mut self.room);
        if let Some(p) = room.rows.get_mut(&id)
            && let Some(item) = item.filter(|i| {
                i.id == p.item_id
                    && i.bvid == p.bvid
                    && i.page == p.page
                    && match &i.media_source {
                        MediaSource::Local { .. } => {
                            i.media_source.local_key().as_ref() == Some(&p.key)
                        }
                        MediaSource::YouTube { .. } | MediaSource::Bilibili => {
                            !p.key.starts_with("local:")
                        }
                    }
            })
        {
            p.incarnation = item.item_incarnation_id.clone();
            p.playback_generation = generation;
        } else {
            room.open = None;
        }
    }
    pub(super) fn qualify(&mut self, item: &PlaylistItem, generation: u64) -> bool {
        // The public played row can still accept a late threshold report.
        // Account eligibility freezes at authoritative end, as in v1. A
        // finalized event may already have been uploaded. Never reopen it.
        if let Some(id) = self.room.open.clone()
            && let Some(p) = Arc::make_mut(&mut self.room).rows.get_mut(&id)
            && p.item_id == item.id
            && p.incarnation == item.item_incarnation_id
            && p.playback_generation == generation
        {
            return !std::mem::replace(&mut p.qualified, true);
        }
        false
    }
    pub(super) fn finish(
        &mut self,
        sync: &user_sync::Store,
        item: &PlaylistItem,
        generation: u64,
        now: f64,
    ) {
        let Some(id) = self.room.open.clone() else {
            return;
        };
        let Some(p) = self.room.rows.get(&id) else {
            return;
        };
        if p.item_id != item.id
            || p.incarnation != item.item_incarnation_id
            || p.playback_generation != generation
        {
            return;
        }
        let end = ms(now);
        let owner = p
            .owner
            .clone()
            .filter(|uid| sync.active.as_ref() == Some(uid) && sync.records_locally())
            .zip(p.member_id.clone());
        let room = Arc::make_mut(&mut self.room);
        room.open = None;
        let p = room.rows.get_mut(&id).expect("open private play");
        p.owner = None;
        p.ended_ms = Some(end);
        p.tzid = iana_time_zone::get_timezone().ok();
        p.end_offset_min = chrono::DateTime::from_timestamp_millis(end as i64)
            .map(|t| (t.with_timezone(&chrono::Local).offset().local_minus_utc() / 60) as i16)
            .filter(|n| (-840..=840).contains(n));
        // EOS does not rewrite the queue backup. A later restore must not
        // reopen its copy of an event already finalized in this room.
        if let Some(backup) = &mut self.backup
            && backup.session_id == room.session_id
            && backup.open.as_ref() == Some(&id)
        {
            let backup = Arc::make_mut(backup);
            backup.open = None;
            backup.rows.insert(id.clone(), p.clone());
        }
        self.revision = self.revision.saturating_add(1);
        if end < p.started_ms || p.started_ms == 0 || end > MAX_SAFE_JSON_INTEGER {
            self.error = Some(Problem::ClockReversed);
            return;
        }
        let Some((uid, member)) = owner
            .filter(|_| item.media_source.is_bilibili() && p.qualified && song(&p.bvid, p.page))
        else {
            return;
        };
        let mut event = Event {
            event_id: id.clone(),
            session_id: room.session_id.clone(),
            partial_session: room.partial_since_upgrade,
            singer_id: String::new(),
            consent_id: String::new(),
            consent_rev: CONSENT_REV.into(),
            bvid: p.bvid.clone(),
            page: p.page as u16,
            started_ms: p.started_ms,
            ended_ms: end,
            end_offset_min: p.end_offset_min,
            tzid: p.tzid.clone(),
            qualified: true,
            rule: "progress_50_v1".into(),
            origin: "native_v2".into(),
        };
        let requester = p.requester_name.clone();
        let Some(singer) = self.singer(sync, &uid, &member, &requester, end) else {
            if let Some(a) = self.accounts.get_mut(&uid) {
                let d = &mut Arc::make_mut(a).delivery;
                d.dropped = d.dropped.saturating_add(1);
            }
            return;
        };
        event.sung_by(&singer);
        let a = Arc::make_mut(self.accounts.get_mut(&uid).expect("account of the singer"));
        a.draft.entry(id).or_insert(event);
    }
}

impl Event {
    fn sung_by(&mut self, singer: &str) {
        self.singer_id = singer.into();
        self.consent_id = singer.into();
    }
}
impl Account {
    /// Everybody except those the user has deleted.
    pub(super) fn staying(&self) -> impl Iterator<Item = (&String, &Profile)> {
        self.profiles.iter().filter(|(_, p)| !p.leaving)
    }
    /// No room for another singer. This Host knows everybody in the cloud.
    #[cfg(feature = "native-host")]
    pub(super) fn full(&self) -> bool {
        self.staying().count() >= PROFILE_LIMIT
    }
    fn singer_of(&self, member: &str, name: &str) -> Option<&str> {
        if let Some(id) = self.bindings.get(member) {
            return Some(id);
        }
        self.staying()
            .filter(|(_, p)| user_sync::past_name_key(&p.display_name) == name)
            .max_by_key(|(id, p)| (p.last_used_ms, *id))
            .map(|(id, _)| id.as_str())
    }
    #[cfg(any(test, feature = "native-host"))]
    fn has_unsent(&self) -> bool {
        !self.draft.is_empty()
            || !self.sealed.is_empty()
            || !self.bindings.is_empty()
            || self.profiles.values().any(Profile::local)
    }
    /// Keeps only what the Worker has.
    #[cfg(any(test, feature = "native-host"))]
    fn forget_unsent(&mut self) {
        self.draft.clear();
        self.sealed.clear();
        self.drop_unused();
        self.bindings.clear();
    }
    /// A singer that only this Host knows exists for what waits here.
    #[cfg(any(test, feature = "native-host"))]
    pub(super) fn drop_unused(&mut self) {
        let batches = self.sealed.iter().chain(&self.awaiting_pull);
        let sent = batches.flat_map(|b| &b.parents.profiles);
        let songs = self.draft.values().map(|e| &e.singer_id);
        let used: BTreeSet<_> = songs.chain(sent.map(|p| &p.singer_id)).collect();
        self.profiles
            .retain(|id, p| !p.local() || used.contains(id));
        self.bindings.retain(|_, id| self.profiles.contains_key(id));
    }
}

// Internal boundary for the authenticated upload and the Host
// settings. No public request or Remote can mutate this partition directly.
#[cfg(any(test, feature = "native-host"))]
#[allow(dead_code)]
impl AppState {
    pub(crate) fn stats_v2_store(&self) -> Option<&Store> {
        self.data.as_ref()?.stats_v2.as_ref()
    }
    pub(crate) fn stats_v2_change<T>(
        &mut self,
        uid: &str,
        generation: u64,
        f: impl FnOnce(&mut Account) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        self.change_stats(uid, generation, |s| {
            f(Arc::make_mut(s.accounts.entry(uid.to_owned()).or_default()))
        })
    }
    fn change_stats<T>(
        &mut self,
        uid: &str,
        generation: u64,
        f: impl FnOnce(&mut Store) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        let mut next = self.data.clone().ok_or("state_unavailable")?;
        if !decimal(uid)
            || next.user_sync.active.as_deref() != Some(uid)
            || next.user_sync.generation != generation
        {
            return Err("account_changed");
        }
        let store = next.stats_v2.as_mut().ok_or("stats_unavailable")?;
        let result = f(store)?;
        let previous = self.stats_v2_store().ok_or("stats_unavailable")?;
        // A new epoch, a missing singer or another name retires the handles of
        // the old list. A delayed confirmation must not reach somebody else.
        if let (Some(old), Some(new)) = (previous.accounts.get(uid), store.accounts.get(uid))
            && (old.epoch != new.epoch
                || old.profiles.iter().any(|(id, p)| {
                    new.profiles
                        .get(id)
                        .is_none_or(|n| n.display_name != p.display_name)
                }))
        {
            store.access_revision = store.access_revision.saturating_add(1);
        }
        #[cfg(feature = "native-host")]
        let moved = self.stats_enabled()
            && previous
                .accounts
                .get(uid)
                .zip(store.accounts.get_mut(uid))
                .is_some_and(|(old, new)| {
                    let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
                    singers::follow_names(old, new, &mut next.user_sync, now)
                });
        if !store.valid() {
            return Err("invalid_stats_record");
        }
        store.touch();
        self.persist_native(&next).map_err(|e| e.kind)?;
        #[cfg(feature = "native-host")]
        self.observe_stats(&next);
        self.data = Some(next);
        #[cfg(feature = "native-host")]
        {
            self.native_session.revision += 1;
            if moved {
                self.stats_keep_names();
            }
        }
        Ok(result)
    }
}
