// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A held room keeps its worker and registration. Only the media generation
//! ends. The old worker also needs the Stop fence after State::replace.
use super::*;
use crate::app_state::{AppState, PlaylistItem};
use crate::dlna::dlna_policy::TrackRelation;

#[derive(Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Step {
    #[default]
    Active,
    Yielding,
    Yielded,
    Foreign,
    Resuming,
}

#[derive(Default)]
pub(in crate::native_host) struct Handoff {
    pub(super) step: Step,
    pub suppress: Arc<AtomicBool>,
    revision: u64,
    foreign: bool,
    pub restarting: bool,
    pub error: Option<&'static str>,
    relation: TrackRelation,
}
impl Handoff {
    pub fn blocked(&self) -> bool {
        self.step != Step::Active
    }
    pub fn retiring(&self) -> bool {
        self.blocked() && !self.restarting
    }
}
pub(super) fn held_error() -> ApiError {
    ApiError::new(409, "cast_yielded", "Receiver playback is held")
}
fn stale() -> ApiError {
    ApiError::new(409, "cast_handoff_stale", "Receiver or program changed")
}

impl State {
    fn in_room(&self) -> bool {
        self.connected
            && self.output_enabled
            && self.connection_id.is_some()
            && self.room.as_ref().and_then(|r| r.room_kind()) == Some("ktv")
    }
    fn can_handoff(&self, resume: bool) -> bool {
        self.in_room()
            && self.owns_playback
            && self.reconnect.is_none()
            && !self.cancel.is_cancelled()
            && !self.control_busy
            && self.control.is_none()
            && !self.room_busy
            && self.pending.is_none()
            && !self.self_test.running
            && !self.pipeline_running
            && !self.switching_track
            && !self.file_regenerating
            && if resume {
                matches!(self.handoff.step, Step::Yielded | Step::Foreign)
            } else {
                self.phase == Phase::Active
                    && matches!(self.handoff.step, Step::Active | Step::Foreign)
            }
    }
    pub(super) fn room_handoff(&self, host: bool, current: Option<&PlaylistItem>) -> Option<Value> {
        self.in_room().then(||json!({"state":self.handoff.step,"can_yield":host&&self.can_handoff(false),
            "can_resume":host&&self.can_handoff(true)&&current.is_some_and(|item|item.cache_status=="ready"),
            "error_code":self.handoff.error}))
    }
    pub(super) fn handoff_binding(&self) -> Value {
        if !self.in_room() {
            return Value::Null;
        }
        json!({"connection_id":self.connection_id,"operation_id":self.operation,
            "room_generation":self.room_generation,"playback_generation":self.playback_generation,
            "output_generation":self.generation,"revision":self.handoff.revision})
    }
    pub(crate) fn room_held(&self) -> bool {
        self.handoff.blocked()
    }
    pub(crate) fn sync_held_program(&mut self, generation: u64) {
        if self.handoff.retiring() && generation != self.playback_generation {
            self.playback_generation = generation;
            self.position = 0.0;
            self.duration = 0.0;
            self.handoff.revision += 1;
            if self.handoff.step == Step::Resuming {
                self.handoff_failed("cast_no_media");
            }
        }
    }
    fn evidence(&self, transition: &'static str, registration: &'static str) {
        if let Some(trace) = &self.trace {
            trace.room_evidence(diagnostics::RoomEvidence {
                uri_relation: self.handoff.relation.label(),
                ownership_transition: transition,
                yield_reason: if self.handoff.foreign {
                    "foreign_track"
                } else {
                    "host"
                },
                stop_suppressed: self.handoff.suppress.load(Ordering::Acquire),
                registration_state: registration,
            });
        }
    }
    pub(super) fn begin_hold(&mut self, foreign: bool) {
        self.recent = Default::default();
        self.handoff.foreign = foreign;
        self.handoff.suppress.store(true, Ordering::Release);
        self.handoff.step = Step::Yielding;
        self.handoff.revision += 1;
        self.handoff.error = None;
        self.paused = true;
        self.control = None;
        self.control_busy = true;
        self.receiver_volume.suspend_output();
        self.evidence("holding", "retained");
    }
    pub(super) fn clear_transient_track(&mut self, paused: bool) {
        self.handoff.step = Step::Active;
        self.handoff.suppress.store(false, Ordering::Release);
        self.paused = paused;
        self.control_busy = false;
        self.evidence("stale_sample", "retained");
    }
    pub(super) fn parked(&mut self) {
        self.phase = if self.handoff.foreign {
            Phase::Active
        } else {
            Phase::Yielded
        };
        self.handoff.step = if self.handoff.foreign {
            Step::Foreign
        } else {
            Step::Yielded
        };
        self.control_busy = false;
        self.control = None;
        self.delivered = false;
        self.receiver_state = None;
        self.paused = true;
        self.file_regenerating = false;
        self.evidence(
            "held",
            if self.handoff.error.is_some() {
                "unverified"
            } else {
                "retained"
            },
        );
    }
    pub(super) fn handoff_failed(&mut self, code: &'static str) {
        self.handoff.error = Some(code);
        self.handoff.restarting = false;
        self.handoff.revision += 1;
        self.parked();
    }
    pub(super) fn resumed(&mut self) {
        if self.handoff.restarting {
            self.handoff.restarting = false;
            self.handoff.step = Step::Active;
            self.handoff.revision += 1;
            self.handoff.suppress.store(false, Ordering::Release);
            self.control_busy = false;
            self.paused = false;
            self.evidence("resumed", "retained");
        }
    }
    pub(super) fn observe_relation(&mut self, relation: TrackRelation) {
        self.handoff.relation = relation;
        if let Some(trace) = &self.trace {
            trace.track_observation(relation);
        }
    }
}

pub(super) fn request(app: &mut AppState, path: &str, body: &Value) -> Result<Value, ApiError> {
    let input = app.current_program()?;
    let cast = &mut app.native().cast;
    if !cast.in_room()
        || *body != cast.handoff_binding()
        || input.playback_generation != cast.playback_generation
    {
        return Err(stale());
    }
    let resume = path == "/api/cast/resume";
    if !cast.can_handoff(resume) {
        return Err(ApiError::new(
            409,
            "cast_handoff_busy",
            "Receiver operation in progress",
        ));
    }
    if resume {
        if !input
            .current_item
            .is_some_and(|item| item.cache_status == "ready")
        {
            return Err(ApiError::new(409, "cast_no_media", "No ready program"));
        }
        cast.handoff.step = Step::Resuming;
        cast.handoff.revision += 1;
        cast.handoff.error = None;
        cast.control_busy = true;
    } else if cast.handoff.step == Step::Foreign {
        // Already parked behind the worker barrier. Only this Host decision
        // converts foreign-media protection into an intentional room yield.
        cast.handoff.foreign = false;
        cast.handoff.revision += 1;
        cast.handoff.error = None;
        cast.parked();
    } else {
        cast.begin_hold(false);
    }
    let operation = cast.operation;
    app.native().revision += 1;
    Ok(json!({"accepted":true,"operation_id":operation}))
}
