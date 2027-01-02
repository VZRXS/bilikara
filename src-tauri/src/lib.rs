// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Desktop and mobile share the application crate, not the desktop child-process
// launcher. Keep desktop-only windowing and backend adapters out of mobile builds.
#[cfg(desktop)]
mod backend_download;
#[cfg(desktop)]
mod backend_process;
#[cfg(desktop)]
mod bilibili_login;
#[cfg(desktop)]
mod desktop;
#[cfg(desktop)]
mod desktop_diagnostics;
#[cfg(desktop)]
mod desktop_import;
#[cfg(desktop)]
mod desktop_storage;
#[cfg(desktop)]
mod local_video;
#[cfg(desktop)]
mod native_media;
#[cfg(desktop)]
mod performance_environment;
#[cfg(desktop)]
mod platform;
#[cfg(desktop)]
mod playback_hints;
#[cfg(desktop)]
mod presentation;
#[cfg(desktop)]
mod presentation_geometry;
#[cfg(desktop)]
mod update_preferences;
#[cfg(desktop)]
mod window_chrome;
#[cfg(desktop)]
mod window_lifecycle;
#[cfg(all(desktop, any(target_os = "windows", test)))]
mod windows_fullscreen;
#[cfg(all(test, target_os = "windows"))]
mod windows_stage_tests;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
mod android_cast;
#[cfg(target_os = "android")]
mod android_compositor;
#[cfg(any(target_os = "android", test))]
mod android_exit;
#[cfg(target_os = "android")]
mod android_local;
#[cfg(target_os = "android")]
mod android_local_video;
#[cfg(target_os = "android")]
mod android_media;
#[cfg(target_os = "android")]
mod android_samples;
#[cfg(all(target_os = "android", feature = "cast-skia"))]
mod android_skia;

#[cfg(desktop)]
mod desktop_local_bridge;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod desktop_local_input;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
mod ios_audio;
#[cfg(target_os = "ios")]
mod ios_back_gesture;
#[cfg(target_os = "ios")]
mod ios_background;
#[cfg(any(target_os = "ios", test))]
mod ios_bridge_policy;
#[cfg(target_os = "ios")]
mod ios_continued;
#[cfg(target_os = "ios")]
mod ios_dock;
#[cfg(target_os = "ios")]
mod ios_export;
#[cfg(target_os = "ios")]
mod ios_fullscreen;
#[cfg(target_os = "ios")]
mod ios_http;
#[cfg(target_os = "ios")]
mod ios_lifecycle;
#[cfg(target_os = "ios")]
mod ios_local_video;
#[cfg(target_os = "ios")]
mod ios_platform;
#[cfg(target_os = "ios")]
mod ios_presentation;
#[cfg(any(target_os = "ios", test))]
mod ios_presentation_policy;
#[cfg(target_os = "ios")]
mod ios_remote;
#[cfg(target_os = "ios")]
mod ios_remote_policy;
#[cfg(target_os = "ios")]
mod ios_scene_accessory;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile_export;
#[cfg(any(target_os = "ios", test))]
mod mobile_navigation;
#[cfg(any(test, target_os = "ios", target_os = "macos", target_os = "windows"))]
mod native_local_worker;
#[cfg(any(test, target_os = "ios", target_os = "macos", target_os = "windows"))]
mod native_media_clock;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(desktop)]
    desktop::run();
    #[cfg(target_os = "android")]
    android::run();
    #[cfg(target_os = "ios")]
    ios::run();
}
