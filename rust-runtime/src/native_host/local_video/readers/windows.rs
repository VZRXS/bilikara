// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! CancelSynchronousIo targets a thread, not a particular file. Only an
//! original may be read between entering and dropping a source guard. Never
//! extend a guard over a visitor, decoder, cache operation or cleanup.
use super::*;
use std::{
    cell::OnceCell,
    os::windows::io::AsRawHandle,
    sync::{Mutex, atomic::AtomicU8},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    System::IO::CancelSynchronousIo,
};

// The cancellation call itself can hang. Bound it across reader classes and
// in-process restarts, with no queue behind a wedged helper.
const LIMIT: usize = 2;
const ATTEMPTS: usize = 4;
const RETRY: Duration = Duration::from_millis(10);
static HELPERS: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicUsize = AtomicUsize::new(0);
static FULL: AtomicUsize = AtomicUsize::new(0);
static CLEANUP_FAILED: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn cleanup_failed() {
    CLEANUP_FAILED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn diagnostics() -> Option<serde_json::Value> {
    let mut fields = serde_json::Map::new();
    for (name, value) in [
        ("pending", &PENDING),
        ("saturated", &FULL),
        ("staging_cleanup_failed", &CLEANUP_FAILED),
    ] {
        let count = value.load(Ordering::Relaxed);
        if count != 0 {
            fields.insert(name.into(), count.into());
        }
    }
    (!fields.is_empty()).then_some(serde_json::Value::Object(fields))
}

struct Slot(&'static AtomicUsize);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

const READING: u8 = 1;
const RETIRED: u8 = 2;

#[derive(Default)]
pub(super) struct Window {
    state: AtomicU8,
    dispatch: Mutex<()>,
    #[cfg(test)]
    submitted: AtomicBool,
    #[cfg(test)]
    pub(super) returned: AtomicBool,
}

std::thread_local! {
    static CURRENT_WINDOW: OnceCell<Arc<Window>> = const { OnceCell::new() };
}

pub(super) fn install(window: Arc<Window>) {
    CURRENT_WINDOW.with(|slot| assert!(slot.set(window).is_ok()));
}

/// A per-reader witness. The observer sees None until its own cancellation
/// has returned, even if another Host has already restarted.
#[cfg(test)]
pub(crate) fn observe() -> impl Fn() -> Option<bool> + Send + 'static {
    let io = CURRENT_WINDOW.with(|slot| slot.get().unwrap().clone());
    move || {
        io.returned
            .load(Ordering::Acquire)
            .then(|| io.submitted.load(Ordering::Acquire))
    }
}

#[cfg(test)]
pub(super) fn helpers() -> usize {
    HELPERS.load(Ordering::Acquire)
}

/// Only a dedicated Budget reader has a window. Outside one, including the
/// Host's own metadata checks, this is a no-op. Retirement is permanent, so
/// neither a late first attempt nor a retry can hit a subsequent operation.
pub(crate) fn source_io() -> Result<impl Drop, Reason> {
    struct Read(Option<Arc<Window>>);
    impl Drop for Read {
        fn drop(&mut self) {
            if let Some(window) = &self.0 {
                // Drain any in-flight call before leaving the source. Only
                // the abandoned reader can wait here, still holding its
                // permit, file and staging lease. The owner never takes it.
                let _exit = window.dispatch.lock().unwrap_or_else(|p| p.into_inner());
                window.state.fetch_and(!READING, Ordering::Release);
            }
        }
    }
    let window = CURRENT_WINDOW.with(|slot| slot.get().cloned());
    if let Some(window) = &window {
        window
            .state
            .compare_exchange(0, READING, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Reason::SourceChanged)?;
    }
    #[cfg(test)]
    if window.is_some() {
        super::windows_tests::in_source();
    }
    Ok(Read(window))
}

impl Window {
    pub(super) fn request(self: &Arc<Self>, handle: &Arc<thread::JoinHandle<()>>) {
        // Exactly one request, only if the reader is inside source I/O.
        if self.state.fetch_or(RETIRED, Ordering::AcqRel) != READING || handle.is_finished() {
            return;
        }
        #[cfg(test)]
        self.submitted.store(true, Ordering::Release);
        if HELPERS
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < LIMIT).then_some(n + 1)
            })
            .is_err()
        {
            FULL.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let slot = Slot(&HELPERS);
        let window = self.clone();
        let target = handle.clone();
        // On spawn failure the closure returns the slot. As on saturation,
        // keep the flag set, without blocking the cancelling thread.
        let _ = thread::Builder::new()
            .name("local-video-cancel".into())
            .spawn(move || {
                let _slot = slot;
                window.cancel_while_reading(&target, cancel_once);
            });
    }

    // A source read can be just about to enter the OS. Retry only a missed
    // request, never a success or another error. Never sleep under the lock.
    fn cancel_while_reading(
        &self,
        target: &thread::JoinHandle<()>,
        mut attempt: impl FnMut(&thread::JoinHandle<()>) -> bool,
    ) {
        for i in 0..ATTEMPTS {
            if i != 0 {
                thread::sleep(RETRY);
            }
            let _dispatch = self.dispatch.lock().unwrap_or_else(|p| p.into_inner());
            if self.state.load(Ordering::Acquire) != (READING | RETIRED)
                || target.is_finished()
                || attempt(target)
            {
                break;
            }
        }
    }
}

fn cancel_once(target: &thread::JoinHandle<()>) -> bool {
    PENDING.fetch_add(1, Ordering::Relaxed);
    let _pending = Slot(&PENDING);
    #[cfg(test)]
    if super::windows_tests::before_system_call(target) {
        return true;
    }
    // SAFETY: the helper retains this exact thread handle through the call,
    // never a reusable thread ID. The source guard and dispatch lock exclude
    // every other operation, including staging writes and their destructors.
    unsafe { CancelSynchronousIo(target.as_raw_handle()) != 0 || GetLastError() != ERROR_NOT_FOUND }
}

#[test]
fn cancellation_retries_are_finite_and_stop_on_success_retirement_or_exit() {
    use std::sync::mpsc;
    let (release, blocked) = mpsc::channel();
    let target = thread::spawn(move || blocked.recv().unwrap());
    let io = Window::default();
    io.state.store(READING | RETIRED, Ordering::Release);
    let mut calls = 0;
    io.cancel_while_reading(&target, |_| {
        calls += 1;
        false
    });
    assert_eq!(calls, 4);
    calls = 0;
    io.cancel_while_reading(&target, |_| {
        calls += 1;
        calls == 2
    });
    assert_eq!(calls, 2);
    calls = 0;
    io.cancel_while_reading(&target, |_| {
        calls += 1;
        io.state.store(RETIRED, Ordering::Release);
        false
    });
    assert_eq!(calls, 1);
    io.cancel_while_reading(&target, |_| panic!("retired source"));
    release.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !target.is_finished() {
        assert!(std::time::Instant::now() < deadline);
        thread::yield_now();
    }
    io.state.store(READING | RETIRED, Ordering::Release);
    io.cancel_while_reading(&target, |_| panic!("exited reader"));
    target.join().unwrap();
}

#[test]
fn a_delayed_first_cancel_cannot_cross_into_cleanup_or_a_new_read() {
    use std::sync::mpsc;
    static READS: Budget = Budget::new();
    let (phase, phases) = mpsc::channel();
    let (step, steps) = mpsc::channel();
    let limit = Duration::from_secs(5);
    let reader = READS
        .spawn("delayed-cancel", move |_| {
            let source = source_io().unwrap();
            phase.send("reading").unwrap();
            steps.recv_timeout(limit).unwrap();
            drop(source);
            assert!(source_io().is_err(), "retired reader was reused");
            phase.send("cleanup").unwrap();
            steps.recv_timeout(limit).unwrap();
        })
        .unwrap();
    assert_eq!(phases.recv_timeout(limit).unwrap(), "reading");
    // Delay the helper after the lock-free request and before dispatch.
    assert_eq!(reader.io.state.fetch_or(RETIRED, Ordering::AcqRel), READING);
    step.send(()).unwrap();
    assert_eq!(phases.recv_timeout(limit).unwrap(), "cleanup");
    assert!(!reader.finished());
    reader
        .io
        .cancel_while_reading(&reader.handle, |_| panic!("late cancellation in cleanup"));
    step.send(()).unwrap();
}

#[test]
fn the_first_call_and_every_retry_share_the_exit_lock() {
    use std::sync::mpsc;
    let (release, blocked) = mpsc::channel();
    let target = thread::spawn(move || blocked.recv_timeout(Duration::from_secs(5)).unwrap());
    let io = Window::default();
    io.state.store(READING | RETIRED, Ordering::Release);
    let mut calls = 0;
    io.cancel_while_reading(&target, |_| {
        assert!(matches!(
            io.dispatch.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
        calls += 1;
        false
    });
    assert_eq!(calls, 4);
    release.send(()).unwrap();
    target.join().unwrap();
}
