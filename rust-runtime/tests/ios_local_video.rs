// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Compile the production Files protocol, grant lifetimes and lifecycle on
//! non-Apple builders too. No UIKit, real picker URLs or user media here.
#![cfg(feature = "native-host")]

#[path = "../../src-tauri/src/ios_local_video/activity.rs"]
mod activity;
#[path = "../../src-tauri/src/ios_local_video/files.rs"]
mod files;
#[path = "../../src-tauri/src/ios_local_video/policy.rs"]
mod policy;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[path = "../../src-tauri/src/ios_local_video/unix.rs"]
mod unix;

#[path = "ios_local_video/grants.rs"]
mod grants;
#[path = "ios_local_video/protocol.rs"]
mod protocol;
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[path = "ios_local_video/walk.rs"]
mod walk;

use std::path::PathBuf;

struct Temporary(PathBuf);

impl Temporary {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "bilikara-files-{}-{:016x}",
            std::process::id(),
            getrandom::u64().unwrap()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
