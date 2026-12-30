// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.
//! Ends a song on the receiver about a second before its media does, for
//! receivers that do not survive the end of a stream. This is an operation on
//! the receiver, not a second queue authority: the session worker calls it in
//! its own loop, and the queue moves through the same commit as a natural end.
use super::*;
use crate::dlna::diagnostics::SongSwitch;
use crate::native_host::cast_session::early_switch::SongGap;
use live_pause::Session;
mod timing;

/// Pause and its confirmation together.
const CONFIRM: Duration = Duration::from_millis(1500);
/// Between readings near the end of a song.
pub(super) const FAST: Duration = Duration::from_millis(250);
/// How long after the next song's Play an unanswered Pause may still act.
const LATE: Duration = Duration::from_secs(4);

/// Belongs to one connection. Everything measured belongs to one published
/// URI and is dropped with it.
#[derive(Default)]
pub(super) struct Driver {
    /// Output and playback generation.
    song: Option<(u64, u64)>,
    revision: u64,
    clock: timing::Clock,
    end: Option<f64>,
    probe: Option<tokio::task::JoinHandle<Option<f64>>>,
    reason: Option<&'static str>,
    wait: Option<Wait>,
    late: Option<Late>,
    rebuild: bool,
    pauses: timing::Pauses,
}

/// A Pause nobody answered. It may still act on the song that follows.
struct Late {
    successor: u64,
    expires: Option<Instant>,
}

struct Wait {
    deadline: Instant,
    poll: Instant,
    replied: Instant,
    /// The receiver said PAUSED. Otherwise its state is unknown.
    confirmed: bool,
    /// The user paused during the gap: nothing advances by itself.
    user: bool,
    /// Readings in a row that named somebody else's media.
    foreign: u32,
    result: SongSwitch,
}

pub(super) enum Step {
    Normal,
    /// The song is over but still the current one. Skip ordinary monitoring.
    Wait,
    /// The queue moved; `ready` when the next song can start at once. `owed`
    /// when the session was cancelled before the receiver got its Stop.
    Advanced {
        ready: bool,
        owed: bool,
    },
}

/// One poll of the receiver, as the monitor validated it.
pub(super) struct Reading {
    pub at: Instant,
    pub position: Option<f64>,
    pub playing: bool,
    pub verified: bool,
    pub delivered: bool,
}

/// Where a stream of copied media ends: with the later of its two tracks.
fn copied_end(context: &HostContext, item: &PlaylistItem, video_end: f64) -> Option<f64> {
    use crate::experimental_libav::StreamType;
    let input = media::inputs(context, item).ok()?;
    let metadata = media::probe()
        .ok()?
        .probe_metadata(&input.audio, &AtomicBool::new(false))
        .ok()?;
    let mut streams = metadata
        .streams
        .iter()
        .filter(|s| s.media_type == StreamType::Audio);
    let audio = streams.next()?;
    if streams.next().is_some() || video_end <= 0.0 {
        return None;
    }
    let length = audio.duration_us.filter(|d| *d > 0)?;
    let end = audio.start_time_us?.checked_add(length)?;
    (end > 0).then_some(video_end.max(end as f64 / 1e6))
}

/// The song is still what this output plays, and it may be ended.
fn current(s: &State, id: u64, out: &Output) -> bool {
    s.operation == id
        && s.generation == out.generation
        && s.playback_generation == out.playback_generation
        && s.connected
        && s.output_enabled
        && s.owns_playback
        && !s.room_held()
        && !s.cancel.is_cancelled()
        && s.phase == Phase::Active
        && s.control.is_none()
        && target_show(s).is_none()
}

fn publish(s: &mut State, gap: SongGap) {
    s.early.gap = Some(((s.operation, s.generation, s.playback_generation), gap));
}

fn route(path: &'static str, reason: Option<&'static str>) -> SongSwitch {
    SongSwitch { path, reason }
}

enum Answer {
    Paused,
    /// Why the next song has to start without a gap.
    Direct(&'static str),
    /// A command or the end of the session came first.
    Interrupted,
}

impl Driver {
    /// The song ended by itself: why was it not ended early?
    pub fn natural(&self, session: &Session<'_>, out: &Output, next: bool) {
        let _ = with_app(|app| {
            let s = &mut app.native().cast;
            let result = if !next {
                route("natural_end", Some("no_next"))
            } else if !s.early_enabled() {
                route("natural_end", None)
            } else {
                route(
                    "fallback_natural",
                    Some(self.reason.unwrap_or("window_missed")),
                )
            };
            session.trace.song_switch(out.id, result);
            if s.operation == session.id {
                s.record_switch(result);
            }
            Ok(())
        });
    }

    fn measured_end(&self, out: &Output) -> Option<f64> {
        match &out.growth {
            // Its declared length comes from the preflight.
            Some(growth) => growth.rendered_end(),
            None => self.end,
        }
    }

    /// Whether the end is close enough to ask again after `FAST`. Any reading
    /// that is not a plain PLAYING drops what was measured, so that failures
    /// keep the ordinary interval and never count faster.
    pub fn observe(&mut self, out: &Output, r: Reading) -> bool {
        let steady = self.steady(out, r.position.filter(|_| r.playing));
        if self.song != Some((out.generation, out.playback_generation)) {
            return false;
        }
        if !r.playing
            || !r.delivered
            || out.hold.is_some()
            || out.paused
            || out.intentional_stop
            || !out.seen_playing
        {
            self.clock = Default::default();
            return false;
        }
        if r.at < out.seek_settles {
            self.clock = Default::default();
            self.reason = None;
            return false;
        }
        let position = r.position.filter(|p| {
            let relative = p - out.receiver_origin;
            let sent = out.live.is_none() || out.live_handback.was_sent(relative);
            r.verified && steady && relative > 0.0 && sent
        });
        let Some(position) = position else {
            self.reason = Some("position_untrusted");
            self.clock = Default::default();
            return false;
        };
        let Some(host) = self.measured_end(out) else {
            self.reason = Some("duration_unavailable");
            self.clock = Default::default();
            return false;
        };
        let end = timing::endpoint(host, out.receiver_duration);
        let first = self.clock.is_empty();
        let near = self.clock.observe(r.at, position, end);
        self.reason = Some(if end > host {
            "duration_mismatch"
        } else if first || self.clock.advancing() {
            "window_missed"
        } else {
            "position_untrusted"
        });
        near
    }

    /// Whether the receiver's clock can still tell where a live song is.
    fn steady(&mut self, out: &Output, position: Option<f64>) -> bool {
        let sent = out.live.as_ref().and(out.live_handback.body_elapsed);
        let lead = position
            .zip(sent)
            .map(|(p, sent)| p - out.receiver_origin - sent.as_secs_f64());
        self.pauses.steady(out.generation, out.hold.is_some(), lead)
    }

    /// An unanswered Pause may show up in this song's first seconds.
    pub fn awaits_late(&self) -> bool {
        self.late.is_some()
    }

    /// Resolves when the song has to end now, also in the middle of a query.
    pub async fn due(&self) {
        match self.clock.target(Instant::now()) {
            Some(at) => tokio::time::sleep_until(at.into()).await,
            None => std::future::pending().await,
        }
    }

    /// After an automatic Pause the receiver holds a song that is over. A
    /// Seek alone would leave it silent: the song has to be started again.
    pub fn take_rebuild(&mut self) -> bool {
        std::mem::take(&mut self.rebuild)
    }

    /// A timeout does not prove that the receiver dropped our Pause. SOAP
    /// cannot name the sender of a PAUSED, so only one is undone, and only
    /// right after the direct successor started.
    pub async fn undo_late(
        &mut self,
        session: &Session<'_>,
        out: &Output,
        verified: bool,
    ) -> Result<bool, ApiError> {
        let expected = self.late.as_ref().is_some_and(|late| {
            late.successor == out.playback_generation
                && late.expires.is_some_and(|at| Instant::now() < at)
        });
        if !expected || !verified {
            return Ok(false);
        }
        self.late = None;
        if !with_app(|app| {
            let s = &app.native().cast;
            Ok(current(s, session.id, out) && !s.paused)
        })? {
            return Ok(false);
        }
        let resumed = async {
            let play = session.client.play(session.cancel).await;
            self::record(session, out.id, &play);
            if play.result.is_err() {
                return false;
            }
            loop {
                let op = session.client.get_transport_info(session.cancel).await;
                self::record(session, out.id, &op);
                if matches!(op.result, Ok(TransportState::Playing)) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::select! {
            biased;
            _ = session.cancel.cancelled() => Ok(true),
            _ = command_pending(session.id) => Ok(true),
            resumed = tokio::time::timeout(MONITOR_TIMEOUT, resumed) => {
                if resumed.unwrap_or(false) { Ok(true) } else { Err(error("cast_transport_stopped")) }
            }
        }
    }

    /// Starts over for a new URI, song or switch setting.
    async fn prepare(&mut self, context: &Arc<HostContext>, out: &Output, revision: u64) {
        let song = (out.generation, out.playback_generation);
        if self.song != Some(song) || self.revision != revision {
            *self = Self {
                song: Some(song),
                revision,
                late: self.late.take(),
                pauses: std::mem::take(&mut self.pauses),
                ..Default::default()
            };
            match &out.live {
                // Its renderer ends the audio with the picture.
                Some(live) if live.l1 => self.end = Some(live.video_end),
                Some(live) => {
                    let video_end = live.video_end;
                    let context = context.clone();
                    let item = out.item.clone();
                    self.probe = Some(tokio::task::spawn_blocking(move || {
                        copied_end(&context, &item, video_end)
                    }));
                }
                None => {
                    self.end = out.complete_file.as_ref().map(|file| {
                        let summary = &file.summary;
                        summary.source_start_us.saturating_add(summary.duration_us) as f64 / 1e6
                    });
                }
            }
        }
        if self.probe.as_ref().is_some_and(|job| job.is_finished())
            && let Some(job) = self.probe.take()
        {
            self.end = job.await.ok().flatten();
        }
    }

    /// An unanswered Pause is awaited only while its direct successor plays,
    /// and any command of a user during that song makes it theirs.
    fn track_late(&mut self, out: &Output, control: Option<&Control>) {
        let Some(late) = &mut self.late else {
            return;
        };
        let playing = late.successor == out.playback_generation;
        let ending = late.successor == out.playback_generation.saturating_add(1);
        let kept = if playing {
            let expires = *late.expires.get_or_insert_with(|| Instant::now() + LATE);
            control.is_none() && Instant::now() < expires
        } else {
            ending && matches!(control, None | Some(Control::Next))
        };
        if !kept {
            self.late = None;
        }
    }

    /// Hands the song back to the ordinary dispatcher.
    fn leave(&mut self, id: u64, out: &mut Output, rebuild: bool) -> Step {
        if let Some(wait) = self.wait.take() {
            self.rebuild = rebuild;
            out.paused = wait.user;
            update(id, |s| {
                s.early.gap = None;
                s.early.over = None;
                s.paused = wait.user;
            });
        }
        Step::Normal
    }

    pub async fn drive(
        &mut self,
        session: &Session<'_>,
        context: &Arc<HostContext>,
        out: &mut Output,
        control: &mut Option<Control>,
        (enabled, revision): (bool, u64),
        has_next: bool,
    ) -> Result<Step, ApiError> {
        let id = session.id;
        self.steady(out, None);
        self.track_late(out, control.as_ref());
        if let Some(wait) = &mut self.wait {
            // Another audio track keeps the output and the song that is over.
            if let Some((generation, program)) = &mut self.song
                && *generation == out.generation
                && *program != out.playback_generation
                && !matches!(control, Some(Control::ProgramChanged))
            {
                *program = out.playback_generation;
                update(id, |s| s.early.attempted = Some(out.playback_generation));
            }
            match control.take() {
                None => {}
                Some(Control::Pause) if wait.confirmed => {
                    wait.user = true;
                    update(id, |s| {
                        s.early.gap = None;
                        s.paused = true;
                        s.control_busy = false;
                    });
                }
                // Not known to be paused yet: the ordinary commands apply.
                Some(command @ (Control::Pause | Control::Next)) if !wait.confirmed => {
                    *control = Some(command);
                    return Ok(self.leave(id, out, false));
                }
                Some(Control::Next | Control::Play) => {
                    wait.user = false;
                    wait.deadline = Instant::now();
                    update(id, |s| {
                        s.paused = false;
                        s.control_busy = false;
                    });
                }
                Some(Control::Probe) => {
                    *control = Some(Control::Probe);
                    return Ok(Step::Normal);
                }
                Some(command) => {
                    let seek = matches!(command, Control::Seek(_));
                    *control = Some(command);
                    return Ok(self.leave(id, out, seek));
                }
            }
        } else {
            // Somebody else's media can have ended a wait. The receiver does not
            // hold the song any more: only a new start sings it again.
            if matches!(control, Some(Control::Seek(_))) {
                self.rebuild = with_app(|app| Ok(app.native().cast.song_over()))?;
            }
            if !enabled || !has_next {
                // Nothing to end early: the ordinary interval applies again.
                self.song = None;
                self.clock = Default::default();
                return Ok(Step::Normal);
            }
            if control.is_some() || out.paused || out.hold.is_some() || out.intentional_stop {
                self.clock = Default::default();
                return Ok(Step::Normal);
            }
            self.prepare(context, out, revision).await;
            if !self.clock.is_due(Instant::now()) || !self.begin(session, out).await? {
                return Ok(Step::Normal);
            }
        }
        self.gap(session, out, enabled && revision == self.revision)
            .await
    }

    /// The song reached its last second. Pauses the receiver, or decides that
    /// the next song has to follow at once.
    async fn begin(&mut self, session: &Session<'_>, out: &mut Output) -> Result<bool, ApiError> {
        let id = session.id;
        let offer = with_app(|app| {
            let input = app.current_program()?;
            let Some(head) = input.next_item else {
                return Ok(None);
            };
            let seconds = app.native_cast_queue(0)?.advance_delay_seconds.clamp(0, 30) as u64;
            let s = &mut app.native().cast;
            if !current(s, id, out)
                || s.paused
                || s.control_busy
                || !s.early_enabled()
                || s.early.revision != self.revision
                || input.playback_generation != out.playback_generation
                || input
                    .current_item
                    .is_none_or(|i| i.item_incarnation_id != out.item.item_incarnation_id)
                || s.receiver_state != Some("playing")
                || !self.clock.is_due(Instant::now())
            {
                return Ok(None);
            }
            let direct = if head.cache_status != "ready" {
                Some("cache_pending")
            } else if seconds == 0 {
                Some("zero_delay")
            } else if s.early.attempted == Some(out.playback_generation) {
                Some("already_paused")
            } else {
                None
            };
            s.early.over = Some((s.operation, s.generation, s.playback_generation));
            if direct.is_none() {
                s.early.attempted = Some(out.playback_generation);
                publish(
                    s,
                    SongGap {
                        state: "pausing",
                        remaining_seconds: seconds,
                        next_item_id: head.id,
                    },
                );
                app.native().revision += 1;
            }
            Ok(Some(direct))
        })?;
        self.clock = Default::default();
        let Some(direct) = offer else {
            return Ok(false);
        };
        let answer = match direct {
            Some(reason) => Answer::Direct(reason),
            None => confirm(session, out.id).await,
        };
        let now = Instant::now();
        let mut deadline = now;
        let confirmed = matches!(answer, Answer::Paused);
        if confirmed {
            if let Some(live) = &out.live {
                live.stream.set_paused(true, false);
            }
            out.clock_running = false;
            with_app(|app| {
                out.start = app.native().cast.position;
                let delay = app.native_cast_queue(0)?.advance_delay_seconds.clamp(0, 30);
                // Another audio track chosen meanwhile does not cost the gap.
                deadline = now + Duration::from_secs(delay as u64);
                let s = &app.native().cast;
                // The song is over for the queue as well. A command that came
                // with the confirmation decides about it first.
                if current(s, id, out) && app.is_current_program(out.playback_generation) {
                    app.native_execute(AppStateRequest::FinalizeCurrentPlayback {
                        schema_version: 1,
                        expected_playback_generation: out.playback_generation,
                        now: self::now(),
                    })?;
                }
                Ok(())
            })?;
        }
        let unknown = match answer {
            Answer::Paused => false,
            Answer::Direct(reason) => reason == "pause_timeout",
            Answer::Interrupted => true,
        };
        if unknown {
            self.late = Some(Late {
                successor: out.playback_generation.saturating_add(1),
                expires: None,
            });
        }
        self.wait = Some(Wait {
            deadline,
            poll: now + FAST,
            replied: now,
            confirmed,
            user: false,
            foreign: 0,
            result: match answer {
                Answer::Paused => route("early_pause", None),
                Answer::Direct(reason) => route("early_direct", Some(reason)),
                Answer::Interrupted => route("early_direct", Some("pause_timeout")),
            },
        });
        Ok(true)
    }

    /// One round of the gap: watch the receiver, count down, then advance.
    async fn gap(
        &mut self,
        session: &Session<'_>,
        out: &mut Output,
        enabled: bool,
    ) -> Result<Step, ApiError> {
        let id = session.id;
        let Some(wait) = &mut self.wait else {
            return Ok(Step::Normal);
        };
        let next = with_app(|app| Ok(app.current_program()?.next_item))?;
        let ready = next.as_ref().is_some_and(|n| n.cache_status == "ready");
        let now = Instant::now();
        // The switch going off or a missing next song ends a gap at once, but
        // never the pause of a user.
        let mut advance = !wait.user && (!enabled || !ready || now >= wait.deadline);
        if !advance && now >= wait.poll {
            let until = (!wait.user).then_some(wait.deadline);
            let reply = tokio::select! {
                biased;
                _ = session.cancel.cancelled() => return Ok(Step::Wait),
                _ = command_pending(id) => return Ok(Step::Wait),
                reply = ask(session, &mut out.track, until) => reply,
            };
            wait.poll = Instant::now() + Duration::from_millis(500);
            if let Some(reply) = reply {
                wait.replied = reply.at;
                // Not in the race above: that ends as soon as a room is held,
                // and one wrong address gets a second look as in the monitor.
                let ours = observe_track(
                    id,
                    out.generation,
                    reply.relation.unwrap_or_default(),
                    session.client,
                    &mut out.track,
                    session.cancel,
                )
                .await;
                match reply.relation {
                    Some(TrackRelation::Different) => wait.foreign += 1,
                    Some(_) => wait.foreign = 0,
                    None => {}
                }
                // A pause of the user holds the gap whoever plays meanwhile.
                if wait.foreign >= 2 && !wait.user && !karaoke_room()? {
                    self.give_way(session, out);
                    return Ok(Step::Normal);
                }
                // Whatever another player's media does says nothing about the gap.
                match reply.state.filter(|_| ours) {
                    // The receiver's own remote control resumed the last second.
                    Some(TransportState::Playing) => advance = true,
                    Some(TransportState::Stopped | TransportState::NoMedia) if !wait.user => {
                        advance = true;
                    }
                    _ => {}
                }
            } else if wait.replied.elapsed() >= RECEIVER_SILENCE {
                session.trace.end_mechanism(EndMechanism::ReceiverSilent);
                return Err(error("cast_receiver_unreachable"));
            }
        }
        if !advance {
            if !wait.user
                && let Some(head) = next
            {
                let left = wait.deadline.saturating_duration_since(Instant::now());
                let gap = SongGap {
                    state: "waiting",
                    remaining_seconds: left.as_secs_f64().ceil() as u64,
                    next_item_id: head.id,
                };
                with_app(|app| {
                    let s = &mut app.native().cast;
                    if current(s, id, out) && s.song_gap() != Some(&gap) {
                        publish(s, gap);
                        s.receiver_state = Some("paused");
                        app.native().revision += 1;
                    }
                    Ok(())
                })?;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
            return Ok(Step::Wait);
        }
        let result = wait.result;
        let advanced = with_app(|app| {
            if !current(&app.native().cast, id, out)
                || !finish_locked(app, id, out.playback_generation)?
            {
                return Ok(None);
            }
            let s = &mut app.native().cast;
            s.early.gap = None;
            s.paused = false;
            s.record_switch(result);
            let ready = s.owns_playback;
            app.native().revision += 1;
            Ok(Some(ready))
        })?;
        let Some(ready) = advanced else {
            // A command or the end of the session came first and decides.
            tokio::time::sleep(Duration::from_millis(30)).await;
            return Ok(Step::Wait);
        };
        self.wait = None;
        self.song = None;
        session.trace.song_switch(out.id, result);
        session
            .trace
            .receiver_end(out.id, diagnostics::ReceiverEnd::NaturalEnd);
        // The start of a ready song brings its own Stop. Without one nothing
        // would release the receiver while the queue waits.
        let mut owed = false;
        if !ready {
            self.late = None;
            match still_there(id, session.client, &mut out.track, session.cancel).await {
                Some(true) => {
                    let stop = soap(session.client.stop(session.cancel)).await;
                    self::record(session, out.id, &stop);
                    owed = stop.result.is_err() && session.cancel.is_cancelled();
                }
                Some(false) => {}
                None => owed = true,
            }
        }
        Ok(Step::Advanced { ready, owed })
    }

    /// Somebody else's media plays. The ordinary monitor goes on, as in the
    /// middle of a song. The song is still known to be over: no other track or
    /// setting of it and no composed picture takes the receiver back by itself.
    fn give_way(&mut self, session: &Session<'_>, out: &mut Output) {
        self.wait = None;
        if let Some(live) = &out.live {
            session.endpoint.resume_live_pacing(out.generation);
            live.stream.set_paused(false, false);
        }
        out.lose_sight();
        update(session.id, |s| s.early.gap = None);
    }
}

fn record<T>(session: &Session<'_>, output: u64, operation: &Operation<T>) {
    session
        .trace
        .record_operation(Some(session.connection), Some(output), operation);
}

async fn confirm(session: &Session<'_>, output: u64) -> Answer {
    let request = async {
        let pause = session.client.pause(session.cancel).await;
        record(session, output, &pause);
        if let Err(err) = pause.result {
            return Answer::Direct(if err.is_network() {
                "pause_timeout"
            } else {
                "pause_rejected"
            });
        }
        loop {
            let op = session.client.get_transport_info(session.cancel).await;
            record(session, output, &op);
            match op.result {
                Ok(TransportState::Paused) => return Answer::Paused,
                Ok(TransportState::Stopped | TransportState::NoMedia) => {
                    return Answer::Direct("pause_unconfirmed");
                }
                _ => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    };
    tokio::select! {
        biased;
        _ = session.cancel.cancelled() => Answer::Interrupted,
        _ = command_pending(session.id) => Answer::Interrupted,
        answer = tokio::time::timeout(CONFIRM, request) =>
            answer.unwrap_or(Answer::Direct("pause_timeout")),
    }
}

/// What the receiver said in the gap.
struct Reply {
    at: Instant,
    /// None after a refusal.
    state: Option<TransportState>,
    /// None when the question for the address got no answer.
    relation: Option<TrackRelation>,
}

/// None when the receiver did not answer. Each question has its own time, but
/// none outlasts the gap.
async fn ask(session: &Session<'_>, track: &mut Track, until: Option<Instant>) -> Option<Reply> {
    let left = |at: Instant| at.saturating_duration_since(Instant::now());
    let limit = || until.map_or(MONITOR_TIMEOUT, |at| left(at).min(MONITOR_TIMEOUT));
    let transport = session.client.get_transport_info(session.cancel);
    let transport = tokio::time::timeout(limit(), transport).await.ok()?;
    if !answered(&transport) {
        return None;
    }
    let at = Instant::now();
    let position = track.position(session.client, session.cancel);
    let position = tokio::time::timeout(limit(), position).await.ok();
    Some(Reply {
        at,
        state: transport.result.ok(),
        relation: position
            .filter(|(operation, ..)| answered(operation))
            .map(|(_, relation, _)| relation),
    })
}

/// A refusal is an answer too: the receiver is there.
fn answered<T>(operation: &Operation<T>) -> bool {
    match &operation.result {
        Ok(_) => true,
        Err(e) => !e.is_cancelled() && (!e.is_network() || e.http_status.is_some()),
    }
}

/// Such a room takes its receiver back by the handoff.
fn karaoke_room() -> Result<bool, ApiError> {
    with_app(|app| {
        let room = app.native().cast.room.as_ref();
        Ok(room.and_then(|r| r.room_kind()) == Some("ktv"))
    })
}
