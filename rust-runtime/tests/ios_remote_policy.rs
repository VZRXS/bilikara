// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Exercise the actual pure shell policy without UIKit/Tauri on every host.
#[path = "../../src-tauri/src/ios_remote_policy.rs"]
mod policy;

// This integration target is a separate crate: keep the actual Runtime public
// API in the dependency graph. A policy-only/stubbed UIKit harness cannot detect
// an inaccessible Runtime collector, which prevents the real iOS shell building.
#[cfg(feature = "native-host")]
const _: fn() -> Vec<std::net::IpAddr> = bilikara_runtime::local_transport_addresses;
