//! The Skia backend: draws a stage list into CPU memory or into a GPU texture
//! that the platform layer owns. Every Skia type stays in this file.
use crate::{
    stage::{Op, Rgba},
    text::{FaceId, Fonts, Glyph},
};
use skia_safe::{
    Canvas, Color4f, Font, FontArguments, FontHinting, FontMgr, Image, ImageInfo, Paint, PaintCap,
    PaintJoin, PaintStyle, Path, Point, RRect, Rect, SamplingOptions, TileMode, Typeface,
    canvas::SaveLayerRec, font, font_arguments, image_filters, surfaces,
};
use std::collections::HashMap;

/// A picture to blur under the panels, placed at `fit` in the output.
pub struct Backdrop<'a> {
    pub video: &'a Image,
    pub fit: [f32; 4],
    pub sigma: f32,
}

/// Typefaces of the faces that shaping chose, at the weights it chose.
#[derive(Default)]
pub struct Painter {
    manager: Option<FontMgr>,
    faces: HashMap<(FaceId, u16), Typeface>,
}

fn color(c: Rgba) -> Color4f {
    Color4f::new(
        f32::from(c.0) / 255.,
        f32::from(c.1) / 255.,
        f32::from(c.2) / 255.,
        c.3,
    )
}
fn rect([x, y, w, h]: [f32; 4]) -> Rect {
    Rect::from_xywh(x, y, w, h)
}
pub fn rgba8(width: u32, height: u32) -> ImageInfo {
    ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
        None,
    )
}

impl Painter {
    fn typeface(&mut self, fonts: &Fonts, glyph: &Glyph) -> Result<Typeface, String> {
        if let Some(face) = self.faces.get(&(glyph.face, glyph.weight)) {
            return Ok(face.clone());
        }
        let manager = self.manager.get_or_insert_with(FontMgr::new);
        let face = fonts
            .with_face(glyph.face, |data, index| {
                // One copy per face; Skia keeps it for the typeface's life.
                manager.new_from_data(skia_safe::Data::new_copy(data), index)
            })
            .flatten()
            .ok_or("Skia rejected the font")?;
        // The bundled font is variable: without this, every weight is the default one.
        let axis = font_arguments::variation_position::Coordinate {
            axis: skia_safe::FourByteTag::from_chars('w', 'g', 'h', 't'),
            value: f32::from(glyph.weight),
        };
        let position = font_arguments::VariationPosition {
            coordinates: &[axis],
        };
        let face = face
            .clone_with_arguments(&FontArguments::new().set_variation_design_position(position))
            .unwrap_or(face);
        self.faces.insert((glyph.face, glyph.weight), face.clone());
        Ok(face)
    }

    pub fn draw(
        &mut self,
        fonts: &Fonts,
        ops: &[Op],
        canvas: &Canvas,
        backdrop: Option<&Backdrop>,
    ) -> Result<(), String> {
        for op in ops {
            match op {
                Op::Panel {
                    rect: area,
                    radius,
                    fill,
                    inset,
                    backdrop: over,
                } => {
                    let shape = RRect::new_rect_xy(rect(*area), *radius, *radius);
                    if let (true, Some(under)) = (*over, backdrop) {
                        canvas.save();
                        canvas.clip_rrect(shape, None, true);
                        // The layer is bounded by the panel, so only its pixels
                        // (and three sigma around them) are blurred.
                        let mut paint = Paint::default();
                        paint.set_image_filter(image_filters::blur(
                            (under.sigma, under.sigma),
                            TileMode::Clamp,
                            None,
                            None,
                        ));
                        canvas.save_layer(
                            &SaveLayerRec::default().bounds(shape.bounds()).paint(&paint),
                        );
                        canvas.draw_image_rect_with_sampling_options(
                            under.video,
                            None,
                            rect(under.fit),
                            SamplingOptions::from(skia_safe::FilterMode::Linear),
                            &Paint::default(),
                        );
                        canvas.restore();
                        canvas.restore();
                    }
                    let mut paint = Paint::new(color(*fill), None);
                    paint.set_anti_alias(true);
                    canvas.draw_rrect(shape, &paint);
                    if let Some((line, width)) = inset {
                        let half = width / 2.;
                        let mut paint = Paint::new(color(*line), None);
                        paint
                            .set_anti_alias(true)
                            .set_style(PaintStyle::Stroke)
                            .set_stroke_width(*width);
                        let edge = rect(*area).with_inset((half, half));
                        let r = (radius - half).max(0.);
                        canvas.draw_rrect(RRect::new_rect_xy(edge, r, r), &paint);
                    }
                }
                Op::Text {
                    x,
                    y,
                    color: tint,
                    glyphs,
                } => {
                    let mut paint = Paint::new(color(*tint), None);
                    paint.set_anti_alias(true);
                    let key = |g: &Glyph| (g.face, g.weight, g.size.to_bits());
                    for run in glyphs.chunk_by(|a, b| key(a) == key(b)) {
                        let mut font = Font::new(self.typeface(fonts, &run[0])?, run[0].size);
                        font.set_edging(font::Edging::AntiAlias)
                            .set_subpixel(true)
                            .set_hinting(FontHinting::None);
                        let ids: Vec<_> = run.iter().map(|g| g.id).collect();
                        let at: Vec<_> = run.iter().map(|g| Point::new(g.x, g.y)).collect();
                        canvas.draw_glyphs_at(
                            &ids,
                            at.as_slice(),
                            Point::new(*x, *y),
                            &font,
                            &paint,
                        );
                    }
                }
                Op::Icon {
                    rect: area,
                    path,
                    color: tint,
                    stroke,
                } => {
                    let shape = Path::from_svg(path).ok_or("icon path")?;
                    let mut paint = Paint::new(color(*tint), None);
                    paint
                        .set_anti_alias(true)
                        .set_style(PaintStyle::Stroke)
                        .set_stroke_width(*stroke)
                        .set_stroke_cap(PaintCap::Round)
                        .set_stroke_join(PaintJoin::Round);
                    canvas.save();
                    canvas.translate((area[0], area[1]));
                    canvas.scale((area[2] / 24., area[3] / 24.));
                    canvas.draw_path(&shape, &paint);
                    canvas.restore();
                }
            }
        }
        Ok(())
    }

    /// CPU fallback: premultiplied RGBA8, top row first.
    pub fn raster(
        &mut self,
        fonts: &Fonts,
        ops: &[Op],
        (width, height): (u32, u32),
        out: &mut [u8],
    ) -> Result<(), String> {
        self.raster_region(fonts, ops, [0, 0, width, height], out)
    }

    /// Only the output pixels in `[x, y, width, height]`, tightly packed.
    pub fn raster_region(
        &mut self,
        fonts: &Fonts,
        ops: &[Op],
        [x, y, width, height]: [u32; 4],
        out: &mut [u8],
    ) -> Result<(), String> {
        out.fill(0);
        let mut surface = surfaces::wrap_pixels(&rgba8(width, height), out, None, None)
            .ok_or("raster surface")?;
        surface.canvas().translate((-(x as f32), -(y as f32)));
        self.draw(fonts, ops, surface.canvas(), None)
    }
}

#[cfg(feature = "gl")]
pub use gl::Gpu;

#[cfg(feature = "gl")]
mod gl {
    use super::*;
    use skia_safe::gpu::{self, DirectContext, Mipmapped, SurfaceOrigin, backend_textures, gl};
    use std::ffi::{CStr, c_void};

    const TEXTURE_2D: u32 = 0x0DE1;
    const TEXTURE_EXTERNAL_OES: u32 = 0x8D65;
    const RGBA8: u32 = 0x8058;

    /// Skia on the GL context that is current on this thread. It neither
    /// creates nor destroys a context and must stay on this thread:
    ///
    /// ```compile_fail
    /// fn sendable<T: Send>() {}
    /// sendable::<bilikara_skia_overlay_poc::skia::Gpu>();
    /// ```
    pub struct Gpu {
        pub context: DirectContext,
        painter: Painter,
    }
    impl Gpu {
        /// `samples` is Skia's internal multisampling for paths: its default is
        /// 4, which draws into a second, multisampled buffer and resolves it.
        pub fn new(load: impl Fn(&CStr) -> *const c_void, samples: i32) -> Result<Self, String> {
            let interface = gl::Interface::new_load_with_cstr(load).ok_or("GL interface")?;
            let mut options = gpu::ContextOptions::default();
            options.internal_multisample_count = samples;
            let context =
                gpu::direct_contexts::make_gl(interface, &options).ok_or("Ganesh context")?;
            Ok(Self {
                context,
                painter: Painter::default(),
            })
        }

        fn info(target: u32, id: u32) -> gl::TextureInfo {
            gl::TextureInfo {
                format: RGBA8,
                ..gl::TextureInfo::from_target_and_id(target, id)
            }
        }

        /// Replaces the contents of the platform's `texture`, first row on top
        /// like today's `glTexImage2D` upload, and submits without waiting.
        pub fn draw_texture(
            &mut self,
            fonts: &Fonts,
            ops: &[Op],
            texture: u32,
            (width, height): (u32, u32),
        ) -> Result<(), String> {
            // The platform drew with this context since the last call.
            self.context.reset(None);
            let target = unsafe {
                backend_textures::make_gl(
                    (width as i32, height as i32),
                    Mipmapped::No,
                    Self::info(TEXTURE_2D, texture),
                    "overlay",
                )
            };
            let mut surface = gpu::surfaces::wrap_backend_texture(
                &mut self.context,
                &target,
                SurfaceOrigin::TopLeft,
                None,
                skia_safe::ColorType::RGBA8888,
                None,
                None,
            )
            .ok_or("texture surface")?;
            surface.canvas().clear(Color4f::new(0., 0., 0., 0.));
            self.painter.draw(fonts, ops, surface.canvas(), None)?;
            self.context
                .flush_and_submit()
                .map_err(|e| format!("{e:?}"))?;
            Ok(())
        }

        /// Draws over the picture already in framebuffer `target`, blurring the
        /// decoder's external texture under the panels.
        pub fn draw_over_video(
            &mut self,
            fonts: &Fonts,
            ops: &[Op],
            (target, (width, height)): (u32, (u32, u32)),
            (video, video_size): (u32, (i32, i32)),
            sigma: f32,
        ) -> Result<(), String> {
            self.context.reset(None);
            let framebuffer = gl::FramebufferInfo {
                format: RGBA8,
                ..gl::FramebufferInfo::from_fboid(target)
            };
            let target = gpu::backend_render_targets::make_gl(
                (width as i32, height as i32),
                0,
                0, // the encoder surface has no stencil bits
                framebuffer,
            );
            let mut surface = gpu::surfaces::wrap_backend_render_target(
                &mut self.context,
                &target,
                SurfaceOrigin::BottomLeft,
                skia_safe::ColorType::RGBA8888,
                None,
                None,
            )
            .ok_or("framebuffer surface")?;
            let source = unsafe {
                backend_textures::make_gl(
                    video_size,
                    Mipmapped::No,
                    Self::info(TEXTURE_EXTERNAL_OES, video),
                    "video",
                )
            };
            let video = gpu::images::borrow_texture_from(
                &mut self.context,
                &source,
                SurfaceOrigin::TopLeft,
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Opaque,
                None,
            )
            .ok_or("external texture image")?;
            let backdrop = Backdrop {
                video: &video,
                fit: [0., 0., width as f32, height as f32],
                sigma,
            };
            self.painter
                .draw(fonts, ops, surface.canvas(), Some(&backdrop))?;
            self.context
                .flush_and_submit()
                .map_err(|e| format!("{e:?}"))?;
            Ok(())
        }
    }
}

/// What the platform hands over on Apple systems: its device, queue and the
/// `MTLTexture` it imported from a `CVPixelBuffer`. Type-checked only.
#[cfg(feature = "metal")]
pub mod metal {
    use super::*;
    use skia_safe::gpu::{self, DirectContext, Mipmapped, SurfaceOrigin, backend_textures, mtl};

    /// # Safety
    /// `device`, `queue` are live `MTLDevice` / `MTLCommandQueue` pointers.
    pub unsafe fn context(device: mtl::Handle, queue: mtl::Handle) -> Option<DirectContext> {
        let backend = unsafe { mtl::BackendContext::new(device, queue) };
        gpu::direct_contexts::make_metal(&backend, None)
    }

    /// # Safety
    /// `texture` is a live BGRA8 `MTLTexture` with render-target usage, of the context's device.
    pub unsafe fn draw(
        context: &mut DirectContext,
        painter: &mut Painter,
        (fonts, ops): (&Fonts, &[Op]),
        texture: mtl::Handle,
        size: (i32, i32),
    ) -> Result<(), String> {
        let info = unsafe { mtl::TextureInfo::new(texture) };
        let target = unsafe { backend_textures::make_mtl(size, Mipmapped::No, &info, "overlay") };
        let mut surface = gpu::surfaces::wrap_backend_texture(
            context,
            &target,
            SurfaceOrigin::TopLeft,
            None,
            skia_safe::ColorType::BGRA8888,
            None,
            None,
        )
        .ok_or("texture surface")?;
        surface.canvas().clear(Color4f::new(0., 0., 0., 0.));
        painter.draw(fonts, ops, surface.canvas(), None)?;
        context.flush_and_submit().map_err(|e| format!("{e:?}"))?;
        Ok(())
    }
}

/// Direct3D 12 only: the binding has no D3D11 types at all. Type-checked only.
#[cfg(all(feature = "d3d", windows))]
pub mod d3d {
    use super::*;
    use skia_safe::gpu::{self, DirectContext, SurfaceOrigin, backend_textures, d3d};

    /// # Safety
    /// `backend` holds one adapter's live D3D12 device and queue.
    pub unsafe fn context(backend: &d3d::BackendContext) -> Option<DirectContext> {
        unsafe { gpu::direct_contexts::make_d3d(backend, None) }
    }

    pub fn draw(
        context: &mut DirectContext,
        painter: &mut Painter,
        (fonts, ops): (&Fonts, &[Op]),
        texture: &d3d::TextureResourceInfo,
        size: (i32, i32),
    ) -> Result<(), String> {
        let target = backend_textures::make_d3d(size, texture, "overlay");
        let mut surface = gpu::surfaces::wrap_backend_texture(
            context,
            &target,
            SurfaceOrigin::TopLeft,
            None,
            skia_safe::ColorType::BGRA8888,
            None,
            None,
        )
        .ok_or("texture surface")?;
        surface.canvas().clear(Color4f::new(0., 0., 0., 0.));
        painter.draw(fonts, ops, surface.canvas(), None)?;
        context.flush_and_submit().map_err(|e| format!("{e:?}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::{State, layout};

    #[test]
    fn a_region_has_the_pixels_of_the_whole_picture() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../static/fonts/SourceHanSans-VF.ttf"
        );
        let mut fonts = Fonts::new(std::fs::read(path).unwrap());
        let (width, height) = (1280, 720);
        let ops = layout(&mut fonts, &State::sample("dark"), (width, height));
        let mut painter = Painter::default();
        let mut whole = vec![0; (width * height * 4) as usize];
        painter
            .raster(&fonts, &ops, (width, height), &mut whole)
            .unwrap();
        let (mut covered, mut differing) = (0, 0);
        for op in &ops {
            let Op::Panel {
                rect,
                backdrop: true,
                ..
            } = op
            else {
                continue;
            };
            let area @ [x, y, w, h] = rect.map(|v| v as u32);
            let mut part = vec![0; (w * h * 4) as usize];
            painter
                .raster_region(&fonts, &ops, area, &mut part)
                .unwrap();
            for row in 0..h {
                let at = (((y + row) * width + x) * 4) as usize;
                let from = (row * w * 4) as usize;
                let bytes = (w * 4) as usize;
                for (a, b) in whole[at..at + bytes].iter().zip(&part[from..from + bytes]) {
                    differing += usize::from(a != b);
                    // Coverage on curves is rounded again after the shift.
                    assert!(a.abs_diff(*b) <= 8, "row {row}: {a} {b}");
                }
                covered += part[from..from + bytes]
                    .chunks(4)
                    .filter(|p| p[3] != 0)
                    .count();
            }
        }
        // Nothing is drawn outside the two panels.
        assert_eq!(covered, whole.chunks(4).filter(|p| p[3] != 0).count());
        assert!(covered > 10_000 && differing < 40, "{covered} {differing}");
    }
}
