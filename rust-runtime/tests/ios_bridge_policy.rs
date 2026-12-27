// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Compile the actual pure shell policy on Linux without linking UIKit/Tauri.
// Operational entry points are exercised on Apple CI and browser bridge tests.
#[expect(
    dead_code,
    reason = "The portable facade tests policy; UIKit consumes the remaining entry points"
)]
#[path = "../../src-tauri/src/ios_bridge_policy.rs"]
mod policy;
