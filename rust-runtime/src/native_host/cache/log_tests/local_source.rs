// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::{AppStateRequest, CacheEvent, local_source::fixture::*};
use crate::native_host::diagnostics;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::Read,
    sync::Mutex,
    time::{Duration, Instant},
};

fn add_local() -> PlaylistItem {
    let item = item(FILE);
    let id = item.id.clone();
    with_app(|app| {
        app.native().host_token = "host".into();
        app.native().cache_policy.max_cache_items = 5;
        assert!(app.native().cache_policy.available());
        app.native_execute(AppStateRequest::AddItem {
            schema_version: 1,
            item,
            position: "tail".into(),
            requester_user_id: None,
            requester_name: "Alice".into(),
            allow_repeat: true,
            reset_av_delay: false,
            now: 2.0,
        })
    })
    .unwrap();
    host_item(&id).unwrap()
}

fn publish(context: &HostContext, song: &PlaylistItem, offline: bool) {
    with_app(|app| {
        let group = app
            .reserve_runtime_attempt(&song.id, &song.item_incarnation_id)
            .map_err(fixture_error)?;
        let event = if offline {
            CacheEvent::Failed {
                message: r"E:\PRIVATE-ROOT\PRIVATE-SUB\PRIVATE-FILENAME.mp4: PRIVATE-OS".into(),
            }
        } else {
            let directory = context.cache_root.join(&group.artifact_relative_directory);
            fs::create_dir_all(&directory).unwrap();
            for name in ["video-p1.mp4", "audio-p1.m4a", "audio-p3.m4a"] {
                fs::write(directory.join(name), b"published group").unwrap();
            }
            let mut event = ready(&group, &[1, 3]);
            if !song.media_source.is_local()
                && let CacheEvent::Ready {
                    message,
                    audio_variants,
                    ..
                } = &mut event
            {
                message.clear();
                for v in audio_variants {
                    v.insert("label".into(), json!("audio"));
                    v.remove("embedded");
                }
            }
            event
        };
        app.native_execute(AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: song.id.clone(),
            cache_attempt_token: group.cache_attempt_token,
            event,
            now: 3.0,
        })?;
        app.settle_artifact_reservation(&group);
        Ok(())
    })
    .unwrap();
}

fn diagnostics_contain_no_source(context: &HostContext) {
    let identity = Identity {
        token: "host".into(),
        loopback: true,
        client: "test".into(),
    };
    let (mut request, cast) = diagnostics::capture(context, &identity, &json!({})).unwrap();
    request.connectivity_override = Some(json!({}));
    request.connectivity_targets.clear();
    let clean = |s: &str| {
        assert!(!s.contains("PRIVATE-"));
        assert!(!s.contains(FILE));
    };
    clean(&request.runtime_state.to_string());
    let report = diagnostics::assemble(&request, cast.as_ref()).unwrap();
    clean(&report.markdown);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(
        STANDARD.decode(report.zip_base64).unwrap(),
    ))
    .unwrap();
    for index in 0..zip.len() {
        let mut bytes = Vec::new();
        zip.by_index(index)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        clean(&String::from_utf8_lossy(&bytes));
    }
}

fn finish(context: &HostContext, ids: &[&str]) {
    let mut selections = HashMap::new();
    let mut fingerprint = String::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        tick(context, &mut fingerprint, &mut selections).unwrap();
        if ids
            .iter()
            .all(|id| host_item(id).unwrap().cache_status == "ready")
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let states = ids
        .iter()
        .map(|id| {
            let item = host_item(id).unwrap();
            (*id, item.cache_status, item.cache_message)
        })
        .collect::<Vec<_>>();
    panic!("network jobs did not complete: {states:?}");
}

#[test]
fn local_device_stats_cache_does_not_cross_visibility_boundaries() {
    use crate::app_state::native_session::RecordScope;
    use crate::native_host::stats;
    host_scenario(
        |_| panic!("no download expected"),
        |context| {
            let local = add_local();
            publish(context, &local, false);
            with_app(|app| {
                app.native_execute(AppStateRequest::MarkCurrentItemStarted {
                    schema_version: 1,
                    item_id: local.id.clone(),
                    now: now() - 10.,
                })?;
                app.native_execute(AppStateRequest::MarkSessionPlayedThreshold {
                    schema_version: 1,
                    item_id: local.id.clone(),
                    now: now() - 1.,
                })
            })
            .unwrap();

            // Keep the revision and the Host cache fixed across reads in both directions.
            for range in ["range=all", "range=30d"] {
                for (scope, count) in [
                    (RecordScope::Host, 1),
                    (RecordScope::Public, 0),
                    (RecordScope::Lan { allow_local: true }, 1),
                    (RecordScope::Lan { allow_local: false }, 0),
                    (RecordScope::Host, 1),
                ] {
                    let summary = stats::read(context, range, scope).unwrap();
                    assert_eq!(summary["totals"]["plays"], count, "{range} {scope:?}");
                    assert_eq!(summary.to_string().contains(TITLE), count == 1);
                }
            }
        },
    );
}

#[test]
fn network_jobs_cannot_borrow_a_local_incarnation() {
    host_scenario(
        |_| panic!("no download expected"),
        |context| {
            let local = add_local();
            add_host_items(&[("network", 11)]).unwrap();
            let network = host_item("network").unwrap();
            let policy = CachePolicy::default();
            let effective = MediaSelection::for_output(&policy, &Default::default(), false, false);
            let mut forged = job(context, &network, "", &policy, &effective).unwrap();
            assert!(forged.media_source.is_bilibili());
            forged.item_id.clone_from(&local.id);
            forged
                .item_incarnation_id
                .clone_from(&local.item_incarnation_id);
            for command in [
                CacheRuntimeCommand::Submit {
                    job: forged.clone(),
                    priority: Default::default(),
                },
                CacheRuntimeCommand::Retry {
                    job: forged.clone(),
                    urgent: true,
                },
            ] {
                let error = execute_cache_runtime(command).unwrap_err();
                assert_eq!(error.kind, "missing_component");
                assert_eq!(error.message, "missing_component");
            }
            let sync = execute_cache_runtime(CacheRuntimeCommand::Sync {
                cache_root: context.cache_root.clone(),
                current_ids: vec![local.id.clone()],
                current_item_incarnations: HashMap::from([(
                    local.id.clone(),
                    local.item_incarnation_id.clone(),
                )]),
                retained_ids: vec![local.id.clone()],
                jobs: vec![forged],
                ordered_ids: vec![local.id.clone()],
                current_item_id: local.id.clone(),
            })
            .unwrap();
            assert_eq!(sync["generations"], json!({}));
            assert_eq!(sync["cache_attempt_tokens"], json!({}));
            assert_eq!(host_item(&local.id).unwrap(), local);
        },
    );
}

#[test]
fn yielding_network_song_and_late_events_do_not_copy_the_local_title_into_any_report() {
    host_scenario(
        |_| panic!("no download expected"),
        |context| {
            let local = add_local();
            add_host_items(&[("yielding", 11)]).unwrap();
            let other = host_item("yielding").unwrap();
            let reserve = with_app(|app| {
                // Replay the event emitted on both lanes by
                // a_third_current_song_replaces_the_download_that_is_played_later.
                let reserve = app
                    .reserve_runtime_attempt(&other.id, &other.item_incarnation_id)
                    .map_err(fixture_error)?;
                app.native_execute(AppStateRequest::ApplyCacheEvent {
                    schema_version: 1,
                    item_id: other.id.clone(),
                    cache_attempt_token: reserve.cache_attempt_token,
                    event: CacheEvent::Queued {
                        message: crate::cache_runtime::WAITING_FOR_PRIORITY.into(),
                    },
                    now: 4.,
                })?;
                let group = app
                    .reserve_runtime_attempt(&local.id, &local.item_incarnation_id)
                    .map_err(fixture_error)?;
                let apply = |app: &mut crate::AppState, event| {
                    app.native_execute(AppStateRequest::ApplyCacheEvent {
                        schema_version: 1,
                        item_id: local.id.clone(),
                        cache_attempt_token: group.cache_attempt_token,
                        event,
                        now: 5.,
                    })
                };
                apply(
                    app,
                    CacheEvent::Queued {
                        message: "PRIVATE-BOOKMARK".into(),
                    },
                )?;
                apply(
                    app,
                    CacheEvent::Started {
                        message: "PRIVATE-READ".into(),
                    },
                )?;
                apply(
                    app,
                    CacheEvent::Progress {
                        download: None,
                        progress: 1.,
                        message: Some("PRIVATE-PROBE".into()),
                    },
                )?;
                apply(
                    app,
                    CacheEvent::Failed {
                        message: "PRIVATE-WRITE".into(),
                    },
                )?;
                let late = apply(
                    app,
                    CacheEvent::Started {
                        message: "PRIVATE-LATE".into(),
                    },
                )
                .unwrap_err();
                assert_eq!(late.code, "cache_attempt_already_terminal");
                assert!(!late.message.contains("PRIVATE-"));
                app.settle_artifact_reservation(&group);
                for host in [false, true, false] {
                    let (_, frame) = app.native_sse_frame(host)?;
                    let state: Value =
                        serde_json::from_str(frame.strip_prefix("event: state\ndata: ").unwrap())
                            .unwrap();
                    assert_eq!(state["current_item"]["display_title"], TITLE);
                    assert_eq!(state["current_item"]["cache_message"], "");
                    assert_eq!(
                        state["current_item"]["local_video"]["detail"],
                        "backend_failure"
                    );
                    assert_eq!(state["playlist"][0]["cache_message"], "等待优先缓存");
                    assert!(!state["playlist"][0].to_string().contains("PRIVATE-"));
                    for marker in ["BOOKMARK", "READ", "PROBE", "WRITE", "LATE"] {
                        assert!(!frame.contains(&format!("PRIVATE-{marker}")));
                    }
                }
                Ok(reserve)
            })
            .unwrap();
            diagnostics_contain_no_source(context);
            with_app(|app| {
                app.native_execute(AppStateRequest::ApplyCacheEvent {
                    schema_version: 1,
                    item_id: other.id.clone(),
                    cache_attempt_token: reserve.cache_attempt_token,
                    event: CacheEvent::Cancelled {
                        message: String::new(),
                    },
                    now: 6.,
                })?;
                app.settle_artifact_reservation(&reserve);
                Ok(())
            })
            .unwrap();
        },
    );
}

#[test]
fn a_bad_local_between_two_downloads_never_opens_a_job_or_exports_an_os_error() {
    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = calls.clone();
    host_scenario(
        move |download| {
            seen.lock().unwrap().push(download.item_id.into());
            download_hook::Outcome::Ready
        },
        |context| {
            let root = context.directory.join("PRIVATE-ROOT");
            let folder = root.join("PRIVATE-SUB");
            fs::create_dir_all(&folder).unwrap();
            let file = folder.join("PRIVATE-FILENAME.mp4");
            fs::write(&file, b"untouched synthetic original").unwrap();
            let original = || {
                let meta = fs::metadata(&file).unwrap();
                (
                    fs::read(&file).unwrap(),
                    meta.permissions(),
                    meta.modified().unwrap(),
                    fs::read_dir(&root).unwrap().count(),
                    fs::read_dir(&folder).unwrap().count(),
                )
            };
            let before = original();
            add_host_items(&[("network-a", 1)]).unwrap();
            let local = add_local();
            publish(context, &local, true);
            add_host_items(&[("network-b", 2)]).unwrap();
            execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
            finish(context, &["network-a", "network-b"]);
            assert_eq!(
                host_item(&local.id).unwrap().cache_message,
                "backend_failure"
            );
            assert_eq!(
                retry(context, &local, "PRIVATE-COOKIE", true)
                    .unwrap_err()
                    .code,
                "missing_component"
            );
            assert!(supplement(context, &local, "PRIVATE-COOKIE", 3).is_err());
            assert_eq!(*calls.lock().unwrap(), ["network-a", "network-b"]);
            assert!(
                !context
                    .directory
                    .join("logs/native")
                    .join(format!("{}.log", local.id))
                    .exists()
            );
            let frame = with_app(|app| app.native_sse_frame(false)).unwrap().1;
            assert!(!frame.contains("PRIVATE-ROOT") && !frame.contains("PRIVATE-OS"));
            diagnostics_contain_no_source(context);
            clear(context).unwrap();
            assert_eq!(original(), before);
        },
    );
}

#[test]
fn a_ready_offline_local_and_unbuildable_ready_and_pending_jobs_do_not_stop_the_round() {
    host_scenario(
        |_| download_hook::Outcome::Ready,
        |context| {
            let local = add_local();
            publish(context, &local, false);
            let group = host_item(&local.id).unwrap().artifact_set_id;
            add_host_items(&[("no-cid-ready", 0), ("no-cid-pending", 0), ("last", 9)]).unwrap();
            publish(context, &host_item("no-cid-ready").unwrap(), false);
            execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
            finish(context, &["last"]);
            let live = host_item(&local.id).unwrap();
            assert_eq!(live.cache_status, "ready");
            assert_eq!(live.artifact_set_id, group);
            assert_eq!(host_item("no-cid-pending").unwrap().cache_status, "failed");
            assert!(
                !host_item("no-cid-ready")
                    .unwrap()
                    .cache_message
                    .contains("PRIVATE-")
            );
            diagnostics_contain_no_source(context);
            fs::remove_file(context.cache_root.join(live.video_relative_path)).unwrap();
            tick(context, &mut String::new(), &mut HashMap::new()).unwrap();
            assert_eq!(host_item(&local.id).unwrap().cache_status, "pending");
            assert_eq!(host_item("last").unwrap().cache_status, "ready");
        },
    );
}
