// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Platform video compositor for the composited cast (L2, external video).
//!
//! A platform with a hardware pipeline (Android: MediaCodec decode -> GL
//! overlay -> MediaCodec encode) installs one compositor at startup. The cast
//! producer opens one stream per program and pulls encoded H.264 units from
//! it; the companion muxes them with the L1 audio. Platforms without one use
//! the companion's own transcoder instead. Rust owns the overlay pixels, the
//! choice of components (`select`), the failure classes, the contract of a
//! picture between the stages (`frame`) and the bounded facts reported about
//! a run (`telemetry`).
pub mod area;
pub mod failure;
pub mod hardware;
mod ladder;
mod pulse;
pub mod select;
pub mod switches;
pub mod telemetry;
pub mod wire;

pub use crate::experimental_libav::live_audio::frame;
#[cfg(feature = "cast-skia")]
pub use crate::native_host::cast_session::overlay::{Board, Drawer, Video};
pub use area::Rect;
pub use bilikara_rust::codec_selection::{CodecCandidate, CodecSide};
pub use bilikara_rust::overlay_ladder::{OverlayFault, OverlayLevel};
pub use failure::{Failure, FailureKind};
pub use hardware::{Hardware, hardware};
pub use select::Session;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

/// The App came back to the screen: composing starts with the graphics device
/// again.
pub(crate) fn back_on_screen() {
    ladder::forget(&ladder::process());
}

/// For reports: a call into the companion never came back in this process.
pub(crate) fn lost_call() -> bool {
    ladder::lost(&ladder::process())
}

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
    /// Stamped on every picture reported for this stream (`frame::Frame`).
    pub generation: u64,
}

/// The first image of a blank card is the ordinary overlay. The pictures of
/// its countdown then replace only `area`, in order; no notice reaches it.
/// Times are source PTS in microseconds, never encoder output times.
#[derive(Clone)]
pub struct Countdown {
    pub next_us: i64,
    /// How long each picture stands; the last one stays.
    pub step_us: i64,
    pub area: Rect,
    /// Tightly packed pictures of `area`.
    pub bands: Vec<u8>,
}

/// What the shell's own drawing thread does with it.
#[cfg(test)]
impl Countdown {
    pub(crate) fn band_index(&self, pts_us: i64) -> Option<usize> {
        if pts_us < self.next_us {
            return None;
        }
        let bytes = self.area.area() as usize * 4;
        let index = ((pts_us - self.next_us) / self.step_us) as usize;
        Some(index.min(self.bands.len() / bytes - 1))
    }
    pub(crate) fn second(&self, index: usize) -> &[u8] {
        let bytes = self.area.area() as usize * 4;
        &self.bands[index * bytes..(index + 1) * bytes]
    }
}

/// One change of the overlay, for the pictures drawn after it.
#[derive(Clone, Copy)]
pub struct Overlay<'a> {
    /// The whole picture, premultiplied RGBA at the output size.
    pub rgba: &'a [u8],
    /// Where it differs from the one before. `None` for the first picture of
    /// a stream, or when `visible` is the whole picture: all of it is new.
    pub damage: Option<&'a [Rect]>,
    /// Where it is not empty, without overlap. Nothing else needs drawing.
    pub visible: &'a [Rect],
    /// A new schedule, for blank streams. Without one the last stays valid.
    pub countdown: Option<&'a Countdown>,
}

pub trait Stream: Send {
    /// Blocks until the next unit; `None` ends the program. Waits observe
    /// `cancelled` at least every 250 ms and never last forever: a pipeline
    /// without output fails with a typed reason.
    fn next(&mut self, cancelled: &AtomicBool) -> Result<Option<Unit>, Failure>;
    /// Applies to pictures drawn after this call. For blank streams install
    /// the first overlay and any countdown together before drawing frame
    /// zero. Replacements keep the same PTS.
    fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String>;
    /// Below `Regional` every update has to bring the whole picture. It may go
    /// down between two units; what was sent before is then lost.
    fn overlay_level(&self) -> OverlayLevel {
        OverlayLevel::Regional
    }
    /// Takes complete scenes instead, for the life of this stream.
    #[cfg(feature = "cast-skia")]
    fn board(&self) -> Option<&Arc<Board>> {
        None
    }
    /// Hands the facts gathered so far to the session's recorder.
    fn observe(&mut self) {}
}

/// Implementations must not call AppState synchronously.
pub trait Compositor: Send + Sync {
    /// Short stable name for diagnostics, e.g. `android_mediacodec`.
    fn name(&self) -> &'static str;
    /// `session` lasts for one published output, across its segments.
    fn open(&self, request: &Request, session: &Arc<Session>) -> Result<Box<dyn Stream>, Failure>;
    /// What the system says about the chip and its encoder; asked once.
    fn hardware(&self) -> Option<Hardware> {
        None
    }
}

static COMPOSITOR: OnceLock<Arc<dyn Compositor>> = OnceLock::new();

/// Installs the platform compositor once, before casts start.
pub fn install(compositor: Arc<dyn Compositor>) -> Result<(), &'static str> {
    COMPOSITOR
        .set(compositor)
        .map_err(|_| "cast_compositor_already_installed")?;
    hardware::learn(COMPOSITOR.get().expect("just set"));
    Ok(())
}

pub fn installed() -> Option<Arc<dyn Compositor>> {
    #[cfg(test)]
    if let Some(replacement) = &*tests::REPLACEMENT.lock().unwrap_or_else(|e| e.into_inner()) {
        return Some(replacement.clone());
    }
    COMPOSITOR.get().cloned()
}

/// The installed platform compositor's name, if any.
pub fn capability() -> Option<&'static str> {
    COMPOSITOR.get().map(|c| c.name())
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod fixture_encoder;
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Session tests swap the platform; they are serialized by their App lock.
    pub(super) static REPLACEMENT: Mutex<Option<Arc<dyn Compositor>>> = Mutex::new(None);

    pub(super) fn replacement() -> Option<Arc<dyn Compositor>> {
        REPLACEMENT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) struct Replaced;
    pub(crate) fn replace(compositor: Arc<dyn Compositor>) -> Replaced {
        *REPLACEMENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(compositor);
        Replaced
    }
    impl Drop for Replaced {
        fn drop(&mut self) {
            *REPLACEMENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}
