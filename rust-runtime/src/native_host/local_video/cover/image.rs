// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Input codecs see bounded memory, never a path. Decode only after checking
//! the header, and send just freshly encoded RGB pixels to the JPEG writer.
use super::MAX_JPEG;
use image::{
    DynamicImage, ImageDecoder, RgbImage,
    codecs::jpeg::{JpegDecoder, JpegEncoder},
    metadata::Orientation,
};
use std::{
    io::Cursor,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) const MAX_INPUT: u64 = 8 << 20;
const MAX_PIXELS: u32 = 12_000_000;
const EDGE: u32 = 320;

fn dimensions(width: u32, height: u32) -> Option<()> {
    ((1..=8192).contains(&width)
        && (1..=8192).contains(&height)
        && width.checked_mul(height)? <= MAX_PIXELS)
        .then_some(())
}

fn jpg(bytes: &[u8], stopped: &impl Fn() -> bool) -> Option<(DynamicImage, Orientation)> {
    let mut decoder = JpegDecoder::new(Cursor::new(bytes)).ok()?;
    let (w, h) = decoder.dimensions();
    dimensions(w, h)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    if stopped() {
        return None;
    }
    // This JPEG backend exposes a whole-frame decode only. Keep grayscale
    // conversion until after the cancellable resize.
    let pixels = DynamicImage::from_decoder(decoder).ok()?;
    Some((pixels, orientation))
}

// Flatten on black before resizing. Fully transparent colors must not
// become visible in the JPEG. The decoder has already normalized to 8-bit.
fn rgb_row(input: &[u8], channels: usize, output: &mut [u8]) -> Option<()> {
    if channels == 3 {
        output.copy_from_slice(input);
        return Some(());
    }
    let blend = |v: u8, a: u8| (u16::from(v) * u16::from(a) / 255) as u8;
    for (src, dst) in input.chunks_exact(channels).zip(output.chunks_exact_mut(3)) {
        match *src {
            [v] => dst.fill(v),
            [v, a] => dst.fill(blend(v, a)),
            [r, g, b, a] => dst.copy_from_slice(&[blend(r, a), blend(g, a), blend(b, a)]),
            _ => return None,
        }
    }
    Some(())
}

fn png(bytes: &[u8], stopped: &impl Fn() -> bool) -> Option<(DynamicImage, Orientation)> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: 16 << 20 });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let header = decoder.read_header_info().ok()?;
    dimensions(header.width, header.height)?;
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let (w, h) = info
        .frame_control
        .as_ref()
        .map_or((info.width, info.height), |f| (f.width, f.height));
    dimensions(w, h)?;
    let (color, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight || color == png::ColorType::Indexed || stopped() {
        return None;
    }
    let channels = color.samples();
    let stride = w as usize * 3;
    let mut rgb = RgbImage::new(w, h);
    let mut scratch = vec![0; stride];
    let mut offset = 0;
    // A very small compressed input can produce thousands of rows after
    // the last file read. Decode, blend and expand just one row per poll.
    loop {
        if stopped() {
            return None;
        }
        let Some(row) = reader.next_interlaced_row().ok()? else {
            break;
        };
        let input = row.data();
        if !input.len().is_multiple_of(channels) {
            return None;
        }
        let line = scratch.get_mut(..input.len() / channels * 3)?;
        rgb_row(input, channels, line)?;
        match row.interlace() {
            png::InterlaceInfo::Null(_) => {
                if line.len() != stride {
                    return None;
                }
                rgb.get_mut(offset..offset + stride)?.copy_from_slice(line);
                offset += stride;
            }
            png::InterlaceInfo::Adam7(pass) => {
                png::expand_interlaced_row(&mut rgb, stride, line, pass, 24);
            }
        }
    }
    if !reader.info().interlaced && offset != stride * h as usize {
        return None;
    }
    let orientation = reader
        .info()
        .exif_metadata
        .as_deref()
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    Some((DynamicImage::ImageRgb8(rgb), orientation))
}

fn scale(image: DynamicImage, stopped: &impl Fn() -> bool) -> Option<RgbImage> {
    let (w, h) = (image.width(), image.height());
    let longest = w.max(h);
    if longest <= EDGE {
        return Some(image.into_rgb8());
    }
    let fit = |n: u32| ((n * EDGE + longest / 2) / longest).max(1);
    let (width, height) = (fit(w), fit(h));
    let mut output = RgbImage::new(width, height);
    // The box filter assigns every input pixel to one output pixel.
    // Give it one output row's worth of source rows per call.
    let mut y = 0;
    for (i, dst) in output.chunks_exact_mut(width as usize * 3).enumerate() {
        if stopped() {
            return None;
        }
        let end = ((i as u32 + 1) * h).div_ceil(height);
        let band = image.crop_imm(0, y, w, end - y);
        let row = band.thumbnail_exact(width, 1).into_rgb8();
        dst.copy_from_slice(row.as_raw());
        y = end;
    }
    Some(output)
}

pub(super) fn shrink(bytes: &[u8], is_jpg: bool, cancel: &AtomicBool) -> Option<Vec<u8>> {
    shrink_until(bytes, is_jpg, || cancel.load(Ordering::Acquire))
}

fn shrink_until(bytes: &[u8], is_jpg: bool, stopped: impl Fn() -> bool) -> Option<Vec<u8>> {
    if bytes.len() as u64 > MAX_INPUT || stopped() {
        return None;
    }
    let (pixels, orientation) = if is_jpg {
        jpg(bytes, &stopped)
    } else {
        png(bytes, &stopped)
    }?;
    if stopped() {
        return None;
    }
    let mut image = DynamicImage::ImageRgb8(scale(pixels, &stopped)?);
    image.apply_orientation(orientation);
    for quality in [85, 70, 50, 30, 15, 5] {
        if stopped() {
            return None;
        }
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(&image)
            .ok()?;
        if jpeg.len() <= MAX_JPEG {
            return Some(jpeg);
        }
    }
    None
}

#[cfg(test)]
mod tests;
