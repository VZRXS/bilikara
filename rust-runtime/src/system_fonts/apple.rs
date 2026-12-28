// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Core Text on macOS and iOS.

use super::font_file;
use cosmic_text::{CacheKey, FontSystem, SwashContent, SwashImage, fontdb};
use std::{
    collections::HashMap,
    ffi::{c_char, c_void},
    ptr::{NonNull, null},
    sync::Arc,
};

type Raw = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    origin: Point,
    width: f64,
    height: f64,
}
#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Raw);
    fn CFStringCreateWithBytes(
        allocator: Raw,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> Raw;
    fn CFStringGetLength(string: Raw) -> isize;
    fn CFStringGetCString(string: Raw, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFDataGetLength(data: Raw) -> isize;
    fn CFDataGetBytePtr(data: Raw) -> *const u8;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> Raw;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        component_bits: usize,
        row_bytes: usize,
        space: Raw,
        info: u32,
    ) -> Raw;
    fn CGContextSetRGBFillColor(context: Raw, red: f64, green: f64, blue: f64, alpha: f64);
}
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontCreateWithName(name: Raw, size: f64, matrix: Raw) -> Raw;
    fn CTFontCreateForString(font: Raw, string: Raw, range: Range) -> Raw;
    fn CTFontCreateCopyWithAttributes(font: Raw, size: f64, matrix: Raw, attributes: Raw) -> Raw;
    fn CTFontCopyPostScriptName(font: Raw) -> Raw;
    fn CTFontCopyTable(font: Raw, tag: u32, options: u32) -> Raw;
    fn CTFontGetSymbolicTraits(font: Raw) -> u32;
    fn CTFontGetBoundingRectsForGlyphs(
        font: Raw,
        orientation: u32,
        glyphs: *const u16,
        rects: *mut Rect,
        count: isize,
    ) -> Rect;
    fn CTFontDrawGlyphs(
        font: Raw,
        glyphs: *const u16,
        positions: *const Point,
        count: usize,
        context: Raw,
    );
}

const UTF8: u32 = 0x0800_0100;
const HORIZONTAL: u32 = 1;
const COLOR_GLYPHS: u32 = 1 << 13;
const PREMULTIPLIED_LAST: u32 = 1;

/// One reference that this value owns.
struct Owned(NonNull<c_void>);
// Core Foundation counts references atomically, and a `CTFont` never changes.
unsafe impl Send for Owned {}
impl Owned {
    /// Of a "create" or "copy" function.
    fn new(object: Raw) -> Option<Self> {
        NonNull::new(object.cast_mut()).map(Self)
    }
    fn raw(&self) -> Raw {
        self.0.as_ptr()
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.raw()) }
    }
}

fn string(value: &str) -> Option<Owned> {
    let length = value.len() as isize;
    Owned::new(unsafe { CFStringCreateWithBytes(null(), value.as_ptr(), length, UTF8, 0) })
}

/// What the text engine reads to choose glyphs and to place them. The outlines
/// and pictures stay with the system; those of the emoji fill 100 MB and more.
const TABLES: [&[u8; 4]; 19] = [
    b"head", b"hhea", b"hmtx", b"maxp", b"cmap", b"OS/2", b"GDEF", b"GSUB", b"GPOS", b"morx",
    b"mort", b"kerx", b"kern", b"ankr", b"feat", b"fvar", b"avar", b"HVAR", b"MVAR",
];

struct Font {
    name: String,
    font: Owned,
    faces: Vec<fontdb::ID>,
    color: bool,
}

#[derive(Default)]
pub(super) struct Fonts {
    known: Vec<Font>,
    /// Characters that were asked for, bold or not. `None`: no font has them.
    asked: HashMap<(String, bool), Option<usize>>,
}

impl Fonts {
    pub fn owns(&self, face: fontdb::ID) -> bool {
        self.known.iter().any(|font| font.faces.contains(&face))
    }

    /// The family to set `text` in, or nothing if no font of the system has it.
    pub fn lend(
        &mut self,
        system: &mut FontSystem,
        text: &str,
        weight: fontdb::Weight,
    ) -> Option<String> {
        let ask = (text.to_owned(), weight.0 >= 600);
        let known = match self.asked.get(&ask) {
            Some(known) => *known,
            None => {
                let known = self.find(text, ask.1);
                self.asked.insert(ask, known);
                known
            }
        };
        let font = self.known.get_mut(known?)?;
        // The engine takes a named family only at exactly the weight it asks for.
        let has = |id: &fontdb::ID| system.db().face(*id).is_some_and(|f| f.weight == weight);
        if !font.faces.iter().any(has) {
            let info = match font.faces.first().and_then(|id| system.db().face(*id)) {
                Some(face) => face.clone(),
                None => face(&font.name, &font.font),
            };
            let info = fontdb::FaceInfo { weight, ..info };
            font.faces.push(system.db_mut().push_face_info(info));
        }
        Some(font.name.clone())
    }

    fn find(&mut self, text: &str, bold: bool) -> Option<usize> {
        // It has much Latin itself, and the system's own list behind it.
        let base = string(["HelveticaNeue", "HelveticaNeue-Bold"][usize::from(bold)])?;
        let base = Owned::new(unsafe { CTFontCreateWithName(base.raw(), 16., null()) })?;
        let text = string(text)?;
        let range = Range {
            location: 0,
            length: unsafe { CFStringGetLength(text.raw()) },
        };
        let font = unsafe { CTFontCreateForString(base.raw(), text.raw(), range) };
        let font = Owned::new(font)?;
        let name = Owned::new(unsafe { CTFontCopyPostScriptName(font.raw()) })?;
        let mut bytes = [0_u8; 256];
        let (buffer, size) = (bytes.as_mut_ptr().cast(), bytes.len() as isize);
        if unsafe { CFStringGetCString(name.raw(), buffer, size, UTF8) } == 0 {
            return None;
        }
        let end = bytes.iter().position(|byte| *byte == 0)?;
        let name = std::str::from_utf8(&bytes[..end]).ok()?;
        // Its boxes are what this module is there to avoid.
        if name.is_empty() || name.contains("LastResort") {
            return None;
        }
        // No installed font has such a name.
        let name = format!("system:{name}");
        if let Some(at) = self.known.iter().position(|font| font.name == name) {
            return Some(at);
        }
        let color = unsafe { CTFontGetSymbolicTraits(font.raw()) } & COLOR_GLYPHS != 0;
        self.known.push(Font {
            name,
            font,
            faces: Vec::new(),
            color,
        });
        Some(self.known.len() - 1)
    }

    /// The glyph if it is of a lent font, drawn the way the engine draws its own.
    pub fn image(&self, key: CacheKey) -> Option<SwashImage> {
        let font = (self.known.iter()).find(|font| font.faces.contains(&key.font_id))?;
        let size = f64::from(f32::from_bits(key.font_size_bits));
        let sized =
            unsafe { CTFontCreateCopyWithAttributes(font.font.raw(), size, null(), null()) };
        let sized = Owned::new(sized)?;
        let glyph = key.glyph_id;
        let mut ink = Rect::default();
        unsafe { CTFontGetBoundingRectsForGlyphs(sized.raw(), HORIZONTAL, &glyph, &mut ink, 1) };
        let mut image = SwashImage::new();
        if !(ink.width > 0. && ink.height > 0. && ink.width.max(ink.height) < 4096.) {
            // A space, or nothing that could be drawn.
            return Some(image);
        }
        let shift = Point {
            x: f64::from(key.x_bin.as_float()),
            y: f64::from(key.y_bin.as_float()),
        };
        // One pixel of room around it for smoothed edges.
        let left = (ink.origin.x + shift.x).floor() - 1.;
        let bottom = (ink.origin.y + shift.y).floor() - 1.;
        let width = ((ink.origin.x + shift.x + ink.width).ceil() + 1. - left) as usize;
        let height = ((ink.origin.y + shift.y + ink.height).ceil() + 1. - bottom) as usize;
        let mut rgba = vec![0_u8; width * height * 4];
        let space = Owned::new(unsafe { CGColorSpaceCreateDeviceRGB() })?;
        let context = Owned::new(unsafe {
            let data = rgba.as_mut_ptr().cast();
            CGBitmapContextCreate(
                data,
                width,
                height,
                8,
                width * 4,
                space.raw(),
                PREMULTIPLIED_LAST,
            )
        })?;
        let at = Point {
            x: shift.x - left,
            y: shift.y - bottom,
        };
        unsafe {
            CGContextSetRGBFillColor(context.raw(), 1., 1., 1., 1.);
            CTFontDrawGlyphs(sized.raw(), &glyph, &at, 1, context.raw());
        }
        drop(context);
        image.placement.left = left as i32;
        image.placement.top = bottom as i32 + height as i32;
        image.placement.width = width as u32;
        image.placement.height = height as u32;
        if font.color {
            // The engine's own colors are not multiplied by their opacity.
            for pixel in rgba.chunks_exact_mut(4).filter(|pixel| pixel[3] > 0) {
                let alpha = u32::from(pixel[3]);
                for value in &mut pixel[..3] {
                    *value = ((u32::from(*value) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
            image.content = SwashContent::Color;
            image.data = rgba;
        } else {
            image.content = SwashContent::Mask;
            image.data = rgba.chunks_exact(4).map(|pixel| pixel[3]).collect();
        }
        Some(image)
    }
}

fn face(name: &str, font: &Owned) -> fontdb::FaceInfo {
    let tables = TABLES.iter().filter_map(|tag| {
        let data = unsafe { CTFontCopyTable(font.raw(), u32::from_be_bytes(**tag), 0) };
        let data = Owned::new(data)?;
        let (start, length) =
            unsafe { (CFDataGetBytePtr(data.raw()), CFDataGetLength(data.raw())) };
        if start.is_null() || length <= 0 {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(start, length as usize) };
        Some((**tag, bytes.to_vec()))
    });
    fontdb::FaceInfo {
        id: fontdb::ID::dummy(),
        source: fontdb::Source::Binary(Arc::new(font_file(tables.collect()))),
        index: 0,
        families: vec![(name.to_owned(), fontdb::Language::English_UnitedStates)],
        post_script_name: name.to_owned(),
        style: fontdb::Style::Normal,
        weight: fontdb::Weight::NORMAL,
        stretch: fontdb::Stretch::Normal,
        monospaced: false,
    }
}
