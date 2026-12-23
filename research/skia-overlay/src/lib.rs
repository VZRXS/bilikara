//! Isolated Skia experiment for the composited cast overlay (R49). Outside
//! every production entry point; see README.md.
//!
//! `stage` and `text` know nothing about Skia: they turn one overlay state into
//! a list of shapes and positioned glyphs. `skia` is the replaceable backend.
pub mod stage;
pub mod text;

#[cfg(feature = "raster")]
pub mod skia;

#[cfg(feature = "harness")]
pub mod host;

/// Entry points that keep the measured code alive in the stripped library.
pub mod probe {
    use crate::{stage, text::Fonts};

    /// Layout and shaping only: what production already links.
    ///
    /// # Safety
    /// `font` points to `len` readable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn overlay_probe_layout(font: *const u8, len: usize) -> usize {
        let bytes = unsafe { std::slice::from_raw_parts(font, len) }.to_vec();
        let mut fonts = Fonts::new(bytes);
        stage::layout(&mut fonts, &stage::State::sample("dark"), (1920, 1080)).len()
    }

    /// # Safety
    /// `font` points to `len` readable bytes, `rgba` to 1920x1080x4 writable ones.
    #[cfg(feature = "raster")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn overlay_probe_raster(
        font: *const u8,
        len: usize,
        rgba: *mut u8,
    ) -> bool {
        let bytes = unsafe { std::slice::from_raw_parts(font, len) }.to_vec();
        let out = unsafe { std::slice::from_raw_parts_mut(rgba, 1920 * 1080 * 4) };
        let mut fonts = Fonts::new(bytes);
        let ops = stage::layout(&mut fonts, &stage::State::sample("dark"), (1920, 1080));
        crate::skia::Painter::default()
            .raster(&fonts, &ops, (1920, 1080), out)
            .is_ok()
    }

    /// Draws into the caller's GL texture on the caller's current context.
    ///
    /// # Safety
    /// As above; a GL context is current and `load` resolves its functions.
    #[cfg(feature = "gl")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn overlay_probe_gl(
        font: *const u8,
        len: usize,
        texture: u32,
        load: extern "C" fn(*const std::ffi::c_char) -> *const std::ffi::c_void,
    ) -> bool {
        let bytes = unsafe { std::slice::from_raw_parts(font, len) }.to_vec();
        let mut fonts = Fonts::new(bytes);
        let ops = stage::layout(&mut fonts, &stage::State::sample("dark"), (1920, 1080));
        let Ok(mut gpu) = crate::skia::Gpu::new(|name| load(name.as_ptr()), 0) else {
            return false;
        };
        gpu.draw_texture(&fonts, &ops, texture, (1920, 1080))
            .is_ok()
    }

    /// # Safety
    /// As above; live `MTLDevice`, `MTLCommandQueue` and BGRA8 `MTLTexture`.
    #[cfg(feature = "metal")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn overlay_probe_metal(
        font: *const u8,
        len: usize,
        device: *const std::ffi::c_void,
        queue: *const std::ffi::c_void,
        texture: *const std::ffi::c_void,
    ) -> bool {
        use crate::skia::{Painter, metal};
        let bytes = unsafe { std::slice::from_raw_parts(font, len) }.to_vec();
        let mut fonts = Fonts::new(bytes);
        let ops = stage::layout(&mut fonts, &stage::State::sample("dark"), (1920, 1080));
        let Some(mut context) = (unsafe { metal::context(device, queue) }) else {
            return false;
        };
        let mut painter = Painter::default();
        let drawn = (&fonts, ops.as_slice());
        unsafe { metal::draw(&mut context, &mut painter, drawn, texture, (1920, 1080)) }.is_ok()
    }

    /// # Safety
    /// As above; live D3D12 objects of one adapter.
    #[cfg(all(feature = "d3d", windows))]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn overlay_probe_d3d12(
        font: *const u8,
        len: usize,
        backend: &skia_safe::gpu::d3d::BackendContext,
        texture: &skia_safe::gpu::d3d::TextureResourceInfo,
    ) -> bool {
        use crate::skia::{Painter, d3d};
        let bytes = unsafe { std::slice::from_raw_parts(font, len) }.to_vec();
        let mut fonts = Fonts::new(bytes);
        let ops = stage::layout(&mut fonts, &stage::State::sample("dark"), (1920, 1080));
        let Some(mut context) = (unsafe { d3d::context(backend) }) else {
            return false;
        };
        let mut painter = Painter::default();
        let drawn = (&fonts, ops.as_slice());
        d3d::draw(&mut context, &mut painter, drawn, texture, (1920, 1080)).is_ok()
    }

    /// Pulls in skparagraph, HarfBuzz and ICU.
    ///
    /// # Safety
    /// `rgba` points to 1920x1080x4 writable bytes.
    #[cfg(feature = "paragraph")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn overlay_probe_paragraph(rgba: *mut u8) -> f32 {
        use skia_safe::{FontMgr, ImageInfo, surfaces, textlayout as tl};
        let out = unsafe { std::slice::from_raw_parts_mut(rgba, 1920 * 1080 * 4) };
        let mut fonts = tl::FontCollection::new();
        fonts.set_default_font_manager(FontMgr::new(), None);
        let mut style = tl::ParagraphStyle::new();
        style.set_max_lines(1).set_ellipsis("…");
        let mut builder = tl::ParagraphBuilder::new(&style, fonts);
        builder.add_text("点歌 リクエスト request");
        let mut paragraph = builder.build();
        paragraph.layout(800.);
        let info = ImageInfo::new_n32_premul((1920, 1080), None);
        if let Some(mut surface) = surfaces::wrap_pixels(&info, out, None, None) {
            paragraph.paint(surface.canvas(), (0, 0));
        }
        paragraph.max_intrinsic_width()
    }
}
