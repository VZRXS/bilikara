// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[test]
fn late_join_before_delivery_preserves_first_gop_for_every_cursor() {
    for gop in [1, 2, 5] {
        for ms in [0, 4800, 5200, 8000, 12000] {
            let (stream, mut producer) = LiveStream::playback().unwrap();
            producer.start(start()).unwrap();
            for i in 0..=5 {
                producer
                    .push(
                        &packet(256, i, i % gop == 0),
                        i64::from(i) * 1_000_000,
                        i % gop == 0,
                    )
                    .unwrap();
            }
            stream.advance_if_running(Duration::from_millis(ms));
            for _ in 0..2 {
                assert!(
                    matches!(
                        stream.read(&mut live::Cursor::new()),
                        live::Read::Data {
                            time_us: 0,
                            playback_us: 0,
                            jump: None,
                            ..
                        }
                    ),
                    "wait {ms} ms, GOP {gop} s"
                );
            }
            assert_eq!(stream.clock().0, Duration::ZERO);
            assert_eq!(stream.snapshot().buffered_bytes, 6 * 188);
            producer.finish(true).unwrap();
        }
    }
}

#[test]
fn a_pause_and_a_resume_can_be_told_a_moment_later() {
    let near = |stream: &LiveStream, seconds: f64| {
        let at = stream.clock().0.as_secs_f64();
        assert!((at - seconds).abs() < 0.1, "{at}, not {seconds}");
    };
    let stream = LiveStream::begun(Duration::from_secs(30));
    stream.pause_at(Duration::from_secs(29), false);
    near(&stream, 29.0);
    // It cannot go on in the future, nor before it stood still.
    stream.resume_from(Duration::from_secs(60));
    near(&stream, 30.0);
    // The producer is never further ahead than its lead allows.
    stream.pause_at(Duration::from_secs(10), false);
    near(&stream, 28.0);
    stream.resume_from(Duration::from_millis(500));
    near(&stream, 28.5);
    stream.pause_at(Duration::MAX, false);
    near(&stream, 28.5);
    assert_eq!(LiveStream::playback().unwrap().0.elapsed(), None);
}

#[test]
fn late_join_http_first_byte_releases_pacing_once_and_rejoin_uses_current_key() {
    run(async {
        let endpoint = endpoint().await;
        let (stream, mut producer) = LiveStream::playback().unwrap();
        producer.start(start()).unwrap();
        let media = endpoint
            .publish_live(1, stream.clone(), TsMime::Mp2t)
            .unwrap();
        assert_eq!(request(&endpoint, "HEAD", &media.uri, "").await.status, 200);
        // A GET that sees only headers and leaves before any data.
        stream.set_paused(true, false);
        drop(request(&endpoint, "GET", &media.uri, "").await);
        until(|| endpoint.live_consumption(1).unwrap().active == 0).await;
        stream.set_paused(false, false);
        stream.advance_if_running(Duration::from_secs(12));
        assert_eq!(stream.clock().0, Duration::ZERO);
        for i in 0..=5 {
            producer
                .push(&packet(256, i, true), i64::from(i) * 1_000_000, true)
                .unwrap();
        }
        let task = std::thread::spawn(move || {
            producer
                .push_paced(
                    &packet(256, 6, true),
                    5_020_000,
                    true,
                    Duration::from_millis(20),
                )
                .unwrap();
            producer.finish(true).unwrap();
        });
        sleep(Duration::from_millis(60)).await;
        assert!(!task.is_finished());
        let first = request(&endpoint, "GET", &media.uri, "").await.body().await;
        task.join().unwrap();
        assert_eq!(first.len(), 7 * 188);
        assert_eq!(first[22], 0);
        assert!(stream.clock().0 > Duration::ZERO);
        stream.set_elapsed(Duration::from_millis(4200));
        let mut again = request(&endpoint, "GET", &media.uri, "").await;
        let mut packet = [0; 188];
        timeout(Duration::from_secs(2), again.socket.read_exact(&mut packet))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(packet[22], 4);
        // Check at the join, before pacing the remaining response could
        // hide a clock restart by waiting for the same four seconds again.
        assert!(stream.clock().0 >= Duration::from_secs(4));
        assert_eq!(again.body().await.len(), 2 * 188);
        let diag = endpoint.shutdown().await;
        assert_eq!(
            diag.stages
                .iter()
                .filter(|s| s.stage == HttpStage::FirstByte)
                .count(),
            1
        );
        assert!(!diag.stages.iter().any(|s| s.stage == HttpStage::LiveJump));
    });
}

#[test]
fn late_join_after_eviction_records_the_first_retained_key() {
    run(async {
        let endpoint = endpoint().await;
        let (stream, mut producer) = LiveStream::playback().unwrap();
        producer.start(start()).unwrap();
        // Only the synthetic unpaced input can evict before first delivery.
        // Normal paced preroll is at most five seconds, retention at least ten.
        for i in 0..=18 {
            push(&stream, i64::from(i) * 1_000_000, i, true);
        }
        assert_eq!(stream.snapshot().retained_span, Duration::from_secs(10));
        producer.finish(true).unwrap();
        let media = endpoint
            .publish_live(1, stream.clone(), TsMime::Mp2t)
            .unwrap();
        let mut response = request(&endpoint, "GET", &media.uri, "").await;
        let mut first = [0; 188];
        timeout(
            Duration::from_secs(2),
            response.socket.read_exact(&mut first),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(first[22], 8);
        assert!(stream.clock().0 < Duration::from_secs(2));
        endpoint.shutdown().await;
    });
}

#[test]
fn late_join_no_get_releases_the_waiting_producer() {
    run(async {
        for exit in ["timeout", "replace", "shutdown"] {
            let endpoint = endpoint().await;
            let (stream, mut producer) = LiveStream::playback().unwrap();
            producer.start(start()).unwrap();
            producer.push(&packet(256, 0, true), 0, true).unwrap();
            endpoint
                .publish_live(1, stream.clone(), TsMime::Mp2t)
                .unwrap();
            let receipt = endpoint.expect_get(1, true);
            let (ready, waiting) = tokio::sync::oneshot::channel();
            let task = std::thread::spawn(move || {
                ready.send(()).unwrap();
                producer.push_paced(
                    &packet(256, 1, true),
                    5_010_000,
                    true,
                    Duration::from_millis(10),
                )
            });
            waiting.await.unwrap();
            assert!(timeout(Duration::from_millis(80), receipt).await.is_err());
            assert!(!task.is_finished());
            assert_eq!(stream.clock().0, Duration::ZERO);
            assert_eq!(stream.snapshot().error, None);
            match exit {
                "timeout" => endpoint.clear_generation(),
                "replace" => {
                    endpoint
                        .publish_live(2, live(LiveOptions::default()), TsMime::Mp2t)
                        .unwrap();
                }
                _ => {
                    let diag = timeout(Duration::from_secs(3), endpoint.shutdown())
                        .await
                        .unwrap();
                    assert!(!diag.first_get_written);
                }
            }
            until(|| task.is_finished()).await;
            assert_eq!(task.join().unwrap(), Err(LiveError::Cancelled), "{exit}");
        }
    });
}

#[test]
fn late_join_first_packet_disconnect_and_parallel_reader_preserve_tv_clock() {
    async fn first_packet(endpoint: &CastEndpoint, uri: &str, key: u8) -> Reply {
        let mut response = request(endpoint, "GET", uri, "Range: bytes=0-\r\n").await;
        let mut bytes = [0; 188];
        timeout(
            Duration::from_secs(2),
            response.socket.read_exact(&mut bytes),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(bytes[22], key);
        response
    }

    run(async {
        let endpoint = endpoint().await;
        let (stream, mut producer) = LiveStream::playback().unwrap();
        producer.start(start()).unwrap();
        producer.push(&packet(256, 0, true), 0, true).unwrap();
        let media = endpoint
            .publish_live(1, stream.clone(), TsMime::Mp2t)
            .unwrap();
        // Close after the only available packet. Freeze just long enough
        // for the writer to observe the FIN without sending another packet.
        drop(first_packet(&endpoint, &media.uri, 0).await);
        until(|| stream.clock().0 > Duration::ZERO).await;
        stream.set_paused(true, false);
        until(|| endpoint.live_consumption(1).unwrap().active == 0).await;
        stream.set_paused(false, false);
        for i in 1..=5 {
            producer
                .push(&packet(256, i, true), i64::from(i) * 1_000_000, true)
                .unwrap();
        }
        stream.advance_if_running(Duration::from_millis(2100));
        let tv = first_packet(&endpoint, &media.uri, 2).await;
        assert!(stream.clock().0 >= Duration::from_secs(2));
        stream.advance_if_running(Duration::from_secs(2));
        assert_eq!(request(&endpoint, "HEAD", &media.uri, "").await.status, 200);
        let side = first_packet(&endpoint, &media.uri, 4).await;
        assert_eq!(endpoint.live_consumption(1).unwrap().active, 2);
        assert!(stream.clock().0 >= Duration::from_secs(4));
        drop((side, tv));
        endpoint.shutdown().await;
    });
}

#[test]
fn late_join_pause_or_cancel_cannot_start_the_clock() {
    let (stream, mut producer) = LiveStream::playback().unwrap();
    producer.start(start()).unwrap();
    stream.set_paused(true, true);
    stream.set_paused(false, false);
    let task = std::thread::spawn(move || {
        producer.push_paced(
            &packet(256, 1, true),
            5_100_000,
            true,
            Duration::from_millis(100),
        )
    });
    stream.advance_if_running(Duration::from_secs(12));
    assert_eq!(stream.clock().0, Duration::ZERO);
    stream.cancel();
    assert_eq!(task.join().unwrap(), Err(LiveError::Cancelled));
}

#[test]
fn external_producer_lag_jumps_to_playback_keyframe_with_timestamp_basis() {
    let (stream, mut producer) = LiveStream::external(LiveOptions::default()).unwrap();
    producer.start(start()).unwrap();
    let mut cursor = live::Cursor::new();
    producer.push(&packet(256, 0, true), 0, true).unwrap();
    assert!(matches!(
        stream.read(&mut cursor),
        live::Read::Data {
            time_us: 0,
            jump: None,
            ..
        }
    ));
    stream.set_elapsed(Duration::from_millis(4500));
    for i in 1..=9 {
        producer
            .push(
                &packet(256, i, i % 2 == 0),
                i64::from(i) * 1_000_000,
                i % 2 == 0,
            )
            .unwrap();
    }
    stream.set_elapsed(Duration::from_millis(6500));
    match stream.read(&mut cursor) {
        live::Read::Data {
            chunks,
            time_us,
            jump,
            start: basis,
            ..
        } => {
            let (reason, lag_ms) = jump.unwrap();
            assert_eq!(reason, evidence::JumpReason::Lag);
            assert!((5500..=8000).contains(&lag_ms));
            assert_eq!(time_us, 6_000_000);
            assert_eq!(basis, start());
            assert_eq!(chunks[0][21], 0x65);
            assert_eq!(chunks[0][22], 6);
        }
        _ => panic!("lagged external stream must jump to a playback keyframe"),
    }
    producer.finish(true).unwrap();
}

#[test]
fn external_producer_http_joins_playback_keyframe_and_rewrites_each_reader() {
    run(async {
        let endpoint = endpoint().await;
        let (stream, mut producer) = LiveStream::external(LiveOptions::default()).unwrap();
        let media = endpoint
            .publish_live(1, stream.clone(), TsMime::Mp2t)
            .unwrap();
        producer.start(start()).unwrap();
        assert!(
            matches!(producer.pacing(), crate::experimental_libav::cast_mux::CastPacing::Realtime { burst } if burst == Duration::from_secs(5))
        );
        for i in 0..=5 {
            producer
                .push(
                    &packet(256, i, i % 2 == 0),
                    i64::from(i) * 1_000_000,
                    i % 2 == 0,
                )
                .unwrap();
        }
        stream.set_elapsed(Duration::from_millis(2500));
        producer.finish(true).unwrap();
        for _ in 0..2 {
            let response = request(&endpoint, "GET", &media.uri, "Range: bytes=1-2\r\n").await;
            assert_eq!(response.status, 200);
            assert!(!response.headers.contains_key("content-length"));
            let bytes = response.body().await;
            assert_eq!(bytes.len(), 4 * 188);
            for (i, p) in bytes.chunks_exact(188).enumerate() {
                assert_eq!(p[22], i as u8 + 2);
                assert_eq!(p[3] & 15, i as u8);
            }
            assert_eq!(bytes[21], 0x65);
        }
        let diagnostics = endpoint.shutdown().await;
        let gets: Vec<_> = diagnostics
            .stages
            .iter()
            .filter(|e| e.stage == HttpStage::Get)
            .collect();
        assert_eq!(gets.len(), 2);
        assert!(
            gets.iter()
                .all(|e| e.media_time_us == Some(2_000_000) && e.live_start == Some(start()))
        );
    });
}

#[test]
fn external_producer_survives_reader_disconnect_but_generation_retirement_cancels() {
    run(async {
        let endpoint = endpoint().await;
        let (stream, mut producer) = LiveStream::external(LiveOptions::default()).unwrap();
        producer.start(start()).unwrap();
        producer.push(&packet(256, 0, true), 0, true).unwrap();
        let media = endpoint
            .publish_live(1, stream.clone(), TsMime::Mp2t)
            .unwrap();
        let mut response = request(&endpoint, "GET", &media.uri, "").await;
        let mut bytes = [0; 188];
        timeout(
            Duration::from_secs(3),
            response.socket.read_exact(&mut bytes),
        )
        .await
        .unwrap()
        .unwrap();
        drop(response);
        assert!(!producer.cancellation().load(Ordering::Acquire));
        producer
            .push(&packet(256, 1, false), 100_000, false)
            .unwrap();
        let (replacement, next) = LiveStream::external(LiveOptions::default()).unwrap();
        endpoint.publish_live(2, replacement, TsMime::Mpeg).unwrap();
        assert!(producer.cancellation().load(Ordering::Acquire));
        assert_eq!(
            producer.push(&packet(256, 2, true), 200_000, true),
            Err(LiveError::Cancelled)
        );
        assert_eq!(producer.finish(true), Err(LiveError::Cancelled));
        assert_eq!(stream.snapshot().buffered_bytes, 0);
        assert_eq!(request(&endpoint, "GET", &media.uri, "").await.status, 404);
        endpoint.shutdown().await;
        assert!(next.cancellation().load(Ordering::Acquire));
    });
}

#[test]
fn external_producer_drop_and_error_wake_waiting_reader() {
    run(async {
        for explicit in [false, true] {
            let (stream, mut producer) = LiveStream::external(LiveOptions::default()).unwrap();
            producer.start(start()).unwrap();
            let notified = stream.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            assert!(matches!(
                stream.read(&mut live::Cursor::new()),
                live::Read::Wait
            ));
            if explicit {
                assert_eq!(producer.finish(false), Err(LiveError::ProducerFailed));
            } else {
                drop(producer);
            }
            timeout(Duration::from_secs(1), notified).await.unwrap();
            assert!(matches!(
                stream.read(&mut live::Cursor::new()),
                live::Read::End(Err(LiveError::ProducerFailed))
            ));
        }
    });
}

#[test]
fn external_producer_preserves_invalid_event_and_buffer_limit() {
    for invalid in [true, false] {
        let (stream, mut producer) = LiveStream::external(LiveOptions {
            max_bytes: 188 * 128,
            ..LiveOptions::default()
        })
        .unwrap();
        producer.start(start()).unwrap();
        let error = if invalid {
            producer.push(&packet(256, 0, false), 0, false).unwrap_err()
        } else {
            let bytes = packet(256, 0, true).repeat(128);
            producer.push(&bytes, 0, true).unwrap();
            producer.push(&packet(256, 1, false), 1, false).unwrap_err()
        };
        assert_eq!(
            error,
            if invalid {
                LiveError::InvalidEvent
            } else {
                LiveError::BufferLimit
            }
        );
        assert_eq!(producer.finish(true), Err(error));
        assert_eq!(stream.snapshot().error, Some(error));
    }
}

#[test]
fn external_producer_ahead_fails_before_eviction_and_wakes_readers() {
    run(async {
        let (stream, mut producer) = LiveStream::external(LiveOptions::default()).unwrap();
        producer.start(start()).unwrap();
        producer.push(&packet(256, 0, true), 0, true).unwrap();
        producer
            .push(&packet(256, 2, true), 2_000_000, true)
            .unwrap();
        let before = stream.snapshot();
        let notified = stream.wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        // At a near-zero playback point, accepting 12s would evict the GOP at
        // zero under the ten-second retention window and move a TV's join to 2s.
        assert_eq!(
            producer.push(&packet(256, 12, true), 12_000_000, true),
            Err(LiveError::ProducerAhead)
        );
        timeout(Duration::from_secs(1), notified).await.unwrap();
        let after = stream.snapshot();
        assert_eq!(after.buffered_bytes, before.buffered_bytes);
        assert_eq!(after.keyframes, before.keyframes);
        assert_eq!(after.retained_span, before.retained_span);
        assert_eq!(after.error, Some(LiveError::ProducerAhead));
        assert!(after.finished);
        assert!(matches!(
            stream.read(&mut live::Cursor::new()),
            live::Read::End(Err(LiveError::ProducerAhead))
        ));
        // Waiting cannot resume a failed generation or overwrite its cause.
        stream.set_elapsed(Duration::from_secs(20));
        assert_eq!(
            producer.push(&packet(256, 13, true), 13_000_000, true),
            Err(LiveError::ProducerAhead)
        );
        assert_eq!(producer.finish(false), Err(LiveError::ProducerAhead));
    });
}

#[test]
fn external_producer_lead_tracks_elapsed_time_and_configured_burst() {
    fn assert_send<T: Send>() {}
    assert_send::<LiveProducer>();
    for burst in [
        Duration::ZERO,
        Duration::from_secs(2),
        Duration::from_secs(5),
    ] {
        let (stream, mut producer) = LiveStream::external(LiveOptions {
            burst,
            ..LiveOptions::default()
        })
        .unwrap();
        producer.start(start()).unwrap();
        producer.push(&packet(256, 0, true), 0, true).unwrap();
        // The inclusive initial burst boundary is valid, including zero lead.
        let lead = burst.as_micros() as i64;
        producer.push(&packet(256, 1, true), lead, true).unwrap();
        stream.set_elapsed(Duration::from_secs(3));
        producer
            .push(&packet(256, 2, true), 3_000_000 + lead, true)
            .unwrap();
        assert_eq!(
            producer.push(&packet(256, 3, true), 4_000_000 + lead, true),
            Err(LiveError::ProducerAhead)
        );
        assert_eq!(producer.finish(true), Err(LiveError::ProducerAhead));
    }
}
