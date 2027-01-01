// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

fn main() {
    // Native iOS system adapters only. Rust owns playback identity, DSP,
    // scheduling and transport; this file supplies AVFoundation/AudioQueue.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if matches!(target_os.as_str(), "ios" | "macos") {
        println!("cargo:rerun-if-changed=src/apple_native_media.m");
        cc::Build::new()
            .file("src/apple_native_media.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag("-Wno-deprecated-declarations")
            .compile("bilikara_apple_native_media");
        for framework in [
            "AVFoundation",
            "AudioToolbox",
            "CoreMedia",
            "CoreVideo",
            "QuartzCore",
            "WebKit",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        if target_os == "ios" {
            println!("cargo:rerun-if-changed=src/ios_local_video/files.h");
            println!("cargo:rerun-if-changed=src/ios_local_video/files.m");
            cc::Build::new()
                .file("src/ios_local_video/files.m")
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .compile("bilikara_ios_files");
            println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
            println!("cargo:rustc-link-lib=framework=UIKit");
            println!("cargo:rustc-link-lib=framework=AVFAudio");
        } else {
            println!("cargo:rustc-link-lib=framework=AppKit");
        }
    }
    let windows_msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows_msvc {
        println!("cargo:rerun-if-changed=src/windows_native_media.cpp");
        cc::Build::new()
            .cpp(true)
            .file("src/windows_native_media.cpp")
            .flag("/std:c++17")
            .flag("/EHsc")
            .compile("bilikara_windows_native_media");
        for library in [
            "mfplat",
            "mfreadwrite",
            "mfuuid",
            "ole32",
            "uuid",
            "user32",
            "d3d11",
            "dcomp",
            "comctl32",
            "dwmapi",
            "delayimp",
        ] {
            println!("cargo:rustc-link-lib={library}");
        }
        for library in ["mfplat.dll", "mfreadwrite.dll"] {
            println!("cargo:rustc-link-arg=/DELAYLOAD:{library}");
        }
        // tauri-build embeds Common Controls v6 in application binaries only.
        // Native HWND/WebView tests need the same activation context in the lib
        // test executable; otherwise Windows fails before running any tests.
        let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("windows-app-manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        // NDK r27 and older do not default to 16 KB ELF alignment. Keep both
        // linker page sizes explicit; this has no effect on desktop builds.
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        println!("cargo:rustc-link-arg=-Wl,-z,common-page-size=16384");
    }
    let app_manifest = tauri_build::AppManifest::new().commands(&[
        "android_alpha_status",
        "ios_host_status",
        "android_webview_diagnostics",
        "set_window_fullscreen",
        "set_window_maximize_region",
        "set_window_chrome_theme",
        "restart_application",
        "apply_desktop_update",
        "get_host_layout",
        "set_host_layout",
        "get_playback_restart_hint_seen",
        "mark_playback_restart_hint_seen",
        "get_host_update_preferences",
        "set_host_update_preferences",
        "start_desktop_update",
        "cancel_desktop_update",
        "local_video",
        "open_external_web_url",
        "open_location_settings",
        "open_bilibili_login",
        "get_presentation_displays",
        "performance_environment",
        "get_presentation_session",
        "show_presentation_display_identifiers",
        "dismiss_presentation_display_identifiers",
        "activate_local_presentation",
        "set_network_presentation",
        "mark_presentation_host_ready",
        "mark_presentation_controller_ready",
        "send_presentation_command",
        "acknowledge_presentation_command",
        "publish_presentation_playback_state",
        "publish_presentation_output_state",
        "request_presentation_output_state",
        "record_presentation_video_geometry",
        "deactivate_local_presentation",
        "get_media_engine_status",
        "set_media_engine_preference",
        "media_engine_command",
        "set_media_engine_surface",
        "get_media_engine_snapshot",
        "apple_native_media_request",
    ]);
    let mut attributes = tauri_build::Attributes::new().app_manifest(app_manifest);
    if windows_msvc {
        // The linker embeds the same manifest for binaries and lib unit tests.
        // Keep Tauri's icon/version resources, without embedding a second copy.
        attributes = attributes
            .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
    }
    tauri_build::try_build(attributes).expect("failed to run Tauri build script");
}
