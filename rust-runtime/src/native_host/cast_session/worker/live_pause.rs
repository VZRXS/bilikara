// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Pure live outputs use `Hold`. A retained generation keeps its original HTTP
//! address, producer and timestamps until resume or fallback. What a receiver
//! is known to do with Pause is one fact for both kinds of live output:
//! `show_control` asks and teaches it here too.
use super::*;
use crate::app_state::cast::LivePause as Support;

pub(super) const HOLD_LIMIT: Duration = Duration::from_secs(120);
pub(super) const PLAY_LIMIT: Duration = Duration::from_secs(6);
pub(super) const IDLE_CLOSE: Duration = Duration::from_secs(8);

struct Deferred {
    // Compare receiver RelTime with the start of deferral, never with the
    // extrapolated Host display clock. Preserve progress across an EOF reset.
    initial_relative: Option<f64>,
    advanced: bool,
}

pub(super) struct Hold {
    since: Instant,
    remote: bool,
    deferred: Option<Deferred>,
    reader_lost: Option<Instant>,
    position: f64,
    settings: Option<media::Baked>,
    learned: Support,
    resumed: Option<Instant>,
    pub(super) playing: bool,
    reliable_position: Option<f64>,
}

impl Hold {
    pub(super) fn resuming(&self) -> bool {
        self.resumed.is_some()
    }

    pub(super) fn poll_limit(&self) -> Duration {
        if self.deferred.is_some() {
            return MONITOR_TIMEOUT;
        }
        let remaining = self.resumed.map_or_else(
            || HOLD_LIMIT.saturating_sub(self.since.elapsed()),
            |at| PLAY_LIMIT.saturating_sub(at.elapsed()),
        );
        remaining.min(MONITOR_TIMEOUT)
    }

    fn keepalive(&self) -> bool {
        matches!(self.learned, Support::TryKeepalive | Support::Keepalive)
    }

    pub(super) fn confirmed(&self) -> bool {
        self.deferred.is_none() && !self.resuming()
    }

    fn facts(&self, fallback: Option<&'static str>) -> diagnostics::LivePauseFacts {
        diagnostics::LivePauseFacts {
            active_since: (fallback.is_none() && self.confirmed()).then_some(self.since),
            method: if fallback.is_some() {
                "rebuild"
            } else {
                "in_place"
            },
            fallback,
            duration_ms: self
                .resumed
                .unwrap_or_else(Instant::now)
                .saturating_duration_since(self.since)
                .as_millis() as u64,
            resume_ms: self
                .resumed
                .filter(|_| fallback.is_none())
                .map(|at| at.elapsed().as_millis() as u64),
            learned: self.learned,
        }
    }
}

/// A dead URI cannot be resumed. Keep a confirmed pause through a brief
/// Wi-Fi interruption before normal recovery binds a new listener.
pub(super) async fn wait_for_rebind(
    context: &HostContext,
    id: u64,
    cancel: &CancellationToken,
    generation: u64,
) -> Result<(), ApiError> {
    let mut network = context.subscribe_network();
    let initial = network.borrow_and_update().generation;
    let deadline = tokio::time::Instant::now() + RECEIVER_SILENCE;
    loop {
        let interrupted = with_app(|app| {
            if cancel.is_cancelled() || app.native().cast.operation != id {
                return Err(error("cancelled"));
            }
            if app.native().cast.handoff.retiring()
                || !app.native().cast.output_enabled
                || !app.is_current_program(generation)
            {
                return Ok(true);
            }
            // Apply an accepted command before recovery samples local intent.
            // The dead URI must never receive Play, Seek or Stop.
            let state = &mut app.native().cast;
            match &state.control {
                None => return Ok(false),
                // Probe is dispatched by the room loop. Program and file changes
                // belong to their own generation, never consume them as a live seek.
                Some(Control::Probe | Control::ProgramChanged | Control::FileTrack { .. }) => {
                    return Ok(true);
                }
                // Restart's settings are already committed. Rebinding replaces
                // the dead output using those settings, retaining this pause.
                Some(Control::Restart | Control::Pause) => state.paused = true,
                Some(Control::Play) => state.paused = false,
                Some(Control::Seek(target)) => {
                    state.position = *target;
                    // This URI is already dead. Preserve the explicit target
                    // ahead of the retained live clock during handback.
                    if state.composited.is_none() {
                        state.handback_position = Some(*target);
                    }
                }
                Some(Control::Next) => {
                    advance_locked(app, generation)?;
                    let next = app.current_program()?;
                    let ready = next
                        .current_item
                        .is_some_and(|item| item.cache_status == "ready");
                    let state = &mut app.native().cast;
                    reserve_program(state, next.playback_generation, ready);
                    state.handback_position = None;
                    state.paused = false;
                }
            }
            let state = &mut app.native().cast;
            state.control = None;
            state.control_busy = false;
            app.native().revision += 1;
            Ok(true)
        })?;
        let change = *network.borrow_and_update();
        if interrupted || (change.generation != initial && change.lan_available) {
            return Ok(());
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(error("cancelled")),
            _ = tokio::time::sleep_until(deadline) => return Ok(()),
            event = network.changed() => if event.is_err() { return Err(error("stopped")); },
            _ = tokio::time::sleep(Duration::from_millis(30)) => {}
        }
    }
}

pub(super) struct Session<'a> {
    pub id: u64,
    pub connection: u64,
    pub client: &'a ControlClient,
    pub endpoint: &'a CastEndpoint,
    pub trace: &'a SessionTrace,
    pub cancel: &'a CancellationToken,
    pub renderer: &'a Renderer,
}

// Explicitly adding the receiver (URL, QR or assisted pairing) resets only
// pause learning. Discovery, key-based Connect and automatic retries do not.
pub(super) fn reset_device(app: &mut crate::app_state::AppState, renderer: &Renderer) {
    let key = renderer_key(renderer);
    app.native().cast.clear_pause_rejection(&key);
    if preference_key(renderer).is_none() {
        if let Some(d) = app.native().cast.session_devices.get_mut(&key) {
            d.live_pause = Support::Unknown;
        }
        return;
    }
    let Some(mut device) = app
        .cast_preferences()
        .ok()
        .and_then(|p| p.devices.get(&key))
        .cloned()
    else {
        return;
    };
    if device.live_pause != Support::Unknown
        && let Ok(snap) = app.native_core_snapshot()
    {
        device.live_pause = Support::Unknown;
        if app.cast_set_device(&key, snap.revision, device).is_err() {
            eprintln!("[cast] cast_preferences_write_failed; continuing connection");
        }
    }
}

impl Session<'_> {
    pub(super) fn rejected_twice(
        &self,
        generation: u64,
        reason: Option<&'static str>,
    ) -> Result<bool, ApiError> {
        with_app(|app| {
            let s = &mut app.native().cast;
            if s.operation != self.id
                || s.generation != generation
                || s.room_held()
                || self.cancel.is_cancelled()
                || !s.output_enabled
            {
                return Ok(false);
            }
            let key = renderer_key(self.renderer);
            let explicit = reason.filter(|code| matches!(*code, "soap_701" | "soap_401"));
            let previous = s.live_pause_rejection.take();
            let Some(code) = explicit else {
                return Ok(false);
            };
            if previous.is_some_and(|(device, last)| device == key && last == code) {
                return Ok(true);
            }
            s.live_pause_rejection = Some((key, code));
            Ok(false)
        })
    }

    pub(super) fn learned(&self) -> Result<Support, ApiError> {
        let key = renderer_key(self.renderer);
        with_app(|app| {
            Ok(app
                .cast_preferences()?
                .devices
                .get(&key)
                .map(|d| d.live_pause)
                .or_else(|| {
                    app.native()
                        .cast
                        .session_devices
                        .get(&key)
                        .map(|d| d.live_pause)
                })
                .unwrap_or_default())
        })
    }

    pub(super) fn learn(&self, generation: u64, support: Support) {
        let _ = with_app(|app| {
            let state = &app.native().cast;
            if state.operation != self.id
                || state.generation != generation
                || state.room_held()
                || !state.output_enabled
                || !state.owns_playback
                || self.cancel.is_cancelled()
            {
                return Ok(());
            }
            let key = renderer_key(self.renderer);
            let persistent = preference_key(self.renderer).is_some();
            let mut device = if persistent {
                app.cast_preferences()?.devices.get(&key)
            } else {
                app.native().cast.session_devices.get(&key)
            }
            .cloned()
            .unwrap_or_default();
            if device.live_pause == support {
                return Ok(());
            }
            device.live_pause = support;
            let revision = app.native_core_snapshot()?.revision;
            if persistent {
                app.cast_set_device(&key, revision, device)
            } else {
                app.cast_set_session_device(&key, revision, device)
            }
        });
    }

    pub(super) fn attached(&self, generation: u64) -> bool {
        self.endpoint
            .reader_activity(generation)
            .is_some_and(|r| r.attached)
    }

    /// When the receiver answered a Pause that it was then seen to follow.
    pub(super) async fn confirm(&self, output: u64) -> Result<Instant, &'static str> {
        let pause = soap(self.client.pause(self.cancel)).await;
        let answered = Instant::now();
        self.trace
            .record_operation(Some(self.connection), Some(output), &pause);
        if let Err(e) = pause.result {
            return Err(match e.upnp_code {
                Some(701) => "soap_701",
                Some(401) => "soap_401", // UPnP Invalid Action, not HTTP authentication.
                _ => "pause_failed",
            });
        }
        tokio::time::timeout(MONITOR_TIMEOUT, async {
            loop {
                let op = self.client.get_transport_info(self.cancel).await;
                self.trace
                    .record_operation(Some(self.connection), Some(output), &op);
                if matches!(op.result, Ok(TransportState::Paused)) {
                    return Ok(answered);
                }
                tokio::select! {
                    _ = self.cancel.cancelled() => return Err("cancelled"),
                    _ = tokio::time::sleep(Duration::from_millis(200)) => {}
                }
            }
        })
        .await
        .unwrap_or(Err("no_confirmation"))
    }

    pub(super) async fn pause(
        &self,
        out: &mut Output,
        remote: bool,
        measured: Option<f64>,
    ) -> Result<(), ApiError> {
        let learned = self.learned()?;
        let (position, settings) = with_app(|app| {
            let settings = media::Baked::current(app, &out.item);
            Ok((app.native().cast.position, settings))
        })?;
        // A delayed PAUSED poll may find the display clock extrapolating.
        // Only trust a validated sample from this poll and a proven clock.
        let trusted = out.consumption.clock_advanced
            || out
                .hold
                .as_ref()
                .is_some_and(|h| h.reliable_position.is_some());
        let position = measured
            .filter(|_| trusted && out.last_position.is_some_and(|p| p > 0.0))
            .unwrap_or(position);
        let mut hold = Hold {
            since: Instant::now(),
            remote,
            deferred: None,
            reader_lost: None,
            position,
            settings,
            learned,
            resumed: None,
            playing: false,
            reliable_position: out.last_position.filter(|_| trusted),
        };
        let keep = hold.keepalive();
        let result = if learned == Support::Rebuild {
            Err("learned")
        } else if remote {
            Ok(())
        } else {
            self.confirm(out.id).await.map(|_| ())
        };
        if self.cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        if self.rejected_twice(out.generation, result.err())? {
            hold.learned = Support::Rebuild;
            self.learn(out.generation, Support::Rebuild);
        }
        if result.is_ok() {
            hold.since = Instant::now();
            out.live_handback.pause(hold.since);
            out.live_handback.body_elapsed = out.live.as_ref().map(|live| live.stream.clock().0);
        }
        out.hold = Some(hold);
        if let Err(reason) = result {
            return self.rebuild(out, reason).await;
        }
        if !self.attached(out.generation) {
            return self.rebuild(out, "reader_closed").await;
        }
        if let Some(live) = &out.live {
            live.stream.set_paused(true, keep);
        }
        out.paused = true;
        out.clock_running = false;
        out.end_progress = EndProgress::default();
        out.consumption.reset();
        out.start = position;
        update(self.id, |s| {
            s.paused = true;
            s.position = position;
            s.receiver_state = Some("paused");
        });
        self.trace
            .live_pause(out.id, out.hold.as_ref().unwrap().facts(None));
        Ok(())
    }

    // false means that the caller must enter the normal Play rebuild arm.
    pub(super) async fn play(&self, out: &mut Output, remote: bool) -> Result<bool, ApiError> {
        let Some(hold) = &out.hold else {
            return Ok(false);
        };
        if hold.deferred.is_some() {
            out.hold = None;
            return Ok(false);
        }
        let settings = with_app(|app| Ok(media::Baked::current(app, &out.item)))?;
        let reason = if hold.settings != settings {
            Some("settings_changed")
        } else if hold.since.elapsed() >= HOLD_LIMIT {
            Some("pause_limit")
        } else if !self.attached(out.generation) {
            Some("resume_reader_closed")
        } else if !remote
            && record(
                self.trace,
                self.connection,
                Some(out.id),
                soap(self.client.play(self.cancel)).await,
            )
            .is_err()
        {
            Some("play_failed")
        } else {
            None
        };
        if let Some(reason) = reason {
            // The user has asked to play. Even a remote hold can now retire.
            if let Some(h) = &mut out.hold {
                h.remote = false;
            }
            self.rebuild(out, reason).await?;
            return Ok(false);
        }
        let now = Instant::now();
        let hold = out.hold.as_mut().unwrap();
        // The receiver may have drained a little buffered media while
        // acknowledging Pause. That is not evidence of progress after Play.
        if !remote
            && hold.reliable_position.is_some()
            && let Some(last) = out.last_position.filter(|p| *p > 0.0)
        {
            hold.reliable_position = Some(last);
        }
        hold.resumed = Some(now);
        // Freeze the pause at Play even if the output ends before progress
        // is confirmed. Only tick can publish a successful resume latency.
        let mut facts = hold.facts(None);
        facts.resume_ms = None;
        self.trace.live_pause(out.id, facts);
        hold.playing = remote;
        out.live_handback
            .resume(now, self.endpoint.live_write_marker(out.generation));
        out.start = hold.position;
        out.began = now;
        out.position_advanced = now;
        out.paused = false;
        out.clock_running = true;
        out.consumption.reset();
        out.end_progress = EndProgress::default();
        if let Some(live) = &out.live {
            self.endpoint.resume_live_pacing(out.generation);
            live.stream.set_paused(false, false);
        }
        update(self.id, |s| {
            s.paused = false;
            s.receiver_state = Some("playing");
        });
        Ok(true)
    }

    pub(super) async fn rebuild(
        &self,
        out: &mut Output,
        reason: &'static str,
    ) -> Result<(), ApiError> {
        let Some(mut hold) = out.hold.take() else {
            return Ok(());
        };
        // A pause confirmation can overlap a Pure K handoff. Never send
        // a fallback Stop after the receiver has taken back playback.
        if self.cancel.is_cancelled()
            || !with_app(|app| {
                let state = &app.native().cast;
                Ok(state.operation == self.id
                    && state.generation == out.generation
                    && !state.handoff.retiring())
            })?
        {
            return Err(error("cancelled"));
        }
        let exited = reason == "receiver_exit";
        let defer = exited || (hold.remote && !hold.resuming());
        // The reader may disappear before SOAP silence is conclusive.
        // Retiring the URI must not erase the receiver's paused position.
        // Keep it only on this output, separate from the resume clock.
        if !exited && reason != "seek" && hold.confirmed() && out.live.is_some() {
            out.live_handback.retired_pause = out.live_handback.paused_position();
        }
        self.trace.live_pause(out.id, hold.facts(Some(reason)));
        if !defer {
            let _ = record(
                self.trace,
                self.connection,
                Some(out.id),
                soap(self.client.stop(self.cancel)).await,
            );
        }
        if let Some(live) = out.live.take() {
            live.stop().await;
        }
        self.endpoint.clear_generation();
        out.paused = true;
        out.clock_running = false;
        out.intentional_stop = !defer;
        out.start = hold.position;
        out.end_progress = EndProgress::default();
        out.consumption.reset();
        update(self.id, |s| {
            s.paused = true;
            s.position = hold.position;
            s.receiver_state = Some("paused");
        });
        if defer {
            // Keep the hold so terminal polls cannot count towards reconnect.
            // After Back the clock may have reset or belong to another player.
            hold.deferred = Some(Deferred {
                initial_relative: out.last_position.filter(|p| !exited && *p > 0.0),
                advanced: false,
            });
            out.hold = Some(hold);
        }
        Ok(())
    }

    /// Return true to schedule the existing Play rebuild arm.
    pub(super) async fn observe(
        &self,
        out: &mut Output,
        state: TransportState,
        measured: Option<f64>,
        verified_uri: bool,
    ) -> Result<bool, ApiError> {
        let terminal = matches!(state, TransportState::Stopped | TransportState::NoMedia);
        if let Some(hold) = &mut out.hold {
            if let Some(deferred) = &mut hold.deferred {
                // A different URI was already filtered by observe_track. With
                // no URI, PLAYING alone could be another sender taking over.
                let advanced = measured
                    .and(out.last_position)
                    .filter(|p| *p > 0.0)
                    .is_some_and(|p| p > *deferred.initial_relative.get_or_insert(p));
                deferred.advanced |= advanced;
                return Ok(
                    (state == TransportState::Playing && (verified_uri || advanced))
                        || (terminal && deferred.advanced),
                );
            }
            if hold.resuming() {
                if terminal {
                    self.rebuild(out, "receiver_stopped").await?;
                    return Ok(true);
                }
                // PAUSED alone can be the stale answer of a receiver which
                // ignored Play. Only a new PLAYING -> PAUSED is another pause.
                if state == TransportState::Paused && hold.playing {
                    self.pause(out, true, measured).await?;
                } else if state == TransportState::Playing {
                    hold.playing = true;
                }
                return Ok(false);
            }
            if terminal {
                self.rebuild(out, "receiver_exit").await?;
                return Ok(false);
            }
            if state == TransportState::Paused
                && let Some(lost) = hold.reader_lost
            {
                if !self.attached(out.generation) {
                    // A new PAUSED observation distinguishes idle read timeout
                    // from exiting the receiver. Don't count poll latency.
                    if !hold.keepalive() && lost.saturating_duration_since(hold.since) >= IDLE_CLOSE
                    {
                        hold.learned = Support::TryKeepalive;
                        self.learn(out.generation, Support::TryKeepalive);
                    }
                    self.rebuild(out, "reader_closed").await?;
                }
                return Ok(false);
            }
        }
        if state == TransportState::Paused && !out.paused && out.live.is_some() {
            self.pause(out, true, measured).await?;
        } else if state == TransportState::Playing && out.paused {
            return Ok(!self.play(out, true).await?);
        }
        Ok(false)
    }

    pub(super) async fn tick(&self, out: &mut Output) -> Result<bool, ApiError> {
        let Some(hold) = &mut out.hold else {
            return Ok(false);
        };
        if hold.deferred.is_some() {
            return Ok(false);
        }
        let activity = self.endpoint.reader_activity(out.generation);
        // A listener lost while sampling is a Host fault, not pause learning.
        if self.endpoint.is_closed() {
            return Ok(false);
        }
        let resume = hold.resumed.is_some();
        let reason = if !resume && hold.since.elapsed() >= HOLD_LIMIT {
            "pause_limit"
        } else if !activity.is_some_and(|r| r.attached) {
            // Give the monitor one poll to distinguish Back/Stop. On a
            // transport timeout release the stream without learning anything.
            if !resume
                && hold.reader_lost.get_or_insert_with(Instant::now).elapsed() < MONITOR_TIMEOUT
            {
                return Ok(false);
            }
            "reader_closed"
        } else if let Some(at) = hold.resumed {
            let progressed = activity.and_then(|r| r.written).is_some_and(|t| t > at)
                && hold
                    .reliable_position
                    .is_none_or(|old| out.last_position.is_some_and(|p| p > old));
            if hold.playing && progressed {
                let mut facts = hold.facts(None);
                facts.learned = if hold.keepalive() {
                    Support::Keepalive
                } else {
                    Support::InPlace
                };
                self.learn(out.generation, facts.learned);
                self.trace.live_pause(out.id, facts);
                out.hold = None;
                return Ok(false);
            }
            if at.elapsed() < PLAY_LIMIT {
                return Ok(false);
            }
            "no_progress"
        } else {
            hold.reader_lost = None;
            return Ok(false);
        };
        self.rebuild(out, reason).await?;
        Ok(resume)
    }
}
