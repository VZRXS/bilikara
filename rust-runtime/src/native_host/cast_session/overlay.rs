// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Overlay of the composited cast: the Host page publishes the Audience
//! view-model (display-ready strings and expiry times); this module keeps the
//! latest one and rasterizes what is visible at production time into
//! premultiplied RGBA at the output size. Only content changes re-render.
//! A simulated mirror of the Audience window: its content, theme, layout and
//! notice motion, without the blurred video behind translucent surfaces,
//! which would need the picture. A continuous cast also draws full-frame
//! cards (next song, waiting, paused, failed) chosen by its producer, with
//! labels the Host localizes.
use crate::cast_compositor::{
    Countdown, Overlay, OverlayLevel, Session, Stream,
    frame::Copy as CopyKind,
    telemetry::{Sample, Stage},
};
use crate::experimental_libav::{
    ProbeError,
    live_audio::{OverlayRegions, OverlaySource},
};
use crate::native_host::{ApiError, AssetSource};
use crate::system_fonts::{self, Lent};
use cosmic_text::{FontSystem, SwashCache, fontdb};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

mod han;
mod layers;
mod motion;
mod paint;
#[cfg(any(test, feature = "cast-skia"))]
mod scene;
mod screen;
#[cfg(feature = "cast-skia")]
mod skia;
mod stage;
mod theme;
use han::Han;
use layers::{Layer, Layers, Rect};
use motion::{Notice, Notices, Sprite};
use paint::{Canvas, Fonts};
pub(super) use screen::FADE_US;
use screen::{Count, Course, Presence};
#[cfg(feature = "cast-skia")]
pub use skia::{Board, Drawer, Video};
use stage::{Backdrop, Icon, Piece, Scale};
pub(crate) use stage::{Cache, Song};
use theme::Theme;

const MAX_FEEDBACK: usize = 2;
/// The layers from bottom to top. As on the Audience page, the request toast
/// lies under the up-next screen and the operation cards over it.
const BASE: usize = 0;
const BASE_CARD: usize = 1;
const TOAST: usize = 2;
/// Three slots: the backdrop, the card and, at `COUNT`, what moves on it.
const SCREEN: usize = 3;
const COUNT: usize = 5;
const CARDS: usize = 6;
const SLOTS: usize = CARDS + MAX_FEEDBACK;
const BUNDLED_FONT: &str = "fonts/SourceHanSans-VF.ttf";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Toast {
    pub key: String,
    pub label: String,
    pub title: String,
    pub expires_at_ms: u64,
}
/// The end of a card that stays as long as the still picture of a pause does.
const STAYS: u64 = u64::MAX - 1;
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Feedback {
    pub key: String,
    /// Its picture and category; absent draws text only.
    pub kind: Option<Icon>,
    pub label: String,
    pub value: String,
    pub expires_at_ms: u64,
}
/// What the page says about the cache of the current song.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CacheText {
    /// The incarnation it belongs to.
    pub item: String,
    pub detail: String,
    pub progress: Option<u32>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Model {
    pub toast: Option<Toast>,
    pub feedback: Vec<Feedback>,
    pub status: Option<CacheText>,
    /// Card labels in the Host's language; absent keeps the previous ones.
    pub labels: Option<Labels>,
    /// The Host's language, theme and motion preference; absent keeps them too.
    pub language: Option<Han>,
    pub theme: Option<Theme>,
    pub motion: Option<bool>,
}

/// Localized card text. `{n}`, `{count}` and `{count|song|songs}` are replaced
/// when drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Labels {
    pub next: String,
    pub later: String,
    pub later_empty: String,
    pub total: String,
    pub countdown: String,
    pub untitled: String,
    pub empty: String,
    /// Beside the Remote's QR while nobody requested a song.
    pub invite: String,
    pub invite_hint: String,
    pub broken: String,
    /// Until the page's own text about a song arrives.
    pub pending: String,
    pub caching: String,
    pub cache_failed: String,
}
impl Default for Labels {
    fn default() -> Self {
        Self {
            next: "即将播放".into(),
            later: "后续点歌列表".into(),
            later_empty: "后续点歌列表暂时为空".into(),
            total: "共 {count} 首".into(),
            countdown: "{n}s".into(),
            untitled: "未命名歌曲".into(),
            empty: "暂无歌曲".into(),
            invite: "扫码点歌".into(),
            invite_hint: "手机连上同一个 Wi-Fi，歌会在这里播放。".into(),
            broken: "视频画面加载失败。".into(),
            pending: "待缓存".into(),
            caching: "缓存中".into(),
            cache_failed: "缓存失败".into(),
        }
    }
}
const LABEL_KEYS: [&str; 13] = [
    "next",
    "later",
    "later_empty",
    "total",
    "countdown",
    "untitled",
    "empty",
    "invite",
    "invite_hint",
    "broken",
    "pending",
    "caching",
    "cache_failed",
];

/// What the Audience page shows while no song plays. A paused song has no
/// screen of its own there: the picture just stands still.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Card {
    /// Between songs: the next one, the seconds its countdown takes, the
    /// songs after it as far as they can be shown, and how many `songs` there are.
    Next {
        next: Song,
        total_seconds: u32,
        later: Vec<Song>,
        songs: usize,
    },
    /// Nobody requested a song: how to, with the Remote's `address` on this
    /// network.
    Empty { address: Option<String> },
    /// The current song is not cached. The page's own `detail` takes over
    /// once it names this `item`.
    Status {
        item: String,
        title: String,
        cache: Cache,
        detail: Option<String>,
        percent: Option<u32>,
    },
    /// The song cannot be played; the cast moves on.
    Broken,
}

fn bounded(value: &Value, field: &str, max: usize) -> Result<String, ApiError> {
    let text = value[field]
        .as_str()
        .ok_or_else(|| ApiError::invalid("Invalid cast overlay"))?;
    match lines(text, max)? {
        text if text.contains('\n') => Err(ApiError::invalid("Invalid cast overlay")),
        text => Ok(text),
    }
}
/// Text without control characters except line breaks.
fn lines(text: &str, max: usize) -> Result<String, ApiError> {
    let control = |c: char| c.is_control() && c != '\n';
    if text.chars().count() > max || text.chars().any(control) {
        return Err(ApiError::invalid("Invalid cast overlay"));
    }
    Ok(text.to_owned())
}
fn expiry(value: &Value, now_ms: u64) -> Result<u64, ApiError> {
    value["expires_at"]
        .as_u64()
        .filter(|at| *at <= now_ms + 60_000)
        .ok_or_else(|| ApiError::invalid("Invalid cast overlay expiry"))
}

impl Model {
    /// `{"toast": {key,label,title,expires_at} | null,
    ///   "feedback": [{key,kind,label,value,expires_at} or, for a pause, stays], "labels": {...},
    ///   "language": "zh"|"en"|"ja", "theme": "light"|"dark"|"blue",
    ///   "motion": bool}`; times are epoch ms.
    pub(crate) fn parse(body: &Value, now_ms: u64) -> Result<Self, ApiError> {
        let object = body
            .as_object()
            .filter(|o| {
                o.keys().all(|k| {
                    [
                        "toast", "feedback", "status", "labels", "language", "theme", "motion",
                    ]
                    .contains(&k.as_str())
                })
            })
            .ok_or_else(|| ApiError::invalid("Invalid cast overlay"))?;
        let invalid = |what| move || ApiError::invalid(what);
        let theme = match object.get("theme") {
            None | Some(Value::Null) => None,
            Some(name) => Some(
                (name.as_str().and_then(Theme::named))
                    .ok_or_else(invalid("Invalid cast overlay theme"))?,
            ),
        };
        let language = match object.get("language") {
            None | Some(Value::Null) => None,
            Some(name) => Some(
                (name.as_str().and_then(Han::named))
                    .ok_or_else(invalid("Invalid cast overlay language"))?,
            ),
        };
        let motion = match object.get("motion") {
            None | Some(Value::Null) => None,
            Some(on) => Some(
                on.as_bool()
                    .ok_or_else(invalid("Invalid cast overlay motion"))?,
            ),
        };
        let labels = match object.get("labels") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let entries = value
                    .as_object()
                    .filter(|o| o.keys().all(|k| LABEL_KEYS.contains(&k.as_str())))
                    .ok_or_else(|| ApiError::invalid("Invalid cast overlay labels"))?;
                let mut labels = Labels::default();
                for (key, _) in entries {
                    // Two of them are whole sentences.
                    let long = matches!(key.as_str(), "later_empty" | "invite_hint");
                    let text = bounded(value, key, if long { 80 } else { 40 })?;
                    *match key.as_str() {
                        "next" => &mut labels.next,
                        "later" => &mut labels.later,
                        "later_empty" => &mut labels.later_empty,
                        "total" => &mut labels.total,
                        "countdown" => &mut labels.countdown,
                        "untitled" => &mut labels.untitled,
                        "empty" => &mut labels.empty,
                        "invite" => &mut labels.invite,
                        "invite_hint" => &mut labels.invite_hint,
                        "broken" => &mut labels.broken,
                        "pending" => &mut labels.pending,
                        "caching" => &mut labels.caching,
                        _ => &mut labels.cache_failed,
                    } = text;
                }
                Some(labels)
            }
        };
        let toast = match object.get("toast") {
            None | Some(Value::Null) => None,
            Some(t) => Some(Toast {
                key: bounded(t, "key", 200)?,
                label: bounded(t, "label", 40)?,
                title: bounded(t, "title", 300)?,
                expires_at_ms: expiry(t, now_ms)?,
            }),
        };
        let feedback = match object.get("feedback") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(entries)) if entries.len() <= MAX_FEEDBACK => entries
                .iter()
                .map(|f| {
                    Ok(Feedback {
                        key: bounded(f, "key", 200)?,
                        kind: match &f["kind"] {
                            Value::Null => None,
                            kind => Some(
                                (kind.as_str().and_then(Icon::named))
                                    .ok_or_else(invalid("Invalid cast overlay kind"))?,
                            ),
                        },
                        label: bounded(f, "label", 40)?,
                        value: bounded(f, "value", 40)?,
                        expires_at_ms: match &f["stays"] {
                            Value::Bool(true) => STAYS,
                            Value::Null => expiry(f, now_ms)?,
                            _ => return Err(ApiError::invalid("Invalid cast overlay")),
                        },
                    })
                })
                .collect::<Result<_, ApiError>>()?,
            _ => return Err(ApiError::invalid("Invalid cast overlay")),
        };
        let status = match object.get("status") {
            None | Some(Value::Null) => None,
            Some(status) => Some(CacheText {
                item: bounded(status, "item", 200)?,
                detail: lines(status["detail"].as_str().unwrap_or_default(), 1200)?,
                progress: match &status["progress"] {
                    Value::Null => None,
                    percent => Some(
                        (percent.as_u64().filter(|percent| *percent <= 100))
                            .ok_or_else(invalid("Invalid cast overlay progress"))?
                            as u32,
                    ),
                },
            }),
        };
        Ok(Self {
            toast,
            feedback,
            status,
            labels,
            language,
            theme,
            motion,
        })
    }
    fn visible(&self, now_ms: u64) -> Model {
        Model {
            toast: self.toast.clone().filter(|t| t.expires_at_ms > now_ms),
            feedback: self
                .feedback
                .iter()
                .filter(|f| f.expires_at_ms > now_ms)
                .cloned()
                .collect(),
            status: self.status.clone(),
            ..Model::default()
        }
    }
}

/// What outlives one model: the Host's language, theme and motion.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Look {
    labels: Labels,
    language: Han,
    theme: Theme,
    motion: bool,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            labels: Labels::default(),
            language: Han::default(),
            theme: Theme::default(),
            motion: true,
        }
    }
}

/// The Host's latest published model, shared by every composited producer.
#[derive(Default)]
pub(crate) struct Hub {
    model: Mutex<Model>,
    look: Mutex<Look>,
}
impl Hub {
    pub(crate) fn set(&self, mut model: Model) {
        let mut look = self.look.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(labels) = model.labels.take() {
            look.labels = labels;
        }
        look.language = model.language.take().unwrap_or(look.language);
        look.theme = model.theme.take().unwrap_or(look.theme);
        look.motion = model.motion.take().unwrap_or(look.motion);
        drop(look);
        *self.model.lock().unwrap_or_else(|e| e.into_inner()) = model;
    }
    fn get(&self) -> Model {
        self.model.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn look(&self) -> Look {
        self.look.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Everything one rendered image depends on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Frame {
    model: Model,
    card: Option<Card>,
    look: Look,
}

/// What a layer's pixels depend on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Content {
    Backdrop(Backdrop),
    Card(Box<(Card, Labels, Theme)>),
    /// With the strength of its words.
    Notice(Notice, u8),
    /// Never the same twice: the up-next screen on its way in or out, and
    /// its ring.
    Fading,
}

/// Who asks for the overlay.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    /// A test or a comparison: everything where it comes to rest.
    #[cfg(test)]
    Rest,
    /// The companion, once per output picture of this many microseconds.
    Picture(u32),
    /// A platform stream, once per returned picture. It draws ahead of that,
    /// so the countdown travels as a schedule, and it does not fade screens:
    /// each step would be a whole picture. None: so would each of a notice.
    Platform(Option<u32>),
    /// The same for a platform that takes scenes: those say all of it.
    #[cfg(any(test, feature = "cast-skia"))]
    Scene(u32),
}
impl Reader {
    fn step(self) -> Option<u32> {
        match self {
            #[cfg(test)]
            Self::Rest => None,
            Self::Picture(us) => Some(us),
            Self::Platform(step) => step,
            #[cfg(any(test, feature = "cast-skia"))]
            Self::Scene(us) => Some(us),
        }
    }
}

/// The up-next screen on stage.
#[derive(Clone)]
struct UpNext {
    content: Box<(Card, Labels, Theme)>,
    piece: Arc<stage::UpNext>,
    course: Course,
    /// As the segment began.
    origin: Course,
    /// The pixels, once someone needs them. The card is without the ring and
    /// the number.
    backdrop: Option<Sprite>,
    card: Option<Sprite>,
    count: Option<(Count, Sprite)>,
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// One producer's view: re-renders when the visible content changes.
pub(crate) struct View {
    hub: Arc<Hub>,
    assets: AssetSource,
    width: u32,
    height: u32,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    /// Receives the time each redraw took.
    session: Option<Arc<Session>>,
    /// Off for comparing with whole-frame conversion and blending.
    regional: bool,
    /// Entries and exits, for a reader that takes one image per picture.
    animated: bool,
    /// The present segment is the still picture of a pause.
    stands: AtomicBool,
    card: Mutex<Option<Card>>,
    state: Mutex<ViewState>,
}
/// What moves by itself, as a run found it.
#[derive(Clone)]
struct Start {
    screen: Option<UpNext>,
    begun: Option<Option<i64>>,
    notices: Notices,
}
struct ViewState {
    screen: Option<UpNext>,
    /// A segment that has begun and is not drawn yet, with the output time
    /// until its up-next screen has left.
    begun: Option<Option<i64>>,
    /// The countdown of a platform stream.
    schedule: Option<Countdown>,
    /// Not handed to it yet.
    schedule_new: bool,
    /// Output time per picture, in microseconds.
    frame_us: u32,
    shown: Option<Frame>,
    notices: Notices,
    /// For a run that replaces one nobody saw.
    start: Option<Start>,
    generation: u64,
    /// The rectangles in which this generation differs from the last one.
    damage: Vec<Rect>,
    layers: Layers<Content>,
    /// The last update of a stream that takes whole pictures only.
    whole: bool,
    #[cfg(any(test, feature = "cast-skia"))]
    scene: Option<Arc<scene::Scene>>,
}
impl View {
    pub(crate) fn new(hub: Arc<Hub>, assets: AssetSource, width: u32, height: u32) -> Self {
        Self::with_clock(hub, assets, width, height, Box::new(now_ms))
    }
    pub(crate) fn with_clock(
        hub: Arc<Hub>,
        assets: AssetSource,
        width: u32,
        height: u32,
        clock: Box<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        let (num, den) = super::show::FPS;
        Self {
            hub: hub.clone(),
            assets,
            width,
            height,
            clock,
            session: None,
            regional: std::env::var_os("BILIKARA_CAST_LAYERS").is_none_or(|v| v != "off"),
            animated: false,
            stands: AtomicBool::new(false),
            card: Mutex::new(None),
            // Generation 0 is the empty overlay both sides start with.
            state: Mutex::new(ViewState {
                screen: None,
                begun: None,
                schedule: None,
                schedule_new: false,
                frame_us: 1_000_000 * den / num,
                shown: Some(Frame {
                    look: hub.look(),
                    ..Frame::default()
                }),
                notices: Notices::default(),
                start: None,
                generation: 0,
                damage: Vec::new(),
                layers: Layers::new((width, height), SLOTS),
                whole: false,
                #[cfg(any(test, feature = "cast-skia"))]
                scene: None,
            }),
        }
    }
    #[cfg(test)]
    pub(super) fn regional(mut self, regional: bool) -> Self {
        self.regional = regional;
        self
    }
    /// Whether anything is drawn over a song now, or still leaves it.
    pub(super) fn needed(&self) -> bool {
        let frame = self.frame();
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        frame.card.is_some()
            || frame.model.toast.is_some()
            || !frame.model.feedback.is_empty()
            || state.screen.is_some()
            || state.notices.moving()
            || !state.layers.visible().is_empty()
    }
    pub(super) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    /// Notices enter and leave as on the Audience page, unless
    /// `BILIKARA_CAST_MOTION=off` or the Host prefers reduced motion.
    pub(super) fn animated(mut self) -> Self {
        self.animated = std::env::var_os("BILIKARA_CAST_MOTION").is_none_or(|v| v != "off");
        self
    }
    #[cfg(test)]
    pub(super) fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }
    pub(super) fn observed_by(mut self, session: Arc<Session>) -> Self {
        self.session = Some(session);
        self
    }
    /// The part of the frame a new second changes.
    #[cfg(test)]
    pub(super) fn countdown_area(&self) -> Rect {
        let mut state = self.state.lock().unwrap();
        self.update(&mut state, Reader::Rest).unwrap();
        let count = state.screen.as_ref().and_then(|s| s.count.as_ref());
        count.expect("a countdown").1.rect
    }
    /// The output time between two pictures of the coming segment.
    pub(super) fn set_frame_time(&self, frame_us: u32) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.frame_us = frame_us;
    }
    /// A segment starts with this card. For the up-next screen, `remaining_us`
    /// is the output time until it has left again: a segment that continues a
    /// countdown never moves its deadline.
    pub(super) fn begin_segment(&self, card: Option<Card>, remaining_us: Option<i64>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.begun = Some(remaining_us);
        state.schedule = None;
        self.set_card(card);
    }

    /// The coming segment is the still picture of a pause. Only over that one a
    /// card stays: a receiver that stood still by itself plays on at once, long
    /// before the page takes the card back.
    pub(super) fn stands(&self, stands: bool) {
        self.stands.store(stands, Ordering::Release);
    }

    /// The up-next screen is over at once. Its exit is drawn over the song, and
    /// one that goes out in its own pictures has nobody who draws.
    pub(super) fn cut_screen(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (state.screen, state.schedule) = (None, None);
    }

    /// Replaces the producer's card; drawn under the Host's notices.
    pub(crate) fn set_card(&self, card: Option<Card>) {
        *self.card.lock().unwrap_or_else(|e| e.into_inner()) = card;
    }
    fn frame(&self) -> Frame {
        let mut model = self.hub.get().visible((self.clock)());
        if !self.stands.load(Ordering::Acquire) {
            model.feedback.retain(|f| f.expires_at_ms != STAYS);
        }
        let mut card = self.card.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let (
            Some(Card::Status {
                item,
                detail,
                percent,
                ..
            }),
            Some(text),
        ) = (&mut card, model.status.take())
            && *item == text.item
        {
            (*detail, *percent) = (Some(text.detail), text.progress);
        }
        Frame {
            model,
            card,
            look: self.hub.look(),
        }
    }
    /// Follows the Host and takes one step of output time. Returns where the
    /// image changed.
    fn update(&self, state: &mut ViewState, reader: Reader) -> Result<Vec<Rect>, String> {
        let frame = self.frame();
        let same = state.shown.as_ref() == Some(&frame);
        let still = state.screen.is_none() || matches!(reader, Reader::Platform(_));
        let scheduled = state.schedule.is_some() || state.screen.is_none();
        if same && !state.notices.moving() && still && scheduled {
            return Ok(Vec::new());
        }
        let begun = std::time::Instant::now();
        let animated = self.animated && frame.look.motion;
        let glide = reader.step().filter(|_| animated);
        state.notices.direct(&frame.model, frame.look.theme, glide);
        let size = (self.width, self.height);
        self.direct_screen(state, &frame, reader, animated)?;
        let next = layers_of(
            &frame,
            &self.assets,
            &state.layers,
            &mut state.notices,
            state.screen.as_mut(),
            size,
        )?;
        let damage = state.layers.replace(next);
        if matches!(reader, Reader::Platform(_)) && state.schedule.is_none() {
            state.schedule = match &state.screen {
                Some(screen) => Some(self.schedule(screen, &state.layers, animated)?),
                None => None,
            };
            state.schedule_new = true;
        }
        state.shown = Some(frame);
        if !damage.is_empty()
            && let Some(session) = &self.session
        {
            session.recorder.sample(Sample {
                stage: Stage::OverlayRaster,
                // The first image also loads and shapes its glyphs.
                startup: state.generation == 0,
                us: u32::try_from(begun.elapsed().as_micros()).unwrap_or(u32::MAX),
            });
        }
        Ok(damage)
    }
    /// Lets the up-next screen enter, count down and leave. True when more of
    /// it changed than follows from its course.
    fn direct_screen(
        &self,
        state: &mut ViewState,
        frame: &Frame,
        reader: Reader,
        animated: bool,
    ) -> Result<bool, String> {
        let begun = state.begun.take();
        let mut changed = begun.is_some();
        let next = match &frame.card {
            Some(card @ Card::Next { total_seconds, .. }) => Some((card, *total_seconds)),
            _ => None,
        };
        if let Some((card, seconds)) = next {
            let look = &frame.look;
            let content = Box::new((card.clone(), look.labels.clone(), look.theme));
            let old = state.screen.as_ref();
            if old.is_none_or(|old| old.content != content) {
                let mut fonts = spoken(&self.assets, look.language)?;
                let at = Scale::of((self.width, self.height));
                let (card, labels, theme) = &*content;
                let piece = stage::UpNext::new(&mut fonts, card, labels, *theme, at);
                let same_theme = old.filter(|old| old.content.2 == *theme);
                let backdrop = same_theme.and_then(|old| old.backdrop.clone());
                if same_theme.is_none() {
                    state.schedule = None;
                }
                let total = i64::from(seconds) * 1_000_000;
                let hidden = Course {
                    shown: true,
                    presence: Presence::hidden(),
                    clock: screen::Countdown::new(total, total),
                };
                let (course, origin) = old.map_or((hidden, hidden), |old| (old.course, old.origin));
                state.screen = Some(UpNext {
                    content,
                    piece: Arc::new(piece),
                    course,
                    origin,
                    backdrop,
                    card: None,
                    count: None,
                });
                changed = true;
            }
        }
        let Some(screen) = &mut state.screen else {
            return Ok(false);
        };
        let ahead = matches!(reader, Reader::Platform(_));
        if let Some(remaining) = begun {
            let course = &mut screen.course;
            let fresh = !course.presence.moving() && course.presence.level() == 0.;
            course.shown = next.is_some();
            course.clock.aim(match remaining {
                Some(us) => us - i64::from(FADE_US),
                None if course.shown => course.clock.left_us(),
                None => 0,
            });
            // A platform's countdown did not move along with its pictures.
            if ahead && !fresh {
                course.clock = course.clock.settled();
            }
            screen.origin = *course;
        }
        let course = &mut screen.course;
        match reader {
            #[cfg(test)]
            Reader::Rest => {
                course.clock = course.clock.settled();
                course.presence.advance(next.is_some(), None);
            }
            Reader::Platform(_) => {
                course.clock.advance(0, animated);
                course.presence.advance(next.is_some(), None);
            }
            Reader::Picture(us) => course.advance(us, animated),
            #[cfg(any(test, feature = "cast-skia"))]
            Reader::Scene(us) => course.advance(us, animated),
        }
        if next.is_none() && !course.presence.moving() {
            state.screen = None;
            changed = true;
        }
        Ok(changed)
    }
    /// The countdown as pictures of its own small rectangle. A platform picks
    /// one by the time of the picture it draws, however far ahead that is.
    fn schedule(
        &self,
        screen: &UpNext,
        layers: &Layers<Content>,
        animated: bool,
    ) -> Result<Countdown, String> {
        let mut fonts = spoken(&self.assets, self.hub.look().language)?;
        let size = (self.width, self.height);
        let area = screen.piece.band(&mut fonts, size);
        let mut below = Canvas::window(area, size).rgba;
        layers.part(&mut below, area, BASE..COUNT);
        // As often as the page repaints it; a long one less often, so that
        // the schedule stays small.
        let mut clock = screen.origin.clock;
        let length = clock.left_us() + i64::from(FADE_US);
        let ticks = length / screen::TICK_US;
        let step_us = (ticks / 100 + 1) * screen::TICK_US;
        clock.advance(0, animated);
        let mut bands = Vec::new();
        for _ in 0..(length / step_us).max(1) {
            clock.advance(step_us as u32, animated);
            let mut count = Canvas::window(area, size);
            screen.piece.draw_count(&mut fonts, &mut count, clock.now());
            let mut picture = below.clone();
            layers::over(&mut picture, &count.rgba);
            bands.extend_from_slice(&picture);
        }
        if let Some(session) = &self.session {
            session.recorder.copied(CopyKind::Overlay, bands.len());
        }
        Ok(Countdown {
            next_us: step_us,
            step_us,
            area,
            bands,
        })
    }
    /// Called once per picture a platform stream returns, so notices move in
    /// output time there too. They do not when every step would send a whole
    /// image. `known` is 0 for a stream that has none yet.
    pub(super) fn publish(&self, stream: &mut dyn Stream, known: u64) -> Result<u64, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(feature = "cast-skia")]
        if let Some(board) = stream.board() {
            let changed = self.advance(&mut state)?;
            if let Some(scene) = state.scene.as_ref().filter(|_| changed || known == 0) {
                board.put(scene.clone());
            }
            return Ok(state.generation);
        }
        #[cfg(feature = "cast-skia")]
        if state.scene.take().is_some() {
            // The segment before drew scenes: there are no pixels yet.
            state.shown = None;
        }
        let regional = self.regional && stream.overlay_level() > OverlayLevel::Whole;
        // Its texture may lack what was sent while an upload failed.
        let lost = !std::mem::replace(&mut state.whole, !regional) && !regional && known != 0;
        let step = regional.then_some(state.frame_us);
        let damage = self.update(&mut state, Reader::Platform(step))?;
        state.changed(damage);
        if state.generation != known || lost {
            let whole = [Rect::frame((self.width, self.height))];
            let visible = match regional {
                true => state.layers.visible(),
                false => whole.to_vec(),
            };
            let damage = match known {
                0 => None,
                _ if !regional => None,
                _ if known + 1 == state.generation => Some(&state.damage[..]),
                _ => Some(&whole[..]),
            };
            let renewed = known == 0 || state.schedule_new;
            stream.set_overlay(Overlay {
                rgba: &state.layers.rgba,
                damage,
                visible: &visible,
                countdown: state.schedule.as_ref().filter(|_| renewed),
            })?;
            state.schedule_new = false;
        }
        Ok(state.generation)
    }

    #[cfg(test)]
    /// The current image when it changed since `known`: (generation, RGBA).
    pub(crate) fn refresh(&self, known: u64) -> Result<Option<(u64, Vec<u8>)>, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let damage = self.update(&mut state, Reader::Rest)?;
        state.changed(damage);
        Ok((state.generation != known).then(|| (state.generation, state.layers.rgba.clone())))
    }
}
impl ViewState {
    fn changed(&mut self, damage: Vec<Rect>) {
        if !damage.is_empty() {
            self.generation += 1;
            self.damage = damage;
        }
    }
}
impl OverlaySource for View {
    fn begin(&self, again: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let state = &mut *state;
        if !again {
            state.start = Some(Start {
                screen: state.screen.clone(),
                begun: state.begun,
                notices: state.notices.clone(),
            });
        } else if let Some(start) = &state.start {
            let start = start.clone();
            (state.screen, state.begun, state.notices) = (start.screen, start.begun, start.notices);
            // The layers still hold what the lost run drew last.
            state.shown = None;
        }
    }
    fn read(
        &self,
        generation: &mut u64,
        rgba: &mut [u8],
        width: u32,
        height: u32,
        regions: &mut OverlayRegions,
    ) -> Result<(), ProbeError> {
        if (width, height) != (self.width, self.height) {
            return Err(ProbeError::BackendFailure("overlay size mismatch".into()));
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        // composite.c calls overlay exactly once per output picture, before
        // avcodec_send_frame. An EAGAIN retries the same prepared picture
        // without another read.
        let us = state.frame_us;
        let damage = self
            .update(&mut state, Reader::Picture(us))
            .map_err(ProbeError::BackendFailure)?;
        let state = &mut *state;
        state.changed(damage);
        if *generation == state.generation {
            return Ok(());
        }
        let whole = [Rect::frame((width, height))];
        let visible = state.layers.visible();
        // A new reader holds an empty image; one that missed a generation
        // holds something older than the damage describes.
        let damage: &[Rect] = if !self.regional {
            &whole
        } else if *generation == 0 {
            &visible
        } else if *generation + 1 == state.generation {
            &state.damage
        } else {
            &whole
        };
        let stride = width as usize * 4;
        let mut copied = 0;
        for rect in damage {
            copied += rect.width as usize * 4 * rect.height as usize;
            let bytes = rect.width as usize * 4;
            for row in rect.y as usize..(rect.y + rect.height) as usize {
                let at = row * stride + rect.x as usize * 4;
                rgba[at..at + bytes].copy_from_slice(&state.layers.rgba[at..at + bytes]);
            }
        }
        if let Some(session) = &self.session {
            session.recorder.copied(CopyKind::Overlay, copied);
        }
        if self.regional {
            let wire = |r: &Rect| [r.x, r.y, r.width, r.height];
            *regions = OverlayRegions::new(damage.iter().map(wire), visible.iter().map(wire));
        }
        for (slot, panel) in regions.panel.iter_mut().zip(state.layers.panels()) {
            *slot = panel;
            regions.panels += 1;
        }
        *generation = state.generation;
        Ok(())
    }
}

// ---- rasterization -------------------------------------------------------

static FONTS: OnceLock<Result<Mutex<Fonts>, String>> = OnceLock::new();

fn bundled_font(assets: &AssetSource) -> Option<Vec<u8>> {
    if let Some(asset) = assets(BUNDLED_FONT) {
        return Some(asset.bytes);
    }
    if let Some(path) = super::super::desktop::font_path() {
        return std::fs::read(path).ok();
    }
    #[cfg(test)]
    {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()?
                .join("static")
                .join(BUNDLED_FONT),
        )
        .ok()
    }
    #[cfg(not(test))]
    None
}

/// Adds the bundled variable font once per weight the stage uses. The text
/// engine takes the named family only when a face has exactly the requested
/// weight, and this file calls itself 250: without this, text and digits came
/// from whatever installed font happened to match, color emoji included.
fn load_weights(db: &mut fontdb::Database, mut data: Vec<u8>) -> Option<String> {
    let _ = han::offer(&mut data);
    let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(data)));
    let face = db.face(*ids.first()?)?.clone();
    for id in ids {
        db.remove_face(id);
    }
    for weight in paint::WEIGHTS {
        let weight = fontdb::Weight(weight);
        db.push_face_info(fontdb::FaceInfo {
            weight,
            ..face.clone()
        });
    }
    face.families.first().map(|(name, _)| name.clone())
}

fn fonts(assets: &AssetSource) -> Result<&'static Mutex<Fonts>, String> {
    FONTS
        .get_or_init(|| {
            let mut db = fontdb::Database::new();
            let family = bundled_font(assets).and_then(|data| load_weights(&mut db, data));
            system_fonts::load(&mut db);
            if db.is_empty() {
                return Err("No font for the cast overlay".into());
            }
            Ok(Mutex::new(Fonts {
                system: FontSystem::new_with_locale_and_db("zh-CN".into(), db),
                cache: SwashCache::new(),
                lent: Lent::default(),
                family,
                han: Han::default(),
            }))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The fonts, for text of a page in `language`.
fn spoken(assets: &AssetSource, language: Han) -> Result<MutexGuard<'static, Fonts>, String> {
    let mut fonts = fonts(assets)?.lock().unwrap_or_else(|e| e.into_inner());
    fonts.han = language;
    Ok(fonts)
}

/// Loads the fonts off the producer thread; the first notice then draws
/// without stalling a frame (Android scans /system/fonts once).
pub(crate) fn prewarm(assets: AssetSource) {
    std::thread::spawn(move || {
        let _ = fonts(&assets);
    });
}

/// Off-stage pixels of one element.
fn raster(area: [f32; 4], size: (u32, u32), draw: impl FnOnce(&mut Canvas)) -> Sprite {
    let rect = Rect::around(area, size);
    let mut canvas = Canvas::window(rect, size);
    draw(&mut canvas);
    let pixels = Arc::new(canvas.rgba);
    Sprite { rect, pixels }
}
fn backdrop(backdrop: Backdrop, (width, height): (u32, u32)) -> Sprite {
    let whole = [0., 0., width as f32, height as f32];
    raster(whole, (width, height), |canvas| backdrop.draw(canvas))
}
/// The backdrop, the card and its countdown while the screen has this
/// `level`. The page fades it as one, and lets its content rise; at rest the
/// three change on their own.
fn standing(
    (level, rise): (f32, u32),
    parts: [&Sprite; 3],
    size: (u32, u32),
) -> [Option<Sprite>; 3] {
    let [backdrop, content @ ..] = parts;
    match (level * 255.).round() as u32 {
        0 => [None, None, None],
        255 => parts.map(|sprite| Some(sprite.clone())),
        opacity => {
            let mut pixels = backdrop.pixels.to_vec();
            for part in content {
                layers::shifted(&mut pixels, size, part.rect, &part.pixels, rise);
            }
            layers::dim(&mut pixels, opacity);
            let (rect, pixels) = (Rect::frame(size), Arc::new(pixels));
            [Some(Sprite { rect, pixels }), None, None]
        }
    }
}
/// How many pixels below its place the content of the screen still is.
fn rise(level: f32, size: (u32, u32)) -> u32 {
    Scale::of(size).px((1. - level) * screen::RISE).round() as u32
}

/// A notice laid out in the first slot. `ink` is the strength of what a card
/// says, 255 at rest.
fn notice_piece(fonts: &mut Fonts, notice: &Notice, ink: u8, at: Scale) -> Piece {
    match notice {
        Notice::Toast([label, title], theme) => {
            Piece::Toast(stage::Toast::new(fonts, label, title, *theme, at))
        }
        Notice::Feedback(icon, text, theme) => {
            let [label, value] = text;
            let mut card = stage::Feedback::new(fonts, *icon, [label, value], *theme, at);
            card.ink = f32::from(ink) / 255.;
            Piece::Feedback(card)
        }
    }
}

/// The layers of `frame` at the output size. Cards lie under the Host's
/// notices. Whatever did not change keeps the pixels it already has.
fn layers_of(
    frame: &Frame,
    assets: &AssetSource,
    shown: &Layers<Content>,
    notices: &mut Notices,
    screen: Option<&mut UpNext>,
    size: (u32, u32),
) -> Result<Vec<Option<Layer<Content>>>, String> {
    let mut next: Vec<Option<Layer<Content>>> = (0..SLOTS).map(|_| None).collect();
    let mut hidden = false;
    let layer = |key, Sprite { rect, pixels }| {
        Some(Layer {
            key,
            rect,
            pixels,
            panel: None,
        })
    };
    if let Some(screen) = screen {
        let (theme, piece) = (screen.content.2, &screen.piece);
        let stands = Backdrop::UpNext(theme);
        let below = (screen.backdrop).get_or_insert_with(|| backdrop(stands, size));
        let count = screen.course.clock.now();
        let drawn = screen.count.as_ref().filter(|(shown, _)| *shown == count);
        if drawn.is_none() || screen.card.is_none() {
            let mut fonts = spoken(assets, frame.look.language)?;
            if screen.card.is_none() {
                let card = raster(piece.area, size, |canvas| piece.draw(&mut fonts, canvas));
                screen.card = Some(card);
            }
            let rect = piece.band(&mut fonts, size);
            let mut canvas = Canvas::window(rect, size);
            piece.draw_count(&mut fonts, &mut canvas, count);
            let pixels = Arc::new(canvas.rgba);
            screen.count = Some((count, Sprite { rect, pixels }));
        }
        let (Some(card), Some((_, count))) = (&screen.card, &screen.count) else {
            unreachable!("drawn above");
        };
        let level = screen.course.presence.level();
        let keys = [
            Content::Backdrop(stands),
            Content::Card(screen.content.clone()),
            Content::Fading,
        ];
        let parts = standing((level, rise(level, size)), [below, card, count], size);
        hidden = parts[1].is_some();
        for ((slot, key), part) in next[SCREEN..].iter_mut().zip(keys).zip(parts) {
            *slot = part.and_then(|sprite| layer(key, sprite));
        }
    }
    let base = (frame.card.as_ref()).filter(|card| !matches!(card, Card::Next { .. }));
    if base.is_none() && notices.toast.is_none() && notices.cards.is_empty() {
        return Ok(next);
    }
    let mut fonts = spoken(assets, frame.look.language)?;
    let fonts = &mut *fonts;
    let at = Scale::of(size);
    let element = |fonts: &mut Fonts, piece: &Piece| {
        raster(piece.area(), size, |canvas| piece.draw(fonts, canvas))
    };
    if let Some(card) = base {
        let look = &frame.look;
        if let Some(stands) = Backdrop::of(card, look.theme) {
            let key = Content::Backdrop(stands);
            next[BASE] = match shown.cached(BASE, &key) {
                Some(same) => Some(same.clone()),
                None => layer(key, backdrop(stands, size)),
            };
        }
        let key = Content::Card(Box::new((card.clone(), look.labels.clone(), look.theme)));
        next[BASE_CARD] = match shown.cached(BASE_CARD, &key) {
            Some(same) => Some(same.clone()),
            None => {
                let piece = Piece::of(fonts, card, &look.labels, look.theme, at);
                layer(key, element(fonts, &piece))
            }
        };
    }
    let mut place = |actor: &mut motion::Actor| {
        if actor.sprite.is_none() {
            let piece = notice_piece(fonts, &actor.notice, actor.ink(), at);
            (actor.sprite, actor.panel) = (Some(element(fonts, &piece)), piece.panel());
        }
        let key = Content::Notice(actor.notice.clone(), actor.ink());
        actor.layer(key, at.px(1.), at.slot(), size)
    };
    // Nothing shows through the screen once it stands.
    if !hidden {
        next[TOAST] = notices.toast.as_mut().and_then(&mut place);
    }
    let cards = notices.cards.iter_mut().filter_map(place);
    for (slot, card) in next[CARDS..].iter_mut().zip(cards) {
        *slot = Some(card);
    }
    Ok(next)
}

/// Everything drawn onto one canvas at once, at rest: the reference for the
/// layers.
#[cfg(test)]
fn render(
    frame: &Frame,
    count: Option<Count>,
    assets: &AssetSource,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let size = (width, height);
    let (model, look, at) = (&frame.model, &frame.look, Scale::of(size));
    let mut canvas = Canvas::window(Rect::frame(size), size);
    let mut fonts = spoken(assets, look.language)?;
    let fonts = &mut *fonts;
    let base = (frame.card.as_ref()).filter(|card| !matches!(card, Card::Next { .. }));
    if let Some(card) = base {
        if let Some(backdrop) = Backdrop::of(card, look.theme) {
            backdrop.draw(&mut canvas);
        }
        Piece::of(fonts, card, &look.labels, look.theme, at).draw(fonts, &mut canvas);
    }
    if let Some(toast) = &model.toast {
        let notice = Notice::Toast([toast.label.clone(), toast.title.clone()], look.theme);
        notice_piece(fonts, &notice, 255, at).draw(fonts, &mut canvas);
    }
    if let Some(card @ Card::Next { total_seconds, .. }) = &frame.card {
        Backdrop::UpNext(look.theme).draw(&mut canvas);
        let piece = stage::UpNext::new(fonts, card, &look.labels, look.theme, at);
        piece.draw(fonts, &mut canvas);
        let whole = Count {
            share: 1.,
            seconds: *total_seconds,
        };
        piece.draw_count(fonts, &mut canvas, count.unwrap_or(whole));
    }
    for (n, entry) in model.feedback.iter().take(MAX_FEEDBACK).enumerate() {
        let text = [entry.label.as_str(), entry.value.as_str()];
        let mut card = stage::Feedback::new(fonts, entry.kind, text, look.theme, at);
        card.card[1] += n as f32 * at.slot();
        Piece::Feedback(card).draw(fonts, &mut canvas);
    }
    Ok(canvas.rgba)
}

#[cfg(test)]
mod tests {
    use super::paint::Color;
    use super::*;
    #[cfg(feature = "stage-pictures")]
    use crate::experimental_libav::live_audio::composite::Panel;
    use serde_json::json;

    /// Tightly packed `pixels` of `area` into an image `width` wide.
    fn lay(image: &mut [u8], width: u32, area: Rect, pixels: &[u8]) {
        let row = area.width as usize * 4;
        for (y, line) in (area.y..).zip(pixels.chunks_exact(row)) {
            let at = (y * width + area.x) as usize * 4;
            image[at..at + row].copy_from_slice(line);
        }
    }
    fn song(title: &str, requester: &str) -> Song {
        Song {
            item: title.into(),
            title: title.into(),
            requester: requester.into(),
            seconds: 261,
            cache: Cache::Ready,
        }
    }
    /// `next`, requested by A, with one song after it.
    fn next_card(next: &str, total_seconds: u32, later: &str) -> Option<Card> {
        Some(Card::Next {
            next: song(next, "A"),
            total_seconds,
            later: vec![song(later, "")],
            songs: 2,
        })
    }

    /// The companion asks once per picture; a platform draws 36 pictures ahead
    /// of what it returns and picks from the schedule. Both show the same
    /// countdown at the same time of the segment.
    #[test]
    fn the_countdown_follows_the_time_of_each_picture_on_both_paths() {
        use crate::cast_compositor::{Failure, Unit};
        use std::collections::VecDeque;
        const SIZE: (u32, u32) = (320, 180);
        const TICK: u32 = screen::TICK_US as u32;
        struct Delayed {
            first: Vec<u8>,
            schedule: Option<Countdown>,
            drawn: i64,
            queue: VecDeque<Unit>,
        }
        impl Stream for Delayed {
            fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String> {
                self.first = overlay.rgba.to_vec();
                if let Some(card) = overlay.countdown {
                    self.schedule = Some(card.clone());
                }
                Ok(())
            }
            fn next(&mut self, _: &std::sync::atomic::AtomicBool) -> Result<Option<Unit>, Failure> {
                while self.queue.len() <= 36 {
                    let pts_us = self.drawn * i64::from(TICK);
                    let mut data = self.first.clone();
                    if let Some(card) = &self.schedule
                        && let Some(index) = card.band_index(pts_us)
                    {
                        lay(&mut data, SIZE.0, card.area, card.second(index));
                    }
                    self.queue.push_back(Unit {
                        pts_us,
                        dts_us: pts_us,
                        key: self.drawn == 0,
                        data,
                    });
                    self.drawn += 1;
                }
                Ok(self.queue.pop_front())
            }
        }
        let hub = Arc::new(Hub::default());
        let view = || {
            let assets: AssetSource = Arc::new(|_| None);
            let view = View::with_clock(hub.clone(), assets, SIZE.0, SIZE.1, Box::new(|| 100));
            let view = view.animated();
            view.set_frame_time(TICK);
            view.begin_segment(next_card("新曲", 3, "B"), Some(4_000_000));
            view
        };
        let (platform, companion) = (view(), view());
        let mut encoder = Delayed {
            first: vec![],
            schedule: None,
            drawn: 0,
            queue: VecDeque::new(),
        };
        let (mut known, mut generation) = (0, 0);
        let mut rgba = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
        let mut pictures = Vec::new();
        for n in 0..=40 {
            known = platform.publish(&mut encoder, known).unwrap();
            let unit = encoder.next(&false.into()).unwrap().unwrap();
            assert_eq!(unit.pts_us, n * i64::from(TICK));
            // The companion's first picture is one step into its entry.
            if n > 0 {
                let size = (SIZE.0, SIZE.1);
                companion
                    .read(
                        &mut generation,
                        &mut rgba,
                        size.0,
                        size.1,
                        &mut Default::default(),
                    )
                    .unwrap();
                // It fades the screen for half a second; a platform cuts.
                if n > 5 {
                    assert!(rgba == unit.data, "picture {n}");
                }
            }
            pictures.push(unit.data);
        }
        // Full until the repaint after the fade, moving all the time from
        // there on, and at rest once the ring has run out behind the zero.
        let moves = |range: std::ops::Range<usize>| -> Vec<bool> {
            (pictures[range].windows(2))
                .map(|pair| pair[0] != pair[1])
                .collect()
        };
        assert_eq!(moves(5..7), [false]);
        assert!(moves(6..38).iter().all(|moved| *moved));
        assert_eq!(moves(38..41), [false; 2]);
        // A segment that starts over with 1.4 s left goes on from there.
        for view in [&platform, &companion] {
            view.begin_segment(next_card("新曲", 3, "B"), Some(1_400_000));
        }
        let mut late = Delayed {
            first: vec![],
            schedule: None,
            drawn: 0,
            queue: VecDeque::new(),
        };
        platform.publish(&mut late, 0).unwrap();
        let first = late.next(&false.into()).unwrap().unwrap().data;
        let state = platform.state.lock().unwrap();
        let count = state.screen.as_ref().unwrap().count.as_ref().unwrap().0;
        assert_eq!((count.seconds, count.share), (1, 0.3));
        assert!(first == state.layers.rgba);
    }

    #[test]
    fn bundled_font_loads_from_the_mobile_asset_resolver() {
        let assets: AssetSource = Arc::new(|name| {
            assert_eq!(name, "fonts/SourceHanSans-VF.ttf");
            Some(crate::native_host::Asset {
                bytes: vec![1, 2, 3],
                mime: "font/ttf".into(),
            })
        });
        assert_eq!(bundled_font(&assets), Some(vec![1, 2, 3]));
    }

    fn alpha(rgba: &[u8], width: u32, x: u32, y: u32) -> u8 {
        rgba[((y * width + x) * 4 + 3) as usize]
    }

    #[test]
    fn feedback_keeps_localized_text_and_ink_inside_the_right_edge() {
        let translations: Value =
            serde_json::from_str(include_str!("../../../../static/i18n.json")).unwrap();
        // Ignore both the process-wide font cache and machine fonts. Every
        // case uses only the shipped face regardless of test order.
        let mut db = fontdb::Database::new();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../static")
            .join(BUNDLED_FONT);
        let family = load_weights(&mut db, std::fs::read(path).unwrap());
        assert!(family.is_some());
        let mut fonts = Fonts {
            system: FontSystem::new_with_locale_and_db("zh-CN".into(), db),
            cache: SwashCache::new(),
            lent: Lent::default(),
            family,
            han: Han::default(),
        };
        for language in ["zh", "en", "ja"] {
            fonts.han = Han::named(language).unwrap();
            let words = &translations["languages"][language];
            for (key, label) in words.as_object().unwrap() {
                let Some(kind) = key.strip_prefix("presentation.feedback.") else {
                    continue;
                };
                let values: &[&str] = match kind {
                    "locked" | "unlocked" => continue,
                    "delay-lock" => &[
                        words["presentation.feedback.locked"].as_str().unwrap(),
                        words["presentation.feedback.unlocked"].as_str().unwrap(),
                    ],
                    "delay" => &[
                        "+450ms", "+1000ms", "-1000ms", "+1000 ms", "-1000 ms", "-5000ms",
                        "-5000 ms",
                    ],
                    "volume" => &["500%"],
                    "pitch" => &["+6", "-6"],
                    "seek" => &["05:59:59"],
                    _ => &[""],
                };
                for &value in values {
                    for size in [(1280, 720), (1920, 1080)] {
                        let at = Scale::of(size);
                        let kind = Icon::named(kind);
                        assert!(kind.is_some(), "every operation has a picture");
                        let label = label.as_str().unwrap();
                        let text = [label, value];
                        let card = stage::Feedback::new(&mut fonts, kind, text, Theme::Dark, at);
                        let [left, top, width, height] = card.card;
                        // Complete text at sizes that stay legible across a
                        // room: 18 and 28 pixels of a 1080p picture.
                        let floor = size.1 as f32 / 1080.;
                        let lines = std::iter::once((&card.label, label, 18.));
                        for (text, expected, low) in
                            lines.chain(card.value.as_ref().map(|text| (text, value, 28.)))
                        {
                            // Places for a line to end are not part of it.
                            let shown = text.buffer.lines[0].text().replace('\u{200b}', "");
                            assert_eq!(shown, expected);
                            assert!(!shown.contains(['…', '⋯']));
                            assert!(text.width <= width - at.px(14.), "{label} {value}");
                            assert!(text.style.size >= low * floor);
                        }
                        // A label without spaces would leave one character on a second line.
                        if language != "en" {
                            assert_eq!(card.label.lines, 1, "{label}");
                        }
                        assert_eq!(width, at.px(112.));
                        assert_eq!(left + width, size.0 as f32 - at.px(16.));
                        let ink = Theme::Dark.palette().ink.0;
                        let accent = Theme::Dark.palette().accent_text.0;
                        let area = Rect::around([left - 40., top - 40., 1e4, height + 80.], size);
                        let mut canvas = Canvas::window(area, size);
                        Piece::Feedback(card).draw(&mut fonts, &mut canvas);
                        // Every glyph and icon pixel stays inside the border.
                        let mut seen = [false; 2];
                        for (n, p) in canvas.rgba.chunks_exact(4).enumerate() {
                            let x = (area.x + n as u32 % area.width) as f32;
                            let y = (area.y + n as u32 / area.width) as f32;
                            for (seen, color) in seen.iter_mut().zip([ink, accent]) {
                                if p[..3] == color {
                                    *seen = true;
                                    assert!(x > left && x + 1. < left + width, "{label} {value}");
                                    assert!(y > top && y + 1. < top + height, "{label} {value}");
                                }
                            }
                        }
                        assert_eq!(seen, [true, !value.is_empty()], "{label} {value}");
                    }
                }
            }
        }
    }

    /// The card of a pause has no end of its own, and is only for the still
    /// picture that stands for it.
    #[test]
    fn the_card_of_a_pause_stays_over_its_still_picture_and_nowhere_else() {
        let pause = json!({"feedback":[{"key":"p","kind":"pause","label":"已暂停","value":"","stays":true}]});
        let hub = Arc::new(Hub::default());
        hub.set(Model::parse(&pause, 1_000).unwrap());
        // Long after any other card would have left.
        let clock = Box::new(|| 3_600_000);
        let view = View::with_clock(hub, Arc::new(|_| None), 640, 360, clock);
        assert!(!view.needed(), "the song");
        view.stands(true);
        assert!(view.needed(), "its pause");
        view.stands(false);
        assert!(!view.needed(), "and the song again");
        for wrong in [json!(false), json!("yes")] {
            let mut other = pause.clone();
            other["feedback"][0]["stays"] = wrong;
            assert!(Model::parse(&other, 1_000).is_err());
        }
    }

    /// Layers are an optimization: every step equals drawing it all at once,
    /// and a reader that only copies the damage holds the same image.
    #[test]
    fn layered_updates_equal_a_full_redraw_and_touch_only_what_changed() {
        const W: u32 = 1280;
        const H: u32 = 720;
        let assets: AssetSource = Arc::new(|_| None);
        let hub = Arc::new(Hub::default());
        let clock = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let ticks = clock.clone();
        let view = View::with_clock(
            hub.clone(),
            assets.clone(),
            W,
            H,
            Box::new(move || ticks.load(std::sync::atomic::Ordering::Relaxed)),
        );
        let toast = |title: &str, expires_at_ms| Toast {
            key: "t".into(),
            label: "新点歌".into(),
            title: title.into(),
            expires_at_ms,
        };
        let entry = |label: &str, value: &str, expires_at_ms| Feedback {
            key: label.into(),
            label: label.into(),
            value: value.into(),
            expires_at_ms,
            ..Feedback::default()
        };
        let long = "とても長いタイトル Very long title 很长的标题".repeat(4);
        let steps = [
            (
                0,
                Some(toast("歌曲 A", 900)),
                vec![entry("音量", "80%", 900)],
                None,
            ),
            // One digit changes, then a second card pushes the first up.
            (
                1,
                Some(toast("歌曲 A", 900)),
                vec![entry("音量", "85%", 900)],
                None,
            ),
            (
                2,
                Some(toast("歌曲 A", 900)),
                vec![entry("音量", "85%", 900), entry("Key shift", "+2", 700)],
                None,
            ),
            // Extending a notice changes no pixel; expiry removes one card.
            (
                3,
                Some(toast("歌曲 A", 950)),
                vec![entry("音量", "85%", 950), entry("Key shift", "+2", 700)],
                None,
            ),
            (
                800,
                Some(toast("歌曲 A", 950)),
                vec![entry("音量", "85%", 950)],
                None,
            ),
            (801, Some(toast(&long, 2000)), vec![], Some(Card::Broken)),
            (
                802,
                None,
                vec![entry("延迟", "-150 ms", 2000)],
                Some(Card::Empty { address: None }),
            ),
            (803, None, vec![], None),
        ];
        let (mut generation, mut held) = (0, vec![0; (W * H * 4) as usize]);
        let mut touched = Vec::new();
        for (now, toast, feedback, card) in steps {
            clock.store(now, std::sync::atomic::Ordering::Relaxed);
            hub.set(Model {
                toast,
                feedback,
                ..Model::default()
            });
            view.set_card(card);
            let before = held.clone();
            view.read(&mut generation, &mut held, W, H, &mut Default::default())
                .unwrap();
            let reference = render(&view.frame(), None, &assets, W, H).unwrap();
            let worst = held
                .iter()
                .zip(&reference)
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            // Only a notice over an opaque card is composed in two steps.
            assert!(worst <= Some(1), "step {now}: {worst:?}");
            let changed = held
                .chunks_exact(4)
                .zip(before.chunks_exact(4))
                .filter(|(a, b)| a != b)
                .count();
            let damage: u64 = view
                .state
                .lock()
                .unwrap()
                .damage
                .iter()
                .map(Rect::area)
                .sum();
            touched.push((changed, damage));
        }
        let frame = u64::from(W * H);
        assert!(touched[1].1 < frame / 50, "one card: {touched:?}");
        assert_eq!(touched[3].0, 0, "an extended notice is not redrawn");
        assert!(touched[4].1 < frame / 20, "one expired card: {touched:?}");
        assert!(held.iter().all(|v| *v == 0), "nothing is left at the end");
    }

    /// The up-next screen fades in, counts down under moving notices and fades
    /// out; copying only the damage gives the picture that copying everything
    /// gives, and at rest it is the plain one.
    #[test]
    fn a_countdown_under_moving_notices_is_the_same_by_regions() {
        const SIZE: (u32, u32) = (640, 360);
        let hub = Arc::new(Hub::default());
        let clock = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let set = |feedback: Vec<Feedback>, toast| {
            hub.set(Model {
                toast,
                feedback,
                ..Model::default()
            });
        };
        let entry = |kind, expires_at_ms| Feedback {
            kind: Some(kind),
            label: "升降调".into(),
            value: "+2".into(),
            expires_at_ms,
            ..Feedback::default()
        };
        let views = [true, false].map(|regional| {
            let ticks = clock.clone();
            let read = move || ticks.load(std::sync::atomic::Ordering::Relaxed);
            let assets: AssetSource = Arc::new(|_| None);
            View::with_clock(hub.clone(), assets, SIZE.0, SIZE.1, Box::new(read))
                .regional(regional)
                .animated()
        });
        let begin = |card: Option<Card>, remaining| {
            for view in &views {
                view.begin_segment(card.clone(), remaining);
            }
        };
        begin(next_card("新曲", 3, "B"), Some(4_000_000));
        let mut held = [(); 2].map(|()| (0, vec![0; (SIZE.0 * SIZE.1 * 4) as usize]));
        let (mut damaged, mut levels) = (0, Vec::new());
        for frame in 0..140 {
            clock.store(frame * 1000 / 30, std::sync::atomic::Ordering::Relaxed);
            match frame {
                3 => set(
                    vec![entry(Icon::Pitch, 1100), entry(Icon::Volume, 1600)],
                    Some(Toast {
                        label: "新点歌".into(),
                        title: "B".into(),
                        expires_at_ms: 4100,
                        ..Toast::default()
                    }),
                ),
                50 => set(vec![], None),
                // The song starts and the screen leaves over it.
                120 => begin(None, None),
                _ => {}
            }
            for (view, (generation, rgba)) in views.iter().zip(&mut held) {
                let known = *generation;
                view.read(generation, rgba, SIZE.0, SIZE.1, &mut Default::default())
                    .unwrap();
                if *generation != known && view.regional && (20..120).contains(&frame) {
                    let state = view.state.lock().unwrap();
                    damaged += state.damage.iter().map(Rect::area).sum::<u64>();
                }
            }
            assert!(held[0] == held[1], "frame {frame}");
            levels.push(alpha(&held[0].1, SIZE.0, 320, 300));
            if frame == 119 {
                let frame = views[0].frame();
                let assets: AssetSource = Arc::new(|_| None);
                let empty = Count {
                    share: 0.,
                    seconds: 0,
                };
                let plain = render(&frame, Some(empty), &assets, SIZE.0, SIZE.1).unwrap();
                let worst = (held[0].1.iter().zip(&plain)).map(|(a, b)| a.abs_diff(*b));
                // Faint shadows round once on the card's own layer and once
                // more when it is composed onto the backdrop.
                assert!(worst.max() <= Some(2));
            }
        }
        // Half a second in, opaque while it counts, half a second out.
        assert!(levels[..14].windows(2).all(|pair| pair[0] < pair[1]));
        assert!(levels[14..120].iter().all(|alpha| *alpha == 255));
        assert!(levels[119..134].windows(2).all(|pair| pair[0] > pair[1]));
        assert!(levels[134..].iter().all(|alpha| *alpha == 0));
        let whole = u64::from(SIZE.0 * SIZE.1);
        assert!(damaged < whole * 2, "{} pictures redrawn", damaged / whole);
    }

    /// Pictures of a failed attempt that nobody saw used to move the notices
    /// and the countdown on: the attempt after it began too late in both.
    #[test]
    fn a_run_that_replaces_an_unseen_one_draws_the_same_pictures() {
        const SIZE: (u32, u32) = (320, 180);
        let hub = Arc::new(Hub::default());
        hub.set(Model {
            feedback: vec![Feedback {
                kind: Some(Icon::Pitch),
                label: "升降调".into(),
                value: "+2".into(),
                expires_at_ms: u64::MAX,
                ..Feedback::default()
            }],
            ..Model::default()
        });
        let assets: AssetSource = Arc::new(|_| None);
        let view = View::with_clock(hub, assets, SIZE.0, SIZE.1, Box::new(|| 100)).animated();
        let run = |again: bool, pictures: usize| -> Vec<Vec<u8>> {
            view.begin(again);
            let (mut generation, mut rgba) = (0, vec![0; (SIZE.0 * SIZE.1 * 4) as usize]);
            (0..pictures)
                .map(|_| {
                    let regions = &mut Default::default();
                    view.read(&mut generation, &mut rgba, SIZE.0, SIZE.1, regions)
                        .unwrap();
                    rgba.clone()
                })
                .collect()
        };
        for (card, remaining) in [
            (next_card("新曲", 3, "B"), Some(4_000_000)),
            // The screen leaves while the lost attempts run.
            (None, None),
        ] {
            view.begin_segment(card, remaining);
            let lost = run(false, 7);
            assert!(lost.windows(2).any(|pair| pair[0] != pair[1]), "it moves");
            assert!(run(true, 3) == lost[..3]);
            let shown = run(true, 45);
            assert!(shown[..7] == lost[..]);
            // The next segment goes on from what was shown.
            let next = run(false, 1);
            assert!(next[0] == *shown.last().unwrap() || remaining.is_some());
        }
    }

    /// The page lets the up-next screen cover the request toast, not the
    /// operation cards.
    #[test]
    fn the_up_next_screen_covers_the_toast_and_not_the_cards() {
        const SIZE: (u32, u32) = (640, 360);
        let picture = |toast: bool, card: bool| {
            let hub = Arc::new(Hub::default());
            hub.set(Model {
                toast: toast.then(|| Toast {
                    title: "B".into(),
                    expires_at_ms: 5000,
                    ..Toast::default()
                }),
                feedback: Vec::from_iter(card.then(|| Feedback {
                    label: "音量".into(),
                    expires_at_ms: 5000,
                    ..Feedback::default()
                })),
                ..Model::default()
            });
            let assets: AssetSource = Arc::new(|_| None);
            let view = View::with_clock(hub, assets, SIZE.0, SIZE.1, Box::new(|| 100));
            view.set_card(next_card("新曲", 3, "B"));
            view.refresh(0).unwrap().unwrap().1
        };
        let plain = picture(false, false);
        assert!(picture(true, false) == plain);
        assert!(picture(false, true) != plain);
    }

    /// HostCastCompositor's half of the contract: a thread that draws when it
    /// can, one texture that starts out empty, and only the patches it is
    /// given. Every picture it draws must show the whole composed overlay.
    mod regional_device {
        use super::*;
        use crate::cast_compositor::{
            CodecCandidate, CodecSide, Compositor, Failure, Request, Source, Unit,
            select::{Candidates, CodecPlatform, CodecStream, Poll, Selecting},
            telemetry::Recorder,
            wire::Patch,
        };
        use std::collections::VecDeque;

        #[derive(Clone)]
        struct Update {
            patches: Vec<(Rect, Vec<u8>)>,
            visible: Vec<Rect>,
            /// Only for checking: what the pictures drawn with it must show.
            whole: Vec<u8>,
        }
        #[derive(Default)]
        pub(super) struct Log {
            pub drawn: u64,
            pub recalled: u64,
            pub updates: u64,
            pub bytes: u64,
            pub bands: u64,
            pub last: Vec<u8>,
        }
        pub(super) struct Device {
            /// Pictures drawn during each poll, over and over.
            pub pace: Vec<usize>,
            pub log: Arc<Mutex<Log>>,
        }
        struct Running {
            size: (u32, u32),
            pace: VecDeque<usize>,
            pending: Option<Update>,
            countdown: Option<Countdown>,
            texture: Vec<u8>,
            visible: Vec<Rect>,
            whole: Vec<u8>,
            frame: i64,
            log: Arc<Mutex<Log>>,
        }
        impl Running {
            fn draw(&mut self) {
                let width = self.size.0;
                if let Some(update) = self.pending.take() {
                    for (rect, pixels) in &update.patches {
                        lay(&mut self.texture, width, *rect, pixels);
                    }
                    (self.visible, self.whole) = (update.visible, update.whole);
                }
                let pts = self.frame * 1_000_000 / 30;
                if let Some(card) = &self.countdown
                    && let Some(index) = card.band_index(pts)
                {
                    lay(&mut self.texture, width, card.area, card.second(index));
                    lay(&mut self.whole, width, card.area, card.second(index));
                }
                // Also where nothing is drawn yet: a later region may cover it.
                assert!(self.texture == self.whole, "stale at {}", self.frame);
                let mut shown = vec![0; self.texture.len()];
                for rect in &self.visible {
                    for y in rect.y..rect.bottom() {
                        let at = (y * width + rect.x) as usize * 4;
                        let line = at..at + rect.width as usize * 4;
                        assert!(shown[line.clone()].iter().all(|v| *v == 0), "drawn twice");
                        shown[line.clone()].copy_from_slice(&self.texture[line]);
                    }
                }
                assert!(shown == self.whole, "picture {}", self.frame);
                self.frame += 1;
                let mut log = self.log.lock().unwrap();
                (log.drawn, log.last) = (log.drawn + 1, shown);
            }
        }
        impl CodecStream for Running {
            fn poll(&mut self, _: std::time::Duration) -> Result<Poll, Failure> {
                let count = self.pace[0];
                self.pace.rotate_left(1);
                (0..count).for_each(|_| self.draw());
                Ok(Poll::Unit(Unit {
                    data: vec![0, 0, 0, 1, 0x67, 100, 0, 40, 0, 0, 0, 1, 0x65, 1],
                    key: true,
                    pts_us: 0,
                    dts_us: 0,
                }))
            }
            fn recall_overlay(&mut self) -> Result<bool, String> {
                let recalled = self.pending.take().is_some();
                self.log.lock().unwrap().recalled += u64::from(recalled);
                Ok(recalled)
            }
            fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String> {
                assert!(self.pending.is_none(), "an undrawn update would be lost");
                // As the Android bridge packs it, and Kotlin unpacks it.
                let patch = Patch::new(&overlay, self.size.0);
                let mut rest = &patch.pixels[..];
                let mut patches = Vec::new();
                for rect in patch.rects.chunks_exact(4) {
                    let [x, y, width, height] = [0, 1, 2, 3].map(|side| rect[side] as u32);
                    let (pixels, after) = rest.split_at((width * height * 4) as usize);
                    let rect = Rect {
                        x,
                        y,
                        width,
                        height,
                    };
                    patches.push((rect, pixels.to_vec()));
                    rest = after;
                }
                assert!(rest.is_empty());
                let mut log = self.log.lock().unwrap();
                log.updates += 1;
                log.bytes += patches.iter().map(|p| p.1.len() as u64).sum::<u64>();
                if let Some(card) = overlay.countdown {
                    log.bands += card.bands.len() as u64;
                    self.countdown = Some(card.clone());
                }
                self.pending = Some(Update {
                    patches,
                    visible: overlay.visible.to_vec(),
                    whole: overlay.rgba.to_vec(),
                });
                Ok(())
            }
        }
        impl CodecPlatform for Device {
            fn name(&self) -> &'static str {
                "model"
            }
            fn candidates(&self, _: &Request) -> Result<Candidates, Failure> {
                let codec = |name: &str| CodecCandidate {
                    name: name.into(),
                    supports_format: true,
                    surface: true,
                    ..Default::default()
                };
                Ok(Candidates {
                    decoders: vec![codec("decoder")],
                    encoders: vec![codec("encoder")],
                })
            }
            fn start(
                &self,
                request: &Request,
                _: Option<&CodecCandidate>,
                _: &CodecCandidate,
                _: i64,
            ) -> Result<Box<dyn CodecStream>, Failure> {
                if self.pace.is_empty() {
                    return Err(Failure::new(
                        crate::cast_compositor::FailureKind::Backend,
                        CodecSide::Pipeline,
                        "no pace",
                    ));
                }
                let size = (request.width, request.height);
                let empty = vec![0; (size.0 * size.1 * 4) as usize];
                Ok(Box::new(Running {
                    size,
                    pace: self.pace.clone().into(),
                    pending: None,
                    countdown: None,
                    texture: empty.clone(),
                    visible: Vec::new(),
                    whole: empty,
                    frame: 0,
                    log: self.log.clone(),
                }))
            }
        }
        /// Plays `pulls` pictures of one segment; `at` runs before each pull.
        pub(super) fn play(
            view: &View,
            pace: &[usize],
            blank: bool,
            pulls: u64,
            mut at: impl FnMut(u64),
        ) -> Log {
            let log = Arc::new(Mutex::new(Log::default()));
            let device = Device {
                pace: pace.to_vec(),
                log: log.clone(),
            };
            let request = Request {
                video: (!blank).then(|| "song.mp4".into()),
                source: if blank { Source::Blank } else { Source::Play },
                start_us: 0,
                end_us: 60_000_000,
                width: view.width,
                height: view.height,
                fps: (30, 1),
                bit_rate: 600_000,
                generation: 1,
            };
            let session = Arc::new(Session::new(Recorder::new(true)));
            let mut stream = Selecting::new(device).open(&request, &session).unwrap();
            let mut known = 0;
            for pull in 0..pulls {
                at(pull);
                known = view.publish(stream.as_mut(), known).unwrap();
                stream.next(&false.into()).unwrap().unwrap();
            }
            drop(stream);
            std::mem::take(&mut *log.lock().unwrap())
        }
    }

    #[test]
    fn counted_labels_follow_the_pages_plural_form() {
        let translations: Value =
            serde_json::from_str(include_str!("../../../../static/i18n.json")).unwrap();
        let text = |language: &str, key: &str, count| {
            let label = translations["languages"][language][key].as_str().unwrap();
            stage::counted(label, count)
        };
        let total = |count| text("en", "player.totalSongs", count);
        assert_eq!([total(1), total(9)], ["Total 1 song", "Total 9 songs"]);
        for language in ["zh", "en", "ja"] {
            for count in [1, 12] {
                let text = text(language, "player.totalSongs", count);
                assert!(!text.contains(['{', '|', '}']), "{language} {text}");
                assert!(text.contains(&count.to_string()), "{language} {text}");
            }
        }
        assert_eq!(stage::counted("{count|open", 2), "{count|open");
    }

    #[test]
    fn a_platform_that_draws_on_its_own_time_never_keeps_or_loses_a_region() {
        const SIZE: (u32, u32) = (640, 360);
        let whole = u64::from(SIZE.0 * SIZE.1 * 4);
        // In step, running ahead and then stalling, and never in step.
        for pace in [
            &[1][..],
            &[6, 0, 0, 0, 0, 0, 1],
            &[0, 0, 0, 3, 0, 1, 0, 2, 0, 0, 1],
        ] {
            for (blank, regional) in [(false, true), (true, true), (false, false)] {
                let hub = Arc::new(Hub::default());
                let clock = Arc::new(std::sync::atomic::AtomicU64::new(0));
                let ticks = clock.clone();
                let read = move || ticks.load(std::sync::atomic::Ordering::Relaxed);
                let assets: AssetSource = Arc::new(|_| None);
                let view = View::with_clock(hub.clone(), assets, SIZE.0, SIZE.1, Box::new(read))
                    .regional(regional)
                    .animated();
                if blank {
                    view.begin_segment(next_card("新曲", 3, "B"), Some(4_000_000));
                }
                let entry = |kind, value: &str, expires_at_ms| Feedback {
                    kind: Some(kind),
                    label: "音量".into(),
                    value: value.into(),
                    expires_at_ms,
                    ..Feedback::default()
                };
                let toast = |title: &str, expires_at_ms| Toast {
                    label: "新点歌".into(),
                    title: title.into(),
                    expires_at_ms,
                    ..Toast::default()
                };
                let log = regional_device::play(&view, pace, blank, 100, |pull| {
                    clock.store(pull * 1000 / 30, std::sync::atomic::Ordering::Relaxed);
                    let model = match pull {
                        5 => (
                            Some(toast("A", 1200)),
                            vec![entry(Icon::Volume, "80%", 900)],
                        ),
                        // A longer title and a second card while both still enter.
                        9 => (
                            Some(toast("A longer title than before", 1200)),
                            vec![
                                entry(Icon::Volume, "85%", 900),
                                entry(Icon::Pitch, "+1", 1500),
                            ],
                        ),
                        _ => return,
                    };
                    hub.set(Model {
                        toast: model.0,
                        feedback: model.1,
                        ..Model::default()
                    });
                });
                let what = format!("{pace:?} blank {blank} regional {regional}");
                assert!(log.drawn > 20, "{what}");
                if pace == [1] {
                    assert_eq!(log.recalled, 0, "{what}");
                } else if regional {
                    assert!(log.recalled > 5, "{what}: {}", log.recalled);
                }
                // Everything has left again; the card or nothing remains.
                assert_eq!(log.last.iter().any(|v| *v != 0), blank, "{what}");
                let first = if blank { whole } else { 0 };
                if regional {
                    // 500 ms in and out is 15 pictures each way for the toast,
                    // which the up-next screen covers. The cards take four for
                    // each of two entries, two exits and one move.
                    let moves = if blank { 15 } else { 30 };
                    assert!(log.updates > moves, "{what} {}", log.updates);
                    assert!(
                        log.bytes < first + 4 * whole,
                        "{what}: {}",
                        log.bytes / whole
                    );
                } else {
                    // Whole images, but only for changes: no motion.
                    assert_eq!(log.bytes, log.updates * whole, "{what}");
                    assert!(log.updates < 8, "{what} {}", log.updates);
                }
                // The schedule travels once, and is the ring alone: all of its
                // pictures are smaller than half a frame.
                assert_eq!(log.bands > 0, blank);
                assert!(log.bands < whole / 2, "{what}: {}", log.bands);
            }
        }
    }

    /// What reached a stream: whether all of it was new, its bytes, and the
    /// share of the frame it calls visible.
    struct Lowered {
        level: OverlayLevel,
        got: Vec<(bool, u64)>,
        image: Vec<u8>,
    }
    impl Stream for Lowered {
        fn next(
            &mut self,
            _: &std::sync::atomic::AtomicBool,
        ) -> Result<Option<crate::cast_compositor::Unit>, crate::cast_compositor::Failure> {
            Ok(None)
        }
        fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String> {
            let visible = overlay.visible.iter().map(Rect::area).sum();
            self.got.push((overlay.damage.is_none(), visible));
            self.image = overlay.rgba.to_vec();
            Ok(())
        }
        fn overlay_level(&self) -> OverlayLevel {
            self.level
        }
    }

    #[test]
    fn a_stream_that_lost_a_part_gets_the_whole_picture_at_once_and_from_then_on() {
        const SIZE: (u32, u32) = (640, 360);
        let whole = u64::from(SIZE.0 * SIZE.1);
        let view = View::new(Arc::default(), Arc::new(|_| None), SIZE.0, SIZE.1).animated();
        let show = |value: &str| {
            view.hub().set(Model {
                feedback: vec![Feedback {
                    value: value.into(),
                    expires_at_ms: u64::MAX,
                    ..Feedback::default()
                }],
                ..Model::default()
            });
        };
        let mut stream = Lowered {
            level: OverlayLevel::Regional,
            got: Vec::new(),
            image: Vec::new(),
        };
        show("80%");
        let mut known = 0;
        for _ in 0..12 {
            known = view.publish(&mut stream, known).unwrap();
        }
        let moving = stream.got.len();
        assert!(moving > 2 && stream.got.iter().all(|got| got.1 < whole));
        // Nothing changed, but the stream says its texture is incomplete.
        stream.level = OverlayLevel::Whole;
        known = view.publish(&mut stream, known).unwrap();
        assert_eq!(stream.got[moving..], [(true, whole)]);
        assert!(stream.image.iter().any(|v| *v != 0), "the notice is there");
        known = view.publish(&mut stream, known).unwrap();
        assert_eq!(stream.got.len(), moving + 1, "once");
        show("85%");
        for _ in 0..6 {
            known = view.publish(&mut stream, known).unwrap();
        }
        assert_eq!(stream.got[moving + 1..], [(true, whole)], "no motion");
    }

    /// Read off the picture by a decoder, in every language and size.
    #[test]
    fn the_idle_stage_shows_a_code_that_opens_the_remote() {
        let translations: Value =
            serde_json::from_str(include_str!("../../../../static/i18n.json")).unwrap();
        for size in [(1280, 720), (1920, 1080), (960, 720)] {
            for language in ["zh", "en", "ja"] {
                let words = &translations["languages"][language];
                let word = |key: &str| words[key].as_str().unwrap().to_owned();
                let labels = Labels {
                    invite: word("player.idleInviteTitle"),
                    invite_hint: word("player.idleInviteHint"),
                    ..Labels::default()
                };
                let url = "http://192.168.100.200:65535/remote";
                let card = Card::Empty {
                    address: Some(url.into()),
                };
                let what = format!("{language} {size:?}");
                let hub = Arc::new(Hub::default());
                hub.set(Model {
                    labels: Some(labels.clone()),
                    ..Model::default()
                });
                let view =
                    View::with_clock(hub, Arc::new(|_| None), size.0, size.1, Box::new(|| 0));
                view.begin_segment(Some(card.clone()), None);
                let picture = view.refresh(0).unwrap().unwrap().1;
                let luma = picture.chunks_exact(4).map(|pixel| pixel[1]).collect();
                let read = rxing::helpers::detect_multiple_in_luma_with_hints(
                    luma,
                    size.0,
                    size.1,
                    &mut Default::default(),
                )
                .unwrap_or_default();
                let read: Vec<_> = read.iter().map(|code| code.getText()).collect();
                assert_eq!(read, [url], "{what}");
                let mut fonts = fonts(&(Arc::new(|_: &str| None) as AssetSource))
                    .unwrap()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let at = Scale::of(size);
                let piece = Piece::of(&mut fonts, &card, &labels, Theme::Dark, at);
                let [x, y, w, h] = piece.area();
                assert!(x >= 0. && y >= 0. && x + w <= size.0 as f32 && y + h <= size.1 as f32);
                let Piece::Invite(invite) = piece else {
                    panic!("an address invites");
                };
                assert!(invite.lines.iter().all(|(line, ..)| !line.cut), "{what}");
            }
        }
    }

    #[test]
    fn the_up_next_screen_keeps_words_whole_and_shows_only_whole_rows() {
        let translations: Value =
            serde_json::from_str(include_str!("../../../../static/i18n.json")).unwrap();
        let mut fonts = fonts(&(Arc::new(|_: &str| None) as AssetSource))
            .unwrap()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let long = "とても長いタイトル Very long title 很长的标题".repeat(6);
        for size in [(1280, 720), (1920, 1080)] {
            let at = Scale::of(size);
            for language in ["zh", "en", "ja"] {
                let words = &translations["languages"][language];
                let word = |key: &str| words[key].as_str().unwrap().to_owned();
                let labels = Labels {
                    next: word("player.upNext"),
                    later: word("player.followingQueue"),
                    later_empty: word("player.followingQueueEmpty"),
                    total: word("player.totalSongs"),
                    ..Labels::default()
                };
                for (title, count) in [("曲", 0), ("曲", 3), ("曲", 8), (long.as_str(), 8)] {
                    let card = Card::Next {
                        next: song(title, title),
                        total_seconds: 5,
                        later: vec![song(title, title); count],
                        songs: 18,
                    };
                    let next = stage::UpNext::new(&mut fonts, &card, &labels, Theme::Dark, at);
                    let what = format!("{language} {count} {size:?}");
                    for text in [&next.heading, &next.later, &next.total] {
                        assert!(!text.cut, "{what}");
                    }
                    assert_eq!(next.primary.title.cut, title.len() > 9, "{what}");
                    assert!(next.primary.title.lines <= 2);
                    assert_eq!(next.rows.is_empty(), count == 0, "{what}");
                    // An empty list says so; the total counts the rest.
                    assert_eq!(next.note.is_some(), count == 0, "{what}");
                    assert!(next.note.as_ref().is_none_or(|(note, _)| !note.cut));
                    // Platforms draw each second over whatever is there, so
                    // no notice may reach the ring, shadow included.
                    let ring = next.band(&mut fonts, size);
                    let text = ["新点歌", long.as_str()];
                    let toast = Notice::Toast(text.map(str::to_owned), Theme::Dark);
                    let card = Notice::Feedback(None, Default::default(), Theme::Dark);
                    for notice in [toast, card] {
                        let area = notice_piece(&mut fonts, &notice, 255, at).area();
                        let area = Rect::around(area, size);
                        assert!(area.intersection(&ring).is_empty(), "{what}");
                    }
                    // Rows do not overlap, and none is drawn into the total.
                    let mut bottom = next.feature()[1] + next.feature()[3];
                    for row in &next.rows {
                        assert!(row.top > bottom, "{what}");
                        bottom = row.top + row.height;
                    }
                    assert!(bottom < next.chip[1] - at.px(10.), "{what}");
                    let whole = if title.len() > 9 { 4 } else { 6 };
                    assert_eq!(next.rows.len(), count.min(whole), "{what}");
                    // Titles of two lines stay clear of their row's edges.
                    let primary = [&next.primary];
                    for row in primary.into_iter().chain(&next.rows) {
                        assert!(
                            row.title.height + 2. * at.px(6.) <= row.height + 0.5,
                            "{what}"
                        );
                    }
                    let mut canvas = Canvas::window(Rect::frame(size), size);
                    next.draw(&mut fonts, &mut canvas);
                    let row = |y: f32| {
                        let at = y.round() as usize * size.0 as usize * 4;
                        &canvas.rgba[at..at + size.0 as usize * 4]
                    };
                    let inked = |y| row(y).iter().any(|v| *v != 0);
                    assert!(!inked(next.chip[1] - 1.), "{what}");
                }
            }
        }
    }

    /// Digits once came from an emoji font: the engine passed over the shipped
    /// file because its own weight is none of ours.
    #[test]
    fn every_weight_draws_text_and_digits_with_the_shipped_font() {
        let mut fonts = fonts(&(Arc::new(|_: &str| None) as AssetSource))
            .unwrap()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let family = fonts.family.clone().expect("the shipped font");
        for weight in paint::WEIGHTS {
            let style = paint::Style::new(20., weight);
            let text = paint::Text::shape(&mut fonts, "-150ms 80% 缓存中 +2 歌い", style, None);
            for run in text.buffer.layout_runs() {
                for glyph in run.glyphs {
                    let face = fonts.system.db().face(glyph.font_id).unwrap();
                    assert_eq!(face.families[0].0, family, "{weight}");
                    assert_eq!((face.weight.0, glyph.font_weight.0), (weight, weight));
                }
            }
        }
    }

    #[test]
    fn parse_bounds_the_view_model() {
        let now = 1_000_000;
        let model = Model::parse(
            &json!({"toast":{"key":"a","label":"新点歌","title":"夜に駆ける","expires_at":now + 4200},
                "feedback":[{"key":"v","kind":"volume","label":"音量","value":"35%","expires_at":now + 2000}],
                "language":"ja","theme":"blue","motion":false}),
            now,
        )
        .unwrap();
        assert_eq!(model.feedback[0].kind, Some(Icon::Volume));
        assert_eq!(
            (model.language, model.theme, model.motion),
            (Some(Han::Japanese), Some(Theme::Blue), Some(false))
        );
        // The look outlives a model that does not mention it.
        let hub = Hub::default();
        hub.set(model.clone());
        hub.set(Model::default());
        assert_eq!((hub.look().theme, hub.look().motion), (Theme::Blue, false));
        assert_eq!(hub.look().language, Han::Japanese);
        assert_eq!(model.toast.as_ref().unwrap().title, "夜に駆ける");
        assert_eq!(model.feedback[0].value, "35%");
        for bad in [
            json!({"toast":{"key":"a","label":"x","title":"t","expires_at":now + 120_000}}),
            json!({"feedback":[{"key":"v","label":"x","value":"1"}]}),
            json!({"feedback":[{},{},{}]}),
            json!({"feedback":[{"key":"v","kind":"zoom","label":"x","value":"1","expires_at":now}]}),
            json!({"language":"fr"}),
            json!({"theme":"sepia"}),
            json!({"motion":"on"}),
            json!({"other":1}),
            json!({"toast":{"key":"a","label":"x","title":"line\nbreak","expires_at":now}}),
            json!({"status":{"item":"a\nb","detail":""}}),
            json!({"status":{"item":"a","detail":"tab\t"}}),
            json!({"status":{"item":"a","detail":"","progress":101}}),
        ] {
            assert!(Model::parse(&bad, now).is_err(), "{bad}");
        }
    }

    #[test]
    fn labels_are_bounded_and_cards_cover_the_frame_under_notices() {
        let now = 1_000_000;
        let model = Model::parse(
            &json!({"labels":{"next":"Up next","countdown":"Starts in {n} s"}}),
            now,
        )
        .unwrap();
        let labels = model.labels.clone().unwrap();
        assert_eq!(labels.next, "Up next");
        assert_eq!(
            labels.empty,
            Labels::default().empty,
            "unset keys keep defaults"
        );
        for bad in [
            json!({"labels":{"other":"x"}}),
            json!({"labels":{"next":"x".repeat(41)}}),
            json!({"labels":"x"}),
        ] {
            assert!(Model::parse(&bad, now).is_err(), "{bad}");
        }
        let hub = Arc::new(Hub::default());
        hub.set(model);
        let view = View::with_clock(
            hub.clone(),
            Arc::new(|_| None),
            320,
            180,
            Box::new(move || now),
        );
        view.set_card(next_card("夜に駆ける", 5, "群青"));
        let (first, card) = view.refresh(0).unwrap().unwrap();
        assert!(
            card.chunks_exact(4).all(|p| p[3] == 255),
            "opaque full frame"
        );
        assert!(
            (card.chunks_exact(4)).any(|p| p[..3] == Theme::Light.palette().ink.0),
            "title glyphs"
        );
        // A new countdown second re-renders; the same card does not.
        assert!(view.refresh(first).unwrap().is_none());
        view.set_card(next_card("夜に駆ける", 4, "群青"));
        let (second, _) = view.refresh(first).unwrap().unwrap();
        assert!(second > first);
        // A song that cannot be shown leaves the frame black but for one line.
        view.set_card(Some(Card::Broken));
        let (third, broken) = view.refresh(second).unwrap().unwrap();
        assert!(alpha(&broken, 320, 160, 172) > 200);
        assert_eq!(alpha(&broken, 320, 160, 90), 0);
        // The page's own words about the cache replace the label, but only
        // those about this song.
        view.set_card(Some(Card::Status {
            item: "one".into(),
            title: "夜に駆ける".into(),
            cache: Cache::Loading,
            detail: None,
            percent: Some(10),
        }));
        let (known, label) = view.refresh(third).unwrap().unwrap();
        let status = |item: &str| json!({"status":{"item":item,"detail":"总计：1.0 MB / 4.0 MB\n画面：1.0 MB","progress":42}});
        let labels = hub.look().labels;
        let publish = |body: &Value| {
            let mut model = Model::parse(body, now).unwrap();
            model.labels = Some(labels.clone());
            hub.set(model);
        };
        publish(&status("another"));
        assert!(view.refresh(known).unwrap().is_none());
        publish(&status("one"));
        let (known, detail) = view.refresh(known).unwrap().unwrap();
        assert_ne!(label, detail);
        publish(&json!({}));
        assert_eq!(view.refresh(known).unwrap().unwrap().1, label);
        // Labels published later replace the earlier ones.
        publish(&json!({}));
        hub.set(Model::parse(&json!({"labels":{"caching":"Caching"}}), now).unwrap());
        assert!(view.refresh(known + 1).unwrap().is_some());
    }

    #[test]
    fn views_render_visible_content_and_expire_it() {
        let hub = Arc::new(Hub::default());
        let now = Arc::new(std::sync::atomic::AtomicU64::new(10_000));
        let clock = now.clone();
        let view = View::with_clock(
            hub.clone(),
            Arc::new(|_| None),
            640,
            360,
            Box::new(move || clock.load(std::sync::atomic::Ordering::SeqCst)),
        );
        assert!(
            view.refresh(0).unwrap().is_none(),
            "starts empty, like the encoder"
        );
        let first = 0;
        hub.set(Model {
            toast: Some(Toast {
                key: "k".into(),
                label: "新点歌".into(),
                title: "夜に駆ける — YOASOBI".into(),
                expires_at_ms: 14_200,
            }),
            feedback: vec![Feedback {
                key: "f".into(),
                label: "变调".into(),
                value: "+2".into(),
                expires_at_ms: 12_000,
                ..Feedback::default()
            }],
            ..Model::default()
        });
        let (second, shown) = view.refresh(first).unwrap().unwrap();
        // Toast card at the top-left, feedback card at the right edge.
        assert!(alpha(&shown, 640, 16, 16) > 150, "toast panel");
        assert!(alpha(&shown, 640, 640 - 30, 150) > 150, "feedback card");
        assert_eq!(alpha(&shown, 640, 320, 300), 0, "video stays clear");
        // Both notices carry dark ink on their light surface.
        let ink = |rows: std::ops::Range<usize>| {
            (shown[rows.start * 640 * 4..rows.end * 640 * 4].chunks_exact(4))
                .any(|p| p[3] > 200 && p[0] < 100)
        };
        assert!(ink(9..34) && ink(122..178), "glyphs");
        now.store(13_000, std::sync::atomic::Ordering::SeqCst);
        let (_, toast_only) = view.refresh(second).unwrap().unwrap();
        assert_eq!(
            alpha(&toast_only, 640, 640 - 30, 150),
            0,
            "feedback expired"
        );
        assert!(alpha(&toast_only, 640, 16, 16) > 150);
        now.store(20_000, std::sync::atomic::Ordering::SeqCst);
        let (_, cleared) = view.refresh(0).unwrap().unwrap();
        assert!(cleared.iter().all(|b| *b == 0));
    }

    /// `tests/cast_stage_browser.test.mjs` reads the same file from the real
    /// page, so neither side can move alone.
    #[test]
    fn the_stage_matches_the_audience_page() {
        let page: Value =
            serde_json::from_str(include_str!("../../../../tests/fixtures/cast_stage.json"))
                .unwrap();
        let number = |v: &Value| v.as_f64().unwrap() as f32;
        let color = |v: &Value| {
            let channel = |n: usize| v[n].as_u64().unwrap() as u8;
            let alpha = v.get(3).map_or(1., number);
            Color([channel(0), channel(1), channel(2)], alpha)
        };
        // CSS lists the topmost shadow first; drawing starts at the bottom.
        let shadows = |v: &Value| -> Vec<paint::Shadow> {
            let outer = v.as_array().unwrap().iter().rev();
            (outer.filter(|s| s["spread"] == 0 && s["inset"] == false))
                .map(|s| paint::Shadow {
                    offset: number(&s["y"]),
                    blur: number(&s["blur"]),
                    color: color(&s["color"]),
                })
                .collect()
        };
        for (name, theme) in [
            ("light", Theme::Light),
            ("dark", Theme::Dark),
            ("blue", Theme::Blue),
        ] {
            assert_eq!(Theme::named(name), Some(theme));
            let sources = page["tokens"][name].as_object().unwrap();
            let (ours, page) = (theme.palette(), &page["themes"][name]);
            let mut traced = vec!["glow", "backdrop", "feature"];
            traced.extend(["feature_shadows", "badge_shadow"]);
            for (key, ours) in [
                ("ink", ours.ink),
                ("muted", ours.muted),
                ("accent", ours.accent),
                ("accent_text", ours.accent_text),
                ("feedback_value", ours.accent_text),
                ("line", ours.line),
                ("surface", ours.surface),
                ("toast", ours.toast),
                ("toast_border", ours.toast_border),
                ("toast_label", ours.toast_label),
                ("toast_label_ink", ours.toast_label_ink),
                ("count", ours.count),
                ("count_track", ours.count_track),
                ("count_progress", ours.count_progress),
                ("feature_border", ours.feature_border),
                ("chip", ours.chip),
                ("chip_ink", ours.chip_ink),
                ("badge", ours.badge),
                ("row", ours.row),
                ("row_border", ours.row_border),
                ("badge_border", ours.badge_border),
                ("pending", ours.muted),
                ("ready", ours.ready),
                ("ready_border", ours.ready_border),
                ("ready_halo", ours.ready_halo),
                ("failed", ours.failed),
                ("failed_halo", ours.failed_halo),
            ] {
                let source = &sources[key];
                assert_eq!(ours, color(&page[key]), "{name} {key} from {source}");
                traced.push(key);
            }
            traced.sort_unstable();
            assert!(sources.keys().eq(traced.iter()), "a color without a source");
            let feature = [&page["feature"][0], &page["feature"][1]].map(color);
            assert_eq!(ours.feature, feature, "{name}");
            assert_eq!(ours.feature_shadows, shadows(&page["feature_shadows"]));
            assert_eq!([ours.badge_shadow], *shadows(&page["badge_shadow"]));
            let (glow, end) = ours.glow;
            assert_eq!(
                (glow, end * 100.),
                (color(&page["glow"]), number(&page["glow"][4]))
            );
            let stops: Vec<_> = (page["backdrop"].as_array().unwrap().iter())
                .map(|stop| {
                    let rgb = [0, 1, 2].map(|n| stop[n].as_u64().unwrap() as u8);
                    (rgb, number(&stop[3]) / 100.)
                })
                .collect();
            assert_eq!(ours.backdrop, stops, "{name}");
        }

        // The empty and cache screens spell their colors out for every theme.
        let status = &page["status"];
        let rgba = |Color(rgb, alpha): Color| {
            let [r, g, b] = rgb;
            match alpha {
                1. => format!("rgb({r}, {g}, {b})"),
                _ => format!("rgba({r}, {g}, {b}, {alpha})"),
            }
        };
        let css = rgba;
        let [center, edge] = theme::STAGE.map(|rgb| css(Color(rgb, 1.)));
        let background = format!("radial-gradient(circle, {center}, {edge} 72%)");
        for (key, ours) in [
            ("background", background.clone()),
            ("empty_background", background),
            ("track", css(theme::TRACK)),
            ("fill", "var(--accent)".to_owned()),
            ("ink", css(theme::STATUS_INK)),
            ("empty_ink", css(theme::STAGE_INK)),
            ("alert_ink", css(theme::ALERT_INK)),
            ("alert_background", css(theme::ALERT)),
            ("alert_border", css(theme::ALERT_BORDER)),
        ] {
            assert_eq!(status[key], ours, "status {key}");
        }

        // Boxes at the size of the reference viewport, to the snapped pixel.
        let size = (
            page["viewport"]["width"].as_u64().unwrap() as u32,
            page["viewport"]["height"].as_u64().unwrap() as u32,
        );
        let at = Scale::of(size);
        let mut fonts = fonts(&(Arc::new(|_: &str| None) as AssetSource))
            .unwrap()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let near = |ours: &[f32], page: &Value, what: &str| {
            for (n, value) in ours.iter().enumerate() {
                let page = page.get(n).map_or(f32::NAN, number);
                assert!(
                    (value - page).abs() <= 0.51,
                    "{what} {n}: {value}, page {page}"
                );
            }
        };
        let kind = |text: &paint::Text, page: &Value, what: &str| {
            let style = &text.style;
            assert!((style.size - number(&page[0])).abs() < 0.01, "{what} size");
            assert_eq!(u64::from(style.weight), page[1].as_u64().unwrap(), "{what}");
            match (style.line, page[2].as_f64()) {
                (Some(ours), Some(page)) => assert!((ours - page as f32).abs() < 0.01, "{what}"),
                (ours, page) => assert_eq!(ours.is_some(), page.is_some(), "{what} line"),
            }
        };
        let toast = stage::Toast::new(&mut fonts, "新点歌", "曲", Theme::Light, at);
        let css = &page["lengths"]["toast"];
        near(
            &[toast.card[0], toast.card[1], toast.card[3], toast.chip[3]],
            &json!([css["x"], css["y"], css["height"], css["chip_height"]]),
            "toast",
        );
        let corners = [
            ("toast", stage::TOAST_RADIUS),
            ("feedback", stage::CARD_RADIUS),
        ];
        for (notice, radius) in corners {
            let css = &page["lengths"][notice]["radius"];
            assert_eq!(*css, format!("{radius}px"), "{notice}");
        }
        kind(&toast.title, &css["title"], "toast title");
        // Its width follows the installed font; the page centers it the same.
        let alert = stage::Alert::new(&mut fonts, "x", at);
        let css = &page["status"]["alert"];
        near(&[alert.card[1], alert.card[3]], css, "alert");
        kind(&alert.text, &page["status"]["alert_text"], "alert text");
        let css = &page["lengths"]["toast"];
        kind(&toast.label, &css["label"], "toast label");
        // Its modules are whole pixels, so the code may be a little smaller.
        let card = Card::Empty {
            address: Some("http://192.0.2.7:8080/remote".into()),
        };
        let piece = Piece::of(&mut fonts, &card, &Labels::default(), Theme::Light, at);
        let Piece::Invite(invite) = piece else {
            panic!("an address invites");
        };
        let idle = &page["invite"];
        let (ours, theirs) = (invite.code[2], number(&idle["code"]));
        assert!(ours <= theirs && ours > theirs * 0.86, "{ours} {theirs}");
        assert_eq!(idle["margin"], 11);
        assert_eq!(idle["wide"], 0.44);
        assert_eq!(idle["radius"], format!("{}px", stage::TOAST_RADIUS));
        let labels = Labels::default();
        let words = json!([
            labels.invite,
            labels.invite_hint,
            "http://192.0.2.7:8080/remote"
        ]);
        assert_eq!(idle["words"], words);
        for ((line, ink, _), key) in invite.lines.iter().zip(["title", "hint", "url"]) {
            kind(line, &idle[key], key);
            assert_eq!(idle["inks"][key], rgba(*ink), "{key}");
        }
        let long = "很长的标题".repeat(40);
        let long = stage::Toast::new(&mut fonts, "新点歌", &long, Theme::Light, at);
        let limit: f32 = (css["max_width"].as_str().unwrap().trim_end_matches("px"))
            .parse()
            .unwrap();
        assert!(long.card[2] <= limit && long.card[2] > limit - 24.);
        let css = &page["lengths"]["feedback"];
        let text = ["音量", "80%"];
        let card = stage::Feedback::new(&mut fonts, Some(Icon::Volume), text, Theme::Light, at);
        near(&card.card, &css["cards"][0], "first card");
        let mut second = card.card;
        second[1] += at.slot();
        near(&second, &css["cards"][1], "second card");
        kind(&card.label, &css["label"], "card label");
        kind(card.value.as_ref().unwrap(), &css["value"], "card value");
        let rows: Vec<Song> = (0..5).map(|_| song("曲", "A")).collect();
        let next = Card::Next {
            next: song("曲", "A"),
            total_seconds: 5,
            later: rows,
            songs: 7,
        };
        let labels = Labels::default();
        let next = stage::UpNext::new(&mut fonts, &next, &labels, Theme::Light, at);
        let css = &page["lengths"]["next"];
        near(&next.circle, &css["circle"], "circle");
        near(&next.feature(), &css["feature"], "next song");
        near(
            &[next.badge_x(&next.rows[0]), next.rows[0].height],
            &json!([css["row_x"], css["row_height"]]),
            "row",
        );
        let tops = [&next.rows[0], &next.rows[1], &next.rows[4]].map(|row| row.top);
        near(&tops, &css["row_y"], "rows");
        assert_eq!(css["radius"], format!("{}px", stage::FEATURE_RADIUS));
        assert_eq!(css["row_radius"], format!("{}px", stage::ROW_RADIUS));
        near(
            &next.columns(&next.primary)[..2],
            &json!([css["title_x"], css["requester_x"]]),
            "columns",
        );
        kind(&next.heading, &css["heading"], "heading");
        kind(&next.primary.title, &css["title"], "next title");
        kind(&next.primary.requester, &css["meta"], "requester");
        kind(&next.later, &css["section"], "later");
        kind(&next.rows[0].title, &css["song"], "song");
        kind(
            next.rows[0].number.as_ref().unwrap(),
            &css["number"],
            "number",
        );
        kind(&next.total, &css["total"], "total");
        for (notice, css) in [
            (
                Notice::Toast(Default::default(), Theme::Light),
                &page["lengths"]["toast"]["motion"],
            ),
            (
                Notice::Feedback(None, Default::default(), Theme::Light),
                &page["lengths"]["feedback"]["motion"],
            ),
        ] {
            let (span, offset) = notice.entry();
            assert_eq!(json!(format!("{}s", span as f32 / 1e6)), css[0]);
            assert_eq!(css[1], "ease");
            assert_eq!(offset.to_vec(), [number(&css[2][0]), number(&css[2][1])]);
        }
    }

    /// Writes the pictures that docs/cast-media-output.md compares with the
    /// Audience page. `BILIKARA_STAGE_STATES` lists `{id, width, height, now,
    /// body, card}`, optionally `frames` to follow a motion, `leave`, the
    /// frame that starts the song after the card, and `then: {frame, body}`.
    /// Every picture is raw premultiplied RGBA in `BILIKARA_STAGE_OUT`, its
    /// panels beside it.
    /// A tool to run by hand, not a check: only with `stage-pictures`.
    #[cfg(feature = "stage-pictures")]
    #[test]
    #[ignore = "writes the pictures of BILIKARA_STAGE_STATES"]
    fn stage_pictures_for_the_page_comparison() {
        let path = |name| std::path::PathBuf::from(std::env::var_os(name).expect(name));
        let list = std::fs::read(path("BILIKARA_STAGE_STATES")).unwrap();
        let list: Vec<Value> = serde_json::from_slice(&list).unwrap();
        let out = path("BILIKARA_STAGE_OUT");
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let number = |v: &Value| v.as_u64().unwrap_or_default();
        let song = |v: &Value| Song {
            item: String::new(),
            title: text(&v["title"]),
            requester: text(&v["requester"]),
            seconds: number(&v["seconds"]) as u32,
            cache: match v["cache"].as_str() {
                Some("ready") => Cache::Ready,
                Some("failed") => Cache::Failed,
                _ => Cache::Pending,
            },
        };
        for entry in list {
            let now = number(&entry["now"]);
            let clock = Arc::new(std::sync::atomic::AtomicU64::new(now));
            let ticks = clock.clone();
            let hub = Arc::new(Hub::default());
            hub.set(Model::parse(&entry["body"], now).unwrap());
            let size = (
                number(&entry["width"]) as u32,
                number(&entry["height"]) as u32,
            );
            let read = move || ticks.load(std::sync::atomic::Ordering::Relaxed);
            let view = View::with_clock(hub, Arc::new(|_| None), size.0, size.1, Box::new(read))
                .animated();
            let card = &entry["card"];
            let left = number(&card["seconds"]) as i64 * 1_000_000 + i64::from(FADE_US);
            let card = match card["kind"].as_str() {
                Some("next") => {
                    let rows = card["rows"].as_array().unwrap();
                    Some(Card::Next {
                        next: song(&card["primary"]),
                        total_seconds: number(&card["duration"]) as u32,
                        later: rows.iter().take(8).map(song).collect(),
                        songs: number(&card["total"]) as usize,
                    })
                }
                Some("empty") => Some(Card::Empty {
                    address: card["address"].as_str().map(str::to_owned),
                }),
                Some("status") => Some(Card::Status {
                    item: text(&card["item"]),
                    title: text(&card["title"]),
                    cache: match card["cache"].as_str() {
                        Some("downloading") => Cache::Loading,
                        Some("failed") => Cache::Failed,
                        _ => Cache::Pending,
                    },
                    detail: None,
                    percent: None,
                }),
                Some("broken") => Some(Card::Broken),
                _ => None,
            };
            view.begin_segment(card, Some(left));
            // One line per blurred panel, in the order of `BmPanel`.
            let write = |name: String, rgba: &[u8]| {
                let state = view.state.lock().unwrap();
                let line = |p: Panel| {
                    let area = p.area.map(|v| v as f32);
                    let rest = [p.corner, p.sigma, p.saturation, p.opacity];
                    let all = area.into_iter().chain(p.bounds).chain(rest);
                    all.map(|v| format!("{v} ")).collect::<String>() + "\n"
                };
                let panels: String = state.layers.panels().map(line).collect();
                std::fs::write(out.join(format!("{name}.panels")), panels).unwrap();
                std::fs::write(out.join(format!("{name}.rgba")), rgba).unwrap();
            };
            let id = entry["id"].as_str().unwrap();
            let frames = number(&entry["frames"]);
            if frames == 0 {
                write(id.to_owned(), &view.refresh(0).unwrap().unwrap().1);
                continue;
            }
            let mut rgba = vec![0; (size.0 * size.1 * 4) as usize];
            let mut generation = 0;
            for frame in 1..=frames {
                if Some(frame) == entry["leave"].as_u64() {
                    view.begin_segment(None, None);
                }
                if Some(frame) == entry["then"]["frame"].as_u64() {
                    let body = &entry["then"]["body"];
                    view.hub().set(Model::parse(body, now).unwrap());
                }
                clock.store(
                    now + frame * 1000 / 30,
                    std::sync::atomic::Ordering::Relaxed,
                );
                let regions = &mut Default::default();
                view.read(&mut generation, &mut rgba, size.0, size.1, regions)
                    .unwrap();
                write(format!("{id}_{frame:03}"), &rgba);
            }
        }
    }
}
