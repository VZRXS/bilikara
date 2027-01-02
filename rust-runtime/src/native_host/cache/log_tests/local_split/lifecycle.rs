// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Block only the synchronous reader. The real Host pump, serial split
//! worker, AppState attempts, reader budget and stage cleanup keep running.
use super::*;
use std::sync::mpsc;

struct Blocked {
    path: PathBuf,
    release: mpsc::Sender<()>,
}

impl Blocked {
    fn retire(self) {
        assert!(self.path.join("complete/video-p1.mp4").is_file());
        self.release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while self.path.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!self.path.exists());
    }
}

struct Gates {
    blocked: mpsc::Receiver<Blocked>,
    trace: Arc<Mutex<Vec<Point>>>,
    #[cfg(any(windows, target_os = "linux"))]
    priorities: Arc<Mutex<Vec<fixture::ReaderPriority>>>,
    _guard: fixture::Guard,
}

impl Gates {
    fn install(context: &HostContext, point: Point, limit: usize) -> Self {
        let (send, blocked) = mpsc::channel();
        let trace = Arc::new(Mutex::new(Vec::new()));
        let observed = trace.clone();
        #[cfg(any(windows, target_os = "linux"))]
        let priorities = Arc::new(Mutex::new(Vec::new()));
        #[cfg(any(windows, target_os = "linux"))]
        let levels = priorities.clone();
        let guard = fixture::install(&context.cache_root, move |path, p| {
            #[cfg(any(windows, target_os = "linux"))]
            if matches!(
                p,
                Point::BeforePriority | Point::PrioritySet | Point::Splitting | Point::Verifying
            ) {
                levels.lock().unwrap().push(fixture::reader_priority());
            }
            let block = {
                let mut events = observed.lock().unwrap();
                events.push(p);
                p == point && events.iter().filter(|e| **e == p).count() <= limit
            };
            if block {
                let (release, wait) = mpsc::channel();
                send.send(Blocked {
                    path: path.to_owned(),
                    release,
                })
                .unwrap();
                wait.recv_timeout(Duration::from_secs(40))
                    .map_err(|_| Reason::BackendFailure)?;
            }
            Ok(())
        });
        Self {
            blocked,
            trace,
            #[cfg(any(windows, target_os = "linux"))]
            priorities,
            _guard: guard,
        }
    }

    fn count(&self, point: Point) -> usize {
        self.trace
            .lock()
            .unwrap()
            .iter()
            .filter(|e| **e == point)
            .count()
    }

    fn next(&self) -> Blocked {
        self.blocked.recv_timeout(Duration::from_secs(8)).unwrap()
    }
}

fn remove_item(id: &str) {
    with_app(|app| {
        app.native_execute(AppStateRequest::RemoveItem {
            schema_version: 1,
            expected_queue_version: None,
            item_id: id.into(),
            reset_av_delay: false,
            now: 5.,
        })
    })
    .unwrap();
}

fn withdraw_prefetch() {
    let hold = || {
        let mut window = with_app(|app| Ok(app.local_cache_window())).unwrap();
        window.unstable = true;
        local::update(window).unwrap();
    };
    hold();
    thread::sleep(Duration::from_millis(1050));
    hold();
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn cancelled_readers_let_other_songs_run_but_never_reopen_or_publish_late() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let [a, b, c] = setup_files(context, &sample);
        let gates = Gates::install(context, Point::Publish, 2);
        let first = a.add("first");
        let second = b.add("second");
        let third = c.add("third");
        pump(context, || gates.count(Point::Publish) == 1);
        let old = gates.next();
        // The replacement must not open first again. Second can still
        // enter the reader even before first has returned.
        retry(context, &first, "", true).unwrap();
        pump(context, || {
            status("first") == "failed" && gates.count(Point::Publish) == 2
        });
        let other = gates.next();
        assert_eq!(host_item("first").unwrap().cache_message, "read_timeout");
        assert!(other.path.ends_with(
            Path::new(&second.item_incarnation_id).join(other.path.file_name().unwrap())
        ));
        retry(context, &second, "", true).unwrap();
        add_host_items(&[("network", 1)]).unwrap();
        pump(context, || {
            status("third") == "failed" && status("network") == "ready"
        });
        // Both permits are held. The unrelated job hits the budget. The
        // waiting song with its own stuck reader keeps its place instead.
        assert_eq!(host_item("third").unwrap().cache_message, "read_timeout");
        assert_eq!(status("second"), "queued");
        assert_eq!(gates.count(Point::Open), 2);
        assert_eq!(gates.count(Point::Published), 0);
        old.retire();
        // Releasing one permit unblocks a different source. Its predecessor
        // still owns the other complete stage and must clean only that stage.
        retry(context, &third, "", true).unwrap();
        let ready = committed(context, "third");
        assert_eq!(gates.count(Point::Published), 1);
        assert!(crate::cache_runtime::local_artifacts_ready(
            &context.cache_root,
            &ready
        ));
        for stale in [&first, &second] {
            assert!(host_item(&stale.id).unwrap().artifact_set_id.is_empty());
            assert!(no_files(
                &context
                    .cache_root
                    .join("artifacts")
                    .join(&stale.item_incarnation_id)
            ));
        }
        assert_eq!(status("second"), "queued");
        remove_item("first");
        pump(context, || status("second") == "failed");
        assert_eq!(host_item("second").unwrap().cache_message, "read_timeout");
        assert_eq!(gates.count(Point::Open), 3);
        other.retire();
        pump(context, || true);
        assert_eq!(gates.count(Point::Published), 1);
        retry(context, &second, "", false).unwrap();
        committed(context, "second");
        assert_eq!(gates.count(Point::Open), 4);
        assert_eq!(gates.count(Point::Published), 2);
        assert!(no_files(&context.cache_root.join(".staging")));
        for song in [a, b, c] {
            assert_eq!(fs::read(song.source).unwrap(), sample);
        }
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn stalled_prefetch_skips_the_same_file_and_wakes_on_release_without_another_tick() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let [a, b] = setup_files(context, &sample);
        add_host_items(&[("current", 1)]).unwrap();
        pump(context, || status("current") == "ready");
        let gates = Gates::install(context, Point::Publish, 3);
        let first = a.add("first");
        pump(context, || gates.count(Point::Publish) == 1);
        let old = gates.next();
        withdraw_prefetch();
        // Both an automatic re-admission and a second request for that same
        // source must wait. A different file can use the remaining permit.
        a.add("copy");
        let other = b.add("other");
        pump(context, || {
            assert_ne!(status("first"), "failed");
            assert_ne!(status("copy"), "failed");
            gates.count(Point::Publish) == 2
        });
        let neighbour = gates.next();
        assert!(
            neighbour
                .path
                .parent()
                .unwrap()
                .ends_with(&other.item_incarnation_id)
        );
        neighbour.release.send(()).unwrap();
        committed(context, "other");
        pump(context, || {
            status("first") == "queued" && status("copy") == "queued"
        });
        let waiting = host_item("first").unwrap();
        for _ in 0..5 {
            pump(context, || true);
            assert_eq!(
                host_item("first").unwrap().cache_activity_at,
                waiting.cache_activity_at
            );
            assert_eq!(status("copy"), "queued");
        }
        assert_eq!(gates.count(Point::Open), 2);
        assert_eq!(gates.count(Point::Published), 1);
        let old_path = old.path.clone();
        old.retire();
        // No pump, reorder or manual retry between release and actual I/O.
        let resumed = gates.next();
        assert_ne!(resumed.path, old_path);
        assert!(
            resumed
                .path
                .parent()
                .unwrap()
                .ends_with(&first.item_incarnation_id)
        );
        resumed.release.send(()).unwrap();
        committed(context, "first");
        committed(context, "copy");
        assert_eq!(gates.count(Point::Open), 4);
        assert_eq!(gates.count(Point::Published), 3);
        assert!(no_files(&context.cache_root.join(".staging")));
        assert_eq!(fs::read(a.source).unwrap(), sample);
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn removing_the_actual_grant_stops_the_reader_but_lan_and_other_roots_do_not() {
    let sample = media_fixture("single.mp4");
    for remove_active in [false, true] {
        host_scenario(ready_network, |context| {
            let [song, _] = setup_files(context, &sample);
            let data = context.directory.join("data");
            with_app(|app| {
                app.local_library()?.test_set_lan(&data, true);
                Ok(())
            })
            .unwrap();
            song.add("host");
            let gates = Gates::install(context, Point::Publish, 1);
            pump(context, || gates.count(Point::Publish) == 1);
            let read = gates.next();
            with_app(|app| {
                let library = app.local_library()?;
                assert!(library.lan_enabled());
                library.test_set_lan(&data, false);
                library.test_remove_grant(&data, usize::from(!remove_active));
                assert!(!library.lan_enabled());
                Ok(())
            })
            .unwrap();
            if remove_active {
                // Permission loss must settle before the old I/O returns.
                pump(context, || status("host") == "failed");
                assert_eq!(host_item("host").unwrap().cache_message, "permission_lost");
                read.retire();
                assert_eq!(gates.count(Point::Published), 0);
                assert!(no_files(&context.cache_root.join("artifacts")));
            } else {
                read.release.send(()).unwrap();
                committed(context, "host");
                assert_eq!(gates.count(Point::Published), 1);
            }
            assert!(no_files(&context.cache_root.join(".staging")));
            assert_eq!(fs::read(song.source).unwrap(), sample);
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn a_reader_started_at_the_waiting_head_keeps_its_priority_through_staging() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        add_host_items(&[("current", 1)]).unwrap();
        pump(context, || status("current") == "ready");
        let gates = Gates::install(context, Point::Split, 0);
        song.add("next");
        committed(context, "next");
        assert_eq!(gates.count(Point::Open), 1);
        assert_eq!(gates.count(Point::PromotionRequested), 0);
        #[cfg(any(windows, target_os = "linux"))]
        {
            let levels = gates.priorities.lock().unwrap();
            eprintln!("waiting head before, open, split, verify: {levels:?}");
            assert_eq!(levels.len(), 4);
            assert!(levels[0].io >= 0);
            #[cfg(windows)]
            {
                assert!(levels[0].io > 0);
                assert_eq!(levels[1], levels[0]);
            }
            #[cfg(target_os = "linux")]
            assert_eq!(levels[1].io, (2 << 13) | 7);
            assert_eq!(levels[2], levels[1]);
            assert_eq!(levels[3], levels[1]);
        }
    });
}

// Windows and macOS use their production decision. Linux can also replay
// that queue transition without requiring macOS scheduling APIs.
const CAN_PROMOTE_AT_HEAD: bool = cfg!(any(windows, target_os = "macos", target_os = "linux"));

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn promotion_restores_reader_priority_before_the_next_source_read_without_restarting() {
    check_promotion(Point::Split, CAN_PROMOTE_AT_HEAD);
    // Keep exercising Linux's own policy as well as the waiting-head case.
    #[cfg(target_os = "linux")]
    check_promotion(Point::Split, false);
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn promotion_restores_reader_priority_before_group_verification() {
    check_promotion(Point::Verify, CAN_PROMOTE_AT_HEAD);
}

fn check_promotion(gate: Point, promote_at_head: bool) {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        #[cfg(target_os = "linux")]
        if promote_at_head {
            fixture::promote_at_waiting_head();
        }
        add_host_items(&[("current", 1)]).unwrap();
        if promote_at_head {
            add_host_items(&[("ahead", 2)]).unwrap();
        }
        pump(context, || {
            status("current") == "ready" && (!promote_at_head || status("ahead") == "ready")
        });
        let gates = Gates::install(context, gate, 1);
        song.add("next");
        pump(context, || gates.count(gate) == 1);
        let read = gates.next();
        let window = with_app(|app| Ok(app.local_cache_window())).unwrap();
        assert_eq!(window.current.as_deref(), Some("current"));
        if promote_at_head {
            assert_eq!(window.waiting.as_deref(), Some("ahead"));
        }
        assert_eq!(gates.count(Point::PrioritySet), 1);
        assert_eq!(gates.count(Point::Promoted), 0);
        assert_eq!(gates.count(Point::PromotionRequested), 0);
        remove_item(if promote_at_head { "ahead" } else { "current" });
        pump(context, || gates.count(Point::PromotionRequested) == 1);
        let window = with_app(|app| Ok(app.local_cache_window())).unwrap();
        if promote_at_head {
            assert_eq!(window.current.as_deref(), Some("current"));
            assert_eq!(window.waiting.as_deref(), Some("next"));
        } else {
            assert_eq!(window.current.as_deref(), Some("next"));
        }
        read.release.send(()).unwrap();
        committed(context, "next");
        assert_eq!(gates.count(Point::Open), 1);
        assert_eq!(gates.count(Point::PromotionRequested), 1);
        assert_eq!(gates.count(Point::Promoted), 1);
        // Sample on the reader immediately after each checkpoint. A later
        // source callback or the final recheck must not mask a missed restore.
        #[cfg(any(windows, target_os = "linux"))]
        {
            let levels = gates.priorities.lock().unwrap();
            eprintln!(
                "{gate:?} head={promote_at_head} before, prefetch, split, verify: {levels:?}"
            );
            assert_eq!(levels.len(), 4);
            assert!(levels[0].io >= 0);
            assert_ne!(levels[1], levels[0]);
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL;
                assert_eq!(levels[1].io, levels[0].io);
                assert_eq!(levels[1].cpu, THREAD_PRIORITY_BELOW_NORMAL);
            }
            #[cfg(target_os = "linux")]
            assert_eq!(levels[1].io, (2 << 13) | 7); // IOPRIO_CLASS_BE, level 7
            if gate == Point::Split {
                assert_eq!(levels[2], levels[0], "priority at split entry");
            } else {
                assert_eq!(levels[2], levels[1], "still behind the waiting head");
            }
            assert_eq!(levels[3], levels[0], "priority at verification entry");
        }
        let trace = gates.trace.lock().unwrap();
        let at = |p| trace.iter().position(|&e| e == p).unwrap();
        let entered = if gate == Point::Split {
            Point::Splitting
        } else {
            Point::Verifying
        };
        assert!(
            at(gate) < at(Point::PromotionRequested)
                && at(Point::PromotionRequested) < at(Point::Promoted)
                && at(Point::Promoted) < at(entered),
            "{gate:?} promotion missed its checkpoint: {trace:?}"
        );
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn playback_holds_retire_running_and_queued_refreshes_then_resume_both_once() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        add_host_items(&[("current", 1)]).unwrap();
        song.add("next");
        song.add("later");
        let first = committed(context, "next");
        let second = committed(context, "later");
        let gates = Gates::install(context, Point::Split, 1);
        retry(context, &first, "", true).unwrap();
        let read = gates.next();
        retry(context, &second, "", true).unwrap();
        withdraw_prefetch();
        read.release.send(()).unwrap();
        let start = Instant::now();
        loop {
            crate::cache_runtime::process_cache_events(
                crate::cache_application::HostContract::Native,
                128,
            )
            .unwrap();
            if !with_app(|app| Ok(app.local_scan_busy())).unwrap() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(gates.count(Point::Open), 1);
        for old in [&first, &second] {
            assert_eq!(
                host_item(&old.id).unwrap().artifact_set_id,
                old.artifact_set_id
            );
            assert!(crate::cache_runtime::local_artifacts_ready(
                &context.cache_root,
                old
            ));
        }
        pump(context, || {
            [&first, &second].iter().all(|old| {
                let item = host_item(&old.id).unwrap();
                assert_eq!(item.cache_status, "ready");
                item.artifact_set_id != old.artifact_set_id
            })
        });
        assert_eq!(gates.count(Point::Open), 3);
        assert_eq!(gates.count(Point::Published), 2);
        assert!(!with_app(|app| Ok(app.local_scan_busy())).unwrap());
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn cancelling_a_coalesced_refresh_keeps_the_old_group_and_starts_the_next_request() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        for id in ["current", "next", "later"] {
            song.add(id);
        }
        let current = committed(context, "current");
        let old = committed(context, "next");
        let later = committed(context, "later");
        let token = || {
            with_app(|app| Ok(app.local_attempt_token(&old.id, &old.item_incarnation_id))).unwrap()
        };
        let previous = token().unwrap();
        let gates = Gates::install(context, Point::Split, 1);
        retry(context, &current, "", true).unwrap();
        let reader = gates.next();
        for item in [&old, &old, &later] {
            retry(context, item, "", true).unwrap();
        }
        let cancel = || {
            execute_cache_runtime(CacheRuntimeCommand::Cancel {
                item_id: old.id.clone(),
                reason: String::new(),
            })
            .unwrap()
        };
        assert_eq!(cancel()["cancelled"], true);
        assert_eq!(cancel()["cancelled"], false);
        reader.release.send(()).unwrap();
        pump(context, || {
            host_item("later").unwrap().artifact_set_id != later.artifact_set_id
        });
        assert_eq!(token(), Some(previous));
        assert_eq!(
            committed(context, &old.id).artifact_set_id,
            old.artifact_set_id
        );
        assert_eq!(gates.count(Point::Open), 2);
        assert_eq!(gates.count(Point::Published), 2);
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn waiting_refresh_uses_no_attempt_across_repeated_network_downloads() {
    let sample = media_fixture("single.mp4");
    let (finish, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    host_scenario(
        move |d| {
            (d.progress)(4096);
            if wait
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(8))
                .is_err()
            {
                return Outcome::Cancelled;
            }
            Outcome::Ready
        },
        move |context| {
            let song = setup(context, &sample);
            set_capacity(4);
            for id in ["current", "next", "later"] {
                song.add(id);
            }
            let current = committed(context, "current");
            committed(context, "next");
            let later = committed(context, "later");
            let gates = Gates::install(context, Point::Split, 1);
            retry(context, &current, "", true).unwrap();
            let reader = gates.next();
            let token = || {
                with_app(|app| Ok(app.local_attempt_token(&later.id, &later.item_incarnation_id)))
                    .unwrap()
                    .unwrap()
            };
            let previous = token();
            let unchanged = || {
                let live = host_item("later").unwrap();
                assert_eq!(token(), previous);
                assert_eq!(live.cache_activity_at, later.cache_activity_at);
                assert_eq!(live.artifact_set_id, later.artifact_set_id);
                assert_eq!(live.cache_status, "ready");
                assert_eq!(gates.count(Point::Open), 1);
            };
            // The serial worker cannot start 'later'. Each network job
            // independently closes then opens its admission window.
            retry(context, &later, "", true).unwrap();
            for (id, cid) in [("net1", 1), ("net2", 2), ("net3", 3)] {
                add_host_items(&[(id, cid)]).unwrap();
                pump(context, || {
                    host_item(id).unwrap().cache_download_current_bytes > 0
                });
                unchanged();
                finish.send(()).unwrap();
                pump(context, || status(id) == "ready");
                unchanged();
                remove_item(id);
            }
            reader.release.send(()).unwrap();
            pump(context, || {
                host_item("current").unwrap().artifact_set_id != current.artifact_set_id
                    && host_item("later").unwrap().artifact_set_id != later.artifact_set_id
            });
            assert_ne!(token(), previous);
            assert_eq!(gates.count(Point::Open), 2);
            assert_eq!(gates.count(Point::Published), 2);
            assert!(!with_app(|app| Ok(app.local_scan_busy())).unwrap());
        },
    );
}

/// Back on the screen, also after a failed assertion.
struct Screen;
impl Screen {
    fn leave() -> Self {
        local_video::source::foreground_for_test(false);
        Self
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        local_video::source::foreground_for_test(true);
    }
}

fn settle(context: &HostContext, time: Duration) {
    let end = Instant::now() + time;
    pump(context, || Instant::now() > end);
}

fn cast(on: bool) {
    with_app(|app| {
        let cast = &mut app.native().cast;
        (cast.connected, cast.output_enabled) = (on, on);
        Ok(())
    })
    .unwrap();
}

/// The finished tracks by name.
fn tracks(context: &HostContext, item: &PlaylistItem) -> Vec<(String, Vec<u8>)> {
    let dir = context
        .cache_root
        .join("artifacts")
        .join(&item.item_incarnation_id)
        .join(&item.artifact_set_id);
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            (name, fs::read(entry.path()).unwrap())
        })
        .collect();
    files.sort();
    assert!(files.len() > 1);
    files
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn only_the_split_of_the_original_advances_preparation_until_publication() {
    for name in ["single.mp4", "holes.mkv"] {
        let sample = media_fixture(name);
        host_scenario(ready_network, |context| {
            let song = setup(context, &sample);
            let (send, blocked) = mpsc::channel();
            let reads = AtomicUsize::new(0);
            let _hook = fixture::install(&context.cache_root, move |path, point| {
                // The timing measurement finishes before the first staging
                // group opens. Stop before its first and second source reads.
                if point == Point::Verify
                    || (point == Point::Read
                        && fs::read_dir(path).unwrap().next().is_some()
                        && reads.fetch_add(1, Ordering::Relaxed) < 2)
                {
                    let (release, wait) = mpsc::channel();
                    send.send(release).unwrap();
                    wait.recv_timeout(Duration::from_secs(15))
                        .map_err(|_| Reason::BackendFailure)?;
                }
                Ok(())
            });
            song.add("progress");
            pump(context, || status("progress") == "downloading");
            let stop = || {
                // Foreground changes also reach the reader through Host ticks.
                let end = Instant::now() + Duration::from_secs(8);
                let gate = loop {
                    assert!(Instant::now() < end && status("progress") == "downloading");
                    settle(context, Duration::from_millis(20));
                    if let Ok(gate) = blocked.try_recv() {
                        break gate;
                    }
                };
                settle(context, Duration::from_millis(450));
                let item = host_item("progress").unwrap();
                assert_eq!(item.cache_status, "downloading");
                (gate, item.cache_progress)
            };
            let (start, initial) = stop();
            assert!(
                fixture::observed("progress").1[0] > 0,
                "measurement read bytes"
            );
            assert_eq!(initial, 0., "{name}: measurement does not split the file");
            start.send(()).unwrap();
            let (middle, partial) = stop();
            assert!(partial > 0. && partial < 99., "{name}: {partial}");
            if name == "holes.mkv" {
                // The in-flight read can finish. On the next turn the reader
                // waits, and its heartbeat must keep the last real sample.
                let _screen = Screen::leave();
                let before = fixture::observed("progress").1[0];
                middle.send(()).unwrap();
                pump(context, || fixture::observed("progress").1[0] > before);
                let held = host_item("progress").unwrap();
                let counts = fixture::observed("progress").1;
                assert!(held.cache_progress >= partial && held.cache_progress < 99.);
                pump(context, || {
                    host_item("progress").unwrap().cache_activity_at > held.cache_activity_at
                });
                assert_eq!(fixture::observed("progress").1, counts);
                assert_eq!(
                    host_item("progress").unwrap().cache_progress,
                    held.cache_progress
                );
            } else {
                middle.send(()).unwrap();
            }
            let (verify, almost) = stop();
            assert_eq!(almost, 99., "{name}: unpublished tracks");
            verify.send(()).unwrap();
            assert_eq!(committed(context, "progress").cache_progress, 100.);
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn a_split_goes_on_after_every_absence_with_a_new_handle_and_the_same_bytes() {
    // One plain copy, one with gaps between its tracks, one converted sound.
    for name in ["single.mp4", "holes.mkv", "surround.mkv"] {
        let sample = media_fixture(name);
        host_scenario(ready_network, |context| {
            let [whole, broken] = setup_files(context, &sample);
            let item = whole.add("whole");
            let expected = tracks(context, &committed(context, &item.id));
            let (send, blocked) = mpsc::channel();
            let reads = Arc::new(AtomicUsize::new(0));
            let seen = reads.clone();
            let _hook = fixture::install(&context.cache_root, move |path, p| {
                if p != Point::Read {
                    return Ok(());
                }
                // From the first probe to the last part of the file.
                if [2, 4, 7, 11].contains(&seen.fetch_add(1, Ordering::AcqRel)) {
                    let (release, wait) = mpsc::channel();
                    let path = path.to_owned();
                    send.send(Blocked { path, release }).unwrap();
                    let _ = wait.recv_timeout(Duration::from_secs(20));
                }
                Ok(())
            });
            broken.add("broken");
            let (mut absences, mut progress, mut opened) = (0, 0., None);
            let end = Instant::now() + Duration::from_secs(60);
            while status("broken") != "ready" {
                assert!(Instant::now() < end && status("broken") != "failed");
                settle(context, Duration::from_millis(20));
                let Ok(read) = blocked.try_recv() else {
                    continue;
                };
                // The one read that is under way may end. Nothing follows it.
                let screen = Screen::leave();
                read.release.send(()).unwrap();
                settle(context, Duration::from_millis(300));
                let before = reads.load(Ordering::Acquire);
                settle(context, Duration::from_millis(700));
                assert_eq!(reads.load(Ordering::Acquire), before, "{name}");
                // Nobody holds the original now: it can be renamed and back.
                let aside = broken.source.with_extension("aside");
                fs::rename(&broken.source, &aside).unwrap();
                fs::rename(&aside, &broken.source).unwrap();
                let item = host_item("broken").unwrap();
                assert!(matches!(
                    item.cache_status.as_str(),
                    "pending" | "queued" | "downloading"
                ));
                assert!(item.cache_progress >= progress, "{name}");
                progress = item.cache_progress;
                assert_eq!(*opened.get_or_insert(read.path.clone()), read.path);
                drop(screen);
                absences += 1;
            }
            assert!(absences >= 2, "{name}: {absences}");
            assert_eq!(tracks(context, &host_item("broken").unwrap()), expected);
            assert!(no_files(&context.cache_root.join(".staging")));
            assert_eq!(fs::read(&broken.source).unwrap(), sample);
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn a_cast_prepares_two_songs_on_a_locked_phone_and_waits_once_it_ends() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let [a, b, c] = setup_files(context, &sample);
        cast(true);
        let gates = Gates::install(context, Point::Read, 1);
        a.add("now");
        b.add("next");
        c.add("later");
        pump(context, || gates.count(Point::Read) == 1);
        let read = gates.next();
        let screen = Screen::leave();
        // The cast ends while the phone is locked: from here it waits.
        cast(false);
        settle(context, Duration::from_millis(300));
        read.release.send(()).unwrap();
        settle(context, Duration::from_millis(300));
        let reads = gates.count(Point::Read);
        settle(context, Duration::from_millis(700));
        assert_eq!(gates.count(Point::Read), reads);
        assert_ne!(status("now"), "ready");
        cast(true);
        committed(context, "now");
        committed(context, "next");
        settle(context, Duration::from_millis(700));
        assert!(matches!(status("later").as_str(), "pending" | "queued"));
        assert_eq!(gates.count(Point::Split), 2);
        cast(false);
        drop(screen);
        committed(context, "later");
        assert_eq!(gates.count(Point::Split), 3);
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn a_locked_phone_prepares_while_a_cast_stands_aside_or_tries_again() {
    let sample = media_fixture("single.mp4");
    let between = |state: &str| {
        with_app(|app| {
            app.native().cast.test_between_outputs(state);
            Ok(())
        })
        .unwrap();
    };
    for state in ["aside", "retrying"] {
        host_scenario(ready_network, |context| {
            let [a, b, c] = setup_files(context, &sample);
            let gates = Gates::install(context, Point::Read, 1);
            between("waiting");
            let screen = Screen::leave();
            a.add("now");
            b.add("next");
            c.add("later");
            // Only a network is waited for: nothing begins.
            settle(context, Duration::from_millis(700));
            assert_eq!(gates.count(Point::Open), 0, "{state}");
            between(state);
            pump(context, || gates.count(Point::Read) == 1);
            let read = gates.next();
            // The same again in the middle of a split, which waits.
            between("waiting");
            settle(context, Duration::from_millis(300));
            read.release.send(()).unwrap();
            settle(context, Duration::from_millis(300));
            let reads = gates.count(Point::Read);
            settle(context, Duration::from_millis(700));
            assert_eq!(gates.count(Point::Read), reads, "{state}");
            assert_ne!(status("now"), "ready", "{state}");
            between(state);
            committed(context, "now");
            committed(context, "next");
            settle(context, Duration::from_millis(700));
            assert!(matches!(status("later").as_str(), "pending" | "queued"));
            // Both went on where they were.
            assert_eq!(gates.count(Point::Split), 2, "{state}");
            drop(screen);
            between("over");
            committed(context, "later");
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn a_waiting_split_ends_with_its_song_its_grant_or_its_file() {
    let sample = media_fixture("single.mp4");
    for end in ["song", "grant", "file"] {
        host_scenario(ready_network, |context| {
            let [song, _] = setup_files(context, &sample);
            song.add("now");
            let gates = Gates::install(context, Point::Split, 1);
            pump(context, || gates.count(Point::Split) == 1);
            let read = gates.next();
            let screen = Screen::leave();
            read.release.send(()).unwrap();
            settle(context, Duration::from_millis(400));
            assert!(read.path.exists());
            match end {
                "song" => {
                    with_app(|app| {
                        app.native_execute(AppStateRequest::RemoveItem {
                            schema_version: 1,
                            expected_queue_version: None,
                            item_id: "now".into(),
                            reset_av_delay: false,
                            now: 5.,
                        })
                    })
                    .unwrap();
                }
                "grant" => {
                    let data = context.directory.join("data");
                    with_app(|app| {
                        app.local_library()?.test_remove_grant(&data, 0);
                        Ok(())
                    })
                    .unwrap();
                    pump(context, || status("now") == "failed");
                    let item = host_item("now").unwrap();
                    assert_eq!(item.cache_message, "permission_lost");
                }
                _ => {
                    let mut other = sample.clone();
                    other.push(0);
                    fs::write(&song.source, other).unwrap();
                    drop(screen);
                    pump(context, || status("now") == "failed");
                    let item = host_item("now").unwrap();
                    assert_eq!(item.cache_message, "source_changed");
                    // Once from the open split and once from its fresh start.
                    assert_eq!(gates.count(Point::Split), 1);
                }
            }
            // Still away, except for the changed file.
            pump(context, || !read.path.exists());
            assert!(no_files(&context.cache_root.join(".staging")));
            assert!(no_files(&context.cache_root.join("artifacts")));
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn an_app_stopped_for_forty_minutes_goes_on_unless_the_file_was_changed() {
    let sample = media_fixture("single.mp4");
    for changed in [false, true] {
        host_scenario(ready_network, |context| {
            let song = setup(context, &sample);
            song.add("now");
            let gates = Gates::install(context, Point::Split, 1);
            pump(context, || gates.count(Point::Split) == 1);
            let read = gates.next();
            let screen = Screen::leave();
            read.release.send(()).unwrap();
            settle(context, Duration::from_millis(400));
            if changed {
                let mut other = sample.clone();
                other.push(0);
                fs::write(&song.source, other).unwrap();
            }
            // Nobody looks at the clock before the App is back.
            drop(screen);
            let mut window = with_app(|app| Ok(app.local_cache_window())).unwrap();
            window.uptime_ms += 40 * 60_000;
            let attempts = gates.count(Point::Validate);
            local::update(window).unwrap();
            assert!(read.path.exists());
            if changed {
                // A new attempt from the beginning, where every song is checked.
                pump(context, || status("now") == "failed");
                let item = host_item("now").unwrap();
                assert_eq!(item.cache_message, "source_changed");
                assert!(gates.count(Point::Validate) > attempts);
                assert!(no_files(&context.cache_root.join("artifacts")));
            } else {
                committed(context, "now");
                assert_eq!(gates.count(Point::Validate), attempts);
            }
            assert_eq!(gates.count(Point::Open), 1);
            assert!(!read.path.exists());
            assert!(no_files(&context.cache_root.join(".staging")));
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn a_read_that_the_system_ends_with_the_app_starts_over_and_is_no_failure() {
    let sample = media_fixture("single.mp4");
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        let splits = Arc::new(AtomicUsize::new(0));
        let count = splits.clone();
        let _hook = fixture::install(&context.cache_root, move |_, p| {
            if p == Point::Split && count.fetch_add(1, Ordering::AcqRel) == 0 {
                drop(Screen::leave());
                return Err(Reason::ReadFailed);
            }
            Ok(())
        });
        song.add("now");
        pump(context, || {
            assert_ne!(status("now"), "failed");
            status("now") == "ready"
        });
        assert_eq!(splits.load(Ordering::Acquire), 2);
        assert!(no_files(&context.cache_root.join(".staging")));
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn a_refresh_left_halfway_is_finished_once_after_the_return_and_the_old_group_plays_on() {
    let sample = media_fixture("single.mp4");
    // The split either waits, or the system ends its read with the App.
    for broken in [false, true] {
        host_scenario(ready_network, |context| {
            let song = setup(context, &sample);
            song.add("now");
            let old = committed(context, "now");
            let playable = || {
                let item = host_item("now").unwrap();
                assert_eq!(item.artifact_set_id, old.artifact_set_id);
                assert!(crate::cache_runtime::local_artifacts_ready(
                    &context.cache_root,
                    &item
                ));
            };
            let splits = Arc::new(AtomicUsize::new(0));
            let published = Arc::new(AtomicUsize::new(0));
            let (count, groups) = (splits.clone(), published.clone());
            let (send, blocked) = mpsc::channel();
            let _hook = fixture::install(&context.cache_root, move |path, p| {
                if p == Point::Published {
                    groups.fetch_add(1, Ordering::AcqRel);
                }
                if p == Point::Split && count.fetch_add(1, Ordering::AcqRel) == 0 {
                    let (release, wait) = mpsc::channel();
                    let path = path.to_owned();
                    send.send(Blocked { path, release }).unwrap();
                    let _ = wait.recv_timeout(Duration::from_secs(20));
                    if broken {
                        return Err(Reason::ReadFailed);
                    }
                }
                Ok(())
            });
            retry(context, &old, "", true).unwrap();
            pump(context, || splits.load(Ordering::Acquire) == 1);
            let read = blocked.recv_timeout(Duration::from_secs(8)).unwrap();
            let screen = Screen::leave();
            read.release.send(()).unwrap();
            settle(context, Duration::from_millis(700));
            assert_eq!(splits.load(Ordering::Acquire), 1);
            assert_eq!(published.load(Ordering::Acquire), 0);
            playable();
            drop(screen);
            pump(context, || {
                assert_ne!(status("now"), "failed");
                host_item("now").unwrap().artifact_set_id != old.artifact_set_id
            });
            // Nothing asks for it a second time.
            settle(context, Duration::from_millis(700));
            assert_eq!(splits.load(Ordering::Acquire), 1 + usize::from(broken));
            assert_eq!(published.load(Ordering::Acquire), 1);
            assert_eq!(fs::read(&song.source).unwrap(), sample);
            assert!(no_files(&context.cache_root.join(".staging")));
        });
    }
}
