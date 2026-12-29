// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Pause, seek and other songs during a composited cast, as the receiver
//! gets them: its own Pause and Play, a new address, or nothing at all.
use super::endpoint::{count, start_show};
use super::live_pause::{assert_contiguous, support};
use super::show_link::eventually;
use super::show_state::{SmallShow, SystemEncoder, position, seek, use_songs_that_fit};
use super::*;
use crate::app_state::cast::LivePause;
use crate::dlna::cast_http::diagnostic_fixture;

const COMPOSITED: &str = "composited";
const TRANSITIONS: &str = "transitions";
const PICTURES: [&str; 2] = [COMPOSITED, TRANSITIONS];

/// A cast on a receiver that keeps time, begun at twelve seconds of a song of
/// thirty. `actions` holds what it was told since then.
struct Tv {
    host: Host,
    receiver: Receiver,
    uri: String,
    _encoder: Option<SystemEncoder>,
    _small: SmallShow,
}
impl Tv {
    fn new(picture: &str) -> Self {
        Self::in_room(picture, false)
    }
    fn in_room(picture: &str, room: bool) -> Self {
        let small = SmallShow::new();
        let encoder = (picture == TRANSITIONS).then(SystemEncoder::new);
        let host = Host::with_duration(30);
        use_songs_that_fit(&host);
        host.post("/api/player/advance-delay", json!({"delay_seconds":0}))
            .unwrap();
        let (receiver, uri) = start_show(&host, picture, room, false);
        // It really shows the song before anybody touches anything.
        host.wait(|s| position(s) > 12.3 && s["current_item_started"] == true);
        receiver.state.lock().unwrap().actions.clear();
        Self {
            host,
            receiver,
            uri,
            _encoder: encoder,
            _small: small,
        }
    }
    /// What it was told to do since the start, or since the last call.
    fn told(&self) -> Vec<String> {
        const COMMANDS: [&str; 5] = ["Pause", "Play", "Seek", "SetAVTransportURI", "Stop"];
        let actions = std::mem::take(&mut self.receiver.state.lock().unwrap().actions);
        let known = |action: &String| COMMANDS.contains(&action.as_str());
        actions.into_iter().filter(known).collect()
    }
    fn address(&self) -> String {
        self.receiver.state.lock().unwrap().uri.clone().unwrap()
    }
    fn bytes(&self) -> u64 {
        self.receiver.state.lock().unwrap().bytes
    }
    fn set(&self, change: impl FnOnce(&mut ReceiverState)) {
        change(&mut self.receiver.state.lock().unwrap());
    }
    /// The receiver fetches the next address only when this is dropped.
    fn hold_next_pull(&self) -> std::sync::mpsc::Sender<()> {
        let (release, gate) = std::sync::mpsc::channel();
        self.set(|r| r.next_pull_gate = Some(gate));
        release
    }
    fn command(&self, action: &str) -> Value {
        let generation = self.host.snapshot()["playback_generation"].clone();
        press(
            &self.host,
            json!({"action":action,"playback_generation":generation}),
        );
        self.host.wait(|s| s["cast"]["busy"] == false)
    }
    /// A request whose download is complete as soon as it is in the list.
    fn add(&self, id: &str) {
        self.host.queue_song(id, 30);
        self.download(id);
    }
    fn download(&self, id: &str) {
        let made = self.host.context.directory.join("fitting.mp4");
        let sound = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures/audio-30s.m4a");
        self.host.cache_files(id, false, [&made, &sound]);
    }
    /// The Host is at the target at once, and stays there until it is played.
    fn seek(&self, target: f64) {
        seek(&self.host, target);
        self.host.wait(|s| position(s) == target);
    }
    fn wait_for_sound(&self, at: f64) -> Value {
        self.host.wait(|s| position(s) > at)
    }
    /// The controls of the present output, newest last.
    fn controls(&self) -> Vec<Value> {
        output()["composite_controls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }
    fn control(&self, kind: &str) -> Value {
        eventually(kind, || {
            self.controls().last().is_some_and(|c| c["kind"] == kind)
        });
        self.controls().pop().unwrap()
    }
}
fn output() -> Value {
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    trace.report().diagnostics()["cast"]["output"].clone()
}
/// Every address of this connection and how it ended, for a failure message.
fn addresses() -> String {
    let mut outputs = recent_outputs();
    outputs.push(output());
    for output in outputs.iter_mut().filter_map(Value::as_object_mut) {
        output.retain(|_, fact| !fact.is_null() && fact.as_array().is_none_or(|a| a.len() < 9));
    }
    json!(outputs).to_string()
}
/// Like a finger on a button that is off for a moment.
fn press(host: &Host, body: Value) {
    eventually("the Host takes the press", || {
        match host.post("/api/cast/command", body.clone()) {
            Ok(_) => true,
            Err(error) => {
                assert_eq!(error.code, "cast_busy");
                false
            }
        }
    });
}
fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}
const NEW_ADDRESS: [&str; 3] = ["Stop", "SetAVTransportURI", "Play"];

// ---- pause ----

#[test]
#[ignore = "real composited cast and loopback receiver, long pauses"]
fn a_pause_is_the_receivers_own_and_costs_the_stream_nothing() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        tv.set(|r| r.captured_ts = Some(Vec::new()));
        thread::sleep(Duration::from_secs(1));
        let paused = tv.command("pause");
        assert_eq!(paused["cast"]["is_paused"], true);
        assert_eq!(paused["media_output"]["status"], "paused");
        assert_eq!(tv.told(), ["Pause"], "{picture}");
        let point = position(&paused);
        thread::sleep(Duration::from_millis(500));
        let captured = |tv: &Tv| {
            let state = tv.receiver.state.lock().unwrap();
            state.captured_ts.as_ref().unwrap().len()
        };
        let (sent, boundary) = (tv.bytes(), captured(&tv));
        // Longer than the lead, than a generator may be late and than the
        // answers of a silent receiver may take.
        thread::sleep(Duration::from_secs(13));
        let held = tv.host.snapshot();
        assert_eq!(tv.bytes(), sent, "{picture}: the stream waits as well");
        assert_eq!(position(&held), point, "{picture}");
        assert_eq!(held["cast"]["phase"], "active");
        assert_eq!(held["cast"]["error_code"], Value::Null);
        let went_on = Instant::now();
        assert_eq!(tv.command("play")["cast"]["is_paused"], false);
        assert_eq!(tv.told(), ["Play"], "{picture}");
        let resumed = tv.control("resume");
        let now = tv.wait_for_sound(point + 1.0);
        let real = went_on.elapsed().as_secs_f64();
        assert!(position(&now) < point + real + 0.6, "{picture}: no jump");
        let ts = tv.receiver.state.lock().unwrap().captured_ts.take();
        assert_contiguous(&ts.unwrap(), boundary);
        assert_eq!(tv.address(), tv.uri);
        assert_eq!(tv.told(), [""; 0]);
        // Nothing was drawn, cut or late.
        let timing = &output()["composite_timing"];
        assert_eq!(timing["segments_finished"], 0, "{picture}: {timing}");
        assert!(timing["min_lead_ms"].as_i64() > Some(0), "{timing}");
        let controls = tv.controls();
        assert_eq!(controls.len(), 2, "{controls:?}");
        for (control, kind) in [(&controls[0], "pause"), (&resumed, "resume")] {
            assert_eq!(control["kind"], kind);
            assert_eq!(control["way"], "receiver_command");
            assert!(control["confirmed_ms"].as_u64() < Some(4_000), "{control}");
            // This receiver's RelTime does not move.
            assert_eq!(control["receiver_lag_ms"], Value::Null);
        }
        let key = tv.host.snapshot()["cast"]["selected"].clone();
        assert_eq!(support(key.as_str().unwrap()), LivePause::InPlace);
    }
}

/// The countdown between two songs is output time: it stands with the
/// receiver, and the queue moves that much later.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_countdown_waits_for_a_paused_receiver() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    tv.host
        .post("/api/player/advance-delay", json!({"delay_seconds":6}))
        .unwrap();
    seek(&tv.host, 28.0);
    let ended = || {
        let state = with_app(|app| app.native_core_snapshot()).unwrap();
        state.session_played.iter().any(|e| e.ended_at.is_some())
    };
    eventually("the end of the song", ended);
    // The receiver is that much behind what was generated.
    thread::sleep(Duration::from_millis(3_500));
    tv.command("pause");
    tv.told();
    thread::sleep(Duration::from_secs(6));
    assert_eq!(tv.host.snapshot()["current_item"]["id"], "song-one");
    let went_on = Instant::now();
    tv.command("play");
    tv.host.wait(|s| s["current_item"]["id"] == "song-two");
    let left = went_on.elapsed();
    assert!(left > Duration::from_millis(800), "{left:?} were left");
    tv.wait_for_sound(0.5);
    assert_eq!(tv.told(), ["Play"], "the songs follow in one stream");
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_refused_pause_is_drawn_and_learned() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        let key = tv.host.snapshot()["cast"]["selected"].clone();
        let known = || support(key.as_str().unwrap());
        tv.set(|r| r.fault_on = Some("Pause"));
        for (round, asked) in [(1, true), (2, true), (3, false)] {
            assert_eq!(tv.command("pause")["cast"]["is_paused"], true);
            assert_eq!(tv.told(), vec!["Pause"; usize::from(asked)], "{round}");
            let control = tv.control("pause");
            assert_eq!(control["way"], "in_stream");
            assert_eq!(control["confirmed_ms"], Value::Null);
            // The picture arrives after the lead and the receiver's buffer.
            thread::sleep(Duration::from_millis(4_500));
            let point = position(&tv.host.snapshot());
            thread::sleep(Duration::from_millis(700));
            assert_eq!(position(&tv.host.snapshot()), point, "{picture} {round}");
            tv.command("play");
            assert_eq!(tv.control("resume")["way"], "in_stream");
            tv.wait_for_sound(point + 0.4);
            assert_eq!(tv.told(), [""; 0], "{picture} {round}");
        }
        assert_eq!(known(), LivePause::Rebuild);
        assert_eq!(tv.address(), tv.uri);
    }
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn an_unconfirmed_pause_is_drawn_and_not_learned() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    let key = tv.host.snapshot()["cast"]["selected"].clone();
    tv.set(|r| r.ignore_pause = true);
    let asked = Instant::now();
    assert_eq!(tv.command("pause")["cast"]["is_paused"], true);
    assert!(asked.elapsed() >= Duration::from_secs(4));
    // It may stand still after all, and has to read the picture.
    assert_eq!(tv.told(), ["Pause", "Play"]);
    assert_eq!(output()["live_pause"]["fallback"], "no_confirmation");
    assert_eq!(output()["live_pause"]["method"], "still_picture");
    thread::sleep(Duration::from_millis(4_500));
    let point = position(&tv.host.snapshot());
    thread::sleep(Duration::from_millis(700));
    assert_eq!(position(&tv.host.snapshot()), point);
    assert_eq!(support(key.as_str().unwrap()), LivePause::Unknown);
    tv.command("play");
    tv.wait_for_sound(point + 0.4);
    assert_eq!(tv.address(), tv.uri);
}

#[test]
#[ignore = "real composited cast and loopback receiver, two minutes of pause"]
fn a_long_pause_goes_on_as_a_still_picture_at_the_same_place() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    tv.set(|r| r.pull_timeout = Some(Duration::from_secs(300)));
    tv.seek(8.0);
    tv.wait_for_sound(8.3);
    let uri = tv.address();
    tv.told();
    let point = position(&tv.command("pause"));
    thread::sleep(Duration::from_secs(118));
    assert_eq!(tv.told(), ["Pause"]);
    eventually("the limit", || tv.address() != uri);
    let held = tv
        .host
        .wait(|s| s["cast"]["busy"] == false && s["cast"]["receiver_state"] == "playing");
    assert_eq!(held["cast"]["is_paused"], true);
    thread::sleep(Duration::from_secs(4));
    assert_eq!(tv.told(), NEW_ADDRESS);
    assert_eq!(position(&tv.host.snapshot()), point, "still there");
    let sent = tv.bytes();
    thread::sleep(Duration::from_secs(1));
    assert!(tv.bytes() > sent, "it reads the picture");
    tv.command("play");
    let on = tv.wait_for_sound(point + 0.4);
    assert!(position(&on) < point + 2.0);
    assert_eq!(tv.told(), [""; 0]);
}

/// The person at the television pauses and goes on there; the Host shows where
/// it stands and says nothing to it.
#[test]
#[ignore = "real composited cast and loopback receiver with a clock"]
fn a_pause_at_the_television_pauses_the_host_there() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        // A new address, because its clock counts from the beginning of one.
        tv.set(|r| {
            r.media = Some(Media {
                end: 600.0,
                position: 0.0,
                at: Instant::now(),
                pauses: Vec::new(),
                stops: Vec::new(),
                ended: 0,
            });
            r.millisecond_rel_time = true;
        });
        tv.seek(4.0);
        tv.wait_for_sound(10.0);
        let uri = tv.address();
        thread::sleep(Duration::from_millis(1_500));
        tv.told();
        let shown = || {
            let mut state = tv.receiver.state.lock().unwrap();
            state.tick("");
            4.0 + state.media.as_ref().unwrap().position
        };
        let stood = {
            let at = shown();
            tv.set(|r| r.state = "PAUSED_PLAYBACK");
            at
        };
        let paused = tv.host.wait(|s| s["cast"]["is_paused"] == true);
        assert!(
            (position(&paused) - stood).abs() < 0.7,
            "{picture}: {} instead of {stood}",
            position(&paused)
        );
        let noted = tv.control("receiver_pause");
        assert_eq!(noted["way"], Value::Null);
        assert!(noted["receiver_lag_ms"].is_u64(), "{noted}");
        thread::sleep(Duration::from_secs(3));
        assert_eq!(position(&tv.host.snapshot()), position(&paused));
        tv.set(|r| r.tick(""));
        tv.set(|r| r.state = "PLAYING");
        tv.host.wait(|s| s["cast"]["is_paused"] == false);
        assert_eq!(tv.control("receiver_resume")["way"], Value::Null);
        assert_eq!(tv.told(), [""; 0], "{picture}: it did it all itself");
        thread::sleep(Duration::from_millis(1_200));
        let (host, real) = (position(&tv.host.snapshot()), shown());
        assert!(
            (host - real).abs() < 1.2,
            "{picture}: {host} instead of {real}"
        );
        // The Host can end a pause that began there.
        tv.set(|r| r.tick(""));
        tv.set(|r| r.state = "PAUSED_PLAYBACK");
        tv.host.wait(|s| s["cast"]["is_paused"] == true);
        tv.command("play");
        assert_eq!(tv.told(), ["Play"]);
        assert_eq!(tv.address(), uri);
    }
}

/// Someone leaves the player on the television during a pause: nothing starts
/// there again until the Host is to play.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_receiver_that_is_left_during_a_pause_stays_alone() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    let point = position(&tv.command("pause"));
    tv.set(|r| r.state = "STOPPED");
    tv.told();
    thread::sleep(Duration::from_secs(5));
    let left = tv.host.snapshot();
    assert_eq!(tv.told(), [""; 0]);
    assert_eq!(left["cast"]["is_paused"], true);
    assert_eq!(left["cast"]["error_code"], Value::Null);
    assert_eq!(position(&left), point);
    tv.command("play");
    let on = tv.wait_for_sound(point + 0.3);
    assert!(position(&on) < point + 2.0);
    assert_eq!(tv.told(), NEW_ADDRESS);
}

/// What was changed during a pause is heard at once, as with pure media.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_change_during_a_pause_begins_with_play() {
    let _serial = serial();
    let tv = Tv::new(TRANSITIONS);
    let point = position(&tv.command("pause"));
    seek(&tv.host, 5.0);
    let sought = tv.host.wait(|s| position(s) == 5.0);
    assert_eq!(sought["cast"]["is_paused"], true);
    thread::sleep(Duration::from_millis(1_500));
    // The receiver keeps its picture, and the Host the target.
    assert_eq!(tv.told(), ["Pause"]);
    assert_eq!(position(&tv.host.snapshot()), 5.0);
    seek(&tv.host, 20.0);
    tv.host.wait(|s| position(s) == 20.0);
    tv.command("play");
    let on = tv.wait_for_sound(20.3);
    assert!(position(&on) < 22.0, "{point}");
    assert_eq!(tv.told(), NEW_ADDRESS);
    let uri = tv.address();
    let point = position(&tv.command("pause"));
    tv.host
        .post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    tv.command("play");
    let on = tv.wait_for_sound(point + 0.3);
    assert!(position(&on) < point + 2.0);
    assert_ne!(tv.address(), uri);
    assert_eq!(output()["entered_by"], "restart");
}

// ---- another address ----

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_seek_begins_at_its_target_under_a_new_address() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::in_room(picture, true);
        let before = tv.host.snapshot();
        // Fetched late, and nobody plays before that.
        let held = tv.hold_next_pull();
        seek(&tv.host, 21.3);
        let mut seen = Vec::new();
        for _ in 0..50 {
            let s = tv.host.snapshot();
            seen.push((position(&s), s["player_status"]["is_paused"] == true));
            assert_eq!(s["cast"]["connected"], true);
            assert_eq!(s["cast"]["owns_playback"], true);
            thread::sleep(Duration::from_millis(30));
        }
        // From the first answer on, and the page's own clock waits there.
        let at = seen.iter().position(|(at, _)| *at == 21.3).unwrap();
        assert!(at < 5, "{picture}: {seen:?}");
        assert!(
            seen[at..].iter().all(|(at, waits)| *at == 21.3 && *waits),
            "{seen:?}"
        );
        drop(held);
        let on = tv.wait_for_sound(21.6);
        assert!(position(&on) < 23.0);
        assert_eq!(tv.told(), NEW_ADDRESS, "{picture}");
        assert_ne!(tv.address(), tv.uri);
        for field in ["playback_generation", "queue_version"] {
            assert_eq!(on[field], before[field]);
        }
        let connection = &before["cast_connection"]["output"]["target_room_id"];
        assert_eq!(
            &on["cast_connection"]["output"]["target_room_id"],
            connection
        );
        assert_eq!(tv.receiver.state.lock().unwrap().releases, 0);
        let control = tv.control("seek");
        assert_eq!(control["way"], "new_address");
        assert!(control["confirmed_ms"].as_u64() > Some(1_400), "{control}");
        assert_eq!(output()["entered_by"], "restart");
        // It is one play of the song.
        let state = with_app(|app| app.native_core_snapshot()).unwrap();
        assert_eq!(state.session_played.len(), 1);
    }
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn quick_presses_lead_to_one_new_address() {
    let _serial = serial();
    let tv = Tv::new(TRANSITIONS);
    for target in [3.0, 17.0, 6.0, 23.0] {
        seek(&tv.host, target);
        thread::sleep(Duration::from_millis(120));
    }
    let on = tv.wait_for_sound(23.3);
    assert!(position(&on) < 25.0);
    assert_eq!(tv.told(), NEW_ADDRESS);
    // One that comes while the receiver is asked to fetch replaces it.
    tv.set(|r| r.set_reply_delay = Duration::from_millis(800));
    seek(&tv.host, 4.0);
    eventually("the first address", || {
        count(&tv.receiver, "SetAVTransportURI") == 1
    });
    seek(&tv.host, 9.0);
    let on = tv.wait_for_sound(9.3);
    assert!(position(&on) < 11.5);
    assert_eq!(count(&tv.receiver, "SetAVTransportURI"), 2);
    tv.set(|r| r.set_reply_delay = Duration::ZERO);
    tv.told();
    // Two songs on, and nobody saw the one in between.
    tv.command("next");
    tv.command("next");
    tv.host
        .wait(|s| s["current_item"]["id"] == "song-three" && position(s) > 0.3);
    assert_eq!(tv.told(), NEW_ADDRESS);
    let state = with_app(|app| app.native_core_snapshot()).unwrap();
    let played = state.session_played.iter().map(|e| e.item_id.as_str());
    assert_eq!(played.collect::<Vec<_>>(), ["song-one", "song-three"]);
}

/// Several steps of the pitch or the delay are one break, about a second after
/// the last of them, and the song goes on where it would have been by then.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn another_pitch_or_delay_begins_one_new_address() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        let delay = |ms: i32| json!({"type":"adjust","delta_ms":ms});
        let steps = [1, 2, 3].map(|step| json!({ "key_shift": step }));
        for (path, steps) in [
            ("/api/player/key-shift", steps),
            ("/api/player/av-delay-action", [50; 3].map(delay)),
        ] {
            let before = (position(&tv.host.snapshot()), Instant::now());
            let uri = tv.address();
            for step in steps {
                tv.host.post(path, step).unwrap();
                thread::sleep(Duration::from_millis(250));
            }
            assert_eq!(tv.told(), [""; 0], "{picture}: somebody still turns it");
            eventually("a new address", || tv.address() != uri);
            let control = tv.control("adjust");
            assert_eq!(control["way"], "new_address", "{picture}: {control}");
            // The Host waits at the target until the receiver plays there.
            let target = position(&tv.host.snapshot());
            let on = tv.wait_for_sound(target + 0.3);
            let late = position(&on) - before.0 - before.1.elapsed().as_secs_f64();
            assert!((-2.0..1.0).contains(&late), "{picture}: {late}");
            assert_eq!(tv.told(), NEW_ADDRESS, "{picture} {path}");
            // Its own stream has it from the beginning: nothing more follows.
            thread::sleep(Duration::from_millis(1_500));
            assert_eq!(tv.told(), [""; 0], "{picture} {path}");
        }
        // The volume and the track are made into the stream, and so is a delay
        // that is to change gradually.
        tv.host
            .post("/api/player/volume", json!({"volume_percent": 60}))
            .unwrap();
        thread::sleep(Duration::from_millis(1_200));
        assert_eq!(tv.told(), [""; 0], "{picture}: volume");
        tv.host
            .post("/api/player/output", json!({"offset_mode": "gradual"}))
            .unwrap();
        tv.host
            .post("/api/player/av-delay-action", delay(-50))
            .unwrap();
        thread::sleep(Duration::from_millis(1_200));
        tv.host
            .post("/api/player/output", json!({"offset_mode": "splice"}))
            .unwrap();
        thread::sleep(Duration::from_millis(1_200));
        assert_eq!(tv.told(), [""; 0], "{picture}: gradual");
        // It is one play of the song.
        let state = with_app(|app| app.native_core_snapshot()).unwrap();
        assert_eq!(state.session_played.len(), 1);
    }
}

/// A pause on the way to another address holds at once for the Host, and for
/// the receiver as soon as it plays.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_pause_before_the_receiver_plays_waits_for_it() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        let held = tv.hold_next_pull();
        tv.seek(20.0);
        let asked = Instant::now();
        let paused = tv.command("pause");
        assert!(asked.elapsed() < Duration::from_millis(700), "{picture}");
        assert_eq!(paused["cast"]["is_paused"], true);
        assert_eq!(position(&paused), 20.0);
        // Nobody plays before the receiver has read anything.
        thread::sleep(Duration::from_millis(700));
        assert_eq!(position(&tv.host.snapshot()), 20.0);
        drop(held);
        tv.host.wait(|s| s["cast"]["receiver_state"] == "paused");
        assert_eq!(tv.told(), [&NEW_ADDRESS[..], &["Pause"]].concat());
        let point = position(&tv.host.snapshot());
        assert!((20.0..21.5).contains(&point), "{picture}: {point}");
        tv.command("play");
        let on = tv.wait_for_sound(point + 0.3);
        assert!(position(&on) < point + 2.0);
        assert_eq!(tv.told(), ["Play"], "{picture}");
    }
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn another_song_by_hand_begins_a_new_address_with_its_countdown() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        let shown_after = |delay: i64, choose: &dyn Fn()| {
            tv.host
                .post("/api/player/advance-delay", json!({"delay_seconds":delay}))
                .unwrap();
            let before = tv.host.snapshot();
            tv.told();
            choose();
            let changed = |s: &Value| s["playback_generation"] != before["playback_generation"];
            tv.host.wait(changed);
            let changed_at = Instant::now();
            // The page's own clock waits at the beginning.
            let chosen = tv.host.wait(|s| s["player_status"]["is_paused"] == true);
            assert!(changed_at.elapsed() < Duration::from_millis(500));
            assert_eq!(chosen["player_status"]["current_time"], 0.0, "{picture}");
            eventually("the address", || {
                count(&tv.receiver, "SetAVTransportURI") == 1 && count(&tv.receiver, "Play") == 1
            });
            let fetched = Instant::now();
            tv.wait_for_sound(0.2);
            let took = fetched.elapsed();
            assert_eq!(tv.told(), NEW_ADDRESS, "{picture}");
            assert_eq!(tv.control("change")["way"], "new_address");
            (chosen["current_item"]["id"].clone(), took)
        };
        let (song, took) = shown_after(0, &|| drop(tv.command("next")));
        assert_eq!(song, "song-two");
        assert!(took < Duration::from_millis(2_500), "{picture}: {took:?}");
        assert_eq!(output()["entered_by"], "manual_next");
        // The interval, and half a second before and after it.
        let (song, took) = shown_after(3, &|| drop(tv.command("next")));
        assert_eq!(song, "song-three");
        assert!(took > Duration::from_millis(3_900), "{picture}: {took:?}");
        assert!(took < Duration::from_millis(6_500), "{picture}: {took:?}");
        // A choice in the list, and the song that takes a removed one's place.
        for id in ["late-one", "late-two"] {
            tv.add(id);
        }
        let (song, _) = shown_after(0, &|| {
            tv.host
                .post("/api/playlist/play-now", json!({"item_id":"late-two"}))
                .unwrap();
        });
        assert_eq!(song, "late-two");
        assert_eq!(output()["entered_by"], "manual_select");
        let (song, _) = shown_after(0, &|| {
            tv.host
                .post("/api/playlist/remove", json!({"item_id":"late-two"}))
                .unwrap();
        });
        assert_eq!(song, "late-one");
    }
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn songs_that_follow_each_other_stay_in_one_stream() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        tv.host
            .post("/api/player/advance-delay", json!({"delay_seconds":1}))
            .unwrap();
        seek(&tv.host, 24.0);
        tv.wait_for_sound(24.2);
        let uri = tv.address();
        tv.told();
        tv.host
            .wait(|s| s["current_item"]["id"] == "song-two" && position(s) > 0.5);
        assert_eq!(tv.told(), [""; 0], "{picture}: {}", addresses());
        assert_eq!(tv.address(), uri);
        // Pausing the second song is still about the same address.
        tv.command("pause");
        tv.command("play");
        assert_eq!(tv.told(), ["Pause", "Play"]);
    }
}

/// An empty queue has nothing that a request could cut off.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn the_first_song_after_an_empty_queue_follows_the_waiting_screen() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    for id in ["song-two", "song-three"] {
        tv.host
            .post("/api/playlist/remove", json!({"item_id":id}))
            .unwrap();
    }
    // The queue moves on when the end is sent, some seconds early.
    seek(&tv.host, 24.0);
    tv.wait_for_sound(24.2);
    let uri = tv.address();
    tv.told();
    tv.host.wait(|s| s["current_item"].is_null());
    thread::sleep(Duration::from_secs(1));
    tv.add("late-one");
    tv.host
        .wait(|s| s["current_item"]["id"] == "late-one" && position(s) > 0.3);
    assert_eq!(tv.told(), [""; 0], "{}", addresses());
    assert_eq!(tv.address(), uri);
}

/// The queue came to it, or the queue was empty: it has nothing on the screen
/// yet that its arrival could cut off.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_song_that_arrives_late_follows_its_waiting_screen() {
    let _serial = serial();
    for picture in PICTURES {
        let tv = Tv::new(picture);
        for id in ["song-two", "song-three"] {
            tv.host
                .post("/api/playlist/remove", json!({"item_id":id}))
                .unwrap();
        }
        for (id, asked_before) in [("late-one", true), ("late-two", false)] {
            if asked_before {
                tv.host.queue_song(id, 30);
            }
            seek(&tv.host, 24.0);
            tv.wait_for_sound(24.2);
            let uri = tv.address();
            tv.told();
            if !asked_before {
                tv.host.wait(|s| s["current_item"].is_null());
                tv.host.queue_song(id, 30);
            }
            tv.host.wait(|s| s["current_item"]["id"] == id);
            thread::sleep(Duration::from_millis(1_500));
            tv.download(id);
            tv.host
                .wait(|s| s["current_item"]["id"] == id && position(s) > 0.3);
            assert_eq!(tv.told(), [""; 0], "{picture} {id}: {}", addresses());
            assert_eq!(tv.address(), uri);
        }
    }
}

/// Today's rule for a start, and the receiver is known from then on.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn an_address_that_nobody_fetches_goes_back_to_the_host_and_is_remembered() {
    let _serial = serial();
    let tv = Tv::in_room(COMPOSITED, true);
    tv.set(|r| r.no_pull = true);
    seek(&tv.host, 20.0);
    let back = tv.host.wait(|s| s["cast"]["output_enabled"] == false);
    assert_eq!(back["cast"]["connected"], true);
    assert_eq!(back["cast"]["error_code"], "cast_receiver_stalled");
    assert_eq!(back["cast"]["resume"]["position"], 20.0);
    assert_eq!(back["cast"]["resume"]["is_paused"], false);
    assert!(back["cast"]["auto_reconnect"].is_null());
    eventually("a last Stop", || count(&tv.receiver, "Stop") == 3);
    let told = tv.told();
    assert_eq!(told[..6], [NEW_ADDRESS, NEW_ADDRESS].concat(), "one repeat");
    assert_eq!(tv.receiver.state.lock().unwrap().releases, 0);
    // The same connection takes the cast again, and later changes stay in it.
    tv.set(|r| r.no_pull = false);
    tv.host
        .post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    tv.host.wait(|s| {
        s["media_output"]["pipeline_level"] == "L2" && s["media_output"]["status"] == "streaming"
    });
    let uri = tv.address();
    tv.told();
    seek(&tv.host, 5.0);
    let sought = tv.host.wait(|s| position(s) == 5.0);
    assert_eq!(sought["cast"]["busy"], false);
    // It stays there until the receiver has it.
    thread::sleep(Duration::from_millis(1_200));
    assert_eq!(position(&tv.host.snapshot()), 5.0);
    tv.wait_for_sound(5.3);
    assert_eq!(tv.control("seek")["way"], "in_stream");
    tv.command("next");
    tv.host
        .wait(|s| s["current_item"]["id"] == "song-two" && position(s) > 0.3);
    assert_eq!(tv.controls().pop().unwrap()["kind"], "change");
    // A pause is no change of address.
    tv.command("pause");
    seek(&tv.host, 9.0);
    tv.command("play");
    tv.wait_for_sound(9.3);
    assert_eq!(tv.told(), ["Pause", "Play"]);
    assert_eq!(tv.address(), uri);
}

/// The output ends in the middle of everything, and the Host goes on from
/// where the person wanted to be.
#[test]
#[ignore = "real composited cast and loopback receiver"]
fn the_output_can_end_during_every_control() {
    let _serial = serial();
    type Begin = fn(&Tv);
    let states: [(&str, Begin); 4] = [
        ("held", |tv| {
            tv.command("pause");
        }),
        ("resuming", |tv| {
            tv.command("pause");
            tv.set(|r| r.ignore_resume = true);
            tv.command("play");
        }),
        ("seek", |tv| {
            tv.set(|r| r.no_pull = true);
            seek(&tv.host, 20.0);
            eventually("the address", || {
                count(&tv.receiver, "SetAVTransportURI") > 0
            });
        }),
        ("next", |tv| {
            tv.set(|r| r.no_pull = true);
            tv.command("next");
            tv.host.wait(|s| s["current_item"]["id"] == "song-two");
        }),
    ];
    for (n, (name, begin)) in states.into_iter().enumerate() {
        for disconnect in [false, true] {
            let tv = Tv::new(PICTURES[n % 2]);
            begin(&tv);
            let before = tv.host.snapshot();
            let asked = Instant::now();
            let ended = if disconnect {
                tv.host.post("/api/cast/disconnect", json!({})).unwrap();
                tv.host.wait(|s| s["cast"]["phase"] == "idle")
            } else {
                tv.host
                    .post("/api/cast/output", json!({"enabled":false}))
                    .unwrap();
                tv.host
                    .wait(|s| s["cast"]["owns_playback"] == false && s["cast"]["busy"] == false)
            };
            let what = format!("{name}, disconnect {disconnect}");
            assert!(asked.elapsed() < Duration::from_secs(4), "{what}");
            let resume = &ended["cast"]["resume"];
            assert_eq!(resume["item_id"], before["current_item"]["id"], "{what}");
            assert_eq!(resume["is_paused"], name == "held", "{what}");
            let (at, wanted) = (resume["position"].as_f64().unwrap(), position(&before));
            assert!((at - wanted).abs() < 1.5, "{what}: {at}, not {wanted}");
            assert_eq!(ended["cast"]["connected"], !disconnect, "{what}");
            assert_eq!(ended["cast"]["error_code"], Value::Null, "{what}");
            eventually("the receiver is told", || {
                tv.receiver.state.lock().unwrap().state == "STOPPED"
            });
        }
    }
}

/// The network goes away while the receiver stands still, and comes back.
#[test]
#[ignore = "real composited cast and loopback listener"]
fn a_receiver_that_stands_still_survives_a_lost_network() {
    let _serial = serial();
    let tv = Tv::new(TRANSITIONS);
    let point = position(&tv.command("pause"));
    diagnostic_fixture::fail_accept(&tv.uri);
    let lost = tv
        .host
        .wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["position"], point);
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    let back = tv.host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["media_output"]["pipeline_level"] == "L2"
            && s["cast"]["busy"] == false
    });
    assert_eq!(back["cast"]["is_paused"], true);
    assert_eq!(position(&back), point);
    assert_ne!(tv.address(), tv.uri);
    // Lost on the way to another address, it comes back at the target.
    tv.command("play");
    tv.wait_for_sound(point + 0.3);
    tv.set(|r| r.no_pull = true);
    tv.told();
    seek(&tv.host, 20.0);
    eventually("the address", || {
        count(&tv.receiver, "SetAVTransportURI") > 0
    });
    diagnostic_fixture::fail_accept(&tv.address());
    let lost = tv
        .host
        .wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["position"], 20.0);
    tv.set(|r| r.no_pull = false);
    let on = tv.wait_for_sound(20.3);
    assert_eq!(on["media_output"]["pipeline_level"], "L2");
}

// ---- the App leaves the screen ----

fn app_is(tv: &Tv, phase: lifecycle::Phase) {
    lifecycle::Lifecycle(Arc::downgrade(&tv.host.context)).enter(phase, None);
}
const REASON: &str = "composite_off_screen";
fn composes(state: &Value) -> bool {
    let output = &state["media_output"];
    output["pipeline_level"] == "L2" && output["composite_reason"] == Value::Null
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_composed_song_goes_on_by_itself_while_the_app_is_away() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    let (left, at) = (Instant::now(), position(&tv.host.snapshot()));
    app_is(&tv, lifecycle::Phase::Background);
    let state = tv.host.wait(|s| {
        s["media_output"]["composite_reason"] == REASON
            && s["media_output"]["status"] == "streaming"
            && s["cast"]["busy"] == false
            && tv.address() != tv.uri
    });
    let taken = left.elapsed().as_secs_f64();
    assert!(
        taken < 8.0,
        "{taken} s until the receiver has another address"
    );
    assert_ne!(state["media_output"]["pipeline_level"], "L2");
    assert_eq!(state["cast"]["picture"], COMPOSITED, "the choice stays");
    let now = tv.wait_for_sound(at + 1.0);
    assert!(position(&now) < at + left.elapsed().as_secs_f64() + 1.0);
    assert_eq!(now["current_item"]["id"], "song-one");
    // Back on the screen the song stays as it is, and the next one has screens again.
    let pure = tv.address();
    app_is(&tv, lifecycle::Phase::Foreground);
    thread::sleep(Duration::from_secs(2));
    assert_eq!(tv.address(), pure);
    assert_eq!(
        tv.host.snapshot()["media_output"]["composite_reason"],
        REASON
    );
    tv.command("next");
    let state = (tv.host).wait(|s| s["current_item"]["id"] == "song-two" && composes(s));
    assert_ne!(tv.address(), pure);
    assert_eq!(state["cast"]["error_code"], Value::Null);
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_song_that_passes_stays_and_the_next_one_begins_without_its_screen() {
    let _serial = serial();
    let tv = Tv::new(TRANSITIONS);
    tv.host
        .post("/api/player/advance-delay", json!({"delay_seconds":3}))
        .unwrap();
    app_is(&tv, lifecycle::Phase::Background);
    // Nothing of it needs the graphics device.
    let near = tv.wait_for_sound(27.0);
    assert_eq!(tv.address(), tv.uri);
    assert!(composes(&near), "{}", near["media_output"]);
    assert_eq!(tv.told(), [""; 0]);
    // The receiver sees the end before anything else.
    tv.wait_for_sound(29.0);
    assert_eq!(tv.address(), tv.uri);
    let state = tv.host.wait(|s| {
        s["current_item"]["id"] == "song-two" && position(s) > 0.5 && tv.address() != tv.uri
    });
    assert_eq!(state["media_output"]["composite_reason"], REASON);
    assert_eq!(state["cast"]["error_code"], Value::Null);
    let pure = tv.address();
    app_is(&tv, lifecycle::Phase::Foreground);
    tv.command("next");
    (tv.host).wait(|s| s["current_item"]["id"] == "song-three" && composes(s));
    assert_ne!(tv.address(), pure);
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn a_paused_receiver_keeps_its_picture_while_the_app_is_away() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    let paused = tv.command("pause");
    assert_eq!(tv.told(), ["Pause"]);
    app_is(&tv, lifecycle::Phase::Background);
    thread::sleep(Duration::from_secs(4));
    assert_eq!(tv.told(), [""; 0], "it needs nothing new");
    assert_eq!(tv.address(), tv.uri);
    // Somebody plays on from a Remote.
    tv.command("play");
    let state = (tv.host).wait(|s| {
        s["media_output"]["composite_reason"] == REASON && position(s) > position(&paused) + 1.0
    });
    assert_ne!(tv.address(), tv.uri);
    assert_eq!(state["current_item"]["id"], "song-one");
    assert_eq!(state["cast"]["error_code"], Value::Null);
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn an_empty_queue_has_its_screen_again_as_soon_as_the_app_is_back() {
    let _serial = serial();
    let tv = Tv::new(COMPOSITED);
    for id in ["song-two", "song-three"] {
        tv.host
            .post("/api/playlist/remove", json!({"item_id":id}))
            .unwrap();
    }
    seek(&tv.host, 24.0);
    (tv.host).wait(|s| s["current_item"].is_null() && composes(s));
    app_is(&tv, lifecycle::Phase::Background);
    (tv.host).wait(|s| s["media_output"]["composite_reason"] == REASON);
    let left = tv.address();
    app_is(&tv, lifecycle::Phase::Foreground);
    let state = (tv.host).wait(|s| composes(s) && tv.address() != left);
    assert_eq!(state["cast"]["error_code"], Value::Null);
}
