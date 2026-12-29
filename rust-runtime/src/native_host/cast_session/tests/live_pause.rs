// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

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
    // A composited cast as well, if the receiver itself stands still.
    session.cast.pause_show(true);
    assert!(session.pacing_observation((7, 1), None).is_none());
    session.cast.pause_show(false);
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

/// The clocks of a stream: every PTS of the picture and every PCR, each with
/// its place in the stream.
fn timestamps(ts: &[u8], boundary: usize) -> [Vec<(usize, u64)>; 2] {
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
    [pts, pcr]
}

/// The receiver has read on far enough to compare both sides of `boundary`.
fn read_past(host: &Host, receiver: &Receiver, boundary: u64) {
    let boundary = boundary as usize;
    host.wait(|_| {
        let state = receiver.state.lock().unwrap();
        timestamps(state.captured_ts.as_ref().unwrap(), boundary)
            .iter()
            .all(|clock| clock.last().is_some_and(|(at, _)| *at >= boundary))
    });
}

// Compare the samples bracketing the actual HTTP pause boundary. Video
// reorder can make PTS go backwards briefly, but never by the hold duration.
pub(super) fn assert_contiguous(ts: &[u8], boundary: usize) {
    for samples in timestamps(ts, boundary) {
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
        read_past(&host, &receiver, bytes);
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
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; pure media during a slow state commit"]
fn a_live_song_does_not_wait_for_a_commit() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(180);
    let snapshot = host.wait(|s| s["current_item_started"] == true);
    assert_eq!(snapshot["media_output"]["pipeline_level"], "L1");
    assert_eq!(snapshot["media_output"]["delivery_mode"], "live");
    // A commit keeps the state locked until the disk has it.
    let commit = thread::spawn(|| {
        with_app(|_| {
            thread::sleep(Duration::from_secs(6));
            Ok(())
        })
        .unwrap()
    });
    // The lead is used up by now.
    thread::sleep(Duration::from_secs(4));
    let early = receiver.state.lock().unwrap().bytes;
    thread::sleep(Duration::from_secs(1));
    let late = receiver.state.lock().unwrap().bytes;
    assert!(late > early, "the stream stopped at {early} bytes");
    commit.join().unwrap();
    // And the settings arrive again afterwards.
    assert_eq!(host.command("pause")["cast"]["is_paused"], true);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; pure media during several slow state commits"]
fn a_busy_host_does_not_take_the_receiver_for_silent() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(180);
    host.wait(|s| s["current_item_started"] == true);
    show_state::commits_in_a_row(&receiver);
    let snapshot = host.snapshot();
    assert_eq!(snapshot["cast"]["phase"], "active", "{}", snapshot["cast"]);
    let state = receiver.state.lock().unwrap();
    assert!(!state.actions.iter().any(|a| a == "SetAVTransportURI"));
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
    let key = renderer_key(&receiver.renderer());
    assert_ne!(support(&key), crate::app_state::cast::LivePause::Rebuild);
    if reason == "soap_701" {
        host.command("pause");
        assert_eq!(actions(&receiver, "Pause"), 2);
        assert_eq!(support(&key), crate::app_state::cast::LivePause::Rebuild);
        host.command("play");
        receiver.state.lock().unwrap().fault_on = None;
        host.command("pause");
        assert_eq!(actions(&receiver, "Pause"), 2);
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

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_prepared_readd_resets_learning_only_after_success() {
    use crate::app_state::cast::LivePause;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let key = renderer_key(&receiver.renderer());
    set_rebuild(&key);
    let disconnect = || {
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["phase"] == "idle");
    };
    disconnect();
    host.connect(receiver.renderer());
    assert_eq!(support(&key), LivePause::Rebuild, "ordinary key reconnect");
    disconnect();
    host.post("/api/purek/prepare", json!({"url":receiver.qr()}))
        .unwrap();
    assert_eq!(
        support(&key),
        LivePause::Rebuild,
        "prepare is not admission"
    );
    host.post("/api/cast/connect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "active");
    assert_eq!(support(&key), LivePause::Unknown, "freshly added room");
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_remote_reader_loss_waits_for_play() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(11);
    let first = host.snapshot()["cast"]["generation"].clone();
    reliable_clock(&host, &receiver);
    receiver.state.lock().unwrap().state = "PAUSED_PLAYBACK";
    host.wait(|s| s["cast"]["is_paused"] == true);
    host.wait(|_| {
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["fallback"] == "reader_closed")
    });
    assert_eq!(actions(&receiver, "Stop"), 0);
    {
        let mut r = receiver.state.lock().unwrap();
        r.track_uri = r.uri.clone();
        r.state = "PLAYING";
    }
    next_generation(&host, &first);
}

fn actions(receiver: &Receiver, action: &str) -> usize {
    receiver
        .state
        .lock()
        .unwrap()
        .actions
        .iter()
        .filter(|a| *a == action)
        .count()
}

pub(super) fn support(key: &str) -> crate::app_state::cast::LivePause {
    with_app(|app| Ok(app.cast_preferences()?.devices.get(key).unwrap().live_pause)).unwrap()
}

fn set_rebuild(key: &str) {
    with_app(|app| {
        let mut device = app.cast_preferences()?.devices.get(key).unwrap().clone();
        device.live_pause = crate::app_state::cast::LivePause::Rebuild;
        app.cast_set_device(key, app.native_core_snapshot()?.revision, device)
    })
    .unwrap();
}

fn reliable_clock(host: &Host, receiver: &Receiver) {
    for p in [2, 4] {
        receiver.state.lock().unwrap().position = p;
        host.wait(|s| s["cast"]["position"] == p as f64);
    }
}

fn next_generation(host: &Host, first: &Value) {
    let next = host.wait(|s| s["cast"]["generation"] != *first && s["cast"]["busy"] == false);
    assert_eq!(next["cast"]["is_paused"], false);
    assert!((next["cast"]["position"].as_f64().unwrap() - 4.0).abs() <= 2.0);
}

fn deferred_pause(host: &Host, receiver: &Receiver, late: bool) -> Value {
    let first = host.snapshot()["cast"]["generation"].clone();
    set_rebuild(&renderer_key(&receiver.renderer()));
    reliable_clock(host, receiver);
    {
        let mut r = receiver.state.lock().unwrap();
        r.stop_reading_paused = true;
        r.state = "PAUSED_PLAYBACK";
        r.pause_hidden_until = late.then(|| Instant::now() + Duration::from_secs(6));
    }
    let paused = host.wait(|s| s["cast"]["is_paused"] == true);
    assert_eq!(actions(receiver, "Stop"), 0);
    assert_eq!(paused["cast"]["position"], 4.0);
    assert_eq!(paused["cast"]["generation"], first);
    first
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_deferred_terminal_without_resume_waits_for_host_play() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for (state, label, position) in [
        ("STOPPED", "stopped", 4),
        ("NO_MEDIA_PRESENT", "no_media", 0),
    ] {
        let (host, receiver) = setup(60);
        let first = deferred_pause(&host, &receiver, false);
        {
            let mut r = receiver.state.lock().unwrap();
            r.state = state;
            r.position = position;
        }
        host.wait(|s| s["cast"]["receiver_state"] == label || s["cast"]["generation"] != first);
        // A second terminal poll must not look like a resume either.
        let polls = actions(&receiver, "GetTransportInfo");
        let paused = host.wait(|s| {
            s["cast"]["generation"] != first || actions(&receiver, "GetTransportInfo") > polls
        });
        assert_eq!(paused["cast"]["generation"], first);
        assert_eq!(paused["cast"]["is_paused"], true);
        assert_eq!(paused["cast"]["position"], 4.0);
        for action in ["Stop", "SetAVTransportURI", "Play"] {
            assert_eq!(actions(&receiver, action), 0, "{action}");
        }
        host.command("play");
        next_generation(&host, &first);
    }
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_deferred_playing_then_immediate_eof_rebuilds_playing() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let first = deferred_pause(&host, &receiver, false);
    {
        let mut r = receiver.state.lock().unwrap();
        r.track_uri = r.uri.clone();
        r.eof_after_playing_poll = true;
        r.state = "PLAYING";
    }
    next_generation(&host, &first);
    assert!(!receiver.state.lock().unwrap().eof_after_playing_poll);
    assert_eq!(actions(&receiver, "Play"), 1);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_deferred_progress_before_terminal_clock_reset_rebuilds_playing() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let first = deferred_pause(&host, &receiver, false);
    {
        let mut r = receiver.state.lock().unwrap();
        r.state = "TRANSITIONING";
        r.position = 5;
    }
    host.wait(|s| s["cast"]["receiver_state"] == "transitioning");
    {
        let mut r = receiver.state.lock().unwrap();
        r.state = "STOPPED";
        r.position = 0;
    }
    next_generation(&host, &first);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_remote_fallback_defers_stop_and_rebuilds_on_receiver_play_or_eof() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for resume in ["PLAYING", "STOPPED"] {
        let (host, receiver) = setup(60);
        let first = deferred_pause(&host, &receiver, true);
        {
            let mut r = receiver.state.lock().unwrap();
            r.track_uri = r.uri.clone();
            r.state = resume;
            if resume == "STOPPED" {
                // A genuine resume can exhaust buffered media between polls.
                r.position = 5;
            }
        }
        next_generation(&host, &first);
    }
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_late_remote_pause_rejoins_without_a_jump() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let first = host.snapshot()["cast"]["generation"].clone();
    reliable_clock(&host, &receiver);
    let at = Instant::now();
    let boundary = {
        let mut r = receiver.state.lock().unwrap();
        r.stop_reading_paused = true;
        r.state = "PAUSED_PLAYBACK";
        r.pause_hidden_until = Some(at + Duration::from_secs(6));
        r.bytes
    };
    let paused = host.wait(|s| s["cast"]["is_paused"] == true);
    assert!(at.elapsed() >= Duration::from_secs(6));
    assert_eq!(paused["cast"]["position"], 4.0);
    receiver.state.lock().unwrap().state = "PLAYING";
    host.wait(|s| s["cast"]["is_paused"] == false);
    receiver.state.lock().unwrap().position = 6;
    host.wait(|_| {
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["resume_ms"].is_u64())
    });
    thread::sleep(Duration::from_millis(700));
    assert_eq!(host.snapshot()["cast"]["generation"], first);
    read_past(&host, &receiver, boundary);
    assert_contiguous(
        receiver.state.lock().unwrap().captured_ts.as_ref().unwrap(),
        boundary as usize,
    );
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_transient_timeout_breaks_the_rejection_streak() {
    use crate::app_state::cast::LivePause;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(90);
    let key = renderer_key(&receiver.renderer());
    for timeout in [false, true, false] {
        {
            let mut r = receiver.state.lock().unwrap();
            r.hang_on = timeout.then_some("Pause");
            r.fault_on = (!timeout).then_some("Pause");
        }
        host.command("pause");
        assert_eq!(support(&key), LivePause::Unknown);
        host.command("play");
    }
    receiver.state.lock().unwrap().fault_on = None;
    let first = host.snapshot()["cast"]["generation"].clone();
    host.command("pause");
    assert_eq!(actions(&receiver, "Pause"), 4);
    host.command("play");
    host.wait(|_| support(&key) == LivePause::InPlace);
    assert_eq!(host.snapshot()["cast"]["generation"], first);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_manual_delivery_and_readding_device_clear_learning() {
    use crate::app_state::cast::LivePause;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let key = renderer_key(&receiver.renderer());
    set_rebuild(&key);
    host.post("/api/cast/command",json!({"command":"cast.set_device_mode","device_key":key,"revision":host.snapshot()["revision"],"mode":"live"})).unwrap();
    assert_eq!(support(&key), LivePause::Unknown);
    set_rebuild(&key);
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["busy"] == false && s["cast"]["phase"] == "idle");
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    host.wait(|s| s["cast"]["phase"] == "active");
    assert_eq!(support(&key), LivePause::Unknown);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_second_remote_pause_or_stop_during_resume_is_not_a_timeout() {
    use crate::app_state::cast::LivePause;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for state in ["PAUSED_PLAYBACK", "STOPPED"] {
        let (host, receiver) = setup(60);
        let key = renderer_key(&receiver.renderer());
        reliable_clock(&host, &receiver);
        let first = host.snapshot()["cast"]["generation"].clone();
        host.command("pause");
        let before = actions(&receiver, "GetTransportInfo");
        host.command("play");
        host.wait(|_| actions(&receiver, "GetTransportInfo") >= before + 2);
        receiver.state.lock().unwrap().state = state;
        if state == "PAUSED_PLAYBACK" {
            host.wait(|s| s["cast"]["is_paused"] == true);
            thread::sleep(Duration::from_secs(6));
            assert_eq!(actions(&receiver, "Stop"), 0);
            assert_eq!(host.snapshot()["cast"]["generation"], first);
        } else {
            next_generation(&host, &first);
            assert!(
                recent_outputs()
                    .iter()
                    .any(|o| o["live_pause"]["fallback"] == "receiver_stopped")
            );
        }
        assert_eq!(support(&key), LivePause::Unknown);
    }
}

fn assert_no_start(receiver: &Receiver) {
    for action in ["Stop", "SetAVTransportURI", "Play"] {
        assert_eq!(actions(receiver, action), 0, "{action}");
    }
}

fn exit_while_paused(remote: bool, receiver_resume: bool) {
    use crate::app_state::cast::LivePause;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(90);
    let key = renderer_key(&receiver.renderer());
    reliable_clock(&host, &receiver);
    if remote {
        receiver.state.lock().unwrap().state = "PAUSED_PLAYBACK";
    } else {
        host.command("pause");
    }
    let paused = host.wait(|s| s["cast"]["is_paused"] == true);
    let first = &paused["cast"]["generation"];
    let point = &paused["cast"]["position"];
    if !remote {
        // Preserve the original regression: an exit after a long idle pause
        // must not count as a reader timeout and teach keepalive.
        thread::sleep(Duration::from_secs(9));
    }
    {
        let mut r = receiver.state.lock().unwrap();
        r.state = "STOPPED";
        r.position = 0;
        r.actions.clear();
    }
    host.wait(|_| {
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["fallback"] == "receiver_exit")
    });
    // More than the three terminal polls that used to trigger recovery.
    let polls = actions(&receiver, "GetTransportInfo");
    let held = host.wait(|s| {
        !s["cast"]["error_code"].is_null()
            || s["cast"]["generation"] != *first
            || actions(&receiver, "GetTransportInfo") >= polls + 5
    });
    let cast = &held["cast"];
    assert_eq!(cast["error_code"], Value::Null);
    assert_eq!(cast["auto_reconnect"], Value::Null);
    assert_eq!(cast["phase"], "active");
    assert_eq!(cast["is_paused"], true);
    assert_eq!(cast["position"], *point);
    assert_eq!(cast["generation"], *first);
    assert_eq!(support(&key), LivePause::Unknown);
    assert_no_start(&receiver);
    assert_eq!(actions(&receiver, "Pause"), 0);
    if receiver_resume {
        let mut r = receiver.state.lock().unwrap();
        r.track_uri = r.uri.clone();
        r.state = "PLAYING";
    } else {
        host.command("play");
    }
    next_generation(&host, first);
    assert_eq!(actions(&receiver, "Play"), 1);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_user_exit_while_paused_does_not_learn_keepalive() {
    exit_while_paused(false, false);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn exit_remote_pause_then_back_waits_for_host_play() {
    exit_while_paused(true, false);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn exit_remote_pause_then_matching_playing_restarts() {
    exit_while_paused(true, true);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn exit_deferred_playing_without_uri_requires_progress() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let first = deferred_pause(&host, &receiver, false);
    {
        let mut r = receiver.state.lock().unwrap();
        r.track_uri = None;
        r.state = "PLAYING";
    }
    let polls = actions(&receiver, "GetPositionInfo");
    let held = host.wait(|s| {
        s["cast"]["generation"] != first || actions(&receiver, "GetPositionInfo") >= polls + 3
    });
    assert_eq!(held["cast"]["generation"], first);
    assert_eq!(held["cast"]["is_paused"], true);
    assert_no_start(&receiver);
    receiver.state.lock().unwrap().position = 5;
    next_generation(&host, &first);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn exit_reconnect_playing_starts_without_host_command() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(90);
    reliable_clock(&host, &receiver);
    let first = host.snapshot()["cast"]["generation"].clone();
    receiver.state.lock().unwrap().offline = true;
    let lost = host.wait(|s| s["cast"]["phase"] == "recovering" && s["cast"]["connected"] == false);
    assert_eq!(lost["cast"]["error_code"], "cast_receiver_unreachable");
    {
        let mut r = receiver.state.lock().unwrap();
        r.actions.clear();
        r.offline = false;
    }
    let active = host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["cast"]["auto_reconnect"].is_null()
            && s["cast"]["busy"] == false
    });
    assert_ne!(active["cast"]["generation"], first);
    assert_eq!(active["cast"]["is_paused"], false);
    assert_eq!(actions(&receiver, "SetAVTransportURI"), 1);
    assert_eq!(actions(&receiver, "Play"), 1);
    assert_eq!(actions(&receiver, "Pause"), 0);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn exit_reconnect_paused_waits_for_play_and_keeps_seek() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(90);
    reliable_clock(&host, &receiver);
    let paused = host.command("pause");
    let point = &paused["cast"]["position"];
    let first = &paused["cast"]["generation"];
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let at = Instant::now();
    receiver.state.lock().unwrap().offline = true;
    let lost = host.wait(|s| s["cast"]["phase"] == "recovering" && s["cast"]["connected"] == false);
    assert_eq!(lost["cast"]["error_code"], "cast_receiver_unreachable");
    let elapsed = at.elapsed().as_millis() as u64;
    let report = trace.report();
    let pause = &report.diagnostics()["cast"]["recent_outputs"][0]["live_pause"];
    assert_eq!(pause["method"], "in_place");
    assert!(pause["fallback"].is_null());
    assert!(
        elapsed >= 6000 && pause["duration_ms"].as_u64().unwrap().abs_diff(elapsed) < 1500,
        "{pause} elapsed={elapsed}"
    );
    {
        let mut r = receiver.state.lock().unwrap();
        r.actions.clear();
        r.offline = false;
    }
    let active =
        host.wait(|s| s["cast"]["phase"] == "active" && s["cast"]["auto_reconnect"].is_null());
    assert_eq!(active["cast"]["is_paused"], true);
    assert_eq!(active["cast"]["position"], *point);
    assert_eq!(active["cast"]["error_code"], Value::Null);
    assert_no_start(&receiver);
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute", "target_seconds":8,
        "playback_generation":active["playback_generation"]}),
    )
    .unwrap();
    let sought = host.wait(|s| s["cast"]["busy"] == false);
    assert_eq!(sought["cast"]["position"], 8.0);
    assert_eq!(sought["cast"]["is_paused"], true);
    assert_no_start(&receiver);
    assert_eq!(actions(&receiver, "Seek"), 0);
    let playing = host.command("play");
    assert_ne!(playing["cast"]["generation"], *first);
    assert_eq!(playing["cast"]["is_paused"], false);
    assert!((playing["cast"]["position"].as_f64().unwrap() - 8.0).abs() <= 2.0);
    assert_eq!(actions(&receiver, "Play"), 1);
    assert_eq!(actions(&receiver, "Pause"), 0);
}

#[test]
#[ignore = "real live pause receiver and HTTP"]
fn review_blocked_reader_survives_twenty_seconds_with_host_paused() {
    use crate::dlna::cast_http::diagnostic_fixture;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(60);
    let first = host.snapshot()["cast"]["generation"].clone();
    let uri = {
        let mut r = receiver.state.lock().unwrap();
        r.stop_reading_paused = true;
        url::Url::parse(r.uri.as_ref().unwrap()).unwrap()
    };
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    socket
        .connect(&uri.socket_addrs(|| None).unwrap()[0].into())
        .unwrap();
    let mut slow: TcpStream = socket.into();
    diagnostic_fixture::slow_peer(slow.local_addr().unwrap());
    write!(
        slow,
        "GET {} HTTP/1.1\r\nHost: fixture\r\n\r\n",
        &uri[url::Position::BeforePath..]
    )
    .unwrap();
    host.wait(|_| diagnostic_fixture::pending().is_some_and(|p| p > 250));
    host.command("pause");
    thread::sleep(Duration::from_millis(300));
    let bytes = receiver.state.lock().unwrap().bytes;
    thread::sleep(Duration::from_secs(20));
    assert!(diagnostic_fixture::pending().is_some_and(|p| p > 15000));
    assert_eq!(receiver.state.lock().unwrap().bytes, bytes);
    host.command("play");
    slow.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    let mut drained = vec![0u8; 24 * 1024];
    slow.read_exact(&mut drained).unwrap();
    drop(slow);
    host.wait(|_| {
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["resume_ms"].is_u64())
    });
    thread::sleep(Duration::from_millis(700));
    assert_eq!(host.snapshot()["cast"]["generation"], first);
    read_past(&host, &receiver, bytes);
    assert_contiguous(
        receiver.state.lock().unwrap().captured_ts.as_ref().unwrap(),
        bytes as usize,
    );
}
