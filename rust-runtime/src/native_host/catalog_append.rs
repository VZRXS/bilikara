// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Post-commit catalog append, using the desktop's bounded background service.
//! A sharing failure must never undo a successful local song request.
use super::*;
use crate::app_state::PlaylistItem;
use crate::cloudflare_service::{
    CloudflareOperation, CloudflareServiceRequest, execute_cloudflare,
};
use crate::gatcha_refresh::RefreshControl;
use crate::gatcha_repository::GatchaRepositoryError;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Instant;

pub(super) fn completion(directory: &Path) -> crate::gatcha_refresh::CatalogCompletion {
    completion_for(directory, permit())
}
pub(super) fn permit() -> Arc<AtomicBool> {
    with_app(|app| Ok(app.native().upload.permit.clone())).unwrap_or_default()
}
fn completion_for(
    directory: &Path,
    permit: Arc<AtomicBool>,
) -> crate::gatcha_refresh::CatalogCompletion {
    crate::gatcha_refresh::CatalogCompletion {
        permit: Some(permit),
        authorization: super::contributor_key::authorization(directory),
        base_url: crate::shared_catalog::CatalogRequest::for_host().base_url,
        user_agent: crate::native_video::USER_AGENT.into(),
        timeout_ms: 10_000,
    }
}

/// Source operations publish locally before handing candidates to the bounded
/// review queue. Admission failure must not undo that successful local write.
pub(super) fn source_result(
    directory: &Path,
    value: &mut Value,
    favorite: bool,
    permit: Arc<AtomicBool>,
    control: &RefreshControl,
) -> Result<(), GatchaRepositoryError> {
    let entries = value.as_object_mut().and_then(|v| v.remove("entries"));
    let Some(Value::Array(entries)) = entries else {
        return control.check();
    };
    if entries.is_empty() || !permit.load(Ordering::Acquire) {
        return control.check();
    }
    let config = completion_for(directory, permit);
    finish_source(
        value,
        control,
        Duration::from_millis(config.timeout_ms),
        || {
            let (sender, receiver) = channel();
            let request = CloudflareServiceRequest {
                schema_version: 1,
                base_url: config.base_url,
                user_agent: config.user_agent,
                timeout_ms: config.timeout_ms,
                operation: CloudflareOperation::EnqueueAppend {
                    permit: config.permit,
                    entries,
                    authorization: config.authorization,
                },
            };
            let outcome = crate::cloudflare_service::execute_with_feedback(
                &request,
                favorite.then_some(sender),
            );
            (favorite && outcome.is_ok_and(|result| result["accepted"] == true)).then_some(receiver)
        },
    )
}

fn finish_source(
    value: &mut Value,
    control: &RefreshControl,
    timeout: Duration,
    enqueue: impl FnOnce() -> Option<Receiver<u64>>,
) -> Result<(), GatchaRepositoryError> {
    let Some(receiver) = control.commit(|| Ok(enqueue()))? else {
        return Ok(());
    };
    // Admission is credential-fenced. Once admitted, a missing receipt cannot
    // turn the already committed local refresh into a cancellation.
    let deadline = Instant::now() + timeout;
    while control.check().is_ok() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(count) => {
                if count > 0 {
                    // A receipt may wake this thread after the task was stopped.
                    let _ = control.commit(|| {
                        value["skipped_unqualified"] = json!(count);
                        Ok(())
                    });
                }
                break;
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
    Ok(())
}

fn request(
    directory: &Path,
    item: &PlaylistItem,
    permit: Arc<AtomicBool>,
) -> Option<CloudflareServiceRequest> {
    use bilikara_rust::media_source::MediaSource;
    match item.media_source {
        MediaSource::Bilibili => {}
        MediaSource::YouTube { .. } | MediaSource::Local { .. } => return None,
    }
    if !permit.load(Ordering::Acquire) {
        return None;
    }
    let config = completion_for(directory, permit);
    Some(CloudflareServiceRequest {
        schema_version: 1,
        base_url: config.base_url,
        user_agent: config.user_agent,
        timeout_ms: config.timeout_ms,
        operation: CloudflareOperation::EnqueueAppend {
            permit: config.permit,
            authorization: config.authorization,
            entries: vec![json!({
                "mid":if item.owner_mid == 0 {String::new()} else {item.owner_mid.to_string()}, "bvid":item.bvid,
                "title":if item.title.is_empty() {&item.display_title} else {&item.title},
                "url":if item.resolved_url.is_empty() {&item.original_url} else {&item.resolved_url}, "owner_name":item.owner_name,
                "owner_url":item.owner_url, "cover_url":item.cover_url,
            })],
        },
    })
}

/// Called under AppState's lock only after an explicit add has committed.
pub(super) fn accepted_item(
    app: &crate::app_state::AppState,
    id: &str,
) -> Result<PlaylistItem, ApiError> {
    let snapshot = app.native_core_snapshot()?;
    snapshot
        .current_item
        .iter()
        .chain(snapshot.playlist.iter())
        .find(|item| item.id == id)
        .cloned()
        .ok_or_else(|| ApiError::new(500, "accepted_item_missing", "无法读取已点歌曲"))
}

pub(super) fn enqueue(directory: &Path, item: &PlaylistItem, permit: Arc<AtomicBool>) {
    let Some(request) = request(directory, item, permit) else {
        return;
    };
    // The service normalizes entries and writes through the same /batch-add API.
    if !matches!(execute_cloudflare(&request), Ok(result) if result["accepted"] == true) {
        eprintln!("native catalog append could not be scheduled");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_during_receipt_wait_preserves_the_local_refresh() {
        for stop_host in [false, true] {
            let control = RefreshControl::default();
            let host_stop = Arc::new(AtomicBool::new(false));
            control.follow_host(host_stop.clone());
            let local = json!({"favlist_succeeded":1,"item_count":3});
            let mut result = local.clone();
            let (sender, receiver) = channel();
            let (admitted, admission) = channel();
            let (finished, completion) = channel();
            std::thread::scope(|scope| {
                let control = &control;
                let result = &mut result;
                scope.spawn(move || {
                    let outcome = finish_source(result, control, Duration::from_secs(10), || {
                        admitted.send(()).unwrap();
                        Some(receiver)
                    });
                    finished.send(outcome).unwrap();
                });
                admission.recv_timeout(Duration::from_secs(2)).unwrap();
                if stop_host {
                    host_stop.store(true, Ordering::Release);
                } else {
                    control.stop();
                }
                // The sender stays alive without sending a receipt. Only stopping
                // the wait can finish it before the normal ten-second deadline.
                completion
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap()
                    .unwrap();
                drop(sender);
            });
            assert_eq!(result, local);
        }
    }

    #[test]
    fn missing_or_failed_receipt_preserves_local_success_and_admission_is_still_fenced() {
        let control = RefreshControl::default();
        let local = json!({"favlist_succeeded":1});
        let mut result = local.clone();
        let (sender, receiver) = channel();
        finish_source(&mut result, &control, Duration::from_millis(5), || {
            Some(receiver)
        })
        .unwrap();
        assert_eq!(result, local);
        assert!(sender.send(4).is_err());

        let (sender, receiver) = channel();
        drop(sender);
        finish_source(&mut result, &control, Duration::from_secs(10), || {
            Some(receiver)
        })
        .unwrap();
        assert_eq!(result, local);

        let (sender, receiver) = channel();
        sender.send(2).unwrap();
        finish_source(&mut result, &control, Duration::from_secs(10), || {
            Some(receiver)
        })
        .unwrap();
        assert_eq!(
            result,
            json!({"favlist_succeeded":1,"skipped_unqualified":2})
        );

        control.stop();
        assert_eq!(
            finish_source(&mut result, &control, Duration::ZERO, || {
                panic!("cancelled source must not enqueue an append")
            })
            .unwrap_err()
            .kind,
            "cancelled"
        );
    }

    #[test]
    fn append_is_bounded_background_metadata_only() {
        let item: PlaylistItem = serde_json::from_value(json!({
            "id":"test","bvid":"BV1zm41117sU","title":"Song", "owner_mid":123,
            "owner_name":"UP", "resolved_url":"https://www.bilibili.com/video/BV1zm41117sU",
            "original_url":"https://www.bilibili.com/video/BV1zm41117sU", "aid":1, "cid":1,
            "part_title":"Song", "display_title":"Song", "embed_url":"", "cover_url":"",
            "video_relative_path":"private/media.mp4", "video_media_url":"private/audio.m4a"
        }))
        .unwrap();
        let directory = std::env::temp_dir().join("bilikara-no-contributor-config");
        let mut local = crate::app_state::local_source::fixture::item(
            crate::app_state::local_source::fixture::FILE,
        );
        local.bvid.clone_from(&item.bvid);
        local.owner_name = "PRIVATE-EMBEDDED-TAG".into();
        local.original_url = "PRIVATE-ROOT/PRIVATE-SUB/PRIVATE-FILENAME".into();
        // Not even with the uploads switched on.
        let permit = Arc::new(AtomicBool::new(true));
        assert!(request(&directory, &local, permit).is_none());
        let mut youtube = item.clone();
        youtube.media_source = bilikara_rust::media_source::MediaSource::YouTube {
            video_id: "YE7VzlLtp-4".into(),
        };
        assert!(
            request(&directory, &youtube, Arc::new(AtomicBool::new(true))).is_none(),
            "YouTube must not even construct a D1 append request"
        );
        let request = request(&directory, &item, Arc::new(AtomicBool::new(true))).unwrap();
        assert_eq!(request.base_url, "https://api.kevinx96.icu");
        let CloudflareOperation::EnqueueAppend { entries, .. } = request.operation else {
            panic!()
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["mid"], "123");
        assert_eq!(entries[0]["bvid"], item.bvid);
        assert!(!entries[0].to_string().contains("private"));
        assert!(!json!(entries).to_string().contains("PRIVATE-"));
        assert_eq!(entries[0].as_object().unwrap().len(), 7);
    }
}
