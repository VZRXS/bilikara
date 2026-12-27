// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The contract of one picture between decoder, compositor and encoder, for
//! memory planes and native textures alike. The companion fills it per picture
//! (`BmFrame` in `probe.h`), the Android bridge from the track and the times
//! its pipeline reports; [`Watch`] checks it and the report shows it.
//!
//! Left out on purpose until something produces them: a fence or semaphore
//! handle (every present storage is complete when it is handed over) and
//! an alpha mode (decoded pictures are opaque, and overlays are always
//! premultiplied RGBA, see `Stream::set_overlay`).
use serde::ser::{Serialize, SerializeMap, Serializer};
use std::collections::BTreeMap;

/// Where the pixels live. Each kind fixes its owner and its two rules: when a
/// picture may be read, and when its memory may be written again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    /// Planes in process memory, owned by the companion's buffer references.
    CpuPlanes,
    /// An Android decoder's output buffer, owned by the surface's queue.
    SurfaceTexture,
    /// Apple's decoder and compositor outputs, owned by buffer references.
    CvPixelBuffer,
    /// Windows textures of one device: an array slice of the decoder's pool
    /// or a texture of the compositor's, both owned by buffer references.
    D3d11Texture,
}
impl Storage {
    pub fn from_wire(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::CpuPlanes),
            2 => Some(Self::CvPixelBuffer),
            3 => Some(Self::D3d11Texture),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::CpuPlanes => "cpu_planes",
            Self::SurfaceTexture => "surface_texture",
            Self::CvPixelBuffer => "cv_pixel_buffer",
            Self::D3d11Texture => "d3d11_texture",
        }
    }
    /// When the next stage may read it.
    pub fn readable(self) -> &'static str {
        match self {
            Self::CpuPlanes => "on_return",
            // The queue's own fence makes the GPU wait, not this code.
            Self::SurfaceTexture => "after_surface_update",
            // Decoded: when the decoder's callback returned. Composed: the
            // companion first waits for the command buffer.
            Self::CvPixelBuffer => "on_return",
            // Decoding and drawing share one device context. The encoder is
            // not on it: the companion waits for the drawing first.
            Self::D3d11Texture => "in_submission_order",
        }
    }
    /// When its memory may be written again.
    pub fn reusable(self) -> &'static str {
        match self {
            // The companion copies the picture when it cannot wait.
            Self::CpuPlanes => "last_reference_dropped",
            Self::SurfaceTexture => "next_surface_update",
            // An encoder may read on after dropping its frame reference, so
            // the companion holds one until the picture's packet is out.
            Self::CvPixelBuffer | Self::D3d11Texture => "after_encoded_packet",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Yuv420p,
    /// The same samples with U and V interleaved in one plane.
    Nv12,
}
impl PixelFormat {
    pub fn from_wire(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::Yuv420p),
            2 => Some(Self::Nv12),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Yuv420p => "yuv420p",
            Self::Nv12 => "nv12",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}
impl Matrix {
    pub fn from_wire(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::Bt601),
            2 => Some(Self::Bt709),
            3 => Some(Self::Bt2020),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Bt601 => "bt601",
            Self::Bt709 => "bt709",
            Self::Bt2020 => "bt2020",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Limited,
    Full,
}
impl Range {
    pub fn from_wire(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::Limited),
            2 => Some(Self::Full),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Limited => "limited",
            Self::Full => "full",
        }
    }
}

/// `None` is always "not known", never a default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The segment it belongs to, from `Recorder::begin_segment`.
    pub generation: u64,
    /// Source time. `None` while only the file announced the picture.
    pub pts_us: Option<i64>,
    pub duration_us: Option<i64>,
    pub storage: Option<Storage>,
    pub format: Option<PixelFormat>,
    pub matrix: Option<Matrix>,
    pub range: Option<Range>,
    /// Of the resource, which may be larger than what is shown.
    pub width: u32,
    pub height: u32,
    /// The part to show: x, y, width, height.
    pub visible: [u32; 4],
    /// Clockwise degrees still missing until it is upright.
    pub rotation: u32,
}
impl Frame {
    pub fn whole(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            visible: [0, 0, width, height],
            ..Default::default()
        }
    }
    fn fits(&self) -> bool {
        let [x, y, width, height] = self.visible;
        let inside = |at: u32, length: u32, of: u32| {
            length > 0 && at.checked_add(length).is_some_and(|end| end <= of)
        };
        inside(x, width, self.width) && inside(y, height, self.height)
    }
}

/// A picture and the nominal rate of its track or output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub frame: Frame,
    pub fps_milli: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fault {
    /// Pictures of an earlier segment arrived after the next one began.
    Stale,
    TimeReversed,
    /// Shows something outside its resource, or nothing.
    Geometry,
    /// The encoder got a picture that is not upright: this compositor does
    /// not apply the track's rotation.
    NotUpright,
}
impl Fault {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stale => "stale",
            Self::TimeReversed => "time_reversed",
            Self::Geometry => "geometry",
            Self::NotUpright => "not_upright",
        }
    }
}

/// Checks the pictures a pipeline reports. It only counts: a broken promise
/// is a defect to find in a report, not a reason to stop a running song.
#[derive(Default)]
pub struct Watch {
    generation: u64,
    newest: [Option<i64>; 2],
    faults: BTreeMap<Fault, u64>,
}
impl Watch {
    pub fn begin(&mut self) -> u64 {
        self.generation += 1;
        self.newest = [None; 2];
        self.generation
    }
    /// False for pictures of another segment: nothing else reported with them
    /// may be used either.
    pub fn accept(&mut self, input: Option<&Frame>, output: Option<&Frame>) -> bool {
        let frames = [input, output];
        if frames
            .iter()
            .flatten()
            .any(|f| f.generation != self.generation)
        {
            self.count(Fault::Stale);
            return false;
        }
        for (side, frame) in frames.into_iter().enumerate() {
            let Some(frame) = frame else { continue };
            if !frame.fits() {
                self.count(Fault::Geometry);
            }
            if let Some(pts) = frame.pts_us {
                // The same picture may be reported again.
                if self.newest[side].is_some_and(|newest| pts < newest) {
                    self.count(Fault::TimeReversed);
                }
                self.newest[side] = Some(pts);
                if side == 1 && frame.rotation != 0 {
                    self.count(Fault::NotUpright);
                }
            }
        }
        true
    }
    fn count(&mut self, fault: Fault) {
        *self.faults.entry(fault).or_default() += 1;
    }
    /// Newest decoded picture and newest one handed to the encoder.
    pub fn newest(&self) -> [Option<i64>; 2] {
        self.newest
    }
    pub fn faults(&self) -> BTreeMap<&'static str, u64> {
        self.faults.iter().map(|(f, n)| (f.name(), *n)).collect()
    }
}

/// Explicit copies between a decoded picture and its encoded unit, by this
/// application and the libraries it ships. Wire values of `BM_COPY_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Copy {
    Picture,
    PictureUpload,
    PictureReadback,
    PictureGpu,
    /// Into the input buffer of a system encoder, by the bundled libav.
    EncoderInput,
    Overlay,
    OverlayUpload,
    Encoded,
}
impl Copy {
    pub const ALL: [Self; 8] = [
        Self::Picture,
        Self::PictureUpload,
        Self::PictureReadback,
        Self::PictureGpu,
        Self::EncoderInput,
        Self::Overlay,
        Self::OverlayUpload,
        Self::Encoded,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::Picture => "picture",
            Self::PictureUpload => "picture_upload",
            Self::PictureReadback => "picture_readback",
            Self::PictureGpu => "picture_gpu",
            Self::EncoderInput => "encoder_input",
            Self::Overlay => "overlay",
            Self::OverlayUpload => "overlay_upload",
            Self::Encoded => "encoded",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Transfer {
    pub count: u64,
    pub bytes: u64,
}

/// `null` in the report where a path cannot know, or has no such copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Copies([Option<Transfer>; Copy::ALL.len()]);
impl Copies {
    pub fn get(&self, kind: Copy) -> Option<Transfer> {
        self.0[kind as usize]
    }
    /// States that the path counts this kind, even if there are none.
    pub fn known(mut self, kind: Copy, count: u64, bytes: u64) -> Self {
        self.add(kind, count, bytes);
        self
    }
    pub fn add(&mut self, kind: Copy, count: u64, bytes: u64) {
        let total = self.0[kind as usize].get_or_insert_default();
        total.count += count;
        total.bytes += bytes;
    }
    pub fn plus(mut self, other: Self) -> Self {
        for kind in Copy::ALL {
            if let Some(more) = other.get(kind) {
                self.add(kind, more.count, more.bytes);
            }
        }
        self
    }
}
impl Serialize for Copies {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(Copy::ALL.len()))?;
        for kind in Copy::ALL {
            map.serialize_entry(kind.name(), &self.get(kind))?;
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(generation: u64, pts_us: i64) -> Frame {
        Frame {
            generation,
            pts_us: Some(pts_us),
            ..Frame::whole(1920, 1080)
        }
    }

    #[test]
    fn a_late_report_of_an_earlier_segment_is_refused_as_a_whole() {
        let mut watch = Watch::default();
        let first = watch.begin();
        assert!(watch.accept(Some(&picture(first, 10)), Some(&picture(first, 5))));
        let second = watch.begin();
        assert_ne!(first, second);
        assert!(!watch.accept(Some(&picture(second, 0)), Some(&picture(first, 40))));
        assert_eq!(watch.newest(), [None, None], "nothing of it was used");
        assert!(watch.accept(Some(&picture(second, 0)), None));
        assert!(watch.accept(None, None), "no picture yet is no fault");
        assert_eq!(watch.faults(), BTreeMap::from([("stale", 1)]));
    }

    #[test]
    fn times_geometry_and_rotation_are_checked_and_only_counted() {
        let mut watch = Watch::default();
        let generation = watch.begin();
        let good = picture(generation, 100);
        assert!(watch.accept(Some(&good), Some(&good)));
        assert!(watch.accept(Some(&good), Some(&good)), "seen again");
        assert!(watch.faults().is_empty());
        assert!(watch.accept(Some(&picture(generation, 99)), None));
        for visible in [
            [0, 0, 0, 1080],
            [2, 0, 1920, 1080],
            [u32::MAX, 0, 2, 1080],
            [0, 8, 1920, 1080],
        ] {
            let frame = Frame {
                visible,
                ..good.clone()
            };
            assert!(watch.accept(Some(&frame), None));
        }
        // A decoder may hand over a turned picture; the encoder may not get one.
        let turned = Frame {
            rotation: 90,
            ..good.clone()
        };
        assert!(watch.accept(Some(&turned), Some(&good)));
        assert!(watch.accept(Some(&turned), Some(&turned)));
        assert_eq!(
            watch.faults(),
            BTreeMap::from([("geometry", 4), ("not_upright", 1), ("time_reversed", 1)])
        );
        // Cropped padding of an aligned texture is fine.
        let padded = Frame {
            height: 1088,
            ..picture(generation, 200)
        };
        assert!(watch.accept(Some(&padded), None));
        assert_eq!(watch.faults()["geometry"], 4);
    }

    #[test]
    fn copies_keep_unknown_apart_from_none_and_name_every_kind() {
        let one = Copies::default()
            .known(Copy::Picture, 0, 0)
            .known(Copy::Overlay, 2, 800);
        let sum = one.plus(Copies::default().known(Copy::Overlay, 1, 200));
        assert_eq!(
            sum.get(Copy::Picture),
            Some(Transfer::default()),
            "known zero"
        );
        assert_eq!(sum.get(Copy::PictureReadback), None, "unknown");
        assert_eq!(
            sum.get(Copy::Overlay),
            Some(Transfer {
                count: 3,
                bytes: 1000
            })
        );
        let json = serde_json::to_value(sum).unwrap();
        assert_eq!(json.as_object().unwrap().len(), Copy::ALL.len());
        assert_eq!(json["picture_readback"], serde_json::Value::Null);
        assert_eq!(json["picture"]["count"], 0);
    }

    #[test]
    fn unknown_wire_values_stay_unknown() {
        assert_eq!(Storage::from_wire(1), Some(Storage::CpuPlanes));
        for value in [0, 9, u32::MAX] {
            assert_eq!(Storage::from_wire(value), None);
            assert_eq!(PixelFormat::from_wire(value), None);
            assert_eq!(Matrix::from_wire(value), None);
            assert_eq!(Range::from_wire(value), None);
        }
        for storage in [
            Storage::CpuPlanes,
            Storage::SurfaceTexture,
            Storage::CvPixelBuffer,
            Storage::D3d11Texture,
        ] {
            assert!(!storage.readable().is_empty() && !storage.reusable().is_empty());
        }
    }
}
