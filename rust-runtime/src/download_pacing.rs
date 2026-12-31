// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The native session owns this execution handle. There is one bucket for the
//! whole Host, including transfers which were already running at cast start.
use bilikara_rust::download_pacing::Policy;
use std::{
    collections::{HashMap, VecDeque},
    io,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Gate {
    authorized: std::sync::atomic::AtomicU64,
    enabled: std::sync::atomic::AtomicBool,
    busy: std::sync::atomic::AtomicBool,
    tracked: std::sync::atomic::AtomicBool,
    disabled: std::sync::atomic::AtomicBool,
    #[cfg(all(test, feature = "native-host"))]
    pub(crate) peak_slots: std::sync::atomic::AtomicUsize,
    state: Mutex<Bucket>,
    wake: Condvar,
}

#[derive(Default)]
struct Bucket {
    policy: Policy,
    updated: Option<Instant>,
    block_until: Option<Instant>,
    last: Option<Instant>,
    // Fixed point, 8,000,000 units per byte when multiplying kbps by ns.
    credit: [u128; 2],
    revision: u64,
    slots: usize,
    external: usize,
    tracks: HashMap<u64, Activity>,
    sequence: u64,
    pending: [VecDeque<u64>; 3],
    granted: u64,
    arrived: u64,
    waited_ms: u64,
    last_progress: Option<Instant>,
}

const BYTE: u128 = 8_000_000;

// Count requests by attempt, including ranges opened before promotion.
// A Slot holds its Track alive until its response is dropped.
#[derive(Default)]
struct Activity {
    tracks: usize,
    slots: usize,
}

impl Bucket {
    fn replenish(&mut self, now: Instant) {
        let ns = now
            .saturating_duration_since(self.last.replace(now).unwrap_or(now))
            .as_nanos();
        for urgent in [false, true] {
            let rate = self.rate(urgent);
            let credit = &mut self.credit[usize::from(urgent)];
            let max = (rate * 50 / 8).clamp(16384, 131072) * BYTE;
            *credit = if rate == 0 {
                0
            } else {
                (*credit + ns * rate).min(max)
            };
        }
    }
    fn rate(&self, urgent: bool) -> u128 {
        if urgent {
            u128::from(self.policy.urgent_kbps)
        } else {
            self.policy.kbps as u128
        }
    }
    fn admission(&self, authorized_token: Option<u64>, now: Instant) -> (bool, bool) {
        let age = self
            .updated
            .map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        let unrestricted = !self.policy.limited() || age >= Duration::from_secs(2);
        let urgent = age < Duration::from_secs(1)
            && self
                .policy
                .urgent
                .is_some_and(|n| Some(n.token) == authorized_token);
        (unrestricted, urgent)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    revision: u64,
    lane: usize,
}

// All Range workers share the same total deadline. Exclude the union of
// their actual gate waits, never a sum of simultaneous waits.
#[derive(Default)]
struct WaitClock {
    waiters: usize,
    since: Option<Instant>,
    elapsed: Duration,
}
impl WaitClock {
    fn begin(&mut self, now: Instant) {
        self.since.get_or_insert(now);
        self.waiters += 1;
    }
    fn end(&mut self, now: Instant) {
        self.waiters -= 1;
        if self.waiters == 0 {
            self.elapsed = self.total(now);
            self.since = None;
        }
    }
    fn total(&self, now: Instant) -> Duration {
        self.elapsed
            + self
                .since
                .map_or(Duration::ZERO, |start| now.saturating_duration_since(start))
    }
}

pub(crate) struct Track {
    gate: Arc<Gate>,
    token: u64,
    waits: Mutex<WaitClock>,
}
impl Drop for Track {
    fn drop(&mut self) {
        let mut state = self.gate.lock();
        if let Some(n) = state.tracks.get_mut(&self.token) {
            n.tracks -= 1;
            if n.tracks == 0 {
                state.tracks.remove(&self.token);
            }
        }
        self.gate.sync_activity(&state);
    }
}

#[cfg(feature = "native-host")]
#[derive(Default, Clone, Copy)]
pub(crate) struct Stats {
    pub downloading: bool,
    pub quiet: bool,
    pub pacing_enabled: bool,
    pub active: usize,
    pub waiting: usize,
    pub granted: u64,
    pub arrived: u64,
    pub waited_ms: u64,
    pub external: usize,
}

impl Gate {
    fn lock(&self) -> std::sync::MutexGuard<'_, Bucket> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn track(self: &Arc<Self>, token: u64) -> Arc<Track> {
        let mut state = self.lock();
        state.tracks.entry(token).or_default().tracks += 1;
        self.sync_activity(&state);
        drop(state);
        Arc::new(Track {
            gate: self.clone(),
            token,
            waits: Mutex::default(),
        })
    }
    #[cfg(feature = "native-host")]
    pub fn authorize(&self, token: u64) {
        self.authorized
            .store(token, std::sync::atomic::Ordering::Release)
    }
    pub fn authorized(&self) -> u64 {
        self.authorized.load(std::sync::atomic::Ordering::Acquire)
    }
    // Writers serialize under the bucket lock. Cast recovery reads this
    // under AppState without taking a second lock. A child process that is
    // already running cannot be paused by the native byte gate.
    fn sync_activity(&self, state: &Bucket) {
        let paused = state.policy.paused
            && state
                .updated
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        self.tracked.store(
            !state.tracks.is_empty(),
            std::sync::atomic::Ordering::Release,
        );
        self.busy.store(
            state.external != 0 || (!state.tracks.is_empty() && !paused),
            std::sync::atomic::Ordering::Release,
        );
    }
    // This switch is independent of asynchronous samples. Even a publish
    // already in flight at commit cannot reinstate a disabled limit.
    #[cfg(feature = "native-host")]
    pub fn set_enabled(&self, enabled: bool) {
        if self.pacing_enabled() != enabled {
            self.disabled
                .store(!enabled, std::sync::atomic::Ordering::Release);
            self.wake.notify_all();
        }
    }
    pub fn pacing_enabled(&self) -> bool {
        !self.disabled.load(std::sync::atomic::Ordering::Acquire)
    }
    #[cfg(feature = "native-host")]
    pub fn downloads_quiet(&self) -> bool {
        let busy = if self.pacing_enabled() {
            &self.busy
        } else {
            &self.tracked
        };
        !busy.load(std::sync::atomic::Ordering::Acquire)
    }
    #[cfg(feature = "native-host")]
    pub fn stats(&self, token: Option<u64>) -> (Stats, bool) {
        let s = self.lock();
        (
            Stats {
                downloading: !s.tracks.is_empty(),
                quiet: self.downloads_quiet(),
                pacing_enabled: self.pacing_enabled(),
                active: s.slots,
                external: s.external,
                waiting: s.pending.iter().map(VecDeque::len).sum(),
                granted: s.granted,
                arrived: s.arrived,
                waited_ms: s.waited_ms,
            },
            token.is_some_and(|t| s.tracks.contains_key(&t)),
        )
    }
    #[cfg(feature = "native-host")]
    pub fn publish(&self, policy: Policy, ms: u64) {
        let mut state = self.lock();
        let now = Instant::now();
        state.replenish(now);
        let changed = policy.urgent.map(|n| n.token) != state.policy.urgent.map(|n| n.token);
        if changed
            || policy.kbps != state.policy.kbps
            || policy.urgent_kbps != state.policy.urgent_kbps
        {
            state.revision = state.revision.wrapping_add(1);
        }
        if changed {
            state.credit[1] = 0;
        }
        if policy.kbps < state.policy.kbps {
            state.credit[0] = 0;
        }
        state.policy = policy;
        self.enabled
            .store(policy.limited(), std::sync::atomic::Ordering::Release);
        state.updated = Some(now);
        self.sync_activity(&state);
        state.block_until = now.checked_add(Duration::from_millis(
            policy.block_requests_until.saturating_sub(ms),
        ));
        drop(state);
        self.wake.notify_all();
    }
}

#[derive(Clone, Copy)]
enum Permit {
    Request,
    External,
    Read,
}

pub(crate) struct Slot {
    track: Arc<Track>,
    external: bool,
}
impl Drop for Slot {
    fn drop(&mut self) {
        let mut state = self.track.gate.lock();
        if self.external {
            state.external -= 1;
            self.track.gate.sync_activity(&state);
        } else {
            state.slots -= 1;
            state
                .tracks
                .get_mut(&self.track.token)
                .expect("live track")
                .slots -= 1;
        }
        drop(state);
        self.track.gate.wake.notify_all();
    }
}

impl Track {
    fn waits(&self) -> std::sync::MutexGuard<'_, WaitClock> {
        self.waits.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A hint for replacing a slow range. Admission still goes through request().
    pub fn single_slot(&self) -> bool {
        let gate = &self.gate;
        let state = gate.lock();
        let (unlimited, urgent) = state.admission(
            (gate.authorized() == self.token).then_some(self.token),
            Instant::now(),
        );
        gate.pacing_enabled() && !unlimited && !urgent && state.policy.slots() == 1
    }

    pub fn local_wait(&self, now: Instant) -> Duration {
        self.waits().total(now)
    }

    // Do not hold this lock over a request, read, progress callback or disk IO.
    fn acquire(
        &self,
        kind: Permit,
        requested: usize,
        mut stop: impl FnMut() -> io::Result<()>,
    ) -> io::Result<(usize, Option<Grant>)> {
        let gate = &self.gate;
        let mut s = gate.lock();
        let index = kind as usize;
        let start = Instant::now();
        let mut watchdog_start = start;
        let id = s.sequence;
        s.sequence = s.sequence.wrapping_add(1);
        s.pending[index].push_back(id);
        let mut revision = None;
        let mut waiting = false;
        let result = loop {
            if let Err(e) = stop() {
                break Err(e);
            }
            let now = Instant::now();
            let (unlimited, urgent) = if gate.pacing_enabled() {
                s.admission((gate.authorized() == self.token).then_some(self.token), now)
            } else {
                (true, false)
            };
            let mut wait = Duration::from_millis(50);
            if s.policy.paused && unlimited {
                // A stale policy fails open, including the quiet signal.
                gate.sync_activity(&s);
            }
            if s.policy.paused && !unlimited {
                watchdog_start = now;
            } else if unlimited || urgent || s.pending[index].front() == Some(&id) {
                match kind {
                    Permit::Request
                        if unlimited
                            // Count existing requests across promotion. Reserve two
                            // priority slots even if other tracks filled the pool.
                            || (urgent && (s.slots < s.policy.urgent_slots()
                                || s.tracks[&self.token].slots < 2))
                            || (!urgent
                                && s.slots < s.policy.slots()
                                && s.block_until.is_none_or(|until| now >= until)) =>
                    {
                        s.slots += 1;
                        #[cfg(all(test, feature = "native-host"))]
                        self.gate
                            .peak_slots
                            .fetch_max(s.slots, std::sync::atomic::Ordering::Relaxed);
                        s.tracks.get_mut(&self.token).expect("live track").slots += 1;
                        break Ok(0);
                    }
                    Permit::External if unlimited || urgent || s.external == 0 => {
                        s.external += 1;
                        gate.sync_activity(&s);
                        break Ok(0);
                    }
                    Permit::Read if unlimited => break Ok(requested),
                    Permit::Read => {
                        s.replenish(now);
                        let take = requested.min(16384);
                        let desired = take.min(4096) as u128 * BYTE;
                        let lane = usize::from(urgent);
                        if s.credit[lane] >= desired {
                            let size = take.min((s.credit[lane] / BYTE) as usize);
                            s.credit[lane] -= size as u128 * BYTE;
                            revision = Some(Grant {
                                revision: s.revision,
                                lane,
                            });
                            break Ok(size);
                        }
                        let ns = (desired - s.credit[lane]).div_ceil(s.rate(urgent)) as u64;
                        wait = wait.min(Duration::from_nanos(ns.max(100_000)));
                    }
                    _ => {}
                }
            }
            if !matches!(kind, Permit::External) {
                // Queued ranges can legitimately wait for a slow transfer
                // to release a slot. Only actual byte progress buys time.
                let progress = match kind {
                    Permit::Request => s
                        .last_progress
                        .unwrap_or(watchdog_start)
                        .max(watchdog_start),
                    _ => watchdog_start,
                };
                if now.saturating_duration_since(progress)
                    >= crate::http_downloader::MEDIA_IDLE_TIMEOUT
                {
                    break Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "download pacing idle timeout",
                    ));
                }
                if !waiting {
                    self.waits().begin(now);
                    waiting = true;
                }
            }
            s = gate
                .wake
                .wait_timeout(s, wait)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        if waiting {
            self.waits().end(Instant::now());
        }
        s.pending[index].retain(|k| *k != id);
        s.waited_ms = s
            .waited_ms
            .saturating_add(start.elapsed().as_millis() as u64);
        let more = !s.pending[index].is_empty();
        drop(s);
        if more {
            gate.wake.notify_all()
        }
        result.map(|n| (n, revision))
    }
    pub fn request(
        self: &Arc<Self>,
        external: bool,
        stop: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Slot> {
        self.acquire(
            if external {
                Permit::External
            } else {
                Permit::Request
            },
            0,
            stop,
        )?;
        Ok(Slot {
            track: self.clone(),
            external,
        })
    }
    pub fn read_budget(
        &self,
        limit: usize,
        stop: impl FnMut() -> io::Result<()>,
    ) -> io::Result<(usize, Option<Grant>)> {
        // Outside casting there is no per-chunk lock or token accounting.
        if !self.gate.enabled.load(std::sync::atomic::Ordering::Acquire)
            || !self.gate.pacing_enabled()
        {
            return Ok((limit, None));
        }
        self.acquire(Permit::Read, limit, stop)
    }
    pub fn charged(&self, bytes: usize, arrived: usize, unused: usize, revision: Option<Grant>) {
        if !self.gate.enabled.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let mut state = self.gate.lock();
        if let Some(grant) = revision.filter(|g| g.revision == state.revision) {
            state.credit[grant.lane] += unused as u128 * BYTE;
        }
        if bytes > 0 {
            state.last_progress = Some(Instant::now());
        }
        state.granted = state.granted.saturating_add(bytes as u64);
        state.arrived = state.arrived.saturating_add(arrived as u64);
    }
}

#[cfg(all(test, feature = "native-host"))]
mod tests {
    use super::*;
    use bilikara_rust::download_pacing::{Input, Next};
    #[test]
    fn pacing_pause_blocks_reads_and_requests_but_not_cancellation() {
        let gate = Arc::new(Gate::default());
        assert!(gate.downloads_quiet());
        let track = gate.track(17);
        assert!(!gate.downloads_quiet());
        let external = track.request(true, || Ok(())).unwrap();
        let mut policy = Policy::default();
        policy.paused = true;
        gate.publish(policy, 0);
        assert!(!gate.downloads_quiet());
        drop(external);
        assert!(gate.downloads_quiet());
        assert!(gate.stats(None).0.downloading);
        for kind in [Permit::Read, Permit::Request, Permit::External] {
            let mut calls = 0;
            let result = track.acquire(kind, 65536, || {
                calls += 1;
                if calls >= 2 {
                    Err(io::ErrorKind::Interrupted.into())
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        }
        let policy = Policy::default().step(Input {
            stream: Some((1, 2)),
            ..Default::default()
        });
        gate.publish(policy, 200);
        assert!(!gate.downloads_quiet());
        assert!(track.read_budget(65536, || Ok(())).unwrap().1.is_some());
        gate.publish(Policy::default(), 400);
        assert_eq!(track.read_budget(65536, || Ok(())).unwrap(), (65536, None));
        drop(track);
        assert!(gate.downloads_quiet());
    }
    #[test]
    fn pacing_one_shared_slot_cancel_and_wake_on_cast_end() {
        let gate = Arc::new(Gate::default());
        let a = gate.track(1);
        let b = gate.track(2);
        let both = [
            a.request(false, || Ok(())).unwrap(),
            b.request(false, || Ok(())).unwrap(),
        ];
        let policy = Policy::default().step(Input {
            stream: Some((3, 4)),
            ..Default::default()
        });
        gate.publish(policy, 0);
        let mut polls = 0;
        assert!(
            b.request(false, || {
                polls += 1;
                if polls >= 2 {
                    Err(io::ErrorKind::Interrupted.into())
                } else {
                    Ok(())
                }
            })
            .is_err()
        );
        assert_eq!(gate.stats(None).0.waiting, 0);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| b.request(false, || Ok(())).unwrap());
            let start = Instant::now();
            while gate.stats(None).0.waiting == 0 {
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::yield_now();
            }
            gate.publish(Policy::default(), 0);
            drop(waiting.join().unwrap());
        });
        drop(both);
        assert_eq!(gate.stats(None).0.active, 0);
    }

    #[test]
    fn overlapping_ranges_pause_the_track_deadline_only_once() {
        let mut waits = WaitClock::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        waits.begin(at(100));
        waits.begin(at(150));
        waits.end(at(200));
        assert_eq!(waits.total(at(250)), Duration::from_millis(150));
        waits.end(at(300));
        waits.begin(at(500));
        waits.end(at(510));
        assert_eq!(waits.total(at(700)), Duration::from_millis(210));
    }

    #[test]
    fn stale_budget_releases_bytes_and_slots_without_another_publish() {
        let gate = Arc::new(Gate::default());
        let a = gate.track(1);
        let b = gate.track(2);
        let held = a.request(false, || Ok(())).unwrap();
        let policy = Policy::default().step(Input {
            stream: Some((3, 4)),
            ..Default::default()
        });
        gate.publish(policy, 0);
        assert!(a.read_budget(65536, || Ok(())).unwrap().0 <= 16384);
        gate.lock().updated = Some(Instant::now() - Duration::from_secs(2));
        assert_eq!(a.read_budget(65536, || Ok(())).unwrap(), (65536, None));
        let mut polls = 0;
        let second = b
            .request(false, || {
                polls += 1;
                if polls > 1 {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                Ok(())
            })
            .unwrap();
        drop((held, second));
        gate.publish(policy, 0);
        assert!(a.read_budget(65536, || Ok(())).unwrap().0 <= 16384);
    }

    #[test]
    fn pacing_switch_wakes_paused_transfers_without_a_sampler_tick() {
        let gate = Arc::new(Gate::default());
        let track = gate.track(8);
        let mut policy = Policy::default();
        policy.paused = true;
        gate.publish(policy, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(|| {
                tx.send(track.read_budget(65536, || Ok(())).unwrap())
                    .unwrap()
            });
            let start = Instant::now();
            while gate.stats(None).0.waiting == 0 {
                assert!(start.elapsed() < Duration::from_secs(1));
                std::thread::yield_now();
            }
            gate.set_enabled(false);
            assert_eq!(
                rx.recv_timeout(Duration::from_millis(200)).unwrap(),
                (65536, None)
            );
            assert!(!gate.downloads_quiet());
            let a = track.request(true, || Ok(())).unwrap();
            let b = track.request(true, || Ok(())).unwrap();
            drop((a, b));
            gate.set_enabled(true);
            assert!(gate.downloads_quiet());
        });
    }
    #[test]
    fn pacing_pause_expires_and_only_an_actual_stall_revokes_the_lane() {
        use bilikara_rust::download_pacing::{Delivery, Health};
        let mut controller = crate::app_state::native_session::pacing::Controller::default();
        let gate = controller.gate.clone();
        let track = gate.track(21);
        let input = |now_ms, pending_ms| Input {
            now_ms,
            stream: Some((7, 3)),
            health: Health::Healthy,
            downloading: true,
            next: Some(Next {
                token: 21,
                playback: 5,
                remaining_ms: 15_000,
            }),
            delivery: Delivery {
                pending_ms,
                need_bps: Some(4_000_000),
                ..Default::default()
            },
            ..Default::default()
        };
        gate.publish(controller.step(input(0, 0)), 0);
        assert_eq!(gate.authorized(), 21);
        assert_eq!(gate.lock().rate(true), 16000);
        assert_eq!(
            track.read_budget(16384, || Ok(())).unwrap().1.unwrap().lane,
            1
        );
        gate.publish(controller.step(input(200, 919)), 200);
        assert_eq!(gate.authorized(), 21);
        gate.publish(
            controller.step(Input {
                health: Health::FileStall,
                ..input(400, 500)
            }),
            400,
        );
        assert_eq!(gate.authorized(), 0);
        assert_eq!(
            track.read_budget(16384, || Ok(())).unwrap().1.unwrap().lane,
            0
        );
        gate.publish(controller.step(input(5200, 5000)), 5200);
        assert!(gate.downloads_quiet());
        gate.lock().updated = Some(Instant::now() - Duration::from_secs(2));
        assert_eq!(track.read_budget(65536, || Ok(())).unwrap(), (65536, None));
        assert!(!gate.downloads_quiet());
    }

    #[test]
    fn wifi_link_bucket_can_supply_a_287_mbps_download_on_fast_wifi() {
        use bilikara_rust::download_pacing::Health;
        let fulfilled = |link| {
            let policy = (0..12).fold(Policy::default(), |p, t| {
                p.step(Input {
                    stream: Some((7, 1)),
                    health: Health::Healthy,
                    downloading: true,
                    now_ms: t * 1000,
                    link,
                    ..Default::default()
                })
            });
            let now = Instant::now();
            let mut bucket = Bucket {
                policy,
                last: Some(now),
                ..Default::default()
            };
            let mut bytes = 0;
            for ms in 1..=1000 {
                bucket.replenish(now + Duration::from_millis(ms));
                // 287 Mbps offered by the CDN. Charge in at most 16 KiB chunks.
                let mut demand = 35875;
                while demand > 0 {
                    let take = demand.min(16384).min(bucket.credit[0] / BYTE);
                    if take == 0 {
                        break;
                    }
                    bucket.credit[0] -= take * BYTE;
                    bytes += take;
                    demand -= take;
                }
            }
            bytes
        };
        assert_eq!(fulfilled(None), 6_000_000);
        assert_eq!(fulfilled(Some((2462, 206))), 6_000_000);
        assert_eq!(fulfilled(Some((5240, 1253))), 35_875_000);
    }
    #[test]
    fn pacing_fast_link_scales_requests_for_the_same_head_and_retracts_on_backoff() {
        use bilikara_rust::download_pacing::Health;
        let gate = Arc::new(Gate::default());
        let a = gate.track(21);
        let b = gate.track(21);
        let attempt = |track: &Arc<Track>| {
            let mut first = true;
            track.request(false, || {
                if std::mem::take(&mut first) {
                    Ok(())
                } else {
                    Err(io::ErrorKind::Interrupted.into())
                }
            })
        };
        let mut input = Input {
            stream: Some((7, 1)),
            health: Health::Healthy,
            downloading: true,
            link: Some((5240, 2401)),
            ..Default::default()
        };
        let mut policy = Policy::default();
        for t in 0..10 {
            input.now_ms = t * 1000;
            policy = policy.step(input);
        }
        assert_eq!(policy.kbps, 384_000);
        gate.publish(policy, input.now_ms);
        let mut held: Vec<_> = (0..42).map(|_| attempt(&a).unwrap()).collect();
        input.next = Some(Next {
            token: 21,
            playback: 1,
            remaining_ms: 30_000,
        });
        policy = policy.step(input);
        assert_eq!(policy.urgent_kbps, 384_000);
        gate.authorize(21);
        gate.publish(policy, input.now_ms);
        held.truncate(1);
        held.extend((1..48).map(|_| attempt(&b).unwrap()));
        assert!(
            attempt(&a).is_err(),
            "existing requests count across promotion"
        );
        assert_eq!(gate.stats(None).0.active, 48);
        input.health = Health::Congested;
        policy = policy.step(input);
        assert_eq!(policy.urgent_kbps, 192_000);
        gate.publish(policy, input.now_ms);
        held.truncate(24);
        assert!(attempt(&b).is_err());
        held.pop();
        assert!(attempt(&a).is_ok());
        drop(held);
        assert_eq!(gate.stats(None).0.active, 0);
    }

    #[test]
    fn pacing_urgent_tracks_share_one_peak_limit() {
        let gate = Arc::new(Gate::default());
        let tracks = [gate.track(21), gate.track(21)];
        let policy = Policy::default().step(Input {
            delivery: bilikara_rust::download_pacing::Delivery {
                need_bps: Some(40_000_000),
                ..Default::default()
            },
            stream: Some((1, 2)),
            next: Some(Next {
                playback: 1,
                token: 21,
                remaining_ms: 30_000,
            }),
            ..Default::default()
        });
        gate.authorize(21);
        gate.publish(policy, 0);
        let start = Instant::now();
        let mut read = 0;
        for t in tracks.iter().cycle() {
            gate.publish(policy, start.elapsed().as_millis() as u64);
            let n = t.read_budget(65536, || Ok(())).unwrap().0;
            read += n;
            if read >= 4_000_000 {
                break;
            }
        }
        assert!(start.elapsed() >= Duration::from_millis(480));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn pacing_urgent_token_is_not_a_global_bypass() {
        let gate = Arc::new(Gate::default());
        let b = gate.track(21);
        let c = gate.track(22);
        let policy = Policy::default().step(Input {
            stream: Some((1, 2)),
            next: Some(Next {
                playback: 1,
                token: 21,
                remaining_ms: 30_000,
            }),
            ..Default::default()
        });
        gate.authorize(21);
        gate.publish(policy, 0);
        let lane = |t: &Track| {
            let (n, grant) = t.read_budget(65536, || Ok(())).unwrap();
            assert!(n <= 16384);
            grant.unwrap().lane
        };
        assert_eq!(lane(&b), 1);
        assert_eq!(lane(&c), 0);
        gate.authorize(0);
        assert_eq!(lane(&b), 0);
    }
}
