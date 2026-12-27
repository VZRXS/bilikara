// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! On-demand facts for a local Host recording. Monitor origins are physical
//! desktop coordinates and double as recording-local keys (no device paths).
use serde::Serialize;
use tauri::WebviewWindow;

#[derive(Serialize)]
pub(crate) struct Environment {
    current_monitor: Option<[i32; 2]>,
    position: Option<[i32; 2]>,
    size: Option<[u32; 2]>,
    scale: Option<f64>,
    maximized: Option<bool>,
    fullscreen: Option<bool>,
    displays: Option<Vec<Display>>,
    webview2_version: Option<String>,
}

#[derive(Default, Serialize)]
struct OutputDetails {
    refresh_hz: Option<f64>,
    hdr: Option<bool>,
    adapter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<UnavailableOutputDetails>,
}

#[derive(Serialize)]
struct UnavailableOutputDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_hz: Option<&'static str>,
    hdr: &'static str,
    adapter: &'static str,
}

#[derive(Serialize)]
struct Display {
    origin: [i32; 2],
    size: [u32; 2],
    scale: f64,
    primary: Option<bool>,
    #[serde(flatten)]
    details: OutputDetails,
}

fn origin(monitor: &tauri::window::Monitor) -> [i32; 2] {
    [monitor.position().x, monitor.position().y]
}

#[cfg(windows)]
fn output_details() -> std::collections::HashMap<String, OutputDetails> {
    use crate::presentation::{wide_string, windows_active_paths};
    use windows::Win32::Graphics::Dxgi::{
        Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, CreateDXGIFactory1, IDXGIFactory1,
        IDXGIOutput6,
    };
    use windows::core::Interface;
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DisplayConfigGetDeviceInfo,
    };
    let mut details = std::collections::HashMap::<String, OutputDetails>::new();
    for path in windows_active_paths().unwrap_or_default() {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        source.header.size = std::mem::size_of_val(&source) as u32;
        source.header.adapterId = path.sourceInfo.adapterId;
        source.header.id = path.sourceInfo.id;
        // SAFETY: header identifies a full, writable source-name packet.
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } == 0 {
            let rate = path.targetInfo.refreshRate;
            if rate.Numerator > 0 && rate.Denominator > 0 {
                details
                    .entry(wide_string(&source.viewGdiDeviceName).to_ascii_lowercase())
                    .or_default()
                    .refresh_hz = Some(f64::from(rate.Numerator) / f64::from(rate.Denominator));
            }
        }
    }
    // SAFETY: DXGI returns owned interfaces/structures; iteration stops when
    // the factory/adapter has no further outputs. No swap chain is created.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            for i in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(i) else {
                    break;
                };
                let name = adapter.GetDesc1().ok().map(|d| wide_string(&d.Description));
                for j in 0.. {
                    let Ok(output) = adapter.EnumOutputs(j) else {
                        break;
                    };
                    let Ok(desc) = output.GetDesc() else { continue };
                    let entry = details
                        .entry(wide_string(&desc.DeviceName).to_ascii_lowercase())
                        .or_default();
                    entry.adapter = name.clone();
                    entry.hdr = output
                        .cast::<IDXGIOutput6>()
                        .and_then(|output| output.GetDesc1())
                        .ok()
                        .map(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
                }
            }
        }
    }
    details
}

#[cfg(target_os = "macos")]
fn macos_output_details(monitor: &tauri::window::Monitor, display_ids: &[u32]) -> OutputDetails {
    use core_graphics::display::CGDisplay;

    // Use the same physical geometry as the presentation monitor matching.
    // Mirrored displays can share it, so only sample an unambiguous match.
    let scale = monitor.scale_factor();
    let mut matches = display_ids
        .iter()
        .copied()
        .map(CGDisplay::new)
        .filter(|display| {
            let bounds = display.bounds();
            [
                (bounds.origin.x * scale).round() as i32,
                (bounds.origin.y * scale).round() as i32,
            ] == origin(monitor)
                && (display.pixels_wide() as f64 * scale).round() as u32 == monitor.size().width
                && (display.pixels_high() as f64 * scale).round() as u32 == monitor.size().height
        });
    let (refresh_hz, refresh_unavailable) = match (matches.next(), matches.next()) {
        (Some(display), None) => {
            let rate = display
                .display_mode()
                .map(|mode| mode.refresh_rate())
                .filter(|rate| rate.is_finite() && *rate > 0.0);
            (
                rate,
                rate.is_none()
                    .then_some("macos_display_mode_rate_unavailable"),
            )
        }
        _ => (None, Some("macos_display_match_unavailable")),
    };
    OutputDetails {
        refresh_hz,
        unavailable: Some(UnavailableOutputDetails {
            refresh_hz: refresh_unavailable,
            // AppKit's EDR headroom does not establish the display's HDR mode.
            hdr: "macos_hdr_state_unavailable",
            adapter: "macos_display_adapter_unavailable",
        }),
        ..Default::default()
    }
}

#[tauri::command(async)]
pub(crate) fn performance_environment(
    window: WebviewWindow,
    backend: tauri::State<'_, crate::backend_process::BackendProcess>,
    inventory: bool,
) -> Result<Environment, String> {
    crate::presentation::authorize_window(&window, &backend, &["main"])?;
    let displays = if inventory {
        let primary = window.primary_monitor().ok().flatten().as_ref().map(origin);
        #[cfg(windows)]
        let mut details = output_details();
        #[cfg(target_os = "macos")]
        let display_ids = core_graphics::display::CGDisplay::active_displays().unwrap_or_default();
        window.available_monitors().ok().map(|monitors| {
            monitors
                .iter()
                .map(|m| Display {
                    origin: origin(m),
                    size: [m.size().width, m.size().height],
                    scale: m.scale_factor(),
                    primary: primary.map(|p| p == origin(m)),
                    #[cfg(windows)]
                    details: m
                        .name()
                        .and_then(|n| details.remove(&n.to_ascii_lowercase()))
                        .unwrap_or_default(),
                    #[cfg(target_os = "macos")]
                    details: macos_output_details(m, &display_ids),
                    #[cfg(not(any(windows, target_os = "macos")))]
                    details: OutputDetails::default(),
                })
                .collect()
        })
    } else {
        None
    };
    Ok(Environment {
        current_monitor: window.current_monitor().ok().flatten().as_ref().map(origin),
        position: window.outer_position().ok().map(|p| [p.x, p.y]),
        size: window.inner_size().ok().map(|s| [s.width, s.height]),
        scale: window.scale_factor().ok(),
        maximized: window.is_maximized().ok(),
        fullscreen: window.is_fullscreen().ok(),
        displays,
        webview2_version: (cfg!(windows) && inventory)
            .then(tauri::webview_version)
            .and_then(Result::ok),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn performance_window_serializes_known_and_unavailable_states() {
        let environment = Environment {
            current_monitor: None,
            position: None,
            size: None,
            scale: None,
            maximized: Some(false),
            fullscreen: None,
            displays: None,
            webview2_version: None,
        };
        let wire = serde_json::to_value(environment).unwrap();
        assert_eq!(wire["maximized"], false);
        assert_eq!(wire.get("fullscreen"), Some(&serde_json::Value::Null));
    }

    #[test]
    fn performance_display_serializes_negative_origin_and_unknown_hdr() {
        let display = Display {
            origin: [-1920, 60],
            size: [1920, 1080],
            scale: 1.25,
            primary: Some(false),
            details: OutputDetails {
                refresh_hz: Some(59.94),
                unavailable: Some(UnavailableOutputDetails {
                    refresh_hz: None,
                    hdr: "macos_hdr_state_unavailable",
                    adapter: "macos_display_adapter_unavailable",
                }),
                ..Default::default()
            },
        };
        assert_eq!(
            serde_json::to_value(display).unwrap(),
            serde_json::json!({
                "origin":[-1920,60], "size":[1920,1080], "scale":1.25, "primary":false,
                "refresh_hz":59.94, "hdr":null, "adapter":null,
                "unavailable":{"hdr":"macos_hdr_state_unavailable","adapter":"macos_display_adapter_unavailable"}
            })
        );
    }
}
