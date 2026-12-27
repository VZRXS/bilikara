// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The text and number formats of the Android bridge, kept out of the shell
//! so they are checked on every platform.
use super::failure::Failure;
use super::frame::{Copies, Copy, Frame, Matrix, Range, Storage, Track};
use super::select::Candidates;
use super::telemetry::{Counters, Marks, Sample, Stage, StreamFacts};
use super::{Countdown, Overlay, Rect};
use bilikara_rust::codec_selection::{CodecCandidate, CodecSide};
use std::borrow::Cow;

const MAX_LINES: usize = 256;

/// `HostCastCompositor.hardware`: the chip, then whether the encoder is a
/// hardware one and manages 1080p at 30 and at 60 pictures a second.
pub fn hardware(text: &str) -> Option<super::Hardware> {
    let flag = |text: &str| match text {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    };
    let mut fields = text.split('\t');
    let chip = fields.next()?.trim().chars().take(64).collect();
    let mut next = || fields.next().map(flag);
    let encoder = bilikara_rust::cast_capability::Encoder {
        hardware: next()?,
        fps30: next()?,
        fps60: next()?,
    };
    Some(super::Hardware { chip, encoder })
}

/// `HostCastCompositor.candidates`: codecs in platform order and the track.
pub fn candidates(text: &str) -> Result<(Candidates, Option<Track>), Failure> {
    let mut list = Candidates::default();
    let mut input = None;
    for line in text.lines().take(MAX_LINES) {
        let fields: Vec<_> = line.split('\t').collect();
        match fields[..] {
            ["I", width, height, rate, rotation, range, standard] => {
                let number = |text: &str| text.parse::<u32>().ok();
                input = Some(Track {
                    fps_milli: number(rate),
                    // The decoder's own surface layout is private to it: no
                    // pixel format, and its crop is part of the transform.
                    frame: Frame {
                        rotation: number(rotation).unwrap_or(0),
                        range: match range {
                            "1" => Some(Range::Full),
                            "2" => Some(Range::Limited),
                            _ => None,
                        },
                        matrix: match standard {
                            "1" => Some(Matrix::Bt709),
                            "2" | "4" => Some(Matrix::Bt601),
                            "6" => Some(Matrix::Bt2020),
                            _ => None,
                        },
                        ..Frame::whole(number(width).unwrap_or(0), number(height).unwrap_or(0))
                    },
                });
            }
            [
                role @ ("D" | "E"),
                name,
                canonical,
                hardware,
                software,
                vendor,
                supports,
                surface,
                restricted,
            ] => {
                let flag = |text: &str| match text {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                };
                let codec = CodecCandidate {
                    name: name.to_owned(),
                    canonical: (!canonical.is_empty()).then(|| canonical.to_owned()),
                    hardware: flag(hardware),
                    software_only: flag(software),
                    vendor: flag(vendor),
                    supports_format: flag(supports) == Some(true),
                    surface: flag(surface) == Some(true),
                    restricted: flag(restricted) == Some(true),
                };
                if role == "D" {
                    list.decoders.push(codec);
                } else {
                    list.encoders.push(codec);
                }
            }
            _ => {
                return Err(Failure::new(
                    super::FailureKind::Backend,
                    CodecSide::Pipeline,
                    "invalid codec list",
                ));
            }
        }
    }
    Ok((list, input))
}

/// `HostCastCompositor.setOverlay`: x, y, width and height of each changed
/// rectangle, their pixels one after another, and the visible rectangles.
pub struct Patch<'a> {
    pub rects: Vec<i32>,
    pub pixels: Cow<'a, [u8]>,
    pub visible: Vec<i32>,
}
impl<'a> Patch<'a> {
    /// Out of an image `width` pixels wide. GLES 2 cannot skip the rest of a
    /// row, so the rows of narrower rectangles are joined here, once.
    pub fn new(overlay: &Overlay<'a>, width: u32) -> Self {
        let changed = overlay.damage.unwrap_or(overlay.visible);
        let stride = width as usize * 4;
        let flat = |rects: &[Rect]| {
            let sides = rects.iter().flat_map(|r| [r.x, r.y, r.width, r.height]);
            sides.map(|side| side as i32).collect()
        };
        let pixels = match changed {
            [rect] if rect.width == width => Cow::Borrowed(
                &overlay.rgba[rect.y as usize * stride..rect.bottom() as usize * stride],
            ),
            _ => {
                let bytes = changed.iter().map(|r| r.area() as usize * 4).sum();
                let mut pixels = Vec::with_capacity(bytes);
                for rect in changed {
                    let (left, row) = (rect.x as usize * 4, rect.width as usize * 4);
                    for y in rect.y as usize..rect.bottom() as usize {
                        pixels.extend_from_slice(&overlay.rgba[y * stride + left..][..row]);
                    }
                }
                Cow::Owned(pixels)
            }
        };
        Self {
            rects: flat(changed),
            pixels,
            visible: flat(overlay.visible),
        }
    }
    /// The copies this bridge makes: joining the rows, then the Java arrays.
    pub fn copies(&self, countdown: Option<&Countdown>) -> Copies {
        let bands = countdown.map_or(0, |card| card.bands.len());
        let arrays = self.pixels.len() + bands;
        let mut copies = Copies::default().known(Copy::Overlay, 1, arrays as u64);
        if matches!(self.pixels, Cow::Owned(_)) {
            copies.add(Copy::Overlay, 1, self.pixels.len() as u64);
        }
        copies
    }
}

const TOTALS: usize = 16;

/// `HostCastCompositor.Telemetry.take`: totals, lost samples, then samples
/// packed as `stage << 40 | startup << 32 | microseconds`. `bridge` is what
/// the JNI side copied itself.
pub fn facts(values: &[i64], input: Option<Track>, output: Track, bridge: Copies) -> StreamFacts {
    if values.len() <= TOTALS {
        return StreamFacts::default();
    }
    let total = |index: usize| values[index].max(0) as u64;
    let mark = |index: usize| (values[index] > 0).then(|| values[index] as u64);
    let (uploads, uploaded) = (total(11), total(7) * 4);
    let at = |track: Track, exists: bool, pts: usize, storage: Option<Storage>| Track {
        frame: Frame {
            pts_us: exists.then(|| values[pts]),
            storage: storage.filter(|_| exists),
            ..track.frame
        },
        ..track
    };
    StreamFacts {
        samples: values[TOTALS + 1..]
            .iter()
            .filter_map(|packed| {
                Some(Sample {
                    stage: Stage::from_wire(u32::try_from(packed >> 40).ok()?)?,
                    startup: packed >> 32 & 1 == 1,
                    us: *packed as u32,
                })
            })
            .collect(),
        lost_samples: total(TOTALS),
        counters: Counters {
            frames: total(0),
            // A surface pipeline draws each decoded picture once.
            repeated: 0,
            held: total(2),
            planned_drops: total(3),
            unexpected_drops: total(4),
            encoder_queue_max: total(5),
            overlay_updates: total(6),
            overlay_pixels: total(7),
            blended_pixels: None,
            // Pictures only pass between surfaces: this code never copies,
            // uploads or reads one. The overlay is staged in a direct buffer
            // for each upload.
            copies: Copies::default()
                .known(Copy::Picture, 0, 0)
                .known(Copy::PictureUpload, 0, 0)
                .known(Copy::PictureReadback, 0, 0)
                .known(Copy::PictureGpu, 0, 0)
                .known(Copy::Overlay, uploads, uploaded)
                .known(Copy::OverlayUpload, uploads, uploaded)
                .known(Copy::Encoded, total(12), total(13))
                .plus(bridge),
        },
        marks: Marks {
            configured_us: mark(8),
            first_decoded_us: mark(9),
            first_composited_us: mark(10),
        },
        gpu_api: Some("gles2"),
        level: None,
        gpu_adapter: None,
        input: input.map(|track| at(track, values[9] > 0, 14, Some(Storage::SurfaceTexture))),
        // The encoder's input surface: its buffers belong to the codec.
        output: Some(at(output, values[0] > 0, 15, None)),
        decoder: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_and_its_encoder_keep_what_the_system_left_open() {
        let of = |text| hardware(text).map(|h| h.json());
        let known = of("QTI SM8550\t1\t1\t1").unwrap();
        assert_eq!(
            (&known["chip"], &known["speed"]),
            (&"QTI SM8550".into(), &"ample".into())
        );
        let old = of("qcom\t\t1\t").unwrap();
        assert_eq!(
            (&old["hardware"], &old["speed"]),
            (&serde_json::Value::Null, &"enough".into())
        );
        assert_eq!(of("chip\t0\t1\t1").unwrap()["speed"], "too_slow");
        assert!(of("\t\t\t").unwrap()["speed"].is_null());
        assert_eq!(of("chip\t1"), None);
    }

    #[test]
    fn codec_lists_keep_unknown_flags_unknown_and_reject_other_text() {
        let text = "I\t1920\t1080\t59940\t\t2\t1\n\
            D\tc2.vendor.avc.decoder\tc2.vendor.avc.decoder\t1\t0\t1\t1\t1\t0\n\
            D\tc2.vendor.avc.decoder.secure\t\t1\t0\t1\t1\t1\t1\n\
            E\tOMX.vendor.encoder\t\t\t\t\t0\t1\t0";
        let (list, input) = candidates(text).unwrap();
        let input = input.unwrap();
        assert_eq!((input.frame.width, input.fps_milli), (1920, Some(59_940)));
        assert_eq!(
            (input.frame.range, input.frame.matrix, input.frame.rotation),
            (Some(Range::Limited), Some(Matrix::Bt709), 0)
        );
        assert_eq!(input.frame.pts_us, None, "only announced");
        let turned = candidates("I\t1920\t1080\t\t90\t\t").unwrap().1.unwrap();
        assert_eq!((turned.frame.rotation, turned.frame.range), (90, None));
        assert_eq!(list.decoders.len(), 2);
        assert!(list.decoders[1].restricted);
        let encoder = &list.encoders[0];
        assert_eq!(
            (encoder.hardware, encoder.software_only, encoder.vendor),
            (None, None, None)
        );
        assert!(!encoder.supports_format && encoder.surface);
        assert!(candidates("D\tshort").is_err());
        assert!(candidates("").unwrap().0.encoders.is_empty());
    }

    #[test]
    fn patches_join_the_rows_of_what_changed_and_count_their_copies() {
        // Every pixel tells its place in a 6x4 image.
        let rgba: Vec<u8> = (0..24).flat_map(|n| [n, 0, 0, 255]).collect();
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        let places =
            |patch: &Patch| -> Vec<u8> { patch.pixels.chunks_exact(4).map(|p| p[0]).collect() };
        let (all, right) = ([rect(0, 0, 6, 4)], [rect(2, 0, 4, 2)]);
        let mut overlay = Overlay {
            rgba: &rgba,
            damage: Some(&[rect(0, 0, 2, 2), rect(4, 2, 2, 2)]),
            visible: &right,
            countdown: None,
        };
        let patch = Patch::new(&overlay, 6);
        assert_eq!(patch.rects, [0, 0, 2, 2, 4, 2, 2, 2]);
        assert_eq!(patch.visible, [2, 0, 4, 2]);
        assert_eq!(places(&patch), [0, 1, 6, 7, 16, 17, 22, 23]);
        let copied = |patch: &Patch, countdown| {
            let total = patch.copies(countdown).get(Copy::Overlay).unwrap();
            (total.count, total.bytes)
        };
        assert_eq!(copied(&patch, None), (2, 64));
        // The first picture of a stream is all that is visible of it.
        overlay.damage = None;
        let patch = Patch::new(&overlay, 6);
        assert_eq!(patch.rects, patch.visible);
        assert_eq!(places(&patch), [2, 3, 4, 5, 8, 9, 10, 11]);
        // Whole rows are already joined.
        overlay.visible = &all;
        let patch = Patch::new(&overlay, 6);
        assert!(matches!(patch.pixels, Cow::Borrowed(pixels) if pixels == rgba));
        let countdown = Countdown {
            next_us: 1,
            step_us: 1,
            area: right[0],
            bands: vec![0; 64],
        };
        assert_eq!(copied(&patch, Some(&countdown)), (1, 96 + 64));
        // Everything left the picture: nothing to upload, nothing to draw.
        overlay.visible = &[];
        let patch = Patch::new(&overlay, 6);
        assert!(patch.rects.is_empty() && patch.pixels.is_empty());
    }

    #[test]
    fn packed_facts_round_trip_and_short_arrays_say_nothing() {
        let mut values = vec![
            40, 38, 0, 2, 1, 3, 1, 2_073_600, 1500, 9000, 0, 1, 76, 900_000, 1_366_667, 1_300_000,
            5,
        ];
        values.push(7 << 40 | 1 << 32 | 12_345);
        values.push(99 << 40 | 7);
        let track = Track {
            frame: Frame {
                generation: 3,
                rotation: 90,
                ..Frame::whole(1920, 1080)
            },
            fps_milli: None,
        };
        let output = Track {
            frame: Frame {
                generation: 3,
                ..Frame::whole(1280, 720)
            },
            fps_milli: Some(30_000),
        };
        let bridge = Copies::default().known(Copy::Overlay, 1, 100);
        let facts = facts(&values, Some(track.clone()), output.clone(), bridge);
        assert_eq!(facts.lost_samples, 5);
        assert_eq!(
            facts.samples,
            [Sample {
                stage: Stage::Encode,
                startup: true,
                us: 12_345
            }]
        );
        assert_eq!(facts.counters.frames, 40);
        assert_eq!(facts.marks.first_decoded_us, Some(9000));
        assert_eq!(facts.marks.first_composited_us, None);
        let input = facts.input.unwrap().frame;
        assert_eq!(input.pts_us, Some(1_366_667));
        assert_eq!(input.storage, Some(Storage::SurfaceTexture));
        assert_eq!(facts.output.unwrap().frame.pts_us, Some(1_300_000));
        let copies = facts.counters.copies;
        let counted = |kind| {
            copies
                .get(kind)
                .map(|t: super::super::frame::Transfer| (t.count, t.bytes))
        };
        assert_eq!(counted(Copy::Overlay), Some((2, 8_294_500)));
        assert_eq!(counted(Copy::OverlayUpload), Some((1, 8_294_400)));
        assert_eq!(counted(Copy::Encoded), Some((76, 900_000)));
        assert_eq!(counted(Copy::PictureReadback), Some((0, 0)));
        assert_eq!(counted(Copy::EncoderInput), None);
        assert_eq!(
            super::facts(&[1, 2], None, Track::default(), Copies::default()),
            StreamFacts::default()
        );
        // Before the first picture there is a track, but no frame.
        let early = super::facts(&[0; 18], Some(track), output, Copies::default());
        assert_eq!(early.input.unwrap().frame.storage, None);
        assert_eq!(early.output.unwrap().frame.pts_us, None);
    }
}
