// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One deadline worker and one serialized HTTP worker per native Host.
//! Neither holds AppState across sleeps, DNS or HTTP (including pagination).
use super::*;
use crate::app_state::stats_v2::{cloud::Identity, schedule::Plan};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};

fn wait(rx: &Receiver<()>, ms: Option<u64>) -> bool {
    match ms {
        Some(t) => !matches!(
            rx.recv_timeout(Duration::from_millis(t.min(3_600_000))),
            Err(RecvTimeoutError::Disconnected)
        ),
        None => rx.recv().is_ok(),
    }
}
fn wall() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}
/// One round of the v1 half of a deletion, and when the next one is due.
pub(super) fn erase_v1(i: &Identity, stop: &AtomicBool) {
    let Err(e) = user_sync::erase_names(i) else {
        return;
    };
    if stop.load(Ordering::Acquire) {
        return;
    }
    let after = e.error.extra["retry_after_seconds"].as_u64().unwrap_or(0);
    let _ = with_app(|app| {
        let after = after.saturating_mul(1000);
        if e.waits {
            app.stats_legacy_waits(i, wall(), after);
        } else {
            app.stats_legacy_failed(i, wall(), after);
        }
        Ok(())
    });
}
pub(super) fn start(context: &Arc<HostContext>) -> Result<(), ApiError> {
    if !with_app(|app| Ok(app.stats_enabled()))? {
        return Ok(());
    }
    let error = |_| ApiError::new(503, "stats_scheduler", "无法启动统计调度");
    let (timer, clock) = sync_channel(1);
    let (upload, queue) = sync_channel(1);
    let stop = context.stop.clone();
    context
        .spawn("stats-idle", move || {
            while !stop.load(Ordering::Acquire) {
                let Ok(t) = with_app(|app| Ok(app.native().stats.idle.timer)) else {
                    break;
                };
                let delay = t.map(|t| t.deadline_ms.saturating_sub(host_mono_ms() as u64));
                if !wait(&clock, delay) {
                    break;
                }
                if let Some(t) = t
                    && !stop.load(Ordering::Acquire)
                {
                    let now = host_mono_ms() as u64;
                    if now >= t.deadline_ms
                        && with_app(|app| Ok(app.stats_tick(t, app.stats_output(), now)))
                            .is_ok_and(|r| r.is_err())
                        && !wait(&clock, Some(5000))
                    {
                        break;
                    }
                }
            }
        })
        .map_err(error)?;
    let stop = context.stop.clone();
    context
        .spawn("stats-delivery", move || {
            if queue.recv().is_err() {
                return;
            }
            let mut client = None;
            while !stop.load(Ordering::Acquire) {
                // Previous names that followed a rename. The gates of v1 apply,
                // so after a failure each later pass may simply ask again.
                let names = with_app(|app| Ok(app.stats_take_names()));
                if let Ok(Some(g)) = names
                    && user_sync::deliver(g, false).is_err()
                {
                    let _ = with_app(|app| {
                        app.stats_keep_names();
                        Ok(())
                    });
                }
                let plan = with_app(|app| Ok(app.stats_plan_at(wall(), host_mono_ms() as u64)));
                let delay = match plan {
                    Ok(Ok(Plan::Send(w))) => {
                        let current = || {
                            !stop.load(Ordering::Acquire)
                                && with_app(|app| Ok(app.stats_current(&w))).unwrap_or(false)
                        };
                        if client.is_none() {
                            client =
                                crate::app_state::stats_v2::cloud::Transport::new(stop.clone());
                        }
                        let reply = if user_sync::valid_root(&w.identity.root).as_ref()
                            != Some(&w.identity.root)
                        {
                            Err(crate::app_state::stats_v2::cloud::Error::Invalid)
                        } else if let Some(c) = &client {
                            w.send(c, current)
                        } else {
                            Err(crate::app_state::stats_v2::cloud::Error::Retry(0))
                        };
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        match with_app(|app| Ok(app.stats_commit(&w, reply, wall()))) {
                            // stats_plan owns the retry deadline, including
                            // failures that could not reach the checkpoint.
                            Ok(_) => continue,
                            Err(_) => break,
                        }
                    }
                    Ok(Ok(Plan::Legacy(i))) => {
                        erase_v1(&i, &stop);
                        continue;
                    }
                    Ok(Ok(Plan::Wait(delay))) => delay,
                    Ok(Err(_)) => continue, // consult the in-memory planning backoff
                    Err(_) => break,
                };
                if !wait(&queue, delay) {
                    break;
                }
            }
        })
        .map_err(error)?;
    with_app(|app| {
        app.stats_attach(timer, upload);
        Ok(())
    })
}
