//! What a receiver's test means for later casts, and what this machine's own
//! encoding speed allows.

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
    fn a_short_run_needs_reserve_before_it_counts_as_enough() {
        assert_eq!(encoding_speed(999), Speed::TooSlow);
        assert_eq!(encoding_speed(1_499), Speed::Tight);
        assert_eq!(encoding_speed(1_500), Speed::Enough);
        assert_eq!(encoding_speed(3_999), Speed::Enough);
        assert_eq!(encoding_speed(4_000), Speed::Ample);
    }
}
