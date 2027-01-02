// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! In-process adapter for the existing native cache workers. Every event is
//! applied through its reserved AppState attempt token; no Python event pump.
use super::preferences::{CachePolicy, MediaSelection};
use super::*;
use crate::PlaylistItem;
use crate::cache_runtime::local;
use crate::cache_runtime::{
    CacheJobSpec, CacheRuntimeCommand, excluded_from_cache_usage, execute_cache_runtime,
};
use bilikara_rust::media_source::MediaSource;
use bilikara_rust::{CacheItem, CachePlanRequest, plan_mixed_cache_window};
use std::collections::{HashMap, HashSet};

pub(super) fn start_pump(context: Arc<HostContext>) -> Result<(), ApiError> {
    execute_cache_runtime(CacheRuntimeCommand::Start {}).map_err(cache_error)?;
    let gate = with_app(|app| Ok(app.native().pacing.gate.clone()))?;
    crate::cache_runtime::attach_pacing(gate.clone()).map_err(cache_error)?;
    let stop = context.stop.clone();
    context
        .spawn("native-host-pacing", move || {
            crate::app_state::native_session::pacing::run(gate, &stop);
        })
        .map_err(|_| ApiError::new(503, "cache_start", "无法启动下载限速服务"))?;
    context.clone().spawn("native-host-cache", move||{
        let mut fingerprint=String::new();
        let mut selections=HashMap::new();
        let mut last_error=String::new();
        let mut last_cleanup=std::time::Instant::now();
        let mut last_metrics=None::<std::time::Instant>;
        let mut last_integrity_check=std::time::Instant::now();
        while !context.stop.load(Ordering::Acquire){
            if last_integrity_check.elapsed() >= Duration::from_secs(2) {
                fingerprint.clear();
                last_integrity_check=std::time::Instant::now();
            }
            let _ = with_app(|app| {
                if app.native().updates.expire(now()) { app.native().revision += 1; }
                Ok(())
            });
            if let Err(error)=tick(&context,&mut fingerprint,&mut selections) && error.to_string()!=last_error {
                last_error=error.to_string();let _=with_app(|app|{app.native_diagnostic(&json!({"event":"native-cache-error","kind":error.code,"message":error.message}),now());Ok(())});
            }
            if last_cleanup.elapsed() >= Duration::from_secs(10) {
                if maintenance::collect_checked(&context.cache_root, false, &context.cleanup).is_err() {
                    let _=with_app(|app|{app.native_diagnostic(&json!({"event":"native-cache-cleanup-failed"}),now());Ok(())});
                }
                last_cleanup=std::time::Instant::now();
            }
            if last_metrics.is_none_or(|at| at.elapsed() >= Duration::from_secs(2)) {
                if let Ok(bytes) = usage_bytes(&context.cache_root) {
                    let _ = with_app(|app| {
                        if app.native().cache_usage_bytes != bytes {
                            app.native().cache_usage_bytes = bytes;
                            app.native().revision += 1;
                        }
                        Ok(())
                    });
                }
                last_metrics=Some(std::time::Instant::now());
            }
            thread::sleep(Duration::from_millis(200));
        }
        let _=execute_cache_runtime(CacheRuntimeCommand::Shutdown{});
    }).map_err(|_|ApiError::new(503,"cache_start","无法启动媒体缓存服务"))?;
    Ok(())
}

// Operational metadata sampling off the AppState lock, at most once per 2s.
// Include partial/stale downloads in disk usage, never follow links outside the
// private media directory, and bound malformed directory trees.
fn usage_bytes(root: &Path) -> std::io::Result<u64> {
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut total = 0_u64;
    let mut entries_seen = 0;
    while let Some((directory, depth)) = pending.pop() {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            entries_seen += 1;
            if entries_seen > 100_000 {
                return Err(std::io::Error::other("cache metrics entry limit exceeded"));
            }
            let metadata = std::fs::symlink_metadata(entry.path())?;
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_file() {
                total = total.saturating_add(metadata.len());
            } else if metadata.is_dir() && depth < 8 {
                if depth == 0 && excluded_from_cache_usage(&entry.file_name()) {
                    continue;
                }
                pending.push((entry.path(), depth + 1));
            }
        }
    }
    Ok(total)
}

fn cache_error(error: crate::CacheRuntimeError) -> ApiError {
    ApiError::new(503, "cache", format!("Rust 缓存服务：{}", error.message))
}

pub(super) fn tick(
    context: &HostContext,
    last_fingerprint: &mut String,
    selections: &mut HashMap<String, (String, MediaSelection, bool)>,
) -> Result<(), ApiError> {
    if with_app(|app| Ok(app.native_session_choice_pending()))? {
        return Ok(());
    }
    let processed = crate::cache_runtime::process_cache_events(
        crate::cache_application::HostContract::Native,
        128,
    )
    .map_err(cache_error)?;
    if processed.effects.cancelled {
        last_fingerprint.clear();
    }
    for error in processed.effects.errors {
        if ![
            "item_not_found",
            "cache_attempt_stale",
            "cache_attempt_not_found",
            "cache_attempt_mismatch",
        ]
        .contains(&error.kind.as_str())
        {
            with_app(|app| {
                app.native_diagnostic(
                    &json!({"event":"cache-projection-rejected","kind":error.kind}),
                    now(),
                );
                Ok(())
            })?;
        }
    }
    let (snapshot, cookie, policy, player, cast_avc, library_ready, window) = with_app(|app| {
        Ok((
            app.native_core_snapshot()?,
            app.native().cookie.clone(),
            app.native().cache_policy.clone(),
            app.native().player_media.clone(),
            app.native().cast.connected,
            app.local_video.is_some(),
            app.local_cache_window(),
        ))
    })?;
    // Admission responds to output observations even if no queue entry
    // changed. The runtime lock is never nested inside AppState here.
    local::update(window).map_err(cache_error)?;
    let effective = MediaSelection::for_output(&policy, &player, context.desktop, cast_avc);
    let youtube_effective = MediaSelection::for_youtube(&policy, &player, context.desktop);
    let usable = policy.available_with(
        context.desktop && context.bbdown.is_some(),
        context.desktop && context.aria2().is_some(),
    ) && (!context.desktop
        || (player.usable()
            || policy.download_source == "downkyi" && player.details["hevc_supported"] == true));
    let youtube_usable = !context.desktop || player.usable();
    let effective_for = |item: &PlaylistItem| match item.media_source {
        MediaSource::Bilibili => usable.then_some(&effective),
        MediaSource::YouTube { .. } => youtube_usable.then_some(&youtube_effective),
        MediaSource::Local { .. } => None,
    };
    let items: Vec<_> = snapshot
        .current_item
        .iter()
        .chain(snapshot.playlist.iter())
        .collect();
    // Do not resubmit on every progress/status observation. Failure stays failed
    // until explicit retry, avoiding an unbounded Bilibili request loop.
    let fingerprint = format!(
        "{}:{effective:?}:{youtube_effective:?}:{usable}:{youtube_usable}:{library_ready}:{}",
        policy.snapshot(),
        items
            .iter()
            .map(|item| {
                format!(
                    "{}:{}:{}",
                    item.id, item.item_incarnation_id, item.cache_status
                )
            })
            .collect::<Vec<_>>()
            .join("|")
    );
    if fingerprint == *last_fingerprint {
        return Ok(());
    }
    // Keep the window intact. A stale or unbuildable item must never suppress
    // reconciliation of its neighbours (including already running downloads).
    let mut skipped = HashSet::new();
    for item in &items {
        if item.media_source.is_local() {
            if item.cache_status != "ready" {
                continue;
            }
            // Copy just the lengths, then do all filesystem checks off the
            // state lock. No registry access or probe for an offline source.
            let lengths = with_app(|app| {
                Ok(app.local_artifact(item).map(|group| {
                    std::iter::once(group.video.file_bytes)
                        .chain(group.audio.iter().map(|track| track.file_bytes))
                        .collect::<Vec<_>>()
                }))
            })?;
            if !crate::cache_runtime::local_group_intact(
                &context.cache_root,
                item,
                lengths.as_deref(),
            ) {
                execute_cache_runtime(CacheRuntimeCommand::Cancel {
                    item_id: item.id.clone(),
                    reason: String::new(),
                })
                .map_err(cache_error)?;
                project_problem(item, "", false)?;
                skipped.insert(item.id.clone());
            }
            continue;
        }
        let Some(effective) = effective_for(item) else {
            continue;
        };
        let ready = if item.cache_status == "ready" {
            match job(context, item, &cookie, &policy, effective) {
                Ok(job) => crate::cache_runtime::existing_artifacts_ready(&job),
                Err(error) => {
                    project_problem(item, &error.message, true)?;
                    skipped.insert(item.id.clone());
                    continue;
                }
            }
        } else {
            true
        };
        if !ready {
            execute_cache_runtime(CacheRuntimeCommand::Cancel {
                item_id: item.id.clone(),
                reason: "缓存文件已清空，等待重新缓存".into(),
            })
            .map_err(cache_error)?;
            project_problem(item, "缓存文件已清空，等待重新缓存", false)?;
            selections.insert(
                item.id.clone(),
                (item.item_incarnation_id.clone(), effective.clone(), false),
            );
            skipped.insert(item.id.clone());
        } else if item.cache_status == "failed" && item.cache_message.starts_with("缓存不可用: ")
        {
            project_problem(item, "等待缓存", false)?;
            skipped.insert(item.id.clone());
        }
    }
    let runtime = execute_cache_runtime(CacheRuntimeCommand::Snapshot {}).map_err(cache_error)?;
    let known = |value: &str| items.iter().any(|item| item.id == value);
    let ids = |key: &str| -> Vec<String> {
        runtime[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| known(id))
            .map(str::to_owned)
            .collect()
    };
    // What already runs goes on when the order changes, also behind the window.
    // Only removing the song ends its download.
    let running = ids("active_item_ids");
    let pending = ids("pending_ids");
    let going_on = |item: &PlaylistItem| {
        policy.max_cache_items > 0
            && !item.media_source.is_local()
            && (running.contains(&item.id) || item.cache_status == "downloading")
    };
    // The order holds only items that can run now. A failed
    // item stays failed until an explicit retry and an unusable one has no
    // downloader or decoder; both keep their window and retention slots but
    // are blocked, so nothing makes room for them. Items
    // resubmitted below (compatibility replacement) are unblocked again.
    let local_ids = items
        .iter()
        .filter(|item| item.media_source.is_local())
        .map(|item| item.id.as_str())
        .collect::<HashSet<_>>();
    let blocked = |item: &PlaylistItem| {
        item.cache_status == "failed"
            || (if item.media_source.is_local() {
                !library_ready
            } else {
                effective_for(item).is_none()
            })
    };
    let plan_for = |unblocked: &[String]| {
        plan_mixed_cache_window(
            CachePlanRequest {
                items: items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| CacheItem {
                        original_index: index,
                        item_id: item.id.clone(),
                        cache_ready: item.cache_status == "ready",
                        cache_blocked: blocked(item) && !unblocked.contains(&item.id),
                    })
                    .collect(),
                max_items: policy.max_cache_items,
                retention_limit: 3,
                active_item_ids: Vec::new(),
                primary_active_item_id: None,
                urgent_item_ids: Vec::new(),
            },
            &local_ids,
        )
        .map_err(|_| ApiError::new(500, "cache_plan", "Rust 缓存规划失败"))
    };
    let mut plan = plan_for(&[])?;
    let retained = |plan: &bilikara_rust::CachePlan| -> Vec<String> {
        items
            .iter()
            .filter(|item| plan.retained_ids.contains(&item.id) || going_on(item))
            .map(|item| item.id.clone())
            .collect()
    };
    let kept = retained(&plan);
    selections.retain(|id, (incarnation, _, _)| {
        items
            .iter()
            .any(|item| &item.id == id && &item.item_incarnation_id == incarnation)
    });
    // Leaving the retained window invalidates the AppState reader. Re-entry
    // needs a fresh attempt even if the runtime still remembers old artifacts.
    for (id, (_, _, retained)) in selections.iter_mut() {
        if !kept.contains(id) {
            *retained = false;
        }
    }
    // Download attempts capture quality/HiRes at admission. Preference changes
    // apply to new work, not active/queued attempts or readable media. Retry is
    // reserved for re-entry, executor changes and decoder compatibility changes.
    let mut replaced = Vec::new();
    if context.desktop {
        for item in items
            .iter()
            .filter(|item| plan.desired_ids.contains(&item.id))
        {
            let Some(effective) = effective_for(item) else {
                continue;
            };
            if skipped.contains(&item.id) {
                continue;
            }
            let replace = selections
                .get(&item.id)
                .is_some_and(|(_, old, retained)| !retained || effective.requires_replacement(old));
            if replace {
                let spec = match checked_job(context, item, &cookie, &policy, effective) {
                    Ok(job) => job,
                    Err(error) => {
                        project_problem(item, &error.message, true)?;
                        skipped.insert(item.id.clone());
                        continue;
                    }
                };
                if let Err(error) = execute_cache_runtime(CacheRuntimeCommand::Retry {
                    job: spec,
                    urgent: false,
                }) {
                    project_problem(item, &cache_error(error).message, true)?;
                    skipped.insert(item.id.clone());
                    continue;
                }
                replaced.push(item.id.clone());
                selections.insert(
                    item.id.clone(),
                    (item.item_incarnation_id.clone(), effective.clone(), true),
                );
            }
            selections
                .entry(item.id.clone())
                .or_insert_with(|| (item.item_incarnation_id.clone(), effective.clone(), true));
        }
    }
    if replaced
        .iter()
        .any(|id| items.iter().any(|item| &item.id == id && blocked(item)))
    {
        plan = plan_for(&replaced)?;
    }
    let mut jobs = Vec::new();
    for item in &items {
        if item.media_source.is_local() {
            if !library_ready
                || !plan.desired_ids.contains(&item.id)
                || skipped.contains(&item.id)
                || running.contains(&item.id)
                || pending.contains(&item.id)
                || matches!(item.cache_status.as_str(), "ready" | "failed")
                || with_app(|app| {
                    Ok(app.local_attempt_pending(&item.id, &item.item_incarnation_id))
                })?
            {
                continue;
            }
            match local_job(context, item) {
                Ok(job) => jobs.push(job),
                Err(error) => {
                    project_problem(item, &error.code, true)?;
                    skipped.insert(item.id.clone());
                }
            }
            continue;
        }
        let Some(effective) = effective_for(item) else {
            continue;
        };
        if skipped.contains(&item.id)
            || !(plan.desired_ids.contains(&item.id) || running.contains(&item.id))
            || (item.cache_status == "failed" && !replaced.contains(&item.id))
        {
            continue;
        }
        match checked_job(context, item, &cookie, &policy, effective) {
            Ok(spec) => jobs.push(spec),
            Err(error) => {
                project_problem(item, &error.message, true)?;
                skipped.insert(item.id.clone());
            }
        }
    }
    plan.pending_order.retain(|id| !skipped.contains(id));
    execute_cache_runtime(CacheRuntimeCommand::Sync {
        cache_root: context.cache_root.clone(),
        current_ids: items.iter().map(|item| item.id.clone()).collect(),
        current_item_incarnations: items
            .iter()
            .map(|item| (item.id.clone(), item.item_incarnation_id.clone()))
            .collect::<HashMap<_, _>>(),
        retained_ids: retained(&plan),
        jobs,
        ordered_ids: plan.pending_order,
        current_item_id: snapshot
            .current_item
            .as_ref()
            .map(|item| item.id.clone())
            .unwrap_or_default(),
    })
    .map_err(cache_error)?;
    if !usable || !youtube_usable {
        let message = format!(
            "缓存不可用: {}",
            if !policy.available_with(context.bbdown.is_some(), context.aria2().is_some()) {
                format!(
                    "{} 下载工具或设置不可用，请在 Host 检查下载源",
                    policy.download_source
                )
            } else {
                "Host 播放器不支持所需的视频解码，请检查媒体能力".into()
            }
        );
        for item in items.iter().filter(|item| {
            plan.desired_ids.contains(&item.id)
                && !item.media_source.is_local()
                && effective_for(item).is_none()
                && item.cache_status != "ready"
        }) {
            if item.cache_status != "failed" || item.cache_message != message {
                project_problem(item, &message, true)?;
            }
        }
    }
    *last_fingerprint = fingerprint;
    Ok(())
}

fn project_problem(item: &PlaylistItem, message: &str, failed: bool) -> Result<(), ApiError> {
    with_app(|app| {
        if failed
            && item.media_source.is_local()
            && app.local_attempt_pending(&item.id, &item.item_incarnation_id)
        {
            return Ok(());
        }
        let snapshot = app.native_core_snapshot()?;
        // Disk inspection happens off-lock. Never clear a newly published
        // replacement or a different incarnation based on that stale inspection.
        if !snapshot
            .current_item
            .iter()
            .chain(&snapshot.playlist)
            .any(|live| {
                live.id == item.id
                    && live.item_incarnation_id == item.item_incarnation_id
                    && live.artifact_set_id == item.artifact_set_id
                    && live.cache_status == item.cache_status
            })
        {
            return Ok(());
        }
        let reservation = app
            .reserve_runtime_attempt(&item.id, &item.item_incarnation_id)
            .map_err(|e| ApiError::new(409, &e.kind, e.message))?;
        let event = if failed {
            crate::app_state::CacheEvent::Failed {
                message: message.into(),
            }
        } else {
            crate::app_state::CacheEvent::Evicted {
                message: message.into(),
            }
        };
        app.native_execute(crate::app_state::AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: item.id.clone(),
            cache_attempt_token: reservation.cache_attempt_token,
            event,
            now: now(),
        })?;
        app.settle_artifact_reservation(&reservation);
        Ok(())
    })
}

/// The Host's "clear cache": every cached song except the current one is
/// evicted through the authoritative cache event (as when its files vanish),
/// then whatever nothing references any more is deleted. The pump caches the
/// upcoming window again when it needs it. Returns the evicted songs.
pub(super) fn clear(context: &HostContext) -> Result<usize, ApiError> {
    let (cleared, local_cleared) = with_app(|app| {
        let mut local_cleared = Vec::new();
        let snapshot = app.native_core_snapshot()?;
        let mut cleared = 0;
        for item in snapshot
            .playlist
            .iter()
            .filter(|i| i.cache_status == "ready")
        {
            let reservation = app
                .reserve_runtime_attempt(&item.id, &item.item_incarnation_id)
                .map_err(|e| ApiError::new(409, &e.kind, e.message))?;
            app.native_execute(crate::app_state::AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id: item.id.clone(),
                cache_attempt_token: reservation.cache_attempt_token,
                event: crate::app_state::CacheEvent::Evicted {
                    message: "等待缓存".into(),
                },
                now: now(),
            })?;
            app.settle_artifact_reservation(&reservation);
            if item.media_source.is_local() {
                local_cleared.push((item.id.clone(), reservation.cache_attempt_token));
            }
            cleared += 1;
        }
        Ok((cleared, local_cleared))
    })?;
    local::clear_before(local_cleared).map_err(cache_error)?;
    context.stats.display.clear(&context.cache_root);
    super::maintenance::collect_checked(&context.cache_root, false, &context.cleanup)
        .map_err(|e| ApiError::io("cache_storage", "无法清理缓存", e))?;
    Ok(cleared)
}

const LOG_SOURCES: [&str; 4] = ["native", "bbdown", "downkyi", "local_split"];

// Song logs stay for the whole Host run, including songs that already left the
// queue, so failed or slow downloads can still be diagnosed. Only shutdown
// clears them.
fn visit_song_logs(
    directory: &Path,
    mut visit: impl FnMut(&Path, &str) -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    let root = directory.join("logs");
    for folder in std::iter::once(root.clone()).chain(LOG_SOURCES.map(|source| root.join(source))) {
        match std::fs::symlink_metadata(&folder) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) if folder == root => return Ok(()),
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(ApiError::new(503, "cache_log", "无法读取缓存日志目录")),
        }
        if folder == root {
            continue;
        }
        for entry in std::fs::read_dir(folder)
            .map_err(|_| ApiError::new(503, "cache_log", "无法读取缓存日志目录"))?
        {
            let entry = entry.map_err(|_| ApiError::new(503, "cache_log", "无法读取缓存日志"))?;
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_file())
                && path.extension().is_some_and(|ext| ext == "log")
                && let Some(id) = path.file_stem().and_then(|name| name.to_str())
            {
                visit(&path, id)?;
            }
        }
    }
    Ok(())
}

pub(super) fn clear_song_logs(
    directory: &Path,
    cleanup: &local_video::protection::Cleanup,
) -> Result<(), ApiError> {
    visit_song_logs(directory, |path, _| {
        if !cleanup.permits(path) {
            return Ok(());
        }
        std::fs::remove_file(path).map_err(|_| ApiError::new(503, "cache_log", "无法清理缓存日志"))
    })
}

fn checked_log_path(
    context: &HostContext,
    source: &str,
    item_id: &str,
) -> Result<PathBuf, ApiError> {
    let path = context
        .directory
        .join("logs")
        .join(source)
        .join(format!("{item_id}.log"));
    if !context.cleanup.permits(&path) {
        return Err(local_video::Reason::Overlap.into());
    }
    item_log_path(&context.directory, source, item_id)
}

fn item_log_path(directory: &Path, source: &str, item_id: &str) -> Result<PathBuf, ApiError> {
    // Imported identifiers must never turn a per-song log into a path outside logs.
    if item_id.is_empty()
        || item_id.len() > 160
        || item_id.contains(['/', '\\', ':'])
        || matches!(item_id, "." | "..")
        || item_id.chars().any(char::is_control)
    {
        return Err(ApiError::invalid("缓存歌曲标识无效"));
    }
    if !LOG_SOURCES.contains(&source) {
        return Err(ApiError::invalid("缓存下载源无效"));
    }
    std::fs::create_dir_all(directory)
        .map_err(|_| ApiError::new(503, "cache_log", "无法创建缓存日志目录"))?;
    let root = directory.join("logs").join(source);
    for folder in [directory.join("logs"), root.clone()] {
        match std::fs::create_dir(&folder) {
            Ok(()) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && std::fs::symlink_metadata(&folder)
                        .is_ok_and(|m| m.is_dir() && !local_video::protection::redirect(&m)) => {}
            Err(_) => return Err(ApiError::new(503, "cache_log", "无法创建缓存日志目录")),
        }
    }
    Ok(root.join(format!("{item_id}.log")))
}

fn local_job(context: &HostContext, item: &PlaylistItem) -> Result<CacheJobSpec, ApiError> {
    use local_video::Reason;
    let MediaSource::Local { file_id, .. } = &item.media_source else {
        return Err(Reason::InvalidRequest.into());
    };
    let revision = with_app(|app| {
        let offered = context.desktop || local_video::source::installed();
        if !offered || !app.native().local_split_ready {
            return Err(local_unavailable());
        }
        Ok(app.local_library()?.input(file_id)?.revision())
    })?;
    let path = checked_log_path(context, "local_split", &item.id).map_err(|error| {
        if error.code == "overlap" {
            Reason::Overlap
        } else {
            Reason::WriteFailed
        }
    })?;
    let job = local::job(item, revision, &context.cache_root, path)?;
    crate::cache_runtime::validate_job_fields(&job).map_err(|_| Reason::InvalidRequest)?;
    Ok(job)
}

fn checked_job(
    context: &HostContext,
    item: &PlaylistItem,
    cookie: &str,
    policy: &CachePolicy,
    effective: &MediaSelection,
) -> Result<CacheJobSpec, ApiError> {
    let spec = job(context, item, cookie, policy, effective)?;
    crate::cache_runtime::validate_job_fields(&spec).map_err(cache_error)?;
    Ok(spec)
}

fn job(
    context: &HostContext,
    item: &PlaylistItem,
    cookie: &str,
    policy: &CachePolicy,
    effective: &MediaSelection,
) -> Result<CacheJobSpec, ApiError> {
    let source = match item.media_source {
        MediaSource::Bilibili => policy.download_source.as_str(),
        MediaSource::YouTube { .. } => "native",
        MediaSource::Local { .. } => return Err(local_unavailable()),
    };
    let executor = match source {
        "native" => crate::cache_runtime::Executor::Native,
        "downkyi" if context.desktop => crate::cache_runtime::Executor::Downkyi {
            executable: context.aria2().ok_or_else(|| {
                ApiError::new(501, "aria2_unavailable", "DownKyi/aria2c unavailable")
            })?,
            force_avc: effective.force_avc,
        },
        "bbdown" if context.desktop => crate::cache_runtime::Executor::Bbdown {
            executable: context.bbdown.clone().ok_or_else(|| {
                ApiError::new(
                    501,
                    "bbdown_unavailable",
                    // DEPRECATED (v0.9): BBDown is never discovered.
                    "BBDown is deprecated and no longer available; select Rust Native or DownKyi",
                )
            })?,
            force_avc: true,
        },
        _ => {
            return Err(ApiError::new(
                501,
                "cache_source_unavailable",
                "Selected downloader has no native Host executor",
            ));
        }
    };
    let mut job = crate::cache_runtime::orchestration::build_job(
        item,
        crate::cache_runtime::orchestration::JobInputs {
            cache_root: context.cache_root.clone(),
            log_file: checked_log_path(context, source, &item.id)?,
            cookie: cookie.into(),
            user_agent: crate::native_video::USER_AGENT.into(),
            referer: "https://www.bilibili.com/".into(),
            video_quality: effective.quality.clone(),
            avc_quality_cap: effective.avc_cap.clone(),
            audio_hires: effective.audio_hires,
            executor,
        },
        if source == "downkyi" {
            crate::cache_runtime::orchestration::JobContract::Downkyi
        } else {
            crate::cache_runtime::orchestration::JobContract::Native
        },
    )
    .map_err(cache_error)?;
    if item.media_source.is_bilibili()
        && !with_app(|app| Ok(app.native().ordinary_videos.contains(&item.bvid)))?
    {
        job.unasked = Some(Arc::new(std::sync::Mutex::new(true)));
    }
    Ok(job)
}

fn local_unavailable() -> ApiError {
    ApiError::new(503, "missing_component", "missing_component")
}

pub(super) fn supplement(
    context: &HostContext,
    item: &PlaylistItem,
    cookie: &str,
    page: u32,
) -> Result<(), ApiError> {
    if !matches!(item.media_source, MediaSource::Bilibili) {
        return Err(ApiError::invalid("invalid_request"));
    }
    let (policy, player, cast_avc) = with_app(|app| {
        Ok((
            app.native().cache_policy.clone(),
            app.native().player_media.clone(),
            app.native().cast.connected,
        ))
    })?;
    if let Some(message) =
        crate::desktop_login::download_login_error(&policy.download_source, cookie)
    {
        return Err(ApiError::new(403, "download_login_required", message));
    }
    let effective = MediaSelection::for_output(&policy, &player, context.desktop, cast_avc);
    let mut spec = job(context, item, cookie, &policy, &effective)?;
    spec.supplement_page = Some(page);
    execute_cache_runtime(CacheRuntimeCommand::Retry {
        job: spec,
        urgent: true,
    })
    .map_err(cache_error)?;
    Ok(())
}

pub(super) fn retry(
    context: &HostContext,
    item: &PlaylistItem,
    cookie: &str,
    force: bool,
) -> Result<(), ApiError> {
    let (policy, player, cast_avc) = with_app(|app| {
        let snapshot = app.native_core_snapshot()?;
        let policy = app.native().cache_policy.clone();
        let items: Vec<_> = snapshot
            .current_item
            .iter()
            .chain(snapshot.playlist.iter())
            .collect();
        let position = items
            .iter()
            .position(|live| {
                live.id == item.id && live.item_incarnation_id == item.item_incarnation_id
            })
            .ok_or_else(|| {
                let message = if item.media_source.is_local() {
                    "stale_item"
                } else {
                    "此歌曲已更换"
                };
                ApiError::new(409, "stale_item", message)
            })?;
        crate::cache_runtime::orchestration::validate_manual_retry(
            &items[position].cache_status,
            force,
            position < policy.max_cache_items,
        )
        .map_err(|error| {
            let message = if item.media_source.is_local() {
                error.kind.clone()
            } else {
                error.message
            };
            ApiError::new(409, &error.kind, message)
        })?;
        Ok((
            app.native().cache_policy.clone(),
            app.native().player_media.clone(),
            app.native().cast.connected,
        ))
    })?;
    let effective = match item.media_source {
        MediaSource::Bilibili => {
            MediaSelection::for_output(&policy, &player, context.desktop, cast_avc)
        }
        MediaSource::YouTube { .. } => {
            MediaSelection::for_youtube(&policy, &player, context.desktop)
        }
        MediaSource::Local { .. } => {
            return crate::cache_runtime::orchestration::retry_native_host(
                local_job(context, item)?,
                force,
            )
            .map_err(|error| match error.kind.as_str() {
                "retry_not_allowed" | "item_incarnation_mismatch" => {
                    ApiError::new(409, &error.kind, error.kind.clone())
                }
                _ => serde_json::from_value::<local_video::Reason>(json!(error.kind))
                    .unwrap_or(local_video::Reason::BackendFailure)
                    .into(),
            });
        }
    };
    if matches!(item.media_source, MediaSource::Bilibili)
        && let Some(message) =
            crate::desktop_login::download_login_error(&policy.download_source, cookie)
    {
        crate::cache_runtime::append_log(
            &checked_log_path(context, &policy.download_source, &item.id)?,
            &format!("download_login_required source={}", policy.download_source),
        );
        return Err(ApiError::new(403, "download_login_required", message));
    }
    if matches!(item.media_source, MediaSource::Bilibili)
        && !policy.available_with(
            context.desktop && context.bbdown.is_some(),
            context.desktop && context.aria2().is_some(),
        )
    {
        return Err(ApiError::new(
            501,
            "imported_cache_policy_unavailable",
            "Imported downloader/preferences are unavailable; select supported Native settings explicitly",
        ));
    }
    if context.desktop
        && !(player.usable()
            || matches!(item.media_source, MediaSource::Bilibili)
                && policy.download_source == "downkyi"
                && player.details["hevc_supported"] == true)
    {
        return Err(ApiError::new(
            501,
            "player_media_unavailable",
            "Host player reports no AVC decode support; this media backend requires AVC",
        ));
    }
    crate::cache_runtime::orchestration::retry_native_host(
        job(context, item, cookie, &policy, &effective)?,
        force,
    )
    .map_err(|error| {
        if ["retry_not_allowed", "item_incarnation_mismatch"].contains(&error.kind.as_str()) {
            ApiError::new(409, &error.kind, error.message)
        } else {
            cache_error(error)
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod log_tests {
    use super::*;
    use crate::cache_runtime::download_hook;

    mod local_source;
    mod local_split;

    #[test]
    fn cache_usage_ignores_private_roots_during_snapshot_refresh() {
        let root = std::env::temp_dir().join(format!("cache-usage-{}", token().unwrap()));
        let catalog = root.join(".gatcha/source");
        std::fs::create_dir_all(&catalog).unwrap();
        std::fs::create_dir_all(root.join(".ear/item")).unwrap();
        std::fs::write(catalog.join("snapshot.csv"), b"catalog").unwrap();
        std::fs::write(root.join(".ear/item/audio"), b"ear audio").unwrap();
        assert_eq!(usage_bytes(&root).unwrap(), 0);

        for name in [
            "snapshot-alt.csv",
            "snapshot.tmp",
            "confirmed.tmp",
            "receipt.json",
        ] {
            std::fs::write(catalog.join(name), b"refresh").unwrap();
        }
        assert_eq!(usage_bytes(&root).unwrap(), 0);

        std::fs::create_dir_all(root.join("artifacts/song")).unwrap();
        std::fs::write(root.join("artifacts/song/audio"), b"media").unwrap();
        std::fs::write(root.join("download.part"), b"part").unwrap();
        assert_eq!(usage_bytes(&root).unwrap(), 9);
        // Only root-level private directories have independent storage.
        std::fs::create_dir_all(root.join("artifacts/.ear")).unwrap();
        std::fs::write(root.join("artifacts/.ear/data"), b"nested").unwrap();
        assert_eq!(usage_bytes(&root).unwrap(), 15);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A Host with `count` cached songs (song0 is current), files on disk.
    fn ready_fixture(count: usize) -> HostContext {
        use crate::app_state::{AppStateRequest, CacheEvent};
        let directory =
            std::env::temp_dir().join(format!("bilikara-cache-regression-{}", token().unwrap()));
        let context = HostContext {
            cache_root: directory.join("media"),
            directory: directory.clone(),
            assets: Arc::new(|_| None),
            sample_root: None,
            stop: Arc::new(AtomicBool::new(false)),
            api_slots: Arc::new(Semaphore::new(1)),
            ear_slots: Arc::new(Semaphore::new(16)),
            export_slots: Arc::new(Semaphore::new(1)),
            stats: Default::default(),
            export_renderer: std::sync::OnceLock::new(),
            prepared_diagnostic: Default::default(),
            port: 0,
            desktop: false,
            bind_address: std::net::Ipv4Addr::UNSPECIFIED,
            network: Default::default(),
            allowed_hosts: Default::default(),
            shutdown_token: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            local_media: std::sync::Mutex::default(),
            desktop_installation: None,
            cleanup: Default::default(),
            bbdown: None,
            aria2: std::sync::Mutex::new(None),
            aria2_prepare: std::sync::Mutex::new(()),
            workers: std::sync::Mutex::new(vec![]),
        };
        with_app(|app| {
            app.execute(AppStateRequest::Shutdown {schema_version:1});
            let seed = serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1,"session_played_file":"test.json","updated_at":1})).map_err(fixture_error)?;
            app.native_execute(AppStateRequest::Initialize {schema_version:1,state:Box::new(seed)})?;
            app.open_artifact_lifetime(&context.cache_root).map_err(fixture_error)?;
            for index in 0..count {
                let id = format!("song{index}");
                let item = serde_json::from_value(json!({"id":id,"original_url":"https://example.test/song","resolved_url":"https://example.test/song","bvid":"BV1xx411c7mD","aid":1,"cid":index+1,"title":"Song","part_title":"P1","display_title":"Song","cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[index+1],"selected_durations":[120],"selected_parts":["P1"],"available_pages":[1],"available_cids":[index+1],"available_durations":[120],"available_parts":["P1"]})).map_err(fixture_error)?;
                app.native_execute(AppStateRequest::AddItem { requester_user_id: None,
schema_version:1,item,position:"tail".into(),requester_name:"Alice".into(),reset_av_delay:false,allow_repeat:true,now:2.0})?;
                let item = app.native_core_snapshot()?.current_item.into_iter().chain(app.native_core_snapshot()?.playlist).find(|i| i.id == id).ok_or_else(|| fixture_error(&id))?;
                let reservation = app.reserve_runtime_attempt(&id,&item.item_incarnation_id).map_err(fixture_error)?;
                let relative = &reservation.artifact_relative_directory;
                let dir = context.cache_root.join(relative);
                std::fs::create_dir_all(&dir).map_err(fixture_error)?;
                std::fs::write(dir.join("video.mp4"),b"fixture video").map_err(fixture_error)?;
                std::fs::write(dir.join("audio.m4a"),b"fixture audio").map_err(fixture_error)?;
                let event: CacheEvent = serde_json::from_value(json!({"kind":"ready","message":"ready","video_relative_path":format!("{relative}/video.mp4"),"video_media_url":format!("/media/{relative}/video.mp4"),"audio_variants":[{"id":"p1_p1","label":"P1","page":1,"audio_url":format!("/media/{relative}/audio.m4a")}],"selected_audio_variant_id":"p1_p1","item_incarnation_id":reservation.item_incarnation_id,"artifact_set_id":reservation.artifact_set_id,"artifact_relative_directory":relative})).map_err(fixture_error)?;
                app.native_execute(AppStateRequest::ApplyCacheEvent {schema_version:1,item_id:id,cache_attempt_token:reservation.cache_attempt_token,event,now:3.0})?;
            }
            Ok(())
        }).unwrap();
        context
    }

    #[test]
    fn only_a_song_from_before_this_start_is_asked_about_again() {
        let _guard = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap();
        let context = ready_fixture(1);
        // The fixture's song stands for one of a saved queue: no request admitted it.
        let song = with_app(|app| app.native_core_snapshot())
            .unwrap()
            .current_item
            .unwrap();
        let unasked = |item: &PlaylistItem| {
            let policy = CachePolicy::default();
            let effective = MediaSelection::for_output(&policy, &Default::default(), false, false);
            job(&context, item, "", &policy, &effective)
                .unwrap()
                .unasked
                .is_some()
        };
        assert!(unasked(&song));
        let mut youtube = song.clone();
        youtube.media_source = bilikara_rust::media_source::MediaSource::YouTube {
            video_id: "YE7VzlLtp-4".into(),
        };
        youtube.bvid.clear();
        (youtube.aid, youtube.cid) = (0, 0);
        youtube.selected_cids = vec![0];
        youtube.available_cids = vec![0];
        assert!(!unasked(&youtube));
        with_app(|app| {
            app.native_ordinary_video(&song);
            Ok(())
        })
        .unwrap();
        assert!(!unasked(&song));
        with_app(|app| {
            app.native_retire_cache();
            Ok(())
        })
        .unwrap();
        // The next test starts only once this song's files have been given back.
        super::super::maintenance::collect(&context.cache_root, false).unwrap();
        with_app(|app| {
            app.execute(crate::app_state::AppStateRequest::Shutdown { schema_version: 1 });
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(&context.directory).unwrap();
    }

    #[test]
    fn clearing_evicts_every_cached_song_but_the_current_one_and_deletes_its_files() {
        use crate::app_state::AppStateRequest;
        let _guard = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap();
        let context = ready_fixture(3);
        let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
        let current = snapshot.current_item.unwrap();
        let evicted = snapshot.playlist.clone();
        assert!(evicted.iter().all(|i| i.cache_status == "ready"));
        assert_eq!(clear(&context).unwrap(), 2);
        let after = with_app(|app| app.native_core_snapshot()).unwrap();
        assert_eq!(after.current_item.as_ref().unwrap().cache_status, "ready");
        assert_eq!(
            after.current_item.unwrap().artifact_set_id,
            current.artifact_set_id
        );
        for item in &after.playlist {
            assert_ne!(item.cache_status, "ready", "{}", item.id);
            assert!(item.artifact_set_id.is_empty());
        }
        // The evicted songs' files are gone; the current song still plays.
        for item in &evicted {
            assert!(
                !context.cache_root.join(&item.video_relative_path).exists(),
                "{}",
                item.id
            );
        }
        assert!(
            context
                .cache_root
                .join(&current.video_relative_path)
                .is_file()
        );
        // Nothing left to clear.
        assert_eq!(clear(&context).unwrap(), 0);
        // Retire the current song's media as the Host does when it stops.
        with_app(|app| {
            app.native_retire_cache();
            Ok(())
        })
        .unwrap();
        super::super::maintenance::collect(&context.cache_root, false).unwrap();
        assert!(
            !context
                .cache_root
                .join(&current.video_relative_path)
                .exists()
        );
        with_app(|app| {
            app.execute(AppStateRequest::Shutdown { schema_version: 1 });
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(&context.directory).unwrap();
    }

    // Runs one real-Host cache scenario (tick + AppState + cache runtime
    // workers) with the test-only download hook. Whatever the body does,
    // including a panic, the cache runtime stops, the hook is removed,
    // published media is drained and AppState shuts down before the shared
    // locks are released, so a failing scenario neither poisons them nor
    // leaks a hook or a running worker into later tests. Its panic is raised
    // again only after that cleanup.
    fn host_scenario(
        hook: impl Fn(&download_hook::Download<'_>) -> download_hook::Outcome + Send + Sync + 'static,
        body: impl FnOnce(&mut HostContext),
    ) {
        use crate::app_state::AppStateRequest;
        use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
        let serial = download_hook::SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let global = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut context = catch_unwind(|| ready_fixture(0));
        let outcome = match &mut context {
            Ok(context) => {
                let installed = download_hook::install(context.cache_root.clone(), hook);
                let outcome = catch_unwind(AssertUnwindSafe(|| body(context)));
                let _ = execute_cache_runtime(CacheRuntimeCommand::Shutdown {});
                drop(installed);
                outcome
            }
            Err(_) => Ok(()),
        };
        // Every cleanup step runs; their errors are reported after the locks
        // are released, behind the scenario's own failure.
        let teardown = catch_unwind(AssertUnwindSafe(|| {
            let mut errors = Vec::new();
            if let Err(error) = execute_cache_runtime(CacheRuntimeCommand::Shutdown {}) {
                errors.push(format!("cache runtime shutdown: {error:?}"));
            }
            let Ok(context) = &context else {
                // No fixture: only release whatever state is left, best effort.
                let _ = with_app(|app| {
                    app.native_retire_cache();
                    app.execute(AppStateRequest::Shutdown { schema_version: 1 });
                    Ok(())
                });
                return errors;
            };
            if let Err(error) = with_app(|app| {
                app.native_retire_cache();
                Ok(())
            }) {
                errors.push(format!("retire cache: {error:?}"));
            }
            if let Err(error) = super::super::maintenance::collect(&context.cache_root, false) {
                errors.push(format!("collect media: {error:?}"));
            }
            if let Err(error) = with_app(|app| {
                let response = app.execute(AppStateRequest::Shutdown { schema_version: 1 });
                match response.error() {
                    Some(error) => Err(ApiError::new(500, &error.kind, error.message.clone())),
                    None => Ok(()),
                }
            }) {
                errors.push(format!("AppState shutdown: {error:?}"));
            }
            if let Err(error) = std::fs::remove_dir_all(&context.directory) {
                errors.push(format!("remove fixture directory: {error}"));
            }
            errors
        }));
        drop(global);
        drop(serial);
        for result in [context.map(drop), outcome] {
            if let Err(panic) = result {
                resume_unwind(panic);
            }
        }
        match teardown {
            Err(panic) => resume_unwind(panic),
            Ok(errors) => assert!(
                errors.is_empty(),
                "host scenario cleanup failed: {errors:?}"
            ),
        }
    }

    fn add_host_items(items: &[(&str, u64)]) -> Result<(), ApiError> {
        use crate::app_state::AppStateRequest;
        with_app(|app| {
            for (id, cid) in items {
                let item = serde_json::from_value(json!({"id":id,"original_url":"https://example.test/song","resolved_url":"https://example.test/song","bvid":"BV1xx411c7mD","aid":1,"cid":cid,"title":"Song","part_title":"P1","display_title":"Song","cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[cid],"selected_durations":[120],"selected_parts":["P1"],"available_pages":[1],"available_cids":[cid],"available_durations":[120],"available_parts":["P1"]})).map_err(fixture_error)?;
                app.native_execute(AppStateRequest::AddItem {
                    requester_user_id: None,
                    schema_version: 1,
                    item,
                    position: "tail".into(),
                    requester_name: "Alice".into(),
                    reset_av_delay: false,
                    allow_repeat: true,
                    now: 2.0,
                })?;
            }
            Ok(())
        })
    }

    fn host_item(id: &str) -> Result<PlaylistItem, ApiError> {
        with_app(|app| {
            let snapshot = app.native_core_snapshot()?;
            snapshot
                .current_item
                .into_iter()
                .chain(snapshot.playlist)
                .find(|item| item.id == id)
                .ok_or_else(|| ApiError::new(404, "fixture", format!("missing {id}")))
        })
    }

    fn fixture_error(error: impl std::fmt::Debug) -> ApiError {
        ApiError::new(500, "fixture", format!("{error:?}"))
    }

    struct Attempt {
        item_id: String,
        generation: u64,
        artifact_set_id: String,
        started: std::time::Instant,
        finished: Option<std::time::Instant>,
        cancelled: bool,
    }

    // The failed current item A, then B downloading longer than two 2 s
    // integrity cycles, then C (same media as B, another item id). A must not
    // be retried, B must finish on its first attempt with no cancellation and
    // publish that attempt's artifacts, and C must start after B.
    #[test]
    fn a_failed_current_item_lets_the_next_songs_finish_through_the_host_loop() {
        use crate::cache_runtime::download_hook::Outcome;
        use std::time::{Duration, Instant};
        let attempts: Arc<std::sync::Mutex<Vec<Attempt>>> = Arc::default();
        let log = Arc::clone(&attempts);
        let hook = move |download: &download_hook::Download<'_>| {
            let index = {
                let mut log = log.lock().unwrap_or_else(|p| p.into_inner());
                log.push(Attempt {
                    item_id: download.item_id.to_owned(),
                    generation: download.generation,
                    artifact_set_id: download.artifact_set_id.to_owned(),
                    started: Instant::now(),
                    finished: None,
                    cancelled: false,
                });
                log.len() - 1
            };
            let finish = |cancelled: bool| {
                let mut log = log.lock().unwrap_or_else(|p| p.into_inner());
                log[index].finished = Some(Instant::now());
                log[index].cancelled = cancelled;
            };
            let steps = if download.item_id == "b-slow" { 120 } else { 1 };
            for _ in 0..steps {
                if download.cancel.load(Ordering::Acquire) {
                    finish(true);
                    return Outcome::Cancelled;
                }
                if steps > 1 {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            finish(false);
            if download.item_id == "a-failed" {
                Outcome::Failed("no audio stream is available")
            } else {
                Outcome::Ready
            }
        };
        host_scenario(hook, |context| {
            add_host_items(&[("a-failed", 11), ("b-slow", 12), ("c-same-media", 12)]).unwrap();
            execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
            let mut fingerprint = String::new();
            let mut selections = HashMap::new();
            let started = Instant::now();
            let mut integrity = Instant::now();
            let mut recomputes_while_b_ran = 0;
            let status = |id: &str| host_item(id).unwrap().cache_status;
            let b_running = || {
                attempts
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .iter()
                    .any(|attempt| attempt.item_id == "b-slow" && attempt.finished.is_none())
            };
            let mut recompute_due = false;
            while started.elapsed() < Duration::from_secs(25) {
                let b_ran_before = b_running();
                tick(context, &mut fingerprint, &mut selections).unwrap();
                // Count a recompute only once its sync has returned with B
                // running both before and after it.
                if std::mem::take(&mut recompute_due) && b_ran_before && b_running() {
                    recomputes_while_b_ran += 1;
                }
                if integrity.elapsed() >= Duration::from_secs(2) {
                    fingerprint.clear(); // The pump's periodic integrity recompute.
                    integrity = Instant::now();
                    recompute_due = true;
                }
                if status("c-same-media") == "ready" {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            let statuses = ["a-failed", "b-slow", "c-same-media"].map(status);
            execute_cache_runtime(CacheRuntimeCommand::Shutdown {}).unwrap();
            let attempts = attempts.lock().unwrap_or_else(|p| p.into_inner());
            let of = |id: &str| {
                attempts
                    .iter()
                    .filter(|attempt| attempt.item_id == id)
                    .collect::<Vec<_>>()
            };
            let summary = format!(
                "{statuses:?} recomputes={recomputes_while_b_ran} {:?}",
                attempts
                    .iter()
                    .map(|a| (&a.item_id, a.generation, a.cancelled))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                of("a-failed").len(),
                1,
                "A was retried automatically: {summary}"
            );
            assert_eq!(statuses[0], "failed", "{summary}");
            let b = of("b-slow");
            assert_eq!(
                b.iter().filter(|attempt| attempt.cancelled).count(),
                0,
                "B was cancelled: {summary}"
            );
            assert_eq!(b.len(), 1, "B finished on its first attempt: {summary}");
            assert!(
                recomputes_while_b_ran >= 2,
                "B outlived two integrity recomputes: {summary}"
            );
            assert_eq!(statuses[1], "ready", "{summary}");
            let b_finished = b[0].finished.expect("B finished");
            let c = of("c-same-media");
            assert_eq!(c.len(), 1, "{summary}");
            assert!(c[0].started >= b_finished, "C started after B: {summary}");
            assert_eq!(statuses[2], "ready", "{summary}");
            let published = host_item("b-slow").unwrap();
            assert_eq!(
                published.artifact_set_id, b[0].artifact_set_id,
                "B published the artifacts of its only attempt: {summary}"
            );
            assert!(
                context
                    .cache_root
                    .join(&published.video_relative_path)
                    .is_file()
            );
            assert_eq!(published.audio_variants.len(), 1);
            let audio = published.audio_variants[0]["audio_url"]
                .as_str()
                .and_then(|url| url.strip_prefix("/media/"))
                .expect("media URL");
            assert!(context.cache_root.join(audio).is_file(), "{audio}");
        });
    }

    // Four songs wait and the second one loads when the last one is played now:
    // it starts at once, the running download goes on although its song left
    // the window, and the others follow in the new order, one at a time.
    #[test]
    fn a_song_that_is_played_now_loads_beside_the_running_download() {
        use crate::app_state::AppStateRequest;
        use crate::cache_runtime::download_hook::Outcome;
        use std::time::{Duration, Instant};
        type Log = Vec<(String, bool)>;
        let log: Arc<std::sync::Mutex<Log>> = Arc::default();
        let open: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let (seen, gate) = (Arc::clone(&log), Arc::clone(&open));
        // Every download waits until the test lets it finish.
        let hook = move |download: &download_hook::Download<'_>| {
            let note = |started: bool| {
                seen.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((download.item_id.to_owned(), started));
            };
            note(true);
            while !gate
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .any(|id| id == download.item_id)
            {
                if download.cancel.load(Ordering::Acquire) {
                    return Outcome::Cancelled;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            note(false);
            Outcome::Ready
        };
        host_scenario(hook, |context| {
            add_host_items(&[("a", 11), ("b", 12), ("c", 13), ("d", 14), ("e", 15)]).unwrap();
            with_app(|app| {
                app.native().cache_policy.max_cache_items = 2;
                Ok(())
            })
            .unwrap();
            execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
            let (mut fingerprint, mut selections) = (String::new(), HashMap::new());
            let mut until = |what: &str, done: &dyn Fn(&Log) -> bool| {
                let since = Instant::now();
                loop {
                    fingerprint.clear();
                    tick(context, &mut fingerprint, &mut selections).unwrap();
                    let log = log.lock().unwrap_or_else(|p| p.into_inner()).clone();
                    if done(&log) {
                        return log;
                    }
                    assert!(since.elapsed() < Duration::from_secs(10), "{what}: {log:?}");
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            let finish = |id: &str| {
                open.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(id.to_owned());
            };
            let started = |id: &'static str| move |log: &Log| log.contains(&(id.to_owned(), true));
            let ready = |id: &str| host_item(id).unwrap().cache_status == "ready";
            finish("a");
            until("b loads", &started("b"));
            with_app(|app| {
                app.native_execute(AppStateRequest::MoveToFront {
                    schema_version: 1,
                    expected_queue_version: None,
                    item_id: "e".into(),
                    reset_av_delay: false,
                    now: 5.0,
                })
            })
            .unwrap();
            let current = with_app(|app| app.native_core_snapshot())
                .unwrap()
                .current_item;
            assert_eq!(current.unwrap().id, "e");
            until("e loads beside b", &started("e"));
            // The queue is c, d now; b has to be moved behind them.
            for id in ["d", "c"] {
                with_app(|app| {
                    app.native_execute(AppStateRequest::MoveToNext {
                        schema_version: 1,
                        expected_queue_version: None,
                        item_id: id.into(),
                        now: 6.0,
                    })
                })
                .unwrap();
            }
            finish("b");
            until("b is kept", &|_| ready("b"));
            for _ in 0..20 {
                until("a round", &|_| true);
            }
            let log = until("a round", &|_| true);
            assert!(!started("c")(&log), "c shares the line with e: {log:?}");
            finish("e");
            let log = until("c follows", &started("c"));
            let names: Vec<_> = log
                .iter()
                .filter(|(_, started)| *started)
                .map(|(id, _)| id.as_str())
                .collect();
            assert_eq!(names, ["a", "b", "e", "c"], "each song loads once");
            finish("c");
            until("c is ready", &|_| ready("c") && ready("b") && ready("e"));
        });
    }

    // A scenario that fails part-way, with the runtime running, must leave the
    // shared test lock unpoisoned, the hook removed and AppState ready for the
    // next test.
    #[test]
    fn a_failing_host_scenario_leaves_the_shared_test_state_usable() {
        use crate::cache_runtime::download_hook::Outcome;
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let failed = catch_unwind(AssertUnwindSafe(|| {
            host_scenario(
                |_| Outcome::Ready,
                |context| {
                    add_host_items(&[("x-first", 21)]).unwrap();
                    execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                    let mut fingerprint = String::new();
                    tick(context, &mut fingerprint, &mut HashMap::new()).unwrap();
                    panic!("scenario failed on purpose");
                },
            )
        }));
        assert!(failed.is_err());
        assert!(!crate::app_state::native_session::GLOBAL_APP_TEST_LOCK.is_poisoned());
        {
            let _serial = download_hook::SERIAL
                .lock()
                .expect("hook serialization lock is not poisoned");
            assert!(!download_hook::installed());
        }
        // A fresh scenario initializes AppState again and starts from nothing.
        host_scenario(
            |_| Outcome::Ready,
            |_| {
                assert!(host_item("x-first").is_err());
            },
        );
    }

    #[test]
    fn native_pump_retains_three_ready_items_self_heals_and_reports_unavailable_source() {
        use crate::app_state::AppStateRequest;
        let _guard = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap();
        let context = ready_fixture(5);
        let directory = context.directory.clone();
        with_app(|app| {
            app.native().cache_policy.max_cache_items = 1;
            Ok(())
        })
        .unwrap();
        execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
        let mut fingerprint = String::new();
        let mut selections = HashMap::new();
        tick(&context, &mut fingerprint, &mut selections).unwrap();
        tick(&context, &mut fingerprint, &mut selections).unwrap();
        let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
        assert_eq!(
            snapshot
                .playlist
                .iter()
                .map(|i| i.cache_status.as_str())
                .collect::<Vec<_>>(),
            ["ready", "ready", "ready", "pending"]
        );
        let current = snapshot.current_item.unwrap();
        std::fs::remove_file(context.cache_root.join(&current.video_relative_path)).unwrap();
        fingerprint.clear(); // The pump does this on its periodic integrity tick.
        tick(&context, &mut fingerprint, &mut selections).unwrap();
        let current =
            with_app(|app| Ok(app.native_core_snapshot()?.current_item.unwrap())).unwrap();
        assert_eq!(current.cache_status, "pending");
        assert!(current.artifact_set_id.is_empty());
        with_app(|app| {
            app.native().cache_policy.download_source = "bbdown".into();
            Ok(())
        })
        .unwrap();
        tick(&context, &mut fingerprint, &mut selections).unwrap();
        let failed = with_app(|app| Ok(app.native_core_snapshot()?.current_item.unwrap())).unwrap();
        assert_eq!(failed.cache_status, "failed");
        assert!(failed.cache_message.starts_with("缓存不可用: "));
        execute_cache_runtime(CacheRuntimeCommand::Shutdown {}).unwrap();
        // Drain the published media as the Host does when it stops, so the
        // next test can initialize AppState again.
        with_app(|app| {
            app.native_retire_cache();
            Ok(())
        })
        .unwrap();
        super::super::maintenance::collect(&context.cache_root, false).unwrap();
        with_app(|app| {
            app.execute(AppStateRequest::Shutdown { schema_version: 1 });
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn song_logs_are_separate_append_only_and_reject_path_components() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-song-logs-{}-{}",
            std::process::id(),
            (now() * 1e9) as u64
        ));
        let first = item_log_path(&root, "native", "first").unwrap();
        let second = item_log_path(&root, "native", "second").unwrap();
        assert_eq!(first, root.join("logs/native/first.log"));
        let content = vec![b'x'; 1024 * 1024 + 1];
        std::fs::write(&first, &content).unwrap();
        std::fs::write(&second, b"second task").unwrap();
        assert_eq!(item_log_path(&root, "native", "first").unwrap(), first);
        assert_eq!(std::fs::read(first).unwrap(), content);
        assert_eq!(std::fs::read(second).unwrap(), b"second task");
        for source in LOG_SOURCES {
            let old = item_log_path(&root, source, "obsolete").unwrap();
            assert_eq!(old, root.join(format!("logs/{source}/obsolete.log")));
            std::fs::write(old, b"old task").unwrap();
        }
        assert!(item_log_path(&root, "../outside", "id").is_err());
        let diagnostic = root.join("logs/monthly-d1-refresh.log");
        std::fs::write(&diagnostic, b"keep diagnostic").unwrap();
        let unrelated = root.join("logs/native/notes.txt");
        std::fs::write(&unrelated, b"keep notes").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&diagnostic, root.join("logs/native/link.log")).unwrap();
        visit_song_logs(&root, |path, id| {
            if id == "obsolete" {
                std::fs::remove_file(path).unwrap();
            }
            assert_ne!(id, "link", "Never visit symlink targets");
            Ok(())
        })
        .unwrap();
        for source in LOG_SOURCES {
            assert!(!root.join(format!("logs/{source}/obsolete.log")).exists());
        }
        assert!(diagnostic.exists());
        assert!(unrelated.exists());
        for id in ["", "../outside", "a/b", "a\\b", "C:outside", ".."] {
            assert!(item_log_path(&root, "native", id).is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
