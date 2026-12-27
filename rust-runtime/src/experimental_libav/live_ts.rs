// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Descriptor-only optional live MPEG-TS capability. No CLI/network fallback.
use super::{LibavMetadataProbe, ProbeError};
#[cfg(all(
    test,
    any(
        target_os = "android",
        target_os = "ios",
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    )
))]
pub(in crate::experimental_libav) use native::inspect;
use std::{path::Path, sync::atomic::AtomicBool};

impl LibavMetadataProbe {
    pub fn live_ts_available(&self) -> bool {
        #[cfg(any(
            target_os = "android",
            target_os = "ios",
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        ))]
        {
            native::Capability::load(&self._library).is_ok()
        }
        #[cfg(not(any(
            target_os = "android",
            target_os = "ios",
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )))]
        {
            false
        }
    }

    /// Callback bytes are borrowed until return, at most 24064 bytes, in decode
    /// order. Return false to stop. The caller owns pacing and bounded storage.
    pub fn copy_live_ts(
        &self,
        video: &Path,
        audio: &Path,
        start_us: i64,
        cancelled: &AtomicBool,
        visit: &mut dyn FnMut(&[u8], i64, bool) -> bool,
    ) -> Result<(), ProbeError> {
        #[cfg(any(
            target_os = "android",
            target_os = "ios",
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        ))]
        {
            native::run(self, video, audio, start_us, cancelled, visit)
        }
        #[cfg(not(any(
            target_os = "android",
            target_os = "ios",
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )))]
        {
            let _ = (video, audio, start_us, cancelled, visit);
            Err(ProbeError::Unavailable(
                "live TS platform not packaged".into(),
            ))
        }
    }
}

#[cfg(all(
    test,
    any(
        target_os = "android",
        target_os = "ios",
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    )
))]
mod tests {
    use super::*;

    // The fixture has one video stream. Identify its PID from the video PES
    // start, then join its elementary payload across TS packet boundaries.
    fn video_payload(ts: &[u8]) -> Vec<u8> {
        let mut video_pid = None;
        let mut video = Vec::new();
        assert_eq!(ts.len() % 188, 0);
        for p in ts.chunks_exact(188) {
            assert_eq!(p[0], 0x47);
            if p[3] & 0x10 == 0 {
                continue;
            }
            let pid = (u16::from(p[1] & 0x1f) << 8) | u16::from(p[2]);
            let mut at = if p[3] & 0x20 == 0 {
                4
            } else {
                5 + usize::from(p[4])
            };
            if p[1] & 0x40 != 0 {
                let pes = &p[at..];
                if !matches!(pes, [0, 0, 1, 0xe0..=0xef, ..]) {
                    continue;
                }
                assert_eq!(*video_pid.get_or_insert(pid), pid, "multiple video streams");
                at += 9 + usize::from(pes[8]);
            }
            if video_pid == Some(pid) {
                video.extend_from_slice(&p[at..]);
            }
        }
        assert!(!video.is_empty(), "missing video PES");
        video
    }

    #[test]
    fn video_payload_joins_split_start_codes_without_audio_or_headers() {
        fn packet(pid: u8, start: bool, payload: &[u8]) -> [u8; 188] {
            let mut p = [0xff; 188];
            let at = p.len() - payload.len();
            p[..6].copy_from_slice(&[
                0x47,
                if start { 0x41 } else { 1 },
                pid,
                0x30,
                (at - 5) as u8,
                0,
            ]);
            p[at..].copy_from_slice(payload);
            p
        }
        let first = packet(
            0,
            true,
            &[0, 0, 1, 0xe0, 0, 0, 0x80, 0, 2, 0xff, 0xff, 0, 0],
        );
        let audio = packet(1, true, &[0, 0, 1, 0xc0, 0, 0, 0x80, 0, 0, 0, 0, 1, 0x68]);
        let last = packet(0, false, &[1, 0x67]);
        assert_eq!(
            video_payload(&[first, audio, last].concat()),
            [0, 0, 1, 0x67]
        );
    }

    #[test]
    #[ignore = "requires the actual P1 companion; npm run test:cast-output supplies it"]
    fn real_pipeline_copy_and_native_ts_inspection() {
        let companion =
            std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").expect("actual companion");
        // SAFETY: explicitly supplied test-owned native build.
        let probe = unsafe { LibavMetadataProbe::load(Path::new(&companion)) }.unwrap();
        assert!(probe.live_ts_available());
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("tests/fixtures/bbdown");
        let mut bytes = Vec::new();
        let mut keys = 0;
        let mut last = 0;
        probe
            .copy_live_ts(
                &root.join("video-reordered-start.mp4"),
                &root.join("audio.m4a"),
                0,
                &AtomicBool::new(false),
                &mut |chunk, time, key| {
                    assert!(time >= last);
                    last = time;
                    keys += usize::from(key);
                    bytes.extend_from_slice(chunk);
                    bytes.len() < 4 * 1024 * 1024
                },
            )
            .unwrap();
        assert!(keys >= 1);
        assert!(bytes.len() > 188 * 4);
        assert_eq!(bytes.len() % 188, 0);
        let output = PathBuf::from(
            std::env::var_os("BILIKARA_TEST_CAST_TS").expect("test-owned output TS path"),
        );
        std::fs::write(&output, &bytes).unwrap();
        let inspected = native::inspect(&probe, &output);
        assert_eq!(inspected.status, 0, "{inspected:?}");
        assert_eq!(inspected.complete, 1);
        assert_eq!(inspected.packets[0], 24);
        assert!(inspected.packets[1] > 20);
        assert!(inspected.first_dts.iter().all(|v| *v >= 0));
        assert!(
            (inspected.max_pts[0] - inspected.max_pts[1]).abs() < 100_000,
            "{inspected:?}"
        );
        let video = video_payload(&bytes);
        assert!(video.windows(4).any(|v| v == [0, 0, 1, 0x67]));
        assert!(video.windows(4).any(|v| v == [0, 0, 1, 0x68]));
        let cancelled = probe.copy_live_ts(
            &root.join("video-reordered-start.mp4"),
            &root.join("audio.m4a"),
            0,
            &AtomicBool::new(true),
            &mut |_, _, _| panic!("cancelled visitor"),
        );
        assert!(
            matches!(cancelled, Err(ProbeError::Cancelled)),
            "{cancelled:?}"
        );
        let cancelled = probe.copy_live_ts(
            &root.join("video-reordered-start.mp4"),
            &root.join("audio.m4a"),
            0,
            &AtomicBool::new(false),
            &mut |_, _, _| false,
        );
        assert!(
            matches!(cancelled, Err(ProbeError::Cancelled)),
            "{cancelled:?}"
        );
        for (video, audio) in [
            ("video-hevc.mp4", "audio.m4a"),
            ("video-reordered-start.mp4", "audio-flac.mp4"),
        ] {
            assert!(
                probe
                    .copy_live_ts(
                        &root.join(video),
                        &root.join(audio),
                        0,
                        &AtomicBool::new(false),
                        &mut |_, _, _| panic!("unsupported codec must not publish")
                    )
                    .is_err()
            );
        }
    }
    /// Only the first picture of such a file is an IDR.
    #[test]
    #[ignore = "requires the actual companion and an open-GOP file; npm run test:cast-output supplies them"]
    fn a_start_inside_an_open_gop_carries_the_parameter_sets() {
        let given = |name: &str| PathBuf::from(std::env::var_os(name).expect(name));
        // SAFETY: explicitly supplied test-owned native build.
        let probe =
            unsafe { LibavMetadataProbe::load(&given("BILIKARA_TEST_LIBAV_COMPANION")) }.unwrap();
        for start_us in [0, 2_500_000] {
            let mut bytes = Vec::new();
            probe
                .copy_live_ts(
                    &given("BILIKARA_TEST_OPEN_GOP_VIDEO"),
                    &given("BILIKARA_TEST_OPEN_GOP_AUDIO"),
                    start_us,
                    &AtomicBool::new(false),
                    &mut |chunk, _, _| {
                        bytes.extend_from_slice(chunk);
                        true
                    },
                )
                .unwrap();
            let video = video_payload(&bytes);
            let sets = |kind: u8| video.windows(4).filter(|v| **v == [0, 0, 1, kind]).count();
            assert_eq!((sets(0x67), sets(0x68)), (1, 1), "from {start_us}");
            let output = given("BILIKARA_TEST_CAST_TS").with_extension(format!("{start_us}.ts"));
            std::fs::write(output, &bytes).unwrap();
        }
    }
    use std::path::PathBuf;
}

#[cfg(any(
    target_os = "android",
    target_os = "ios",
    target_os = "linux",
    target_os = "macos",
    target_os = "windows"
))]
mod native {
    use super::*;
    use crate::experimental_libav::{backend_error, open_input, status_error, wire};
    use std::{
        ffi::c_void,
        mem::{size_of, transmute},
        sync::atomic::Ordering,
    };
    #[repr(C)]
    struct Info {
        schema: u32,
        request_size: u32,
        result_size: u32,
    }
    #[repr(C)]
    struct Request {
        video: wire::Request,
        audio: wire::Request,
        start_us: i64,
        visit: extern "C" fn(*mut c_void, *const u8, u32, i64, u32) -> i32,
        opaque: *mut c_void,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ResultData {
        status: u32,
        complete: u32,
        packets: u64,
        bytes: u64,
    }
    #[repr(C)]
    #[derive(Default, Debug)]
    #[cfg(test)]
    pub(in crate::experimental_libav) struct Inspection {
        pub status: u32,
        pub complete: u32,
        pub packets: [u64; 2],
        pub first_dts: [i64; 2],
        pub last_dts: [i64; 2],
        pub min_pts: [i64; 2],
        pub max_pts: [i64; 2],
    }
    #[cfg(test)]
    pub(in crate::experimental_libav) fn inspect(
        probe: &LibavMetadataProbe,
        path: &Path,
    ) -> Inspection {
        type Check = unsafe extern "C" fn(*const wire::Request, u32, *mut Inspection) -> u32;
        // SAFETY: same trusted companion, independent size is checked by C.
        let check: Check =
            unsafe { transmute(probe._library.symbol(c"bm_live_check_v1").unwrap()) };
        let file = open_input(path).unwrap();
        let fd = probe._library.descriptor(&file).unwrap();
        extern "C" fn never(_: *mut c_void) -> i32 {
            0
        }
        let request = wire::Request {
            fd: fd.fd,
            cancelled: never,
            opaque: std::ptr::null_mut(),
        };
        let mut result = Inspection::default();
        // SAFETY: all borrowed resources live through the synchronous call.
        assert_eq!(
            unsafe { check(&request, size_of::<Inspection>() as u32, &mut result) },
            0
        );
        result
    }
    pub(super) struct Capability {
        run: unsafe extern "C" fn(*const Request, *mut ResultData) -> u32,
    }
    impl Capability {
        pub(super) fn load(library: &wire::Library) -> Result<Self, ProbeError> {
            // SAFETY: the enclosing probe has negotiated the trusted companion.
            unsafe {
                let info: unsafe extern "C" fn(u32, *mut Info) -> u32 =
                    transmute(library.symbol(c"bm_live_info_v1")?);
                let mut raw = Info {
                    schema: 0,
                    request_size: 0,
                    result_size: 0,
                };
                if info(size_of::<Info>() as u32, &mut raw) != 0
                    || raw.schema != 1
                    || raw.request_size as usize != size_of::<Request>()
                    || raw.result_size as usize != size_of::<ResultData>()
                {
                    return Err(backend_error("live TS capability unavailable"));
                }
                Ok(Self {
                    run: transmute::<
                        *mut c_void,
                        unsafe extern "C" fn(*const Request, *mut ResultData) -> u32,
                    >(library.symbol(c"bm_live_ts_v1")?),
                })
            }
        }
    }
    struct Visitor<'a> {
        cancelled: &'a AtomicBool,
        callback: &'a mut dyn FnMut(&[u8], i64, bool) -> bool,
        failed: bool,
        stopped: bool,
    }
    extern "C" fn cancelled(opaque: *mut c_void) -> i32 {
        // SAFETY: synchronous call borrows this visitor for its full duration.
        let visitor = unsafe { &*(opaque as *const Visitor<'_>) };
        i32::from(visitor.cancelled.load(Ordering::Acquire) || visitor.failed || visitor.stopped)
    }
    extern "C" fn visit(
        opaque: *mut c_void,
        bytes: *const u8,
        size: u32,
        time: i64,
        key: u32,
    ) -> i32 {
        // SAFETY: callback context belongs to this synchronous invocation.
        let visitor = unsafe { &mut *(opaque as *mut Visitor<'_>) };
        if bytes.is_null()
            || size == 0
            || size > 24064
            || !size.is_multiple_of(188)
            || time < 0
            || key > 1
        {
            visitor.failed = true;
            return 1;
        }
        // SAFETY: companion borrows exactly size bytes until this call returns.
        let bytes = unsafe { std::slice::from_raw_parts(bytes, size as usize) };
        if bytes.chunks_exact(188).any(|p| p[0] != 0x47) {
            visitor.failed = true;
            return 1;
        }
        let accepted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (visitor.callback)(bytes, time, key == 1)
        }));
        match accepted {
            Ok(true) => 0,
            Ok(false) => {
                visitor.stopped = true;
                1
            }
            Err(_) => {
                visitor.failed = true;
                1
            }
        }
    }
    #[test]
    fn live_copy_callback_cancellation_does_not_mutate_shared_stop() {
        let stop = AtomicBool::new(false);
        for panic in [false, true] {
            let mut callback = |_: &[u8], _: i64, _: bool| {
                assert!(!panic, "callback panic");
                false
            };
            let mut visitor = Visitor {
                cancelled: &stop,
                callback: &mut callback,
                failed: false,
                stopped: false,
            };
            let opaque = (&mut visitor as *mut Visitor<'_>).cast();
            assert_eq!(visit(opaque, [0x47; 188].as_ptr(), 188, 0, 1), 1);
            assert_eq!(cancelled(opaque), 1);
            assert!(!stop.load(Ordering::Acquire));
        }
    }
    pub(super) fn run(
        probe: &LibavMetadataProbe,
        video: &Path,
        audio: &Path,
        start_us: i64,
        stop: &AtomicBool,
        callback: &mut dyn FnMut(&[u8], i64, bool) -> bool,
    ) -> Result<(), ProbeError> {
        if !(0..=21_600_000_000).contains(&start_us) {
            return Err(backend_error("invalid live TS start"));
        }
        let capability = Capability::load(&probe._library)?;
        let video = open_input(video)?;
        let audio = open_input(audio)?;
        let video_fd = probe._library.descriptor(&video)?;
        let audio_fd = probe._library.descriptor(&audio)?;
        let mut visitor = Visitor {
            cancelled: stop,
            callback,
            failed: false,
            stopped: false,
        };
        let opaque = (&mut visitor as *mut Visitor<'_>).cast();
        let request = Request {
            video: wire::Request {
                fd: video_fd.fd,
                cancelled,
                opaque,
            },
            audio: wire::Request {
                fd: audio_fd.fd,
                cancelled,
                opaque,
            },
            start_us,
            visit,
            opaque,
        };
        let mut result = ResultData::default();
        // SAFETY: descriptors/library/context remain live for call and cleanup.
        let status = unsafe { (capability.run)(&request, &mut result) };
        if visitor.failed {
            return Err(backend_error("invalid live TS visitor output"));
        }
        if visitor.stopped || stop.load(Ordering::Acquire) {
            return Err(ProbeError::Cancelled);
        }
        if status != 0 {
            return Err(status_error(status, "live TS invocation failed".into()));
        }
        if result.status != 0 {
            return Err(status_error(
                result.status,
                "live TS pipeline failed".into(),
            ));
        }
        if result.complete != 1 || result.packets == 0 || result.bytes == 0 {
            return Err(backend_error("incomplete live TS output"));
        }
        Ok(())
    }
}
