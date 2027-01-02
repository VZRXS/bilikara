// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::local_video::pace::{Pace, Step};
use bilikara_rust::local_cache::{Admission, Prefetch};

/// One snapshot from the same AppState read as the Host window. In particular
/// the true waiting head is not the first eligible item of an expanded plan.
#[derive(Default, PartialEq, Eq)]
pub(crate) struct Window {
    pub(crate) current: Option<String>,
    pub(crate) waiting: Option<String>,
    pub(crate) blocked_current: bool,
    pub(crate) items: Vec<(String, String)>,
    pub(crate) output_busy: bool,
    /// The output struggles: it waits for its buffer or for a command.
    pub(crate) unstable: bool,
    /// Nobody knows what the output does.
    pub(crate) unsettled: bool,
    /// A phone in the background. Nothing is read there: a running split
    /// waits, and nothing begins.
    pub(crate) away: bool,
    /// The output goes to a receiver, also between two songs, while it stands
    /// aside for one and while a lost receiver is tried again. Then the
    /// current song and the waiting head are prepared in the background too.
    pub(crate) casting: bool,
    /// Goes on while the device sleeps.
    pub(crate) uptime_ms: u64,
}

struct Refresh {
    spec: CacheJobSpec,
    cache_attempt_token: Option<u64>,
}

impl Refresh {
    fn of(job: &QueuedJob) -> Self {
        Self {
            spec: job.spec.clone(),
            cache_attempt_token: Some(job.cache_attempt_token),
        }
    }
}

#[derive(Default)]
pub(in crate::cache_runtime) struct Queue {
    pub(in crate::cache_runtime) pending: VecDeque<String>,
    // Ready songs keep their playable group until the worker can actually
    // start. Waiting requests have no reservation, event or checkpoint write.
    deferred: HashMap<String, Refresh>,
    waiting_for_terminal: bool,
    window: Window,
    prefetch: Prefetch,
    admission: Admission,
    since: Option<Instant>,
    #[cfg(all(test, target_os = "linux"))]
    pub(super) test_promote_at_head: bool,
    /// Since when nothing is read because the App is away.
    left_ms: Option<u64>,
}

/// After this a split that waits for the return gives up its files.
const AWAY_LIMIT_MS: u64 = 30 * 60_000;

impl Window {
    fn paused(&self) -> bool {
        self.away && !self.casting
    }

    /// Of a cast in the background: what must be ready for the next change.
    fn needed(&self, id: &str) -> bool {
        self.current.as_deref() == Some(id) || self.waiting.as_deref() == Some(id)
    }
}

impl Queue {
    pub(in crate::cache_runtime) fn clear(&mut self) {
        self.pending.clear();
        self.deferred.clear();
        self.waiting_for_terminal = false;
    }

    pub(in crate::cache_runtime) fn forget(&mut self, id: &str) -> bool {
        self.deferred.remove(id).is_some()
    }

    pub(super) fn current(&self, id: &str) -> bool {
        self.window.current.as_deref() == Some(id)
    }

    pub(super) fn normal_priority(&self, id: &str) -> bool {
        #[cfg(all(test, target_os = "linux"))]
        if self.test_promote_at_head && self.window.waiting.as_deref() == Some(id) {
            return true;
        }
        // Use the committed waiting head, including when a network song
        // precedes the first local request. Linux keeps best-effort I/O
        // for every prefetch until it becomes current.
        self.current(id)
            || (cfg!(any(windows, target_os = "macos"))
                && self.window.waiting.as_deref() == Some(id))
    }

    pub(in crate::cache_runtime) fn includes(&self, job: &QueuedJob) -> bool {
        self.window.items.iter().any(|(id, incarnation)| {
            id == &job.spec.item_id && incarnation == &job.reservation.item_incarnation_id
        })
    }

    fn permits(&self, id: &str, network: bool, urgent: bool) -> bool {
        let window = &self.window;
        if window.paused() || window.away && !window.needed(id) {
            return false;
        }
        if self.current(id) {
            return true;
        }
        !urgent
            && self.admission.start
            && !window.blocked_current
            && (!window.output_busy && !network || window.waiting.as_deref() == Some(id))
    }

    pub(super) fn pace(&self, id: &str, pace: &Pace) {
        pace.set(self.step(id), self.window.needed(id));
    }

    /// For the reader of a running split.
    pub(super) fn step(&self, id: &str) -> Step {
        if self.window.paused() {
            Step::Leave
        } else if !self.current(id) && !self.admission.start {
            Step::Hold
        } else if self.window.casting && self.window.needed(id) {
            Step::Always
        } else {
            Step::Visible
        }
    }

    /// The system ended a read when the App left. Nobody takes this for a
    /// failure of the video: the Host asks for the song again.
    pub(super) fn again(state: &mut RuntimeState, job: &QueuedJob) {
        let id = &job.spec.item_id;
        if state
            .jobs
            .get(id)
            .is_none_or(|now| now.generation != job.generation)
        {
            return;
        }
        CacheRuntime::cancel_item_locked(state, id, "read ended with the app");
        if job.reservation.refresh {
            state.local.deferred.insert(id.clone(), Refresh::of(job));
        }
    }

    pub(in crate::cache_runtime) fn next(state: &mut RuntimeState) -> Option<String> {
        state.local.waiting_for_terminal = false;
        if state.local.pending.is_empty() && state.local.deferred.is_empty() {
            return None;
        }
        let network = state.jobs.values().any(|j| !j.spec.executor.local());
        let urgent = current_has_its_own_lane(state);
        // The window is in playlist order, including both ordinary attempts
        // and unreserved refreshes. A stalled input must not block neighbours.
        for index in 0..state.local.window.items.len() {
            let queue = &state.local;
            let (id, incarnation) = &queue.window.items[index];
            if !queue.permits(id, network, urgent) || state.active.contains_key(id) {
                continue;
            }
            if let Some(job) = state.jobs.get(id) {
                if job.reservation.item_incarnation_id == *incarnation
                    && (queue.current(id) || !read::stalled(&job.spec))
                    && let Some(i) = queue.pending.iter().position(|key| key == id)
                {
                    return state.local.pending.remove(i);
                }
            } else if let Some(refresh) = queue.deferred.get(id)
                && refresh.spec.item_incarnation_id == *incarnation
                && (queue.current(id) || !read::stalled(&refresh.spec))
            {
                let id = id.clone();
                if Self::start_refresh(state, &id) {
                    // submit_locked appended exactly this id. The worker
                    // marks it active before dropping the runtime lock.
                    return state.local.pending.pop_back();
                }
            }
        }
        None
    }

    pub(in crate::cache_runtime) fn order(&mut self, ids: &[String]) {
        self.pending.make_contiguous().sort_by_key(|id| {
            if self.window.current.as_ref() == Some(id) {
                return 0;
            }
            if self.window.waiting.as_ref() == Some(id) {
                return 1;
            }
            ids.iter()
                .position(|x| x == id)
                .map_or(usize::MAX, |i| i + 2)
        });
    }

    pub(in crate::cache_runtime) fn refresh(
        state: &mut RuntimeState,
        window: Window,
        now: Instant,
    ) {
        let urgent = current_has_its_own_lane(state);
        let queue = &mut state.local;
        let start = *queue.since.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start).as_millis() as u64;
        // A departure disturbs the output. That says nothing about the return.
        let paused = window.paused();
        let unstable = !paused && (window.unstable || urgent);
        // The system may have stopped the whole App in between. The first look
        // after the return still belongs to the absence.
        if paused || queue.left_ms.is_some() {
            queue.prefetch.absent(elapsed);
        }
        queue.admission = queue
            .prefetch
            .observe(elapsed, unstable, !paused && window.unsettled);
        // The limit frees the files of somebody who does not come back. An App
        // that was stopped for longer and is here again goes on with them: the
        // original is opened anew and must be the same, unchanged file.
        let since = paused.then(|| queue.left_ms.unwrap_or(window.uptime_ms));
        queue.left_ms = since;
        let expired =
            since.is_some_and(|since| window.uptime_ms.saturating_sub(since) >= AWAY_LIMIT_MS);
        queue.window = window;
        let order: Vec<_> = queue
            .window
            .items
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        queue.order(&order);
        queue.deferred.retain(|id, old| {
            !state.jobs.contains_key(id)
                && queue.window.items.iter().any(|(key, incarnation)| {
                    key == id && incarnation == &old.spec.item_incarnation_id
                })
        });
        let cancel: Vec<_> = state
            .jobs
            .values()
            .filter(|job| job.spec.executor.local())
            .filter_map(|job| {
                let id = &job.spec.item_id;
                if !queue.includes(job) {
                    return Some((id.clone(), None));
                }
                let running = state
                    .active
                    .get(id)
                    .is_some_and(|active| active.generation == job.generation);
                let withdraw = running
                    && (expired
                        || !paused && queue.window.away && !queue.window.needed(id)
                        || !queue.current(id)
                            && (queue.window.blocked_current || queue.admission.withdraw));
                withdraw.then(|| {
                    let refresh = job.reservation.refresh.then(|| Refresh::of(job));
                    (id.clone(), refresh)
                })
            })
            .collect();
        for (id, deferred) in cancel {
            CacheRuntime::cancel_item_locked(state, &id, "outside cache window");
            if let Some(old) = deferred {
                state.local.deferred.insert(id, old);
            }
        }
    }

    pub(in crate::cache_runtime) fn request_refresh(
        state: &mut RuntimeState,
        spec: CacheJobSpec,
        cache_attempt_token: Option<u64>,
    ) -> Result<(), CacheRuntimeError> {
        if state.stopping {
            return Err(error(Reason::BackendFailure));
        }
        if state.jobs.contains_key(&spec.item_id) {
            CacheRuntime::cancel_item_locked(state, &spec.item_id, "retry requested");
        }
        state.local.deferred.insert(
            spec.item_id.clone(),
            Refresh {
                spec,
                cache_attempt_token,
            },
        );
        Ok(())
    }

    fn start_refresh(state: &mut RuntimeState, id: &str) -> bool {
        // Same lock order as a manual retry. Reject stale requests even if
        // the window snapshot predates a clear, removal or newer attempt.
        crate::app_state::with_cache_application(|app| {
            let old = &state.local.deferred[id];
            if !app.local_refresh_matches(
                id,
                &old.spec.item_incarnation_id,
                &old.spec.media_source,
                old.cache_attempt_token,
            ) {
                state.local.forget(id);
                return false;
            }
            if app.local_attempt_pending(id, &old.spec.item_incarnation_id) {
                state.local.waiting_for_terminal = true;
                return false;
            }
            let spec = old.spec.clone();
            CacheRuntime::submit_locked(state, spec, CacheJobPriority::Normal, true, |id, inc| {
                app.reserve_runtime_attempt(id, inc)
                    .map_err(|err| CacheRuntimeError::new(&err.kind, err.message))
            })
            .is_ok()
        })
        .unwrap_or(false)
    }
}

pub(crate) fn update(window: Window) -> Result<(), CacheRuntimeError> {
    let runtime = active_runtime()?;
    let mut state = lock_state(&runtime.shared);
    if window.items.is_empty() && state.local.window.items.is_empty() {
        return Ok(());
    }
    // The clock alone wakes nobody.
    state.local.window.uptime_ms = window.uptime_ms;
    let changed = state.local.window != window;
    let previous = state.local.admission;
    Queue::refresh(&mut state, window, Instant::now());
    if changed || state.local.admission != previous || state.local.waiting_for_terminal {
        runtime.shared.wake.notify_all();
    }
    Ok(())
}

/// A clear can leave the old directory alive under an HTTP lease. Do not
/// reuse that completed attempt, or cancel a newer admission racing clear.
pub(crate) fn clear_before(ids: Vec<(String, u64)>) -> Result<(), CacheRuntimeError> {
    if ids.is_empty() {
        return Ok(());
    }
    let runtime = active_runtime()?;
    let mut state = lock_state(&runtime.shared);
    for (id, token) in ids {
        if state
            .local
            .deferred
            .get(&id)
            .is_some_and(|old| old.cache_attempt_token.is_none_or(|t| t < token))
        {
            state.local.forget(&id);
        }
        if state
            .jobs
            .get(&id)
            .is_some_and(|j| j.cache_attempt_token < token)
        {
            CacheRuntime::cancel_item_locked(&mut state, &id, "cache cleared");
        }
        if state
            .completed
            .get(&id)
            .is_some_and(|done| done.cache_attempt_token < token)
        {
            state.completed.remove(&id);
        }
    }
    runtime.shared.wake.notify_all();
    Ok(())
}
