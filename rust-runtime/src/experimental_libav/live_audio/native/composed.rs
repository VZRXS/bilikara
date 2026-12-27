// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The composed pictures of a transcode alone (`bm_l2_video_*`), for a song
//! that otherwise passes in its own pictures.
use super::l2::{L2Request, OverlayState, ResultData as Counters, Unit, VideoState, request};
use super::*;
use crate::experimental_libav::Callback;
use crate::experimental_libav::live_audio::composite::{
    CompositeSource, CompositeVideo, EncodedUnit, OverlaySource, TranscodeCodec, TranscodeFacts,
    TranscodeOptions,
};
use std::{fs::File, ptr::NonNull};

type Open = unsafe extern "C" fn(*const L2Request, *mut Counters, *mut *mut c_void) -> u32;
type Next = unsafe extern "C" fn(*mut c_void, i64, *mut Unit) -> u32;
type Close = unsafe extern "C" fn(*mut c_void);

/// What to compose, on the source's own clock.
pub struct Composed<'a> {
    pub codec: TranscodeCodec,
    pub width: u32,
    pub height: u32,
    pub fps: (u32, u32),
    pub bit_rate: u32,
    pub start_us: i64,
    pub end_us: i64,
    pub overlay: &'a dyn OverlaySource,
    pub options: TranscodeOptions<'a>,
}

pub struct ComposedVideo<'a> {
    handle: NonNull<c_void>,
    next: Next,
    close: Close,
    // Borrowed by C until close.
    counters: Box<Counters>,
    overlay: Box<OverlayState<'a>>,
    _request: Box<L2Request>,
    _options: Box<TranscodeOptions<'a>>,
    _cancelled: Box<Callback<'a>>,
    _file: File,
    _descriptor: wire::Descriptor<'a>,
}

extern "C" fn no_bytes(_: *mut c_void, _: *const u8, _: u32, _: i64, _: u32) -> i32 {
    1
}
extern "C" fn no_sound(
    _: *mut c_void,
    _: Read,
    _: *mut c_void,
    _: i64,
    _: i64,
    _: u32,
    _: *mut f32,
) -> i32 {
    1
}

impl LibavMetadataProbe {
    /// The first picture is the one at or after `start_us`. On failure the
    /// facts say which part of the pipeline it was.
    pub fn composed_video<'a>(
        &'a self,
        video: &Path,
        stop: &'a AtomicBool,
        composed: Composed<'a>,
    ) -> Result<ComposedVideo<'a>, (ProbeError, Box<TranscodeFacts>)> {
        let plain = |error| (error, Box::default());
        // The loader's own error type differs by platform; `?` converts both.
        // SAFETY: only the trusted companion of this build is loaded; its L2
        // layouts were negotiated before (`composite_kinds`).
        let symbols = || -> Result<(Open, Next, Close), ProbeError> {
            let symbol = |name| self._library.symbol(name);
            Ok(unsafe {
                (
                    transmute::<*mut c_void, Open>(symbol(c"bm_l2_video_open_v1")?),
                    transmute::<*mut c_void, Next>(symbol(c"bm_l2_video_next_v1")?),
                    transmute::<*mut c_void, Close>(symbol(c"bm_l2_video_close_v1")?),
                )
            })
        };
        let (open, next, close) = symbols().map_err(plain)?;
        let file = open_input(video).map_err(plain)?;
        let descriptor = self._library.descriptor(&file).map_err(plain)?;
        let mut cancelled = Box::new(Callback::new(stop));
        let wire = || wire::Request {
            fd: descriptor.fd,
            cancelled: crate::experimental_libav::cancellation_callback,
            opaque: std::ptr::null_mut(),
        };
        let mut source = wire();
        source.opaque = (&mut *cancelled as *mut Callback<'_>).cast();
        let l1 = Request {
            live: Live {
                video: source,
                audio: wire(),
                start_us: composed.start_us,
                visit: no_bytes,
                opaque: std::ptr::null_mut(),
            },
            audio: [wire(), wire()],
            tracks: 0,
            render: no_sound,
            opaque: std::ptr::null_mut(),
        };
        let options = Box::new(composed.options);
        let overlay = Box::new(OverlayState::new(composed.overlay));
        let failed = AtomicBool::new(false);
        let mut kind = VideoState::new(
            CompositeVideo::Transcode {
                codec: composed.codec,
                width: composed.width,
                height: composed.height,
            },
            &failed,
        );
        let request = request(
            l1,
            &mut kind,
            Some(&overlay),
            composed.fps,
            composed.bit_rate,
            CompositeSource::Play,
            composed.end_us,
            &options,
        )
        .map_err(plain)?;
        let request = Box::new(request);
        let mut counters = Box::<Counters>::default();
        let mut handle = std::ptr::null_mut();
        // SAFETY: every borrow is boxed here and dropped after close.
        let status = unsafe { open(&*request, &mut *counters, &mut handle) };
        let Some(handle) = NonNull::new(handle).filter(|_| status == 0) else {
            let error = overlay.error.borrow_mut().take();
            let error = error.unwrap_or_else(|| {
                status_error(status.max(1), "composed video unavailable".into())
            });
            return Err((error, Box::new(counters.facts())));
        };
        Ok(ComposedVideo {
            handle,
            next,
            close,
            counters,
            overlay,
            _request: request,
            _options: options,
            _cancelled: cancelled,
            _file: file,
            _descriptor: descriptor,
        })
    }
}

impl ComposedVideo<'_> {
    /// The next picture before `end_us`, which may move until it is reached.
    pub fn next_unit(&mut self, end_us: i64) -> Result<Option<EncodedUnit>, ProbeError> {
        let mut unit = Unit::default();
        // SAFETY: the handle is open and used on this thread only.
        let status = unsafe { (self.next)(self.handle.as_ptr(), end_us, &mut unit) };
        if status != 0 {
            let error = self.overlay.error.borrow_mut().take();
            return Err(
                error.unwrap_or_else(|| status_error(status, "composed video failed".into()))
            );
        }
        // SAFETY: C keeps the picture until the following call.
        unsafe { unit.take() }
    }
    pub fn facts(&self) -> TranscodeFacts {
        self.counters.facts()
    }
}
impl Drop for ComposedVideo<'_> {
    fn drop(&mut self) {
        // SAFETY: closed once, before what it borrows.
        unsafe { (self.close)(self.handle.as_ptr()) }
    }
}
