// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Test-only client for receivers on this machine, isolated from production.
use super::*;

pub(crate) fn client() -> PureKClient {
    PureKClient {
        policy: AddressScope::LoopbackOnly,
        interfaces: Some(vec![Ipv4Addr::LOCALHOST]),
        timeout: Duration::from_secs(2),
        reach: None,
        route: |_| Ok(Ipv4Addr::LOCALHOST),
        resolve: |_, _| Err(std::io::ErrorKind::NotFound.into()),
    }
}

pub(crate) async fn connect(qr: &str) -> PureKOperation<Session> {
    client()
        .connect(
            qr,
            AddressApproval::LanLiteralOnly,
            &CancellationToken::new(),
        )
        .await
}

pub(crate) fn parse(qr: &str) -> Result<Room, PureKError> {
    Room::parse_with_discovery(qr, AddressScope::LoopbackOnly, None)
}
