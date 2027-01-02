// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::super::{library::register_file, worker};
use super::frame_retry::{Frames, initialize, registration};
use super::*;
use crate::{AppStateRequest, native_host::with_app};
use std::{sync::mpsc, thread};

#[test]
fn eviction_only_syncs_leave_slow_folder_and_private_frames_running() {
    use crate::cache_runtime::{CacheRuntimeCommand as Command, execute_cache_runtime as cache};
    use std::sync::Mutex;
    #[derive(Clone)]
    struct Slow {
        entered: mpsc::Sender<()>,
        resume: Arc<Mutex<mpsc::Receiver<()>>>,
    }
    impl Probe for Slow {
        fn probe(&self, file: &File, offset: u64, length: u64, cancel: &AtomicBool) -> ProbeResult {
            Frames::default().probe(file, offset, length, cancel)
        }
        fn thumbnail(
            &self,
            file: &File,
            offset: u64,
            length: u64,
            track: u32,
            cancel: &AtomicBool,
        ) -> Result<Option<Vec<u8>>, Reason> {
            self.entered.send(()).unwrap();
            self.resume
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(30))
                .map_err(|_| Reason::SourceChanged)?;
            assert!(!cancel.load(Ordering::Acquire));
            Frames::default().thumbnail(file, offset, length, track, cancel)
        }
    }
    struct Shutdown;
    impl Drop for Shutdown {
        fn drop(&mut self) {
            let _ = cache(Command::Shutdown {});
        }
    }
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let f = Fixture::new();
    let stop = initialize(&f);
    cache(Command::Shutdown {}).unwrap();
    let _shutdown = Shutdown;
    let player = crate::native_host::Identity {
        token: id().unwrap(),
        loopback: true,
        client: "cover-test".into(),
    };
    let generation = cover_playback::prepare_program(&f.dir, &player, || {});
    let path = f.base.join("private.mkv");
    fs::write(&path, b"slow").unwrap();
    fs::write(f.source.join("folder.mkv"), b"slow").unwrap();
    let mut library = f.library(&[&f.source]);
    library.schedule(&library.ids(), &id().unwrap()).unwrap();
    let (entered, rx) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let frames = Slow {
        entered,
        resume: Arc::new(Mutex::new(resume)),
    };
    let network = serde_json::from_value(json!({
        "id":"outside", "original_url":"https://example.invalid/outside",
        "resolved_url":"https://example.invalid/outside", "bvid":"outside",
        "aid":2,"cid":3,"page":1,"title":"Other","part_title":"P1",
        "display_title":"Other","cover_url":"","embed_url":"",
        "selected_pages":[1],"selected_cids":[3],"selected_durations":[90],
        "selected_parts":["P1"]
    }))
    .unwrap();
    let (current, queued) = with_app(|app| {
        app.local_video = Some(library);
        let local = register_file(app, &f.dir, registration(&path))?;
        let song = app.native_core_snapshot()?.current_item.unwrap();
        let file = app
            .local_library()?
            .selection(local["file_id"].as_str().unwrap())?;
        for item in [file, network] {
            app.native_execute(AppStateRequest::AddItem {
                schema_version: 1,
                item,
                requester_user_id: None,
                requester_name: "Alice".into(),
                position: "tail".into(),
                reset_av_delay: false,
                allow_repeat: true,
                now: 4.0,
            })?;
        }
        let paused = json!({
            "playback_generation":generation,"item_id":"song","status_sequence":1,
            "observed_phase":"paused","current_time":1,"duration":90,
            "is_paused":true,"play_intent":false
        });
        app.native_player_status(&player, &paused, 5.0)?;
        assert!(!app.local_scan_busy());
        let queued = app.native_core_snapshot()?.playlist;
        assert_eq!(queued.len(), 2);
        assert!(queued[0].media_source.is_local() && !queued[1].media_source.is_local());
        worker::ensure_for_test(app.local_library()?, f.dir.clone(), stop.1.clone(), frames)?;
        Ok((song, queued))
    })
    .unwrap();
    let mut sequence = 0;
    let mut token =
        with_app(|app| Ok(app.local_attempt_token(&current.id, &current.item_incarnation_id)))
            .unwrap();
    assert!(token.is_some());
    for _ in 0..2 {
        rx.recv_timeout(Duration::from_secs(30)).unwrap();
        for _ in 0..2 {
            thread::sleep(Duration::from_secs(2));
            let items = [&current, &queued[0], &queued[1]];
            let result = cache(Command::Sync {
                cache_root: f.dir.join("cache"),
                current_ids: items.iter().map(|i| i.id.clone()).collect(),
                current_item_incarnations: items
                    .iter()
                    .map(|i| (i.id.clone(), i.item_incarnation_id.clone()))
                    .collect(),
                retained_ids: vec![current.id.clone()],
                jobs: vec![],
                ordered_ids: vec![],
                current_item_id: current.id.clone(),
            })
            .unwrap();
            let events = result["snapshot"]["terminal_events"].as_array().unwrap();
            assert_eq!(events.len(), 2);
            assert_ne!(events[0]["item_id"], events[1]["item_id"]);
            for event in events {
                sequence += 1;
                assert!(queued.iter().any(|item| item.id == event["item_id"]));
                let issued = event["cache_attempt_token"].as_u64().unwrap();
                if let Some(previous) = token {
                    assert_eq!(issued, previous + 1);
                }
                token = Some(issued);
                assert_eq!(
                    *event,
                    json!({"sequence":sequence,"generation":0,"kind":"evicted","item_id":event["item_id"],"cache_attempt_token":issued,"payload":{"reason":"outside cache window"}})
                );
            }
            assert_eq!(
                result,
                json!({
                    "generations": {}, "cache_attempt_tokens": {},
                    "snapshot": {"stopping":false,"primary_active_item_id":null,
                        "active_item_ids":[],"urgent_item_ids":[],"pending_ids":[],
                        "terminal_events":events, "event_count":2, "last_event_sequence":sequence}
                })
            );
            with_app(|app| {
                for item in &queued {
                    assert!(app.local_attempt_pending(&item.id, &item.item_incarnation_id));
                }
                assert!(
                    !app.local_scan_busy(),
                    "eviction-only sync interrupted the frame"
                );
                Ok(())
            })
            .unwrap();
            if sequence == 8 {
                // Leave the last evictions pending through frame publication.
                break;
            }
            crate::cache_runtime::process_cache_events(
                crate::cache_application::HostContract::Native,
                32,
            )
            .unwrap();
        }
        release.send(()).unwrap();
    }
    let until = Instant::now() + Duration::from_secs(30);
    while with_app(|app| Ok(app.local_library()?.running)).unwrap() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    }
    let library = Library::load(&f.dir).unwrap();
    assert!(
        library
            .private_indexes()
            .next()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .image()
            .is_some()
    );
    assert!(
        library
            .sources()
            .next()
            .unwrap()
            .1
            .values()
            .next()
            .unwrap()
            .image()
            .is_some()
    );
    with_app(|app| {
        assert!(!app.local_scan_busy());
        let item = &queued[0];
        let next = app
            .reserve_runtime_attempt(&item.id, &item.item_incarnation_id)
            .unwrap();
        assert!(next.cache_attempt_token > token.unwrap());
        assert!(app.local_scan_busy());
        Ok(())
    })
    .unwrap();
}
