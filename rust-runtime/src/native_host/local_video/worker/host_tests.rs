// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Exercise the real Host, its startup worker and shutdown fence. Only the
//! filesystem wait is injected; no external share or picker is required.
use super::super::{
    desktop::{Grant, Kind, NativePath},
    id, library, storage,
};
use super::*;
use crate::native_host;
use serde_json::json;
use std::{fs, io::Read, sync::mpsc};

#[test]
fn host_closes_and_reopens_while_an_enumerator_still_holds_the_old_file() {
    // Keep the unrelated daily catalog download and CSV indexing out of
    // both Host lifetimes. Change the environment only in a child, never
    // for other tests. The Windows cancellation driver already does this.
    #[cfg(windows)]
    if std::env::var("BILIKARA_GATCHA_SNAPSHOT_ENABLED").as_deref() != Ok("0") {
        let test = thread::current();
        let finished = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                test.name().unwrap(),
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BILIKARA_GATCHA_SNAPSHOT_ENABLED", "0")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&finished.stdout);
        let err = String::from_utf8_lossy(&finished.stderr);
        assert!(
            finished.status.success() && out.contains("1 passed") && !err.contains("panicked at"),
            "{out}\n{err}"
        );
        return;
    }
    let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shutdown = || {
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    };
    shutdown();
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("library-stop-{}", id().unwrap()));
    let dir = home.join("data");
    let folder = home.join("PRIVATE_ROOT");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(
        dir.join("native-library-defaults.json"),
        br#"{"schema_version":1}"#,
    )
    .unwrap();
    fs::write(
        dir.join("gatcha_uids.json"),
        br#"{"schema_version":2,"uids":[],"profiles":{}}"#,
    )
    .unwrap();
    let song = folder.join("original.mp4");
    fs::write(&song, b"original").unwrap();
    let start = || {
        let seed = serde_json::from_value(json!({
            "session_started_at":1.0,"session_played_file":"native.json","updated_at":1.0
        }))
        .unwrap();
        assert!(crate::initialize_native_host(&dir, seed).error().is_none());
        native_host::start(&dir, Arc::new(|_| None), true, Some("test-lease".into())).unwrap()
    };
    let host = start();
    let list = || with_app(|app| Ok(app.local_library()?.list()["roots"][0].clone())).unwrap();
    let (release, blocked) = mpsc::channel();
    let blocked = Arc::new(std::sync::Mutex::new(blocked));
    let (entered, arrived) = mpsc::channel();
    let (coordinator, stopped) = mpsc::channel::<()>();
    let (done, retired) = mpsc::channel();
    let grant = Grant::trial(Kind::Tree, NativePath(folder)).unwrap();
    let picked = library::Registration::checked(vec![grant], &[], &AtomicBool::default()).unwrap();
    let registration = with_app(|app| {
        app.native().cast.owns_playback = true;
        ensure_with(
            app.local_library()?,
            dir.clone(),
            host.context.stop.clone(),
            move |input, output, permission| {
                // ensure_with owns the original sender and clones this
                // closure for the reader. Only the coordinator keeps it.
                drop(coordinator);
                // Match scan_source: report progress through the walk.
                // Only the actual open file should simulate a stalled read.
                let checkpoint = || {
                    output
                        .send(Event::Checkpoint)
                        .map_err(|_| Reason::SourceChanged)?;
                    permission.recv().map_err(|_| Reason::SourceChanged)
                };
                checkpoint().unwrap();
                let mut rejected = None;
                let outcome = input.grant.enumerate(checkpoint, |candidate| {
                    let file = input.grant.open(&candidate.locator)?;
                    super::super::readers::stalled_source(|| {
                        entered.send(input.cancel.clone()).unwrap();
                        // The test owns the only sender. A slow restart must
                        // not release the simulated syscall on a timer.
                        blocked.lock().unwrap().recv().unwrap();
                    });
                    let batch = scan::Batch {
                        changes: vec![scan::Change::Forget {
                            root_id: input.root_id.clone(),
                            path: candidate.locator.relative,
                        }],
                    };
                    rejected = Some((
                        input.cancel.load(Ordering::Acquire),
                        output.send(Event::Batch(batch)).is_err(),
                        file,
                    ));
                    Err(Reason::SourceChanged)
                });
                assert_eq!(outcome, Err(Reason::SourceChanged));
                done.send(rejected.unwrap()).unwrap();
            },
        )?;
        Ok(library::register(app, &dir, picked)?)
    })
    .unwrap();
    let root = || {
        let row = list();
        assert_eq!(row["root_id"], registration["root_ids"][0]);
        row
    };
    // Starting and draining the below-normal-priority reader can each
    // take many scheduler turns under load. These are fixture guards, not
    // the limits on shutdown or cancellation.
    const READER_GUARD: Duration = Duration::from_secs(45);
    // Pausing does not publish a revision. Wait for that actual state,
    // then let the reader enter the file before starting the shutdown clock.
    let until = Instant::now() + READER_GUARD;
    while root()["state"] != "paused" {
        assert!(Instant::now() < until, "scan never paused");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(root()["scanned"], 0);
    assert!(matches!(arrived.try_recv(), Err(mpsc::TryRecvError::Empty)));
    with_app(|app| {
        app.native().cast.owns_playback = false;
        Ok(())
    })
    .unwrap();
    let cancelled = arrived
        .recv_timeout(READER_GUARD)
        .unwrap_or_else(|e| panic!("old reader never entered the file: {e:?}, {}", root()));
    assert_eq!(list()["state"], "scanning");
    let begin = Instant::now();
    drop(host);
    let closed = begin.elapsed();
    shutdown();
    let total = begin.elapsed();
    assert!(
        total < Duration::from_secs(2),
        "Host drop {closed:?}, AppState shutdown {:?}, old reader cancelled: {}",
        total.saturating_sub(closed),
        cancelled.load(Ordering::Acquire)
    );
    assert!(storage::load(&dir).unwrap().roots[0].index_id.is_none());
    // Shutdown signals the coordinator but does not join it. It must
    // exit even while the source (and in the Windows child, cancellation)
    // is blocked. Never let the restarted scan stand in for this signal.
    assert_eq!(
        stopped.recv_timeout(Duration::from_secs(10)),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "coordinator did not return from cancellation"
    );
    assert!(cancelled.load(Ordering::Acquire));
    // The restarted Host performs a real, below-normal-priority scan and
    // stability check. Subscribe before inspecting state to avoid a lost
    // completion. The old reader stays wedged throughout this wait.
    let restarted = start();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        // Only the scan gets this scheduling allowance. Shutdown and
        // coordinator exit have already been checked with the file open.
        let until = tokio::time::Instant::now() + Duration::from_secs(90);
        loop {
            let changed = crate::app_state::native_session::state_changes().notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let row = root();
            match row["state"].as_str() {
                Some("idle") => {
                    assert_eq!(row["scanned"], 1);
                    break;
                }
                Some("queued" | "scanning" | "paused") => {}
                _ => panic!("restarted scan failed: {row}"),
            }
            tokio::time::timeout_at(until, changed)
                .await
                .unwrap_or_else(|_| panic!("restarted scan never finished: {row}"));
        }
    });
    assert!(matches!(retired.try_recv(), Err(mpsc::TryRecvError::Empty)));
    let saved = fs::read(dir.join(storage::TABLE)).unwrap();
    release.send(()).unwrap();
    let (cancelled, rejected, mut file) = retired
        .recv_timeout(READER_GUARD)
        .expect("old reader never returned the file");
    assert!(cancelled && rejected);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"original");
    drop(file);
    assert_eq!(list()["scanned"], 1);
    drop(restarted);
    shutdown();
    assert_eq!(fs::read(dir.join(storage::TABLE)).unwrap(), saved);
    assert_eq!(fs::read(song).unwrap(), b"original");
    fs::remove_dir_all(home).unwrap();
}
