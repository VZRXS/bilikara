// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Which country's shapes the Han characters take. The bundled font holds the
//! Japanese ones by default and the Chinese ones for text in a Chinese
//! language, 8900 of them. The text engine cannot say what language a text is
//! in, but it can switch features on: so the font's own substitutions for
//! Chinese and for Japanese are offered to it as two features by name.

use cosmic_text::{FeatureTag, FontFeatures};

/// The page's language, as far as its characters depend on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Han {
    #[default]
    Chinese,
    /// Chinese characters in an English page: every system's interface font
    /// brings none, and the page names Chinese fonts next.
    English,
    Japanese,
}
/// Chinese characters, Chinese punctuation between words, and both Japanese.
const TAGS: [&[u8; 4]; 3] = [b"zhsH", b"zhsP", b"janH"];

impl Han {
    pub fn named(language: &str) -> Option<Self> {
        match language {
            "zh" => Some(Self::Chinese),
            "en" => Some(Self::English),
            "ja" => Some(Self::Japanese),
            _ => None,
        }
    }
    pub(super) fn features(self) -> FontFeatures {
        let mut features = FontFeatures::new();
        for tag in match self {
            Self::Chinese => &TAGS[..2],
            Self::English => &TAGS[..1],
            Self::Japanese => &TAGS[2..],
        } {
            features.enable(FeatureTag::new(tag));
        }
        features
    }
}

fn u16_at(font: &[u8], at: usize) -> Option<usize> {
    let bytes = font.get(at..at + 2)?;
    Some(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
}
fn u32_at(font: &[u8], at: usize) -> Option<usize> {
    Some(u16_at(font, at)? << 16 | u16_at(font, at + 2)?)
}
/// The offset that a list of `size` byte records gives for `tag`.
fn record(font: &[u8], first: usize, count: usize, tag: &[u8; 4], size: usize) -> Option<usize> {
    let mut starts = (0..count).map(|n| first + n * size);
    starts.find(|at| font.get(*at..at + 4) == Some(tag))
}

/// Names the substitutions of `TAGS` in the font's list of features, and lists
/// them for text without a language. They take the places of two old national
/// standards nothing asks for, so the file keeps its size. None, and nothing
/// changed, for a font that is not built like the bundled one.
pub(super) fn offer(font: &mut [u8]) -> Option<()> {
    let table = record(font, 12, u16_at(font, 4)?, b"GSUB", 16)?;
    let table = u32_at(font, table + 8)?;
    let scripts = table + u16_at(font, table + 4)?;
    let features = table + u16_at(font, table + 6)?;
    let script = |font: &[u8], tag| {
        let found = record(font, scripts + 2, u16_at(font, scripts)?, tag, 6)?;
        Some(scripts + u16_at(font, found + 4)?)
    };
    // Where a list of features names the one called `tag`.
    let place = |font: &[u8], list: usize, tag: &[u8; 4]| {
        let mut places = (0..u16_at(font, list + 4)?).map(|n| list + 6 + n * 2);
        places.find(|at| {
            let record = u16_at(font, *at).map(|n| features + 2 + n * 6);
            record.and_then(|at| font.get(at..at + 4)) == Some(tag)
        })
    };
    let own = |font: &[u8], tag, language| {
        let script = script(font, tag)?;
        let found = record(font, script + 4, u16_at(font, script + 2)?, language, 6)?;
        let list = script + u16_at(font, found + 4)?;
        u16_at(font, place(font, list, b"locl")?)
    };
    let named = [
        own(font, b"hani", b"ZHS ")?,
        own(font, b"kana", b"ZHS ")?,
        own(font, b"hani", b"JAN ")?,
    ];
    let mut changes = Vec::new();
    // `DFLT` is what stands between words: a dash, a bracket.
    for (tag, chinese) in [(b"hani", 0), (b"kana", 0), (b"DFLT", 1)] {
        let script = script(font, tag)?;
        let list = script + u16_at(font, script)?;
        for (old, feature) in [(b"jp78", named[chinese]), (b"jp83", named[2])] {
            let index = u16::try_from(feature).ok()?.to_be_bytes();
            changes.push((place(font, list, old)?, index.to_vec()));
        }
    }
    for (feature, tag) in named.into_iter().zip(TAGS) {
        changes.push((features + 2 + feature * 6, tag.to_vec()));
    }
    for (at, bytes) in changes {
        font[at..at + bytes.len()].copy_from_slice(&bytes);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::{paint::Style, paint::Text, spoken};
    use super::*;
    use crate::native_host::AssetSource;
    use std::sync::Arc;

    fn glyphs(han: Han, text: &str) -> Vec<(u16, f32)> {
        let assets: AssetSource = Arc::new(|_| None);
        let mut fonts = spoken(&assets, han).unwrap();
        let text = Text::shape(&mut fonts, text, Style::new(100., 700), None);
        let runs = text.buffer.layout_runs();
        runs.flat_map(|run| run.glyphs.iter().map(|g| (g.glyph_id, g.w)))
            .collect()
    }

    #[test]
    fn characters_take_the_shapes_of_the_page_language() {
        // The same characters in both, and ones that differ.
        assert_eq!(glyphs(Han::Chinese, "中国"), glyphs(Han::Japanese, "中国"));
        for text in ["画", "音", "放", "夜に駆ける"] {
            let [zh, en, ja] = [Han::Chinese, Han::English, Han::Japanese].map(|h| glyphs(h, text));
            assert_ne!(zh, ja, "{text}");
            assert_eq!(zh, en, "{text}");
            let widths = |glyphs: &[(u16, f32)]| glyphs.iter().map(|g| g.1).collect::<Vec<_>>();
            assert_eq!(widths(&zh), widths(&ja), "{text}");
        }
        // The dash between a song and its singer is the East Asian one, which
        // fills its square, except between English words.
        let dash = |han| glyphs(han, "a — b")[2];
        assert_eq!(dash(Han::Chinese), dash(Han::Japanese));
        assert_eq!(dash(Han::Chinese).1, 100.);
        assert_ne!(dash(Han::English), dash(Han::Chinese));
        // An apostrophe in a Latin word stays one.
        for han in [Han::Chinese, Han::English, Han::Japanese] {
            assert!(glyphs(han, "Don’t")[3].1 < 50.);
        }
    }

    #[test]
    fn another_font_is_left_as_it_is() {
        for font in [vec![], vec![1, 2, 3], vec![0xff; 4096], vec![0; 4096]] {
            let mut same = font.clone();
            assert_eq!(offer(&mut same), None);
            assert_eq!(same, font);
        }
    }
}
