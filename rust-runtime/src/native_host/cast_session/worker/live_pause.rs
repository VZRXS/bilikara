//! Only pure live outputs use this state. A retained generation keeps its
//! original HTTP address, producer and timestamps until resume or fallback.
use super::*;
use crate::app_state::cast::LivePause as Support;

const HOLD_LIMIT: Duration = Duration::from_secs(120);
const PLAY_LIMIT: Duration = Duration::from_secs(6);
const IDLE_CLOSE: Duration = Duration::from_secs(8);

pub(super) struct Hold {
    since: Instant,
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
        let remaining = self.resumed.map_or_else(
            || HOLD_LIMIT.saturating_sub(self.since.elapsed()),
            |at| PLAY_LIMIT.saturating_sub(at.elapsed()),
        );
        remaining.min(MONITOR_TIMEOUT)
    }

    fn keepalive(&self) -> bool {
        matches!(self.learned, Support::TryKeepalive | Support::Keepalive)
    }

    fn facts(&self, fallback: Option<&'static str>) -> diagnostics::LivePauseFacts {
        diagnostics::LivePauseFacts {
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

pub(super) struct Session<'a> {
    pub id: u64,
    pub connection: u64,
    pub client: &'a ControlClient,
    pub endpoint: &'a CastEndpoint,
    pub trace: &'a SessionTrace,
    pub cancel: &'a CancellationToken,
    pub renderer: &'a Renderer,
}

impl Session<'_> {
    fn learn(&self, out: &Output, support: Support) {
        let _ = with_app(|app| {
            let state = &app.native().cast;
            if state.operation != self.id
                || state.generation != out.generation
                || state.room_held()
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

    fn attached(&self, out: &Output) -> bool {
        self.endpoint
            .reader_activity(out.generation)
            .is_some_and(|r| r.attached)
    }

    async fn confirm(&self, output: u64) -> Result<(), &'static str> {
        let pause = soap(self.client.pause(self.cancel)).await;
        self.trace
            .record_operation(Some(self.connection), Some(output), &pause);
        if let Err(e) = pause.result {
            return Err(if e.upnp_code == Some(701) {
                "soap_701"
            } else {
                "pause_failed"
            });
        }
        tokio::time::timeout(MONITOR_TIMEOUT, async {
            loop {
                let op = self.client.get_transport_info(self.cancel).await;
                self.trace
                    .record_operation(Some(self.connection), Some(output), &op);
                if matches!(op.result, Ok(TransportState::Paused)) {
                    return Ok(());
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

    pub(super) async fn pause(&self, out: &mut Output, remote: bool) -> Result<(), ApiError> {
        let key = renderer_key(self.renderer);
        let (position, settings, learned) = with_app(|app| {
            let learned = app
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
                .unwrap_or_default();
            Ok((
                app.native().cast.position,
                media::Baked::current(app, &out.item),
                learned,
            ))
        })?;
        let mut hold = Hold {
            since: Instant::now(),
            position,
            settings,
            learned,
            resumed: None,
            playing: false,
            reliable_position: out.last_position.filter(|_| out.consumption.clock_advanced),
        };
        let keep = hold.keepalive();
        let result = if learned == Support::Rebuild {
            Err("learned")
        } else if remote {
            Ok(())
        } else {
            self.confirm(out.id).await
        };
        if self.cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        if result.is_ok() {
            hold.since = Instant::now();
        }
        out.hold = Some(hold);
        if let Err(reason) = result {
            return self.rebuild(out, reason).await;
        }
        if !self.attached(out) {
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
        let settings = with_app(|app| Ok(media::Baked::current(app, &out.item)))?;
        let reason = if hold.settings != settings {
            Some("settings_changed")
        } else if hold.since.elapsed() >= HOLD_LIMIT {
            Some("pause_limit")
        } else if !self.attached(out) {
            Some("reader_closed")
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
        hold.playing = remote;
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
        let learn = match reason {
            "settings_changed" | "pause_limit" | "seek" | "learned" => None,
            // A late close while silent suggests a receiver read timeout.
            // Try null packets once. An immediate close or failed trial
            // means we should rebuild rather than repeat the experiment.
            "reader_closed"
                if hold.resumed.is_none()
                    && !hold.keepalive()
                    && hold.since.elapsed() >= IDLE_CLOSE =>
            {
                Some(Support::TryKeepalive)
            }
            _ => Some(Support::Rebuild),
        };
        if let Some(value) = learn {
            hold.learned = value;
            self.learn(out, value);
        }
        self.trace.live_pause(out.id, hold.facts(Some(reason)));
        let _ = record(
            self.trace,
            self.connection,
            Some(out.id),
            soap(self.client.stop(self.cancel)).await,
        );
        if let Some(live) = out.live.take() {
            live.stop().await;
        }
        self.endpoint.clear_generation();
        out.paused = true;
        out.clock_running = false;
        out.intentional_stop = true;
        out.start = hold.position;
        out.end_progress = EndProgress::default();
        out.consumption.reset();
        update(self.id, |s| {
            s.paused = true;
            s.position = hold.position;
            s.receiver_state = Some("paused");
        });
        Ok(())
    }

    pub(super) async fn tick(&self, out: &mut Output) -> Result<bool, ApiError> {
        let Some(hold) = &out.hold else {
            return Ok(false);
        };
        let activity = self.endpoint.reader_activity(out.generation);
        let resume = hold.resumed.is_some();
        let reason = if !activity.is_some_and(|r| r.attached) {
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
                self.learn(out, facts.learned);
                self.trace.live_pause(out.id, facts);
                out.hold = None;
                return Ok(false);
            }
            if at.elapsed() < PLAY_LIMIT {
                return Ok(false);
            }
            "no_progress"
        } else if hold.since.elapsed() >= HOLD_LIMIT {
            "pause_limit"
        } else {
            return Ok(false);
        };
        self.rebuild(out, reason).await?;
        Ok(resume)
    }
}
