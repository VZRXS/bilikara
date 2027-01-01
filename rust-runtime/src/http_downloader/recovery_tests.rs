// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::tests::{candidate, request, test_dir};
use super::*;
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;

const PART: usize = MULTIPART_SEGMENT_BYTES as usize;
const PREFIX: usize = 32768;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Slow,
    Reconnect,
    Silent,
    Flaky,
    Late,
    Shared,
    SoloDip,
    Crawling,
    TwoLate,
    TwoStalled,
    SingleFallback,
    SingleLimit,
    FirstByte,
    LargeCuts,
    Blocked,
    SlowWriter,
    Unsupported,
    FallbackNext,
    FallbackExhausted,
    FallbackCancel,
    Mixed,
    Cycling,
    Equal,
    Cut,
    Stalls,
    Reject,
    HelperFails,
    Cancel,
    Single,
    Failover,
    Bad,
}

#[derive(Default)]
struct Observed {
    ranges: Mutex<Vec<(String, usize, usize)>>,
    probes: Mutex<Vec<String>>,
    sent: AtomicUsize,
    attempts: AtomicUsize,
    closed: AtomicBool,
    requests: Mutex<Vec<Instant>>,
}

/// The pauses of a slow server. A system may end a short sleep much too late, the macOS runners of CI
/// by about 100 ms. The next pauses leave out what one took too long, so that the speed stays as planned.
#[derive(Default)]
struct Pace {
    late: Duration,
}

impl Pace {
    fn pause(&mut self, millis: u64) {
        let planned = Duration::from_millis(millis);
        let rest = planned.saturating_sub(self.late);
        self.late = self.late.saturating_sub(planned);
        if !rest.is_zero() {
            let started = Instant::now();
            thread::sleep(rest);
            self.late = started.elapsed().saturating_sub(rest);
        }
    }
}

fn serve_one(
    mut socket: TcpStream,
    state: &Observed,
    case: Case,
    data: &[u8],
) -> std::io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut pace = Pace::default();
    let mut reader = BufReader::new(&socket);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let route = line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .split('?')
        .next()
        .unwrap()
        .to_owned();
    let mut range = None;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some(raw) = line
            .trim()
            .to_ascii_lowercase()
            .strip_prefix("range: bytes=")
        {
            let (a, b) = raw.split_once('-').unwrap();
            range = Some((a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
        }
    }
    let len = data.len();
    let Some((start, end)) = range else {
        let request_number = {
            let mut probes = state.probes.lock().unwrap();
            probes.push(route.clone());
            probes.len()
        };
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
        )?;
        // The initial GET only establishes the length. Subsequent GETs
        // without Range must each restart at byte zero.
        if request_number > 1 {
            match case {
                Case::Unsupported => socket.write_all(data)?,
                Case::FallbackNext | Case::FallbackCancel if route == "/full2" => {
                    socket.write_all(data)?;
                }
                Case::FallbackNext | Case::FallbackExhausted | Case::FallbackCancel => {
                    socket.write_all(&[0xa7; PREFIX])?;
                }
                _ => {}
            }
        }
        return Ok(());
    };
    state
        .ranges
        .lock()
        .unwrap()
        .push((route.clone(), start, end));
    if route.starts_with("/denied")
        || case == Case::Bad
        || (case == Case::Failover && route == "/main" && start >= PART)
    {
        return socket.write_all(
            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    }
    if route.starts_with("/full") {
        return write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
        );
    }
    let total = len + usize::from(route == "/length");
    let first = start + usize::from(route == "/range");
    let body = &data[start..=end];
    write!(
        socket,
        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {first}-{end}/{total}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if route == "/length" || route == "/range" {
        return socket.write_all(&[0; PREFIX]);
    }
    if route == "/different" {
        return socket.write_all(&vec![0xa7; body.len()]);
    }
    let write_bytes = |out: &mut TcpStream, bytes: &[u8]| -> std::io::Result<()> {
        out.write_all(bytes)?;
        state.sent.fetch_add(bytes.len(), Ordering::Relaxed);
        Ok(())
    };
    if case == Case::Cycling && start >= PART {
        state.requests.lock().unwrap().push(Instant::now());
        if start < PART + 2048 {
            return write_bytes(&mut socket, &body[..1024]);
        }
    }
    if route == "/delay" {
        thread::sleep(Duration::from_secs(4));
    }
    if case == Case::LargeCuts {
        return write_bytes(&mut socket, &body[..body.len().min(1024 * 1024)]);
    }
    if route.starts_with("/silent") {
        let _ = socket.read(&mut [0]);
        return Ok(());
    }
    if route == "/flaky" && state.attempts.fetch_add(1, Ordering::Relaxed) == 0 {
        return Ok(());
    }
    if matches!(case, Case::Reconnect | Case::Silent | Case::Flaky) && start == PART {
        write_bytes(&mut socket, &body[..PREFIX])?;
        socket.set_read_timeout(Some(Duration::from_secs(20)))?;
        let _ = socket.read(&mut [0]);
        return Ok(());
    }
    if matches!(
        case,
        Case::TwoLate | Case::TwoStalled | Case::Shared | Case::SoloDip | Case::Crawling
    ) {
        if start % PART == 0 && body.len() == PART {
            let (opening, tail) = body.split_at(2 * 1024 * 1024);
            for chunk in opening.chunks(32768) {
                write_bytes(&mut socket, chunk)?;
                pace.pause(32);
            }
            if case == Case::TwoStalled {
                let _ = socket.read(&mut [0]);
                return Ok(());
            }
            let chunk = if case == Case::Crawling { 8192 } else { 4096 };
            for (i, block) in tail.chunks(chunk).enumerate() {
                write_bytes(&mut socket, block)?;
                if matches!(case, Case::TwoLate | Case::Crawling) || i < 112 {
                    pace.pause(64);
                }
            }
            return Ok(());
        }
        if route == "/triple"
            || (route == "/backup" && matches!(case, Case::Shared | Case::SoloDip))
        {
            let chunk = if route == "/triple" { 3 * 8192 } else { 4096 };
            for block in body.chunks(chunk) {
                write_bytes(&mut socket, block)?;
                pace.pause(64);
            }
            return Ok(());
        }
        if body.len() == PART / 4 {
            for chunk in body.chunks(32768) {
                write_bytes(&mut socket, chunk)?;
                pace.pause(32);
            }
            return Ok(());
        }
    }
    if route == "/main" && case == Case::Late {
        // A quarter-size reference finishes first at the same initial rate.
        for (i, chunk) in body.chunks(32768).enumerate() {
            if start == PART && i == 112 {
                for block in chunk.chunks(512) {
                    write_bytes(&mut socket, block)?;
                    pace.pause(60);
                }
            } else {
                write_bytes(&mut socket, chunk)?;
                pace.pause(32);
            }
        }
        return Ok(());
    }
    if case == Case::Stalls && start >= PART && state.attempts.fetch_add(1, Ordering::Relaxed) < 3 {
        write_bytes(&mut socket, &body[..PREFIX])?;
        let _ = socket.read(&mut [0]);
        return Ok(());
    }
    if route == "/main"
        && start == PART
        && matches!(case, Case::Cut | Case::Reject | Case::FirstByte)
    {
        return write_bytes(&mut socket, &body[..PREFIX]);
    }
    if case == Case::Cancel && route == "/backup" {
        let _ = socket.read(&mut [0]);
        return Ok(());
    }
    if case == Case::SingleLimit {
        // Finish one reference, then stall the original and both replacements.
        // The second replacement must survive long enough to resume on its own.
        match state.attempts.fetch_add(1, Ordering::Relaxed) {
            1 | 2 => {
                write_bytes(&mut socket, &body[..PREFIX])?;
                let _ = socket.read(&mut [0]);
                return Ok(());
            }
            3 => {
                write_bytes(&mut socket, &body[..PREFIX])?;
                thread::sleep(Duration::from_millis(3500));
                return write_bytes(&mut socket, &body[PREFIX..]);
            }
            _ => {}
        }
    }
    if [Case::Single, Case::SingleFallback].contains(&case)
        && state.attempts.fetch_add(1, Ordering::Relaxed) == 1
    {
        write_bytes(&mut socket, &body[..PREFIX])?;
        let closed = match socket.read(&mut [0]) {
            Ok(n) => n == 0,
            Err(e) => e.kind() == std::io::ErrorKind::ConnectionReset,
        };
        state.closed.store(closed, Ordering::Relaxed);
        return Ok(());
    }
    if case == Case::HelperFails && start == PART {
        let mut offset = 0;
        while !state
            .ranges
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.0 == "/denied")
            && offset < body.len()
        {
            write_bytes(&mut socket, &body[offset..offset + 8192])?;
            offset += 8192;
            pace.pause(32);
        }
        return write_bytes(&mut socket, &body[offset..]);
    }
    if route == "/main"
        && (matches!(case, Case::Equal | Case::Blocked | Case::SlowWriter)
            || (matches!(case, Case::Slow | Case::Cancel) && start >= PART))
    {
        for chunk in body.chunks(
            if matches!(case, Case::Equal | Case::Blocked | Case::SlowWriter) {
                65536
            } else {
                8192
            },
        ) {
            write_bytes(&mut socket, chunk)?;
            pace.pause(32);
        }
        return Ok(());
    }
    write_bytes(&mut socket, body)
}

fn exercise(case: Case, paths: &[&str], groups: &[usize]) -> (Arc<Observed>, Vec<String>) {
    let size = match case {
        Case::Slow => 3 * PART,
        Case::SlowWriter | Case::SoloDip | Case::Crawling => PART + PART / 4,
        Case::Equal
        | Case::Blocked
        | Case::Shared
        | Case::Late
        | Case::TwoLate
        | Case::TwoStalled => 2 * PART + PART / 4,
        _ => 2 * PART,
    };
    let data: Vec<_> = (0..size).map(|n| (n % 251) as u8).collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(Observed::default());
    let root = test_dir("recovery");
    let mut input = request(
        root.join("track"),
        paths
            .iter()
            .map(|p| candidate(format!("http://{address}/{p}?sig=private")))
            .collect(),
    );
    input.request_timeout_ms = 18000;
    if case == Case::FallbackExhausted {
        input.attempts_per_candidate = 2;
    }
    let gate = Arc::new(crate::download_pacing::Gate::default());
    let single = [Case::Single, Case::SingleFallback, Case::SingleLimit].contains(&case);
    #[cfg(feature = "native-host")]
    let mut policy = bilikara_rust::download_pacing::Policy::default().step(
        bilikara_rust::download_pacing::Input {
            stream: Some((1, 1)),
            ..Default::default()
        },
    );
    #[cfg(feature = "native-host")]
    if single {
        policy.kbps = 16_000;
        assert_eq!(policy.slots(), 1);
        gate.publish(policy, 0);
    }
    let stop = AtomicBool::new(false);
    let mut logs = Vec::new();
    let mut previous = 0;
    let started = Instant::now();
    let mut blocked = false;
    let idle = if case == Case::Stalls {
        // Exercise three idle retries before the two-second speculative
        // observation threshold, even with some connection setup jitter.
        Duration::from_millis(1500)
    } else if case == Case::Blocked {
        Duration::from_secs(2)
    } else {
        MEDIA_IDLE_TIMEOUT
    };
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            for stream in listener.incoming() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let socket = stream.unwrap();
                let state = &seen;
                let bytes = &data;
                scope.spawn(move || {
                    let _ = serve_one(socket, state, case, bytes);
                });
            }
        });
        let result = download_grouped(
            &input,
            groups,
            TransferPurpose::Cache(single.then(|| gate.track(9))),
            media_redirects(),
            &|| false,
            Some(idle),
            &mut |p, note| {
                #[cfg(feature = "native-host")]
                if single {
                    gate.publish(policy, 0);
                }
                if matches!(
                    case,
                    Case::FallbackNext | Case::FallbackExhausted | Case::FallbackCancel
                ) && note.is_some()
                    && p.total_bytes.is_none()
                {
                    // A new whole-file attempt discards the previous prefix.
                    assert_eq!(p.downloaded_bytes, 0);
                    previous = 0;
                }
                if !groups.is_empty() && case != Case::Failover {
                    assert!(p.downloaded_bytes >= previous);
                }
                if matches!(case, Case::Blocked | Case::SlowWriter)
                    && !blocked
                    && p.downloaded_bytes > (size - PART) as u64
                    && p.downloaded_bytes < size as u64
                {
                    blocked = true;
                    thread::sleep(Duration::from_millis(2600));
                }
                previous = p.downloaded_bytes;
                assert!(previous <= size as u64);
                if let Some(note) = note {
                    assert!(!note.contains("private") && !note.contains("http://"));
                    logs.push(note.to_owned());
                }
                if case == Case::FallbackCancel
                    && p.downloaded_bytes > 0
                    && seen
                        .probes
                        .lock()
                        .unwrap()
                        .last()
                        .is_some_and(|r| r == "/full2")
                {
                    return false;
                }
                !(case == Case::Cancel
                    && seen.ranges.lock().unwrap().iter().any(|r| r.0 == "/backup"))
            },
        );
        stop.store(true, Ordering::Release);
        TcpStream::connect(address).unwrap();
        result
    });
    #[cfg(feature = "native-host")]
    if single {
        assert_eq!(gate.peak_slots.load(Ordering::Relaxed), 1);
    }
    if matches!(case, Case::Blocked | Case::SlowWriter) {
        assert!(blocked);
    }
    if matches!(
        case,
        Case::Bad | Case::Cancel | Case::Mixed | Case::FallbackExhausted | Case::FallbackCancel
    ) {
        let error = result.unwrap_err();
        if matches!(case, Case::Cancel | Case::FallbackCancel) {
            assert_eq!(error.kind, DownloadErrorKind::Cancelled);
        }
        if matches!(case, Case::FallbackExhausted | Case::FallbackCancel) {
            assert_eq!(error.candidate_index, Some(1));
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    } else {
        let out = result.unwrap();
        if case == Case::FallbackNext {
            assert_eq!(
                (out.candidate_index, out.attempt, out.segments_used),
                (2, 1, 1)
            );
        }
        assert_eq!(previous, size as u64);
        assert_eq!(out.bytes_written, previous);
        let actual = fs::read(&out.destination).unwrap();
        if case == Case::Failover {
            assert!(actual.iter().all(|&b| b == 0xa7));
        } else {
            assert!(
                actual == data,
                "wrong bytes at {:?}",
                actual.iter().zip(&data).position(|(a, b)| a != b)
            );
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }
    fs::remove_dir_all(root).unwrap();
    if matches!(
        case,
        Case::Slow
            | Case::Cancel
            | Case::Bad
            | Case::Reconnect
            | Case::Flaky
            | Case::TwoLate
            | Case::TwoStalled
    ) {
        // At 8 KiB every 32 ms each slow range alone takes over 20 seconds.
        assert!(
            started.elapsed() < Duration::from_secs(12),
            "{:?}",
            started.elapsed()
        );
    }
    if matches!(case, Case::Silent | Case::Crawling) {
        // A crawling tail alone takes over 24 seconds.
        assert!(started.elapsed() < Duration::from_secs(16));
    }
    (seen, logs)
}

#[test]
fn two_slow_ranges_use_spare_workers_and_a_different_source() {
    let (seen, logs) = exercise(Case::Slow, &["main", "backup"], &[3, 3]);
    assert_eq!(logs.iter().filter(|l| l.contains("handoff")).count(), 2);
    assert_eq!(
        seen.ranges
            .lock()
            .unwrap()
            .iter()
            .filter(|(s, a, _)| s == "/backup" && a % PART > 0)
            .count(),
        2
    );
    assert!(seen.sent.load(Ordering::Relaxed) < 3 * PART + PART / 2);
}

#[test]
fn equally_slow_ranges_never_handoff() {
    let (seen, logs) = exercise(Case::Equal, &["main", "backup"], &[0, 0]);
    assert_eq!(seen.ranges.lock().unwrap().len(), 3);
    assert_eq!(seen.sent.load(Ordering::Relaxed), 2 * PART + PART / 4);
    assert!(logs.is_empty());
}

#[test]
fn three_stalls_with_progress_keep_the_prefix() {
    let (seen, logs) = exercise(Case::Stalls, &["main", "backup"], &[1, 1]);
    assert_eq!(
        logs.iter()
            .filter(|l| l.contains("segment 2 idle; retry 1/2"))
            .count(),
        3,
        "{logs:?}"
    );
    assert_eq!(seen.sent.load(Ordering::Relaxed), 2 * PART);
    let mut offsets: Vec<_> = seen.ranges.lock().unwrap().iter().map(|r| r.1).collect();
    offsets.sort_unstable();
    assert_eq!(
        offsets,
        [0, PART, PART + PREFIX, PART + 2 * PREFIX, PART + 3 * PREFIX]
    );
}

#[test]
fn cut_resumes_on_backup_only_for_missing_bytes() {
    let (seen, _) = exercise(Case::Cut, &["main", "backup"], &[7, 7]);
    assert_eq!(seen.sent.load(Ordering::Relaxed), 2 * PART);
    // The independent first range may reach the server after the retry.
    let mut ranges = seen.ranges.lock().unwrap().clone();
    ranges.sort_by_key(|r| r.1);
    assert_eq!(
        ranges,
        [
            ("/main".to_owned(), 0, PART - 1),
            ("/main".to_owned(), PART, 2 * PART - 1),
            ("/backup".to_owned(), PART + PREFIX, 2 * PART - 1),
        ]
    );
    assert_eq!(*seen.probes.lock().unwrap(), ["/main"]);
}

#[test]
fn incompatible_backups_never_write_or_restart_the_file() {
    let (seen, _) = exercise(
        Case::Reject,
        &["main", "length", "full", "denied", "range", "backup"],
        &[2; 6],
    );
    assert_eq!(seen.sent.load(Ordering::Relaxed), 2 * PART);
    assert_eq!(*seen.probes.lock().unwrap(), ["/main"]);
    for name in ["length", "full", "denied", "range", "backup"] {
        assert_eq!(
            seen.ranges
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.0 == format!("/{name}") && r.1 == PART + PREFIX)
                .count(),
            1
        );
    }
}

#[test]
fn another_stream_of_identical_size_starts_over() {
    let (seen, _) = exercise(Case::Failover, &["main", "different"], &[2, 3]);
    assert_eq!(*seen.probes.lock().unwrap(), ["/main", "/different"]);
}

#[test]
fn all_routes_rejected_fail_promptly_and_clean_up() {
    let (seen, logs) = exercise(Case::Bad, &["main", "backup"], &[0, 0]);
    assert!(seen.ranges.lock().unwrap().len() <= 4);
    assert!(
        logs.last()
            .is_some_and(|line| line.contains("ranges exhausted after HTTP 403")),
        "{logs:?}"
    );
}

#[test]
fn cancel_while_helper_is_waiting_for_data() {
    exercise(Case::Cancel, &["main", "backup"], &[0, 0]);
}

#[test]
#[cfg(feature = "native-host")]
fn one_slot_replaces_a_slow_request() {
    let (seen, logs) = exercise(Case::Single, &["main", "delay"], &[0, 0]);
    assert!(logs.iter().any(|s| s.contains("handoff")));
    assert_eq!(seen.ranges.lock().unwrap().len(), 3);
    assert!(
        seen.closed.load(Ordering::Relaxed),
        "old request timed out instead of being replaced"
    );
    assert!(
        seen.ranges
            .lock()
            .unwrap()
            .iter()
            .any(|(path, start, _)| path == "/delay" && start % PART == PREFIX)
    );
}

#[test]
fn rejected_helper_leaves_the_primary_connection_running() {
    let (seen, logs) = exercise(Case::HelperFails, &["main", "denied"], &[4, 4]);
    assert_eq!(logs.iter().filter(|l| l.contains("handoff")).count(), 1);
    assert_eq!(seen.ranges.lock().unwrap().len(), 3);
    assert_eq!(seen.sent.load(Ordering::Relaxed), 2 * PART);
}

#[test]
fn ungrouped_control_restarts_on_the_same_cut() {
    let (seen, _) = exercise(Case::Cut, &["main", "backup"], &[]);
    assert_eq!(*seen.probes.lock().unwrap(), ["/main", "/backup"]);
    assert!(
        seen.ranges
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.0 == "/backup" && r.1 == 0)
    );
}

#[test]
fn rejected_backups_leave_one_reconnect_on_the_original() {
    let (seen, logs) = exercise(
        Case::Reconnect,
        &["main", "denied1", "denied2", "denied3"],
        &[0; 4],
    );
    assert_eq!(logs.iter().filter(|l| l.contains("handoff")).count(), 4);
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.len(), 6);
    assert_eq!(ranges.last().unwrap().0, "/main");
    assert_eq!(ranges.last().unwrap().1, PART + PREFIX);
}

#[test]
fn silent_backup_yields_to_a_fresh_connection_before_media_idle() {
    let (seen, _) = exercise(Case::Silent, &["main", "silent", "silent2"], &[0, 0, 0]);
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.iter().filter(|r| r.0 == "/silent").count(), 1);
    assert_eq!(ranges.iter().filter(|r| r.0 == "/silent2").count(), 1);
    assert_eq!(ranges.last().unwrap().0, "/main");
    assert_eq!(ranges.last().unwrap().1, PART + PREFIX);
}

#[test]
fn backup_gets_a_second_chance_after_an_empty_response() {
    let (seen, _) = exercise(Case::Flaky, &["main", "flaky"], &[0, 0]);
    assert_eq!(seen.attempts.load(Ordering::Relaxed), 2);
    assert_eq!(seen.ranges.lock().unwrap().last().unwrap().0, "/flaky");
}

#[test]
fn fast_start_does_not_hide_a_slow_tail() {
    let (seen, logs) = exercise(Case::Late, &["main", "backup"], &[0, 0]);
    assert_eq!(logs.iter().filter(|l| l.contains("handoff")).count(), 1);
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.last().unwrap().0, "/backup");
    assert!(ranges.last().unwrap().1 >= PART + 112 * 32768);
}

#[test]
fn crawling_tail_reconnects_after_a_silent_probe() {
    check_silent_probe(&["main", "silent"], "/main");
}

#[test]
fn crawling_tail_tries_the_next_backup_after_a_silent_probe() {
    check_silent_probe(&["main", "silent", "backup"], "/backup");
}

fn check_silent_probe(paths: &[&str], winner: &str) {
    let (seen, _) = exercise(Case::Crawling, paths, &vec![0; paths.len()]);
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.len(), 4);
    assert_eq!(ranges[2].0, "/silent");
    assert_eq!(ranges[3].0, winner);
    assert!(ranges[3].1 > ranges[2].1, "original must still advance");
}

#[test]
fn crawling_tail_keeps_a_three_times_faster_helper() {
    let (seen, _) = exercise(Case::Crawling, &["main", "triple"], &[0, 0]);
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.len(), 3);
    assert_eq!(ranges[2].0, "/triple");
}

#[test]
#[cfg(feature = "native-host")]
fn single_slot_stops_after_two_replacements_with_data() {
    let (seen, logs) = exercise(Case::SingleLimit, &["main", "backup"], &[0, 0]);
    assert_eq!(logs.iter().filter(|l| l.contains("handoff")).count(), 2);
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.len(), 4);
    assert_eq!(ranges[2].1, ranges[1].1 + PREFIX);
    assert_eq!(ranges[3].1, ranges[2].1 + PREFIX);
}

#[test]
fn shared_drop_stops_one_unhelpful_probe() {
    check_dip(Case::Shared, 2);
}

#[test]
fn a_lone_tail_also_stops_an_unhelpful_probe() {
    check_dip(Case::SoloDip, 1);
}

fn check_dip(case: Case, full: usize) {
    let (seen, logs) = exercise(case, &["main", "backup"], &[0, 0]);
    assert_eq!(
        logs.iter().filter(|l| l.contains("handoff")).count(),
        1,
        "{logs:?}"
    );
    assert_eq!(seen.ranges.lock().unwrap().len(), full + 2);
    let extra = seen.sent.load(Ordering::Relaxed) - (full * PART + PART / 4);
    assert!(extra > 0 && extra < 256 * 1024, "duplicate bytes: {extra}");
}

fn check_two_tails(case: Case, backup: &str) {
    let (seen, logs) = exercise(case, &["main", backup], &[0, 0]);
    let ranges = seen.ranges.lock().unwrap();
    for i in 0..2 {
        let winner = if backup == "backup" {
            "/backup"
        } else {
            "/main"
        };
        assert!(
            ranges.iter().any(|(path, start, _)| path == winner
                && start / PART == i
                && start % PART >= 2 * 1024 * 1024),
            "{ranges:?}"
        );
    }
    assert!(logs.iter().filter(|l| l.contains("handoff")).count() >= 2);
}

#[test]
fn two_late_drops_recover_on_backup() {
    check_two_tails(Case::TwoLate, "backup");
}
#[test]
fn two_late_drops_reconnect_after_rejection() {
    check_two_tails(Case::TwoLate, "denied");
}
#[test]
fn two_stalls_recover_on_backup() {
    check_two_tails(Case::TwoStalled, "backup");
}
#[test]
fn two_stalls_reconnect_after_rejection() {
    check_two_tails(Case::TwoStalled, "denied");
}

#[test]
fn ordinary_resume_allows_four_seconds_before_data() {
    let (seen, _) = exercise(Case::FirstByte, &["main", "delay"], &[0, 0]);
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.len(), 3);
    assert!(
        ranges
            .iter()
            .any(|r| r.0 == "/delay" && r.1 == PART + PREFIX)
    );
}

#[test]
#[cfg(feature = "native-host")]
fn single_slot_failed_replacement_returns_to_the_original_prefix() {
    let (seen, _) = exercise(Case::SingleFallback, &["main", "denied"], &[0, 0]);
    assert!(seen.closed.load(Ordering::Relaxed));
    let ranges = seen.ranges.lock().unwrap();
    assert_eq!(ranges.len(), 4);
    assert_eq!(ranges[2].0, "/denied");
    assert_eq!(ranges[3].0, "/main");
    assert_eq!(ranges[2].1 % PART, PREFIX);
    assert_eq!(ranges[3].1, ranges[2].1);
    assert_eq!(seen.sent.load(Ordering::Relaxed), 2 * PART);
}

#[test]
fn one_mib_per_request_does_not_accumulate_backoff() {
    let start = Instant::now();
    let (seen, _) = exercise(Case::LargeCuts, &["main"], &[0]);
    assert_eq!(seen.ranges.lock().unwrap().len(), 10);
    assert_eq!(seen.sent.load(Ordering::Relaxed), 2 * PART);
    assert!(start.elapsed() < Duration::from_secs(6));
}

#[test]
fn all_sources_ignore_ranges_but_a_mixed_failure_does_not_fallback() {
    let (seen, _) = exercise(Case::Unsupported, &["full1", "full2"], &[0, 0]);
    assert_eq!(*seen.probes.lock().unwrap(), ["/full1", "/full1"]);
    let (seen, _) = exercise(Case::Mixed, &["denied", "full"], &[0, 0]);
    assert_eq!(*seen.probes.lock().unwrap(), ["/denied"]);
}

#[test]
fn whole_file_fallback_restarts_on_the_next_address_of_the_same_stream() {
    let (seen, _) = exercise(
        Case::FallbackNext,
        &["full1", "different", "full2"],
        &[0, 1, 0],
    );
    assert_eq!(*seen.probes.lock().unwrap(), ["/full1", "/full1", "/full2"]);
    assert!(
        seen.ranges
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.0 != "/different")
    );
}

#[test]
fn whole_file_fallback_exhausts_each_address_and_removes_partial_files() {
    let (seen, _) = exercise(Case::FallbackExhausted, &["full1", "full2"], &[0, 0]);
    assert_eq!(
        *seen.probes.lock().unwrap(),
        ["/full1", "/full1", "/full1", "/full2", "/full2"]
    );
}

#[test]
fn whole_file_fallback_cancellation_stops_before_the_next_address() {
    let (seen, _) = exercise(
        Case::FallbackCancel,
        &["full1", "full2", "full3"],
        &[0, 0, 0],
    );
    assert_eq!(*seen.probes.lock().unwrap(), ["/full1", "/full1", "/full2"]);
}

#[test]
fn blocked_writer_neither_times_out_nor_triggers_a_handoff() {
    for case in [Case::Blocked, Case::SlowWriter] {
        let (seen, logs) = exercise(case, &["main", "backup"], &[0, 0]);
        assert!(logs.is_empty(), "{logs:?}");
        assert_eq!(
            seen.ranges.lock().unwrap().len(),
            if case == Case::SlowWriter { 2 } else { 3 }
        );
    }
}

#[test]
fn cycling_through_short_responses_waits_before_reusing_a_route() {
    let (seen, _) = exercise(Case::Cycling, &["main", "backup"], &[0, 0]);
    let requests = seen.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].duration_since(requests[1]) >= SEGMENT_BACKOFF[0]);
}
