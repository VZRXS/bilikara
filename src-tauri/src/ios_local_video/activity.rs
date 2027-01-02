// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The Runtime decides which splits can cross a departure and when to
//! release and reopen them. Switching to the in-app Remote stops all reads.
//! UIKit never waits for a reader or closes a descriptor in use.
use bilikara_runtime::native_host::local_source::{Admission, Cancel, Failure, Purpose, admission};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

const PREFLIGHT_LIMIT: usize = 2;
pub(super) const PREFLIGHT_TIME: Duration = Duration::from_secs(12);

pub(super) enum Event {
    Background(bool),
    Remote(bool),
}

#[derive(Default)]
struct State {
    background: bool,
    remote: bool,
    preflights: usize,
    observed_at: Option<Instant>,
    foreground: Duration,
}

impl State {
    fn visible(&self) -> bool {
        !self.background && !self.remote
    }

    // Record both transition edges even if the entire departure took place
    // between polls, or the system suspended the waiting thread.
    fn observe(&mut self) -> Duration {
        self.observe_at(Instant::now())
    }

    fn observe_at(&mut self, now: Instant) -> Duration {
        if let Some(last) = self.observed_at.replace(now)
            && self.visible()
        {
            self.foreground += now.saturating_duration_since(last);
        }
        self.foreground
    }
}

#[derive(Default)]
pub(super) struct Activity {
    state: Mutex<State>,
    epoch: AtomicU64,
    remote_epoch: AtomicU64,
    changed: Condvar,
}

fn across_lock(access: Admission) -> bool {
    access.purpose == Purpose::Split && access.crosses_departure
}

impl Activity {
    /// The Runtime must retire its results before a reader sees cancellation.
    /// Conversely the return check can read as soon as it is dispatched.
    pub fn report(&self, event: Event, foreground: impl FnOnce(bool)) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.observe();
        let before = state.visible();
        let was_remote = state.remote;
        match event {
            Event::Background(b) => state.background = b,
            Event::Remote(b) => state.remote = b,
        }
        // A cast can have opened a source *after* the app went into the
        // background. Report a new departure before interrupting that
        // access too, so the Runtime can distinguish it from a changed file.
        let entering_remote = state.remote && !was_remote;
        if state.visible() == before && !entering_remote {
            return;
        }
        if state.visible() {
            self.epoch.fetch_add(1, Ordering::Release);
            foreground(true);
        } else {
            foreground(false);
            self.epoch.fetch_add(1, Ordering::Release);
            if entering_remote {
                self.remote_epoch.fetch_add(1, Ordering::Release);
            }
        }
        self.changed.notify_all();
    }

    pub fn full(&self) -> bool {
        self.preflight_count() >= PREFLIGHT_LIMIT
    }

    pub fn preflight_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .preflights
    }

    /// Called when the system returns the URLs, never on presentation.
    pub fn preflight(self: &Arc<Self>) -> Result<Preflight, &'static str> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.preflights >= PREFLIGHT_LIMIT {
            return Err("read_timeout");
        }
        state.preflights += 1;
        Ok(Preflight {
            activity: self.clone(),
            until: state.observe() + PREFLIGHT_TIME,
        })
    }

    #[cfg(test)]
    pub fn elapse(&self, by: Duration) {
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        state.observed_at = Some(now);
        state.observe_at(now + by);
        state.observed_at = Some(now);
    }

    fn read_epoch(&self, access: Admission) -> u64 {
        if across_lock(access) {
            self.remote_epoch.load(Ordering::Acquire)
        } else {
            self.epoch.load(Ordering::Acquire)
        }
    }

    /// Use the terms of this call, never the next call's foreground state.
    /// Each reader can proceed independently within the Runtime's budget.
    pub fn begin(self: &Arc<Self>, cancel: &Cancel) -> Result<Read, Failure> {
        self.begin_with(cancel, admission())
    }

    pub(super) fn begin_with(
        self: &Arc<Self>,
        cancel: &Cancel,
        access: Admission,
    ) -> Result<Read, Failure> {
        let epoch = self.read_epoch(access);
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.remote || (state.background && !across_lock(access)) {
            return Err(Failure::Cancelled);
        }
        let read = Read {
            activity: self.clone(),
            epoch,
            access,
            cancel: cancel.clone(),
        };
        read.check()?;
        Ok(read)
    }

    /// Only a pending picker batch waits for the Host to come back. Its
    /// next attempt checks every URL again under the new epoch.
    fn begin_selection(self: &Arc<Self>, cancel: &Cancel) -> Result<Read, Failure> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(Failure::Cancelled);
            }
            if state.visible() {
                return Ok(Read {
                    activity: self.clone(),
                    epoch: self.epoch.load(Ordering::Acquire),
                    access: admission(),
                    cancel: cancel.clone(),
                });
            }
            (state, _) = self
                .changed
                .wait_timeout(state, Duration::from_millis(200))
                .unwrap_or_else(|p| p.into_inner());
        }
    }
}

/// One slot per batch, held by the provider thread through its last release.
/// Only the receiver can hand a batch to the Runtime. A late sender owns no
/// callback into the page, a newer request, or the registration code.
pub(super) struct Preflight {
    activity: Arc<Activity>,
    until: Duration,
}

impl Drop for Preflight {
    fn drop(&mut self) {
        self.activity
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .preflights -= 1;
    }
}

impl Preflight {
    pub fn query<T: Send + 'static>(
        self,
        retired: &Cancel,
        prepare: impl Fn(&Read) -> Result<T, &'static str> + Send + 'static,
    ) -> Result<T, &'static str> {
        let activity = self.activity.clone();
        let until = self.until;
        let remaining = || {
            if retired.load(Ordering::Acquire) {
                return Err("busy");
            }
            let now = activity
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .observe();
            if now >= until {
                retired.store(true, Ordering::Release);
                return Err("read_timeout");
            }
            Ok(until - now)
        };
        remaining()?;
        let (send, receive) = mpsc::channel();
        let cancel = retired.clone();
        thread::Builder::new()
            .name("ios-files-preflight".into())
            .spawn(move || {
                let result = loop {
                    let Ok(read) = self.activity.begin_selection(&cancel) else {
                        break Err("busy");
                    };
                    let attempt = prepare(&read);
                    // Departures invalidate the whole batch. Retry it with the
                    // remaining foreground time only while the page is live.
                    if read.check().is_ok() {
                        break attempt;
                    }
                };
                drop(prepare);
                drop(self);
                let _ = send.send(result);
            })
            .map_err(|_| "backend_failure")?;
        loop {
            match receive.recv_timeout(remaining()?.min(Duration::from_millis(50))) {
                Ok(answer) => {
                    remaining()?;
                    return answer;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err("backend_failure"),
            }
        }
    }
}

pub(super) struct Read {
    activity: Arc<Activity>,
    epoch: u64,
    access: Admission,
    cancel: Cancel,
}

impl Read {
    pub fn same_request(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.activity, &other.activity) && Arc::ptr_eq(&self.cancel, &other.cancel)
    }

    pub fn check(&self) -> Result<(), Failure> {
        if self.cancel.load(Ordering::Acquire)
            || self.epoch != self.activity.read_epoch(self.access)
            || !self.access.stands()
        {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        }
    }
}
