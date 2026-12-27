// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

fn main() {
    if let Err(error) = bilikara_runtime::native_host::desktop::run(std::env::args().skip(1)) {
        eprintln!("Native desktop startup failed: {error}");
        std::process::exit(1);
    }
}
