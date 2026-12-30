// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Device-local upload preference. Reading the catalog and adding songs do
//! not depend on acknowledgement or delivery of an upload.
use super::*;
use crate::app_state::native_session::NativeSession;
use crate::native_host_storage::{publish_sidecar, regular_sidecar};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};

const FILE: &str = "catalog-upload.json";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    pub enabled: bool,
    informed: bool,
}

// No native upload is permitted until the Host has loaded its preferences.
#[derive(Debug, Default)]
pub(crate) struct Upload {
    pub settings: Settings,
    // An opt-out takes effect even if the device cannot save it.
    temporary: bool,
    // A retired generation stays retired even when sharing is immediately
    // re-enabled. Queued requests and in-progress scans retain their original permit.
    pub permit: Arc<AtomicBool>,
}

impl Upload {
    fn new(settings: Settings) -> Self {
        Self {
            settings,
            temporary: false,
            permit: Arc::new(AtomicBool::new(settings.enabled)),
        }
    }

    pub(super) fn load(directory: &Path) -> Self {
        let read = || -> io::Result<Settings> {
            let path = directory.join(FILE);
            regular_sidecar(&path)?;
            let mut bytes = Vec::new();
            std::fs::File::open(path)?
                .take(4097)
                .read_to_end(&mut bytes)?;
            if bytes.len() > 4096 {
                return Err(io::Error::other("Oversized upload settings"));
            }
            Ok(serde_json::from_slice(&bytes)?)
        };
        match read() {
            Ok(settings) => Self::new(settings),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::new(Settings {
                enabled: true,
                informed: false,
            }),
            Err(_) => {
                eprintln!("[catalog] cannot read upload settings, disabling contributions");
                Self::default()
            }
        }
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        self.permit.store(false, Ordering::Release);
    }
}

pub(super) fn route(
    session: &mut NativeSession,
    directory: &Path,
    method: &Method,
    body: &Value,
) -> Result<Value, ApiError> {
    let mut next = session.upload.settings;
    match *method {
        Method::GET => {}
        Method::POST => {
            let values = body
                .as_object()
                .filter(|o| !o.is_empty())
                .ok_or_else(|| ApiError::invalid("需要上传设置"))?;
            for (key, value) in values {
                match (key.as_str(), value.as_bool()) {
                    ("enabled", Some(enabled)) => next.enabled = enabled,
                    ("informed", Some(true)) => next.informed = true,
                    _ => return Err(ApiError::invalid("上传设置无效")),
                }
            }
            if next != session.upload.settings
                || (session.upload.temporary && values.contains_key("enabled"))
            {
                // Revoke in-flight work before disk I/O. An unsuccessful opt-in
                // must never grant permission, even for the current run.
                let disabling = session.upload.settings.enabled && !next.enabled;
                if disabling {
                    session.upload.permit.store(false, Ordering::Release);
                    session.library_queue.revoke_uploads();
                }
                let saved = publish_sidecar(
                    directory,
                    &directory.join(FILE),
                    &serde_json::to_vec(&next).expect("boolean settings"),
                );
                if disabling || saved.is_ok() {
                    if next.enabled != session.upload.settings.enabled {
                        session.upload = Upload::new(next);
                    } else {
                        session.upload.settings = next;
                    }
                    session.upload.temporary = saved.is_err();
                    session.revision += 1;
                }
                saved.map_err(|_| {
                    ApiError::new(503, "catalog_upload_storage", "无法保存曲库上传设置")
                })?;
            }
        }
        _ => return Err(ApiError::new(405, "method_not_allowed", "不支持此方法")),
    }
    let mut response = json!(next);
    if session.upload.temporary {
        response["temporary"] = json!(true);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_host::transport_concurrency_tests::http_context;
    #[test]
    fn catalog_upload_failed_save_still_revokes_and_allows_retry() {
        let directory = std::env::temp_dir().join(format!("catalog-upload-{}", token().unwrap()));
        let blocked = directory.join("catalog-upload.pending");
        std::fs::create_dir_all(&blocked).unwrap();
        let mut session = NativeSession::default();
        assert!(!session.upload.permit.load(Ordering::Acquire));
        session.upload = Upload::load(&directory);
        let permit = session.upload.permit.clone();
        assert!(permit.load(Ordering::Acquire));
        let post = |session: &mut NativeSession, enabled| {
            route(
                session,
                &directory,
                &Method::POST,
                &json!({"enabled":enabled}),
            )
        };
        assert_eq!(post(&mut session, false).unwrap_err().status, 503);
        assert!(!permit.load(Ordering::Acquire));
        assert_eq!(post(&mut session, true).unwrap_err().status, 503);
        assert!(!session.upload.permit.load(Ordering::Acquire));
        assert_eq!(
            route(&mut session, &directory, &Method::GET, &Value::Null).unwrap(),
            json!({"enabled":false,"informed":false,"temporary":true})
        );
        assert!(Upload::load(&directory).settings.enabled);
        std::fs::remove_dir(blocked).unwrap();
        assert_eq!(
            post(&mut session, false).unwrap(),
            json!({"enabled":false,"informed":false})
        );
        assert!(!Upload::load(&directory).settings.enabled);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn catalog_upload_host_only_and_persistent() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
        let remote = Identity {
            token: app.native_join_remote("", "remote".into()).unwrap(),
            loopback: false,
            client: "remote".into(),
        };
        let directory = std::env::temp_dir().join(format!("catalog-upload-{}", token().unwrap()));
        std::fs::create_dir(&directory).unwrap();
        app.native().upload = Upload::load(&directory);
        let previous = with_app(|current| Ok(std::mem::replace(current, app))).unwrap();
        let result = std::panic::catch_unwind(|| {
            let mut context = http_context(9123, Arc::new(|_| None));
            Arc::get_mut(&mut context).unwrap().directory = directory.clone();
            let route = |who: &Identity, method: &Method, body| {
                api::dispatch(
                    &context,
                    who,
                    who.loopback,
                    method,
                    "/api/catalog/upload",
                    "",
                    body,
                )
            };
            assert_eq!(
                route(&host, &Method::GET, Value::Null).unwrap(),
                json!({"enabled":true,"informed":false})
            );
            for method in [Method::GET, Method::POST] {
                assert_eq!(
                    route(&remote, &method, json!({"enabled":false}))
                        .unwrap_err()
                        .status,
                    403
                );
            }
            assert!(route(&host, &Method::POST, json!({"enabled":"false"})).is_err());
            assert!(route(&host, &Method::POST, json!({"informed":false})).is_err());
            contributor_key::settings(
                &directory,
                &Method::POST,
                &json!({"key":"test-contributor"}),
            )
            .unwrap();
            let previous = catalog_append::completion(&directory);
            assert_ne!(previous.authorization, Default::default());
            assert_eq!(
                route(
                    &host,
                    &Method::POST,
                    json!({"enabled":false,"informed":true})
                )
                .unwrap(),
                json!({"enabled":false,"informed":true})
            );
            assert_eq!(
                json!(catalog_upload::Upload::load(&directory).settings),
                json!({"enabled":false,"informed":true})
            );
            let disabled = catalog_append::permit();
            assert_eq!(
                route(&host, &Method::POST, json!({"enabled":true})).unwrap(),
                json!({"enabled":true,"informed":true})
            );
            assert!(catalog_append::permit().load(Ordering::Acquire));
            for permit in [previous.permit.unwrap(), disabled] {
                assert!(!permit.load(Ordering::Acquire));
                let mut local =
                    json!({"item_count":1,"entries":[{"bvid":"BV1xx411c7mD","title":"Song"}]});
                catalog_append::source_result(
                    &directory,
                    &mut local,
                    true,
                    permit.clone(),
                    &Default::default(),
                )
                .unwrap();
                assert_eq!(local, json!({"item_count":1}));
                use crate::cloudflare_service::{
                    CloudflareOperation, CloudflareServiceRequest, execute_cloudflare,
                };
                let result = execute_cloudflare(&CloudflareServiceRequest {
                    schema_version: 1,
                    base_url: "https://example.invalid".into(),
                    user_agent: "fixture".into(),
                    timeout_ms: 200,
                    operation: CloudflareOperation::EnqueueAppend {
                        entries: vec![json!({"bvid":"BV1xx411c7mD","title":"Song"})],
                        permit: Some(permit),
                        authorization: previous.authorization.clone(),
                    },
                })
                .unwrap();
                assert_eq!(result["accepted"], false);
            }
            std::fs::write(directory.join("catalog-upload.json"), b"{").unwrap();
            assert!(!catalog_upload::Upload::load(&directory).settings.enabled);
        });
        with_app(|app| {
            *app = previous;
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(directory).unwrap();
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
    }
}
