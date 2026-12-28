// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Characters that the shipped font does not have, for the cast pictures and
//! the exported images: emoji, some hearts and stars, Thai, Arabic and others.
//!
//! Most systems keep their fonts in files, which the text engine searches by
//! itself. An app on iOS cannot rely on reading those files. There the system is
//! asked for a font per missing character: it gives the tables needed to lay the
//! text out, and draws the glyphs itself, color emoji included.

use cosmic_text::{Attrs, Buffer, CacheKey, FontSystem, Shaping, SwashCache, fontdb};
#[cfg(any(test, target_vendor = "apple"))]
use cosmic_text::{Family, LayoutGlyph};
#[cfg(any(test, target_vendor = "apple"))]
use std::ops::Range;

#[cfg(target_vendor = "apple")]
#[path = "system_fonts/apple.rs"]
mod apple;

/// Adds the fonts that the system keeps in files.
pub(crate) fn load(db: &mut fontdb::Database) {
    // The search of the font database knows no folder on Android, and none on
    // iOS that an app could read.
    #[cfg(target_os = "android")]
    db.load_fonts_dir("/system/fonts");
    #[cfg(not(target_os = "android"))]
    db.load_system_fonts();
}

/// Fonts lent by the system. It belongs to one `FontSystem`, whose IDs it uses.
#[derive(Default)]
pub(crate) struct Lent {
    #[cfg(target_vendor = "apple")]
    fonts: apple::Fonts,
}

impl Lent {
    /// Sets and shapes the text. What no font of the database has is set again
    /// in one that the system lends.
    pub fn set_text(
        &mut self,
        system: &mut FontSystem,
        buffer: &mut Buffer,
        value: &str,
        attrs: &Attrs,
    ) {
        buffer.set_text(system, value, attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(system, false);
        #[cfg(target_vendor = "apple")]
        {
            // Every lent character is lent again: the engine by itself takes the
            // one it met first, bold or not.
            let missing = missing(buffer, value, |glyph, text| {
                glyph.glyph_id == 0
                    || self.fonts.owns(glyph.font_id)
                    || takes_apart(system, glyph, text)
            });
            let spans = spans(value, missing, |text| {
                self.fonts.lend(system, text, attrs.weight)
            });
            set_spans(system, buffer, value, &spans, attrs);
        }
    }

    /// Call it before a glyph is drawn: the system draws those of its own fonts.
    pub fn prepare(&self, cache: &mut SwashCache, key: CacheKey) {
        #[cfg(target_vendor = "apple")]
        if !matches!(cache.image_cache.get(&key), Some(Some(_)))
            && let Some(image) = self.fonts.image(key)
        {
            cache.image_cache.insert(key, Some(image));
        }
        #[cfg(not(target_vendor = "apple"))]
        let _ = (cache, key);
    }
}

/// The font has no such letter, only its base and an accent, which then stands
/// beside the base instead of above it.
#[cfg(target_vendor = "apple")]
fn takes_apart(system: &mut FontSystem, glyph: &LayoutGlyph, text: &str) -> bool {
    let mut letters = text.chars();
    let (Some(letter), None) = (letters.next(), letters.next()) else {
        return false;
    };
    !letter.is_ascii()
        && letter.is_alphanumeric()
        && (system.get_font(glyph.font_id, glyph.font_weight))
            .is_some_and(|font| font.as_swash().charmap().map(letter) == 0)
}

/// Where the shaped text is `absent`, in bytes of `value`, whole characters as a
/// reader counts them: a digit in a keycap goes with its cap.
#[cfg(any(test, target_vendor = "apple"))]
fn missing(
    buffer: &Buffer,
    value: &str,
    mut absent: impl FnMut(&LayoutGlyph, &str) -> bool,
) -> Vec<Range<usize>> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut starts = Vec::with_capacity(buffer.lines.len());
    let mut at = 0;
    for line in &buffer.lines {
        starts.push(at);
        at += line.text().len() + line.ending().as_str().len();
    }
    let mut holes: Vec<Range<usize>> = Vec::new();
    for run in buffer.layout_runs() {
        let start = starts[run.line_i];
        for glyph in run.glyphs {
            if absent(glyph, &run.text[glyph.start..glyph.end]) {
                holes.push(start + glyph.start..start + glyph.end);
            }
        }
    }
    if holes.is_empty() {
        return holes;
    }
    let whole = value.grapheme_indices(true).filter_map(|(at, text)| {
        let range = at..at + text.len();
        let absent = (holes.iter()).any(|hole| hole.start < range.end && range.start < hole.end);
        (absent && !text.trim().is_empty()).then_some(range)
    });
    whole.collect()
}

/// The text in pieces, each with the family that `lend` names for it. Neighbors
/// of one family stay together, because they may join.
#[cfg(any(test, target_vendor = "apple"))]
fn spans(
    value: &str,
    missing: Vec<Range<usize>>,
    mut lend: impl FnMut(&str) -> Option<String>,
) -> Vec<(Range<usize>, Option<String>)> {
    let mut spans: Vec<(Range<usize>, Option<String>)> = Vec::new();
    for range in missing {
        let Some(family) = lend(&value[range.clone()]) else {
            continue;
        };
        let end = spans.last().map_or(0, |(range, _)| range.end);
        match spans.last_mut() {
            Some((last, Some(name))) if last.end == range.start && *name == family => {
                last.end = range.end;
                continue;
            }
            _ if end < range.start => spans.push((end..range.start, None)),
            _ => {}
        }
        spans.push((range, Some(family)));
    }
    if let Some(end) = spans.last().map(|(range, _)| range.end)
        && end < value.len()
    {
        spans.push((end..value.len(), None));
    }
    spans
}

#[cfg(any(test, target_vendor = "apple"))]
fn set_spans(
    system: &mut FontSystem,
    buffer: &mut Buffer,
    value: &str,
    spans: &[(Range<usize>, Option<String>)],
    attrs: &Attrs,
) {
    if spans.is_empty() {
        return;
    }
    let parts = spans.iter().map(|(range, family)| {
        let attrs = match family {
            Some(name) => attrs.clone().family(Family::Name(name)),
            None => attrs.clone(),
        };
        (&value[range.clone()], attrs)
    });
    buffer.set_rich_text(system, parts, attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(system, false);
}

/// The tables as one font file, enough to lay text out without any outline.
#[cfg(any(test, target_vendor = "apple"))]
fn font_file(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let power = count.checked_ilog2().unwrap_or(0);
    let range = (1_u16 << power) * 16;
    let mut file = 0x0001_0000_u32.to_be_bytes().to_vec();
    for value in [
        count,
        range,
        power as u16,
        (count * 16).saturating_sub(range),
    ] {
        file.extend(value.to_be_bytes());
    }
    let mut at = 12 + tables.len() * 16;
    for (tag, bytes) in &tables {
        file.extend(tag);
        // Nobody checks the sums.
        for value in [0, at as u32, bytes.len() as u32] {
            file.extend(value.to_be_bytes());
        }
        at += bytes.len().next_multiple_of(4);
    }
    for (_, bytes) in &tables {
        file.extend(bytes);
        file.resize(file.len().next_multiple_of(4), 0);
    }
    file
}

#[cfg(test)]
#[path = "system_fonts/tests.rs"]
mod tests;
