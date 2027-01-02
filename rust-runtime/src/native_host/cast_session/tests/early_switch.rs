// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.
use super::*;
use crate::app_state::cast::LivePause;

/// Length of the 30 second fixtures.
const END: f64 = 30.0;
const COMMANDS: [&str; 5] = ["Pause", "Play", "Seek", "Stop", "SetAVTransportURI"];
const STRANGER: &str = "http://room.invalid/other";

/// A receiver that plays the first of three songs in real time.
struct Stage {
    host: Host,
    receiver: Receiver,
    key: String,
    live: bool,
    _plain: Option<WithoutL1>,
}

impl Stage {
    fn new(mode: &str, l1: bool, delay: u64) -> Self {
        Self::with(mode, l1, delay, |_| {})
    }
    /// `songs` changes the songs before the first of them is cast.
    fn with(mode: &str, l1: bool, delay: u64, songs: impl FnOnce(&Host)) -> Self {
        let plain = (!l1).then(WithoutL1::new);
        let host = Host::with_initial_storage(30, None, true);
        host.use_long_tracks();
        songs(&host);
        host.post("/api/player/advance-delay", json!({"delay_seconds": delay}))
            .unwrap();
        if mode == "file" && l1 {
            // Any edit makes the file a render that grows while it plays.
            host.post("/api/player/key-shift", json!({"key_shift":2}))
                .unwrap();
        }
        let receiver = Self::receiver();
        let renderer = receiver.renderer();
        let key = renderer_key(&renderer);
        host.connect_mode(renderer, mode);
        let stage = Self {
            host,
            receiver,
            key,
            live: mode == "live",
            _plain: plain,
        };
        stage.switch(true);
        let level = if l1 { "L1" } else { "L0" };
        stage.until(20, |s| {
            s["media_output"]["pipeline_level"] == level
                && stage.receiver.state.lock().unwrap().bytes > 0
        });
        stage
    }
    /// The receiver of a karaoke room, which can take it back.
    fn in_room(delay: u64) -> Self {
        let host = Host::with_initial_storage(30, None, true);
        host.use_long_tracks();
        host.post("/api/player/advance-delay", json!({"delay_seconds": delay}))
            .unwrap();
        let receiver = Self::receiver();
        host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
            .unwrap();
        let playing = host.wait(|s| {
            s["media_output"]["room_handoff"]["can_yield"] == true
                && s["cast"]["receiver_state"] == "playing"
                && receiver.state.lock().unwrap().bytes > 0
        });
        let stage = Self {
            host,
            receiver,
            key: playing["cast"]["selected"].as_str().unwrap().into(),
            live: true,
            _plain: None,
        };
        stage.switch(true);
        stage
    }
    fn receiver() -> Receiver {
        let receiver = Receiver::new();
        {
            let mut state = receiver.state.lock().unwrap();
            state.duration = END as u64;
            state.media = Some(Media {
                end: END,
                position: 0.0,
                at: Instant::now(),
                pauses: Vec::new(),
                stops: Vec::new(),
                ended: 0,
            });
        }
        receiver
    }
    fn switch(&self, enabled: bool) {
        loop {
            let revision = self.host.snapshot()["revision"].clone();
            match self.host.post(
                "/api/cast/command",
                json!({"command":"cast.set_device_early_switch","device_key":self.key,
                    "revision":revision,"enabled":enabled}),
            ) {
                Ok(state) => {
                    let row = &state["cast"]["devices"][&self.key];
                    assert_eq!(row["early_switch_enabled"], enabled);
                    assert_eq!(row["early_switch_applicable"], true);
                    return;
                }
                Err(e) => assert_eq!(e.code, "cast_revision_conflict"),
            }
        }
    }
    fn until(&self, seconds: u64, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            let snap = self.host.snapshot();
            if predicate(&snap) {
                return snap;
            }
            assert!(
                Instant::now() < deadline,
                "cast={} current={} switches={:?} commands={:?}",
                snap["cast"],
                snap["current_item"]["id"],
                self.switches(),
                self.commands()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    /// The receiver jumps this far into its song. A stream is not sent any
    /// faster for that, so its receiver would not be believed: see `plays_to`.
    fn at(&self, position: f64) {
        let mut state = self.receiver.state.lock().unwrap();
        let media = state.media.as_mut().unwrap();
        media.position = position;
        media.at = Instant::now();
    }
    /// Gets to `position` of what it plays: a stream in its own time.
    fn plays_to(&self, position: f64) {
        if !self.live {
            return self.at(position);
        }
        self.until(30, |_| {
            let mut state = self.receiver.state.lock().unwrap();
            state.tick("test");
            state.media.as_ref().unwrap().position >= position
        });
    }
    /// Plays on to `position` and stands there for longer than a poll takes. The
    /// last seconds of so short a song would otherwise pass between two polls.
    fn is_seen_at(&self, position: f64) {
        self.plays_to(position);
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(2500) {
            self.at(position);
            thread::sleep(Duration::from_millis(20));
        }
    }
    /// Plays into the last seconds, as every song does. A bare jump leaves no
    /// two readings that advance, and can arrive before the end is measured.
    /// Waits, short of the last seconds, until the Host asks more often.
    fn near_end(&self) {
        self.near_end_from(0.0);
    }
    /// The same for a stream that starts at `origin` of its song.
    fn near_end_from(&self, origin: f64) {
        let start = Instant::now();
        self.media_end(END - origin);
        if self.live {
            return self.plays_to(25.2 - origin);
        }
        self.at(21.0 - origin);
        loop {
            let polls: Vec<_> = self
                .receiver
                .state
                .lock()
                .unwrap()
                .timeline
                .iter()
                .filter_map(|(at, name)| (name == "GetPositionInfo" && *at > start).then_some(*at))
                .collect();
            if let [.., before, last] = polls[..]
                && last - before < Duration::from_secs(1)
            {
                break;
            }
            if start.elapsed() > Duration::from_millis(3800) {
                self.at(24.8 - origin);
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "{:?}",
                self.switches()
            );
            thread::sleep(Duration::from_millis(20));
        }
        self.at(25.2 - origin);
    }
    fn media_end(&self, end: f64) {
        let mut state = self.receiver.state.lock().unwrap();
        state.media.as_mut().unwrap().end = end;
    }
    fn seek(&self, target: f64) {
        let generation = self.host.snapshot()["playback_generation"].clone();
        self.host
            .post(
                "/api/cast/command",
                json!({"action":"seek-absolute","playback_generation":generation,
                    "target_seconds":target}),
            )
            .unwrap();
        self.until(6, |s| s["cast"]["busy"] == false);
    }
    fn other_track(&self) -> Result<Value, ApiError> {
        let item = self.host.snapshot()["current_item"].clone();
        self.host.post(
            "/api/player/audio-variant",
            json!({"item_id":item["id"],"expected_item_incarnation_id":item["item_incarnation_id"],
                    "variant_id":"alternate"}),
        )
    }
    /// The song is over: its file takes no other track, and says so.
    fn track_refused(&self) {
        assert_eq!(self.other_track().unwrap_err().code, "cast_track_pending");
        let snap = self.host.snapshot();
        assert_eq!(snap["cast"]["busy"], false);
        assert_eq!(snap["current_item"]["selected_audio_variant_id"], "p1");
    }
    fn remove(&self, id: &str) {
        self.host
            .post("/api/playlist/remove", json!({"item_id": id}))
            .unwrap();
    }
    fn receiver_says(&self, state: &'static str) {
        self.receiver.state.lock().unwrap().state = state;
    }
    /// Somebody else plays a film there. The receiver answers nobody before
    /// `meanwhile` is over, so that the Host cannot know of it by then.
    fn taken(&self, meanwhile: impl FnOnce(&Host)) {
        let mut state = self.receiver.state.lock().unwrap();
        let media = state.media.as_mut().unwrap();
        media.end = 600.0;
        media.position = 40.0;
        media.at = Instant::now();
        state.state = "PLAYING";
        let ours = state.track_uri.replace(STRANGER.into());
        let ours = ours.expect("the receiver names its media");
        assert!(ours.starts_with("http://127."), "{ours}");
        meanwhile(&self.host);
    }
    /// What the receiver plays is still the film.
    fn left_alone(&self) {
        let state = self.receiver.state.lock().unwrap();
        assert_eq!(state.state, "PLAYING");
        assert_eq!(state.track_uri.as_deref(), Some(STRANGER));
    }
    /// How often the receiver was asked for its position.
    fn asked(&self) -> usize {
        let state = self.receiver.state.lock().unwrap();
        let names = state.timeline.iter().map(|(_, name)| name);
        names.filter(|name| *name == "GetPositionInfo").count()
    }
    fn media<T>(&self, read: impl Fn(&Media) -> T) -> T {
        read(self.receiver.state.lock().unwrap().media.as_ref().unwrap())
    }
    fn timeline(&self) -> Vec<(Instant, String)> {
        let state = self.receiver.state.lock().unwrap();
        let mut timeline = state.timeline.clone();
        timeline.retain(|(_, name)| COMMANDS.contains(&name.as_str()));
        timeline
    }
    fn commands(&self) -> Vec<String> {
        self.timeline().into_iter().map(|(_, name)| name).collect()
    }
    fn count(&self, name: &str) -> usize {
        self.commands().iter().filter(|c| *c == name).count()
    }
    fn switches(&self) -> Vec<Value> {
        recent_outputs()
            .iter()
            .map(|o| o["song_switch"].clone())
            .filter(|s| !s.is_null())
            .collect()
    }
    fn row(&self) -> Value {
        self.host.snapshot()["cast"]["devices"][&self.key].clone()
    }
    /// Plays the last seconds and waits for the gap.
    fn reach_gap(&self) -> Value {
        self.near_end();
        self.until(8, |s| s["cast"]["song_gap"]["state"] == "waiting")
    }
    fn next_song(&self, seconds: u64) -> Value {
        self.until(seconds, |s| {
            s["current_item"]["id"] == "song-two"
                && s["cast"]["busy"] == false
                && s["cast"]["owns_playback"] == true
        })
    }
    /// The queue moved once, and the history knows one play.
    fn settled_once(&self, snap: &Value) {
        assert_eq!(snap["current_item"]["id"], "song-two");
        assert_eq!(snap["playlist"][0]["id"], "song-three");
        assert_eq!(snap["cast"]["song_gap"], Value::Null);
        let played = snap["session_played"].as_array().unwrap();
        let first = played.iter().filter(|p| p["item_id"] == "song-one");
        assert_eq!(first.count(), 1, "{played:?}");
    }
}

fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// What the last song lost: always something, never more than about a second.
fn assert_cut(position: f64) {
    let cut = END - position;
    assert!(cut > 0.0 && cut <= 1.4, "{cut}");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn disabled_preserves_natural_switch() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for mode in ["file", "live"] {
        let receiver = Receiver::new();
        let host = Host::with_duration(30);
        host.use_long_media();
        receiver.state.lock().unwrap().duration = 30;
        host.connect_mode(receiver.renderer(), mode);
        let polls = || {
            let state = receiver.state.lock().unwrap();
            state
                .timeline
                .iter()
                .filter_map(|(at, name)| (name == "GetPositionInfo").then_some(*at))
                .collect::<Vec<_>>()
        };
        let before = polls().len();
        for (i, position) in [26, 28, 29].into_iter().enumerate() {
            {
                let mut s = receiver.state.lock().unwrap();
                s.track_uri = s.uri.clone();
                s.position = position;
            }
            host.wait(|_| polls().len() > before + i);
        }
        receiver.state.lock().unwrap().state = "STOPPED";
        host.wait(|s| {
            s["current_item"]["id"] == "song-two"
                && s["cast"]["busy"] == false
                && receiver.state.lock().unwrap().set_uris.len() == 2
        });
        let times = polls();
        let state = receiver.state.lock().unwrap();
        let base = state.timeline[0].0;
        let mut commands = vec![];
        for (at, name) in &state.timeline {
            eprintln!("{mode} {} {name}", at.duration_since(base).as_millis());
            if matches!(
                name.as_str(),
                "Pause" | "Play" | "Stop" | "SetAVTransportURI"
            ) {
                commands.push(name.as_str());
            }
        }
        assert_eq!(commands, ["Stop", "SetAVTransportURI", "Play"].repeat(2));
        for pair in times[before..before + 4].windows(2) {
            assert!((1.9..3.0).contains(&pair[1].duration_since(pair[0]).as_secs_f64()));
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn measured_intervals_and_one_commit() {
    let _serial = serial();
    for (mode, l1, delay) in [
        ("file", true, 5),
        ("file", false, 5),
        ("live", true, 5),
        ("live", false, 5),
        ("file", true, 0),
        ("file", false, 0),
        ("live", true, 0),
        ("live", false, 0),
        ("live", true, 30),
    ] {
        let stage = Stage::new(mode, l1, delay);
        let started = stage.commands().len();
        stage.near_end();
        if delay > 0 {
            let gap = stage.until(8, |s| s["cast"]["song_gap"]["state"] == "waiting");
            let gap = &gap["cast"]["song_gap"];
            assert_eq!(gap["next_item_id"], "song-two");
            assert_eq!(gap["remaining_seconds"], delay);
            let left = stage.until(delay, |s| {
                s["cast"]["song_gap"]["remaining_seconds"].as_u64() < Some(delay)
            });
            assert_eq!(left["cast"]["is_paused"], false);
            assert_eq!(left["current_item"]["id"], "song-one");
        }
        let snap = stage.next_song(delay + 10);
        stage.settled_once(&snap);
        let timeline = &stage.timeline()[started..];
        let commands: Vec<_> = timeline.iter().map(|(_, name)| name.as_str()).collect();
        let start = ["Stop", "SetAVTransportURI", "Play"];
        let expected = if delay > 0 {
            [&["Pause"][..], &start].concat()
        } else {
            start.to_vec()
        };
        assert_eq!(commands, expected, "{mode} {l1} {delay}");
        // The receiver never reached the end of the first song by itself.
        assert_eq!(stage.media(|m| m.ended), 0);
        let last = if delay > 0 {
            let waited = timeline[1].0.duration_since(timeline[0].0).as_secs_f64();
            let delay = delay as f64;
            assert!((delay..delay + 1.6).contains(&waited), "{waited}");
            stage.media(|m| m.pauses[0])
        } else {
            stage.media(|m| *m.stops.last().unwrap())
        };
        eprintln!("{mode} l1={l1} delay={delay} cut={:.3}", END - last);
        assert_cut(last);
        let result = if delay > 0 {
            json!({"path":"early_pause","reason":null})
        } else {
            json!({"path":"early_direct","reason":"zero_delay"})
        };
        assert_eq!(stage.switches(), std::slice::from_ref(&result));
        assert_eq!(stage.row()["early_switch_last"], result);
        assert_eq!(stage.row()["early_switch_fallbacks"], 0);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; Pause faults in real time"]
fn pause_failures_and_late_execution() {
    let _serial = serial();
    let direct = |reason: &str| json!({"path":"early_direct","reason":reason});
    for mode in ["file", "live"] {
        // Refused: no gap, and nothing is learned about pausing a stream.
        let stage = Stage::new(mode, true, 5);
        stage.receiver.state.lock().unwrap().fault_on = Some("Pause");
        stage.near_end();
        let snap = stage.next_song(12);
        stage.settled_once(&snap);
        assert_eq!(stage.switches(), [direct("pause_rejected")]);
        assert_eq!(stage.count("Pause"), 1);
        let learned = with_app(|app| {
            let stored = app.cast_preferences()?.devices.get(&stage.key).cloned();
            Ok(stored.or_else(|| app.native().cast.session_devices.get(&stage.key).cloned()))
        })
        .unwrap()
        .unwrap();
        assert_eq!(learned.live_pause, LivePause::Unknown);
        drop(stage);

        // Accepted but never shown: bounded, then the next song follows.
        let stage = Stage::new(mode, true, 5);
        stage.receiver.state.lock().unwrap().ignore_pause = true;
        stage.near_end();
        stage.media_end(60.0);
        let snap = stage.next_song(12);
        stage.settled_once(&snap);
        assert_eq!(stage.switches(), [direct("pause_timeout")]);
        let timeline = stage.timeline();
        let pause = timeline.iter().position(|(_, a)| a == "Pause").unwrap();
        let waited = timeline[pause + 1].0.duration_since(timeline[pause].0);
        assert!(waited < Duration::from_millis(2200), "{waited:?}");
    }

    // The unanswered Pause acts on the next song: undone once, but not after
    // the window and not against the user.
    for case in ["late", "expired", "user"] {
        let stage = Stage::new("live", true, 5);
        stage.receiver.state.lock().unwrap().hang_on = Some("Pause");
        stage.near_end();
        stage.next_song(14);
        assert_eq!(stage.switches(), [direct("pause_timeout")]);
        stage.receiver.state.lock().unwrap().hang_on = None;
        let plays = stage.count("Play");
        match case {
            "late" => {
                stage.receiver_says("PAUSED_PLAYBACK");
                // The Host first has to see that it plays again.
                stage.until(4, |_| {
                    let state = stage.receiver.state.lock().unwrap();
                    let mut names = state.timeline.iter().map(|(_, name)| name.as_str());
                    let undone = names.by_ref().filter(|name| *name == "Play").nth(plays);
                    undone.is_some() && names.any(|name| name == "GetTransportInfo")
                });
                // Only once: a second one is somebody's remote control.
                stage.receiver_says("PAUSED_PLAYBACK");
                stage.until(6, |s| s["cast"]["is_paused"] == true);
            }
            "expired" => {
                thread::sleep(Duration::from_millis(4500));
                stage.receiver_says("PAUSED_PLAYBACK");
                stage.until(6, |s| s["cast"]["is_paused"] == true);
            }
            _ => {
                assert_eq!(stage.host.command("pause")["cast"]["is_paused"], true);
                thread::sleep(Duration::from_secs(3));
                assert_eq!(stage.host.snapshot()["cast"]["is_paused"], true);
            }
        }
        let undone = usize::from(case == "late");
        assert_eq!(stage.count("Play"), plays + undone, "{case}");
        assert_eq!(stage.host.snapshot()["current_item"]["id"], "song-two");
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; observations in real time"]
fn observations_and_cache() {
    let _serial = serial();
    let fallback = |reason: &str| json!({"path":"fallback_natural","reason":reason});

    // Without a position the Host keeps the natural end and counts it.
    let stage = Stage::new("file", true, 5);
    stage.receiver.state.lock().unwrap().missing_rel_time = true;
    // Early enough that a reading follows once the seek has settled.
    stage.seek(18.0);
    let snap = stage.next_song(24);
    stage.settled_once(&snap);
    assert_eq!(stage.count("Pause"), 0);
    assert_eq!(stage.media(|m| m.ended), 1);
    assert_eq!(stage.switches(), [fallback("position_untrusted")]);
    assert_eq!(stage.row()["early_switch_fallbacks"], 1);
    // Turning it off forgets what was counted.
    stage.switch(false);
    assert_eq!(stage.row()["early_switch_fallbacks"], 0);
    assert_eq!(stage.row()["early_switch_last"], Value::Null);
    drop(stage);

    // A receiver that promises three more seconds is believed: not cut.
    let stage = Stage::new("live", true, 5);
    stage.receiver.state.lock().unwrap().duration = 33;
    stage.plays_to(25.2);
    let snap = stage.next_song(16);
    stage.settled_once(&snap);
    assert_eq!(stage.count("Pause"), 0);
    assert_eq!(stage.switches(), [fallback("duration_mismatch")]);
    assert_eq!(stage.row()["early_switch_fallbacks"], 1);
    drop(stage);

    // One that is far off is not: the measured end counts.
    let stage = Stage::new("live", false, 5);
    stage.receiver.state.lock().unwrap().duration = 90;
    stage.reach_gap();
    assert_cut(stage.media(|m| m.pauses[0]));
    drop(stage);

    // Nothing to change to: the last song is heard to its end.
    let stage = Stage::new("file", false, 5);
    stage.remove("song-two");
    stage.remove("song-three");
    stage.at(25.2);
    stage.until(16, |s| s["current_item"].is_null());
    assert_eq!(stage.count("Pause"), 0);
    assert_eq!(stage.media(|m| m.ended), 1);
    assert_eq!(
        stage.switches(),
        [json!({"path":"natural_end","reason":"no_next"})]
    );
    assert_eq!(stage.row()["early_switch_fallbacks"], 0);
    drop(stage);

    // The next song is still loading: free the receiver and wait for it.
    let stage = Stage::new("live", true, 5);
    stage.remove("song-two");
    stage.remove("song-three");
    stage.host.queue_song("song-four", 30);
    stage.near_end();
    let snap = stage.until(12, |s| s["current_item"]["id"] == "song-four");
    assert_eq!(snap["cast"]["owns_playback"], false);
    assert_eq!(snap["cast"]["connected"], true);
    stage.until(4, |_| {
        stage.commands().last().is_some_and(|name| name == "Stop")
    });
    assert_eq!(stage.count("Pause"), 0);
    assert_eq!(
        stage.switches(),
        [json!({"path":"early_direct","reason":"cache_pending"})]
    );
    let stops = stage.count("Stop");
    stage.host.cache_song("song-four", false);
    stage.until(10, |s| {
        s["cast"]["owns_playback"] == true && s["cast"]["busy"] == false
    });
    assert_eq!(stage.count("SetAVTransportURI"), 2);
    assert_eq!(stage.count("Stop"), stops + 1);
}

/// Everything a user can do while the next song is announced.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; commands in real time"]
fn control_races() {
    let _serial = serial();
    for mode in ["file", "live"] {
        // Next ends the gap and moves the queue once.
        let stage = Stage::new(mode, true, 30);
        stage.reach_gap();
        stage.host.command("next");
        let snap = stage.next_song(6);
        stage.settled_once(&snap);
        thread::sleep(Duration::from_secs(2));
        stage.settled_once(&stage.host.snapshot());
        drop(stage);

        // Next while the Pause is still unconfirmed moves it once as well.
        let stage = Stage::new(mode, true, 30);
        stage.receiver.state.lock().unwrap().hide_pause = true;
        stage.near_end();
        stage.until(8, |_| stage.count("Pause") == 1);
        stage.host.command("next");
        stage.receiver.state.lock().unwrap().hide_pause = false;
        let snap = stage.next_song(6);
        stage.settled_once(&snap);
        thread::sleep(Duration::from_secs(2));
        let snap = stage.host.snapshot();
        stage.settled_once(&snap);
        assert_eq!(snap["cast"]["is_paused"], false);
        drop(stage);

        // A pause of the user holds the gap. Play starts the next song.
        let stage = Stage::new(mode, true, 5);
        stage.reach_gap();
        let snap = stage.host.command("pause");
        assert_eq!(snap["cast"]["is_paused"], true);
        assert_eq!(snap["cast"]["song_gap"], Value::Null);
        stage.receiver_says("STOPPED");
        thread::sleep(Duration::from_secs(6));
        let snap = stage.host.snapshot();
        assert_eq!(snap["current_item"]["id"], "song-one");
        assert_eq!(snap["cast"]["is_paused"], true);
        stage.host.command("play");
        let snap = stage.next_song(6);
        stage.settled_once(&snap);
        assert_eq!(snap["cast"]["is_paused"], false);
        drop(stage);

        // Seeking back sings the song again. It has had its one Pause.
        let stage = Stage::new(mode, true, 5);
        stage.reach_gap();
        let sets = stage.count("SetAVTransportURI");
        stage.seek(10.0);
        let snap = stage.until(8, |s| {
            s["cast"]["busy"] == false && stage.count("SetAVTransportURI") == sets + 1
        });
        assert_eq!(snap["current_item"]["id"], "song-one");
        assert_eq!(snap["cast"]["song_gap"], Value::Null);
        assert_eq!(snap["cast"]["is_paused"], false);
        assert_eq!(stage.receiver.state.lock().unwrap().state, "PLAYING");
        thread::sleep(Duration::from_secs(2));
        // The new stream counts from the picture it starts with.
        let position = stage.host.snapshot()["cast"]["position"].as_f64().unwrap();
        let origin = (position - stage.receiver.state.lock().unwrap().position as f64).round();
        assert!((1.0..=10.0).contains(&origin), "{origin}");
        stage.near_end_from(origin);
        let snap = stage.next_song(14);
        stage.settled_once(&snap);
        assert_eq!(stage.count("Pause"), 1);
        assert_eq!(
            stage.switches(),
            [json!({"path":"early_direct","reason":"already_paused"})]
        );
    }
}

/// A capability check during the gap asks the receiver one thing and goes back to
/// waiting. This keeps it so for whole files and for live output: the wait does not
/// end early, no Play is sent, and the automatic Pause does not become the user's.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_capability_check_leaves_the_gap_alone() {
    let _serial = serial();
    for mode in ["file", "live"] {
        let stage = Stage::new(mode, true, 8);
        let started = stage.commands().len();
        stage.reach_gap();
        let asked = || {
            let state = stage.receiver.state.lock().unwrap();
            let names = state.timeline.iter().map(|(_, name)| name.as_str());
            names.filter(|name| *name == "GetProtocolInfo").count()
        };
        for _ in 0..2 {
            let before = asked();
            stage.host.post("/api/cast/probe", json!({})).unwrap();
            stage.until(4, |_| asked() == before + 1);
            // Longer than any monitor needs to see the receiver paused.
            let from = Instant::now();
            while from.elapsed() < Duration::from_millis(2300) {
                let snap = stage.host.snapshot();
                assert_eq!(snap["cast"]["song_gap"]["state"], "waiting", "{mode}");
                assert_eq!(snap["cast"]["is_paused"], false, "{mode}");
                assert_eq!(snap["current_item"]["id"], "song-one", "{mode}");
                thread::sleep(Duration::from_millis(30));
            }
            assert_eq!(stage.host.snapshot()["cast"]["busy"], false, "{mode}");
        }
        let snap = stage.next_song(14);
        stage.settled_once(&snap);
        let timeline = &stage.timeline()[started..];
        let commands: Vec<_> = timeline.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(
            commands,
            ["Pause", "Stop", "SetAVTransportURI", "Play"],
            "{mode}"
        );
        let waited = timeline[1].0.duration_since(timeline[0].0).as_secs_f64();
        assert!((8.0..9.6).contains(&waited), "{mode} {waited}");
        assert_eq!(
            stage.switches(),
            [json!({"path":"early_pause","reason":null})]
        );
    }
}

/// Everything else that can end a gap.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn other_ends_of_a_gap() {
    let _serial = serial();
    // The receiver's remote control resumes, or stops, the song that is over.
    for (mode, state) in [("file", "PLAYING"), ("live", "STOPPED")] {
        let stage = Stage::new(mode, true, 30);
        stage.reach_gap();
        stage.receiver_says(state);
        let snap = stage.next_song(6);
        stage.settled_once(&snap);
    }

    let stage = Stage::new("live", true, 30);
    stage.reach_gap();
    stage.switch(false);
    let snap = stage.next_song(6);
    stage.settled_once(&snap);
    assert_eq!(stage.row()["early_switch_last"], Value::Null);
    drop(stage);

    // Another track of the song that is over changes nothing.
    let stage = Stage::new("live", true, 5);
    stage.reach_gap();
    stage.other_track().unwrap();
    let snap = stage.until(3, |s| {
        s["current_item"]["selected_audio_variant_id"] == "alternate"
            && s["cast"]["song_gap"]["state"] == "waiting"
    });
    assert_eq!(snap["current_item"]["id"], "song-one");
    let snap = stage.next_song(10);
    stage.settled_once(&snap);
    assert_eq!(stage.count("Pause"), 1);
    drop(stage);

    // The queue changes: the gap names the new head, and ends without one.
    let stage = Stage::new("file", false, 30);
    stage.reach_gap();
    stage.remove("song-two");
    stage.until(3, |s| s["cast"]["song_gap"]["next_item_id"] == "song-three");
    stage.remove("song-three");
    let snap = stage.until(6, |s| s["current_item"].is_null());
    assert_eq!(snap["cast"]["song_gap"], Value::Null);
    stage.until(4, |_| {
        stage.commands().last().is_some_and(|name| name == "Stop")
    });
    drop(stage);

    // Local playback gets the song back, still the current one.
    for path in ["/api/cast/output", "/api/cast/disconnect"] {
        let stage = Stage::new("live", true, 30);
        stage.reach_gap();
        let body = if path.ends_with("output") {
            json!({"enabled":false})
        } else {
            json!({})
        };
        stage.host.post(path, body).unwrap();
        let snap = stage.until(8, |s| s["cast"]["owns_playback"] == false);
        assert_eq!(snap["current_item"]["id"], "song-one");
        assert_eq!(snap["cast"]["song_gap"], Value::Null);
        stage.until(4, |_| {
            stage.commands().last().is_some_and(|name| name == "Stop")
        });
        thread::sleep(Duration::from_secs(1));
        assert_eq!(stage.host.snapshot()["current_item"]["id"], "song-one");
        assert_eq!(stage.count("SetAVTransportURI"), 1);
    }

    // One lost answer is no loss of the receiver. Silence is.
    let stage = Stage::new("live", true, 30);
    stage.reach_gap();
    stage.receiver.state.lock().unwrap().offline = true;
    thread::sleep(Duration::from_secs(4));
    let snap = stage.host.snapshot();
    assert_eq!(snap["cast"]["song_gap"]["state"], "waiting");
    assert_eq!(snap["cast"]["error_code"], Value::Null);
    let snap = stage.until(12, |s| s["cast"]["song_gap"].is_null());
    assert_eq!(snap["current_item"]["id"], "song-one");
}

/// Another track of a file means a new file. The song is over by then, so it
/// neither replays its last second nor delays the next song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn another_file_track_leaves_the_gap_alone() {
    let _serial = serial();
    // A track that cannot even be prepared must not leave the receiver on our
    // Pause either.
    for (l1, broken) in [(false, false), (false, true), (true, false)] {
        let stage = Stage::new("file", l1, 5);
        stage.reach_gap();
        if broken {
            let snap = stage.host.snapshot();
            let video = snap["current_item"]["video_media_url"].as_str().unwrap();
            let root = &stage.host.context.cache_root;
            let track = root
                .join(video.strip_prefix("/media/").unwrap())
                .with_file_name("alternate.m4a");
            assert!(track.is_file());
            std::fs::write(track, b"not a track").unwrap();
        }
        if l1 {
            stage.other_track().unwrap();
        } else {
            stage.track_refused();
            // A refusal changes nothing, not even for a moment.
            let snap = stage.host.snapshot();
            assert_eq!(snap["cast"]["song_gap"]["state"], "waiting");
        }
        // A track that takes effect moves the gap to its new program first.
        let snap = stage.until(2, |s| {
            s["cast"]["song_gap"]["state"] == "waiting" && s["cast"]["busy"] == false
        });
        assert_eq!(snap["cast"]["error_code"], Value::Null);
        let snap = stage.next_song(10);
        stage.settled_once(&snap);
        assert_eq!(
            stage.commands(),
            [
                "Stop",
                "SetAVTransportURI",
                "Play",
                "Pause",
                "Stop",
                "SetAVTransportURI",
                "Play"
            ]
        );
        let timeline = stage.timeline();
        let gap = timeline[4].0.duration_since(timeline[3].0).as_secs_f64();
        assert!((4.9..6.5).contains(&gap), "{gap}");
        assert_eq!(
            stage.switches(),
            [json!({"path":"early_pause","reason":null})]
        );
    }

    // The same while the Pause still waits for its confirmation.
    let stage = Stage::new("file", false, 5);
    stage.near_end();
    stage.media_end(60.0);
    stage.receiver.state.lock().unwrap().ignore_pause = true;
    stage.until(8, |s| s["cast"]["song_gap"]["state"] == "pausing");
    stage.track_refused();
    let snap = stage.next_song(8);
    stage.settled_once(&snap);
    assert_eq!(stage.count("SetAVTransportURI"), 2);
    let timeline = stage.timeline();
    let waited = timeline[4].0.duration_since(timeline[3].0).as_secs_f64();
    assert!((1.4..2.2).contains(&waited), "{waited}");
    assert_eq!(
        stage.switches(),
        [json!({"path":"early_direct","reason":"pause_timeout"})]
    );
    drop(stage);

    // A pause of the user holds the gap. Seeking back sings the song again,
    // and it takes another track like before.
    let stage = Stage::new("file", false, 5);
    stage.reach_gap();
    stage.host.command("pause");
    stage.until(3, |s| {
        s["cast"]["is_paused"] == true && s["cast"]["busy"] == false
    });
    stage.track_refused();
    stage.seek(10.0);
    stage.other_track().unwrap();
    let snap = stage.until(12, |s| {
        s["current_item"]["selected_audio_variant_id"] == "alternate" && s["cast"]["busy"] == false
    });
    assert_eq!(snap["current_item"]["id"], "song-one");
}

/// A receiver that counts a pause as playing time is ahead of its picture
/// afterwards. Believing it would cut the song short by the length of the pause.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_clock_that_ran_on_in_a_pause_ends_nothing_early() {
    let _serial = serial();
    for (counted, expected) in [
        (0.0, json!({"path":"early_pause","reason":null})),
        // Little enough to be what the stream has sent.
        (
            2.6,
            json!({"path":"fallback_natural","reason":"position_untrusted"}),
        ),
    ] {
        let stage = Stage::new("live", true, 5);
        stage.plays_to(12.0);
        stage.until(6, |s| s["cast"]["position"].as_f64() >= Some(13.0));
        stage.host.command("pause");
        stage.until(6, |s| {
            s["cast"]["is_paused"] == true && s["cast"]["busy"] == false
        });
        let position = stage.media(|m| m.position);
        stage.at(position + counted);
        stage.media_end(END + counted);
        stage.receiver.state.lock().unwrap().duration = (END + counted) as u64;
        stage.host.command("play");
        if counted > 0.0 {
            stage.is_seen_at(END + counted - 0.9);
        }
        let snap = stage.next_song(30);
        stage.settled_once(&snap);
        assert_eq!(stage.switches(), [expected], "{counted}");
        let own = usize::from(counted == 0.0);
        assert_eq!(stage.count("Pause"), 1 + own, "{counted}");
        assert_eq!(stage.media(|m| m.ended), 1 - own, "{counted}");
    }
}

/// A song that can no longer end early is watched like any other.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn the_ordinary_interval_returns_with_the_natural_end() {
    let _serial = serial();
    for case in ["off", "no next song"] {
        let stage = Stage::new("file", false, 5);
        // The end is measured and the song followed before anything changes.
        thread::sleep(Duration::from_secs(3));
        if case == "off" {
            stage.switch(false);
        } else {
            stage.remove("song-two");
            stage.remove("song-three");
        }
        let from = Instant::now();
        stage.at(20.0);
        stage.until(14, |s| s["current_item"]["id"] != "song-one");
        let polls: Vec<_> = {
            let state = stage.receiver.state.lock().unwrap();
            let polls = state.timeline.iter();
            polls
                .filter(|(at, name)| *at > from && name == "GetPositionInfo")
                .map(|(at, _)| at.duration_since(from).as_secs_f64())
                .filter(|at| *at < 9.5)
                .collect()
        };
        assert!(polls.len() >= 4, "{case} {polls:?}");
        for pair in polls.windows(2) {
            assert!(
                (1.8..3.0).contains(&(pair[1] - pair[0])),
                "{case} {polls:?}"
            );
        }
        assert_eq!(stage.count("Pause"), 0);
    }
}

/// A STOPPED that does not count as the end must not count faster either.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn rejected_stop_does_not_accelerate_recovery() {
    let _serial = serial();
    let stage = Stage::new("file", false, 5);
    stage.at(24.2);
    let polls = || {
        let state = stage.receiver.state.lock().unwrap();
        let polls = state.timeline.iter();
        polls
            .filter_map(|(at, name)| (name == "GetTransportInfo").then_some(*at))
            .collect::<Vec<_>>()
    };
    // The near end is watched closely.
    stage.until(8, |_| {
        let polls = polls();
        polls
            .windows(2)
            .last()
            .is_some_and(|pair| pair[1].duration_since(pair[0]) < Duration::from_millis(600))
    });
    let before = polls().len();
    {
        let mut state = stage.receiver.state.lock().unwrap();
        state.media = None;
        state.state = "STOPPED";
        state.position = 24;
    }
    stage.until(12, |s| s["cast"]["phase"] == "recovering");
    let polls = polls();
    assert!(polls.len() >= before + 3);
    for pair in polls[before..before + 3].windows(2) {
        let interval = pair[1].duration_since(pair[0]).as_secs_f64();
        assert!((1.9..3.0).contains(&interval), "{interval}");
    }
    assert_eq!(stage.host.snapshot()["current_item"]["id"], "song-one");
    assert_eq!(stage.count("Pause"), 0);
}

#[test]
fn the_choice_is_per_device_revisioned_and_kept_apart() {
    let _serial = serial();
    let host = Host::with_storage(20, false);
    let renderer = Receiver::new().renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers = vec![renderer];
        app.native().cast.operation = 1;
        Ok(())
    })
    .unwrap();
    let ask = |identity: &Identity, host_only, body: Value| {
        api::dispatch(
            &host.context,
            identity,
            host_only,
            &Method::POST,
            "/api/cast/command",
            "",
            body,
        )
    };
    let body = |revision: &Value, enabled: Value| {
        json!({"command":"cast.set_device_early_switch","device_key":key,
            "revision":revision,"enabled":enabled})
    };
    let row = || host.snapshot()["cast"]["devices"][&key].clone();
    let file = host.context.directory.join("cast-early-switch.json");
    assert_eq!(row()["early_switch_enabled"], false);
    assert_eq!(row()["early_switch_applicable"], true);

    let revision = host.snapshot()["revision"].clone();
    for invalid in [json!(1), json!("true"), Value::Null] {
        assert!(ask(&host.identity, true, body(&revision, invalid)).is_err());
    }
    let mut unknown = body(&revision, json!(true));
    unknown["device_key"] = json!("0".repeat(32));
    assert_eq!(
        ask(&host.identity, true, unknown).unwrap_err().code,
        "cast_device_preferences_unavailable"
    );
    let remote = Identity {
        token: with_app(|app| app.native_join_remote("", "early".into())).unwrap(),
        loopback: false,
        client: "remote".into(),
    };
    assert!(ask(&remote, false, body(&revision, json!(true))).is_err());
    assert!(!file.exists());

    let state = ask(&host.identity, true, body(&revision, json!(true))).unwrap();
    assert_eq!(state["cast"]["devices"][&key]["early_switch_enabled"], true);
    // Nothing else about the receiver was decided with it.
    assert_eq!(row()["picture"], Value::Null);
    assert!(!host.context.directory.join("cast-devices.json").exists());
    assert_eq!(
        ask(&host.identity, true, body(&revision, json!(false)))
            .unwrap_err()
            .code,
        "cast_revision_conflict"
    );
    assert_eq!(row()["early_switch_enabled"], true);
    let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(kept["schema_version"], 1);
    assert!(kept["devices"][&key].is_i64());

    // A write that fails changes nothing in memory either.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let revision = host.snapshot()["revision"].clone();
    assert_eq!(
        ask(&host.identity, true, body(&revision, json!(false)))
            .unwrap_err()
            .code,
        "persistence_error"
    );
    assert_eq!(row()["early_switch_enabled"], true);
    std::fs::remove_dir(&file).unwrap();
    ask(&host.identity, true, body(&revision, json!(false))).unwrap();
    assert_eq!(row()["early_switch_enabled"], false);

    // A file of a later version stays as it is, and the refusal says why.
    let newer = r#"{"schema_version":2,"devices":{},"more":true}"#;
    std::fs::write(&file, newer).unwrap();
    with_app(|app| {
        app.native().cast.early_settings =
            crate::app_state::cast::early_switch::Settings::load(&host.context.directory);
        Ok(())
    })
    .unwrap();
    let revision = host.snapshot()["revision"].clone();
    assert_eq!(
        ask(&host.identity, true, body(&revision, json!(true)))
            .unwrap_err()
            .code,
        "cast_early_switch_newer"
    );
    assert_eq!(row()["early_switch_enabled"], false);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
}

#[test]
fn only_a_composed_picture_that_is_shown_makes_it_pointless() {
    let (mut state, mut preferences) = connected_composite_tv();
    let row = |state: &State, preferences: &_| {
        let row = &state.snapshot(preferences)["devices"]["tv"];
        (
            row["early_switch_applicable"].clone(),
            row["early_switch_reason"].clone(),
        )
    };
    assert_eq!(
        row(&state, &preferences),
        (json!(false), json!("composited"))
    );
    // The connection fell back to pure media: songs end again.
    state.composite_refusal = Some("receiver_rejected");
    state.mode = state.pure_mode;
    assert_eq!(row(&state, &preferences), (json!(true), Value::Null));
    preferences.devices.get_mut("tv").unwrap().picture = Picture::Pure;
    state.connected = false;
    assert_eq!(row(&state, &preferences), (json!(true), Value::Null));
    state
        .profiles
        .change("tv", 1, |profile| profile.transitions = true);
    assert_eq!(
        row(&state, &preferences),
        (json!(false), json!("transitions"))
    );
}

/// Our own late Pause is undone in the last seconds of the next song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_late_pause_undone_near_the_end() {
    let _serial = serial();
    let stage = Stage::new("live", true, 5);
    stage.receiver.state.lock().unwrap().hang_on = Some("Pause");
    stage.near_end();
    stage.next_song(14);
    stage.receiver.state.lock().unwrap().hang_on = None;
    stage.switch(false);
    let (plays, starts) = (stage.count("Play"), stage.count("SetAVTransportURI"));
    stage.at(END - 1.5);
    stage.receiver_says("PAUSED_PLAYBACK");
    stage.until(4, |_| stage.count("Play") == plays + 1);
    stage.until(8, |s| {
        s["current_item"]["id"] == "song-three" && s["cast"]["busy"] == false
    });
    assert_eq!(stage.count("SetAVTransportURI"), starts + 1);
}

/// The second song cannot be cast: its video is HEVC.
fn refuses_second(host: &Host) {
    let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
    let item = &snapshot.playlist[0];
    assert_eq!(item.id, "song-two");
    let video = item.video_media_url.strip_prefix("/media/").unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown/video-hevc.mp4"),
        host.context.cache_root.join(video),
    )
    .unwrap();
}

/// A song that is over early has to leave the receiver, although the next one
/// never gets there. What is held then is the output, not the song: no
/// automatic pause stays behind, here or for the song after it.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_refused_next_song_releases_the_receiver() {
    let _serial = serial();
    for (mode, l1, delay, quirk) in [
        ("file", true, 5, ""),
        ("file", false, 5, ""),
        ("live", true, 5, ""),
        ("live", false, 5, ""),
        ("file", false, 0, ""),
        ("live", true, 0, ""),
        ("live", true, 5, "unanswered"),
        ("file", false, 5, "nameless"),
    ] {
        let case = format!("{mode} l1={l1} delay={delay} {quirk}");
        let unanswered = quirk == "unanswered";
        let stage = Stage::with(mode, l1, delay, refuses_second);
        if unanswered {
            stage.receiver.state.lock().unwrap().hang_on = Some("Pause");
        }
        let started = stage.commands().len();
        if quirk == "nameless" {
            // It no longer says what it holds. That is still our song.
            stage.reach_gap();
            stage.receiver.state.lock().unwrap().track_uri = None;
        } else {
            stage.near_end();
        }
        let refused = stage.until(delay + 14, |s| {
            s["current_item"]["id"] == "song-two" && s["cast"]["output_enabled"] == false
        });
        eprintln!("{case}: {:?}", &stage.commands()[started..]);
        let held = |snap: &Value| {
            let (cast, output) = (&snap["cast"], &snap["media_output"]);
            assert_eq!(cast["error_code"], "cast_media_unsupported_codec", "{case}");
            assert_eq!(output["last_error"], cast["error_code"]);
            assert_eq!(output["target"], "local");
            assert_eq!(cast["connected"], true);
            assert_eq!(cast["busy"], false);
            assert_eq!(cast["owns_playback"], false);
            // Playback goes on here, from the start of the new song.
            assert_eq!(cast["is_paused"], false);
            assert_eq!(cast["resume"]["item_id"], "song-two");
            assert_eq!(cast["resume"]["is_paused"], false);
            assert_eq!(cast["resume"]["position"], 0.0);
            stage.settled_once(snap);
        };
        held(&refused);

        // The first song is not left standing or playing on the receiver.
        stage.receiver.state.lock().unwrap().hang_on = None;
        let expected: &[&str] = if delay > 0 {
            &["Pause", "Stop"]
        } else {
            &["Stop"]
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while stage.commands()[started..] != *expected {
            assert!(
                Instant::now() < deadline,
                "{case}: {:?} receiver={}",
                &stage.commands()[started..],
                stage.receiver.state.lock().unwrap().state
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(stage.receiver.state.lock().unwrap().state, "STOPPED");
        // Without a Pause that works, the receiver plays on until the Stop
        // and may get to the end of the song before it.
        let ended = stage.media(|m| m.ended);
        assert!(
            ended <= usize::from(unanswered || delay == 0),
            "{case}: {ended}"
        );

        // Nothing resumes, starts or advances by itself.
        thread::sleep(Duration::from_secs(2));
        held(&stage.host.snapshot());
        assert_eq!(stage.commands()[started..], *expected, "{case}");

        // The song after it needs no new connection.
        let connection = refused["cast"]["operation_id"].clone();
        stage
            .host
            .post(
                "/api/player/next",
                json!({"playback_generation":refused["playback_generation"]}),
            )
            .unwrap();
        stage.until(3, |s| s["current_item"]["id"] == "song-three");
        stage
            .host
            .post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
        let playing = stage.until(12, |s| {
            s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false
        });
        assert_eq!(playing["current_item"]["id"], "song-three");
        assert_eq!(playing["cast"]["operation_id"], connection);
        assert_eq!(playing["cast"]["error_code"], Value::Null);
        assert_eq!(playing["cast"]["is_paused"], false);
        assert_eq!(playing["cast"]["song_gap"], Value::Null);
        // The Stop for the first song never reaches this one.
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(
            stage.commands()[started + expected.len()..],
            ["Stop", "SetAVTransportURI", "Play"],
            "{case}"
        );
        assert_eq!(stage.receiver.state.lock().unwrap().state, "PLAYING");
        if unanswered {
            // Our Pause belonged to the refused song. This one is a person.
            stage.receiver_says("PAUSED_PLAYBACK");
            stage.until(6, |s| s["cast"]["is_paused"] == true);
            assert_eq!(stage.commands().last().unwrap(), "Play");
            assert_eq!(stage.count("Play"), 2, "{case}");
        }
    }
}

/// Somebody else took the receiver just before the next song was wanted. Their
/// song is not ours to stop, whatever becomes of the next one of ours.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_refused_next_song_leaves_a_stranger_alone() {
    let _serial = serial();
    for (mode, l1) in [("file", false), ("live", true)] {
        let stage = Stage::with(mode, l1, 30, refuses_second);
        let started = stage.commands().len();
        let gap = stage.reach_gap();
        stage.taken(|host| {
            let body = json!({"action":"next","playback_generation":gap["playback_generation"]});
            host.post("/api/cast/command", body).unwrap();
        });
        stage.until(12, |s| {
            s["current_item"]["id"] == "song-two" && s["cast"]["output_enabled"] == false
        });
        thread::sleep(Duration::from_secs(3));
        assert_eq!(stage.commands()[started..], ["Pause"], "{mode}");
        let snap = stage.host.snapshot();
        assert_eq!(snap["cast"]["error_code"], "cast_media_unsupported_codec");
        assert_eq!(snap["cast"]["is_paused"], false);
        stage.settled_once(&snap);
        // Nor when we leave.
        stage.host.post("/api/cast/disconnect", json!({})).unwrap();
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(stage.commands()[started..], ["Pause"], "{mode}");
        stage.left_alone();
    }
}

/// A local video that only the Host plays follows an early change. The receiver
/// lets go of the song before it, but nobody stops what somebody else plays.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_next_song_only_the_host_plays_stops_ours_and_no_stranger() {
    let _serial = serial();
    let block = Some(bilikara_rust::local_video::CastBlockReason::VideoCodec);
    for (mode, l1) in [("file", false), ("live", true)] {
        for stranger in [false, true] {
            let case = format!("{mode} l1={l1} stranger={stranger}");
            let stage = Stage::with(mode, l1, if stranger { 30 } else { 5 }, |host| {
                host_only::localize(host, "song-two", &[1], block, true)
            });
            let started = stage.commands().len();
            let gap = stage.reach_gap();
            if stranger {
                stage.taken(|host| {
                    let body =
                        json!({"action":"next","playback_generation":gap["playback_generation"]});
                    host.post("/api/cast/command", body).unwrap();
                });
            }
            let aside = stage.until(20, |s| {
                s["current_item"]["id"] == "song-two"
                    && s["cast"]["output_enabled"] == false
                    && s["cast"]["busy"] == false
            });
            assert_eq!(aside["cast"]["error_code"], "cast_local_only", "{case}");
            assert_eq!(aside["cast"]["connected"], true, "{case}");
            assert_eq!(aside["cast"]["resume"]["is_paused"], false, "{case}");
            stage.settled_once(&aside);
            thread::sleep(Duration::from_secs(2));
            if stranger {
                assert_eq!(stage.commands()[started..], ["Pause"], "{case}");
                stage.left_alone();
                continue;
            }
            assert_eq!(stage.commands()[started..], ["Pause", "Stop"], "{case}");
            assert_eq!(stage.receiver.state.lock().unwrap().state, "STOPPED");
            // The output goes on by itself with the song after it.
            host_only::next(&stage.host);
            let after = stage.until(20, |s| {
                s["current_item"]["id"] == "song-three"
                    && s["cast"]["owns_playback"] == true
                    && s["cast"]["busy"] == false
                    && stage.receiver.state.lock().unwrap().state == "PLAYING"
            });
            assert_eq!(after["cast"]["error_code"], Value::Null, "{case}");
        }
    }
}

/// The queue runs out in the gap: the song that is over leaves the receiver, but
/// a film of somebody else stays.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn an_empty_queue_leaves_a_stranger_alone() {
    let _serial = serial();
    for (mode, l1) in [("file", false), ("live", true)] {
        let stage = Stage::new(mode, l1, 30);
        stage.remove("song-two");
        let started = stage.commands().len();
        stage.reach_gap();
        stage.taken(|host| {
            host.post("/api/playlist/remove", json!({"item_id":"song-three"}))
                .unwrap();
        });
        let snap = stage.until(8, |s| s["current_item"].is_null());
        assert_eq!(snap["cast"]["connected"], true, "{mode}");
        thread::sleep(Duration::from_secs(2));
        assert_eq!(stage.commands()[started..], ["Pause"], "{mode}");
        // Nor when we leave.
        stage.host.post("/api/cast/disconnect", json!({})).unwrap();
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(stage.commands()[started..], ["Pause"], "{mode}");
        stage.left_alone();
    }
}

/// The queue ran out, and the user disconnects before the receiver said whose
/// media it holds. It gets its Stop from the cleanup, once.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_disconnect_right_after_the_queue_ran_out() {
    let _serial = serial();
    for (mode, l1) in [("file", false), ("live", true)] {
        let stage = Stage::new(mode, l1, 30);
        stage.remove("song-two");
        let started = stage.commands().len();
        stage.reach_gap();
        stage.receiver.state.lock().unwrap().hang_on = Some("GetPositionInfo");
        stage.remove("song-three");
        // The question that is on its way has its time first.
        stage.until(8, |s| s["current_item"].is_null());
        assert_eq!(stage.commands()[started..], ["Pause"], "{mode}");
        stage.host.post("/api/cast/disconnect", json!({})).unwrap();
        stage.until(3, |_| stage.commands()[started..] == ["Pause", "Stop"]);
        // Not again when the question would have run out.
        thread::sleep(Duration::from_secs(5));
        assert_eq!(stage.commands()[started..], ["Pause", "Stop"], "{mode}");
        assert_eq!(stage.host.snapshot()["cast"]["connected"], false);
    }
}

/// Somebody else casts to a television that waits for our next song. That is no
/// end of the wait but of our turn, until a person here wants the receiver again.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_stranger_in_the_gap_keeps_the_receiver() {
    let _serial = serial();
    for (mode, l1) in [("file", false), ("file", true), ("live", true)] {
        let case = format!("{mode} l1={l1}");
        let stage = Stage::new(mode, l1, 8);
        let started = stage.commands().len();
        stage.reach_gap();
        // One wrong address alone changes nothing.
        let before = stage.asked();
        stage.receiver.state.lock().unwrap().stale_once = true;
        stage.until(4, |_| stage.asked() >= before + 3);
        let snap = stage.host.snapshot();
        assert_eq!(snap["cast"]["song_gap"]["state"], "waiting", "{case}");

        stage.taken(|_| {});
        stage.until(4, |s| s["cast"]["song_gap"].is_null());
        // Longer than the gap, and whatever that film does is not our song. Three
        // stops of our own would begin a recovery.
        for (state, seconds) in [("PLAYING", 3), ("PAUSED_PLAYBACK", 3), ("STOPPED", 8)] {
            stage.receiver_says(state);
            let from = Instant::now();
            while from.elapsed() < Duration::from_secs(seconds) {
                let snap = stage.host.snapshot();
                assert_eq!(snap["current_item"]["id"], "song-one", "{case} {state}");
                assert_eq!(snap["cast"]["phase"], "active", "{case} {state}");
                assert_eq!(snap["cast"]["is_paused"], false, "{case} {state}");
                assert_eq!(snap["cast"]["error_code"], Value::Null, "{case} {state}");
                thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(stage.commands()[started..], ["Pause"], "{case} {state}");
        }
        // Next is a person's wish, and is followed at once.
        stage.host.command("next");
        let snap = stage.next_song(8);
        stage.settled_once(&snap);
        assert_eq!(
            stage.commands()[started..],
            ["Pause", "Stop", "SetAVTransportURI", "Play"],
            "{case}"
        );
    }
}

/// After that the song can still be sung again, with a new start. In a gap that
/// the user holds a stranger changes nothing: Play starts the next song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_person_takes_the_receiver_back_from_a_stranger() {
    let _serial = serial();
    for mode in ["file", "live"] {
        let stage = Stage::new(mode, mode == "live", 30);
        stage.reach_gap();
        stage.taken(|_| {});
        stage.until(4, |s| s["cast"]["song_gap"].is_null());
        let starts = stage.count("SetAVTransportURI");
        stage.seek(10.0);
        let snap = stage.until(8, |s| {
            s["cast"]["busy"] == false && stage.count("SetAVTransportURI") == starts + 1
        });
        assert_eq!(snap["current_item"]["id"], "song-one", "{mode}");
        assert_eq!(snap["cast"]["is_paused"], false, "{mode}");
        // It plays again, so it takes another track again.
        stage.other_track().unwrap();
        stage.until(12, |s| {
            s["current_item"]["selected_audio_variant_id"] == "alternate"
                && s["cast"]["busy"] == false
        });
        drop(stage);

        let stage = Stage::new(mode, mode == "live", 5);
        let started = stage.commands().len();
        stage.reach_gap();
        stage.host.command("pause");
        stage.taken(|_| {});
        let before = stage.asked();
        stage.until(6, |_| stage.asked() >= before + 4);
        let snap = stage.host.snapshot();
        assert_eq!(snap["current_item"]["id"], "song-one", "{mode}");
        assert_eq!(snap["cast"]["is_paused"], true, "{mode}");
        assert_eq!(stage.commands()[started..], ["Pause"], "{mode}");
        stage.host.command("play");
        let snap = stage.next_song(8);
        stage.settled_once(&snap);
        assert_eq!(snap["cast"]["is_paused"], false, "{mode}");
        assert_eq!(
            stage.commands()[started..],
            ["Pause", "Stop", "SetAVTransportURI", "Play"],
            "{mode}"
        );
    }
}

/// A room that names one wrong address in the gap still waits for our song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn one_wrong_address_in_the_gap_does_not_give_a_room_away() {
    let _serial = serial();
    let stage = Stage::in_room(8);
    let started = stage.commands().len();
    stage.reach_gap();
    let before = stage.asked();
    stage.receiver.state.lock().unwrap().stale_once = true;
    // The wrong one, the second look and an ordinary question after it.
    stage.until(6, |s| {
        stage.asked() >= before + 4 && s["media_output"]["room_handoff"]["state"] == "active"
    });
    let snap = stage.next_song(14);
    stage.settled_once(&snap);
    assert_eq!(
        stage.commands()[started..],
        ["Pause", "Stop", "SetAVTransportURI", "Play"]
    );
    drop(stage);

    // One that goes on naming it was taken back.
    let stage = Stage::in_room(30);
    let started = stage.commands().len();
    stage.reach_gap();
    stage.taken(|_| {});
    let snap = stage.until(6, |s| {
        s["media_output"]["room_handoff"]["state"] == "foreign"
    });
    assert_eq!(snap["current_item"]["id"], "song-one");
    assert_eq!(stage.commands()[started..], ["Pause"]);
    stage.left_alone();
}

/// A receiver that answers half of the questions, or refuses one, is there.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_receiver_that_answers_in_part_is_not_lost() {
    let _serial = serial();
    for (mode, quirk) in [
        ("file", "silent about the address"),
        ("live", "silent about the address"),
        ("file", "refuses its state"),
    ] {
        let stage = Stage::new(mode, true, 12);
        stage.reach_gap();
        {
            let mut state = stage.receiver.state.lock().unwrap();
            if quirk == "refuses its state" {
                state.fault_on = Some("GetTransportInfo");
            } else {
                state.hang_on = Some("GetPositionInfo");
            }
        }
        // A receiver that says nothing for so long is lost.
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(9500) {
            let snap = stage.host.snapshot();
            assert_eq!(
                snap["cast"]["error_code"],
                Value::Null,
                "{mode} {quirk} {:?}",
                from.elapsed()
            );
            assert_eq!(snap["cast"]["song_gap"]["state"], "waiting");
            thread::sleep(Duration::from_millis(50));
        }
        {
            let mut state = stage.receiver.state.lock().unwrap();
            state.fault_on = None;
            state.hang_on = None;
        }
        let snap = stage.next_song(12);
        stage.settled_once(&snap);
        assert_eq!(stage.count("SetAVTransportURI"), 2, "{mode} {quirk}");
    }
}

/// Another track is chosen while our Pause waits for its confirmation. The gap
/// that follows is as long as ever.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn another_track_during_the_pause_keeps_the_gap() {
    let _serial = serial();
    for mode in ["file", "live"] {
        let stage = Stage::new(mode, true, 5);
        stage.receiver.state.lock().unwrap().hide_pause = true;
        stage.near_end();
        stage.until(8, |s| s["cast"]["song_gap"]["state"] == "pausing");
        stage.other_track().unwrap();
        stage.receiver.state.lock().unwrap().hide_pause = false;
        stage.until(3, |s| s["cast"]["song_gap"]["state"] == "waiting");
        let snap = stage.next_song(12);
        stage.settled_once(&snap);
        let timeline = stage.timeline();
        let pause = timeline.iter().position(|(_, a)| a == "Pause").unwrap();
        let waited = timeline[pause + 1].0.duration_since(timeline[pause].0);
        let waited = waited.as_secs_f64();
        assert!((4.9..7.5).contains(&waited), "{mode} {waited}");
        assert_eq!(stage.count("Pause"), 1, "{mode}");
        assert_eq!(
            stage.switches(),
            [json!({"path":"early_pause","reason":null})],
            "{mode}"
        );
    }
}

/// The same song goes on after another track of it: over is over, and the
/// composed picture still waits for the next one.
#[test]
fn another_track_leaves_the_song_over_and_the_picture_away() {
    let _serial = serial();
    let host = Host::with_initial_storage(30, None, true);
    let operation = cast_for_recovery(&host);
    let before = with_app(|app| {
        let cast = &mut app.native().cast;
        cast.phase = Phase::Active;
        cast.delivered = true;
        cast.l1 = true;
        let song = cast.playback_generation;
        cast.early.over = Some((operation, cast.generation, song));
        cast.left_screen = Some(song);
        Ok(song)
    })
    .unwrap();
    let item = host.snapshot()["current_item"].clone();
    host.post(
        "/api/player/audio-variant",
        json!({"item_id":item["id"],"expected_item_incarnation_id":item["item_incarnation_id"],
            "variant_id":"alternate"}),
    )
    .unwrap();
    with_app(|app| {
        let song = app.current_program()?.playback_generation;
        assert_ne!(song, before);
        let cast = &app.native().cast;
        assert_eq!(cast.playback_generation, song);
        assert!(cast.song_over());
        assert_eq!(cast.left_screen, Some(song));
        Ok(())
    })
    .unwrap();
}

/// The user disconnects while the receiver is asked what it holds, and it does
/// not answer: the first song must not be left standing there either.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn a_disconnect_while_a_refused_song_is_cleared_away() {
    let _serial = serial();
    for (mode, l1) in [("file", false), ("live", true)] {
        let stage = Stage::with(mode, l1, 3, refuses_second);
        let started = stage.commands().len();
        let asked = || {
            let state = stage.receiver.state.lock().unwrap();
            let names = state.timeline.iter().map(|(_, name)| name);
            names.filter(|name| *name == "GetPositionInfo").count()
        };
        stage.reach_gap();
        stage.receiver.state.lock().unwrap().hang_on = Some("GetPositionInfo");
        // Nothing asks for the position of a song that is not there yet, so
        // the next question after the change is the one about the old song.
        // Counted a look earlier: it may follow the change at once.
        let (before, last) = (std::cell::Cell::new(asked()), std::cell::Cell::new(asked()));
        stage.until(12, |s| {
            let changed = s["current_item"]["id"] == "song-two";
            if !changed {
                before.set(last.replace(asked()));
            }
            changed
        });
        stage.until(4, |_| asked() > before.get());
        assert_eq!(stage.commands()[started..], ["Pause"], "{mode}");

        stage.host.post("/api/cast/disconnect", json!({})).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while stage.commands()[started..] != ["Pause", "Stop"] {
            assert!(
                Instant::now() < deadline,
                "{mode}: {:?}",
                &stage.commands()[started..]
            );
            thread::sleep(Duration::from_millis(20));
        }
        // Once, and not again when the question would have run out.
        thread::sleep(Duration::from_secs(5));
        assert_eq!(stage.commands()[started..], ["Pause", "Stop"], "{mode}");
        assert_eq!(stage.receiver.state.lock().unwrap().state, "STOPPED");
        let snap = stage.host.snapshot();
        assert_eq!(snap["cast"]["connected"], false);
        assert_eq!(snap["current_item"]["id"], "song-two");
    }
}

/// A song that starts to play in its last seconds can end by itself, early, or
/// both at once. The queue still moves one song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_start_near_the_end_changes_once() {
    let _serial = serial();
    for (l1, delay, track, left) in [
        (false, 0, false, 3.0),
        (true, 0, false, 2.0),
        (false, 5, false, 5.0),
        (true, 5, false, 3.0),
        (false, 5, false, 1.0),
        (false, 0, true, 3.0),
        (false, 5, true, 2.0),
        (false, 5, true, 1.5),
    ] {
        let stage = Stage::new("file", l1, delay);
        if track {
            // The Host has to see the place before it takes the song there.
            // The last reading is up to a second old, and later than this the
            // song is over early.
            stage.at(END - left - 4.0);
            stage.until(8, |s| {
                let mut state = stage.receiver.state.lock().unwrap();
                state.tick("test");
                s["cast"]["position"].as_f64().unwrap() >= END - left - 1.0
                    && state.media.as_ref().unwrap().position >= END - left
            });
            stage.other_track().unwrap();
        } else {
            stage.seek(END - left);
        }
        let snap = stage.next_song(delay + 10);
        stage.settled_once(&snap);
        eprintln!(
            "l1={l1} delay={delay} track={track} left={left} {:?}",
            stage.switches()
        );
        thread::sleep(Duration::from_secs(5));
        stage.settled_once(&stage.host.snapshot());
    }
}

/// Readings measured on a karaoke receiver: a live stream has a time but a
/// broken length, a file claims to last ten hours, one song buffers once on its
/// way, and Stop does not show in the state. The change by hand works there, so
/// this one has to act on all of them.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; gaps in real time"]
fn readings_of_a_karaoke_room() {
    let _serial = serial();
    for (mode, l1, delay, buffers, hide_stop) in [
        ("live", true, 5, false, false),
        ("live", false, 5, false, false),
        ("file", false, 5, false, false),
        ("file", true, 5, false, false),
        ("live", true, 5, true, false),
        ("file", false, 0, true, false),
        ("live", true, 5, false, true),
        ("file", false, 0, false, true),
    ] {
        let case = format!("{mode} l1={l1} delay={delay} buffers={buffers} hide={hide_stop}");
        let stage = Stage::new(mode, l1, delay);
        {
            let mut state = stage.receiver.state.lock().unwrap();
            state.invalid_live_duration = true;
            state.duration = 36_000;
            state.hide_stop = hide_stop;
        }
        let started = stage.commands().len();
        if buffers {
            // Longer than the usual two seconds between polls, so one sees it.
            stage.plays_to(8.0);
            let polls = || {
                let state = stage.receiver.state.lock().unwrap();
                let names = state.timeline.iter().map(|(_, name)| name.as_str());
                names.filter(|name| *name == "GetTransportInfo").count()
            };
            stage.receiver_says("TRANSITIONING");
            let before = polls();
            stage.until(6, |_| polls() > before);
            stage.receiver_says("PLAYING");
        }
        stage.near_end();
        let snap = stage.next_song(delay + 12);
        stage.settled_once(&snap);
        let timeline = &stage.timeline()[started..];
        let commands: Vec<_> = timeline.iter().map(|(_, name)| name.as_str()).collect();
        let start = ["Stop", "SetAVTransportURI", "Play"];
        let (expected, result) = if delay > 0 {
            let result = json!({"path":"early_pause","reason":null});
            ([&["Pause"][..], &start].concat(), result)
        } else {
            let result = json!({"path":"early_direct","reason":"zero_delay"});
            (start.to_vec(), result)
        };
        assert_eq!(commands, expected, "{case}");
        assert_eq!(stage.media(|m| m.ended), 0, "{case}");
        assert_eq!(stage.switches(), [result], "{case}");
        assert_eq!(stage.row()["early_switch_fallbacks"], 0, "{case}");
        assert_cut(if delay > 0 {
            stage.media(|m| m.pauses[0])
        } else {
            stage.media(|m| *m.stops.last().unwrap())
        });
        // A Stop that never shows is waited for, but not for long.
        let stopped = &timeline[commands.len() - 3..];
        let waited = stopped[1].0.duration_since(stopped[0].0);
        assert_eq!(waited > Duration::from_secs(1), hide_stop, "{case}");
        assert!(waited < Duration::from_secs(3), "{case}: {waited:?}");
        // The next song plays on.
        thread::sleep(Duration::from_secs(3));
        let snap = stage.host.snapshot();
        assert_eq!(snap["current_item"]["id"], "song-two", "{case}");
        assert_eq!(snap["cast"]["owns_playback"], true, "{case}");
        assert_eq!(snap["cast"]["is_paused"], false, "{case}");
        eprintln!("{case}: stop to address {waited:?}");
    }
}

/// After a seek the receiver names the new stream, but its clock goes on from
/// the old one for a while. That is not the end of the song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn the_clock_of_the_stream_before_a_seek_ends_nothing() {
    let _serial = serial();
    for broken_length in [true, false] {
        let stage = Stage::new("live", true, 5);
        stage.receiver.state.lock().unwrap().invalid_live_duration = broken_length;
        stage.plays_to(4.0);
        let starts = stage.count("SetAVTransportURI");
        stage.seek(18.0);
        assert_eq!(stage.count("SetAVTransportURI"), starts + 1);
        // 24 s of the song by this clock, when 18 s are on the screen.
        let ahead = 6.0;
        stage.media_end(60.0);
        stage.at(ahead + stage.media(|m| m.position));
        // It has passed the end by the time that this is over.
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(6500) {
            let snap = stage.host.snapshot();
            assert_eq!(snap["current_item"]["id"], "song-one", "{broken_length}");
            assert_eq!(snap["cast"]["song_gap"], Value::Null, "{broken_length}");
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(stage.count("Pause"), 0, "{broken_length}");
        // The clock of the new stream is believed again.
        stage.at(stage.media(|m| m.position) - ahead);
        stage.media_end(END - 18.0);
        let snap = stage.next_song(16);
        stage.settled_once(&snap);
        assert_eq!(
            stage.switches(),
            [json!({"path":"early_pause","reason":null})],
            "{broken_length}"
        );
        assert_cut(18.0 + stage.media(|m| m.pauses[0]));
    }
}

/// A Remote learns which song comes next and when, and nothing else.
#[test]
fn a_remote_sees_only_the_gap() {
    let _serial = serial();
    let host = Host::new();
    let operation = cast_for_recovery(&host);
    let remote = || with_app(|app| app.native_snapshot(false)).unwrap();
    assert_eq!(remote().get("cast"), None);
    assert_eq!(host.snapshot()["cast"]["song_gap"], Value::Null);
    let gap = json!({"state":"waiting","remaining_seconds":4,"next_item_id":"song-two"});
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.phase = Phase::Active;
        cast.early.gap = Some((
            (operation, cast.generation, cast.playback_generation),
            super::super::early_switch::SongGap {
                state: "waiting",
                remaining_seconds: 4,
                next_item_id: "song-two".into(),
            },
        ));
        Ok(())
    })
    .unwrap();
    assert_eq!(host.snapshot()["cast"]["song_gap"], gap);
    assert_eq!(remote()["cast"], json!({"song_gap": gap}));
    with_app(|app| {
        app.native().cast.paused = true;
        Ok(())
    })
    .unwrap();
    assert_eq!(remote().get("cast"), None);
}

/// While the App of a phone is away, a composed picture gives way to the songs
/// alone, and an early end works for them. The picture comes back with the next
/// song: neither the wait nor the song that is over begins again for it.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; songs in real time"]
fn the_app_comes_back_to_the_screen_during_a_gap() {
    let _serial = serial();
    let _small = super::show_state::SmallShow::new();
    // In the gap of the song during which it left, and in that of a later one.
    for later in [false, true] {
        let host = Host::with_duration(30);
        super::show_state::use_songs_that_fit(&host);
        host.post("/api/player/advance-delay", json!({"delay_seconds":4}))
            .unwrap();
        let (receiver, composed) = super::endpoint::start_show(&host, "composited", false, false);
        receiver.state.lock().unwrap().media = Some(Media {
            end: 1000.0,
            position: 0.0,
            at: Instant::now(),
            pauses: Vec::new(),
            stops: Vec::new(),
            ended: 0,
        });
        let key = host.snapshot()["cast"]["selected"].as_str().unwrap().into();
        let stage = Stage {
            host,
            receiver,
            key,
            live: true,
            _plain: None,
        };
        let address = || stage.receiver.state.lock().unwrap().uri.clone().unwrap();
        let app = lifecycle::Lifecycle(Arc::downgrade(&stage.host.context));
        let pure = |s: &Value| {
            s["media_output"]["composite_reason"] == "composite_off_screen"
                && s["cast"]["receiver_state"] == "playing"
                && s["cast"]["busy"] == false
                && address() != composed
        };
        app.enter(lifecycle::Phase::Background, None);
        stage.until(20, pure);
        stage.switch(true);
        let (song, next) = if later {
            let generation = stage.host.snapshot()["playback_generation"].clone();
            stage
                .host
                .post(
                    "/api/cast/command",
                    json!({"action":"next","playback_generation":generation}),
                )
                .unwrap();
            stage.until(20, |s| s["current_item"]["id"] == "song-two" && pure(s));
            ("song-two", "song-three")
        } else {
            ("song-one", "song-two")
        };
        stage.seek(18.0);
        stage.until(20, pure);
        let (before, told) = (address(), stage.commands().len());
        stage.until(20, |s| s["cast"]["song_gap"]["state"] == "waiting");
        app.enter(lifecycle::Phase::Foreground, None);
        let snap = stage.until(12, |s| {
            let gap = s["cast"]["song_gap"]["state"] == "waiting";
            if s["current_item"]["id"] == song {
                assert!(gap && address() == before, "{later} {}", s["cast"]);
            }
            s["current_item"]["id"] == next
                && s["media_output"]["pipeline_level"] == "L2"
                && s["media_output"]["composite_reason"] == Value::Null
        });
        assert_eq!(snap["cast"]["error_code"], Value::Null);
        let timeline = &stage.timeline()[told..];
        let commands: Vec<_> = timeline.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(commands[..2], ["Pause", "Stop"], "{later} {commands:?}");
        assert!(!commands[2..].contains(&"Pause"), "{later} {commands:?}");
        let waited = timeline[1].0.duration_since(timeline[0].0).as_secs_f64();
        assert!((4.0..6.0).contains(&waited), "{later} {waited}");
        let played = snap["session_played"].as_array().unwrap();
        assert_eq!(played.iter().filter(|p| p["item_id"] == song).count(), 1);
        assert_eq!(
            stage.switches(),
            [json!({"path":"early_pause","reason":null})]
        );
    }
}
