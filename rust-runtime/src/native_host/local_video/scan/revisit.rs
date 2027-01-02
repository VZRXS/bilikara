// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Interrupted attempts are neither negative results nor disk stalls.
//! Queue only the affected bindings, with no open file or reader lease.
use super::{Change, Task};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const BACKOFF: [u64; 3] = [10, 30, 90];
const QUIET: Duration = Duration::from_secs(10);
const SIDECAR: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub(in crate::native_host::local_video) struct Retry {
    pub(super) task: Task,
    interruptions: u8,
    failures: usize,
}

impl Retry {
    pub(super) fn new(task: Task) -> Self {
        Self {
            task,
            interruptions: 0,
            failures: 0,
        }
    }

    // Keep the bound task and its version. A thumbnail failure alone must
    // neither re-enumerate a tree nor reprobe a known video.
    pub(super) fn failed(mut self, probe: bool) -> Option<Change> {
        if self.failures == BACKOFF.len() {
            return None;
        }
        self.failures += 1;
        self.interruptions = 0;
        self.task.probe = probe;
        Some(Change::Later(Box::new(self)))
    }

    pub(super) fn interrupted(mut self) -> Change {
        self.interruptions = self.interruptions.saturating_add(1);
        Change::Later(Box::new(self))
    }

    /// Only a long quiet time is enough for this file.
    pub fn slow(&self) -> bool {
        self.interruptions >= 3
    }

    pub(super) fn sidecar(mut self) -> Change {
        self.failures = 0;
        self.task.inputs.side_only = true;
        self.task.probe = false;
        self.interruptions = 0;
        Change::Later(Box::new(self))
    }
}

pub(in crate::native_host::local_video) type Resume = Arc<Vec<Retry>>;

#[derive(Default)]
pub(in crate::native_host::local_video) struct Later {
    pub id: String,
    interrupted: Vec<Retry>,
    pictures: Vec<Retry>,
    failed: [Option<(Instant, Vec<Retry>)>; BACKOFF.len()],
    slow: Vec<Retry>,
    walk: bool,
    pictures_at: Option<Instant>,
    quiet_at: Option<Instant>,
}

impl Later {
    pub fn new(id: String) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    pub fn push(&mut self, retry: Retry, now: Instant) {
        if retry.task.held {
            // At capacity a replacement has no slot yet. Never carry
            // provisional removals across a pause. Recheck the directory.
            self.walk = true;
            self.quiet_at = Some(now + QUIET);
        } else if retry.slow() {
            self.slow.push(retry);
            self.quiet_at = Some(now + QUIET);
        } else if retry.interruptions != 0 {
            self.interrupted.push(retry);
        } else if retry.failures != 0 {
            let i = retry.failures - 1;
            let at = now + Duration::from_secs(BACKOFF[i]);
            let group = self.failed[i].get_or_insert_with(|| (at, Vec::new()));
            group.0 = at;
            group.1.push(retry);
        } else {
            self.pictures.push(retry);
            self.pictures_at.get_or_insert(now + SIDECAR);
        }
    }

    pub fn empty(&self) -> bool {
        !self.has_interrupted()
            && self.pictures.is_empty()
            && self.failed.iter().all(Option::is_none)
    }

    pub fn has_interrupted(&self) -> bool {
        !self.interrupted.is_empty() || !self.slow.is_empty() || self.walk
    }

    // Return true for a fresh walk or a batch. The ordinary queue always
    // runs first, even for newly added sources and multi-file selections.
    pub fn take(
        &mut self,
        now: Instant,
        busy: Option<Instant>,
        resume: &mut Option<Resume>,
    ) -> bool {
        let batch = if !self.interrupted.is_empty() {
            &mut self.interrupted
        } else if self.pictures_at.is_some_and(|at| at <= now) {
            self.pictures_at = None;
            &mut self.pictures
        } else if let Some(group) = self
            .failed
            .iter_mut()
            .find(|b| b.as_ref().is_some_and(|(at, _)| *at <= now))
        {
            *resume = Some(Arc::new(group.take().unwrap().1));
            return true;
        } else if self.quiet_at.is_some_and(|at| at <= now)
            && busy.is_none_or(|last| now.saturating_duration_since(last) >= QUIET)
        {
            self.quiet_at = None;
            if self.walk {
                self.walk = false;
                self.slow.clear();
                return true;
            }
            &mut self.slow
        } else {
            return false;
        };
        *resume = Some(Arc::new(std::mem::take(batch)));
        true
    }
}
