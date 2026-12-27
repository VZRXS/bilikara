// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Share the actual Host fixture while keeping its feature-specific executable
// separate from ordinary builds running in another Node test worker.
#[path = "native_host_alpha.rs"]
mod host_fixture;

fn main() {
    host_fixture::main();
}
