//! The painter against the pixel renderer, through the GLES of software Mesa
//! (surfaceless EGL). `Host` plays HostCastCompositor.kt: it draws the video
//! from an external texture, blends uploaded patches the same way and never
//! tidies up after Skia. No device: a phone's driver may differ.
use super::super::{Cache, Card, Feedback, Hub, Icon, Model, Song, Theme, Toast, View, layers};
use super::*;
use crate::cast_compositor::telemetry::Recorder;
use std::cell::Cell;
use std::collections::HashMap;

const SIZE: (u32, u32) = (1280, 720);
const MODERN: i32 = SKIA_API_LEVEL;

// ---- Host -----------------------------------------------------------------

type P = *const c_void;
type Proc = unsafe extern "system" fn();
macro_rules! table {
    ($name:ident { $($f:ident($($t:ty),*) $(-> $r:ty)?;)* }) => {
        #[allow(non_snake_case)]
        struct $name { $($f: unsafe extern "system" fn($($t),*) $(-> $r)?,)* }
        impl $name {
            fn load(get: Load) -> Self {
                Self { $($f: {
                    let name = std::ffi::CString::new(stringify!($f)).unwrap();
                    let found = get(&name);
                    assert!(!found.is_null(), "{}", stringify!($f));
                    unsafe { std::mem::transmute::<P, unsafe extern "system" fn($($t),*) $(-> $r)?>(found) }
                },)* }
            }
        }
    };
}
table!(Egl {
    eglGetPlatformDisplay(u32, P, *const isize) -> P;
    eglInitialize(P, *mut i32, *mut i32) -> u32;
    eglBindAPI(u32) -> u32;
    eglChooseConfig(P, *const i32, *mut P, i32, *mut i32) -> u32;
    eglCreateContext(P, P, P, *const i32) -> P;
    eglMakeCurrent(P, P, P, P) -> u32;
    eglCreateImageKHR(P, P, u32, P, *const i32) -> P;
    eglDestroyContext(P, P) -> u32;
    glEGLImageTargetTexture2DOES(u32, P);
});
table!(Gl {
    glGetString(u32) -> *const c_char;
    glGetIntegerv(u32, *mut i32);
    glGetError() -> u32;
    glGenTextures(i32, *mut u32);
    glBindTexture(u32, u32);
    glTexParameteri(u32, u32, i32);
    glTexImage2D(u32, i32, i32, i32, i32, i32, u32, u32, P);
    glTexSubImage2D(u32, i32, i32, i32, i32, i32, u32, u32, P);
    glGenFramebuffers(i32, *mut u32);
    glBindFramebuffer(u32, u32);
    glFramebufferTexture2D(u32, u32, u32, u32, i32);
    glViewport(i32, i32, i32, i32);
    glEnable(u32);
    glDisable(u32);
    glBlendFunc(u32, u32);
    glClearColor(f32, f32, f32, f32);
    glClear(u32);
    glActiveTexture(u32);
    glCreateShader(u32) -> u32;
    glShaderSource(u32, i32, *const *const c_char, *const i32);
    glCompileShader(u32);
    glGetShaderiv(u32, u32, *mut i32);
    glCreateProgram() -> u32;
    glAttachShader(u32, u32);
    glLinkProgram(u32);
    glUseProgram(u32);
    glGetAttribLocation(u32, *const c_char) -> i32;
    glGetUniformLocation(u32, *const c_char) -> i32;
    glUniformMatrix4fv(i32, i32, u8, *const f32);
    glVertexAttribPointer(u32, i32, u32, u8, i32, P);
    glEnableVertexAttribArray(u32);
    glGetVertexAttribiv(u32, u32, *mut i32);
    glDrawArrays(u32, i32, i32);
    glVertexAttribDivisor(u32, u32);
    glGenVertexArrays(i32, *mut u32);
    glBindVertexArray(u32);
    glGenBuffers(i32, *mut u32);
    glBindBuffer(u32, u32);
    glGenSamplers(i32, *mut u32);
    glBindSampler(u32, u32);
    glScissor(i32, i32, i32, i32);
    glColorMask(u8, u8, u8, u8);
    glCullFace(u32);
    glReadPixels(i32, i32, i32, i32, u32, u32, *mut c_void);
});
const TEXTURE_2D: u32 = 0x0DE1;
const RGBA: u32 = 0x1908;
const BYTE: u32 = 0x1401;
const FRAMEBUFFER: u32 = 0x8D40;

thread_local!(
    /// Calls that would wait for the GPU or read a picture back.
    static WAITS: Cell<usize> = const { Cell::new(0) }
);
extern "system" fn waits() -> usize {
    WAITS.set(WAITS.get() + 1);
    0
}

struct Host {
    gl: Gl,
    egl: Egl,
    display: P,
    context: P,
    get: unsafe extern "system" fn(*const c_char) -> Option<Proc>,
    /// video, overlay
    programs: [u32; 2],
    video: Video,
    overlay: u32,
    target: u32,
    quads: Vec<f32>,
    /// Uploads that will still fail.
    refused: usize,
}
impl Drop for Host {
    fn drop(&mut self) {
        let none = std::ptr::null();
        unsafe {
            (self.egl.eglMakeCurrent)(self.display, none, none, none);
            (self.egl.eglDestroyContext)(self.display, self.context);
        }
    }
}
impl Host {
    /// `version` is the client version asked for; Mesa then hands out what
    /// it has. `picture` is the decoded video, its first row on top.
    fn new(version: i32, picture: &[u8]) -> Self {
        static MESA: std::sync::Once = std::sync::Once::new();
        // Never the machine's GPU, whose own EGL would come first.
        MESA.call_once(|| unsafe {
            // SAFETY: only libEGL reads these, and it is not loaded yet.
            let vendor = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
            std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", vendor);
            std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
            std::env::set_var("GALLIUM_DRIVER", "llvmpipe");
        });
        // Never closed: drivers do not survive that.
        let found = unsafe {
            let library = libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_NOW);
            assert!(!library.is_null(), "apt install libegl1 libgl1-mesa-dri");
            libc::dlsym(library, c"eglGetProcAddress".as_ptr())
        };
        assert!(!found.is_null());
        let get = unsafe {
            std::mem::transmute::<
                *mut c_void,
                unsafe extern "system" fn(*const c_char) -> Option<Proc>,
            >(found)
        };
        let load = |name: &CStr| -> P {
            unsafe { get(name.as_ptr()) }.map_or(std::ptr::null(), |p| p as P)
        };
        let egl = Egl::load(&load);
        let none = std::ptr::null();
        let (display, context) = unsafe {
            const SURFACELESS: u32 = 0x31DD;
            let display = (egl.eglGetPlatformDisplay)(SURFACELESS, none, std::ptr::null());
            let (mut major, mut minor) = (0, 0);
            assert_ne!((egl.eglInitialize)(display, &mut major, &mut minor), 0);
            (egl.eglBindAPI)(0x30A0);
            let bit = if version >= 3 { 0x40 } else { 4 };
            let wanted = [
                0x3033, 1, 0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3040, bit, 0x3038,
            ];
            let (mut config, mut count) = (none, 0);
            (egl.eglChooseConfig)(display, wanted.as_ptr(), &mut config, 1, &mut count);
            assert_eq!(count, 1);
            let attributes = [0x3098, version, 0x3038];
            let context = (egl.eglCreateContext)(display, config, none, attributes.as_ptr());
            assert_ne!((egl.eglMakeCurrent)(display, none, none, context), 0);
            (display, context)
        };
        let mut host = Self {
            gl: Gl::load(&load),
            egl,
            display,
            context,
            get,
            programs: [0; 2],
            video: Video {
                texture: 0,
                // A SurfaceTexture stores the first row on top: flipped.
                transform: [
                    1., 0., 0., 0., 0., -1., 0., 0., 0., 0., 1., 0., 0., 1., 0., 1.,
                ],
                fit: [0, 0, SIZE.0 as i32, SIZE.1 as i32],
            },
            overlay: 0,
            target: 0,
            quads: Vec::new(),
            refused: 0,
        };
        let renderer = unsafe { CStr::from_ptr((host.gl.glGetString)(0x1F01)) }
            .to_string_lossy()
            .into_owned();
        assert!(
            renderer.contains("llvmpipe"),
            "never a real GPU: {renderer}"
        );
        host.prepare(picture);
        host
    }
    fn load(&self) -> impl Fn(&CStr) -> P + use<> {
        let get = self.get;
        move |name| {
            let found = unsafe { get(name.as_ptr()) };
            let blocking = [
                c"glReadPixels",
                c"glFinish",
                c"glClientWaitSync",
                c"glGetBufferSubData",
            ];
            if found.is_some() && blocking.contains(&name) {
                return waits as P;
            }
            found.map_or(std::ptr::null(), |p| p as P)
        }
    }
    fn texture(&self, target: u32, filter: i32, pixels: Option<P>) -> u32 {
        let (gl, mut id) = (&self.gl, 0);
        unsafe {
            (gl.glGenTextures)(1, &mut id);
            (gl.glBindTexture)(target, id);
            for (key, value) in [
                (0x2801, filter),
                (0x2800, filter),
                (0x2802, 0x812F),
                (0x2803, 0x812F),
            ] {
                (gl.glTexParameteri)(target, key, value);
            }
            if let Some(pixels) = pixels {
                let (w, h) = (SIZE.0 as i32, SIZE.1 as i32);
                (gl.glTexImage2D)(target, 0, RGBA as i32, w, h, 0, RGBA, BYTE, pixels);
            }
        }
        id
    }
    fn prepare(&mut self, picture: &[u8]) {
        let none = std::ptr::null();
        let vertex = "attribute vec4 position; attribute vec4 coordinate; uniform mat4 transform;
            varying vec2 uv;
            void main() { gl_Position = position; uv = (transform * coordinate).xy; }";
        let video = "#extension GL_OES_EGL_image_external : require
            precision mediump float; varying vec2 uv; uniform samplerExternalOES frame;
            void main() { gl_FragColor = texture2D(frame, uv); }";
        let overlay = "precision highp float; varying vec2 uv; uniform sampler2D frame;
            void main() { gl_FragColor = texture2D(frame, uv); }";
        self.programs = [video, overlay].map(|fragment| self.program(vertex, fragment));
        let frame = self.texture(TEXTURE_2D, 0x2601, Some(picture.as_ptr().cast()));
        let image = unsafe {
            let end = [0x3038];
            (self.egl.eglCreateImageKHR)(
                self.display,
                self.context,
                0x30B1,
                frame as usize as P,
                end.as_ptr(),
            )
        };
        assert!(!image.is_null());
        self.video.texture = self.texture(TEXTURE_EXTERNAL_OES, 0x2601, None);
        unsafe { (self.egl.glEGLImageTargetTexture2DOES)(TEXTURE_EXTERNAL_OES, image) };
        let clear = vec![0u8; picture.len()];
        self.overlay = self.texture(TEXTURE_2D, 0x2600, Some(clear.as_ptr().cast()));
        let encoder = self.texture(TEXTURE_2D, 0x2600, Some(none));
        unsafe {
            (self.gl.glGenFramebuffers)(1, &mut self.target);
            (self.gl.glBindFramebuffer)(FRAMEBUFFER, self.target);
            (self.gl.glFramebufferTexture2D)(FRAMEBUFFER, 0x8CE0, TEXTURE_2D, encoder, 0);
            assert_eq!((self.gl.glGetError)(), 0);
        }
    }
    fn program(&self, vertex: &str, fragment: &str) -> u32 {
        let gl = &self.gl;
        unsafe {
            let program = (gl.glCreateProgram)();
            for (kind, source) in [(0x8B31, vertex), (0x8B30, fragment)] {
                let shader = (gl.glCreateShader)(kind);
                let (p, n) = (source.as_ptr().cast::<c_char>(), source.len() as i32);
                (gl.glShaderSource)(shader, 1, &p, &n);
                (gl.glCompileShader)(shader);
                let mut ok = 0;
                (gl.glGetShaderiv)(shader, 0x8B81, &mut ok);
                assert_ne!(ok, 0, "{source}");
                (gl.glAttachShader)(program, shader);
            }
            (gl.glLinkProgram)(program);
            program
        }
    }

    /// The calls of `Gl.drawVideo` and `Gl.drawOverlay`, and no others: what
    /// Skia leaves behind shows here.
    fn draw_video(&self, video: bool) {
        let (gl, [x, y, w, h]) = (&self.gl, self.video.fit);
        unsafe {
            (gl.glDisable)(0x0BE2);
            (gl.glViewport)(0, 0, SIZE.0 as i32, SIZE.1 as i32);
            (gl.glClearColor)(0., 0., 0., 1.);
            (gl.glClear)(0x4000);
            if !video {
                return;
            }
            (gl.glViewport)(x, SIZE.1 as i32 - y - h, w, h);
            (gl.glUseProgram)(self.programs[0]);
            (gl.glActiveTexture)(0x84C0);
            (gl.glBindTexture)(TEXTURE_EXTERNAL_OES, self.video.texture);
        }
        let quad = [
            -1., -1., 0., 0., 1., -1., 1., 0., -1., 1., 0., 1., 1., 1., 1., 1.,
        ];
        self.arrays(self.programs[0], &self.video.transform, &quad, 5);
    }
    fn draw_overlay(&self) {
        if self.quads.is_empty() {
            return;
        }
        let gl = &self.gl;
        unsafe {
            (gl.glViewport)(0, 0, SIZE.0 as i32, SIZE.1 as i32);
            (gl.glEnable)(0x0BE2);
            (gl.glBlendFunc)(1, 0x0303);
            (gl.glUseProgram)(self.programs[1]);
            (gl.glBindTexture)(TEXTURE_2D, self.overlay);
        }
        let same: [f32; 16] = std::array::from_fn(|n| f32::from(u8::from(n % 5 == 0)));
        self.arrays(self.programs[1], &same, &self.quads, 4);
    }
    fn arrays(&self, program: u32, transform: &[f32; 16], vertices: &[f32], mode: u32) {
        let gl = &self.gl;
        unsafe {
            let at = (gl.glGetUniformLocation)(program, c"transform".as_ptr());
            (gl.glUniformMatrix4fv)(at, 1, 0, transform.as_ptr());
            for (name, offset) in [(c"position", 0), (c"coordinate", 2)] {
                let at = (gl.glGetAttribLocation)(program, name.as_ptr()) as u32;
                let data = vertices.as_ptr().add(offset).cast();
                (gl.glVertexAttribPointer)(at, 2, 0x1406, 0, 16, data);
                (gl.glEnableVertexAttribArray)(at);
            }
            (gl.glDrawArrays)(mode, 0, vertices.len() as i32 / 4);
        }
    }
    /// `Gl.overlay`.
    fn upload(&mut self, patch: &Patch) {
        unsafe { (self.gl.glBindTexture)(TEXTURE_2D, self.overlay) };
        let mut from = &patch.pixels[..];
        for area in patch.rects.chunks_exact(4) {
            let (part, rest) = from.split_at((area[2] * area[3] * 4) as usize);
            from = rest;
            let [x, y, w, h] = [0, 1, 2, 3].map(|n| area[n]);
            let data = part.as_ptr().cast();
            unsafe { (self.gl.glTexSubImage2D)(TEXTURE_2D, 0, x, y, w, h, RGBA, BYTE, data) };
        }
        self.quads.clear();
        for area in patch.visible.chunks_exact(4) {
            let [x, y, w, h] = [0, 1, 2, 3].map(|n| area[n] as f32);
            let (l, r) = (x / SIZE.0 as f32, (x + w) / SIZE.0 as f32);
            let (t, b) = (y / SIZE.1 as f32, (y + h) / SIZE.1 as f32);
            for (u, v) in [(l, b), (r, b), (l, t), (l, t), (r, b), (r, t)] {
                self.quads.extend([2. * u - 1., 1. - 2. * v, u, v]);
            }
        }
    }
    /// `Gl.scenePatch`.
    fn scene_patch(&mut self, drawer: &mut Drawer, pts_us: i64) {
        while let Some(patch) = drawer.patch(pts_us) {
            if self.refused == 0 {
                return self.upload(&patch);
            }
            self.refused -= 1;
            assert!(drawer.upload_failed(), "the codec pair would end");
        }
    }
    /// `Gl.picture`. True when Skia drew it.
    fn picture(&mut self, drawer: &mut Drawer, pts_us: i64, video: bool) -> bool {
        let mut painted = drawer.prepare(pts_us, video.then_some(&self.video));
        if !painted {
            self.scene_patch(drawer, pts_us);
        }
        self.draw_video(video);
        if painted && !drawer.draw(pts_us) {
            painted = false;
            self.scene_patch(drawer, pts_us);
            self.draw_video(video);
        }
        if !painted {
            self.draw_overlay();
        }
        assert_eq!(unsafe { (self.gl.glGetError)() }, 0);
        painted
    }
    /// Top row first. Only tests read a picture.
    fn read(&self) -> Vec<u8> {
        let (w, h) = SIZE;
        let mut out = vec![0; (w * h * 4) as usize];
        let data = out.as_mut_ptr().cast();
        unsafe { (self.gl.glBindFramebuffer)(FRAMEBUFFER, self.target) };
        unsafe { (self.gl.glReadPixels)(0, 0, w as i32, h as i32, RGBA, BYTE, data) };
        let rows = out.chunks_exact(w as usize * 4).rev();
        rows.flatten().copied().collect()
    }
    /// Everything `Gl` relies on without setting it.
    fn state(&self) -> Vec<(u32, i32)> {
        let single = [
            0x8CA6, // framebuffer
            0x8894, 0x8895, 0x85B5, // array buffer, element buffer, vertex array
            0x84E0, // active texture
            0x0C11, 0x0B90, 0x0B71, 0x0B44, 0x0BE2, 0x0BD0, // tests, blend, dither
            0x8919, // sampler of unit 0
            0x0CF5, 0x0CF2, // unpack alignment and row length
        ];
        let one = |read: &dyn Fn(*mut i32)| {
            let mut value = [0; 4];
            read(value.as_mut_ptr());
            // OpenGL ES 2 does not know every name.
            unsafe { (self.gl.glGetError)() };
            value[0]
        };
        let mut all: Vec<_> = single
            .iter()
            .map(|name| {
                (
                    *name,
                    one(&|p| unsafe { (self.gl.glGetIntegerv)(*name, p) }),
                )
            })
            .collect();
        let own = self.programs.map(|program| {
            [c"position", c"coordinate"]
                .map(|name| unsafe { (self.gl.glGetAttribLocation)(program, name.as_ptr()) })
        });
        for at in 0..16 {
            let value = |name| one(&|p| unsafe { (self.gl.glGetVertexAttribiv)(at, name, p) });
            all.push((0x88FE + at, value(0x88FE)));
            // `Gl.attributes` enables these again before each of its drawings.
            if !own.as_flattened().contains(&(at as i32)) {
                all.push((0x8622 + at, value(0x8622)));
            }
        }
        all
    }
    fn drawer(&self, board: &Arc<Board>) -> Drawer {
        Drawer::onto(board.clone(), &self.load(), SIZE, MODERN, self.target)
    }
}

// ---- Scenes ---------------------------------------------------------------

fn session(level: OverlayLevel) -> Arc<Session> {
    let session = Session::new(Recorder::default());
    session.begin_at(level);
    Arc::new(session)
}
struct Stage {
    view: View,
}
impl Stage {
    fn new() -> Self {
        let read = Box::new(|| 1);
        let hub = Arc::<Hub>::default();
        Self {
            view: View::with_clock(hub, Arc::new(|_| None), SIZE.0, SIZE.1, read).animated(),
        }
    }
    /// The scene after so many pictures.
    fn after(&self, pictures: usize) -> Arc<Scene> {
        let mut state = self.view.state.lock().unwrap();
        for _ in 0..pictures {
            self.view.advance(&mut state).unwrap();
        }
        state.scene.clone().unwrap()
    }
}
fn model(toast: Option<&str>, feedback: &[(Icon, &str)], theme: Theme) -> Model {
    let expires_at_ms = 1_000;
    Model {
        toast: toast.map(|title| Toast {
            key: title.into(),
            label: "点歌".into(),
            title: title.into(),
            expires_at_ms,
        }),
        feedback: (feedback.iter())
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
const NOTES: [(Icon, &str); 2] = [(Icon::Volume, "80%"), (Icon::Seek, "3:25")];
fn up_next() -> Card {
    let song = |title: &str, cache| Song {
        item: title.into(),
        title: title.into(),
        requester: "小明".into(),
        seconds: 261,
        cache,
    };
    Card::Next {
        next: song("晴天 — 周杰伦", Cache::Ready),
        total_seconds: 5,
        // More than fit, so the last one is cut.
        later: ["Lemon", "群青", "夜に駆ける", "平凡之路", "海阔天空"]
            .map(|title| song(title, [Cache::Failed, Cache::Pending][title.len() % 2]))
            .to_vec(),
        more: 3,
        songs: 9,
    }
}
fn caching() -> Card {
    Card::Status {
        item: "s".into(),
        title: "夜に駆ける".into(),
        cache: Cache::Loading,
        detail: Some("总计：31.9 MB / 76.5 MB".into()),
        percent: Some(42),
    }
}
/// Notices at rest and on their way, every card, and the up-next screen on its
/// way in and out: a name, the scene and the time of the picture.
fn scenes(theme: Theme) -> Vec<(String, Arc<Scene>, i64)> {
    let stage = Stage::new();
    let hub = stage.view.hub().clone();
    let notices = || hub.set(model(Some("晴天 — 周杰伦 0123"), &NOTES, theme));
    let none = || hub.set(model(None, &[], theme));
    let mut all = Vec::new();
    let mut add =
        |name: &str, scene, pts| all.push((format!("{name} {theme:?} {pts}"), scene, pts));
    notices();
    add("entering", stage.after(2), 0);
    add("notices", stage.after(40), 0);
    none();
    add("leaving", stage.after(2), 0);
    stage.after(40);
    stage.view.begin_segment(Some(up_next()), Some(5_500_000));
    let screen = stage.after(1);
    for pts in [100_000, 300_000, 1_600_000] {
        add("next", screen.clone(), pts);
    }
    notices();
    add("next below notices", stage.after(40), 1_300_000);
    stage.view.begin_segment(None, None);
    add("song below next", stage.after(1), 200_000);
    stage.view.begin_segment(Some(caching()), None);
    add("caching", stage.after(1), 0);
    stage.after(40);
    none();
    stage.view.begin_segment(Some(Card::Broken), None);
    add("broken", stage.after(1), 0);
    all
}

/// Fine checks and slow colors: a wrong blur, offset or saturation shows.
fn video() -> Vec<u8> {
    let (w, h) = SIZE;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let check = if (x / 12 + y / 12) % 2 == 0 { 210 } else { 60 };
            out.extend([check, (x * 255 / w) as u8, (y * 255 / h) as u8, 255]);
        }
    }
    out
}

// ---- References -----------------------------------------------------------

/// One line of samples, mirrored at its ends. Reaches twice as far as the
/// compositors do.
fn gaussian(line: &mut [f64], sigma: f64) {
    let (reach, n) = ((6. * sigma).ceil() as i64, line.len() as i64);
    let from = line.to_vec();
    let kernel: Vec<f64> = (-reach..=reach)
        .map(|k| (-((k * k) as f64) / (2. * sigma * sigma)).exp())
        .collect();
    let sum: f64 = kernel.iter().sum();
    for (x, to) in line.iter_mut().enumerate() {
        let sample = |k: i64| {
            let at = (x as i64 + k).rem_euclid(2 * n);
            from[at.min(2 * n - 1 - at) as usize]
        };
        let taps = (-reach..=reach).zip(&kernel);
        *to = taps.map(|(k, weight)| sample(k) * weight / sum).sum();
    }
}
fn both_ways(plane: &mut [f64], width: usize, sigma: f64) {
    if sigma <= 0. {
        return;
    }
    for row in plane.chunks_exact_mut(width) {
        gaussian(row, sigma);
    }
    for x in 0..width {
        let mut column: Vec<f64> = plane.iter().skip(x).step_by(width).copied().collect();
        gaussian(&mut column, sigma);
        for (to, value) in plane.iter_mut().skip(x).step_by(width).zip(column) {
            *to = value;
        }
    }
}
/// How much of the pixel at `x`, `y` a rounded box covers.
fn covered(bounds: [f32; 4], corner: f32, x: f64, y: f64) -> f64 {
    let [bx, by, bw, bh] = bounds.map(f64::from);
    let r = f64::from(corner);
    let qx = (x + 0.5 - bx - bw / 2.).abs() - bw / 2. + r;
    let qy = (y + 0.5 - by - bh / 2.).abs() - bh / 2. + r;
    let outside = qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - r;
    (0.5 - outside).clamp(0., 1.)
}
/// `BmPanel` as media-libav/probe.h says it, in double precision, like
/// `test_backdrop` in media-libav/test_l2.c. RGB has no halved chroma.
fn backdrop(picture: &mut [u8], panel: &Panel) {
    let [bx, by, bw, bh] = panel.bounds.map(f64::from);
    let from = [bx, by].map(|v| (v + 1. / 256.).floor() as usize);
    let to = [bx + bw, by + bh].map(|v| (v - 1. / 256.).ceil() as usize);
    let (width, height) = (to[0] - from[0], to[1] - from[1]);
    let at = |n: usize| ((from[1] + n / width) * SIZE.0 as usize + from[0] + n % width) * 4;
    let soft = [0, 1, 2].map(|c| {
        let samples = (0..width * height).map(|n| f64::from(picture[at(n) + c]));
        let mut plane: Vec<f64> = samples.collect();
        both_ways(&mut plane, width, panel.sigma.into());
        plane
    });
    for n in 0..width * height {
        let color = [0, 1, 2].map(|c| soft[c][n]);
        let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
        let (x, y) = (from[0] + n % width, from[1] + n / width);
        let mix = covered(panel.bounds, panel.corner, x as f64, y as f64);
        let mix = mix * f64::from(panel.opacity);
        for (c, color) in color.into_iter().enumerate() {
            let value = (luma + (color - luma) * f64::from(panel.saturation)).clamp(0., 255.);
            let below = f64::from(picture[at(n) + c]);
            picture[at(n) + c] = (below + (value - below) * mix).round() as u8;
        }
    }
}
/// The picture a scene should give over `video`: the exact backdrop filters,
/// then the pixel renderer.
fn expected(scene: &Scene, pts_us: i64, video: &[u8], blur: bool) -> Vec<u8> {
    let mut picture = video.to_vec();
    if blur {
        for panel in scene.panels(pts_us) {
            backdrop(&mut picture, &panel);
        }
    }
    let patch = Software::new(SIZE).patch(scene, pts_us, true).unwrap();
    layers::over(&mut picture, &patch.pixels);
    picture
}
/// Where the pixel renderer does not follow CSS, and Skia does, in levels: it
/// takes a corner larger than half the box as it is. A circle has one when
/// whole pixels make it wider than high.
fn off(ops: &[Op]) -> Vec<f64> {
    let mut all = vec![0.; (SIZE.0 * SIZE.1) as usize];
    let mut corner = |area: [f32; 4], r: f32| {
        let half = area[2].min(area[3]) / 2.;
        for (n, sum) in all.iter_mut().enumerate().filter(|_| r > half) {
            let (x, y) = (n as u32 % SIZE.0, n as u32 / SIZE.0);
            let covered = |r| covered(area, r, x.into(), y.into());
            *sum += 255. * (covered(r) - covered(half)).abs();
        }
    };
    for op in ops {
        match op {
            Op::Rounded(area, r, _) => corner(*area, *r),
            Op::Border(area @ [x, y, w, h], r, line, _) => {
                corner(*area, *r);
                corner([x + line, y + line, w - 2. * line, h - 2. * line], r - line);
            }
            _ => {}
        }
    }
    all
}

/// `BILIKARA_SKIA_OUT` keeps the pictures, raw RGBA at 1280x720.
fn keep(name: &str, picture: &[u8]) {
    if let Some(out) = std::env::var_os("BILIKARA_SKIA_OUT") {
        let name = name.replace(' ', "-");
        std::fs::write(std::path::Path::new(&out).join(name), picture).unwrap();
    }
}
/// The worst difference of a channel, per pixel.
fn differences<'a>(a: &'a [u8], b: &'a [u8]) -> impl Iterator<Item = u8> + 'a {
    assert_eq!(a.len(), b.len());
    let pixels = a.chunks_exact(4).zip(b.chunks_exact(4));
    pixels.map(|(a, b)| (0..4).map(|c| a[c].abs_diff(b[c])).max().unwrap())
}
fn worst(a: &[u8], b: &[u8]) -> u8 {
    differences(a, b).max().unwrap()
}

// ---- Tests ----------------------------------------------------------------

/// One drawing over the video, by Skia and by the pixel renderer.
fn drawn(host: &mut Host, scene: Scene, pts_us: i64) -> Vec<u8> {
    let board = Board::new(session(OverlayLevel::Skia));
    board.put(Arc::new(scene));
    let mut drawer = host.drawer(&board);
    assert!(host.picture(&mut drawer, pts_us, true));
    let shown = host.read();
    drawer.close();
    shown
}

/// Glyphs, paths and pictures are the pixel renderer's own pixels, and boxes
/// follow the same formula: only the blend may round differently. Of a gradient
/// the pixel renderer also rounds the color and its opacity. Both approximate
/// the blur of a shadow, together within 2 % of its opacity.
#[test]
fn each_kind_of_drawing_alone_is_the_pixel_renderers() {
    let mut host = Host::new(2, &video());
    host.draw_video(true);
    let plain = host.read();
    let scene = scenes(Theme::Blue).swap_remove(1).1;
    let texts = scene.layers.iter().flatten().flat_map(|p| p.ops.iter());
    let texts: Vec<Op> = (texts.filter(|op| matches!(op, Op::Glyph(..))).cloned()).collect();
    let ink = Color([240, 80, 20], 0.8);
    let area = [300., 200., 240., 90.];
    let path = |stroke| {
        let data = "M11 5 6 9H3v6h3l5 4ZM15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14";
        Op::Path(data.into(), 24., [500.5, 300.25, 96.], stroke, ink)
    };
    let shadow = |area, r, blur| {
        let (offset, color) = (8., ink);
        Op::Shadow(
            area,
            r,
            Shadow {
                offset,
                blur,
                color,
            },
        )
    };
    // Through the middle of the request toast.
    let cut = Op::Clip(Some(SIZE.1 as f32 / 18.));
    for (name, ops) in [
        ("glyphs", texts.clone()),
        (
            "cut glyphs",
            [vec![cut], texts, vec![Op::Clip(None)]].concat(),
        ),
        ("stroke", vec![path(Some(1.8))]),
        ("filled path", vec![path(None)]),
        ("box", vec![Op::Rounded(area, 18., ink)]),
        ("circle", vec![Op::Rounded([40., 60., 84., 84.], 42., ink)]),
        ("line", vec![Op::Rounded([40., 60., 600., 1.], 0., ink)]),
        ("border", vec![Op::Border(area, 18., 1., ink)]),
        ("ring", vec![Op::Border(area, 18., 6., ink)]),
        (
            "round border",
            vec![Op::Border([40., 60., 45., 45.], 22.5, 1., ink)],
        ),
        ("halo", vec![Op::Border([40., 60., 50., 50.], 25., 3., ink)]),
        ("highlight", vec![Op::InsetTop(area, 18., 1., ink)]),
        ("shadow", vec![shadow(area, 18., 34.)]),
        (
            "long shadow",
            vec![shadow([102., 176., 1076., 100.], 24., 30.)],
        ),
        ("round shadow", vec![shadow([40., 60., 44., 44.], 22., 18.)]),
        (
            "gradient",
            vec![Op::Gradient(area, 18., [ink, Color([0, 90, 200], 0.3)])],
        ),
    ] {
        let scene = Scene::drawing(SIZE, scene.fonts, ops);
        let ours = expected(&scene, 0, &plain, false);
        assert!(worst(&ours, &plain) > 60, "{name} is there");
        let theirs = drawn(&mut host, scene, 0);
        keep(&format!("one {name} cpu"), &ours);
        keep(&format!("one {name} skia"), &theirs);
        let limit = match name {
            "gradient" => 2,
            _ if name.contains("shadow") => 4,
            _ => 1,
        };
        assert!(worst(&ours, &theirs) <= limit, "{name}");
    }
}
#[test]
fn the_blur_is_within_one_level_of_its_definition_and_stays_in_its_box() {
    // The first row on top; without a crop of the edges; a quarter turn. The
    // panels reach across the edges of the narrower videos.
    let whole = [
        1., 0., 0., 0., 0., -1., 0., 0., 0., 0., 1., 0., 0., 1., 0., 1.,
    ];
    let cropped = [
        0.96, 0., 0., 0., 0., -0.9, 0., 0., 0., 0., 1., 0., 0.02, 0.95, 0., 1.,
    ];
    let turned = [
        0., 1., 0., 0., 1., 0., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let full = [0, 0, SIZE.0 as i32, SIZE.1 as i32];
    for (version, transform, fit) in [
        (2, whole, full),
        (3, whole, full),
        (3, cropped, [160, 0, 960, 720]),
        (3, turned, [700, 0, 405, 720]),
    ] {
        let mut host = Host::new(version, &video());
        (host.video.transform, host.video.fit) = (transform, fit);
        host.draw_video(true);
        let plain = host.read();
        let board = Board::new(session(OverlayLevel::Skia));
        let mut drawer = host.drawer(&board);
        // Like `test_panel` in media-libav/test_l2.c: the notices of a 1080p
        // output, boxes between pixels, one that fades, no blur, more than a
        // box can hold, and sizes with an odd number of pixels.
        let panel = |bounds: [f32; 4], corner, sigma, saturation, opacity| {
            let area = Rect::around(bounds, SIZE);
            Panel {
                area: [area.x, area.y, area.width, area.height],
                bounds,
                corner,
                sigma,
                saturation,
                opacity,
            }
        };
        let page = vec![
            panel([27., 27., 403., 69.], 21., 27., 1.12, 1.),
            panel([1088., 186., 168., 168.], 27., 18., 1., 1.),
            panel([1088., 366., 168., 168.], 27., 18., 1., 0.37),
        ];
        let fine = drawer.painter.as_ref().unwrap().fine;
        assert_eq!(fine, ColorType::RGBAF16, "Mesa has it");
        for (n, (fine, panels)) in [
            (fine, page.clone()),
            (ColorType::RGBA8888, page),
            (
                fine,
                vec![
                    panel([866.69, 26.78, 386.69, 88.06], 14., 12., 1.12, 1.),
                    panel([64., 216., 153.6, 144.], 9.3, 18., 3., 1.),
                    panel([256.4, 396.3, 400.25, 180.5], 9.3, 0., 1.12, 0.6),
                    panel([896., 432., 64.5, 31.], 9.3, 87., 1., 1.),
                ],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut ours = plain.clone();
            for panel in &panels {
                backdrop(&mut ours, panel);
            }
            let painter = drawer.painter.as_mut().unwrap();
            painter.fine = fine;
            painter.begin(&panels, Some(&host.video)).unwrap();
            host.draw_video(true);
            painter.context.reset(None);
            painter.mix().unwrap();
            painter.finish().unwrap();
            let theirs = host.read();
            keep(&format!("blur {version} {n} exact"), &ours);
            keep(&format!("blur {version} {n} skia"), &theirs);
            for (at, pixel) in theirs.chunks_exact(4).enumerate() {
                let (x, y) = (at as i32 % SIZE.0 as i32, at as i32 / SIZE.0 as i32);
                let inside = |p: &Panel| {
                    let [px, py, w, h] = touched(p);
                    (px..px + w).contains(&x) && (py..py + h).contains(&y)
                };
                if !panels.iter().any(inside) {
                    assert_eq!(pixel, &plain[at * 4..][..4], "{version} {n}: {x}, {y}");
                }
            }
            assert!(worst(&ours, &theirs) <= 1, "GLES {version} {n}");
        }
        drawer.close();
    }
}

/// Whole scenes: order, place, opacity, clipping, time and blur. Either painter
/// rounds each translucent drawing on top of another. That gives up to three
/// levels, and four in a handful of pixels on the rim of a badge, where five
/// drawings meet. More only as far as the pixel renderer is `off`.
#[test]
fn over_the_video_skia_draws_the_pixel_renderers_picture_with_the_blur() {
    let picture = video();
    let mut known = HashMap::new();
    for (version, themes) in [
        (2, &[Theme::Light, Theme::Dark, Theme::Blue][..]),
        (3, &[Theme::Blue]),
    ] {
        let mut host = Host::new(version, &picture);
        host.draw_video(true);
        let plain = host.read();
        let before = host.state();
        let board = Board::new(session(OverlayLevel::Skia));
        let mut drawer = host.drawer(&board);
        assert_eq!(board.level(), OverlayLevel::Skia, "GLES {version}");
        WAITS.set(0);
        for theme in themes {
            let all = scenes(*theme);
            known.clear();
            for (name, scene, pts) in &all {
                let pts = *pts;
                board.put(scene.clone());
                assert!(host.picture(&mut drawer, pts, true));
                let shown = host.read();
                assert_eq!(host.state(), before, "{name}");
                let ours = expected(scene, pts, &plain, true);
                keep(&format!("{name} {version} cpu"), &ours);
                keep(&format!("{name} {version} skia"), &shown);
                let mut slack = vec![0.; (SIZE.0 * SIZE.1) as usize];
                let mut add = |ops: &Arc<[Op]>, [dx, dy]: [i32; 2]| {
                    let off = known.entry(ops.as_ptr()).or_insert_with(|| off(ops));
                    for (n, slack) in slack.iter_mut().enumerate() {
                        let (w, h) = (SIZE.0 as i32, SIZE.1 as i32);
                        let (x, y) = (n as i32 % w - dx, n as i32 / w - dy);
                        if (0..w).contains(&x) && (0..h).contains(&y) {
                            *slack += off[(y * w + x) as usize];
                        }
                    }
                };
                for placed in scene.layers.iter().flatten() {
                    add(&placed.ops, placed.pose.offset);
                }
                if let Some((screen, moment)) = scene.moment(pts) {
                    let rise = u32::from(moment.opacity() < 255) * moment.rise;
                    add(&screen.card, [0, rise as i32]);
                }
                let levels = differences(&ours, &shown).zip(&slack);
                let excess = levels.map(|(d, slack)| (f64::from(d) - slack).ceil() as i64);
                let mut counts = [0; 256];
                excess.for_each(|n| counts[n.max(0) as usize] += 1);
                let four = counts[4];
                assert!(four <= 10, "{name}: {four}");
                assert!(counts[5..].iter().all(|n| *n == 0), "{name}: {counts:?}");
                let strict = slack.iter().filter(|slack| **slack < 1.).count();
                assert!(strict * 10 > slack.len() * 9, "{name}: {strict}");
            }
            board.put(Arc::new(Scene::drawing(SIZE, None, Vec::new())));
            assert!(!host.picture(&mut drawer, 0, true), "nothing to draw");
            assert!(host.read() == plain);
        }
        assert_eq!(WAITS.get(), 0);
        drawer.close();
    }
}

/// Skia leaves a divisor on the attributes of its quads, and the next picture
/// the platform draws itself is entirely black.
#[test]
fn nothing_left_in_the_context_reaches_the_next_picture() {
    for version in [2, 3] {
        let host = Host::new(version, &video());
        host.draw_video(true);
        let (plain, before) = (host.read(), host.state());
        let board = Board::new(session(OverlayLevel::Skia));
        let mut drawer = host.drawer(&board);
        let scene = scenes(Theme::Dark).swap_remove(1).1;
        // Skia alone, without what `finish` does after it.
        let painter = drawer.painter.as_mut().unwrap();
        painter.context.reset(None);
        let canvas = painter.target.canvas();
        painter.brush.scene(canvas, &scene, 0).unwrap();
        painter.context.flush_and_submit().unwrap();
        host.draw_video(true);
        assert!(host.read() != plain, "the restore is not needed any more");
        painter.state.restore();
        host.draw_video(true);
        assert!(host.read() == plain);

        // What each of these alone does to the next picture.
        let state = painter.state;
        let gl = &host.gl;
        let name = |make: unsafe extern "system" fn(i32, *mut u32)| {
            let mut name = 0;
            unsafe { make(1, &mut name) };
            name
        };
        let hazards: [(&str, &dyn Fn()); 9] = unsafe {
            [
                ("divisor", &|| {
                    (0..2).for_each(|at| (gl.glVertexAttribDivisor)(at, 1))
                }),
                ("vertex array", &|| {
                    (gl.glBindVertexArray)(name(gl.glGenVertexArrays));
                }),
                ("vertex buffer", &|| {
                    (gl.glBindBuffer)(0x8892, name(gl.glGenBuffers));
                }),
                ("sampler", &|| (gl.glBindSampler)(0, name(gl.glGenSamplers))),
                ("scissor", &|| {
                    (gl.glEnable)(0x0C11);
                    (gl.glScissor)(0, 0, 9, 9);
                }),
                ("culling", &|| {
                    (gl.glEnable)(0x0B44);
                    (gl.glCullFace)(0x0408);
                }),
                ("color mask", &|| (gl.glColorMask)(1, 0, 1, 1)),
                ("framebuffer", &|| {
                    (gl.glBindFramebuffer)(FRAMEBUFFER, name(gl.glGenFramebuffers));
                }),
                ("texture unit", &|| (gl.glActiveTexture)(0x84C3)),
            ]
        };
        for (name, leave) in hazards {
            // OpenGL ES 2 knows no samplers.
            if name == "sampler" && state.sampler.is_none() {
                continue;
            }
            // A black picture first: a missing one would keep the last.
            host.draw_video(false);
            leave();
            host.draw_video(true);
            unsafe { while (gl.glGetError)() != 0 {} };
            // `Gl.drawVideo` selects its texture unit itself. Another vertex
            // array or sampler does not disturb Mesa here; a driver may refuse.
            let harmless = ["texture unit", "vertex array", "sampler"].contains(&name);
            assert_eq!(host.read() == plain, harmless, "{name}");
            leave();
            state.restore();
            assert_eq!(host.state(), before, "{name}");
            host.draw_video(false);
            host.draw_video(true);
            assert!(host.read() == plain, "{name}");
        }
        drawer.close();
    }
}

fn steps(
    board: &Board,
) -> Vec<(
    &'static str,
    Option<&'static str>,
    &'static str,
    Option<&'static str>,
)> {
    let report = board.session.recorder.report();
    (report.overlay_steps.iter())
        .map(|step| (step.from, step.to, step.cause, step.lacks))
        .collect()
}

#[test]
fn a_picture_that_fails_is_drawn_again_by_the_level_below() {
    let mut host = Host::new(2, &video());
    host.draw_video(true);
    let plain = host.read();
    let mut all = scenes(Theme::Light);
    let (second, first) = (all.swap_remove(2).1, all.swap_remove(1).1);
    // The GPU and `layers::over` may round a blend differently.
    let uploaded = |shown: &[u8], scene: &Scene| {
        let ours = expected(scene, 0, &plain, false);
        assert!(worst(&ours, &plain) > 60 && worst(&ours, shown) <= 1);
    };
    for panics in [false, true] {
        let board = Board::new(session(OverlayLevel::Skia));
        let mut drawer = host.drawer(&board);
        board.put(first.clone());
        board.fail_after(1);
        assert!(host.picture(&mut drawer, 0, true));
        if panics {
            board.fail_after(99);
            assert!(drawer.prepare(0, Some(&host.video)));
            drawer.broken();
        }
        assert!(!host.picture(&mut drawer, 0, true));
        uploaded(&host.read(), &first);
        assert_eq!(board.level(), OverlayLevel::Regional);
        // Only what changed from now on.
        board.put(second.clone());
        drawer.prepare(0, Some(&host.video));
        let part = drawer.patch(0).unwrap();
        host.upload(&part);
        host.draw_video(true);
        host.draw_overlay();
        uploaded(&host.read(), &second);
        assert!(part.pixels.len() < first.size.0 as usize * first.size.1 as usize);
        // A refused part comes again as a whole.
        board.put(first.clone());
        host.refused = 1;
        assert!(!host.picture(&mut drawer, 0, true));
        uploaded(&host.read(), &first);
        assert_eq!(host.quads.len(), 24, "one quad");
        assert!(!drawer.upload_failed(), "nothing is left below");
        let step = |from, to, cause| (from, to, cause, None);
        assert_eq!(
            steps(&board),
            [
                step("skia", Some("gles2_regional"), "draw"),
                step("gles2_regional", Some("gles2_whole"), "upload"),
                step("gles2_whole", None, "upload"),
            ]
        );
        drawer.close();
    }
}

#[test]
fn a_system_without_what_skia_needs_starts_a_level_below() {
    let mut host = Host::new(2, &video());
    host.draw_video(true);
    let plain = host.read();
    let scene = scenes(Theme::Dark).swap_remove(1).1;
    let ours = expected(&scene, 0, &plain, false);
    for (system, missing, cause, lacks) in [
        (MODERN - 1, None, "system_version", None),
        (
            MODERN,
            Some(c"glPixelStorei"),
            "initialization",
            Some("gl_functions"),
        ),
        (
            MODERN,
            Some(c"glCreateShader"),
            "initialization",
            Some("gpu_context"),
        ),
    ] {
        let board = Board::new(session(OverlayLevel::Skia));
        board.put(scene.clone());
        let found = host.load();
        let load = |name: &CStr| match Some(name) == missing {
            true => std::ptr::null(),
            false => found(name),
        };
        let mut drawer = Drawer::onto(board.clone(), &load, SIZE, system, host.target);
        assert_eq!(
            steps(&board),
            [("skia", Some("gles2_regional"), cause, lacks)]
        );
        assert!(!host.picture(&mut drawer, 0, true));
        assert!(worst(&host.read(), &ours) <= 1);
        drawer.close();
    }
}

struct Taking {
    board: Option<Arc<Board>>,
    images: Vec<Vec<u8>>,
}
impl crate::cast_compositor::Stream for Taking {
    fn next(
        &mut self,
        _: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<crate::cast_compositor::Unit>, crate::cast_compositor::Failure> {
        Ok(None)
    }
    fn set_overlay(&mut self, overlay: crate::cast_compositor::Overlay<'_>) -> Result<(), String> {
        self.images.push(overlay.rgba.to_vec());
        Ok(())
    }
    fn board(&self) -> Option<&Arc<Board>> {
        self.board.as_ref()
    }
}

/// A segment begins with a stream that takes scenes, or, once Skia is given
/// up, with one that takes pixels. Neither misses what the other got.
#[test]
fn a_new_stream_gets_everything_whichever_kind_it_is() {
    let stage = Stage::new();
    let hub = stage.view.hub().clone();
    hub.set(model(Some("晴天"), &NOTES, Theme::Dark));
    let board = Board::new(session(OverlayLevel::Skia));
    let mut scenes = Taking {
        board: Some(board.clone()),
        images: Vec::new(),
    };
    let mut known = 0;
    for _ in 0..40 {
        known = stage.view.publish(&mut scenes, known).unwrap();
    }
    let scene = board.scene().unwrap();
    assert!(scenes.images.is_empty() && scene.visible(0));
    // Nothing changes: the same scene again, for the new stream only.
    let next = Board::new(board.session.clone());
    scenes.board = Some(next.clone());
    stage.view.publish(&mut scenes, 0).unwrap();
    assert!(Arc::ptr_eq(&next.scene().unwrap(), &scene));
    let mut pixels = Taking {
        board: None,
        images: Vec::new(),
    };
    let mut known = 0;
    for _ in 0..3 {
        known = stage.view.publish(&mut pixels, known).unwrap();
    }
    let whole = Software::new(SIZE).patch(&scene, 0, true).unwrap();
    assert!(pixels.images.len() == 1 && pixels.images[0] == *whole.pixels);
}
