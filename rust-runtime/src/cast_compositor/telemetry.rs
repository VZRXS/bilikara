//! Bounded facts about one composited output: which components really ran,
//! how long each stage took and what failed. Aggregates only; nothing here
//! logs per frame, reads the GPU back or waits for it to take a sample.
//! What a platform cannot measure stays `null`, never zero.
use super::failure::{Failure, FailureKind, component_name, side_code};
use bilikara_rust::codec_selection::{Acceleration, CodecCandidate, Evidence, acceleration};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

/// Pictures of a segment counted as its startup (one second at 30 fps).
pub const STARTUP_FRAMES: u64 = 30;
const MAX_ATTEMPT_FACTS: usize = 12;
const MAX_FAILURE_FACTS: usize = 12;

/// Shared wire values with `composite.c` and `HostCastCompositor.kt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Decode,
    Scale,
    OverlayRaster,
    /// RGBA to the video's color space.
    OverlayConvert,
    OverlayUpload,
    /// Drawing the video and the layers, CPU time only on a GPU.
    Compose,
    /// CPU time blocked handing a picture to the GPU or the encoder queue.
    Submit,
    Encode,
}
impl Stage {
    pub const ALL: [Self; 8] = [
        Self::Decode,
        Self::Scale,
        Self::OverlayRaster,
        Self::OverlayConvert,
        Self::OverlayUpload,
        Self::Compose,
        Self::Submit,
        Self::Encode,
    ];
    pub fn from_wire(value: u32) -> Option<Self> {
        Self::ALL.get(value as usize).copied()
    }
    fn name(self) -> &'static str {
        match self {
            Self::Decode => "decode",
            Self::Scale => "scale",
            Self::OverlayRaster => "overlay_raster",
            Self::OverlayConvert => "overlay_convert",
            Self::OverlayUpload => "overlay_upload",
            Self::Compose => "compose",
            Self::Submit => "submit",
            Self::Encode => "encode",
        }
    }
}

const BUCKETS: usize = 104;
/// Quarter-octave buckets up to about a minute: a percentile is the upper
/// edge of its bucket, at most 25 % above the real value.
#[derive(Clone)]
struct Histogram {
    counts: [u32; BUCKETS],
    samples: u64,
    max_us: u32,
}
impl Default for Histogram {
    fn default() -> Self {
        Self {
            counts: [0; BUCKETS],
            samples: 0,
            max_us: 0,
        }
    }
}
fn bucket(us: u32) -> usize {
    if us < 4 {
        return us as usize;
    }
    let octave = 31 - us.leading_zeros();
    let quarter = (us >> (octave - 2)) & 3;
    (((octave - 1) * 4 + quarter) as usize).min(BUCKETS - 1)
}
fn upper_edge(index: usize) -> u64 {
    if index < 4 {
        return index as u64;
    }
    let (octave, quarter) = (index as u32 / 4 + 1, index as u64 % 4);
    ((4 + quarter + 1) << (octave - 2)) - 1
}
impl Histogram {
    fn record(&mut self, us: u32) {
        let count = &mut self.counts[bucket(us)];
        *count = count.saturating_add(1);
        self.samples += 1;
        self.max_us = self.max_us.max(us);
    }
    fn percentile(&self, percent: u64) -> u64 {
        let rank = (self.samples * percent).div_ceil(100).max(1);
        let mut seen = 0;
        for (index, count) in self.counts.iter().enumerate() {
            seen += u64::from(*count);
            if seen >= rank {
                return upper_edge(index).min(u64::from(self.max_us));
            }
        }
        u64::from(self.max_us)
    }
    fn summary(&self) -> Option<Percentiles> {
        (self.samples > 0).then(|| Percentiles {
            samples: self.samples,
            p50_us: self.percentile(50),
            p95_us: self.percentile(95),
            p99_us: self.percentile(99),
            max_us: self.max_us,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Percentiles {
    pub samples: u64,
    pub p50_us: u64,
    pub p95_us: u64,
    pub p99_us: u64,
    pub max_us: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct StageReport {
    pub startup: Option<Percentiles>,
    pub steady: Option<Percentiles>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub stage: Stage,
    pub startup: bool,
    pub us: u32,
}

/// Cumulative for one stream; `None` where the pipeline cannot know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counters {
    /// Pictures handed to the encoder.
    pub frames: u64,
    /// Output slots of a moving program that show the previous picture again.
    pub repeated: u64,
    /// Pictures of a pause or card, repeated by design.
    pub held: u64,
    /// Source pictures left out by the output rate cap.
    pub planned_drops: u64,
    /// Source pictures lost although the output had room for them.
    pub unexpected_drops: u64,
    /// Most pictures waiting inside, or behind, the encoder.
    pub encoder_queue_max: u64,
    pub overlay_updates: u64,
    /// Overlay pixels converted or uploaded, and blended on the CPU.
    pub overlay_pixels: u64,
    pub blended_pixels: Option<u64>,
    /// Explicit copies of whole pictures made by this application.
    pub full_frame_copies: Option<u64>,
    pub gpu_readbacks: Option<u64>,
}
impl Counters {
    fn plus(self, other: Self) -> Self {
        let sum = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        Self {
            frames: self.frames + other.frames,
            repeated: self.repeated + other.repeated,
            held: self.held + other.held,
            planned_drops: self.planned_drops + other.planned_drops,
            unexpected_drops: self.unexpected_drops + other.unexpected_drops,
            encoder_queue_max: self.encoder_queue_max.max(other.encoder_queue_max),
            overlay_updates: self.overlay_updates + other.overlay_updates,
            overlay_pixels: self.overlay_pixels + other.overlay_pixels,
            blended_pixels: sum(self.blended_pixels, other.blended_pixels),
            full_frame_copies: sum(self.full_frame_copies, other.full_frame_copies),
            gpu_readbacks: sum(self.gpu_readbacks, other.gpu_readbacks),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct VideoFacts {
    pub width: u32,
    pub height: u32,
    pub fps_milli: Option<u32>,
    pub pixel_format: Option<&'static str>,
    pub range: Option<&'static str>,
    pub matrix: Option<&'static str>,
}

/// Microseconds since the stream was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub configured_us: Option<u64>,
    pub first_decoded_us: Option<u64>,
    pub first_composited_us: Option<u64>,
}

/// What a running stream reports when asked; samples are handed over once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamFacts {
    pub samples: Vec<Sample>,
    pub lost_samples: u64,
    pub counters: Counters,
    pub marks: Marks,
    pub gpu_api: Option<&'static str>,
    pub storage: Option<&'static str>,
    pub input: Option<VideoFacts>,
    pub output: Option<VideoFacts>,
    /// The decoder of an in-companion transcode.
    pub decoder: Option<Component>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Component {
    pub name: String,
    /// `hardware`, `software` or `unknown`, and what says so.
    pub acceleration: &'static str,
    pub evidence: &'static str,
    pub vendor: Option<bool>,
}
impl Component {
    pub fn software_library(name: &str) -> Self {
        Self {
            name: component_name(name),
            acceleration: "software",
            evidence: "library",
            vendor: Some(false),
        }
    }
}
impl From<&CodecCandidate> for Component {
    fn from(candidate: &CodecCandidate) -> Self {
        let (kind, evidence) = acceleration(candidate);
        Self {
            name: component_name(&candidate.name),
            acceleration: match kind {
                Acceleration::Hardware => "hardware",
                Acceleration::Software => "software",
                Acceleration::Unknown => "unknown",
            },
            evidence: match evidence {
                Evidence::PlatformFlag => "platform_flag",
                Evidence::ComponentName => "component_name",
                Evidence::None => "none",
            },
            vendor: candidate.vendor,
        }
    }
}

/// Milliseconds since the output was planned. The sender being ready, the
/// receiver reading and a person seeing a picture are separate facts: the
/// last two are `first_get_ms` and `user_answers` of the same output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Milestones {
    pub configured_ms: Option<u64>,
    pub first_decoded_ms: Option<u64>,
    pub first_composited_ms: Option<u64>,
    pub first_keyframe_ms: Option<u64>,
    pub published_ms: Option<u64>,
    pub stop_requested_ms: Option<u64>,
    pub released_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AttemptFacts {
    pub at_ms: u64,
    pub decoder: Option<String>,
    pub encoder: String,
    /// `running`, or the failure that ended this start.
    pub outcome: &'static str,
    pub side: Option<&'static str>,
    pub elapsed_ms: u64,
    /// How long releasing its resources took; `null` while it is in use.
    pub release_ms: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FailureFacts {
    pub at_ms: u64,
    pub kind: FailureKind,
    pub side: &'static str,
    pub component: Option<String>,
    /// `play`, `hold` or `blank`.
    pub segment: &'static str,
    /// What the producer did next.
    pub action: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub backend: Option<&'static str>,
    pub fallback: Option<&'static str>,
    pub decoder: Option<Component>,
    pub encoder: Option<Component>,
    pub gpu_api: Option<&'static str>,
    pub frame_storage: Option<&'static str>,
    pub input: Option<VideoFacts>,
    pub output: Option<VideoFacts>,
    pub milestones: Milestones,
    /// `call`: time inside the decoder. `latency`: from queueing an access
    /// unit in an asynchronous codec until its picture came back. `encode` is
    /// always the latter, so an encoder's own delay is part of it.
    pub decode_time_basis: Option<&'static str>,
    pub timing_enabled: bool,
    pub timings: BTreeMap<&'static str, Option<StageReport>>,
    pub lost_samples: u64,
    pub counters: Counters,
    pub encoded_fps_milli: Option<u64>,
    /// Generated audio end minus the newest picture's time.
    pub audio_minus_video_min_us: Option<i64>,
    pub audio_minus_video_max_us: Option<i64>,
    pub attempts: Vec<AttemptFacts>,
    pub dropped_attempts: u64,
    pub failures: Vec<FailureFacts>,
    pub dropped_failures: u64,
}

struct State {
    epoch: Instant,
    report: Report,
    stages: BTreeMap<Stage, [Histogram; 2]>,
    finished: Counters,
    current: Counters,
    media_us: i64,
}

/// One per composited output, shared by its producer and its observer.
pub struct Recorder {
    timing: bool,
    state: Mutex<State>,
}
impl Default for Recorder {
    fn default() -> Self {
        // An internal switch for comparing runs; it only stops the clocks.
        let timing =
            std::env::var_os("BILIKARA_CAST_PIPELINE_TIMING").is_none_or(|value| value != "off");
        Self::new(timing)
    }
}
impl Recorder {
    pub fn new(timing: bool) -> Self {
        Self {
            timing,
            state: Mutex::new(State {
                epoch: Instant::now(),
                report: Report {
                    timing_enabled: timing,
                    ..Default::default()
                },
                stages: BTreeMap::new(),
                finished: Counters::default(),
                current: Counters::default(),
                media_us: 0,
            }),
        }
    }
    pub fn timing(&self) -> bool {
        self.timing
    }
    fn with<T>(&self, action: impl FnOnce(&mut State) -> T) -> T {
        action(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }
    fn now(state: &State) -> u64 {
        state.epoch.elapsed().as_millis() as u64
    }
    pub fn planned(&self, backend: &'static str, fallback: Option<&'static str>) {
        self.with(|s| {
            s.report.backend = Some(backend);
            s.report.fallback = fallback;
        });
    }
    pub fn sample(&self, sample: Sample) {
        if self.timing {
            self.with(|s| {
                s.stages.entry(sample.stage).or_default()[usize::from(!sample.startup)]
                    .record(sample.us);
            });
        }
    }
    /// Facts of the running stream; `opened` places its marks in this output.
    pub fn absorb(&self, facts: StreamFacts, opened: Instant, decode_basis: &'static str) {
        for sample in &facts.samples {
            self.sample(*sample);
        }
        self.with(|s| {
            let at = |us: Option<u64>| {
                us.map(|us| {
                    opened.saturating_duration_since(s.epoch).as_millis() as u64 + us / 1000
                })
            };
            let (configured, decoded, composited) = (
                at(facts.marks.configured_us),
                at(facts.marks.first_decoded_us),
                at(facts.marks.first_composited_us),
            );
            let r = &mut s.report;
            r.milestones.configured_ms = r.milestones.configured_ms.or(configured);
            r.milestones.first_decoded_ms = r.milestones.first_decoded_ms.or(decoded);
            r.milestones.first_composited_ms = r.milestones.first_composited_ms.or(composited);
            r.lost_samples += facts.lost_samples;
            r.decode_time_basis = Some(decode_basis);
            r.gpu_api = facts.gpu_api.or(r.gpu_api);
            r.frame_storage = facts.storage.or(r.frame_storage);
            if facts.input.is_some() {
                r.input = facts.input;
            }
            if facts.output.is_some() {
                r.output = facts.output;
            }
            if facts.decoder.is_some() {
                r.decoder = facts.decoder;
            }
            s.current = facts.counters;
        });
    }
    /// The segment ended: its counters join the finished ones.
    pub fn segment_finished(&self, media_us: i64) {
        self.with(|s| {
            s.finished = s.finished.plus(std::mem::take(&mut s.current));
            s.media_us += media_us.max(0);
        });
    }
    pub fn running(&self, decoder: Option<Component>, encoder: Component) {
        self.with(|s| {
            if decoder.is_some() {
                s.report.decoder = decoder;
            }
            s.report.encoder = Some(encoder);
        });
    }
    pub fn attempt(&self, mut facts: AttemptFacts) {
        self.with(|s| {
            facts.at_ms = Self::now(s).saturating_sub(facts.elapsed_ms);
            // A pause or card starts the same pair again and again: keep the
            // starts that changed something or failed.
            let repeated = facts.outcome == "running"
                && s.report.attempts.iter().rev().any(|a| {
                    a.outcome == "running"
                        && a.decoder == facts.decoder
                        && a.encoder == facts.encoder
                });
            if repeated {
                return;
            }
            if s.report.attempts.len() < MAX_ATTEMPT_FACTS {
                s.report.attempts.push(facts);
            } else {
                s.report.dropped_attempts += 1;
            }
        });
    }
    pub fn failure(&self, failure: &Failure, segment: &'static str, action: &'static str) {
        self.with(|s| {
            let facts = FailureFacts {
                at_ms: Self::now(s),
                kind: failure.kind,
                side: side_code(failure.side),
                component: failure.component.clone(),
                segment,
                action,
            };
            if s.report.failures.len() < MAX_FAILURE_FACTS {
                s.report.failures.push(facts);
            } else {
                s.report.dropped_failures += 1;
            }
        });
    }
    pub fn skew(&self, audio_minus_video_us: i64) {
        self.with(|s| {
            let r = &mut s.report;
            r.audio_minus_video_min_us = Some(
                r.audio_minus_video_min_us
                    .map_or(audio_minus_video_us, |v| v.min(audio_minus_video_us)),
            );
            r.audio_minus_video_max_us = Some(
                r.audio_minus_video_max_us
                    .map_or(audio_minus_video_us, |v| v.max(audio_minus_video_us)),
            );
        });
    }
    fn mark(&self, field: impl FnOnce(&mut Milestones) -> &mut Option<u64>) {
        self.with(|s| {
            let now = Self::now(s);
            field(&mut s.report.milestones).get_or_insert(now);
        });
    }
    pub fn first_keyframe(&self) {
        self.mark(|m| &mut m.first_keyframe_ms);
    }
    pub fn published(&self) {
        self.mark(|m| &mut m.published_ms);
    }
    pub fn stop_requested(&self) {
        self.mark(|m| &mut m.stop_requested_ms);
    }
    pub fn released(&self) {
        self.mark(|m| &mut m.released_ms);
    }
    pub fn report(&self) -> Report {
        self.with(|s| {
            let mut report = s.report.clone();
            report.timings = Stage::ALL
                .into_iter()
                .map(|stage| {
                    let timing = s.stages.get(&stage).map(|[startup, steady]| StageReport {
                        startup: startup.summary(),
                        steady: steady.summary(),
                    });
                    (stage.name(), timing)
                })
                .collect();
            report.counters = s.finished.plus(s.current);
            report.encoded_fps_milli =
                (s.media_us > 0).then(|| s.finished.frames * 1_000_000_000 / s.media_us as u64);
            report
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bilikara_rust::codec_selection::CodecSide;

    #[test]
    fn percentiles_stay_within_a_quarter_octave_and_never_exceed_the_maximum() {
        for us in (0..5000).chain([65_535, 1_000_000, 60_000_000, u32::MAX]) {
            let index = bucket(us);
            assert!(index < BUCKETS);
            if index < BUCKETS - 1 {
                assert!(upper_edge(index) >= u64::from(us), "{us}");
                assert!(
                    upper_edge(index) as f64 <= f64::from(us) * 1.25 + 1.,
                    "{us}"
                );
            }
        }
        let mut histogram = Histogram::default();
        assert_eq!(histogram.summary(), None, "no sample is not zero");
        for us in 1..=1000 {
            histogram.record(us);
        }
        let summary = histogram.summary().unwrap();
        assert_eq!((summary.samples, summary.max_us), (1000, 1000));
        assert!((500..=640).contains(&summary.p50_us), "{summary:?}");
        assert!((950..=1000).contains(&summary.p95_us), "{summary:?}");
        assert!(summary.p99_us <= 1000);
    }

    #[test]
    fn unmeasured_stages_are_null_and_counters_survive_segments() {
        let recorder = Recorder::new(true);
        recorder.sample(Sample {
            stage: Stage::Encode,
            startup: true,
            us: 900,
        });
        let facts = |frames, copies| StreamFacts {
            counters: Counters {
                frames,
                full_frame_copies: copies,
                encoder_queue_max: frames,
                ..Default::default()
            },
            ..Default::default()
        };
        recorder.absorb(facts(10, None), Instant::now(), "call");
        recorder.absorb(facts(60, Some(2)), Instant::now(), "call");
        recorder.segment_finished(2_000_000);
        recorder.absorb(facts(5, None), Instant::now(), "call");
        let report = recorder.report();
        let encode = report.timings["encode"].unwrap();
        assert_eq!(encode.startup.unwrap().samples, 1);
        assert_eq!(encode.steady, None);
        assert_eq!(report.timings["decode"], None);
        assert_eq!(report.timings.len(), Stage::ALL.len());
        assert_eq!(report.counters.frames, 65);
        assert_eq!(report.counters.encoder_queue_max, 60);
        assert_eq!(report.counters.full_frame_copies, Some(2));
        assert_eq!(report.counters.gpu_readbacks, None);
        assert_eq!(report.encoded_fps_milli, Some(30_000));
        let silent = Recorder::new(false);
        silent.sample(Sample {
            stage: Stage::Encode,
            startup: false,
            us: 1,
        });
        assert!(silent.report().timings.values().all(Option::is_none));
    }

    #[test]
    fn attempts_and_failures_are_bounded_and_carry_no_free_text() {
        let recorder = Recorder::new(true);
        for n in 0..40 {
            recorder.attempt(AttemptFacts {
                at_ms: 0,
                decoder: None,
                encoder: "c2.vendor.avc.encoder".into(),
                outcome: if n % 2 == 0 { "running" } else { "resources" },
                side: None,
                elapsed_ms: 0,
                release_ms: None,
            });
            recorder.failure(
                &Failure::new(
                    FailureKind::Stalled,
                    CodecSide::Encoder,
                    "/data/user/0/secret.mp4",
                ),
                "play",
                "retry",
            );
        }
        let report = recorder.report();
        assert_eq!(report.attempts.len(), MAX_ATTEMPT_FACTS);
        assert_eq!(
            report
                .attempts
                .iter()
                .filter(|a| a.outcome == "running")
                .count(),
            1
        );
        assert_eq!(report.failures.len(), MAX_FAILURE_FACTS);
        assert_eq!(report.dropped_failures, 28);
        assert!(!serde_json::to_string(&report).unwrap().contains("secret"));
    }
}
