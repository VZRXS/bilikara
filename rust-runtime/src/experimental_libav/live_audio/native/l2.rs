// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! FFI for `bm_live_l2_v1`: the L1 request plus the composited video source.
use super::super::composite::{
    CompositeReport, CompositeSource, CompositeVideo, EncodedUnit, Encoder, KIND_EXTERNAL,
    KIND_H264, KIND_MPEG2, OverlayRegions, OverlaySource, TranscodeCodec, TranscodeFacts,
    TranscodeFault, TranscodeObserver, TranscodeOptions,
};
use super::super::frame::{Copies, Copy, Frame, Matrix, PixelFormat, Range, Storage};
use super::*;
use bilikara_rust::composite_ladder::Level;
use std::cell::RefCell;

#[repr(C)]
struct Info {
    schema: u32,
    request_size: u32,
    result_size: u32,
    kinds: u32,
}
#[repr(C)]
pub(crate) struct Unit {
    data: *const u8,
    size: u32,
    key: u32,
    pts_us: i64,
    dts_us: i64,
}
impl Default for Unit {
    fn default() -> Self {
        Self {
            data: std::ptr::null(),
            size: 0,
            key: 0,
            pts_us: 0,
            dts_us: 0,
        }
    }
}
impl Unit {
    /// A picture the companion handed out; `None` at the end.
    ///
    /// # Safety
    /// `data` must be valid for `size` bytes.
    pub(crate) unsafe fn take(self) -> Result<Option<EncodedUnit>, ProbeError> {
        if self.size == 0 {
            return Ok(None);
        }
        if self.data.is_null() || self.pts_us < self.dts_us {
            return Err(backend_error("invalid picture"));
        }
        let data = unsafe { std::slice::from_raw_parts(self.data, self.size as usize) };
        Ok(Some(EncodedUnit {
            data: data.to_vec(),
            key: self.key == 1,
            pts_us: self.pts_us,
            dts_us: self.dts_us,
        }))
    }
}
type Next = extern "C" fn(*mut c_void, *mut Unit) -> i32;
type Overlay = extern "C" fn(*mut c_void, *mut u64, *mut u8, u32, u32, *mut OverlayRegions) -> i32;
type Observe = extern "C" fn(*mut c_void, u32, u32, u32, *const ResultData);
#[repr(C)]
pub(crate) struct L2Request {
    l1: Request,
    kind: u32,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    bit_rate: u32,
    source: u32,
    encoder: u32,
    sps: u32,
    stall_ms: u32,
    allow: u32,
    level: u32,
    adapter: u32,
    end_us: i64,
    generation: u64,
    next: Option<Next>,
    video: *mut c_void,
    overlay: Option<Overlay>,
    overlay_opaque: *mut c_void,
    observe: Option<Observe>,
    observe_opaque: *mut c_void,
}
#[repr(C)]
#[derive(Default)]
struct FrameData {
    generation: u64,
    pts_us: i64,
    duration_us: i64,
    storage: u32,
    format: u32,
    matrix: u32,
    range: u32,
    width: u32,
    height: u32,
    visible: [u32; 4],
    rotation: u32,
}
impl FrameData {
    fn frame(&self) -> Option<Frame> {
        // A picture exists once it has a storage; before that only the size
        // the file announces, and nothing at all for a blank segment.
        let storage = Storage::from_wire(self.storage);
        (self.width > 0).then(|| Frame {
            generation: self.generation,
            pts_us: storage.map(|_| self.pts_us),
            duration_us: (self.duration_us > 0).then_some(self.duration_us),
            storage,
            format: PixelFormat::from_wire(self.format),
            matrix: Matrix::from_wire(self.matrix),
            range: Range::from_wire(self.range),
            width: self.width,
            height: self.height,
            visible: self.visible,
            rotation: self.rotation,
        })
    }
}
#[repr(C)]
#[derive(Default)]
struct TransferData {
    count: u64,
    bytes: u64,
}
#[repr(C)]
#[derive(Default)]
pub(crate) struct ResultData {
    live: super::ResultData,
    encoder: u32,
    fault: u32,
    frames: u64,
    video_packets: u64,
    overlays: u64,
    repeated: u64,
    planned_drops: u64,
    unexpected_drops: u64,
    converted_pixels: u64,
    blended_pixels: u64,
    queue_max: u32,
    sps: u32,
    source_fps_milli: u32,
    counted: u32,
    level: u32,
    gpu_api: u32,
    gpu_vendor: u32,
    gpu_device: u32,
    gpu_lacks: u32,
    gpu_adapters: u32,
    decoder: [u8; 32],
    input: FrameData,
    output: FrameData,
    copies: [TransferData; Copy::ALL.len()],
}
impl ResultData {
    pub(super) fn live(&self) -> super::ResultData {
        super::ResultData {
            status: self.live.status,
            complete: self.live.complete,
            packets: self.live.packets,
            bytes: self.live.bytes,
        }
    }
    pub(super) fn report(&self) -> CompositeReport {
        CompositeReport {
            encoder: Encoder::from_wire(self.encoder),
            frames: self.frames,
            video_packets: self.video_packets,
            overlays: self.overlays,
        }
    }
    pub(super) fn facts(&self) -> TranscodeFacts {
        let end = self.decoder.iter().position(|b| *b == 0).unwrap_or(0);
        let mut copies = Copies::default();
        for (kind, total) in Copy::ALL.into_iter().zip(&self.copies) {
            if self.counted & 1 << kind as u32 != 0 {
                copies.add(kind, total.count, total.bytes);
            }
        }
        TranscodeFacts {
            encoder: Encoder::from_wire(self.encoder),
            fault: TranscodeFault::from_wire(self.fault),
            frames: self.frames,
            video_packets: self.video_packets,
            overlays: self.overlays,
            repeated: self.repeated,
            planned_drops: self.planned_drops,
            unexpected_drops: self.unexpected_drops,
            converted_pixels: self.converted_pixels,
            blended_pixels: self.blended_pixels,
            queue_max: self.queue_max,
            sps: self.sps,
            source_fps_milli: self.source_fps_milli,
            decoder: String::from_utf8_lossy(&self.decoder[..end]).into_owned(),
            level: Level::from_wire(self.level),
            gpu_api: match self.gpu_api {
                1 => Some("metal"),
                2 => Some("d3d11"),
                3 => Some("d3d11_warp"),
                _ => None,
            },
            gpu_lacks: match self.gpu_lacks {
                1 => Some("backend"),
                2 => Some("device"),
                3 => Some("hardware_adapter"),
                4 => Some("nv12"),
                5 => Some("shaders"),
                _ => None,
            },
            gpu_adapter: (self.gpu_vendor != 0).then_some([self.gpu_vendor, self.gpu_device]),
            other_adapter: self.gpu_adapters > 1,
            input: self.input.frame(),
            output: self.output.frame(),
            copies,
        }
    }
}

pub(crate) struct Composited {
    pub(crate) run: unsafe extern "C" fn(*const L2Request, *mut ResultData) -> u32,
    pub(crate) kinds: u32,
}
impl Composited {
    pub(crate) fn load(library: &wire::Library) -> Result<Self, ProbeError> {
        // SAFETY: only a trusted companion selected by startup is loaded; the
        // negotiated sizes pin the layouts above.
        unsafe {
            let get: unsafe extern "C" fn(u32, *mut Info) -> u32 =
                transmute(library.symbol(c"bm_l2_info_v1")?);
            let mut info = Info {
                schema: 0,
                request_size: 0,
                result_size: 0,
                kinds: 0,
            };
            if get(size_of::<Info>() as u32, &mut info) != 0
                || info.schema != 1
                || info.request_size as usize != size_of::<L2Request>()
                || info.result_size as usize != size_of::<ResultData>()
                || info.kinds & KIND_EXTERNAL == 0
            {
                return Err(backend_error("L2 capability unavailable"));
            }
            Ok(Self {
                run: transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*const L2Request, *mut ResultData) -> u32,
                >(library.symbol(c"bm_live_l2_v1")?),
                kinds: info.kinds,
            })
        }
    }
}

type NextUnit<'a> = &'a mut dyn FnMut() -> Result<Option<EncodedUnit>, ProbeError>;
pub(super) struct VideoState<'a, 'f> {
    kind: u32,
    width: u32,
    height: u32,
    long_gops: bool,
    next: Option<NextUnit<'a>>,
    /// Borrowed by C until the following call.
    current: Option<EncodedUnit>,
    failed: &'f AtomicBool,
    pub(super) error: Option<ProbeError>,
}
impl<'a, 'f> VideoState<'a, 'f> {
    pub(super) fn new(video: CompositeVideo<'a>, failed: &'f AtomicBool) -> Self {
        let mut long = false;
        let (kind, width, height, next) = match video {
            CompositeVideo::External {
                width,
                height,
                long_gops,
                next,
            } => {
                long = long_gops;
                (KIND_EXTERNAL, width, height, Some(next))
            }
            CompositeVideo::Transcode {
                codec,
                width,
                height,
            } => (
                match codec {
                    TranscodeCodec::H264 => KIND_H264,
                    TranscodeCodec::Mpeg2 => KIND_MPEG2,
                },
                width,
                height,
                None,
            ),
        };
        Self {
            kind,
            width,
            height,
            long_gops: long,
            next,
            current: None,
            failed,
            error: None,
        }
    }
}
extern "C" fn video_next(opaque: *mut c_void, unit: *mut Unit) -> i32 {
    let state = unsafe { &mut *(opaque as *mut VideoState<'_, '_>) };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let next = state
            .next
            .as_mut()
            .ok_or_else(|| backend_error("L2 video source missing"))?;
        let produced = next()?;
        if let Some(u) = &produced
            && (u.data.is_empty() || u.data.len() > 8 * 1024 * 1024 || u.pts_us < u.dts_us)
        {
            return Err(backend_error("invalid composited video unit"));
        }
        state.current = produced;
        Ok(())
    }))
    .unwrap_or_else(|_| Err(backend_error("L2 video source panic")));
    match result {
        Ok(()) => {
            let out = unsafe { &mut *unit };
            match &state.current {
                Some(u) => {
                    *out = Unit {
                        data: u.data.as_ptr(),
                        size: u.data.len() as u32,
                        key: u32::from(u.key),
                        pts_us: u.pts_us,
                        dts_us: u.dts_us,
                    }
                }
                None => *out = Unit::default(),
            }
            0
        }
        Err(e) => {
            let cancelled = matches!(e, ProbeError::Cancelled);
            state.failed.store(true, Ordering::Release);
            state.error = Some(e);
            if cancelled { 9 } else { 10 }
        }
    }
}

pub(super) struct OverlayState<'a> {
    source: &'a dyn OverlaySource,
    pub(super) error: RefCell<Option<ProbeError>>,
}
impl<'a> OverlayState<'a> {
    pub(super) fn new(source: &'a dyn OverlaySource) -> Self {
        Self {
            source,
            error: RefCell::new(None),
        }
    }
}
extern "C" fn overlay_read(
    opaque: *mut c_void,
    generation: *mut u64,
    rgba: *mut u8,
    width: u32,
    height: u32,
    regions: *mut OverlayRegions,
) -> i32 {
    let state = unsafe { &*(opaque as *const OverlayState<'_>) };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if generation.is_null() || rgba.is_null() || regions.is_null() || width == 0 || height == 0
        {
            return Err(backend_error("invalid L2 overlay request"));
        }
        let len = width as usize * height as usize * 4;
        let rgba = unsafe { std::slice::from_raw_parts_mut(rgba, len) };
        state
            .source
            .read(unsafe { &mut *generation }, rgba, width, height, unsafe {
                &mut *regions
            })
    }))
    .unwrap_or_else(|_| Err(backend_error("L2 overlay panic")));
    match result {
        Ok(()) => 0,
        Err(e) => {
            let cancelled = matches!(e, ProbeError::Cancelled);
            *state.error.borrow_mut() = Some(e);
            if cancelled { 9 } else { 10 }
        }
    }
}

/// Counters accompany an encoded picture, not every stage of it.
const FACTS_EVERY: u64 = 15;
const STAGE_ENCODE: u32 = 7;
extern "C" fn observe(
    opaque: *mut c_void,
    stage: u32,
    startup: u32,
    us: u32,
    so_far: *const ResultData,
) {
    let observer = unsafe { *(opaque as *const &dyn TranscodeObserver) };
    // A panic must not cross into C; an observer never stops the output.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        observer.stage(stage, startup != 0, us);
        if stage == STAGE_ENCODE
            && let Some(so_far) = unsafe { so_far.as_ref() }
            && so_far.video_packets % FACTS_EVERY == 1
        {
            observer.facts(so_far.facts());
        }
    }));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn request(
    l1: Request,
    video: &mut VideoState<'_, '_>,
    overlay: Option<&OverlayState<'_>>,
    fps: (u32, u32),
    bit_rate: u32,
    source: CompositeSource,
    end_us: i64,
    options: &TranscodeOptions<'_>,
) -> Result<L2Request, ProbeError> {
    if fps.0 == 0 || fps.1 == 0 || bit_rate == 0 || !(1..=21_600_000_000).contains(&end_us) {
        return Err(backend_error("invalid L2 request"));
    }
    let external = video.kind == KIND_EXTERNAL;
    Ok(L2Request {
        l1,
        kind: video.kind,
        width: video.width,
        height: video.height,
        fps_num: fps.0,
        fps_den: fps.1,
        bit_rate,
        source: match source {
            CompositeSource::Play => 0,
            CompositeSource::Hold => 1,
            CompositeSource::Blank => 2,
        },
        encoder: options.encoder.map_or(0, Encoder::wire),
        sps: options.sps,
        stall_ms: options.stall_ms,
        allow: u32::from(options.nv12) | u32::from(video.long_gops) << 1,
        level: options.place.level.wire(),
        adapter: options.place.second.into(),
        end_us,
        generation: options.generation,
        next: external.then_some(video_next as Next),
        video: (video as *mut VideoState<'_, '_>).cast(),
        overlay: overlay.map(|_| overlay_read as Overlay),
        overlay_opaque: overlay.map_or(std::ptr::null_mut(), |o| {
            (o as *const OverlayState<'_>).cast_mut().cast()
        }),
        observe: options
            .observer
            .filter(|observer| !external && observer.timing())
            .map(|_| observe as Observe),
        observe_opaque: options
            .observer
            .as_ref()
            .map_or(std::ptr::null_mut(), |observer| {
                (observer as *const &dyn TranscodeObserver)
                    .cast_mut()
                    .cast()
            }),
    })
}
