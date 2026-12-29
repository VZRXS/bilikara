// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What bilikara does not play from Bilibili: licensed works, courses and paid videos.
//! It decides from what Bilibili says about a video. Whether the work is free at the
//! moment, or the account has paid for it, makes no difference and is no input.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedContent {
    /// Series, films, documentaries and shows that Bilibili has the license for.
    Licensed,
    Course,
    /// Videos for an uploader's supporters, and videos or series sold one by one.
    Paid,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentMarks<'a> {
    /// Path of the page to which Bilibili sends a viewer of this video, if any.
    pub page_path: &'a str,
    pub supporters_only: bool,
    pub sold: bool,
}

pub fn refused_content(marks: &ContentMarks) -> Option<RefusedContent> {
    refused_page(marks.page_path)
        .or_else(|| (marks.supporters_only || marks.sold).then_some(RefusedContent::Paid))
}

/// The kind of a page on bilibili.com that never shows an ordinary video.
pub fn refused_page(path: &str) -> Option<RefusedContent> {
    match path.trim_start_matches('/').split('/').next() {
        Some("bangumi") => Some(RefusedContent::Licensed),
        Some("cheese") => Some(RefusedContent::Course),
        _ => None,
    }
}

/// A reply with less than the whole video is the sample of one that has to be paid for.
/// Containers round their length, so a small difference means nothing.
pub fn sample_only(offered_ms: u64, whole_ms: u64) -> bool {
    offered_ms > 0 && whole_ms.saturating_sub(offered_ms) > 5_000 && offered_ms < whole_ms / 20 * 19
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_licensed_page_decides_before_anything_else() {
        for (path, kind) in [
            ("/bangumi/play/ep733316", Some(RefusedContent::Licensed)),
            ("/bangumi/play/ss28747", Some(RefusedContent::Licensed)),
            ("/cheese/play/ep556", Some(RefusedContent::Course)),
            ("/video/BV1z84y1p7oS", None),
            ("/festival/2026bnj", None),
            ("/bangumiverse", None),
            ("", None),
        ] {
            assert_eq!(refused_page(path), kind, "{path}");
            let marks = ContentMarks {
                page_path: path,
                ..Default::default()
            };
            assert_eq!(refused_content(&marks), kind, "{path}");
            let paid = ContentMarks {
                sold: true,
                ..marks
            };
            assert_eq!(refused_content(&paid), kind.or(Some(RefusedContent::Paid)));
        }
    }

    #[test]
    fn supporters_and_sold_videos_are_paid() {
        for (supporters_only, sold) in [(true, false), (false, true), (true, true)] {
            assert_eq!(
                refused_content(&ContentMarks {
                    page_path: "",
                    supporters_only,
                    sold
                }),
                Some(RefusedContent::Paid)
            );
        }
        assert_eq!(refused_content(&ContentMarks::default()), None);
    }

    #[test]
    fn a_sample_is_clearly_shorter_than_the_video() {
        // The first pair is a real reply: three minutes of a video of ten.
        for (offered, whole, sample) in [
            (180_300, 623_642, true),
            (60_000, 78_000, true),
            (164_778, 164_778, false),
            (164_000, 164_778, false),
            (4_000, 9_000, false),
            (600_000, 605_500, false),
            (180_000, 0, false),
            (0, 180_000, false),
        ] {
            assert_eq!(sample_only(offered, whole), sample, "{offered}/{whole}");
        }
    }
}
