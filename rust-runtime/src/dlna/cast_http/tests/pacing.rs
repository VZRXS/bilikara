//! A single simulated Wi-Fi bottleneck, with real HTTP connections on both sides.
use super::*;
use crate::http_downloader::{DownloadCandidate, DownloadRequest, download_to_path_cancellable};

const QUOTA: usize = 96 * 1024; // 39.3 Mbps shared by both directions
const SIZE: usize = 34 * 1024 * 1024;
const TICK: Duration = Duration::from_millis(20);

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
        reader.written(188);
        assert_eq!(observer.sample(1).unwrap().readers, 1);
        drop(reader);
        assert_eq!(observer.sample(1).unwrap().readers, 0);
        assert!(observer.sample(2).is_none());
        sleep(Duration::from_millis(2050)).await;
        assert!(observer.sample(1).is_none());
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
    };
    advance(&mut controller, 0);
    let task = tokio::task::spawn_blocking(move || {
        download_to_path_cancellable(&request, &AtomicBool::new(false), Some(track), |_, _| true)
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
    let mut ticks = tokio::time::interval(TICK);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut at_due = 0;
    let mut after_due = 0;
    for tick in 1..=600 {
        ticks.tick().await;
        stream
            .push(CastEvent::Data {
                bytes: &unit,
                time_us: tick * 20_000,
                key: true,
            })
            .unwrap();
        // The same next song crosses 30 seconds at tick 400. No restart.
        if tick % 10 == 0 {
            advance(&mut controller, tick as u64);
        }
        if tick == 400 {
            at_due = sent;
        }
        if tick == 550 {
            after_due = sent;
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
        // Full speed may starve the TV. Add spare airtime in that phase to
        // measure the override independently of the congestion regression.
        if tick >= 400 {
            free = QUOTA;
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
    assert_eq!(received, 600 * unit.len());
    assert!(at_due < SIZE / 2, "background transfer took the whole link");
    assert!(
        after_due - at_due >= 150 * QUOTA * 9 / 10,
        "next song still throttled"
    );
    assert_eq!(sent, SIZE);
    let file = std::fs::read(dst).unwrap();
    assert_eq!(file.len(), SIZE);
    assert!(file.iter().all(|&b| b == 0x59));
}
