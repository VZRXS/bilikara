// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::local_video::pace::Step;
use crate::native_host::local_video::{self, Library};
use std::sync::atomic::AtomicU64;

struct Fixture {
    root: PathBuf,
    input: Input,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("cache-local-{}", getrandom::u64().unwrap()));
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();
        let source = root.join("PRIVATE_ORIGINAL.mp4");
        fs::write(&source, b"synthetic input").unwrap();
        local_video::register_sources(&data, &[&source]);
        let input = Library::test_library(&data).first_test_input();
        Self { root, input }
    }

    fn spec(&self, n: u64) -> CacheJobSpec {
        let mut item = self.input.item().unwrap();
        item.id = format!("local{n}");
        item.item_incarnation_id = format!("i-{:032x}-{n:016x}", 1);
        job(
            &item,
            self.input.revision(),
            &self.root,
            self.root
                .join("logs/local_split")
                .join(format!("{}.log", item.id)),
        )
        .unwrap()
    }

    fn window(&self, order: &[u64]) -> Window {
        let items: Vec<_> = order
            .iter()
            .map(|n| {
                let spec = self.spec(*n);
                (spec.item_id, spec.item_incarnation_id)
            })
            .collect();
        Window {
            current: items.first().map(|v| v.0.clone()),
            waiting: items.get(1).map(|v| v.0.clone()),
            items,
            ..Default::default()
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn reserve(id: &str, inc: &str) -> Result<CacheAttemptReservation, CacheRuntimeError> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let artifact = format!("a-{:032x}-{token:016x}", 1);
    Ok(CacheAttemptReservation {
        cache_attempt_token: token,
        item_id: id.into(),
        item_incarnation_id: inc.into(),
        artifact_relative_directory: format!("artifacts/{inc}/{artifact}"),
        artifact_set_id: artifact,
        refresh: false,
    })
}

#[test]
fn executor_and_credentials_cannot_be_used_as_a_wire_escape() {
    let fixture = Fixture::new();
    let mut spec = fixture.spec(1);
    let wire = json!({"media_source":spec.media_source,"item_id":spec.item_id,
        "item_incarnation_id":spec.item_incarnation_id,"bvid":"","video_page":0,
        "pages":[],"cache_root":spec.cache_root,"log_file":spec.log_file});
    assert!(!wire.to_string().contains("PRIVATE_ORIGINAL"));
    let mut supplied = wire.clone();
    supplied["executor"] = json!("local_split");
    assert!(serde_json::from_value::<CacheJobSpec>(supplied).is_err());
    let legacy = serde_json::from_value::<CacheJobSpec>(wire).unwrap();
    assert_eq!(
        validate_job_fields(&legacy).unwrap_err().kind,
        "missing_component"
    );
    assert!(validate_job_fields(&spec).is_ok());
    spec.cookie = "private".into();
    assert_eq!(
        validate_job_fields(&spec).unwrap_err().kind,
        "invalid_request"
    );
    spec.cookie.clear();
    spec.bvid = "BV1xx411c7mD".into();
    assert!(validate_job_fields(&spec).is_err());
    spec.bvid.clear();
    spec.log_file = fixture.root.join("native/local1.log");
    assert!(validate_job_fields(&spec).is_err());
}

fn submit(state: &mut RuntimeState, spec: CacheJobSpec) {
    CacheRuntime::submit_locked(state, spec, CacheJobPriority::Urgent, false, reserve).unwrap();
}

#[test]
fn five_jobs_are_local_only_and_follow_order_capacity_reentry_removal_and_stop() {
    for n in [1, 5] {
        let fixture = Fixture::new();
        let runtime = CacheRuntime::new_with_attempt_reserver(Arc::new(reserve)).unwrap();
        let mut state = lock_state(&runtime.shared);
        let now = Instant::now();
        let order = &[5, 3, 1, 4, 2][..n];
        for i in 1..=5 {
            submit(&mut state, fixture.spec(i));
        }
        Queue::refresh(&mut state, fixture.window(order), now);
        let ids: Vec<_> = order.iter().map(|i| format!("local{i}")).collect();
        assert_eq!(snapshot_locked(&state)["pending_ids"], json!(ids));
        assert_eq!(state.jobs.len(), n);
        assert!(
            state.urgent_queue.is_empty()
                && state.normal_queue.is_empty()
                && state.supplement_queue.is_empty()
        );
        assert!(state.manual_front.is_none() && state.queued_priorities.is_empty());
        assert_eq!(Queue::next(&mut state).unwrap(), "local5");
        queue_locked(&mut state, "local5", CacheJobPriority::Front);
        let reordered = &[4, 1, 2, 3, 5][..n];
        Queue::refresh(&mut state, fixture.window(reordered), now);
        if n == 1 {
            assert!(state.local.pending.is_empty());
            submit(&mut state, fixture.spec(4));
        }
        assert_eq!(Queue::next(&mut state).unwrap(), "local4");
        assert!(CacheRuntime::cancel_item_locked(
            &mut state, "local4", "removed"
        ));
        assert!(!state.local.pending.contains(&"local4".into()));
        submit(&mut state, fixture.spec(4));
        let old = state.jobs["local4"].generation;
        CacheRuntime::submit_locked(
            &mut state,
            fixture.spec(4),
            CacheJobPriority::Supplement,
            true,
            reserve,
        )
        .unwrap();
        assert_ne!(old, state.jobs["local4"].generation);
        assert_eq!(
            state
                .local
                .pending
                .iter()
                .filter(|id| *id == "local4")
                .count(),
            1
        );
        // Release only after blocking admissions. Let the real workers drain.
        Queue::refresh(
            &mut state,
            Window {
                current: None,
                unstable: true,
                ..fixture.window(reordered)
            },
            now,
        );
        drop(state);
        runtime.cancel_all("cache cleared");
        assert_eq!(runtime.snapshot()["pending_ids"], json!([]));
        assert_eq!(runtime.snapshot()["urgent_item_ids"], json!([]));
        runtime.shutdown();
        assert!(runtime.snapshot()["stopping"].as_bool().unwrap());
        assert!(runtime.workers.lock().unwrap().is_empty());
    }
}

#[test]
fn prefetch_yields_to_output_and_urgent_downloads_without_churning_on_short_holds() {
    let fixture = Fixture::new();
    let mut state = RuntimeState::default();
    let start = Instant::now();
    let busy = |unstable| Window {
        output_busy: true,
        unstable,
        ..fixture.window(&[1, 2, 3])
    };
    for id in [3, 2] {
        submit(&mut state, fixture.spec(id));
    }
    Queue::refresh(&mut state, busy(false), start);
    state.current_item_id = "network".into();
    state.urgent_queue.push_back("network".into());
    assert!(Queue::next(&mut state).is_none());
    state.urgent_queue.clear();
    assert_eq!(Queue::next(&mut state).as_deref(), Some("local2"));
    assert!(Queue::next(&mut state).is_none());
    let job = &state.jobs["local2"];
    let cancel = Arc::<AtomicBool>::default();
    state.active.insert(
        "local2".into(),
        ActiveJob {
            generation: job.generation,
            cache_attempt_token: job.cache_attempt_token,
            reservation: job.reservation.clone(),
            cancel: cancel.clone(),
            urgent: false,
        },
    );
    Queue::refresh(&mut state, busy(true), start);
    Queue::refresh(&mut state, busy(true), start + Duration::from_millis(999));
    assert!(!cancel.load(Ordering::Acquire));
    Queue::refresh(&mut state, busy(true), start + Duration::from_secs(1));
    assert!(cancel.load(Ordering::Acquire));
    state.active.clear();
    submit(&mut state, fixture.spec(2));
    Queue::refresh(&mut state, busy(false), start + Duration::from_millis(2999));
    assert!(Queue::next(&mut state).is_none());
    Queue::refresh(&mut state, busy(false), start + Duration::from_secs(3));
    assert_eq!(Queue::next(&mut state).as_deref(), Some("local2"));
    Queue::refresh(
        &mut state,
        fixture.window(&[1, 2, 3]),
        start + Duration::from_secs(3),
    );
    assert_eq!(Queue::next(&mut state).as_deref(), Some("local3"));
}

fn run(state: &mut RuntimeState, id: &str) -> Arc<AtomicBool> {
    assert_eq!(Queue::next(state).as_deref(), Some(id));
    let job = &state.jobs[id];
    let cancel = Arc::<AtomicBool>::default();
    let active = ActiveJob {
        generation: job.generation,
        cache_attempt_token: job.cache_attempt_token,
        reservation: job.reservation.clone(),
        cancel: cancel.clone(),
        urgent: false,
    };
    state.active.insert(id.into(), active);
    cancel
}

#[test]
fn a_split_waits_for_the_return_and_gives_up_after_half_an_hour() {
    const MINUTE: u64 = 60_000;
    let fixture = Fixture::new();
    let mut state = RuntimeState::default();
    let start = Instant::now();
    let at = |away, minutes| Window {
        away,
        uptime_ms: minutes * MINUTE,
        ..fixture.window(&[1, 2])
    };
    submit(&mut state, fixture.spec(1));
    submit(&mut state, fixture.spec(2));
    Queue::refresh(&mut state, at(false, 0), start);
    let cancel = run(&mut state, "local1");
    assert_eq!(state.local.step("local1"), Step::Visible);
    // Quick changes and absences below the limit do not add up. Nor does a
    // longer one count that is over when the stopped App looks again.
    for (away, minutes) in [(true, 1), (false, 2), (true, 3), (true, 32), (false, 40)] {
        Queue::refresh(&mut state, at(away, minutes), start);
        assert!(!cancel.load(Ordering::Acquire), "{minutes}");
        let step = if away { Step::Leave } else { Step::Visible };
        assert_eq!(state.local.step("local1"), step);
        assert!(!away || Queue::next(&mut state).is_none());
        assert_eq!(state.jobs.len(), 2);
    }
    Queue::refresh(&mut state, at(true, 50), start);
    Queue::refresh(&mut state, at(true, 79), start);
    assert!(!cancel.load(Ordering::Acquire));
    // The device may have slept. The runtime's own clock did not move.
    Queue::refresh(&mut state, at(true, 80), start);
    assert!(cancel.load(Ordering::Acquire));
    state.active.clear();
    // The Host asks again for a song without files. It waits in the queue.
    submit(&mut state, fixture.spec(1));
    Queue::refresh(&mut state, at(true, 90), start);
    assert!(Queue::next(&mut state).is_none());
    Queue::refresh(&mut state, at(false, 91), start);
    assert_eq!(Queue::next(&mut state).as_deref(), Some("local1"));
}

#[test]
fn a_player_that_catches_up_after_the_return_does_not_cost_the_next_song_its_work() {
    let fixture = Fixture::new();
    let mut state = RuntimeState::default();
    let start = Instant::now();
    submit(&mut state, fixture.spec(2));
    let at = |state: &mut RuntimeState, ms, away, unstable| {
        let window = Window {
            away,
            unstable,
            output_busy: true,
            ..fixture.window(&[1, 2])
        };
        Queue::refresh(state, window, start + Duration::from_millis(ms));
    };
    at(&mut state, 0, false, false);
    let cancel = run(&mut state, "local2");
    // The page seeks and fills its buffer again, twice in a row.
    for left in [1_000, 40_000] {
        at(&mut state, left, true, false);
        // The App was stopped in the meantime, or it was not.
        if left < 40_000 {
            at(&mut state, left + 20_000, true, true);
        }
        for ms in (20_200..29_000).step_by(200) {
            at(&mut state, left + ms, false, true);
            assert!(!cancel.load(Ordering::Acquire), "{ms}");
            assert_eq!(state.local.step("local2"), Step::Hold);
        }
        at(&mut state, left + 29_000, false, false);
    }
    // One that never recovers gets the disk to itself, as ever.
    at(&mut state, 80_000, true, true);
    at(&mut state, 80_200, false, true);
    at(&mut state, 90_000, false, true);
    assert!(!cancel.load(Ordering::Acquire));
    at(&mut state, 90_200, false, true);
    assert!(cancel.load(Ordering::Acquire));
}

#[test]
fn a_cast_in_the_background_prepares_the_current_song_and_the_next_only() {
    let fixture = Fixture::new();
    let mut state = RuntimeState::default();
    let start = Instant::now();
    let window = |order: &[u64], casting| Window {
        away: true,
        casting,
        ..fixture.window(order)
    };
    for id in [3, 2, 1] {
        submit(&mut state, fixture.spec(id));
    }
    Queue::refresh(&mut state, window(&[1, 2, 3], true), start);
    let current = run(&mut state, "local1");
    assert_eq!(state.local.step("local1"), Step::Always);
    // Casting ends in the background: the split waits. It is not lost.
    Queue::refresh(&mut state, window(&[1, 2, 3], false), start);
    assert_eq!(state.local.step("local1"), Step::Leave);
    assert!(!current.load(Ordering::Acquire));
    Queue::refresh(&mut state, window(&[1, 2, 3], true), start);
    assert_eq!(state.local.step("local1"), Step::Always);
    state.active.clear();
    state.jobs.remove("local1");
    let next = run(&mut state, "local2");
    assert_eq!(state.local.step("local2"), Step::Always);
    // A new order: what is no longer next must not keep the only worker.
    submit(&mut state, fixture.spec(1));
    Queue::refresh(&mut state, window(&[1, 3, 2], true), start);
    assert!(next.load(Ordering::Acquire));
    state.active.clear();
    state.jobs.remove("local1");
    state.local.pending.retain(|id| id != "local1");
    assert_eq!(Queue::next(&mut state).as_deref(), Some("local3"));
    submit(&mut state, fixture.spec(2));
    assert_eq!(Queue::next(&mut state), None);
}

#[test]
fn an_unknown_output_stops_a_prefetch_between_reads_and_never_restarts_it() {
    let fixture = Fixture::new();
    let mut state = RuntimeState::default();
    let start = Instant::now();
    submit(&mut state, fixture.spec(2));
    submit(&mut state, fixture.spec(3));
    let at = |state: &mut RuntimeState, ms, unsettled| {
        let window = Window {
            output_busy: true,
            unsettled,
            ..fixture.window(&[1, 2, 3])
        };
        Queue::refresh(state, window, start + Duration::from_millis(ms));
        state.local.step("local2")
    };
    at(&mut state, 0, false);
    let cancel = run(&mut state, "local2");
    // It comes and goes for a minute. The same split goes on every time.
    let steps: Vec<_> = (200..60_000)
        .step_by(200)
        .map(|ms| at(&mut state, ms, ms % 10_000 < 4_000 && ms % 1_000 < 600))
        .collect();
    assert_eq!(steps[0], Step::Hold);
    let held = steps.iter().filter(|step| **step == Step::Hold).count();
    assert!(held > 60 && held < steps.len() * 3 / 5, "{held}");
    assert!(!cancel.load(Ordering::Acquire));
    // Unknown for good: held for five seconds, and only the next song runs.
    assert_eq!(at(&mut state, 100_000, true), Step::Hold);
    assert_eq!(at(&mut state, 104_800, true), Step::Hold);
    assert_eq!(at(&mut state, 105_000, true), Step::Visible);
    state.active.clear();
    state.jobs.remove("local2");
    assert_eq!(Queue::next(&mut state), None);
}

#[test]
fn a_split_in_the_background_yields_to_the_player_of_the_host_as_on_the_screen() {
    let fixture = Fixture::new();
    let start = Instant::now();
    for away in [false, true] {
        let mut state = RuntimeState::default();
        let at = |state: &mut RuntimeState, ms: u64, unstable, unsettled| {
            let window = Window {
                away,
                casting: true,
                output_busy: true,
                unstable,
                unsettled,
                ..fixture.window(&[1, 2, 3])
            };
            Queue::refresh(state, window, start + Duration::from_millis(ms));
        };
        for id in [3, 2] {
            submit(&mut state, fixture.spec(id));
        }
        at(&mut state, 0, true, false);
        assert_eq!(Queue::next(&mut state), None, "{away}");
        at(&mut state, 1_800, false, false);
        assert_eq!(Queue::next(&mut state), None, "{away}");
        at(&mut state, 2_000, false, false);
        let cancel = run(&mut state, "local2");
        assert_eq!(state.local.step("local2"), Step::Always);
        // Only the next song, and it waits whenever the player needs the disk.
        assert_eq!(Queue::next(&mut state), None, "{away}");
        at(&mut state, 3_000, false, true);
        assert_eq!(state.local.step("local2"), Step::Hold, "{away}");
        at(&mut state, 5_000, false, false);
        assert_eq!(state.local.step("local2"), Step::Always, "{away}");
        at(&mut state, 6_000, true, false);
        assert_eq!(state.local.step("local2"), Step::Hold, "{away}");
        assert!(!cancel.load(Ordering::Acquire));
        at(&mut state, 7_000, true, false);
        assert!(cancel.load(Ordering::Acquire), "{away}");
    }
}

#[test]
fn a_song_that_goes_while_its_split_waits_is_cancelled_at_once() {
    let fixture = Fixture::new();
    let mut state = RuntimeState::default();
    let start = Instant::now();
    submit(&mut state, fixture.spec(1));
    Queue::refresh(&mut state, fixture.window(&[1, 2]), start);
    let cancel = run(&mut state, "local1");
    let left = |order: &[u64]| Window {
        away: true,
        ..fixture.window(order)
    };
    Queue::refresh(&mut state, left(&[1, 2]), start);
    assert!(!cancel.load(Ordering::Acquire));
    Queue::refresh(&mut state, left(&[2]), start);
    assert!(cancel.load(Ordering::Acquire));
}

#[test]
fn a_deferred_refresh_ends_on_window_exit_explicit_cancel_or_replacement() {
    let fixture = Fixture::new();
    for end in ["withdraw", "exit", "cancel", "clear", "replace"] {
        let mut state = RuntimeState::default();
        let start = Instant::now();
        let spec = fixture.spec(3);
        let blocked = Window {
            output_busy: true,
            ..fixture.window(&[1, 2, 3])
        };
        Queue::refresh(&mut state, blocked, start);
        Queue::request_refresh(&mut state, spec.clone(), Some(1)).unwrap();
        assert!(Queue::next(&mut state).is_none());
        assert!(state.local.pending.is_empty());
        assert!(state.jobs.is_empty());
        assert!(state.events.is_empty());
        assert_eq!(state.next_generation, 0);
        match end {
            "withdraw" => assert!(state.local.forget("local3")),
            "exit" => Queue::refresh(&mut state, fixture.window(&[1, 2]), start),
            "cancel" => assert!(CacheRuntime::cancel_item_locked(
                &mut state, "local3", "cleared"
            )),
            "clear" => state.local.clear(),
            _ => submit(&mut state, spec),
        }
        assert!(!state.local.forget("local3"), "{end}");
    }
}

#[test]
fn a_failed_local_worker_start_stops_and_joins_the_existing_three_workers() {
    let mut started = Vec::new();
    let stopped = Arc::new(AtomicU64::new(0));
    let result = CacheRuntime::with_worker_factory(Arc::new(reserve), |name, kind, shared| {
        if matches!(kind, WorkerKind::Local) {
            return Err(std::io::Error::other("cannot start local worker"));
        }
        started.push(name.to_owned());
        let stopped = stopped.clone();
        thread::Builder::new().spawn(move || {
            worker_loop(shared, kind);
            stopped.fetch_add(1, Ordering::Relaxed);
        })
    });
    assert!(matches!(result,Err(e) if e.kind=="thread"));
    assert_eq!(started, ["primary", "urgent", "supplement"]);
    assert_eq!(stopped.load(Ordering::Relaxed), 3);
}

#[test]
fn an_original_is_given_back_while_it_waits_and_accepted_again_only_unchanged() {
    use crate::experimental_libav::local_video::OriginalReads;
    use crate::native_host::{
        local_source::{self, Purpose},
        local_video::pace::{Original, Pace},
    };
    let fixture = Fixture::new();
    // The library behind this input is gone. Give the grant back to it.
    fixture.input.revoked.store(false, Ordering::Release);
    let source = fixture.root.join("PRIVATE_ORIGINAL.mp4");
    let pace = Pace::default();
    pace.set(Step::Always, true);
    let cancel = AtomicBool::new(false);
    let reads = std::sync::atomic::AtomicUsize::new(0);
    let before = || {
        reads.fetch_add(1, Ordering::AcqRel);
    };
    let original = Original::new(&fixture.input, &pace, &cancel, &before);
    let read = || {
        let mut text = String::new();
        original.read(&mut |mut file, base| {
            use std::io::{Read, Seek, SeekFrom};
            file.seek(SeekFrom::Start(base)).unwrap();
            Ok(file.read_to_string(&mut text).unwrap())
        })?;
        Ok::<_, crate::experimental_libav::local_video::LocalError>(text)
    };
    let browse = local_source::admission();
    assert!(browse.purpose == Purpose::Browse && !browse.crosses_departure);
    assert_eq!(read().unwrap(), "synthetic input");
    let split = local_source::admission();
    assert!(split.purpose == Purpose::Split && split.crosses_departure);
    // Of this thread only: a scan beside it stays under the strict rule.
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(local_source::admission().purpose, Purpose::Browse));
    });
    let away = |during: &dyn Fn()| {
        pace.set(Step::Leave, true);
        let count = reads.load(Ordering::Acquire);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(200));
                assert_eq!(reads.load(Ordering::Acquire), count);
                pace.set(Step::Always, true);
            });
            during();
            read()
        })
    };
    assert_eq!(away(&|| ()).unwrap(), "synthetic input");
    assert!(original.refused().is_none());
    // The same length and another content, while nobody holds the file.
    let changed = away(&|| {
        thread::sleep(Duration::from_millis(20));
        fs::write(&source, b"another content").unwrap();
    });
    // The handle that was open until the wait began must not serve it.
    assert!(changed.is_err());
    assert_eq!(original.refused(), Some(Reason::SourceChanged));
    pace.set(Step::Leave, true);
    cancel.store(true, Ordering::Release);
    assert!(read().is_err());
    assert_eq!(original.refused(), Some(Reason::Forbidden));
    // A grant taken back ends it as well, whatever its access may outlive.
    cancel.store(false, Ordering::Release);
    fixture.input.revoked.store(true, Ordering::Release);
    assert!(read().is_err());
    drop(original);
    assert_eq!(local_source::admission().purpose, Purpose::Browse);
}
