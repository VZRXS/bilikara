// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
use crate::platform;
use crate::{
    backend_download, backend_process, desktop_diagnostics, presentation, window_lifecycle,
};
use std::path::PathBuf;
use tauri::Manager;

// Embed the shared assets/configuration once for both ordinary and tool modes.
fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

// Cast samples ship as package resources, never in the embedded frontend.
#[test]
#[cfg(feature = "custom-protocol")]
fn desktop_shell_embedded_assets_exclude_native_cast_samples() {
    // Exercise the actual context compiled into the shell, including compressed
    // assets; searching raw executable bytes would miss compressed payloads.
    let context = context();
    assert!(context.assets().get(&"index.html".into()).is_some());
    assert!(context.assets().get(&"cast-self-test.js".into()).is_some());
    assert!(
        context
            .assets()
            .get(&"cast-samples/sample-b.ts".into())
            .is_none()
    );
    assert!(
        context
            .assets()
            .get(&"cast-samples/SOURCE.md".into())
            .is_none()
    );
}

pub(crate) fn run() {
    if std::env::args().skip(1).any(|arg| arg == "--import-legacy") {
        crate::desktop_import::run(context());
        return;
    }
    let current_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    let current_exe = current_exe.canonicalize().unwrap_or(current_exe);
    let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let startup_log = desktop_diagnostics::open_desktop_startup_log(&current_exe);
    if let Some(startup_log) = startup_log.as_ref() {
        startup_log.append(
            "desktop_start",
            format!(
                "desktop_executable={} cwd={} log_path={}",
                current_exe.display(),
                current_dir.display(),
                startup_log.path().display()
            ),
        );
    }
    desktop_diagnostics::install_desktop_panic_hook(startup_log.as_ref());
    desktop_diagnostics::install_runtime_desktop_diagnostics(startup_log.as_ref());

    let context = context();
    #[cfg(windows)]
    let context = {
        let mut context = context;
        if let Err(reason) = crate::desktop_storage::configure_windows(
            context.config_mut(),
            &current_exe,
            crate::desktop_storage::native_data_override(),
        ) {
            desktop_diagnostics::fail_before_app(startup_log.as_ref(), &reason);
            panic!("invalid desktop storage configuration: {reason}");
        }
        context
    };
    let startup_log_for_setup = startup_log.clone();
    let builder = tauri::Builder::default();
    #[cfg(target_os = "linux")]
    let builder = builder.manage(crate::native_media::NativeMedia::default());
    let builder = builder.on_page_load(|webview, payload| {
        // A reloaded or navigated Host document cannot leave its program
        // playing under the next one.
        if webview.label() == "main" && payload.event() == tauri::webview::PageLoadEvent::Started {
            crate::local_video::retire_document(
                webview
                    .try_state::<backend_process::BackendProcess>()
                    .map(|state| state.inner().clone()),
            );
            #[cfg(target_os = "linux")]
            {
                use tauri::Manager;
                let app = webview.app_handle();
                app.state::<crate::native_media::NativeMedia>()
                    .retire_document(app);
            }
        }
    });
    let run_result = builder
        .manage(presentation::PresentationState::default())
        .manage(crate::bilibili_login::LoginWindows::default())
        .manage(window_lifecycle::ApplicationLifecycleState::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .invoke_handler(tauri::generate_handler![
            crate::window_chrome::set_window_maximize_region,
            crate::window_chrome::set_window_chrome_theme,
            window_lifecycle::set_window_fullscreen,
            window_lifecycle::restart_application,
            window_lifecycle::apply_desktop_update,
            window_lifecycle::get_host_layout,
            window_lifecycle::set_host_layout,
            crate::playback_hints::get_playback_restart_hint_seen,
            crate::playback_hints::mark_playback_restart_hint_seen,
            window_lifecycle::get_host_update_preferences,
            window_lifecycle::set_host_update_preferences,
            backend_process::start_desktop_update,
            backend_process::cancel_desktop_update,
            crate::local_video::local_video,
            platform::open_external_web_url,
            platform::open_location_settings,
            crate::bilibili_login::open_bilibili_login,
            backend_download::save_backend_download,
            crate::performance_environment::performance_environment,
            presentation::get_presentation_displays,
            presentation::get_presentation_session,
            presentation::show_presentation_display_identifiers,
            presentation::dismiss_presentation_display_identifiers,
            presentation::activate_local_presentation,
            presentation::mark_presentation_host_ready,
            presentation::mark_presentation_controller_ready,
            presentation::send_presentation_command,
            presentation::acknowledge_presentation_command,
            presentation::publish_presentation_playback_state,
            presentation::publish_presentation_output_state,
            presentation::request_presentation_output_state,
            presentation::record_presentation_video_geometry,
            presentation::deactivate_local_presentation,
            presentation::set_network_presentation,
            crate::native_media::get_media_engine_status,
            crate::native_media::set_media_engine_preference,
            crate::native_media::media_engine_command,
            crate::native_media::set_media_engine_surface,
            crate::native_media::get_media_engine_snapshot,
            crate::desktop_local_bridge::apple_native_media_request,
        ])
        .setup(move |app| {
            let startup_log = startup_log_for_setup.clone();

            #[cfg(target_os = "macos")]
            {
                platform::create_macos_main_webview_window(app)?;
                // Tauri's predefined Quit invokes Cocoa terminate: directly.
                // Keep its standard menus, replacing the app menu's final Quit
                // with an ordinary item routed through CloseRequested.
                let menu = tauri::menu::Menu::default(app.handle())?;
                if let Some(tauri::menu::MenuItemKind::Submenu(application)) = menu.items()?.first()
                {
                    let count = application.items()?.len();
                    application.remove_at(count.saturating_sub(1))?;
                    application.append(&tauri::menu::MenuItem::with_id(
                        app,
                        "bilikara-quit",
                        "Quit bilikara",
                        true,
                        Some("CmdOrCtrl+Q"),
                    )?)?;
                }
                app.set_menu(menu)?;
            }

            // Tauri ignores a configured window's data directory, so build the
            // Windows main window here with the same portable store as the
            // audience and identifier windows.
            #[cfg(target_os = "windows")]
            crate::desktop_storage::create_windows_main_webview_window(app)?;

            let Some(window) = app.get_webview_window("main") else {
                desktop_diagnostics::fail_desktop_startup(
                    app.handle(),
                    startup_log.as_ref(),
                    "main Tauri window is unavailable",
                );
                return Ok(());
            };
            // Windows imports the old portable window preferences in the data
            // gate; restore them before Host launch, while main is still hidden.
            #[cfg(not(windows))]
            window_lifecycle::initialize_main_window_geometry(app, &window);
            #[cfg(target_os = "linux")]
            if let Err(error) = platform::configure_linux_main_window(&window) {
                eprintln!("Native Linux header bar unavailable: {error}");
            }
            #[cfg(target_os = "windows")]
            if let Err(error) = platform::configure_windows_main_window(&window) {
                if let Some(startup_log) = startup_log.as_ref() {
                    startup_log.append("windows_native_chrome", error.clone());
                }
                eprintln!("Windows native rounded corners unavailable: {error}");
            }
            #[cfg(windows)]
            if let Err(error) = window_lifecycle::install_display_change_handler(&window) {
                eprintln!("Windows display-change recovery unavailable: {error}");
            }
            crate::desktop_import::gate_startup(app, window, startup_log);
            Ok(())
        })
        .on_window_event(window_lifecycle::handle_window_event)
        .on_menu_event(|app, event| {
            if event.id().as_ref() == "bilikara-quit"
                && let Some(window) = app.get_webview_window("main")
            {
                let _ = window.close();
            }
        })
        .build(context)
        .map(|app| app.run(window_lifecycle::handle_run_event));

    match run_result {
        Ok(()) => {
            desktop_diagnostics::append_desktop_diagnostic("desktop_exit", "status=ok");
        }
        Err(error) => {
            desktop_diagnostics::append_desktop_diagnostic(
                "tauri_run",
                format!("status=error message={error}"),
            );
            #[cfg(windows)]
            desktop_diagnostics::fail_before_app(startup_log.as_ref(), &error.to_string());
            panic!("error while running tauri application: {error}");
        }
    }
}
