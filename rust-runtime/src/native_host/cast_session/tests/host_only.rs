// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Local videos on a receiver, and those that only the Host can play.
use super::endpoint::{count, start_l2, start_show};
use super::show_state::{SmallShow, SystemEncoder, seek};
use super::tail_start::Song;
use super::*;
use crate::cache_runtime::local::fixture::finished;
use crate::native_host::local_video::input::Revision;
use bilikara_rust::local_video::CastBlockReason;

const BLOCK: Option<CastBlockReason> = Some(CastBlockReason::VideoCodec);

fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// A phone in the background prepares the next song while its receiver is only
/// away for a moment, and not while it waits for a network.
#[test]
fn the_next_song_is_prepared_until_the_cast_waits_or_ends() {
    let _serial = serial();
    let host = Host::new();
    host.context.test_android_network(true);
    let needed = || with_app(|app| Ok(app.native().cast.needs_next_song())).unwrap();
    assert!(!needed());
    let operation = cast_for_recovery(&host);
    assert!(needed());
    for _ in 0..RECONNECT_BACKOFF.len() {
        worker::restore(operation, Some("cast_receiver_unreachable".into()));
        assert!(needed());
        assert_eq!(worker_takes_request(true).0, operation);
    }
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");
    assert!(!needed());
    // A try during that wait changes nothing, and neither does its failure.
    with_app(|app| {
        app.native().cast.phase = Phase::Recovering;
        Ok(())
    })
    .unwrap();
    assert!(!needed());
    host.post("/api/cast/disconnect", json!({})).unwrap();
    let operation = worker_takes_request(true).0;
    worker::restore(operation, None);
    assert!(!needed());
}

/// Makes a cached song a finished local one, named like the files of a split.
/// Without `known` its group has no record any more.
pub(super) fn localize(
    host: &Host,
    id: &str,
    pages: &[u32],
    block: Option<CastBlockReason>,
    known: bool,
) {
    let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
    let item = (snapshot.current_item.iter())
        .chain(&snapshot.playlist)
        .find(|item| item.id == id)
        .unwrap();
    let folder = (host.context.cache_root).join(&item.artifact_relative_directory);
    let video = folder.join("video-p1.mp4");
    if !video.exists() {
        std::fs::copy(folder.join("video.mp4"), &video).unwrap();
    }
    for page in pages {
        let track = folder.join(format!("audio-p{page}.m4a"));
        if !track.exists() {
            std::fs::copy(folder.join("audio.m4a"), track).unwrap();
        }
    }
    let file = std::fs::File::open(&video).unwrap();
    let group = known.then(|| finished(pages, block, Revision::of(&file)));
    with_app(|app| {
        app.make_test_song_local(id, pages, group);
        Ok(())
    })
    .unwrap();
}

/// The Host has the song, the receiver nothing, and the connection is kept.
fn aside(snapshot: &Value, id: &str) -> bool {
    snapshot["current_item"]["id"] == id
        && snapshot["cast"]["phase"] == "active"
        && snapshot["cast"]["busy"] == false
        && snapshot["cast"]["error_code"] == "cast_local_only"
        && snapshot["cast"]["owns_playback"] == false
}
fn stands_aside(snapshot: &Value) {
    let (cast, output) = (&snapshot["cast"], &snapshot["media_output"]);
    assert_eq!(cast["connected"], true);
    assert_eq!(cast["output_enabled"], false);
    assert_eq!(output["target"], "local");
    assert_eq!(output["requested_target"], "cast");
    assert_eq!(output["last_error"], "cast_local_only");
    assert!(cast["auto_reconnect"].is_null());
}
fn played_by_the_host(host: &Host) {
    round1::start_local_playback(host);
}
pub(super) fn next(host: &Host) {
    let generation = host.snapshot()["playback_generation"].clone();
    host.post(
        "/api/player/next",
        json!({"playback_generation":generation}),
    )
    .unwrap();
}
fn output(host: &Host, enabled: bool) {
    host.post("/api/cast/output", json!({"enabled":enabled}))
        .unwrap();
}

fn stands_aside_for_one_song(mode: &str, l1: bool, known: bool) {
    let song = Song::of(mode, l1, None, |host| {
        localize(
            host,
            "song-two",
            &[1],
            known.then_some(BLOCK).flatten(),
            known,
        )
    });
    // The song before it plays to its end.
    if mode == "live" {
        song.tv(|tv| tv.duration = 0);
    }
    song.play_until(2.0);
    let starts = song.starts();
    let ended = Instant::now();
    let snapshot = song.until(12.0, |s| {
        if s["current_item"]["id"] == "song-one" {
            assert_eq!(s["cast"]["owns_playback"], true);
        }
        aside(s, "song-two")
    });
    eprintln!(
        "{mode} l1={l1} aside after {:.1}s",
        ended.elapsed().as_secs_f64()
    );
    stands_aside(&snapshot);
    song.once("song-one");
    assert_eq!(snapshot["cast"]["resume"]["position"], 0.0);
    assert_eq!(snapshot["cast"]["resume"]["is_paused"], false);
    played_by_the_host(&song.host);
    // It stays with the Host and is not skipped.
    let from = Instant::now();
    while from.elapsed() < Duration::from_secs(3) {
        assert!(aside(&song.host.snapshot(), "song-two"));
        assert_eq!(song.starts(), starts);
        assert_ne!(song.tv(|tv| tv.state), "PLAYING");
        thread::sleep(Duration::from_millis(50));
    }
    // The receiver goes on by itself with the song after it.
    next(&song.host);
    let after = song.sings("song-three");
    assert_eq!(song.starts(), starts + 1);
    assert_eq!(after["cast"]["output_enabled"], true);
    assert!(after["cast"]["error_code"].is_null());
    assert!(after["cast"]["position"].as_f64().unwrap() < 5.0);
    song.once("song-two");
}
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_file_cast_stands_aside_for_a_song_only_the_host_plays() {
    let _serial = serial();
    stands_aside_for_one_song("file", false, true);
    stands_aside_for_one_song("file", true, true);
    // Without its record nobody knows that a receiver can play it.
    stands_aside_for_one_song("file", false, false);
}
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_live_cast_stands_aside_for_a_song_only_the_host_plays() {
    let _serial = serial();
    stands_aside_for_one_song("live", false, true);
    stands_aside_for_one_song("live", true, true);
}

/// Connected during such a song, the receiver hears nothing before the next.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real first connection"]
fn a_receiver_connected_during_a_song_only_the_host_plays_waits() {
    let _serial = serial();
    let _small = SmallShow::new();
    for picture in ["file", "live", "composited"] {
        let host = Host::with_duration(30);
        host.use_long_media();
        localize(&host, "song-one", &[1], BLOCK, true);
        let receiver = Receiver::new();
        receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(90));
        let renderer = receiver.renderer();
        let key = renderer_key(&renderer);
        with_app(|app| {
            app.native().cast.renderers = vec![renderer.clone()];
            Ok(())
        })
        .unwrap();
        let body = if picture == "composited" {
            json!({"command":"cast.set_device_picture","picture":picture})
        } else {
            json!({"command":"cast.set_device_mode","mode":picture})
        };
        let mut body = body;
        body["device_key"] = json!(key);
        body["revision"] = host.snapshot()["revision"].clone();
        host.post("/api/cast/command", body).unwrap();
        host.ask_to_connect(renderer);
        let snapshot = host.wait(|s| aside(s, "song-one"));
        stands_aside(&snapshot);
        for action in ["SetAVTransportURI", "Play", "Seek"] {
            assert_eq!(count(&receiver, action), 0, "{picture} {action}");
        }
        next(&host);
        host.wait(|s| {
            s["current_item"]["id"] == "song-two"
                && s["cast"]["owns_playback"] == true
                && s["cast"]["busy"] == false
                && s["cast"]["receiver_state"] == "playing"
                && receiver.state.lock().unwrap().bytes > 0
        });
        assert_eq!(count(&receiver, "SetAVTransportURI"), 1, "{picture}");
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real song change by hand"]
fn a_song_only_the_host_plays_chosen_by_hand_silences_the_receiver() {
    let _serial = serial();
    for mode in ["file", "live"] {
        let song = Song::of(mode, false, None, |host| {
            localize(host, "song-two", &[1], BLOCK, true)
        });
        let stops = song.tv(|tv| tv.media.as_ref().unwrap().stops.len());
        next(&song.host);
        song.until(6.0, |s| aside(s, "song-two"));
        song.until(2.0, |_| song.tv(|tv| tv.state == "STOPPED"));
        assert!(song.tv(|tv| tv.media.as_ref().unwrap().stops.len()) > stops);
        played_by_the_host(&song.host);
        // Switched off by hand, it stays off for the songs after it.
        let starts = song.starts();
        output(&song.host, false);
        let off = song.host.snapshot();
        assert_eq!(off["media_output"]["requested_target"], "local");
        assert!(off["cast"]["error_code"].is_null());
        assert_eq!(off["cast"]["connected"], true);
        next(&song.host);
        song.until(4.0, |s| s["current_item"]["id"] == "song-three");
        thread::sleep(Duration::from_secs(2));
        assert_eq!(song.host.snapshot()["cast"]["output_enabled"], false);
        assert_eq!(song.starts(), starts);
        output(&song.host, true);
        song.sings("song-three");
        song.once("song-two");
    }
}

/// Pressed on again during the song, the output says the same once more and
/// still goes on with the next one.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real output switch"]
fn the_output_pressed_on_for_such_a_song_stands_aside_again() {
    let _serial = serial();
    let song = Song::of("file", false, None, |host| {
        localize(host, "song-two", &[1], BLOCK, true)
    });
    next(&song.host);
    song.until(6.0, |s| aside(s, "song-two"));
    let starts = song.starts();
    output(&song.host, false);
    output(&song.host, true);
    song.until(6.0, |s| {
        aside(s, "song-two") && s["media_output"]["requested_target"] == "cast"
    });
    assert_eq!(song.starts(), starts);
    next(&song.host);
    song.sings("song-three");
}

/// The queue is empty after it. The output waits as after any last song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real empty queue"]
fn a_queue_that_ends_with_such_a_song_keeps_the_output() {
    let _serial = serial();
    let song = Song::of("file", false, None, |host| {
        localize(host, "song-three", &[1], BLOCK, true)
    });
    next(&song.host);
    song.sings("song-two");
    next(&song.host);
    song.until(6.0, |s| aside(s, "song-three"));
    next(&song.host);
    song.until(6.0, |s| {
        s["current_item"].is_null() && s["cast"]["output_enabled"] == true
    });
    assert_eq!(song.host.snapshot()["cast"]["connected"], true);
    song.host.song("song-four", 30);
    song.host.use_long_media();
    song.sings("song-four");
}

/// The receiver sees the end of the song before it, then nothing.
#[test]
#[ignore = "real composited cast; song ends in real time"]
fn l2_stands_aside_for_a_song_only_the_host_plays() {
    let _serial = serial();
    let _small = SmallShow::new();
    for by_hand in [false, true] {
        let host = Host::with_duration(30);
        host.use_long_media();
        localize(&host, "song-two", &[1], BLOCK, true);
        let (receiver, _) = start_l2(&host, false, false);
        let mut playing = Instant::now();
        if by_hand {
            host.command("next");
        } else {
            seek(&host, 24.0);
            host.wait(|s| {
                count(&receiver, "SetAVTransportURI") == 1
                    && s["cast"]["receiver_state"] == "playing"
                    && s["cast"]["busy"] == false
            });
            playing = Instant::now();
        }
        let stops = count(&receiver, "Stop");
        let snapshot = host.wait(|s| aside(s, "song-two"));
        let waited = playing.elapsed().as_secs_f64();
        eprintln!("l2 by_hand={by_hand} aside after {waited:.1}s");
        stands_aside(&snapshot);
        assert_eq!(snapshot["cast"]["resume"]["position"], 0.0);
        assert!(count(&receiver, "Stop") > stops);
        if by_hand {
            assert!(waited < 6.0, "{waited}");
        } else {
            // The song's last six seconds were on the screen.
            assert!((5.0..16.0).contains(&waited), "{waited}");
        }
        let played = snapshot["session_played"].as_array().unwrap();
        assert_eq!(
            played.iter().filter(|p| p["item_id"] == "song-one").count(),
            1
        );
        played_by_the_host(&host);
        let sets = count(&receiver, "SetAVTransportURI");
        thread::sleep(Duration::from_secs(3));
        assert!(aside(&host.snapshot(), "song-two"));
        assert_eq!(count(&receiver, "SetAVTransportURI"), sets);
        next(&host);
        host.wait(|s| {
            s["current_item"]["id"] == "song-three"
                && s["media_output"]["pipeline_level"] == "L2"
                && s["cast"]["receiver_state"] == "playing"
                && s["cast"]["busy"] == false
        });
        assert_eq!(count(&receiver, "SetAVTransportURI"), sets + 1);
    }
}

/// The pause belonged to the song before.
#[test]
#[ignore = "real composited cast that a paused receiver leaves"]
fn l2_a_song_chosen_out_of_a_pause_is_sung_by_the_host_at_once() {
    let _serial = serial();
    let _small = SmallShow::new();
    for (way, settles) in [
        ("next", false),
        ("next", true),
        ("play-now", true),
        ("remove", false),
    ] {
        let host = Host::with_duration(30);
        host.use_long_media();
        localize(&host, "song-two", &[1], BLOCK, true);
        let (_receiver, _) = start_l2(&host, false, false);
        seek(&host, 9.0);
        host.wait(|s| {
            // Before or after the receiver plays from the new place.
            s["cast"]["busy"] == false
                && s["cast"]["position"].as_f64() > Some(if settles { 9.5 } else { 8.0 })
        });
        assert_eq!(host.command("pause")["cast"]["is_paused"], true);
        match way {
            "next" => drop(host.command("next")),
            "play-now" => drop(
                host.post("/api/playlist/play-now", json!({"item_id":"song-two"}))
                    .unwrap(),
            ),
            _ => drop(
                host.post("/api/playlist/remove", json!({"item_id":"song-one"}))
                    .unwrap(),
            ),
        }
        let snapshot = host.wait(|s| aside(s, "song-two"));
        stands_aside(&snapshot);
        let resume = &snapshot["cast"]["resume"];
        assert_eq!(resume["position"], 0.0, "{way} {settles}");
        assert_eq!(resume["is_paused"], false, "{way} {settles}");
    }
}

/// Local songs follow each other in the one stream like any others.
#[test]
#[ignore = "real composited cast of local songs"]
fn l2_local_songs_share_one_stream_with_the_others() {
    let _serial = serial();
    let _small = SmallShow::new();
    for picture in ["composited", "transitions"] {
        // Songs that pass undecoded are joined by nothing but H.264.
        let _encoder = (picture == "transitions").then(SystemEncoder::new);
        let host = Host::with_duration(30);
        host.use_long_media();
        localize(&host, "song-one", &[1, 2], None, true);
        localize(&host, "song-three", &[1], None, true);
        let (receiver, _) = start_show(&host, picture, false, false);
        seek(&host, 25.0);
        host.wait(|s| s["current_item"]["id"] == "song-two" && s["cast"]["busy"] == false);
        seek(&host, 25.0);
        // A song is on record once the screen shows it.
        let last = host.wait(|s| {
            s["current_item"]["id"] == "song-three"
                && s["session_played"].as_array().unwrap().len() == 3
        });
        assert_eq!(last["media_output"]["pipeline_level"], "L2");
        assert_eq!(count(&receiver, "SetAVTransportURI"), 2, "for the seeks");
        let played = last["session_played"].as_array().unwrap();
        for (play, id) in played.iter().zip(["song-one", "song-two", "song-three"]) {
            assert_eq!(play["item_id"], id, "{played:?}");
        }
    }
}

/// The length of a local song is its own, not that of a page. Its last
/// seconds and its end depend on it.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn local_songs_end_and_reconnect_near_their_end_like_others() {
    let _serial = serial();
    let all = |host: &Host| {
        for id in ["song-one", "song-two", "song-three"] {
            localize(host, id, &[1, 2], None, true);
        }
    };
    for (mode, l1) in [
        ("file", false),
        ("file", true),
        ("live", false),
        ("live", true),
    ] {
        let song = Song::of(mode, l1, None, all);
        assert_eq!(song.host.snapshot()["cast"]["duration"], 30.0);
        song.play_until(2.0);
        song.ends("song-one", "song-two", 2.0, 0);
    }
    for l1 in [false, true] {
        let song = Song::of("file", l1, Some((0.0, 1.0)), all);
        song.play_until(5.0);
        song.tv(|tv| tv.offline = true);
        song.until(30.0, |s| !s["cast"]["auto_reconnect"].is_null());
        song.tv(|tv| {
            tv.state = "STOPPED";
            tv.offline = false;
        });
        song.ends("song-one", "song-two", 14.0, 1);
    }
    // Started in its last seconds, then stopped with the remote control.
    let song = Song::of("file", false, Some((0.0, 1.0)), all);
    song.seek(26.0);
    song.tv(|tv| tv.state = "PAUSED_PLAYBACK");
    song.until(5.0, |s| s["cast"]["is_paused"] == true);
    song.stays(5.0);
    song.tv(|tv| tv.state = "PLAYING");
    song.ends("song-one", "song-two", 4.0, 0);
}

/// Two reports of the same end move the queue once.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_second_end_of_a_local_song_changes_nothing() {
    let _serial = serial();
    let song = Song::of("file", false, None, |host| {
        localize(host, "song-one", &[1], None, true);
        localize(host, "song-two", &[1], None, true);
    });
    song.play_until(1.0);
    let ended = song.host.snapshot()["playback_generation"].clone();
    song.sings("song-one");
    song.until(8.0, |s| s["current_item"]["id"] == "song-two");
    let _ = song
        .host
        .post("/api/player/next", json!({"playback_generation":ended}));
    song.sings("song-two");
    thread::sleep(Duration::from_secs(2));
    assert_eq!(song.host.snapshot()["current_item"]["id"], "song-two");
    song.once("song-one");
}

/// A reconnect that finds out about the song ends without a failure: the
/// receiver is there again and gets the next song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real reconnect"]
fn a_reconnect_to_a_song_only_the_host_plays_keeps_the_connection() {
    let _serial = serial();
    for singing in [false, true] {
        reconnects_to_a_song_only_the_host_plays(singing);
    }
}
/// `singing`: the page already plays what it got back when the receiver was lost.
fn reconnects_to_a_song_only_the_host_plays(singing: bool) {
    let song = Song::of("file", false, None, |host| {
        localize(host, "song-one", &[1], None, true)
    });
    song.play_until(20.0);
    song.tv(|tv| tv.offline = true);
    song.until(30.0, |s| !s["cast"]["auto_reconnect"].is_null());
    localize(&song.host, "song-one", &[1], BLOCK, true);
    if singing {
        played_by_the_host(&song.host);
        for _ in 0..2 {
            let seq = song.host.snapshot()["player_control_command"]["seq"].clone();
            (song.host)
                .post("/api/player/control-ack", json!({"seq":seq}))
                .unwrap();
        }
        let s = song.host.snapshot();
        (song.host)
            .post(
                "/api/player/status",
                json!({"playback_generation":s["playback_generation"],
                    "item_id":s["current_item"]["id"],"status_sequence":2,
                    "observed_phase":"playing","is_paused":false,"play_intent":true,
                    "current_time":27.0,"duration":30.0}),
            )
            .unwrap();
    }
    let starts = song.starts();
    song.tv(|tv| {
        tv.state = "STOPPED";
        tv.offline = false;
    });
    let snapshot = song.until(20.0, |s| aside(s, "song-one"));
    stands_aside(&snapshot);
    assert_eq!(song.starts(), starts);
    assert_eq!(snapshot["cast"]["is_paused"], false);
    if singing {
        // Nobody stops the singer or sets the song back, now or at the end of
        // the connection.
        assert!(snapshot["player_control_command"].is_null());
        assert!(snapshot["cast"]["resume"].is_null());
        assert_eq!(snapshot["cast"]["resume_pending"], false);
        assert_eq!(snapshot["cast"]["position"], 27.0);
        song.host.post("/api/cast/disconnect", json!({})).unwrap();
        let after = song.until(20.0, |s| s["cast"]["connected"] == false);
        assert!(after["player_control_command"].is_null());
        assert!(after["cast"]["resume"].is_null());
        return;
    }
    assert!(snapshot["cast"]["resume"]["position"].as_f64().unwrap() > 5.0);
    assert_eq!(snapshot["cast"]["resume"]["is_paused"], false);
    next(&song.host);
    song.sings("song-two");
}

/// The song after this one is refused without a word to the song that plays.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real prefetch"]
fn a_next_song_only_the_host_plays_does_not_touch_the_current_one() {
    let _serial = serial();
    for mode in ["file", "live"] {
        let song = Song::of(mode, false, None, |host| {
            localize(host, "song-two", &[1], BLOCK, true)
        });
        // The next song is prepared early in the current one.
        song.stays(8.0);
        let snapshot = song.host.snapshot();
        assert!(snapshot["cast"]["error_code"].is_null());
        assert_eq!(snapshot["cast"]["owns_playback"], true);
        assert_eq!(song.tv(|tv| tv.state), "PLAYING");
    }
}

/// Any track of a local song, the third as well, goes on from the same place.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real track changes"]
fn a_local_song_changes_between_its_tracks() {
    let _serial = serial();
    for (mode, l1) in [
        ("file", false),
        ("file", true),
        ("live", false),
        ("live", true),
    ] {
        let song = Song::of(mode, l1, None, |host| {
            localize(host, "song-one", &[1, 2, 3], None, true)
        });
        song.until(8.0, |s| s["cast"]["position"].as_f64() > Some(3.0));
        if mode == "live" && !l1 {
            // Like any song: what is sent undecoded cannot change its track.
            assert_eq!(
                song.try_track("p2_track_2").unwrap_err().code,
                "cast_track_file_required"
            );
            song.stays(2.0);
            continue;
        }
        for track in ["p2_track_2", "p3_track_3", "p1_track_1"] {
            let before = song.host.snapshot()["cast"]["position"].as_f64().unwrap();
            song.track(track);
            let after = song.sings("song-one");
            assert_eq!(after["current_item"]["selected_audio_variant_id"], track);
            assert!(after["cast"]["track_error"].is_null(), "{}", after["cast"]);
            song.until(8.0, |s| {
                s["cast"]["position"].as_f64().unwrap() > before + 0.5
                    && s["cast"]["output_enabled"] == true
            });
        }
        song.once("song-one");
    }
}

/// A receiver without a length stops and answers on, but plays nothing more.
/// The Host plays the rest, and its next song follows by itself.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn the_host_goes_on_after_a_local_song_whose_receiver_stays_stopped() {
    let _serial = serial();
    for (local, known) in [(true, true), (true, false), (false, true), (false, false)] {
        let song = Song::of("live", false, None, |host| {
            if local {
                localize(host, "song-one", &[1], None, true);
            }
            if !known {
                with_app(|app| {
                    app.forget_test_length("song-one");
                    Ok(())
                })
                .unwrap();
            }
        });
        let case = format!("local={local} known={known}");
        song.tv(|tv| {
            tv.duration = 0;
            tv.stays_stopped = true;
        });
        song.play_until(15.0);
        song.tv(|tv| tv.state = "STOPPED");
        let lost = song.until(20.0, |s| !s["cast"]["auto_reconnect"].is_null());
        assert_eq!(lost["current_item"]["id"], "song-one", "{case}");
        assert_eq!(lost["cast"]["owns_playback"], false, "{case}");
        assert_eq!(lost["cast"]["resume"]["is_paused"], false, "{case}");
        // The first attempt is under way and the receiver still stands.
        let starts = song.starts();
        song.until(6.0, |_| song.starts() > starts);
        let generation = lost["playback_generation"].clone();
        song.host
            .post(
                "/api/player/next",
                json!({"playback_generation":generation,"ended":true}),
            )
            .unwrap();
        let next = song.until(8.0, |s| s["cast"]["phase"] == "idle");
        assert_eq!(next["current_item"]["id"], "song-two", "{case}");
        assert!(next["media_output"]["recovery"].is_null(), "{case}");
        played_by_the_host(&song.host);
        // The receiver is not started for a song that nobody sent to it.
        let starts = song.starts();
        thread::sleep(Duration::from_secs(3));
        assert_eq!(song.starts(), starts, "{case}");
        assert_eq!(song.host.snapshot()["current_item"]["id"], "song-two");
    }
}

/// The next local song is still being prepared when this one ends: the
/// receiver waits for it, however long that takes, and then goes on.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; songs end in real time"]
fn a_cast_waits_for_a_local_song_that_is_still_prepared() {
    let _serial = serial();
    let _small = SmallShow::new();
    let status = |status: &str| {
        with_app(|app| {
            app.set_test_cache_status("song-two", status);
            Ok(())
        })
        .unwrap()
    };
    for mode in ["live", "file", "composited"] {
        let host = Host::with_duration(30);
        host.use_long_media();
        localize(&host, "song-one", &[1], None, true);
        localize(&host, "song-two", &[1], None, true);
        status("downloading");
        let _plain = (mode != "composited").then(WithoutL1::new);
        let receiver = if mode == "composited" {
            start_l2(&host, false, false).0
        } else {
            let receiver = Receiver::new();
            host.connect_mode(receiver.renderer(), mode);
            receiver
        };
        let generation = host.snapshot()["playback_generation"].clone();
        host.post(
            "/api/cast/command",
            json!({"action":"next","playback_generation":generation}),
        )
        .unwrap();
        host.wait(|s| s["media_output"]["waiting_reason"] == "cache");
        let starts = count(&receiver, "SetAVTransportURI");
        // Longer than any window in which a receiver counts as lost.
        let from = Instant::now();
        while from.elapsed() < Duration::from_secs(16) {
            let s = host.snapshot();
            assert_eq!(s["current_item"]["id"], "song-two", "{mode}");
            assert_eq!(s["media_output"]["waiting_reason"], "cache", "{mode}");
            assert_eq!(s["media_output"]["requested_target"], "cast", "{mode}");
            assert!(s["media_output"]["last_error"].is_null(), "{mode}");
            assert_eq!(s["cast"]["connected"], true, "{mode}");
            assert!(s["cast"]["auto_reconnect"].is_null(), "{mode}");
            thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(count(&receiver, "SetAVTransportURI"), starts, "{mode}");
        status("ready");
        let on = host.wait(|s| {
            s["media_output"]["status"] == "streaming"
                && s["cast"]["busy"] == false
                && s["cast"]["position"].as_f64().is_some_and(|p| p > 0.5)
        });
        assert_eq!(on["current_item"]["id"], "song-two", "{mode}");
        assert!(on["media_output"]["last_error"].is_null(), "{mode}");
    }
}
