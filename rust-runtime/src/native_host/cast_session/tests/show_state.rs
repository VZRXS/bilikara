// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A composited cast while the Host's own state changes around it: another
//! audio track, another song, a slow disk and the output switch.
use super::endpoint::{count, start_l2, start_show};
use super::show_link::{Busy, eventually, readers, threads};
use super::*;
use crate::native_host_storage::slow_disk::SlowDisk;

/// `start_l2` begins at 12 seconds; more than that is on the receiver.
pub(super) fn position(snapshot: &Value) -> f64 {
    snapshot["cast"]["position"].as_f64().unwrap()
}
fn segments_finished(host: &Host) -> u64 {
    timing(host)["segments_finished"].as_u64().unwrap()
}
pub(super) fn seek(host: &Host, target: f64) {
    let generation = host.snapshot()["playback_generation"].clone();
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","playback_generation":generation,"target_seconds":target}),
    )
    .unwrap();
}

/// The test companion encodes H.264 without a loss, as a system's encoder
/// would without the switch: songs then pass between composed pictures.
pub(super) struct SystemEncoder(crate::experimental_libav::LibavMetadataProbe);
impl SystemEncoder {
    pub(super) fn new() -> Self {
        let system = Self(media::probe().unwrap());
        system.accept(15);
        system
    }
    fn accept(&self, encoders: u32) {
        type Set = unsafe extern "C" fn(u32);
        // SAFETY: only the same-build test companion exports it.
        unsafe {
            let set: Set = std::mem::transmute(self.0.test_symbol(c"bm_test_l2_v1"));
            set(encoders);
        }
    }
}
impl Drop for SystemEncoder {
    fn drop(&mut self) {
        self.accept(0);
    }
}
fn ffmpeg() -> std::process::Command {
    let program = std::env::var_os("BILIKARA_TEST_FIXTURE_FFMPEG");
    let mut command = std::process::Command::new(program.unwrap_or_else(|| "ffmpeg".into()));
    command.args(["-v", "error", "-y"]);
    command
}
/// Songs of the screens' own size: parts of them can be composed.
pub(super) fn use_songs_that_fit(host: &Host) {
    host.use_long_media();
    let made = host.context.directory.join("fitting.mp4");
    let status = ffmpeg()
        .args(["-f", "lavfi", "-i", "color=c=black:s=320x180:r=30:d=30"])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-bf", "2"])
        .args(["-g", "60", "-keyint_min", "60", "-sc_threshold", "0"])
        .args(["-pix_fmt", "yuv420p"])
        .arg(&made)
        .status()
        .expect("a fixture FFmpeg");
    assert!(status.success());
    let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
    for item in snapshot.current_item.iter().chain(&snapshot.playlist) {
        let video = item.video_media_url.strip_prefix("/media/").unwrap();
        std::fs::copy(&made, host.context.cache_root.join(video)).unwrap();
    }
}
/// The mean brightness of every picture in `ts`.
fn brightness(host: &Host, ts: &[u8]) -> Vec<u8> {
    let path = host.context.directory.join("captured.ts");
    std::fs::write(&path, ts).unwrap();
    let decoded = ffmpeg()
        .arg("-i")
        .arg(&path)
        .args(["-map", "0:v:0", "-vsync", "passthrough"])
        .args(["-vf", "scale=1:1:flags=area", "-pix_fmt", "gray"])
        .args(["-f", "rawvideo", "-"])
        .output()
        .expect("a fixture FFmpeg");
    let error = String::from_utf8_lossy(&decoded.stderr);
    assert!(!decoded.stdout.is_empty(), "{error}");
    decoded.stdout
}

pub(super) struct SmallShow;
impl SmallShow {
    pub(super) fn new() -> Self {
        show::SMALL_SHOW.store(true, Ordering::Release);
        Self
    }
}
impl Drop for SmallShow {
    fn drop(&mut self) {
        show::SMALL_SHOW.store(false, Ordering::Release);
    }
}
fn timing(host: &Host) -> Value {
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
    report["diagnostics"]["cast"]["output"]["composite_timing"].clone()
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
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0);
    assert_eq!(receiver.state.lock().unwrap().uri.as_deref(), Some(&*uri));
    // The end of the song is still its own: the queue moves on, once.
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","playback_generation":after["playback_generation"],"target_seconds":28}),
    )
    .unwrap();
    let next = host.wait(|s| s["current_item"]["id"] != item["id"]);
    assert_eq!(next["current_item"]["id"], "song-two");
    assert_eq!(count(&receiver, "SetAVTransportURI"), 1, "for the seek");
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

/// Commits that follow each other on a slow disk. Together they keep the state
/// locked for longer than a receiver may stay silent, and each of them longer
/// than a question to it may take: one is on its way whenever they begin.
pub(super) fn commits_in_a_row(receiver: &Receiver) {
    receiver.state.lock().unwrap().response_delay = Duration::from_millis(600);
    thread::sleep(Duration::from_secs(1));
    let commits = thread::spawn(|| {
        for _ in 0..3 {
            with_app(|_| {
                thread::sleep(Duration::from_secs(6));
                Ok(())
            })
            .unwrap();
            thread::sleep(Duration::from_millis(300));
        }
    });
    commits.join().unwrap();
    // The monitor has looked again by now.
    thread::sleep(Duration::from_secs(3));
}

#[test]
#[ignore = "real composited cast during several slow state commits"]
fn l2_a_busy_host_does_not_take_the_receiver_for_silent() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(60);
    let (receiver, uri) = start_l2(&host, false, false);
    host.wait(|s| s["current_item_started"] == true);
    commits_in_a_row(&receiver);
    let snapshot = host.snapshot();
    assert_eq!(snapshot["cast"]["phase"], "active", "{}", snapshot["cast"]);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0);
    assert_eq!(receiver.state.lock().unwrap().uri.as_deref(), Some(&*uri));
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

#[test]
#[ignore = "real composited cast on a slow disk"]
fn l2_a_slow_disk_does_not_use_up_the_lead() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // Only the disk is slow here, not the machine.
    let _small = SmallShow::new();
    let host = Host::with_storage(30, false);
    let (receiver, uri) = start_l2(&host, false, false);
    host.post("/api/player/advance-delay", json!({"delay_seconds":1}))
        .unwrap();
    // Every save needs several of these, so one takes most of the lead or
    // more. The manual endurance run goes up to 1600.
    let slow = SlowDisk::between(300, 700);
    for percent in [90, 80] {
        host.post("/api/player/volume", json!({"volume_percent":percent}))
            .unwrap();
    }
    let enough = |segments: u64| {
        eventually("one more observation", || {
            let timing = timing(&host);
            timing["segments_finished"].as_u64() >= Some(segments) && timing["min_lead_ms"].is_i64()
        });
        let timing = timing(&host);
        let least = timing["min_lead_ms"].as_i64().unwrap();
        assert!(least > 0, "{timing}");
    };
    // The song ends by itself, in one stream with the next one.
    host.wait(|s| s["current_item"]["id"] == "song-two");
    host.wait(|s| s["current_item_started"] == true);
    enough(2);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0);
    assert_eq!(receiver.state.lock().unwrap().uri.as_deref(), Some(&*uri));
    // That one is skipped, under a new address.
    host.command("next");
    host.wait(|s| s["current_item"]["id"] == "song-three" && s["current_item_started"] == true);
    drop(slow);
    enough(1);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 1);
}

#[test]
#[ignore = "real composited cast ended while the state is busy"]
fn l2_a_busy_state_cannot_keep_a_show_sending() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for (name, end) in [
        (
            "cancelled",
            (|app| app.native().cast.cancel.cancel()) as fn(&mut crate::app_state::AppState),
        ),
        ("output off", |app| app.native().cast.output_enabled = false),
        ("held", |app| app.native().cast.begin_hold(true)),
    ] {
        let host = Host::with_duration(30);
        let (receiver, _) = start_l2(&host, false, false);
        let bytes = || receiver.state.lock().unwrap().bytes;
        host.wait(|s| s["current_item_started"] == true);
        let busy = Busy::after(end);
        thread::sleep(Duration::from_millis(700));
        let sent = bytes();
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(bytes(), sent, "{name}: the show went on");
        busy.end();
        if name == "held" {
            continue;
        }
        eventually(name, || threads() == 0 && readers() == 0);
        assert_eq!(host.snapshot()["current_item"]["id"], "song-one", "{name}");
    }
}

#[test]
#[ignore = "real composited cast of a song with an unsupported codec"]
fn l2_names_an_unsupported_codec_as_pure_media_does() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let hevc = |host: &Host, id: &str| {
        let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
        let item = snapshot
            .current_item
            .iter()
            .chain(&snapshot.playlist)
            .find(|item| item.id == id)
            .unwrap();
        let video = item.video_media_url.strip_prefix("/media/").unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown/video-hevc.mp4"),
            host.context.cache_root.join(video),
        )
        .unwrap();
    };
    let pure = {
        let host = Host::with_duration(30);
        host.use_long_media();
        hevc(&host, "song-one");
        let receiver = Receiver::new();
        host.ask_to_connect(receiver.renderer());
        let refused = host
            .wait(|s| s["cast"]["error_code"].is_string() && s["cast"]["output_enabled"] == false);
        // Only this song cannot be cast. The connection stays for the next one.
        assert_eq!(refused["cast"]["connected"], true);
        assert_eq!(refused["media_output"]["target"], "local");
        assert_eq!(
            refused["media_output"]["last_error"],
            refused["cast"]["error_code"]
        );
        host.post(
            "/api/player/next",
            json!({"playback_generation":refused["playback_generation"]}),
        )
        .unwrap();
        host.wait(|s| s["current_item"]["id"] == "song-two");
        host.post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
        host.wait(|s| s["media_output"]["status"] == "streaming");
        refused["cast"]["error_code"].clone()
    };
    assert_eq!(pure, "cast_media_unsupported_codec");
    let host = Host::with_duration(30);
    let (_receiver, _) = start_l2(&host, false, false);
    hevc(&host, "song-two");
    host.command("next");
    let refused = host.wait(|s| s["cast"]["error_code"].is_string());
    assert_eq!(refused["cast"]["error_code"], pure);
    assert_eq!(refused["media_output"]["last_error"], pure);
    // The connection goes on with the next song, and so does its state.
    host.wait(|s| s["current_item"]["id"] == "song-three" && s["current_item_started"] == true);
    host.wait(|s| s["cast"]["error_code"].is_null());
}

/// Nobody draws the up-next screen's exit over a song that goes out in its own
/// pictures. It used to stay until something was composed again, and stood
/// there over the first pictures of a seek or a pause.
#[test]
#[ignore = "requires the same-build cast companion and fixture FFmpeg"]
fn l2_an_up_next_screen_ends_with_the_song_that_passes() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _small = SmallShow::new();
    let _encoder = SystemEncoder::new();
    for first in ["seek", "pause"] {
        let host = Host::with_duration(30);
        use_songs_that_fit(&host);
        let (receiver, _) = start_show(&host, "transitions", false, false);
        host.post("/api/player/advance-delay", json!({"delay_seconds":1}))
            .unwrap();
        receiver.state.lock().unwrap().captured_ts = Some(Vec::new());
        // A receiver that takes part has a new stream after the seek.
        with_app(|app| {
            app.native().cast.one_address = true;
            Ok(())
        })
        .unwrap();
        receiver.state.lock().unwrap().fault_on = Some("Pause");
        seek(&host, 28.0);
        host.wait(|s| s["current_item"]["id"] == "song-two" && position(s) > 0.5);
        let facts = || {
            let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
            let output = trace.report().diagnostics()["cast"]["output"].clone();
            output["composite_pipeline"].clone()
        };
        let before = facts();
        assert!(before["passed_segments"].as_u64() >= Some(2), "{before}");
        assert!(before["newest_decoded_us"].is_null(), "{before}");
        match first {
            // Composed up to the next key picture.
            "seek" => seek(&host, 6.6),
            _ => drop(host.command("pause")),
        }
        // Longer than the lead: its first pictures have arrived.
        thread::sleep(Duration::from_millis(3500));
        let after = facts();
        assert!(after["newest_decoded_us"].is_i64(), "composed: {after}");
        let ts = receiver.state.lock().unwrap().captured_ts.clone().unwrap();
        let bright: Vec<_> = brightness(&host, &ts)
            .iter()
            .map(|level| *level > 100)
            .collect();
        let runs = bright.chunk_by(|a, b| a == b).filter(|run| run[0]).count();
        assert_eq!(runs, 1, "{first}: the screen before the song and no other");
    }
}
