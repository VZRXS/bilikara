// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Admission of local media from container and stream facts, independent of
//! platform playback, a receiver's capabilities and the file's name.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Mp4,
    Mov,
    Flv,
    Matroska,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Track<'a> {
    pub index: u32,
    pub kind: Kind,
    pub codec: &'a str,
    pub bit_depth: Option<u32>,
    pub pixel_format: Option<&'a str>,
    pub channel_count: Option<u32>,
    pub is_default: bool,
    pub attached_picture: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    Container,
    NoVideo,
    VideoCodec,
    VideoBitDepth,
    NoUsableAudio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    LocalAndCast,
    LocalOnly,
    Unsupported(Unsupported),
}

/// Per-picture eligibility for a completed cache entry. Store the reason
/// code with the selected video. It is separate from receiver availability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastBlockReason {
    FrameTooLong,
    VideoCodec,
    VideoBitDepth,
    VideoChroma,
}

impl CastBlockReason {
    pub const fn code(self) -> &'static str {
        match self {
            Self::FrameTooLong => "frame_too_long",
            Self::VideoCodec => "video_codec",
            Self::VideoBitDepth => "video_bit_depth",
            Self::VideoChroma => "video_chroma",
        }
    }
}

/// Mirror cast_read's packet duration bound without relaxing cast or network
/// admission. Use all output samples after MP4 timescale rounding.
pub fn cast_block_reason(
    codec: &str,
    depth: Option<u32>,
    pixel_format: Option<&str>,
    max_frame_duration_us: i64,
) -> Option<CastBlockReason> {
    if max_frame_duration_us > 4_000_000 {
        Some(CastBlockReason::FrameTooLong)
    } else if codec != "h264" {
        Some(CastBlockReason::VideoCodec)
    } else if depth != Some(8) {
        Some(CastBlockReason::VideoBitDepth)
    } else if !matches!(pixel_format, Some("yuv420p" | "yuvj420p")) {
        Some(CastBlockReason::VideoChroma)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioAction {
    Copy,
    EncodeAac,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioTrack {
    pub index: u32,
    /// One-based position among all audio streams, including unavailable ones.
    pub number: u32,
    pub action: AudioAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub video: Option<u32>,
    pub audio: Vec<AudioTrack>,
    pub playback: Playback,
}

/// A video can be extracted independently of the audio inventory. An
/// unconfirmed H.264 bit depth must never be promoted to ordinary 8-bit AVC.
pub fn video_playback(track: &Track<'_>) -> Playback {
    if track.kind != Kind::Video || track.attached_picture {
        return Playback::Unsupported(Unsupported::NoVideo);
    }
    match (track.codec, track.bit_depth) {
        ("h264", Some(8))
            if cast_block_reason(track.codec, track.bit_depth, track.pixel_format, 0).is_none() =>
        {
            Playback::LocalAndCast
        }
        ("h264", Some(8)) => Playback::LocalOnly,
        ("h264", Some(10)) | ("hevc" | "av1", _) => Playback::LocalOnly,
        ("h264", _) => Playback::Unsupported(Unsupported::VideoBitDepth),
        _ => Playback::Unsupported(Unsupported::VideoCodec),
    }
}

/// A picture that is prepared as it is although not every player decodes it.
/// Ordinary 8-bit AVC is none of them, nor is a format that is not exactly known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Avc10,
    Hevc,
    Hevc10,
    Av1,
    Av110,
}

impl Picture {
    pub const ALL: [Self; 5] = [
        Self::Avc10,
        Self::Hevc,
        Self::Hevc10,
        Self::Av1,
        Self::Av110,
    ];

    pub fn of(track: &Track<'_>) -> Option<Self> {
        let ten = match (track.bit_depth?, track.pixel_format?) {
            (8, "yuv420p" | "yuvj420p") => false,
            (10, "yuv420p10le" | "yuv420p10be") => true,
            _ => return None,
        };
        match (track.codec, ten) {
            ("h264", true) => Some(Self::Avc10),
            ("hevc", false) => Some(Self::Hevc),
            ("hevc", true) => Some(Self::Hevc10),
            ("av1", false) => Some(Self::Av1),
            ("av1", true) => Some(Self::Av110),
            _ => None,
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::Avc10 => "avc_10",
            Self::Hevc => "hevc",
            Self::Hevc10 => "hevc_10",
            Self::Av1 => "av1",
            Self::Av110 => "av1_10",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|picture| picture.code() == code)
    }
}

/// Where a song that can be requested will probably not be shown. Only a word on
/// its card: the request, the preparation and the playback decide for themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    Host,
    Cast,
}

/// A receiver takes 8-bit AVC alone (`cast_block_reason`), whatever the Host can
/// decode. Without a report of the Host's player nothing is claimed.
pub fn hint(picture: Option<Picture>, casting: bool, unplayable: &[Picture]) -> Option<Hint> {
    let picture = picture?;
    if casting {
        Some(Hint::Cast)
    } else {
        unplayable.contains(&picture).then_some(Hint::Host)
    }
}

/// All supported surround sources use the same stereo mix. Only the caller
/// knows if its consumer accepts mono or stereo FLAC in MP4.
pub fn audio_action(codec: &str, channels: Option<u32>, flac_to_aac: bool) -> AudioAction {
    match codec {
        "aac" | "flac" if channels.is_some_and(|n| n > 2) => AudioAction::EncodeAac,
        "flac" if flac_to_aac => AudioAction::EncodeAac,
        "aac" | "flac" => AudioAction::Copy,
        "mp3" | "ac3" | "eac3" | "opus" => AudioAction::EncodeAac,
        _ => AudioAction::Unavailable,
    }
}

/// Cap synthesized silence or held video per track. Ignore differences
/// within the timestamp tolerance, using one origin for the whole group.
pub fn lead_us(source_start_us: i64, program_start_us: i64) -> Option<i64> {
    let delta = source_start_us.checked_sub(program_start_us)?;
    match delta {
        0..=10_000 => Some(0),
        10_001..=600_000_000 => Some(delta),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AudioTiming {
    pub source_start_us: i64,
    pub action: AudioAction,
    /// Zero if the companion cannot supply compatible silent packets.
    pub frame_samples: u32,
    pub sample_rate: u32,
    pub skip_samples: u32,
}

#[derive(Debug)]
pub struct Alignment {
    pub origin_us: i64,
    /// Same order as the selected audio tracks.
    pub audio: Vec<AudioAction>,
}

// Reserve a millisecond for source timestamp quantization.
const MAX_SPREAD_US: i64 = 11_000;

fn packet_error_us(track: AudioTiming, lead_us: i64) -> Option<i64> {
    let AudioTiming {
        frame_samples,
        sample_rate,
        skip_samples,
        ..
    } = track;
    // Only one complete block of declared decoder delay is interchangeable
    // with a silent block. A longer or partial skip needs sample accuracy.
    if (skip_samples != 0 && skip_samples != frame_samples)
        || frame_samples == 0
        || sample_rate == 0
    {
        return None;
    }
    let rate = i128::from(sample_rate);
    let block = i128::from(frame_samples) * 1_000_000;
    let samples = i128::from(lead_us) * rate;
    let count = (samples + block / 2) / block;
    let error = count * block - samples;
    if count == 0 || error.abs() > i128::from(MAX_SPREAD_US) * rate {
        return None;
    }
    // Round outwards so two fractional errors cannot exceed the budget.
    Some((error.signum() * ((error.abs() + rate - 1) / rate)) as i64)
}

/// Choose the largest set of whole-packet prefixes compatible with every
/// selected track. Comparing each to zero alone can double the A/V error:
/// e.g. a picture advanced 10 ms and an AAC track rounded up another 5 ms.
pub fn align_program(video_us: Option<i64>, tracks: &[AudioTiming]) -> Option<Alignment> {
    let starts = video_us
        .into_iter()
        .chain(tracks.iter().map(|t| t.source_start_us));
    let origin_us = starts.clone().min()?;
    let mut earliest_error = 0;
    for start in starts {
        if lead_us(start, origin_us)? == 0 {
            earliest_error = earliest_error.min(origin_us - start);
        }
    }
    let mut audio = Vec::with_capacity(tracks.len());
    let mut candidates = Vec::new();
    for (index, &track) in tracks.iter().enumerate() {
        let lead = lead_us(track.source_start_us, origin_us)?;
        if track.action == AudioAction::Copy && lead > 0 {
            if let Some(error) = packet_error_us(track, lead) {
                candidates.push((index, error));
            }
            audio.push(AudioAction::EncodeAac);
        } else {
            audio.push(track.action);
        }
    }
    // A feasible interval must contain zero and all collapsed starts.
    // Its left edge is one of those starts or a negative packet error.
    // At most 32 tracks. Break ties by value, independent of selection order.
    let lower = candidates
        .iter()
        .map(|&(_, error)| error)
        .filter(|&error| error < earliest_error)
        .chain(std::iter::once(earliest_error))
        .max_by_key(|&lo| {
            let range = lo..=lo + MAX_SPREAD_US;
            (
                candidates.iter().filter(|(_, e)| range.contains(e)).count(),
                lo,
            )
        })?;
    for (index, error) in candidates {
        if (lower..=lower + MAX_SPREAD_US).contains(&error) {
            audio[index] = AudioAction::Copy;
        }
    }
    Some(Alignment { origin_us, audio })
}

/// Prefer a supported default picture, then the first supported picture.
/// A rejected audio stream never disqualifies another one.
pub fn decide(container: Container, tracks: &[Track<'_>]) -> Decision {
    let mut audio = Vec::new();
    let mut video = None;
    let mut playback = Playback::Unsupported(Unsupported::NoVideo);
    let mut default_video = false;
    for track in tracks {
        match track.kind {
            Kind::Audio => audio.push(AudioTrack {
                index: track.index,
                number: audio.len() as u32 + 1,
                action: audio_action(track.codec, track.channel_count, false),
            }),
            Kind::Video if !track.attached_picture => {
                let candidate = video_playback(track);
                if matches!(candidate, Playback::Unsupported(_)) {
                    if playback == Playback::Unsupported(Unsupported::NoVideo) {
                        playback = candidate;
                    }
                } else if video.is_none() || (track.is_default && !default_video) {
                    video = Some(track.index);
                    playback = candidate;
                    default_video = track.is_default;
                }
            }
            _ => {}
        }
    }
    if container == Container::Other {
        playback = Playback::Unsupported(Unsupported::Container);
    } else if video.is_some() && audio.iter().all(|t| t.action == AudioAction::Unavailable) {
        playback = Playback::Unsupported(Unsupported::NoUsableAudio);
    }
    Decision {
        video,
        audio,
        playback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exactly_known_pictures_get_a_hint_and_a_receiver_takes_none_of_them() {
        let track = |codec, bit_depth, pixel_format| Track {
            index: 0,
            kind: Kind::Video,
            codec,
            bit_depth,
            pixel_format,
            channel_count: None,
            is_default: true,
            attached_picture: false,
        };
        for (codec, depth, format, expected) in [
            ("h264", 8, "yuv420p", None),
            ("h264", 8, "yuv422p", None),
            ("h264", 10, "yuv420p10le", Some(Picture::Avc10)),
            ("h264", 10, "yuv422p10le", None),
            ("hevc", 8, "yuv420p", Some(Picture::Hevc)),
            ("hevc", 8, "yuvj420p", Some(Picture::Hevc)),
            ("hevc", 10, "yuv420p10le", Some(Picture::Hevc10)),
            ("hevc", 12, "yuv420p12le", None),
            ("av1", 8, "yuv420p", Some(Picture::Av1)),
            ("av1", 10, "yuv420p10le", Some(Picture::Av110)),
        ] {
            let track = track(codec, Some(depth), Some(format));
            assert_eq!(Picture::of(&track), expected, "{codec} {format}");
            if expected.is_some() {
                assert_eq!(video_playback(&track), Playback::LocalOnly);
                assert!(cast_block_reason(codec, Some(depth), Some(format), 0).is_some());
            }
        }
        assert_eq!(Picture::of(&track("hevc", None, Some("yuv420p"))), None);
        assert_eq!(Picture::of(&track("hevc", Some(8), None)), None);
        for picture in Picture::ALL {
            assert_eq!(Picture::from_code(picture.code()), Some(picture));
            assert_eq!(hint(Some(picture), false, &[]), None);
            assert_eq!(hint(Some(picture), false, &[picture]), Some(Hint::Host));
            for unplayable in [&[][..], &[picture]] {
                assert_eq!(hint(Some(picture), true, unplayable), Some(Hint::Cast));
            }
        }
        assert_eq!(hint(Some(Picture::Hevc), false, &[Picture::Hevc10]), None);
        assert_eq!(hint(None, true, &Picture::ALL), None);
        assert_eq!(Picture::from_code("h264"), None);
    }

    #[test]
    fn staged_video_keeps_the_existing_cast_packet_limit() {
        for format in [
            Some("yuv420p"),
            Some("yuvj420p"),
            Some("yuv422p"),
            Some("yuv444p"),
            None,
        ] {
            let eligible = matches!(format, Some("yuv420p" | "yuvj420p"));
            let mut video = track(0, Kind::Video, "h264");
            video.pixel_format = format;
            assert_eq!(
                video_playback(&video),
                if eligible {
                    Playback::LocalAndCast
                } else {
                    Playback::LocalOnly
                }
            );
            assert_eq!(
                cast_block_reason("h264", Some(8), format, 4_000_000).map(CastBlockReason::code),
                (!eligible).then_some("video_chroma")
            );
        }
        for (codec, depth, duration, expected) in [
            ("h264", Some(8), 4_000_001, "frame_too_long"),
            ("hevc", Some(10), 5_040_000, "frame_too_long"),
            ("h264", Some(10), 40_000, "video_bit_depth"),
            ("h264", None, 40_000, "video_bit_depth"),
            ("hevc", Some(8), 40_000, "video_codec"),
            ("av1", Some(8), 40_000, "video_codec"),
        ] {
            assert_eq!(
                cast_block_reason(codec, depth, Some("yuv420p"), duration)
                    .unwrap()
                    .code(),
                expected
            );
        }
    }

    #[test]
    fn align_against_the_program_origin_without_counting_codec_delay() {
        use AudioAction::*;
        assert_eq!(lead_us(-20_000, -20_000), Some(0));
        assert_eq!(lead_us(1_010_000, 1_000_000), Some(0));
        assert_eq!(lead_us(1_010_001, 1_000_000), Some(10_001));
        assert_eq!(lead_us(1_400_000, 1_000_000), Some(400_000));
        assert_eq!(lead_us(601_000_000, 1_000_000), Some(600_000_000));
        assert_eq!(lead_us(601_000_001, 1_000_000), None);
        assert_eq!(lead_us(i64::MAX, i64::MIN), None);
        assert_eq!(lead_us(1, 2), None);
        let aligned_audio_action =
            |action, source_start_us, frame_samples, sample_rate, skip_samples| {
                align_program(
                    Some(0),
                    &[AudioTiming {
                        action,
                        source_start_us,
                        frame_samples,
                        sample_rate,
                        skip_samples,
                    }],
                )
                .unwrap()
                .audio[0]
            };
        assert_eq!(aligned_audio_action(Copy, 0, 0, 48000, 0), Copy);
        assert_eq!(aligned_audio_action(Copy, 0, 1024, 48000, 3104), Copy);
        assert_eq!(aligned_audio_action(Copy, 400_000, 1024, 48000, 0), Copy);
        assert_eq!(aligned_audio_action(Copy, 400_000, 1024, 48000, 1024), Copy);
        assert_eq!(
            aligned_audio_action(Copy, 400_000, 0, 48000, 1024),
            EncodeAac
        );
        assert_eq!(
            aligned_audio_action(Copy, 400_000, 1024, 48000, 3104),
            EncodeAac
        );
        assert_eq!(aligned_audio_action(Copy, 400_000, 0, 48000, 0), EncodeAac);
        assert_eq!(
            aligned_audio_action(Copy, 400_000, 1024, 16000, 0),
            EncodeAac
        );
        assert_eq!(
            aligned_audio_action(EncodeAac, 0, 1024, 48000, 0),
            EncodeAac
        );
        assert_eq!(aligned_audio_action(Unavailable, 0, 0, 0, 0), Unavailable);
    }

    #[test]
    fn keep_pairwise_errors_bounded_regardless_of_selection_order() {
        use AudioAction::*;
        let aac = |source_start_us| AudioTiming {
            source_start_us,
            action: Copy,
            frame_samples: 1024,
            sample_rate: 48000,
            skip_samples: 1024,
        };
        let plan = |video, tracks: &[AudioTiming]| align_program(video, tracks).unwrap().audio;
        // +5.33 ms by itself is fine, but not beside a -10 ms picture.
        assert_eq!(
            plan(Some(10_000), &[aac(0), aac(400_000)]),
            [Copy, EncodeAac]
        );
        assert_eq!(plan(Some(10_000), &[aac(400_000)]), [Copy]);
        // +5.33 ms and -8 ms cannot both use packets. Keep the two
        // negative errors together, including for an audio-only group.
        let tracks = [aac(0), aac(400_000), aac(392_000), aac(391_000)];
        assert_eq!(plan(None, &tracks), [Copy, EncodeAac, Copy, Copy]);
        let mut reversed = tracks;
        reversed.reverse();
        assert_eq!(plan(None, &reversed), [Copy, Copy, EncodeAac, Copy]);
        assert!(align_program(None, &[]).is_none());
        assert!(align_program(Some(i64::MIN), &[aac(i64::MAX)]).is_none());
    }

    fn track(index: u32, kind: Kind, codec: &str) -> Track<'_> {
        Track {
            index,
            kind,
            codec,
            bit_depth: Some(8),
            pixel_format: Some("yuv420p"),
            channel_count: Some(2),
            is_default: false,
            attached_picture: false,
        }
    }

    #[test]
    fn flac_conversion_is_opt_in_and_does_not_change_other_tracks() {
        assert_eq!(audio_action("flac", Some(2), false), AudioAction::Copy);
        assert_eq!(audio_action("flac", Some(2), true), AudioAction::EncodeAac);
        for name in ["aac", "opus", "truehd"] {
            assert_eq!(
                audio_action(name, Some(1), false),
                audio_action(name, Some(1), true)
            );
        }
    }

    #[test]
    fn all_supported_surround_sources_are_downmixed() {
        use AudioAction::*;
        for codec in ["aac", "flac", "ac3", "eac3", "opus", "mp3", "dts", "truehd"] {
            let mut source = track(1, Kind::Audio, codec);
            for count in [1, 2, 3, 6, 8] {
                source.channel_count = Some(count);
                let result = decide(
                    Container::Matroska,
                    &[track(0, Kind::Video, "h264"), source],
                );
                let expected = match codec {
                    "dts" | "truehd" => Unavailable,
                    "aac" | "flac" if count <= 2 => Copy,
                    _ => EncodeAac,
                };
                assert_eq!(result.audio[0].action, expected, "{codec} {count}");
            }
        }
    }

    #[test]
    fn formats_that_play_and_cast() {
        use Playback::*;
        for container in [
            Container::Mp4,
            Container::Mov,
            Container::Flv,
            Container::Matroska,
        ] {
            for (codec, depth, expected) in [
                ("h264", Some(8), LocalAndCast),
                ("h264", Some(10), LocalOnly),
                ("h264", None, Unsupported(super::Unsupported::VideoBitDepth)),
                (
                    "h264",
                    Some(12),
                    Unsupported(super::Unsupported::VideoBitDepth),
                ),
                ("hevc", Some(10), LocalOnly),
                ("av1", None, LocalOnly),
                (
                    "mpeg1video",
                    Some(8),
                    Unsupported(super::Unsupported::VideoCodec),
                ),
                (
                    "mpeg2video",
                    Some(8),
                    Unsupported(super::Unsupported::VideoCodec),
                ),
                (
                    "mpeg4",
                    Some(8),
                    Unsupported(super::Unsupported::VideoCodec),
                ),
                ("vc1", Some(8), Unsupported(super::Unsupported::VideoCodec)),
            ] {
                let mut picture = track(2, Kind::Video, codec);
                picture.bit_depth = depth;
                assert_eq!(
                    decide(container, &[picture, track(8, Kind::Audio, "aac")]).playback,
                    expected
                );
            }
        }
        assert_eq!(
            decide(Container::Other, &[]).playback,
            Unsupported(super::Unsupported::Container)
        );
    }

    #[test]
    fn audio_order_and_actions_survive_unsupported_tracks() {
        use AudioAction::*;
        let mut tracks = vec![track(1, Kind::Video, "h264")];
        for (number, (codec, action)) in [
            ("dts", Unavailable),
            ("truehd", Unavailable),
            ("unknown", Unavailable),
            ("aac", Copy),
            ("flac", Copy),
            ("mp3", EncodeAac),
            ("ac3", EncodeAac),
            ("eac3", EncodeAac),
            ("opus", EncodeAac),
        ]
        .into_iter()
        .enumerate()
        {
            let index = number as u32 * 2 + 4;
            tracks.push(track(index, Kind::Audio, codec));
            let decision = decide(Container::Matroska, &tracks);
            assert_eq!(
                decision.audio[number],
                AudioTrack {
                    index,
                    number: number as u32 + 1,
                    action
                }
            );
            assert_eq!(
                decision.playback,
                if number < 3 {
                    Playback::Unsupported(Unsupported::NoUsableAudio)
                } else {
                    Playback::LocalAndCast
                }
            );
        }
    }

    #[test]
    fn excludes_artwork_and_prefers_a_playable_default() {
        let mut picture = track(0, Kind::Video, "h264");
        picture.is_default = true;
        picture.attached_picture = true;
        let mut tracks = vec![
            picture,
            track(1, Kind::Other, "subrip"),
            track(2, Kind::Audio, "flac"),
        ];
        assert_eq!(
            decide(Container::Mov, &tracks).playback,
            Playback::Unsupported(Unsupported::NoVideo)
        );
        tracks.push(track(3, Kind::Video, "h264"));
        tracks.push(Track {
            is_default: true,
            ..track(4, Kind::Video, "mpeg4")
        });
        assert_eq!(decide(Container::Mov, &tracks).video, Some(3));
        tracks.push(Track {
            is_default: true,
            ..track(5, Kind::Video, "hevc")
        });
        tracks.push(Track {
            is_default: true,
            ..track(6, Kind::Video, "av1")
        });
        let decision = decide(Container::Mov, &tracks);
        assert_eq!(decision.video, Some(5));
        assert_eq!(decision.playback, Playback::LocalOnly);
        assert_eq!(
            decide(Container::Mov, &tracks[3..]).playback,
            Playback::Unsupported(Unsupported::NoUsableAudio)
        );
    }
}
