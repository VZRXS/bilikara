// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Live cases run explicitly against the checkout's companion and disposable
//! fixture_local_video.mjs output. No media CLI is used by production code.
use super::*;
use crate::{
    ExpectedMediaKind,
    experimental_libav::{
        cast_mux::{CastFormat, CastInputs, CastSession},
        local_pcm::LocalPcm,
    },
    media_backend::{MediaPathRequest, probe_cached_media},
    media_routing::{self, Configuration, InspectRequest, Inspection, Operation},
};
use serde_json::Value;
use std::{fs, process::Command, time::Instant};

const LIMIT: u64 = 64 * 1024 * 1024;
static NEVER: AtomicBool = AtomicBool::new(false);

fn env(name: &str) -> PathBuf {
    let path = PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("missing {name}")));
    assert!(path.is_absolute());
    path
}

fn setup() -> (LibavMetadataProbe, PathBuf) {
    let lib = env("BILIKARA_TEST_LIBAV_COMPANION");
    // SAFETY: the caller supplies a freshly built, trusted test artifact.
    let probe = unsafe { LibavMetadataProbe::load(&lib) }.unwrap();
    assert!(probe.local_video_available());
    media_routing::configure(Configuration {
        companion: Some(lib),
        ..Default::default()
    })
    .unwrap();
    (probe, env("BILIKARA_TEST_LOCAL_VIDEO"))
}

fn input(file: &File) -> LocalInput<'_> {
    LocalInput::new(file, 0, file.metadata().unwrap().len()).unwrap()
}

pub(super) fn new_directory() -> PathBuf {
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let path =
        std::env::temp_dir().join(format!("video-test-{:032x}", u128::from_le_bytes(random)));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn invalid_ranges_and_cleanup_are_local_to_the_creation() {
    let dir = new_directory();
    let original = dir.join("original");
    fs::write(&original, b"original").unwrap();
    let input = File::open(&original).unwrap();
    #[cfg(unix)]
    {
        let writable = File::options()
            .read(true)
            .write(true)
            .open(&original)
            .unwrap();
        assert_eq!(
            LocalInput::new(&writable, 0, 8).err(),
            Some(LocalError::InvalidRequest)
        );
    }
    for (pos, len) in [(0, 0), (1, 8), (u64::MAX, 1), (1, u64::MAX)] {
        assert_eq!(
            LocalInput::new(&input, pos, len).err(),
            Some(LocalError::InvalidRequest)
        );
    }
    let mut group = StagedTracks::new(&dir).unwrap();
    drop(group.create("video-p1.mp4").unwrap());
    assert_eq!(group.create("video-p1.mp4").unwrap_err(), LocalError::Write);
    drop(group.create("audio-p1.m4a").unwrap());
    #[cfg(unix)]
    drop(group.create("audio-p2.m4a").unwrap());
    let child = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .find(|e| e.path().is_dir())
        .unwrap()
        .path();
    let scratch = child.join("video-p1.mp4");
    let published = dir.join("published");
    fs::rename(&scratch, &published).unwrap();
    fs::write(&scratch, b"replacement").unwrap();
    #[cfg(unix)]
    let link = child.join("audio-p2.m4a");
    #[cfg(unix)]
    {
        let target = dir.join("published-audio");
        fs::rename(&link, &target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
    }
    drop(group);
    #[cfg(unix)]
    {
        assert_eq!(fs::read_link(&link).unwrap(), dir.join("published-audio"));
        fs::remove_file(link).unwrap();
        fs::remove_file(dir.join("published-audio")).unwrap();
    }
    assert_eq!(fs::read(&scratch).unwrap(), b"replacement");
    assert!(published.exists() && !child.join("audio-p1.m4a").exists());
    assert_eq!(fs::read(&original).unwrap(), b"original");
    drop(input);
    for path in [scratch, original, published] {
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(child).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn a_published_directory_and_its_replacement_are_no_longer_owned() {
    let root = new_directory();
    let mut group = StagedTracks::new(&root).unwrap();
    drop(group.create("video-p1.mp4").unwrap());
    let old = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
    let published = root.join("published");
    fs::rename(&old, &published).unwrap();
    fs::create_dir(&old).unwrap();
    assert_eq!(group.create("audio-p1.m4a").unwrap_err(), LocalError::Write);
    assert!(fs::read_dir(&old).unwrap().next().is_none());
    drop(group);
    assert!(old.is_dir());
    fs::remove_file(published.join("video-p1.mp4")).unwrap();
    fs::remove_dir(published).unwrap();
    fs::remove_dir(old).unwrap();
    fs::remove_dir(root).unwrap();
}

fn packets(path: &Path, index: u32) -> Vec<Value> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            &index.to_string(),
            "-show_packets",
            "-show_data_hash",
            "sha256",
            "-show_entries",
            "packet=pts_time,dts_time,duration_time,data_hash,flags,pos,size",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut report: Value = serde_json::from_slice(&output.stdout).unwrap();
    serde_json::from_value(report["packets"].take()).unwrap()
}

fn seconds(p: &Value, name: &str) -> f64 {
    p[name]
        .as_str()
        .unwrap_or_else(|| panic!("missing {name} in {p}"))
        .parse()
        .unwrap()
}

fn compare(source: &Path, track: &StagedTrack, video: bool, hold_us: i64) {
    let from = packets(source, track.stream_index);
    let to = packets(&track.path, 0);
    assert_eq!(track.start_us, 0);
    assert_eq!(to.len() as u64, track.packets);
    let prefix = to
        .len()
        .checked_sub(from.len())
        .expect("lost original packets");
    if video || track.codec != "aac" {
        assert_eq!(prefix, 0, "{source:?}");
    }
    let start = seconds(&from[0], "pts_time");
    let mut previous = f64::NEG_INFINITY;
    for (i, b) in to.iter().enumerate() {
        let dts = seconds(b, "dts_time");
        assert!(
            dts > previous && dts <= seconds(b, "pts_time"),
            "{source:?}, packet {i}"
        );
        previous = dts;
        if i < prefix {
            continue;
        }
        let a = &from[i - prefix];
        assert!(a["data_hash"].is_string());
        assert_eq!(a["data_hash"], b["data_hash"], "{source:?}, packet {i}");
        if video {
            let hold = if i == 0 { 0.0 } else { hold_us as f64 / 1e6 };
            assert!(
                (seconds(a, "pts_time") - start + hold - seconds(b, "pts_time")).abs() <= 0.001001,
                "{source:?}, packet {i}, {a} vs {b}"
            );
            assert_eq!(
                a["flags"].as_str().unwrap().contains('K'),
                b["flags"].as_str().unwrap().contains('K')
            );
        }
    }
}

fn cached(track: &StagedTrack, kind: ExpectedMediaKind) {
    let portable = probe_cached_media(
        &MediaPathRequest {
            schema_version: 1,
            source: track.path.clone(),
            expected_kind: kind,
        },
        &NEVER,
    );
    match portable {
        Ok(accepted) => {
            assert_eq!(accepted.codec, track.codec);
            assert!(accepted.fast_start && !accepted.fragmented);
            assert_eq!(accepted.sample_count as u64, track.packets);
            assert_eq!(accepted.sample_bytes, track.payload_bytes);
        }
        Err(error) => {
            // The existing cache reuse route admits HEVC and AV1 through
            // the companion only on a portable backend capability error.
            assert!(matches!(track.codec.as_str(), "hevc" | "av1"), "{error}");
            assert!(error.kind.allows_backend_fallback(), "{error}");
        }
    }
    let request = InspectRequest {
        schema_version: 1,
        source: track.path.clone(),
        expected_kind: kind,
        operation: Operation::Validate,
        container_hint: Some("mp4".into()),
        compatibility: None,
    };
    let Inspection::Completed { metadata, .. } =
        media_routing::inspect(&request, &NEVER, &|| false).unwrap()
    else {
        panic!("the cache validator did not complete");
    };
    assert_eq!(metadata.inspection_level, "packet_scan");
    assert_eq!(metadata.container, "mov,mp4,m4a,3gp,3g2,mj2");
    assert_eq!(metadata.size, track.file_bytes);
    assert_eq!(metadata.streams.len(), 1);
    let stream = &metadata.streams[0];
    assert_eq!(stream.kind, kind);
    assert_eq!(stream.codec.as_deref(), Some(track.codec.as_str()));
    let duration = stream
        .duration_seconds
        .or(metadata.duration_seconds)
        .unwrap();
    assert!(duration.is_finite() && duration >= 1.0);
}

#[test]
#[ignore = "requires a built companion and the local video fixture generator"]
fn packet_and_cache_matrix() {
    let (backend, dir) = setup();
    #[derive(serde::Deserialize)]
    struct Case {
        name: String,
        codec: String,
        depth: u32,
        audio: Vec<String>,
    }
    let cases: Vec<Case> =
        serde_json::from_slice(&fs::read(dir.join("matrix.json")).unwrap()).unwrap();
    assert_eq!(cases.len(), 44);
    for case in cases {
        let source = dir.join(&case.name);
        println!("matrix {}", case.name);
        let file = File::open(&source).unwrap();
        let input = input(&file);
        let meta = backend
            .probe_local_video(input, &NEVER, &LocalProgress::default())
            .unwrap();
        let video = &meta.tracks[0].stream;
        assert_eq!(
            meta.container,
            match source.extension().unwrap().to_str().unwrap() {
                "mp4" => Container::Mp4,
                "mkv" => Container::Matroska,
                "mov" => Container::Mov,
                "flv" => Container::Flv,
                _ => unreachable!(),
            }
        );
        assert_eq!(video.codec_name.as_ref(), Some(&case.codec));
        assert_eq!(video.raw_bit_depth, Some(case.depth));
        assert_eq!((video.width_px, video.height_px), (Some(384), Some(216)));
        assert_eq!(
            meta.decision.playback,
            if case.codec == "h264" && case.depth == 8 {
                Playback::LocalAndCast
            } else {
                Playback::LocalOnly
            }
        );
        assert_eq!(meta.decision.video, Some(0));
        assert_eq!(meta.decision.audio.len(), case.audio.len());
        let mut ids = Vec::new();
        for (a, name) in meta.decision.audio.iter().zip(&case.audio) {
            let stream = &meta.tracks[a.index as usize].stream;
            assert_eq!(stream.codec_name.as_ref(), Some(name));
            if matches!(name.as_str(), "dts" | "truehd") {
                assert_eq!(a.action, AudioAction::Unavailable);
            } else {
                let channels = if matches!(name.as_str(), "ac3" | "eac3") {
                    6
                } else {
                    2
                };
                assert_eq!(stream.channel_count, Some(channels));
                ids.push(a.index);
            }
        }
        let progress = LocalProgress::default();
        let group = backend
            .split_local_video(
                input,
                &SplitRequest::new(Some(0), &ids, &dir, LIMIT),
                &NEVER,
                &progress,
            )
            .unwrap();
        assert_eq!(group.files().len(), ids.len() + 1);
        let picture = &group.files()[0];
        assert_eq!(picture.codec, case.codec);
        assert_eq!(picture.bit_depth, Some(case.depth));
        assert_eq!(
            picture.cast_eligible,
            case.codec == "h264" && case.depth == 8
        );
        assert_eq!(picture.cast_block_reason.is_none(), picture.cast_eligible);
        assert!(picture.path.ends_with("video-p1.mp4"));
        cached(picture, ExpectedMediaKind::Video);
        compare(&source, picture, true, 0);
        for (i, sound) in group.files()[1..].iter().enumerate() {
            assert!(sound.path.ends_with(format!("audio-p{}.m4a", i + 1)));
            assert_eq!(sound.stream_index, ids[i]);
            let codec = &case.audio[i];
            assert!(sound.cast_eligible && sound.cast_block_reason.is_none());
            assert_eq!(sound.first_frame_duration_us, None);
            assert_eq!(sound.max_frame_duration_us, None);
            assert_eq!(sound.codec, "aac");
            cached(sound, ExpectedMediaKind::Audio);
            if codec == "opus" {
                let start = sound.source_start_us - picture.source_start_us;
                assert!(start.abs_diff(400_000) <= 1_000, "{} {start}", case.name);
            }
            let onsets = pcm_restarts(&sound.path);
            println!("matrix PCM {} {codec} {onsets:?} us", case.name);
            for onset in onsets {
                assert!(
                    onset.abs_diff(400_000) <= 12_000,
                    "{} {codec} onset {onset}",
                    case.name
                );
            }
            if codec == "aac" {
                compare(&source, sound, false, 0);
            } else {
                let converted = backend.probe_metadata(&sound.path, &NEVER).unwrap();
                assert_eq!(converted.streams[0].channel_count, Some(2));
                assert_eq!(converted.streams[0].sample_rate_hz, Some(48000));
            }
            if codec == "flac" {
                // With no earlier picture, FLAC remains a byte-for-byte copy.
                let group = backend
                    .split_local_video(
                        input,
                        &SplitRequest::new(None, &[ids[i]], &dir, LIMIT),
                        &NEVER,
                        &LocalProgress::default(),
                    )
                    .unwrap();
                let copy = &group.files()[0];
                assert_eq!(copy.codec, "flac");
                cached(copy, ExpectedMediaKind::Audio);
                compare(&source, copy, false, 0);
            }
        }
        let stats = progress.snapshot();
        assert!(stats.bytes_written >= group.files().iter().map(|f| f.file_bytes).sum::<u64>());
        assert!(
            stats.packets >= picture.packets
                && stats.bytes_read > 0
                && stats.staging_bytes_read > 0
        );
    }
}

fn stream_details(path: &Path) -> Vec<Value> {
    let output = Command::new("ffprobe")
        .args([
            "-v", "error", "-show_entries",
            "stream=codec_type,codec_tag_string,pix_fmt,color_transfer,extradata_hash:stream_side_data=rotation",
            "-show_data_hash", "sha256", "-of", "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{path:?}");
    let mut report: Value = serde_json::from_slice(&output.stdout).unwrap();
    serde_json::from_value(report["streams"].take()).unwrap()
}

#[test]
#[ignore = "requires the local video fixtures"]
fn hevc_complete_parameter_sets_and_camera_tracks() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    for (name, bits) in [
        ("complete-8.mp4", 8),
        ("complete-8.mov", 8),
        ("complete-8.mkv", 8),
        ("complete-10.mp4", 10),
        ("complete-10.mov", 10),
        ("complete-10.mkv", 10),
        ("sei-first-8.mp4", 8),
        ("sei-first-10.mp4", 10),
        ("camera-hlg.mov", 10),
        ("mixed-arrays.mkv", 8),
    ] {
        let path = dir.join(name);
        let file = File::open(&path).unwrap();
        let progress = LocalProgress::default();
        let media = backend
            .probe_local_video(input(&file), &NEVER, &progress)
            .unwrap();
        assert_eq!(media.decision.playback, Playback::LocalOnly);
        assert_eq!(media.tracks[0].stream.raw_bit_depth, Some(bits));
        let original = stream_details(&path);
        if name == "camera-hlg.mov" {
            assert_eq!(media.tracks[0].rotation_deg, 90);
            assert_eq!(original[0]["color_transfer"], "arib-std-b67");
            assert_eq!(original[0]["pix_fmt"], "yuv420p10le");
            assert_eq!(media.tracks[2].stream.media_type, StreamType::Audio);
            assert_eq!(media.tracks[2].stream.codec_name, None);
            assert_eq!(media.decision.audio[1].action, AudioAction::Unavailable);
            assert_eq!(media.tracks[3].stream.media_type, StreamType::Data);
            assert_eq!(original[3]["codec_tag_string"], "mebx");
        }
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[1], &scratch, LIMIT),
                &NEVER,
                &progress,
            )
            .unwrap_or_else(|e| panic!("{name} {e:?}"));
        assert_eq!(group.files().len(), 2);
        let video = &group.files()[0];
        let result = stream_details(&video.path);
        assert_eq!(result.len(), 1);
        if name.starts_with("sei-first-") {
            let canonical = stream_details(&dir.join(format!("complete-{bits}.mp4")));
            assert_eq!(result[0]["codec_tag_string"], "hvc1");
            assert_ne!(
                original[0]["extradata_hash"],
                canonical[0]["extradata_hash"]
            );
            assert_eq!(result[0]["extradata_hash"], canonical[0]["extradata_hash"]);
        } else if name == "mixed-arrays.mkv" {
            assert_eq!(result[0]["codec_tag_string"], "hev1");
        } else {
            assert_eq!(result[0]["codec_tag_string"], "hvc1");
            assert!(original[0]["extradata_hash"].is_string());
            assert_eq!(original[0]["extradata_hash"], result[0]["extradata_hash"]);
        }
        if name == "camera-hlg.mov" {
            assert_eq!(result[0]["color_transfer"], "arib-std-b67");
            assert_eq!(result[0]["side_data_list"][0]["rotation"], 90);
        }
        assert!(!video.cast_eligible);
        cached(video, ExpectedMediaKind::Video);
        cached(&group.files()[1], ExpectedMediaKind::Audio);
        compare(
            &path,
            video,
            true,
            policy::lead_us(
                video.source_start_us,
                video.source_start_us.min(group.files()[1].source_start_us),
            )
            .unwrap(),
        );
    }
    // The file is probeable, but movenc rewrites a byte outside the one
    // flag it can legitimately normalize. Check the actual re-open path.
    let changed = File::open(dir.join("changed-config.mp4")).unwrap();
    let progress = LocalProgress::default();
    backend
        .probe_local_video(input(&changed), &NEVER, &progress)
        .unwrap();
    assert_eq!(
        backend
            .split_local_video(
                input(&changed),
                &SplitRequest::new(Some(0), &[], &scratch, LIMIT),
                &NEVER,
                &progress
            )
            .unwrap_err(),
        LocalError::InvalidMedia
    );
    assert!(progress.snapshot().bytes_written > 0);
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn inband_hev1_moves_only_complete_stable_parameter_sets() {
    fn sample<'a>(file: &'a [u8], packet: &Value) -> &'a [u8] {
        let number = |field: &str| packet[field].as_str().unwrap().parse::<usize>().unwrap();
        &file[number("pos")..][..number("size")]
    }
    fn hvcc(file: &[u8]) -> &[u8] {
        let pos = file.windows(4).rposition(|s| s == b"hvcC").unwrap();
        let size = u32::from_be_bytes(file[pos - 4..pos].try_into().unwrap()) as usize;
        &file[pos + 4..pos - 4 + size]
    }
    let (backend, dir) = setup();
    let scratch = new_directory();
    let split = |path: &Path| {
        let file = File::open(path).unwrap();
        backend.split_local_video(
            input(&file),
            &SplitRequest::new(Some(0), &[1], &scratch, LIMIT),
            &NEVER,
            &LocalProgress::default(),
        )
    };
    for (name, bits, pps_count) in [
        ("inband-8.mp4", 8, 1),
        ("inband-10.mp4", 10, 1),
        ("inband-duplicate.mp4", 8, 1),
        ("inband-second-pps.mp4", 8, 2),
    ] {
        let path = dir.join(name);
        let group = split(&path).unwrap();
        let [video, audio] = group.files() else {
            panic!("missing in-band output");
        };
        assert_eq!(video.bit_depth, Some(bits));
        assert!(!video.cast_eligible);
        cached(video, ExpectedMediaKind::Video);
        cached(audio, ExpectedMediaKind::Audio);
        compare(&path, audio, false, 0);
        assert_eq!(stream_details(&path)[0]["codec_tag_string"], "hev1");
        assert_eq!(stream_details(&video.path)[0]["codec_tag_string"], "hvc1");
        let src = fs::read(&path).unwrap();
        let dst = fs::read(&video.path).unwrap();
        let header = hvcc(&src);
        assert_eq!((header.len(), header[22], header[21] & 3), (23, 0, 3));
        let mut expected = header[..22].to_vec();
        expected.push(3);
        let mut sets = [Vec::new(), Vec::new(), Vec::new()];
        let before = packets(&path, 0);
        let after = packets(&video.path, 0);
        assert_eq!(before.len(), 72);
        assert_eq!(before.len(), after.len());
        let mut repeats = 0;
        let mut payload = 0;
        for (i, (a, b)) in before.iter().zip(&after).enumerate() {
            for key in ["pts_time", "dts_time", "duration_time", "flags"] {
                assert_eq!(a[key], b[key], "packet {i} {key}");
            }
            let mut data = sample(&src, a);
            let mut kept = Vec::new();
            while !data.is_empty() {
                let size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
                let kind = data[4] >> 1;
                if (32..=34).contains(&kind) {
                    let array = &mut sets[usize::from(kind - 32)];
                    let nal = &data[4..4 + size];
                    if i == 0 && !array.contains(&nal) {
                        array.push(nal);
                    } else {
                        assert!(array.contains(&nal), "{name} packet {i}");
                        repeats += 1;
                    }
                } else {
                    kept.extend_from_slice(&data[..4 + size]);
                }
                data = &data[4 + size..];
            }
            assert_eq!(kept, sample(&dst, b), "packet {i}");
            payload += kept.len() as u64;
        }
        assert_eq!(sets.each_ref().map(Vec::len), [1, 1, pps_count], "{name}");
        for (kind, array) in (32u8..=34).zip(sets) {
            expected.extend_from_slice(&[0x80 | kind, 0, array.len() as u8]);
            for nal in array {
                expected.extend_from_slice(&u16::try_from(nal.len()).unwrap().to_be_bytes());
                expected.extend_from_slice(nal);
            }
        }
        assert!(repeats >= 3);
        assert_eq!(payload, video.payload_bytes);
        assert_eq!(hvcc(&dst), expected);
    }
    for name in [
        "inband-no-32.mp4",
        "inband-no-33.mp4",
        "inband-no-34.mp4",
        "inband-absent.mp4",
        "inband-wrong-tag.mp4",
        "inband-changed.mp4",
        "inband-conflict-32.mp4",
        "inband-conflict-33.mp4",
        "inband-conflict-34.mp4",
        "inband-invalid-32.mp4",
        "inband-invalid-33.mp4",
        "inband-invalid-34.mp4",
        "inband-not-irap.mp4",
        "inband-continuation.mp4",
        "inband-no-slice-key.mp4",
        "inband-no-slice-ordinary.mp4",
        "inband-no-slice-tail.mp4",
    ] {
        let error = split(&dir.join(name)).unwrap_err();
        if name == "inband-changed.mp4" || name.starts_with("inband-conflict-") {
            assert_eq!(error, LocalError::UnsupportedLayout, "{name}");
        } else {
            assert_eq!(error, LocalError::InvalidMedia, "{name}");
        }
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    }
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn tiny_faststart_tracks_keep_every_packet() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    for name in ["tiny.mp4", "tiny.mkv"] {
        let path = dir.join(name);
        let file = File::open(&path).unwrap();
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[1], &scratch, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap();
        let [picture, audio] = group.files() else {
            panic!("missing track")
        };
        assert!(audio.payload_bytes * 2 < audio.file_bytes);
        cached(picture, ExpectedMediaKind::Video);
        cached(audio, ExpectedMediaKind::Audio);
        let hold = policy::lead_us(
            picture.source_start_us,
            picture.source_start_us.min(audio.source_start_us),
        )
        .unwrap();
        compare(&path, picture, true, hold);
        compare(&path, audio, false, 0);
    }
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn interior_hold_and_non_420_picture_are_local_only() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    for (name, format, reason) in [
        ("long-mid.mp4", "yuv420p", "frame_too_long"),
        ("long-mid.mkv", "yuv420p", "frame_too_long"),
        ("yuv422p.mp4", "yuv422p", "video_chroma"),
        ("yuv444p.mkv", "yuv444p", "video_chroma"),
    ] {
        let path = dir.join(name);
        let file = File::open(&path).unwrap();
        let progress = LocalProgress::default();
        let media = backend
            .probe_local_video(input(&file), &NEVER, &progress)
            .unwrap();
        let long = reason == "frame_too_long";
        assert_eq!(media.tracks[0].pixel_format.as_deref(), Some(format));
        assert_eq!(
            media.decision.playback,
            if long {
                Playback::LocalAndCast
            } else {
                Playback::LocalOnly
            }
        );
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[], &scratch, LIMIT),
                &NEVER,
                &progress,
            )
            .unwrap();
        let picture = &group.files()[0];
        assert!(!picture.cast_eligible);
        assert_eq!(picture.pixel_format.as_deref(), Some(format));
        assert_eq!(
            picture.cast_block_reason.map(policy::CastBlockReason::code),
            Some(reason)
        );
        assert_eq!(picture.first_frame_duration_us, Some(40_000));
        let actual = packets(&picture.path, 0)
            .iter()
            .map(|p| (seconds(p, "duration_time") * 1e6).round() as i64)
            .max();
        assert_eq!(picture.max_frame_duration_us, actual);
        if long {
            assert_eq!(actual, Some(8_040_000));
            assert!(backend.cast_preflight(&picture.path, &NEVER).is_err());
        }
        compare(&path, picture, true, 0);
        cached(picture, ExpectedMediaKind::Video);
    }
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures and the L2 software encoder"]
fn composed_cast_accepts_desktop_hevc_network_songs_but_rejects_av1() {
    use crate::experimental_libav::{
        ProbeError,
        live_audio::{Composite, CompositeSource, CompositeVideo, Control, TranscodeCodec},
    };
    use crate::media_backend::MediaErrorKind;
    use bilikara_rust::output_audio::OffsetMode;
    let (backend, dir) = setup();
    let scratch = new_directory();
    let file = File::open(dir.join("tiny.mp4")).unwrap();
    let audio = backend
        .split_local_video(
            input(&file),
            &SplitRequest::new(None, &[1], &scratch, LIMIT),
            &NEVER,
            &LocalProgress::default(),
        )
        .unwrap();
    // Standalone video + audio as cached by DownKyi, including HOLD.
    // Local songs have a separate cast_eligible check in the Host.
    for source in [CompositeSource::Play, CompositeSource::Hold] {
        let sound = [audio.files()[0].path.as_path()];
        let tracks = if source == CompositeSource::Play {
            &sound[..]
        } else {
            &[]
        };
        for name in ["avc.mp4", "hevc.mp4", "hevc10.mp4", "av1.mp4"] {
            let mut sent = false;
            let result = backend.render_composited_ts_with_events(
                Some(&dir.join(name)),
                tracks,
                0,
                &NEVER,
                &mut |_| {
                    sent = true;
                    true
                },
                &mut || {
                    Ok(Control {
                        offset_ms: 0,
                        key_shift: 0,
                        volume_percent: 100,
                        muted: false,
                        track: 0,
                        mode: OffsetMode::Splice,
                    })
                },
                Composite {
                    video: CompositeVideo::Transcode {
                        codec: TranscodeCodec::Mpeg2,
                        width: 320,
                        height: 180,
                    },
                    source,
                    fps: (25, 1),
                    bit_rate: 2_000_000,
                    end_us: 1_000_000,
                    overlay: None,
                    options: Default::default(),
                },
            );
            let mobile = cfg!(any(target_os = "android", target_os = "ios"));
            if name == "avc.mp4" || (!mobile && name == "hevc.mp4") {
                result.unwrap_or_else(|e| panic!("{name} {source:?} {e:?}"));
                assert!(sent, "{name} {source:?}");
            } else {
                // The desktop software path accepts the HEVC codec, but
                // l2_usable still requires decoded 8-bit 4:2:0 pictures.
                let expected = if !mobile && name == "hevc10.mp4" {
                    MediaErrorKind::InvalidMedia
                } else {
                    MediaErrorKind::UnsupportedCodec
                };
                assert!(!sent, "{name} {source:?}");
                assert!(
                    matches!(&result, Err(ProbeError::Media(error))
                    if error.kind == expected),
                    "{name} {source:?} {result:?}"
                );
            }
        }
    }
    drop(audio);
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn reject_audio_without_renumbering_or_leaking_a_partial_group() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    let path = dir.join("partial-gap.mkv");
    let file = File::open(&path).unwrap();
    let split = |video, audio: &[u32], limit| {
        backend.split_local_video_detailed(
            input(&file),
            &SplitRequest::new(video, audio, &scratch, limit),
            &NEVER,
            &LocalProgress::default(),
        )
    };
    let bad = |index, reason| RejectedAudio {
        stream_index: index,
        number: index,
        reason,
    };
    let gap = bad(2, LocalError::UnsupportedLayout);
    let late = bad(4, LocalError::UnsupportedLayout);
    let dts = bad(5, LocalError::UnsupportedCodec);
    for video in [Some(0), None] {
        let group = split(video, &[4, 3, 2, 1, 5], LIMIT).unwrap();
        assert_eq!(group.rejected_audio(), &[late, gap, dts]);
        let files = group.files();
        let count = usize::from(video.is_some());
        assert_eq!(files.len(), count + 2);
        let parent = files[0].path.parent().unwrap();
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 1);
        assert_eq!(fs::read_dir(parent).unwrap().count(), files.len());
        assert!(files[count].path.ends_with("audio-p3.m4a"));
        assert!(files[count + 1].path.ends_with("audio-p1.m4a"));
        for track in files {
            assert_eq!(track.source_start_us, 400_000);
            assert_eq!(track.start_us, 0);
            if track.stream_index == 0 {
                assert_eq!(track.first_frame_duration_us, Some(40_000));
                cached(track, ExpectedMediaKind::Video);
            } else {
                assert_eq!(track.codec, "flac");
                cached(track, ExpectedMediaKind::Audio);
            }
            compare(&path, track, track.stream_index == 0, 0);
        }
    }
    let failure = split(Some(0), &[5, 2, 4], LIMIT).unwrap_err();
    assert_eq!(failure.rejected_audio, [dts, gap, late]);
    assert_eq!(split(Some(0), &[2], LIMIT).unwrap_err().error, gap.reason);
    assert_eq!(
        split(Some(0), &[1, 5, 3], 1).unwrap_err().error,
        LocalError::SizeLimit
    );
    assert_eq!(
        split(Some(0), &[5, 5], LIMIT).unwrap_err().error,
        LocalError::InvalidRequest
    );
    assert!(
        split(Some(0), &[1], LIMIT)
            .unwrap()
            .rejected_audio()
            .is_empty()
    );
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn reject_corrupt_copy_payloads_without_breaking_other_tracks() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    for name in ["intact-copy.mp4", "damaged-copy.mp4"] {
        let path = dir.join(name);
        let file = File::open(&path).unwrap();
        let split = |audio: &[u32]| {
            backend.split_local_video_detailed(
                input(&file),
                &SplitRequest::new(Some(0), audio, &scratch, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
        };
        let group = split(&[1, 2, 3]).unwrap();
        let files = group.files();
        if name == "intact-copy.mp4" {
            assert!(group.rejected_audio().is_empty());
            assert_eq!(files.len(), 4);
        } else {
            let rejected = [1, 2].map(|index| RejectedAudio {
                stream_index: index,
                number: index,
                reason: LocalError::InvalidMedia,
            });
            assert_eq!(group.rejected_audio(), &rejected);
            assert_eq!(files.len(), 2);
            assert!(files[1].path.ends_with("audio-p3.m4a"));
            let failure = split(&[1, 2]).unwrap_err();
            assert_eq!(failure.rejected_audio, rejected);
            assert_eq!(failure.error, LocalError::InvalidMedia);
        }
        let parent = files[0].path.parent().unwrap();
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 1);
        assert_eq!(fs::read_dir(parent).unwrap().count(), files.len());
        for track in &files[1..] {
            cached(track, ExpectedMediaKind::Audio);
            compare(&path, track, false, 0);
        }
    }
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn repair_isolated_aac_faults_without_moving_the_clock() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    let split = |name: &str, indices: &[u32]| {
        let file = File::open(dir.join(name)).unwrap();
        backend.split_local_video_detailed(
            input(&file),
            &SplitRequest::new(Some(0), indices, &scratch, LIMIT),
            &NEVER,
            &LocalProgress::default(),
        )
    };
    for name in [
        "aac-fault-middle.mp4",
        "aac-fault-tail.mp4",
        "aac-fault-third.mp4",
        "aac-fault-erased.mp4",
        "aac-fault-erased-tail.mp4",
        "aac-fault-header.mp4",
        "aac-fault-prefix.mp4",
        "aac-fault-except-last.mp4",
    ] {
        let path = dir.join(name);
        let group = split(name, &[1, 2, 3]).unwrap();
        assert!(group.rejected_audio().is_empty(), "{name}");
        let [picture, repaired, flac, other] = group.files() else {
            panic!("missing tracks after repair");
        };
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 1);
        compare(&path, picture, true, 0);
        for clean in [flac, other] {
            compare(&path, clean, false, 0);
        }
        assert!(repaired.path.ends_with("audio-p1.m4a"));
        assert_eq!(repaired.codec, "aac");
        cached(repaired, ExpectedMediaKind::Audio);
        assert_eq!(repaired.start_us, 0);
        assert!(
            repaired.duration_us.abs_diff(2_400_000) <= 1_000,
            "{name}: {repaired:?}"
        );
        let samples = packets(&path, 1);
        let (index, count) = if name.contains("tail") {
            (samples.len() - 1, 512)
        } else if name.contains("third") {
            (3, 1024) // Priming and exactly two audible blocks before the loss.
        } else {
            (samples.len() / 2, 1024)
        };
        let at = (seconds(&samples[index], "pts_time") * 48_000.0).round() as i64;
        let mut pcm = LocalPcm::open(
            &env("BILIKARA_TEST_LIBAV_COMPANION"),
            File::open(&repaired.path).unwrap(),
        )
        .unwrap();
        let mut peak = |start| {
            let mut block = [0.0f32; 256];
            assert!(pcm.read(start, 0.0, &mut block), "{name} at {start}");
            block.iter().fold(0.0f32, |p, v| p.max(v.abs()))
        };
        assert!(peak(at - 2048) > 0.04, "{name}");
        let silence = peak(at + count / 2 - 64);
        assert!(silence < 0.01, "{name} repair peak {silence}");
        if count == 1024 {
            assert!(peak(at + 2048) > 0.04, "{name}");
        }
        assert!(
            pcm_restarts(&repaired.path)
                .iter()
                .all(|us| us.abs() <= 12_000)
        );
    }
    {
        let group = split("aac-fault-late.mkv", &[1]).unwrap();
        assert!(group.rejected_audio().is_empty());
        let audio = &group.files()[1];
        cached(audio, ExpectedMediaKind::Audio);
        assert_eq!(audio.start_us, 0);
        for onset in pcm_restarts(&audio.path) {
            assert!(onset.abs_diff(400_000) <= 12_000, "{onset}");
        }
    }
    {
        let group = split("aac-fault-spaced.mp4", &[1]).unwrap();
        let audio = &group.files()[1];
        cached(audio, ExpectedMediaKind::Audio);
        assert_eq!(audio.duration_us, 4_480_000);
    }
    for name in [
        "aac-fault-erased-start.mp4",
        "aac-fault-erased-pair.mp4",
        "aac-fault-prefix-pair.mp4",
    ] {
        let path = dir.join(name);
        let group = split(name, &[1, 2, 3]).unwrap();
        assert_eq!(
            group.rejected_audio(),
            [RejectedAudio {
                stream_index: 1,
                number: 1,
                reason: LocalError::InvalidMedia,
            }],
            "{name}"
        );
        let [picture, flac, other] = group.files() else {
            panic!("lost an intact track for {name}");
        };
        assert!(flac.path.ends_with("audio-p2.m4a"));
        assert!(other.path.ends_with("audio-p3.m4a"));
        assert_eq!(
            fs::read_dir(picture.path.parent().unwrap())
                .unwrap()
                .count(),
            3
        );
        compare(&path, picture, true, 0);
        for track in [flac, other] {
            cached(track, ExpectedMediaKind::Audio);
            compare(&path, track, false, 0);
        }
    }
    for name in [
        "aac-fault-preroll.mp4",
        "aac-fault-first.mp4",
        "aac-fault-second.mp4",
        "aac-fault-erased-start.mp4",
        "aac-fault-erased-pair.mp4",
        "aac-fault-prefix-pair.mp4",
        "aac-fault-close.mp4",
        "aac-fault-frequent.mp4",
        "aac-fault-drift.mkv",
    ] {
        let failure = split(name, &[1]).unwrap_err();
        assert_eq!(failure.error, LocalError::InvalidMedia, "{name}");
        assert_eq!(failure.rejected_audio[0].number, 1);
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    }
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn cap_synthetic_lead_and_keep_the_boundary_inclusive() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    let split = |name: &str| {
        let file = File::open(dir.join(name)).unwrap();
        backend.split_local_video_detailed(
            input(&file),
            &SplitRequest::new(Some(0), &[1], &scratch, LIMIT),
            &NEVER,
            &LocalProgress::default(),
        )
    };
    {
        let group = split("prefix-600000.mkv").unwrap();
        let audio = &group.files()[1];
        assert_eq!(audio.source_start_us, 600_000_000);
        assert_eq!(audio.start_us, 0);
        assert!(audio.duration_us > 600_000_000);
    }
    let late = split("prefix-600001.mkv").unwrap_err();
    assert_eq!(late.error, LocalError::UnsupportedLayout);
    assert_eq!(
        late.rejected_audio,
        [RejectedAudio {
            stream_index: 1,
            number: 1,
            reason: late.error
        }]
    );
    let video = split("excessive-picture.mkv").unwrap_err();
    assert_eq!(video.error, LocalError::UnsupportedLayout);
    assert!(video.rejected_audio.is_empty());
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn alignment_accepts_different_estimates_but_not_a_changed_stream_table() {
    let (backend, dir) = setup();
    let file = File::open(dir.join("avc-all.mp4")).unwrap();
    let scratch = new_directory();
    let request = SplitRequest::new(Some(0), &[], &scratch, LIMIT);
    let mut expected = backend
        .probe_local_video(input(&file), &NEVER, &LocalProgress::default())
        .unwrap();
    let split = |probe: &LocalVideo| {
        backend
            .split_matching_video(
                input(&file),
                &request,
                &NEVER,
                &LocalProgress::default(),
                Some(probe),
            )
            .unwrap()
    };
    expected.duration_us = expected.duration_us.map(|d| d + 1);
    expected.start_time_us = Some(-1);
    let picture = &mut expected.tracks[0].stream;
    picture.duration_us = None;
    picture.start_time_us = Some(1);
    picture.bit_rate_bps = Some(7);
    let output = split(&expected).unwrap();
    assert_eq!(output.files().len(), 1);
    assert_eq!(output.files()[0].start_us, 0);
    drop(output);
    for change in ["container", "kind", "codec", "title", "removed"] {
        let mut different = expected.clone();
        match change {
            "container" => different.container = Container::Matroska,
            "kind" => different.tracks[0].stream.media_type = StreamType::Audio,
            "codec" => different.tracks[0].stream.codec_name = Some("hevc".into()),
            // The request selects only video. The unselected audio rows
            // still belong to the admitted table.
            "title" => different.tracks[1].title = Some("different".into()),
            _ => {
                different.tracks.pop();
            }
        }
        assert!(split(&different).is_none(), "{change}");
        assert!(fs::read_dir(&scratch).unwrap().next().is_none());
    }
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn verify_reopened_start_packet_count_and_bytes_independently() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    let file = File::open(dir.join("avc.mp4")).unwrap();
    let progress = LocalProgress::default();
    let call = native::Call::new(input(&file), &NEVER, &progress, LIMIT);
    let api = native::Api::load(&backend).unwrap();
    let (media, starts) = api.measure(&call, 1).unwrap();
    let request = SplitRequest::new(Some(0), &[], &scratch, LIMIT);
    let mut tracks = media.select(&request, &starts, 0).unwrap();
    // Bypass Rust's lead policy to exercise the independent C limit.
    {
        let mut excessive = StagedTracks::new(&scratch).unwrap();
        let output = excessive.create(&tracks[0].name).unwrap();
        tracks[0].lead_us = 600_000_001;
        assert_eq!(
            api.split(&call, &tracks, vec![output]).err(),
            Some(LocalError::UnsupportedLayout)
        );
        tracks[0].lead_us = 0;
    }
    let mut source = StagedTracks::new(&scratch).unwrap();
    let output = source.create(&tracks[0].name).unwrap();
    let summary = api.split(&call, &tracks, vec![output]).unwrap()[0];
    let check = |summary, position: &std::path::Path| {
        let mut group = StagedTracks::new(&scratch).unwrap();
        let mut output = group.create(&tracks[0].name).unwrap();
        std::io::copy(&mut File::open(position).unwrap(), &mut output).unwrap();
        drop(output);
        group.verify(&backend, 0, &tracks[0], summary, &NEVER)
    };
    source
        .verify(&backend, 0, &tracks[0], summary, &NEVER)
        .unwrap();
    let path = &source.files()[0].path;
    assert_eq!(check(summary, path), Ok(()));
    assert_eq!(
        check(summary, &dir.join("nonzero-picture.mp4")),
        Err(LocalError::UnsupportedLayout)
    );
    assert_eq!(
        check(
            native::Summary {
                start_us: 1,
                ..summary
            },
            path
        ),
        Err(LocalError::UnsupportedLayout)
    );
    for changed in [
        native::Summary {
            packets: summary.packets + 1,
            ..summary
        },
        native::Summary {
            payload_bytes: summary.payload_bytes + 1,
            ..summary
        },
    ] {
        assert_eq!(check(changed, path), Err(LocalError::InvalidMedia));
    }
    drop(source);
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn metadata_slice_and_preflight_errors() {
    let (backend, dir) = setup();
    let progress = LocalProgress::default();
    let probe = |file: &File| backend.probe_local_video(input(file), &NEVER, &progress);
    let source = dir.join("双轨 日本語 🎤.mkv");
    let original = fs::read(&source).unwrap();
    let f = File::open(&source).unwrap();
    let actual = probe(&f).unwrap();
    assert_eq!(actual.container, Container::Matroska);
    assert_eq!(actual.tracks.len(), 5);
    assert_eq!(actual.decision.video, Some(0));
    assert_eq!(actual.tracks[1].title.as_deref(), Some("伴奏 🎤"));
    assert_eq!(actual.tracks[1].language.as_deref(), Some("zho"));
    assert_eq!(actual.tracks[2].title.as_deref(), Some("歌声"));
    assert_eq!(actual.tracks[2].language.as_deref(), Some("jpn"));
    assert!(!actual.tracks[1].is_default && actual.tracks[2].is_default);
    assert_eq!(actual.tracks[3].stream.media_type, StreamType::Subtitle);
    assert!(
        actual.tracks[4].attached_picture
            || actual.tracks[4].stream.media_type == StreamType::Attachment
    );
    let wrong = File::open(dir.join("wrong.mov")).unwrap();
    assert_eq!(actual, probe(&wrong).unwrap());
    let slice = File::open(dir.join("slice.bin")).unwrap();
    let view = LocalInput::new(&slice, 913, original.len() as u64).unwrap();
    assert_eq!(
        actual,
        backend.probe_local_video(view, &NEVER, &progress).unwrap()
    );
    assert!(probe(&slice).is_err());
    let scratch = new_directory();
    let split = |video, audio: &[u32], size, cancel: &AtomicBool| {
        backend.split_local_video(
            view,
            &SplitRequest::new(video, audio, &scratch, size),
            cancel,
            &LocalProgress::default(),
        )
    };
    {
        let group = split(Some(0), &[2, 1], LIMIT, &NEVER).unwrap();
        for (i, (name, kind)) in [
            ("video-p1.mp4", ExpectedMediaKind::Video),
            ("audio-p2.m4a", ExpectedMediaKind::Audio),
            ("audio-p1.m4a", ExpectedMediaKind::Audio),
        ]
        .iter()
        .enumerate()
        {
            let track = &group.files()[i];
            assert!(track.path.ends_with(name));
            cached(track, *kind);
            compare(&source, track, i == 0, 0);
        }
        let total = group.files().iter().map(|f| f.file_bytes).sum::<u64>();
        assert_eq!(
            split(Some(0), &[2, 1], total - 1, &NEVER).unwrap_err(),
            LocalError::SizeLimit
        );
    }
    for (video, audio) in [
        (None, &[][..]),
        (Some(3), &[]),
        (Some(4), &[]),
        (Some(0), &[1, 1]),
        (None, &[0]),
        (Some(5), &[1]),
    ] {
        assert_eq!(
            split(video, audio, LIMIT, &NEVER).unwrap_err(),
            LocalError::InvalidRequest
        );
    }
    let stop = AtomicBool::new(true);
    assert_eq!(
        split(Some(0), &[1], LIMIT, &stop).unwrap_err(),
        LocalError::Cancelled
    );
    assert_eq!(
        backend
            .probe_local_video(view, &stop, &progress)
            .unwrap_err(),
        LocalError::Cancelled
    );
    assert_eq!(
        backend
            .local_video_thumbnail(view, 0, &stop, &progress)
            .unwrap_err(),
        LocalError::Cancelled
    );
    assert!(
        backend
            .local_video_thumbnail(view, 0, &NEVER, &progress)
            .unwrap()
            .is_some()
    );
    let partial = File::open(dir.join("partial.mkv")).unwrap();
    let inspect = probe(&partial).unwrap();
    assert_eq!(inspect.decision.playback, Playback::LocalAndCast);
    assert_eq!(inspect.decision.audio[0].action, AudioAction::Unavailable);
    assert_eq!(
        backend
            .split_local_video(
                input(&partial),
                &SplitRequest::new(None, &[1], &scratch, LIMIT),
                &NEVER,
                &progress
            )
            .unwrap_err(),
        LocalError::UnsupportedCodec
    );
    {
        let single = backend
            .split_local_video(
                input(&partial),
                &SplitRequest::new(None, &[2], &scratch, LIMIT),
                &NEVER,
                &progress,
            )
            .unwrap();
        assert_eq!(single.files().len(), 1);
        assert!(single.files()[0].path.ends_with("audio-p2.m4a"));
    }
    for (name, why) in [
        ("no-audio.mkv", policy::Unsupported::NoUsableAudio),
        ("unsupported.mp4", policy::Unsupported::VideoCodec),
    ] {
        let file = File::open(dir.join(name)).unwrap();
        assert_eq!(
            probe(&file).unwrap().decision.playback,
            Playback::Unsupported(why)
        );
    }
    for (name, video, audio) in [
        ("junk.mp4", Some(0), &[][..]),
        ("truncated-fast.mp4", Some(0), &[]),
        ("truncated-late-flac.mkv", None, &[1]),
        ("truncated-avc-aac.flv", None, &[1]),
        ("damaged.mkv", Some(0), &[1]),
    ] {
        let file = File::open(dir.join(name)).unwrap();
        let result = backend.split_local_video(
            input(&file),
            &SplitRequest::new(video, audio, &scratch, LIMIT),
            &NEVER,
            &progress,
        );
        assert!(
            matches!(
                result,
                Err(LocalError::InvalidMedia
                    | LocalError::UnsupportedFormat
                    | LocalError::UnsupportedLayout)
            ),
            "{name} => {result:?}"
        );
    }
    assert_eq!(fs::read(&source).unwrap(), original);
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn selected_picture_vfr_rotation_and_midpoint() {
    let (backend, dir) = setup();
    let progress = LocalProgress::default();
    let thumbnail = |name: &str| {
        let file = File::open(dir.join(name)).unwrap();
        backend
            .local_video_thumbnail(input(&file), 0, &NEVER, &progress)
            .unwrap()
    };
    let mid = thumbnail("middle.mkv").unwrap();
    assert!(mid.jpeg.len() <= 24 * 1024 && mid.pts_us <= 1_000_000 && mid.end_us > 1_000_000);
    assert_eq!((mid.width, mid.height), (320, 180));
    let jpeg = image::load_from_memory(&mid.jpeg).unwrap().to_rgb8();
    let [r, g, b] = jpeg.get_pixel(160, 90).0;
    assert!(r < 25 && g > 220 && b < 25);
    assert!(
        !mid.jpeg
            .windows(b"discard-this-tag".len())
            .any(|s| s == b"discard-this-tag")
    );
    let rotated = thumbnail("rotated.mp4").unwrap();
    assert_eq!((rotated.width, rotated.height), (180, 320));
    assert!(thumbnail("unsupported.mp4").is_none());
    for name in [
        "vfr.mkv",
        "rotated.mp4",
        "cover-budget-wide.mp4",
        "cover-budget-long-gop.mp4",
    ] {
        let source = dir.join(name);
        let file = File::open(&source).unwrap();
        let source_info = backend
            .probe_local_video(input(&file), &NEVER, &progress)
            .unwrap();
        if name.starts_with("cover-budget-") {
            if name == "cover-budget-long-gop.mp4" {
                let key = thumbnail(name).unwrap();
                assert_eq!((key.pts_us, key.end_us), (15_000_000, 15_040_000));
                let rgb = image::load_from_memory(&key.jpeg).unwrap().to_rgb8();
                let [r, g, b] = rgb.get_pixel(48, 32).0;
                assert!(r < 25 && g < 25 && b > 220);
            } else {
                assert!(thumbnail(name).is_none(), "{name}");
            }
            assert!(!matches!(
                source_info.decision.playback,
                Playback::Unsupported(_)
            ));
        }
        if name == "rotated.mp4" {
            assert_eq!(source_info.tracks[0].rotation_deg, 90);
            assert!(source_info.tracks[2].attached_picture);
        }
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[1], &dir, LIMIT),
                &NEVER,
                &progress,
            )
            .unwrap();
        let picture = &group.files()[0];
        cached(picture, ExpectedMediaKind::Video);
        compare(&source, picture, true, 0);
        let copy = File::open(&picture.path).unwrap();
        let info = backend
            .probe_local_video(input(&copy), &NEVER, &progress)
            .unwrap();
        assert_eq!(
            info.tracks[0].rotation_deg,
            source_info.tracks[0].rotation_deg
        );
    }
}

fn pcm_onset(pcm: &mut LocalPcm) -> i64 {
    let mut block = [0.0; 960];
    for start in (0..480_000).step_by(480) {
        assert!(
            pcm.read(start, 0.0, &mut block),
            "LocalPcm read failed at {start}"
        );
        if let Some(i) = block.iter().position(|s| s.abs() > 0.02) {
            return (start + (i / 2) as i64) * 1_000_000 / 48000;
        }
    }
    panic!("no tone in ten seconds");
}

fn pcm_restarts(path: &Path) -> [i64; 3] {
    let mut pcm = LocalPcm::open(
        &env("BILIKARA_TEST_LIBAV_COMPANION"),
        File::open(path).unwrap(),
    )
    .unwrap();
    let first = pcm_onset(&mut pcm);
    let mut block = [0.0; 960];
    assert!(pcm.read(72000, 0.0, &mut block));
    let seek = pcm_onset(&mut pcm);
    drop(pcm);
    let mut replay = LocalPcm::open(
        &env("BILIKARA_TEST_LIBAV_COMPANION"),
        File::open(path).unwrap(),
    )
    .unwrap();
    [first, seek, pcm_onset(&mut replay)]
}

#[test]
#[ignore = "requires the local video fixtures and the existing native playback companion"]
fn start_offsets_after_cache_and_pcm() {
    let (backend, dir) = setup();
    for (direction, expected_us) in [("early", -400_000_i64), ("late", 400_000), ("global", 0)] {
        for (codec, convert) in [
            ("flac", false),
            ("flac", true),
            ("aac", false),
            ("ac3", false),
        ] {
            let name = format!("{direction}-{codec}.mkv");
            let source = dir.join(&name);
            let file = File::open(&source).unwrap();
            let mut request = SplitRequest::new(Some(0), &[1], &dir, LIMIT);
            request.flac_to_aac = convert;
            let group = backend
                .split_local_video(input(&file), &request, &NEVER, &LocalProgress::default())
                .unwrap();
            let video = &group.files()[0];
            let audio = &group.files()[1];
            let copy = !convert && (codec == "aac" || (codec == "flac" && expected_us <= 0));
            assert_eq!(audio.codec, if copy { codec } else { "aac" });
            cached(video, ExpectedMediaKind::Video);
            cached(audio, ExpectedMediaKind::Audio);
            for track in [video, audio] {
                let meta = backend.probe_metadata(&track.path, &NEVER).unwrap();
                assert_eq!(meta.streams[0].start_time_us, Some(0));
                assert_eq!(track.start_us, 0);
            }
            let before = audio.source_start_us - video.source_start_us;
            assert!(before.abs_diff(expected_us) <= 1000);
            if direction == "global" {
                assert_eq!(video.source_start_us, 1_000_000);
            }
            compare(&source, video, true, (-expected_us).max(0));
            if copy {
                compare(&source, audio, false, 0);
            }
            if convert {
                assert!(
                    backend
                        .integrated_loudness(&audio.path, &NEVER)
                        .unwrap()
                        .valid()
                );
                #[cfg(feature = "portable-loudness")]
                assert!(
                    crate::portable_loudness::analyze(&audio.path, &NEVER)
                        .unwrap()
                        .valid()
                );
            }
            let pts = packet_hold(&video.path);
            let onsets = pcm_restarts(&audio.path);
            println!(
                "offset {name} -> {} source {before} hold {pts} PCM {onsets:?} us",
                audio.codec
            );
            for onset in onsets {
                assert!((onset - pts).abs_diff(expected_us) <= 12_000, "{name}");
            }
        }
    }
}

// The test pictures have 40 ms per frame. B-pictures are out of order
// in the packet stream. Measure the first two presentations.
fn packet_hold(path: &Path) -> i64 {
    let mut times: Vec<_> = packets(path, 0)
        .iter()
        .map(|p| (seconds(p, "pts_time") * 1e6).round() as i64)
        .collect();
    times.sort_unstable();
    assert_eq!(times[0], 0);
    times[1] - 40_000
}

/// The pictures before the cut are there, their sound is silent, and both
/// stay together. ffmpeg -ss -c copy and the usual cutters write such files.
#[test]
#[ignore = "requires the local video fixtures"]
fn a_clip_that_was_cut_without_encoding_stays_in_step() {
    let (backend, dir) = setup();
    let scratch = new_directory();
    for name in ["cut.mp4", "cut.mkv"] {
        let file = File::open(dir.join(name)).unwrap();
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[1], &scratch, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap();
        let [video, audio] = group.files() else {
            panic!()
        };
        assert_eq!(packet_hold(&video.path), 0);
        let lead = audio.source_start_us - video.source_start_us;
        println!("{name}: sound {lead} us after the picture");
        if name == "cut.mp4" {
            assert!(lead.abs_diff(6_500_000) < 50_000, "{lead}");
        }
        for onset in pcm_restarts(&audio.path) {
            assert!(onset.abs_diff(lead) < 12_000, "{name}: {onset}, not {lead}");
        }
    }
    fs::remove_dir(scratch).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn shared_origin_precedes_only_selected_streams() {
    let (backend, dir) = setup();
    let split = |name: &str, audio: &[u32]| {
        let file = File::open(dir.join(name)).unwrap();
        backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), audio, &dir, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap()
    };
    for (ms, expected) in [(10, 0), (11, 11_000), (400, 400_000)] {
        let group = split(&format!("global-late-{ms}.mkv"), &[1]);
        let [video, audio] = group.files() else {
            panic!()
        };
        assert_eq!(video.source_start_us, 1_000_000);
        assert_eq!(audio.source_start_us, 1_000_000 + ms * 1000);
        assert_eq!(audio.codec, if ms == 10 { "flac" } else { "aac" });
        assert_eq!(packet_hold(&video.path), 0);
        for onset in pcm_restarts(&audio.path) {
            assert!(onset.abs_diff(expected) < 2_000);
        }
    }
    for (ids, hold, late) in [(&[2][..], 0, 400_000), (&[2, 1][..], 400_000, 800_000)] {
        let group = split("staggered.mkv", ids);
        let tracks = group.files();
        assert_eq!(packet_hold(&tracks[0].path), hold);
        for onset in pcm_restarts(&tracks[1].path) {
            assert!(onset.abs_diff(late) < 2_000);
        }
        if ids.len() == 2 {
            assert_eq!(tracks[2].codec, "flac");
            compare(&dir.join("staggered.mkv"), &tracks[2], false, 0);
        }
    }
    // The 10 ms video lead collapses only when the early FLAC is selected.
    // In that group, rounding the AAC up to 19 whole packets would put it
    // 15 ms late relative to the picture. Without FLAC, keep original AAC.
    for ids in [&[1, 2][..], &[2, 1][..], &[2][..]] {
        let name = "late-rounded.mkv";
        let group = split(name, ids);
        let tracks = group.files();
        let video = &tracks[0];
        assert_eq!(video.source_start_us, 10_000);
        assert_eq!(packet_hold(&video.path), 0);
        compare(&dir.join(name), video, true, 0);
        for track in &tracks[1..] {
            let expected = track.source_start_us - video.source_start_us;
            if track.stream_index == 1 || ids.len() == 1 {
                compare(&dir.join(name), track, false, 0);
            }
            let onsets = pcm_restarts(&track.path);
            println!(
                "group {ids:?} track {} source {expected} PCM {onsets:?} us",
                track.stream_index
            );
            for onset in onsets {
                assert!(onset.abs_diff(expected) <= 12_000);
            }
        }
    }
    for (ms, eligible) in [(3960, true), (3970, false), (5000, false), (12000, false)] {
        let name = format!("hold-{ms}.mkv");
        let file = File::open(dir.join(&name)).unwrap();
        let meta = backend
            .probe_local_video(input(&file), &NEVER, &LocalProgress::default())
            .unwrap();
        assert_eq!(meta.tracks[0].stream.raw_bit_depth, Some(8));
        let group = split(&name, &[1]);
        let video = &group.files()[0];
        assert_eq!(video.first_frame_duration_us, Some((ms + 40) * 1000));
        assert_eq!(video.max_frame_duration_us, video.first_frame_duration_us);
        assert_eq!(video.cast_eligible, eligible);
        assert_eq!(
            video.cast_block_reason.map(policy::CastBlockReason::code),
            (!eligible).then_some("frame_too_long")
        );
        // Compare the early decision with the unchanged full cast scan.
        let preflight = backend.cast_preflight(&video.path, &NEVER);
        if eligible {
            assert_eq!(preflight.unwrap().packets, video.packets);
        } else {
            assert!(matches!(
                preflight,
                Err(crate::experimental_libav::ProbeError::Media(error))
                    if error.kind == crate::MediaErrorKind::InvalidMedia
            ));
        }
        compare(&dir.join(name), video, true, ms * 1000);
        cached(video, ExpectedMediaKind::Video);
    }
}

#[test]
#[ignore = "requires the local video fixtures and development decoder"]
fn aac_edits_can_span_multiple_packets() {
    fn pcm(path: &Path) -> Vec<u8> {
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-map", "0:a:0", "-f", "f32le", "-"])
            .output()
            .unwrap();
        assert!(output.status.success() && !output.stdout.is_empty());
        output.stdout
    }
    let (backend, dir) = setup();
    for us in [5000, 22667, 43333] {
        let source = dir.join(format!("edit-{us}.mp4"));
        let file = File::open(&source).unwrap();
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[1], &dir, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap();
        let audio = &group.files()[1];
        assert_eq!(audio.source_start_us, 0);
        cached(audio, ExpectedMediaKind::Audio);
        compare(&source, audio, false, 0);
        assert!(pcm(&source) == pcm(&audio.path), "edit {us} us");
    }
}

#[test]
#[ignore = "requires the local video fixtures and PCM support"]
fn aac_empty_edit_then_preroll_does_not_expose_trimmed_samples() {
    let (backend, dir) = setup();
    for samples in [1024, 1264, 2112, 3104] {
        let source = dir.join(format!("late-edit-{samples}.mp4"));
        let file = File::open(&source).unwrap();
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[1], &dir, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap();
        let video = &group.files()[0];
        let audio = &group.files()[1];
        assert_eq!(audio.start_us, 0);
        assert_eq!(audio.source_start_us - video.source_start_us, 400_000);
        assert_eq!(audio.codec, "aac");
        cached(video, ExpectedMediaKind::Video);
        cached(audio, ExpectedMediaKind::Audio);
        compare(&source, video, true, 0);
        let measured = pcm_restarts(&audio.path);
        println!("AAC delay and trim {samples} {measured:?} us");
        for onset in measured {
            assert!(
                onset.abs_diff(400_000) < 1_000,
                "trim {samples} onset {onset}"
            );
        }
    }
}

#[test]
#[ignore = "requires the local video fixtures and PCM support"]
fn stereo_flac_keeps_high_sample_rates_and_depth() {
    let (backend, dir) = setup();
    for rate in [44100, 96000, 192000] {
        let source = dir.join(format!("flac-24-{rate}.mkv"));
        let file = File::open(&source).unwrap();
        let group = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(None, &[1], &dir, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap();
        let audio = &group.files()[0];
        assert_eq!(audio.codec, "flac");
        cached(audio, ExpectedMediaKind::Audio);
        let meta = backend.probe_metadata(&audio.path, &NEVER).unwrap();
        assert_eq!(meta.streams[0].sample_rate_hz, Some(rate));
        assert_eq!(meta.streams[0].raw_bit_depth, Some(24));
        assert_eq!(meta.streams[0].channel_count, Some(2));
        compare(&source, audio, false, 0);
        assert!(
            backend
                .integrated_loudness(&audio.path, &NEVER)
                .unwrap()
                .valid()
        );
        #[cfg(feature = "portable-loudness")]
        assert!(
            crate::portable_loudness::analyze(&audio.path, &NEVER)
                .unwrap()
                .valid()
        );
        for onset in pcm_restarts(&audio.path) {
            assert!(onset.abs() < 1_000);
        }
    }
}

#[test]
#[ignore = "requires the local video fixtures and PCM support"]
fn aac_silence_depends_on_rate_and_channel_layout() {
    let (backend, dir) = setup();
    for (rate, channels, copy) in [(44100, 1, true), (16000, 1, false), (48000, 6, false)] {
        for ext in ["mkv", "mp4", "mov", "flv"] {
            let name = format!("late-aac-{rate}-{channels}.{ext}");
            let source = dir.join(&name);
            let file = File::open(&source).unwrap();
            let group = backend
                .split_local_video(
                    input(&file),
                    &SplitRequest::new(Some(0), &[1], &dir, LIMIT),
                    &NEVER,
                    &LocalProgress::default(),
                )
                .unwrap_or_else(|e| panic!("{name} {e}"));
            let audio = &group.files()[1];
            let meta = backend.probe_metadata(&audio.path, &NEVER).unwrap();
            let stream = &meta.streams[0];
            assert_eq!(stream.sample_rate_hz, Some(if copy { rate } else { 48000 }));
            assert_eq!(stream.channel_count, Some(channels.min(2)));
            cached(audio, ExpectedMediaKind::Audio);
            if copy {
                compare(&source, audio, false, 0);
            }
            let measured = pcm_restarts(&audio.path);
            println!("AAC {name} {measured:?} us");
            for onset in measured {
                assert!(onset.abs_diff(400_000) <= 12_000, "{name} onset {onset}");
            }
        }
    }
}

// Decode the final AAC to floating point without a channel or rate override.
// Integer output could hide a saturated mix. Measure away from AAC transients.
fn check_stereo_mix(path: &Path, name: &str) -> i64 {
    let result = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-f", "f32le", "-"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{name}");
    let pcm: Vec<_> = result
        .stdout
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
        .collect();
    assert!(pcm.iter().all(|s| s.is_finite() && s.abs() < 1.0), "{name}");
    let peak = pcm.iter().fold(0.0_f32, |v, s| v.max(s.abs()));
    assert!((0.90..1.0).contains(&peak), "{name} peak={peak}");
    let start = pcm
        .chunks_exact(2)
        .position(|frame| frame.iter().any(|s| s.abs() > 0.02))
        .expect("missing left tone");
    let rms = |i: usize, c: usize| {
        let pos = start + 14_400 * i + 3360;
        (pcm[pos * 2..(pos + 7680) * 2]
            .chunks_exact(2)
            .map(|frame| f64::from(frame[c]).powi(2))
            .sum::<f64>()
            / 7680.0)
            .sqrt()
    };
    let levels: [[f64; 2]; 7] = std::array::from_fn(|i| [rms(i, 0), rms(i, 1)]);
    let front = (levels[0][0] + levels[1][1]) * 0.5;
    assert!((0.17..0.21).contains(&front), "{name}: {front}");
    let gain = std::f64::consts::FRAC_1_SQRT_2;
    for (i, expected) in [
        [1.0, 0.0],
        [0.0, 1.0],
        [gain, gain],
        [0.0, 0.0],
        [gain, 0.0],
        [0.0, gain],
    ]
    .iter()
    .enumerate()
    {
        for (value, weight) in levels[i].iter().zip(expected) {
            assert!((value / front - weight).abs() < 0.025, "{name} {levels:?}");
        }
    }
    assert!(levels[6].iter().all(|v| (0.60..0.69).contains(v)), "{name}");
    println!("mix {name} peak={peak:.6} levels={levels:.6?}");
    start as i64 * 1_000_000 / 48_000
}

#[test]
#[ignore = "requires the local video fixtures, PCM support and the independent decoder"]
fn surround_solo_channels_peak_and_alignment() {
    let (backend, dir) = setup();
    for codec in ["flac", "aac", "ac3", "eac3", "opus"] {
        for (direction, expected) in [("early", -400_000_i64), ("late", 400_000), ("global", 0)] {
            let name = format!("surround-{direction}-{codec}.mkv");
            let source = dir.join(&name);
            let file = File::open(&source).unwrap();
            let facts = backend
                .probe_local_video(input(&file), &NEVER, &LocalProgress::default())
                .unwrap();
            assert_eq!(facts.tracks[1].stream.channel_count, Some(6));
            assert_eq!(facts.decision.audio[0].action, AudioAction::EncodeAac);
            let group = backend
                .split_local_video(
                    input(&file),
                    &SplitRequest::new(Some(0), &[1], &dir, LIMIT),
                    &NEVER,
                    &LocalProgress::default(),
                )
                .unwrap();
            let video = &group.files()[0];
            let audio = &group.files()[1];
            assert_eq!(video.channel_count, None);
            assert_eq!(audio.channel_count, Some(2));
            assert_eq!(audio.codec, "aac");
            assert_eq!((audio.start_us, video.start_us), (0, 0));
            let before = audio.source_start_us - video.source_start_us;
            assert!(before.abs_diff(expected) <= 1000, "{name} {before}");
            cached(video, ExpectedMediaKind::Video);
            cached(audio, ExpectedMediaKind::Audio);
            let hold = packet_hold(&video.path);
            compare(&source, video, true, hold);
            let onset = check_stereo_mix(&audio.path, &name);
            let actual = pcm_restarts(&audio.path);
            println!(
                "mix-offset {name} source={before} hold={hold} pcm={actual:?} independent={onset}"
            );
            for t in actual.into_iter().chain([onset]) {
                assert!((t - hold).abs_diff(expected) <= 12_000, "{name} {t} {hold}");
            }
            assert!(
                backend
                    .integrated_loudness(&audio.path, &NEVER)
                    .unwrap()
                    .valid()
            );
            #[cfg(feature = "portable-loudness")]
            assert!(
                crate::portable_loudness::analyze(&audio.path, &NEVER)
                    .unwrap()
                    .valid()
            );
        }
    }
}

// The existing preview accepts MOV/FLAC only. Decode the cast TS and MP4
// with the development tools, including their actual first decoded PTS.
fn decoded_offsets(path: &Path, video: bool) -> (i64, i64) {
    let frames = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_frames",
            "-show_entries",
            "frame=media_type,best_effort_timestamp_time",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(frames.status.success());
    let report: Value = serde_json::from_slice(&frames.stdout).unwrap();
    let starts = |kind: &str| {
        report["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["media_type"] == kind)
            .map(|f| (seconds(f, "best_effort_timestamp_time") * 1e6).round() as i64)
            .collect::<Vec<_>>()
    };
    let sound = starts("audio");
    let picture = starts("video");
    let pcm = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "f32le", "-",
        ])
        .output()
        .unwrap();
    assert!(pcm.status.success());
    let onset = pcm
        .stdout
        .chunks_exact(4)
        .position(|b| f32::from_le_bytes(b.try_into().unwrap()).abs() > 0.02)
        .expect("decoded tone") as i64
        * 1_000_000
        / 48000;
    if video {
        (
            sound[0] + onset - picture[0],
            picture[1] - picture[0] - 40_000,
        )
    } else {
        (sound[0] + onset, 0)
    }
}

#[test]
#[ignore = "requires the local video fixtures and cast, PCM and ear capabilities"]
fn flac_mp4_consumers() {
    let (backend, dir) = setup();
    let root = new_directory();
    {
        let cast = CastSession::new(&root, LIMIT).unwrap();
        let ear = CastSession::new_ear(&root, LIMIT).unwrap();
        for (direction, expected) in [("early", -400_000_i64), ("late", 400_000), ("global", 0)] {
            let ordinary = ["flac", "aac", "ac3"].map(|codec| format!("{direction}-{codec}.mkv"));
            let surround = ["flac", "aac", "ac3", "eac3", "opus"]
                .map(|codec| format!("surround-{direction}-{codec}.mkv"));
            for name in ordinary.into_iter().chain(surround) {
                let file = File::open(dir.join(&name)).unwrap();
                let group = backend
                    .split_local_video(
                        input(&file),
                        &SplitRequest::new(Some(0), &[1], &root, LIMIT),
                        &NEVER,
                        &LocalProgress::default(),
                    )
                    .unwrap();
                let video = &group.files()[0].path;
                let audio = &group.files()[1].path;
                let actual = &group.files()[1].codec;
                let staged_hold = packet_hold(video);
                // A 312-sample Opus pre-skip can leave a half-millisecond
                // lead, quantized once to the Matroska video clock.
                assert!(staged_hold.abs_diff((-expected).max(0)) <= 1_000, "{name}");
                let loud = backend.integrated_loudness(audio, &NEVER).unwrap();
                assert!(loud.valid() && &loud.codec == actual);
                let repeat = backend.integrated_loudness(audio, &NEVER).unwrap();
                assert_eq!(loud.duration_seconds, repeat.duration_seconds);
                assert_eq!(loud.integrated_lufs, repeat.integrated_lufs);
                #[cfg(feature = "portable-loudness")]
                {
                    let portable = crate::portable_loudness::analyze(audio, &NEVER).unwrap();
                    assert!(portable.valid() && &portable.codec == actual);
                    println!(
                        "portable {name} -> {actual} {:.3} LUFS {:.3}s",
                        portable.integrated_lufs, portable.duration_seconds,
                    );
                }
                let monitor = ear.ear_audio(&backend, audio, &NEVER, &|| false).unwrap();
                assert!(monitor.summary.frames > 0 && monitor.summary.packets > 0);
                let facts = backend.probe_metadata(monitor.path(), &NEVER).unwrap();
                assert_eq!(facts.streams.len(), 1);
                assert_eq!(facts.streams[0].codec_name.as_deref(), Some("aac"));
                let (tone, _) = decoded_offsets(monitor.path(), false);
                for onset in pcm_restarts(monitor.path()).into_iter().chain([tone]) {
                    assert!(
                        onset.abs_diff(expected.max(0)) <= 12_000,
                        "{name} ear {onset}"
                    );
                }
                println!(
                    "monitor {name} -> {actual} loudness {:.3} LUFS {:.3}s frames {} onset {tone} us",
                    loud.integrated_lufs, loud.duration_seconds, monitor.summary.frames,
                );
                for format in [CastFormat::Mp4, CastFormat::Ts] {
                    let mux = cast
                        .mux(
                            &backend,
                            &CastInputs {
                                video,
                                audio,
                                start_us: 0,
                            },
                            format,
                            &NEVER,
                        )
                        .unwrap();
                    assert!(mux.summary.packets > 0);
                    if actual == "flac" {
                        assert!(mux.summary.audio_transcoded);
                    }
                    let (onset, hold) = decoded_offsets(mux.path(), true);
                    let delta = onset - hold;
                    println!(
                        "cast {name} {format:?} onset {onset} hold {hold} delta {delta} target {expected} us"
                    );
                    assert!(
                        delta.abs_diff(expected) <= 12_000,
                        "{name} {format:?} {delta}"
                    );
                    assert_eq!(hold, staged_hold, "{name} {format:?}");
                }
            }
        }
    }
    for name in [".ear", ".cast"] {
        let path = root.join(name);
        // CastSession deliberately keeps its directory lock file on disk.
        // It and the two private roots were created inside this test.
        fs::remove_file(path.join(".lock")).unwrap();
        fs::remove_dir(&path).unwrap();
    }
    fs::remove_dir(root).unwrap();
}
#[cfg(windows)]
fn io_bytes() -> (u64, u64) {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessIoCounters, IO_COUNTERS,
    };
    let mut io = IO_COUNTERS::default();
    // SAFETY: the current-process pseudo-handle is valid and io is writable.
    assert_ne!(
        unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut io) },
        0
    );
    (io.ReadTransferCount, io.WriteTransferCount)
}

#[cfg(not(windows))]
fn io_bytes() -> (u64, u64) {
    (0, 0)
}

#[test]
#[ignore = "separate benchmark with fixture_local_video.mjs --bench and a dedicated staging directory"]
fn measure_split_and_cancel() {
    let (backend, _) = setup();
    let bench = env("BILIKARA_TEST_LOCAL_BENCH");
    let root = new_directory();
    let cancel = AtomicBool::new(false);
    let progress = LocalProgress::default();
    let request = SplitRequest::new(Some(0), &[1], &root, 2 << 30);
    let file = File::open(bench.join("60s.mkv")).unwrap();
    let finished = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !finished.load(Ordering::Acquire) {
                let stats = progress.snapshot();
                if stats.packets >= 100 && stats.bytes_written > 0 {
                    cancel.store(true, Ordering::Relaxed);
                    break;
                }
                std::thread::yield_now();
            }
        });
        let result = backend.split_local_video(input(&file), &request, &cancel, &progress);
        finished.store(true, Ordering::Release);
        assert_eq!(result.unwrap_err(), LocalError::Cancelled);
    });
    assert!(progress.snapshot().bytes_written > 0);
    assert!(fs::read_dir(&root).unwrap().next().is_none());
    for (name, video) in [
        ("60s", true),
        ("300MB", true),
        ("1GB", true),
        ("surround-300s", true),
        ("surround-300s", false),
    ] {
        let request = SplitRequest::new(video.then_some(0), &[1], &root, 2 << 30);
        let file = File::open(bench.join(format!("{name}.mkv"))).unwrap();
        for run in 1..=3 {
            let progress = LocalProgress::default();
            let (r, w) = io_bytes();
            let start = Instant::now();
            let group = backend
                .split_local_video(input(&file), &request, &NEVER, &progress)
                .unwrap();
            let elapsed = start.elapsed().as_secs_f64();
            let (r2, w2) = io_bytes();
            if name == "surround-300s" {
                let audio = group.files().last().unwrap();
                assert_eq!(audio.codec, "aac");
                assert_eq!(audio.channel_count, Some(2));
            }
            let extra = group.files().iter().map(|s| s.file_bytes).sum::<u64>();
            println!(
                "bench {name} video={video} #{run} {:.6}s input {} extra {} process_read {} process_write {} {:?}",
                elapsed,
                file.metadata().unwrap().len(),
                extra,
                r2 - r,
                w2 - w,
                progress.snapshot()
            );
        }
    }
    fs::remove_dir(root).unwrap();
}

#[test]
#[ignore = "requires the local video fixtures"]
fn custom_labels_and_nondefault_picture_selection() {
    let (backend, dir) = setup();
    let inspect = |name: &str| {
        let f = File::open(dir.join(name)).unwrap();
        backend.probe_local_video(input(&f), &NEVER, &LocalProgress::default())
    };
    assert_eq!(
        inspect("webm.mkv").unwrap_err(),
        LocalError::UnsupportedFormat
    );
    let album = inspect("cover-only.m4a").unwrap();
    assert_eq!(
        album.decision.playback,
        Playback::Unsupported(policy::Unsupported::NoVideo)
    );
    assert!(album.tracks.iter().any(|t| t.attached_picture));
    let tags = inspect("handler.mp4").unwrap();
    assert_eq!(tags.tracks[1].title.as_deref(), Some("专用音轨 🎤"));
    assert_eq!(tags.tracks[1].language.as_deref(), Some("jpn"));
    for stem in ["avc", "avc10", "hevc", "hevc10", "av1"] {
        let name = format!("{stem}-truehd.mp4");
        let meta = inspect(&name).unwrap();
        assert_eq!(meta.decision.audio[0].action, AudioAction::Unavailable);
        assert_eq!(
            meta.decision.playback,
            Playback::Unsupported(policy::Unsupported::NoUsableAudio)
        );
        let source = dir.join(&name);
        let file = File::open(&source).unwrap();
        let picture = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(0), &[], &dir, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap();
        cached(&picture.files()[0], ExpectedMediaKind::Video);
        compare(&source, &picture.files()[0], true, 0);
    }
    let dual = inspect("two-video.mkv").unwrap();
    assert_eq!(dual.decision.video, Some(1));
    let source = dir.join("two-video.mkv");
    let file = File::open(&source).unwrap();
    for (index, codec) in [(0, "h264"), (1, "hevc")] {
        let single = backend
            .split_local_video(
                input(&file),
                &SplitRequest::new(Some(index), &[], &dir, LIMIT),
                &NEVER,
                &LocalProgress::default(),
            )
            .unwrap();
        let copy = &single.files()[0];
        assert_eq!(copy.codec, codec);
        cached(copy, ExpectedMediaKind::Video);
        compare(&source, copy, true, 0);
        assert!(
            backend
                .local_video_thumbnail(input(&file), index, &NEVER, &LocalProgress::default())
                .unwrap()
                .is_some()
        );
    }
    let scratch = new_directory();
    let broken = File::open(dir.join("hole.mkv")).unwrap();
    let result = backend.split_local_video(
        input(&broken),
        &SplitRequest::new(Some(0), &[1], &scratch, LIMIT),
        &NEVER,
        &LocalProgress::default(),
    );
    assert_eq!(result.unwrap_err(), LocalError::UnsupportedLayout);
    fs::remove_dir(scratch).unwrap();
}
