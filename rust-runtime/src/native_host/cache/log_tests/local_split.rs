// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Real native pump, attempts and leases. Network bytes are always fixtures.
//! Any source accessed by the lookup lives inside this test's temporary tree.
use super::*;
use crate::app_state::{AppStateRequest, artifact_lifetime::recover_native_artifacts};
use download_hook::Outcome;
use local::fixture::{self, Point};
use local_video::{Library, Reason};
use std::{
    fs,
    sync::{Mutex, atomic::AtomicUsize},
    time::Instant,
};

mod lifecycle;
mod playback;

struct Song {
    template: PlaylistItem,
    source: PathBuf,
}

fn setup(context: &mut HostContext, source: &[u8]) -> Song {
    let [song] = setup_files(context, source);
    song
}

fn setup_files<const N: usize>(context: &mut HostContext, source: &[u8]) -> [Song; N] {
    context.desktop = true;
    let data = context.directory.join("data");
    fs::create_dir_all(&data).unwrap();
    let files: [PathBuf; N] = std::array::from_fn(|i| {
        let file = if i == 0 {
            context.directory.join("PRIVATE_INPUT.mp4")
        } else {
            context.directory.join(format!("OTHER_{i}.mp4"))
        };
        fs::write(&file, source).unwrap();
        file
    });
    local_video::register_sources(&data, &files.each_ref().map(|file| file.as_path()));
    let lib = Library::test_library(&data);
    let songs = std::array::from_fn(|i| Song {
        template: lib.test_input(i).item().unwrap(),
        source: files[i].clone(),
    });
    with_app(|app| {
        app.native_retire_cache();
        app.execute(AppStateRequest::Shutdown { schema_version: 1 });
        let seed = serde_json::from_value(json!({
            "session_users": ["Alice"], "session_started_at": 1,
            "session_played_file": "test.json", "updated_at": 1
        }))
        .unwrap();
        assert!(app.initialize_native_startup(&data, seed).error().is_none());
        assert!(app.commit_native_startup().error().is_none());
        app.open_artifact_lifetime(&context.cache_root)
            .map_err(fixture_error)?;
        app.local_video = Some(lib);
        app.native().desktop = true;
        app.native().local_split_ready = true;
        app.native().cache_policy.max_cache_items = 5;
        app.ensure_local_checkpoint()?;
        Ok(())
    })
    .unwrap();
    execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
    songs
}

impl Song {
    fn add(&self, id: &str) -> PlaylistItem {
        let mut item = self.template.clone();
        item.id = id.into();
        with_app(|app| {
            app.native_execute(AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Alice".into(),
                requester_user_id: None,
                reset_av_delay: false,
                allow_repeat: true,
                now: 3.,
            })?;
            Ok(())
        })
        .unwrap();
        host_item(id).unwrap()
    }
}

fn pump(context: &HostContext, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut seen = HashMap::new();
    loop {
        tick(context, &mut String::new(), &mut seen).unwrap();
        if done() {
            break;
        }
        if Instant::now() > deadline {
            let items = with_app(|app| Ok(app.cache_items().unwrap())).unwrap();
            panic!(
                "timeout {:?}",
                items
                    .iter()
                    .map(|i| (&i.id, &i.cache_status, &i.cache_message))
                    .collect::<Vec<_>>()
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn status(id: &str) -> String {
    host_item(id).unwrap().cache_status
}
fn ready_network(_: &download_hook::Download<'_>) -> Outcome {
    Outcome::Ready
}

fn set_capacity(count: usize) {
    with_app(|app| {
        app.native().cache_policy.max_cache_items = count;
        Ok(())
    })
    .unwrap();
}

#[test]
fn logs_validate_create_visit_and_clean_only_authorized_sources() {
    host_scenario(ready_network, |context| {
        let path = checked_log_path(context, "local_split", "item").unwrap();
        assert!(item_log_path(&context.directory, "foreign", "item").is_err());
        assert!(item_log_path(&context.directory, "local_split", "../item").is_err());
        assert!(item_log_path(&context.directory, "local_split", "item:stream").is_err());
        fs::write(&path, b"local_split probe\n").unwrap();
        // A single non-directory source is not a reason to skip other logs.
        fs::write(
            context.directory.join("logs/bbdown"),
            b"not a log directory",
        )
        .unwrap();
        let other = context.directory.join("logs/foreign");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("item.log"), b"preserve").unwrap();
        let mut ids = Vec::new();
        visit_song_logs(&context.directory, |_, id| {
            ids.push(id.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(ids, ["item"]);
        clear_song_logs(&context.directory, &context.cleanup).unwrap();
        assert!(!path.exists());
        assert_eq!(
            fs::read(context.directory.join("logs/bbdown")).unwrap(),
            b"not a log directory"
        );
        assert!(other.join("item.log").exists());
    });
}

#[test]
fn failed_log_or_invalid_spec_never_stops_either_network_neighbour() {
    for (problem, expected) in [
        ("log", "write_failed"),
        ("spec", "invalid_request"),
        ("open", "offline"),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let count = calls.clone();
        host_scenario(
            move |d| {
                count.lock().unwrap().push(d.item_id.to_owned());
                Outcome::Ready
            },
            |context| {
                let song = setup(context, b"synthetic");
                // The unready local second item must leave room for exactly
                // one more network song, even after it becomes failed.
                set_capacity(2);
                add_host_items(&[("a", 1)]).unwrap();
                song.add("bad");
                add_host_items(&[("b", 2), ("outside", 3)]).unwrap();
                if problem == "log" {
                    fs::create_dir_all(context.directory.join("logs")).unwrap();
                    fs::write(
                        context.directory.join("logs/local_split"),
                        b"file instead of directory",
                    )
                    .unwrap();
                }
                let attempts = Arc::new(AtomicUsize::new(0));
                let entered = attempts.clone();
                let _hook = fixture::install(&context.cache_root, move |_, p| match (problem, p) {
                    ("spec", Point::Validate) => Err(Reason::InvalidRequest),
                    (_, Point::Open) => {
                        entered.fetch_add(1, Ordering::Relaxed);
                        Err(Reason::Offline)
                    }
                    _ => Ok(()),
                });
                pump(context, || {
                    status("a") == "ready" && status("b") == "ready" && status("bad") == "failed"
                });
                for _ in 0..3 {
                    pump(context, || true);
                }
                assert_eq!(host_item("bad").unwrap().cache_message, expected);
                assert_eq!(
                    attempts.load(Ordering::Relaxed),
                    usize::from(problem == "open")
                );
                assert_eq!(*calls.lock().unwrap(), ["a", "b"]);
                assert_eq!(status("outside"), "pending");
                assert_eq!(fs::read(song.source).unwrap(), b"synthetic");
            },
        );
    }
}

#[test]
fn a_late_lookup_cannot_replace_the_pending_terminal_reason() {
    host_scenario(ready_network, |context| {
        let song = setup(context, b"source");
        let item = song.add("pending");
        let reservation = with_app(|app| {
            app.reserve_runtime_attempt(&item.id, &item.item_incarnation_id)
                .map_err(|e| ApiError::new(409, &e.kind, e.message))
        })
        .unwrap();
        // The attempt has left the worker but its failure has not yet been
        // applied. A racing sync sees the revoked grant as a missing file.
        let other = context.directory.join("other");
        fs::create_dir(&other).unwrap();
        let lib = Library::test_library(&other);
        with_app(|app| {
            app.local_video = Some(lib);
            Ok(())
        })
        .unwrap();
        pump(context, || true);
        project_problem(&item, "local_missing", true).unwrap();
        assert_eq!(status("pending"), "pending");
        with_app(|app| {
            let result = app.execute(AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id: item.id.clone(),
                cache_attempt_token: reservation.cache_attempt_token,
                event: crate::app_state::CacheEvent::Failed {
                    message: "permission_lost".into(),
                },
                now: now(),
            });
            assert!(result.error().is_none());
            app.settle_artifact_reservation(&reservation);
            assert!(!app.local_attempt_pending(&item.id, &item.item_incarnation_id));
            Ok(())
        })
        .unwrap();
        pump(context, || true);
        assert_eq!(
            host_item("pending").unwrap().cache_message,
            "permission_lost"
        );
    });
}

#[test]
fn blocked_reader_has_no_publication_right_after_shutdown_or_in_process_restart() {
    stop_during_read(StopAt::Open, b"slow original");
}

#[test]
fn a_phone_in_the_background_neither_spins_nor_skips_and_continues_on_return() {
    host_scenario(ready_network, |context| {
        let song = setup(context, b"slow original");
        let songs = ["now", "next"].map(|id| song.add(id));
        let opened = Arc::new(AtomicUsize::new(0));
        let (release, blocked) = std::sync::mpsc::channel();
        let (count, blocked) = (opened.clone(), Mutex::new(blocked));
        let _hook = fixture::install(&context.cache_root, move |_, p| {
            if p == Point::Open {
                count.fetch_add(1, Ordering::AcqRel);
                let _ = blocked
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(12));
            }
            Ok(())
        });
        struct Front;
        impl Drop for Front {
            fn drop(&mut self) {
                local_video::source::foreground_for_test(true);
            }
        }
        let _front = Front;
        // One fingerprint for all rounds, as in the Host's own loop.
        let (mut seen, mut selections) = (String::new(), HashMap::new());
        let mut round = || tick(context, &mut seen, &mut selections).unwrap();
        let wait = |round: &mut dyn FnMut(), done: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(8);
            while !done() {
                assert!(Instant::now() < end, "{} {}", status("now"), status("next"));
                round();
                thread::sleep(Duration::from_millis(20));
            }
        };
        wait(&mut round, &|| opened.load(Ordering::Acquire) == 1);
        local_video::source::foreground_for_test(false);
        round();
        release.send(()).unwrap();
        for _ in 0..10 {
            round();
            thread::sleep(Duration::from_millis(20));
        }
        let attempts = || {
            with_app(|app| {
                Ok(songs
                    .each_ref()
                    .map(|item| app.local_attempt_token(&item.id, &item.item_incarnation_id)))
            })
            .unwrap()
        };
        let settled = attempts();
        for _ in 0..40 {
            round();
            thread::sleep(Duration::from_millis(5));
        }
        // It waits with the one request that is already queued.
        assert_eq!(attempts(), settled);
        assert_eq!(opened.load(Ordering::Acquire), 1);
        for id in ["now", "next"] {
            assert!(matches!(status(id).as_str(), "pending" | "queued"), "{id}");
        }
        let current = with_app(|app| Ok(app.native_core_snapshot()?.current_item)).unwrap();
        assert_eq!(current.unwrap().id, "now");
        local_video::source::foreground_for_test(true);
        wait(&mut round, &|| opened.load(Ordering::Acquire) == 2);
        assert_ne!(status("now"), "failed");
        drop(release);
        assert_eq!(fs::read(&song.source).unwrap(), b"slow original");
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn shutdown_discards_a_complete_group_if_the_last_source_check_is_still_blocked() {
    stop_during_read(StopAt::Publish, &media_fixture("single.mp4"));
}

#[cfg(windows)]
#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn shutdown_before_cleanup_does_not_cancel_staging_io() {
    stop_during_read(StopAt::BeforeCleanup, &media_fixture("single.mp4"));
}

#[cfg(windows)]
#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn shutdown_during_cleanup_does_not_cancel_staging_io() {
    stop_during_read(StopAt::Cleaning, &media_fixture("single.mp4"));
}

#[cfg(windows)]
#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn denied_staging_delete_is_counted_once_and_recovered_at_startup() {
    stop_during_read(StopAt::DenyDelete, &media_fixture("single.mp4"));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopAt {
    Open,
    Publish,
    #[cfg(windows)]
    BeforeCleanup,
    #[cfg(windows)]
    Cleaning,
    #[cfg(windows)]
    DenyDelete,
}

#[cfg(windows)]
fn cleanup_failures() -> u64 {
    local_video::readers::diagnostics()
        .and_then(|counts| counts["staging_cleanup_failed"].as_u64())
        .unwrap_or_default()
}

fn stop_during_read(point: StopAt, original: &[u8]) {
    host_scenario(ready_network, |context| {
        let song = setup(context, original);
        let old = song.add("slow");
        let (entered, rx) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let blocked = Mutex::new(blocked);
        let pause = Arc::new(move |path: &Path| {
            #[cfg(windows)]
            entered
                .send((path.to_owned(), local_video::readers::observe()))
                .unwrap();
            #[cfg(not(windows))]
            entered.send((path.to_owned(), ())).unwrap();
            let _ = blocked
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(12));
        });
        let _hook = fixture::install(&context.cache_root, move |path, p| {
            match (point, p) {
                (StopAt::Open, Point::Open) => local_video::readers::stalled_source(|| pause(path)),
                (StopAt::Publish, Point::Publish) => pause(path),
                #[cfg(windows)]
                (StopAt::DenyDelete, Point::Publish) => pause(path),
                #[cfg(windows)]
                (StopAt::BeforeCleanup | StopAt::Cleaning, Point::Verify) => {
                    use crate::experimental_libav::local_video::StagedTracks;
                    // Drop the real two-track split on the reader. Stop once,
                    // before the directory reopen or after the first removal.
                    let path = path.to_owned();
                    let pause = pause.clone();
                    StagedTracks::observe_cleanup(move |after_first| {
                        if after_first == (point == StopAt::Cleaning) {
                            pause(&path);
                        }
                    });
                    return Err(Reason::WriteFailed);
                }
                _ => {}
            }
            Ok(())
        });
        pump(context, || true);
        let (path, _witness) = rx.recv_timeout(Duration::from_secs(4)).unwrap();
        assert!(path.is_dir());
        match point {
            StopAt::Open => pump(context, || status("slow") == "queued"),
            #[cfg(windows)]
            StopAt::BeforeCleanup | StopAt::Cleaning => {
                let parts = fs::read_dir(&path).unwrap().next().unwrap().unwrap().path();
                assert!(
                    parts
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".video-")
                );
                assert_eq!(
                    fs::read_dir(parts).unwrap().count(),
                    if point == StopAt::Cleaning { 1 } else { 2 }
                );
                pump(context, || status("slow") == "downloading");
            }
            _ => {
                assert!(path.join("complete/video-p1.mp4").is_file());
                assert!(path.join("complete/audio-p1.m4a").is_file());
                pump(context, || status("slow") == "downloading");
            }
        }
        #[cfg(windows)]
        let before = cleanup_failures();
        #[cfg(windows)]
        let locked = (point == StopAt::DenyDelete).then(|| {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
            fs::File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(path.join("complete/video-p1.mp4"))
                .unwrap()
        });
        let start = Instant::now();
        execute_cache_runtime(CacheRuntimeCommand::Shutdown {}).unwrap();
        let elapsed = start.elapsed();
        eprintln!("shutdown during {point:?} took {elapsed:?}");
        assert!(elapsed < Duration::from_secs(2));
        #[cfg(windows)]
        {
            let deadline = Instant::now() + Duration::from_secs(3);
            while _witness().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                _witness(),
                Some(point == StopAt::Open),
                "wrong cancellation window at {point:?}"
            );
        }
        assert!(path.is_dir());
        execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
        recover_native_artifacts(&context.cache_root, ".staging", |_| true).unwrap();
        assert!(path.is_dir());
        if point == StopAt::Publish {
            assert!(path.join("complete/video-p1.mp4").is_file());
        }
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let stage = path.file_name().unwrap().to_str().unwrap();
        while local::staging_in_use(&old.item_incarnation_id, stage) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!local::staging_in_use(&old.item_incarnation_id, stage));
        assert!(
            !context
                .cache_root
                .join("artifacts")
                .join(&old.item_incarnation_id)
                .exists()
        );
        let live = host_item("slow").unwrap();
        assert!(live.artifact_set_id.is_empty());
        assert!(live.video_media_url.is_empty() && live.audio_variants.is_empty());
        assert!(
            execute_cache_runtime(CacheRuntimeCommand::Snapshot {}).unwrap()["terminal_events"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        #[cfg(windows)]
        if let Some(locked) = locked {
            assert_eq!(cleanup_failures(), before + 1);
            assert!(path.join("complete/video-p1.mp4").is_file());
            assert!(!path.join("complete/audio-p1.m4a").exists());
            drop(locked);
            let other = path.parent().unwrap().join("unrelated");
            fs::create_dir(&other).unwrap();
            fs::write(other.join("video-p1.mp4"), b"unrelated").unwrap();
            execute_cache_runtime(CacheRuntimeCommand::Shutdown {}).unwrap();
            with_app(|app| {
                app.shutdown_artifact_lifetime();
                Ok(())
            })
            .unwrap();
            assert_eq!(
                super::super::super::maintenance::collect(&context.cache_root, true).unwrap(),
                1
            );
            assert_eq!(fs::read(other.join("video-p1.mp4")).unwrap(), b"unrelated");
            assert_eq!(cleanup_failures(), before + 1);
        } else {
            assert_eq!(cleanup_failures(), before);
        }
        assert!(!path.exists());
        assert_eq!(fs::read(song.source).unwrap(), original);
    });
}

fn media_fixture(name: &str) -> Vec<u8> {
    use crate::media_routing::{self, Configuration};
    let test_path = |key: &str| {
        PathBuf::from(
            std::env::var_os(key).unwrap_or_else(|| panic!("set {key} to the synthetic fixture")),
        )
    };
    media_routing::configure(Configuration {
        companion: Some(test_path("BILIKARA_TEST_LIBAV_COMPANION")),
        ..Configuration::default()
    })
    .unwrap();
    assert!(local_video::media::load().is_some());
    fs::read(test_path("BILIKARA_TEST_LOCAL_VIDEO_FIXTURES").join(name)).unwrap()
}

fn committed(context: &HostContext, id: &str) -> PlaylistItem {
    pump(context, || {
        matches!(status(id).as_str(), "failed" | "ready")
    });
    let item = host_item(id).unwrap();
    assert_eq!(item.cache_status, "ready", "{id}: {}", item.cache_message);
    assert!(crate::cache_runtime::local_artifacts_ready(
        &context.cache_root,
        &item
    ));
    item
}

fn no_files(root: &Path) -> bool {
    !root.exists()
        || root.is_dir()
            && fs::read_dir(root)
                .unwrap()
                .all(|entry| no_files(&entry.unwrap().path()))
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn real_groups_survive_offline_and_are_replaced_only_after_loss_or_eviction() {
    let sample = media_fixture("holes.mkv");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        let opens = Arc::new(AtomicUsize::new(0));
        let reads = opens.clone();
        let _hook = fixture::install(&context.cache_root, move |_, p| {
            if p == Point::Open {
                reads.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        });
        song.add("current");
        song.add("second");
        let first = committed(context, "current");
        let second = committed(context, "second");
        for item in [&first, &second] {
            let path = context.cache_root.join(&item.artifact_relative_directory);
            assert_eq!(
                item.audio_variants
                    .iter()
                    .map(|v| v["id"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                ["p1_track_1", "p3_track_3"]
            );
            let mut names: Vec<_> = fs::read_dir(path)
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    let file = fs::File::open(e.path()).unwrap();
                    assert!(local_video::input::single_file(&file));
                    e.file_name().into_string().unwrap()
                })
                .collect();
            names.sort();
            assert_eq!(names, ["audio-p1.m4a", "audio-p3.m4a", "video-p1.mp4"]);
            with_app(|app| {
                let meta = app.local_artifact(item).unwrap();
                assert!(meta.valid() && meta.cast_eligible && meta.cast_block_reason.is_none());
                assert_eq!(meta.audio[1].page, 3);
                assert_eq!(meta.audio[1].stream_index, 3);
                assert_eq!(meta.video.start_us, 0);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(opens.load(Ordering::Relaxed), 2);
        assert_eq!(clear(context).unwrap(), 1);
        assert_eq!(status("second"), "pending");
        assert_eq!(
            host_item("current").unwrap().artifact_set_id,
            first.artifact_set_id
        );
        let third = committed(context, "second");
        assert_ne!(third.artifact_set_id, second.artifact_set_id);
        let path = context
            .cache_root
            .join(&third.artifact_relative_directory)
            .join("audio-p3.m4a");
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(3)
            .unwrap();
        let fourth = committed(context, "second");
        assert_ne!(fourth.artifact_set_id, third.artifact_set_id);
        assert_eq!(opens.load(Ordering::Relaxed), 4);
        assert_eq!(fs::read(&song.source).unwrap(), sample);
        assert!(local_video::input::single_file(
            &fs::File::open(&song.source).unwrap()
        ));
        fs::rename(&song.source, song.source.with_extension("offline")).unwrap();
        with_app(|app| {
            app.local_video = None;
            Ok(())
        })
        .unwrap();
        // A ready local group still occupies a slot, even when its source
        // is no longer available. Only increasing capacity admits this job.
        set_capacity(2);
        add_host_items(&[("online", 1)]).unwrap();
        for _ in 0..2 {
            pump(context, || true);
            assert_eq!(status("online"), "pending");
        }
        set_capacity(3);
        pump(context, || status("online") == "ready");
        for _ in 0..3 {
            pump(context, || true);
            for (id, old) in [("current", &first), ("second", &fourth)] {
                let now = host_item(id).unwrap();
                assert_eq!(now.artifact_set_id, old.artifact_set_id);
                assert!(crate::cache_runtime::local_artifacts_ready(
                    &context.cache_root,
                    &now
                ));
            }
        }
        assert_eq!(opens.load(Ordering::Relaxed), 4);
        assert!(no_files(&context.cache_root.join(".staging")));
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn forced_local_retries_during_a_network_download_do_not_reset_or_preempt_it() {
    let sample = media_fixture("single.mp4");
    let finished = Arc::new(AtomicBool::new(false));
    let stop = finished.clone();
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let calls = attempts.clone();
    host_scenario(
        move |d| {
            let identity = (d.generation, d.token, d.artifact_set_id.to_owned());
            calls.lock().unwrap().push(identity);
            let mut bytes = 0;
            while !stop.load(Ordering::Acquire) {
                if d.cancel.load(Ordering::Acquire) {
                    return Outcome::Cancelled;
                }
                bytes += 4096;
                (d.progress)(bytes);
                thread::sleep(Duration::from_millis(25));
            }
            Outcome::Ready
        },
        |context| {
            let song = setup(context, &sample);
            song.add("current");
            song.add("second");
            let first = committed(context, "current");
            let waiting = committed(context, "second");
            add_host_items(&[("network", 3)]).unwrap();
            let bytes = || host_item("network").unwrap().cache_download_current_bytes;
            pump(context, || bytes() > 0);
            let original = attempts.lock().unwrap().clone();
            assert_eq!(original.len(), 1);
            let splits = Arc::new(AtomicUsize::new(0));
            let counter = splits.clone();
            let _hook = fixture::install(&context.cache_root, move |_, point| {
                if point == Point::Split {
                    thread::sleep(Duration::from_millis(175));
                    if counter.fetch_add(1, Ordering::AcqRel) < 2 {
                        return Err(Reason::WriteFailed);
                    }
                }
                Ok(())
            });
            for (i, item) in [&first, &waiting, &first, &waiting].into_iter().enumerate() {
                let before = bytes();
                retry(context, item, "", true).unwrap();
                pump(context, || {
                    let snapshot = execute_cache_runtime(CacheRuntimeCommand::Snapshot {}).unwrap();
                    assert_eq!(snapshot["primary_active_item_id"], "network");
                    assert_eq!(snapshot["urgent_item_ids"], json!([]));
                    assert_eq!(status(&item.id), "ready");
                    splits.load(Ordering::Acquire) > i
                        && snapshot["active_item_ids"] == json!(["network"])
                        && bytes() > before
                });
                pump(context, || true);
                assert_eq!(*attempts.lock().unwrap(), original);
                let after = host_item(&item.id).unwrap();
                assert_eq!(after.artifact_set_id == item.artifact_set_id, i < 2);
                assert!(crate::cache_runtime::local_artifacts_ready(
                    &context.cache_root,
                    &after
                ));
            }
            finished.store(true, Ordering::Release);
            pump(context, || status("network") == "ready");
            assert_eq!(*attempts.lock().unwrap(), original);
            assert_eq!(fs::read(&song.source).unwrap(), sample);
        },
    );
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn superseded_between_rename_and_event_the_old_group_is_never_selected() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        let template = song.add("replace");
        let (send, received) = std::sync::mpsc::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let wait = Mutex::new(wait);
        let first = AtomicBool::new(true);
        let _hook = fixture::install(&context.cache_root, move |stage, point| {
            if point == Point::Published && first.swap(false, Ordering::AcqRel) {
                send.send(stage.file_name().unwrap().to_str().unwrap().to_owned())
                    .unwrap();
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(8))
                    .unwrap();
            }
            Ok(())
        });
        pump(context, || true);
        let old = received.recv_timeout(Duration::from_secs(8)).unwrap();
        let path = context
            .cache_root
            .join("artifacts")
            .join(&template.item_incarnation_id)
            .join(&old);
        assert!(path.join("video-p1.mp4").is_file());
        assert!(host_item("replace").unwrap().artifact_set_id.is_empty());
        retry(context, &template, "", true).unwrap();
        resume.send(()).unwrap();
        pump(context, || {
            let live = host_item("replace").unwrap();
            assert_ne!(live.artifact_set_id, old);
            live.cache_status == "ready"
        });
        let committed = host_item("replace").unwrap();
        super::super::super::maintenance::collect(&context.cache_root, false).unwrap();
        assert!(!path.exists());
        assert!(crate::cache_runtime::local_artifacts_ready(
            &context.cache_root,
            &committed
        ));
        assert!(no_files(&context.cache_root.join(".staging")));
        assert_eq!(fs::read(song.source).unwrap(), sample);
    });
}

#[test]
fn restart_reclaims_only_owned_split_stages_and_abandoned_groups() {
    host_scenario(ready_network, |context| {
        let song = setup(context, b"protected input");
        let root = &context.cache_root;
        let instance = format!("i-{}-0000000000000001", "1".repeat(32));
        let mut owned = Vec::new();
        for (i, (area, sub)) in [
            (".staging", ".video-1234567890abcdef1234567890abcdef"),
            (".staging", "complete"),
            ("artifacts", ""),
            (".retired", ""),
        ]
        .into_iter()
        .enumerate()
        {
            let set = format!("a-{}-{:016x}", "2".repeat(32), i + 1);
            let group = root.join(area).join(&instance).join(set);
            let path = group.join(sub);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("video-p1.mp4"), b"fixture").unwrap();
            fs::write(path.join("audio-p3.m4a"), b"fixture").unwrap();
            owned.push(group);
        }
        let other = root.join(".staging").join(&instance).join("user");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("video-p1.mp4"), b"foreign").unwrap();
        execute_cache_runtime(CacheRuntimeCommand::Shutdown {}).unwrap();
        with_app(|app| {
            app.shutdown_artifact_lifetime();
            Ok(())
        })
        .unwrap();
        assert_eq!(
            super::super::super::maintenance::collect(root, true).unwrap(),
            4
        );
        assert!(owned.iter().all(|path| !path.exists()));
        assert_eq!(fs::read(other.join("video-p1.mp4")).unwrap(), b"foreign");
        assert_eq!(fs::read(song.source).unwrap(), b"protected input");
    });
}

// Change only fixture bytes. Keep the directory, file identity and lengths
// intact so the decoder configuration check is the one that rejects it.
fn damage_audio(stage: &Path, fault: &str) {
    let directory = fs::read_dir(stage).unwrap().next().unwrap().unwrap().path();
    let output = directory.join("audio-p1.m4a");
    let mut bytes = fs::read(&output).unwrap();
    let config = crate::media_backend::aac_decoder_specific_config(&output)
        .unwrap()
        .unwrap();
    let esds = bytes.windows(4).position(|b| b == b"esds").unwrap();
    let start = esds
        + bytes[esds..]
            .windows(config.len())
            .position(|b| b == config)
            .unwrap();
    assert_eq!(bytes[start - 1] as usize, config.len());
    if fault == "missing" {
        bytes[esds..esds + 4].copy_from_slice(b"free");
    } else {
        bytes[start - 1] = 2;
        bytes[start] = if fault == "sbr" { 5 << 3 } else { 29 << 3 };
    }
    fs::write(output, bytes).unwrap();
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn unexpected_staged_file_is_neither_published_nor_unlinked_by_the_splitter() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        song.add("unexpected");
        let (send, receive) = std::sync::mpsc::channel();
        let _hook = fixture::install(&context.cache_root, move |path, point| {
            if point == Point::Verify {
                let group = fs::read_dir(path).unwrap().next().unwrap().unwrap().path();
                let foreign = group.join("unrelated-file");
                fs::write(&foreign, b"keep").unwrap();
                send.send(foreign).unwrap();
            }
            Ok(())
        });
        pump(context, || {
            matches!(status("unexpected").as_str(), "ready" | "failed")
        });
        let item = host_item("unexpected").unwrap();
        assert_eq!(item.cache_message, "damaged");
        assert!(item.artifact_set_id.is_empty() && item.video_media_url.is_empty());
        let foreign = receive.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(fs::read(&foreign).unwrap(), b"keep");
        assert_eq!(fs::read_dir(foreign.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(fs::read(song.source).unwrap(), sample);
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn split_failures_publish_nothing_and_do_not_loop() {
    let sample = media_fixture("single.mp4");
    for (fault, expected) in [
        ("low", "no_space"),
        ("unknown", "space_unknown"),
        ("full", "no_space"),
        ("io", "write_failed"),
        ("changed", "source_changed"),
        ("after-assembly", "source_changed"),
        ("replace", "source_changed"),
        ("unplug", "offline"),
        ("missing", "damaged"),
        ("sbr", "damaged"),
        ("ps", "damaged"),
        ("revoke", "permission_lost"),
        ("interrupt", "write_failed"),
        ("late", "permission_lost"),
    ] {
        host_scenario(ready_network, |context| {
            let song = setup(context, &sample);
            song.add("test");
            if fault == "full" {
                add_host_items(&[("network", 1)]).unwrap();
            }
            let file = song.source.clone();
            let empty = context.directory.join("revoked");
            fs::create_dir_all(&empty).unwrap();
            let events = Arc::new(Mutex::new(Vec::new()));
            let seen = events.clone();
            let (notify, poll) = std::sync::mpsc::channel();
            let poll = Mutex::new(poll);
            let _hook = fixture::install(&context.cache_root, move |path, p| {
                seen.lock().unwrap().push(p);
                match (fault, p) {
                    ("low", Point::Admission) => return Err(Reason::NoSpace),
                    // Keep real staged files outstanding until a periodic
                    // poll sees low space. The final check only runs after
                    // the reader returns, so it cannot unblock this wait.
                    ("full", Point::Verify) => poll
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(4))
                        .map_err(|_| Reason::BackendFailure)?,
                    ("full", Point::Writing) if seen.lock().unwrap().contains(&Point::Verify) => {
                        notify.send(()).unwrap();
                        return Err(Reason::NoSpace);
                    }
                    ("unknown", Point::Admission) => return Err(Reason::SpaceUnknown),
                    ("io", Point::Verify) | ("interrupt", Point::Publish) => {
                        return Err(Reason::WriteFailed);
                    }
                    ("changed", Point::Verify) | ("after-assembly", Point::Publish) => {
                        fs::write(&file, b"edited externally").unwrap()
                    }
                    ("replace" | "unplug", Point::Verify) => {
                        let other = file.with_extension("old");
                        fs::rename(&file, &other).unwrap();
                        if fault == "replace" {
                            fs::copy(other, &file).unwrap();
                        }
                    }
                    ("missing" | "sbr" | "ps", Point::Verify) => damage_audio(path, fault),
                    ("revoke", Point::Publish) | ("late", Point::Published) => {
                        let lib = Library::test_library(&empty);
                        with_app(|app| {
                            app.local_video = Some(lib);
                            Ok(())
                        })
                        .unwrap();
                    }
                    _ => {}
                }
                Ok(())
            });
            pump(context, || {
                matches!(status("test").as_str(), "ready" | "failed")
            });
            for _ in 0..4 {
                pump(context, || true);
            }
            let item = host_item("test").unwrap();
            let observed = events.lock().unwrap().clone();
            assert_eq!(item.cache_status, "failed", "{fault} {observed:?}");
            assert_eq!(item.cache_message, expected, "{fault} {observed:?}");
            assert!(
                item.artifact_set_id.is_empty()
                    && item.video_media_url.is_empty()
                    && item.audio_variants.is_empty()
            );
            assert_eq!(observed.iter().filter(|p| **p == Point::Open).count(), 1);
            assert_eq!(
                observed.iter().filter(|p| **p == Point::Admission).count(),
                if fault == "low" { 2 } else { 1 }
            );
            assert_eq!(observed.contains(&Point::Published), fault == "late");
            if fault == "full" {
                pump(context, || status("network") == "ready");
                assert!(
                    observed
                        .windows(2)
                        .any(|pair| pair == [Point::Verify, Point::Writing])
                );
            }
            super::super::super::maintenance::collect(&context.cache_root, false).unwrap();
            if fault == "full" {
                assert!(no_files(
                    &context
                        .cache_root
                        .join("artifacts")
                        .join(&item.item_incarnation_id)
                ));
            } else {
                assert!(no_files(&context.cache_root.join("artifacts")), "{fault}");
            }
            assert!(no_files(&context.cache_root.join(".staging")), "{fault}");
            if matches!(fault, "changed" | "after-assembly") {
                assert_eq!(fs::read(&song.source).unwrap(), b"edited externally");
            } else if fault != "unplug" {
                assert_eq!(fs::read(&song.source).unwrap(), sample);
            }
            let log =
                fs::read_to_string(context.directory.join("logs/local_split/test.log")).unwrap();
            assert!(
                !log.contains("PRIVATE_INPUT") && !log.contains("Voice") && !log.contains(".mp4")
            );
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn only_audio_three_is_planned_and_published_with_its_original_id() {
    let sample = media_fixture("third.mkv");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        song.add("third");
        let release = Arc::new(AtomicBool::new(false));
        let proceed = release.clone();
        let _hook = fixture::install(&context.cache_root, move |_, p| {
            if p == Point::Split {
                let start = Instant::now();
                while !proceed.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(4) {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            Ok(())
        });
        pump(context, || status("third") == "downloading");
        let live = host_item("third").unwrap();
        assert_eq!(live.cache_message, "");
        assert_eq!(fixture::observed("third").0, ["audio-p3", "video-p1"]);
        thread::sleep(Duration::from_millis(15));
        fixture::activity("third", 640);
        pump(context, || fixture::observed("third").1 == [640, 640, 1]);
        let active = host_item("third").unwrap();
        assert!(active.cache_activity_at > live.cache_activity_at);
        for bytes in [640, 400] {
            fixture::activity("third", bytes);
            pump(context, || true);
            let (tracks, counts) = fixture::observed("third");
            assert_eq!(tracks, ["audio-p3", "video-p1"]);
            assert_eq!(counts, [640, 640, 1]);
            assert_eq!(
                host_item("third").unwrap().cache_activity_at,
                active.cache_activity_at
            );
        }
        release.store(true, Ordering::Release);
        assert!(
            !serde_json::to_string(&live.cache_download_tracks)
                .unwrap()
                .contains("audio-p1")
        );
        let ready = committed(context, "third");
        assert_eq!(ready.selected_audio_variant_id, "p3_track_3");
        assert_eq!(ready.audio_variants.len(), 1);
        assert_eq!(ready.audio_variants[0]["id"], "p3_track_3");
        let directory = context.cache_root.join(ready.artifact_relative_directory);
        assert!(directory.join("audio-p3.m4a").is_file());
        assert!(!directory.join("audio-p1.m4a").exists());
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn renamed_tracks_keep_the_same_non_contiguous_ids_only_with_a_fresh_plan() {
    let original = media_fixture("holes.mkv");
    let mut sample = original.clone();
    for (before, after) in [(b"Voice 1", b"Solo #1"), (b"Voice 3", b"Solo #3")] {
        let i = sample
            .windows(before.len())
            .position(|part| part == before)
            .unwrap();
        sample[i..i + before.len()].copy_from_slice(after);
    }
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        song.add("renamed");
        let ready = committed(context, "renamed");
        assert_eq!(ready.audio_variants.len(), 2);
        for (track, page) in ready.audio_variants.iter().zip([1, 3]) {
            assert_eq!(track["id"], format!("p{page}_track_{page}"));
            assert_eq!(track["label"], format!("Solo #{page}"));
        }
    });
    // Simulate an in-place edit within one tick on a coarse-clock volume.
    // File ID, length and mtime still match, but this attempt used the
    // previous labels when it chose its streams.
    host_scenario(ready_network, |context| {
        let song = setup(context, &original);
        song.add("changed-plan");
        let file = song.source.clone();
        let replacement = sample.clone();
        let _hook = fixture::install(&context.cache_root, move |_, point| {
            if point == Point::Split {
                let modified = fs::metadata(&file).unwrap().modified().unwrap();
                let mut editor = fs::OpenOptions::new().write(true).open(&file).unwrap();
                std::io::Write::write_all(&mut editor, &replacement).unwrap();
                editor.set_modified(modified).unwrap();
                drop(editor);
                assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), modified);
            }
            assert_ne!(point, Point::Verify);
            Ok(())
        });
        pump(context, || {
            matches!(status("changed-plan").as_str(), "failed" | "ready")
        });
        let item = host_item("changed-plan").unwrap();
        assert_eq!(item.cache_status, "failed");
        assert_eq!(item.cache_message, "source_changed");
        assert!(item.artifact_set_id.is_empty() && item.audio_variants.is_empty());
        assert!(no_files(&context.cache_root.join("artifacts")));
        assert!(no_files(&context.cache_root.join(".staging")));
        assert_eq!(fs::read(song.source).unwrap(), sample);
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures, including generateLocalOnly"]
fn rejected_audio_is_absent_from_the_whole_group_without_renumbering() {
    for (name, pages) in [
        // Same sample tables and timestamps. Only two adjacent AAC packets
        // and a FLAC frame CRC differ, both on the packet-copy path.
        ("intact-copy.mp4", &[1, 2, 3][..]),
        ("damaged-copy.mp4", &[3][..]),
        ("reject-two.mkv", &[1, 3][..]),
        ("reject-first-two.mkv", &[3][..]),
        ("reject-gap.mkv", &[1, 3][..]),
        ("reject-all.mkv", &[][..]),
    ] {
        let sample = media_fixture(name);
        host_scenario(ready_network, |context| {
            let song = setup(context, &sample);
            song.add("rejected");
            if pages.is_empty() {
                pump(context, || {
                    matches!(status("rejected").as_str(), "failed" | "ready")
                });
                let item = host_item("rejected").unwrap();
                assert_eq!(item.cache_status, "failed");
                assert_eq!(item.cache_message, "unsupported_layout");
                assert!(item.artifact_set_id.is_empty());
                assert!(item.video_media_url.is_empty() && item.audio_variants.is_empty());
                assert!(no_files(&context.cache_root.join("artifacts")));
            } else {
                let item = committed(context, "rejected");
                let root = context.cache_root.join(&item.artifact_relative_directory);
                assert_eq!(fs::read_dir(&root).unwrap().count(), pages.len() + 1);
                assert_eq!(item.audio_variants.len(), pages.len(), "{name}");
                for (variant, &page) in item.audio_variants.iter().zip(pages) {
                    assert_eq!(variant["id"], format!("p{page}_track_{page}"));
                    assert_eq!(variant["page"], page);
                    assert!(root.join(format!("audio-p{page}.m4a")).is_file());
                }
                assert_eq!(item.selected_audio_variant_id, item.audio_variants[0]["id"]);
                with_app(|app| {
                    let group = app.local_artifact(&item).unwrap();
                    assert!(group.valid());
                    assert_eq!(group.audio.len(), pages.len());
                    for (sound, &page) in group.audio.iter().zip(pages) {
                        assert_eq!((sound.page, sound.stream_index), (page, page));
                        assert_eq!(sound.start_us, 0);
                        if name.ends_with("-copy.mp4") {
                            assert_eq!(sound.codec, if page == 2 { "flac" } else { "aac" });
                        }
                    }
                    if name == "reject-gap.mkv" {
                        // Dropping the earliest track must not leave a 400 ms
                        // delay in the picture or either of the two sounds.
                        assert!(group.video.first_frame_duration_us.unwrap() < 50_000);
                        assert!(
                            group
                                .audio
                                .iter()
                                .all(|t| t.codec == "flac" && t.duration_us < 2_100_000)
                        );
                    }
                    Ok(())
                })
                .unwrap();
            }
            assert_eq!(fs::read(song.source).unwrap(), sample);
            assert!(no_files(&context.cache_root.join(".staging")));
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures, including generateLocalOnly"]
fn aligned_outputs_retain_private_format_and_refuse_only_ineligible_cast_groups() {
    use crate::native_host::cast_session::test_pin_group;
    for (name, codec, audio, block) in [
        ("sound-late.mp4", "h264", "aac", None),
        ("picture-late.mp4", "h264", "aac", None),
        ("surround.mkv", "h264", "aac", None),
        ("lossless.mkv", "h264", "flac", None),
        ("hevc.mkv", "hevc", "aac", Some("video_codec")),
        ("av1.mkv", "av1", "aac", Some("video_codec")),
        ("portrait.mov", "hevc", "aac", Some("video_codec")),
        ("chroma.mkv", "h264", "aac", Some("video_chroma")),
        ("long-frame.mp4", "h264", "aac", Some("frame_too_long")),
    ] {
        let sample = media_fixture(name);
        host_scenario(ready_network, |context| {
            let song = setup(context, &sample);
            song.add("formats");
            let item = committed(context, "formats");
            let eligible = block.is_none();
            with_app(|app| {
                let group = app.local_artifact(&item).unwrap();
                assert!(group.valid(), "{name}");
                assert_eq!(group.video.codec, codec);
                assert_eq!(group.video.bit_depth, Some(8), "{name}");
                assert_eq!(group.audio[0].codec, audio, "{name}");
                assert_eq!(group.audio[0].start_us, 0);
                assert_eq!(group.video.start_us, 0);
                assert!(
                    group
                        .audio
                        .iter()
                        .all(|t| t.max_frame_duration_us.is_none())
                );
                if name == "long-frame.mp4" {
                    assert!(group.video.first_frame_duration_us.unwrap() < 50_000);
                    assert!(group.video.max_frame_duration_us.unwrap() > 5_000_000);
                }
                if name == "chroma.mkv" {
                    assert_eq!(group.video.pixel_format.as_deref(), Some("yuv444p"));
                }
                if name == "sound-late.mp4" {
                    assert!(group.audio[0].source_start_us > group.video.source_start_us + 550_000);
                    assert!(group.audio[0].duration_us > 12_500_000);
                }
                if name == "picture-late.mp4" {
                    assert!(group.video.source_start_us > group.audio[0].source_start_us + 650_000);
                    assert!(group.video.first_frame_duration_us.unwrap() > 700_000);
                }
                if name == "surround.mkv" {
                    assert_eq!(group.audio[0].channel_count, Some(2));
                }
                assert_eq!(group.cast_eligible, eligible);
                assert_eq!(group.cast_block_reason.map(|r| r.code()), block, "{name}");
                Ok(())
            })
            .unwrap();
            for l1 in [false, true] {
                let result = test_pin_group(&item, l1);
                if eligible {
                    result.unwrap();
                } else {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, "cast_local_only");
                    assert_eq!(error.status, 409);
                }
            }
            let snapshot = serde_json::to_string(&item).unwrap();
            for private in [
                "source_start_us",
                "pixel_format",
                "max_frame_duration_us",
                "cast_block_reason",
                "cast_eligible",
                "PRIVATE_INPUT.mp4/",
            ] {
                assert!(!snapshot.contains(private), "{private}");
            }
        });
    }
}

// Optional controls for reproducing the Windows comparison. This hook runs
// only in the test process, on the one-shot reader before it opens the file.
#[cfg(windows)]
fn comparison_priority() {
    use windows_sys::Win32::System::Threading::*;
    let mode = std::env::var("BILIKARA_TEST_LOCAL_PRIORITY").unwrap_or_else(|_| "normal".into());
    let before = fixture::reader_priority();
    assert_eq!(before.cpu, THREAD_PRIORITY_NORMAL);
    assert!(before.io > 0);
    let override_level = match mode.as_str() {
        "normal" => None,
        "cpu" => Some(THREAD_PRIORITY_BELOW_NORMAL),
        "background" => Some(THREAD_MODE_BACKGROUND_BEGIN),
        _ => panic!("unknown comparison priority"),
    };
    if let Some(level) = override_level {
        // SAFETY: only affect this fixture's current reader thread.
        assert_ne!(unsafe { SetThreadPriority(GetCurrentThread(), level) }, 0);
    }
    let actual = fixture::reader_priority();
    eprintln!("comparison-priority {mode} {} {}", actual.cpu, actual.io);
    if mode == "background" {
        assert_eq!(actual.io, 0);
    } else {
        assert_eq!(actual.io, before.io);
        assert_eq!(actual.cpu, override_level.unwrap_or(before.cpu));
    }
}

// Run in its own test process under native_host_local_cache.test.mjs. The
// network provider is synthetic, but the listener, media bodies, cache pump,
// app state, player claims and Web playback all use the desktop Host.
#[test]
#[ignore = "driven by the Chromium comparison in native_host_local_cache.test.mjs"]
fn loopback_comparison_host() {
    use std::io::{self, BufRead, Write};
    let _serial = download_hook::SERIAL.lock().unwrap();
    let _global = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap();
    let home = PathBuf::from(
        std::env::var_os("BILIKARA_TEST_LOCAL_COMPARISON_DIR").expect("use the Node driver"),
    );
    assert_eq!(std::env::var("BILIKARA_HOST").as_deref(), Ok("127.0.0.1"));
    assert_eq!(std::env::var("BILIKARA_PORT").as_deref(), Ok("0"));
    let data = home.join("data");
    fs::create_dir(&data).unwrap();
    let root = data.canonicalize().unwrap().join("cache");
    let companion = PathBuf::from(std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").unwrap());
    crate::media_routing::configure(crate::media_routing::Configuration {
        companion: Some(companion),
        ..Default::default()
    })
    .unwrap();
    let media = home.join("network");
    let installed = download_hook::install(root.clone(), move |d| {
        let video = fs::read(media.join("video.mp4")).unwrap();
        let audio = fs::read(media.join("audio.m4a")).unwrap();
        if d.item_id == "network-next" {
            let total = video.len() as u64 + audio.len() as u64;
            for chunk in 1..=90 {
                if d.cancel.load(Ordering::Acquire) {
                    return Outcome::Cancelled;
                }
                thread::sleep(Duration::from_millis(50));
                (d.progress)(total * chunk / 90);
            }
        }
        Outcome::Media(video, audio)
    });
    fs::create_dir_all(&root).unwrap();
    let _local = fixture::install(&root, move |_, point| {
        #[cfg(windows)]
        if point == Point::PrioritySet {
            comparison_priority();
        }
        // An unavailable extent between admission and the first few packets.
        // Sleep only on the reader. Real probing, splitting and cache writes
        // immediately follow and compete with playback on the same volume.
        if point == Point::Split {
            thread::sleep(Duration::from_millis(2700));
        }
        Ok(())
    });
    let assets = crate::native_host::desktop::asset_source(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../static"),
    )
    .unwrap();
    let seed = serde_json::from_value(json!({
        "session_users": ["Alice"], "session_started_at": now(),
        "session_played_file": "native.json", "updated_at": now()
    }))
    .unwrap();
    assert!(crate::initialize_native_host(&data, seed).error().is_none());
    let host = crate::native_host::start(
        &data,
        assets,
        true,
        Some("fixture-shutdown-capability".into()),
    )
    .unwrap();
    add_host_items(&[("network-current", 1)]).unwrap();
    let mut ready = fs::File::create_new(home.join("bootstrap.tmp")).unwrap();
    ready.write_all(host.bootstrap_url().as_bytes()).unwrap();
    drop(ready);
    fs::rename(home.join("bootstrap.tmp"), home.join("bootstrap")).unwrap();
    for line in io::stdin().lock().lines() {
        match line.unwrap().trim() {
            "download" => add_host_items(&[("network-next", 2)]).unwrap(),
            "stop" => break,
            _ => panic!("unexpected fixture step"),
        }
    }
    drop(host);
    drop(installed);
}
