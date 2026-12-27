// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Playlist export rendering for the in-process Android and iOS Hosts.
//! Both use the shared Rust service and the bundled font, exactly as desktop.
use bilikara_runtime::native_host::RemoteExportRenderer;
use std::sync::{Arc, OnceLock};
use tauri::Manager;

/// The bundled font is copied to private cache only on the first image
/// export; an I/O failure remains retryable.
pub(crate) fn renderer(app: &tauri::AppHandle, version: String) -> RemoteExportRenderer {
    let assets = app.asset_resolver();
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string());
    let ready = OnceLock::new();
    Arc::new(move |spec, output| {
        let cache = cache
            .as_ref()
            .map_err(Clone::clone)?
            .join("playlist-export-font");
        let path = cache.join("SourceHanSans-VF.ttf");
        if ready.get().is_none()
            && serde_json::from_str::<serde_json::Value>(spec).is_ok_and(|s| s["format"] != "csv")
        {
            std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
            let font = assets
                .get("fonts/SourceHanSans-VF.ttf".to_owned())
                .ok_or("Bundled export font unavailable")?;
            std::fs::write(&path, font.bytes).map_err(|e| e.to_string())?;
            let _ = ready.set(());
        }
        bilikara_runtime::native_host::render_rust_export(spec, output, &path, &version)
    })
}
