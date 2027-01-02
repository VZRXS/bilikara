// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Songs that begin to play in their last seconds.
use super::*;

/// Length of the 30 second fixtures.
const END: f64 = 30.0;
/// The receiver reads all of the rest after a Seek, and only that.
const ALL: (f64, f64) = (0.0, 1.0);

/// A receiver that plays the first of three songs in real time.
pub(super) struct Song {
    pub(super) host: Host,
    receiver: Receiver,
    _plain: Option<WithoutL1>,
}

impl Song {
    pub(super) fn new(mode: &str, l1: bool) -> Self {
        Self::reading(mode, l1, None)
    }
    /// `jumps` holds from the first Play, or the whole file would be there
    /// already.
    pub(super) fn reading(mode: &str, l1: bool, jumps: Option<(f64, f64)>) -> Self {
        Self::with(mode, l1, |_| {}, |tv| tv.jumps = jumps)
    }
    /// `prepare` changes the songs before the receiver is connected.
    pub(super) fn of(
        mode: &str,
        l1: bool,
        jumps: Option<(f64, f64)>,
        prepare: impl FnOnce(&Host),
    ) -> Self {
        Self::with(mode, l1, prepare, |tv| tv.jumps = jumps)
    }
    /// On a receiver that is as `prepare` leaves it before anything plays.
    pub(super) fn on(mode: &str, l1: bool, prepare: impl FnOnce(&mut ReceiverState)) -> Self {
        Self::with(mode, l1, |_| {}, prepare)
    }
    fn with(
        mode: &str,
        l1: bool,
        songs: impl FnOnce(&Host),
        prepare: impl FnOnce(&mut ReceiverState),
    ) -> Self {
        let plain = (!l1).then(WithoutL1::new);
        let host = Host::with_initial_storage(30, None, true);
        host.use_long_tracks();
        songs(&host);
        if mode == "file" && l1 {
            // Any edit makes the file a render that grows while it plays.
            host.post("/api/player/key-shift", json!({"key_shift":2}))
                .unwrap();
        }
        let receiver = Receiver::new();
        {
            let mut state = receiver.state.lock().unwrap();
            state.media = Some(Media {
                end: END,
                position: 0.0,
                at: Instant::now(),
                pauses: Vec::new(),
                stops: Vec::new(),
                ended: 0,
            });
            state.duration = END as u64;
            state.declared_length = true;
            prepare(&mut state);
        }
        host.connect_mode(receiver.renderer(), mode);
        let song = Self {
            host,
            receiver,
            _plain: plain,
        };
        song.sings("song-one");
        let level = song.host.snapshot()["media_output"]["pipeline_level"].clone();
        assert_eq!(level, if l1 { "L1" } else { "L0" });
        song
    }
    pub(super) fn tv<T>(&self, change: impl FnOnce(&mut ReceiverState) -> T) -> T {
        let mut state = self.receiver.state.lock().unwrap();
        state.tick("test");
        change(&mut state)
    }
    pub(super) fn until(&self, seconds: f64, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            let snap = self.host.snapshot();
            if predicate(&snap) {
                return snap;
            }
            assert!(
                Instant::now() < deadline,
                "cast={} current={} actions={:?} ends={}",
                snap["cast"],
                snap["current_item"]["id"],
                self.tv(|tv| tv.actions.clone()),
                // Which of the receiver's answers were taken for an end, or why not.
                json!(super::tail_wait::attempts())
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    pub(super) fn sings(&self, id: &str) -> Value {
        self.until(20.0, |s| {
            s["current_item"]["id"] == id
                && s["cast"]["phase"] == "active"
                && s["cast"]["busy"] == false
                && s["cast"]["owns_playback"] == true
                && self.tv(|tv| tv.state == "PLAYING" && tv.bytes > 0 || tv.jumps.is_some())
        })
    }
    pub(super) fn try_command(&self, action: &str, target: Option<f64>) -> Result<Value, ApiError> {
        let generation = self.host.snapshot()["playback_generation"].clone();
        let mut body = json!({"action":action,"playback_generation":generation});
        if let Some(target) = target {
            body["target_seconds"] = json!(target);
        }
        self.host.post("/api/cast/command", body)
    }
    pub(super) fn seek(&self, target: f64) {
        self.try_command("seek-absolute", Some(target)).unwrap();
        self.until(6.0, |s| s["cast"]["busy"] == false);
        self.until(20.0, |_| !self.tv(|tv| tv.loading.load(Ordering::Acquire)));
    }
    pub(super) fn command(&self, action: &str) {
        self.try_command(action, None).unwrap();
        self.until(6.0, |s| s["cast"]["busy"] == false);
    }
    fn other_track(&self) {
        self.track("alternate");
    }
    pub(super) fn track(&self, id: &str) {
        self.try_track(id).unwrap();
    }
    pub(super) fn try_track(&self, id: &str) -> Result<Value, ApiError> {
        let item = self.host.snapshot()["current_item"].clone();
        self.host.post(
            "/api/player/audio-variant",
            json!({"item_id":item["id"],"expected_item_incarnation_id":item["item_incarnation_id"],
                "variant_id":id}),
        )
    }
    /// The receiver gets `left` seconds before the end by playing there.
    pub(super) fn play_until(&self, left: f64) {
        self.tv(|tv| tv.media.as_mut().unwrap().position = END - left - 5.0);
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.tv(|tv| tv.media.as_ref().unwrap().position) < END - left {
            assert!(Instant::now() < deadline, "it does not play");
            thread::sleep(Duration::from_millis(10));
        }
    }
    pub(super) fn starts(&self) -> usize {
        self.tv(|tv| tv.set_uris.len())
    }
    /// The next song comes in time, once, and without another start of this one.
    pub(super) fn ends(&self, id: &str, next: &str, left: f64, restarts: usize) {
        let (from, starts) = (Instant::now(), self.starts());
        self.until(left.max(4.0) + 3.5 + 14.0 * restarts as f64, |s| {
            s["current_item"]["id"] == next
        });
        eprintln!(
            "{id} left={left} next after {:.1}s starts={}",
            from.elapsed().as_secs_f64(),
            self.starts() - starts
        );
        self.once(id);
        self.sings(next);
        let more = self.starts() - starts - 1;
        assert!(more <= restarts, "{more} restarts of {id} at {left}");
    }
    pub(super) fn once(&self, id: &str) {
        let snap = self.host.snapshot();
        let played = snap["session_played"].as_array().unwrap();
        let plays = played.iter().filter(|p| p["item_id"] == id).count();
        assert_eq!(plays, 1, "{played:?}");
    }
    /// The song is not over: nothing advances, and nothing starts it again.
    pub(super) fn stays(&self, seconds: f64) {
        let (from, starts) = (Instant::now(), self.starts());
        loop {
            let seen = from.elapsed().as_secs_f64();
            assert_eq!(self.host.snapshot()["current_item"]["id"], "song-one");
            assert_eq!(self.starts(), starts, "another start after {seen:.1}s");
            if seen >= seconds {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// Also right after an automatic change to the next song.
fn seeks_near_the_end(l1: bool) {
    let _serial = serial();
    for (left, jumps) in [
        (5.0, true),
        (4.0, false),
        (3.0, true),
        (2.0, true),
        (2.0, false),
        (1.0, true),
        (0.5, true),
    ] {
        let song = Song::reading("file", l1, jumps.then_some(ALL));
        // Half a second can pass between two polls. One more start is fine.
        let restarts = usize::from(left < 1.0);
        song.seek(END - left);
        song.ends("song-one", "song-two", left, restarts);
        song.seek(END - left);
        song.ends("song-two", "song-three", left, restarts);
    }
}
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_seek_near_the_end_l0() {
    seeks_near_the_end(false);
}
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_seek_near_the_end_l1() {
    seeks_near_the_end(true);
}

/// What receivers do differently after a Seek.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn receivers_near_the_end() {
    let _serial = serial();
    for l1 in [false, true] {
        for (left, case) in [
            (4.0, "no clock"),
            (2.0, "no clock"),
            (3.0, "zero"),
            (2.0, "half of the rest"),
            (3.0, "earlier picture"),
            (3.0, "stopped first"),
            (3.0, "buffers"),
        ] {
            let half = case == "half of the rest";
            let song = Song::reading("file", l1, Some(if half { (0.4, 1.0) } else { ALL }));
            song.tv(|tv| match case {
                "no clock" => tv.no_position = true,
                "zero" => tv.fixed_rel_time = Some(0),
                "earlier picture" => tv.seek_short = 2.5,
                "stopped first" => tv.stopped_after_seek = 1,
                _ => {}
            });
            eprintln!("l1={l1} {case}");
            song.seek(END - left);
            let mut rest = left;
            if case == "buffers" {
                thread::sleep(Duration::from_millis(1200));
                song.tv(|tv| tv.stalled = true);
                thread::sleep(Duration::from_secs(4));
                song.tv(|tv| tv.stalled = false);
            } else if case == "earlier picture" {
                rest += 2.5;
            }
            song.ends("song-one", "song-two", rest, 0);
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_live_seek_near_the_end() {
    let _serial = serial();
    for l1 in [false, true] {
        for left in [3.0, 1.5] {
            let song = Song::new("live", l1);
            // Such a stream has no length.
            song.tv(|tv| tv.duration = 0);
            song.try_command("seek-absolute", Some(END - left)).unwrap();
            song.until(12.0, |_| song.starts() == 2);
            // It starts at a key picture, one every two seconds, and ends with
            // the song. The Host may still be checking how it is read.
            let rest = END - ((END - left) / 2.0).floor() * 2.0;
            song.tv(|tv| tv.media.as_mut().unwrap().end = rest);
            song.until(rest + 8.0, |s| s["current_item"]["id"] == "song-two");
            song.tv(|tv| tv.media.as_mut().unwrap().end = END);
            song.once("song-one");
            song.sings("song-two");
            assert_eq!(song.starts(), 3, "l1={l1} left={left}");
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn a_resume_near_the_end() {
    let _serial = serial();
    for l1 in [false, true] {
        for left in [3.0, 2.0, 1.0, 0.5] {
            let song = Song::reading("file", l1, Some(ALL));
            song.command("pause");
            song.seek(END - left);
            thread::sleep(Duration::from_millis(2500));
            song.command("play");
            song.ends("song-one", "song-two", left, usize::from(left < 1.0));
        }
        // A pause alone, shorter and longer than a poll.
        for wait in [500, 3000] {
            let song = Song::new("file", l1);
            song.play_until(1.5);
            song.command("pause");
            thread::sleep(Duration::from_millis(wait));
            song.command("play");
            song.ends("song-one", "song-two", 1.5, 0);
        }
        // The same with the remote control of the television.
        let song = Song::new("file", l1);
        song.play_until(1.8);
        song.tv(|tv| tv.state = "PAUSED_PLAYBACK");
        song.until(5.0, |s| s["cast"]["is_paused"] == true);
        thread::sleep(Duration::from_secs(1));
        song.tv(|tv| tv.state = "PLAYING");
        song.ends("song-one", "song-two", 1.8, 0);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song ends in real time"]
fn another_track_near_the_end() {
    let _serial = serial();
    for (left, jumps) in [(3.0, true), (2.0, true), (2.0, false), (1.0, true)] {
        let song = Song::new("file", false);
        song.play_until(left);
        song.tv(|tv| tv.jumps = jumps.then_some(ALL));
        let starts = song.starts();
        song.other_track();
        song.until(3.0, |_| song.starts() == starts + 1);
        song.ends("song-one", "song-two", left, 0);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real reconnects"]
fn a_reconnect_near_the_end() {
    let _serial = serial();
    for l1 in [false, true] {
        for left in [2.0, 0.8] {
            let song = Song::new("file", l1);
            song.tv(|tv| tv.jumps = Some(ALL));
            song.play_until(left);
            song.tv(|tv| tv.offline = true);
            song.until(30.0, |s| !s["cast"]["auto_reconnect"].is_null());
            song.tv(|tv| {
                tv.state = "STOPPED";
                tv.offline = false;
            });
            // One start of the rest, then the next song.
            song.ends("song-one", "song-two", 12.0, 1);
        }
    }
    // The Seek after the reconnect is not followed. The file begins at most two
    // seconds before its target, so the receiver just plays these as well.
    let song = Song::new("file", false);
    // The receiver tells whole seconds and a file begins at an even one, where
    // nothing would be left to seek. So it is lost once it told the 25th twice.
    song.play_until(4.5);
    let asked = |tv: &mut ReceiverState| {
        tv.media.as_mut().unwrap().position = END - 4.5;
        tv.actions
            .iter()
            .filter(|a| *a == "GetPositionInfo")
            .count()
    };
    let before = song.tv(asked);
    song.until(10.0, |_| song.tv(asked) >= before + 2);
    song.tv(|tv| tv.offline = true);
    song.until(30.0, |s| !s["cast"]["auto_reconnect"].is_null());
    song.tv(|tv| {
        tv.state = "STOPPED";
        tv.offline = false;
        tv.ignore_seeks = 1;
    });
    song.ends("song-one", "song-two", 16.0, 1);
    assert_eq!(song.tv(|tv| tv.ignore_seeks), 0);
}

/// Nobody knows how every receiver reads. One that never gets the last part
/// hears these seconds twice, and not for ever.
fn never_reads_the_end(l1: bool, left: f64, late: u64) {
    let _serial = serial();
    let song = Song::reading("file", l1, Some((0.0, 0.3)));
    song.tv(|tv| {
        tv.no_position = true;
        // Then the clock of the Host reaches the end before it does.
        tv.starts_late = Duration::from_millis(late);
    });
    song.seek(END - left);
    let starts = song.starts();
    song.until(30.0, |_| song.starts() == starts + 1);
    assert_eq!(song.host.snapshot()["current_item"]["id"], "song-one");
    song.until(30.0, |s| s["current_item"]["id"] == "song-two");
    song.once("song-one");
    song.tv(|tv| tv.starts_late = Duration::ZERO);
    song.sings("song-two");
    let more = song.starts() - starts - 1;
    assert_eq!(more, 1, "l1={l1} left={left} late={late}");
    let graces: Vec<_> = recent_outputs()
        .iter()
        .flat_map(|o| o["end_attempts"].as_array().cloned().unwrap_or_default())
        .map(|attempt| attempt["grace"].clone())
        .collect();
    assert!(
        graces.contains(&json!(["tail_start", "delivery_waived"])),
        "{graces:?}"
    );
}
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real reconnects"]
fn a_receiver_that_never_reads_the_end() {
    for late in [0, 100, 200, 350, 500, 1000, 2000] {
        never_reads_the_end(false, 3.0, late);
    }
}
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real reconnects"]
fn less_and_more_of_an_end_that_is_never_read() {
    for (l1, left, late) in [
        (false, 0.3, 200),
        (false, 1.5, 350),
        // The new file begins almost two seconds before that.
        (false, 2.1, 0),
        (false, 2.5, 200),
        (false, 5.5, 350),
        (true, 3.0, 200),
        (true, 2.5, 350),
    ] {
        never_reads_the_end(l1, left, late);
    }
}

/// It stops too soon every time. These seconds come once more, not again and
/// again, and what the user does in them counts.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real reconnects"]
fn the_end_is_repeated_once() {
    let _serial = serial();
    let again = || {
        let song = Song::reading("file", false, Some((0.0, 0.3)));
        song.tv(|tv| {
            tv.no_position = true;
            tv.starts_late = Duration::from_millis(350);
        });
        song.seek(END - 4.0);
        let starts = song.starts();
        song.until(30.0, |_| song.starts() == starts + 1);
        song.sings("song-one");
        (song, starts)
    };
    // The receiver gives up in the repetition as well.
    let (song, starts) = again();
    let from = Instant::now();
    let over = song.until(60.0, |s| {
        assert_eq!(s["current_item"]["id"], "song-one");
        assert_ne!(s["cast"]["phase"], "waiting_network");
        if song.tv(|tv| tv.media.as_ref().unwrap().position > 0.7) {
            song.tv(|tv| tv.state = "STOPPED");
        }
        s["cast"]["connected"] == false && s["cast"]["auto_reconnect"].is_null()
    });
    // It answered to the last, so the cast ends and the Host has the song.
    assert_eq!(over["cast"]["error_code"], "cast_transport_stopped");
    assert_eq!(over["cast"]["owns_playback"], false);
    assert_eq!(over["media_output"]["target"], "local");
    let more = song.starts() - starts;
    eprintln!("{more} starts in {:.1}s", from.elapsed().as_secs_f64());
    // The limit of one recovery holds for all of them.
    assert_eq!(more, RECONNECT_BACKOFF.len());
    drop(song);

    for command in ["seek", "pause", "next"] {
        let (song, starts) = again();
        match command {
            "seek" => {
                // The file begins later than that and has to be made again.
                song.seek(8.0);
                assert_eq!(song.starts(), starts + 2);
                song.stays(8.0);
                // The Host cannot see where such a receiver is.
                let position = song.tv(|tv| tv.media.as_ref().unwrap().position);
                assert!((14.0..24.0).contains(&position), "{position}");
            }
            "pause" => {
                song.command("pause");
                song.stays(10.0);
                assert_eq!(song.host.snapshot()["cast"]["is_paused"], true);
                assert_eq!(song.starts(), starts + 1);
                song.tv(|tv| tv.jumps = Some(ALL));
                song.command("play");
                song.until(12.0, |s| s["current_item"]["id"] == "song-two");
                song.once("song-one");
            }
            _ => {
                song.command("next");
                song.sings("song-two");
                song.once("song-one");
                thread::sleep(Duration::from_secs(8));
                assert_eq!(song.host.snapshot()["current_item"]["id"], "song-two");
            }
        }
    }
}

/// The place is the right one, but nothing was heard yet.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_receiver_that_only_loads_the_end() {
    let _serial = serial();
    for clock in [true, false] {
        // The output begins there: a Seek that the Host checks by the position.
        let song = Song::reading("file", false, Some(ALL));
        song.seek(END - 4.0);
        let output = |on: bool| {
            song.host
                .post("/api/cast/output", json!({"enabled":on}))
                .unwrap();
            song.until(8.0, |s| s["cast"]["busy"] == false);
        };
        output(false);
        song.until(8.0, |s| s["cast"]["owns_playback"] == false);
        song.tv(|tv| tv.starts_late = Duration::from_secs(20));
        let starts = song.starts();
        song.host
            .post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
        song.until(8.0, |_| song.starts() == starts + 1);
        // Play has to be answered by PLAYING before the Seek comes.
        song.tv(|tv| tv.loading = Default::default());
        song.until(8.0, |_| song.tv(|tv| tv.actions.last().unwrap() == "Seek"));
        song.tv(|tv| tv.no_position = !clock);
        thread::sleep(Duration::from_millis(3600));
        song.tv(|tv| {
            assert!(tv.loading.load(Ordering::Acquire));
            tv.state = "STOPPED";
            tv.media.as_mut().unwrap().position = 0.0;
        });
        song.stays(6.0);
        drop(song);

        // The same after a Seek of the user.
        let song = Song::reading("file", false, Some(ALL));
        song.tv(|tv| {
            tv.no_position = !clock;
            tv.starts_late = Duration::from_secs(20);
        });
        song.try_command("seek-absolute", Some(END - 4.0)).unwrap();
        thread::sleep(Duration::from_millis(4300));
        song.tv(|tv| {
            assert!(tv.loading.load(Ordering::Acquire));
            tv.state = "STOPPED";
            tv.media.as_mut().unwrap().position = 0.0;
        });
        song.stays(6.0);
    }
}

/// It began to play, then something came between, and it gave up.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn an_end_that_was_interrupted() {
    let _serial = serial();
    for clock in [true, false] {
        for between in ["TRANSITIONING", "STOPPED"] {
            let song = Song::new("file", false);
            song.tv(|tv| tv.no_position = !clock);
            song.seek(END - 5.0);
            thread::sleep(Duration::from_millis(1100));
            song.tv(|tv| tv.state = between);
            if between == "STOPPED" {
                thread::sleep(Duration::from_millis(2900));
                // Playing again, but nobody knows where. The Host has to hear it.
                let asked = song.tv(|tv| {
                    tv.state = "PLAYING";
                    tv.no_position = true;
                    tv.stalled = true;
                    tv.actions.len()
                });
                song.until(6.0, |_| {
                    song.tv(|tv| {
                        let since = tv.actions[asked..].iter();
                        let mut since = since.skip_while(|action| *action != "GetTransportInfo");
                        since.any(|action| action == "GetPositionInfo")
                    })
                });
            } else {
                thread::sleep(Duration::from_millis(3500));
            }
            song.tv(|tv| {
                assert!(tv.media.as_ref().unwrap().position < END - 2.0);
                tv.state = "STOPPED";
                tv.media.as_mut().unwrap().position = 0.0;
            });
            eprintln!("clock={clock} {between}");
            song.stays(6.0);
        }
    }
}

/// STOPPED for a while after the Seek, then it plays.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_receiver_that_begins_late_after_a_seek() {
    let _serial = serial();
    for wait in [3000, 6000] {
        let song = Song::new("file", false);
        song.try_command("seek-absolute", Some(END - 5.0)).unwrap();
        song.until(3.0, |_| {
            song.tv(|tv| tv.actions.iter().any(|a| a == "Seek"))
        });
        song.tv(|tv| tv.state = "STOPPED");
        let (from, starts) = (Instant::now(), song.starts());
        while from.elapsed() < Duration::from_millis(wait) {
            assert_eq!(song.starts(), starts, "after {:?}", from.elapsed());
            thread::sleep(Duration::from_millis(20));
        }
        song.tv(|tv| tv.state = "PLAYING");
        song.ends("song-one", "song-two", 5.0, 0);
    }
    // It never does.
    let song = Song::new("file", false);
    song.try_command("seek-absolute", Some(END - 5.0)).unwrap();
    song.until(3.0, |_| {
        song.tv(|tv| tv.actions.iter().any(|a| a == "Seek"))
    });
    song.tv(|tv| tv.state = "STOPPED");
    let (from, starts) = (Instant::now(), song.starts());
    song.until(20.0, |_| song.starts() == starts + 1);
    eprintln!("given up after {:.1}s", from.elapsed().as_secs_f64());
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn a_stop_that_is_not_the_end() {
    let _serial = serial();
    for l1 in [false, true] {
        // In the middle of the song.
        let song = Song::new("file", l1);
        song.seek(10.0);
        thread::sleep(Duration::from_millis(300));
        song.tv(|tv| tv.state = "STOPPED");
        song.stays(8.0);
        drop(song);

        // Near the end, but at once.
        let song = Song::new("file", l1);
        song.tv(|tv| tv.no_position = true);
        song.seek(END - 3.0);
        thread::sleep(Duration::from_millis(800));
        song.tv(|tv| tv.state = "STOPPED");
        song.stays(8.0);
        drop(song);

        // Without the last part of the file.
        let song = Song::reading("file", l1, Some((0.0, 0.3)));
        song.tv(|tv| tv.no_position = true);
        song.seek(END - 3.0);
        song.stays(8.0);
        drop(song);

        // After a look at the last kilobytes for the length.
        let song = Song::reading("file", l1, Some((0.8, 1.0)));
        song.tv(|tv| tv.no_position = true);
        song.seek(END - 3.0);
        song.stays(8.0);
        drop(song);

        // It names another place once it has stopped.
        let song = Song::new("file", l1);
        song.tv(|tv| tv.no_position = true);
        song.seek(END - 3.0);
        song.until(5.0, |_| song.tv(|tv| tv.state == "STOPPED"));
        song.tv(|tv| {
            tv.no_position = false;
            tv.media.as_mut().unwrap().position = 12.0;
        });
        song.stays(8.0);
        drop(song);

        // The seek back to the middle counts, not the one before.
        let song = Song::new("file", l1);
        song.seek(END - 2.0);
        song.seek(10.0);
        thread::sleep(Duration::from_millis(1500));
        song.tv(|tv| tv.state = "STOPPED");
        song.stays(8.0);
        drop(song);

        // Paused by the user, whatever the receiver does with it.
        let song = Song::new("file", l1);
        song.seek(END - 2.0);
        thread::sleep(Duration::from_millis(700));
        song.command("pause");
        song.tv(|tv| tv.state = "STOPPED");
        song.stays(7.0);
        assert_eq!(song.host.snapshot()["cast"]["is_paused"], true);
        drop(song);

        // Something else plays there now.
        let song = Song::new("file", l1);
        song.seek(END - 2.0);
        thread::sleep(Duration::from_millis(700));
        song.tv(|tv| tv.track_uri = Some("http://192.0.2.1/other.ts".into()));
        song.stays(7.0);
    }

    // Another track in the middle of the song.
    let song = Song::new("file", false);
    let starts = song.starts();
    song.other_track();
    song.until(6.0, |s| {
        song.starts() == starts + 1 && s["cast"]["busy"] == false
    });
    song.tv(|tv| tv.state = "STOPPED");
    song.stays(8.0);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real transport polling"]
fn commands_after_a_seek_near_the_end() {
    let _serial = serial();
    for l1 in [false, true] {
        for command in ["next", "pause", "off", "disconnect"] {
            let song = Song::new("file", l1);
            song.seek(END - 1.0);
            song.until(3.0, |_| song.tv(|tv| tv.state == "STOPPED"));
            thread::sleep(Duration::from_millis(200));
            match command {
                "off" => {
                    song.host
                        .post("/api/cast/output", json!({"enabled":false}))
                        .unwrap();
                    song.until(8.0, |s| s["cast"]["owns_playback"] == false);
                }
                "disconnect" => {
                    song.host.post("/api/cast/disconnect", json!({})).unwrap();
                    song.until(8.0, |s| s["cast"]["connected"] == false);
                }
                "next" => {
                    song.command("next");
                    song.sings("song-two");
                    song.once("song-one");
                    thread::sleep(Duration::from_secs(5));
                    let snap = song.host.snapshot();
                    assert_eq!(snap["current_item"]["id"], "song-two");
                    continue;
                }
                _ => {
                    song.command("pause");
                    thread::sleep(Duration::from_secs(5));
                }
            }
            assert_eq!(song.host.snapshot()["current_item"]["id"], "song-one");
        }
    }
}
