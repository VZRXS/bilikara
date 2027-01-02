// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::{AppStateRequest, CacheEvent};
use crate::cache_application::{CacheApplication, HostContract};
use std::sync::Barrier;

#[cfg(feature = "native-host")]
#[test]
fn native_forced_retry_retires_ready_media_before_workers_publish_progress() {
    let mut f = Fixture::new();
    f.add("a");
    f.run(Action::Reconcile).unwrap();
    let job = f.state.jobs["a"].spec.clone();
    f.flush();
    f.ready("a");
    assert_eq!(f.item("a").cache_status, "ready");
    let previous_selection = f.item("a").selected_audio_variant_id;
    retry_native_host_locked(&mut f.app, &mut f.state, job, true).unwrap();
    let item = f.item("a");
    assert_eq!(item.cache_status, "pending");
    assert!(item.video_media_url.is_empty());
    assert!(item.artifact_set_id.is_empty());
    assert_eq!(item.selected_audio_variant_id, previous_selection);
    assert!(!f.state.jobs["a"].reservation.refresh);
    f.flush();
    assert_eq!(f.item("a").cache_status, "queued");
}

#[cfg(feature = "native-host")]
#[test]
fn native_forced_retry_preempts_primary_and_survives_window_reordering() {
    let mut f = Fixture::new();
    f.add("a");
    f.add("b");
    f.add("c");
    f.run(Action::Reconcile).unwrap();
    let original = f.activate("a");
    let job = f.state.jobs["b"].spec.clone();
    retry_native_host_locked(&mut f.app, &mut f.state, job, true).unwrap();
    assert!(f.state.active["a"].cancel.load(Ordering::Acquire));
    assert!(f.state.jobs["a"].generation > original.generation);
    assert_eq!(
        f.state
            .normal_queue
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["b", "a", "c"]
    );
    CacheRuntime::reorder_locked(&mut f.state, &["a".into(), "b".into(), "c".into()]);
    assert_eq!(f.state.normal_queue.front().map(String::as_str), Some("b"));
    CacheRuntime::cancel_item_locked(&mut f.state, "b", "left cache window");
    assert!(f.state.manual_front.is_none());
}

#[cfg(feature = "native-host")]
#[test]
fn native_nonforced_retry_joins_tail_and_current_forced_retry_is_urgent() {
    let mut f = Fixture::new();
    f.add("a");
    f.add("b");
    f.add("c");
    f.run(Action::Reconcile).unwrap();
    f.activate("b");
    let job = f.state.jobs["c"].spec.clone();
    retry_native_host_locked(&mut f.app, &mut f.state, job, false).unwrap();
    assert_eq!(f.state.normal_queue.back().map(String::as_str), Some("c"));
    let job = f.state.jobs["a"].spec.clone();
    retry_native_host_locked(&mut f.app, &mut f.state, job, true).unwrap();
    assert!(!f.state.active["b"].cancel.load(Ordering::Acquire));
    assert_eq!(f.state.urgent_queue.front().map(String::as_str), Some("a"));
}

#[test]
fn downkyi_captures_preferences_and_urgent_external_handoff_without_double_reservation() {
    let mut f = Fixture::new();
    f.facts.hevc_supported = Some(false);
    f.facts.avc_quality_cap = "480P 清晰".into();
    f.run(Action::Reconcile).unwrap(); // report capability before caching these items
    let current = f.add("a");
    f.add("b");
    f.ready("a");
    f.run(Action::Reconcile).unwrap();
    f.activate("b");
    let external = f
        .app
        .reserve_runtime_attempt("a", &current.item_incarnation_id)
        .unwrap();
    f.facts.external_attempts.push(ExternalAttempt {
        item_id: "a".into(),
        cache_attempt_token: external.cache_attempt_token,
        retry_open: true,
        primary: false,
        urgent: true,
    });
    f.orchestration.aria2 = Some(aria2::Executable {
        path: f.facts.cache_root.join("aria2c"),
        version: "1.37.0".into(),
        connections: 16,
    });
    f.facts.download_source = "downkyi".into();
    f.facts.cookie = "SESSDATA=fixture; bili_jct=fixture".into();
    let result = f
        .run(Action::Retry {
            item_id: current.id.clone(),
            incarnation: current.item_incarnation_id.clone(),
            force: true,
        })
        .unwrap();
    assert_eq!(result["external_retries"][0]["handoff"], true);
    f.run(Action::Reconcile).unwrap();
    assert!(!f.state.jobs.contains_key("a"));
    f.app.settle_artifact_reservation(&external);
    f.facts.external_attempts.clear();
    f.run(Action::Wake).unwrap();
    let captured = f.state.jobs["a"].clone();
    assert!(matches!(
        captured.spec.executor,
        Executor::Downkyi {
            force_avc: true,
            ..
        }
    ));
    assert_eq!(captured.spec.executor.attempts(), 10);
    assert_eq!(captured.spec.avc_quality_cap, "480P 清晰");
    assert_eq!(captured.spec.cookie, f.facts.cookie);
    assert!(matches!(
        f.state.queued_priorities["a"],
        CacheJobPriority::Urgent
    ));
    assert!(!f.state.active["b"].cancel.load(Ordering::Acquire));
    f.facts.cookie.clear();
    f.facts.download_source = "bbdown".into();
    f.run(Action::Reconcile).unwrap();
    assert_eq!(
        f.state.jobs["a"].cache_attempt_token,
        captured.cache_attempt_token
    );
    assert_eq!(f.state.jobs["a"].spec.cookie, captured.spec.cookie);
    assert_eq!(f.state.jobs["a"].spec.executor.source(), "downkyi");
}

#[test]
fn downkyi_keeps_video_cid_separate_from_ordered_audio_pages() {
    let mut f = Fixture::new();
    let mut item = f.add("a");
    item.selected_pages = vec![3, 1];
    item.selected_cids = vec![33, 11];
    item.selected_parts = vec!["instrumental".into(), "original".into()];
    item.available_pages = vec![1, 2, 3];
    item.available_cids = vec![111, 22, 333];
    item.video_page = 2;
    f.facts.download_source = "downkyi".into();
    let job = default_job(&item, &f.facts).unwrap();
    assert_eq!(
        job.pages
            .iter()
            .map(|p| (p.page, p.cid))
            .collect::<Vec<_>>(),
        vec![(3, 33), (1, 11)]
    );
    let tracks = track_specs(&job).unwrap();
    assert_eq!(
        tracks
            .iter()
            .map(|t| (t.page.page, t.page.cid))
            .collect::<Vec<_>>(),
        vec![(2, 22), (3, 33), (1, 11)]
    );
    item.available_cids.clear();
    assert!(default_job(&item, &f.facts).is_err());
}

#[test]
fn failed_bbdown_replacement_cancels_the_superseded_executor() {
    let mut f = Fixture::new();
    let item = f.add("a");
    f.run(Action::Reconcile).unwrap();
    f.flush();
    let active = f.activate("a");
    f.facts.download_source = "bbdown".into();
    f.facts.cookie = "SESSDATA=fixture; bili_jct=fixture".into();
    f.run(Action::Retry {
        item_id: item.id,
        incarnation: item.item_incarnation_id,
        force: true,
    })
    .unwrap();
    assert!(f.state.active["a"].cancel.load(Ordering::Acquire));
    assert!(!f.state.jobs.contains_key("a"));
    assert_ne!(
        f.state.terminal_events["a"].cache_attempt_token,
        active.cache_attempt_token
    );
    f.flush();
    assert_eq!(f.item("a").cache_status, "failed");
}

#[test]
fn explicit_external_to_bbdown_handoff_retains_urgent_intent_until_drain() {
    let mut f = Fixture::new();
    let current = f.add("a");
    f.add("b");
    f.ready("a");
    f.run(Action::Reconcile).unwrap();
    f.activate("b");
    let external = f
        .app
        .reserve_runtime_attempt("a", &current.item_incarnation_id)
        .unwrap();
    f.facts.external_attempts.push(ExternalAttempt {
        item_id: "a".into(),
        cache_attempt_token: external.cache_attempt_token,
        retry_open: true,
        primary: false,
        urgent: true,
    });
    f.orchestration.bbdown = Some(bbdown::Executable::fixture(
        f.facts.cache_root.join("BBDown"),
    ));
    f.facts.download_source = "bbdown".into();
    f.facts.cookie = "SESSDATA=fixture; bili_jct=fixture".into();
    let result = f
        .run(Action::Retry {
            item_id: current.id,
            incarnation: current.item_incarnation_id,
            force: true,
        })
        .unwrap();
    assert_eq!(result["external_retries"][0]["handoff"], true);
    assert!(!f.state.jobs.contains_key("a"));
    f.run(Action::Reconcile).unwrap();
    assert!(!f.state.jobs.contains_key("a"));
    assert!(!f.state.active["b"].cancel.load(Ordering::Acquire));
    f.app.settle_artifact_reservation(&external);
    f.facts.external_attempts.clear();
    f.run(Action::Wake).unwrap();
    assert_eq!(f.state.jobs["a"].spec.executor.source(), "bbdown");
    assert!(matches!(
        f.state.queued_priorities["a"],
        CacheJobPriority::Urgent
    ));
    assert!(!f.state.active["b"].cancel.load(Ordering::Acquire));
}

#[test]
fn bbdown_default_admission_captures_source_cookie_and_codec_until_replacement() {
    let mut f = Fixture::new();
    let item = f.add("bbdown");
    f.orchestration.owner = f.owner.clone();
    f.orchestration.bbdown = Some(bbdown::Executable::fixture(
        f.facts.cache_root.join("BBDown"),
    ));
    f.facts.download_source = "bbdown".into();
    f.facts.cookie = "SESSDATA=fixture; bili_jct=fixture".into();
    f.run(Action::Reconcile).unwrap();
    let first = f.state.jobs[&item.id].clone();
    assert!(matches!(
        first.spec.executor,
        Executor::Bbdown {
            force_avc: false,
            ..
        }
    ));
    assert_eq!(first.spec.cookie, f.facts.cookie);
    assert_eq!(first.spec.executor.attempts(), 1);
    f.facts.download_source = "native".into();
    f.facts.cookie.clear();
    f.run(Action::Reconcile).unwrap();
    assert_eq!(
        f.state.jobs[&item.id].cache_attempt_token,
        first.cache_attempt_token
    );
    assert_eq!(f.state.jobs[&item.id].spec.executor.source(), "bbdown");
    assert_eq!(f.state.jobs[&item.id].spec.cookie, first.spec.cookie);
    f.run(Action::Retry {
        item_id: item.id.clone(),
        incarnation: item.item_incarnation_id,
        force: true,
    })
    .unwrap();
    assert_eq!(f.state.jobs[&item.id].spec.executor.source(), "native");
    assert_ne!(
        f.state.jobs[&item.id].cache_attempt_token,
        first.cache_attempt_token
    );
}

#[test]
fn unavailable_bbdown_cannot_settle_captured_native_and_failure_is_not_retried() {
    let mut f = Fixture::new();
    let old = f.add("native");
    f.run(Action::Reconcile).unwrap();
    let token = f.state.jobs[&old.id].cache_attempt_token;
    let new = f.add("unavailable");
    f.facts.download_source = "bbdown".into();
    f.facts.cookie = "SESSDATA=fixture; bili_jct=fixture".into();
    f.run(Action::Reconcile).unwrap();
    f.flush();
    assert_eq!(f.state.jobs[&old.id].cache_attempt_token, token);
    assert_eq!(f.state.jobs[&old.id].spec.executor.source(), "native");
    assert_eq!(f.item(&new.id).cache_status, "failed");
    assert!(f.item(&new.id).cache_message.contains("BBDown unavailable"));
    let sequence = f.state.next_generation;
    f.run(Action::Reconcile).unwrap();
    assert_eq!(f.state.next_generation, sequence);
}

struct Fixture {
    app: AppState,
    state: RuntimeState,
    orchestration: Orchestration,
    application: CacheApplication,
    facts: Facts,
    owner: String,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "bilikara-orchestration-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut app = AppState::default();
        let state = serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0})).unwrap();
        assert!(
            app.execute(AppStateRequest::Initialize {
                schema_version: 1,
                state: Box::new(state)
            })
            .error()
            .is_none()
        );
        let owner = app.open_artifact_lifetime(&root).unwrap();
        // apply() receives the same canonical root as the production adapter.
        // macOS temp aliases and Windows extended paths otherwise fail admission.
        let root = root.canonicalize().unwrap();
        Self {
            app,
            state: RuntimeState::default(),
            orchestration: Orchestration::default(),
            application: CacheApplication::default(),
            owner,
            facts: Facts {
                cache_root: root.clone(),
                log_dir: root.join("logs"),
                max_cache_items: 3,
                download_source: "native".into(),
                video_quality: "1080P 高清".into(),
                audio_hires: true,
                hevc_supported: None,
                avc_quality_cap: String::new(),
                cookie: String::new(),
                user_agent: "fixture".into(),
                referer: "https://example.test/".into(),
                external_attempts: vec![],
            },
        }
    }
    fn add(&mut self, id: &str) -> PlaylistItem {
        self.add_with_cid(id, 2)
    }
    fn add_with_cid(&mut self, id: &str, cid: u64) -> PlaylistItem {
        let item = serde_json::from_value(json!({"id":id,"original_url":"https://example.test/","resolved_url":"https://example.test/","bvid":"BV1234567890","aid":1,"cid":cid,"page":1,"title":id,"part_title":"P1","display_title":id,"cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[cid],"selected_durations":[120],"selected_parts":["P1"],"available_pages":[1],"available_cids":[cid],"available_durations":[120],"available_parts":["P1"]})).unwrap();
        assert!(
            self.app
                .execute(AppStateRequest::AddItem {
                    requester_user_id: None,

                    schema_version: 1,
                    item,
                    position: "tail".into(),
                    requester_name: "Alice".into(),
                    reset_av_delay: false,
                    allow_repeat: true,
                    now: 2.0
                })
                .error()
                .is_none()
        );
        self.item(id)
    }
    fn item(&self, id: &str) -> PlaylistItem {
        self.app
            .cache_items()
            .unwrap()
            .into_iter()
            .find(|i| i.id == id)
            .unwrap()
    }
    fn run(&mut self, action: Action) -> Result<Value, CacheRuntimeError> {
        let reuse = Reuse::inspect(
            &self.app.cache_items().unwrap(),
            &self.state.completed.values().cloned().collect::<Vec<_>>(),
            &self.facts,
        );
        self.orchestration.apply(
            &mut self.state,
            &mut self.app,
            &self.owner,
            &self.facts,
            action,
            &reuse,
        )
    }
    fn flush(&mut self) {
        let events = self.state.events.drain(..).collect();
        let effects = self.application.apply(
            &mut self.app,
            events,
            HostContract::Default {
                max_cache_items: self.facts.max_cache_items,
            },
            4.0,
        );
        assert!(effects.errors.is_empty(), "{:?}", effects.errors);
    }
    fn ready(&mut self, id: &str) -> CacheAttemptReservation {
        let item = self.item(id);
        let r = self
            .app
            .reserve_runtime_attempt(id, &item.item_incarnation_id)
            .unwrap();
        let complete = self.facts.cache_root.join(format!(
            ".staging/attempt-{}/complete",
            r.cache_attempt_token
        ));
        fs::create_dir_all(&complete).unwrap();
        fs::write(complete.join("video.mp4"), b"synthetic video").unwrap();
        fs::write(complete.join("audio.m4a"), b"synthetic audio").unwrap();
        assert!(
            self.app
                .publish_external_artifact(r.cache_attempt_token)
                .unwrap()
        );
        let dir = &r.artifact_relative_directory;
        let event = serde_json::from_value(json!({"kind":"ready","message":"ready","video_relative_path":format!("{dir}/video.mp4"),"video_media_url":format!("/media/{dir}/video.mp4"),"audio_variants":[{"id":"p1","label":"P1","page":1,"audio_url":format!("/media/{dir}/audio.m4a")}],"selected_audio_variant_id":"p1","item_incarnation_id":r.item_incarnation_id,"artifact_set_id":r.artifact_set_id,"artifact_relative_directory":dir})).unwrap();
        assert!(
            self.app
                .execute(AppStateRequest::ApplyCacheEvent {
                    schema_version: 1,
                    item_id: id.into(),
                    cache_attempt_token: r.cache_attempt_token,
                    event,
                    now: 3.0
                })
                .error()
                .is_none()
        );
        r
    }
    fn activate(&mut self, id: &str) -> QueuedJob {
        let job = self.state.jobs[id].clone();
        remove_queued_locked(&mut self.state, id);
        self.state.primary_active_item_id = Some(id.into());
        self.state.active.insert(
            id.into(),
            ActiveJob {
                generation: job.generation,
                cache_attempt_token: job.cache_attempt_token,
                reservation: job.reservation.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
                urgent: false,
            },
        );
        job
    }
    fn collect(&mut self) -> usize {
        let jobs = self.app.prepare_artifact_collection();
        let count = jobs.len();
        for job in jobs {
            let ok = job.delete().is_ok();
            assert!(ok);
            self.app.finish_artifact_collection(&job, ok);
        }
        count
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.facts.cache_root);
    }
}

#[test]
fn constructs_selected_pages_cids_labels_variants_and_effective_policy() {
    let mut f = Fixture::new();
    let mut item = f.add("song");
    item.selected_pages = vec![2, 1, 2];
    item.selected_cids = vec![22];
    item.selected_parts = vec![" 伴奏 ".into()];
    item.available_pages = vec![1, 2];
    item.available_cids = vec![11, 222];
    item.selected_durations = vec![-1];
    item.available_durations = vec![10, 20];
    item.video_page = 99;
    item.selected_audio_variant_id = "accompaniment".into();
    item.audio_variants = vec![serde_json::from_value(json!({"id":"accompaniment","label":"伴奏","page":2,"audio_url":"/media/artifacts/a/b/audio.m4a"})).unwrap()];
    f.facts.hevc_supported = Some(false);
    f.facts.avc_quality_cap = "480P 清晰".into();
    let job = default_job(&item, &f.facts).unwrap();
    assert_eq!(
        job.pages
            .iter()
            .map(|p| (p.page, p.cid))
            .collect::<Vec<_>>(),
        vec![(2, 22), (1, 11)]
    );
    assert_eq!(job.video_page, 2);
    assert_eq!(job.pages[0].label, "伴奏");
    assert_eq!(job.pages[1].label, "P1");
    assert_eq!(job.pages[0].duration_seconds, Some(20.0));
    assert_eq!(job.avc_quality_cap, "480P 清晰");
    assert!(job.audio_hires);
    assert_eq!(job.selected_audio_variant_id, "accompaniment");
    assert_eq!(job.existing_audio_variants[0].page, 2);
    item.selected_cids.clear();
    item.available_cids.clear();
    item.cid = 0;
    assert_eq!(
        default_job(&item, &f.facts).unwrap_err().kind,
        "invalid_request"
    );
}

#[test]
fn window_retains_three_ready_items_and_progress_sync_reserves_nothing() {
    let mut f = Fixture::new();
    f.facts.max_cache_items = 1;
    for id in ["a", "b", "c", "d", "e"] {
        f.add(id);
        if id != "a" {
            f.ready(id);
        }
    }
    let first = f.run(Action::Reconcile).unwrap();
    assert_eq!(first["desired_ids"], json!(["a"]));
    assert_eq!(first["ordered_ids"], json!(["a"]));
    assert_eq!(f.state.jobs.len(), 1);
    let token = f.state.jobs["a"].cache_attempt_token;
    f.flush();
    assert_eq!(f.item("b").cache_status, "ready");
    assert_eq!(f.item("d").cache_status, "ready");
    assert_eq!(f.item("e").cache_status, "pending");
    assert!(
        f.app
            .execute(AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id: "a".into(),
                cache_attempt_token: token,
                event: CacheEvent::Progress {
                    download: None,
                    message: Some("progress".into()),
                    progress: 25.0
                },
                now: 5.0
            })
            .error()
            .is_none()
    );
    let sequence = f.state.next_event_sequence;
    for _ in 0..3 {
        f.run(Action::Reconcile).unwrap();
    }
    assert_eq!(f.state.next_event_sequence, sequence);
    assert_eq!(f.state.jobs["a"].cache_attempt_token, token);
    assert_eq!(f.collect(), 1);
}

#[test]
fn failed_stays_failed_until_retry_and_stale_retry_cannot_replace_incarnation() {
    let mut f = Fixture::new();
    let item = f.add("a");
    f.run(Action::Reconcile).unwrap();
    f.flush();
    let job = f.activate("a");
    settle_job_locked(
        &mut f.state,
        &job,
        JobOutcome::Failed(CacheRuntimeError::new("fixture", "failed")),
    );
    f.run(Action::Wake).unwrap();
    assert!(f.state.jobs.is_empty());
    f.flush();
    f.run(Action::Reconcile).unwrap();
    assert!(f.state.jobs.is_empty());
    f.run(Action::Retry {
        item_id: "a".into(),
        incarnation: item.item_incarnation_id.clone(),
        force: false,
    })
    .unwrap();
    let new = f.state.jobs["a"].cache_attempt_token;
    assert!(new > job.cache_attempt_token);
    f.app.execute(AppStateRequest::RemoveItem {
        reset_av_delay: false,
        expected_queue_version: None,
        schema_version: 1,
        item_id: "a".into(),
        now: 6.0,
    });
    let next = f.add("a");
    assert_eq!(
        f.run(Action::Retry {
            item_id: "a".into(),
            incarnation: item.item_incarnation_id,
            force: true
        })
        .unwrap_err()
        .kind,
        "item_incarnation_mismatch"
    );
    assert_eq!(f.state.jobs["a"].cache_attempt_token, new);
    f.run(Action::Reconcile).unwrap();
    assert_eq!(
        f.state.jobs["a"].reservation.item_incarnation_id,
        next.item_incarnation_id
    );
}

// A failed A stays out of the order; an explicit (non-forced) retry of A puts
// it back into this round's plan, so A is ordered first and the running B
// yields once, as before the blocked filter existed.
#[test]
fn an_explicit_retry_orders_the_failed_item_in_the_same_round() {
    let mut f = Fixture::new();
    let a = f.add("a");
    f.add("b");
    f.add("c");
    f.run(Action::Reconcile).unwrap();
    f.flush();
    let failed = f.activate("a");
    settle_job_locked(
        &mut f.state,
        &failed,
        JobOutcome::Failed(CacheRuntimeError::new("fixture", "failed")),
    );
    f.run(Action::Wake).unwrap();
    f.flush();
    f.run(Action::Reconcile).unwrap();
    assert!(!f.state.jobs.contains_key("a"));
    let running = f.activate("b");
    f.run(Action::Reconcile).unwrap();
    assert!(
        !f.state.active["b"].cancel.load(Ordering::Acquire),
        "a failed A must not preempt B"
    );
    f.run(Action::Retry {
        item_id: "a".into(),
        incarnation: a.item_incarnation_id.clone(),
        force: false,
    })
    .unwrap();
    assert_eq!(f.state.normal_queue.front().map(String::as_str), Some("a"));
    assert!(
        f.state.active["b"].cancel.load(Ordering::Acquire),
        "B yields to the retried A in the same round"
    );
    assert!(f.state.jobs["b"].generation > running.generation);
}

// A forced retry of the failed current item A runs on the urgent worker;
// the running B on the primary worker must not be cancelled for it, in this
// round or the next, and C stays queued behind B.
#[test]
fn a_forced_retry_of_the_failed_current_item_does_not_cancel_the_running_download() {
    let mut f = Fixture::new();
    let a = f.add("a");
    f.add("b");
    f.add("c");
    f.run(Action::Reconcile).unwrap();
    f.flush();
    let failed = f.activate("a");
    settle_job_locked(
        &mut f.state,
        &failed,
        JobOutcome::Failed(CacheRuntimeError::new("fixture", "failed")),
    );
    f.run(Action::Wake).unwrap();
    f.flush();
    f.run(Action::Reconcile).unwrap();
    let running = f.activate("b");
    f.run(Action::Retry {
        item_id: "a".into(),
        incarnation: a.item_incarnation_id.clone(),
        force: true,
    })
    .unwrap();
    for _ in 0..2 {
        assert!(
            f.state.urgent_queue.iter().any(|id| id == "a"),
            "A runs on the urgent worker"
        );
        assert!(
            !f.state.active["b"].cancel.load(Ordering::Acquire),
            "B was cancelled for an urgent retry"
        );
        assert_eq!(f.state.active["b"].generation, running.generation);
        assert_eq!(
            f.state.active["b"].cache_attempt_token,
            running.cache_attempt_token
        );
        assert!(f.state.normal_queue.iter().any(|id| id == "c"));
        f.run(Action::Reconcile).unwrap();
    }
}

#[test]
fn future_preferences_capability_replacement_and_external_handoff_are_distinct() {
    let mut f = Fixture::new();
    f.add("a");
    f.add("b");
    let external = f
        .app
        .reserve_runtime_attempt("a", &f.item("a").item_incarnation_id)
        .unwrap();
    f.facts.external_attempts.push(ExternalAttempt {
        item_id: "a".into(),
        cache_attempt_token: external.cache_attempt_token,
        retry_open: true,
        primary: true,
        urgent: false,
    });
    f.run(Action::Reconcile).unwrap();
    assert!(!f.state.jobs.contains_key("a"));
    let b = f.state.jobs["b"].clone();
    f.facts.video_quality = "720P 高清".into();
    f.facts.audio_hires = false;
    f.run(Action::Reconcile).unwrap();
    assert_eq!(f.state.jobs["b"].cache_attempt_token, b.cache_attempt_token);
    f.facts.hevc_supported = Some(false);
    f.facts.avc_quality_cap = "480P 清晰".into();
    let effect = f.run(Action::Reconcile).unwrap();
    assert_eq!(
        effect["external_retries"],
        json!([{"item_id":"a","cache_attempt_token":external.cache_attempt_token}])
    );
    assert!(!f.state.jobs.contains_key("a"));
    assert!(f.state.jobs["b"].cache_attempt_token > b.cache_attempt_token);
    assert_eq!(f.state.jobs["b"].spec.avc_quality_cap, "480P 清晰");
    assert!(!f.state.jobs["b"].spec.audio_hires);
    f.facts.external_attempts[0].retry_open = false;
    f.facts.avc_quality_cap = "360P 流畅".into();
    assert!(
        f.run(Action::Reconcile).unwrap()["external_retries"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!f.state.jobs.contains_key("a"));
    f.app.settle_artifact_reservation(&external);
    f.facts.external_attempts.clear();
    f.run(Action::Reconcile).unwrap();
    assert_eq!(f.state.jobs["a"].spec.avc_quality_cap, "360P 流畅");
    let a = f.activate("a");
    f.facts.download_source = "downkyi".into();
    f.run(Action::Reconcile).unwrap();
    assert!(!f.state.active["a"].cancel.load(Ordering::Acquire));
    assert_eq!(f.state.jobs["a"].cache_attempt_token, a.cache_attempt_token);
    f.facts.max_cache_items = 0;
    f.run(Action::Reconcile).unwrap();
    assert!(f.state.active["a"].cancel.load(Ordering::Acquire));
}

#[test]
fn refresh_urgent_retry_and_clear_preserve_reader_and_program_protections() {
    let mut f = Fixture::new();
    let current = f.add("a");
    f.add("b");
    let r = f.ready("a");
    let snapshot = f
        .app
        .execute(AppStateRequest::Snapshot { schema_version: 1 });
    let generation = snapshot.snapshot().unwrap().playback_generation;
    assert!(
        f.app
            .claim_artifact_program(
                "host",
                generation,
                &r.item_incarnation_id,
                &r.artifact_set_id,
                false
            )
            .unwrap()
    );
    let handle = f
        .app
        .acquire_artifact_reader(&format!("{}/video.mp4", r.artifact_relative_directory))
        .unwrap()
        .unwrap();
    f.run(Action::Reconcile).unwrap();
    let b = f.activate("b");
    f.run(Action::Retry {
        item_id: "a".into(),
        incarnation: current.item_incarnation_id,
        force: true,
    })
    .unwrap();
    assert!(matches!(
        f.state.queued_priorities["a"],
        CacheJobPriority::Urgent
    ));
    assert!(!f.state.active["b"].cancel.load(Ordering::Acquire));
    assert!(f.state.jobs["a"].reservation.refresh);
    assert_eq!(f.item("a").artifact_set_id, r.artifact_set_id);
    assert_eq!(f.collect(), 0);
    f.flush();
    f.run(Action::Clear).unwrap();
    let effects = f.application.apply(
        &mut f.app,
        f.state.events.drain(..).collect(),
        HostContract::Default { max_cache_items: 3 },
        5.0,
    );
    assert_eq!(
        effects
            .errors
            .iter()
            .map(|e| e.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["cache_attempt_superseded"]
    );
    assert_eq!(f.item("a").cache_status, "pending");
    assert_eq!(f.collect(), 0);
    settle_job_locked(&mut f.state, &b, JobOutcome::Cancelled);
    f.run(Action::Wake).unwrap();
    assert!(f.state.jobs.is_empty());
    assert!(f.app.release_artifact_reader(&handle));
    assert_eq!(f.collect(), 0);
    assert!(
        f.app
            .claim_artifact_program(
                "host",
                generation,
                &r.item_incarnation_id,
                &r.artifact_set_id,
                true
            )
            .unwrap()
    );
    assert_eq!(f.collect(), 1);
}

#[test]
fn local_window_slot_is_never_a_network_job_or_a_retry_handoff() {
    use crate::app_state::local_source::fixture as local;
    let mut f = Fixture::new();
    let online = f.add("before");
    let song = local::item(local::FILE);
    let id = song.id.clone();
    assert!(
        f.app
            .execute(AppStateRequest::AddItem {
                schema_version: 1,
                item: song,
                position: "tail".into(),
                requester_user_id: None,
                requester_name: "Alice".into(),
                reset_av_delay: false,
                allow_repeat: false,
                now: 2.,
            })
            .error()
            .is_none()
    );
    f.add("after");
    let live = f.item(&id);
    let mut forged = default_job(&online, &f.facts).unwrap();
    forged.item_id.clone_from(&id);
    forged
        .item_incarnation_id
        .clone_from(&live.item_incarnation_id);
    assert!(local_target(&f.app, &forged));
    #[cfg(feature = "native-host")]
    assert_eq!(
        retry_native_host_locked(&mut f.app, &mut f.state, forged.clone(), true)
            .unwrap_err()
            .kind,
        "missing_component"
    );
    forged.media_source.clone_from(&live.media_source);
    forged.display_title = local::TITLE.into();
    assert_eq!(
        validate_job_fields(&forged).unwrap_err().kind,
        "missing_component"
    );
    assert!(!existing_artifacts_ready(&forged));
    for source in ["native", "bbdown", "downkyi"] {
        f.facts.download_source = source.into();
        let err = default_job(&live, &f.facts).unwrap_err();
        assert_eq!(err.kind, "missing_component");
        assert_eq!(err.message, err.kind);
    }
    f.facts.download_source = "native".into();
    f.run(Action::Reconcile).unwrap();
    f.flush();
    assert!(f.state.jobs.contains_key("before"));
    assert!(f.state.jobs.contains_key("after"));
    assert_eq!(f.state.jobs.len(), 2);
    assert_eq!(f.item(&id).cache_status, "pending");
    for force in [false, true] {
        let err = f
            .run(Action::Retry {
                item_id: id.clone(),
                incarnation: live.item_incarnation_id.clone(),
                force,
            })
            .unwrap_err();
        assert_eq!(err.kind, "missing_component");
        assert_eq!(err.message, err.kind);
    }
    f.run(Action::Wake).unwrap();
    assert!(!f.state.jobs.contains_key(&id));
    assert!(
        f.state
            .events
            .iter()
            .all(|e| e.item_id != id && !e.payload.to_string().contains("PRIVATE-"))
    );
}

#[test]
fn malformed_item_fails_once_and_does_not_poison_the_other_jobs() {
    let mut f = Fixture::new();
    f.add_with_cid("bad", 0);
    f.add("good");
    f.run(Action::Reconcile).unwrap();
    assert!(!f.state.jobs.contains_key("bad"));
    assert!(f.state.jobs.contains_key("good"));
    let sequence = f.state.next_event_sequence;
    f.run(Action::Reconcile).unwrap();
    assert_eq!(f.state.next_event_sequence, sequence);
    f.flush();
    assert_eq!(f.item("bad").cache_status, "failed");
}

#[test]
fn captured_reuse_cannot_override_replacement_and_stop_wins_late_admission() {
    let mut f = Fixture::new();
    f.add("a");
    f.ready("a");
    let reuse = Reuse::inspect(&f.app.cache_items().unwrap(), &[], &f.facts);
    let thread = thread::spawn(move || {
        f.app.execute(AppStateRequest::RemoveItem {
            reset_av_delay: false,
            expected_queue_version: None,
            schema_version: 1,
            item_id: "a".into(),
            now: 6.0,
        });
        f.add("a");
        f.run(Action::Stop).unwrap();
        f
    });
    // Join preserves capture -> replacement/stop -> late admission ordering,
    // and propagates a worker panic instead of stranding a barrier participant.
    let mut f = thread.join().unwrap();
    let Fixture {
        app,
        state,
        orchestration,
        facts,
        owner,
        ..
    } = &mut f;
    assert_eq!(
        orchestration
            .apply(state, app, owner, facts, Action::Reconcile, &reuse)
            .unwrap_err()
            .kind,
        "stopped"
    );
    assert!(state.jobs.is_empty());
}

#[test]
fn a_song_that_finishes_while_the_files_are_read_is_not_loaded_again() {
    // The download ends after the look at the files and before the decision:
    // AppState knows it already, or so far only the worker does. The song is
    // within the window, or behind it, where a finished one is kept.
    for told in [true, false] {
        for window in [3, 1] {
            let mut f = Fixture::new();
            f.add("a");
            f.add("b");
            f.ready("a");
            f.facts.max_cache_items = 2;
            f.run(Action::Reconcile).unwrap();
            f.flush();
            let job = f.activate("b");
            let early = Reuse::inspect(&f.app.cache_items().unwrap(), &[], &f.facts);
            let r = &job.reservation;
            let dir = &r.artifact_relative_directory;
            let folder = f.facts.cache_root.join(format!(
                ".staging/attempt-{}/complete",
                r.cache_attempt_token
            ));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("video.mp4"), b"synthetic video").unwrap();
            fs::write(folder.join("audio.m4a"), b"synthetic audio").unwrap();
            assert!(
                f.app
                    .publish_external_artifact(r.cache_attempt_token)
                    .unwrap()
            );
            let result = CacheReadyResult {
                video_relative_path: format!("{dir}/video.mp4"),
                video_media_url: format!("/media/{dir}/video.mp4"),
                audio_variants: vec![ReadyAudioVariant {
                    id: "p1".into(),
                    label: "P1".into(),
                    page: 1,
                    audio_url: format!("/media/{dir}/audio.m4a"),
                }],
                selected_audio_variant_id: "p1".into(),
                item_incarnation_id: r.item_incarnation_id.clone(),
                artifact_set_id: r.artifact_set_id.clone(),
                artifact_relative_directory: dir.clone(),
            };
            settle_job_locked(&mut f.state, &job, JobOutcome::Ready(result));
            if told {
                f.flush();
            }
            assert_eq!(f.item("b").cache_status == "ready", told);
            f.facts.max_cache_items = window;
            f.orchestration
                .apply(
                    &mut f.state,
                    &mut f.app,
                    &f.owner,
                    &f.facts,
                    Action::Wake,
                    &early,
                )
                .unwrap();
            let case = format!("told {told}, window {window}");
            assert!(f.state.jobs.is_empty(), "{case}");
            f.flush();
            assert_eq!(f.item("b").cache_status, "ready", "{case}");
            assert_eq!(f.item("b").artifact_set_id, r.artifact_set_id, "{case}");
            // The next look finds the files, or that they are gone.
            f.facts.max_cache_items = 3;
            f.run(Action::Reconcile).unwrap();
            assert!(f.state.jobs.is_empty(), "{case}");
            fs::remove_file(f.facts.cache_root.join(format!("{dir}/video.mp4"))).unwrap();
            f.run(Action::Reconcile).unwrap();
            assert!(f.state.jobs.contains_key("b"), "{case}");
        }
    }
}

#[test]
fn preemption_replaces_once_and_late_settlement_cannot_remove_replacement() {
    let mut f = Fixture::new();
    f.add("a");
    f.add("b");
    f.run(Action::Reconcile).unwrap();
    f.flush();
    let old = f.activate("b");
    f.run(Action::Reconcile).unwrap();
    let replacement = f.state.jobs["b"].clone();
    assert!(replacement.cache_attempt_token > old.cache_attempt_token);
    assert!(f.state.active["b"].cancel.load(Ordering::Acquire));
    let sequence = f.state.next_event_sequence;
    f.run(Action::Reconcile).unwrap();
    assert_eq!(f.state.next_event_sequence, sequence);
    settle_job_locked(&mut f.state, &old, JobOutcome::Cancelled);
    assert_eq!(
        f.state.jobs["b"].cache_attempt_token,
        replacement.cache_attempt_token
    );
    assert_eq!(
        f.state
            .normal_queue
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["a", "b"]
    );
    let effects = f.application.apply(
        &mut f.app,
        f.state.events.drain(..).collect(),
        HostContract::Default { max_cache_items: 3 },
        5.0,
    );
    assert!(effects.errors.is_empty());
    assert!(
        f.app
            .cache_runtime_item("b", replacement.cache_attempt_token)
            .is_ok()
    );
}

#[test]
fn source_handoff_waits_without_holding_appstate_or_worker_lock() {
    let mut f = Fixture::new();
    f.add("a");
    f.run(Action::Reconcile).unwrap();
    let job = f.activate("a");
    let runtime = Arc::new(CacheRuntime::new_without_workers(Arc::new(|_, _| {
        panic!("unexpected reservation")
    })));
    *lock_state(&runtime.shared) = std::mem::take(&mut f.state);
    let gate = Arc::new(Barrier::new(2));
    let parked = gate.clone();
    let actor = runtime.clone();
    let worker = thread::spawn(move || {
        let _admission = actor.orchestration.lock().unwrap();
        CacheRuntime::cancel_item_locked(&mut lock_state(&actor.shared), "a", "source handoff");
        parked.wait();
        wait_for_item_drain(&actor, "a").unwrap()
    });
    gate.wait();
    assert!(runtime.orchestration.try_lock().is_err());
    // The AppState is still freely usable while the old executor unwinds.
    assert_eq!(f.app.cache_items().unwrap().len(), 1);
    let mut state = lock_state(&runtime.shared);
    assert!(state.active["a"].cancel.load(Ordering::Acquire));
    settle_job_locked(&mut state, &job, JobOutcome::Cancelled);
    runtime.shared.wake.notify_all();
    drop(state);
    assert_eq!(worker.join().unwrap()["active_item_ids"], json!([]));
    assert!(runtime.orchestration.try_lock().is_ok());
}

#[cfg(feature = "native-host")]
#[test]
fn native_host_preserves_selected_order_with_available_metadata() {
    let mut f = Fixture::new();
    let mut item = f.add("a");
    item.available_pages = vec![2, 1];
    item.available_cids = vec![22, 11];
    item.available_parts = vec!["instrumental".into(), "original".into()];
    item.selected_pages = vec![1, 2];
    item.selected_cids = vec![111, 222];
    item.video_page = 1;
    let job = build_job(
        &item,
        JobInputs {
            cache_root: f.facts.cache_root.clone(),
            log_file: f.facts.log_dir.join("native.log"),
            cookie: String::new(),
            user_agent: "fixture".into(),
            referer: "fixture".into(),
            video_quality: "720P 高清".into(),
            avc_quality_cap: "480P 清晰".into(),
            audio_hires: true,
            executor: Executor::Native,
        },
        JobContract::Native,
    )
    .unwrap();
    assert_eq!(
        job.pages
            .iter()
            .map(|page| (page.page, page.cid, page.label.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, 11, "original"), (2, 22, "instrumental")]
    );
    assert_eq!(job.video_page, 1);
    assert_eq!(job.executor.source(), "native");
    assert_eq!(job.avc_quality_cap, "480P 清晰");
}

#[test]
fn stale_retry_cannot_reopen_a_cleared_window() {
    let mut f = Fixture::new();
    let old = f.add("same");
    f.app.execute(AppStateRequest::RemoveItem {
        reset_av_delay: false,
        expected_queue_version: None,
        schema_version: 1,
        item_id: "same".into(),
        now: 5.0,
    });
    f.add("same");
    f.run(Action::Clear).unwrap();
    assert!(f.orchestration.paused);
    assert_eq!(
        f.run(Action::Retry {
            item_id: "same".into(),
            incarnation: old.item_incarnation_id,
            force: true
        })
        .unwrap_err()
        .kind,
        "item_incarnation_mismatch"
    );
    assert!(f.orchestration.paused);
    f.run(Action::Wake).unwrap();
    assert!(f.state.jobs.is_empty());
    f.run(Action::Reconcile).unwrap();
    assert!(f.state.jobs.contains_key("same"));
}

#[test]
fn retained_source_supersedes_deferred_native_replacement_intent() {
    let mut f = Fixture::new();
    let item = f.add("a");
    let r = f
        .app
        .reserve_runtime_attempt("a", &item.item_incarnation_id)
        .unwrap();
    f.facts.external_attempts.push(ExternalAttempt {
        item_id: "a".into(),
        cache_attempt_token: r.cache_attempt_token,
        retry_open: false,
        primary: true,
        urgent: false,
    });
    f.run(Action::Reconcile).unwrap();
    f.facts.hevc_supported = Some(false);
    f.facts.avc_quality_cap = "480P 清晰".into();
    f.run(Action::Reconcile).unwrap();
    assert_eq!(f.orchestration.replacements.len(), 1);
    f.facts.download_source = "ytdlp".into();
    f.run(Action::Reconcile).unwrap();
    assert!(f.orchestration.replacements.is_empty());
    f.app.settle_artifact_reservation(&r);
    f.facts.external_attempts.clear();
    f.ready("a");
    f.facts.download_source = "native".into();
    f.run(Action::Reconcile).unwrap();
    assert!(f.state.jobs.is_empty());
    assert_eq!(f.item("a").cache_status, "ready");
}
