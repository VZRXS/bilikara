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
    if !permit.load(Ordering::Acquire)
        || !item.media_source.is_bilibili()
        || item.content_block().is_some()
    {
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

pub(super) fn defer(app: &mut crate::app_state::AppState, id: &str) -> Result<(), ApiError> {
    let item = accepted_item(app, id)?;
    if app.native().upload.settings.enabled && item.media_source.is_bilibili() {
        app.native()
            .pending_appends
            .insert(item.item_incarnation_id);
    }
    Ok(())
}

// Never upload a metadata-only admission. An old queue, restored backup,
// manual retry or supplement cannot create a new contribution.
pub(super) fn flush(directory: &Path) -> Result<(), ApiError> {
    let ready = with_app(|app| {
        if app.native().pending_appends.is_empty() {
            return Ok(Vec::new());
        }
        let snapshot = app.native_core_snapshot()?;
        let session = app.native();
        let mut pending = std::mem::take(&mut session.pending_appends);
        let mut ready = Vec::new();
        for item in snapshot.current_item.into_iter().chain(snapshot.playlist) {
            if !pending.remove(&item.item_incarnation_id) {
                continue;
            }
            let refusal = item.content_block();
            if let Some(block) = refusal.filter(|b| b.confirms_restriction()) {
                super::content::remember(app, &item.bvid, block.code());
            } else if refusal.is_none() && item.cache_status == "ready" {
                ready.push((item, app.native().upload.permit.clone()));
            } else {
                app.native()
                    .pending_appends
                    .insert(item.item_incarnation_id);
            }
        }
        Ok(ready)
    })?;
    for (item, permit) in ready {
        enqueue(directory, &item, permit);
    }
    Ok(())
}

fn enqueue(directory: &Path, item: &PlaylistItem, permit: Arc<AtomicBool>) {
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

    fn checked_item() -> PlaylistItem {
        serde_json::from_value(json!({
            "cache_status":"ready", "content":{"checked":true,"interactive":false,"code":null,"official_url":""},
            "id":"test","bvid":"BV1zm41117sU","title":"Song", "owner_mid":123,
            "owner_name":"UP", "resolved_url":"https://www.bilibili.com/video/BV1zm41117sU",
            "original_url":"https://www.bilibili.com/video/BV1zm41117sU", "aid":1, "cid":1,
            "part_title":"Song", "display_title":"Song", "embed_url":"", "cover_url":"",
            "video_relative_path":"private/media.mp4", "video_media_url":"private/audio.m4a"
        }))
        .unwrap()
    }

    // A real download window holds at most five songs. Exercise the actual
    // append worker here with already checked songs so 70 downloads do not
    // have to finish within one in-flight HTTP request's ten-second timeout.
    #[test]
    fn catalog_upload_keeps_one_in_flight_and_exactly_64_waiting() {
        use crate::cloudflare_service::{APPEND_TEST_LOCK, execute_with_feedback};
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        let _queue = APPEND_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let directory = std::env::temp_dir().join("bilikara-no-contributor-config");
        let permit = Arc::new(AtomicBool::new(true));
        let send = |index| {
            let mut item = checked_item();
            item.title = format!("Checked {index}");
            let mut job = request(&directory, &item, permit.clone()).unwrap();
            job.base_url = format!("http://{}", listener.local_addr().unwrap());
            let (tx, rx) = channel();
            let response = execute_with_feedback(&job, Some(tx)).unwrap();
            (response, rx)
        };
        let receive = |index: usize, deadline: Instant| {
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "waiting for record {index}");
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut length = None;
            for line in reader.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            let mut body = vec![0; length.unwrap()];
            reader.read_exact(&mut body).unwrap();
            let data: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(data["records"][0]["title"], format!("Checked {index}"));
            assert_eq!(data["records"].as_array().unwrap().len(), 1);
            stream
        };
        let (accepted, first) = send(0);
        assert_eq!(accepted["accepted"], true);
        let mut held = receive(0, Instant::now() + Duration::from_secs(5));
        let mut receipts = vec![first];
        for index in 1..70 {
            let (response, receipt) = send(index);
            if index <= 64 {
                assert_eq!(response["accepted"], true);
                receipts.push(receipt);
            } else {
                assert_eq!(response["accepted"], false);
                assert_eq!(response["reason"], "queue_full");
            }
        }
        assert_eq!(receipts.len(), 65);
        assert!(matches!(
            receipts[0].try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
        held.write_all(reply).unwrap();
        for (index, receipt) in receipts.into_iter().enumerate() {
            if index > 0 {
                receive(index, deadline).write_all(reply).unwrap();
            }
            assert_eq!(
                receipt
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn append_is_bounded_background_metadata_only() {
        let item = checked_item();
        let directory = std::env::temp_dir().join("bilikara-no-contributor-config");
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
        assert_eq!(entries[0].as_object().unwrap().len(), 7);
    }
}
