// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A receiver that answers everything and does not play any more. That is no
//! network to wait for: the cast ends and the Host keeps the song.
use super::endpoint::start_l2;
use super::show_state::SmallShow;
use super::tail_start::Song;
use super::*;
use crate::dlna::dlna_policy::TransportState;

const STOPPED: &str = "cast_transport_stopped";

fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}
/// The output fails with the first of `failures`, and one retry with each other.
fn fails(host: &Host, failures: &[&str]) -> u64 {
    let operation = cast_for_recovery(host);
    for failure in failures {
        worker::restore(operation, Some((*failure).into()));
        assert_eq!(worker_takes_request(true).0, operation);
    }
    operation
}

#[test]
fn a_receiver_that_stays_stopped_ends_the_cast() {
    let _serial = serial();
    for first in [STOPPED, "cast_receiver_unreachable"] {
        let host = Host::new();
        let before = host.snapshot();
        host.context.test_android_network(true);
        let operation = fails(&host, &[first, STOPPED, STOPPED]);
        ack_commands(&host);
        let trying = host.snapshot();
        assert_eq!(trying["cast"]["auto_reconnect"]["attempt"], 3);
        worker::restore(operation, Some(STOPPED.into()));
        let over = host.snapshot();
        assert!(over["cast"]["auto_reconnect"].is_null());
        assert!(over["media_output"]["recovery"].is_null());
        assert_eq!(over["cast"]["error_code"], STOPPED);
        assert_eq!(over["cast"]["connected"], false);
        assert_eq!(over["cast"]["busy"], false);
        assert_eq!(over["media_output"]["target"], "local");
        // The Host plays the same song on, and nobody moves it.
        for same in ["playback_generation", "queue_version"] {
            assert_eq!(over[same], before[same]);
        }
        assert_eq!(over["current_item"]["id"], "song-one");
        assert!(over["player_control_command"].is_null());
        assert!(worker_takes_request(false).1.is_none());
    }
}

/// A show takes the song before its receiver plays, so it gives it back where
/// the Host was.
#[test]
fn a_show_that_never_plays_gives_the_song_back() {
    let _serial = serial();
    for (progress, at) in [(Some(23.5), 23.5), (None, 21.0)] {
        let host = Host::new();
        host.context.test_android_network(true);
        let operation = fails(&host, &["cast_receiver_unreachable", STOPPED, STOPPED]);
        ack_commands(&host);
        with_app(|app| {
            let state = &mut app.native().cast;
            state.owns_playback = true;
            state.reconnect.as_mut().unwrap().local_progress = progress;
            Ok(())
        })
        .unwrap();
        worker::restore(operation, Some(STOPPED.into()));
        let over = host.snapshot();
        assert_eq!(over["cast"]["owns_playback"], false);
        assert!(over["media_output"]["recovery"].is_null());
        let command = &over["player_control_command"];
        assert_eq!(command["action"], "seek-absolute");
        assert_eq!(command["target_seconds"], at);
        assert_eq!(command["play_intent"], true);
    }
}

/// The time for the retries is over, which cuts off the one that runs.
fn time_is_up(operation: u64) {
    with_app(|app| {
        app.native().cast.reconnect.as_mut().unwrap().deadline = Instant::now();
        Ok(())
    })
    .unwrap();
    worker::restore(operation, Some("cancelled".into()));
}

/// Attempts that take long do not all fit into the time for them.
#[test]
fn an_attempt_that_was_cut_off_leaves_the_word_to_the_one_before() {
    let _serial = serial();
    const GONE: &str = "cast_receiver_unreachable";
    for (failures, ends) in [
        ([STOPPED, STOPPED, STOPPED], true),
        ([GONE, GONE, STOPPED], true),
        ([GONE, GONE, GONE], false),
        ([STOPPED, STOPPED, GONE], false),
    ] {
        let host = Host::new();
        host.context.test_android_network(true);
        let before = host.snapshot();
        let operation = fails(&host, &failures);
        ack_commands(&host);
        time_is_up(operation);
        let after = host.snapshot();
        assert_eq!(after["playback_generation"], before["playback_generation"]);
        assert_eq!(after["cast"]["connected"], false);
        assert!(after["player_control_command"].is_null());
        if ends {
            assert_eq!(after["cast"]["error_code"], STOPPED, "{failures:?}");
            assert!(after["media_output"]["recovery"].is_null());
            assert!(worker_takes_request(false).1.is_none());
        } else {
            assert_eq!(after["cast"]["phase"], "waiting_network", "{failures:?}");
        }
    }
    // The loss itself was no attempt, and none has ended yet.
    let host = Host::new();
    host.context.test_android_network(true);
    time_is_up(fails(&host, &[STOPPED]));
    assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");
}

/// A receiver that is still opening the song is slow, not stopped.
#[test]
fn a_receiver_that_opens_the_song_too_slowly_is_waited_for() {
    let _serial = serial();
    let host = Host::new();
    host.context.test_android_network(true);
    let operation = fails(&host, &[STOPPED, STOPPED, STOPPED]);
    worker::attempt_saw(operation, Some(TransportState::Transitioning));
    worker::restore(operation, Some(STOPPED.into()));
    assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");
}

/// What the last attempt read before the time for all of them cut it off. The
/// ones before it found a stopped receiver.
#[test]
fn only_a_stopped_or_silent_last_attempt_leaves_the_word_to_the_one_before() {
    let _serial = serial();
    for (saw, waits) in [
        (Some(TransportState::Transitioning), true),
        (Some(TransportState::Playing), true),
        (Some(TransportState::Paused), true),
        (Some(TransportState::Unknown), true),
        (Some(TransportState::Stopped), false),
        (Some(TransportState::NoMedia), false),
        (None, false),
    ] {
        let host = Host::new();
        host.context.test_android_network(true);
        let operation = fails(&host, &[STOPPED, STOPPED, STOPPED]);
        worker::attempt_saw(operation, saw);
        time_is_up(operation);
        let after = host.snapshot();
        let waiting = after["cast"]["phase"] == "waiting_network";
        assert_eq!(waiting, waits, "{saw:?}");
        let recovers = after["media_output"]["recovery"].is_object();
        assert_eq!(recovers, waits, "{saw:?}");
    }
}

/// Whoever takes the cast back themselves gets no verdict about the receiver.
#[test]
fn a_cast_that_was_taken_back_reports_no_stopped_receiver() {
    let _serial = serial();
    let host = Host::new();
    host.context.test_android_network(true);
    let operation = fails(&host, &[STOPPED, STOPPED, STOPPED]);
    host.post("/api/cast/disconnect", json!({})).unwrap();
    let operation_now = worker_takes_request(true).0;
    worker::restore(operation, Some("cancelled".into()));
    worker::restore(operation_now, None);
    let over = host.snapshot();
    assert!(over["cast"]["error_code"].is_null(), "{}", over["cast"]);
    assert!(over["cast"]["auto_reconnect"].is_null());
    assert_eq!(over["current_item"]["id"], "song-one");
}

#[test]
fn a_host_without_a_network_waits_for_it() {
    let _serial = serial();
    for cut_off in [false, true] {
        let host = Host::new();
        host.context.test_android_network(false);
        let operation = fails(&host, &[STOPPED, STOPPED, STOPPED]);
        if cut_off {
            time_is_up(operation);
        } else {
            worker::restore(operation, Some(STOPPED.into()));
        }
        assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");
    }
}

#[test]
fn a_network_that_is_lost_is_still_waited_for() {
    let _serial = serial();
    // The receiver stopped at first, but the last thing seen is no answer.
    for last in ["cast_receiver_unreachable", "timeout"] {
        let host = Host::new();
        let operation = fails(&host, &[STOPPED, STOPPED, STOPPED]);
        worker::restore(operation, Some(last.into()));
        assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");
        // Whoever waits for a network goes on with it, whatever a try finds.
        worker::restore(operation, Some(STOPPED.into()));
        let waiting = host.snapshot();
        assert_eq!(waiting["cast"]["phase"], "waiting_network", "{last}");
        assert!(waiting["media_output"]["recovery"].is_object());
    }
}

/// Stops the receiver for good, and follows it until the cast is over. It was
/// given an address `most` times by then.
fn ends(host: &Host, most: usize, starts: &dyn Fn() -> usize) {
    let before = host.snapshot();
    let from = starts();
    let deadline = Instant::now() + Duration::from_secs(50);
    let over = loop {
        let s = host.snapshot();
        assert_eq!(s["current_item"]["id"], "song-one");
        assert_eq!(s["playback_generation"], before["playback_generation"]);
        assert_ne!(s["cast"]["phase"], "waiting_network");
        if s["cast"]["connected"] == false && s["cast"]["auto_reconnect"].is_null() {
            break s;
        }
        assert!(Instant::now() < deadline, "{}", s["cast"]);
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(over["media_output"]["target"], "local");
    assert_eq!(over["cast"]["resume"]["is_paused"], false);
    let given = starts() - from;
    assert!((1..=most).contains(&given), "{given} addresses");
    round1::start_local_playback(host);
    // Nothing tries again by itself, and the Host goes on by hand.
    let from = starts();
    thread::sleep(Duration::from_secs(6));
    assert_eq!(starts(), from);
    host.post(
        "/api/player/next",
        json!({"playback_generation":before["playback_generation"]}),
    )
    .unwrap();
    assert_eq!(host.snapshot()["current_item"]["id"], "song-two");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; retries in real time"]
fn a_stopped_receiver_ends_a_cast_of_pure_media() {
    let _serial = serial();
    for mode in ["live", "file"] {
        // Stopped again after every Play, or every Play refused. No real
        // receiver was seen to refuse them.
        for refuses in [false, true] {
            let song = Song::new(mode, false);
            song.play_until(15.0);
            song.tv(|tv| {
                tv.stays_stopped = true;
                tv.fault_on = refuses.then_some("Play");
                tv.state = "STOPPED";
            });
            // Three retries. The first with a file is given a second one that
            // needs no Seek. A refused Play is not tried again.
            let most = match (refuses, mode) {
                (true, _) => 1,
                (_, "file") => RECONNECT_BACKOFF.len() + 1,
                _ => RECONNECT_BACKOFF.len(),
            };
            ends(&song.host, most, &|| song.starts());
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; retries in real time"]
fn a_slow_receiver_is_waited_for() {
    let _serial = serial();
    let song = Song::new("live", false);
    song.play_until(15.0);
    song.tv(|tv| {
        tv.transitioning_for = Some(Duration::from_secs(120));
        tv.state = "STOPPED";
    });
    let waiting = song.until(50.0, |s| s["cast"]["phase"] == "waiting_network");
    assert_eq!(waiting["current_item"]["id"], "song-one");
    assert!(waiting["media_output"]["recovery"].is_object());
}

/// The time for all retries is over while the last one runs, after one that
/// found a stopped receiver. What the last one saw by then decides; if it saw
/// nothing, the one before it does.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; retries in real time"]
fn a_receiver_that_answers_when_the_time_is_up_is_waited_for() {
    let _serial = serial();
    for (mode, sees) in [
        ("live", &["opening", "nothing"][..]),
        // It plays, but its Seek is still being checked.
        ("file", &["opening", "playing", "nothing"]),
    ] {
        for sees in sees {
            let answers = *sees != "nothing";
            let song = Song::new(mode, false);
            if *sees == "playing" {
                // The last keyframe is at ten seconds, eight before: far
                // enough for a Seek that has to be checked.
                song.host.use_video("long-gop-12s.mp4");
                song.play_until(12.0);
            } else {
                song.play_until(15.0);
            }
            song.tv(|tv| {
                tv.stays_stopped = true;
                tv.state = "STOPPED";
            });
            song.until(40.0, |s| s["cast"]["auto_reconnect"]["attempt"] == 3);
            // The wait before the third retry takes four seconds, and what the
            // receiver says about itself is watched for four more.
            let left = Duration::from_secs(if answers { 7 } else { 1 });
            let starts = song.tv(|tv| {
                tv.stays_stopped = !answers;
                tv.transitioning_for = (*sees == "opening").then_some(Duration::from_secs(120));
                tv.ignore_seeks = 9;
                tv.set_uris.len()
            });
            with_app(|app| {
                let retry = app.native().cast.reconnect.as_mut().unwrap();
                assert!(retry.stopped);
                retry.deadline = Instant::now() + left;
                Ok(())
            })
            .unwrap();
            let after = song.until(20.0, |s| {
                s["cast"]["phase"] == "waiting_network" || s["cast"]["auto_reconnect"].is_null()
            });
            assert_eq!(after["current_item"]["id"], "song-one");
            assert_eq!(song.starts() - starts, usize::from(answers));
            if answers {
                assert_eq!(after["cast"]["phase"], "waiting_network", "{mode} {sees}");
                assert!(after["media_output"]["recovery"].is_object());
                // It answers as it should again, and gets the song once.
                song.tv(|tv| {
                    tv.transitioning_for = None;
                    tv.ignore_seeks = 0;
                });
                let starts = song.starts();
                let retry = song.host.post("/api/cast/retry-now", json!({}));
                retry.unwrap();
                let sings = song.sings("song-one");
                assert_eq!(sings["playback_generation"], after["playback_generation"]);
                assert_eq!(song.starts() - starts, 1, "{mode} {sees}");
                song.stays(3.0);
            } else {
                assert_eq!(after["cast"]["error_code"], STOPPED, "{mode}");
                assert_eq!(after["cast"]["connected"], false);
            }
        }
    }
}

#[test]
#[ignore = "real composited cast and loopback receiver; retries in real time"]
fn l2_a_stopped_receiver_ends_the_show() {
    let _serial = serial();
    let _small = SmallShow::new();
    let host = Host::with_duration(30);
    let (receiver, _) = start_l2(&host, false, false);
    {
        let mut tv = receiver.state.lock().unwrap();
        tv.stays_stopped = true;
        tv.state = "STOPPED";
    }
    // The show gives its own address once more before the three retries.
    let most = RECONNECT_BACKOFF.len() + 1;
    ends(&host, most, &|| {
        receiver.state.lock().unwrap().set_uris.len()
    });
}

/// Receivers are stopped for a moment around a new song, and one that stopped
/// for longer can play again with the next try.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; retries in real time"]
fn a_receiver_that_plays_again_keeps_the_cast() {
    let _serial = serial();
    let song = Song::new("live", false);
    song.play_until(15.0);
    song.tv(|tv| tv.state = "STOPPED");
    song.until(10.0, |s| s["cast"]["error_code"] == STOPPED);
    song.tv(|tv| tv.state = "PLAYING");
    song.sings("song-one");
    assert_eq!(song.starts(), 1);
    song.tv(|tv| {
        tv.stays_stopped = true;
        tv.state = "STOPPED";
    });
    // It takes one new address without playing it.
    song.until(20.0, |s| s["cast"]["auto_reconnect"]["attempt"] == 2);
    song.tv(|tv| tv.stays_stopped = false);
    song.sings("song-one");
    assert!(song.host.snapshot()["cast"]["error_code"].is_null());
}
