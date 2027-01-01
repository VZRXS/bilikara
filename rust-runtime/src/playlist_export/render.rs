// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::{ExportError, ImageExportRequest, PROJECT_URL, format_time};
use crate::system_fonts::{self, Lent};
use bilikara_rust::playlist_export::ExportEntry;
use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, SwashCache, Weight, Wrap, fontdb,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

type SharedFonts = Arc<Mutex<Fonts>>;
static FONTS: OnceLock<Mutex<Option<(PathBuf, SharedFonts)>>> = OnceLock::new();
const WIDTH: usize = 1600;
const ROW_HEIGHT: usize = 104;
const TABLE_Y: usize = 292;
const HEADER_HEIGHT: usize = 62;
// Row cards sit 10 px below the header band and end 18 px above the frame.
const ROW_INSET: usize = 20;
const ROW_CARD: usize = 88;
const CELL_X: i32 = 108;
const CELL_SIZE: f32 = 24.;
const CELL_LINE: f32 = 29.;
const CELL_LINES: usize = 3;
// Six columns inside the row card's rounded corners. The time and video ID are
// fixed-width; their spare room goes to titles and names.
const COLUMNS: [(&str, i32); 6] = [
    ("#", 64),
    ("标题", 518),
    ("BV 号", 230),
    ("点歌人", 192),
    ("UP 主", 232),
    ("时间", 160),
];

pub(super) struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    lent: Lent,
    family: String,
    #[cfg(test)]
    primary: fontdb::ID,
}

pub(super) fn font_resources(path: &Path) -> Result<SharedFonts, ExportError> {
    if !path.is_absolute() {
        return Err(ExportError::new(
            "invalid_request",
            "Export font path must be absolute",
        ));
    }
    let mut resources = FONTS
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| ExportError::new("font_unavailable", "Export font cache is unavailable"))?;
    if let Some((cached_path, fonts)) = resources.as_ref()
        && cached_path == path
    {
        return Ok(Arc::clone(fonts));
    }
    let data = std::fs::read(path).map_err(|_| {
        ExportError::new(
            "font_unavailable",
            "Bundled Source Han Sans export font is unavailable",
        )
    })?;
    let mut db = fontdb::Database::new();
    let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(data)));
    let primary = *ids.first().ok_or_else(|| {
        ExportError::new(
            "font_unavailable",
            "Bundled export font could not be parsed",
        )
    })?;
    let family = db
        .face(primary)
        .and_then(|face| face.families.first())
        .map(|family| family.0.clone())
        .ok_or_else(|| ExportError::new("font_unavailable", "Bundled export font has no family"))?;
    // Installed fonts bring symbols and Emoji, without a subprocess or runtime
    // font downloads.
    system_fonts::load(&mut db);
    db.set_sans_serif_family(family.clone());
    // Prefer the bundled face even if another installed copy shares its name.
    let duplicates: Vec<_> = db
        .faces()
        .filter(|face| face.id != primary && face.families.iter().any(|f| f.0 == family))
        .map(|f| f.id)
        .collect();
    for id in duplicates {
        db.remove_face(id);
    }
    let mut system = FontSystem::new_with_locale_and_db("zh-CN".into(), db);
    for weight in [450, 800] {
        if system.get_font(primary, Weight(weight)).is_none() {
            return Err(ExportError::new(
                "font_unavailable",
                "Bundled export font could not be loaded",
            ));
        }
    }
    let fonts = Arc::new(Mutex::new(Fonts {
        system,
        cache: SwashCache::new(),
        lent: Lent::default(),
        family,
        #[cfg(test)]
        primary,
    }));
    *resources = Some((path.to_owned(), Arc::clone(&fonts)));
    Ok(fonts)
}

impl Fonts {
    fn shape(
        &mut self,
        text: &str,
        size: f32,
        weight: u16,
        width: f32,
        line_height: f32,
    ) -> Buffer {
        let mut buffer = Buffer::new(&mut self.system, Metrics::new(size, line_height));
        buffer.set_size(&mut self.system, Some(width), None);
        buffer.set_wrap(&mut self.system, Wrap::WordOrGlyph);
        let attrs = Attrs::new()
            .family(Family::Name(&self.family))
            .weight(Weight(weight));
        (self.lent).set_text(&mut self.system, &mut buffer, text, &attrs);
        buffer
    }

    #[allow(clippy::too_many_arguments)]
    fn layout(
        &mut self,
        text: &str,
        size: f32,
        weight: u16,
        width: f32,
        line_height: f32,
        max_lines: usize,
        missing: &mut BTreeSet<String>,
    ) -> Buffer {
        let mut value = text.trim().to_owned();
        let initial = self.shape(&value, size, weight, width, line_height);
        let mut absent = BTreeSet::new();
        for run in initial.layout_runs() {
            for glyph in run.glyphs.iter().filter(|g| g.glyph_id == 0) {
                if let Some(cluster) = run.text.get(glyph.start..glyph.end) {
                    absent.extend(cluster.chars().filter(|c| {
                        !c.is_whitespace() && !matches!(*c, '\u{200d}' | '\u{fe0e}' | '\u{fe0f}')
                    }));
                }
            }
        }
        // If no installed font covers a character, expose its identity visibly
        // instead of accepting a blank glyph. This is not a semantic fallback.
        if !absent.is_empty() {
            value = value
                .chars()
                .map(|c| {
                    if absent.contains(&c) {
                        let name = format!("U+{:04X}", c as u32);
                        missing.insert(name.clone());
                        format!("[{name}]")
                    } else {
                        c.to_string()
                    }
                })
                .collect();
        }
        let mut buffer = if absent.is_empty() {
            initial
        } else {
            self.shape(&value, size, weight, width, line_height)
        };
        if buffer.layout_runs().count() > max_lines {
            let run = buffer.layout_runs().nth(max_lines - 1).unwrap();
            let line_offset: usize = buffer
                .lines
                .iter()
                .take(run.line_i)
                .map(|line| line.text().len() + line.ending().as_str().len())
                .sum();
            let end = run.glyphs.iter().map(|g| g.end).max().unwrap_or(0);
            value.truncate((line_offset + end).min(value.len()));
            loop {
                let fitted = format!("{}...", value.trim_end());
                buffer = self.shape(&fitted, size, weight, width, line_height);
                if buffer.layout_runs().count() <= max_lines || value.is_empty() {
                    break;
                }
                value.pop();
            }
        }
        buffer
    }

    fn check_raster(&mut self, buffer: &Buffer) -> Result<(), ExportError> {
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let visible = run.text.get(glyph.start..glyph.end).is_some_and(|text| {
                    text.chars().any(|c| {
                        !c.is_whitespace()
                            && !c.is_control()
                            && !matches!(
                                c,
                                '\u{200d}'
                                    | '\u{fe0e}'
                                    | '\u{fe0f}'
                                    | '\u{200b}'
                                    | '\u{200c}'
                                    | '\u{2060}'
                                    | '\u{feff}'
                            )
                    })
                });
                let key = glyph.physical((0., run.line_y), 1.).cache_key;
                self.lent.prepare(&mut self.cache, key);
                if visible && self.cache.get_image(&mut self.system, key).is_none() {
                    return Err(ExportError::new(
                        "render_failed",
                        "An export text glyph could not be rasterized",
                    ));
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        image: &mut Canvas,
        x: i32,
        y: i32,
        value: &str,
        size: f32,
        weight: u16,
        width: f32,
        max_lines: usize,
        fill: u32,
        missing: &mut BTreeSet<String>,
    ) -> Result<(), ExportError> {
        let buffer = self.layout(value, size, weight, width, size * 1.25, max_lines, missing);
        self.draw(image, x, y, &buffer, fill)
    }

    /// Table cells center their one to three lines in the row card.
    #[allow(clippy::too_many_arguments)]
    fn cell(
        &mut self,
        image: &mut Canvas,
        x: i32,
        card_top: i32,
        value: &str,
        width: f32,
        fill: u32,
        missing: &mut BTreeSet<String>,
    ) -> Result<(), ExportError> {
        let buffer = self.layout(value, CELL_SIZE, 450, width, CELL_LINE, CELL_LINES, missing);
        let height = buffer.layout_runs().count() as f32 * CELL_LINE;
        let y = card_top + ((ROW_CARD as f32 - height) / 2.) as i32;
        self.draw(image, x, y, &buffer, fill)
    }

    fn draw(
        &mut self,
        image: &mut Canvas,
        x: i32,
        y: i32,
        buffer: &Buffer,
        fill: u32,
    ) -> Result<(), ExportError> {
        self.check_raster(buffer)?;
        let color = Color::rgb((fill >> 16) as u8, (fill >> 8) as u8, fill as u8);
        buffer.draw(
            &mut self.system,
            &mut self.cache,
            color,
            |dx, dy, w, h, color| {
                for py in 0..h {
                    for px in 0..w {
                        image.blend(x + dx + px as i32, y + dy + py as i32, color);
                    }
                }
            },
        );
        Ok(())
    }
}

pub fn prewarm_fonts(path: &Path) -> Result<(), ExportError> {
    let resources = font_resources(path)?;
    let mut fonts = resources
        .lock()
        .map_err(|_| ExportError::new("font_unavailable", "Export font cache is unavailable"))?;
    for (size, weight) in [(72., 800), (27., 450), (25., 800), (24., 450), (22., 450)] {
        let buffer = fonts.shape("bilikara 歌单导出 标题 点歌人 时间 项目地址 版本 0123456789 你好 日本語 。! ★ 😀 🌟 💖 🎶", size, weight, 1400., size * 1.25);
        fonts.check_raster(&buffer)?;
        let Fonts { system, cache, .. } = &mut *fonts;
        buffer.draw(system, cache, Color::rgb(0, 0, 0), |_, _, _, _, _| {});
    }
    Ok(())
}

pub(super) struct Canvas {
    height: usize,
    pixels: Vec<u8>,
}
impl Canvas {
    fn new(rows: usize) -> Result<Self, ExportError> {
        let height = rows
            .checked_mul(ROW_HEIGHT)
            .and_then(|v| v.checked_add(TABLE_Y + HEADER_HEIGHT + 24 + 256))
            .filter(|v| *v <= i32::MAX as usize)
            .ok_or_else(|| {
                ExportError::new("invalid_dimensions", "Export image dimensions overflow")
            })?
            .max(760);
        let length = WIDTH
            .checked_mul(height)
            .and_then(|v| v.checked_mul(3))
            .ok_or_else(|| {
                ExportError::new("invalid_dimensions", "Export image allocation overflows")
            })?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(length)
            .map_err(|_| ExportError::new("allocation_failed", "Cannot allocate export image"))?;
        pixels.resize(length, 0);
        for (y, row) in pixels.chunks_exact_mut(WIDTH * 3).enumerate() {
            let t = y as f64 / (height - 1) as f64;
            for p in row.chunks_exact_mut(3) {
                p.copy_from_slice(&[
                    (250. - 7. * t) as u8,
                    (244. - 14. * t) as u8,
                    (235. - 25. * t) as u8,
                ]);
            }
        }
        Ok(Self { height, pixels })
    }
    fn blend(&mut self, x: i32, y: i32, color: Color) {
        if x < 0 || y < 0 || x as usize >= WIDTH || y as usize >= self.height {
            return;
        }
        let at = (y as usize * WIDTH + x as usize) * 3;
        let alpha = u32::from(color.a());
        for (i, c) in [color.r(), color.g(), color.b()].iter().enumerate() {
            self.pixels[at + i] =
                ((u32::from(*c) * alpha + u32::from(self.pixels[at + i]) * (255 - alpha) + 127)
                    / 255) as u8;
        }
    }
    fn rect(&mut self, x: i32, y: i32, width: i32, height: i32, radius: i32, fill: u32) {
        let color = Color::rgb((fill >> 16) as u8, (fill >> 8) as u8, fill as u8);
        for dy in 0..height {
            for dx in 0..width {
                let cx = dx.clamp(radius, width - radius - 1);
                let cy = dy.clamp(radius, height - radius - 1);
                if radius == 0 || (dx - cx).pow(2) + (dy - cy).pow(2) <= radius.pow(2) {
                    self.blend(x + dx, y + dy, color);
                }
            }
        }
    }
    pub(super) fn encode(self) -> Result<Vec<u8>, ExportError> {
        let mut bytes = Vec::new();
        let error = |_| ExportError::new("encoding_failed", "Export PNG encoding failed");
        {
            let mut encoder = png::Encoder::new(&mut bytes, WIDTH as u32, self.height as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().map_err(error)?;
            writer.write_image_data(&self.pixels).map_err(error)?;
            writer.finish().map_err(error)?;
        }
        Ok(bytes)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_page(
    entries: &[&ExportEntry],
    request: &ImageExportRequest,
    page: usize,
    count: usize,
    start: usize,
    range: &str,
    resources: &SharedFonts,
    missing: &mut BTreeSet<String>,
) -> Result<Canvas, ExportError> {
    let mut image = Canvas::new(entries.len())?;
    let mut fonts = resources
        .lock()
        .map_err(|_| ExportError::new("font_unavailable", "Export font cache is unavailable"))?;
    let table_height = (HEADER_HEIGHT + entries.len() * ROW_HEIGHT + 24) as i32;
    fonts.text(
        &mut image,
        84,
        94,
        &request.title,
        72.,
        800,
        1432.,
        1,
        0x1F1A16,
        missing,
    )?;
    fonts.text(
        &mut image,
        88,
        188,
        &format!(
            "共 {} 首 · 第 {page}/{count} 页 · {range}",
            request.entries.len()
        ),
        27.,
        450,
        1424.,
        1,
        0x77695E,
        missing,
    )?;
    image.rect(70, 292, 1460, table_height, 34, 0xEADDD0);
    image.rect(72, 294, 1456, table_height - 4, 32, 0xFFFCF7);
    image.rect(88, 310, 1424, 54, 24, 0xF5E7DA);
    let mut x = CELL_X;
    let with_source = entries.iter().any(|entry| entry.is_local());
    for (label, width) in COLUMNS {
        let label = if with_source && label == "BV 号" {
            "BV 号 / 来源"
        } else {
            label
        };
        fonts.text(
            &mut image,
            x,
            322,
            label,
            25.,
            800,
            (width - 18) as f32,
            1,
            0x8F3E2B,
            missing,
        )?;
        x += width;
    }
    for (index, entry) in entries.iter().enumerate() {
        let top = (TABLE_Y + HEADER_HEIGHT + ROW_INSET + index * ROW_HEIGHT) as i32;
        image.rect(
            88,
            top,
            1424,
            ROW_CARD as i32,
            18,
            if index % 2 == 0 { 0xFFFFFF } else { 0xFBF6EF },
        );
        let values = [
            (start + index + 1).to_string(),
            entry.image_title(),
            if entry.is_local() {
                bilikara_rust::playlist_export::ExportSource::Local
                    .label()
                    .into()
            } else {
                entry.video_id()
            },
            if entry.requester_name.is_empty() {
                "-".into()
            } else {
                entry.requester_name.clone()
            },
            if entry.is_local() {
                String::new()
            } else if entry.owner_name.is_empty() {
                "-".into()
            } else {
                entry.owner_name.clone()
            },
            format_time(entry.timestamp, true)?,
        ];
        let mut x = CELL_X;
        for (col, ((_, width), value)) in COLUMNS.iter().zip(values).enumerate() {
            fonts.cell(
                &mut image,
                x,
                top,
                &value,
                (width - 18) as f32,
                match col {
                    0 => 0x8F3E2B,
                    1 => 0x1F1A16,
                    _ => 0x6F6258,
                },
                missing,
            )?;
            x += width;
        }
    }
    // Reuse P01's maintained QR encoder; preserve the footer's compact design.
    let code = crate::qr_image::encode_qr(PROJECT_URL)
        .map_err(|_| ExportError::new("encoding_failed", "Export footer QR encoding failed"))?;
    let cell = (154 / (code.width() + 4)).max(1) as i32;
    let qr_y = 292 + table_height + 44;
    image.rect(
        92,
        qr_y + 28,
        (code.width() as i32 + 4) * cell,
        (code.width() as i32 + 4) * cell,
        0,
        0xFFFCF7,
    );
    for y in 0..code.width() {
        for x in 0..code.width() {
            if code[(x, y)] == qrcode::Color::Dark {
                image.rect(
                    92 + (x as i32 + 2) * cell,
                    qr_y + 28 + (y as i32 + 2) * cell,
                    cell,
                    cell,
                    0,
                    0x1F1A16,
                );
            }
        }
    }
    fonts.text(
        &mut image,
        282,
        qr_y + 58 - cell,
        "项目地址",
        25.,
        800,
        1200.,
        1,
        0x8F3E2B,
        missing,
    )?;
    fonts.text(
        &mut image,
        282,
        qr_y + 100 - cell,
        PROJECT_URL,
        22.,
        450,
        1200.,
        1,
        0x8B7B6D,
        missing,
    )?;
    fonts.text(
        &mut image,
        282,
        qr_y + 132 - cell,
        &format!("版本 {}", request.app_version),
        22.,
        450,
        1200.,
        1,
        0xA99B8E,
        missing,
    )?;
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../static/fonts/SourceHanSans-VF.ttf")
    }
    #[test]
    fn cells_break_between_words_and_center_inside_their_row_card() {
        let resources = font_resources(&path()).unwrap();
        let mut fonts = resources.lock().unwrap();
        let mut missing = BTreeSet::new();
        let width = |column: usize| (COLUMNS[column].1 - 18) as f32;
        let mut lines = |text: &str, column: usize| -> Vec<String> {
            fonts
                .layout(
                    text,
                    CELL_SIZE,
                    450,
                    width(column),
                    CELL_LINE,
                    CELL_LINES,
                    &mut missing,
                )
                .layout_runs()
                .map(|run| {
                    let start = run.glyphs.iter().map(|g| g.start).min().unwrap_or(0);
                    let end = run.glyphs.iter().map(|g| g.end).max().unwrap_or(0);
                    run.text[start..end].trim().to_owned()
                })
                .collect()
        };
        assert_eq!(
            lines("Alexandra Montgomery", 3),
            ["Alexandra", "Montgomery"]
        );
        assert_eq!(
            lines("KARAOKE MANIA Official Channel", 4),
            ["KARAOKE MANIA", "Official Channel"]
        );
        // One long token still fills its lines, and fixed-width values keep one.
        assert_eq!(lines(&"W".repeat(90), 1).len(), CELL_LINES);
        assert_eq!(lines("BV1MW4m1w7Mm", 2).len(), 1);
        assert_eq!(lines("10-20 20:48", 5).len(), 1);

        let blank = Canvas::new(1).unwrap().pixels;
        for (text, count) in [
            ("晴天", 1),
            ("国".repeat(30).as_str(), 2),
            ("国".repeat(90).as_str(), 3),
        ] {
            let mut image = Canvas::new(1).unwrap();
            let top = 200;
            fonts
                .cell(&mut image, 172, top, text, width(1), 0, &mut missing)
                .unwrap();
            let rows: Vec<i32> = image
                .pixels
                .chunks_exact(WIDTH * 3)
                .zip(blank.chunks_exact(WIDTH * 3))
                .enumerate()
                .filter(|(_, (drawn, empty))| drawn != empty)
                .map(|(y, _)| y as i32)
                .collect();
            let (first, last) = (rows[0], *rows.last().unwrap());
            assert!(
                first >= top && last < top + ROW_CARD as i32,
                "{count} lines stay in the card: {first}..{last}"
            );
            let center = (first + last) / 2 - top - ROW_CARD as i32 / 2;
            assert!(center.abs() <= 4, "{count} lines are centered: {center}");
        }
    }
    #[test]
    fn primary_weights_fallback_layout_and_prewarm_share_resources() {
        let first = font_resources(&path()).unwrap();
        prewarm_fonts(&path()).unwrap();
        assert!(Arc::ptr_eq(&first, &font_resources(&path()).unwrap()));
        let mut fonts = first.lock().unwrap();
        for weight in [450, 800] {
            let buffer = fonts.shape("A7你日。!", 24., weight, 500., 29.);
            for run in buffer.layout_runs() {
                for glyph in run.glyphs {
                    assert_ne!(glyph.glyph_id, 0);
                    assert_eq!(glyph.font_id, fonts.primary);
                    assert_eq!(glyph.font_weight, Weight(weight));
                }
            }
        }
        let mut normal = Canvas::new(0).unwrap();
        let mut bold = Canvas::new(0).unwrap();
        let mut absent = BTreeSet::new();
        fonts
            .text(
                &mut normal,
                0,
                0,
                "A7你好日本語",
                24.,
                450,
                500.,
                1,
                0,
                &mut absent,
            )
            .unwrap();
        fonts
            .text(
                &mut bold,
                0,
                0,
                "A7你好日本語",
                24.,
                800,
                500.,
                1,
                0,
                &mut absent,
            )
            .unwrap();
        assert!(absent.is_empty());
        assert_ne!(normal.pixels, bold.pixels);
        assert!(
            normal.pixels.iter().map(|v| u64::from(*v)).sum::<u64>()
                > bold.pixels.iter().map(|v| u64::from(*v)).sum::<u64>()
        );
        let unsupported = fonts.layout("A\u{10ffff}日", 24., 450, 500., 29., 3, &mut absent);
        assert!(absent.contains("U+10FFFF"));
        assert!(unsupported.lines[0].text().contains("[U+10FFFF]"));
        for text in ["😀", "🌟", "💖", "🎶", "★ ∑ →", "你好、日本語 Latin Café"]
        {
            let shaped = fonts.shape(text, 24., 450, 1000., 29.);
            for run in shaped.layout_runs() {
                for glyph in run.glyphs {
                    eprintln!(
                        "text={text}, glyph={}, font={:?}",
                        glyph.glyph_id,
                        fonts.system.db().face(glyph.font_id).map(|f| &f.families)
                    );
                }
            }
        }
        let buffer = fonts.shape("😀", 24., 450, 500., 29.);
        let available = buffer
            .layout_runs()
            .flat_map(|r| r.glyphs)
            .any(|g| g.glyph_id != 0 && g.font_id != fonts.primary);
        // Platform font availability is reported, never treated as text proof.
        eprintln!("Installed Emoji fallback for U+1F600: {available}");
        let mut missing = BTreeSet::new();
        let buffer = fonts.layout(
            &"长字段 Latin 日本語 🌟 ".repeat(30),
            24.,
            450,
            160.,
            29.,
            3,
            &mut missing,
        );
        assert_eq!(buffer.layout_runs().count(), 3);
        assert!(buffer.lines.last().unwrap().text().ends_with("..."));
        assert!(buffer.layout_runs().all(|r| r.line_w <= 160.));
        // Lines end between words; only a word wider than the column is cut.
        let title = "光放て！ - 柳麻美 - 『ATRI -My Dear Moments』 OP Supercalifragilistic";
        for width in [90., 130., 170., 210., 250., 290.] {
            let layout = fonts.layout(title, 24., 450, width, 29., 20, &mut missing);
            let lines: Vec<&str> = (layout.layout_runs())
                .map(|run| {
                    // A space may hang over the edge, a visible glyph may not.
                    let inked = (run.glyphs.iter())
                        .filter(|g| !run.text[g.start..g.end].trim().is_empty())
                        .map(|g| g.x + g.w)
                        .fold(0., f32::max);
                    assert!(inked <= width, "{inked} of {width}: {}", run.text);
                    let from = run.glyphs.iter().map(|g| g.start).min().unwrap();
                    let to = run.glyphs.iter().map(|g| g.end).max().unwrap();
                    &run.text[from..to]
                })
                .collect();
            // Nothing is lost but the spaces at the ends of lines.
            let kept = |text: &str| text.replace(' ', "");
            assert_eq!(kept(&lines.concat()), kept(title), "{width}");
            for word in ["ATRI", "Dear", "Moments", "OP"] {
                let whole = lines.iter().any(|line| line.contains(word));
                assert!(whole || width < 130., "{word} at {width}: {lines:?}");
            }
        }
        for separator in ["\n", "\r", "\r\n", "\n\r"] {
            let text = ["你好", "日", "A", "界界界界"].join(separator);
            let layout = fonts.layout(&text, 24., 450, 160., 29., 3, &mut missing);
            assert_eq!(layout.layout_runs().count(), 3);
            assert!(layout.lines.last().unwrap().text().ends_with("..."));
        }
        assert!(Canvas::new(usize::MAX).is_err());
    }
}
