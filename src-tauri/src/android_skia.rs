// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! JNI entries of HostCastSkia, for test builds with `cast-skia`: they draw a
//! board's scenes on the compositor's GL thread. One thread, one drawer.
use bilikara_runtime::cast_compositor::{Board, Drawer, Video};
use jni::{
    JNIEnv,
    objects::{JClass, JFloatArray, JObject},
    sys::{jboolean, jint, jlong, jobjectArray, jstring},
};
use std::cell::RefCell;
use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

thread_local!(static DRAWER: RefCell<Option<Drawer>> = const { RefCell::new(None) });
/// Boards of device tests; a stream owns its own.
static SAMPLES: Mutex<Vec<Arc<Board>>> = Mutex::new(Vec::new());

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
}

/// A panic must neither cross JNI nor cost the overlay: the drawer goes on
/// without Skia.
fn drawer<T: Default>(action: impl FnOnce(&mut Drawer) -> T) -> T {
    let run = || DRAWER.with_borrow_mut(|held| held.as_mut().map(action));
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(result) => result.unwrap_or_default(),
        Err(_) => {
            DRAWER.with_borrow_mut(|held| held.as_mut().map(Drawer::broken));
            T::default()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_open(
    _: JNIEnv<'_>,
    _: JClass<'_>,
    board: jlong,
    width: jint,
    height: jint,
    system: jint,
) {
    let load = |name: &CStr| {
        // SAFETY: a terminated name; the caller's context is current.
        unsafe { eglGetProcAddress(name.as_ptr()) }
    };
    let opened = catch_unwind(|| {
        let size = (width as u32, height as u32);
        Board::find(board).map(|board| Drawer::open(board, &load, size, system))
    });
    DRAWER.set(opened.ok().flatten());
}

/// `texture` is zero for a picture without video.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_prepare(
    env: JNIEnv<'_>,
    _: JClass<'_>,
    pts_us: jlong,
    texture: jint,
    transform: JFloatArray<'_>,
    x: jint,
    y: jint,
    width: jint,
    height: jint,
) -> jboolean {
    let mut video = Video {
        texture: texture as u32,
        transform: [0.; 16],
        fit: [x, y, width, height],
    };
    let read = || env.get_float_array_region(&transform, 0, &mut video.transform);
    let given = texture != 0 && std::iter::once_with(read).any(|read| read.is_ok());
    drawer(|drawer| drawer.prepare(pts_us, given.then_some(&video))).into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_draw(
    _: JNIEnv<'_>,
    _: JClass<'_>,
    pts_us: jlong,
) -> jboolean {
    drawer(|drawer| drawer.draw(pts_us)).into()
}

/// Null, or the changed rectangles, their pixels and the visible rectangles.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_patch(
    mut env: JNIEnv<'_>,
    _: JClass<'_>,
    pts_us: jlong,
) -> jobjectArray {
    let Some(patch) = drawer(|drawer| drawer.patch(pts_us)) else {
        return std::ptr::null_mut();
    };
    let array = (|| {
        let parts = env.new_object_array(3, "java/lang/Object", JObject::null())?;
        let rects = crate::android_compositor::ints(&mut env, &patch.rects)?;
        env.set_object_array_element(&parts, 0, rects)?;
        let pixels = env.byte_array_from_slice(&patch.pixels)?;
        env.set_object_array_element(&parts, 1, pixels)?;
        let visible = crate::android_compositor::ints(&mut env, &patch.visible)?;
        env.set_object_array_element(&parts, 2, visible)?;
        jni::errors::Result::Ok(parts.into_raw())
    })();
    // Out of memory: its exception is pending and ends the stream.
    array.unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_uploadFailed(
    _: JNIEnv<'_>,
    _: JClass<'_>,
) -> jboolean {
    drawer(Drawer::upload_failed).into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_close(_: JNIEnv<'_>, _: JClass<'_>) {
    let held = DRAWER.take();
    let _ = catch_unwind(AssertUnwindSafe(|| held.map(Drawer::close)));
}

/// A board with a sample picture; zero when it cannot be made.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_sample(
    _: JNIEnv<'_>,
    _: JClass<'_>,
    width: jint,
    height: jint,
    fail_after: jint,
) -> jlong {
    let made = catch_unwind(|| Board::sample((width as u32, height as u32)));
    let Ok(Ok(board)) = made else {
        return 0;
    };
    if let Ok(pictures) = u32::try_from(fail_after) {
        board.fail_after(pictures);
    }
    let id = board.id();
    (SAMPLES.lock().unwrap_or_else(|e| e.into_inner())).push(board);
    id
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_level(
    env: JNIEnv<'_>,
    _: JClass<'_>,
    board: jlong,
) -> jstring {
    let level = Board::find(board).map_or("", |board| board.level().name());
    env.new_string(level)
        .map_or(std::ptr::null_mut(), |text| text.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostCastSkia_release(
    _: JNIEnv<'_>,
    _: JClass<'_>,
    board: jlong,
) {
    (SAMPLES.lock().unwrap_or_else(|e| e.into_inner())).retain(|held| held.id() != board);
}
