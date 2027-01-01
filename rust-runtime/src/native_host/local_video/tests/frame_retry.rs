// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::super::{
    library::{Registration, register_file},
    worker,
};
use super::*;
use crate::{AppStateRequest, native_host::with_app};
use std::{sync::mpsc, thread};

pub(super) fn start(f: &Fixture) -> crate::app_state::AppState {
    let mut app = crate::app_state::AppState::default();
    let seed = serde_json::from_value(json!({
        "session_started_at":1.0,"session_played_file":"native.json","updated_at":1.0
    }))
    .unwrap();
    assert!(
        app.initialize_native_startup(&f.dir, seed)
            .error()
            .is_none()
    );
    assert!(app.commit_native_startup().error().is_none());
    app.local_video = Some(Library::load(&f.dir).unwrap());
    app
}

pub(super) fn registration(path: &Path) -> Registration {
    let grant = Grant::trial(Kind::Files, NativePath(path.into())).unwrap();
    let version = grant
        .live_version(&grant.open(&Locator::whole()).unwrap())
        .unwrap();
    let mut selected = Registration::checked(vec![grant], &[], &false.into()).unwrap();
    selected.file_version = Some(version);
    selected
}

#[derive(Clone, Default)]
pub(super) struct Frames {
    calls: Arc<AtomicUsize>,
    gate: Option<mpsc::Sender<&'static str>>,
    failures: usize,
    reason: Option<Reason>,
}

impl Probe for Frames {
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
        _: &File,
        _: u64,
        _: u64,
        _: u32,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, Reason> {
        let n = self.calls.fetch_add(1, Ordering::AcqRel);
        if n == 0
            && let Some(gate) = &self.gate
        {
            gate.send("reading").unwrap();
            let until = Instant::now() + Duration::from_secs(30);
            while !cancel.load(Ordering::Acquire) {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(5));
            }
            gate.send("cancelled").unwrap();
            return Err(Reason::ReadFailed);
        }
        if n < self.failures {
            return self.reason.map_or(Ok(None), Err);
        }
        Ok(Some(covers::jpg(16, 9, [50, 100, 200])))
    }
}

#[test]
fn preparing_the_same_mkv_interrupts_its_frame_then_idle_resumes_it() {
    let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let f = Fixture::new();
    let stop = initialize(&f);
    run_preparation(&f, &stop);
}

pub(super) struct Stop<'a>(&'a Path, pub(super) Arc<AtomicBool>);
impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.1.store(true, Ordering::Release);
        worker::close(self.0);
        crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    }
}
pub(super) fn initialize(f: &Fixture) -> Stop<'_> {
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    let seed = serde_json::from_value(json!({
        "session_users":["Alice"], "session_started_at":1.0,
        "session_played_file":"test.json", "updated_at":1.0
    }))
    .unwrap();
    assert!(
        crate::initialize_native_host(&f.dir, seed)
            .error()
            .is_none()
    );
    Stop(&f.dir, Arc::default())
}
fn run_preparation(f: &Fixture, stop: &Stop<'_>) {
    let path = f.source.join("slow.mkv");
    fs::write(&path, b"sample").unwrap();
    let (tx, rx) = mpsc::channel();
    let frames = Frames {
        gate: Some(tx),
        ..Default::default()
    };
    let selected = registration(&path);
    let id = with_app(|app| {
        app.local_video = Some(Library::load(&f.dir)?);
        let reply = register_file(app, &f.dir, selected)?;
        worker::ensure_for_test(
            app.local_library()?,
            f.dir.clone(),
            stop.1.clone(),
            frames.clone(),
        )?;
        Ok(reply["file_id"].as_str().unwrap().to_owned())
    })
    .unwrap();
    let signal = || rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(signal(), "reading");
    let (item_id, token) = with_app(|app| {
        let item = app.local_library()?.selection(&id)?;
        app.native_execute(AppStateRequest::AddItem {
            schema_version: 1,
            item,
            requester_user_id: None,
            requester_name: "Alice".into(),
            position: "tail".into(),
            reset_av_delay: false,
            allow_repeat: false,
            now: 2.0,
        })?;
        let current = app.native_core_snapshot()?.current_item.unwrap();
        let attempt = app
            .reserve_runtime_attempt(&current.id, &current.item_incarnation_id)
            .unwrap();
        assert!(app.local_scan_busy());
        Ok((current.id, attempt.cache_attempt_token))
    })
    .unwrap();
    assert_eq!(signal(), "cancelled");
    with_app(|app| {
        assert!(app.local_library()?.cover_id(&id, true).is_none());
        assert!(
            app.execute(AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id,
                cache_attempt_token: token,
                event: crate::app_state::CacheEvent::Failed {
                    message: "end of fixture".into()
                },
                now: 3.0
            })
            .error()
            .is_none()
        );
        assert!(!app.local_scan_busy());
        Ok(())
    })
    .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while with_app(|app| Ok(app.local_library()?.running)).unwrap() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(frames.calls.load(Ordering::Acquire), 2);
    assert!(Library::load(&f.dir).unwrap().cover_id(&id, true).is_some());
}

pub(super) fn tick(
    f: &Fixture,
    lib: &mut Library,
    probe: &dyn Probe,
    now: Instant,
) -> Result<(), Reason> {
    run(f, lib, probe, now, scan::FileReads::inline())
}

pub(super) fn run(
    f: &Fixture,
    lib: &mut Library,
    probe: &dyn Probe,
    now: Instant,
    reads: scan::FileReads,
) -> Result<(), Reason> {
    let mut work = lib.next_at(now).expect("missing automatic retry");
    // next_at advances the scheduler clock, not the real clock used to
    // wait for a file's second observation.
    if work.recheck.is_some() {
        work.recheck = Some(Instant::now());
    }
    let mut store = super::super::cover::Store::open(&f.dir);
    store.prepare(&mut work, |_| Ok(())).unwrap();
    let result = scan::run_with(
        &work,
        probe,
        reads,
        Duration::ZERO,
        || Ok(()),
        |mut batch| {
            store.stage(&work, &mut batch);
            lib.merge(&work, batch)
        },
    );
    lib.save_scan(&f.dir, &work).unwrap();
    lib.finish(&work, result).unwrap();
    result
}

#[test]
fn a_transient_frame_failure_is_retried_for_a_folder_and_for_one_file() {
    for single in [false, true] {
        let f = Fixture::new();
        let path = f.source.join("slow.mkv");
        fs::write(&path, b"sample").unwrap();
        let mut lib = f.library(&[if single { &path } else { &f.source }]);
        lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
        let probe = Frames {
            failures: 1,
            reason: Some(Reason::ReadFailed),
            ..Default::default()
        };
        tick(&f, &mut lib, &probe, Instant::now()).unwrap();
        assert_eq!(probe.calls.load(Ordering::Acquire), 1);
        assert!(lib.next().is_none());
        tick(
            &f,
            &mut lib,
            &probe,
            Instant::now() + Duration::from_secs(11),
        )
        .unwrap();
        assert_eq!(probe.calls.load(Ordering::Acquire), 2);
        assert!(
            lib.roots()
                .next()
                .unwrap()
                .1
                .index
                .values()
                .next()
                .unwrap()
                .image()
                .is_some()
        );
    }
}

#[test]
fn bounded_failures_report_only_a_code_and_reselection_can_try_again() {
    for (reason, code, attempts) in [
        (Some(Reason::ReadTimeout), "read_timeout", 4),
        (Some(Reason::BackendFailure), "backend_failure", 4),
        (Some(Reason::Decoder), "decoder", 1),
        (None, "no_frame", 1),
    ] {
        let f = Fixture::new();
        let path = f.source.join("private.mkv");
        fs::write(&path, b"sample").unwrap();
        let mut app = start(&f);
        let select = |app: &mut crate::app_state::AppState| {
            register_file(app, &f.dir, registration(&path)).unwrap()
        };
        let selected = select(&mut app);
        let probe = Frames {
            failures: attempts,
            reason,
            ..Default::default()
        };
        let lib = app.local_library().unwrap();
        let mut now = Instant::now();
        for delay in [10, 30, 90, 3600].into_iter().take(attempts) {
            let before = Instant::now();
            tick(&f, lib, &probe, now).unwrap();
            let gap = Duration::from_secs(delay);
            assert!(
                lib.next_at(before + gap - Duration::from_nanos(1))
                    .is_none()
            );
            now = Instant::now() + gap;
        }
        assert!(
            lib.next_at(Instant::now() + Duration::from_secs(3600))
                .is_none()
        );
        assert_eq!(probe.calls.load(Ordering::Acquire), attempts);
        assert_eq!(
            app.native_diagnostics()["last_local_video_cover_issue"],
            code
        );
        if attempts == 1 {
            let mut reopened = Library::load(&f.dir).unwrap();
            reopened.schedule(&reopened.ids(), &id().unwrap()).unwrap();
            tick(&f, &mut reopened, &probe, Instant::now()).unwrap();
            assert_eq!(probe.calls.load(Ordering::Acquire), 1);
            app.local_video = Some(reopened);
        }
        assert_eq!(select(&mut app), selected);
        let lib = app.local_library().unwrap();
        tick(&f, lib, &probe, Instant::now()).unwrap();
        assert!(
            lib.cover_id(selected["file_id"].as_str().unwrap(), true)
                .is_some()
        );
        assert_eq!(probe.calls.load(Ordering::Acquire), attempts + 1);
    }
}

#[test]
fn private_interruption_backoff_survives_backgrounding_and_checking_retries() {
    #[derive(Default)]
    struct Interrupted(AtomicUsize);
    impl Probe for Interrupted {
        fn probe(&self, _: &File, _: u64, _: u64, cancel: &AtomicBool) -> ProbeResult {
            if self.0.fetch_add(1, Ordering::Relaxed) < 3 {
                cancel.store(true, Ordering::Release);
            }
            ProbeResult::Checking
        }
    }
    let f = Fixture::new();
    let path = f.source.join("slow.mkv");
    fs::write(&path, b"sample").unwrap();
    let mut app = start(&f);
    let selected = register_file(&mut app, &f.dir, registration(&path)).unwrap();
    let lib = app.local_library().unwrap();
    let probe = Interrupted::default();
    for _ in 0..3 {
        let work = lib.next().unwrap();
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
        lib.finish(&work, Ok(())).unwrap();
    }
    let now = Instant::now();
    lib.foreground_at(now);
    assert!(lib.next_at(now + Duration::from_secs(9)).is_none());
    let idle = now + Duration::from_secs(10);
    let work = lib.next_at(idle).unwrap();
    // The phone leaves before this slow retry can begin. Resume the same
    // targeted read after the next quiet interval, not a new private scan.
    assert!(!lib.postpone(&work, idle).unwrap());
    lib.finish(&work, Ok(())).unwrap();
    assert!(lib.next_at(idle + Duration::from_secs(9)).is_none());
    tick(&f, lib, &probe, idle + Duration::from_secs(10)).unwrap();
    assert_eq!(probe.0.load(Ordering::Relaxed), 4);
    // Checking with no actual interruption uses bounded read backoff.
    assert!(lib.next().is_none());
    tick(
        &f,
        lib,
        &Frames::default(),
        Instant::now() + Duration::from_secs(10),
    )
    .unwrap();
    assert!(
        lib.cover_id(selected["file_id"].as_str().unwrap(), true)
            .is_some()
    );
}
