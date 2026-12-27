// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What the Host connects to: a scanned code or a typed DLNA description.
use super::{ApiError, authorization_error, t9};
use crate::dlna::dlna_policy::AddressScope;
use std::net::Ipv4Addr;
use t9::{PureKError, PureKErrorCode, RoomKind};
use url::{Host, Url};

const MAX_ADDRESS_CHARS: usize = 4096;

#[derive(Clone)]
pub(crate) struct Room {
    /// Shown to the Host. An unnamed device gets its own name on connection.
    pub name: String,
    pub description: Url,
    /// The scanned code. A typed address has none.
    pub authorization: Option<t9::Room>,
}

impl Room {
    #[cfg(test)]
    pub fn from_input(raw: &str) -> Result<Self, ApiError> {
        Self::from_input_at(raw, None)
    }

    /// A code or an address, whichever the text is.
    pub fn from_input_at(raw: &str, discovered: Option<&str>) -> Result<Self, ApiError> {
        if t9::qr::is_official_qr(raw) || t9::qr::cast_qr_vendor(raw).is_some() {
            Self::parse_at(raw, discovered)
        } else {
            Self::dlna(raw)
        }
    }

    /// The description address of an ordinary DLNA device. The Host reads it
    /// without any authorization, so only a plain private address is accepted.
    pub fn dlna(raw: &str) -> Result<Self, ApiError> {
        let url = (raw.chars().count() <= MAX_ADDRESS_CHARS && !raw.chars().any(char::is_control))
            .then(|| Url::parse(raw).ok())
            .flatten()
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && url.port() != Some(0)
                    && local_address(url).is_some()
            })
            .ok_or_else(|| {
                ApiError::new(
                    400,
                    "cast_description_invalid",
                    "请填写局域网 DLNA 设备的描述地址",
                )
            })?;
        Ok(Self {
            name: "DLNA 设备".into(),
            description: url,
            authorization: None,
        })
    }

    #[cfg(test)]
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        Self::parse_at(raw, None)
    }

    /// `discovered` completes a code at home that names no address.
    pub fn parse_at(raw: &str, discovered: Option<&str>) -> Result<Self, ApiError> {
        read(raw, discovered)
            .map(Self::from_authorization)
            .map_err(|error| authorization_error(&error))
    }

    pub fn from_authorization(room: t9::Room) -> Self {
        Self {
            name: room.name().to_owned(),
            description: room.description_url().clone(),
            authorization: Some(room),
        }
    }

    pub fn connection_type(&self) -> &'static str {
        if self.authorization.is_some() {
            "purek"
        } else {
            "dlna"
        }
    }

    pub fn room_kind(&self) -> Option<&'static str> {
        self.authorization.as_ref().map(|room| match room.kind() {
            RoomKind::Ktv => "ktv",
            RoomKind::Home => "home",
        })
    }

    /// The scanned link. It holds the token: only for the person who scanned.
    pub fn authorization_url(&self) -> Option<&str> {
        self.authorization.as_ref().map(t9::Room::authorization_url)
    }
}

fn read(raw: &str, discovered: Option<&str>) -> Result<t9::Room, PureKError> {
    let room = t9::Room::parse_with_discovery(raw, AddressScope::Lan, discovered);
    // Test receivers listen on this machine; production never accepts that.
    if cfg!(test)
        && room
            .as_ref()
            .is_err_and(|error| error.code == PureKErrorCode::AddressNotAllowed)
    {
        t9::Room::parse_with_discovery(raw, AddressScope::LoopbackOnly, discovered).or(room)
    } else {
        room
    }
}

/// A typed address names the device by a private IPv4 literal.
fn local_address(url: &Url) -> Option<Ipv4Addr> {
    match url.host()? {
        Host::Ipv4(address) if address.is_private() || cfg!(test) && address.is_loopback() => {
            Some(address)
        }
        _ => None,
    }
}
