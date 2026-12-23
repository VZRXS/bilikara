//! `compare` draws one overlay state with both backends and reports every
//! readback, upload and wait Skia caused. `bench` times them. `encode` sends
//! the composed texture to NVENC (feature `nvenc`). See README.md.
use bilikara_skia_overlay_poc::{
    host::{Host, take_counts},
    skia::{Backdrop, Gpu, Painter, rgba8},
    stage::{Op, State, layout},
    text::Fonts,
};
use serde_json::{Value, json};
use skia_safe::{Data, EncodedImageFormat, images, surfaces};
use std::{path::PathBuf, time::Instant};

type Result<T> = std::result::Result<T, String>;

#[derive(Default)]
struct Args {
    command: String,
    font: PathBuf,
    out: Option<PathBuf>,
    theme: String,
    size: (u32, u32),
    gles: i32,
    gpu: Option<String>,
    require: Option<String>,
    frames: usize,
    samples: i32,
}
fn args() -> Result<Args> {
    let mut args = std::env::args().skip(1);
    let mut out = Args {
        command: args.next().ok_or("compare | bench")?,
        theme: "dark".into(),
        size: (1920, 1080),
        gles: 2,
        frames: 300,
        ..Args::default()
    };
    while let Some(key) = args.next() {
        let value = args.next().ok_or(format!("{key} needs a value"))?;
        let bad = |e: std::num::ParseIntError| format!("{key}: {e}");
        match key.as_str() {
            "--font" => out.font = value.into(),
            "--out" => out.out = Some(value.into()),
            "--theme" => out.theme = value,
            "--samples" => out.samples = value.parse().map_err(bad)?,
            "--gles" => out.gles = value.parse().map_err(bad)?,
            "--gpu" => out.gpu = Some(value),
            "--require" => out.require = Some(value),
            "--frames" => out.frames = value.parse().map_err(bad)?,
            "--size" => {
                let (w, h) = value.split_once('x').ok_or("--size WxH")?;
                out.size = (w.parse().map_err(bad)?, h.parse().map_err(bad)?);
            }
            _ => return Err(format!("unknown {key}")),
        }
    }
    Ok(out)
}

fn save(args: &Args, name: &str, rgba: &[u8]) -> Result<()> {
    let Some(dir) = &args.out else { return Ok(()) };
    let (w, h) = args.size;
    let image = images::raster_from_data(&rgba8(w, h), Data::new_copy(rgba), w as usize * 4)
        .ok_or("image")?;
    let png = image
        .encode(None, EncodedImageFormat::PNG, None)
        .ok_or("png")?;
    std::fs::write(dir.join(format!("{name}.png")), png.as_bytes()).map_err(|e| e.to_string())
}

/// Largest and typical channel differences, for each panel and outside them.
fn difference(a: &[u8], b: &[u8], width: u32, ops: &[Op]) -> Value {
    let panels: Vec<[f32; 4]> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Panel {
                rect,
                backdrop: true,
                ..
            } => Some(*rect),
            _ => None,
        })
        .collect();
    let mut areas = vec![(0u32, 0u64, [0u64; 4], 0u64); panels.len() + 1];
    for (at, (p, q)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        let (x, y) = ((at as u32 % width) as f32, (at as u32 / width) as f32);
        let area = panels
            .iter()
            .position(|[l, t, w, h]| {
                x >= l.floor() && x < (l + w).ceil() && y >= t.floor() && y < (t + h).ceil()
            })
            .unwrap_or(panels.len());
        let d = p
            .iter()
            .zip(q)
            .map(|(p, q)| p.abs_diff(*q))
            .max()
            .unwrap_or(0);
        let entry = &mut areas[area];
        entry.0 = entry.0.max(u32::from(d));
        entry.1 += u64::from(d);
        for (count, limit) in entry.2.iter_mut().zip([0, 1, 8, 32]) {
            *count += u64::from(d > limit);
        }
        entry.3 += 1;
    }
    let names = ["notice", "feedback", "outside"];
    names
        .iter()
        .zip(areas)
        .map(|(name, (max, sum, over, pixels))| {
            let values = json!({ "pixels": pixels, "max": max, "mean": sum as f64 / pixels as f64,
                "over_0": over[0], "over_1": over[1], "over_8": over[2], "over_32": over[3] });
            ((*name).to_owned(), values)
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn host(args: &Args) -> Result<Host> {
    Host::new(
        args.size,
        args.gles,
        args.gpu.as_deref(),
        args.require.as_deref(),
    )
}

fn only(ops: &[Op], kind: usize) -> Vec<Op> {
    ops.iter()
        .filter(|op| {
            kind == match op {
                Op::Panel { .. } => 0,
                Op::Text { .. } => 1,
                Op::Icon { .. } => 2,
            }
        })
        .cloned()
        .collect()
}

fn compare(args: &Args, fonts: &mut Fonts) -> Result<Value> {
    let ops = layout(fonts, &State::sample(&args.theme), args.size);
    let fonts = &*fonts;
    let mut cpu = vec![0; (args.size.0 * args.size.1 * 4) as usize];
    Painter::default().raster(fonts, &ops, args.size, &mut cpu)?;

    let mut host = host(args)?;
    let mut gpu = Gpu::new(host.counted(), args.samples)?;
    let init = take_counts();

    // Transparent texture, then the platform's own composition.
    let before = host.state();
    gpu.draw_texture(fonts, &ops, host.overlay, args.size)?;
    let first = take_counts();
    host.check("skia")?;
    let changed: serde_json::Map<_, _> = before
        .iter()
        .zip(host.state())
        .filter(|(a, b)| a.1 != b.1)
        .map(|(a, b)| (a.0.to_owned(), json!([a.1, b.1])))
        .collect();
    // What a compositor sees that leaves ES 3 state alone.
    let mut unaware = Vec::new();
    for restore in [(false, false), (true, false), (false, true), (true, true)] {
        gpu.draw_texture(fonts, &ops, host.overlay, args.size)?;
        host.restore = restore;
        host.compose(host.encoder.0, Some(host.overlay))?;
        unaware.push((restore, host.read(host.encoder.0, true)));
    }
    take_counts();
    gpu.draw_texture(fonts, &ops, host.overlay, args.size)?;
    let again = take_counts();
    host.compose(host.encoder.0, Some(host.overlay))?;
    let encoded = host.read(host.encoder.0, true);
    let texture = host.read(host.view(host.overlay), false);
    let unaware: Vec<_> = unaware
        .iter()
        .map(|((sampler, divisor), picture)| {
            let black = picture
                .chunks_exact(4)
                .filter(|p| p[..3] == [0, 0, 0])
                .count();
            json!({ "sampler_unbound": sampler, "divisor_reset": divisor, "black_pixels": black,
                "correct": *picture == encoded })
        })
        .collect();

    // Where the two backends differ, one kind of shape at a time.
    let mut kinds = serde_json::Map::new();
    for (name, kind) in [("panels", 0), ("text", 1), ("icon", 2)] {
        let part: Vec<Op> = only(&ops, kind);
        let mut one = vec![0; cpu.len()];
        Painter::default().raster(fonts, &part, args.size, &mut one)?;
        take_counts();
        gpu.draw_texture(fonts, &part, host.overlay, args.size)?;
        let calls = take_counts();
        let drawn = host.read(host.view(host.overlay), false);
        kinds.insert(name.into(), json!({ "difference": difference(&drawn, &one, args.size.0, &ops), "skia_calls": calls }));
    }

    // The same composition from the CPU picture.
    let uploaded = host.texture(bilikara_skia_overlay_poc::host::TEXTURE_2D, Some(args.size));
    host.upload(uploaded, &cpu);
    host.compose(host.encoder.0, Some(uploaded))?;
    let encoded_cpu = host.read(host.encoder.0, true);

    // Panels with the video blurred under them, straight into the target.
    let (framebuffer, _) = host.target()?;
    host.compose(framebuffer, None)?;
    let video = host.read(framebuffer, true);
    let sigma = 12. * args.size.1 as f32 / 1080.;
    take_counts();
    gpu.draw_over_video(fonts, &ops, (framebuffer, args.size), host.video(), sigma)?;
    let blurred = take_counts();
    host.check("skia over video")?;
    let over = host.read(framebuffer, true);
    let mut over_cpu = video.clone();
    {
        let (w, h) = args.size;
        let picture =
            images::raster_from_data(&rgba8(w, h), Data::new_copy(&video), w as usize * 4)
                .ok_or("image")?;
        let mut surface =
            surfaces::wrap_pixels(&rgba8(w, h), &mut over_cpu, None, None).ok_or("surface")?;
        let under = Backdrop {
            video: &picture,
            fit: [0., 0., w as f32, h as f32],
            sigma,
        };
        Painter::default().draw(fonts, &ops, surface.canvas(), Some(&under))?;
    }

    for (name, picture) in [
        ("overlay-gpu", &texture),
        ("overlay-cpu", &cpu),
        ("composed-gpu", &encoded),
        ("composed-cpu", &encoded_cpu),
        ("blur-gpu", &over),
        ("blur-cpu", &over_cpu),
    ] {
        save(args, name, picture)?;
    }
    let cache = gpu.context.resource_cache_usage();
    // A lost context: Skia must not touch GL objects any more.
    gpu.context.abandon();
    drop(gpu);
    let abandoned = take_counts();

    Ok(json!({
        "gl": host.describe(),
        "requested_client_version": args.gles,
        "skia_calls": { "context": init, "first_draw": first, "same_draw_again": again,
            "blur_over_video": blurred, "after_abandon": abandoned },
        "state_left_changed": changed,
        "composition_after_skia": unaware,
        "skia_cache_bytes": cache.resource_bytes,
        "by_kind": kinds,
        "difference": {
            "overlay": difference(&texture, &cpu, args.size.0, &ops),
            "composed": difference(&encoded, &encoded_cpu, args.size.0, &ops),
            "blur": difference(&over, &over_cpu, args.size.0, &ops),
        },
    }))
}

fn percentiles(mut us: Vec<f64>) -> Value {
    us.sort_by(f64::total_cmp);
    let at = |q: f64| (us[((us.len() - 1) as f64 * q).round() as usize] * 10.).round() / 10.;
    json!({ "n": us.len(), "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": at(1.) })
}

/// Worst case: the picture changes in every frame. Times in microseconds.
fn bench(args: &Args, fonts: &mut Fonts) -> Result<Value> {
    let mut state = State::sample(&args.theme);
    let mut lists = Vec::new();
    let mut shaping = Vec::new();
    for n in 0..args.frames {
        state.feedback.1 = format!("{}%", n % 101);
        let begun = Instant::now();
        lists.push(layout(fonts, &state, args.size));
        shaping.push(begun.elapsed().as_secs_f64() * 1e6);
    }
    let fonts = &*fonts;
    let host = host(args)?;
    let mut gpu = Gpu::new(host.counted(), args.samples)?;
    // One texture per method: a driver may move one that both the CPU and the
    // GPU write, and that would be charged to whichever comes next.
    let [whole, parts] = [(); 2]
        .map(|()| host.texture(bilikara_skia_overlay_poc::host::TEXTURE_2D, Some(args.size)));
    for texture in [whole, parts] {
        host.compose(host.encoder.0, Some(texture))?;
    }
    let mut painter = Painter::default();
    let mut cpu = vec![0; (args.size.0 * args.size.1 * 4) as usize];
    let mut times: Vec<(&str, Vec<f64>)> = [
        "cpu_raster",
        "cpu_upload_call",
        "cpu_upload_done",
        "gpu_draw_call",
        "gpu_draw_done",
        "compose_only_done",
        "gpu_blur_call",
        "gpu_blur_done",
        "cpu_regions_raster",
        "cpu_regions_upload_call",
        "cpu_regions_upload_done",
    ]
    .map(|name| (name, Vec::new()))
    .into();
    let mut add = |at: usize, from: Instant| times[at].1.push(from.elapsed().as_secs_f64() * 1e6);
    let mut first = json!({});
    let mut regions: Vec<([u32; 4], Vec<u8>)> = Vec::new();
    for (n, ops) in lists.iter().enumerate() {
        let begun = Instant::now();
        painter.raster(fonts, ops, args.size, &mut cpu)?;
        let raster = begun;
        // The first pass loads fonts, compiles shaders and fills the atlas.
        let warm = n >= 5;
        if warm {
            add(0, raster)
        }
        host.finish();
        let begun = Instant::now();
        host.upload(whole, &cpu);
        if warm {
            add(1, begun)
        }
        host.finish();
        if warm {
            add(2, begun)
        }

        let begun = Instant::now();
        gpu.draw_texture(fonts, ops, host.overlay, args.size)?;
        if warm {
            add(3, begun)
        }
        host.finish();
        if warm {
            add(4, begun)
        }
        if n == 0 {
            first = json!({ "gpu_draw_done": begun.elapsed().as_secs_f64() * 1e6 })
        }

        let begun = Instant::now();
        host.compose(host.encoder.0, Some(host.overlay))?;
        host.finish();
        if warm {
            add(5, begun)
        }

        // Both panels and nothing else, as separate small uploads.
        let begun = Instant::now();
        regions.clear();
        for op in ops {
            if let Op::Panel {
                rect,
                backdrop: true,
                ..
            } = op
            {
                let area = rect.map(|v| v as u32);
                let mut pixels = vec![0; (area[2] * area[3] * 4) as usize];
                painter.raster_region(fonts, ops, area, &mut pixels)?;
                regions.push((area, pixels));
            }
        }
        if warm {
            add(8, begun);
        }
        let begun = Instant::now();
        for (area, pixels) in &regions {
            host.upload_region(parts, *area, pixels);
        }
        if warm {
            add(9, begun);
        }
        host.finish();
        if warm {
            add(10, begun);
        }

        host.compose(host.encoder.0, None)?;
        host.finish();
        let begun = Instant::now();
        gpu.draw_over_video(
            fonts,
            ops,
            (host.encoder.0, args.size),
            host.video(),
            12. * args.size.1 as f32 / 1080.,
        )?;
        if warm {
            add(6, begun)
        }
        host.finish();
        if warm {
            add(7, begun)
        }
    }
    let us: serde_json::Map<_, _> = times
        .into_iter()
        .map(|(name, t)| (name.to_owned(), percentiles(t)))
        .collect();
    Ok(
        json!({ "gl": host.describe(), "size": [args.size.0, args.size.1], "shaping_us": percentiles(shaping),
        "region_bytes": regions.iter().map(|(_, pixels)| pixels.len()).sum::<usize>(),
        "us": us, "first_us": first, "skia_calls": take_counts() }),
    )
}

/// Overlay texture, composition and NVENC on one GL context, new overlay
/// content in every frame. The bitstream goes to `overlay.h264`; only after the
/// last frame is the composed picture read back, to check the decoded one.
#[cfg(feature = "nvenc")]
fn encode(args: &Args, fonts: &mut Fonts) -> Result<Value> {
    use std::ffi::{CStr, CString, c_char, c_void};
    unsafe extern "C" {
        fn nvenc_open(w: u32, h: u32, texture: u32, error: *mut c_char) -> *mut c_void;
        fn nvenc_encode(
            e: *mut c_void,
            index: u64,
            file: *mut libc::FILE,
            error: *mut c_char,
        ) -> usize;
        fn nvenc_close(e: *mut c_void);
    }
    let mut error = [0 as c_char; 256];
    let text = |error: &[c_char; 256]| {
        unsafe { CStr::from_ptr(error.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    };
    let dir = args.out.as_ref().ok_or("--out")?;
    let mut state = State::sample(&args.theme);
    let lists: Vec<_> = (0..args.frames)
        .map(|n| {
            state.feedback.1 = format!("{}%", n % 101);
            layout(fonts, &state, args.size)
        })
        .collect();
    let mut host = host(args)?;
    host.top_down = true;
    let mut gpu = Gpu::new(host.counted(), args.samples)?;
    let encoder =
        unsafe { nvenc_open(args.size.0, args.size.1, host.encoder.1, error.as_mut_ptr()) };
    if encoder.is_null() {
        return Err(text(&error));
    }
    let path = CString::new(dir.join("overlay.h264").to_string_lossy().as_bytes())
        .map_err(|e| e.to_string())?;
    let file = unsafe { libc::fopen(path.as_ptr(), c"wb".as_ptr()) };
    if file.is_null() {
        return Err("overlay.h264".into());
    }
    let (mut draw, mut encoded, mut total, mut bytes) = (Vec::new(), Vec::new(), Vec::new(), 0);
    take_counts();
    let mut result = Ok(());
    for (n, ops) in lists.iter().enumerate() {
        let begun = Instant::now();
        gpu.draw_texture(fonts, ops, host.overlay, args.size)?;
        host.compose(host.encoder.0, Some(host.overlay))?;
        let submitted = Instant::now();
        let size = unsafe { nvenc_encode(encoder, n as u64, file, error.as_mut_ptr()) };
        if size == 0 {
            result = Err(text(&error));
            break;
        }
        bytes += size;
        if n >= 5 {
            draw.push((submitted - begun).as_secs_f64() * 1e6);
            encoded.push(submitted.elapsed().as_secs_f64() * 1e6);
            total.push(begun.elapsed().as_secs_f64() * 1e6);
        }
    }
    let calls = take_counts();
    unsafe {
        libc::fclose(file);
        nvenc_close(encoder);
    }
    result?;
    save(args, "last-composed", &host.read(host.encoder.0, false))?;
    Ok(
        json!({ "gl": host.describe(), "size": [args.size.0, args.size.1], "frames": args.frames,
        "bitstream_bytes": bytes, "skia_calls": calls,
        "us": { "draw_and_compose_call": percentiles(draw), "map_encode_lock": percentiles(encoded),
            "whole_frame": percentiles(total) } }),
    )
}

fn main() {
    let run = || -> Result<Value> {
        let args = args()?;
        let font = std::fs::read(&args.font).map_err(|e| format!("--font: {e}"))?;
        let mut fonts = Fonts::new(font);
        match args.command.as_str() {
            "compare" => compare(&args, &mut fonts),
            "bench" => bench(&args, &mut fonts),
            #[cfg(feature = "nvenc")]
            "encode" => encode(&args, &mut fonts),
            other => Err(format!("unknown command {other}")),
        }
    };
    match run() {
        Ok(report) => println!("{report:#}"),
        Err(error) => {
            eprintln!("skia-overlay: {error}");
            std::process::exit(1);
        }
    }
}
