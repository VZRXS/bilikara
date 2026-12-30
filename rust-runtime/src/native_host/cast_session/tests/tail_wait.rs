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

pub(super) fn attempts() -> Vec<Value> {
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
        // When it began, not when this thread saw it.
        let from = song.tv(|tv| tv.waiting).unwrap();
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

/// The first song shortly before its end, as if it had come there by playing:
/// a file is moved there, a live stream begins twelve seconds before.
fn plays_out(mode: &str, l1: bool) -> Song {
    ends_soon(song(mode, l1), mode)
}
pub(super) fn ends_soon(song: Song, mode: &str) -> Song {
    if mode == "file" {
        song.play_until(3.0);
        return song;
    }
    let starts = song.starts() + 1;
    song.try_command("seek-absolute", Some(END - 12.0)).unwrap();
    song.until(30.0, |s| {
        song.tv(|tv| {
            let media = tv.media.as_mut().unwrap();
            media.position = media.position.min(1.2);
        });
        song.starts() == starts
            && s["cast"]["phase"] == "active"
            && s["cast"]["busy"] == false
            && song.tv(|tv| tv.state == "PLAYING")
            && first_picture().is_some()
    });
    // The clock of the receiver counts from where the stream begins.
    let origin = first_picture().unwrap() - 1.0;
    song.tv(|tv| tv.media.as_mut().unwrap().end = END - origin);
    song
}

/// The next song comes in time, once, and without another start of the first.
fn goes_on(song: &Song, seconds: f64, starts: usize) {
    song.until(seconds, |s| {
        let lost = s["cast"]["phase"] == "recovering" || !s["cast"]["auto_reconnect"].is_null();
        assert!(
            !lost,
            "{:#?}",
            attempts().iter().rev().take(4).collect::<Vec<_>>()
        );
        s["current_item"]["id"] == "song-two"
    });
    song.tv(|tv| tv.response_delay = Duration::ZERO);
    song.sings("song-two");
    song.once("song-one");
    assert_eq!(song.starts(), starts + 1);
}

/// The diagnostics keep the one pair of answers that nothing was judged by, and
/// the stop that the next question found.
fn asked_again_once() -> Value {
    let polls: Vec<_> = recent_outputs()
        .iter()
        .flat_map(|o| o["last_polls"].as_array().unwrap().clone())
        .collect();
    let at: Vec<_> = (0..polls.len())
        .filter(|i| polls[*i].get("asked_again").is_some())
        .collect();
    assert_eq!(at.len(), 1, "{polls:#?}");
    let (void, next) = (&polls[at[0]], &polls[at[0] + 1]);
    assert!(
        void["state"] == "playing" || void["state"] == "transitioning",
        "{void}"
    );
    assert!(void["receiver_position_s"].is_number(), "{void}");
    assert_eq!(next["state"], "stopped", "{next}");
    void.clone()
}

/// Questions of this kind after the media was over, up to the next song.
fn asked_when_over(song: &Song, question: &str) -> usize {
    song.tv(|tv| {
        let rest = &tv.actions[tv.over_after.unwrap()..];
        let next = rest.iter().position(|a| a == "SetAVTransportURI");
        let before = &rest[..next.unwrap_or(rest.len())];
        before.iter().filter(|a| *a == question).count()
    })
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_receiver_that_stops_between_two_questions() {
    // Out of its wait for more. The next two cases stop while it still plays.
    each(|mode, l1| {
        let song = plays_out(mode, l1);
        song.tv(|tv| {
            tv.waits_at_end = Some(Duration::from_millis(3500));
            tv.stops_between_reads = true;
        });
        let starts = song.starts();
        goes_on(&song, 20.0, starts);
        asked_again_once();
    });
}

/// Some receivers name a broken length for every stream and ten hours for every
/// file. Their clock is right all the same.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_stop_between_two_questions_without_a_length() {
    let _serial = serial();
    for (mode, l1) in [("file", false), ("live", true)] {
        let song = Song::on(mode, l1, |tv| {
            tv.stops_between_reads = true;
            tv.invalid_live_duration = true;
            if mode == "file" {
                tv.declared_length = false;
                tv.duration = 36000;
            }
        });
        let song = ends_soon(song, mode);
        let starts = song.starts();
        goes_on(&song, 20.0, starts);
        let broken = (mode == "live").then_some("invalid_time");
        assert_eq!(asked_again_once()["duration_error"].as_str(), broken);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_slow_receiver_that_stops_between_two_questions() {
    let _serial = serial();
    for (delay, mode, l1) in [
        (200, "file", true),
        (1000, "live", false),
        (1000, "file", false),
    ] {
        let song = plays_out(mode, l1);
        song.tv(|tv| {
            tv.stops_between_reads = true;
            tv.response_delay = Duration::from_millis(delay);
            tv.asking.1 = 0;
        });
        let starts = song.starts();
        goes_on(&song, 25.0, starts);
        // One question at a time, and only one more than usual.
        assert_eq!(song.tv(|tv| tv.asking.1), 1);
        let again = asked_when_over(&song, "GetPositionInfo");
        assert_eq!(again, 1, "{delay} {mode}");
    }
    // That question can fail like any other. Then nothing is known about the end,
    // and the output recovers as it does after every stop without a reason.
    for failure in ["error", "hang"] {
        let song = plays_out("file", false);
        song.tv(|tv| {
            tv.stops_between_reads = true;
            tv.fails_when_over = Some(failure);
        });
        song.until(60.0, |s| s["current_item"]["id"] == "song-two");
        song.once("song-one");
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_clock_that_begins_again_is_no_end() {
    let _serial = serial();
    let near_the_end = |mode: &str| {
        let song = plays_out(mode, false);
        let end = song.tv(|tv| tv.media.as_ref().unwrap().end);
        song.until(20.0, |s| {
            song.tv(|tv| {
                let media = tv.media.as_mut().unwrap();
                media.position = media.position.min(end - 0.8);
            });
            s["cast"]["position"].as_f64() >= Some(END - 2.0)
        });
        song
    };
    // Somebody starts the song again at the receiver.
    for state in ["PLAYING", "TRANSITIONING"] {
        let song = near_the_end("file");
        song.tv(|tv| {
            tv.media.as_mut().unwrap().position = 0.0;
            tv.state = state;
        });
        // A receiver that loads for that long at its end would be over.
        song.stays(if state == "PLAYING" {
            STILL
        } else {
            2.0 * STILL
        });
        song.tv(|tv| tv.state = "PLAYING");
        // It has an end of its own again.
        song.until(6.0, |s| {
            s["cast"]["receiver_state"] == "playing" && s["cast"]["position"].as_f64() < Some(20.0)
        });
        song.play_until(3.0);
        song.tv(|tv| tv.stops_between_reads = true);
        let starts = song.starts();
        goes_on(&song, 10.0, starts);
    }
    // Or with the Host or a Remote, where a live stream begins again.
    for mode in ["live", "file"] {
        let song = near_the_end(mode);
        song.try_command("seek-absolute", Some(0.0)).unwrap();
        song.until(20.0, |s| {
            s["cast"]["busy"] == false
                && s["cast"]["phase"] == "active"
                && s["cast"]["position"].as_f64() < Some(10.0)
        });
        song.stays(STILL);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real reconnects"]
fn a_stop_in_the_middle_is_no_end() {
    let _serial = serial();
    for between in [false, true] {
        let song = song("file", false);
        song.tv(|tv| {
            tv.stops_between_reads = between;
            let media = tv.media.as_mut().unwrap();
            media.position = 10.0;
            media.end = 15.0;
        });
        let starts = song.starts();
        // Stopped, looked at for as long as always, and begun again there.
        let lost = song.until(25.0, |s| {
            assert_eq!(s["current_item"]["id"], "song-one");
            !s["cast"]["auto_reconnect"].is_null()
        });
        let at = lost["cast"]["position"].as_f64().unwrap();
        assert!((12.0..16.0).contains(&at), "{between} {at}");
        let last = attempts().pop().unwrap();
        assert_eq!(last["rejection"], "not_at_end", "{last}");
        song.until(20.0, |_| song.starts() == starts + 1);
        assert_eq!(song.host.snapshot()["current_item"]["id"], "song-one");
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn other_orders_of_the_answers_at_the_end() {
    let _serial = serial();
    // It says STOPPED and still names the end.
    for (mode, l1) in [("live", false), ("file", true)] {
        let song = plays_out(mode, l1);
        song.tv(|tv| tv.keeps_time_at_end = true);
        let starts = song.starts();
        goes_on(&song, 20.0, starts);
    }
    // Somebody takes the next song while the receiver still answers, first the
    // question for its position and then the one that is asked again.
    for asked in [0, 1] {
        let song = plays_out("file", false);
        song.tv(|tv| {
            tv.stops_between_reads = true;
            tv.response_delay = Duration::from_millis(1000);
        });
        song.until(12.0, |_| {
            song.tv(|tv| tv.over_after.is_some())
                && asked_when_over(&song, "GetTransportInfo") == asked
        });
        let generation = song.host.snapshot()["playback_generation"].clone();
        song.host
            .post(
                "/api/player/next",
                json!({"playback_generation":generation}),
            )
            .unwrap();
        song.tv(|tv| {
            tv.response_delay = Duration::ZERO;
            tv.stops_between_reads = false;
        });
        song.sings("song-two");
        song.once("song-one");
        let from = Instant::now();
        while from.elapsed() < Duration::from_secs(5) {
            assert_eq!(song.host.snapshot()["current_item"]["id"], "song-two");
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Its two answers belong to two apps. The end of the other one is no end of
/// the song, however near that was.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn another_app_between_two_answers_ends_no_song() {
    let _serial = serial();
    for mode in ["live", "file"] {
        let song = song(mode, false);
        song.tv(|tv| {
            tv.stops_between_reads = true;
            tv.taken_between = true;
        });
        if mode == "file" {
            song.play_until(4.0);
        }
        song.until(END + 10.0, |_| song.tv(|tv| tv.state == "STOPPED"));
        song.until(12.0, |s| {
            assert_eq!(s["current_item"]["id"], "song-one");
            s["cast"]["phase"] == "recovering"
        });
        assert!(
            attempts()
                .iter()
                .all(|attempt| attempt["accepted"] == false)
        );
    }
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
