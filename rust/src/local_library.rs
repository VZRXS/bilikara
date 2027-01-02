// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Display text and local-only search. Inputs are individual names, never paths.
use icu_normalizer::ComposingNormalizerBorrowed;

mod extensions;
pub use extensions::VIDEO_EXTENSIONS;

pub const MAX_VIDEOS: usize = 20_000;
pub const MAX_LABEL: usize = 256;

pub fn video_candidate(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && !name.starts_with(['.', '~'])
            && !stem.ends_with('~')
            && VIDEO_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e))
    })
}

/// Unicode Bidi_Control. Keep the original bytes in the private locator only.
pub fn display_text(text: &str) -> std::borrow::Cow<'_, str> {
    let bidi = |c| matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    if text.contains(bidi) {
        text.replace(bidi, "").into()
    } else {
        text.into()
    }
}

/// The caller separately checks whether an empty value is allowed in this field.
pub fn valid_label(text: &str) -> bool {
    if text.chars().count() > MAX_LABEL || text.chars().any(char::is_control) {
        return false;
    }
    let normalized = ComposingNormalizerBorrowed::new_nfkc().normalize(text);
    let s = normalized.trim();
    !s.contains(['/', '\\'])
        && !matches!(s, "." | "..")
        && !(s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && s.as_bytes().get(1) == Some(&b':'))
}

/// Remove only the final extension. A second spaced dash makes the entire stem
/// ambiguous, even when the two separators share their intervening space.
pub fn split_name(filename: &str) -> Option<(&str, &str)> {
    let stem = filename.rsplit_once('.').map_or(filename, |(s, _)| s);
    if !valid_label(stem) || stem.trim().is_empty() {
        return None;
    }
    let mut separators = stem.match_indices(['-', '–', '—']).filter(|&(i, dash)| {
        stem[..i].ends_with(char::is_whitespace)
            && stem[i + dash.len()..].starts_with(char::is_whitespace)
    });
    if let Some((i, dash)) = separators.next() {
        let artist = stem[..i].trim();
        let title = stem[i + dash.len()..].trim();
        if separators.next().is_none()
            && !artist.is_empty()
            && !title.is_empty()
            && valid_label(artist)
            && valid_label(title)
        {
            return Some((title, artist));
        }
    }
    Some((stem.trim(), ""))
}

fn normalize(text: &str) -> String {
    let visible = display_text(text);
    let lower = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(&visible)
        .to_lowercase();
    let mut result = String::with_capacity(lower.len());
    for word in lower.split_whitespace() {
        if !result.is_empty() {
            result.push(' ');
        }
        for c in word.chars() {
            match c {
                'ァ'..='ヶ' | 'ヽ' | 'ヾ' => {
                    result.push(char::from_u32(c as u32 - 0x60).unwrap())
                }
                'ヷ'..='ヺ' => {
                    result.push(['わ', 'ゐ', 'ゑ', 'を'][c as usize - 'ヷ' as usize]);
                    result.push('\u{3099}');
                }
                _ => result.push(c),
            }
        }
    }
    result
}

/// Normalize once per revision. The original filename stays private even when
/// a user supplies a new title or artist.
pub struct SearchFields([String; 4]);

impl SearchFields {
    pub fn new(title: &str, artist: &str, filename: &str, folder: &str) -> Self {
        Self([title, artist, filename, folder].map(normalize))
    }

    pub fn sort_title(&self) -> &str {
        &self.0[0]
    }
}

pub struct Query(String);

impl Query {
    pub fn new(text: &str) -> Self {
        Self(normalize(text))
    }

    pub fn matches_title(&self, fields: &SearchFields) -> bool {
        self.0
            .split_ascii_whitespace()
            .all(|term| fields.sort_title().contains(term))
    }

    pub fn matches(&self, fields: &SearchFields) -> bool {
        self.0
            .split_ascii_whitespace()
            .all(|token| fields.0.iter().any(|field| field.contains(token)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directional_formatting_is_not_displayed_and_does_not_break_matching() {
        let raw = "林\u{200e}\u{200f}\u{61c} - \u{202e}空\u{2066}色\u{2069}.MP4";
        assert!(video_candidate(raw));
        assert_eq!(split_name(&display_text(raw)), Some(("空色", "林")));
        assert!(Query::new("空色").matches(&SearchFields::new("", "", raw, "")));
        assert!(
            VIDEO_EXTENSIONS
                .iter()
                .all(|ext| video_candidate(&format!("x.{ext}")))
        );
    }

    #[test]
    fn only_one_spaced_separator_splits_and_the_final_extension_is_removed() {
        for dash in ["-", "–", "—"] {
            let name = format!(" 林　{dash} 青.空 (Off Vocal) 🎵.mp4");
            assert_eq!(split_name(&name), Some(("青.空 (Off Vocal) 🎵", "林")));
        }
        for stem in ["A-B", "A - B - C", "A — - B", "- B", "A -", "A- B", "歌🎵"] {
            assert_eq!(split_name(&format!("{stem}.mov")), Some((stem, "")));
        }
    }

    #[test]
    fn labels_cannot_expose_paths_or_controls() {
        for invalid in ["..", "C:private", "x\u{0}", "/foo", "a\\b", "x\nb", "a／b"] {
            assert!(!valid_label(invalid));
            assert_eq!(split_name(&format!("{invalid}.mp4")), None);
        }
        assert!(!valid_label(&"あ".repeat(MAX_LABEL + 1)));
        assert!(valid_label("1:23"));
    }

    #[test]
    fn terms_can_match_different_fields_but_never_span_a_boundary() {
        let fields = SearchFields::new("ＮＥＷ　歌🎵", "ハル", "昔のｶﾞｯﾂ.MKV", "劇場  版");
        for query in [
            "",
            "  \t  ",
            "new  はる",
            "昔 版 　🎵",
            "ガッツ .mKv",
            "カ\u{3099}ッツ",
        ] {
            assert!(Query::new(query).matches(&fields));
        }
        for query in ["newx", "歌🎵はる", "歌 版 ない", "ge", "haru"] {
            assert!(!Query::new(query).matches(&fields));
        }
        assert_eq!(fields.sort_title(), "new 歌🎵");
        assert_eq!(normalize("ヷヺ ヴヽヾ"), "わ\u{3099}を\u{3099} ゔゝゞ");
    }

    #[test]
    fn extension_selects_candidates_but_does_not_claim_support() {
        for file in ["A.Mp4", "影片.TS", "演奏🎵.mkv", "B.rmVB"] {
            assert!(video_candidate(file));
        }
        for file in [
            ".skip.mp4",
            "~temp.mp4",
            "a.mp4.part",
            "a.mp4.jpg",
            "mp4",
            "a.mp3",
        ] {
            assert!(!video_candidate(file));
        }
    }
}
