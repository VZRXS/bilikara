//! Shared Apple Host native execution. Reuses the shared exact AppState claim and
//! libav/Signalsmith PCM reader. Only the platform decoder, audio sink, and
//! WKWebView stage are different from Android. No business state lives here.
use bilikara_runtime::native_host::android_local::Program;
#[cfg(target_os = "ios")]
use bilikara_runtime::native_host::android_local::{LocalProgram, available};
#[cfg(target_os = "macos")]
use crate::apple_desktop_input::{LocalProgram, Source};
#[cfg(target_os = "ios")]
#[derive(Clone)]
struct Source;
#[cfg(target_os = "ios")]
impl Source {
    fn available(&self) -> bool { available() }
    fn open(&self, client: String, identity: Program) -> Option<(LocalProgram, File)> {
        LocalProgram::open(client, identity)
    }
}
const PLATFORM: &str = if cfg!(target_os = "macos") { "macos" } else { "ios" };
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    ffi::c_void,
    fs::File,
    os::fd::AsRawFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const RATE: i64 = 48_000;
const CHUNK: usize = 1024;
const MAX_DURATION: i64 = 21_600 * RATE;
const COMMAND_LIMIT: usize = 32;
const EVENT_LIMIT: usize = 256;
const WATCHDOG: Duration = Duration::from_secs(5);
type Failure = &'static str;

unsafe extern "C" {
    fn bk_apple_stage_create(view: *const c_void) -> *mut c_void;
    fn bk_apple_stage_available(stage: *mut c_void) -> bool;
    fn bk_apple_stage_preference() -> bool;
    fn bk_apple_stage_set_preference(enabled: bool);
    fn bk_apple_stage_surface(stage: *mut c_void, visible: bool, x: f64, y: f64, w: f64, h: f64) -> bool;
    fn bk_apple_stage_reset(stage: *mut c_void, enabled: bool) -> u64;
    fn bk_apple_stage_active(stage: *mut c_void) -> bool;
    fn bk_apple_stage_failed(stage: *mut c_void) -> bool;
    fn bk_apple_stage_delivered(stage: *mut c_void) -> u64;
    fn bk_apple_stage_release(stage: *mut c_void);
    fn bk_apple_video_open(fd: i32, duration: *mut i64) -> *mut c_void;
    fn bk_apple_video_seek(video: *mut c_void, frame: i64) -> bool;
    fn bk_apple_video_tick(video: *mut c_void, stage: *mut c_void, token: u64, frame: i64) -> i32;
    fn bk_apple_video_close(video: *mut c_void);
    fn bk_apple_audio_open() -> *mut c_void;
    fn bk_apple_audio_space(audio: *mut c_void) -> bool;
    fn bk_apple_audio_push(audio: *mut c_void, samples: *const f32, frames: u32) -> bool;
    fn bk_apple_audio_start(audio: *mut c_void) -> bool;
    fn bk_apple_audio_pause(audio: *mut c_void) -> bool;
    fn bk_apple_audio_gain(audio: *mut c_void, gain: f32) -> bool;
    fn bk_apple_audio_clock(audio: *mut c_void) -> i64;
    fn bk_apple_audio_close(audio: *mut c_void);
}

// The retained stage is a native handle. Its worker-facing functions access
// atomics or dispatch bounded work to main. Final release is on main.
struct Stage(usize);
impl Stage {
    fn ptr(&self) -> *mut c_void { self.0 as *mut c_void }
    fn reset(&self, enabled: bool) -> u64 { unsafe { bk_apple_stage_reset(self.ptr(), enabled) } }
    fn active(&self) -> bool { unsafe { bk_apple_stage_active(self.ptr()) } }
    fn failed(&self) -> bool { unsafe { bk_apple_stage_failed(self.ptr()) } }
    fn delivered(&self) -> u64 { unsafe { bk_apple_stage_delivered(self.ptr()) } }
}
impl Drop for Stage {
    fn drop(&mut self) { unsafe { bk_apple_stage_release(self.ptr()) } }
}

// These handles never leave the serial native-media worker.
struct Video {
    handle: *mut c_void,
    duration: i64,
    _file: File,
}
impl Video {
    fn open(file: File) -> Result<Self, Failure> {
        let mut duration = 0;
        let handle = unsafe { bk_apple_video_open(file.as_raw_fd(), &mut duration) };
        if handle.is_null() { return Err("apple-video-open"); }
        let video = Self { handle, duration, _file: file };
        if !(1..=MAX_DURATION).contains(&duration) { return Err("apple-video-duration"); }
        Ok(video)
    }
    fn seek(&mut self, frame: i64) -> Result<(), Failure> {
        unsafe { bk_apple_video_seek(self.handle, frame) }.then_some(()).ok_or("apple-video-seek")
    }
    fn pump(&mut self, stage: &Stage, token: u64, frame: i64) -> Result<bool, Failure> {
        match unsafe { bk_apple_video_tick(self.handle, stage.ptr(), token, frame) } {
            0 | 1 => Ok(false),
            2 => Ok(true),
            _ => Err("apple-video-decode"),
        }
    }
}
impl Drop for Video {
    fn drop(&mut self) { unsafe { bk_apple_video_close(self.handle) } }
}

struct Audio(*mut c_void);
impl Audio {
    fn open() -> Result<Self, Failure> {
        let handle = unsafe { bk_apple_audio_open() };
        if handle.is_null() { Err("apple-audio-open") } else { Ok(Self(handle)) }
    }
    fn space(&self) -> bool { unsafe { bk_apple_audio_space(self.0) } }
    fn push(&self, samples: &[f32]) -> Result<(), Failure> {
        if samples.is_empty() || samples.len() % 2 != 0 || samples.len() > CHUNK * 2 {
            return Err("apple-audio-buffer");
        }
        unsafe { bk_apple_audio_push(self.0, samples.as_ptr(), (samples.len() / 2) as u32) }
            .then_some(()).ok_or("apple-audio-enqueue")
    }
    fn start(&self) -> Result<(), Failure> {
        unsafe { bk_apple_audio_start(self.0) }.then_some(()).ok_or("apple-audio-start")
    }
    fn pause(&self) -> Result<(), Failure> {
        unsafe { bk_apple_audio_pause(self.0) }.then_some(()).ok_or("apple-audio-pause")
    }
    fn gain(&self, volume: f32) -> Result<(), Failure> {
        unsafe { bk_apple_audio_gain(self.0, volume) }.then_some(()).ok_or("apple-audio-gain")
    }
    fn played(&self) -> i64 { unsafe { bk_apple_audio_clock(self.0) } }
}
impl Drop for Audio {
    fn drop(&mut self) { unsafe { bk_apple_audio_close(self.0) } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Settings {
    volume: f32,
    muted: bool,
    key: f32,
    delay_ms: i32,
}
impl Default for Settings {
    fn default() -> Self { Self { volume: 1., muted: false, key: 0., delay_ms: 0 } }
}
impl Settings {
    fn updated(mut self, cmd: &Value) -> Result<Self, Failure> {
        let number = |name: &str, min: f64, max: f64| -> Result<Option<f64>, Failure> {
            match cmd.get(name) {
                None => Ok(None),
                Some(v) => v.as_f64().filter(|n| n.is_finite())
                    .map(|n| Some(n.clamp(min, max))).ok_or("apple-invalid-settings"),
            }
        };
        if let Some(v) = number("volume", 0., 4.)? { self.volume = v as f32; }
        if let Some(v) = number("key_shift", -12., 12.)? { self.key = v as f32; }
        if let Some(v) = number("av_delay_ms", -5000., 5000.)? { self.delay_ms = v.round() as i32; }
        if let Some(v) = cmd.get("muted") { self.muted = v.as_bool().ok_or("apple-invalid-settings")?; }
        Ok(self)
    }
    fn offset(self) -> i64 { i64::from(self.delay_ms) * RATE / 1000 }
    fn gain(self) -> f32 { if self.muted { 0. } else { self.volume.min(1.) } }
}

// Same signed mapping as Android: audio source = program clock - offset;
// negative delay begins with audio lead and a held first video frame. EOS
// waits for both the video end and the delayed audio tail.
#[derive(Debug)]
struct Timeline {
    base: i64,
    cursor: i64,
    end: i64,
    played: i64,
    submitted: i64,
}
impl Timeline {
    fn new(position: i64, duration: i64, audio_end: i64, offset: i64) -> Self {
        let position = position.clamp(0, duration);
        let base = if position == 0 { 0.min(offset) } else { position };
        let end = duration.max((if audio_end > 0 { audio_end } else { duration }) + offset);
        Self { base, cursor: base, end, played: 0, submitted: 0 }
    }
    fn update_clock(&mut self, reported: i64) -> bool {
        let before = self.played;
        if reported >= 0 { self.played = self.played.max(reported.min(self.submitted)); }
        self.played > before
    }
    fn clock(&self) -> i64 { self.base + self.played }
    fn position(&self, duration: i64) -> i64 { self.clock().clamp(0, duration) }
    fn drained(&self) -> bool { self.cursor >= self.end && self.played >= self.submitted }
}

fn accepted() -> Value { json!({"accepted": true}) }
fn rejected(reason: Failure) -> Value { json!({"accepted": false, "code": reason}) }

type Events = Arc<Mutex<VecDeque<(u64, Value)>>>;
fn push_event(events: &Events, epoch: u64, value: Value) {
    let Ok(mut queue) = events.lock() else { return; };
    // Position is the only high-frequency observation. Preserve critical
    // ready/seek/EOS/error/stop replies and coalesce old position samples.
    if value["observation"]["type"] == "position" {
        queue.retain(|(e, v)| *e != epoch || v["observation"]["type"] != "position"
            || v["observation"]["execution_id"] != value["observation"]["execution_id"]);
    }
    if queue.len() >= EVENT_LIMIT {
        if let Some(i) = queue.iter().position(|(_, v)| v["observation"]["type"] == "position") {
            let _ = queue.remove(i);
        } else {
            // There are at most COMMAND_LIMIT outstanding requests. Reaching
            // this bound indicates a retired/unresponsive document.
            let _ = queue.pop_front();
        }
    }
    queue.push_back((epoch, value));
}

struct Playback {
    program: Value,
    execution: String,
    video: Video,
    input: LocalProgram,
    audio: Option<Audio>,
    stage: Arc<Stage>,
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
    events: Events,
    epoch: u64,
}
impl Playback {
    fn open(source: &Source, cmd: &Value, settings: Settings, stage: Arc<Stage>, events: Events, epoch: u64)
        -> Result<Self, Failure>
    {
        let (program, identity, execution) = identity(cmd)?;
        let client = string(cmd, "client_id", 128)?.to_owned();
        let seconds = finite(cmd, "start_seconds")?.max(0.);
        let desired = cmd["play"].as_bool().ok_or("apple-invalid-command")?;
        let (input, file) = source.open(client, identity).ok_or("apple-program-unavailable")?;
        let audio_end = input.audio_end_frames();
        let video = Video::open(file)?;
        let duration = video.duration;
        let position = frames(seconds, duration);
        let now = Instant::now();
        let mut player = Self {
            program, execution, input, video, audio: None, stage, token: 0,
            timeline: Timeline::new(position, duration, audio_end, settings.offset()),
            settings, duration, audio_end, position, desired, playing: false, started: false,
            ready: false, primed: false, ended: false, video_eof: false, suspended: false,
            sequence: 0, seek_id: 0, pending_seek: None, last_advance: now, next_check: now,
            next_report: now, frames_before_reset: 0, events, epoch,
        };
        player.reset(position)?;
        Ok(player)
    }
    fn matches(&self, cmd: &Value) -> bool {
        cmd["execution_id"] == self.execution && cmd["program"] == self.program
    }
    fn reset(&mut self, position: i64) -> Result<(), Failure> {
        // Synchronous queue destruction fences old audio before re-preroll.
        drop(self.audio.take());
        self.started = false;
        self.playing = false;
        self.position = position.clamp(0, self.duration);
        self.timeline = Timeline::new(self.position, self.duration, self.audio_end, self.settings.offset());
        self.frames_before_reset += self.stage.delivered();
        self.token = self.stage.reset(true);
        self.primed = false;
        self.video_eof = false;
        self.ended = false;
        self.video.seek(self.position)?;
        let audio = Audio::open()?;
        audio.gain(self.settings.gain())?;
        self.audio = Some(audio);
        self.last_advance = Instant::now();
        self.next_report = self.last_advance;
        Ok(())
    }
    fn observe(&mut self, kind: &str, extra: Value) {
        self.sequence += 1;
        let mut value = json!({
            "type": kind, "seq": self.sequence, "program": self.program,
            "execution_id": self.execution, "position": self.position as f64 / RATE as f64,
            "duration": self.duration as f64 / RATE as f64,
            "frames_rendered": self.frames_before_reset + self.stage.delivered()
        });
        if let Some(fields) = extra.as_object() {
            for (key, field) in fields { value[key] = field.clone(); }
        }
        push_event(&self.events, self.epoch, json!({"observation": value}));
    }
    fn failure(&mut self, code: Failure) {
        self.observe("error", json!({"fatal": true, "code": code}));
    }
    fn refresh_clock(&mut self) -> bool {
        let report = self.audio.as_ref().map_or(-1, Audio::played);
        let advanced = self.timeline.update_clock(report);
        self.position = self.timeline.position(self.duration);
        advanced
    }
    fn pause_output(&mut self) -> Result<(), Failure> {
        if self.started {
            self.refresh_clock();
            self.audio.as_ref().ok_or("apple-audio-unavailable")?.pause()?;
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
        if let Some(play) = play { self.desired = play; }
        self.seek_id = self.seek_id.checked_add(1).ok_or("apple-seek-id")?;
        self.pending_seek = Some(self.seek_id);
        self.reset(frames(seconds, self.duration))?;
        self.observe("paused", json!({}));
        Ok(self.seek_id)
    }
    fn apply_settings(&mut self, settings: Settings) -> Result<(), Failure> {
        let reset = settings.delay_ms != self.settings.delay_ms || settings.key != self.settings.key;
        self.settings = settings;
        if reset && !self.ended && !self.suspended {
            self.refresh_clock();
            self.reset(self.position)?;
            self.observe("paused", json!({}));
        } else if let Some(audio) = self.audio.as_ref() {
            audio.gain(settings.gain())?;
        }
        Ok(())
    }
    fn fill(&mut self) -> Result<(), Failure> {
        let audio = self.audio.as_ref().ok_or("apple-audio-unavailable")?;
        let mut buffer = [0.0_f32; CHUNK * 2];
        // Four fixed buffers (about 85 ms) and one scratch block. No decoding
        // takes place in CoreAudio's real-time callback.
        for _ in 0..4 {
            if self.timeline.cursor >= self.timeline.end || !audio.space() { break; }
            let count = ((self.timeline.end - self.timeline.cursor).min(CHUNK as i64)) as usize;
            let pcm = &mut buffer[..count * 2];
            if !self.input.read(self.timeline.cursor - self.settings.offset(), self.settings.key, pcm) {
                return Err("apple-pcm-read");
            }
            let boost = self.settings.volume.max(1.);
            if boost > 1. {
                for sample in pcm.iter_mut() { *sample = (*sample * boost).clamp(-1., 1.); }
            }
            audio.push(pcm)?;
            self.timeline.cursor += count as i64;
            self.timeline.submitted += count as i64;
        }
        Ok(())
    }
    fn pump(&mut self) -> Result<(), Failure> {
        let now = Instant::now();
        if now >= self.next_check {
            if !self.input.valid() { return Err("stale-program"); }
            self.next_check = now + Duration::from_millis(200);
        }
        if self.stage.failed() { return Err("apple-render-or-interruption-failed"); }
        if !self.stage.active() {
            if !self.suspended {
                self.refresh_clock();
                drop(self.audio.take());
                self.started = false;
                self.playing = false;
                self.suspended = true;
                self.observe("paused", json!({}));
            }
            self.last_advance = now;
            return Ok(());
        }
        if self.suspended {
            self.suspended = false;
            if !self.ended { self.reset(self.position)?; }
        }
        if self.ended { return Ok(()); }
        let play = self.desired;
        if self.started && self.refresh_clock() { self.last_advance = now; }
        let target = if self.primed { self.timeline.clock().clamp(0, self.duration) } else { self.position };
        if !self.video_eof && (!self.primed || play) {
            self.video_eof = self.video.pump(&self.stage, self.token, target)?;
        }
        if !self.primed && self.stage.delivered() > 0 {
            self.primed = true;
            self.last_advance = now;
            if !self.ready {
                self.ready = true;
                self.observe("ready", json!({}));
            }
            if let Some(seek_id) = self.pending_seek.take() {
                self.observe("seek-settled", json!({"seek_id": seek_id}));
            }
        }
        if self.primed && play {
            self.fill()?;
            if !self.started && self.timeline.submitted > self.timeline.played {
                self.audio.as_ref().ok_or("apple-audio-unavailable")?.start()?;
                self.started = true;
                self.last_advance = now;
            }
            if self.started && self.refresh_clock() { self.last_advance = now; }
            if self.started && !self.playing && self.timeline.played > 0 {
                self.playing = true;
                self.observe("playing", json!({}));
            }
            if self.timeline.drained() && self.video_eof {
                self.position = self.duration;
                drop(self.audio.take()); // stop/dispose before announcing drained EOS
                self.started = false;
                self.playing = false;
                self.desired = false;
                self.ended = true;
                self.observe("eos", json!({}));
                return Ok(());
            }
        }
        if (!self.primed || play) && now.saturating_duration_since(self.last_advance) > WATCHDOG {
            return Err("apple-playback-stalled");
        }
        if self.ready && now >= self.next_report {
            self.next_report = now + Duration::from_millis(250);
            self.observe("position", json!({}));
        }
        Ok(())
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        // Audio teardown must be complete before the stop acknowledgement;
        // the cache pins are released only after the video decoder is closed.
        drop(self.audio.take());
        self.stage.reset(false);
    }
}

fn string<'a>(cmd: &'a Value, name: &str, max: usize) -> Result<&'a str, Failure> {
    cmd[name].as_str().filter(|s| !s.is_empty() && s.len() <= max).ok_or("apple-invalid-command")
}
fn finite(cmd: &Value, name: &str) -> Result<f64, Failure> {
    cmd[name].as_f64().filter(|n| n.is_finite()).ok_or("apple-invalid-command")
}
fn frames(seconds: f64, duration: i64) -> i64 {
    (seconds.clamp(0., duration as f64 / RATE as f64) * RATE as f64).round() as i64
}
fn identity(cmd: &Value) -> Result<(Value, Program, String), Failure> {
    let execution = string(cmd, "execution_id", 128)?.to_owned();
    let value = &cmd["program"];
    if !value.as_object().is_some_and(|o| o.len() == 5)
        || value["playback_generation"].as_u64().is_none_or(|n| n > 9_007_199_254_740_991)
    { return Err("apple-invalid-program"); }
    for name in ["item_id", "item_incarnation_id", "selected_audio_variant_id", "artifact_set_id"] {
        string(value, name, 512)?;
    }
    let program = serde_json::from_value(value.clone()).map_err(|_| "apple-invalid-program")?;
    Ok((value.clone(), program, execution))
}
fn optional_play(cmd: &Value) -> Result<Option<bool>, Failure> {
    match cmd.get("play") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or("apple-invalid-command"),
    }
}

struct Envelope { epoch: u64, ticket: u64, command: Value }
struct Worker {
    source: Source,
    commands: Receiver<Envelope>,
    stage: Arc<Stage>,
    events: Events,
    document_epoch: Arc<AtomicU64>,
    enabled: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    epoch: u64,
    playback: Option<Playback>,
    pending_settings: Option<(String, Value, Settings)>,
}
impl Worker {
    fn reconcile(&mut self) {
        let current = self.document_epoch.load(Ordering::Acquire);
        if current != self.epoch || !self.enabled.load(Ordering::Acquire) {
            drop(self.playback.take());
            self.pending_settings = None;
            self.epoch = current;
        }
    }
    fn execute(&mut self, cmd: &Value) -> Result<Value, Failure> {
        let op = string(cmd, "op", 32)?;
        match op {
            "load" => {
                if !self.enabled.load(Ordering::Acquire) { return Err("apple-native-disabled"); }
                if self.playback.is_some() { return Err("apple-player-busy"); }
                let (program, _, execution) = identity(cmd)?;
                let settings = self.pending_settings.take()
                    .filter(|(e, p, _)| *e == execution && *p == program)
                    .map_or_else(Settings::default, |(_, _, s)| s);
                self.playback = Some(Playback::open(&self.source, cmd, settings, self.stage.clone(), self.events.clone(), self.epoch)?);
                Ok(accepted())
            }
            "settings" => {
                let (program, _, execution) = identity(cmd)?;
                if let Some(player) = self.playback.as_mut() {
                    if !player.matches(cmd) { return Err("stale-program"); }
                    player.apply_settings(player.settings.updated(cmd)?)?;
                } else {
                    let old = self.pending_settings.take()
                        .filter(|(e, p, _)| *e == execution && *p == program)
                        .map_or_else(Settings::default, |(_, _, s)| s);
                    self.pending_settings = Some((execution, program, old.updated(cmd)?));
                }
                Ok(accepted())
            }
            "stop" => {
                let (_, _, execution) = identity(cmd)?;
                if self.playback.as_ref().is_some_and(|player| player.matches(cmd)) {
                    drop(self.playback.take());
                }
                if self.pending_settings.as_ref().is_some_and(|(e, _, _)| *e == execution) {
                    self.pending_settings = None;
                }
                Ok(accepted())
            }
            "play" | "pause" | "seek" => {
                let player = self.playback.as_mut().filter(|player| player.matches(cmd)).ok_or("stale-program")?;
                if op == "seek" {
                    let id = player.seek(finite(cmd, "seconds")?, optional_play(cmd)?)?;
                    Ok(json!({"accepted": true, "seek_id": id}))
                } else {
                    player.intent(op == "play")?;
                    Ok(accepted())
                }
            }
            _ => Err("apple-unsupported-command"),
        }
    }
    fn run(mut self) {
        while self.alive.load(Ordering::Acquire) {
            self.reconcile();
            let interval = if self.playback.is_some() { 5 } else { 100 };
            match self.commands.recv_timeout(Duration::from_millis(interval)) {
                Ok(request) => {
                    self.reconcile();
                    if request.epoch != self.epoch { continue; }
                    let result = self.execute(&request.command);
                    if let Err(reason) = result.as_ref() {
                        if *reason != "stale-program"
                            && self.playback.as_ref().is_some_and(|p| p.matches(&request.command))
                        {
                            if let Some(mut player) = self.playback.take() { player.failure(*reason); }
                        }
                    }
                    self.reconcile();
                    if request.epoch == self.epoch {
                        push_event(&self.events, self.epoch, json!({
                            "ticket": request.ticket, "result": result.unwrap_or_else(rejected)
                        }));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.reconcile();
            if let Some(player) = self.playback.as_mut() {
                if let Err(reason) = player.pump() {
                    player.failure(reason);
                    drop(self.playback.take());
                }
            }
        }
        drop(self.playback.take());
    }
}

/// Main-frame-only WK bridge. Requests return bounded tickets; the document
/// polls observations and command results. Stop is acknowledged after actual
/// worker teardown, not merely after the command was enqueued.
pub(crate) struct Bridge {
    source: Source,
    stage: Arc<Stage>,
    companion: Option<bool>,
    enabled: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    events: Events,
    commands: Option<SyncSender<Envelope>>,
    pending: HashSet<u64>,
    next_ticket: u64,
}
impl Bridge {
    #[cfg(target_os = "ios")]
    pub(crate) fn new(view: &crate::ios_platform::HostWebView) -> Option<Self> {
        unsafe { Self::new_raw(std::ptr::from_ref(view).cast(), Source) }
    }
    #[cfg(target_os = "macos")]
    pub(crate) unsafe fn desktop(view: *const c_void, source: Source) -> Option<Self> {
        unsafe { Self::new_raw(view, source) }
    }
    unsafe fn new_raw(view: *const c_void, source: Source) -> Option<Self> {
        let handle = unsafe { bk_apple_stage_create(view) };
        if handle.is_null() { return None; }
        Some(Self {
            source, stage: Arc::new(Stage(handle as usize)), companion: None,
            enabled: Arc::new(AtomicBool::new(unsafe { bk_apple_stage_preference() })),
            alive: Arc::new(AtomicBool::new(true)), epoch: Arc::new(AtomicU64::new(1)),
            events: Arc::new(Mutex::new(VecDeque::new())), commands: None,
            pending: HashSet::new(), next_ticket: 0,
        })
    }
    fn available(&mut self) -> bool {
        *self.companion.get_or_insert_with(|| self.source.available())
            && unsafe { bk_apple_stage_available(self.stage.ptr()) }
    }
    fn status(&mut self) -> Value {
        let available = self.available();
        let native = available && self.enabled.load(Ordering::Acquire);
        let mut value = json!({
            "platform": PLATFORM, "configured": if native { PLATFORM } else { "legacy" }
        });
        value[PLATFORM] = json!({"available": available, "qualification": "experimental"});
        value
    }
    pub(crate) fn retire_document(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.pending.clear();
        if let Ok(mut queue) = self.events.lock() { queue.clear(); }
        self.stage.reset(false);
    }
    fn start_worker(&mut self) -> Result<(), Failure> {
        if self.commands.is_some() { return Ok(()); }
        let (tx, rx) = mpsc::sync_channel(COMMAND_LIMIT);
        let stage = self.stage.clone();
        let source = self.source.clone();
        let events = self.events.clone();
        let document_epoch = self.epoch.clone();
        let enabled = self.enabled.clone();
        let alive = self.alive.clone();
        let epoch = self.epoch.load(Ordering::Acquire);
        let _worker = thread::Builder::new().name("bilikara-apple-local".into())
            .spawn(move || {
                // LocalProgram and native decoder handles are not Send. Construct
                // even the empty Worker on its owning thread.
                Worker {
                    source, commands: rx, stage, events, document_epoch, enabled, alive, epoch,
                    playback: None, pending_settings: None,
                }.run()
            }).map_err(|_| "apple-worker-unavailable")?;
        self.commands = Some(tx);
        Ok(())
    }
    fn command(&mut self, command: Value) -> Result<Value, Failure> {
        let op = string(&command, "op", 32)?;
        if op != "stop" && !self.available() { return Err("apple-native-unavailable"); }
        if op == "stop" && self.commands.is_none() { return Ok(accepted()); }
        if self.pending.len() >= COMMAND_LIMIT { return Err("apple-native-busy"); }
        self.start_worker()?;
        self.next_ticket = self.next_ticket.checked_add(1).ok_or("apple-native-ticket")?;
        let ticket = self.next_ticket;
        self.commands.as_ref().ok_or("apple-worker-unavailable")?.try_send(Envelope {
            epoch: self.epoch.load(Ordering::Acquire), ticket, command
        }).map_err(|_| "apple-native-busy")?;
        self.pending.insert(ticket);
        Ok(json!({"ticket": ticket}))
    }
    fn poll(&mut self) -> Value {
        let current = self.epoch.load(Ordering::Acquire);
        let mut messages = Vec::new();
        if let Ok(mut queue) = self.events.lock() {
            for (epoch, message) in queue.drain(..) {
                if epoch != current { continue; }
                if let Some(ticket) = message["ticket"].as_u64() {
                    if !self.pending.remove(&ticket) { continue; }
                }
                messages.push(message);
            }
        }
        json!({"messages": messages})
    }
    fn surface(&self, value: &Value) -> Result<Value, Failure> {
        let visible = value["visible"].as_bool().ok_or("apple-invalid-surface")?;
        let (x, y, w, h) = (finite(value, "x")?, finite(value, "y")?,
            finite(value, "width")?, finite(value, "height")?);
        if x.abs() > 100_000. || y.abs() > 100_000. || !(0.0..=100_000.0).contains(&w)
            || !(0.0..=100_000.0).contains(&h) { return Err("apple-invalid-surface"); }
        unsafe { bk_apple_stage_surface(self.stage.ptr(), visible, x, y, w, h) }
            .then(accepted).ok_or("apple-surface-unavailable")
    }
    pub(crate) fn request(&mut self, request: Value) -> Value {
        let method = request["method"].as_str().unwrap_or_default();
        let body = request.get("body").cloned().unwrap_or(Value::Null);
        let result = match method {
            "status" => Ok(self.status()),
            "preference" => {
                let engine = body["engine"].as_str().unwrap_or_default();
                if engine != "legacy" && (engine != PLATFORM || !self.available()) {
                    Err("apple-native-unavailable")
                } else {
                    let enabled = engine == PLATFORM;
                    self.enabled.store(enabled, Ordering::Release);
                    unsafe { bk_apple_stage_set_preference(enabled) };
                    Ok(self.status())
                }
            }
            "surface" => self.surface(&body),
            "command" => self.command(body),
            "poll" => Ok(self.poll()),
            "snapshot" => Ok(json!({"engine": null})),
            _ => Err("apple-unsupported-method"),
        };
        result.unwrap_or_else(rejected)
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        self.retire_document();
        drop(self.commands.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_delay_keeps_one_program_clock_and_waits_for_audio_tail() {
        let positive = Timeline::new(0, 10 * RATE, 10 * RATE, RATE / 2);
        assert_eq!(positive.base, 0);
        assert_eq!(positive.cursor - RATE / 2, -RATE / 2);
        assert_eq!(positive.end, 10 * RATE + RATE / 2);
        let mut negative = Timeline::new(0, 10 * RATE, 10 * RATE, -RATE / 2);
        assert_eq!(negative.base, -RATE / 2);
        assert_eq!(negative.cursor + RATE / 2, 0);
        negative.submitted = RATE;
        assert!(negative.update_clock(RATE / 4));
        assert_eq!(negative.position(10 * RATE), 0);
        assert!(negative.update_clock(RATE));
        assert_eq!(negative.position(10 * RATE), RATE / 2);
        assert!(!negative.update_clock(RATE / 2));
        assert!(!negative.drained());
    }
}
