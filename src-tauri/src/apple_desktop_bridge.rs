//! Desktop transport for the shared Apple playback worker.
use serde_json::{Value, json};

#[tauri::command]
pub(crate) async fn apple_native_media_request(
    window: tauri::WebviewWindow, document: String, request: Value,
) -> Result<Value, String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, document, request);
        Ok(json!({"accepted":false,"code":"not-qualified-on-platform"}))
    }
    #[cfg(target_os = "macos")]
    {
        use tauri::Manager;
        let backend = window.try_state::<crate::backend_process::BackendProcess>()
            .ok_or("Host unavailable")?.inner().clone();
        crate::presentation::authorize_window(&window, &backend, &["main"])?;
        if document.is_empty() || document.len() > 128 || request.to_string().len() > 8192 {
            return Err("Invalid Apple media request".into());
        }
        let method = request["method"].as_str().ok_or("Invalid Apple media method")?;
        if !request.as_object().is_some_and(|v| v.keys().all(|k| matches!(k.as_str(), "method" | "body"))) {
            return Err("Invalid Apple media fields".into());
        }
        if !matches!(method, "document" | "retire" | "status" | "preference" | "surface" | "command" | "poll" | "snapshot") {
            return Err("Invalid Apple media method".into());
        }
        let opening = method == "document";
        tauri::async_runtime::spawn_blocking(move || {
            let source = opening.then(|| crate::apple_desktop_input::Source::new(backend));
            let (send, recv) = std::sync::mpsc::sync_channel(1);
            window.with_webview(move |view| {
                let result = native::dispatch(view.inner().cast(), document, request, source);
                let _ = send.send(result);
            }).map_err(|e| e.to_string())?;
            recv.recv_timeout(std::time::Duration::from_secs(5))
                .map_err(|_| "Apple media main-thread request timed out".into())
        }).await.map_err(|e| e.to_string())?
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use crate::{apple_desktop_input::Source, apple_native_media::Bridge};
    use std::{cell::RefCell, collections::VecDeque, ffi::c_void};
    struct Session {
        view: usize,
        active: Option<String>,
        retired: VecDeque<String>,
        bridge: Bridge,
    }
    thread_local! { static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) }; }

    pub(super) fn dispatch(view: *const c_void, document: String, request: Value, source: Option<Source>) -> Value {
        let reject = || json!({"accepted":false,"code":"apple-document-unavailable"});
        SESSION.with(|slot| {
            let mut slot = slot.borrow_mut();
            if request["method"] == "document" {
                if slot.as_ref().is_some_and(|s| s.retired.contains(&document)) { return reject(); }
                if slot.as_ref().is_none_or(|s| s.view != view as usize) {
                    let Some(source) = source else { return reject(); };
                    let Some(bridge) = (unsafe { Bridge::desktop(view, source) }) else { return reject(); };
                    *slot = Some(Session { view: view as usize, active: None, retired: VecDeque::new(), bridge });
                }
                let Some(s) = slot.as_mut() else { return reject(); };
                if s.active.as_ref() != Some(&document) {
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
                s.bridge.retire_document();
                s.active = None;
                s.retired.push_back(document);
                if s.retired.len() > 32 { let _ = s.retired.pop_front(); }
                return json!({"accepted":true});
            }
            s.bridge.request(request)
        })
    }
}
