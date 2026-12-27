// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A Pure K room or a Dolphinstar receiver at home: reads the code a person
//! scanned, registers this Host as the page behind the code does and withdraws
//! the registration again. Playback itself is ordinary DLNA.
//!
//! Tokens, addresses, names and codes stay inside `Room` and `Session`. Errors,
//! `Debug`, phases and facts carry categories only.

mod description;
mod facts;
pub mod qr;
mod session;

#[cfg(test)]
#[path = "../diagnostics/loopback_purek.rs"]
pub(crate) mod diagnostic_fixture;
#[cfg(test)]
pub(crate) mod sample_codes;
#[cfg(test)]
mod tests;

pub use facts::{
    AddressClass, Phase, PhaseFacts, PhaseResult, PureKOperation, QrFacts, ServiceKind,
    ServiceSummary, ServiceSummaryEntry,
};
pub use qr::{Room, RoomKind};
pub use session::{PureKClient, Session};

use super::*;

/// Hostname approval is explicit; it never authorizes public DNS results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddressApproval {
    #[default]
    LanLiteralOnly,
    ConfirmHostname,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PureKErrorCode {
    InvalidQr,
    ThirdPartyQr(qr::CastQrVendor),
    AddressConfirmationRequired,
    AddressNotAllowed,
    Resolve,
    Route,
    /// Nothing answers at the address.
    Unreachable,
    Description,
    MissingRegistrationService,
    AuthorizationRequired,
    AuthorizationRejected,
    Http,
    IdentityChanged,
    RouteChanged,
    Unavailable,
    Cancelled,
}

impl PureKErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidQr => "cast_purek_qr_invalid",
            Self::ThirdPartyQr(vendor) => vendor.error_code(),
            Self::AddressConfirmationRequired => "cast_purek_address_confirmation_required",
            Self::AddressNotAllowed => "cast_purek_address_not_allowed",
            Self::Resolve => "cast_purek_resolve",
            Self::Route => "cast_purek_route",
            Self::Unreachable => "cast_network",
            Self::Description => "cast_purek_description",
            Self::MissingRegistrationService => "cast_purek_registration_unavailable",
            Self::AuthorizationRequired => "cast_purek_authorization_required",
            Self::AuthorizationRejected => "cast_purek_authorization_rejected",
            Self::Http => "cast_purek_http",
            Self::IdentityChanged => "cast_purek_identity_changed",
            Self::RouteChanged => "cast_purek_route_changed",
            Self::Unavailable => "cast_purek_unavailable",
            Self::Cancelled => "cast_purek_cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PureKError {
    pub code: PureKErrorCode,
    pub cause: DlnaError,
}

impl PureKError {
    /// A cancelled request is a cancelled step, whatever the step was.
    fn new(code: PureKErrorCode, cause: impl Into<DlnaError>) -> Self {
        let cause = cause.into();
        Self {
            code: if cause.is_cancelled() {
                PureKErrorCode::Cancelled
            } else {
                code
            },
            cause,
        }
    }

    fn cancelled() -> Self {
        Self::new(
            PureKErrorCode::Cancelled,
            DlnaError::new(ErrorCode::Cancelled),
        )
    }
}
