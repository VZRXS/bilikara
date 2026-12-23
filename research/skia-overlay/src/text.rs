//! Shaping with the production text stack (`cosmic-text`). Output is glyph ids
//! and positions, so no backend needs its own shaper, ICU or font fallback.
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, Wrap, fontdb};
use std::sync::Arc;

pub use fontdb::ID as FaceId;

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub face: FaceId,
    pub weight: u16,
    pub size: f32,
    pub id: u16,
    /// Baseline origin, relative to the line's top left corner.
    pub x: f32,
    pub y: f32,
}

pub struct Line {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
    pub height: f32,
}

pub struct Fonts {
    system: FontSystem,
    family: Option<String>,
}

impl Fonts {
    /// Only the bundled font, so results do not depend on the machine.
    pub fn new(bundled: Vec<u8>) -> Self {
        let mut db = fontdb::Database::new();
        let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(bundled)));
        let family = ids
            .first()
            .and_then(|id| db.face(*id))
            .and_then(|face| face.families.first())
            .map(|(name, _)| name.clone());
        Self {
            system: FontSystem::new_with_locale_and_db("zh-CN".into(), db),
            family,
        }
    }

    /// The bytes and collection index a backend builds its typeface from.
    pub fn with_face<T>(&self, face: FaceId, f: impl FnOnce(&[u8], u32) -> T) -> Option<T> {
        self.system.db().with_face_data(face, f)
    }

    fn shape(&mut self, value: &str, size: f32, line_height: f32, weight: u16) -> Line {
        let height = size * line_height;
        let mut buffer = Buffer::new(&mut self.system, Metrics::new(size, height));
        buffer.set_size(&mut self.system, None, None);
        buffer.set_wrap(&mut self.system, Wrap::None);
        let attrs = Attrs::new().weight(Weight(weight));
        let attrs = match &self.family {
            Some(name) => attrs.family(Family::Name(name)),
            None => attrs.family(Family::SansSerif),
        };
        buffer.set_text(&mut self.system, value, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        let mut glyphs = Vec::new();
        let mut width = 0f32;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            glyphs.extend(run.glyphs.iter().map(|g| Glyph {
                face: g.font_id,
                weight: g.font_weight.0,
                size: g.font_size,
                id: g.glyph_id,
                x: g.x + g.font_size * g.x_offset,
                y: run.line_y + g.y - g.font_size * g.y_offset,
            }));
        }
        Line {
            glyphs,
            width,
            height,
        }
    }

    /// One line; an over-long value ends in an ellipsis.
    pub fn line(
        &mut self,
        value: &str,
        size: f32,
        line_height: f32,
        weight: u16,
        max: f32,
    ) -> Line {
        let mut current = value.trim().to_owned();
        let mut line = self.shape(&current, size, line_height, weight);
        while line.width > max && !current.is_empty() {
            current.pop();
            line = self.shape(
                &format!("{}…", current.trim_end()),
                size,
                line_height,
                weight,
            );
        }
        line
    }
}
