// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Receivers whose clock is right while they name a broken length, as some do
//! for every live stream.
use super::tail_start::Song;
use super::tail_wait::{attempts, ends_soon};
use super::*;

const END: f64 = 30.0;

fn whole(l1: bool) -> Song {
    Song::on("live", l1, |tv| tv.invalid_live_duration = true)
}

/// Buffers once on its way. After that the time since the start of the song no
/// longer says where it is.
fn song(l1: bool) -> Song {
    buffers(whole(l1), 8.0)
}
fn buffers(song: Song, from: f64) -> Song {
    song.until(15.0, |_| at(&song) >= from);
    song.tv(|tv| tv.state = "TRANSITIONING");
    song.until(6.0, |s| s["cast"]["receiver_state"] == "transitioning");
    song.tv(|tv| tv.state = "PLAYING");
    song.until(6.0, |s| s["cast"]["receiver_state"] == "playing");
    song
}

fn at(song: &Song) -> f64 {
    song.tv(|tv| tv.media.as_ref().unwrap().position)
}

fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_song_that_buffered_once_ends_by_its_clock() {
    let _serial = serial();
    for (l1, end) in [
        (true, "reset"),
        (false, "kept"),
        (true, "still"),
        (false, "waits"),
    ] {
        let song = match end {
            "reset" => song(l1),
            // A stream that begins twelve seconds before the end.
            _ => buffers(ends_soon(whole(l1), "live"), 4.0),
        };
        let over = song.tv(|tv| tv.media.as_ref().unwrap().end);
        let starts = song.starts();
        song.tv(|tv| match end {
            "reset" => {}
            "waits" => tv.waits_at_end = Some(Duration::from_secs(3600)),
            _ => tv.media.as_mut().unwrap().end = 1000.0,
        });
        if matches!(end, "kept" | "still") {
            song.until(30.0, |_| at(&song) >= over - 0.1);
        }
        if end == "kept" {
            song.tv(|tv| tv.state = "STOPPED");
        }
        song.until(50.0, |s| {
            if end == "still" && song.starts() == starts {
                song.tv(|tv| tv.media.as_mut().unwrap().position = over - 0.1);
            }
            assert!(s["cast"]["auto_reconnect"].is_null(), "{l1} {end}");
            s["current_item"]["id"] == "song-two"
        });
        song.sings("song-two");
        song.once("song-one");
        assert_eq!(song.starts(), starts + 1, "{l1} {end}");
        let accepted = attempts().into_iter().filter(|a| a["accepted"] == true);
        let accepted: Vec<_> = accepted.collect();
        assert_eq!(accepted.len(), 1, "{l1} {end} {accepted:?}");
        let poll = &accepted[0]["poll"];
        assert_eq!(poll["duration_error"], "invalid_time", "{l1} {end}");
        assert_eq!(accepted[0]["poll"]["end_duration_source"], "host_only");
        eprintln!("l1={l1} {end}: {}", accepted[0]["grace"]);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_stop_on_the_way_is_no_end() {
    let _serial = serial();
    let song = song(false);
    song.until(20.0, |_| at(&song) >= 15.0);
    song.tv(|tv| tv.state = "STOPPED");
    stopped_on_the_way(&song);
}

/// It stops right after it was asked for its position, three and a half seconds
/// before the end. When the next question comes, the time since then would have
/// taken it into the end, but it says where it stopped.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_stop_seconds_before_the_end_is_no_end() {
    let _serial = serial();
    let song = song(true);
    let asked = |from: f64| {
        song.until(30.0, |_| at(&song) >= from);
        let count = |tv: &mut ReceiverState| {
            let asked = tv.actions.iter().filter(|a| *a == "GetPositionInfo");
            asked.count()
        };
        let before = song.tv(count);
        song.until(5.0, |_| song.tv(count) > before);
        // The answer is on its way.
        thread::sleep(Duration::from_millis(100));
    };
    asked(END - 7.0);
    song.tv(|tv| tv.media.as_mut().unwrap().position = END - 5.6);
    asked(END - 5.5);
    song.tv(|tv| {
        tv.media.as_mut().unwrap().position = END - 3.5;
        tv.state = "STOPPED";
    });
    stopped_on_the_way(&song);
}

fn stopped_on_the_way(song: &Song) {
    // Two polls. A third one takes it for a lost connection.
    song.stays(4.5);
    let stops: Vec<_> = attempts()
        .into_iter()
        .filter(|a| a["poll"]["state"] == "stopped")
        .collect();
    assert!(!stops.is_empty());
    assert!(
        stops.iter().all(|a| a["rejection"] == "not_at_end"),
        "{stops:?}"
    );
}

/// Another app takes it over at the end and stops. Its clock is still there and
/// names no address, so it could be anybody's.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn the_clock_of_another_app_is_no_end() {
    let _serial = serial();
    let song = ends_soon(whole(false), "live");
    song.tv(|tv| {
        tv.stops_between_reads = true;
        tv.taken_between = true;
        tv.keeps_time_at_end = true;
    });
    song.until(30.0, |_| song.tv(|tv| tv.state == "STOPPED"));
    song.until(12.0, |s| {
        assert_eq!(s["current_item"]["id"], "song-one");
        s["cast"]["phase"] == "recovering"
    });
    assert!(attempts().iter().all(|a| a["accepted"] == false));
}

/// Longer than anything that stands still at the end takes to be one, while all
/// of the song is sent. Then it plays on, and ends once.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_clock_that_stands_still_on_the_way_is_no_end() {
    let _serial = serial();
    let song = whole(true);
    song.until(15.0, |_| at(&song) >= 8.0);
    let starts = song.starts();
    for (state, clock) in [("TRANSITIONING", 9.0), ("PLAYING", 9.0), ("PLAYING", 0.0)] {
        let from = Instant::now();
        while from.elapsed() < Duration::from_secs(9) {
            song.tv(|tv| {
                tv.state = state;
                tv.media.as_mut().unwrap().position = clock;
            });
            assert_eq!(song.host.snapshot()["current_item"]["id"], "song-one");
            thread::sleep(Duration::from_millis(20));
        }
        // It goes on from there for a moment.
        song.tv(|tv| {
            tv.state = "PLAYING";
            tv.media.as_mut().unwrap().position = 9.0;
        });
        song.stays(4.5);
    }
    let from = at(&song);
    song.until(30.0, |s| {
        assert!(s["cast"]["auto_reconnect"].is_null());
        s["current_item"]["id"] == "song-two"
    });
    assert!(from < END - 10.0, "{from}");
    song.sings("song-two");
    song.once("song-one");
    assert_eq!(song.starts(), starts + 1);
}

/// Somebody goes back to the beginning from the last seconds. For a moment the
/// receiver names the new stream and still counts on the clock of the old one,
/// into the last seconds of the song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn the_clock_of_the_stream_before_is_no_end() {
    let _serial = serial();
    let song = song(true);
    song.until(30.0, |_| at(&song) >= END - 4.0);
    song.tv(|tv| tv.media.as_mut().unwrap().end = 1000.0);
    let starts = song.starts() + 1;
    song.try_command("seek-absolute", Some(0.0)).unwrap();
    song.until(20.0, |_| song.starts() == starts);
    // A stop between the streams still names that clock.
    let from = Instant::now();
    song.until(20.0, |s| {
        let old = END - 6.0 + from.elapsed().as_secs_f64() * 0.5;
        song.tv(|tv| {
            tv.media.as_mut().unwrap().position = old.min(END - 0.5);
            if from.elapsed() > Duration::from_secs(9) {
                tv.keeps_time_at_end = true;
                tv.state = "STOPPED";
            }
        });
        assert_eq!(s["current_item"]["id"], "song-one");
        from.elapsed() > Duration::from_millis(13_500)
    });
    let last = attempts().pop().unwrap();
    assert_eq!(last["poll"]["state"], "stopped", "{last}");
    assert_eq!(last["rejection"], "not_at_end", "{last}");
    song.tv(|tv| {
        tv.state = "PLAYING";
        tv.media.as_mut().unwrap().position = 13.0;
    });
    song.stays(4.5);
}
