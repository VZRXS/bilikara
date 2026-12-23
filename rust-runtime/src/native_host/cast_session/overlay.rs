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
    Countdown, Overlay, Session, Stream,
    frame::Copy as CopyKind,
    telemetry::{Sample, Stage},
};
use crate::experimental_libav::{
    ProbeError,
    live_audio::{OverlayRegions, OverlaySource},
};
use crate::native_host::{ApiError, AssetSource};
use cosmic_text::{FontSystem, SwashCache, fontdb};
use serde_json::Value;
use std::sync::{Arc, Mutex, OnceLock};

mod layers;
mod motion;
mod paint;
mod stage;
mod theme;
use layers::{Layer, Layers, Rect};
use motion::{Notice, Notices, Sprite};
use paint::{Canvas, Fonts};
use stage::{Backdrop, Icon, Piece, Scale};
pub(crate) use stage::{Cache, Song};
use theme::Theme;

const MAX_FEEDBACK: usize = 2;
/// Backdrop, card, toast, then the operation cards, bottom to top.
const SLOTS: usize = NOTICES + 1 + MAX_FEEDBACK;
const NOTICES: usize = 2;
const BUNDLED_FONT: &str = "fonts/SourceHanSans-VF.ttf";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Toast {
    pub key: String,
    pub label: String,
    pub title: String,
    pub expires_at_ms: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Feedback {
    pub key: String,
    /// Its picture and category; absent draws text only.
    pub kind: Option<Icon>,
    pub label: String,
    pub value: String,
    pub expires_at_ms: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Model {
    pub toast: Option<Toast>,
    pub feedback: Vec<Feedback>,
    /// Card labels in the Host's language; absent keeps the previous ones.
    pub labels: Option<Labels>,
    /// The Host's theme and motion preference; absent keeps them too.
    pub theme: Option<Theme>,
    pub motion: Option<bool>,
}

/// Localized card text. `{n}` and `{count}` are replaced when drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Labels {
    pub next: String,
    pub later: String,
    pub later_empty: String,
    pub remaining: String,
    pub total: String,
    pub countdown: String,
    pub waiting: String,
    pub caching: String,
    pub paused: String,
    pub failed: String,
    pub finished: String,
}
impl Default for Labels {
    fn default() -> Self {
        Self {
            next: "即将播放".into(),
            later: "后续点歌列表".into(),
            later_empty: "后续点歌列表暂时为空".into(),
            remaining: "还有 {count} 首点歌等待中".into(),
            total: "共 {count} 首".into(),
            countdown: "{n}s".into(),
            waiting: "等待点歌".into(),
            caching: "缓存中".into(),
            paused: "已暂停".into(),
            failed: "无法播放".into(),
            finished: "队列已播完".into(),
        }
    }
}
const LABEL_KEYS: [&str; 11] = [
    "next",
    "later",
    "later_empty",
    "remaining",
    "total",
    "countdown",
    "waiting",
    "caching",
    "paused",
    "failed",
    "finished",
];

/// A full-frame (or, for `Paused`, centered) card of a continuous cast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Card {
    /// Between songs: the next program, the whole seconds left of the total,
    /// the songs after it, how many `more` wait and all `songs` together.
    Next {
        next: Option<Song>,
        seconds: u32,
        total_seconds: u32,
        later: Vec<Song>,
        more: usize,
        songs: usize,
    },
    /// Nothing playable: `caching` names the current song and its percent.
    Waiting { caching: Option<(String, u32)> },
    /// Drawn over the held frame.
    Paused,
    /// The song could not be played; the cast moves on.
    Failed { title: String },
    /// The countdown is over and this song starts as soon as the Host is ready.
    Coming { title: String },
}

fn bounded(value: &Value, field: &str, max: usize) -> Result<String, ApiError> {
    let text = value[field]
        .as_str()
        .ok_or_else(|| ApiError::invalid("Invalid cast overlay"))?;
    if text.chars().count() > max || text.chars().any(char::is_control) {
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
    ///   "feedback": [{key,kind,label,value,expires_at}], "labels": {...},
    ///   "theme": "light"|"dark"|"blue", "motion": bool}`; times are epoch ms.
    pub(crate) fn parse(body: &Value, now_ms: u64) -> Result<Self, ApiError> {
        let object = body
            .as_object()
            .filter(|o| {
                o.keys().all(|k| {
                    ["toast", "feedback", "labels", "theme", "motion"].contains(&k.as_str())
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
                    let long = matches!(key.as_str(), "later_empty" | "remaining");
                    let text = bounded(value, key, if long { 80 } else { 40 })?;
                    *match key.as_str() {
                        "next" => &mut labels.next,
                        "later" => &mut labels.later,
                        "later_empty" => &mut labels.later_empty,
                        "remaining" => &mut labels.remaining,
                        "total" => &mut labels.total,
                        "countdown" => &mut labels.countdown,
                        "waiting" => &mut labels.waiting,
                        "caching" => &mut labels.caching,
                        "paused" => &mut labels.paused,
                        "failed" => &mut labels.failed,
                        _ => &mut labels.finished,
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
                        expires_at_ms: expiry(f, now_ms)?,
                    })
                })
                .collect::<Result<_, ApiError>>()?,
            _ => return Err(ApiError::invalid("Invalid cast overlay")),
        };
        Ok(Self {
            toast,
            feedback,
            labels,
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
            ..Model::default()
        }
    }
}

/// What outlives one model: the Host's language, theme and motion.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Look {
    labels: Labels,
    theme: Theme,
    motion: bool,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            labels: Labels::default(),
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
    Notice(Notice),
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
    card: Mutex<Option<Card>>,
    state: Mutex<ViewState>,
}
struct ViewState {
    next_us: Option<i64>,
    countdown: Option<Countdown>,
    /// Not handed to a platform stream yet.
    countdown_new: bool,
    slot: i64,
    /// Output time per picture, in microseconds.
    frame_us: u32,
    shown: Option<Frame>,
    notices: Notices,
    generation: u64,
    /// The rectangles in which this generation differs from the last one.
    damage: Vec<Rect>,
    layers: Layers<Content>,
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
            card: Mutex::new(None),
            // Generation 0 is the empty overlay both sides start with.
            state: Mutex::new(ViewState {
                next_us: None,
                countdown: None,
                countdown_new: false,
                slot: 0,
                frame_us: 1_000_000 * den / num,
                shown: Some(Frame {
                    look: hub.look(),
                    ..Frame::default()
                }),
                notices: Notices::default(),
                generation: 0,
                damage: Vec::new(),
                layers: Layers::new((width, height), SLOTS),
            }),
        }
    }
    #[cfg(test)]
    pub(super) fn regional(mut self, regional: bool) -> Self {
        self.regional = regional;
        self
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
        self.update(&mut state, None).unwrap();
        state.countdown.as_ref().expect("a countdown").area
    }
    /// The output time between two pictures of the coming segment.
    pub(super) fn set_frame_time(&self, frame_us: u32) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.frame_us = frame_us;
    }
    /// Retargets restart the blank frame grid at zero, but never move
    /// the session deadline. The first displayed second can be partial.
    pub(super) fn begin_segment(&self, card: Option<Card>, remaining_us: Option<i64>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.slot = 0;
        state.next_us = match (&card, remaining_us) {
            (
                Some(Card::Next {
                    next: Some(_),
                    seconds,
                    ..
                }),
                Some(remaining),
            ) if *seconds > 1 => Some(remaining - i64::from(seconds - 1) * 1_000_000),
            _ => None,
        };
        if state.countdown.take().is_some() || state.next_us.is_some() {
            state.shown = None;
        }
        self.set_card(card);
    }

    /// Replaces the producer's card; drawn under the Host's notices.
    pub(crate) fn set_card(&self, card: Option<Card>) {
        *self.card.lock().unwrap_or_else(|e| e.into_inner()) = card;
    }
    fn frame(&self) -> Frame {
        Frame {
            model: self.hub.get().visible((self.clock)()),
            card: self.card.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            look: self.hub.look(),
        }
    }
    /// Follows the Host and takes one `step` of output time. Returns where the
    /// image changed.
    fn update(&self, state: &mut ViewState, step: Option<u32>) -> Result<Vec<Rect>, String> {
        let frame = self.frame();
        let same = state.shown.as_ref() == Some(&frame);
        if same && !state.notices.moving() {
            return Ok(Vec::new());
        }
        let begun = std::time::Instant::now();
        let step = step.filter(|_| self.animated && frame.look.motion);
        state.notices.direct(&frame.model, frame.look.theme, step);
        let size = (self.width, self.height);
        let next = layers_of(
            &frame,
            &self.assets,
            &state.layers,
            &mut state.notices,
            size,
        )?;
        let damage = state.layers.replace(next);
        let kept = |old: &Frame| (&old.card, &old.look) == (&frame.card, &frame.look);
        if !state.shown.as_ref().is_some_and(kept) {
            state.countdown = state
                .next_us
                .map(|next_us| render_countdown(&frame, &self.assets, &state.layers, size, next_us))
                .transpose()?;
            if let (Some(session), Some(card)) = (&self.session, &state.countdown) {
                // Each second is drawn in one canvas and kept in the schedule.
                session.recorder.copied(CopyKind::Overlay, card.bands.len());
            }
            state.countdown_new = true;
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
    /// Called once per picture a platform stream returns, so notices move in
    /// output time there too. They do not when every step would send a whole
    /// image. `known` is 0 for a stream that has none yet.
    pub(super) fn publish(&self, stream: &mut dyn Stream, known: u64) -> Result<u64, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let step = self.regional.then_some(state.frame_us);
        let damage = self.update(&mut state, step)?;
        state.changed(damage);
        if state.generation != known {
            let whole = [Rect::frame((self.width, self.height))];
            let visible = match self.regional {
                true => state.layers.visible(),
                false => whole.to_vec(),
            };
            let damage = match known {
                0 => None,
                _ if !self.regional => None,
                _ if known + 1 == state.generation => Some(&state.damage[..]),
                _ => Some(&whole[..]),
            };
            let renewed = known == 0 || state.countdown_new;
            stream.set_overlay(Overlay {
                rgba: &state.layers.rgba,
                damage,
                visible: &visible,
                countdown: state.countdown.as_ref().filter(|_| renewed),
            })?;
            state.countdown_new = false;
        }
        Ok(state.generation)
    }

    #[cfg(test)]
    /// The current image when it changed since `known`: (generation, RGBA).
    pub(crate) fn refresh(&self, known: u64) -> Result<Option<(u64, Vec<u8>)>, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let damage = self.update(&mut state, None)?;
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
        let step = state.frame_us;
        let mut damage = self
            .update(&mut state, Some(step))
            .map_err(ProbeError::BackendFailure)?;
        let state = &mut *state;
        let mut band = None;
        if let Some(schedule) = &state.countdown {
            // Match l2_slot_time's nearest rounding.
            let (num, den) = super::show::FPS;
            let time = |slot: i64| {
                (slot * 1_000_000 * i64::from(den) + i64::from(num / 2)) / i64::from(num)
            };
            band = schedule.band_index(time(state.slot));
            if state.slot > 0 && band != schedule.band_index(time(state.slot - 1)) {
                damage.push(schedule.area);
                damage = layers::disjoint(damage);
            }
            state.slot += 1;
        }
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
        if let (Some(schedule), Some(band)) = (&state.countdown, band) {
            let area = schedule.area;
            let row = area.width as usize * 4;
            let mut picture = schedule.second(band).to_vec();
            copied += picture.len();
            state.layers.cover(&mut picture, area, NOTICES);
            for (y, line) in (area.y as usize..).zip(picture.chunks_exact(row)) {
                let at = y * stride + area.x as usize * 4;
                rgba[at..at + row].copy_from_slice(line);
            }
        }
        if let Some(session) = &self.session {
            session.recorder.copied(CopyKind::Overlay, copied);
        }
        if self.regional {
            let wire = |r: &Rect| [r.x, r.y, r.width, r.height];
            *regions = OverlayRegions::new(damage.iter().map(wire), visible.iter().map(wire));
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
fn load_weights(db: &mut fontdb::Database, data: Vec<u8>) -> Option<String> {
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
            // iOS uses the same bundled font as its Host WebView. fontdb's
            // Unix system search does not know the iOS system font paths.
            #[cfg(target_os = "android")]
            db.load_fonts_dir("/system/fonts");
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            db.load_system_fonts();
            if db.is_empty() {
                return Err("No font for the cast overlay".into());
            }
            Ok(Mutex::new(Fonts {
                system: FontSystem::new_with_locale_and_db("zh-CN".into(), db),
                cache: SwashCache::new(),
                family,
            }))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Loads the fonts off the producer thread; the first notice then draws
/// without stalling a frame (Android scans /system/fonts once).
pub(crate) fn prewarm(assets: AssetSource) {
    std::thread::spawn(move || {
        let _ = fonts(&assets);
    });
}

// Only the countdown's ring changes once per second. Storing it instead of
// up to 30 full 1080p frames also bounds the JNI copy.
fn render_countdown(
    frame: &Frame,
    assets: &AssetSource,
    layers: &Layers<Content>,
    size: (u32, u32),
    next_us: i64,
) -> Result<Countdown, String> {
    let mut fonts = fonts(assets)?.lock().unwrap_or_else(|e| e.into_inner());
    let fonts = &mut *fonts;
    let (Some(card), look) = (&frame.card, &frame.look) else {
        return Err("missing countdown card".into());
    };
    let piece = Piece::of(fonts, card, &look.labels, look.theme, Scale::of(size));
    let (Card::Next { seconds, .. }, Piece::Next(piece)) = (card, piece) else {
        return Err("missing countdown card".into());
    };
    let band = piece.band(fonts, size);
    let mut bands = Vec::with_capacity(band.area() as usize * 4 * (*seconds - 1) as usize);
    let mut canvas = Canvas::window(band, size);
    // The backdrop alone; the head is all that stands on it there.
    layers.part(&mut canvas.rgba, band, 0..1);
    let backdrop = canvas.rgba.clone();
    for n in (1..*seconds).rev() {
        canvas.rgba.copy_from_slice(&backdrop);
        let mut head = Canvas::window(band, size);
        piece.draw_head(fonts, &mut head, n);
        layers::over(&mut canvas.rgba, &head.rgba);
        bands.extend_from_slice(&canvas.rgba);
    }
    Ok(Countdown {
        next_us,
        area: band,
        bands,
    })
}

/// A notice laid out in the first slot.
fn notice_piece(fonts: &mut Fonts, notice: &Notice, at: Scale) -> Piece {
    match notice {
        Notice::Toast([label, title], theme) => {
            Piece::Toast(stage::Toast::new(fonts, label, title, *theme, at))
        }
        Notice::Feedback(icon, [label, value], theme) => Piece::Feedback(stage::Feedback::new(
            fonts,
            *icon,
            [label, value],
            *theme,
            at,
        )),
    }
}

/// The layers of `frame` at the output size. Cards lie under the Host's
/// notices. Whatever did not change keeps the pixels it already has.
fn layers_of(
    frame: &Frame,
    assets: &AssetSource,
    shown: &Layers<Content>,
    notices: &mut Notices,
    size: (u32, u32),
) -> Result<Vec<Option<Layer<Content>>>, String> {
    let mut next: Vec<Option<Layer<Content>>> = (0..SLOTS).map(|_| None).collect();
    if frame.card.is_none() && notices.toast.is_none() && notices.cards.is_empty() {
        return Ok(next);
    }
    let mut fonts = fonts(assets)?.lock().unwrap_or_else(|e| e.into_inner());
    let fonts = &mut *fonts;
    let at = Scale::of(size);
    let raster = |fonts: &mut Fonts, piece: &Piece| {
        let rect = Rect::around(piece.area(), size);
        let mut canvas = Canvas::window(rect, size);
        piece.draw(fonts, &mut canvas);
        let pixels = Arc::new(canvas.rgba);
        Sprite { rect, pixels }
    };
    if let Some(card) = &frame.card {
        let look = &frame.look;
        if let Some(backdrop) = Backdrop::of(card, look.theme) {
            let key = Content::Backdrop(backdrop);
            next[0] = Some(match shown.cached(0, &key) {
                Some(same) => same.clone(),
                None => {
                    let rect = Rect::frame(size);
                    let mut canvas = Canvas::window(rect, size);
                    backdrop.draw(&mut canvas);
                    let pixels = Arc::new(canvas.rgba);
                    Layer { key, rect, pixels }
                }
            });
        }
        let key = Content::Card(Box::new((card.clone(), look.labels.clone(), look.theme)));
        next[1] = Some(match shown.cached(1, &key) {
            Some(same) => same.clone(),
            None => {
                let piece = Piece::of(fonts, card, &look.labels, look.theme, at);
                let Sprite { rect, pixels } = raster(fonts, &piece);
                Layer { key, rect, pixels }
            }
        });
    }
    let mut place = |actor: &mut motion::Actor| {
        if actor.sprite.is_none() {
            let piece = notice_piece(fonts, &actor.notice, at);
            actor.sprite = Some(raster(fonts, &piece));
        }
        let key = Content::Notice(actor.notice.clone());
        actor.layer(key, at.px(1.), at.slot(), size)
    };
    next[NOTICES] = notices.toast.as_mut().and_then(&mut place);
    let cards = notices.cards.iter_mut().filter_map(place);
    for (slot, card) in next[NOTICES + 1..].iter_mut().zip(cards) {
        *slot = Some(card);
    }
    Ok(next)
}

/// Everything drawn onto one canvas at once, at rest: the reference for the
/// layers.
#[cfg(test)]
fn render(frame: &Frame, assets: &AssetSource, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let size = (width, height);
    let (model, look, at) = (&frame.model, &frame.look, Scale::of(size));
    let mut canvas = Canvas::window(Rect::frame(size), size);
    let mut fonts = fonts(assets)?.lock().unwrap_or_else(|e| e.into_inner());
    let fonts = &mut *fonts;
    if let Some(card) = &frame.card {
        if let Some(backdrop) = Backdrop::of(card, look.theme) {
            backdrop.draw(&mut canvas);
        }
        Piece::of(fonts, card, &look.labels, look.theme, at).draw(fonts, &mut canvas);
    }
    if let Some(toast) = &model.toast {
        let notice = Notice::Toast([toast.label.clone(), toast.title.clone()], look.theme);
        notice_piece(fonts, &notice, at).draw(fonts, &mut canvas);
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
            title: title.into(),
            requester: requester.into(),
            seconds: 261,
            cache: Cache::Ready,
        }
    }
    /// `next`, requested by A, with one song after it.
    fn next_card(next: &str, seconds: u32, later: &str) -> Option<Card> {
        Some(Card::Next {
            next: Some(song(next, "A")),
            seconds,
            total_seconds: 5,
            later: vec![song(later, "")],
            more: 0,
            songs: 2,
        })
    }

    #[test]
    fn countdown_pixels_follow_draw_pts_through_36_frames_of_encoder_delay() {
        use crate::cast_compositor::{Failure, Unit};
        use std::collections::VecDeque;
        const W: u32 = 320;
        const H: u32 = 180;
        // Simulate a GL producer 1.2 seconds ahead of its output. Identify
        // each number by the complete rendered picture, not the model.
        struct Delayed {
            expected: Vec<Vec<u8>>,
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
                while self.queue.len() <= 36 && self.drawn < 91 {
                    let pts = self.drawn * 1_000_000 / 30;
                    let mut pixels = self.first.clone();
                    if let Some(card) = &self.schedule
                        && let Some(index) = card.band_index(pts)
                    {
                        lay(&mut pixels, W, card.area, card.second(index));
                    }
                    let number = self
                        .expected
                        .iter()
                        .position(|image| image == &pixels)
                        .expect("valid countdown image")
                        + 1;
                    self.queue.push_back(Unit {
                        pts_us: pts,
                        dts_us: pts,
                        key: self.drawn == 0,
                        data: vec![number as u8],
                    });
                    self.drawn += 1;
                }
                Ok(self.queue.pop_front())
            }
        }
        let hub = Arc::new(Hub::default());
        hub.set(Model {
            feedback: vec![Feedback {
                label: "音量".into(),
                value: "80%".into(),
                expires_at_ms: 5000,
                ..Feedback::default()
            }],
            ..Model::default()
        });
        let view = View::with_clock(hub, Arc::new(|_| None), W, H, Box::new(|| 100));
        let card = |seconds| next_card("新曲", seconds, "B");
        let expected: Vec<_> = (1..=3)
            .map(|n| {
                view.set_card(card(n));
                view.refresh(0).unwrap().unwrap().1
            })
            .collect();
        assert!(expected[0] != expected[1] && expected[1] != expected[2]);
        let mut encoder = Delayed {
            expected,
            first: vec![],
            schedule: None,
            drawn: 0,
            queue: VecDeque::new(),
        };
        view.begin_segment(card(3), Some(3_000_000));
        let mut known = 0;
        let mut generation = 0;
        let mut rgba = vec![0; (W * H * 4) as usize];
        let mut counts = [0; 3];
        for frame in 0..91 {
            known = view.publish(&mut encoder, known).unwrap();
            let unit = encoder.next(&false.into()).unwrap().unwrap();
            let pts = frame * 1_000_000 / 30;
            assert_eq!(unit.pts_us, pts);
            let number = match pts {
                ..1_000_000 => 3,
                1_000_000..2_000_000 => 2,
                _ => 1,
            };
            assert_eq!(unit.data, [number as u8], "external frame {frame}");
            view.read(&mut generation, &mut rgba, W, H, &mut Default::default())
                .unwrap();
            assert!(rgba == encoder.expected[number - 1], "libav frame {frame}");
            counts[3 - number] += 1;
        }
        assert_eq!(counts, [30, 30, 31]); // includes the drain frame at 3 s
        // A retarget with just 1.4 s left starts at 2 and changes at 400 ms.
        view.begin_segment(card(2), Some(1_400_000));
        generation = 0;
        for frame in 0..=12 {
            view.read(&mut generation, &mut rgba, W, H, &mut Default::default())
                .unwrap();
            assert!(
                rgba == encoder.expected[usize::from(frame < 12)],
                "retarget frame {frame}"
            );
        }
        view.begin_segment(card(1), Some(250_000));
        view.read(&mut generation, &mut rgba, W, H, &mut Default::default())
            .unwrap();
        assert!(rgba == encoder.expected[0]);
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
            family,
        };
        for language in ["zh", "en", "ja"] {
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
                            assert_eq!(text.buffer.lines[0].text(), expected);
                            assert!(!text.buffer.lines[0].text().contains(['…', '⋯']));
                            assert!(text.width <= width - at.px(14.), "{label} {value}");
                            assert!(text.style.size >= low * floor);
                        }
                        // The longest label takes a second line, not a wider card.
                        if language == "ja" && kind == Some(Icon::DelayLock) {
                            assert_eq!(card.label.lines, 2);
                        }
                        assert_eq!(width, at.px(112.));
                        assert_eq!(left + width, size.0 as f32 - at.px(16.));
                        let ink = Theme::Dark.palette().ink.0;
                        let accent = Theme::Dark.palette().accent.0;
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
            (801, Some(toast(&long, 2000)), vec![], Some(Card::Paused)),
            (
                802,
                None,
                vec![entry("延迟", "-150 ms", 2000)],
                Some(Card::Waiting { caching: None }),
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
            let reference = render(&view.frame(), &assets, W, H).unwrap();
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

    /// Seconds change and notices move at once; copying only the damage gives
    /// the picture that copying everything gives, and the picture at rest is
    /// the plain one.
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
        for view in &views {
            view.begin_segment(next_card("新曲", 3, "B"), Some(3_000_000));
        }
        let mut held = [(); 2].map(|()| (0, vec![0; (SIZE.0 * SIZE.1 * 4) as usize]));
        let mut damaged = 0;
        for frame in 0..90 {
            clock.store(frame * 1000 / 30, std::sync::atomic::Ordering::Relaxed);
            match frame {
                // The toast is above the ring's rows but its shadow is not,
                // and fades while the first second ends.
                10 => set(
                    vec![entry(Icon::Pitch, 1100), entry(Icon::Volume, 1600)],
                    Some(Toast {
                        label: "新点歌".into(),
                        title: "B".into(),
                        expires_at_ms: 1100,
                        ..Toast::default()
                    }),
                ),
                50 => set(vec![], None),
                _ => {}
            }
            for (view, (generation, rgba)) in views.iter().zip(&mut held) {
                let known = *generation;
                view.read(generation, rgba, SIZE.0, SIZE.1, &mut Default::default())
                    .unwrap();
                if *generation != known && view.regional && known > 0 {
                    let state = view.state.lock().unwrap();
                    damaged += state.damage.iter().map(Rect::area).sum::<u64>();
                }
            }
            assert!(held[0] == held[1], "frame {frame}");
            if frame == 89 {
                view_at_rest(&views[0], 1, &held[0].1);
            }
        }
        let whole = u64::from(SIZE.0 * SIZE.1);
        assert!(damaged < whole * 8, "{} frames redrawn", damaged / whole);
    }
    /// `rgba` is what drawing the card for `seconds` at once gives.
    fn view_at_rest(view: &View, seconds: u32, rgba: &[u8]) {
        let mut frame = view.frame();
        if let Some(Card::Next { seconds: left, .. }) = &mut frame.card {
            *left = seconds;
        }
        let assets: AssetSource = Arc::new(|_| None);
        let plain = render(&frame, &assets, view.width, view.height).unwrap();
        let worst = rgba.iter().zip(&plain).map(|(a, b)| a.abs_diff(*b)).max();
        // Faint shadows round once on the card's own layer and once more when
        // it is composed onto the backdrop.
        assert!(worst <= Some(2), "{worst:?}");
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
                    view.begin_segment(next_card("新曲", 3, "B"), Some(3_000_000));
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
                    // and the first card leaves between the two.
                    assert!(log.updates > 30, "notices move: {what} {}", log.updates);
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
                // The schedule travels once, and is the ring alone.
                assert_eq!(log.bands > 0, blank);
                assert!(log.bands < whole / 8, "{what}: {}", log.bands);
            }
        }
    }

    #[test]
    fn the_up_next_screen_keeps_words_whole_and_shows_only_complete_rows() {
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
                    remaining: word("player.remainingQueue"),
                    total: word("player.totalSongs"),
                    ..Labels::default()
                };
                for (title, count) in [("曲", 0), ("曲", 1), ("曲", 5), (long.as_str(), 5)] {
                    let card = Card::Next {
                        next: Some(song(title, title)),
                        seconds: 5,
                        total_seconds: 5,
                        later: vec![song(title, title); count],
                        more: 12,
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
                    // An empty list says so; five rows leave no room to count
                    // the rest, which the total still does.
                    assert_eq!(next.note.is_some(), count < 5, "{what}");
                    assert!(next.note.as_ref().is_none_or(|(note, _)| !note.cut));
                    // Platforms draw each second over whatever is there, so
                    // no notice may reach the ring, shadow included.
                    let ring = next.band(&mut fonts, size);
                    let text = ["新点歌", long.as_str()];
                    let toast = Notice::Toast(text.map(str::to_owned), Theme::Dark);
                    let card = Notice::Feedback(None, Default::default(), Theme::Dark);
                    for notice in [toast, card] {
                        let area = notice_piece(&mut fonts, &notice, at).area();
                        let area = Rect::around(area, size);
                        assert!(area.intersection(&ring).is_empty(), "{what}");
                    }
                    // Rows neither overlap nor reach the total below them.
                    let mut bottom = next.feature()[1] + next.feature()[3];
                    for row in &next.rows {
                        assert!(row.top > bottom, "{what}");
                        bottom = row.top + row.height;
                    }
                    assert!(bottom < next.chip[1], "{what}");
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
                "theme":"blue","motion":false}),
            now,
        )
        .unwrap();
        assert_eq!(model.feedback[0].kind, Some(Icon::Volume));
        assert_eq!(
            (model.theme, model.motion),
            (Some(Theme::Blue), Some(false))
        );
        // The look outlives a model that does not mention it.
        let hub = Hub::default();
        hub.set(model.clone());
        hub.set(Model::default());
        assert_eq!((hub.look().theme, hub.look().motion), (Theme::Blue, false));
        assert_eq!(model.toast.as_ref().unwrap().title, "夜に駆ける");
        assert_eq!(model.feedback[0].value, "35%");
        for bad in [
            json!({"toast":{"key":"a","label":"x","title":"t","expires_at":now + 120_000}}),
            json!({"feedback":[{"key":"v","label":"x","value":"1"}]}),
            json!({"feedback":[{},{},{}]}),
            json!({"feedback":[{"key":"v","kind":"zoom","label":"x","value":"1","expires_at":now}]}),
            json!({"theme":"sepia"}),
            json!({"motion":"on"}),
            json!({"other":1}),
            json!({"toast":{"key":"a","label":"x","title":"line\nbreak","expires_at":now}}),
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
            labels.paused,
            Labels::default().paused,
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
        // The pause badge leaves the held picture visible around it.
        view.set_card(Some(Card::Paused));
        let (_, paused) = view.refresh(second).unwrap().unwrap();
        assert!(alpha(&paused, 320, 160, 90) > 150);
        assert_eq!(alpha(&paused, 320, 10, 10), 0);
        // Labels published later replace the earlier ones.
        hub.set(Model::parse(&json!({"labels":{"paused":"Pause"}}), now).unwrap());
        assert!(view.refresh(0).unwrap().is_some());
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
            traced.extend(["feature_shadows", "count_shadow", "badge_shadow"]);
            for (key, ours) in [
                ("ink", ours.ink),
                ("muted", ours.muted),
                ("accent", ours.accent),
                ("accent_text", ours.accent_text),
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
            assert_eq!([ours.count_shadow], *shadows(&page["count_shadow"]));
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
        let css = |Color(rgb, alpha): Color| {
            let [r, g, b] = rgb;
            match alpha {
                1. => format!("rgb({r}, {g}, {b})"),
                _ => format!("rgba({r}, {g}, {b}, {alpha})"),
            }
        };
        let [center, edge] = theme::STAGE.map(|rgb| css(Color(rgb, 1.)));
        let background = format!("radial-gradient(circle, {center}, {edge} 72%)");
        for (key, ours) in [
            ("background", background.clone()),
            ("empty_background", background),
            ("track", css(theme::TRACK)),
            ("fill", "var(--accent)".to_owned()),
            ("ink", css(theme::STATUS_INK)),
            ("empty_ink", css(theme::STAGE_INK)),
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
        kind(&toast.label, &css["label"], "toast label");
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
            next: Some(song("曲", "A")),
            seconds: 5,
            total_seconds: 5,
            later: rows,
            more: 0,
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

    /// Writes the pictures that docs/purek-media-output.md compares with the
    /// Audience page. `BILIKARA_STAGE_STATES` lists `{id, width, height, now,
    /// body, card}`, optionally `frames` to follow a motion; every picture is
    /// raw premultiplied RGBA in `BILIKARA_STAGE_OUT`.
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
            view.set_card(match card["kind"].as_str() {
                Some("next") => {
                    let rows = card["rows"].as_array().unwrap();
                    Some(Card::Next {
                        next: card.get("primary").map(song),
                        seconds: number(&card["seconds"]) as u32,
                        total_seconds: number(&card["duration"]) as u32,
                        later: rows.iter().take(5).map(song).collect(),
                        more: rows.len().saturating_sub(5),
                        songs: number(&card["total"]) as usize,
                    })
                }
                Some("paused") => Some(Card::Paused),
                Some("waiting") => Some(Card::Waiting { caching: None }),
                Some("caching") => Some(Card::Waiting {
                    caching: Some((text(&card["title"]), number(&card["percent"]) as u32)),
                }),
                Some("failed") => Some(Card::Failed {
                    title: text(&card["title"]),
                }),
                Some("coming") => Some(Card::Coming {
                    title: text(&card["title"]),
                }),
                _ => None,
            });
            let write = |name: String, rgba: &[u8]| {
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
