// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::io::Read;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;

const MAX_PENDING_APPENDS: usize = 64;

#[derive(Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct AppendAuthorization(String);

impl std::fmt::Debug for AppendAuthorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

#[cfg(feature = "native-host")]
impl AppendAuthorization {
    pub(crate) fn bearer(key: &str) -> Self {
        if key.is_empty() {
            Self::default()
        } else {
            Self(format!("Bearer {key}"))
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum CloudflareOperation {
    Request {
        method: String,
        path: String,
        #[serde(default)]
        payload: Option<Value>,
        #[serde(default)]
        authorization: String,
    },
    Append {
        #[serde(default)]
        entries: Vec<Value>,
    },
    EnqueueAppend {
        #[serde(skip)]
        permit: Option<Arc<AtomicBool>>,
        #[serde(default)]
        authorization: AppendAuthorization,
        #[serde(default)]
        entries: Vec<Value>,
    },
}

#[derive(Clone, Debug, Deserialize)]
pub struct CloudflareServiceRequest {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    pub base_url: String,
    #[serde(default = "default_user_agent")]
    pub user_agent: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(flatten)]
    pub operation: CloudflareOperation,
}

#[derive(Clone, Debug, Serialize)]
pub struct CloudflareServiceError {
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_preview: Option<String>,
}

#[derive(Clone)]
struct AppendJob {
    permit: Option<Arc<AtomicBool>>,
    base_url: String,
    user_agent: String,
    timeout_ms: u64,
    records: Vec<Value>,
    authorization: AppendAuthorization,
    feedback: Option<std::sync::mpsc::Sender<u64>>,
}

static APPEND_QUEUE: OnceLock<Option<SyncSender<AppendJob>>> = OnceLock::new();

pub fn execute_cloudflare(
    request: &CloudflareServiceRequest,
) -> Result<Value, CloudflareServiceError> {
    execute_with_feedback(request, None)
}

pub(crate) fn execute_with_feedback(
    request: &CloudflareServiceRequest,
    feedback: Option<std::sync::mpsc::Sender<u64>>,
) -> Result<Value, CloudflareServiceError> {
    execute_guarded(request, feedback, None)
}
pub(crate) fn execute_guarded(
    request: &CloudflareServiceRequest,
    feedback: Option<std::sync::mpsc::Sender<u64>>,
    guard: Option<&AtomicBool>,
) -> Result<Value, CloudflareServiceError> {
    if request.schema_version != 1 {
        return Err(failure("invalid_request", "unsupported schema version"));
    }
    validate_base_url(&request.base_url)?;
    match &request.operation {
        CloudflareOperation::Request {
            method,
            path,
            payload,
            authorization,
        } => request_json(
            &request.base_url,
            &request.user_agent,
            request.timeout_ms,
            method,
            path,
            payload.as_ref(),
            (authorization, guard),
        )
        .map(|payload| json!({"payload": payload})),
        CloudflareOperation::Append { entries } => append_entries(
            &request.base_url,
            &request.user_agent,
            request.timeout_ms,
            entries,
        ),
        CloudflareOperation::EnqueueAppend {
            permit,
            entries,
            authorization,
        } => {
            let records = normalize_entries(entries);
            if records.is_empty() || permit.as_ref().is_some_and(|p| !p.load(Ordering::Acquire)) {
                return Ok(json!({"accepted": false, "count": 0}));
            }
            let count = records.len();
            let job = AppendJob {
                permit: permit.clone(),
                base_url: request.base_url.trim_end_matches('/').to_owned(),
                user_agent: request.user_agent.clone(),
                timeout_ms: request.timeout_ms,
                records,
                authorization: authorization.clone(),
                feedback,
            };
            let sender = append_sender().as_ref().ok_or_else(|| {
                failure(
                    "queue_unavailable",
                    "Cloudflare append worker is unavailable",
                )
            })?;
            match sender.try_send(job) {
                Ok(()) => Ok(json!({"accepted": true, "count": count})),
                Err(TrySendError::Full(_)) => Ok(json!({
                    "accepted": false,
                    "count": count,
                    "reason": "queue_full",
                })),
                Err(TrySendError::Disconnected(_)) => Err(failure(
                    "queue_unavailable",
                    "Cloudflare append worker is unavailable",
                )),
            }
        }
    }
}

fn append_sender() -> &'static Option<SyncSender<AppendJob>> {
    APPEND_QUEUE.get_or_init(|| {
        let (sender, receiver) = sync_channel::<AppendJob>(MAX_PENDING_APPENDS);
        let worker = thread::Builder::new()
            .name("cloudflare-pool-append".to_owned())
            .spawn(move || {
                while let Ok(job) = receiver.recv() {
                    if job
                        .permit
                        .as_ref()
                        .is_some_and(|p| !p.load(Ordering::Acquire))
                    {
                        continue;
                    }
                    match request_json(
                        &job.base_url,
                        &job.user_agent,
                        job.timeout_ms,
                        "POST",
                        "/batch-add",
                        Some(&json!({"records": job.records})),
                        (&job.authorization.0, job.permit.as_deref()),
                    ) {
                        Ok(result) => {
                            if let Some(feedback) = job.feedback {
                                let skipped = result["skipped_unqualified"].as_u64().unwrap_or(0);
                                let _ = feedback.send(skipped);
                            }
                        }
                        Err(error) => eprintln!(
                            "[bilikara:cloudflare] background append failed: {}",
                            error.kind
                        ),
                    }
                }
            });
        worker.ok().map(|_| sender)
    })
}

fn append_entries(
    base_url: &str,
    user_agent: &str,
    timeout_ms: u64,
    entries: &[Value],
) -> Result<Value, CloudflareServiceError> {
    let records = normalize_entries(entries);
    if records.is_empty() {
        return Ok(json!({"attempted": 0, "added": 0}));
    }
    let attempted = records.len();
    // Invalidate on start and completion, including failures and queued appends.
    // An earlier in-flight read cannot republish pre-mutation data.
    struct Invalidate;
    impl Drop for Invalidate {
        fn drop(&mut self) {
            let _ = crate::shared_catalog::invalidate();
        }
    }
    crate::shared_catalog::invalidate()
        .map_err(|_| failure("state_unavailable", "Catalog state unavailable"))?;
    let _invalidate = Invalidate;
    let payload = request_json(
        base_url,
        user_agent,
        timeout_ms,
        "POST",
        "/batch-add",
        Some(&json!({"records": records})),
        ("", None),
    )?;
    let mut result = payload.as_object().cloned().ok_or_else(|| {
        failure(
            "invalid_response",
            "Cloudflare append returned an invalid response",
        )
    })?;
    result
        .entry("attempted".to_owned())
        .or_insert_with(|| json!(attempted));
    Ok(Value::Object(result))
}

fn request_json(
    base_url: &str,
    user_agent: &str,
    timeout_ms: u64,
    method: &str,
    path: &str,
    payload: Option<&Value>,
    (authorization, permit): (&str, Option<&AtomicBool>),
) -> Result<Value, CloudflareServiceError> {
    if !path.starts_with('/') || path.starts_with("//") {
        return Err(failure(
            "invalid_request",
            "Cloudflare path must be relative to the configured API",
        ));
    }
    let method = Method::from_bytes(method.trim().to_uppercase().as_bytes())
        .map_err(|_| failure("invalid_request", "unsupported HTTP method"))?;
    if method != Method::GET && method != Method::POST {
        return Err(failure("invalid_request", "unsupported HTTP method"));
    }
    let client = crate::http_client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(timeout_ms.clamp(100, 300_000)))
        .build()
        .map_err(transport_failure)?;
    let url = format!("{}{}", base_url.trim_end_matches('/'), path);
    let mut builder = client
        .request(method, url)
        .header("Accept", "application/json")
        .header("User-Agent", user_agent);
    if !authorization.trim().is_empty() {
        builder = builder.header("Authorization", authorization.trim());
    }
    if let Some(payload) = payload {
        builder = builder.json(payload);
    }
    // Recheck after client creation and serialization. No application lock
    // is held across I/O, and a subsequent opt-in cannot revive this permit.
    if permit.is_some_and(|p| !p.load(Ordering::Acquire)) {
        return Err(failure("upload_disabled", "Catalog sharing disabled"));
    }
    let response = builder.send().map_err(transport_failure)?;
    let status = response.status();
    let limit = if status.is_success() {
        32 * 1024 * 1024
    } else {
        4096
    };
    let mut bytes = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failure("transport", "Cloudflare response read failed"))?;
    if status.is_success() && bytes.len() as u64 > limit {
        return Err(failure(
            "response_too_large",
            "Cloudflare response exceeds limit",
        ));
    }
    let body = String::from_utf8_lossy(&bytes);
    if !status.is_success() {
        return Err(CloudflareServiceError {
            kind: "http_status".to_owned(),
            message: format!("HTTP {}", status.as_u16()),
            status_code: Some(status.as_u16()),
            body_preview: Some(body.chars().take(4096).collect()),
        });
    }
    serde_json::from_slice(&bytes).map_err(|_| CloudflareServiceError {
        kind: "invalid_json".to_owned(),
        message: "response body is not valid JSON".to_owned(),
        status_code: Some(status.as_u16()),
        body_preview: Some(body.chars().take(4096).collect()),
    })
}

fn normalize_entries(entries: &[Value]) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    entries
        .iter()
        .filter_map(Value::as_object)
        .filter_map(normalize_entry)
        .filter(|entry| {
            entry
                .get("bvid")
                .and_then(Value::as_str)
                .is_some_and(|bvid| seen.insert(bvid.to_owned()))
        })
        .collect()
}

// Legacy catalog rows have no provider. Reject an explicitly different
// source before extracting a BV or allowing it to shadow a genuine upload.
pub(crate) fn catalog_source(entry: &Map<String, Value>) -> bool {
    entry
        .get("media_source")
        .is_none_or(|source| source["provider"] == "bilibili")
        && !entry
            .get("key")
            .and_then(Value::as_str)
            .is_some_and(|key| key.starts_with("local:"))
}

pub(crate) fn normalize_entry(entry: &Map<String, Value>) -> Option<Value> {
    if !catalog_source(entry) {
        return None;
    }
    let bvid = text(entry, &["bvid"]);
    let title = text(entry, &["title"]);
    if !valid_bvid(&bvid) || title.is_empty() || title == "已失效视频" {
        return None;
    }
    let mut url = text(entry, &["url"]);
    if url.is_empty() {
        url = format!("https://www.bilibili.com/video/{bvid}");
    }
    let mut result = Map::from_iter([
        (
            "mid".to_owned(),
            Value::String(text(entry, &["mid", "owner_mid"])),
        ),
        ("bvid".to_owned(), Value::String(bvid)),
        ("title".to_owned(), Value::String(title)),
        ("url".to_owned(), Value::String(url)),
        (
            "owner_name".to_owned(),
            Value::String(text(entry, &["owner_name", "author"])),
        ),
        (
            "owner_url".to_owned(),
            Value::String(text(entry, &["owner_url"])),
        ),
    ]);
    for key in [
        "cover_url",
        "rank",
        "played_count",
        "preserved_1",
        "preserved_2",
        "preserved_3",
        "preserved_4",
        "preserved_5",
        "tag_1",
        "tag_2",
        "tag_3",
        "tag_4",
        "tag_5",
        "tag_status",
    ] {
        if let Some(value) = entry.get(key).filter(|value| !value.is_null()) {
            result.insert(key.to_owned(), Value::String(value_text(value)));
        }
    }
    Some(Value::Object(result))
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        Value::Bool(boolean) => boolean.to_string(),
        _ => value.to_string(),
    }
}

fn valid_bvid(value: &str) -> bool {
    value.len() == 12
        && value.starts_with("BV")
        && value[2..]
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
}

fn text(entry: &Map<String, Value>, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| entry.get(*key))
        .and_then(|value| match value {
            Value::String(text) => Some(text.trim().to_owned()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

fn validate_base_url(value: &str) -> Result<(), CloudflareServiceError> {
    let parsed = url::Url::parse(value.trim())
        .map_err(|_| failure("invalid_request", "invalid Cloudflare API URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.cannot_be_a_base() {
        return Err(failure("invalid_request", "invalid Cloudflare API URL"));
    }
    Ok(())
}

fn transport_failure(error: reqwest::Error) -> CloudflareServiceError {
    CloudflareServiceError {
        kind: if error.is_timeout() {
            "timeout".to_owned()
        } else {
            "transport".to_owned()
        },
        message: error.to_string(),
        status_code: error.status().map(|status| status.as_u16()),
        body_preview: None,
    }
}

fn failure(kind: &str, message: impl Into<String>) -> CloudflareServiceError {
    CloudflareServiceError {
        kind: kind.to_owned(),
        message: message.into(),
        status_code: None,
        body_preview: None,
    }
}

fn schema_version() -> u32 {
    1
}

fn default_user_agent() -> String {
    "bilikara/dev (+https://github.com/VZRXS/bilikara)".to_owned()
}

fn default_timeout_ms() -> u64 {
    12_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::local_source::fixture as local;

    #[test]
    fn catalog_upload_revoked_before_send_never_contacts_the_receiver() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let permit = AtomicBool::new(false);
        let error = request_json(
            &format!("http://{}", listener.local_addr().unwrap()),
            "fixture",
            200,
            "POST",
            "/append",
            Some(&json!({"entries": []})),
            ("", Some(&permit)),
        )
        .unwrap_err();
        assert_eq!(error.kind, "upload_disabled");
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn queued_appends_deliver_only_configured_bearer_and_return_only_skip_count() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for configured in [true, false] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut lines = Vec::new();
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    lines.push(line.trim().to_owned());
                }
                assert!(lines[0].starts_with("POST /batch-add "));
                let headers: Vec<_> = lines
                    .iter()
                    .filter_map(|line| line.split_once(':'))
                    .collect();
                let auth = headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                    .map(|(_, v)| v.trim());
                assert!(auth == configured.then_some("Bearer fixture_private_key"));
                let len: usize = headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .unwrap()
                    .1
                    .trim()
                    .parse()
                    .unwrap();
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                for marker in [
                    "fixture_private_key",
                    "PRIVATE-",
                    local::FILE,
                    "local:host:",
                ] {
                    assert!(!body.contains(marker));
                }
                let payload: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(payload["records"].as_array().unwrap().len(), 1);
                assert_eq!(payload["records"][0]["title"], "Song");
                let reply = r#"{"skipped_unqualified":1,"unqualified_bvids":["private-id"]}"#;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.len(),
                    reply
                )
                .unwrap();
            }
        });
        for configured in [true, false] {
            let mut forged = json!(local::item(local::FILE));
            forged["bvid"] = json!("BV1xx411c7mD");
            let mut request = json!({"base_url":url,"operation":"enqueue_append","entries":[
                forged, {"bvid":"BV1xx411c7mD","title":"Song"}
            ]});
            if configured {
                request["authorization"] = json!("Bearer fixture_private_key");
            }
            let request = serde_json::from_value(request).unwrap();
            assert!(!format!("{request:?}").contains("fixture_private_key"));
            let (tx, rx) = std::sync::mpsc::channel();
            assert_eq!(
                execute_with_feedback(&request, Some(tx)).unwrap()["accepted"],
                true
            );
            assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
        }
        server.join().unwrap();
    }

    #[test]
    fn shared_catalog_payload_excludes_marked_local_rows_before_deduplication() {
        let song = local::item(local::FILE);
        let mut forged = json!(song);
        forged["bvid"] = json!("BV1xx411c7mD");
        let key_only = json!({"key":song.media_source.local_key(), "bvid":"BV1zz411c7mD", "title":local::TITLE});
        let online = json!({"bvid":"BV1xx411c7mD", "title":"Song"});
        for (operation, expected) in [
            ("append", json!({"attempted":0, "added":0})),
            ("enqueue_append", json!({"accepted":false, "count":0})),
        ] {
            let request = serde_json::from_value(json!({
                "base_url":"http://127.0.0.1:1", "operation":operation,
                "entries":[song, forged, key_only]
            }))
            .unwrap();
            assert_eq!(execute_cloudflare(&request).unwrap(), expected);
        }
        let mixed = normalize_entries(&[json!(song), forged, key_only, online.clone()]);
        assert_eq!(mixed, normalize_entries(&[online]));
        assert_eq!(mixed.len(), 1);
        let payload = json!({"records":mixed}).to_string();
        for marker in ["PRIVATE-", local::FILE, "local:host:", &song.id] {
            assert!(!payload.contains(marker));
        }
    }

    #[test]
    fn normalization_filters_invalid_and_duplicate_entries() {
        let entries = vec![
            json!({"bvid": "BV1xx411c7mD", "title": "Song"}),
            json!({"bvid": "BV1xx411c7mD", "title": "Duplicate"}),
            json!({"bvid": "invalid", "title": "Bad"}),
            json!({"bvid": "BV1yy411c7mD", "title": "已失效视频"}),
        ];
        let normalized = normalize_entries(&entries);
        assert_eq!(normalized.len(), 1);
        assert_eq!(
            normalized[0]["url"],
            "https://www.bilibili.com/video/BV1xx411c7mD"
        );
    }
}
