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
    fn unlimited(&self, token: u64, now: Instant) -> bool {
        self.policy.kbps == 0
            || (self.policy.urgent.is_some_and(|n| n.token == token)
                && self
                    .updated
                    .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1)))
    }
}

pub(crate) struct Track {
    gate: Arc<Gate>,
    token: u64,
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
        let result = loop {
            if let Err(e) = stop() {
                break Err(e);
            }
            let now = Instant::now();
            let unlimited = s.policy.kbps == 0
                || (gate.authorized() == self.token && s.unlimited(self.token, now));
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
                            break Ok(size);
                        }
                        let ns = (desired - s.credit).div_ceil(s.policy.kbps as u128) as u64;
                        wait = wait.min(Duration::from_nanos(ns.max(100_000)));
                    }
                    _ => {}
                }
            }
            s = gate
                .wake
                .wait_timeout(s, wait)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        s.pending[index].retain(|k| *k != id);
        s.waited_ms = s
            .waited_ms
            .saturating_add(start.elapsed().as_millis() as u64);
        let revision = (!s.unlimited(self.token, Instant::now())).then_some(s.revision);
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
        self.acquire(Permit::Read, limit, stop)
    }
    pub fn charged(&self, bytes: usize, arrived: usize, unused: usize, revision: Option<u64>) {
        let mut state = self.gate.lock();
        if revision == Some(state.revision) {
            state.credit += unused as u128 * BYTE;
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
