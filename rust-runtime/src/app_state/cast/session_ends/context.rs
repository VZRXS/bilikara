// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Only classified facts can cross the post-redaction diagnostics boundary.
use super::super::Mode;
use crate::dlna::diagnostics::EndMechanism;
use serde::{Deserialize, Serialize};

pub(crate) const ACTION_WINDOW_MS: u16 = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConnectionPath {
    Unknown,
    Initial,
    ManualRecheck,
    Assisted,
    Active,
    AutoRetry,
    NetworkRetry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TransportAction {
    SeekAbsolute,
    SeekRelative,
    Play,
    Pause,
    Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VolumeAction {
    Volume,
    Mute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VolumePath {
    HostGain,
    Receiver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Pipeline {
    L0,
    L1,
    L2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Output {
    pub delivery: Mode,
    pub pipeline: Pipeline,
    pub paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Transport {
    pub kind: TransportAction,
    pub before_ms: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Volume {
    pub kind: VolumeAction,
    pub path: VolumePath,
    pub before_ms: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum LossReason {
    #[serde(rename = "cast_receiver_unreachable")]
    Unreachable,
    #[serde(rename = "cast_receiver_stalled")]
    Stalled,
    #[serde(rename = "cast_transport_stopped")]
    Stopped,
}

impl LossReason {
    pub(crate) fn classify(code: &str) -> Option<Self> {
        match code {
            "cast_receiver_unreachable" => Some(Self::Unreachable),
            "cast_receiver_stalled" => Some(Self::Stalled),
            "cast_transport_stopped" => Some(Self::Stopped),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FirstLoss {
    pub reason: LossReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_mechanism: Option<EndMechanism>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FailureContext {
    pub connection_path: ConnectionPath,
    pub reconnect_count: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_loss: Option<FirstLoss>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Output>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<Transport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<Volume>,
}

impl FailureContext {
    pub(super) fn valid(&self) -> bool {
        use ConnectionPath::*;
        let retry = matches!(self.connection_path, AutoRetry | NetworkRetry);
        retry == (self.reconnect_count > 0)
            && (!retry || self.first_loss.is_some())
            && (matches!(self.connection_path, Active)
                || retry
                || (self.first_loss.is_none()
                    && self.output.is_none()
                    && self.transport.is_none()
                    && self.volume.is_none()))
            && self.output.is_none_or(|o| {
                o.delivery != Mode::Auto && (o.pipeline != Pipeline::L2 || o.delivery == Mode::Live)
            })
            && self
                .transport
                .is_none_or(|t| t.before_ms <= ACTION_WINDOW_MS)
            && self.volume.is_none_or(|v| v.before_ms <= ACTION_WINDOW_MS)
    }
}
