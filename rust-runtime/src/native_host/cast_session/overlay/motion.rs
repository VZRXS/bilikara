// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Entries, exits and moves of the notices, as the Audience page animates
//! them. Time is output time: one step per produced picture, never the wall
//! clock, so a burst of pictures cannot shorten a fade and equal input gives
//! equal output. Without a step everything is where it ends.

use super::{Model, Rect, layers::Layer, stage::Icon, theme::Theme};
use crate::experimental_libav::live_audio::composite::Panel;
use std::sync::Arc;

/// What a notice's pixels depend on. Expiry times are not part of it: an
/// extended notice keeps its picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Notice {
    Toast([String; 2], Theme),
    Feedback(Option<Icon>, [String; 2], Theme),
}
impl Notice {
    /// Duration in microseconds and the CSS offset it enters from.
    pub fn entry(&self) -> (u32, [f32; 2]) {
        match self {
            Self::Toast(..) => (500_000, [0., -6.]),
            Self::Feedback(..) => (120_000, [3., 0.]),
        }
    }
}
/// The second card takes the first one's place in this time.
const MOVE_US: u32 = 120_000;
/// And the words of a card change in this one.
const INK_US: u32 = 120_000;

/// The CSS `ease` curve, cubic-bezier(0.25, 0.1, 0.25, 1).
pub(super) fn ease(t: f32) -> f32 {
    let curve = |u: f32, a: f32, b: f32| {
        let v = 1. - u;
        3. * v * v * u * a + 3. * v * u * u * b + u * u * u
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..16 {
        let u = (low + high) / 2.;
        if curve(u, 0.25, 0.25) < t {
            low = u;
        } else {
            high = u;
        }
    }
    curve((low + high) / 2., 0.1, 1.)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Tween {
    from: f32,
    to: f32,
    at: u32,
    span: u32,
}
impl Tween {
    pub fn still(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            at: 0,
            span: 0,
        }
    }
    pub fn done(&self) -> bool {
        self.at >= self.span
    }
    pub fn value(&self) -> f32 {
        if self.done() {
            return self.to;
        }
        self.from + (self.to - self.from) * ease(self.at as f32 / self.span as f32)
    }
    /// Turning back takes only the part of `span` already covered.
    pub fn turn(&mut self, to: f32, span: u32) {
        if self.to != to {
            let from = self.value();
            let share = (to - from).abs().min(1.);
            *self = Self {
                from,
                to,
                at: 0,
                span: (span as f32 * share) as u32,
            };
        }
    }
    pub fn advance(&mut self, step: Option<u32>) {
        self.at = step.map_or(self.span, |step| {
            self.at.saturating_add(step).min(self.span)
        });
    }
}

/// Pixels at the notice's resting place, in the first slot.
#[derive(Clone)]
pub(super) struct Sprite {
    pub rect: Rect,
    pub pixels: Arc<Vec<u8>>,
}

/// How far a sprite is from its resting place right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pose {
    /// Whole pixels, so text keeps its shape while it moves.
    pub offset: [i32; 2],
    /// 1 to 255.
    pub opacity: u32,
}
impl Pose {
    #[cfg(any(test, feature = "cast-skia"))]
    pub const REST: Self = Self {
        offset: [0, 0],
        opacity: 255,
    };
    /// A panel at rest as it is now. None where it would leave the frame.
    pub fn panel(&self, panel: Panel, frame: (u32, u32)) -> Option<Panel> {
        let [x, y, w, h] = panel.bounds;
        let [dx, dy] = self.offset.map(|d| d as f32);
        let bounds = [x + dx, y + dy, w, h];
        let inside = bounds[0] >= 0.
            && bounds[1] >= 0.
            && bounds[0] + w <= frame.0 as f32
            && bounds[1] + h <= frame.1 as f32;
        let area = Rect::around(bounds, frame);
        (inside && !area.is_empty()).then_some(Panel {
            area: [area.x, area.y, area.width, area.height],
            bounds,
            opacity: self.opacity as f32 / 255.,
            ..panel
        })
    }
}
impl Sprite {
    pub fn posed(&self, pose: Pose, frame: (u32, u32)) -> Self {
        let Pose {
            offset: [x, y],
            opacity,
        } = pose;
        let from = self.rect;
        let rect = Rect::around(
            [
                from.x as f32 + x as f32,
                from.y as f32 + y as f32,
                from.width as f32,
                from.height as f32,
            ],
            frame,
        );
        if (opacity, x % 2, y % 2) == (255, 0, 0)
            && (rect.width, rect.height) == (from.width, from.height)
        {
            let pixels = self.pixels.clone();
            return Self { rect, pixels };
        }
        let mut pixels = vec![0; rect.area() as usize * 4];
        let (width, bytes) = (rect.width as usize * 4, from.width as usize * 4);
        for (row, line) in pixels.chunks_exact_mut(width.max(4)).enumerate() {
            let source = rect.y as i32 + row as i32 - y - from.y as i32;
            if source < 0 || source >= from.height as i32 {
                continue;
            }
            let source = &self.pixels[source as usize * bytes..][..bytes];
            for (column, pixel) in line.chunks_exact_mut(4).enumerate() {
                let at = rect.x as i32 + column as i32 - x - from.x as i32;
                if at >= 0 && at < from.width as i32 {
                    for (to, value) in pixel.iter_mut().zip(&source[at as usize * 4..]) {
                        *to = ((u32::from(*value) * opacity + 127) / 255) as u8;
                    }
                }
            }
        }
        let pixels = Arc::new(pixels);
        Self { rect, pixels }
    }
}

#[derive(Clone)]
pub(super) struct Actor {
    /// Notices of one category replace each other in place.
    category: String,
    pub notice: Notice,
    pub sprite: Option<Sprite>,
    /// Of the sprite, at its resting place.
    pub panel: Option<Panel>,
    leaving: bool,
    level: Tween,
    /// The icon and the words of a card that shows another operation now.
    ink: Tween,
    /// 0 in the first slot, 1 in the second.
    slot: Option<Tween>,
}
impl Actor {
    fn new(category: String, notice: Notice) -> Self {
        Self {
            category,
            notice,
            sprite: None,
            panel: None,
            leaving: false,
            level: Tween::still(0.),
            ink: Tween::still(1.),
            slot: None,
        }
    }
    fn show(&mut self, notice: Notice, step: Option<u32>) {
        if let (Notice::Feedback(Some(old), ..), Notice::Feedback(Some(new), ..)) =
            (&self.notice, &notice)
            && old != new
        {
            self.ink = Tween {
                from: 0.,
                to: 1.,
                at: 0,
                span: INK_US,
            };
            self.ink.advance(step);
        }
        if self.notice != notice {
            (self.notice, self.sprite, self.panel) = (notice, None, None);
        }
        self.leaving = false;
    }
    fn waiting(&self) -> bool {
        self.slot.is_none()
    }
    fn moving(&self) -> bool {
        let still = self.level.done() && self.ink.done();
        self.waiting() || !still || self.slot.is_some_and(|slot| !slot.done())
    }
    /// The strength of its icon and words, 255 at rest.
    pub fn ink(&self) -> u8 {
        (self.ink.value() * 255.).round() as u8
    }
    /// Where it is right now: `s` scales CSS pixels, `slot` is the distance
    /// between the two slots. None while there is nothing to see.
    pub fn pose(&self, s: f32, slot: f32) -> Option<Pose> {
        let (level, place) = (self.level.value(), self.slot?);
        let opacity = (level * 255.).round() as u32;
        let (_, [dx, dy]) = self.notice.entry();
        let x = ((1. - level) * dx * s).round() as i32;
        let y = ((1. - level) * dy * s + place.value() * slot).round() as i32;
        (opacity > 0).then_some(Pose {
            offset: [x, y],
            opacity,
        })
    }
    pub fn layer<K>(&self, key: K, s: f32, slot: f32, frame: (u32, u32)) -> Option<Layer<K>> {
        let (sprite, pose) = (self.sprite.as_ref()?, self.pose(s, slot)?);
        let Sprite { rect, pixels } = sprite.posed(pose, frame);
        let panel = self.panel.and_then(|panel| pose.panel(panel, frame));
        Some(Layer {
            key,
            rect,
            pixels,
            panel,
        })
    }
}

/// The notices on stage: at most one toast and two operation cards, plus a
/// card that waits for an old one to leave.
#[derive(Clone, Default)]
pub(super) struct Notices {
    pub toast: Option<Actor>,
    pub cards: Vec<Actor>,
}
impl Notices {
    pub fn moving(&self) -> bool {
        self.toast.iter().chain(&self.cards).any(Actor::moving)
    }
    /// Takes one step of output time, then follows `model`. `None` jumps to
    /// the end of every motion.
    pub fn direct(&mut self, model: &Model, theme: Theme, step: Option<u32>) {
        for actor in self.toast.iter_mut().chain(&mut self.cards) {
            actor.level.advance(step);
            if !actor.ink.done() {
                actor.ink.advance(step);
                actor.sprite = None;
            }
            if let Some(slot) = &mut actor.slot {
                slot.advance(step);
            }
        }
        match (&model.toast, &mut self.toast) {
            (Some(toast), actor) => {
                let text = [toast.label.clone(), toast.title.clone()];
                let notice = Notice::Toast(text, theme);
                actor
                    .get_or_insert_with(|| Actor::new(String::new(), notice.clone()))
                    .show(notice, step);
            }
            (None, Some(actor)) => actor.leaving = true,
            (None, None) => {}
        }
        for card in &mut self.cards {
            card.leaving = true;
        }
        for entry in &model.feedback {
            let text = [entry.label.clone(), entry.value.clone()];
            let notice = Notice::Feedback(entry.kind, text, theme);
            let category = match entry.kind {
                Some(kind) => kind.category().to_owned(),
                None => entry.label.clone(),
            };
            match self.cards.iter_mut().find(|c| c.category == category) {
                Some(card) => card.show(notice, step),
                None => self.cards.push(Actor::new(category, notice)),
            }
        }
        // A card that never entered has nothing to leave.
        self.cards.retain(|card| !(card.leaving && card.waiting()));
        for actor in self.toast.iter_mut().chain(&mut self.cards) {
            let (span, _) = actor.notice.entry();
            if actor.leaving {
                actor.level.turn(0., span);
            } else if !actor.waiting() {
                actor.level.turn(1., span);
            }
            if step.is_none() {
                actor.level.advance(None);
            }
        }
        let gone = |actor: &Actor| actor.leaving && actor.level.done();
        if self.toast.as_ref().is_some_and(gone) {
            self.toast = None;
        }
        self.cards.retain(|card| !gone(card));
        if let Some(toast) = self.toast.as_mut().filter(|toast| toast.waiting()) {
            toast.enter(0., step);
        }
        // The others keep their places until an old card has faded out.
        if self.cards.iter().any(|card| card.leaving) {
            return;
        }
        for (n, card) in self.cards.iter_mut().enumerate() {
            match &mut card.slot {
                Some(slot) => {
                    slot.turn(n as f32, MOVE_US);
                    if step.is_none() {
                        slot.advance(None);
                    }
                }
                None => card.enter(n as f32, step),
            }
        }
    }
}
impl Actor {
    /// The first picture already shows one step of the entry.
    fn enter(&mut self, slot: f32, step: Option<u32>) {
        self.slot = Some(Tween::still(slot));
        self.level.turn(1., self.notice.entry().0);
        self.level.advance(step);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Feedback, Toast};
    use super::*;

    const FRAME_US: u32 = 33_333;
    fn toast(title: &str) -> Option<Toast> {
        Some(Toast {
            title: title.into(),
            ..Toast::default()
        })
    }
    fn card(kind: Icon, value: &str) -> Feedback {
        Feedback {
            kind: Some(kind),
            value: value.into(),
            ..Feedback::default()
        }
    }
    fn model(feedback: &[Feedback]) -> Model {
        Model {
            feedback: feedback.to_vec(),
            ..Model::default()
        }
    }
    fn levels(notices: &Notices) -> Vec<(u8, f32)> {
        (notices.cards.iter())
            .map(|c| {
                let slot = c.slot.map_or(-1., |slot| slot.value());
                ((c.level.value() * 100.).round() as u8, slot)
            })
            .collect()
    }

    #[test]
    fn the_curve_is_the_css_ease() {
        // Chromium: the opacity of the page's own toast, paused on the way in.
        for (t, expected) in [(0., 0.), (0.2, 0.295), (0.4, 0.683), (0.8, 0.976), (1., 1.)] {
            assert!((ease(t) - expected).abs() < 0.002, "{t}: {}", ease(t));
        }
    }

    #[test]
    fn a_toast_fades_for_half_a_second_of_output_and_turns_back_from_where_it_is() {
        let mut notices = Notices::default();
        let shown = Model {
            toast: toast("A"),
            ..Model::default()
        };
        let level = |notices: &Notices| notices.toast.as_ref().map(|t| t.level.value());
        let mut frames = 0;
        notices.direct(&shown, Theme::Light, Some(FRAME_US));
        let first = level(&notices).unwrap();
        assert!(first > 0. && first < 0.1, "visible from the first picture");
        while notices.moving() {
            frames += 1;
            notices.direct(&shown, Theme::Light, Some(FRAME_US));
        }
        assert_eq!(frames, 15);
        assert_eq!(level(&notices), Some(1.));
        for _ in 0..5 {
            notices.direct(&Model::default(), Theme::Light, Some(FRAME_US));
        }
        let leaving = level(&notices).unwrap();
        assert!(leaving > 0.1 && leaving < 0.9, "{leaving}");
        // A new request takes the leaving toast's place without a blink.
        let again = Model {
            toast: toast("B"),
            ..Model::default()
        };
        notices.direct(&again, Theme::Light, Some(FRAME_US));
        let turned = level(&notices).unwrap();
        assert!(turned > 0., "still on stage");
        notices.direct(&again, Theme::Light, Some(FRAME_US));
        assert!(level(&notices).unwrap() > turned, "and coming back");
        notices.direct(&Model::default(), Theme::Light, None);
        assert!(notices.toast.is_none(), "no motion: gone at once");
    }

    #[test]
    fn cards_keep_their_slots_and_the_lower_one_moves_up_after_the_exit() {
        let (volume, pitch) = (card(Icon::Volume, "80%"), card(Icon::Pitch, "+1"));
        let mut notices = Notices::default();
        notices.direct(&model(&[volume.clone(), pitch.clone()]), Theme::Dark, None);
        assert_eq!(levels(&notices), [(100, 0.), (100, 1.)]);
        // The page lists the latest change last; the cards stay in place.
        let louder = card(Icon::Muted, "");
        notices.direct(&model(&[pitch.clone(), louder.clone()]), Theme::Dark, None);
        assert_eq!(levels(&notices), [(100, 0.), (100, 1.)]);
        assert!(matches!(
            &notices.cards[0].notice,
            Notice::Feedback(Some(Icon::Muted), ..)
        ));
        // A third category replaces the oldest one and waits for its exit.
        let seek = card(Icon::Seek, "1:00");
        let next = model(&[louder, seek]);
        for _ in 0..3 {
            notices.direct(&next, Theme::Dark, Some(FRAME_US));
            let now = levels(&notices);
            assert_eq!((now.len(), now[0].1, now[2]), (3, 0., (0, -1.)), "{now:?}");
        }
        while notices.moving() {
            notices.direct(&next, Theme::Dark, Some(FRAME_US));
        }
        assert_eq!(levels(&notices), [(100, 0.), (100, 1.)]);
        // The upper card expires: the lower one waits, then slides up.
        let rest = model(&next.feedback[1..]);
        let mut slots = Vec::new();
        notices.direct(&rest, Theme::Dark, Some(FRAME_US));
        while notices.moving() {
            slots.push(levels(&notices).last().unwrap().1);
            notices.direct(&rest, Theme::Dark, Some(FRAME_US));
        }
        assert_eq!(slots[..3], [1., 1., 1.], "{slots:?}");
        assert!(slots.iter().any(|slot| *slot > 0. && *slot < 1.));
        assert_eq!(levels(&notices), [(100, 0.)]);
    }

    #[test]
    fn a_card_that_shows_another_operation_fades_its_words_in() {
        let mut notices = Notices::default();
        let mut show = |kind, value, step| {
            notices.direct(&model(&[card(kind, value)]), Theme::Dark, step);
            (notices.cards[0].ink(), notices.moving())
        };
        let step = Some(FRAME_US);
        show(Icon::Volume, "80%", None);
        // Another value of the same operation is simply there.
        assert_eq!(show(Icon::Volume, "85%", step), (255, false));
        let fade: Vec<u8> = (0..4).map(|_| show(Icon::Muted, "", step).0).collect();
        assert!(fade[0] > 20 && fade[0] < 130, "{fade:?}");
        assert!(fade.is_sorted() && fade[3] == 255, "{fade:?}");
        assert_eq!(show(Icon::Muted, "", step), (255, false));
        // Changing back in the middle starts over; without motion it jumps.
        show(Icon::Volume, "85%", step);
        show(Icon::Volume, "85%", step);
        assert_eq!(show(Icon::Muted, "", step).0, fade[0]);
        assert_eq!(show(Icon::Volume, "85%", None), (255, false));
    }

    #[test]
    fn a_fading_picture_is_scaled_and_moved_by_whole_pixels() {
        let mut actor = Actor::new(
            String::new(),
            Notice::Toast(Default::default(), Theme::Blue),
        );
        let rect = Rect::around([10., 10., 4., 4.], (64, 64));
        actor.sprite = Some(Sprite {
            rect,
            pixels: Arc::new(vec![200; rect.area() as usize * 4]),
        });
        assert!(actor.layer((), 1., 0., (64, 64)).is_none(), "not on stage");
        actor.enter(0., None);
        let still = actor.layer((), 1., 0., (64, 64)).unwrap();
        assert_eq!(still.rect, rect);
        assert!(Arc::ptr_eq(
            &still.pixels,
            &actor.sprite.as_ref().unwrap().pixels
        ));
        // Half way it stands 3 CSS pixels higher at half its strength.
        actor.level = Tween {
            from: 0.5,
            to: 1.,
            at: 0,
            span: 1,
        };
        let layer = actor.layer((), 1., 0., (64, 64)).unwrap();
        assert_eq!((layer.rect.y, layer.rect.height), (6, 6));
        let row = |y: u32| layer.pixels[((y - 6) * layer.rect.width * 4) as usize];
        assert_eq!([row(6), row(7), row(10), row(11)], [0, 100, 100, 0]);
    }
}
