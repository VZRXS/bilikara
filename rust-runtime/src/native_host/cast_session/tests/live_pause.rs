use super::*;

#[tokio::test]
async fn pacing_releases_only_during_pure_live_pause() {
    use crate::app_state::native_session::NativeSession;
    use crate::dlna::cast_http::CastEndpoint;
    let endpoint = CastEndpoint::bind_pipeline().await.unwrap();
    let mut session = NativeSession::default();
    session.pacing.endpoint = Some((7, endpoint.observer(), "192.168.1.2".parse().unwrap()));
    session.cast.operation = 7;
    session.cast.generation = 1;
    session.cast.mode = Mode::Live;
    session.cast.output_enabled = true;
    session.cast.owns_playback = true;
    session.cast.phase = Phase::Active;
    session.cast.paused = true;
    assert!(session.pacing_observation((7, 1), None).is_none());
    session.cast.paused = false;
    assert!(session.pacing_observation((7, 1), None).is_some());
    session.cast.paused = true;
    session.cast.composited = Some("h264");
    assert!(session.pacing_observation((7, 1), None).is_some());
    session.cast.composited = None;
    session.cast.mode = Mode::File;
    assert!(session.pacing_observation((7, 1), None).is_some());
    endpoint.shutdown().await;
}

fn setup(timeout: u64) -> (Host, Receiver) {
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(timeout));
    receiver.state.lock().unwrap().captured_ts = Some(Vec::new());
    let host = Host::new();
    host.use_long_media();
    host.connect(receiver.renderer());
    host.wait(|s| {
        s["cast"]["effective_mode"] == "live" && receiver.state.lock().unwrap().bytes > 0
    });
    receiver.state.lock().unwrap().actions.clear();
    (host, receiver)
}

// Compare the samples bracketing the actual HTTP pause boundary. Video
// reorder can make PTS go backwards briefly, but never by the hold duration.
fn assert_contiguous(ts: &[u8], boundary: usize) {
    let mut pts = Vec::new();
    let mut pcr = Vec::new();
    for (index, p) in ts.chunks_exact(188).enumerate() {
        assert_eq!(p[0], 0x47);
        let mut offset = 4;
        if p[3] & 0x20 != 0 {
            if p[4] > 0 && index * 188 >= boundary {
                assert_eq!(p[5] & 0x80, 0, "unexpected live jump");
            }
            if p[4] >= 7 && p[5] & 0x10 != 0 {
                pcr.push((
                    index * 188,
                    (u64::from(u32::from_be_bytes(p[6..10].try_into().unwrap())) << 1)
                        | u64::from(p[10] >> 7),
                ));
            }
            offset += 1 + usize::from(p[4]);
        }
        if p[1] & 0x40 != 0 && p[3] & 0x10 != 0 && offset + 14 <= 188 {
            let pes = &p[offset..];
            if pes.starts_with(&[0, 0, 1]) && pes[3] & 0xf0 == 0xe0 && pes[7] & 0x80 != 0 {
                let t = &pes[9..14];
                pts.push((
                    index * 188,
                    (u64::from(t[0] & 14) << 29)
                        | (u64::from(t[1]) << 22)
                        | (u64::from(t[2] >> 1) << 15)
                        | (u64::from(t[3]) << 7)
                        | u64::from(t[4] >> 1),
                ));
            }
        }
    }
    for samples in [pts, pcr] {
        let cut = samples.partition_point(|(offset, _)| *offset < boundary);
        assert!(
            cut > 0 && cut < samples.len(),
            "missing timestamp at {boundary}"
        );
        assert!(
            samples[cut].1.abs_diff(samples[cut - 1].1) < 45_000,
            "jump at {boundary}: {:?}",
            &samples[cut - 1..=cut]
        );
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real time pause windows"]
fn unchanged_stream_after_15_and_74_seconds() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for (seconds, l0) in [(15, true), (74, false)] {
        let _without = l0.then(WithoutL1::new);
        let (host, receiver) = setup(180);
        let first = host.snapshot()["cast"]["generation"].clone();
        assert_eq!(
            host.snapshot()["media_output"]["pipeline_level"],
            if l0 { "L0" } else { "L1" }
        );
        assert_eq!(host.command("pause")["cast"]["is_paused"], true);
        assert!(
            receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| a == "Pause")
        );
        thread::sleep(Duration::from_millis(500));
        let bytes = receiver.state.lock().unwrap().bytes;
        thread::sleep(Duration::from_secs(seconds));
        assert_eq!(receiver.state.lock().unwrap().bytes, bytes);
        assert_eq!(host.command("play")["cast"]["is_paused"], false);
        host.wait(|_| {
            recent_outputs()
                .iter()
                .any(|o| o["live_pause"]["resume_ms"].is_u64())
        });
        thread::sleep(Duration::from_millis(650));
        assert_contiguous(
            receiver.state.lock().unwrap().captured_ts.as_ref().unwrap(),
            bytes as usize,
        );
        assert_eq!(host.snapshot()["cast"]["generation"], first);
        assert!(
            !receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| a == "Stop" || a == "SetAVTransportURI")
        );
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; hardware Pause and DSP"]
fn remote_pause_and_dsp_edit_defer_rebuild_until_play() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let first = host.snapshot()["cast"]["generation"].clone();
    receiver.state.lock().unwrap().state = "PAUSED_PLAYBACK";
    host.wait(|s| s["cast"]["is_paused"] == true);
    thread::sleep(Duration::from_millis(300));
    let before = receiver.state.lock().unwrap().bytes;
    thread::sleep(Duration::from_secs(1));
    assert_eq!(receiver.state.lock().unwrap().bytes, before);
    receiver.state.lock().unwrap().state = "PLAYING";
    host.wait(|s| s["cast"]["is_paused"] == false && receiver.state.lock().unwrap().bytes > before);
    assert_eq!(host.snapshot()["cast"]["generation"], first);
    assert!(
        !receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| matches!(a.as_str(), "Pause" | "Play" | "Stop" | "SetAVTransportURI"))
    );
    host.command("pause");
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    assert_eq!(host.snapshot()["cast"]["generation"], first);
    assert_eq!(host.command("play")["cast"]["is_paused"], false);
    assert_ne!(host.snapshot()["cast"]["generation"], first);
    assert!(
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["fallback"] == "settings_changed")
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; idle HTTP close"]
fn late_close_trials_null_keepalive_on_next_pause() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(17);
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(60));
    host.command("pause");
    host.wait(|_| {
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["learned"] == "try_keepalive")
    });
    host.wait(|_| {
        receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| a == "Stop")
    });
    host.command("play");
    host.command("pause");
    thread::sleep(Duration::from_millis(300));
    let before = receiver.state.lock().unwrap().bytes;
    host.wait(|_| receiver.state.lock().unwrap().bytes > before);
    assert_eq!(receiver.state.lock().unwrap().bytes - before, 188);
    host.command("play");
    host.wait(|_| {
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["learned"] == "keepalive")
    });
}

fn fallback(reason: &str) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(if reason == "reader_closed" { 8 } else { 180 });
    let stalled = matches!(reason, "no_progress" | "frozen_position");
    if reason == "frozen_position" {
        // Prove that this receiver has a real clock before it freezes at 4.
        receiver.state.lock().unwrap().position = 2;
        host.wait(|s| s["cast"]["position"] == 2.0);
    }
    {
        let mut r = receiver.state.lock().unwrap();
        r.fault_on = (reason == "soap_701").then_some("Pause");
        r.ignore_pause = reason == "no_confirmation";
        r.ignore_resume = reason == "no_progress";
        r.position = 4;
    }
    host.wait(|s| s["cast"]["position"] == 4.0);
    let first = host.snapshot()["cast"]["generation"].as_u64().unwrap();
    let began = Instant::now();
    let paused = host.command("pause");
    assert_eq!(paused["cast"]["is_paused"], true);
    assert!(
        receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| a == "Pause")
    );
    if reason == "cap" {
        thread::sleep(Duration::from_secs(119));
        assert!(
            !receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| a == "Stop")
        );
    }
    if !stalled {
        host.wait(|_| {
            receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| a == "Stop")
        });
        assert!((host.snapshot()["cast"]["position"].as_f64().unwrap() - 4.0).abs() < 0.5);
    }
    if reason == "no_confirmation" {
        assert!(began.elapsed() >= Duration::from_secs(4));
    }
    let resumed = Instant::now();
    host.command("play");
    let snap = host
        .wait(|s| s["cast"]["generation"].as_u64().unwrap() > first && s["cast"]["busy"] == false);
    assert_eq!(snap["cast"]["is_paused"], false);
    assert!((snap["cast"]["position"].as_f64().unwrap() - 4.0).abs() <= 2.0);
    if stalled {
        assert!(resumed.elapsed() >= Duration::from_secs(6));
    }
    let code = match reason {
        "cap" => "pause_limit",
        "frozen_position" => "no_progress",
        other => other,
    };
    let outputs = recent_outputs();
    assert!(
        outputs
            .iter()
            .any(|o| o["live_pause"]["fallback"] == code && o["live_pause"]["method"] == "rebuild"),
        "{outputs:?}"
    );
    if reason == "soap_701" {
        receiver.state.lock().unwrap().fault_on = None;
        host.command("pause");
        assert_eq!(
            receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .filter(|a| *a == "Pause")
                .count(),
            1
        );
    }
    let r = receiver.state.lock().unwrap();
    assert!(r.actions.iter().any(|a| a == "Stop"));
    assert!(r.actions.iter().any(|a| a == "SetAVTransportURI"));
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_cap() {
    fallback("cap");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; PLAYING with a stuck clock"]
fn rebuild_on_frozen_position() {
    fallback("frozen_position");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_no_confirmation() {
    fallback("no_confirmation");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_no_progress() {
    fallback("no_progress");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_reader_closed() {
    fallback("reader_closed");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_soap_701() {
    fallback("soap_701");
}
