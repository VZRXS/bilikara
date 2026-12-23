//! The platform side of the experiment on Linux: owns the EGL context, the
//! textures and the encoder target, and composes exactly like
//! `HostCastCompositor.kt` (video quad, then the overlay with
//! `ONE, ONE_MINUS_SRC_ALPHA`). Skia only ever gets function pointers and
//! texture names from here, and the ones that matter are counted.
#![allow(non_snake_case)]
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering::Relaxed};

pub const TEXTURE_2D: u32 = 0x0DE1;
pub const EXTERNAL: u32 = 0x8D65;
const RGBA: u32 = 0x1908;
const BYTE: u32 = 0x1401;
const FRAMEBUFFER: u32 = 0x8D40;

// ---- what Skia calls -------------------------------------------------------

macro_rules! counted {
    ($($slot:ident $name:literal ($($a:ident: $t:ty),*) $(-> $r:ty)? [$bytes:expr];)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Clone, Copy)]
        enum Slot { $($slot),* }
        const NAMES: &[&str] = &[$($name),*];
        static REAL: [AtomicPtr<c_void>; NAMES.len()] =
            [const { AtomicPtr::new(std::ptr::null_mut()) }; NAMES.len()];
        static CALLS: [AtomicU64; NAMES.len()] = [const { AtomicU64::new(0) }; NAMES.len()];
        static BYTES: [AtomicU64; NAMES.len()] = [const { AtomicU64::new(0) }; NAMES.len()];
        mod hooks {
            use super::*;
            $(pub unsafe extern "system" fn $slot($($a: $t),*) $(-> $r)? {
                let at = Slot::$slot as usize;
                CALLS[at].fetch_add(1, Relaxed);
                BYTES[at].fetch_add($bytes as u64, Relaxed);
                let real: unsafe extern "system" fn($($t),*) $(-> $r)? =
                    unsafe { std::mem::transmute(REAL[at].load(Relaxed)) };
                unsafe { real($($a),*) }
            })*
        }
        fn hook(name: &str, real: *const c_void) -> *const c_void {
            if real.is_null() { return real; }
            match name {
                $($name => {
                    REAL[Slot::$slot as usize].store(real.cast_mut(), Relaxed);
                    hooks::$slot as *const c_void
                })*
                _ => real,
            }
        }
    };
}
type P = *const c_void;
counted! {
    read_pixels "glReadPixels" (x: i32, y: i32, w: i32, h: i32, f: u32, t: u32, p: P) [w * h * 4];
    get_buffer "glGetBufferSubData" (t: u32, o: isize, s: isize, p: P) [s];
    map_range "glMapBufferRange" (t: u32, o: isize, s: isize, access: u32) -> P [if access & 1 != 0 { s } else { 0 }];
    finish "glFinish" () [0];
    client_wait "glClientWaitSync" (s: P, f: u32, t: u64) -> u32 [0];
    flush "glFlush" () [0];
    fence "glFenceSync" (c: u32, f: u32) -> P [0];
    tex_image "glTexImage2D" (t: u32, l: i32, i: i32, w: i32, h: i32, b: i32, f: u32, y: u32, p: P)
        [if p.is_null() { 0 } else { w * h * texel(f) }];
    tex_sub "glTexSubImage2D" (t: u32, l: i32, x: i32, y: i32, w: i32, h: i32, f: u32, k: u32, p: P) [w * h * texel(f)];
    buffer_data "glBufferData" (t: u32, s: isize, p: P, u: u32) [if p.is_null() { 0 } else { s }];
    buffer_sub "glBufferSubData" (t: u32, o: isize, s: isize, p: P) [s];
    copy_tex "glCopyTexSubImage2D" (t: u32, l: i32, x: i32, y: i32, a: i32, b: i32, w: i32, h: i32) [0];
    blit "glBlitFramebuffer" (a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32, m: u32, n: u32) [0];
    draw_arrays "glDrawArrays" (m: u32, f: i32, c: i32) [0];
    draw_elements "glDrawElements" (m: u32, c: i32, t: u32, p: P) [0];
    draw_range "glDrawRangeElements" (m: u32, s: u32, e: u32, c: i32, t: u32, p: P) [0];
    draw_instanced "glDrawArraysInstanced" (m: u32, f: i32, c: i32, n: i32) [0];
    draw_elements_instanced "glDrawElementsInstanced" (m: u32, c: i32, t: u32, p: P, n: i32) [0];
    delete_textures "glDeleteTextures" (n: i32, p: P) [0];
    delete_program "glDeleteProgram" (p: u32) [0];
    link_program "glLinkProgram" (p: u32) [0];
}
/// Bytes per texel of the formats Skia uploads (alpha or red masks, colors).
fn texel(format: u32) -> i32 {
    if matches!(format, 0x1903 | 0x1906) {
        1
    } else {
        4
    }
}
/// Calls and bytes since the last [`take_counts`], without the zero entries.
pub fn take_counts() -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for (at, name) in NAMES.iter().enumerate() {
        let (calls, bytes) = (CALLS[at].swap(0, Relaxed), BYTES[at].swap(0, Relaxed));
        if calls > 0 {
            out.insert(
                (*name).into(),
                serde_json::json!({ "calls": calls, "bytes": bytes }),
            );
        }
    }
    out.into()
}

// ---- EGL -------------------------------------------------------------------

type Proc = unsafe extern "system" fn();
macro_rules! table {
    ($name:ident { $($f:ident($($t:ty),*) $(-> $r:ty)?;)* }) => {
        pub struct $name { $(pub $f: unsafe extern "system" fn($($t),*) $(-> $r)?,)* }
        impl $name {
            fn load(get: impl Fn(&CStr) -> *const c_void) -> Result<Self, String> {
                Ok(Self { $($f: {
                    let name = CString::new(stringify!($f)).unwrap();
                    let p = get(&name);
                    if p.is_null() { return Err(format!("missing {}", stringify!($f))); }
                    unsafe { std::mem::transmute::<*const c_void, unsafe extern "system" fn($($t),*) $(-> $r)?>(p) }
                },)* })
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
    eglQueryDevicesEXT(i32, *mut P, *mut i32) -> u32;
    eglCreateImageKHR(P, P, u32, P, *const i32) -> P;
    eglDestroyContext(P, P) -> u32;
    eglTerminate(P) -> u32;
    eglGetError() -> i32;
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
    glPixelStorei(u32, i32);
    glGenFramebuffers(i32, *mut u32);
    glBindFramebuffer(u32, u32);
    glFramebufferTexture2D(u32, u32, u32, u32, i32);
    glCheckFramebufferStatus(u32) -> u32;
    glViewport(i32, i32, i32, i32);
    glEnable(u32);
    glDisable(u32);
    glBlendFunc(u32, u32);
    glClearColor(f32, f32, f32, f32);
    glClear(u32);
    glColorMask(u8, u8, u8, u8);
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
    glUniform1i(i32, i32);
    glBindBuffer(u32, u32);
    glVertexAttribPointer(u32, i32, u32, u8, i32, P);
    glEnableVertexAttribArray(u32);
    glGetVertexAttribiv(u32, u32, *mut i32);
    glDrawArrays(u32, i32, i32);
    glReadPixels(i32, i32, i32, i32, u32, u32, *mut c_void);
    glFinish();
    glFlush();
});

pub struct Host {
    pub gl: Gl,
    egl: Egl,
    display: P,
    context: P,
    get: unsafe extern "system" fn(*const c_char) -> Option<Proc>,
    image_target: unsafe extern "system" fn(u32, P),
    vertex_array: Option<unsafe extern "system" fn(u32)>,
    sampler: Option<unsafe extern "system" fn(u32, u32)>,
    divisor: Option<unsafe extern "system" fn(u32, u32)>,
    /// ES 3 state to put back: (sampler objects, attribute divisors). GLES20
    /// has no call for either, so today's compositor could not.
    pub restore: (bool, bool),
    video_program: u32,
    overlay_program: u32,
    pub size: (u32, u32),
    /// NVENC reads the first texture row as the top one; an encoder Surface
    /// does not need this.
    pub top_down: bool,
    /// Stands in for `MediaCodec.createInputSurface()`.
    pub encoder: (u32, u32),
    pub overlay: u32,
    video: u32,
    _lib: libloading::Library,
}

/// The EGL device with the GPU's UUID (`nvidia-smi --query-gpu=uuid`). NVIDIA
/// offers no DRM device file to a user outside the `video` group, and CUDA
/// ordinals change with `CUDA_VISIBLE_DEVICES`.
fn device(egl: &Egl, binary: *const c_void, uuid: &str) -> Result<P, String> {
    const UUID: i32 = 0x335C;
    type Query = unsafe extern "system" fn(P, i32, i32, *mut c_void, *mut i32) -> u32;
    // Mesa does not have it.
    if binary.is_null() {
        return Err("EGL devices have no persistent id here".into());
    }
    let query = unsafe { std::mem::transmute::<P, Query>(binary) };
    let wanted = uuid
        .trim_start_matches("GPU-")
        .replace('-', "")
        .to_lowercase();
    let mut devices = [std::ptr::null(); 16];
    let mut count = 0;
    unsafe { (egl.eglQueryDevicesEXT)(16, devices.as_mut_ptr(), &mut count) };
    for device in &devices[..count as usize] {
        let (mut id, mut size) = ([0u8; 16], 0);
        let found = unsafe { query(*device, UUID, 16, id.as_mut_ptr().cast(), &mut size) };
        let id: String = id.iter().map(|b| format!("{b:02x}")).collect();
        if found != 0 && size == 16 && id == wanted {
            return Ok(*device);
        }
    }
    Err(format!("none of {count} EGL devices is {uuid}"))
}

impl Host {
    /// `gpu` selects one GPU by UUID; without it, Mesa's surfaceless
    /// platform. `require` must be part of the renderer name.
    pub fn new(
        size: (u32, u32),
        gles: i32,
        gpu: Option<&str>,
        require: Option<&str>,
    ) -> Result<Self, String> {
        let lib = unsafe { libloading::Library::new("libEGL.so.1") }.map_err(|e| e.to_string())?;
        let get: unsafe extern "system" fn(*const c_char) -> Option<Proc> =
            unsafe { *lib.get(b"eglGetProcAddress\0").map_err(|e| e.to_string())? };
        let proc = |name: &CStr| -> *const c_void {
            unsafe { get(name.as_ptr()) }.map_or(std::ptr::null(), |p| p as *const c_void)
        };
        let egl = Egl::load(proc)?;
        const DEVICE: u32 = 0x313F;
        const SURFACELESS: u32 = 0x31DD;
        let display = match gpu {
            Some(gpu) => {
                let device = device(&egl, proc(c"eglQueryDeviceBinaryEXT"), gpu)?;
                unsafe { (egl.eglGetPlatformDisplay)(DEVICE, device, std::ptr::null()) }
            }
            None => unsafe {
                (egl.eglGetPlatformDisplay)(SURFACELESS, std::ptr::null(), std::ptr::null())
            },
        };
        let (mut major, mut minor) = (0, 0);
        if unsafe { (egl.eglInitialize)(display, &mut major, &mut minor) } == 0 {
            return Err(format!("eglInitialize {:#x}", unsafe {
                (egl.eglGetError)()
            }));
        }
        // The compositor's own choice: RGBA8888, client version 2.
        let bit = if gles >= 3 { 0x40 } else { 4 };
        let wanted = [
            0x3033, 1, 0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3021, 8, 0x3040, bit, 0x3038,
        ];
        let (mut config, mut count) = (std::ptr::null(), 0);
        unsafe {
            (egl.eglBindAPI)(0x30A0);
            (egl.eglChooseConfig)(display, wanted.as_ptr(), &mut config, 1, &mut count);
        }
        if count == 0 {
            return Err("eglChooseConfig".into());
        }
        let attributes = [0x3098, gles, 0x3038];
        let none = std::ptr::null();
        let context = unsafe { (egl.eglCreateContext)(display, config, none, attributes.as_ptr()) };
        if context.is_null() || unsafe { (egl.eglMakeCurrent)(display, none, none, context) } == 0 {
            return Err(format!("context {:#x}", unsafe { (egl.eglGetError)() }));
        }
        let gl = Gl::load(proc)?;
        let image_target = proc(c"glEGLImageTargetTexture2DOES");
        if image_target.is_null() {
            return Err("no EGLImage textures".into());
        }
        let image_target =
            unsafe { std::mem::transmute::<P, unsafe extern "system" fn(u32, P)>(image_target) };
        // Resolvable is not usable: these belong to ES 3 contexts only.
        let version = unsafe { CStr::from_ptr((gl.glGetString)(0x1F02)) }.to_string_lossy();
        let modern = |name: &CStr| {
            let found = proc(name);
            (!version.contains("ES 2.") && !found.is_null()).then_some(found)
        };
        type Bind = unsafe extern "system" fn(u32);
        type Pair = unsafe extern "system" fn(u32, u32);
        let vertex_array =
            modern(c"glBindVertexArray").map(|p| unsafe { std::mem::transmute::<P, Bind>(p) });
        let sampler =
            modern(c"glBindSampler").map(|p| unsafe { std::mem::transmute::<P, Pair>(p) });
        let divisor =
            modern(c"glVertexAttribDivisor").map(|p| unsafe { std::mem::transmute::<P, Pair>(p) });
        let mut host = Self {
            gl,
            egl,
            display,
            context,
            get,
            image_target,
            vertex_array,
            sampler,
            divisor,
            restore: (true, true),
            video_program: 0,
            overlay_program: 0,
            size,
            top_down: false,
            encoder: (0, 0),
            overlay: 0,
            video: 0,
            _lib: lib,
        };
        let renderer = host.string(0x1F01);
        if require.is_some_and(|name| !renderer.contains(name)) {
            return Err(format!("refusing to use {renderer}"));
        }
        host.prepare()?;
        Ok(host)
    }

    fn string(&self, name: u32) -> String {
        let p = unsafe { (self.gl.glGetString)(name) };
        if p.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
    pub fn describe(&self) -> serde_json::Value {
        let extensions = self.string(0x1F03);
        let has = |name: &str| extensions.split(' ').any(|e| e == name);
        serde_json::json!({
            "vendor": self.string(0x1F00), "renderer": self.string(0x1F01),
            "version": self.string(0x1F02), "glsl": self.string(0x8B8C),
            "external_essl1": has("GL_OES_EGL_image_external"),
            "external_essl3": has("GL_OES_EGL_image_external_essl3"),
        })
    }

    /// Function lookup for Skia, with the interesting ones counted.
    pub fn counted(&self) -> impl Fn(&CStr) -> *const c_void + use<> {
        let get = self.get;
        move |name| {
            let real =
                unsafe { get(name.as_ptr()) }.map_or(std::ptr::null(), |p| p as *const c_void);
            hook(&name.to_string_lossy(), real)
        }
    }

    pub fn texture(&self, target: u32, size: Option<(u32, u32)>) -> u32 {
        let mut id = 0;
        unsafe {
            (self.gl.glGenTextures)(1, &mut id);
            (self.gl.glBindTexture)(target, id);
            for (key, value) in [
                (0x2801, 0x2601),
                (0x2800, 0x2601),
                (0x2802, 0x812F),
                (0x2803, 0x812F),
            ] {
                (self.gl.glTexParameteri)(target, key, value);
            }
            if let Some((w, h)) = size {
                (self.gl.glTexImage2D)(
                    target,
                    0,
                    RGBA as i32,
                    w as i32,
                    h as i32,
                    0,
                    RGBA,
                    BYTE,
                    std::ptr::null(),
                );
            }
        }
        id
    }

    fn program(&self, vertex: &str, fragment: &str) -> Result<u32, String> {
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
                if ok == 0 {
                    return Err(format!("shader: {source}"));
                }
                (gl.glAttachShader)(program, shader);
            }
            (gl.glLinkProgram)(program);
            Ok(program)
        }
    }

    fn prepare(&mut self) -> Result<(), String> {
        // Both textures keep their first row on top, as on Android.
        let vertex = "attribute vec2 position; attribute vec2 coordinate; varying vec2 uv;
            void main() { gl_Position = vec4(position, 0., 1.); uv = coordinate; }";
        self.video_program = self.program(
            vertex,
            "#extension GL_OES_EGL_image_external : require
            precision mediump float; varying vec2 uv; uniform samplerExternalOES frame;
            void main() { gl_FragColor = texture2D(frame, uv); }",
        )?;
        self.overlay_program = self.program(
            vertex,
            "precision mediump float; varying vec2 uv; uniform sampler2D frame;
            void main() { gl_FragColor = texture2D(frame, uv); }",
        )?;
        self.encoder = self.target()?;
        self.overlay = self.texture(TEXTURE_2D, Some(self.size));

        // A picture behind an EGLImage, sampled like a SurfaceTexture frame.
        let (w, h) = self.size;
        let mut picture = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let stripe = if (x / 48 + y / 48) % 2 == 0 { 210 } else { 70 };
                picture.extend([stripe, (x * 255 / w) as u8, (y * 255 / h) as u8, 255]);
            }
        }
        let frame = self.texture(TEXTURE_2D, Some(self.size));
        self.upload(frame, &picture);
        let image = unsafe {
            (self.egl.eglCreateImageKHR)(
                self.display,
                self.context,
                0x30B1,
                frame as usize as P,
                [0x3038].as_ptr(),
            )
        };
        if image.is_null() {
            return Err("eglCreateImage".into());
        }
        self.video = self.texture(EXTERNAL, None);
        unsafe { (self.image_target)(EXTERNAL, image) };
        self.check("prepare")
    }
    pub fn video(&self) -> (u32, (i32, i32)) {
        (self.video, (self.size.0 as i32, self.size.1 as i32))
    }

    /// (framebuffer, its texture)
    pub fn target(&self) -> Result<(u32, u32), String> {
        let texture = self.texture(TEXTURE_2D, Some(self.size));
        let mut framebuffer = 0;
        unsafe {
            (self.gl.glGenFramebuffers)(1, &mut framebuffer);
            (self.gl.glBindFramebuffer)(FRAMEBUFFER, framebuffer);
            (self.gl.glFramebufferTexture2D)(FRAMEBUFFER, 0x8CE0, TEXTURE_2D, texture, 0);
            if (self.gl.glCheckFramebufferStatus)(FRAMEBUFFER) != 0x8CD5 {
                return Err("framebuffer".into());
            }
        }
        Ok((framebuffer, texture))
    }

    pub fn upload(&self, texture: u32, rgba: &[u8]) {
        self.upload_region(texture, [0, 0, self.size.0, self.size.1], rgba);
    }
    pub fn upload_region(&self, texture: u32, [x, y, w, h]: [u32; 4], rgba: &[u8]) {
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        unsafe {
            (self.gl.glBindTexture)(TEXTURE_2D, texture);
            (self.gl.glPixelStorei)(0x0CF5, 4);
            (self.gl.glTexSubImage2D)(
                TEXTURE_2D,
                0,
                x as i32,
                y as i32,
                w as i32,
                h as i32,
                RGBA,
                BYTE,
                rgba.as_ptr().cast(),
            );
        }
    }

    /// Video, then optionally the overlay texture, into `framebuffer`.
    pub fn compose(&self, framebuffer: u32, overlay: Option<u32>) -> Result<(), String> {
        let gl = &self.gl;
        unsafe {
            // Everything Skia may have left behind that this pass depends on.
            if let Some(bind) = self.vertex_array {
                bind(0);
            }
            if let (true, Some(bind)) = (self.restore.0, self.sampler) {
                bind(0, 0);
            }
            if let (true, Some(divisor)) = (self.restore.1, self.divisor) {
                for at in 0..2 {
                    divisor(at, 0);
                }
            }
            (gl.glBindBuffer)(0x8892, 0);
            (gl.glBindFramebuffer)(FRAMEBUFFER, framebuffer);
            (gl.glActiveTexture)(0x84C0);
            for off in [0x0C11, 0x0B90, 0x0B71, 0x0B44, 0x0BE2] {
                (gl.glDisable)(off);
            }
            (gl.glColorMask)(1, 1, 1, 1);
            (gl.glViewport)(0, 0, self.size.0 as i32, self.size.1 as i32);
            (gl.glClearColor)(0., 0., 0., 1.);
            (gl.glClear)(0x4000);
            self.quad(self.video_program, EXTERNAL, self.video);
            if let Some(overlay) = overlay {
                (gl.glEnable)(0x0BE2);
                (gl.glBlendFunc)(1, 0x0303);
                self.quad(self.overlay_program, TEXTURE_2D, overlay);
            }
        }
        self.check("compose")
    }
    unsafe fn quad(&self, program: u32, target: u32, texture: u32) {
        // x, y, u, v; the second one is the same picture upside down.
        static QUADS: [[f32; 16]; 2] = [
            [
                -1., -1., 0., 1., 1., -1., 1., 1., -1., 1., 0., 0., 1., 1., 1., 0.,
            ],
            [
                -1., -1., 0., 0., 1., -1., 1., 0., -1., 1., 0., 1., 1., 1., 1., 1.,
            ],
        ];
        let quad = QUADS[usize::from(self.top_down)].as_ptr();
        let gl = &self.gl;
        unsafe {
            (gl.glUseProgram)(program);
            (gl.glBindTexture)(target, texture);
            (gl.glUniform1i)((gl.glGetUniformLocation)(program, c"frame".as_ptr()), 0);
            for (name, offset) in [(c"position", 0), (c"coordinate", 2)] {
                let at = (gl.glGetAttribLocation)(program, name.as_ptr()) as u32;
                (gl.glVertexAttribPointer)(at, 2, 0x1406, 0, 16, quad.add(offset).cast());
                (gl.glEnableVertexAttribArray)(at);
            }
            (gl.glDrawArrays)(5, 0, 4);
        }
    }

    /// Test only: production never reads the encoder's picture. Rows run top
    /// down for `flip`ped (framebuffer) pictures.
    pub fn read(&self, framebuffer: u32, flip: bool) -> Vec<u8> {
        let (w, h) = self.size;
        let mut out = vec![0; (w * h * 4) as usize];
        unsafe {
            (self.gl.glBindFramebuffer)(FRAMEBUFFER, framebuffer);
            (self.gl.glPixelStorei)(0x0D05, 4);
            (self.gl.glReadPixels)(
                0,
                0,
                w as i32,
                h as i32,
                RGBA,
                BYTE,
                out.as_mut_ptr().cast(),
            );
        }
        if flip {
            out = out
                .chunks_exact(w as usize * 4)
                .rev()
                .flatten()
                .copied()
                .collect();
        }
        out
    }
    /// A framebuffer to read `texture` through.
    pub fn view(&self, texture: u32) -> u32 {
        let mut framebuffer = 0;
        unsafe {
            (self.gl.glGenFramebuffers)(1, &mut framebuffer);
            (self.gl.glBindFramebuffer)(FRAMEBUFFER, framebuffer);
            (self.gl.glFramebufferTexture2D)(FRAMEBUFFER, 0x8CE0, TEXTURE_2D, texture, 0);
        }
        framebuffer
    }

    pub fn finish(&self) {
        unsafe { (self.gl.glFinish)() }
    }
    pub fn check(&self, at: &str) -> Result<(), String> {
        match unsafe { (self.gl.glGetError)() } {
            0 => Ok(()),
            code => Err(format!("{at}: GL error {code:#x}")),
        }
    }

    /// The state the compositor relies on, to see what Skia leaves changed.
    pub fn state(&self) -> Vec<(&'static str, i32)> {
        let mut attributes = Vec::new();
        for (name, at, key) in [
            ("attribute_0_enabled", 0, 0x8622),
            ("attribute_0_divisor", 0, 0x88FE),
            ("attribute_1_divisor", 1, 0x88FE),
            ("attribute_2_enabled", 2, 0x8622),
        ] {
            let mut value = [0; 4];
            unsafe {
                (self.gl.glGetVertexAttribiv)(at, key, value.as_mut_ptr());
                (self.gl.glGetError)();
            }
            attributes.push((name, value[0]));
        }
        [
            ("program", 0x8B8D),
            ("framebuffer", 0x8CA6),
            ("array_buffer", 0x8894),
            ("element_buffer", 0x8895),
            ("vertex_array", 0x85B5),
            ("active_texture", 0x84E0),
            ("texture_2d", 0x8069),
            ("blend", 0x0BE2),
            ("blend_src_rgb", 0x80C9),
            ("blend_dst_rgb", 0x80C8),
            ("scissor", 0x0C11),
            ("stencil", 0x0B90),
            ("dither", 0x0BD0),
            ("sampler_unit_0", 0x8919),
            ("unpack_alignment", 0x0CF5),
            ("unpack_row_length", 0x0CF2),
        ]
        .into_iter()
        .map(|(name, key)| {
            let mut value = [0; 4];
            unsafe {
                (self.gl.glGetIntegerv)(key, value.as_mut_ptr());
                // ES 2 does not know every key.
                (self.gl.glGetError)();
            }
            (name, value[0])
        })
        .chain(attributes)
        .collect()
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let none = std::ptr::null();
        unsafe {
            (self.egl.eglMakeCurrent)(self.display, none, none, none);
            (self.egl.eglDestroyContext)(self.display, self.context);
            (self.egl.eglTerminate)(self.display);
        }
    }
}
