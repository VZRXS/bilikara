//! CPU drawing for the overlay: premultiplied RGBA, shapes with the edges and
//! shadows CSS gives them, SVG strokes and text in CSS line boxes.

use super::Rect;
use cosmic_text::{
    Attrs, Buffer, Color as Ink, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap,
};
use zeno::{Cap, Join, Mask, Stroke, Transform};

/// Straight color; alpha in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Color(pub [u8; 3], pub f32);

/// A window of the frame at `left`, `top`, `stride` pixels wide. Drawing
/// always uses frame coordinates.
pub(super) struct Canvas {
    pub left: i32,
    pub top: i32,
    pub stride: i32,
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

/// How far a pixel center lies outside a rounded rectangle; negative inside.
fn distance([x, y, w, h]: [f32; 4], r: f32, px: i32, py: i32) -> f32 {
    let (cx, cy) = (
        px as f32 + 0.5 - (x + w / 2.),
        py as f32 + 0.5 - (y + h / 2.),
    );
    let (qx, qy) = (cx.abs() - (w / 2. - r), cy.abs() - (h / 2. - r));
    (qx.max(0.).powi(2) + qy.max(0.).powi(2)).sqrt() + qx.max(qy).min(0.) - r
}
fn coverage(rect: [f32; 4], r: f32, px: i32, py: i32) -> f32 {
    (0.5 - distance(rect, r, px, py)).clamp(0., 1.)
}
/// The part of a unit Gaussian below `x` (Abramowitz and Stegun 7.1.27).
fn normal(x: f32) -> f32 {
    let z = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
    let p = 1. + z * (0.278393 + z * (0.230389 + z * (0.000972 + z * 0.078108)));
    let tail = 0.5 / p.powi(4);
    if x < 0. { tail } else { 1. - tail }
}

impl Canvas {
    pub fn window(rect: Rect, (width, height): (u32, u32)) -> Self {
        Self {
            left: rect.x as i32,
            top: rect.y as i32,
            stride: rect.width as i32,
            width: width as i32,
            height: height as i32,
            rgba: vec![0; rect.area() as usize * 4],
        }
    }
    fn rows(&self) -> i32 {
        self.rgba.len() as i32 / 4 / self.stride.max(1)
    }
    /// Source-over with a straight-alpha color and coverage in 0..=255.
    pub fn blend(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: u32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height || alpha == 0 {
            return;
        }
        if y < self.top || x < self.left || x >= self.left + self.stride {
            return;
        }
        let at = (((y - self.top) * self.stride + x - self.left) * 4) as usize;
        let Some(p) = self.rgba.get_mut(at..at + 4) else {
            return;
        };
        let keep = 255 - alpha;
        for c in 0..3 {
            p[c] = ((u32::from(rgb[c]) * alpha + u32::from(p[c]) * keep + 127) / 255) as u8;
        }
        p[3] = (alpha + (u32::from(p[3]) * keep + 127) / 255) as u8;
    }
    /// Every pixel of the window that `rect` touches.
    fn each(&mut self, [x, y, w, h]: [f32; 4], mut f: impl FnMut(&mut Self, i32, i32)) {
        let rows = (y.floor() as i32).max(self.top)
            ..((y + h).ceil() as i32)
                .min(self.top + self.rows())
                .min(self.height);
        let columns = (x.floor() as i32).max(self.left)
            ..((x + w).ceil() as i32)
                .min(self.left + self.stride)
                .min(self.width);
        for py in rows {
            for px in columns.clone() {
                f(self, px, py);
            }
        }
    }
    /// An opaque picture over the whole window.
    pub fn cover(&mut self, color: impl Fn(f32, f32) -> [f32; 3]) {
        let (left, top, stride) = (self.left, self.top, self.stride);
        for (n, p) in self.rgba.chunks_exact_mut(4).enumerate() {
            let n = n as i32;
            let [r, g, b] = color(
                (left + n % stride) as f32 + 0.5,
                (top + n / stride) as f32 + 0.5,
            );
            p.copy_from_slice(&[r.round() as u8, g.round() as u8, b.round() as u8, 255]);
        }
    }
    /// `rect` is x, y, width, height.
    pub fn rounded(&mut self, rect: [f32; 4], r: f32, Color(rgb, alpha): Color) {
        self.each(rect, |canvas, px, py| {
            let a = coverage(rect, r, px, py) * alpha;
            canvas.blend(px, py, rgb, (a * 255.).round() as u32);
        });
    }
    /// A 135 degree gradient between two colors, like CSS `linear-gradient`.
    pub fn rounded_gradient(&mut self, rect: [f32; 4], r: f32, [from, to]: [Color; 2]) {
        let [x, y, w, h] = rect;
        self.each(rect, |canvas, px, py| {
            let t = ((px as f32 + 0.5 - x + py as f32 + 0.5 - y) / (w + h)).clamp(0., 1.);
            let alpha = from.1 + (to.1 - from.1) * t;
            // CSS interpolates premultiplied colors.
            let mix = |c: usize| {
                let (a, b) = (f32::from(from.0[c]) * from.1, f32::from(to.0[c]) * to.1);
                ((a + (b - a) * t) / alpha.max(1e-3)).round() as u8
            };
            let a = coverage(rect, r, px, py) * alpha;
            canvas.blend(px, py, [mix(0), mix(1), mix(2)], (a * 255.).round() as u32);
        });
    }
    /// A border of `width` just inside the edge.
    pub fn border(&mut self, rect: [f32; 4], r: f32, width: f32, Color(rgb, alpha): Color) {
        let [x, y, w, h] = rect;
        let inner = [x + width, y + width, w - 2. * width, h - 2. * width];
        self.each(rect, |canvas, px, py| {
            let edge = coverage(rect, r, px, py) - coverage(inner, (r - width).max(0.), px, py);
            canvas.blend(px, py, rgb, (edge.max(0.) * alpha * 255.).round() as u32);
        });
    }
    /// `inset 0 offset 0`: a highlight along the upper inner edge.
    pub fn inset_top(&mut self, rect: [f32; 4], r: f32, offset: f32, Color(rgb, alpha): Color) {
        let [x, y, w, h] = rect;
        self.each([x, y, w, r + offset], |canvas, px, py| {
            let edge =
                coverage(rect, r, px, py) * (1. - coverage([x, y + offset, w, h], r, px, py));
            canvas.blend(px, py, rgb, (edge * alpha * 255.).round() as u32);
        });
    }
    /// `box-shadow: 0 offset blur`, drawn only outside `rect` as CSS does. The
    /// blur of a rectangle is separable; its corners are rounder than `r`.
    pub fn shadow(&mut self, rect: [f32; 4], r: f32, shadow: Shadow) {
        let Shadow {
            offset,
            blur,
            color: Color(rgb, alpha),
        } = shadow;
        let [x, y, w, h] = rect;
        let sigma = blur / 2.;
        let within = |v: i32, from: f32, size: f32| {
            let v = v as f32 + 0.5 - from;
            normal(v / sigma) - normal((v - size) / sigma)
        };
        let columns: Vec<f32> = (0..self.stride)
            .map(|n| within(self.left + n, x, w))
            .collect();
        self.each(shadow.around(rect), |canvas, px, py| {
            let outside = 1. - coverage(rect, r, px, py);
            if outside > 0. {
                let a = columns[(px - canvas.left) as usize] * within(py, y + offset, h);
                canvas.blend(px, py, rgb, (outside * a * alpha * 255.).round() as u32);
            }
        });
    }
    /// A spread-only shadow: `0 0 0 width`.
    pub fn halo(&mut self, [x, y, w, h]: [f32; 4], r: f32, width: f32, color: Color) {
        let rect = [x - width, y - width, w + 2. * width, h + 2. * width];
        self.border(rect, r + width, width, color);
    }
    /// SVG path data in a `view`-sized box scaled onto `[x, y, size]`. Without
    /// a `stroke` width the path is filled.
    pub fn path(
        &mut self,
        data: &str,
        view: f32,
        [x, y, size]: [f32; 3],
        stroke: Option<f32>,
        Color(rgb, alpha): Color,
    ) {
        let mut line = Stroke::new(stroke.unwrap_or_default());
        line.cap(Cap::Round).join(Join::Round);
        let mut mask = Mask::new(data);
        if stroke.is_some() {
            mask.style(line);
        }
        mask.transform(Some(
            Transform::scale(size / view, size / view).then_translate(x, y),
        ));
        let (pixels, at) = mask.render();
        for (n, value) in pixels.iter().enumerate().filter(|(_, v)| **v > 0) {
            let n = n as i32;
            let width = at.width as i32;
            let a = (f32::from(*value) * alpha).round() as u32;
            self.blend(at.left + n % width, at.top + n / width, rgb, a);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shadow {
    pub offset: f32,
    pub blur: f32,
    pub color: Color,
}
impl Shadow {
    pub fn scaled(self, s: f32) -> Self {
        Self {
            offset: self.offset * s,
            blur: self.blur * s,
            ..self
        }
    }
    /// The part of the frame it can change, 2.4 standard deviations out.
    pub fn around(self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let out = self.blur * 1.2;
        let (top, bottom) = ((self.offset - out).min(0.), self.offset + out);
        [x - out, y + top, w + 2. * out, h + bottom - top]
    }
}

/// Whole device pixels, the way a browser snaps box edges.
pub(super) fn snap([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (x.round(), y.round());
    [x0, y0, (x + w).round() - x0, (y + h).round() - y0]
}

pub(super) struct Fonts {
    pub system: FontSystem,
    pub cache: SwashCache,
    pub family: Option<String>,
}

/// Every weight a `Style` may ask for.
pub(super) const WEIGHTS: [u16; 4] = [400, 650, 700, 800];

/// A CSS text style in output pixels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Style {
    pub size: f32,
    pub weight: u16,
    /// `None` is `line-height: normal`.
    pub line: Option<f32>,
    /// In em.
    pub spacing: f32,
}
impl Style {
    pub fn new(size: f32, weight: u16) -> Self {
        Self {
            size,
            weight,
            line: None,
            spacing: 0.,
        }
    }
    pub fn line(self, line: f32) -> Self {
        Self {
            line: Some(line),
            ..self
        }
    }
    pub fn spacing(self, spacing: f32) -> Self {
        Self { spacing, ..self }
    }
    /// Source Han Sans metrics, rounded as a browser rounds them.
    fn ascent(&self) -> f32 {
        (self.size * 1.16).round()
    }
    fn descent(&self) -> f32 {
        (self.size * 0.288).round()
    }
    pub fn line_height(&self) -> f32 {
        self.line.unwrap_or(self.ascent() + self.descent())
    }
}

pub(super) struct Text {
    pub buffer: Buffer,
    pub style: Style,
    pub lines: usize,
    /// It ends in an ellipsis because it did not fit.
    pub cut: bool,
    /// Of its widest line.
    pub width: f32,
    pub height: f32,
}
impl Text {
    pub fn shape(fonts: &mut Fonts, value: &str, style: Style, wrap: Option<f32>) -> Self {
        let mut buffer = Buffer::new(&mut fonts.system, Metrics::new(style.size, style.size));
        buffer.set_size(&mut fonts.system, wrap, None);
        let mode = wrap.map_or(Wrap::None, |_| Wrap::WordOrGlyph);
        buffer.set_wrap(&mut fonts.system, mode);
        let attrs = Attrs::new()
            .weight(Weight(style.weight))
            .letter_spacing(style.spacing);
        let attrs = match &fonts.family {
            Some(name) => attrs.family(Family::Name(name)),
            None => attrs.family(Family::SansSerif),
        };
        buffer.set_text(&mut fonts.system, value, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts.system, false);
        let (mut lines, mut width) = (0, 0_f32);
        for run in buffer.layout_runs() {
            lines += 1;
            width = width.max(run.line_w);
        }
        Self {
            buffer,
            style,
            lines,
            cut: false,
            width,
            height: lines.max(1) as f32 * style.line_height(),
        }
    }
    /// At most `lines` lines of `width`; what does not fit ends in an
    /// ellipsis. One line never wraps.
    pub fn fit(fonts: &mut Fonts, value: &str, style: Style, width: f32, lines: usize) -> Self {
        let value = value.trim();
        let wrap = (lines > 1).then_some(width);
        let fits = |text: &Self| text.lines <= lines && (wrap.is_some() || text.width <= width);
        let whole = Self::shape(fonts, value, style, wrap);
        if fits(&whole) {
            return whole;
        }
        let ends: Vec<usize> = value.char_indices().map(|(at, _)| at).collect();
        let (mut low, mut high) = (0, ends.len());
        let mut best = Self::shape(fonts, "…", style, wrap);
        while low + 1 < high {
            let middle = (low + high) / 2;
            let cut = format!("{}…", &value[..ends[middle]]);
            let text = Self::shape(fonts, &cut, style, wrap);
            if fits(&text) {
                (low, best) = (middle, text);
            } else {
                high = middle;
            }
        }
        best.cut = true;
        best
    }
    /// Draws the lines from `top` in a box at `x`, `width` wide; `align` is 0
    /// for its left edge, 0.5 for the center and 1 for the right edge.
    pub fn draw(
        &self,
        fonts: &mut Fonts,
        canvas: &mut Canvas,
        [x, top, width]: [f32; 3],
        align: f32,
        Color(rgb, alpha): Color,
    ) {
        let style = &self.style;
        let lead = (style.line_height() - style.ascent() - style.descent()) / 2.;
        for (n, run) in self.buffer.layout_runs().enumerate() {
            let left = x + (width - run.line_w) * align;
            let baseline = top + n as f32 * style.line_height() + lead.floor() + style.ascent();
            for glyph in run.glyphs {
                let glyph = glyph.physical((left, 0.), 1.);
                let base = Ink::rgb(rgb[0], rgb[1], rgb[2]);
                fonts.cache.with_pixels(
                    &mut fonts.system,
                    glyph.cache_key,
                    base,
                    |dx, dy, color| {
                        // A color glyph brings its own ink.
                        let ink = [color.r(), color.g(), color.b()];
                        let a = (f32::from(color.a()) * alpha).round() as u32;
                        let y = baseline.round() as i32 + glyph.y + dy;
                        canvas.blend(glyph.x + dx, y, ink, a);
                    },
                );
            }
        }
    }
}
