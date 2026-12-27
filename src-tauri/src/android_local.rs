// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! JNI entry points invoked only by the Activity-owned local media worker.
use bilikara_runtime::native_host::android_local::{LocalProgram, Program, available};
use jni::{
    JNIEnv,
    objects::{JFloatArray, JObject, JString},
    sys::{jboolean, jfloat, jint, jlong},
};
use std::{cell::RefCell, os::fd::IntoRawFd};

thread_local! {
    static PLAYER: RefCell<Option<LocalProgram>> = const { RefCell::new(None) };
    static SAMPLES: RefCell<[f32; 8192]> = const { RefCell::new([0.0; 8192]) };
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalPlayback_nativeAvailable(
    _: JNIEnv<'_>,
    _: JObject<'_>,
) -> jboolean {
    available().into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalPlayback_nativeOpen(
    mut env: JNIEnv<'_>,
    _: JObject<'_>,
    client: JString<'_>,
    program: JString<'_>,
) -> jint {
    let mut open = || {
        let client: String = env.get_string(&client).ok()?.into();
        let program: String = env.get_string(&program).ok()?.into();
        let identity: Program = serde_json::from_str(&program).ok()?;
        let (player, video) = LocalProgram::open(client, identity)?;
        PLAYER.with(|slot| slot.replace(Some(player)));
        Some(video.into_raw_fd())
    };
    open().unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalPlayback_nativeValid(
    _: JNIEnv<'_>,
    _: JObject<'_>,
) -> jboolean {
    PLAYER
        .with_borrow(|slot| slot.as_ref().is_some_and(LocalProgram::valid))
        .into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalPlayback_nativeAudioEnd(
    _: JNIEnv<'_>,
    _: JObject<'_>,
) -> jlong {
    PLAYER.with_borrow(|slot| slot.as_ref().map_or(0, LocalProgram::audio_end_frames))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalPlayback_nativeRead(
    env: JNIEnv<'_>,
    _: JObject<'_>,
    start: jlong,
    key: jfloat,
    count: jint,
    output: JFloatArray<'_>,
) -> jboolean {
    if !(1..=4096).contains(&count) {
        return 0;
    }
    SAMPLES
        .with_borrow_mut(|samples| {
            let samples = &mut samples[..count as usize * 2];
            let valid = PLAYER.with_borrow_mut(|slot| {
                slot.as_mut()
                    .is_some_and(|pcm| pcm.read(start, key, samples))
            });
            valid && env.set_float_array_region(&output, 0, samples).is_ok()
        })
        .into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalPlayback_nativeClose(
    _: JNIEnv<'_>,
    _: JObject<'_>,
) {
    PLAYER.with(|slot| slot.replace(None));
}
