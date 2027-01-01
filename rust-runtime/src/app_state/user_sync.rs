// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Private account checkpoint. Remote sharing projects only opted-in names and their room aliases.
use super::*;
#[cfg(feature = "native-host")]
mod restore;
#[cfg(test)]
mod tests;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

pub(crate) fn decimal(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn uuid4(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}
pub(crate) fn id() -> Option<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).ok()?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let hex = u128::from_be_bytes(b);
    let s = format!("{hex:032x}");
    Some(format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    ))
}
pub(crate) fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars().count() <= 24
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Singer {
    pub singer_id: String,
    pub display_name: String,
    pub name_updated_at: u64,
    pub last_used_at: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Song {
    pub event_id: String,
    pub singer_id: String,
    pub bvid: String,
    pub page: i64,
    pub ended_at: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Favlist {
    pub media_id: String,
    pub imported_at: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub source_uid: String,
    pub added_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Rows {
    pub singers: Vec<Singer>,
    pub songs: Vec<Song>,
    pub favlists: Vec<Favlist>,
    pub sources: Vec<Source>,
}
/// Shared by the previous-name list and provisional profile matching on restore.
/// Two cloud profiles keep their own IDs even if listed under the same name.
/// Compare canonical composition (NFC) without surrounding whitespace. Width,
/// case, compatibility forms and joiners still tell names apart.
pub(crate) fn past_name_key(name: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfc()
        .normalize(name.trim())
        .into_owned()
}
fn latest<T>(rows: &mut Vec<T>, limit: usize, key: impl Fn(&T) -> (u64, &str)) {
    rows.sort_unstable_by(|a, b| key(b).cmp(&key(a)));
    rows.truncate(limit);
}
impl Rows {
    /// One profile per previous name, most recently used name first. Among
    /// profiles with the same name the one chosen is, deterministically, a
    /// profile already bound to a present room member (so that binding stays
    /// usable), else the most recently used one (then the larger id).
    pub fn past_names(&self, bound: impl Fn(&Singer) -> bool) -> Vec<&Singer> {
        self.past_name_groups()
            .into_iter()
            .map(|group| group.iter().copied().find(|s| bound(s)).unwrap_or(group[0]))
            .collect()
    }
    fn past_name_groups(&self) -> Vec<Vec<&Singer>> {
        let mut order: Vec<&Singer> = self.singers.iter().collect();
        order.sort_by(|a, b| (b.last_used_at, &b.singer_id).cmp(&(a.last_used_at, &a.singer_id)));
        let mut groups: Vec<Vec<&Singer>> = Vec::new();
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for singer in order {
            match index.entry(past_name_key(&singer.display_name)) {
                std::collections::hash_map::Entry::Occupied(entry) => {
                    groups[*entry.get()].push(singer);
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(groups.len());
                    groups.push(vec![singer]);
                }
            }
        }
        groups
    }
    pub fn count(&self) -> usize {
        self.singers.len() + self.songs.len() + self.favlists.len() + self.sources.len()
    }
    fn singer(&mut self, input: &Singer) {
        let mut s = input.clone();
        s.display_name = icu_normalizer::ComposingNormalizerBorrowed::new_nfc()
            .normalize(&s.display_name)
            .into_owned();
        if let Some(old) = self.singers.iter_mut().find(|x| x.singer_id == s.singer_id) {
            if (s.name_updated_at, &s.display_name) > (old.name_updated_at, &old.display_name) {
                old.display_name.clone_from(&s.display_name);
                old.name_updated_at = s.name_updated_at;
            }
            old.last_used_at = old.last_used_at.max(s.last_used_at);
        } else if self.singers.len() < 30 {
            self.singers.push(s);
        }
        latest(&mut self.singers, 30, |s| (s.last_used_at, &s.singer_id));
    }
    fn merge(&mut self, rhs: &Rows) {
        for s in &rhs.singers {
            self.singer(s);
        }
        let mut ids: HashSet<_> = self.songs.iter().map(|s| s.event_id.clone()).collect();
        self.songs.extend(
            rhs.songs
                .iter()
                .filter(|s| ids.insert(s.event_id.clone()))
                .cloned(),
        );
        latest(&mut self.songs, 10000, |s| (s.ended_at, &s.event_id));
        for f in &rhs.favlists {
            if let Some(old) = self.favlists.iter_mut().find(|x| x.media_id == f.media_id) {
                old.imported_at = old.imported_at.max(f.imported_at);
            } else {
                self.favlists.push(f.clone());
            }
        }
        latest(&mut self.favlists, 50, |f| (f.imported_at, &f.media_id));
        for s in &rhs.sources {
            if let Some(old) = self
                .sources
                .iter_mut()
                .find(|x| x.source_uid == s.source_uid)
            {
                old.added_at = old.added_at.max(s.added_at);
            } else {
                self.sources.push(s.clone());
            }
        }
        latest(&mut self.sources, 500, |s| (s.added_at, &s.source_uid));
    }
    #[cfg(any(feature = "native-host", test))]
    fn remove(&mut self, id: &str) {
        self.singers.retain(|s| s.singer_id != id);
        self.songs.retain(|s| s.singer_id != id);
    }
    pub(crate) fn merge_body(&self) -> Value {
        let mut body = json!(self);
        body.as_object_mut()
            .unwrap()
            .retain(|_, rows| rows.as_array().is_some_and(|v| !v.is_empty()));
        body
    }
    fn batches(self) -> VecDeque<Rows> {
        // Begin with {}. Charge a field name, colon and array brackets only for the first row.
        let mut bytes = 2;
        let mut result = VecDeque::new();
        let mut batch = Self::default();
        macro_rules! append {
            ($field:ident) => {
                for row in self.$field {
                    let len = serde_json::to_vec(&row).unwrap().len();
                    let field_bytes = |batch: &Rows| {
                        if batch.$field.is_empty() {
                            stringify!($field).len() + 5 + usize::from(batch.count() > 0)
                        } else {
                            1
                        }
                    };
                    if batch.count() >= 512 || bytes + len + field_bytes(&batch) > 128 * 1024 {
                        result.push_back(std::mem::take(&mut batch));
                        bytes = 2;
                    }
                    bytes += len + field_bytes(&batch);
                    batch.$field.push(row);
                }
            };
        }
        append!(singers);
        append!(songs);
        append!(favlists);
        append!(sources);
        if batch.count() > 0 {
            result.push_back(batch);
        }
        result
    }
    pub fn valid(&self) -> bool {
        self.fields_valid()
            && self
                .songs
                .iter()
                .all(|s| self.singers.iter().any(|v| v.singer_id == s.singer_id))
    }
    fn fields_valid(&self) -> bool {
        let time = |n| n > 0 && n <= MAX_SAFE_JSON_INTEGER;
        self.singers.len() <= 30
            && self.songs.len() <= 10000
            && self.favlists.len() <= 50
            && self.sources.len() <= 500
            && self.singers.iter().all(|s| {
                uuid4(&s.singer_id)
                    && name_ok(&s.display_name)
                    && time(s.name_updated_at)
                    && time(s.last_used_at)
            })
            && self.songs.iter().all(|s| {
                uuid4(&s.event_id)
                    && uuid4(&s.singer_id)
                    && bv(&s.bvid)
                    && (1..=10000).contains(&s.page)
                    && time(s.ended_at)
            })
            && self
                .favlists
                .iter()
                .all(|f| decimal(&f.media_id) && time(f.imported_at))
            && self
                .sources
                .iter()
                .all(|s| decimal(&s.source_uid) && time(s.added_at))
    }
}
fn bv(s: &str) -> bool {
    s.len() == 12 && s.starts_with("BV") && s[2..].bytes().all(|c| c.is_ascii_alphanumeric())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Account {
    pub disabled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allow_remote_names: bool,
    pub view: Rows,
    draft: Rows,
    pub sealed: VecDeque<Rows>,
    pub bindings: BTreeMap<String, String>,
    // Persist server deadlines. Older checkpoints mixed both kinds of wait;
    // honor an unexpired legacy deadline conservatively.
    pub retry_at: u64,
    #[serde(skip)]
    pub network_retry_at: u64,
    // Monotonic limits cannot be extended by rolling the wall clock back.
    #[serde(skip)]
    server_until: Option<Instant>,
    #[serde(skip)]
    pub background_until: Option<Instant>,
    pub failures: u32,
    pub pending_delete: Option<String>,
    pub needs_pull: bool,
    pub(super) confirmed_singers: std::collections::BTreeSet<String>,
}
impl Account {
    // In checkpoint v5 the historical songs and sealed batches have dedicated
    // segments. Do not clone their payload on a previous-name update.
    pub(crate) fn without_song_parts(&self) -> Self {
        Self {
            disabled: self.disabled,
            allow_remote_names: self.allow_remote_names,
            view: Rows {
                singers: self.view.singers.clone(),
                favlists: self.view.favlists.clone(),
                sources: self.view.sources.clone(),
                songs: Vec::new(),
            },
            draft: self.draft.clone(),
            sealed: Default::default(),
            bindings: self.bindings.clone(),
            retry_at: self.retry_at,
            network_retry_at: self.network_retry_at,
            server_until: self.server_until,
            background_until: self.background_until,
            failures: self.failures,
            pending_delete: self.pending_delete.clone(),
            needs_pull: self.needs_pull,
            confirmed_singers: self.confirmed_singers.clone(),
        }
    }
    pub fn seal(&mut self) {
        self.sealed
            .extend(std::mem::take(&mut self.draft).batches());
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn restore(&mut self, mut cloud: Rows) {
        // The caller settles pending writes (including item ownership) before merging.
        debug_assert!(self.pending_delete.is_none());
        self.clear_waits();
        self.needs_pull = false;
        let confirmed: std::collections::BTreeSet<_> =
            cloud.singers.iter().map(|s| s.singer_id.clone()).collect();
        for removed in
            std::mem::replace(&mut self.confirmed_singers, confirmed.clone()).difference(&confirmed)
        {
            self.remove(removed);
        }
        let mut known: HashSet<_> = cloud.singers.iter().map(|s| s.singer_id.clone()).collect();
        for batch in self
            .sealed
            .iter_mut()
            .chain(std::iter::once(&mut self.draft))
        {
            known.extend(batch.singers.iter().map(|s| s.singer_id.clone()));
            batch.songs.retain(|s| known.contains(&s.singer_id));
        }
        self.sealed.retain(|b| b.count() > 0);
        for batch in &self.sealed {
            cloud.merge(batch);
        }
        cloud.merge(&self.draft);
        self.bindings
            .retain(|_, id| cloud.singers.iter().any(|s| &s.singer_id == id));
        cloud
            .songs
            .retain(|s| cloud.singers.iter().any(|v| v.singer_id == s.singer_id));
        self.view = cloud;
    }
    #[cfg(feature = "native-host")]
    pub fn acknowledge(&mut self, batch: &Rows) {
        self.confirmed_singers
            .extend(batch.singers.iter().map(|s| s.singer_id.clone()));
        self.sealed.pop_front();
        self.reset_failures();
    }
    pub fn record(&mut self, rows: Rows) {
        // Already attributed plays can end during HTTP. Keep them in the frozen
        // outbox too, so rejection cannot lose a performance.
        self.view.merge(&rows);
        self.draft.merge(&rows);
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn rename(&mut self, id: &str, name: &str, now: u64) -> bool {
        let Some(mut singer) = self
            .view
            .singers
            .iter()
            .find(|s| s.singer_id == id)
            .cloned()
        else {
            return false;
        };
        if !name_ok(name) {
            return false;
        }
        singer.display_name = name.into();
        singer.name_updated_at = now.max(singer.name_updated_at + 1);
        self.view.singer(&singer);
        self.draft.singer(&singer);
        true
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn remove(&mut self, id: &str) {
        self.confirmed_singers.remove(id);
        self.view.remove(id);
        self.draft.remove(id);
        for batch in &mut self.sealed {
            batch.remove(id);
        }
        self.sealed.retain(|b| b.count() > 0);
        self.bindings.retain(|_, v| v != id);
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn prepare_delete(&mut self, id: &str) {
        // Delivery checks this durable barrier before reading the next batch.
        debug_assert!(self.pending_delete.is_none());
        self.pending_delete = Some(id.into());
    }
    #[cfg(feature = "native-host")]
    pub(crate) fn pending_songs(&self) -> impl Iterator<Item = &Song> {
        self.sealed
            .iter()
            .chain([&self.draft])
            .flat_map(|r| &r.songs)
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn was_confirmed(&self, id: &str) -> bool {
        self.confirmed_singers.contains(id)
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn finish_delete(&mut self, removed: bool) -> Option<String> {
        let id = self.pending_delete.take()?;
        if !removed {
            return None;
        }
        if id.is_empty() {
            self.clear_records();
        } else {
            self.remove(&id);
            if self.sealed.is_empty() && !self.needs_pull {
                self.reset_failures();
            }
        }
        Some(id)
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn clear_records(&mut self) {
        *self = Self {
            allow_remote_names: self.allow_remote_names,
            disabled: self.disabled,
            ..Self::default()
        };
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn disable(&mut self) {
        self.disabled = true;
        self.draft = Rows::default();
        self.sealed.clear();
        self.failures = 0;
        self.network_retry_at = 0;
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn reset_failures(&mut self) {
        self.failures = 0;
        self.clear_waits();
    }
    #[cfg(any(feature = "native-host", test))]
    fn clear_waits(&mut self) {
        self.network_retry_at = 0;
        self.retry_at = 0;
        self.server_until = None;
        self.background_until = None;
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn set_retry_after(&mut self, now: u64, delay: u64) {
        let delay = delay.min(3_600_000);
        self.retry_at = if delay == 0 {
            0
        } else {
            now.saturating_add(delay)
        };
        self.server_until = Some(Instant::now() + std::time::Duration::from_millis(delay));
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn server_wait(&self, now: u64) -> u64 {
        let wall = self.retry_at.saturating_sub(now);
        self.server_until.map_or(wall, |until| {
            wall.min(
                until
                    .saturating_duration_since(Instant::now())
                    .as_nanos()
                    .div_ceil(1_000_000) as u64,
            )
        })
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn failed(&mut self, now: u64, after: u64) {
        self.failures = self.failures.saturating_add(1);
        self.network_retry_at = now.saturating_add(1000 << self.failures.min(12));
        if after > 0 {
            self.set_retry_after(now, after);
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Attribution {
    uid: String,
    singer_id: String,
    event_id: String,
}
// Bound to the current login only. A checkpoint carries the question
// (pending_delete), never permission to issue another destructive write.
#[cfg(feature = "native-host")]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Deletion {
    pub id: u64,
    pub result: Option<&'static str>,
    pub retries_left: u8,
    pub next: Option<Instant>,
    pub step: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Store {
    #[cfg(feature = "native-host")]
    #[serde(skip)]
    pub(crate) restore_guards: Arc<BTreeMap<String, restore::Guards>>,
    #[cfg(feature = "native-host")]
    #[serde(skip)]
    pub deletion: Deletion,
    // Snapshot reads greatly outnumber changes. Invalidate before mutable
    // account access or a switch, not on unrelated room/snapshot revisions.
    #[cfg(feature = "native-host")]
    #[serde(skip)]
    pub(crate) unsent: std::sync::OnceLock<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub suppress_remote_names_prompt: bool,
    #[serde(skip)]
    pub qr_prompt: bool,
    pub accounts: BTreeMap<String, Arc<Account>>,
    pub(super) items: BTreeMap<String, Attribution>,
    #[serde(skip)]
    pub active: Option<String>,
    #[serde(skip)]
    pub login_expired: bool,
    #[serde(skip)]
    pub generation: u64,
    #[serde(skip)]
    pub root: String,
    /// The library has the account statistics, so v1 learns no new names.
    #[serde(skip)]
    pub(super) upgraded: bool,
    #[serde(skip)]
    pub status: String,
    // Last successfully installed v1 image or acknowledged upload, in memory only.
    #[serde(skip)]
    pub history_sync: BTreeMap<String, u64>,
}
impl Store {
    pub(crate) fn is_empty(&self) -> bool {
        self.accounts.is_empty() && self.items.is_empty() && !self.suppress_remote_names_prompt
    }
    pub(super) fn checkpoint(&self) -> Self {
        Self {
            suppress_remote_names_prompt: self.suppress_remote_names_prompt,
            accounts: self.accounts.clone(),
            items: self.items.clone(),
            ..Default::default()
        }
    }
    pub(super) fn validate(&self) -> bool {
        self.accounts.iter().all(|(uid, a)| {
            decimal(uid)
                && a.view.valid()
                && a.draft.fields_valid()
                && a.sealed.iter().all(|b| {
                    (1..=512).contains(&b.count())
                        && b.fields_valid()
                        && serde_json::to_vec(&b.merge_body()).is_ok_and(|v| v.len() <= 128 * 1024)
                })
                && a.bindings.values().all(|id| uuid4(id))
                && a.pending_delete
                    .as_deref()
                    .is_none_or(|id| id.is_empty() || uuid4(id))
        }) && self
            .items
            .values()
            .all(|v| decimal(&v.uid) && uuid4(&v.singer_id) && uuid4(&v.event_id))
    }
    #[cfg(feature = "native-host")]
    pub(super) fn durable_eq(&self, other: &Self) -> bool {
        self.items == other.items
            && self.accounts == other.accounts
            && self.suppress_remote_names_prompt == other.suppress_remote_names_prompt
    }
    #[cfg(feature = "native-host")]
    pub fn note_history_sync(&mut self, now: u64) {
        if let Some(uid) = &self.active {
            self.history_sync.insert(uid.clone(), now);
        }
    }
    #[cfg(feature = "native-host")]
    pub fn label(&self) -> &str {
        if self.root.is_empty() {
            "unconfigured"
        } else if self.login_expired {
            "signedOut"
        } else if self
            .active
            .as_ref()
            .and_then(|u| self.accounts.get(u))
            .is_some_and(|a| a.disabled)
        {
            "disabled"
        } else {
            &self.status
        }
    }
    pub fn account_mut(&mut self) -> Option<&mut Account> {
        #[cfg(feature = "native-host")]
        self.unsent.take();
        Some(Arc::make_mut(
            self.accounts.entry(self.active.clone()?).or_default(),
        ))
    }
    pub fn shared_account(&self) -> Option<&Account> {
        self.active
            .as_ref()
            .and_then(|uid| self.accounts.get(uid))
            .filter(|a| self.enabled() && a.allow_remote_names)
            .map(Arc::as_ref)
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn login_prompt(&mut self, qr_completed: bool) {
        self.qr_prompt = qr_completed && self.enabled() && !self.suppress_remote_names_prompt;
    }
    pub fn enabled(&self) -> bool {
        !self.login_expired && self.records_locally()
    }
    pub(crate) fn records_locally(&self) -> bool {
        !self.root.is_empty()
            && self
                .active
                .as_ref()
                .is_some_and(|uid| !self.accounts.get(uid).is_some_and(|a| a.disabled))
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn singer_capacity_reached(&self) -> bool {
        self.enabled()
            && self
                .active
                .as_ref()
                .and_then(|uid| self.accounts.get(uid))
                .is_some_and(|a| a.view.singers.len() >= 30)
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn resume_retry_limits(&mut self, now: u64) {
        // Restore all accounts once at startup, including inactive legacy ones.
        for a in self.accounts.values_mut() {
            if a.retry_at > 0 && a.server_until.is_none() {
                let remaining = a.retry_at.saturating_sub(now);
                Arc::make_mut(a).set_retry_after(now, remaining);
            }
        }
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn login(&mut self, uid: Option<String>, status: &str) {
        #[cfg(feature = "native-host")]
        {
            self.deletion = Deletion::default();
        }
        self.generation += 1;
        self.login_expired = false;
        self.qr_prompt = false;
        if uid.is_none() && status == "pending" {
            // A legacy cookie may identify the owner only after nav resolves.
            self.active = None;
            self.status = status.into();
            return;
        }
        self.resolve_identity(uid, status);
    }
    #[cfg(any(feature = "native-host", test))]
    pub fn resolve_identity(&mut self, uid: Option<String>, status: &str) {
        self.items.retain(|_, v| Some(&v.uid) == uid.as_ref());
        self.active = uid;
        self.status = status.to_owned();
        #[cfg(feature = "native-host")]
        self.resume_delete();
    }
    #[cfg(feature = "native-host")]
    pub fn resume_delete(&mut self) {
        self.unsent.take();
        // A new login can recover a question, never permission to replay it.
        self.deletion = Deletion {
            id: u64::from(self.enabled() && self.pending_target().is_some()),
            ..Default::default()
        };
    }
    #[cfg(feature = "native-host")]
    pub fn begin_delete(&mut self, target: &str) -> u64 {
        self.account_mut().unwrap().prepare_delete(target);
        self.deletion = Deletion {
            id: self.deletion.id + 1,
            ..Default::default()
        };
        self.deletion.id
    }
    #[cfg(feature = "native-host")]
    pub fn cancel_items(&mut self, singer: Option<&str>) {
        self.items.retain(|_, v| {
            Some(&v.uid) != self.active.as_ref() || singer.is_some_and(|s| s != v.singer_id)
        });
    }
    #[cfg(feature = "native-host")]
    pub fn pending_target(&self) -> Option<&str> {
        self.accounts
            .get(self.active.as_ref()?)?
            .pending_delete
            .as_deref()
    }
    #[cfg(feature = "native-host")]
    pub fn project_delete(&self, value: &mut serde_json::Value) {
        if !self.enabled() {
            return;
        }
        value["delete_id"] = self.deletion.id.into();
        let count = self.unsent.get_or_init(|| {
            let Some(a) = self.active.as_ref().and_then(|uid| self.accounts.get(uid)) else {
                return 0;
            };
            a.sealed
                .iter()
                .chain(std::iter::once(&a.draft))
                .flat_map(|rows| &rows.songs)
                .map(|song| song.event_id.as_str())
                .collect::<HashSet<_>>()
                .len()
        });
        value["unsent_songs"] = (*count).into();
        if let Some(state) = self
            .pending_target()
            .map(|_| "pending")
            .or(self.deletion.result)
        {
            value["delete_state"] = state.into();
        }
    }
    #[cfg(feature = "native-host")]
    pub fn finish_delete(&mut self, removed: bool) -> Option<String> {
        self.pending_target()?;
        if removed {
            self.remember_deleted();
        }
        self.deletion = Deletion {
            id: self.deletion.id,
            result: Some(if removed { "removed" } else { "kept" }),
            ..Default::default()
        };
        let account = self.account_mut()?;
        let id = account.finish_delete(removed)?;
        self.settled_status();
        self.cancel_items((!id.is_empty()).then_some(id.as_str()));
        Some(id)
    }
    #[cfg(feature = "native-host")]
    pub fn settled_status(&mut self) {
        let a = self.account_mut().unwrap();
        if a.sealed.is_empty() && !a.needs_pull {
            a.reset_failures();
            self.status = "ready".into();
        } else {
            self.status = "retry".into();
        }
    }
    /// The previous name that this room member uses.
    pub(super) fn member_name(&self, uid: &str, member: &str) -> Option<&str> {
        let a = self.accounts.get(uid)?;
        let id = a.bindings.get(member)?;
        let singer = a.view.singers.iter().find(|s| s.singer_id == *id)?;
        Some(&singer.display_name)
    }
    // Previous names remain in v1. This records no play. After the upgrade the
    // statistics know who sang. A new name here could only bring somebody back
    // who was deleted in the meantime, or take one of the 30 places.
    pub(super) fn remember_requester(
        &mut self,
        member: &str,
        name: &str,
        now: u64,
    ) -> Option<String> {
        if !self.records_locally() {
            return None;
        }
        let upgraded = self.upgraded;
        let a = self.account_mut()?;
        let name = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(name.trim());
        let existing = a
            .bindings
            .get(member)
            .and_then(|id| a.view.singers.iter().find(|s| s.singer_id == *id))
            .or_else(|| a.view.singers.iter().find(|s| s.display_name == name));
        let singer = if let Some(s) = existing {
            let mut s = s.clone();
            s.last_used_at = s.last_used_at.max(now);
            s
        } else {
            if upgraded || !name_ok(&name) || a.view.singers.len() >= 30 {
                return None;
            }
            let singer_id = id()?;
            Singer {
                singer_id,
                display_name: name.into_owned(),
                name_updated_at: now,
                last_used_at: now,
            }
        };
        // A pending deletion blocks delivery, not attribution. A refusal must
        // preserve even new requests and new members during a pending clear.
        a.bindings.insert(member.into(), singer.singer_id.clone());
        a.draft.singer(&singer);
        a.view.singer(&singer);
        Some(singer.singer_id)
    }
    pub(super) fn request(&mut self, item: &str, member: &str, name: &str, now: u64) {
        let Some(singer_id) = self.remember_requester(member, name, now) else {
            return;
        };
        if let Some(event_id) = id() {
            self.items.insert(
                item.into(),
                Attribution {
                    uid: self.active.clone().unwrap(),
                    singer_id,
                    event_id,
                },
            );
        }
    }
    pub(super) fn ended(&mut self, entry: &SessionPlayedEntry, now: u64) {
        let Some(who) = self.items.remove(&entry.item_id) else {
            return;
        };
        // While a legacy login awaits nav, only an existing request knows its owner.
        if self.root.is_empty()
            || !entry.source().is_bilibili()
            || self.active.as_ref().is_some_and(|uid| uid != &who.uid)
            || !entry.threshold_reached
            || !bv(&entry.bvid)
            || !(1..=10000).contains(&entry.page)
        {
            return;
        }
        let Some(account) = self.accounts.get_mut(&who.uid) else {
            return;
        };
        if account.disabled
            || !account
                .view
                .singers
                .iter()
                .any(|s| s.singer_id == who.singer_id)
        {
            return;
        }
        #[cfg(feature = "native-host")]
        self.unsent.take();
        Arc::make_mut(account).record(Rows {
            songs: vec![Song {
                event_id: who.event_id,
                singer_id: who.singer_id,
                bvid: entry.bvid.clone(),
                page: entry.page,
                ended_at: now,
            }],
            ..Rows::default()
        });
    }
}
