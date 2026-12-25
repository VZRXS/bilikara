use super::*;

const HEALTH_FIRST: usize = 5;
const HEALTH_LAST: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EndMechanism {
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
    FrozenPosition,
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
    pub position_duration_ratio: Option<f64>,
    pub elapsed_ms: u64,
    pub transport_error: Option<&'static str>,
    pub position_error: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_error: Option<&'static str>,
    pub seen_playing: bool,
    pub intentional_stop: bool,
}

#[derive(Clone, Serialize)]
struct PairingEvidence {
    qr_relation: &'static str,
    repeat_blocked: bool,
    description: &'static str,
    registration: &'static str,
    confirmation: &'static str,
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
    handoff: Option<RoomEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uri_relation: Option<&'static str>,
    different_track_polls: u64,
    pub(super) end_mechanism: Option<EndMechanism>,
    http: VecDeque<EndpointEvidence>,
    health_failures: Vec<HealthRead>,
    dropped_health_failures: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_health_veto: Option<purek::HealthVeto>,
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

#[derive(Clone, Serialize)]
struct HealthRead {
    phase: &'static str,
    at_ms: u64,
    elapsed_ms: Option<u64>,
    transport_error: Option<&'static str>,
    http_status: Option<u16>,
    description: Option<Box<super::super::DescriptionFacts>>,
    consecutive_failures: usize,
    offline: Option<Offline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    veto: Option<purek::HealthVeto>,
}

#[derive(Clone, Serialize)]
struct Offline {
    recent_delivery: bool,
    since_last_delivery_ms: Option<u64>,
    since_first_failure_ms: u64,
}

impl State {
    pub(super) fn record_health(&mut self, phase: &purek::PhaseResult, event: &Event) {
        use purek::HealthState;
        let facts = &phase.facts;
        if !facts.health_read || facts.health_decision == Some(HealthState::Cancelled) {
            return;
        }
        if let Some(veto) = facts.veto {
            self.evidence.last_health_veto = Some(veto);
        }
        let offline = facts.health_decision == Some(HealthState::Offline);
        if phase.stage.result.is_err() || offline {
            if !self.health_chain_open {
                self.evidence.health_failures.clear();
                self.evidence.dropped_health_failures = 0;
                self.health_chain_open = true;
            }
            let chain = &mut self.evidence.health_failures;
            if chain.len() == HEALTH_FIRST + HEALTH_LAST {
                chain.remove(HEALTH_FIRST);
                self.evidence.dropped_health_failures =
                    self.evidence.dropped_health_failures.saturating_add(1);
            }
            let first_ms = chain.first().map_or(event.at_ms, |read| read.at_ms);
            chain.push(HealthRead {
                phase: event.stage,
                at_ms: event.at_ms,
                elapsed_ms: event.elapsed_ms,
                transport_error: event.transport_error,
                http_status: event.http_status,
                description: event.description.clone(),
                consecutive_failures: if phase.phase == purek::Phase::Health {
                    facts.consecutive_failures
                } else {
                    self.evidence
                        .dropped_health_failures
                        .saturating_add(chain.len() + 1)
                },
                veto: facts.veto,
                offline: offline.then(|| Offline {
                    recent_delivery: facts.recent_delivery,
                    since_last_delivery_ms: facts.since_delivery.map(ms),
                    since_first_failure_ms: facts
                        .since_first_failure
                        .map_or_else(|| event.at_ms.saturating_sub(first_ms), ms),
                }),
            });
        } else {
            self.health_chain_open = false;
        }
        match facts.health_decision {
            Some(HealthState::Offline) => {
                self.evidence.end_mechanism = Some(EndMechanism::HealthOffline)
            }
            Some(HealthState::IdentityChanged) => {
                self.evidence.end_mechanism = Some(EndMechanism::HealthIdentityChanged)
            }
            _ => {}
        }
    }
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
