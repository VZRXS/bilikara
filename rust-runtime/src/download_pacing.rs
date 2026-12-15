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
    credit: u128,
    revision: u64,
    slots: usize,
    external: usize,
    tracks: HashMap<u64, usize>,
    sequence: u64,
    pending: [VecDeque<u64>; 3],
    granted: u64,
    arrived: u64,
    waited_ms: u64,
    last_progress: Option<Instant>,
}

const BYTE: u128 = 8_000_000;

impl Bucket {
    fn replenish(&mut self, now: Instant) {
        let ns = now
            .saturating_duration_since(self.last.replace(now).unwrap_or(now))
            .as_nanos();
        let rate = self.policy.kbps as u128;
        let max = (rate * 50 / 8).clamp(16384, 131072) * BYTE;
        self.credit = if rate == 0 {
            0
        } else {
            (self.credit + ns * rate).min(max)
        };
    }
    fn unlimited(&self, authorized_token: Option<u64>, now: Instant) -> bool {
        // A wedged sampler cannot revoke a budget. Expire it locally on
        // every admission, including waiters already asleep on a full slot.
        let age = self
            .updated
            .map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        self.policy.kbps == 0
            || age >= Duration::from_secs(2)
            || (age < Duration::from_secs(1)
                && self
                    .policy
                    .urgent
                    .is_some_and(|n| Some(n.token) == authorized_token))
    }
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
            *n -= 1;
            if *n == 0 {
                state.tracks.remove(&self.token);
            }
        }
    }
}

#[cfg(feature = "native-host")]
#[derive(Default, Clone, Copy)]
pub(crate) struct Stats {
    pub downloading: bool,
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
        *self.lock().tracks.entry(token).or_default() += 1;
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
    #[cfg(feature = "native-host")]
    pub fn stats(&self, token: Option<u64>) -> (Stats, bool) {
        let s = self.lock();
        (
            Stats {
                downloading: !s.tracks.is_empty(),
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
        if policy.kbps != state.policy.kbps
            || policy.urgent.map(|n| n.token) != state.policy.urgent.map(|n| n.token)
        {
            state.revision = state.revision.wrapping_add(1);
        }
        if policy.kbps < state.policy.kbps {
            state.credit = 0;
        }
        state.policy = policy;
        self.enabled
            .store(policy.kbps != 0, std::sync::atomic::Ordering::Release);
        state.updated = Some(now);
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
            state.external -= 1
        } else {
            state.slots -= 1
        }
        drop(state);
        self.track.gate.wake.notify_all();
    }
}

impl Track {
    fn waits(&self) -> std::sync::MutexGuard<'_, WaitClock> {
        self.waits.lock().unwrap_or_else(|e| e.into_inner())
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
    ) -> io::Result<(usize, Option<u64>)> {
        let gate = &self.gate;
        let mut s = gate.lock();
        let index = kind as usize;
        let start = Instant::now();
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
            let unlimited =
                s.unlimited((gate.authorized() == self.token).then_some(self.token), now);
            let mut wait = Duration::from_millis(50);
            if unlimited || s.pending[index].front() == Some(&id) {
                match kind {
                    Permit::Request
                        if unlimited
                            || (s.slots < s.policy.slots()
                                && s.block_until.is_none_or(|until| now >= until)) =>
                    {
                        s.slots += 1;
                        break Ok(0);
                    }
                    Permit::External if unlimited || s.external == 0 => {
                        s.external += 1;
                        break Ok(0);
                    }
                    Permit::Read if unlimited => break Ok(requested),
                    Permit::Read => {
                        s.replenish(now);
                        let take = requested.min(16384);
                        let desired = take.min(4096) as u128 * BYTE;
                        if s.credit >= desired {
                            let size = take.min((s.credit / BYTE) as usize);
                            s.credit -= size as u128 * BYTE;
                            revision = Some(s.revision);
                            break Ok(size);
                        }
                        let ns = (desired - s.credit).div_ceil(s.policy.kbps as u128) as u64;
                        wait = wait.min(Duration::from_nanos(ns.max(100_000)));
                    }
                    _ => {}
                }
            }
            if !matches!(kind, Permit::External) {
                // Queued ranges can legitimately wait for a slow transfer
                // to release a slot. Only actual byte progress buys time.
                let progress = match kind {
                    Permit::Request => s.last_progress.unwrap_or(start).max(start),
                    _ => start,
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
    ) -> io::Result<(usize, Option<u64>)> {
        // Outside casting there is no per-chunk lock or token accounting.
        if !self.gate.enabled.load(std::sync::atomic::Ordering::Acquire) {
            return Ok((limit, None));
        }
        self.acquire(Permit::Read, limit, stop)
    }
    pub fn charged(&self, bytes: usize, arrived: usize, unused: usize, revision: Option<u64>) {
        if !self.gate.enabled.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let mut state = self.gate.lock();
        if revision == Some(state.revision) {
            state.credit += unused as u128 * BYTE;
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
        assert_eq!(b.read_budget(65536, || Ok(())).unwrap().0, 65536);
        assert!(c.read_budget(65536, || Ok(())).unwrap().0 <= 16384);
        gate.authorize(0);
        assert!(b.read_budget(65536, || Ok(())).unwrap().0 <= 16384);
    }
}
