// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EndMechanism {
    /// These two come only from the summary of an older version.
    HealthOffline,
    HealthIdentityChanged,
    TransportStopped,
    ReceiverSilent,
    HostEndpointClosed,
    DeliveryStalled,
    User,
    Superseded,
    SupersededByDiscovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EndCheck {
    NotObserved,
    PositionFailed,
    Paused,
    NotSeenPlaying,
    SeekSettling,
    NotAtEnd,
    DeliveryIncomplete,
    FinishRejected,
    FreezePending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EndGrace {
    Extrapolated,
    MinDuration,
    Ratio,
    PollInterval,
    DeliveryWaived,
    TailStop,
    TailStart,
    FrozenPosition,
    /// The receiver waited for more after everything was sent.
    TailWait,
}

#[derive(Clone, Serialize)]
struct SongEnd {
    playback_generation: u64,
    end_check: Option<EndCheck>,
    grace: Vec<EndGrace>,
}

#[derive(Clone, Serialize)]
struct MonitorDisabled {
    at_ms: u64,
    cause: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EndDurationSource {
    MinimumWithinTolerance,
    HostOnMismatch,
    ReceiverStrictBeyondHost,
    HostOnly,
    ReceiverOnly,
    Unavailable,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct TransportPoll {
    pub output: u64,
    pub decision: &'static str,
    pub receiver_duration_s: Option<f64>,
    pub host_duration_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_duration_source: Option<EndDurationSource>,
    pub receiver_position_s: Option<f64>,
    pub state: Option<&'static str>,
    pub position_advanced: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_reopen: Option<&'static str>,
    /// The two answers contradict each other. Nothing was judged by them, and
    /// the receiver was asked again at once.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asked_again: bool,
    pub position_duration_ratio: Option<f64>,
    pub elapsed_ms: u64,
    pub transport_error: Option<&'static str>,
    pub position_error: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_error: Option<&'static str>,
    pub seen_playing: bool,
    pub intentional_stop: bool,
    /// Whether the address it names is ours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<&'static str>,
}

/// Why a song that is over stays. Each is kept once per output.
#[derive(Clone, Debug, Default, Serialize)]
pub(super) struct Unfinished {
    #[serde(skip_serializing_if = "Option::is_none")]
    overdue: Option<Timed<Overdue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clock_lost: Option<Timed<ClockLost>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    taken_over: Option<Timed<TakenOver>>,
}

#[derive(Clone, Debug, Serialize)]
struct Timed<T> {
    at_ms: u64,
    #[serde(flatten)]
    fact: T,
}

/// The song reached its last seconds long ago and is still the current one.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Overdue {
    /// None: it did not answer.
    state: Option<Transport>,
    /// By the receiver's own clock, trusted or not.
    seconds_to_end: Option<f64>,
    position_trusted: bool,
    position_error: Option<&'static str>,
    delivery_complete: bool,
    /// Whether the time since the start could still stand in for a position.
    host_clock: bool,
    last_check: Option<EndCheck>,
}

impl Overdue {
    pub(crate) fn new(
        state: Option<TransportState>,
        seconds_to_end: Option<f64>,
        position_trusted: bool,
        position_error: Option<&'static str>,
        delivery_complete: bool,
        host_clock: bool,
        last_check: Option<EndCheck>,
    ) -> Self {
        Self {
            state: state.map(Transport::from),
            seconds_to_end,
            position_trusted,
            position_error,
            delivery_complete,
            host_clock,
            last_check,
        }
    }
}

/// The first answer after which the time since the start says no more where
/// the song is.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ClockLost {
    state: Option<Transport>,
    position_s: f64,
}

impl ClockLost {
    pub(crate) fn new(state: Option<TransportState>, position_s: f64) -> Self {
        Self {
            state: state.map(Transport::from),
            position_s,
        }
    }
}

/// Another player's media appeared. Its address is only told apart by kind.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TakenOver {
    state: Option<Transport>,
    seconds_to_end: f64,
    place: &'static str,
}

impl TakenOver {
    pub(crate) fn new(
        state: Option<TransportState>,
        seconds_to_end: f64,
        place: &'static str,
    ) -> Self {
        Self {
            state: state.map(Transport::from),
            seconds_to_end,
            place,
        }
    }
}

impl SessionTrace {
    fn unfinished(&self, output: u64, set: impl FnOnce(&mut Unfinished, u64)) {
        let at_ms = ms(self.elapsed());
        if let Some(o) = self.lock().outputs.iter_mut().find(|o| o.id == output) {
            set(&mut o.playback.unfinished, at_ms);
        }
    }

    pub(crate) fn overdue(&self, output: u64, fact: Overdue) {
        self.unfinished(output, |u, at_ms| u.overdue = Some(Timed { at_ms, fact }));
    }

    pub(crate) fn clock_lost(&self, output: u64, fact: ClockLost) {
        self.unfinished(output, |u, at_ms| {
            u.clock_lost = Some(Timed { at_ms, fact })
        });
    }

    pub(crate) fn taken_over(&self, output: u64, fact: TakenOver) {
        self.unfinished(output, |u, at_ms| {
            u.taken_over = Some(Timed { at_ms, fact })
        });
    }
}

#[derive(Clone, Serialize)]
struct PairingEvidence {
    qr_relation: &'static str,
    repeat_blocked: bool,
    description: &'static str,
    registration: &'static str,
    confirmation: &'static str,
}

/// Whether the receiver of a connection could be reached, and what a change of
/// the network did about it.
#[derive(Clone, Copy, Default, Serialize)]
struct ReachEvidence {
    outcome: Option<crate::dlna::Reach>,
    elapsed_ms: Option<u64>,
    /// Attempts that nobody asked for, and why the last of them was made.
    retries: u32,
    trigger: Option<crate::native_host::RefreshReason>,
}

#[derive(Clone, Serialize)]
pub(crate) struct RoomEvidence {
    pub uri_relation: &'static str,
    pub ownership_transition: &'static str,
    pub yield_reason: &'static str,
    pub stop_suppressed: bool,
    pub registration_state: &'static str,
}

#[derive(Clone, Default, Serialize)]
pub(super) struct SessionEvidence {
    #[serde(skip_serializing_if = "VecDeque::is_empty")]
    download_pacing: VecDeque<crate::app_state::native_session::pacing::Record>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pairing: Option<PairingEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reach: Option<ReachEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    handoff: Option<RoomEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uri_relation: Option<&'static str>,
    different_track_polls: u64,
    pub(super) end_mechanism: Option<EndMechanism>,
    http: VecDeque<EndpointEvidence>,
    /// Always empty and zero: older versions read both fields.
    health_failures: [(); 0],
    dropped_health_failures: usize,
    transport_polls: VecDeque<TimedPoll>,
    monitor_disabled: Option<MonitorDisabled>,
    song_ends: VecDeque<SongEnd>,
    pub(super) problem_marks: VecDeque<super::playback::ProblemMark>,
}

impl SessionEvidence {
    pub(super) fn detach_http(&mut self) {
        for endpoint in &mut self.http {
            endpoint.facts = endpoint.facts.detached();
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct TimedPoll {
    at_ms: u64,
    #[serde(flatten)]
    poll: TransportPoll,
}

#[derive(Clone, Serialize)]
struct EndpointEvidence {
    started_ms: u64,
    #[serde(flatten)]
    facts: super::super::cast_http::HttpEvidence,
}

impl SessionTrace {
    pub(crate) fn pairing_result<T>(
        &self,
        relation: &'static str,
        operation: &purek::PureKOperation<T>,
    ) {
        let outcome = |phase| match operation.stages.iter().rev().find(|s| s.phase == phase) {
            None => "not_attempted",
            Some(s) if s.stage.result.is_ok() => "ok",
            Some(_) => "failed",
        };
        self.lock().evidence.pairing = Some(PairingEvidence {
            qr_relation: relation,
            repeat_blocked: false,
            description: outcome(purek::Phase::DescriptionBefore),
            registration: outcome(purek::Phase::Register),
            confirmation: outcome(purek::Phase::Confirm),
        });
    }
    pub(crate) fn reached(&self, (outcome, elapsed): (crate::dlna::Reach, Duration)) {
        let mut s = self.lock();
        let reach = s.evidence.reach.get_or_insert_default();
        reach.outcome = Some(outcome);
        reach.elapsed_ms = Some(ms(elapsed));
    }
    pub(crate) fn network_retry(&self, retries: u32, trigger: crate::native_host::RefreshReason) {
        let mut s = self.lock();
        let reach = s.evidence.reach.get_or_insert_default();
        (reach.retries, reach.trigger) = (retries, Some(trigger));
    }
    pub(crate) fn pairing_rescan(&self, relation: &'static str, blocked: bool) {
        if let Some(pairing) = self.lock().evidence.pairing.as_mut() {
            pairing.qr_relation = relation;
            pairing.repeat_blocked = blocked;
        }
    }

    pub(crate) fn end_mechanism(&self, mechanism: EndMechanism) {
        let mut s = self.lock();
        if s.archive_state == ArchiveState::ReceiverConnection {
            s.evidence.end_mechanism.get_or_insert(mechanism);
            if matches!(mechanism, EndMechanism::User)
                && let Some(o) = s.outputs.back_mut()
                && !o.terminal
            {
                o.playback.ended_by.get_or_insert(EndedBy::Manual);
            }
        }
    }
    pub(crate) fn observe_endpoint(&self, endpoint: &super::super::cast_http::CastEndpoint) {
        let mut s = self.lock();
        if s.evidence.http.len() == CELLS {
            s.evidence.http.pop_front();
        }
        s.evidence.http.push_back(EndpointEvidence {
            started_ms: ms(self.elapsed()),
            facts: endpoint.evidence(),
        });
    }
    pub(crate) fn song_end_check(&self, generation: u64, result: Result<Vec<EndGrace>, EndCheck>) {
        let mut s = self.lock();
        let ends = &mut s.evidence.song_ends;
        if ends
            .back()
            .is_none_or(|entry| entry.playback_generation != generation)
        {
            if ends.len() == 8 {
                ends.pop_front();
            }
            ends.push_back(SongEnd {
                playback_generation: generation,
                end_check: None,
                grace: vec![],
            });
        }
        let entry = ends.back_mut().expect("current song end");
        match result {
            Ok(grace) => entry.grace = grace,
            Err(check) => {
                entry.end_check.get_or_insert(check);
            }
        }
    }

    pub(crate) fn track_observation(&self, relation: crate::dlna::dlna_policy::TrackRelation) {
        let mut state = self.lock();
        state.evidence.uri_relation = Some(relation.label());
        if relation == crate::dlna::dlna_policy::TrackRelation::Different {
            state.evidence.different_track_polls =
                state.evidence.different_track_polls.saturating_add(1);
        }
    }
    pub(crate) fn record_pacing(
        &self,
        mut record: crate::app_state::native_session::pacing::Record,
    ) {
        record.at_ms = ms(self.elapsed());
        let mut s = self.lock();
        let records = &mut s.evidence.download_pacing;
        if records.len() >= 120 {
            records.pop_front();
        }
        records.push_back(record);
    }
    pub(crate) fn room_evidence(&self, evidence: RoomEvidence) {
        self.lock().evidence.handoff = Some(evidence);
    }
    pub(crate) fn transport_poll(&self, poll: TransportPoll) {
        let mut s = self.lock();
        let at_ms = ms(self.elapsed());
        if poll.decision == "disabled"
            && s.evidence.monitor_disabled.is_none()
            && let Some(cause) = poll
                .transport_error
                .or((poll.state == Some("unknown")).then_some("unknown_state"))
        {
            s.evidence.monitor_disabled = Some(MonitorDisabled { at_ms, cause });
        }
        if let Some(o) = s.outputs.iter_mut().find(|o| o.id == poll.output) {
            let tail = &mut o.playback.last_polls;
            if tail.len() == 16 {
                tail.pop_front();
            }
            tail.push_back(TimedPoll {
                at_ms,
                poll: poll.clone(),
            });
        }
        if s.evidence.transport_polls.len() == 8 {
            s.evidence.transport_polls.pop_front();
        }
        s.evidence
            .transport_polls
            .push_back(TimedPoll { at_ms, poll });
    }
}
