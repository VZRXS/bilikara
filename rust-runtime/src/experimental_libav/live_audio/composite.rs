//! L2, the composited cast: L1 audio and pacing with a video stream that was
//! decoded, overlaid and re-encoded. Either a platform pipeline supplies
//! encoded H.264 units (`External`, e.g. Android MediaCodec) or the companion
//! transcodes the source itself (`Transcode`, e.g. Media Foundation on
//! Windows). Times are source microseconds, as for L1.
use super::ProbeError;
use super::frame::{Copies, Frame};

/// Caller-encoded H.264 units.
pub const KIND_EXTERNAL: u32 = 1;
/// In-companion transcode with a platform H.264 encoder.
pub const KIND_H264: u32 = 2;
/// In-companion transcode with the software MPEG-2 encoder.
pub const KIND_MPEG2: u32 = 4;

pub enum CompositeVideo<'a> {
    External {
        width: u32,
        height: u32,
        /// Blocks until the next unit; `None` ends the stream.
        next: &'a mut dyn FnMut() -> Result<Option<EncodedUnit>, ProbeError>,
    },
    /// The source is contain-fitted (black bars) into `width`x`height`.
    Transcode {
        codec: TranscodeCodec,
        width: u32,
        height: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscodeCodec {
    H264,
    Mpeg2,
}

/// One Annex B access unit; SPS/PPS precede every key unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedUnit {
    pub data: Vec<u8>,
    pub key: bool,
    pub pts_us: i64,
    pub dts_us: i64,
}

/// `BmPanel`: a rounded box with a CSS backdrop filter, drawn below the
/// overlay. Lengths are output pixels; `area` is even-aligned and holds `bounds`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Panel {
    pub area: [u32; 4],
    pub bounds: [f32; 4],
    pub corner: f32,
    /// Standard deviation of the blur; CSS `blur(r)` is `r`.
    pub sigma: f32,
    /// 1: unchanged.
    pub saturation: f32,
    /// Of the whole panel while it fades, 0 to 1.
    pub opacity: f32,
}

/// Rectangles `[x, y, width, height]`, even-aligned and inside the image.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OverlayRegions {
    /// Zero: the whole image may have changed.
    damaged: u32,
    /// Zero: the reader looks for visible pixels itself.
    visible: u32,
    damage: [[u32; 4]; Self::MAX],
    content: [[u32; 4]; Self::MAX],
    /// Backdrop filters of the returned image, never overlapping. The
    /// companion checks them; no compositor draws them yet.
    pub panels: u32,
    pub panel: [Panel; Self::MAX_PANELS],
}
const _: () = assert!(size_of::<Panel>() == 48 && size_of::<OverlayRegions>() == 460);
impl OverlayRegions {
    pub const MAX: usize = 8;
    pub const MAX_PANELS: usize = 4;
    /// Where the image changed since the reader's generation, and where it is
    /// visible; the latter must not overlap. More than `MAX` of either, or an
    /// image without any, falls back to the whole one.
    pub fn new(
        damage: impl Iterator<Item = [u32; 4]>,
        visible: impl Iterator<Item = [u32; 4]>,
    ) -> Self {
        let mut regions = Self::default();
        let fill = |list: &mut [[u32; 4]; Self::MAX], rects: &mut dyn Iterator<Item = [u32; 4]>| {
            let mut count = 0;
            for rect in rects {
                if count == Self::MAX {
                    return 0;
                }
                list[count] = rect;
                count += 1;
            }
            count as u32
        };
        regions.damaged = fill(&mut regions.damage, &mut { damage });
        regions.visible = fill(&mut regions.content, &mut { visible });
        regions
    }
}

/// The latest overlay. `read` copies premultiplied RGBA of exactly
/// `width * height * 4` bytes and advances `generation` only when the image
/// differs from the one the caller holds (all zero clears the overlay). It may
/// then narrow `regions` and copy only the damaged pixels.
pub trait OverlaySource {
    fn read(
        &self,
        generation: &mut u64,
        rgba: &mut [u8],
        width: u32,
        height: u32,
        regions: &mut OverlayRegions,
    ) -> Result<(), ProbeError>;
}

/// What the video shows. `Hold` and `Blank` carry silence and need no audio
/// track; `Blank` needs no video file either (a full-frame overlay card).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompositeSource {
    /// The program from the start position.
    #[default]
    Play,
    /// The program's frame at the start position, repeated.
    Hold,
    /// Black frames.
    Blank,
}

pub struct Composite<'a> {
    pub video: CompositeVideo<'a>,
    pub source: CompositeSource,
    /// Frame-rate cap; the source rate is halved until it fits.
    pub fps: (u32, u32),
    pub bit_rate: u32,
    /// Program end (source microseconds), which bounds the output.
    pub end_us: i64,
    pub overlay: Option<&'a dyn OverlaySource>,
    pub options: TranscodeOptions<'a>,
}

/// Transcode paths no device has confirmed yet; all off by default. Who may
/// turn them on is decided outside (`cast_compositor::switches`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    /// Compose moving pictures on the GPU where the platform has a backend.
    pub gpu: bool,
    /// Offer NV12 to Windows' hardware H.264 encoder. The GPU path needs it
    /// too: pauses and cards of the same stream come from system memory and
    /// must reach the same encoder.
    pub mf_nv12: bool,
}
impl Switches {
    /// `BmL2Request.allow`.
    pub(crate) fn wire(self) -> u32 {
        u32::from(self.mf_nv12) | u32::from(self.gpu) << 1
    }
}

/// Continuity and observation of an in-companion transcode; external units
/// bring their own. The default is one standalone, unobserved run.
#[derive(Clone, Copy, Default)]
pub struct TranscodeOptions<'a> {
    /// The published stream's encoder, tried before the default order.
    pub encoder: Option<Encoder>,
    /// Its H.264 profile and level (`0xPPLL`); another one is refused.
    pub sps: u32,
    /// Longest wait for the encoder to accept a picture; 0 waits forever.
    pub stall_ms: u32,
    /// Unconfirmed paths, off unless an internal switch asks for them.
    pub switches: Switches,
    /// Stamped on every picture the observer hears about.
    pub generation: u64,
    pub observer: Option<&'a dyn TranscodeObserver>,
}

/// Runs on the transcoding thread and must return quickly.
pub trait TranscodeObserver {
    /// Whether the companion should read its clock for `stage`.
    fn timing(&self) -> bool;
    fn stage(&self, stage: u32, startup: bool, us: u32);
    /// The counters so far, about twice a second and once at the end.
    fn facts(&self, facts: TranscodeFacts);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranscodeFault {
    #[default]
    None,
    /// The video cannot be read or decoded.
    Source,
    Encoder,
    /// The encoder stopped accepting pictures.
    Timeout,
    /// Profile or level differs from the required one.
    Parameters,
    /// The graphics device was lost or never finished a picture.
    Device,
    /// No memory, or no free picture in a pool.
    Resources,
}
impl TranscodeFault {
    pub(super) fn from_wire(value: u32) -> Self {
        match value {
            1 => Self::Source,
            2 => Self::Encoder,
            3 => Self::Timeout,
            4 => Self::Parameters,
            5 => Self::Device,
            6 => Self::Resources,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscodeFacts {
    pub encoder: Encoder,
    pub fault: TranscodeFault,
    pub frames: u64,
    pub video_packets: u64,
    pub overlays: u64,
    pub repeated: u64,
    pub planned_drops: u64,
    pub unexpected_drops: u64,
    pub converted_pixels: u64,
    pub blended_pixels: u64,
    pub queue_max: u32,
    pub sps: u32,
    pub source_fps_milli: u32,
    pub decoder: String,
    /// What composed the pictures, `None` for system memory.
    pub gpu_api: Option<&'static str>,
    /// Why an allowed GPU did not.
    pub gpu_fallback: Option<&'static str>,
    /// What an unavailable one was missing.
    pub gpu_lacks: Option<&'static str>,
    /// PCI vendor and device of the adapter that was asked.
    pub gpu_adapter: Option<[u32; 2]>,
    /// The newest decoded picture, or what the file announced; `None` for a
    /// blank segment.
    pub input: Option<Frame>,
    /// The newest picture handed to the encoder.
    pub output: Option<Frame>,
    pub copies: Copies,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoder {
    #[default]
    External,
    Mpeg2,
    MediaFoundationHardware,
    MediaFoundationSoftware,
    VideoToolbox,
    Unknown(u32),
}

impl Encoder {
    pub(super) fn from_wire(value: u32) -> Self {
        match value {
            0 => Self::External,
            1 => Self::Mpeg2,
            2 => Self::MediaFoundationHardware,
            3 => Self::MediaFoundationSoftware,
            4 => Self::VideoToolbox,
            other => Self::Unknown(other),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::Mpeg2 => "mpeg2_software",
            Self::MediaFoundationHardware => "media_foundation_hardware",
            Self::MediaFoundationSoftware => "media_foundation_software",
            Self::VideoToolbox => "videotoolbox",
            Self::Unknown(_) => "unknown",
        }
    }
    pub(super) fn wire(self) -> u32 {
        match self {
            Self::External => 0,
            Self::Mpeg2 => 1,
            Self::MediaFoundationHardware => 2,
            Self::MediaFoundationSoftware => 3,
            Self::VideoToolbox => 4,
            Self::Unknown(value) => value,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositeReport {
    pub encoder: Encoder,
    /// Frames sent to the in-companion encoder (0 for external video).
    pub frames: u64,
    pub video_packets: u64,
    /// Overlay generations converted for blending.
    pub overlays: u64,
}
