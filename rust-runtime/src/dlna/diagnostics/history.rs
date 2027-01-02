// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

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

/// Typed facts of an archived session end (`SessionTrace::last_end`).
pub(crate) struct EndFacts {
    pub stage: &'static str,
    pub end_mechanism: Option<&'static str>,
    pub stages: Vec<StageFacts>,
}

/// Typed facts of one archived stage.
pub(crate) struct StageFacts {
    pub stage: &'static str,
    pub at_ms: u64,
    pub attempt: u8,
    pub elapsed_ms: Option<u64>,
    pub transport_error: Option<&'static str>,
    pub http_status: Option<u16>,
    pub upnp_code: Option<u32>,
    pub disposition: &'static str,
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
    /// The latest archived session end as typed, classified facts, for the
    /// restart-surviving summary the cast session persists.
    pub(crate) fn last_end(&self) -> Option<EndFacts> {
        let state = self.lock();
        let end = state.previous_sessions.back()?;
        Some(EndFacts {
            stage: end.stage,
            end_mechanism: end.end_mechanism.map(vocabulary::mechanism_name),
            stages: end
                .stages
                .iter()
                .map(|s| StageFacts {
                    stage: s.stage,
                    at_ms: s.at_ms,
                    attempt: s.attempt,
                    elapsed_ms: s.elapsed_ms,
                    transport_error: s.transport_error,
                    http_status: s.http_status,
                    upnp_code: s.upnp_code,
                    disposition: s.disposition,
                })
                .collect(),
        })
    }
    pub(crate) fn last_end_mechanism(&self) -> Option<EndMechanism> {
        self.lock().previous_sessions.back()?.end_mechanism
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
    "cast_local_only",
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
    "cast_identity_changed",
    "cast_network",
    "cast_unavailable",
    "stale_player",
    "cancelled",
];

/// Exact vocabularies of the classified names a restart-surviving session-end
/// record may hold (`app_state::cast::session_ends`). Each list is built from
/// the typed enums the trace itself uses, so a name is accepted only if this
/// build could have produced it. A variant missing from a list degrades to
/// `unknown` or is dropped; arbitrary text is never accepted.
pub(crate) mod vocabulary {
    use super::{EndMechanism, SESSION_CODES};
    use crate::dlna::{
        ErrorCode, Stage,
        cast_http::{HttpStage, Reason},
        dlna_policy::{PolicyError, SoapAction},
        purek::{Phase, PureKErrorCode, qr::CastQrVendor},
    };

    const ACTIONS: [SoapAction; 13] = [
        SoapAction::GetProtocolInfo,
        SoapAction::SetDeviceAuthorization,
        SoapAction::Stop,
        SoapAction::SetAVTransportURI,
        SoapAction::Play,
        SoapAction::Pause,
        SoapAction::Seek,
        SoapAction::GetTransportInfo,
        SoapAction::GetMediaInfo,
        SoapAction::GetPositionInfo,
        SoapAction::SetNextAVTransportURI,
        SoapAction::GetVolume,
        SoapAction::SetVolume,
    ];
    const STAGES: [Stage; 11] = [
        Stage::Discovery,
        Stage::SearchBind,
        Stage::NotifyListen,
        Stage::MulticastJoin,
        Stage::SearchSend,
        Stage::Advertisement,
        Stage::Route,
        Stage::Reach,
        Stage::Description,
        Stage::StopUnconfirmed,
        Stage::DeliveryConfirmation,
    ];
    const HTTP_STAGES: [HttpStage; 9] = [
        HttpStage::Listener,
        HttpStage::Get,
        HttpStage::Head,
        HttpStage::PeerMismatch,
        HttpStage::FirstByte,
        HttpStage::BytesWritten,
        HttpStage::LiveJump,
        HttpStage::Rejected,
        HttpStage::Disconnect,
    ];
    const PHASES: [Phase; 8] = [
        Phase::Parse,
        Phase::Resolve,
        Phase::Route,
        Phase::Reach,
        Phase::DescriptionBefore,
        Phase::Register,
        Phase::Confirm,
        Phase::Revoke,
    ];
    /// Steps of older versions. A stored file may still name them, and a file
    /// with an unknown name is neither read nor replaced.
    const FORMER_PHASES: [&str; 2] = ["purek_announcement", "purek_health"];
    const ERRORS: [ErrorCode; 30] = [
        ErrorCode::Cancelled,
        ErrorCode::NoInterfaces,
        ErrorCode::DiscoveryUnavailable,
        ErrorCode::SocketBind,
        ErrorCode::MulticastJoin,
        ErrorCode::SearchSend,
        ErrorCode::RouteUnavailable,
        ErrorCode::HttpInitialization,
        ErrorCode::Connect,
        ErrorCode::Timeout,
        ErrorCode::Io,
        ErrorCode::HttpStatus,
        ErrorCode::ReceiverStalled,
        ErrorCode::InvalidUtf8,
        ErrorCode::Unavailable,
        ErrorCode::AuthorizationRequired,
        ErrorCode::Policy(PolicyError::InvalidUrl),
        ErrorCode::Policy(PolicyError::AddressNotAllowed),
        ErrorCode::Policy(PolicyError::ExternalControl),
        ErrorCode::Policy(PolicyError::InvalidXml),
        ErrorCode::Policy(PolicyError::TooLarge),
        ErrorCode::Policy(PolicyError::TooDeep),
        ErrorCode::Policy(PolicyError::NotRenderer),
        ErrorCode::Policy(PolicyError::MissingAvTransport),
        ErrorCode::Policy(PolicyError::InvalidService),
        ErrorCode::Policy(PolicyError::AdvertisementSourceMismatch),
        ErrorCode::Policy(PolicyError::RouteNotLocal),
        ErrorCode::Policy(PolicyError::InvalidSoap),
        ErrorCode::Policy(PolicyError::SoapFault(None)),
        ErrorCode::Policy(PolicyError::InvalidTime),
    ];
    const HTTP_REASONS: [Reason; 19] = [
        Reason::Cancelled,
        Reason::GenerationEnded,
        Reason::Replaced,
        Reason::Completed,
        Reason::PeerClosed,
        Reason::WriteStall,
        Reason::WriteError,
        Reason::ReadError,
        Reason::FileChanged,
        Reason::ProducerFailed,
        Reason::PublicPeer,
        Reason::NotFound,
        Reason::Method,
        Reason::MalformedRequest,
        Reason::IncompleteHeader,
        Reason::HeaderTimeout,
        Reason::HeaderTooLarge,
        Reason::HeaderPreempted,
        Reason::Range,
    ];
    const PUREK_ERRORS: [PureKErrorCode; 18] = [
        PureKErrorCode::InvalidQr,
        PureKErrorCode::ThirdPartyQr(CastQrVendor::Lebo),
        PureKErrorCode::ThirdPartyQr(CastQrVendor::Youzi),
        PureKErrorCode::ThirdPartyQr(CastQrVendor::Dangbei),
        PureKErrorCode::AddressConfirmationRequired,
        PureKErrorCode::AddressNotAllowed,
        PureKErrorCode::Resolve,
        PureKErrorCode::Route,
        PureKErrorCode::Unreachable,
        PureKErrorCode::Description,
        PureKErrorCode::MissingRegistrationService,
        PureKErrorCode::AuthorizationRequired,
        PureKErrorCode::AuthorizationRejected,
        PureKErrorCode::Http,
        PureKErrorCode::IdentityChanged,
        PureKErrorCode::RouteChanged,
        PureKErrorCode::Unavailable,
        PureKErrorCode::Cancelled,
    ];
    const MECHANISMS: [EndMechanism; 9] = [
        EndMechanism::HealthOffline,
        EndMechanism::HealthIdentityChanged,
        EndMechanism::TransportStopped,
        EndMechanism::ReceiverSilent,
        EndMechanism::HostEndpointClosed,
        EndMechanism::DeliveryStalled,
        EndMechanism::User,
        EndMechanism::Superseded,
        EndMechanism::SupersededByDiscovery,
    ];
    /// Stage codes (`stage_code`, `http_code`) and archive reasons.
    const OUTCOMES: [&str; 18] = [
        "stop_unconfirmed",
        "cast_cancelled",
        "cast_capability_unavailable",
        "cast_control_unreachable",
        "cast_control_fault",
        "cast_control_http",
        "cast_authorization_required",
        "cast_description_unreachable",
        "cast_description_invalid",
        "cast_route_unavailable",
        "cast_discovery_unavailable",
        "cast_request_rejected",
        "cast_media_pipeline_failed",
        "cast_interrupted",
        "cancelled",
        "reconnected",
        "superseded_by_discovery",
        "unknown",
    ];

    fn find(value: &str, mut names: impl Iterator<Item = &'static str>) -> Option<&'static str> {
        names.find(|name| *name == value)
    }

    /// A trace stage name (`Play`, `description`, `http.get`, `purek_route`, `session`).
    pub(crate) fn stage(value: &str) -> Option<&'static str> {
        find(
            value,
            STAGES
                .iter()
                .map(|s| s.as_str())
                .chain(ACTIONS.iter().map(|a| a.as_str()))
                .chain(HTTP_STAGES.iter().map(|s| s.as_str()))
                .chain(PHASES.iter().map(|p| p.as_str()))
                .chain(FORMER_PHASES)
                .chain(["session"]),
        )
    }

    /// A transport error classification (DLNA error code or cast HTTP reason).
    pub(crate) fn transport_error(value: &str) -> Option<&'static str> {
        find(
            value,
            ERRORS
                .iter()
                .map(|e| e.as_str())
                .chain(HTTP_REASONS.iter().map(|r| r.as_str())),
        )
    }

    pub(crate) fn disposition(value: &str) -> Option<&'static str> {
        find(value, ["applied", "ignored", "retrying"].into_iter())
    }

    /// The serialized name of an end mechanism (exhaustive: a new variant
    /// must be named here).
    pub(crate) fn mechanism_name(mechanism: EndMechanism) -> &'static str {
        match mechanism {
            EndMechanism::HealthOffline => "health_offline",
            EndMechanism::HealthIdentityChanged => "health_identity_changed",
            EndMechanism::TransportStopped => "transport_stopped",
            EndMechanism::ReceiverSilent => "receiver_silent",
            EndMechanism::HostEndpointClosed => "host_endpoint_closed",
            EndMechanism::DeliveryStalled => "delivery_stalled",
            EndMechanism::User => "user",
            EndMechanism::Superseded => "superseded",
            EndMechanism::SupersededByDiscovery => "superseded_by_discovery",
        }
    }

    pub(crate) fn end_mechanism(value: &str) -> Option<&'static str> {
        find(value, MECHANISMS.into_iter().map(mechanism_name))
    }

    /// Why a session ended: a classified trace outcome, a session-level code,
    /// or a transport error classification.
    pub(crate) fn reason(value: &str) -> Option<&'static str> {
        find(
            value,
            OUTCOMES
                .into_iter()
                .chain(SESSION_CODES.iter().copied())
                .chain(PUREK_ERRORS.iter().map(|e| e.as_str())),
        )
        .or_else(|| transport_error(value))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn names_match_their_serialized_forms() {
            for mechanism in MECHANISMS {
                let name = serde_json::to_value(mechanism).unwrap();
                assert_eq!(end_mechanism(name.as_str().unwrap()), name.as_str());
            }
            for name in [
                "Play",
                "description",
                "http.get",
                "purek_revoke",
                "purek_health",
                "purek_announcement",
                "session",
            ] {
                assert_eq!(stage(name), Some(name));
            }
            for name in [
                "sample_user",
                "action:Play",
                "Cookie:example",
                "fd00::1",
                "",
            ] {
                assert_eq!(stage(name), None, "{name}");
                assert_eq!(reason(name), None, "{name}");
            }
            assert_eq!(
                reason("cast_receiver_unreachable"),
                Some("cast_receiver_unreachable")
            );
            assert_eq!(reason("timeout"), Some("timeout"));
            assert_eq!(transport_error("peer_closed"), Some("peer_closed"));
        }
    }
}
