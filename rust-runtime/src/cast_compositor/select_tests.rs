// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Failure injection for the platform pipeline: every device outcome is a
//! script, so selection, release order and bounds are checked without one.
use super::*;
use crate::cast_compositor::telemetry::Marks;
use std::collections::VecDeque;

const LIMITS: Limits = Limits {
    poll: Duration::from_millis(5),
    first: Duration::from_millis(60),
    start: Duration::from_millis(400),
    stall: Duration::from_millis(60),
    backoff: Duration::from_millis(5),
};

fn key(level: u8) -> Unit {
    Unit {
        data: vec![0, 0, 0, 1, 0x67, 100, 0, level, 0, 0, 0, 1, 0x65, 1],
        key: true,
        pts_us: 0,
        dts_us: 0,
    }
}
fn delta() -> Unit {
    Unit {
        data: vec![0, 0, 0, 1, 0x41, 1],
        key: false,
        pts_us: 33_333,
        dts_us: 33_333,
    }
}

/// How a started pair behaves.
#[derive(Clone)]
enum Script {
    Refuse(FailureKind, CodecSide),
    /// Units, then either the end or silence.
    Play(Vec<Unit>, bool),
    /// Units, then a failure.
    Break(Vec<Unit>, FailureKind, CodecSide),
    /// No output; whether a picture was decoded.
    Silent(bool),
    /// Units or refused overlays, then the end; whether each was a whole one.
    Overlay(Vec<Result<Unit, bool>>),
}

#[derive(Default)]
struct Log {
    started: Vec<(Option<String>, String)>,
    live: usize,
    most_live: usize,
    overlays: Vec<(String, u8)>,
    /// Set by a silent pair at its first wait.
    cancel: Option<Arc<AtomicBool>>,
}
struct Fake {
    decoders: Vec<&'static str>,
    encoders: Vec<&'static str>,
    scripts: Mutex<VecDeque<Script>>,
    log: Arc<Mutex<Log>>,
}
impl Fake {
    fn new(decoders: &[&'static str], encoders: &[&'static str], scripts: Vec<Script>) -> Self {
        Self {
            decoders: decoders.to_vec(),
            encoders: encoders.to_vec(),
            scripts: Mutex::new(scripts.into()),
            log: Arc::default(),
        }
    }
}
fn listed(names: &[&'static str]) -> Vec<CodecCandidate> {
    names
        .iter()
        .map(|name| CodecCandidate {
            name: (*name).into(),
            hardware: Some(!name.starts_with("sw")),
            software_only: Some(name.starts_with("sw")),
            supports_format: true,
            surface: true,
            ..Default::default()
        })
        .collect()
}
struct FakeStream {
    encoder: String,
    script: VecDeque<Result<Unit, bool>>,
    end: Option<Result<(), (FailureKind, CodecSide)>>,
    decoded: bool,
    log: Arc<Mutex<Log>>,
}
impl Drop for FakeStream {
    fn drop(&mut self) {
        self.log.lock().unwrap().live -= 1;
    }
}
impl CodecStream for FakeStream {
    fn poll(&mut self, wait: Duration) -> Result<Poll, Failure> {
        if let Some(next) = self.script.pop_front() {
            return Ok(match next {
                Ok(unit) => Poll::Unit(unit),
                Err(whole) => Poll::OverlayFailed { whole },
            });
        }
        match self.end {
            Some(Ok(())) => Ok(Poll::Ended),
            Some(Err((kind, side))) => Err(Failure::new(kind, side, "scripted")),
            None => {
                if let Some(cancel) = &self.log.lock().unwrap().cancel {
                    cancel.store(true, Ordering::Release);
                }
                std::thread::sleep(wait);
                Ok(Poll::Pending)
            }
        }
    }
    fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String> {
        let entry = (self.encoder.clone(), overlay.rgba[0]);
        self.log.lock().unwrap().overlays.push(entry);
        Ok(())
    }
    fn facts(&mut self) -> StreamFacts {
        StreamFacts {
            marks: Marks {
                first_decoded_us: self.decoded.then_some(1),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}
impl CodecPlatform for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn candidates(&self, _: &Request) -> Result<Candidates, Failure> {
        Ok(Candidates {
            decoders: listed(&self.decoders),
            encoders: listed(&self.encoders),
        })
    }
    fn start(
        &self,
        _: &Request,
        decoder: Option<&CodecCandidate>,
        encoder: &CodecCandidate,
        _: i64,
    ) -> Result<Box<dyn CodecStream>, Failure> {
        let mut log = self.log.lock().unwrap();
        log.started
            .push((decoder.map(|d| d.name.clone()), encoder.name.clone()));
        let script = self.scripts.lock().unwrap().pop_front().expect("script");
        let plain = |units: Vec<Unit>| units.into_iter().map(Ok).collect();
        let (units, end, decoded) = match script {
            Script::Refuse(kind, side) => return Err(Failure::new(kind, side, "scripted")),
            Script::Play(units, ends) => (plain(units), ends.then_some(Ok(())), true),
            Script::Break(units, kind, side) => (plain(units), Some(Err((kind, side))), true),
            Script::Silent(decoded) => (vec![], None, decoded),
            Script::Overlay(units) => (units, Some(Ok(())), true),
        };
        log.live += 1;
        log.most_live = log.most_live.max(log.live);
        Ok(Box::new(FakeStream {
            encoder: encoder.name.clone(),
            script: units.into(),
            end,
            decoded,
            log: self.log.clone(),
        }))
    }
}

fn request(source: Source) -> Request {
    Request {
        video: (source != Source::Blank).then(|| "song.mp4".into()),
        source,
        start_us: 0,
        end_us: 1_000_000,
        width: 320,
        height: 180,
        fps: (30, 1),
        bit_rate: 600_000,
        generation: 1,
    }
}
struct Run {
    compositor: Selecting<Fake>,
    session: Arc<Session>,
    log: Arc<Mutex<Log>>,
}
impl Run {
    fn new(fake: Fake) -> Self {
        let log = fake.log.clone();
        Self {
            compositor: Selecting::with_limits(fake, LIMITS),
            session: Arc::new(Session::new(Recorder::new(true))),
            log,
        }
    }
    fn open(&self, source: Source) -> Box<dyn Stream> {
        self.compositor
            .open(&request(source), &self.session)
            .unwrap()
    }
    fn started(&self) -> Vec<(Option<String>, String)> {
        self.log.lock().unwrap().started.clone()
    }
}
fn pair(decoder: &str, encoder: &str) -> (Option<String>, String) {
    (Some(decoder.into()), encoder.into())
}
static RUNNING: AtomicBool = AtomicBool::new(false);

#[test]
fn the_default_hardware_pair_plays_and_reports_its_real_names() {
    let run = Run::new(Fake::new(
        &["sw.dec", "hw.dec"],
        &["sw.enc", "hw.enc"],
        vec![Script::Play(vec![key(40), delta()], true)],
    ));
    let mut stream = run.open(Source::Play);
    assert!(stream.next(&RUNNING).unwrap().unwrap().key);
    assert!(!stream.next(&RUNNING).unwrap().unwrap().key);
    assert_eq!(stream.next(&RUNNING).unwrap(), None);
    assert_eq!(stream.next(&RUNNING).unwrap(), None, "the end is final");
    assert_eq!(run.started(), [pair("hw.dec", "hw.enc")]);
    let report = run.session.recorder.report();
    assert_eq!(report.encoder.unwrap().acceleration, "hardware");
    assert_eq!(report.decoder.unwrap().name, "hw.dec");
    assert_eq!(report.attempts.len(), 1);
}

#[test]
fn a_refused_first_encoder_falls_through_to_a_working_one() {
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc", "sw.enc"],
        vec![
            Script::Refuse(FailureKind::Initialization, CodecSide::Encoder),
            Script::Play(vec![key(40)], true),
        ],
    ));
    let mut stream = run.open(Source::Play);
    stream
        .set_overlay(Overlay {
            rgba: &[7; 4],
            damage: None,
            visible: &[],
            countdown: None,
        })
        .unwrap();
    assert!(stream.next(&RUNNING).unwrap().is_some());
    assert_eq!(
        run.started(),
        [pair("hw.dec", "hw.enc"), pair("hw.dec", "sw.enc")]
    );
    assert_eq!(
        run.log.lock().unwrap().overlays,
        [("sw.enc".into(), 7)],
        "the pending overlay reaches the pair that works"
    );
    let report = run.session.recorder.report();
    assert_eq!(report.attempts[0].outcome, "initialization");
    assert_eq!(report.attempts[1].outcome, "running");
    assert_eq!(report.encoder.unwrap().acceleration, "software");
}

#[test]
fn a_refused_part_leaves_whole_pictures_and_a_refused_whole_the_next_pair() {
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc", "sw.enc"],
        vec![
            // The second part was on its way before the first was known.
            Script::Overlay(vec![Err(false), Err(false), Err(true), Ok(key(40))]),
            Script::Play(vec![key(40)], true),
        ],
    ));
    let mut stream = run.open(Source::Play);
    assert_eq!(stream.overlay_level(), OverlayLevel::Regional);
    assert!(stream.next(&RUNNING).unwrap().is_some());
    assert_eq!(stream.overlay_level(), OverlayLevel::Whole);
    let report = run.session.recorder.report();
    assert_eq!(report.overlay_level, Some("gles2_whole"));
    let steps: Vec<_> = (report.overlay_steps.iter())
        .map(|step| (step.from, step.to, step.cause))
        .collect();
    assert_eq!(
        steps,
        [
            ("gles2_regional", Some("gles2_whole"), "upload"),
            ("gles2_whole", None, "upload"),
        ]
    );
    assert_eq!(run.started().len(), 2);
    assert_eq!(report.attempts[0].side, Some("pipeline"));
    // The next segment of this output does not go up again.
    drop(stream);
    assert_eq!(run.session.overlay_level(), OverlayLevel::Whole);
}

#[test]
fn a_context_lost_once_is_created_again_and_lost_twice_ends_skia() {
    let lost = |units| Script::Break(units, FailureKind::GpuContextLost, CodecSide::Pipeline);
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc"],
        vec![lost(vec![key(40)]), lost(vec![key(40)])],
    ));
    run.session.begin_at(OverlayLevel::Skia);
    for left in [OverlayLevel::Skia, OverlayLevel::Regional] {
        let mut stream = run.open(Source::Play);
        assert!(stream.next(&RUNNING).unwrap().is_some());
        let failure = stream.next(&RUNNING).unwrap_err();
        assert_eq!(failure.kind, FailureKind::GpuContextLost);
        assert_eq!(run.session.overlay_level(), left);
    }
    let report = run.session.recorder.report();
    let causes: Vec<_> = report.overlay_steps.iter().map(|step| step.cause).collect();
    assert_eq!(causes, ["gpu_context_lost"; 2]);
}

#[test]
fn a_shortage_releases_first_then_retries_and_frees_the_hardware_decoder() {
    let short = || Script::Break(vec![], FailureKind::Resources, CodecSide::Encoder);
    let run = Run::new(Fake::new(
        &["hw.dec", "sw.dec"],
        &["hw.enc"],
        vec![short(), short(), Script::Play(vec![key(40)], true)],
    ));
    let mut stream = run.open(Source::Play);
    assert!(stream.next(&RUNNING).unwrap().is_some());
    assert_eq!(
        run.started(),
        [
            pair("hw.dec", "hw.enc"),
            pair("hw.dec", "hw.enc"),
            pair("sw.dec", "hw.enc")
        ]
    );
    let log = run.log.lock().unwrap();
    assert_eq!(
        log.most_live, 1,
        "a failed pair is released before the next"
    );
    drop(log);
    assert!(
        run.session.recorder.report().attempts[0]
            .release_ms
            .is_some()
    );
}

#[test]
fn silence_before_the_first_picture_blames_the_side_that_stopped() {
    let run = Run::new(Fake::new(
        &["hw.dec", "sw.dec"],
        &["hw.enc", "sw.enc"],
        vec![
            Script::Silent(false),
            Script::Silent(true),
            Script::Play(vec![key(40)], true),
        ],
    ));
    let mut stream = run.open(Source::Play);
    assert!(stream.next(&RUNNING).unwrap().is_some());
    assert_eq!(
        run.started(),
        [
            pair("hw.dec", "hw.enc"),
            pair("sw.dec", "hw.enc"),
            pair("sw.dec", "sw.enc")
        ]
    );
}

#[test]
fn exhausted_candidates_end_with_the_last_typed_reason_and_nothing_alive() {
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc", "sw.enc"],
        vec![
            Script::Refuse(FailureKind::Initialization, CodecSide::Encoder),
            Script::Silent(true),
        ],
    ));
    let begun = Instant::now();
    let failure = run.open(Source::Play).next(&RUNNING).unwrap_err();
    assert_eq!(failure.kind, FailureKind::FirstFrameTimeout);
    assert_eq!(failure.component.as_deref(), Some("sw.enc"));
    assert_eq!(failure.kind.refusal(), Some("composite_timeout"));
    assert!(begun.elapsed() < Duration::from_secs(2), "bounded");
    assert_eq!(run.log.lock().unwrap().live, 0);
    // Media nothing can decode is a property of the song.
    let run = Run::new(Fake::new(&[], &["hw.enc"], vec![]));
    let failure = run
        .compositor
        .open(&request(Source::Play), &run.session)
        .err()
        .unwrap();
    assert_eq!(failure.kind, FailureKind::Source);
    assert_eq!(failure.kind.refusal(), None);
    let run = Run::new(Fake::new(&["hw.dec"], &[], vec![]));
    let failure = run
        .compositor
        .open(&request(Source::Blank), &run.session)
        .err()
        .unwrap();
    assert_eq!(failure.kind.refusal(), Some("composite_encoder_failed"));
}

#[test]
fn a_running_stream_that_stops_fails_in_time_and_the_next_one_avoids_it() {
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc", "sw.enc"],
        vec![
            Script::Break(
                vec![key(40), delta()],
                FailureKind::Backend,
                CodecSide::Encoder,
            ),
            Script::Play(vec![key(40)], false),
        ],
    ));
    let mut stream = run.open(Source::Play);
    stream.next(&RUNNING).unwrap();
    stream.next(&RUNNING).unwrap();
    let failure = stream.next(&RUNNING).unwrap_err();
    assert_eq!(failure.component.as_deref(), Some("hw.enc"));
    drop(stream);
    assert_eq!(run.log.lock().unwrap().live, 0);
    let mut stream = run.open(Source::Play);
    assert!(stream.next(&RUNNING).unwrap().is_some());
    assert_eq!(run.started().last(), Some(&pair("hw.dec", "sw.enc")));
    let failure = stream.next(&RUNNING).unwrap_err();
    assert_eq!(failure.kind, FailureKind::Stalled);
    assert_eq!(failure.side, CodecSide::Pipeline, "a stall names no side");
}

#[test]
fn a_published_stream_keeps_its_encoder_and_refuses_other_parameters() {
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc", "sw.enc"],
        vec![
            Script::Refuse(FailureKind::Initialization, CodecSide::Encoder),
            Script::Play(vec![key(40)], true),
            Script::Play(vec![key(40)], true),
            Script::Refuse(FailureKind::Initialization, CodecSide::Encoder),
            Script::Play(vec![key(51)], true),
        ],
    ));
    run.open(Source::Play).next(&RUNNING).unwrap();
    // The pause continues on the encoder that was published.
    run.open(Source::Hold).next(&RUNNING).unwrap();
    assert_eq!(run.started()[2], pair("hw.dec", "sw.enc"));
    // It fails now, and the other one would change the level mid-stream.
    let failure = run.open(Source::Play).next(&RUNNING).unwrap_err();
    assert_eq!(failure.kind, FailureKind::IncompatibleParameters);
    assert_eq!(run.started().len(), 5);
    assert_eq!(run.log.lock().unwrap().live, 0);
}

#[test]
fn cancelling_a_start_returns_at_once_and_releases_everything() {
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc"],
        vec![Script::Silent(false), Script::Silent(false)],
    ));
    let cancelled = Arc::new(AtomicBool::new(false));
    run.log.lock().unwrap().cancel = Some(cancelled.clone());
    let failure = run.open(Source::Play).next(&cancelled).unwrap_err();
    assert_eq!(failure.kind, FailureKind::Cancelled);
    assert_eq!(run.log.lock().unwrap().live, 0);
    assert_eq!(run.started().len(), 1, "a cancelled start is not retried");
    // A second start after the cancellation works.
    let run = Run::new(Fake::new(
        &["hw.dec"],
        &["hw.enc"],
        vec![Script::Play(vec![key(40)], true)],
    ));
    assert!(run.open(Source::Play).next(&RUNNING).unwrap().is_some());
}

#[test]
fn songs_with_more_pictures_may_need_a_higher_level_than_the_first_segment() {
    let at = |level| Signature {
        profile: 100,
        level,
    };
    let session = Session::default();
    session.expect_level(42);
    assert_eq!(session.signature(), None);
    assert!(session.admit(at(40)));
    assert!(session.admit(at(42)) && session.admit(at(31)));
    assert!(!session.admit(at(51)));
    // What the companion is asked to continue.
    assert_eq!(session.signature(), Some(at(42)));
}

#[test]
fn signatures_come_from_the_first_parameter_set() {
    let signature = Signature::parse(&key(41).data).unwrap();
    assert_eq!((signature.profile, signature.level), (100, 41));
    assert_eq!(Signature::from_wire(signature.wire()), Some(signature));
    assert_eq!(Signature::parse(&delta().data), None);
    assert_eq!(Signature::from_wire(0), None);
    // A decoder set up for a level also handles the lower ones.
    let session = Session::new(Recorder::new(true));
    assert!(session.admit(signature));
    assert!(session.admit(Signature {
        level: 31,
        ..signature
    }));
    assert!(!session.admit(Signature {
        level: 42,
        ..signature
    }));
    assert!(!session.admit(Signature {
        profile: 77,
        ..signature
    }));
    assert_eq!(session.signature(), Some(signature));
}
