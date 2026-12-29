// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a receiver's test means for later casts, what this machine's own
//! encoder allows, and which picture "automatic" makes of both.

/// `None`: not tried, or nobody could tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    /// Pictures of this machine's encoder over live delivery.
    pub composited: Option<bool>,
    /// The picture size changed within one address.
    pub size_change: Option<bool>,
    /// A song's own stream, live or as a finished file.
    pub live: Option<bool>,
    pub file: Option<bool>,
    pub mp4: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Live,
    File,
    Mp4,
}

impl Evidence {
    /// What "automatic" uses for pure media. Live comes first when it works:
    /// it is the default, and a file says nothing against it.
    pub fn delivery(&self) -> Option<Delivery> {
        [
            (self.live, Delivery::Live),
            (self.file, Delivery::File),
            (self.mp4, Delivery::Mp4),
        ]
        .into_iter()
        .find_map(|(works, delivery)| (works == Some(true)).then_some(delivery))
    }

    /// Whether live delivery reached the screen with any content.
    pub fn any_live(&self) -> Option<bool> {
        match (self.live, self.composited) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (None, None) => None,
            _ => Some(false),
        }
    }
}

/// Media time per wall time of a short composited encode, in thousandths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    /// Slower than playback.
    TooSlow,
    /// A warm phone or a busy computer would fall behind.
    Tight,
    Enough,
    /// Twice the pictures would still leave the same reserve.
    Ample,
}

pub fn encoding_speed(milli: u32) -> Speed {
    match milli {
        0..1_000 => Speed::TooSlow,
        1_000..1_500 => Speed::Tight,
        1_500..4_000 => Speed::Enough,
        _ => Speed::Ample,
    }
}

/// What a phone's system says about its H.264 encoder at 1080p. Nothing is
/// measured: a short run on a cool phone says little about an evening.
/// `None`: the system does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Encoder {
    pub hardware: Option<bool>,
    pub fps30: Option<bool>,
    pub fps60: Option<bool>,
}

impl Encoder {
    pub fn speed(&self) -> Option<Speed> {
        match (self.hardware, self.fps30, self.fps60) {
            (Some(false), ..) | (_, Some(false), _) => Some(Speed::TooSlow),
            (_, _, Some(true)) => Some(Speed::Ample),
            (_, Some(true), _) => Some(Speed::Enough),
            _ => None,
        }
    }
}

/// Whether an iPhone or iPad has an A12 or a newer chip, by its model
/// identifier: `iPhone11,x` and `iPad8,x` are the first ones with it.
pub fn apple_a12_or_newer(model: &str) -> Option<bool> {
    let (first, name) = [("iPhone", 11), ("iPad", 8)]
        .into_iter()
        .find_map(|(family, first)| Some((first, model.strip_prefix(family)?)))?;
    let generation: u32 = name.split(',').next()?.parse().ok()?;
    Some(generation >= first)
}

/// What the television shows by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// The song's own video and nothing else.
    Songs,
    /// Composited screens between the songs' own videos.
    Transitions,
}

/// The picture of "automatic". Composited screens need a receiver that showed
/// them in a test and a machine known to keep up; anything unknown is no. A
/// picture composited throughout is never automatic: it costs every song its
/// own pictures and the machine its reserve for a whole evening, for notices
/// that not everybody wants.
pub fn recommended(receiver: &Evidence, machine: Option<Speed>) -> Shown {
    match (receiver.composited, machine) {
        (Some(true), Some(Speed::Tight | Speed::Enough | Speed::Ample)) => Shown::Transitions,
        _ => Shown::Songs,
    }
}

/// kbit/s of "automatic" for a composited picture. Twice the pictures share
/// the same bits, but neighbours resemble each other: half as much again
/// keeps the look. A smaller picture of `height` lines needs about half.
pub fn usual_bit_rate(frame_rate: u32, height: u32) -> u32 {
    match (height >= 1080, frame_rate > 30) {
        (true, true) => 12_000,
        (true, false) => 8_000,
        (false, true) => 6_000,
        (false, false) => 4_000,
    }
}

/// Whether the machine could make `frame_rate` composited pictures a second;
/// `None` when it is not known. Measured speeds are those of 30 pictures.
pub fn keeps_up(machine: Option<Speed>, milli: Option<u32>, frame_rate: u32) -> Option<bool> {
    let slow = machine? == Speed::TooSlow;
    if frame_rate <= 30 {
        return Some(!slow);
    }
    match (machine?, milli) {
        (Speed::Ample, _) => Some(true),
        (Speed::Enough, None) => None,
        (_, milli) => Some(milli.is_some_and(|milli| milli >= 2_000)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_stays_the_choice_whenever_it_works() {
        let all = Evidence {
            composited: Some(true),
            size_change: Some(true),
            live: Some(true),
            file: Some(true),
            mp4: Some(true),
        };
        assert_eq!(all.delivery(), Some(Delivery::Live));
        let refused = Evidence {
            live: Some(false),
            ..all
        };
        assert_eq!(refused.delivery(), Some(Delivery::File));
        let only_mp4 = Evidence {
            file: Some(false),
            ..refused
        };
        assert_eq!(only_mp4.delivery(), Some(Delivery::Mp4));
        // An open question chooses nothing, and neither does a refusal alone.
        assert_eq!(Evidence::default().delivery(), None);
        let nothing = Evidence {
            live: Some(false),
            file: Some(false),
            mp4: Some(false),
            ..Evidence::default()
        };
        assert_eq!(nothing.delivery(), None);
    }

    #[test]
    fn live_delivery_is_refused_only_by_a_test_of_it() {
        let of = |live, composited| {
            Evidence {
                live,
                composited,
                file: Some(true),
                ..Evidence::default()
            }
            .any_live()
        };
        assert_eq!(of(None, None), None);
        assert_eq!(of(None, Some(true)), Some(true));
        assert_eq!(of(Some(false), Some(true)), Some(true));
        assert_eq!(of(Some(false), None), Some(false));
        assert_eq!(of(None, Some(false)), Some(false));
    }

    #[test]
    fn automatic_composes_only_what_both_sides_are_known_to_manage() {
        let shown = Evidence {
            composited: Some(true),
            ..Evidence::default()
        };
        for (machine, picture) in [
            (None, Shown::Songs),
            (Some(Speed::TooSlow), Shown::Songs),
            (Some(Speed::Tight), Shown::Transitions),
            (Some(Speed::Enough), Shown::Transitions),
            (Some(Speed::Ample), Shown::Transitions),
        ] {
            assert_eq!(recommended(&shown, machine), picture, "{machine:?}");
            for composited in [None, Some(false)] {
                let receiver = Evidence {
                    composited,
                    live: Some(true),
                    ..Evidence::default()
                };
                assert_eq!(recommended(&receiver, machine), Shown::Songs);
            }
        }
        let usual = |height| [30, 60].map(|rate| usual_bit_rate(rate, height));
        assert_eq!(usual(1080), [8_000, 12_000]);
        assert_eq!(usual(720), [4_000, 6_000]);
    }

    #[test]
    fn a_phone_is_judged_by_what_its_system_says() {
        let of = |hardware, fps30, fps60| {
            let encoder = Encoder {
                hardware,
                fps30,
                fps60,
            };
            encoder.speed()
        };
        assert_eq!(of(None, None, None), None);
        assert_eq!(of(Some(true), None, None), None);
        assert_eq!(
            of(Some(false), Some(true), Some(true)),
            Some(Speed::TooSlow)
        );
        assert_eq!(of(Some(true), Some(false), None), Some(Speed::TooSlow));
        assert_eq!(of(Some(true), Some(true), None), Some(Speed::Enough));
        assert_eq!(of(Some(true), Some(true), Some(false)), Some(Speed::Enough));
        assert_eq!(of(Some(true), Some(true), Some(true)), Some(Speed::Ample));
        for (model, newer) in [
            ("iPhone8,1", Some(false)),
            ("iPhone10,6", Some(false)),
            ("iPhone11,2", Some(true)),
            ("iPhone17,3", Some(true)),
            ("iPad7,11", Some(false)),
            ("iPad8,1", Some(true)),
            ("arm64", None),
            ("iPhone", None),
        ] {
            assert_eq!(apple_a12_or_newer(model), newer, "{model}");
        }
    }

    #[test]
    fn a_higher_picture_rate_needs_a_machine_that_is_twice_as_fast() {
        assert_eq!(keeps_up(None, None, 30), None);
        assert_eq!(keeps_up(Some(Speed::TooSlow), Some(700), 30), Some(false));
        assert_eq!(keeps_up(Some(Speed::Tight), Some(1_200), 30), Some(true));
        assert_eq!(keeps_up(Some(Speed::Tight), Some(1_200), 60), Some(false));
        assert_eq!(keeps_up(Some(Speed::Enough), Some(1_900), 60), Some(false));
        assert_eq!(keeps_up(Some(Speed::Enough), Some(2_000), 60), Some(true));
        assert_eq!(keeps_up(Some(Speed::Enough), None, 60), None);
        assert_eq!(keeps_up(Some(Speed::Ample), None, 60), Some(true));
        assert_eq!(keeps_up(Some(Speed::TooSlow), None, 60), Some(false));
    }

    #[test]
    fn a_short_run_needs_reserve_before_it_counts_as_enough() {
        assert_eq!(encoding_speed(999), Speed::TooSlow);
        assert_eq!(encoding_speed(1_499), Speed::Tight);
        assert_eq!(encoding_speed(1_500), Speed::Enough);
        assert_eq!(encoding_speed(3_999), Speed::Enough);
        assert_eq!(encoding_speed(4_000), Speed::Ample);
    }
}
