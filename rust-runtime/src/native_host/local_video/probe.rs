// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The media adapter receives a bounded, borrowed, read-only window. No path
//! or native error crosses this interface.
use super::{Reason, media};
use crate::experimental_libav::{
    LibavMetadataProbe,
    local_video::{CAPABILITY_VERSION, LocalError, LocalInput, LocalProgress},
};
use bilikara_rust::local_video::{Picture, Playback};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

/// Increment rules when the admission policy or its interpretation changes
/// without a corresponding change to the companion's negotiated schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProbeVersion {
    pub capability: u32,
    pub rules: u32,
}

const CURRENT: ProbeVersion = ProbeVersion {
    capability: CAPABILITY_VERSION,
    rules: 1,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ProbeResult {
    Checking,
    Available {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_tracks: Option<usize>,
        duration_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video: Option<u32>,
        /// Only a picture that some players cannot decode has a name here.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "picture")]
        picture: Option<Picture>,
    },
    Unsupported {
        reason: Reason,
        duration_ms: Option<u64>,
        video: Option<u32>,
    },
    Unavailable(Reason),
}

mod picture {
    use super::Picture;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        value: &Option<Picture>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.map(Picture::code).serialize(serializer)
    }

    // A name that is not known here costs the hint, not the index.
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Picture>, D::Error> {
        Ok(Option::<String>::deserialize(deserializer)?.and_then(|code| Picture::from_code(&code)))
    }
}

impl ProbeResult {
    pub(super) fn picture(self) -> Option<Picture> {
        match self {
            Self::Available { picture, .. } => picture,
            _ => None,
        }
    }

    /// Only a decision about the content can reject a known selection.
    /// Failures to reach or inspect it are reported by queue preparation.
    pub(super) fn unplayable(self) -> bool {
        use Reason::*;
        match self {
            Self::Checking | Self::Available { .. } => false,
            Self::Unsupported { .. } => true,
            Self::Unavailable(reason) => match reason {
                UnsupportedFormat | UnsupportedCodec | UnsupportedLayout | NoAudio | Unseekable
                | Damaged | Decoder => true,
                InvalidRequest
                | Forbidden
                | HostOnly
                | LanDisabled
                | LocalMissing
                | SourceChanged
                | Writing
                | Overlap
                | PossibleOriginal
                | TooManyFiles
                | Offline
                | ReadTimeout
                | PermissionLost
                | NotDownloaded
                | MissingComponent
                | ReadFailed
                | WriteFailed
                | SpaceUnknown
                | StorageRestartRequired
                | BackendFailure
                | NoSpace => false,
            },
        }
    }

    fn retry(self, component: bool) -> bool {
        match self {
            Self::Checking
            | Self::Unavailable(
                Reason::ReadFailed | Reason::ReadTimeout | Reason::BackendFailure,
            ) => true,
            Self::Unavailable(Reason::MissingComponent) => component,
            _ => false,
        }
    }

    pub(super) fn video(self) -> Option<u32> {
        match self {
            Self::Available { video, .. } | Self::Unsupported { video, .. } => video,
            _ => None,
        }
    }
}

// The loader and all calls stay on the same disposable reader thread.
pub(super) trait Probe {
    fn version(&self) -> ProbeVersion {
        CURRENT
    }

    fn probe(&self, file: &File, offset: u64, length: u64, cancel: &AtomicBool) -> ProbeResult;

    fn sidecar_read(&self, _count: usize) {}

    fn thumbnail(
        &self,
        _: &File,
        _: u64,
        _: u64,
        _: u32,
        _: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, Reason> {
        Ok(None)
    }

    /// A real adapter must automatically revisit rows saved by PendingProbe.
    fn retry(&self, result: ProbeResult) -> bool {
        result.retry(true)
    }
}

#[cfg(test)]
pub(super) struct PendingProbe;

#[cfg(test)]
impl Probe for PendingProbe {
    fn probe(&self, _: &File, _: u64, _: u64, _: &AtomicBool) -> ProbeResult {
        ProbeResult::Checking
    }

    fn retry(&self, _: ProbeResult) -> bool {
        false
    }
}

// The reader creates one counter per libav operation. The supervisor sees
// only the counters, never the descriptor, the library or any media bytes.
#[derive(Default, Clone)]
pub(super) struct Activity(Arc<Mutex<Arc<LocalProgress>>>);

impl Activity {
    pub(super) fn begin(&self) -> Arc<LocalProgress> {
        let current = Arc::<LocalProgress>::default();
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = current.clone();
        current
    }

    pub(super) fn current(&self) -> Arc<LocalProgress> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[cfg(test)]
pub(super) fn adapter() -> impl Probe {
    watched(Activity::default())
}

pub(super) fn watched(progress: Activity) -> impl Probe {
    Native(media::load(), progress)
}

struct Native(Option<LibavMetadataProbe>, Activity);

// Keep the original's descriptor and offset for each synchronous callback.
// In particular, loading the companion and decoding frames are outside
// Windows' thread-wide I/O cancellation.
struct ScanFile<'a>(&'a File, u64);

impl ScanFile<'_> {
    fn input(&self, length: u64) -> Result<LocalInput<'_>, LocalError> {
        #[cfg(windows)]
        {
            let _read = super::readers::source_io().map_err(|_| LocalError::Cancelled)?;
            // Validate the exact same slice before using the callback form.
            LocalInput::new(self.0, self.1, length)?;
            Ok(LocalInput::reads(self, length))
        }
        #[cfg(not(windows))]
        LocalInput::new(self.0, self.1, length)
    }
}

#[cfg(windows)]
impl crate::experimental_libav::local_video::OriginalReads for ScanFile<'_> {
    fn read(
        &self,
        read: crate::experimental_libav::local_video::ReadAt<'_>,
    ) -> Result<usize, LocalError> {
        let _read = super::readers::source_io().map_err(|_| LocalError::Cancelled)?;
        read(self.0, self.1)
    }
}

impl Probe for Native {
    fn sidecar_read(&self, count: usize) {
        self.1.current().record_input_read(count);
    }

    fn version(&self) -> ProbeVersion {
        if self.0.is_some() {
            CURRENT
        } else {
            ProbeVersion {
                capability: 0,
                ..CURRENT
            }
        }
    }

    fn retry(&self, result: ProbeResult) -> bool {
        result.retry(self.0.is_some())
    }

    fn probe(&self, file: &File, offset: u64, length: u64, cancel: &AtomicBool) -> ProbeResult {
        let Some(library) = &self.0 else {
            return ProbeResult::Unavailable(Reason::MissingComponent);
        };
        let inspected = ScanFile(file, offset)
            .input(length)
            .and_then(|input| library.probe_local_video(input, cancel, &self.1.begin()));
        let facts = match inspected {
            Ok(facts) => facts,
            Err(LocalError::Cancelled) => return ProbeResult::Checking,
            Err(error) => return ProbeResult::Unavailable(media::error(error)),
        };
        // Embedded track titles describe audio variants, never song labels.
        let duration_ms = facts
            .duration_us
            .and_then(|us| u64::try_from(us).ok())
            .map(|us| us / 1000)
            .filter(|ms| *ms > 0);
        let video = facts.decision.video;
        let picture = facts.picture();
        match facts.decision.playback {
            Playback::LocalOnly | Playback::LocalAndCast => ProbeResult::Available {
                audio_tracks: Some(
                    facts
                        .decision
                        .audio
                        .iter()
                        .filter(|track| {
                            track.action != bilikara_rust::local_video::AudioAction::Unavailable
                        })
                        .count(),
                ),
                duration_ms,
                video,
                picture,
            },
            Playback::Unsupported(cause) => ProbeResult::Unsupported {
                reason: media::unsupported(cause),
                duration_ms,
                video,
            },
        }
    }

    fn thumbnail(
        &self,
        file: &File,
        offset: u64,
        length: u64,
        video: u32,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, Reason> {
        let source = ScanFile(file, offset);
        let input = source.input(length).map_err(media::error)?;
        self.0
            .as_ref()
            .ok_or(Reason::MissingComponent)?
            .local_video_thumbnail(input, video, cancel, &self.1.begin())
            .map(|frame| frame.map(|image| image.jpeg))
            .map_err(media::error)
    }
}
