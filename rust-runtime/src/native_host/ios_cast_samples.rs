// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Read-only sample B resources in the installed iOS app. The shared self-test
//! loader still owns the bounded read and SHA-256 validation. A lease never
//! copies or deletes signed bundle resources.
use crate::cast_samples::SamplePlatform;
use crate::dlna::diagnostics::SkipReason;
use std::path::{Path, PathBuf};

struct BundleSamples {
    root: PathBuf,
}

impl BundleSamples {
    fn new(bundle: &Path) -> Result<Self, SkipReason> {
        if !bundle.is_absolute() || bundle.extension().and_then(|v| v.to_str()) != Some("app") {
            return Err(SkipReason::SampleUnavailable);
        }
        let bundle = bundle
            .canonicalize()
            .map_err(|_| SkipReason::SampleUnavailable)?;
        if !bundle.is_dir() {
            return Err(SkipReason::SampleUnavailable);
        }
        Ok(Self {
            root: bundle.join("cast-samples"),
        })
    }
}

impl SamplePlatform for BundleSamples {
    fn root(&self) -> PathBuf {
        self.root.clone()
    }

    fn prepare(&self) -> Result<(), SkipReason> {
        let file = self.root.join("sample-b.ts");
        let resolved = file
            .canonicalize()
            .map_err(|_| SkipReason::SampleUnavailable)?;
        if resolved != file || !resolved.is_file() {
            return Err(SkipReason::SampleUnavailable);
        }
        Ok(())
    }

    fn cleanup(&self) {
        // The installed app owns this immutable resource, not the self-test.
    }
}

#[cfg(target_os = "ios")]
pub fn configure_ios_cast_samples(bundle: &Path) {
    if let Ok(platform) = BundleSamples::new(bundle) {
        crate::cast_samples::configure(std::sync::Arc::new(platform));
    }
}

#[cfg(all(test, unix))]
#[test]
fn packaged_samples_are_read_only_and_cannot_escape_the_bundle() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "bilikara-ios-samples-{}-{unique}",
        std::process::id()
    ));
    let bundle = directory.join("bilikara.app");
    std::fs::create_dir_all(&bundle).unwrap();
    assert!(BundleSamples::new(Path::new("relative.app")).is_err());
    assert!(BundleSamples::new(&directory).is_err());
    let platform = BundleSamples::new(&bundle).unwrap();
    assert_eq!(platform.prepare(), Err(SkipReason::SampleUnavailable));
    std::fs::create_dir_all(platform.root()).unwrap();
    let sample = platform.root().join("sample-b.ts");
    // This fixture tests ownership/path policy, not the shared media hash gate.
    std::fs::write(&sample, b"preserve bundled resource").unwrap();
    platform.prepare().unwrap();
    platform.cleanup();
    platform.cleanup();
    assert_eq!(
        std::fs::read(&sample).unwrap(),
        b"preserve bundled resource"
    );
    std::fs::remove_file(&sample).unwrap();
    let foreign = directory.join("foreign.ts");
    std::fs::write(&foreign, b"outside").unwrap();
    std::os::unix::fs::symlink(&foreign, &sample).unwrap();
    assert_eq!(platform.prepare(), Err(SkipReason::SampleUnavailable));
    platform.cleanup();
    assert_eq!(std::fs::read(&foreign).unwrap(), b"outside");
    std::fs::remove_dir_all(directory).unwrap();
}
