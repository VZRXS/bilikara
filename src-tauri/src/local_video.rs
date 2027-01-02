// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Main-document-only desktop adapter. The web command accepts no paths.
//! Dialog results are consumed by the supervised Host, never by JavaScript.
use crate::backend_process::{BackendProcess, window_origin_authorized};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tauri_plugin_dialog::DialogExt;

#[path = "../../rust/src/local_library/extensions.rs"]
mod extensions;

static DOCUMENT: AtomicU64 = AtomicU64::new(0);
static OPEN: AtomicBool = AtomicBool::new(false);

// Order the private requests, including when a new page selects before its
// retirement task runs. Never wait on the UI thread or hold this over a dialog.
static RETIRED: Mutex<u64> = Mutex::new(0);

fn with_document(
    generation: u64,
    send: impl Fn(Value) -> Result<Value, String>,
    offer: Option<Value>,
) -> Result<Value, String> {
    let mut retired = RETIRED.lock().unwrap_or_else(|p| p.into_inner());
    if generation != DOCUMENT.load(Ordering::Acquire) {
        return Err("permission".into());
    }
    if *retired != generation {
        send(json!({"op":"retire_offers"}))?;
        *retired = generation;
    }
    if generation != DOCUMENT.load(Ordering::Acquire) {
        return Err("permission".into());
    }
    match offer {
        Some(body) => send(body),
        None => Ok(Value::Null),
    }
}

pub(crate) fn retire_document(backend: Option<BackendProcess>) {
    let generation = DOCUMENT.fetch_add(1, Ordering::AcqRel) + 1;
    if let Some(backend) = backend {
        tauri::async_runtime::spawn_blocking(move || {
            let _ = with_document(generation, |body| backend.local_video(body), None);
        });
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Folder,
    File,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Pick { kind: Kind },
}

fn admitted(label: &str, url: &tauri::Url, base: &str) -> bool {
    label == "main"
        && matches!(url.path(), "/" | "/index.html")
        && url.query().is_none()
        && url.host_str().is_some_and(|host| {
            host.parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        })
        && window_origin_authorized(url.as_str(), base)
}

pub(crate) fn safe_error(error: String) -> String {
    match error.as_str() {
        "permission"
        | "unavailable"
        | "invalid_file"
        | "file_gone"
        | "invalid_request"
        | "forbidden"
        | "host_only"
        | "local_missing"
        | "source_changed"
        | "writing"
        | "overlap"
        | "damaged"
        | "busy"
        | "unseekable"
        | "too_many_files"
        | "unsupported_format"
        | "offline"
        | "permission_lost"
        | "not_downloaded"
        | "missing_component"
        | "read_failed"
        | "write_failed"
        | "space_unknown"
        | "no_space"
        | "storage_restart_required" => error,
        _ => "backend_failure".into(),
    }
}

pub(crate) fn encode(path: &Path) -> String {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        STANDARD.encode(
            path.as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        STANDARD.encode(path.as_os_str().as_bytes())
    }
}

trait Picker {
    fn choose(&self, kind: Kind) -> Result<Option<PathBuf>, String>;
}

struct SystemPicker<'a>(&'a tauri::WebviewWindow);

impl Picker for SystemPicker<'_> {
    fn choose(&self, kind: Kind) -> Result<Option<PathBuf>, String> {
        struct Lease;
        impl Drop for Lease {
            fn drop(&mut self) {
                OPEN.store(false, Ordering::Release);
            }
        }
        if OPEN.swap(true, Ordering::AcqRel) {
            return Err("busy".into());
        }
        let _lease = Lease;
        let dialog = self.0.dialog().file().set_parent(self.0);
        let selected = match kind {
            Kind::Folder => dialog.blocking_pick_folder(),
            Kind::File => dialog
                .add_filter("Video", extensions::VIDEO_EXTENSIONS)
                .blocking_pick_file(),
        };
        selected
            .map(|p| p.into_path().map_err(|_| "permission".to_owned()))
            .transpose()
    }
}

fn dispatch(
    request: Value,
    current: impl Fn() -> bool,
    picker: impl Picker,
    send: impl FnOnce(Value) -> Result<Value, String>,
) -> Result<Value, String> {
    if !current() {
        return Err("permission".into());
    }
    let Action::Pick { kind } = serde_json::from_value(request).map_err(|_| "invalid_file")?;
    let Some(path) = picker.choose(kind)? else {
        return Ok(Value::Null);
    };
    if !current() {
        return Err("permission".into());
    }
    let result = send(json!({"op":"offer","kind":kind,"path":encode(&path)}));
    if !current() {
        return Err("permission".into());
    }
    result.map_err(|code| match code.as_str() {
        "permission" | "file_gone" | "invalid_file" | "busy" | "overlap" | "too_many_files" => code,
        _ => "unavailable".into(),
    })
}

#[tauri::command]
pub(crate) async fn local_video(
    window: tauri::WebviewWindow,
    backend: tauri::State<'_, BackendProcess>,
    request: Value,
) -> Result<Value, String> {
    let generation = DOCUMENT.load(Ordering::Acquire);
    let backend = backend.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let current = || {
            DOCUMENT.load(Ordering::Acquire) == generation
                && backend.host_cookie().is_some()
                && backend.backend_url().ok().flatten().is_some_and(|base| {
                    window
                        .url()
                        .is_ok_and(|url| admitted(window.label(), &url, &base))
                })
        };
        dispatch(request, current, SystemPicker(&window), |body| {
            with_document(
                generation,
                |request| backend.local_video(request),
                Some(body),
            )
        })
    })
    .await
    .map_err(|_| "unavailable".to_string())?
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;
    struct Fake(Option<PathBuf>);
    impl Picker for Fake {
        fn choose(&self, _: Kind) -> Result<Option<PathBuf>, String> {
            Ok(self.0.clone())
        }
    }

    pub(crate) fn pick_folder(backend: &BackendProcess, folder: &Path) -> Value {
        dispatch(
            json!({"op":"pick","kind":"folder"}),
            || true,
            Fake(Some(folder.to_path_buf())),
            |body| backend.local_video(body),
        )
        .unwrap()
    }

    #[test]
    fn only_the_owned_main_document_is_admitted() {
        let origin = "http://127.0.0.1:41234";
        let ok = |label, s: &str| admitted(label, &tauri::Url::parse(s).unwrap(), origin);
        assert!(ok("main", origin));
        assert!(ok("main", &format!("{origin}/index.html#bilikara-legacy")));
        for path in [
            "/remote",
            "/bootstrap/a",
            "/controller.html",
            "/?login=1",
            "/%69ndex.html",
        ] {
            assert!(!ok("main", &format!("{origin}{path}")));
        }
        assert!(!ok("controller", origin));
        assert!(!ok("main", "http://127.0.0.1:41235"));
    }

    #[test]
    fn a_new_document_must_retire_before_offering_even_if_navigation_races() {
        retire_document(None);
        let first = DOCUMENT.load(Ordering::Acquire);
        let offer = || Some(json!({"op":"offer"}));
        let failed = with_document(
            first,
            |body| {
                assert_eq!(body, json!({"op":"retire_offers"}));
                Err("unavailable".into())
            },
            offer(),
        );
        assert_eq!(failed.unwrap_err(), "unavailable");
        let stale = with_document(
            first,
            |body| {
                assert_eq!(body, json!({"op":"retire_offers"}));
                retire_document(None);
                Ok(Value::Null)
            },
            offer(),
        );
        assert_eq!(stale.unwrap_err(), "permission");
        let second = DOCUMENT.load(Ordering::Acquire);
        let calls = Cell::new(0);
        let send = |body: Value| {
            let op = if calls.get() == 0 {
                "retire_offers"
            } else {
                "offer"
            };
            assert_eq!(body, json!({"op":op}));
            calls.set(calls.get() + 1);
            Ok(Value::Null)
        };
        with_document(second, send, offer()).unwrap();
        with_document(second, send, None).unwrap();
        assert!(with_document(first, send, None).is_err());
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn only_one_native_path_goes_to_the_private_channel() {
        let path = PathBuf::from("PRIVATE_ROOT/青空 🎤.mp4");
        let result = dispatch(
            json!({"op":"pick","kind":"file"}),
            || true,
            Fake(Some(path.clone())),
            |body| {
                assert_eq!(
                    body,
                    json!({"op":"offer","kind":"file","path":encode(&path)})
                );
                Ok(json!({"grant":"opaque","name":"青空 🎤.mp4","size":10}))
            },
        )
        .unwrap();
        assert!(!result.to_string().contains("PRIVATE_ROOT"));
        assert_eq!(result["grant"], "opaque");
    }

    #[test]
    fn refusals_are_bounded_and_a_late_offer_is_not_delivered() {
        for code in [
            "invalid_file",
            "permission",
            "file_gone",
            "overlap",
            "busy",
            "too_many_files",
            "private/name",
        ] {
            let result = dispatch(
                json!({"op":"pick","kind":"file"}),
                || true,
                Fake(Some("private".into())),
                |_| Err(safe_error(code.into())),
            );
            assert_eq!(
                result.unwrap_err(),
                if code.contains('/') {
                    "unavailable"
                } else {
                    code
                }
            );
        }
        let current = Cell::new(true);
        assert_eq!(
            dispatch(
                json!({"op":"pick","kind":"folder"}),
                || current.get(),
                Fake(Some("private".into())),
                |_| {
                    current.set(false);
                    Ok(json!({"grant":"late"}))
                }
            )
            .unwrap_err(),
            "permission"
        );
    }

    #[test]
    fn cancel_stale_page_and_injected_paths_never_contact_the_host() {
        let pick = json!({"op":"pick","kind":"folder"});
        let no_host = |_| -> Result<Value, String> { panic!("unexpected request") };
        assert_eq!(
            dispatch(pick.clone(), || true, Fake(None), no_host).unwrap(),
            Value::Null
        );
        let calls = Cell::new(0);
        assert_eq!(
            dispatch(
                pick,
                || calls.replace(1) == 0,
                Fake(Some("private".into())),
                no_host
            )
            .unwrap_err(),
            "permission"
        );
        for request in [
            json!({"op":"pick","kind":"folder","path":"forged"}),
            json!({"op":"register","paths":["forged"]}),
            json!({"op":"check_save","target":"forged"}),
            json!({"op":"list"}),
            json!({"op":"pick","kind":"files"}),
            json!({"op":"retire_offers"}),
            json!({"op":"pick","kind":"folder","root_id":null}),
            json!({"op":"pick","kind":"folder","root_id":".."}),
        ] {
            assert_eq!(
                dispatch(request, || true, Fake(None), no_host).unwrap_err(),
                "invalid_file"
            );
        }
        assert_eq!(
            safe_error("untrusted PRIVATE_ROOT".into()),
            "backend_failure"
        );
        assert_eq!(
            safe_error("storage_restart_required".into()),
            "storage_restart_required"
        );
    }
}
