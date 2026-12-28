// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Structured provider facts only. Neither titles nor viewer entitlements
//! participate in admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Series,
    Course,
    Supporters,
    Paid,
    Vip,
    Preview,
    DurationMismatch,
    NoMedia,
    YoutubeRestricted,
}

impl Block {
    pub fn code(self) -> &'static str {
        match self {
            Self::Series => "content_series",
            Self::Course => "content_course",
            Self::Supporters => "content_supporters",
            Self::Paid => "content_paid",
            Self::Vip => "content_vip",
            Self::Preview => "content_preview",
            Self::DurationMismatch => "content_duration_mismatch",
            Self::NoMedia => "content_no_media",
            Self::YoutubeRestricted => "content_youtube_restricted",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        [
            Self::Series,
            Self::Course,
            Self::Supporters,
            Self::Paid,
            Self::Vip,
            Self::Preview,
            Self::DurationMismatch,
            Self::NoMedia,
            Self::YoutubeRestricted,
        ]
        .into_iter()
        .find(|b| b.code() == code)
    }

    // Only affirmative platform flags authorize retiring a published artifact.
    pub fn confirms_restriction(self) -> bool {
        matches!(
            self,
            Self::Series | Self::Course | Self::Supporters | Self::Paid | Self::Vip | Self::Preview
        )
    }
}

#[derive(Default)]
pub struct VideoFacts<'a> {
    pub redirect_path: &'a str,
    pub lesson: bool,
    pub supporters: bool,
    pub paid: bool,
    pub vip: bool,
    pub preview: bool,
}

pub fn metadata(f: VideoFacts<'_>) -> Result<(), Block> {
    if f.redirect_path.starts_with("/bangumi/play/") {
        Err(Block::Series)
    } else if f.lesson || f.redirect_path.starts_with("/cheese/") {
        Err(Block::Course)
    } else if f.supporters {
        Err(Block::Supporters)
    } else if f.paid {
        Err(Block::Paid)
    } else if f.vip {
        Err(Block::Vip)
    } else if f.preview {
        Err(Block::Preview)
    } else {
        Ok(())
    }
}

// Tolerance for rounding and unequal audio/video tails.
// Compare only tracks of this part. A shorter picture alone is normal.
pub const MIN_SLACK_SECONDS: f64 = 5.0;
pub const RELATIVE_SLACK: f64 = 0.02;

pub fn playback(
    has_media: bool,
    expected: Option<f64>,
    durations: impl IntoIterator<Item = f64>,
) -> Result<(), Block> {
    if !has_media {
        return Err(Block::NoMedia);
    }
    let longest = durations
        .into_iter()
        .filter(|d| d.is_finite() && *d > 0.0)
        .reduce(f64::max);
    if expected.zip(longest).is_some_and(|(full, actual)| {
        full.is_finite() && actual < full - MIN_SLACK_SECONDS.max(full * RELATIVE_SLACK)
    }) {
        return Err(Block::DurationMismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_gate_requires_an_explicit_marker() {
        assert_eq!(metadata(VideoFacts::default()), Ok(()));
        assert_eq!(
            metadata(VideoFacts {
                redirect_path: "/video/BV1xx411c7mD",
                ..Default::default()
            }),
            Ok(())
        );
        for (reason, path) in [
            (Block::Series, "/bangumi/play/ep1"),
            (Block::Course, "/cheese/play/ep1"),
            (Block::Supporters, ""),
            (Block::Paid, ""),
            (Block::Vip, ""),
            (Block::Preview, ""),
        ] {
            let facts = VideoFacts {
                redirect_path: path,
                supporters: reason == Block::Supporters,
                paid: reason == Block::Paid,
                vip: reason == Block::Vip,
                preview: reason == Block::Preview,
                ..Default::default()
            };
            assert_eq!(metadata(facts), Err(reason));
            assert_eq!(Block::from_code(reason.code()), Some(reason));
            assert!(reason.confirms_restriction());
        }
        for reason in [
            Block::DurationMismatch,
            Block::NoMedia,
            Block::YoutubeRestricted,
        ] {
            assert_eq!(Block::from_code(reason.code()), Some(reason));
            assert!(!reason.confirms_restriction());
        }
        assert_eq!(Block::from_code("video_check_deferred"), None);
    }

    #[test]
    fn content_gate_part_boundaries() {
        for (full, a, b, ok) in [
            (30., 25., 0., true),
            (30., 24.99, 0., false),
            (300., 294., 20., true),
            (300., 293., 0., false),
            (247., 241.868, 247., true),
            (60., 60., 5., true),
            (90., 0., 0., true),
        ] {
            assert_eq!(playback(true, Some(full), [a, b]).is_ok(), ok);
        }
        assert_eq!(playback(false, None, []), Err(Block::NoMedia));
        assert!(!Block::NoMedia.confirms_restriction());
        let mismatch = playback(true, Some(180.), [30.]).unwrap_err();
        assert_eq!(mismatch, Block::DurationMismatch);
        assert!(!mismatch.confirms_restriction());
        assert!(Block::Preview.confirms_restriction());
    }
}
