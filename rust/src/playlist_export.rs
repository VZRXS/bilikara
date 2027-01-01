// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Immutable playlist/history export interpretation. No host I/O or wire formats.
use crate::clean_display_title;
use regex::Regex;
use std::sync::OnceLock;

pub const DEFAULT_PAGE_SIZE: usize = 80;
pub const PROJECT_URL: &str = "https://github.com/VZRXS/bilikara";

/// An export carries a provider label, never a local file identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportSource {
    Bilibili,
    YouTube,
    Local,
}

impl ExportSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bilibili => "哔哩哔哩",
            Self::YouTube => "YouTube",
            Self::Local => "本地视频",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ExportEntry {
    pub source: Option<ExportSource>,
    pub title: String,
    pub display_title: String,
    pub requester_name: String,
    pub owner_name: String,
    pub owner_mid: String,
    pub resolved_url: String,
    pub original_url: String,
    pub key: String,
    pub part_title: String,
    pub request_count: Option<i64>,
    pub timestamp: Option<f64>,
}

impl ExportEntry {
    pub fn is_local(&self) -> bool {
        self.source == Some(ExportSource::Local)
    }

    pub fn image_title(&self) -> String {
        if self.is_local() {
            return self.display_title.clone();
        }
        let title = clean_display_title(&self.title, &self.display_title, &self.part_title);
        if title.is_empty() {
            "未命名歌曲".into()
        } else {
            title
        }
    }

    pub fn video_id(&self) -> String {
        if self.is_local() {
            return String::new();
        }
        static BV: OnceLock<Regex> = OnceLock::new();
        static AV: OnceLock<Regex> = OnceLock::new();
        let bv = BV.get_or_init(|| Regex::new(r"(?i)BV[0-9A-Za-z]+").unwrap());
        let av = AV.get_or_init(|| Regex::new(r"(?i)av\d+").unwrap());
        // A link by av number may stand beside one that names the BV of the same video.
        let links = [&self.resolved_url, &self.original_url, &self.key];
        [bv, av]
            .into_iter()
            .find_map(|id| links.iter().find_map(|link| id.find(link)))
            .map(|found| found.as_str().into())
            .unwrap_or_default()
    }

    pub fn csv_fields(&self, number: usize, time: String) -> [String; 11] {
        let mut result = [
            number.to_string(),
            self.display_title.clone(),
            self.video_id(),
            self.requester_name.clone(),
            self.owner_name.clone(),
            self.owner_mid.clone(),
            self.request_count.unwrap_or(1).max(1).to_string(),
            time,
            self.resolved_url.clone(),
            self.original_url.clone(),
            self.part_title.clone(),
        ];
        if self.is_local() {
            for column in [4, 5, 8, 9, 10] {
                result[column].clear();
            }
        }
        result
    }
}

pub fn ordered_entries(entries: &[ExportEntry]) -> Vec<&ExportEntry> {
    let mut ordered: Vec<_> = entries.iter().collect();
    // Stable sort retains input order for ties and undated entries.
    ordered.sort_by(
        |a, b| match (valid_time(a.timestamp), valid_time(b.timestamp)) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        },
    );
    ordered
}

pub fn valid_time(time: Option<f64>) -> Option<f64> {
    time.filter(|value| value.is_finite() && *value > 0.0)
}

/// A CSV cell that spreadsheet programs keep as text. Song titles, requester
/// and owner names are untrusted; a leading formula trigger is quoted.
pub fn spreadsheet_text_cell(value: &str) -> std::borrow::Cow<'_, str> {
    let formula = matches!(
        value.trim_start().chars().next(),
        Some('=' | '+' | '-' | '@')
    ) || value.starts_with(['\t', '\r']);
    if formula {
        format!("'{value}").into()
    } else {
        value.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordering_fields_and_title_contract() {
        let entries: Vec<_> = [None, Some(200.), Some(100.), Some(100.), Some(0.)]
            .into_iter()
            .enumerate()
            .map(|(i, timestamp)| ExportEntry {
                key: format!("av{}", i + 1),
                timestamp,
                ..Default::default()
            })
            .collect();
        assert_eq!(
            ordered_entries(&entries)
                .iter()
                .map(|e| e.video_id())
                .collect::<Vec<_>>(),
            ["av3", "av4", "av2", "av1", "av5"]
        );
        let entry = ExportEntry {
            title: "【ニコカラ】你好 [on vocal]".into(),
            display_title: "CSV title".into(),
            request_count: Some(-2),
            ..Default::default()
        };
        assert_eq!(entry.image_title(), "你好 [on vocal]");
        assert_eq!(entry.csv_fields(81, "local time".into())[0], "81");
        assert_eq!(entry.csv_fields(81, "local time".into())[1], "CSV title");
        assert_eq!(entry.csv_fields(81, "local time".into())[6], "1");
        assert_eq!(ExportEntry::default().image_title(), "未命名歌曲");
    }

    #[test]
    fn a_song_requested_by_its_av_number_is_listed_under_its_bv_number() {
        let entry = ExportEntry {
            resolved_url: "https://www.bilibili.com/video/av1004?p=1".into(),
            original_url: "av1004".into(),
            key: "BV1z84y1p7oS".into(),
            ..Default::default()
        };
        assert_eq!(entry.video_id(), "BV1z84y1p7oS");
        assert_eq!(
            entry.csv_fields(1, String::new())[8],
            "https://www.bilibili.com/video/av1004?p=1"
        );
    }

    #[test]
    fn spreadsheet_cells_never_start_a_formula() {
        for (value, expected) in [
            ("=SUM(1,2)", "'=SUM(1,2)"),
            ("  +1", "'  +1"),
            ("-ラブソング-", "'-ラブソング-"),
            ("@user", "'@user"),
            ("\tcmd", "'\tcmd"),
            ("\rcmd", "'\rcmd"),
            ("日本語 = title", "日本語 = title"),
            (
                "https://www.bilibili.com/video/BV1z84y1p7oS",
                "https://www.bilibili.com/video/BV1z84y1p7oS",
            ),
            ("2026-12-05 12:00:00", "2026-12-05 12:00:00"),
            ("", ""),
        ] {
            assert_eq!(spreadsheet_text_cell(value), expected, "{value:?}");
        }
    }
}
