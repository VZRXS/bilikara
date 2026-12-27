// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The three themes of the Audience page, as its style sheets compute them.
//! `tests/cast_stage_browser.test.mjs` compares the page with
//! `tests/fixtures/cast_stage.json`, and a unit test compares this file.

use super::paint::{Color, Shadow};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Theme {
    #[default]
    Light,
    Dark,
    Blue,
}
impl Theme {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "blue" => Some(Self::Blue),
            _ => None,
        }
    }
    pub(super) fn palette(self) -> &'static Palette {
        match self {
            Self::Light => &LIGHT,
            Self::Dark => &DARK,
            Self::Blue => &BLUE,
        }
    }
}

/// Every color is a shared token's value in one theme; `static/accent-palette
/// .css`, `ui-surfaces.css` and `styles.css` own them. The fixture names the
/// token of each, or none where the page's own rule spells the light value out.
pub(super) struct Palette {
    /// `--ink`, `--muted`, `--accent` and `--accent-text`.
    pub ink: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_text: Color,
    /// `--line`: dividers and the border of a floating surface.
    pub line: Color,
    /// `--modal-card-bg`: the shared floating surface of the operation cards.
    pub surface: Color,
    /// `--fullscreen-toast-bg`, `-border`, `-label-bg` and `-label-color`.
    pub toast: Color,
    pub toast_border: Color,
    pub toast_label: Color,
    pub toast_label_ink: Color,
    /// `--delay-overlay-bg`: a glow in the corner over a diagonal gradient.
    pub glow: (Color, f32),
    pub backdrop: &'static [([u8; 3], f32)],
    /// `--delay-countdown-bg` and `--countdown-track`, `-progress`.
    pub count: Color,
    pub count_track: Color,
    pub count_progress: Color,
    /// `--dark-feature-row-bg`, `-border-color` and `-shadow`.
    pub feature: [Color; 2],
    pub feature_border: Color,
    pub feature_shadows: &'static [Shadow],
    /// `--dark-muted-chip-bg`.
    pub chip: Color,
    pub chip_ink: Color,
    /// `--delay-list-row-bg` and `-border`.
    pub row: Color,
    pub row_border: Color,
    /// `--queue-order-bg`, `-border` and `-shadow`.
    pub badge: Color,
    pub badge_border: Color,
    pub badge_shadow: Shadow,
    /// `--green`, `--queue-ready-border-color` and `--queue-ready-shadow`.
    pub ready: Color,
    pub ready_border: Color,
    pub ready_halo: Color,
    /// `--red` and `--danger-btn-bg`.
    pub failed: Color,
    pub failed_halo: Color,
}

const fn shadow(offset: f32, blur: f32, color: Color) -> Shadow {
    Shadow {
        offset,
        blur,
        color,
    }
}
/// The request toast's shadow and upper highlight are the same everywhere.
pub(super) const TOAST_SHADOW: Shadow = shadow(14., 30., Color([0, 0, 0], 0.2));
pub(super) const TOAST_HIGHLIGHT: Color = Color([255, 255, 255], 0.56);
/// The empty and cache screens spell these out for every theme.
pub(super) const STAGE: [[u8; 3]; 2] = [[37, 32, 29], [5, 5, 5]];
pub(super) const STAGE_INK: Color = Color([255, 255, 255], 0.68);
pub(super) const STATUS_INK: Color = Color([255, 255, 255], 0.86);
pub(super) const TRACK: Color = Color([255, 255, 255], 0.18);
/// So does the line that says a video could not be shown.
pub(super) const ALERT: Color = Color([91, 24, 13], 0.86);
pub(super) const ALERT_BORDER: Color = Color([255, 175, 154], 0.34);
pub(super) const ALERT_INK: Color = Color([255, 244, 239], 1.);

const LIGHT: Palette = Palette {
    ink: Color([29, 26, 24], 1.),
    muted: Color([109, 98, 88], 1.),
    accent: Color([208, 90, 63], 1.),
    accent_text: Color([163, 54, 33], 1.),
    line: Color([87, 63, 43], 0.12),
    surface: Color([255, 250, 244], 0.9),
    toast: Color([255, 239, 222], 0.82),
    toast_border: Color([208, 90, 63], 0.2),
    toast_label: Color([208, 90, 63], 0.16),
    toast_label_ink: Color([163, 54, 33], 1.),
    glow: (Color([255, 255, 255], 0.55), 0.5),
    backdrop: &[
        ([248, 239, 226], 0.),
        ([243, 232, 215], 0.46),
        ([234, 218, 199], 1.),
    ],
    count: Color([255, 255, 255], 0.6),
    count_track: Color([208, 90, 63], 0.15),
    count_progress: Color([208, 90, 63], 0.82),
    feature: [Color([255, 255, 255], 0.7), Color([255, 255, 255], 0.4)],
    feature_border: Color([255, 255, 255], 0.8),
    feature_shadows: &[shadow(10., 30., Color([88, 56, 30], 0.1))],
    chip: Color([255, 255, 255], 0.6),
    chip_ink: Color([29, 26, 24], 1.),
    row: Color([255, 255, 255], 0.45),
    row_border: Color([255, 255, 255], 0.6),
    badge: Color([255, 255, 255], 0.96),
    badge_border: Color([109, 98, 88], 0.18),
    badge_shadow: shadow(8., 18., Color([88, 56, 30], 0.05)),
    ready: Color([43, 123, 96], 1.),
    ready_border: Color([43, 123, 96], 0.4),
    ready_halo: Color([43, 123, 96], 0.07),
    failed: Color([177, 69, 69], 1.),
    failed_halo: Color([177, 69, 69], 0.08),
};
const DARK: Palette = Palette {
    ink: Color([246, 241, 235], 1.),
    muted: Color([181, 168, 158], 1.),
    accent: Color([224, 108, 83], 1.),
    accent_text: Color([229, 120, 96], 1.),
    line: Color([246, 241, 235], 0.15),
    surface: Color([30, 26, 23], 0.9),
    toast: Color([30, 26, 23], 0.88),
    toast_border: Color([224, 108, 83], 0.22),
    toast_label: Color([224, 108, 83], 0.18),
    toast_label_ink: Color([224, 108, 83], 1.),
    glow: (Color([0, 0, 0], 0.55), 0.5),
    backdrop: &[([28, 24, 21], 0.), ([19, 17, 15], 1.)],
    count: Color([48, 41, 37], 0.6),
    count_track: Color([224, 108, 83], 0.15),
    count_progress: Color([224, 108, 83], 0.82),
    feature: [Color([48, 41, 37], 0.78), Color([30, 26, 23], 0.62)],
    feature_border: Color([246, 241, 235], 0.14),
    feature_shadows: &[shadow(10., 30., Color([0, 0, 0], 0.22))],
    chip: Color([48, 41, 37], 0.72),
    chip_ink: Color([181, 168, 158], 1.),
    row: Color([48, 41, 37], 0.45),
    row_border: Color([246, 241, 235], 0.15),
    badge: Color([30, 26, 23], 0.96),
    badge_border: Color([246, 241, 235], 0.15),
    badge_shadow: shadow(8., 18., Color([0, 0, 0], 0.22)),
    ready: Color([95, 202, 157], 1.),
    ready_border: Color([45, 212, 191], 0.36),
    ready_halo: Color([45, 212, 191], 0.1),
    failed: Color([177, 69, 69], 1.),
    failed_halo: Color([243, 142, 145], 0.1),
};
const BLUE: Palette = Palette {
    ink: Color([240, 244, 248], 1.),
    muted: Color([139, 155, 180], 1.),
    accent: Color([0, 210, 255], 1.),
    accent_text: Color([111, 220, 255], 1.),
    line: Color([255, 255, 255], 0.1),
    surface: Color([17, 25, 40], 0.9),
    toast: Color([17, 25, 40], 0.88),
    toast_border: Color([0, 210, 255], 0.24),
    toast_label: Color([0, 210, 255], 0.18),
    toast_label_ink: Color([0, 210, 255], 1.),
    glow: (Color([0, 210, 255], 0.2), 0.48),
    backdrop: &[([11, 17, 32], 0.), ([5, 8, 16], 1.)],
    count: Color([15, 30, 50], 0.62),
    count_track: Color([0, 210, 255], 0.15),
    count_progress: Color([0, 210, 255], 0.82),
    feature: [Color([15, 30, 50], 0.86), Color([8, 18, 32], 0.68)],
    feature_border: Color([125, 211, 252], 0.18),
    feature_shadows: &[
        shadow(0., 22., Color([56, 189, 248], 0.1)),
        shadow(10., 34., Color([2, 8, 23], 0.36)),
    ],
    chip: Color([15, 30, 50], 0.76),
    chip_ink: Color([139, 155, 180], 1.),
    row: Color([15, 30, 50], 0.48),
    row_border: Color([148, 202, 233], 0.16),
    badge: Color([8, 18, 32], 0.96),
    badge_border: Color([148, 202, 233], 0.18),
    badge_shadow: shadow(8., 18., Color([2, 8, 23], 0.28)),
    ready: Color([0, 255, 163], 1.),
    ready_border: Color([52, 211, 153], 0.42),
    ready_halo: Color([52, 211, 153], 0.1),
    failed: Color([255, 51, 102], 1.),
    failed_halo: Color([251, 113, 133], 0.1),
};
