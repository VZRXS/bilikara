// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The directory reader owns the pending list. Only one file is dispatched
//! at a time. A late result has no path to the queue or to the Host.
use super::{Batch, Change, Checked, Probe, ProbeResult, Reason, Task, Work, inspect_once};
use crate::native_host::local_video::{
    desktop::{self, Kind},
    probe::Activity,
    readers::{Budget, Reader},
};
use std::{
    sync::{
        Arc,
        atomic::Ordering,
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(in crate::native_host::local_video) struct Limits {
    pub idle: Duration,
    pub total: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(30),
            total: Duration::from_secs(180),
        }
    }
}

pub(super) enum Failure {
    File(Reason),
    Interrupted,
    Stalled,
    Stop(Reason),
}

type Reply = Result<Checked, Reason>;

struct Request {
    task: Task,
    known: Option<ProbeResult>,
    reply: SyncSender<Reply>,
}

struct Pipe {
    requests: SyncSender<Request>,
    activity: Activity,
    reader: Reader,
}

type Factory = Arc<dyn Fn(Activity) -> Box<dyn Probe> + Send + Sync>;

// Observe the real permits, including those held by detached readers.
#[cfg(test)]
static FILE_BUDGET: std::sync::OnceLock<&Budget> = std::sync::OnceLock::new();

impl Pipe {
    fn open(mut work: Work, factory: Factory) -> Result<Self, Failure> {
        static FILES: Budget = Budget::new();
        #[cfg(test)]
        FILE_BUDGET.get_or_init(|| &FILES);
        let (requests, pending) = mpsc::sync_channel::<Request>(1);
        let activity = Activity::default();
        let monitor = activity.clone();
        let reader = FILES
            .spawn("local-video-file", move |cancel| {
                desktop::lower_priority();
                // A stalled file must not retain other grants or indexes.
                work.others.clear();
                work.resume = None;
                work.interrupt = cancel;
                let adapter = factory(monitor);
                while let Ok(request) = pending.recv() {
                    let result = inspect_once(&work, &request.task, request.known, &*adapter);
                    if request.reply.send(result).is_err() {
                        break;
                    }
                }
            })
            .map_err(|reason| {
                // Budget exhaustion cannot establish that a grant is offline.
                Failure::Stop(if reason == Reason::BackendFailure {
                    reason
                } else {
                    Reason::ReadFailed
                })
            })?;
        Ok(Self {
            requests,
            activity,
            reader,
        })
    }
}

pub(in crate::native_host::local_video) struct FileReads {
    factory: Option<Factory>,
    pulse: Box<dyn Fn()>,
    limits: Limits,
    pipe: Option<Pipe>,
    consecutive: usize,
    // Stall fixtures advance the clock only after the probe has started.
    #[cfg(test)]
    pub(in crate::native_host::local_video) test_elapsed: Option<Box<dyn Fn(bool) -> Duration>>,
}

impl FileReads {
    pub(in crate::native_host::local_video) fn new(
        factory: impl Fn(Activity) -> Box<dyn Probe> + Send + Sync + 'static,
        pulse: impl Fn() + 'static,
        limits: Limits,
    ) -> Self {
        Self {
            factory: Some(Arc::new(factory)),
            pulse: Box::new(pulse),
            limits,
            pipe: None,
            consecutive: 0,
            #[cfg(test)]
            test_elapsed: None,
        }
    }

    #[cfg(test)]
    pub(in crate::native_host::local_video) fn active_readers() -> usize {
        FILE_BUDGET.get().map_or(0, |budget| budget.active())
    }

    #[cfg(test)]
    pub(in crate::native_host::local_video) fn inline() -> Self {
        Self {
            factory: None,
            pulse: Box::new(|| {}),
            limits: Limits::default(),
            pipe: None,
            consecutive: 0,
            test_elapsed: None,
        }
    }

    pub(super) fn inspect(
        &mut self,
        work: &Work,
        task: &Task,
        known: Option<ProbeResult>,
        adapter: &dyn Probe,
        checkpoint: &mut impl FnMut() -> Result<(), Reason>,
    ) -> Result<Checked, Failure> {
        checkpoint().map_err(Failure::Stop)?;
        let outcome = if let Some(factory) = &self.factory {
            if self.pipe.is_none() {
                self.pipe = Some(Pipe::open(work.clone(), factory.clone())?);
            }
            match self.attempt(work, task, known, checkpoint) {
                Err(Failure::Stalled) => {
                    self.pipe.take();
                    self.consecutive += 1;
                    return Err(Failure::Stalled);
                }
                Ok(None) => return Err(Failure::Interrupted),
                Ok(Some(result)) => result,
                Err(error) => return Err(error),
            }
        } else {
            inspect_once(work, task, known, adapter)
        };
        if work.cancel.load(Ordering::Acquire) {
            return Err(Failure::Stop(Reason::SourceChanged));
        }
        if work.interrupt.load(Ordering::Acquire) {
            checkpoint().map_err(Failure::Stop)?;
            return Err(Failure::Interrupted);
        }
        self.consecutive = 0;
        outcome.map_err(Failure::File)
    }

    // Interrupted probes restart from byte zero. Give the new read a fresh
    // limit only after the previous reader replied. A wedged reader never
    // gets extra time just because foreground work repeatedly interrupts it.
    fn attempt(
        &self,
        work: &Work,
        task: &Task,
        known: Option<ProbeResult>,
        checkpoint: &mut impl FnMut() -> Result<(), Reason>,
    ) -> Result<Option<Reply>, Failure> {
        let pipe = self.pipe.as_ref().expect("one file reader");
        let (reply, response) = mpsc::sync_channel(1);
        let mut operation = pipe.activity.current();
        let mut previous = operation.snapshot();
        let cancel = pipe.reader.interrupt();
        cancel.store(false, Ordering::Release);
        pipe.requests
            .send(Request {
                task: task.clone(),
                known,
                reply,
            })
            .map_err(|_| Failure::Stop(Reason::BackendFailure))?;
        let mut idle = Duration::ZERO;
        let mut remaining = self.limits.total;
        let interval = Duration::from_millis(40);
        loop {
            let start = Instant::now();
            let wait = interval.min(remaining).min(self.limits.idle - idle);
            let result = response.recv_timeout(wait);
            let end = Instant::now();
            if work.cancel.load(Ordering::Acquire) {
                return Err(Failure::Stop(Reason::SourceChanged));
            }
            // A pause can begin *inside* recv_timeout. Repeatedly charging
            // the tail of that poll can exhaust the file budget while a
            // cooperative reader is waiting for permission to resume.
            let interrupted = work.interrupt.load(Ordering::Acquire);
            let active_until = if interrupted {
                cancel.store(true, Ordering::Release);
                let paused = *work
                    .pause_started
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                checkpoint().map_err(Failure::Stop)?;
                paused.unwrap_or(end).min(end)
            } else {
                end
            };
            let elapsed = active_until.saturating_duration_since(start);
            #[cfg(test)]
            let elapsed = self
                .test_elapsed
                .as_ref()
                .map_or(elapsed, |tick| tick(interrupted));
            remaining = remaining.saturating_sub(elapsed);
            idle += elapsed;
            if remaining.is_zero() {
                return Err(Failure::Stalled);
            }
            match result {
                Ok(result) => return Ok((!cancel.load(Ordering::Acquire)).then_some(result)),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Failure::Stop(Reason::BackendFailure));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            // Wake the outer (directory) watchdog, independently of the
            // file watchdog. Only actual I/O or a new decoder operation
            // resets its idle clock.
            (self.pulse)();
            let current = pipe.activity.current();
            let snapshot = current.snapshot();
            if !Arc::ptr_eq(&operation, &current) || previous != snapshot {
                idle = Duration::ZERO;
                operation = current;
                previous = snapshot;
            }
            if idle >= self.limits.idle {
                return Err(Failure::Stalled);
            }
        }
    }

    pub(super) fn record(
        &self,
        work: &Work,
        task: &Task,
        batch: &mut Batch,
        publish: &mut impl FnMut(Batch) -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        // A replacement held back at the capacity boundary has not yet
        // earned a slot. In particular, never evict its predecessor here.
        if !task.held && !task.inputs.side_only {
            let failed = Checked::failed(&task.entry, Reason::ReadFailed);
            batch.changes.push(Change::Put(failed.entry));
        }
        if !task.inputs.side_only {
            batch.changes.push(Change::RetryRead);
        }
        if !batch.changes.is_empty() {
            publish(std::mem::take(batch))?;
        }
        if self.consecutive >= 3 {
            return Err(Reason::Offline);
        }
        if work.grant.kind == Kind::Tree {
            work.grant.check()?;
        }
        Ok(())
    }
}
