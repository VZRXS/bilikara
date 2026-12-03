//! The player can only open the two inputs for AppState's exact local claim.
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Program {
    pub playback_generation: u64,
    pub item_id: String,
    pub item_incarnation_id: String,
    pub selected_audio_variant_id: String,
    pub artifact_set_id: String,
}

#[cfg(target_os = "android")]
mod android {
    use super::Program;
    use crate::{
        app_state::native_session::with_app,
        experimental_libav::{local_pcm::LocalPcm, open_input},
        native_host::{ApiError, files::safe_relative},
    };
    use std::{
        fs::File,
        path::{Path, PathBuf},
        sync::OnceLock,
    };

    static CACHE: OnceLock<PathBuf> = OnceLock::new();

    pub(crate) fn configure(cache: &Path) {
        let _ = CACHE.set(cache.to_owned());
    }

    pub fn available() -> bool {
        CACHE.get().is_some()
            && crate::media_routing::local_playback_companion().is_some_and(LocalPcm::available)
    }

    pub struct LocalProgram {
        client: String,
        identity: Program,
        pcm: LocalPcm,
        _lease: Pins,
    }

    #[derive(Default)]
    struct Pins(Vec<String>);
    impl Drop for Pins {
        fn drop(&mut self) {
            let _ = with_app(|app| {
                for handle in &self.0 {
                    app.native_unpin_media(handle);
                }
                Ok(())
            });
        }
    }

    impl LocalProgram {
        pub fn open(client: String, identity: Program) -> Option<(Self, File)> {
            let companion = crate::media_routing::local_playback_companion()?;
            let root = CACHE.get()?.canonicalize().ok()?;
            // The outer guard also drops a partial admission outside the state lock.
            let mut pins = Pins::default();
            let (video, audio) = with_app(|app| {
                let (video, audio) = app
                    .android_local_input(&client, identity.playback_generation, &identity)
                    .map(|(video, audio)| (video.to_owned(), audio.to_owned()))
                    .ok_or_else(|| ApiError::new(409, "stale_program", "Playback changed"))?;
                pins.0.push(app.native_pin_media(&video)?);
                pins.0.push(app.native_pin_media(&audio)?);
                Ok((video, audio))
            })
            .ok()?;
            let open = |route: &str| {
                let relative = safe_relative(route.strip_prefix("/media/")?)?;
                let path = root.join(relative).canonicalize().ok()?;
                path.starts_with(&root)
                    .then(|| open_input(&path).ok())
                    .flatten()
            };
            let video = open(&video)?;
            let pcm = LocalPcm::open(companion, open(&audio)?)?;
            Some((
                Self {
                    client,
                    identity,
                    pcm,
                    _lease: pins,
                },
                video,
            ))
        }

        pub fn valid(&self) -> bool {
            with_app(|app| {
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

        pub fn audio_end_frames(&self) -> i64 {
            self.pcm.end_frames()
        }

        pub fn read(&mut self, start: i64, key: f32, output: &mut [f32]) -> bool {
            self.pcm.read(start, key, output)
        }
    }
}

#[cfg(target_os = "android")]
pub(crate) use android::configure;
#[cfg(target_os = "android")]
pub use android::{LocalProgram, available};
