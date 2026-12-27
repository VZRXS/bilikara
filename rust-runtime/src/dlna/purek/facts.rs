// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a report may know about a room: categories, counts and comparisons.

use super::*;

/// Names in reports. Keep them; older versions read them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Parse,
    Resolve,
    Route,
    Reach,
    DescriptionBefore,
    Register,
    Confirm,
    Revoke,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Parse => "purek_parse",
            Self::Resolve => "purek_resolve",
            Self::Route => "purek_route",
            Self::Reach => "purek_reach",
            Self::DescriptionBefore => "purek_description_before",
            Self::Register => "purek_register",
            Self::Confirm => "purek_confirm",
            Self::Revoke => "purek_revoke",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressClass {
    Private,
    Shared,
    LinkLocal,
    Hostname,
    LoopbackOnly,
}

impl AddressClass {
    /// Only for an address that the network policy allows.
    pub(super) fn of(address: Ipv4Addr) -> Self {
        if address.is_loopback() {
            Self::LoopbackOnly
        } else if address.is_link_local() {
            Self::LinkLocal
        } else if address.is_private() {
            Self::Private
        } else {
            Self::Shared
        }
    }
}

/// Only these facts may enter a diagnostic record. Room values are ephemeral.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrFacts {
    pub place_present: bool,
    pub bill_present: bool,
    pub token_present: bool,
    pub token_bytes: usize,
    pub name_present: bool,
    pub appid_present: bool,
    pub address_class: AddressClass,
    pub requires_address_confirmation: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    AvTransport,
    ConnectionManager,
    RenderingControl,
    /// The type is receiver text, so only its salted digest is kept.
    Other {
        salted_digest: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceSummaryEntry {
    pub kind: ServiceKind,
    /// 0 when the type names no version.
    pub version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceSummary {
    pub entries: Vec<ServiceSummaryEntry>,
    pub advertised: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhaseFacts {
    pub qr: Option<QrFacts>,
    pub address_class: Option<AddressClass>,
    pub local_address_class: Option<AddressClass>,
    pub same_subnet_24: Option<bool>,
    pub services: Option<ServiceSummary>,
    /// Compared with the description before the registration, or, when there
    /// is none, with the `Uuid` of the registration's answer.
    pub udn_same: Option<bool>,
    pub registration_endpoint_changed: Option<bool>,
    pub services_changed_after_auth: Option<bool>,
    pub route_changed: Option<bool>,
    /// The receiver answered 200, but not with the answer known for the call.
    pub unconfirmed_response: bool,
    pub(crate) description: Option<Box<crate::dlna::DescriptionFacts>>,
    /// When the step ended: a whole operation is recorded at once afterwards.
    pub(crate) observed_at: Option<Instant>,
}

/// Versioned, bounded and safe to forward to a report. No raw wire text.
#[derive(Clone, Debug)]
pub struct PhaseResult {
    pub schema_version: u8,
    pub phase: Phase,
    pub stage: StageResult,
    pub error_code: Option<PureKErrorCode>,
    pub facts: PhaseFacts,
}

#[derive(Debug)]
pub struct PureKOperation<T> {
    pub result: Result<T, PureKError>,
    pub stages: Vec<PhaseResult>,
}
