// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared diagnostic renderer with bounded, host-only platform facts and probes.
use super::*;
use crate::diagnostics::{DiagnosticRequest, DiagnosticResult, build_diagnostic_artifact};
mod performance;
mod session;

// The archive has a narrower contract than the Host's live ear-monitor panel.
// Never copy device/track identifiers, names, routes or arbitrary error text.
fn ear_monitor(value: &Value) -> Value {
    let mut safe = json!({"enabled":value["enabled"].as_bool().unwrap_or(false)});
    for key in ["lan_connected_devices", "lan_connections"] {
        safe[key] = json!(value[key].as_u64().unwrap_or(0));
    }
    let timing = &value["timing"];
    let mut timing_summary = json!({});
    for key in [
        "sampled",
        "legacy_receipts",
        "degraded_receipts",
        "rejected",
    ] {
        timing_summary[key] = json!(timing[key].as_u64().unwrap_or(0));
    }
    let last = &timing["last"];
    let mut last_safe = json!({});
    if let Some(source) = last["source"]
        .as_str()
        .filter(|source| matches!(*source, "sampled" | "receipt" | "rejected"))
    {
        last_safe["source"] = json!(source);
    }
    if let Some(reason) = last["reason"].as_str().filter(|reason| {
        matches!(
            *reason,
            "legacy_missing"
                | "invalid"
                | "uncalibrated"
                | "disabled"
                | "sampling_gap"
                | "epoch"
                | "quality"
                | "future"
                | "stale"
        )
    }) {
        last_safe["reason"] = json!(reason);
    }
    for (key, maximum) in [
        ("age_ms", super::ear_monitor::MAX_CALIBRATION_AGE_MS),
        ("rtt_ms", 20.0),
        ("calibration_age_ms", 30_000.0),
        ("sample_span_ms", 5.0),
    ] {
        if let Some(number) = last[key]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0 && *n <= maximum)
        {
            last_safe[key] = json!(number);
        }
    }
    timing_summary["last"] = if last.is_object() {
        last_safe
    } else {
        Value::Null
    };
    safe["timing"] = timing_summary;
    let audio = &value["audio"];
    safe["audio"] = json!({
        "listeners":audio["listeners"].as_u64().unwrap_or(0),
        "active_connections":audio["active_connections"].as_u64().unwrap_or(0),
        "recent":audio["recent"].as_array().into_iter().flatten().take(16).map(|entry| json!({
            "last_seen_ago_s":entry["last_seen_ago_s"].as_f64().filter(|age| age.is_finite() && *age >= 0.0 && *age < 60.0),
            "bytes":entry["bytes"].as_u64().unwrap_or(0)
        })).collect::<Vec<_>>()
    });
    let transcode = &value["transcode"];
    let mut summary =
        json!({"admission_closed":transcode["admission_closed"].as_bool().unwrap_or(false)});
    for key in [
        "queued",
        "running",
        "ready",
        "failed",
        "attempts",
        "completed",
        "cancelled",
    ] {
        summary[key] = json!(transcode[key].as_u64().unwrap_or(0));
    }
    let entries = transcode["recent"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    summary["recent"] = json!(entries.iter().skip(entries.len().saturating_sub(20)).map(|entry| {
        let stage = entry["stage"].as_str().filter(|stage| matches!(*stage,
            "complete" | "cancelled" | "source" | "storage" | "state" | "decode" |
            "encode_or_storage" | "timeout" | "ear_transcode_unavailable" | "source_metadata"));
        let codec = entry["source_codec"].as_str().filter(|codec| matches!(*codec,
            "aac" | "flac" | "ac3" | "eac3" | "mp3" | "opus" | "alac" | "vorbis" |
            "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "pcm_f64le"));
        json!({"stage":stage.unwrap_or("unknown"),"elapsed_ms":entry["elapsed_ms"].as_u64(),
            "source_codec":codec,"source_rate":entry["source_rate"].as_u64().filter(|rate| *rate <= u64::from(u32::MAX))})
    }).collect::<Vec<_>>());
    safe["transcode"] = summary;
    safe
}

fn safe_text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect()
}

fn browser_playback(value: &Value) -> Value {
    let mut safe = json!({});
    for key in [
        "playback_generation",
        "last_applied_control_seq",
        "pending_control_seq",
        "video_time",
        "audio_time",
        "video_rate",
        "audio_rate",
    ] {
        if let Some(number) = value[key]
            .as_f64()
            .filter(|n| (-1.0..=9_007_199_254_740_991.0).contains(n))
        {
            safe[key] = json!(number);
        }
    }
    for key in [
        "state_poll_in_flight",
        "has_valid_state_response",
        "ready_committed",
        "current_pair",
        "should_play",
        "seeking",
        "video_paused",
        "audio_paused",
        "native_api",
        "native_window_api",
        "page_hidden",
        "volume_dialog_open",
        "automatic_disabled",
        "automatic_checked",
    ] {
        if let Some(boolean) = value[key].as_bool() {
            safe[key] = json!(boolean);
        }
    }
    if let Some(phase) = value["phase"].as_str().filter(|phase| {
        matches!(
            *phase,
            "none"
                | "requested"
                | "binding"
                | "ready-paused"
                | "starting"
                | "start-retry-wait"
                | "playing"
                | "paused"
                | "needs-user-gesture"
                | "failed"
                | "retiring"
                | "retired"
        )
    }) {
        safe["phase"] = json!(phase);
    }
    if let Some(platform) = value["chrome_platform"].as_str().filter(|platform| {
        matches!(
            *platform,
            "browser" | "macos" | "windows" | "linux" | "android" | "ios"
        )
    }) {
        safe["chrome_platform"] = json!(platform);
    }
    // Why the page gave the native player up: a fixed code, never a text.
    if let Some(reason) = value["native_fallback"].as_str().filter(|reason| {
        (1..=64).contains(&reason.len())
            && reason
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }) {
        safe["native_fallback"] = json!(reason);
    }
    safe
}

fn volume_controls(value: &Value) -> Vec<Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .take(24)
        .filter_map(|entry| {
            let event = entry["event"].as_str().filter(|event| {
                matches!(
                    *event,
                    "pointerdown" | "change" | "request" | "success" | "failure"
                )
            })?;
            let mut safe = json!({"event":event});
            if let Some(at) = entry["at"]
                .as_u64()
                .filter(|at| *at <= 9_007_199_254_740_991)
            {
                safe["at"] = json!(at);
            }
            for key in [
                "remote",
                "checked",
                "disabled",
                "busy",
                "enabled",
                "scanner_available",
            ] {
                if let Some(boolean) = entry[key].as_bool() {
                    safe[key] = json!(boolean);
                }
            }
            Some(safe)
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn environment(body: &Value, timestamp: f64, installed_version: Option<&str>) -> Value {
    environment_for(
        body,
        timestamp,
        installed_version,
        cfg!(target_os = "android"),
    )
}

/// `android` selects the Android shell's platform facts (a parameter so the
/// gate itself is testable on every build host).
fn environment_for(
    body: &Value,
    timestamp: f64,
    installed_version: Option<&str>,
    android: bool,
) -> Value {
    let date = time::OffsetDateTime::from_unix_timestamp(timestamp as i64)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let platform = &body["native_environment"];
    let mut system = json!({
        "generated_at":format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",date.year(),u8::from(date.month()),date.day(),date.hour(),date.minute(),date.second()),
        "app_version":installed_version.unwrap_or("unknown"), "system":format!("{} {}",std::env::consts::OS,std::env::consts::ARCH),
        "python_implementation":"not applicable (Rust Native)","python_version":"", "frozen_bundle":cfg!(any(target_os="android", target_os="ios")),
        "browser":{"user_agent":safe_text(&body["browser"]["user_agent"]),"platform":safe_text(&body["browser"]["platform"])},
    });
    system["browser"]["playback"] = browser_playback(&body["browser"]["playback"]);
    system["browser"]["volume_controls"] =
        json!(volume_controls(&body["browser"]["volume_controls"]));
    // Client platform facts are informational only, never authorization input.
    if android && platform["sdk"].as_u64().is_some_and(|sdk| sdk > 0) {
        system["system"] = json!(format!(
            "Android {} (API {}) · {} {} · {}",
            safe_text(&platform["release"]),
            platform["sdk"].as_u64().unwrap_or(0),
            safe_text(&platform["manufacturer"]),
            safe_text(&platform["model"]),
            std::env::consts::ARCH
        ));
        system["app_version"] = json!(format!(
            "{} ({})",
            safe_text(&platform["version_name"]),
            platform["version_code"].as_u64().unwrap_or(0)
        ));
        system["browser"]["user_agent"] = json!(format!(
            "{} · {} {}",
            safe_text(&body["browser"]["user_agent"]),
            safe_text(&platform["webview_package"]),
            safe_text(&platform["webview_version"])
        ));
    }
    // Android reports why its previous main process ended (ProcessExitReport.kt).
    if android
        && let Some(exit) = previous_exit(&platform["previous_exit"], platform["sdk"].as_u64())
    {
        system["previous_process_exit"] = exit;
    }
    add_source_commit(&mut system, SOURCE_COMMIT, SOURCE_COMMIT_ORIGIN);
    system
}

/// ApplicationExitInfo.REASON_* names in code order (ProcessExitReport.kt).
const EXIT_REASONS: [&str; 17] = [
    "unknown",
    "exit_self",
    "signaled",
    "low_memory",
    "crash",
    "crash_native",
    "anr",
    "initialization_failure",
    "permission_change",
    "excessive_resource_usage",
    "user_requested",
    "user_stopped",
    "dependency_died",
    "other",
    "freezer",
    "package_state_change",
    "package_updated",
];
/// RunningAppProcessInfo importance names, and "other" for any further value.
const EXIT_IMPORTANCES: [&str; 11] = [
    "foreground",
    "foreground_service",
    "top_sleeping_pre_28",
    "visible",
    "perceptible",
    "service",
    "top_sleeping",
    "cant_save_state",
    "cached",
    "gone",
    "other",
];
/// Why no record is available: an API before 30, or a refused or slow query.
const EXIT_UNAVAILABLE: [&str; 3] = ["api_unavailable", "query_failed", "query_timeout"];

/// The previous main-process exit an Android shell reports, as an exact
/// combination of enumerated names and bounded numbers: the reason must name
/// its reason code, the importance must be a known name, and an Android
/// release before API 30 (no ApplicationExitInfo) is always api_unavailable.
/// Anything else is dropped, so free text never reaches the export.
fn previous_exit(value: &Value, sdk: Option<u64>) -> Option<Value> {
    let sdk = sdk.filter(|sdk| *sdk > 0)?;
    if sdk < 30 {
        return Some(json!({"available":false,"reason":"api_unavailable"}));
    }
    let object = value.as_object()?;
    let available = object.get("available")?.as_bool()?;
    let reason = object.get("reason")?.as_str()?;
    if !available {
        return EXIT_UNAVAILABLE
            .contains(&reason)
            .then(|| json!({"available":false,"reason":reason}));
    }
    if reason == "none" {
        return Some(json!({"available":true,"reason":"none"}));
    }
    let code = object
        .get("reason_code")?
        .as_i64()
        .filter(|code| (0..=1 << 20).contains(code))?;
    let named = usize::try_from(code)
        .ok()
        .and_then(|code| EXIT_REASONS.get(code))
        .copied()
        .unwrap_or("unrecognized");
    if reason != named {
        return None;
    }
    let mut exit = json!({"available":true,"reason":reason,"reason_code":code});
    if let Some(importance) = object
        .get("importance")
        .and_then(Value::as_str)
        .filter(|importance| EXIT_IMPORTANCES.contains(importance))
    {
        exit["importance"] = json!(importance);
    }
    if let Some(status) = object
        .get("status")
        .and_then(Value::as_i64)
        .filter(|n| n.unsigned_abs() <= 1 << 20)
    {
        exit["status"] = json!(status);
    }
    if let Some(age) = object.get("ended_ms_before_report").and_then(Value::as_u64) {
        exit["ended_ms_before_report"] = json!(age);
    }
    Some(exit)
}

fn add_source_commit(system: &mut Value, commit: Option<&str>, origin: Option<&str>) {
    if let (Some(commit), Some(short), Some(origin)) = (commit, short_source_commit(commit), origin)
    {
        let version = system["app_version"].as_str().unwrap_or_default();
        system["app_version"] = json!(format!("{version} · {short}"));
        system["source_commit"] = json!(commit);
        system["source_commit_origin"] = json!(origin);
    }
}

fn home_username(path: &Path, names: &mut Vec<String>) {
    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
        names.push(name.to_owned());
    }
}

fn local_account_names() -> Vec<String> {
    let mut names = Vec::new();
    for key in ["USERNAME", "USER", "LOGNAME"] {
        if let Ok(name) = std::env::var(key) {
            names.push(name);
        }
    }
    if let Some(home) = std::env::home_dir() {
        home_username(&home, &mut names);
    }
    system_account_names(&mut names);
    names
}

#[cfg(unix)]
fn system_account_names(names: &mut Vec<String>) {
    use std::ffi::CStr;
    // Reentrant account lookup also works when login environment variables
    // are absent or HOME points at an isolated application directory.
    let mut buffer = vec![0u8; 16384];
    loop {
        let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
        let mut result = std::ptr::null_mut();
        // SAFETY: all output pointers refer to writable storage for this call.
        let status = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                entry.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::ERANGE && buffer.len() < 1024 * 1024 {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if status == 0 && !result.is_null() {
            // SAFETY: successful getpwuid_r initialized entry and its strings
            // point into buffer, which stays alive while they are copied.
            let entry = unsafe { entry.assume_init() };
            if !entry.pw_name.is_null() {
                names.push(
                    unsafe { CStr::from_ptr(entry.pw_name) }
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            if !entry.pw_dir.is_null() {
                let home = unsafe { CStr::from_ptr(entry.pw_dir) }.to_string_lossy();
                home_username(Path::new(home.as_ref()), names);
            }
        }
        break;
    }
}

#[cfg(windows)]
fn system_account_names(names: &mut Vec<String>) {
    let mut buffer = vec![0u16; 257];
    let mut size = buffer.len() as u32;
    // SAFETY: buffer contains size writable UTF-16 elements.
    if unsafe {
        windows_sys::Win32::System::WindowsProgramming::GetUserNameW(buffer.as_mut_ptr(), &mut size)
    } != 0
    {
        names.push(String::from_utf16_lossy(
            &buffer[..size.saturating_sub(1) as usize],
        ));
    }
}

#[cfg(not(any(unix, windows)))]
fn system_account_names(_names: &mut Vec<String>) {}

pub(crate) fn assemble(
    request: &DiagnosticRequest,
    cast: Option<&crate::dlna::diagnostics::Report>,
) -> Result<DiagnosticResult, crate::diagnostics::DiagnosticError> {
    match cast {
        Some(report) => crate::diagnostics::build_diagnostic_artifact_with_cast(request, report),
        None => build_diagnostic_artifact(request),
    }
}

pub(super) fn capture(
    context: &HostContext,
    identity: &Identity,
    body: &Value,
) -> Result<(DiagnosticRequest, Option<crate::dlna::diagnostics::Report>), ApiError> {
    let collect_started = std::time::Instant::now();
    let aria2_available = context.desktop && context.aria2().is_some();
    // The saved session end summaries load right after startup; wait (bounded)
    // for that here, outside the AppState lock, not inside the capture below.
    if let Some(waiter) = with_app(|app| Ok(app.cast_session_ends_waiter()))? {
        waiter.wait();
    }
    let (mut snapshot, native, diagnostics, cache_policy, installed_version, session_ends) =
        with_app(|app| {
            app.native_authorize(identity, true)?;
            let mut diagnostics = app.native_diagnostic_snapshot();
            diagnostics.events["network"] = app.native().network.diagnostics();
            diagnostics.events["network"]["listener_reopened"] =
                json!(context.network.listener.reopened());
            diagnostics.events["network"]["lifecycle"] = context.network.lifecycle.report();
            #[cfg(any(target_os = "ios", test))]
            {
                diagnostics.events["network"]["background_playback"] =
                    context.network.background.report();
                diagnostics.events["network"]["continued_cast"] =
                    context.network.continued.report();
            }
            diagnostics.events["network"]["discovery_outcome"] =
                json!(app.native().cast.discovery_outcome);
            // What tests found out: this receiver, and this machine's speed.
            diagnostics.events["cast_abilities"] = app.native().cast.abilities();
            let snapshot = app.native_core_snapshot()?;
            let native = session::snapshot(
                app.native(),
                snapshot
                    .current_item
                    .as_ref()
                    .filter(|item| !item.media_source.is_local()),
            );
            Ok((
                snapshot,
                native,
                diagnostics,
                app.native()
                    .cache_policy
                    .snapshot_with(context.desktop && context.bbdown.is_some(), aria2_available),
                app.native().installed_app_version(),
                app.cast_session_ends_report(),
            ))
        })?;
    // Sort, serialize and format captured facts after releasing both locks.
    // The archive includes one cast report and references, not inline copies.
    let (mut events, cast_report) = diagnostics.render(false);
    if let Some(fields) = events.as_object_mut() {
        fields.remove("cast_session_ends");
    }
    exported_cast_references(&mut events, cast_report.as_ref());
    events["pool_contributor_configured"] =
        json!(contributor_key::configured(&context.directory).unwrap_or(false));
    events["ear_monitor"] = ear_monitor(&events["ear_monitor"]);
    // Never include the login checkpoint, access URLs, tokens, or raw HTTP headers.
    if snapshot
        .current_item
        .as_ref()
        .is_some_and(|i| i.media_source.is_local())
    {
        snapshot.playback_program = None;
        snapshot.automatic_volume.context = None;
    }
    let items = snapshot
        .current_item
        .iter()
        .chain(snapshot.playlist.iter())
        .map(|item| {
            if item.media_source.is_local() {
                let reason = (item.cache_status == "failed")
                    .then(|| crate::app_state::local_source::failure_code(&item.cache_message));
                return json!({"cache_status":item.cache_status,"reason":reason});
            }
            json!({"item_id":item.id,"bvid":item.bvid,"cache_status":item.cache_status,
            "cache_message":item.cache_message,"cache_progress":item.cache_progress,
            "artifact_set_id":item.artifact_set_id})
        })
        .collect::<Vec<_>>();
    let system = environment(body, now(), installed_version.as_deref());
    let mut local_usernames = snapshot.session_users;
    local_usernames.extend(local_account_names());
    // Copy diagnostics renders runtime facts in Markdown too; browser facts in
    // system.json alone would be absent from the clipboard report.
    let mut frontend = json!({
        "playback":system["browser"]["playback"],
        "volume_controls":system["browser"]["volume_controls"],
        "recent_errors":session::recent_errors(&body["browser"]["recent_errors"]),
    });
    if let Some(record) = performance::sanitize(&body["browser"]["playback_performance"]) {
        frontend["playback_performance"] = record;
    }
    let request = DiagnosticRequest {
        app_home: context.directory.clone(),
        log_dir: context.directory.join("logs"),
        additional_logs: if context.desktop {
            std::env::var_os("BILIKARA_DESKTOP_STARTUP_LOG")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .into_iter()
                .collect()
        } else {
            Vec::new()
        },
        config_files: [
            "native-preferences.json",
            "gatcha_uids.json",
            "native-library-defaults.json",
        ]
        .iter()
        .map(|name| context.directory.join(name))
        .collect(),
        system,
        tools_and_tasks: json!({"tools":{"rust_native":{"installed":true,"version":env!("CARGO_PKG_VERSION"),"state":"ready","message":"In-process media downloader and normalizer"},"bbdown":{"installed":context.bbdown.is_some(),"enabled":cache_policy["download_source"] == "bbdown"},"aria2c":{"installed":aria2_available,"enabled":cache_policy["download_source"] == "downkyi"},"yt-dlp":{"installed":false,"enabled":false,"state":"disabled"}}}),
        cache_policy,
        runtime_state: json!({"revision":snapshot.revision,"playback_generation":snapshot.playback_generation,
            "playback_mode":snapshot.playback_mode,"playback_program":snapshot.playback_program,
            "player_settings":snapshot.player_settings,"automatic_volume":snapshot.automatic_volume,
            "audio_supplements":snapshot.audio_supplements.iter().take(32).map(|(id,s)|json!({
                "item_id":id,"page":s.page,"cache_attempt_token":s.cache_attempt_token,
                "status":s.status,"progress":s.progress,"message":safe_text(&json!(s.message))
            })).collect::<Vec<_>>(),
            "cast":native["cast"],"cast_connection":native["cast_connection"],"media_output":native["media_output"],
            "ktv_assistance":native["ktv_assistance"],"frontend":frontend,"items":items,"diagnostics":events,
            "diagnostics_package":{"collect_ms":collect_started.elapsed().as_millis() as u64,
                "previous_package_ms":Some(LAST_PACKAGE_MS.load(std::sync::atomic::Ordering::Relaxed)).filter(|ms| *ms > 0)}}),
        export_diagnostics: body["export_diagnostics"]
            .as_array()
            .map(|v| v.iter().take(64).cloned().collect())
            .unwrap_or_default(),
        internet_remote_diagnostics: body["internet_remote_diagnostics"]
            .as_array()
            .map(|v| v.iter().take(64).cloned().collect())
            .unwrap_or_default(),
        local_usernames,
        connectivity_override: None,
        connectivity_targets: [
            (
                "bilibili".into(),
                "https://api.bilibili.com/x/web-interface/nav".into(),
            ),
            (
                "github".into(),
                "https://api.github.com/repos/VZRXS/bilikara/releases/latest".into(),
            ),
            (
                "r2_mirror".into(),
                "https://api.kevinx96.icu/bilikara/releases/latest.json".into(),
            ),
        ]
        .into(),
        connectivity_timeout_ms: 5000,
        cast_session_ends: session_ends,
    };
    Ok((request, cast_report))
}

/// Total duration of the previous archive (collection, redaction, ZIP).
/// The current archive cannot contain its own final duration.
static LAST_PACKAGE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The archive file holding the typed cast report.
const CAST_REPORT_FILE: &str = "diagnostics.cast.json";

/// `cast_report` is the full cast report and `cast` its device/output part. When the
/// archive carries the same report as diagnostics.cast.json, keep only a
/// reference so runtime-state does not repeat (and re-redact) the trace. A
/// reference is `<file>#<JSON Pointer>` (RFC 6901) into that file.
fn exported_cast_references(events: &mut Value, report: Option<&crate::dlna::diagnostics::Report>) {
    let Some(report) = report else { return };
    let reference = |pointer: &str| json!({"exported_as":format!("{CAST_REPORT_FILE}#{pointer}")});
    events["cast_report"] = reference("/diagnostics");
    events["cast"] = reference("/diagnostics/cast");
    let self_test = &report.diagnostics()["cast_self_test"];
    if !self_test.is_null() && events["cast_self_test"] == *self_test {
        events["cast_self_test"] = reference("/diagnostics/cast_self_test");
    }
}

fn artifact(
    context: &HostContext,
    identity: &Identity,
    body: &Value,
) -> Result<DiagnosticResult, ApiError> {
    let started = std::time::Instant::now();
    let (request, cast_report) = capture(context, identity, body)?;
    eprintln!("[diagnostics] stage=package status=start");
    let result = assemble(&request, cast_report.as_ref());
    let elapsed = started.elapsed().as_millis() as u64;
    LAST_PACKAGE_MS.store(elapsed, std::sync::atomic::Ordering::Relaxed);
    eprintln!(
        "[diagnostics] stage=package status={} elapsed_ms={elapsed}",
        if result.is_ok() { "complete" } else { "failed" },
    );
    result.map_err(|_| ApiError::new(503, "diagnostics", "无法生成原生诊断信息"))
}

pub(super) fn package(
    context: &HostContext,
    identity: &Identity,
    body: &Value,
) -> Result<Response, ApiError> {
    let result = artifact(context, identity, body)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(result.zip_base64)
        .map_err(|_| ApiError::new(503, "diagnostics", "无法生成原生诊断包"))?;
    Ok(attachment(
        bytes,
        "zip",
        "application/zip",
        &chrono::Local::now().format("%Y%m%d-%H%M%S").to_string(),
    ))
}

fn attachment(bytes: Vec<u8>, extension: &str, mime: &'static str, stamp: &str) -> Response {
    let length = bytes.len();
    let mut response = Body::from(bytes).into_response();
    let headers = response.headers_mut();
    headers.insert("content-type", mime.parse().unwrap());
    headers.insert("content-length", length.to_string().parse().unwrap());
    headers.insert("cache-control", "no-store".parse().unwrap());
    headers.insert(
        "content-disposition",
        format!("attachment; filename=\"bilikara-diagnostics-{stamp}.{extension}\"")
            .parse()
            .unwrap(),
    );
    response
}

pub(super) fn markdown(
    context: &HostContext,
    identity: &Identity,
    body: &Value,
) -> Result<Value, ApiError> {
    Ok(json!({"markdown":markdown_text(&artifact(context, identity, body)?)?}))
}

fn markdown_text(result: &DiagnosticResult) -> Result<String, ApiError> {
    let runtime = result
        .files
        .get("runtime-state.json")
        .and_then(|value| base64::engine::general_purpose::STANDARD.decode(value).ok())
        .and_then(|value| String::from_utf8(value).ok())
        .ok_or_else(|| ApiError::new(503, "diagnostics", "缺少已脱敏的原生状态"))?;
    Ok(format!(
        "# bilikara · rust-native\n\n{}\n\n## Native runtime (sanitized)\n\n```json\n{}\n```\n",
        result.markdown, runtime
    ))
}

const PREPARED_TTL: Duration = Duration::from_secs(120);

pub(super) struct Prepared {
    token: String,
    expires: std::time::Instant,
    stamp: String,
    markdown: String,
    zip: Vec<u8>,
}

impl Prepared {
    fn new(result: DiagnosticResult) -> Result<Self, ApiError> {
        Ok(Self {
            token: token()?,
            expires: std::time::Instant::now() + PREPARED_TTL,
            stamp: chrono::Local::now().format("%Y%m%d-%H%M%S").to_string(),
            markdown: markdown_text(&result)?,
            zip: base64::engine::general_purpose::STANDARD
                .decode(result.zip_base64)
                .map_err(|_| ApiError::new(503, "diagnostics", "无法生成原生诊断包"))?,
        })
    }
}

pub(super) fn prepare(
    context: &Arc<HostContext>,
    identity: &Identity,
    body: &Value,
) -> Result<Response, ApiError> {
    let report = Prepared::new(artifact(context, identity, body)?)?;
    let data = json!({"token":report.token,"markdown_bytes":report.markdown.len(),"zip_bytes":report.zip.len()});
    *context
        .prepared_diagnostic
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(report);
    let owner = Arc::downgrade(context);
    tokio::spawn(async move {
        tokio::time::sleep(PREPARED_TTL).await;
        if let Some(context) = owner.upgrade() {
            let mut slot = context
                .prepared_diagnostic
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            slot.take_if(|report| report.expires <= std::time::Instant::now());
        }
    });
    Ok(json_response(200, json!({"ok":true,"data":data})))
}

pub(super) fn prepared(
    context: &HostContext,
    identity: &Identity,
    token: &str,
    query: &str,
) -> Result<Response, ApiError> {
    with_app(|app| app.native_authorize(identity, true))?;
    let mut slot = context
        .prepared_diagnostic
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    take_prepared(&mut slot, token, query, std::time::Instant::now())
}

fn take_prepared(
    slot: &mut Option<Prepared>,
    token: &str,
    query: &str,
    now: std::time::Instant,
) -> Result<Response, ApiError> {
    let text = match query {
        "format=txt" => true,
        "format=zip" => false,
        _ => return Err(ApiError::invalid("无效的诊断格式")),
    };
    slot.take_if(|report| report.expires <= now);
    let report = slot
        .take_if(|report| report.token == token)
        .ok_or_else(|| ApiError::new(404, "diagnostics_missing", "请重新生成诊断信息"))?;
    Ok(if text {
        attachment(
            report.markdown.into_bytes(),
            "txt",
            "text/plain; charset=utf-8",
            &report.stamp,
        )
    } else {
        attachment(report.zip, "zip", "application/zip", &report.stamp)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_references_the_exported_cast_report_instead_of_copying_it() {
        use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
        use base64::engine::general_purpose::STANDARD as BASE64;
        use std::fs;
        let mut untouched =
            json!({"cast_report": {"x": 1}, "cast": {"y": 2}, "cast_self_test": null});
        exported_cast_references(&mut untouched, None);
        assert_eq!(
            untouched,
            json!({"cast_report": {"x": 1}, "cast": {"y": 2}, "cast_self_test": null})
        );

        let report = SessionTrace::new(Platform::Windows, TargetKind::Generic, "0.9.0", "11")
            .unwrap()
            .report();
        let mut events = json!({
            "cast_report": report.diagnostics().clone(),
            "cast": report.diagnostics()["cast"].clone(),
            "cast_self_test": {"other": "trace"},
        });
        exported_cast_references(&mut events, Some(&report));
        assert_eq!(
            events["cast_report"],
            json!({"exported_as": "diagnostics.cast.json#/diagnostics"})
        );
        assert_eq!(
            events["cast"],
            json!({"exported_as": "diagnostics.cast.json#/diagnostics/cast"})
        );
        // A different self-test trace is not represented by the exported report.
        assert_eq!(events["cast_self_test"], json!({"other": "trace"}));

        // In an assembled archive each reference is a JSON Pointer that resolves
        // in diagnostics.cast.json. The typed report keeps its session history,
        // while the same key in untyped runtime data stays redacted.
        events["untyped"] = json!({"previous_sessions": ["opaque-value"]});
        let root = std::env::temp_dir().join(format!("cast-reference-{}", token().unwrap()));
        fs::create_dir_all(&root).unwrap();
        let request: DiagnosticRequest = serde_json::from_value(json!({
            "app_home":root,"log_dir":root.join("logs"),"system":{},"tools_and_tasks":{},"cache_policy":{},
            "runtime_state":{"diagnostics":events},"connectivity_override":{}
        }))
        .unwrap();
        let artifact = assemble(&request, Some(&report)).unwrap();
        let file = |name: &str| -> Value {
            serde_json::from_slice(&BASE64.decode(&artifact.files[name]).unwrap()).unwrap()
        };
        let runtime = file("runtime-state.json");
        let cast = file("diagnostics.cast.json");
        for (field, expected) in [
            ("cast_report", report.diagnostics()),
            ("cast", &report.diagnostics()["cast"]),
        ] {
            let reference = runtime["diagnostics"][field]["exported_as"]
                .as_str()
                .unwrap();
            let (name, pointer) = reference.split_once('#').unwrap();
            assert_eq!(name, "diagnostics.cast.json");
            assert!(pointer.starts_with('/'), "{reference}");
            assert_eq!(cast.pointer(pointer), Some(expected), "{reference}");
        }
        assert!(
            cast.pointer("/diagnostics/cast/previous_sessions")
                .is_some_and(Value::is_array)
        );
        assert!(
            cast.pointer("/diagnostics/cast/session_evidence")
                .is_some_and(Value::is_object)
        );
        assert_eq!(
            runtime["diagnostics"]["untyped"]["previous_sessions"],
            "[REDACTED]"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn prepared_diagnostics_match_redacted_artifact_and_expire_after_one_read() {
        use std::io::Read;
        let mut session = crate::app_state::native_session::NativeSession::default();
        session.cast.room = Some(purek::Room::from_input("http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678&name=PrivateRoom").unwrap());
        session.cast.phase = cast_session::Phase::Connecting;
        session.cast.control_busy = true;
        session.cast.error_code = Some("cast_purek_authorization_rejected".into());
        session.cast.selected = Some("PrivateDevice".into());
        let mut runtime = super::session::snapshot(&session, None);
        assert_eq!(runtime["cast"]["phase"], "connecting");
        assert_eq!(
            runtime["cast"]["error_code"],
            "cast_purek_authorization_rejected"
        );
        assert_eq!(runtime["cast"]["busy"]["control_busy"], true);
        assert!(runtime["cast"]["waiting_network"].is_null());
        assert!(runtime["cast"]["auto_reconnect"].is_null());
        assert_eq!(
            runtime["cast_connection"],
            json!({"room_present":true,"room_kind":"home","connected":false,"busy":true,
            "error_code":"purek_authorization","error_stage":"authorization"})
        );
        assert_eq!(
            runtime["media_output"]["failure"],
            json!({"code":"purek_authorization","stage":"authorization"})
        );
        session.local_output.controller.owns_playback = true;
        session.cast.error_code = Some("192.168.1.8".into());
        let local = super::session::snapshot(&session, None);
        assert_eq!(local["media_output"]["target"], "native");
        assert_eq!(local["cast"]["busy"]["local_output_owns_playback"], true);
        assert!(local["cast"]["error_code"].is_null());
        assert!(
            local["ktv_assistance"]
                .as_object()
                .unwrap()
                .contains_key("remaining_seconds")
        );
        let mut errors = vec![
            json!({"key":"cast.receiverError.busy","code":"cast_busy","text":"PrivateRoom"});
            21
        ];
        errors[0] = json!({"key":"ktv.error.busy"});
        errors[19] = json!({"key":"PrivateRoom","code":"cast_busy"});
        errors[20] = json!({"key":"ktv.error.failed","code":"192.168.1.8"});
        let recent = super::session::recent_errors(&json!(errors));
        assert_eq!(recent.len(), 19);
        assert_eq!(
            recent[0],
            json!({"key":"cast.receiverError.busy","code":"cast_busy"})
        );
        assert_eq!(recent[18], json!({"key":"ktv.error.failed","code":null}));
        runtime["frontend"] = json!({"recent_errors":recent});
        runtime["requester_name"] = json!("PrivateSinger");
        let request: DiagnosticRequest = serde_json::from_value(json!({
            "app_home":std::env::temp_dir(),"log_dir":std::env::temp_dir().join("missing-diagnostics-fixture"),
            "system":{},"tools_and_tasks":{},"cache_policy":{},"connectivity_override":{},
            "local_usernames":["PrivateSinger"],"runtime_state":runtime,
            "export_diagnostics":[{"path":"/private/export-test","ip":"192.0.2.197"}]
        })).unwrap();
        let artifact = assemble(&request, None).unwrap();
        let expected_txt = markdown_text(&artifact).unwrap();
        assert!(expected_txt.contains("Native runtime (sanitized)"));
        let expected_zip = base64::engine::general_purpose::STANDARD
            .decode(&artifact.zip_base64)
            .unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&expected_zip)).unwrap();
        for index in 0..archive.len() {
            let mut source = archive.by_index(index).unwrap();
            let mut content = String::new();
            source.read_to_string(&mut content).unwrap();
            if source.name() == "diagnostics.md" {
                assert!(expected_txt.contains(&content));
            }
            if source.name() == "runtime-state.json" || source.name() == "diagnostics.md" {
                for evidence in [
                    "cast_busy",
                    "cast_purek_authorization_rejected",
                    "room_present",
                ] {
                    assert!(content.contains(evidence) && expected_txt.contains(evidence));
                }
            }
            for private in [
                "PrivateSinger",
                "PrivateRoom",
                "PrivateDevice",
                "192.168.1.8",
                "1234abcd-5678",
                "conn.dolphinstar.cn",
                "/private/export-test",
                "192.0.2.197",
            ] {
                assert!(!content.contains(private) && !expected_txt.contains(private));
            }
        }
        for (format, mime, bytes) in [
            ("txt", "text/plain; charset=utf-8", expected_txt.as_bytes()),
            ("zip", "application/zip", expected_zip.as_slice()),
        ] {
            let report = Prepared::new(artifact.clone()).unwrap();
            let token = report.token.clone();
            let filename = format!(
                "attachment; filename=\"bilikara-diagnostics-{}.{format}\"",
                report.stamp
            );
            let now = std::time::Instant::now();
            let query = format!("format={format}");
            let mut slot = Some(report);
            assert_eq!(
                take_prepared(&mut slot, "wrong", &query, now)
                    .unwrap_err()
                    .status,
                404
            );
            assert!(take_prepared(&mut slot, &token, "format=pdf", now).is_err());
            let response = take_prepared(&mut slot, &token, &query, now).unwrap();
            assert_eq!(response.headers()["content-type"], mime);
            assert_eq!(response.headers()["content-disposition"], filename);
            assert_eq!(
                to_bytes(response.into_body(), bytes.len())
                    .await
                    .unwrap()
                    .as_ref(),
                bytes
            );
            assert_eq!(
                take_prepared(&mut slot, &token, &query, now)
                    .unwrap_err()
                    .status,
                404
            );
        }
        let report = Prepared::new(artifact).unwrap();
        let (token, expired) = (report.token.clone(), report.expires);
        let mut slot = Some(report);
        assert_eq!(
            take_prepared(&mut slot, &token, "format=txt", expired)
                .unwrap_err()
                .status,
            404
        );
        assert!(slot.is_none());
    }

    #[test]
    fn ear_monitor_timing_age_is_bounded_by_the_same_calibration_budget() {
        for (age, accepted) in [
            (5000.0, true),
            (30_000.0, true),
            (30_000.1, false),
            (-1.0, false),
        ] {
            let safe = ear_monitor(&json!({"timing":{"last":{"source":"sampled","age_ms":age}}}));
            assert_eq!(safe["timing"]["last"].get("age_ms").is_some(), accepted);
        }
    }

    #[test]
    fn ear_monitor_archive_keeps_bounded_facts_without_private_identifiers() {
        use base64::engine::general_purpose::STANDARD as BASE64;
        use std::fs;
        use std::io::Read;
        let private = [
            "PRIVATE-BEARER-TOKEN",
            "C:\\PRIVATE-PATH\\audio.m4a",
            "PRIVATE-DEVICE-CREDENTIAL",
            "PRIVATE-SONG-TITLE",
            "PRIVATE-DEVICE-NAME",
        ];
        let mut recent = (0..24).map(|elapsed| json!({
            "stage":"complete","elapsed_ms":elapsed,"source_codec":"flac","source_rate":96000,
            "path":private[1],"title":private[3]
        })).collect::<Vec<_>>();
        recent[23]["stage"] = json!(private[1]);
        recent[23]["source_codec"] = json!(private[3]);
        let raw = json!({"enabled":true,"lan_connected_devices":2,"lan_connections":3,
            "token":private[0],"credential":private[2],
            "timing":{"sampled":1,"legacy_receipts":2,"degraded_receipts":4,"rejected":3,"clock_epoch":private[0],
                "last":{"source":"sampled","reason":private[3],"age_ms":5000.0,"rtt_ms":2.0,
                    "calibration_age_ms":500.0,"sample_span_ms":1.0,"clock_epoch":private[2],"device_name":private[4],"path":private[1]}},
            "audio":{"listeners":1,"active_connections":2,"recent":(0..18).map(|_| json!({
                "last_seen_ago_s":1.0,"bytes":123,"device_name":private[4],"track_id":private[3],"digest":private[2]
            })).collect::<Vec<_>>()},
            "transcode":{"queued":1,"running":1,"ready":2,"failed":3,"attempts":7,"completed":2,
                "cancelled":1,"admission_closed":true,"recent":recent,"source":private[1]}});
        let safe = ear_monitor(&raw);
        let root = std::env::temp_dir().join(format!("ear-diagnostics-{}", token().unwrap()));
        fs::create_dir_all(&root).unwrap();
        let request: DiagnosticRequest = serde_json::from_value(json!({
            "app_home":root,"log_dir":root.join("logs"),"system":{},"tools_and_tasks":{},"cache_policy":{},
            "runtime_state":{"diagnostics":{"ear_monitor":safe}},"connectivity_override":{}
        })).unwrap();
        let artifact = assemble(&request, None).unwrap();
        let bytes = BASE64
            .decode(&artifact.files["runtime-state.json"])
            .unwrap();
        let runtime: Value = serde_json::from_slice(&bytes).unwrap();
        let ear = &runtime["diagnostics"]["ear_monitor"];
        assert_eq!(ear["enabled"], true);
        assert_eq!(ear["lan_connections"], 3);
        assert_eq!(ear["timing"]["sampled"], 1);
        assert_eq!(ear["timing"]["legacy_receipts"], 2);
        assert_eq!(ear["timing"]["degraded_receipts"], 4);
        assert_eq!(ear["timing"]["rejected"], 3);
        assert_eq!(ear["timing"]["last"]["source"], "sampled");
        assert_eq!(ear["timing"]["last"]["rtt_ms"], 2.0);
        assert_eq!(ear["timing"]["last"]["age_ms"], 5000.0);
        assert!(ear["timing"]["last"].get("clock_epoch").is_none());
        assert!(ear["timing"]["last"].get("reason").is_none());
        assert_eq!(ear["audio"]["listeners"], 1);
        assert_eq!(ear["audio"]["active_connections"], 2);
        assert_eq!(ear["audio"]["recent"].as_array().unwrap().len(), 16);
        assert_eq!(ear["audio"]["recent"][0]["bytes"], 123);
        let transcode = &ear["transcode"];
        assert_eq!(transcode["attempts"], 7);
        assert_eq!(transcode["admission_closed"], true);
        assert_eq!(transcode["recent"].as_array().unwrap().len(), 20);
        assert_eq!(transcode["recent"][0]["elapsed_ms"], 4);
        assert_eq!(transcode["recent"][18]["source_codec"], "flac");
        assert_eq!(transcode["recent"][18]["source_rate"], 96000);
        assert_eq!(transcode["recent"][19]["stage"], "unknown");
        assert!(transcode["recent"][19]["source_codec"].is_null());
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(
            BASE64.decode(artifact.zip_base64).unwrap(),
        ))
        .unwrap();
        assert_eq!(zip.len(), artifact.files.len() + 1); // diagnostics.md is also archived
        for index in 0..zip.len() {
            let mut file = zip.by_index(index).unwrap();
            let mut content = String::new();
            file.read_to_string(&mut content).unwrap();
            // Match the marker even if a JSON writer escapes path separators.
            assert!(
                !content.contains("PRIVATE-"),
                "private value in {}",
                file.name()
            );
            assert!(!artifact.markdown.contains("PRIVATE-"));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ear_monitor_diagnostics_use_live_lan_counts_and_persisted_permission() {
        let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
        let remote = Identity {
            token: app
                .native_join_remote("", "PRIVATE-DEVICE-CREDENTIAL".into())
                .unwrap(),
            loopback: false,
            client: "PRIVATE-DEVICE-NAME".into(),
        };
        let key = app.native_open_lan_connection(&remote).unwrap().unwrap();
        app.native_open_lan_connection(&remote).unwrap();
        assert!(app.native_open_lan_connection(&host).unwrap().is_none());
        let safe = ear_monitor(&app.native_diagnostics()["ear_monitor"]);
        assert_eq!(safe["enabled"], true);
        assert_eq!(safe["lan_connected_devices"], 1);
        assert_eq!(safe["lan_connections"], 2);
        assert_eq!(safe["transcode"]["attempts"], 0);
        assert!(!safe.to_string().contains("PRIVATE-"));
        assert!(
            app.native_snapshot(true)
                .unwrap()
                .get("ear_monitor")
                .is_some()
        );
        let remote_snapshot = app.native_snapshot(false).unwrap();
        assert!(remote_snapshot.get("ear_monitor").is_none());
        assert!(remote_snapshot["diagnostics"].get("ear_monitor").is_none());
        assert!(
            !remote_snapshot
                .to_string()
                .contains("lan_connected_devices")
        );
        assert!(!remote_snapshot.to_string().contains("active_connections"));
        app.native_close_lan_connection(&key);
        assert_eq!(
            ear_monitor(&app.native_diagnostics()["ear_monitor"])["lan_connections"],
            1
        );
        app.native_close_lan_connection(&key);
        app.native_execute(crate::app_state::AppStateRequest::SetEarMonitorEnabled {
            schema_version: 1,
            enabled: false,
            now: 4.0,
        })
        .unwrap();
        let safe = ear_monitor(&app.native_diagnostics()["ear_monitor"]);
        assert_eq!(safe["enabled"], false);
        assert_eq!(safe["lan_connected_devices"], 0);
        assert_eq!(safe["lan_connections"], 0);
    }

    #[test]
    fn playback_and_volume_browser_facts_are_bounded_and_drop_untrusted_text() {
        let mut entries = (0..40)
            .map(|at| {
                json!({"event":"pointerdown","at":at,
            "remote":false,"disabled":true,"scanner_available":false,
            "cookie":"private-cookie","message":"https://private.example"})
            })
            .collect::<Vec<_>>();
        entries.push(json!({"event":"https://private.example", "at":41}));
        let value = environment(
            &json!({"browser":{
                "playback":{"phase":"playing","last_applied_control_seq":7,"pending_control_seq":8,
                    "video_paused":false,"should_play":true,"video_time":32.5,"audio_time":"private-cookie",
                    "url":"https://private.example","native_api":true,
                    "state_poll_in_flight":true,"has_valid_state_response":true},
                "volume_controls":entries,
            }}),
            1_789_200_000.0,
            None,
        );
        let playback = &value["browser"]["playback"];
        assert_eq!(playback["phase"], "playing");
        assert_eq!(playback["last_applied_control_seq"].as_f64(), Some(7.0));
        assert_eq!(playback["pending_control_seq"].as_f64(), Some(8.0));
        assert_eq!(playback["video_paused"], false);
        assert_eq!(playback["state_poll_in_flight"], true);
        assert_eq!(playback["has_valid_state_response"], true);
        assert_eq!(
            browser_playback(&json!({"phase":"requested"}))["phase"],
            "requested"
        );
        assert!(playback.get("audio_time").is_none());
        let controls = value["browser"]["volume_controls"].as_array().unwrap();
        assert!(!controls.is_empty() && controls.len() <= 24);
        assert_eq!(controls.last().unwrap()["at"], 39);
        assert_eq!(controls.last().unwrap()["disabled"], true);
        assert!(!value.to_string().contains("private-cookie"));
        assert!(!value.to_string().contains("private.example"));
        assert!(
            browser_playback(&json!({"phase":"private-cookie"}))
                .get("phase")
                .is_none()
        );
    }
    #[test]
    fn diagnostic_environment_supplies_renderer_keys_and_bounds_untrusted_browser_facts() {
        let value = environment(
            &json!({"browser":{"user_agent":"Android WebView\nTest","platform":"Android","secret":"do not copy"},
                "source_commit":"untrusted", "source_commit_origin":"untrusted"}),
            1_789_200_000.0,
            Some("0.9.0-dev"),
        );
        assert_eq!(value["generated_at"], "2026-09-12T08:00:00Z");
        assert!(!value["app_version"].as_str().unwrap().is_empty());
        let commit = SOURCE_COMMIT.expect("Cargo must embed the source commit");
        let origin = SOURCE_COMMIT_ORIGIN.expect("Cargo must embed the source commit origin");
        assert_eq!(
            value["app_version"],
            format!("0.9.0-dev · {}", &commit[..7])
        );
        assert_eq!(value["source_commit"], commit);
        assert_eq!(value["source_commit_origin"], origin);
        assert!(!value["system"].as_str().unwrap().is_empty());
        assert_eq!(value["browser"]["user_agent"], "Android WebViewTest");
        assert!(value["browser"].get("secret").is_none());
    }

    #[test]
    fn android_previous_process_exit_is_typed_and_platform_gated() {
        let system = |environment: Value, android: bool| {
            environment_for(
                &json!({"browser":{},"native_environment":environment}),
                1.0,
                None,
                android,
            )
        };
        let exit = |previous: Value, sdk: u64| {
            system(json!({"sdk":sdk,"previous_exit":previous}), true)["previous_process_exit"]
                .clone()
        };
        // The final artifact's one Environment line for that report.
        let line = |previous: Value, sdk: u64| {
            let request = crate::DiagnosticRequest {
                app_home: ".tmp/no-exit-data".into(),
                log_dir: ".tmp/no-exit-logs".into(),
                additional_logs: Vec::new(),
                config_files: Vec::new(),
                system: system(json!({"sdk":sdk,"previous_exit":previous}), true),
                tools_and_tasks: json!({}),
                cache_policy: json!({}),
                runtime_state: json!({}),
                export_diagnostics: Vec::new(),
                internet_remote_diagnostics: Vec::new(),
                local_usernames: Vec::new(),
                connectivity_override: Some(json!({})),
                connectivity_targets: Default::default(),
                connectivity_timeout_ms: 1,
                cast_session_ends: None,
            };
            let markdown = build_diagnostic_artifact(&request).unwrap().markdown;
            markdown
                .lines()
                .find(|line| line.starts_with("- Previous process exit:"))
                .map(str::to_owned)
        };
        let legit = json!({"available":true,"reason":"freezer","reason_code":14,"status":-9,"importance":"cached",
            "ended_ms_before_report":60000,"description":"killed com.bilikara.app.alpha /data/user/0",
            "process_name":"com.bilikara.app.alpha"});
        // A valid API 30+ report keeps its names and numbers only.
        assert_eq!(
            exit(legit.clone(), 36),
            json!({"available":true,"reason":"freezer","reason_code":14,"status":-9,"importance":"cached",
                "ended_ms_before_report":60000})
        );
        assert_eq!(
            line(legit.clone(), 36).as_deref(),
            Some(
                "- Previous process exit: `freezer · importance cached · status -9 · 1 min before this report`"
            )
        );
        // No environment, or a non-Android build: no field and no line.
        assert!(
            system(json!(null), true)
                .get("previous_process_exit")
                .is_none()
        );
        assert!(
            system(json!({"sdk":36,"previous_exit":legit.clone()}), false)
                .get("previous_process_exit")
                .is_none()
        );
        // API 29 has no ApplicationExitInfo, whatever the page claims.
        assert_eq!(
            exit(legit, 29),
            json!({"available":false,"reason":"api_unavailable"})
        );
        // A refused or slow query is reported as such.
        for reason in ["query_failed", "query_timeout"] {
            assert_eq!(
                exit(json!({"available":false,"reason":reason}), 31),
                json!({"available":false,"reason":reason})
            );
        }
        assert_eq!(
            line(json!({"available":false,"reason":"query_failed"}), 31).as_deref(),
            Some("- Previous process exit: `unavailable (query_failed)`")
        );
        assert_eq!(
            exit(json!({"available":true,"reason":"none"}), 31),
            json!({"available":true,"reason":"none"})
        );
        // Forged names: an invented reason, a reason that does not name its
        // code, an unavailable reason outside the list. An unknown importance
        // is dropped; free text never appears.
        for forged in [
            json!({"available":true,"reason":"sample_user","reason_code":3}),
            json!({"available":true,"reason":"crash","reason_code":3}),
            json!({"available":true,"reason":"crash"}),
            json!({"available":false,"reason":"sample_user"}),
            json!({"reason":"crash","reason_code":4}),
            json!("crash"),
        ] {
            assert!(exit(forged.clone(), 31).is_null(), "{forged}");
            assert_eq!(line(forged, 31), None);
        }
        assert_eq!(
            exit(
                json!({"available":true,"reason":"crash","reason_code":4,"importance":"opaque_token",
                "status":1_u64 << 40}),
                31
            ),
            json!({"available":true,"reason":"crash","reason_code":4})
        );
        assert_eq!(
            exit(
                json!({"available":true,"reason":"unrecognized","reason_code":99}),
                37
            ),
            json!({"available":true,"reason":"unrecognized","reason_code":99})
        );
    }

    #[test]
    fn diagnostic_source_commit_preserves_platform_version_labels() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        for (label, origin) in [
            ("0.9.0-dev (9000000)", "declared"),
            ("0.9.0", "checkout"),
            ("dev", "checkout"),
        ] {
            let mut system = json!({"app_version": label});
            add_source_commit(&mut system, Some(commit), Some(origin));
            assert_eq!(system["app_version"], format!("{label} · 0123456"));
            assert_eq!(system["source_commit"], commit);
            assert_eq!(system["source_commit_origin"], origin);
        }
    }
}
