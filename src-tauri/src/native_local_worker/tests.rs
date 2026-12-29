// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Executable failure-path tests for the shared worker. A scripted backend
//! replaces only the platform decoder, sink, stage and input; the worker,
//! bridge, retirement fence, tickets and timeline are the production code.
use super::*;
use serde::Deserialize;
use std::cell::Cell;

#[derive(Default)]
struct World {
    stage_active: bool,
    /// The picture's layer refuses everything until the next reset.
    stage_failed: bool,
    token: u64,
    delivered: u64,
    duration: i64,
    /// An end seek reaches the decoder end without a new picture.
    end_without_frame: bool,
    input_valid: bool,
    /// Next opens fail; `true` leaves an undisposed partial sink.
    open_failure: Option<bool>,
    close_failures: usize,
    sinks_open: usize,
    max_sinks: usize,
    sinks_opened: usize,
    /// One-shot loss of the current sink's device timeline.
    lose_clock: bool,
    consume: i64,
    gains: Vec<f32>,
    log: Vec<&'static str>,
}
type Shared = Arc<Mutex<World>>;
fn lock(world: &Shared) -> std::sync::MutexGuard<'_, World> {
    world.lock().unwrap()
}

struct FakeStage(Shared);
impl StageOps for FakeStage {
    fn reset(&self, _enabled: bool) -> u64 {
        let mut world = lock(&self.0);
        world.token += 1;
        world.stage_failed = false;
        world.delivered = 0;
        world.token
    }
    fn active(&self) -> bool {
        lock(&self.0).stage_active
    }
    fn failed(&self) -> bool {
        lock(&self.0).stage_failed
    }
    fn delivered(&self) -> u64 {
        lock(&self.0).delivered
    }
    fn primed(&self) -> bool {
        lock(&self.0).delivered > 0
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct FakeIdentity {
    playback_generation: u64,
    item_id: String,
    item_incarnation_id: String,
    selected_audio_variant_id: String,
    artifact_set_id: String,
}

#[derive(Clone)]
struct FakeSource(Shared);
struct FakeInput(Shared);
impl Drop for FakeInput {
    fn drop(&mut self) {
        lock(&self.0).log.push("input-released");
    }
}
struct FakeVideo {
    world: Shared,
    presented: u64,
}
impl Drop for FakeVideo {
    fn drop(&mut self) {
        lock(&self.world).log.push("video-closed");
    }
}
struct FakeAudio {
    world: Shared,
    started: Cell<bool>,
    submitted: Cell<i64>,
    consumed: Cell<i64>,
    closed: bool,
}

struct Fake;
impl Backend for Fake {
    const PLATFORM: &'static str = "test";
    type Identity = FakeIdentity;
    type Source = FakeSource;
    type Input = FakeInput;
    type Media = Shared;
    type Stage = FakeStage;
    type Video = FakeVideo;
    type Audio = FakeAudio;

    fn available(_: &FakeSource) -> bool {
        true
    }
    fn preferred(_: &FakeSource) -> bool {
        true
    }
    fn set_preferred(_: &FakeSource, _: bool) -> bool {
        true
    }
    fn open_input(
        source: &FakeSource,
        _client: String,
        _identity: FakeIdentity,
    ) -> Option<(FakeInput, Shared)> {
        lock(&source.0).log.push("input-pinned");
        Some((FakeInput(source.0.clone()), source.0.clone()))
    }
    fn input_valid(input: &FakeInput) -> bool {
        lock(&input.0).input_valid
    }
    fn input_audio_end(input: &FakeInput) -> i64 {
        lock(&input.0).duration
    }
    fn input_read(_: &mut FakeInput, _: i64, _: f32, out: &mut [f32]) -> bool {
        out.fill(0.);
        true
    }
    fn stage_available(_: &FakeStage) -> bool {
        true
    }
    fn stage_surface(_: &FakeStage, _: bool, _: [f64; 4]) -> bool {
        true
    }
    fn video_open(world: Shared) -> Result<(FakeVideo, i64), Failure> {
        let duration = lock(&world).duration;
        Ok((
            FakeVideo {
                world,
                presented: 0,
            },
            duration,
        ))
    }
    fn video_seek(video: &mut FakeVideo, _: i64) -> bool {
        video.presented = 0;
        true
    }
    fn video_tick(
        video: &mut FakeVideo,
        _: &FakeStage,
        token: u64,
        frame: i64,
    ) -> Result<VideoTick, Failure> {
        let mut world = lock(&video.world);
        let at_end = frame >= world.duration - RATE / 50;
        if video.presented != token {
            if at_end && world.end_without_frame {
                return Ok(VideoTick::Ended);
            }
            video.presented = token;
            if token == world.token {
                world.delivered += 1;
            }
            return Ok(VideoTick::Presented);
        }
        Ok(if at_end {
            VideoTick::Ended
        } else {
            VideoTick::Waiting
        })
    }
    fn audio_open(stage: &FakeStage) -> AudioOpen<FakeAudio> {
        let mut world = lock(&stage.0);
        let sink = FakeAudio {
            world: stage.0.clone(),
            started: Cell::new(false),
            submitted: Cell::new(0),
            consumed: Cell::new(0),
            closed: false,
        };
        match world.open_failure.take() {
            Some(false) => AudioOpen::Failed,
            failure => {
                world.sinks_open += 1;
                world.sinks_opened += 1;
                world.max_sinks = world.max_sinks.max(world.sinks_open);
                if failure.is_some() {
                    AudioOpen::Unconfirmed(sink)
                } else {
                    AudioOpen::Opened(sink)
                }
            }
        }
    }
    fn audio_space(audio: &FakeAudio) -> bool {
        audio.submitted.get() - audio.consumed.get() < 12 * CHUNK as i64
    }
    fn audio_push(audio: &FakeAudio, samples: &[f32]) -> bool {
        audio
            .submitted
            .set(audio.submitted.get() + samples.len() as i64 / 2);
        true
    }
    fn audio_start(audio: &FakeAudio) -> bool {
        audio.started.set(true);
        true
    }
    fn audio_pause(audio: &FakeAudio) -> bool {
        audio.started.set(false);
        true
    }
    fn audio_gain(audio: &FakeAudio, gain: f32) -> bool {
        lock(&audio.world).gains.push(gain);
        true
    }
    fn audio_clock(audio: &FakeAudio) -> AudioReading {
        let mut world = lock(&audio.world);
        if std::mem::take(&mut world.lose_clock) {
            return AudioReading::Lost;
        }
        if audio.started.get() {
            let next = (audio.consumed.get() + world.consume).min(audio.submitted.get());
            audio.consumed.set(next);
        }
        AudioReading::Played(audio.consumed.get())
    }
    fn audio_close(audio: &mut FakeAudio) -> bool {
        if audio.closed {
            return true;
        }
        let mut world = lock(&audio.world);
        if world.close_failures > 0 {
            world.close_failures -= 1;
            return false;
        }
        audio.closed = true;
        world.sinks_open -= 1;
        world.log.push("audio-closed");
        true
    }
}

fn world(seconds: i64) -> Shared {
    Arc::new(Mutex::new(World {
        stage_active: true,
        duration: seconds * RATE,
        input_valid: true,
        consume: 2048,
        ..World::default()
    }))
}
fn bridge(world: &Shared) -> Bridge<Fake> {
    Bridge::with_stage(FakeStage(world.clone()), FakeSource(world.clone()))
}
fn program() -> Value {
    json!({"playback_generation": 3, "item_id": "song", "item_incarnation_id": "inc",
        "selected_audio_variant_id": "variant", "artifact_set_id": "set"})
}
fn load(execution: &str, play: bool, start: f64) -> Value {
    json!({"op": "load", "program": program(), "execution_id": execution, "client_id": "host",
        "start_seconds": start, "play": play,
        "settings": {"volume": 0.5, "muted": false, "key_shift": 0, "av_delay_ms": 0}})
}
fn op(name: &str, execution: &str) -> Value {
    json!({"op": name, "program": program(), "execution_id": execution})
}
fn send(bridge: &mut Bridge<Fake>, body: Value) -> u64 {
    let reply = bridge.request(json!({"method": "command", "body": body}));
    reply["ticket"]
        .as_u64()
        .unwrap_or_else(|| panic!("command was not admitted: {reply}"))
}
fn status(bridge: &mut Bridge<Fake>) -> Value {
    bridge.request(json!({"method": "status"}))
}

/// Polls like the document does and keeps every message.
struct Inbox(Vec<Value>);
impl Inbox {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn pump(&mut self, bridge: &mut Bridge<Fake>) {
        let response = bridge.request(json!({"method": "poll"}));
        self.0
            .extend(response["messages"].as_array().cloned().unwrap_or_default());
    }
    fn until(&mut self, bridge: &mut Bridge<Fake>, what: &str, done: impl Fn(&[Value]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            self.pump(bridge);
            if done(&self.0) {
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out waiting for {what}: {:#?}", self.0);
    }
    fn reply(&mut self, bridge: &mut Bridge<Fake>, ticket: u64) -> Value {
        self.until(bridge, "command reply", |m| {
            m.iter().any(|v| v["ticket"] == ticket)
        });
        self.0.iter().find(|v| v["ticket"] == ticket).unwrap()["result"].clone()
    }
    fn observed(&mut self, bridge: &mut Bridge<Fake>, execution: &str, kind: &str) -> Value {
        let matches = |v: &Value| {
            v["observation"]["type"] == kind && v["observation"]["execution_id"] == execution
        };
        self.until(bridge, kind, |m| m.iter().any(matches));
        self.0.iter().find(|v| matches(v)).unwrap()["observation"].clone()
    }
    fn kinds(&self, execution: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|v| v["observation"]["execution_id"] == execution)
            .map(|v| v["observation"]["type"].as_str().unwrap().to_owned())
            .collect()
    }
}
fn wait_status(bridge: &mut Bridge<Fake>, what: &str, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let value = status(bridge);
        if done(&value) {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {value}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn drained_eos_follows_video_end_and_the_sink_closes_first() {
    let world = world(1);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    let ticket = send(&mut bridge, load("a", true, 0.));
    assert_eq!(inbox.reply(&mut bridge, ticket)["accepted"], true);
    inbox.observed(&mut bridge, "a", "eos");
    let kinds = inbox.kinds("a");
    let at = |kind: &str| kinds.iter().position(|k| k == kind).unwrap();
    assert!(at("ready") < at("playing") && at("playing") < at("eos"));
    let world = lock(&world);
    assert_eq!(world.sinks_open, 0, "EOS is announced after the sink stops");
    assert_eq!(world.max_sinks, 1);
    assert_eq!(
        world.gains.first(),
        Some(&0.5),
        "load applies its settings atomically"
    );
}

#[test]
fn unconfirmed_sink_close_fences_replacement_until_a_retry_succeeds() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 0.));
    inbox.observed(&mut bridge, "a", "playing");
    lock(&world).close_failures = 4;
    let stop = send(&mut bridge, op("stop", "a"));
    let reply = inbox.reply(&mut bridge, stop);
    assert_eq!(reply["code"], RETIREMENT_PENDING);
    assert_eq!(reply["retirement_pending"], true);
    let pending = status(&mut bridge);
    assert_eq!(pending["retirement_pending"], true);
    assert_eq!(pending["active_execution"], Value::Null);
    // A replacement cannot open a second sink while the first is unconfirmed.
    let early = send(&mut bridge, load("b", true, 0.));
    let early = inbox.reply(&mut bridge, early);
    if early["accepted"] != true {
        assert_eq!(early["code"], RETIREMENT_PENDING);
    }
    wait_status(&mut bridge, "retirement", |s| {
        s["retirement_pending"] == false
    });
    let stop_b = send(&mut bridge, op("stop", "b"));
    assert_eq!(inbox.reply(&mut bridge, stop_b)["accepted"], true);
    let next = send(&mut bridge, load("c", true, 0.));
    assert_eq!(inbox.reply(&mut bridge, next)["accepted"], true);
    inbox.observed(&mut bridge, "c", "playing");
    assert_eq!(
        lock(&world).max_sinks,
        1,
        "two sinks were never open together"
    );
}

#[test]
fn a_repeated_stop_after_a_lost_reply_is_idempotent() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 0.));
    inbox.observed(&mut bridge, "a", "ready");
    // The first reply is never read (lost IPC); status alone confirms it.
    send(&mut bridge, op("stop", "a"));
    wait_status(&mut bridge, "execution retirement", |s| {
        s["active_execution"].is_null() && s["retirement_pending"] == false
    });
    assert_eq!(lock(&world).sinks_open, 0);
    let again = send(&mut bridge, op("stop", "a"));
    assert_eq!(inbox.reply(&mut bridge, again)["accepted"], true);
}

#[test]
fn delayed_commands_cannot_revive_a_retired_execution() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", false, 0.));
    inbox.observed(&mut bridge, "a", "ready");
    let stop = send(&mut bridge, op("stop", "a"));
    assert_eq!(inbox.reply(&mut bridge, stop)["accepted"], true);
    let mut settings = op("settings", "a");
    settings["volume"] = json!(0.2);
    for body in [
        settings,
        op("play", "a"),
        json!({"op": "seek", "program": program(), "execution_id": "a", "seconds": 1.0}),
        load("a", true, 0.),
    ] {
        let ticket = send(&mut bridge, body);
        assert_eq!(inbox.reply(&mut bridge, ticket)["code"], STALE);
    }
    assert!(status(&mut bridge)["active_execution"].is_null());
    assert_eq!(lock(&world).sinks_opened, 1);
}

#[test]
fn document_replacement_retires_the_execution_and_its_observations() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 0.));
    inbox.observed(&mut bridge, "a", "playing");
    lock(&world).close_failures = 2;
    bridge.retire_document();
    assert_eq!(status(&mut bridge)["retirement_pending"], true);
    wait_status(&mut bridge, "document retirement", |s| {
        s["retirement_pending"] == false && s["active_execution"].is_null()
    });
    assert_eq!(lock(&world).sinks_open, 0);
    let mut next = Inbox::new();
    next.pump(&mut bridge);
    assert!(
        next.0
            .iter()
            .all(|v| v["observation"]["execution_id"] != "a"),
        "a retired document's observations are not delivered"
    );
    let ticket = send(&mut bridge, load("b", true, 0.));
    assert_eq!(next.reply(&mut bridge, ticket)["accepted"], true);
    next.observed(&mut bridge, "b", "playing");
    assert_eq!(lock(&world).max_sinks, 1);
}

#[test]
fn the_event_bound_never_drops_a_command_reply() {
    let events: Events = Arc::new(Mutex::new(VecDeque::new()));
    for ticket in 1..=COMMAND_LIMIT as u64 {
        push_event(&events, 1, json!({"ticket": ticket, "result": accepted()}));
        for seq in 0..20 {
            push_event(
                &events,
                1,
                json!({"observation": {"type": "paused", "seq": seq, "execution_id": "a"}}),
            );
        }
    }
    let queue = events.lock().unwrap();
    assert!(queue.len() <= EVENT_LIMIT);
    let tickets: Vec<u64> = queue
        .iter()
        .filter_map(|(_, v)| v["ticket"].as_u64())
        .collect();
    assert_eq!(tickets, (1..=COMMAND_LIMIT as u64).collect::<Vec<_>>());
}

#[test]
fn an_end_seek_without_a_picture_settles_and_drains() {
    let world = world(2);
    lock(&world).end_without_frame = true;
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", false, 0.));
    inbox.observed(&mut bridge, "a", "ready");
    let ticket = send(
        &mut bridge,
        json!({"op": "seek", "program": program(), "execution_id": "a", "seconds": 2.0, "play": true}),
    );
    let id = inbox.reply(&mut bridge, ticket)["seek_id"]
        .as_u64()
        .unwrap();
    inbox.until(&mut bridge, "end seek settlement", |m| {
        m.iter().any(|v| {
            v["observation"]["type"] == "seek-settled" && v["observation"]["seek_id"] == id
        })
    });
    inbox.observed(&mut bridge, "a", "eos");
    assert!(inbox.kinds("a").iter().all(|k| k != "error"));
}

#[test]
fn a_seek_while_the_stage_is_inactive_settles_and_prerolls_on_return() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 0.));
    inbox.observed(&mut bridge, "a", "playing");
    lock(&world).stage_active = false;
    inbox.until(&mut bridge, "suspended sink", |_| {
        lock(&world).sinks_open == 0
    });
    let ticket = send(
        &mut bridge,
        json!({"op": "seek", "program": program(), "execution_id": "a", "seconds": 10.0}),
    );
    let id = inbox.reply(&mut bridge, ticket)["seek_id"]
        .as_u64()
        .unwrap();
    assert!(inbox.0.iter().any(|v| {
        v["observation"]["type"] == "seek-settled" && v["observation"]["seek_id"] == id
    }));
    let before = inbox.kinds("a").iter().filter(|k| *k == "playing").count();
    lock(&world).stage_active = true;
    inbox.until(&mut bridge, "resumed playback", |m| {
        m.iter()
            .filter(|v| {
                v["observation"]["type"] == "playing" && v["observation"]["execution_id"] == "a"
            })
            .count()
            > before
    });
    let resumed = inbox
        .0
        .iter()
        .rev()
        .find(|v| v["observation"]["type"] == "playing")
        .unwrap();
    assert!(resumed["observation"]["position"].as_f64().unwrap() >= 10.0);
}

#[test]
fn a_layer_that_failed_while_the_app_was_away_does_not_end_the_song() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 0.));
    inbox.observed(&mut bridge, "a", "playing");
    {
        let mut world = lock(&world);
        world.stage_active = false;
        world.stage_failed = true;
    }
    inbox.until(&mut bridge, "suspended sink", |_| {
        lock(&world).sinks_open == 0
    });
    let before = inbox.kinds("a").iter().filter(|k| *k == "playing").count();
    lock(&world).stage_active = true;
    inbox.until(&mut bridge, "resumed playback", |m| {
        m.iter()
            .filter(|v| {
                v["observation"]["type"] == "playing" && v["observation"]["execution_id"] == "a"
            })
            .count()
            > before
    });
    assert!(inbox.kinds("a").iter().all(|k| k != "error"));
    // On the screen the same failure still ends it.
    lock(&world).stage_failed = true;
    inbox.observed(&mut bridge, "a", "error");
    let error = inbox
        .0
        .iter()
        .rev()
        .find(|v| v["observation"]["type"] == "error")
        .unwrap();
    assert_eq!(error["observation"]["code"], "native-render-failed");
}

#[test]
fn a_lost_device_timeline_rebuilds_the_sink_at_the_consumed_position() {
    let world = world(30);
    {
        let mut world = lock(&world);
        world.consume = 256;
    }
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 5.));
    inbox.observed(&mut bridge, "a", "playing");
    let mut settings = op("settings", "a");
    settings["muted"] = json!(true);
    let ticket = send(&mut bridge, settings);
    assert_eq!(inbox.reply(&mut bridge, ticket)["accepted"], true);
    let before = inbox.observed(&mut bridge, "a", "position")["position"]
        .as_f64()
        .unwrap();
    lock(&world).lose_clock = true;
    inbox.until(&mut bridge, "route recovery", |m| {
        m.iter()
            .any(|v| v["observation"]["code"] == "native-audio-route-changed")
    });
    let recovery = inbox
        .0
        .iter()
        .find(|v| v["observation"]["code"] == "native-audio-route-changed")
        .unwrap()["observation"]
        .clone();
    assert_eq!(recovery["fatal"], false);
    assert!(recovery["position"].as_f64().unwrap() >= before);
    let world = lock(&world);
    assert_eq!(world.sinks_opened, 2);
    assert_eq!(
        world.max_sinks, 1,
        "the lost sink closed before its replacement"
    );
    assert_eq!(world.gains.last(), Some(&0.), "mute survives the rebuild");
    drop(world);
    assert!(
        inbox
            .kinds("a")
            .iter()
            .all(|k| k != "eos" && k != "stopped")
    );
    assert!(!inbox.0.iter().any(|v| v["observation"]["fatal"] == true));
}

#[test]
fn a_partial_sink_left_by_a_failed_open_is_fenced_until_disposed() {
    let world = world(30);
    {
        let mut world = lock(&world);
        world.open_failure = Some(true);
        world.close_failures = 3;
    }
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    let ticket = send(&mut bridge, load("a", true, 0.));
    assert_eq!(
        inbox.reply(&mut bridge, ticket)["code"],
        "native-audio-open"
    );
    assert_eq!(status(&mut bridge)["retirement_pending"], true);
    wait_status(&mut bridge, "partial sink disposal", |s| {
        s["retirement_pending"] == false
    });
    assert_eq!(lock(&world).sinks_open, 0);
    let ticket = send(&mut bridge, load("b", true, 0.));
    assert_eq!(inbox.reply(&mut bridge, ticket)["accepted"], true);
}

#[test]
fn teardown_closes_the_decoder_before_releasing_the_input_pins() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 0.));
    inbox.observed(&mut bridge, "a", "playing");
    let stop = send(&mut bridge, op("stop", "a"));
    assert_eq!(inbox.reply(&mut bridge, stop)["accepted"], true);
    let log = lock(&world).log.clone();
    let at = |entry: &str| log.iter().rposition(|e| *e == entry).unwrap();
    assert!(at("audio-closed") < at("input-released"));
    assert!(at("video-closed") < at("input-released"));
}

#[test]
fn an_invalidated_claim_stops_the_execution() {
    let world = world(30);
    let mut bridge = bridge(&world);
    let mut inbox = Inbox::new();
    send(&mut bridge, load("a", true, 0.));
    inbox.observed(&mut bridge, "a", "playing");
    lock(&world).input_valid = false;
    let error = inbox.observed(&mut bridge, "a", "error");
    assert_eq!(error["code"], STALE);
    assert_eq!(error["fatal"], true);
    wait_status(&mut bridge, "retirement", |s| {
        s["active_execution"].is_null()
    });
    assert_eq!(lock(&world).sinks_open, 0);
}

#[test]
fn raw_video_ticks_map_failures_to_a_decoder_error() {
    assert_eq!(VideoTick::from_raw(0), Ok(VideoTick::Waiting));
    assert_eq!(VideoTick::from_raw(1), Ok(VideoTick::Presented));
    assert_eq!(VideoTick::from_raw(2), Ok(VideoTick::Ended));
    assert_eq!(VideoTick::from_raw(-1), Err("native-video-decode"));
}
