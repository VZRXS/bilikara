// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    cell::Cell,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[test]
fn header_limit_applies_before_pixel_allocation() {
    assert_eq!(dimensions(2_000, 3_000), Some(()));
    assert_eq!(dimensions(4_000, 3_000), Some(()));
    assert_eq!(dimensions(4_001, 3_000), None);
    assert_eq!(dimensions(8_192, 1_464), Some(()));
    assert_eq!(dimensions(8_193, 1), None);
}

#[test]
fn adam7_passes_and_grayscale_alpha_use_the_correct_rgb_positions() {
    // A 5x5 RGBA fixture. All seven passes contribute pixels, with a
    // fully transparent left column and distinct x and y color channels.
    let bytes = STANDARD
        .decode(concat!(
            "iVBORw0KGgoAAAANSUhEUgAAAAUAAAAFCAYAAAH6aBZzAAAATUlEQVR4nB2KMREAMQzD",
            "PAtJ5iApiIAIksyFE1b+62+yLElIKyxdtBer3qpHOqgO3oOVwvOuPHh+c/H8XaAMXIE",
            "n8MaTjbJxNZ7G2/gDii4me5NNZiQAAAAASUVORK5CYII="
        ))
        .unwrap();
    let rgb = png(&bytes, &|| false).unwrap().0.into_rgb8();
    for (x, y, pixel) in rgb.enumerate_pixels() {
        let expected = if x == 0 {
            [0; 3]
        } else {
            [x as u8 * 50, y as u8 * 40, 10]
        };
        assert_eq!(pixel.0, expected);
    }
    let mut row = [0; 9];
    rgb_row(&[99, 0, 120, 128, 222, 255], 2, &mut row).unwrap();
    assert_eq!(row, [0, 0, 0, 60, 60, 60, 222, 222, 222]);
}

#[test]
fn scaling_checks_for_cancellation_between_output_rows() {
    let image = DynamicImage::new_rgb8(900, 600);
    let checks = Cell::new(0);
    let result = scale(image, &|| {
        checks.set(checks.get() + 1);
        checks.get() == 5
    });
    assert!(result.is_none());
    assert_eq!(checks.get(), 5);
}

fn transparent_poster() -> Vec<u8> {
    let mut bytes = Vec::new();
    let (w, h) = (8192, 1464);
    let mut encoder = png::Encoder::new(&mut bytes, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::High);
    encoder.set_filter(png::Filter::NoFilter);
    let mut pixels = vec![0; w as usize * h as usize * 4];
    for row in pixels.chunks_exact_mut(w as usize * 4).skip(640).take(184) {
        for pixel in row[3968 * 4..4224 * 4].chunks_exact_mut(4) {
            pixel.copy_from_slice(&[240, 90, 20, 128]);
        }
    }
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    bytes
}

#[test]
fn a_small_compressed_rgba_poster_can_be_cancelled_during_decode_and_retried() {
    let bytes = transparent_poster();
    assert!(bytes.len() < 64 * 1024);
    let cancel = AtomicBool::new(false);
    let (entered, ready) = mpsc::channel();
    let latency = thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let polls = Cell::new(0);
            shrink_until(&bytes, false, || {
                let stop = cancel.load(Ordering::Acquire);
                polls.set(polls.get() + 1);
                // Wait until we're well inside the decoder, past the
                // header and the single compressed input read.
                if polls.get() == 64 {
                    entered.send(()).unwrap();
                }
                stop
            })
        });
        ready.recv_timeout(Duration::from_secs(15)).unwrap();
        let start = Instant::now();
        cancel.store(true, Ordering::Release);
        assert!(worker.join().unwrap().is_none());
        start.elapsed()
    });
    assert!(latency < Duration::from_millis(500), "{latency:?}");
    cancel.store(false, Ordering::Release);
    let restart = Instant::now();
    let jpeg = shrink(&bytes, false, &cancel).unwrap();
    let duration = restart.elapsed();
    let image = image::load_from_memory(&jpeg).unwrap().into_rgb8();
    assert_eq!(image.dimensions(), (320, 57));
    assert!(image.get_pixel(10, 10).0.iter().all(|&v| v <= 5));
    let [r, g, b] = image.get_pixel(160, 28).0;
    assert!(r > 95 && (25..=75).contains(&g) && b < 40);
    println!(
        "8192x1464 RGBA PNG {}B cancel={latency:?} retry={duration:?} JPEG={}B",
        bytes.len(),
        jpeg.len()
    );
}

#[test]
fn a_full_size_jpeg_finishes_one_decode_before_observing_cancellation() {
    // The JPEG decoder has no row API. Measure the whole-frame call on
    // 12 million high-frequency samples, outside fixture generation.
    let (w, h) = (4000, 3000);
    let mut raw = vec![0; w as usize * h as usize * 3];
    let mut value = 7u32;
    for pixel in raw.chunks_exact_mut(3) {
        value = value.wrapping_mul(1664525).wrapping_add(1013904223);
        pixel.fill((value >> 24) as u8);
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 55)
        .encode(&raw, w, h, image::ExtendedColorType::Rgb8)
        .unwrap();
    drop(raw);
    assert!(bytes.len() as u64 <= MAX_INPUT);
    let started = Instant::now();
    let decoded = jpg(&bytes, &|| false).unwrap().0;
    let elapsed = started.elapsed();
    assert_eq!((decoded.width(), decoded.height()), (w, h));
    assert!(scale(decoded, &|| true).is_none());
    println!("4000x3000 JPEG {}B whole_decode={elapsed:?}", bytes.len());
}
