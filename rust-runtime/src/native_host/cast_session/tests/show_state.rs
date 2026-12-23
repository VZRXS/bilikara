//! A composited cast while the Host's own state changes around it: another
//! audio track, another song, a slow disk and the output switch.
use super::endpoint::{count, start_l2};
use super::*;

/// `start_l2` begins at 12 seconds; more than that is on the receiver.
fn position(snapshot: &Value) -> f64 {
    snapshot["cast"]["position"].as_f64().unwrap()
}
fn segments_finished(host: &Host) -> u64 {
    let report = api::dispatch(
        &host.context,
        &host.identity,
        true,
        &Method::GET,
        "/api/cast/report",
        "",
        json!({}),
    )
    .unwrap();
    let timing = &report["diagnostics"]["cast"]["output"]["composite_timing"];
    timing["segments_finished"].as_u64().unwrap()
}

#[test]
#[ignore = "real composited cast with two audio tracks"]
fn l2_new_track_continues_the_song() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_initial_storage(30, None, true);
    let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
    for item in snapshot.current_item.iter().chain(&snapshot.playlist) {
        let video = item.video_media_url.strip_prefix("/media/").unwrap();
        let track = host.context.cache_root.join(video);
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src/native_host/cast_session/fixtures/audio-30s.m4a"),
            track.with_file_name("alternate.m4a"),
        )
        .unwrap();
    }
    let (receiver, uri) = start_l2(&host, false, false);
    let before = host.wait(|s| position(s) > 12.5);
    let item = &before["current_item"];
    host.post(
        "/api/player/audio-variant",
        json!({"item_id":item["id"],"expected_item_incarnation_id":item["item_incarnation_id"],"variant_id":"alternate"}),
    )
    .unwrap();
    // Longer than the lead and the receiver's buffer: a restarted song would
    // be on the receiver by now.
    thread::sleep(Duration::from_secs(5));
    let after = host.snapshot();
    assert_eq!(
        after["current_item"]["selected_audio_variant_id"],
        "alternate"
    );
    assert_ne!(after["playback_generation"], before["playback_generation"]);
    assert!(
        position(&after) > position(&before) + 3.0,
        "{}",
        after["cast"]
    );
    assert_eq!(segments_finished(&host), 0, "the song was not cut");
    // The end of the song is still its own: the queue moves on, once.
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","playback_generation":after["playback_generation"],"target_seconds":28}),
    )
    .unwrap();
    let next = host.wait(|s| s["current_item"]["id"] != item["id"]);
    assert_eq!(next["current_item"]["id"], "song-two");
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0);
    assert_eq!(receiver.state.lock().unwrap().uri.as_deref(), Some(&*uri));
}

#[test]
#[ignore = "real composited cast left between two songs"]
fn l2_new_song_has_no_position_before_it_is_shown() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    let (_receiver, _) = start_l2(&host, false, false);
    host.wait(|s| position(s) > 12.5);
    host.command("next");
    let promoted = host.wait(|s| s["current_item"]["id"] == "song-two");
    assert_eq!(position(&promoted), 0.0);
    // One regular observation later the receiver still shows song-one.
    thread::sleep(Duration::from_millis(700));
    assert_eq!(position(&host.snapshot()), 0.0);
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    let local = host.wait(|s| s["cast"]["owns_playback"] == false);
    let resume = &local["cast"]["resume"];
    assert_eq!(resume["item_id"], "song-two");
    assert_eq!(
        resume["position"], 0.0,
        "local playback starts the new song"
    );
}

#[test]
#[ignore = "real composited cast during a slow state commit"]
fn l2_stream_does_not_wait_for_a_commit() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    let (receiver, _) = start_l2(&host, false, false);
    // Recording the start is a commit of the show itself.
    host.wait(|s| s["current_item_started"] == true);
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
}

#[test]
#[ignore = "real composited cast with the output switched off and on"]
fn l2_output_on_accepts_controls_again() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    let (_receiver, _) = start_l2(&host, false, false);
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    host.wait(|s| s["cast"]["owns_playback"] == false && s["cast"]["busy"] == false);
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    host.wait(|s| s["media_output"]["pipeline_level"] == "L2" && s["cast"]["busy"] == false);
    assert_eq!(host.command("pause")["cast"]["is_paused"], true);
}
