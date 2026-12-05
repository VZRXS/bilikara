//! Desktop transport for the shared native playback worker.
use serde_json::{Value, json};

#[tauri::command]
pub(crate) async fn apple_native_media_request(
    window: tauri::WebviewWindow,
    document: String,
    request: Value,
) -> Result<Value, String> {
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, document, request);
        Ok(json!({"accepted":false,"code":"native-unavailable",
            "reason":"not-qualified-on-platform","retirement_pending":false}))
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        use tauri::Manager;
        // Without the supervised Host no native execution can exist, so an
        // unsupported shell never fences Legacy playback.
        let Some(backend) = window.try_state::<crate::backend_process::BackendProcess>() else {
            return Ok(json!({"accepted":false,"code":"native-unavailable",
                "reason":"native-host-unavailable","retirement_pending":false}));
        };
        let backend = backend.inner().clone();
        crate::presentation::authorize_window(&window, &backend, &["main"])?;
        if document.is_empty() || document.len() > 128 || request.to_string().len() > 8192 {
            return Err("Invalid desktop media request".into());
        }
        let method = request["method"]
            .as_str()
            .ok_or("Invalid desktop media method")?;
        if !request
            .as_object()
            .is_some_and(|v| v.keys().all(|k| matches!(k.as_str(), "method" | "body")))
        {
            return Err("Invalid desktop media fields".into());
        }
        if !matches!(
            method,
            "document"
                | "retire"
                | "status"
                | "preference"
                | "surface"
                | "command"
                | "poll"
                | "snapshot"
        ) {
            return Err("Invalid desktop media method".into());
        }
        let opening = method == "document";
        #[cfg(target_os = "windows")]
        let preference = crate::native_media::preference_path(&window)?;
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(target_os = "macos")]
            let source = opening.then(|| crate::desktop_local_input::Source::new(backend));
            #[cfg(target_os = "windows")]
            let source =
                opening.then(|| crate::desktop_local_input::Source::new(backend, preference));
            let (send, recv) = std::sync::mpsc::sync_channel(1);
            #[cfg(target_os = "macos")]
            window
                .with_webview(move |view| {
                    let result = native::dispatch(view.inner().cast(), document, request, source);
                    let _ = send.send(result);
                })
                .map_err(|e| e.to_string())?;
            #[cfg(target_os = "windows")]
            window
                .with_webview(move |view| {
                    let result =
                        native::dispatch_windows(view.controller(), document, request, source);
                    let _ = send.send(result);
                })
                .map_err(|e| e.to_string())?;
            recv.recv_timeout(std::time::Duration::from_secs(5))
                .map_err(|_| "Desktop media main-thread request timed out".into())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native {
    use super::*;
    use crate::{
        desktop_local_input::Source,
        native_local_worker::{NativeBridge, RETIREMENT_PENDING, UNAVAILABLE},
    };
    use std::{cell::RefCell, collections::VecDeque, ffi::c_void};
    #[cfg(target_os = "windows")]
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_COLOR, ICoreWebView2Controller, ICoreWebView2Controller2,
    };
    #[cfg(target_os = "windows")]
    use windows_core::Interface;

    #[cfg(target_os = "windows")]
    pub(super) struct Backdrop {
        controller: ICoreWebView2Controller2,
        original: Option<COREWEBVIEW2_COLOR>,
    }
    #[cfg(target_os = "windows")]
    impl Backdrop {
        fn set_visible(&mut self, visible: bool) -> windows_core::Result<()> {
            if visible && self.original.is_none() {
                let mut original = COREWEBVIEW2_COLOR::default();
                unsafe {
                    self.controller.DefaultBackgroundColor(&mut original)?;
                    self.controller
                        .SetDefaultBackgroundColor(COREWEBVIEW2_COLOR::default())?;
                }
                self.original = Some(original);
            }
            if !visible && let Some(original) = self.original {
                unsafe {
                    self.controller.SetDefaultBackgroundColor(original)?;
                }
                self.original = None;
            }
            Ok(())
        }
    }
    #[cfg(target_os = "windows")]
    impl Drop for Backdrop {
        fn drop(&mut self) {
            let _ = self.set_visible(false);
        }
    }

    struct Session {
        view: usize,
        active: Option<String>,
        retired: VecDeque<String>,
        surface_sequence: u64,
        bridge: NativeBridge,
        #[cfg(target_os = "windows")]
        backdrop: Option<Backdrop>,
    }
    thread_local! { static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) }; }

    #[cfg(target_os = "windows")]
    pub(super) fn dispatch_windows(
        controller: ICoreWebView2Controller,
        document: String,
        mut request: Value,
        source: Option<Source>,
    ) -> Value {
        let unavailable = || json!({"accepted":false, "code":"native-surface-unavailable"});
        // The stage visual belongs to the same coordinate space as WebView2,
        // underneath its child HWND in this Wry container.
        let mut parent = Default::default();
        if unsafe { controller.ParentWindow(&mut parent) }.is_err() || parent.0.is_null() {
            return unavailable();
        }
        if request["method"] == "surface" {
            let mut zoom = 0.0_f64;
            if unsafe { controller.ZoomFactor(&mut zoom) }.is_err() || !(0.1..=10.0).contains(&zoom)
            {
                return unavailable();
            }
            for field in ["x", "y", "width", "height"] {
                if let Some(value) = request["body"][field].as_f64() {
                    request["body"][field] = json!(value * zoom);
                }
            }
        }
        let backdrop = controller
            .cast::<ICoreWebView2Controller2>()
            .ok()
            .map(|controller| Backdrop {
                controller,
                original: None,
            });
        dispatch(parent.0.cast_const(), document, request, source, backdrop)
    }

    pub(super) fn dispatch(
        view: *const c_void,
        document: String,
        request: Value,
        source: Option<Source>,
        #[cfg(target_os = "windows")] backdrop: Option<Backdrop>,
    ) -> Value {
        let reject = || json!({"accepted":false,"code":"native-document-unavailable"});
        SESSION.with(|slot| {
            let mut slot = slot.borrow_mut();
            if request["method"] == "document" {
                if slot.as_ref().is_some_and(|s| s.retired.contains(&document)) { return reject(); }
                if slot.as_ref().is_none_or(|s| s.view != view as usize) {
                    if let Some(old) = slot.as_mut() {
                        if let Some(retired) = old.active.take() {
                            old.retired.push_back(retired);
                            if old.retired.len() > 32 { let _ = old.retired.pop_front(); }
                            old.bridge.retire_document();
                        }
                        if old.bridge.retirement_pending() {
                            return json!({"accepted":false,"code":RETIREMENT_PENDING,"retirement_pending":true});
                        }
                    }
                    let Some(source) = source else { return reject(); };
                    let unavailable = |reason: &str| json!({"accepted":false, "code":UNAVAILABLE,
                        "reason":reason, "retirement_pending":false});
                    #[cfg(target_os = "windows")]
                    if backdrop.is_none() { return unavailable("native-backdrop-unavailable"); }
                    let Some(bridge) = (unsafe { NativeBridge::desktop(view, source) }) else {
                        return unavailable("native-stage-unavailable");
                    };
                    let retired = slot.take().map_or_else(VecDeque::new, |s| s.retired);
                    *slot = Some(Session { view: view as usize, active: None, retired, surface_sequence: 0, bridge,
                        #[cfg(target_os = "windows")] backdrop,
                    });
                }
                let Some(s) = slot.as_mut() else { return reject(); };
                if s.active.as_ref() != Some(&document) {
                    s.surface_sequence = 0;
                    #[cfg(target_os = "windows")]
                    if let Some(backdrop) = s.backdrop.as_mut() { let _ = backdrop.set_visible(false); }
                    s.bridge.retire_document();
                    if let Some(old) = s.active.replace(document) {
                        s.retired.push_back(old);
                        if s.retired.len() > 32 { let _ = s.retired.pop_front(); }
                    }
                }
                return json!({"accepted":true});
            }
            let Some(s) = slot.as_mut().filter(|s| s.view == view as usize && s.active.as_ref() == Some(&document))
                else { return reject(); };
            if request["method"] == "retire" {
                #[cfg(target_os = "windows")]
                if let Some(backdrop) = s.backdrop.as_mut() { let _ = backdrop.set_visible(false); }
                s.bridge.retire_document();
                s.active = None;
                s.retired.push_back(document);
                if s.retired.len() > 32 { let _ = s.retired.pop_front(); }
                return json!({"accepted":true});
            }
            if request["method"] == "surface" {
                let Some(sequence) = request["body"]["sequence"].as_u64().filter(|n| *n > 0) else {
                    return json!({"accepted":false,"code":"native-invalid-surface-sequence"});
                };
                // with_webview invocations can reach the main thread in a
                // different order. A superseded resize cannot re-show a stage.
                if sequence <= s.surface_sequence {
                    return json!({"accepted":true});
                }
                s.surface_sequence = sequence;
                #[cfg(target_os = "windows")]
                if let Some(backdrop) = s.backdrop.as_mut()
                    && backdrop.set_visible(request["body"]["visible"] == true).is_err()
                {
                    return json!({"accepted":false,"code":"native-surface-unavailable"});
                }
            }
            s.bridge.request(request)
        })
    }
}
