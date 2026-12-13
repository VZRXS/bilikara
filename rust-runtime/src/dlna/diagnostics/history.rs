//! Only bounded, already classified facts cross the per-connection salt boundary.
use super::*;

#[derive(Clone, Serialize)]
pub(super) struct StageSummary {
    stage: &'static str,
    at_ms: u64,
    attempt: u8,
    elapsed_ms: Option<u64>,
    transport_error: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    upnp_code: Option<u32>,
    disposition: &'static str,
    #[serde(skip)]
    code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    late_get: Option<super::super::cast_http::LateGet>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<Box<super::super::DescriptionFacts>>,
}
impl From<&Event> for StageSummary {
    fn from(e: &Event) -> Self {
        Self {
            stage: e.stage,
            at_ms: e.at_ms,
            attempt: e.attempt,
            elapsed_ms: e.elapsed_ms,
            transport_error: e.transport_error,
            http_status: e.http_status,
            upnp_code: e.upnp_code,
            disposition: e.disposition,
            code: e.code,
            late_get: e.late_get.clone(),
            description: e.description.clone(),
        }
    }
}
#[derive(Clone, Serialize)]
pub(super) struct SessionEnd {
    ended_at_ms: u64,
    reason: &'static str,
    end_mechanism: Option<EndMechanism>,
    evidence: SessionEvidence,
    recent_outputs: Vec<Value>,
    stage: &'static str,
    stages: VecDeque<StageSummary>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TraceReplacement {
    Connection,
    Discovery,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArchiveState {
    NoReceiverActivity,
    ReceiverStages,
    ReceiverConnection,
    Archived,
}

impl ArchiveState {
    pub(super) fn receiver_activity(&mut self) {
        if *self == Self::NoReceiverActivity {
            *self = Self::ReceiverStages;
        }
    }
}

impl SessionTrace {
    pub(crate) fn begin_receiver_connection(&self) -> u64 {
        self.lock().archive_state = ArchiveState::ReceiverConnection;
        self.begin_connection()
    }

    pub(crate) fn inherit_history(&self, previous: &Self, replacement: TraceReplacement) {
        let mut old = previous.lock();
        if old.archive_state == ArchiveState::ReceiverConnection
            || (replacement == TraceReplacement::Discovery
                && old.archive_state == ArchiveState::ReceiverStages)
        {
            // Refine a generic cancellation only once the search installs its
            // trace. Failed connections have already archived their original R1.
            let reason = if replacement == TraceReplacement::Discovery
                && matches!(
                    old.evidence.end_mechanism,
                    None | Some(EndMechanism::Superseded)
                ) {
                old.evidence.end_mechanism = Some(EndMechanism::SupersededByDiscovery);
                "superseded_by_discovery"
            } else if old.finished.as_ref().is_some_and(|f| f.2) {
                "cancelled"
            } else {
                "reconnected"
            };
            let at = old
                .finished
                .as_ref()
                .map_or_else(|| ms(previous.elapsed()), |f| f.0);
            let stage = old.recent.back().map_or("session", |e| e.stage);
            old.archive(at, reason, stage);
        }
        let history = old.previous_sessions.clone();
        drop(old);
        self.lock().previous_sessions = history;
    }
    /// The latest archived session end (already classified, bounded facts),
    /// for the restart-surviving summary the cast session persists.
    pub(crate) fn last_end(&self) -> Option<Value> {
        let state = self.lock();
        state
            .previous_sessions
            .back()
            .and_then(|end| serde_json::to_value(end).ok())
    }
    pub(crate) fn archive_cancelled(&self) {
        let mut state = self.lock();
        if state.archive_state == ArchiveState::ReceiverConnection {
            let stage = state.recent.back().map_or("session", |e| e.stage);
            state.archive(ms(self.elapsed()), "cancelled", stage);
        }
    }
    pub(crate) fn end_failure(&self, code: &str) {
        let mut s = self.lock();
        let failed = s
            .recent
            .iter()
            .rev()
            .find(|event| event.code == Some(code) || event.transport_error == Some(code));
        // Protocol and policy codes come from the typed events. Session-level
        // outcomes without a matching wire event must also be allowlisted.
        let reason = failed
            .and_then(|e| {
                [e.code, e.transport_error]
                    .into_iter()
                    .flatten()
                    .find(|c| *c == code)
            })
            .or_else(|| SESSION_CODES.iter().copied().find(|c| *c == code))
            .unwrap_or("unknown");
        let stage = failed
            .or_else(|| {
                s.recent.iter().rev().find(|e| {
                    e.transport_error.is_some()
                        && e.stage != "purek_revoke"
                        && e.stage != SoapAction::Stop.as_str()
                        && e.disposition != "ignored"
                })
            })
            .map_or("session", |e| e.stage);
        s.archive(ms(self.elapsed()), reason, stage);
    }
}
impl State {
    fn archive(&mut self, ended_at_ms: u64, reason: &'static str, stage: &'static str) {
        if self.previous_sessions.len() == 3 {
            self.previous_sessions.pop_front();
        }
        self.evidence.end_mechanism = self.evidence.end_mechanism.or(match reason {
            "cast_receiver_stalled" => Some(EndMechanism::DeliveryStalled),
            "cast_transport_stopped" => Some(EndMechanism::TransportStopped),
            "cast_receiver_unreachable" => Some(EndMechanism::ReceiverSilent),
            "cast_reconnect_superseded" | "reconnected" => Some(EndMechanism::Superseded),
            _ => None,
        });
        self.previous_sessions.push_back(SessionEnd {
            ended_at_ms,
            end_mechanism: self.evidence.end_mechanism,
            evidence: self.evidence.clone(),
            recent_outputs: self.outputs.iter().map(Output::summary).collect(),
            reason,
            stage,
            stages: self.recent.clone(),
        });
        self.archive_state = ArchiveState::Archived;
    }
}
const SESSION_CODES: &[&str] = &[
    "cast_receiver_stalled",
    "cast_receiver_unreachable",
    "cast_transport_stopped",
    "cast_reconnect_superseded",
    "cast_network_wait_expired",
    "cast_reconnect_exhausted",
    "cast_recovering",
    "cast_not_recovering",
    "cast_backend_unavailable",
    "cast_prepare_failed",
    "cast_publish_failed",
    "cast_live_rejected",
    "cast_live_unsupported",
    "cast_renderer_unavailable",
    "cast_endpoint",
    "cast_media_unavailable",
    "cast_worker_unavailable",
    "cast_media_unsupported_codec",
    "cast_platform_unavailable",
    "cast_platform_foreground_required",
    "cast_platform_already_installed",
    "missing_av_transport",
    "not_renderer",
    "purek_qr_invalid",
    "purek_qr_lebo",
    "purek_qr_youzi",
    "purek_qr_dangbei",
    "cast_preferences_write_failed",
    "cast_no_media",
    "cast_queue_finished",
    "cast_purek_unavailable",
    "cast_track_restore_failed",
    "purek_identity_changed",
    "purek_unavailable",
    "stale_player",
    "cancelled",
];
