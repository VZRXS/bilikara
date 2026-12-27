// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Both workers sleep without owning AppState. Notifications are coalesced hints,
//! never a queue of stale timers, mutable account copies or network jobs.
use super::*;
use bilikara_rust::account_stats::{IdleState, Playback, Signal, Timer, transition};
use cloud::{Error, Identity, Op, Reply, Work};
use delivery::{Delivery, Erase, Failure, Legacy, Waiting};
use std::sync::mpsc::SyncSender;

#[derive(Default)]
pub(crate) struct Runtime {
    pub idle: IdleState,
    pub timer: Option<SyncSender<()>>,
    pub upload: Option<SyncSender<()>>,
    // Playback generation and intent at unlock. The pre-lock Web sample
    // remains useful for sequence checks, but cannot confirm current sound.
    pub(crate) background_return: Option<(u64, bool)>,
    // Set out of band for one exact endpoint, never inferred from v1 login.
    // Production has no admitted v2 endpoint in this release.
    admitted_root: Option<String>,
    identity: Option<Identity>,
    notified: Option<Identity>,

    next_merge_ms: u64,
    // Local validation and disk failures may prevent persisting any retry
    // information. Guard the next plan even when a wakeup is already queued.
    retry_owner: Option<Identity>,
    drain: DrainClock,
    local_failures: u32,
    local_retry_at: u64,
    local_rate_limit_until: u64,
    check_blocked: bool,
    /// The Worker does a long deletion in steps, one for each request.
    job: JobClock,
    // A failed checkpoint must not turn the v1 deletion into a tight loop.
    legacy_retry_at: u64,
    recovery: BTreeSet<String>,
    seen: u64,
    /// Previous names followed a rename and wait in the outbox of v1.
    names: bool,
    #[cfg(test)]
    pub fires: usize,
}
const DRAIN_MS: u64 = 120_000;
/// From the reply to the next step. Uploads and steps of an account share 60
/// writes a minute, and uploads have to wait for the end of the job anyway.
const STEP_MS: u64 = 1500;
/// Replies without progress before the steps slow down.
const IDLE_STEPS: u8 = 40;
#[derive(Clone, Copy, Default)]
struct JobClock {
    next_ms: u64,
    /// The last word of the Worker. Not worth a checkpoint for every step.
    removed: u64,
    /// Replies in a row without progress.
    idle: u8,
    /// Epoch and revision that a finished job has left, until the next reply.
    left: Option<(u64, u64)>,
}
impl JobClock {
    /// Returns the time until the next step.
    fn answered(&mut self, before: Option<&str>, job: &delivery::Job, now: u64) -> u64 {
        let same = before == Some(&job.status) && job.removed <= self.removed;
        self.idle = if same { self.idle.saturating_add(1) } else { 0 };
        self.removed = job.removed;
        let wait = match job.status.as_str() {
            "running" if self.idle < IDLE_STEPS => STEP_MS,
            "running" => 15_000,
            // The Worker itself waits before it tries again.
            _ if self.idle < 4 => 15_000,
            _ => 60_000,
        };
        self.next_ms = now.saturating_add(wait);
        wait
    }
}
/// How old the image may be when a new singer is sent for the first time.
/// Another Host could have added the same name since.
const FRESH_MS: u64 = 10_000;
#[derive(Default, Clone, Copy)]
enum DrainClock {
    #[default]
    Idle,
    Running(u64),
    // Preserve the unused portion. A disconnected retry must not grant
    // another two minutes on each intermittent connection failure.
    Offline(u64),
    Expired,
}
impl Runtime {
    fn select_owner(&mut self, identity: &Option<Identity>) {
        if &self.retry_owner != identity {
            self.retry_owner = identity.clone();
            self.local_failures = 0;
            self.local_retry_at = 0;
            self.local_rate_limit_until = 0;
            self.legacy_retry_at = 0;
            self.drain = DrainClock::Idle;
            self.job = JobClock::default();
        }
    }
    /// How many songs the running job has deleted so far.
    pub(super) fn removed(&self, job: &delivery::Job) -> u64 {
        self.job.removed.max(job.removed)
    }
    fn interrupt_local_backoff(&mut self) {
        self.local_failures = 0;
        self.local_retry_at = self.local_rate_limit_until;
    }
    fn start_drain(&mut self, mono: u64) -> u64 {
        self.interrupt_local_backoff();
        let end = mono.saturating_add(DRAIN_MS);
        self.drain = DrainClock::Running(end);
        end
    }
    fn retry_local(&mut self, now: u64, minimum: u64) {
        self.local_failures = self.local_failures.saturating_add(1);
        let delay = (1000u64 << self.local_failures.min(12)).min(3_600_000);
        if minimum > 0 {
            self.local_rate_limit_until =
                self.local_rate_limit_until.max(now.saturating_add(minimum));
        }
        self.local_retry_at = now.saturating_add(delay).max(self.local_rate_limit_until);
    }
}
pub(crate) enum Plan {
    Wait(Option<u64>),
    Send(Box<Work>),
    /// Delete the v1 records that belong to an accepted deletion.
    Legacy(Identity),
}
/// What an accepted deletion removes from this Host.
fn forget(a: &mut Account, w: Waiting) {
    let Some(id) = &w.key else {
        a.clear();
        a.delivery.legacy = Some(Legacy::new(None));
        return;
    };
    // Without a name there is nothing to delete in v1, and never everything.
    if let Some(name) = w.name {
        let mut names = w.old_names;
        names.retain(|n| a.owns(id, n));
        names.extend(a.left_names(id).cloned());
        let name = user_sync::past_name_key(&name);
        if !a.claimed(&name, id) {
            names.insert(name);
        }
        if !names.is_empty() {
            a.delivery.legacy = Some(Legacy::new(Some(names)));
        }
    }
    a.remove_singer(id);
}
/// Starts a confirmed deletion. Nothing else is being deleted now. `left` is
/// the version of an account that was not read again after the last one.
fn begin(
    a: &mut Account,
    kind: &str,
    w: Waiting,
    left: Option<(u64, u64)>,
) -> Result<(), &'static str> {
    let singer = w.key.as_ref().filter(|_| kind == "profile");
    let known = singer.map(|id| a.profiles.get(id));
    match known {
        // Another Host has deleted them, or they never arrived.
        Some(None) => {
            a.delivery.remember_unmet(w.key.clone(), w.confirmed_ms);
            forget(a, w);
            return Ok(());
        }
        // Nothing in the cloud to delete for a singer it never heard of.
        Some(Some(p)) if p.local() && !p.sent => {
            forget(a, w);
            return Ok(());
        }
        _ => {}
    }
    // The user has confirmed the deletion of somebody with another name.
    let renamed = known
        .flatten()
        .zip(w.name.as_ref())
        .is_some_and(|(p, name)| {
            let now = user_sync::past_name_key(&p.display_name);
            now != user_sync::past_name_key(name) && !w.old_names.contains(&now)
        });
    let left = left.map(|(epoch, rev)| (epoch.to_string(), rev.to_string()));
    let read = || a.epoch.clone().zip(a.rev.clone());
    let (epoch, expected_rev) = left.or_else(read).ok_or("epoch_missing")?;
    let erase = Erase {
        request_id: user_sync::id().ok_or("random_unavailable")?,
        epoch,
        expected_rev,
        kind: kind.into(),
        key: w.key,
        confirmed_ms: w.confirmed_ms,
        name: w.name,
        old_names: w.old_names,
        tries: w.tries,
        refused: None,
    };
    if renamed {
        a.refuse_erase(erase, Failure::Renamed);
        return Ok(());
    }
    a.delivery.erase = Some(erase);
    if kind == "profile" {
        a.seal_ended()?;
        a.prepare_erase();
    }
    Ok(())
}

impl AppState {
    pub(crate) fn stats_enabled(&self) -> bool {
        self.stats_v2_store().is_some()
            && self.sync_store().is_ok_and(|s| {
                !s.root.is_empty()
                    && self.native_session.stats.admitted_root.as_ref() == Some(&s.root)
            })
    }

    /// Only for a service on the list. Its answers never change this.
    pub(crate) fn admit_stats(&mut self, root: String) {
        self.native_session.stats.admitted_root = Some(root);
    }

    #[cfg(test)]
    pub(crate) fn admit_stats_fixture(&mut self) {
        let root = self.sync_store().unwrap().root.clone();
        assert!(
            root == "https://fixture.invalid"
                || root
                    .strip_prefix("http://127.0.0.1:")
                    .is_some_and(|p| p.parse::<u16>().is_ok())
        );
        self.native_session.stats.admitted_root = Some(root);
    }

    /// The checkpoint as the next start of the Host reads it.
    #[cfg(test)]
    pub(crate) fn reopened(&self) -> crate::app_state::AppStateSeed {
        let mut seed = self.data.as_ref().unwrap().native_checkpoint();
        seed.user_sync.loaded_accounts(std::time::Instant::now());
        seed
    }

    pub(crate) fn stats_attach(&mut self, timer: SyncSender<()>, upload: SyncSender<()>) {
        if !self.stats_enabled() {
            return;
        }
        let recovery = self
            .stats_v2_store()
            .into_iter()
            .flat_map(|s| s.accounts.iter())
            .filter(|(_, a)| !a.draft.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        self.native_session.stats = Runtime {
            admitted_root: self.native_session.stats.admitted_root.take(),
            timer: Some(timer),
            upload: Some(upload),
            recovery,
            ..Default::default()
        };
        self.stats_signal();
    }
    // Output authority is supplied by playback, never inferred from silence.
    pub(crate) fn stats_output(&self) -> Playback {
        use Playback::{Idle, Playing, Unknown};
        let Some(data) = &self.data else {
            return Unknown;
        };
        let Some(item) = &data.current_item else {
            return Idle;
        };
        let generation = data.playback_generation;
        let session = &self.native_session;
        let cast = &session.cast;
        // A background reconnect does not own the speakers. While the
        // receiver owns playback stats_active still rejects a retry. After
        // handback use the current Web claim or the native sound clock.
        if cast.room_held() {
            return Unknown;
        }
        if cast.owns_playback {
            return if !cast.stats_active(generation) {
                Unknown
            } else if cast.paused {
                Idle
            } else {
                Playing
            };
        }
        let local = &session.local_output;
        if local.controller.owns_playback {
            return match local.controller.observed_phase(local) {
                "playing" => Playing,
                "paused" | "failed" => Idle,
                _ => Unknown,
            };
        }
        if cast.resume_status_pending {
            return Unknown;
        }
        if let Some((returned, playing)) = session.stats.background_return
            && returned == generation
        {
            return if playing { Unknown } else { Idle };
        }
        // An unclaimed waiting item may follow a finished song. A playing
        // program whose owner is changing cannot confirm an idle deadline.
        let Some(report) = session.stats_web_report(&item.id, generation) else {
            return if data.current_item_started || cast.reconnect.is_some() {
                Unknown
            } else {
                Idle
            };
        };
        let wants_play = cast
            .local_play_intent
            .as_ref()
            .is_some_and(|(g, id, intent)| *g == generation && *id == item.id && *intent);
        match report["observed_phase"].as_str() {
            Some("ended" | "failed") => Idle,
            _ if report["transition_hold"] == true => Unknown,
            Some("playing") => Playing,
            Some("paused" | "ready-paused") if !wants_play => Idle,
            _ => Unknown,
        }
    }
    pub(crate) fn stats_signal(&mut self) {
        if self.native_session.stats.timer.is_none() || !self.stats_enabled() {
            return;
        }
        // Observe committed output, including changes that did not mutate a playlist.
        // On a disk failure apply_idle leaves the old mark intact for retry.
        let _ = self.stats_observe(
            self.stats_output(),
            crate::native_host::host_mono_ms() as u64,
        );

        let identity = self.stats_identity();
        let seen = self.stats_v2_store().map_or(0, |s| s.revision);
        let rt = &mut self.native_session.stats;
        if (rt.seen != seen || rt.notified != identity)
            && let Some(w) = &rt.upload
        {
            rt.seen = seen;
            rt.notified = identity;
            let _ = w.try_send(());
        }
    }
    pub(crate) fn stats_observe(&mut self, output: Playback, now: u64) -> Result<(), &'static str> {
        let d = self.data.as_ref().ok_or("state_unavailable")?;
        let store = d.stats_v2.as_ref().ok_or("stats_unavailable")?;

        let mut mark = store.idle.clone();
        let event = &store.room.open;
        let generation = d.playback_generation;
        if output == Playback::Playing {
            if event.is_none() {
                return Ok(());
            }
            if mark.last_event != *event {
                mark.cycle = mark.cycle.checked_add(1).ok_or("cycle_overflow")?;
                mark.last_event = event.clone();
                mark.fired = false;
            }
        }
        let signal = Signal::Observe {
            cycle: mark.cycle,
            generation,
            output,
        };
        self.apply_idle(signal, mark, now)
    }
    pub(crate) fn stats_tick(
        &mut self,
        timer: Timer,
        output: Playback,
        now: u64,
    ) -> Result<(), &'static str> {
        let d = self.data.as_ref().ok_or("state_unavailable")?;
        if d.playback_generation != timer.generation {
            return self.stats_observe(output, now);
        }
        self.apply_idle(
            Signal::Tick { timer, output },
            d.stats_v2.as_ref().ok_or("stats_unavailable")?.idle.clone(),
            now,
        )
    }
    fn apply_idle(
        &mut self,
        signal: Signal,
        mut mark: delivery::IdleMark,
        now: u64,
    ) -> Result<(), &'static str> {
        let old = self.native_session.stats.idle;
        let mut result = transition(old, signal, now);
        if mark.fired && result.state.cycle == Some(mark.cycle) {
            result.state.fired = true;
            result.state.timer = None;
            result.state.awaiting_confirmation = false;
            result.fire = false;
        }
        mark.fired |= result.fire;
        if mark != self.stats_v2_store().ok_or("stats_unavailable")?.idle {
            let mut next = self.data.clone().unwrap();
            let stats = next.stats_v2.as_mut().unwrap();
            stats.idle = mark;
            if result.fire {
                stats.seal_active(&next.user_sync)?;
            }
            stats.touch();
            self.persist_native(&next).map_err(|e| e.kind)?;
            self.data = Some(next);
            self.native_session.revision += 1;
        }
        let rt = &mut self.native_session.stats;
        rt.idle = result.state;
        if old.timer != rt.idle.timer
            && let Some(sender) = &rt.timer
        {
            let _ = sender.try_send(());
        }
        #[cfg(test)]
        if result.fire {
            rt.fires += 1;
        }
        Ok(())
    }
    pub(crate) fn stats_take_names(&mut self) -> Option<u64> {
        let generation = self.stats_identity()?.generation;
        std::mem::take(&mut self.native_session.stats.names).then_some(generation)
    }
    pub(crate) fn stats_keep_names(&mut self) {
        self.native_session.stats.names = true;
    }
    fn stats_identity(&self) -> Option<Identity> {
        if !self.stats_enabled() {
            return None;
        }
        let s = self.sync_store().ok().filter(|s| s.enabled())?;
        let uid = s.active.clone()?;
        Some(Identity {
            uid,
            generation: s.generation,
            root: s.root.clone(),
        })
    }
    pub(crate) fn stats_recover(&mut self) -> Result<(), &'static str> {
        let i = self.stats_identity().ok_or("account_changed")?;
        self.stats_v2_change(&i.uid, i.generation, |a| a.seal())
    }
    pub(crate) fn stats_manual(&mut self, generation: u64) -> Result<(), &'static str> {
        let i = self
            .stats_identity()
            .filter(|i| i.generation == generation)
            .ok_or("account_changed")?;
        let check = self.stats_v2_change(&i.uid, generation, |a| {
            // Retain the explicit Retry-After even if the visible issue
            // changed while a blocked job was being checked.
            a.delivery.interrupt_backoff();
            if let Some(legacy) = &mut a.delivery.legacy {
                legacy.failures = 0;
                legacy.retry_at = 0;
            }
            if a.delivery.blocked() {
                return Ok(true);
            }
            if a.delivery.frozen() {
                return Err("erase_pending");
            }
            a.delivery.rename_conflict = false;
            a.seal()?;
            a.delivery.needs_pull = true;
            Ok(false)
        })?;
        let rt = &mut self.native_session.stats;
        rt.select_owner(&Some(i));
        rt.interrupt_local_backoff();
        rt.legacy_retry_at = 0;
        rt.check_blocked = check;
        Ok(())
    }
    // Only the Host can trigger a background refresh by opening the account view.
    pub(crate) fn stats_refresh(&mut self, generation: u64, now: u64) -> Result<(), &'static str> {
        let i = self
            .stats_identity()
            .filter(|i| i.generation == generation)
            .ok_or("account_changed")?;
        if self
            .stats_v2_store()
            .unwrap()
            .accounts
            .get(&i.uid)
            .is_some_and(|a| {
                a.delivery.needs_pull
                    || a.delivery.frozen()
                    || a.last_pull_ms
                        .is_some_and(|t| now.saturating_sub(t) < 900_000)
            })
        {
            return Ok(());
        }
        self.stats_v2_change(&i.uid, generation, |a| {
            a.delivery.needs_pull = true;
            Ok(())
        })
    }
    #[cfg(test)]
    pub(crate) fn stats_erase(
        &mut self,
        generation: u64,
        kind: &str,
        key: Option<String>,
        expected: &str,
    ) -> Result<(), &'static str> {
        self.stats_erase_at(generation, kind, key, expected, 1_000_000)
    }
    /// A singer is meant by their ID, so only the deletion of a song needs the
    /// revision that the page has shown. A deletion waits for its turn while
    /// another one is unfinished or the account is not read.
    pub(crate) fn stats_erase_at(
        &mut self,
        generation: u64,
        kind: &str,
        key: Option<String>,
        expected: &str,
        now: u64,
    ) -> Result<(), &'static str> {
        let i = self
            .stats_identity()
            .filter(|i| i.generation == generation)
            .ok_or("account_changed")?;
        let sync = self.sync_store().map_err(|_| "state_unavailable")?.clone();
        self.change_stats(&i.uid, generation, |s| {
            let a = s.accounts.get(&i.uid).ok_or("account_changed")?;
            let waits = a.delivery.deleting() || a.epoch.is_none() || a.rev.is_none();
            if kind == "event" {
                if a.delivery.deleting() {
                    return Err("deletion_pending");
                }
                if waits || a.rev.as_deref() != Some(expected) {
                    return Err("revision_changed");
                }
            }
            let (mut name, mut old_names) = (None, BTreeSet::new());
            match (kind, &key) {
                ("event", _) => {}
                ("profile", Some(id)) => {
                    let p = a.profiles.get(id).ok_or("unknown_profile")?;
                    if p.leaving {
                        return Ok(());
                    }
                    name = Some(p.display_name.clone());
                    old_names = a.left_names(id).cloned().collect();
                    // A new name that this Host has sent may be there by then.
                    old_names.extend(a.new_names(id));
                    // The song that is playing now does not count.
                    s.disown(&sync, &i.uid, id);
                }
                _ => {
                    let d = &a.delivery;
                    let half = d.legacy.as_ref().is_some_and(|l| l.names.is_none());
                    let playing = s.playing_for(&i.uid);
                    if (d.clearing() || half) && a.staying().next().is_none() && !playing {
                        return Ok(());
                    }
                    s.invalidate_owner();
                }
            }
            s.access_revision = s.access_revision.saturating_add(1);
            let a = Arc::make_mut(s.accounts.get_mut(&i.uid).ok_or("account_changed")?);
            a.allow_remote_account_records = false;
            if kind != "event" {
                a.leave(key.as_ref());
            }
            let next = Waiting {
                key,
                name,
                old_names,
                confirmed_ms: now,
                tries: 0,
            };
            if !waits {
                begin(a, kind, next, None)?;
                return s.introduce(&sync, &i.uid);
            }
            if kind == "account" {
                a.delivery.queue.clear();
            }
            a.delivery.queue.push(next);
            Ok(())
        })
    }
    /// What the last deletion has left, if the next one can start from that.
    /// The Worker takes nothing from anybody during a deletion, and refuses the
    /// next one if somebody was faster. So the old image without the deleted
    /// singer will do, and the account is read once after the last deletion.
    /// Whatever has to go to the Worker before the next one needs a new image.
    fn stats_left(&self, i: &Identity) -> Option<(u64, u64)> {
        let left = self.native_session.stats.job.left?;
        let s = self.stats_v2_store()?;
        let a = s.accounts.get(&i.uid)?;
        let sync = self.sync_store().ok()?;
        let idle = a.draft.is_empty() && a.sealed.is_empty() && a.awaiting_pull.is_empty();
        let idle = idle && s.newcomers(sync, &i.uid).next().is_none();
        (a.epoch.is_none() && idle).then_some(left)
    }
    fn stats_begin_next(&mut self, i: &Identity) -> Result<(), &'static str> {
        let left = self.stats_left(i);
        let sync = self.sync_store().map_err(|_| "state_unavailable")?.clone();
        self.change_stats(&i.uid, i.generation, |s| {
            let a = Arc::make_mut(s.accounts.get_mut(&i.uid).ok_or("account_changed")?);
            let next = a.delivery.queue.remove(0);
            // Once for each deletion, so that an open list shows whose turn it is.
            if next.tries == 0 {
                s.access_revision = s.access_revision.saturating_add(1);
            }
            let kind = if next.key.is_some() {
                "profile"
            } else {
                "account"
            };
            begin(a, kind, next, left)?;
            s.introduce(&sync, &i.uid)
        })
    }
    // Start at local confirmation, even while the worker is waiting
    // for a previously issued request.
    pub(crate) fn stats_arm_drain(&mut self, mono: u64) {
        let owner = self.stats_identity();
        let Some(i) = &owner else { return };
        if self
            .stats_v2_store()
            .and_then(|s| s.accounts.get(&i.uid))
            .is_some_and(|a| a.draining())
        {
            let rt = &mut self.native_session.stats;
            rt.select_owner(&owner);
            if matches!(rt.drain, DrainClock::Idle) {
                rt.start_drain(mono);
            }
        }
    }
    fn finish_drain(&mut self, i: &Identity) -> Result<(), &'static str> {
        self.change_stats(&i.uid, i.generation, |s| {
            let a = Arc::make_mut(s.accounts.get_mut(&i.uid).ok_or("account_changed")?);
            let d = &mut a.delivery;
            // A final delta can time out after an ACK. The Worker still checks the
            // revision and epoch. Never change a request after its first send.
            let rev = a
                .rev
                .iter()
                .chain(
                    a.awaiting_pull
                        .iter()
                        .filter_map(|b| b.receipt_rev.as_ref()),
                )
                .max_by_key(|r| r.parse::<u64>().ok())
                .ok_or("epoch_missing")?
                .clone();
            d.erase.as_mut().ok_or("erase_missing")?.expected_rev = rev;
            d.preparing_profile = false;
            // The expired retry is for merge/pull. This is a distinct erase,
            // never an early retry of the throttled request.
            d.retry_at = 0;
            d.rate_limit_until = None;
            d.failures = 0;
            Ok(())
        })
    }
    #[cfg(test)]
    pub(crate) fn stats_plan(&mut self, now: u64) -> Result<Plan, &'static str> {
        self.stats_plan_at(now, now)
    }
    pub(crate) fn stats_plan_at(&mut self, now: u64, mono: u64) -> Result<Plan, &'static str> {
        // The two services are independent. Neither waits for the other.
        let legacy = self.stats_identity().and_then(|i| {
            let d = &self.stats_v2_store()?.accounts.get(&i.uid)?.delivery;
            let at = d.legacy.as_ref()?.retry_at;
            Some((i, at.max(self.native_session.stats.legacy_retry_at)))
        });
        if let Some((i, at)) = &legacy
            && *at <= now
        {
            return Ok(Plan::Legacy(i.clone()));
        }
        Ok(match (self.stats_plan_delivery(now, mono)?, legacy) {
            (Plan::Wait(delay), Some((_, at))) => {
                Plan::Wait(Some(delay.unwrap_or(u64::MAX).min(at - now)))
            }
            (plan, _) => plan,
        })
    }
    fn stats_plan_delivery(&mut self, now: u64, mono: u64) -> Result<Plan, &'static str> {
        let identity = self.stats_identity();
        let rt = &mut self.native_session.stats;
        rt.select_owner(&identity);
        let Some(i) = identity else {
            rt.identity = None;
            return Ok(Plan::Wait(None));
        };
        let draining = self
            .stats_v2_store()
            .unwrap()
            .accounts
            .get(&i.uid)
            .filter(|a| a.draining() && a.epoch.is_some() && a.rev.is_some());
        let retry_at = draining.map(|a| a.delivery.retry_at);
        let rt = &mut self.native_session.stats;
        let budget = if let Some(retry) = retry_at {
            let until = match rt.drain {
                DrainClock::Idle => rt.start_drain(mono),
                DrainClock::Running(end) => end,
                DrainClock::Offline(_) if retry > now => return Ok(Plan::Wait(Some(retry - now))),
                DrainClock::Offline(left) => mono.saturating_add(left),
                DrainClock::Expired => 0,
            };
            if until > mono {
                rt.drain = DrainClock::Running(until);
            } else if !matches!(rt.drain, DrainClock::Expired) {
                // Bypass the old upload backoff once. Failure to checkpoint
                // the erase itself must still go through retry_local.
                rt.local_retry_at = 0;
                rt.local_rate_limit_until = 0;
                rt.drain = DrainClock::Expired;
            }
            Some(until.saturating_sub(mono))
        } else {
            rt.drain = DrainClock::Idle;
            None
        };
        if rt.local_retry_at > now {
            return Ok(Plan::Wait(Some(
                (rt.local_retry_at - now).min(budget.filter(|t| *t > 0).unwrap_or(u64::MAX)),
            )));
        }
        let result = self.stats_prepare(i, now, budget);
        if result.is_err() {
            self.native_session.stats.retry_local(now, 0);
        }
        result
    }
    fn stats_prepare(
        &mut self,
        i: Identity,
        now: u64,
        budget: Option<u64>,
    ) -> Result<Plan, &'static str> {
        if self.native_session.stats.identity.as_ref() != Some(&i)
            || !self.stats_v2_store().unwrap().accounts.contains_key(&i.uid)
        {
            if self.native_session.stats.recovery.contains(&i.uid) {
                self.stats_recover()?;
                self.native_session.stats.recovery.remove(&i.uid);
            }
            let blocked = self.stats_v2_change(&i.uid, i.generation, |a| {
                a.delivery.needs_pull = true;
                // Recovery starts a fresh window. Do not spend it sleeping
                // through a failure persisted by the previous process.
                if a.draining() {
                    a.delivery.interrupt_backoff();
                }
                Ok(a.delivery.blocked())
            })?;
            self.native_session.stats.local_failures = 0;
            self.native_session.stats.local_retry_at = 0;
            self.native_session.stats.check_blocked = blocked;
            self.native_session.stats.job = JobClock::default();
            self.native_session.stats.identity = Some(i.clone());
        }
        let a = &self.stats_v2_store().unwrap().accounts[&i.uid];
        let d = &a.delivery;
        let expired = budget == Some(0);
        let wait = |delay: u64| Ok(Plan::Wait(Some(delay.min(budget.unwrap_or(u64::MAX)))));
        if !expired && let Some(delay) = Delivery::sleep(d.retry_at, now) {
            return wait(delay);
        }
        if d.blocked() && !self.native_session.stats.check_blocked {
            return Ok(Plan::Wait(None));
        }

        let refresh = d.needs_pull || a.epoch.is_none() || a.rev.is_none();
        // The next deletion starts from the image that the last one has left.
        let waits = !d.frozen() && d.legacy.is_none() && !d.queue.is_empty();
        if waits && (!refresh || self.stats_left(&i).is_some()) {
            self.stats_begin_next(&i)?;
            return wait(0);
        }
        let op = if let Some(j) = &d.job {
            if d.blocked() {
                Op::Status(j.job_id.clone())
            } else {
                let next = self.native_session.stats.job.next_ms;
                // Never for longer, even if the clock was set back.
                if j.status == "running" && next > now {
                    return wait((next - now).min(15_000));
                }
                Op::Step(j.job_id.clone())
            }
        } else if let Some(e) = d.erase.as_ref().filter(|_| !d.preparing_profile) {
            if d.blocked() {
                // A blocked job is already admitted. Never repeat the POST.
                Op::Status(e.request_id.clone())
            } else {
                Op::Erase(e.clone())
            }
        } else if refresh && !expired {
            Op::Pull
        } else {
            let songs_wait = d.songs_wait(now);
            let index = if a.draining() {
                let find = |new: bool| {
                    let mut sealed = a.sealed.iter();
                    sealed.position(|b| a.drainable(b) && (!new || a.introduces(b)))
                };
                if expired {
                    None
                } else if let Some(n) = a.sealed.iter().position(|b| b.registers() && a.sendable(b))
                {
                    Some(n)
                } else if songs_wait.is_none() {
                    find(true).or_else(|| find(false))
                } else if a.sealed.iter().any(|b| a.unregistered(b)) {
                    self.stats_v2_change(&i.uid, i.generation, |a| a.register_next())?;
                    return wait(0);
                } else {
                    // Waiting for songs that cannot arrive is no use.
                    None
                }
            } else {
                // Names are taken all the same.
                let find = |song: bool| {
                    let mut sealed = a.sealed.iter();
                    sealed.position(|b| a.sendable(b) && (song || b.events.is_empty()))
                };
                songs_wait.and_then(|_| find(false)).or_else(|| find(true))
            };
            let Some(n) = index else {
                if a.draining() {
                    self.finish_drain(&i)?;
                    return wait(0);
                }
                return Ok(Plan::Wait(None));
            };
            if n > 0 {
                self.stats_v2_change(&i.uid, i.generation, |a| {
                    a.sealed[..=n].rotate_right(1);
                    Ok(())
                })?;
                return wait(0);
            }
            // Never drain a night's backlog in a tight loop. One worker, one
            // envelope per deadline, including definitive rejection and splits.
            let deadline = self.native_session.stats.next_merge_ms.max(d.merge_at);
            let songs_wait = songs_wait.filter(|_| !a.sealed[0].events.is_empty());
            if let Some(delay) = Delivery::sleep(deadline, now).max(songs_wait) {
                return wait(delay);
            }
            let b = &a.sealed[0];
            let fresh: Vec<_> = b
                .parents
                .profiles
                .iter()
                .map(|p| &p.singer_id)
                .filter(|id| a.profiles.get(*id).is_some_and(|p| p.local() && !p.sent))
                .cloned()
                .collect();
            if fresh.is_empty() {
                Op::Merge(b.clone())
            } else if a.last_pull_ms.is_none_or(|t| now.abs_diff(t) > FRESH_MS) {
                Op::Pull
            } else {
                // From here on the ID may exist in the cloud.
                self.stats_v2_change(&i.uid, i.generation, |a| {
                    for id in &fresh {
                        if let Some(p) = a.profiles.get_mut(id) {
                            p.sent = true;
                        }
                    }
                    Ok(())
                })?;
                return wait(0);
            }
        };
        Ok(Plan::Send(Box::new(Work {
            identity: i,
            account: a.clone(),
            deadline: budget
                .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms)),
            op,
        })))
    }
    pub(crate) fn stats_current(&self, w: &Work) -> bool {
        if self.stats_identity().as_ref() != Some(&w.identity) {
            return false;
        }
        let Some(a) = self
            .stats_v2_store()
            .and_then(|s| s.accounts.get(&w.identity.uid))
        else {
            return false;
        };
        let prev = &w.account;
        if a.rev != prev.rev
            || a.epoch != prev.epoch
            || a.cursor != prev.cursor
            || a.delivery.erase != prev.delivery.erase
            || a.delivery.preparing_profile != prev.delivery.preparing_profile
            || a.delivery.job != prev.delivery.job
        {
            return false;
        }
        match &w.op {
            Op::Merge(b) => {
                a.epoch.as_ref() == Some(&b.epoch)
                    && a.sealed.first() == Some(b)
                    && (if a.draining() {
                        a.goes_first(b)
                    } else {
                        !a.delivery.frozen()
                    })
            }
            _ => true,
        }
    }
    /// A step that only moved the count needs no checkpoint: a new start asks
    /// for the next step and is told the count again.
    fn stats_job_goes_on(&mut self, w: &Work, r: &Result<Reply, Error>, now: u64) -> bool {
        let d = &w.account.delivery;
        let (Ok(Reply::Job(new)), Op::Step(_), Some(old)) = (r, &w.op, &d.job) else {
            return false;
        };
        if old.status != "running" || d.failures > 0 {
            return false;
        }
        let known = delivery::Job {
            removed: new.removed,
            rev: new.rev.clone(),
            ..old.clone()
        };
        if *new != known || !rev(&new.rev) {
            return false;
        }
        let rt = &mut self.native_session.stats;
        rt.job.answered(Some(&old.status), new, now);
        rt.local_failures = 0;
        rt.local_retry_at = 0;
        rt.local_rate_limit_until = 0;
        true
    }
    pub(crate) fn stats_commit(
        &mut self,
        w: &Work,
        r: Result<Reply, Error>,
        now: u64,
    ) -> Result<(), &'static str> {
        if !self.stats_current(w) {
            return Err("stale_delivery");
        }
        if matches!(w.op, Op::Merge(_)) {
            self.native_session.stats.next_merge_ms = now.saturating_add(2000);
        }
        if matches!(r, Err(Error::Offline))
            && let Some(end) = w.deadline
        {
            self.native_session.stats.drain = DrainClock::Offline(
                end.saturating_duration_since(std::time::Instant::now())
                    .as_millis() as u64,
            );
        }
        let status_answered = matches!(
            &r,
            Ok(Reply::Blocked(_) | Reply::Job(_)) | Err(Error::Reject(Failure::NotFound))
        );
        let minimum = match &r {
            Err(Error::RateLimited(t) | Error::Paused(t)) => *t,
            _ => 0,
        };
        if self.stats_job_goes_on(w, &r, now) {
            return Ok(());
        }
        // Not even a name is taken. The deletion does not wait for that.
        let unknown = matches!(&r, Err(Error::Paused(_) | Error::StorageFull(_)))
            && matches!(&w.op, Op::Merge(b) if b.registers() && w.account.draining());
        let used_up = matches!(&r, Err(Error::Paused(_)));
        let mut clock = self.native_session.stats.job;
        let mut waits = 0;
        clock.left = None;
        if let Ok(Reply::Job(job)) = &r {
            if job.status == "done" {
                clock.left = job.epoch.parse().ok().zip(job.rev.parse().ok());
            }
            let status = w.account.delivery.job.as_ref().map(|j| j.status.as_str());
            waits = clock.answered(status, job, now);
        }
        let result = self.change_stats(&w.identity.uid, w.identity.generation, |s| {
            let mut accepted = None;
            let a = Arc::make_mut(
                s.accounts
                    .get_mut(&w.identity.uid)
                    .ok_or("account_changed")?,
            );
            let mut invalidate = false;
            let checking_blocked = a.delivery.blocked();
            match (r, &w.op) {
                (Ok(Reply::Image(image)), Op::Pull) => image.publish(a, now)?,
                (Ok(Reply::Ack(r)), Op::Merge(b)) => a.ack(b, &r, now)?,
                (Ok(Reply::Blocked(id)), Op::Erase(_) | Op::Status(_) | Op::Step(_)) => {
                    if a.delivery
                        .erase
                        .as_ref()
                        .is_some_and(|e| e.request_id != id)
                        || a.delivery.job.as_ref().is_some_and(|j| j.job_id != id)
                    {
                        return Err("invalid_job");
                    }
                    // No trustworthy epoch/count. Keep the original request or
                    // job frozen and never infer zero removals.
                    a.delivery.issue = Some(Failure::Blocked);
                    a.delivery.retry_at = 0;
                    if let Some(job) = &mut a.delivery.job {
                        job.status = "blocked".into();
                    }
                }
                (Ok(Reply::Job(job)), Op::Erase(_) | Op::Status(_) | Op::Step(_)) => {
                    let id = match &w.op {
                        Op::Erase(e) => &e.request_id,
                        Op::Status(id) | Op::Step(id) => id,
                        _ => unreachable!(),
                    };
                    if &job.job_id != id
                        || a.delivery
                            .erase
                            .as_ref()
                            .is_some_and(|e| job.epoch.parse::<u64>().ok() <= e.epoch.parse().ok())
                        || a.delivery
                            .job
                            .as_ref()
                            .is_some_and(|j| j.epoch != job.epoch)
                        || !rev(&job.rev)
                        || !rev(&job.epoch)
                        || job.epoch == "0"
                    {
                        return Err("invalid_job");
                    }
                    let erase = a.delivery.erase.take();
                    if let Some(e) = &erase {
                        a.delivery.accepted_erase(e);
                        a.delivery.removing = a.removed_by(e);
                    }
                    a.succeeded();
                    if a.epoch.is_some() {
                        a.epoch_fence();
                        invalidate = true;
                    }
                    accepted = erase;
                    if job.status == "done" {
                        a.delivery.job = None;
                        a.delivery.removing.clear();
                    } else {
                        if job.status == "blocked" {
                            a.delivery.issue = Some(Failure::Blocked);
                        } else {
                            a.delivery.retry_at = now.saturating_add(waits);
                        }
                        a.delivery.job = Some(job);
                    }
                }
                (Err(Error::Reject(Failure::NotFound)), Op::Erase(e)) if e.kind == "profile" => {
                    // The first songs of this singer never arrived.
                    a.delivery.erase = None;
                    a.delivery.accepted_erase(e);
                    a.delivery.remember_unmet(e.key.clone(), e.confirmed_ms);
                    a.delivery.needs_pull = true;
                    a.succeeded();
                    accepted = Some(e.clone());
                }
                (Err(Error::Reject(Failure::NotFound)), Op::Status(_) | Op::Step(_)) => {
                    // The Worker expires terminal jobs. No progress or removal count
                    // can be inferred; only a fresh snapshot may reopen reads.
                    // Whoever is still in there is deleted by a new job.
                    a.delivery.job = None;
                    accepted = a.delivery.erase.take();
                    let mut gone = std::mem::take(&mut a.delivery.removing);
                    if let Some(e) = &accepted {
                        a.delivery.accepted_erase(e);
                        gone.extend(a.removed_by(e));
                    }
                    for w in gone {
                        a.delivery.remember_unmet(w.key, w.confirmed_ms);
                    }
                    if a.epoch.is_some() {
                        a.epoch_fence();
                        invalidate = true;
                    }
                    a.cursor = None;
                    a.delivery.needs_pull = true;
                    a.succeeded();
                }
                (Err(Error::Reject(Failure::EpochChanged)), _) => {
                    let erase = a.delivery.erase.take();
                    a.epoch_fence();
                    if let Some(e) = erase {
                        a.retry_erase(e, Failure::EpochChanged, now);
                    }
                    invalidate = true;
                }
                (Err(Error::Expired), Op::Pull) => {
                    a.cursor = None;
                    a.delivery.needs_pull = true;
                    if w.account.cursor.is_none() {
                        a.transient(now, 0);
                    }
                }
                // This client wrote a body that the Worker cannot read. That
                // says nothing about the songs, so keep them.
                (Err(Error::Reject(Failure::InvalidRecord)), Op::Merge(_)) => a.transient(now, 0),
                (Err(Error::Reject(reason)), Op::Merge(b)) => a.reject(b, reason, now)?,
                (Err(Error::Reject(Failure::RevisionChanged)), Op::Erase(e)) => {
                    a.delivery.erase = None;
                    a.succeeded();
                    a.retry_erase(e.clone(), Failure::RevisionChanged, now);
                }
                (Err(Error::Reject(reason)), Op::Erase(e)) => {
                    a.delivery.issue = Some(reason);
                    a.delivery.erase = None;
                    a.delivery.needs_pull = true;
                    a.refuse_erase(e.clone(), reason);
                }
                (Err(Error::ServiceBusy(delay)), _) => {
                    // A queued erase already fenced every reader. Repeated 503s
                    // while frozen or unavailable don't represent new access changes.
                    invalidate = !a.delivery.frozen() && !a.delivery.unavailable;
                    a.transient(now, delay);
                    a.delivery.unavailable = true;
                }
                (
                    Err(Error::Paused(delay) | Error::StorageFull(delay)),
                    Op::Merge(_) | Op::Erase(_) | Op::Step(_),
                ) => {
                    let until = if used_up {
                        a.pause(now, delay)
                    } else {
                        a.storage_full(now, delay)
                    };
                    match &w.op {
                        Op::Merge(_) if unknown => drop(a.sealed.remove(0)),
                        Op::Merge(b) if b.events.is_empty() => a.delivery.merge_at = until,
                        Op::Merge(_) => {}
                        _ => a.hold_erase(until),
                    }
                }
                (Err(Error::RateLimited(delay) | Error::Paused(delay)), _) => {
                    a.transient(now, 0);
                    let until = now.saturating_add(delay.min(delivery::PAUSE_LIMIT_MS));
                    a.delivery.rate_limit_until = Some(until);
                    a.delivery.retry_at = a.delivery.retry_at.max(until);
                    a.delivery.issue = Some(Failure::RateLimited);
                }
                (Err(Error::Offline), _) => {
                    a.transient(now, 0);
                    if a.draining() {
                        a.delivery.needs_pull = true;
                    }
                }
                (Err(Error::Retry(delay)), _) => a.transient(now, delay),
                (Err(Error::Stale), _) => return Err("stale_delivery"),
                _ => a.transient(now, 0),
            }
            if checking_blocked && a.delivery.erase.is_some() {
                // Even transient status errors must not turn GET into POST.
                a.delivery.issue = Some(Failure::Blocked);
            }
            if let Some(e) = accepted.filter(|e| e.kind != "event") {
                forget(a, e.into());
            }
            if invalidate {
                s.access_revision = s.access_revision.saturating_add(1);
            }
            Ok(())
        });
        let rt = &mut self.native_session.stats;
        match result {
            Ok(()) => {
                rt.job = clock;
                if unknown {
                    rt.drain = DrainClock::Expired;
                }
                rt.local_failures = 0;
                rt.local_retry_at = 0;
                rt.local_rate_limit_until = 0;
                // A transient GET failure must not consume the startup
                // or manual recheck. Only a committed answer counts.
                if status_answered {
                    rt.check_blocked = false;
                }
            }
            Err("stale_delivery") => {}
            Err(_) => rt.retry_local(now, minimum),
        }
        result
    }

    fn stats_legacy(&self, i: &Identity) -> Option<&Legacy> {
        (self.stats_identity().as_ref() == Some(i))
            .then(|| self.stats_v2_store()?.accounts.get(&i.uid))
            .flatten()?
            .delivery
            .legacy
            .as_ref()
    }
    /// The next v1 singer to delete, or an empty ID for the whole account.
    /// None as long as a fresh read of the v1 names is missing.
    pub(crate) fn stats_legacy_next(
        &self,
        i: &Identity,
    ) -> Result<Option<Option<String>>, &'static str> {
        let legacy = self.stats_legacy(i).ok_or("account_changed")?;
        Ok(legacy.ids.as_ref().map(|ids| ids.first().cloned()))
    }
    /// Call after a complete read of the v1 account, under the same lock that
    /// the v1 deliveries take.
    pub(crate) fn stats_legacy_found(&mut self, i: &Identity) -> Result<(), &'static str> {
        let legacy = self.stats_legacy(i).ok_or("account_changed")?;
        let names = legacy.names.clone().ok_or("account_changed")?;
        let view = &self
            .sync_store()
            .ok()
            .and_then(|s| s.accounts.get(&i.uid))
            .ok_or("account_changed")?
            .view;
        let ids = view
            .singers
            .iter()
            .filter(|s| names.contains(&user_sync::past_name_key(&s.display_name)))
            .map(|s| s.singer_id.clone())
            .collect();
        self.stats_v2_change(&i.uid, i.generation, |a| {
            a.delivery.legacy.as_mut().ok_or("account_changed")?.ids = Some(ids);
            Ok(())
        })
    }
    /// One v1 record is gone. With no ID, all of them are.
    pub(crate) fn stats_legacy_gone(
        &mut self,
        i: &Identity,
        id: Option<&str>,
    ) -> Result<(), &'static str> {
        self.stats_legacy(i).ok_or("account_changed")?;
        self.stats_v2_change(&i.uid, i.generation, |a| {
            let d = &mut a.delivery;
            match (id, &mut d.legacy) {
                (Some(id), Some(legacy)) => {
                    if let Some(ids) = &mut legacy.ids {
                        ids.remove(id);
                    }
                    legacy.failures = 0;
                }
                _ => d.legacy = None,
            }
            Ok(())
        })
    }
    /// The service cannot say yet whether a deletion holds. That is no failure.
    pub(crate) fn stats_legacy_waits(&mut self, i: &Identity, now: u64, after: u64) {
        self.stats_legacy_again(i, 0, now.saturating_add(after.min(3_600_000)));
    }
    pub(crate) fn stats_legacy_failed(&mut self, i: &Identity, now: u64, after: u64) {
        let Some(failures) = self.stats_legacy(i).map(|l| l.failures.saturating_add(1)) else {
            return;
        };
        let delay = (1000u64 << failures.min(12)).max(after).min(3_600_000);
        self.stats_legacy_again(i, failures, now.saturating_add(delay));
    }
    fn stats_legacy_again(&mut self, i: &Identity, failures: u32, at: u64) {
        if self.stats_legacy(i).is_none() {
            return;
        }
        self.native_session.stats.legacy_retry_at = at;
        let _ = self.stats_v2_change(&i.uid, i.generation, |a| {
            if let Some(legacy) = &mut a.delivery.legacy {
                legacy.failures = failures;
                legacy.retry_at = at;
            }
            Ok(())
        });
    }
}
