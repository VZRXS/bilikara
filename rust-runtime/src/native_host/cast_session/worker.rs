// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::cast::session_ends;
use crate::app_state::{AppStateRequest, PlaylistItem, native_session::state_time};
use crate::dlna::{
    ErrorCode, Operation, REACH_LIMIT, Reach,
    cast_http::{
        CastEndpoint, EndpointError, HttpStage, HttpStageResult, LiveConsumptionFacts,
        ReaderActivity, ServerIdentity, TsMime,
    },
    control::{
        CapabilityQuery, ControlClient, DeliveryPolicy, MonitorDecision, MonitorSample,
        StartRequest, TransportMonitor,
    },
    diagnostics::{
        self, EndCheck, EndDurationSource, EndGrace, EndMechanism, EndedBy, EnteredBy,
        HandbackSource, OutputConfig, TraceReplacement, TransportPoll,
    },
    discovery,
    dlna_policy::{FileMetadata, PolicyError, TrackRelation, TransportState},
    purek, reach,
};
use crate::experimental_libav::cast_mux::CastSession;
use crate::native_host::network_diagnostics;
use show_control::{Opening, Running};
use std::time::Instant;

// Allow slow receivers (including two 2.5s replies in one poll). Commands can
// interrupt either RPC; responsiveness must not depend on a short RPC timeout.
const MONITOR_TIMEOUT: Duration = Duration::from_secs(4);
const POSITION_RETRY: Duration = Duration::from_secs(8);
const RECEIVER_SILENCE: Duration = Duration::from_secs(8);
const RECOVERY_WINDOW: Duration = Duration::from_secs(4);

fn observed_poll(
    output: u64,
    sample: &MonitorSample,
    seen_playing: bool,
    intentional_stop: bool,
) -> TransportPoll {
    let timeout =
        sample.operation.is_none() && sample.decision == MonitorDecision::TransientFailure;
    let mut poll = transport_read(
        output,
        sample.state,
        sample.operation.as_ref(),
        timeout,
        seen_playing,
        intentional_stop,
    );
    poll.decision = match sample.decision {
        MonitorDecision::Observed => "observed",
        MonitorDecision::ProtocolFailure => "protocol_failure",
        MonitorDecision::TransientFailure => "transient_failure",
        MonitorDecision::Disabled => "disabled",
        MonitorDecision::Disconnected => "disconnected",
        MonitorDecision::Cancelled => "cancelled",
    };
    poll
}

fn transport_read(
    output: u64,
    state: Option<TransportState>,
    op: Option<&Operation<TransportState>>,
    timed_out: bool,
    seen_playing: bool,
    intentional_stop: bool,
) -> TransportPoll {
    TransportPoll {
        output,
        decision: "direct_read",
        receiver_duration_s: None,
        host_duration_s: None,
        end_duration_source: None,
        receiver_position_s: None,
        state: state.map(transport_label),
        transport_error: op
            .and_then(|op| op.result.as_ref().err().map(|e| e.code.as_str()))
            .or_else(|| timed_out.then_some("timeout")),
        position_error: None,
        duration_error: None,
        position_advanced: None,
        file_reopen: None,
        asked_again: false,
        track: None,
        position_duration_ratio: None,
        seen_playing: seen_playing || state == Some(TransportState::Playing),
        intentional_stop,
        elapsed_ms: 0,
    }
}

fn transport_label(state: TransportState) -> &'static str {
    match state {
        TransportState::Playing => "playing",
        TransportState::Paused => "paused",
        TransportState::Stopped => "stopped",
        TransportState::NoMedia => "no_media",
        TransportState::Transitioning => "transitioning",
        TransportState::Unknown => "unknown",
    }
}

/// A moment, and the time since then in which the monitor could ask. A commit
/// holds the state until the disk has it. While the monitor waits for that, a
/// question on its way runs out of time and no other is asked: a receiver that
/// says nothing then is not silent.
#[derive(Clone, Copy)]
struct Since {
    at: Instant,
    state: Duration,
}
impl Since {
    fn now() -> Self {
        Self::at(Instant::now())
    }
    fn at(at: Instant) -> Self {
        let state = state_time();
        Self { at, state }
    }
    fn later(self, by: Duration) -> Self {
        let at = self.at + by;
        Self { at, ..self }
    }
    fn elapsed(self) -> Duration {
        let state = state_time().saturating_sub(self.state);
        self.at.elapsed().saturating_sub(state)
    }
}
fn receiver_silent(silence: Duration, failures: u8) -> bool {
    failures > 0 && silence >= RECEIVER_SILENCE
}

fn clock_after_observation(running: bool, state: TransportState) -> bool {
    match state {
        TransportState::Playing => true,
        TransportState::Unknown => running, // Disabled monitor: retain the last known state.
        TransportState::Paused
        | TransportState::Stopped
        | TransportState::NoMedia
        | TransportState::Transitioning => false,
    }
}

fn update<T>(operation: u64, action: impl FnOnce(&mut State) -> T) -> Option<T> {
    with_app(|app| {
        if app.native().cast.operation != operation || app.native().cast.handoff.retiring() {
            return Ok(None);
        }
        let result = action(&mut app.native().cast);
        app.native().cast.observation_sequence =
            app.native().cast.observation_sequence.saturating_add(1);
        app.native().revision += 1;
        Ok(Some(result))
    })
    .ok()
    .flatten()
}

fn take_room_probe(operation: u64) -> Result<bool, ApiError> {
    with_app(|app| {
        let state = &mut app.native().cast;
        if state.operation != operation
            || state.cancel.is_cancelled()
            || !matches!(state.control, Some(Control::Probe))
        {
            return Ok(false);
        }
        state.control = None;
        state.capability_probe_running = true;
        Ok(true)
    })
}

pub(super) fn platform() -> diagnostics::Platform {
    if cfg!(windows) {
        diagnostics::Platform::Windows
    } else if cfg!(target_os = "macos") {
        diagnostics::Platform::Macos
    } else if cfg!(target_os = "android") {
        diagnostics::Platform::Android
    } else if cfg!(target_os = "ios") {
        diagnostics::Platform::Ios
    } else {
        diagnostics::Platform::Linux
    }
}
fn error(code: &str) -> ApiError {
    ApiError::new(409, code, code)
}
fn record<T>(
    trace: &SessionTrace,
    connection: u64,
    output: Option<u64>,
    operation: Operation<T>,
) -> Result<T, ApiError> {
    trace.record_operation(Some(connection), output, &operation);
    operation.result.map_err(|e| error(e.code.as_str()))
}

/// The threads for work that blocks: the mux or the generator of an output, and
/// every read of a file that a receiver asks for. A call that never comes back
/// from a driver keeps its thread (`Show::stop`), so few of them would leave the
/// next output without one, on whatever receiver.
const BLOCKING: usize = 16;
/// How long the end of a session waits for such a call.
pub(super) const ABANDONED: Duration = Duration::from_secs(5);

pub(super) fn session_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(BLOCKING)
        .enable_all()
        .build()
}

pub(super) fn run(context: Arc<HostContext>) {
    run_with_probe(context, &DeliverySupport::probe);
}

pub(super) fn run_with_probe(
    context: Arc<HostContext>,
    probe_delivery: &dyn Fn() -> Option<DeliverySupport>,
) {
    let Ok(runtime) = session_runtime() else {
        let operation = with_app(|app| {
            app.native().cast.worker_started = false;
            app.native().cast.pending = None;
            app.native().revision += 1;
            Ok(app.native().cast.operation)
        });
        if let Ok(operation) = operation {
            restore(operation, Some("cast_worker_unavailable".into()));
        }
        return;
    };
    runtime.block_on(async {
        while !context.stop.load(Ordering::Acquire) {
            let (probe, pending, trial) = with_app(|app| {
                let trial = network_retry::due(app, context.network.lifecycle.returned());
                let s = &mut app.native().cast;
                if s.self_test_handoff_active || s.self_test.running {
                    return Ok((false, None, None));
                }
                if s.delivery_probe_requested {
                    // Leave the pending operation cancellable while loading.
                    return Ok((true, None, None));
                }
                Ok((false, s.pending.take().map(|r| {
                    s.mux_stop = Arc::new(AtomicBool::new(false));
                    let cancel = if s.reconnect.is_some() { s.cancel.child_token() } else { s.cancel.clone() };
                    (s.operation, r, cancel, s.mux_stop.clone(), s.reconnect.clone())
                }), trial))
            })
            .unwrap_or_default();
            if probe {
                // Only this single session worker loads the flags, outside
                // AppState. A failed attempt still refreshes offline rows.
                let support = probe_delivery().unwrap_or(DeliverySupport {
                    probe_failed: true,
                    ..Default::default()
                });
                let _ = with_app(|app| {
                    if !context.stop.load(Ordering::Acquire) {
                        let session = app.native();
                        session.cast.delivery_support = Some(support);
                        session.cast.delivery_probe_requested = false;
                        session.revision += 1;
                    }
                    Ok(())
                });
                continue;
            }
            let Some((id, request, cancel, stop, retry)) = pending else {
                match trial {
                    Some(trial) => network_retry::attempt(&context, trial).await,
                    None => tokio::time::sleep(Duration::from_millis(30)).await,
                }
                continue;
            };
            let watching = context.clone();
            let watch_cancel = cancel.clone();
            let watch_stop = stop.clone();
            let mut retry_deadline = retry.as_ref().map(|r| r.deadline);
            let watch = tokio::spawn(async move {
                let mut check_program = Instant::now();
                while !watch_cancel.is_cancelled() && !watching.stop.load(Ordering::Acquire) {
                    let now = Instant::now();
                    if let Some(deadline) = retry_deadline && (now >= check_program || now >= deadline) {
                        let current = with_app(|app| {
                            Ok(app.native().cast.reconnect.clone().map(|r| reconnect_current(app, &r)))
                        });
                        match current {
                            Ok(None) => retry_deadline = None, // Output has taken over.
                            Ok(Some(true)) if now < deadline => {},
                            _ => break,
                        }
                        check_program = now + Duration::from_millis(250);
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                watch_cancel.cancel();
                watch_stop.store(true, Ordering::Release);
            });
            match request {
                Request::Reconnect => {
                    if let Some(retry) = retry {
                        let result = tokio::select! {
                            biased;
                            _ = cancel.cancelled() => Err(error("cancelled")),
                            _ = tokio::time::sleep(Duration::from_secs(RECONNECT_BACKOFF[retry.attempt - 1])) =>
                                prepare_reconnect(id, &retry, None),
                        };
                        if let Err(e) = result {
                            restore(id, Some(e.code));
                        }
                    }
                }
                Request::WaitNetwork => {
                    if let Some(retry) = retry && let Err(e) = wait_network(&context, id, &retry, &cancel).await {
                        restore(id, Some(e.code));
                    }
                }
                Request::Disconnect => {
                    let _ = with_app(|app| {
                        let cast = &app.native().cast;
                        if cast.operation == id && let Some(trace) = &cast.trace {
                            trace.archive_cancelled();
                        }
                        Ok(())
                    });
                    restore(id, None);
                }
                Request::Discover(location) => discover(&context, id, location, &cancel).await,
                Request::Connect {
                    output,
                    renderer,
                    qr,
                    confirmed,
                    location,
                    assisted,
                } => {
                    let connection = connect(
                        ConnectContext {
                            context: &context,
                            id,
                            assisted: assisted.as_ref(),
                            cancel: &cancel,
                            stop: &stop,
                        },
                        renderer.map(|r| *r),
                        qr,
                        confirmed,
                        location,
                    );
                    tokio::pin!(connection);
                    let mut resource_tick = tokio::time::interval(Duration::from_millis(250));
                    resource_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    let mut retained = true;
                    let mut resource_failure = None;
                    let result = loop {
                        tokio::select! {
                            result = &mut connection => break result,
                            _ = resource_tick.tick(), if resource_failure.is_none() => {
                                let next = with_app(|app| {
                                    let cast = &app.native().cast;
                                    Ok((cast.operation == id && cast.platform_output_id == Some(output.id()))
                                        .then_some(!(cast.owns_playback && cast.output_enabled && !cast.paused)))
                                }).ok().flatten();
                                if let Some(next) = next.filter(|next| *next != retained) {
                                    if let Err(error) = output.set_paused(next) {
                                        resource_failure = Some(ApiError::new(409, error.code(), error.code()));
                                        cancel.cancel();
                                    }
                                    retained = next;
                                }
                            }
                        }
                    };
                    let result = resource_failure.map_or(result, Err);
                    if let Some(grant) = &assisted {
                        let _ = with_app(|app| {
                            if super::super::purek::assistance::check_current(
                                app,
                                &grant.remote,
                                (&grant.request, &grant.epoch),
                            )
                            .is_ok()
                            {
                                super::super::purek::assistance::checked(
                                    app,
                                    &grant.remote,
                                    false,
                                    result.as_ref().err().map(|e| {
                                        if e.code == purek::PureKErrorCode::AuthorizationRequired.as_str() {
                                            projection::public_error(&e.code).into()
                                        } else {
                                            e.code.clone()
                                        }
                                    }),
                                );
                            }
                            super::super::purek::assistance::release_io(
                                app,
                                grant.generation,
                                &grant.epoch,
                            );
                            Ok(())
                        });
                    }
                    restore_with_output(id, result.err().map(|e| e.code), Some(output));
                }
            }
            cancel.cancel();
            stop.store(true, Ordering::Release);
            let _ = watch.await;
        }
        // Host shutdown can win before the worker takes an admitted request.
        // Drop its foreground lease even though AppState outlives NativeHost.
        if let Ok(id) = with_app(|app| {
            let state = &mut app.native().cast;
            state.late_get_cancel.cancel();
            state.pending = None;
            state.reconnect = None;
            state.held_output = None;
            state.worker_started = false;
            Ok(state.operation)
        }) {
            restore(id, None);
        }
    });
    runtime.shutdown_timeout(ABANDONED);
}

async fn discover(
    context: &HostContext,
    id: u64,
    location: Option<String>,
    cancel: &CancellationToken,
) {
    if let Ok(trace) = SessionTrace::new(
        platform(),
        diagnostics::TargetKind::Generic,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
    ) {
        let trace = Arc::new(trace);
        let connection = trace.begin_connection();
        install_trace(id, &trace, TraceReplacement::Discovery);
        let result = if let Some(location) = location {
            record(
                &trace,
                connection,
                None,
                load_renderer(&location, Some(REACH_LIMIT), cancel).await,
            )
            .map(|r| {
                let _ = with_app(|app| {
                    if app.native().cast.operation == id && !cancel.is_cancelled() {
                        live_pause::reset_device(app, &r);
                    }
                    Ok(())
                });
                vec![r]
            })
        } else {
            let result = discovery::discover(cancel, |event| {
                trace.discovery(connection, &event);
                match event {
                    discovery::DiscoveryUpdate::Renderers(renderers) => {
                        update(id, |s| {
                            renderers.iter().for_each(|r| s.meet(r));
                            s.renderers = renderers;
                        });
                    }
                    discovery::DiscoveryUpdate::AuthorizationRequired(gated) => {
                        update(id, |s| s.authorization_required = gated);
                    }
                    _ => {}
                }
            })
            .await;
            result.result.map_err(|e| error(e.code.as_str()))
        };
        let facts = crate::cast_platform::network_facts();
        let empty = result.as_ref().is_ok_and(|r| r.is_empty());
        let outcome = update(id, |s| {
            s.network_facts = facts;
            let outcome = wifi_search::outcome(
                cancel.is_cancelled(),
                result.is_ok(),
                !empty,
                !s.authorization_required.is_empty(),
            );
            if let Ok(r) = result {
                r.iter().for_each(|r| s.meet(r));
                s.renderers = r;
            } else if let Err(e) = result {
                s.error_code = Some(e.code);
            }
            s.discovery_outcome = Some(outcome);
            s.update_discovery_hint(None);
            outcome
        });
        if outcome == Some("empty") && !cancel.is_cancelled() {
            wifi_search::on_empty(context, id, cancel, &trace, connection).await;
        }
        let _ = with_app(|app| {
            let session = app.native();
            if session.cast.operation == id {
                session.cast.phase = Phase::Idle;
                session
                    .cast
                    .update_discovery_hint(session.network.wifi.ap_count());
                session.revision += 1;
            }
            Ok(())
        });
        trace.finish(cancel.is_cancelled());
    } else {
        update(id, |s| {
            s.phase = Phase::Idle;
            s.discovery_outcome = Some("failed");
            s.update_discovery_hint(None);
        });
    }
}

fn reconnect_current(app: &mut crate::app_state::AppState, r: &Reconnect) -> bool {
    app.is_current_program(r.generation)
        && app.native().cast.room_generation == r.room_generation
        && !app.native().local_output.controller.owns_playback
        && !app.native().cast.self_test.running
}

/// What the running attempt last read of its receiver, if anything. One that
/// opens the song is slow, and one that plays or pauses it is not stopped
/// either: they are waited for, also when the time for all retries is over in
/// the middle of this one.
pub(super) fn attempt_saw(id: u64, last: Option<TransportState>) {
    let Some(last) = last else { return };
    let _ = with_app(|app| {
        let state = &mut app.native().cast;
        if state.operation == id
            && let Some(retry) = &mut state.reconnect
        {
            retry.alive = !matches!(last, TransportState::Stopped | TransportState::NoMedia);
        }
        Ok(())
    });
}

// A late GET for the same URI proves delivery, even across a retransmission.
// A receiver that can report transport must also leave STOPPED before we
// retire the recovery budget. An unsupported monitor keeps its normal fallback.
async fn confirm_reconnected_transport(
    id: u64,
    client: &ControlClient,
    trace: &SessionTrace,
    connection: u64,
    output: u64,
    cancel: &CancellationToken,
) -> Result<Option<Instant>, ApiError> {
    if !with_app(|app| {
        Ok(app.native().cast.operation == id && app.native().cast.reconnect.is_some())
    })? {
        return Ok(None);
    }
    let mut last = None;
    let mut pending = None;
    let observe = async {
        loop {
            let started = Instant::now();
            pending = Some(started);
            let op = client.get_transport_info(cancel).await;
            let at = Instant::now();
            pending = None;
            let mut poll = transport_read(
                output,
                op.result.as_ref().ok().copied(),
                Some(&op),
                false,
                false,
                false,
            );
            poll.elapsed_ms = started.elapsed().as_millis() as u64;
            trace.transport_poll(poll);
            trace.record_operation(Some(connection), Some(output), &op);
            last = op.result.as_ref().ok().copied().or(last);
            match op.result {
                Ok(
                    TransportState::Stopped
                    | TransportState::NoMedia
                    | TransportState::Transitioning,
                ) => {}
                Err(e) if e.is_network() => return Err(error("cast_receiver_unreachable")),
                Err(e) if e.is_cancelled() => return Err(error("cancelled")),
                Ok(TransportState::Playing) => return Ok(Some(at)),
                _ => return Ok(None),
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    let observed = tokio::select! {
        biased;
        _ = cancel.cancelled() => Ok(Err(error("cancelled"))),
        result = tokio::time::timeout(RECOVERY_WINDOW, observe) => result,
    };
    attempt_saw(id, last);
    observed.unwrap_or_else(|_| {
        if let Some(started) = pending {
            let mut poll = transport_read(output, None, None, true, false, false);
            poll.elapsed_ms = started.elapsed().as_millis() as u64;
            trace.transport_poll(poll);
        }
        trace.end_mechanism(if last.is_some() {
            EndMechanism::TransportStopped
        } else {
            EndMechanism::ReceiverSilent
        });
        Err(error(if last.is_some() {
            "cast_transport_stopped"
        } else {
            "cast_receiver_unreachable"
        }))
    })
}

fn confirm_takeover(
    app: &mut crate::app_state::AppState,
    id: u64,
    cancel: &CancellationToken,
) -> Result<(), ApiError> {
    if app.native().cast.operation != id || cancel.is_cancelled() {
        return Err(error("cancelled"));
    }
    let (retiring, restarting, program) = {
        let current = &app.native().cast;
        (
            current.handoff.retiring(),
            current.handoff.restarting,
            current.playback_generation,
        )
    };
    if restarting && !app.is_current_program(program) {
        return Err(error("stale_player"));
    }
    if retiring {
        return Err(error("cast_yielded"));
    }
    if let Some(retry) = app.native().cast.reconnect.clone() {
        if !reconnect_current(app, &retry) {
            return Err(error("cast_reconnect_superseded"));
        }
        app.native_clear_output_controls();
    }
    Ok(())
}

// Use the saved intent, not a possibly transient local observation during
// backoff. Admit the connection under the normal takeover fences without
// starting an output (which would reopen the receiver before we can Pause).
fn admit_paused_connection(
    app: &mut crate::app_state::AppState,
    id: u64,
    cancel: &CancellationToken,
    entry: EnteredBy,
    input: &crate::app_state::native_session::CurrentProgram,
) -> Result<bool, ApiError> {
    let s = &app.native().cast;
    let paused = match entry {
        EnteredBy::Reconnect => s.reconnect.as_ref().is_some_and(|retry| retry.was_paused),
        // Manual Connect saved the local intent before taking ownership.
        EnteredBy::Initial => {
            s.paused
                && s.owns_playback
                && s.playback_generation == input.playback_generation
                && !s.self_test_handoff_active
                && !s.handoff.restarting
        }
        _ => false,
    };
    if !paused {
        return Ok(false);
    }
    confirm_takeover(app, id, cancel)?;
    let s = &mut app.native().cast;
    s.reconnect = None;
    s.resume = None;
    s.clear_published_resume();
    if matches!(entry, EnteredBy::Initial) {
        s.duration = input.current_item.as_ref().map_or(0.0, item_duration);
    }
    hold_without_output(app);
    Ok(true)
}

fn hold_without_output(app: &mut crate::app_state::AppState) {
    let s = &mut app.native().cast;
    s.phase = Phase::Active;
    s.owns_playback = true;
    s.paused = true;
    s.control_busy = s.control.is_some();
    s.error_code = None;
    s.observation_sequence = s.observation_sequence.saturating_add(1);
    app.native().revision += 1;
}

async fn wait_for_retry(
    wait: &WaitNetwork,
    deadline: Instant,
    mut changes: tokio::sync::watch::Receiver<network::NetworkChange>,
    cancel: &CancellationToken,
) -> Result<(), ApiError> {
    let mut next_poll = wait.last_attempt + Duration::from_secs(30);
    loop {
        let change = *changes.borrow_and_update();
        let now = Instant::now();
        if now >= deadline {
            return Err(error("cast_network_wait_expired"));
        }
        if change.generation != wait.network_generation
            && (wait.attempts == 0
                || change.last_reason == network::RefreshReason::Manual
                || now >= wait.last_attempt + Duration::from_secs(10))
        {
            break;
        }
        if now >= next_poll {
            if change.lan_available {
                break;
            }
            next_poll = now + Duration::from_secs(30);
        }
        let mut wake_at = deadline.min(next_poll);
        if change.generation != wait.network_generation {
            wake_at = wake_at.min(wait.last_attempt + Duration::from_secs(10));
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(error("cancelled")),
            _ = wait.wake.notified() => break,
            event = changes.changed() => if event.is_err() { return Err(error("stopped")); },
            _ = tokio::time::sleep_until(wake_at.into()) => {}
        }
    }
    Ok(())
}

async fn wait_network(
    context: &HostContext,
    id: u64,
    retry: &Reconnect,
    cancel: &CancellationToken,
) -> Result<(), ApiError> {
    let wait = retry
        .wait
        .as_ref()
        .ok_or_else(|| error("cast_not_waiting"))?;
    // The App is on the screen again: whoever comes back does not wait for the next look.
    tokio::select! {
        biased;
        waited = wait_for_retry(wait, retry.deadline, context.subscribe_network(), cancel) => waited?,
        () = context.network.lifecycle.returns() => {}
    }
    let generic = with_app(|app| {
        let generation = app.native().network.generation();
        let state = &mut app.native().cast;
        if state.operation != id || cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        let wait = state
            .reconnect
            .as_mut()
            .and_then(|r| r.wait.as_mut())
            .ok_or_else(|| error("cast_not_waiting"))?;
        wait.attempts += 1;
        wait.last_attempt = Instant::now();
        wait.network_generation = generation;
        state.phase = Phase::Recovering;
        let generic = state
            .room
            .as_ref()
            .is_some_and(|r| r.authorization.is_none());
        app.native().revision += 1;
        Ok(generic)
    })?;
    // The hash used by preference_key is a stable canonical UDN. A gated Pure K
    // room must go through its original credential and address revalidation.
    let renderer = if generic {
        discovery::discover_for(Duration::from_secs(10), cancel, |_| {})
            .await
            .result
            .ok()
            .and_then(|devices| rediscovered_receiver(devices, &retry.device))
    } else {
        None
    };
    if cancel.is_cancelled() {
        return Err(error("cancelled"));
    }
    prepare_reconnect(id, retry, renderer)
}

#[cfg(test)]
#[tokio::test]
async fn waiting_wakes_on_network_manual_or_online_poll_and_keeps_the_original_deadline() {
    use network::{NetworkChange, RefreshReason};
    let now = Instant::now();
    let (tx, rx) = tokio::sync::watch::channel(NetworkChange::default());
    let mut wait = WaitNetwork {
        wake: Arc::default(),
        attempts: 1,
        last_attempt: now - Duration::from_secs(31),
        network_generation: 0,
        route_lan_available: None,
    };
    let stop = CancellationToken::new();
    let deadline = now + WAIT_NETWORK_LIMIT;
    let tick = Duration::from_millis(10);
    assert!(
        tokio::time::timeout(tick, wait_for_retry(&wait, deadline, rx.clone(), &stop))
            .await
            .is_err()
    );
    tx.send_modify(|s| s.lan_available = true);
    wait_for_retry(&wait, deadline, rx.clone(), &stop)
        .await
        .unwrap();
    wait.last_attempt = now;
    tx.send_modify(|s| {
        s.generation += 1;
        s.last_reason = RefreshReason::WindowsNotify;
    });
    assert!(
        tokio::time::timeout(tick, wait_for_retry(&wait, deadline, rx.clone(), &stop))
            .await
            .is_err()
    );
    wait.wake.notify_one();
    wait_for_retry(&wait, deadline, rx.clone(), &stop)
        .await
        .unwrap();
    wait.attempts = 0;
    wait_for_retry(&wait, deadline, rx.clone(), &stop)
        .await
        .unwrap();
    wait.attempts = 1;
    tx.send_modify(|s| s.last_reason = RefreshReason::Manual);
    wait_for_retry(&wait, deadline, rx.clone(), &stop)
        .await
        .unwrap();
    assert_eq!(
        wait_for_retry(&wait, now, rx, &stop)
            .await
            .unwrap_err()
            .code,
        "cast_network_wait_expired"
    );
}

pub(super) fn prepare_reconnect(
    id: u64,
    retry: &Reconnect,
    renderer: Option<Renderer>,
) -> Result<(), ApiError> {
    with_app(|app| {
        let current = reconnect_current(app, retry);
        let s = &mut app.native().cast;
        if s.operation != id || s.cancel.is_cancelled() || !current {
            return Err(error("cast_reconnect_superseded"));
        }
        let room = s
            .room
            .as_ref()
            .ok_or_else(|| error("cast_reconnect_superseded"))?;
        let qr = room
            .authorization
            .clone()
            .map(|room| PairingRoom::Prepared(Box::new(room)));
        let location = (qr.is_none() && renderer.is_none()).then(|| room.description.to_string());
        let output = match s.held_output.take() {
            Some(lease) => lease,
            None => crate::cast_platform::OutputLease::acquire_retained()
                .map_err(|e| error(e.code()))?,
        };
        s.platform_output_id = Some(output.id());
        s.output_enabled = true;
        s.position = retry.position;
        s.delivered = false;
        s.room_failure = None;
        s.room_error = None;
        s.room_busy = true;
        if let Some(r) = &mut s.reconnect {
            let context = &mut r.failure_context;
            context.connection_path = if r.wait.is_some() {
                session_ends::ConnectionPath::NetworkRetry
            } else {
                session_ends::ConnectionPath::AutoRetry
            };
            context.reconnect_count = context.reconnect_count.saturating_add(1);
        }
        s.pending = Some(Request::Connect {
            output,
            renderer: renderer.map(Box::new),
            qr,
            location,
            confirmed: s.address_confirmed,
            assisted: None,
        });
        app.native().revision += 1;
        Ok(())
    })
}

/// While a started file's Seek is checked, the receiver plays from the file
/// origin: the cast clock shows that origin, and the local handback point is
/// kept apart so a failed check or start still hands back where the user was.
pub(super) fn begin_seek_check(state: &mut State, origin: f64) {
    if state.handback_position.is_none() {
        state.handback_position = Some(state.position);
    }
    state.position = origin;
}

/// Consume the local position saved during a Seek check or on receiver loss.
pub(super) fn restore_handback(state: &mut State) {
    if let Some(position) = state.handback_position.take() {
        state.position = position;
    }
}

fn hand_back_local(app: &mut crate::app_state::AppState, id: u64) -> Result<(), ApiError> {
    let snap = app.current_program()?;
    let state = &mut app.native().cast;
    restore_handback(state);
    if state.playback_generation != snap.playback_generation {
        state.position = 0.0;
        state.paused = false;
    }
    state.resume = Some(
        json!({"playback_generation":snap.playback_generation,"item_id":snap.current_item.as_ref().map(|i|&i.id),"position":state.position,"is_paused":state.paused,"operation_id":id}),
    );
    projection::resume_local(app)
}

pub(super) fn restore(id: u64, failure: Option<String>) {
    restore_with_output(id, failure, None);
}
fn restore_with_output(
    id: u64,
    failure: Option<String>,
    output: Option<crate::cast_platform::OutputLease>,
) {
    let _ = with_app(|app| {
        let generation = app
            .current_program()
            .ok()
            .map(|input| input.playback_generation);
        let local_output_active = app.native().local_output.controller.owns_playback;
        let network_generation = app.native().network.generation();
        let lan_available = app.native().network.lan_available();
        let offline = network_generation != 0 && !lan_available;
        let app_version = app.native().installed_app_version();
        let state = &mut app.native().cast;
        if state.operation == id {
            restore_handback(state);
        }
        if state.operation == id {
            clear_file_delivery(state);
        }
        let replay = std::mem::take(&mut state.replay);
        let had_song = state.owns_playback;
        let mut hand_back = had_song || state.resume.is_some();
        let mut failure = failure;
        // A restart-surviving summary for the diagnostics export (session_ends).
        let mut persisted: Option<(session_ends::Event, String)> = None;
        if state.operation == id
            && output.is_some()
            && let (Some(trace), Some(code)) = (&state.trace, &failure)
        {
            trace.end_failure(code);
        }
        // Keep the frozen facts even when a non-transient refusal consumes
        // the retry below. The latest trace then describes only the refusal.
        let mut context = state
            .reconnect
            .as_ref()
            .map(|r| r.failure_context)
            .or(state.recent.at_failure)
            .unwrap_or_else(|| state.failure_context(Instant::now()));
        if state.operation == id && !state.cancel.is_cancelled() {
            let loss = failure
                .as_deref()
                .filter(|_| {
                    state.platform_stop_error.is_none()
                        && state.connected
                        && state.owns_playback
                        && state.output_enabled
                })
                .and_then(|code| {
                    session_ends::LossReason::classify(code).map(|reason| (code, reason))
                });
            let mut retry = state.reconnect.take();
            if let Some((cause, reason)) = loss
                && retry.is_none()
                && let Some(generation) = generation
                && state.playback_generation == generation
                && let Some(device) = state.selected.clone()
            {
                let id = state.next_recovery_id();
                context.first_loss = Some(session_ends::FirstLoss {
                    reason,
                    end_mechanism: state
                        .trace
                        .as_deref()
                        .and_then(SessionTrace::last_end_mechanism),
                });
                state.recent = Default::default();
                retry = Some(Reconnect {
                    failure_context: context,
                    id,
                    cause: cause.to_owned(),
                    generation,
                    device,
                    room_generation: state.room_generation,
                    position: state.position,
                    local_progress: None,
                    handback_position_observed: false,
                    was_paused: state.paused,
                    attempt: match replay {
                        Replay::Done(attempts) => attempts,
                        _ => 0,
                    },
                    replay,
                    stopped: false,
                    alive: false,
                    wait: None,
                    deadline: Instant::now() + Duration::from_secs(30),
                });
            }
            if let Some(mut r) = retry {
                if generation == Some(r.generation)
                    && state.room_generation == r.room_generation
                    && !local_output_active
                {
                    state.position = r.position;
                    state.paused = r.was_paused;
                    hand_back = true;
                    // A new authorization decision or local resource failure needs
                    // user action. Only transport failures are safe to retry.
                    // load_renderer found no eligible local source for the same
                    // device. The route policy still runs again on every attempt.
                    // Never retry an address, identity or authorization rejection.
                    let offline_route = failure.as_deref() == Some("route_not_local")
                        && state.selected.as_ref() == Some(&r.device)
                        && state
                            .room
                            .as_ref()
                            .is_some_and(|room| room.authorization.is_none())
                        && matches!(&state.room_failure, Some((_, "route")));
                    let transient = offline_route
                        || matches!(
                            failure.as_deref(),
                            Some(
                                "cast_receiver_unreachable"
                                    | "cast_receiver_stalled"
                                    | "cast_transport_stopped"
                                    | "connect"
                                    | "io"
                                    | "timeout"
                                    | "route_unavailable"
                                    | "http_status"
                                    | "cast_purek_resolve"
                                    | "cast_purek_route"
                                    | "cast_purek_description"
                                    | "cast_purek_http"
                            )
                        );
                    let now = Instant::now();
                    let timeout = now >= r.deadline;
                    let transient =
                        transient || (failure.as_deref() == Some("cancelled") && timeout);
                    // An attempt that the time limit cut off leaves the word to
                    // the one before it, unless its receiver was alive. The
                    // first loss is no attempt; one after an end that was
                    // played again is.
                    let alive = std::mem::take(&mut r.alive);
                    if r.attempt > 0 && (alive || failure.as_deref() != Some("cancelled")) {
                        r.stopped = failure.as_deref() == Some("cast_transport_stopped") && !alive;
                    }
                    if r.wait.is_some() && timeout {
                        failure = Some("cast_network_wait_expired".into());
                        persisted = Some((
                            session_ends::Event::WaitExpired,
                            "cast_network_wait_expired".into(),
                        ));
                        hand_back = false;
                    } else if transient
                        && r.wait.is_none()
                        && r.attempt < RECONNECT_BACKOFF.len()
                        && Instant::now() < r.deadline
                    {
                        r.attempt += 1;
                        failure = Some(r.cause.clone());
                        state.reconnect = Some(r);
                        state.pending = Some(Request::Reconnect);
                        state.cancel = CancellationToken::new();
                    } else if transient && r.wait.is_none() && r.stopped && !offline {
                        // The receiver answered to the last and stayed stopped:
                        // this is no network to wait for. The Host plays on; only
                        // a show takes the song before its receiver plays.
                        failure = Some("cast_transport_stopped".into());
                        hand_back = had_song;
                        if had_song {
                            state.position = r.local_progress.unwrap_or(r.position);
                            state.clear_published_resume();
                        }
                    } else if transient {
                        let lease = output
                            .or_else(|| state.held_output.take())
                            .map(Ok)
                            .unwrap_or_else(crate::cast_platform::OutputLease::acquire_retained);
                        match lease.and_then(|lease| {
                            lease.set_paused(true)?;
                            Ok(lease)
                        }) {
                            Ok(lease) => {
                                if r.wait.is_none() {
                                    persisted = Some((
                                        session_ends::Event::WaitingNetwork,
                                        r.cause.clone(),
                                    ));
                                    r.deadline = now + state.network_wait_limit();
                                    r.wait = Some(WaitNetwork {
                                        wake: Arc::default(),
                                        attempts: 0,
                                        last_attempt: now,
                                        network_generation,
                                        route_lan_available: None,
                                    });
                                }
                                if let Some(wait) = &mut r.wait {
                                    wait.route_lan_available =
                                        offline_route.then_some(lan_available);
                                }
                                state.held_output = Some(lease);
                                failure = Some(r.cause.clone());
                                state.reconnect = Some(r);
                                state.pending = Some(Request::WaitNetwork);
                                state.cancel = CancellationToken::new();
                                hand_back = false;
                            }
                            Err(e) => failure = Some(e.code().into()),
                        }
                    }
                } else {
                    // The local program or prepared room changed during backoff.
                    // Its own playback intent now wins over the saved position.
                    hand_back = false;
                    state.resume = None;
                    failure = None;
                }
            } else if loss.is_some() {
                state.paused = true;
                hand_back = generation == Some(state.playback_generation) && !local_output_active;
            }
        }
        if state.operation == id || matches!(state.pending, Some(Request::Disconnect)) {
            state.owns_playback = false;
            state.l1 = false;
            state.volume_host_gain = false;
            state
                .receiver_volume
                .reset_connection(state.reconnect.is_some());
            if state.reconnect.is_none() {
                state.held_output = None;
            }
            state.platform_output_id = state.held_output.as_ref().map(|lease| lease.id());
            state.connected = false;
            state.connection_id = None;
            state.room_busy = false;
            state.output_enabled = false;
            state.pipeline_running = false;
            // A worker that a Disconnect superseded was ended on purpose: what it
            // stopped with is no error of the output.
            let failure = failure.filter(|_| state.operation == id);
            state.error_code = state.platform_stop_error.map(str::to_owned).or(failure);
            state.phase = if state.held_output.is_some() {
                Phase::WaitingNetwork
            } else if matches!(
                state.error_code.as_deref(),
                Some(
                    "cast_receiver_unreachable"
                        | "cast_reconnect_exhausted"
                        | "cast_network_wait_expired"
                        | "cast_receiver_stalled"
                        | "cast_transport_stopped"
                )
            ) {
                Phase::Recovering
            } else {
                Phase::Idle
            };
            state.room_error = state.error_code.clone();
            state.output_failure = None;
            // A superseded worker drains before the queued disconnect. Keep
            // its platform failure until that final operation publishes it.
            if state.operation == id {
                state.platform_stop_error = None;
            }
            state.control_busy = false;
            state.capability_probe_running = false;
            state.receiver_state = None;
        }
        let ended = state.operation == id
            && state.reconnect.is_none()
            && state
                .error_code
                .as_deref()
                .is_some_and(|code| code != "cancelled" && code != "cast_network_wait_expired");
        if persisted.is_none() && ended {
            persisted = state
                .error_code
                .clone()
                .map(|code| (session_ends::Event::Ended, code));
        }
        // A recovery exit already handed back once for its Disconnect: that
        // operation and every older one drain without handing back again.
        let handed_back = state.local_handback.is_some_and(|owner| id <= owner);
        if state.local_handback == Some(id) {
            state.local_handback = None;
        }
        let record = persisted.map(|(event, reason)| {
            session_end_record(event, &reason, app_version, state.trace.as_deref(), context)
        });
        if let Some(record) = record {
            app.cast_record_session_end(record);
        }
        if hand_back && generation.is_some() && !handed_back {
            hand_back_local(app, id)?;
        }
        app.native().revision += 1;
        Ok(())
    });
}

/// The bounded, classified record of a session end that survives a restart:
/// the worker's own code and wall time plus the trace's latest archived stage
/// summaries, filtered through the session_ends allowlist.
/// A typed record from the trace's classified end facts. The reason must be a
/// classified name; any other code is recorded as `unknown`.
fn session_end_record(
    event: session_ends::Event,
    reason: &str,
    app_version: Option<String>,
    trace: Option<&SessionTrace>,
    context: session_ends::FailureContext,
) -> session_ends::Record {
    use crate::dlna::diagnostics::vocabulary as names;
    let end = trace.and_then(SessionTrace::last_end);
    let stages = end
        .as_ref()
        .map(|end| {
            let start = end.stages.len().saturating_sub(session_ends::MAX_STAGES);
            end.stages[start..]
                .iter()
                .filter_map(session_ends::StageRecord::from_facts)
                .collect()
        })
        .unwrap_or_default();
    session_ends::Record {
        context: Some(context),
        event,
        at_unix_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
        reason: names::reason(reason).unwrap_or("unknown").to_owned(),
        stage: end
            .as_ref()
            .and_then(|end| names::stage(end.stage))
            .map(str::to_owned),
        end_mechanism: end
            .as_ref()
            .and_then(|end| end.end_mechanism)
            .and_then(names::end_mechanism)
            .map(str::to_owned),
        app_version: session_ends::app_version(app_version),
        stages,
    }
}

struct ConnectContext<'a> {
    context: &'a Arc<HostContext>,
    id: u64,
    assisted: Option<&'a Assisted>,
    cancel: &'a CancellationToken,
    stop: &'a Arc<AtomicBool>,
}

/// The output that carried file settings ended: no pending rebuild, no
/// settings and no confirmation belong to the next output.
fn clear_file_delivery(state: &mut State) {
    state.file_regenerating = false;
    state.file_settings = None;
    state.file_applied = None;
}

// The receiver can still answer SOAP after the local route disappears.
// Re-admission resolves the route and binds a new listener; publishing a
// different song or falling back to a file on the old one cannot recover it.
fn check_endpoint(endpoint: &CastEndpoint, cancel: &CancellationToken) -> Result<(), ApiError> {
    if cancel.is_cancelled() {
        return Err(error("cancelled"));
    }
    if endpoint.is_closed() {
        return Err(error("cast_receiver_unreachable"));
    }
    Ok(())
}

fn publish_error(cause: EndpointError) -> ApiError {
    match cause {
        EndpointError::Closed => error("cast_receiver_unreachable"),
        _ => error("cast_publish_failed"),
    }
}

fn is_local_pipeline_failure(error: &ApiError) -> bool {
    matches!(
        error.code.as_str(),
        "cast_backend_unavailable"
            | "cast_prepare_failed"
            | "cast_publish_failed"
            | media::LOCAL_ONLY
            | media::UNSUPPORTED_CODEC
    )
}

/// Turn output off after a failed output and hand playback back locally,
/// keeping the connection. During an automatic reconnect this normally
/// returns the failure (the recovery path owns the outcome). With
/// `end_recovery` (a receiver admitted again that only cannot play live, or a
/// song that only the Host can play) the
/// recovery ends here instead, but only if it is still current under the same
/// lock: same operation, program, room, before its deadline, no local or
/// self-test owner. A stale recovery keeps its record for the existing
/// cancellation path and nothing is handed back to a newer program.
fn suspend_failed_output(
    id: u64,
    failure: ApiError,
    stage: &'static str,
    end_recovery: bool,
) -> Result<(), ApiError> {
    with_app(|app| {
        let state = &app.native().cast;
        if state.operation != id || state.cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        let mut plays_on = false;
        if let Some(retry) = state.reconnect.clone() {
            if !end_recovery || Instant::now() >= retry.deadline || !reconnect_current(app, &retry)
            {
                return Err(failure);
            }
            let s = &mut app.native().cast;
            s.reconnect = None;
            s.position = retry.position;
            s.paused = true;
            if failure.code == media::LOCAL_ONLY {
                // The Host got the song back when the receiver was lost. What it
                // plays since then goes on and is neither stopped nor set back.
                s.position = retry.local_progress.unwrap_or(retry.position);
                s.paused = retry.was_paused;
                plays_on =
                    !s.owns_playback && !s.resume_status_pending && retry.local_progress.is_some();
            }
            s.clear_published_resume();
            if plays_on {
                // Or the end of this connection would hand it back once more.
                s.resume = None;
            }
        }
        let aside = (app.current_program()?.current_item)
            .filter(|_| failure.code == media::LOCAL_ONLY)
            .map(|item| item.item_incarnation_id);
        let s = &mut app.native().cast;
        s.recent = Default::default();
        s.aside = aside;
        s.output_failure = Some((failure.code.clone(), stage));
        s.error_code = Some(failure.code);
        s.output_enabled = false;
        clear_file_delivery(s);
        s.owns_playback = false;
        s.l1 = false;
        s.volume_host_gain = false;
        s.receiver_volume.suspend_output();
        s.composited = None;
        s.composite_fallback = None;
        s.phase = Phase::Active;
        s.control = None;
        s.control_busy = false;
        s.delivered = false;
        s.receiver_state = None;
        if !plays_on {
            hand_back_local(app, id)?;
        }
        app.native().revision += 1;
        Ok(())
    })
}
fn install_trace(id: u64, trace: &Arc<SessionTrace>, replacement: TraceReplacement) {
    update(id, |state| {
        if let Some(previous) = &state.trace {
            trace.inherit_history(previous, replacement);
        }
        state.trace = Some(trace.clone());
    });
}
async fn connect(
    admitted: ConnectContext<'_>,
    renderer: Option<Renderer>,
    qr: Option<PairingRoom>,
    confirmed: bool,
    location: Option<String>,
) -> Result<(), ApiError> {
    let ConnectContext {
        context,
        id,
        assisted,
        cancel,
        stop,
    } = admitted;
    let trace = Arc::new(
        SessionTrace::new(
            platform(),
            if qr.is_some() {
                diagnostics::TargetKind::Purek
            } else {
                diagnostics::TargetKind::Generic
            },
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
        )
        .map_err(|_| error("cast_diagnostics_unavailable"))?,
    );
    let connection = trace.begin_receiver_connection();
    install_trace(id, &trace, TraceReplacement::Connection);
    // A change of the network from here on is worth another attempt.
    let (network, recovering) = with_app(|app| {
        let network = app.native().network.generation();
        let cast = &app.native().cast;
        if let Some((retries, trigger)) = network_retry::begun(cast, id) {
            trace.network_retry(retries, trigger);
        }
        Ok((network, cast.reconnect.is_some()))
    })?;
    let limit = (!recovering).then_some(REACH_LIMIT);
    // `None` is the listed device or the room that the state holds.
    let unreached = |device: Option<&Renderer>, code: Option<&purek::Room>| {
        let _ = with_app(|app| {
            let cast = &mut app.native().cast;
            let room = cast.room.clone().or_else(|| {
                code.cloned()
                    .map(super::super::purek::Room::from_authorization)
            });
            let target = match (assisted, device, room) {
                (Some(grant), ..) => Some(network_retry::Target::Assisted {
                    remote: grant.remote.clone(),
                    request: grant.request.clone(),
                    epoch: grant.epoch.clone(),
                }),
                (None, Some(device), _) => {
                    Some(network_retry::Target::Device(Box::new(device.clone())))
                }
                (None, None, room) => room.map(|room| network_retry::Target::Room(Box::new(room))),
            };
            if let Some(target) = target {
                network_retry::arm(cast, id, network, target, confirmed);
            }
            Ok(())
        });
    };
    let qr = match qr {
        Some(PairingRoom::Raw(raw)) => {
            super::super::purek::Room::parse_at(&raw, None)?.authorization
        }
        Some(PairingRoom::Prepared(parsed)) => Some(*parsed),
        None => None,
    };
    let check_receiver_first = location.is_some()
        || qr
            .as_ref()
            .is_some_and(|room| room.kind() == purek::RoomKind::Ktv);
    let mut room = None;
    let renderer = if let Some(parsed) = qr.as_ref() {
        let approval = if confirmed {
            purek::AddressApproval::ConfirmHostname
        } else {
            purek::AddressApproval::LanLiteralOnly
        };
        let (network, room_generation, relation) = with_app(|app| {
            let session = app.native();
            let network = session.network.generation();
            let cast = &mut session.cast;
            if cast.operation != id || cancel.is_cancelled() {
                return Err(error("cancelled"));
            }
            if cast.reconnect.is_some() {
                cast.check_scan(Some(parsed), network)?;
            }
            Ok((
                network,
                cast.room_generation,
                cast.qr_retry.begin(parsed, network),
            ))
        })?;
        let operation = registered_client(Some(parsed))
            .reaching(limit)
            .connect_parsed(Ok(parsed.clone()), approval, cancel, Instant::now())
            .await;
        trace.record_purek_operation(connection, &operation);
        if let Some(reached) = Reach::among(operation.stages.iter().map(|step| &step.stage)) {
            trace.reached(reached);
        }
        trace.pairing_result(relation, &operation);
        // Never exit through the bookkeeping branch: a successfully registered
        // lease still needs admission or cleanup below.
        let _ = with_app(|app| {
            if let Some(grant) = assisted
                && super::super::purek::assistance::check_current(
                    app,
                    &grant.remote,
                    (&grant.request, &grant.epoch),
                )
                .is_err()
            {
                return Ok(());
            }
            let session = app.native();
            if session.cast.operation == id
                && session.cast.room_generation == room_generation
                && !cancel.is_cancelled()
                && network == session.network.generation()
            {
                session.cast.qr_retry.finish(
                    parsed,
                    network,
                    operation.result.as_ref().err().map(|error| error.code),
                );
            }
            Ok(())
        });
        if let Err(error) = &operation.result {
            record_room_failure(id, &operation);
            use purek::PureKErrorCode as Code;
            if matches!(error.code, Code::Unreachable | Code::Route) {
                unreached(None, Some(parsed));
            }
        }
        let session = operation.result.map_err(|e| error(e.code.as_str()))?;
        let renderer = session.renderer();
        room = Some(session);
        renderer.map_err(|e| error(e.code.as_str()))
    } else if let Some(location) = location {
        let operation = load_renderer(&location, limit, cancel).await;
        if let Some(reached) = Reach::among(operation.stages.iter()) {
            trace.reached(reached);
        }
        let way = [crate::dlna::Stage::Route, crate::dlna::Stage::Reach];
        let last = operation.stages.iter().rev().find(|s| s.result.is_err());
        if let Err(failure) = &operation.result {
            let stage = if last.is_some_and(|s| way.contains(&s.stage)) {
                "route"
            } else {
                "description"
            };
            use crate::dlna::{ErrorCode, dlna_policy::PolicyError};
            if stage == "route"
                && matches!(
                    failure.code,
                    ErrorCode::Timeout
                        | ErrorCode::Connect
                        | ErrorCode::RouteUnavailable
                        | ErrorCode::Policy(PolicyError::RouteNotLocal)
                )
            {
                unreached(None, None);
            }
            update(id, |s| {
                s.room_failure = Some((
                    projection::public_error(failure.code.as_str()).into(),
                    stage,
                ))
            });
        }
        let silent = last.is_some_and(|s| s.stage == crate::dlna::Stage::Reach);
        let loaded = record(&trace, connection, None, operation);
        loaded.map_err(|e| if silent { error("cast_network") } else { e })
    } else {
        let listed = renderer.ok_or_else(|| error("cast_renderer_unavailable"));
        let control = listed.as_ref().ok().and_then(|renderer| {
            let url = url::Url::parse(&renderer.description.av_transport.control_url).ok()?;
            Some((renderer, network_retry::endpoint(&url)?))
        });
        // It was found some time ago, perhaps in another network.
        let answers = match (control, limit) {
            (Some((renderer, target)), Some(limit)) => {
                let (step, answers) = reach(None, target, limit, cancel).await;
                let step = step.for_device(&renderer.context);
                trace.record_stage_at(Some(connection), None, trace.elapsed(), &step);
                if let Some(reached) = Reach::among([&step].into_iter()) {
                    trace.reached(reached);
                }
                if answers.as_ref().is_err_and(|e| !e.is_cancelled()) {
                    let failure = ("cast_network".to_owned(), "route");
                    update(id, |s| s.room_failure = Some(failure));
                    unreached(Some(renderer), None);
                }
                answers
            }
            _ => Ok(()),
        };
        match answers {
            Ok(()) => listed,
            Err(e) if e.is_cancelled() => Err(error("cancelled")),
            Err(_) => Err(error("cast_network")),
        }
    };
    // Never use `?` after acquiring the room without passing this cleanup.
    let result = match renderer {
        Ok(renderer) => {
            if let Ok(client) = make_control(renderer.clone()) {
                query_capabilities(&client, id, &trace, connection, None, cancel).await;
            }
            let admitted = with_app(|app| {
                if app.native().cast.operation != id || cancel.is_cancelled() {
                    return Err(error("cancelled"));
                }
                if let Some(grant) = assisted {
                    super::super::purek::assistance::check_current(
                        app,
                        &grant.remote,
                        (&grant.request, &grant.epoch),
                    )?;
                }
                if let Some(r) = app.native().cast.reconnect.clone()
                    && (!reconnect_current(app, &r) || r.device != renderer_key(&renderer))
                {
                    return Err(error("cast_reconnect_superseded"));
                }
                let connection_id = token()?;
                let cast = &mut app.native().cast;
                if cast.reconnect.is_none() && cast.reset_pause_room == Some(cast.room_generation) {
                    cast.reset_pause_room = None;
                    live_pause::reset_device(app, &renderer);
                }
                let state = &app.native().cast;
                if check_receiver_first && !state.output_enabled && state.reconnect.is_none() {
                    // Local playback can advance while connecting. Sample the
                    // current program and intent when admission commits.
                    let snapshot = app.native_snapshot(true)?;
                    let state = &mut app.native().cast;
                    state.position = super::local_position(state, &snapshot);
                    state.paused = super::local_paused(state, &snapshot);
                    state.playback_generation =
                        snapshot["playback_generation"].as_u64().unwrap_or(0);
                    state.output_enabled = true;
                    state.owns_playback = snapshot["current_item"].is_object();
                }
                let state = &mut app.native().cast;
                state.address_confirmed = confirmed;
                state.admit_renderer(&renderer);
                state.room_busy = false;
                state.connection_cancel = None;
                state.connection_id = Some(connection_id);
                if let Some(parsed) = qr {
                    state.room = Some(super::super::purek::Room::from_authorization(parsed));
                }
                if let Some(room) = state.room.as_mut().filter(|r| r.authorization.is_none()) {
                    room.name = renderer.description.name.chars().take(100).collect();
                    if let Ok(location) = url::Url::parse(&renderer.description.location) {
                        room.description = location;
                    }
                }
                if state.room.is_none() {
                    state.room = Some(super::super::purek::Room {
                        name: renderer.description.name.clone(),
                        description: url::Url::parse(&renderer.description.location)
                            .map_err(|_| error("cast_renderer_unavailable"))?,
                        authorization: None,
                    });
                }
                if let Some(grant) = assisted {
                    app.native().ktv.connecting = None;
                    super::super::purek::assistance::checked(app, &grant.remote, true, None);
                }
                app.native().revision += 1;
                Ok(())
            });
            if let Err(error) = admitted {
                if let Some(room) = &mut room {
                    let release = room.release().await;
                    trace.record_purek_operation(connection, &release);
                }
                return Err(error);
            }
            play_session(
                context,
                id,
                renderer,
                (&trace, connection),
                cancel,
                stop,
                &mut room,
            )
            .await
        }
        Err(e) => Err(e),
    };
    stop.store(true, Ordering::Release);
    if let Some(room) = &mut room {
        let release = room.release().await;
        trace.record_purek_operation(connection, &release);
    }
    trace.finish(cancel.is_cancelled());
    result
}

// Never share learned addresses between publications, including a restart
// of the very same live stream. Only the worker for this operation owns it.
struct Track {
    uri: String,
    alias: Option<crate::dlna::dlna_policy::TrackAlias>,
    /// Where another player's media lies, if that was the last answer.
    other: Option<&'static str>,
}

impl Track {
    async fn after_start(
        client: &ControlClient,
        uri: String,
        started: &Result<crate::dlna::control::StartResult, ApiError>,
        cancel: &CancellationToken,
        observed: impl FnOnce(Instant, Option<TransportState>),
    ) -> Self {
        let alias = match started {
            Ok(start) => client.starting_alias(&uri, start, cancel, observed).await,
            Err(_) => None,
        };
        Self {
            uri,
            alias,
            other: None,
        }
    }

    /// The first post-Play address may still describe the previous song.
    /// A canonical match retires that provisional alias for this SetURI,
    /// even if the timestamp is unusable or this was only a recheck.
    async fn position(
        &mut self,
        client: &ControlClient,
        cancel: &CancellationToken,
    ) -> (
        Operation<crate::dlna::dlna_policy::PositionInfo>,
        TrackRelation,
        Option<Duration>,
    ) {
        let (operation, relation, handback, other) = client
            .position_for(&self.uri, self.alias.as_ref(), cancel)
            .await;
        self.other = other;
        if relation == TrackRelation::Same {
            self.alias = None;
        }
        (operation, relation, handback)
    }
}

// Both readings come from one validated SOAP poll. An unavailable
// RelTime can be zero even when the source position is positive.
#[derive(Clone, Copy)]
struct ReceiverClockSample {
    source: f64,
    relative: f64,
}

const CONSUMPTION_IDLE: Duration = Duration::from_secs(10);

// Per published live URI. Never feed the display clock, EOF or the watchdog
// from this decision. None means keep the previous handback point.
#[derive(Default)]
struct LiveHandback {
    // Snapshot of the stream clock at the reply or Pause. It excludes pauses.
    body_elapsed: Option<Duration>,
    had_positive: bool,
    zero_at_pause: bool,
    // Initial streams use their existing unrestricted clock. Replacements
    // need PLAYING for a single reading, or two rising readings without it.
    waiting_since: Option<Instant>,
    unconfirmed_relative: Option<f64>,
    replacement_started: Option<Instant>,
    paused_at: Option<Instant>,
    previous: Option<(f64, Instant)>,
    pending: Option<f64>,
    sample: Option<LiveReading>,
    pause_trusted: bool,
    retired_pause: Option<f64>,
    write_marker: u64,
    confirmed: bool,
    proven: bool,
    /// The receiver named our stream together with a running clock.
    ours: bool,
    /// The furthest time of this stream that it named itself.
    reached: f64,
    /// It fell back since: it asked for the stream again and counts from zero.
    /// From then on it names less than it has played.
    anew: bool,
}

struct LiveReading {
    position: f64,
    changed: Instant,
    seen: Instant,
}

impl LiveHandback {
    fn playing(&mut self, at: Instant) {
        if self.waiting_since.take().is_some() {
            self.replacement_started = Some(at);
            self.unconfirmed_relative = None;
        }
    }

    fn pause(&mut self, at: Instant) {
        self.paused_at.get_or_insert(at);
    }

    /// Nobody has played more of a stream than was sent. A receiver that says so
    /// still reads the clock of the stream before, under the name of this one.
    fn was_sent(&self, relative: f64) -> bool {
        self.body_elapsed
            .is_some_and(|sent| relative <= sent.as_secs_f64() + END_POSITION_MARGIN)
    }

    fn paused_position(&self) -> Option<f64> {
        let sample = self.sample.as_ref()?;
        if self.pause_trusted {
            return Some(sample.position);
        }
        // An actual zero during startup is evidence of buffering. Missing
        // replies do not create a sample. Freeze the window at Pause.
        let playing = self
            .paused_at?
            .saturating_duration_since(self.replacement_started?);
        (self.zero_at_pause
            && !self.had_positive
            && playing.min(self.body_elapsed?) <= CONSUMPTION_IDLE)
            .then_some(sample.position)
    }

    /// Song time of a reading that came without a usable length, for judging the
    /// end of the song only. It may still be the clock of the stream before, so
    /// this one has to be named, to have advanced twice, and to have been sent
    /// for as long as the receiver claims to have played it.
    fn for_ending(&mut self, relative: f64, verified: bool, origin: f64) -> Option<f64> {
        self.ours |= verified && relative > 0.0;
        if !(self.ours && relative > 0.0 && self.was_sent(relative)) {
            return None;
        }
        self.anew |= relative + END_POSITION_MARGIN < self.reached;
        self.reached = self.reached.max(relative);
        self.proven.then_some(origin + relative)
    }

    fn resume(&mut self, now: Instant, marker: Option<u64>) {
        // Neither time on pause nor keepalive writes demonstrate playback.
        if let Some(pause) = self.paused_at.take()
            && let Some(start) = self
                .replacement_started
                .as_mut()
                .or(self.waiting_since.as_mut())
        {
            *start += now.saturating_duration_since(pause.max(*start));
        }
        if let Some(last) = &mut self.sample {
            last.changed = now;
            last.seen = now;
        }
        if let Some(marker) = marker {
            self.write_marker = marker;
        }
    }

    fn observe(
        &mut self,
        at: Instant,
        measured: Option<f64>,
        marker: Option<u64>,
        origin: f64,
        estimate: f64,
    ) -> Option<f64> {
        let reading = marker.is_some_and(|n| n > self.write_marker);
        if let Some(n) = marker {
            self.write_marker = n;
        }
        // Replacement URIs may echo a previous stream's clock. Reject a
        // physically impossible reading, but bound the wait for a reset.
        let paused = self.paused_at.is_some();
        // The last retained sample can outlive a missing or rejected result.
        // Require an explicit zero on the last playing poll or during Pause.
        self.zero_at_pause = measured == Some(origin) || (paused && self.zero_at_pause);
        // Some receivers never answer PLAYING (even TRANSITIONING may
        // persist). Only two increasing positive readings justify using
        // this generation's original clock as a fallback bound.
        if let Some(began) = self.waiting_since {
            let next = measured
                .filter(|p| !paused && *p > origin)
                .map(|p| p - origin);
            if self
                .unconfirmed_relative
                .zip(next)
                .is_some_and(|(old, new)| new > old)
            {
                self.playing(began);
            } else {
                self.unconfirmed_relative = next;
            }
        }
        // A receiver may decode before SetURI returns. Only the physical
        // bound uses that head start. Estimates still require PLAYING.
        let playing = self.replacement_started.map(|start| {
            self.paused_at
                .unwrap_or(at)
                .saturating_duration_since(start)
        });
        let physical = playing.map(|age| self.body_elapsed.unwrap_or(age));
        let elapsed = playing.zip(physical).map(|(a, b)| a.min(b));
        let estimate = elapsed.map_or(estimate, |age| estimate.min(origin + age.as_secs_f64()));
        let plausible = measured.filter(|p| {
            *p >= origin
                && (self.waiting_since.is_none() || *p == origin)
                && physical.is_none_or(|age| *p <= origin + age.as_secs_f64() + 1.0)
        });
        let Some(p) = plausible else {
            if paused || (self.waiting_since.is_some() && measured.is_some()) {
                return None;
            }
            if let Some(last) = &self.sample {
                // A missing reading is not a repeated value. Bridge only to
                // the actual reply, excluding the paired SOAP timeout and
                // any lead the Host clock acquired during startup buffering.
                if reading {
                    self.pause_trusted = false;
                }
                return reading.then(|| {
                    last.position + at.saturating_duration_since(last.seen).as_secs_f64()
                });
            }
            if let Some(age) = elapsed
                && (measured.is_some() || self.pending.is_some())
            {
                return (reading && age > CONSUMPTION_IDLE).then_some(estimate);
            }
            return Some(estimate);
        };
        // A small old RelTime can fit even the new clock's physical bound.
        // Wait for advancement only when the first reading could be that
        // old clock. A reset to zero retires the suspicion immediately.
        if p == origin {
            self.previous = None;
            self.pending = None;
            if paused && self.sample.is_some() {
                return self.paused_position();
            }
        } else if let Some(old) = self.pending {
            if p <= old {
                return (!paused && reading && elapsed.is_some_and(|age| age > CONSUMPTION_IDLE))
                    .then_some(estimate);
            }
            self.pending = None;
        } else if let Some((old, seen)) = self.previous.take() {
            let age = at.saturating_duration_since(seen).as_secs_f64();
            if old > 0.0 && (old - 1.0..=old + age + 1.0).contains(&(p - origin)) {
                self.pending = Some(p);
                return None;
            }
        }
        self.had_positive |= p > origin;
        let fresh = self.sample.as_ref().is_none_or(|s| s.position != p);
        let last = self.sample.get_or_insert(LiveReading {
            position: p,
            changed: at,
            seen: at,
        });
        if p != last.position && (p > origin || !self.proven) {
            // Zero followed by a positive reading confirms the new stream.
            // Only two advancing positives rule out a constant placeholder.
            self.confirmed |= p > last.position;
            self.proven |= p > last.position && last.position > origin;
            last.position = p;
            last.changed = at;
        }
        last.seen = at;
        if paused {
            // Never resurrect a constant placeholder just because Pause
            // succeeded. A fresh positive reading may supersede the display.
            self.pause_trusted |= p > origin && (fresh || self.proven);
            return self.pause_trusted.then_some(last.position);
        }
        // A proven clock that freezes is authoritative even if its malformed
        // duration keeps it out of ConsumptionWatch and HTTP keeps draining.
        if self.proven && p > origin {
            self.pause_trusted = true;
            return Some(last.position);
        }
        if at.saturating_duration_since(last.changed) > CONSUMPTION_IDLE {
            if reading {
                self.pause_trusted = false;
            }
            return reading.then_some(estimate);
        }
        self.pause_trusted =
            last.position > origin && (elapsed.is_some() || self.confirmed || reading);
        Some(if self.pause_trusted {
            last.position
        } else {
            origin
        })
    }
}

// PLAYING can outlive a dead decoder. Start a fresh window for each
// published URI, program, or return from pause/control/room ownership.
#[derive(Default)]
struct ConsumptionWatch {
    program: u64,
    started: Option<Instant>,
    previous_rel_time: Option<f64>,
    clock_advanced: bool,
    clock: Option<(f64, Instant)>,
    idle: Option<Instant>,
}

impl ConsumptionWatch {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn stalled_at(
        &mut self,
        program: u64,
        now: Instant,
        live: Option<ReaderActivity>,
        measured: Option<f64>,
    ) -> bool {
        const STARTUP: Duration = Duration::from_secs(2);
        if self.program != program {
            self.reset();
            self.program = program;
        }
        // A TV can report zero during startup and then a constant positive
        // placeholder. Only two positive RelTime samples can prove progress.
        let measured = measured.filter(|at| *at > 0.0);
        self.clock_advanced |= self
            .previous_rel_time
            .zip(measured)
            .is_some_and(|(old, at)| at > old);
        self.previous_rel_time = measured;
        if now.saturating_duration_since(*self.started.get_or_insert(now)) < STARTUP {
            return false;
        }
        // Use fresh receiver observations, never the extrapolated display
        // clock. A frozen decoder may still be accepting new HTTP data.
        match (self.clock, measured.filter(|_| self.clock_advanced)) {
            (Some((old, since)), Some(at)) if at == old => {
                if now.saturating_duration_since(since) >= CONSUMPTION_IDLE {
                    return true;
                }
            }
            (_, Some(at)) => self.clock = Some((at, now)),
            (_, None) => self.clock = None,
        }
        // File receivers can play a buffered range for over a minute. A
        // missing clock and quiet HTTP are inconclusive, even together.
        let Some(reader) = live.filter(|r| !r.attached) else {
            self.idle = None;
            return false;
        };
        let since = self.idle.get_or_insert(now);
        if let Some(last) = reader.written {
            *since = (*since).max(last);
        }
        now.saturating_duration_since(*since) >= CONSUMPTION_IDLE
    }

    fn stalled(
        &mut self,
        id: u64,
        endpoint: &CastEndpoint,
        generation: u64,
        playing: bool,
        monitor_http: bool,
        measured: Option<ReceiverClockSample>,
    ) -> Result<bool, ApiError> {
        let reader = endpoint.reader_activity(generation).filter(|_| playing);
        with_app(|app| {
            let s = &app.native().cast;
            let program = s.playback_generation;
            if s.operation != id || s.generation != generation {
                self.reset();
                return Ok(false);
            }
            let eligible = s.output_enabled
                && s.owns_playback
                && !s.paused
                && !s.room_held()
                && !s.cancel.is_cancelled()
                && s.control.is_none()
                && app.is_current_program(program);
            let s = &mut app.native().cast;
            let Some(reader) = reader.filter(|_| eligible) else {
                self.reset();
                s.file_sample = None;
                return Ok(false);
            };
            let now = Instant::now();
            if s.mode == Mode::File {
                // Pacing needs the first observation to recognize the very
                // first advance, even before the freeze test is armed.
                s.observe_file_position(
                    now,
                    measured.filter(|p| p.relative > 0.0).map(|p| p.source),
                );
                // A missing or stale comparison starts a new window. Even a
                // backwards jump must then stay fixed for the entire timeout.
                if s.file_playback_progressing(now) != Some(false) {
                    self.clock = None;
                }
            }
            // Existing recovery owns the resume point. Never rewind the
            // authoritative position to the time of the last HTTP write.
            Ok(self.stalled_at(
                program,
                now,
                monitor_http.then_some(reader),
                measured.map(|p| p.relative),
            ))
        })
    }
}

// A repeated GET can be an ordinary header probe. Require a matching
// TrackURI and a real RelTime regression to the opening seconds as well.
#[derive(Default)]
struct FileReopen {
    pending: Option<(Instant, f64)>,
    attempted: bool,
}

impl FileReopen {
    fn observe(
        &mut self,
        reopened: bool,
        previous: Option<f64>,
        current: Option<f64>,
        now: Instant,
    ) -> Option<f64> {
        if self.attempted {
            return None;
        }
        if reopened && let Some(target) = previous.filter(|p| *p >= 15.0) {
            self.pending = Some((now, target));
        }
        let (since, target) = self.pending?;
        if now.saturating_duration_since(since) > Duration::from_secs(6) {
            self.pending = None;
            return None;
        }
        let at = current.filter(|t| *t > 0.0)?;
        self.pending = None;
        (at <= 5.0).then_some(target)
    }
}

mod early_switch;
mod host_only;
mod live_pause;
mod show_control;
mod tail_start;
mod tail_wait;
mod unfinished;

struct Output {
    hold: Option<live_pause::Hold>,
    reopen: FileReopen,
    consumption: ConsumptionWatch,
    track: Track,
    id: u64,
    generation: u64,
    item: PlaylistItem,
    playback_generation: u64,
    live: Option<media::Live>,
    complete_file: Option<Arc<crate::experimental_libav::cast_mux::CastFile>>,
    /// The render behind a published file, which knows its end once complete.
    growth: Option<Arc<crate::dlna::cast_http::Growth>>,
    l1: bool,
    /// File delivery: the settings rendered into the published file, and a
    /// differing Host setting with the time it was first seen (debounce).
    baked: Option<media::Baked>,
    regenerate: Option<(media::Baked, Instant)>,
    /// Last file_regenerating value published for this output.
    regenerating: bool,
    began: Instant,
    start: f64,
    receiver_origin: f64,
    duration: f64,
    paused: bool,
    seen_playing: bool,
    seek_settles: Instant,
    last_position: Option<f64>,
    // Last nonzero RelTime mapped to the source timeline, retained across a reset.
    // Never update from a Seek target, elapsed sender time or HTTP byte watermark.
    receiver_position: Option<f64>,
    // The committed origin or accepted Seek until the receiver answers.
    // Unlike the display clock, HTTP delivery alone cannot advance this.
    loss_anchor: f64,
    live_handback: LiveHandback,
    end_progress: EndProgress,
    tail_start: tail_start::TailStart,
    unfinished: unfinished::Unfinished,
    last_poll_start: Option<Instant>,
    receiver_duration: Option<f64>,
    position_advanced: Instant,
    position_usable: bool,
    clock_running: bool,
    intentional_stop: bool,
}

// A transport reply alone cannot advance the estimate before media delivery.
fn estimated_elapsed(began: Instant, at: Instant, body: Option<Duration>) -> Duration {
    let elapsed = at.saturating_duration_since(began);
    body.map_or(elapsed, |media| elapsed.min(media))
}

#[cfg(test)]
pub(super) fn test_receiver_poll(
    app: &mut crate::app_state::AppState,
    operation: u64,
    anchor: f64,
) -> Result<(), ApiError> {
    let snap = app.current_program()?;
    let out = test_output(snap.current_item.unwrap(), snap.playback_generation, anchor);
    out.observe_playback(app, operation)
}

#[cfg(test)]
fn test_output(item: PlaylistItem, playback_generation: u64, anchor: f64) -> Output {
    let now = Instant::now();
    Output {
        hold: None,
        reopen: FileReopen::default(),
        consumption: ConsumptionWatch::default(),
        track: Track {
            uri: String::new(),
            alias: None,
            other: None,
        },
        id: 1,
        generation: 1,
        item,
        playback_generation,
        live: None,
        complete_file: None,
        growth: None,
        l1: false,
        baked: None,
        regenerate: None,
        regenerating: false,
        began: now,
        start: 0.,
        receiver_origin: 0.,
        duration: 120.,
        paused: false,
        seen_playing: true,
        seek_settles: now,
        last_position: None,
        receiver_position: None,
        loss_anchor: anchor,
        live_handback: LiveHandback::default(),
        end_progress: EndProgress::default(),
        tail_start: Default::default(),
        unfinished: Default::default(),
        last_poll_start: None,
        receiver_duration: None,
        position_advanced: now,
        position_usable: false,
        clock_running: true,
        intentional_stop: false,
    }
}

impl Output {
    /// The receiver names other media: what was seen of this song says nothing
    /// about its end any more.
    fn lose_sight(&mut self) {
        self.reopen.pending = None;
        self.end_progress = EndProgress::default();
        self.tail_start.forget();
        self.consumption.reset();
        // A clock without an address could be that of the other media now.
        self.live_handback.ours = false;
    }

    fn observe_playback(
        &self,
        app: &mut crate::app_state::AppState,
        operation: u64,
    ) -> Result<(), ApiError> {
        // The display position may be extrapolated past the handback clock.
        app.native_cast_observation_at(
            operation,
            self.playback_generation,
            self.loss_position(false).map(|(position, _)| position),
        )
    }

    fn loss_position(&self, unreachable: bool) -> Option<(f64, HandbackSource)> {
        if self.paused {
            // Only the pause fallback may have issued Stop on our behalf.
            // A seek resets LiveHandback, and a new URI owns a new instance.
            let position = if self.live.is_some() && !self.intentional_stop {
                self.live_handback.paused_position()
            } else if unreachable && self.live.is_none() {
                self.live_handback.retired_pause
            } else {
                None
            }?;
            return Some((
                bounded_position(position, self.duration),
                HandbackSource::Receiver,
            ));
        }
        if self.intentional_stop {
            return None;
        }
        let source = if self
            .live_handback
            .paused_position()
            .is_some_and(|p| bounded_position(p, self.duration) == self.loss_anchor)
        {
            HandbackSource::Receiver
        } else if self.loss_anchor == self.receiver_origin {
            HandbackSource::Host
        } else {
            HandbackSource::Estimate
        };
        Some((self.loss_anchor, source))
    }
}

/// Transfer the already admitted receiver/registration from the self-test into
/// the ordinary T5 playback loop. The room never returns to a QR/string form.
pub(super) async fn handoff(
    context: &Arc<HostContext>,
    previous: u64,
    renderer: Renderer,
    mut room: Option<purek::Session>,
    cancel: &CancellationToken,
) {
    let id = with_app(|app| {
        let state = &mut app.native().cast;
        if state.operation != previous
            || cancel.is_cancelled()
            || context.stop.load(Ordering::Acquire)
        {
            return Err(error("cancelled"));
        }
        state.operation += 1;
        state.phase = Phase::Connecting;
        state.cancel = cancel.clone();
        state.mux_stop = Arc::new(AtomicBool::new(false));
        state.owns_playback = true;
        state.admit_renderer(&renderer);
        // Self-tests use ordinary LAN admission. A previous receiver's
        // explicit address confirmation does not carry over to this one.
        state.address_confirmed = false;
        state.room_busy = false;
        state.connection_id = Some(token()?);
        // P10 review N4: the ordinary session now belongs to the device the
        // self-test handed over. Keep a prepared room only when it is that
        // device (its credential was used); never leave an unrelated room.
        let location = url::Url::parse(&renderer.description.location)
            .map_err(|_| error("cast_renderer_unavailable"))?;
        if state
            .room
            .as_ref()
            .is_none_or(|room| room.description != location)
        {
            state.room = Some(super::super::purek::Room {
                name: renderer.description.name.clone(),
                description: location,
                authorization: None,
            });
        }
        state.output_enabled = true;
        state.self_test_handoff_active = true;
        state.self_test.running = false;
        let admitted = (state.operation, state.mux_stop.clone());
        app.native().revision += 1;
        Ok(admitted)
    });
    let Ok((id, stop)) = id else {
        if let Some(room) = &mut room {
            let _ = room.release().await;
        }
        restore(previous, None);
        return;
    };
    let trace = SessionTrace::new(
        platform(),
        if room.is_some() {
            diagnostics::TargetKind::Purek
        } else {
            diagnostics::TargetKind::Generic
        },
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
    )
    .map(Arc::new);
    let result = if let Ok(trace) = &trace {
        let connection = trace.begin_receiver_connection();
        install_trace(id, trace, TraceReplacement::Connection);
        if cancel.is_cancelled() {
            Err(error("cancelled"))
        } else {
            play_session(
                context,
                id,
                renderer,
                (trace, connection),
                cancel,
                &stop,
                &mut room,
            )
            .await
        }
    } else {
        Err(error("cast_diagnostics_unavailable"))
    };
    stop.store(true, Ordering::Release);
    if let Some(room) = &mut room {
        let _ = room.release().await;
    }
    if let Ok(trace) = trace {
        if let Err(failure) = &result {
            trace.end_failure(&failure.code);
        }
        trace.finish(cancel.is_cancelled());
    }
    restore(id, result.err().map(|error| error.code));
    let _ = with_app(|app| {
        app.native().cast.self_test_handoff_active = false;
        if app.native().cast.reconnect.is_some() {
            ensure_worker(app, context)?;
        }
        Ok(())
    });
}
/// Settings must stay unchanged this long before a file is regenerated, so
/// repeated pitch or delay steps cost one render and one receiver restart.
const REGENERATE_SETTLE: Duration = Duration::from_secs(1);

type Prefetch = (
    String,
    Arc<AtomicBool>,
    tokio::task::JoinHandle<Result<media::Prepared, ApiError>>,
);

// Both output loops return to this barrier before handling another program.
// Keep the platform lease and registration; only a return reads the room.
async fn wait_for_return(
    id: u64,
    room: &mut Option<purek::Session>,
    cancel: &CancellationToken,
) -> Result<(), ApiError> {
    with_app(|app| {
        let s = &mut app.native().cast;
        if s.operation != id {
            return Err(error("cancelled"));
        }
        if s.handoff.step == handoff::Step::Yielding {
            s.parked();
            clear_file_delivery(s);
            s.error_code = None;
            app.native().revision += 1;
        }
        Ok(())
    })?;
    loop {
        let requested = with_app(|app| {
            let s = &app.native().cast;
            if s.operation != id {
                return Err(error("cancelled"));
            }
            Ok((s.handoff.step == handoff::Step::Resuming).then_some(s.playback_generation))
        })?;
        if let Some(generation) = requested {
            use purek::PureKErrorCode as Code;
            let result = match room {
                Some(room) => room
                    .check_retained(cancel)
                    .await
                    .map_err(|code| match code {
                        Code::AuthorizationRequired | Code::AuthorizationRejected => {
                            "purek_authorization"
                        }
                        Code::IdentityChanged | Code::RouteChanged => "cast_identity_changed",
                        _ => "cast_network",
                    }),
                None => Err("cast_identity_changed"),
            };
            if with_app(|app| {
                let input = app.current_program()?;
                let s = &mut app.native().cast;
                if s.operation != id || cancel.is_cancelled() {
                    return Err(error("cancelled"));
                }
                if s.handoff.step != handoff::Step::Resuming || generation != s.playback_generation
                {
                    return Ok(false);
                }
                if let Err(code) = result {
                    s.handoff_failed(code);
                } else if input.playback_generation != generation
                    || !input
                        .current_item
                        .is_some_and(|i| i.cache_status == "ready")
                {
                    s.handoff_failed("cast_no_media");
                } else {
                    s.handoff.restarting = true;
                    s.phase = Phase::Connecting;
                }
                let ready = s.handoff.restarting;
                app.native().revision += 1;
                Ok(ready)
            })? {
                return Ok(());
            }
        }
        tokio::select! {
            _=cancel.cancelled()=>return Err(error("cancelled")),
            _=tokio::time::sleep(Duration::from_millis(60))=>{}
        }
    }
}

fn failed_return(id: u64) -> bool {
    with_app(|app| {
        let s = &mut app.native().cast;
        if s.operation != id || !s.handoff.restarting {
            return Ok(false);
        }
        s.handoff_failed("cast_resume_failed");
        let generation = app.current_program()?.playback_generation;
        app.native().cast.sync_held_program(generation);
        app.native().revision += 1;
        Ok(true)
    })
    .unwrap_or(false)
}

// A receiver can echo the previous URL during SetURI. Discard this whole
// poll even if a second read clears the discrepancy. Never follow the URL.
async fn observe_track(
    id: u64,
    generation: u64,
    relation: TrackRelation,
    client: &ControlClient,
    track: &mut Track,
    cancel: &CancellationToken,
) -> bool {
    let retry = with_app(|app| {
        let cast = &mut app.native().cast;
        if cast.operation != id || cast.generation != generation || cast.room_held() {
            return Ok(None);
        }
        cast.observe_relation(relation);
        if relation != TrackRelation::Different {
            return Ok(Some((false, cast.playback_generation)));
        }
        if cast.room.as_ref().and_then(|r| r.room_kind()) != Some("ktv") {
            return Ok(None);
        }
        let previous = (cast.paused, cast.playback_generation);
        cast.begin_hold(true);
        app.native().revision += 1;
        Ok(Some(previous))
    })
    .ok()
    .flatten();
    let Some((paused, program)) = retry else {
        return false;
    };
    if relation != TrackRelation::Different {
        return true;
    }
    let verified = tokio::select! {
        _=cancel.cancelled()=>false,
        result=async{
            tokio::time::sleep(Duration::from_millis(300)).await;
            tokio::time::timeout(MONITOR_TIMEOUT,track.position(client,cancel)).await
        }=>matches!(result,Ok((_,TrackRelation::Same | TrackRelation::Alias, _)))
    };
    if verified {
        let _ = with_app(|app| {
            let s = &mut app.native().cast;
            if s.operation == id
                && s.generation == generation
                && s.playback_generation == program
                && s.handoff.step == handoff::Step::Yielding
                && !cancel.is_cancelled()
            {
                s.clear_transient_track(paused);
                app.native().revision += 1;
            }
            Ok(())
        });
    }
    false
}

/// Whether the receiver can still hold a song that we left there. Anything
/// else it names belongs to somebody else and is not ours to stop. Receivers
/// that name nothing are stopped, as everywhere. `None`: the session was
/// cancelled before the receiver answered.
async fn still_there(
    id: u64,
    client: &ControlClient,
    old: &mut Track,
    cancel: &CancellationToken,
) -> Option<bool> {
    let ours = with_app(|app| {
        let cast = &app.native().cast;
        Ok((cast.operation == id).then(|| !cast.room_held()))
    });
    match ours {
        Ok(Some(true)) => {}
        Ok(None) => return None,
        _ => return Some(false),
    }
    match tokio::time::timeout(MONITOR_TIMEOUT, old.position(client, cancel)).await {
        Ok((_, TrackRelation::Different, _)) => Some(false),
        Ok((reading, ..)) if reading.result.is_ok() => Some(true),
        _ if cancel.is_cancelled() => None,
        _ => Some(true),
    }
}

async fn play_session(
    context: &Arc<HostContext>,
    id: u64,
    renderer: Renderer,
    diagnostic: (&SessionTrace, u64),
    cancel: &CancellationToken,
    stop: &Arc<AtomicBool>,
    room: &mut Option<purek::Session>,
) -> Result<(), ApiError> {
    let (trace, connection) = diagnostic;
    let session_generation = with_app(|app| Ok(app.current_program()?.session_generation))?;
    trace.renderer(&renderer);
    let reconnecting = with_app(|app| {
        if app.native().cast.operation != id {
            return Err(error("cancelled"));
        }
        let key = preference_key(&renderer);
        let mut device = key
            .as_ref()
            .and_then(|key| app.cast_preferences().ok()?.devices.get(key))
            .cloned()
            .or_else(|| {
                app.native()
                    .cast
                    .session_devices
                    .get(&renderer_key(&renderer))
                    .cloned()
            })
            .unwrap_or_default();
        device.vendor_class = match renderer.description.vendor_class {
            crate::dlna::dlna_policy::VendorClass::Generic => {
                crate::app_state::cast::Vendor::Generic
            }
            crate::dlna::dlna_policy::VendorClass::Lebo => crate::app_state::cast::Vendor::Lebo,
            crate::dlna::dlna_policy::VendorClass::Dolphinstar => {
                crate::app_state::cast::Vendor::Dolphinstar
            }
        };
        let state = &mut app.native().cast;
        if state.reconnect.is_none() {
            // A new explicit connection learns delivery and Seek behavior
            // again; an automatic reconnect keeps what this receiver showed.
            state.auto_fallback = None;
            state.seek_unreliable = false;
            state.one_address = false;
            state.t3_prep = None;
        }
        state.composite_refusal = state.tested_refusal();
        state.composite_slower = false;
        state.configure_delivery(&device);
        if let Some(key) = &key {
            device.last_used = chrono::Utc::now().timestamp_millis().max(0) as u64;
            let revision = app.native_core_snapshot()?.revision;
            if app.cast_set_device(key, revision, device).is_err() {
                // Preference I/O is not a transport failure. Safe diagnostic log
                // is included by the Host diagnostic package, without raw keys.
                eprintln!("[cast] cast_preferences_write_failed; continuing connection");
                app.native_diagnostic(
                    &json!({"event":"cast_preferences_write_failed", "reason":"persistence_error"}),
                    now(),
                );
            }
        }
        let state = &mut app.native().cast;
        if state.operation != id {
            return Err(error("cancelled"));
        }
        if state.reconnect.is_none() {
            state.resume = None;
        }
        state.early.gap = None;
        state.early.select(&renderer_key(&renderer));
        Ok(state.reconnect.is_some())
    })?;
    let since = Instant::now();
    let client = Arc::new(make_control(renderer.clone()).map_err(|e| {
        if e.description.is_some() {
            trace.record_control_failure(connection, since, &renderer.context, &e);
        }
        error(e.code.as_str())
    })?);
    let address = url::Url::parse(&renderer.description.location)
        .ok()
        .and_then(|u| u.host_str()?.parse().ok())
        .ok_or_else(|| error("cast_renderer_unavailable"))?;
    #[cfg(test)]
    let test_endpoint = if renderer.local_address.is_loopback() {
        Some(if TEST_FAIL_BIND.load(Ordering::Acquire) {
            Err(EndpointError::Bind)
        } else {
            Ok(crate::dlna::cast_http::diagnostic_fixture::bind(renderer.context.clone()).await)
        })
    } else {
        None
    };
    #[cfg(not(test))]
    let test_endpoint: Option<Result<CastEndpoint, EndpointError>> = None;
    let endpoint = match test_endpoint {
        Some(result) => result,
        None => {
            CastEndpoint::bind(
                address,
                renderer.context.clone(),
                ServerIdentity::new(std::env::consts::OS, env!("CARGO_PKG_VERSION"))
                    .map_err(|_| error("cast_endpoint"))?,
            )
            .await
        }
    }
    .map_err(|cause| match cause {
        EndpointError::Route(_) | EndpointError::Bind if reconnecting => {
            error("cast_receiver_unreachable")
        }
        _ => error("cast_endpoint"),
    })?;
    let files = match CastSession::new_checked(&context.cache_root, media::MAX_BYTES, false, |p| {
        context.cleanup.permits(p)
    }) {
        Ok(files) => Arc::new(files),
        Err(_) => {
            endpoint.shutdown().await;
            return Err(error("cast_prepare_failed"));
        }
    };
    trace.observe_endpoint(&endpoint);
    if !address.is_loopback() {
        with_app(|app| {
            let session = app.native();
            if session.cast.operation == id {
                session.pacing.endpoint = Some((id, endpoint.observer(), renderer.local_address));
            }
            Ok(())
        })?;
    }
    let mut events = endpoint.subscribe();
    let mut output: Option<Output> = None;
    let mut output_ids = std::collections::BTreeMap::new();
    let mut prefetched: Option<Prefetch> = None;
    let mut attempted_output = false;
    // The receiver may still play what it buffered of an earlier output.
    let mut fed = false;
    let suppress = with_app(|app| Ok(app.native().cast.handoff.suppress.clone()))?;
    let mut leaving_show = None;
    let mut entry = with_app(|app| {
        let Some(retry) = app.native().cast.reconnect.clone() else {
            return Ok(EnteredBy::Initial);
        };
        // The worker copied the retry before sleeping. Sample the live
        // record after binding, before either pure or composited startup.
        if app.native().cast.operation != id
            || cancel.is_cancelled()
            || !reconnect_current(app, &retry)
        {
            return Err(error("cast_reconnect_superseded"));
        }
        let position = if let Some(progress) = retry.local_progress {
            // Receiver and local player durations can outlast the program
            // metadata used for preparation. Reserve a second of media.
            let input = app.current_program()?;
            let duration = input.current_item.as_ref().map_or(0.0, item_duration);
            bounded_reconnect_progress(progress, duration)
        } else {
            retry.position
        };
        app.native().cast.position = position;
        Ok(EnteredBy::Reconnect)
    })?;
    let cancel_volume = cancel.child_token();
    let declares_volume = renderer.description.rendering_control.is_some();
    update(id, |state| {
        state
            .receiver_volume
            .connect(renderer_key(&renderer), declares_volume)
    });
    let volume_worker = declares_volume.then(|| {
        tokio::spawn(receiver_volume::run(
            id,
            client.clone(),
            cancel_volume.clone(),
        ))
    });
    let result = loop {
        if suppress.load(Ordering::Acquire) {
            attempted_output = false;
            if let Some((_, flag, _)) = &prefetched {
                flag.store(true, Ordering::Release);
            }
            let _ = take_prefetch(&mut prefetched, cancel).await;
            if let Some(mut previous) = output.take() {
                if let Some(live) = previous.live.take() {
                    live.stop().await;
                }
                trace.ended(previous.id, EndedBy::Manual);
                trace.complete_output(previous.id, Default::default());
            }
            endpoint.clear_generation();
            if let Err(e) = wait_for_return(id, room, cancel).await {
                break Err(e);
            }
            leaving_show = None;
            entry = EnteredBy::Restart;
        }
        let mut failure_stage = "media_preparation";
        // The continuous composited cast runs its own loop; it returns here
        // when the picture is pure again or composited output was refused.
        if wants_show(context, id) {
            match play_show(
                context,
                id,
                &client,
                &endpoint,
                trace,
                connection,
                cancel,
                &mut events,
                &mut output_ids,
                &mut attempted_output,
            )
            .await
            {
                Ok(ShowExit::Unfetched(e)) => {
                    attempted_output = false;
                    if let Err(error) = suspend_failed_output(id, e, "starting", false) {
                        break Err(error);
                    }
                    // It may still come for the address, or go on with the old
                    // one from its buffer.
                    let _ = record(trace, connection, None, soap(client.stop(cancel)).await);
                    continue;
                }
                Ok(ShowExit::HostOnly) => {
                    // Silent before the Host begins.
                    if std::mem::take(&mut attempted_output) && !endpoint.is_closed() {
                        let _ = record(trace, connection, None, soap(client.stop(cancel)).await);
                    }
                    if let Err(error) =
                        suspend_failed_output(id, media::local_only(), "media_preparation", true)
                    {
                        break Err(error);
                    }
                    continue;
                }
                Ok(exit) => {
                    leaving_show = Some(exit);
                    continue;
                }
                Err(_) if !cancel.is_cancelled() && failed_return(id) => continue,
                Err(e) if !cancel.is_cancelled() && is_local_pipeline_failure(&e) => {
                    attempted_output = false;
                    if let Err(error) = suspend_failed_output(id, e, "media_pipeline", false) {
                        break Err(error);
                    }
                    continue;
                }
                Err(e) => break Err(e),
            }
        }
        let mut auto_successor: Option<(u64, tokio_util::sync::DropGuard)> = None;
        let mut switch = false;
        // An early change leaves the old song on the receiver for the Stop of
        // the next start. Whoever cancels that start owes the receiver a Stop,
        // and so does a start that is refused before it sends one.
        let mut leftover: Option<Track> = None;
        let show_exit = leaving_show.take();
        let restore_show_pause = show_exit.is_some();
        let result = async {
        let mut paused_switch = false;
        let (position, paused, start_now) = with_app(|app| {
            let input = app.current_program()?;
            let s = &mut app.native().cast;
            let position = (s.playback_generation, s.position);
            let paused = s.paused;
            let available = s.output_enabled && input.current_item.is_some();
            // Starting fresh after leaving a show already applies a pending
            // picture change. Do not restart that new output a second time.
            let picture_restart = restore_show_pause && matches!(s.control, Some(Control::Restart));
            if picture_restart {
                s.control = None;
                s.control_busy = false;
            }
            // A paused show may play a silent still. Neither an explicit
            // switch nor a final refusal may start the actual song to pause it.
            let switched = picture_restart && matches!(show_exit, Some(ShowExit::Pure))
                && s.picture == crate::app_state::cast::Picture::Pure;
            if (switched || matches!(show_exit, Some(ShowExit::Refused(_))))
                && available && paused && s.owns_playback && s.connected
                && s.playback_generation == input.playback_generation
                && !s.handoff.restarting && !s.self_test_handoff_active
            {
                confirm_takeover(app, id, cancel)?;
                let s = &mut app.native().cast;
                s.reconnect = None;
                s.resume = None;
                s.clear_published_resume();
                if s.duration <= 0.0 {
                    s.duration = input.current_item.as_ref().map_or(0.0, item_duration);
                }
                s.receiver_state = None;
                s.delivered = false;
                s.l1 = false;
                hold_without_output(app);
                app.native_cast_observation(id, input.playback_generation)?;
                paused_switch = true;
                entry = EnteredBy::Restart;
                return Ok((position, paused, false));
            }
            if !available && app.native().cast.handoff.restarting {
                return Err(error("cast_no_media"));
            }
            let wait = available && !restore_show_pause
                && admit_paused_connection(app, id, cancel, entry, &input)?;
            Ok((position, paused, available && !wait))
        })?;
        if start_now {
        fed = std::mem::replace(&mut attempted_output, true);
        output = start_output(
                OutputContext {
                    playing_live_seek: false,
                    entry,
                    context,
                    id,
                    client: &client,
                    endpoint: &endpoint,
                    files: files.clone(),
                    trace,
                    connection,
                    cancel,
                    stop,
                },
                session_generation,
                position,
                None,
                None,
            )
            .await?;
        attempted_output = output.is_some();
        if attempted_output { entry = EnteredBy::Restart; }
        if let Some(started) = output.as_ref().filter(|_| restore_show_pause) {
            update(id, |s| {
                s.control = s.control.take().or((paused && started.playback_generation == position.0).then_some(Control::Pause));
                s.control_busy = s.control.is_some();
            });
        }
        }
        let mut monitor = TransportMonitor::default();
        let mut position_faults = 0u8;
        let mut position_retry_at = None;
        let mut poll_failures = 0u8;
        let mut last_response = Since::now();
        let mut next_poll = Instant::now();
        let mut recovery: Option<Since> = None;
        let mut asked_again = false;
        // The address whose clock ran in the last answer.
        let mut clock_ran = None;
        let mut stopped = 0u8;
        let mut early = early_switch::Driver::default();
        loop {
            if cancel.is_cancelled() {
                break;
            }
            if suppress.load(Ordering::Acquire){switch=true;return Ok(());}
            // The device switched to the composited picture: retire this
            // output and hand the receiver to the continuous cast.
            if wants_show(context, id) {
                if let Some(mut previous) = output.take() {
                    if let Some(live) = previous.live.take() {
                        live.stop().await;
                    }
                    endpoint.clear_generation();
                    trace.complete_output(previous.id, Default::default());
                }
                if let Some((_, stopping, _)) = &prefetched {
                    stopping.store(true, Ordering::Release);
                }
                let _ = take_prefetch(&mut prefetched, cancel).await;
                switch = true;
                return Ok(());
            }
            // Let a probe accepted during the grace period reach the same
            // dispatcher as any other probe, before rejecting the dead URI.
            // Use the same observation below: a close during a slow probe
            // must still get its grace period on the next iteration.
            let lost_endpoint = endpoint.is_closed() && with_app(|app| Ok(app.native().cast.owns_playback))?;
            if lost_endpoint
                && let Some(out) = &output
                && out.paused && out.live.is_some()
                && out.hold.as_ref().is_some_and(live_pause::Hold::confirmed)
            {
                live_pause::wait_for_rebind(context, id, cancel, out.playback_generation).await?;
                if suppress.load(Ordering::Acquire) { continue; }
            }
            if take_room_probe(id)? {
                query_capabilities(&client,id,trace,connection,output.as_ref().map(|o|o.id),cancel).await;
                update(id, |s| s.control_busy = s.control.is_some());
            }
            let enabled = with_app(|app| Ok(app.native().cast.output_enabled))?;
            if !enabled {
                if output.is_none() && host_only::take_up(id)? {
                    continue;
                }
                let had_output = output.is_some();
                if let Some(mut previous) = output.take() {
                    trace.ended(previous.id, EndedBy::Manual);
                    // Stop is best effort: a receiver fault must not revoke the room.
                    if !endpoint.is_closed() {
                        let _ = record(trace, connection, Some(previous.id), soap(client.stop(cancel)).await);
                    }
                    if let Some(live) = previous.live.take() { live.stop().await; }
                    endpoint.clear_generation();
                    trace.complete_output(previous.id, Default::default());
                    if let Some((_, stopping, _)) = &prefetched { stopping.store(true, Ordering::Release); }
                    let _ = take_prefetch(&mut prefetched, cancel).await;
                } else if leftover.take().is_some() && !endpoint.is_closed() {
                    let _ = record(trace, connection, None, soap(client.stop(cancel)).await);
                    attempted_output = false;
                }
                early = Default::default();
                // A paused owner can hold a newer seek without ever having a
                // producer. Publish it once, in the same lock that drops ownership.
                with_app(|app| {
                    let s = &mut app.native().cast;
                    // An output retired above hands back even if the user turned
                    // it on again meanwhile. The next start takes its position.
                    if s.operation != id || cancel.is_cancelled() || s.handoff.retiring() || (s.output_enabled && !had_output) {
                        return Ok(());
                    }
                    let held = s.owns_playback && s.paused && !had_output;
                    let generation = s.playback_generation;
                    s.phase = Phase::Active;
                    s.owns_playback = false;
                    s.l1 = false;
                    s.composited = None;
                    s.composite_fallback = None;
                    if had_output || held {
                        s.control = None;
                    }
                    s.control_busy = s.output_enabled || matches!(s.control, Some(Control::Probe));
                    s.volume_host_gain = false;
                    s.observation_sequence = s.observation_sequence.saturating_add(1);
                    if had_output || (held && app.is_current_program(generation)) {
                        hand_back_local(app, id)?;
                    }
                    app.native().revision += 1;
                    Ok(())
                })?;
                // Keep the connection/room lease, but do not monitor the receiver
                // while output is off. Restart detects a receiver that went away.
                tokio::time::sleep(Duration::from_millis(30)).await;
                continue;
            }
            // A paused connection may own playback without a producer.
            // Re-enabling DLNA must first claim the local position below.
            if lost_endpoint {
                check_endpoint(&endpoint, cancel)?;
            }
            if output.is_none() {
                drain_http(trace, &mut events, &output_ids, None);
                let PictureDispatch::Ready(start) = with_picture_dispatch(id, None, |app| {
                    let input = app.current_program()?;
                    check_session(&input, session_generation)?;
                    let ready = input.current_item.as_ref().filter(|item| item.cache_status == "ready");
                    let s = &mut app.native().cast;
                    if s.operation != id || cancel.is_cancelled() { return Err(error("cancelled")); }
                    if ready.is_none() {
                        if s.phase != Phase::Active || s.owns_playback || s.control_busy || s.playback_generation != input.playback_generation {
                            reserve_program(s, input.playback_generation, false);
                            app.native().revision += 1;
                        }
                        return Ok(None);
                    }
                    if matches!(s.control, Some(Control::Probe)) {
                        return Ok(None);
                    }
                    if (paused_switch || matches!(entry, EnteredBy::Initial | EnteredBy::Reconnect)) && s.paused && s.owns_playback {
                        if s.playback_generation != input.playback_generation {
                            entry = EnteredBy::ManualSelect;
                        } else {
                            match s.control.take() {
                                None => return Ok(None),
                                Some(Control::Play) => {
                                    s.paused = false;
                                    s.control_busy = true;
                                    let start = ((input.playback_generation, s.position), false);
                                    app.native().revision += 1;
                                    return Ok(Some(start));
                                }
                                Some(Control::Next) => {
                                    advance_locked(app, input.playback_generation)?;
                                    paused_switch = false;
                                    entry = EnteredBy::ManualNext;
                                    return Ok(None); // re-read the new head and its cache status
                                }
                                Some(Control::ProgramChanged) => entry = EnteredBy::ManualSelect,
                                Some(command) => {
                                    // No receiver output exists to seek or reconfigure.
                                    if let Control::Seek(target) = command {
                                        s.position = target;
                                        s.handback_position = None;
                                    }
                                    s.control_busy = false;
                                    app.native().revision += 1;
                                    return Ok(None);
                                }
                            }
                        }
                    }
                    let snap = app.native_snapshot(true)?;
                    let s = &mut app.native().cast;
                    let take_local_position = !s.owns_playback;
                    let reopening = take_local_position && s.connected && s.control_busy
                        && !s.handoff.restarting && !s.self_test_handoff_active;
                    s.owns_playback = true; s.control_busy = true; s.resume = None;
                    s.paused = take_local_position && super::local_paused(s, &snap);
                    let position = if take_local_position { super::local_position(s, &snap) } else { 0.0 };
                    bind_program(s, &input, position);
                    if reopening && s.paused {
                        // Capture the pending handback before retiring its Web controls.
                        s.clear_published_resume();
                        s.receiver_state = None;
                        s.delivered = false;
                        app.native_clear_output_controls();
                        hold_without_output(app);
                        app.native_cast_observation(id, input.playback_generation)?;
                        paused_switch = true;
                        return Ok(None);
                    }
                    let start = ((input.playback_generation, s.position), s.paused);
                    app.native().revision += 1;
                    Ok(Some(start))
                })? else { continue; };
                let Some((position, paused)) = start else {
                    if leftover.is_some() && with_app(|app| Ok(!app.native().cast.owns_playback))? {
                        leftover = None;
                        attempted_output = false;
                        let _ = record(trace, connection, None, soap(client.stop(cancel)).await);
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    continue;
                };
                paused_switch = false;
                fed = std::mem::replace(&mut attempted_output, true);
                failure_stage = "media_preparation";
                let cached = take_prefetch(&mut prefetched, cancel).await;
                // A selection while waiting for cache can replace the reserved head.
                if let Some((generation, _)) = &auto_successor {
                    entry = if *generation == position.0 { EnteredBy::AutoAdvance } else { EnteredBy::ManualSelect };
                }
                output = start_output(OutputContext { playing_live_seek: false, entry, context, id, client: &client,
                    endpoint: &endpoint, files: files.clone(), trace, connection, cancel, stop },
                    session_generation, position, None, cached).await?;
                let superseded = leftover.take().is_some();
                let Some(started) = &output else {
                    attempted_output = false;
                    if superseded {
                        let _ = record(trace, connection, None, soap(client.stop(cancel)).await);
                    }
                    continue;
                };
                drop(auto_successor.take());
                entry = EnteredBy::Restart;
                update(id, |s| {
                    s.control = s.control.take().or((paused && started.playback_generation == position.0).then_some(Control::Pause));
                    s.control_busy = s.control.is_some();
                });
                monitor = TransportMonitor::default(); poll_failures = 0;
                position_faults = 0;
                position_retry_at = None;
                next_poll = Instant::now();
                last_response = Since::now(); stopped = 0; recovery = None;
            }
            if receiver_silent(last_response.elapsed(), poll_failures) {
                let since = recovery.get_or_insert(last_response.later(RECEIVER_SILENCE));
                update(id, |s| { s.phase = Phase::Recovering; s.error_code = Some("cast_receiver_unreachable".into()); });
                if since.elapsed() >= RECOVERY_WINDOW { trace.end_mechanism(EndMechanism::ReceiverSilent); return Err(error("cast_receiver_unreachable")); }
            }
            let out = output.as_mut().unwrap();
            if let Some(live) = &mut out.live {
                failure_stage = "media_pipeline";
                if let Err(producer_error) = live.check().await {
                    // accept() can fail between the loop check and the
                    // producer waking up with a cancelled stream. Re-enter
                    // the closed-endpoint path, including a confirmed pause.
                    if endpoint.is_closed() { continue; }
                    return Err(producer_error);
                }
            }
            output_ids.insert(out.generation, out.id);
            drain_http(trace, &mut events, &output_ids, Some((id, out)));
            // Let a test change the picture after wants_show, outside the app lock.
            #[cfg(test)]
            while TEST_HOLD_PURE_DISPATCH.load(Ordering::Acquire) {
                TEST_PURE_DISPATCH_HELD.store(true, Ordering::Release);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let dispatch = with_picture_dispatch(id, None, |app| {
                Ok((
                    app.current_program()?,
                    app.native().cast.control.take(),
                    app.native().cast.mode,
                    app.native().cast.playback_generation,
                ))
            })?;
            let PictureDispatch::Ready((snap, mut control, mode, audio_generation)) = dispatch else {
                continue;
            };
            let pause = live_pause::Session {
                id, connection, client: &client, endpoint: &endpoint, trace, cancel, renderer: &renderer,
            };
            if out.hold.is_some() && control.is_none() && pause.tick(out).await? {
                control = Some(Control::Play);
                update(id, |s| s.control_busy = true);
            }
            // An L1 track switch keeps the program. The producer adopts it when
            // it renders the track (or nothing is streaming: Play rebuilds);
            // any other cached variant restarts the stream at the position.
            let mut track_restart = false;
            if out.l1
                && snap.playback_generation == audio_generation
                && let Some(item) = snap.current_item.as_ref().filter(|i|
                    i.item_incarnation_id == out.item.item_incarnation_id
                    && i.artifact_set_id == out.item.artifact_set_id) {
                if out.live.as_ref().is_none_or(|live| live.tracks.contains(&item.selected_audio_variant_id)) {
                    if out.playback_generation != snap.playback_generation {
                        out.end_progress = EndProgress::default();
                        out.last_poll_start = None;
                    }
                    out.item.selected_audio_variant_id = item.selected_audio_variant_id.clone();
                    out.playback_generation = snap.playback_generation;
                } else {
                    track_restart = true;
                }
            }
            if track_restart {
                control = Some(Control::Restart);
                update(id, |s| s.control_busy = true);
            } else if snap.current_item.as_ref().is_none_or(|i| {
                i.item_incarnation_id != out.item.item_incarnation_id
                    || i.artifact_set_id != out.item.artifact_set_id
                    || i.selected_audio_variant_id != out.item.selected_audio_variant_id
            }) || snap.playback_generation != out.playback_generation
            {
                check_session(&snap, session_generation)?;
                control = Some(Control::ProgramChanged);
                update(id, |s| s.control_busy = true);
            }
            let switch_early = with_app(|app| {
                let s = &app.native().cast;
                Ok((s.early_enabled(), s.early.revision))
            })?;
            match early.drive(&pause, context, out, &mut control, switch_early, snap.next_item.is_some()).await? {
                early_switch::Step::Normal => {}
                early_switch::Step::Wait => {
                    // The driver watches the receiver itself during the gap.
                    last_response = Since::now();
                    poll_failures = 0;
                    stopped = 0;
                    next_poll = last_response.at;
                    continue;
                }
                early_switch::Step::Advanced { ready, owed } => {
                    // Nothing on the receiver ended by itself, so there is no
                    // gap after its end to observe.
                    auto_successor = Some((
                        out.playback_generation.saturating_add(1),
                        CancellationToken::new().drop_guard(),
                    ));
                    if let Some(live) = out.live.take() { live.stop().await; }
                    endpoint.clear_generation();
                    attempted_output = ready || owed;
                    leftover = output.take().filter(|_| ready).map(|old| old.track);
                    retire_prefetch(&mut prefetched, cancel).await?;
                    continue;
                }
            }
            let rebuild_seek = early.take_rebuild();
            // File delivery renders pitch, delay and track into the file. A
            // differing Host setting regenerates it at the current position
            // once it has settled; a paused output regenerates on Play.
            let mut dsp_stale = false;
            // A settled DSP edit restarts with these settings (start_output).
            let mut settings_restart = None;
            if mode == Mode::File
                && out.l1
                && let Some(baked) = out.baked.clone()
            {
                // Nobody waits for a new file of a song that is over.
                let wanted = with_app(|app| {
                    let over = app.native().cast.song_over();
                    Ok(media::Baked::current(app, &out.item).filter(|_| !over))
                })?;
                match wanted.filter(|wanted| *wanted != baked) {
                    None => out.regenerate = None,
                    Some(wanted) => {
                        dsp_stale = true;
                        let settled = out.regenerate.as_ref().is_some_and(|(seen, since)| {
                            *seen == wanted && since.elapsed() >= REGENERATE_SETTLE
                        });
                        if out.regenerate.as_ref().is_none_or(|(seen, _)| *seen != wanted) {
                            out.regenerate = Some((wanted, Instant::now()));
                        } else if settled && control.is_none() && !out.paused {
                            control = Some(Control::Restart);
                            settings_restart = Some(SettingsRestart {
                                started: Some(Instant::now()),
                            });
                            update(id, |s| s.control_busy = true);
                        }
                    }
                }
            }
            let regenerating = dsp_stale && !out.paused;
            if regenerating != out.regenerating {
                out.regenerating = regenerating;
                update(id, |s| s.file_regenerating = regenerating);
            }
            if let Some(control) = control {
                if matches!(control, Control::Play) && out.paused && out.hold.is_some()
                    && pause.play(out, false).await?
                {
                    monitor = TransportMonitor::default();
                    last_response = Since::now();
                    next_poll = last_response.at;
                    stopped = 0;
                    poll_failures = 0;
                    update(id, |s| s.control_busy = s.control.is_some());
                    continue;
                }
                if !matches!(control, Control::Probe) {
                    if !matches!(control, Control::Pause) || out.live.is_none() {
                        out.consumption.reset();
                    }
                    update(id, |s| s.file_sample = None);
                    out.reopen.pending = None;
                }
                match control {
                    Control::FileTrack { playback_generation, variant } => {
                        failure_stage = "control";
                        update(id, |s| s.switching_track = true);
                        let result = replace_file_track(
                            &OutputContext { playing_live_seek: false, entry: EnteredBy::Restart, context, id, client: &client, endpoint: &endpoint,
                                files: files.clone(), trace, connection, cancel, stop },
                            out, playback_generation, &variant,
                        ).await;
                        update(id, |s| s.switching_track = false);
                        result?;
                        last_response = Since::now();
                        if out.tail_start.near_end() { next_poll = last_response.at; }
                    }
                    Control::Probe => { query_capabilities(&client,id,trace,connection,Some(out.id),cancel).await; }
                    Control::Pause if out.paused => {}
                    Control::Play if !out.paused => {}
                    Control::Pause if out.live.is_some() => {
                        pause.pause(out, false, None).await?;
                        last_response = Since::now();
                        poll_failures = 0;
                        stopped = 0;
                        next_poll = last_response.at;
                    }
                    // Play with stale file settings rebuilds (the arm below).
                    Control::Pause | Control::Play
                        if mode == Mode::File
                            && !(dsp_stale && matches!(control, Control::Play)) =>
                    {
                        let pause = matches!(control, Control::Pause);
                        let action = if pause {
                            soap(client.pause(cancel)).await
                        } else {
                            soap(client.play(cancel)).await
                        };
                        match record(trace, connection, Some(out.id), action) {
                            Ok(()) => {
                                last_response = Since::now();
                                poll_failures = 0;
                                out.paused = pause;
                                out.end_progress = EndProgress::default();
                                out.clock_running = !pause;
                                let (previous_start, previous_began) = (out.start, out.began);
                                out.start = with_app(|app| Ok(app.native().cast.position))?;
                                if pause {
                                    let position = bounded_position(
                                        previous_start + previous_began.elapsed().as_secs_f64(),
                                        out.duration,
                                    );
                                    out.tail_start.hold(position, out.duration, Instant::now());
                                } else {
                                    // The TV may have sought while paused.
                                    out.loss_anchor = out.start;
                                    out.tail_start.resume(Instant::now());
                                }
                                out.began = Instant::now();
                                update(id, |s| {
                                    s.paused = pause;
                                    s.receiver_state =
                                        Some(if pause { "paused" } else { "playing" });
                                });
                            }
                            Err(e) => {
                                update(id, |s| s.error_code = Some(e.code));
                            }
                        }
                    }
                    // A seek invalidates the retained bytes. Keep the target
                    // for the normal rebuild on Play.
                    Control::Seek(position) if mode == Mode::Live && out.paused && !rebuild_seek => {
                        pause.rebuild(out, "seek").await?;
                        out.live_handback = LiveHandback::default();
                        out.start = position;
                        update(id, |s| s.position = position);
                    }
                    // A growing L1 file starts at its keyframe origin: seek the
                    // receiver within it; an earlier target rebuilds (below).
                    // After an automatic Pause only a new start resumes the song.
                    Control::Seek(position) if mode == Mode::File && position >= out.receiver_origin && !rebuild_seek => {
                        endpoint.reset_file_pacing(out.generation);
                        match record(
                            trace,
                            connection,
                            Some(out.id),
                            soap(client.seek(Duration::from_secs_f64(position - out.receiver_origin), cancel)).await,
                        ) {
                            Ok(()) => {
                                last_response = Since::now();
                                poll_failures = 0;
                                out.seek_settles = Instant::now() + Duration::from_secs(4);
                                out.last_position = None;
                                out.receiver_position = None;
                                out.loss_anchor = position;
                                out.end_progress = EndProgress::default();
                                out.position_advanced = Instant::now();
                                out.start = position;
                                out.began = Instant::now();
                                out.tail_start.anchor(position, out.duration, out.began);
                                update(id, |s| s.position = position);
                            }
                            Err(_) => {
                                update(id, |s| s.error_code = Some("cast_seek_unsupported".into()));
                            }
                        }
                    }
                    // A playing live seek restarts the producer at the target;
                    // the new stream reports its actual keyframe origin.
                    Control::Next | Control::ProgramChanged | Control::Restart | Control::Play | Control::Pause | Control::Seek(_) => {
                        let next = matches!(control, Control::Next | Control::ProgramChanged);
                        let retain_pause = matches!(control, Control::Restart | Control::Seek(_)) && out.paused;
                        let playing_live_seek = matches!(control, Control::Seek(_))
                            && out.live.is_some() && !out.paused && mode == Mode::Live;
                        // New file settings: a settled edit while playing, or Play
                        // after an edit made while paused (no compensation then).
                        let settings = match control {
                            Control::Restart => settings_restart,
                            Control::Play if dsp_stale => Some(SettingsRestart { started: None }),
                            _ => None,
                        };
                        let position = if let Control::Seek(target) = control {
                            target
                        } else if next {
                            if matches!(control, Control::Next) { advance(id, out.playback_generation)?; }
                            0.0
                        } else {
                            with_app(|app| Ok(app.native().cast.position))?
                        };
                        if let Some(live) = out.live.take() {
                            live.stop().await;
                        }
                        entry = match control {
                            Control::Next => EnteredBy::ManualNext,
                            Control::ProgramChanged => EnteredBy::ManualSelect,
                            _ => EnteredBy::Restart,
                        };
                        trace.ended(out.id, if next { EndedBy::Manual } else { EndedBy::Interrupted });
                        trace.complete_output(out.id, Default::default());
                        endpoint.clear_generation();
                        output = None;
                        if let Some((key, stopping, _)) = &prefetched
                            && (!next || !with_app(|app| Ok(app.current_program()?.current_item
                                .is_some_and(|item| item.cache_status == "ready" && media_key(&item) == *key)))?) {
                            stopping.store(true, Ordering::Release);
                        }
                        #[cfg(test)]
                        while TEST_HOLD_RESTART.load(Ordering::Acquire) {
                            TEST_RESTART_HELD.store(true, Ordering::Release);
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                        let cached = take_prefetch(&mut prefetched, cancel).await;
                        fed = true;
                        failure_stage = "media_preparation";
                        output = start_output(
                                OutputContext {
                                    playing_live_seek,
                                    entry,
                                    context,
                                    id,
                                    client: &client,
                                    endpoint: &endpoint,
                                    files: files.clone(),
                                    trace,
                                    connection,
                                    cancel,
                                    stop,
                                },
                                session_generation,
                                (snap.playback_generation, position),
                                settings,
                                if next { cached } else { None },
                            )
                            .await?;
                        if output.is_none() {
                            // A receiver may have buffered the entire old file. Clearing its
                            // URI locally cannot stop that song while the new one is pending.
                            let _ = record(trace, connection, None, soap(client.stop(cancel)).await);
                            attempted_output = false;
                            continue;
                        }
                        entry = EnteredBy::Restart;
                        if retain_pause {
                            update(id, |s| {
                                s.control = Some(Control::Pause);
                                s.control_busy = true;
                            });
                        }
                        monitor = TransportMonitor::default();
                        position_faults = 0;
                        position_retry_at = None;
                        poll_failures = 0;
                        last_response = Since::now();
                        stopped = 0;
                        recovery = None;
                    }
                }
                update(id, |s| s.control_busy = s.control.is_some());
                continue;
            }
            if prefetched.is_none()
                && mode == Mode::File
                && let Some(item) = snap
                    .next_item
                    .as_ref()
                    .filter(|i| i.cache_status == "ready")
            {
                let pre_stop = Arc::new(AtomicBool::new(false));
                prefetched = Some((
                    media_key(item),
                    pre_stop.clone(),
                    // Next songs usually start with neutral settings; a
                    // mismatch is rendered on demand when the song starts.
                    media::file(context.clone(), files.clone(), item.clone(), media::Baked::neutral(item), 0.0, false, false, pre_stop),
                ));
            }
            next_poll = out.tail_start.next_poll(next_poll, out.last_poll_start, out.seek_settles);
            if Instant::now() >= next_poll {
                let resuming = out.hold.as_ref().is_some_and(live_pause::Hold::resuming);
                next_poll = Instant::now() + if resuming { Duration::from_millis(250) } else { Duration::from_secs(2) };
                out.tail_start.polled();
                let poll_limit = || out.hold.as_ref().map_or(MONITOR_TIMEOUT, live_pause::Hold::poll_limit);
                // T2 retains its 5s per-request bound. The session gives a
                // monitor RPC and a command 4s. Check pending commands every
                // 20ms; dropping a poll future aborts its HTTP request.
                let poll_started = Instant::now();
                let mut candidate = monitor.clone();
                let sample = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    _ = command_pending(id) => { next_poll = Instant::now(); continue; },
                    _ = early.due() => { next_poll = Instant::now(); continue; },
                    result = tokio::time::timeout(poll_limit(), candidate.poll(&client, cancel)) =>
                        result.unwrap_or_else(|_| candidate.timed_out()),
                };
                let transport_observed_at = Instant::now();
                if sample.state == Some(TransportState::Playing) {
                    out.live_handback.playing(transport_observed_at);
                }
                // Snapshot at the transport reply. A paired position query
                // can time out after the live reader is already gone.
                let live_write = if mode == Mode::Live && !out.paused && !out.intentional_stop {
                    endpoint.live_write_marker(out.generation)
                } else { None };
                let transport_failed = matches!(sample.decision, MonitorDecision::TransientFailure | MonitorDecision::Disconnected);
                // Back off routine clock reads, never the ownership check
                // on a possible end of song.
                let terminal = matches!(sample.state, Some(TransportState::Stopped | TransportState::NoMedia));
                let mut verified = false;
                let mut track_label = None;
                let position_read = if !transport_failed && !out.intentional_stop
                    && (terminal || position_retry_at.is_none_or(|at| Instant::now() >= at))
                {
                    let result = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => break,
                        _ = command_pending(id) => { next_poll = Instant::now(); continue; },
                        _ = early.due() => { next_poll = Instant::now(); continue; },
                        result = tokio::time::timeout(poll_limit(), out.track.position(&client, cancel)) => result,
                    };
                    let relation = result.as_ref().map(|(_, relation, _)| *relation).unwrap_or_default();
                    verified = matches!(relation, TrackRelation::Same | TrackRelation::Alias);
                    track_label = result.is_ok().then(|| relation.label());
                    let to_end = out.duration - with_app(|app| Ok(app.native().cast.position))?;
                    out.unfinished.track(trace, out.id, verified, out.track.other, sample.state, to_end);
                    if !observe_track(id, out.generation, relation, &client, &mut out.track, cancel).await {
                        out.lose_sight();
                        endpoint.take_file_reopen(out.generation);
                        update(id, |s| s.file_sample = None);
                        continue;
                    }
                    Some(result.map(|(op, _, handback)| (op, handback)))
                } else {
                    None
                };
                monitor = candidate;
                network_diagnostics::observe(id,
                    sample.operation.as_ref().and_then(|op| op.stages.first()),
                    sample.operation.is_none() && sample.decision == MonitorDecision::TransientFailure);
                if let Some(op) = &sample.operation {
                    trace.record_operation(Some(connection), Some(out.id), op);
                }
                let mut reply = (!transport_failed && sample.operation.is_some()
                    && sample.decision != MonitorDecision::Cancelled).then(|| Since::at(transport_observed_at));
                let old_position = with_app(|app| Ok(app.native().cast.position))?;
                // The receiver can stop between the two answers: it says that it
                // plays, and its clock is back at zero. That would forget the
                // last seconds that it was seen in, and with them the end of the
                // song. Ask once more instead of judging by such a pair, except in
                // a pause: there it is news that the receiver plays.
                let clock = position_read.as_ref().and_then(|read| read.as_ref().ok())
                    .and_then(|(op, handback)| match (&op.result, handback) {
                        // Without a usable length its clock can still be right.
                        (_, Some(relative)) => Some(*relative),
                        (Ok(info), None) => Some(info.position.unwrap_or_default()),
                        _ => None,
                    });
                let fell = !out.paused && out.hold.is_none() && !out.intentional_stop
                    && matches!(sample.state, Some(TransportState::Playing | TransportState::Transitioning))
                    && clock.is_some_and(|clock| clock.is_zero()) && clock_ran == Some(out.generation);
                asked_again = fell && !asked_again;
                if asked_again {
                    let mut poll = observed_poll(out.id, &sample, out.seen_playing, out.intentional_stop);
                    if let Some(Ok((op, handback))) = &position_read {
                        trace.record_operation(Some(connection), Some(out.id), op);
                        poll.receiver_position_s = handback.or_else(|| op.result.as_ref().ok()?.position)
                            .map(|relative| out.receiver_origin + relative.as_secs_f64());
                        poll.duration_error = handback.map(|_| "invalid_time");
                    }
                    poll.asked_again = true;
                    poll.elapsed_ms = poll_started.elapsed().as_millis() as u64;
                    trace.transport_poll(poll);
                    last_response = Since::now();
                    next_poll = last_response.at;
                    continue;
                }
                if let Some(clock) = clock {
                    clock_ran = (!clock.is_zero()).then_some(out.generation);
                }
                // Do not apply even the transport clock until this poll's
                // TrackURI has been checked against the published generation.
                let mut poll = observed_poll(out.id, &sample, out.seen_playing, out.intentional_stop);
                poll.track = track_label;
                let poll_interval = out.last_poll_start.replace(poll_started)
                    .map_or(Duration::from_secs(2), |previous| poll_started.duration_since(previous));
                let mut position_failed = false;
                let mut end_duration = EndDuration::select(out.duration, out.receiver_duration);
                let previous = out.receiver_position.map(|p| p - out.receiver_origin);
                let mut measured_now = None;
                let mut handback_only = None;
                let mut without_length = None;
                let mut terminal_reset = true;
                if let Some(result) = position_read {
                    if position_retry_at.is_some() {
                        position_retry_at = Some(poll_started + POSITION_RETRY);
                    }
                    if sample.decision == MonitorDecision::Disabled && sample.operation.is_none() {
                        // Some receivers only implement the position read.
                        network_diagnostics::observe(id, result.as_ref().ok().and_then(|(op, _)| op.stages.first()), result.is_err());
                    }
                    match result {
                        Ok((op, handback)) => {
                            if !op.result.as_ref().is_err_and(|e| e.is_network() || e.is_cancelled()) {
                                reply = Some(Since::now());
                            }
                            trace.record_operation(Some(connection), Some(out.id), &op);
                            if let Some(relative) = handback {
                                poll.duration_error = Some("invalid_time");
                                let relative = relative.as_secs_f64();
                                poll.receiver_position_s = Some(out.receiver_origin + relative);
                                without_length = Some(relative);
                                if !terminal {
                                    // The limit of an intact reply. A time past the end
                                    // would hand the song back as finished.
                                    handback_only = measured_position(Some(relative), out.receiver_origin, end_duration.position_limit, false, None);
                                }
                            } else {
                                poll.position_error = op.result.as_ref().err().map(|e| e.code.as_str());
                            }
                            match op.result {
                                Ok(info) => {
                                    position_faults = 0;
                                    position_retry_at = None;
                                    if let Some(d) = info.duration.filter(|d| !d.is_zero()) {
                                        let duration = d.as_secs_f64() + out.receiver_origin;
                                        out.receiver_duration = Some(duration);
                                        end_duration = EndDuration::select(out.duration, out.receiver_duration);
                                        update(id, |s| s.duration = duration);
                                    }
                                    let position = info.position.map(|p| p.as_secs_f64());
                                    // Preserve a terminal RelTime reset in diagnostics, independently
                                    // of the retained source position used by end detection.
                                    poll.receiver_position_s = position.map(|p| if terminal && p == 0.0 { 0.0 } else { out.receiver_origin + p });
                                    let measured = measured_position(position, out.receiver_origin, end_duration.position_limit, terminal, out.receiver_position);
                                    // A zero RelTime can mean an unavailable clock, even when its
                                    // output origin is positive. Keep the last nonzero observation.
                                    if let Some(measured) = measured
                                        && position.is_some_and(|relative| relative > 0.0)
                                    {
                                        out.receiver_position = Some(measured);
                                    }
                                    if terminal {
                                        terminal_reset = position.is_none_or(|p| p == 0.0);
                                        // For ending a song, use the terminal sample itself.
                                        // The monotonic display can keep a higher prior position.
                                        measured_now = position.filter(|p| *p > 0.0)
                                            .and_then(|p| measured_position(Some(p), out.receiver_origin, end_duration.position_limit, false, None));
                                    } else {
                                        measured_now = measured;
                                    }
                                    poll.position_advanced = position.zip(out.last_position).map(|(p, old)| p > old);
                                    let duration = out.receiver_duration.unwrap_or(out.duration);
                                    poll.position_duration_ratio = measured.filter(|_| duration > 0.0).map(|p| p / duration);
                                    let advances = position.is_some_and(|p| out.last_position.is_none_or(|old| p > old));
                                    if advances { out.position_advanced = Instant::now(); }
                                    let usable = if terminal && position.is_none_or(|p| p == 0.0) {
                                        // A STOPPED reset cannot make a stagnant reading reliable again.
                                        out.position_usable && measured.is_some()
                                    } else {
                                        measured.is_some() && position.is_some_and(|p| p > 0.0 || info.duration.is_some_and(|d| !d.is_zero()))
                                            && (out.paused || out.position_advanced.elapsed() < Duration::from_secs(4))
                                    };
                                    out.last_position = position;
                                    out.position_usable = usable;
                                    if let Some(p) = measured && (usable || terminal && p >= old_position)
                                        && out.hold.is_none() && !out.intentional_stop {
                                        update(id, |s| s.position = bounded_position(p, s.duration));
                                        if advances { out.start = p; out.began = Instant::now(); }
                                    }
                                }
                                Err(e) if e.is_network() => { position_failed = true; position_faults = 0; }
                                Err(e) if !e.is_cancelled() => {
                                    // Malformed timestamps can recover at any point in a song.
                                    // Repeated action/protocol faults back off position reads.
                                    position_faults = match (e.upnp_code, e.code) {
                                        (Some(401), _) => 3,
                                        (_, ErrorCode::Policy(PolicyError::InvalidTime)) => 0,
                                        _ => position_faults.saturating_add(1),
                                    };
                                    if position_faults >= 3 {
                                        position_retry_at = Some(Instant::now() + POSITION_RETRY);
                                    }
                                    out.position_usable = false;
                                },
                                _ => {},
                            }
                        }
                        Err(_) => { poll.position_error = Some("timeout"); position_failed = true; position_faults = 0; }
                    }
                }
                // Silence excludes waits for AppState. Handback uses the
                // actual reply instant, never the adjusted silence duration.
                if let Some(response) = reply {
                    last_response = response;
                }
                let replied_at = reply.map(|response| response.at);
                // Read the same clock that paces the stream, outside AppState.
                // It is zero until the first body write and freezes on Pause.
                if !out.paused && let Some(live) = &out.live {
                    let age = live.stream.clock().0;
                    // A timed-out position query can finish well after PLAYING.
                    out.live_handback.body_elapsed = Some(if replied_at == Some(transport_observed_at) {
                        age.saturating_sub(transport_observed_at.elapsed())
                    } else { age });
                }
                // A broken TrackDuration does not make a confirmed clock wrong.
                // One that began anew names too little: it can show the end, but never that the song is not there yet.
                let confirmed = without_length.filter(|_| mode == Mode::Live)
                    .and_then(|relative| out.live_handback.for_ending(relative, verified, out.receiver_origin))
                    .filter(|p| !out.live_handback.anew || end_duration.in_tail(*p));
                let ending = measured_now.or(confirmed);
                if terminal && confirmed.is_some() {
                    // It stopped where it says. What it would have reached since is no end.
                    terminal_reset = false;
                }
                if suppress.load(Ordering::Acquire){continue;}
                // Freeze on the observation, before reading position or applying
                // the fallback clock. Keep the last credible position when a TV
                // resets RelTime on STOPPED; never add recovery time to resume.
                if let Some(state) = sample.state {
                    let running = clock_after_observation(out.clock_running, state);
                    if running != out.clock_running {
                        out.start = old_position;
                        out.began = Instant::now();
                    }
                    out.clock_running = running;
                }
                end_duration.source = end_duration.source_for(out.receiver_position);
                let mut tail_paused = false;
                if !terminal {
                    let settled = ending.filter(|_| !out.intentional_stop && !out.paused
                        && transport_observed_at >= out.seek_settles
                        && (confirmed.is_some() || out.last_position.is_some_and(|relative| relative > 0.0)));
                    let tail = settled.filter(|p| end_duration.in_tail(*p));
                    // Nobody can tell whether the receiver or a person did it,
                    // so it ends nothing. Its first reading is kept as evidence.
                    tail_paused = tail.is_some() && sample.state == Some(TransportState::Paused);
                    out.end_progress.wait.observe(sample.state, settled, &end_duration, transport_observed_at);
                    let playing = tail.filter(|_| sample.state == Some(TransportState::Playing));
                    out.end_progress.tail.observe(playing, transport_observed_at);
                }
                let tail_playing = !terminal && out.end_progress.tail.count > 0;
                let tail_waiting = !terminal && out.end_progress.wait.there();
                let near_end = terminal || tail_playing || tail_waiting || tail_paused;
                if near_end {
                    poll.end_duration_source = Some(end_duration.source);
                }
                if !terminal && (out.paused || out.intentional_stop) {
                    out.end_progress = EndProgress::default();
                } else if !terminal {
                    out.end_progress.observe(sample.state, ending, Instant::now());
                }
                out.unfinished.clock(trace, out.id, out.end_progress.sender_clock_gap, sample.state, old_position);
                if mode == Mode::File {
                    let reopened = endpoint.take_file_reopen(out.generation);
                    let playing = sample.state == Some(TransportState::Playing)
                        && !out.paused && !out.intentional_stop && transport_observed_at >= out.seek_settles;
                    if playing && reopened && previous.is_some_and(|p| p >= 15.0) {
                        poll.file_reopen = Some("from_zero");
                    }
                    if !playing || !verified {
                        out.reopen.pending = None;
                    } else if let Some(relative) = out.reopen.observe(reopened, previous,
                        measured_now.map(|p| p - out.receiver_origin), transport_observed_at)
                    {
                        let target = out.receiver_origin + relative;
                        let queued = update(id, |s| {
                            if s.generation != out.generation || s.playback_generation != out.playback_generation
                                || !s.output_enabled || s.room_held() || s.paused || s.control.is_some()
                                || s.cancel.is_cancelled() || s.seek_unreliable {
                                return false;
                            }
                            s.control = Some(Control::Seek(target));
                            s.control_busy = true;
                            true
                        });
                        if queued == Some(true) {
                            out.reopen.attempted = true;
                            poll.file_reopen = Some("seek_queued");
                        }
                    }
                }
                poll.receiver_duration_s = out.receiver_duration;
                poll.host_duration_s = (out.duration > 0.0).then_some(out.duration);
                poll.elapsed_ms = poll_started.elapsed().as_millis() as u64;
                trace.transport_poll(poll.clone());
                let (own_position, position_error) =
                    (poll.receiver_position_s, poll.position_error.or(poll.duration_error));
                // A healthy transport with missing/constant position is not an
                // unreachable receiver. Use the actual keyframe clock for live.
                // Keep the last observed file position while valid positive
                // RelTime samples repeat. Do not run ahead of a stuck TV.
                let file_clock = mode == Mode::File && out.consumption.clock_advanced && measured_now.is_some()
                    && out.last_position.is_some_and(|t| t > 0.0);
                if !transport_failed && out.clock_running && !out.paused && !out.position_usable && !file_clock {
                    let elapsed = estimated_elapsed(out.began, Instant::now(), out.live_handback.body_elapsed);
                    update(id, |s| s.position = bounded_position(out.start + elapsed.as_secs_f64(), s.duration));
                }
                if transport_failed || (sample.decision == MonitorDecision::Disabled && position_failed) {
                    poll_failures = poll_failures.saturating_add(1);
                } else {
                    poll_failures = 0;
                }
                if sample.state == Some(TransportState::Paused) && early.undo_late(&pause, out, verified).await? {
                    let position = with_app(|app| Ok(measured_now.unwrap_or(app.native().cast.position)))?;
                    out.tail_start.hold(position, out.duration, transport_observed_at);
                    out.tail_start.resume(Instant::now());
                    next_poll = Instant::now();
                    continue;
                }
                if let Some(state) = sample.state {
                    // Hardware controls are observations too: the receiver, not
                    // the last submitted API command, owns the pause state.
                    if mode == Mode::Live && !out.intentional_stop {
                        if pause.observe(out, state, measured_now, verified).await? {
                            update(id, |s| {
                                s.control = s.control.take().or(Some(Control::Play));
                                s.control_busy = true;
                            });
                            continue;
                        }
                    } else if !out.intentional_stop && matches!(state, TransportState::Playing | TransportState::Paused)
                        && out.paused != (state == TransportState::Paused)
                    {
                        out.paused = state == TransportState::Paused;
                        if out.paused { out.end_progress = EndProgress::default(); }
                        out.start = with_app(|app| Ok(app.native().cast.position))?;
                        out.began = Instant::now();
                        update(id, |s| s.paused = out.paused);
                    }
                    trace.transport(
                        out.id,
                        state,
                        Some(with_app(|app| Ok(app.native().cast.position))? > old_position),
                    );
                    update(id, |s| {
                        s.receiver_state = Some(transport_label(state))
                    });
                    if state == TransportState::Playing {
                        out.seen_playing = true;
                        stopped = 0;
                    }
                    if !out.intentional_stop {
                        let reading = measured_now.filter(|_| out.last_position.is_some_and(|p| p > 0.0)).or(confirmed);
                        if out.paused {
                            let position = with_app(|app| Ok(reading.unwrap_or(app.native().cast.position)))?;
                            out.tail_start.hold(position, out.duration, transport_observed_at);
                        } else {
                            out.tail_start.observe(state, reading, transport_observed_at);
                        }
                    }
                    if near_end && (tail_paused || out.hold.is_none()) {
                        let observed = sample.operation.as_ref().is_some_and(|op| op.result.as_ref().is_ok_and(|observed| *observed == state));
                        let delivery = endpoint.diagnostics();
                        let delivery_started = delivery.generation == Some(out.generation) && delivery.bytes_written > 0;
                        let delivered = delivery_started && delivery.delivery_complete;
                        let progress = (terminal && terminal_reset).then(|| out.end_progress.fresh(transport_observed_at)).flatten();
                        let tail = &out.end_progress.tail;
                        // Only a missing/reset terminal clock may borrow the last measured tail.
                        // A new positive RelTime outside the window always takes precedence.
                        let measured_tail = ending.or_else(|| {
                            (terminal && terminal_reset).then(|| tail.recent(transport_observed_at)).flatten()
                        }).filter(|p| end_duration.in_tail(*p));
                        let receiver = ending.or(measured_tail).or(progress.map(|sample| sample.position));
                        let fallback = (terminal && terminal_reset && out.receiver_position.is_none()
                            && out.end_progress.playing_recently(transport_observed_at)).then_some(old_position);
                        let attempt = diagnostics::EndAttempt {
                            poll,
                            playback_generation: out.playback_generation,
                            effective_position_s: receiver.or(fallback),
                            effective_duration_s: end_duration.endpoint(),
                            poll_interval_ms: poll_interval.as_millis() as u64,
                            delivery_started,
                            delivery_complete: delivered,
                            frozen_samples: tail.count,
                        };
                        let end = end_duration.endpoint();
                        let tail_end = (terminal && terminal_reset && out.tail_start.played_out(end)).then(|| {
                            let sent = delivered || out.tail_start.sent(delivery.tail_sent_from, out.receiver_origin, end);
                            out.tail_start.delivery(sent, delivery_started && delivery.first_get_written)
                        }).flatten();
                        let rest_sent = delivered || delivery_started
                            && tail_wait::rest_sent(delivery.tail_sent_from, out.receiver_origin, end);
                        let waited = &out.end_progress.wait;
                        let check = if !observed { Err(EndCheck::NotObserved) }
                            else if out.paused || out.intentional_stop || tail_paused { Err(EndCheck::Paused) }
                            else if !out.seen_playing { Err(EndCheck::NotSeenPlaying) }
                            else if Instant::now() < out.seek_settles { Err(EndCheck::SeekSettling) }
                            else if !delivery_started { Err(EndCheck::DeliveryIncomplete) }
                            else if terminal && measured_tail.is_some() {
                                Ok(if delivered { vec![EndGrace::TailStop] } else { vec![EndGrace::TailStop, EndGrace::DeliveryWaived] })
                            }
                            else if terminal && terminal_reset && rest_sent && waited.gave_up(transport_observed_at) {
                                Ok(vec![EndGrace::TailStop, EndGrace::TailWait])
                            }
                            else if position_failed { Err(EndCheck::PositionFailed) }
                            else if let Some(grace) = tail_end { Ok(grace) }
                            else if tail_waiting {
                                if !rest_sent { Err(EndCheck::DeliveryIncomplete) }
                                else if waited.over(transport_observed_at) { Ok(vec![EndGrace::FrozenPosition, EndGrace::TailWait]) }
                                else { Err(EndCheck::FreezePending) }
                            }
                            else if tail_playing {
                                if !delivered { Err(EndCheck::DeliveryIncomplete) }
                                else if tail.frozen(transport_observed_at) { Ok(vec![EndGrace::FrozenPosition]) }
                                else { Err(EndCheck::FreezePending) }
                            }
                            else {
                                EndPosition {
                                    receiver,
                                    playing: progress.filter(|sample| sample.continuous_playing)
                                        .map(|sample| (sample.position, sample.at)),
                                    duration: end_duration,
                                    host_fallback: fallback,
                                }.at_end(transport_observed_at, poll_interval, delivered)
                            };
                        if terminal { out.end_progress.stopped(); }
                        // Exactly one generation-checked commit path for either observation.
                        match check {
                            Err(reason) => {
                                out.unfinished.rejected(reason);
                                trace.end_attempt(attempt, Err(reason));
                            }
                            Ok(grace) => {
                                let advanced = finish_song(id, out.playback_generation);
                                if !matches!(advanced, Ok(true)) {
                                    trace.end_attempt(attempt, Err(EndCheck::FinishRejected));
                                    advanced?;
                                    continue;
                                }
                                trace.end_attempt(attempt, Ok(grace));
                                trace.receiver_end(out.id, diagnostics::ReceiverEnd::NaturalEnd);
                                early.natural(&pause, out, snap.next_item.is_some());
                                let gap = trace.begin_gap(out.id, state, cancel.child_token());
                                auto_successor = Some((out.playback_generation.saturating_add(1), observe_eof_gap(client.clone(), gap)));
                                if let Some(live) = out.live.take() { live.stop().await; }
                                endpoint.clear_generation();
                                output = None;
                                attempted_output = false;
                                retire_prefetch(&mut prefetched, cancel).await?;
                                continue;
                            }
                        }
                        if terminal && !out.intentional_stop
                            && out.tail_start.counts_stop(transport_observed_at, out.seek_settles) { stopped = stopped.saturating_add(1); }
                    }
                }
                let seen = unfinished::Seen {
                    at: transport_observed_at,
                    state: sample.state,
                    running: !out.paused && !out.intentional_stop && out.hold.is_none() && out.seen_playing
                        && transport_observed_at >= out.seek_settles,
                    position: with_app(|app| Ok(app.native().cast.position))?,
                    end: end_duration.endpoint(),
                    reading: own_position,
                    trusted: ending.is_some(),
                    position_error,
                    delivery_complete: endpoint.diagnostics().delivery_complete,
                };
                out.unfinished.poll(trace, out.id, seen);
                // An unsupported action still proves the TV answered. A skipped
                // backoff poll and ongoing HTTP delivery prove nothing.
                let paused_live = out.paused && out.live.is_some() && mode == Mode::Live;
                if let Some(at) = replied_at
                    && !out.intentional_stop
                    && (mode != Mode::Live || out.live_handback.body_elapsed.is_some_and(|age| !age.is_zero()))
                    && (paused_live || (!out.paused && (out.clock_running || measured_now.is_some()
                        || (mode == Mode::Live && handback_only.is_some()))))
                {
                    // A position timeout must neither discard a PLAYING reply
                    // nor count the subsequent wait as playback.
                    let estimate = with_app(|app| {
                        let s = &app.native().cast;
                        Ok(if mode == Mode::Live || position_failed && !out.position_usable {
                            let elapsed = estimated_elapsed(out.began, at, out.live_handback.body_elapsed);
                            bounded_position(out.start + elapsed.as_secs_f64(), s.duration)
                        } else {
                            s.position
                        })
                    })?;
                    if mode == Mode::Live {
                        if let Some(anchor) = out.live_handback.observe(
                            at, measured_now.or(handback_only), live_write, out.receiver_origin, estimate,
                        ) && !paused_live {
                            out.loss_anchor = bounded_position(anchor, out.duration);
                        }
                    } else {
                        out.loss_anchor = estimate;
                    }
                }
                let silent = receiver_silent(last_response.elapsed(), poll_failures);
                let failed = silent || stopped >= 3;
                if failed {
                    let code = if silent { "cast_receiver_unreachable" } else { "cast_transport_stopped" };
                    let since = recovery.get_or_insert(if silent { last_response.later(RECEIVER_SILENCE) } else { Since::now() });
                    update(id, |s| {
                        s.phase = Phase::Recovering;
                        s.error_code = Some(code.into());
                    });
                    if since.elapsed() >= RECOVERY_WINDOW {
                        if mode == Mode::File {
                            let (replay, from) = out.tail_start.replay();
                            update(id, |s| {
                                s.replay = replay;
                                if let Some(from) = from {
                                    s.position = bounded_reconnect_progress(from, out.duration);
                                }
                            });
                        }
                        trace.end_mechanism(if silent { EndMechanism::ReceiverSilent } else { EndMechanism::TransportStopped });
                        return Err(error(code));
                    }
                } else if poll_failures == 0 && stopped == 0
                {
                    let reconnected = recovery.take().is_some();
                    update(id, |s| {
                        s.phase = Phase::Active;
                        s.error_code = None;
                        if reconnected {
                            s.receiver_volume.recovered();
                        }
                    });
                }
                if let Err(error) = with_app(|app| {
                    if let Some(last) = &out.live_handback.sample
                        && Some(last.seen) == replied_at
                        && last.position > out.receiver_origin
                        && measured_now.or(handback_only) == Some(last.position)
                        && app.native().cast.operation == id
                        && app.native().cast.generation == out.generation
                    {
                        app.native().cast.last_live_relative =
                            Some((last.position - out.receiver_origin, last.seen));
                    }
                    out.observe_playback(app, id)
                })
                    && error.code != "stale_player" {
                    return Err(error);
                }
                let delivery = endpoint.diagnostics();
                if early.observe(out, early_switch::Reading {
                    at: replied_at.unwrap_or(transport_observed_at),
                    position: measured_now.or(if mode == Mode::Live { handback_only } else { None }),
                    playing: sample.state == Some(TransportState::Playing) && !transport_failed && !position_failed,
                    verified,
                    delivered: delivery.generation == Some(out.generation) && delivery.bytes_written > 0,
                }) {
                    next_poll = poll_started + early_switch::FAST;
                } else if early.awaits_late() {
                    next_poll = next_poll.min(poll_started + Duration::from_secs(1));
                }
                let watch = sample.state == Some(TransportState::Playing)
                    && delivery.generation == Some(out.generation) && delivery.first_get_written
                    && !out.intentional_stop && !out.paused
                    && transport_observed_at >= out.seek_settles;
                let measured = measured_now.zip(out.last_position)
                    .map(|(source, relative)| ReceiverClockSample { source, relative });
                let monitor_http = mode == Mode::Live && !delivery.delivery_complete;
                if out.consumption.stalled(id, &endpoint, out.generation, watch, monitor_http, measured)? {
                    return Err(error("cast_receiver_stalled"));
                }
                if delivery.generation == Some(out.generation) && !delivery.first_get_written
                    && out.began.elapsed() > Duration::from_secs(10) {
                    update(id, |s| {
                        s.error_code = Some(
                            if mode == Mode::File {
                                "cast_retry_live"
                            } else {
                                "cast_not_requested"
                            }
                            .into(),
                        )
                    });
                }
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        Ok(())
    }
    .await;
        if result.is_err()
            && !cancel.is_cancelled()
            && (failed_return(id) || suppress.load(Ordering::Acquire))
        {
            continue;
        }
        if switch && result.is_ok() {
            continue;
        }
        // Media preparation and receiver refusal of a delivery mode stop the
        // output. Keep the room so the Host can select a different mode. A
        // receiver that cannot play live (manual live choice) stays connected
        // too: switching to file delivery and turning output on needs no
        // reconnection.
        let unsupported_delivery = result
            .as_ref()
            .is_err_and(|e| e.code == "cast_live_unsupported");
        let rejected_delivery = unsupported_delivery
            || result.as_ref().is_err_and(|e| {
                matches!(e.code.as_str(), "cast_live_rejected" | "cast_retry_live")
            });
        let host_only = result.as_ref().is_err_and(|e| e.code == media::LOCAL_ONLY);
        if !cancel.is_cancelled()
            && (rejected_delivery || result.as_ref().is_err_and(is_local_pipeline_failure))
        {
            if let Some((_, stopping, _)) = &prefetched {
                stopping.store(true, Ordering::Release);
            }
            let _ = take_prefetch(&mut prefetched, cancel).await;
            let mut unanswered = false;
            if let Some(mut previous) = output.take() {
                let _ = record(
                    trace,
                    connection,
                    Some(previous.id),
                    soap(client.stop(cancel)).await,
                );
                if let Some(live) = previous.live.take() {
                    live.stop().await;
                }
                output_ids.insert(previous.generation, previous.id);
                trace.ended(previous.id, EndedBy::Error);
                trace.complete_output(previous.id, Default::default());
            } else if rejected_delivery
                || match leftover.take() {
                    Some(mut old) => still_there(id, &client, &mut old, cancel)
                        .await
                        .unwrap_or_else(|| {
                            unanswered = true;
                            false
                        }),
                    None => host_only && fed,
                }
            {
                let _ = record(trace, connection, None, soap(client.stop(cancel)).await);
            }
            endpoint.clear_generation();
            drain_http(trace, &mut events, &output_ids, None);
            // Cancelled while we asked: the Stop is left to the cleanup, which
            // sends none after the room was handed over.
            attempted_output = unanswered;
            let stage = if unsupported_delivery {
                // Play was accepted; the receiver never sustained the stream.
                "starting"
            } else if rejected_delivery {
                "before_play"
            } else {
                failure_stage
            };
            // The receiver was admitted again and accepted Play; only the live
            // delivery is unusable. A still-current automatic reconnect ends
            // with the same kept connection as a first connection: local
            // playback resumes paused at the recovery position.
            let end_recovery = unsupported_delivery || host_only;
            if let Err(error) = suspend_failed_output(id, result.unwrap_err(), stage, end_recovery)
            {
                break Err(error);
            }
            continue;
        }
        break result;
    };
    // Snapshot before Stop, lease release or deregistration can delay restore.
    // An automatic attempt keeps its original loss even if this attempt fails.
    if result.is_err() && !cancel.is_cancelled() {
        let now = Instant::now();
        let unreachable = result
            .as_ref()
            .is_err_and(|e| e.code == "cast_receiver_unreachable");
        let handback = with_app(|app| {
            let lost = output.as_ref().filter(|out| {
                (unreachable
                    || (result
                        .as_ref()
                        .is_err_and(|e| e.code == "cast_receiver_stalled")
                        && (out.live_handback.sample.is_some()
                            || out.live_handback.replacement_started.is_some())))
                    && app.is_current_program(out.playback_generation)
            });
            let state = &mut app.native().cast;
            if state.operation == id && state.reconnect.is_none() {
                state.recent.at_failure = Some(state.failure_context(now));
                if let Some(out) = lost
                    && state.generation == out.generation
                    && state.playback_generation == out.playback_generation
                    && state.owns_playback
                    && state.output_enabled
                    && !state.cancel.is_cancelled()
                    && state.paused == out.paused
                    && !state.room_held()
                {
                    // A pending Seek already owns its handback point.
                    let mut source = HandbackSource::Host;
                    if state.handback_position.is_none()
                        && let Some((position, origin)) = out.loss_position(unreachable)
                    {
                        state.handback_position = Some(position);
                        source = origin;
                    }
                    return Ok((state.mode == Mode::Live).then_some((out.id, source)));
                }
            }
            Ok(None)
        });
        if let Ok(Some((output, source))) = handback {
            trace.handback_source(output, source);
        }
    }
    cancel_volume.cancel();
    if let Some(worker) = volume_worker {
        let _ = worker.await;
    }
    stop.store(true, Ordering::Release);
    if let Some((_, stop, _)) = &prefetched {
        stop.store(true, Ordering::Release);
    }
    if endpoint.is_closed()
        && result
            .as_ref()
            .is_err_and(|error| error.code == "cast_receiver_unreachable")
    {
        trace.end_mechanism(EndMechanism::HostEndpointClosed);
    }
    let cleanup_resources = async {
        let _ = take_prefetch(&mut prefetched, cancel).await;
        if let Some(out) = &mut output {
            if let Some(live) = out.live.take() {
                live.stop().await;
            }
            match result.as_ref().err().map(|e| e.code.as_str()) {
                Some("cast_receiver_unreachable") => {
                    trace.receiver_end(out.id, diagnostics::ReceiverEnd::Unreachable)
                }
                Some("cast_transport_stopped") => {
                    trace.receiver_end(out.id, diagnostics::ReceiverEnd::EarlyStop)
                }
                Some("cast_receiver_stalled") => {
                    trace.receiver_end(out.id, diagnostics::ReceiverEnd::Stalled)
                }
                _ => {
                    if result.is_err() && !cancel.is_cancelled() {
                        trace.ended(out.id, EndedBy::Error);
                    }
                    trace.complete_output(out.id, Default::default());
                }
            }
        }
        endpoint.clear_generation();
        // A cancelled operation cannot leave a long SOAP Stop behind. Release has
        // its own bounded protocol timeout and runs concurrently below.
        // next can register a room before any song exists. That connection has
        // no media ownership and must not stop unrelated receiver playback.
        if attempted_output && !endpoint.is_closed() && !suppress.load(Ordering::Acquire) {
            let cleanup = CancellationToken::new();
            let timeout = cleanup.clone();
            let timer = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(500)).await;
                timeout.cancel();
            });
            let _ = record(trace, connection, None, client.stop(&cleanup).await);
            timer.abort();
            let _ = timer.await;
        }
        let observer = if result
            .as_ref()
            .is_err_and(|e| e.code == "cast_receiver_stalled")
        {
            with_app(|app| {
                let cast = &mut app.native().cast;
                if cast.operation != id || cancel.is_cancelled() {
                    return Ok(None);
                }
                cast.late_get_cancel.cancel();
                cast.late_get_cancel = CancellationToken::new();
                Ok(Some((
                    cast.playback_generation,
                    cast.late_get_cancel.clone(),
                )))
            })
            .ok()
            .flatten()
        } else {
            None
        };
        if let Some((program, stop)) = observer {
            if let Some(observation) = endpoint.retire().await {
                tokio::spawn(observation.observe(async move {
                    tokio::select! { _ = stop.cancelled() => (), _ = program_superseded(program) => () }
                }));
            }
        } else {
            endpoint.shutdown().await;
        }
    };
    // Revoke immediately, concurrently with HTTP/producer cleanup. Do not stack
    // our Stop timeout in front of the withdrawal's own time limit.
    let release_room = async {
        if let Some(room) = room.as_mut() {
            let released = room.release().await;
            trace.record_purek_operation(connection, &released);
        }
    };
    tokio::join!(cleanup_resources, release_room);
    if let Some(out) = &output {
        output_ids.insert(out.generation, out.id);
    }
    drain_http(trace, &mut events, &output_ids, None);
    result
}

/// How the continuous composited loop handed the session back.
enum ShowExit {
    Held,
    /// The device's picture is pure media again.
    Pure,
    /// Composited output cannot run here: fall back to pure media, reason.
    Refused(&'static str),
    /// Only the Host can play this song.
    HostOnly,
    /// The receiver did not fetch a new address. The Host plays on from there,
    /// and the connection stays.
    Unfetched(ApiError),
}

/// A composited start or run that failed for a reason of this device, not of
/// the media, the receiver or the user.
fn composite_refusal(error: &ApiError) -> Option<&'static str> {
    [
        "composite_unavailable",
        "composite_encoder_failed",
        "composite_resources",
        "composite_timeout",
        "composite_gpu",
        "composite_overload",
        "l1_unavailable",
        show::OFF_SCREEN,
    ]
    .into_iter()
    .find(|reason| error.code == "cast_prepare_failed" && error.message == *reason)
}

/// The show that should run: its picture and bit rate, `None` for pure media.
/// Another one cannot continue a published stream.
type ShowKind = Option<(Picture, Quality)>;
fn target_show(s: &State) -> ShowKind {
    (s.composite_refusal.is_none() && s.picture.continuous()).then(|| (s.picture, s.quality()))
}

fn wants_show(context: &HostContext, id: u64) -> bool {
    with_app(|app| {
        let s = &app.native().cast;
        if s.operation != id {
            return Ok(false);
        }
        // Another address would interrupt the song that plays: the screens come
        // back with the next one, or at once where none plays. In the wait after
        // an early end it would begin the song that is over again.
        let over = s.song_over().then_some(s.playback_generation);
        let kept = [s.left_screen, over];
        if s.composite_refusal == Some(show::OFF_SCREEN)
            && !context.network.lifecycle.away()
            && (!(kept.into_iter().flatten()).any(|song| app.is_current_program(song))
                || app.current_program()?.current_item.is_none())
        {
            let s = &mut app.native().cast;
            s.left_screen = None;
            s.composite_refusal = s.tested_refusal();
            if s.composite_refusal.is_none() {
                s.mode = s.picture.delivery(s.pure_mode);
            }
            app.native().revision += 1;
        }
        Ok(target_show(&app.native().cast).is_some())
    })
    .unwrap_or(false)
}

enum PictureDispatch<T> {
    Recheck,
    Ready(T),
}

// A picture change may arrive after the loop chose a pipeline. Recheck under
// the same lock as control.take(): the incoming pipeline owns that Restart.
// Recheck skips even the old pipeline's normal no-command polling.
fn with_picture_dispatch<T>(
    id: u64,
    current: ShowKind,
    dispatch: impl FnOnce(&mut crate::app_state::AppState) -> Result<T, ApiError>,
) -> Result<PictureDispatch<T>, ApiError> {
    with_app(|app| {
        let s = &app.native().cast;
        if s.operation == id
            && matches!(s.control, Some(Control::Restart))
            && target_show(s) != current
        {
            return Ok(PictureDispatch::Recheck);
        }
        dispatch(app).map(PictureDispatch::Ready)
    })
}

/// Seconds of the current song the receiver shows from the show's clock.
pub(super) fn item_duration(item: &PlaylistItem) -> f64 {
    if item.media_source.is_local() {
        // Its pages have no lengths of their own.
        return item.duration_ms.unwrap_or(0) as f64 / 1000.0;
    }
    item.selected_durations.first().copied().unwrap_or(0).max(0) as f64
}

// A seek can arrive before the show's next on-air sample, or while a
// refused show is paused without a producer. Bind its limit with the song.
fn bind_program(
    s: &mut State,
    input: &crate::app_state::native_session::CurrentProgram,
    position: f64,
) {
    if s.playback_generation != input.playback_generation || s.duration <= 0.0 {
        s.duration = input.current_item.as_ref().map_or(0.0, item_duration);
    }
    s.playback_generation = input.playback_generation;
    s.position = position;
}

/// A new song starts at zero until the receiver shows it. Keeping the previous
/// song's position would offer it to the pages, and to the next output or local
/// playback when the show is left in between. A new audio track already moved
/// the session to its generation.
pub(super) fn follow_program(app: &mut crate::app_state::AppState) -> Result<(), ApiError> {
    let known = app.native().cast.playback_generation;
    if !app.is_current_program(known) {
        let input = app.current_program()?;
        bind_program(&mut app.native().cast, &input, 0.0);
        app.native().revision += 1;
    }
    Ok(())
}

/// The continuous composited cast: the receiver plays one live URI while songs
/// follow each other. `show_control` has what a person asks for in between.
#[allow(clippy::too_many_arguments)]
async fn play_show(
    context: &Arc<HostContext>,
    id: u64,
    client: &ControlClient,
    endpoint: &CastEndpoint,
    trace: &SessionTrace,
    connection: u64,
    cancel: &CancellationToken,
    events: &mut tokio::sync::broadcast::Receiver<HttpStageResult>,
    output_ids: &mut std::collections::BTreeMap<u64, u64>,
    attempted_output: &mut bool,
) -> Result<ShowExit, ApiError> {
    let stage = show_control::Stage(live_pause::Session {
        id,
        connection,
        client,
        endpoint,
        trace,
        cancel,
        renderer: client.renderer(),
    });
    let mut running: Option<Running> = None;
    // The receiver has left its address for one that does not play yet.
    let mut opening: Option<Opening> = None;
    // Why the running show has to leave its address.
    let mut leaving = None;
    let mut shown: ShowKind = None;
    let mut monitor = TransportMonitor::default();
    let mut poll_failures = 0u8;
    let mut last_response = Since::now();
    let mut next_poll = Instant::now();
    let mut next_observation = Instant::now();
    let mut recovery: Option<Since> = None;
    let mut stopped = 0u8;
    let result = async {
        loop {
            if cancel.is_cancelled() {
                return Err(error("cancelled"));
            }
            // Before anybody's choice leads the receiver to a new address.
            let shared = running.as_ref().map(|r| r.show.shared.clone());
            let before = opening.as_ref().map(|next| &next.before);
            if host_only::ends_show(id, shared.as_deref(), before)? {
                return Ok(ShowExit::HostOnly);
            }
            if let Some(r) = &mut running && leaving.is_none() {
                leaving = stage.follow(r).await?;
            }
            let (retiring, paused_program) = with_app(|app| {
                if let Some(next) = &mut opening {
                    next.follow(app)?;
                }
                let s = &app.native().cast;
                let paused = s.owns_playback && s.output_enabled && s.paused;
                Ok((s.handoff.retiring(), paused.then_some(s.playback_generation)))
            })?;
            if retiring {
                return Ok(ShowExit::Held);
            }
            // The Host owns the place where a paused song stands, whether the
            // receiver stands still or reads a still picture.
            let closed = endpoint.is_closed();
            let owned = running.is_some() || opening.is_some();
            if closed && owned && let Some(program) = paused_program {
                live_pause::wait_for_rebind(context, id, cancel, program).await?;
                if with_app(|app| Ok(app.native().cast.handoff.retiring()))? {
                    return Ok(ShowExit::Held);
                }
            }
            // Reconnect probes the fresh connection before starting the show.
            // Do not spend a SOAP timeout here or replay the queued probe there.
            // Output-off still takes precedence and does not reconnect.
            if closed && owned {
                let Some(enabled) = update(id, |s| {
                    if s.output_enabled && matches!(s.control, Some(Control::Probe)) {
                        s.control = None;
                    }
                    s.output_enabled
                }) else {
                    continue;
                };
                if enabled {
                    check_endpoint(endpoint, cancel)?;
                }
            }
            if take_room_probe(id)? {
                query_capabilities(
                    client,
                    id,
                    trace,
                    connection,
                    running.as_ref().map(|r| r.output),
                    cancel,
                )
                .await;
                update(id, |s| s.control_busy = s.control.is_some());
            }
            let (enabled, wanted) = with_app(|app| {
                let s = &app.native().cast;
                Ok((s.output_enabled, target_show(s)))
            })?;
            if wanted.is_none() {
                return Ok(ShowExit::Pure);
            }
            if wanted != shown {
                if owned {
                    let output = running.as_ref().map(|r| r.output);
                    if !endpoint.is_closed() {
                        let stopped = soap(client.stop(cancel)).await;
                        let _ = record(trace, connection, output, stopped);
                    }
                    endpoint.clear_generation();
                    if let Some(r) = running.take() {
                        stage.retire(r).await;
                    }
                    (opening, leaving) = (None, None);
                }
                shown = wanted;
            }
            if !enabled {
                if !owned && host_only::take_up(id)? {
                    continue;
                }
                if owned {
                    let output = running.as_ref().map(|r| r.output);
                    if !endpoint.is_closed() {
                        let stopped = soap(client.stop(cancel)).await;
                        let _ = record(trace, connection, output, stopped);
                    }
                    endpoint.clear_generation();
                    if let Some(r) = running.take() {
                        stage.retire(r).await;
                    }
                    (opening, leaving) = (None, None);
                    with_app(|app| {
                        let s = &mut app.native().cast;
                        s.owns_playback = false;
                        s.l1 = false;
                        s.composited = None;
                        s.composite_fallback = None;
                        s.control = None;
                        s.control_busy = false;
                        hand_back_local(app, id)?;
                        app.native().revision += 1;
                        Ok(())
                    })?;
                }
                update(id, |s| {
                    s.phase = Phase::Active;
                    s.owns_playback = false;
                    s.l1 = false;
                    s.volume_host_gain = false;
                    s.composited = None;
                    s.composite_fallback = None;
                    s.control_busy = matches!(s.control, Some(Control::Probe));
                });
                tokio::time::sleep(Duration::from_millis(30)).await;
                continue;
            }
            if let Some(why) = leaving.take() && let Some(r) = running.take() {
                opening = Some(stage.leave(r, why).await?);
            }
            if let Some(next) = &mut opening {
                with_app(|app| next.take(app))?;
                // What was pressed just now can have led to such a song.
                if host_only::ends_show(id, None, Some(&next.before))? {
                    return Ok(ShowExit::HostOnly);
                }
                if next.parked {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    continue;
                }
            }
            if running.is_none() {
                let shared = Arc::new(match &opening {
                    Some(next) => next.shared.following(),
                    None => show::Shared::default(),
                });
                // A picture switch can keep the same playback owner.
                let generation = with_app(|app| {
                    shared.go_on(show::on_now(app)?);
                    let input = app.current_program()?;
                    if let Some(next) = &opening {
                        // The receiver, its registration and the Host's
                        // controls stay as they are.
                        let position = app.native().cast.position;
                        let s = &mut app.native().cast;
                        let stands = s.receiver_stands();
                        s.generation += 1;
                        s.held_show = stands.then_some(s.generation);
                        bind_program(s, &input, position);
                        app.native().revision += 1;
                        let cause = next.cause();
                        let s = &app.native().cast;
                        return Ok(Some((s.generation, s.playback_generation, cause, false)));
                    }
                    let s = &mut app.native().cast;
                    if matches!(s.control, Some(Control::Probe)) {
                        return Ok(None);
                    }
                    let mut position = s.position;
                    if s.handoff.restarting {
                        if input.playback_generation != s.playback_generation {
                            return Err(error("stale_player"));
                        }
                        s.paused = false;
                    } else if let Some(retry) = &s.reconnect {
                        s.paused = retry.was_paused;
                    } else {
                        // Capture ownership before claiming the show. A Web
                        // intent can predate the cast even for the same song.
                        let owns_program = s.owns_playback
                            && input.current_item.is_some()
                            && s.playback_generation == input.playback_generation;
                        if !owns_program {
                            let snap = app.native_snapshot(true)?;
                            let s = &mut app.native().cast;
                            s.paused = super::local_paused(s, &snap);
                            position = if input.current_item.is_some() {
                                super::local_position(s, &snap)
                            } else { 0.0 };
                        }
                        let s = &mut app.native().cast;
                        s.resume = None;
                        s.clear_published_resume();
                    }
                    let s = &mut app.native().cast;
                    s.owns_playback = true;
                    s.generation += 1;
                    s.l1 = false;
                    s.composited = None;
                    s.composite_fallback = None;
                    s.delivered = false;
                    bind_program(s, &input, position);
                    s.phase = Phase::Connecting;
                    app.native().revision += 1;
                    let cast = &app.native().cast;
                    let cause = if cast.reconnect.is_some() {
                        EnteredBy::Reconnect
                    } else if *attempted_output {
                        EnteredBy::Restart
                    } else {
                        EnteredBy::Initial
                    };
                    let picture_restart = matches!(cast.control, Some(Control::Restart));
                    Ok(Some((cast.generation, cast.playback_generation, cause, picture_restart)))
                })?;
                let Some((generation, playback_generation, cause, picture_restart)) = generation else {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    continue;
                };
                // On re-enable, claim the current program and local pause
                // before reporting loss so restore can reconnect that owner.
                check_endpoint(endpoint, cancel)?;
                *attempted_output = true;
                // Presses may still replace this one: only an address that gets
                // to the receiver, or a failure, is worth an entry.
                let begin_output = || {
                    let output = trace.begin_output(
                        &client.renderer().context,
                        OutputConfig {
                            cell: None,
                            reason: diagnostics::DeliveryReason::Composited,
                            mode: diagnostics::Mode::Live,
                            mime: diagnostics::Mime::Ts,
                            preflight: Default::default(),
                        },
                    );
                    trace.entered(output, playback_generation, cause);
                    output
                };
                let mut begun = opening.is_none().then(begin_output);
                let sinks = match &opening {
                    Some(next) => next.sinks.clone(),
                    None => query_capabilities(client, id, trace, connection, begun, cancel).await,
                };
                let (hub, wanted, sound) = with_app(|app| {
                    let sound = show_control::Sound::now(app);
                    let cast = &app.native().cast;
                    let wanted = show::Wanted {
                        permits_mpeg2: cast.receiver_capabilities()["declared"]["mpeg2"] != "no",
                        quality: cast.quality(),
                        passes: cast.passes(),
                        before: opening.as_ref().map(|next| next.before.clone()),
                    };
                    Ok((cast.overlay.clone(), wanted, sound))
                })?;
                // A newer press ends this start, wherever it is.
                let attempt = cancel.child_token();
                let rebuild = opening.as_ref().map(|next| next.rebuild);
                let newer = async {
                    match rebuild {
                        Some(rebuild) => {
                            show_control::superseded(id, shown, &shared, rebuild).await;
                        }
                        None => std::future::pending().await,
                    }
                    attempt.cancel();
                };
                tokio::pin!(newer);
                let prepare = show::start(
                    context.clone(),
                    (id, generation),
                    hub,
                    wanted,
                    shared.clone(),
                    &attempt,
                );
                tokio::pin!(prepare);
                let prepared = tokio::select! {
                    prepared = &mut prepare => prepared,
                    () = &mut newer => prepare.await,
                };
                if let Some(next) = &opening && prepared.is_ok() {
                    tokio::select! {
                        () = next.settled() => {}
                        () = &mut newer, if !attempt.is_cancelled() => {}
                    }
                }
                if attempt.is_cancelled() && !cancel.is_cancelled() {
                    if let Ok(show) = prepared {
                        show.stop().await;
                    }
                    continue;
                }
                let output = *begun.get_or_insert_with(begin_output);
                output_ids.insert(generation, output);
                let show = match prepared {
                    Ok(show) => show,
                    Err(e) if cancel.is_cancelled() => return Err(e),
                    Err(e) => {
                        // What was tried is the only trace of a failed start.
                        trace.composite_pipeline(output, shared.pipeline());
                        trace.complete_output(output, Default::default());
                        check_endpoint(endpoint, cancel)?;
                        // This device cannot composite now (no encoder, no
                        // L1 or no working pipeline): pure media still works.
                        let Some(reason) = composite_refusal(&e) else {
                            return Err(e);
                        };
                        if with_app(|app|Ok(app.native().cast.handoff.restarting))?{return Err(e);}
                        return Ok(ShowExit::Refused(reason));
                    }
                };
                trace.prepared(output, false);
                trace.output_preflight(output, show.preflight.clone());
                let published =
                    match endpoint.publish_live(generation, show.stream.clone(), TsMime::Mp2t) {
                        Ok(p) => p,
                        Err(cause) => {
                            show.stop().await;
                            trace.complete_output(output, Default::default());
                            return Err(publish_error(cause));
                        }
                    };
                if !with_app(|app|Ok(!app.native().cast.handoff.restarting || app.is_current_program(playback_generation)))?{
                    show.stop().await;
                    return Err(error("stale_player"));
                }
                shared.session.recorder.published();
                let bytes_before = endpoint.diagnostics().bytes_written;
                let deliver = client.start_observed(
                    StartRequest {
                        uri: &published.uri,
                        title: "bilikara",
                        file: None,
                        capabilities: CapabilityQuery::Known(sinks.clone()),
                    },
                    &attempt,
                    Some((endpoint, generation, DeliveryPolicy::RetryOnce)),
                    trace.begin_transition(output),
                );
                tokio::pin!(deliver);
                let delivery = tokio::select! {
                    delivery = &mut deliver => delivery,
                    () = &mut newer => deliver.await,
                };
                // With a status, an answer came: the receiver is there.
                let unreachable = (delivery.result.as_ref())
                    .is_err_and(|e| e.is_network() && e.http_status.is_none());
                let started = record(trace, connection, Some(output), delivery);
                let encoder = show.encoder;
                let fallback = show.fallback;
                let track =
                    Track::after_start(client, published.uri.clone(), &started, &attempt, |_, _| {}).await;
                let pause_due = with_app(|app| Ok(app.native().cast.receiver_stands()))?;
                let r = Running::new(show, (output, generation), track, bytes_before, sinks, pause_due, sound);
                // A newer press leads elsewhere, also from an address that the
                // receiver has just fetched.
                if attempt.is_cancelled() && !cancel.is_cancelled() {
                    trace.ended(output, EndedBy::Interrupted);
                    endpoint.clear_generation();
                    stage.retire(r).await;
                    continue;
                }
                // A lost listener cannot prove rejection of the receiver's
                // live format, even if the delivery confirmation timed out.
                running = Some(r);
                check_endpoint(endpoint, cancel)?;
                if let Err(e) = started {
                    endpoint.clear_generation();
                    if let Some(r) = running.take() {
                        stage.retire(r).await;
                    }
                    let stalled = e.code == "cast_receiver_stalled";
                    if stalled {
                        trace.receiver_end(output, diagnostics::ReceiverEnd::Stalled);
                    }
                    if opening.is_some() && !cancel.is_cancelled() {
                        if unreachable {
                            return Err(error("cast_receiver_unreachable"));
                        }
                        update(id, |s| s.one_address = true);
                        if stalled {
                            return Ok(ShowExit::Unfetched(e));
                        }
                    }
                    if cancel.is_cancelled() || stalled {
                        return Err(e);
                    }
                    // The receiver refused a live MPEG-TS URI: pure media
                    // (file delivery) may still work.
                    if with_app(|app|Ok(app.native().cast.handoff.restarting))?{return Err(e);}
                    return Ok(ShowExit::Refused("receiver_rejected"));
                }
                if let Some(next) = opening.take() {
                    stage.opened(output, &next);
                }
                confirm_reconnected_transport(id, client, trace, connection, output, cancel)
                    .await?;
                check_endpoint(endpoint, cancel)?;
                with_app(|app| {
                    confirm_takeover(app, id, cancel)?;
                    let s = &mut app.native().cast;
                    s.resumed();
                    s.phase = Phase::Active;
                    s.owns_playback = true;
                    s.l1 = true;
                    s.reconnect = None;
                    s.resume = None;
                    s.clear_published_resume();
                    s.l1_refusal = None;
                    s.composited = Some(encoder);
                    s.admit_volume_delivery(Mode::Live);
                    s.composite_fallback = fallback;
                    s.connected = true;
                    s.receiver_state = Some("playing");
                    // The new show already applied the incoming picture change.
                    // Retargeting it again would cut the opening AAC segment.
                    // Keep a switch back to pure or a replacement control intact.
                    if picture_restart
                        && s.playback_generation == playback_generation
                        && target_show(s) == shown
                        && matches!(s.control, Some(Control::Restart))
                    {
                        s.control = None;
                    }
                    // Turning the output on is pending until here as well.
                    s.control_busy = s.control.is_some();
                    s.error_code = None;
                    app.native().revision += 1;
                    Ok(())
                })?;
                monitor = TransportMonitor::default();
                poll_failures = 0;
                last_response = Since::now();
                next_poll = last_response.at;
                stopped = 0;
                recovery = None;
            }
            let r = running.as_mut().expect("running show");
            let producer = r.show.check().await;
            // The generator learns of a cancellation without the state lock.
            if producer.is_err()
                && (cancel.is_cancelled() || context.stop.load(Ordering::Acquire))
            {
                return Err(error("cancelled"));
            }
            // Closing the listener cancels the stream and ends the generator.
            // Re-enter at the top for pause grace / yield / output-off even
            // when closure raced the check above. A healthy listener keeps
            // the producer's original pipeline error.
            if endpoint.is_closed() {
                continue;
            }
            if let Err(e) = producer {
                // The published stream cannot continue. A broken video
                // pipeline leaves pure media usable on this connection; other
                // failures keep the local playback fallback.
                return match composite_refusal(&e) {
                    Some(reason) if !with_app(|app| Ok(app.native().cast.handoff.restarting))? => {
                        Ok(ShowExit::Refused(reason))
                    }
                    _ => Err(e),
                };
            }
            if let Some((_, media)) = drain_http(trace, events, output_ids, None)
                .filter(|(generation, _)| *generation == r.generation)
            {
                r.clock.joined(media);
            }
            let delivered = endpoint.diagnostics().bytes_written > r.bytes_before;
            r.await_playing(monitor.answers());
            leaving = stage.tick(r).await?;
            if leaving.is_some() {
                continue;
            }
            // Each command belongs to the song it was accepted for.
            let dispatch = with_picture_dispatch(id, shown, |app| {
                let program = app.current_program()?.program_epoch;
                Ok(app.native().cast.control.take().map(|control| (control, program)))
            })?;
            let PictureDispatch::Ready(control) = dispatch else { continue; };
            if let Some((control, program)) = control {
                if !matches!(control, Control::Probe) {
                    r.consumption.reset();
                }
                match control {
                    Control::Probe => {
                        query_capabilities(client, id, trace, connection, Some(r.output), cancel)
                            .await;
                    }
                    Control::Pause => {
                        stage.pause(r).await?;
                        next_poll = Instant::now();
                        if r.stands() {
                            // The monitor did not see that it answered.
                            (last_response, poll_failures) = (Since::now(), 0);
                        }
                    }
                    Control::Play => {
                        leaving = stage.play(r, false).await?;
                        next_poll = Instant::now();
                    }
                    Control::Seek(position) => leaving = stage.seek(r, program, position)?,
                    // The next round finds the Host at another song.
                    Control::Next => {
                        r.next_pressed = with_app(|app| {
                            let cast = &app.native().cast;
                            if (cast.operation, cast.generation) != (id, r.generation) {
                                return Err(error("cancelled"));
                            }
                            let input = app.current_program()?;
                            // The song ended by itself meanwhile, or another one
                            // was picked: the queue has already moved.
                            if input.program_epoch != program {
                                return Ok(());
                            }
                            advance_locked(app, input.playback_generation)?;
                            follow_program(app)
                        })
                        .is_ok();
                    }
                    Control::Restart => r.show.shared.retarget(),
                    Control::ProgramChanged => {}
                    Control::FileTrack { .. } => {
                        update(id, |s| s.error_code = Some("cast_track_pending".into()));
                    }
                }
                update(id, |s| s.control_busy = s.control.is_some());
                if leaving.is_some() {
                    continue;
                }
            }
            // The Host's position follows what the receiver shows.
            if Instant::now() >= next_observation {
                next_observation = Instant::now() + Duration::from_millis(500);
                trace.composite_timing(r.output, r.show.shared.timing());
                trace.composite_pipeline(r.output, r.show.shared.pipeline());
                let snap = with_app(|app| app.current_program())?;
                let song_error = r.show.shared.song_error();
                let shows = delivered && !r.show.shared.awaited();
                update(id, |s| {
                    s.delivered |= shows;
                    s.track_error = song_error;
                });
                if let Some(item) = &snap.current_item {
                    let shown = r.show.shared.on_air(&item.id).filter(|_| !r.sought());
                    let duration = r.show.shared.duration(&item.id);
                    update(id, |s| {
                        s.duration = duration.unwrap_or_else(|| item_duration(item));
                        s.playback_generation = snap.playback_generation;
                        if let Some(position) = shown {
                            s.position = bounded_position(position, s.duration);
                        }
                        if let Some(encoder) = r.show.shared.encoder() {
                            s.composited = Some(match encoder.as_str() {
                                "media_foundation_hardware" => "media_foundation_hardware",
                                "media_foundation_software" => "media_foundation_software",
                                "videotoolbox" => "videotoolbox",
                                "mpeg2_software" => "mpeg2_software",
                                _ => r.show.encoder,
                            });
                        }
                    });
                    if shown.is_some()
                        && let Err(error) = with_app(|app| {
                            app.native_cast_observation(id, snap.playback_generation)
                        })
                        && !matches!(error.code.as_str(), "stale_player" | "cast_no_media")
                    {
                        return Err(error);
                    }
                }
            }
            if Instant::now() >= next_poll {
                next_poll = Instant::now() + r.next_poll();
                let poll_started = Instant::now();
                let mut candidate = monitor.clone();
                let mut position = None;
                let sample = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(error("cancelled")),
                    _ = command_pending(id) => { next_poll = Instant::now(); continue; },
                    result = tokio::time::timeout(MONITOR_TIMEOUT, candidate.poll(client, cancel)) =>
                        result.unwrap_or_else(|_| candidate.timed_out()),
                };
                // The identity must be verified before echoing Play or
                // re-sending. RelTime says how far behind the receiver is, if
                // it moves with the stream.
                if sample.state.is_some(){
                    let (rel_time,relation)=tokio::select!{
                        biased;
                        _=cancel.cancelled()=>return Err(error("cancelled")),
                        _=command_pending(id)=>{next_poll=Instant::now();continue;},
                        result=tokio::time::timeout(MONITOR_TIMEOUT,r.track.position(client,cancel))=>result
                            .map(|(info,relation,_)|(info.result.ok().and_then(|info|info.position),relation))
                            .unwrap_or_default()
                    };
                    position=rel_time.filter(|_|matches!(relation,TrackRelation::Same|TrackRelation::Alias));
                    // While the receiver stands still both clocks do, and what
                    // is known about them says where it stopped.
                    let moves=!r.stands()&&sample.state!=Some(TransportState::Paused);
                    if let Some(elapsed)=r.show.shared.elapsed().filter(|_|moves){
                        let playing=sample.state==Some(TransportState::Playing);
                        let lag=r.clock.observe(position.filter(|_|playing),elapsed);
                        r.show.shared.receiver_lag(lag);
                    }
                    if !observe_track(id,r.generation,relation,client,&mut r.track,cancel).await{
                        r.consumption.reset();
                        continue;
                    }
                }
                if endpoint.is_closed() {
                    continue;
                }
                monitor = candidate;
                network_diagnostics::observe(
                    id,
                    sample.operation.as_ref().and_then(|op| op.stages.first()),
                    sample.operation.is_none()
                        && sample.decision == MonitorDecision::TransientFailure,
                );
                let mut poll = observed_poll(r.output, &sample, r.seen_playing, false);
                poll.elapsed_ms = poll_started.elapsed().as_millis() as u64;
                trace.transport_poll(poll);
                if let Some(op) = &sample.operation {
                    trace.record_operation(Some(connection), Some(r.output), op);
                }
                let transport_failed = matches!(
                    sample.decision,
                    MonitorDecision::TransientFailure | MonitorDecision::Disconnected
                );
                if transport_failed {
                    poll_failures = poll_failures.saturating_add(1);
                } else {
                    poll_failures = 0;
                    if sample.operation.is_some() {
                        last_response = Since::now();
                    }
                }
                if let Some(state) = sample.state {
                    trace.transport(r.output, state, None);
                    update(id, |s| s.receiver_state = Some(transport_label(state)));
                    match state {
                        TransportState::Playing => {
                            r.seen_playing = true;
                            stopped = 0;
                        }
                        TransportState::Stopped | TransportState::NoMedia if r.counts_stop() => {
                            stopped = stopped.saturating_add(1);
                        }
                        _ => {}
                    }
                    // The receiver's own remote control pauses the Host too.
                    let news = state == TransportState::Paused && !r.stands();
                    if news && update(id, |s| s.control_busy = true).is_none() {
                        continue;
                    }
                    leaving = stage.observe(r, state, position).await?;
                    if news {
                        update(id, |s| s.control_busy = s.control.is_some());
                    }
                    if leaving.is_some() {
                        stopped = 0;
                        continue;
                    }
                }
                let watch = sample.state == Some(TransportState::Playing) && r.show.shared.sending_song()
                    && endpoint.diagnostics().first_get_written;
                // Continuous URI RelTime cannot identify a song position.
                if r.consumption.stalled(id, endpoint, r.generation, watch, true, None)? {
                    trace.receiver_end(r.output, diagnostics::ReceiverEnd::Stalled);
                    return Err(error("cast_receiver_stalled"));
                }
                // The receiver never played the live stream: pure media.
                if !r.seen_playing && r.began.elapsed() > Duration::from_secs(20) && !delivered {
                    return Ok(ShowExit::Refused("receiver_live_unsupported"));
                }
                if stopped >= 3 {
                    if !r.seen_playing {
                        return Ok(ShowExit::Refused("receiver_live_unsupported"));
                    }
                    // A receiver that dropped the stream once gets it again.
                    if !r.restarted {
                        if update(id, |s| s.control_busy = true).is_none() {
                            continue;
                        }
                        r.restarted = true;
                        r.track.alias = None;
                        stopped = 0;
                        let started = record(
                            trace,
                            connection,
                            Some(r.output),
                            client
                                .start_with_delivery(
                                    StartRequest {
                                        uri: &r.track.uri,
                                        title: "bilikara",
                                        file: None,
                                        capabilities: CapabilityQuery::Skip,
                                    },
                                    cancel,
                                    Some((endpoint, r.generation, DeliveryPolicy::RetryOnce)),
                                )
                                .await,
                        );
                        if let Ok(start) = &started {
                            r.track.alias = client.starting_alias(&r.track.uri, start, cancel, |_, _| {}).await;
                        }
                        update(id, |s| s.control_busy = s.control.is_some());
                        if endpoint.is_closed() {
                            continue;
                        }
                        if started.is_ok() {
                            continue;
                        }
                        if let Err(e) = started
                            && e.code == "cast_receiver_stalled"
                        {
                            trace.receiver_end(r.output, diagnostics::ReceiverEnd::Stalled);
                            return Err(e);
                        }
                    }
                    trace.end_mechanism(EndMechanism::TransportStopped);
                    return Err(error("cast_receiver_unreachable"));
                }
            }
            if receiver_silent(last_response.elapsed(), poll_failures) {
                let since = recovery.get_or_insert(last_response.later(RECEIVER_SILENCE));
                update(id, |s| {
                    s.phase = Phase::Recovering;
                    s.error_code = Some("cast_receiver_unreachable".into());
                });
                if since.elapsed() >= RECOVERY_WINDOW {
                    trace.end_mechanism(EndMechanism::ReceiverSilent);
                    return Err(error("cast_receiver_unreachable"));
                }
            } else if recovery.take().is_some() {
                update(id, |s| {
                    s.phase = Phase::Active;
                    s.error_code = None;
                });
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    .await;
    // Leaving the show (switch, refusal or failure) retires its stream.
    if running.is_some() || opening.is_some() {
        if !endpoint.is_closed() && matches!(result, Ok(ShowExit::Refused(_)) | Ok(ShowExit::Pure))
        {
            let output = running.as_ref().map(|r| r.output);
            let stopped = soap(client.stop(cancel)).await;
            let _ = record(trace, connection, output, stopped);
        }
        endpoint.clear_generation();
        if let Some(r) = running.take() {
            stage.retire(r).await;
        }
    }
    drain_http(trace, events, output_ids, None);
    if let Ok(ShowExit::Refused(reason)) = &result {
        // A driver that iOS keeps from the App can also just stay silent.
        let away = context.network.lifecycle.away() && reason.starts_with("composite_");
        let reason = if away { show::OFF_SCREEN } else { *reason };
        let song = with_app(|app| Ok(app.current_program()?.playback_generation)).ok();
        update(id, |s| {
            s.composited = None;
            s.composite_fallback = None;
            if reason == show::OFF_SCREEN {
                s.left_screen = song;
            } else {
                // Fewer pictures ask less of everything: that comes first.
                s.composite_slower |= s.quality().frame_rate > FRAME_RATES[0];
            }
            let slower = target_show(s) != shown;
            eprintln!(
                "[cast] composited cast refused: {reason}; using {}",
                if slower {
                    "fewer pictures"
                } else {
                    "pure media"
                }
            );
            if !slower {
                s.composite_refusal = Some(reason);
                s.mode = s.pure_mode;
            }
        });
    }
    if matches!(result, Ok(ShowExit::Pure)) {
        update(id, |s| {
            s.composited = None;
            s.composite_fallback = None;
        });
    }
    result
}

async fn take_prefetch(
    prefetch: &mut Option<Prefetch>,
    cancel: &CancellationToken,
) -> Option<(String, media::Prepared)> {
    let (key, stop, mut task) = prefetch.take()?;
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            stop.store(true, Ordering::Release);
            task.await
        },
        result = &mut task => result,
    };
    result.ok()?.ok().map(|file| (key, file))
}
/// Drops the prepared file unless it is the song that is current now.
async fn retire_prefetch(
    prefetch: &mut Option<Prefetch>,
    cancel: &CancellationToken,
) -> Result<(), ApiError> {
    if let Some((key, stopping, _)) = &*prefetch
        && !with_app(|app| {
            Ok(app
                .current_program()?
                .current_item
                .is_some_and(|item| item.cache_status == "ready" && media_key(&item) == *key))
        })?
    {
        stopping.store(true, Ordering::Release);
        let _ = take_prefetch(prefetch, cancel).await;
    }
    Ok(())
}

pub(super) fn advance(id: u64, generation: u64) -> Result<(), ApiError> {
    with_app(|app| {
        if app.native().cast.operation != id {
            return Err(error("cancelled"));
        }
        advance_locked(app, generation)
    })
}

pub(super) fn advance_locked(
    app: &mut crate::app_state::AppState,
    generation: u64,
) -> Result<(), ApiError> {
    if app.native().cast.room_held() {
        return Err(handoff::held_error());
    }
    app.native().cast.worker_mutation = true;
    let result = app.native_execute(AppStateRequest::AdvanceToNext {
        schema_version: 1,
        expected_queue_version: None,
        expected_playback_generation: generation,
        reset_av_delay: false,
        now: now(),
    });
    app.native().cast.worker_mutation = false;
    result.map(|_| ())
}

const END_SAMPLE_MAX_AGE: Duration = Duration::from_secs(6);
const END_POSITION_MARGIN: f64 = 3.0;
const END_GRACE_MAX: f64 = 6.0;
const TAIL_MIN_RATIO: f64 = 0.95;
const FREEZE_MIN_SAMPLES: u32 = 4;
const FREEZE_MIN_TIME: Duration = Duration::from_secs(6);

// Only real, consecutive PLAYING observations count. The display clock
// deliberately keeps running when the receiver clock stalls.
#[derive(Default)]
struct TailRun {
    last: Option<(f64, Instant)>,
    since: Option<Instant>,
    count: u32,
}

impl TailRun {
    fn observe(&mut self, position: Option<f64>, at: Instant) {
        let Some(position) = position else {
            *self = Self::default();
            return;
        };
        if !self
            .last
            .is_some_and(|(p, seen)| p == position && recent_end_sample(at, seen))
        {
            self.since = Some(at);
            self.count = 0;
        }
        self.last = Some((position, at));
        self.count = self.count.saturating_add(1);
    }

    fn recent(&self, now: Instant) -> Option<f64> {
        self.last
            .filter(|(_, seen)| recent_end_sample(now, *seen))
            .map(|(p, _)| p)
    }

    fn frozen(&self, now: Instant) -> bool {
        self.count >= FREEZE_MIN_SAMPLES
            && self.recent(now).is_some()
            && self
                .since
                .is_some_and(|at| now.saturating_duration_since(at) >= FREEZE_MIN_TIME)
    }
}

fn observe_eof_gap(
    client: Arc<ControlClient>,
    gap: diagnostics::EofGap,
) -> tokio_util::sync::DropGuard {
    let guard = gap.cancel.clone().drop_guard();
    tokio::spawn(async move {
        // Bound diagnostic traffic even if the successor never becomes ready.
        for i in 0..16 {
            let delay = if i < 4 {
                Duration::from_millis(250)
            } else {
                Duration::from_secs(2)
            };
            tokio::select! {
                biased;
                _ = gap.cancel.cancelled() => break,
                _ = tokio::time::sleep(delay) => {}
            }
            let poll = client.get_transport_info(&gap.cancel).await;
            gap.capture(poll.result.ok());
        }
    });
    guard
}

#[derive(Clone, Copy)]
struct EndSample {
    position: f64,
    at: Instant,
    continuous_playing: bool,
}

#[derive(Default)]
struct EndProgress {
    tail: TailRun,
    wait: tail_wait::TailWait,
    previous: Option<EndSample>,
    advancing: Option<EndSample>,
    last_playing: Option<Instant>,
    sender_clock_gap: bool,
}

impl EndProgress {
    fn observe(&mut self, state: Option<TransportState>, position: Option<f64>, at: Instant) {
        let playing = state == Some(TransportState::Playing);
        // Asked again within the same second, a clock of whole seconds has
        // not stood still. Judge it against the earlier reading later on.
        if playing
            && position.is_some()
            && self.previous.is_some_and(|previous| {
                previous.continuous_playing
                    && Some(previous.position) == position
                    && at.saturating_duration_since(previous.at) < Duration::from_millis(1500)
            })
        {
            self.last_playing = Some(at);
            return;
        }
        self.sender_clock_gap |= matches!(
            state,
            None | Some(TransportState::Unknown | TransportState::Transitioning)
        );
        self.last_playing = playing.then_some(at);
        let next = position
            .filter(|_| {
                matches!(
                    state,
                    None | Some(TransportState::Playing | TransportState::Unknown)
                )
            })
            .map(|position| EndSample {
                position,
                at,
                continuous_playing: playing,
            });
        let previous = std::mem::replace(&mut self.previous, next);
        self.advancing = next.zip(previous).and_then(|(mut sample, previous)| {
            let duration = at.checked_duration_since(previous.at)?;
            let delta = sample.position - previous.position;
            // RelTime is quantized to whole seconds on many receivers.
            if duration > END_SAMPLE_MAX_AGE || delta <= 0.0 || delta > duration.as_secs_f64() + 2.0
            {
                return None;
            }
            sample.continuous_playing &= previous.continuous_playing;
            Some(sample)
        });
    }

    fn fresh(&self, at: Instant) -> Option<EndSample> {
        self.advancing
            .filter(|sample| recent_end_sample(at, sample.at))
    }

    fn playing_recently(&self, at: Instant) -> bool {
        !self.sender_clock_gap
            && self
                .last_playing
                .is_some_and(|sample| recent_end_sample(at, sample))
    }

    fn stopped(&mut self) {
        self.tail = TailRun::default();
        self.wait = Default::default();
        self.last_playing = None;
        self.sender_clock_gap = true;
        self.previous = None;
        if let Some(sample) = self.advancing.as_mut() {
            sample.continuous_playing = false;
        }
    }
}

fn recent_end_sample(at: Instant, sample: Instant) -> bool {
    at.checked_duration_since(sample)
        .is_some_and(|age| age <= END_SAMPLE_MAX_AGE)
}

#[derive(Clone, Copy)]
struct EndDuration {
    seconds: f64,
    // Position reporting is independent of the duration used to infer EOF.
    // A real sample can belong to either timeline when their lengths disagree.
    position_limit: f64,
    source: EndDurationSource,
}

impl EndDuration {
    fn endpoint(&self) -> f64 {
        if self.source == EndDurationSource::ReceiverStrictBeyondHost {
            self.position_limit
        } else {
            self.seconds
        }
    }

    fn in_tail(&self, position: f64) -> bool {
        let end = self.endpoint();
        let overshoot = if self.receiver_is_longer() && end == self.seconds {
            self.host_overshoot()
        } else {
            END_POSITION_MARGIN
        };
        end > 0.0
            && position >= end * TAIL_MIN_RATIO
            && end - position <= END_GRACE_MAX
            && position <= end + overshoot
    }

    fn receiver_is_longer(&self) -> bool {
        matches!(
            self.source,
            EndDurationSource::HostOnMismatch | EndDurationSource::ReceiverStrictBeyondHost
        ) && self.position_limit > self.seconds
    }

    fn host_overshoot(&self) -> f64 {
        (0.03 * self.seconds).min(END_POSITION_MARGIN)
    }

    fn source_for(&self, measured: Option<f64>) -> EndDurationSource {
        if self.source == EndDurationSource::HostOnMismatch
            && self.receiver_is_longer()
            && measured.is_some_and(|p| p > self.seconds + self.host_overshoot())
        {
            EndDurationSource::ReceiverStrictBeyondHost
        } else {
            self.source
        }
    }

    fn select(host: f64, receiver: Option<f64>) -> Self {
        use EndDurationSource::*;
        let valid = |d: &f64| d.is_finite() && *d > 0.0;
        let (seconds, position_limit, source) =
            match (Some(host).filter(valid), receiver.filter(valid)) {
                (Some(h), Some(r)) if (h - r).abs() > 5.0 => (h, h.max(r), HostOnMismatch),
                (Some(h), Some(r)) => (h.min(r), h.max(r), MinimumWithinTolerance),
                (Some(h), None) => (h, h, HostOnly),
                (None, Some(r)) => (r, r, ReceiverOnly),
                (None, None) => (0.0, 0.0, Unavailable),
            };
        Self {
            seconds,
            position_limit,
            source,
        }
    }
}

struct EndPosition {
    receiver: Option<f64>,
    playing: Option<(f64, Instant)>,
    duration: EndDuration,
    host_fallback: Option<f64>,
}

impl EndPosition {
    fn at_end(
        &self,
        now: Instant,
        interval: Duration,
        delivered: bool,
    ) -> Result<Vec<EndGrace>, EndCheck> {
        let duration = self.duration.seconds;
        let longer_duration = self.duration.position_limit;
        // If the receiver reports a much longer timeline, either endpoint can
        // explain an observed stop. Require the same measured-position and
        // delivery evidence on both sides of the Host endpoint.
        if self.duration.receiver_is_longer() {
            let at_end = match self.duration.source_for(self.receiver) {
                EndDurationSource::ReceiverStrictBeyondHost => {
                    receiver_at_end(self.receiver, longer_duration)
                }
                _ => {
                    receiver_at_end(self.receiver, duration)
                        && self
                            .receiver
                            .is_some_and(|p| p <= duration + self.duration.host_overshoot())
                }
            };
            return if !at_end {
                Err(EndCheck::NotAtEnd)
            } else if !delivered {
                Err(EndCheck::DeliveryIncomplete)
            } else {
                Ok(vec![])
            };
        }
        let chose_minimum = self.duration.source == EndDurationSource::MinimumWithinTolerance
            && duration < longer_duration;
        let fallback_at_end = receiver_at_end(self.host_fallback, duration);
        let measured_at_later_end =
            chose_minimum && receiver_at_end(self.receiver, longer_duration);
        if delivered
            && (receiver_at_end(self.receiver, duration)
                || measured_at_later_end
                || fallback_at_end)
        {
            let used_min = chose_minimum
                && !measured_at_later_end
                && !receiver_at_end(self.host_fallback, longer_duration);
            return Ok(if used_min {
                vec![EndGrace::MinDuration]
            } else {
                vec![]
            });
        }
        let extrapolated = self
            .playing
            .filter(|(_, at)| recent_end_sample(now, *at))
            .map(|(position, at)| position + now.duration_since(at).as_secs_f64());
        // A suspended Host or a long gap between commands is not a slow SOAP
        // round. One polling round contains at most two bounded RPCs.
        let tolerance = (interval.as_secs_f64() + 1.0).clamp(END_POSITION_MARGIN, END_GRACE_MAX);
        let near = |position: f64, length: f64, margin: f64| {
            let remaining = length - position;
            length > 0.0
                && position > 0.0
                && remaining >= -END_POSITION_MARGIN
                && remaining <= margin.max((0.03 * length).min(END_GRACE_MAX))
        };
        // Prefer a measured position when it is sufficient on its own.
        for (position, projected) in [(self.receiver, false), (extrapolated, true)] {
            let Some(p) = position else {
                continue;
            };
            let longer_endpoint = chose_minimum && near(p, longer_duration, tolerance);
            let length = if longer_endpoint {
                longer_duration
            } else if near(p, duration, tolerance) {
                duration
            } else {
                continue;
            };
            let mut grace = Vec::new();
            if projected {
                grace.push(EndGrace::Extrapolated);
            }
            if chose_minimum && !longer_endpoint {
                grace.push(EndGrace::MinDuration);
            }
            if p < length - tolerance {
                grace.push(EndGrace::Ratio);
            } else if !near(p, length, END_POSITION_MARGIN) {
                grace.push(EndGrace::PollInterval);
            }
            if !delivered {
                grace.push(EndGrace::DeliveryWaived);
            }
            return Ok(grace);
        }
        if !delivered && fallback_at_end {
            Err(EndCheck::DeliveryIncomplete)
        } else {
            Err(EndCheck::NotAtEnd)
        }
    }
}

fn receiver_at_end(position: Option<f64>, duration: f64) -> bool {
    duration > 0.0
        && position.is_some_and(|p| p > 0.0 && (duration - p).abs() <= END_POSITION_MARGIN)
}

fn measured_position(
    relative: Option<f64>,
    origin: f64,
    duration: f64,
    stopped: bool,
    previous: Option<f64>,
) -> Option<f64> {
    let relative = relative?;
    if stopped && relative == 0.0 {
        return previous;
    }
    let measured = origin + relative;
    if duration > 0.0 && measured > duration + END_POSITION_MARGIN {
        return None;
    }
    Some(if stopped {
        measured.max(previous.unwrap_or(0.0))
    } else {
        measured
    })
}

pub(super) fn finish_song(id: u64, generation: u64) -> Result<bool, ApiError> {
    with_app(|app| finish_locked(app, id, generation))
}

/// The one commit that ends a song on the receiver.
fn finish_locked(
    app: &mut crate::app_state::AppState,
    id: u64,
    generation: u64,
) -> Result<bool, ApiError> {
    let s = &app.native().cast;
    if s.room_held()
        || s.operation != id
        || s.cancel.is_cancelled()
        || !s.connected
        || !s.output_enabled
        || !s.owns_playback
        || s.playback_generation != generation
        || s.control.is_some()
        || !app.is_current_program(generation)
    {
        return Ok(false);
    }
    advance_locked(app, generation)?;
    let next = app.current_program()?;
    // Reserve a ready successor before releasing the lock. An empty or
    // uncached head uses the same waiting state as an idle connection.
    let ready = next
        .current_item
        .is_some_and(|item| item.cache_status == "ready");
    let state = &mut app.native().cast;
    reserve_program(state, next.playback_generation, ready);
    state.receiver_state = Some("stopped");
    Ok(true)
}

fn reserve_program(s: &mut State, generation: u64, ready: bool) {
    s.phase = Phase::Active;
    s.playback_generation = generation;
    s.owns_playback = ready;
    // A capability check belongs to the connected room across program changes.
    if !matches!(s.control, Some(Control::Probe)) {
        s.control = None;
    }
    s.control_busy = ready || s.control.is_some();
    s.error_code = None;
    s.position = 0.0;
    s.duration = 0.0;
    s.l1 = false;
    s.delivered = false;
}

// Resetting or replacing the Host session still retires its receiver.
fn check_session(
    input: &crate::app_state::native_session::CurrentProgram,
    expected: u64,
) -> Result<(), ApiError> {
    if input.session_generation != expected {
        return Err(error(if input.current_item.is_some() {
            "cast_media_unavailable"
        } else {
            "cast_queue_finished"
        }));
    }
    Ok(())
}

#[derive(Clone)]
struct OutputContext<'a> {
    playing_live_seek: bool,
    entry: EnteredBy,
    context: &'a Arc<HostContext>,
    id: u64,
    client: &'a ControlClient,
    endpoint: &'a CastEndpoint,
    files: Arc<CastSession>,
    trace: &'a SessionTrace,
    connection: u64,
    cancel: &'a CancellationToken,
    stop: &'a Arc<AtomicBool>,
}
/// Fail the loopback listener at the same error boundary as a real bind.
#[cfg(test)]
pub(super) static TEST_FAIL_BIND: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub(super) static TEST_NO_LAN: AtomicBool = AtomicBool::new(false);
/// Test hook: a playing output's restart (or song change) waits after the old
/// output ended and before the new one is prepared, while this is set.
#[cfg(test)]
pub(super) static TEST_HOLD_RESTART: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub(super) static TEST_RESTART_HELD: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub(super) static TEST_HOLD_PURE_DISPATCH: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub(super) static TEST_PURE_DISPATCH_HELD: AtomicBool = AtomicBool::new(false);

/// A restart that renders the current Host DSP settings into a new file.
#[derive(Clone, Copy, Debug)]
pub(super) struct SettingsRestart {
    /// The receiver kept playing while the file was rebuilt: the new output
    /// resumes after the preparation time. None when the output was paused.
    pub started: Option<Instant>,
}

/// Where a file restart must resume: the anchor position plus the time the
/// receiver kept playing since the restart began, within the duration.
fn compensated_position(position: f64, settings: Option<SettingsRestart>, duration: f64) -> f64 {
    settings.and_then(|s| s.started).map_or(position, |at| {
        bounded_position(position + at.elapsed().as_secs_f64(), duration)
    })
}

/// `settings` and the compensation belong to the anchor's program only: a
/// newer program starts at 0 without them.
async fn start_output(
    mut resources: OutputContext<'_>,
    session_generation: u64,
    anchor: (u64, f64),
    settings: Option<SettingsRestart>,
    mut cached: Option<(String, media::Prepared)>,
) -> Result<Option<Output>, ApiError> {
    let mut seek_retried = false;
    // After a receiver dropped the Seek: rebuild the file at this target.
    let mut rebuild_at = None;
    // A keyframe start that would begin past the target is prepared once more
    // the ordinary way.
    let mut keyframe = true;
    loop {
        let input = with_app(|app| {
            let input = app.current_program()?;
            check_session(&input, session_generation)?;
            let state = &mut app.native().cast;
            if state.operation != resources.id || resources.cancel.is_cancelled() {
                return Err(error("cancelled"));
            }
            if state.handoff.retiring()
                || (state.handoff.restarting
                    && (input.playback_generation != anchor.0
                        || input
                            .current_item
                            .as_ref()
                            .is_none_or(|i| i.cache_status != "ready")))
            {
                return Err(error("stale_player"));
            }
            if input
                .current_item
                .as_ref()
                .is_none_or(|item| item.cache_status != "ready")
            {
                reserve_program(state, input.playback_generation, false);
                state.receiver_state = Some("stopped");
                app.native().revision += 1;
                return Ok(None);
            }
            Ok(Some((input, state.mode, state.delivery_reason())))
        })?;
        let Some((input, mode, reason)) = input else {
            return Ok(None);
        };
        let generation = input.playback_generation;
        if matches!(resources.entry, EnteredBy::AutoAdvance) && generation != anchor.0 {
            resources.entry = EnteredBy::ManualSelect;
        }
        let same_program = generation == anchor.0;
        let position = if same_program { anchor.1 } else { 0.0 };
        let settings = settings.filter(|_| same_program);
        let duration = input.current_item.as_ref().map_or(0.0, item_duration);
        let cancel = resources.cancel.child_token();
        let attempt = start_output_once(
            OutputContext {
                playing_live_seek: resources.playing_live_seek && same_program,
                cancel: &cancel,
                ..resources.clone()
            },
            input,
            mode,
            reason,
            Resume {
                position,
                settings,
                rebuild_at: rebuild_at.filter(|_| same_program),
                duration,
                keyframe,
            },
            cached.take(),
        );
        tokio::pin!(attempt);
        let result = tokio::select! {
            biased;
            _ = program_superseded(generation) => {
                cancel.cancel();
                attempt.await
            }
            result = &mut attempt => result,
        };
        if result.is_err() {
            resources
                .trace
                .failed_start(generation, cancel.is_cancelled());
            // A lost listener cannot be fixed by retrying Seek or changing
            // delivery mode. Preserve actual preparation/backend failures.
            if !result.as_ref().is_err_and(is_local_pipeline_failure) {
                check_endpoint(resources.endpoint, resources.cancel)?;
            }
        }
        // The first attempt has already retired its producer and URI. Retry the
        // same anchor only while this connection still owns this program.
        // A receiver that dropped the Seek is retried once with a file that
        // starts at the keyframe before the compensated target, measured now
        // (seek_unreliable is set for the session).
        if result
            .as_ref()
            .is_err_and(|e| e.code == "cast_seek_ignored")
            && !seek_retried
        {
            seek_retried = true;
            rebuild_at = same_program.then(|| compensated_position(position, settings, duration));
            continue;
        }
        if result
            .as_ref()
            .is_err_and(|e| e.code == "cast_keyframe_overshoot")
            && keyframe
        {
            keyframe = false;
            continue;
        }
        let fallback = result.as_ref().err().and_then(|e| match e.code.as_str() {
            "cast_live_rejected" => Some(diagnostics::DeliveryReason::AutoFallbackRejected),
            "cast_not_requested" => Some(diagnostics::DeliveryReason::AutoFallbackNoRequest),
            "cast_live_unsupported" => Some(diagnostics::DeliveryReason::AutoFallbackUnsupported),
            _ => None,
        });
        if let Some(fallback) = fallback
            && with_app(|app| {
                if !app.is_current_program(generation) {
                    return Ok(false);
                }
                let s = &mut app.native().cast;
                Ok(s.operation == resources.id
                    && !resources.cancel.is_cancelled()
                    && s.output_enabled
                    && s.fallback_to_file(fallback))
            })?
        {
            resources.entry = EnteredBy::AutoFallback;
            continue;
        }
        let after = with_app(|app| app.current_program())?;
        if resources.cancel.is_cancelled() || generation == after.playback_generation {
            return result.map(Some);
        }
        resources.entry = EnteredBy::ManualSelect;
        // A playlist edit can win while mux/Set/Play is in flight. Retire that
        // output and prepare the latest AppState program, retaining ownership.
        if let Ok(mut out) = result {
            if let Some(live) = out.live.take() {
                live.stop().await;
            }
            // It did start, and then somebody left it.
            resources.trace.ended(out.id, EndedBy::Manual);
            resources.trace.complete_output(out.id, Default::default());
        }
        resources.endpoint.clear_generation();
        if with_app(|app| Ok(app.native().cast.reconnect.is_some()))? {
            return Err(error("cast_reconnect_superseded"));
        }
    }
}

/// Result of positioning a just-started file with SOAP Seek.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SeekOutcome {
    /// RelTime moved to the target (within the elapsed play time).
    Verified,
    /// The receiver reports no usable RelTime, or the target is too close to
    /// the file start to tell; keep the Seek, RelTime polls correct the clock.
    Unconfirmed,
    /// RelTime stayed outside the target window after two Seeks.
    Ignored,
    /// The receiver never reported PLAYING; no Seek was sent.
    NotPlaying,
    /// The Seek request itself failed (SOAP fault, transport error).
    RequestFailed,
}
impl SeekOutcome {
    fn code(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unconfirmed => "unconfirmed",
            Self::Ignored => "ignored",
            Self::NotPlaying => "not_playing",
            Self::RequestFailed => "request_failed",
        }
    }
    /// The receiver cannot be positioned by Seek: rebuild at the target.
    fn needs_rebuild(self) -> bool {
        matches!(self, Self::Ignored | Self::NotPlaying | Self::RequestFailed)
    }
}

/// RelTime is often whole seconds and may lag the Seek a little.
const SEEK_TOLERANCE_S: f64 = 3.0;

/// Time from publishing a restarted file to its first frame on the receiver
/// (Stop, SetAVTransportURI, Play): added to a keyframe resume target.
const KEYFRAME_PUBLISH_LEAD_S: f64 = 1.0;
/// T3 copy time assumed before one was measured on this connection.
const DEFAULT_T3_PREP_S: f64 = 1.0;
/// Bytes per second assumed when copying a cut file (phone storage).
const CUT_COPY_BYTES_PER_S: f64 = 150_000_000.0;
/// Largest distance between a keyframe resume start and its target; beyond
/// it (a long GOP, the last group of a song) the file is sought instead.
const KEYFRAME_RESUME_MAX_DEVIATION_S: f64 = SEEK_TOLERANCE_S;

/// Whether a keyframe resume starting at `origin` is close enough to `target`.
pub(super) fn keyframe_resume_fits(origin: f64, target: f64) -> bool {
    (origin - target).abs() <= KEYFRAME_RESUME_MAX_DEVIATION_S
}

/// A rebuild for `rebuild_at` produced a file starting at `origin` that cannot
/// be what was asked for: origin 0 while the target is past SEEK_TOLERANCE_S.
/// A target within the tolerance may legitimately start at the first
/// keyframe (0 s); that is indistinguishable within RelTime precision.
pub(super) fn rebuild_lost_target(rebuild_at: Option<f64>, origin: f64) -> bool {
    rebuild_at.is_some_and(|target| target > SEEK_TOLERANCE_S) && origin <= 0.0
}

/// Whether a RelTime reading shows an applied Seek to `offset`: not before it
/// (minus tolerance) and not beyond the time played since the Seek (plus
/// tolerance), so a receiver still reporting an old, later position fails.
pub(super) fn seek_applied(at: f64, offset: f64, played: f64) -> bool {
    at + SEEK_TOLERANCE_S >= offset && at <= offset + played.max(0.0) + SEEK_TOLERANCE_S
}

/// Seek a started file once the receiver plays it. Some receivers (an IJK
/// player) answer a Seek sent during TRANSITIONING with 200 OK and then play
/// from the start, so wait for PLAYING, confirm with RelTime and retry once.
/// Bounds: PLAYING wait 6 s, then at most two Seeks with a 4 s check each
/// (each SOAP call has its own timeout; a call may end past a deadline).
async fn seek_started_file(
    client: &ControlClient,
    track: &mut Track,
    (id, trace, connection, output_id): (u64, &SessionTrace, u64, u64),
    (endpoint, generation): (&CastEndpoint, u64),
    offset: f64,
    sought: &mut Option<Instant>,
    cancel: &CancellationToken,
) -> Result<(SeekOutcome, u8), ApiError> {
    const PLAYING_WAIT: Duration = Duration::from_secs(6);
    const VERIFY_WAIT: Duration = Duration::from_secs(4);
    let pause = |d: Duration| async move {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(error("cancelled")),
            _ = tokio::time::sleep(d) => Ok(()),
        }
    };
    let playing_by = Instant::now() + PLAYING_WAIT;
    let mut last = None;
    loop {
        let op = soap(client.get_transport_info(cancel)).await;
        trace.record_operation(Some(connection), Some(output_id), &op);
        last = op.result.ok().or(last);
        if last == Some(TransportState::Playing) {
            attempt_saw(id, last);
            break;
        }
        if Instant::now() >= playing_by {
            attempt_saw(id, last);
            return Ok((SeekOutcome::NotPlaying, 0));
        }
        if let Err(cancelled) = pause(Duration::from_millis(250)).await {
            attempt_saw(id, last);
            return Err(cancelled);
        }
    }
    let mut attempts = 0u8;
    loop {
        attempts += 1;
        endpoint.reset_file_pacing(generation);
        let sent = record(
            trace,
            connection,
            Some(output_id),
            soap(client.seek(Duration::from_secs_f64(offset), cancel)).await,
        );
        if cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        if sent.is_err() {
            return Ok((SeekOutcome::RequestFailed, attempts));
        }
        // Too close to the file start: 0 s and the target look the same.
        if offset <= SEEK_TOLERANCE_S {
            return Ok((SeekOutcome::Unconfirmed, attempts));
        }
        let seeked = Instant::now();
        *sought = Some(seeked);
        let verify_by = seeked + VERIFY_WAIT;
        let mut seen = None;
        while Instant::now() < verify_by {
            pause(Duration::from_millis(500)).await?;
            let Ok((op, relation, _)) =
                tokio::time::timeout(MONITOR_TIMEOUT, track.position(client, cancel)).await
            else {
                continue;
            };
            if relation == TrackRelation::Different {
                continue;
            }
            trace.record_operation(Some(connection), Some(output_id), &op);
            if let Ok(Some(at)) = op.result.map(|info| info.position) {
                let at = at.as_secs_f64();
                if seek_applied(at, offset, seeked.elapsed().as_secs_f64()) {
                    return Ok((SeekOutcome::Verified, attempts));
                }
                seen = Some(at);
            }
        }
        match seen {
            Some(_) if attempts < 2 => continue,
            Some(_) => return Ok((SeekOutcome::Ignored, attempts)),
            None => return Ok((SeekOutcome::Unconfirmed, attempts)),
        }
    }
}

/// Start window for a live output: a reader that stays connected ends it at
/// once; short ranged reconnects past the limit mean the receiver reads live
/// as a seekable file and never plays it. The window starts when Play is
/// observed; the counters include requests since publication.
const LIVE_CONSUMPTION_WINDOW: Duration = Duration::from_secs(6);
/// Requests that were each bounded, got media bytes and closed at once.
const LIVE_CHURN_LIMIT: u32 = 20;
/// Once the churn limit is reached, a live read that is still open gets this
/// long to become sustained (LIVE_SUSTAINED plus margin) before the verdict.
const LIVE_ACTIVE_GRACE: Duration = Duration::from_millis(2500);

/// Verdict for a live start from its read facts, or None to keep watching.
/// `churn_for` is how long the churn limit has been reached. A sustained
/// reader always wins; churn is final only when no read is still open or the
/// open one did not become sustained within the grace.
pub(super) fn live_verdict(
    facts: &LiveConsumptionFacts,
    churn_for: Option<Duration>,
) -> Option<&'static str> {
    if facts.sustained {
        return Some("sustained");
    }
    let churn_for = churn_for.filter(|_| facts.churned >= LIVE_CHURN_LIMIT)?;
    (facts.active == 0 || churn_for >= LIVE_ACTIVE_GRACE).then_some("range_churn")
}

/// Watch how the receiver reads a just-started live generation. Returns the
/// recorded evidence and whether live delivery is unusable for it.
async fn live_consumption(
    endpoint: &CastEndpoint,
    generation: u64,
    cancel: &CancellationToken,
) -> (diagnostics::LiveConsumption, bool) {
    let deadline = tokio::time::Instant::now() + LIVE_CONSUMPTION_WINDOW;
    let mut facts = LiveConsumptionFacts::default();
    let mut churn_since = None;
    let outcome = loop {
        match endpoint.live_consumption(generation) {
            Some(current) => facts = current,
            None => break "generation_ended",
        }
        if facts.churned >= LIVE_CHURN_LIMIT {
            churn_since.get_or_insert_with(Instant::now);
        }
        if let Some(verdict) = live_verdict(&facts, churn_since.map(|at: Instant| at.elapsed())) {
            break verdict;
        }
        // A pending churn verdict is bounded by LIVE_ACTIVE_GRACE instead.
        if churn_since.is_none() && tokio::time::Instant::now() >= deadline {
            break "window_elapsed";
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break "cancelled",
            _ = tokio::time::sleep(Duration::from_millis(200)) => {}
        }
    };
    (
        diagnostics::LiveConsumption {
            requests: facts.requests,
            bounded_ranges: facts.bounded_ranges,
            short_closes: facts.short_closes,
            churned: facts.churned,
            sustained: facts.sustained,
            outcome,
        },
        outcome == "range_churn",
    )
}

/// Where an output starts and how a file restart reaches that point.
#[derive(Clone, Copy, Debug)]
struct Resume {
    /// Anchor position on the source timeline.
    position: f64,
    /// New file settings for the anchor's program (compensation source).
    settings: Option<SettingsRestart>,
    /// Rebuild the file at this target without Seek (the receiver dropped one).
    rebuild_at: Option<f64>,
    /// Item duration in seconds when known (0 otherwise), for bounding targets.
    duration: f64,
    /// Keyframe resume allowed (cleared after a keyframe start overshot).
    keyframe: bool,
}

/// A stop flag for one attempt's media preparation, set when the attempt is
/// cancelled (a newer program) or the connection stops. Preparation of a
/// superseded program ends at once instead of finishing a complete render.
/// A published growing file keeps rendering until its generation is
/// abandoned or the connection stops. The watcher ends with the last flag.
pub(super) fn attempt_stop(
    cancel: &CancellationToken,
    connection: &Arc<AtomicBool>,
) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let watch = Arc::downgrade(&flag);
    let (cancel, connection) = (cancel.clone(), connection.clone());
    tokio::spawn(async move {
        while let Some(flag) = watch.upgrade() {
            if connection.load(Ordering::Acquire) {
                flag.store(true, Ordering::Release);
                break;
            }
            drop(flag);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    if let Some(flag) = watch.upgrade() {
                        flag.store(true, Ordering::Release);
                    }
                    break;
                }
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    });
    flag
}

async fn start_output_once(
    resources: OutputContext<'_>,
    snap: crate::app_state::native_session::CurrentProgram,
    mode: Mode,
    reason: diagnostics::DeliveryReason,
    resume: Resume,
    cached: Option<(String, media::Prepared)>,
) -> Result<Output, ApiError> {
    let Resume {
        position,
        settings,
        rebuild_at,
        duration: known_duration,
        keyframe,
    } = resume;
    let OutputContext {
        playing_live_seek,
        entry,
        context,
        id,
        client,
        endpoint,
        files,
        trace,
        connection,
        cancel,
        stop,
    } = resources;
    if cancel.is_cancelled() {
        return Err(error("cancelled"));
    }
    let item = snap
        .current_item
        .ok_or_else(|| error("cast_queue_finished"))?;
    if item.cache_status != "ready" {
        return Err(error("cast_media_unavailable"));
    }
    let generation = update(id, |s| {
        s.generation += 1;
        s.l1 = false;
        s.composited = None;
        s.composite_fallback = None;
        s.delivered = false;
        s.track_error = None;
        if s.reconnect.is_none() {
            s.clear_published_resume();
        }
        if s.playback_generation != snap.playback_generation {
            // Next starts a new program even if the previous one was paused.
            s.paused = false;
        }
        s.playback_generation = snap.playback_generation;
        s.phase = Phase::Connecting;
        // Keep the local handback point until preparation and receiver Play
        // succeed. A failed preparation never acquired a receiver position.
        s.position = position;
        s.handback_position = None;
        s.duration = 0.0;
        s.receiver_state = None;
        s.generation
    })
    .ok_or_else(|| error("cancelled"))?;
    // Register the new program and its anchor before reporting loss. A
    // manual Next has already advanced the queue, and recovery rejects
    // the old generation. Still fail before any live or file preparation.
    check_endpoint(endpoint, cancel)?;
    let (seek_unreliable, keyframe_recovery) = with_app(|app| {
        let cast = &app.native().cast;
        // After a playback stall, use the normal checked SOAP Seek for
        // seekable copies. Keep the keyframe fallback for dropped Seeks
        // and other reconnects. Growing renders keep their own origin.
        let keyframe = cast
            .reconnect
            .as_ref()
            .is_some_and(|r| r.cause != "cast_receiver_stalled" || cast.seek_unreliable);
        Ok((cast.seek_unreliable, keyframe))
    })?;
    // A receiver known to drop Seek gets a file that already starts at the
    // compensated target (measured before preparation); no Seek follows.
    let rebuild_at = rebuild_at.or_else(|| {
        (mode == Mode::File && seek_unreliable && settings.is_some())
            .then(|| compensated_position(position, settings, known_duration))
    });
    let render_stop = attempt_stop(cancel, stop);
    let output_id = trace.begin_output(
        &client.renderer().context,
        OutputConfig {
            cell: None,
            reason,
            mode: if mode == Mode::Live {
                diagnostics::Mode::Live
            } else {
                diagnostics::Mode::File
            },
            mime: diagnostics::Mime::Ts,
            preflight: Default::default(),
        },
    );
    trace.entered(output_id, snap.playback_generation, entry);
    let mut prefetch_hit = false;
    for event in endpoint
        .diagnostics()
        .stages
        .iter()
        .filter(|e| e.stage == crate::dlna::cast_http::HttpStage::Listener)
    {
        trace.http_at(output_id, trace.elapsed(), event);
    }
    let mut live = None;
    // File delivery: what the published file renders, and why later DSP
    // edits cannot be rendered for this source.
    let mut file_profile: Option<(media::Baked, Option<&'static str>)> = None;
    // Source seconds at the first keyframe in the published file. Receiver
    // clocks and Seek targets are relative to this point.
    let mut file_origin = 0.0;
    let mut growing_file = false;
    let mut file_growth = None;
    // The L1 file was rendered completely before publication.
    let mut complete_render = false;
    let mut complete_file = None;
    // Keyframe resume (tail-reading receivers): the predicted target of a T3
    // keyframe start, and the target of an L1 cut.
    let mut keyframe_start_at = None;
    let mut keyframe_cut = None;
    let duration;
    let origin;
    let published = if mode == Mode::Live {
        let producer = media::live(
            context.clone(),
            item.clone(),
            position,
            (id, generation),
            cancel,
        )
        .await?;
        trace.output_preflight(output_id, producer.preflight.clone());
        origin = producer.stream.snapshot().start.unwrap().source_start_us as f64 / 1_000_000.0;
        let publication = endpoint.publish_live(generation, producer.stream.clone(), TsMime::Mp2t);
        match publication {
            Ok(p) => {
                live = Some(producer);
                duration = item_duration(&item);
                p
            }
            Err(cause) => {
                producer.stop().await;
                return Err(publish_error(cause));
            }
        }
    } else {
        // The Host settings this file must carry, read once at preparation;
        // later edits regenerate it (the run loop's debounce).
        let wanted = with_app(|app| Ok(media::Baked::current(app, &item)))?
            .unwrap_or_else(|| media::Baked::neutral(&item));
        // A receiver that reads a file's end before playing cannot start a
        // growing file; it gets a complete render instead.
        let tail_reader = endpoint.reads_file_tail();
        // A receiver that reads the file tail first (an IJK player) shows a
        // broken picture for a moment when a Seek lands inside a group of the
        // file it just started. Settings restarts for it start the new file
        // at a keyframe instead, without a Seek: a T3 copy at the keyframe
        // before the predicted target, an L1 render cut at the keyframe
        // nearest the exact target once the render is complete.
        let keyframe_resume = keyframe
            && settings.is_some()
            && tail_reader
            && rebuild_at.is_none()
            && !seek_unreliable;
        let neutral = wanted.is_neutral() && wanted.track == item.selected_audio_variant_id;
        if keyframe_resume && neutral {
            let lead = if settings.and_then(|s| s.started).is_some() {
                with_app(|app| Ok(app.native().cast.t3_prep))?
                    .map_or(DEFAULT_T3_PREP_S, |prep| prep.as_secs_f64())
                    + KEYFRAME_PUBLISH_LEAD_S
            } else {
                0.0
            };
            keyframe_start_at = Some(bounded_position(
                compensated_position(position, settings, known_duration) + lead,
                known_duration,
            ));
        }
        let preparing = Instant::now();
        let prepared = match cached.filter(|(key, prepared)| {
            *key == media_key(&item)
                && position == 0.0
                && rebuild_at.is_none()
                && keyframe_start_at.is_none()
                && prepared.baked == wanted
        }) {
            Some((_, prepared)) => {
                prefetch_hit = true;
                prepared
            }
            None => media::file(
                context.clone(),
                files.clone(),
                item.clone(),
                wanted,
                rebuild_at.or(keyframe_start_at).unwrap_or(position),
                rebuild_at.is_some() || keyframe_start_at.is_some() || keyframe_recovery,
                tail_reader,
                render_stop.clone(),
            )
            .await
            .map_err(|_| error("cast_prepare_failed"))??,
        };
        let mut prepared = prepared;
        if prepared.growth.is_none() && !prefetch_hit {
            let prep = preparing.elapsed();
            update(id, |s| s.t3_prep = Some(prep));
        }
        // A complete L1 render for a keyframe resume: start the published
        // file at the keyframe nearest where the receiver should be when it
        // starts playing. A failed cut keeps the render and its Seek.
        if keyframe_resume && prepared.growth.is_some() && !prepared.keyframes.is_empty() {
            let started = settings.and_then(|s| s.started).is_some();
            let base = compensated_position(position, settings, known_duration)
                + if started {
                    KEYFRAME_PUBLISH_LEAD_S
                } else {
                    0.0
                };
            let pick = |target: f64| {
                media::nearest_keyframe(&prepared.keyframes, (target * 1_000_000.0) as i64)
                    .map(|index| prepared.keyframes[index])
            };
            // A copy takes time only when the group is not the file start:
            // estimate it from the bytes after that group.
            let target = match pick(base) {
                Some((_, offset)) if started && offset > 0 => {
                    let copied = prepared.file.summary.bytes.saturating_sub(offset) as f64;
                    base + copied / CUT_COPY_BYTES_PER_S
                }
                _ => base,
            };
            match pick(target) {
                // Too far from the target (a long GOP, the last group): keep
                // the complete render and its checked Seek.
                Some((start_us, _))
                    if !keyframe_resume_fits(start_us as f64 / 1_000_000.0, target) => {}
                Some((_, 0)) => keyframe_cut = Some(target),
                Some((start_us, offset)) => {
                    let session = files.clone();
                    let source = prepared.file;
                    let stop = render_stop.clone();
                    let cut = tokio::task::spawn_blocking(move || {
                        let cut =
                            media::cut_at_keyframe(&session, &source, offset, start_us, &stop);
                        (cut, source)
                    })
                    .await
                    .map_err(|_| error("cast_prepare_failed"))?;
                    match cut {
                        (Ok(cut), _) => {
                            prepared.file = cut;
                            prepared.growth = None;
                            prepared.origin = start_us as f64 / 1_000_000.0;
                            keyframe_cut = Some(target);
                        }
                        // A song change, disconnect or recovery cancellation
                        // ends the attempt; nothing was published yet.
                        (Err(_), _)
                            if cancel.is_cancelled() || render_stop.load(Ordering::Acquire) =>
                        {
                            return Err(error("cancelled"));
                        }
                        (Err(_), source) => prepared.file = source,
                    }
                }
                None => {}
            }
        }
        // A T3 keyframe start that begins past where the receiver is now
        // cannot be sought back: prepare it once more the ordinary way (from
        // 0 with a Seek). The current position is used without the expected
        // start lead, since a receiver may start much faster than that lead.
        if keyframe_start_at.is_some() && prepared.growth.is_none() && prepared.origin > 0.0 {
            let now = compensated_position(position, settings, known_duration);
            if prepared.origin > now + KEYFRAME_RESUME_MAX_DEVIATION_S {
                trace.complete_output(output_id, Default::default());
                return Err(error("cast_keyframe_overshoot"));
            }
        }
        trace.output_preflight(output_id, prepared.preflight);
        duration = prepared.file.summary.duration_us as f64 / 1_000_000.0
            + prepared.file.summary.source_start_us as f64 / 1_000_000.0;
        file_profile = Some((prepared.baked, prepared.refusal));
        file_origin = prepared.origin;
        complete_render =
            tail_reader && (prepared.growth.is_some() || !prepared.keyframes.is_empty());
        // SetURI starts the file here. A successful Seek SOAP response alone
        // does not mean the receiver applied it; RelTime corrects the clock.
        origin = file_origin;
        match prepared.growth {
            Some(growth) => {
                growing_file = true;
                file_growth = Some(growth.clone());
                endpoint.publish_growing_file(generation, prepared.file, growth, TsMime::Mp2t)
            }
            None => {
                let file = Arc::new(prepared.file);
                let published =
                    endpoint.publish_shared_file(generation, file.clone(), TsMime::Mp2t);
                complete_file = Some(file);
                published
            }
        }
        .map_err(publish_error)?
    };
    trace.prepared(output_id, prefetch_hit);
    // Preparation can outlast a program change: publish only for the current
    // program and connection operation.
    let current = with_app(|app| {
        Ok(app.is_current_program(snap.playback_generation) && app.native().cast.operation == id)
    })?;
    // A rebuild that still produced a file from 0 for a target past the RelTime
    // tolerance would replay the song while claiming the target: a
    // preparation failure, before the receiver is told about the file.
    if mode == Mode::File && rebuild_lost_target(rebuild_at, file_origin) {
        endpoint.clear_generation();
        trace.complete_output(output_id, Default::default());
        return Err(error("cast_prepare_failed"));
    }
    if cancel.is_cancelled() || !current {
        if let Some(producer) = live {
            producer.stop().await;
        }
        endpoint.clear_generation();
        trace.complete_output(output_id, Default::default());
        return Err(error(if cancel.is_cancelled() {
            "cancelled"
        } else {
            "stale_player"
        }));
    }
    let sinks = query_capabilities(client, id, trace, connection, Some(output_id), cancel).await;
    if !with_app(|app| {
        Ok(!app.native().cast.handoff.restarting
            || app.is_current_program(snap.playback_generation))
    })? {
        if let Some(producer) = live {
            producer.stop().await;
        }
        endpoint.clear_generation();
        trace.complete_output(output_id, Default::default());
        return Err(error("stale_player"));
    }
    let auto_live = mode == Mode::Live
        && matches!(
            reason,
            diagnostics::DeliveryReason::Learned | diagnostics::DeliveryReason::AutoDefaultLive
        );
    let delivery = if auto_live {
        DeliveryPolicy::AutoLive
    } else if playing_live_seek
        && mode == Mode::Live
        && matches!(reason, diagnostics::DeliveryReason::Manual)
    {
        DeliveryPolicy::LiveSeek
    } else {
        DeliveryPolicy::RetryOnce
    };
    let transition = trace.begin_transition(output_id);
    let mut started = record(
        trace,
        connection,
        Some(output_id),
        client
            .start_observed(
                StartRequest {
                    uri: &published.uri,
                    title: &item.display_title,
                    file: published.length.map(|size| FileMetadata {
                        size,
                        duration: Duration::from_secs_f64((duration - file_origin).max(0.0)),
                    }),
                    capabilities: CapabilityQuery::Known(sinks),
                },
                cancel,
                Some((endpoint, generation, delivery)),
                transition.clone(),
            )
            .await,
    );
    let accepted = Instant::now();
    let mut playing = None;
    let replacement = mode == Mode::Live && !matches!(entry, EnteredBy::Initial);
    let mut live_handback = LiveHandback::default();
    let mut track = Track::after_start(client, published.uri, &started, cancel, |at, state| {
        if let Some(trace) = &transition {
            trace.starting_alias(at, state);
        }
        if state == Some(TransportState::Playing) {
            playing = Some(at);
            if replacement {
                live_handback.replacement_started = Some(at);
            }
        }
    })
    .await;
    // A receiver that reads the live URI only as short ranged windows never
    // starts playback. Auto retries with file delivery; a manual choice reports it.
    // The receiver plays during the check: its duration counts toward the
    // output clock, which starts at commit below.
    let mut live_check = Duration::ZERO;
    if started.is_ok() && mode == Mode::Live {
        let checking = Instant::now();
        let (facts, unsupported) = live_consumption(endpoint, generation, cancel).await;
        live_check = checking.elapsed();
        trace.live_consumption(output_id, facts);
        if unsupported {
            if let Some(producer) = live {
                producer.stop().await;
            }
            endpoint.clear_generation();
            trace.complete_output(output_id, Default::default());
            return Err(error("cast_live_unsupported"));
        }
    }
    // A file restarted while the receiver kept playing resumes after the
    // preparation time, not at the moment the restart began. A rebuilt file
    // already starts there; a growing file plays from its keyframe origin.
    // The receiver started: a keyframe start still more than the limit ahead
    // of where it should be (an unexpectedly fast start) is replaced once by
    // the ordinary file with a Seek; a Seek cannot move back before the
    // file start.
    if started.is_ok()
        && keyframe_start_at.is_some()
        && file_origin
            > compensated_position(position, settings, duration) + KEYFRAME_RESUME_MAX_DEVIATION_S
    {
        endpoint.clear_generation();
        trace.complete_output(output_id, Default::default());
        return Err(error("cast_keyframe_overshoot"));
    }
    let (strategy, target) = if let Some(rebuild) = rebuild_at {
        // The rebuilt file starts before the media end (media::file); a
        // target past it is recorded at the end it was kept to.
        ("rebuild", bounded_position(rebuild, duration))
    } else if let Some(target) = keyframe_cut {
        ("keyframe_cut", bounded_position(target, duration))
    } else if let Some(target) = keyframe_start_at.filter(|_| {
        // A copy from 0 for a later target lacked media facts, or the start is
        // too far behind (a long GOP): Seek within the file instead.
        !rebuild_lost_target(keyframe_start_at, file_origin)
            && keyframe_resume_fits(
                file_origin,
                compensated_position(position, settings, duration),
            )
    }) {
        ("keyframe_start", bounded_position(target, duration))
    } else if growing_file && !complete_render {
        ("growing_origin", file_origin)
    } else if mode == Mode::File
        && tail_start::TailStart::near(file_origin, duration)
        && with_app(|app| {
            Ok(app
                .native()
                .cast
                .reconnect
                .as_ref()
                .is_some_and(|retry| retry.replay == Replay::Now))
        })?
    {
        // Without a clock nobody can tell whether a Seek was followed, and so
        // how long the receiver has to play. The file begins shortly before.
        ("tail_replay", file_origin)
    } else {
        (
            "seek",
            compensated_position(position, settings.filter(|_| mode == Mode::File), duration),
        )
    };
    let mut file_start = None;
    let mut sought = None;
    if started.is_ok() && mode == Mode::File && strategy == "seek" && target > file_origin {
        // Play succeeded: the receiver plays from the file origin until the
        // Seek is confirmed.
        update(id, |s| begin_seek_check(s, file_origin));
        match seek_started_file(
            client,
            &mut track,
            (id, trace, connection, output_id),
            (endpoint, generation),
            target - file_origin,
            &mut sought,
            cancel,
        )
        .await
        {
            Ok(outcome) => file_start = Some(outcome),
            Err(e) => started = Err(e),
        }
    }
    if mode == Mode::File
        && (settings.is_some() || file_start.is_some() || complete_render || rebuild_at.is_some())
    {
        trace.file_restart(
            output_id,
            diagnostics::FileRestart {
                strategy,
                target_s: (target * 10.0).round() / 10.0,
                origin_s: (file_origin * 10.0).round() / 10.0,
                compensation_ms: ((target - position).max(0.0) * 1000.0) as u64,
                complete_render,
                seek_attempts: file_start.map_or(0, |(_, attempts)| attempts),
                // Only a Seek actually sent has an offset (not_playing sends none).
                seek_offset_ms: file_start
                    .filter(|(_, attempts)| *attempts > 0)
                    .map_or(0, |_| {
                        ((target - file_origin).max(0.0) * 1000.0).ceil() as u64
                    }),
                seek: file_start.map_or("not_needed", |(outcome, _)| outcome.code()),
            },
        );
    }
    if file_start.is_some_and(|(outcome, _)| outcome.needs_rebuild()) && !seek_unreliable {
        // This receiver cannot be positioned by Seek (dropped, refused or not
        // playing yet). Remember it for this connection and rebuild once at
        // the keyframe before the compensated target (start_output).
        update(id, |s| s.seek_unreliable = true);
        endpoint.clear_generation();
        trace.complete_output(output_id, Default::default());
        return Err(error("cast_seek_ignored"));
    }
    // Verified: the receiver plays from the target. Otherwise RelTime polls
    // correct the clock from the file origin, as before.
    let clock_origin = if file_start.is_some_and(|(outcome, _)| outcome == SeekOutcome::Verified) {
        target
    } else {
        origin
    };
    let mut tail_start = tail_start::TailStart::default();
    tail_start.anchor(clock_origin, duration, sought.unwrap_or(accepted));
    // The last second can be over by now, so STOPPED is no loss there.
    let sung = clock_origin > origin && tail_start.near_end();
    if sung {
        // At the target of the Seek, but perhaps still loading. The first
        // ordinary poll could come too late to see it play.
        let op = soap(client.get_transport_info(cancel)).await;
        trace.record_operation(Some(connection), Some(output_id), &op);
        playing = matches!(op.result, Ok(TransportState::Playing)).then(Instant::now);
    }
    if started.is_ok() && !sung {
        match confirm_reconnected_transport(id, client, trace, connection, output_id, cancel).await
        {
            Ok(Some(at)) => {
                playing.get_or_insert(at);
                if replacement {
                    live_handback.replacement_started.get_or_insert(at);
                }
            }
            Ok(_) => {}
            Err(e) => {
                if let Some(producer) = live {
                    producer.stop().await;
                }
                endpoint.clear_generation();
                return Err(e);
            }
        }
    }
    if let Err(e) = started {
        if let Some(producer) = live {
            producer.stop().await;
        }
        endpoint.clear_generation();
        return Err(if e.code == "cast_receiver_stalled" {
            trace.receiver_end(output_id, diagnostics::ReceiverEnd::Stalled);
            if auto_live {
                error("cast_not_requested")
            } else {
                e
            }
        } else if !cancel.is_cancelled() && matches!(e.code.as_str(), "connect" | "io" | "timeout")
        {
            trace.receiver_end(output_id, diagnostics::ReceiverEnd::Unreachable);
            error("cast_receiver_unreachable")
        } else if mode == Mode::File && !cancel.is_cancelled() {
            error("cast_retry_live")
        } else if mode == Mode::Live
            && !cancel.is_cancelled()
            && (matches!(e.code.as_str(), "soap_fault" | "invalid_soap")
                || (auto_live && e.code == "http_status"))
        {
            trace.complete_output(output_id, Default::default());
            error("cast_live_rejected")
        } else {
            e
        });
    }
    if cancel.is_cancelled() {
        if let Some(producer) = live {
            producer.stop().await;
        }
        return Err(error("cancelled"));
    }
    let committed = with_app(|app| {
        if !app.is_current_program(snap.playback_generation) {
            return Err(error("stale_player"));
        }
        confirm_takeover(app, id, cancel)?;
        app.native_execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: item.id.clone(),
            now: now(),
        })?;
        let s = &mut app.native().cast;
        s.resumed();
        s.phase = Phase::Active;
        s.owns_playback = true;
        // L1 means the Host's DSP edits reach the receiver: applied live, or
        // rendered into a regenerated file.
        s.l1 = live.as_ref().is_some_and(|live| live.l1)
            || file_profile
                .as_ref()
                .is_some_and(|(_, refusal)| refusal.is_none());
        s.l1_refusal = live
            .as_ref()
            .and_then(|live| live.refusal)
            .or_else(|| file_profile.as_ref().and_then(|(_, refusal)| *refusal));
        s.composited = None;
        s.composite_fallback = None;
        s.connected = true;
        s.admit_volume_delivery(mode);
        s.paused = false;
        if let Some(retry) = s.reconnect.take() {
            tail_start.reconnected((retry.replay != Replay::None).then_some(retry.attempt));
            s.resume = None;
            s.clear_published_resume();
            if retry.was_paused {
                s.control = Some(Control::Pause);
                s.control_busy = true;
            }
        }
        s.duration = duration;
        s.file_origin = file_origin;
        s.position = clock_origin;
        s.handback_position = None;
        let previous = s.last_live_relative.take();
        if replacement {
            live_handback.previous = previous;
        }
        s.file_regenerating = false;
        s.file_settings = file_profile
            .as_ref()
            .map(|(baked, _)| (baked.offset_ms, baked.key_shift));
        // Only a committed settings rebuild is confirmed; any other output
        // (new song, seek, reconnect) retires an earlier confirmation.
        s.file_applied = match (settings, &file_profile) {
            (Some(_), Some((baked, _))) => {
                s.file_applied_sequence += 1;
                Some(FileApplied {
                    sequence: s.file_applied_sequence,
                    connection: id,
                    item_id: item.id.clone(),
                    av_offset_ms: baked.offset_ms,
                    key_shift: baked.key_shift,
                })
            }
            _ => None,
        };
        s.receiver_state = Some("playing");
        s.error_code = None;
        s.observation_sequence = s.observation_sequence.saturating_add(1);
        app.native().revision += 1;
        Ok(())
    });
    if let Err(e) = committed {
        if let Some(producer) = live {
            producer.stop().await;
        }
        endpoint.clear_generation();
        return Err(e);
    }
    let began = Instant::now()
        .checked_sub(live_check)
        .unwrap_or_else(Instant::now);
    if replacement && live_handback.replacement_started.is_none() {
        live_handback.waiting_since = Some(began);
    }
    if let Some(at) = playing {
        tail_start.observe(TransportState::Playing, None, at);
    }
    Ok(Output {
        hold: None,
        track,
        id: output_id,
        generation,
        item,
        playback_generation: snap.playback_generation,
        l1: live.as_ref().is_some_and(|live| live.l1)
            || file_profile
                .as_ref()
                .is_some_and(|(_, refusal)| refusal.is_none()),
        live,
        complete_file,
        growth: file_growth,
        baked: file_profile.map(|(baked, _)| baked),
        regenerate: None,
        regenerating: false,
        began,
        start: clock_origin,
        // Receiver-relative times map to source time from here: the live
        // stream's or growing file's start, 0 for a T3 file copy.
        receiver_origin: if mode == Mode::Live {
            origin
        } else {
            file_origin
        },
        duration,
        paused: false,
        // The last seconds may not last until the first poll.
        seen_playing: playing.is_some() && tail_start.near_end(),
        seek_settles: Instant::now(),
        tail_start,
        unfinished: Default::default(),
        last_position: None,
        receiver_position: None,
        loss_anchor: clock_origin,
        live_handback,
        end_progress: EndProgress::default(),
        last_poll_start: None,
        receiver_duration: None,
        position_advanced: Instant::now(),
        position_usable: false,
        clock_running: true,
        intentional_stop: false,
        reopen: FileReopen::default(),
        consumption: ConsumptionWatch::default(),
    })
}

/// Replacing a completed T3 file leaves Rust's selected track alone until the
/// receiver accepts the new URI, reads it and restores position/play intent.
async fn replace_file_track(
    resources: &OutputContext<'_>,
    out: &mut Output,
    playback_generation: u64,
    variant: &str,
) -> Result<(), ApiError> {
    let id = resources.id;
    let Some(previous) = out.complete_file.clone() else {
        update(id, |state| {
            state.track_error = Some("cast_track_file_required")
        });
        return Ok(());
    };
    if out.l1 || out.playback_generation != playback_generation {
        update(id, |state| state.track_error = Some("stale_player"));
        return Ok(());
    }
    let candidate = || {
        with_app(|app| {
            let state = &app.native().cast;
            if state.operation != id || state.cancel.is_cancelled() {
                return Err(error("cancelled"));
            }
            app.native_cast_file_candidate(
                &out.item.id,
                &out.item.item_incarnation_id,
                variant,
                playback_generation,
            )
        })
    };
    let Ok(item) = candidate() else {
        return Ok(());
    };
    let baked = media::Baked::neutral(&item);
    let prepared = media::file(
        resources.context.clone(),
        resources.files.clone(),
        item.clone(),
        baked,
        0.0,
        false,
        false,
        resources.stop.clone(),
    )
    .await;
    let Ok(Ok(prepared)) = prepared else {
        update(id, |state| {
            state.track_error = Some("cast_track_prepare_failed")
        });
        return Ok(());
    };
    match candidate() {
        Ok(current) if current.artifact_set_id == item.artifact_set_id => {}
        Err(error) if error.code == "cancelled" => return Ok(()),
        _ => {
            update(id, |state| {
                state.track_error = Some("cast_track_prepare_failed")
            });
            return Ok(());
        }
    }
    let position = bounded_position(
        out.start
            + if out.clock_running {
                out.began.elapsed().as_secs_f64()
            } else {
                0.0
            },
        out.duration,
    );
    let file = Arc::new(prepared.file);
    let previous_origin = out.receiver_origin;
    let changed = play_replacement_file(
        resources,
        out,
        file.clone(),
        0.0,
        position,
        playback_generation,
        DeliveryPolicy::CandidateTrack,
    )
    .await;
    let committed = match changed {
        Ok(()) => with_app(|app| {
            let current = app.native_cast_file_candidate(
                &item.id,
                &item.item_incarnation_id,
                variant,
                playback_generation,
            )?;
            let state = &mut app.native().cast;
            if state.operation != id
                || state.cancel.is_cancelled()
                || current.artifact_set_id != item.artifact_set_id
            {
                return Err(error("stale_player"));
            }
            state.worker_mutation = true;
            let result = app.native_execute(AppStateRequest::SetAudioVariant {
                schema_version: 1,
                item_id: out.item.id.clone(),
                expected_item_incarnation_id: out.item.item_incarnation_id.clone(),
                variant_id: variant.to_owned(),
                now: now(),
            });
            app.native().cast.worker_mutation = false;
            if result?["found"] != true {
                return Err(error("cast_track_not_cached"));
            }
            Ok(app.current_program()?.playback_generation)
        }),
        Err(error) => Err(error),
    };
    match committed {
        Ok(generation) => {
            out.playback_generation = generation;
            out.item = item;
            out.complete_file = Some(file);
            out.growth = None;
            out.baked = Some(prepared.baked);
            update(id, |state| {
                state.follow_track(generation);
                state.track_error = None;
            });
        }
        Err(_) if resources.cancel.is_cancelled() => return Err(error("cancelled")),
        Err(failure) => {
            let generation = with_app(|app| Ok(app.current_program()?.playback_generation))?;
            if generation != playback_generation {
                // A different program now owns the receiver. The main loop will
                // publish it; never restart an obsolete song during rollback.
                resources.endpoint.clear_generation();
                return Ok(());
            }
            match play_replacement_file(
                resources,
                out,
                previous,
                previous_origin,
                position,
                playback_generation,
                DeliveryPolicy::RestoreTrack,
            )
            .await
            {
                Ok(()) => {
                    let code = if failure.code == "cast_receiver_stalled" {
                        "cast_track_no_delivery"
                    } else {
                        "cast_track_rejected"
                    };
                    update(id, |state| state.track_error = Some(code));
                }
                Err(e) if e.code == "stale_player" => resources.endpoint.clear_generation(),
                Err(e) if matches!(e.code.as_str(), "cancelled" | "cast_receiver_stalled") => {
                    return Err(e);
                }
                Err(_) => return Err(error("cast_track_restore_failed")),
            }
        }
    }
    Ok(())
}

async fn play_replacement_file(
    resources: &OutputContext<'_>,
    out: &mut Output,
    file: Arc<crate::experimental_libav::cast_mux::CastFile>,
    file_origin: f64,
    position: f64,
    playback_generation: u64,
    policy: DeliveryPolicy,
) -> Result<(), ApiError> {
    let known = query_capabilities(
        resources.client,
        resources.id,
        resources.trace,
        resources.connection,
        Some(out.id),
        resources.cancel,
    )
    .await;
    let (generation, media) = with_app(|app| {
        // Capability negotiation awaits the receiver. The original program
        // must still own this operation when its replacement URI is published.
        let current = app.is_current_program(playback_generation);
        let state = &mut app.native().cast;
        if state.operation != resources.id || state.cancel.is_cancelled() {
            return Err(error("cancelled"));
        }
        if !current {
            return Err(error("stale_player"));
        }
        let generation = state.generation + 1;
        let media = resources
            .endpoint
            .publish_shared_file(generation, file, TsMime::Mp2t)
            .map_err(publish_error)?;
        state.generation = generation;
        state.delivered = false;
        app.native().revision += 1;
        Ok((generation, media))
    })?;
    let (position, alias, sought) = tokio::select! {
        biased;
        _ = resources.cancel.cancelled() => return Err(error("cancelled")),
        _ = program_superseded(playback_generation) => return Err(error("stale_player")),
        result = async {
            let start = record(resources.trace, resources.connection, Some(out.id), resources.client.start_with_delivery(StartRequest {
                uri: &media.uri,
                title: &out.item.display_title,
                file: media.length.map(|size| FileMetadata { size, duration: Duration::from_secs_f64((out.duration-file_origin).max(0.0)) }),
                capabilities: CapabilityQuery::Known(known),
            }, resources.cancel, Some((resources.endpoint, generation, policy))).await)?;
            let mut resumed = position;
            if position > file_origin {
                resources.endpoint.reset_file_pacing(generation);
                let mut seek = soap(resources.client.seek(Duration::from_secs_f64(position-file_origin), resources.cancel)).await;
                if seek.result.as_ref().is_err_and(|e| matches!(e.upnp_code, Some(401 | 710 | 711))) {
                    // The new URI is already playing. A receiver without REL_TIME
                    // starts at its file origin; rollback would repeat the same Seek.
                    for stage in &mut seek.stages {
                        stage.disposition = crate::dlna::Disposition::Ignored;
                    }
                    resources.trace.record_operation(Some(resources.connection), Some(out.id), &seek);
                    resumed = file_origin;
                } else {
                    record(resources.trace, resources.connection, Some(out.id), seek)?;
                }
            }
            let sought = Instant::now();
            // Keep Play → Seek → Pause contiguous on track switch and rollback.
            // Probing first would prolong playback from the file origin.
            let alias = if out.paused {
                record(resources.trace, resources.connection, Some(out.id), soap(resources.client.pause(resources.cancel)).await)?;
                // A paused receiver cannot prove PLAYING in this start window.
                None
            } else {
                resources.client.starting_alias(&media.uri, &start, resources.cancel, |_, _| {}).await
            };
            Ok::<_, ApiError>((resumed, alias, sought))
        } => result?,
    };
    out.generation = generation;
    out.reopen = FileReopen::default();
    out.consumption.reset();
    out.track = Track {
        uri: media.uri,
        alias,
        other: None,
    };
    out.start = position;
    out.began = Instant::now();
    out.last_position = None;
    out.receiver_position = None;
    out.loss_anchor = position;
    out.end_progress = EndProgress::default();
    out.last_poll_start = None;
    out.receiver_duration = None;
    out.seen_playing = false;
    out.position_usable = false;
    out.position_advanced = out.began;
    out.seek_settles = out.began + Duration::from_secs(4);
    out.tail_start.anchor(position, out.duration, sought);
    out.receiver_origin = file_origin;
    update(resources.id, |state| {
        state.file_origin = file_origin;
        state.position = position;
        state.delivered = true;
    });
    Ok(())
}

async fn program_superseded(playback_generation: u64) {
    while with_app(|app| Ok(app.is_current_program(playback_generation))).unwrap_or(false) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn bounded_reconnect_progress(progress: f64, duration: f64) -> f64 {
    // A zero cap means unknown to bounded_position. For a known short
    // program the only safe starting point is the beginning.
    if duration > 0.0 && duration <= 1.0 {
        return 0.0;
    }
    bounded_position(progress, duration - 1.0)
}

fn bounded_position(position: f64, duration: f64) -> f64 {
    if duration > 0.0 {
        position.clamp(0.0, duration)
    } else {
        position.max(0.0)
    }
}

fn make_control(renderer: Renderer) -> Result<ControlClient, crate::dlna::DlnaError> {
    #[cfg(test)]
    if renderer.local_address.is_loopback() {
        return crate::dlna::session_fixture::control(renderer);
    }
    ControlClient::new(renderer)
}

async fn query_capabilities(
    client: &ControlClient,
    id: u64,
    trace: &SessionTrace,
    connection: u64,
    output: Option<u64>,
    cancel: &CancellationToken,
) -> Vec<String> {
    update(id, |s| s.capability_probe_running = true);
    // An explicit capability check can measure an idle DLNA receiver too.
    let reply = soap(client.get_protocol_info(cancel)).await;
    network_diagnostics::observe(
        id,
        reply.stages.first(),
        reply
            .result
            .as_ref()
            .is_err_and(|e| e.code == ErrorCode::Timeout),
    );
    let query = record(trace, connection, output, reply);
    let (state, error, sinks) = match query {
        Ok(sinks) => (
            if sinks.is_empty() {
                diagnostics::ProtocolState::Empty
            } else {
                diagnostics::ProtocolState::Reported
            },
            None,
            sinks,
        ),
        Err(error) => (
            diagnostics::ProtocolState::Unavailable,
            Some(error.code),
            Vec::new(),
        ),
    };
    if let Some(output) = output {
        trace.capabilities(
            output,
            state,
            &sinks,
            true,
            client.renderer().description.rendering_control.is_some(),
        );
    }
    update(id, |s| {
        s.capability_probe_running = false;
        s.protocol_state = Some(state);
        s.protocol_error = error;
        s.sink_protocols = sinks.clone();
    });
    sinks
}

fn record_room_failure<T>(id: u64, operation: &purek::PureKOperation<T>) {
    let Err(error) = &operation.result else {
        return;
    };
    // A failed connection also withdraws its registration: not the cause.
    let stage = operation
        .stages
        .iter()
        .rev()
        .find(|s| s.stage.result.is_err() && s.phase != purek::Phase::Revoke)
        .map(|s| match s.phase {
            purek::Phase::Parse
            | purek::Phase::Resolve
            | purek::Phase::Route
            | purek::Phase::Reach => "route",
            purek::Phase::DescriptionBefore => "description",
            purek::Phase::Register | purek::Phase::Revoke => "authorization",
            purek::Phase::Confirm => "revalidation",
        })
        .unwrap_or("route");
    let code = super::super::purek::authorization_error(error).code;
    update(id, |s| {
        s.room_failure = Some((projection::public_error(&code).into(), stage))
    });
}

pub(super) async fn load_renderer(
    location: &str,
    reach: Option<Duration>,
    cancel: &CancellationToken,
) -> Operation<Renderer> {
    #[cfg(test)]
    if url::Url::parse(location).is_ok_and(|u| u.host_str() == Some("127.0.0.1")) {
        if TEST_NO_LAN.load(Ordering::Acquire) {
            return discovery::diagnostic_fixture::load_offline(location, cancel).await;
        }
        return discovery::diagnostic_fixture::load(location, reach, cancel).await;
    }
    discovery::load_renderer(location, reach, cancel).await
}

/// Asks first whether the receiver can be reached: somebody waits for this.
pub(super) fn pairing_client(_room: Option<&purek::Room>) -> purek::PureKClient {
    registered_client(_room).reaching(Some(REACH_LIMIT))
}

/// Of a receiver that had admitted this Host before. Its recovery has a time
/// limit of its own and rather waits for one that is slow to answer.
fn registered_client(_room: Option<&purek::Room>) -> purek::PureKClient {
    #[cfg(test)]
    if _room.is_some_and(|room| matches!(room.description_url().host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())) {
        return purek::diagnostic_fixture::client();
    }
    purek::PureKClient::new()
}

fn media_key(item: &PlaylistItem) -> String {
    format!(
        "{}:{}:{}",
        item.item_incarnation_id, item.artifact_set_id, item.selected_audio_variant_id
    )
}

async fn command_pending(id: u64) {
    loop {
        if with_app(|app| {
            let cast = &app.native().cast;
            Ok(cast.operation != id
                || cast.handoff.retiring()
                || cast.control.is_some()
                || cast.output_enabled != cast.owns_playback)
        })
        .unwrap_or(true)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
async fn soap<T>(future: impl std::future::Future<Output = Operation<T>>) -> Operation<T> {
    // Controls must tolerate the same slow replies as monitoring. A timeout
    // drops this request future before the worker accepts the next command.
    tokio::time::timeout(MONITOR_TIMEOUT, future)
        .await
        .unwrap_or_else(|_| Operation {
            result: Err(crate::dlna::DlnaError::new(crate::dlna::ErrorCode::Timeout)),
            stages: Vec::new(),
            dropped_stages: 0,
        })
}
fn drain_http(
    trace: &SessionTrace,
    events: &mut tokio::sync::broadcast::Receiver<HttpStageResult>,
    outputs: &std::collections::BTreeMap<u64, u64>,
    current: Option<(u64, &Output)>,
) -> Option<(u64, i64)> {
    // Where the newest reader joined a live stream, and of which generation.
    let mut joined = None;
    loop {
        match events.try_recv() {
            Ok(event) => {
                if matches!(event.stage, HttpStage::Get | HttpStage::LiveJump)
                    && event.result.is_ok()
                    && let (Some(generation), Some(media)) = (event.generation, event.media_time_us)
                {
                    joined = Some((generation, media));
                }
                if let Some(output) = event.generation.and_then(|g| outputs.get(&g)) {
                    trace.http_at(*output, trace.elapsed(), &event);
                    if let Some((id, out)) = current
                        && out.generation == event.generation.unwrap_or(0)
                        && event.bytes_written > 0
                    {
                        update(id, |s| s.delivered = true);
                    }
                    if let Some((id, out)) = current
                        && out.generation == event.generation.unwrap_or(0)
                        && !out.position_usable
                        && !out.paused
                        && out.clock_running
                        && out.live.is_some()
                        && let (Some(start), Some(dts)) = (event.live_start, event.media_time_us)
                    {
                        let position = out.receiver_origin
                            + presentation_elapsed(start, dts).min(
                                estimated_elapsed(
                                    out.began,
                                    Instant::now(),
                                    out.live.as_ref().map(|l| l.stream.clock().0),
                                )
                                .as_secs_f64(),
                            );
                        update(id, |s| {
                            s.position = bounded_position(position, out.duration)
                        });
                    }
                }
            }
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(n)) => trace.lagged(n),
            Err(_) => break,
        }
    }
    joined
}

fn presentation_elapsed(start: crate::experimental_libav::cast_mux::CastStart, dts: i64) -> f64 {
    // T4 reports DTS, relative to timestamp_origin_us. Use T3's actual initial
    // PTS/DTS separation rather than assuming two B frames at 30 fps (66.7ms).
    // This is a delivery watermark, NOT the receiver clock; cap it by wall
    // time and use actual source_start_us for receiver RelTime and resume.
    let reorder = if start.has_b_frames {
        start
            .source_start_us
            .saturating_sub(start.timestamp_origin_us)
            .max(0)
    } else {
        0
    };
    start
        .timestamp_origin_us
        .saturating_add(dts)
        .saturating_add(reorder)
        .saturating_sub(start.source_start_us)
        .max(0) as f64
        / 1_000_000.0
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_handback_startup_estimate_requires_body_and_host_clock() {
        let began = Instant::now();
        let later = began + Duration::from_secs(6);
        let now = later + Duration::from_secs(2);
        assert_eq!(
            estimated_elapsed(began, now, Some(Duration::ZERO)),
            Duration::ZERO
        );
        assert_eq!(
            estimated_elapsed(began, now, Some(Duration::from_secs(2))),
            Duration::from_secs(2)
        );
        assert_eq!(
            estimated_elapsed(later, now, Some(Duration::from_secs(8))),
            Duration::from_secs(2)
        );
    }

    #[test]
    fn live_handback_startup_zero_freezes_the_later_clock_at_pause() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        for (written, playing) in [(0, 4000), (4000, 0)] {
            for (when, expected) in [
                (13_999, Some(85.067)),
                (14_000, Some(85.067)),
                (14_001, None),
            ] {
                let mut clock = LiveHandback {
                    body_elapsed: Some(at(when).duration_since(at(written))),
                    replacement_started: Some(at(playing)),
                    ..Default::default()
                };
                clock.observe(at(5000), Some(85.067), Some(1), 85.067, 90.0);
                clock.pause(at(when));
                assert_eq!(clock.paused_position(), expected);
                clock.observe(at(80_000), Some(85.067), None, 85.067, 95.0);
                assert_eq!(clock.paused_position(), expected);
            }
        }
    }

    #[test]
    fn live_handback_startup_zero_then_missing_uses_host_pause() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        // Both a missing result and an impossible positive leave the old
        // sample intact for playback. Neither is a fresh zero for Pause.
        for next in [None, Some(58.0)] {
            let mut clock = LiveHandback {
                body_elapsed: Some(Duration::from_secs(9)),
                replacement_started: Some(start),
                ..Default::default()
            };
            clock.observe(at(4), Some(18.0), Some(1), 18.0, 22.0);
            clock.observe(at(8), next, Some(2), 18.0, 26.1);
            clock.pause(at(9));
            assert_eq!(clock.paused_position(), None);
            clock.observe(at(11), None, None, 18.0, 26.1);
            assert_eq!(clock.paused_position(), None);
            clock.observe(at(13), Some(18.0), None, 18.0, 26.1);
            assert_eq!(clock.paused_position(), Some(18.0));
        }
    }

    #[test]
    fn live_handback_startup_zero_after_missing_restores_origin_at_pause() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut clock = LiveHandback {
            body_elapsed: Some(Duration::from_secs(9)),
            replacement_started: Some(start),
            ..Default::default()
        };
        // An impossible old clock before the reset is not new-stream progress.
        clock.observe(at(2), Some(58.0), Some(1), 18.0, 20.0);
        clock.observe(at(4), Some(18.0), Some(2), 18.0, 22.0);
        clock.observe(at(6), None, Some(3), 18.0, 24.0);
        clock.observe(at(8), Some(18.0), Some(4), 18.0, 26.1);
        clock.pause(at(9));
        clock.observe(at(11), None, None, 18.0, 26.1);
        assert_eq!(clock.paused_position(), Some(18.0));
    }

    #[test]
    fn live_handback_startup_zero_needs_a_report_and_no_prior_progress() {
        let start = Instant::now();
        let mut clock = LiveHandback {
            body_elapsed: Some(Duration::from_secs(3)),
            replacement_started: Some(start),
            ..Default::default()
        };
        let at = |s| start + Duration::from_secs(s);
        clock.observe(at(2), None, Some(1), 18.0, 20.0);
        clock.pause(at(3));
        assert_eq!(clock.paused_position(), None);
        clock.observe(at(5), Some(18.0), None, 18.0, 20.0);
        assert_eq!(clock.paused_position(), Some(18.0));
        clock.resume(at(65), None);
        clock.observe(at(67), Some(20.0), Some(2), 18.0, 23.0);
        clock.observe(at(68), Some(18.0), Some(3), 18.0, 24.0);
        clock.pause(at(69));
        assert_eq!(clock.paused_position(), None);
    }

    #[test]
    fn live_handback_startup_body_bounds_only_measurements() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut clock = LiveHandback {
            body_elapsed: Some(Duration::from_secs(3)),
            waiting_since: Some(at(3)),
            previous: Some((2.0, start)),
            ..Default::default()
        };
        clock.playing(at(3));
        assert_eq!(clock.observe(at(3), None, Some(1), 18.0, 21.0), Some(18.0));
        // +3 is physically possible but also fits the previous URI.
        assert_eq!(clock.observe(at(3), Some(21.0), Some(2), 18.0, 21.0), None);
        assert_eq!(clock.pending, Some(21.0));
        assert_eq!(
            clock.observe(at(4), Some(22.0), Some(3), 18.0, 22.0),
            Some(22.0)
        );
        clock.pause(at(4));
        clock.resume(at(64), None);
        clock.body_elapsed = Some(Duration::from_secs(5));
        assert_eq!(clock.observe(at(65), Some(25.0), None, 18.0, 23.0), None);
        assert_eq!(
            clock.observe(at(65), Some(23.0), Some(4), 18.0, 23.0),
            Some(23.0)
        );
    }

    #[test]
    fn live_handback_rejoin_does_not_add_the_key_or_infer_a_new_clock() {
        // One URI, even when the TV drains the old buffer (3 -> 4 -> 5)
        // before playing the new key at +6. No read may gain a second +6.
        let start = Instant::now();
        for first in [0.3, 1.0, 1.7] {
            for (key, delay, stale) in [
                (2.0, 0.5, 0.0),
                (2.0, 1.6, 0.0),
                (4.0, 3.0, 3.0),
                (6.0, 4.5, 5.0),
            ] {
                for relative in [false, true] {
                    let mut clock = LiveHandback {
                        replacement_started: Some(start),
                        ..Default::default()
                    };
                    clock.observe(
                        start + Duration::from_secs_f64(key),
                        Some(stale),
                        Some(1),
                        0.0,
                        key,
                    );
                    for poll in 0..=15 {
                        let t = first + 2.0 * poll as f64;
                        let age = Duration::from_secs_f64(key + t);
                        let actual = key + (t - delay).max(0.0);
                        let rel = if t < delay {
                            stale
                        } else if relative {
                            (t - delay).floor()
                        } else {
                            actual.floor()
                        };
                        clock.body_elapsed = Some(age);
                        let pos = clock
                            .observe(start + age, Some(rel), Some(2 + poll), 0.0, key + t)
                            .unwrap();
                        assert_eq!(pos, rel);
                        assert!(pos <= actual);
                    }
                }
            }
        }
    }

    #[test]
    fn live_handback_rejoin_zero_after_progress_is_not_startup() {
        let start = Instant::now();
        let mut clock = LiveHandback {
            replacement_started: Some(start),
            ..Default::default()
        };
        for (t, rel) in [(3, 3.0), (4, 4.0), (5, 5.0), (6, 6.0), (7, 0.0)] {
            clock.body_elapsed = Some(Duration::from_secs(t));
            let at = start + Duration::from_secs(t);
            assert_eq!(
                clock.observe(at, Some(rel), Some(t), 0.0, t as f64),
                Some(if t == 7 { 6.0 } else { rel })
            );
        }
        clock.pause(start + Duration::from_secs(7));
        assert_eq!(clock.paused_position(), Some(6.0));
    }

    #[test]
    fn live_handback_rejoin_without_progress_matches_the_continuous_uri() {
        let start = Instant::now();
        for position in [None, Some(0.0)] {
            let mut clock = LiveHandback::default();
            for second in [0, 4, 7, 16, 28, 34] {
                let age = Duration::from_secs(second);
                let expected = if position.is_some() && second <= 10 {
                    0.0
                } else {
                    second as f64
                };
                assert_eq!(
                    clock.observe(start + age, position, Some(second + 1), 0.0, second as f64),
                    Some(expected)
                );
            }
        }
    }

    #[test]
    fn live_handback_hang_after_single_reading() {
        // DpsPlayer 5.2.0.2 hanging while it plays a live stream. The
        // alias PLAYING was not logged. Assume it arrived 3 ms after
        // delivery (7597 ms). The sole ordinary poll ended at 9913 ms.
        let start = Instant::now();
        let mut clock = LiveHandback {
            waiting_since: Some(start),
            previous: Some((0.0, start + Duration::from_millis(2453))),
            ..Default::default()
        };
        clock.playing(start + Duration::from_millis(7600));
        clock.playing(start + Duration::from_millis(9912));
        let anchor = clock.observe(
            start + Duration::from_millis(9913),
            Some(28.067),
            Some(1),
            25.067,
            27.367,
        );
        // The three following transport requests all timed out.
        assert_eq!(anchor, Some(28.067));
    }

    #[test]
    fn live_handback_single_reading_without_alias_or_earlier_body_stays_at_origin() {
        let start = Instant::now();
        let mut clock = LiveHandback {
            body_elapsed: Some(Duration::from_millis(1)),
            waiting_since: Some(start),
            ..Default::default()
        };
        clock.playing(start + Duration::from_millis(9912));
        let next = clock.observe(
            start + Duration::from_millis(9913),
            Some(28.067),
            Some(1),
            25.067,
            27.367,
        );
        assert_eq!(next.unwrap_or(25.067), 25.067);
    }

    #[test]
    fn live_handback_hang_during_pause_preserves_receiver_position() {
        // DpsPlayer 5.2.0.2 hanging while paused. All three paused polls
        // reported +4. Time and keepalive bytes must not advance them.
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = LiveHandback {
            waiting_since: Some(start),
            ..Default::default()
        };
        clock.playing(at(5172));
        for (ms, position) in [(5172, 25.067), (7173, 27.067), (9173, 29.067)] {
            clock.observe(at(ms), Some(position), Some(ms), 25.067, 31.162);
        }
        clock.pause(at(9500));
        for ms in [9514, 11509, 13522] {
            clock.observe(at(ms), Some(29.067), Some(ms), 25.067, 31.162);
        }
        assert_eq!(clock.paused_position(), Some(29.067));
    }

    #[test]
    fn a_clock_without_a_length_ends_a_song_only_when_it_is_confirmed() {
        let origin = 18.0;
        let sent = |handback: &mut LiveHandback, seconds| {
            handback.body_elapsed = Some(Duration::from_secs(seconds));
        };
        let mut handback = LiveHandback {
            proven: true,
            ..Default::default()
        };
        // Nothing sent, nobody named, and no time at all.
        assert_eq!(handback.for_ending(25.0, true, origin), None);
        sent(&mut handback, 25);
        assert_eq!(handback.for_ending(0.0, true, origin), None);
        assert_eq!(handback.for_ending(25.0, true, origin), Some(43.0));
        // Named once is enough. A stop often drops the address.
        assert_eq!(handback.for_ending(25.0, false, origin), Some(43.0));
        // The clock of the stream before, which this one cannot have reached.
        sent(&mut handback, 4);
        assert_eq!(handback.for_ending(25.0, true, origin), None);
        assert_eq!(handback.for_ending(7.0, true, origin), Some(25.0));

        // A clock that falls back counts anew, one that trembles does not, and
        // the one of the stream before says nothing about this one.
        let mut anew = LiveHandback {
            proven: true,
            ..Default::default()
        };
        sent(&mut anew, 10);
        for (relative, expected) in [(30.0, false), (9.0, false), (8.0, false), (2.0, true)] {
            anew.for_ending(relative, true, origin);
            assert_eq!(anew.anew, expected, "{relative}");
        }

        let mut unnamed = LiveHandback {
            proven: true,
            ..Default::default()
        };
        sent(&mut unnamed, 25);
        assert_eq!(unnamed.for_ending(25.0, false, origin), None);
        let mut constant = LiveHandback::default();
        sent(&mut constant, 25);
        assert_eq!(constant.for_ending(25.0, true, origin), None);
    }

    #[test]
    fn live_handback_unproven_three_resets_on_zero() {
        let start = Instant::now();
        let mut clock = LiveHandback {
            replacement_started: Some(start),
            ..Default::default()
        };
        let at = start + Duration::from_secs(2);
        assert_eq!(
            clock.observe(at, Some(13.0), Some(1), 10.0, 12.0),
            Some(13.0)
        );
        assert_eq!(
            clock.observe(at, Some(10.0), Some(2), 10.0, 12.0),
            Some(10.0)
        );
    }

    #[test]
    fn live_handback_short_previous_stream_requires_an_advance() {
        let start = Instant::now();
        let mut clock = LiveHandback {
            replacement_started: Some(start),
            previous: Some((2.0, start)),
            ..Default::default()
        };
        for (second, reading, expected) in [(2, 3.0, None), (3, 3.0, None), (4, 4.0, Some(14.0))] {
            let at = start + Duration::from_secs(second);
            assert_eq!(
                clock.observe(at, Some(10.0 + reading), Some(second), 10.0, 14.0),
                expected
            );
        }
    }

    #[test]
    fn live_handback_long_pause_excludes_keepalive_and_stale_position() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut clock = LiveHandback {
            replacement_started: Some(start),
            ..Default::default()
        };
        clock.observe(at(2), Some(12.0), Some(2), 10.0, 12.0);
        clock.pause(at(3));
        for (second, reading) in [
            (10, Some(10.0)),
            (30, None),
            (50, Some(12.0)),
            (63, Some(50.0)),
        ] {
            let point = clock.observe(at(second), reading, Some(second), 10.0, 70.0);
            assert_eq!(point.unwrap_or(12.0), 12.0);
            assert_eq!(clock.paused_position(), Some(12.0));
        }
        clock.resume(at(63), Some(63));
        assert_eq!(
            clock.observe(at(64), Some(50.0), Some(63), 10.0, 70.0),
            None
        );
        assert_eq!(
            clock.observe(at(65), Some(14.0), Some(65), 10.0, 70.0),
            Some(14.0)
        );
    }

    #[test]
    fn live_handback_pause_cannot_revive_a_placeholder_or_bridged_clock() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        for fixed in [0.0, 4.0] {
            let mut clock = LiveHandback::default();
            for s in (0..=60).step_by(2) {
                clock.observe(at(s), Some(fixed), Some(s + 1), 0.0, s as f64);
            }
            clock.pause(at(60));
            assert_eq!(clock.paused_position(), None);
            clock.observe(at(62), Some(fixed), None, 0.0, 60.0);
            assert_eq!(clock.paused_position(), None);
            clock.observe(at(64), Some(59.0), None, 0.0, 60.0);
            assert_eq!(clock.paused_position(), Some(59.0));
        }
        let mut clock = LiveHandback::default();
        clock.observe(start, Some(10.0), Some(1), 0.0, 10.0);
        clock.observe(at(2), Some(12.0), Some(2), 0.0, 12.0);
        assert_eq!(clock.observe(at(60), None, Some(3), 0.0, 70.0), Some(70.0));
        clock.pause(at(60));
        assert_eq!(clock.paused_position(), None);
    }

    #[test]
    fn live_handback_without_playing_requires_two_advancing_bounded_positions() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        for (first, next, expected) in [(1.0, 3.0, Some(21.0)), (40.0, 42.0, None)] {
            let mut clock = LiveHandback {
                waiting_since: Some(start),
                ..Default::default()
            };
            assert_eq!(
                clock.observe(at(2), Some(18.0 + first), Some(1), 18.0, 20.0),
                None
            );
            assert_eq!(
                clock.observe(at(4), Some(18.0 + next), Some(2), 18.0, 22.0),
                expected
            );
        }
    }

    #[test]
    fn live_handback_replacement_rejects_a_persistent_offset() {
        let start = Instant::now();
        let mut clock = LiveHandback {
            replacement_started: Some(start),
            ..Default::default()
        };
        // The receiver never resets its relative counter for the new URI.
        let mut anchor = 60.0;
        for second in 1..=100 {
            let at = start + Duration::from_secs(second);
            let relative = 60.0 + second as f64;
            let next = clock.observe(
                at,
                Some(60.0 + relative),
                Some(second),
                60.0,
                60.0 + second as f64,
            );
            anchor = next.unwrap_or(anchor);
            if second <= 10 {
                assert_eq!(anchor, 60.0);
            }
        }
        assert_eq!(anchor, 160.0);
    }

    #[test]
    fn live_handback_ignores_old_time_until_seek_clock_catches_up() {
        // DpsPlayer live seek to 90s. The new URI starts at 85.067s.
        let start = Instant::now();
        let origin = 85.067;
        let mut clock = LiveHandback {
            replacement_started: Some(start),
            ..Default::default()
        };
        let mut anchor = origin;
        for (second, relative, expected) in [(1, 7.0, 0.0), (2, 0.0, 0.0), (4, 1.0, 1.0)] {
            let at = start + Duration::from_secs(second);
            let next = clock.observe(
                at,
                Some(origin + relative),
                Some(second + 1),
                origin,
                origin + 7.0 + second as f64,
            );
            anchor = next.unwrap_or(anchor);
            assert_eq!(anchor, origin + expected);
        }
    }

    #[test]
    fn live_handback_clockless_reply_needs_no_reader() {
        let mut clock = LiveHandback::default();
        assert_eq!(
            clock.observe(Instant::now(), None, None, 0.0, 12.0),
            Some(12.0)
        );
    }

    #[test]
    fn live_handback_resumed_clock_excludes_pause_time() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut clock = LiveHandback::default();
        clock.observe(start, Some(11.0), Some(1), 0.0, 11.0);
        clock.observe(at(2), Some(13.0), Some(3), 0.0, 13.0);
        clock.resume(at(62), Some(63));
        // After a minute on pause the decoder still buffers at 13s, even
        // though both PLAYING and writes have resumed.
        assert_eq!(
            clock.observe(at(65), Some(13.0), Some(66), 0.0, 16.0),
            Some(13.0)
        );
    }

    #[test]
    fn live_handback_missing_clock_is_not_a_repeated_position() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut clock = LiveHandback::default();
        clock.observe(start, Some(11.0), Some(1), 0.0, 11.0);
        clock.observe(at(2), Some(13.0), Some(3), 0.0, 13.0);
        // PLAYING replies with unavailable or timed-out position queries.
        for second in [4, 6, 8] {
            let estimate = 11.0 + second as f64;
            assert_eq!(
                clock.observe(at(second), None, Some(second + 1), 0.0, estimate + 2.0),
                Some(estimate)
            );
        }
        // A late reply without a new write cannot advance that estimate.
        assert_eq!(clock.observe(at(10), None, Some(9), 0.0, 21.0), None);
    }

    #[test]
    fn live_handback_watched_position_cannot_extrapolate_before_recovery() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut clock = LiveHandback::default();
        let mut watch = ConsumptionWatch::default();
        for second in (0..=14).step_by(2) {
            let p = if second == 0 { 11.0 } else { 13.0 };
            let observed = clock.observe(
                at(second),
                Some(p),
                Some(second + 1),
                0.0,
                11.0 + second as f64,
            );
            assert_eq!(observed, Some(p));
            assert_eq!(watch.stalled_at(1, at(second), None, Some(p)), second >= 12);
        }
    }

    #[test]
    fn live_handback_zero_after_progress_times_out_only_while_reading() {
        let start = Instant::now();
        for reading in [false, true] {
            let mut clock = LiveHandback::default();
            let mut anchor = 18.0;
            for second in (2..=124).step_by(2) {
                let at = start + Duration::from_secs(second);
                let p = if second <= 4 {
                    18.0 + second as f64
                } else {
                    18.0
                };
                let marker = if reading { second } else { second.min(4) };
                let next = clock.observe(at, Some(p), Some(marker), 18.0, 18.0 + second as f64);
                anchor = next.unwrap_or(anchor);
                if (4..=14).contains(&second) {
                    assert_eq!(anchor, 22.0);
                }
            }
            assert_eq!(anchor, if reading { 142.0 } else { 22.0 });
        }
    }

    #[test]
    fn live_handback_after_two_minutes_of_constant_readings() {
        let start = Instant::now();
        for fixed in [0.0, 4.0] {
            let mut clock = LiveHandback::default();
            let mut anchor = 0.0;
            for second in (0..=120).step_by(2) {
                let at = start + Duration::from_secs(second);
                let next = clock.observe(at, Some(fixed), Some(second + 1), 0.0, second as f64);
                anchor = next.unwrap_or(anchor);
                if second <= 10 {
                    assert_eq!(anchor, fixed);
                } else {
                    assert_eq!(anchor, second as f64);
                }
            }
            // SOAP outlives the last media write. Neither extrapolate nor
            // jump back to the placeholder when reading stops.
            for second in [122, 124, 130] {
                let at = start + Duration::from_secs(second);
                let next = clock.observe(at, Some(fixed), Some(121), 0.0, second as f64);
                assert_eq!(next.unwrap_or(anchor), 120.0);
            }
        }
    }

    #[test]
    fn live_handback_freezes_on_receiver_time_without_media_writes() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut clock = LiveHandback::default();
        let mut anchor = 0.0;
        for second in (0..=18).step_by(2) {
            let written = second.min(2) + 1;
            let position = if second == 0 { 11.0 } else { 13.0 };
            let next = clock.observe(
                at(second),
                Some(position),
                Some(written),
                0.0,
                13.0 + second as f64,
            );
            anchor = next.unwrap_or(anchor);
            assert_eq!(anchor, position);
        }
        let mut just_started = LiveHandback::default();
        just_started.observe(start, Some(4.0), Some(1), 0.0, 0.0);
        assert_eq!(
            just_started.observe(at(2), Some(4.0), Some(1), 0.0, 2.0),
            Some(0.0)
        );
    }

    #[test]
    fn live_handback_new_output_starts_with_fresh_reader_and_clock() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut old = LiveHandback::default();
        old.observe(start, Some(0.0), Some(1), 0.0, 0.0);
        assert_eq!(
            old.observe(at(12), Some(0.0), Some(13), 0.0, 12.0),
            Some(12.0)
        );
        // A reconnect or live seek publishes a new Output. Its zero
        // RelTime maps to the new keyframe, even when the reader is active.
        let mut new = LiveHandback {
            replacement_started: Some(at(14)),
            ..Default::default()
        };
        assert_eq!(
            new.observe(at(14), Some(18.0), Some(15), 18.0, 20.0),
            Some(18.0)
        );
        assert_eq!(
            new.observe(at(22), Some(18.0), Some(23), 18.0, 28.0),
            Some(18.0)
        );
    }

    #[test]
    fn file_progress_uses_fresh_matching_receiver_samples_only() {
        let mut s = State {
            phase: Phase::Active,
            mode: Mode::File,
            owns_playback: true,
            output_enabled: true,
            ..State::default()
        };
        let start = Instant::now();
        let at = |sec| start + Duration::from_secs(sec);
        assert_eq!(s.file_playback_progressing(start), None);
        s.observe_file_position(start, Some(15.0));
        assert_eq!(s.file_playback_progressing(start), None);
        s.observe_file_position(at(2), Some(17.0));
        assert_eq!(s.file_playback_progressing(at(3)), Some(true));
        s.position = 42.0;
        s.observe_file_position(at(4), Some(17.0));
        assert_eq!(s.file_playback_progressing(at(4)), Some(false));
        s.observe_file_position(at(6), Some(1.0));
        assert_eq!(s.file_playback_progressing(at(6)), Some(false));
        s.observe_file_position(at(8), None);
        assert_eq!(s.file_playback_progressing(at(8)), None);
        s.observe_file_position(at(10), Some(5.0));
        assert_eq!(s.file_playback_progressing(at(10)), None);
        s.observe_file_position(at(12), Some(7.0));
        assert_eq!(s.file_playback_progressing(at(18)), None);
        s.observe_file_position(at(20), Some(8.0));
        assert_eq!(s.file_playback_progressing(at(20)), None);
        s.observe_file_position(at(22), Some(9.0));
        assert_eq!(s.file_playback_progressing(at(22)), Some(true));
        s.paused = true;
        assert_eq!(s.file_playback_progressing(at(22)), None);
        s.paused = false;
        s.generation += 1;
        assert_eq!(s.file_playback_progressing(at(22)), None);
        s.observe_file_position(at(24), Some(10.0));
        assert_eq!(s.file_playback_progressing(at(24)), None);
        s.observe_file_position(at(26), Some(11.0));
        s.mode = Mode::Live;
        assert_eq!(s.file_playback_progressing(at(26)), None);
    }

    #[test]
    fn consumption_requires_startup_then_ten_seconds_without_reader_and_body() {
        let mut watch = ConsumptionWatch::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let idle = ReaderActivity::default();
        let connected = ReaderActivity {
            attached: true,
            written: None,
        };
        let mut check = |ms, reader| watch.stalled_at(1, at(ms), Some(reader), None);
        assert!(!check(0, idle));
        assert!(!check(1999, idle));
        assert!(!check(2000, idle));
        assert!(!check(11999, idle));
        assert!(check(12000, idle));
        assert!(!check(15000, connected));
        assert!(!check(26000, connected));
        assert!(!check(27000, idle));
        let recent = ReaderActivity {
            attached: false,
            written: Some(at(28000)),
        };
        assert!(!check(28500, recent));
        assert!(!check(37999, recent));
        assert!(check(38000, recent));
        assert!(!watch.stalled_at(2, at(39000), Some(recent), None));
        watch.reset();
        assert!(!watch.stalled_at(2, at(60000), Some(recent), None));
    }

    #[test]
    fn file_prefetch_needs_a_frozen_clock_not_silence_or_an_unavailable_clock() {
        let mut watch = ConsumptionWatch::default();
        let now = Instant::now();
        let mut file = |ms, pos| watch.stalled_at(1, now + Duration::from_millis(ms), None, pos);
        // A TV may play 64 seconds without a new GET. Even a missing
        // position cannot disprove that it is still playing its buffer.
        for second in (0..=64).step_by(2) {
            assert!(!file(second * 1000, Some(second as f64 + 1.0)));
        }
        for second in (66..=156).step_by(2) {
            assert!(!file(second * 1000, None));
        }
        assert!(!file(158000, Some(18.0)));
        assert!(!file(167000, None));
        assert!(!file(168000, Some(18.0)));
        assert!(!file(177999, Some(18.0)));
        assert!(file(178000, Some(18.0)));
    }

    #[test]
    fn frozen_clock_is_independent_of_live_http_writes() {
        let mut watch = ConsumptionWatch::default();
        let now = Instant::now();
        for second in (0..=12).step_by(2) {
            let at = now + Duration::from_secs(second);
            let reader = ReaderActivity {
                attached: true,
                written: Some(at),
            };
            assert_eq!(
                watch.stalled_at(
                    1,
                    at,
                    Some(reader),
                    Some(if second == 0 { 16.0 } else { 18.0 })
                ),
                second == 12
            );
        }
    }

    #[test]
    fn zero_then_constant_rel_time_does_not_arm_freeze_detection() {
        for live in [false, true] {
            let mut watch = ConsumptionWatch::default();
            let start = Instant::now();
            let mut sample = |second, pos| {
                let at = start + Duration::from_secs(second);
                let reader = live.then_some(ReaderActivity {
                    attached: true,
                    written: Some(at),
                });
                watch.stalled_at(1, at, reader, Some(pos))
            };
            assert!(!sample(0, 0.0));
            for second in (2..=16).step_by(2) {
                assert!(!sample(second, 4.0), "zero then placeholder at {second}s");
            }
            // Real progress between two positive values enables the check.
            assert!(!sample(18, 5.0));
            assert!(!sample(27, 5.0));
            assert!(sample(28, 5.0));
        }
    }

    #[test]
    fn constant_rel_time_never_arms_a_new_uri_or_program() {
        let mut watch = ConsumptionWatch::default();
        let start = Instant::now();
        let mut sample = |program, second, position| {
            watch.stalled_at(
                program,
                start + Duration::from_secs(second),
                None,
                Some(position),
            )
        };
        assert!(!sample(1, 0, 4.0));
        assert!(!sample(1, 2, 4.0));
        assert!(!sample(1, 16, 4.0));
        assert!(!sample(1, 18, 5.0));
        assert!(sample(1, 28, 5.0));
        assert!(!sample(2, 30, 6.0));
        assert!(!sample(2, 32, 6.0));
        assert!(!sample(2, 46, 6.0));
        watch.reset();
        assert!(!watch.clock_advanced);
    }

    #[test]
    fn file_reopen_needs_a_recent_confirmed_rewind_and_does_not_loop() {
        let now = Instant::now();
        let mut reopen = FileReopen::default();
        assert_eq!(reopen.observe(true, Some(6.0), Some(1.0), now), None);
        assert_eq!(reopen.observe(true, Some(18.0), Some(19.0), now), None);
        assert_eq!(reopen.observe(false, Some(19.0), Some(1.0), now), None);
        assert_eq!(reopen.observe(true, Some(19.0), Some(0.0), now), None);
        assert_eq!(
            reopen.observe(false, None, Some(1.0), now + Duration::from_secs(7)),
            None
        );
        assert_eq!(reopen.observe(true, Some(19.0), Some(2.0), now), Some(19.0));
        reopen.attempted = true;
        assert_eq!(reopen.observe(true, Some(19.0), Some(2.0), now), None);
    }

    #[test]
    fn idle_program_refresh_keeps_a_queued_room_probe() {
        let mut state = State {
            phase: Phase::Active,
            connected: true,
            output_enabled: true,
            control: Some(Control::Probe),
            control_busy: true,
            ..State::default()
        };
        // The worker already checked for Probe when the API enqueued it.
        // Refreshing the empty program must leave it for the next iteration.
        reserve_program(&mut state, 7, false);
        assert!(matches!(state.control, Some(Control::Probe)));
        assert!(state.control_busy);
        assert_eq!(state.playback_generation, 7);
        assert!(!state.owns_playback);

        state.control = Some(Control::Restart);
        reserve_program(&mut state, 8, false);
        assert!(state.control.is_none());
        assert!(!state.control_busy);
    }

    #[test]
    fn stopped_position_retains_only_this_receivers_observation() {
        let duration = 193.0;
        // A whole file always has origin zero, even on resuming at 92s.
        let first = measured_position(Some(1.0), 0.0, duration, false, None);
        assert_eq!(first, Some(1.0));
        assert!(!receiver_at_end(first, duration));
        assert_eq!(
            measured_position(Some(224.0), 0.0, duration, false, first),
            None
        );
        let early = measured_position(Some(0.0), 0.0, duration, true, Some(189.0));
        assert_eq!(early, Some(189.0));
        assert!(!receiver_at_end(early, duration));
        let end = measured_position(Some(0.0), 92.0, duration, true, Some(191.0));
        assert_eq!(end, Some(191.0));
        assert!(receiver_at_end(end, duration));
        assert!(!receiver_at_end(None, duration));
        assert!(!receiver_at_end(end, 0.0));
    }
    #[test]
    fn stopped_near_end_handles_reset_padded_duration_and_incomplete_delivery() {
        let now = Instant::now();
        let interval = Duration::from_secs(2);
        let mut end = EndPosition {
            receiver: measured_position(Some(0.0), 0.0, 120.0, true, Some(115.0)),
            playing: Some((115.0, now - interval)),
            duration: EndDuration::select(120.0, Some(120.0)),
            host_fallback: None,
        };
        assert_eq!(
            end.at_end(now, interval, false),
            Ok(vec![EndGrace::Extrapolated, EndGrace::DeliveryWaived])
        ); // F1: terminal RelTime reset.
        end.playing = None;
        end.receiver = Some(117.0);
        end.duration = EndDuration::select(120.0, Some(122.5));
        assert_eq!(
            end.at_end(now, interval, false),
            Ok(vec![EndGrace::MinDuration, EndGrace::DeliveryWaived])
        ); // F2: padded transport stream.
        end.receiver = Some(119.0);
        end.duration = EndDuration::select(120.0, Some(120.0));
        assert_eq!(
            end.at_end(now, interval, false),
            Ok(vec![EndGrace::DeliveryWaived])
        ); // F4: final GET still open.

        end.duration = EndDuration::select(1000.0, Some(1000.0));
        end.receiver = Some(971.0);
        assert_eq!(end.at_end(now, interval, true), Err(EndCheck::NotAtEnd));
        end.receiver = Some(994.0);
        assert_eq!(end.at_end(now, interval, true), Ok(vec![EndGrace::Ratio]));
        end.duration = EndDuration::select(120.0, Some(120.0));
        end.receiver = Some(114.0);
        assert_eq!(
            end.at_end(now, Duration::from_secs(5), true),
            Ok(vec![EndGrace::PollInterval])
        );
        end.receiver = Some(60.0);
        end.playing = Some((60.0, now - Duration::from_secs(90)));
        assert_eq!(
            end.at_end(now, Duration::from_secs(90), true),
            Err(EndCheck::NotAtEnd)
        );
        end.host_fallback = Some(119.0);
        assert_eq!(
            end.at_end(now, interval, false),
            Err(EndCheck::DeliveryIncomplete)
        );
        assert!(end.at_end(now, interval, true).is_ok());
        end.duration = EndDuration::select(120.0, Some(125.0));
        assert_eq!(
            end.at_end(now, interval, true),
            Ok(vec![EndGrace::MinDuration])
        );
    }

    #[test]
    fn receiver_positions_remain_observable_beyond_a_short_host_duration() {
        let duration = EndDuration::select(1.0, Some(120.0));
        assert_eq!(duration.source, EndDurationSource::HostOnMismatch);
        assert_eq!(duration.seconds, 1.0);
        let mut previous = None;
        for position in [7.0, 37.0, 40.0, 119.0] {
            previous = measured_position(
                Some(position),
                0.0,
                duration.position_limit,
                false,
                previous,
            );
            assert_eq!(previous, Some(position));
        }
        assert_eq!(
            measured_position(Some(0.0), 0.0, duration.position_limit, true, previous),
            Some(119.0)
        );
        assert_eq!(
            measured_position(Some(150.0), 0.0, duration.position_limit, false, previous),
            None
        );
    }

    #[test]
    fn position_past_a_short_host_timeline_cannot_use_near_end_grace() {
        let now = Instant::now();
        let end = EndPosition {
            duration: EndDuration::select(1.0, Some(120.0)),
            receiver: Some(40.0),
            playing: Some((40.0, now - Duration::from_secs(2))),
            host_fallback: Some(1.0),
        };
        for delivered in [false, true] {
            assert_eq!(
                end.at_end(now, Duration::from_secs(2), delivered),
                Err(EndCheck::NotAtEnd)
            );
        }
    }

    /// Why a stop that names its place is judged by that alone: in a long song
    /// the time since the last reading reaches the end from further away.
    #[test]
    fn a_long_song_that_stops_seconds_before_its_end_is_not_over() {
        let now = Instant::now();
        let interval = Duration::from_secs(2);
        for (length, away) in [(200.0, 6.5), (200.0, 8.0), (300.0, 7.0)] {
            let mut end = EndPosition {
                duration: EndDuration::select(length, None),
                receiver: Some(length - away),
                playing: None,
                host_fallback: None,
            };
            for delivered in [false, true] {
                let judged = end.at_end(now, interval, delivered);
                assert_eq!(judged, Err(EndCheck::NotAtEnd));
            }
            end.playing = Some((length - away - 0.5, now - Duration::from_millis(2600)));
            let judged = end.at_end(now, interval, true).unwrap();
            assert!(judged.contains(&EndGrace::Extrapolated), "{length} {away}");
        }
    }

    #[test]
    fn contradictory_receiver_clock_needs_measured_end_and_complete_delivery() {
        let now = Instant::now();
        let interval = Duration::from_secs(2);
        let mut end = EndPosition {
            duration: EndDuration::select(1.001, Some(120.0)),
            receiver: None,
            playing: Some((116.0, now - Duration::from_secs(6))),
            host_fallback: Some(120.0),
        };
        for position in [1.1, 40.0, 116.9, 123.1] {
            end.receiver = Some(position);
            assert_eq!(end.at_end(now, interval, true), Err(EndCheck::NotAtEnd));
        }
        for position in [117.0, 119.0, 120.0, 123.0] {
            end.receiver = Some(position);
            assert_eq!(
                end.at_end(now, interval, false),
                Err(EndCheck::DeliveryIncomplete)
            );
            assert_eq!(end.at_end(now, interval, true), Ok(vec![]));
        }
        let source = end.duration.source_for(end.receiver);
        assert_eq!(
            serde_json::to_value(source).unwrap(),
            "receiver_strict_beyond_host"
        );
        assert_eq!(
            end.duration.source_for(Some(1.0)),
            EndDurationSource::HostOnMismatch
        );
        assert_eq!(
            EndDuration::select(120.0, Some(60.0)).source_for(Some(60.0)),
            EndDurationSource::HostOnMismatch
        );
    }

    #[test]
    fn short_receiver_duration_cannot_finish_a_song_midway() {
        let now = Instant::now();
        let interval = Duration::from_secs(2);
        let mut end = EndPosition {
            duration: EndDuration::select(120.0, Some(60.0)),
            receiver: Some(60.0),
            playing: Some((60.0, now - interval)),
            host_fallback: Some(60.0),
        };
        assert_eq!(end.duration.source, EndDurationSource::HostOnMismatch);
        for delivered in [false, true] {
            assert_eq!(
                end.at_end(now, interval, delivered),
                Err(EndCheck::NotAtEnd)
            );
        }
        end.receiver = measured_position(
            Some(119.0),
            0.0,
            end.duration.position_limit,
            true,
            end.receiver,
        );
        assert_eq!(
            end.at_end(now, interval, false),
            Ok(vec![EndGrace::DeliveryWaived])
        );

        // Duration disagreement is bounded independently of song length.
        for (host, receiver) in [(120.0, 115.0), (1000.0, 995.0), (120.0, 122.5)] {
            let chosen = EndDuration::select(host, Some(receiver));
            assert_eq!(chosen.source, EndDurationSource::MinimumWithinTolerance);
            assert_eq!(chosen.seconds, host.min(receiver));
        }
        for receiver in [994.9, 1005.1, 970.0, 1030.0] {
            assert_eq!(
                EndDuration::select(1000.0, Some(receiver)).source,
                EndDurationSource::HostOnMismatch
            );
        }
    }

    #[test]
    fn tail_requires_real_consecutive_samples_and_respects_the_credible_timeline() {
        let mut duration = EndDuration::select(120.0, Some(36000.0));
        assert!(!duration.in_tail(113.99));
        assert!(duration.in_tail(114.0));
        assert!(!duration.in_tail(150.0));
        duration.source = duration.source_for(Some(150.0));
        assert!(!duration.in_tail(120.0));
        assert!(duration.in_tail(35999.0));
        assert!(!EndDuration::select(120.0, Some(60.0)).in_tail(60.0));
        assert!(!EndDuration::select(30.0, None).in_tail(28.0));
        assert!(!EndDuration::select(0.0, None).in_tail(1.0));

        let mut tail = TailRun::default();
        let now = Instant::now();
        let at = |seconds| now + Duration::from_secs(seconds);
        for second in [0, 1, 2, 3] {
            tail.observe(Some(119.0), at(second));
            assert!(!tail.frozen(at(second)));
        }
        tail.observe(Some(119.5), at(4));
        assert_eq!(tail.count, 1);
        for second in [6, 8, 10] {
            tail.observe(Some(119.5), at(second));
            assert_eq!(tail.frozen(at(second)), second == 10);
        }
        assert_eq!(tail.recent(at(17)), None);
        tail.observe(Some(119.5), at(17));
        assert_eq!(tail.count, 1);
        tail.observe(None, at(18));
        assert_eq!(tail.recent(at(18)), None);
    }

    #[test]
    fn conflicting_long_receiver_has_a_bounded_host_endpoint_and_common_delivery_requirement() {
        let now = Instant::now();
        let interval = Duration::from_secs(2);
        let mut end = EndPosition {
            receiver: None,
            playing: None,
            duration: EndDuration::select(120.0, Some(180.0)),
            host_fallback: Some(120.0),
        };
        for position in [119.0, 120.0, 121.0, 123.0, 177.0, 180.0] {
            end.receiver = Some(position);
            assert_eq!(end.at_end(now, interval, true), Ok(vec![]), "{position}");
            assert_eq!(
                end.at_end(now, interval, false),
                Err(EndCheck::DeliveryIncomplete),
                "{position}"
            );
        }
        for position in [112.0, 123.1, 150.0, 176.9, 183.1] {
            end.receiver = Some(position);
            assert_eq!(
                end.at_end(now, interval, true),
                Err(EndCheck::NotAtEnd),
                "{position}"
            );
        }
        // Evidence of playback on the receiver's longer timeline stays in
        // force if its eventual terminal response reports a lower position.
        end.duration.source = end.duration.source_for(Some(150.0));
        end.receiver = Some(120.0);
        assert_eq!(end.at_end(now, interval, true), Err(EndCheck::NotAtEnd));
    }

    #[test]
    fn compatible_padding_accepts_a_measured_stop_at_either_timeline_end() {
        let now = Instant::now();
        let interval = Duration::from_secs(2);
        for (host, receiver) in [(120.0, 125.0), (125.0, 120.0)] {
            let duration = EndDuration::select(host, Some(receiver));
            let end = EndPosition {
                receiver: measured_position(Some(125.0), 0.0, duration.position_limit, true, None),
                playing: None,
                duration,
                host_fallback: None,
            };
            assert_eq!(end.receiver, Some(125.0));
            assert_eq!(end.at_end(now, interval, true), Ok(vec![]));
            assert_eq!(
                end.at_end(now, interval, false),
                Ok(vec![EndGrace::DeliveryWaived])
            );
        }
    }

    #[test]
    fn extrapolation_needs_real_recent_progress_across_two_playing_observations() {
        let now = Instant::now();
        let step = Duration::from_secs(2);
        let playing = Some(TransportState::Playing);
        let mut progress = EndProgress::default();
        progress.observe(playing, Some(113.0), now - step);
        assert!(progress.fresh(now).is_none());
        progress.observe(playing, Some(115.0), now);
        let sample = progress.fresh(now + step).unwrap();
        assert!(sample.continuous_playing);
        let end = EndPosition {
            receiver: Some(sample.position),
            playing: Some((sample.position, sample.at)),
            duration: EndDuration::select(120.0, None),
            host_fallback: None,
        };
        assert_eq!(
            end.at_end(now + step, step, true),
            Ok(vec![EndGrace::Extrapolated])
        );
        let stale = now + END_SAMPLE_MAX_AGE + step;
        assert!(progress.fresh(stale).is_none());
        assert_eq!(end.at_end(stale, step, true), Err(EndCheck::NotAtEnd));

        progress.observe(playing, Some(115.0), now + step);
        assert!(progress.fresh(now + step).is_none(), "stationary sample");
        progress.observe(playing, Some(119.5), now + step * 2);
        assert!(progress.fresh(now + step * 2).is_none(), "seek-sized jump");
        progress.observe(Some(TransportState::Paused), Some(115.0), now + step * 3);
        progress.observe(playing, Some(116.0), now + step * 4);
        assert!(progress.fresh(now + step * 4).is_none(), "resume");
        progress.observe(None, Some(117.0), now + step * 5);
        assert!(
            !progress.fresh(now + step * 5).unwrap().continuous_playing,
            "transport gap"
        );
        progress.observe(playing, Some(118.0), now + step * 6);
        assert!(!progress.fresh(now + step * 6).unwrap().continuous_playing);
        progress.observe(playing, Some(119.0), now + step * 7);
        assert!(progress.fresh(now + step * 7).unwrap().continuous_playing);
        progress.stopped();
        assert!(
            !progress.fresh(now + step * 7).unwrap().continuous_playing,
            "repeated terminal read"
        );
    }

    #[test]
    fn last_eight_transport_samples_survive_reconnect_and_include_timeout() {
        let make =
            || SessionTrace::new(platform(), diagnostics::TargetKind::Purek, "1", "1").unwrap();
        let trace = make();
        trace.begin_receiver_connection();
        let disabled = MonitorSample {
            decision: MonitorDecision::Disabled,
            state: Some(TransportState::Unknown),
            operation: None,
        };
        trace.transport_poll(observed_poll(0, &disabled, true, false));
        for generation in 0..10 {
            trace.song_end_check(generation, Err(EndCheck::SeekSettling));
            trace.song_end_check(generation, Err(EndCheck::NotAtEnd));
        }
        trace.song_end_check(9, Ok(vec![EndGrace::DeliveryWaived]));
        for i in 0..10 {
            let last = i == 9;
            let state = (!last).then_some(TransportState::Playing);
            let mut poll = transport_read(i, state, None, last, true, last);
            poll.receiver_duration_s = Some(if i == 7 { 60.0 } else { 122.5 });
            poll.host_duration_s = Some(120.0);
            poll.end_duration_source =
                Some(EndDuration::select(120.0, poll.receiver_duration_s).source);
            poll.receiver_position_s = (!last).then_some(115.0);
            poll.elapsed_ms = if last { 4000 } else { 3 };
            trace.transport_poll(poll);
        }
        trace.end_mechanism(EndMechanism::ReceiverSilent);
        trace.end_failure("cast_receiver_unreachable");
        let next = make();
        next.inherit_history(&trace, TraceReplacement::Connection);
        let report = next.report();
        let end = &report.diagnostics()["cast"]["previous_sessions"][0];
        assert_eq!(end["end_mechanism"], "receiver_silent");
        let polls = end["evidence"]["transport_polls"].as_array().unwrap();
        assert_eq!(polls.len(), 8);
        assert_eq!(polls[0]["output"], 2);
        assert_eq!(polls[0]["state"], "playing");
        assert!(polls[7]["state"].is_null());
        assert_eq!(polls[7]["transport_error"], "timeout");
        assert_eq!(polls[7]["elapsed_ms"], 4000);
        assert_eq!(polls[7]["seen_playing"], true);
        assert_eq!(polls[7]["intentional_stop"], true);
        assert_eq!(polls[6]["receiver_position_s"], 115.0);
        assert_eq!(polls[6]["receiver_duration_s"], 122.5);
        assert_eq!(polls[6]["host_duration_s"], 120.0);
        assert_eq!(polls[5]["end_duration_source"], "host_on_mismatch");
        assert_eq!(polls[6]["end_duration_source"], "minimum_within_tolerance");
        assert_eq!(polls[6]["decision"], "direct_read");
        let pinned = &end["evidence"]["monitor_disabled"];
        assert_eq!(pinned["cause"], "unknown_state");
        assert!(pinned["at_ms"].is_u64());
        let ends = end["evidence"]["song_ends"].as_array().unwrap();
        assert_eq!(ends.len(), 8);
        assert_eq!(ends[0]["playback_generation"], 2);
        assert_eq!(ends[7]["end_check"], "seek_settling");
        assert_eq!(ends[7]["grace"], serde_json::json!(["delivery_waived"]));
        assert!(report.text().contains("delivery_waived"));
        assert!(report.text().contains("unknown_state"));
        assert!(report.text().contains("receiver_silent"));
    }

    #[test]
    fn waiting_for_the_state_is_not_a_receivers_silence() {
        let _serial = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let wait = Duration::from_millis(400);
        let heard = Since::now();
        let (locked, begun) = std::sync::mpsc::channel();
        let commit = std::thread::spawn(move || {
            with_app(|_| {
                locked.send(()).unwrap();
                std::thread::sleep(wait);
                Ok(())
            })
        });
        begun.recv().unwrap();
        with_app(|_| Ok(())).unwrap();
        commit.join().unwrap().unwrap();
        assert!(heard.at.elapsed() >= wait);
        let asked = heard.elapsed();
        assert!(asked < wait / 2, "{asked:?}");
        // Its own commits take as long, and time spent asking still counts.
        with_app(|_| {
            std::thread::sleep(wait);
            Ok(())
        })
        .unwrap();
        // A busy machine may sleep longer than told, so compare with the whole time.
        std::thread::sleep(wait / 2);
        let asked = heard.elapsed();
        assert!(asked >= wait / 2);
        assert!(asked + wait + wait / 2 <= heard.at.elapsed(), "{asked:?}");
        let later = heard.later(wait / 2).elapsed();
        assert!(later + wait / 2 <= heard.elapsed(), "{later:?}");
    }

    #[test]
    fn receiver_liveness_uses_success_clock_not_failure_count() {
        let start = Instant::now();
        let silent =
            |heard: Instant, failures, now: Instant| receiver_silent(now - heard, failures);
        // Many immediate failures cannot accelerate the silence allowance.
        assert!(!silent(start, 20, start + Duration::from_secs(7)));
        assert!(silent(start, 2, start + Duration::from_secs(8)));
        // A successful response, even on a slow receiver, starts a new window.
        let success = start + Duration::from_millis(7500);
        assert!(!silent(success, 1, start + Duration::from_secs(12)));
        assert!(silent(success, 1, success + RECEIVER_SILENCE));
        // Unsupported monitors are disabled, not treated as network failures.
        assert!(!silent(start, 0, start + Duration::from_secs(60)));
        for state in [
            TransportState::Paused,
            TransportState::Stopped,
            TransportState::NoMedia,
            TransportState::Transitioning,
        ] {
            assert!(!clock_after_observation(true, state));
        }
        assert!(clock_after_observation(false, TransportState::Playing));
        for running in [false, true] {
            assert_eq!(
                clock_after_observation(running, TransportState::Unknown),
                running
            );
        }
    }
    #[test]
    fn lagged_and_terminal_http_events_reach_cast_diagnostic_package() {
        use crate::dlna::cast_http::{HttpStage, Reason};
        use base64::Engine;
        use std::io::Read;
        let renderer = crate::dlna::session_fixture::renderer(
            "http://127.0.0.1:12345/description",
            "<root><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><UDN>uuid:cast-fixture</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/av</controlURL></service></serviceList></device></root>",
        );
        let trace = SessionTrace::new(platform(), diagnostics::TargetKind::Generic, "test", "test")
            .unwrap();
        let output = trace.begin_output(
            &renderer.context,
            OutputConfig {
                cell: None,
                reason: diagnostics::DeliveryReason::Manual,
                mode: diagnostics::Mode::File,
                mime: diagnostics::Mime::Ts,
                preflight: Default::default(),
            },
        );
        let (tx, mut rx) = tokio::sync::broadcast::channel(2);
        let mut event = HttpStageResult {
            stage: HttpStage::Get,
            context: renderer.context,
            generation: Some(1),
            connection_id: 1,
            elapsed: Duration::ZERO,
            http_status: Some(200),
            result: Ok(()),
            bytes_written: 188,
            disconnect_reason: None,
            media_time_us: None,
            live_start: None,
        };
        for _ in 0..3 {
            tx.send(event.clone()).unwrap();
        }
        event.stage = HttpStage::Disconnect;
        event.disconnect_reason = Some(Reason::Completed);
        tx.send(event).unwrap();
        drop(tx);
        drain_http(&trace, &mut rx, &[(1, output)].into(), None);
        trace.finish(false);
        let report = trace.report();
        assert_eq!(report.diagnostics()["cast"]["delivery_lagged_stages"], 2);
        assert!(report.json().contains("http.disconnect"));
        assert!(report.json().contains("completed"));
        let request: crate::DiagnosticRequest = serde_json::from_value(json!({"app_home":".tmp/no-data", "log_dir":".tmp/no-logs", "system":{}, "tools_and_tasks":{}, "cache_policy":{}, "runtime_state":{}, "connectivity_override":{}})).unwrap();
        let artifact = crate::native_host::diagnostics::assemble(&request, Some(&report)).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(artifact.zip_base64)
            .unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut content = String::new();
        zip.by_name("diagnostics.cast.json")
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&content).unwrap()["diagnostics"]["cast"]["delivery_lagged_stages"],
            2
        );
        assert!(!content.contains("127.0.0.1"));
        assert!(zip.by_name("diagnostics.cast.txt").is_ok());
        let plain = crate::native_host::diagnostics::assemble(&request, None).unwrap();
        assert!(!plain.files.contains_key("diagnostics.cast.json"));
    }
    #[test]
    fn reconnect_progress_reserves_media_only_for_known_durations() {
        assert_eq!(bounded_reconnect_progress(17.5, 26.0), 17.5);
        assert_eq!(bounded_reconnect_progress(26.0, 26.0), 25.0);
        assert_eq!(bounded_reconnect_progress(26.5, 26.0), 25.0);
        assert_eq!(bounded_reconnect_progress(1.5, 1.0), 0.0);
        assert_eq!(bounded_reconnect_progress(17.5, 0.0), 17.5);
    }

    #[test]
    fn actual_keyframe_origin_and_variable_dts_offset_preserve_resume_position() {
        for offset in [33_333, 66_667, 80_000] {
            let mut start = crate::experimental_libav::cast_mux::CastStart {
                source_start_us: 20_000_000,
                timestamp_origin_us: 20_000_000 - offset,
                profile: 100,
                level: 40,
                width: 1920,
                height: 1080,
                has_b_frames: true,
                audio_transcoded: false,
            };
            let actual_origin = start.source_start_us as f64 / 1_000_000.0;
            assert_eq!(actual_origin + presentation_elapsed(start, 5_000_000), 25.0);
            assert_eq!(actual_origin + 5.0, 25.0); // receiver RelTime; requested seek was 21s
            start.has_b_frames = false;
            assert!(
                (presentation_elapsed(start, 5_000_000) - (5.0 - offset as f64 / 1_000_000.0))
                    .abs()
                    < 0.000_001
            );
        }
        assert_eq!(bounded_position(125.0, 120.0), 120.0);
        assert_eq!(bounded_position(125.0, 0.0), 125.0);
    }
}
