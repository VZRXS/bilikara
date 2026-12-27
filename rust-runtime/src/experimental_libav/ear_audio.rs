// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Synchronous, optional ear-monitor AAC rendering. Run on a worker thread,
//! outside AppState locks. The caller owns private staging and publication.
use super::{LibavMetadataProbe, ProbeError};
use std::{path::Path, sync::atomic::AtomicBool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EarAudioSummary {
    pub packets: u64,
    pub bytes: u64,
    /// Audible stereo frames at 48 kHz, excluding encoder priming/tail padding.
    pub frames: u64,
}

impl LibavMetadataProbe {
    pub fn ear_audio_available(&self) -> bool {
        #[cfg(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "macos",
            target_os = "android"
        ))]
        {
            native::Capability::load(&self._library).is_ok()
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "macos",
            target_os = "android"
        )))]
        {
            false
        }
    }

    /// AAC-LC 48 kHz stereo, 192 kbps in faststart MP4. `staging` must be an
    /// existing empty regular file in a caller-owned exclusive directory.
    /// No rename, retry, fallback, source deletion or state mutation occurs here.
    /// On error the caller must discard staging; partial bytes are never usable.
    pub fn ear_audio(
        &self,
        input: &Path,
        staging: &Path,
        max_bytes: u64,
        stop: &AtomicBool,
    ) -> Result<EarAudioSummary, ProbeError> {
        self.ear_audio_with_poll(input, staging, max_bytes, stop, &|| false)
    }

    /// Poll may stop work when its owner/generation is retired. Panics in poll
    /// are contained by the shared cancellation callback and become cancellation.
    pub fn ear_audio_with_poll(
        &self,
        input: &Path,
        staging: &Path,
        max_bytes: u64,
        stop: &AtomicBool,
        poll: &dyn Fn() -> bool,
    ) -> Result<EarAudioSummary, ProbeError> {
        #[cfg(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "macos",
            target_os = "android"
        ))]
        {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                native::run(self, input, staging, max_bytes, stop, poll)
            }))
            .unwrap_or_else(|_| {
                Err(ProbeError::BackendFailure(
                    "ear audio worker panicked".into(),
                ))
            })
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "macos",
            target_os = "android"
        )))]
        {
            let _ = (input, staging, max_bytes, stop, poll);
            Err(ProbeError::Unavailable(
                "ear audio companion not packaged".into(),
            ))
        }
    }
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
))]
mod native {
    use super::*;
    use crate::experimental_libav::{
        Callback, backend_error, cancellation_callback, open_input, status_error, wire,
    };
    use std::{
        ffi::{CString, c_char},
        mem::{size_of, transmute},
    };

    #[repr(C)]
    #[derive(Default)]
    struct Info {
        schema: u32,
        request_size: u32,
        result_size: u32,
    }
    #[repr(C)]
    struct Request {
        input: wire::Request,
        staging_path: *const c_char,
        max_bytes: u64,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ResultData {
        status: u32,
        complete: u32,
        sample_rate: u32,
        channels: u32,
        packets: u64,
        bytes: u64,
        frames: u64,
    }
    type Run = unsafe extern "C" fn(*const Request, *mut ResultData) -> u32;
    pub(super) struct Capability {
        run: Run,
    }
    fn unavailable() -> ProbeError {
        ProbeError::Unavailable("ear audio capability unavailable".into())
    }
    fn negotiate(status: u32, info: &Info) -> Result<(), ProbeError> {
        if status != 0
            || info.schema != 1
            || info.request_size as usize != size_of::<Request>()
            || info.result_size as usize != size_of::<ResultData>()
        {
            return Err(unavailable());
        }
        Ok(())
    }
    impl Capability {
        pub(super) fn load(library: &wire::Library) -> Result<Self, ProbeError> {
            type GetInfo = unsafe extern "C" fn(u32, *mut Info) -> u32;
            // SAFETY: loaded trusted companion; negotiate independent layouts
            // before invoking the ear entry. Older companions remain usable.
            unsafe {
                let info: GetInfo = transmute(
                    library
                        .symbol(c"bm_ear_info_v1")
                        .map_err(|_| unavailable())?,
                );
                let mut raw = Info::default();
                negotiate(info(size_of::<Info>() as u32, &mut raw), &raw)?;
                Ok(Self {
                    run: transmute::<*mut std::ffi::c_void, Run>(
                        library
                            .symbol(c"bm_ear_audio_v1")
                            .map_err(|_| unavailable())?,
                    ),
                })
            }
        }
    }
    fn validate(
        raw: &ResultData,
        limit: u64,
        actual_bytes: u64,
    ) -> Result<EarAudioSummary, ProbeError> {
        if raw.complete != 1
            || raw.sample_rate != 48000
            || raw.channels != 2
            || raw.packets == 0
            || raw.bytes == 0
            || raw.bytes > limit
            || raw.bytes != actual_bytes
            || !(1..=21_600 * 48_000).contains(&raw.frames)
        {
            return Err(backend_error("invalid ear audio output"));
        }
        Ok(EarAudioSummary {
            packets: raw.packets,
            bytes: raw.bytes,
            frames: raw.frames,
        })
    }
    pub(super) fn run(
        probe: &LibavMetadataProbe,
        input: &Path,
        staging: &Path,
        limit: u64,
        stop: &AtomicBool,
        poll: &dyn Fn() -> bool,
    ) -> Result<EarAudioSummary, ProbeError> {
        if limit == 0 || limit > i64::MAX as u64 || !staging.is_absolute() {
            return Err(backend_error("invalid ear audio request bounds"));
        }
        let capability = Capability::load(&probe._library)?;
        let mut callback = Callback::with_poll(stop, poll);
        if callback.is_cancelled() {
            return Err(ProbeError::Cancelled);
        }
        let metadata = std::fs::symlink_metadata(staging)
            .map_err(|_| backend_error("ear staging unavailable"))?;
        if !metadata.is_file() || metadata.len() != 0 {
            return Err(backend_error("ear staging must be an empty regular file"));
        }
        let path = CString::new(
            staging
                .to_str()
                .ok_or_else(|| backend_error("ear staging must be UTF-8"))?,
        )
        .map_err(|_| backend_error("ear staging contains NUL"))?;
        let file = open_input(input)?;
        let fd = probe._library.descriptor(&file)?;
        let request = Request {
            input: wire::Request {
                fd: fd.fd,
                cancelled: cancellation_callback,
                opaque: (&mut callback as *mut Callback<'_>).cast(),
            },
            staging_path: path.as_ptr(),
            max_bytes: limit,
        };
        let mut raw = ResultData::default();
        // SAFETY: negotiated ABI; library, descriptors, path and callback all
        // remain borrowed until the synchronous C invocation and cleanup return.
        let status = unsafe { (capability.run)(&request, &mut raw) };
        if callback.is_cancelled() {
            return Err(ProbeError::Cancelled);
        }
        if status != 0 {
            return Err(status_error(status, "ear audio invocation failed".into()));
        }
        if raw.status != 0 {
            return Err(status_error(raw.status, "ear audio pipeline failed".into()));
        }
        let bytes = std::fs::metadata(staging)
            .map_err(|_| backend_error("ear staging unavailable after render"))?
            .len();
        validate(&raw, limit, bytes)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{ffi::c_void, path::PathBuf};

        struct Temp(PathBuf);
        impl Temp {
            fn new() -> Self {
                let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .unwrap()
                    .join(".tmp");
                std::fs::create_dir_all(&root).unwrap();
                let mut nonce = [0u8; 8];
                getrandom::fill(&mut nonce).unwrap();
                let dir = root.join(format!("ear 音频 space & {}", u64::from_le_bytes(nonce)));
                std::fs::create_dir(&dir).unwrap();
                Self(dir)
            }
            fn empty(&self, name: &str) -> PathBuf {
                let path = self.0.join(name);
                std::fs::File::create(&path).unwrap();
                path
            }
        }
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        fn load() -> LibavMetadataProbe {
            let library = std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION")
                .expect("fresh real companion required");
            // SAFETY: explicit test environment chooses the freshly built companion.
            unsafe { LibavMetadataProbe::load(Path::new(&library)) }.unwrap()
        }
        fn fixtures() -> PathBuf {
            PathBuf::from(
                std::env::var_os("BILIKARA_TEST_EAR_FIXTURES")
                    .expect("run fixture_audio.mjs first"),
            )
        }
        fn decode(probe: &LibavMetadataProbe, path: &Path) -> Vec<f32> {
            #[repr(C)]
            #[derive(Default)]
            struct PcmInfo {
                schema: u32,
                request: u32,
                result: u32,
                frames: u32,
            }
            #[repr(C)]
            struct PcmRequest {
                input: wire::Request,
                visit: extern "C" fn(*mut c_void, *const f32, u32, u32, u32) -> i32,
                opaque: *mut c_void,
            }
            #[repr(C)]
            struct PcmResult {
                status: u32,
                complete: u32,
                rate: u32,
                channels: u32,
                frames: u64,
                codec: wire::Text<128>,
            }
            extern "C" fn visit(
                opaque: *mut c_void,
                ptr: *const f32,
                frames: u32,
                channels: u32,
                rate: u32,
            ) -> i32 {
                // Contain assertion/allocation panics even in the test callback.
                std::panic::catch_unwind(|| {
                    assert_eq!((channels, rate), (2, 48000));
                    assert!(!ptr.is_null() && frames <= 4096);
                    // SAFETY: companion lends exactly frames*channels samples.
                    let samples = unsafe { std::slice::from_raw_parts(ptr, frames as usize * 2) };
                    // SAFETY: context is the exclusively borrowed vector below.
                    let out = unsafe { &mut *opaque.cast::<Vec<f32>>() };
                    out.extend(samples.chunks_exact(2).map(|c| (c[0] + c[1]) * 0.5));
                })
                .map_or(1, |_| 0)
            }
            type GetInfo = unsafe extern "C" fn(u32, *mut PcmInfo) -> u32;
            type Decode = unsafe extern "C" fn(*const PcmRequest, *mut PcmResult) -> u32;
            // SAFETY: negotiate the independent PCM layout before decoding.
            let get_info: GetInfo =
                unsafe { transmute(probe._library.symbol(c"bm_pcm_info_v1").unwrap()) };
            let mut info = PcmInfo::default();
            assert_eq!(
                unsafe { get_info(size_of::<PcmInfo>() as u32, &mut info) },
                0
            );
            assert_eq!(
                (
                    info.schema,
                    info.request as usize,
                    info.result as usize,
                    info.frames
                ),
                (1, size_of::<PcmRequest>(), size_of::<PcmResult>(), 4096)
            );
            // SAFETY: signature negotiated above and library stays alive.
            let decode: Decode =
                unsafe { transmute(probe._library.symbol(c"bm_decode_audio_v1").unwrap()) };
            let file = open_input(path).unwrap();
            let fd = probe._library.descriptor(&file).unwrap();
            let stop = AtomicBool::new(false);
            let mut callback = Callback::new(&stop);
            let mut samples = Vec::<f32>::new();
            let request = PcmRequest {
                input: wire::Request {
                    fd: fd.fd,
                    cancelled: cancellation_callback,
                    opaque: (&mut callback as *mut Callback<'_>).cast(),
                },
                visit,
                opaque: (&mut samples as *mut Vec<f32>).cast(),
            };
            // SAFETY: the C result contains only integer fields and a byte array.
            let mut result: PcmResult = unsafe { std::mem::zeroed() };
            // SAFETY: all borrowed descriptors/context/output live through the call.
            assert_eq!(unsafe { decode(&request, &mut result) }, 0);
            assert_eq!(
                (result.status, result.complete, result.rate, result.channels),
                (0, 1, 48000, 2)
            );
            assert_eq!(result.frames as usize, samples.len());
            samples
        }
        fn reference(path: &Path) -> Vec<f32> {
            // Independent FLAC decoder and linear resampling of the actual
            // source samples. Band-limited pulses keep interpolation error small.
            let mut reader = claxon::FlacReader::open(path).unwrap();
            let info = reader.streaminfo();
            let samples: Vec<_> = reader.samples().map(Result::unwrap).collect();
            let mono: Vec<_> = samples
                .chunks_exact(info.channels as usize)
                .map(|c| c[0] as f32 / (1u32 << (info.bits_per_sample - 1)) as f32)
                .collect();
            (0..96000)
                .map(|n| {
                    let at = n as f64 * info.sample_rate as f64 / 48000.;
                    let i = at.floor() as usize;
                    let fraction = (at - i as f64) as f32;
                    mono[i] * (1. - fraction) + mono[(i + 1).min(mono.len() - 1)] * fraction
                })
                .collect()
        }
        fn correlation(reference: &[f32], actual: &[f32], lag: i32) -> f64 {
            let (mut xy, mut xx, mut yy) = (0., 0., 0.);
            for i in (2048..reference.len() - 2048).step_by(4) {
                let x = reference[i] as f64;
                let y = actual[(i as i32 + lag) as usize] as f64;
                xy += x * y;
                xx += x * x;
                yy += y * y;
            }
            xy / (xx * yy).sqrt()
        }
        #[test]
        #[ignore = "requires freshly built companion and fixture_audio.mjs outputs"]
        fn real_companion_formats_and_edit_list_alignment() {
            let probe = load();
            assert!(probe.ear_audio_available());
            let temp = Temp::new();
            for name in ["flac-24-96", "flac-16-44", "flac-51"] {
                let input = fixtures().join(format!("{name}.flac"));
                let output = temp.empty(&format!("{name}.m4a"));
                let stop = AtomicBool::new(false);
                let summary = probe
                    .ear_audio(&input, &output, 1024 * 1024, &stop)
                    .unwrap();
                assert_eq!(summary.frames, 96000);
                let metadata = probe.probe_metadata(&output, &stop).unwrap();
                assert_eq!(metadata.streams.len(), 1);
                let stream = &metadata.streams[0];
                assert_eq!(
                    (
                        stream.codec_name.as_deref(),
                        stream.sample_rate_hz,
                        stream.channel_count
                    ),
                    (Some("aac"), Some(48000), Some(2))
                );
                let bytes = std::fs::read(&output).unwrap();
                let mp4 =
                    mp4::Mp4Reader::read_header(std::io::Cursor::new(&bytes), bytes.len() as u64)
                        .unwrap();
                let track = mp4.tracks().values().next().unwrap();
                assert_eq!(
                    track.audio_profile().unwrap(),
                    mp4::AudioObjectType::AacLowComplexity
                );
                let moov = bytes.windows(4).position(|b| b == b"moov").unwrap();
                let mdat = bytes.windows(4).position(|b| b == b"mdat").unwrap();
                assert!(moov < mdat && bytes.windows(4).any(|b| b == b"elst"));
                let decoded = decode(&probe, &output);
                assert_eq!(decoded.len(), 96000);
                let reference = reference(&input);
                let coarse = (-1536..=1536)
                    .step_by(16)
                    .max_by(|a, b| {
                        correlation(&reference, &decoded, *a)
                            .total_cmp(&correlation(&reference, &decoded, *b))
                    })
                    .unwrap();
                let lag = (coarse - 16..=coarse + 16)
                    .max_by(|a, b| {
                        correlation(&reference, &decoded, *a)
                            .total_cmp(&correlation(&reference, &decoded, *b))
                    })
                    .unwrap();
                let score = correlation(&reference, &decoded, lag);
                eprintln!("{name}: lag={lag} samples, correlation={score}");
                assert!(
                    lag.abs() <= 48 && score > 0.97,
                    "{name}: lag={lag}, correlation={score}"
                );
            }
        }
        #[test]
        #[ignore = "requires freshly built companion and fixture_audio.mjs outputs"]
        fn real_companion_rejects_corruption_no_audio_quota_and_cancellation() {
            let probe = load();
            let temp = Temp::new();
            for name in ["corrupt.flac", "truncated.flac"] {
                let output = temp.empty(&format!("{name}.part"));
                assert!(
                    probe
                        .ear_audio(
                            &fixtures().join(name),
                            &output,
                            1024 * 1024,
                            &AtomicBool::new(false)
                        )
                        .is_err()
                );
            }
            let input = fixtures().join("flac-24-96.flac");
            let partial = temp.empty("partial-tail.m4a");
            let summary = probe
                .ear_audio(
                    &fixtures().join("partial-tail.flac"),
                    &partial,
                    1024 * 1024,
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(summary.frames, 96037);
            assert_eq!(decode(&probe, &partial).len(), 96037);
            let cancelled = temp.empty("cancel-after-write.part");
            let stop = AtomicBool::new(false);
            assert!(matches!(
                probe.ear_audio_with_poll(&input, &cancelled, 1024 * 1024, &stop, &|| {
                    std::fs::metadata(&cancelled).unwrap().len() > 1024
                },),
                Err(ProbeError::Cancelled)
            ));
            assert!(std::fs::metadata(&cancelled).unwrap().len() > 1024);
            assert!(!stop.load(std::sync::atomic::Ordering::Acquire));
            let output = temp.empty("quota.part");
            assert!(
                probe
                    .ear_audio(&input, &output, 128, &AtomicBool::new(false))
                    .is_err()
            );
            assert!(std::fs::metadata(&output).unwrap().len() <= 128);
            let stop = AtomicBool::new(true);
            let output = temp.empty("cancel.part");
            assert!(matches!(
                probe.ear_audio(&input, &output, 1024 * 1024, &stop),
                Err(ProbeError::Cancelled)
            ));
            assert_eq!(std::fs::metadata(&output).unwrap().len(), 0);
            let stop = AtomicBool::new(false);
            assert!(matches!(
                probe
                    .ear_audio_with_poll(&input, &output, 1024 * 1024, &stop, &|| panic!("cancel")),
                Err(ProbeError::Cancelled)
            ));
            assert!(!stop.load(std::sync::atomic::Ordering::Acquire));
            let video = Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("tests/fixtures/bbdown/video.mp4");
            assert!(video.is_file(), "real no-audio fixture required");
            assert!(
                probe
                    .ear_audio(&video, &output, 1024 * 1024, &AtomicBool::new(false))
                    .is_err()
            );
            let populated = temp.empty("populated.part");
            std::fs::write(&populated, b"keep").unwrap();
            assert!(
                probe
                    .ear_audio(&input, &populated, 1024 * 1024, &AtomicBool::new(false))
                    .is_err()
            );
            assert_eq!(std::fs::read(populated).unwrap(), b"keep");
        }
        #[test]
        fn independent_abi_rejects_missing_or_mismatched_capabilities() {
            let mut info = Info {
                schema: 1,
                request_size: size_of::<Request>() as u32,
                result_size: size_of::<ResultData>() as u32,
            };
            assert!(negotiate(0, &info).is_ok());
            assert!(matches!(
                negotiate(1, &info),
                Err(ProbeError::Unavailable(_))
            ));
            info.schema = 2;
            assert!(negotiate(0, &info).is_err());
            info.schema = 1;
            info.request_size += 1;
            assert!(negotiate(0, &info).is_err());
            info.request_size -= 1;
            info.result_size += 1;
            assert!(negotiate(0, &info).is_err());
        }
        #[test]
        fn result_requires_complete_bounded_stereo_aac_frame_accounting() {
            let mut raw = ResultData {
                complete: 1,
                sample_rate: 48000,
                channels: 2,
                packets: 48,
                bytes: 24000,
                frames: 48000,
                ..Default::default()
            };
            assert_eq!(validate(&raw, 24000, 24000).unwrap().frames, 48000);
            assert!(validate(&raw, 23999, 24000).is_err());
            assert!(validate(&raw, 24000, 23999).is_err());
            raw.complete = 0;
            assert!(validate(&raw, 24000, 24000).is_err());
            raw.complete = 1;
            raw.frames = 21_600 * 48_000 + 1;
            assert!(validate(&raw, 24000, 24000).is_err());
            raw.frames = 0;
            assert!(validate(&raw, 24000, 24000).is_err());
            raw.frames = 48000;
            raw.channels = 6;
            assert!(validate(&raw, 24000, 24000).is_err());
            raw.channels = 2;
            raw.sample_rate = 96000;
            assert!(validate(&raw, 24000, 24000).is_err());
        }
        #[test]
        fn panicking_cancellation_poll_never_unwinds_through_c() {
            let stop = AtomicBool::new(false);
            let poll = || panic!("retired owner");
            let mut callback = Callback::with_poll(&stop, &poll);
            let opaque = (&mut callback as *mut Callback<'_>).cast();
            assert_eq!(cancellation_callback(opaque), 1);
            assert!(!stop.load(std::sync::atomic::Ordering::Acquire));
            assert_eq!(cancellation_callback(opaque), 1);
        }
    }
}
