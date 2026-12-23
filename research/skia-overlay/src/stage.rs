//! One overlay state and its layout. No Skia types: another backend can draw
//! the same list. Geometry follows the Audience window's CSS (`incoming-request.css`,
//! `ui-surfaces.css`) at 1080p, scaled by the output height.
use crate::text::{Fonts, Glyph, Line};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub f32);

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub ink: Rgba,
    pub accent: Rgba,
    pub toast: Rgba,
    pub toast_border: Rgba,
    pub label: Rgba,
    pub label_text: Rgba,
    pub card: Rgba,
    pub card_border: Rgba,
}
impl Theme {
    /// Values of `accent-palette.css`, `styles.css` and `ui-surfaces.css`.
    pub fn named(name: &str) -> Self {
        match name {
            "light" => Self {
                ink: Rgba(29, 26, 24, 1.),
                accent: Rgba(208, 90, 63, 1.),
                toast: Rgba(255, 239, 222, 0.82),
                toast_border: Rgba(208, 90, 63, 0.2),
                label: Rgba(208, 90, 63, 0.16),
                label_text: Rgba(163, 54, 33, 1.),
                card: Rgba(255, 250, 244, 0.9),
                card_border: Rgba(208, 90, 63, 0.18),
            },
            "blue" => Self {
                ink: Rgba(240, 244, 248, 1.),
                accent: Rgba(0, 210, 255, 1.),
                toast: Rgba(17, 25, 40, 0.88),
                toast_border: Rgba(0, 210, 255, 0.24),
                label: Rgba(0, 210, 255, 0.18),
                label_text: Rgba(0, 210, 255, 1.),
                card: Rgba(17, 25, 40, 0.9),
                card_border: Rgba(255, 255, 255, 0.14),
            },
            _ => Self {
                ink: Rgba(246, 241, 235, 1.),
                accent: Rgba(224, 108, 83, 1.),
                toast: Rgba(30, 26, 23, 0.88),
                toast_border: Rgba(224, 108, 83, 0.22),
                label: Rgba(224, 108, 83, 0.18),
                label_text: Rgba(224, 108, 83, 1.),
                card: Rgba(30, 26, 23, 0.9),
                card_border: Rgba(246, 241, 235, 0.15),
            },
        }
    }
}

pub struct State {
    pub theme: Theme,
    pub notice: (String, String),
    pub feedback: (String, String),
}
impl State {
    pub fn sample(theme: &str) -> Self {
        Self {
            theme: Theme::named(theme),
            notice: (
                "新点歌".into(),
                "夜に駆ける / YOASOBI 高音质伴奏 Official Karaoke, extended 混排长标题用来检查截断和省略号的位置是否正确".into(),
            ),
            feedback: ("音量".into(), "85%".into()),
        }
    }
}

/// What a backend draws, in output pixels.
#[derive(Clone)]
pub enum Op {
    /// `inset` strokes a border inside the edge, as CSS does.
    Panel {
        rect: [f32; 4],
        radius: f32,
        fill: Rgba,
        inset: Option<(Rgba, f32)>,
        backdrop: bool,
    },
    Text {
        x: f32,
        y: f32,
        color: Rgba,
        glyphs: Vec<Glyph>,
    },
    /// SVG path data on a 24-unit grid.
    Icon {
        rect: [f32; 4],
        path: &'static str,
        color: Rgba,
        stroke: f32,
    },
}

/// The shared floating-panel radius (AGENTS.md 5.5).
const CORNER: f32 = 18.;
const VOLUME: [&str; 2] = [
    "M11 5 6 9H3v6h3l5 4Z",
    "M15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14",
];

/// Panels sit on whole pixels, like boxes in a browser: a fractional edge is
/// exactly where the CPU and GPU rasterizers disagree most.
fn snap([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let (left, top) = (x.round(), y.round());
    [left, top, (x + w).round() - left, (y + h).round() - top]
}

fn put(line: Line, x: f32, y: f32, color: Rgba) -> Op {
    Op::Text {
        x,
        y,
        color,
        glyphs: line.glyphs,
    }
}

pub fn layout(fonts: &mut Fonts, state: &State, (width, height): (u32, u32)) -> Vec<Op> {
    let theme = &state.theme;
    let s = height as f32 / 1080.;
    let mut ops = Vec::new();

    // Request notice: top left, at most half the width.
    let (x, y) = (18. * s, 18. * s);
    let (left, right, gap, pad_y) = (9. * s, 13. * s, 10. * s, 8. * s);
    let label = fonts.line(&state.notice.0, 22. * 0.76 * s, 1.55, 800, f32::MAX);
    let tag = [label.width + 16. * s, label.height + 8. * s];
    let room = width as f32 * 0.5 - left - tag[0] - gap - right;
    let title = fonts.line(&state.notice.1, 22. * s, 1.55, 800, room);
    let inner = tag[1].max(title.height);
    let rect = snap([
        x,
        y,
        left + tag[0] + gap + title.width + right,
        inner + 2. * pad_y,
    ]);
    ops.push(Op::Panel {
        rect,
        radius: CORNER * s,
        fill: theme.toast,
        inset: Some((theme.toast_border, s.max(1.))),
        backdrop: true,
    });
    let tag_y = y + pad_y + (inner - tag[1]) / 2.;
    ops.push(Op::Panel {
        rect: snap([x + left, tag_y, tag[0], tag[1]]),
        radius: 9. * s,
        fill: theme.label,
        inset: None,
        backdrop: false,
    });
    ops.push(put(
        label,
        x + left + 8. * s,
        tag_y + 4. * s,
        theme.label_text,
    ));
    let title_y = y + pad_y + (inner - title.height) / 2.;
    ops.push(put(title, x + left + tag[0] + gap, title_y, theme.ink));

    // Operation feedback: right edge, first slot above the center.
    let side = 112. * s;
    let card = snap([
        width as f32 - 16. * s - side,
        height as f32 / 2. - side - 4. * s,
        side,
        side,
    ]);
    ops.push(Op::Panel {
        rect: card,
        radius: CORNER * s,
        fill: theme.card,
        inset: Some((theme.card_border, s.max(1.))),
        backdrop: true,
    });
    let icon = 32. * s;
    let label = fonts.line(&state.feedback.0, 13. * s, 18. / 13., 400, side - 12. * s);
    let value = fonts.line(&state.feedback.1, 20. * s, 24. / 20., 400, side - 12. * s);
    let mut top = card[1] + (side - icon - label.height - value.height - 6. * s) / 2.;
    let center = |w: f32| card[0] + (side - w) / 2.;
    for path in VOLUME {
        ops.push(Op::Icon {
            rect: [center(icon), top, icon, icon],
            path,
            color: theme.ink,
            stroke: 1.8,
        });
    }
    top += icon + 3. * s;
    let (label_x, value_x) = (center(label.width), center(value.width));
    let label_height = label.height;
    ops.push(put(label, label_x, top, theme.ink));
    top += label_height + 3. * s;
    ops.push(put(value, value_x, top, theme.accent));
    ops
}
