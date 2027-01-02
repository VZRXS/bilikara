// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! AppState-owned output selection and transport. Only the worker executes I/O;
//! stale work must match the committed intent version before publishing.
use super::*;
use crate::app_state::{AppState, AppStateRequest};
use bilikara_rust::output_controller::{self as policy, Action, Control, Facts, Transport};

#[derive(Clone, Default)]
pub(crate) struct Controller {
    pub(super) selected: bool,
    /// Remains true while an explicit switch back to local is stopping the TV.
    pub(crate) owns_playback: bool,
    pub(super) local_preview: bool,
    playing: bool,
    position: f64,
    duration: f64,
    anchor: f64,
    clock: Option<Instant>,
    program: Option<String>,
    started: Option<String>,
    completed: bool,
    restart: bool,
    pending: bool,
    version: u64,
    status_sequence: u64,
    transition: Option<Instant>,
    transition_remaining: u64,
    pub(super) error: Option<String>,
    pub(super) release_platform: bool,
    thermal_status: Option<i32>,
    thermal_headroom: Option<f32>,
    /// The phone is locked: its own speaker plays, nothing is produced for a
    /// page. `active` once a start was decided; the clock runs with the sound.
    background: Option<BackgroundOutput>,
}
#[derive(Clone, Default)]
struct BackgroundOutput {
    active: bool,
}
/// What the speaker of a locked phone plays now.
#[cfg(any(target_os = "ios", test))]
pub(crate) struct BackgroundSong {
    pub program: String,
    /// Of the selected track.
    pub route: String,
    pub seconds: f64,
    /// Whether the clock runs.
    pub running: bool,
    pub key: f32,
    pub gain: f32,
}
#[cfg(any(target_os = "ios", test))]
pub(crate) enum BackgroundSound {
    /// With the length of the song.
    Started(f64),
    Lost,
    Ended,
}
impl Controller {
    #[cfg(target_os = "android")]
    pub(crate) fn platform_failure(&mut self, code: &str) {
        self.fail(code);
    }
    #[cfg(target_os = "android")]
    pub(crate) fn thermal(&mut self, status: i32, headroom: f32) {
        self.thermal_status = (0..=6).contains(&status).then_some(status);
        self.thermal_headroom = (headroom.is_finite() && headroom >= 0.0).then_some(headroom);
    }
    #[cfg(test)]
    pub(crate) fn selected_preview_for_test() -> Self {
        Self {
            selected: true,
            owns_playback: true,
            local_preview: true,
            playing: true,
            ..Self::default()
        }
    }

    pub(super) fn managed(&self, version: u64) -> bool {
        self.selected && self.owns_playback && self.version == version
    }
    pub(super) fn streaming(&mut self) {
        if self.selected
            && self.owns_playback
            && self.playing
            && self.error.is_none()
            && self.clock.is_none()
        {
            self.anchor = self.position;
            self.clock = Some(Instant::now());
        }
    }
    fn bump(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.pending = true;
    }
    fn position_at(&self, instant: Instant) -> f64 {
        let value = self.clock.map_or(self.position, |clock| {
            self.anchor + instant.saturating_duration_since(clock).as_secs_f64()
        });
        value.clamp(
            0.0,
            if self.duration > 0.0 {
                self.duration
            } else {
                21600.0
            },
        )
    }
    fn freeze(&mut self, instant: Instant) {
        self.position = self.position_at(instant);
        self.anchor = self.position;
        self.clock = None;
    }
    /// Another song: nothing of the last one's place is left.
    fn start_over(&mut self) {
        self.position = 0.0;
        self.anchor = 0.0;
        self.duration = 0.0;
        self.clock = None;
        self.completed = false;
    }
    pub(super) fn fail(&mut self, code: &str) {
        self.freeze(Instant::now());
        self.version = self.version.wrapping_add(1);
        self.playing = false;
        self.pending = false;
        self.release_platform = true;
        self.error = Some(code.to_owned());
        self.completed = false;
    }
    pub(super) fn finish(&mut self, signature: &str) {
        if self.owns_playback
            && self.selected
            && self.program.as_deref() == Some(signature)
            && self.started.as_deref() == Some(signature)
        {
            self.freeze(Instant::now());
            self.position = self.duration.max(self.position);
            self.completed = true;
        }
    }
    pub(crate) fn projection(&self, room: &LocalOutput, host: bool) -> Value {
        let output = room.output.snapshot();
        let status = if !self.owns_playback {
            output["status"].as_str().unwrap_or("stopped")
        } else if self.error.is_some() {
            "error"
        } else if !self.selected {
            "stopping"
        } else if self.background.is_some() {
            match (self.playing, self.clock.is_some()) {
                (true, true) => "streaming",
                (true, false) => "waiting",
                _ => "paused",
            }
        } else if room.busy || self.pending {
            if self.playing { "starting" } else { "pausing" }
        } else if !self.playing {
            if self.release_platform {
                "stopped"
            } else {
                "paused"
            }
        } else if self.program.is_none()
            || self.transition.is_some()
            || room.output.running.is_none()
        {
            "waiting"
        } else {
            output["status"].as_str().unwrap_or("starting")
        };
        json!({"schema_version":1,"target":if self.owns_playback{"native"}else{"local"},
            "requested_target":if self.selected{"native"}else{"local"},"status":status,
            "available":crate::media_routing::output_companion().is_some(),"authorized":false,
            "can_manage":host,"experimental":true,"qualified":false,"busy":room.busy||self.pending,
            "desired_playing":self.playing,"position":self.position,"duration":self.duration,
            "transition_remaining_ms":self.transition_remaining,"pipeline_level":output["pipeline_level"],
            // The standalone pipeline is always L1; the field matches the cast projection.
            "pipeline_reason":null,"picture":"pure","composite_encoder":null,"composite_reason":null,"receiver_capabilities":null,"stream_generation":output["generation"],"producer_eof":self.local_preview&&room.local_preview.as_ref().is_some_and(|p|p.eof()),"preview_tail_sequence":if self.local_preview{room.local_preview.as_ref().and_then(|p|p.tail())}else{None},
            "offset_mode":output["offset_mode"],"last_error":self.error.as_deref().map(Value::from).unwrap_or_else(||output["last_error"].clone()),
            "measured_adjust_latency_ms":output["measured_adjust_latency_ms"],"position_source":"sender_estimate",
            "thermal_status":self.thermal_status,"thermal_headroom":self.thermal_headroom,
            // Host-only stable stage/code; Remote keeps the shared code only.
            "failure":if host {room.diagnostics.output_failure()} else {Value::Null}})
    }
    pub(crate) fn observed_phase(&self, room: &LocalOutput) -> &'static str {
        if self.error.is_some() {
            "failed"
        } else if !self.playing || !self.selected {
            "paused"
        } else if self.background.is_some() && self.clock.is_some()
            || room.output.running.is_some()
                && room.output.snapshot()["status"] == "streaming"
                && !room.busy
                && !self.pending
        {
            "playing"
        } else {
            "starting"
        }
    }
    pub(crate) fn observation(&self, item: &str, generation: u64, room: &LocalOutput) -> Value {
        let phase = self.observed_phase(room);
        json!({"item_id":item,"playback_generation":generation,"status_sequence":self.status_sequence.max(1),
            "observed_phase":phase,"is_paused":phase!="playing","current_time":self.position,"duration":self.duration,
            "position_source":"sender_estimate"})
    }
}

pub(crate) fn command(identity: &Identity, body: &Value) -> Result<Value, ApiError> {
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::invalid("JSON object required"))?;
    with_app(|app| {
        let host = app.native_authorize(identity, false)?;
        app.native_remote_mode_guard()?;
        if object.len() == 1 && body.get("offset_mode").is_some() {
            let mode = match body["offset_mode"].as_str() {
                Some("splice") => bilikara_rust::output_audio::OffsetMode::Splice,
                Some("gradual") => bilikara_rust::output_audio::OffsetMode::Gradual,
                _ => return Err(ApiError::invalid("offset_mode must be splice or gradual")),
            };
            let room = &mut app.native().local_output;
            if room.busy {
                return Err(busy());
            }
            if !room.controller.owns_playback {
                return Err(failure(
                    409,
                    "output_not_selected",
                    "请先在 Host 打开无线投屏",
                ));
            }
            room.output.mode = mode;
        } else {
            app.native_authorize(identity, true)?;
            if app.native().cast.connected
                || app.native().cast.owns_playback
                || app.native().cast.room_busy
            {
                return Err(busy());
            }
            let target = body["target"]
                .as_str()
                .filter(|s| matches!(*s, "local" | "native"))
                .ok_or_else(|| ApiError::invalid("target must be local or native"))?;
            if object
                .keys()
                .any(|k| !matches!(k.as_str(), "target" | "experimental"))
                || (target != "local" && body["experimental"] != true)
            {
                return Err(failure(400, "output_experimental", "投屏需要明确确认"));
            }
            if app.native().local_output.busy {
                return Err(busy());
            }
            if target != "local" && crate::media_routing::output_companion().is_none() {
                return Err(failure(
                    501,
                    "output_backend_unavailable",
                    "此构建没有投屏所需的媒体组件",
                ));
            }
            if target == "native" {
                request_native(app)?;
            } else {
                request_local(app);
            }
        }
        app.native().revision += 1;
        app.native_snapshot_for_client(host, identity)
    })
}

/// The current song is a prepared local video that only the player shows.
fn beyond_pipeline(app: &AppState) -> bool {
    app.current_program()
        .ok()
        .and_then(|input| input.current_item)
        .is_some_and(|item| output::beyond_pipeline(app, &item))
}

fn request_native(app: &mut AppState) -> Result<(), ApiError> {
    if beyond_pipeline(app) {
        return Err(output::local_format());
    }
    let observation = app.native_snapshot(true)?["player_status"].clone();
    let program = output::signature(app, true).ok();
    let c = &mut app.native().local_output.controller;
    c.local_preview = true;
    if !c.owns_playback {
        c.position = observation["current_time"].as_f64().unwrap_or(0.0);
        c.duration = observation["duration"].as_f64().unwrap_or(0.0);
        c.program = program;
    }
    c.selected = true;
    c.owns_playback = true;
    c.playing = true;
    c.restart = true;
    c.error = None;
    c.release_platform = false;
    c.completed = false;
    c.transition = None;
    c.bump();
    app.native_clear_output_controls();
    Ok(())
}

/// The page is about to be suspended with its song playing: the Host goes on
/// from there. False when there is nothing to go on with.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn enter_background(app: &mut AppState) -> bool {
    let session = app.native();
    let recovering = session.cast.reconnect.is_some();
    if session.cast.connected
        || session.cast.owns_playback
        || session.cast.room_busy
        || session.local_output.busy
        || session.local_output.controller.owns_playback
        || app.native_remote_mode_guard().is_err()
    {
        return false;
    }
    let Ok(input) = app.current_program() else {
        return false;
    };
    let Some(item) = input.current_item else {
        return false;
    };
    let Ok(snapshot) = app.native_snapshot(true) else {
        return false;
    };
    let status = &snapshot["player_status"];
    let known =
        status["item_id"] == item.id && status["playback_generation"] == input.playback_generation;
    // A network wait can be cancelled during discovery, but not once the
    // receiver is connecting (room_busy). Require confirmed local playback.
    if recovering
        && (!app.native().cast.in_network_wait()
            || app.native().cast.resume_status_pending
            || app.native_output_control().is_some()
            || !known
            || status["is_paused"] != false)
    {
        return false;
    }
    let seconds = |name: &str| status[name].as_f64().filter(|_| known).unwrap_or(0.0);
    let last_control = app.last_player_control_sequence();
    let returned_through = app.native().cast.resume_control_seq;
    let chosen_since = app.page_intent_covers(returned_through);
    let cast = &app.native().cast;
    let pending = cast_session::pending_local_resume(cast, &snapshot);
    let handback = pending.is_some();
    let mut playing = true;
    let mut through = 0;
    let position = if let Some(resume) = pending {
        // A later command belongs to the page, even between its ACK and
        // status report. Never discard it or play through a pending pause.
        // The user's own choice on the page after this return replaces its play
        // state; a report from before it does not cover these controls.
        let chosen = match &cast.local_play_intent {
            Some((generation, id, playing))
                if chosen_since && *generation == input.playback_generation && *id == item.id =>
            {
                Some(*playing)
            }
            _ => resume["is_paused"].as_bool().map(|paused| !paused),
        };
        if returned_through != last_control || chosen != Some(true) {
            return false;
        }
        // The old display clock says nothing about time since this seek.
        let Some(position) = resume["position"].as_f64() else {
            return false;
        };
        position
    } else {
        // Between two songs the page has reported nothing about the next one yet.
        let intended = match &cast.local_play_intent {
            Some((generation, id, playing)) if *generation == input.playback_generation => {
                *id == item.id && *playing
            }
            Some((_, _, playing)) => !known && *playing,
            None => known && status["is_paused"] == false,
        };
        let since = status["anchor"]["host_mono_ms"]
            .as_f64()
            .filter(|_| known && status["is_paused"] == false)
            .map_or(0.0, |at| {
                (crate::native_host::host_mono_ms() - at).clamp(0.0, 10_000.0) / 1000.0
            });
        let position = seconds("current_time") + since;
        if cast.resume_status_pending {
            // A publication for another song cannot direct this one.
            if !intended {
                return false;
            }
            position
        } else {
            // Resolve the whole transport prefix before the first sound.
            // Preserve a Remote's pending seek even if it ends in pause.
            let before_controls = intended || (!known && cast.local_play_intent.is_none());
            let commands = app.lock_commands(Transport {
                playing: before_controls,
                position,
                duration: seconds("duration"),
            });
            playing = commands.playing.unwrap_or(intended);
            if !(playing || intended && commands.queued_seek) {
                return false;
            }
            through = commands.through;
            commands.position.unwrap_or(position)
        }
    };
    let duration = seconds("duration");
    let program = output::signature(app, true).ok();
    let c = &mut app.native().local_output.controller;
    *c = Controller {
        selected: true,
        owns_playback: true,
        playing,
        position,
        duration,
        program,
        background: Some(BackgroundOutput::default()),
        version: c.version,
        ..Controller::default()
    };
    c.bump();
    if recovering {
        // Fence the waiting worker and drain its Disconnect without
        // publishing the receiver's old seek over the local position.
        app.native().cast.prefer_local_playback();
    }
    if handback {
        app.native_clear_output_controls();
    } else {
        app.accept_lock_commands(through);
        app.native().cast.resume_status_pending = false;
    }
    app.native().revision += 1;
    true
}

/// The page is back and takes over at the present place.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn leave_background(app: &mut AppState) {
    let c = &app.native().local_output.controller;
    if c.background.is_some() {
        // A Remote can pause or advance the song while locked. Remember what
        // we return in case the phone locks again before the page reports.
        let (playing, position, duration) = (c.playing, c.position_at(Instant::now()), c.duration);
        app.native_returned_from_background(playing, position, duration);
        if app.stats_enabled()
            && let Ok(input) = app.current_program()
            && input.current_item.is_some()
        {
            app.native().stats.background_return = Some((input.playback_generation, playing));
        }
        request_local(app);
        app.native().revision += 1;
    }
}

/// A song given back a moment ago is still on its way to the page.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn returning(app: &mut AppState) -> bool {
    let c = &app.native().local_output.controller;
    c.background.is_some() && !c.selected
}

#[cfg(any(target_os = "ios", test))]
pub(crate) fn background_song(app: &mut AppState) -> Option<BackgroundSong> {
    let c = app.native().local_output.controller.clone();
    if !c.selected || !c.playing || c.completed || !c.background.as_ref()?.active {
        return None;
    }
    // The queue can advance before the worker retires the previous speaker.
    let program = c.started.clone()?;
    if program != output::signature(app, true).ok()? {
        return None;
    }
    let facts = app.native_output_audio_facts().ok()?;
    let item = app.current_program().ok()?.current_item?;
    let track = item
        .audio_variants
        .iter()
        .find(|v| v.get("id").and_then(Value::as_str) == Some(&facts.track))?;
    Some(BackgroundSong {
        program,
        route: track.get("audio_url")?.as_str()?.to_owned(),
        seconds: c.position_at(Instant::now()),
        running: c.clock.is_some(),
        key: facts.settings.key_shift as f32,
        gain: bilikara_rust::output_audio::gain(
            facts.settings.volume_percent,
            facts.settings.is_muted,
        ),
    })
}

/// The clock runs only while the speaker does.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn background_sound(app: &mut AppState, program: &str, sound: BackgroundSound) {
    if output::signature(app, true).ok().as_deref() != Some(program) {
        return;
    }
    let c = &mut app.native().local_output.controller;
    if c.background.is_none() || c.started.as_deref() != Some(program) {
        return;
    }
    match sound {
        BackgroundSound::Started(duration) => {
            c.duration = duration;
            c.streaming();
        }
        BackgroundSound::Lost => c.freeze(Instant::now()),
        BackgroundSound::Ended => c.finish(program),
    }
    app.native().revision += 1;
}

fn request_local(app: &mut AppState) {
    let room = &mut app.native().local_output;
    let c = &mut room.controller;
    c.freeze(Instant::now());
    c.selected = false;
    c.owns_playback |= room.output.running.is_some();
    c.error = None;
    c.release_platform = true;
    c.bump();
    app.native_clear_output_controls();
}

/// A start or stop already in flight must finish before changing its version.
pub(crate) fn release_for_connect(app: &mut AppState) {
    let room = &app.native().local_output;
    if !room.busy && (room.controller.selected || !room.controller.release_platform) {
        request_local(app);
        app.native().revision += 1;
    }
}

pub(crate) fn transport_command(command: &Value) -> Result<Control, ApiError> {
    Ok(match command["action"].as_str() {
        Some("play") => Control::Play,
        Some("pause") => Control::Pause,
        Some("toggle-play") => Control::Toggle,
        Some("seek-relative") => {
            Control::SeekRelative(command["delta_seconds"].as_f64().unwrap_or(0.0))
        }
        Some("seek-absolute") => {
            Control::SeekAbsolute(command["target_seconds"].as_f64().unwrap_or(0.0))
        }
        Some("next-track") => Control::Next,
        _ => return Err(ApiError::invalid("Invalid output control")),
    })
}

fn control(app: &mut AppState, c: &mut Controller, instant: Instant) -> Result<(), ApiError> {
    let Some(command) = app.native_output_control() else {
        return Ok(());
    };
    let facts = app.native_output_audio_facts()?;
    if command["playback_generation"] != facts.source.3
        || command["item_id"] != facts.source.0
        || (command["action"] == "next-track"
            && command
                .get("expected_queue_version")
                .and_then(Value::as_str)
                .is_some_and(|version| {
                    app.native_core_snapshot()
                        .is_ok_and(|snapshot| version != snapshot.queue_version)
                }))
    {
        app.native_execute(AppStateRequest::AckPlayerControl {
            schema_version: 1,
            seq: command["seq"].as_u64().unwrap_or(0),
        })?;
        return Ok(());
    }
    let action = transport_command(&command)?;
    let intent = policy::control(
        Transport {
            playing: c.playing,
            position: c.position_at(instant),
            duration: c.duration,
        },
        action,
    )
    .map_err(|_| ApiError::invalid("Invalid output position"))?;
    c.freeze(instant);
    c.position = intent.transport.position;
    c.playing = intent.transport.playing;
    if c.playing {
        c.error = None;
        c.release_platform = false;
    }
    c.restart |= intent.restart;
    c.bump();
    if intent.next {
        advance(app, c, Some(facts.source.3), instant)?;
    }
    app.native_execute(AppStateRequest::AckPlayerControl {
        schema_version: 1,
        seq: command["seq"].as_u64().unwrap_or(0),
    })?;
    Ok(())
}
fn advance(
    app: &mut AppState,
    c: &mut Controller,
    generation: Option<u64>,
    instant: Instant,
) -> Result<(), ApiError> {
    let facts = app.native_output_audio_facts()?;
    if generation.is_none() {
        app.native_execute(AppStateRequest::ApplyPlayerStatusObservation {
            schema_version: 1,
            expected_playback_generation: facts.source.3,
            item_id: facts.source.0.clone(),
            is_paused: false,
            current_time: c.duration,
            duration: c.duration,
            now: now(),
        })?;
    }
    let delay = facts.settings.song_advance_delay_seconds.max(0) as u64;
    let reset_av_delay = app.native().cache_policy.reset_offset_on_next;
    app.native_execute(AppStateRequest::AdvanceToNext {
        expected_queue_version: None,
        schema_version: 1,
        expected_playback_generation: facts.source.3,
        reset_av_delay,
        now: now(),
    })?;
    c.completed = false;
    c.clock = None;
    c.position = 0.0;
    c.anchor = 0.0;
    c.duration = 0.0;
    c.playing = true;
    c.pending = true;
    c.transition = Some(instant + Duration::from_secs(delay));
    Ok(())
}

struct Plan {
    action: Action,
    version: u64,
    program: Option<String>,
    position: f64,
}
fn plan(app: &mut AppState, instant: Instant, paint: bool) -> Result<Option<Plan>, ApiError> {
    let mut c = app.native().local_output.controller.clone();
    if !c.owns_playback && !c.selected {
        // The note why the check ended belongs to the song that ended it.
        if let Some(song) = app.native().local_output.output.declined.take()
            && output::signature(app, true).ok().as_deref() == Some(&song)
        {
            app.native().local_output.output.declined = Some(song);
        }
        return Ok(None);
    }
    if app.native().local_output.busy {
        return Ok(None);
    }
    // The queue reached a local video beyond this pipeline: the ordinary player
    // goes on with it instead of an error that only a person could leave.
    if c.selected
        && c.background.is_none()
        && c.transition.is_none_or(|end| instant >= end)
        && beyond_pipeline(app)
    {
        request_local(app);
        app.native().local_output.output.declined = output::signature(app, true).ok();
        c = app.native().local_output.controller.clone();
    }
    let facts = match app.native_output_audio_facts() {
        Ok(f) => Some(f),
        Err(e) if e.code == "output_media" => None,
        Err(e) => return Err(e),
    };
    let program = facts
        .as_ref()
        .map(|_| output::signature(app, true))
        .transpose()?;
    if program != c.program {
        c.program = program.clone();
        c.start_over();
        c.restart = false;
    }
    if c.selected && facts.is_some() {
        control(app, &mut c, instant)?;
    }
    let program = output::signature(app, true).ok();
    let facts = app.native_output_audio_facts().ok();
    // Only a local video has tracks that the running pipeline did not open.
    if c.selected
        && c.background.is_none()
        && c.started == program
        && !c.restart
        && let Some(facts) = &facts
        && let Some(running) = &app.native().local_output.output.running
        && running
            .tracks
            .get()
            .is_some_and(|tracks| !tracks.contains(&facts.track))
    {
        c.freeze(instant);
        c.restart = true;
        c.bump();
    }
    if c.transition.is_some_and(|t| instant >= t) {
        c.transition = None;
    }
    c.transition_remaining = c.transition.map_or(0, |t| {
        t.saturating_duration_since(instant).as_millis() as u64
    });
    if paint {
        c.position = c.position_at(instant);
        c.status_sequence = c.status_sequence.saturating_add(1);
    }
    let action = policy::decide(Facts {
        selected: c.selected,
        authorized: true,
        busy: false,
        blocked: c.error.is_some(),
        has_item: facts.is_some(),
        cache_ready: facts.as_ref().is_some_and(|f| f.cache_ready),
        active: match &c.background {
            Some(background) => background.active,
            None => app.native().local_output.output.running.is_some(),
        },
        same_program: c.started == program,
        playing: c.playing,
        restart: c.restart,
        completed: c.completed,
        waiting_for_transition: c.transition.is_some(),
    });
    let plan = Plan {
        action,
        version: c.version,
        program,
        position: c.position,
    };
    if matches!(action, Action::Keep | Action::Wait) {
        c.pending = false;
    }
    let observation = if paint && c.selected && c.clock.is_some() {
        facts.as_ref().map(|f| {
            (
                f.source.0.clone(),
                f.source.3,
                c.position,
                c.duration,
                !c.playing,
            )
        })
    } else {
        None
    };
    app.native().local_output.controller = c;
    if paint {
        app.native().revision += 1;
    }
    if let Some((item, generation, position, duration, paused)) = observation {
        app.native_execute(AppStateRequest::ApplyPlayerStatusObservation {
            schema_version: 1,
            expected_playback_generation: generation,
            item_id: item,
            is_paused: paused,
            current_time: position,
            duration,
            now: now(),
        })?;
    }
    if paint && let Some(facts) = facts {
        let room = &app.native().local_output;
        let observation = room
            .controller
            .observation(&facts.source.0, facts.source.3, room);
        let intent = room.controller.playing;
        app.native_record_observation_anchor(
            &observation,
            &facts.settings,
            "native_output",
            Some(intent),
        );
    }
    Ok(Some(plan))
}
pub(crate) fn maintain(context: Arc<HostContext>) {
    let mut last = Instant::now() - Duration::from_secs(2);
    while !context.stop.load(Ordering::Acquire) {
        let instant = Instant::now();
        let paint = last.elapsed() >= Duration::from_secs(1);
        if paint {
            last = instant;
        }
        if let Ok(Some(plan)) = with_app(|app| plan(app, instant, paint)) {
            let own_speaker = with_app(|app| {
                let c = &mut app.native().local_output.controller;
                if let Some(background) = &mut c.background {
                    match plan.action {
                        Action::Start => background.active = true,
                        Action::Stop | Action::Pause => background.active = false,
                        _ => {}
                    }
                }
                Ok(c.background.is_some())
            })
            .unwrap_or(false);
            let result = match plan.action {
                Action::Start | Action::Stop | Action::Pause if own_speaker => Ok(()),
                Action::Start => {
                    output::start_managed(&context, plan.position, plan.version).map(|_| ())
                }
                Action::Stop => output::stop(false, None).map(|_| ()),
                Action::Pause => output::stop(true, None).map(|_| ()),
                Action::Disconnected => {
                    let _ = output::stop(false, Some("cast_not_authorized"));
                    Err(failure(
                        409,
                        "not_authorized",
                        "房台已断开，请重新授权或选择本地输出",
                    ))
                }
                Action::Advance => with_app(|app| {
                    let mut c = app.native().local_output.controller.clone();
                    if c.version == plan.version
                        && output::signature(app, true).ok() == plan.program
                    {
                        advance(app, &mut c, None, instant)?;
                        app.native().local_output.controller = c;
                        app.native().revision += 1;
                    }
                    Ok(())
                }),
                Action::Keep | Action::Wait => Ok(()),
            };
            let _ = with_app(|app| {
                if app.native().local_output.controller.version != plan.version {
                    return Ok(());
                }
                if let Err(error) = result {
                    if error.code != "cast_busy" {
                        app.native().local_output.controller.fail(&error.code);
                        app.native().revision += 1;
                    }
                    return Ok(());
                }
                if plan.action == Action::Start {
                    let duration = app
                        .native()
                        .local_output
                        .output
                        .running
                        .as_ref()
                        .map_or(0.0, |r| {
                            r.duration_us.load(Ordering::Acquire) as f64 / 1_000_000.0
                        });
                    let delivered = app
                        .native()
                        .local_output
                        .output
                        .running
                        .as_ref()
                        .is_some_and(|r| {
                            r.played.load(Ordering::Acquire) && r.delivered.load(Ordering::Acquire)
                        });
                    let c = &mut app.native().local_output.controller;
                    c.started = plan.program;
                    c.anchor = c.position;
                    c.clock = None;
                    if c.background.is_none() {
                        c.duration = duration;
                    }
                    if delivered {
                        c.streaming();
                    }
                    c.restart = false;
                    c.pending = false;
                    app.native().revision += 1;
                } else if matches!(plan.action, Action::Stop | Action::Pause) {
                    let c = &mut app.native().local_output.controller;
                    c.freeze(instant);
                    c.restart = false;
                    c.pending = false;
                    app.native().revision += 1;
                }
                if !app.native().local_output.controller.selected
                    && app.native().local_output.output.running.is_none()
                {
                    let c = app.native().local_output.controller.clone();
                    if let Ok(f) = app.native_output_audio_facts() {
                        for action in [
                            json!({"action":"seek-absolute","target_seconds":c.position}),
                            json!({"action":if c.playing{"play"}else{"pause"}}),
                        ] {
                            app.native_execute(AppStateRequest::IssuePlayerControl {
                                schema_version: 1,
                                control: crate::app_state::PlayerControlInput {
                                    expected_queue_version: None,
                                    action: action["action"].as_str().unwrap().into(),
                                    playback_generation: f.source.3,
                                    item_id: f.source.0.clone(),
                                    delta_seconds: 0.0,
                                    target_seconds: action["target_seconds"].as_f64(),
                                    // Atomic restore: the seek carries the
                                    // resulting intent; the trailing command
                                    // stays for compatibility and is a no-op.
                                    play_intent: (action["action"] == "seek-absolute")
                                        .then_some(c.playing),
                                },
                                now: now(),
                            })?;
                        }
                    }
                    app.native().local_output.controller = Controller::default();
                    app.native().revision += 1;
                }
                Ok(())
            });
        }
        let desired = with_app(|app| {
            use super::super::output_platform::OutputActivity::*;
            let room = &app.native().local_output;
            Ok(if room.controller.release_platform {
                Stopped
            } else if room.output.running.is_some() {
                Playing
            } else if room.controller.owns_playback
                && room.controller.selected
                && room.controller.program.is_some()
            {
                Paused
            } else {
                Stopped
            })
        });
        if let Ok(desired) = desired {
            match super::super::output_platform::apply(desired) {
                Ok(()) => (),
                Err(error) => {
                    let _ = with_app(|app| {
                        app.native().local_output.controller.fail(&error.code);
                        app.native().revision += 1;
                        Ok(())
                    });
                }
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = super::super::output_platform::apply(
        super::super::output_platform::OutputActivity::Stopped,
    );
}

#[test]
fn resume_pending_stays_retired_after_native_output_returns_to_web() {
    let (mut app, _) = crate::app_state::native_session::ear_monitor_tests::setup();
    let generation = app.current_program().unwrap().playback_generation;
    let resume = json!({"item_id":"first","playback_generation":generation,
        "position":21.0,"is_paused":false,"operation_id":1});
    let cast = &mut app.native().cast;
    cast.operation = 1;
    cast.resume = Some(resume.clone());
    cast.published_resume = Some(resume.clone());
    cast.resume_status_pending = true;
    assert_eq!(
        app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
        true
    );

    request_native(&mut app).unwrap();
    assert!(app.native().local_output.controller.owns_playback);
    let native = app.native_snapshot(true).unwrap();
    app.native().local_output.controller.position = 42.0;
    request_local(&mut app);
    // The maintenance loop resets the controller after the output stops.
    app.native().local_output.controller = Controller::default();
    let web = app.native_snapshot(true).unwrap();
    assert_eq!(web["playback_generation"], generation);
    assert_eq!(web["current_item"]["id"], "first");
    assert_eq!(web["cast"]["resume"], resume);
    assert_eq!(web["cast"]["resume_pending"], false);
    assert_eq!(native["cast"]["resume_pending"], false);
}

#[cfg(test)]
pub(crate) fn test_background_switch(app: &mut AppState, manual: bool) {
    use bilikara_rust::account_stats::Playback::{Playing, Unknown};
    assert!(enter_background(app));
    let first = plan(app, Instant::now(), true).unwrap().unwrap();
    assert_eq!(first.action, Action::Start);
    let old = first.program.unwrap();
    let c = &mut app.native().local_output.controller;
    c.background.as_mut().unwrap().active = true;
    c.started = Some(old.clone());
    let mut between = None;
    if manual {
        let f = app.native_output_audio_facts().unwrap();
        app.native_execute(AppStateRequest::IssuePlayerControl {
            schema_version: 1,
            control: crate::app_state::PlayerControlInput {
                expected_queue_version: None,
                action: "next-track".into(),
                playback_generation: f.source.3,
                item_id: f.source.0,
                delta_seconds: 0.,
                target_seconds: None,
                play_intent: None,
            },
            now: now(),
        })
        .unwrap();
    } else {
        background_sound(app, &old, BackgroundSound::Started(30.));
        background_sound(app, &old, BackgroundSound::Ended);
        assert_eq!(
            plan(app, Instant::now(), true).unwrap().unwrap().action,
            Action::Advance
        );
        let mut c = app.native().local_output.controller.clone();
        advance(app, &mut c, None, Instant::now()).unwrap();
        app.native().local_output.controller = c;
        between = Some((
            app.native_snapshot(true).unwrap(),
            background_song(app).is_none(),
        ));
    }
    let at = Instant::now();
    let stop = plan(app, at, true).unwrap().unwrap();
    assert_eq!(stop.action, Action::Stop);
    let new = stop.program.unwrap();
    assert_ne!(new, old);
    app.native()
        .local_output
        .controller
        .background
        .as_mut()
        .unwrap()
        .active = false;
    background_sound(app, &old, BackgroundSound::Started(30.));
    let c = &app.native().local_output.controller;
    assert!(
        c.clock.is_none(),
        "the previous speaker must not start the clock"
    );
    assert_eq!(c.duration, 0.);
    let wait = plan(app, Instant::now() + Duration::from_secs(1), true)
        .unwrap()
        .unwrap();
    assert_eq!(wait.action, Action::Wait);
    let s = app.native_snapshot(true).unwrap();
    assert_eq!(
        app.stats_output(),
        Unknown,
        "started={}, position={}",
        s["current_item_started"],
        s["media_output"]["position"]
    );
    assert_eq!(s["current_item_started"], false);
    assert_eq!(s["media_output"]["position"], 0.);
    assert_eq!(s["media_output"]["duration"], 0.);
    assert_eq!(stop.position, 0.);
    if let Some((snapshot, silent)) = between {
        assert_eq!(snapshot["current_item"]["id"], "song-two");
        assert!(silent);
        assert_eq!(snapshot["media_output"]["position"], 0.);
        assert_eq!(snapshot["media_output"]["duration"], 0.);
    }

    let start = plan(app, at + Duration::from_secs(4), true)
        .unwrap()
        .unwrap();
    assert_eq!(start.action, Action::Start);
    let c = &mut app.native().local_output.controller;
    c.background.as_mut().unwrap().active = true;
    c.started = Some(new.clone());
    background_sound(app, &new, BackgroundSound::Started(120.));
    plan(app, Instant::now() + Duration::from_secs(1), true).unwrap();
    assert_eq!(app.stats_output(), Playing);
    assert_eq!(
        app.native_snapshot(true).unwrap()["current_item_started"],
        true
    );
}

#[cfg(test)]
pub(crate) fn test_background_playback(app: &mut AppState) {
    assert!(enter_background(app));
    let first = plan(app, Instant::now(), true).unwrap().unwrap();
    assert!(matches!(first.action, Action::Start));
    let program = first.program.unwrap();
    let c = &mut app.native().local_output.controller;
    c.background.as_mut().unwrap().active = true;
    c.started = Some(program.clone());
    c.anchor = c.position;
    background_sound(app, &program, BackgroundSound::Started(120.));
    plan(app, Instant::now() + Duration::from_secs(5), true).unwrap();
}

#[cfg(test)]
fn run_at(app: &mut AppState, position: f64, tracks: &[&str]) {
    request_native(app).unwrap();
    output::test_running(app, tracks);
    let program = output::signature(app, true).ok();
    let c = &mut app.native().local_output.controller;
    c.position = position;
    c.duration = 60.0;
    c.program = program.clone();
    c.started = program;
    c.restart = false;
    c.pending = false;
}

/// `opened` holds the selected track, and only a choice outside it restarts.
#[cfg(test)]
pub(crate) fn test_unopened_track(opened: &[&str]) {
    with_app(|app| {
        run_at(app, 7.0, opened);
        assert_eq!(
            plan(app, Instant::now(), false)?.unwrap().action,
            Action::Keep
        );
        run_at(app, 7.0, &["another"]);
        let stop = plan(app, Instant::now(), false)?.unwrap();
        assert_eq!(stop.action, Action::Stop);
        assert!(stop.program.is_some());
        app.native().local_output.output.end(2, false, None);
        let c = &mut app.native().local_output.controller;
        assert!(c.selected && c.playing && c.error.is_none());
        c.restart = false;
        let start = plan(app, Instant::now(), false)?.unwrap();
        assert_eq!((start.action, start.position), (Action::Start, 7.0));
        app.native().local_output.controller = Controller::default();
        Ok(())
    })
    .unwrap();
}

/// The current song is a prepared local video beyond the pipeline.
#[cfg(test)]
pub(crate) fn test_local_format_returns_to_the_player() {
    with_app(|app| {
        let error = request_native(app).unwrap_err();
        assert_eq!(
            (error.status, error.code.as_str()),
            (409, "cast_output_local_format")
        );
        assert!(!app.native().local_output.controller.owns_playback);
        // The queue brought the song while the check was running.
        output::test_running(app, &["before"]);
        app.native().local_output.controller = Controller {
            selected: true,
            owns_playback: true,
            local_preview: true,
            playing: true,
            position: 41.0,
            program: Some("the song before".into()),
            started: Some("the song before".into()),
            transition: Some(Instant::now() + Duration::from_secs(5)),
            ..Controller::default()
        };
        plan(app, Instant::now(), false)?;
        assert!(
            app.native().local_output.controller.selected,
            "not during the break between two songs"
        );
        app.native().local_output.controller.transition = None;
        assert_eq!(
            plan(app, Instant::now(), false)?.unwrap().action,
            Action::Stop
        );
        let c = &app.native().local_output.controller;
        assert!(!c.selected && c.playing && c.error.is_none());
        assert_eq!(c.position, 0.0, "the song starts at its beginning");
        app.native().local_output.output.end(2, false, None);
        app.native().local_output.controller = Controller::default();
        assert!(plan(app, Instant::now(), false)?.is_none());
        let note =
            |app: &mut AppState| app.native().local_output.output.snapshot()["last_error"].clone();
        assert_eq!(note(app), "cast_output_local_format");
        app.native().local_output.output.declined = Some("the song before".into());
        plan(app, Instant::now(), false)?;
        assert!(note(app).is_null());
        Ok(())
    })
    .unwrap();
}

#[cfg(test)]
mod ear_monitor_tests {
    use super::*;

    #[test]
    fn stats_native_background_requires_a_live_sound_clock_and_rejects_stale_callbacks() {
        use bilikara_rust::account_stats::Playback::{Idle, Playing, Unknown};
        let (mut app, _) = crate::app_state::native_session::ear_monitor_tests::setup();
        let current = output::signature(&mut app, true).unwrap();
        let c = &mut app.native().local_output.controller;
        c.owns_playback = true;
        c.selected = true;
        c.playing = true;
        c.background = Some(BackgroundOutput { active: true });
        c.started = Some(current.clone());
        c.program = c.started.clone();
        assert_eq!(app.stats_output(), Unknown);
        background_sound(&mut app, "previous", BackgroundSound::Started(120.));
        assert_eq!(app.stats_output(), Unknown);
        background_sound(&mut app, &current, BackgroundSound::Started(120.));
        assert_eq!(app.stats_output(), Playing);
        background_sound(&mut app, &current, BackgroundSound::Lost);
        assert_eq!(app.stats_output(), Unknown);
        app.native().local_output.controller.playing = false;
        assert_eq!(app.stats_output(), Idle);
    }

    #[test]
    fn local_output_anchor_is_stamped_on_observation_commit_only() {
        let (mut app, _) = crate::app_state::native_session::ear_monitor_tests::setup();
        app.native().local_output.controller.owns_playback = true;
        app.native().local_output.controller.selected = true;
        app.native().local_output.controller.playing = true;
        let before = crate::native_host::host_mono_ms();
        plan(&mut app, Instant::now(), true).unwrap();
        let snapshot = app.native_snapshot(false).unwrap();
        let anchor = &snapshot["player_status"]["anchor"];
        assert_eq!(anchor["source"], "native_output");
        assert_eq!(anchor["status_sequence"], 1);
        assert_eq!(anchor["play_intent"], true);
        assert_eq!(anchor["paused"], true); // not streaming yet
        assert_eq!(anchor["av_delay_ms"], 250);
        assert!(anchor["host_mono_ms"].as_f64().unwrap() >= before);
        assert_eq!(
            app.native_snapshot(true).unwrap()["player_status"]["anchor"],
            *anchor
        );
        plan(&mut app, Instant::now(), false).unwrap();
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["anchor"],
            *anchor
        );
        plan(&mut app, Instant::now(), true).unwrap();
        let next = app.native_snapshot(false).unwrap();
        assert_eq!(next["player_status"]["anchor"]["status_sequence"], 2);
        assert!(
            next["player_status"]["anchor"]["host_mono_ms"]
                .as_f64()
                .unwrap()
                >= anchor["host_mono_ms"].as_f64().unwrap()
        );
        app.native().local_output.controller.owns_playback = false;
        assert!(app.native_snapshot(false).unwrap()["player_status"].is_null());
    }
}
