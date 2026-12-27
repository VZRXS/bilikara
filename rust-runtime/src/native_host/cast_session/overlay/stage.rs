// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What the composited cast draws, laid out like the Audience page: the
//! request toast, the operation cards, the up-next screen and the cache
//! screen. Every number is a CSS pixel of that page in a 1280x720 viewport,
//! scaled to the output, so a 720p and a 1080p television show one picture
//! and small labels stay legible at a viewing distance.

use super::paint::{Canvas, Color, Fonts, Shadow, Style, Text, snap};
use super::theme::{
    ALERT, ALERT_BORDER, ALERT_INK, Palette, STAGE, STAGE_INK, STATUS_INK, TOAST_HIGHLIGHT,
    TOAST_SHADOW, TRACK, Theme,
};
use super::{Card, Labels, Rect, screen::Count};
use crate::experimental_libav::live_audio::composite::Panel;
use crate::qr_image::encode_qr;
use qrcode::QrCode;

/// CSS pixels of the reference viewport's height.
const VIEWPORT: f32 = 720.;
/// Corners of the request toast and of the operation cards.
pub(super) const TOAST_RADIUS: f32 = 14.;
pub(super) const CARD_RADIUS: f32 = 18.;
/// Corners of the next song and of the songs after it.
pub(super) const FEATURE_RADIUS: f32 = 20.;
pub(super) const ROW_RADIUS: f32 = 14.;
const CARD: f32 = 112.;
const CARD_EDGE: f32 = 16.;
const CARD_GAP: f32 = 8.;

/// The picture of an operation card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Volume,
    Muted,
    Delay,
    DelayLock,
    Pitch,
    Play,
    Pause,
    Seek,
    Next,
    Restart,
}
impl Icon {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "volume" => Self::Volume,
            "muted" => Self::Muted,
            "delay" => Self::Delay,
            "delay-lock" => Self::DelayLock,
            "pitch" => Self::Pitch,
            "play" => Self::Play,
            "pause" => Self::Pause,
            "seek" => Self::Seek,
            "next" => Self::Next,
            "restart" => Self::Restart,
            _ => return None,
        })
    }
    /// Operations of one category replace each other in place.
    pub fn category(self) -> &'static str {
        match self {
            Self::Volume | Self::Muted => "volume",
            Self::Delay => "delay",
            Self::DelayLock => "delay-lock",
            Self::Pitch => "pitch",
            Self::Next => "next",
            Self::Play | Self::Pause | Self::Seek | Self::Restart => "playback",
        }
    }
    /// The outlines of `static/presentation-feedback.js`.
    fn outlines(self) -> &'static [&'static str] {
        match self {
            Self::Volume => &[
                "M11 5 6 9H3v6h3l5 4Z",
                "M15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14",
            ],
            Self::Muted => &["M11 5 6 9H3v6h3l5 4Z", "m16 9 6 6m0-6-6 6"],
            Self::Delay => &["M3 5h18v12H3Z", "M8 21h8m-4-4v4", "M7 9h2m6 4h2"],
            Self::DelayLock => &["M6 11h12v10H6Z", "M8 11V7a4 4 0 0 1 8 0v4"],
            Self::Pitch => &[
                "M9 18V5l12-2v13",
                "M9 5v4l12-2",
                // Every arc is written out: the path parser takes no repeats.
                "M3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0m12 -2a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
            ],
            Self::Play => &["M8 5v14l11-7Z"],
            Self::Pause => &["M7 5v14m10-14v14"],
            Self::Seek => &["M4 6v12l8-6Z", "M12 6v12l8-6Z"],
            Self::Next => &["M6 5v14l11-7Z", "M20 5v14"],
            Self::Restart => &["M7.25 9.25h-3.5v-3.5M4.05 9.1A8.25 8.25 0 1 1 3.75 14"],
        }
    }
    fn draw(self, canvas: &mut Canvas, at: [f32; 3], ink: Color) {
        for path in self.outlines() {
            canvas.path(path, 24., at, Some(1.8), ink);
        }
        if self == Self::Restart {
            canvas.path("m10.25 8.5 5.25 3.5-5.25 3.5z", 24., at, None, ink);
        }
    }
}

/// A queued song as the up-next screen shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Song {
    /// The queue item, to follow its cache.
    pub item: String,
    pub title: String,
    pub requester: String,
    pub seconds: u32,
    pub cache: Cache,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Cache {
    #[default]
    Pending,
    Loading,
    Ready,
    Failed,
}
impl Song {
    fn duration(&self) -> String {
        match (
            self.seconds / 3600,
            self.seconds / 60 % 60,
            self.seconds % 60,
        ) {
            (0, 0, 0) => "—".into(),
            (0, minutes, seconds) => format!("{minutes}:{seconds:02}"),
            (hours, minutes, seconds) => format!("{hours}:{minutes:02}:{seconds:02}"),
        }
    }
    fn requester(&self) -> &str {
        match self.requester.trim() {
            "" => "—",
            name => name,
        }
    }
}

/// A label with its count: `{count}`, and `{count|song|songs}` as the pages
/// resolve it.
pub(super) fn counted(label: &str, count: usize) -> String {
    let (mut text, mut rest) = (String::new(), label);
    while let Some((before, (words, after))) = rest
        .split_once("{count|")
        .and_then(|(before, after)| Some((before, after.split_once('}')?)))
    {
        let (one, other) = words.split_once('|').unwrap_or((words, words));
        text += before;
        text += if count == 1 { one } else { other };
        rest = after;
    }
    (text + rest).replace("{count}", &count.to_string())
}

/// CSS lengths in output pixels.
#[derive(Clone, Copy)]
pub(super) struct Scale {
    width: f32,
    height: f32,
    s: f32,
}
impl Scale {
    pub fn of((width, height): (u32, u32)) -> Self {
        let (width, height) = (width as f32, height as f32);
        Self {
            width,
            height,
            s: height / VIEWPORT,
        }
    }
    pub fn px(self, css: f32) -> f32 {
        css * self.s
    }
    /// `clamp(low, share vw, high)`
    fn vw(self, low: f32, share: f32, high: f32) -> f32 {
        self.px((share / 100. * self.width / self.s).clamp(low, high))
    }
    fn vh(self, low: f32, share: f32, high: f32) -> f32 {
        self.px((share / 100. * self.height / self.s).clamp(low, high))
    }
    /// Borders are whole device pixels, at least one.
    fn hairline(self) -> f32 {
        self.s.floor().max(1.)
    }
    /// From one operation card's slot to the next.
    pub fn slot(self) -> f32 {
        self.px(CARD + CARD_GAP)
    }
}

/// One laid out element. `area` holds everything it draws.
pub(super) enum Piece {
    Toast(Toast),
    Feedback(Feedback),
    Status(Status),
    Alert(Alert),
    Invite(Invite),
}
impl Piece {
    pub fn of(fonts: &mut Fonts, card: &Card, labels: &Labels, theme: Theme, at: Scale) -> Self {
        let status = |lines, bar| Self::Status(Status::column(at, lines, bar, theme));
        let wide = at.width - at.px(56.);
        match card {
            Card::Next { .. } => unreachable!("the up-next screen has its own time"),
            Card::Empty { address } => {
                let code = address.as_deref().and_then(|url| encode_qr(url).ok());
                if let (Some(url), Some(code)) = (address, code) {
                    return Self::Invite(Invite::new(fonts, url, &code, labels, at));
                }
                let style = Style::new(at.vw(17., 2.2, 28.), 700);
                let text = Text::fit(fonts, &labels.empty, style, wide, 3);
                status(vec![(text, STAGE_INK)], None)
            }
            Card::Status {
                title,
                cache,
                detail,
                percent,
                ..
            } => {
                let title_style = Style::new(at.vw(18., 2.4, 30.), 700);
                let size = at.vw(14., 1.6, 20.);
                let detail_style = Style::new(size, 400).line(size * 1.5);
                let detail = detail.as_ref().unwrap_or(match cache {
                    Cache::Loading => &labels.caching,
                    Cache::Failed => &labels.cache_failed,
                    _ => &labels.pending,
                });
                let title = Text::fit(fonts, title, title_style, at.px(900.).min(wide), 6);
                let detail = Text::fit(fonts, detail, detail_style, wide, 12);
                // Without a known share the page leaves the track empty.
                let bar = (*cache == Cache::Loading).then(|| percent.unwrap_or(0));
                status(vec![(title, STATUS_INK), (detail, STATUS_INK)], bar)
            }
            Card::Broken => Self::Alert(Alert::new(fonts, &labels.broken, at)),
        }
    }
    pub fn area(&self) -> [f32; 4] {
        match self {
            Self::Toast(piece) => piece.shadow.around(piece.card),
            Self::Feedback(piece) => piece.card,
            Self::Status(piece) => piece.area,
            Self::Alert(piece) => piece.card,
            Self::Invite(piece) => piece.area,
        }
    }
    /// The CSS `backdrop-filter` of a floating surface.
    pub fn panel(&self) -> Option<Panel> {
        let (at, bounds, corner, [sigma, saturation]) = match self {
            Self::Toast(p) => (p.at, p.card, p.radius(), TOAST_FILTER),
            Self::Feedback(p) => (p.at, p.card, p.at.px(CARD_RADIUS), SURFACE_FILTER),
            Self::Status(_) | Self::Alert(_) | Self::Invite(_) => return None,
        };
        Some(Panel {
            bounds,
            corner,
            sigma: at.px(sigma),
            saturation,
            opacity: 1.,
            ..Default::default()
        })
    }
    pub fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        match self {
            Self::Toast(piece) => piece.draw(fonts, canvas),
            Self::Feedback(piece) => piece.draw(fonts, canvas),
            Self::Status(piece) => piece.draw(fonts, canvas),
            Self::Alert(piece) => piece.draw(fonts, canvas),
            Self::Invite(piece) => piece.draw(fonts, canvas),
        }
    }
}

/// `backdrop-filter` blur radius and saturation of the operation cards
/// (`ui-surfaces.css`) and of the request toast (`incoming-request.css`).
const SURFACE_FILTER: [f32; 2] = [12., 1.];
const TOAST_FILTER: [f32; 2] = [18., 1.12];

fn surface(canvas: &mut Canvas, card: [f32; 4], palette: &Palette, at: Scale) {
    let r = at.px(CARD_RADIUS);
    canvas.rounded(card, r, palette.surface);
    canvas.border(card, r, at.hairline(), palette.line);
}

/// `incoming-request.css`: a label chip, then the title, at the top left.
pub(super) struct Toast {
    palette: &'static Palette,
    at: Scale,
    pub label: Text,
    pub title: Text,
    pub chip: [f32; 4],
    pub card: [f32; 4],
    shadow: Shadow,
}
impl Toast {
    /// A card this low rounds to half its height at most.
    fn radius(&self) -> f32 {
        self.at.px(TOAST_RADIUS).min(self.card[3] / 2.)
    }
    pub fn new(fonts: &mut Fonts, label: &str, title: &str, theme: Theme, at: Scale) -> Self {
        let px = |css| at.px(css);
        let (left, right, gap, border) = (px(9.), px(13.), px(10.), at.hairline());
        let size = at.vw(15., 1.5, 22.);
        let label_style = Style::new(size * 0.76, 700)
            .line(size * 0.76 * 1.55)
            .spacing(0.04);
        let limit = at.width * 0.5 - 2. * border - left - right;
        let label = Text::fit(fonts, label, label_style, limit / 2., 1);
        let chip_width = label.width + 2. * px(8.);
        let style = Style::new(size, 700).line(size * 1.55);
        let title = Text::fit(fonts, title, style, limit - gap - chip_width, 1);
        let (x, y) = (px(18.), px(18.));
        let chip_height = label.height + 2. * px(4.);
        let row = chip_height.max(title.height);
        // A shortened title still fills the widest card.
        let title_width = if title.cut {
            limit - gap - chip_width
        } else {
            title.width
        };
        let content = left + chip_width + gap + title_width + right;
        let card = [x, y, content + 2. * border, row + 2. * px(8.) + 2. * border];
        let chip = [
            x + border + left,
            y + border + px(8.) + (row - chip_height) / 2.,
            chip_width,
            chip_height,
        ];
        Self {
            palette: theme.palette(),
            at,
            label,
            title,
            chip,
            card: snap(card),
            shadow: TOAST_SHADOW.scaled(at.s),
        }
    }
    fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let (at, palette) = (self.at, self.palette);
        let r = self.radius();
        canvas.shadow(self.card, r, self.shadow);
        canvas.rounded(self.card, r, palette.toast);
        let border = at.hairline();
        let [x, y, w, h] = self.card;
        let inner = [x + border, y + border, w - 2. * border, h - 2. * border];
        canvas.inset_top(inner, r - border, border, TOAST_HIGHLIGHT);
        canvas.border(self.card, r, border, palette.toast_border);
        canvas.rounded(snap(self.chip), at.px(9.), palette.toast_label);
        let [chip_x, chip_y, chip_w, chip_h] = self.chip;
        self.label.draw(
            fonts,
            canvas,
            [chip_x + at.px(8.), chip_y + at.px(4.), 0.],
            0.,
            palette.toast_label_ink,
        );
        let top = chip_y + (chip_h - self.title.height) / 2.;
        let title_x = chip_x + chip_w + at.px(10.);
        self.title
            .draw(fonts, canvas, [title_x, top, 0.], 0., palette.ink);
    }
}

/// A square operation card: icon, label and value, centered as one column.
/// Laid out in the first slot, whose lower edge is above the middle.
pub(super) struct Feedback {
    palette: &'static Palette,
    at: Scale,
    icon: Option<Icon>,
    pub label: Text,
    pub value: Option<Text>,
    pub card: [f32; 4],
    /// The strength of all it says.
    pub ink: f32,
}
impl Feedback {
    pub fn new(
        fonts: &mut Fonts,
        icon: Option<Icon>,
        [label, value]: [&str; 2],
        theme: Theme,
        at: Scale,
    ) -> Self {
        let px = |css| at.px(css);
        let inner = px(CARD - 14.);
        let label_style = Style::new(px(14.), 400).line(px(16.));
        // The column has room for three lines beside an icon, never more.
        let lines = if value.is_empty() { 3 } else { 2 };
        let label = Text::fit(fonts, label, label_style, inner, lines);
        let value = (!value.is_empty()).then(|| {
            let style = Style::new(px(20.), 400).line(px(24.));
            Text::fit(fonts, value, style, inner, 1)
        });
        let card = [
            at.width - px(CARD_EDGE + CARD),
            at.height / 2. - px(CARD_GAP / 2. + CARD),
            px(CARD),
            px(CARD),
        ];
        Self {
            palette: theme.palette(),
            at,
            icon,
            label,
            value,
            card: snap(card),
            ink: 1.,
        }
    }
    fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let (at, palette) = (self.at, self.palette);
        surface(canvas, self.card, palette, at);
        let [x, y, w, h] = self.card;
        let gap = at.px(3.);
        let icon = self.icon.map_or(0., |_| at.px(32.) + gap);
        let value = self.value.as_ref().map_or(0., |text| gap + text.height);
        let mut top = y + (h - icon - self.label.height - value) / 2.;
        let faded = |Color(rgb, alpha)| Color(rgb, alpha * self.ink);
        if let Some(icon) = self.icon {
            let size = at.px(32.);
            let ink = faded(palette.ink);
            icon.draw(canvas, [x + (w - size) / 2., top, size], ink);
            top += size + gap;
        }
        self.label
            .draw(fonts, canvas, [x, top, w], 0.5, faded(palette.ink));
        if let Some(value) = &self.value {
            top += self.label.height + gap;
            value.draw(fonts, canvas, [x, top, w], 0.5, faded(palette.accent_text));
        }
    }
}

/// `.presentation-output-error`: one line near the lower edge.
pub(super) struct Alert {
    at: Scale,
    pub text: Text,
    pub card: [f32; 4],
}
impl Alert {
    pub fn new(fonts: &mut Fonts, text: &str, at: Scale) -> Self {
        let style = Style::new(at.px(13.), 400);
        let (side, end) = (at.px(15.) + at.hairline(), at.px(11.) + at.hairline());
        let limit = at.px(760.).min(at.width - at.px(36.));
        let text = Text::fit(fonts, text, style, limit - 2. * side, 3);
        let (w, h) = (text.width + 2. * side, text.height + 2. * end);
        let card = [(at.width - w) / 2., at.height - at.px(18.) - h, w, h];
        Self {
            at,
            text,
            card: snap(card),
        }
    }
    fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let (r, line) = (self.at.px(12.), self.at.hairline());
        canvas.rounded(self.card, r, ALERT);
        canvas.border(self.card, r, line, ALERT_BORDER);
        let [x, y, w, _] = self.card;
        let top = y + line + self.at.px(11.);
        self.text.draw(fonts, canvas, [x, top, w], 0.5, ALERT_INK);
    }
}

/// `.presentation-output-empty` and `.presentation-download-status`: centered
/// lines, then a progress bar while a song is being cached.
pub(super) struct Status {
    palette: &'static Palette,
    at: Scale,
    lines: Vec<(Text, Color)>,
    percent: Option<u32>,
    top: f32,
    area: [f32; 4],
}
impl Status {
    fn column(at: Scale, lines: Vec<(Text, Color)>, percent: Option<u32>, theme: Theme) -> Self {
        let gap = at.px(16.);
        let bar = percent.map_or(0., |_| gap + at.px(8.));
        let text: f32 = lines.iter().map(|(line, _)| line.height).sum();
        let height = text + gap * (lines.len() - 1) as f32 + bar;
        let width = lines
            .iter()
            .map(|(line, _)| line.width)
            .fold(percent.map_or(0., |_| at.px(360.)), f32::max);
        let top = (at.height - height) / 2.;
        let margin = at.px(8.);
        let area = [
            (at.width - width) / 2. - margin,
            top - margin,
            width + 2. * margin,
            height + 2. * margin,
        ];
        Self {
            palette: theme.palette(),
            at,
            lines,
            percent,
            top,
            area,
        }
    }
    fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let at = self.at;
        let mut top = self.top;
        for (line, color) in &self.lines {
            line.draw(fonts, canvas, [0., top, at.width], 0.5, *color);
            top += line.height + at.px(16.);
        }
        if let Some(percent) = self.percent {
            let (width, height) = (at.px(360.), at.px(8.));
            let bar = [(at.width - width) / 2., top, width, height];
            canvas.rounded(snap(bar), height / 2., TRACK);
            let filled = width * percent.min(100) as f32 / 100.;
            if filled > 0. {
                let bar = snap([bar[0], top, filled, height]);
                canvas.rounded(bar, bar[2].min(bar[3]) / 2., self.palette.accent);
            }
        }
    }
}

/// `.presentation-idle-invite`: the Remote's QR and what to do with it.
/// On this dark stage a camera finds the code by the light margin around it:
/// the four modules of the standard.
const QUIET: usize = 4;
pub(super) struct Invite {
    at: Scale,
    /// The white square with its margin.
    pub code: [f32; 4],
    /// SVG path data with one unit per module.
    dark: String,
    modules: f32,
    pub lines: Vec<(Text, Color, f32)>,
    left: f32,
    area: [f32; 4],
}
impl Invite {
    fn new(fonts: &mut Fonts, url: &str, qr: &QrCode, labels: &Labels, at: Scale) -> Self {
        let modules = qr.width() + 2 * QUIET;
        // Whole pixels per module, or its edges blur.
        let module = (at.vh(150., 38., 520.) / modules as f32).floor().max(1.);
        let side = module * modules as f32;
        let (columns, rows) = (at.vw(20., 3., 56.), at.vh(8., 1.4, 16.));
        let wide = at.width * 0.44;
        let size = at.vw(24., 3.4, 64.);
        let title = Style::new(size, 700).line(size * 1.25);
        let size = at.vw(17., 2.2, 42.);
        let text = Style::new(size, 700).line(size * 1.4);
        const INK: Color = Color([255, 255, 255], 1.);
        let mut below = 0.;
        let lines: Vec<_> = [
            (labels.invite.as_str(), title, INK, 2),
            (labels.invite_hint.as_str(), text, STAGE_INK, 3),
            (url, text, INK, 2),
        ]
        .map(|(value, style, ink, lines)| {
            let line = Text::fit(fonts, value, style, wide, lines);
            let top = below;
            below += line.height + rows;
            (line, ink, top)
        })
        .into();
        let text_height = below - rows;
        let text_width = lines.iter().map(|(line, ..)| line.width).fold(0., f32::max);
        let width = side + columns + text_width;
        let x = ((at.width - width) / 2.).round();
        let code = [x, ((at.height - side) / 2.).round(), side, side];
        // One subpath for every dark run of a row.
        let mut dark = String::new();
        for y in 0..qr.width() {
            let mut x = 0;
            while x < qr.width() {
                let run = (x..qr.width())
                    .take_while(|x| qr[(*x, y)] == qrcode::Color::Dark)
                    .count();
                if run > 0 {
                    dark += &format!("M{x} {y}h{run}v1h-{run}z");
                }
                x += run + 1;
            }
        }
        let middle = at.height / 2.;
        let lines = lines
            .into_iter()
            .map(|(line, ink, top)| (line, ink, middle - text_height / 2. + top))
            .collect();
        let (high, margin) = (side.max(text_height), at.px(8.));
        let area = [
            x - margin,
            middle - high / 2. - margin,
            width + 2. * margin,
            high + 2. * margin,
        ];
        Self {
            at,
            code,
            dark,
            modules: qr.width() as f32,
            lines,
            left: x + side + columns,
            area,
        }
    }
    fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let corner = self.at.px(TOAST_RADIUS);
        canvas.rounded(self.code, corner, Color([255, 255, 255], 1.));
        let [x, y, side, _] = self.code;
        let module = side / (self.modules + 2. * QUIET as f32);
        let margin = module * QUIET as f32;
        let at = [x + margin, y + margin, module * self.modules];
        canvas.path(&self.dark, self.modules, at, None, Color([0, 0, 0], 1.));
        for (line, ink, top) in &self.lines {
            let width = self.at.width - self.left;
            line.draw(fonts, canvas, [self.left, *top, width], 0., *ink);
        }
    }
}

pub(super) struct SongRow {
    pub title: Text,
    pub requester: Text,
    duration: Text,
    cache: Cache,
    /// The songs after the next one are numbered; the next one is playing.
    pub number: Option<Text>,
    /// The row's box and its padding.
    pub top: f32,
    pub height: f32,
    inset: f32,
    pad: f32,
}

const RING: &str = "M22 3A19 19 0 1 1 22 41A19 19 0 1 1 22 3Z";

/// `.player-delay-overlay`: heading and countdown, the next song, the songs
/// after it and the total.
pub(super) struct UpNext {
    palette: &'static Palette,
    at: Scale,
    pub heading: Text,
    countdown: String,
    total_seconds: u32,
    pub circle: [f32; 4],
    pub primary: SongRow,
    pub later: Text,
    later_top: f32,
    pub rows: Vec<SongRow>,
    pub note: Option<(Text, f32)>,
    pub total: Text,
    pub chip: [f32; 4],
    left: f32,
    pub area: [f32; 4],
}
impl UpNext {
    pub fn new(fonts: &mut Fonts, card: &Card, labels: &Labels, theme: Theme, at: Scale) -> Self {
        let Card::Next {
            next,
            total_seconds,
            later,
            songs,
        } = card
        else {
            unreachable!("only the next song has this screen");
        };
        let px = |css| at.px(css);
        // The same share of the picture on every side.
        let (left, edge) = (at.width * 0.07, at.height * 0.07);
        let gap = at.vh(8., 1.7, 22.);
        let width = at.width - 2. * left;
        let heading = Style::new(at.vw(22., 2.5, 48.), 700).spacing(0.02);
        let heading = Text::fit(fonts, &labels.next, heading, width * 0.75, 1);
        let diameter = at.vw(50., 4.5, 86.);
        let head = heading.height.max(diameter);
        let badge = Self::badge(at);
        let meta_size = at.vw(14., 1.56, 30.);
        let meta = Style::new(meta_size, 700).line(meta_size * 1.25);
        let column = Self::gap(at);
        let [first, who, time] = Self::widths(at);
        let mut row = |song: &Song, size: f32, [inset, pad]: [f32; 2], number: Option<usize>| {
            let room = width - 2. * inset - first - who - time - 3. * column;
            let title = Style::new(size, 700).line(size * 1.3);
            let number = number.map(|n| {
                let size = at.vw(14., 1.45, 28.);
                Text::shape(
                    fonts,
                    &n.to_string(),
                    Style::new(size, 700).line(size),
                    None,
                )
            });
            let name = match song.title.trim() {
                "" => &labels.untitled,
                name => name,
            };
            SongRow {
                title: Text::fit(fonts, name, title, room, 2),
                requester: Text::fit(fonts, song.requester(), meta, who, 1),
                duration: Text::fit(fonts, &song.duration(), meta, time, 1),
                cache: song.cache,
                number,
                top: 0.,
                height: 0.,
                inset,
                pad,
            }
        };
        let border = at.hairline();
        let inset = at.vw(14., 1.8, 34.) + border;
        let mut primary = row(next, at.vw(18., 2.35, 46.), [inset, px(12.) + border], None);
        let (size, inner) = (at.vw(16., 1.875, 36.), [inset, px(6.) + border]);
        let mut rows: Vec<SongRow> = later
            .iter()
            .enumerate()
            .map(|(n, song)| row(song, size, inner, Some(n + 1)))
            .collect();
        let content = |row: &SongRow| badge.max(row.title.height).max(row.requester.height);
        let title = Style::new(at.vw(15., 1.7, 33.), 700);
        let later = Text::fit(fonts, &labels.later, title, width, 1);
        let style = Style::new(at.vw(14., 1.56, 30.), 700);
        let note = (rows.is_empty())
            .then(|| Text::fit(fonts, &labels.later_empty, style, width - px(48.), 1));
        let total = counted(&labels.total, *songs);
        let total = Style::new(at.vw(14., 1.45, 28.), 700).fit(fonts, &total, width);
        let chip_height = total.height + px(12.);
        let fixed = head + px(4.) + later.height + chip_height + 4. * gap;
        primary.top = edge + head + gap;
        primary.height = (at.vh(64., 11.5, 132.)).max(content(&primary) + 2. * primary.pad);
        let later_top = primary.top + primary.height + gap + px(4.);
        let list = later_top + later.height + gap;
        // As many songs as fit, each of them whole.
        let end = list + at.height - 2. * edge - fixed - primary.height;
        let low = at.vh(42., 6.6, 80.);
        let mut top = list;
        rows.retain_mut(|row| {
            (row.top, row.height) = (top, low.max(content(row) + 2. * row.pad));
            top += row.height + px(8.);
            top - px(8.) <= end
        });
        let note = note.map(|text| (text, list + px(16.)));
        let chip = [
            left,
            at.height - edge - chip_height,
            total.width + px(32.),
            chip_height,
        ];
        let circle = [
            at.width - left - diameter,
            edge + (head - diameter) / 2.,
            diameter,
            diameter,
        ];
        let out = px(42.);
        Self {
            palette: theme.palette(),
            at,
            heading,
            countdown: labels.countdown.clone(),
            total_seconds: *total_seconds,
            circle,
            primary,
            later,
            later_top,
            rows,
            note,
            total,
            chip,
            left,
            area: [left - out, 0., width + 2. * out, at.height],
        }
    }
    /// The columns after the badge: title, requester and the end of the time.
    pub fn columns(&self, row: &SongRow) -> [f32; 3] {
        let at = self.at;
        let (start, end) = (self.badge_x(row), at.width - self.left - row.inset);
        let [first, who, time] = Self::widths(at);
        let gap = Self::gap(at);
        [start + first + gap, end - time - gap - who, end]
    }
    /// Badge, requester and duration; the title takes the rest.
    fn widths(at: Scale) -> [f32; 3] {
        [
            at.vw(30., 3., 58.),
            at.vw(90., 12.5, 240.),
            at.vw(48., 5.5, 106.),
        ]
    }
    fn gap(at: Scale) -> f32 {
        at.vw(12., 1.4, 22.)
    }
    fn badge(at: Scale) -> f32 {
        at.vw(28., 2.7, 52.)
    }
    /// The next song's own surface.
    pub fn feature(&self) -> [f32; 4] {
        let width = self.at.width - 2. * self.left;
        [self.left, self.primary.top, width, self.primary.height]
    }
    pub fn badge_x(&self, row: &SongRow) -> f32 {
        self.left + row.inset
    }
    /// What the countdown changes: the ring and the widest number in it.
    pub fn band(&self, fonts: &mut Fonts, frame: (u32, u32)) -> Rect {
        let inset = self.at.px(6.);
        let [x, y, size, _] = self.circle;
        let widest = (self.numbers())
            .map(|n| self.count(fonts, n).width)
            .fold(size - 2. * inset, f32::max);
        let left = x + (size - widest) / 2.;
        Rect::around([left, y + inset, widest, size - 2. * inset], frame)
    }
    fn count(&self, fonts: &mut Fonts, seconds: u32) -> Text {
        let style = Style::new(self.at.vw(16., 1.7, 33.), 700);
        let text = self.countdown.replace("{n}", &seconds.to_string());
        Text::shape(fonts, &text, style.line(style.size), None)
    }
    /// The heading and the countdown's own surface.
    fn draw_head(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let palette = self.palette;
        let [_, y, size, _] = self.circle;
        let top = y + (size - self.heading.height) / 2.;
        self.heading
            .draw(fonts, canvas, [self.left, top, 0.], 0., palette.ink);
        let circle = snap(self.circle);
        canvas.rounded(circle, size / 2., palette.count);
        canvas.path(RING, 44., self.ring(), Some(3.2), palette.count_track);
    }
    fn ring(&self) -> [f32; 3] {
        let ([x, y, size, _], inset) = (self.circle, self.at.px(6.));
        [x + inset, y + inset, size - 2. * inset]
    }
    /// What moves on the surface: all of it lies in `band`.
    pub fn draw_count(&self, fonts: &mut Fonts, canvas: &mut Canvas, count: Count) {
        self.draw_progress(canvas, count.share);
        self.draw_number(fonts, canvas, count.seconds);
    }
    /// The `share` left of the ring, clockwise from the top.
    pub fn draw_progress(&self, canvas: &mut Canvas, share: f32) {
        if share <= 0. {
            return;
        }
        let arc = (share < 0.9995).then(|| {
            let angle = share * std::f32::consts::TAU;
            let (x, y) = (22. + 19. * angle.sin(), 22. - 19. * angle.cos());
            format!("M22 3A19 19 0 {} 1 {x:.3} {y:.3}", u8::from(share > 0.5))
        });
        let color = self.palette.count_progress;
        canvas.path(
            arc.as_deref().unwrap_or(RING),
            44.,
            self.ring(),
            Some(3.2),
            color,
        );
    }
    pub fn draw_number(&self, fonts: &mut Fonts, canvas: &mut Canvas, seconds: u32) {
        let text = self.count(fonts, seconds);
        let [x, y, size, _] = self.circle;
        let top = y + (size - text.height) / 2.;
        text.draw(fonts, canvas, [x, top, size], 0.5, self.palette.accent_text);
    }
    /// The page counts its fade as well, and stops at zero.
    pub fn numbers(&self) -> std::ops::RangeInclusive<u32> {
        0..=self.total_seconds + 1
    }
    /// Everything but what `draw_count` adds.
    pub fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let (at, palette) = (self.at, self.palette);
        self.draw_head(fonts, canvas);
        let width = at.width - 2. * self.left;
        let feature = snap(self.feature());
        let r = at.px(FEATURE_RADIUS);
        for shadow in palette.feature_shadows {
            canvas.shadow(feature, r, shadow.scaled(at.s));
        }
        canvas.rounded_gradient(feature, r, palette.feature);
        canvas.border(feature, r, at.hairline(), palette.feature_border);
        self.draw_row(fonts, canvas, &self.primary);
        let later = [self.left, self.later_top, 0.];
        self.later
            .draw(fonts, canvas, later, 0., palette.accent_text);
        for row in &self.rows {
            let card = snap([self.left, row.top, width, row.height]);
            canvas.rounded(card, at.px(ROW_RADIUS), palette.row);
            canvas.border(card, at.px(ROW_RADIUS), at.hairline(), palette.row_border);
            self.draw_row(fonts, canvas, row);
        }
        if let Some((note, top)) = &self.note {
            let note_box = [self.left, *top, width];
            note.draw(fonts, canvas, note_box, 0.5, palette.muted);
        }
        let chip = snap(self.chip);
        canvas.rounded(chip, chip[3] / 2., palette.chip);
        let text = [self.chip[0] + at.px(16.), self.chip[1] + at.px(6.), 0.];
        self.total.draw(fonts, canvas, text, 0., palette.chip_ink);
    }
    fn draw_row(&self, fonts: &mut Fonts, canvas: &mut Canvas, row: &SongRow) {
        let (at, palette) = (self.at, self.palette);
        let size = Self::badge(at);
        let middle = row.top + row.height / 2.;
        let x = self.badge_x(row);
        let badge = snap([x, middle - size / 2., size, size]);
        let r = badge[2] / 2.;
        canvas.shadow(badge, r, palette.badge_shadow.scaled(at.s));
        let (ink, border, halo) = match row.cache {
            Cache::Pending | Cache::Loading => (palette.muted, palette.badge_border, None),
            Cache::Ready => (
                palette.ready,
                palette.ready_border,
                Some(palette.ready_halo),
            ),
            Cache::Failed => (palette.failed, palette.failed, Some(palette.failed_halo)),
        };
        if let Some(halo) = halo {
            canvas.halo(badge, r, at.px(3.), halo);
        }
        canvas.rounded(badge, r, palette.badge);
        canvas.border(badge, r, at.hairline(), border);
        let mark = (size - 2. * at.hairline()) * 0.7;
        let mark = [x + (size - mark) / 2., middle - mark / 2., mark];
        match (&row.number, row.cache) {
            (_, Cache::Failed) => canvas.path("M18 6L6 18M6 6l12 12", 24., mark, Some(2.), ink),
            (None, _) => canvas.path("M8 5v14l11-7z", 24., mark, None, ink),
            (Some(number), _) => {
                let top = middle - number.height / 2.;
                number.draw(fonts, canvas, [x, top, size], 0.5, ink);
            }
        }
        let [title, who, end] = self.columns(row);
        let mut cell = |text: &Text, x: f32, align: f32, ink: Color| {
            let top = middle - text.height / 2.;
            text.draw(fonts, canvas, [x, top, 0.], align, ink);
        };
        cell(&row.title, title, 0., palette.ink);
        cell(&row.requester, who, 0., palette.muted);
        cell(&row.duration, end, 1., palette.muted);
    }
}
impl Style {
    fn fit(self, fonts: &mut Fonts, value: &str, width: f32) -> Text {
        Text::fit(fonts, value, self, width, 1)
    }
}

/// What a full-frame card stands on. Only the up-next screen has a theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Backdrop {
    UpNext(Theme),
    Stage,
}
impl Backdrop {
    pub fn of(card: &Card, theme: Theme) -> Option<Self> {
        match card {
            Card::Next { .. } => Some(Self::UpNext(theme)),
            Card::Empty { .. } | Card::Status { .. } => Some(Self::Stage),
            // The video that failed leaves its frame black.
            Card::Broken => None,
        }
    }
    pub fn draw(self, canvas: &mut Canvas) {
        let (width, height) = (canvas.width as f32, canvas.height as f32);
        let mix = |a: [u8; 3], b: [u8; 3], t: f32| -> [f32; 3] {
            std::array::from_fn(|c| {
                let (a, b) = (f32::from(a[c]), f32::from(b[c]));
                a + (b - a) * t
            })
        };
        match self {
            Self::Stage => {
                let (cx, cy) = (width / 2., height / 2.);
                let end = cx.hypot(cy) * 0.72;
                let [center, edge] = STAGE;
                canvas.cover(|x, y| mix(center, edge, ((x - cx).hypot(y - cy) / end).min(1.)));
            }
            Self::UpNext(theme) => {
                let palette = theme.palette();
                let (Color(glow, strength), end) = palette.glow;
                let end = width.hypot(height) * end;
                canvas.cover(|x, y| {
                    let t = (x + y) / (width + height);
                    let stops = palette.backdrop;
                    let n = (1..stops.len() - 1).take_while(|n| stops[*n].1 < t).count();
                    let ((from, start), (to, stop)) = (stops[n], stops[n + 1]);
                    let base = mix(from, to, ((t - start) / (stop - start)).clamp(0., 1.));
                    let alpha = strength * (1. - x.hypot(y) / end).max(0.);
                    std::array::from_fn(|c| f32::from(glow[c]) * alpha + base[c] * (1. - alpha))
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_over_an_hour_is_written_like_the_audience_page() {
        let written = |seconds| {
            Song {
                seconds,
                ..Song::default()
            }
            .duration()
        };
        assert_eq!(
            [0, 59, 261, 3599, 3600, 3725].map(written),
            ["—", "0:59", "4:21", "59:59", "1:00:00", "1:02:05"]
        );
    }
}
