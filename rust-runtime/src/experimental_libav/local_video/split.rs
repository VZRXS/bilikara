// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Attribute audio failures without handing a partial staging directory to
//! the cache. A failed track can also have been the program's time origin.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RejectedAudio {
    pub stream_index: u32,
    /// One-based ordinal among all original audio streams.
    pub number: u32,
    pub reason: LocalError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitFailure {
    pub error: LocalError,
    pub rejected_audio: Vec<RejectedAudio>,
}

impl std::fmt::Display for SplitFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.error, f)
    }
}

impl std::error::Error for SplitFailure {}

fn reject(track: &policy::AudioTrack, reason: LocalError) -> Result<RejectedAudio> {
    match reason {
        LocalError::InvalidMedia | LocalError::UnsupportedCodec | LocalError::UnsupportedLayout => {
            Ok(RejectedAudio {
                stream_index: track.index,
                number: track.number,
                reason,
            })
        }
        _ => Err(reason),
    }
}

/// Probe and timing measurement can estimate different durations, starts
/// and bit rates for the same bytes. Compare the stream table and the
/// selection, leaving file identity, size and modification checks to the
/// owner of the descriptor. Only selected AVC streams are measured again.
fn same_plan(probe: &LocalVideo, measured: &LocalVideo, mask: u32) -> bool {
    probe.container == measured.container
        && probe.decision == measured.decision
        && probe.tracks.len() == measured.tracks.len()
        && probe.tracks.iter().zip(&measured.tracks).all(|(a, b)| {
            let (s, t) = (&a.stream, &b.stream);
            s.index == t.index
                && s.media_type == t.media_type
                && s.codec_name == t.codec_name
                && s.time_base == t.time_base
                && s.width_px == t.width_px
                && s.height_px == t.height_px
                && s.sample_rate_hz == t.sample_rate_hz
                && s.channel_count == t.channel_count
                && a.rotation_deg == b.rotation_deg
                && a.is_default == b.is_default
                && a.attached_picture == b.attached_picture
                && a.title == b.title
                && a.language == b.language
                && (mask & (1 << t.index) == 0
                    || s.raw_bit_depth == t.raw_bit_depth && a.pixel_format == b.pixel_format)
        })
}

pub(super) fn run(
    backend: &LibavMetadataProbe,
    input: LocalInput<'_>,
    request: &SplitRequest<'_>,
    cancel: &AtomicBool,
    progress: &LocalProgress,
    expected: Option<&LocalVideo>,
    rejected: &mut Vec<RejectedAudio>,
) -> Result<Option<StagedTracks>> {
    check_cancel(cancel)?;
    if request.max_bytes == 0
        || !request.staging_parent.is_absolute()
        || (request.video.is_none() && request.audio.is_empty())
        || request.audio.len() + usize::from(request.video.is_some())
            > super::super::wire::MAX_STREAMS
    {
        return Err(LocalError::InvalidRequest);
    }
    let api = native::Api::load(backend)?;
    if !backend.packet_scan_available() {
        return Err(LocalError::Unavailable);
    }
    let mut mask = 0u32;
    for &index in request.video.iter().chain(request.audio) {
        let bit = 1u32.checked_shl(index).ok_or(LocalError::InvalidRequest)?;
        if mask & bit != 0 {
            return Err(LocalError::InvalidRequest);
        }
        mask |= bit;
    }
    let measure = native::Call::new(input, cancel, progress, 0);
    let (media, starts) = match api.measure(&measure, mask) {
        // A previously selected stream no longer exists or changed kind.
        Err(LocalError::InvalidRequest) if expected.is_some() => return Ok(None),
        measured => measured?,
    };
    if expected.is_some_and(|probe| !same_plan(probe, &media, mask)) {
        return Ok(None);
    }
    let audio = |index| {
        media
            .decision
            .audio
            .iter()
            .find(|a| a.index == index)
            .ok_or(LocalError::InvalidRequest)
    };
    if let Some(video) = request.video {
        let track = media.track(video)?;
        if track.kind != Kind::Video || track.attached_picture {
            return Err(LocalError::InvalidRequest);
        }
        measure.check(starts[video as usize].status)?;
    }
    let mut candidates = Vec::new();
    for &index in request.audio {
        let track = audio(index)?;
        if track.action == AudioAction::Unavailable {
            rejected.push(reject(track, LocalError::UnsupportedCodec)?);
        } else if let Err(error) = measure.check(starts[index as usize].status) {
            rejected.push(reject(track, error)?);
        } else {
            candidates.push(index);
        }
    }

    // Each retry removes a stream or permanently switches a copy to AAC.
    // Replan the group's silence rounding when a copy becomes sample-accurate.
    // Defer rejecting a distant stream until the origin itself is verified.
    let mut retry_aac = 0u32;
    loop {
        check_cancel(cancel)?;
        if !request.audio.is_empty() && candidates.is_empty() {
            return Err(rejected.first().ok_or(LocalError::BackendFailure)?.reason);
        }
        let start = |i: &u32| starts[*i as usize].source_start_us;
        let origin = request
            .video
            .iter()
            .chain(&candidates)
            .map(start)
            .min()
            .ok_or(LocalError::InvalidRequest)?;
        let (active, distant): (Vec<_>, Vec<_>) = candidates
            .iter()
            .copied()
            .partition(|i| policy::lead_us(start(i), origin).is_some());
        if !request.audio.is_empty() && active.is_empty() {
            for index in distant {
                rejected.push(reject(audio(index)?, LocalError::UnsupportedLayout)?);
            }
            return Err(LocalError::UnsupportedLayout);
        }
        let selected = media.select(
            &SplitRequest {
                audio: &active,
                ..*request
            },
            &starts,
            retry_aac,
        )?;
        let mut group = StagedTracks::new(request.staging_parent)?;
        let outputs = selected
            .iter()
            .map(|s| group.create(&s.name))
            .collect::<Result<Vec<_>>>()?;
        let call = native::Call::new(input, cancel, progress, request.max_bytes);
        let summaries = api.split(&call, &selected, outputs)?;
        let previous = rejected.len();
        let previous_retry = retry_aac;
        for (position, (track, summary)) in selected.iter().zip(summaries).enumerate() {
            if summary.status == native::RETRY_AAC {
                if !matches!(track.action, Action::Sound) || track.codec != "aac" {
                    return Err(LocalError::BackendFailure);
                }
                retry_aac |= 1 << track.index;
                continue;
            }
            let verified = call
                .check(summary.status)
                .and_then(|()| group.verify(backend, position, track, summary, cancel));
            if let Err(reason) = verified {
                if matches!(track.action, Action::Picture) {
                    return Err(reason);
                }
                rejected.push(reject(audio(track.index)?, reason)?);
            }
        }
        check_cancel(cancel)?;
        if previous != rejected.len() || previous_retry != retry_aac {
            candidates.retain(|i| !rejected[previous..].iter().any(|r| r.stream_index == *i));
            continue; // Drop all files before recalculating alignment and quota.
        }
        for index in distant {
            rejected.push(reject(audio(index)?, LocalError::UnsupportedLayout)?);
        }
        return Ok(Some(group));
    }
}
