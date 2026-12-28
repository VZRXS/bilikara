// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One picture of the overlay as drawing instructions, for a painter on the
//! GPU. Layout, theme, motion and shaping are the ones of the pixel renderer:
//! its drawing calls are written down instead of carried out. [`Software`]
//! carries them out after all, with the same pixels as the pixel renderer.
#[cfg(feature = "cast-skia")]
use super::layers::apart;
use super::layers::{Layer, Layers, Rect};
use super::motion::{Pose, Sprite};
use super::paint::{Canvas, Color, Fonts, Shadow};
use super::screen::{Count, Course};
use super::stage::{self, Backdrop, Piece, Scale};
use super::{
    BASE, BASE_CARD, CARDS, COUNT, Card, Content, Frame, Reader, SCREEN, SLOTS, TOAST, UpNext,
    View, ViewState, motion, notice_piece, rise, standing,
};
use crate::cast_compositor::{Overlay, wire::Patch};
pub(super) use crate::experimental_libav::live_audio::composite::Panel;
use crate::native_host::AssetSource;
use cosmic_text::CacheKey;
use std::sync::{Arc, Mutex};

/// A call of `Canvas`, in frame coordinates.
#[derive(Clone, Debug)]
pub(super) enum Op {
    /// Opaque RGBA of the whole frame.
    Picture((u32, u32), Arc<[u8]>),
    Rounded([f32; 4], f32, Color),
    Gradient([f32; 4], f32, [Color; 2]),
    Border([f32; 4], f32, f32, Color),
    InsetTop([f32; 4], f32, f32, Color),
    Shadow([f32; 4], f32, Shadow),
    Path(Box<str>, f32, [f32; 3], Option<f32>, Color),
    Glyph(CacheKey, [i32; 2], Color),
}
impl Op {
    fn replay(&self, fonts: &mut Fonts, canvas: &mut Canvas) {
        match self {
            Self::Picture((width, _), rgba) => {
                let (row, stride) = (canvas.stride as usize * 4, *width as usize * 4);
                let left = canvas.left as usize * 4;
                for (n, line) in canvas.rgba.chunks_exact_mut(row).enumerate() {
                    let at = (canvas.top as usize + n) * stride + left;
                    line.copy_from_slice(&rgba[at..at + row]);
                }
            }
            Self::Rounded(rect, r, color) => canvas.rounded(*rect, *r, *color),
            Self::Gradient(rect, r, colors) => canvas.rounded_gradient(*rect, *r, *colors),
            Self::Border(rect, r, width, color) => canvas.border(*rect, *r, *width, *color),
            Self::InsetTop(rect, r, offset, color) => canvas.inset_top(*rect, *r, *offset, *color),
            Self::Shadow(rect, r, shadow) => canvas.shadow(*rect, *r, *shadow),
            Self::Path(data, view, at, stroke, color) => {
                canvas.path(data, *view, *at, *stroke, *color)
            }
            Self::Glyph(key, at, color) => canvas.glyph(fonts, *key, *at, *color),
        }
    }
}
fn record(size: (u32, u32), draw: impl FnOnce(&mut Canvas)) -> Arc<[Op]> {
    let mut canvas = Canvas::window(Rect::default(), size);
    canvas.record = Some(Vec::new());
    draw(&mut canvas);
    canvas.record.unwrap_or_default().into()
}
fn replay(ops: &[Op], fonts: &mut Fonts, rect: Rect, size: (u32, u32)) -> Vec<u8> {
    let mut canvas = Canvas::window(rect, size);
    for op in ops {
        op.replay(fonts, &mut canvas);
    }
    canvas.rgba
}

/// What the pixel renderer makes of pictures, glyphs and paths, and where it
/// goes.
#[cfg(feature = "cast-skia")]
pub(super) fn pixels(ops: &[Op], fonts: &mut Fonts, size: (u32, u32)) -> (Rect, Vec<u8>) {
    let (mut from, mut to) = ([i32::MAX; 2], [0; 2]);
    for op in ops {
        let (corner, extent) = match op {
            Op::Glyph(key, [x, y], _) => {
                fonts.lent.prepare(&mut fonts.cache, *key);
                let image = fonts.cache.get_image(&mut fonts.system, *key);
                let Some(place) = image.as_ref().map(|image| image.placement) else {
                    continue;
                };
                let extent = [place.width as i32, place.height as i32];
                ([x + place.left, y - place.top], extent)
            }
            // The outlines stay inside their box, their strokes nearly.
            Op::Path(_, view, [x, y, side], stroke, _) => {
                let out = stroke.unwrap_or_default() * side / view;
                let from = [x, y].map(|at| (at - out).floor() as i32);
                let to = [x, y].map(|at| (at + side + out).ceil() as i32);
                (from, [to[0] - from[0], to[1] - from[1]])
            }
            _ => ([0, 0], [size.0 as i32, size.1 as i32]),
        };
        for n in 0..2 {
            from[n] = from[n].min(corner[n].max(0));
            to[n] = to[n].max(corner[n] + extent[n]);
        }
    }
    let to = [to[0].min(size.0 as i32), to[1].min(size.1 as i32)];
    if from[0] >= to[0] || from[1] >= to[1] {
        return Default::default();
    }
    let rect = Rect {
        x: from[0] as u32,
        y: from[1] as u32,
        width: (to[0] - from[0]) as u32,
        height: (to[1] - from[1]) as u32,
    };
    (rect, replay(ops, fonts, rect, size))
}

/// A layer at rest and how far it has moved and faded.
#[derive(Clone)]
pub(super) struct Placed {
    key: Content,
    pub ops: Arc<[Op]>,
    pub rect: Rect,
    panel: Option<Panel>,
    pub pose: Pose,
}
impl Placed {
    /// The blurred panel where it is now.
    pub fn panel(&self, size: (u32, u32)) -> Option<Panel> {
        self.panel.and_then(|panel| self.pose.panel(panel, size))
    }
}

/// The up-next screen. Unlike the layers it moves by the time of the picture
/// a painter draws, which may be far ahead of the pictures already returned:
/// ask `at` for each one.
pub(super) struct Screen {
    /// The whole frame, opaque.
    pub backdrop: Arc<[Op]>,
    /// Everything but the ring's progress and the number.
    pub card: Arc<[Op]>,
    pub card_rect: Rect,
    /// Where the progress and the number lie.
    pub area: Rect,
    /// The number by the seconds left.
    numbers: Vec<Arc<[Op]>>,
    size: (u32, u32),
    piece: Arc<stage::UpNext>,
    course: Course,
    frame_us: u32,
    animated: bool,
}
/// How the screen looks in one picture: its backdrop, over it the card, the
/// progress and the number, these three `rise` pixels lower, and all of it
/// together at `level`. At 1 nothing below it can be seen.
pub(super) struct Moment {
    pub level: f32,
    pub rise: u32,
    /// What is left of the ring, as one stroke.
    pub progress: Arc<[Op]>,
    pub number: Arc<[Op]>,
    count: Count,
}
#[cfg(feature = "cast-skia")]
impl Moment {
    /// Of 255, as the pixel renderer rounds it.
    pub fn opacity(&self) -> u32 {
        (self.level * 255.).round() as u32
    }
}
impl Screen {
    fn of(up_next: &UpNext, fonts: &mut Fonts, view: &View, animated: bool, frame_us: u32) -> Self {
        let size = (view.width, view.height);
        let piece = &up_next.piece;
        let backdrop = Backdrop::UpNext(up_next.content.2);
        Self {
            backdrop: record(size, |canvas| backdrop.draw(canvas)),
            card: record(size, |canvas| piece.draw(fonts, canvas)),
            card_rect: Rect::around(piece.area, size),
            area: piece.band(fonts, size),
            numbers: (piece.numbers())
                .map(|n| record(size, |canvas| piece.draw_number(fonts, canvas, n)))
                .collect(),
            size,
            piece: piece.clone(),
            course: up_next.origin,
            frame_us,
            animated,
        }
    }
    /// `pts_us` counts from the start of the segment. The first picture is one
    /// step into the screen's course, like the first one the companion draws.
    pub fn at(&self, pts_us: i64) -> Moment {
        let mut course = self.course;
        let time = u32::try_from(pts_us.max(0)).unwrap_or(u32::MAX);
        course.advance(time.saturating_add(self.frame_us), self.animated);
        let (level, count) = (course.presence.level(), course.clock.now());
        let last = self.numbers.len() - 1;
        Moment {
            level,
            rise: rise(level, self.size),
            progress: record(self.size, |canvas| {
                self.piece.draw_progress(canvas, count.share)
            }),
            number: self.numbers[last.min(count.seconds as usize)].clone(),
            count,
        }
    }
}

/// Complete: a painter that missed the ones before it loses nothing.
pub struct Scene {
    pub(super) size: (u32, u32),
    /// Bottom to top, by slot. Those of the up-next screen are empty: it
    /// stands above `TOAST` and below `CARDS`.
    pub(super) layers: Vec<Option<Placed>>,
    pub(super) screen: Option<Arc<Screen>>,
    /// Loaded with the first layer; never unloaded.
    pub(super) fonts: Option<&'static Mutex<Fonts>>,
}
impl Scene {
    fn empty(size: (u32, u32)) -> Self {
        Self {
            size,
            layers: (0..SLOTS).map(|_| None).collect(),
            screen: None,
            fonts: None,
        }
    }
    /// Like `layers_of`, without a pixel.
    fn of(
        frame: &Frame,
        assets: &AssetSource,
        shown: Option<&Self>,
        notices: &motion::Notices,
        screen: Option<Arc<Screen>>,
        size: (u32, u32),
    ) -> Result<Self, String> {
        let mut scene = Self::empty(size);
        let base = (frame.card.as_ref()).filter(|card| !matches!(card, Card::Next { .. }));
        let empty = notices.toast.is_none() && notices.cards.is_empty();
        if base.is_none() && screen.is_none() && empty {
            return Ok(scene);
        }
        scene.screen = screen;
        scene.fonts = Some(super::fonts(assets)?);
        let mut fonts = super::spoken(assets, frame.look.language)?;
        let fonts = &mut *fonts;
        let at = Scale::of(size);
        let known = |slot: usize, key: &Content| {
            let old = shown?.layers[slot].as_ref()?;
            (old.key == *key).then(|| old.clone())
        };
        let write = |fonts: &mut Fonts, key: Content, piece: &Piece| Placed {
            key,
            ops: record(size, |canvas| piece.draw(fonts, canvas)),
            rect: Rect::around(piece.area(), size),
            panel: piece.panel(),
            pose: Pose::REST,
        };
        if let Some(card) = base {
            let look = &frame.look;
            if let Some(backdrop) = Backdrop::of(card, look.theme) {
                let key = Content::Backdrop(backdrop);
                scene.layers[BASE] = Some(known(BASE, &key).unwrap_or_else(|| Placed {
                    key,
                    ops: record(size, |canvas| backdrop.draw(canvas)),
                    rect: Rect::frame(size),
                    panel: None,
                    pose: Pose::REST,
                }));
            }
            let key = Content::Card(Box::new((card.clone(), look.labels.clone(), look.theme)));
            scene.layers[BASE_CARD] = Some(known(BASE_CARD, &key).unwrap_or_else(|| {
                let piece = Piece::of(fonts, card, &look.labels, look.theme, at);
                write(fonts, key, &piece)
            }));
        }
        let mut place = |slot: usize, actor: &motion::Actor| {
            let pose = actor.pose(at.px(1.), at.slot())?;
            let key = Content::Notice(actor.notice.clone(), actor.ink());
            // A card that moves up a place takes its drawing with it.
            let old = (TOAST..SLOTS).find_map(|slot| known(slot, &key));
            let placed = old.unwrap_or_else(|| {
                let piece = notice_piece(fonts, &actor.notice, actor.ink(), at);
                write(fonts, key, &piece)
            });
            scene.layers[slot] = Some(Placed { pose, ..placed });
            Some(())
        };
        if let Some(toast) = &notices.toast {
            place(TOAST, toast);
        }
        let mut slot = CARDS;
        for card in &notices.cards {
            if slot < SLOTS && place(slot, card).is_some() {
                slot += 1;
            }
        }
        Ok(scene)
    }
}

/// For the painter on the GPU.
#[cfg(feature = "cast-skia")]
impl Scene {
    /// The up-next screen in the picture at `pts_us`.
    pub(super) fn moment(&self, pts_us: i64) -> Option<(&Screen, Moment)> {
        self.screen.as_deref().map(|s| (s, s.at(pts_us)))
    }
    /// Nothing shows through the up-next screen once it stands.
    pub(super) fn covered(&self, slot: usize, screen: &Option<(&Screen, Moment)>) -> bool {
        slot < SCREEN && (screen.as_ref()).is_some_and(|(_, moment)| moment.opacity() == 255)
    }
    /// Like `Layers::panels`: the blurred ones in the picture at `pts_us`.
    pub(super) fn panels(&self, pts_us: i64) -> Vec<Panel> {
        let screen = self.moment(pts_us);
        let seen = self.layers.iter().enumerate().filter_map(|(slot, placed)| {
            let placed = placed.as_ref().filter(|_| !self.covered(slot, &screen))?;
            placed.panel(self.size)
        });
        apart(seen)
    }
    pub(super) fn visible(&self, pts_us: i64) -> bool {
        let screen = || (self.moment(pts_us)).is_some_and(|(_, moment)| moment.opacity() > 0);
        self.layers.iter().any(Option::is_some) || screen()
    }

    /// Nothing but `ops`, at rest.
    #[cfg(test)]
    pub(super) fn drawing(
        size: (u32, u32),
        fonts: Option<&'static Mutex<Fonts>>,
        ops: Vec<Op>,
    ) -> Self {
        let mut scene = Self::empty(size);
        scene.fonts = fonts;
        scene.layers[BASE] = (!ops.is_empty()).then(|| Placed {
            key: Content::Fading,
            ops: ops.into(),
            rect: Rect::frame(size),
            panel: None,
            pose: Pose::REST,
        });
        scene
    }

    /// Both kinds of notice in one picture, to prepare a painter and for
    /// tests without a Host.
    pub(super) fn sample(size: (u32, u32), fonts: &'static Mutex<Fonts>) -> Self {
        let mut scene = Self::empty(size);
        scene.fonts = Some(fonts);
        let mut fonts = fonts.lock().unwrap_or_else(|e| e.into_inner());
        let (at, theme) = (Scale::of(size), super::Theme::Dark);
        let notices = [
            super::Notice::Toast(["点歌".into(), "晴天 — 周杰伦 0123456789%".into()], theme),
            super::Notice::Feedback(
                Some(super::Icon::Volume),
                ["音量".into(), "80%".into()],
                theme,
            ),
        ];
        for (slot, notice) in [TOAST, CARDS].into_iter().zip(notices) {
            let piece = notice_piece(&mut fonts, &notice, 255, at);
            scene.layers[slot] = Some(Placed {
                key: Content::Notice(notice, 255),
                ops: record(size, |canvas| piece.draw(&mut fonts, canvas)),
                rect: Rect::around(piece.area(), size),
                panel: piece.panel(),
                pose: Pose::REST,
            });
        }
        scene
    }
}

impl View {
    /// `update` for a stream that takes scenes. True when it changed.
    pub(super) fn advance(&self, state: &mut ViewState) -> Result<bool, String> {
        let frame = self.frame();
        let same = state.shown.as_ref() == Some(&frame) && state.begun.is_none();
        let still = same && !state.notices.moving();
        if still && state.screen.is_none() {
            return Ok(false);
        }
        let animated = self.animated && frame.look.motion;
        let us = state.frame_us;
        let step = animated.then_some(us);
        state.notices.direct(&frame.model, frame.look.theme, step);
        let moved = self.direct_screen(state, &frame, Reader::Scene(us), animated)?;
        // The screen goes on by itself, whatever the painter's time is.
        if still && !moved {
            return Ok(false);
        }
        let shown = state.scene.as_deref();
        let screen = match &state.screen {
            Some(_) if !moved => shown.and_then(|scene| scene.screen.clone()),
            Some(up_next) => {
                let mut fonts = super::spoken(&self.assets, frame.look.language)?;
                let screen = Screen::of(up_next, &mut fonts, self, animated, us);
                Some(Arc::new(screen))
            }
            None => None,
        };
        let size = (self.width, self.height);
        let scene = Scene::of(&frame, &self.assets, shown, &state.notices, screen, size)?;
        state.scene = Some(Arc::new(scene));
        state.shown = Some(frame);
        state.generation += 1;
        Ok(true)
    }
}

/// Carries scenes out on the CPU. The first patch holds all there is to see,
/// later ones what changed since.
pub(super) struct Software {
    layers: Layers<(usize, Pose)>,
    sprites: Vec<Option<(Arc<[Op]>, Sprite)>>,
    screen: Option<Stood>,
    begun: bool,
}
/// The pixels of a `Screen`, and at which `Moment`.
struct Stood {
    screen: Arc<Screen>,
    parts: [Sprite; 3],
    at: (Count, f32),
    layers: [Option<Sprite>; 3],
}
impl Software {
    pub fn new(size: (u32, u32)) -> Self {
        Self {
            layers: Layers::new(size, SLOTS),
            sprites: (0..SLOTS).map(|_| None).collect(),
            screen: None,
            begun: false,
        }
    }
    /// `whole` brings the complete picture whenever anything changed.
    pub fn patch(&mut self, scene: &Scene, pts_us: i64, whole: bool) -> Option<Patch<'static>> {
        let mut damage = self.update(scene, pts_us);
        let begun = std::mem::replace(&mut self.begun, true);
        if begun && damage.is_empty() {
            return None;
        }
        let all = [Rect::frame(scene.size)];
        let mut visible = self.layers.visible();
        if whole {
            (damage, visible) = (all.to_vec(), all.to_vec());
        }
        let overlay = Overlay {
            rgba: &self.layers.rgba,
            damage: begun.then_some(&damage[..]),
            visible: &visible,
            countdown: None,
        };
        let Patch {
            rects,
            pixels,
            visible,
        } = Patch::new(&overlay, scene.size.0);
        Some(Patch {
            rects,
            pixels: pixels.into_owned().into(),
            visible,
        })
    }
    fn update(&mut self, scene: &Scene, pts_us: i64) -> Vec<Rect> {
        let Some(fonts) = scene.fonts else {
            self.screen = None;
            return self.layers.replace((0..SLOTS).map(|_| None).collect());
        };
        let mut fonts = fonts.lock().unwrap_or_else(|e| e.into_inner());
        let fonts = &mut *fonts;
        let mut next = Vec::with_capacity(SLOTS);
        for (slot, placed) in scene.layers.iter().enumerate() {
            next.push(placed.as_ref().map(|placed| {
                let key = (placed.ops.as_ptr() as usize, placed.pose);
                let same = |held: &&(Arc<[Op]>, Sprite)| Arc::ptr_eq(&held.0, &placed.ops);
                let held = self.sprites.iter().flatten().find(same).cloned();
                let (ops, sprite) = held.unwrap_or_else(|| {
                    let pixels = replay(&placed.ops, fonts, placed.rect, scene.size);
                    let (rect, pixels) = (placed.rect, Arc::new(pixels));
                    (placed.ops.clone(), Sprite { rect, pixels })
                });
                let layer = match self.layers.cached(slot, &key) {
                    Some(same) => same.clone(),
                    None => {
                        let Sprite { rect, pixels } = sprite.posed(placed.pose, scene.size);
                        let panel = placed.panel(scene.size);
                        Layer {
                            key,
                            rect,
                            pixels,
                            panel,
                        }
                    }
                };
                self.sprites[slot] = Some((ops, sprite));
                layer
            }));
        }
        for (held, placed) in self.sprites.iter_mut().zip(&scene.layers) {
            if placed.is_none() {
                *held = None;
            }
        }
        let standing = self.stand(scene, fonts, pts_us);
        for (slot, sprite) in next[SCREEN..=COUNT].iter_mut().zip(standing) {
            *slot = sprite.map(|Sprite { rect, pixels }| Layer {
                key: (0, Pose::REST),
                rect,
                pixels,
                panel: None,
            });
        }
        self.layers.replace(next)
    }
    fn stand(&mut self, scene: &Scene, fonts: &mut Fonts, pts_us: i64) -> [Option<Sprite>; 3] {
        let Some(screen) = &scene.screen else {
            self.screen = None;
            return Default::default();
        };
        let size = scene.size;
        let sprite = |fonts: &mut Fonts, lists: &[&Arc<[Op]>], rect: Rect| {
            let mut canvas = Canvas::window(rect, size);
            for op in lists.iter().flat_map(|ops| ops.iter()) {
                op.replay(fonts, &mut canvas);
            }
            let pixels = Arc::new(canvas.rgba);
            Sprite { rect, pixels }
        };
        let moment = screen.at(pts_us);
        let at = (moment.count, moment.level);
        let count = [&moment.progress, &moment.number];
        let held = (self.screen.take()).filter(|held| Arc::ptr_eq(&held.screen, screen));
        let stood = match held {
            Some(held) if held.at == at => held,
            Some(mut held) => {
                if held.at.0 != at.0 {
                    held.parts[2] = sprite(fonts, &count, screen.area);
                }
                let [backdrop, card, count] = &held.parts;
                held.layers = standing((moment.level, moment.rise), [backdrop, card, count], size);
                Stood { at, ..held }
            }
            None => {
                let parts = [
                    sprite(fonts, &[&screen.backdrop], Rect::frame(size)),
                    sprite(fonts, &[&screen.card], screen.card_rect),
                    sprite(fonts, &count, screen.area),
                ];
                let [backdrop, card, count] = &parts;
                Stood {
                    screen: screen.clone(),
                    layers: standing((moment.level, moment.rise), [backdrop, card, count], size),
                    parts,
                    at,
                }
            }
        };
        let layers = stood.layers.clone();
        self.screen = Some(stood);
        layers
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Cache, Feedback, Hub, Icon, Model, Song, Theme, Toast};
    use super::*;

    fn song(title: &str, cache: Cache) -> Song {
        Song {
            item: title.into(),
            title: title.into(),
            requester: "小明".into(),
            seconds: 261,
            cache,
        }
    }
    fn model(toast: Option<&str>, feedback: &[(Icon, &str)], theme: Theme) -> Model {
        let expires_at_ms = u64::MAX;
        Model {
            toast: toast.map(|title| Toast {
                key: title.into(),
                label: "点歌".into(),
                title: title.into(),
                expires_at_ms,
            }),
            feedback: feedback
                .iter()
                .map(|(kind, value)| Feedback {
                    key: value.to_string(),
                    kind: Some(*kind),
                    label: "音量".into(),
                    value: value.to_string(),
                    expires_at_ms,
                })
                .collect(),
            theme: Some(theme),
            ..Model::default()
        }
    }

    fn next(total_seconds: u32) -> Card {
        Card::Next {
            next: song("晴天 — 周杰伦", Cache::Ready),
            total_seconds,
            later: ["Lemon", "群青", "夜に駆ける", "平凡之路"]
                .map(|title| song(title, Cache::Pending))
                .to_vec(),
            songs: 8,
        }
    }
    /// The same Host, for the companion's pictures and for scenes.
    fn views(hub: &Arc<Hub>, size: (u32, u32)) -> [View; 2] {
        [(); 2].map(|()| {
            let now = Box::new(|| 1);
            View::with_clock(hub.clone(), Arc::new(|_| None), size.0, size.1, now).animated()
        })
    }
    /// The next picture the companion shows.
    fn picture(view: &View) -> Vec<u8> {
        let mut state = view.state.lock().unwrap();
        let us = state.frame_us;
        view.update(&mut state, Reader::Picture(us)).unwrap();
        state.layers.rgba.clone()
    }
    fn draw(texture: &mut [u8], patch: &Patch, width: u32) {
        let mut from = &patch.pixels[..];
        for rect in patch.rects.chunks_exact(4) {
            let [x, y, w, h] = [0, 1, 2, 3].map(|n| rect[n] as usize);
            for line in y..y + h {
                let at = (line * width as usize + x) * 4;
                let (part, rest) = from.split_at(w * 4);
                texture[at..at + w * 4].copy_from_slice(part);
                from = rest;
            }
        }
    }

    /// Every card, moving notices and the whole course of the up-next screen.
    #[test]
    fn a_recorded_scene_carried_out_has_the_pixels_of_the_layers() {
        let size = (640, 360);
        let hub = Arc::new(Hub::default());
        let [pixels, scenes] = views(&hub, size);
        let status = Card::Status {
            item: "s".into(),
            title: "夜に駆ける".into(),
            cache: Cache::Loading,
            detail: Some("总计：31.9 MB / 76.5 MB\n1080P：29.9 MB / 71.4 MB".into()),
            percent: Some(42),
        };
        let segments = [
            (None, None),
            (Some(next(4)), Some(5_000_000)),
            // The producer starts over in the middle, then the song plays.
            (Some(next(4)), Some(3_500_000)),
            (None, None),
            (Some(status.clone()), None),
            (Some(next(1)), Some(2_000_000)),
            (Some(status), None),
            (Some(Card::Empty { address: None }), None),
            (
                Some(Card::Empty {
                    address: Some("http://192.0.2.7:8080/remote".into()),
                }),
                None,
            ),
            (Some(Card::Broken), None),
        ];
        let (mut moving, mut fading, mut standing) = (0, 0, 0);
        for whole in [false, true] {
            let mut software = Software::new(size);
            let mut texture = vec![0; size.0 as usize * size.1 as usize * 4];
            for (n, (card, remaining)) in segments.iter().enumerate() {
                let theme = [Theme::Light, Theme::Dark, Theme::Blue][n / 3 % 3];
                for view in [&pixels, &scenes] {
                    view.begin_segment(card.clone(), *remaining);
                }
                let volume = [(Icon::Volume, "80%"), (Icon::Seek, "3:25")];
                let models = [
                    model(Some("晴天 0123"), &volume[..1], theme),
                    model(Some("晴天 0123"), &volume, theme),
                    model(None, &volume[1..], theme),
                    model(None, &[(Icon::Restart, "")], theme),
                    model(None, &[], theme),
                ];
                for (slot, model) in models.iter().flat_map(|m| [m; 7]).enumerate() {
                    hub.set(model.clone());
                    let expected = picture(&pixels);
                    let mut state = scenes.state.lock().unwrap();
                    scenes.advance(&mut state).unwrap();
                    let Some(scene) = &state.scene else { continue };
                    let pts = slot as i64 * i64::from(state.frame_us);
                    moving += usize::from(state.notices.moving());
                    if let Some(screen) = &scene.screen {
                        let level = screen.at(pts).level;
                        fading += usize::from(level > 0. && level < 1.);
                        standing += usize::from(level == 1.);
                    }
                    if let Some(patch) = software.patch(scene, pts, whole) {
                        draw(&mut texture, &patch, size.0);
                    }
                    assert!(texture == expected, "segment {n} {whole} {slot}");
                }
            }
        }
        assert!(moving > 100, "{moving}");
        assert!(fading > 80 && standing > 60, "{fading} {standing}");
    }

    /// One scene is enough for a whole countdown, however far ahead of the
    /// returned pictures it is drawn, and a changed one does not disturb it.
    #[test]
    fn a_painter_ahead_draws_the_countdown_of_its_own_time() {
        let size = (320, 180);
        let hub = Arc::new(Hub::default());
        let [pixels, scenes] = views(&hub, size);
        let card = |cache| {
            let mut card = next(2);
            if let Card::Next { next, .. } = &mut card {
                next.cache = cache;
            }
            Some(card)
        };
        for view in [&pixels, &scenes] {
            view.begin_segment(card(Cache::Loading), Some(3_000_000));
        }
        let mut software = Software::new(size);
        let mut texture = vec![0; size.0 as usize * size.1 as usize * 4];
        let mut state = scenes.state.lock().unwrap();
        assert!(scenes.advance(&mut state).unwrap());
        let us = i64::from(state.frame_us);
        for slot in 0..100 {
            if slot == 50 {
                // Two dozen pictures are drawn and wait to be returned.
                for _ in 1..slot - 24 {
                    assert!(!scenes.advance(&mut state).unwrap(), "nothing new");
                }
                for view in [&pixels, &scenes] {
                    view.set_card(card(Cache::Ready));
                }
                assert!(scenes.advance(&mut state).unwrap());
            }
            let expected = picture(&pixels);
            let scene = state.scene.as_ref().unwrap();
            if let Some(patch) = software.patch(scene, slot * us, false) {
                draw(&mut texture, &patch, size.0);
            }
            assert!(texture == expected, "picture {slot}");
        }
        // The song starts: the screen leaves, and then the scene is empty.
        drop(state);
        scenes.begin_segment(None, None);
        let mut state = scenes.state.lock().unwrap();
        assert!(scenes.advance(&mut state).unwrap());
        let screen = state.scene.as_ref().unwrap().screen.clone().unwrap();
        assert!(screen.at(0).level < 1. && screen.at(0).level > 0.9);
        assert_eq!(screen.at(500_000).level, 0.);
        let sent = (1..30).filter(|_| scenes.advance(&mut state).unwrap());
        assert_eq!(sent.count(), 1, "only to take it away");
        assert!(state.scene.as_ref().unwrap().screen.is_none());
    }

    #[test]
    fn translucent_surfaces_say_what_they_blur_wherever_they_are() {
        let view = View::new(Arc::default(), Arc::new(|_| None), 1920, 1080);
        let feedback = [(Icon::Volume, "80%")];
        view.hub().set(model(Some("晴天"), &feedback, Theme::Dark));
        let mut state = view.state.lock().unwrap();
        view.advance(&mut state).unwrap();
        let mut scene = Scene {
            layers: state.scene.as_ref().unwrap().layers.clone(),
            ..Scene::empty((1920, 1080))
        };
        let panels = |scene: &Scene| -> Vec<Panel> {
            (scene.layers.iter().flatten())
                .filter_map(|placed| placed.panel(scene.size))
                .collect()
        };
        // CSS pixels are half as large again at 1080p.
        let [toast, card] = panels(&scene)[..] else {
            panic!("two panels");
        };
        assert_eq!((toast.sigma, toast.saturation), (27., 1.12));
        assert_eq!((card.sigma, card.saturation), (18., 1.));
        assert_eq!((toast.corner, card.corner), (21., 27.));
        assert_eq!((toast.opacity, card.opacity), (1., 1.));
        scene.layers[TOAST].as_mut().unwrap().pose = Pose {
            offset: [0, -9],
            opacity: 51,
        };
        let moved = panels(&scene)[0];
        assert_eq!(moved.opacity, 0.2);
        assert_eq!(moved.bounds[1], toast.bounds[1] - 9.);
        assert!(moved.area[1] < toast.area[1] && moved.area[1].is_multiple_of(2));
    }

    #[test]
    fn the_companion_is_told_the_same_panels_at_every_step() {
        use crate::experimental_libav::live_audio::{OverlayRegions, OverlaySource};
        for (width, height) in [(1280, 720), (1920, 1080)] {
            let view = View::new(Arc::default(), Arc::new(|_| None), width, height).animated();
            let scenes = View::new(Arc::default(), Arc::new(|_| None), width, height).animated();
            let feedback = [(Icon::Volume, "80%"), (Icon::Pitch, "+1")];
            let mut rgba = vec![0; (width * height * 4) as usize];
            let (mut generation, mut most, mut faded) = (0, 0, false);
            let mut state = scenes.state.lock().unwrap();
            for step in 0..60 {
                let model = match step {
                    0..20 => model(Some("晴天"), &feedback, Theme::Dark),
                    20..40 => model(None, &feedback[1..], Theme::Dark),
                    _ => Model::default(),
                };
                view.hub().set(model.clone());
                scenes.hub().set(model);
                let mut regions = OverlayRegions::default();
                let known = generation;
                view.read(&mut generation, &mut rgba, width, height, &mut regions)
                    .unwrap();
                scenes.advance(&mut state).unwrap();
                if generation == known {
                    continue;
                }
                let told = &regions.panel[..regions.panels as usize];
                let scene = state.scene.as_ref().unwrap();
                let expected: Vec<Panel> = (scene.layers.iter().flatten())
                    .filter_map(|placed| placed.panel(scene.size))
                    .collect();
                assert_eq!(told, expected, "step {step}");
                most = most.max(told.len());
                faded |= told.iter().any(|panel| panel.opacity < 1.);
            }
            assert!(most == 3 && faded, "{most} panels");
            assert!(
                state
                    .scene
                    .as_ref()
                    .unwrap()
                    .layers
                    .iter()
                    .all(Option::is_none)
            );
        }
    }
}
