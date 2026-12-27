// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Immutable, per-UID outbox records. No credentials, room names or member IDs on the wire.
use super::*;

const PILOT_ROWS: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IdleMark {
    pub last_event: Option<String>,
    pub cycle: u64,
    pub fired: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parents {
    pub profiles: Vec<WriteProfile>,
    pub consents: Vec<Grant>,
    pub favlists: Vec<()>,
    pub sources: Vec<()>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteProfile {
    pub singer_id: String,
    pub display_name: String,
    pub expected_profile_rev: String,
    pub last_used_ms: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    pub consent_id: String,
    pub singer_id: String,
    pub consent_rev: String,
    pub scope: String,
    pub policy_version: String,
    pub granted_ms: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Failure {
    EpochChanged,
    ConsentCapacity,
    ProfileCapacity,
    RevisionChanged,
    ConsentRevoked,
    EventConflict,
    BatchConflict,
    InvalidEvent,
    InvalidRecord,
    NotFound,
    Unavailable,
    RateLimited,
    Blocked,
    /// Another Host has given the singer another name since the confirmation.
    Renamed,
}
impl Failure {
    /// The Worker will refuse this batch every time, and wrote none of it.
    #[cfg(feature = "native-host")]
    fn permanent(self) -> bool {
        matches!(
            self,
            Self::InvalidEvent | Self::ConsentRevoked | Self::EventConflict
        )
    }
}

pub(super) const UNMET_LIMIT: usize = 200;
/// Retries take about five minutes in all.
#[cfg(feature = "native-host")]
const ERASE_TRIES: u32 = 10;
/// A confirmed deletion that has not started, because another one is not done.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Waiting {
    /// The singer, or None for the whole account.
    pub key: Option<String>,
    /// The name of the singer at the confirmation. None if v1 is done already.
    pub name: Option<String>,
    /// Names that v1 still has for the singer from before a rename.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub old_names: BTreeSet<String>,
    pub confirmed_ms: u64,
    /// How often something else was changed in the account first.
    #[serde(default)]
    pub tries: u32,
}
impl From<Erase> for Waiting {
    fn from(e: Erase) -> Self {
        Self {
            key: e.key,
            name: e.name,
            old_names: e.old_names,
            confirmed_ms: e.confirmed_ms,
            tries: e.tries,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Erase {
    pub request_id: String,
    pub epoch: String,
    pub expected_rev: String,
    pub kind: String,
    pub key: Option<String>,
    /// When the user confirmed. It ends what is deleted, however late the
    /// Worker hears of it.
    #[serde(default)]
    pub confirmed_ms: u64,
    /// For the v1 half, if the singer is no longer known here by then. Private.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub old_names: BTreeSet<String>,
    #[serde(default)]
    pub tries: u32,
    /// Why it was given up. Private.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<Failure>,
}
#[cfg(feature = "native-host")]
impl Erase {
    /// The Worker takes the time between the two clock readings of this Host,
    /// so a wrong clock does not matter. Only `sent_ms` differs in a retry.
    pub(super) fn body(&self, sent_ms: u64) -> Value {
        json!({"request_id":self.request_id,"epoch":self.epoch,"expected_rev":self.expected_rev,
            "kind":self.kind,"key":self.key,"confirmed_ms":self.confirmed_ms,"sent_ms":sent_ms})
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Job {
    pub job_id: String,
    pub status: String,
    pub rev: String,
    pub epoch: String,
    pub removed: u64,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// The other half of a deletion: the records of the v1 service. The account
/// stays hidden until they are gone as well.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Legacy {
    /// Everyone in v1 with one of these names. None clears the account.
    pub names: Option<BTreeSet<String>>,
    /// The v1 singers still to delete, once a fresh read has named them. An
    /// empty ID is the whole account. Somebody who sings again under the same
    /// name afterwards is not on this list.
    pub ids: Option<BTreeSet<String>>,
    pub retry_at: u64,
    pub failures: u32,
}
#[cfg(feature = "native-host")]
impl Legacy {
    pub(crate) fn new(names: Option<BTreeSet<String>>) -> Self {
        Self {
            ids: names.is_none().then(|| BTreeSet::from([String::new()])),
            names,
            retry_at: 0,
            failures: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Delivery {
    pub retry_at: u64,
    // A user can interrupt exponential backoff, but not a 429 deadline.
    // The visible issue can be Blocked even while status GETs are throttled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_until: Option<u64>,
    /// The writes of the service day are used up. No songs are sent until then.
    /// That is no failure, and reads go on. The rest stops later in the day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<u64>,
    /// The service had no room for new songs. The next upload tries it again.
    /// Deletions do not wait for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_until: Option<u64>,
    pub failures: u32,
    pub issue: Option<Failure>,
    pub needs_pull: bool,
    // The profile request is durable before draining, but may only be
    // sent after its final expected_rev has been checkpointed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preparing_profile: bool,
    /// Deletions that start one after another, once this one is finished.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<Waiting>,
    /// Deleted singers whom the Worker did not know. Their first songs may
    /// still arrive there, and then they are deleted again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmet: Vec<Waiting>,
    /// Whom the running job deletes. Known until the Worker has said done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removing: Vec<Waiting>,
    pub erase: Option<Erase>,
    pub job: Option<Job>,
    pub rejected_erase: Option<Erase>,
    pub legacy: Option<Legacy>,
    pub unavailable: bool,
    /// Another Host changed the name first. Cleared by the next rename.
    pub rename_conflict: bool,
    /// Songs that were given up for good. Only the diagnostics show them.
    pub dropped: u64,
    /// Songs wait in the draft for the next readable image, not for a pause.
    pub reseal: bool,
    /// Consecutive refusals that a new batch may solve, and the next attempt.
    pub refused: u32,
    pub merge_at: u64,
    /// What the last rename of a singer meant for the previous names of v1.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub old_names: BTreeMap<String, OldName>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OldName {
    /// The last one that was given up, or that v1 has followed.
    pub name: String,
    pub renamed: bool,
    /// Every name that v1 still has for this singer. They follow as soon as
    /// they can, and go with the singer.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub left: BTreeSet<String>,
}
/// A service day, and room for clocks that differ.
#[cfg(feature = "native-host")]
pub(super) const PAUSE_LIMIT_MS: u64 = 25 * 3_600_000;
impl Delivery {
    /// How long to sleep before songs may be sent.
    #[cfg(feature = "native-host")]
    pub(super) fn songs_wait(&self, now: u64) -> Option<u64> {
        let until = [self.paused_until, self.full_until].into_iter().flatten();
        until.filter_map(|t| Self::sleep(t, now)).max()
    }
    /// At most an hour: a timer may stand still while the computer sleeps.
    #[cfg(feature = "native-host")]
    pub(super) fn sleep(until: u64, now: u64) -> Option<u64> {
        let left = until.checked_sub(now)?;
        // Longer only after the clock was set back.
        (1..=PAUSE_LIMIT_MS)
            .contains(&left)
            .then(|| left.min(3_600_000))
    }
    pub fn frozen(&self) -> bool {
        self.erase.is_some() || self.job.is_some()
    }
    /// The user's deletions are not finished in both services.
    #[cfg(feature = "native-host")]
    pub fn deleting(&self) -> bool {
        self.frozen() || self.legacy.is_some() || !self.queue.is_empty()
    }
    /// The Worker has never heard of the singer that it should delete.
    #[cfg(feature = "native-host")]
    pub(super) fn remember_unmet(&mut self, key: Option<String>, confirmed_ms: u64) {
        if self.unmet.len() >= UNMET_LIMIT {
            self.unmet.remove(0);
        }
        self.unmet.push(Waiting {
            key,
            confirmed_ms,
            ..Default::default()
        });
    }
    /// The Worker will delete everything it gets before the account is cleared.
    #[cfg(feature = "native-host")]
    pub(super) fn clearing(&self) -> bool {
        self.erase.as_ref().is_some_and(|e| e.kind == "account")
            || self.queue.iter().any(|w| w.key.is_none())
    }
    /// The singer of the deletion that has begun, or None within for all of
    /// them. One that is repeated has begun as well.
    #[cfg(feature = "native-host")]
    pub(super) fn begun(&self) -> Option<Option<&String>> {
        let erase = self.erase.iter().filter(|e| e.kind != "event");
        let again = self.queue.iter().take(1).filter(|w| w.tries > 0);
        let mut keys = erase.map(|e| &e.key).chain(again.map(|w| &w.key));
        keys.next().map(Option::as_ref)
    }
    #[cfg(feature = "native-host")]
    pub(super) fn interrupt_backoff(&mut self) {
        self.failures = 0;
        self.refused = 0;
        // The service has named this time.
        if ![self.paused_until, self.full_until].contains(&Some(self.merge_at)) {
            self.merge_at = 0;
        }
        self.retry_at = self.rate_limit_until.unwrap_or_default();
    }
    #[cfg(feature = "native-host")]
    pub(super) fn blocked(&self) -> bool {
        self.frozen()
            && (self.issue == Some(Failure::Blocked)
                || self.job.as_ref().is_some_and(|job| job.status == "blocked"))
    }
    #[cfg(feature = "native-host")]
    pub(super) fn accepted_erase(&mut self, erase: &Erase) {
        if erase.kind == "account"
            || self
                .rejected_erase
                .as_ref()
                .is_some_and(|old| old.kind == erase.kind && old.key == erase.key)
        {
            self.rejected_erase = None;
        }
    }
    pub(super) fn valid(&self) -> bool {
        (!self.preparing_profile
            || (self.job.is_none() && self.erase.as_ref().is_some_and(|e| e.kind == "profile")))
            && self
                .old_names
                .iter()
                .all(|(id, old)| uuid4(id) && old.left.iter().all(|n| !n.is_empty()))
            && self.legacy.as_ref().is_none_or(|l| {
                l.ids.iter().flatten().all(|id| match &l.names {
                    Some(_) => uuid4(id),
                    None => id.is_empty(),
                })
            })
            && self.unmet.len() <= UNMET_LIMIT
            && self.removing.len() <= UNMET_LIMIT
            && (self.job.is_some() || self.removing.is_empty())
            && [&self.queue, &self.unmet, &self.removing]
                .into_iter()
                .flatten()
                .all(|w| {
                    (w.key.is_some() || w.name.is_none())
                        && w.key.as_deref().is_none_or(uuid4)
                        && w.name.as_deref().is_none_or(user_sync::name_ok)
                        && w.confirmed_ms <= MAX_SAFE_JSON_INTEGER
                })
            && self.erase.iter().chain(&self.rejected_erase).all(|r| {
                r.name.as_deref().is_none_or(user_sync::name_ok)
                    && r.confirmed_ms <= MAX_SAFE_JSON_INTEGER
                    && uuid4(&r.request_id)
                    && rev(&r.epoch)
                    && rev(&r.expected_rev)
                    && match r.kind.as_str() {
                        "account" => r.key.is_none(),
                        "profile" | "event" => r.key.as_deref().is_some_and(uuid4),
                        _ => false,
                    }
            })
            && self.job.as_ref().is_none_or(|j| {
                uuid4(&j.job_id)
                    && rev(&j.epoch)
                    && rev(&j.rev)
                    && matches!(j.status.as_str(), "running" | "retrying" | "blocked")
            })
    }
}
impl Grant {
    pub fn valid(&self) -> bool {
        uuid4(&self.singer_id)
            && self.consent_id == self.singer_id
            && self.consent_rev == CONSENT_REV
            && self.scope == "account"
            && self.policy_version == POLICY_VERSION
            && self.granted_ms > 0
    }
}

impl Batch {
    /// Tells the Worker of a new singer, without songs.
    #[cfg(feature = "native-host")]
    pub(super) fn registers(&self) -> bool {
        self.events.is_empty() && !self.parents.consents.is_empty()
    }
    pub fn body(&self) -> Value {
        json!({"schema":2,"batch_id":self.batch_id,"epoch":self.epoch,"profiles":self.parents.profiles,
 "consents":self.parents.consents,"events":self.events,"favlists":self.parents.favlists,"sources":self.parents.sources})
    }
    pub(super) fn valid(&self) -> bool {
        let p = &self.parents;
        let n = self.events.len()
            + p.consents.len()
            + p.profiles.len()
            + p.sources.len()
            + p.favlists.len();
        uuid4(&self.batch_id)
            && rev(&self.epoch)
            && self.epoch != "0"
            && (1..=PILOT_ROWS).contains(&n)
            && self.events.iter().all(Event::valid)
            && self.receipt_rev.as_deref().is_none_or(rev)
            && p.profiles.iter().all(|r| {
                uuid4(&r.singer_id)
                    && user_sync::name_ok(&r.display_name)
                    && rev(&r.expected_profile_rev)
                    && r.last_used_ms > 0
            })
            && p.consents.iter().all(Grant::valid)
            && p.sources.is_empty()
            && p.favlists.is_empty()
            && serde_json::to_vec(&self.body()).is_ok_and(|bytes| bytes.len() <= 65536)
    }
    pub(super) fn new(
        epoch: &str,
        mut parents: Parents,
        events: Vec<Event>,
    ) -> Result<Self, &'static str> {
        // Derive the timestamp from this envelope, including each half of
        // a rejected batch. A future-dated song elsewhere must not poison
        // good rows. The Worker takes the maximum with its existing profile time.
        for profile in &mut parents.profiles {
            if let Some(end) = events
                .iter()
                .filter(|e| e.singer_id == profile.singer_id)
                .map(|e| e.ended_ms)
                .max()
            {
                profile.last_used_ms = end;
            }
        }
        let b = Self {
            batch_id: user_sync::id().ok_or("random_unavailable")?,
            epoch: epoch.into(),
            parents,
            events,
            receipt_rev: None,
        };
        if !b.valid() {
            return Err("invalid_stats_batch");
        }
        Ok(b)
    }
}

impl Store {
    pub(crate) fn seal_active(&mut self, sync: &user_sync::Store) -> Result<(), &'static str> {
        if let Some(uid) = sync.active.as_ref().filter(|_| sync.records_locally())
            && let Some(account) = self.accounts.get_mut(uid)
            && !account.draft.is_empty()
        {
            Arc::make_mut(account).seal()?;
            self.touch();
        }
        Ok(())
    }
}

impl Account {
    pub(super) fn seal(&mut self) -> Result<(), &'static str> {
        // Freeze the set of ended songs at confirmation. A later EOS must
        // neither extend this window nor cross the upcoming epoch boundary.
        // The first image afterwards seals what waited.
        if self.epoch.is_none() || self.delivery.frozen() {
            self.delivery.reseal |= !self.draft.is_empty();
            return Ok(());
        }
        self.seal_ended()
    }

    /// The window before the deletion of a singer, for songs of the others.
    #[cfg(feature = "native-host")]
    pub(super) fn draining(&self) -> bool {
        self.delivery.preparing_profile
    }
    /// Seals the songs that waited for a readable image or a new envelope.
    #[cfg(feature = "native-host")]
    pub(super) fn seal_waiting(&mut self) -> Result<(), &'static str> {
        if self.delivery.reseal && !self.delivery.frozen() {
            self.seal_ended()?;
        }
        Ok(())
    }
    /// What the Worker has to know of a singer before it takes a song.
    fn parents(&mut self, id: &str, first: u64) -> Parents {
        let p = self.profiles.get_mut(id).expect("staying singer");
        if p.granted_ms == 0 {
            p.granted_ms = first;
        }
        Parents {
            profiles: vec![WriteProfile {
                singer_id: id.to_owned(),
                display_name: p.display_name.clone(),
                expected_profile_rev: p.profile_rev.clone(),
                last_used_ms: p.last_used_ms,
            }],
            consents: vec![Grant {
                consent_id: id.to_owned(),
                singer_id: id.to_owned(),
                consent_rev: CONSENT_REV.into(),
                scope: "account".into(),
                policy_version: POLICY_VERSION.into(),
                granted_ms: p.granted_ms,
            }],
            ..Default::default()
        }
    }
    /// One singer per envelope: a refusal never concerns somebody else.
    pub(super) fn seal_ended(&mut self) -> Result<(), &'static str> {
        let Some(epoch) = self.epoch.clone() else {
            return Ok(());
        };
        let mut songs = BTreeMap::<String, Vec<Event>>::new();
        for e in self.draft.values() {
            if self.profiles.get(&e.singer_id).is_some_and(|p| !p.leaving) {
                songs
                    .entry(e.singer_id.clone())
                    .or_default()
                    .push(e.clone());
            }
        }
        let mut batches = Vec::new();
        for (id, events) in songs {
            let first = events.iter().map(|e| e.started_ms).min().unwrap_or(1);
            let parents = self.parents(&id, first);
            for chunk in events.chunks(PILOT_ROWS - 2) {
                batches.push(Batch::new(&epoch, parents.clone(), chunk.to_vec())?);
            }
        }
        for batch in batches {
            for e in &batch.events {
                self.draft.remove(&e.event_id);
            }
            self.sealed.push(batch);
        }
        // Whoever is being deleted stays if the Worker refuses that.
        self.delivery.reseal = !self.draft.is_empty();
        Ok(())
    }
}

#[cfg(feature = "native-host")]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receipt {
    pub receipt_rev: String,
    pub epoch: String,
    pub accepted: Vec<String>,
    pub duplicate: Vec<String>,
    pub evicted: Vec<String>,
}
#[cfg(feature = "native-host")]
impl Account {
    /// The Worker takes no new singer into a full account. Everyone it knows
    /// can go on. After a deletion it decides about the songs that waited: it
    /// takes none from before that for a new singer.
    pub(super) fn sendable(&self, b: &Batch) -> bool {
        self.epoch.as_ref() == Some(&b.epoch)
            && !self.deleted(b)
            && b.parents.profiles.iter().all(|p| {
                self.profiles.get(&p.singer_id).is_some_and(|p| {
                    !p.local()
                        || self.profiles.values().filter(|p| !p.local()).count() < PROFILE_LIMIT
                })
            })
    }
    /// Its songs go with a deletion that the user has confirmed.
    fn deleted(&self, b: &Batch) -> bool {
        self.delivery.clearing()
            || b.parents.profiles.iter().any(|p| {
                let p = self.profiles.get(&p.singer_id);
                p.is_some_and(|p| p.leaving)
            })
    }
    /// The Worker has not heard of the singer. After the next deletion it would
    /// refuse the songs from before it, so they go first.
    pub(super) fn introduces(&self, b: &Batch) -> bool {
        let mut singers = b.parents.profiles.iter();
        singers.any(|p| self.profiles.get(&p.singer_id).is_some_and(Profile::local))
    }
    /// While the songs of a new singer have to wait, the Worker can still hear
    /// of the singer. That is enough to have the songs accepted later.
    #[cfg(feature = "native-host")]
    pub(super) fn register_next(&mut self) -> Result<(), &'static str> {
        let songs = self.sealed.iter().find(|b| self.unregistered(b));
        let songs = songs.ok_or("singer_missing")?;
        let batch = Batch::new(&songs.epoch, songs.parents.clone(), vec![])?;
        self.sealed.insert(0, batch);
        Ok(())
    }
    #[cfg(feature = "native-host")]
    pub(super) fn unregistered(&self, b: &Batch) -> bool {
        self.drainable(b) && self.introduces(b)
    }
    /// Tells the Worker of a singer whose first song is playing, before the
    /// deletion that has begun. Songs that wait here do that as well.
    #[cfg(feature = "native-host")]
    pub(super) fn introduce(&mut self, id: &str, first: u64) -> Result<(), &'static str> {
        let known = |b: &Batch| b.parents.profiles.iter().any(|p| p.singer_id == id);
        if !self.sealed.iter().any(known) {
            let epoch = self.epoch.clone().ok_or("epoch_missing")?;
            let batch = Batch::new(&epoch, self.parents(id, first), vec![])?;
            // A full account takes nobody before the deletion.
            if self.sendable(&batch) {
                self.sealed.insert(0, batch);
            }
        }
        self.prepare_erase();
        Ok(())
    }
    /// Whether anything has to go before the deletion that has begun.
    #[cfg(feature = "native-host")]
    pub(super) fn prepare_erase(&mut self) {
        self.delivery.preparing_profile = self.sealed.iter().any(|b| self.goes_first(b));
        if self.delivery.preparing_profile {
            self.delivery.interrupt_backoff();
        }
    }
    /// Songs of the others, and singers whom the Worker does not know yet.
    #[cfg(feature = "native-host")]
    pub(super) fn goes_first(&self, b: &Batch) -> bool {
        self.drainable(b) || b.registers() && self.sendable(b)
    }
    // An immutable envelope can only be sent as a whole. Never drain a rename.
    pub(super) fn drainable(&self, b: &Batch) -> bool {
        !b.events.is_empty() && self.sendable(b)
    }
    fn refresh_issue(&mut self) {
        self.delivery.issue = if self.delivery.rejected_erase.is_some() {
            Some(Failure::RevisionChanged)
        } else if self
            .sealed
            .iter()
            .any(|b| !self.deleted(b) && !self.sendable(b))
        {
            Some(Failure::ProfileCapacity)
        } else {
            None
        };
    }
    /// Somebody changed the account before this deletion could. The user meant
    /// a singer or everybody, not a revision, so read again and send it anew.
    #[cfg(feature = "native-host")]
    pub(super) fn retry_erase(&mut self, mut e: Erase, reason: Failure, now: u64) {
        e.tries += 1;
        if e.kind == "event" || e.tries > ERASE_TRIES {
            return self.refuse_erase(e, reason);
        }
        let d = &mut self.delivery;
        d.preparing_profile = false;
        d.needs_pull = true;
        if e.tries > 1 {
            d.retry_at = now.saturating_add((1000u64 << (e.tries - 1)).min(60_000));
        }
        d.queue.insert(0, e.into());
    }
    pub fn transient(&mut self, now: u64, after: u64) {
        let d = &mut self.delivery;
        d.failures = d.failures.saturating_add(1);
        let delay = (1000u64 << d.failures.min(12)).max(after).min(3_600_000);
        d.retry_at = now.saturating_add(delay);
        d.issue = Some(Failure::Unavailable);
    }
    #[cfg(feature = "native-host")]
    pub(super) fn pause(&mut self, now: u64, delay: u64) -> u64 {
        let until = now.saturating_add(delay.min(PAUSE_LIMIT_MS));
        self.delivery.paused_until = Some(until);
        self.not_taken();
        until
    }
    /// Without a time from the service, ask four times a day.
    #[cfg(feature = "native-host")]
    pub(super) fn storage_full(&mut self, now: u64, delay: u64) -> u64 {
        let delay = if delay == 0 { 6 * 3_600_000 } else { delay };
        let until = now.saturating_add(delay.clamp(3_600_000, PAUSE_LIMIT_MS));
        self.delivery.full_until = Some(until);
        self.not_taken();
        until
    }
    /// Nothing of this write was done, and nothing of it is lost.
    #[cfg(feature = "native-host")]
    fn not_taken(&mut self) {
        let d = &mut self.delivery;
        d.failures = 0;
        d.retry_at = 0;
        d.needs_pull |= d.unavailable;
        self.refresh_issue();
    }
    /// The service stops taking deletions as well. Singers whom it does not know
    /// by then have to go first again, so the deletion starts anew.
    #[cfg(feature = "native-host")]
    pub(super) fn hold_erase(&mut self, until: u64) {
        let d = &mut self.delivery;
        d.rate_limit_until = Some(until);
        d.retry_at = until;
        if let Some(mut e) = d.erase.take_if(|e| e.kind == "profile") {
            e.tries = e.tries.max(1);
            d.queue.insert(0, e.into());
        }
    }
    pub fn succeeded(&mut self) {
        self.delivery.failures = 0;
        self.delivery.retry_at = 0;
        self.delivery.rate_limit_until = None;
        self.delivery.unavailable = false;
        self.refresh_issue();
    }
    pub fn ack(&mut self, b: &Batch, r: &Receipt, now: u64) -> Result<(), &'static str> {
        let accepted: BTreeSet<_> = r.accepted.iter().collect();
        let duplicate: BTreeSet<_> = r.duplicate.iter().collect();
        let cold: BTreeSet<_> = r.evicted.iter().collect();
        let ids: Vec<_> = b.events.iter().map(|e| &e.event_id).collect();
        if self.sealed.first() != Some(b)
            || self.epoch.as_ref() != Some(&r.epoch)
            || b.epoch != r.epoch
            || !rev(&r.receipt_rev)
            || r.receipt_rev == "0"
            || !accepted.is_disjoint(&duplicate)
            || accepted.len() + duplicate.len() != ids.len()
            || !cold.is_subset(&accepted)
            || !ids
                .iter()
                .copied()
                .filter(|k| accepted.contains(k))
                .eq(r.accepted.iter())
            || !ids
                .iter()
                .copied()
                .filter(|k| duplicate.contains(k))
                .eq(r.duplicate.iter())
            || !ids
                .iter()
                .copied()
                .filter(|k| cold.contains(k))
                .eq(r.evicted.iter())
        {
            return Err("invalid_receipt");
        }
        let mut done = self.sealed.remove(0);
        done.receipt_rev = Some(r.receipt_rev.clone());
        self.hidden_events.extend(r.evicted.iter().cloned());
        self.awaiting_pull.push(done);
        self.last_ack_ms = Some(now);
        self.delivery.needs_pull = true;
        self.delivery.refused = 0;
        self.delivery.merge_at = 0;
        // Names are taken all the same.
        if !b.events.is_empty() {
            self.delivery.paused_until = None;
            self.delivery.full_until = None;
        }
        self.succeeded();
        Ok(())
    }
    /// An atomic refusal: nothing of this batch was written. Never call this
    /// for a timeout, whose batch may have arrived.
    pub fn reject(&mut self, b: &Batch, reason: Failure, now: u64) -> Result<(), &'static str> {
        if self.sealed.first() != Some(b) || self.epoch.as_ref() != Some(&b.epoch) {
            return Err("stale_batch");
        }
        if b.events.is_empty() {
            self.sealed.remove(0);
            self.delivery.needs_pull = true;
            if b.parents.consents.is_empty() {
                self.delivery.rename_conflict = true;
            } else {
                let d = &mut self.delivery;
                d.refused = d.refused.saturating_add(1);
                d.merge_at = now.saturating_add((1000u64 << d.refused.min(12)).min(3_600_000));
            }
            return Ok(());
        }
        if !reason.permanent() {
            // The name or the free places are not what this batch expected.
            // Write a new one from the next image, ever later if that repeats.
            let batch = self.sealed.remove(0);
            self.draft
                .extend(batch.events.into_iter().map(|e| (e.event_id.clone(), e)));
            let d = &mut self.delivery;
            d.reseal = true;
            d.needs_pull = true;
            d.refused = d.refused.saturating_add(1);
            d.merge_at = now.saturating_add((1000u64 << d.refused.min(12)).min(3_600_000));
            return Ok(());
        }
        // The reply does not name the song. Halve the batch until it is alone.
        if b.events.len() > 1 {
            let mut halves = Vec::new();
            for part in b.events.chunks(b.events.len().div_ceil(2)) {
                halves.push(Batch::new(&b.epoch, b.parents.clone(), part.to_vec())?);
            }
            self.sealed.splice(0..1, halves);
            return Ok(());
        }
        self.sealed.remove(0);
        self.delivery.dropped = self.delivery.dropped.saturating_add(1);
        self.renew_singer(&b.events[0].singer_id)?;
        self.seal_waiting()?;
        self.refresh_issue();
        Ok(())
    }
    /// Another epoch: somebody or something was deleted. Hide the old image
    /// and stop. `publish` decides about the unsent songs with the new one.
    pub fn epoch_fence(&mut self) {
        let d = &mut self.delivery;
        d.preparing_profile = false;
        d.needs_pull = true;
        d.retry_at = 0;
        d.rate_limit_until = None;
        d.issue = None;
        d.unavailable = false;
        d.refused = 0;
        d.merge_at = 0;
        self.epoch = None;
        self.rev = None;
        self.cursor = None;
        self.last_pull_ms = None;
        self.allow_remote_account_records = false;
        self.confirmed = Default::default();
        self.totals.clear();
        self.confirmed_plays = 0;
        self.cut = None;
    }
}
