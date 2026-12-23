//! Overlay of the composited cast: the Host page publishes the Audience
//! view-model (display-ready strings and expiry times); this module keeps the
//! latest one and rasterizes what is visible at production time into
//! premultiplied RGBA at the output size. Only content changes re-render.
//! A simulated mirror: same content and placement as the Audience window,
//! not its pixels or animations. A continuous cast also draws full-frame
//! cards (next song, waiting, paused, failed) chosen by its producer, with
//! labels the Host localizes.
use crate::cast_compositor::{
    Countdown, Session, Stream,
    frame::Copy as CopyKind,
    telemetry::{Sample, Stage},
};
use crate::experimental_libav::{
    ProbeError,
    live_audio::{OverlayRegions, OverlaySource},
};
use crate::native_host::{ApiError, AssetSource};
use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap, fontdb,
};
use serde_json::Value;
use std::sync::{Arc, Mutex, OnceLock};

mod layers;
use layers::{Layer, Layers, Rect};

const MAX_FEEDBACK: usize = 2;
/// Card, toast, then the operation cards, bottom to top.
const SLOTS: usize = 2 + MAX_FEEDBACK;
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
}

/// Localized card text. `{n}` and `{name}` are replaced when drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Labels {
    pub next: String,
    pub later: String,
    pub requester: String,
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
            next: "下一首".into(),
            later: "之后".into(),
            requester: "点歌：{name}".into(),
            countdown: "{n} 秒后开始".into(),
            waiting: "等待点歌".into(),
            caching: "正在缓存".into(),
            paused: "已暂停".into(),
            failed: "无法播放".into(),
            finished: "队列已播完".into(),
        }
    }
}
const LABEL_KEYS: [&str; 9] = [
    "next",
    "later",
    "requester",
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
    /// Between songs: the next program and the whole seconds left.
    Next {
        title: Option<String>,
        requester: String,
        seconds: u32,
        later: Vec<String>,
    },
    /// Nothing playable: `caching` names the current song and its percent.
    Waiting { caching: Option<(String, u32)> },
    /// Drawn over the held frame.
    Paused,
    /// The song could not be played; the cast moves on.
    Failed { title: String },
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
    ///   "feedback": [{key,label,value,expires_at}]}`; times are epoch ms.
    pub(crate) fn parse(body: &Value, now_ms: u64) -> Result<Self, ApiError> {
        let object = body
            .as_object()
            .filter(|o| {
                o.keys()
                    .all(|k| k == "toast" || k == "feedback" || k == "labels")
            })
            .ok_or_else(|| ApiError::invalid("Invalid cast overlay"))?;
        let labels = match object.get("labels") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let entries = value
                    .as_object()
                    .filter(|o| o.keys().all(|k| LABEL_KEYS.contains(&k.as_str())))
                    .ok_or_else(|| ApiError::invalid("Invalid cast overlay labels"))?;
                let mut labels = Labels::default();
                for (key, _) in entries {
                    let text = bounded(value, key, 40)?;
                    *match key.as_str() {
                        "next" => &mut labels.next,
                        "later" => &mut labels.later,
                        "requester" => &mut labels.requester,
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
        })
    }
    fn visible(&self, now_ms: u64) -> Model {
        Model {
            labels: None,
            toast: self.toast.clone().filter(|t| t.expires_at_ms > now_ms),
            feedback: self
                .feedback
                .iter()
                .filter(|f| f.expires_at_ms > now_ms)
                .cloned()
                .collect(),
        }
    }
}

/// The Host's latest published model, shared by every composited producer.
#[derive(Default)]
pub(crate) struct Hub {
    model: Mutex<Model>,
    labels: Mutex<Labels>,
}
impl Hub {
    pub(crate) fn set(&self, mut model: Model) {
        if let Some(labels) = model.labels.take() {
            *self.labels.lock().unwrap_or_else(|e| e.into_inner()) = labels;
        }
        *self.model.lock().unwrap_or_else(|e| e.into_inner()) = model;
    }
    fn get(&self) -> Model {
        self.model.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn labels(&self) -> Labels {
        self.labels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Everything one rendered image depends on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Frame {
    model: Model,
    card: Option<Card>,
    labels: Labels,
}

/// What a layer's pixels depend on. Expiry times are not part of it: an
/// extended notice keeps its picture.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Content {
    Card(Box<(Card, Labels)>),
    Toast(String, String),
    /// The last value is the card's place within its first pixel: a card that
    /// moves by whole samples keeps its pixels.
    Feedback(String, String, [u32; 2]),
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
    card: Mutex<Option<Card>>,
    state: Mutex<ViewState>,
}
struct ViewState {
    next_us: Option<i64>,
    countdown: Option<Countdown>,
    slot: i64,
    shown: Option<Frame>,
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
        Self {
            hub: hub.clone(),
            assets,
            width,
            height,
            clock,
            session: None,
            regional: std::env::var_os("BILIKARA_CAST_LAYERS").is_none_or(|v| v != "off"),
            card: Mutex::new(None),
            // Generation 0 is the empty overlay both sides start with.
            state: Mutex::new(ViewState {
                next_us: None,
                countdown: None,
                slot: 0,
                shown: Some(Frame {
                    labels: hub.labels(),
                    ..Frame::default()
                }),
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
    #[cfg(test)]
    pub(super) fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }
    pub(super) fn observed_by(mut self, session: Arc<Session>) -> Self {
        self.session = Some(session);
        self
    }
    /// Retargets restart the blank frame grid at zero, but never move
    /// the session deadline. The first displayed second can be partial.
    pub(super) fn begin_segment(&self, card: Option<Card>, remaining_us: Option<i64>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.slot = 0;
        state.next_us = match (&card, remaining_us) {
            (
                Some(Card::Next {
                    title: Some(_),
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
            labels: self.hub.labels(),
        }
    }
    fn update(&self, state: &mut ViewState) -> Result<(), String> {
        let frame = self.frame();
        if state.shown.as_ref() != Some(&frame) {
            let begun = std::time::Instant::now();
            let next = layers_of(
                &frame,
                &self.assets,
                &state.layers,
                (self.width, self.height),
            )?;
            let damage = state.layers.replace(next);
            state.countdown = state
                .next_us
                .map(|next_us| {
                    let size = (self.width, self.height);
                    render_countdown(&frame, &self.assets, &state.layers, size, next_us)
                })
                .transpose()?;
            if let (Some(session), Some(card)) = (&self.session, &state.countdown) {
                // Each second is drawn in one canvas and kept in the schedule.
                session.recorder.copied(CopyKind::Overlay, card.bands.len());
            }
            state.shown = Some(frame);
            if damage.is_empty() {
                return Ok(());
            }
            state.damage = damage;
            state.generation += 1;
            if let Some(session) = &self.session {
                session.recorder.sample(Sample {
                    stage: Stage::OverlayRaster,
                    // The first image also loads and shapes its glyphs.
                    startup: state.generation == 1,
                    us: u32::try_from(begun.elapsed().as_micros()).unwrap_or(u32::MAX),
                });
            }
        }
        Ok(())
    }
    pub(super) fn publish(&self, stream: &mut dyn Stream, known: u64) -> Result<u64, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.update(&mut state)?;
        if state.generation != known {
            stream.set_overlay(&state.layers.rgba, state.countdown.as_ref())?;
        }
        Ok(state.generation)
    }

    #[cfg(test)]
    /// The current image when it changed since `known`: (generation, RGBA).
    pub(crate) fn refresh(&self, known: u64) -> Result<Option<(u64, Vec<u8>)>, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.update(&mut state)?;
        Ok((state.generation != known).then(|| (state.generation, state.layers.rgba.clone())))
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
        self.update(&mut state)
            .map_err(ProbeError::BackendFailure)?;
        // composite.c calls overlay exactly once per BLANK slot, before
        // avcodec_send_frame. An EAGAIN retries the same prepared picture
        // without another read. Match l2_slot_time's nearest rounding.
        let state = &mut *state;
        let mut band = None;
        if let Some(schedule) = &state.countdown {
            let (num, den) = super::show::FPS;
            let time = |slot: i64| {
                (slot * 1_000_000 * i64::from(den) + i64::from(num / 2)) / i64::from(num)
            };
            band = schedule.band_index(time(state.slot), width);
            if state.slot > 0 && band != schedule.band_index(time(state.slot - 1), width) {
                state.generation += 1;
                state.damage = vec![Rect::around(
                    [0., schedule.top as f32, width as f32, schedule.rows as f32],
                    (width, height),
                )];
            }
            state.slot += 1;
        }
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
            let offset = schedule.top as usize * stride;
            let bytes = schedule.rows as usize * stride;
            copied += bytes;
            rgba[offset..offset + bytes]
                .copy_from_slice(&schedule.bands[band * bytes..(band + 1) * bytes]);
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

struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    family: Option<String>,
}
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

fn fonts(assets: &AssetSource) -> Result<&'static Mutex<Fonts>, String> {
    FONTS
        .get_or_init(|| {
            let mut db = fontdb::Database::new();
            let mut family = None;
            if let Some(data) = bundled_font(assets) {
                let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(data)));
                family = ids
                    .first()
                    .and_then(|id| db.face(*id))
                    .and_then(|face| face.families.first())
                    .map(|(name, _)| name.clone());
            }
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

/// A window of the frame at `left`, `top`, `stride` pixels wide. Drawing
/// always uses frame coordinates.
struct Canvas {
    left: i32,
    top: i32,
    stride: i32,
    width: i32,
    height: i32,
    rgba: Vec<u8>,
}
impl Canvas {
    fn window(rect: Rect, (width, height): (u32, u32)) -> Self {
        Self {
            left: rect.x as i32,
            top: rect.y as i32,
            stride: rect.width as i32,
            width: width as i32,
            height: height as i32,
            rgba: vec![0; rect.area() as usize * 4],
        }
    }
    /// Source-over with a straight-alpha color and coverage in 0..=255.
    fn blend(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: u32) {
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
    /// `rect` is x, y, width, height.
    fn rounded(&mut self, rect: [f32; 4], r: f32, rgb: [u8; 3], alpha: f32) {
        let [x, y, w, h] = rect;
        let (x0, y0) = (x.floor() as i32, y.floor() as i32);
        let (x1, y1) = ((x + w).ceil() as i32, (y + h).ceil() as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                // Signed distance to the rounded rectangle at the pixel center.
                let (cx, cy) = (
                    px as f32 + 0.5 - (x + w / 2.),
                    py as f32 + 0.5 - (y + h / 2.),
                );
                let (qx, qy) = (cx.abs() - (w / 2. - r), cy.abs() - (h / 2. - r));
                let outside = (qx.max(0.).powi(2) + qy.max(0.).powi(2)).sqrt();
                let distance = outside + qx.max(qy).min(0.) - r;
                let coverage = (0.5 - distance).clamp(0., 1.);
                self.blend(px, py, rgb, (coverage * alpha * 255.).round() as u32);
            }
        }
    }
}

struct Text {
    buffer: Buffer,
    width: f32,
    height: f32,
}
fn shape(fonts: &mut Fonts, value: &str, size: f32, weight: u16) -> Text {
    let mut buffer = Buffer::new(&mut fonts.system, Metrics::new(size, size * 1.3));
    buffer.set_size(&mut fonts.system, None, None);
    buffer.set_wrap(&mut fonts.system, Wrap::None);
    let attrs = Attrs::new().weight(Weight(weight));
    let attrs = match &fonts.family {
        Some(name) => attrs.family(Family::Name(name)),
        None => attrs.family(Family::SansSerif),
    };
    buffer.set_text(&mut fonts.system, value, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut fonts.system, false);
    let width = buffer.layout_runs().map(|r| r.line_w).fold(0., f32::max);
    Text {
        buffer,
        width,
        height: size * 1.3,
    }
}

fn text(fonts: &mut Fonts, value: &str, size: f32, weight: u16, max_width: f32) -> Text {
    let mut current = value.trim().to_owned();
    let mut line = shape(fonts, &current, size, weight);
    // Single line; an over-long title ends in an ellipsis.
    while line.width > max_width && !current.is_empty() {
        current.pop();
        line = shape(fonts, &format!("{}…", current.trim_end()), size, weight);
    }
    line
}

const FEEDBACK_SIZE: f32 = 150.;

fn feedback_layout(fonts: &mut Fonts, entry: &Feedback, s: f32) -> (Text, Text, f32) {
    // Feedback carries a complete state or measurement. Fit each line
    // independently, then grow leftward if either hits its readability floor.
    let mut fit = |value: &str, nominal: f32, min: f32, weight| {
        let line = shape(fonts, value, nominal * s, weight);
        let inner = (FEEDBACK_SIZE - 16.) * s;
        if line.width <= inner {
            return line;
        }
        let size = (nominal * inner / line.width).max(min);
        shape(fonts, value, size * s, weight)
    };
    let label = fit(&entry.label, 24., 18., 600);
    let value = fit(&entry.value, 40., 28., 800);
    let width = (FEEDBACK_SIZE * s).max(label.width.max(value.width) + 16. * s);
    (label, value, width)
}
fn draw(fonts: &mut Fonts, canvas: &mut Canvas, text: &Text, x: f32, y: f32, rgb: [u8; 3]) {
    let Fonts { system, cache, .. } = fonts;
    text.buffer.draw(
        system,
        cache,
        Color::rgb(rgb[0], rgb[1], rgb[2]),
        |dx, dy, w, h, color| {
            for py in 0..h as i32 {
                for px in 0..w as i32 {
                    canvas.blend(
                        x.round() as i32 + dx + px,
                        y.round() as i32 + dy + py,
                        rgb,
                        u32::from(color.a()),
                    );
                }
            }
        },
    );
}

const PANEL: [u8; 3] = [18, 18, 24];
const ACCENT: [u8; 3] = [255, 107, 154];
const VALUE: [u8; 3] = [124, 196, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const MUTED: [u8; 3] = [200, 204, 214];

const BACKDROP: [u8; 3] = [12, 12, 18];

fn fill(canvas: &mut Canvas, rgb: [u8; 3]) {
    for p in canvas.rgba.chunks_exact_mut(4) {
        p.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
}

fn draw_countdown(fonts: &mut Fonts, canvas: &mut Canvas, labels: &Labels, seconds: u32, s: f32) {
    let margin = 120. * s;
    let count = text(
        fonts,
        &labels.countdown.replace("{n}", &seconds.to_string()),
        40. * s,
        700,
        canvas.width as f32 - 2. * margin,
    );
    draw(fonts, canvas, &count, margin, 480. * s, VALUE);
}

// Only the countdown line changes once per second. Storing these rows
// instead of up to 30 full 1080p frames also bounds the JNI copy. The notices
// above the card cover it exactly as in the first (full) image.
fn render_countdown(
    frame: &Frame,
    assets: &AssetSource,
    layers: &Layers<Content>,
    (width, height): (u32, u32),
    next_us: i64,
) -> Result<Countdown, String> {
    let Some(Card::Next { seconds, .. }) = &frame.card else {
        return Err("missing countdown card".into());
    };
    let s = height as f32 / 1080.;
    let top = (464. * s).floor() as u32;
    let rows = (560. * s).ceil() as u32 - top;
    let bytes = rows as usize * width as usize * 4;
    let band = Rect {
        x: 0,
        y: top,
        width,
        height: rows,
    };
    let mut canvas = Canvas::window(band, (width, height));
    let mut bands = Vec::with_capacity(bytes * (*seconds - 1) as usize);
    let mut fonts = fonts(assets)?.lock().unwrap_or_else(|e| e.into_inner());
    for n in (1..*seconds).rev() {
        fill(&mut canvas, BACKDROP);
        draw_countdown(&mut fonts, &mut canvas, &frame.labels, n, s);
        layers.cover(&mut canvas.rgba, band, 1);
        bands.extend_from_slice(&canvas.rgba);
    }
    Ok(Countdown {
        next_us,
        top,
        rows,
        bands,
    })
}

fn paused_layout(
    fonts: &mut Fonts,
    labels: &Labels,
    (width, height): (f32, f32),
    s: f32,
) -> (Text, [f32; 4]) {
    let label = text(fonts, &labels.paused, 44. * s, 800, width / 2.);
    let (w, h) = (label.width + 64. * s, label.height + 28. * s);
    (label, [(width - w) / 2., (height - h) / 2., w, h])
}

/// Full-frame cards at 1080p coordinates, scaled by `s`.
fn draw_card(fonts: &mut Fonts, canvas: &mut Canvas, card: &Card, labels: &Labels, s: f32) {
    let width = canvas.width as f32;
    let height = canvas.height as f32;
    let margin = 120. * s;
    let line = width - margin * 2.;
    let centered =
        |fonts: &mut Fonts, canvas: &mut Canvas, value: &str, size: f32, weight, y: f32, rgb| {
            let t = text(fonts, value, size, weight, line);
            draw(fonts, canvas, &t, (width - t.width) / 2., y, rgb);
        };
    match card {
        Card::Paused => {
            let (label, [x, y, w, h]) = paused_layout(fonts, labels, (width, height), s);
            canvas.rounded([x, y, w, h], h / 2., PANEL, 0.82);
            draw(fonts, canvas, &label, x + 32. * s, y + 14. * s, WHITE);
        }
        Card::Next {
            title,
            requester,
            seconds,
            later,
        } => {
            fill(canvas, BACKDROP);
            let Some(title) = title else {
                centered(
                    fonts,
                    canvas,
                    &labels.finished,
                    64. * s,
                    800,
                    height / 2. - 60. * s,
                    WHITE,
                );
                return;
            };
            let pill = text(fonts, &labels.next, 30. * s, 700, line);
            let (pill_w, pill_h) = (pill.width + 36. * s, pill.height + 10. * s);
            canvas.rounded([margin, 200. * s, pill_w, pill_h], pill_h / 2., ACCENT, 1.);
            draw(fonts, canvas, &pill, margin + 18. * s, 205. * s, WHITE);
            let big = text(fonts, title, 76. * s, 800, line);
            draw(fonts, canvas, &big, margin, 290. * s, WHITE);
            if !requester.is_empty() {
                let who = text(
                    fonts,
                    &labels.requester.replace("{name}", requester),
                    36. * s,
                    600,
                    line,
                );
                draw(fonts, canvas, &who, margin, 400. * s, MUTED);
            }
            draw_countdown(fonts, canvas, labels, *seconds, s);
            if !later.is_empty() {
                let head = text(fonts, &labels.later, 30. * s, 600, line);
                draw(fonts, canvas, &head, margin, 640. * s, MUTED);
                for (n, title) in later.iter().take(3).enumerate() {
                    let entry = text(fonts, title, 36. * s, 600, line);
                    draw(
                        fonts,
                        canvas,
                        &entry,
                        margin,
                        700. * s + n as f32 * 64. * s,
                        WHITE,
                    );
                }
            }
        }
        Card::Waiting { caching } => {
            fill(canvas, BACKDROP);
            match caching {
                None => centered(
                    fonts,
                    canvas,
                    &labels.waiting,
                    64. * s,
                    800,
                    height / 2. - 60. * s,
                    WHITE,
                ),
                Some((title, percent)) => {
                    centered(
                        fonts,
                        canvas,
                        &format!("{} {percent}%", labels.caching),
                        44. * s,
                        700,
                        height / 2. - 110. * s,
                        VALUE,
                    );
                    centered(
                        fonts,
                        canvas,
                        title,
                        56. * s,
                        800,
                        height / 2. - 20. * s,
                        WHITE,
                    );
                }
            }
        }
        Card::Failed { title } => {
            fill(canvas, BACKDROP);
            centered(
                fonts,
                canvas,
                &labels.failed,
                44. * s,
                700,
                height / 2. - 110. * s,
                ACCENT,
            );
            centered(
                fonts,
                canvas,
                title,
                56. * s,
                800,
                height / 2. - 20. * s,
                WHITE,
            );
        }
    }
}

struct ToastLayout {
    label: Text,
    title: Text,
    pill: [f32; 4],
    card: [f32; 4],
}
/// Top-left request toast: accent label pill, then the title.
fn toast_layout(fonts: &mut Fonts, toast: &Toast, width: u32, s: f32) -> ToastLayout {
    let label = text(fonts, &toast.label, 22. * s, 700, 300. * s);
    let title_max = width as f32 * 0.5 - label.width - 80. * s;
    let title = text(fonts, &toast.title, 32. * s, 800, title_max.max(60. * s));
    let (x, y, pad) = (32. * s, 32. * s, 18. * s);
    let pill_w = label.width + 24. * s;
    let pill_h = label.height + 6. * s;
    let card_h = title.height.max(pill_h) + pad * 2.;
    let card_w = pad + pill_w + 16. * s + title.width + pad;
    ToastLayout {
        label,
        title,
        pill: [x + pad, y + (card_h - pill_h) / 2., pill_w, pill_h],
        card: [x, y, card_w, card_h],
    }
}
fn draw_toast(fonts: &mut Fonts, canvas: &mut Canvas, layout: &ToastLayout, s: f32) {
    let ToastLayout {
        label,
        title,
        pill: [pill_x, pill_y, pill_w, pill_h],
        card,
    } = layout;
    canvas.rounded(*card, 16. * s, PANEL, 0.82);
    canvas.rounded(
        [*pill_x, *pill_y, *pill_w, *pill_h],
        pill_h / 2.,
        ACCENT,
        1.,
    );
    draw(
        fonts,
        canvas,
        label,
        pill_x + 12. * s,
        pill_y + 3. * s,
        WHITE,
    );
    let title_y = card[1] + (card[3] - title.height) / 2.;
    draw(
        fonts,
        canvas,
        title,
        pill_x + pill_w + 16. * s,
        title_y,
        WHITE,
    );
}

/// The layers of `frame` at the output size, following the Audience window's
/// layout at 1080p. Cards lie under the Host's notices. Slots whose content
/// did not change keep the pixels they already have.
fn layers_of(
    frame: &Frame,
    assets: &AssetSource,
    shown: &Layers<Content>,
    size: (u32, u32),
) -> Result<Vec<Option<Layer<Content>>>, String> {
    let mut next: Vec<Option<Layer<Content>>> = (0..SLOTS).map(|_| None).collect();
    let model = &frame.model;
    if model.toast.is_none() && model.feedback.is_empty() && frame.card.is_none() {
        return Ok(next);
    }
    let mut fonts = fonts(assets)?.lock().unwrap_or_else(|e| e.into_inner());
    let fonts = &mut *fonts;
    let s = size.1 as f32 / 1080.;
    let layer = |key: Content, rect: Rect, canvas: Canvas| Layer {
        key,
        rect,
        pixels: Arc::new(canvas.rgba),
    };
    if let Some(card) = &frame.card {
        let key = Content::Card(Box::new((card.clone(), frame.labels.clone())));
        next[0] = Some(match shown.cached(0, &key) {
            Some(same) => same.clone(),
            None => {
                let rect = match card {
                    Card::Paused => {
                        let frame_size = (size.0 as f32, size.1 as f32);
                        let (_, pill) = paused_layout(fonts, &frame.labels, frame_size, s);
                        Rect::around(pill, size)
                    }
                    _ => Rect::frame(size),
                };
                let mut canvas = Canvas::window(rect, size);
                draw_card(fonts, &mut canvas, card, &frame.labels, s);
                layer(key, rect, canvas)
            }
        });
    }
    if let Some(toast) = &model.toast {
        let key = Content::Toast(toast.label.clone(), toast.title.clone());
        next[1] = Some(match shown.cached(1, &key) {
            Some(same) => same.clone(),
            None => {
                let layout = toast_layout(fonts, toast, size.0, s);
                let rect = Rect::around(layout.card, size);
                let mut canvas = Canvas::window(rect, size);
                draw_toast(fonts, &mut canvas, &layout, s);
                layer(key, rect, canvas)
            }
        });
    }
    let count = model.feedback.len().min(MAX_FEEDBACK);
    for (n, entry) in model.feedback.iter().take(count).enumerate() {
        let layout = feedback_place(fonts, entry, (n, count), size, s);
        let rect = Rect::around(layout.card, size);
        let phase = [
            (layout.card[0] - rect.x as f32).to_bits(),
            (layout.card[1] - rect.y as f32).to_bits(),
        ];
        let key = Content::Feedback(entry.label.clone(), entry.value.clone(), phase);
        // The same card moves to another slot when its neighbour expires.
        let cached = (2..SLOTS).find_map(|slot| shown.cached(slot, &key));
        next[2 + n] = Some(match cached {
            Some(same) => Layer {
                rect,
                ..same.clone()
            },
            None => {
                let mut canvas = Canvas::window(rect, size);
                draw_feedback_card(fonts, &mut canvas, &layout, s);
                layer(key, rect, canvas)
            }
        });
    }
    Ok(next)
}

struct FeedbackPlace {
    label: Text,
    value: Text,
    card: [f32; 4],
}
/// The `n`th of `count` right-edge operation cards, stacked around the
/// vertical center.
fn feedback_place(
    fonts: &mut Fonts,
    entry: &Feedback,
    (n, count): (usize, usize),
    (width, height): (u32, u32),
    s: f32,
) -> FeedbackPlace {
    let size = FEEDBACK_SIZE * s;
    let gap = 8. * s;
    let count = count as f32;
    let top = height as f32 / 2. - (count * size + (count - 1.) * gap) / 2.;
    let (label, value, card_width) = feedback_layout(fonts, entry, s);
    let x = width as f32 - 24. * s - card_width;
    FeedbackPlace {
        label,
        value,
        card: [x, top + n as f32 * (size + gap), card_width, size],
    }
}
fn draw_feedback_card(fonts: &mut Fonts, canvas: &mut Canvas, place: &FeedbackPlace, s: f32) {
    let FeedbackPlace { label, value, card } = place;
    let [x, y, width, _] = *card;
    canvas.rounded(*card, 22. * s, PANEL, 0.82);
    let center = |text: &Text| x + (width - text.width) / 2.;
    draw(fonts, canvas, label, center(label), y + 28. * s, MUTED);
    draw(fonts, canvas, value, center(value), y + 74. * s, VALUE);
}
/// All operation cards onto a canvas that already holds what is below them.
#[cfg(test)]
fn draw_feedback(fonts: &mut Fonts, canvas: &mut Canvas, entries: &[Feedback], s: f32) {
    let count = entries.len().min(MAX_FEEDBACK);
    let size = (canvas.width as u32, canvas.height as u32);
    for (n, entry) in entries.iter().take(count).enumerate() {
        let place = feedback_place(fonts, entry, (n, count), size, s);
        draw_feedback_card(fonts, canvas, &place, s);
    }
}

/// Everything drawn onto one canvas at once: the reference for the layers.
#[cfg(test)]
fn render(frame: &Frame, assets: &AssetSource, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let model = &frame.model;
    let mut canvas = Canvas::window(Rect::frame((width, height)), (width, height));
    let mut fonts = fonts(assets)?.lock().unwrap_or_else(|e| e.into_inner());
    let s = height as f32 / 1080.;
    if let Some(card) = &frame.card {
        draw_card(&mut fonts, &mut canvas, card, &frame.labels, s);
    }
    if let Some(toast) = &model.toast {
        let layout = toast_layout(&mut fonts, toast, width, s);
        draw_toast(&mut fonts, &mut canvas, &layout, s);
    }
    draw_feedback(&mut fonts, &mut canvas, &model.feedback, s);
    Ok(canvas.rgba)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            fn set_overlay(&mut self, rgba: &[u8], card: Option<&Countdown>) -> Result<(), String> {
                self.first = rgba.to_vec();
                self.schedule = card.cloned();
                Ok(())
            }

            fn next(&mut self, _: &std::sync::atomic::AtomicBool) -> Result<Option<Unit>, Failure> {
                while self.queue.len() <= 36 && self.drawn < 91 {
                    let pts = self.drawn * 1_000_000 / 30;
                    let mut pixels = self.first.clone();
                    if let Some(card) = &self.schedule
                        && let Some(index) = card.band_index(pts, W)
                    {
                        let size = (W * card.rows * 4) as usize;
                        let start = (W * card.top * 4) as usize;
                        pixels[start..start + size]
                            .copy_from_slice(&card.bands[index * size..(index + 1) * size]);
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
        let card = |seconds| {
            Some(Card::Next {
                title: Some("新曲".into()),
                requester: "A".into(),
                seconds,
                later: vec!["B".into()],
            })
        };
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
        let ids = db.load_font_source(fontdb::Source::Binary(Arc::new(
            std::fs::read(path).unwrap(),
        )));
        let family = db.face(ids[0]).unwrap().families[0].0.clone();
        let mut fonts = Fonts {
            system: FontSystem::new_with_locale_and_db("zh-CN".into(), db),
            cache: SwashCache::new(),
            family: Some(family),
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
                    let entry = Feedback {
                        label: label.as_str().unwrap().into(),
                        value: value.into(),
                        ..Feedback::default()
                    };
                    for height in [720, 1080] {
                        let s = height as f32 / 1080.;
                        let (label, number, width) = feedback_layout(&mut fonts, &entry, s);
                        for (text, expected, floor) in
                            [(&label, entry.label.as_str(), 18.), (&number, value, 28.)]
                        {
                            assert_eq!(text.buffer.lines[0].text(), expected);
                            assert!(!text.buffer.lines[0].text().contains(['…', '⋯']));
                            assert!(text.width + 16. * s <= width);
                            assert!(text.height >= floor * s * 1.3);
                        }
                        if language == "ja" && kind == "delay-lock" {
                            assert!(width > FEEDBACK_SIZE * s);
                        }
                        // Render a narrow crop of the real right edge. Check
                        // glyph pixels (brighter than the dark panel) too.
                        let mut canvas = Canvas {
                            left: 0,
                            stride: 400,
                            top: 0,
                            width: 400,
                            height: height as i32,
                            rgba: vec![0; 400 * height as usize * 4],
                        };
                        draw_feedback(&mut fonts, &mut canvas, std::slice::from_ref(&entry), s);
                        let rgba = canvas.rgba;
                        let right = 400. - 24. * s;
                        let left = right - width;
                        let middle = height / 2;
                        assert!(left > 0.);
                        assert!(alpha(&rgba, 400, right as u32 - 2, middle) > 150);
                        assert_eq!(alpha(&rgba, 400, right as u32 + 1, middle), 0);
                        let mut ink = [false; 2];
                        for y in middle - 90..middle + 90 {
                            for x in 0..400 {
                                if rgba[((y * 400 + x) * 4 + 2) as usize] > 32 {
                                    assert!((x as f32) > left && (x as f32) < right, "{entry:?}");
                                    assert!((y.abs_diff(middle) as f32) < 75. * s, "{entry:?}");
                                    ink[usize::from(y >= middle)] = true;
                                }
                            }
                        }
                        assert!(ink[0] && (value.is_empty() || ink[1]), "{entry:?}");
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
                labels: None,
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

    #[test]
    fn parse_bounds_the_view_model() {
        let now = 1_000_000;
        let model = Model::parse(
            &json!({"toast":{"key":"a","label":"新点歌","title":"夜に駆ける","expires_at":now + 4200},
                "feedback":[{"key":"v","label":"音量","value":"35%","expires_at":now + 2000}]}),
            now,
        )
        .unwrap();
        assert_eq!(model.toast.as_ref().unwrap().title, "夜に駆ける");
        assert_eq!(model.feedback[0].value, "35%");
        for bad in [
            json!({"toast":{"key":"a","label":"x","title":"t","expires_at":now + 120_000}}),
            json!({"feedback":[{"key":"v","label":"x","value":"1"}]}),
            json!({"feedback":[{},{},{}]}),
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
        view.set_card(Some(Card::Next {
            title: Some("夜に駆ける".into()),
            requester: "A".into(),
            seconds: 5,
            later: vec!["群青".into()],
        }));
        let (first, card) = view.refresh(0).unwrap().unwrap();
        assert!(
            card.chunks_exact(4).all(|p| p[3] == 255),
            "opaque full frame"
        );
        assert!(
            card.chunks_exact(4)
                .any(|p| p[0] > 240 && p[1] > 240 && p[2] > 240),
            "title glyphs"
        );
        // A new countdown second re-renders; the same card does not.
        assert!(view.refresh(first).unwrap().is_none());
        view.set_card(Some(Card::Next {
            title: Some("夜に駆ける".into()),
            requester: "A".into(),
            seconds: 4,
            later: vec!["群青".into()],
        }));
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
            }],
            labels: None,
        });
        let (second, shown) = view.refresh(first).unwrap().unwrap();
        // Toast card at the top-left, feedback card at the right edge.
        assert!(alpha(&shown, 640, 16, 16) > 150, "toast panel");
        assert!(alpha(&shown, 640, 640 - 30, 180) > 150, "feedback card");
        assert_eq!(alpha(&shown, 640, 320, 300), 0, "video stays clear");
        // Glyphs differ from the flat panel color.
        let panel = &shown[((16 * 640 + 16) * 4) as usize..][..3];
        assert!(
            shown
                .chunks_exact(4)
                .any(|p| p[3] > 200 && p[0] > 240 && p[1] > 240 && p[0] != panel[0])
        );
        now.store(13_000, std::sync::atomic::Ordering::SeqCst);
        let (_, toast_only) = view.refresh(second).unwrap().unwrap();
        assert_eq!(
            alpha(&toast_only, 640, 640 - 30, 180),
            0,
            "feedback expired"
        );
        assert!(alpha(&toast_only, 640, 16, 16) > 150);
        now.store(20_000, std::sync::atomic::Ordering::SeqCst);
        let (_, cleared) = view.refresh(0).unwrap().unwrap();
        assert!(cleared.iter().all(|b| *b == 0));
    }
}
