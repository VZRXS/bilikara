// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A receiver that the present network does not reach is asked for again when
//! the network of this Host changes, without another scan. That a network has
//! the right name says nothing, and not every system tells the name: only the
//! addresses and the way out of this machine count.
//!
//! Waiting takes nothing. The connection is over, local playback goes on, and
//! the first question of an attempt changes no state either: only a receiver
//! that answers is connected to, as if somebody had pressed the button again.
use super::*;
use crate::app_state::AppState;
use crate::dlna::{REACH_LIMIT, Reach, reach};
use crate::native_host::RefreshReason;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Instant;

/// Finding the right network takes a person a minute or two. After this long
/// they have moved on, and music that starts by itself would be a surprise.
const KEEP: Duration = Duration::from_secs(300);
/// Addresses come before the routes and the neighbours are ready.
const SETTLE: Duration = Duration::from_secs(1);
/// A phone that comes back to the App after a while needs a moment for its Wi-Fi:
/// so long the same network is asked again, this often.
const WAKING: Duration = Duration::from_secs(45);
const AGAIN: Duration = Duration::from_secs(3);
/// Before asking again where this system does not allow an output yet.
const NOT_ALLOWED_YET: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub(super) enum Target {
    /// By its code, or by the address of its description.
    Room(Box<super::super::purek::Room>),
    Device(Box<Renderer>),
    /// The room that a Remote scanned for the Host, with the Host's permission.
    Assisted {
        remote: String,
        request: String,
        epoch: String,
    },
}

/// What goes on over several attempts for one target.
#[derive(Clone, Copy)]
struct Count {
    deadline: Instant,
    retries: u32,
}

struct Retry {
    serial: u64,
    target: Target,
    confirmed: bool,
    /// Whatever anybody does about casting changes one of these.
    operation: u64,
    room_generation: u64,
    count: Count,
    /// The network of the last attempt, by generation, and when it ended.
    tried: u64,
    asked: Instant,
    /// The newest one, and since when.
    seen: (u64, Instant),
    not_before: Instant,
}

/// The connection that an attempt began.
struct Carried {
    operation: u64,
    count: Count,
    trigger: RefreshReason,
}

#[derive(Default)]
pub(in crate::native_host) struct Slot {
    serial: u64,
    armed: Option<Retry>,
    carried: Option<Carried>,
}

#[cfg(test)]
impl Slot {
    pub(super) fn expire(&mut self) {
        if let Some(retry) = &mut self.armed {
            retry.count.deadline = Instant::now();
        }
    }
    pub(super) fn expect_another_device(&mut self) {
        if let Some(Retry {
            target: Target::Device(renderer),
            ..
        }) = &mut self.armed
        {
            renderer.description.id = "uuid:another-device".into();
        }
    }
}

impl Retry {
    fn current(&self, state: &State) -> bool {
        self.operation == state.operation
            && self.room_generation == state.room_generation
            && state.phase == Phase::Idle
            && state.pending.is_none()
            && !state.connected
            && !state.self_test.running
            && Instant::now() < self.count.deadline
    }
}

impl State {
    pub(in crate::native_host) fn awaits_network(&self) -> bool {
        let armed = self.network_retry.armed.as_ref();
        armed.is_some_and(|retry| retry.current(self))
    }

    /// The permission of a Remote ended.
    pub(in crate::native_host) fn forget_assisted_retry(&mut self) {
        let retry = &mut self.network_retry;
        retry
            .armed
            .take_if(|retry| matches!(retry.target, Target::Assisted { .. }));
    }

    fn retry(&mut self, serial: u64) -> Option<&mut Retry> {
        let retry = self.network_retry.armed.as_ref()?;
        if retry.serial != serial || !retry.current(self) {
            return None;
        }
        self.network_retry.armed.as_mut()
    }
}

/// How often this connection was tried before, and why now again.
pub(super) fn begun(state: &State, operation: u64) -> Option<(u32, RefreshReason)> {
    let carried = state.network_retry.carried.as_ref()?;
    (carried.operation == operation).then_some((carried.count.retries, carried.trigger))
}

/// `network` is where `operation` failed to reach its receiver.
pub(super) fn arm(
    state: &mut State,
    operation: u64,
    network: u64,
    target: Target,
    confirmed: bool,
) {
    // A receiver that was lost has its own recovery.
    if state.operation != operation || state.reconnect.is_some() {
        return;
    }
    let now = Instant::now();
    let carried = state.network_retry.carried.take();
    let count = carried
        .filter(|carried| carried.operation == operation)
        .map_or(
            Count {
                deadline: now + KEEP,
                retries: 0,
            },
            |carried| carried.count,
        );
    let slot = &mut state.network_retry;
    slot.serial += 1;
    slot.armed = Some(Retry {
        serial: slot.serial,
        target,
        confirmed,
        operation,
        room_generation: state.room_generation,
        count,
        tried: network,
        asked: now,
        seen: (network, now),
        not_before: now,
    });
}

/// One question to the receiver, outside the state lock.
pub(super) struct Trial {
    serial: u64,
    network: u64,
    trigger: RefreshReason,
    question: Question,
}
enum Question {
    Address(url::Url),
    Device(Box<Renderer>),
}

/// Whether to ask now. Forgets a target that nobody waits for any more.
/// `returned` is when the App came back to the screen.
pub(super) fn due(app: &mut AppState, returned: Option<Instant>) -> Option<Trial> {
    let barred = app.native_remote_mode_guard().is_err() || app.native_session_choice_pending();
    let change = app.native().network.change();
    let state = &mut app.native().cast;
    let retry = state.network_retry.armed.as_ref()?;
    if !retry.current(state) {
        state.network_retry.armed = None;
        app.native().revision += 1;
        return None;
    }
    let busy = barred || state.pipeline_running;
    let room = state.room.as_ref().map(|room| room.description.clone());
    let retry = state.network_retry.armed.as_mut()?;
    let now = Instant::now();
    if retry.seen.0 != change.generation {
        retry.seen = (change.generation, now);
    }
    let waking = returned.is_some_and(|at| at.elapsed() < WAKING) && retry.asked.elapsed() >= AGAIN;
    if busy
        || retry.tried == change.generation && !waking
        || !change.lan_available
        || now < retry.not_before.max(retry.seen.1 + SETTLE)
    {
        return None;
    }
    let question = match &retry.target {
        Target::Room(room) => Question::Address(room.description.clone()),
        Target::Device(renderer) => Question::Device(renderer.clone()),
        Target::Assisted { .. } => Question::Address(room?),
    };
    Some(Trial {
        serial: retry.serial,
        network: change.generation,
        trigger: if retry.tried == change.generation {
            RefreshReason::Resume
        } else {
            change.last_reason
        },
        question,
    })
}

enum Answer {
    /// With what a listed device says about itself now.
    There(Option<Box<Renderer>>),
    NotThere,
    /// It answers, and the button would lead to this error.
    Failed(String),
}

pub(super) fn endpoint(url: &url::Url) -> Option<SocketAddrV4> {
    match url.host()? {
        url::Host::Ipv4(address) => Some(SocketAddrV4::new(
            address,
            url.port_or_known_default().unwrap_or(80),
        )),
        _ => None,
    }
}

/// Where this system sends it from is part of the question.
const ANY: Option<Ipv4Addr> = None;

impl Trial {
    async fn ask(&self, cancel: &CancellationToken) -> (Answer, Option<(Reach, Duration)>) {
        let url = match &self.question {
            Question::Address(url) => url.clone(),
            Question::Device(renderer) => match url::Url::parse(&renderer.description.location) {
                Ok(url) => url,
                Err(_) => return (Answer::NotThere, None),
            },
        };
        // The connection itself looks a name up, once.
        let Some(target) = endpoint(&url) else {
            return (Answer::There(None), None);
        };
        let (step, _) = reach(ANY, target, REACH_LIMIT, cancel).await;
        let reached = Reach::among([&step].into_iter());
        if step.result.is_err() && reached.is_none_or(|(outcome, _)| outcome != Reach::Refused) {
            return (Answer::NotThere, reached);
        }
        let Question::Device(before) = &self.question else {
            return (Answer::There(None), reached);
        };
        // The address may belong to another device in this network.
        let found = worker::load_renderer(url.as_str(), None, cancel).await;
        let answer = match found.result {
            Ok(renderer) if same_receiver(before, &renderer) => {
                Answer::There(Some(Box::new(renderer)))
            }
            Ok(_) => Answer::Failed("cast_identity_changed".into()),
            Err(error) if error.is_network() || error.is_cancelled() => Answer::NotThere,
            Err(error) => Answer::Failed(error.code.as_str().into()),
        };
        (answer, reached)
    }
}

fn same_receiver(before: &Renderer, now: &Renderer) -> bool {
    match (preference_key(before), preference_key(now)) {
        (Some(before), Some(now)) => before == now,
        // Without an identity its name and address have to do.
        (None, None) => before.description.name == now.description.name,
        _ => false,
    }
}

/// Resolves when somebody did something else meanwhile.
async fn superseded(context: &HostContext, serial: u64) {
    loop {
        let waiting = with_app(|app| Ok(app.native().cast.retry(serial).is_some()));
        if context.stop.load(Ordering::Acquire) || !waiting.unwrap_or(false) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// On the worker's own thread, so that nothing else connects meanwhile.
pub(super) async fn attempt(context: &Arc<HostContext>, trial: Trial) {
    let cancel = CancellationToken::new();
    let (answer, reached) = tokio::select! {
        biased;
        () = superseded(context, trial.serial) => return,
        answer = trial.ask(&cancel) => answer,
    };
    let there = with_app(|app| Ok(note(app, &trial, answer, reached)));
    if let Ok(Some(renderer)) = there {
        connect(context, &trial, renderer);
    }
}

/// `Some` if the receiver is there and still wanted.
fn note(
    app: &mut AppState,
    trial: &Trial,
    answer: Answer,
    reached: Option<(Reach, Duration)>,
) -> Option<Option<Box<Renderer>>> {
    let state = &mut app.native().cast;
    let retry = state.retry(trial.serial)?;
    retry.tried = trial.network;
    retry.asked = Instant::now();
    retry.count.retries = retry.count.retries.saturating_add(1);
    let retries = retry.count.retries;
    if let Some(trace) = &state.trace {
        trace.network_retry(retries, trial.trigger);
        if let Some(reached) = reached {
            trace.reached(reached);
        }
    }
    match answer {
        Answer::There(renderer) => return Some(renderer),
        Answer::NotThere => {}
        Answer::Failed(code) => {
            let shown = projection::public_error(&code).to_owned();
            state.network_retry = Slot {
                serial: state.network_retry.serial,
                ..Slot::default()
            };
            state.room_failure = Some((shown, "description"));
            state.room_error = Some(code.clone());
            state.error_code = Some(code);
            app.native().revision += 1;
        }
    }
    None
}

/// The same admission as for a person's press.
fn connect(context: &Arc<HostContext>, trial: &Trial, renderer: Option<Box<Renderer>>) {
    let waiting = with_app(|app| {
        let retry = app.native().cast.retry(trial.serial);
        Ok(retry.map(|retry| (retry.target.clone(), retry.confirmed, retry.count)))
    });
    let Ok(Some((target, confirmed, count))) = waiting else {
        return;
    };
    // Null for a Remote's room, which is bound by its permission instead.
    let result = if let Target::Assisted {
        remote,
        request,
        epoch,
    } = &target
    {
        super::super::purek::assisted_connect(context, remote, (request, epoch))
            .map(|_| Value::Null)
    } else {
        with_connect_handoff(|app, handoff| {
            if app.native().cast.retry(trial.serial).is_none() {
                return Err(ApiError::new(409, "cast_cancelled", "Another cast action"));
            }
            if !handoff.ready(app)? {
                return Ok(None);
            }
            let output = crate::cast_platform::OutputLease::acquire_retained()
                .map_err(|e| ApiError::new(409, e.code(), e.code()))?;
            if let Target::Room(room) = &target {
                let cast = &mut app.native().cast;
                let fresh = cast.reset_pause_room == Some(cast.room_generation);
                cast.room_generation += 1;
                cast.reset_pause_room = fresh.then_some(cast.room_generation);
                admit_prepared(app, context, (**room).clone(), output, confirmed, None)?;
            } else {
                admit_chosen(app, context, renderer.clone(), None, output, confirmed)?;
            }
            Ok(Some(json!(app.native().cast.operation)))
        })
    };
    let _ = with_app(|app| {
        let state = &mut app.native().cast;
        match result {
            Ok(admitted)
                if matches!(state.pending, Some(Request::Connect { .. }))
                    && (admitted.is_null() || admitted == state.operation) =>
            {
                state.network_retry.carried = Some(Carried {
                    operation: state.operation,
                    count,
                    trigger: trial.trigger,
                });
            }
            Ok(_) => {}
            Err(error) => {
                // An app in the background may not play yet: the person is
                // still in the system's settings, where they chose the network.
                let later = matches!(
                    error.code.as_str(),
                    "cast_platform_foreground_required" | "cast_native_output_active"
                );
                if let Some(retry) = state.retry(trial.serial).filter(|_| later) {
                    retry.tried = trial.network.wrapping_sub(1);
                    retry.not_before = Instant::now() + NOT_ALLOWED_YET;
                } else if state.retry(trial.serial).is_some() {
                    state.network_retry.armed = None;
                }
                app.native().revision += 1;
            }
        }
        Ok(())
    });
}
