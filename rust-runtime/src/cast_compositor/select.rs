// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Runs a platform codec pipeline with the shared component policy: starts
//! the best pair, requires a real key picture, and on a typed failure
//! releases everything before the next bounded attempt. The platform only
//! lists its codecs and runs the pair it is given.
#[cfg(feature = "cast-skia")]
use super::Board;
use super::failure::{Failure, FailureKind, component_name, side_code};
use super::frame::Copy as CopyKind;
use super::ladder::{self, Ladder, Worked};
use super::switches::{self, Switches};
use super::telemetry::{AttemptFacts, Component, Recorder, StreamFacts};
use super::{Compositor, Countdown, Overlay, Rect, Request, Source, Stream, Unit, area};
use bilikara_rust::codec_selection::{
    Attempt, CodecCandidate, CodecFault, CodecSide, next_pair, rank,
};
use bilikara_rust::composite_ladder::{Cause, Level, Place, Situation};
use bilikara_rust::overlay_ladder::{OverlayFault, OverlayLevel, next_overlay_level};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Codecs for one request, in the platform's own order.
#[derive(Clone, Debug, Default)]
pub struct Candidates {
    pub decoders: Vec<CodecCandidate>,
    pub encoders: Vec<CodecCandidate>,
}

#[derive(Debug)]
pub enum Poll {
    Unit(Unit),
    Ended,
    /// Nothing within the wait.
    Pending,
    /// The system refused pixels of the overlay, of all or of a part of it.
    /// Pictures keep the last one until the whole is sent again.
    OverlayFailed {
        whole: bool,
    },
}

/// One started pipeline. Dropping it releases its codecs and surfaces.
pub trait CodecStream: Send {
    fn poll(&mut self, wait: Duration) -> Result<Poll, Failure>;
    fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String>;
    /// Takes back the pixels of an update that no picture was drawn with yet,
    /// true if there were any. A pipeline that draws on its own thread must
    /// hold at most one: the next update then covers both.
    fn recall_overlay(&mut self) -> Result<bool, String> {
        Ok(false)
    }
    fn facts(&mut self) -> StreamFacts {
        StreamFacts::default()
    }
}

pub trait CodecPlatform: Send + Sync {
    fn name(&self) -> &'static str;
    fn candidates(&self, request: &Request) -> Result<Candidates, Failure>;
    /// `board` is where a drawing thread finds its scenes (`Board::find`);
    /// zero sends pixels through `CodecStream::set_overlay`.
    fn start(
        &self,
        request: &Request,
        decoder: Option<&CodecCandidate>,
        encoder: &CodecCandidate,
        board: i64,
    ) -> Result<Box<dyn CodecStream>, Failure>;
    /// See [`Compositor::hardware`].
    fn hardware(&self) -> Option<super::Hardware> {
        None
    }
}

/// Profile and level of an H.264 stream; the size is fixed per output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Signature {
    pub profile: u8,
    pub level: u8,
}
impl Signature {
    /// From the first SPS of an Annex B key unit.
    pub(crate) fn parse(unit: &[u8]) -> Option<Self> {
        unit.windows(7)
            .find(|w| w[..3] == [0, 0, 1] && w[3] & 0x1f == 7)
            .map(|w| Self {
                profile: w[4],
                level: w[6],
            })
    }
    /// A decoder set up for `published` also decodes this: the same profile
    /// at no higher level.
    fn continues(self, published: Self) -> bool {
        self.profile == published.profile && self.level <= published.level
    }
    /// The companion's `0xPPLL`; zero means it has none.
    pub(crate) fn from_wire(value: u32) -> Option<Self> {
        (value != 0).then_some(Self {
            profile: (value >> 8) as u8,
            level: value as u8,
        })
    }
    pub(crate) fn wire(self) -> u32 {
        u32::from(self.profile) << 8 | u32::from(self.level)
    }
}

/// What one published output has to remember between its segments.
pub struct Session {
    pub recorder: Recorder,
    pub pulse: super::pulse::Pulse,
    state: Mutex<Memory>,
}
impl Default for Session {
    fn default() -> Self {
        let session = Self::remembering(Recorder::default(), Switches::read(), ladder::process());
        session.with(|m| {
            m.overlay = switches::overlay_level();
            m.remembers = true;
        });
        session
    }
}
#[derive(Default)]
struct Memory {
    /// Offer NV12 to Media Foundation's hardware encoder.
    nv12: bool,
    ladder: Ladder,
    /// How the overlay is drawn; only ever goes down.
    overlay: OverlayLevel,
    context_losses: u32,
    /// Later outputs of this process start no higher either.
    remembers: bool,
    /// Of the first key picture: the receiver's decoder was set up with it.
    signature: Option<Signature>,
    /// The receiver sets its decoder up anew for every segment anyway.
    alone: bool,
    level: u8,
    encoder: Option<String>,
    suspects: Vec<String>,
}
impl Session {
    pub fn new(recorder: Recorder) -> Self {
        Self::with_switches(recorder, Switches::default())
    }
    /// An output on its own: nothing worked before it.
    pub(crate) fn with_switches(recorder: Recorder, switches: Switches) -> Self {
        Self::remembering(recorder, switches, Worked::default())
    }
    fn remembering(recorder: Recorder, switches: Switches, worked: Worked) -> Self {
        Self {
            recorder,
            pulse: Default::default(),
            state: Mutex::new(Memory {
                nv12: switches.mf_nv12,
                ladder: Ladder::new(switches, worked),
                ..Default::default()
            }),
        }
    }
    /// For another address of the same cast: what works and what failed on this
    /// machine is known, but the receiver sets its decoder up anew.
    pub(crate) fn following(&self) -> Self {
        let state = self.with(|m| Memory {
            nv12: m.nv12,
            ladder: m.ladder.following(),
            overlay: m.overlay,
            context_losses: m.context_losses,
            remembers: m.remembers,
            encoder: m.encoder.clone(),
            suspects: m.suspects.clone(),
            ..Default::default()
        });
        Self {
            recorder: Recorder::new(self.recorder.timing()),
            pulse: Default::default(),
            state: Mutex::new(state),
        }
    }
    fn with<T>(&self, action: impl FnOnce(&mut Memory) -> T) -> T {
        action(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }
    pub(crate) fn nv12(&self) -> bool {
        self.with(|m| m.nv12)
    }
    /// The hardware encoder does not work with NV12 from memory, so pauses and
    /// cards could not continue a GPU's stream either.
    pub(crate) fn refuse_nv12(&self) {
        self.with(|m| m.nv12 = false);
        self.step_down(Cause::MemoryInput, None, None, Situation::default());
    }
    /// Where the next song segment runs.
    pub(crate) fn place(&self) -> Place {
        self.with(|m| m.ladder.place())
    }
    /// A song segment failed on `cause`, on `adapter`. Where to run it next,
    /// unless only the rules for a failed song are left.
    pub(crate) fn step_down(
        &self,
        cause: Cause,
        lacks: Option<&'static str>,
        adapter: Option<[u32; 2]>,
        now: Situation,
    ) -> Option<Place> {
        let step = self.with(|m| m.ladder.step(cause, now))?;
        self.recorder.stepped(step, lacks, adapter);
        Some(step.to)
    }
    /// A call into the companion never came back.
    pub(crate) fn lost(&self) {
        self.with(|m| m.ladder.lost());
    }
    /// Only the system's software encoder opened.
    pub(crate) fn no_hardware_encoder(&self) {
        self.step_down(Cause::NoHardwareEncoder, None, None, Situation::default());
    }
    /// A song's pictures came out at this level.
    pub(crate) fn proved(&self, level: Level) {
        if let Some(step) = self.with(|m| m.ladder.proved(level)) {
            self.recorder.stepped(step, None, None);
        }
    }
    pub fn overlay_level(&self) -> OverlayLevel {
        self.with(|m| m.overlay)
    }
    /// For tests that choose the level themselves.
    #[cfg(any(test, feature = "cast-skia"))]
    pub(crate) fn begin_at(&self, level: OverlayLevel) {
        self.with(|m| m.overlay = level);
    }
    /// The overlay failed at level `ran`. Returns what draws the rest of this
    /// output, `None` when only another codec pair is left.
    pub fn overlay_fault(
        &self,
        ran: OverlayLevel,
        fault: OverlayFault,
        lacks: Option<&'static str>,
    ) -> Option<OverlayLevel> {
        let (next, remembers) = self.with(|m| {
            // Another report already led further down.
            if m.overlay < ran {
                return (None, false);
            }
            m.context_losses += u32::from(fault == OverlayFault::ContextLost);
            let next = next_overlay_level(ran, fault, m.context_losses);
            m.overlay = next.unwrap_or(ran);
            self.recorder.overlay_step(ran, next, fault, lacks);
            (Some(next), m.remembers)
        });
        let Some(next) = next else {
            return Some(self.overlay_level());
        };
        if let Some(level) = next.filter(|_| remembers) {
            switches::overlay_ceiling(level);
        }
        eprintln!("[cast] overlay {} failed: {}", ran.name(), fault.name());
        next
    }
    /// What later segments have to continue.
    pub(crate) fn signature(&self) -> Option<Signature> {
        self.with(|m| {
            m.signature.map(|first| Signature {
                level: first.level.max(m.level),
                ..first
            })
        })
    }
    /// Records the first signature; later ones must continue it.
    pub(crate) fn admit(&self, signature: Signature) -> bool {
        self.with(|m| {
            m.signature.get_or_insert(signature);
        });
        let published = self.signature().expect("recorded");
        self.with(|m| m.alone) || signature.continues(published)
    }
    /// Songs of this output can need up to this level.
    pub(crate) fn expect_level(&self, level: u8) {
        self.with(|m| m.level = level);
    }
    /// Songs with parameters of their own lie between the segments made here:
    /// those need not fit each other.
    pub(crate) fn each_segment_stands_alone(&self) {
        self.with(|m| m.alone = true);
    }
    fn suspect(&self, component: &str) {
        self.with(|m| {
            if m.suspects.len() < 16 && !m.suspects.iter().any(|name| name == component) {
                m.suspects.push(component.to_owned());
            }
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Longest single wait; cancellation is observed between waits.
    pub poll: Duration,
    /// Until one pair's first key picture.
    pub first: Duration,
    /// All attempts of one stream together.
    pub start: Duration,
    /// Without output once a stream is running.
    pub stall: Duration,
    /// Before repeating a pair that lacked resources.
    pub backoff: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            poll: Duration::from_millis(200),
            first: Duration::from_secs(4),
            start: Duration::from_secs(8),
            stall: Duration::from_secs(5),
            backoff: Duration::from_millis(250),
        }
    }
}

pub struct Selecting<P> {
    platform: Arc<P>,
    limits: Limits,
}
impl<P: CodecPlatform + 'static> Selecting<P> {
    pub fn new(platform: P) -> Self {
        Self::with_limits(platform, Limits::default())
    }
    pub fn with_limits(platform: P, limits: Limits) -> Self {
        Self {
            platform: Arc::new(platform),
            limits,
        }
    }
}
impl<P: CodecPlatform + 'static> Compositor for Selecting<P> {
    fn name(&self) -> &'static str {
        self.platform.name()
    }
    fn hardware(&self) -> Option<super::Hardware> {
        self.platform.hardware()
    }
    fn open(&self, request: &Request, session: &Arc<Session>) -> Result<Box<dyn Stream>, Failure> {
        let Candidates { decoders, encoders } = self.platform.candidates(request)?;
        let (suspects, pinned) = session.with(|m| (m.suspects.clone(), m.encoder.clone()));
        let mut order = rank(&encoders, &suspects);
        // The published stream continues on its own encoder when it can.
        if let Some(at) = pinned.and_then(|name| {
            order
                .iter()
                .position(|i| encoders[*i].name == name && !suspects.contains(&name))
        }) {
            order[..=at].rotate_right(1);
        }
        let pick = |list: Vec<CodecCandidate>, order: Vec<usize>| -> Vec<CodecCandidate> {
            order.into_iter().map(|i| list[i].clone()).collect()
        };
        let encoders = pick(encoders, order);
        let decoders = (request.source != Source::Blank).then(|| {
            let order = rank(&decoders, &suspects);
            pick(decoders, order)
        });
        if encoders.is_empty() {
            return Err(Failure::new(
                FailureKind::Initialization,
                CodecSide::Encoder,
                "no usable encoder",
            ));
        }
        if decoders.as_ref().is_some_and(Vec::is_empty) {
            // Nothing here decodes this file; other songs may still play.
            return Err(Failure::new(
                FailureKind::Source,
                CodecSide::Decoder,
                "no usable decoder",
            ));
        }
        let level = session.overlay_level();
        session.recorder.overlay_level(level);
        Ok(Box::new(SelectingStream {
            #[cfg(feature = "cast-skia")]
            board: (level == OverlayLevel::Skia).then(|| Board::new(session.clone())),
            platform: self.platform.clone(),
            request: request.clone(),
            session: session.clone(),
            limits: self.limits,
            decoders,
            encoders,
            attempts: Vec::new(),
            opened: Instant::now(),
            overlay: None,
            active: None,
            ended: false,
            failure: None,
        }))
    }
}

struct Active {
    stream: Box<dyn CodecStream>,
    decoder: Option<usize>,
    encoder: usize,
    started: Instant,
    /// Time spent waiting for output; the muxer's own pauses do not count.
    waited: Duration,
    confirmed: bool,
    /// The damage of the last update it got; `None` was a whole picture.
    sent: Option<Vec<Rect>>,
}
impl Active {
    /// Damage is relative to the update before it, so one that was replaced
    /// before any picture showed it must stay part of the next.
    fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String> {
        let missed = self.stream.recall_overlay()?;
        let damage = match (missed, &self.sent, overlay.damage) {
            (false, _, damage) => damage.map(<[Rect]>::to_vec),
            (true, Some(before), Some(now)) => {
                Some(area::disjoint(before.iter().chain(now).copied()))
            }
            (true, _, _) => None,
        };
        self.stream.set_overlay(Overlay {
            damage: damage.as_deref(),
            ..overlay
        })?;
        self.sent = damage;
        Ok(())
    }
}

/// The whole overlay, kept while its stream may still have to start over.
struct Kept {
    rgba: Vec<u8>,
    visible: Vec<Rect>,
    countdown: Option<Countdown>,
}
impl Kept {
    fn overlay(&self) -> Overlay<'_> {
        Overlay {
            rgba: &self.rgba,
            damage: None,
            visible: &self.visible,
            countdown: self.countdown.as_ref(),
        }
    }
}

struct SelectingStream<P> {
    /// Takes scenes instead of pixels for all attempts of this stream, even
    /// after the level went down.
    #[cfg(feature = "cast-skia")]
    board: Option<Arc<Board>>,
    platform: Arc<P>,
    request: Request,
    session: Arc<Session>,
    limits: Limits,
    decoders: Option<Vec<CodecCandidate>>,
    encoders: Vec<CodecCandidate>,
    attempts: Vec<Attempt>,
    opened: Instant,
    /// Kept only until a pair is confirmed, to replay it on the next one.
    overlay: Option<Kept>,
    active: Option<Active>,
    ended: bool,
    failure: Option<Failure>,
}

fn sleep(duration: Duration, cancelled: &AtomicBool) {
    let until = Instant::now() + duration;
    while !cancelled.load(Ordering::Acquire) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        std::thread::sleep(left.min(Duration::from_millis(20)));
    }
}

impl<P: CodecPlatform> SelectingStream<P> {
    fn component(&self, side: CodecSide, decoder: Option<usize>, encoder: usize) -> Option<String> {
        match side {
            CodecSide::Decoder => Some(self.decoders.as_ref()?[decoder?].name.clone()),
            CodecSide::Encoder => Some(self.encoders[encoder].name.clone()),
            CodecSide::Pipeline => None,
        }
    }

    fn record(&self, decoder: Option<usize>, encoder: usize, started: Instant) -> AttemptFacts {
        let name = |side| {
            self.component(side, decoder, encoder)
                .map(|name| component_name(&name))
        };
        AttemptFacts {
            at_ms: 0,
            decoder: name(CodecSide::Decoder),
            encoder: name(CodecSide::Encoder).unwrap_or_default(),
            outcome: "running",
            side: None,
            elapsed_ms: started.elapsed().as_millis() as u64,
            release_ms: None,
        }
    }

    /// An attempt ended before it was usable: release it, then remember why.
    fn retire(
        &mut self,
        failure: Failure,
        decoder: Option<usize>,
        encoder: usize,
        started: Instant,
        stream: Option<Box<dyn CodecStream>>,
    ) {
        let mut facts = self.record(decoder, encoder, started);
        facts.outcome = failure.kind.code();
        facts.side = Some(side_code(failure.side));
        if let Some(stream) = stream {
            let releasing = Instant::now();
            drop(stream);
            facts.release_ms = Some(releasing.elapsed().as_millis() as u64);
        }
        self.session.recorder.attempt(facts);
        // Later segments of this output start with its peers instead.
        if !matches!(
            failure.kind,
            FailureKind::Resources | FailureKind::GpuContextLost | FailureKind::Source
        ) && let Some(name) = self.component(failure.side, decoder, encoder)
        {
            self.session.suspect(&name);
        }
        eprintln!("[cast] compositor attempt failed: {failure}");
        self.attempts.push(Attempt {
            decoder,
            encoder,
            side: failure.side,
            fault: failure.kind.fault(),
        });
        self.failure = Some(failure);
    }

    fn start(&mut self, cancelled: &AtomicBool) -> Result<(), Failure> {
        let exhausted = |failure: &mut Option<Failure>| {
            failure.take().unwrap_or_else(|| {
                Failure::new(
                    FailureKind::Initialization,
                    CodecSide::Pipeline,
                    "no codec pair",
                )
            })
        };
        if !self.attempts.is_empty() && self.opened.elapsed() >= self.limits.start {
            return Err(exhausted(&mut self.failure));
        }
        let Some((decoder, encoder)) = next_pair(
            self.decoders.as_ref().map(Vec::len),
            self.encoders.len(),
            &self.attempts,
        ) else {
            return Err(exhausted(&mut self.failure));
        };
        if self.attempts.last().is_some_and(|last| {
            matches!(last.fault, CodecFault::Resources | CodecFault::ContextLost)
        }) {
            sleep(self.limits.backoff, cancelled);
            if cancelled.load(Ordering::Acquire) {
                return Err(Failure::cancelled());
            }
        }
        #[cfg(feature = "cast-skia")]
        let board = self.board.as_ref().map_or(0, |board| board.id());
        #[cfg(not(feature = "cast-skia"))]
        let board = 0;
        let started = Instant::now();
        let opened = self.platform.start(
            &self.request,
            decoder.map(|i| &self.decoders.as_ref().expect("decoders")[i]),
            &self.encoders[encoder],
            board,
        );
        let mut stream = match opened {
            Ok(stream) => stream,
            Err(failure) => {
                self.retire(failure, decoder, encoder, started, None);
                return Ok(());
            }
        };
        if let Some(kept) = &self.overlay
            && let Err(detail) = stream.set_overlay(kept.overlay())
        {
            let failure = Failure::new(FailureKind::Backend, CodecSide::Pipeline, detail);
            self.retire(failure, decoder, encoder, started, Some(stream));
            return Ok(());
        }
        self.active = Some(Active {
            stream,
            decoder,
            encoder,
            started,
            waited: Duration::ZERO,
            confirmed: false,
            sent: None,
        });
        Ok(())
    }

    /// The first key picture of a pair, or a later one: is it continuable?
    fn admit(&mut self, unit: &Unit) -> Result<(), Failure> {
        let active = self.active.as_mut().expect("active pair");
        if !unit.key {
            return if active.confirmed {
                Ok(())
            } else {
                Err(Failure::new(
                    FailureKind::Backend,
                    CodecSide::Encoder,
                    "stream does not start with a key picture",
                ))
            };
        }
        let signature = Signature::parse(&unit.data).ok_or_else(|| {
            Failure::new(
                FailureKind::Backend,
                CodecSide::Encoder,
                "key picture without parameter sets",
            )
        })?;
        if !self.session.admit(signature) {
            return Err(Failure::new(
                FailureKind::IncompatibleParameters,
                CodecSide::Encoder,
                "another profile or a higher level than the published stream",
            ));
        }
        if !active.confirmed {
            active.confirmed = true;
            let (decoder, encoder, started) = (active.decoder, active.encoder, active.started);
            self.overlay = None;
            let name = self.encoders[encoder].name.clone();
            self.session.with(|m| m.encoder = Some(name));
            self.session.recorder.running(
                decoder.map(|i| Component::from(&self.decoders.as_ref().expect("decoders")[i])),
                Component::from(&self.encoders[encoder]),
            );
            self.session
                .recorder
                .attempt(self.record(decoder, encoder, started));
        }
        Ok(())
    }

    /// Ends the pair: the next attempt when it never worked, otherwise a
    /// failure of the segment, whose next start avoids this component.
    fn fail(&mut self, mut failure: Failure) -> Result<(), Failure> {
        let mut active = self.active.take().expect("active pair");
        let facts = active.stream.facts();
        if failure.kind == FailureKind::GpuContextLost {
            let level = self.session.overlay_level();
            (self.session).overlay_fault(level, OverlayFault::ContextLost, None);
        }
        if failure.side == CodecSide::Pipeline
            && matches!(
                failure.kind,
                FailureKind::FirstFrameTimeout | FailureKind::Stalled
            )
        {
            // Nothing decoded yet points at the decoder, otherwise at the
            // encoder. A running pipeline does not say which side stopped.
            if !active.confirmed {
                failure.side = if active.decoder.is_some() && facts.marks.first_decoded_us.is_none()
                {
                    CodecSide::Decoder
                } else {
                    CodecSide::Encoder
                };
            }
        }
        if failure.component.is_none() {
            failure.component = self
                .component(failure.side, active.decoder, active.encoder)
                .map(|name| component_name(&name));
        }
        self.session
            .recorder
            .absorb(facts, active.started, "latency");
        if !active.confirmed && failure.kind != FailureKind::Cancelled {
            self.retire(
                failure,
                active.decoder,
                active.encoder,
                active.started,
                Some(active.stream),
            );
            return Ok(());
        }
        drop(active.stream);
        if !matches!(
            failure.kind,
            FailureKind::Resources | FailureKind::Source | FailureKind::Cancelled
        ) && let Some(name) = self.component(failure.side, active.decoder, active.encoder)
        {
            self.session.suspect(&name);
        }
        Err(failure)
    }
}

impl<P: CodecPlatform> Stream for SelectingStream<P> {
    fn next(&mut self, cancelled: &AtomicBool) -> Result<Option<Unit>, Failure> {
        loop {
            if cancelled.load(Ordering::Acquire) {
                return Err(Failure::cancelled());
            }
            if self.ended {
                return Ok(None);
            }
            let Some(active) = self.active.as_mut() else {
                self.start(cancelled)?;
                continue;
            };
            let polled = Instant::now();
            let result = active.stream.poll(self.limits.poll);
            active.waited += polled.elapsed();
            let (waited, confirmed) = (active.waited, active.confirmed);
            match result {
                Ok(Poll::Unit(unit)) => {
                    active.waited = Duration::ZERO;
                    let admitted = self.admit(&unit);
                    match admitted {
                        Ok(()) => return Ok(Some(unit)),
                        Err(failure) => self.fail(failure)?,
                    }
                }
                Ok(Poll::Ended) => self.ended = true,
                Ok(Poll::OverlayFailed { whole }) => {
                    // A part refused before the level went down changes nothing.
                    let ran = match whole {
                        true => OverlayLevel::Whole,
                        false => OverlayLevel::Regional,
                    };
                    let next = (self.session).overlay_fault(ran, OverlayFault::Upload, None);
                    if next.is_none() {
                        self.fail(Failure::new(
                            FailureKind::Backend,
                            CodecSide::Pipeline,
                            "overlay upload",
                        ))?;
                    }
                }
                Ok(Poll::Pending) => {
                    let (limit, kind) = if confirmed {
                        (self.limits.stall, FailureKind::Stalled)
                    } else {
                        let left = self.limits.start.saturating_sub(self.opened.elapsed());
                        (
                            self.limits.first.min(left.max(self.limits.poll)),
                            FailureKind::FirstFrameTimeout,
                        )
                    };
                    if waited >= limit {
                        self.fail(Failure::new(
                            kind,
                            CodecSide::Pipeline,
                            format!("no output for {} ms", waited.as_millis()),
                        ))?;
                    }
                }
                Err(failure) => self.fail(failure)?,
            }
        }
    }
    fn overlay_level(&self) -> OverlayLevel {
        self.session.overlay_level()
    }
    #[cfg(feature = "cast-skia")]
    fn board(&self) -> Option<&Arc<Board>> {
        self.board.as_ref()
    }
    fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String> {
        if !self.active.as_ref().is_some_and(|a| a.confirmed) {
            let countdown = (overlay.countdown.cloned())
                .or_else(|| self.overlay.take().and_then(|kept| kept.countdown));
            let bands = overlay.countdown.map_or(0, |card| card.bands.len());
            self.overlay = Some(Kept {
                rgba: overlay.rgba.to_vec(),
                visible: overlay.visible.to_vec(),
                countdown,
            });
            self.session
                .recorder
                .copied(CopyKind::Overlay, overlay.rgba.len() + bands);
        }
        match &mut self.active {
            Some(active) => active.set_overlay(overlay),
            None => Ok(()),
        }
    }
    fn observe(&mut self) {
        if let Some(active) = &mut self.active {
            let facts = active.stream.facts();
            self.session
                .recorder
                .absorb(facts, active.started, "latency");
        }
    }
}

#[cfg(test)]
#[path = "select_tests.rs"]
mod tests;
