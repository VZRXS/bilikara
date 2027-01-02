// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One test process per wedged system call. The other tests must never
//! inherit exhausted process-wide slots or a detached, unreturning thread.
use super::*;
use crate::native_host::{self, local_video};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Command, Stdio},
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::GetThreadIOPendingFlag;

const BLOCK: &str = "BILIKARA_TEST_WEDGED_CANCEL";
const TRIAL: &str = "local-video-trial";
const CALL: &str = "cancel returned in us ";
const ENTERED: &str = "cancellation is blocked ";
static READING: AtomicBool = AtomicBool::new(false);
static RELEASED: Mutex<Vec<thread::ThreadId>> = Mutex::new(Vec::new());
static BLOCKED: Mutex<Vec<thread::ThreadId>> = Mutex::new(Vec::new());

fn selected(name: &str) -> bool {
    std::env::var(BLOCK).as_deref() == Ok(name)
}

fn park() -> ! {
    loop {
        thread::park();
    }
}

pub(super) fn in_source() {
    if thread::current().name() == Some(TRIAL) && selected(TRIAL) {
        READING.store(true, Ordering::Release);
        park();
    }
}

// Only the driver that has already seen shutdown or a timeout can let the
// stalled read return. Inline cancellation can never get that signal.
pub(super) fn release_cancellation() {
    let thread = thread::current();
    if thread.name().is_some_and(selected) && current().load(Ordering::Acquire) {
        let id = thread.id();
        wait(|| BLOCKED.lock().unwrap().contains(&id));
        RELEASED.lock().unwrap().push(id);
    }
}

pub(super) fn before_system_call(target: &thread::JoinHandle<()>) -> bool {
    let Some(name) = target.thread().name().filter(|name| selected(name)) else {
        return false;
    };
    let id = target.thread().id();
    eprintln!("{ENTERED}{id:?}");
    BLOCKED.lock().unwrap().push(id);
    if name == TRIAL || name == PRIVATE {
        park();
    }
    while !RELEASED.lock().unwrap().contains(&id) {
        thread::sleep(Duration::from_millis(5));
    }
    true
}

pub(super) fn returned(target: &thread::JoinHandle<()>, elapsed: Duration) {
    if target.thread().name().is_some_and(selected) {
        eprintln!("{CALL}{} {:?}", elapsed.as_micros(), target.thread().id());
    }
}

fn wait(ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "reader fixture did not reach its gate"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

// Exercise the real callers, including private ones, with their normal
// ownership and publication checks. Only the Windows syscall is replaced.
// An inline cancellation cannot reach CALL. Bound the child in that case.
fn isolated(name: &str, test: &str) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    if name == "local-video-read" {
        command.env("BILIKARA_GATCHA_SNAPSHOT_ENABLED", "0");
    }
    let mut child = command
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(BLOCK, name)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The enumerator child also waits for a fresh Host's low-priority
    // scan (up to 90 s), after checking that the old coordinator exited.
    // The cancellation calls themselves retain the same one-second limit.
    let watchdog = if name == "local-video-read" {
        45 + 90
    } else {
        45
    };
    let deadline = Instant::now() + Duration::from_secs(watchdog);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("caller or process exit blocked in {test}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let finished = child.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&finished.stdout);
    let err = String::from_utf8_lossy(&finished.stderr);
    assert!(
        finished.status.success() && out.contains("1 passed") && !err.contains("panicked at"),
        "{out}\n{err}"
    );
    if name == "real-pipe" {
        return;
    }
    let blocked = err
        .lines()
        .filter_map(|line| line.strip_prefix(ENTERED))
        .collect::<Vec<_>>();
    let returned = err
        .lines()
        .filter_map(|line| line.strip_prefix(CALL))
        .map(|value| {
            let (us, id) = value.split_once(' ').unwrap();
            (id, us.parse::<u128>().unwrap())
        })
        .collect::<Vec<_>>();
    // A restarted Host can spawn another reader with the very same name.
    // Every wedged call must have a return in its *own* caller.
    assert!(!blocked.is_empty(), "{out}\n{err}");
    for id in &blocked {
        assert!(
            returned.iter().any(|(target, _)| target == id),
            "{out}\n{err}"
        );
    }
    let times: Vec<_> = returned.iter().map(|(_, us)| *us).collect();
    assert!(times.iter().all(|&us| us < 1_000_000), "{test}: {times:?}");
    eprintln!("{test} cancellation (us) {times:?}");
}

const HERE: &str = "native_host::local_video::readers::windows_tests::";

#[test]
fn host_exits_with_a_blocked_trial_and_cancellation() {
    if !selected(TRIAL) {
        return isolated(
            TRIAL,
            &format!("{HERE}host_exits_with_a_blocked_trial_and_cancellation"),
        );
    }
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("blocked-trial-{}", local_video::id().unwrap()));
    let dir = home.join("data");
    fs::create_dir_all(&dir).unwrap();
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
    let seed = serde_json::from_value(json!({
        "session_started_at":1.0,"session_played_file":"native.json","updated_at":1.0
    }))
    .unwrap();
    assert!(crate::initialize_native_host(&dir, seed).error().is_none());
    let host =
        native_host::start(&dir, Arc::new(|_| None), true, Some("test-lease".into())).unwrap();
    let port = host.local_port();
    let source = home.join("PRIVATE-DIRECTORY");
    fs::create_dir(&source).unwrap();
    let path = local_video::test_path(&source);
    let request = thread::spawn(move || {
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        // Closing the listener may also close this response.
        let _ = client
            .post(format!("http://127.0.0.1:{port}/api/app/local-video"))
            .header("x-bilikara-shutdown-token", "test-lease")
            .json(&json!({"op":"offer","kind":"folder","path":path}))
            .send();
    });
    wait(|| READING.load(Ordering::Acquire));
    let shutdown = Instant::now();
    drop(host);
    crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
    eprintln!(
        "Host shutdown with a blocked trial took {:?}",
        shutdown.elapsed()
    );
    assert!(shutdown.elapsed() < Duration::from_secs(2));
    request.join().unwrap();
    wait(|| BLOCKED.lock().unwrap().len() == 1);
    assert_eq!(diagnostics().unwrap(), json!({"pending":1}));
    fs::remove_dir_all(home).unwrap();
    // Neither park() is released. The parent also verifies normal process exit.
}

#[test]
fn enumerator_cancellation_cannot_block_the_scan_coordinator() {
    isolated(
        "local-video-read",
        "native_host::local_video::worker::host_tests::host_closes_and_reopens_while_an_enumerator_still_holds_the_old_file",
    );
}

#[test]
fn probe_cancellation_cannot_block_the_directory_reader() {
    isolated(
        "local-video-file",
        "native_host::local_video::tests::stalls::two_wedged_handles_exhaust_the_budget_without_starting_a_third_or_hiding_successes",
    );
}

#[test]
fn split_cancellation_cannot_block_cache_shutdown() {
    isolated(
        "local-video-split",
        "native_host::cache::log_tests::local_split::blocked_reader_has_no_publication_right_after_shutdown_or_in_process_restart",
    );
}

fn check_archive(expected: Value) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let app = crate::app_state::AppState::default();
    let snapshot = app.native_diagnostics();
    assert_eq!(snapshot["local_video_cancel"], expected);
    let root = std::env::temp_dir().join(format!("reader-counts-{}", local_video::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let request = serde_json::from_value(json!({
        "app_home":root,"log_dir":root.join("logs"),"system":{},"tools_and_tasks":{},
        "cache_policy":{},"runtime_state":{"diagnostics":snapshot},"connectivity_override":{}
    }))
    .unwrap();
    let artifact = crate::diagnostics::build_diagnostic_artifact(&request).unwrap();
    fs::remove_dir_all(root).unwrap();
    let bytes = STANDARD
        .decode(&artifact.files["runtime-state.json"])
        .unwrap();
    let exported: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(exported["diagnostics"]["local_video_cancel"], expected);
    for private in ["PRIVATE-DIRECTORY", "PRIVATE-INPUT.mp4"] {
        assert!(!exported.to_string().contains(private));
        assert!(!artifact.markdown.contains(private));
    }
}

const PRIVATE: &str = r"PRIVATE-DIRECTORY\PRIVATE-INPUT.mp4";

#[test]
fn saturation_only_sets_the_flag_and_keeps_leases_and_anonymous_counts() {
    if !selected(PRIVATE) {
        return isolated(
            PRIVATE,
            &format!("{HERE}saturation_only_sets_the_flag_and_keeps_leases_and_anonymous_counts"),
        );
    }
    static FIRST: Budget = Budget::new();
    static OTHER: Budget = Budget::new();
    assert!(diagnostics().is_none());
    assert!(
        crate::app_state::AppState::default()
            .native_diagnostics()
            .get("local_video_cancel")
            .is_none()
    );
    let mut readers = Vec::new();
    for (i, budget) in [&FIRST, &OTHER, &FIRST, &OTHER].into_iter().enumerate() {
        let (release, gate) = mpsc::channel();
        let (lease, held) = mpsc::channel::<()>();
        let (started, reading) = mpsc::channel();
        let (leaving, exited) = mpsc::channel();
        let reader = budget
            .spawn_holding(PRIVATE, lease, move |cancel| {
                let _read = source_io().unwrap();
                started.send(()).unwrap();
                gate.recv().unwrap();
                assert!(cancel.load(Ordering::Acquire));
                leaving.send(()).unwrap();
            })
            .unwrap();
        reading.recv_timeout(Duration::from_secs(5)).unwrap();
        if i == 0 {
            reader.interrupt().store(true, Ordering::Release);
        }
        reader.cancel();
        assert!(reader.interrupt().load(Ordering::Acquire));
        reader.cancel();
        drop(reader);
        // The two slots are process-wide. Explicit cancellation and Drop
        // on the same reader cannot charge a second slot or fallback.
        wait(|| BLOCKED.lock().unwrap().len() == (i + 1).min(2));
        assert!(matches!(held.try_recv(), Err(mpsc::TryRecvError::Empty)));
        readers.push((release, held, exited));
    }
    assert_eq!((FIRST.active(), OTHER.active()), (2, 2));
    assert!(matches!(
        FIRST.spawn("third", |_| {}),
        Err(Reason::ReadTimeout)
    ));
    let expected = json!({"pending":2,"saturated":2});
    check_archive(expected.clone());
    for (i, (release, lease, leaving)) in readers.into_iter().enumerate() {
        release.send(()).unwrap();
        leaving.recv_timeout(Duration::from_secs(5)).unwrap();
        // Only the two attempts that fell back to the flag can leave.
        if i < 2 {
            assert!(matches!(lease.try_recv(), Err(mpsc::TryRecvError::Empty)));
        } else {
            assert!(matches!(
                lease.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ));
        }
    }
    assert_eq!((FIRST.active(), OTHER.active()), (1, 1));
    assert_eq!(diagnostics(), Some(expected));
    cleanup_failed();
    check_archive(json!({"pending":2,"saturated":2,"staging_cleanup_failed":1}));
}

#[test]
fn a_late_drop_does_not_cancel_staging_lease_cleanup() {
    struct Lease(mpsc::Sender<()>, mpsc::Receiver<()>);
    impl Drop for Lease {
        fn drop(&mut self) {
            let _ = self.0.send(());
            let _ = self.1.recv_timeout(Duration::from_secs(10));
        }
    }
    static READS: Budget = Budget::new();
    let (enter, cleanup) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (send, probe) = mpsc::channel();
    let reader = READS
        .spawn_holding("lease-cleanup", Lease(enter, gate), move |_| {
            send.send(observe()).unwrap();
        })
        .unwrap();
    cleanup.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(READS.active(), 0);
    assert!(!reader.finished());
    reader.cancel();
    let observed = probe.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(observed(), Some(false));
    release.send(()).unwrap();
    wait(|| reader.finished());
}

pub(super) fn cancel_real_pipe() {
    if !selected("real-pipe") {
        return isolated(
            "real-pipe",
            "native_host::local_video::readers::tests::cancelling_after_an_interrupt_still_cancels_the_system_read",
        );
    }
    // More cancellations than slots: a completed helper must return its
    // permit even if this process keeps running.
    for _ in 0..3 {
        cancel_pending_read();
    }
}

fn cancel_pending_read() {
    static READS: Budget = Budget::new();
    let (mut input, writer) = std::io::pipe().unwrap();
    let (reply, result) = mpsc::channel();
    let reading = Arc::<AtomicBool>::default();
    let entered = reading.clone();
    let reader = READS
        .spawn("fixture-blocked", move |_| {
            let result = {
                let _read = source_io().unwrap();
                entered.store(true, Ordering::Release);
                input.read(&mut [0])
            };
            let _ = reply.send(result);
        })
        .unwrap();
    // The pending flag covers the whole thread, including startup I/O.
    // First identify this pipe read, then wait until it is in the kernel.
    wait(|| {
        if !reading.load(Ordering::Acquire) {
            return false;
        }
        let mut pending = 0;
        // SAFETY: reader owns the live thread handle and pending is writable.
        unsafe {
            GetThreadIOPendingFlag(reader.handle.as_raw_handle(), &mut pending) != 0 && pending != 0
        }
    });
    reader.interrupt().store(true, Ordering::Release);
    let start = Instant::now();
    reader.cancel();
    assert!(start.elapsed() < Duration::from_secs(1));
    let first = result.recv_timeout(Duration::from_secs(3));
    let still_cancelling = diagnostics().is_some_and(|d| d["pending"] == 1);
    // A driver may be holding both syscalls. Always retain a way to close
    // the writer even when the cancellation itself never returns.
    drop(writer);
    match first {
        Ok(Err(e)) => assert_eq!(e.raw_os_error(), Some(995)), // ERROR_OPERATION_ABORTED
        Err(mpsc::RecvTimeoutError::Timeout) if still_cancelling => {
            let _ = result.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        other => panic!("missing system cancellation: {other:?}"),
    }
    wait(|| reader.finished() && windows::helpers() == 0);
    assert!(diagnostics().is_none());
}
