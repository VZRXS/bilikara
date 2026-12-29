// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a person asks of a composited cast, on its way to the receiver.
//!
//! The stream is made ahead and the receiver buffers it, so that whatever is
//! only drawn into it shows seconds later. A pause is therefore the receiver's
//! own: it stands still at once, and the stream, its clock and its reader wait
//! at the same place. A seek and another song by hand begin a new address at
//! their target. A receiver that does not take part gets the change drawn into
//! its stream. Songs that follow each other by themselves never come here.
//! Another pitch or delay is made into the stream like the volume, and once
//! nobody turns it any more it begins a new address too.
use super::live_pause::{HOLD_LIMIT, IDLE_CLOSE, PLAY_LIMIT};
use super::*;
use crate::app_state::cast::LivePause as Support;
use bilikara_rust::output_audio::OffsetMode;
use diagnostics::{
    CompositeControl, CompositeControlKind as Kind, CompositeControlWay as Way, LivePauseFacts,
};

/// Presses that follow each other within this time lead to one new address.
const SETTLE: Duration = Duration::from_millis(300);
/// A receiver that reads the stream and does not say that it plays is taken to
/// play after this much of it.
const SAYS_PLAYING: Duration = Duration::from_secs(5);

/// Pitch and delay stay the same this long before they begin a new address:
/// steps that follow each other cost one break.
const ADJUSTED: Duration = Duration::from_millis(800);
/// About how long a new address takes until it plays. After another pitch or
/// delay the song goes on where it would have been by then.
const REOPENS: f64 = 0.8;
/// So near its end a song keeps its address, and hears the rest of the change
/// when its stream gets there.
const LAST_ADJUSTED: f64 = 8.0;

/// What a stream was made with that the receiver should not hear only when it
/// has played all it has. A gradual delay is meant to come slowly, without a
/// break; the volume is turned step by step.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sound {
    /// The incarnation of the song.
    song: String,
    item: String,
    key_shift: i32,
    offset_ms: i32,
}
impl Sound {
    pub fn now(app: &crate::app_state::AppState) -> Option<Self> {
        let facts = app.native_output_audio_facts().ok()?;
        Some(Self {
            song: facts.source.1,
            item: facts.source.0,
            key_shift: facts.settings.key_shift,
            offset_ms: facts.settings.av_offset_ms,
        })
    }
}

/// A published stream and what the receiver did with it.
pub(super) struct Running {
    pub consumption: ConsumptionWatch,
    pub show: show::Show,
    pub output: u64,
    pub generation: u64,
    pub track: Track,
    pub began: Since,
    pub seen_playing: bool,
    pub restarted: bool,
    /// Endpoint bytes before this show's URI went out.
    pub bytes_before: u64,
    pub clock: show::ReceiverClock,
    /// Of the receiver's answers.
    pub sinks: Vec<String>,
    /// The last answer that said PLAYING.
    playing_at: Option<Instant>,
    /// The last STOPPED that counted.
    stopped_at: Option<Instant>,
    hold: Option<Hold>,
    /// The Host is paused, and the receiver will be once it plays.
    pause_due: bool,
    /// A seek while the stream showed a still picture.
    sought: bool,
    /// The Host left the song by its Next, not by a choice in the list.
    pub next_pressed: bool,
    /// What the receiver hears, or will without another address.
    sound: Option<Sound>,
    /// What it should hear instead, and since when.
    adjusted: Option<(Sound, Instant)>,
}

/// The receiver stands still by itself.
struct Hold {
    since: Instant,
    /// Where the song stood on the screen.
    position: f64,
    item: PlaylistItem,
    settings: Option<media::Baked>,
    learned: Support,
    /// The newest RelTime, if it moved with the stream before.
    rel_time: Option<Duration>,
    /// The last answer that said PAUSED.
    paused_at: Instant,
    reader_lost: Option<Instant>,
    /// A seek meanwhile. The receiver keeps its picture until it plays again.
    moved: bool,
    resumed: Option<Resumed>,
}
struct Resumed {
    asked: Instant,
    at: Instant,
    /// By the receiver's own remote control.
    remote: bool,
    /// It said PLAYING since, and where it was then.
    playing: Option<Instant>,
    rel_time: Option<Duration>,
}
impl Hold {
    fn facts(&self, fallback: Option<&'static str>) -> LivePauseFacts {
        let resumed = self.resumed.as_ref();
        let end = resumed.map_or_else(Instant::now, |r| r.at);
        LivePauseFacts {
            active_since: (fallback.is_none() && resumed.is_none()).then_some(self.since),
            method: match fallback {
                None => "in_place",
                Some("pause_limit" | "reader_closed") => "still_picture",
                Some(_) => "new_address",
            },
            fallback,
            duration_ms: end.saturating_duration_since(self.since).as_millis() as u64,
            resume_ms: resumed
                .filter(|_| fallback.is_none())
                .and_then(|r| Some(r.playing?.duration_since(r.asked).as_millis() as u64)),
            learned: self.learned,
        }
    }
}

/// Why a stream cannot go on.
pub(super) enum Leave {
    /// For what somebody asked at this moment.
    Asked(Kind, Instant),
    /// The receiver could not stay paused: its new address shows a still.
    Still,
    /// The person at the receiver left its player during a pause.
    Parked,
}

/// Between two addresses. `State::position` and `State::paused` say where and
/// how the next one begins, `State::held_show` that the receiver itself is to
/// stand still there.
pub(super) struct Opening {
    pub shared: Arc<show::Shared>,
    pub sinks: Vec<String>,
    /// The song that the receiver showed last.
    pub before: (String, String),
    pub asked: Option<(Kind, Instant)>,
    lag: Option<Duration>,
    /// The receiver never stays paused: it gets a still picture instead.
    pub rebuild: bool,
    /// Nothing is sent until the Host is to play again.
    pub parked: bool,
    next_pressed: bool,
}
impl Opening {
    /// The newest press is what the next address answers.
    fn ask(&mut self, kind: Kind) {
        self.asked = Some((kind, Instant::now()));
        self.parked = false;
    }
    pub fn cause(&self) -> EnteredBy {
        match self.asked {
            Some((Kind::Change, _)) if self.next_pressed => EnteredBy::ManualNext,
            Some((Kind::Change, _)) => EnteredBy::ManualSelect,
            _ => EnteredBy::Restart,
        }
    }
    /// Nobody pressed anything for a moment.
    pub async fn settled(&self) {
        if let Some((_, at)) = self.asked {
            tokio::time::sleep_until((at + SETTLE).into()).await;
        }
    }

    /// What arrived since is part of the same change.
    pub fn take(&mut self, app: &mut crate::app_state::AppState) -> Result<(), ApiError> {
        let program = app.current_program()?;
        let s = &mut app.native().cast;
        match s.control.take() {
            Some(Control::Seek(target)) => {
                s.position = target;
                // Into the song, past the screen that announces it.
                self.before = show::on_now(app)?.song;
                if !self.parked {
                    self.ask(Kind::Seek);
                }
            }
            // `follow` sees that the queue has moved.
            Some(Control::Next) => {
                self.next_pressed = advance_locked(app, program.playback_generation).is_ok();
            }
            Some(Control::Pause) => s.pause_show(!self.rebuild),
            Some(Control::Play) => {
                (s.paused, s.held_show) = (false, None);
                if self.parked {
                    self.ask(Kind::Resume);
                }
            }
            other => {
                s.control = other;
                return Ok(());
            }
        }
        let s = &mut app.native().cast;
        s.control_busy = s.control.is_some();
        s.observation_sequence = s.observation_sequence.saturating_add(1);
        app.native().revision += 1;
        self.follow(app)
    }
    /// The Host moved on to another song meanwhile.
    pub fn follow(&mut self, app: &mut crate::app_state::AppState) -> Result<(), ApiError> {
        let now = show::on_now(app)?;
        if now.program != self.shared.on().program {
            self.shared.go_on(now);
            follow_program(app)?;
            self.ask(Kind::Change);
        }
        Ok(())
    }
}

/// Resolves when a start in progress no longer leads where the Host wants to
/// go. A pause changes nothing about that: the receiver stands still as soon as
/// it plays, or finds a still picture if it never does (`rebuild`).
pub(super) async fn superseded(id: u64, picture: ShowKind, shared: &show::Shared, rebuild: bool) {
    let program = shared.on().program;
    loop {
        let over = with_app(|app| {
            let now = app.current_program()?.program_epoch;
            let s = &mut app.native().cast;
            if s.operation == id && matches!(s.control, Some(Control::Pause | Control::Play)) {
                match s.control.take() {
                    Some(Control::Pause) => s.pause_show(!rebuild),
                    _ => (s.paused, s.held_show) = (false, None),
                }
                s.control_busy = false;
                s.observation_sequence = s.observation_sequence.saturating_add(1);
                app.native().revision += 1;
                shared.retarget();
            }
            let s = &app.native().cast;
            Ok(s.operation != id
                || s.handoff.retiring()
                || !s.output_enabled
                || matches!(s.control, Some(Control::Seek(_) | Control::Next))
                || target_show(s) != picture
                || now != program)
        });
        if over.unwrap_or(true) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

impl Running {
    pub fn new(
        show: show::Show,
        (output, generation): (u64, u64),
        track: Track,
        bytes_before: u64,
        sinks: Vec<String>,
        pause_due: bool,
        sound: Option<Sound>,
    ) -> Self {
        show.shared.await_receiver();
        Self {
            consumption: ConsumptionWatch::default(),
            show,
            output,
            generation,
            track,
            began: Since::now(),
            seen_playing: false,
            restarted: false,
            bytes_before,
            clock: show::ReceiverClock::default(),
            sinks,
            playing_at: None,
            stopped_at: None,
            hold: None,
            pause_due,
            sought: false,
            next_pressed: false,
            sound,
            adjusted: None,
        }
    }
    /// The receiver stands still and nobody asked it to go on.
    pub fn stands(&self) -> bool {
        self.hold.as_ref().is_some_and(|h| h.resumed.is_none())
    }
    /// What `State::position` says is newer than what is on the screen.
    pub fn sought(&self) -> bool {
        self.hold.as_ref().is_some_and(|h| h.moved)
    }
    pub fn next_poll(&self) -> Duration {
        let resuming = self.hold.is_some() && !self.stands();
        let starting = !self.seen_playing && self.began.elapsed() < Duration::from_secs(10);
        Duration::from_millis(match () {
            () if resuming => 250,
            () if starting => 500,
            () if self.stands() => 1_000,
            () => 2_000,
        })
    }
    /// Polls come more often than a STOPPED may count.
    pub fn counts_stop(&mut self) -> bool {
        let now = Instant::now();
        let due = self
            .stopped_at
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(1_900));
        if due {
            self.stopped_at = Some(now);
        }
        due
    }
    /// Lets the Host's clock run once the receiver plays: by its own word, or
    /// after a while for one that says nothing. `answers`: it can be asked.
    pub fn await_playing(&self, answers: bool) {
        let shared = &self.show.shared;
        let Some(elapsed) = shared.elapsed().filter(|_| shared.awaited()) else {
            return;
        };
        if self.seen_playing {
            shared.started(elapsed.saturating_sub(self.clock.joined_at()));
        } else if !answers || elapsed >= SAYS_PLAYING {
            shared.started(Duration::ZERO);
        }
    }
}

/// One composited cast's session with its receiver.
pub(super) struct Stage<'a>(pub live_pause::Session<'a>);

impl Stage<'_> {
    fn note(
        &self,
        output: u64,
        kind: Kind,
        way: Option<Way>,
        confirmed: Option<Duration>,
        lag: Option<Duration>,
    ) {
        let ms = |time: Duration| time.as_millis() as u64;
        self.0.trace.composite_control(
            output,
            CompositeControl {
                kind,
                way,
                confirmed_ms: confirmed.map(ms),
                receiver_lag_ms: lag.map(ms),
            },
        );
    }

    /// The receiver has the address that `opening` led to.
    pub fn opened(&self, output: u64, opening: &Opening) {
        if let Some((kind, asked)) = opening.asked {
            let way = Some(Way::NewAddress);
            self.note(output, kind, way, Some(asked.elapsed()), opening.lag);
        }
    }

    pub async fn retire(&self, r: Running) {
        let shared = r.show.shared.clone();
        r.show.stop().await;
        let trace = self.0.trace;
        trace.composite_timing(r.output, shared.timing());
        trace.composite_pipeline(r.output, shared.pipeline());
        trace.complete_output(r.output, Default::default());
    }

    /// Ends a stream that another address takes over from. The receiver plays
    /// what it has until then.
    pub async fn leave(&self, r: Running, why: Leave) -> Result<Opening, ApiError> {
        let shared = r.show.shared.clone();
        let rebuild = self.0.learned().unwrap_or_default() == Support::Rebuild;
        with_app(|app| {
            let s = &mut app.native().cast;
            if s.operation != self.0.id {
                return Err(error("cancelled"));
            }
            s.delivered = false;
            app.native().revision += 1;
            Ok(())
        })?;
        let mut opening = Opening {
            shared: shared.clone(),
            sinks: r.sinks.clone(),
            before: shared.on().song,
            asked: None,
            lag: shared.known_lag(),
            rebuild,
            parked: matches!(why, Leave::Parked),
            next_pressed: r.next_pressed,
        };
        let mut ended = EndedBy::Interrupted;
        if let Leave::Asked(kind, at) = why {
            opening.asked = Some((kind, at));
            if kind == Kind::Change {
                ended = EndedBy::Manual;
            }
        }
        self.0.trace.ended(r.output, ended);
        self.0.endpoint.clear_generation();
        self.retire(r).await;
        Ok(opening)
    }

    /// Whether somebody chose another song, and how it gets to the receiver:
    /// `Some` for a new address. The first song after an empty queue and one whose
    /// files arrive only now are nobody's choice; they follow their waiting screen.
    pub async fn follow(&self, r: &mut Running) -> Result<Option<Leave>, ApiError> {
        let shared = r.show.shared.clone();
        let (chosen, one_address) = with_app(|app| {
            follow_program(app)?;
            let (now, on) = (show::on_now(app)?, shared.on());
            let one_address = app.native().cast.one_address;
            let changed = now.program != on.program;
            let arrived = on.waits && now.song == on.song;
            let chosen = changed && !on.song.0.is_empty() && !arrived;
            if changed && (!chosen || one_address) {
                shared.go_on(now);
            } else if changed {
                app.native().cast.delivered = false;
            }
            Ok((chosen, one_address))
        })?;
        if !chosen {
            return Ok(None);
        }
        if !one_address {
            return Ok(Some(Leave::Asked(Kind::Change, Instant::now())));
        }
        self.note(
            r.output,
            Kind::Change,
            Some(Way::InStream),
            None,
            shared.known_lag(),
        );
        if r.stands() {
            self.let_go(r).await;
        }
        Ok(None)
    }

    /// The receiver reads on; a pause is a still picture in its stream now.
    async fn let_go(&self, r: &mut Running) {
        update(self.0.id, |s| s.held_show = None);
        (r.hold, r.pause_due) = (None, false);
        r.clock.resumed(r.show.shared.known_lag());
        r.show.shared.retarget();
        r.show.stream.resume_from(Duration::ZERO);
        self.0.endpoint.resume_live_pacing(r.generation);
        self.play_on(r).await;
    }
    async fn play_on(&self, r: &Running) {
        let play = soap(self.0.client.play(self.0.cancel)).await;
        let _ = record(self.0.trace, self.0.connection, Some(r.output), play);
    }

    // ---- pause ----

    pub async fn pause(&self, r: &mut Running) -> Result<(), ApiError> {
        let asked = Instant::now();
        let shared = r.show.shared.clone();
        let (paused, item) = with_app(|app| {
            let item = app.current_program()?.current_item;
            Ok((app.native().cast.paused, item))
        })?;
        if paused && !r.pause_due {
            return Ok(());
        }
        // There is nothing to stop between songs that are not there yet.
        let item = item.filter(|item| item.cache_status == "ready");
        let learned = self.0.learned()?;
        if shared.awaited() && item.is_some() && learned != Support::Rebuild {
            // It has not begun to play and would refuse, or forget it.
            r.pause_due = true;
            update(self.0.id, |s| s.pause_show(true));
            return Ok(());
        }
        r.pause_due = false;
        let lag = shared.known_lag();
        let refused = match &item {
            None => None,
            Some(_) if learned == Support::Rebuild => Some("learned"),
            // It never said that it plays, so it will not say that it stands.
            Some(_) if !r.seen_playing => Some("no_confirmation"),
            Some(item) => match self.0.confirm(r.output).await {
                Ok(at) => {
                    let elapsed = shared.elapsed().unwrap_or_default();
                    let stood = elapsed.saturating_sub(at.elapsed());
                    self.stand(r, item.clone(), stood, learned)?;
                    let way = Some(Way::ReceiverCommand);
                    self.note(r.output, Kind::Pause, way, Some(asked.elapsed()), lag);
                    return Ok(());
                }
                Err(reason) => Some(reason),
            },
        };
        if self.0.cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        let learned = if self.0.rejected_twice(r.generation, refused)? {
            self.0.learn(r.generation, Support::Rebuild);
            Support::Rebuild
        } else {
            learned
        };
        r.hold = None;
        update(self.0.id, |s| s.pause_show(false));
        shared.retarget();
        self.note(r.output, Kind::Pause, Some(Way::InStream), None, lag);
        if let Some(reason) = refused {
            let facts = LivePauseFacts {
                active_since: None,
                method: "still_picture",
                fallback: Some(reason),
                duration_ms: 0,
                resume_ms: None,
                learned,
            };
            self.0.trace.live_pause(r.output, facts);
            // It may stand still without saying so.
            if matches!(reason, "pause_failed" | "no_confirmation") && r.seen_playing {
                self.play_on(r).await;
            }
        }
        Ok(())
    }

    /// The receiver stands still since this moment of the session clock.
    fn stand(
        &self,
        r: &mut Running,
        item: PlaylistItem,
        since: Duration,
        learned: Support,
    ) -> Result<(), ApiError> {
        let shared = &r.show.shared;
        let keepalive = matches!(learned, Support::TryKeepalive | Support::Keepalive);
        r.show.stream.pause_at(since, keepalive);
        r.consumption.reset();
        let (position, settings) = with_app(|app| {
            let settings = media::Baked::current(app, &item);
            let s = &mut app.native().cast;
            if s.operation != self.0.id || self.0.cancel.is_cancelled() {
                return Err(error("cancelled"));
            }
            if let Some(position) = shared.on_air(&item.id) {
                s.position = bounded_position(position, s.duration);
            }
            s.pause_show(true);
            s.receiver_state = Some("paused");
            s.observation_sequence = s.observation_sequence.saturating_add(1);
            let position = s.position;
            app.native().revision += 1;
            Ok((position, settings))
        })?;
        let now = Instant::now();
        let hold = r.hold.insert(Hold {
            since: now,
            position,
            item,
            settings,
            learned,
            rel_time: None,
            paused_at: now,
            reader_lost: None,
            moved: false,
            resumed: None,
        });
        self.0.trace.live_pause(r.output, hold.facts(None));
        Ok(())
    }

    // ---- play ----

    /// `Some`: only another address leads on from here.
    pub async fn play(&self, r: &mut Running, remote: bool) -> Result<Option<Leave>, ApiError> {
        let asked = Instant::now();
        let shared = r.show.shared.clone();
        let lag = shared.known_lag();
        let resume = Leave::Asked(Kind::Resume, asked);
        if !r.stands() {
            let was = with_app(|app| {
                let s = &app.native().cast;
                Ok(s.paused.then_some(s.one_address))
            })?;
            let (Some(one_address), Some(())) = (
                was,
                update(self.0.id, |s| (s.paused, s.held_show) = (false, None)),
            ) else {
                return Ok(None);
            };
            // The receiver had not even begun.
            if std::mem::take(&mut r.pause_due) {
                return Ok(None);
            }
            if std::mem::take(&mut r.sought) && !one_address {
                return Ok(Some(resume));
            }
            shared.retarget();
            self.note(r.output, Kind::Resume, Some(Way::InStream), None, lag);
            return Ok(None);
        }
        let hold = r.hold.as_ref().expect("it stands");
        let (settings, one_address) = with_app(|app| {
            let settings = media::Baked::current(app, &hold.item);
            Ok((settings, app.native().cast.one_address))
        })?;
        let reason = if hold.moved && !one_address {
            Some("seek")
        } else if hold.settings != settings && !one_address {
            Some("settings_changed")
        } else if !self.0.attached(r.generation) {
            Some("resume_reader_closed")
        } else if !remote
            && record(
                self.0.trace,
                self.0.connection,
                Some(r.output),
                soap(self.0.client.play(self.0.cancel)).await,
            )
            .is_err()
        {
            Some("play_failed")
        } else {
            None
        };
        if self.0.cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        if let Some(reason) = reason {
            self.0.trace.live_pause(r.output, hold.facts(Some(reason)));
            update(self.0.id, |s| (s.paused, s.held_show) = (false, None));
            return Ok(Some(resume));
        }
        let now = Instant::now();
        // It went on somewhere since the last answer that said PAUSED.
        let since = if remote {
            let most = now.saturating_duration_since(hold.paused_at);
            let stood = shared.elapsed().unwrap_or_default();
            self.on_clock(r, hold.rel_time)
                .map_or(most / 2, |at| at.saturating_sub(stood).min(most))
        } else {
            Duration::ZERO
        };
        r.show.stream.resume_from(since);
        self.0.endpoint.resume_live_pacing(r.generation);
        r.clock.resumed(lag);
        r.consumption.reset();
        let hold = r.hold.as_mut().expect("it stands");
        hold.resumed = Some(Resumed {
            asked,
            at: now,
            remote,
            playing: remote.then_some(now),
            rel_time: None,
        });
        let (moved, position) = (std::mem::take(&mut hold.moved), hold.position);
        self.0.trace.live_pause(r.output, hold.facts(None));
        let (program, target) = with_app(|app| {
            let program = app.current_program()?.program_epoch;
            let s = &mut app.native().cast;
            if s.operation != self.0.id {
                return Err(error("cancelled"));
            }
            (s.paused, s.held_show) = (false, None);
            s.receiver_state = Some("playing");
            s.observation_sequence = s.observation_sequence.saturating_add(1);
            let target = s.position;
            if !moved {
                s.position = position;
            }
            app.native().revision += 1;
            Ok((program, target))
        })?;
        if moved {
            // Its only address goes on; the target follows in the stream.
            shared.seek(program, target);
        }
        Ok(None)
    }

    /// The session clock at the receiver's own `rel_time`, if that is believed.
    fn on_clock(&self, r: &Running, rel_time: Option<Duration>) -> Option<Duration> {
        Some(r.clock.on_screen(rel_time)? + r.show.shared.known_lag()?)
    }

    // ---- seek ----

    pub fn seek(
        &self,
        r: &mut Running,
        program: u64,
        target: f64,
    ) -> Result<Option<Leave>, ApiError> {
        let shared = r.show.shared.clone();
        let accepted = with_app(|app| {
            // The next song does not start at the last one's target.
            let current = app.current_program()?.program_epoch == program;
            let s = &mut app.native().cast;
            if !current || s.operation != self.0.id {
                return Ok(None);
            }
            s.position = target;
            s.observation_sequence = s.observation_sequence.saturating_add(1);
            let accepted = (s.paused, s.one_address);
            app.native().revision += 1;
            Ok(Some(accepted))
        })?;
        let Some((paused, one_address)) = accepted else {
            return Ok(None);
        };
        if r.stands() {
            // The old picture stays, and Play begins at the target at once.
            r.hold.as_mut().expect("it stands").moved = true;
            return Ok(None);
        }
        if !one_address && (!paused || r.pause_due) {
            return Ok(Some(Leave::Asked(Kind::Seek, Instant::now())));
        }
        r.sought = paused;
        shared.seek(program, target);
        let way = Some(Way::InStream);
        self.note(r.output, Kind::Seek, way, None, shared.known_lag());
        Ok(None)
    }

    // ---- pitch and delay ----

    /// Whether somebody turned them and has stopped to.
    fn adjusted(&self, r: &mut Running) -> Result<Option<Leave>, ApiError> {
        let shared = r.show.shared.clone();
        let (now, gradual, fixed, busy, duration) = with_app(|app| {
            let now = Sound::now(app);
            let s = &app.native().cast;
            let gradual = s.offset_mode == OffsetMode::Gradual;
            let fixed = s.paused || s.one_address;
            Ok((now, gradual, fixed, s.control.is_some(), s.duration))
        })?;
        // Between two songs there is nothing to hear.
        let Some(now) = now else { return Ok(None) };
        // Another song, or the picture of a pause: what follows is made with it.
        let same = (r.sound.as_ref()).is_some_and(|made| made.song == now.song);
        if !same || fixed {
            (r.sound, r.adjusted) = (Some(now), None);
            return Ok(None);
        }
        let made = r.sound.as_mut().expect("the same song");
        if gradual {
            made.offset_ms = now.offset_ms;
        }
        if *made == now {
            r.adjusted = None;
            return Ok(None);
        }
        let since = match &r.adjusted {
            Some((wanted, since)) if *wanted == now => *since,
            _ => {
                r.adjusted = Some((now, Instant::now()));
                return Ok(None);
            }
        };
        // Another press leads on, and an address that does not play yet is not left.
        if since.elapsed() < ADJUSTED || busy || shared.awaited() {
            return Ok(None);
        }
        r.adjusted = None;
        let position = shared.on_air(&now.item);
        let Some(position) = position.filter(|at| at + LAST_ADJUSTED < duration) else {
            // Not on the screen yet, or nearly over: the stream has it in time.
            r.sound = Some(now);
            let way = Some(Way::InStream);
            self.note(r.output, Kind::Adjust, way, None, shared.known_lag());
            return Ok(None);
        };
        let moved = update(self.0.id, |s| {
            s.position = bounded_position(position + REOPENS, s.duration);
            s.observation_sequence = s.observation_sequence.saturating_add(1);
        });
        Ok(moved.map(|()| Leave::Asked(Kind::Adjust, since)))
    }

    // ---- what the receiver does ----

    /// One answer of the receiver, with its position if that is this stream's.
    /// It says whether the receiver stopped although it was meant to play.
    pub async fn observe(
        &self,
        r: &mut Running,
        state: TransportState,
        rel_time: Option<Duration>,
    ) -> Result<Option<Leave>, ApiError> {
        let now = Instant::now();
        let last_playing = r.playing_at;
        if state == TransportState::Playing {
            r.playing_at = Some(now);
        }
        let terminal = matches!(state, TransportState::Stopped | TransportState::NoMedia);
        let believed = r.show.shared.known_lag().is_some();
        let Some(hold) = &mut r.hold else {
            if state != TransportState::Paused || r.pause_due {
                return Ok(None);
            }
            let learned = self.0.learned()?;
            let (paused, item) = with_app(|app| {
                let item = app.current_program()?.current_item;
                Ok((app.native().cast.paused, item))
            })?;
            let item = item.filter(|item| {
                !paused && item.cache_status == "ready" && learned != Support::Rebuild
            });
            let Some(item) = item else {
                // It has to read on: the stream shows the still picture.
                if update(self.0.id, |s| s.pause_show(false)).is_some() {
                    r.clock.resumed(None);
                    r.show.shared.receiver_lag(None);
                    r.show.shared.retarget();
                    self.play_on(r).await;
                }
                return Ok(None);
            };
            self.stood(r, item, rel_time, last_playing, learned)?;
            return Ok(None);
        };
        if let Some(resumed) = &mut hold.resumed {
            if terminal {
                let asked = resumed.asked;
                self.0
                    .trace
                    .live_pause(r.output, hold.facts(Some("receiver_stopped")));
                self.rewind(hold.position);
                return Ok(Some(Leave::Asked(Kind::Resume, asked)));
            }
            // PAUSED alone can be the late answer of one that ignored Play.
            if state == TransportState::Paused && resumed.playing.is_some() {
                let (item, learned) = (hold.item.clone(), hold.learned);
                self.stood(r, item, rel_time, last_playing, learned)?;
            } else if state == TransportState::Playing {
                resumed.playing.get_or_insert(now);
                resumed.rel_time = rel_time;
            }
            return Ok(None);
        }
        if terminal {
            self.0
                .trace
                .live_pause(r.output, hold.facts(Some("receiver_exit")));
            return Ok(Some(Leave::Parked));
        }
        match state {
            TransportState::Paused => {
                hold.paused_at = now;
                hold.rel_time = rel_time.filter(|_| believed);
                if let Some(lost) = hold.reader_lost
                    && !self.0.attached(r.generation)
                {
                    // Still PAUSED: it closed an idle connection and did not
                    // leave its player.
                    let keepalive =
                        matches!(hold.learned, Support::TryKeepalive | Support::Keepalive);
                    if !keepalive && lost.saturating_duration_since(hold.since) >= IDLE_CLOSE {
                        hold.learned = Support::TryKeepalive;
                        self.0.learn(r.generation, Support::TryKeepalive);
                    }
                    return self.still(r, "reader_closed").await;
                }
                Ok(None)
            }
            TransportState::Playing => {
                hold.rel_time = rel_time.filter(|_| believed);
                self.play(r, true).await
            }
            _ => Ok(None),
        }
    }

    /// The receiver was seen standing still, by its own remote control.
    fn stood(
        &self,
        r: &mut Running,
        item: PlaylistItem,
        rel_time: Option<Duration>,
        last_playing: Option<Instant>,
        learned: Support,
    ) -> Result<(), ApiError> {
        let lag = r.show.shared.known_lag();
        let elapsed = r.show.shared.elapsed().unwrap_or_default();
        // It stopped somewhere since the last answer that said PLAYING.
        let ago = last_playing.map_or(Duration::ZERO, |at| at.elapsed());
        let since = self
            .on_clock(r, rel_time)
            .map_or(elapsed.saturating_sub(ago / 2), |at| {
                at.clamp(elapsed.saturating_sub(ago), elapsed)
            });
        self.stand(r, item, since, learned)?;
        self.note(r.output, Kind::ReceiverPause, None, None, lag);
        Ok(())
    }

    fn rewind(&self, position: f64) {
        update(self.0.id, |s| {
            s.held_show = None;
            s.position = position;
        });
    }

    /// The receiver cannot stay paused: the stream has to show it.
    async fn still(
        &self,
        r: &mut Running,
        reason: &'static str,
    ) -> Result<Option<Leave>, ApiError> {
        let hold = r.hold.as_ref().expect("it stands");
        self.0.trace.live_pause(r.output, hold.facts(Some(reason)));
        let (program, target, one_address) = with_app(|app| {
            let program = app.current_program()?.program_epoch;
            let s = &app.native().cast;
            Ok((program, s.position, s.one_address))
        })?;
        // A closed reader needs an address anyway, and this one is left.
        if !one_address || reason == "reader_closed" {
            update(self.0.id, |s| s.held_show = None);
            return Ok(Some(Leave::Still));
        }
        r.show.shared.seek(program, target);
        self.let_go(r).await;
        Ok(None)
    }

    /// The limits of a pause, and the end of one.
    pub async fn tick(&self, r: &mut Running) -> Result<Option<Leave>, ApiError> {
        if r.pause_due && !r.show.shared.awaited() {
            self.pause(r).await?;
        }
        let Some(hold) = &mut r.hold else {
            return self.adjusted(r);
        };
        let reader = self.0.endpoint.reader_activity(r.generation);
        // The Host's own fault says nothing about the receiver.
        if self.0.endpoint.is_closed() {
            return Ok(None);
        }
        let Some(resumed) = &hold.resumed else {
            if hold.since.elapsed() >= HOLD_LIMIT {
                return self.still(r, "pause_limit").await;
            }
            if reader.is_some_and(|reader| reader.attached) {
                hold.reader_lost = None;
            } else if hold.reader_lost.get_or_insert_with(Instant::now).elapsed() >= MONITOR_TIMEOUT
            {
                // An answer could have told why until now.
                return self.still(r, "reader_closed").await;
            }
            return Ok(None);
        };
        let wrote = reader.and_then(|reader| reader.written) > Some(resumed.at);
        // One that says PLAYING can still show the same picture.
        let moves = resumed.remote || hold.rel_time.is_none() || resumed.rel_time > hold.rel_time;
        if let Some(playing) = resumed.playing.filter(|_| wrote && moves) {
            let (remote, confirmed) = (resumed.remote, playing.duration_since(resumed.asked));
            let mut facts = hold.facts(None);
            facts.learned = match hold.learned {
                Support::TryKeepalive | Support::Keepalive => Support::Keepalive,
                _ => Support::InPlace,
            };
            self.0.learn(r.generation, facts.learned);
            self.0.trace.live_pause(r.output, facts);
            r.hold = None;
            let lag = r.show.shared.known_lag();
            let way = Some(Way::ReceiverCommand);
            match remote {
                true => self.note(r.output, Kind::ReceiverResume, None, None, lag),
                false => self.note(r.output, Kind::Resume, way, Some(confirmed), lag),
            }
            return Ok(None);
        }
        if resumed.at.elapsed() < PLAY_LIMIT {
            return Ok(None);
        }
        let asked = resumed.asked;
        self.0
            .trace
            .live_pause(r.output, hold.facts(Some("no_progress")));
        self.rewind(hold.position);
        Ok(Some(Leave::Asked(Kind::Resume, asked)))
    }
}
