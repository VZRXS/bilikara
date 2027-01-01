// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Exercise real cache publication, the Web player's claimed program, and
//! the serial reader. Keep the test offline: no listener or cache pump.
use super::super::{cover, worker};
use super::*;
use crate::native_host::{Identity, with_app};
use bilikara_rust::account_stats::Playback;
use std::thread;

#[test]
fn a_session_or_binding_revoked_during_a_read_cannot_receive_the_jpeg() {
    use super::super::checked_cover;
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shutdown = || {
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    };
    shutdown();
    let f = Fixture::new();
    fs::write(f.source.join("song.mp4"), b"sample").unwrap();
    let side = f.source.join("song.jpg");
    fs::write(&side, super::covers::jpg(20, 20, [90, 4, 5])).unwrap();
    let mut library = f.library(&[&f.source]);
    f.scan(&mut library, &Counter::default()).unwrap();
    let row = first(&mut library, "song");
    let key = row["cover_id"].as_str().unwrap();
    let who = Identity {
        token: id().unwrap(),
        loopback: true,
        client: "cover-test".into(),
    };
    let seed = serde_json::from_value(json!({
        "session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0
    }))
    .unwrap();
    assert!(
        crate::initialize_native_host(&f.dir, seed)
            .error()
            .is_none()
    );
    with_app(|app| {
        app.native().host_token = who.token.clone();
        app.local_video = Some(library);
        Ok(())
    })
    .unwrap();
    let stop = AtomicBool::new(false);
    let read = |key: &cover::Stored| cover::read(&f.dir, key);
    let expected = checked_cover(&who, key, &stop, read).unwrap();
    let denied = checked_cover(&who, key, &stop, |key| {
        let image = read(key).unwrap();
        assert_eq!(image, expected);
        with_app(|app| {
            app.native().host_token.clear();
            Ok(())
        })
        .unwrap();
        Some(image)
    });
    assert!(denied.is_err());
    with_app(|app| {
        app.native().host_token = who.token.clone();
        Ok(())
    })
    .unwrap();
    let denied = checked_cover(&who, key, &stop, |key| {
        let image = read(key).unwrap();
        let mut lib = with_app(|app| Ok(app.local_video.take().unwrap())).unwrap();
        let generation = lib.access;
        fs::write(&side, super::covers::jpg(91, 40, [3, 99, 1])).unwrap();
        f.scan(&mut lib, &Counter::default()).unwrap();
        assert_eq!(lib.access, generation);
        with_app(|app| {
            app.local_video = Some(lib);
            Ok(())
        })
        .unwrap();
        Some(image)
    });
    assert!(denied.is_err());
    worker::close(&f.dir);
    shutdown();
}

#[derive(Clone)]
struct Gated {
    calls: Arc<AtomicUsize>,
    release: Arc<AtomicBool>,
}

impl Probe for Gated {
    fn probe(&self, _: &File, _: u64, _: u64, cancel: &AtomicBool) -> ProbeResult {
        let n = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
        // Twelve JPEGs fill a batch. The time limit can flush a smaller
        // one first, so these gates bound the reads, not the published rows.
        let until = Instant::now() + Duration::from_secs(15);
        if matches!(n, 13 | 26) {
            loop {
                if cancel.load(Ordering::Acquire) {
                    return ProbeResult::Checking;
                }
                if n == 13 && self.release.load(Ordering::Acquire) {
                    break;
                }
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(5));
            }
        }
        ProbeResult::Available {
            audio_tracks: Some(2),
            duration_ms: Some(42_000),
            video: None,
            picture: None,
        }
    }
}

#[test]
fn pause_then_shutdown_preserves_completed_probes_and_covers_across_restart() {
    fn shutdown() {
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    }

    // A failed assertion while paused must not leave a live reader holding
    // a process-wide permit for the next test.
    struct Host<'a> {
        dir: &'a Path,
        stop: Arc<AtomicBool>,
    }
    impl Drop for Host<'_> {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            worker::close(self.dir);
            shutdown();
        }
    }

    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    shutdown();
    let f = Fixture::new();
    let jpeg = super::covers::jpg(10, 5, [10, 100, 200]);
    for n in 0..48 {
        fs::write(f.source.join(format!("song{n:03}.mp4")), b"sample").unwrap();
        fs::write(f.source.join(format!("song{n:03}.jpg")), &jpeg).unwrap();
    }
    let mut library = f.library(&[&f.source]);
    library.schedule(&library.ids(), &id().unwrap()).unwrap();
    let seed = serde_json::from_value(json!({
        "session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0
    }))
    .unwrap();
    assert!(
        crate::initialize_native_host(&f.dir, seed)
            .error()
            .is_none()
    );
    let host = Host {
        dir: &f.dir,
        stop: Arc::default(),
    };
    let gate = Gated {
        calls: Arc::default(),
        release: Arc::default(),
    };
    with_app(|app| {
        app.local_video = Some(library);
        worker::ensure_for_test(
            app.local_library()?,
            f.dir.clone(),
            host.stop.clone(),
            gate.clone(),
        )?;
        Ok(())
    })
    .unwrap();
    let wait = |ready: &dyn Fn() -> bool| {
        let until = Instant::now() + Duration::from_secs(12);
        while !ready() {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(10));
        }
    };
    let available = |lib: &mut Library| {
        let mut rows: Vec<_> = query(lib, "")["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["state"] == "available")
            .map(|row| {
                (
                    row["file_id"].as_str().unwrap().to_string(),
                    row["cover_id"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        rows.sort();
        rows
    };
    let accepted = || with_app(|app| Ok(available(app.local_library()?))).unwrap();
    wait(&|| gate.calls.load(Ordering::Relaxed) == 13 && !accepted().is_empty());
    let before_pause = accepted();
    with_app(|app| {
        app.native().cast.owns_playback = true;
        Ok(())
    })
    .unwrap();
    // The coordinator may still be staging a batch when the cast starts.
    // Use its acknowledged pause and completed checkpoint as the boundary.
    wait(&|| {
        with_app(|app| {
            let library = app.local_library()?;
            Ok(library.list()["roots"][0]["state"] == "paused" && library.checkpoint().is_none())
        })
        .unwrap()
    });
    let paused = accepted();
    assert!(before_pause.iter().all(|row| paused.contains(row)));
    assert!(storage::load(&f.dir).unwrap().roots[0].index_id.is_some());
    assert_eq!(available(&mut Library::load(&f.dir).unwrap()), paused);
    assert_eq!(accepted(), paused);
    gate.release.store(true, Ordering::Release);
    with_app(|app| {
        app.native().cast.owns_playback = false;
        Ok(())
    })
    .unwrap();
    wait(&|| gate.calls.load(Ordering::Relaxed) == 26 && accepted().len() > paused.len());
    // Publication checks stop under the same lock. No later batch may
    // change the set of rows that close() must save.
    let closing = with_app(|app| {
        host.stop.store(true, Ordering::Release);
        Ok(available(app.local_library()?))
    })
    .unwrap();
    assert!(closing.len() < 48);
    drop(host);
    let mut reopened = Library::load(&f.dir).unwrap();
    assert_eq!(available(&mut reopened), closing);
    let remaining = Counter::default();
    f.scan(&mut reopened, &remaining).unwrap();
    assert_eq!(remaining.calls(), 48 - closing.len());
    let complete = available(&mut reopened);
    assert_eq!(complete.len(), 48);
    assert!(closing.iter().all(|row| complete.contains(row)));
}

fn execute(request: Value) -> crate::AppStateResponse {
    let response = crate::execute_app_state(serde_json::from_value(request).unwrap());
    assert!(response.error().is_none(), "{:?}", response.error());
    response
}

pub(super) fn prepare_program(dir: &Path, player: &Identity, during_attempt: impl FnOnce()) -> u64 {
    let cache = dir.join("cache");
    fs::create_dir_all(&cache).unwrap();
    crate::app_state::with_cache_application(|app| app.open_artifact_lifetime(&cache))
        .unwrap()
        .unwrap();
    let added = execute(json!({
        "schema_version":1,"command":"add_item","position":"tail","requester_name":"Alice",
        "reset_av_delay":false,"allow_repeat":true,"now":2.0,
        "item":{"id":"song","original_url":"https://example.invalid/video","resolved_url":"https://example.invalid/video",
            "bvid":"song","aid":1,"cid":2,"page":1,"title":"Song","part_title":"P1","display_title":"Song",
            "cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[2],"selected_durations":[90],
            "selected_parts":["P1"],"available_pages":[1],"available_cids":[2],"available_durations":[90],"available_parts":["P1"]}
    }));
    let incarnation = &added
        .snapshot()
        .unwrap()
        .current_item
        .as_ref()
        .unwrap()
        .item_incarnation_id;
    let r = crate::app_state::begin_cache_attempt_for_runtime("song", incarnation).unwrap();
    assert!(with_app(|app| Ok(app.local_scan_busy())).unwrap());
    during_attempt();
    let relative = &r.artifact_relative_directory;
    let published = cache.join(relative);
    fs::create_dir_all(&published).unwrap();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown");
    for name in ["video.mp4", "audio.m4a"] {
        fs::copy(samples.join(name), published.join(name)).unwrap();
    }
    execute(json!({
        "schema_version":1,"command":"apply_cache_event","item_id":"song",
        "cache_attempt_token":r.cache_attempt_token,"now":3.0,
        "event":{"kind":"ready","message":"Ready","item_incarnation_id":r.item_incarnation_id,
            "artifact_set_id":r.artifact_set_id,"artifact_relative_directory":relative,
            "video_relative_path":format!("{relative}/video.mp4"),"video_media_url":format!("/media/{relative}/video.mp4"),
            "audio_variants":[{"id":"p1","label":"P1","page":1,"audio_url":format!("/media/{relative}/audio.m4a")}],
            "selected_audio_variant_id":"p1"}
    }));
    with_app(|app| {
        app.native().host_token = player.token.clone();
        let generation = app.native_core_snapshot()?.playback_generation;
        let reply = app.native_claim(
            player,
            &json!({"playback_generation":generation,
            "item_incarnation_id":incarnation,"artifact_set_id":r.artifact_set_id}),
            false,
        )?;
        assert_eq!(reply["claimed"], true);
        assert!(!app.local_scan_busy());
        Ok(generation)
    })
    .unwrap()
}

#[test]
#[ignore = "requires the trusted companion and synthetic fixtures"]
fn claimed_playback_stops_and_resumes_real_probes_and_disk_writes() {
    playback_and_reclamation(true);
}

#[test]
fn claimed_playback_and_cast_defer_probes_and_reclamation_without_a_companion() {
    playback_and_reclamation(false);
}

#[derive(Clone)]
struct SlowFrames;

impl Probe for SlowFrames {
    fn probe(&self, _: &File, _: u64, _: u64, _: &AtomicBool) -> ProbeResult {
        thread::sleep(Duration::from_millis(9));
        ProbeResult::Available {
            audio_tracks: Some(2),
            duration_ms: Some(1000),
            video: Some(0),
            picture: None,
        }
    }

    fn thumbnail(
        &self,
        _: &File,
        _: u64,
        _: u64,
        _: u32,
        _: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, Reason> {
        Ok(Some(super::covers::jpg(10, 5, [20, 51, 80])))
    }
}

fn playback_and_reclamation(real: bool) {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shutdown = || {
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    };
    shutdown();
    let f = Fixture::new();
    let sample = if real {
        fs::read(super::covers::native_samples().join("handler.mp4")).unwrap()
    } else {
        b"sample".to_vec()
    };
    const COUNT: usize = 160;
    for n in 0..COUNT {
        fs::write(f.source.join(format!("song{n:03}.mp4")), &sample).unwrap();
    }
    let mut library = f.library(&[&f.source]);
    library.schedule(&library.ids(), &id().unwrap()).unwrap();
    let seed = serde_json::from_value(json!({
        "session_users":["Alice"],"session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0
    })).unwrap();
    assert!(
        crate::initialize_native_host(&f.dir, seed)
            .error()
            .is_none()
    );
    let player = Identity {
        token: id().unwrap(),
        loopback: true,
        client: "cover-test".into(),
    };
    let stop = Arc::<AtomicBool>::default();
    let stats = || with_app(|app| Ok(app.local_library()?.list()["roots"][0].clone())).unwrap();
    let wait = |condition: fn(&Value) -> bool| {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let root = stats();
            if condition(&root) {
                return root;
            }
            assert!(
                Instant::now() < until,
                "state={} checked={} failed={}",
                root["state"],
                root["available"],
                root["failed"]
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    let written = || {
        let dir = f.dir.join(cover::DIRECTORY);
        if dir.exists() {
            super::covers::images(&dir).count()
        } else {
            0
        }
    };
    let generation = prepare_program(&f.dir, &player, || {
        with_app(|app| {
            app.local_video = Some(library);
            if real {
                worker::ensure(app.local_library()?, f.dir.clone(), stop.clone())?;
            } else {
                worker::ensure_for_test(
                    app.local_library()?,
                    f.dir.clone(),
                    stop.clone(),
                    SlowFrames,
                )?;
            }
            Ok(())
        })
        .unwrap();

        let pending = wait(|root| root["state"] == "paused");
        thread::sleep(Duration::from_millis(375));
        assert_eq!(stats(), pending);
        assert_eq!(pending["available"], 0);
        assert_eq!(written(), 0);
    });
    let status = |seq: u64, playing: bool| {
        with_app(|app| {
            app.native_player_status(&player,&json!({
                "playback_generation":generation,"item_id":"song","status_sequence":seq,
                "observed_phase":if playing {"playing"}else{"paused"},
                "current_time":seq as f64,"duration":90,"is_paused":!playing,"play_intent":playing
            }),4.0+seq as f64)?;
            assert_eq!(
                app.stats_output(),
                if playing {
                    Playback::Playing
                } else {
                    Playback::Idle
                }
            );
            Ok(())
        })
        .unwrap();
    };
    wait(|root| root["available"].as_u64().unwrap() > 0);
    let start = Instant::now();
    status(1, true);
    let paused = wait(|root| root["state"] == "paused");
    let yield_time = start.elapsed();

    let count = written();
    assert!((1..COUNT).contains(&count));
    let start = Instant::now();
    for _ in 0..8 {
        thread::sleep(Duration::from_millis(125));
        assert_eq!(stats(), paused);
        assert_eq!(written(), count);
    }
    println!(
        "playing: yield={yield_time:?} held={:?} checked={} covers={count} added=0",
        start.elapsed(),
        paused["available"]
    );
    status(2, false);
    // A simulated cast lease must independently keep the reader paused
    // after the claimed Web player releases the foreground.
    let cast = |active| {
        with_app(|app| {
            app.native().cast.owns_playback = active;
            assert_eq!(app.local_scan_busy(), active);
            Ok(())
        })
        .unwrap()
    };
    cast(true);
    let casting = wait(|root| root["state"] == "paused");
    let count = written();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(stats(), casting);
    assert_eq!(written(), count);
    cast(false);
    let complete = wait(|root| root["state"] == "idle");
    assert_eq!(complete["available"], COUNT);
    assert_eq!(written(), COUNT);
    // Revocation cannot wait for a cast to end. Reclamation must yield,
    // then finish even when the last source is gone and no scan follows.
    cast(true);
    let writer = with_app(|app| Ok(app.local_library()?.writer.clone())).unwrap();
    {
        let _guard = writer.lock().unwrap();
        with_app(|app| {
            let library = app.local_library()?;
            library.remove(&f.dir, complete["root_id"].as_str().unwrap())?;
            worker::ensure(library, f.dir.clone(), stop.clone())?;
            assert!(library.ids().is_empty());
            Ok(())
        })
        .unwrap();
    }
    thread::sleep(Duration::from_millis(375));
    assert_eq!(written(), COUNT);
    assert!(with_app(|app| Ok(app.local_library()?.running)).unwrap());
    cast(false);
    let until = Instant::now() + Duration::from_secs(20);
    while with_app(|app| Ok(app.local_library()?.running)).unwrap() {
        assert!(Instant::now() < until, "pending cleanup did not resume");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(written(), 0);
    stop.store(true, Ordering::Release);
    worker::close(&f.dir);
    shutdown();
}
