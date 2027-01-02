// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A blocked syscall is not an outstanding Host operation. Only an owned
//! input and a bounded output channel cross this boundary. The owner revokes
//! publication by dropping the receiver, then drops the reader. Never close
//! a borrowed file out from underneath the reader, even on shutdown.
use super::Reason;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

std::thread_local! {
    static CURRENT: std::cell::RefCell<Option<Arc<AtomicBool>>> =
        const { std::cell::RefCell::new(None) };
    static BEGUN: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// How often the App had left the screen when the reader on this thread began.
pub(super) fn begun() -> Option<usize> {
    BEGUN.get()
}

/// The flag that ends the reader on this thread, for calls into the system.
pub(super) fn current() -> Arc<AtomicBool> {
    CURRENT.with_borrow(|flag| flag.clone()).unwrap_or_default()
}

/// One current reader and at most one stalled predecessor per class.
/// Limits span in-process restarts. A wedged disk cannot fill the executor.
pub(crate) struct Budget {
    active: AtomicUsize,
}

impl Budget {
    pub(crate) const fn new() -> Self {
        Self {
            active: AtomicUsize::new(0),
        }
    }

    #[cfg(test)]
    pub(super) fn active(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }

    pub(crate) fn spawn(
        &'static self,
        name: &'static str,
        read: impl FnOnce(Arc<AtomicBool>) + Send + 'static,
    ) -> Result<Reader, Reason> {
        self.spawn_holding(name, (), read)
    }

    /// Drop the lease only after returning the permit. A lease can wake
    /// work waiting for this reader, including when both permits were in use.
    pub(crate) fn spawn_holding(
        &'static self,
        name: &'static str,
        lease: impl Send + 'static,
        read: impl FnOnce(Arc<AtomicBool>) + Send + 'static,
    ) -> Result<Reader, Reason> {
        self.active
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 2).then_some(n + 1)
            })
            .map_err(|_| Reason::ReadTimeout)?;
        struct Permit(&'static Budget);
        impl Drop for Permit {
            fn drop(&mut self) {
                self.0.active.fetch_sub(1, Ordering::Release);
            }
        }
        let permit = Permit(self);
        let cancel = Arc::<AtomicBool>::default();
        let flag = cancel.clone();
        let begun = super::source::departures();
        #[cfg(windows)]
        let io = Arc::<windows::Window>::default();
        #[cfg(windows)]
        let window = io.clone();
        let handle = thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _lease = lease;
                let _permit = permit;
                CURRENT.set(Some(flag.clone()));
                BEGUN.set(Some(begun));
                #[cfg(windows)]
                windows::install(window);
                #[cfg(target_os = "macos")]
                super::desktop::never_fetch();
                read(flag);
            })
            .map_err(|_| Reason::BackendFailure)?;
        Ok(Reader {
            cancel,
            #[cfg(windows)]
            io,
            #[cfg(windows)]
            handle: Arc::new(handle),
            #[cfg(not(windows))]
            handle,
        })
    }
}

pub(crate) struct Reader {
    cancel: Arc<AtomicBool>,
    #[cfg(windows)]
    io: Arc<windows::Window>,
    #[cfg(windows)]
    handle: Arc<thread::JoinHandle<()>>,
    #[cfg(not(windows))]
    handle: thread::JoinHandle<()>,
}

impl Reader {
    pub(crate) fn finished(&self) -> bool {
        self.handle.is_finished()
    }

    pub(super) fn interrupt(&self) -> &AtomicBool {
        &self.cancel
    }

    pub(crate) fn cancel(&self) {
        #[cfg(all(test, windows))]
        let start = std::time::Instant::now();
        // The flag may already be set by a cooperative interrupt.
        self.cancel.store(true, Ordering::Release);
        #[cfg(windows)]
        self.io.request(&self.handle);
        #[cfg(all(test, windows))]
        {
            self.io.returned.store(true, Ordering::Release);
            windows_tests::returned(&self.handle, start.elapsed());
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{cleanup_failed, diagnostics, source_io};

#[cfg(all(test, windows))]
mod windows_tests;
#[cfg(all(test, windows))]
pub(crate) use windows::observe;

/// A fixture's wait stands in for one pending source call, never for the
/// consumer of its result. An isolated child may hold cancellation as well.
#[cfg(test)]
pub(crate) fn stalled_source<T>(wait: impl FnOnce() -> T) -> T {
    #[cfg(windows)]
    let _read = source_io().unwrap();
    let answer = wait();
    #[cfg(windows)]
    windows_tests::release_cancellation();
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn dropping_a_reader_retires_its_channel_without_waiting_for_the_disk() {
        static READS: Budget = Budget::new();
        let (entered, ready) = mpsc::sync_channel(1);
        let (release, blocked) = mpsc::channel();
        let (late, replies) = mpsc::sync_channel(1);
        let (done, stopped) = mpsc::sync_channel(1);
        let reader = READS
            .spawn("fixture-read", move |cancel| {
                entered.send(()).unwrap();
                blocked.recv().unwrap();
                done.send(cancel.load(Ordering::Acquire) && late.send(()).is_err())
                    .unwrap();
            })
            .unwrap();
        ready.recv_timeout(Duration::from_secs(3)).unwrap();
        let start = Instant::now();
        drop(replies);
        drop(reader);
        assert!(start.elapsed() < Duration::from_secs(1));
        let (release_b, blocked_b) = mpsc::channel();
        let second = READS
            .spawn("fixture-second", move |_| {
                let _ = blocked_b.recv();
            })
            .unwrap();
        assert!(matches!(
            READS.spawn("fixture-limit", |_| {}),
            Err(Reason::ReadTimeout)
        ));
        release.send(()).unwrap();
        assert!(stopped.recv_timeout(Duration::from_secs(3)).unwrap());
        release_b.send(()).unwrap();
        drop(second);
    }

    #[cfg(windows)]
    #[test]
    fn cancelling_after_an_interrupt_still_cancels_the_system_read() {
        super::windows_tests::cancel_real_pipe();
    }
}
