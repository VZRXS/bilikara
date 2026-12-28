// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A durl is one complete presentation, possibly split into consecutive files.
//! Resolve before transfer, then copy one elementary stream into private scratch.
//! Only ordinary normalized tracks can reach cache publication.
use super::*;
use crate::MediaErrorKind;
use crate::bilibili_service::{BilibiliDashResult, Durl};
use crate::experimental_libav::{CopyProfile, CopyRemuxRequest, LibavMetadataProbe, ProbeError};

pub(crate) fn needs_extraction(dash: &BilibiliDashResult, kind: ExpectedMediaKind) -> bool {
    match kind {
        ExpectedMediaKind::Audio => {
            dash.audio.is_empty() && dash.flac.is_none() && dash.dolby.is_none()
        }
        // The compatibility projection also exposes durl pieces as ordered video entries.
        ExpectedMediaKind::Video => {
            dash.durl.is_some() && dash.video.iter().all(|stream| stream.order.is_some())
        }
    }
}

fn failure(track: &TrackSpec, code: &str, detail: &str) -> CacheRuntimeError {
    CacheRuntimeError::new(code, format!("P{} [{code}] {detail}", track.page.page))
}

fn choose(first: Option<Durl>, alternative: impl FnOnce() -> Option<Durl>) -> Option<Durl> {
    if matches!(first, Some(Durl::Single { mp4: true, .. })) {
        return first;
    }
    [first, alternative()]
        .into_iter()
        .flatten()
        .min_by_key(|candidate| match candidate {
            Durl::Single { mp4, bytes, .. } => (false, !mp4, bytes.unwrap_or(u64::MAX)),
            Durl::Segmented => (true, true, u64::MAX),
        })
}

pub(super) fn resolve(
    track: &TrackSpec,
    first: Option<Durl>,
    cancel: &AtomicBool,
    alternative: impl FnOnce() -> Result<Option<Durl>, CacheRuntimeError>,
) -> Result<ResolvedTrack, CacheRuntimeError> {
    let check = || {
        if cancel.load(Ordering::Acquire) {
            Err(CacheRuntimeError::new("cancelled", "cache cancelled"))
        } else {
            Ok(())
        }
    };
    check()?;
    let selected = match first {
        // Without a usable original, a transient playurl failure must retry.
        None => match alternative() {
            Err(error)
                if error.kind == "content_no_media" && track.kind == ExpectedMediaKind::Audio =>
            {
                None
            }
            result => result?,
        },
        Some(source @ Durl::Single { mp4: true, .. }) => Some(source),
        Some(source) => {
            let fallback = match alternative() {
                Err(e)
                    if bilikara_rust::content_gate::Block::from_code(&e.kind)
                        .is_some_and(|block| block.confirms_restriction()) =>
                {
                    return Err(e);
                }
                result => result.ok().flatten(),
            };
            choose(Some(source), || fallback)
        }
    };
    check()?;
    let stream = match selected {
        Some(Durl::Single { stream, .. }) => *stream,
        Some(Durl::Segmented) => {
            return Err(failure(track, "durl_segmented", "暂不支持分段视频提取"));
        }
        None => {
            return Err(failure(
                track,
                "durl_missing",
                "没有独立音轨，也没有可提取的整段视频",
            ));
        }
    };
    let lib = crate::media_routing::durl_companion()
        .ok_or_else(|| failure(track, "durl_unavailable", "当前主机不支持从整段视频提取"))?;
    Ok(ResolvedTrack {
        stream,
        extraction: Some(Box::new(lib)),
    })
}

pub(super) fn extract_and_normalize(
    lib: &LibavMetadataProbe,
    job: &CacheJobSpec,
    track: &TrackSpec,
    raw: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<MediaProbe, CacheRuntimeError> {
    let extracted = raw.with_extension("extracted.mp4");
    let request = CopyRemuxRequest {
        source: raw,
        destination: &extracted,
        expected_kind: track.kind,
    };
    lib.copy_profile(&request, CopyProfile::Durl, cancel)
        .map_err(|error| {
            append_log(&job.log_file, &format!("{} extraction: {error}", track.key));
            match error {
                ProbeError::Cancelled => CacheRuntimeError::new("cancelled", "cache cancelled"),
                ProbeError::Unavailable(_) | ProbeError::NegotiationFailed(_) => {
                    failure(track, "durl_unavailable", "当前主机不支持从整段视频提取")
                }
                ProbeError::Media(e) if e.kind == MediaErrorKind::MediaContractViolation => {
                    failure(track, "durl_stream", "整段视频缺少所选流或有多条同类流")
                }
                ProbeError::UnsupportedFormat(_) => {
                    failure(track, "durl_format", "仅支持 FLV 或 MP4 整段视频")
                }
                ProbeError::Media(e) if e.kind == MediaErrorKind::UnsupportedCodec => {
                    failure(track, "durl_codec", "仅支持提取 AAC 音频或 AVC 视频")
                }
                ProbeError::Media(e) if e.kind == MediaErrorKind::UnsupportedContainerLayout => {
                    failure(track, "durl_timing", "时间戳或编码配置不受支持")
                }
                ProbeError::Media(e) if e.kind == MediaErrorKind::Io => {
                    failure(track, "durl_io", "提取时无法读写文件")
                }
                _ => failure(track, "durl_invalid", "整段视频未通过提取校验"),
            }
        })?;
    let result = normalize_track(job, track, &extracted, destination, cancel);
    let _ = fs::remove_file(extracted);
    result.map_err(|mut error| {
        if error.kind != "cancelled" {
            append_log(&job.log_file, &error.message);
            error.message =
                failure(track, "durl_normalize", "提取后音轨或视频未通过标准化校验").message;
        }
        error
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bilibili_service::parse_playurl_payload;

    fn streams(data: Value) -> BilibiliDashResult {
        parse_playurl_payload(&json!({"code":0,"data":data})).unwrap()
    }

    #[test]
    fn durl_prefers_single_mp4_without_changing_dash_selection() {
        let flv =
            streams(json!({"format":"flv720","durl":[{"url":"https://test/a.flv","size":500}]}));
        assert!(needs_extraction(&flv, ExpectedMediaKind::Audio));
        assert!(needs_extraction(&flv, ExpectedMediaKind::Video));
        assert!(serde_json::to_value(&flv).unwrap().get("durl").is_none());
        let mp4 =
            streams(json!({"format":"mp4","durl":[{"url":"https://test/b","size":160}]})).durl;
        assert_eq!(choose(flv.durl, || mp4.clone()), mp4);
        assert_eq!(choose(mp4.clone(), || panic!("unnecessary request")), mp4);
        let dash = streams(
            json!({"dash":{"audio":[{"baseUrl":"https://test/dash","id":30280}]},"durl":[{"url":"https://test/combined"}]}),
        );
        let spec = crate::cache_runtime::tests::job(Path::new("unused"));
        let track = &track_specs(&spec).unwrap()[1];
        let selected = resolve_bilibili(&spec, track, dash, &AtomicBool::new(false), || {
            panic!("DASH must not request durl")
        })
        .unwrap();
        assert_eq!(selected.stream.url, "https://test/dash");
        assert!(selected.extraction.is_none());
    }

    #[test]
    fn content_gate_review_video_without_audio_keeps_durl_message() {
        let spec = crate::cache_runtime::tests::job(Path::new("unused"));
        let track = &track_specs(&spec).unwrap()[1];
        for backup in [
            Ok(None),
            Err(CacheRuntimeError::new("content_no_media", "empty")),
        ] {
            let dash =
                streams(json!({"dash":{"video":[{"baseUrl":"https://test/video","id":80}]}}));
            let error = resolve_bilibili(&spec, track, dash, &AtomicBool::new(false), || backup)
                .err()
                .unwrap();
            assert_eq!(error.kind, "durl_missing");
            assert!(error.message.contains("P1 [durl_missing]"));
            assert!(is_terminal_track_error(&error));
        }
    }

    #[test]
    fn content_gate_review_flv_survives_empty_fallback() {
        let spec = crate::cache_runtime::tests::job(Path::new("unused"));
        let track = &track_specs(&spec).unwrap()[1];
        for (kind, expected) in [
            ("content_no_media", "durl_unavailable"),
            ("content_preview", "content_preview"),
        ] {
            let original = streams(json!({"durl":[{"url":"https://test/full.flv"}]})).durl;
            let error = resolve(track, original, &AtomicBool::new(false), || {
                Err(CacheRuntimeError::new(kind, "fixture"))
            })
            .err()
            .unwrap();
            // No extraction companion in this fixture. Reaching that check proves the FLV survived.
            assert_eq!(error.kind, expected);
        }
    }

    #[test]
    fn durl_rejects_partial_segments_and_reports_page_and_unavailable() {
        let mut spec = crate::cache_runtime::tests::job(Path::new("unused"));
        spec.pages[0].page = 2;
        spec.video_page = 2;
        let track = &track_specs(&spec).unwrap()[1];
        let split = streams(json!({"durl":[{"url":"https://test/1"},{}]})).durl;
        assert_eq!(split, Some(Durl::Segmented));
        let cancelled = resolve(track, split.clone(), &AtomicBool::new(true), || {
            panic!("cancelled")
        })
        .err()
        .unwrap();
        assert_eq!(cancelled.kind, "cancelled");
        let error = resolve(track, split, &AtomicBool::new(false), || Ok(None))
            .err()
            .unwrap();
        assert_eq!(error.kind, "durl_segmented");
        assert!(is_terminal_track_error(&error));
        assert!(error.message.contains("P2"));
        let transient = resolve(track, None, &AtomicBool::new(false), || {
            Err(CacheRuntimeError::new("network", "temporary"))
        })
        .err()
        .unwrap();
        assert!(!is_terminal_track_error(&transient));
        let single = streams(json!({"durl":[{"url":"https://test/clip.mp4"}]})).durl;
        let error = resolve(track, single, &AtomicBool::new(false), || Ok(None))
            .err()
            .unwrap();
        assert_eq!(error.kind, "durl_unavailable");
        assert!(is_terminal_track_error(&error));
    }
}
