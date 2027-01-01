// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The continuous composited cast ("show"). Songs, the pause picture and the
//! between-song cards are generated as segments (L2 runs) whose PCR/PTS/DTS
//! are spliced onto one session clock, so that songs follow each other in one
//! live URI without a break. What a person asks for does not wait for the lead
//! and the receiver's buffer: a pause goes to the receiver, and a seek or
//! another song begins a new URI (`worker::show_control`). For a receiver that
//! does not take part this generator is retargeted instead, as it is for
//! settings, and the TV sees the change that much later.
use super::*;
use crate::app_state::cast::profiles::Quality;
use crate::app_state::{AppStateRequest, PlaylistItem, native_session::try_with_app};
use crate::cast_compositor::{
    self, Compositor, Failure, FailureKind, Session, frame::Track, telemetry,
};
use crate::dlna::cast_http::{LiveProducer, LiveStream};
use crate::experimental_libav::copied::CopiedVideo;
use crate::experimental_libav::live_audio::composed::{Composed, ComposedVideo};
use crate::experimental_libav::{
    LibavMetadataProbe, ProbeError,
    cast_mux::CastStart,
    live_audio::{
        Composite, CompositeSource, CompositeVideo, Control, EncodedUnit, Encoder, Event, Retry,
        TranscodeCodec, TranscodeFacts, TranscodeFault, TranscodeObserver, TranscodeOptions,
        composite,
    },
};
use bilikara_rust::codec_selection::CodecSide;
use bilikara_rust::composite_ladder::{Cause, Level, Situation};
use bilikara_rust::output_audio::OffsetMode;
use overlay::{Cache, Card, Song};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicU64};
use std::time::Instant;

pub(super) mod cards;
pub(crate) mod host;
pub(super) mod passing;
use host::{LISTED, Link};
use passing::{Compose, Composer, Passes, Passing, Screens, screen_size};

pub(super) const FPS: (u32, u32) = (30, 1);
/// H.264 level of 1080p with up to 60 pictures a second.
const FAST_LEVEL: u8 = 42;
/// Data is produced this far ahead of the session clock. Besides the
/// receiver's start, it absorbs each segment's decoder/encoder setup.
const LEAD: Duration = Duration::from_millis(2_500);
/// Assumed receiver buffering, only for the Host's position display and only
/// while the receiver's own clock cannot be believed. Not measured on a real
/// television yet.
const RECEIVER_BUFFER: Duration = Duration::from_millis(1_000);
/// How far RelTime may be from the session clock while it is believed. Many
/// receivers report whole seconds.
const CLOCK_TOLERANCE: f64 = 1.5;
/// How long it must have moved with the session clock before that.
const CLOCK_RUN: Duration = Duration::from_secs(4);
/// The most a receiver can be behind: the endpoint keeps ten seconds.
const CLOCK_MAX_LAG: f64 = 10.0;
/// How much of the lead a song change may spend on waiting for the Host to
/// save it, so that an ordinary disk leaves no trace in the picture. After
/// that a card stands until the change is on the disk.
const PROMOTION_WAIT: Duration = Duration::from_secs(1);
/// The same for the copy that names a track outside the opened pair.
const TRACK_WAIT: Duration = Duration::from_secs(1);
/// Cards and pauses run in pieces this long; the next one continues them.
const STILL_US: i64 = 600_000_000;
const FAILED_CARD_US: i64 = 3_000_000;
/// Around the countdown the up-next screen fades in, and stands at zero for
/// as long: the Audience page fades it out only once the song plays.
const FADES_US: i64 = 2 * overlay::FADE_US as i64;
/// Consecutive failed segments that stop the show.
const MAX_FAILURES: u32 = 3;
/// Pipeline failures of one program before its song is passed over.
const MAX_PROGRAM_RETRIES: u32 = 1;
/// A program that played this long without a break has recovered: its next
/// failure is a new one.
const RECOVERED_US: i64 = 30_000_000;
/// The encoder must take a picture within this time, or the segment fails.
const ENCODER_STALL_MS: u32 = 5_000;
/// A song that has produced nothing for so long is not tried on another GPU
/// arrangement: what is left of the start has to do for the processor.
const LEVEL_TRIALS: Duration = Duration::from_secs(4);
/// A call into the companion that has not come back for so long never will: its
/// own limits are far below. Pure media takes over.
const LOST: Duration = Duration::from_secs(15);
/// The same for a call that was told to end, which it otherwise does at once.
const LOST_AT_END: Duration = Duration::from_secs(5);
/// Behind the session clock by this much, the receiver's buffer is empty.
const BEHIND: Duration = Duration::from_secs(2);
/// How long a late generator may take to start catching up.
const CATCH_UP: Duration = Duration::from_secs(10);

/// Tells a generator that is too slow for its song from one that was held up
/// (a busy start, a suspended device) and is catching up again.
#[derive(Default)]
struct Pace(Option<(Instant, Duration)>);
impl Pace {
    fn overloaded(&mut self, behind: Duration, now: Instant) -> bool {
        if behind < BEHIND {
            self.0 = None;
            return false;
        }
        let (since, then) = *self.0.get_or_insert((now, behind));
        if now.saturating_duration_since(since) < CATCH_UP {
            return false;
        }
        self.0 = Some((now, behind));
        behind >= then
    }
}

/// How every segment of one show is encoded; fixed for the connection so
/// the receiver's decoder never sees a new size.
#[derive(Clone)]
pub(super) struct Plan {
    video: Video,
    pub width: u32,
    pub height: u32,
    pub bit_rate: u32,
    /// The most pictures a second of a song. The screens have `FPS`.
    pub fps: (u32, u32),
    fallback: Option<&'static str>,
}
#[derive(Clone)]
enum Video {
    External(Arc<dyn Compositor>),
    Transcode(TranscodeCodec),
}
impl Plan {
    /// Diagnostics name of the planned encoder.
    pub fn encoder(&self) -> &'static str {
        match &self.video {
            Video::External(c) => c.name(),
            Video::Transcode(TranscodeCodec::H264) => "companion_h264",
            Video::Transcode(TranscodeCodec::Mpeg2) => "companion_mpeg2",
        }
    }
}

/// For tests of waiting and order: a picture that no machine is too slow for.
#[cfg(test)]
pub(super) static SMALL_SHOW: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub(super) static TEST_NO_ENCODER: AtomicBool = AtomicBool::new(false);

/// Expected codec before the encoder is started. Windows Media Foundation and
/// Apple VideoToolbox prefer H.264; the shared L2 planner can still fall back
/// to MPEG-2 on a compatible receiver when a hardware encoder fails.
pub(super) fn expected_codec() -> &'static str {
    if cast_compositor::capability().is_some()
        || cfg!(target_os = "windows")
        || cfg!(any(target_os = "ios", target_os = "macos"))
    {
        "h264"
    } else {
        "mpeg2"
    }
}

/// Hardware or Media Foundation H.264 at 1080p; the software MPEG-2
/// fallback at 720p keeps a desktop CPU in real time.
pub(super) fn plan(
    kinds: u32,
    platform: Option<Arc<dyn Compositor>>,
) -> Result<Plan, &'static str> {
    plan_at(kinds, platform, Quality::default())
}

/// With one of the offered rates and sizes. MPEG-2 needs more bits for the same
/// picture and stays at 720p, or less, and 30 pictures.
fn plan_at(
    kinds: u32,
    platform: Option<Arc<dyn Compositor>>,
    quality: Quality,
) -> Result<Plan, &'static str> {
    let Quality {
        bit_rate,
        frame_rate,
        height,
    } = quality;
    let mpeg2 = match bit_rate {
        8_000 => 7_500_000,
        rate => (rate * 1000).max(5_000_000),
    };
    let (video, (width, height), bit_rate) =
        match platform.filter(|_| kinds & composite::KIND_EXTERNAL != 0) {
            Some(platform) => (Video::External(platform), quality.size(), bit_rate * 1000),
            None if kinds & composite::KIND_H264 != 0 => (
                Video::Transcode(TranscodeCodec::H264),
                quality.size(),
                bit_rate * 1000,
            ),
            None if kinds & composite::KIND_MPEG2 != 0 => {
                let size = Quality {
                    height: height.min(720),
                    ..quality
                }
                .size();
                (Video::Transcode(TranscodeCodec::Mpeg2), size, mpeg2)
            }
            None => return Err("composite_unavailable"),
        };
    let fps = match video {
        Video::Transcode(TranscodeCodec::Mpeg2) => FPS,
        _ => (frame_rate, 1),
    };
    // Receiver tests capture small pictures at a small rate.
    #[cfg(test)]
    let (width, height, bit_rate) = std::env::var("BILIKARA_TEST_CAST_SHOW_SIZE")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?, 600_000))
        })
        .or_else(|| {
            let small = SMALL_SHOW.load(Ordering::Acquire);
            small.then_some((320, 180, 600_000))
        })
        .unwrap_or((width, height, bit_rate));
    Ok(Plan {
        video,
        width,
        height,
        bit_rate,
        fps,
        fallback: None,
    })
}

/// Encoder registration is a hint. Before publishing a continuous URI, check
/// the internal H.264 encoder at the actual output settings. The selected
/// codec stays fixed for the life of that URI.
fn confirm_plan(
    mut selected: Plan,
    kinds: u32,
    permits_mpeg2: bool,
    quality: Quality,
    stop: &AtomicBool,
    probe_h264: impl FnOnce(&Plan) -> bool,
) -> Result<Plan, &'static str> {
    if !matches!(selected.video, Video::Transcode(TranscodeCodec::H264)) {
        return Ok(selected);
    }
    let usable = !stop.load(Ordering::Acquire) && probe_h264(&selected);
    if stop.load(Ordering::Acquire) {
        return Err("cancelled");
    }
    if usable {
        return Ok(selected);
    }
    if !permits_mpeg2 || kinds & composite::KIND_MPEG2 == 0 {
        return Err("composite_unavailable");
    }
    selected = plan_at(composite::KIND_MPEG2, None, quality)?;
    selected.fallback = Some("h264_encoder_unavailable");
    Ok(selected)
}

/// Whether the system's H.264 encoder works at all. One that only fails with
/// the unconfirmed input layout must not cost the output its H.264.
fn h264_usable(session: &Session, probe: impl Fn(bool) -> Option<Encoder>) -> bool {
    let usable = |nv12| match probe(nv12) {
        Some(Encoder::VideoToolbox | Encoder::MediaFoundationHardware) => true,
        Some(Encoder::MediaFoundationSoftware) => {
            session.no_hardware_encoder();
            true
        }
        _ => false,
    };
    let nv12 = session.nv12();
    if usable(nv12) {
        return true;
    }
    if !nv12 {
        return false;
    }
    session.refuse_nv12();
    usable(false)
}

fn probe_transcode(
    probe: &LibavMetadataProbe,
    plan: &Plan,
    stop: &AtomicBool,
    nv12: bool,
) -> Option<Encoder> {
    let Video::Transcode(codec) = plan.video else {
        return None;
    };
    let mut keyframe = false;
    let report = probe
        .render_composited_ts_with_events(
            None,
            &[],
            0,
            stop,
            &mut |event| {
                if let Event::Data {
                    key: true, bytes, ..
                } = event
                {
                    keyframe |= !bytes.is_empty();
                }
                !stop.load(Ordering::Acquire)
            },
            &mut || Ok(neutral_control()),
            Composite {
                video: CompositeVideo::Transcode {
                    codec,
                    width: plan.width,
                    height: plan.height,
                },
                source: CompositeSource::Blank,
                fps: FPS,
                bit_rate: plan.bit_rate,
                end_us: 500_000,
                overlay: None,
                options: TranscodeOptions {
                    nv12,
                    ..Default::default()
                },
            },
        )
        .ok()?;
    (keyframe && report.video_packets > 0).then_some(report.encoder)
}

/// What a show segment put on the session clock, for the Host's position.
#[derive(Clone, Debug)]
struct Record {
    session_us: i64,
    item: Option<String>,
    /// Source microseconds at `session_us`.
    origin_us: i64,
    moving: bool,
}

/// What the next address of the same cast need not find out again.
#[derive(Clone, Default)]
struct Kept {
    plan: Option<Plan>,
    /// The song, by incarnation, whose own pictures broke off.
    unpassable: Option<String>,
    /// Of songs, by incarnation; the newest few.
    sizes: VecDeque<(String, (u32, u32))>,
}

/// The program of the Host that a show is on, and its song by id and
/// incarnation; both are empty without one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct On {
    pub program: u64,
    pub song: (String, String),
    /// Its files were not there yet when the show came to it. Their arrival is
    /// another program of the Host, and nobody's choice.
    pub waits: bool,
}

/// Worker <-> generator state.
#[derive(Default)]
pub(super) struct Shared {
    version: AtomicU64,
    /// The program it was meant for and the position.
    seek: Mutex<Option<(u64, f64)>>,
    records: Mutex<VecDeque<Record>>,
    /// What began before this session time shows where the song was before the
    /// last seek.
    outdated_us: AtomicI64,
    /// Where the show began and where its own advances led. The Host is
    /// elsewhere once somebody chose another song.
    on: Mutex<On>,
    kept: Mutex<Kept>,
    /// Session microseconds of the newest pushed data.
    generated_us: AtomicI64,
    timing: Mutex<diagnostics::CompositeTiming>,
    /// Its clock is the session clock: it begins with the first byte that the
    /// receiver gets and stands still while the receiver does.
    stream: std::sync::OnceLock<Arc<LiveStream>>,
    /// Microseconds the receiver is behind the session clock by its own
    /// report; 0 without a believable one.
    receiver_lag_us: AtomicU64,
    /// The same by when it said that it plays.
    started_lag_us: AtomicU64,
    /// It has not begun to play yet, and shows nothing of this stream.
    awaited: AtomicBool,
    encoder: Mutex<Option<String>>,
    /// The companion encoder the published stream uses.
    transcoder: std::sync::OnceLock<Encoder>,
    /// Components, continuity and bounded facts of this published output.
    pub session: Arc<Session>,
    /// The last song was passed over because casting cannot send this media.
    /// The show goes on; the Host says what pure media would say.
    unsupported_song: Mutex<Option<&'static str>>,
    /// The program of a song that only the Host can play, and the session time
    /// since which the stream holds nothing but black for it.
    aside: Mutex<Option<(u64, i64)>>,
    /// The media length of an item (seconds), from its preflight.
    duration: Mutex<Option<(String, f64)>>,
}
impl Shared {
    pub fn timing(&self) -> diagnostics::CompositeTiming {
        let mut timing = self.timing.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(elapsed) = self.elapsed() {
            let generated = self.generated_us.load(Ordering::Acquire);
            let lead = (generated - elapsed.as_micros() as i64) / 1000;
            timing.lead_ms = lead;
            // Do not mistake the initial fill (including Start before AAC)
            // for an underrun later in the show.
            if generated > 0 && elapsed >= LEAD {
                timing.min_lead_ms = Some(timing.min_lead_ms.map_or(lead, |min| min.min(lead)));
            }
        }
        *timing
    }

    pub fn pipeline(&self) -> telemetry::Report {
        self.session.recorder.report()
    }

    /// The Host changed pause, settings or program: re-decide now.
    pub fn retarget(&self) {
        self.version.fetch_add(1, Ordering::AcqRel);
    }
    pub fn seek(&self, program: u64, position: f64) {
        *self.seek.lock().unwrap_or_else(|e| e.into_inner()) = Some((program, position));
        let records = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(newest) = records.back() {
            self.outdated_us
                .store(newest.session_us + 1, Ordering::Release);
        }
        drop(records);
        self.retarget();
    }
    /// For another address of the same cast.
    pub fn following(&self) -> Self {
        Self {
            session: Arc::new(self.session.following()),
            kept: Mutex::new(self.kept().clone()),
            ..Self::default()
        }
    }
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn on(&self) -> On {
        self.on.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// Only with the state lock, so that the worker never takes the show's own
    /// advance for somebody's choice.
    pub fn go_on(&self, on: On) {
        *self.on.lock().unwrap_or_else(|e| e.into_inner()) = on;
    }
    /// Seconds of `item` from its media, once a segment inspected it.
    pub fn duration(&self, item: &str) -> Option<f64> {
        self.duration
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(id, _)| id == item)
            .map(|(_, seconds)| *seconds)
    }
    pub fn song_error(&self) -> Option<&'static str> {
        *self
            .unsupported_song
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
    pub fn encoder(&self) -> Option<String> {
        self.encoder
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    /// Only moving video needs continuous consumption. The HTTP reader is
    /// downstream of the generator, which can already be sending a card
    /// while the receiver is still showing the previous song.
    pub fn sending_song(&self) -> bool {
        self.records
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .back()
            .is_some_and(|record| record.moving)
    }

    /// The session clock. A receiver that buffered nothing would show exactly
    /// this moment of the stream.
    pub fn elapsed(&self) -> Option<Duration> {
        self.stream.get()?.elapsed()
    }
    pub fn receiver_lag(&self, lag: Option<Duration>) {
        let us = lag.map_or(0, |lag| lag.as_micros().max(1) as u64);
        self.receiver_lag_us.store(us, Ordering::Release);
    }
    /// By the receiver's own report, if there is a believable one.
    pub fn known_lag(&self) -> Option<Duration> {
        match self.receiver_lag_us.load(Ordering::Acquire) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }
    fn lag(&self) -> Duration {
        let started = Duration::from_micros(self.started_lag_us.load(Ordering::Acquire));
        self.known_lag()
            .unwrap_or_else(|| started.max(RECEIVER_BUFFER))
    }
    /// Until `started` the Host stays where the receiver will begin.
    pub fn await_receiver(&self) {
        self.awaited.store(true, Ordering::Release);
    }
    /// The receiver plays, this much behind the session clock.
    pub fn started(&self, lag: Duration) {
        self.started_lag_us
            .store(lag.as_micros() as u64, Ordering::Release);
        self.awaited.store(false, Ordering::Release);
    }
    pub fn awaited(&self) -> bool {
        self.awaited.load(Ordering::Acquire)
    }

    /// Estimated position of `item` on the receiver (seconds), or None
    /// before it is on screen. The lead is not part of the delay: data is sent
    /// that much early, for the moment of the session clock it is stamped with.
    pub fn on_air(&self, item: &str) -> Option<f64> {
        if self.awaited() {
            return None;
        }
        let now = self.elapsed()?.checked_sub(self.lag())?.as_micros() as i64;
        let records = self.records.lock().unwrap_or_else(|e| e.into_inner());
        let record = records.iter().rev().find(|r| r.session_us <= now)?;
        if record.item.as_deref() != Some(item)
            || record.session_us < self.outdated_us.load(Ordering::Acquire)
        {
            return None;
        }
        let moved = if record.moving {
            now - record.session_us
        } else {
            0
        };
        Some((record.origin_us + moved) as f64 / 1_000_000.0)
    }
    fn stand_aside(&self, program: u64, session_us: i64) {
        let mut aside = self.aside.lock().unwrap_or_else(|e| e.into_inner());
        if aside.is_none_or(|(known, _)| known != program) {
            *aside = Some((program, session_us));
        }
    }
    /// Whether the receiver has shown everything before the song of `program`,
    /// which only the Host can play.
    pub fn passed(&self, program: u64) -> bool {
        let aside = *self.aside.lock().unwrap_or_else(|e| e.into_inner());
        !self.awaited()
            && aside.is_some_and(|(known, since)| {
                known == program
                    && self
                        .elapsed()
                        .and_then(|elapsed| elapsed.checked_sub(self.lag()))
                        .is_some_and(|shown| shown.as_micros() as i64 >= since)
            })
    }
    fn record(&self, record: Record) {
        let mut records = self.records.lock().unwrap_or_else(|e| e.into_inner());
        records.push_back(record);
        while records.len() > 32 {
            records.pop_front();
        }
    }
}

/// How far the receiver is behind the session clock by its own RelTime, which
/// counts from the first picture it got. Believed only after it moved with
/// the session clock for `CLOCK_RUN` within `CLOCK_TOLERANCE`.
#[derive(Default)]
pub(super) struct ReceiverClock {
    /// Session seconds of the data the newest reader began with.
    joined: Option<f64>,
    /// The first sample (session clock, RelTime) of the current run.
    run: Option<(Duration, f64)>,
    lags: VecDeque<f64>,
    /// Believed before a pause, until the run after it is long enough.
    before: Option<Duration>,
}
impl ReceiverClock {
    pub fn joined(&mut self, media_us: i64) {
        *self = Self {
            joined: Some(media_us as f64 / 1_000_000.0),
            ..Self::default()
        };
    }
    /// The receiver goes on after a pause. How long it took to stop and to go
    /// on again changes the distance a little.
    pub fn resumed(&mut self, before: Option<Duration>) {
        *self = Self {
            joined: self.joined,
            before,
            ..Self::default()
        };
    }
    /// Session time of the data the newest reader began with.
    pub fn joined_at(&self) -> Duration {
        Duration::from_secs_f64(self.joined.unwrap_or_default().max(0.0))
    }
    /// The moment of the session clock that is on the screen at `rel_time`.
    pub fn on_screen(&self, rel_time: Option<Duration>) -> Option<Duration> {
        let rel = rel_time.filter(|rel| !rel.is_zero())?;
        Some(Duration::from_secs_f64(self.joined?.max(0.0)) + rel)
    }
    /// One poll of a receiver that is playing the stream, at `elapsed`.
    pub fn observe(&mut self, rel_time: Option<Duration>, elapsed: Duration) -> Option<Duration> {
        let rel = rel_time.map(|t| t.as_secs_f64()).filter(|t| *t > 0.0);
        let (Some(joined), Some(rel)) = (self.joined, rel) else {
            self.run = None;
            return self.before;
        };
        let (since, first) = *self.run.get_or_insert((elapsed, rel));
        let expected = first + elapsed.saturating_sub(since).as_secs_f64();
        if (rel - expected).abs() > CLOCK_TOLERANCE {
            self.run = Some((elapsed, rel));
            self.lags.clear();
        }
        // Whole seconds are cut off: the smallest recent lag is the truest.
        self.lags.push_back(elapsed.as_secs_f64() - joined - rel);
        if self.lags.len() > 8 {
            self.lags.pop_front();
        }
        let (since, _) = self.run?;
        if elapsed.saturating_sub(since) < CLOCK_RUN {
            return self.before;
        }
        self.before = None;
        let lag = self.lags.iter().copied().fold(f64::INFINITY, f64::min);
        (-CLOCK_TOLERANCE..=CLOCK_MAX_LAG)
            .contains(&lag)
            .then(|| Duration::from_secs_f64(lag.max(0.0)))
    }
}

pub(super) struct Show {
    pub stream: Arc<LiveStream>,
    pub shared: Arc<Shared>,
    pub encoder: &'static str,
    pub preflight: diagnostics::MediaPreflight,
    pub fallback: Option<&'static str>,
    task: Option<tokio::task::JoinHandle<Result<(), ApiError>>>,
}
impl Show {
    /// The generator failed (or ended): its error.
    pub async fn check(&mut self) -> Result<(), ApiError> {
        if self.task.as_ref().is_some_and(|task| task.is_finished()) {
            self.task.take().unwrap().await.map_err(|_| {
                ApiError::new(409, "cast_prepare_failed", "Composited cast failed")
            })??;
            return Err(ApiError::new(
                409,
                "cast_prepare_failed",
                "Composited cast ended",
            ));
        }
        let silent = self.shared.session.pulse.silent();
        if silent.is_some_and(|silent| silent >= LOST) {
            return Err(ApiError::new(
                409,
                "cast_prepare_failed",
                "composite_timeout",
            ));
        }
        Ok(())
    }
    pub async fn stop(mut self) {
        let session = &self.shared.session;
        session.recorder.stop_requested();
        self.stream.cancel();
        if let Some(mut task) = self.task.take() {
            // Rounds and not the clock: a system that suspends the App in between
            // does not make the call late.
            let round = Duration::from_millis(50);
            let mut limit = LOST_AT_END;
            while tokio::time::timeout(round, &mut task).await.is_err() {
                limit = limit.saturating_sub(round);
                let silent = session.pulse.silent();
                if silent.is_some_and(|silent| silent >= LOST || limit.is_zero()) {
                    // The thread stays with the driver that keeps it, and with
                    // what it uses. Everybody else goes on.
                    session.lost();
                    eprintln!("[cast] cast_compositor_release_incomplete");
                    return;
                }
            }
        }
        session.recorder.released();
    }
}

/// What the user and the receiver decide about a show, for all of it.
pub(super) struct Wanted {
    pub permits_mpeg2: bool,
    pub quality: Quality,
    pub passes: Option<Passes>,
    /// The song that the receiver showed before, by id and incarnation. Another
    /// one gets its up-next screen, as within one stream.
    pub before: Option<(String, String)>,
}

/// Starts the generator for operation `id` and HTTP generation
/// `generation`; returns after the first segment buffers a video keyframe.
pub(super) async fn start(
    context: Arc<HostContext>,
    identity: (u64, u64),
    hub: Arc<overlay::Hub>,
    wanted: Wanted,
    shared: Arc<Shared>,
    cancel: &CancellationToken,
) -> Result<Show, ApiError> {
    let Wanted {
        permits_mpeg2,
        quality,
        passes,
        before,
    } = wanted;
    let (stream, producer) =
        LiveStream::playback().map_err(|_| ApiError::invalid("Invalid live options"))?;
    let _ = shared.stream.set(stream.clone());
    let (ready, planned) = tokio::sync::oneshot::channel();
    let task = {
        let stream = stream.clone();
        let shared = shared.clone();
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            // The companion handle is thread-affine on Windows: load and use
            // it on this thread only.
            let prepared = (|| {
                let probe = media::probe()?;
                if !probe.live_l1_available() {
                    return Err(ApiError::new(409, "cast_prepare_failed", "l1_unavailable"));
                }
                let kinds = probe.composite_kinds();
                #[cfg(test)]
                let kinds = if TEST_NO_ENCODER.load(Ordering::Acquire) {
                    0
                } else {
                    kinds
                };
                // Exercise the registered-but-unusable H.264 path against
                // the real software companion on the Linux receiver fixture.
                #[cfg(all(test, target_os = "linux"))]
                let kinds =
                    if std::env::var_os("BILIKARA_TEST_CAST_SHOW_H264_UNAVAILABLE").is_some() {
                        kinds | composite::KIND_H264
                    } else {
                        kinds
                    };
                let known = shared.kept().plan.clone();
                let _call = shared.session.pulse.enter();
                let plan = match known {
                    Some(plan) => plan,
                    None => {
                        let stop = stream.cancellation();
                        plan_at(kinds, cast_compositor::installed(), quality)
                            .and_then(|plan| {
                                let probe = |plan: &Plan| {
                                    h264_usable(&shared.session, |nv12| {
                                        probe_transcode(&probe, plan, stop, nv12)
                                    })
                                };
                                confirm_plan(plan, kinds, permits_mpeg2, quality, stop, probe)
                            })
                            .map_err(|reason| ApiError::new(409, "cast_prepare_failed", reason))?
                    }
                };
                shared.kept().plan = Some(plan.clone());
                // The songs are H.264, and so must be what joins them.
                let mpeg2 = matches!(plan.video, Video::Transcode(TranscodeCodec::Mpeg2));
                if mpeg2 && passes.is_some_and(|p| !p.notices) {
                    let reason = "composite_unavailable";
                    return Err(ApiError::new(409, "cast_prepare_failed", reason));
                }
                let passes = passes.filter(|_| !mpeg2);
                if passes.is_some() {
                    shared.session.each_segment_stands_alone();
                } else if plan.fps != FPS {
                    // A slower song or a screen may have started the stream.
                    shared.session.expect_level(FAST_LEVEL);
                }
                Ok((probe, plan, passes))
            })();
            let (probe, plan, passes) = match prepared {
                Ok(prepared) => prepared,
                Err(e) => {
                    let _ = ready.send(Err(e));
                    stream.cancel();
                    return Ok(());
                }
            };
            shared
                .session
                .recorder
                .planned(plan.encoder(), plan.fallback);
            if matches!(plan.video, Video::Transcode(TranscodeCodec::H264)) {
                let level = shared.session.place().level;
                shared.session.recorder.begins_at(level);
            }
            let preflight = diagnostics::MediaPreflight {
                video_codec: Some(match plan.video {
                    Video::Transcode(TranscodeCodec::Mpeg2) => diagnostics::Codec::Mpeg2,
                    _ => diagnostics::Codec::H264,
                }),
                width: Some(plan.width),
                height: Some(plan.height),
                fps_milli: Some(plan.fps.0 * 1000 / plan.fps.1),
                video_bitrate_bps: Some(u64::from(plan.bit_rate)),
                ..Default::default()
            };
            if ready
                .send(Ok((plan.encoder(), plan.fallback, preflight)))
                .is_err()
            {
                stream.cancel();
                return Ok(());
            }
            let link = Link::open(
                context.clone(),
                identity,
                shared.clone(),
                stream.clone(),
                cancel,
            )?;
            Generator {
                context,
                identity,
                link,
                probe,
                screen: (plan.width, plan.height),
                plan,
                passes,
                view: None,
                hub,
                shared,
                stream,
                producer: Some(producer),
                offset_us: 0,
                pcr: Default::default(),
                seen: before,
                announce: false,
                announced: None,
            }
            .run()
        })
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let encoder = tokio::select! {
        _ = cancel.cancelled() => Err(ApiError::new(409, "cancelled", "Cast cancelled")),
        result = tokio::time::timeout_at(deadline, planned) => result
            .ok()
            .and_then(Result::ok)
            .unwrap_or_else(|| Err(ApiError::new(
                409, "cast_prepare_failed", "Composited start unavailable"
            ))),
    };
    let mut show = Show {
        stream,
        shared,
        encoder: "",
        preflight: Default::default(),
        fallback: None,
        task: Some(task),
    };
    match encoder {
        Ok((encoder, fallback, preflight)) => {
            show.preflight = preflight;
            show.encoder = encoder;
            show.fallback = fallback;
        }
        Err(e) => {
            show.stop().await;
            return Err(e);
        }
    }
    // Starting the muxer is not evidence that the encoder emitted a frame.
    while show.stream.snapshot().keyframes == 0 {
        if cancel.is_cancelled() || tokio::time::Instant::now() >= deadline {
            let timed_out = !cancel.is_cancelled();
            show.stop().await;
            return Err(ApiError::new(
                409,
                "cast_prepare_failed",
                if timed_out {
                    "composite_timeout"
                } else {
                    "Composited start unavailable"
                },
            ));
        }
        if let Err(error) = show.check().await {
            show.stop().await;
            return Err(error);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    show.shared.session.recorder.first_keyframe();
    Ok(show)
}

// ---- generator ----------------------------------------------------------

/// Where the program stands between segments. `program` is the Host's program
/// lifetime: a new audio track continues it under a new playback generation,
/// everything else that starts or restarts a song replaces it.
#[derive(Clone, Debug, PartialEq)]
enum Machine {
    /// Show `item` of `program` from `position_us` (paused: held).
    Program {
        program: u64,
        item: String,
        position_us: i64,
        /// Pipeline failures since this program last produced output.
        retries: u32,
    },
    /// An inter-song card. Natural EOS advances when the card ends. Manual
    /// Next has already promoted a song through the queue authority.
    Transition {
        program: u64,
        until_us: i64,
        advance: bool,
        behind: Behind,
    },
    /// `program` failed; advance at `until_us`.
    Failed { program: u64, until_us: i64 },
    /// The advance after `program` is being saved, which a slow disk can make
    /// longer than the time there is. The next song starts once it is on the
    /// disk; until then its up-next screen stands at zero, or its first
    /// picture if it was not `announced`.
    Promoting {
        program: u64,
        announced: bool,
        behind: Behind,
    },
}
/// What stands behind an inter-song card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Behind {
    /// There is no next song or it is not cached: the countdown waits, as on
    /// the page, and the picture says why.
    Waiting,
    /// The first picture of the next song.
    Still,
    /// That picture cannot be had.
    Black,
}

/// One segment to generate.
struct Segment {
    source: CompositeSource,
    item: Option<PlaylistItem>,
    /// Source position (Play/Hold) where it starts.
    start_us: i64,
    /// The song whose first picture stands behind a card.
    behind: Option<PlaylistItem>,
    /// The song that follows a card: where songs keep their own size, the
    /// screens before one have it already.
    leads_to: Option<PlaylistItem>,
    card: Option<Card>,
    /// It stands for the song after the current one.
    upcoming: bool,
    /// Session time at which a card ends by itself.
    until_us: Option<i64>,
    /// Re-decide when this observable state changes.
    watch: Watch,
    version: u64,
    /// What a card without an end of its own stands in for.
    awaits: Option<Awaits>,
}
#[derive(Clone, Copy)]
enum Awaits {
    /// The Host may have revoked the song's files since the copy was taken:
    /// nothing is opened before there is a new one.
    Copy,
    /// The advance after this program.
    Advance(u64),
}

/// Cheap AppState facts a running segment compares against: the program
/// and whether its cache is ready.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Watch {
    program: u64,
    item: Option<(String, bool)>,
    /// The song after it, for a card that may be about to announce it.
    next: Option<(String, bool)>,
}
fn watch_of(host: &host::View, card: bool) -> Watch {
    let state = |item: &PlaylistItem| {
        let ready = item.cache_status == "ready";
        (item.item_incarnation_id.clone(), ready)
    };
    Watch {
        program: host.program,
        item: host.current.as_ref().map(state),
        next: (host.queue.upcoming.first()).filter(|_| card).map(state),
    }
}
/// The screen while the current song cannot play yet, or while there is none.
fn waiting_card(host: &host::View) -> Card {
    status_or_empty(host.current.as_ref(), host)
}
fn status_or_empty(item: Option<&PlaylistItem>, host: &host::View) -> Card {
    item.map_or_else(
        || Card::Empty {
            address: host.address.clone(),
        },
        status_card,
    )
}
fn status_card(item: &PlaylistItem) -> Card {
    Card::Status {
        item: match item.item_incarnation_id.as_str() {
            "" => item.id.clone(),
            incarnation => incarnation.to_owned(),
        },
        title: item_title(item),
        cache: match item.cache_status.as_str() {
            "downloading" => Cache::Loading,
            "failed" => Cache::Failed,
            _ => Cache::Pending,
        },
        detail: None,
        percent: cache_percent(item),
    }
}
/// Caches go on while a card stands. The songs it announces stay the same, as
/// on the page; `upcoming` says that it stands for the song after the current.
fn card_now(card: &Card, upcoming: bool, host: &host::View) -> Card {
    let queue = &host.queue.upcoming;
    match card {
        Card::Status { .. } if upcoming => status_or_empty(queue.first(), host),
        Card::Status { .. } | Card::Empty { .. } if !upcoming => waiting_card(host),
        Card::Next { .. } => {
            let mut card = card.clone();
            if let Card::Next { next, later, .. } = &mut card {
                for song in std::iter::once(next).chain(later) {
                    let mut items = host.current.iter().chain(queue);
                    if let Some(item) = items.find(|i| i.item_incarnation_id == song.item) {
                        song.cache = song_of(item).cache;
                    }
                }
            }
            card
        }
        card => card.clone(),
    }
}
/// `cacheProgressPercentForItem` of the page.
fn cache_percent(item: &PlaylistItem) -> Option<u32> {
    if item.cache_status != "downloading" {
        return None;
    }
    let (now, all) = (
        item.cache_download_current_bytes as f64,
        item.cache_download_total_bytes as f64,
    );
    let percent = match all > 0. {
        true => now / all * 100.,
        false => Some(item.cache_progress).filter(|p| *p > 0. && *p < 100.)?,
    };
    Some(percent.round().clamp(0., 99.) as u32)
}

enum Outcome {
    /// The source ended.
    Ended,
    /// Stopped for a new decision; the last source microsecond generated.
    Retarget(Option<i64>),
    /// The track set must be reopened, at the last microsecond generated.
    Reopen(Option<i64>),
    Cancelled,
    /// Why, and the last source microsecond generated before it.
    Failed(SegmentFailure, Option<i64>),
    /// It needs the graphics device, and the App is not on the screen.
    OffScreen,
}

/// The reason with which a show then gives way to pure media, until the first
/// song that begins with the App on the screen again.
pub(super) const OFF_SCREEN: &str = "composite_off_screen";

/// A failed segment: the media, or the pipeline that should show it.
#[derive(Debug)]
struct SegmentFailure {
    failure: Failure,
    error: ApiError,
    /// The next attempt has another part in place of the one that failed.
    replaced: bool,
}
impl SegmentFailure {
    fn new(failure: Failure, error: ApiError) -> Self {
        Self {
            failure,
            error,
            replaced: false,
        }
    }
    /// The song's files or state cannot be used.
    fn source(error: ApiError) -> Self {
        Self::new(
            Failure::new(
                FailureKind::Source,
                CodecSide::Pipeline,
                error.message.clone(),
            ),
            error,
        )
    }
    /// The producer broke without naming a component.
    fn backend(error: ApiError) -> Self {
        Self::new(
            Failure::new(
                FailureKind::Backend,
                CodecSide::Pipeline,
                error.message.clone(),
            ),
            error,
        )
    }
    /// A typed pipeline failure; its reason explains a refused picture.
    fn pipeline(failure: Failure) -> Self {
        let message = failure
            .kind
            .refusal()
            .unwrap_or("Cannot generate composited media");
        Self::new(failure, ApiError::new(409, "cast_prepare_failed", message))
    }
}

/// What the run loop does after a segment.
#[derive(Debug)]
enum Step {
    Continue,
    /// The song ended naturally: record it, then show the countdown.
    Finish(u64),
    /// Move the queue past this program. It is checked with the queue
    /// authority's generation, so a stale program never advances twice.
    Advance(u64),
    Stop(ApiError),
    Cancelled,
}

/// The facts of a finished segment that decide the next step.
struct Finished {
    source: CompositeSource,
    /// It showed the program itself, moving or held.
    song: bool,
    until_us: Option<i64>,
    /// Session microseconds after the segment.
    offset_us: i64,
}

/// Program transitions and failure accounting after a segment.
///
/// Only program media clears the count of consecutive failures: a song or
/// pause that ended or generated output. A failed song's card reaching its
/// time does not, so failed songs separated by their cards still stop the
/// show at `MAX_FAILURES`.
///
/// A song that cannot be decoded is passed over at once. A broken pipeline
/// says nothing about the song: the same program continues where it stopped,
/// and is passed over only when it fails again before it played for
/// `RECOVERED_US`. A failure whose part has just been replaced
/// (`composite_ladder`) counts for neither: the new arrangement has not failed
/// yet, and an output has only so many of them.
fn conclude(
    machine: &mut Option<Machine>,
    failures: &mut u32,
    finished: Finished,
    outcome: Outcome,
    advance_delay_seconds: impl FnOnce() -> i64,
) -> (Step, Option<(Failure, &'static str)>) {
    let program = finished.song;
    let mut progress = |machine: &mut Option<Machine>, position: Option<i64>| {
        if program && position.is_some() {
            *failures = 0;
            if let Some(Machine::Program { retries, .. }) = machine {
                *retries = 0;
            }
        }
        if finished.source == CompositeSource::Play
            && let (Some(position), Some(Machine::Program { position_us, .. })) =
                (position, machine.as_mut())
        {
            *position_us = position;
        }
    };
    let step = match outcome {
        Outcome::Cancelled => Step::Cancelled,
        Outcome::OffScreen => Step::Stop(ApiError::new(409, "cast_prepare_failed", OFF_SCREEN)),
        Outcome::Ended => {
            if program {
                *failures = 0;
            }
            match (finished.source, machine.as_ref()) {
                (CompositeSource::Play, Some(Machine::Program { program, .. })) => {
                    let program = *program;
                    let delay_seconds = advance_delay_seconds().max(0);
                    if delay_seconds == 0 {
                        *machine = None;
                        Step::Advance(program)
                    } else {
                        *machine = Some(Machine::Transition {
                            program,
                            until_us: finished.offset_us + delay_seconds * 1_000_000,
                            advance: true,
                            behind: Behind::Waiting,
                        });
                        Step::Finish(program)
                    }
                }
                // A card reached its time: move to the next song.
                (
                    _,
                    Some(
                        Machine::Transition {
                            program,
                            advance: true,
                            ..
                        }
                        | Machine::Failed { program, .. },
                    ),
                ) if !finished.song && finished.until_us.is_some() => {
                    let program = *program;
                    *machine = None;
                    Step::Advance(program)
                }
                (_, Some(Machine::Transition { advance: false, .. }))
                    if !finished.song && finished.until_us.is_some() =>
                {
                    *machine = None;
                    Step::Continue
                }
                _ => Step::Continue,
            }
        }
        Outcome::Retarget(position) => {
            progress(machine, position);
            Step::Continue
        }
        Outcome::Reopen(position) => {
            progress(machine, position);
            if position.is_none() {
                // Reopening that never plays anything must not spin.
                *failures += 1;
                if *failures >= MAX_FAILURES {
                    return (
                        Step::Stop(ApiError::new(
                            409,
                            "cast_prepare_failed",
                            "Composited tracks unavailable",
                        )),
                        None,
                    );
                }
            }
            Step::Continue
        }
        Outcome::Failed(
            SegmentFailure {
                failure,
                error,
                replaced,
            },
            position,
        ) => {
            // The song gets its own chance; its card stands on black.
            if let Some(Machine::Transition { behind, .. } | Machine::Promoting { behind, .. }) =
                machine.as_mut()
                && *behind == Behind::Still
            {
                *behind = Behind::Black;
                return (Step::Continue, Some((failure, "retry")));
            }
            if finished.source == CompositeSource::Play
                && let Some(Machine::Program {
                    position_us,
                    retries,
                    ..
                }) = machine.as_mut()
                && position.is_some_and(|end| end - *position_us >= RECOVERED_US)
            {
                *failures = 0;
                *retries = 0;
            }
            *failures += u32::from(!replaced);
            // Starting over does not make a device faster.
            if *failures >= MAX_FAILURES || failure.kind == FailureKind::Overloaded {
                return (Step::Stop(error), Some((failure, "stop")));
            }
            let mut action = "retry";
            if let Some(Machine::Program {
                program,
                position_us,
                retries,
                ..
            }) = machine.as_mut()
            {
                if finished.source == CompositeSource::Play
                    && let Some(position) = position
                {
                    *position_us = position;
                }
                let given_up = !replaced && *retries >= MAX_PROGRAM_RETRIES;
                if (failure.kind == FailureKind::Source || given_up) && finished.song {
                    action = "skip";
                    *machine = Some(Machine::Failed {
                        program: *program,
                        until_us: finished.offset_us + FAILED_CARD_US,
                    });
                } else {
                    *retries += u32::from(!replaced);
                }
            }
            return (Step::Continue, Some((failure, action)));
        }
    };
    (step, None)
}

fn source_name(source: CompositeSource) -> &'static str {
    match source {
        CompositeSource::Play => "play",
        CompositeSource::Hold => "hold",
        CompositeSource::Blank => "blank",
    }
}

/// The companion's own transcoder, reported like a platform pipeline.
struct TranscodeRecorder<'a> {
    session: &'a Session,
    opened: Instant,
    source: CompositeSource,
    fps_milli: u32,
    /// Its last counters and fault, read after the call returned.
    last: std::cell::RefCell<TranscodeFacts>,
    first_us: std::cell::Cell<[Option<u64>; 2]>,
    /// The failure that ended the segment already has its replacement.
    replaced: std::cell::Cell<bool>,
}
impl TranscodeRecorder<'_> {
    fn failure(&self) -> Option<Failure> {
        let facts = self.last.borrow();
        let (kind, side) = match facts.fault {
            TranscodeFault::None => return None,
            TranscodeFault::Source => (FailureKind::Source, CodecSide::Decoder),
            TranscodeFault::Encoder => (FailureKind::Initialization, CodecSide::Encoder),
            TranscodeFault::Timeout => (FailureKind::Stalled, CodecSide::Encoder),
            TranscodeFault::Parameters => (FailureKind::IncompatibleParameters, CodecSide::Encoder),
            TranscodeFault::Device => (FailureKind::GpuContextLost, CodecSide::Pipeline),
            TranscodeFault::Resources => (FailureKind::Resources, CodecSide::Pipeline),
            TranscodeFault::Decoder => (FailureKind::Initialization, CodecSide::Decoder),
            TranscodeFault::Texture => (FailureKind::Initialization, CodecSide::Encoder),
            TranscodeFault::Unavailable | TranscodeFault::DeviceTimeout => {
                (FailureKind::GpuContextLost, CodecSide::Pipeline)
            }
        };
        let mut failure = Failure::new(kind, side, "companion transcode");
        if side == CodecSide::Encoder {
            failure.component = Some(facts.encoder.name().to_owned());
        }
        Some(failure)
    }
    /// What the ladder has to replace; `None` when the video is at fault or
    /// nothing named a part.
    fn cause(&self) -> Option<Cause> {
        let facts = self.last.borrow();
        Some(match facts.fault {
            TranscodeFault::None | TranscodeFault::Source => return None,
            TranscodeFault::Encoder if facts.level.is_none() => Cause::EncoderRefused,
            TranscodeFault::Encoder => Cause::EncoderFailed,
            TranscodeFault::Timeout => Cause::EncoderStalled,
            TranscodeFault::Parameters => Cause::Parameters,
            TranscodeFault::Device => Cause::DeviceLost,
            TranscodeFault::Resources => Cause::Resources,
            TranscodeFault::Decoder => Cause::Decoder,
            TranscodeFault::Texture => Cause::Texture,
            TranscodeFault::Unavailable => Cause::Unavailable,
            TranscodeFault::DeviceTimeout => Cause::DeviceTimeout,
        })
    }
}
impl TranscodeObserver for TranscodeRecorder<'_> {
    fn timing(&self) -> bool {
        self.session.recorder.timing()
    }
    fn stage(&self, stage: u32, startup: bool, us: u32) {
        let Some(stage) = telemetry::Stage::from_wire(stage) else {
            return;
        };
        let mut first = self.first_us.get();
        let slot = match stage {
            telemetry::Stage::Decode => Some(0),
            telemetry::Stage::Encode => Some(1),
            _ => None,
        };
        if let Some(slot) = slot
            && first[slot].is_none()
        {
            first[slot] = Some(self.opened.elapsed().as_micros() as u64);
            self.first_us.set(first);
        }
        self.session
            .recorder
            .sample(telemetry::Sample { stage, startup, us });
    }
    fn facts(&self, facts: TranscodeFacts) {
        let play = self.source == CompositeSource::Play;
        let [decoded, encoded] = self.first_us.get();
        self.session.recorder.absorb(
            telemetry::StreamFacts {
                counters: telemetry::Counters {
                    frames: facts.frames,
                    repeated: facts.repeated,
                    held: if play { 0 } else { facts.frames },
                    planned_drops: facts.planned_drops,
                    unexpected_drops: facts.unexpected_drops,
                    encoder_queue_max: u64::from(facts.queue_max),
                    overlay_updates: facts.overlays,
                    overlay_pixels: facts.converted_pixels,
                    blended_pixels: Some(facts.blended_pixels),
                    // The overlay's own copy is counted where it is made.
                    copies: facts.copies,
                },
                marks: telemetry::Marks {
                    configured_us: None,
                    first_decoded_us: decoded,
                    // One pass: a packet out proves the composed picture.
                    first_composited_us: encoded,
                },
                input: facts.input.clone().map(|frame| Track {
                    frame,
                    fps_milli: (facts.source_fps_milli > 0).then_some(facts.source_fps_milli),
                }),
                output: facts.output.clone().map(|frame| Track {
                    frame,
                    fps_milli: Some(self.fps_milli),
                }),
                level: facts.level.filter(|_| play),
                gpu_api: facts.gpu_api,
                gpu_adapter: facts.gpu_adapter,
                decoder: (!facts.decoder.is_empty())
                    .then(|| transcode_decoder(&facts.decoder, facts.level)),
                ..Default::default()
            },
            self.opened,
            "call",
        );
        *self.last.borrow_mut() = facts;
    }
    fn retry(&self, delivered: bool) -> Option<Retry> {
        self.session.pulse.beat();
        // Pauses, cards and MPEG-2 have no parts to replace.
        let (encoder, lacks, adapter, other_adapter) = {
            let facts = self.last.borrow();
            let other = facts.other_adapter;
            (facts.encoder, facts.gpu_lacks, facts.gpu_adapter, other)
        };
        if self.source != CompositeSource::Play || encoder == Encoder::Mpeg2 {
            return None;
        }
        let now = Situation {
            published: delivered || self.session.signature().is_some(),
            hurried: !delivered && self.opened.elapsed() > LEVEL_TRIALS,
            // Nothing measures it yet.
            compose_pays: false,
            other_adapter,
            proved: false, // the session knows
        };
        let place = self.session.step_down(self.cause()?, lacks, adapter, now)?;
        if delivered {
            self.replaced.set(true);
            return None;
        }
        self.first_us.set([None; 2]);
        self.session.recorder.segment_finished(0);
        Some(Retry {
            place,
            generation: self.session.recorder.begin_segment(),
        })
    }
}

/// The decoder a transcode really used: libavcodec's own, or the platform's
/// behind it where the pictures arrived as textures. libavcodec asks both
/// platforms for hardware there and accepts nothing else.
fn transcode_decoder(name: &str, level: Option<Level>) -> telemetry::Component {
    let software = telemetry::Component::software_library(name);
    if !level.is_some_and(Level::decodes_in_hardware) {
        return software;
    }
    telemetry::Component {
        acceleration: "hardware",
        evidence: "required_by_library",
        vendor: None,
        ..software
    }
}

/// The encoder a transcode really used. Media Foundation's hardware mode only
/// lists transforms the system registered as hardware, and on a Mac
/// libavcodec requires a hardware session; iOS offers no such statement.
fn transcode_component(encoder: Encoder) -> telemetry::Component {
    let (acceleration, evidence) = match encoder {
        Encoder::Mpeg2 => ("software", "library"),
        Encoder::MediaFoundationHardware => ("hardware", "platform_flag"),
        Encoder::MediaFoundationSoftware => ("unknown", "software_mode_requested"),
        Encoder::VideoToolbox if cfg!(target_os = "macos") => ("hardware", "required_by_library"),
        _ => ("unknown", "none"),
    };
    telemetry::Component {
        name: encoder.name().to_owned(),
        acceleration,
        evidence,
        vendor: None,
    }
}

/// What composes parts of a song: the same that makes the screens.
#[derive(Clone, Copy)]
struct Workshop<'a> {
    probe: &'a LibavMetadataProbe,
    plan: &'a Plan,
    shared: &'a Shared,
    context: &'a HostContext,
}
impl<'a> Workshop<'a> {
    /// Composes parts of `video`, with whatever makes the screens.
    fn composer(
        self,
        video: &'a std::path::Path,
        (width, height): (u32, u32),
        view: &'a overlay::View,
        transcode: &'a TranscodeRecorder<'a>,
        stop: &'a AtomicBool,
    ) -> Compose<'a> {
        let (session, bit_rate, fps) = (&self.shared.session, self.plan.bit_rate, self.plan.fps);
        // The song then goes on composed, and there the show ends.
        let on_screen = move || match self.context.network.lifecycle.away() {
            true => Err(ProbeError::BackendFailure(OFF_SCREEN.into())),
            false => Ok(()),
        };
        let codec = match &self.plan.video {
            Video::External(compositor) => {
                return Box::new(move |start_us, end_us| {
                    on_screen()?;
                    let request = cast_compositor::Request {
                        video: Some(video.to_owned()),
                        source: cast_compositor::Source::Play,
                        start_us,
                        end_us,
                        width,
                        height,
                        fps,
                        bit_rate,
                        generation: session.recorder.begin_segment(),
                    };
                    let stream = compositor
                        .open(&request, session)
                        .map_err(|failure| ProbeError::BackendFailure(failure.to_string()))?;
                    let (generation, observed) = (0, Instant::now());
                    Ok(Box::new(PlatformPart {
                        stream,
                        view,
                        stop,
                        generation,
                        observed,
                    }))
                });
            }
            Video::Transcode(codec) => *codec,
        };
        Box::new(move |start_us, end_us| {
            on_screen()?;
            let mut place = session.place();
            let mut generation = session.recorder.begin_segment();
            // Bounded by the ladder: every retry goes a level down.
            loop {
                composite::OverlaySource::begin(view, false);
                let composed = Composed {
                    codec,
                    width,
                    height,
                    fps,
                    bit_rate,
                    start_us,
                    end_us,
                    overlay: view,
                    options: TranscodeOptions {
                        encoder: self.shared.transcoder.get().copied(),
                        sps: 0,
                        stall_ms: ENCODER_STALL_MS,
                        generation,
                        nv12: session.nv12(),
                        place,
                        observer: Some(transcode),
                    },
                };
                let (error, facts) = match self.probe.composed_video(video, stop, composed) {
                    Ok(video) => return Ok(Box::new(CompanionPart { video, transcode })),
                    Err(failed) => failed,
                };
                transcode.facts(*facts);
                let Some(retry) = transcode.retry(false) else {
                    return Err(error);
                };
                (place, generation) = (retry.place, retry.generation);
            }
        })
    }
}

/// A part of a song composed by the companion.
struct CompanionPart<'a> {
    video: ComposedVideo<'a>,
    transcode: &'a TranscodeRecorder<'a>,
}
impl Composer for CompanionPart<'_> {
    fn next(&mut self, until_us: i64) -> Result<Option<EncodedUnit>, ProbeError> {
        self.video.next_unit(until_us)
    }
}
impl Drop for CompanionPart<'_> {
    fn drop(&mut self) {
        self.transcode.facts(self.video.facts());
        self.transcode.session.recorder.segment_finished(0);
    }
}
/// The same by the platform's own pipeline.
struct PlatformPart<'a> {
    stream: Box<dyn cast_compositor::Stream>,
    view: &'a overlay::View,
    stop: &'a AtomicBool,
    /// Of the overlay the stream has.
    generation: u64,
    observed: Instant,
}
impl Composer for PlatformPart<'_> {
    fn next(&mut self, _: i64) -> Result<Option<EncodedUnit>, ProbeError> {
        self.generation = (self.view)
            .publish(self.stream.as_mut(), self.generation)
            .map_err(ProbeError::BackendFailure)?;
        let unit = self.stream.next(self.stop).map_err(|failure| {
            if self.stop.load(Ordering::Acquire) {
                ProbeError::Cancelled
            } else {
                ProbeError::BackendFailure(failure.to_string())
            }
        })?;
        if unit.is_none() || self.observed.elapsed() >= Duration::from_millis(500) {
            self.observed = Instant::now();
            self.stream.observe();
        }
        Ok(unit.map(|u| EncodedUnit {
            data: u.data,
            key: u.key,
            pts_us: u.pts_us,
            dts_us: u.dts_us,
        }))
    }
}

struct Generator {
    context: Arc<HostContext>,
    identity: (u64, u64),
    link: Link,
    probe: LibavMetadataProbe,
    plan: Plan,
    /// Songs go out undecoded.
    passes: Option<Passes>,
    /// The present size of the screens made here.
    screen: (u32, u32),
    view: Option<Arc<overlay::View>>,
    hub: Arc<overlay::Hub>,
    shared: Arc<Shared>,
    stream: Arc<LiveStream>,
    producer: Option<LiveProducer>,
    /// Session microseconds where the next segment starts.
    offset_us: i64,
    pcr: splice::StreamClock,
    /// The Host's current song at the last decision: id and incarnation.
    seen: Option<(String, String)>,
    /// It is new, and gets the up-next screen once it is cached.
    announce: bool,
    /// The program whose own advance follows an up-next screen: the song it
    /// promotes has had its announcement.
    announced: Option<u64>,
}

fn identity_of(item: Option<&PlaylistItem>) -> (String, String) {
    item.map(|item| (item.id.clone(), item.item_incarnation_id.clone()))
        .unwrap_or_default()
}

/// Where the Host is now.
pub(super) fn on_now(app: &crate::app_state::AppState) -> Result<On, ApiError> {
    let input = app.current_program()?;
    Ok(On {
        program: input.program_epoch,
        song: identity_of(input.current_item.as_ref()),
        waits: (input.current_item.as_ref()).is_some_and(|item| item.cache_status != "ready"),
    })
}

/// The queue authority's current generation of `program`.
fn generation_of(app: &crate::app_state::AppState, program: u64) -> Result<u64, ApiError> {
    let input = app.current_program()?;
    if input.program_epoch != program {
        return Err(ApiError::new(
            409,
            "playback_generation_mismatch",
            "Playback changed",
        ));
    }
    Ok(input.playback_generation)
}

fn neutral_control() -> Control {
    Control {
        offset_ms: 0,
        key_shift: 0,
        volume_percent: 100,
        muted: false,
        track: 0,
        mode: OffsetMode::Splice,
    }
}

fn item_title(item: &PlaylistItem) -> String {
    if item.display_title.is_empty() {
        item.title.clone()
    } else {
        item.display_title.clone()
    }
}

/// The song of a part keeps the song's own title, as the page shows it.
fn song_title(item: &PlaylistItem) -> String {
    let title = item_title(item);
    let mut song = title.trim();
    for part in std::iter::once(&item.part_title).chain(&item.selected_parts) {
        let part = part.trim();
        if let Some(rest) = song.strip_suffix(part).filter(|_| !part.is_empty()) {
            let rest = rest.trim_end();
            song = rest
                .strip_suffix(['-', '–', '—', '·', '|', '/'])
                .unwrap_or(rest)
                .trim_end();
        }
    }
    if song.is_empty() { title } else { song.into() }
}

/// The length of the page an item plays; 0 when unknown.
fn song_seconds(item: &PlaylistItem) -> u32 {
    if item.media_source.is_local() {
        let seconds = item.duration_ms.unwrap_or(0).div_ceil(1000);
        return u32::try_from(seconds).unwrap_or_default();
    }
    let page = [item.page, item.video_page]
        .into_iter()
        .chain(item.selected_pages.first().copied())
        .find(|page| *page > 0)
        .unwrap_or_default();
    let of = |pages: &[i64], durations: &[i64]| {
        let index = pages.iter().position(|p| *p == page).unwrap_or(0);
        durations.get(index).copied().filter(|d| *d > 0)
    };
    of(&item.selected_pages, &item.selected_durations)
        .or_else(|| of(&item.available_pages, &item.available_durations))
        .and_then(|d| u32::try_from(d).ok())
        .unwrap_or_default()
}

fn song_of(item: &PlaylistItem) -> Song {
    Song {
        item: item.item_incarnation_id.clone(),
        title: song_title(item),
        requester: item.requester_name.clone(),
        seconds: song_seconds(item),
        cache: match item.cache_status.as_str() {
            "ready" => Cache::Ready,
            "failed" => Cache::Failed,
            _ => Cache::Pending,
        },
    }
}

/// What was announced for `program`. Something older is dropped; what is meant
/// for a program the copy does not show yet stays for the next copy.
fn for_program<T>(waiting: &mut Option<(u64, T)>, program: u64) -> Option<T> {
    match waiting {
        Some((of, _)) if *of <= program => waiting
            .take()
            .filter(|(of, _)| *of == program)
            .map(|(_, value)| value),
        _ => None,
    }
}

/// `later` are the songs after `next`, and `songs` counts all of them.
fn next_card(
    next: &PlaylistItem,
    later: &[PlaylistItem],
    songs: usize,
    delay_seconds: i32,
) -> Card {
    Card::Next {
        next: song_of(next),
        total_seconds: u32::try_from(delay_seconds).unwrap_or(0),
        later: later.iter().take(LISTED).map(song_of).collect(),
        songs,
    }
}

/// The companion outputs the source rate, halved until it is at most `most`.
/// A container's packet count is only close to it.
fn picture_us(packets: u64, duration_us: i64, most: (u32, u32)) -> u32 {
    let shortest = 1_000_000 * u64::from(most.1) / u64::from(most.0);
    let duration = u64::try_from(duration_us).unwrap_or(0);
    let mut us = duration.checked_div(packets).unwrap_or(0);
    if !(1_000_000 / 240..=1_000_000).contains(&us) {
        return shortest as u32;
    }
    while us < shortest * 97 / 100 {
        us *= 2;
    }
    us as u32
}

impl Generator {
    fn cancelled(&self) -> bool {
        self.link.cancelled()
    }

    /// What draws the screens at their present size.
    fn view(&mut self) -> Arc<overlay::View> {
        let (width, height) = self.screen;
        if let Some(view) = self.view.as_ref().filter(|v| v.size() == self.screen) {
            return view.clone();
        }
        let assets = self.context.assets.clone();
        let view = overlay::View::new(self.hub.clone(), assets, width, height)
            .observed_by(self.shared.session.clone())
            .animated();
        self.view.insert(Arc::new(view)).clone()
    }

    /// Screens before, over and after a song that keeps its own size have it
    /// too, so that a receiver sees one change between two songs at most.
    fn fit_screen(&mut self, segment: &Segment, host: &host::View) {
        let song = segment.item.as_ref().or(segment.leads_to.as_ref());
        let screens = self.passes.map_or(Screens::Fixed, |p| p.screens);
        let Some(item) = song.filter(|_| screens != Screens::Fixed) else {
            return;
        };
        let known = {
            let kept = self.shared.kept();
            let mut sizes = kept.sizes.iter();
            sizes
                .find(|(id, _)| *id == item.item_incarnation_id)
                .map(|(_, size)| *size)
        };
        let size = known.or_else(|| {
            let leases = host.leases_of(item).ok()?;
            let input = media::leased_inputs(&self.context, item, leases, false).ok()?;
            let stop = self.stream.cancellation();
            let metadata = self.probe.probe_metadata(&input.video, stop).ok()?;
            let mut sizes = metadata
                .streams
                .iter()
                .filter_map(|s| s.width_px.zip(s.height_px));
            let size = sizes.next()?;
            let mut kept = self.shared.kept();
            if kept.sizes.len() >= 8 {
                kept.sizes.pop_front();
            }
            kept.sizes
                .push_back((item.item_incarnation_id.clone(), size));
            Some(size)
        });
        if let Some(size) = size {
            self.screen = screen_size(screens, size, (self.plan.width, self.plan.height));
        }
    }

    fn run(mut self) -> Result<(), ApiError> {
        overlay::prewarm(self.context.assets.clone());
        self.view();
        let mut machine: Option<Machine> = None;
        let mut failures = 0;
        let result = loop {
            if self.cancelled() {
                break Ok(());
            }
            // A transition that could not be saved ends the show: the Host
            // and the receiver would disagree about the song from here on.
            if let Some(error) = self.link.failure() {
                break Err(error);
            }
            self.link.refresh();
            let segment = self.decide(&self.link.view(), &mut machine);
            let outcome = match self.segment(&segment) {
                // What broke while the system refuses the device says nothing about it.
                Outcome::Failed(broken, _)
                    if self.context.network.lifecycle.away()
                        && broken.failure.kind != FailureKind::Source =>
                {
                    Outcome::OffScreen
                }
                outcome => outcome,
            };
            if matches!(outcome, Outcome::OffScreen) {
                self.leave_screens(&segment, machine.as_ref());
                break Err(ApiError::new(409, "cast_prepare_failed", OFF_SCREEN));
            }
            if matches!(outcome, Outcome::Reopen(_)) {
                // An older copy would open the former pair again, and again.
                self.link.reread(TRACK_WAIT);
            }
            if let Outcome::Failed(SegmentFailure { error, .. }, _) = &outcome
                && segment.item.is_some()
                && error.code == media::UNSUPPORTED_CODEC
            {
                *self
                    .shared
                    .unsupported_song
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(media::UNSUPPORTED_CODEC);
            }
            let announced = match machine {
                Some(Machine::Transition { behind, .. }) => {
                    Some(behind).filter(|behind| *behind != Behind::Waiting)
                }
                _ => None,
            };
            let (step, failed) = conclude(
                &mut machine,
                &mut failures,
                Finished {
                    source: segment.source,
                    song: segment.item.is_some(),
                    until_us: segment.until_us,
                    offset_us: self.offset_us,
                },
                outcome,
                || i64::from(self.link.view().queue.advance_delay_seconds),
            );
            if let Some((failure, action)) = failed {
                eprintln!("[cast] composited segment failed, {action}: {failure}");
                self.shared
                    .session
                    .recorder
                    .failure(&failure, source_name(segment.source), action);
            }
            match step {
                Step::Continue => {}
                Step::Cancelled => break Ok(()),
                Step::Stop(error) => break Err(error),
                // The card is generated while the end is being saved. Its
                // time is on the disk before the next song is promoted: both
                // go through the same thread, in this order.
                Step::Finish(program) => self.link.finished(program),
                Step::Advance(program) => {
                    self.announced = announced.map(|_| program);
                    self.link.advance(program);
                    if !self.link.advanced(program, PROMOTION_WAIT) {
                        machine = Some(Machine::Promoting {
                            program,
                            announced: announced.is_some(),
                            behind: announced.unwrap_or(match self.link.view().next_host_only {
                                true => Behind::Black,
                                false => Behind::Still,
                            }),
                        });
                    }
                }
            }
        };
        // Also what was sent ahead ends with the show's right to send it.
        if self.link.cancelled() {
            self.stream.cancel();
        }
        let success = result.is_ok();
        if let Some(producer) = self.producer.take() {
            let _ = producer.finish(success);
        }
        result
    }

    /// Pure media goes on where the receiver is in the song. When that song has
    /// ended here, the receiver first shows its last seconds, and the queue moves on
    /// without the screens in between.
    fn leave_screens(&self, segment: &Segment, machine: Option<&Machine>) {
        let last = {
            let records = self.shared.records.lock();
            let records = records.unwrap_or_else(|e| e.into_inner());
            records.back().and_then(|record| record.item.clone())
        };
        if last != segment.item.as_ref().map(|item| item.id.clone()) {
            let end = Duration::from_micros(self.offset_us.max(0) as u64);
            while !self.cancelled() && self.context.network.lifecycle.away() {
                if self.stream.clock().0.saturating_sub(self.shared.lag()) >= end {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
        if let Some(
            Machine::Transition {
                program,
                advance: true,
                ..
            }
            | Machine::Failed { program, .. },
        ) = machine
        {
            self.link.advance(*program);
            self.link.advanced(*program, PROMOTION_WAIT);
        }
    }

    /// The next segment from a copy of the Host's state and the program machine.
    fn decide(&mut self, host: &host::View, machine: &mut Option<Machine>) -> Segment {
        // The Host moved on, or the advance changed nothing.
        if let Some(Machine::Promoting { program, .. }) = *machine
            && (program != host.program || self.link.advanced(program, Duration::ZERO))
        {
            *machine = None;
        }
        // It neither plays nor fails here. The worker ends the show once the
        // receiver has shown what came before.
        if host.host_only() {
            *machine = None;
            self.announce = false;
            self.seen = Some(identity_of(host.current.as_ref()));
            self.shared.stand_aside(host.program, self.offset_us);
            return Segment {
                source: CompositeSource::Blank,
                item: None,
                behind: None,
                leads_to: None,
                start_us: 0,
                card: None,
                upcoming: false,
                until_us: None,
                watch: watch_of(host, true),
                version: host.version,
                awaits: None,
            };
        }
        let promoting = matches!(machine, Some(Machine::Promoting { .. }));
        let seek = {
            let mut waiting = self.shared.seek.lock().unwrap_or_else(|e| e.into_inner());
            for_program(&mut waiting, host.program).filter(|_| !promoting)
        };
        let current = host.current.as_ref();
        let queue = &host.queue;
        if let Some(program) = self.announced
            && program != host.program
        {
            self.announced = None;
            if let Some(promoted) = self.link.promoted(program) {
                self.seen = Some(promoted);
            }
        }
        // The page announces every new current song, however it got there,
        // except one that took the place of a deferred song.
        let identity = identity_of(current);
        if let Some((id, incarnation)) = &self.seen
            && *id != identity.0
        {
            let deferred = queue.identities.contains(incarnation);
            self.announce = queue.advance_delay_seconds > 0 && !deferred;
        }
        self.seen = Some(identity);
        self.announce &= current.is_some() && seek.is_none();
        if self.announce && current.as_ref().is_some_and(|c| c.cache_status == "ready") {
            self.announce = false;
            *machine = Some(Machine::Transition {
                program: host.program,
                until_us: self.offset_us,
                advance: false,
                behind: Behind::Waiting,
            });
        }
        // A different program (or a seek) restarts the machine.
        let program_changed = match (machine.as_ref(), current) {
            (Some(Machine::Program { program, item, .. }), Some(c)) => {
                *program != host.program || *item != c.item_incarnation_id
            }
            (
                Some(
                    Machine::Transition { program, .. }
                    | Machine::Failed { program, .. }
                    | Machine::Promoting { program, .. },
                ),
                _,
            ) => *program != host.program,
            _ => true,
        };
        if let Some(c) = current.filter(|c| c.cache_status == "ready")
            && (program_changed || seek.is_some())
        {
            // The first program continues where the Host stood.
            let position = seek.unwrap_or(if machine.is_none() && !self.link.ever_started() {
                host.position
            } else {
                0.0
            });
            *machine = Some(Machine::Program {
                program: host.program,
                item: c.item_incarnation_id.clone(),
                position_us: (position.max(0.0) * 1_000_000.0) as i64,
                retries: 0,
            });
        } else if program_changed
            && matches!(
                machine,
                Some(Machine::Transition { .. } | Machine::Failed { .. })
            )
        {
            // The Host moved on to a song that is not ready: wait for it.
            *machine = None;
        }
        let card = |card: Option<Card>, until_us: Option<i64>| Segment {
            source: CompositeSource::Blank,
            item: None,
            behind: None,
            leads_to: None,
            start_us: 0,
            card,
            upcoming: false,
            until_us,
            watch: watch_of(host, true),
            version: host.version,
            awaits: None,
        };
        let up_next = |next: &PlaylistItem, advance: bool| {
            let later = &queue.upcoming[usize::from(advance).min(queue.upcoming.len())..];
            // The song that just ended no longer counts.
            let songs = queue.waiting + usize::from(!advance);
            next_card(next, later, songs, queue.advance_delay_seconds)
        };
        let over = |shown, next: &PlaylistItem, behind, until_us| match behind {
            Behind::Still => Segment {
                source: CompositeSource::Hold,
                behind: Some(next.clone()),
                leads_to: Some(next.clone()),
                ..card(shown, until_us)
            },
            _ => Segment {
                leads_to: Some(next.clone()),
                ..card(shown, until_us)
            },
        };
        // The countdown starts when its song can be shown.
        if let Some(Machine::Transition {
            until_us,
            advance,
            behind,
            ..
        }) = machine
        {
            let next = match advance {
                true => queue.upcoming.first(),
                false => current,
            };
            let delay_us = i64::from(queue.advance_delay_seconds.max(0)) * 1_000_000;
            let ready = next.is_some_and(|next| next.cache_status == "ready");
            if ready && *behind == Behind::Waiting {
                *until_us = self.offset_us + delay_us + FADES_US;
                *behind = match self.plan.video {
                    // No picture of a song that only the Host can play.
                    _ if *advance && host.next_host_only => Behind::Black,
                    // A platform stream does not fade screens.
                    Video::External(_) => Behind::Black,
                    Video::Transcode(_) => Behind::Still,
                };
            } else if !ready && *behind != Behind::Waiting {
                *until_us = self.offset_us + delay_us;
                *behind = Behind::Waiting;
            }
        }
        match machine.clone() {
            Some(Machine::Transition {
                until_us,
                advance,
                behind,
                ..
            }) => {
                let next = match advance {
                    true => queue.upcoming.first(),
                    false => current,
                };
                let (Some(next), true) = (next, behind != Behind::Waiting) else {
                    return Segment {
                        upcoming: advance,
                        ..card(Some(status_or_empty(next, host)), Some(until_us))
                    };
                };
                over(Some(up_next(next, advance)), next, behind, Some(until_us))
            }
            Some(Machine::Failed { until_us, .. }) => card(Some(Card::Broken), Some(until_us)),
            Some(Machine::Promoting {
                program,
                announced,
                behind,
            }) => {
                let next = queue.upcoming.first();
                let stands = match next.filter(|next| next.cache_status == "ready") {
                    // The page stays at zero until the Host moves on.
                    Some(next) => over(announced.then(|| up_next(next, true)), next, behind, None),
                    None => card(Some(status_or_empty(next, host)), None),
                };
                Segment {
                    upcoming: true,
                    awaits: Some(Awaits::Advance(program)),
                    ..stands
                }
            }
            Some(Machine::Program { position_us, .. })
                if let Some(item) = current.filter(|c| c.cache_status == "ready") =>
            {
                if !self.link.current() {
                    return Segment {
                        awaits: Some(Awaits::Copy),
                        ..card(None, None)
                    };
                }
                Segment {
                    source: if host.paused {
                        CompositeSource::Hold
                    } else {
                        CompositeSource::Play
                    },
                    // The page has no lasting pause mark, only the operation card.
                    card: None,
                    upcoming: false,
                    item: Some(item.clone()),
                    behind: None,
                    leads_to: None,
                    start_us: position_us,
                    until_us: None,
                    watch: watch_of(host, false),
                    version: host.version,
                    awaits: None,
                }
            }
            _ => {
                *machine = None;
                card(Some(waiting_card(host)), None)
            }
        }
    }

    /// Generates one segment onto the session clock.
    fn segment(&mut self, segment: &Segment) -> Outcome {
        let host = self.link.view();
        self.fit_screen(segment, &host);
        let view = self.view();
        view.stands(segment.source == CompositeSource::Hold && segment.card.is_none());
        view.begin_segment(
            segment.card.clone(),
            segment.until_us.map(|until| until - self.offset_us),
        );
        // Leases on the cached files last for the segment.
        let input = match (&segment.item, &segment.behind) {
            (Some(item), _) => Some((item, host.leases(), segment.source == CompositeSource::Play)),
            (None, Some(item)) => Some((item, host.leases_of(item), false)),
            (None, None) => None,
        };
        let input = match input {
            Some((item, leases, l1)) => match leases
                .and_then(|leases| media::leased_inputs(&self.context, item, leases, l1))
            {
                Ok(input) => Some(input),
                Err(e) => return Outcome::Failed(SegmentFailure::source(e), None),
            },
            None => None,
        };
        let end_us = match (&segment.item, &input) {
            (Some(item), Some(input)) if segment.source == CompositeSource::Play => {
                match self
                    .probe
                    .cast_preflight(&input.video, self.stream.cancellation())
                {
                    Ok(facts) => {
                        let end_us = facts.source_start_us.max(0) + facts.duration_us;
                        view.set_frame_time(picture_us(
                            facts.packets,
                            facts.duration_us,
                            self.plan.fps,
                        ));
                        *self
                            .shared
                            .duration
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) =
                            Some((item.id.clone(), end_us as f64 / 1_000_000.0));
                        end_us
                    }
                    Err(_) if self.cancelled() => return Outcome::Cancelled,
                    Err(e) => {
                        return Outcome::Failed(
                            SegmentFailure::source(media::prepare_error(
                                e,
                                "Cannot inspect composited media",
                            )),
                            None,
                        );
                    }
                }
            }
            _ => {
                view.set_frame_time(1_000_000 * FPS.1 / FPS.0);
                segment.start_us + STILL_US
            }
        };
        if segment.start_us >= end_us {
            return Outcome::Ended;
        }
        let stop = AtomicBool::new(false);
        // A song in its own pictures. What cannot be sent like that is
        // composed, as everything is without `passes`.
        let incarnation = segment.item.as_ref().map(|i| i.item_incarnation_id.clone());
        let copied = match (&self.passes, &input) {
            (Some(passes), Some(input)) if segment.source == CompositeSource::Play => {
                let broke = {
                    let unpassable = &self.shared.kept().unpassable;
                    unpassable.is_some() && *unpassable == incarnation
                };
                let opened = if broke { Err("broke") } else { Ok(()) }
                    .and_then(|()| {
                        self.probe
                            .copied_video(&input.video, segment.start_us, &stop)
                            .map_err(|_| "codec")
                    })
                    .and_then(|video| {
                        passes.admits(&video.facts(), self.screen)?;
                        Ok(video)
                    });
                if let Err(reason) = &opened {
                    self.shared.session.recorder.not_passed(reason);
                }
                opened.ok()
            }
            _ => None,
        };
        let copied_facts = copied.as_ref().map(CopiedVideo::facts);
        let context = self.context.clone();
        let refused = || copied_facts.is_none() && context.network.lifecycle.away();
        if refused() {
            return Outcome::OffScreen;
        }
        let mut off_screen = false;
        let notices = self.passes.is_some_and(|p| p.notices);
        if copied_facts.is_some() && !notices {
            view.cut_screen();
        }
        // Ends such a song at its next complete picture order.
        let leaving = std::cell::Cell::new(false);
        // Ends the segment at the next packet, whatever is still uncovered.
        let forced = std::cell::Cell::new(false);
        let mut pcr = self.pcr;
        let reopen = std::cell::Cell::new(false);
        let mut clock = splice::SegmentClock::default();
        let mut retarget = false;
        let mut first_audio_us = None;
        let mut watermark = 0;
        let mut origin_us = segment.start_us;
        let mut pacing_error = None;
        // By the session clock: while the receiver stands still nobody is late.
        let (mut pace, paced) = (Pace::default(), Instant::now());
        let mut overloaded = false;
        let mut started = false;
        let mut push_failed = false;
        let identity = self.identity;
        let offset_us = self.offset_us;
        let shared = self.shared.clone();
        let stream = self.stream.clone();
        let mut producer = self.producer.take().expect("producer");
        let (mut playable, mut mark_error) = (false, None);
        let link = &self.link;
        let plan = &self.plan;
        let fps = match segment.source {
            CompositeSource::Play => plan.fps,
            _ => FPS,
        };
        let generation = self.shared.session.recorder.begin_segment();
        let (width, height) = copied_facts.map_or(self.screen, |f| (f.width, f.height));
        let bit_rate = (plan.bit_rate).max(copied_facts.map_or(0, |f| f.bit_rate));
        let platform_request = match &plan.video {
            Video::External(_) if copied_facts.is_none() => Some(cast_compositor::Request {
                video: input.as_ref().map(|i| i.video.clone()),
                source: match segment.source {
                    CompositeSource::Play => cast_compositor::Source::Play,
                    CompositeSource::Hold => cast_compositor::Source::Hold,
                    CompositeSource::Blank => cast_compositor::Source::Blank,
                },
                start_us: segment.start_us,
                end_us,
                width,
                height,
                fps,
                bit_rate: plan.bit_rate,
                generation,
            }),
            _ => None,
        };
        let session = self.shared.session.clone();
        let opened = Instant::now();
        let platform_failure = std::cell::RefCell::new(None);
        let transcode = TranscodeRecorder {
            session: &session,
            opened,
            source: segment.source,
            fps_milli: fps.0 * 1000 / fps.1,
            last: Default::default(),
            first_us: Default::default(),
            replaced: Default::default(),
        };
        let mut passing = copied.map(|song| {
            let facts = song.facts();
            let video = input.as_ref().expect("play input").video.as_path();
            let workshop = Workshop {
                probe: &self.probe,
                plan,
                shared: &shared,
                context: &context,
            };
            let compose = workshop.composer(video, (width, height), &view, &transcode, &stop);
            let times = (facts.start_us, segment.start_us, end_us);
            Passing::new(song, times, facts.reorder_us, compose)
        });
        let mut platform_stream = match (&plan.video, &platform_request) {
            (Video::External(compositor), Some(request)) => {
                match compositor.open(request, &session) {
                    Ok(stream) => Some(stream),
                    Err(failure) => {
                        self.producer = Some(producer);
                        return Outcome::Failed(SegmentFailure::pipeline(failure), None);
                    }
                }
            }
            _ => None,
        };
        let card_until = segment.until_us;
        let card = segment
            .item
            .is_none()
            .then(|| segment.card.clone())
            .flatten();
        let upcoming = segment.upcoming;
        let song = segment.item.is_some();
        let awaits = segment.awaits;

        let deadline = std::cell::Cell::new(false);
        let result = {
            let view_ref = &view;
            let mut overlay_generation = 0;
            let mut observed = Instant::now();
            let mut next = || -> Result<Option<EncodedUnit>, ProbeError> {
                if stop.load(Ordering::Acquire) || stream.cancellation().load(Ordering::Acquire) {
                    return Err(ProbeError::Cancelled);
                }
                if let Some(song) = &mut passing {
                    let unit = song.next(leaving.get(), notices && view_ref.needed());
                    if let Some(counts) = song.counts(unit.is_err()) {
                        session.recorder.passed(counts);
                    }
                    if leaving.get() && matches!(unit, Err(ProbeError::Cancelled)) {
                        stop.store(true, Ordering::Release);
                    }
                    return unit;
                }
                let platform = platform_stream.as_mut().expect("external video");
                overlay_generation = view_ref
                    .publish(platform.as_mut(), overlay_generation)
                    .map_err(ProbeError::BackendFailure)?;
                let cancelled = &stop;
                let unit = platform.next(cancelled);
                if observed.elapsed() >= Duration::from_millis(500) || !matches!(unit, Ok(Some(_)))
                {
                    observed = Instant::now();
                    platform.observe();
                }
                Ok(unit
                    .map_err(|failure| {
                        if cancelled.load(Ordering::Acquire) {
                            ProbeError::Cancelled
                        } else {
                            let error = ProbeError::BackendFailure(failure.to_string());
                            *platform_failure.borrow_mut() = Some(failure);
                            error
                        }
                    })?
                    .map(|u| EncodedUnit {
                        data: u.data,
                        key: u.key,
                        pts_us: u.pts_us,
                        dts_us: u.dts_us,
                    }))
            };
            let video = match plan.video {
                Video::Transcode(codec) if copied_facts.is_none() => CompositeVideo::Transcode {
                    codec,
                    width,
                    height,
                },
                _ => CompositeVideo::External {
                    width,
                    height,
                    long_gops: copied_facts.is_some(),
                    next: &mut next,
                },
            };
            let external = matches!(video, CompositeVideo::External { .. });
            let tracks = input
                .as_ref()
                .filter(|_| segment.source == CompositeSource::Play)
                .map(|i| {
                    i.tracks
                        .iter()
                        .map(|(_, p)| p.as_path())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let mut last_control = None;
            let item = segment.item.clone();
            let source = segment.source;
            let watched = segment.watch.clone();
            let version = segment.version;
            let video_path = input.as_ref().map(|i| i.video.as_path());
            // Platform codecs and copied songs have limits of their own.
            let _call = (!external).then(|| session.pulse.enter());
            self.probe.render_composited_ts_with_events(
                video_path,
                &tracks,
                segment.start_us,
                &stop,
                &mut |event| match event {
                    Event::Start(start) => {
                        origin_us = start.timestamp_origin_us;
                        if stream.snapshot().start.is_none() {
                            let result = producer.start(CastStart {
                                source_start_us: 0,
                                timestamp_origin_us: 0,
                                profile: -1,
                                level: -1,
                                width,
                                height,
                                has_b_frames: false,
                                audio_transcoded: true,
                            });
                            if result.is_err() {
                                push_failed = true;
                                return false;
                            }
                        }
                        true
                    }
                    Event::Data {
                        bytes,
                        time_us,
                        key,
                    } => {
                        // L2 sends AAC first. Its first DTS can be > 0 when
                        // video needs decode lead. Preserve that lead in the
                        // TS but keep the HTTP/pacing watermark monotone.
                        let first = *first_audio_us.get_or_insert(time_us);
                        watermark = watermark.max(time_us - first);
                        let session_us = offset_us + watermark;
                        let due = match super::l1::pacing_due(session_us, LEAD) {
                            Ok(due) => due,
                            Err(error) => {
                                pacing_error = Some(error);
                                return false;
                            }
                        };
                        loop {
                            session.pulse.beat();
                            if link.cancelled() {
                                return false;
                            }
                            if link.held() {
                                thread::sleep(Duration::from_millis(10));
                                continue;
                            }
                            // Decisions only stop the segment between packets.
                            if card_until.is_some_and(|until| session_us >= until) {
                                deadline.set(true);
                                retarget = true;
                            }
                            // A commit holds the state until it is on disk. The
                            // stream does not wait for that: only a copy that
                            // was read decides, and only one that covers the
                            // change that was announced.
                            if link.refresh() {
                                let host = link.view();
                                if watch_of(&host, !song) != watched || host.version != version {
                                    retarget = true;
                                } else if let Some(card) = &card {
                                    view_ref.set_card(Some(card_now(card, upcoming, &host)));
                                }
                            }
                            retarget |= link.failed()
                                || match awaits {
                                    Some(Awaits::Copy) => link.current(),
                                    Some(Awaits::Advance(program)) => {
                                        link.advanced(program, Duration::ZERO)
                                    }
                                    None => false,
                                };
                            // The clock waits for the first reader and stands
                            // still while the receiver does.
                            let left = due.saturating_sub(stream.clock().0);
                            if left.is_zero() {
                                break;
                            }
                            thread::sleep(left.min(Duration::from_millis(10)));
                        }
                        // Before the next picture asks for the graphics device.
                        if refused() {
                            off_screen = true;
                            return false;
                        }

                        let elapsed = stream.clock().0;
                        let behind =
                            elapsed.saturating_sub(Duration::from_micros(session_us.max(0) as u64));
                        if source == CompositeSource::Play
                            && pace.overloaded(behind, paced + elapsed)
                        {
                            overloaded = true;
                            return false;
                        }

                        let mut bytes = bytes.to_vec();
                        let mut next = clock;
                        let shift = splice::ticks(offset_us) - splice::ticks(first);
                        if !splice::shift(&mut bytes, shift, &mut next, &mut pcr) {
                            push_failed = true;
                            return false;
                        }
                        if producer.push(&bytes, session_us, key).is_err() {
                            push_failed = true;
                            return false;
                        }
                        clock = next;
                        if let Some(skew) = clock.audio_minus_video_us() {
                            session.recorder.skew(skew);
                        }
                        // One packet can come in several chunks, and the
                        // first need not have its time yet. The companion
                        // looks between packets, so the last chunk decides.
                        if !forced.get() {
                            let enough = retarget
                                && (source == CompositeSource::Play || clock.drain_silence());
                            match copied_facts {
                                Some(_) => leaving.set(enough),
                                None => stop.store(enough, Ordering::Release),
                            }
                        }
                        if let Some(end) = clock.end_us(offset_us) {
                            shared.generated_us.store(end, Ordering::Release);
                        }
                        if !started {
                            started = true;
                            if source == CompositeSource::Play {
                                *shared
                                    .unsupported_song
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner()) = None;
                            }
                            shared.record(Record {
                                session_us,
                                item: item.as_ref().map(|i| i.id.clone()),
                                origin_us: if source == CompositeSource::Play {
                                    origin_us + time_us
                                } else {
                                    segment.start_us
                                },
                                moving: source == CompositeSource::Play,
                            });
                        }
                        // Confirm the first playable keyframe that a reader can
                        // have, keeping receiver buffering separate. A song that
                        // is only prepared can still give way to another one.
                        playable |= key && source == CompositeSource::Play;
                        if playable
                            && stream.elapsed().is_some()
                            && std::mem::take(&mut playable)
                            && let Some(item) = &item
                            && let Err(error) = link.started(watched.program, &item.id)
                        {
                            mark_error = Some(error);
                            return false;
                        }
                        true
                    }
                },
                &mut || {
                    session.pulse.beat();
                    let Some(item) = item.as_ref().filter(|_| source == CompositeSource::Play)
                    else {
                        return Ok(neutral_control());
                    };
                    let input = input.as_ref().expect("play input");
                    let read = |app: &mut crate::app_state::AppState| {
                        super::l1::read_control(app, input, item, identity)
                    };
                    // The copy stands in while a commit holds the state.
                    let control =
                        try_with_app(read).unwrap_or_else(|_| link.view().control(input, item));
                    match control {
                        Ok(Some(control)) => last_control = Some(control),
                        Ok(None) => {}
                        // A track outside the opened pair: reopen here.
                        Err(e)
                            if e.code == "invalid_request" || e.message == "Uncached L1 track" =>
                        {
                            reopen.set(true);
                            forced.set(true);
                            stop.store(true, Ordering::Release);
                        }
                        Err(_) => {
                            forced.set(true);
                            stop.store(true, Ordering::Release);
                        }
                    }
                    Ok(last_control.unwrap_or_else(neutral_control))
                },
                Composite {
                    video,
                    source,
                    fps,
                    bit_rate,
                    end_us,
                    overlay: (!external).then_some(&*view as _),
                    options: TranscodeOptions {
                        encoder: shared.transcoder.get().copied(),
                        sps: session.signature().map_or(0, |s| s.wire()),
                        stall_ms: ENCODER_STALL_MS,
                        generation,
                        nv12: session.nv12(),
                        place: session.place(),
                        observer: (!external).then_some(&transcode as _),
                    },
                },
            )
        };
        if let Some(stream) = &mut platform_stream {
            stream.observe();
        }
        drop(platform_stream);
        if let Some(counts) = passing.as_mut().and_then(|song| song.counts(true)) {
            session.recorder.passed(counts);
        }
        drop(passing);
        // The next segments continue this stream's decoder setup. A pause, a
        // seek or the next song ends most segments early, so what was sent
        // decides, not how the segment ended.
        let sent = {
            let facts = transcode.last.borrow();
            if started
                && segment.source == CompositeSource::Play
                && matches!(self.plan.video, Video::Transcode(TranscodeCodec::H264))
                && let Some(level) = facts.level
            {
                session.proved(level);
            }
            (started && copied_facts.is_none() && matches!(self.plan.video, Video::Transcode(_)))
                .then_some((facts.encoder, facts.sps))
        };
        if let Some((encoder, sps)) = sent {
            let _ = shared.transcoder.set(encoder);
            session.recorder.running(None, transcode_component(encoder));
            if let Some(signature) = cast_compositor::select::Signature::from_wire(sps) {
                session.admit(signature);
            }
        }
        if let Some(encoder) = match (sent, &self.plan.video) {
            (Some((encoder, _)), _) => Some(encoder.name().to_owned()),
            (_, Video::External(c)) if copied_facts.is_none() => Some(c.name().to_owned()),
            _ => None,
        } {
            *self
                .shared
                .encoder
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(encoder);
        }
        self.producer = Some(producer);
        self.pcr = pcr;
        // The next segment joins at the accepted AAC end. Keep the existing
        // Play retarget position on the source DTS watermark, not the end of
        // the AAC frame or the DSP/encoder's input lookahead.
        let generated = clock.end_us(offset_us).map(|end| {
            self.offset_us = end;
            let mut timing = shared.timing.lock().unwrap_or_else(|e| e.into_inner());
            timing.segments_finished += 1;
            if let Some(fill) = clock.silence_fill_us() {
                timing.silent_cuts += 1;
                timing.last_silence_fill_us = fill;
                timing.total_silence_fill_us += fill;
            }
            timing.last_audio_gap_us = clock.audio_gap_us();
            timing.total_audio_gap_us += timing.last_audio_gap_us;
            origin_us + first_audio_us.unwrap_or_default() + watermark
        });
        session.recorder.segment_finished(watermark);
        if self.cancelled() {
            return Outcome::Cancelled;
        }
        if off_screen {
            return Outcome::OffScreen;
        }
        if let Some(error) = mark_error {
            return Outcome::Failed(SegmentFailure::backend(error), generated);
        }
        if overloaded {
            let failure = Failure::new(
                FailureKind::Overloaded,
                CodecSide::Pipeline,
                "slower than the song",
            );
            return Outcome::Failed(SegmentFailure::pipeline(failure), generated);
        }
        if push_failed {
            let error = ApiError::new(
                409,
                "cast_prepare_failed",
                "Composited stream rejected data",
            );
            return Outcome::Failed(SegmentFailure::backend(error), generated);
        }
        if let Some(error) = pacing_error {
            return Outcome::Failed(SegmentFailure::backend(error), generated);
        }
        match result {
            Ok(_) => Outcome::Ended,
            Err(_) if deadline.get() => Outcome::Ended,
            Err(_) if reopen.get() => Outcome::Reopen(generated),
            Err(ProbeError::Cancelled) | Err(_) if stop.load(Ordering::Acquire) => {
                Outcome::Retarget(generated)
            }
            // It can still be decoded: the same song goes on composed.
            Err(e) if copied_facts.is_some() => {
                eprintln!("[cast] song does not pass, composing it: {e}");
                self.shared.kept().unpassable = incarnation;
                Outcome::Retarget(generated)
            }
            Err(e) => {
                let failure = platform_failure
                    .into_inner()
                    .or_else(|| transcode.failure());
                Outcome::Failed(
                    match failure {
                        Some(failure) if failure.kind != FailureKind::Source => SegmentFailure {
                            replaced: transcode.replaced.get(),
                            ..SegmentFailure::pipeline(failure)
                        },
                        // A named or plain media error belongs to the song.
                        Some(_) => SegmentFailure::source(media::prepare_error(
                            e,
                            "Cannot generate composited media",
                        )),
                        None if matches!(
                            e,
                            ProbeError::Media(_) | ProbeError::UnsupportedFormat(_)
                        ) =>
                        {
                            SegmentFailure::source(media::prepare_error(
                                e,
                                "Cannot generate composited media",
                            ))
                        }
                        None => SegmentFailure::backend(media::prepare_error(
                            e,
                            "Cannot generate composited media",
                        )),
                    },
                    generated,
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::cast::profiles::{BIT_RATES, FRAME_RATES};
    use crate::cast_compositor::Rect;
    use crate::cast_compositor::frame::Copy as CopyKind;
    use crate::cast_compositor::switches::Switches;

    /// A show whose generator is `generate`.
    fn generating(
        generate: impl FnOnce(Arc<Shared>) -> Result<(), ApiError> + Send + 'static,
    ) -> Show {
        let shared = Arc::new(Shared {
            session: Arc::new(Session::with_switches(
                telemetry::Recorder::new(false),
                Switches {
                    gpu: true,
                    mf_nv12: true,
                    level: None,
                },
            )),
            ..Default::default()
        });
        let theirs = shared.clone();
        Show {
            stream: LiveStream::playback().unwrap().0,
            shared,
            encoder: "",
            preflight: Default::default(),
            fallback: None,
            task: Some(tokio::task::spawn_blocking(move || generate(theirs))),
        }
    }

    #[tokio::test]
    async fn a_driver_that_never_answers_ends_the_show_and_holds_nobody() {
        let (release, kept) = std::sync::mpsc::channel::<()>();
        let mut show = generating(move |shared| {
            let _call = shared.session.pulse.enter();
            let _ = kept.recv();
            Ok(())
        });
        let session = show.shared.session.clone();
        assert_eq!(session.place().level, Level::GpuFull);
        while session.pulse.silent().is_none() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        show.check().await.expect("a call may take a while");
        session.pulse.skip(LOST);
        let error = show.check().await.unwrap_err();
        assert_eq!(error.message, "composite_timeout");
        // Its thread is still there: nobody waits for it, and no later output
        // asks the same device.
        let begun = Instant::now();
        show.stop().await;
        assert!(begun.elapsed() < Duration::from_secs(1));
        assert!(session.place().level >= Level::CpuHardwareEncode);
        drop(release);
    }

    #[test]
    fn threads_that_a_driver_keeps_leave_room_for_the_next_output() {
        let runtime = worker::session_runtime().unwrap();
        let mut held = Vec::new();
        runtime.block_on(async {
            for _ in 0..3 {
                let (release, kept) = std::sync::mpsc::channel::<()>();
                let show = generating(move |shared| {
                    let _call = shared.session.pulse.enter();
                    let _ = kept.recv();
                    Ok(())
                });
                let session = show.shared.session.clone();
                held.push(release);
                tokio::time::timeout(Duration::from_secs(2), async {
                    while session.pulse.silent().is_none() {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                })
                .await
                .expect("it has a thread");
                session.pulse.skip(LOST);
                show.stop().await;
            }
            // Another receiver reads its file while a producer runs.
            let (end, running) = std::sync::mpsc::channel::<()>();
            let producer = tokio::task::spawn_blocking(move || running.recv());
            let file = tokio::fs::metadata(env!("CARGO_MANIFEST_DIR"));
            tokio::time::timeout(Duration::from_secs(2), file)
                .await
                .expect("the file is read")
                .unwrap();
            drop(end);
            let _ = producer.await;
        });
        drop(held);
    }

    #[tokio::test]
    async fn time_in_which_the_app_was_suspended_does_not_make_a_call_late() {
        let (release, kept) = std::sync::mpsc::channel::<()>();
        let mut show = generating(move |shared| {
            let _call = shared.session.pulse.enter();
            let _ = kept.recv();
            Ok(())
        });
        let session = show.shared.session.clone();
        while session.pulse.silent().is_none() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        show.check().await.unwrap();
        session.pulse.suspended(Duration::from_secs(4439));
        show.check().await.expect("nobody ran in that time");
        drop(release);
        show.stop().await;
        assert_eq!(session.place().level, Level::GpuFull);
    }

    #[tokio::test]
    async fn an_end_waits_for_a_call_that_still_comes_back() {
        let mut show = generating(|shared| {
            let _call = shared.session.pulse.enter();
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(10));
                shared.session.pulse.beat();
            }
            Ok(())
        });
        let session = show.shared.session.clone();
        show.check().await.unwrap();
        show.stop().await;
        assert_eq!(session.pulse.silent(), None, "it had ended");
        assert_eq!(session.place().level, Level::GpuFull);
        // Work of our own, such as opening a file on a sleeping disk, is no call.
        let show = generating(|shared| {
            assert_eq!(shared.session.pulse.silent(), None);
            std::thread::sleep(Duration::from_millis(200));
            Ok(())
        });
        let session = show.shared.session.clone();
        show.stop().await;
        assert_eq!(session.place().level, Level::GpuFull);
    }

    fn program(program: u64, position_us: i64) -> Option<Machine> {
        Some(Machine::Program {
            program,
            item: "song".into(),
            position_us,
            retries: 0,
        })
    }
    fn after(source: CompositeSource, until_us: Option<i64>) -> Finished {
        Finished {
            source,
            song: source != CompositeSource::Blank,
            until_us,
            offset_us: 10_000_000,
        }
    }
    fn undecodable() -> Outcome {
        Outcome::Failed(
            SegmentFailure::source(ApiError::new(409, "cast_prepare_failed", "bad media")),
            None,
        )
    }
    fn broken(position: Option<i64>) -> Outcome {
        Outcome::Failed(
            SegmentFailure::pipeline(Failure::new(
                FailureKind::Stalled,
                CodecSide::Encoder,
                "no output",
            )),
            position,
        )
    }

    #[test]
    fn the_chosen_quality_reaches_either_encoder() {
        for (bit_rate, h264, mpeg2) in [
            (4_000, 4_000_000, 5_000_000),
            (6_000, 6_000_000, 6_000_000),
            (8_000, 8_000_000, 7_500_000),
            (12_000, 12_000_000, 12_000_000),
            (16_000, 16_000_000, 16_000_000),
            (20_000, 20_000_000, 20_000_000),
        ] {
            assert!(BIT_RATES.contains(&bit_rate));
            for frame_rate in FRAME_RATES {
                let quality = Quality {
                    bit_rate,
                    frame_rate,
                    ..Default::default()
                };
                let made = |kind| {
                    let plan = plan_at(kind, None, quality).unwrap();
                    (plan.bit_rate, plan.fps)
                };
                assert_eq!(made(composite::KIND_H264), (h264, (frame_rate, 1)));
                assert_eq!(made(composite::KIND_MPEG2), (mpeg2, FPS));
            }
        }
        if std::env::var_os("BILIKARA_TEST_CAST_SHOW_SIZE").is_some() {
            return;
        }
        let size = |kind, height| {
            let quality = Quality {
                height,
                ..Default::default()
            };
            let plan = plan_at(kind, None, quality).unwrap();
            (plan.width, plan.height)
        };
        for (height, h264, mpeg2) in [
            (1080, (1920, 1080), (1280, 720)),
            (720, (1280, 720), (1280, 720)),
        ] {
            assert_eq!(size(composite::KIND_H264, height), h264);
            assert_eq!(size(composite::KIND_MPEG2, height), mpeg2);
        }
    }

    /// Every card used to clear the count, so a device that could decode
    /// nothing drained the whole queue, one failed card at a time.
    #[test]
    fn failed_songs_separated_by_their_cards_stop_at_the_third() {
        let mut failures = 0;
        let mut advanced = Vec::new();
        for generation in 1.. {
            let mut machine = program(generation, 0);
            let play = after(CompositeSource::Play, None);
            let (step, failed) = conclude(&mut machine, &mut failures, play, undecodable(), || 0);
            if matches!(step, Step::Stop(_)) {
                assert_eq!(failed.unwrap().1, "stop");
                break;
            }
            assert_eq!(failed.unwrap().1, "skip");
            let Some(Machine::Failed { until_us, .. }) = machine else {
                panic!("failed card");
            };
            assert_eq!(until_us, 13_000_000);
            let card = after(CompositeSource::Blank, Some(until_us));
            let (step, _) = conclude(&mut machine, &mut failures, card, Outcome::Ended, || 0);
            let Step::Advance(generation) = step else {
                panic!("{step:?}");
            };
            assert!(machine.is_none());
            advanced.push(generation);
            assert!(generation < 10, "the queue drains without end");
        }
        assert_eq!(advanced, [1, 2]);
    }

    #[test]
    fn a_broken_pipeline_resumes_the_same_song_before_passing_it_over() {
        let mut machine = program(7, 1_000_000);
        let mut failures = 0;
        let play = || after(CompositeSource::Play, None);
        let (step, failed) = conclude(
            &mut machine,
            &mut failures,
            play(),
            broken(Some(42_000_000)),
            || 0,
        );
        assert!(matches!(step, Step::Continue));
        assert_eq!(failed.unwrap().1, "retry");
        assert_eq!(
            machine,
            Some(Machine::Program {
                program: 7,
                item: "song".into(),
                position_us: 42_000_000,
                retries: 1
            }),
            "continues where the output stopped, without advancing the queue"
        );
        // Output after the restart settles both counts.
        conclude(
            &mut machine,
            &mut failures,
            play(),
            Outcome::Retarget(Some(43_000_000)),
            || 0,
        );
        assert_eq!(failures, 0);
        for expected in ["retry", "skip"] {
            let (_, failed) = conclude(&mut machine, &mut failures, play(), broken(None), || 0);
            assert_eq!(failed.unwrap().1, expected);
        }
        assert!(matches!(machine, Some(Machine::Failed { program: 7, .. })));
        // The card itself fails: nothing works any more.
        let card = after(CompositeSource::Blank, Some(13_000_000));
        let (step, _) = conclude(&mut machine, &mut failures, card, broken(None), || 0);
        let Step::Stop(error) = step else {
            panic!("{step:?}");
        };
        assert_eq!(error.message, "composite_timeout");
    }

    /// Another device, then the processor: neither says anything about the
    /// song, which used to be passed over at the second loss.
    #[test]
    fn a_song_goes_on_while_the_failed_part_has_a_replacement() {
        let mut machine = program(7, 0);
        let mut failures = 0;
        let mut fail = |replaced| {
            let Outcome::Failed(failure, position) = broken(Some(1_000_000)) else {
                unreachable!()
            };
            let outcome = Outcome::Failed(
                SegmentFailure {
                    replaced,
                    ..failure
                },
                position,
            );
            let play = after(CompositeSource::Play, None);
            let (step, failed) = conclude(&mut machine, &mut failures, play, outcome, || 0);
            assert!(matches!(step, Step::Continue), "{step:?}");
            failed.unwrap().1
        };
        for _ in 0..4 {
            assert_eq!(fail(true), "retry");
        }
        // What is left has its own chances, as without a graphics device.
        assert_eq!([fail(false), fail(false)], ["retry", "skip"]);
    }

    #[test]
    fn failures_far_apart_in_one_song_each_get_their_retry() {
        let mut machine = program(7, 0);
        let mut failures = 0;
        let mut fail_at = |seconds: i64| {
            let play = after(CompositeSource::Play, None);
            let at = broken(Some(seconds * 1_000_000));
            let (step, failed) = conclude(&mut machine, &mut failures, play, at, || 0);
            assert!(matches!(step, Step::Continue), "{step:?}");
            failed.unwrap().1
        };
        for minute in 1..=5 {
            assert_eq!(fail_at(minute * 60), "retry");
        }
        // The same place again, or shortly after it, is not a recovery.
        assert_eq!(fail_at(329), "skip");
    }

    #[test]
    fn only_a_generator_that_keeps_falling_behind_is_overloaded() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let behind = Duration::from_secs;
        // Too slow: later and later.
        let mut pace = Pace::default();
        assert!(!pace.overloaded(behind(0), at(0)));
        assert!(!pace.overloaded(behind(3), at(10)));
        assert!(!pace.overloaded(behind(4), at(19)));
        assert!(pace.overloaded(behind(4), at(20)));
        // A device that slept for a minute catches up and is left alone.
        let mut pace = Pace::default();
        for step in 0..8 {
            let left = 60_u64.saturating_sub(step * 9);
            assert!(!pace.overloaded(behind(left), at(100 + step * 10)));
        }
        // Restarting would not help: the show stops with its reason at once.
        let mut machine = program(1, 0);
        let failure = Failure::new(FailureKind::Overloaded, CodecSide::Pipeline, "slow");
        let (step, _) = conclude(
            &mut machine,
            &mut 0,
            after(CompositeSource::Play, None),
            Outcome::Failed(SegmentFailure::pipeline(failure), Some(5)),
            || 0,
        );
        assert!(matches!(step, Step::Stop(e) if e.message == "composite_overload"));
    }

    #[test]
    fn cards_neither_clear_failures_nor_advance_when_retargeted() {
        let mut failures = 2;
        let mut machine = Some(Machine::Failed {
            program: 3,
            until_us: 13_000_000,
        });
        let card = after(CompositeSource::Blank, Some(13_000_000));
        let (step, _) = conclude(
            &mut machine,
            &mut failures,
            card,
            Outcome::Retarget(Some(1)),
            || 0,
        );
        assert!(matches!(step, Step::Continue));
        assert_eq!(failures, 2);
        assert!(machine.is_some());
        // Reopening a track that never plays is bounded as well.
        let mut machine = program(3, 0);
        let play = after(CompositeSource::Play, None);
        let (step, _) = conclude(
            &mut machine,
            &mut failures,
            play,
            Outcome::Reopen(None),
            || 0,
        );
        assert!(matches!(step, Step::Stop(_)));
    }

    #[test]
    fn a_finished_song_counts_down_once_and_advances_once() {
        let mut failures = 1;
        let mut machine = program(5, 0);
        let play = after(CompositeSource::Play, None);
        let (step, _) = conclude(&mut machine, &mut failures, play, Outcome::Ended, || 4);
        assert!(matches!(step, Step::Finish(5)));
        assert_eq!(failures, 0);
        assert_eq!(
            machine,
            Some(Machine::Transition {
                program: 5,
                until_us: 14_000_000,
                advance: true,
                behind: Behind::Waiting,
            })
        );
        let card = after(CompositeSource::Blank, Some(14_000_000));
        let (step, _) = conclude(&mut machine, &mut failures, card, Outcome::Ended, || 4);
        assert!(matches!(step, Step::Advance(5)));
        assert!(machine.is_none());
        // Without a delay the song advances directly; a manual countdown
        // already did, and a waiting card without a deadline never does.
        let mut machine = program(6, 0);
        let play = after(CompositeSource::Play, None);
        let (step, _) = conclude(&mut machine, &mut failures, play, Outcome::Ended, || 0);
        assert!(matches!(step, Step::Advance(6)));
        for (advance, until_us) in [(false, Some(1)), (true, None)] {
            let mut machine = Some(Machine::Transition {
                program: 6,
                until_us: 1,
                advance,
                behind: Behind::Still,
            });
            let card = after(CompositeSource::Blank, until_us);
            let (step, _) = conclude(&mut machine, &mut failures, card, Outcome::Ended, || 0);
            assert!(matches!(step, Step::Continue));
        }
    }

    #[test]
    fn a_card_neither_counts_as_the_song_behind_it_nor_blames_it() {
        let mut machine = Some(Machine::Transition {
            program: 5,
            until_us: 12_000_000,
            advance: false,
            behind: Behind::Still,
        });
        let still = || Finished {
            song: false,
            ..after(CompositeSource::Hold, Some(12_000_000))
        };
        // Its first picture cannot be read: the card goes on without it, and
        // the song itself gets its own attempts.
        let mut failures = 2;
        let (step, failed) = conclude(&mut machine, &mut failures, still(), undecodable(), || 4);
        assert!(matches!(step, Step::Continue) && failed.is_some());
        assert!(matches!(
            machine,
            Some(Machine::Transition {
                behind: Behind::Black,
                until_us: 12_000_000,
                ..
            })
        ));
        assert_eq!(failures, 2, "neither blamed nor cleared");
        // Showing it is no proof that the device can play it either.
        for outcome in [Outcome::Retarget(Some(1)), Outcome::Ended] {
            let (step, _) = conclude(&mut machine, &mut failures, still(), outcome, || 4);
            assert!(matches!(step, Step::Continue));
            assert_eq!(failures, 2);
        }
        assert!(machine.is_none(), "the countdown ended, the song starts");
    }

    #[test]
    fn the_cache_screen_follows_the_song_and_its_download() {
        let mut song = item("歌曲", "downloading");
        song.item_incarnation_id = "again".into();
        let card = |song: &PlaylistItem| match status_card(song) {
            Card::Status {
                item,
                title,
                cache,
                detail: None,
                percent,
            } => (item, title, cache, percent),
            other => panic!("{other:?}"),
        };
        let shown = |cache, percent| ("again".to_owned(), "歌曲".to_owned(), cache, percent);
        assert_eq!(card(&song), shown(Cache::Loading, None), "size unknown");
        song.cache_progress = 41.6;
        assert_eq!(card(&song), shown(Cache::Loading, Some(42)));
        song.cache_download_total_bytes = 1000;
        for (now, percent) in [(0, 0), (425, 43), (1000, 99)] {
            song.cache_download_current_bytes = now;
            assert_eq!(card(&song), shown(Cache::Loading, Some(percent)));
        }
        for (status, cache) in [("failed", Cache::Failed), ("queued", Cache::Pending)] {
            song.cache_status = status.into();
            assert_eq!(card(&song), shown(cache, None));
        }
    }

    fn item(display_title: &str, status: &str) -> PlaylistItem {
        serde_json::from_value(serde_json::json!({
            "id": "a", "original_url": "", "resolved_url": "", "bvid": "", "aid": 0, "cid": 0,
            "page": 2, "title": "歌曲", "part_title": "P2 现场", "display_title": display_title,
            "cover_url": "", "embed_url": "", "requester_name": "A", "cache_status": status,
            "selected_pages": [1, 2], "selected_durations": [100, 261],
            "available_pages": [1, 2, 3], "available_durations": [100, 9, 300],
        }))
        .unwrap()
    }

    #[test]
    fn the_next_card_names_songs_the_way_the_page_does() {
        for (display, shown) in [
            ("歌曲 - P2 现场", "歌曲"),
            ("歌曲", "歌曲"),
            ("P2 现场", "P2 现场"),
            ("", "歌曲"),
        ] {
            assert_eq!(song_title(&item(display, "ready")), shown);
        }
        let mut song = item("歌曲", "ready");
        assert_eq!(song_seconds(&song), 261);
        song.selected_durations.clear();
        assert_eq!(song_seconds(&song), 9);
        song.available_durations.clear();
        assert_eq!(song_seconds(&song), 0);
        for (status, cache) in [
            ("ready", Cache::Ready),
            ("failed", Cache::Failed),
            ("downloading", Cache::Pending),
        ] {
            assert_eq!(song_of(&item("", status)).cache, cache);
        }
        // Ten songs wait behind the next one, and one is just ending.
        let later: Vec<_> = (0..10).map(|_| item("歌曲", "ready")).collect();
        let card = next_card(&later[0], &later, 12, 8);
        let Card::Next {
            total_seconds,
            later,
            songs,
            ..
        } = card
        else {
            panic!("a next card");
        };
        assert_eq!(total_seconds, 8);
        assert_eq!((later.len(), songs), (LISTED, 12));
    }

    #[test]
    fn a_picture_lasts_as_long_as_the_companion_shows_it() {
        for (packets, seconds, expected) in [
            (900, 30, 33_333),
            (901, 30, 33_296),
            (1800, 30, 33_332),
            (1500, 30, 40_000),
            (720, 30, 41_666),
            (0, 30, 33_333),
            (900, 0, 33_333),
        ] {
            assert_eq!(picture_us(packets, seconds * 1_000_000, FPS), expected);
        }
        for (packets, expected) in [(1800, 16_666), (900, 33_333), (3600, 16_666)] {
            assert_eq!(picture_us(packets, 30_000_000, (60, 1)), expected);
        }
    }

    #[test]
    fn minimum_lead_excludes_start_and_initial_fill() {
        let mut shared = Shared {
            stream: LiveStream::begun(Duration::ZERO).into(),
            ..Shared::default()
        };
        shared.generated_us.store(21_333, Ordering::Release);
        assert_eq!(shared.timing().min_lead_ms, None);
        shared.stream = LiveStream::begun(LEAD).into();
        shared.generated_us.store(0, Ordering::Release);
        assert_eq!(shared.timing().min_lead_ms, None);
        shared.generated_us.store(4_000_000, Ordering::Release);
        let sample = shared.timing();
        assert_eq!(sample.min_lead_ms, Some(sample.lead_ms));
    }

    #[test]
    fn h264_preflight_falls_back_before_publication_only_when_mpeg2_is_eligible() {
        let kinds = composite::KIND_H264 | composite::KIND_MPEG2;
        let stop = AtomicBool::new(false);
        let selected = confirm_plan(
            plan(kinds, None).unwrap(),
            kinds,
            true,
            Quality::default(),
            &stop,
            |p| {
                assert_eq!(p.encoder(), "companion_h264");
                false
            },
        )
        .unwrap();
        assert_eq!(selected.encoder(), "companion_mpeg2");
        assert_eq!(selected.fallback, Some("h264_encoder_unavailable"));

        assert_eq!(
            confirm_plan(
                plan(kinds, None).unwrap(),
                kinds,
                false,
                Quality::default(),
                &stop,
                |_| false
            )
            .err(),
            Some("composite_unavailable")
        );
        let selected = confirm_plan(
            plan(kinds, None).unwrap(),
            kinds,
            false,
            Quality::default(),
            &stop,
            |_| true,
        )
        .unwrap();
        assert_eq!(selected.encoder(), "companion_h264");
        assert_eq!(selected.fallback, None);

        assert_eq!(
            confirm_plan(
                plan(kinds, None).unwrap(),
                kinds,
                true,
                Quality::default(),
                &stop,
                |_| {
                    stop.store(true, Ordering::Release);
                    false
                }
            )
            .err(),
            Some("cancelled")
        );
    }

    #[test]
    fn an_encoder_that_only_fails_with_the_new_input_keeps_its_h264() {
        let on = Switches {
            gpu: true,
            mf_nv12: true,
            level: None,
        };
        let session = |switches| Session::with_switches(telemetry::Recorder::new(false), switches);
        let asked = std::cell::RefCell::new(Vec::new());
        let encoder = |answer: fn(bool) -> Option<Encoder>| {
            asked.borrow_mut().clear();
            let asked = &asked;
            move |nv12| {
                asked.borrow_mut().push(nv12);
                answer(nv12)
            }
        };
        let state = |s: &Session| (s.nv12(), s.place().level);
        const HARDWARE: Option<Encoder> = Some(Encoder::MediaFoundationHardware);
        const SOFTWARE: Option<Encoder> = Some(Encoder::MediaFoundationSoftware);
        let output = session(on);
        assert!(h264_usable(&output, encoder(|_| HARDWARE)));
        assert_eq!(*asked.borrow(), [true]);
        assert_eq!(state(&output), (true, Level::GpuFull));
        // Cards of a GPU output come from memory and could not follow it.
        assert!(h264_usable(
            &output,
            encoder(|nv12| (!nv12).then_some(HARDWARE).flatten())
        ));
        assert_eq!(*asked.borrow(), [true, false]);
        assert_eq!(state(&output), (false, Level::CpuHardwareEncode));
        assert!(!h264_usable(&session(on), encoder(|_| None)));
        assert_eq!(asked.borrow().len(), 2);
        // A software encoder reads no textures at all.
        let output = session(on);
        assert!(h264_usable(&output, encoder(|_| SOFTWARE)));
        assert_eq!(state(&output), (true, Level::CpuSoftwareEncode));
        // Without a switch there is nothing else to try, and no level moves.
        let off = session(Switches::default());
        assert!(!h264_usable(&off, encoder(|_| None)));
        assert_eq!(asked.borrow().len(), 1);
        assert!(h264_usable(&off, encoder(|_| SOFTWARE)));
        assert_eq!(state(&off), (false, Level::CpuHardwareEncode));
    }

    // Test-only decoder, independent of OverlaySource::read. Count actual
    // pictures so two reads per slot cannot silently double the countdown rate.
    fn decoded_countdown_changes(
        ts: Vec<u8>,
        references: &[Vec<u8>],
        area: Rect,
    ) -> Vec<(usize, usize)> {
        let Rect {
            x,
            y,
            width,
            height,
        } = area;
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut decoder = Command::new(
            std::env::var_os("BILIKARA_TEST_FIXTURE_FFMPEG").unwrap_or_else(|| "ffmpeg".into()),
        )
        .args([
            "-v",
            "error",
            "-threads",
            "1",
            "-f",
            "mpegts",
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-vsync",
            "0",
            "-vf",
            &format!("crop={width}:{height}:{x}:{y}"),
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("test fixture FFmpeg");
        let mut input = decoder.stdin.take().unwrap();
        let writer = std::thread::spawn(move || input.write_all(&ts));
        let output = decoder.wait_with_output().unwrap();
        writer.join().unwrap().unwrap();
        assert!(output.status.success());
        let size = area.area() as usize;
        assert_eq!(output.stdout.len(), 120 * size);
        let mut changes = Vec::new();
        let mut last = None;
        for (index, pixels) in output.stdout.chunks_exact(size).enumerate() {
            // MPEG-2 is lossy. Match the decoded line to the nearest
            // separately rasterized number by squared luma error.
            let number = (0..references.len())
                .min_by_key(|n| {
                    pixels
                        .iter()
                        .zip(&references[*n])
                        .map(|(&a, &b)| u64::from(a.abs_diff(b)).pow(2))
                        .sum::<u64>()
                })
                .unwrap();
            if last.replace(number) != Some(number) {
                changes.push((index, number));
            }
        }
        changes
    }

    #[test]
    #[ignore = "requires the same-build cast companion and fixture FFmpeg"]
    fn countdown_blank_shows_every_second_of_the_page_in_libav_frames() {
        let probe = media::probe().unwrap();
        let hub = Arc::new(overlay::Hub::default());
        // Repeat the glyph so compression at 320x180 cannot hide a change.
        hub.set(overlay::Model {
            labels: Some(overlay::Labels {
                countdown: "{n} ".repeat(8),
                ..Default::default()
            }),
            ..Default::default()
        });
        let view = overlay::View::new(hub, Arc::new(|_| None), 320, 180);
        let card = || {
            Some(Card::Next {
                next: Song {
                    title: "Next".into(),
                    ..Song::default()
                },
                total_seconds: 3,
                later: vec![],
                songs: 1,
            })
        };
        let begin = |left_us: i64| {
            view.begin_segment(None, None);
            view.refresh(0).unwrap();
            view.begin_segment(card(), Some(left_us));
        };
        // The countdown, wherever the card puts it.
        begin(4_000_000);
        let area = view.countdown_area();
        let references = (0..=4)
            .map(|seconds| {
                begin(seconds * 1_000_000 + i64::from(overlay::FADE_US));
                let rgba = view.refresh(0).unwrap().unwrap().1;
                let at = |y: u32| (y * 320 + area.x) as usize * 4;
                (area.y..area.bottom())
                    .flat_map(|y| rgba[at(y)..at(y) + area.width as usize * 4].chunks_exact(4))
                    .map(|p| {
                        ((30 * u32::from(p[0]) + 59 * u32::from(p[1]) + 11 * u32::from(p[2])) / 100)
                            as u8
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        begin(4_000_000);
        let mut ts = Vec::new();
        let report = probe
            .render_composited_ts_with_events(
                None,
                &[],
                0,
                &AtomicBool::new(false),
                &mut |event| {
                    if let Event::Data { bytes, .. } = event {
                        ts.extend_from_slice(bytes);
                    }
                    true
                },
                &mut || Ok(neutral_control()),
                Composite {
                    video: CompositeVideo::Transcode {
                        codec: TranscodeCodec::Mpeg2,
                        width: 320,
                        height: 180,
                    },
                    source: CompositeSource::Blank,
                    fps: FPS,
                    bit_rate: 600_000,
                    end_us: 4_000_000,
                    overlay: Some(&view),
                    options: Default::default(),
                },
            )
            .unwrap();
        assert_eq!(report.frames, 120);
        assert_eq!(report.video_packets, 120);
        // The ring moves with every repaint until it is empty.
        assert!((30..=40).contains(&report.overlays), "{}", report.overlays);
        // The page counts its own half-second fade as well.
        assert_eq!(
            decoded_countdown_changes(ts, &references, area),
            [(0, 4), (15, 3), (45, 2), (75, 1), (105, 0)]
        );
    }

    /// The system encoder's stand-in inside the test companion, whose output
    /// carries every sample unchanged (`media-libav/test_l2.c`).
    struct StandIn<'a>(&'a LibavMetadataProbe);
    impl StandIn<'_> {
        const HARDWARE_NV12: u32 = 1;
        const HARDWARE_I420: u32 = 2;
        const SOFTWARE_I420: u32 = 4;
        const TEXTURE: u32 = 8;
        const EVERY: u32 = 15;
        /// `TEST_GPU_*` of the stand-in backend.
        const FINE: u32 = 0;
        const ABSENT: u32 = 1;
        const DECODER_FALLS_BACK: u32 = 3;
        const DEVICE_LOST: u32 = 7;
        const NO_MEMORY: u32 = 8;
        const NEVER_DONE: u32 = 10;
        const UPLOAD_LOST: u32 = 14;
        const READBACK_LOST: u32 = 15;
        const ENCODER_BREAKS: u32 = 17;
        const ENCODER_STALLS: u32 = 18;
        /// The next device works again.
        const ONCE: u32 = 256;
        /// There is a second adapter, and nothing is wrong with it.
        const TWO: u32 = 512;
        fn accept(&self, encoders: u32) {
            type Set = unsafe extern "C" fn(u32);
            // SAFETY: only the same-build test companion exports it.
            unsafe {
                let set: Set = std::mem::transmute(self.0.test_symbol(c"bm_test_l2_v1"));
                set(encoders);
            }
        }
        /// Adds a GPU that breaks this way after so many more pictures.
        /// Returns how many requests have opened it.
        fn gpu(&self, fault: u32, after: u32) -> u32 {
            type Set = unsafe extern "C" fn(u32, u32) -> u32;
            // SAFETY: as above.
            unsafe {
                let set: Set = std::mem::transmute(self.0.test_symbol(c"bm_test_l2_gpu_v1"));
                set(fault, after)
            }
        }
    }
    impl Drop for StandIn<'_> {
        fn drop(&mut self) {
            self.accept(0);
        }
    }

    /// What happens to the notices during a measured transcode.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Script {
        Still,
        /// Someone keeps turning the volume: one card changes.
        Changing,
        /// They enter, stay for a moment and leave, as on the Audience page.
        Moving,
    }

    /// An opaque patch of one colour in the middle of the picture.
    struct Patch([u8; 3]);
    impl composite::OverlaySource for Patch {
        fn read(
            &self,
            generation: &mut u64,
            rgba: &mut [u8],
            width: u32,
            height: u32,
            _: &mut composite::OverlayRegions,
        ) -> Result<(), ProbeError> {
            if *generation == 0 {
                let [red, green, blue] = self.0;
                for y in height / 4..height * 3 / 4 {
                    for x in width / 4..width * 3 / 4 {
                        let at = (y * width + x) as usize * 4;
                        rgba[at..at + 4].copy_from_slice(&[red, green, blue, 255]);
                    }
                }
                *generation = 1;
            }
            Ok(())
        }
    }

    #[test]
    #[ignore = "requires the same-build cast companion and fixture FFmpeg"]
    fn overlay_colours_follow_the_matrix_the_stream_is_tagged_with() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        const COLOUR: [u8; 3] = [220, 40, 60];
        // Luma weights of red and blue.
        let bt601 = (0.299, 0.114);
        let bt709 = (0.2126, 0.0722);
        let ffmpeg = || {
            let mut command = Command::new(
                std::env::var_os("BILIKARA_TEST_FIXTURE_FFMPEG").unwrap_or_else(|| "ffmpeg".into()),
            );
            command.args(["-nostdin", "-hide_banner"]);
            command
        };
        let probe = media::probe().unwrap();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures");
        let directory =
            std::env::temp_dir().join(format!("bilikara-overlay-matrix-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        // The H.273 code of the source, the output, what the stream says.
        for (code, (width, height), name, matrix, other) in [
            (Some(6), (1280, 720), "smpte170m", bt601, bt709),
            (Some(1), (1280, 720), "bt709", bt709, bt601),
            (Some(1), (640, 360), "bt709", bt709, bt601),
            (None, (1280, 720), "bt709", bt709, bt601),
            (None, (640, 360), "smpte170m", bt601, bt709),
        ] {
            let case = (code, width, height);
            let video = match code {
                None => fixtures.join("keyframes-30s.mp4"),
                Some(code) => {
                    let tagged = directory.join(format!("tagged-{code}.mp4"));
                    let status = ffmpeg()
                        .args(["-v", "error", "-y", "-i"])
                        .arg(fixtures.join("keyframes-30s.mp4"))
                        .args(["-map", "0:v:0", "-c", "copy", "-bsf:v"])
                        .arg(format!(
                            "h264_metadata=colour_primaries={code}:transfer_characteristics={code}:matrix_coefficients={code}"
                        ))
                        .arg(&tagged)
                        .status()
                        .expect("test fixture FFmpeg");
                    assert!(status.success());
                    tagged
                }
            };
            let mut ts = Vec::new();
            probe
                .render_composited_ts_with_events(
                    Some(&video),
                    &[&fixtures.join("audio-30s.m4a")],
                    0,
                    &AtomicBool::new(false),
                    &mut |event| {
                        if let Event::Data { bytes, .. } = event {
                            ts.extend_from_slice(bytes);
                        }
                        true
                    },
                    &mut || Ok(neutral_control()),
                    Composite {
                        video: CompositeVideo::Transcode {
                            codec: TranscodeCodec::Mpeg2,
                            width,
                            height,
                        },
                        source: CompositeSource::Play,
                        fps: FPS,
                        bit_rate: 7_500_000,
                        end_us: 500_000,
                        overlay: Some(&Patch(COLOUR)),
                        options: Default::default(),
                    },
                )
                .unwrap();
            let stream = directory.join("out.ts");
            std::fs::File::create(&stream)
                .unwrap()
                .write_all(&ts)
                .unwrap();
            let decoded = ffmpeg()
                .args(["-v", "info", "-i"])
                .arg(&stream)
                .args(["-map", "0:v:0", "-frames:v", "1"])
                .args(["-pix_fmt", "yuv420p", "-f", "rawvideo", "pipe:1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .expect("test fixture FFmpeg");
            let said = String::from_utf8_lossy(&decoded.stderr);
            let input = said.lines().find(|l| l.contains("Video: mpeg2video"));
            assert!(
                input.is_some_and(|line| line.contains(name)),
                "{case:?}: {input:?}"
            );
            let (w, h) = (width as usize, height as usize);
            assert_eq!(decoded.stdout.len(), w * h * 3 / 2);
            let sample = |plane: usize| -> f64 {
                f64::from(match plane {
                    0 => decoded.stdout[h / 2 * w + w / 2],
                    _ => decoded.stdout[w * h + (plane - 1) * w * h / 4 + h / 4 * (w / 2) + w / 4],
                })
            };
            let error = |(kr, kb): (f64, f64)| {
                let luma = (sample(0) - 16.) / 219.;
                let (cb, cr) = ((sample(1) - 128.) / 112., (sample(2) - 128.) / 112.);
                let (red, blue) = (luma + cr * (1. - kr), luma + cb * (1. - kb));
                let green = (luma - kr * red - kb * blue) / (1. - kr - kb);
                [red, green, blue]
                    .into_iter()
                    .zip(COLOUR)
                    .map(|(shown, meant)| (shown * 255. - f64::from(meant)).abs())
                    .fold(0., f64::max)
            };
            assert!(error(matrix) < 4., "{case:?}: off by {}", error(matrix));
            assert!(error(other) > 12., "{case:?}: the matrices must differ");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// One transcode of `video` with the given notices, as the show runs it.
    fn measured(
        probe: &LibavMetadataProbe,
        (codec, source, [video, audio]): (TranscodeCodec, CompositeSource, [&std::path::Path; 2]),
        (width, height): (u32, u32),
        (start_us, end_us): (i64, i64),
        (count, script): (usize, Script),
        (timing, regional): (bool, bool),
        switches: Switches,
    ) -> (
        Result<(), ProbeError>,
        Vec<u8>,
        telemetry::Report,
        Option<Failure>,
    ) {
        measured_at(
            probe,
            (codec, source, [video, audio]),
            (width, height),
            (start_us, end_us, 7_500_000),
            (count, script),
            (timing, regional),
            (
                switches,
                TranscodeOptions {
                    stall_ms: 300,
                    ..Default::default()
                },
            ),
        )
    }
    /// The same with another bit rate, or as a part of a published stream.
    fn measured_at(
        probe: &LibavMetadataProbe,
        (codec, source, [video, audio]): (TranscodeCodec, CompositeSource, [&std::path::Path; 2]),
        (width, height): (u32, u32),
        (start_us, end_us, bit_rate): (i64, i64, u32),
        (count, script): (usize, Script),
        (timing, regional): (bool, bool),
        (switches, options): (Switches, TranscodeOptions<'_>),
    ) -> (
        Result<(), ProbeError>,
        Vec<u8>,
        telemetry::Report,
        Option<Failure>,
    ) {
        let session = Arc::new(Session::with_switches(
            telemetry::Recorder::new(timing),
            switches,
        ));
        let view = overlay::View::new(notices(count), Arc::new(|_| None), width, height)
            .observed_by(session.clone())
            .regional(regional);
        let view = &match script {
            Script::Moving => view.animated(),
            _ => view,
        };
        let hub = view.hub().clone();
        let mut packets = 0;
        let observer = TranscodeRecorder {
            session: &session,
            opened: Instant::now(),
            source,
            fps_milli: 30_000,
            last: Default::default(),
            first_us: Default::default(),
            replaced: Default::default(),
        };
        let mut ts = Vec::new();
        let generation = session.recorder.begin_segment();
        let result = probe.render_composited_ts_with_events(
            (source != CompositeSource::Blank).then_some(video),
            if source == CompositeSource::Play {
                std::slice::from_ref(&audio)
            } else {
                &[]
            },
            start_us,
            &AtomicBool::new(false),
            &mut |event| {
                if let Event::Data { bytes, .. } = event {
                    ts.extend_from_slice(bytes);
                    packets += 1;
                    match script {
                        Script::Changing if packets % 8 == 0 => {
                            hub.set(notice_model(count, &format!("{}%", packets / 8 % 100)));
                        }
                        Script::Moving if packets == 80 => hub.set(overlay::Model::default()),
                        _ => {}
                    }
                }
                true
            },
            &mut || Ok(neutral_control()),
            Composite {
                video: CompositeVideo::Transcode {
                    codec,
                    width,
                    height,
                },
                source,
                fps: FPS,
                bit_rate,
                end_us,
                overlay: Some(view),
                options: TranscodeOptions {
                    observer: Some(&observer),
                    generation,
                    nv12: session.nv12(),
                    place: session.place(),
                    ..options
                },
            },
        );
        if let Some(level) = observer.last.borrow().level
            && result.is_ok()
            && codec == TranscodeCodec::H264
            && source == CompositeSource::Play
        {
            session.proved(level);
        }
        session.recorder.segment_finished(end_us - start_us);
        let encoder = observer.last.borrow().encoder;
        session.recorder.running(None, transcode_component(encoder));
        let failure = observer.failure();
        (result.map(|_| ()), ts, session.recorder.report(), failure)
    }
    fn notices(count: usize) -> Arc<overlay::Hub> {
        let hub = Arc::new(overlay::Hub::default());
        hub.set(notice_model(count, "80%"));
        hub
    }
    /// A corner toast, then one or two operation cards at the far edge.
    fn notice_model(count: usize, volume: &str) -> overlay::Model {
        // Operations of one label would share a card.
        let entry = |key: &str, label: &str, value: &str| overlay::Feedback {
            key: key.into(),
            kind: None,
            label: label.into(),
            value: value.into(),
            expires_at_ms: u64::MAX,
        };
        overlay::Model {
            toast: (count > 0).then(|| overlay::Toast {
                key: "toast".into(),
                label: "新点歌".into(),
                title: "性能基线 Baseline ベースライン".into(),
                expires_at_ms: u64::MAX,
            }),
            feedback: [
                entry("volume", "音量", volume),
                entry("pitch", "升降调", "+2"),
            ]
            .into_iter()
            .take(count.saturating_sub(1))
            .collect(),
            ..Default::default()
        }
    }

    /// Also the repeatable baseline of this path: `BILIKARA_BASELINE_VIDEO`,
    /// `_AUDIO`, `_SIZE` (1280x720) and `_SECONDS` measure a real song, and
    /// every run prints one JSON line. See docs/cast-media-output.md.
    #[test]
    #[ignore = "requires the same-build cast companion"]
    fn pipeline_facts_describe_a_real_transcode_without_changing_it() {
        let probe = media::probe().unwrap();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures");
        let input = |name: &str, fixture: &str| {
            std::env::var_os(name).map_or_else(|| fixtures.join(fixture), Into::into)
        };
        let video = input("BILIKARA_BASELINE_VIDEO", "keyframes-30s.mp4");
        let audio = input("BILIKARA_BASELINE_AUDIO", "audio-30s.m4a");
        let real = std::env::var_os("BILIKARA_BASELINE_VIDEO").is_some();
        let size = std::env::var("BILIKARA_BASELINE_SIZE").ok().and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        });
        let size = size.unwrap_or(if real { (1280, 720) } else { (320, 180) });
        let seconds = std::env::var("BILIKARA_BASELINE_SECONDS")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(4);
        let regional = std::env::var_os("BILIKARA_CAST_LAYERS").is_none_or(|v| v != "off");
        for (count, script) in [
            (0, Script::Still),
            (1, Script::Still),
            (3, Script::Still),
            (3, Script::Changing),
            (3, Script::Moving),
        ] {
            let changing = script != Script::Still;
            let run = |timing, regional| {
                let begun = Instant::now();
                let (result, ts, report, failure) = measured(
                    &probe,
                    (
                        TranscodeCodec::Mpeg2,
                        CompositeSource::Play,
                        [&video, &audio],
                    ),
                    size,
                    (0, seconds * 1_000_000),
                    (count, script),
                    (timing, regional),
                    Switches::default(),
                );
                result.unwrap();
                assert_eq!(failure, None);
                (ts, report, begun.elapsed())
            };
            let (ts, report, elapsed) = run(true, regional);
            println!(
                "BASELINE {}",
                serde_json::json!({
                    "notices": count, "script": format!("{script:?}").to_lowercase(), "size": [size.0, size.1], "media_ms": seconds * 1000,
                    "wall_ms": elapsed.as_millis() as u64, "profile": if cfg!(debug_assertions) {"debug"} else {"release"},
                    "report": report,
                })
            );
            assert_copies(&report, size);
            assert!(report.frame_faults.is_empty(), "{:?}", report.frame_faults);
            assert_eq!(report.frame_storage, Some("cpu_planes"));
            assert!(report.newest_decoded_us >= report.newest_sent_us);
            if script == Script::Moving {
                // The toast takes 15 pictures in and 15 out, half a second each;
                // the cards move within those.
                assert_eq!(report.counters.overlay_updates, 30);
            } else if changing {
                assert!(report.counters.overlay_updates > 5);
            } else {
                assert_eq!(report.counters.overlay_updates, u64::from(count > 0));
            }
            assert!(report.timings["encode"].unwrap().steady.unwrap().samples > 0);
            assert!(report.timings["decode"].unwrap().startup.unwrap().samples > 0);
            assert_eq!(report.timings["compose"].is_some(), count > 0);
            assert_eq!(report.timings["overlay_raster"].is_some(), count > 0);
            assert_eq!(report.timings["submit"], None);
            assert!(report.input.unwrap().width > 0);
            assert_eq!(report.decoder.unwrap().acceleration, "software");
            if !real {
                assert_eq!(report.counters.frames, seconds as u64 * 30);
                assert_eq!(report.counters.unexpected_drops, 0);
                assert_eq!(report.encoded_fps_milli, Some(30_000));
                let (untimed, silent, _) = run(false, true);
                assert!(ts == untimed, "measuring must not change one byte");
                let (whole, full, _) = run(true, false);
                assert!(ts == whole, "regions must not change one byte");
                if count > 1 {
                    let (few, all) = (report.counters, full.counters);
                    assert!(few.overlay_pixels * 4 < all.overlay_pixels);
                    assert!(few.blended_pixels.unwrap() * 4 < all.blended_pixels.unwrap());
                }
                assert!(silent.timings.values().all(Option::is_none));
                assert_eq!(silent.counters.frames, report.counters.frames);
                assert_eq!(
                    silent.counters.copies.get(CopyKind::Picture),
                    report.counters.copies.get(CopyKind::Picture),
                    "stopping the clocks does not stop the counting"
                );
            }
        }
        // Media the companion cannot read is named as such, not as a codec.
        let (result, ts, _, failure) = measured(
            &probe,
            (
                TranscodeCodec::Mpeg2,
                CompositeSource::Play,
                [&audio, &audio],
            ),
            size,
            (0, 1_000_000),
            (0, Script::Still),
            (true, true),
            Switches::default(),
        );
        assert!(result.is_err() && ts.is_empty());
        assert_eq!(failure.unwrap().kind, FailureKind::Source);
        if real {
            return;
        }
        // Every way a picture reaches the encoder, with the copies it needs:
        // scaled into its own buffer, shown as decoded, held, or black. Only
        // blending into a picture the decoder still reads copies it first.
        let decoded = (160, 90);
        for (source, size, notices, copied) in [
            (CompositeSource::Play, (320, 180), 3, 0),
            (CompositeSource::Play, decoded, 0, 0),
            (CompositeSource::Play, decoded, 3, 60),
            (CompositeSource::Hold, decoded, 3, 1),
            (CompositeSource::Hold, (320, 180), 3, 0),
            (CompositeSource::Blank, (320, 180), 3, 1),
        ] {
            let run = |timing| {
                let (result, ts, report, failure) = measured(
                    &probe,
                    (TranscodeCodec::Mpeg2, source, [&video, &audio]),
                    size,
                    (0, 2_000_000),
                    (notices, Script::Still),
                    (timing, true),
                    Switches::default(),
                );
                result.unwrap();
                assert_eq!(failure, None);
                (ts, report)
            };
            let ((ts, report), (untimed, _)) = (run(true), run(false));
            let case = (source, size, notices);
            assert!(ts == untimed, "measuring changed {case:?}");
            assert_copies(&report, size);
            assert_eq!(report.counters.frames, 60, "{case:?}");
            let copies = report.counters.copies;
            assert_eq!(
                copies.get(CopyKind::Picture).unwrap().count,
                copied,
                "{case:?}"
            );
            let overlay = copies.get(CopyKind::Overlay).map_or(0, |c| c.bytes);
            assert_eq!(overlay, report.counters.overlay_pixels * 4, "{case:?}");
            assert!(report.frame_faults.is_empty(), "{case:?}");
            assert_eq!(report.input.is_none(), source == CompositeSource::Blank);
            let output = report.output.unwrap();
            assert_eq!((output.width, output.height), size);
            assert_eq!(output.range, Some("limited"));
            assert_eq!(report.newest_sent_us, Some(1_966_667), "{case:?}");
        }
    }

    #[test]
    #[ignore = "requires the same-build cast companion"]
    fn an_nv12_encoder_input_is_named_and_changes_no_sample() {
        let probe = media::probe().unwrap();
        let system = StandIn(&probe);
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures");
        let inputs = ["keyframes-30s.mp4", "audio-30s.m4a"].map(|name| fixtures.join(name));
        let run = |source, mf_nv12| {
            let (result, ts, report, failure) = measured(
                &probe,
                (TranscodeCodec::H264, source, [&inputs[0], &inputs[1]]),
                (160, 90),
                (0, 1_000_000),
                (2, Script::Still),
                (true, true),
                Switches {
                    mf_nv12,
                    ..Default::default()
                },
            );
            result.unwrap();
            assert_eq!(failure, None);
            (ts, report)
        };
        let layout = |r: &telemetry::Report| r.output.as_ref().unwrap().pixel_format.unwrap();
        let encoder = |r: &telemetry::Report| r.encoder.as_ref().unwrap().name.clone();
        system.accept(StandIn::HARDWARE_NV12 | StandIn::HARDWARE_I420 | StandIn::SOFTWARE_I420);
        for (source, composed) in [
            (CompositeSource::Play, 30),
            (CompositeSource::Hold, 1),
            (CompositeSource::Blank, 1),
        ] {
            let ((planar, before), (ts, after)) = (run(source, false), run(source, true));
            assert!(ts == planar, "{source:?}: the layout changed a sample");
            assert_eq!((layout(&before), layout(&after)), ("yuv420p", "nv12"));
            assert_eq!(encoder(&after), "media_foundation_hardware");
            assert_eq!(before.timings["submit"], None);
            let submit = after.timings["submit"].unwrap();
            let samples = submit.startup.unwrap().samples;
            assert_eq!(samples, composed, "a still picture is rearranged once");
            let copies = |r: &telemetry::Report, kind| r.counters.copies.get(kind).unwrap();
            assert_eq!(
                copies(&after, CopyKind::Picture).bytes,
                copies(&before, CopyKind::Picture).bytes + composed * 160 * 45
            );
            assert_eq!(copies(&after, CopyKind::EncoderInput).count, 30);
            assert_eq!(after.system_copies, Some("unknown"));
        }
        // The case behind the switch: hardware that lists nothing but NV12.
        system.accept(StandIn::HARDWARE_NV12 | StandIn::SOFTWARE_I420);
        let (silent, chosen) = (
            run(CompositeSource::Play, false).1,
            run(CompositeSource::Play, true).1,
        );
        assert_eq!(encoder(&silent), "media_foundation_software");
        assert_eq!(encoder(&chosen), "media_foundation_hardware");
    }

    /// A moving song through the test companion's stand-ins, at a level or
    /// from the best one down.
    fn laddered(
        probe: &LibavMetadataProbe,
        (gpu, level): (bool, Option<Level>),
    ) -> (
        Result<(), ProbeError>,
        Vec<u8>,
        telemetry::Report,
        Option<Failure>,
    ) {
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures");
        let inputs = ["keyframes-30s.mp4", "audio-30s.m4a"].map(|name| fixtures.join(name));
        measured(
            probe,
            (
                TranscodeCodec::H264,
                CompositeSource::Play,
                [&inputs[0], &inputs[1]],
            ),
            (240, 136),
            (0, 2_000_000),
            // Entering cards change small parts of the overlay.
            (3, Script::Moving),
            (true, true),
            Switches {
                gpu,
                mf_nv12: true,
                level,
            },
        )
    }

    /// The whole way of a picture at every level: request, companion, muxer
    /// and report. The GPU and the encoder are stand-ins, so this says nothing
    /// about a real driver.
    #[test]
    #[ignore = "requires the same-build cast companion"]
    fn a_gpu_composed_song_is_reported_and_keeps_every_byte() {
        let probe = media::probe().unwrap();
        let system = StandIn(&probe);
        system.accept(StandIn::EVERY);
        let opened = system.gpu(StandIn::FINE, 0);
        let (result, memory, before, _) = laddered(&probe, (false, None));
        result.unwrap();
        assert_eq!(before.gpu_api, None);
        assert_eq!(before.level, Some("cpu_hw_encode"));
        assert_eq!(before.level_steps, []);
        assert_eq!(system.gpu(StandIn::FINE, 0), opened, "off means untouched");

        for level in Level::ALL {
            let (result, ts, report, failure) = laddered(&probe, (true, Some(level)));
            result.unwrap();
            assert_eq!(failure, None);
            assert!(ts == memory, "{level:?}: the same pictures and stream");
            assert_eq!(report.level, Some(level.name()));
            assert_eq!(report.level_steps, []);
            assert!(report.frame_faults.is_empty(), "{:?}", report.frame_faults);
            let hardware = level.decodes_in_hardware();
            let textures = matches!(level, Level::GpuFull | Level::GpuUpload);
            assert_eq!(
                report.decoder.as_ref().unwrap().acceleration,
                if hardware { "hardware" } else { "software" }
            );
            assert_eq!(
                report.frame_storage,
                Some(if hardware {
                    "d3d11_texture"
                } else {
                    "cpu_planes"
                })
            );
            let input = report.input.as_ref().unwrap();
            assert_eq!((input.width, input.height), (160, 90));
            assert_eq!(input.stored.is_some(), hardware, "a texture is larger");
            // What a level costs is counted where it happens and nowhere else.
            let copies = report.counters.copies;
            let count = |kind| copies.get(kind).map(|total| total.count);
            if !level.uses_gpu() {
                assert_eq!((report.gpu_api, report.gpu_adapter), (None, None));
                assert_eq!(count(CopyKind::PictureUpload), None);
                assert_eq!(count(CopyKind::EncoderInput), Some(60));
                continue;
            }
            assert_eq!(report.gpu_api, Some("d3d11_warp"));
            assert_eq!(report.gpu_adapter, Some([0x1414, 0x8c]));
            let [up, back] = [!hardware, !textures].map(|copied| Some(u64::from(copied) * 60));
            assert_eq!(count(CopyKind::Picture), up, "chroma for the upload");
            assert_eq!(count(CopyKind::PictureUpload), up);
            assert_eq!(count(CopyKind::PictureReadback), back);
            assert_eq!(count(CopyKind::PictureGpu), Some(60));
            assert_eq!(count(CopyKind::EncoderInput), back.filter(|n| *n > 0));
            assert!(copies.get(CopyKind::OverlayUpload).unwrap().bytes > 0);
            assert_eq!(report.system_copies, Some("unknown"));
            for (stage, timed) in [
                ("overlay_upload", true),
                ("compose", true),
                ("gpu_wait", true),
                ("encode", true),
                ("picture_upload", !hardware),
                ("picture_readback", !textures),
                ("scale", false),
                ("submit", false),
            ] {
                assert_eq!(report.timings[stage].is_some(), timed, "{level:?} {stage}");
            }
        }
    }

    /// Whatever part is missing or breaks before the first packet, only that
    /// part is replaced, nobody hears of it and no byte changes.
    #[test]
    #[ignore = "requires the same-build cast companion"]
    fn a_failing_part_is_replaced_before_anything_is_published() {
        use Level::*;
        let probe = media::probe().unwrap();
        let system = StandIn(&probe);
        system.accept(StandIn::EVERY);
        let (result, memory, _, _) = laddered(&probe, (false, None));
        result.unwrap();
        let no_textures = StandIn::EVERY & !StandIn::TEXTURE;
        const LOST: &str = "device_lost";
        /// First level, encoders, fault, and what has to happen.
        type Way = (
            Option<Level>,
            u32,
            u32,
            &'static [(Level, &'static str, Level)],
        );
        #[rustfmt::skip]
        let cases: &[Way] = &[
            (None, StandIn::EVERY, StandIn::DECODER_FALLS_BACK, &[(GpuFull, "decoder", GpuUpload)]),
            (None, no_textures, StandIn::FINE, &[(GpuFull, "encoder_texture", GpuReadback)]),
            // Both are missing: nobody measured the fourth level, a test asks for it.
            (None, no_textures, StandIn::DECODER_FALLS_BACK,
                &[(GpuFull, "decoder", GpuUpload), (GpuUpload, "encoder_texture", CpuHardwareEncode)]),
            (Some(GpuFull), no_textures, StandIn::DECODER_FALLS_BACK,
                &[(GpuFull, "decoder", GpuUpload), (GpuUpload, "encoder_texture", GpuCompose)]),
            (Some(GpuReadback), StandIn::EVERY, StandIn::DECODER_FALLS_BACK, &[(GpuReadback, "decoder", GpuCompose)]),
            (None, StandIn::EVERY, StandIn::ABSENT, &[(GpuFull, "unavailable", CpuHardwareEncode)]),
            // A device that works again, and one that does not.
            (None, StandIn::EVERY, StandIn::DEVICE_LOST | StandIn::ONCE, &[(GpuFull, LOST, GpuFull)]),
            (None, StandIn::EVERY, StandIn::DEVICE_LOST, &[(GpuFull, LOST, GpuFull), (GpuFull, LOST, CpuHardwareEncode)]),
            (Some(GpuReadback), StandIn::EVERY, StandIn::READBACK_LOST | StandIn::ONCE, &[(GpuReadback, LOST, GpuReadback)]),
            (Some(GpuUpload), StandIn::EVERY, StandIn::UPLOAD_LOST, &[(GpuUpload, LOST, GpuUpload), (GpuUpload, LOST, CpuHardwareEncode)]),
            (Some(GpuCompose), StandIn::EVERY, StandIn::NO_MEMORY,
                &[(GpuCompose, "resources", GpuCompose), (GpuCompose, "resources", CpuHardwareEncode)]),
            (None, StandIn::EVERY, StandIn::NEVER_DONE,
                &[(GpuFull, "device_timeout", GpuFull), (GpuFull, "device_timeout", CpuHardwareEncode)]),
            // Another adapter has what the first one lacks.
            (None, StandIn::EVERY, StandIn::DECODER_FALLS_BACK | StandIn::TWO, &[(GpuFull, "decoder", GpuFull)]),
            (None, StandIn::EVERY, StandIn::ABSENT | StandIn::TWO, &[(GpuFull, "unavailable", GpuFull)]),
            (None, no_textures, StandIn::FINE | StandIn::TWO, &[(GpuFull, "encoder_texture", GpuFull)]),
            (None, StandIn::EVERY, StandIn::DEVICE_LOST | StandIn::TWO, &[(GpuFull, LOST, GpuFull), (GpuFull, LOST, GpuFull)]),
            // The hardware encoder opens and gives nothing.
            (None, StandIn::EVERY, StandIn::ENCODER_BREAKS,
                &[(GpuFull, "encoder_texture", GpuReadback), (GpuReadback, "encoder_failed", CpuSoftwareEncode)]),
            (None, StandIn::EVERY, StandIn::ENCODER_STALLS,
                &[(GpuFull, "encoder_stalled", GpuReadback), (GpuReadback, "encoder_stalled", CpuSoftwareEncode)]),
            (Some(CpuHardwareEncode), StandIn::EVERY, StandIn::ENCODER_BREAKS, &[(CpuHardwareEncode, "encoder_failed", CpuSoftwareEncode)]),
            // There is none at all.
            (None, StandIn::SOFTWARE_I420, StandIn::FINE, &[
                (GpuFull, "encoder_texture", GpuReadback), (GpuReadback, "encoder_refused", CpuHardwareEncode),
                (CpuHardwareEncode, "no_hardware_encoder", CpuSoftwareEncode),
            ]),
        ];
        for (level, encoders, fault, steps) in cases {
            system.accept(*encoders);
            system.gpu(*fault, 0);
            let (result, ts, report, failure) = laddered(&probe, (true, *level));
            let taken: Vec<_> = report
                .level_steps
                .iter()
                .map(|step| (step.from, step.cause, step.to))
                .collect();
            let expected: Vec<_> = steps
                .iter()
                .map(|(from, cause, to)| (from.name(), *cause, to.name()))
                .collect();
            assert_eq!(taken, expected, "{level:?} {encoders} {fault}: {failure:?}");
            result.unwrap();
            assert_eq!(failure, None);
            assert!(ts == memory, "{expected:?}");
            let ran = steps.last().unwrap().2;
            assert_eq!(report.level, Some(ran.name()));
            assert!(report.frame_faults.is_empty(), "{:?}", report.frame_faults);
            assert_eq!(
                report.level_steps[0].lacks,
                (*fault & 255 == StandIn::ABSENT).then_some("shaders")
            );
            // The step says whose failure it was, the report who worked.
            let changed = *fault & StandIn::TWO != 0;
            let last = report.level_steps.last().unwrap();
            assert_eq!(last.to_second_adapter, changed);
            if changed {
                assert_eq!(report.gpu_adapter, Some([0x1414, 0x8d]));
            }
            // It names the adapter wherever one was at work, and only there.
            for (step, (from, ..)) in report.level_steps.iter().zip(*steps) {
                let vendor = step.adapter.map(|ids| ids[0]);
                assert_eq!(vendor, from.uses_gpu().then_some(0x1414), "{expected:?}");
            }
            assert_eq!(
                report.encoder.unwrap().name,
                if ran == CpuSoftwareEncode {
                    "media_foundation_software"
                } else {
                    "media_foundation_hardware"
                }
            );
        }
    }

    /// Once somebody has seen the song, its failure is typed and never the
    /// song's own; the next attempt already has its level.
    #[test]
    #[ignore = "requires the same-build cast companion"]
    fn a_part_that_breaks_in_mid_song_is_a_typed_failure() {
        use Level::*;
        let probe = media::probe().unwrap();
        let system = StandIn(&probe);
        system.accept(StandIn::EVERY);
        let (result, memory, _, _) = laddered(&probe, (false, None));
        result.unwrap();
        let (gpu, encoder) = (CodecSide::Pipeline, CodecSide::Encoder);
        for (fault, kind, side, cause, to) in [
            (
                StandIn::DEVICE_LOST,
                FailureKind::GpuContextLost,
                gpu,
                "device_lost",
                GpuFull,
            ),
            (
                StandIn::NEVER_DONE,
                FailureKind::GpuContextLost,
                gpu,
                "device_timeout",
                GpuFull,
            ),
            (
                StandIn::NO_MEMORY,
                FailureKind::Resources,
                gpu,
                "resources",
                GpuFull,
            ),
            (
                StandIn::ENCODER_BREAKS,
                FailureKind::Initialization,
                encoder,
                "encoder_failed",
                GpuReadback,
            ),
        ] {
            system.gpu(fault, 20);
            let (result, ts, report, failure) = laddered(&probe, (true, None));
            assert!(result.is_err());
            assert!(!ts.is_empty() && memory.starts_with(&ts), "{cause}");
            let failure = failure.unwrap();
            assert_eq!((failure.kind, failure.side), (kind, side), "{cause}");
            let steps = &report.level_steps;
            assert_eq!(steps.len(), 1, "{steps:?}");
            assert_eq!((steps[0].cause, steps[0].to), (cause, to.name()));
        }
    }
    /// Test pattern songs of three seconds, H.264 with reordered pictures.
    /// `BILIKARA_TEST_SONGS` names a directory that already has them, for
    /// machines without a fixture FFmpeg.
    const SONGS: [(&str, &str, &str); 2] = [
        // Padded decoder rows with matching size, then bars and full range.
        ("1080p", "testsrc2=s=1920x1080:r=30:d=3", "yuv420p"),
        ("4x3-full-range", "testsrc2=s=960x720:r=30:d=3", "yuvj420p"),
    ];
    fn song(directory: &std::path::Path, (name, source, format): (&str, &str, &str)) {
        let song = directory.join("song.mp4");
        if let Some(songs) = std::env::var_os("BILIKARA_TEST_SONGS") {
            let ready = std::path::Path::new(&songs).join(format!("{name}.mp4"));
            std::fs::copy(ready, song).expect("a prepared song");
            return;
        }
        let ffmpeg =
            std::env::var_os("BILIKARA_TEST_FIXTURE_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
        let status = std::process::Command::new(ffmpeg)
            .args(["-nostdin", "-hide_banner", "-v", "error", "-y"])
            .args(["-f", "lavfi", "-i", source])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-bf", "2"])
            .args(["-pix_fmt", format])
            .arg(song)
            .status()
            .expect("test fixture FFmpeg");
        assert!(status.success(), "fixture FFmpeg with libx264");
    }
    /// The pictures of a stream as planar samples, one after another.
    fn shown(
        probe: &LibavMetadataProbe,
        stream: &std::path::Path,
        (width, height): (u32, u32),
    ) -> Vec<u8> {
        type Pictures =
            unsafe extern "C" fn(*const std::ffi::c_char, u32, u32, *mut u8, u64) -> i32;
        let path = std::ffi::CString::new(stream.to_str().unwrap()).unwrap();
        let size = (width * height * 3 / 2) as usize;
        let mut pictures = vec![0; 100 * size];
        // SAFETY: only the same-build test companion exports it, and it writes
        // no more than the given number of bytes.
        let count = unsafe {
            let read: Pictures = std::mem::transmute(probe.test_symbol(c"bm_test_pictures_v1"));
            read(
                path.as_ptr(),
                width,
                height,
                pictures.as_mut_ptr(),
                pictures.len() as u64,
            )
        };
        assert!((1..=100).contains(&count), "{stream:?}: {count}");
        pictures.truncate(count as usize * size);
        pictures
    }
    /// Writes `copy`, whose pictures are those that this system's own decoder
    /// hands over, without compression. False where it has none: then they are
    /// the software decoder's.
    fn platform_song(
        probe: &LibavMetadataProbe,
        song: &std::path::Path,
        copy: &std::path::Path,
    ) -> bool {
        type Copy = unsafe extern "C" fn(*const std::ffi::c_char, *const std::ffi::c_char) -> i32;
        let paths = [song, copy].map(|p| std::ffi::CString::new(p.to_str().unwrap()).unwrap());
        // SAFETY: only the same-build test companion exports it.
        let result = unsafe {
            let write: Copy = std::mem::transmute(probe.test_symbol(c"bm_test_platform_song_v1"));
            write(paths[0].as_ptr(), paths[1].as_ptr())
        };
        assert!(result >= 0, "{song:?}: {result}");
        result == 1
    }
    /// Where notices blur what is behind them once they stand still.
    fn panels_of(count: usize, (width, height): (u32, u32)) -> Vec<[u32; 4]> {
        use crate::experimental_libav::live_audio::{OverlayRegions, OverlaySource};
        let view = overlay::View::new(notices(count), Arc::new(|_| None), width, height);
        let mut regions = OverlayRegions::default();
        let mut rgba = vec![0; (width * height * 4) as usize];
        view.read(&mut 0, &mut rgba, width, height, &mut regions)
            .unwrap();
        let panels = &regions.panel[..regions.panels as usize];
        assert_eq!(panels.len(), count);
        panels.iter().map(|panel| panel.area).collect()
    }
    /// The largest difference between two samples, inside `areas` and
    /// elsewhere, of planar 4:2:0 pictures.
    fn worst(a: &[u8], b: &[u8], (width, height): (u32, u32), areas: &[[u32; 4]]) -> [u8; 2] {
        assert_eq!(a.len(), b.len());
        let luma = (width * height) as usize;
        let mut worst = [0; 2];
        for (n, (a, b)) in a.iter().zip(b).enumerate().filter(|(_, (a, b))| a != b) {
            let at = n % (luma * 3 / 2);
            let (at, row, scale) = match at.checked_sub(luma) {
                None => (at, width, 1),
                Some(chroma) => (chroma % (luma / 4), width / 2, 2),
            };
            let (x, y) = (at as u32 % row * scale, at as u32 / row * scale);
            let inside = (areas.iter())
                .any(|[ax, ay, w, h]| (*ax..ax + w).contains(&x) && (*ay..ay + h).contains(&y));
            let slot = &mut worst[usize::from(!inside)];
            *slot = (*slot).max(a.abs_diff(*b));
        }
        worst
    }
    /// How far pictures are from the composed ones, in levels: the mean over
    /// all samples and the 16x16 block whose mean is furthest off, with its
    /// place in its plane and both means.
    #[derive(Debug, Default)]
    struct Distance {
        mean: f64,
        block: f64,
        picture: usize,
        plane: &'static str,
        place: (usize, usize),
        means: (f64, f64),
    }
    impl std::fmt::Display for Distance {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(
                f,
                "mean={:.3} worst-block={:.3} at picture {} plane {} x,y {:?}: composed {:.1}, shown {:.1}",
                self.mean,
                self.block,
                self.picture,
                self.plane,
                self.place,
                self.means.0,
                self.means.1
            )
        }
    }
    fn distance(composed: &[u8], shown: &[u8], (width, height): (u32, u32)) -> Distance {
        assert_eq!(composed.len(), shown.len(), "pictures");
        let (width, height) = (width as usize, height as usize);
        let planes = [
            ("Y", 0, width, height),
            ("U", width * height, width / 2, height / 2),
            ("V", width * height * 5 / 4, width / 2, height / 2),
        ];
        let (mut total, mut count) = (0u64, 0u64);
        let mut worst = Distance::default();
        let size = width * height * 3 / 2;
        for (picture, (composed, shown)) in
            composed.chunks(size).zip(shown.chunks(size)).enumerate()
        {
            for (plane, start, w, h) in planes {
                for y in (0..h / 16 * 16).step_by(16) {
                    for x in (0..w / 16 * 16).step_by(16) {
                        let mut sums = [0u32; 2];
                        for row in y..y + 16 {
                            let at = start + row * w + x;
                            for (a, b) in composed[at..at + 16].iter().zip(&shown[at..at + 16]) {
                                sums[0] += u32::from(*a);
                                sums[1] += u32::from(*b);
                                total += u64::from(a.abs_diff(*b));
                            }
                        }
                        count += 256;
                        let means = (f64::from(sums[0]) / 256., f64::from(sums[1]) / 256.);
                        let block = (means.0 - means.1).abs();
                        if block > worst.block {
                            worst = Distance {
                                mean: 0.,
                                block,
                                picture,
                                plane,
                                place: (x, y),
                                means,
                            };
                        }
                    }
                }
            }
        }
        worst.mean = total as f64 / count as f64;
        worst
    }
    #[test]
    fn the_worst_block_is_named_where_it_is() {
        const SIZE: usize = 64 * 48 * 3 / 2;
        let composed = vec![100u8; SIZE * 3];
        let mut other = composed.clone();
        assert_eq!(distance(&composed, &other, (64, 48)).block, 0.);
        // One block of V in the second picture, and less in the third's Y.
        let v = 64 * 48 * 5 / 4;
        for row in 0..16 {
            other[SIZE + v + row * 32 + 16..][..16].fill(107);
            other[SIZE * 2 + row * 64..][..16].fill(104);
        }
        let found = distance(&composed, &other, (64, 48));
        assert_eq!(
            (found.block, found.picture, found.plane, found.place),
            (7., 1, "V", (16, 0))
        );
        assert_eq!(found.means, (100., 107.));
        let samples = 3. * f64::from(64 * 48 + 2 * 32 * 16);
        assert!((found.mean - 256. * 11. / samples).abs() < 1e-9);
    }

    /// How a song was really composed, by what the report counted: the decoder,
    /// the way in and the way out of the GPU, and the encoder.
    fn level_that_ran(report: &telemetry::Report) -> &'static str {
        let moved = |kind| {
            report
                .counters
                .copies
                .get(kind)
                .is_some_and(|c| c.count > 0)
        };
        let hardware_encoder = report
            .encoder
            .as_ref()
            .is_some_and(|encoder| encoder.acceleration == "hardware");
        match (
            report.gpu_api.is_some(),
            moved(CopyKind::PictureUpload),
            moved(CopyKind::PictureReadback),
        ) {
            (true, false, false) => "gpu_full",
            (true, false, true) => "gpu_readback",
            (true, true, false) => "gpu_upload",
            (true, true, true) => "gpu_compose",
            _ if hardware_encoder => "cpu_hw_encode",
            _ => "cpu_sw_encode",
        }
    }

    /// The same song through what this machine really has, with the GPU
    /// switched off and on. `BILIKARA_CAST_GPU_LEVEL` starts lower than the
    /// best way and `BILIKARA_TEST_EXPECT_LEVEL` names the one that must have
    /// run. The encoder is chosen as the product chooses it, so a machine
    /// without a usable one shows the way back instead. A virtual machine's
    /// result says nothing about speed or real devices.
    #[test]
    #[ignore = "requires the same-build cast companion and fixture FFmpeg"]
    fn a_real_gpu_shows_the_same_song_as_system_memory() {
        // The rate a receiver gets, and one at which an encoder leaves the
        // pictures nearly alone. Limits in levels out of 255, for the latter.
        const PUBLISHED: u32 = 7_500_000;
        const AMPLE: u32 = 40_000_000;
        const MEAN: f64 = 1.5;
        const BLOCK: f64 = 6.;
        const SIZE: (u32, u32) = (1280, 720);
        const PICTURE: usize = 1280 * 720 * 3 / 2;
        let probe = media::probe().unwrap();
        let expected = std::env::var("BILIKARA_TEST_EXPECT_LEVEL").ok();
        // Whatever a failure leaves here explains it.
        let directory = std::env::var_os("BILIKARA_TEST_STREAMS").map_or_else(
            || std::env::temp_dir().join(format!("bilikara-real-gpu-{}", std::process::id())),
            std::path::PathBuf::from,
        );
        std::fs::create_dir_all(&directory).unwrap();
        let audio = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures/audio-30s.m4a");
        // Read, because a test may be told where to start.
        let mut on = Switches::read();
        (on.gpu, on.mf_nv12) = (true, true);
        let stop = AtomicBool::new(false);
        let session = Session::with_switches(telemetry::Recorder::new(false), on);
        let kinds = probe.composite_kinds();
        let plan = confirm_plan(
            plan(kinds, None).unwrap(),
            kinds,
            true,
            Quality::default(),
            &stop,
            |plan| {
                h264_usable(&session, |switches| {
                    probe_transcode(&probe, plan, &stop, switches)
                })
            },
        )
        .unwrap();
        let Video::Transcode(codec) = plan.video else {
            panic!("no platform compositor in this test");
        };
        println!(
            "REAL-GPU encoder={} fallback={:?}",
            plan.encoder(),
            plan.fallback
        );
        let system = StandIn(&probe);
        let shown = |stream: &std::path::Path| shown(&probe, stream, SIZE);
        for source in SONGS {
            let name = source.0;
            song(&directory, source);
            let video = directory.join("song.mp4");
            let run_song = |video: &std::path::Path, codec, bit_rate, source, notices, how| {
                measured_at(
                    &probe,
                    (codec, source, [video, &audio]),
                    SIZE,
                    (0, 3_000_000, bit_rate),
                    (notices, Script::Still),
                    (true, true),
                    how,
                )
            };
            let run = |codec, bit_rate, source, notices, how| {
                run_song(&video, codec, bit_rate, source, notices, how)
            };
            let switched = |switches: Switches| {
                let options = TranscodeOptions {
                    stall_ms: 5_000,
                    ..Default::default()
                };
                (switches, options)
            };
            let keep = |name: &str, ts: &[u8]| {
                let path = directory.join(format!("{name}.ts"));
                std::fs::write(&path, ts).unwrap();
                path
            };

            // First without compression: an encoder of the test library
            // writes every sample as it is. The real decoder and the real GPU
            // must give the very bytes that system memory does.
            let play = |rate, switches| {
                let (result, ts, report, failure) =
                    run(codec, rate, CompositeSource::Play, 3, switched(switches));
                result.unwrap();
                assert_eq!(failure, None, "{name}");
                assert!(report.frame_faults.is_empty(), "{:?}", report.frame_faults);
                assert_eq!(report.counters.frames, 90);
                (ts, report)
            };
            let exact = |video: &std::path::Path, switches| {
                system.accept(StandIn::EVERY);
                let (result, ts, report, failure) = run_song(
                    video,
                    TranscodeCodec::H264,
                    PUBLISHED,
                    CompositeSource::Play,
                    3,
                    switched(switches),
                );
                system.accept(0);
                result.unwrap();
                assert_eq!(failure, None, "{name}");
                (ts, report)
            };
            let (composed, _) = exact(&video, Switches::default());
            let reference = shown(&keep("exact-memory", &composed));
            assert_eq!(reference.len(), 90 * PICTURE);
            let (ts, uncompressed) = exact(&video, on);
            // Some systems convert what their decoder hands over: the virtual
            // Macs of GitHub resample the chroma. Memory composes the same
            // pictures, so that only the composition is compared.
            let hardware = (uncompressed.decoder.as_ref())
                .is_some_and(|decoder| decoder.acceleration == "hardware");
            let delivered = directory.join("delivered.mp4");
            let platform = platform_song(&probe, &video, &delivered);
            let given = exact(&delivered, Switches::default()).0;
            println!(
                "REAL-GPU {name} platform decoder={platform} exact={}",
                given == composed
            );
            assert!(platform || given == composed, "the copy keeps every sample");
            assert!(platform || !hardware);
            let expected_ts = if hardware { given } else { composed };
            let gpu_reference = shown(&keep("exact-delivered", &expected_ts));
            println!(
                "REAL-GPU {name} what the decoder changed: {}",
                distance(&reference, &gpu_reference, SIZE)
            );
            println!(
                "REAL-GPU {name} uncompressed: level={} api={:?} steps={:?} equal={}",
                level_that_ran(&uncompressed),
                uncompressed.gpu_api,
                uncompressed.level_steps,
                ts == expected_ts
            );
            let panels = panels_of(3, SIZE);
            if ts != expected_ts {
                // The blur behind a panel is worked out in floating point.
                let gpu = shown(&keep("exact-switched-on", &ts));
                let [inside, outside] = worst(&gpu_reference, &gpu, SIZE, &panels);
                println!("REAL-GPU {name} worst sample: panels={inside} elsewhere={outside}");
                assert!(
                    inside <= 1 && outside == 0,
                    "{name}: composed differently: {}",
                    distance(&gpu_reference, &gpu, SIZE)
                );
            }
            drop((ts, expected_ts));
            // The song and the compressed streams are enough to repeat this.
            for name in ["exact-memory.ts", "exact-delivered.ts", "delivered.mp4"] {
                std::fs::remove_file(directory.join(name)).unwrap();
            }

            // Then through the encoder that the product picks. Both ways are
            // measured against the composed pictures, so that a difference
            // has a side, and once more to see how much the encoder varies.
            let mut kept = None;
            for rate in [PUBLISHED, AMPLE] {
                let (memory, before) = play(rate, Switches::default());
                assert_eq!((before.gpu_api, before.level_steps.len()), (None, 0));
                assert_eq!(before.frame_storage, Some("cpu_planes"));
                let (again, _) = play(rate, Switches::default());
                let (ts, report) = play(rate, on);
                let mbit = rate / 1_000_000;
                println!("REAL-GPU {name} memory {}", serde_json::json!(before));
                println!("REAL-GPU {name} switched on {}", serde_json::json!(report));
                let [memory_shown, again_shown, gpu_shown] = [
                    ("memory", &memory),
                    ("memory-again", &again),
                    ("switched-on", &ts),
                ]
                .map(|(way, ts)| shown(&keep(&format!("{way}-{mbit}M"), ts)));
                let ways = [
                    ("memory", distance(&reference, &memory_shown, SIZE)),
                    ("switched on", distance(&gpu_reference, &gpu_shown, SIZE)),
                ];
                for (way, found) in &ways {
                    println!("REAL-GPU {name} {mbit} Mbit/s {way}: {found}");
                }
                println!(
                    "REAL-GPU {name} {mbit} Mbit/s memory twice: same bytes={} {}",
                    memory == again,
                    distance(&memory_shown, &again_shown, SIZE)
                );
                println!(
                    "REAL-GPU {name} {mbit} Mbit/s memory to switched on: {}",
                    distance(&memory_shown, &gpu_shown, SIZE)
                );
                if rate == AMPLE {
                    for (way, found) in &ways {
                        assert!(
                            found.mean <= MEAN && found.block <= BLOCK,
                            "{name}, {way}: {found}"
                        );
                    }
                }
                kept = Some((memory, ts, report));
            }
            let (memory, ts, report) = kept.unwrap();
            // The measure would notice missing notices.
            let (result, bare, ..) = run(
                codec,
                AMPLE,
                CompositeSource::Play,
                0,
                switched(Switches::default()),
            );
            result.unwrap();
            let missing = distance(&reference, &shown(&keep("bare", &bare)), SIZE);
            assert!(missing.block > 3. * BLOCK, "{name}: {missing}");

            let level = level_that_ran(&report);
            println!("REAL-GPU {name} level={level} api={:?}", report.gpu_api);
            if let Some(expected) = &expected {
                assert_eq!(level, expected, "{name}: {:?}", report.level_steps);
            }
            if codec == TranscodeCodec::H264 {
                assert_eq!(report.level, Some(level), "{name}");
            }
            // The uncompressed run must have been the same path.
            assert!(report.gpu_api.is_none() || uncompressed.gpu_api == report.gpu_api);
            if report.gpu_api.is_none() {
                println!(
                    "REAL-GPU {name} GPU NOT EXECUTED on this machine: {:?}",
                    report.level_steps
                );
                assert_eq!(report.frame_storage, Some("cpu_planes"));
                assert!(codec == TranscodeCodec::H264 || ts == memory);
                continue;
            }
            // Every picture takes the way the level names, and no other.
            let count = |kind| report.counters.copies.get(kind).map(|c| c.count);
            let uploads = matches!(level, "gpu_upload" | "gpu_compose");
            let reads = matches!(level, "gpu_readback" | "gpu_compose");
            assert!(count(CopyKind::PictureUpload) >= Some(if uploads { 90 } else { 0 }));
            assert_eq!(
                count(CopyKind::PictureReadback),
                Some(if reads { 90 } else { 0 })
            );
            assert_eq!(
                report.decoder.as_ref().unwrap().acceleration == "hardware",
                !uploads
            );
            assert!(count(CopyKind::OverlayUpload) > Some(0));
            assert!(report.timings["gpu_wait"].is_some());
            if level == "gpu_full" {
                let storage = match report.gpu_api {
                    Some("metal") => "cv_pixel_buffer",
                    _ => "d3d11_texture",
                };
                assert_eq!(report.frame_storage, Some(storage));
                assert_eq!(count(CopyKind::Picture), Some(0), "known, none");
                assert_eq!(count(CopyKind::EncoderInput), None);
            }
            // A pause comes from system memory and must continue this stream.
            let published = cast_compositor::select::Signature::parse(&ts).unwrap();
            let encoder = [
                Encoder::VideoToolbox,
                Encoder::MediaFoundationHardware,
                Encoder::MediaFoundationSoftware,
            ]
            .into_iter()
            .find(|e| Some(e.name()) == report.encoder.as_ref().map(|c| &*c.name));
            assert!(encoder.is_some());
            let (result, still, held, failure) = run(
                codec,
                AMPLE,
                CompositeSource::Hold,
                3,
                (
                    on,
                    TranscodeOptions {
                        encoder,
                        sps: published.wire(),
                        ..switched(on).1
                    },
                ),
            );
            assert_eq!(failure, None, "{name}: the pause fits the stream");
            result.unwrap();
            assert_eq!(held.gpu_api, None);
            let still = shown(&keep("pause", &still));
            let found = distance(&reference[..PICTURE], &still[..PICTURE], SIZE);
            println!("REAL-GPU {name} pause: {found}");
            assert!(
                found.mean <= MEAN && found.block <= BLOCK,
                "{name}: pause {found}"
            );
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// The real backend of the test library loses its device mid-song, with
    /// the GPU still at work: a typed failure, then the same encoder goes on
    /// from system memory.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a Mac with Metal, the test companion and fixture FFmpeg"]
    fn a_lost_metal_device_is_typed_and_the_song_goes_on() {
        let probe = media::probe().unwrap();
        // SAFETY: only the same-build test companion exports it.
        let lose = |at: u32| unsafe {
            let set: unsafe extern "C" fn(u32) =
                std::mem::transmute(probe.test_symbol(c"bm_test_l2_metal_v1"));
            set(at);
        };
        let directory =
            std::env::temp_dir().join(format!("bilikara-lost-metal-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        song(&directory, SONGS[0]);
        let video = directory.join("song.mp4");
        let audio = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures/audio-30s.m4a");
        let run = |switches: Switches, options: TranscodeOptions<'_>| {
            measured_at(
                &probe,
                (
                    TranscodeCodec::H264,
                    CompositeSource::Play,
                    [&video, &audio],
                ),
                (1280, 720),
                (0, 3_000_000, 7_500_000),
                (3, Script::Still),
                (true, true),
                (
                    switches,
                    TranscodeOptions {
                        stall_ms: 5_000,
                        ..options
                    },
                ),
            )
        };
        let on = Switches {
            gpu: true,
            ..Default::default()
        };
        // Again and again: a lost run must leave nothing behind.
        for at in [1, 20, 45] {
            lose(at);
            let (result, ts, report, failure) = run(on, TranscodeOptions::default());
            let steps: Vec<_> = (report.level_steps.iter())
                .map(|step| (step.from, step.cause, step.to))
                .collect();
            assert_eq!(steps, [("gpu_full", "device_lost", "gpu_full")], "{at}");
            if at == 1 {
                // Nobody saw anything yet: another device starts over.
                assert_eq!(failure, None);
                result.unwrap();
                assert_eq!(
                    (report.gpu_api, report.counters.frames),
                    (Some("metal"), 90)
                );
                continue;
            }
            assert!(result.is_err(), "lost at {at}");
            let failure = failure.unwrap();
            assert_eq!(
                (failure.kind, failure.side),
                (FailureKind::GpuContextLost, CodecSide::Pipeline)
            );
            assert_eq!(report.gpu_api, Some("metal"));
            println!("REAL-GPU lost at {at}: {} bytes were out", ts.len());
            lose(0);
            let sps = cast_compositor::select::Signature::parse(&ts).map_or(0, |s| s.wire());
            let (result, rest, report, failure) = run(
                Switches::default(),
                TranscodeOptions {
                    encoder: Some(Encoder::VideoToolbox),
                    sps,
                    ..Default::default()
                },
            );
            assert_eq!(failure, None);
            result.unwrap();
            assert_eq!((report.gpu_api, report.counters.frames), (None, 90));
            assert!(!rest.is_empty());
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// What the companion can say about its copies, and what it must not.
    fn assert_copies(report: &telemetry::Report, (width, height): (u32, u32)) {
        let copies = report.counters.copies;
        let pictures = copies.get(CopyKind::Picture).unwrap();
        assert_eq!(
            pictures.bytes,
            pictures.count * u64::from(width * height * 3 / 2)
        );
        assert!(copies.get(CopyKind::Encoded).is_some());
        for kind in [
            CopyKind::PictureUpload,
            CopyKind::PictureReadback,
            CopyKind::PictureGpu,
            CopyKind::OverlayUpload,
            // The MPEG-2 encoder decides itself whether to keep its input.
            CopyKind::EncoderInput,
        ] {
            assert_eq!(copies.get(kind), None, "{kind:?}: unknown, not zero");
        }
    }

    /// Resuming and seeking start on any frame. Frame times and output slots
    /// are both rounded to microseconds, differently unless the start is a
    /// multiple of three frames.
    #[test]
    #[ignore = "requires the same-build cast companion"]
    fn a_start_in_mid_song_shows_every_frame_once() {
        let probe = media::probe().unwrap();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/native_host/cast_session/fixtures");
        let (video, audio) = (
            fixtures.join("keyframes-30s.mp4"),
            fixtures.join("audio-30s.m4a"),
        );
        for frame in [0, 1, 2, 220, 365] {
            let start_us = frame * 1_000_000 / 30;
            let (result, _, report, _) = measured(
                &probe,
                (
                    TranscodeCodec::Mpeg2,
                    CompositeSource::Play,
                    [&video, &audio],
                ),
                (320, 180),
                (start_us, start_us + 3_000_000),
                (0, Script::Still),
                (true, true),
                Switches::default(),
            );
            result.unwrap();
            let counters = report.counters;
            assert!((89..=91).contains(&counters.frames), "{counters:?}");
            assert_eq!(
                (counters.repeated, counters.unexpected_drops),
                (0, 0),
                "from frame {frame}: {counters:?}"
            );
        }
    }

    #[test]
    #[ignore = "requires the same-build cast companion"]
    fn mpeg2_encoder_preflight_requires_muxed_video_packets() {
        let probe = media::probe().unwrap();
        let plan = plan(composite::KIND_MPEG2, None).unwrap();
        let stop = AtomicBool::new(false);
        let probed = || probe_transcode(&probe, &plan, &stop, false);
        assert_eq!(probed(), Some(Encoder::Mpeg2));
        stop.store(true, Ordering::Release);
        assert_eq!(probed(), None);
    }

    #[test]
    fn plans_prefer_the_platform_then_h264_then_mpeg2_at_a_fixed_size() {
        let all = composite::KIND_EXTERNAL | composite::KIND_H264 | composite::KIND_MPEG2;
        if std::env::var_os("BILIKARA_TEST_CAST_SHOW_SIZE").is_some() {
            return;
        }
        let plan = super::plan(all, None).unwrap();
        assert_eq!(plan.encoder(), "companion_h264");
        assert_eq!(
            (plan.width, plan.height, plan.bit_rate),
            (1920, 1080, 8_000_000)
        );
        let plan = super::plan(composite::KIND_EXTERNAL | composite::KIND_MPEG2, None).unwrap();
        assert_eq!(plan.encoder(), "companion_mpeg2");
        assert_eq!((plan.width, plan.height), (1280, 720));
        assert_eq!(
            super::plan(composite::KIND_EXTERNAL, None).err(),
            Some("composite_unavailable")
        );
    }

    #[test]
    fn on_air_maps_the_receiver_clock_to_the_shown_program() {
        let shared = Shared::default();
        assert_eq!(shared.on_air("a"), None, "nothing before the start");
        assert!(!shared.sending_song());
        let lag = RECEIVER_BUFFER.as_micros() as i64;
        let ago = Duration::from_micros((lag + 10_000_000) as u64);
        let _ = shared.stream.set(LiveStream::begun(ago));
        // Song a from 30 s at session 0; held at 35 s from session 5 s; then
        // song b from 0 at session 9 s (not yet on air at session ~10 s - it is).
        shared.record(Record {
            session_us: 0,
            item: Some("a".into()),
            origin_us: 30_000_000,
            moving: true,
        });
        shared.record(Record {
            session_us: 5_000_000,
            item: Some("a".into()),
            origin_us: 35_000_000,
            moving: false,
        });
        assert!(!shared.sending_song(), "paused still");
        let held = shared.on_air("a").unwrap();
        assert!((held - 35.0).abs() < 0.01, "{held}");
        shared.record(Record {
            session_us: 9_000_000,
            item: Some("b".into()),
            origin_us: 0,
            moving: true,
        });
        assert!(shared.sending_song());
        let b = shared.on_air("b").unwrap();
        assert!((0.9..1.5).contains(&b), "{b}");
        assert_eq!(shared.on_air("a"), None, "a is no longer on air");
        // Not yet on air: a record in the future is ignored.
        shared.record(Record {
            session_us: 60_000_000,
            item: Some("c".into()),
            origin_us: 0,
            moving: true,
        });
        assert_eq!(shared.on_air("c"), None);
        shared.record(Record {
            session_us: 70_000_000,
            item: None,
            origin_us: 0,
            moving: false,
        });
        assert!(!shared.sending_song(), "intermission card");
        // The receiver's own clock replaces the assumption while it has one.
        shared.receiver_lag(Some(Duration::from_millis(1_700)));
        let later = shared.on_air("b").unwrap();
        assert!((later - (b - 0.7)).abs() < 0.05, "{b} {later}");
        shared.receiver_lag(None);
        assert!((shared.on_air("b").unwrap() - b).abs() < 0.05);
    }

    /// The Host stays at the target until the receiver plays, does not show
    /// where the song was before, and stands still with the receiver.
    #[test]
    fn on_air_waits_for_the_receiver_and_stands_still_with_it() {
        let stream = LiveStream::begun(Duration::from_secs(20));
        let shared = Shared {
            stream: stream.clone().into(),
            ..Shared::default()
        };
        let song = |session_us, origin_us| Record {
            session_us,
            item: Some("a".into()),
            origin_us,
            moving: true,
        };
        shared.record(song(0, 0));
        shared.await_receiver();
        assert_eq!(shared.on_air("a"), None);
        shared.started(Duration::from_secs(4));
        let shown = shared.on_air("a").unwrap();
        assert!((shown - 16.0).abs() < 0.1, "{shown}");
        shared.started(Duration::ZERO);
        let shown = shared.on_air("a").unwrap();
        assert!(
            (shown - 19.0).abs() < 0.1,
            "at least the usual buffer: {shown}"
        );
        // Seen a second later than it happened.
        stream.pause_at(Duration::from_secs(19), false);
        let held = shared.on_air("a").unwrap();
        assert!((held - 18.0).abs() < 0.01, "{held}");
        thread::sleep(Duration::from_millis(30));
        assert_eq!(shared.on_air("a"), Some(held));
        stream.resume_from(Duration::ZERO);
        shared.seek(1, 50.0);
        assert_eq!(shared.on_air("a"), None, "not where it was before");
        shared.record(song(17_000_000, 50_000_000));
        let sought = shared.on_air("a").unwrap();
        assert!((51.0..51.5).contains(&sought), "{sought}");
    }

    #[test]
    fn a_pause_keeps_what_is_known_about_the_receiver() {
        let s = Duration::from_secs_f64;
        let mut clock = ReceiverClock::default();
        assert_eq!(clock.on_screen(Some(s(3.0))), None, "no reader yet");
        clock.joined(1_000_000);
        assert_eq!(clock.on_screen(Some(s(3.0))), Some(s(4.0)));
        assert_eq!(clock.on_screen(Some(Duration::ZERO)), None);
        clock.resumed(Some(s(2.0)));
        // Of a receiver without a clock the assumption goes on.
        assert_eq!(clock.observe(None, s(20.0)), Some(s(2.0)));
        assert_eq!(clock.observe(Some(s(16.5)), s(20.0)), Some(s(2.0)));
        assert_eq!(clock.observe(Some(s(18.5)), s(22.0)), Some(s(2.0)));
        assert_eq!(clock.observe(Some(s(20.5)), s(24.0)), Some(s(2.5)));
        // From here on it speaks for itself.
        assert_eq!(clock.observe(Some(s(10.0)), s(26.0)), None);
    }

    #[test]
    fn rel_time_is_believed_only_while_it_moves_with_the_session_clock() {
        let s = Duration::from_secs_f64;
        let mut clock = ReceiverClock::default();
        assert_eq!(clock.observe(Some(s(4.0)), s(6.0)), None, "no reader yet");
        // It joined at 1.2 s and is 2.3 s behind; whole seconds are reported.
        clock.joined(1_200_000);
        let rel = |at: f64| Some(s((at - 2.3 - 1.2).floor()));
        let mut lags = Vec::new();
        for poll in 0..8 {
            let at = 6.1 + 2.1 * f64::from(poll);
            lags.push(clock.observe(rel(at), s(at)));
        }
        assert_eq!(&lags[..2], [None, None], "less than four seconds");
        let lag = lags[7].expect("a believable clock").as_secs_f64();
        assert!((2.3..2.7).contains(&lag), "{lag}");
        // Rebuffering: a new run has to prove itself.
        assert_eq!(clock.observe(rel(25.0 - 4.0), s(25.0)), None);
        // A constant, a missing and a zero clock say nothing.
        for at in [30.0, 32.0, 34.0, 36.0, 38.0] {
            assert_eq!(clock.observe(Some(s(7.0)), s(at)), None, "{at}");
        }
        for at in [40.0, 42.0, 44.0, 46.0] {
            assert_eq!(clock.observe(None, s(at)), None);
            assert_eq!(clock.observe(Some(Duration::ZERO), s(at + 1.0)), None);
        }
        // Moving, but counted from somewhere else.
        clock.joined(60_000_000);
        for at in [62.0, 64.0, 66.0, 68.0, 70.0] {
            assert_eq!(clock.observe(Some(s(at - 1.0)), s(at)), None, "{at}");
        }
    }

    #[test]
    fn a_change_waits_for_the_copy_that_shows_its_program() {
        let mut waiting = Some((5, 12.0));
        assert_eq!(for_program(&mut waiting, 4), None, "not in the copy yet");
        assert_eq!(for_program(&mut waiting, 5), Some(12.0));
        assert_eq!(for_program(&mut waiting, 5), None);
        let mut old = Some((5, 12.0));
        assert_eq!(for_program(&mut old, 6), None, "the song is over");
        assert_eq!(old, None);
    }
}
