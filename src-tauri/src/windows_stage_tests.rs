// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The real picture on the screen of a Windows machine: the stage under a window
//! like the ones of the product, read back from the desktop.
use std::{
    ffi::c_void,
    fs::File,
    os::windows::io::AsRawHandle,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

unsafe extern "C" {
    fn bk_windows_stage_create(view: *const c_void) -> *mut c_void;
    fn bk_windows_stage_surface(s: *mut c_void, on: bool, x: f64, y: f64, w: f64, h: f64) -> bool;
    fn bk_windows_stage_reset(stage: *mut c_void, enabled: bool) -> u64;
    fn bk_windows_stage_failed(stage: *mut c_void) -> bool;
    fn bk_windows_stage_release(stage: *mut c_void);
    fn bk_windows_video_open(file: *mut c_void, duration: *mut i64) -> *mut c_void;
    fn bk_windows_video_tick(v: *mut c_void, s: *mut c_void, token: u64, frame: i64) -> i32;
    fn bk_windows_video_close(video: *mut c_void);
}

/// Runs the messages of this thread, as the event loop of the application does.
fn pump(time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One column of the primary screen as (first row, colour), equal rows joined.
fn column(x: i32) -> Vec<(i32, [u8; 3])> {
    unsafe {
        let height = GetSystemMetrics(SM_CYSCREEN);
        let screen = GetDC(std::ptr::null_mut());
        let copy = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, 1, height);
        let old = SelectObject(copy, bitmap as _);
        assert_ne!(BitBlt(copy, 0, 0, 1, height, screen, x, 0, SRCCOPY), 0);
        let rows: Vec<_> = (0..height)
            .map(|y| {
                let [r, g, b, _] = GetPixel(copy, 0, y).to_le_bytes();
                [r, g, b]
            })
            .collect();
        SelectObject(copy, old);
        DeleteObject(bitmap as _);
        DeleteDC(copy);
        ReleaseDC(std::ptr::null_mut(), screen);
        let mut runs: Vec<(i32, [u8; 3])> = Vec::new();
        for (y, color) in rows.into_iter().enumerate() {
            if runs
                .last()
                .is_none_or(|run| run.1.iter().zip(color).any(|(a, b)| a.abs_diff(b) > 24))
            {
                runs.push((y as i32, color));
            }
        }
        runs
    }
}

fn check(window: &tauri::Window) -> Result<(), String> {
    let text = |error: tauri::Error| error.to_string();
    window.set_fullscreen(true).map_err(text)?;
    window.show().map_err(text)?;
    window.set_focus().map_err(text)?;
    pump(Duration::from_millis(600));
    let hwnd = window.hwnd().map_err(text)?.0;
    let size = window
        .inner_size()
        .map_err(text)?
        .to_logical::<f64>(window.scale_factor().map_err(text)?);
    let stage = unsafe { bk_windows_stage_create(hwnd.cast_const()) };
    if stage.is_null() {
        return Err("no native stage".into());
    }
    let token = unsafe {
        if !bk_windows_stage_surface(stage, true, 0.0, 0.0, size.width, size.height) {
            return Err("the stage has no place".into());
        }
        bk_windows_stage_reset(stage, true)
    };
    // As in the product, one worker thread opens, reads and closes the file.
    let playing = Arc::new(AtomicBool::new(true));
    let worker = {
        let (stage, playing) = (stage as usize, playing.clone());
        std::thread::spawn(move || -> Result<(), String> {
            let path = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../tests/fixtures/native/orange-1080.mp4"
            );
            let file = File::open(path).map_err(|error| error.to_string())?;
            let mut duration = 0;
            let video = unsafe { bk_windows_video_open(file.as_raw_handle(), &mut duration) };
            if video.is_null() {
                return Err("Media Foundation cannot open the fixture".into());
            }
            let mut result = Ok(());
            while playing.load(Ordering::Acquire) && result.is_ok() {
                if unsafe { bk_windows_video_tick(video, stage as _, token, 4800) } < 0 {
                    result = Err("Media Foundation cannot decode the fixture".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            unsafe { bk_windows_video_close(video) };
            result
        })
    };
    pump(Duration::from_millis(2500));
    let song = column(40);
    // Another window becomes active and this one again: Windows paints the title.
    unsafe {
        SendMessageW(hwnd, WM_NCACTIVATE, 0, 0);
        SendMessageW(hwnd, WM_NCACTIVATE, 1, 0);
    }
    window.set_title("bilikara Stage 2").map_err(text)?;
    pump(Duration::from_millis(400));
    let again = column(40);
    playing.store(false, Ordering::Release);
    worker.join().map_err(|_| "the worker panicked")??;
    unsafe { bk_windows_stage_reset(stage, false) };
    pump(Duration::from_millis(400));
    let silent = column(40);
    let failed = unsafe { bk_windows_stage_failed(stage) };
    unsafe { bk_windows_stage_release(stage) };
    pump(Duration::from_millis(100));

    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let scale = (f64::from(width) / 1920.0).min(f64::from(height) / 1080.0);
    let top = (f64::from(height) - 1080.0 * scale) / 2.0;
    let black = |color: [u8; 3]| color.iter().all(|part| *part < 12);
    let orange = |[r, g, b]: [u8; 3]| r > 200 && (100..160).contains(&g) && b < 60;
    let mut wanted = vec![];
    if top >= 1.0 {
        wanted.push((0.0, false));
    }
    wanted.push((top, true));
    if top >= 1.0 {
        wanted.push((f64::from(height) - top, false));
    }
    for (name, rows) in [("the song", &song), ("after a change of focus", &again)] {
        let right = rows.len() == wanted.len()
            && rows
                .iter()
                .zip(&wanted)
                .all(|((row, color), (from, picture))| {
                    (f64::from(*row) - from).abs() <= 1.5
                        && if *picture {
                            orange(*color)
                        } else {
                            black(*color)
                        }
                });
        if !right {
            return Err(format!("{name}: {rows:?}, not {wanted:?}"));
        }
    }
    if silent.len() != 1 || !black(silent[0].1) {
        return Err(format!("without a song: {silent:?}"));
    }
    if failed {
        return Err("the stage failed".into());
    }
    Ok(())
}

#[test]
fn an_open_stage_shows_the_picture_and_nothing_else() {
    let outcome: Arc<Mutex<Option<Result<(), String>>>> = Arc::default();
    let captured = Arc::clone(&outcome);
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default()
        .any_thread()
        .setup(move |app| {
            // The flags of the main window and the Audience window. Without a page
            // the whole window is one open stage.
            let window = tauri::WindowBuilder::new(app, "stage-picture")
                .title("bilikara Stage")
                .decorations(false)
                .transparent(true)
                .no_redirection_bitmap(true)
                .visible(false)
                .inner_size(1280.0, 720.0)
                .build()?;
            *captured.lock().unwrap() = Some(check(&window));
            window.close()?;
            app.handle().exit(0);
            Ok(())
        })
        .build(context)
        .expect("build the native stage test app");
    app.run_return(|_, _| {});
    let result = outcome.lock().unwrap().take();
    result
        .expect("the test must run")
        .unwrap_or_else(|error| panic!("{error}"));
}
