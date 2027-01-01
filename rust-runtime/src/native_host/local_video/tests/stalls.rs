// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Real workers and deadlines. Advance simulated time only while a designated
//! probe is blocked, never while waiting for the OS to schedule a reader.
use super::super::{probe::Activity, worker};
use super::*;
use crate::native_host::with_app;
use std::{sync::Mutex, thread};

#[derive(Default)]
struct Clock {
    active: Option<Activity>,
    elapsed: Duration,
}

#[derive(Clone, Default)]
struct Fake {
    lengths: Arc<Mutex<Vec<u64>>>,
    stalls: Vec<usize>,
    ignore_cancel: bool,
    release: Arc<AtomicBool>,
    clock: Arc<Mutex<Clock>>,
    activity: Activity,
    progress: bool,
    finish_after: Option<Duration>,
}

impl Fake {
    fn calls(&self) -> Vec<u64> {
        self.lengths.lock().unwrap().clone()
    }

    fn tick(&self) -> Duration {
        let mut clock = self.clock.lock().unwrap();
        let Some(activity) = &clock.active else {
            return Duration::ZERO;
        };
        if self.progress {
            // Feed the actual monitor before its snapshot for this interval.
            activity.current().record_input_read(1);
        }
        let step = Duration::from_secs(10);
        clock.elapsed += step;
        if self.finish_after == Some(clock.elapsed) {
            clock.active = None;
            self.release.store(true, Ordering::Release);
        }
        step
    }

    fn timed_out(&self) {
        let mut clock = self.clock.lock().unwrap();
        assert!(clock.active.take().is_some());
        let limits = scan::Limits::default();
        let expected = if self.progress {
            limits.total
        } else {
            limits.idle
        };
        assert_eq!(clock.elapsed, expected);
    }
}

impl Probe for Fake {
    fn probe(&self, _: &File, _: u64, length: u64, cancel: &AtomicBool) -> ProbeResult {
        let index = {
            let mut seen = self.lengths.lock().unwrap();
            seen.push(length);
            seen.len()
        };
        if self.stalls.contains(&index) {
            if self.progress {
                self.activity.begin();
            }
            super::super::readers::stalled_source(|| {
                *self.clock.lock().unwrap() = Clock {
                    active: Some(self.activity.clone()),
                    elapsed: Duration::ZERO,
                };
                wait(|| {
                    self.release.load(Ordering::Acquire)
                        || (!self.ignore_cancel && cancel.load(Ordering::Acquire))
                });
            });
        }
        ProbeResult::Available {
            audio_tracks: Some(2),
            duration_ms: Some(length * 1000),
            video: None,
            picture: None,
        }
    }
}

fn six() -> (Fixture, Library) {
    let f = Fixture::new();
    for n in 1..=6 {
        fs::write(f.source.join(format!("song{n}.mp4")), vec![1; n]).unwrap();
    }
    let mut lib = f.library(&[&f.source]);
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    (f, lib)
}

fn simulated_clock(reads: &mut scan::FileReads, tick: impl Fn(bool) -> Duration + 'static) {
    let start = Instant::now();
    reads.test_elapsed = Some(Box::new(move |interrupted| {
        // A broken fixture (e.g. a probe that never starts) must still fail.
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "file worker stuck"
        );
        tick(interrupted)
    }));
}

fn pass(
    f: &Fixture,
    lib: &mut Library,
    adapter: &Fake,
    work: scan::Work,
) -> Result<(Instant, Instant), Reason> {
    wait_for_readers();
    let input = adapter.clone();
    let mut reads = scan::FileReads::new(
        move |activity| {
            Box::new(Fake {
                activity,
                ..input.clone()
            })
        },
        || {},
        scan::Limits::default(),
    );
    let clock = adapter.clone();
    simulated_clock(&mut reads, move |_| clock.tick());
    let outcome = scan::run_with(
        &work,
        adapter,
        reads,
        Duration::ZERO,
        || Ok(()),
        |batch| {
            if batch
                .changes
                .iter()
                .any(|change| matches!(change, scan::Change::RetryRead))
            {
                adapter.timed_out();
                // A cooperative reader needs to actually return its permit
                // before we simulate another 30 seconds on the next file.
                // Leave both wedged readers alive in the exhaustion test.
                if !adapter.ignore_cancel {
                    wait_for_readers();
                }
            }
            lib.merge(&work, batch)
        },
    );
    if !adapter.ignore_cancel || adapter.release.load(Ordering::Acquire) {
        wait_for_readers();
    }
    lib.save_scan(&f.dir, &work).unwrap();
    let before_finish = Instant::now();
    lib.finish(&work, outcome).unwrap();
    outcome.map(|()| (before_finish, Instant::now()))
}

fn retry(lib: &mut Library, (before, after): (Instant, Instant), seconds: u64) -> scan::Work {
    // finish() arms the retry. Bracket that call instead of assuming the
    // assertions and the intervening disk reload took less than one second.
    let delay = Duration::from_secs(seconds);
    assert!(
        lib.next_at(before + delay - Duration::from_millis(1))
            .is_none()
    );
    lib.next_at(after + delay).unwrap()
}

#[track_caller]
fn wait_for_readers() {
    wait(|| scan::FileReads::active_readers() == 0);
}

#[track_caller]
fn wait(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        // Only a deadlock guard. Elapsed wall time never simulates success.
        assert!(start.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn first_or_middle_file_can_time_out_and_recover_without_reprobing_any_neighbor() {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for n in [1, 3] {
        let (f, mut lib) = six();
        let backend = Fake {
            stalls: vec![n],
            ..Fake::default()
        };
        let work = lib.next().unwrap();
        let finish = pass(&f, &mut lib, &backend, work).unwrap();
        assert_eq!(backend.calls().len(), 6);
        let stalled = backend.calls()[n - 1];
        let title = format!("song{stalled}");
        let failed = first(&mut lib, &title);
        assert_eq!(failed["reason"], "read_failed");
        assert_eq!(lib.list()["roots"][0]["available"], 5);
        let mut loaded = Library::load(&f.dir).unwrap();
        assert_eq!(first(&mut loaded, &title), failed);
        let work = retry(&mut lib, finish, 10);
        pass(&f, &mut lib, &backend, work).unwrap();
        let row = first(&mut lib, &title);
        assert_eq!(row["file_id"], failed["file_id"]);
        assert_eq!(row["state"], "available");
        assert_eq!(lib.list()["roots"][0]["available"], 6);
        assert_eq!(backend.calls().len(), 7);
        assert_eq!(backend.calls()[6], stalled);
        assert!(
            lib.next_at(Instant::now() + Duration::from_secs(500))
                .is_none()
        );
    }
}

#[test]
fn repeated_read_timeouts_have_three_increasing_retry_intervals_and_then_stop() {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (f, mut lib) = six();
    let backend = Fake {
        stalls: vec![2, 7, 8, 9],
        ..Fake::default()
    };
    let work = lib.next().unwrap();
    let mut finish = pass(&f, &mut lib, &backend, work).unwrap();
    for delay in [10, 30, 90] {
        let work = retry(&mut lib, finish, delay);
        finish = pass(&f, &mut lib, &backend, work).unwrap();
        assert_eq!(lib.list()["roots"][0]["available"], 5);
    }
    assert_eq!(backend.calls().len(), 9);
    assert!(
        lib.next_at(Instant::now() + Duration::from_secs(500))
            .is_none()
    );
}

#[test]
fn three_consecutive_stalls_stop_the_source_and_its_completed_rows_survive() {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (f, mut lib) = six();
    let backend = Fake {
        stalls: vec![2, 3, 4],
        ..Fake::default()
    };
    let work = lib.next().unwrap();
    assert!(matches!(
        pass(&f, &mut lib, &backend, work),
        Err(Reason::Offline)
    ));
    assert_eq!(backend.calls().len(), 4);
    assert_eq!(lib.list()["roots"][0]["state"], "offline");
    assert!(
        lib.next_at(Instant::now() + Duration::from_secs(500))
            .is_none()
    );
    let stable = backend.calls()[0];
    let title = format!("song{stable}");
    let mut reopened = Library::load(&f.dir).unwrap();
    let before = first(&mut reopened, &title);
    assert_eq!(before["state"], "available");
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let work = lib.next().unwrap();
    pass(&f, &mut lib, &backend, work).unwrap();
    assert_eq!(first(&mut lib, &title), before);
    assert_eq!(lib.list()["roots"][0]["available"], 6);
    assert_eq!(backend.calls().iter().filter(|&&n| n == stable).count(), 1);
}

#[test]
fn progress_extends_the_idle_deadline_but_not_the_per_file_limit() {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(scan::Limits::default().idle, Duration::from_secs(30));
    assert_eq!(scan::Limits::default().total, Duration::from_secs(180));
    for succeeds in [true, false] {
        let (f, mut lib) = six();
        let backend = Fake {
            stalls: vec![3],
            progress: true,
            finish_after: succeeds.then_some(Duration::from_secs(70)),
            ..Fake::default()
        };
        let work = lib.next().unwrap();
        pass(&f, &mut lib, &backend, work).unwrap();
        assert_eq!(
            lib.list()["roots"][0]["available"],
            if succeeds { 6 } else { 5 }
        );
        assert_eq!(
            backend.clock.lock().unwrap().elapsed,
            Duration::from_secs(if succeeds { 70 } else { 180 })
        );
    }
}

#[test]
fn repeated_foreground_pauses_do_not_turn_three_slow_files_into_an_offline_source() {
    const PAUSES: usize = 10;
    const ACTIVE: Duration = Duration::from_secs(20);
    #[derive(Clone)]
    struct Interrupted {
        work: scan::Work,
        calls: Arc<[AtomicUsize; 3]>,
    }
    impl Probe for Interrupted {
        fn probe(&self, file: &File, offset: u64, length: u64, cancel: &AtomicBool) -> ProbeResult {
            if self.calls[length as usize - 1].fetch_add(1, Ordering::Relaxed) < PAUSES {
                self.work.pause_for_foreground();
                wait(|| cancel.load(Ordering::Acquire));
                ProbeResult::Checking
            } else {
                Fake::default().probe(file, offset, length, cancel)
            }
        }
    }

    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let limits = scan::Limits::default();
    assert!(ACTIVE * PAUSES as u32 > limits.total);
    let f = Fixture::new();
    let songs = ["first", "second", "third"];
    for (n, song) in songs.iter().enumerate() {
        fs::write(f.source.join(format!("{song}.mp4")), vec![1; n + 1]).unwrap();
    }
    let mut lib = f.library(&[&f.source]);
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let calls: Arc<[AtomicUsize; 3]> = Arc::default();
    let start = Instant::now();
    let mut pauses = 0;
    wait_for_readers();
    for pass in 0..=PAUSES {
        let work = lib.next_at(Instant::now() + ACTIVE).unwrap();
        let adapter = Interrupted {
            work: work.clone(),
            calls: calls.clone(),
        };
        let probe = adapter.clone();
        let mut reads = scan::FileReads::new(move |_| Box::new(probe.clone()), || {}, limits);
        simulated_clock(&mut reads, |interrupted| {
            if interrupted { ACTIVE } else { Duration::ZERO }
        });
        scan::run_with(
            &work,
            &adapter,
            reads,
            Duration::ZERO,
            || {
                if work.interrupt.load(Ordering::Acquire) {
                    pauses += 1;
                    work.resume_after_checkpoint();
                }
                Ok(())
            },
            |batch| lib.merge(&work, batch),
        )
        .unwrap();
        wait_for_readers();
        lib.save_scan(&f.dir, &work).unwrap();
        lib.finish(&work, Ok(())).unwrap();
        assert_eq!(
            lib.list()["roots"][0]["state"],
            if pass == PAUSES { "idle" } else { "queued" }
        );
        for song in songs {
            let row = first(&mut lib, song);
            assert_eq!(
                row["state"],
                if pass == PAUSES {
                    "available"
                } else {
                    "checking"
                }
            );
            assert!(row["reason"].is_null());
        }
    }
    assert_eq!(lib.list()["roots"][0]["available"], songs.len());
    assert!(lib.next_at(start + Duration::from_secs(500)).is_none());
    assert_eq!(pauses, PAUSES * songs.len());
    assert!(
        calls
            .iter()
            .all(|n| n.load(Ordering::Relaxed) == PAUSES + 1)
    );
    println!(
        "simulated read per interrupted attempt={ACTIVE:?} pauses={pauses} wall={:?} all available",
        start.elapsed()
    );
}

#[test]
fn short_gaps_complete_neighbors_and_the_slow_file_waits_for_continuous_idle() {
    struct ShortGaps {
        calls: std::cell::RefCell<Vec<u64>>,
        long_gap: std::cell::Cell<bool>,
    }
    impl Probe for ShortGaps {
        fn probe(&self, file: &File, offset: u64, length: u64, cancel: &AtomicBool) -> ProbeResult {
            let mut calls = self.calls.borrow_mut();
            calls.push(length);
            if length == calls[0] && !self.long_gap.get() {
                cancel.store(true, Ordering::Release);
                ProbeResult::Checking
            } else {
                Fake::default().probe(file, offset, length, cancel)
            }
        }
    }
    let f = Fixture::new();
    for n in 1..=6 {
        fs::write(f.source.join(format!("song{n}.mp4")), vec![1; n]).unwrap();
    }
    let single = f.base.join("another.mp4");
    fs::write(&single, [1; 7]).unwrap();
    let mut lib = f.library(&[&f.source, &single]);
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let probe = ShortGaps {
        calls: Default::default(),
        long_gap: false.into(),
    };
    let run = |lib: &mut Library, work: scan::Work| {
        scan::run(
            &work,
            &probe,
            Duration::ZERO,
            || {
                work.resume_after_checkpoint();
                Ok(())
            },
            |batch| lib.merge(&work, batch),
        )
        .unwrap();
        if work.resume.is_some() {
            // Leaving now adds no second entry for a file that waits already.
            assert!(!lib.postpone(&work, Instant::now()).unwrap());
        }
        lib.save_scan(&f.dir, &work).unwrap();
        lib.finish(&work, Ok(())).unwrap();
    };
    // Only the first file takes longer than a foreground gap. Each
    // other row and the next grant have priority over its first retry.
    for _ in 0..4 {
        let work = lib.next().unwrap();
        run(&mut lib, work);
    }
    let slow = probe.calls.borrow()[0];
    assert_eq!(probe.calls.borrow().len(), 9);
    assert_eq!(&probe.calls.borrow()[6..], &[7, slow, slow]);
    let title = format!("song{slow}");
    let waiting = first(&mut lib, &title);
    assert_eq!(waiting["state"], "checking");
    assert!(waiting["reason"].is_null());
    assert_eq!(lib.list()["roots"][0]["available"], 5);
    assert_eq!(first(&mut lib, "another")["state"], "available");
    let mut now = Instant::now();
    for _ in 0..40 {
        lib.foreground_at(now);
        now += Duration::from_secs(5);
        assert!(lib.next_at(now).is_none());
        assert!(lib.running);
    }
    assert_eq!(probe.calls.borrow().len(), 9);
    assert!(lib.next_at(now + Duration::from_secs(4)).is_none());
    probe.long_gap.set(true);
    let work = lib.next_at(now + Duration::from_secs(5)).unwrap();
    // A phone Host that is left right then keeps the file for the next
    // quiet time, not for the moment of the return.
    now += Duration::from_secs(5);
    assert!(!lib.postpone(&work, now).unwrap());
    lib.finish(&work, Ok(())).unwrap();
    assert!(lib.rest());
    assert_eq!(first(&mut lib, &title), waiting);
    now += Duration::from_secs(60);
    lib.foreground_at(now);
    assert!(lib.next_at(now + Duration::from_secs(9)).is_none());
    let work = lib.next_at(now + Duration::from_secs(10)).unwrap();
    assert_eq!(work.resume.as_ref().unwrap().len(), 1);
    run(&mut lib, work);
    let done = first(&mut lib, &title);
    assert_eq!(done["file_id"], waiting["file_id"]);
    assert_eq!(done["state"], "available");
    assert_eq!(lib.list()["roots"][0]["available"], 6);
    assert_eq!(probe.calls.borrow().len(), 10);
    assert!(lib.next_at(now + Duration::from_secs(500)).is_none());
    assert!(!lib.running);
}

#[test]
fn two_wedged_handles_exhaust_the_budget_without_starting_a_third_or_hiding_successes() {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (f, mut lib) = six();
    let backend = Fake {
        stalls: vec![2, 3],
        ignore_cancel: true,
        ..Fake::default()
    };
    let work = lib.next().unwrap();
    let outcome = pass(&f, &mut lib, &backend, work);
    assert_eq!(scan::FileReads::active_readers(), 2);
    backend.release.store(true, Ordering::Release);
    wait_for_readers();
    assert!(matches!(outcome, Err(Reason::ReadFailed)));
    assert_eq!(backend.calls().len(), 3);
    assert_eq!(lib.list()["roots"][0]["available"], 1);
    assert!(
        lib.next_at(Instant::now() + Duration::from_secs(500))
            .is_none()
    );
    assert_eq!(
        Library::load(&f.dir).unwrap().list()["roots"][0]["available"],
        1
    );
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let work = lib.next().unwrap();
    pass(&f, &mut lib, &backend, work).unwrap();
    assert_eq!(lib.list()["roots"][0]["available"], 6);
    assert_eq!(backend.calls().len(), 8);
}

#[test]
fn stopping_the_host_does_not_wait_on_a_wedged_file_or_publish_its_late_reply() {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shutdown = || {
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    };
    shutdown();
    wait_for_readers();
    let (f, lib) = six();
    let seed = serde_json::from_value(json!({
        "session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0
    }))
    .unwrap();
    assert!(
        crate::initialize_native_host(&f.dir, seed)
            .error()
            .is_none()
    );
    let backend = Fake {
        stalls: vec![1],
        ignore_cancel: true,
        ..Fake::default()
    };
    let stop = Arc::<AtomicBool>::default();
    with_app(|app| {
        app.local_video = Some(lib);
        worker::ensure_for_test(
            app.local_library()?,
            f.dir.clone(),
            stop.clone(),
            backend.clone(),
        )?;
        Ok(())
    })
    .unwrap();
    wait(|| backend.clock.lock().unwrap().active.is_some());
    let begin = Instant::now();
    stop.store(true, Ordering::Release);
    worker::close(&f.dir);
    shutdown();
    assert!(begin.elapsed() < Duration::from_secs(2));
    assert_eq!(scan::FileReads::active_readers(), 1);
    let saved = fs::read(f.dir.join(storage::TABLE)).unwrap();
    backend.release.store(true, Ordering::Release);
    wait_for_readers();
    assert_eq!(fs::read(f.dir.join(storage::TABLE)).unwrap(), saved);
    assert_eq!(
        Library::load(&f.dir).unwrap().list()["roots"][0]["available"],
        0
    );
}

#[test]
fn slow_private_mkv_keeps_its_frame_while_reads_are_progressing() {
    use super::super::library::register_file;
    struct Slow(Fake);
    impl Probe for Slow {
        fn probe(&self, _: &File, _: u64, _: u64, _: &AtomicBool) -> ProbeResult {
            ProbeResult::Available {
                audio_tracks: Some(2),
                duration_ms: Some(242000),
                video: Some(0),
                picture: None,
            }
        }
        fn thumbnail(
            &self,
            file: &File,
            offset: u64,
            length: u64,
            _: u32,
            cancel: &AtomicBool,
        ) -> Result<Option<Vec<u8>>, Reason> {
            self.0.probe(file, offset, length, cancel);
            Ok(Some(covers::jpg(16, 9, [50, 100, 200])))
        }
    }
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    wait_for_readers();
    let f = Fixture::new();
    let path = f.source.join("slow.mkv");
    fs::write(&path, b"sample").unwrap();
    let mut app = frame_retry::start(&f);
    let selected = register_file(&mut app, &f.dir, frame_retry::registration(&path)).unwrap();
    let fake = Fake {
        progress: true,
        stalls: vec![1],
        finish_after: Some(Duration::from_secs(60)),
        ..Default::default()
    };
    let input = fake.clone();
    let mut reads = scan::FileReads::new(
        move |activity| {
            Box::new(Slow(Fake {
                activity,
                ..input.clone()
            }))
        },
        || {},
        scan::Limits::default(),
    );
    let clock = fake.clone();
    simulated_clock(&mut reads, move |_| clock.tick());
    let lib = app.local_library().unwrap();
    frame_retry::run(&f, lib, &Slow(fake.clone()), Instant::now(), reads).unwrap();
    wait_for_readers();
    assert_eq!(fake.calls().len(), 1);
    assert_eq!(fake.clock.lock().unwrap().elapsed, Duration::from_secs(60));
    assert!(
        lib.cover_id(selected["file_id"].as_str().unwrap(), true)
            .is_some()
    );
}
