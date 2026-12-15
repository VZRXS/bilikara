//! Platform video compositor for the composited cast (L2, external video).
//!
//! A platform with a hardware pipeline (Android: MediaCodec decode -> GL
//! overlay -> MediaCodec encode) installs one compositor at startup. The cast
//! producer opens one stream per program and pulls encoded H.264 units from
//! it; the companion muxes them with the L1 audio. Platforms without one use
//! the companion's own transcoder instead. Rust owns the overlay pixels.
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

/// One Annex B access unit; SPS/PPS precede every key unit. Times are source
/// microseconds on the requested frame grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub data: Vec<u8>,
    pub key: bool,
    pub pts_us: i64,
    pub dts_us: i64,
}

/// What a stream shows; mirrors the companion's L2 sources.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The video from `start_us`, on the capped frame grid.
    #[default]
    Play,
    /// The frame at `start_us`, repeated on the frame grid until `end_us`.
    Hold,
    /// Black frames (under a full-frame overlay); `video` is unused.
    Blank,
}
impl Source {
    /// Wire value for the platform bridge.
    pub fn code(self) -> i32 {
        match self {
            Self::Play => 0,
            Self::Hold => 1,
            Self::Blank => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// Cached source video (any codec the platform decodes); `None` only for
    /// a blank stream.
    pub video: Option<PathBuf>,
    pub source: Source,
    /// Output starts at the first frame at or after this source time.
    pub start_us: i64,
    /// Output ends before this source time.
    pub end_us: i64,
    /// Encoded size; the source is scaled to fit with black bars.
    pub width: u32,
    pub height: u32,
    /// Frame-rate cap (the source rate is halved until it fits).
    pub fps: (u32, u32),
    pub bit_rate: u32,
}

/// A blank card's first image is the ordinary overlay. Subsequent
/// one-second changes replace only these full-width rows, in order.
/// Times are source PTS in microseconds, never encoder output times.
#[derive(Clone)]
pub struct Countdown {
    pub next_us: i64,
    pub top: u32,
    pub rows: u32,
    pub bands: Vec<u8>,
}

impl Countdown {
    pub(crate) fn band_index(&self, pts_us: i64, width: u32) -> Option<usize> {
        if pts_us < self.next_us {
            return None;
        }
        let bytes = self.rows as usize * width as usize * 4;
        let index = ((pts_us - self.next_us) / 1_000_000) as usize;
        Some(index.min(self.bands.len() / bytes - 1))
    }
}

pub trait Stream: Send {
    /// Blocks until the next unit; `None` ends the program. Waits observe
    /// `cancelled` at least every 250 ms and then fail.
    fn next(&mut self, cancelled: &AtomicBool) -> Result<Option<Unit>, String>;
    /// The platform encoder actually used, for diagnostics.
    fn encoder(&self) -> String {
        String::new()
    }
    /// Premultiplied RGBA at the output size; applies to frames encoded
    /// after this call. An all-transparent image clears the overlay.
    /// For blank streams install the first overlay and any countdown
    /// together before drawing frame zero. Replacements keep the same PTS.
    fn set_overlay(&mut self, rgba: &[u8], countdown: Option<&Countdown>) -> Result<(), String>;
}

/// Implementations must not call AppState synchronously.
pub trait Compositor: Send + Sync {
    /// Short stable name for diagnostics, e.g. `android_mediacodec`.
    fn name(&self) -> &'static str;
    fn open(&self, request: &Request) -> Result<Box<dyn Stream>, String>;
}

static COMPOSITOR: OnceLock<Arc<dyn Compositor>> = OnceLock::new();

/// Installs the platform compositor once, before casts start.
pub fn install(compositor: Arc<dyn Compositor>) -> Result<(), &'static str> {
    COMPOSITOR
        .set(compositor)
        .map_err(|_| "cast_compositor_already_installed")
}

pub fn installed() -> Option<Arc<dyn Compositor>> {
    COMPOSITOR.get().cloned()
}

/// The installed platform compositor's name, if any.
pub fn capability() -> Option<&'static str> {
    COMPOSITOR.get().map(|c| c.name())
}
