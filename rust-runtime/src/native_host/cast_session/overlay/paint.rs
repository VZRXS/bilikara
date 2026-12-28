// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! CPU drawing for the overlay: premultiplied RGBA, shapes with the edges and
//! shadows CSS gives them, SVG strokes and text in CSS line boxes.

use super::Rect;
use super::han::Han;
#[cfg(any(test, feature = "cast-skia"))]
use super::scene::Op;
use crate::system_fonts::Lent;
use cosmic_text::{
    Attrs, Buffer, CacheKey, Color as Ink, Family, FontSystem, Metrics, SwashCache, Weight, Wrap,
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
    /// Nothing is drawn from this row on: the lower edge of a box that hides
    /// what does not fit.
    pub rgba: Vec<u8>,
    /// Notes what would be drawn, for a painter that is not this one.
    #[cfg(any(test, feature = "cast-skia"))]
    pub record: Option<Vec<Op>>,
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
/// Up to half a level more or less, in the 8 by 8 order that Skia uses.
fn dither(x: i32, y: i32) -> f32 {
    let y = x ^ y;
    let order =
        (y & 1) << 5 | (x & 1) << 4 | (y & 2) << 2 | (x & 2) << 1 | (y & 4) >> 1 | (x & 4) >> 2;
    order as f32 / 64. - 63. / 128.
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
            #[cfg(any(test, feature = "cast-skia"))]
            record: None,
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
    /// An opaque picture over the whole window, dithered like a browser's: a
    /// dark one has so few levels that they show as stripes.
    pub fn cover(&mut self, color: impl Fn(f32, f32) -> [f32; 3]) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            let size = (self.width as u32, self.height as u32);
            let mut picture = Self::window(Rect::frame(size), size);
            picture.cover(color);
            list.push(Op::Picture(size, picture.rgba.into()));
            return;
        }
        let (left, top, stride) = (self.left, self.top, self.stride);
        for (n, p) in self.rgba.chunks_exact_mut(4).enumerate() {
            let (x, y) = (left + n as i32 % stride, top + n as i32 / stride);
            let threshold = dither(x, y);
            let [r, g, b] =
                color(x as f32 + 0.5, y as f32 + 0.5).map(|v| (v + threshold).round() as u8);
            p.copy_from_slice(&[r, g, b, 255]);
        }
    }
    /// `rect` is x, y, width, height.
    pub fn rounded(&mut self, rect: [f32; 4], r: f32, color: Color) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            list.push(Op::Rounded(rect, r, color));
            return;
        }
        let Color(rgb, alpha) = color;
        self.each(rect, |canvas, px, py| {
            let a = coverage(rect, r, px, py) * alpha;
            canvas.blend(px, py, rgb, (a * 255.).round() as u32);
        });
    }
    /// A 135 degree gradient between two colors, like CSS `linear-gradient`.
    pub fn rounded_gradient(&mut self, rect: [f32; 4], r: f32, [from, to]: [Color; 2]) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            list.push(Op::Gradient(rect, r, [from, to]));
            return;
        }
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
    pub fn border(&mut self, rect: [f32; 4], r: f32, width: f32, color: Color) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            list.push(Op::Border(rect, r, width, color));
            return;
        }
        let Color(rgb, alpha) = color;
        let [x, y, w, h] = rect;
        let inner = [x + width, y + width, w - 2. * width, h - 2. * width];
        self.each(rect, |canvas, px, py| {
            let edge = coverage(rect, r, px, py) - coverage(inner, (r - width).max(0.), px, py);
            canvas.blend(px, py, rgb, (edge.max(0.) * alpha * 255.).round() as u32);
        });
    }
    /// `inset 0 offset 0`: a highlight along the upper inner edge.
    pub fn inset_top(&mut self, rect: [f32; 4], r: f32, offset: f32, color: Color) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            list.push(Op::InsetTop(rect, r, offset, color));
            return;
        }
        let Color(rgb, alpha) = color;
        let [x, y, w, h] = rect;
        self.each([x, y, w, r + offset], |canvas, px, py| {
            let edge =
                coverage(rect, r, px, py) * (1. - coverage([x, y + offset, w, h], r, px, py));
            canvas.blend(px, py, rgb, (edge * alpha * 255.).round() as u32);
        });
    }
    /// `box-shadow: 0 offset blur`, drawn only outside `rect` as CSS does. The
    /// blur of a rectangle is separable, so the rounded one is taken as the
    /// middle rectangle and one shorter strip for every row of the corners.
    pub fn shadow(&mut self, rect: [f32; 4], r: f32, shadow: Shadow) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            list.push(Op::Shadow(rect, r, shadow));
            return;
        }
        let Shadow {
            offset,
            blur,
            color: Color(rgb, alpha),
        } = shadow;
        let [x, y, w, h] = rect;
        let (y, sigma) = (y + offset, blur / 2.);
        let within = |v: i32, from: f32, size: f32| {
            let v = v as f32 + 0.5 - from;
            normal(v / sigma) - normal((v - size) / sigma)
        };
        let area = shadow.around(rect);
        let left = (area[0].floor() as i32).max(self.left);
        let right = ((area[0] + area[2]).ceil() as i32).min(self.left + self.stride);
        let across = |cut: f32| -> Vec<f32> {
            (left..right)
                .map(|px| within(px, x + cut, w - 2. * cut))
                .collect()
        };
        let middle = across(0.);
        let count = r.ceil() as usize;
        let tall = r / count.max(1) as f32;
        let strips: Vec<(f32, Vec<f32>)> = (0..count)
            .map(|n| {
                let from = n as f32 * tall;
                let up = r - from - tall / 2.;
                (from, across(r - (r * r - up * up).max(0.).sqrt()))
            })
            .collect();
        let (mut row, mut shade) = (i32::MIN, vec![0.; middle.len()]);
        self.each(area, |canvas, px, py| {
            if row != py {
                row = py;
                let whole = within(py, y + r, h - 2. * r);
                for (to, from) in shade.iter_mut().zip(&middle) {
                    *to = from * whole;
                }
                for (from, across) in &strips {
                    let part = within(py, y + from, tall) + within(py, y + h - from - tall, tall);
                    if part > 1e-5 {
                        for (to, from) in shade.iter_mut().zip(across) {
                            *to += from * part;
                        }
                    }
                }
            }
            let outside = 1. - coverage(rect, r, px, py);
            if outside > 0. {
                let a = shade[(px - left) as usize] * outside * alpha;
                canvas.blend(px, py, rgb, (a * 255.).round() as u32);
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
        color: Color,
    ) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            list.push(Op::Path(data.into(), view, [x, y, size], stroke, color));
            return;
        }
        let Color(rgb, alpha) = color;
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
    /// One glyph with its origin at `x`, `y`.
    pub fn glyph(&mut self, fonts: &mut Fonts, key: CacheKey, [x, y]: [i32; 2], color: Color) {
        #[cfg(any(test, feature = "cast-skia"))]
        if let Some(list) = &mut self.record {
            list.push(Op::Glyph(key, [x, y], color));
            return;
        }
        let Color(rgb, alpha) = color;
        let base = Ink::rgb(rgb[0], rgb[1], rgb[2]);
        fonts.lent.prepare(&mut fonts.cache, key);
        (fonts.cache).with_pixels(&mut fonts.system, key, base, |dx, dy, color| {
            // A color glyph brings its own ink.
            let ink = [color.r(), color.g(), color.b()];
            let a = (f32::from(color.a()) * alpha).round() as u32;
            self.blend(x + dx, y + dy, ink, a);
        });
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
    pub lent: Lent,
    pub family: Option<String>,
    /// Of the text to shape next.
    pub han: Han,
}

/// Every weight a `Style` may ask for.
pub(super) const WEIGHTS: [u16; 2] = [400, 700];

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

/// A browser may end a line before a small kana or a long vowel mark, the text
/// engine only where a space without width allows it.
fn breakable(value: &str) -> Option<String> {
    let small = |c: char| "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶー".contains(c);
    let mut open = String::with_capacity(value.len());
    let mut before = None;
    for c in value.chars() {
        if small(c) && before.is_some_and(char::is_alphanumeric) {
            open.push('\u{200b}');
        }
        open.push(c);
        before = Some(c);
    }
    (open.len() > value.len()).then_some(open)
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
        let text = Self::lay(fonts, value, style, wrap);
        if text.lines < 2 {
            return text;
        }
        let open = breakable(value);
        let value = open.as_deref().unwrap_or(value);
        let text = match open {
            Some(_) => Self::lay(fonts, value, style, wrap),
            None => text,
        };
        // No single character is left on the last line, as in `text-wrap: pretty`.
        let closer = (text.before_a_lone_end())
            .map(|width| Self::lay(fonts, value, style, Some(width)))
            .filter(|closer| closer.lines == text.lines);
        closer.unwrap_or(text)
    }
    /// A width that ends the line before a lone last character one place
    /// earlier.
    fn before_a_lone_end(&self) -> Option<f32> {
        let runs: Vec<_> = self.buffer.layout_runs().collect();
        let [.., before, last] = runs.as_slice() else {
            return None;
        };
        let first = last.glyphs.first()?.start;
        let lone = last.glyphs.iter().all(|glyph| glyph.start == first);
        (lone && before.line_i == last.line_i).then_some(before.line_w - 0.5)
    }
    fn lay(fonts: &mut Fonts, value: &str, style: Style, wrap: Option<f32>) -> Self {
        let mut buffer = Buffer::new(&mut fonts.system, Metrics::new(style.size, style.size));
        buffer.set_size(&mut fonts.system, wrap, None);
        let mode = wrap.map_or(Wrap::None, |_| Wrap::WordOrGlyph);
        buffer.set_wrap(&mut fonts.system, mode);
        let attrs = Attrs::new()
            .weight(Weight(style.weight))
            .letter_spacing(style.spacing)
            .font_features(fonts.han.features());
        let attrs = match &fonts.family {
            Some(name) => attrs.family(Family::Name(name)),
            None => attrs.family(Family::SansSerif),
        };
        (fonts.lent).set_text(&mut fonts.system, &mut buffer, value, &attrs);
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
        color: Color,
    ) {
        let style = &self.style;
        let lead = (style.line_height() - style.ascent() - style.descent()) / 2.;
        for (n, run) in self.buffer.layout_runs().enumerate() {
            let left = x + (width - run.line_w) * align;
            let baseline = top + n as f32 * style.line_height() + lead.floor() + style.ascent();
            for glyph in run.glyphs {
                let glyph = glyph.physical((left, 0.), 1.);
                let at = [glyph.x, baseline.round() as i32 + glyph.y];
                canvas.glyph(fonts, glyph.cache_key, at, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Color = Color([255; 3], 1.);

    /// Against the integral itself, in the corner of a box and all around a
    /// circle, whose shadow must not have corners.
    #[test]
    fn the_shadow_of_a_rounded_box_is_its_gaussian_blur() {
        let size = (120, 120);
        for (rect, r) in [([30., 30., 60., 60.], 30.), ([20., 40., 80., 40.], 12.)] {
            let shadow = Shadow {
                offset: 4.,
                blur: 20.,
                color: WHITE,
            };
            let mut canvas = Canvas::window(Rect::frame(size), size);
            canvas.shadow(rect, r, shadow);
            let below = [rect[0], rect[1] + shadow.offset, rect[2], rect[3]];
            let exact = |x: i32, y: i32| {
                let (mut sum, mut all) = (0., 0.);
                for (dx, dy) in (-32..=32).flat_map(|y| (-32..=32).map(move |x| (x, y))) {
                    let weight = (-((dx * dx + dy * dy) as f32) / 200.).exp();
                    sum += weight * coverage(below, r, x + dx, y + dy);
                    all += weight;
                }
                sum / all * 255.
            };
            for (x, y) in (0..120)
                .step_by(3)
                .flat_map(|y| (0..120).step_by(3).map(move |x| (x, y)))
            {
                let shown = f32::from(canvas.rgba[((y * 120 + x) * 4 + 3) as usize]);
                let [left, top, width, height] = shadow.around(rect);
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let cut = px < left || py < top || px > left + width || py > top + height;
                if coverage(rect, r, x, y) > 0. {
                    assert!(shown < 255., "only outside the box");
                } else if cut {
                    assert!(exact(x, y) < 4., "{x},{y}: {}", exact(x, y));
                } else {
                    assert!(
                        (shown - exact(x, y)).abs() < 2.,
                        "{x},{y}: {shown} {}",
                        exact(x, y)
                    );
                }
            }
        }
    }

    #[test]
    fn a_dark_backdrop_has_no_stripes() {
        let size = (64, 64);
        let mut canvas = Canvas::window(Rect::frame(size), size);
        canvas.cover(|x, _| [20. + x / 64., 20.25, 20.]);
        // Each eighth of the way rises by an eighth of a level on average.
        for n in 0..8 {
            let mean = |channel: usize| {
                let of = |y: usize| (0..8).map(move |x| (y * 64 + n * 8 + x) * 4 + channel);
                (0..64)
                    .flat_map(of)
                    .map(|at| f32::from(canvas.rgba[at]))
                    .sum::<f32>()
                    / 512.
            };
            assert!((mean(0) - 20. - (n as f32 + 0.5) / 8.).abs() < 0.02, "{n}");
            assert!((mean(1) - 20.25).abs() < 0.02);
            assert_eq!(mean(2), 20.);
        }
        // A part of the frame has the pixels of the whole.
        let part = Rect {
            x: 10,
            y: 6,
            width: 20,
            height: 12,
        };
        let mut window = Canvas::window(part, size);
        window.cover(|x, _| [20. + x / 64., 20.25, 20.]);
        for (n, line) in window.rgba.chunks_exact(80).enumerate() {
            let at = ((n + 6) * 64 + 10) * 4;
            assert_eq!(line, &canvas.rgba[at..at + 80]);
        }
    }

    #[test]
    fn a_line_ends_before_a_small_kana_as_in_a_browser() {
        assert_eq!(
            breakable("ライブバージョン")
                .unwrap()
                .matches('\u{200b}')
                .count(),
            2
        );
        for whole in ["晴天", "Live", "「ー」", "々ゝ・"] {
            assert_eq!(breakable(whole), None, "{whole}");
        }
        let assets: crate::native_host::AssetSource = std::sync::Arc::new(|_| None);
        let mut fonts = super::super::spoken(&assets, Han::Japanese).unwrap();
        let style = Style::new(20., 700);
        let mut rows = |width| {
            let text = Text::fit(&mut fonts, "ライブバージョン", style, width, 3);
            let runs = text.buffer.layout_runs();
            let wide: Vec<f32> = runs.map(|run| (run.line_w / 20.).round()).collect();
            wide
        };
        assert_eq!(rows(400.), [8.]);
        assert_eq!(rows(82.), [4., 4.], "between a syllable and its long vowel");
        assert_eq!(rows(122.), [6., 2.], "before the small one");
    }

    #[test]
    fn no_line_ends_a_title_with_a_single_character() {
        let assets: crate::native_host::AssetSource = std::sync::Arc::new(|_| None);
        let mut fonts = super::super::spoken(&assets, Han::Japanese).unwrap();
        let style = Style::new(20., 800);
        let mut rows = |value, width| {
            let text = Text::fit(&mut fonts, value, style, width, 3);
            let runs = text.buffer.layout_runs();
            let wide: Vec<f32> = runs.map(|run| (run.line_w / 20.).round()).collect();
            wide
        };
        assert_eq!(rows("春夏秋冬東西南北中", 182.), [9.]);
        assert_eq!(rows("春夏秋冬東西南北中", 162.), [7., 2.]);
        assert_eq!(rows("春夏秋冬東西南北中", 142.), [7., 2.]);
        assert_eq!(rows("春夏秋冬東西南北中", 82.), [3., 3., 3.]);
        assert_eq!(rows("春夏秋冬\n中", 162.), [4., 1.], "a line of its own");
    }
}
