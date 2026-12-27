// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One sleeper per Host. The channel carries invalidations, never identities or
//! commands. Only the live pending intent under DELIVERY can authorize HTTP.
use super::*;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::Instant;

// Registered only for the lifetime of the serialized operation. Matching
// manual callers can share its response without keeping IDs or a reply cache.
pub(crate) struct Flight {
    pub(super) g: u64,
    pub(super) manual: AtomicBool,
    pub(super) result: std::sync::OnceLock<Result<(), ApiError>>,
}

pub(super) fn wake(app: &mut AppState) {
    if let Some(tx) = &app.native().sync_reconcile {
        let _ = tx.try_send(());
    }
}

pub(in crate::native_host) fn network_recovered(app: &mut AppState) {
    if let Ok(s) = app.sync_runtime()
        && s.enabled()
        && let Some(next) = s.deletion.next
    {
        // Only shorten our own delay. The three delivery gates still apply, and
        // so does the wait for an upload that may still arrive.
        let now = Instant::now();
        s.deletion.next = Some(next.min(s.held_until(now).unwrap_or(now)));
        wake(app);
    }
}

// Run on every return path, including a failed checkpoint after HTTP. Arm
// only *after* login/enable has had its first chance to settle a saved intent.
pub(super) struct Rearm(pub u64);
impl Drop for Rearm {
    fn drop(&mut self) {
        let _ = with_app(|app| {
            let s = app.sync_runtime()?;
            check(s, self.0)?;
            if s.pending_target().is_some() {
                s.deletion.next.get_or_insert_with(Instant::now);
            }
            wake(app);
            Ok(())
        });
    }
}

fn interval(step: u8) -> Duration {
    Duration::from_secs((10 << step.min(5)).min(300))
}

fn plan(s: &Store) -> Option<(u64, Duration)> {
    if !s.enabled() || s.pending_target().is_none() {
        return None;
    }
    let a = s.accounts.get(s.active.as_ref()?)?;
    let now = ms();
    let wait = a
        .server_wait(now)
        .max(a.network_retry_at.saturating_sub(now));
    let next = s.deletion.next?;
    let due = next.max(a.background_until.unwrap_or(next));
    Some((
        s.generation,
        due.saturating_duration_since(Instant::now())
            .max(Duration::from_millis(wait)),
    ))
}

/// How long until the next look at the open deletion.
pub(super) fn due(s: &Store) -> Option<Duration> {
    s.pending_target()?;
    Some(plan(s).map_or(Duration::ZERO, |(_, wait)| wait))
}

fn current() -> Result<Option<(u64, Duration)>, ApiError> {
    with_app(|app| Ok(plan(app.sync_store()?)))
}

pub(in crate::native_host) fn start(context: &HostContext) -> Result<(), ApiError> {
    let (tx, rx) = sync_channel(1);
    let stop = context.stop.clone();
    context
        .spawn("user-sync-reconcile", move || run(rx, &stop))
        .map_err(|_| unavailable())?;
    with_app(|app| {
        app.native().sync_reconcile = Some(tx);
        Ok(())
    })
}

fn run(rx: std::sync::mpsc::Receiver<()>, stop: &AtomicBool) {
    while !stop.load(Ordering::Acquire) {
        let Ok(schedule) = current() else { break };
        let Some((g, wait)) = schedule else {
            if rx.recv().is_err() {
                break;
            }
            continue;
        };
        if !wait.is_zero() {
            if matches!(rx.recv_timeout(wait), Err(RecvTimeoutError::Disconnected)) {
                break;
            }
            continue;
        }
        let Ok(_lock) = DELIVERY.lock() else { break };
        let Ok(flight) = with_app(|app| {
            if stop.load(Ordering::Acquire) || plan(app.sync_store()?) != Some((g, Duration::ZERO))
            {
                return Err(stale());
            }
            let flight = Arc::new(Flight {
                g,
                manual: AtomicBool::new(false),
                result: Default::default(),
            });
            app.native().sync_check = Some(flight.clone());
            Ok(flight)
        }) else {
            continue;
        };
        let op = Operation {
            g,
            action: "reconcile",
        };
        let result = op
            .reconcile(stop, &flight)
            .inspect_err(|e| op.note_local(e));
        let _ = flight.result.set(result);
        let _ = with_app(|app| {
            app.native().sync_check = None;
            let s = app.sync_runtime()?;
            check(s, g)?;
            // A result that has to wait has set its own time.
            if s.pending_target().is_some()
                && s.deletion.next.is_none_or(|next| next <= Instant::now())
            {
                s.deletion.next = Some(Instant::now() + interval(s.deletion.step));
                s.deletion.step = s.deletion.step.saturating_add(1);
            }
            Ok(())
        });
        if !stop.load(Ordering::Acquire) {
            resume_after_delete(g);
        }
    }
}

#[test]
fn check_intervals_are_bounded() {
    assert_eq!(
        [0, 1, 2, 3, 4, 5, 6, 255].map(|step| interval(step).as_secs()),
        [10, 20, 40, 80, 160, 300, 300, 300]
    );
}

#[test]
fn only_live_intents_schedule_and_only_the_question_survives_restart() {
    let mut s = Store::default();
    s.login(Some("42".into()), "ready");
    s.root = "https://fixture.invalid".into();
    s.deletion.next = Some(Instant::now());
    assert_eq!(plan(&s), None);
    s.deletion.retries_left = 3;
    let a = s.account_mut().unwrap();
    a.prepare_delete("00000000-0000-4000-8000-000000000001");
    a.network_retry_at = ms() + 10_000;
    a.background_until = Some(Instant::now() + Duration::from_secs(60));
    a.set_retry_after(ms(), 120_000);
    assert!((119..=120).contains(&plan(&s).unwrap().1.as_secs()));
    s.account_mut().unwrap().set_retry_after(ms(), 0);
    assert!((59..=60).contains(&plan(&s).unwrap().1.as_secs()));
    s.account_mut().unwrap().background_until = None;
    assert!((9..=10).contains(&plan(&s).unwrap().1.as_secs()));
    let bytes = serde_json::to_vec(&s).unwrap();
    let mut restarted: Store = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restarted.deletion, Default::default());
    restarted.root.clone_from(&s.root);
    restarted.login(Some("42".into()), "pending");
    assert_eq!(restarted.deletion.id, 1);
    restarted.login(None, "pending");
    assert_eq!(restarted.deletion.id, 0);
    restarted.resolve_identity(Some("42".into()), "pending");
    assert_eq!(restarted.deletion.id, 1);
    assert_eq!(restarted.pending_target(), s.pending_target());
    assert_eq!(plan(&restarted), None);
    s.login(Some("43".into()), "pending");
    assert_eq!(s.deletion, Default::default());
    assert_eq!(plan(&s), None);
}
