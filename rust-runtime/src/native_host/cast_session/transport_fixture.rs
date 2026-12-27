// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Test-only adapter to T2's existing loopback transport policy.
use super::*;
pub(crate) fn control(renderer: Renderer) -> Result<control::ControlClient, DlnaError> {
    control::ControlClient::with_policy(
        renderer,
        &[Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        HTTP_TIMEOUT,
    )
}

pub(crate) fn renderer(location: &str, description: &str) -> Renderer {
    Renderer {
        description: dlna_policy::read_description(
            description,
            location,
            "",
            "",
            AddressScope::LoopbackOnly,
        )
        .unwrap(),
        local_address: Ipv4Addr::LOCALHOST,
        context: DeviceContext::new(
            DiscoverySource::Manual,
            location,
            "uuid:cast-fixture",
            "fixture",
        ),
    }
}
