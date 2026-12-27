// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared native local-input admission. The player can only open the
//! two inputs for AppState's exact local claim; caches remain pinned until drop.
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub playback_generation: u64,
    pub item_id: String,
    pub item_incarnation_id: String,
    pub selected_audio_variant_id: String,
    pub artifact_set_id: String,
}

#[cfg(any(target_os = "android", target_os = "ios"))]
mod android {
    use super::{PinnedInputs, Program};
    use crate::experimental_libav::{local_pcm::LocalPcm, open_input};
    use std::{
        fs::File,
        path::{Path, PathBuf},
        sync::OnceLock,
    };

    static CACHE: OnceLock<PathBuf> = OnceLock::new();

    // Shared cached-input and PCM admission for Android and iOS. Only the
    // trusted companion location differs; Rust AppState remains authoritative.
    fn local_companion() -> Option<&'static Path> {
        #[cfg(target_os = "ios")]
        {
            super::super::ios_cast_media::companion().ok()
        }
        #[cfg(target_os = "android")]
        {
            crate::media_routing::local_playback_companion()
        }
    }

    pub(crate) fn configure(cache: &Path) {
        let _ = CACHE.set(cache.to_owned());
    }

    pub fn available() -> bool {
        CACHE.get().is_some() && local_companion().is_some_and(LocalPcm::available)
    }

    pub struct LocalProgram {
        pcm: LocalPcm,
        lease: PinnedInputs,
    }

    impl LocalProgram {
        pub fn open(client: String, identity: Program) -> Option<(Self, File)> {
            let companion = local_companion()?;
            let lease = PinnedInputs::open(CACHE.get()?, client, identity)?;
            let video = open_input(&lease.video).ok()?;
            let pcm = LocalPcm::open(companion, open_input(&lease.audio).ok()?)?;
            Some((Self { pcm, lease }, video))
        }

        pub fn valid(&self) -> bool {
            self.lease.valid()
        }

        pub fn audio_end_frames(&self) -> i64 {
            self.pcm.end_frames()
        }

        pub fn read(&mut self, start: i64, key: f32, output: &mut [f32]) -> bool {
            self.pcm.read(start, key, output)
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) use android::configure;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use android::{LocalProgram, available};

#[cfg(any(
    target_os = "android",
    target_os = "ios",
    target_os = "macos",
    target_os = "windows"
))]
pub(super) struct PinnedInputs {
    client: String,
    identity: Program,
    pub(super) video: std::path::PathBuf,
    pub(super) audio: std::path::PathBuf,
    _pins: Pins,
}

#[cfg(any(
    target_os = "android",
    target_os = "ios",
    target_os = "macos",
    target_os = "windows"
))]
#[derive(Default)]
struct Pins(Vec<String>);
#[cfg(any(
    target_os = "android",
    target_os = "ios",
    target_os = "macos",
    target_os = "windows"
))]
impl Drop for Pins {
    fn drop(&mut self) {
        let _ = crate::app_state::native_session::with_app(|app| {
            for handle in &self.0 {
                app.native_unpin_media(handle);
            }
            Ok(())
        });
    }
}

#[cfg(any(
    target_os = "android",
    target_os = "ios",
    target_os = "macos",
    target_os = "windows"
))]
impl PinnedInputs {
    pub(super) fn open(cache: &std::path::Path, client: String, identity: Program) -> Option<Self> {
        use super::{ApiError, files::safe_relative};
        use crate::app_state::native_session::with_app;
        let root = cache.canonicalize().ok()?;
        // Partial pin admission is released outside the AppState lock.
        let mut pins = Pins::default();
        let (video, audio) = with_app(|app| {
            let (video, audio) = app
                .android_local_input(&client, identity.playback_generation, &identity)
                .map(|(v, a)| (v.to_owned(), a.to_owned()))
                .ok_or_else(|| ApiError::new(409, "stale_program", "Playback changed"))?;
            pins.0.push(app.native_pin_media(&video)?);
            pins.0.push(app.native_pin_media(&audio)?);
            Ok((video, audio))
        })
        .ok()?;
        let path = |route: &str| {
            let relative = safe_relative(route.strip_prefix("/media/")?)?;
            let path = root.join(relative).canonicalize().ok()?;
            (path.starts_with(&root) && path.is_file()).then_some(path)
        };
        Some(Self {
            client,
            identity,
            video: path(&video)?,
            audio: path(&audio)?,
            _pins: pins,
        })
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(super) fn matches(&self, client: &str, identity: &Program) -> bool {
        self.client == client && &self.identity == identity
    }

    pub(super) fn valid(&self) -> bool {
        crate::app_state::native_session::with_app(|app| {
            Ok(app
                .android_local_input(
                    &self.client,
                    self.identity.playback_generation,
                    &self.identity,
                )
                .is_some())
        })
        .unwrap_or(false)
    }
}
