// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! In-process adapter for the existing native cache workers. Every event is
//! applied through its reserved AppState attempt token; no Python event pump.
use super::preferences::{CachePolicy, MediaSelection};
use super::*;
use crate::PlaylistItem;
use crate::cache_runtime::{
    CacheJobSpec, CacheRuntimeCommand, excluded_from_cache_usage, execute_cache_runtime,
};
use bilikara_rust::{CacheItem, CachePlanRequest, plan_cache_window};
use std::collections::HashMap;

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
                if maintenance::collect(&context.cache_root, false).is_err() {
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

fn tick(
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
    let (snapshot, cookie, policy, player, cast_avc) = with_app(|app| {
        Ok((
            app.native_core_snapshot()?,
            app.native().cookie.clone(),
            app.native().cache_policy.clone(),
            app.native().player_media.clone(),
            app.native().cast.connected,
        ))
    })?;
    let effective = MediaSelection::for_output(&policy, &player, context.desktop, cast_avc);
    let youtube_effective = MediaSelection::for_youtube(&policy, &player, context.desktop);
    let effective_for = |item: &PlaylistItem| {
        if item.media_source.is_bilibili() {
            &effective
        } else {
            &youtube_effective
        }
    };
    let usable = policy.available_with(
        context.desktop && context.bbdown.is_some(),
        context.desktop && context.aria2().is_some(),
    ) && (!context.desktop
        || (player.usable()
            || policy.download_source == "downkyi" && player.details["hevc_supported"] == true));
    let youtube_usable = !context.desktop || player.usable();
    let usable_for = |item: &PlaylistItem| {
        if item.media_source.is_bilibili() {
            usable
        } else {
            youtube_usable
        }
    };
    let items: Vec<_> = snapshot
        .current_item
        .iter()
        .chain(snapshot.playlist.iter())
        .collect();
    content::schedule(
        context,
        &items,
        &cookie,
        policy.max_cache_items,
        snapshot
            .current_item
            .as_ref()
            .filter(|_| snapshot.current_item_started)
            .map(|i| i.id.as_str()),
    )?;
    catalog_append::flush(&context.directory)?;
    let eligible = |item: &PlaylistItem| {
        !content::unchecked(item)
            && item
                .content_block()
                .is_none_or(|reason| item.cache_status == "ready" && !reason.confirms_restriction())
    };
    // Do not resubmit on every progress/status observation. Failure stays failed
    // until explicit retry, avoiding an unbounded Bilibili request loop.
    let fingerprint = format!(
        "{}:{effective:?}:{youtube_effective:?}:{usable}:{youtube_usable}:{}",
        policy.snapshot(),
        items
            .iter()
            .map(|item| {
                format!(
                    "{}:{}:{}:{}",
                    item.id,
                    item.item_incarnation_id,
                    item.cache_status,
                    eligible(item)
                )
            })
            .collect::<Vec<_>>()
            .join("|")
    );
    if fingerprint == *last_fingerprint {
        return Ok(());
    }
    if usable || youtube_usable {
        let mut invalidated = false;
        for item in items
            .iter()
            .filter(|item| eligible(item) && usable_for(item))
        {
            let effective = effective_for(item);
            let ready = if item.cache_status == "ready" {
                match job(context, item, &cookie, &policy, effective) {
                    Ok(job) => crate::cache_runtime::existing_artifacts_ready(&job),
                    Err(error) => {
                        project_problem(item, &error.message, true)?;
                        invalidated = true;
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
                invalidated = true;
            } else if item.cache_status == "failed"
                && item.cache_message.starts_with("缓存不可用: ")
            {
                project_problem(item, "等待缓存", false)?;
                invalidated = true;
            }
        }
        if invalidated {
            last_fingerprint.clear();
            return Ok(());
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
    let going_on = |item: &PlaylistItem| {
        policy.max_cache_items > 0
            && (running.contains(&item.id) || item.cache_status == "downloading")
    };
    // The order holds only items that can run now. A failed
    // item stays failed until an explicit retry and an unusable one has no
    // downloader or decoder; both keep their window and retention slots but
    // are blocked, so nothing makes room for them. Items
    // resubmitted below (compatibility replacement) are unblocked again.
    let blocked =
        |item: &PlaylistItem| !eligible(item) || item.cache_status == "failed" || !usable_for(item);
    let plan_for = |unblocked: &[String]| {
        plan_cache_window(CachePlanRequest {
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
        })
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
        for item in items.iter().filter(|item| {
            eligible(item) && usable_for(item) && plan.desired_ids.contains(&item.id)
        }) {
            let effective = effective_for(item);
            let replace = selections
                .get(&item.id)
                .is_some_and(|(_, old, retained)| !retained || effective.requires_replacement(old));
            if replace {
                execute_cache_runtime(CacheRuntimeCommand::Retry {
                    job: job(context, item, &cookie, &policy, effective)?,
                    urgent: false,
                })
                .map_err(cache_error)?;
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
    let jobs = items
        .iter()
        .filter(|item| {
            eligible(item)
                && usable_for(item)
                && (plan.desired_ids.contains(&item.id) || running.contains(&item.id))
                && (item.cache_status != "failed" || replaced.contains(&item.id))
        })
        .map(|item| job(context, item, &cookie, &policy, effective_for(item)))
        .collect::<Result<Vec<_>, _>>()?;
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
        for item in items
            .iter()
            .take(policy.max_cache_items)
            .filter(|item| eligible(item) && !usable_for(item) && item.cache_status != "ready")
        {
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
    let cleared = with_app(|app| {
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
            cleared += 1;
        }
        Ok(cleared)
    })?;
    context.stats.display.clear(&context.cache_root);
    super::maintenance::collect(&context.cache_root, false)
        .map_err(|e| ApiError::io("cache_storage", "无法清理缓存", e))?;
    Ok(cleared)
}

// Song logs stay for the whole Host run, including songs that already left the
// queue, so failed or slow downloads can still be diagnosed. Only shutdown
// clears them.
fn visit_song_logs(
    directory: &Path,
    mut visit: impl FnMut(&Path, &str) -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    let root = directory.join("logs");
    for folder in std::iter::once(root.clone())
        .chain(["native", "bbdown", "downkyi"].map(|source| root.join(source)))
    {
        match std::fs::symlink_metadata(&folder) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Ok(()),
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

pub(super) fn clear_song_logs(directory: &Path) -> Result<(), ApiError> {
    visit_song_logs(directory, |path, _| {
        std::fs::remove_file(path).map_err(|_| ApiError::new(503, "cache_log", "无法清理缓存日志"))
    })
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
    if !["native", "bbdown", "downkyi"].contains(&source) {
        return Err(ApiError::invalid("缓存下载源无效"));
    }
    let root = directory.join("logs").join(source);
    std::fs::create_dir_all(&root)
        .map_err(|_| ApiError::new(503, "cache_log", "无法创建缓存日志目录"))?;
    Ok(root.join(format!("{item_id}.log")))
}

fn job(
    context: &HostContext,
    item: &PlaylistItem,
    cookie: &str,
    policy: &CachePolicy,
    effective: &MediaSelection,
) -> Result<CacheJobSpec, ApiError> {
    let source = if item.media_source.is_bilibili() {
        policy.download_source.as_str()
    } else {
        "native"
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
    crate::cache_runtime::orchestration::build_job(
        item,
        crate::cache_runtime::orchestration::JobInputs {
            cache_root: context.cache_root.clone(),
            log_file: item_log_path(&context.directory, source, &item.id)?,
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
    .map_err(cache_error)
}

pub(super) fn supplement(
    context: &HostContext,
    item: &PlaylistItem,
    cookie: &str,
    page: u32,
) -> Result<(), ApiError> {
    content::manual(context, item, cookie)?;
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
    content::manual(context, item, cookie)?;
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
            .ok_or_else(|| ApiError::new(409, "stale_item", "此歌曲已更换"))?;
        crate::cache_runtime::orchestration::validate_manual_retry(
            &items[position].cache_status,
            force,
            position < policy.max_cache_items,
        )
        .map_err(|error| ApiError::new(409, &error.kind, error.message))?;
        Ok((
            app.native().cache_policy.clone(),
            app.native().player_media.clone(),
            app.native().cast.connected,
        ))
    })?;
    if item.media_source.is_bilibili()
        && let Some(message) =
            crate::desktop_login::download_login_error(&policy.download_source, cookie)
    {
        crate::cache_runtime::append_log(
            &item_log_path(&context.directory, &policy.download_source, &item.id)?,
            &format!("download_login_required source={}", policy.download_source),
        );
        return Err(ApiError::new(403, "download_login_required", message));
    }
    if item.media_source.is_bilibili()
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
            || item.media_source.is_bilibili()
                && policy.download_source == "downkyi"
                && player.details["hevc_supported"] == true)
    {
        return Err(ApiError::new(
            501,
            "player_media_unavailable",
            "Host player reports no AVC decode support; this media backend requires AVC",
        ));
    }
    let effective = if item.media_source.is_bilibili() {
        MediaSelection::for_output(&policy, &player, context.desktop, cast_avc)
    } else {
        MediaSelection::for_youtube(&policy, &player, context.desktop)
    };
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
                let item = serde_json::from_value(json!({"content":{"checked":true,"interactive":false,"code":null,"official_url":""},"id":id,"original_url":"https://example.test/song","resolved_url":"https://example.test/song","bvid":"BV1xx411c7mD","aid":1,"cid":index+1,"title":"Song","part_title":"P1","display_title":"Song","cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[index+1],"selected_durations":[120],"selected_parts":["P1"],"available_pages":[1],"available_cids":[index+1],"available_durations":[120],"available_parts":["P1"]})).map_err(fixture_error)?;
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
    fn content_gate_legacy_artifacts_and_history() {
        use crate::app_state::{AppStateRequest, ContentCheck};
        let _guard = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let context = ready_fixture(4);
        let before = with_app(|app| app.native_core_snapshot()).unwrap();
        let all: Vec<_> = before.current_item.iter().chain(&before.playlist).collect();
        with_app(|app| {
            app.native_execute(AppStateRequest::MarkCurrentItemStarted {
                schema_version: 1,
                item_id: all[0].id.clone(),
                now: 5.,
            })?;
            for (index, item) in all.iter().enumerate() {
                let check = match index {
                    0 | 1 => ContentCheck {
                        checked: true,
                        code: Some("content_paid".into()),
                        ..Default::default()
                    },
                    2 => ContentCheck::default(),
                    _ => ContentCheck {
                        checked: true,
                        ..Default::default()
                    },
                };
                content::apply_check(app, item, check)?;
            }
            Ok(())
        })
        .unwrap();
        maintenance::collect(&context.cache_root, false).unwrap();
        let after = with_app(|app| app.native_core_snapshot()).unwrap();
        assert_eq!(after.playlist.len(), 3);
        assert_eq!(after.playlist[0].cache_status, "failed");
        let rejected = &after.playlist[0];
        assert_eq!(
            retry(&context, rejected, "", true).unwrap_err().code,
            "content_paid"
        );
        assert_eq!(
            supplement(&context, rejected, "", 2).unwrap_err().code,
            "content_paid"
        );
        assert_eq!(after.history, before.history);
        for (index, item) in all.iter().enumerate() {
            assert_eq!(
                context.cache_root.join(&item.video_relative_path).exists(),
                index != 1
            );
        }
        with_app(|app| {
            app.native_execute(AppStateRequest::RemoveItem {
                schema_version: 1,
                item_id: all[0].id.clone(),
                expected_queue_version: None,
                reset_av_delay: false,
                now: 8.,
            })?;
            Ok(())
        })
        .unwrap();
        maintenance::collect(&context.cache_root, false).unwrap();
        assert!(
            !context
                .cache_root
                .join(&all[0].video_relative_path)
                .exists()
        );
        with_app(|app| {
            app.native_retire_cache();
            Ok(())
        })
        .unwrap();
        maintenance::collect(&context.cache_root, false).unwrap();
        with_app(|app| {
            app.execute(AppStateRequest::Shutdown { schema_version: 1 });
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(context.directory).unwrap();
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
        add_fixture_items(items, true)
    }
    fn add_fixture_items(items: &[(&str, u64)], checked: bool) -> Result<(), ApiError> {
        use crate::app_state::AppStateRequest;
        with_app(|app| {
            for (id, cid) in items {
                let item = serde_json::from_value(json!({"content":{"checked":true,"interactive":false,"code":null,"official_url":""},"id":id,"original_url":"https://example.test/song","resolved_url":"https://example.test/song","bvid":"BV1xx411c7mD","aid":1,"cid":cid,"title":"Song","part_title":"P1","display_title":"Song","cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[cid],"selected_durations":[120],"selected_parts":["P1"],"available_pages":[1],"available_cids":[cid],"available_durations":[120],"available_parts":["P1"]})).map_err(fixture_error)?;
                let mut item: PlaylistItem = item;
                if !checked {
                    item.content = None;
                }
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

    fn pump_until(
        context: &HostContext,
        id: &str,
        done: impl Fn(&PlaylistItem) -> bool,
    ) -> PlaylistItem {
        let mut selections = HashMap::new();
        let mut fingerprint = String::new();
        for _ in 0..200 {
            tick(context, &mut fingerprint, &mut selections).unwrap();
            let item = host_item(id).unwrap();
            if done(&item) {
                return item;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let item = host_item(id).unwrap();
        panic!("{}: {}", item.cache_status, item.cache_message);
    }

    #[test]
    fn content_gate_review_force_failure_can_really_download_again() {
        use download_hook::Outcome;
        let calls = std::sync::atomic::AtomicUsize::new(0);
        host_scenario(
            move |download| match calls.fetch_add(1, Ordering::Relaxed) {
                0 => Outcome::Ready,
                1 => Outcome::Rejected("content_youtube_restricted"),
                _ => {
                    std::thread::sleep(Duration::from_millis(50));
                    if download.cancel.load(Ordering::Acquire) {
                        Outcome::Cancelled
                    } else {
                        Outcome::Ready
                    }
                }
            },
            |context| {
                add_host_items(&[("force", 11)]).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                let ready = pump_until(context, "force", |item| item.cache_status == "ready");
                retry(context, &ready, "", true).unwrap();
                assert!(host_item("force").unwrap().artifact_set_id.is_empty());
                let failed = pump_until(context, "force", |item| item.cache_status == "failed");
                assert_eq!(
                    failed.content_block().unwrap().code(),
                    "content_youtube_restricted"
                );
                retry(context, &failed, "", false).unwrap();
                let recovered = pump_until(context, "force", |item| item.cache_status == "ready");
                assert_ne!(ready.artifact_set_id, recovered.artifact_set_id);
                assert!(recovered.content_block().is_none());
            },
        );
    }

    #[test]
    fn content_gate_review_cached_song_survives_transient_failures_and_restarts() {
        use crate::app_state::AppStateRequest;
        use download_hook::Outcome;
        let calls = std::sync::atomic::AtomicUsize::new(0);
        host_scenario(
            move |_| match calls.fetch_add(1, Ordering::Relaxed) {
                1 => Outcome::Rejected("network"),
                2 => Outcome::Rejected("risk_control"),
                4 => Outcome::Rejected("content_no_media"),
                5 => Outcome::Rejected("network"),
                3 => Outcome::Rejected(
                    bilikara_rust::content_gate::playback(true, Some(180.), [30.])
                        .unwrap_err()
                        .code(),
                ),
                _ => Outcome::Ready,
            },
            |context| {
                context.desktop = true;
                add_host_items(&[("song", 11)]).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                let ready = pump_until(context, "song", |item| item.cache_status == "ready");
                let check = || {
                    let item = host_item("song").unwrap();
                    assert_eq!(item.cache_status, "ready", "{}", item.cache_message);
                    assert_eq!(item.artifact_set_id, ready.artifact_set_id);
                    assert_eq!(
                        std::fs::read(context.cache_root.join(&item.video_relative_path)).unwrap(),
                        b"hook video"
                    );
                    assert_eq!(
                        std::fs::read(
                            context
                                .cache_root
                                .join(&item.artifact_relative_directory)
                                .join("audio-p1.m4a")
                        )
                        .unwrap(),
                        b"hook audio"
                    );
                };
                for reason in ["network", "risk_control", "content_duration_mismatch"] {
                    let spec = with_app(|app| {
                        let policy = app.native().cache_policy.clone();
                        let selection =
                            MediaSelection::new(&policy, &app.native().player_media, true);
                        job(context, &ready, "", &policy, &selection)
                    })
                    .unwrap();
                    execute_cache_runtime(CacheRuntimeCommand::Retry {
                        job: spec,
                        urgent: false,
                    })
                    .unwrap();
                    pump_until(context, "song", |item| {
                        item.cache_message.contains(reason) || item.cache_status == "failed"
                    });
                    check();
                }
                let mut selections = HashMap::new();
                let mut fingerprint = String::new();
                tick(context, &mut fingerprint, &mut selections).unwrap();
                for decoder in [false, true] {
                    with_app(|app| {
                        if decoder {
                            app.native().player_media.avc_quality_cap = "360P 流畅".into();
                        } else {
                            app.native().cache_policy.video_quality = "720P 高清".into();
                        }
                        Ok(())
                    })
                    .unwrap();
                    tick(context, &mut fingerprint, &mut selections).unwrap();
                    if decoder {
                        pump_until(context, "song", |item| {
                            item.cache_message == "content_no_media"
                        });
                    }
                    check();
                }
                execute_cache_runtime(CacheRuntimeCommand::Shutdown {}).unwrap();
                let song = host_item("song").unwrap();
                let seed = serde_json::from_value(json!({
                    "current_item":song,"session_users":["Alice"],
                    "session_started_at":1,"session_played_file":"test.json","updated_at":1
                }))
                .unwrap();
                let seed = crate::app_state::prepare_import(seed).unwrap();
                with_app(|app| {
                    app.native_retire_cache();
                    Ok(())
                })
                .unwrap();
                super::super::maintenance::collect(&context.cache_root, false).unwrap();
                with_app(|app| {
                    app.execute(AppStateRequest::Shutdown { schema_version: 1 });
                    app.native_execute(AppStateRequest::Initialize {
                        schema_version: 1,
                        state: Box::new(seed),
                    })?;
                    app.open_artifact_lifetime(&context.cache_root)
                        .map_err(fixture_error)?;
                    Ok(())
                })
                .unwrap();
                let restored = host_item("song").unwrap();
                assert_eq!(restored.selected_pages, ready.selected_pages);
                assert_eq!(restored.cache_status, "pending");
                assert!(
                    restored.content_block().is_none() && restored.video_relative_path.is_empty()
                );
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                let offline = pump_until(context, "song", |item| item.cache_status == "failed");
                assert!(offline.content_block().is_none());
                assert!(offline.cache_message.contains("network"));
                retry(context, &offline, "", false).unwrap();
                let new = pump_until(context, "song", |item| item.cache_status == "ready");
                assert_ne!(new.artifact_set_id, ready.artifact_set_id);
                assert!(context.cache_root.join(new.video_relative_path).is_file());
            },
        );
    }

    #[test]
    fn content_gate_recheck_flush_keeps_uncertain_failures_until_retry() {
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                add_host_items(&[("retry", 11), ("blocked", 12)]).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                for (id, code) in [
                    ("retry", "content_duration_mismatch"),
                    ("blocked", "content_paid"),
                ] {
                    let item = host_item(id).unwrap();
                    with_app(|app| {
                        app.native().upload.permit.store(false, Ordering::Release);
                        catalog_append::defer(app, id)?;
                        content::apply_check(
                            app,
                            &item,
                            crate::app_state::ContentCheck {
                                checked: true,
                                code: Some(code.into()),
                                ..Default::default()
                            },
                        )
                    })
                    .unwrap();
                }
                catalog_append::flush(&context.directory).unwrap();
                let pending = || with_app(|app| Ok(app.native().pending_appends.clone())).unwrap();
                let item = host_item("retry").unwrap();
                assert_eq!(
                    pending(),
                    [item.item_incarnation_id.clone()].into_iter().collect()
                );
                retry(context, &item, "", false).unwrap();
                pump_until(context, "retry", |i| i.cache_status == "ready");
                catalog_append::flush(&context.directory).unwrap();
                assert!(pending().is_empty());
            },
        );
    }

    #[test]
    fn content_gate_recheck_unavailable_waits_for_manual_retry() {
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                add_fixture_items(&[("gone", 11)], false).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                with_app(|app| {
                    app.native().lookup_fixture = Some(|| {
                        let deleted = crate::bilibili_service::ensure_api_success(
                            &json!({"code":-404,"message":"啥都木有","ttl":1}),
                            "lookup",
                        )
                        .unwrap_err();
                        Err(crate::native_video::network_error(deleted))
                    });
                    Ok(())
                })
                .unwrap();
                tick_lookups(context, 2);
                let item = host_item("gone").unwrap();
                assert_eq!(item.cache_status, "failed");
                assert_eq!(item.cache_message, "video_unavailable");
                assert!(item.content_block().is_none());
                with_app(|app| {
                    assert!(app.native().content_retries.is_empty());
                    app.native().lookup_fixture = Some(|| {
                        Ok(crate::app_state::ContentCheck {
                            checked: true,
                            ..Default::default()
                        })
                    });
                    Ok(())
                })
                .unwrap();
                tick_lookups(context, 3);
                assert!(content::unchecked(&host_item("gone").unwrap()));
                retry(context, &item, "", false).unwrap();
                let ready = pump_until(context, "gone", |i| i.cache_status == "ready");
                assert_ne!(ready.cache_message, "video_unavailable");
            },
        );
    }

    #[test]
    fn content_gate_recheck_unavailable_preserves_ready_artifacts() {
        use crate::app_state::{AppStateRequest, PlaylistItemPatch};
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                add_host_items(&[("ready", 11)]).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                let ready = pump_until(context, "ready", |i| i.cache_status == "ready");
                with_app(|app| {
                    app.native_execute(AppStateRequest::UpdateItem {
                        schema_version: 1,
                        item_id: ready.id.clone(),
                        persist_backup: true,
                        now: now(),
                        changes: PlaylistItemPatch {
                            content: Some(Default::default()),
                            ..Default::default()
                        },
                    })?;
                    app.native().lookup_fixture = Some(|| Err(offline("unavailable")));
                    Ok(())
                })
                .unwrap();
                tick_lookups(context, 2);
                let item = host_item("ready").unwrap();
                assert_eq!(item.cache_status, "ready");
                assert_eq!(item.cache_message, "video_unavailable");
                assert_eq!(item.artifact_set_id, ready.artifact_set_id);
                assert_eq!(
                    std::fs::read(context.cache_root.join(&item.video_relative_path)).unwrap(),
                    b"hook video"
                );
                assert!(item.content_block().is_none());
                let error = retry(context, &item, "", true).unwrap_err();
                assert_eq!(error.status, 400);
                assert_eq!(error.code, "video_unavailable");
                assert_eq!(
                    host_item("ready").unwrap().artifact_set_id,
                    ready.artifact_set_id
                );
            },
        );
    }

    #[test]
    fn content_gate_recheck_temporary_lookup_failure_is_visible() {
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                add_fixture_items(&[("offline", 11)], false).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                with_app(|app| {
                    app.native().lookup_fixture = Some(|| Err(offline("network")));
                    Ok(())
                })
                .unwrap();
                tick_lookups(context, 2);
                let item = host_item("offline").unwrap();
                assert_eq!(item.cache_status, "pending");
                assert_eq!(item.cache_message, "video_check_deferred");
                assert!(item.content_block().is_none());
                let error = retry(context, &item, "", false).unwrap_err();
                assert_eq!(error.status, 503);
                assert_eq!(error.code, "video_check_deferred");
            },
        );
    }

    #[test]
    fn content_gate_review_flush_waits_for_ready() {
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                add_host_items(&[("song", 11)]).unwrap();
                with_app(|app| {
                    catalog_append::defer(app, "song")?;
                    // A mutated flush must not be able to reach a real transport.
                    app.native().upload.permit.store(false, Ordering::Release);
                    Ok(())
                })
                .unwrap();
                catalog_append::flush(&context.directory).unwrap();
                let pending = || with_app(|app| Ok(app.native().pending_appends.len())).unwrap();
                assert_eq!(pending(), 1);
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                pump_until(context, "song", |item| item.cache_status == "ready");
                assert_eq!(pending(), 0);
            },
        );
    }

    fn offline(code: &str) -> crate::native_video::NativeVideoError {
        crate::native_video::NativeVideoError {
            code: code.into(),
            message: "offline".into(),
            binding: None,
            official_url: None,
            missing_bvid: None,
        }
    }
    fn tick_lookups(context: &HostContext, rounds: usize) {
        let mut selections = HashMap::new();
        let mut fingerprint = String::new();
        for _ in 0..rounds {
            tick(context, &mut fingerprint, &mut selections).unwrap();
            for worker in context.workers.lock().unwrap().drain(..) {
                worker.join().unwrap();
            }
        }
    }

    #[test]
    fn content_gate_review_risk_stops_batch_and_unchecked_never_downloads() {
        use std::sync::atomic::AtomicUsize;
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let transfers = Arc::new(AtomicUsize::new(0));
        let count = transfers.clone();
        host_scenario(
            move |_| {
                count.fetch_add(1, Ordering::Relaxed);
                download_hook::Outcome::Ready
            },
            |context| {
                add_fixture_items(&[("a", 1), ("b", 2), ("c", 3)], false).unwrap();
                with_app(|app| {
                    app.native().lookup_fixture = Some(|| {
                        CALLS.fetch_add(1, Ordering::Relaxed);
                        Err(offline("risk_control"))
                    });
                    Ok(())
                })
                .unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                tick_lookups(context, 6);
                assert_eq!(transfers.load(Ordering::Relaxed), 0);
                assert_eq!(CALLS.load(Ordering::Relaxed), 1);
            },
        );
    }

    #[test]
    fn content_gate_review_retry_survives_host_sync() {
        use crate::cache_runtime::download_hook::Outcome;
        host_scenario(
            |download| {
                std::thread::sleep(Duration::from_millis(50));
                if download.cancel.load(Ordering::Acquire) {
                    Outcome::Cancelled
                } else {
                    Outcome::Ready
                }
            },
            |context| {
                add_host_items(&[("retry", 11)]).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                let item = host_item("retry").unwrap();
                with_app(|app| {
                    content::apply_check(
                        app,
                        &item,
                        crate::app_state::ContentCheck {
                            checked: true,
                            code: Some("content_no_media".into()),
                            ..Default::default()
                        },
                    )
                })
                .unwrap();
                retry(context, &host_item("retry").unwrap(), "", false).unwrap();
                let item = pump_until(context, "retry", |item| item.cache_status == "ready");
                assert!(item.content_block().is_none());
            },
        );
    }

    #[test]
    fn content_gate_review_season_diagnostic_is_not_a_block() {
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |_| {
                let check = crate::native_video::check_metadata(
                    &json!({"is_chargeable_season":true,"is_upower_exclusive":false,"rights":{"pay":0}}),
                );
                assert!(check.checked && check.code.is_none());
                assert!(
                    with_app(|app| Ok(app.native_diagnostics()))
                        .unwrap()
                        .to_string()
                        .contains("is_chargeable_season")
                );
            },
        );
    }

    #[test]
    fn content_gate_waiting_song_never_inherits_another_refusal() {
        fn wait_until(ready: impl Fn() -> bool) {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !ready() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "lookup synchronization timed out"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                add_fixture_items(&[("paid", 1), ("normal", 2)], false).unwrap();
                let paid = host_item("paid").unwrap();
                let normal = host_item("normal").unwrap();
                with_app(|app| {
                    app.native().content_pause =
                        Some(std::time::Instant::now() + Duration::from_secs(60));
                    app.native().lookup_fixture = Some(|| {
                        let id = host_item("paid").unwrap().item_incarnation_id;
                        let paid =
                            with_app(|app| Ok(app.native().content_checking.as_ref() == Some(&id)))
                                .unwrap();
                        if paid {
                            wait_until(|| {
                                with_app(|app| Ok(!app.native().content_waiters.is_empty()))
                                    .unwrap()
                            });
                        }
                        Ok(crate::app_state::ContentCheck {
                            checked: true,
                            code: paid.then(|| "content_paid".into()),
                            ..Default::default()
                        })
                    });
                    Ok(())
                })
                .unwrap();
                let context: &HostContext = context;
                std::thread::scope(|scope| {
                    let first = scope.spawn(|| content::manual(context, &paid, ""));
                    wait_until(|| {
                        with_app(|app| Ok(app.native().content_checking.is_some())).unwrap()
                    });
                    let second = content::manual(context, &normal, "");
                    let error = first.join().unwrap().unwrap_err();
                    assert_eq!(error.code, "content_paid");
                    assert!(
                        error.extra["official_url"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty())
                    );
                    second.unwrap();
                });
                let normal = host_item("normal").unwrap();
                assert!(!content::unchecked(&normal));
                assert!(normal.content_block().is_none());
            },
        );
    }

    #[test]
    fn content_gate_review_manual_retry_joins_lookup() {
        use std::sync::atomic::AtomicUsize;
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn await_join() {
            CALLS.fetch_add(1, Ordering::Relaxed);
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while with_app(|app| Ok(app.native().content_waiters.is_empty())).unwrap() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "manual retry did not join the active check"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                add_fixture_items(&[("joining", 11)], false).unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                with_app(|app| {
                    app.native().lookup_fixture = Some(|| {
                        await_join();
                        Ok(crate::app_state::ContentCheck {
                            checked: true,
                            ..Default::default()
                        })
                    });
                    Ok(())
                })
                .unwrap();
                let item = host_item("joining").unwrap();
                tick(context, &mut String::new(), &mut HashMap::new()).unwrap();
                let outcome = retry(context, &item, "", false);
                for worker in context.workers.lock().unwrap().drain(..) {
                    worker.join().unwrap();
                }
                outcome.unwrap();
                pump_until(context, "joining", |item| item.cache_status == "ready");
                assert_eq!(CALLS.load(Ordering::Relaxed), 1);

                add_fixture_items(&[("refused", 12)], false).unwrap();
                with_app(|app| {
                    app.native().lookup_fixture = Some(|| {
                        await_join();
                        Ok(crate::app_state::ContentCheck {
                            checked: true,
                            code: Some("content_paid".into()),
                            ..Default::default()
                        })
                    });
                    Ok(())
                })
                .unwrap();
                let item = host_item("refused").unwrap();
                tick(context, &mut String::new(), &mut HashMap::new()).unwrap();
                let refused = retry(context, &item, "", false).unwrap_err();
                for worker in context.workers.lock().unwrap().drain(..) {
                    worker.join().unwrap();
                }
                assert_eq!(refused.code, "content_paid");
                assert_eq!(host_item("refused").unwrap().cache_status, "failed");
                assert_eq!(CALLS.load(Ordering::Relaxed), 2);
            },
        );
    }

    #[test]
    fn content_gate_review_window_bounds_offline_lookups() {
        use std::sync::atomic::AtomicUsize;
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        host_scenario(
            |_| download_hook::Outcome::Ready,
            |context| {
                let ids: Vec<_> = (1..=20).map(|n| n.to_string()).collect();
                add_fixture_items(
                    &ids.iter()
                        .map(|id| (id.as_str(), id.parse().unwrap()))
                        .collect::<Vec<_>>(),
                    false,
                )
                .unwrap();
                with_app(|app| {
                    app.native().cache_policy.max_cache_items = 3;
                    app.native().lookup_fixture = Some(|| {
                        CALLS.fetch_add(1, Ordering::Relaxed);
                        Err(offline("network"))
                    });
                    Ok(())
                })
                .unwrap();
                execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
                tick_lookups(context, 21);
                assert_eq!(CALLS.load(Ordering::Relaxed), 3);
                assert!(host_item("4").unwrap().content.is_none());
                assert_eq!(host_item("1").unwrap().cache_status, "pending");
                with_app(|app| {
                    for id in ["1", "2", "3"] {
                        app.native_execute(crate::app_state::AppStateRequest::RemoveItem {
                            schema_version: 1,
                            item_id: id.into(),
                            expected_queue_version: None,
                            reset_av_delay: false,
                            now: 8.,
                        })?;
                    }
                    assert_eq!(app.native_core_snapshot()?.current_item.unwrap().id, "4");
                    Ok(())
                })
                .unwrap();
                tick_lookups(context, 4);
                assert_eq!(CALLS.load(Ordering::Relaxed), 6);
                assert_eq!(host_item("4").unwrap().cache_status, "pending");
                with_app(|app| {
                    app.native().lookup_fixture = Some(|| {
                        Ok(crate::app_state::ContentCheck {
                            checked: true,
                            ..Default::default()
                        })
                    });
                    Ok(())
                })
                .unwrap();
                with_app(|app| {
                    let retries = &mut app.native().content_retries;
                    assert_eq!(retries.len(), 3);
                    for (due, delay) in retries.values_mut() {
                        assert_eq!(*delay, crate::cache_runtime::TRACK_RETRY_DELAY);
                        *due = std::time::Instant::now();
                    }
                    Ok(())
                })
                .unwrap();
                tick_lookups(context, 4);
                pump_until(context, "4", |i| i.cache_status == "ready");
                assert!(host_item("7").unwrap().content.is_none());
                with_app(|app| {
                    app.native().cache_policy.max_cache_items = 4;
                    Ok(())
                })
                .unwrap();
                tick_lookups(context, 2);
                pump_until(context, "7", |i| i.cache_status == "ready");
            },
        );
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
        for source in ["native", "bbdown", "downkyi"] {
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
        for source in ["native", "bbdown", "downkyi"] {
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
