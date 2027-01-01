// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Host-only local media operations on an authorized descriptor slice.
//! Synchronous worker calls. The owner of the cache attempt decides when to
//! move a complete group into place. See media-libav/LOCAL_VIDEO.md.
mod native;
mod split;
mod staging;
#[cfg(all(
    test,
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
mod tests;

use super::{LibavMetadataProbe, StreamMetadata, StreamType};
use bilikara_rust::local_video::{
    self as policy, AudioAction, Container, Decision, Kind, Playback,
};
pub use split::{RejectedAudio, SplitFailure};
pub use staging::StagedTracks;
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalError {
    Unavailable,
    InvalidRequest,
    UnsupportedFormat,
    UnsupportedCodec,
    UnsupportedLayout,
    InvalidMedia,
    Read,
    Write,
    SizeLimit,
    Cancelled,
    BackendFailure,
}

impl std::fmt::Display for LocalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for LocalError {}

type Result<T> = std::result::Result<T, LocalError>;

/// Negotiated by bm_video_info_v1 and recorded with local library decisions.
pub(crate) const CAPABILITY_VERSION: u32 = 2;

pub(crate) type ReadAt<'a> = &'a mut dyn FnMut(&File, u64) -> Result<usize>;

/// An original whose descriptor may change between two reads. `read` gets the
/// one that is valid now and where the slice begins in it. Whoever implements
/// this guarantees that every descriptor shows the same, unchanged bytes.
pub(crate) trait OriginalReads: Sync {
    fn read(&self, read: ReadAt<'_>) -> Result<usize>;
}

#[derive(Clone, Copy)]
enum Origin<'a> {
    File(&'a File, u64),
    #[cfg_attr(not(feature = "native-host"), allow(dead_code))]
    Reads(&'a dyn OriginalReads),
}

/// The caller keeps the authorization and a stable, seekable, read-only file
/// alive. No cursor position or path is used to establish the slice bounds.
#[derive(Clone, Copy)]
pub struct LocalInput<'a> {
    origin: Origin<'a>,
    length: u64,
}

impl<'a> LocalInput<'a> {
    pub fn new(file: &'a File, offset: u64, length: u64) -> Result<Self> {
        let metadata = file.metadata().map_err(|_| LocalError::Read)?;
        if !metadata.is_file()
            || length == 0
            || offset
                .checked_add(length)
                .is_none_or(|end| end > metadata.len() || end > i64::MAX as u64)
        {
            return Err(LocalError::InvalidRequest);
        }
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: the borrowed file owns this descriptor for the call.
            let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
            if flags < 0 || flags & libc::O_ACCMODE != libc::O_RDONLY {
                return Err(LocalError::InvalidRequest);
            }
        }
        Ok(Self {
            origin: Origin::File(file, offset),
            length,
        })
    }

    /// Synchronous, on the thread owning this input. Never retained by C.
    #[cfg(feature = "native-host")]
    pub(crate) fn reads(original: &'a dyn OriginalReads, length: u64) -> Self {
        Self {
            origin: Origin::Reads(original),
            length,
        }
    }
}

/// Use a fresh instance per operation. Keep cumulative activity (including
/// re-reads and header rewrites) separate from progress through the original.
#[derive(Default)]
pub struct LocalProgress {
    bytes_read: AtomicU64,
    split_bytes_read: AtomicU64,
    staging_bytes_read: AtomicU64,
    bytes_written: AtomicU64,
    packets: AtomicU64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ProgressSnapshot {
    pub bytes_read: u64,
    /// Greatest distinct input coverage of any one split pass, excluding
    /// probes and timing measurement. A retry can read the same file again.
    pub split_bytes_read: u64,
    /// Includes the muxer's faststart and configuration checks. Separate
    /// cache validators use their own descriptors, outside these callbacks.
    pub staging_bytes_read: u64,
    pub bytes_written: u64,
    pub packets: u64,
}

impl LocalProgress {
    /// Sidecar reads use the same idle monitor as libav input callbacks.
    #[cfg(feature = "native-host")]
    pub(crate) fn record_input_read(&self, count: usize) {
        self.bytes_read.fetch_add(count as u64, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> ProgressSnapshot {
        ProgressSnapshot {
            bytes_read: self.bytes_read.load(Ordering::Relaxed),
            split_bytes_read: self.split_bytes_read.load(Ordering::Relaxed),
            staging_bytes_read: self.staging_bytes_read.load(Ordering::Relaxed),
            bytes_written: self.bytes_written.load(Ordering::Relaxed),
            packets: self.packets.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalTrack {
    pub stream: StreamMetadata,
    pub pixel_format: Option<String>,
    pub rotation_deg: i32,
    pub is_default: bool,
    pub attached_picture: bool,
    /// Untrusted display text. Never interpolate into paths or markup.
    pub title: Option<String>,
    pub language: Option<String>,
}

impl LocalTrack {
    fn facts(&self) -> policy::Track<'_> {
        policy::Track {
            index: self.stream.index,
            kind: match self.stream.media_type {
                StreamType::Video => Kind::Video,
                StreamType::Audio => Kind::Audio,
                _ => Kind::Other,
            },
            codec: self.stream.codec_name.as_deref().unwrap_or_default(),
            bit_depth: self.stream.raw_bit_depth,
            pixel_format: self.pixel_format.as_deref(),
            channel_count: self.stream.channel_count,
            is_default: self.is_default,
            attached_picture: self.attached_picture,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalVideo {
    pub container: Container,
    pub duration_us: Option<i64>,
    pub start_time_us: Option<i64>,
    pub tracks: Vec<LocalTrack>,
    pub decision: Decision,
}

impl LocalVideo {
    /// Of the video that would be prepared.
    pub fn picture(&self) -> Option<policy::Picture> {
        let index = self.decision.video?;
        let track = self.tracks.iter().find(|t| t.stream.index == index)?;
        policy::Picture::of(&track.facts())
    }
}

#[derive(Clone, Copy)]
pub struct SplitRequest<'a> {
    pub video: Option<u32>,
    /// Original stream indices. Request order is independent of file numbering.
    pub audio: &'a [u32],
    pub staging_parent: &'a Path,
    pub max_bytes: u64,
    pub flac_to_aac: bool,
}

impl<'a> SplitRequest<'a> {
    pub fn new(
        video: Option<u32>,
        audio: &'a [u32],
        staging_parent: &'a Path,
        max_bytes: u64,
    ) -> Self {
        Self {
            video,
            audio,
            staging_parent,
            max_bytes,
            flac_to_aac: false,
        }
    }
}

#[derive(Debug)]
pub struct StagedTrack {
    pub stream_index: u32,
    pub path: PathBuf,
    pub codec: String,
    /// Picture format from the reopened output, also used for cast admission.
    pub bit_depth: Option<u32>,
    pub pixel_format: Option<String>,
    /// From the reopened output. The input count is on LocalTrack.stream.
    pub channel_count: Option<u32>,
    /// The output always starts at zero. No player-side compensation.
    pub start_us: i64,
    /// Effective first source presentation, excluding declared preroll.
    pub source_start_us: i64,
    /// Measured from the first video packet of the finished file.
    pub first_frame_duration_us: Option<i64>,
    /// Longest MP4 sample, including interior holds and the last sample.
    pub max_frame_duration_us: Option<i64>,
    /// Persist the picture's eligibility with the cache group.
    pub cast_eligible: bool,
    pub cast_block_reason: Option<policy::CastBlockReason>,
    pub duration_us: i64,
    pub file_bytes: u64,
    pub packets: u64,
    pub payload_bytes: u64,
}

#[derive(Debug)]
pub struct Thumbnail {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub pts_us: i64,
    pub end_us: i64,
}

enum Action {
    Picture,
    Sound,
    EncodeAac,
}

struct Selection<'a> {
    index: u32,
    name: String,
    codec: &'a str,
    action: Action,
    start: native::Start,
    lead_us: i64,
}

impl LocalVideo {
    fn track(&self, index: u32) -> Result<policy::Track<'_>> {
        self.tracks
            .get(index as usize)
            .filter(|t| t.stream.index == index)
            .map(LocalTrack::facts)
            .ok_or(LocalError::InvalidRequest)
    }

    fn select(
        &self,
        request: &SplitRequest<'_>,
        starts: &[native::Start; super::wire::MAX_STREAMS],
        retry_aac: u32,
    ) -> Result<Vec<Selection<'_>>> {
        let audio = request
            .audio
            .iter()
            .map(|&index| {
                let track = self.track(index)?;
                let start = starts[index as usize];
                Ok(policy::AudioTiming {
                    source_start_us: start.source_start_us,
                    action: if retry_aac & (1 << index) != 0 {
                        AudioAction::EncodeAac
                    } else {
                        policy::audio_action(track.codec, track.channel_count, request.flac_to_aac)
                    },
                    frame_samples: start.silence_samples,
                    sample_rate: self.tracks[index as usize]
                        .stream
                        .sample_rate_hz
                        .unwrap_or(0),
                    skip_samples: start.skip_samples,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let video = request.video.map(|i| starts[i as usize].source_start_us);
        let alignment =
            policy::align_program(video, &audio).ok_or(LocalError::UnsupportedLayout)?;
        let lead = |start: native::Start| {
            policy::lead_us(start.source_start_us, alignment.origin_us)
                .ok_or(LocalError::UnsupportedLayout)
        };
        let mut selected = Vec::new();
        if let Some(index) = request.video {
            let track = self.track(index)?;
            if track.kind != Kind::Video || track.attached_picture {
                return Err(LocalError::InvalidRequest);
            }
            if matches!(policy::video_playback(&track), Playback::Unsupported(_)) {
                return Err(LocalError::UnsupportedCodec);
            }
            let start = starts[index as usize];
            selected.push(Selection {
                index,
                start,
                lead_us: lead(start)?,
                name: "video-p1.mp4".into(),
                codec: track.codec,
                action: Action::Picture,
            });
        }
        for (&index, action) in request.audio.iter().zip(alignment.audio) {
            if selected.iter().any(|item| item.index == index) {
                return Err(LocalError::InvalidRequest);
            }
            let number = self
                .decision
                .audio
                .iter()
                .find(|a| a.index == index)
                .ok_or(LocalError::InvalidRequest)?
                .number;
            let track = self.track(index)?;
            let codec = track.codec;
            let start = starts[index as usize];
            let lead_us = lead(start)?;
            let action = match action {
                AudioAction::Copy => Action::Sound,
                AudioAction::EncodeAac => Action::EncodeAac,
                AudioAction::Unavailable => return Err(LocalError::UnsupportedCodec),
            };
            selected.push(Selection {
                index,
                start,
                lead_us,
                name: format!("audio-p{number}.m4a"),
                codec,
                action,
            });
        }
        Ok(selected)
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(LocalError::Cancelled)
    } else {
        Ok(())
    }
}

impl LibavMetadataProbe {
    pub fn local_video_available(&self) -> bool {
        self.packet_scan_available() && native::Api::load(self).is_ok()
    }

    pub fn probe_local_video(
        &self,
        input: LocalInput<'_>,
        cancel: &AtomicBool,
        progress: &LocalProgress,
    ) -> Result<LocalVideo> {
        check_cancel(cancel)?;
        native::Api::load(self)?.probe(&native::Call::new(input, cancel, progress, 0))
    }

    pub fn split_local_video(
        &self,
        input: LocalInput<'_>,
        request: &SplitRequest<'_>,
        cancel: &AtomicBool,
        progress: &LocalProgress,
    ) -> Result<StagedTracks> {
        self.split_local_video_detailed(input, request, cancel, progress)
            .map_err(|failure| failure.error)
    }

    /// Includes per-track diagnostics even if no requested audio survives.
    pub fn split_local_video_detailed(
        &self,
        input: LocalInput<'_>,
        request: &SplitRequest<'_>,
        cancel: &AtomicBool,
        progress: &LocalProgress,
    ) -> std::result::Result<StagedTracks, SplitFailure> {
        self.split_matching_video(input, request, cancel, progress, None)?
            .ok_or_else(|| SplitFailure {
                error: LocalError::BackendFailure,
                rejected_audio: Vec::new(),
            })
    }

    /// With a prior probe, None means the input no longer matches that
    /// probe. No output has been created and no audio has been rejected.
    pub(crate) fn split_matching_video(
        &self,
        input: LocalInput<'_>,
        request: &SplitRequest<'_>,
        cancel: &AtomicBool,
        progress: &LocalProgress,
        expected: Option<&LocalVideo>,
    ) -> std::result::Result<Option<StagedTracks>, SplitFailure> {
        let mut rejected_audio = Vec::new();
        let result = split::run(
            self,
            input,
            request,
            cancel,
            progress,
            expected,
            &mut rejected_audio,
        );
        rejected_audio.sort_by_key(|r| request.audio.iter().position(|&i| i == r.stream_index));
        match result {
            Ok(None) => Ok(None),
            Ok(Some(mut group)) => {
                group.rejected_audio = rejected_audio;
                Ok(Some(group))
            }
            Err(error) => Err(SplitFailure {
                error,
                rejected_audio,
            }),
        }
    }

    pub fn local_video_thumbnail(
        &self,
        input: LocalInput<'_>,
        video: u32,
        cancel: &AtomicBool,
        progress: &LocalProgress,
    ) -> Result<Option<Thumbnail>> {
        check_cancel(cancel)?;
        let api = native::Api::load(self)?;
        let call = native::Call::new(input, cancel, progress, 0);
        let media = api.probe(&call)?;
        let track = media.track(video)?;
        if track.kind != Kind::Video || track.attached_picture {
            return Err(LocalError::InvalidRequest);
        }
        if matches!(policy::video_playback(&track), Playback::Unsupported(_)) {
            return Ok(None);
        }
        api.thumbnail(&call, video)
    }
}
