// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One legacy metadata lookup at a time. Never hold the AppState lock
//! across provider I/O. An inconclusive lookup cannot retire an artifact.
use super::*;
use crate::app_state::{
    AppState, AppStateRequest, CacheEvent, ContentCheck, PlaylistItem, PlaylistItemPatch,
    VideoLookupFailure,
};
use crate::native_video::{lookup_check, official_video};
use bilikara_rust::content_gate::Block;
use std::time::Instant;

const MAX_LOOKUP_BACKOFF: Duration = Duration::from_secs(300);

pub(super) fn unchecked(item: &PlaylistItem) -> bool {
    item.media_source.is_bilibili() && !item.content.as_ref().is_some_and(|c| c.checked)
}

fn denied(item: &PlaylistItem, block: Block) -> ApiError {
    let mut error = ApiError::new(400, block.code(), block.code());
    error.extra["official_url"] = json!(
        item.media_source
            .canonical_url()
            .unwrap_or_else(|| official_video(&item.bvid, item.aid))
    );
    error
}

pub(crate) fn remember(app: &mut AppState, id: &str, code: &str) {
    if id.is_empty() || !Block::from_code(code).is_some_and(Block::confirms_restriction) {
        return;
    }
    let blocked = &mut app.native().blocked_draws;
    if !blocked.iter().any(|(key, _)| key == id) {
        if blocked.len() >= 512 {
            blocked.pop_front();
        }
        blocked.push_back((id.into(), code.into()));
    }
}

// Source refreshes may also contribute entries. Never fan out metadata
// requests over a library. Filter structured flags and known refusals.
pub(crate) fn retain_allowed(records: &mut Vec<Value>) {
    let Ok(blocked) = with_app(|app| {
        Ok(app
            .native()
            .blocked_draws
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<std::collections::HashSet<_>>())
    }) else {
        records.clear();
        return;
    };
    records.retain(|record| {
        !record["bvid"]
            .as_str()
            .is_some_and(|id| blocked.contains(id))
            && crate::native_video::restriction(record).is_ok()
    });
}

pub(super) fn apply_check(
    app: &mut AppState,
    item: &PlaylistItem,
    check: ContentCheck,
) -> Result<(), ApiError> {
    let snapshot = app.native_core_snapshot()?;
    let live = snapshot
        .current_item
        .iter()
        .chain(&snapshot.playlist)
        .find(|i| {
            i.id == item.id
                && i.item_incarnation_id == item.item_incarnation_id
                && i.artifact_set_id == item.artifact_set_id
        })
        .ok_or_else(|| ApiError::new(409, "stale_item", "此歌曲已更换"))?;
    if let Some(code) = check.code {
        remember(app, &item.bvid, &code);
        let reservation = app
            .reserve_runtime_attempt(&live.id, &live.item_incarnation_id)
            .map_err(|e| ApiError::new(409, &e.kind, e.message))?;
        let result = app.native_execute(AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: item.id.clone(),
            cache_attempt_token: reservation.cache_attempt_token,
            event: CacheEvent::ContentBlocked { code },
            now: now(),
        });
        app.settle_artifact_reservation(&reservation);
        result?;
    } else {
        app.native_execute(AppStateRequest::UpdateItem {
            schema_version: 1,
            item_id: item.id.clone(),
            persist_backup: true,
            now: now(),
            changes: PlaylistItemPatch {
                content: Some(check),
                ..Default::default()
            },
        })?;
    }
    Ok(())
}

fn recheck(item: &PlaylistItem, cookie: &str, stop: &AtomicBool) -> Result<(), ApiError> {
    let lookup = || lookup_check(&item.bvid, item.aid, cookie);
    #[cfg(test)]
    let result =
        with_app(|app| Ok(app.native().lookup_fixture))?.map_or_else(lookup, |fixture| fixture());
    #[cfg(not(test))]
    let result = lookup();
    with_app(|app| {
        if app.native().content_checking.as_deref() != Some(&item.item_incarnation_id) {
            return Err(ApiError::new(409, "stale_item", "此歌曲已更换"));
        }
        let outcome = commit_lookup(app, item, result, stop);
        app.native().content_checking = None;
        for waiter in app.native().content_waiters.drain(..) {
            let _ = waiter.send(outcome.clone());
        }
        outcome
    })
}

fn commit_lookup(
    app: &mut AppState,
    item: &PlaylistItem,
    result: Result<ContentCheck, crate::native_video::NativeVideoError>,
    stop: &AtomicBool,
) -> Result<(), ApiError> {
    if stop.load(Ordering::Acquire) {
        return Err(ApiError::new(503, "stopped", "Host 已停止"));
    }
    match result {
        Ok(check) => {
            app.native()
                .content_retries
                .remove(&item.item_incarnation_id);
            let reason = check.code.as_deref().and_then(Block::from_code);
            apply_check(app, item, check)?;
            reason.map_or(Ok(()), |reason| Err(denied(item, reason)))
        }
        Err(e) => {
            app.native_diagnostic(
                &json!({"event":"content-lookup-failed","kind":e.code}),
                now(),
            );
            let failure = if e.code == "unavailable" {
                VideoLookupFailure::Unavailable
            } else {
                VideoLookupFailure::Deferred
            };
            let code = failure.code();
            if item.cache_message != code {
                let snapshot = app.native_core_snapshot()?;
                if !snapshot
                    .current_item
                    .iter()
                    .chain(&snapshot.playlist)
                    .any(|live| {
                        live.id == item.id
                            && live.item_incarnation_id == item.item_incarnation_id
                            && live.artifact_set_id == item.artifact_set_id
                            && unchecked(live)
                    })
                {
                    return Err(ApiError::new(409, "stale_item", "此歌曲已更换"));
                }
                app.native_execute(AppStateRequest::UpdateItem {
                    schema_version: 1,
                    item_id: item.id.clone(),
                    now: now(),
                    persist_backup: false,
                    changes: PlaylistItemPatch {
                        lookup_failure: Some(failure),
                        ..Default::default()
                    },
                })?;
            }
            if failure == VideoLookupFailure::Unavailable {
                app.native()
                    .content_retries
                    .remove(&item.item_incarnation_id);
                return Err(ApiError::new(400, code, "视频不存在或不可见，请确认后重试"));
            }
            // Keep the item unchecked. A later tick retries only while
            // it remains in the window, without blocking other songs.
            let session = app.native();
            let at = Instant::now();
            if e.code == "risk_control" {
                session.content_pause = Some(at + MAX_LOOKUP_BACKOFF);
            }
            let delay = session
                .content_retries
                .get(&item.item_incarnation_id)
                .map_or(crate::cache_runtime::TRACK_RETRY_DELAY, |(_, last)| {
                    (*last * 2).min(MAX_LOOKUP_BACKOFF)
                });
            session
                .content_retries
                .insert(item.item_incarnation_id.clone(), (at + delay, delay));
            Err(ApiError::new(
                503,
                code,
                "暂时无法检查视频，恢复后会自动继续",
            ))
        }
    }
}

pub(super) fn manual(
    context: &HostContext,
    item: &PlaylistItem,
    cookie: &str,
) -> Result<(), ApiError> {
    if let Some(reason) = item.content_block()
        && reason.confirms_restriction()
    {
        return Err(denied(item, reason));
    }
    if !unchecked(item) {
        return Ok(());
    }
    // Share a matching in-flight result, including a refusal. A different
    // lookup only frees the single slot, it cannot authorize this song.
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let waiting = with_app(|app| {
            let session = app.native();
            if let Some(active) = &session.content_checking {
                let (tx, rx) = std::sync::mpsc::channel();
                session.content_waiters.push(tx);
                return Ok(Some((active == &item.item_incarnation_id, rx)));
            }
            session.content_checking = Some(item.item_incarnation_id.clone());
            Ok(None)
        })?;
        let Some((same, rx)) = waiting else {
            return recheck(item, cookie, &context.stop);
        };
        let outcome = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| ApiError::new(503, "content_check_timeout", "视频检查超时，请重试"))?;
        // Another item's refusal (including its official URL) belongs only to
        // that item. Only temporary service failures can apply across items.
        if same
            || matches!(&outcome, Err(e) if e.code == VideoLookupFailure::Deferred.code() || e.code == "stopped")
        {
            return outcome;
        }
    }
}

pub(super) fn schedule(
    context: &HostContext,
    items: &[&PlaylistItem],
    cookie: &str,
    window: usize,
    playing: Option<&str>,
) -> Result<(), ApiError> {
    for item in items {
        if let Some(reason) = item.content_block()
            && reason.confirms_restriction()
            && item.cache_status == "ready"
            && playing != Some(&item.id)
        {
            with_app(|app| apply_check(app, item, item.content.clone().unwrap()))?;
        }
    }
    let window = &items[..items.len().min(window)];
    let start = with_app(|app| {
        let session = app.native();
        let at = Instant::now();
        if session.content_checking.is_some()
            || session.content_pause.is_some_and(|until| until > at)
        {
            return Ok(None);
        }
        session
            .content_retries
            .retain(|id, _| window.iter().any(|i| &i.item_incarnation_id == id));
        let item = window.iter().copied().find(|i| {
            unchecked(i)
                && i.cache_message != VideoLookupFailure::Unavailable.code()
                && session
                    .content_retries
                    .get(&i.item_incarnation_id)
                    .is_none_or(|(due, _)| *due <= at)
        });
        session.content_checking = item.map(|i| i.item_incarnation_id.clone());
        Ok(item)
    })?;
    if let Some(item) = start {
        let item = item.clone();
        let cookie = cookie.to_owned();
        let stop = context.stop.clone();
        if context
            .spawn("native-content-check", move || {
                let _ = recheck(&item, &cookie, &stop);
            })
            .is_err()
        {
            with_app(|app| {
                app.native().content_checking = None;
                app.native().content_waiters.clear();
                Ok(())
            })?;
            return Err(ApiError::new(503, "content_check", "无法启动视频检查"));
        }
    }
    Ok(())
}

pub(super) fn draw(
    mut candidate: impl FnMut() -> Result<Value, ApiError>,
    mut check: impl FnMut(&str) -> Option<String>,
) -> Result<Value, ApiError> {
    let mut skipped = None;
    for _ in 0..=3 {
        let mut value = candidate()?;
        let Some(id) = value["bvid"].as_str() else {
            return Ok(value);
        };
        if let Some(code) = check(id) {
            skipped = Some((code, official_video(id, 0)));
            continue;
        }
        if let Some((code, _)) = skipped {
            value["skipped_content_code"] = json!(code);
        }
        return Ok(value);
    }
    let (code, url) = skipped.unwrap();
    let mut error = ApiError::new(400, &code, &code);
    error.extra["official_url"] = json!(url);
    Err(error)
}

pub(super) fn candidate_check(id: &str) -> Option<String> {
    candidate_check_with(id, Instant::now(), |cookie| {
        lookup_check(id, 0, cookie).ok()
    })
}

// Pool rows lack the provider's rights fields. Reuse a recent lookup only for
// drawing another card. Adding the song still reads fresh metadata, and a
// confirmed refusal at either gate always overrides this short-lived hint.
pub(super) fn candidate_check_with(
    id: &str,
    now: Instant,
    lookup: impl FnOnce(&str) -> Option<ContentCheck>,
) -> Option<String> {
    let (known, cookie) = with_app(|app| {
        let session = app.native();
        let blocked = session
            .blocked_draws
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, code)| code.clone());
        let recent = session.recent_draws.iter().any(|(key, at)| {
            key == id && now.saturating_duration_since(*at) < Duration::from_secs(60)
        });
        Ok((blocked, (!recent).then(|| session.cookie.clone())))
    })
    .ok()?;
    if known.is_some() {
        return known;
    }
    let check = lookup(&cookie?)?;
    let _ = with_app(|app| {
        if let Some(code) = &check.code {
            remember(app, id, code);
        } else if check.checked {
            let recent = &mut app.native().recent_draws;
            if recent.len() >= 128 {
                recent.pop_front();
            }
            recent.push_back((id.to_owned(), now));
        }
        Ok(())
    });
    check.code
}

#[test]
fn content_gate_redraw_limit() {
    for allowed in [true, false] {
        let mut count = 0;
        let result = draw(
            || {
                count += 1;
                Ok(json!({"bvid":format!("BV{count}")}))
            },
            |id| (!(allowed && id == "BV4")).then(|| "content_paid".into()),
        );
        assert_eq!(count, 4);
        if allowed {
            assert_eq!(result.unwrap()["skipped_content_code"], "content_paid");
        } else {
            assert_eq!(result.unwrap_err().code, "content_paid");
        }
    }
}

#[test]
fn content_gate_legacy_restore() {
    use crate::app_state::native_session::ear_monitor_tests::setup;
    let (mut app, _) = setup();
    let item = app.native_core_snapshot().unwrap().current_item.unwrap();
    assert!(unchecked(&item));
    apply_check(
        &mut app,
        &item,
        ContentCheck {
            checked: true,
            code: Some("content_series".into()),
            ..Default::default()
        },
    )
    .unwrap();
    app.native_execute(AppStateRequest::RestoreBackup {
        schema_version: 1,
        reset_av_delay: false,
        now: 6.,
    })
    .unwrap();

    let current = app.native_core_snapshot().unwrap().current_item.unwrap();
    assert_eq!(current.content_block(), Some(Block::Series));
    assert_eq!(current.cache_status, "failed");
}
