// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The Android Activity has already finished when Wry loses its last window.
//! Keep Tao's loop alive until the Host drain completes off the event thread.
use std::time::{Duration, Instant};

pub(crate) const DRAIN_TIMEOUT: Duration = Duration::from_secs(6);

// Independent of Tokio, Host locks and logging. Normal _exit retires this
// thread with the process. A blocked/panicking drain cannot disarm it.
pub(crate) fn arm_watchdog(
    timeout: Duration,
    force_exit: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    let deadline = Instant::now() + timeout;
    std::thread::Builder::new()
        .name("host-exit-watchdog".into())
        .spawn(move || {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            force_exit();
        })
}

#[derive(Default)]
pub(crate) struct LastWindowExit {
    draining: bool,
}

impl LastWindowExit {
    pub(crate) fn requested(
        &mut self,
        code: Option<i32>,
        prevent: impl FnOnce(),
        start_drain: impl FnOnce(),
    ) {
        if code.is_some() {
            return; // Explicit app exit/restart is not a destroyed Activity.
        }
        prevent();
        if !self.draining {
            self.draining = true;
            start_drain();
        }
    }
}

pub(crate) fn finish_host<T>(host: Option<T>, release_state: impl FnOnce(), exit: impl FnOnce()) {
    if let Some(host) = host {
        // NativeHost::drop joins requests and workers. Durable AppState commits
        // write their checkpoint under the state lock before publication.
        drop(host);
        release_state();
    }
    exit();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn watchdog_fires_while_host_drop_is_stuck() {
        use std::sync::mpsc;
        assert!((Duration::from_secs(5)..=Duration::from_secs(8)).contains(&DRAIN_TIMEOUT));
        struct BlockedHost(mpsc::Receiver<()>);
        impl Drop for BlockedHost {
            fn drop(&mut self) {
                self.0.recv().unwrap();
            }
        }
        let (unblock, worker) = mpsc::channel();
        let (exited, observed) = mpsc::channel();
        let watchdog_exit = exited.clone();
        let watchdog = arm_watchdog(Duration::from_millis(25), move || {
            watchdog_exit.send("deadline").unwrap();
        })
        .unwrap();
        let drain = std::thread::spawn(move || {
            finish_host(
                Some(BlockedHost(worker)),
                || {},
                || exited.send("drained").unwrap(),
            );
        });
        assert_eq!(
            observed.recv_timeout(Duration::from_secs(2)).unwrap(),
            "deadline"
        );
        unblock.send(()).unwrap();
        drain.join().unwrap();
        watchdog.join().unwrap();
        assert_eq!(observed.recv().unwrap(), "drained");
    }

    #[test]
    fn last_window_prevents_tao_exit_even_while_already_draining() {
        let mut exit = LastWindowExit::default();
        let events = RefCell::new(Vec::new());
        for code in [Some(0), Some(1), None, None] {
            exit.requested(
                code,
                || events.borrow_mut().push("prevent"),
                || events.borrow_mut().push("drain"),
            );
        }
        assert_eq!(events.into_inner(), ["prevent", "drain", "prevent"]);
    }

    #[test]
    fn release_state_after_listener_retirement_then_terminate() {
        struct Host<'a>(&'a RefCell<Vec<&'static str>>);
        impl Drop for Host<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().push("listener retired");
            }
        }
        let events = RefCell::new(Vec::new());
        finish_host(
            Some(Host(&events)),
            || events.borrow_mut().push("release state"),
            || events.borrow_mut().push("exit"),
        );
        assert_eq!(
            events.into_inner(),
            ["listener retired", "release state", "exit"]
        );
    }

    #[test]
    fn failed_bootstrap_exits_without_touching_saved_state() {
        let mut exited = false;
        finish_host(
            None::<()>,
            || panic!("no initialized Host"),
            || exited = true,
        );
        assert!(exited);
    }
}
