//! What the composited cast draws, laid out like the Audience page: the
//! request toast, the operation cards, the up-next screen and the cache
//! screen. Every number is a CSS pixel of that page in a 1280x720 viewport,
//! scaled to the output, so a 720p and a 1080p television show one picture
//! and small labels stay legible at a viewing distance.

use super::paint::{Canvas, Color, Fonts, Shadow, Style, Text, snap};
use super::theme::{
    Palette, STAGE, STAGE_INK, STATUS_INK, TOAST_HIGHLIGHT, TOAST_SHADOW, TRACK, Theme,
};
use super::{Card, Labels, Rect};

/// CSS pixels of the reference viewport's height.
const VIEWPORT: f32 = 720.;
/// Corners of the request toast and of the operation cards.
pub(super) const TOAST_RADIUS: f32 = 14.;
pub(super) const CARD_RADIUS: f32 = 18.;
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
    pub title: String,
    pub requester: String,
    pub seconds: u32,
    pub cache: Cache,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Cache {
    #[default]
    Pending,
    Ready,
    Failed,
}
impl Song {
    fn duration(&self) -> String {
        match self.seconds {
            0 => "—".into(),
            n => format!("{}:{:02}", n / 60, n % 60),
        }
    }
    fn requester(&self) -> &str {
        match self.requester.trim() {
            "" => "—",
            name => name,
        }
    }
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
    Paused(Paused),
    Status(Status),
    Next(Box<UpNext>),
}
impl Piece {
    pub fn of(fonts: &mut Fonts, card: &Card, labels: &Labels, theme: Theme, at: Scale) -> Self {
        let message = |fonts: &mut Fonts, text: &str| {
            let style = Style::new(at.vw(17., 2.2, 28.), 650);
            let text = Text::fit(fonts, text, style, at.width - at.px(56.), 3);
            Self::Status(Status::column(at, vec![(text, STAGE_INK)], None, theme))
        };
        let song = |fonts: &mut Fonts, title: &str, detail: &str, percent| {
            let width = at.px(900.).min(at.width - at.px(56.));
            let title_style = Style::new(at.vw(18., 2.4, 30.), 650);
            let size = at.vw(14., 1.6, 20.);
            let detail_style = Style::new(size, 400).line(size * 1.5);
            let title = Text::fit(fonts, title, title_style, width, 6);
            let detail = Text::fit(fonts, detail, detail_style, width, 2);
            let lines = vec![(title, STATUS_INK), (detail, STATUS_INK)];
            Self::Status(Status::column(at, lines, percent, theme))
        };
        match card {
            Card::Paused => Self::Paused(Paused::new(fonts, &labels.paused, theme, at)),
            Card::Next { next: None, .. } => message(fonts, &labels.finished),
            Card::Next { .. } => Self::Next(Box::new(UpNext::new(fonts, card, labels, theme, at))),
            Card::Waiting { caching: None } => message(fonts, &labels.waiting),
            Card::Waiting {
                caching: Some((title, percent)),
            } => {
                let detail = format!("{} {percent}%", labels.caching);
                song(fonts, title, &detail, Some(*percent))
            }
            Card::Failed { title } => song(fonts, title, &labels.failed, None),
            Card::Coming { title } => song(fonts, title, &labels.next, None),
        }
    }
    pub fn area(&self) -> [f32; 4] {
        match self {
            Self::Toast(piece) => piece.shadow.around(piece.card),
            Self::Feedback(piece) => piece.card,
            Self::Paused(piece) => piece.card,
            Self::Status(piece) => piece.area,
            Self::Next(piece) => piece.area,
        }
    }
    pub fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        match self {
            Self::Toast(piece) => piece.draw(fonts, canvas),
            Self::Feedback(piece) => piece.draw(fonts, canvas),
            Self::Paused(piece) => piece.draw(fonts, canvas),
            Self::Status(piece) => piece.draw(fonts, canvas),
            Self::Next(piece) => piece.draw(fonts, canvas),
        }
    }
}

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
    pub fn new(fonts: &mut Fonts, label: &str, title: &str, theme: Theme, at: Scale) -> Self {
        let px = |css| at.px(css);
        let (left, right, gap, border) = (px(9.), px(13.), px(10.), at.hairline());
        let size = at.vw(15., 1.5, 22.);
        let label_style = Style::new(size * 0.76, 800)
            .line(size * 0.76 * 1.55)
            .spacing(0.04);
        let limit = at.width * 0.5 - 2. * border - left - right;
        let label = Text::fit(fonts, label, label_style, limit / 2., 1);
        let chip_width = label.width + 2. * px(8.);
        let style = Style::new(size, 800).line(size * 1.55);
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
        // A card this low rounds to half its height at most.
        let r = at.px(TOAST_RADIUS).min(self.card[3] / 2.);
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
        let label_style = Style::new(px(13.), 400).line(px(18.));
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
        if let Some(icon) = self.icon {
            let size = at.px(32.);
            icon.draw(canvas, [x + (w - size) / 2., top, size], palette.ink);
            top += size + gap;
        }
        self.label
            .draw(fonts, canvas, [x, top, w], 0.5, palette.ink);
        if let Some(value) = &self.value {
            top += self.label.height + gap;
            value.draw(fonts, canvas, [x, top, w], 0.5, palette.accent);
        }
    }
}

/// The page has no lasting pause mark; a television needs one to tell a held
/// picture from a broken one. It is the shared floating surface.
pub(super) struct Paused {
    palette: &'static Palette,
    at: Scale,
    label: Text,
    card: [f32; 4],
}
impl Paused {
    fn new(fonts: &mut Fonts, label: &str, theme: Theme, at: Scale) -> Self {
        let style = Style::new(at.px(18.), 700).line(at.px(24.));
        let label = Text::fit(fonts, label, style, at.width / 2., 1);
        let (w, h) = (label.width + at.px(20. + 24. + 8. + 20.), at.px(48.));
        Self {
            palette: theme.palette(),
            at,
            label,
            card: snap([(at.width - w) / 2., (at.height - h) / 2., w, h]),
        }
    }
    fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let (at, palette) = (self.at, self.palette);
        surface(canvas, self.card, palette, at);
        let [x, y, ..] = self.card;
        let icon = [x + at.px(20.), y + at.px(12.), at.px(24.)];
        Icon::Pause.draw(canvas, icon, palette.ink);
        let left = x + at.px(20. + 24. + 8.);
        self.label
            .draw(fonts, canvas, [left, y + at.px(12.), 0.], 0., palette.ink);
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

/// Reduces `sizes` to `space` the way flex items shrink: by their own size,
/// never below their minimum.
fn shrink(sizes: &mut [f32], minimums: &[f32], space: f32) {
    let mut frozen = vec![false; sizes.len()];
    loop {
        let excess = sizes.iter().sum::<f32>() - space;
        let flexible: f32 = (sizes.iter().zip(&frozen))
            .filter_map(|(size, frozen)| (!frozen).then_some(size))
            .sum();
        if excess <= 0.01 || flexible <= 0. {
            return;
        }
        let keep = (1. - excess / flexible).max(0.);
        let mut clamped = false;
        for n in 0..sizes.len() {
            if !frozen[n] && sizes[n] * keep < minimums[n] {
                (sizes[n], frozen[n], clamped) = (minimums[n], true, true);
            }
        }
        if !clamped {
            for n in (0..sizes.len()).filter(|n| !frozen[*n]) {
                sizes[n] *= keep;
            }
            return;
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

/// `.player-delay-overlay`: heading and countdown, the next song, the songs
/// after it and the total.
pub(super) struct UpNext {
    palette: &'static Palette,
    at: Scale,
    pub heading: Text,
    countdown: String,
    seconds: u32,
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
    area: [f32; 4],
}
impl UpNext {
    pub fn new(fonts: &mut Fonts, card: &Card, labels: &Labels, theme: Theme, at: Scale) -> Self {
        let Card::Next {
            next: Some(next),
            seconds,
            total_seconds,
            later,
            more,
            songs,
        } = card
        else {
            unreachable!("only a next song has this screen");
        };
        let px = |css| at.px(css);
        let left = at.vw(32., 8., 120.);
        let edge = at.vw(32., 5., 64.);
        let gap = at.vw(16., 2., 24.);
        let width = at.width - 2. * left;
        let heading = Style::new(at.vw(28., 3.5, 42.), 800).spacing(0.02);
        let heading = Text::fit(fonts, &labels.next, heading, width * 0.75, 1);
        let diameter = at.vw(64., 6., 84.);
        let head = heading.height.max(diameter);
        let badge = at.vw(34., 3.5, 44.);
        let meta_size = at.vw(16., 2., 24.);
        let meta = Style::new(meta_size, 700).line(meta_size * 1.25);
        let column = px(20.);
        let [first, who, time] = Self::widths(at);
        let mut row = |song: &Song, size: f32, [inset, pad]: [f32; 2], number: Option<usize>| {
            let room = width - 2. * inset - first - who - time - 3. * column;
            let title = Style::new(size, 800).line(size * 1.55);
            let number = number.map(|n| {
                let size = at.vw(18., 2., 24.);
                Text::shape(
                    fonts,
                    &n.to_string(),
                    Style::new(size, 700).line(size),
                    None,
                )
            });
            SongRow {
                title: Text::fit(fonts, &song.title, title, room, 2),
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
        let inner = [px(32.) + border, px(24.) + border];
        let mut primary = row(next, at.vw(22., 2.8, 36.), inner, None);
        let size = at.vw(18., 2.2, 28.);
        let mut rows: Vec<SongRow> = later
            .iter()
            .enumerate()
            .map(|(n, song)| row(song, size, [px(24.), px(16.)], Some(n + 1)))
            .collect();
        let content = |row: &SongRow| badge.max(row.title.height).max(row.requester.height);
        let title = Style::new(at.vw(20., 2.5, 30.), 800);
        let later = Text::fit(fonts, &labels.later, title, width, 1);
        let note = if rows.is_empty() {
            Some(labels.later_empty.clone())
        } else {
            (*more > 0).then(|| labels.remaining.replace("{count}", &more.to_string()))
        };
        let note = note.map(|text| {
            let style = Style::new(at.vw(16., 2., 22.), 700);
            Text::fit(fonts, &text, style, width - px(48.), 1)
        });
        let total = labels.total.replace("{count}", &songs.to_string());
        let total = Style::new(at.vw(18., 2.2, 26.), 800).fit(fonts, &total, width);
        let chip_height = total.height + px(12.);
        // The column: the next song and the list give way when it is too tall.
        let low = at.vh(70., 8., 90.);
        let mut heights: Vec<f32> = rows
            .iter()
            .map(|row| low.max(content(row) + 2. * row.pad))
            .collect();
        let mut minimums = vec![low; rows.len()];
        if let Some(note) = &note {
            let height = note.height + px(32.);
            heights.push(height);
            minimums.push(height);
        }
        let gaps = px(12.) * (heights.len() - 1) as f32;
        let fixed = head + px(12.) + px(12.) + later.height + chip_height + 4. * gap;
        let primary_low = at.vh(100., 12., 140.);
        let mut column = [
            primary_low.max(content(&primary) + 2. * primary.pad),
            heights.iter().sum::<f32>() + gaps,
        ];
        let space = at.height - 2. * edge - fixed;
        shrink(&mut column, &[primary_low, 0.], space);
        primary.top = edge + head + px(12.) + gap;
        primary.height = column[0];
        let later_top = primary.top + primary.height + gap + px(12.);
        let list = later_top + later.height + gap;
        shrink(&mut heights, &minimums, column[1] - gaps);
        // The page cuts through the last row; a television shows whole ones.
        let mut top = list;
        let whole = heights
            .iter()
            .take_while(|height| {
                let fits = top + **height <= list + column[1] + 0.5;
                top += **height + px(12.);
                fits
            })
            .count();
        let mut top = list;
        for (row, height) in rows.iter_mut().zip(&heights).take(whole) {
            (row.top, row.height) = (top, *height);
            top += height + px(12.);
        }
        let shown = rows.len();
        let note = note
            .filter(|_| whole > shown)
            .map(|text| (text, top + px(16.)));
        rows.truncate(whole);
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
            seconds: *seconds,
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
        let gap = at.px(20.);
        [start + first + gap, end - time - gap - who, end]
    }
    /// Badge, requester and duration; the title takes the rest.
    fn widths(at: Scale) -> [f32; 3] {
        [
            at.vw(38., 4., 48.),
            at.vw(100., 15., 180.),
            at.vw(70., 10., 100.),
        ]
    }
    /// The next song's own surface.
    pub fn feature(&self) -> [f32; 4] {
        let width = self.at.width - 2. * self.left;
        [self.left, self.primary.top, width, self.primary.height]
    }
    pub fn badge_x(&self, row: &SongRow) -> f32 {
        self.left + row.inset
    }
    /// What a new second changes: the ring and the widest number in it.
    pub fn band(&self, fonts: &mut Fonts, frame: (u32, u32)) -> Rect {
        let inset = self.at.px(6.);
        let [x, y, size, _] = self.circle;
        let widest = (1..=self.seconds)
            .map(|n| self.count(fonts, n).width)
            .fold(size - 2. * inset, f32::max);
        let left = x + (size - widest) / 2.;
        Rect::around([left, y + inset, widest, size - 2. * inset], frame)
    }
    fn count(&self, fonts: &mut Fonts, seconds: u32) -> Text {
        let style = Style::new(self.at.vw(20., 2.5, 32.), 800);
        let text = self.countdown.replace("{n}", &seconds.to_string());
        Text::shape(fonts, &text, style.line(style.size), None)
    }
    /// Heading and countdown: all that lies in `band`.
    pub fn draw_head(&self, fonts: &mut Fonts, canvas: &mut Canvas, seconds: u32) {
        let (at, palette) = (self.at, self.palette);
        let [x, y, size, _] = self.circle;
        let top = y + (size - self.heading.height) / 2.;
        self.heading
            .draw(fonts, canvas, [self.left, top, 0.], 0., palette.ink);
        let circle = snap(self.circle);
        canvas.shadow(circle, size / 2., palette.count_shadow.scaled(at.s));
        canvas.rounded(circle, size / 2., palette.count);
        let inset = at.px(6.);
        let ring = [x + inset, y + inset, size - 2. * inset];
        let whole = "M22 3A19 19 0 1 1 22 41A19 19 0 1 1 22 3Z";
        canvas.path(whole, 44., ring, Some(3.2), palette.count_track);
        let share = seconds as f32 / self.total_seconds.max(seconds).max(1) as f32;
        if share >= 0.999 {
            canvas.path(whole, 44., ring, Some(3.2), palette.count_progress);
        } else if share > 0. {
            let angle = share * std::f32::consts::TAU;
            let (end_x, end_y) = (22. + 19. * angle.sin(), 22. - 19. * angle.cos());
            let arc = format!(
                "M22 3A19 19 0 {} 1 {end_x:.3} {end_y:.3}",
                u8::from(share > 0.5)
            );
            canvas.path(&arc, 44., ring, Some(3.2), palette.count_progress);
        }
        let text = self.count(fonts, seconds);
        let top = y + (size - text.height) / 2.;
        text.draw(fonts, canvas, [x, top, size], 0.5, palette.accent_text);
    }
    fn draw(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        let (at, palette) = (self.at, self.palette);
        self.draw_head(fonts, canvas, self.seconds);
        let width = at.width - 2. * self.left;
        let feature = snap(self.feature());
        let r = at.px(24.);
        for shadow in palette.feature_shadows {
            canvas.shadow(feature, r, shadow.scaled(at.s));
        }
        canvas.rounded_gradient(feature, r, palette.feature);
        canvas.border(feature, r, at.hairline(), palette.feature_border);
        self.draw_row(fonts, canvas, &self.primary);
        let later = [self.left, self.later_top, 0.];
        self.later
            .draw(fonts, canvas, later, 0., palette.accent_text);
        for (n, row) in self.rows.iter().enumerate() {
            if n > 0 {
                let line = snap([self.left, row.top - at.px(1.), width, at.px(1.)]);
                canvas.rounded(line, 0., palette.line);
            }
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
        let size = at.vw(34., 3.5, 44.);
        // A row that gave way keeps room for its badge; the title overflows.
        let middle = row.top + row.pad + size.max(row.height - 2. * row.pad) / 2.;
        let x = self.badge_x(row);
        let badge = snap([x, middle - size / 2., size, size]);
        let r = badge[2] / 2.;
        canvas.shadow(badge, r, palette.badge_shadow.scaled(at.s));
        let (ink, border, halo) = match row.cache {
            Cache::Pending => (palette.muted, palette.badge_border, None),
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
            Card::Paused => None,
            Card::Next { next: Some(_), .. } => Some(Self::UpNext(theme)),
            _ => Some(Self::Stage),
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
