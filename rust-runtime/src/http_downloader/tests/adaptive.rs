// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use std::net::TcpStream;

const FULL: &str = "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc";
const SMALL: &str =
    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-2/3\r\nConnection: close\r\n\r\nabc";

fn incoming(socket: &mut TcpStream) -> String {
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut request = vec![];
    while !request.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        socket.read_exact(&mut byte).unwrap();
        request.push(byte[0]);
    }
    String::from_utf8(request).unwrap().to_ascii_lowercase()
}

fn cache_file(
    request: &DownloadRequest,
    facts: &TrackFacts,
) -> Result<DownloadResult, DownloadError> {
    download_cache(
        request,
        &AtomicBool::new(false),
        None,
        facts.clone(),
        true,
        |_, _| true,
    )
}

#[test]
fn bounded_get_succeeds_where_plain_and_open_ranges_are_refused() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/media?sig=private",
        listener.local_addr().unwrap()
    );
    let server = thread::spawn(move || {
        for _ in 0..3 {
            let (mut socket, _) = listener.accept().unwrap();
            let text = incoming(&mut socket);
            assert!(!text.contains("cookie:"));
            let answer = if text.contains("range: bytes=0-5242879\r\n") {
                SMALL
            } else {
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            };
            socket.write_all(answer.as_bytes()).unwrap();
        }
    });
    let client = reqwest::blocking::Client::new();
    assert_eq!(client.get(&url).send().unwrap().status(), 403);
    assert_eq!(
        client
            .get(&url)
            .header(RANGE, "bytes=0-")
            .send()
            .unwrap()
            .status(),
        403
    );
    let root = test_dir("bounded");
    let facts = TrackFacts::default();
    let result = cache_file(
        &request(root.join("song"), vec![authenticated(url)]),
        &facts,
    )
    .unwrap();
    assert_eq!(result.content_length, Some(3));
    assert_eq!(fs::read(result.destination).unwrap(), b"abc");
    assert!(!facts.summary().to_string().contains("private"));
    server.join().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn range_ignored_or_invalid_falls_back_only_once() {
    for first in [
        FULL,
        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-3/4\r\nContent-Length: 3\r\nConnection: close\r\n\r\nbad",
    ] {
        let responses = if first == FULL {
            vec![first]
        } else {
            vec![first, FULL]
        };
        let (url, hits, server) = serve(responses);
        let root = test_dir("plain");
        let input = request(root.join("song"), vec![candidate(url)]);
        let result = cache_file(&input, &TrackFacts::default()).unwrap();
        assert_eq!(fs::read(result.destination).unwrap(), b"abc");
        server.join().unwrap();
        let hits = hits.lock().unwrap();
        assert!(hits[0].contains("range: bytes=0-5242879\r\n"));
        if first != FULL {
            assert!(!hits[1].contains("range:"));
        }
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn ordinary_errors_move_on_without_a_plain_get() {
    for code in [404, 503] {
        let error = if code == 404 {
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        } else {
            "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        };
        let (url, hits, server) = serve(vec![error, SMALL]);
        let root = test_dir("next");
        let input = request(
            root.join("song"),
            vec![
                candidate(format!("{url}/first")),
                candidate(format!("{url}/second")),
            ],
        );
        assert_eq!(
            cache_file(&input, &TrackFacts::default())
                .unwrap()
                .candidate_index,
            1
        );
        server.join().unwrap();
        let hits = hits.lock().unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits[0].starts_with("GET /first "));
        assert!(hits[1].starts_with("GET /second "));
        assert!(
            hits.iter()
                .all(|h| h.contains("range: bytes=0-5242879\r\n"))
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn refusal_blocks_this_resolution_only_and_keeps_the_sample_cooldown() {
    let (url, hits, server) = serve(vec![
        "HTTP/1.1 567 Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        SMALL,
    ]);
    let root = test_dir("refused");
    let facts = TrackFacts::default();
    let old = candidate(format!("{url}/m?sig=expired"));
    let mut input = request(root.join("song"), vec![old.clone(), old]);
    assert_eq!(
        cache_file(&input, &facts).unwrap_err().http_status,
        Some(567)
    );
    assert_eq!(hits.lock().unwrap().len(), 1);
    assert_eq!(SPEEDS.lock().unwrap()["127.0.0.1"].1, 0);
    input.candidates = vec![candidate(format!("{url}/m?sig=fresh"))];
    assert_eq!(cache_file(&input, &facts).unwrap().bytes_written, 3);
    server.join().unwrap();
    let hits = hits.lock().unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits[1].starts_with("GET /m?sig=fresh "));
    assert!(!facts.summary().to_string().contains("127."));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn concurrent_probes_remember_winners_failures_and_cancellation() {
    let _serial = cache::SAMPLES.lock().unwrap();
    use std::sync::Barrier;
    let given = "upos-test.bilivideo.com";
    let mut input = request(
        "unused".into(),
        vec![
            authenticated(format!("http://{given}/track?sig=private")),
            candidate(format!("http://{given}/duplicate")),
            candidate("http://node.mcdn.bilivideo.cn:4483/peer".into()),
        ],
    );
    input.request_timeout_ms = 30_000;
    for mode in ["given", "mirror", "silent", "cancel", "refusal"] {
        {
            let mut speeds = SPEEDS.lock().unwrap();
            speeds.remove(given);
            speeds.remove(BILIBILI_UPOS_MIRROR_HOST);
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let cancel = AtomicBool::new(false);
        let check = || cancel.load(Ordering::Acquire);
        let mut client = Client::new(
            &input,
            media_redirects(),
            &check,
            Some(MEDIA_IDLE_TIMEOUT),
            TransferPurpose::Cache(None, Some(TrackFacts::default())),
        )
        .unwrap();
        client.local_proxy(listener.local_addr().unwrap());
        let rendezvous = Barrier::new(3);
        thread::scope(|scope| {
            let start = Instant::now();
            let first = scope.spawn(|| choose(&client, &input));
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                let barrier = &rendezvous;
                scope.spawn(move || {
                    let text = incoming(&mut socket);
                    assert!(text.contains("range: bytes=0-524287\r\n"));
                    assert!(!text.contains("secret"));
                    assert!(text.contains("http/1.1"));
                    let mirror = text.contains(BILIBILI_UPOS_MIRROR_HOST);
                    assert!(mirror || text.contains(given));
                    barrier.wait();
                    let fast = if mirror { mode == "mirror" } else { mode == "given" };
                    if mode == "refusal" {
                        socket.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    } else if fast || mode == "given" || mode == "mirror" {
                        socket.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-524287/600000\r\nContent-Length: 524288\r\nConnection: close\r\n\r\n").unwrap();
                        if fast {
                            socket.write_all(&vec![5; 524288]).unwrap();
                            return;
                        }
                        let _ = socket.write_all(&[1; 256]);
                    }
                    if mode == "silent" {
                        // Nobody answers, so the comparison itself ends after six seconds.
                        socket.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
                    }
                    expect_closed(&mut socket);
                });
            }
            let second = scope.spawn(|| choose(&client, &input));
            rendezvous.wait();
            cancel.store(mode == "cancel", Ordering::Release);
            let expected = (mode == "given").then_some(0);
            assert_eq!(first.join().unwrap(), expected);
            assert_eq!(second.join().unwrap(), expected);
            if mode == "silent" {
                // With an answer from anybody it ends after one and a half seconds.
                assert!(start.elapsed() >= Duration::from_millis(5900));
            } else {
                assert!(start.elapsed() < Duration::from_secs(1));
            }
            if mode == "silent" || mode == "refusal" {
                let until = SPEEDS.lock().unwrap()[given].0;
                // A refusal counts for half an hour, silence only for two minutes.
                assert_eq!(until < start + ASK_AGAIN + ASK_AGAIN, mode == "silent");
            }
            if mode == "refusal" {
                assert_eq!(client.facts.0.lock().unwrap().refused.len(), 2);
            }
            if mode == "cancel" {
                let speeds = SPEEDS.lock().unwrap();
                assert!(!speeds.contains_key(given));
                assert!(!speeds.contains_key(BILIBILI_UPOS_MIRROR_HOST));
                drop(speeds);
                cancel.store(false, Ordering::Release);
                let next = scope.spawn(|| choose(&client, &input));
                for _ in 0..2 {
                    let (mut socket, _) = listener.accept().unwrap();
                    assert!(incoming(&mut socket).contains("range: bytes=0-524287\r\n"));
                    socket
                        .write_all(
                            b"HTTP/1.1 500 Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                }
                assert_eq!(next.join().unwrap(), None);
            }
            cancel.store(false, Ordering::Release);
            assert_eq!(choose(&client, &input), expected);
            listener.set_nonblocking(true).unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        });
    }
}

#[test]
fn ranges_ignore_edge_tags_and_reclaim_silence_or_a_broken_body() {
    let _serial = cache::SAMPLES.lock().unwrap();
    let given = "upos-resume.bilivideo.com";
    let now = Instant::now() + REMEMBER;
    SPEEDS.lock().unwrap().extend([
        (BILIBILI_UPOS_MIRROR_HOST.into(), (now, 100)),
        (given.into(), (now, 200)),
    ]);
    for mode in ["silent", "short", "broken"] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        cache::PROXY.set(Some(listener.local_addr().unwrap()));
        let url = format!("http://{given}/media");
        let server = thread::spawn(move || {
            thread::scope(|scope| {
                for i in 0..4 {
                    let (mut socket, _) = listener.accept().unwrap();
                    scope.spawn(move || {
                        let request = incoming(&mut socket);
                        assert!(request.contains(given));
                        let range = request
                            .lines()
                            .find_map(|l| l.strip_prefix("range: bytes="))
                            .unwrap();
                        let (start, end) = range.split_once('-').unwrap();
                        let start = start.parse::<usize>().unwrap();
                        let end = end.parse::<usize>().unwrap();
                        let length = end + 1 - start;
                        let mut header = format!("HTTP/1.1 206 Partial Content\r\nETag: \"edge{i}\"\r\nLast-Modified: Tue, 0{} Jan 2026 00:00:00 GMT\r\nContent-Range: bytes {range}/5242897\r\nConnection: close\r\n", i + 1);
                        if mode != "short" || start != 0 || i == 0 {
                            header.push_str(&format!("Content-Length: {length}\r\n"));
                        }
                        write!(socket, "{header}\r\n").unwrap();
                        if i == 0 {
                            assert_eq!(range, "0-5242879");
                        } else if start == 0 {
                            socket.write_all(&[9; 8192]).unwrap();
                            if mode == "silent" {
                                expect_closed(&mut socket);
                            }
                        } else if start == 5242880 {
                            assert_eq!(length, 17);
                            socket.write_all(&[9; 17]).unwrap();
                        } else {
                            assert_eq!(range, "8192-5242879");
                            socket.write_all(&vec![9; length]).unwrap();
                        }
                    });
                }
            });
            let (mut socket, _) = listener.accept().unwrap();
            assert!(incoming(&mut socket).contains(given));
            socket.write_all(SMALL.as_bytes()).unwrap();
        });
        let root = test_dir("resume");
        let facts = TrackFacts::default();
        let result = cache_file(
            &request(root.join("song"), vec![candidate(url.clone())]),
            &facts,
        )
        .unwrap();
        assert_eq!(SPEEDS.lock().unwrap()[given], (now, 200));
        let next = request(root.join("next"), vec![candidate(url)]);
        assert!(
            !cache_file(&next, &TrackFacts::default())
                .unwrap()
                .host_rewritten
        );
        cache::PROXY.set(None);
        server.join().unwrap();
        assert_eq!(fs::read(result.destination).unwrap(), vec![9; 5242897]);
        assert_eq!(facts.summary()["cuts"], usize::from(mode == "silent"));
        assert_eq!(facts.summary()["retries"], usize::from(mode != "silent"));
        fs::remove_dir_all(root).unwrap();
    }
}

fn expect_closed(socket: &mut TcpStream) {
    match socket.read(&mut [0]) {
        Ok(0) => {}
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
        result => panic!("socket still open: {result:?}"),
    }
}

#[test]
fn late_bytes_from_the_original_stream_cannot_overwrite_the_new_tail() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/media", listener.local_addr().unwrap());
    let (permit, ticks) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut original = None;
        for i in 0..3 {
            let (mut socket, _) = listener.accept().unwrap();
            let text = incoming(&mut socket);
            let large = text.contains("range: bytes=0-5242879\r\n");
            let range = if large {
                "0-5242879"
            } else {
                "5242880-5242896"
            };
            assert!(text.contains(&format!("range: bytes={range}\r\n")));
            write!(
                socket,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {range}/5242897\r\nConnection: close\r\n\r\n"
            ).unwrap();
            if i == 0 {
                assert!(large);
            } else if large {
                original = Some(socket);
            } else {
                socket.write_all(&[3; 17]).unwrap();
            }
        }
        let mut original = original.unwrap();
        let mut sent = 0;
        listener.set_nonblocking(true).unwrap();
        // The real coordinator's progress callback clocks the slow producer.
        let mut tail = loop {
            ticks.recv_timeout(Duration::from_secs(2)).unwrap();
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock),
            }
            original.write_all(&[1; 8192]).unwrap();
            sent += 8192;
        };
        tail.set_nonblocking(false).unwrap();
        let text = incoming(&mut tail);
        let range = text
            .lines()
            .find_map(|s| s.strip_prefix("range: bytes="))
            .unwrap();
        let split: usize = range.strip_suffix("-5242879").unwrap().parse().unwrap();
        assert!(split > sent);
        let bytes = 5242880 - split;
        write!(
            tail,
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {bytes}\r\nContent-Range: bytes {range}/5242897\r\nConnection: close\r\n\r\n"
        ).unwrap();
        tail.write_all(&vec![2; bytes]).unwrap();
        drop(tail);
        // Send past the new boundary after the tail arrived.
        original.write_all(&vec![1; split - sent + 8192]).unwrap();
        expect_closed(&mut original);
        split
    });
    let root = test_dir("cut");
    let facts = TrackFacts::default();
    let mut input = request(root.join("song"), vec![candidate(url)]);
    input.request_timeout_ms = 5000;
    let result = download_cache(
        &input,
        &AtomicBool::new(false),
        None,
        facts.clone(),
        true,
        |_, _| {
            let _ = permit.send(());
            true
        },
    )
    .unwrap();
    let split = server.join().unwrap();
    let file = fs::read(result.destination).unwrap();
    assert_eq!(file.len(), 5242897);
    assert!(file[..split].iter().all(|&v| v == 1));
    assert!(file[split..5242880].iter().all(|&v| v == 2));
    assert_eq!(file[5242880..], [3; 17]);
    assert_eq!(facts.summary()["cuts"], 1);
    assert_eq!(facts.summary()["retries"], 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_small_range_with_a_short_body_is_not_published() {
    let (url, hits, server) = serve(vec![
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-4/5\r\nConnection: close\r\n\r\nabc",
    ]);
    let root = test_dir("short-whole");
    let input = request(root.join("song"), vec![candidate(url)]);
    let err = cache_file(&input, &TrackFacts::default()).unwrap_err();
    assert_eq!(err.kind, DownloadErrorKind::LengthMismatch);
    server.join().unwrap();
    assert_eq!(hits.lock().unwrap().len(), 1);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_repeatedly_broken_piece_resumes_twice_and_never_publishes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/media", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let mut starts = Vec::new();
        for i in 0..5 {
            let (mut socket, _) = listener.accept().unwrap();
            let text = incoming(&mut socket);
            let range = text
                .lines()
                .find_map(|s| s.strip_prefix("range: bytes="))
                .unwrap();
            let (start, end) = range.split_once('-').unwrap();
            let start = start.parse::<usize>().unwrap();
            let length = end.parse::<usize>().unwrap() + 1 - start;
            write!(
                socket,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {range}/5242897\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            ).unwrap();
            if start == 0 {
                assert_eq!(length, 5242880);
                if i > 0 {
                    socket.write_all(&vec![1; length]).unwrap();
                }
            } else {
                assert_eq!(end, "5242896");
                starts.push(start);
                socket.write_all(&[2]).unwrap();
            }
        }
        starts
    });
    let root = test_dir("broken-tail");
    let facts = TrackFacts::default();
    let input = request(root.join("song"), vec![candidate(url)]);
    let err = cache_file(&input, &facts).unwrap_err();
    assert_eq!(err.kind, DownloadErrorKind::Network);
    assert_eq!(server.join().unwrap(), [5242880, 5242881, 5242882]);
    assert_eq!(facts.summary()["retries"], 2);
    assert_eq!(facts.summary()["cuts"], 0);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn backoff_after_an_empty_body_does_not_start_a_fresh_piece() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/media", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let mut large = 0;
        for _ in 0..5 {
            let (mut socket, _) = listener.accept().unwrap();
            let text = incoming(&mut socket);
            let range = text
                .lines()
                .find_map(|s| s.strip_prefix("range: bytes="))
                .unwrap();
            write!(
                socket,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {range}/5242897\r\nConnection: close\r\n\r\n"
            ).unwrap();
            match range {
                "0-5242879" => large += 1,
                "5242880-5242896" => socket.write_all(&[1; 17]).unwrap(),
                _ => panic!("unexpected range {range}"),
            }
        }
        assert_eq!(large, 4);
    });
    let root = test_dir("broken-large");
    let facts = TrackFacts::default();
    let input = request(root.join("song"), vec![candidate(url)]);
    assert_eq!(
        cache_file(&input, &facts).unwrap_err().kind,
        DownloadErrorKind::Network
    );
    assert_eq!(facts.summary()["retries"], 2);
    assert_eq!(facts.summary()["cuts"], 0);
    server.join().unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(feature = "native-host")]
#[test]
fn pacing_prevents_reassigning_a_silent_tail_until_cancelled() {
    use bilikara_rust::download_pacing::{Input, Policy};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/media", listener.local_addr().unwrap());
    let (ready, began) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut stalled = None;
        for i in 0..3 {
            let (mut socket, _) = listener.accept().unwrap();
            let text = incoming(&mut socket);
            let range = text
                .lines()
                .find_map(|s| s.strip_prefix("range: bytes="))
                .unwrap();
            write!(
                socket,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {range}/5242897\r\nConnection: close\r\n\r\n"
            ).unwrap();
            match (i, range) {
                (0, "0-5242879") => {}
                (_, "0-5242879") => {
                    socket.write_all(&[1]).unwrap();
                    stalled = Some(socket);
                }
                (_, "5242880-5242896") => socket.write_all(&[0; 17]).unwrap(),
                _ => panic!("unexpected range {range}"),
            }
        }
        ready.send(Instant::now()).unwrap();
        expect_closed(&mut stalled.unwrap());
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    });
    let root = test_dir("paced-tail");
    let facts = TrackFacts::default();
    let input = request(root.join("song"), vec![candidate(url)]);
    let gate = Arc::new(crate::download_pacing::Gate::default());
    let policy = Policy::default().step(Input {
        stream: Some((1, 1)),
        ..Default::default()
    });
    let mut start = None;
    let result = download_cache(
        &input,
        &AtomicBool::new(false),
        Some(gate.track(1)),
        facts.clone(),
        true,
        |_, retry| {
            assert!(retry.is_none());
            start = start.or_else(|| began.try_recv().ok());
            if let Some(start) = start {
                gate.publish(policy, start.elapsed().as_millis() as u64);
                return start.elapsed() < Duration::from_millis(2800);
            }
            true
        },
    );
    assert_eq!(result.unwrap_err().kind, DownloadErrorKind::Cancelled);
    assert!(start.unwrap().elapsed() >= Duration::from_millis(2800));
    assert_eq!(facts.summary()["cuts"], 0);
    server.join().unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn youtube_and_public_downloads_keep_the_original_first_request() {
    let root = test_dir("public-shape");
    let youtube = request(
        root.join("audio"),
        vec![candidate(
            "https://edge.googlevideo.com/videoplayback?test=1".into(),
        )],
    );
    let client = Client::new(
        &youtube,
        media_redirects(),
        &|| false,
        Some(MEDIA_IDLE_TIMEOUT),
        TransferPurpose::Cache(None, None),
    )
    .unwrap();
    assert!(!client.media);
    assert_eq!(choose(&client, &youtube), None);
    let (url, hits, server) = serve(vec![FULL]);
    let public = request(root.join("public"), vec![candidate(url)]);
    download_to_path(&public, |_| true).unwrap();
    server.join().unwrap();
    assert!(!hits.lock().unwrap()[0].contains("range:"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn promotion_preserves_unmeasured_slots_on_the_wire() {
    let _serial = cache::SAMPLES.lock().unwrap();
    let root = test_dir("order");
    let mirror = BILIBILI_UPOS_MIRROR_HOST;
    let a = "a.akamaized.net";
    let b = "upos-b.bilivideo.com";
    let now = Instant::now() + REMEMBER;
    SPEEDS.lock().unwrap().extend([
        (mirror.into(), (now, 100)),
        (a.into(), (now, 149)),
        (b.into(), (now, 150)),
    ]);
    let hosts = ["127.0.0.1", "peer.test:7000", a, "127.0.0.2", b];
    let candidates = hosts
        .iter()
        .enumerate()
        .map(|(i, host)| candidate(format!("http://{host}/{i}")))
        .collect();
    let error = "HTTP/1.1 404 Missing\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let (url, hits, server) = serve(vec![error, error, error, error, error, error, SMALL]);
    cache::PROXY.set(Some(url.trim_start_matches("http://").parse().unwrap()));
    let input = request(root.join("song"), candidates);
    assert!(
        cache_file(&input, &TrackFacts::default())
            .unwrap()
            .host_rewritten
    );
    cache::PROXY.set(None);
    server.join().unwrap();
    let hits = hits.lock().unwrap();
    let expected = [
        (hosts[0], 0),
        (hosts[1], 1),
        (b, 4),
        (mirror, 2),
        (hosts[3], 3),
        (a, 2),
        (mirror, 4),
    ];
    assert_eq!(hits.len(), expected.len());
    for (hit, (host, i)) in hits.iter().zip(expected) {
        assert!(hit.starts_with(&format!("GET http://{host}/{i} ")), "{hit}");
    }
    assert_eq!(SPEEDS.lock().unwrap()[b], (now, 0));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_truncated_fast_sample_does_not_beat_a_complete_mirror() {
    let _serial = cache::SAMPLES.lock().unwrap();
    assert!(truncated_sample(|mut socket| {
        socket.shutdown(std::net::Shutdown::Write).unwrap();
        expect_closed(&mut socket);
        true
    }));
    // A reset is sent once, and nothing confirms it. When the client's system has
    // taken it, the port is free; without that the connection is silent and not
    // broken, and another one has to show what a reset does.
    #[cfg(feature = "native-host")]
    assert!(
        (0..5).any(|_| truncated_sample(|socket| {
            let client = socket.peer_addr().unwrap();
            // One that comes before the last data is acknowledged can be refused
            // (RFC 5961, section 3.2), and then nobody is left to repeat it.
            thread::sleep(Duration::from_millis(200));
            socket2::SockRef::from(&socket)
                .set_linger(Some(Duration::ZERO))
                .unwrap();
            drop(socket);
            let end = Instant::now() + Duration::from_millis(500);
            while TcpListener::bind(client).is_err() {
                if Instant::now() > end {
                    eprintln!("a reset did not reach {client}");
                    return false;
                }
                thread::sleep(Duration::from_millis(5));
            }
            // For the thread that reads the sample.
            thread::sleep(Duration::from_millis(300));
            true
        })),
        "no reset ever arrived"
    );
}

/// `disconnect` tells whether the end of the connection has reached the client.
fn truncated_sample(disconnect: impl FnOnce(TcpStream) -> bool) -> bool {
    let given = "truncated.akamaized.net";
    SPEEDS.lock().unwrap().remove(given);
    let input = request(
        "unused".into(),
        vec![candidate(format!("http://{given}/video"))],
    );
    SPEEDS.lock().unwrap().remove(BILIBILI_UPOS_MIRROR_HOST);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = Client::new(
        &input,
        media_redirects(),
        &|| false,
        Some(MEDIA_IDLE_TIMEOUT),
        TransferPurpose::Cache(None, Some(TrackFacts::default())),
    )
    .unwrap();
    client.local_proxy(listener.local_addr().unwrap());
    thread::scope(|scope| {
        let task = scope.spawn(|| choose(&client, &input));
        let mut sockets = [0, 1].map(|_| {
            let mut socket = listener.accept().unwrap().0;
            let mirror = incoming(&mut socket).contains(BILIBILI_UPOS_MIRROR_HOST);
            write!(socket, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-524287/600000\r\nContent-Length: 524288\r\nConnection: close\r\n\r\n").unwrap();
            (mirror, socket)
        });
        sockets.sort_by_key(|s| s.0);
        let [(false, mut broken), (true, mut mirror)] = sockets else {
            panic!()
        };
        broken.write_all(&vec![0; 262144]).unwrap();
        let seen = disconnect(broken);
        mirror.write_all(&vec![0; 524288]).unwrap();
        let chosen = task.join().unwrap();
        if !seen {
            return false;
        }
        assert_eq!(chosen, None);
        // A failure must not poison the lock of the other tests.
        let [broken, mirror] =
            [given, BILIBILI_UPOS_MIRROR_HOST].map(|host| SPEEDS.lock().unwrap()[host].1);
        assert_eq!(broken, 0);
        assert!(mirror > 0);
        true
    })
}

#[test]
fn effective_progress_survives_four_resets_then_two_empty_responses() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/media", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let mut starts = vec![];
        for i in 0..9 {
            let (mut socket, _) = listener.accept().unwrap();
            let text = incoming(&mut socket);
            let range = text
                .lines()
                .find_map(|s| s.strip_prefix("range: bytes="))
                .unwrap();
            let (start, end) = range.split_once('-').unwrap();
            let start = start.parse::<usize>().unwrap();
            let n = end.parse::<usize>().unwrap() + 1 - start;
            write!(socket, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {range}/5242897\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n").unwrap();
            if i == 0 {
                assert_eq!(range, "0-5242879");
            } else if start == 5242880 {
                socket.write_all(&[7; 17]).unwrap();
            } else {
                starts.push(start);
                match starts.len() {
                    1..=4 => socket.write_all(&vec![7; 262144]).unwrap(),
                    5 | 6 => (),
                    _ => socket.write_all(&vec![7; n]).unwrap(),
                }
            }
        }
        starts
    });
    let root = test_dir("progress-resets");
    let facts = TrackFacts::default();
    let mut input = request(root.join("song"), vec![candidate(url)]);
    input.request_timeout_ms = default_request_timeout_ms();
    let result = cache_file(&input, &facts).unwrap();
    assert_eq!(
        server.join().unwrap(),
        [0, 262144, 524288, 786432, 1048576, 1048576, 1048576]
    );
    assert_eq!(facts.summary()["retries"], 6);
    assert_eq!(facts.summary()["cuts"], 0);
    assert_eq!(fs::read(result.destination).unwrap(), vec![7; 5242897]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn first_byte_after_3400_ms_is_accepted_and_a_silent_piece_changes_hands_only_three_times() {
    for delayed in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/media", listener.local_addr().unwrap());
        let (ready, began) = mpsc::channel();
        let (done, wait) = mpsc::channel();
        let server = thread::spawn(move || {
            let mut held = Vec::new();
            for i in 0..if delayed { 3 } else { 6 } {
                let (mut socket, _) = listener.accept().unwrap();
                let text = incoming(&mut socket);
                if text.contains("range: bytes=0-5242879\r\n") {
                    write!(socket, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-5242879/5242897\r\nContent-Length: 5242880\r\nConnection: close\r\n\r\n").unwrap();
                    if i != 0 {
                        socket.write_all(&vec![3; 5242880]).unwrap();
                    }
                } else {
                    assert!(text.contains("range: bytes=5242880-5242896\r\n"));
                    if held.is_empty() {
                        ready.send(Instant::now()).unwrap();
                    }
                    held.push(socket);
                }
            }
            wait.recv_timeout(Duration::from_secs(8)).unwrap();
            if delayed {
                let mut tail = held.pop().unwrap();
                write!(tail, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5242880-5242896/5242897\r\nContent-Length: 17\r\nConnection: close\r\n\r\n").unwrap();
                tail.write_all(&[3; 17]).unwrap();
            }
            listener.set_nonblocking(true).unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        });
        let root = test_dir("delayed-headers");
        let facts = TrackFacts::default();
        let mut input = request(root.join("song"), vec![candidate(url)]);
        input.request_timeout_ms = default_request_timeout_ms();
        let mut start = None;
        let after = Duration::from_millis(if delayed { 3400 } else { 21_500 });
        let result = download_cache(
            &input,
            &AtomicBool::new(false),
            None,
            facts.clone(),
            true,
            |_, retry| {
                assert!(retry.is_none());
                start = start.or_else(|| began.try_recv().ok());
                if start.is_some_and(|at| at.elapsed() >= after) {
                    let _ = done.send(());
                    return delayed;
                }
                true
            },
        );
        if delayed {
            assert_eq!(
                fs::read(result.unwrap().destination).unwrap(),
                vec![3; 5242897]
            );
        } else {
            assert_eq!(result.unwrap_err().kind, DownloadErrorKind::Cancelled);
            assert!(!input.destination.exists());
        }
        assert_eq!(facts.summary()["cuts"], if delayed { 0 } else { 3 });
        server.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn queued_range_unsupported_survives_another_workers_error_but_not_cancel() {
    for cancelled in [false, true] {
        let (tx, rx) = mpsc::channel();
        tx.send(SegmentMessage::Finished).unwrap();
        tx.send(SegmentMessage::Failed(MultipartError::RangeUnsupported))
            .unwrap();
        drop(tx);
        let error = if cancelled {
            MultipartError::Download(DownloadError::new(DownloadErrorKind::Cancelled, "cancel"))
        } else {
            MultipartError::Idle
        };
        assert_eq!(
            matches!(
                multipart_failure(error, rx),
                MultipartError::RangeUnsupported
            ),
            !cancelled
        );
    }
}

#[test]
fn steady_segment_completions_do_not_postpone_callback_cancellation() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("http://{address}/media");
    let (abort, wait) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        for i in 0..10 {
            let (mut socket, _) = listener.accept().unwrap();
            // Cancelled between two pieces, the client asks for nothing more.
            let _ = socket.peek(&mut [0]);
            if wait.try_recv().is_ok() {
                return;
            }
            let text = incoming(&mut socket);
            assert!(text.contains(&format!("range: bytes={i}-{i}\r\n")));
            if wait.recv_timeout(Duration::from_millis(90)).is_ok() {
                return;
            }
            let _ = write!(
                socket,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {i}-{i}/10\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx"
            );
        }
    });
    let root = test_dir("rapid");
    let input = request(root.join("song"), vec![candidate(url.clone())]);
    let client = Client::new(
        &input,
        media_redirects(),
        &|| false,
        Some(MEDIA_IDLE_TIMEOUT),
        TransferPurpose::Other {
            maximum_bytes: None,
            patient: false,
        },
    )
    .unwrap();
    let mut observed = None;
    let result = stream_multipart(
        &client,
        &url,
        HeaderMap::new(),
        10,
        &root.join("tmp"),
        &input.destination,
        0,
        1,
        false,
        (1, 1),
        &mut |p, _| {
            // A slow machine can be asked before the first byte is there.
            if p.downloaded_bytes == 0 {
                return true;
            }
            observed = Some(p.downloaded_bytes);
            let _ = abort.send(());
            false
        },
    );
    assert!(
        matches!(result, Err(MultipartError::Download(e)) if e.kind == DownloadErrorKind::Cancelled)
    );
    assert!(matches!(observed, Some(1..=9)));
    assert!(!input.destination.exists());
    drop(TcpStream::connect(address));
    server.join().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_resolver_selects_bounded_requests_and_the_eight_worker_limit() {
    let _serial = cache::SAMPLES.lock().unwrap();
    let given = "upos-shape.bilivideo.com";
    let now = Instant::now() + REMEMBER;
    SPEEDS.lock().unwrap().extend([
        (BILIBILI_UPOS_MIRROR_HOST.into(), (now, 100)),
        (given.into(), (now, 151)),
    ]);
    let root = test_dir("source");
    for bilibili in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        cache::PROXY.set(Some(listener.local_addr().unwrap()));
        let host = if bilibili {
            given
        } else {
            "video.example.test"
        };
        let url = format!("http://{host}/media");
        let total = 8 * MULTIPART_SEGMENT_BYTES + 1;
        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            let text = incoming(&mut first);
            assert!(text.contains(host));
            if bilibili {
                assert!(text.contains("range: bytes=0-5242879\r\n"));
                write!(first, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-5242879/{total}\r\nContent-Length: 5242880\r\nConnection: close\r\n\r\n").unwrap();
            } else {
                assert!(!text.contains("range:"));
                write!(
                    first,
                    "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            }
            drop(first);
            let mut starts = Vec::new();
            for _ in 0..9 {
                let (mut socket, _) = listener.accept().unwrap();
                let text = incoming(&mut socket);
                let range = text
                    .lines()
                    .find_map(|s| s.strip_prefix("range: bytes="))
                    .unwrap();
                let (start, end) = range.split_once('-').unwrap();
                let start = start.parse::<u64>().unwrap();
                let length = end.parse::<u64>().unwrap() + 1 - start;
                assert_eq!(length, MULTIPART_SEGMENT_BYTES.min(total - start));
                starts.push(start);
                write!(socket, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {range}/{total}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
                socket.write_all(&vec![7; length as usize]).unwrap();
            }
            starts.sort_unstable();
            assert_eq!(
                starts,
                (0..9)
                    .map(|i| i * MULTIPART_SEGMENT_BYTES)
                    .collect::<Vec<_>>()
            );
        });
        let input = request(root.join(host), vec![candidate(url)]);
        let result = download_cache(
            &input,
            &AtomicBool::new(false),
            None,
            TrackFacts::default(),
            bilibili,
            |_, _| true,
        )
        .unwrap();
        assert_eq!(result.workers_used, if bilibili { 8 } else { 9 });
        assert_eq!(result.bytes_written, total);
        server.join().unwrap();
        cache::PROXY.set(None);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cancelling_after_one_probe_has_returned_keeps_only_previous_records() {
    let _serial = cache::SAMPLES.lock().unwrap();
    let given = ["cancel-a.akamaized.net", "cancel-b.akamaized.net"];
    let previous = (Instant::now() + REMEMBER, 100);
    SPEEDS
        .lock()
        .unwrap()
        .insert(BILIBILI_UPOS_MIRROR_HOST.into(), previous);
    let input = request(
        "unused".into(),
        given.map(|h| candidate(format!("http://{h}/video"))).into(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let cancelled = AtomicBool::new(false);
    let check = || cancelled.load(Ordering::Acquire);
    let mut client = Client::new(
        &input,
        media_redirects(),
        &check,
        Some(MEDIA_IDLE_TIMEOUT),
        TransferPurpose::Cache(None, Some(TrackFacts::default())),
    )
    .unwrap();
    client.local_proxy(listener.local_addr().unwrap());
    thread::scope(|scope| {
        let task = scope.spawn(|| choose(&client, &input));
        let [mut first, mut second] = given.map(|_| {
            let mut socket = listener.accept().unwrap().0;
            assert!(incoming(&mut socket).contains("cancel-"));
            socket
        });
        first
            .write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
        expect_closed(&mut first);
        cancelled.store(true, Ordering::Release);
        expect_closed(&mut second);
        assert_eq!(task.join().unwrap(), None);
    });
    let speeds = SPEEDS.lock().unwrap();
    assert_eq!(speeds[BILIBILI_UPOS_MIRROR_HOST], previous);
    assert!(given.iter().all(|h| !speeds.contains_key(*h)));
}
