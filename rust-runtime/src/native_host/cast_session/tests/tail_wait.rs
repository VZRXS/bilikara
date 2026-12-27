// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Receivers that wait for more after the last picture of a song.
use super::tail_start::Song;
use super::*;

const END: f64 = 30.0;
/// As long as the monitor takes a still picture for a slow network.
const STILL: f64 = 6.0;
const EVER: Duration = Duration::from_secs(3600);
/// Its last seconds are the last 1.5 of so short a song, and the receiver
/// names whole seconds: it has to stand between 29 and 30.
const THERE: f64 = 0.9;

fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

fn each(test: impl Fn(&str, bool)) {
    let _serial = serial();
    for mode in ["live", "file"] {
        for l1 in [false, true] {
            eprintln!("{mode} l1={l1}");
            test(mode, l1);
        }
    }
}

/// A live stream is sent in real time and names no length.
fn song(mode: &str, l1: bool) -> Song {
    let song = Song::new(mode, l1);
    if mode == "live" {
        song.tv(|tv| tv.duration = 0);
    }
    song
}

/// Plays until `left` seconds before the end, a live stream from its start.
fn play_until(song: &Song, mode: &str, left: f64) {
    if mode == "file" {
        return song.play_until(left);
    }
    song.until(END + 5.0, |_| {
        song.tv(|tv| tv.media.as_ref().unwrap().position) >= END - left
    });
}

fn attempts() -> Vec<Value> {
    recent_outputs()
        .iter()
        .flat_map(|o| o["end_attempts"].as_array().cloned().unwrap_or_default())
        .collect()
}

/// The next song came once and without another start of the first.
fn changed(song: &Song, starts: usize) {
    song.sings("song-two");
    song.once("song-one");
    assert_eq!(song.starts(), starts + 1);
    let accepted: Vec<_> = attempts()
        .into_iter()
        .filter(|attempt| attempt["accepted"] == true)
        .collect();
    assert_eq!(accepted.len(), 1, "{accepted:?}");
    let grace = accepted[0]["grace"].as_array().unwrap();
    assert!(grace.contains(&json!("tail_wait")), "{accepted:?}");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_receiver_that_waits_for_ever_at_the_end() {
    each(|mode, l1| {
        let song = song(mode, l1);
        song.tv(|tv| tv.waits_at_end = Some(EVER));
        let starts = song.starts();
        play_until(&song, mode, 0.0);
        song.until(3.0, |_| song.tv(|tv| tv.state == "TRANSITIONING"));
        let from = Instant::now();
        // The Host can have sent the last of a live stream a little later.
        song.until(STILL + 9.0, |s| s["current_item"]["id"] == "song-two");
        let waited = from.elapsed().as_secs_f64();
        eprintln!("next after {waited:.1}s");
        assert!(waited >= STILL - 1.0, "{waited}");
        changed(&song, starts);
        // Nothing of the first song moves the queue again.
        thread::sleep(Duration::from_secs(4));
        assert_eq!(song.host.snapshot()["current_item"]["id"], "song-two");
    });
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_receiver_that_stops_after_waiting_at_the_end() {
    each(|mode, l1| {
        let song = song(mode, l1);
        // Longer than two polls and shorter than the time that ends it alone.
        song.tv(|tv| tv.waits_at_end = Some(Duration::from_millis(4500)));
        let starts = song.starts();
        play_until(&song, mode, 0.0);
        song.until(9.0, |s| {
            assert!(s["cast"]["auto_reconnect"].is_null());
            assert_ne!(s["cast"]["phase"], "recovering");
            s["current_item"]["id"] == "song-two"
        });
        changed(&song, starts);
    });
}

/// Stands still for twice as long as an end takes, and then plays on.
fn waits_and_plays_on(song: &Song) {
    song.tv(|tv| tv.state = "TRANSITIONING");
    song.stays(2.0 * STILL);
    let starts = song.starts();
    song.tv(|tv| tv.state = "PLAYING");
    song.until(6.0, |s| s["cast"]["receiver_state"] == "playing");
    assert_eq!(song.starts(), starts);
    assert_eq!(song.host.snapshot()["current_item"]["id"], "song-one");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_long_wait_that_is_not_the_end() {
    each(|mode, l1| {
        // In the middle, although a file is all there.
        let song = song(mode, l1);
        play_until(&song, mode, 18.0);
        waits_and_plays_on(&song);
    });
    let _serial = serial();
    for l1 in [false, true] {
        // In the last seconds, which were never sent.
        let song = Song::reading("file", l1, Some((0.0, 0.3)));
        song.play_until(THERE);
        song.tv(|tv| tv.state = "TRANSITIONING");
        song.stays(2.0 * STILL);
        let last = attempts().pop().unwrap();
        assert_eq!(last["poll"]["state"], "transitioning", "{last}");
        assert_eq!(last["rejection"], "delivery_incomplete", "{last}");
        drop(song);

        // At the end, without a clock to say so.
        let song = Song::new("file", l1);
        song.play_until(3.0);
        song.tv(|tv| {
            tv.waits_at_end = Some(EVER);
            tv.no_position = true;
        });
        song.stays(3.0 + 2.0 * STILL);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_pause_at_the_end_is_nobodys_end() {
    each(|mode, l1| {
        let song = song(mode, l1);
        play_until(&song, mode, THERE);
        song.tv(|tv| tv.state = "PAUSED_PLAYBACK");
        let snap = song.until(5.0, |s| s["cast"]["is_paused"] == true);
        assert_eq!(snap["current_item"]["id"], "song-one");
        song.stays(2.0 * STILL);
        assert_eq!(song.host.snapshot()["cast"]["is_paused"], true);
        // The diagnostics say why nothing followed.
        let last = attempts().pop().unwrap();
        assert_eq!(last["poll"]["state"], "paused", "{last}");
        assert_eq!(last["accepted"], false, "{last}");
        assert_eq!(last["rejection"], "paused", "{last}");
    });
}

/// Where a live stream begins in the song, read while the receiver stands at
/// its first picture. The position in the snapshot goes on by the clock then.
fn first_picture() -> Option<f64> {
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let report = trace.report();
    let last = report.diagnostics()["cast"]["output"]["last_polls"]
        .as_array()?
        .last()?
        .clone();
    (last["state"] == "playing").then(|| last["receiver_position_s"].as_f64())?
}

/// A receiver that has just started or jumped, and stands still in the last
/// seconds without having played there: first PLAYING, then for long loading.
fn stands_there(song: &Song, mode: &str, starts: usize) {
    let before = attempts().len();
    // A new output counts from where it began. Until that is known the
    // receiver stays at its first picture, so that nothing looks like playing.
    song.until(30.0, |s| {
        song.tv(|tv| {
            let media = tv.media.as_mut().unwrap();
            if media.position < 3.0 {
                media.position = 0.0;
            }
        });
        song.starts() == starts
            && s["cast"]["phase"] == "active"
            && s["cast"]["busy"] == false
            && song.tv(|tv| tv.state == "PLAYING")
            && (mode == "file" || first_picture().is_some())
    });
    let origin = if mode == "live" {
        first_picture().unwrap()
    } else {
        with_app(|app| Ok(app.native().cast.file_origin)).unwrap()
    };
    let position = (END - 0.4 - origin).floor() + 0.2;
    // Zero is no reading.
    assert!(position > 1.0, "began at {origin}");
    // The monitor has seen it there.
    song.until(12.0, |_| {
        song.tv(|tv| tv.media.as_mut().unwrap().position = position);
        attempts().split_off(before).iter().any(|attempt| {
            attempt["poll"]["state"] == "playing"
                && attempt["poll"]["receiver_position_s"]
                    .as_f64()
                    .is_some_and(|at| (END - 1.5..END).contains(&at))
        })
    });
    song.tv(|tv| tv.state = "TRANSITIONING");
    song.stays(2.0 * STILL);
    assert_eq!(song.starts(), starts);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real reconnects"]
fn a_start_near_the_end_that_loads_for_long() {
    each(|mode, l1| {
        // A jump there. Preparing it takes its time off the rest.
        let song = song(mode, l1);
        let starts = song.starts() + usize::from(mode == "live");
        song.try_command("seek-absolute", Some(END - 4.0)).unwrap();
        stands_there(&song, mode, starts);
        drop(song);

        // A reconnect that begins again there.
        let song = Song::new(mode, l1);
        play_until(&song, mode, 4.0);
        song.tv(|tv| tv.offline = true);
        song.until(30.0, |s| !s["cast"]["auto_reconnect"].is_null());
        let starts = song.starts() + 1;
        song.tv(|tv| {
            tv.state = "STOPPED";
            tv.offline = false;
        });
        stands_there(&song, mode, starts);
    });
}
