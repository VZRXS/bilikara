// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Which addresses may be talked to, and from which of our own.

use super::{LocalSourceKind, PolicyError};
use std::net::Ipv4Addr;
use url::Url;

/// The networks a receiver may live in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressScope {
    Lan,
    /// For tests, whose receivers run on this machine.
    LoopbackOnly,
}

impl AddressScope {
    pub fn admits(self, address: Ipv4Addr) -> bool {
        match self {
            Self::Lan => address.is_private() || address.is_link_local() || is_shared(address),
            Self::LoopbackOnly => address.is_loopback(),
        }
    }
}

/// RFC 6598 7. Carriers and some routers hand this range out like a private
/// one; the standard library has no stable test for it.
pub(super) fn is_shared(address: Ipv4Addr) -> bool {
    const NETWORK: Ipv4Addr = Ipv4Addr::new(100, 64, 0, 0);
    const MASK: Ipv4Addr = Ipv4Addr::new(255, 192, 0, 0);
    address & MASK == NETWORK
}

/// The normalized form of a plain HTTP address in the local network.
pub fn local_url(text: &str, scope: AddressScope) -> Result<(Url, Ipv4Addr), PolicyError> {
    checked_url(text, &["http"], scope)
}

/// Like [`local_url`], for places where a receiver may also offer HTTPS.
pub fn local_web_url(text: &str, scope: AddressScope) -> Result<(Url, Ipv4Addr), PolicyError> {
    checked_url(text, &["http", "https"], scope)
}

fn checked_url(
    text: &str,
    schemes: &[&str],
    scope: AddressScope,
) -> Result<(Url, Ipv4Addr), PolicyError> {
    let text = text.trim();
    // The parser removes line breaks and tabs, and also takes "http:host" and
    // "http:///host". None of these is a URL with an authority.
    if text.contains(char::is_control) {
        return Err(PolicyError::InvalidUrl);
    }
    let authority = text
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '\\', '?', '#']).next())
        .filter(|authority| !authority.is_empty() && !authority.contains('@'))
        .ok_or(PolicyError::InvalidUrl)?;
    let url = Url::parse(text).map_err(|_| PolicyError::InvalidUrl)?;
    if !schemes.contains(&url.scheme()) || url.fragment().is_some() || url.port() == Some(0) {
        return Err(PolicyError::InvalidUrl);
    }
    // The parser also reads "192.168.257" or "0xc0a80101" as an address. In
    // RFC 3986 these are names, so the written host decides.
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(host, _)| host);
    let address = host
        .parse::<Ipv4Addr>()
        .ok()
        .filter(|address| scope.admits(*address))
        .ok_or(PolicyError::AddressNotAllowed)?;
    Ok((url, address))
}

/// `source`, if it really is an interface of this machine and in scope.
pub fn own_address(
    source: Ipv4Addr,
    interfaces: &[Ipv4Addr],
    scope: AddressScope,
) -> Result<Ipv4Addr, PolicyError> {
    if interfaces.contains(&source) && scope.admits(source) {
        Ok(source)
    } else {
        Err(PolicyError::RouteNotLocal)
    }
}

/// The interface that talks to a receiver, and how it was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalSource {
    pub address: Ipv4Addr,
    pub kind: LocalSourceKind,
}

/// The system's route comes first. With a VPN it may name an address that is
/// none of our LAN interfaces; then what the receiver itself showed decides.
pub fn pick_source(
    target: Ipv4Addr,
    routed: Option<Ipv4Addr>,
    reply_on: Option<Ipv4Addr>,
    interfaces: &[Ipv4Addr],
    scope: AddressScope,
) -> Result<LocalSource, PolicyError> {
    if !scope.admits(target) {
        return Err(PolicyError::AddressNotAllowed);
    }
    // The masks are not known here. /24 is what home routers hand out.
    let network = |address: Ipv4Addr| u32::from(address) >> 8;
    let neighbour = interfaces
        .iter()
        .copied()
        .find(|own| network(*own) == network(target));
    [
        (routed, LocalSourceKind::Route),
        (reply_on, LocalSourceKind::ReplyInterface),
        (neighbour, LocalSourceKind::SameSubnet),
    ]
    .into_iter()
    .find_map(|(candidate, kind)| {
        let address = own_address(candidate?, interfaces, scope).ok()?;
        Some(LocalSource { address, kind })
    })
    .ok_or(PolicyError::RouteNotLocal)
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;
