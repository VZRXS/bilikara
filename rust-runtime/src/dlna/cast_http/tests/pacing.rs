// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A single simulated Wi-Fi bottleneck, with real HTTP connections on both sides.
use super::*;
use crate::http_downloader::{DownloadCandidate, DownloadRequest, download_to_path_cancellable};

const QUOTA: usize = 96 * 1024; // 39.3 Mbps shared by both directions
const SIZE: usize = 34 * 1024 * 1024;
const TICK: Duration = Duration::from_millis(20);

#[test]
fn live_seek_grace_requires_the_same_still_active_first_reader_and_body() {
    run(async {
        let endpoint = endpoint().await;
        endpoint
            .publish_live(1, live(LiveOptions::default()), TsMime::Mp2t)
            .unwrap();
        let first = endpoint.expect_get(1, false);
        assert!(endpoint.shared.diag.accepted_get(2).is_none());
        let at = endpoint.shared.diag.accepted_get(1).unwrap();
        assert_eq!(first.await.unwrap(), at);
        let deadline = at - Duration::from_millis(100);
        let cutoff = at + Duration::from_millis(400);
        let check = || endpoint.confirm_live_seek_get(1, deadline, cutoff);
        let cancel = CancellationToken::new();
        let (reader, other) = {
            let current = endpoint.shared.current.lock().unwrap();
            let readers = &current.media.as_ref().unwrap().readers;
            (
                readers.attach_live(cancel.clone(), Some(at)),
                readers.attach_live(
                    CancellationToken::new(),
                    endpoint.shared.diag.accepted_get(1),
                ),
            )
        };
        other.written(188);
        reader.written(0);
        assert!(!check());
        reader.written(188);
        assert!(check());
        assert!(!endpoint.confirm_live_seek_get(1, at, cutoff));
        assert!(!endpoint.confirm_live_seek_get(2, deadline, cutoff));
        cancel.cancel();
        assert!(!check());
        drop(reader);
        assert!(!check());
        endpoint.clear_generation();
        assert!(!check());
    });
}

#[test]
fn live_reconnect_bridges_only_two_seconds_of_the_current_generation() {
    run(async {
        let endpoint = endpoint().await;
        let observer = endpoint.observer();
        endpoint
            .publish_live(1, live(LiveOptions::default()), TsMime::Mp2t)
            .unwrap();
        let reader = {
            let mut current = endpoint.shared.current.lock().unwrap();
            let media = Arc::get_mut(current.media.as_mut().unwrap()).unwrap();
            media.published = Instant::now() - Duration::from_secs(3);
            media.readers.attach(media.cancel.clone())
        };
        reader.writing();
        let initial = endpoint.reader_activity(1).unwrap();
        assert!(initial.attached);
        assert_eq!(initial.written, None);
        reader.written(188);
        let write = endpoint.reader_activity(1).unwrap().written.unwrap();
        reader.writing();
        assert_eq!(endpoint.reader_activity(1).unwrap().written, Some(write));
        assert_eq!(observer.sample(1).unwrap().readers, 1);
        drop(reader);
        assert_eq!(observer.sample(1).unwrap().readers, 0);
        assert!(observer.sample(2).is_none());
        sleep(Duration::from_millis(2050)).await;
        assert!(observer.sample(1).is_none());
        let idle = endpoint.reader_activity(1).unwrap();
        assert!(!idle.attached);
        assert_eq!(idle.written, Some(write));
        endpoint
            .publish_live(2, live(LiveOptions::default()), TsMime::Mp2t)
            .unwrap();
        assert!(endpoint.reader_activity(1).is_none());
        assert_eq!(endpoint.reader_activity(2).unwrap().written, None);
        endpoint.shutdown().await;
    });
}

#[test]
fn pacing_live_stalled_writer_with_a_healthy_lead_keeps_its_budget() {
    run(async {
        use bilikara_rust::download_pacing::{Health, Input, Policy};
        let endpoint = endpoint().await;
        endpoint
            .publish_live(1, live(LiveOptions::default()), TsMime::Mp2t)
            .unwrap();
        let reader = {
            let current = endpoint.shared.current.lock().unwrap();
            let media = current.media.as_ref().unwrap();
            media.readers.attach(media.cancel.clone())
        };
        reader.written(188);
        reader.complete((1_548_000, 0), false);
        reader.writing();
        sleep(Duration::from_millis(875)).await;
        let obs = endpoint.observer().sample(1).unwrap();
        assert!(obs.pending_ms >= 873);
        assert_eq!(obs.lead_ms, Some(1548));
        assert_eq!(obs.health, Health::Healthy);
        let p = Policy::default().step(Input {
            stream: Some((1, 1)),
            health: obs.health,
            downloading: true,
            ..Default::default()
        });
        assert_eq!(p.kbps, 16_000);
        drop(reader);
        endpoint.shutdown().await;
    });
}

#[test]
fn pacing_file_range_tracks_written_bytes_only_and_resets_on_seek() {
    run(async {
        let temp = Temp::new();
        let endpoint = endpoint().await;
        let media = million_byte_file(&endpoint, &temp, 1);
        let observer = endpoint.observer();
        let range = || observer.sample(1).unwrap().file_range;
        let read = |first: u32, last: u32| {
            let ep = &endpoint;
            let uri = &media.uri;
            async move {
                let reply =
                    request(ep, "GET", uri, &format!("Range: bytes={first}-{last}\r\n")).await;
                assert_eq!(reply.status, 206);
                assert_eq!(reply.body().await, million_bytes(first..last + 1));
            }
        };
        read(0, 65_535).await;
        assert_eq!(range(), Some((0, 65_536)));
        read(990_000, 999_999).await;
        assert_eq!(range(), Some((0, 65_536)), "tail probe");
        read(65_536, 199_999).await;
        assert_eq!(range(), Some((0, 200_000)));
        read(500_000, 699_999).await;
        assert_eq!(range(), Some((500_000, 700_000)), "hole after a seek");
        endpoint.reset_file_pacing(2);
        assert_eq!(range(), Some((500_000, 700_000)));
        endpoint.reset_file_pacing(1);
        assert_eq!(range(), None);
        read(100_000, 119_999).await;
        assert_eq!(range(), Some((100_000, 120_000)));
        endpoint.shutdown().await;
    })
}

#[test]
fn pacing_file_keeps_budget_across_a_64_second_range_gap() {
    run(async {
        use crate::app_state::native_session::NativeSession;
        let temp = Temp::new();
        let endpoint = endpoint().await;
        let _file = million_byte_file(&endpoint, &temp, 1);
        let mut session = NativeSession::default();
        session.cast.operation = 7;
        session.cast.generation = 1;
        session.cast.duration = 2.;
        session.cast.output_enabled = true;
        session.cast.owns_playback = true;
        session.cast.phase = crate::native_host::cast_session::Phase::Active;
        let observer = endpoint.observer();
        // Even with a local file reader, no registered non-loopback DLNA
        // endpoint means no authority to constrain cache bandwidth.
        assert!(
            session
                .pacing_observation((7, 1), observer.sample(1))
                .is_none()
        );
        session.pacing.endpoint = Some((7, observer.clone(), Ipv4Addr::new(192, 168, 10, 12)));
        assert_eq!(
            session
                .pacing_observation((7, 1), observer.sample(1))
                .unwrap()
                .need_bps,
            Some(4_000_000)
        );
        {
            let mut current = endpoint.shared.current.lock().unwrap();
            let media = Arc::get_mut(current.media.as_mut().unwrap()).unwrap();
            media.published = Instant::now() - Duration::from_secs(65);
            let reader = media.readers.attach(media.cancel.clone());
            reader.written(188);
        }
        // Simulate the observed break without sleeping in real time.
        {
            let current = endpoint.shared.current.lock().unwrap();
            let media = current.media.as_ref().unwrap();
            media
                .readers
                .age_last_write_for_test(Duration::from_secs(64));
        }
        // Retain the file's demand even after a long prefetch gap. Without
        // positive receiver progress it must still count as a gap.
        let sample = observer
            .sample(1)
            .expect("published file, no active reader");
        assert_eq!(sample.file_bytes, Some(1_000_000));
        assert!(observer.sample(2).is_none());
        let obs = session.pacing_observation((7, 1), Some(sample)).unwrap();
        assert_eq!(obs.readers, 0);
        assert_eq!(obs.need_bps, Some(4_000_000));
        assert!(obs.delivery().gap);
        session.cast.output_enabled = false;
        assert!(session.pacing_observation((7, 1), None).is_none());
        endpoint.shutdown().await;
    });
}

#[test]
fn pacing_disconnected_reader_is_limited_through_recovery_until_disconnect() {
    run(async {
        use crate::app_state::native_session::NativeSession;
        use crate::native_host::cast_session::Phase;
        use bilikara_rust::download_pacing::{Delivery, Input, Policy};
        let endpoint = endpoint().await;
        let mut session = NativeSession::default();
        session.pacing.endpoint = Some((7, endpoint.observer(), Ipv4Addr::new(192, 168, 10, 12)));
        session.cast.operation = 7;
        session.cast.generation = 1;
        session.cast.output_enabled = true;
        session.cast.owns_playback = true;
        let gate = session.pacing.gate.clone();
        let track = gate.track(3);
        for (phase, enabled) in [
            (Phase::Active, true),
            (Phase::Recovering, true),
            (Phase::WaitingNetwork, false),
        ] {
            session.cast.phase = phase;
            session.cast.output_enabled = enabled;
            session.cast.owns_playback = enabled;
            let obs = session
                .pacing_observation((7, 1), None)
                .expect("same cast, long reader gap");
            let policy = session.pacing.step(Input {
                stream: Some((7, 1)),
                delivery: Delivery {
                    gap: obs.readers == 0,
                    ..Default::default()
                },
                downloading: true,
                ..Default::default()
            });
            assert_eq!(policy.kbps, 4000);
            gate.publish(policy, 0);
            assert!(!gate.downloads_quiet());
            assert!(track.read_budget(65536, || Ok(())).unwrap().1.is_some());
        }
        session.cast.operation += 1;
        session.cast.phase = Phase::Recovering;
        assert!(session.pacing_observation((8, 1), None).is_none());
        gate.publish(Policy::default(), 0);
        assert_eq!(track.read_budget(65536, || Ok(())).unwrap(), (65536, None));
        endpoint.shutdown().await;
    });
}

#[test]
fn cache_download_yields_to_live_until_next_song_is_due() {
    run(async {
        timeout(Duration::from_secs(35), shared_link())
            .await
            .unwrap();
    });
}

async fn shared_link() {
    let temp = Temp::new();
    let dst = temp.0.join("download");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let request = DownloadRequest {
        schema_version: 1,
        candidates: vec![DownloadCandidate {
            url: format!("http://{}/media", listener.local_addr().unwrap()),
            headers: vec![],
        }],
        destination: dst.clone(),
        connect_timeout_ms: 3000,
        request_timeout_ms: 30000,
        attempts_per_candidate: 1,
    };
    let endpoint = endpoint().await;
    let stream = live(LiveOptions::default());
    push(&stream, 0, 0, true);
    let media = endpoint
        .publish_live(1, stream.clone(), TsMime::Mp2t)
        .unwrap();
    let mut socket = connect(&endpoint, None, true).await;
    socket
        .write_all(
            format!(
                "GET {} HTTP/1.1\r\nHost: fixture\r\n\r\n",
                target(&media.uri)
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut tv = reply(socket).await.socket;
    let mut first = [0; 188];
    tv.read_exact(&mut first).await.unwrap();
    let mut controller = crate::app_state::native_session::pacing::Controller::default();
    let meter = endpoint.observer();
    let gate = controller.gate.clone();
    let track = gate.track(42);
    let advance = |controller: &mut crate::app_state::native_session::pacing::Controller,
                   tick: u64| {
        use bilikara_rust::download_pacing::{Input, Next};
        let obs = meter.sample(1).expect("live media still serving");
        let now_ms = tick * 20;
        let policy = controller.step(Input {
            link: None,
            delivery: obs.delivery(),
            now_ms,
            stream: Some((1, 1)),
            health: obs.health,
            downloading: true,
            progress: None,
            next: Some(Next {
                token: 42,
                playback: 1,
                remaining_ms: 38_000 - now_ms,
            }),
        });
        gate.publish(policy, now_ms);
        if tick == 400 {
            assert_eq!(
                gate.authorized(),
                42,
                "head did not enter priority: {policy:?}"
            );
        }
        policy.kbps as usize
    };
    let mut ordinary = advance(&mut controller, 0);
    // What arrives at the downloader is what its budget let through. The sender only
    // knows what the socket buffers took, and those grow while it writes.
    let arrivals = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = arrivals.clone();
    let task = tokio::task::spawn_blocking(move || {
        download_to_path_cancellable(
            &request,
            &AtomicBool::new(false),
            Some(track),
            move |now, _| {
                log.lock()
                    .unwrap()
                    .push((Instant::now(), now.downloaded_bytes));
                true
            },
        )
        .unwrap()
    });
    let (mut cdn, _) = listener.accept().await.unwrap();
    socket2::SockRef::from(&cdn)
        .set_send_buffer_size(64 * 1024)
        .unwrap();
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        header.push(cdn.read_u8().await.unwrap());
    }
    // An unbounded response exercises the streaming fallback, not just Range.
    cdn.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut sent = 0;
    let mut received = 0;
    let data = vec![0x59; QUOTA];
    let mut buf = vec![0; QUOTA];
    let unit = packet(256, 1, true).repeat(112); // 8.42 Mbps, one key unit per tick
    // The media timestamps, quota and due time use a fixed 20 ms timeline.
    // Delay reschedules relative to each late wake (400 ticks took 12.52 s
    // on Windows); catch up to the original schedule instead.
    let started = Instant::now();
    let mut ticks = tokio::time::interval(TICK);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);
    let mut at_due = 0;
    // The budget runs on the real clock, which a late wake moves away from the ticks.
    let mut priority_from = started;
    let mut priority_to = started;
    let mut units = 0;
    for tick in 1..=600 {
        ticks.tick().await;
        // After four seconds of just-in-time production, refill a three
        // second lead within the live producer's five-second burst.
        for _ in 0..if tick == 200 { 151 } else { 1 } {
            units += 1;
            stream
                .push(CastEvent::Data {
                    bytes: &unit,
                    time_us: units * 20_000,
                    key: true,
                })
                .unwrap();
        }
        if tick == 400 {
            let elapsed = started.elapsed().as_millis();
            eprintln!("shared link tick 400 at {elapsed} ms");
            assert!(
                (7800..=8800).contains(&elapsed),
                "fixture clock drift: {elapsed} ms"
            );
        }
        // The same next song crosses 30 seconds at tick 400. No restart.
        if tick % 10 == 0 {
            let budget = advance(&mut controller, tick as u64);
            if tick < 400 {
                ordinary = budget;
            }
        }
        if tick == 400 {
            at_due = sent;
            priority_from = Instant::now();
        }
        if tick == 550 {
            priority_to = Instant::now();
        }
        // Downloads win contested airtime. Only unused quota reaches the TV.
        let mut free = QUOTA;
        while free > 0 && sent < SIZE {
            match cdn.try_write(&data[..free.min(SIZE - sent)]) {
                Ok(0) => panic!("download closed early"),
                Ok(n) => {
                    sent += n;
                    free -= n;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
        while free > 0 {
            match tv.try_read(&mut buf[..free]) {
                Ok(0) => panic!("receiver closed early"),
                Ok(n) => {
                    received += n;
                    free -= n;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
    }
    stream.finish(true);
    gate.publish(Default::default(), 0);
    while sent < SIZE {
        let n = QUOTA.min(SIZE - sent);
        cdn.write_all(&data[..n]).await.unwrap();
        sent += n;
    }
    cdn.shutdown().await.unwrap();
    let mut tail = vec![];
    received += tv.read_to_end(&mut tail).await.unwrap();
    task.await.unwrap();
    let evidence = endpoint.evidence();
    let report = endpoint.shutdown().await;
    eprintln!("live jumps: {}", serde_json::json!(evidence)["jumps"]);
    let jumps = report
        .stages
        .iter()
        .filter(|e| e.stage == HttpStage::LiveJump)
        .count();
    assert_eq!(
        jumps, 0,
        "cache traffic starved live delivery, bytes before deadline: {at_due}"
    );
    assert_eq!(received, 750 * unit.len());
    assert!(at_due < SIZE / 2, "background transfer took the whole link");
    let bytes_per_second = (50 * unit.len() * 2).max(ordinary * 1000 / 8);
    let arrivals: Vec<_> = std::mem::take(&mut *arrivals.lock().unwrap())
        .into_iter()
        .filter(|(at, _)| (priority_from..=priority_to).contains(at))
        .collect();
    let ((from, before), (to, after)) = (arrivals[0], arrivals[arrivals.len() - 1]);
    let priority_time = to - from;
    assert!(priority_time > Duration::from_secs(2), "{priority_time:?}");
    let target = bytes_per_second * priority_time.as_millis() as usize / 1000;
    let priority = (after - before) as usize;
    eprintln!(
        "before priority: {at_due} bytes, priority: {priority} bytes in {priority_time:?}, target {target}"
    );
    assert!(
        (target * 9 / 10..=target * 11 / 10).contains(&priority),
        "priority must use the higher of twice the media rate and the prior budget"
    );
    assert_eq!(sent, SIZE);
    let file = std::fs::read(dst).unwrap();
    assert_eq!(file.len(), SIZE);
    assert!(file.iter().all(|&b| b == 0x59));
}
