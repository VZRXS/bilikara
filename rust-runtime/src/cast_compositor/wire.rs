//! The text and number formats of the Android bridge, kept out of the shell
//! so they are checked on every platform.
use super::failure::Failure;
use super::frame::{Copies, Copy, Frame, Matrix, Range, Storage, Track};
use super::select::Candidates;
use super::telemetry::{Counters, Marks, Sample, Stage, StreamFacts};
use bilikara_rust::codec_selection::{CodecCandidate, CodecSide};

const MAX_LINES: usize = 256;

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
