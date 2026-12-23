//! The text and number formats of the Android bridge, kept out of the shell
//! so they are checked on every platform.
use super::failure::Failure;
use super::select::Candidates;
use super::telemetry::{Counters, Marks, Sample, Stage, StreamFacts, VideoFacts};
use bilikara_rust::codec_selection::{CodecCandidate, CodecSide};

const MAX_LINES: usize = 256;

/// `HostCastCompositor.candidates`: codecs in platform order and the track.
pub fn candidates(text: &str) -> Result<(Candidates, Option<VideoFacts>), Failure> {
    let mut list = Candidates::default();
    let mut input = None;
    for line in text.lines().take(MAX_LINES) {
        let fields: Vec<_> = line.split('\t').collect();
        match fields[..] {
            ["I", width, height, rate, _rotation, range, standard] => {
                let number = |text: &str| text.parse::<u32>().ok();
                input = Some(VideoFacts {
                    width: number(width).unwrap_or(0),
                    height: number(height).unwrap_or(0),
                    fps_milli: number(rate),
                    // The decoder's own surface layout is private to it.
                    pixel_format: None,
                    range: match range {
                        "1" => Some("full"),
                        "2" => Some("limited"),
                        _ => None,
                    },
                    matrix: match standard {
                        "1" => Some("bt709"),
                        "2" | "4" => Some("bt601"),
                        "6" => Some("bt2020"),
                        _ => None,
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

const TOTALS: usize = 11;

/// `HostCastCompositor.Telemetry.take`: totals, lost samples, then samples
/// packed as `stage << 40 | startup << 32 | microseconds`.
pub fn facts(values: &[i64], input: Option<VideoFacts>, output: VideoFacts) -> StreamFacts {
    if values.len() <= TOTALS {
        return StreamFacts::default();
    }
    let total = |index: usize| values[index].max(0) as u64;
    let mark = |index: usize| (values[index] > 0).then(|| values[index] as u64);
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
            // Pictures only pass between surfaces: this code never copies or
            // reads one. What the codecs do inside stays unknown.
            full_frame_copies: Some(0),
            gpu_readbacks: Some(0),
        },
        marks: Marks {
            configured_us: mark(8),
            first_decoded_us: mark(9),
            first_composited_us: mark(10),
        },
        gpu_api: Some("gles2"),
        storage: Some("surface_texture"),
        input,
        output: Some(output),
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
        assert_eq!((input.width, input.fps_milli), (1920, Some(59_940)));
        assert_eq!(
            (input.range, input.matrix),
            (Some("limited"), Some("bt709"))
        );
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
        let mut values = vec![40, 38, 0, 2, 1, 3, 1, 2_073_600, 1500, 9000, 0, 5];
        values.push(7 << 40 | 1 << 32 | 12_345);
        values.push(99 << 40 | 7);
        let facts = facts(&values, None, VideoFacts::default());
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
        assert_eq!(
            super::facts(&[1, 2], None, VideoFacts::default()),
            StreamFacts::default()
        );
    }
}
