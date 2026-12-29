// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared macOS, iOS and Windows native playback worker. The platform adapters
//! supply the video decoder, audio sink and stage through [`Backend`]. Exact
//! AppState admission and libav/Signalsmith PCM are shared with Android.
//!
//! Retirement contract: an execution is retired only after its audio sink is
//! positively closed. A sink whose close cannot be confirmed is kept and
//! retried by the worker; while any such sink exists `retirement_pending`
//! stays true and no replacement sink opens. Stop is idempotent, so a lost
//! reply can be repeated or replaced by a status query (`active_execution`).
use crate::native_media_clock::{AudioReading, RATE, Timeline};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashSet, VecDeque},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const CHUNK: usize = 1024;
/// Audio pushed per pump is bounded by the sink's own queue (about 250 ms on
/// every platform), so video decode or a command can occupy the worker for
/// that long without an underrun.
const FILL_LIMIT: usize = 16;
const MAX_DURATION: i64 = 21_600 * RATE;
const COMMAND_LIMIT: usize = 32;
const EVENT_LIMIT: usize = 256;
const WATCHDOG: Duration = Duration::from_secs(5);
const RETIRE_RETRY: Duration = Duration::from_millis(250);
pub(crate) type Failure = &'static str;

/// The previous sink of this shell has not been positively retired.
pub(crate) const RETIREMENT_PENDING: Failure = "native-retirement-pending";
pub(crate) const UNAVAILABLE: Failure = "native-unavailable";
const STALE: Failure = "stale-program";
const INVALID_COMMAND: Failure = "native-invalid-command";
const AUDIO_LOST: Failure = "native-audio-lost";

/// Result of opening a platform audio sink.
pub(crate) enum AudioOpen<A> {
    Opened(A),
    /// Nothing remains to retire.
    Failed,
    /// Opening failed and the partial sink could not be disposed. The worker
    /// keeps retrying its close before any replacement sink opens.
    Unconfirmed(A),
}

/// One bounded unit of video work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoTick {
    Waiting,
    Presented,
    Ended,
}

impl VideoTick {
    pub(crate) fn from_raw(value: i32) -> Result<Self, Failure> {
        match value {
            0 => Ok(Self::Waiting),
            1 => Ok(Self::Presented),
            2 => Ok(Self::Ended),
            _ => Err("native-video-decode"),
        }
    }
}

/// Worker-facing stage operations. They read atomics or dispatch bounded work
/// to the UI thread; final release happens there.
pub(crate) trait StageOps: Send + Sync + 'static {
    /// Invalidate presented pictures and return the next presentation token.
    fn reset(&self, enabled: bool) -> u64;
    fn active(&self) -> bool;
    fn failed(&self) -> bool;
    fn delivered(&self) -> u64;
    fn primed(&self) -> bool;
    /// An interruption that forbids automatic resume (iOS).
    fn take_pause(&self) -> bool {
        false
    }
    /// The platform audio session or route was reset (iOS).
    fn take_audio_reset(&self) -> bool {
        false
    }
}

/// Platform adapter. Decoder, sink and input handles never leave the worker
/// thread; the stage and source are shared with the UI thread.
pub(crate) trait Backend: Sized + 'static {
    const PLATFORM: &'static str;
    type Identity: serde::de::DeserializeOwned;
    type Source: Clone + Send + 'static;
    type Input;
    type Media;
    type Stage: StageOps;
    type Video;
    type Audio;

    fn available(source: &Self::Source) -> bool;
    fn preferred(source: &Self::Source) -> bool;
    fn set_preferred(source: &Self::Source, enabled: bool) -> bool;
    fn open_input(
        source: &Self::Source,
        client: String,
        identity: Self::Identity,
    ) -> Option<(Self::Input, Self::Media)>;
    fn input_valid(input: &Self::Input) -> bool;
    fn input_audio_end(input: &Self::Input) -> i64;
    fn input_read(input: &mut Self::Input, start: i64, key: f32, out: &mut [f32]) -> bool;
    /// Main thread only.
    fn stage_available(stage: &Self::Stage) -> bool;
    /// Main thread only.
    fn stage_surface(stage: &Self::Stage, visible: bool, rect: [f64; 4]) -> bool;
    /// Open the decoder over an authorized input. Returns its duration in frames.
    fn video_open(media: Self::Media) -> Result<(Self::Video, i64), Failure>;
    fn video_seek(video: &mut Self::Video, frame: i64) -> bool;
    fn video_tick(
        video: &mut Self::Video,
        stage: &Self::Stage,
        token: u64,
        frame: i64,
    ) -> Result<VideoTick, Failure>;
    fn audio_open(stage: &Self::Stage) -> AudioOpen<Self::Audio>;
    fn audio_space(audio: &Self::Audio) -> bool;
    fn audio_push(audio: &Self::Audio, samples: &[f32]) -> bool;
    fn audio_start(audio: &Self::Audio) -> bool;
    fn audio_pause(audio: &Self::Audio) -> bool;
    fn audio_gain(audio: &Self::Audio, gain: f32) -> bool;
    fn audio_clock(audio: &Self::Audio) -> AudioReading;
    /// Stop and dispose. Idempotent; true only once the sink is positively gone.
    fn audio_close(audio: &mut Self::Audio) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Settings {
    volume: f32,
    muted: bool,
    key: f32,
    delay_ms: i32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 1.,
            muted: false,
            key: 0.,
            delay_ms: 0,
        }
    }
}
impl Settings {
    fn updated(mut self, cmd: &Value) -> Result<Self, Failure> {
        let number = |name: &str, min: f64, max: f64| -> Result<Option<f64>, Failure> {
            match cmd.get(name) {
                None => Ok(None),
                Some(v) => v
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .map(|n| Some(n.clamp(min, max)))
                    .ok_or("native-invalid-settings"),
            }
        };
        if let Some(v) = number("volume", 0., 4.)? {
            self.volume = v as f32;
        }
        if let Some(v) = number("key_shift", -12., 12.)? {
            self.key = v as f32;
        }
        if let Some(v) = number("av_delay_ms", -5000., 5000.)? {
            self.delay_ms = v.round() as i32;
        }
        if let Some(v) = cmd.get("muted") {
            self.muted = v.as_bool().ok_or("native-invalid-settings")?;
        }
        Ok(self)
    }
    fn offset(self) -> i64 {
        i64::from(self.delay_ms) * RATE / 1000
    }
    fn gain(self) -> f32 {
        if self.muted { 0. } else { self.volume.min(1.) }
    }
}

fn accepted() -> Value {
    json!({"accepted": true})
}
fn rejected(reason: Failure) -> Value {
    let mut value = json!({"accepted": false, "code": reason});
    if reason == RETIREMENT_PENDING {
        value["retirement_pending"] = json!(true);
    }
    value
}

type Events = Arc<Mutex<VecDeque<(u64, Value)>>>;
fn push_event(events: &Events, epoch: u64, value: Value) {
    let Ok(mut queue) = events.lock() else {
        return;
    };
    // Position is the only high-frequency observation. Coalesce it, and when
    // the bound is reached drop observations, never a command reply: at most
    // COMMAND_LIMIT replies are outstanding and each releases a bridge ticket.
    if value["observation"]["type"] == "position" {
        queue.retain(|(e, v)| {
            *e != epoch
                || v["observation"]["type"] != "position"
                || v["observation"]["execution_id"] != value["observation"]["execution_id"]
        });
    }
    if queue.len() >= EVENT_LIMIT {
        let victim = queue
            .iter()
            .position(|(_, v)| v["observation"]["type"] == "position")
            .or_else(|| queue.iter().position(|(_, v)| v.get("ticket").is_none()));
        match victim {
            Some(index) => drop(queue.remove(index)),
            None if value.get("ticket").is_none() => return,
            None => {}
        }
    }
    queue.push_back((epoch, value));
}

/// Sinks whose close was not confirmed. Worker-thread only; the count is
/// published to the bridge for `retirement_pending`.
struct Retirements<B: Backend> {
    sinks: RefCell<Vec<B::Audio>>,
    count: Arc<AtomicUsize>,
}
impl<B: Backend> Retirements<B> {
    /// Close one sink. A failed close keeps it for retry.
    fn retire(&self, mut audio: B::Audio) -> bool {
        if B::audio_close(&mut audio) {
            return true;
        }
        let mut sinks = self.sinks.borrow_mut();
        sinks.push(audio);
        self.count.store(sinks.len(), Ordering::Release);
        false
    }
    /// Retry every unconfirmed close. True when none remains.
    fn settle(&self) -> bool {
        let mut sinks = self.sinks.borrow_mut();
        sinks.retain_mut(|audio| !B::audio_close(audio));
        self.count.store(sinks.len(), Ordering::Release);
        sinks.is_empty()
    }
}
impl<B: Backend> Drop for Retirements<B> {
    fn drop(&mut self) {
        // Worker exit: one more attempt. A sink that still cannot be closed is
        // deliberately leaked and stays counted, fencing replacement audio.
        if !self.settle() {
            for audio in self.sinks.take() {
                std::mem::forget(audio);
            }
        }
    }
}

/// Worker-thread services shared by the current execution.
struct Context<B: Backend> {
    stage: Arc<B::Stage>,
    events: Events,
    epoch: u64,
    retirements: Rc<Retirements<B>>,
}
impl<B: Backend> Clone for Context<B> {
    fn clone(&self) -> Self {
        Self {
            stage: self.stage.clone(),
            events: self.events.clone(),
            epoch: self.epoch,
            retirements: self.retirements.clone(),
        }
    }
}

struct Playback<B: Backend> {
    program: Value,
    execution: String,
    // Field order is drop order: the decoder and its file close before the
    // input releases the PCM reader and the cache pins.
    video: B::Video,
    input: B::Input,
    audio: Option<B::Audio>,
    context: Context<B>,
    token: u64,
    timeline: Timeline,
    settings: Settings,
    duration: i64,
    audio_end: i64,
    position: i64,
    desired: bool,
    playing: bool,
    started: bool,
    ready: bool,
    primed: bool,
    ended: bool,
    video_eof: bool,
    suspended: bool,
    sequence: u64,
    seek_id: u64,
    pending_seek: Option<u64>,
    last_advance: Instant,
    next_check: Instant,
    next_report: Instant,
    frames_before_reset: u64,
}
impl<B: Backend> Playback<B> {
    fn open(
        source: &B::Source,
        cmd: &Value,
        pending: Option<Settings>,
        context: Context<B>,
    ) -> Result<Self, Failure> {
        let (program, identity, execution) = identity::<B>(cmd)?;
        let client = string(cmd, "client_id", 128)?.to_owned();
        let seconds = finite(cmd, "start_seconds")?.max(0.);
        let desired = cmd["play"].as_bool().ok_or(INVALID_COMMAND)?;
        // Load carries the settings atomically; an earlier settings command is
        // only a compatibility path for the same execution.
        let settings = match cmd.get("settings") {
            None | Some(Value::Null) => pending.unwrap_or_default(),
            Some(value) if value.is_object() => Settings::default().updated(value)?,
            Some(_) => return Err("native-invalid-settings"),
        };
        let (input, media) =
            B::open_input(source, client, identity).ok_or("native-program-unavailable")?;
        let audio_end = B::input_audio_end(&input);
        let (video, duration) = B::video_open(media)?;
        if !(1..=MAX_DURATION).contains(&duration) {
            return Err("native-video-duration");
        }
        let position = frames(seconds, duration);
        let now = Instant::now();
        let mut player = Self {
            program,
            execution,
            video,
            input,
            audio: None,
            context,
            token: 0,
            timeline: Timeline::new(position, duration, audio_end, settings.offset()),
            settings,
            duration,
            audio_end,
            position,
            desired,
            playing: false,
            started: false,
            ready: false,
            primed: false,
            ended: false,
            video_eof: false,
            suspended: false,
            sequence: 0,
            seek_id: 0,
            pending_seek: None,
            last_advance: now,
            next_check: now,
            next_report: now,
            frames_before_reset: 0,
        };
        player.reset(position)?;
        Ok(player)
    }
    fn matches(&self, cmd: &Value) -> bool {
        cmd["execution_id"] == self.execution && cmd["program"] == self.program
    }
    fn stage(&self) -> &B::Stage {
        &self.context.stage
    }
    /// Close the current sink. False when its close is unconfirmed.
    fn retire_audio(&mut self) -> bool {
        self.started = false;
        self.audio
            .take()
            .is_none_or(|audio| self.context.retirements.retire(audio))
    }
    fn open_audio(&mut self) -> Result<(), Failure> {
        if !self.context.retirements.settle() {
            return Err(RETIREMENT_PENDING);
        }
        let audio = match B::audio_open(self.stage()) {
            AudioOpen::Opened(audio) => audio,
            AudioOpen::Failed => return Err("native-audio-open"),
            AudioOpen::Unconfirmed(audio) => {
                self.context.retirements.retire(audio);
                return Err("native-audio-open");
            }
        };
        if !B::audio_gain(&audio, self.settings.gain()) {
            self.context.retirements.retire(audio);
            return Err("native-audio-gain");
        }
        self.audio = Some(audio);
        Ok(())
    }
    fn settle_seek(&mut self) {
        if let Some(seek_id) = self.pending_seek.take() {
            self.observe("seek-settled", json!({"seek_id": seek_id}));
        }
    }
    fn reset(&mut self, position: i64) -> Result<(), Failure> {
        // Synchronous sink retirement fences old audio before re-preroll.
        if !self.retire_audio() {
            return Err(RETIREMENT_PENDING);
        }
        self.playing = false;
        self.position = position.clamp(0, self.duration);
        self.timeline = Timeline::new(
            self.position,
            self.duration,
            self.audio_end,
            self.settings.offset(),
        );
        self.frames_before_reset += self.stage().delivered();
        self.token = self.stage().reset(true);
        self.primed = false;
        self.video_eof = false;
        self.ended = false;
        if !self.stage().active() {
            // The position is applied; the stage prerolls there on return.
            self.suspended = true;
            self.settle_seek();
            return Ok(());
        }
        if !B::video_seek(&mut self.video, self.position) {
            return Err("native-video-seek");
        }
        self.open_audio()?;
        self.last_advance = Instant::now();
        self.next_report = self.last_advance;
        Ok(())
    }
    /// Replace a lost or reset sink at the last consumed position, keeping
    /// the decoder, settings and play intent.
    fn rebuild_audio(&mut self) -> Result<(), Failure> {
        self.position = self.timeline.position(self.duration);
        if !self.retire_audio() {
            return Err(RETIREMENT_PENDING);
        }
        self.timeline = Timeline::new(
            self.position,
            self.duration,
            self.audio_end,
            self.settings.offset(),
        );
        if !self.stage().active() {
            self.suspended = true;
            return Ok(());
        }
        self.open_audio()?;
        self.last_advance = Instant::now();
        self.observe(
            "error",
            json!({"fatal": false, "code": "native-audio-route-changed"}),
        );
        Ok(())
    }
    fn observe(&mut self, kind: &str, extra: Value) {
        self.sequence += 1;
        let mut value = json!({
            "type": kind, "seq": self.sequence, "program": self.program,
            "execution_id": self.execution, "position": self.position as f64 / RATE as f64,
            "duration": self.duration as f64 / RATE as f64,
            "frames_rendered": self.frames_before_reset + self.stage().delivered()
        });
        if let Some(fields) = extra.as_object() {
            for (key, field) in fields {
                value[key] = field.clone();
            }
        }
        push_event(
            &self.context.events,
            self.context.epoch,
            json!({"observation": value}),
        );
    }
    fn failure(&mut self, code: Failure) {
        self.observe("error", json!({"fatal": true, "code": code}));
    }
    /// Apply one device reading; a lost device timeline rebuilds the sink.
    fn refresh_clock(&mut self) -> Result<bool, Failure> {
        let Some(audio) = self.audio.as_ref() else {
            return Ok(false);
        };
        match B::audio_clock(audio) {
            AudioReading::Played(frames) => {
                let advanced = self.timeline.update_clock(frames);
                self.position = self.timeline.position(self.duration);
                Ok(advanced)
            }
            AudioReading::Unavailable => Ok(false),
            AudioReading::Lost => {
                self.rebuild_audio()?;
                Ok(false)
            }
        }
    }
    fn pause_output(&mut self) -> Result<(), Failure> {
        if self.started {
            self.refresh_clock()?;
        }
        if self.started {
            let audio = self.audio.as_ref().ok_or("native-audio-unavailable")?;
            if !B::audio_pause(audio) {
                return Err("native-audio-pause");
            }
            self.started = false;
        }
        if self.playing {
            self.playing = false;
            self.observe("paused", json!({}));
        }
        Ok(())
    }
    fn intent(&mut self, desired: bool) -> Result<(), Failure> {
        self.desired = desired;
        if !desired {
            self.pause_output()?;
            self.observe("paused", json!({}));
        } else {
            self.last_advance = Instant::now();
        }
        Ok(())
    }
    fn seek(&mut self, seconds: f64, play: Option<bool>) -> Result<u64, Failure> {
        if let Some(play) = play {
            self.desired = play;
        }
        // A newer seek supersedes an unsettled one; its waiter resolves with
        // the later id.
        self.seek_id = self.seek_id.checked_add(1).ok_or("native-seek-id")?;
        self.pending_seek = Some(self.seek_id);
        self.reset(frames(seconds, self.duration))?;
        self.observe("paused", json!({}));
        Ok(self.seek_id)
    }
    fn apply_settings(&mut self, settings: Settings) -> Result<(), Failure> {
        let reset =
            settings.delay_ms != self.settings.delay_ms || settings.key != self.settings.key;
        self.settings = settings;
        if reset && !self.ended && !self.suspended {
            self.refresh_clock()?;
            self.reset(self.position)?;
            self.observe("paused", json!({}));
        } else if let Some(audio) = self.audio.as_ref()
            && !B::audio_gain(audio, settings.gain())
        {
            return Err("native-audio-gain");
        }
        Ok(())
    }
    fn fill(&mut self) -> Result<(), Failure> {
        let audio = self.audio.as_ref().ok_or("native-audio-unavailable")?;
        let mut buffer = [0.0_f32; CHUNK * 2];
        // No decoding takes place in the device's real-time callback.
        for _ in 0..FILL_LIMIT {
            if self.timeline.cursor >= self.timeline.end || !B::audio_space(audio) {
                break;
            }
            let count = ((self.timeline.end - self.timeline.cursor).min(CHUNK as i64)) as usize;
            let pcm = &mut buffer[..count * 2];
            if !B::input_read(
                &mut self.input,
                self.timeline.cursor - self.settings.offset(),
                self.settings.key,
                pcm,
            ) {
                return Err("native-pcm-read");
            }
            let boost = self.settings.volume.max(1.);
            if boost > 1. {
                for sample in pcm.iter_mut() {
                    *sample = (*sample * boost).clamp(-1., 1.);
                }
            }
            if !B::audio_push(audio, pcm) {
                // A device that disappeared between readings is recovered,
                // not reported as a decoder failure.
                return Err(if B::audio_clock(audio) == AudioReading::Lost {
                    AUDIO_LOST
                } else {
                    "native-audio-enqueue"
                });
            }
            self.timeline.cursor += count as i64;
            self.timeline.submitted += count as i64;
        }
        Ok(())
    }
    fn pump(&mut self) -> Result<(), Failure> {
        let now = Instant::now();
        if now >= self.next_check {
            if !B::input_valid(&self.input) {
                return Err(STALE);
            }
            self.next_check = now + Duration::from_millis(200);
        }
        let pause = self.stage().take_pause();
        let reset = self.stage().take_audio_reset();
        if pause {
            self.desired = false;
            self.observe("paused", json!({"intent":false}));
        }
        if reset && !self.ended && self.audio.is_some() {
            // The previous queue can already be invalid after a service reset.
            // Keep the last consumed position, then reopen only the sink.
            if let Some(AudioReading::Played(frames)) = self.audio.as_ref().map(B::audio_clock) {
                self.timeline.update_clock(frames);
            }
            self.rebuild_audio()?;
            self.playing = false;
            self.observe("paused", json!({"intent":self.desired}));
        } else if pause {
            self.pause_output()?;
        }
        if !self.stage().active() {
            if !self.suspended {
                self.refresh_clock()?;
                if !self.retire_audio() {
                    return Err(RETIREMENT_PENDING);
                }
                self.playing = false;
                self.suspended = true;
                self.observe("paused", json!({}));
            }
            self.last_advance = now;
            return Ok(());
        }
        if self.suspended {
            self.suspended = false;
            if !self.ended {
                self.reset(self.position)?;
            }
        }
        // iOS fails the picture's layer while the App may not decode. That is no error
        // of the song: the reset above flushes the layer, and only a failure of an App
        // on the screen counts.
        if self.stage().failed() {
            return Err("native-render-failed");
        }
        if self.ended {
            return Ok(());
        }
        let play = self.desired;
        let advanced = self.refresh_clock()?;
        if self.started && advanced {
            self.last_advance = now;
        }
        let target = if self.primed {
            self.timeline.clock().clamp(0, self.duration)
        } else {
            self.position
        };
        if !self.video_eof && (!self.primed || play) {
            let tick = B::video_tick(&mut self.video, &self.context.stage, self.token, target)?;
            self.video_eof = tick == VideoTick::Ended;
        }
        // An end seek can reach the decoder's end without a new picture.
        if !self.primed && (self.stage().primed() || self.video_eof) {
            self.primed = true;
            self.last_advance = now;
            if !self.ready {
                self.ready = true;
                self.observe("ready", json!({}));
            }
            self.settle_seek();
        }
        if self.primed && play {
            match self.fill() {
                Err(AUDIO_LOST) => {
                    self.rebuild_audio()?;
                    return Ok(());
                }
                other => other?,
            }
            if !self.started && self.timeline.submitted > self.timeline.played {
                let audio = self.audio.as_ref().ok_or("native-audio-unavailable")?;
                if !B::audio_start(audio) {
                    if B::audio_clock(audio) == AudioReading::Lost {
                        // The endpoint vanished while paused; reopen on the current device.
                        self.rebuild_audio()?;
                        return Ok(());
                    }
                    return Err("native-audio-start");
                }
                self.started = true;
                self.last_advance = now;
            }
            if self.started && self.refresh_clock()? {
                self.last_advance = now;
            }
            if self.started && !self.playing && self.timeline.played > 0 {
                self.playing = true;
                self.observe("playing", json!({}));
            }
            if self.timeline.drained() && self.video_eof {
                self.position = self.duration;
                // The sink stops before the drained EOS. An unconfirmed close
                // stays fenced in Retirements; the program itself has ended.
                self.retire_audio();
                self.playing = false;
                self.desired = false;
                self.ended = true;
                self.observe("eos", json!({}));
                return Ok(());
            }
        }
        if (!self.primed || play) && now.saturating_duration_since(self.last_advance) > WATCHDOG {
            return Err("native-playback-stalled");
        }
        if self.ready && now >= self.next_report {
            self.next_report = now + Duration::from_millis(250);
            self.observe("position", json!({}));
        }
        Ok(())
    }
}
impl<B: Backend> Drop for Playback<B> {
    fn drop(&mut self) {
        // Audio teardown completes (or is fenced) before the stop reply; the
        // cache pins are released only after the video decoder is closed.
        self.retire_audio();
        self.context.stage.reset(false);
    }
}

fn string<'a>(cmd: &'a Value, name: &str, max: usize) -> Result<&'a str, Failure> {
    cmd[name]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= max)
        .ok_or(INVALID_COMMAND)
}
fn finite(cmd: &Value, name: &str) -> Result<f64, Failure> {
    cmd[name]
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or(INVALID_COMMAND)
}
fn frames(seconds: f64, duration: i64) -> i64 {
    (seconds.clamp(0., duration as f64 / RATE as f64) * RATE as f64).round() as i64
}
fn identity<B: Backend>(cmd: &Value) -> Result<(Value, B::Identity, String), Failure> {
    let execution = string(cmd, "execution_id", 128)?.to_owned();
    let value = &cmd["program"];
    if !value.as_object().is_some_and(|o| o.len() == 5)
        || value["playback_generation"]
            .as_u64()
            .is_none_or(|n| n > 9_007_199_254_740_991)
    {
        return Err("native-invalid-program");
    }
    for name in [
        "item_id",
        "item_incarnation_id",
        "selected_audio_variant_id",
        "artifact_set_id",
    ] {
        string(value, name, 512)?;
    }
    let program = serde_json::from_value(value.clone()).map_err(|_| "native-invalid-program")?;
    Ok((value.clone(), program, execution))
}
fn optional_play(cmd: &Value) -> Result<Option<bool>, Failure> {
    match cmd.get("play") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or(INVALID_COMMAND),
    }
}

struct Envelope {
    epoch: u64,
    ticket: u64,
    command: Value,
}

/// State published by the worker to the bridge.
#[derive(Clone)]
struct Published {
    document_epoch: Arc<AtomicU64>,
    retired_epoch: Arc<AtomicU64>,
    unretired: Arc<AtomicUsize>,
    active: Arc<Mutex<Option<String>>>,
    running: Arc<AtomicBool>,
}
impl Published {
    fn new() -> Self {
        Self {
            document_epoch: Arc::new(AtomicU64::new(1)),
            retired_epoch: Arc::new(AtomicU64::new(1)),
            unretired: Arc::new(AtomicUsize::new(0)),
            active: Arc::new(Mutex::new(None)),
            running: Arc::new(AtomicBool::new(false)),
        }
    }
    fn active(&self) -> Option<String> {
        self.active.lock().ok().and_then(|active| active.clone())
    }
}

/// Clears the running flag on any worker exit, including unwinding, so the
/// bridge restarts it instead of queueing to a dead receiver.
struct RunningGuard(Arc<AtomicBool>);
impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Worker<B: Backend> {
    source: B::Source,
    commands: Receiver<Envelope>,
    stage: Arc<B::Stage>,
    events: Events,
    published: Published,
    retired_executions: VecDeque<String>,
    enabled: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    epoch: u64,
    // Declared before `retirements` so a live playback retires its sink first.
    playback: Option<Playback<B>>,
    pending_settings: Option<(String, Value, Settings)>,
    retirements: Rc<Retirements<B>>,
    next_retry: Instant,
}
impl<B: Backend> Worker<B> {
    fn context(&self) -> Context<B> {
        Context {
            stage: self.stage.clone(),
            events: self.events.clone(),
            epoch: self.epoch,
            retirements: self.retirements.clone(),
        }
    }
    fn publish(&self) {
        let current = self.playback.as_ref().map(|p| p.execution.clone());
        if let Ok(mut active) = self.published.active.lock()
            && *active != current
        {
            *active = current;
        }
    }
    fn reconcile(&mut self) {
        let current = self.published.document_epoch.load(Ordering::Acquire);
        if current != self.epoch || !self.enabled.load(Ordering::Acquire) {
            drop(self.playback.take());
            self.pending_settings = None;
            if self.epoch != current {
                self.retired_executions.clear();
            }
            self.epoch = current;
            self.publish();
            // A document is retired only once its sink is positively gone.
            if self.retirements.settle() {
                self.published
                    .retired_epoch
                    .store(current, Ordering::Release);
            }
        }
    }
    fn retired(&self, execution: &str) -> bool {
        self.retired_executions.iter().any(|e| e == execution)
    }
    fn execute(&mut self, cmd: &Value) -> Result<Value, Failure> {
        let op = string(cmd, "op", 32)?;
        match op {
            "load" => {
                if !self.enabled.load(Ordering::Acquire) {
                    return Err("native-disabled");
                }
                if self.playback.is_some() {
                    return Err("native-player-busy");
                }
                let (program, _, execution) = identity::<B>(cmd)?;
                if self.retired(&execution) {
                    return Err(STALE);
                }
                let pending = self
                    .pending_settings
                    .take()
                    .filter(|(e, p, _)| *e == execution && *p == program)
                    .map(|(_, _, s)| s);
                self.playback = Some(Playback::open(&self.source, cmd, pending, self.context())?);
                Ok(accepted())
            }
            "settings" => {
                let (program, _, execution) = identity::<B>(cmd)?;
                if self.retired(&execution) {
                    return Err(STALE);
                }
                if let Some(player) = self.playback.as_mut() {
                    if !player.matches(cmd) {
                        return Err(STALE);
                    }
                    player.apply_settings(player.settings.updated(cmd)?)?;
                } else {
                    let old = self
                        .pending_settings
                        .take()
                        .filter(|(e, p, _)| *e == execution && *p == program)
                        .map_or_else(Settings::default, |(_, _, s)| s);
                    self.pending_settings = Some((execution, program, old.updated(cmd)?));
                }
                Ok(accepted())
            }
            "stop" => {
                // Idempotent: a repeated stop after a lost reply confirms again.
                let (_, _, execution) = identity::<B>(cmd)?;
                if !self.retired(&execution) {
                    self.retired_executions.push_back(execution.clone());
                    if self.retired_executions.len() > COMMAND_LIMIT * 2 {
                        self.retired_executions.pop_front();
                    }
                }
                if self
                    .playback
                    .as_ref()
                    .is_some_and(|player| player.matches(cmd))
                {
                    drop(self.playback.take());
                }
                if self
                    .pending_settings
                    .as_ref()
                    .is_some_and(|(e, _, _)| *e == execution)
                {
                    self.pending_settings = None;
                }
                if !self.retirements.settle() {
                    return Err(RETIREMENT_PENDING);
                }
                Ok(accepted())
            }
            "play" | "pause" | "seek" => {
                let player = self
                    .playback
                    .as_mut()
                    .filter(|player| player.matches(cmd))
                    .ok_or(STALE)?;
                if op == "seek" {
                    let id = player.seek(finite(cmd, "seconds")?, optional_play(cmd)?)?;
                    Ok(json!({"accepted": true, "seek_id": id}))
                } else {
                    player.intent(op == "play")?;
                    Ok(accepted())
                }
            }
            _ => Err("native-unsupported-command"),
        }
    }
    fn run(mut self) {
        while self.alive.load(Ordering::Acquire) {
            self.reconcile();
            let interval = if self.playback.is_some() { 5 } else { 100 };
            match self.commands.recv_timeout(Duration::from_millis(interval)) {
                Ok(request) => {
                    self.reconcile();
                    if request.epoch != self.epoch {
                        continue;
                    }
                    let result = self.execute(&request.command);
                    if let Err(reason) = result.as_ref()
                        && *reason != STALE
                        && self
                            .playback
                            .as_ref()
                            .is_some_and(|p| p.matches(&request.command))
                        && let Some(mut player) = self.playback.take()
                    {
                        player.failure(reason);
                    }
                    self.reconcile();
                    self.publish();
                    if request.epoch == self.epoch {
                        push_event(
                            &self.events,
                            self.epoch,
                            json!({
                                "ticket": request.ticket, "result": result.unwrap_or_else(rejected)
                            }),
                        );
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.reconcile();
            if let Some(player) = self.playback.as_mut()
                && let Err(reason) = player.pump()
            {
                player.failure(reason);
                drop(self.playback.take());
            }
            let now = Instant::now();
            if now >= self.next_retry {
                self.next_retry = now + RETIRE_RETRY;
                if self.retirements.settle() {
                    // The document epoch is retired once its sink is gone.
                    self.published
                        .retired_epoch
                        .store(self.epoch, Ordering::Release);
                }
            }
            self.publish();
        }
        drop(self.playback.take());
        self.publish();
    }
}

/// Main-frame-only WK/WebView2 bridge. Requests return bounded tickets; the
/// document polls observations and command results. Stop is acknowledged
/// after actual worker teardown, not merely after the command was enqueued.
pub(crate) struct Bridge<B: Backend> {
    source: B::Source,
    stage: Arc<B::Stage>,
    companion: Option<bool>,
    enabled: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    published: Published,
    events: Events,
    commands: Option<SyncSender<Envelope>>,
    pending: HashSet<u64>,
    next_ticket: u64,
}
impl<B: Backend> Bridge<B> {
    pub(crate) fn with_stage(stage: B::Stage, source: B::Source) -> Self {
        let preferred = B::preferred(&source);
        Self {
            source,
            stage: Arc::new(stage),
            companion: None,
            enabled: Arc::new(AtomicBool::new(preferred)),
            alive: Arc::new(AtomicBool::new(true)),
            published: Published::new(),
            events: Arc::new(Mutex::new(VecDeque::new())),
            commands: None,
            pending: HashSet::new(),
            next_ticket: 0,
        }
    }
    fn unavailable_reason(&mut self) -> Option<&'static str> {
        if !*self
            .companion
            .get_or_insert_with(|| B::available(&self.source))
        {
            return Some("native-companion-unavailable");
        }
        (!B::stage_available(&self.stage)).then_some("native-stage-unavailable")
    }
    fn available(&mut self) -> bool {
        self.unavailable_reason().is_none()
    }
    fn running(&self) -> bool {
        self.commands.is_some() && self.published.running.load(Ordering::Acquire)
    }
    fn status(&mut self) -> Value {
        let reason = self.unavailable_reason();
        let available = reason.is_none();
        let native = available && self.enabled.load(Ordering::Acquire);
        let mut value = json!({
            "platform": B::PLATFORM, "configured": if native { B::PLATFORM } else { "legacy" },
            "retirement_pending": self.retirement_pending(),
            "active_execution": self.published.active(),
        });
        value[B::PLATFORM] = json!({
            "available": available, "qualification": "experimental", "reason": reason,
        });
        value
    }
    /// True while any sink of this shell is not positively retired, or while
    /// the worker has not yet retired the previous document's execution.
    pub(crate) fn retirement_pending(&self) -> bool {
        self.published.unretired.load(Ordering::Acquire) > 0
            || (self.running()
                && self.published.retired_epoch.load(Ordering::Acquire)
                    != self.published.document_epoch.load(Ordering::Acquire))
    }
    pub(crate) fn retire_document(&mut self) {
        self.published.document_epoch.fetch_add(1, Ordering::AcqRel);
        self.pending.clear();
        if let Ok(mut queue) = self.events.lock() {
            queue.clear();
        }
        self.stage.reset(false);
    }
    fn start_worker(&mut self) -> Result<(), Failure> {
        if self.running() {
            return Ok(());
        }
        let (tx, rx) = mpsc::sync_channel(COMMAND_LIMIT);
        let stage = self.stage.clone();
        let source = self.source.clone();
        let events = self.events.clone();
        let published = self.published.clone();
        let enabled = self.enabled.clone();
        let alive = self.alive.clone();
        let epoch = published.document_epoch.load(Ordering::Acquire);
        published.retired_epoch.store(epoch, Ordering::Release);
        published.running.store(true, Ordering::Release);
        let spawned = thread::Builder::new()
            .name(format!("bilikara-{}-local", B::PLATFORM))
            .spawn(move || {
                let _running = RunningGuard(published.running.clone());
                // Decoder, sink and input handles are not Send. Construct even
                // the empty Worker on its owning thread.
                let retirements = Rc::new(Retirements {
                    sinks: RefCell::new(Vec::new()),
                    count: published.unretired.clone(),
                });
                Worker::<B> {
                    source,
                    commands: rx,
                    stage,
                    events,
                    published,
                    retired_executions: VecDeque::new(),
                    enabled,
                    alive,
                    epoch,
                    playback: None,
                    pending_settings: None,
                    retirements,
                    next_retry: Instant::now(),
                }
                .run()
            });
        if spawned.is_err() {
            self.published.running.store(false, Ordering::Release);
            return Err("native-worker-unavailable");
        }
        self.commands = Some(tx);
        Ok(())
    }
    fn command(&mut self, command: Value) -> Result<Value, Failure> {
        let op = string(&command, "op", 32)?;
        if op != "stop" && !self.available() {
            return Err(UNAVAILABLE);
        }
        if op == "stop" && !self.running() {
            // No worker owns a sink. An earlier worker may have left one
            // unconfirmed; that remains visible as retirement pending.
            return if self.published.unretired.load(Ordering::Acquire) > 0 {
                Err(RETIREMENT_PENDING)
            } else {
                Ok(accepted())
            };
        }
        if self.pending.len() >= COMMAND_LIMIT {
            return Err("native-busy");
        }
        self.start_worker()?;
        self.next_ticket = self
            .next_ticket
            .checked_add(1)
            .ok_or("native-ticket-exhausted")?;
        let ticket = self.next_ticket;
        self.commands
            .as_ref()
            .ok_or("native-worker-unavailable")?
            .try_send(Envelope {
                epoch: self.published.document_epoch.load(Ordering::Acquire),
                ticket,
                command,
            })
            .map_err(|_| "native-busy")?;
        self.pending.insert(ticket);
        Ok(json!({"ticket": ticket}))
    }
    fn poll(&mut self) -> Value {
        let current = self.published.document_epoch.load(Ordering::Acquire);
        let mut messages = Vec::new();
        if let Ok(mut queue) = self.events.lock() {
            for (epoch, message) in queue.drain(..) {
                if epoch != current {
                    continue;
                }
                if let Some(ticket) = message["ticket"].as_u64()
                    && !self.pending.remove(&ticket)
                {
                    continue;
                }
                messages.push(message);
            }
        }
        json!({"messages": messages})
    }
    fn surface(&self, value: &Value) -> Result<Value, Failure> {
        let (visible, rect) = surface_rect(value)?;
        B::stage_surface(&self.stage, visible, rect)
            .then(accepted)
            .ok_or("native-surface-unavailable")
    }
    pub(crate) fn request(&mut self, request: Value) -> Value {
        let method = request["method"].as_str().unwrap_or_default();
        let body = request.get("body").cloned().unwrap_or(Value::Null);
        let result = match method {
            "status" => Ok(self.status()),
            "preference" => {
                let engine = body["engine"].as_str().unwrap_or_default();
                if engine != "legacy" && (engine != B::PLATFORM || !self.available()) {
                    Err(UNAVAILABLE)
                } else if !B::set_preferred(&self.source, engine == B::PLATFORM) {
                    Err("native-preference-write")
                } else {
                    self.enabled.store(engine == B::PLATFORM, Ordering::Release);
                    Ok(self.status())
                }
            }
            "surface" => self.surface(&body),
            "command" => self.command(body),
            "poll" => Ok(self.poll()),
            "snapshot" => Ok(json!({"engine": null})),
            _ => Err("native-unsupported-method"),
        };
        result.unwrap_or_else(rejected)
    }
}
impl<B: Backend> Drop for Bridge<B> {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        self.retire_document();
        drop(self.commands.take());
    }
}

#[cfg(target_os = "ios")]
pub(crate) use native::AudienceTarget;
#[cfg(any(target_os = "ios", target_os = "macos", target_os = "windows"))]
pub(crate) use native::NativeBridge;

/// A stage rectangle in CSS pixels, from the Host or the dual-screen Audience.
pub(crate) fn surface_rect(value: &Value) -> Result<(bool, [f64; 4]), Failure> {
    let visible = value["visible"].as_bool().ok_or("native-invalid-surface")?;
    let rect = [
        finite(value, "x")?,
        finite(value, "y")?,
        finite(value, "width")?,
        finite(value, "height")?,
    ];
    if rect[0].abs() > 100_000.
        || rect[1].abs() > 100_000.
        || !(0.0..=100_000.0).contains(&rect[2])
        || !(0.0..=100_000.0).contains(&rect[3])
    {
        return Err("native-invalid-surface");
    }
    Ok((visible, rect))
}

#[cfg(any(target_os = "ios", target_os = "macos", target_os = "windows"))]
mod native {
    //! FFI adapter for `apple_native_media.m` and `windows_native_media.cpp`.
    use super::{AudioOpen, AudioReading, Backend, Bridge, Failure, StageOps, VideoTick};
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    use crate::desktop_local_input::{LocalProgram, Source};
    use bilikara_runtime::native_host::android_local::Program;
    #[cfg(target_os = "ios")]
    use bilikara_runtime::native_host::android_local::{LocalProgram, available};
    #[cfg(not(target_os = "windows"))]
    use std::os::fd::AsRawFd;
    #[cfg(target_os = "windows")]
    use std::os::windows::io::AsRawHandle;
    use std::{ffi::c_void, fs::File};

    #[cfg(target_os = "ios")]
    #[derive(Clone)]
    pub(crate) struct Source;

    pub(crate) type NativeBridge = Bridge<NativeBackend>;

    unsafe extern "C" {
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_create")]
        fn bk_apple_stage_create(view: *const c_void) -> *mut c_void;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_available")]
        fn bk_apple_stage_available(stage: *mut c_void) -> bool;
        #[cfg(not(target_os = "windows"))]
        fn bk_apple_stage_preference() -> bool;
        #[cfg(not(target_os = "windows"))]
        fn bk_apple_stage_set_preference(enabled: bool);
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_surface")]
        fn bk_apple_stage_surface(
            stage: *mut c_void,
            visible: bool,
            x: f64,
            y: f64,
            w: f64,
            h: f64,
        ) -> bool;
        /// The dual-screen Audience view (null detaches); main thread only.
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_target")]
        fn bk_apple_stage_target(
            stage: *mut c_void,
            view: *const c_void,
            visible: bool,
            x: f64,
            y: f64,
            w: f64,
            h: f64,
        ) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_reset")]
        fn bk_apple_stage_reset(stage: *mut c_void, enabled: bool) -> u64;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_active")]
        fn bk_apple_stage_active(stage: *mut c_void) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_failed")]
        fn bk_apple_stage_failed(stage: *mut c_void) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_delivered")]
        fn bk_apple_stage_delivered(stage: *mut c_void) -> u64;
        #[cfg(target_os = "windows")]
        fn bk_windows_stage_primed(stage: *mut c_void) -> bool;
        #[cfg(not(target_os = "windows"))]
        fn bk_apple_stage_take_pause(stage: *mut c_void) -> bool;
        #[cfg(not(target_os = "windows"))]
        fn bk_apple_stage_take_audio_reset(stage: *mut c_void) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_stage_release")]
        fn bk_apple_stage_release(stage: *mut c_void);
        #[cfg(not(target_os = "windows"))]
        fn bk_apple_video_open(fd: i32, duration: *mut i64) -> *mut c_void;
        #[cfg(target_os = "windows")]
        fn bk_windows_video_open(file: *mut c_void, duration: *mut i64) -> *mut c_void;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_video_seek")]
        fn bk_apple_video_seek(video: *mut c_void, frame: i64) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_video_tick")]
        fn bk_apple_video_tick(
            video: *mut c_void,
            stage: *mut c_void,
            token: u64,
            frame: i64,
        ) -> i32;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_video_close")]
        fn bk_apple_video_close(video: *mut c_void);
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_open")]
        fn bk_apple_audio_open(unconfirmed: *mut *mut c_void) -> *mut c_void;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_space")]
        fn bk_apple_audio_space(audio: *mut c_void) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_push")]
        fn bk_apple_audio_push(audio: *mut c_void, samples: *const f32, frames: u32) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_start")]
        fn bk_apple_audio_start(audio: *mut c_void) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_pause")]
        fn bk_apple_audio_pause(audio: *mut c_void) -> bool;
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_gain")]
        fn bk_apple_audio_gain(audio: *mut c_void, gain: f32) -> bool;
        /// Device-consumed frames, -1 when unavailable, -2 when the sink's
        /// timeline is lost (device invalidated, route change, discontinuity).
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_clock")]
        fn bk_apple_audio_clock(audio: *mut c_void) -> i64;
        /// Idempotent stop/dispose; true only once the sink is positively gone.
        #[cfg_attr(target_os = "windows", link_name = "bk_windows_audio_close")]
        fn bk_apple_audio_close(audio: *mut c_void) -> bool;
    }

    // The retained stage is a native handle. Its worker-facing functions read
    // atomics or dispatch bounded work to main. Final release is on main.
    pub(crate) struct Stage(usize);
    impl Stage {
        fn ptr(&self) -> *mut c_void {
            self.0 as *mut c_void
        }
    }
    impl StageOps for Stage {
        fn reset(&self, enabled: bool) -> u64 {
            unsafe { bk_apple_stage_reset(self.ptr(), enabled) }
        }
        fn active(&self) -> bool {
            unsafe { bk_apple_stage_active(self.ptr()) }
        }
        fn failed(&self) -> bool {
            unsafe { bk_apple_stage_failed(self.ptr()) }
        }
        fn delivered(&self) -> u64 {
            unsafe { bk_apple_stage_delivered(self.ptr()) }
        }
        #[cfg(target_os = "windows")]
        fn primed(&self) -> bool {
            unsafe { bk_windows_stage_primed(self.ptr()) }
        }
        #[cfg(not(target_os = "windows"))]
        fn primed(&self) -> bool {
            self.delivered() > 0
        }
        #[cfg(not(target_os = "windows"))]
        fn take_pause(&self) -> bool {
            unsafe { bk_apple_stage_take_pause(self.ptr()) }
        }
        #[cfg(not(target_os = "windows"))]
        fn take_audio_reset(&self) -> bool {
            unsafe { bk_apple_stage_take_audio_reset(self.ptr()) }
        }
    }
    impl Drop for Stage {
        fn drop(&mut self) {
            unsafe { bk_apple_stage_release(self.ptr()) }
        }
    }

    /// Moves the picture into the dual-screen Audience view, or back to the
    /// Host stage when `view` is null or the Audience stage is hidden. The
    /// decoder, clock and audio sink are untouched.
    ///
    /// # Safety
    /// `view` is null or the live Audience WKWebView (Apple) / Wry container
    /// HWND (Windows), on the stage's owning UI thread.
    unsafe fn retarget(stage: &Stage, view: *const c_void, visible: bool, rect: [f64; 4]) -> bool {
        unsafe {
            bk_apple_stage_target(
                stage.ptr(),
                view,
                visible,
                rect[0],
                rect[1],
                rect[2],
                rect[3],
            )
        }
    }

    /// The Host stage as the iOS external-display Audience sees it. Weak, so
    /// it never keeps a released stage alive.
    #[cfg(target_os = "ios")]
    pub(crate) struct AudienceTarget(std::sync::Weak<Stage>);
    #[cfg(target_os = "ios")]
    impl AudienceTarget {
        /// # Safety
        /// `view` is null or the live Audience WKWebView; main thread only.
        pub(crate) unsafe fn target(
            &self,
            view: *const c_void,
            visible: bool,
            rect: [f64; 4],
        ) -> bool {
            self.0
                .upgrade()
                .is_some_and(|stage| unsafe { retarget(&stage, view, visible, rect) })
        }
    }

    pub(crate) struct Video {
        handle: *mut c_void,
        _file: File,
    }
    impl Drop for Video {
        fn drop(&mut self) {
            // Returns after the decoder stops reading its duplicated file.
            unsafe { bk_apple_video_close(self.handle) }
        }
    }

    /// Closed explicitly through `audio_close`; never by Drop.
    pub(crate) struct Audio(*mut c_void);

    pub(crate) struct NativeBackend;
    impl Backend for NativeBackend {
        const PLATFORM: &'static str = if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else {
            "ios"
        };
        type Identity = Program;
        type Source = Source;
        type Input = LocalProgram;
        type Media = File;
        type Stage = Stage;
        type Video = Video;
        type Audio = Audio;

        #[cfg(target_os = "ios")]
        fn available(_source: &Source) -> bool {
            available()
        }
        #[cfg(not(target_os = "ios"))]
        fn available(source: &Source) -> bool {
            source.available()
        }
        #[cfg(target_os = "windows")]
        fn preferred(source: &Source) -> bool {
            source.preferred()
        }
        #[cfg(not(target_os = "windows"))]
        fn preferred(_source: &Source) -> bool {
            unsafe { bk_apple_stage_preference() }
        }
        #[cfg(target_os = "windows")]
        fn set_preferred(source: &Source, enabled: bool) -> bool {
            source.set_preference(enabled).is_ok()
        }
        #[cfg(not(target_os = "windows"))]
        fn set_preferred(_source: &Source, enabled: bool) -> bool {
            unsafe { bk_apple_stage_set_preference(enabled) };
            true
        }
        #[cfg(target_os = "ios")]
        fn open_input(
            _source: &Source,
            client: String,
            identity: Program,
        ) -> Option<(LocalProgram, File)> {
            LocalProgram::open(client, identity)
        }
        #[cfg(not(target_os = "ios"))]
        fn open_input(
            source: &Source,
            client: String,
            identity: Program,
        ) -> Option<(LocalProgram, File)> {
            source.open(client, identity)
        }
        fn input_valid(input: &LocalProgram) -> bool {
            input.valid()
        }
        fn input_audio_end(input: &LocalProgram) -> i64 {
            input.audio_end_frames()
        }
        fn input_read(input: &mut LocalProgram, start: i64, key: f32, out: &mut [f32]) -> bool {
            input.read(start, key, out)
        }
        fn stage_available(stage: &Stage) -> bool {
            unsafe { bk_apple_stage_available(stage.ptr()) }
        }
        fn stage_surface(stage: &Stage, visible: bool, rect: [f64; 4]) -> bool {
            unsafe {
                bk_apple_stage_surface(stage.ptr(), visible, rect[0], rect[1], rect[2], rect[3])
            }
        }
        fn video_open(file: File) -> Result<(Video, i64), Failure> {
            let mut duration = 0;
            #[cfg(not(target_os = "windows"))]
            let handle = unsafe { bk_apple_video_open(file.as_raw_fd(), &mut duration) };
            #[cfg(target_os = "windows")]
            let handle = unsafe { bk_windows_video_open(file.as_raw_handle(), &mut duration) };
            if handle.is_null() {
                return Err("native-video-open");
            }
            Ok((
                Video {
                    handle,
                    _file: file,
                },
                duration,
            ))
        }
        fn video_seek(video: &mut Video, frame: i64) -> bool {
            unsafe { bk_apple_video_seek(video.handle, frame) }
        }
        fn video_tick(
            video: &mut Video,
            stage: &Stage,
            token: u64,
            frame: i64,
        ) -> Result<VideoTick, Failure> {
            VideoTick::from_raw(unsafe {
                bk_apple_video_tick(video.handle, stage.ptr(), token, frame)
            })
        }
        fn audio_open(_: &Stage) -> AudioOpen<Audio> {
            let mut unconfirmed = std::ptr::null_mut();
            let handle = unsafe { bk_apple_audio_open(&mut unconfirmed) };
            if !handle.is_null() {
                AudioOpen::Opened(Audio(handle))
            } else if !unconfirmed.is_null() {
                AudioOpen::Unconfirmed(Audio(unconfirmed))
            } else {
                AudioOpen::Failed
            }
        }
        fn audio_space(audio: &Audio) -> bool {
            unsafe { bk_apple_audio_space(audio.0) }
        }
        fn audio_push(audio: &Audio, samples: &[f32]) -> bool {
            if samples.is_empty()
                || !samples.len().is_multiple_of(2)
                || samples.len() > super::CHUNK * 2
            {
                return false;
            }
            unsafe { bk_apple_audio_push(audio.0, samples.as_ptr(), (samples.len() / 2) as u32) }
        }
        fn audio_start(audio: &Audio) -> bool {
            unsafe { bk_apple_audio_start(audio.0) }
        }
        fn audio_pause(audio: &Audio) -> bool {
            unsafe { bk_apple_audio_pause(audio.0) }
        }
        fn audio_gain(audio: &Audio, gain: f32) -> bool {
            unsafe { bk_apple_audio_gain(audio.0, gain) }
        }
        fn audio_clock(audio: &Audio) -> AudioReading {
            AudioReading::from_raw(unsafe { bk_apple_audio_clock(audio.0) })
        }
        fn audio_close(audio: &mut Audio) -> bool {
            if audio.0.is_null() {
                return true;
            }
            let closed = unsafe { bk_apple_audio_close(audio.0) };
            if closed {
                audio.0 = std::ptr::null_mut();
            }
            closed
        }
    }

    impl NativeBridge {
        #[cfg(target_os = "ios")]
        pub(crate) fn new(view: &crate::ios_platform::HostWebView) -> Option<Self> {
            let handle = unsafe { bk_apple_stage_create(std::ptr::from_ref(view).cast()) };
            (!handle.is_null()).then(|| Self::with_stage(Stage(handle as usize), Source))
        }
        /// See [`retarget`].
        ///
        /// # Safety
        /// `view` is null or the Audience WKWebView (macOS) / Wry container
        /// HWND (Windows), on the stage's owning UI thread.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        pub(crate) unsafe fn target(
            &self,
            view: *const c_void,
            visible: bool,
            rect: [f64; 4],
        ) -> bool {
            unsafe { retarget(&self.stage, view, visible, rect) }
        }
        #[cfg(target_os = "ios")]
        pub(crate) fn audience_target(&self) -> AudienceTarget {
            AudienceTarget(std::sync::Arc::downgrade(&self.stage))
        }
        /// # Safety
        /// `view` is the main window's WKWebView (macOS) or Wry container HWND
        /// (Windows) on its owning UI thread.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        pub(crate) unsafe fn desktop(view: *const c_void, source: Source) -> Option<Self> {
            let handle = unsafe { bk_apple_stage_create(view) };
            (!handle.is_null()).then(|| Self::with_stage(Stage(handle as usize), source))
        }
    }
}

#[cfg(test)]
mod tests;
