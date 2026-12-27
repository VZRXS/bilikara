// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use crate::json_http::{HttpHeader, JsonHttpRequest, execute_json_request};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::thread;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const REDACTED: &str = "[REDACTED]";
const MAX_LOG_FILES: usize = 8;
const MAX_LOG_BYTES: u64 = 64 * 1024;
const MAX_MARKDOWN_LOG_LINES: usize = 80;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticRequest {
    pub app_home: PathBuf,
    pub log_dir: PathBuf,
    #[serde(default)]
    pub additional_logs: Vec<PathBuf>,
    #[serde(default)]
    pub config_files: Vec<PathBuf>,
    pub system: Value,
    pub tools_and_tasks: Value,
    pub cache_policy: Value,
    pub runtime_state: Value,
    #[serde(default)]
    pub export_diagnostics: Vec<Value>,
    #[serde(default)]
    pub internet_remote_diagnostics: Vec<Value>,
    #[serde(default)]
    pub local_usernames: Vec<String>,
    #[serde(default)]
    pub connectivity_override: Option<Value>,
    #[serde(default)]
    pub connectivity_targets: BTreeMap<String, String>,
    #[serde(default = "default_timeout_ms")]
    pub connectivity_timeout_ms: u64,
    /// A native Host's typed cast session end summaries (classified names and
    /// typed numbers only). Never read from request JSON: it is inserted into
    /// runtime-state after redaction, so the generic sensitive-key rule (any
    /// key containing `session`) still hides same-named fields elsewhere.
    #[cfg(feature = "native-host")]
    #[serde(skip)]
    pub(crate) cast_session_ends: Option<crate::app_state::cast::session_ends::Report>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiagnosticResult {
    pub markdown: String,
    pub files: BTreeMap<String, String>,
    pub zip_base64: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiagnosticError {
    pub kind: &'static str,
    pub message: String,
}

fn default_timeout_ms() -> u64 {
    5_000
}

pub fn build_diagnostic_artifact(
    request: &DiagnosticRequest,
) -> Result<DiagnosticResult, DiagnosticError> {
    let names = Redactor::new(&request.local_usernames);
    let system = redact_value(request.system.clone(), "", &names);
    let tools_and_tasks = redact_value(request.tools_and_tasks.clone(), "", &names);
    let policy = redact_value(request.cache_policy.clone(), "", &names);
    let runtime = redact_value(request.runtime_state.clone(), "", &names);
    #[cfg(feature = "native-host")]
    let runtime = with_session_ends(runtime, request.cast_session_ends.as_ref());
    let exports = sanitize_exports(&request.export_diagnostics, &names);
    let internet_remote =
        sanitize_internet_remote_diagnostics(&request.internet_remote_diagnostics, &names);
    let disk = disk_snapshot(&request.app_home, &names);
    let connectivity = request.connectivity_override.clone().unwrap_or_else(|| {
        probe_connectivity(
            &request.connectivity_targets,
            request.connectivity_timeout_ms,
            &names,
        )
    });
    let configs = collect_configs(&request.config_files, &names);
    let mut logs = collect_logs(&request.log_dir, &names);
    for path in request.additional_logs.iter().take(4) {
        if let Some(text) = read_log_tail(path, &names) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            logs.insert(format!("shell__{name}"), text);
        }
    }

    let mut files = BTreeMap::<String, Vec<u8>>::new();
    files.insert("system.json".to_owned(), json_bytes(&system));
    files.insert(
        "tools-and-tasks.json".to_owned(),
        json_bytes(&tools_and_tasks),
    );
    files.insert("download-policy.json".to_owned(), json_bytes(&policy));
    files.insert("runtime-state.json".to_owned(), json_bytes(&runtime));
    files.insert("disk.json".to_owned(), json_bytes(&disk));
    files.insert("connectivity.json".to_owned(), json_bytes(&connectivity));
    files.insert("export-diagnostics.json".to_owned(), json_bytes(&exports));
    files.insert(
        "internet-remote-diagnostics.json".to_owned(),
        json_bytes(&internet_remote),
    );
    for (name, payload) in configs {
        files.insert(format!("config/{name}"), json_bytes(&payload));
    }
    for (name, payload) in &logs {
        files.insert(format!("logs/{name}"), payload.as_bytes().to_vec());
    }

    let markdown = build_markdown(MarkdownInputs {
        system: &system,
        tools_and_tasks: &tools_and_tasks,
        policy: &policy,
        runtime: &runtime,
        disk: &disk,
        connectivity: &connectivity,
        exports: &exports,
        internet_remote: &internet_remote,
        logs: &logs,
    });
    let zip_bytes = build_zip(&markdown, &files)?;
    let encoded_files = files
        .into_iter()
        .map(|(name, payload)| (name, BASE64.encode(payload)))
        .collect();
    Ok(DiagnosticResult {
        markdown,
        files: encoded_files,
        zip_base64: BASE64.encode(zip_bytes),
    })
}

pub fn probe_connectivity_only(
    targets: &BTreeMap<String, String>,
    timeout_ms: u64,
    local_usernames: &[String],
) -> Value {
    probe_connectivity(targets, timeout_ms, &Redactor::new(local_usernames))
}

/// T7a's report is already a typed, fail-closed projection. Keep this an
/// explicit Rust entry point until T5 owns the active trace; never accept raw
/// frontend JSON here or create a second global cast-state authority.
#[cfg(feature = "native-host")]
pub(crate) fn build_diagnostic_artifact_with_cast(
    request: &DiagnosticRequest,
    cast: &crate::dlna::diagnostics::Report,
) -> Result<DiagnosticResult, DiagnosticError> {
    let mut result = build_diagnostic_artifact(request)?;
    let mut files = result
        .files
        .iter()
        .map(|(name, data)| {
            BASE64
                .decode(data)
                .map(|bytes| (name.clone(), bytes))
                .map_err(|_| DiagnosticError {
                    kind: "cast_artifact_encoding",
                    message: "Diagnostic encoding failed".into(),
                })
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    files.insert("diagnostics.cast.json".into(), cast.json().into_bytes());
    files.insert(
        "diagnostics.cast.txt".into(),
        cast.text().as_bytes().to_vec(),
    );
    result.markdown.push_str("\n## DLNA\n\n");
    result.markdown.push_str(cast.text());
    result.zip_base64 = BASE64.encode(build_zip(&result.markdown, &files)?);
    result.files = files
        .into_iter()
        .map(|(name, bytes)| (name, BASE64.encode(bytes)))
        .collect();
    Ok(result)
}

fn normalized_usernames(values: &[String]) -> Vec<String> {
    let mut names: Vec<String> = values
        .iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| value.chars().count() >= 2)
        .collect();
    names.sort_by_key(|value| std::cmp::Reverse(value.chars().count()));
    names.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    names
}

fn redact_value(value: Value, key: &str, names: &Redactor) -> Value {
    if sensitive_key(key) || username_key(key) {
        return Value::String(REDACTED.to_owned());
    }
    match value {
        Value::Object(entries) => Value::Object(
            entries
                .into_iter()
                .map(|(child_key, child)| {
                    let redacted = redact_value(child, &child_key, names);
                    (child_key, redacted)
                })
                .collect(),
        ),
        Value::Array(entries) => Value::Array(
            entries
                .into_iter()
                .map(|entry| redact_value(entry, key, names))
                .collect(),
        ),
        Value::String(text) => Value::String(redact_text(&text, names)),
        other => other,
    }
}

fn sensitive_key(key: &str) -> bool {
    let normalized = key.to_lowercase();
    [
        "cookie",
        "token",
        "secret",
        "password",
        "passwd",
        "authorization",
        "session",
        "sessdata",
        "bili_jct",
        "access_key",
        "access-key",
        "private_key",
        "private-key",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

fn username_key(key: &str) -> bool {
    matches!(
        key.to_lowercase().as_str(),
        "user"
            | "username"
            | "user_name"
            | "user_id"
            | "requester"
            | "requester_name"
            | "session_user"
            | "session_user_name"
            | "session_user_id"
            | "session_users"
            | "local_username"
    )
}

fn redact_text(text: &str, names: &Redactor) -> String {
    names.text(text)
}

/// Fixed credential patterns, compiled once per process.
static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?im)(cookie\s*:\s*)[^\r\n]*",
        r"(?i)(authorization\s*[:=]\s*(?:bearer\s+)?)[^\s,;]+",
        r"(?i)((?:cookie|sessdata|bili_jct|token|secret|password|access[_-]?key)\s*[:=]\s*)[^\s,;]+",
        r"(?i)([?&](?:token|secret|password|access_key|key)=)[^&#\s]+",
    ]
    .iter()
    .map(|raw| Regex::new(raw).expect("fixed redaction pattern"))
    .collect()
});

/// Redaction rules compiled once per artifact. Compiling them for every
/// string dominated a diagnostic export (tens of thousands of strings after
/// a cast session). Replacement order and semantics are unchanged: local
/// names longest first, case-insensitive, then the fixed credential patterns.
pub(crate) struct Redactor {
    names: Vec<Regex>,
}

impl Redactor {
    pub(crate) fn new(values: &[String]) -> Self {
        let names = normalized_usernames(values)
            .iter()
            .filter_map(|name| Regex::new(&format!("(?i){}", regex::escape(name))).ok())
            .collect();
        Self { names }
    }

    fn text(&self, text: &str) -> String {
        let mut sanitized = text.to_owned();
        for pattern in &self.names {
            if pattern.is_match(&sanitized) {
                sanitized = pattern.replace_all(&sanitized, REDACTED).into_owned();
            }
        }
        for pattern in SECRET_PATTERNS.iter() {
            if pattern.is_match(&sanitized) {
                sanitized = pattern
                    .replace_all(&sanitized, format!("${{1}}{REDACTED}"))
                    .into_owned();
            }
        }
        sanitized
    }
}

fn sanitize_exports(values: &[Value], names: &Redactor) -> Value {
    let allowed = [
        "timestamp",
        "surface",
        "runtime",
        "format",
        "source",
        "pageSize",
        "stage",
        "status",
        "httpStatus",
        "contentType",
        "bytes",
        "filenameExtension",
        "elapsedMs",
        "stageTimings",
        "errorCode",
        "errorMessage",
    ];
    let entries = values
        .iter()
        .rev()
        .take(64)
        .rev()
        .filter_map(Value::as_object)
        .map(|source| {
            let mut target = Map::new();
            for key in allowed {
                let mut value = source.get(key).cloned().unwrap_or(Value::Null);
                if key == "stageTimings" {
                    value = Value::Array(
                        value
                            .as_array()
                            .into_iter()
                            .flatten()
                            .take(16)
                            .filter_map(|timing| {
                                let object = timing.as_object()?;
                                Some(json!({
                                    "stage": object.get("stage").and_then(Value::as_str).unwrap_or_default(),
                                    "elapsedMs": object.get("elapsedMs").and_then(Value::as_i64).unwrap_or(0),
                                }))
                            })
                            .collect(),
                    );
                }
                target.insert(key.to_owned(), value);
            }
            redact_value(Value::Object(target), "", names)
        })
        .collect();
    Value::Array(entries)
}

fn sanitize_internet_remote_diagnostics(values: &[Value], names: &Redactor) -> Value {
    let entries = values
        .iter()
        .rev()
        .take(64)
        .rev()
        .filter_map(Value::as_object)
        .map(|source| {
            let text = |key: &str, max_chars: usize| {
                source
                    .get(key)
                    .and_then(Value::as_str)
                    .map(|value| {
                        Value::String(redact_text(value, names).chars().take(max_chars).collect())
                    })
                    .unwrap_or(Value::Null)
            };
            let bounded_integer = |key: &str, maximum: i64| {
                source
                    .get(key)
                    .and_then(Value::as_i64)
                    .filter(|value| (0..=maximum).contains(value))
                    .map(Value::from)
                    .unwrap_or(Value::Null)
            };
            json!({
                "timestamp": text("timestamp", 64),
                "stage": text("stage", 64),
                "status": text("status", 32),
                "httpStatus": bounded_integer("httpStatus", 999),
                "elapsedMs": bounded_integer("elapsedMs", 3_600_000),
                "peerCount": bounded_integer("peerCount", 100),
                "originClass": text("originClass", 16),
                "errorCode": text("errorCode", 64),
                "errorMessage": text("errorMessage", 256),
                "transport": sanitize_internet_transport(source.get("transport")),
            })
        })
        .collect();
    Value::Array(entries)
}

fn sanitize_internet_transport(value: Option<&Value>) -> Value {
    let Some(source) = value.and_then(Value::as_object) else {
        return Value::Null;
    };
    let allowed_stages = [
        "signaling",
        "waiting_offer",
        "offer",
        "transport",
        "auth",
        "authentication",
        "runtime_admission",
        "initial_state",
        "sync",
        "ready",
        "failed",
        "closed",
    ];
    let failure_codes = [
        "signaling_timeout",
        "signaling_unavailable",
        "host_offline",
        "room_expired",
        "transport_timeout",
        "transport_failed",
        "auth_timeout",
        "wrong_password",
        "auth_throttled",
        "runtime_admission_failed",
        "sync_failed",
        "identity_conflict",
        "internet_remote_ice_invalid",
        "internet_remote_ice_expired",
        "connection_reset",
        "candidate_exchange_failed",
        "protocol_error",
    ];
    let enumeration = |source: &Map<String, Value>, key: &str, allowed: &[&str]| {
        Value::String(
            source
                .get(key)
                .and_then(Value::as_str)
                .filter(|value| allowed.contains(value))
                .unwrap_or("unknown")
                .to_owned(),
        )
    };
    let stages = source
        .get("stages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|stage| {
            let stage = stage.as_object()?;
            let name = stage.get("stage")?.as_str()?;
            let elapsed = stage.get("elapsed_ms")?.as_u64()?;
            (allowed_stages.contains(&name) && elapsed <= 3_600_000)
                .then(|| json!({"stage":name,"elapsed_ms":elapsed}))
        })
        .take(13)
        .collect::<Vec<_>>();
    let failure = source
        .get("failure_code")
        .and_then(Value::as_str)
        .filter(|value| failure_codes.contains(value));
    let selected_pair = source
        .get("selected_pair")
        .and_then(Value::as_object)
        .map(|pair| {
            json!({
                "local_type":enumeration(pair,"local_type", &["host","srflx","prflx","relay"]),
                "remote_type":enumeration(pair,"remote_type", &["host","srflx","prflx","relay"]),
                "protocol":enumeration(pair,"protocol", &["udp","tcp"]),
                "relay_protocol":enumeration(pair,"relay_protocol", &["udp","tcp","tls"]),
            })
        })
        .unwrap_or(Value::Null);
    json!({
        "stages":stages, "failure_code":failure, "selected_pair":selected_pair,
        "ice_state":enumeration(source,"ice_state", &["new","checking","connected","completed","disconnected","failed","closed"]),
        "gathering_state":enumeration(source,"gathering_state", &["new","gathering","complete"]),
        "connection_state":enumeration(source,"connection_state", &["new","connecting","connected","disconnected","failed","closed"]),
        "control_state":enumeration(source,"control_state", &["connecting","open","closing","closed"]),
        "bulk_state":enumeration(source,"bulk_state", &["connecting","open","closing","closed"]),
    })
}

fn disk_snapshot(path: &Path, names: &Redactor) -> Value {
    match (fs2::total_space(path), fs2::available_space(path)) {
        (Ok(total), Ok(free)) => json!({
            "path": redact_text(&path.to_string_lossy(), names),
            "total_bytes": total,
            "used_bytes": total.saturating_sub(free),
            "free_bytes": free,
            "free_gib": ((free as f64 / 1_073_741_824.0) * 100.0).round() / 100.0,
        }),
        (total, free) => json!({
            "path": redact_text(&path.to_string_lossy(), names),
            "error": redact_text(&format!("disk usage failed: total={total:?}, free={free:?}"), names),
            "total_bytes": 0,
            "used_bytes": 0,
            "free_bytes": 0,
            "free_gib": 0.0,
        }),
    }
}

fn probe_connectivity(
    targets: &BTreeMap<String, String>,
    timeout_ms: u64,
    names: &Redactor,
) -> Value {
    let handles: Vec<_> = targets
        .iter()
        .map(|(name, url)| {
            let name = name.clone();
            let url = url.clone();
            thread::spawn(move || {
                if url.trim().is_empty() {
                    return (name, json!({"reachable": false, "status": null, "latency_ms": null, "error": "not configured"}));
                }
                let started = std::time::Instant::now();
                let request = JsonHttpRequest {
                    method: "GET".to_owned(),
                    url,
                    headers: vec![HttpHeader {
                        name: "User-Agent".to_owned(),
                        value: "bilikara-diagnostics".to_owned(),
                    }],
                    payload: None,
                    timeout_ms,
                };
                let result = match execute_json_request(&request) {
                    Ok(response) => json!({
                        "reachable": true,
                        "status": response.status_code,
                        "latency_ms": started.elapsed().as_millis(),
                        "error": "",
                    }),
                    Err(error) => json!({
                        "reachable": error.status_code.is_some(),
                        "status": error.status_code,
                        "latency_ms": started.elapsed().as_millis(),
                        "error": error.message,
                    }),
                };
                (name, result)
            })
        })
        .collect();
    let mut results = Map::new();
    for handle in handles {
        if let Ok((name, result)) = handle.join() {
            results.insert(name, redact_value(result, "", names));
        }
    }
    Value::Object(results)
}

fn collect_configs(paths: &[PathBuf], names: &Redactor) -> BTreeMap<String, Value> {
    let mut configs = BTreeMap::new();
    for path in paths {
        if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024) {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("config.json")
            .to_owned();
        let payload = match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map(|value| redact_value(value, "", names))
                .unwrap_or_else(|cause| json!({"error": redact_text(&cause.to_string(), names)})),
            Err(cause) => json!({"error": redact_text(&cause.to_string(), names)}),
        };
        configs.insert(name, payload);
    }
    configs
}

fn collect_logs(log_dir: &Path, names: &Redactor) -> BTreeMap<String, String> {
    let mut candidates = Vec::new();
    collect_log_paths(log_dir, &mut candidates);
    candidates.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let mut logs = BTreeMap::new();
    for (_, path) in candidates.into_iter().take(MAX_LOG_FILES) {
        let Some(text) = read_log_tail(&path, names) else {
            continue;
        };
        let relative = path
            .strip_prefix(log_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace(['\\', '/'], "__");
        logs.insert(relative, text);
    }
    logs
}

fn read_log_tail(path: &Path, names: &Redactor) -> Option<String> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(MAX_LOG_BYTES)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_LOG_BYTES).read_to_end(&mut bytes).ok()?;
    Some(redact_text(&String::from_utf8_lossy(&bytes), names))
}

fn collect_log_paths(root: &Path, output: &mut Vec<(std::time::SystemTime, PathBuf)>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            collect_log_paths(&path, output);
        } else if metadata.is_file() {
            output.push((metadata.modified().unwrap_or(std::time::UNIX_EPOCH), path));
        }
    }
}

struct MarkdownInputs<'a> {
    system: &'a Value,
    tools_and_tasks: &'a Value,
    policy: &'a Value,
    runtime: &'a Value,
    disk: &'a Value,
    connectivity: &'a Value,
    exports: &'a Value,
    internet_remote: &'a Value,
    logs: &'a BTreeMap<String, String>,
}

fn build_markdown(inputs: MarkdownInputs<'_>) -> String {
    let MarkdownInputs {
        system,
        tools_and_tasks,
        policy,
        runtime,
        disk,
        connectivity,
        exports,
        internet_remote,
        logs,
    } = inputs;
    let tools = tools_and_tasks.get("tools").and_then(Value::as_object);
    let tasks = tools_and_tasks
        .get("tasks")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let browser = browser_label(system.get("browser"));
    let mut lines = vec![
        "# bilikara Diagnostic Report".to_owned(),
        String::new(),
        format!("Generated: `{}`", text_field(system, "generated_at")),
        String::new(),
        "## Environment".to_owned(),
        String::new(),
        format!("- App: `{}`", text_field(system, "app_version")),
    ];
    if let (Some(commit), Some(origin)) = (
        system.get("source_commit").and_then(Value::as_str),
        system.get("source_commit_origin").and_then(Value::as_str),
    ) {
        lines.push(format!("- Source commit: `{commit}` (`{origin}`)"));
    }
    if let Some(exit) = system.get("previous_process_exit") {
        lines.push(format!(
            "- Previous process exit: `{}`",
            previous_exit_label(exit)
        ));
    }
    lines.extend([
        format!("- System: `{}`", text_field(system, "system")),
        format!(
            "- Python: `{} {}`",
            text_field(system, "python_implementation"),
            text_field(system, "python_version")
        ),
        format!("- Browser: `{browser}`"),
        format!(
            "- Bundle: `{}`",
            if system
                .get("frozen_bundle")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                "yes"
            } else {
                "no"
            }
        ),
        String::new(),
        "## Tools".to_owned(),
        String::new(),
        "| Tool | Installed | Version | State | Message |".to_owned(),
        "| --- | --- | --- | --- | --- |".to_owned(),
    ]);
    if let Some(tools) = tools {
        for (name, item) in tools {
            lines.push(format!(
                "| {} | {} | {} | {} | {} |",
                markdown_table_cell(name),
                if item
                    .get("installed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    "yes"
                } else {
                    "no"
                },
                markdown_table_cell(&value_label(item.get("version"))),
                markdown_table_cell(&value_label(item.get("state"))),
                markdown_table_cell(&value_label(item.get("message"))),
            ));
        }
    }
    lines.extend([
        String::new(),
        "## Download Policy".to_owned(),
        String::new(),
        json_code_block(policy),
        String::new(),
        "## Disk".to_owned(),
        String::new(),
        format!("- Free: `{} GiB`", value_label(disk.get("free_gib"))),
        format!("- Free bytes: `{}`", value_label(disk.get("free_bytes"))),
        String::new(),
        "## Connectivity".to_owned(),
        String::new(),
        "| Target | Reachable | HTTP | Latency | Error |".to_owned(),
        "| --- | --- | --- | --- | --- |".to_owned(),
    ]);
    if let Some(entries) = connectivity.as_object() {
        for (name, item) in entries {
            lines.push(format!(
                "| {name} | {} | {} | {} ms | {} |",
                if item
                    .get("reachable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    "yes"
                } else {
                    "no"
                },
                value_label(item.get("status")),
                value_label(item.get("latency_ms")),
                value_label(item.get("error")),
            ));
        }
    }
    if let Some(network) = runtime.pointer("/diagnostics/network") {
        lines.extend([
            String::new(),
            "## Host network".to_owned(),
            String::new(),
            json_code_block(network),
        ]);
    }
    lines.extend([
        String::new(),
        "## Recent Tasks".to_owned(),
        String::new(),
        json_code_block(&json!({"cache": tasks, "runtime": runtime})),
        String::new(),
        "## Recent Export Pipeline Diagnostics".to_owned(),
        String::new(),
    ]);
    if let Some(entries) = exports.as_array().filter(|entries| !entries.is_empty()) {
        lines.push("| Timestamp | Surface | Runtime | Format | Status | Stage | HTTP | Bytes | Elapsed | Error |".to_owned());
        lines.push("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |".to_owned());
        for item in entries {
            lines.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} ms | {} |",
                value_label(item.get("timestamp")),
                value_label(item.get("surface")),
                value_label(item.get("runtime")),
                value_label(item.get("format")),
                value_label(item.get("status")),
                value_label(item.get("stage")),
                value_label(item.get("httpStatus")),
                value_label(item.get("bytes")),
                value_label(item.get("elapsedMs")),
                item.get("errorMessage")
                    .or_else(|| item.get("errorCode"))
                    .map_or("-".to_owned(), |value| value_label(Some(value))),
            ));
        }
    } else {
        lines.push("No recent export attempts recorded.".to_owned());
    }
    lines.extend([
        String::new(),
        "## Recent Internet Remote Diagnostics".to_owned(),
        String::new(),
    ]);
    if let Some(entries) = internet_remote
        .as_array()
        .filter(|entries| !entries.is_empty())
    {
        lines.push(
            "| Timestamp | Stage | Status | Origin | HTTP | Elapsed | Peers | Error | Transport |"
                .to_owned(),
        );
        lines.push("| --- | --- | --- | --- | --- | --- | --- | --- | --- |".to_owned());
        for item in entries {
            let error = item
                .get("errorMessage")
                .or_else(|| item.get("errorCode"))
                .map_or("-".to_owned(), |value| value_label(Some(value)));
            let transport = item.get("transport").filter(|value| value.is_object())
                .map(|value| {
                    format!("ICE {}; gathering {}; connection {}; lanes {}/{}; pair {}/{} {}/{}; failure {}",
                        value_label(value.get("ice_state")),
                        value_label(value.get("gathering_state")),
                        value_label(value.get("connection_state")),
                        value_label(value.get("control_state")),
                        value_label(value.get("bulk_state")),
                        value_label(value.pointer("/selected_pair/local_type")),
                        value_label(value.pointer("/selected_pair/remote_type")),
                        value_label(value.pointer("/selected_pair/protocol")),
                        value_label(value.pointer("/selected_pair/relay_protocol")),
                        value_label(value.get("failure_code")),
                    )
                }).unwrap_or_else(|| "-".to_owned());
            lines.push(format!(
                "| {} | {} | {} | {} | {} | {} ms | {} | {} | {} |",
                markdown_table_cell(&value_label(item.get("timestamp"))),
                markdown_table_cell(&value_label(item.get("stage"))),
                markdown_table_cell(&value_label(item.get("status"))),
                markdown_table_cell(&value_label(item.get("originClass"))),
                markdown_table_cell(&value_label(item.get("httpStatus"))),
                markdown_table_cell(&value_label(item.get("elapsedMs"))),
                markdown_table_cell(&value_label(item.get("peerCount"))),
                markdown_table_cell(&error),
                markdown_table_cell(&transport),
            ));
        }
    } else {
        lines.push("No recent Internet Remote attempts recorded.".to_owned());
    }
    if !logs.is_empty() {
        let mut recent = Vec::new();
        for (name, text) in logs {
            recent.push(format!("--- {name} ---"));
            recent.extend(
                text.lines()
                    .rev()
                    .take(MAX_MARKDOWN_LOG_LINES)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .map(str::to_owned),
            );
            if recent.len() >= MAX_MARKDOWN_LOG_LINES {
                break;
            }
        }
        let start = recent.len().saturating_sub(MAX_MARKDOWN_LOG_LINES);
        lines.extend([
            String::new(),
            "## Recent Sanitized Logs".to_owned(),
            String::new(),
            "```text".to_owned(),
        ]);
        lines.extend(recent[start..].iter().cloned());
        lines.push("```".to_owned());
    }
    lines.extend([
        String::new(),
        "> Sensitive credentials and local user names are automatically redacted.".to_owned(),
        String::new(),
    ]);
    lines.join("\n")
}

fn browser_label(browser: Option<&Value>) -> String {
    let Some(browser) = browser else {
        return "unknown".to_owned();
    };
    if let Some(brands) = browser.get("brands").and_then(Value::as_array) {
        let labels: Vec<String> = brands
            .iter()
            .filter_map(|item| {
                let brand = item.get("brand")?.as_str()?;
                Some(format!(
                    "{brand} {}",
                    item.get("version")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                ))
            })
            .collect();
        if !labels.is_empty() {
            return labels.join(", ");
        }
    }
    browser
        .get("user_agent")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned()
}

/// One Environment line, for example
/// `low_memory · importance cached · status 0 · 31 min before this report`.
fn previous_exit_label(exit: &Value) -> String {
    let reason = exit["reason"].as_str().unwrap_or("unknown");
    if exit["available"] != true {
        return format!("unavailable ({reason})");
    }
    if reason == "none" {
        return "none recorded".to_owned();
    }
    let mut parts = vec![reason.to_owned()];
    if let Some(importance) = exit["importance"].as_str() {
        parts.push(format!("importance {importance}"));
    }
    if let Some(status) = exit["status"].as_i64() {
        parts.push(format!("status {status}"));
    }
    if let Some(age) = exit["ended_ms_before_report"].as_u64() {
        parts.push(format!("{} min before this report", age / 60_000));
    }
    parts.join(" · ")
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .map_or(String::new(), |item| value_label(Some(item)))
}

fn value_label(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "-".to_owned(),
        Some(Value::String(text)) if text.is_empty() => "-".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

fn markdown_table_cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], " ")
}

fn json_code_block(value: &Value) -> String {
    format!(
        "```json\n{}\n```",
        serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_owned())
    )
}

/// Adds the typed session end report at /diagnostics/cast_session_ends.
#[cfg(feature = "native-host")]
fn with_session_ends(
    mut runtime: Value,
    report: Option<&crate::app_state::cast::session_ends::Report>,
) -> Value {
    let Some(report) = report else {
        return runtime;
    };
    let Some(fields) = runtime.as_object_mut() else {
        return runtime;
    };
    let diagnostics = fields
        .entry("diagnostics")
        .or_insert_with(|| Value::Object(Default::default()));
    if let Some(diagnostics) = diagnostics.as_object_mut() {
        diagnostics.insert("cast_session_ends".into(), report.value());
    }
    runtime
}

fn json_bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(value).unwrap_or_else(|_| b"{}".to_vec())
}

fn build_zip(
    markdown: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, DiagnosticError> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    writer
        .start_file("diagnostics.md", options)
        .map_err(zip_error)?;
    writer.write_all(markdown.as_bytes()).map_err(io_error)?;
    for (name, payload) in files {
        writer.start_file(name, options).map_err(zip_error)?;
        writer.write_all(payload).map_err(io_error)?;
    }
    writer
        .finish()
        .map(|cursor| cursor.into_inner())
        .map_err(zip_error)
}

fn zip_error(cause: zip::result::ZipError) -> DiagnosticError {
    DiagnosticError {
        kind: "zip_failed",
        message: cause.to_string(),
    }
}

fn io_error(cause: std::io::Error) -> DiagnosticError {
    DiagnosticError {
        kind: "zip_failed",
        message: cause.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_logs_are_bounded_redacted_and_skip_symlinks() {
        let root = std::env::temp_dir().join(format!(
            "diagnostic-tail-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let log = root.join("desktop-startup.log");
        let mut bytes = vec![b'x'; MAX_LOG_BYTES as usize * 2];
        bytes.extend_from_slice(b"\nCookie: private-value\n/Users/Alice/runtime\n");
        fs::write(&log, bytes).unwrap();
        let tail = read_log_tail(&log, &Redactor::new(&["Alice".into()])).unwrap();
        assert!(tail.len() <= MAX_LOG_BYTES as usize + 64);
        assert!(!tail.contains("private-value"));
        assert!(!tail.contains("Alice"));
        assert!(tail.contains(REDACTED));
        #[cfg(unix)]
        {
            let link = root.join("alias.log");
            std::os::unix::fs::symlink(&log, &link).unwrap();
            assert!(read_log_tail(&link, &Redactor::new(&[])).is_none());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn redacts_nested_secrets_and_usernames() {
        let value = json!({
            "access_token": "secret",
            "path": r"C:\Users\Kevin\bilikara",
            "nested": {"authorization": "Bearer secret"},
        });
        let redacted = redact_value(value, "", &Redactor::new(&["Kevin".to_owned()]));
        let text = redacted.to_string();
        assert!(!text.contains("secret"));
        assert!(!text.contains("Kevin"));
        assert!(text.contains(REDACTED));
    }

    /// The per-call implementation this replaced; kept as the reference output.
    fn redact_text_per_call(text: &str, names: &[String]) -> String {
        let mut sanitized = text.to_owned();
        for name in normalized_usernames(names) {
            if let Ok(pattern) = Regex::new(&format!("(?i){}", regex::escape(&name))) {
                sanitized = pattern.replace_all(&sanitized, REDACTED).into_owned();
            }
        }
        for raw in [
            r"(?im)(cookie\s*:\s*)[^\r\n]*",
            r"(?i)(authorization\s*[:=]\s*(?:bearer\s+)?)[^\s,;]+",
            r"(?i)((?:cookie|sessdata|bili_jct|token|secret|password|access[_-]?key)\s*[:=]\s*)[^\s,;]+",
            r"(?i)([?&](?:token|secret|password|access_key|key)=)[^&#\s]+",
        ] {
            sanitized = Regex::new(raw)
                .unwrap()
                .replace_all(&sanitized, format!("${{1}}{REDACTED}"))
                .into_owned();
        }
        sanitized
    }

    #[test]
    fn compiled_redactor_matches_the_per_call_reference() {
        let names = vec![
            "Kevin".to_owned(),
            "kevin".to_owned(),
            " 歌手甲 ".to_owned(),
            "a".to_owned(),
            "Kev".to_owned(),
            "a.b*c".to_owned(),
        ];
        let redactor = Redactor::new(&names);
        for text in [
            "",
            "plain status text",
            r"C:\Users\KEVIN\bilikara and kev and Kevinx",
            "歌手甲 唱了 歌手甲乙",
            "Cookie: SESSDATA=abc; bili_jct=def",
            "authorization=Bearer abc.def, token: xyz; password=p",
            "https://h/x?token=t&key=k&ok=1#f",
            "pattern a.b*c and aXbbc",
            "line1\ncookie : value\nline3",
        ] {
            assert_eq!(
                redactor.text(text),
                redact_text_per_call(text, &names),
                "{text:?}"
            );
        }
    }

    #[test]
    fn session_named_keys_stay_hidden_in_untyped_data() {
        // Only the typed cast report may carry previous_sessions or
        // session_evidence; untyped data (a config, runtime JSON) is not trusted.
        let redactor = Redactor::new(&[]);
        let value = json!({
            "previous_sessions": ["opaque-value"],
            "session_evidence": {"url": "http://192.0.2.1/example", "ip": "192.0.2.1"},
            "session_id": "abc",
            "remote_session_id": "def",
            "session": "ghi",
        });
        let redacted = redact_value(value, "", &redactor);
        for key in [
            "previous_sessions",
            "session_evidence",
            "session_id",
            "remote_session_id",
            "session",
        ] {
            assert_eq!(redacted[key], REDACTED, "{key}");
        }
        let text = redacted.to_string();
        for private in ["opaque-value", "192.0.2.1"] {
            assert!(!text.contains(private), "{private}");
        }
    }

    #[test]
    fn export_sanitizer_caps_records_and_stage_timings() {
        let timing = json!({"stage": "request", "elapsedMs": 1});
        let values = (0..70)
            .map(|_| json!({"format": "csv", "requester": "hidden", "stageTimings": vec![timing.clone(); 20]}))
            .collect::<Vec<_>>();
        let result = sanitize_exports(&values, &Redactor::new(&[]));
        let entries = result.as_array().unwrap();
        assert_eq!(entries.len(), 64);
        assert_eq!(entries[0]["stageTimings"].as_array().unwrap().len(), 16);
        assert!(entries[0].get("requester").is_none());
    }

    #[test]
    fn markdown_tool_table_includes_failure_messages() {
        let system = json!({
            "generated_at": "2026-08-14T00:00:00Z",
            "app_version": "test",
        });
        let tools_and_tasks = json!({
            "tools": {
                "Rust Native / Bilibili": {
                    "installed": true,
                    "version": "ABI 1",
                    "state": "failed",
                    "message": "legacy BBDown prewarm failed",
                }
            },
            "tasks": {},
        });
        let empty = json!({});
        let logs = BTreeMap::new();
        let markdown = build_markdown(MarkdownInputs {
            system: &system,
            tools_and_tasks: &tools_and_tasks,
            policy: &empty,
            runtime: &empty,
            disk: &empty,
            connectivity: &empty,
            exports: &json!([]),
            internet_remote: &json!([]),
            logs: &logs,
        });

        assert!(markdown.contains("| Tool | Installed | Version | State | Message |"));
        assert!(markdown.contains("legacy BBDown prewarm failed"));
    }

    #[test]
    fn environment_reports_the_previous_process_exit_in_one_line() {
        let empty = json!({});
        let logs = BTreeMap::new();
        let render = |exit: Option<Value>| {
            let mut system = json!({"generated_at":"2026-12-13T06:53:44Z","app_version":"0.9.0","system":"Android 17"});
            if let Some(exit) = exit {
                system["previous_process_exit"] = exit;
            }
            build_markdown(MarkdownInputs {
                system: &system,
                tools_and_tasks: &empty,
                policy: &empty,
                runtime: &empty,
                disk: &empty,
                connectivity: &empty,
                exports: &json!([]),
                internet_remote: &json!([]),
                logs: &logs,
            })
        };
        assert!(!render(None).contains("Previous process exit"));
        assert!(
            render(Some(json!({"available":false,"reason":"api_unavailable"})))
                .contains("- Previous process exit: `unavailable (api_unavailable)`")
        );
        assert!(
            render(Some(json!({"available":true,"reason":"none"})))
                .contains("- Previous process exit: `none recorded`")
        );
        assert!(render(Some(json!({"available":true,"reason":"low_memory","reason_code":3,"status":0,
            "importance":"cached","ended_ms_before_report":1_860_000})))
            .contains("- Previous process exit: `low_memory · importance cached · status 0 · 31 min before this report`"));
    }

    #[test]
    fn internet_remote_sanitizer_is_bounded_and_drops_secrets() {
        let values = (0..70)
            .map(|index| {
                json!({
                    "timestamp": "2026-09-03T00:00:00Z",
                    "stage": "room.create",
                    "status": "failed",
                    "httpStatus": 403,
                    "elapsedMs": index,
                    "peerCount": 2,
                    "originClass": "loopback",
                    "errorCode": "network_error",
                    "errorMessage": "token=secret room rejected",
                    "roomId": "must-not-survive",
                    "hostToken": "must-not-survive",
                })
            })
            .collect::<Vec<_>>();

        let result = sanitize_internet_remote_diagnostics(&values, &Redactor::new(&[]));
        let entries = result.as_array().unwrap();
        assert_eq!(entries.len(), 64);
        assert!(entries[0].get("roomId").is_none());
        assert!(entries[0].get("hostToken").is_none());
        assert!(
            !entries[0]["errorMessage"]
                .as_str()
                .unwrap()
                .contains("secret")
        );
        assert!(
            entries[0]["errorMessage"]
                .as_str()
                .unwrap()
                .contains(REDACTED)
        );
    }

    #[test]
    fn internet_transport_sanitizer_keeps_evidence_without_addresses_or_credentials() {
        let transport = json!({
            "stages":[{"stage":"transport","elapsed_ms":42,"sdp":"private-sdp"},
                      {"stage":"ready","elapsed_ms":88}],
            "failure_code":null,
            "ice_state":"connected", "gathering_state":"complete",
            "connection_state":"connected", "control_state":"open", "bulk_state":"open",
            "selected_pair":{"local_type":"relay","remote_type":"relay","protocol":"udp",
                "relay_protocol":"tls","address":"192.0.2.123","username":"private-turn-user"},
            "credential":"private-turn-credential", "password":"private-password", "sdp":"private-sdp",
        });
        let result = sanitize_internet_remote_diagnostics(
            &[json!({"transport":transport})],
            &Redactor::new(&[]),
        );
        let sanitized = &result[0]["transport"];
        assert_eq!(
            sanitized["stages"],
            json!([
                {"stage":"transport","elapsed_ms":42},{"stage":"ready","elapsed_ms":88}
            ])
        );
        assert_eq!(
            sanitized["selected_pair"],
            json!({
                "local_type":"relay","remote_type":"relay","protocol":"udp","relay_protocol":"tls"
            })
        );
        assert_eq!(sanitized["ice_state"], "connected");
        let encoded = result.to_string();
        assert!(!encoded.contains("private-"));
        assert!(!encoded.contains("192.0.2.123"));
        assert!(!encoded.contains("credential"));
    }

    #[test]
    fn internet_transport_sanitizer_caps_timings_and_rejects_non_enumerated_values() {
        let result = sanitize_internet_transport(Some(&json!({
            "stages":vec![json!({"stage":"transport","elapsed_ms":10});50],
            "failure_code":"secret-token", "ice_state":"secret-ip", "control_state":"secret-name",
            "selected_pair":{"local_type":"private-address","remote_type":"relay",
                "protocol":"secret-protocol","relay_protocol":"secret-url"},
        })));
        assert_eq!(result["stages"].as_array().unwrap().len(), 13);
        assert_eq!(result["failure_code"], Value::Null);
        assert_eq!(result["ice_state"], "unknown");
        assert_eq!(result["selected_pair"]["local_type"], "unknown");
        assert!(!result.to_string().contains("secret-"));
        assert!(!result.to_string().contains("private-address"));
        let invalid = sanitize_internet_transport(Some(&json!({"stages":[
            {"stage":"Alice","elapsed_ms":10},
            {"stage":"transport","elapsed_ms":-1},
            {"stage":"transport","elapsed_ms":3_600_001},
        ]})));
        assert_eq!(invalid["stages"], json!([]));
    }
}
