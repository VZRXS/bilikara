// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A single plan binds the probe to the complete set of finished files.
//! Never feed the output through the network downloader's codec policy.
use super::*;
use crate::{
    app_state::local_source::track_id,
    experimental_libav::local_video::{
        LocalError, LocalVideo, RejectedAudio, StagedTrack, StagedTracks,
    },
    media_backend::{aac_decoder_specific_config, validate_aac_decoder_specific_config},
};
use bilikara_rust::{
    AudioBindingRequest, AudioBindingResult, AudioPageDescriptor, DefaultAudioTrack,
    decide_audio_binding,
    local_cache::Budget,
    local_library::{display_text, valid_label},
    local_video::{AudioAction, CastBlockReason, Playback, cast_block_reason},
};

#[derive(Debug)]
pub(crate) struct LocalArtifact {
    pub(crate) video: Track,
    pub(crate) audio: Vec<Track>,
    pub(crate) cast_eligible: bool,
    pub(crate) cast_block_reason: Option<CastBlockReason>,
    pub(crate) revision: Revision,
}

#[derive(Debug)]
pub(crate) struct Track {
    pub(crate) stream_index: u32,
    pub(crate) page: u32,
    pub(crate) codec: String,
    pub(crate) bit_depth: Option<u32>,
    pub(crate) pixel_format: Option<String>,
    pub(crate) channel_count: Option<u32>,
    pub(crate) start_us: i64,
    pub(crate) source_start_us: i64,
    pub(crate) first_frame_duration_us: Option<i64>,
    pub(crate) max_frame_duration_us: Option<i64>,
    pub(crate) duration_us: i64,
    pub(crate) file_bytes: u64,
    pub(crate) packets: u64,
    pub(crate) payload_bytes: u64,
}

struct Expected {
    index: u32,
    page: u32,
    codec: String,
    audio: Option<AudioAction>,
    default: bool,
    label: String,
}

impl Expected {
    fn key(&self) -> String {
        if self.audio.is_some() {
            format!("audio-p{}", self.page)
        } else {
            "video-p1".into()
        }
    }

    fn name(&self) -> String {
        if self.audio.is_some() {
            format!("{}.m4a", self.key())
        } else {
            "video-p1.mp4".into()
        }
    }

    fn check(&self, output: &StagedTrack) -> Result<Track, Reason> {
        let codec_ok = match self.audio {
            None => output.codec == self.codec && output.channel_count.is_none(),
            Some(action) => {
                matches!(output.channel_count, Some(1 | 2))
                    && output.first_frame_duration_us.is_none()
                    && output.max_frame_duration_us.is_none()
                    && (output.codec == "aac"
                        || action == AudioAction::Copy
                            && self.codec == "flac"
                            && output.codec == "flac")
            }
        };
        let file = fs::symlink_metadata(&output.path).map_err(|_| Reason::ReadFailed)?;
        if !codec_ok
            || output.stream_index != self.index
            || output.start_us != 0
            || output.duration_us <= 0
            || output.packets == 0
            || output.payload_bytes == 0
            || output.file_bytes < output.payload_bytes
            || file.len() != output.file_bytes
            || !file.is_file()
            || output.path.file_name().and_then(|n| n.to_str()) != Some(&self.name())
        {
            return Err(Reason::Damaged);
        }
        if output.codec == "aac" {
            let config = aac_decoder_specific_config(&output.path)
                .map_err(|_| Reason::Damaged)?
                .ok_or(Reason::Damaged)?;
            validate_aac_decoder_specific_config(&config).map_err(|_| Reason::Damaged)?;
        }
        Ok(Track {
            stream_index: output.stream_index,
            page: self.page,
            codec: output.codec.clone(),
            bit_depth: output.bit_depth,
            pixel_format: output.pixel_format.clone(),
            channel_count: output.channel_count,
            start_us: output.start_us,
            source_start_us: output.source_start_us,
            first_frame_duration_us: output.first_frame_duration_us,
            max_frame_duration_us: output.max_frame_duration_us,
            duration_us: output.duration_us,
            file_bytes: output.file_bytes,
            packets: output.packets,
            payload_bytes: output.payload_bytes,
        })
    }
}

pub(super) struct Plan {
    video: Expected,
    audio: Vec<Expected>,
    pub(super) budget: Budget,
}

fn label(name: Option<&str>) -> String {
    let name = display_text(name.unwrap_or("").trim());
    if name.is_empty() || name.len() > 256 || !valid_label(&name) {
        String::new()
    } else {
        name.into_owned()
    }
}

impl Plan {
    pub(super) fn new(source: &LocalVideo, length: u64) -> Result<Self, Reason> {
        if let Playback::Unsupported(reason) = source.decision.playback {
            return Err(media::unsupported(reason));
        }
        let video_index = source.decision.video.ok_or(Reason::UnsupportedFormat)?;
        let mut first = source.start_time_us;
        let mut last = None;
        let mut seen = HashSet::new();
        let mut stream = |index| {
            let track = source
                .tracks
                .iter()
                .find(|s| s.stream.index == index)
                .ok_or(Reason::Damaged)?;
            if !seen.insert(index) {
                return Err(Reason::Damaged);
            }
            if let Some(start) = track.stream.start_time_us {
                first = Some(first.unwrap_or(start).min(start));
                if let Some(duration) = track.stream.duration_us {
                    let end = start.checked_add(duration).ok_or(Reason::SpaceUnknown)?;
                    last = Some(last.unwrap_or(end).max(end));
                }
            }
            Ok(track)
        };
        let picture = stream(video_index)?;
        let video = Expected {
            index: video_index,
            page: 1,
            codec: picture
                .stream
                .codec_name
                .clone()
                .ok_or(Reason::UnsupportedCodec)?,
            audio: None,
            default: false,
            label: String::new(),
        };
        let mut audio = Vec::new();
        let mut previous = 0;
        for sound in &source.decision.audio {
            if sound.number <= previous {
                return Err(Reason::Damaged);
            }
            previous = sound.number;
            if sound.action == AudioAction::Unavailable {
                continue;
            }
            let track = stream(sound.index)?;
            audio.push(Expected {
                index: sound.index,
                page: sound.number,
                codec: track
                    .stream
                    .codec_name
                    .clone()
                    .ok_or(Reason::UnsupportedCodec)?,
                audio: Some(sound.action),
                default: track.is_default,
                label: label(track.title.as_deref()),
            });
        }
        if audio.is_empty() {
            return Err(Reason::NoAudio);
        }
        // Include both the reported duration and the outer endpoints of the
        // chosen streams. Late sound can need a silent lead for the entire gap.
        let span = match (first, last) {
            (Some(start), Some(end)) => end.checked_sub(start).ok_or(Reason::SpaceUnknown)?,
            _ => 0,
        }
        .max(source.duration_us.unwrap_or(0));
        let budget = Budget::for_group(
            length,
            span.try_into().map_err(|_| Reason::SpaceUnknown)?,
            audio.len(),
        )
        .ok_or(Reason::SpaceUnknown)?;
        Ok(Self {
            video,
            audio,
            budget,
        })
    }

    pub(super) fn video_index(&self) -> u32 {
        self.video.index
    }

    pub(super) fn audio_indices(&self) -> Vec<u32> {
        self.audio.iter().map(|a| a.index).collect()
    }

    pub(super) fn tracks(&self) -> Vec<Value> {
        std::iter::once(&self.video)
            .chain(&self.audio)
            .enumerate()
            .map(|(order, track)| json!({"key":track.key(),"order":order,"phase":"preparing"}))
            .collect()
    }

    fn selected(&self, preference: DefaultAudioTrack) -> String {
        let titles = AudioBindingRequest {
            tolerance_seconds: 0,
            // Streams of one program are synchronized by construction.
            pages: self
                .audio
                .iter()
                .enumerate()
                .map(|(i, t)| AudioPageDescriptor {
                    original_index: i,
                    page: t.page.into(),
                    duration: 0,
                    part: t.label.clone(),
                })
                .collect(),
        };
        let preferred = match decide_audio_binding(&titles) {
            Ok(AudioBindingResult::Decided(choice)) => choice.preferred_audio_index(preference),
            _ => None,
        };
        let track = preferred
            .and_then(|i| self.audio.get(i))
            .or_else(|| self.audio.iter().find(|t| t.default))
            .unwrap_or(&self.audio[0]);
        track_id(track.page)
    }
}

pub(super) struct Verified {
    // Drop only files owned by this attempt if the reader, channel or
    // publication retires before the directory commit.
    _owner: StagedTracks,
    pub(super) complete: PathBuf,
    pub(super) metadata: LocalArtifact,
    pub(super) result: CacheReadyResult,
}

impl Plan {
    // The companion reports rejections in request order. Match both stream
    // index and page so that a missing, duplicate or unrelated entry fails.
    fn remove_rejected(&mut self, rejected: &[RejectedAudio]) -> Result<(), Reason> {
        let mut missing = rejected.iter().peekable();
        self.audio.retain(|t| {
            missing
                .next_if(|r| {
                    r.stream_index == t.index
                        && r.number == t.page
                        && matches!(
                            r.reason,
                            LocalError::InvalidMedia
                                | LocalError::UnsupportedCodec
                                | LocalError::UnsupportedLayout
                        )
                })
                .is_none()
        });
        if missing.next().is_some() || self.audio.is_empty() {
            return Err(Reason::Damaged);
        }
        Ok(())
    }

    pub(super) fn verify(
        mut self,
        mut tracks: StagedTracks,
        staging: &Path,
        reservation: &CacheAttemptReservation,
        revision: Revision,
        preference: DefaultAudioTrack,
    ) -> Result<Verified, Reason> {
        self.remove_rejected(tracks.rejected_audio())?;
        let files = tracks.files();
        let [picture, sounds @ ..] = files else {
            return Err(Reason::Damaged);
        };
        let directory = picture.path.parent().ok_or(Reason::Damaged)?;
        if sounds.len() != self.audio.len()
            || directory.parent() != Some(staging)
            || !fs::symlink_metadata(directory).is_ok_and(|m| m.is_dir())
            || files.iter().any(|f| f.path.parent() != Some(directory))
        {
            return Err(Reason::Damaged);
        }
        let total = files
            .iter()
            .try_fold(0_u64, |total, f| total.checked_add(f.file_bytes))
            .ok_or(Reason::SpaceUnknown)?;
        if total > self.budget.max_bytes {
            return Err(Reason::NoSpace);
        }
        let video = self.video.check(picture)?;
        let mut audio = Vec::new();
        let mut variants = Vec::new();
        let relative = &reservation.artifact_relative_directory;
        for (expected, actual) in self.audio.iter().zip(sounds) {
            audio.push(expected.check(actual)?);
            variants.push(ReadyAudioVariant {
                id: track_id(expected.page),
                page: expected.page,
                label: expected.label.clone(),
                audio_url: media_url(&format!("{relative}/{}", expected.name())),
            });
        }
        let video_relative_path = format!("{relative}/{}", self.video.name());
        let metadata = LocalArtifact {
            video,
            audio,
            revision,
            cast_eligible: picture.cast_eligible,
            cast_block_reason: picture.cast_block_reason,
        };
        if !metadata.valid() {
            return Err(Reason::Damaged);
        }
        let result = CacheReadyResult {
            video_media_url: media_url(&video_relative_path),
            video_relative_path,
            audio_variants: variants,
            selected_audio_variant_id: self.selected(preference),
            item_incarnation_id: reservation.item_incarnation_id.clone(),
            artifact_set_id: reservation.artifact_set_id.clone(),
            artifact_relative_directory: relative.clone(),
        };
        let complete = tracks.assemble(staging).map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidData => Reason::Damaged,
            _ => Reason::write(e),
        })?;
        Ok(Verified {
            _owner: tracks,
            complete,
            metadata,
            result,
        })
    }
}

impl LocalArtifact {
    pub(crate) fn valid(&self) -> bool {
        let valid = |t: &Track| {
            t.start_us == 0
                && t.duration_us > 0
                && t.packets > 0
                && t.payload_bytes > 0
                && t.file_bytes >= t.payload_bytes
                && t.source_start_us.checked_add(t.duration_us).is_some()
        };
        let video = &self.video;
        let (Some(first), Some(max)) = (video.first_frame_duration_us, video.max_frame_duration_us)
        else {
            return false;
        };
        valid(video)
            && video.channel_count.is_none()
            && first > 0
            && first <= max
            && max <= video.duration_us.saturating_add(1)
            && cast_block_reason(
                &video.codec,
                video.bit_depth,
                video.pixel_format.as_deref(),
                max,
            ) == self.cast_block_reason
            && self.cast_eligible == self.cast_block_reason.is_none()
            && !self.audio.is_empty()
            && self.audio.iter().all(|track| {
                valid(track)
                    && track.stream_index != self.video.stream_index
                    && matches!(track.channel_count, Some(1 | 2))
                    && matches!(track.codec.as_str(), "aac" | "flac")
            })
            && self
                .audio
                .windows(2)
                .all(|pair| pair[0].page < pair[1].page)
    }
}

#[test]
fn only_confirmed_track_losses_can_change_the_expected_group() {
    let track = |index: u32, page: u32| Expected {
        index,
        page,
        codec: if index == 0 { "h264" } else { "aac" }.into(),
        audio: (index != 0).then_some(AudioAction::Copy),
        default: false,
        label: String::new(),
    };
    let plan = || Plan {
        video: track(0, 1),
        audio: vec![track(2, 1), track(3, 2), track(5, 3)],
        budget: Budget::for_group(1, 1, 3).unwrap(),
    };
    let rejected = |stream_index, number| RejectedAudio {
        stream_index,
        number,
        reason: LocalError::InvalidMedia,
    };
    let a = rejected(2, 1);
    let b = rejected(3, 2);
    let c = rejected(5, 3);
    let mut keep = plan();
    keep.remove_rejected(&[a, b]).unwrap();
    assert_eq!(keep.audio_indices(), [5]);
    assert_eq!(keep.selected(DefaultAudioTrack::default()), "p3_track_3");
    for invalid in [
        &[rejected(2, 2)][..],
        &[rejected(0, 1)],
        &[rejected(4, 3)],
        &[b, b],
        &[c, a],
        &[a, b, c],
    ] {
        assert_eq!(plan().remove_rejected(invalid), Err(Reason::Damaged));
    }
    for reason in [
        LocalError::Cancelled,
        LocalError::Read,
        LocalError::Write,
        LocalError::SizeLimit,
    ] {
        assert_eq!(
            plan().remove_rejected(&[RejectedAudio { reason, ..b }]),
            Err(Reason::Damaged)
        );
    }
}
