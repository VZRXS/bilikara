// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use cosmic_text::{Metrics, Weight, Wrap};
use std::sync::Arc;

fn shipped() -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path.join("../static/fonts/SourceHanSans-VF.ttf")).unwrap()
}

/// Only the shipped font, as on a system that lets nobody read its fonts.
fn alone() -> (FontSystem, String) {
    let mut db = fontdb::Database::new();
    let id = db.load_font_source(fontdb::Source::Binary(Arc::new(shipped())))[0];
    let face = db.face(id).unwrap().clone();
    db.remove_face(id);
    for weight in [Weight(400), Weight(700)] {
        db.push_face_info(fontdb::FaceInfo {
            weight,
            ..face.clone()
        });
    }
    let family = face.families[0].0.clone();
    (
        FontSystem::new_with_locale_and_db("zh-CN".into(), db),
        family,
    )
}

fn shape(system: &mut FontSystem, value: &str, attrs: &Attrs) -> Buffer {
    let mut buffer = Buffer::new(system, Metrics::new(32., 32.));
    buffer.set_wrap(system, Wrap::None);
    buffer.set_text(system, value, attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(system, false);
    buffer
}

#[test]
fn a_hole_covers_what_a_reader_takes_for_one_character() {
    let (mut system, family) = alone();
    let attrs = Attrs::new()
        .family(Family::Name(&family))
        .weight(Weight(700));
    let mut holes = |value| {
        let buffer = shape(&mut system, value, &attrs);
        let holes = missing(&buffer, value, |glyph, _| glyph.glyph_id == 0).into_iter();
        holes.map(|range| &value[range]).collect::<Vec<_>>()
    };
    assert!(holes("晴天 ♥♡★♪ 한글 Ünïcødé — 2 / 12").is_empty());
    assert_eq!(holes("歌❤️と⭐\nŁódź 1️⃣ ✨"), ["❤️", "⭐", "Ł", "1️⃣", "✨"]);
    assert_eq!(holes("👨‍👩‍👧家"), ["👨‍👩‍👧"]);
}

#[test]
fn neighbors_of_one_family_stay_together() {
    let value = "あ😀🎤❤い";
    let at = |text: &str| {
        let start = value.find(text).unwrap();
        start..start + text.len()
    };
    let holes = vec![at("😀"), at("🎤"), at("❤")];
    let lend = |text: &str| match text {
        "❤" => Some("symbols".to_owned()),
        _ => Some("emoji".to_owned()),
    };
    let named = |family: &str| Some(family.to_owned());
    assert_eq!(
        spans(value, holes.clone(), lend),
        [
            (at("あ"), None),
            (at("😀🎤"), named("emoji")),
            (at("❤"), named("symbols")),
            (at("い"), None)
        ]
    );
    // What nobody has stays where it is.
    assert!(spans(value, holes.clone(), |_| None).is_empty());
    let only = |text: &str| (text == "🎤").then(|| "emoji".to_owned());
    assert_eq!(
        spans(value, holes, only),
        [
            (at("あ😀"), None),
            (at("🎤"), named("emoji")),
            (at("❤い"), None)
        ]
    );
    let whole = "😀";
    let all = spans(whole, vec![0..whole.len(); 1], lend);
    assert_eq!(all, [(0..whole.len(), named("emoji"))]);
}

/// The lent tables are enough for the engine: the same glyphs at the same
/// places as with the whole file.
#[test]
fn a_font_without_outlines_lays_text_out() {
    let file = shipped();
    let number = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let count = usize::from(u16::from_be_bytes([file[4], file[5]]));
    let tables = (0..count).filter_map(|n| {
        let at = 12 + n * 16;
        let tag: [u8; 4] = file[at..at + 4].try_into().unwrap();
        let (start, length) = (number(at + 8), number(at + 12));
        (![*b"glyf", *b"loca", *b"gvar", *b"name", *b"post"].contains(&tag))
            .then(|| (tag, file[start..start + length].to_vec()))
    });
    let (mut system, family) = alone();
    let lent = font_file(tables.collect());
    assert!(lent.len() < file.len() / 2);
    let face = system.db().faces().next().unwrap().clone();
    system.db_mut().push_face_info(fontdb::FaceInfo {
        source: fontdb::Source::Binary(Arc::new(lent)),
        families: vec![("lent".into(), fontdb::Language::English_UnitedStates)],
        weight: Weight(400),
        ..face
    });
    let value = "歌❤い";
    let spans = [(0..3, None), (3..6, None), (6..9, Some("lent".to_owned()))];
    let attrs = Attrs::new().family(Family::Name(&family));
    let mut buffer = shape(&mut system, value, &attrs);
    let glyphs = |buffer: &Buffer| {
        let runs = buffer.layout_runs();
        let glyphs = runs.flat_map(|run| run.glyphs.to_vec());
        glyphs.collect::<Vec<_>>()
    };
    let before = glyphs(&buffer);
    set_spans(&mut system, &mut buffer, value, &spans, &attrs);
    let after = glyphs(&buffer);
    let facts = |glyphs: &[cosmic_text::LayoutGlyph]| {
        let facts = glyphs.iter().map(|g| (g.glyph_id, g.x, g.w));
        facts.collect::<Vec<_>>()
    };
    assert_eq!(facts(&before), facts(&after));
    assert_eq!(before[0].font_id, after[0].font_id);
    assert_ne!(before[2].font_id, after[2].font_id);
}

/// What iOS does for every text, here also on macOS: the characters that were
/// boxes on the TV have glyphs, and each of them has ink.
#[cfg(target_vendor = "apple")]
#[test]
fn the_system_lends_what_the_shipped_font_lacks() {
    let (mut system, family) = alone();
    let (mut lent, mut cache) = (Lent::default(), SwashCache::new());
    let value = "歌❤⭐✨❄☀⚡😀🎤1️⃣👨‍👩‍👧 łőžź 𝓛𝑳 ไทย عربي עבר ꒰ᴗ꒱ 한글";
    // Bold first: the lighter text must not take the bold letters over.
    for weight in [700, 400] {
        let attrs = Attrs::new()
            .family(Family::Name(&family))
            .weight(Weight(weight));
        let mut buffer = Buffer::new(&mut system, Metrics::new(32., 32.));
        buffer.set_wrap(&mut system, Wrap::None);
        lent.set_text(&mut system, &mut buffer, value, &attrs);
        let left = missing(&buffer, value, |glyph, _| glyph.glyph_id == 0);
        assert!(left.is_empty(), "{left:?} at {weight}");
        let (mut colors, mut masks) = (0, 0);
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let name = system.db().face(glyph.font_id).unwrap().families[0]
                    .0
                    .clone();
                let text = &run.text[glyph.start..glyph.end];
                if text.chars().any(|letter| "łőžźไทย".contains(letter)) {
                    assert!(name.starts_with("system:"), "{text} of {name}");
                    assert_eq!(name.contains("Bold"), weight == 700, "{text} of {name}");
                }
                if !name.starts_with("system:") {
                    continue;
                }
                assert!(glyph.w >= 0., "{text} of {name}");
                let key = glyph.physical((0.4, 0.), 1.).cache_key;
                lent.prepare(&mut cache, key);
                let image = cache.get_image(&mut system, key).clone().unwrap();
                let place = image.placement;
                let pixels = (place.width * place.height) as usize;
                assert!(place.width <= 96 && place.height <= 96, "{text}: {place:?}");
                match image.content {
                    cosmic_text::SwashContent::Color => {
                        assert_eq!(image.data.len(), pixels * 4);
                        let tinted = |p: &[u8]| p[3] > 200 && p[0].abs_diff(p[2]) > 40;
                        colors += usize::from(image.data.chunks_exact(4).any(tinted));
                    }
                    _ => {
                        assert_eq!(image.data.len(), pixels);
                        masks += usize::from(image.data.iter().any(|alpha| *alpha > 200));
                    }
                }
            }
        }
        assert!(
            colors >= 6 && masks >= 12,
            "{colors} colored, {masks} plain"
        );
    }
    // Asked once for each weight; nothing is lent for what the text has.
    let plain = Attrs::new().family(Family::Name(&family));
    let mut buffer = Buffer::new(&mut system, Metrics::new(32., 32.));
    let faces = system.db().len();
    lent.set_text(&mut system, &mut buffer, "晴天 ♥ 한글", &plain);
    assert_eq!(system.db().len(), faces);
}
