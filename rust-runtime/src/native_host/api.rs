// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::{
    AppStateRequest,
    native_session::{positive, text},
};
use crate::native_video::{NativeVideoRequest, fetch_native_video};

pub(super) fn video_error(error: crate::native_video::NativeVideoError) -> ApiError {
    let mut api = ApiError::new(
        if error.binding.is_some() { 409 } else { 400 },
        &error.code,
        error.message,
    );
    if let Some(binding) = error.binding {
        api.extra = json!({"binding":binding});
    }
    api
}

pub(super) fn dispatch(
    context: &Arc<HostContext>,
    identity: &Identity,
    host: bool,
    method: &Method,
    path: &str,
    query: &str,
    body: Value,
) -> Result<Value, ApiError> {
    with_app(|app| app.native_authorize(identity, false))?;
    if method == Method::POST && path == "/api/host/remote-mode" {
        return with_app(|app| app.native_remote_mode(identity, &body));
    }
    // Renderer suspension does not drop or acknowledge queued controls. Reject
    // new playback/output mutations through the ordinary API error contract.
    if method == Method::POST
        && (path.starts_with("/api/player/")
            || path.starts_with("/api/cast/")
            || path.starts_with("/api/purek/")
            || path == "/api/playlist/play-now")
        && ![
            "/api/player/status",
            "/api/player/diagnostic",
            "/api/player/control-ack",
            "/api/player/retire-program",
            "/api/cast/overlay",
        ]
        .contains(&path)
    {
        with_app(|app| app.native_remote_mode_guard())?;
    }
    if path == "/api/network/same-ssid/detect" {
        with_app(|app| app.native_authorize(identity, true))?;
        if method != Method::POST || !body.as_object().is_some_and(serde_json::Map::is_empty) {
            return Err(ApiError::new(
                400,
                "invalid",
                "Expected an empty detection request",
            ));
        }
        return network_switch::detect(context);
    }
    if matches!(path, "/api/network/refresh" | "/api/network/settings") {
        with_app(|app| app.native_authorize(identity, true))?;
        if method != Method::POST {
            return Err(unavailable());
        }
        return if path == "/api/network/settings" {
            network::settings(context, body)
        } else {
            if !body.as_object().is_some_and(serde_json::Map::is_empty) {
                return Err(ApiError::invalid("Expected an empty refresh request"));
            }
            Ok(json!(network::refresh_now(
                context,
                network::RefreshReason::Manual
            )?))
        };
    }
    if path == "/api/catalog/upload" {
        return with_app(|app| {
            app.native_authorize(identity, true)?;
            catalog_upload::route(app.native(), &context.directory, method, &body)
        });
    }
    if path == "/api/catalog/contributor-key" {
        return with_app(|app| {
            app.native_authorize(identity, true)?;
            contributor_key::settings(&context.directory, method, &body)
        });
    }
    if path == "/api/user-sync" {
        return user_sync::route(context, identity, method, &body);
    }
    if path == "/api/diagnostics/network" {
        return match *method {
            Method::GET => with_app(|app| {
                app.native_authorize(identity, true)?;
                Ok(network_diagnostics::read(app.native()))
            }),
            Method::POST => network_diagnostics::change(context, identity, &body),
            _ => Err(unavailable()),
        };
    }
    if path == "/api/diagnostics/network/channel" && *method == Method::POST {
        return network_diagnostics::channel(identity, &body);
    }
    if path == "/api/ktv/internet-events" && method == Method::GET {
        return with_app(|app| {
            app.native_authorize(identity, true)?;
            Ok(purek::assistance::internet_events(app))
        });
    }
    if path == "/api/ktv/host" {
        with_app(|app| app.native_authorize(identity, true))?;
        return purek::assistance::host_route(context, identity, method, &body);
    }
    if path == "/api/ktv/away" && method == Method::POST {
        if host {
            return Err(ApiError::new(
                403,
                "ktv_remote_only",
                "Use a Remote connection",
            ));
        }
        return with_app(|app| purek::assistance::report_away(app, identity, &body));
    }
    if path == "/api/ktv/remote" && method == Method::POST {
        if host {
            return Err(ApiError::new(
                403,
                "ktv_remote_only",
                "Use a Remote connection",
            ));
        }
        return purek::assistance::lan_route(context, identity, &body);
    }
    if path == "/api/player/output-preview" && matches!(*method, Method::GET | Method::POST) {
        return native_output::preview::endpoint(
            identity,
            (*method == Method::POST).then_some(&body),
        );
    }
    if path.starts_with("/api/purek/") {
        with_app(|app| app.native_authorize(identity, true))?;
        return purek::route(context, method, path, &body);
    }
    if path == "/api/cast/classify-qr" && method == Method::POST {
        with_app(|app| app.native_authorize(identity, true))?;
        let origin = body["origin"]
            .as_str()
            .filter(|s| s.len() <= 4096)
            .ok_or_else(|| ApiError::invalid("QR origin required"))?;
        return Ok(
            json!({"code": crate::dlna::purek::qr::cast_qr_vendor(origin).map(|v| v.error_code())}),
        );
    }
    if path.starts_with("/api/cast/") {
        return cast_session::route(context, identity, method, path, &body);
    }
    if context.desktop {
        if path.starts_with("/api/app/") {
            with_app(|app| app.native_authorize(identity, true))?;
        }
        if method == Method::GET && path == "/api/app/update/status" {
            return updates::desktop_status(identity);
        }
        // Public Host routes expose checks/status. Install/cancel/activation
        // require the shell capability in the HTTP owner before dispatch.
        let admitted = matches!(path, "/api/app/update/status" | "/api/app/update/check");
        if path.starts_with("/api/app/") && !admitted {
            return Err(desktop::unavailable());
        }
    }
    if method == Method::GET {
        // Authenticated LAN devices can share the same invitation they used
        // to join. This is not a public snapshot or Internet protocol route.
        if path == "/api/remote-access" {
            return with_app(|app| Ok(app.native().remote_access.clone()));
        }
        if path == "/api/internet-remote/state" {
            return internet::route(context, identity, path, &body);
        }
        if path == "/api/ui-language" {
            return preferences::language(context, identity, None);
        }
        if path == "/api/playlist/export-data" {
            return exports::snapshot(identity, query);
        }
        if path == "/api/stats/summary" {
            return stats::http(context, identity, query);
        }
        if path == "/api/played-sessions" {
            return exports::sessions(identity);
        }
        if matches!(
            path,
            "/api/catalog/search"
                | "/api/lark/search"
                | "/api/d1/browse"
                | "/api/d1/category-browse"
        ) {
            return catalog::read(context, path, query);
        }
        if path.starts_with("/api/gatcha/") {
            return library::read(context, identity, path, query);
        }
        if path == "/api/diagnostics/native" && host {
            let snapshot = with_app(|app| Ok(app.native_diagnostic_snapshot()))?;
            return Ok(snapshot.render(true).0);
        }
        return with_app(|app| match path {
            "/api/state" => app.native_snapshot_for_client(host, identity),
            "/api/remote/past-names" => Ok(app.remote_past_names()),
            "/api/remote-identity" => app.native_identity(identity),
            _ => Err(unavailable()),
        });
    }
    if method != Method::POST {
        return Err(ApiError::new(405, "method", "此接口需要 POST"));
    }
    if path == "/api/stats/song-display" {
        return stats::scoped::display::http(context, identity, query, body);
    }
    if !body.is_object() {
        return Err(ApiError::invalid("请求必须为 JSON 对象"));
    }
    if path.starts_with("/api/announcements/") {
        return announcements::route(context, identity, path, &body);
    }
    if admin::handles(path) {
        return admin::route(context, identity, path, &body);
    }
    if path == "/api/player/automatic-volume" {
        return automatic_volume::command(identity, &body);
    }
    if path == "/api/session/startup-choice" {
        return with_app(|app| {
            app.native_authorize(identity, true)?;
            let continue_previous = match body["choice"].as_str() {
                Some("continue") => true,
                Some("new") => false,
                _ => return Err(ApiError::invalid("请选择继续上一场或开启新一场")),
            };
            let now = now();
            let archived = !continue_previous && app.native_session_choice_pending();
            app.native_execute(AppStateRequest::ResolveNativeSession {
                schema_version: 1,
                continue_previous,
                new_session: crate::app_state::SessionArchiveSeed {
                    file_name: format!("played-native-{}.json", (now * 1000.0) as u64),
                    session_started_at: now,
                    items: Vec::new(),
                },
                now,
            })?;
            if archived && app.sync_store()?.enabled() {
                user_sync::archived(context, app.sync_store()?.generation)?;
            }
            app.native_snapshot(true)
        });
    }
    if path == "/api/ui-language" {
        return preferences::language(context, identity, Some(&body));
    }
    if context.desktop && path == "/api/client/media-capabilities" {
        return with_app(|app| app.native_media_capabilities(identity, &body));
    }
    if with_app(|app| Ok(app.native_session_choice_pending()))? {
        return Err(ApiError::new(
            409,
            "session_choice_pending",
            "请先在 Host 选择继续上一场或开启新一场",
        ));
    }
    if matches!(
        path,
        "/api/cache-downloader/status" | "/api/cache-downloader/prepare"
    ) {
        with_app(|app| app.native_authorize(identity, true))?;
        if matches!(body["download_source"].as_str(), Some("yt-dlp" | "ytdlp")) {
            if path.ends_with("/prepare") {
                return Err(ApiError::new(
                    501,
                    "cache_source_unavailable",
                    "yt-dlp 接口保留，当前版本暂不启用",
                ));
            }
            return Ok(
                json!({"download_source":"ytdlp","tool":"yt-dlp","ready":false,"enabled":false,"state":"disabled","auto_prepare_supported":false,"message":"yt-dlp 接口保留，当前版本暂不启用"}),
            );
        }
        if body.as_object().is_none_or(|v| v.len() != 1) || body["download_source"] != "downkyi" {
            return Err(ApiError::invalid("Only a source choice is accepted"));
        }
        let install = path.ends_with("/prepare");
        let ready = context.prepare_aria2(install);
        return Ok(match ready {
            Ok(()) => {
                json!({"download_source":"downkyi","tool":"aria2c","ready":true,"requires_prepare":false,"auto_prepare_supported":false,"message":"DownKyi/aria2c ready"})
            }
            Err(e) if install => return Err(e),
            Err(e) => {
                json!({"download_source":"downkyi","tool":"aria2c","ready":false,"requires_prepare":true,"message":e.message,"auto_prepare_supported":e.code != "invalid_override" && crate::cache_runtime::aria2::Executable::can_prepare(&[])})
            }
        });
    }
    if path == "/api/cache-policy" {
        return preferences::update(context, identity, &body);
    }
    if path.starts_with("/api/app/update/") {
        return updates::route(context, identity, path, &body);
    }
    if path.starts_with("/api/internet-remote/") {
        return internet::route(context, identity, path, &body);
    }
    if path == "/api/rating/submit" {
        return ratings::submit(context, identity, &body);
    }
    if path == "/api/rating/log" {
        with_app(|app| app.native_requester(identity, ""))?;
        // Backend-owned outcomes are logged separately; never persist arbitrary
        // client messages, usernames or capability URLs in diagnostics.
        return Ok(json!({}));
    }
    if path.starts_with("/api/gatcha/") {
        return library::write(context, identity, path, &body);
    }
    if path == "/api/diagnostics/markdown" {
        return diagnostics::markdown(context, identity, &body);
    }
    if path == "/api/config/cookie" {
        return login::configure(context, identity, &body);
    }
    if path == "/api/bbdown/login/start" {
        return login::begin(
            context.clone(),
            identity,
            body["force"].as_bool().unwrap_or(false),
        );
    }
    if path == "/api/bbdown/logout" {
        return login::logout(context, identity);
    }
    if path == "/api/playlist/add" {
        if body.get("local_video").is_some() {
            return with_app(|app| {
                if context.stop.load(Ordering::Acquire) {
                    return Err(ApiError::new(503, "stopped", "stopped"));
                }
                local_video::playlist_add(app, identity, body)
            });
        }
        let url = text(&body, "url")?;
        let (cookie, session_generation, requester, requester_user_id, default_audio_track, permit) =
            with_app(|app| {
                let requester =
                    app.native_requester(identity, body["requester_name"].as_str().unwrap_or(""))?;
                let snapshot = app.native_core_snapshot()?;
                if snapshot.session_users.is_empty() {
                    return Err(ApiError::invalid("请先添加本场 KTV 用户"));
                }
                let requester = if requester.is_empty() {
                    snapshot.session_users[0].clone()
                } else {
                    requester
                };
                let user = snapshot
                    .session_user_entries
                    .iter()
                    .find(|user| user.name == requester)
                    .ok_or_else(|| {
                        ApiError::new(409, "session_user_not_found", "点歌人已移除，请重新选择")
                    })?;
                Ok((
                    app.native().cookie.clone(),
                    snapshot.session_generation,
                    requester,
                    user.id.clone(),
                    snapshot.player_settings.default_audio_track,
                    app.native().upload.permit.clone(),
                ))
            })?;
        let mut request: NativeVideoRequest = serde_json::from_value(json!({
            "url": url,
            "selected_video_page": body.get("selected_video_page"),
            "selected_audio_pages": body.get("selected_audio_pages"),
        }))
        .map_err(|_| ApiError::invalid("分 P 选择格式无效"))?;
        request.default_audio_track = default_audio_track;
        let item = fetch_native_video(&request, &cookie).map_err(|error| {
            if let Some(bvid) = &error.missing_bvid {
                catalog::delete_invalid(bvid, &permit);
            }
            video_error(error)
        })?;
        let (snapshot, accepted_item) = with_app(|app| {
            if context.stop.load(Ordering::Acquire) {
                return Err(ApiError::new(503, "stopped", "Host 已停止"));
            }
            // Reauthorize the device, retaining the request-time label/ID.
            // A renamed identity is still this singer; a removed one is not.
            if !host {
                let current_identity = app.native_identity(identity)?;
                if current_identity["user_id"] != requester_user_id {
                    return Err(ApiError::new(409, "identity_required", "请重新登记点歌人"));
                }
            }
            let snapshot = app.native_core_snapshot()?;
            if snapshot.session_generation != session_generation {
                return Err(ApiError::new(
                    409,
                    "session_changed",
                    "本场 KTV 已更换，请重新点歌",
                ));
            }
            let reset_av_delay = app.native().cache_policy.reset_offset_on_next;
            app.native_ordinary_video(&item);
            let result = app.native_execute(AppStateRequest::AddItem {
                requester_user_id: Some(requester_user_id),

                schema_version: 1,
                item: item.clone(),
                position: body["position"]
                    .as_str()
                    .filter(|position| !position.is_empty())
                    .unwrap_or("tail")
                    .into(),
                requester_name: requester,
                reset_av_delay,
                allow_repeat: body["allow_repeat"].as_bool().unwrap_or(false),
                now: now(),
            });
            if let Err(mut error) = result {
                if error.code == "duplicate_session_request" {
                    error.extra["duplicate_item"] = json!(item);
                }
                return Err(error);
            }
            Ok((
                app.native_snapshot_for_client(host, identity)?,
                catalog_append::accepted_item(app, &item.id)?,
            ))
        })?;
        catalog_append::enqueue(&context.directory, &accepted_item, permit);
        return Ok(snapshot);
    }
    if path == "/api/cache/audio" {
        let page = u32::try_from(positive(&body, "page")?)
            .map_err(|_| ApiError::invalid("Invalid audio page"))?;
        let (item, cookie) = with_app(|app| {
            app.native_authorize(identity, false)?;
            let id = text(&body, "item_id")?;
            let incarnation = text(&body, "expected_item_incarnation_id")?;
            let snapshot = app.native_core_snapshot()?;
            let item = snapshot
                .current_item
                .as_ref()
                .filter(|i| i.id == id && i.item_incarnation_id == incarnation)
                .ok_or_else(|| ApiError::new(409, "stale_item", "此歌曲已更换"))?;
            if item.media_source.is_local() {
                return Err(ApiError::invalid("invalid_request"));
            }
            if let Some(s) = snapshot.audio_supplements.get(&id)
                && ["queued", "downloading"].contains(&s.status.as_str())
            {
                if s.page == page {
                    return Ok((None, String::new()));
                }
                return Err(ApiError::new(
                    409,
                    "audio_supplement_busy",
                    "已有音轨正在补缓存",
                ));
            }
            let mut base = snapshot
                .audio_supplements
                .get(&id)
                .map_or_else(|| item.clone(), |s| s.candidate(item));
            if base
                .audio_variants
                .iter()
                .any(|v| v["page"].as_u64() == Some(u64::from(page)))
            {
                return Ok((None, String::new()));
            }
            if item.cache_status != "ready"
                || !matches!(
                    item.media_source,
                    bilikara_rust::media_source::MediaSource::Bilibili
                )
                || !item.available_pages.contains(&i64::from(page))
            {
                return Err(ApiError::invalid("此分 P 暂不可补缓存"));
            }
            base.selected_pages.push(i64::from(page));
            base.selected_pages.sort_unstable();
            base.selected_pages.dedup();
            Ok((Some(base), app.native().cookie.clone()))
        })?;
        if let Some(item) = item {
            cache::supplement(context, &item, &cookie, page)?;
        }
        return with_app(|app| app.native_snapshot_for_client(host, identity));
    }
    if path == "/api/cache/clear" {
        with_app(|app| app.native_authorize(identity, true).map(|_| ()))?;
        cache::clear(context)?;
        return with_app(|app| app.native_snapshot_for_client(host, identity));
    }
    if path == "/api/cache/retry" {
        let (item, cookie) = with_app(|app| {
            app.native_authorize(identity, false)?;
            let id = text(&body, "item_id")?;
            let expected = text(&body, "expected_item_incarnation_id")?;
            let snapshot = app.native_core_snapshot()?;
            let item = snapshot
                .current_item
                .iter()
                .chain(snapshot.playlist.iter())
                .find(|item| item.id == id)
                .cloned()
                .ok_or_else(|| ApiError::new(409, "stale_item", "此歌曲已更换"))?;
            if item.item_incarnation_id != expected {
                let message = if item.media_source.is_local() {
                    "stale_item"
                } else {
                    "此歌曲已更换"
                };
                return Err(ApiError::new(409, "stale_item", message));
            }
            let cookie = if item.media_source.is_local() {
                // The remote effect for a whole-group retry includes a null
                // page. No client can name a file, track, grant or executor.
                if body.as_object().is_none_or(|object| {
                    object.iter().any(|(key, value)| match key.as_str() {
                        "item_id" | "expected_item_incarnation_id" => false,
                        "force" => !value.is_boolean(),
                        "page" => !value.is_null(),
                        _ => true,
                    })
                }) {
                    return Err(ApiError::invalid("invalid_request"));
                }
                String::new()
            } else {
                app.native().cookie.clone()
            };
            Ok((item, cookie))
        })?;
        cache::retry(
            context,
            &item,
            &cookie,
            body["force"].as_bool().unwrap_or(false),
        )?;
        return with_app(|app| app.native_snapshot_for_client(host, identity));
    }
    if path == "/api/player/output" {
        return cast_session::output_command(context, identity, &body);
    }
    with_app(|app| {
        let now = now();
        match path {
            "/api/remote-identity/register" => {
                return app.native_register(identity, &body, false, now);
            }
            "/api/remote-identity/rename" => {
                return app.native_register(identity, &body, true, now);
            }
            "/api/player/claim-program" => return app.native_claim(identity, &body, false),
            "/api/player/retire-program" => return app.native_claim(identity, &body, true),
            "/api/player/status" => return app.native_player_status(identity, &body, now),
            "/api/player/control" => {
                app.native_control(identity, &body, now)?;
                return app.native_snapshot_for_client(host, identity);
            }
            "/api/player/cast-recovery" => {
                cast_session::recovery_action(app, context, identity, &body)?;
                return app.native_snapshot_for_client(host, identity);
            }
            "/api/player/control-ack" => {
                app.native_ack(identity, &body)?;
                return Ok(json!({}));
            }
            "/api/player/diagnostic" => {
                app.native_authorize(identity, true)?;
                app.native_diagnostic(&body, now);
                return Ok(json!({}));
            }
            "/api/client/disconnect" => return Ok(json!({})),
            "/api/remote/connection-diagnostic" => {
                app.native_requester(identity, "")?;
                app.native_remote_connection_diagnostic(&body, now);
                return Ok(json!({}));
            }
            "/api/client/media-capabilities" => {
                return app.native_media_capabilities(identity, &body);
            }
            _ => {}
        }
        let shared = [
            "/api/session-users/away",
            "/api/player/next",
            "/api/player/audio-variant",
            "/api/player/volume",
            "/api/player/av-delay-action",
            "/api/player/key-shift",
            "/api/playlist/reorder",
            "/api/playlist/resort",
            "/api/playlist/remove",
            "/api/playlist/play-now",
            "/api/playlist/move-next",
        ];
        app.native_authorize(identity, !shared.contains(&path))?;
        // This is the actual mutation lock; the early dispatch precheck may
        // have preceded a concurrently admitted presentation lease.
        if path.starts_with("/api/player/") || path == "/api/playlist/play-now" {
            app.native_remote_mode_guard()?;
        }
        if matches!(
            path,
            "/api/player/volume" | "/api/player/key-shift" | "/api/player/av-delay-action"
        ) && let Some(expected) = body.get("expected_item_incarnation_id")
        {
            let expected = expected
                .as_str()
                .ok_or_else(|| ApiError::invalid("歌曲标识无效"))?;
            let snapshot = app.native_core_snapshot()?;
            let current = snapshot
                .current_item
                .as_ref()
                .map(|item| item.item_incarnation_id.as_str())
                .unwrap_or("");
            if current != expected {
                return Err(ApiError::new(409, "stale_item", "此歌曲已更换"));
            }
        }
        let mut command = json!({"schema_version":1,"now":now});
        let mut played_out = false;
        match path {
            "/api/session-users/add" => {
                command["command"] = json!("add_session_user");
                command["name"] = json!(text(&body, "name")?);
            }
            "/api/session-users/remove" => {
                command["command"] = json!("remove_session_user");
                command["name"] = json!(text(&body, "name")?);
            }
            "/api/session-users/edit" => {
                command["command"] = json!("edit_session_users");
                command["expected_version"] = json!(text(&body, "expected_version")?);
                command["edit"] = body["edit"].clone();
            }
            "/api/session-users/away" => {
                let is_host = app.native_authorize(identity, false)?;
                let away = body["away"]
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid("暂离状态无效"))?;
                let snapshot = app.native_core_snapshot()?;
                let remote_identity = if is_host {
                    None
                } else {
                    Some(app.native_identity(identity)?)
                };
                let target_user_id = resolve_away_target(
                    is_host,
                    &body,
                    &snapshot.session_user_entries,
                    remote_identity.as_ref(),
                )?;
                command["command"] = json!("edit_session_users");
                command["expected_version"] = json!(snapshot.session_users_version);
                command["edit"] = json!({
                    "action": "set_away",
                    "user_id": target_user_id,
                    "away": away,
                });
            }
            "/api/session-users/reorder" => {
                command["command"] = json!("move_session_user_to_index");
                command["name"] = body["name"].clone();
                // Shared Host sends `index`; retain the early Alpha spelling.
                command["target_index"] =
                    body.get("index").unwrap_or(&body["target_index"]).clone();
            }
            "/api/playlist/remove" | "/api/playlist/play-now" | "/api/playlist/move-next" => {
                command["command"] = json!(match path {
                    "/api/playlist/remove" => "remove_item",
                    "/api/playlist/play-now" => "move_to_front",
                    _ => "move_to_next",
                });
                command["item_id"] = json!(text(&body, "item_id")?);
            }
            "/api/playlist/reorder" => {
                command["command"] = json!("move_item_to_index");
                command["expected_queue_version"] = body["expected_queue_version"].clone();
                command["item_id"] = json!(text(&body, "item_id")?);
                command["target_index"] =
                    body.get("index").unwrap_or(&body["target_index"]).clone();
            }
            "/api/playlist/defer-current" => {
                command["command"] = json!("defer_current_item");
                for key in ["item_id", "expected_item_incarnation_id"] {
                    command[key] = json!(text(&body, key)?);
                }
                command["expected_playback_generation"] =
                    json!(positive(&body, "playback_generation")?);
                command["expected_playlist_item_ids"] = body["expected_playlist_item_ids"].clone();
                command["target_index"] = body["index"].clone();
            }
            "/api/playlist/resort" => command["command"] = json!("resort_playlist_by_cycle"),
            "/api/playlist/clear" => command["command"] = json!("clear_playlist"),
            "/api/history/clear" => command["command"] = json!("clear_history"),
            "/api/history/remove" => {
                command["command"] = json!("remove_history_entry");
                let key = text(&body, "key")?;
                if key.trim().is_empty() {
                    return Err(ApiError::invalid("历史记录标识无效"));
                }
                command["key"] = json!(key);
            }
            "/api/player/next" => {
                played_out = host
                    && body["ended"] == true
                    && positive(&body, "playback_generation")
                        .is_ok_and(|generation| app.native().cast.plays_on_host(generation));
                if !played_out && let Some(error) = app.native_cast_recovery_error(host, identity) {
                    return Err(error);
                }
                if app.native().cast.owns_playback {
                    let mut command = body.clone();
                    command["action"] = json!("next");
                    cast_session::enqueue(app, &command)?;
                    return app.native_snapshot_for_client(host, identity);
                }
                if app.native().local_output.controller.owns_playback {
                    let facts = app.native_output_audio_facts()?;
                    app.native_control(identity,&json!({"action":"next-track","item_id":facts.source.0,"playback_generation":body["playback_generation"],"expected_queue_version":body["expected_queue_version"]}),now)?;
                    return app.native_snapshot_for_client(host, identity);
                }
                command["command"] = json!("advance_to_next");
                command["expected_playback_generation"] =
                    json!(positive(&body, "playback_generation")?);
            }
            "/api/player/reset" => command["command"] = json!("reset_player"),
            "/api/player/restart-program" => {
                command = json!({"command":"restart_playback_program","schema_version":1});
                app.native_release_claim();
            }
            "/api/player/audio-variant" => {
                command["command"] = json!("set_audio_variant");
                for key in ["item_id", "expected_item_incarnation_id", "variant_id"] {
                    command[key] = json!(text(&body, key)?);
                }
            }
            "/api/player/volume" => {
                if body.get("volume_percent").is_none() && body.get("is_muted").is_none() {
                    return Err(ApiError::invalid("缺少音量或静音状态"));
                }
                if let Some(connection) = body.get("expected_receiver_connection") {
                    let connection = connection
                        .as_u64()
                        .ok_or_else(|| ApiError::invalid("无效的投屏连接"))?;
                    if !app.native_receiver_connection_matches(connection) {
                        return Err(ApiError::new(409, "stale_receiver", "投屏接收端已更换"));
                    }
                }
                // Parse both inputs before committing either existing core command.
                let settings = app.native_core_snapshot()?.player_settings;
                let volume = body
                    .get("volume_percent")
                    .cloned()
                    .unwrap_or(json!(settings.volume_percent))
                    .as_i64()
                    .ok_or_else(|| ApiError::invalid("音量无效"))?
                    .clamp(0, i64::from(crate::app_state::MAX_VOLUME_PERCENT))
                    as i32;
                let muted = body
                    .get("is_muted")
                    .cloned()
                    .unwrap_or(json!(settings.is_muted))
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid("静音状态无效"))?;
                if body.get("volume_percent").is_some() {
                    app.native_execute(AppStateRequest::SetVolume {
                        schema_version: 1,
                        volume_percent: volume,
                        expected_item_incarnation_id: body
                            .get("expected_item_incarnation_id")
                            .map(|value| {
                                value
                                    .as_str()
                                    .map(str::to_owned)
                                    .ok_or_else(|| ApiError::invalid("歌曲标识无效"))
                            })
                            .transpose()?,
                        now,
                    })?;
                }
                if body.get("is_muted").is_some() {
                    app.native_execute(AppStateRequest::SetMuted {
                        schema_version: 1,
                        is_muted: muted,
                        now,
                    })?;
                }
                return app.native_snapshot_for_client(host, identity);
            }
            "/api/player/cast-download-pacing" => {
                command["command"] = json!("set_cast_download_pacing");
                command["enabled"] = body["enabled"].clone();
                command["expected_version"] = body["expected_version"].clone();
            }
            "/api/player/advance-delay" => {
                command["command"] = json!("set_song_advance_delay");
                command["delay_seconds"] = body["delay_seconds"].clone();
            }
            "/api/player/default-audio-track" => {
                command["command"] = json!("set_default_audio_track");
                command["default_audio_track"] = body["default_audio_track"].clone();
            }
            "/api/player/key-shift" => {
                command["command"] = json!("set_key_shift");
                command["key_shift"] = body["key_shift"].clone();
            }
            "/api/player/av-delay-action" => {
                command["command"] = json!("apply_av_delay");
                command["action"] = body.clone();
                command["action"]
                    .as_object_mut()
                    .unwrap()
                    .remove("expected_item_incarnation_id");
            }
            "/api/backup/discard" | "/api/data/reset" => {
                command["command"] = json!(if path == "/api/data/reset" {
                    "reset_runtime"
                } else {
                    "discard_backup"
                });
                command["new_session"] = json!({"file_name":format!("session-{}.json",(now*1000.0) as u64),"session_started_at":now,"items":[]});
            }
            "/api/session/continue-previous" => {
                command["command"] = json!("continue_previous_session")
            }
            _ => return Err(unavailable()),
        }
        if matches!(
            path,
            "/api/playlist/remove"
                | "/api/playlist/play-now"
                | "/api/playlist/move-next"
                | "/api/playlist/resort"
                | "/api/playlist/clear"
                | "/api/player/next"
        ) {
            command["expected_queue_version"] = body["expected_queue_version"].clone();
        }
        let edit = &command["edit"];
        if edit["action"] == "set_away"
            && edit["away"] == true
            && let Some(user) = edit["user_id"].as_str()
            && command["expected_version"] == app.native_core_snapshot()?.session_users_version
        {
            app.native_pause_for_last(identity, user, now)?;
        }
        let request: AppStateRequest = serde_json::from_value(command)
            .map_err(|_| ApiError::invalid("操作参数不完整或格式无效"))?;
        let result = app
            .native_execute_from(request, host, identity)
            .map_err(|mut failure| {
                if failure.code == "queue_changed" {
                    failure.extra["data"] =
                        failure.extra.get("snapshot").cloned().unwrap_or_else(|| {
                            app.native_snapshot_for_client(host, identity)
                                .unwrap_or(Value::Null)
                        });
                }
                failure
            })?;
        if path == "/api/backup/discard" && result["changed"] == true && app.sync_store()?.enabled()
        {
            user_sync::archived(context, app.sync_store()?.generation)?;
        }
        if path == "/api/player/audio-variant" && result["found"] != true {
            return Err(ApiError::invalid("音轨无效"));
        }
        if path == "/api/session/continue-previous" && result["changed"] != true {
            return Err(ApiError::invalid("没有可继续的上一场记录"));
        }
        if played_out {
            // The recovery belonged to the song that is over.
            app.native().cast.prefer_local_playback();
            app.native().revision += 1;
        }
        if path == "/api/player/av-delay-action" {
            let mut decision = json!(app.native_core_snapshot()?.player_settings.av_delay);
            decision["state"] = app.native_snapshot_for_client(host, identity)?;
            Ok(decision)
        } else {
            app.native_snapshot_for_client(host, identity)
        }
    })
}

fn resolve_away_target(
    is_host: bool,
    body: &Value,
    entries: &[crate::app_state::SessionUserEntry],
    remote_identity: Option<&Value>,
) -> Result<String, ApiError> {
    if is_host {
        let requested = text(body, "user_id")?;
        if !entries.iter().any(|entry| entry.id == requested) {
            return Err(ApiError::new(404, "session_user_not_found", "用户已移除"));
        }
        return Ok(requested);
    }
    let remote_id =
        remote_identity.ok_or_else(|| ApiError::new(403, "identity_required", "请先登记点歌人"))?;
    if remote_id["registered"] != true {
        return Err(ApiError::new(403, "identity_required", "请先登记点歌人"));
    }
    let own_id = remote_id["user_id"].as_str().unwrap_or_default().to_owned();
    if let Some(requested) = body.get("user_id").and_then(Value::as_str)
        && !requested.is_empty()
        && requested != own_id
    {
        return Err(ApiError::new(
            403,
            "forbidden",
            "手机端只能切换自己的暂离状态",
        ));
    }
    Ok(own_id)
}

fn unavailable() -> ApiError {
    ApiError::new(501, "native_unavailable", "当前 Rust Host 尚不支持此接口")
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::SessionUserEntry;

    #[test]
    fn away_target_enforces_remote_self_only_and_host_any_user() {
        let entries = vec![
            SessionUserEntry {
                id: "u-alice".into(),
                name: "Alice".into(),
                join_order: 0,
                away: false,
            },
            SessionUserEntry {
                id: "u-bob".into(),
                name: "Bob".into(),
                join_order: 1,
                away: false,
            },
        ];
        assert_eq!(
            resolve_away_target(true, &json!({"user_id":"u-bob"}), &entries, None).unwrap(),
            "u-bob"
        );
        assert_eq!(
            resolve_away_target(true, &json!({"user_id":"missing"}), &entries, None)
                .unwrap_err()
                .status,
            404
        );
        let unregistered = json!({"registered": false});
        assert_eq!(
            resolve_away_target(false, &json!({}), &entries, Some(&unregistered))
                .unwrap_err()
                .status,
            403
        );
        let bob = json!({"registered": true, "user_id": "u-bob"});
        assert_eq!(
            resolve_away_target(false, &json!({}), &entries, Some(&bob)).unwrap(),
            "u-bob"
        );
        assert_eq!(
            resolve_away_target(false, &json!({"user_id":"u-bob"}), &entries, Some(&bob)).unwrap(),
            "u-bob"
        );
        assert_eq!(
            resolve_away_target(false, &json!({"user_id":"u-alice"}), &entries, Some(&bob))
                .unwrap_err()
                .status,
            403
        );
    }
}
