// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

fn main() {
    std::process::exit(bilikara_runtime::catalog_maintenance::cli(
        std::env::args().skip(1),
    ));
}
