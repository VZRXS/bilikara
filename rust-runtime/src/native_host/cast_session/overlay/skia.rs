//! Draws scenes with Skia on the platform's GL context. Every Skia type stays
//! in this file. The platform owns the context, draws the video and presents;
//! this code adds the overlay between the two and leaves the state of the
//! context as the platform's own drawing expects it.
use super::paint::{Color, Fonts, Shadow};
use super::scene::{Moment, Op, Panel, Placed, Scene, Screen, Software, pixels};
use super::{FONTS, Rect, SCREEN};
use crate::cast_compositor::wire::Patch;
use crate::cast_compositor::{OverlayFault, OverlayLevel, Session};
use bilikara_rust::overlay_ladder::SKIA_API_LEVEL;
use skia_safe::gpu::{self, DirectContext, Mipmapped, SurfaceOrigin, backend_textures, gl};
use skia_safe::{
    AlphaType, BlurStyle, Canvas, ClipOp, Color4f, ColorType, Data, FilterMode, Image, ImageInfo,
    MaskFilter, Matrix, Paint, PaintStyle, RRect, RuntimeEffect, SamplingOptions, Shader, Surface,
    TileMode, gradient, images,
};
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// Where the producer of one stream leaves its newest scene for the thread
/// that draws. Replacing one that was never drawn loses nothing.
pub struct Board {
    id: i64,
    session: Arc<Session>,
    scene: Mutex<Option<Arc<Scene>>>,
    /// Pictures until a simulated failure; negative without one.
    fault: AtomicI64,
}
static BOARDS: Mutex<Vec<Weak<Board>>> = Mutex::new(Vec::new());
impl Board {
    pub(crate) fn new(session: Arc<Session>) -> Arc<Self> {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let board = Arc::new(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            session,
            scene: Mutex::default(),
            fault: AtomicI64::new(-1),
        });
        let mut boards = BOARDS.lock().unwrap_or_else(|e| e.into_inner());
        boards.retain(|board| board.strong_count() > 0);
        boards.push(Arc::downgrade(&board));
        board
    }
    pub fn id(&self) -> i64 {
        self.id
    }
    pub fn find(id: i64) -> Option<Arc<Self>> {
        let boards = BOARDS.lock().unwrap_or_else(|e| e.into_inner());
        boards.iter().filter_map(Weak::upgrade).find(|b| b.id == id)
    }
    pub(super) fn put(&self, scene: Arc<Scene>) {
        *self.scene.lock().unwrap_or_else(|e| e.into_inner()) = Some(scene);
    }
    fn scene(&self) -> Option<Arc<Scene>> {
        (self.scene.lock().unwrap_or_else(|e| e.into_inner())).clone()
    }

    /// For device tests without a Host: a sample picture on a board of its own.
    pub fn sample(size: (u32, u32)) -> Result<Arc<Self>, String> {
        let session = Session::new(Default::default());
        session.begin_at(OverlayLevel::Skia);
        let board = Self::new(Arc::new(session));
        let fonts = super::fonts(&(Arc::new(|_: &str| None) as crate::native_host::AssetSource))?;
        board.put(Arc::new(Scene::sample(size, fonts)));
        Ok(board)
    }
    /// The drawing of the picture after `pictures` more fails half-way.
    pub fn fail_after(&self, pictures: u32) {
        self.fault.store(pictures.into(), Ordering::Relaxed);
    }
    pub fn level(&self) -> OverlayLevel {
        self.session.overlay_level()
    }
    fn failing(&self) -> bool {
        let count = |n: i64| (n >= 0).then(|| n - 1);
        self.fault
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, count)
            == Ok(0)
    }
}

/// The decoded picture as the platform draws it.
pub struct Video {
    /// `GL_TEXTURE_EXTERNAL_OES`.
    pub texture: u32,
    /// `SurfaceTexture.getTransformMatrix`: column by column.
    pub transform: [f32; 16],
    /// Where it lies in the output: x, y, width, height from the top left.
    pub fit: [i32; 4],
}

type Load<'a> = &'a dyn Fn(&CStr) -> *const c_void;

/// Draws the scenes of one board. Lives on the thread whose GL context is
/// current, for as long as that context.
pub struct Drawer {
    board: Arc<Board>,
    level: OverlayLevel,
    painter: Option<Painter>,
    software: Option<Software>,
    /// Of the picture that is being drawn.
    scene: Option<Arc<Scene>>,
}
impl Drawer {
    /// `load` finds the functions of the current context, whose framebuffer 0
    /// takes the pictures. `system` is the API level.
    pub fn open(board: Arc<Board>, load: Load, size: (u32, u32), system: i32) -> Self {
        Self::onto(board, load, size, system, 0)
    }
    fn onto(
        board: Arc<Board>,
        load: Load,
        size: (u32, u32),
        system: i32,
        framebuffer: u32,
    ) -> Self {
        let level = board.level();
        let mut drawer = Self {
            board,
            level,
            painter: None,
            software: None,
            scene: None,
        };
        if level != OverlayLevel::Skia {
            // An attempt before this one already left it.
        } else if system < SKIA_API_LEVEL {
            drawer.step_down(OverlayFault::SystemVersion, None);
        } else {
            match Painter::open(load, size, framebuffer) {
                Ok(painter) => drawer.painter = Some(painter),
                Err(lacks) => {
                    drawer.step_down(OverlayFault::Initialization, Some(lacks));
                }
            }
        }
        drawer
    }
    fn step_down(&mut self, fault: OverlayFault, lacks: Option<&'static str>) -> bool {
        if let Some(painter) = self.painter.take() {
            painter.close();
        }
        let next = self.board.session.overlay_fault(self.level, fault, lacks);
        self.level = next.unwrap_or(self.level);
        next.is_some()
    }

    /// Before the platform draws the picture at `pts_us`. True when `draw` has
    /// to follow it; the blurred parts of the video are ready then.
    pub fn prepare(&mut self, pts_us: i64, video: Option<&Video>) -> bool {
        self.scene = self.board.scene();
        let (Some(painter), Some(scene)) = (&mut self.painter, &self.scene) else {
            return false;
        };
        if !scene.visible(pts_us) {
            return false;
        }
        let ready = painter.begin(&scene.panels(pts_us), video);
        if ready.is_err() {
            self.step_down(OverlayFault::Draw, None);
        }
        ready.is_ok()
    }
    /// Over the video. False when the picture has to be drawn again without
    /// Skia, which may have drawn a part of it.
    pub fn draw(&mut self, pts_us: i64) -> bool {
        let (Some(painter), Some(scene)) = (&mut self.painter, &self.scene) else {
            return false;
        };
        let drawn = painter.draw(scene, pts_us);
        if drawn.is_err() || self.board.failing() {
            self.step_down(OverlayFault::Draw, None);
            return false;
        }
        true
    }
    /// Below Skia: what the platform has to upload for the prepared picture.
    pub fn patch(&mut self, pts_us: i64) -> Option<Patch<'static>> {
        if self.level == OverlayLevel::Skia {
            return None;
        }
        let scene = self.scene.as_ref()?;
        let software = (self.software).get_or_insert_with(|| Software::new(scene.size));
        software.patch(scene, pts_us, self.level == OverlayLevel::Whole)
    }
    /// True when another patch of the same picture may still work.
    pub fn upload_failed(&mut self) -> bool {
        self.software = None;
        self.step_down(OverlayFault::Upload, None)
    }
    /// After a panic: Skia is in an unknown state and only left alone.
    pub fn broken(&mut self) {
        let state = self.painter.take().map(|painter| painter.state);
        if let Some(state) = state {
            state.restore();
        }
        self.step_down(OverlayFault::Draw, None);
    }
    /// While the context is still current. Dropping it instead leaves the
    /// context alone, for one that is gone.
    pub fn close(mut self) {
        if let Some(painter) = self.painter.take() {
            painter.close();
        }
    }
}

const TEXTURE_EXTERNAL_OES: u32 = 0x8D65;
const RGB8: u32 = 0x8051;
const RGBA8: u32 = 0x8058;
/// Backdrops and texts of a full card at 1080p fit; Skia frees the oldest.
const CACHE_BYTES: usize = 48 << 20;
/// CSS defines the blur of a shadow as twice the standard deviation.
const SHADOW_SIGMA: f32 = 0.5;

fn tint(Color([r, g, b], alpha): Color) -> Color4f {
    let [r, g, b] = [r, g, b].map(|v| f32::from(v) / 255.);
    Color4f::new(r, g, b, alpha)
}
fn fill(color: Color) -> Paint {
    let mut paint = Paint::new(tint(color), None);
    paint.set_anti_alias(true);
    paint
}
fn rect([x, y, w, h]: [f32; 4]) -> skia_safe::Rect {
    skia_safe::Rect::from_xywh(x, y, w, h)
}
fn rounded(area: [f32; 4], r: f32) -> RRect {
    RRect::new_rect_xy(rect(area), r, r)
}
fn sides(area: Rect) -> [f32; 4] {
    [area.x, area.y, area.width, area.height].map(|side| side as f32)
}
fn rgba(size: (u32, u32), alpha: AlphaType) -> ImageInfo {
    stored(ColorType::RGBA8888, size, alpha)
}
fn stored(color: ColorType, (width, height): (u32, u32), alpha: AlphaType) -> ImageInfo {
    let size = (width as i32, height as i32);
    ImageInfo::new(size, color, alpha, None)
}
/// The backdrop filter of `BmPanel` (media-libav/probe.h) in two passes. The
/// first blurs along the rows; the second blurs along the columns while it
/// mixes the result into the picture, so that at most one of them is rounded.
struct Backdrop {
    sigma: f32,
    rows: RuntimeEffect,
    mixed: RuntimeEffect,
}
impl Backdrop {
    fn new(sigma: f32) -> Option<Self> {
        let rows = format!(
            "{}half4 main(float2 at) {{ return half4(blurred(at), 1); }}",
            gaussian(sigma, "float2(d, 0)")
        );
        // BT.709 luma: what is left of it after the saturation acts on the
        // chroma alone.
        let mixed = format!(
            "{}uniform float4 box; uniform float corner, saturation, opacity;
            half4 main(float2 at) {{
                float2 q = abs(at - box.xy - box.zw / 2) - box.zw / 2 + corner;
                float outside = length(max(q, 0)) + min(max(q.x, q.y), 0) - corner;
                float cover = saturate(0.5 - outside) * opacity;
                float3 color = blurred(at);
                float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
                color = saturate(luma + (color - luma) * saturation);
                return half4(color * cover, cover);
            }}",
            gaussian(sigma, "float2(0, d)")
        );
        let compiled = |source: String| RuntimeEffect::make_for_shader(source, None).ok();
        Some(Self {
            sigma,
            rows: compiled(rows)?,
            mixed: compiled(mixed)?,
        })
    }
}
/// SkSL of a Gaussian that reaches three standard deviations. The bilinear
/// filter reads two neighbors at once, with the share of either.
fn gaussian(sigma: f32, step: &str) -> String {
    let weight = |k: u32| match k {
        0 => 1.,
        k => (-f64::from(k * k) / (2. * f64::from(sigma).powi(2))).exp(),
    };
    let reach = (3. * sigma).ceil() as u32;
    let sum: f64 = weight(0) + 2. * (1..=reach).map(weight).sum::<f64>();
    let mut taps = String::new();
    for near in (1..=reach).step_by(2) {
        let far = if near < reach { weight(near + 1) } else { 0. };
        let both = weight(near) + far;
        let (d, share) = (f64::from(near) + far / both, both / sum);
        taps += &format!("color += pair(at, {d:.6}) * {share:.9};\n");
    }
    format!(
        "uniform shader picture;
        float3 pair(float2 at, float d) {{
            return float3(picture.eval(at - {step}).rgb) + float3(picture.eval(at + {step}).rgb);
        }}
        float3 blurred(float2 at) {{
            float3 color = float3(picture.eval(at).rgb) * {:.9};
            {taps}return color;
        }}
        ",
        1. / sum
    )
}
/// The whole pixels that a box touches by more than the rounding of its edges.
fn touched(panel: &Panel) -> [i32; 4] {
    let [x, y, w, h] = panel.bounds;
    let (left, top) = ((x + 1. / 256.).floor(), (y + 1. / 256.).floor());
    let (right, bottom) = ((x + w - 1. / 256.).ceil(), (y + h - 1. / 256.).ceil());
    [left, top, (right - left).max(1.), (bottom - top).max(1.)].map(|side| side as i32)
}

type Failed = ();

struct Painter {
    state: State,
    context: DirectContext,
    target: Surface,
    brush: Brush,
    /// What keeps the blurred rows. Rounded to 8 bits they still give the
    /// page's filters within one level, but not a stronger saturation.
    fine: ColorType,
    /// One for each blur in use.
    backdrops: Vec<Backdrop>,
    /// The video behind the panels of the picture in work, blurred along its
    /// rows, and where it lies.
    behind: Vec<(Panel, [i32; 4], Image)>,
}
impl Painter {
    /// What is missing, on failure.
    fn open(
        load: Load,
        (width, height): (u32, u32),
        framebuffer: u32,
    ) -> Result<Self, &'static str> {
        let state = State::load(load, framebuffer).ok_or("gl_functions")?;
        let interface = gl::Interface::new_load_with_cstr(load).ok_or("gl_interface")?;
        let mut options = gpu::ContextOptions::default();
        // The default multisamples paths in a buffer of its own.
        options.internal_multisample_count = 0;
        let mut context =
            gpu::direct_contexts::make_gl(interface, &options).ok_or("gpu_context")?;
        context.set_resource_cache_limit(CACHE_BYTES);
        // An encoder's surface has no stencil and often no alpha.
        let (format, color) = match state.alpha_bits() {
            0 => (RGB8, ColorType::RGB888x),
            _ => (RGBA8, ColorType::RGBA8888),
        };
        let framebuffer = gl::FramebufferInfo {
            format,
            ..gl::FramebufferInfo::from_fboid(framebuffer)
        };
        let size = (width as i32, height as i32);
        let target = gpu::backend_render_targets::make_gl(size, 0, 0, framebuffer);
        let target = gpu::surfaces::wrap_backend_render_target(
            &mut context,
            &target,
            SurfaceOrigin::BottomLeft,
            color,
            None,
            None,
        );
        let mut painter = Self {
            state,
            target: target.ok_or("surface_format")?,
            context,
            brush: Brush::default(),
            fine: ColorType::RGBA8888,
            backdrops: Vec::new(),
            behind: Vec::new(),
        };
        if (painter.context).color_type_supported_as_surface(ColorType::RGBAF16) {
            painter.fine = ColorType::RGBAF16;
        }
        let ready = painter.warm((width, height));
        ready.map(|()| painter)
    }

    /// Builds the programs of notices before the first picture, on a surface
    /// nobody sees.
    fn warm(&mut self, size: (u32, u32)) -> Result<(), &'static str> {
        let Some(Ok(fonts)) = FONTS.get() else {
            return self.finish().map_err(|()| "first_draw");
        };
        let scene = Scene::sample(size, fonts);
        let video = Video {
            // Never a real picture; only its program is wanted.
            texture: self.state.texture(),
            transform: std::array::from_fn(|n| f32::from(u8::from(n % 5 == 0))),
            fit: [0, 0, size.0 as i32, size.1 as i32],
        };
        self.context.reset(None);
        let hidden = self
            .offscreen(ColorType::RGBA8888, size)
            .ok_or("render_texture")?;
        let window = std::mem::replace(&mut self.target, hidden);
        let drawn = self.draw(&scene, 0);
        self.context.reset(None);
        let external = self.external(&video).is_some();
        // A texture without a picture may be an error, and not one of ours.
        let blurred = (scene.panels(0).into_iter())
            .try_for_each(|panel| self.blur(panel, &video))
            .and_then(|()| self.mix());
        let _ = self.finish();
        self.target = window;
        self.state.delete(video.texture);
        match (drawn, external, blurred) {
            (Err(()), ..) => Err("first_draw"),
            (_, false, _) => Err("external_texture"),
            (.., Err(())) => Err("blur"),
            _ => Ok(()),
        }
    }

    /// May wait for the GPU, once.
    fn close(mut self) {
        self.behind.clear();
        self.context.release_resources_and_abandon();
        self.state.restore();
    }

    /// The first half of every backdrop filter, while the target is not in use
    /// yet: a phone would have to store and load it again for each.
    fn begin(&mut self, panels: &[Panel], video: Option<&Video>) -> Result<(), Failed> {
        self.behind.clear();
        // Black stays black.
        let Some(video) = video.filter(|_| !panels.is_empty()) else {
            return Ok(());
        };
        self.take_over();
        let drawn = panels.iter().try_for_each(|p| self.blur(*p, video));
        let finished = self.finish();
        drawn.and(finished)
    }
    fn draw(&mut self, scene: &Scene, pts_us: i64) -> Result<(), Failed> {
        self.take_over();
        let mixed = self.mix();
        let drawn = mixed.and_then(|()| self.brush.scene(self.target.canvas(), scene, pts_us));
        let finished = self.finish();
        drawn.and(finished)
    }
    /// The platform used the context since. Its errors are not Skia's.
    fn take_over(&mut self) {
        self.state.clean();
        self.context.reset(None);
    }
    /// Hands the work to the GPU without waiting for it.
    fn finish(&mut self) -> Result<(), Failed> {
        let submitted = self.context.flush_and_submit().is_ok();
        let short = self.context.oomed();
        self.state.restore();
        let clean = self.state.clean();
        (submitted && clean && !short).then_some(()).ok_or(())
    }

    fn offscreen(&mut self, color: ColorType, size: (u32, u32)) -> Option<Surface> {
        gpu::surfaces::render_target(
            &mut self.context,
            gpu::Budgeted::Yes,
            &stored(color, size, AlphaType::Premul),
            None,
            SurfaceOrigin::TopLeft,
            None,
            false,
            None,
        )
    }
    fn external(&mut self, video: &Video) -> Option<Image> {
        let [_, _, width, height] = video.fit;
        let texture = gl::TextureInfo {
            format: RGBA8,
            ..gl::TextureInfo::from_target_and_id(TEXTURE_EXTERNAL_OES, video.texture)
        };
        // SAFETY: the texture outlives this picture and is only read. Its size
        // is unknown and only scales the coordinates in `placed`.
        let texture =
            unsafe { backend_textures::make_gl((width, height), Mipmapped::No, texture, "video") };
        gpu::images::borrow_texture_from(
            &mut self.context,
            &texture,
            SurfaceOrigin::TopLeft,
            ColorType::RGBA8888,
            AlphaType::Opaque,
            None,
        )
    }

    fn blur(&mut self, panel: Panel, video: &Video) -> Result<(), Failed> {
        let area = touched(&panel);
        let [x, y, width, height] = area;
        let size = (width as u32, height as u32);
        let mut below = self.offscreen(ColorType::RGBA8888, size).ok_or(())?;
        let clamp = (TileMode::Clamp, TileMode::Clamp);
        let placed = placed_video(video).ok_or(())?;
        let shader = (self.external(video).ok_or(())?).to_shader(clamp, LINEAR, &placed);
        let mut paint = Paint::default();
        paint.set_shader(shader.ok_or(())?);
        let canvas = below.canvas();
        canvas.clear(Color4f::new(0., 0., 0., 1.));
        canvas.translate((-x as f32, -y as f32));
        canvas.draw_rect(rect(video.fit.map(|side| side as f32)), &paint);

        let backdrop = self.backdrop(panel.sigma)?;
        let rows = filtered(&self.backdrops[backdrop].rows, &[], below.image_snapshot())?;
        let mut across = self.offscreen(self.fine, size).ok_or(())?;
        across.canvas().draw_paint(&rows);
        self.behind.push((panel, area, across.image_snapshot()));
        Ok(())
    }
    fn backdrop(&mut self, sigma: f32) -> Result<usize, Failed> {
        if let Some(n) = self.backdrops.iter().position(|b| b.sigma == sigma) {
            return Ok(n);
        }
        self.backdrops.push(Backdrop::new(sigma).ok_or(())?);
        Ok(self.backdrops.len() - 1)
    }

    /// The second half, over the video.
    fn mix(&mut self) -> Result<(), Failed> {
        for (panel, area, across) in std::mem::take(&mut self.behind) {
            let [x, y, width, height] = area.map(|side| side as f32);
            let [left, top, w, h] = panel.bounds;
            let Panel {
                corner,
                saturation,
                opacity,
                ..
            } = panel;
            let values = [left - x, top - y, w, h, corner, saturation, opacity];
            let backdrop = self.backdrop(panel.sigma)?;
            let paint = filtered(&self.backdrops[backdrop].mixed, &values, across)?;
            let canvas = self.target.canvas();
            canvas.save();
            canvas.translate((x, y));
            canvas.draw_rect(rect([0., 0., width, height]), &paint);
            canvas.restore();
        }
        Ok(())
    }
}
const LINEAR: SamplingOptions = SamplingOptions {
    max_aniso: 0,
    use_cubic: false,
    cubic: skia_safe::CubicResampler { b: 0., c: 0. },
    filter: FilterMode::Linear,
    mipmap: skia_safe::MipmapMode::None,
};
/// A paint that runs one half of a backdrop filter over `picture`, whose edges
/// it mirrors.
fn filtered(effect: &RuntimeEffect, values: &[f32], picture: Image) -> Result<Paint, Failed> {
    let mirror = (TileMode::Mirror, TileMode::Mirror);
    let picture: Shader = picture.to_shader(mirror, LINEAR, None).ok_or(())?;
    let values: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
    let shader = effect.make_shader(Data::new_copy(&values), &[picture.into()], None);
    let mut paint = Paint::default();
    paint.set_shader(shader.ok_or(())?);
    Ok(paint)
}

/// Carries out scenes on any canvas of Skia.
#[derive(Default)]
struct Brush {
    /// Drawings that came as pixels, for as long as a picture shows them.
    held: Vec<Held>,
}
/// Which drawing: a list and the place of an operation in it.
struct Held {
    ops: Arc<[Op]>,
    at: usize,
    corner: (f32, f32),
    image: Option<Image>,
    used: bool,
}
impl Brush {
    /// Everything of `scene` but the blurred video.
    fn scene(&mut self, canvas: &Canvas, scene: &Scene, pts_us: i64) -> Result<(), Failed> {
        let Some(fonts) = scene.fonts else {
            return Ok(());
        };
        let fonts = &mut *fonts.lock().unwrap_or_else(|e| e.into_inner());
        for held in &mut self.held {
            held.used = false;
        }
        let screen = scene.moment(pts_us);
        for (slot, placed) in scene.layers.iter().enumerate() {
            if slot == SCREEN
                && let Some((screen, moment)) = &screen
            {
                self.screen(canvas, fonts, scene.size, screen, moment)?;
            }
            if let Some(placed) = placed.as_ref().filter(|_| !scene.covered(slot, &screen)) {
                self.placed(canvas, fonts, scene.size, placed)?;
            }
        }
        self.held.retain(|held| held.used);
        Ok(())
    }
    fn screen(
        &mut self,
        canvas: &Canvas,
        fonts: &mut Fonts,
        size: (u32, u32),
        screen: &Screen,
        moment: &Moment,
    ) -> Result<(), Failed> {
        let opacity = moment.opacity();
        if opacity == 0 {
            return Ok(());
        }
        let fading = opacity < 255;
        if fading {
            // It fades as one picture, and its content rises.
            canvas.save_layer_alpha_f(None, opacity as f32 / 255.);
        }
        self.ops(canvas, fonts, size, &screen.backdrop)?;
        if fading {
            canvas.translate((0., moment.rise as f32));
        }
        for ops in [&screen.card, &moment.progress, &moment.number] {
            self.ops(canvas, fonts, size, ops)?;
        }
        if fading {
            canvas.restore();
        }
        Ok(())
    }
    fn placed(
        &mut self,
        canvas: &Canvas,
        fonts: &mut Fonts,
        size: (u32, u32),
        placed: &Placed,
    ) -> Result<(), Failed> {
        canvas.save();
        let [x, y] = placed.pose.offset.map(|d| d as f32);
        canvas.translate((x, y));
        let opacity = placed.pose.opacity;
        if opacity < 255 {
            // The whole notice fades as one picture.
            let bounds = rect(sides(placed.rect));
            canvas.save_layer_alpha_f(bounds, opacity as f32 / 255.);
        }
        self.ops(canvas, fonts, size, &placed.ops)?;
        if opacity < 255 {
            canvas.restore();
        }
        canvas.restore();
        Ok(())
    }

    /// After a failure the canvas keeps what was saved: the caller gives up.
    fn ops(
        &mut self,
        canvas: &Canvas,
        fonts: &mut Fonts,
        size: (u32, u32),
        ops: &Arc<[Op]>,
    ) -> Result<(), Failed> {
        let depth = canvas.save();
        let mut at = 0;
        while let Some(op) = ops.get(at) {
            at += 1;
            match op {
                Op::Picture(..) => self.held(canvas, fonts, size, ops, at - 1, at)?,
                Op::Glyph(..) | Op::Path(..) => {
                    let drawing = |op: &&Op| matches!(op, Op::Glyph(..) | Op::Path(..));
                    let first = at - 1;
                    at += ops[at..].iter().take_while(drawing).count();
                    self.held(canvas, fonts, size, ops, first, at)?;
                }
                Op::Clip(bottom) => {
                    canvas.restore_to_count(depth);
                    canvas.save();
                    if let Some(bottom) = bottom {
                        let above = [0., 0., size.0 as f32, *bottom];
                        canvas.clip_rect(rect(above), None, false);
                    }
                }
                Op::Rounded(area, r, color) => {
                    canvas.draw_rrect(rounded(*area, *r), &fill(*color));
                }
                Op::Gradient(area, r, colors) => {
                    let [x, y, w, h] = *area;
                    // Across the diagonal of a square with the same perimeter.
                    let reach = (w + h) / 2.;
                    let colors = colors.map(tint);
                    let colors =
                        gradient::Colors::new_evenly_spaced(&colors, TileMode::Clamp, None);
                    let premultiplied = gradient::Interpolation {
                        in_premul: gradient::interpolation::InPremul::Yes,
                        ..Default::default()
                    };
                    let shader = gradient::shaders::linear_gradient(
                        ((x, y), (x + reach, y + reach)),
                        &gradient::Gradient::new(colors, premultiplied),
                        None,
                    );
                    let mut paint = Paint::default();
                    paint.set_anti_alias(true).set_shader(shader.ok_or(())?);
                    canvas.draw_rrect(rounded(*area, *r), &paint);
                }
                Op::Border(area, r, width, color) => {
                    // Not as the space between two shapes: between two circles
                    // Skia is off by up to 15 % at the edges.
                    let [x, y, w, h] = *area;
                    let half = width / 2.;
                    let middle = [x + half, y + half, w - width, h - width];
                    let mut paint = fill(*color);
                    paint.set_style(PaintStyle::Stroke).set_stroke_width(*width);
                    canvas.draw_rrect(rounded(middle, r - half), &paint);
                }
                Op::InsetTop(area, r, offset, color) => {
                    let [x, y, w, h] = *area;
                    canvas.save();
                    // Two edges that nearly meet would shine through below.
                    canvas.clip_rect(rect([x, y, w, (r + offset).ceil()]), None, false);
                    canvas.clip_rrect(rounded([x, y + offset, w, h], *r), ClipOp::Difference, true);
                    canvas.draw_rrect(rounded(*area, *r), &fill(*color));
                    canvas.restore();
                }
                Op::Shadow(area, r, shadow) => {
                    let Shadow {
                        offset,
                        blur,
                        color,
                    } = *shadow;
                    let [x, y, w, h] = *area;
                    let sigma = blur * SHADOW_SIGMA;
                    let mut paint = fill(color);
                    paint.set_mask_filter(MaskFilter::blur(BlurStyle::Normal, sigma, false));
                    canvas.save();
                    canvas.clip_rrect(rounded(*area, *r), ClipOp::Difference, true);
                    canvas.draw_rrect(rounded([x, y + offset, w, h], *r), &paint);
                    canvas.restore();
                }
            }
        }
        canvas.restore_to_count(depth);
        Ok(())
    }
    /// Draws the operations from `at` to `end` with the pixels of the pixel
    /// renderer. Skia's own glyphs would differ by up to 204 of 255: it neither
    /// fits strokes to rows of pixels like cosmic-text nor leaves the coverage
    /// alone, but changes it with the brightness of the ink.
    fn held(
        &mut self,
        canvas: &Canvas,
        fonts: &mut Fonts,
        size: (u32, u32),
        ops: &Arc<[Op]>,
        at: usize,
        end: usize,
    ) -> Result<(), Failed> {
        let same = |held: &Held| held.at == at && Arc::ptr_eq(&held.ops, ops);
        let n = match self.held.iter().position(same) {
            Some(n) => n,
            None => {
                let (rect, pixels) = pixels(&ops[at..end], fonts, size);
                let image = if rect.is_empty() {
                    None
                } else {
                    let info = rgba((rect.width, rect.height), AlphaType::Premul);
                    let data = Data::new_copy(&pixels);
                    let row = rect.width as usize * 4;
                    Some(images::raster_from_data(&info, data, row).ok_or(())?)
                };
                self.held.push(Held {
                    ops: ops.clone(),
                    at,
                    corner: (rect.x as f32, rect.y as f32),
                    image,
                    used: true,
                });
                self.held.len() - 1
            }
        };
        let held = &mut self.held[n];
        held.used = true;
        if let Some(image) = &held.image {
            canvas.draw_image(image, held.corner, None);
        }
        Ok(())
    }
}
impl Drop for Painter {
    /// Without `close` the context may be gone: no more calls into it.
    fn drop(&mut self) {
        self.context.abandon();
    }
}

/// Maps the texture's own coordinates onto the output.
fn placed_video(video: &Video) -> Option<Matrix> {
    let m = &video.transform;
    let [x, y, w, h] = video.fit.map(|side| side as f32);
    // The platform's quad runs from the lower left corner, like the matrix.
    let row = |scale: f32, a: f32, b: f32, c: f32| {
        [
            scale * a / w,
            -scale * b / h,
            scale * (c + b * (1. + y / h) - a * x / w),
        ]
    };
    let ([sx, kx, tx], [ky, sy, ty]) = (row(w, m[0], m[4], m[12]), row(h, m[1], m[5], m[13]));
    Matrix::new_all(sx, kx, tx, ky, sy, ty, 0., 0., 1.).invert()
}

macro_rules! functions {
    ($($name:ident: $gl:literal ($($t:ty),*) $(-> $r:ty)?;)*) => {
        #[derive(Clone, Copy)]
        struct Functions { $($name: unsafe extern "system" fn($($t),*) $(-> $r)?,)* }
        impl Functions {
            fn load(load: Load) -> Option<Self> {
                $(
                    let $name = load($gl);
                    if $name.is_null() { return None; }
                )*
                // SAFETY: the signatures are the ones of the GLES headers.
                Some(Self { $($name: unsafe {
                    std::mem::transmute::<*const c_void, unsafe extern "system" fn($($t),*) $(-> $r)?>($name)
                },)* })
            }
        }
    };
}
functions! {
    get_string: c"glGetString"(u32) -> *const c_char;
    get_integer: c"glGetIntegerv"(u32, *mut i32);
    get_error: c"glGetError"() -> u32;
    gen_textures: c"glGenTextures"(i32, *mut u32);
    delete_textures: c"glDeleteTextures"(i32, *const u32);
    bind_texture: c"glBindTexture"(u32, u32);
    active_texture: c"glActiveTexture"(u32);
    bind_buffer: c"glBindBuffer"(u32, u32);
    bind_framebuffer: c"glBindFramebuffer"(u32, u32);
    disable_attribute: c"glDisableVertexAttribArray"(u32);
    enable: c"glEnable"(u32);
    disable: c"glDisable"(u32);
    color_mask: c"glColorMask"(u8, u8, u8, u8);
    pixel_store: c"glPixelStorei"(u32, i32);
}
type Bind = unsafe extern "system" fn(u32);
type BindAt = unsafe extern "system" fn(u32, u32);

/// What Skia leaves changed and the platform's own drawing depends on. A
/// divisor left on an attribute makes its next picture entirely black.
#[derive(Clone, Copy)]
struct State {
    gl: Functions,
    framebuffer: u32,
    attributes: u32,
    /// Of OpenGL ES 3 or of an extension: `GLES20` does not have these.
    vertex_array: Option<Bind>,
    divisor: Option<BindAt>,
    sampler: Option<BindAt>,
    row_length: bool,
}
impl State {
    fn load(load: Load, framebuffer: u32) -> Option<Self> {
        let gl = Functions::load(load)?;
        let text = |name| {
            // SAFETY: a static, terminated string or null.
            let text = unsafe { (gl.get_string)(name) };
            match text.is_null() {
                true => String::new(),
                false => unsafe { CStr::from_ptr(text) }
                    .to_string_lossy()
                    .into_owned(),
            }
        };
        let found = |name: &CStr| Some(load(name)).filter(|f| !f.is_null());
        // Functions of ES 3 resolve in an ES 2 context too, and fail there.
        let modern = !text(0x1F02).contains("ES 2.");
        let extensions = text(0x1F03);
        let has = |name| extensions.split(' ').any(|extension| extension == name);
        let either = |core: &CStr, extension, other: &CStr| match modern {
            true => found(core),
            false => found(other).filter(|_| has(extension)),
        };
        let arrays = either(
            c"glBindVertexArray",
            "GL_OES_vertex_array_object",
            c"glBindVertexArrayOES",
        );
        let divisor = either(
            c"glVertexAttribDivisor",
            "GL_EXT_instanced_arrays",
            c"glVertexAttribDivisorEXT",
        );
        // SAFETY: both take two unsigned integers.
        let pair = |f| unsafe { std::mem::transmute::<*const c_void, BindAt>(f) };
        let mut state = Self {
            gl,
            framebuffer,
            attributes: 0,
            // SAFETY: takes the name of a vertex array.
            vertex_array: arrays.map(|f| unsafe { std::mem::transmute::<*const c_void, Bind>(f) }),
            divisor: divisor.map(pair),
            sampler: found(c"glBindSampler").filter(|_| modern).map(pair),
            row_length: modern || has("GL_EXT_unpack_subimage"),
        };
        state.attributes = state.integer(0x8869).clamp(8, 32) as u32;
        Some(state)
    }
    fn integer(&self, name: u32) -> i32 {
        let mut values = [0; 4];
        // SAFETY: only names with one value are asked for.
        unsafe { (self.gl.get_integer)(name, values.as_mut_ptr()) };
        values[0]
    }
    fn alpha_bits(&self) -> i32 {
        // SAFETY: the target framebuffer belongs to the current context.
        unsafe { (self.gl.bind_framebuffer)(0x8D40, self.framebuffer) };
        self.integer(0x0D55)
    }
    /// An external texture that never gets a picture.
    fn texture(&self) -> u32 {
        let mut name = 0;
        // SAFETY: one name for one slot.
        unsafe {
            (self.gl.gen_textures)(1, &mut name);
            (self.gl.bind_texture)(TEXTURE_EXTERNAL_OES, name);
            (self.gl.bind_texture)(TEXTURE_EXTERNAL_OES, 0);
        }
        name
    }
    fn delete(&self, name: u32) {
        // SAFETY: created by `texture`.
        unsafe { (self.gl.delete_textures)(1, &name) };
    }
    fn restore(&self) {
        let gl = &self.gl;
        // SAFETY: plain state changes in the current context.
        unsafe {
            if let Some(bind) = self.vertex_array {
                bind(0);
            }
            for at in 0..self.attributes {
                // One left enabled would still read a buffer Skia may delete.
                (gl.disable_attribute)(at);
                if let Some(divisor) = self.divisor {
                    divisor(at, 0);
                }
            }
            if let Some(sampler) = self.sampler {
                sampler(0, 0);
            }
            if self.row_length {
                (gl.pixel_store)(0x0CF2, 0); // UNPACK_ROW_LENGTH
            }
            (gl.bind_buffer)(0x8892, 0); // ARRAY_BUFFER
            (gl.bind_buffer)(0x8893, 0); // ELEMENT_ARRAY_BUFFER
            (gl.bind_framebuffer)(0x8D40, self.framebuffer);
            (gl.active_texture)(0x84C0);
            // SCISSOR_TEST, STENCIL_TEST, DEPTH_TEST, CULL_FACE, BLEND
            for name in [0x0C11, 0x0B90, 0x0B71, 0x0B44, 0x0BE2] {
                (gl.disable)(name);
            }
            (gl.enable)(0x0BD0); // DITHER
            (gl.color_mask)(1, 1, 1, 1);
            (gl.pixel_store)(0x0CF5, 4); // UNPACK_ALIGNMENT
        }
    }
    /// Takes every waiting error.
    fn clean(&self) -> bool {
        let mut clean = true;
        for _ in 0..16 {
            // SAFETY: no arguments. A lost context may repeat itself forever.
            if unsafe { (self.gl.get_error)() } == 0 {
                return clean;
            }
            clean = false;
        }
        false
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "skia_tests.rs"]
mod tests;
