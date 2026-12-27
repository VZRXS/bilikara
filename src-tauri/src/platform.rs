// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use std::path::Path;

/// Keep GTK's native caption actions and window-manager gestures, with a plain
/// header surface that joins the Host toolbar rather than repeating its brand.
#[cfg(target_os = "linux")]
pub(crate) fn configure_linux_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    use gtk::prelude::*;
    let gtk_window = window.gtk_window().map_err(|error| error.to_string())?;
    if gtk_window.is_realized() {
        return Err("window was already realized; retaining its system decorations".into());
    }
    let header = gtk::HeaderBar::new();
    header.set_widget_name("bilikara-native-titlebar");
    header.set_show_close_button(true);
    header.set_has_subtitle(false);
    header.set_title(None);
    header.set_decoration_layout(Some(":minimize,maximize,close"));
    gtk_window.set_titlebar(Some(&header));
    header.show();
    // Native video is composited beneath the WebView's transparent stage; the
    // window's backing surface therefore needs an alpha channel. The page
    // itself stays opaque everywhere else.
    if let Some(visual) = WidgetExt::screen(&gtk_window).and_then(|screen| screen.rgba_visual()) {
        gtk_window.set_visual(Some(&visual));
    }
    // The page's stage hole must be transparent in WebKit's own output: make
    // the WebView background transparent before the Host page loads. Every
    // page paints its own opaque background, and the theme background stays
    // beneath as the fallback. WebKit's DMA-BUF renderer (the default) clears
    // pixels that become transparent; its legacy non-DMA-BUF and
    // non-compositing paths keep stale pixels, so native video reports itself
    // unavailable there (native_media::webview_renderer_supported).
    let _ = window.with_webview(|webview| {
        use webkit2gtk::WebViewExt;
        webview
            .inner()
            .set_background_color(&gtk::gdk::RGBA::new(1.0, 1.0, 1.0, 0.0));
    });
    Ok(())
}

#[cfg(target_os = "macos")]
use objc2::{MainThreadMarker, rc::Retained};
#[cfg(target_os = "macos")]
use objc2_web_kit::{WKAudiovisualMediaTypes, WKWebViewConfiguration};
#[cfg(target_os = "macos")]
use tauri::Manager;

/// Ask Windows to clip the transparent, undecorated host window with the
/// platform's own rounded-corner treatment. The web surface stays square so
/// its radius cannot diverge from the non-client frame while resizing.
#[cfg(target_os = "windows")]
pub(crate) fn configure_windows_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    sync_windows_main_window_frame(&window.as_ref().window())
}

#[cfg(target_os = "windows")]
pub(crate) fn sync_windows_main_window_frame(window: &tauri::Window) -> Result<(), String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
        DwmSetWindowAttribute,
    };

    let hwnd = window.hwnd().map_err(|error| error.to_string())?;
    let fullscreen = window.is_fullscreen().map_err(|error| error.to_string())?;
    let square = fullscreen || window.is_maximized().map_err(|error| error.to_string())?;
    window
        .set_shadow(!fullscreen)
        .map_err(|error| error.to_string())?;
    let preference: i32 = if square {
        DWMWCP_DONOTROUND
    } else {
        DWMWCP_ROUND
    };
    // DWMWA_COLOR_NONE/DEFAULT. Unsupported DWM attributes on Windows 10
    // leave that OS's normal frame behavior intact.
    let border: u32 = if fullscreen { 0xfffffffe } else { 0xffffffff };
    unsafe {
        DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_BORDER_COLOR as u32,
            (&border as *const u32).cast::<c_void>(),
            std::mem::size_of_val(&border) as u32,
        );
    }
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&preference as *const i32).cast::<c_void>(),
            std::mem::size_of_val(&preference) as u32,
        )
    };
    if result < 0 {
        return Err(format!(
            "DWM rounded-corner preference failed with HRESULT 0x{:08X}",
            result as u32
        ));
    }
    Ok(())
}

pub(crate) fn open_existing_directory(path: &Path) -> Result<(), String> {
    validate_existing_directory(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::{
            Win32::{
                System::Com::{
                    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
                    CoUninitialize,
                },
                UI::Shell::ShellExecuteW,
            },
            w,
        };
        let directory: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        if directory[..directory.len() - 1].contains(&0) {
            return Err("文件夹路径无效。".into());
        }
        // The import workflow runs on a worker thread. Initialize the apartment
        // for shell extensions here, and balance even an already-initialized STA.
        if unsafe {
            CoInitializeEx(
                std::ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        } < 0
        {
            return Err("无法初始化系统文件管理器。".into());
        }
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        let _apartment = Apartment;
        // Native directory opening, never a shell command or executable path.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                w!("explore"),
                directory.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if result as isize <= 32 {
            return Err("系统文件管理器无法打开文件夹。".into());
        }
    }
    #[cfg(not(windows))]
    {
        let mut child = directory_open_command(path)
            .spawn()
            .map_err(|_| "系统文件管理器无法打开文件夹。")?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(())
}

fn validate_existing_directory(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err("文件夹不存在或不可访问。".into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn directory_open_command(path: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "/usr/bin/xdg-open"
    });
    command
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

pub(crate) fn is_macos_app_bundle_executable(path: &Path) -> bool {
    let Some(mac_os_dir) = path.parent() else {
        return false;
    };
    let Some(contents_dir) = mac_os_dir.parent() else {
        return false;
    };
    let Some(app_dir) = contents_dir.parent() else {
        return false;
    };
    mac_os_dir.file_name().is_some_and(|name| name == "MacOS")
        && contents_dir
            .file_name()
            .is_some_and(|name| name == "Contents")
        && app_dir
            .extension()
            .is_some_and(|extension| extension == "app")
}

#[cfg(target_os = "macos")]
fn macos_autoplay_webview_configuration() -> Retained<WKWebViewConfiguration> {
    let main_thread = MainThreadMarker::new()
        .expect("the macOS Tauri setup hook must execute on the main thread");
    // SAFETY: The configuration is created on the main thread, and the public
    // WebKit setter accepts the pinned crate's no-media option-set value.
    let configuration = unsafe { WKWebViewConfiguration::new(main_thread) };
    unsafe {
        configuration.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
    }
    configuration
}

#[cfg(target_os = "macos")]
pub(crate) fn create_macos_main_webview_window(app: &tauri::App) -> tauri::Result<()> {
    if app.get_webview_window("main").is_some() {
        return Err(tauri::Error::WebviewLabelAlreadyExists("main".into()));
    }
    let window_config = app
        .config()
        .app
        .windows
        .iter()
        .find(|config| config.label == "main")
        .ok_or(tauri::Error::WindowNotFound)?
        .clone();

    tauri::WebviewWindowBuilder::from_config(app.handle(), &window_config)?
        .with_webview_configuration(macos_autoplay_webview_configuration())
        .build()?;
    Ok(())
}

fn external_web_url(value: &str) -> Result<tauri::Url, String> {
    let url = tauri::Url::parse(value).map_err(|_| "invalid web URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || value.chars().any(char::is_control)
        || value.len() > 4096
    {
        return Err("only web URLs are allowed".into());
    }
    Ok(url)
}

#[tauri::command]
pub(crate) fn open_location_settings(
    window: tauri::WebviewWindow,
    backend: tauri::State<'_, crate::backend_process::BackendProcess>,
) -> Result<(), String> {
    crate::presentation::authorize_window(&window, &backend, &["main"])?;
    #[cfg(target_os = "windows")]
    {
        windows_open("ms-settings:privacy-location")
            .then_some(())
            .ok_or_else(|| "location_settings_unavailable".into())
    }
    #[cfg(not(target_os = "windows"))]
    Err("unsupported".into())
}

#[cfg(target_os = "windows")]
fn windows_open(value: &str) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let value: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            value.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    result as isize > 32
}

#[tauri::command]
pub(crate) fn open_external_web_url(
    window: tauri::WebviewWindow,
    backend: tauri::State<'_, crate::backend_process::BackendProcess>,
    url: String,
) -> Result<(), String> {
    crate::presentation::authorize_window(&window, &backend, &["main"])?;
    let url = external_web_url(&url)?;
    // System handlers receive one validated URL argument, never a shell command.
    #[cfg(target_os = "windows")]
    {
        if !windows_open(url.as_str()) {
            return Err("system browser could not open the URL".into());
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let program = if cfg!(target_os = "macos") {
            "/usr/bin/open"
        } else {
            "/usr/bin/xdg-open"
        };
        let mut child = std::process::Command::new(program)
            .arg(url.as_str())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|_| "system browser is unavailable")?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(())
}

#[cfg(test)]
mod web_url_tests {
    #[test]
    fn directory_opening_requires_a_real_absolute_folder_and_keeps_native_arguments() {
        use super::*;
        let root = std::env::temp_dir().join(format!(
            "bilikara folder 中文 & (backup) {} {}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("not-a-folder.exe");
        std::fs::write(&file, b"never execute").unwrap();
        assert!(validate_existing_directory(&root).is_ok());
        for invalid in [
            file,
            root.join("missing"),
            std::path::PathBuf::from("relative-directory"),
        ] {
            assert!(open_existing_directory(&invalid).is_err());
        }
        #[cfg(not(windows))]
        {
            let command = directory_open_command(&root);
            assert_eq!(
                command.get_program(),
                if cfg!(target_os = "macos") {
                    "/usr/bin/open"
                } else {
                    "/usr/bin/xdg-open"
                }
            );
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                vec![root.as_os_str()]
            );
            // POSIX may contain quotes/backslashes; they remain literal argv bytes.
            let special = root.join("quote' back\\slash $(literal)");
            assert_eq!(
                directory_open_command(&special)
                    .get_args()
                    .collect::<Vec<_>>(),
                vec![special.as_os_str()]
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_web_links_with_no_embedded_credentials() {
        for url in [
            "file:///tmp/a",
            "javascript:alert(1)",
            "https://user:secret@example.com",
            "https://example.com/\n",
        ] {
            assert!(super::external_web_url(url).is_err());
        }
        assert!(
            super::external_web_url("https://github.com/VZRXS/bilikara/releases/tag/v0.8.0")
                .is_ok()
        );
    }
}
