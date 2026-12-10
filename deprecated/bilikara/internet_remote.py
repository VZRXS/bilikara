from __future__ import annotations

import math
import re
import threading
from contextlib import nullcontext
from typing import Any
from urllib.parse import urlsplit, urlunsplit

from .bilibili import (
    MISSING_BILIBILI_COOKIE_MESSAGE,
    add_gatcha_uid,
    annotate_gatcha_local_status,
    browse_gatcha_cache,
    browse_gatcha_favlist,
    effective_bilibili_cookie,
    fetch_gatcha_candidate,
    fetch_video_item,
    gatcha_pool_config_detail,
    gatcha_pool_config_snapshot,
    gatcha_task_snapshot,
    preview_gatcha_favlist,
    preview_gatcha_uid,
    refresh_gatcha_favlist,
    search_gatcha_cache,
    update_gatcha_pool_config,
)
from .shared_catalog import (
    CatalogError,
    append_catalog_entries_in_background,
    browse_d1_category_pool,
    browse_d1_pool,
    search_catalog,
    submit_cloudflare_song_rating,
)
from .store import PlaylistStoreCommandError


CATALOG_ID_RE = re.compile(r"^(BV[0-9A-Za-z]{10})(?:_p([1-9][0-9]{0,8}))?$")


class InternetRemoteDispatchError(ValueError):
    def __init__(self, kind: str, message: str, *, status_code: int | None = None) -> None:
        self.kind = kind
        self.status_code = status_code
        super().__init__(message)


def open_peer(context: Any, peer_id: str, epoch: str, profile: str) -> dict[str, Any]:
    return context.store.open_internet_remote_peer(peer_id, epoch, profile)


def close_peer(context: Any, peer_id: str) -> dict[str, Any]:
    return context.store.close_internet_remote_peer(peer_id)


def remote_state(context: Any) -> dict[str, Any]:
    result = context.store.internet_remote_state()
    state = result.get("remote_state")
    if not isinstance(state, dict):
        raise RuntimeError("Rust AppState omitted Internet Remote state")
    public = _decorate_remote_state(context, state)
    public["gatcha"] = _public_gatcha_task(gatcha_task_snapshot())
    public["gatcha_pool_config"] = _public_gatcha_pool_config(
        gatcha_pool_config_snapshot()
    )
    return public


def _decorate_remote_response(
    context: Any,
    response: dict[str, Any],
) -> dict[str, Any]:
    public = dict(response)
    data = public.get("data")
    if _looks_like_remote_state(data):
        public["data"] = _decorate_remote_state(context, data)
    elif isinstance(data, dict) and _looks_like_remote_state(data.get("state")):
        public["data"] = {
            **data,
            "state": _decorate_remote_state(context, data["state"]),
        }
    return public


def _looks_like_remote_state(value: object) -> bool:
    return (
        isinstance(value, dict)
        and isinstance(value.get("playlist"), list)
        and isinstance(value.get("player_settings"), dict)
        and "revision" in value
    )


def _decorate_remote_state(context: Any, state: dict[str, Any]) -> dict[str, Any]:
    store_lock = getattr(context.store, "lock", None)
    lock_context = store_lock if hasattr(store_lock, "__enter__") else nullcontext()
    with lock_context:
        public = dict(state)
        store_revision = getattr(context.store, "revision", None)
        try:
            candidate_revision = int(public.get("revision") or 0)
            current_revision = (
                int(store_revision)
                if store_revision is not None
                else candidate_revision
            )
        except (TypeError, ValueError):
            candidate_revision = 0
            current_revision = 0
        if current_revision != candidate_revision:
            refreshed = context.store.internet_remote_state().get("remote_state")
            if not isinstance(refreshed, dict):
                raise RuntimeError("Rust AppState omitted refreshed Internet Remote state")
            public = dict(refreshed)

        snapshot = context.store.snapshot()
        status_snapshot = getattr(context, "player_status_snapshot", None)
        status = status_snapshot(snapshot) if callable(status_snapshot) else None
        revision_snapshot = getattr(context, "state_revision_snapshot", None)
        if callable(revision_snapshot):
            public["state_revision"] = max(0, int(revision_snapshot()))
        else:
            public["state_revision"] = max(0, int(public.get("revision") or 0))
        epoch_snapshot = getattr(context, "state_epoch_snapshot", None)
        if callable(epoch_snapshot):
            public["state_epoch"] = epoch_snapshot()
        public["player_status"] = _public_player_status(status)
        login_status = getattr(getattr(context, "cache_manager", None), "bbdown_login_status", None)
        public["bilibili_logged_in"] = bool(
            login_status().get("logged_in") if callable(login_status) else False
        )
        return public


def _public_player_status(value: object) -> dict[str, Any] | None:
    if not isinstance(value, dict):
        return None

    def bounded_number(raw: object) -> float:
        try:
            number = float(raw or 0)
        except (TypeError, ValueError):
            return 0.0
        if not math.isfinite(number):
            return 0.0
        return max(0.0, min(number, 24 * 60 * 60.0))

    return {
        "playing": not bool(value.get("is_paused")),
        "position_seconds": bounded_number(value.get("current_time")),
        "duration_seconds": bounded_number(value.get("duration")),
    }


def dispatch(context: Any, peer_id: str, lane: str, message: str) -> dict[str, Any]:
    """Bridge one WebRTC message into the Rust-owned Internet Remote module.

    Rust validates the envelope, authorizes the operation, applies every AppState
    mutation, and returns at most one typed Host effect. This adapter only performs
    retained Host I/O and never interprets the original remote request.
    """

    try:
        response = context.store.dispatch_internet_remote_message(
            peer_id,
            lane,
            message,
            reset_av_delay=context.cache_manager.reset_offset_on_next,
        )
        return _decorate_remote_response(
            context,
            _run_host_effect(context, peer_id, response),
        )
    except CatalogError as exc:
        raise InternetRemoteDispatchError(exc.code, str(exc), status_code=exc.status_code) from exc
    except PlaylistStoreCommandError as exc:
        raise InternetRemoteDispatchError(exc.kind, str(exc)) from exc


def _run_host_effect(
    context: Any,
    peer_id: str,
    response: dict[str, Any],
) -> dict[str, Any]:
    public_response = dict(response)
    effect = public_response.pop("_host_effect", None)
    if effect is None:
        return public_response
    if not isinstance(effect, dict):
        raise RuntimeError("Rust AppState returned an invalid Internet Remote Host effect")

    kind = str(effect.get("kind") or "")
    if kind == "sync_cache":
        context.cache_manager.sync_with_playlist()
        return public_response
    if kind == "player_control":
        player_control = {
            "action": str(effect["action"]),
            "playback_generation": int(effect["playback_generation"]),
            "item_id": str(effect.get("item_id") or ""),
            "delta_seconds": int(effect.get("delta_seconds") or 0),
        }
        if effect.get("expected_queue_version") is not None:
            player_control["expected_queue_version"] = effect["expected_queue_version"]
        if effect.get("target_seconds") is not None:
            player_control["target_seconds"] = float(effect["target_seconds"])
        context.issue_player_control(
            **player_control,
        )
        return public_response
    if kind == "retry_cache":
        context.retry_cache_item(
            str(effect["item_id"]),
            expected_item_incarnation_id=str(effect["item_incarnation_id"]),
            force=bool(effect.get("force", False)),
        )
        return public_response
    if kind == "submit_rating":
        context.submit_rating_in_background(
            str(effect["session_name"]),
            str(effect["play_id"]),
            str(effect["bvid"]),
            int(effect["score"]),
        )
        return public_response
    if kind == "catalog_search":
        items = annotate_gatcha_local_status(
            search_catalog(str(effect["query"]), limit=int(effect["limit"]))
        )
        public_response["data"] = {
            "items": [_public_catalog_item(item) for item in items]
        }
        return public_response
    if kind == "catalog_browse":
        result = browse_d1_pool(
            str(effect["browse_kind"]),
            letter=str(effect["letter"]),
            query=str(effect["query"]),
            tag=str(effect["tag"]),
            locale=str(effect["locale"]),
            limit=int(effect["limit"]),
            offset=int(effect.get("offset", 0)),
        )
        public_response["data"] = _public_catalog_browse(result)
        return public_response
    if kind == "catalog_category_browse":
        result = browse_d1_category_pool(
            [str(value) for value in effect["tags"]],
            tag45s=[str(value) for value in effect["tag45s"]],
            query=str(effect["query"]),
            offset=int(effect["offset"]),
            limit=int(effect["limit"]),
        )
        public_response["data"] = _public_category_browse(result)
        return public_response
    if kind == "catalog_song_detail":
        public_response["data"] = _catalog_detail(str(effect["catalog_item_id"]))
        return public_response
    if kind == "gatcha_search":
        public_response["data"] = {
            "items": _public_catalog_items(
                search_gatcha_cache(str(effect["query"]))[: int(effect["limit"])]
            )
        }
        return public_response
    if kind == "gatcha_browse":
        public_response["data"] = _public_gatcha_browse(
            browse_gatcha_cache(
                str(effect["uid"]),
                str(effect["query"]),
                offset=int(effect["offset"]),
                limit=int(effect["limit"]),
            )
        )
        return public_response
    if kind == "gatcha_favlist_browse":
        public_response["data"] = _public_gatcha_favlist_browse(
            browse_gatcha_favlist(
                str(effect["folder_id"]),
                str(effect["query"]),
                offset=int(effect["offset"]),
                limit=int(effect["limit"]),
            )
        )
        return public_response
    if kind == "gatcha_pool_config_get":
        public_response["data"] = _public_gatcha_pool_config(
            gatcha_pool_config_detail()
        )
        return public_response
    if kind == "gatcha_candidate":
        candidate = fetch_gatcha_candidate()
        if not candidate:
            raise InternetRemoteDispatchError(
                "gatcha_empty_pool", "没找到符合条件的歌曲，再试一次吧"
            )
        public_response["data"] = _public_catalog_item(candidate)
        return public_response
    if kind == "gatcha_pool_config_set":
        result = update_gatcha_pool_config(
            uid_weight=int(effect["uid_weight"]),
            favlist_weight=int(effect["favlist_weight"]),
            excluded_uids=[str(value) for value in effect["excluded_uids"]],
            excluded_favlist_folders=[
                str(value) for value in effect["excluded_favlist_folders"]
            ],
        )
        context._notify_state_changed()
        public_response["data"] = _public_gatcha_pool_config(
            {**gatcha_pool_config_detail(), **result}
        )
        return public_response
    if kind == "gatcha_uid_preview":
        _require_gatcha_idle()
        public_response["data"] = _public_uid_preview(
            preview_gatcha_uid(str(effect["uid"]))
        )
        return public_response
    if kind == "gatcha_source_remove":
        from .bilibili import remove_gatcha_source
        public_response["data"] = remove_gatcha_source(
            effect["source"], effect["id"], on_done=context._notify_state_changed,
        )
        return public_response
    if kind == "gatcha_uid_add":
        public_response["data"] = _public_uid_add_result(
            add_gatcha_uid(
                str(effect["uid"]),
                on_start=context._notify_state_changed,
                on_done=context._notify_state_changed,
            )
        )
        return public_response
    if kind == "gatcha_refresh":
        if not effective_bilibili_cookie():
            raise InternetRemoteDispatchError(
                "missing_bilibili_cookie", MISSING_BILIBILI_COOKIE_MESSAGE
            )
        started = context.refresh_gatcha_cache_in_background()
        if not started:
            raise InternetRemoteDispatchError(
                "gatcha_busy", "拉取任务执行中，请等待任务结束"
            )
        public_response["data"] = {"started": True}
        return public_response
    if kind == "gatcha_favlist_preview":
        _require_gatcha_idle()
        public_response["data"] = _public_favlist_preview(
            preview_gatcha_favlist(str(effect["uid"]))
        )
        return public_response
    if kind == "gatcha_favlist_refresh":
        public_response["data"] = _public_favlist_refresh_result(
            refresh_gatcha_favlist(
                str(effect["uid"]),
                [str(value) for value in effect["folder_ids"]],
                on_start=context._notify_state_changed,
                on_done=context._notify_state_changed,
            )
        )
        return public_response
    if kind == "fetch_playlist_item":
        request_id = str(public_response["request_id"])
        selected_video_page = effect.get("selected_video_page")
        selected_audio_pages = [
            int(value) for value in (effect.get("selected_audio_pages") or [])
        ]
        try:
            item = _fetch_catalog_item(
                str(effect["catalog_item_id"]),
                default_audio_track=context.store.default_audio_track,
                selected_video_page=(
                    int(selected_video_page)
                    if selected_video_page is not None
                    else None
                ),
                selected_audio_pages=selected_audio_pages,
            )
            completion = context.store.complete_internet_remote_playlist_add(
                peer_id,
                request_id,
                item,
                reset_av_delay=context.cache_manager.reset_offset_on_next,
            )
        except Exception:
            try:
                context.store.cancel_internet_remote_playlist_add(peer_id, request_id)
            except Exception:
                pass
            raise
        completed = _run_host_effect(context, peer_id, completion)
        if completed.get("accepted"):
            _append_catalog_item(item)
        return completed
    raise RuntimeError(f"Rust returned an unsupported Internet Remote Host effect: {kind}")


def _catalog_parts(catalog_id: str) -> tuple[str, int]:
    match = CATALOG_ID_RE.fullmatch(catalog_id)
    if not match:
        raise InternetRemoteDispatchError(
            "invalid_catalog_item_id", "Invalid catalog item id"
        )
    return match.group(1), int(match.group(2) or 1)


def _fetch_catalog_item(
    catalog_id: str,
    *,
    default_audio_track: str = "default",
    selected_video_page: int | None = None,
    selected_audio_pages: list[int] | None = None,
):
    bvid, page = _catalog_parts(catalog_id)
    return fetch_video_item(
        f"https://www.bilibili.com/video/{bvid}?p={page}",
        default_audio_track=default_audio_track,
        selected_video_page=selected_video_page,
        selected_audio_pages=selected_audio_pages,
    )


def _catalog_detail(catalog_id: str) -> dict[str, Any]:
    bvid, page = _catalog_parts(catalog_id)
    candidates = search_catalog(bvid, limit=20)
    for candidate in candidates:
        if str(candidate.get("bvid") or "") == bvid:
            public = _public_catalog_item(candidate)
            public["catalog_item_id"] = catalog_id
            public["page"] = page
            return public
    return {
        "catalog_item_id": catalog_id,
        "bvid": bvid,
        "page": page,
        "title": bvid,
        "owner_name": "",
        "cover_url": "",
    }


def _bounded_text(value: object, limit: int = 512) -> str:
    return str(value or "").strip()[:limit]


def _public_bilibili_asset_url(value: object) -> str:
    raw = _bounded_text(value, 2_048)
    if raw.startswith("//"):
        raw = f"https:{raw}"
    elif raw.lower().startswith("http://"):
        raw = f"https://{raw[7:]}"
    try:
        parsed = urlsplit(raw)
        hostname = (parsed.hostname or "").lower()
        if (
            parsed.scheme.lower() != "https"
            or (hostname != "hdslb.com" and not hostname.endswith(".hdslb.com"))
            or parsed.username is not None
            or parsed.password is not None
            or parsed.port not in {None, 443}
        ):
            return ""
    except ValueError:
        return ""
    netloc = hostname if parsed.port is None else f"{hostname}:443"
    return urlunsplit(("https", netloc, parsed.path, parsed.query, ""))


def _public_catalog_items(items: object) -> list[dict[str, Any]]:
    values = items if isinstance(items, list) else []
    annotated = annotate_gatcha_local_status(
        [value for value in values if isinstance(value, dict)]
    )
    return [_public_catalog_item(value) for value in annotated[:100]]


def _public_catalog_browse(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    tags = []
    for item in value.get("tags") or []:
        if not isinstance(item, dict):
            continue
        tags.append(
            {
                "tag": _bounded_text(item.get("tag"), 128),
                "letter": _bounded_text(item.get("letter"), 8),
                "locale": _bounded_text(item.get("locale"), 32),
                "yomi": _bounded_text(item.get("yomi"), 256),
                "count": max(0, int(item.get("count") or 0)),
            }
        )
    pagination = {key: value[key] for key in ("offset", "next_offset", "has_more") if key in value}
    return {
        **pagination,
        "kind": "artist" if value.get("kind") == "artist" else "name",
        "letter": _bounded_text(value.get("letter"), 8),
        "query": _bounded_text(value.get("query"), 400),
        "tag": _bounded_text(value.get("tag"), 400),
        "locale": _bounded_text(value.get("locale"), 32),
        "tags": tags[:500],
        "items": _public_catalog_items(value.get("items")),
    }


def _public_category_browse(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    offset = max(0, int(value.get("offset") or 0))
    limit = max(1, min(100, int(value.get("limit") or 100)))
    return {
        "query": _bounded_text(value.get("query"), 400),
        "tags": [_bounded_text(item, 400) for item in (value.get("tags") or [])][
            :10
        ],
        "tag45s": [
            _bounded_text(item, 400) for item in (value.get("tag45s") or [])
        ][:10],
        "offset": offset,
        "limit": limit,
        "items": _public_catalog_items(value.get("items")),
        "has_more": bool(value.get("has_more")),
        "next_offset": max(offset, int(value.get("next_offset") or offset)),
    }


def _public_owner(value: object) -> dict[str, Any]:
    item = value if isinstance(value, dict) else {}
    uid = _bounded_text(item.get("uid"), 24)
    return {
        "uid": uid,
        "name": _bounded_text(item.get("name"), 256),
        "space_url": f"https://space.bilibili.com/{uid}" if uid.isdigit() else "",
        "avatar_url": _public_bilibili_asset_url(item.get("avatar_url")),
        "count": max(0, int(item.get("count") or 0)),
    }


def _public_folder(value: object) -> dict[str, Any]:
    item = value if isinstance(value, dict) else {}
    return {
        "id": _bounded_text(item.get("id"), 64),
        "folder_id": _bounded_text(item.get("folder_id"), 24),
        "fid": _bounded_text(item.get("fid"), 24),
        "title": _bounded_text(item.get("title"), 256),
        "media_count": max(0, int(item.get("media_count") or 0)),
        "count": max(0, int(item.get("count") or item.get("media_count") or 0)),
        "uid": _bounded_text(item.get("uid"), 24),
        "avatar_url": _public_bilibili_asset_url(item.get("avatar_url")),
        "selected": bool(item.get("selected")),
    }


def _public_gatcha_browse(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    offset = max(0, int(value.get("offset") or 0))
    limit = max(1, min(100, int(value.get("limit") or 100)))
    return {
        "owners": [_public_owner(item) for item in (value.get("owners") or [])][
            :256
        ],
        "selected_uid": _bounded_text(value.get("selected_uid"), 24),
        "query": _bounded_text(value.get("query"), 400),
        "offset": offset,
        "limit": limit,
        "matched_count": max(0, int(value.get("matched_count") or 0)),
        "has_more": bool(value.get("has_more")),
        "next_offset": max(offset, int(value.get("next_offset") or offset)),
        "items": _public_catalog_items(value.get("items")),
        "updated_at": float(value.get("updated_at") or 0),
    }


def _public_gatcha_favlist_browse(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    offset = max(0, int(value.get("offset") or 0))
    limit = max(1, min(100, int(value.get("limit") or 100)))
    return {
        "folders": [_public_folder(item) for item in (value.get("folders") or [])][
            :256
        ],
        "selected_folder_id": _bounded_text(value.get("selected_folder_id"), 64),
        "query": _bounded_text(value.get("query"), 400),
        "offset": offset,
        "limit": limit,
        "matched_count": max(0, int(value.get("matched_count") or 0)),
        "has_more": bool(value.get("has_more")),
        "next_offset": max(offset, int(value.get("next_offset") or offset)),
        "items": _public_catalog_items(value.get("items")),
        "updated_at": float(value.get("updated_at") or 0),
    }


def _public_gatcha_pool_config(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    return {
        "uid_weight": max(0, min(100, int(value.get("uid_weight") or 0))),
        "favlist_weight": max(
            0, min(100, int(value.get("favlist_weight") or 0))
        ),
        "excluded_uids": [
            _bounded_text(item, 24) for item in (value.get("excluded_uids") or [])
        ][:256],
        "excluded_favlist_folders": [
            _bounded_text(item, 64)
            for item in (value.get("excluded_favlist_folders") or [])
        ][:256],
        "updated_at": float(value.get("updated_at") or 0),
        "uid_options": [
            _public_owner(item) for item in (value.get("uid_options") or [])
        ][:256],
        "favlist_folder_options": [
            _public_folder(item)
            for item in (value.get("favlist_folder_options") or [])
        ][:256],
    }


def _public_gatcha_task(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    return {
        "busy": bool(value.get("busy")),
        "background_busy": bool(value.get("background_busy")),
        "blocking": bool(value.get("blocking")),
        "message": _bounded_text(value.get("message"), 256),
        "last_status": _bounded_text(value.get("last_status"), 32),
        "last_message": _bounded_text(value.get("last_message"), 256),
        "last_error": _bounded_text(value.get("last_error"), 256),
        "last_updated_at": float(value.get("last_updated_at") or 0),
    }


def _public_uid_preview(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    owner = _public_owner(value)
    return {
        **owner,
        "already_followed": bool(value.get("already_followed")),
        "cache_mode": _bounded_text(value.get("cache_mode"), 32),
        "cache_mode_label": _bounded_text(value.get("cache_mode_label"), 32),
        "cached_count": max(0, int(value.get("cached_count") or 0)),
    }


def _public_uid_add_result(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    cache = value.get("cache") if isinstance(value.get("cache"), dict) else {}
    return {
        **_public_owner(value),
        "added": bool(value.get("added")),
        "uids": [_bounded_text(item, 24) for item in (value.get("uids") or [])][
            :256
        ],
        "cache": {
            "uid": _bounded_text(cache.get("uid"), 24),
            "mode": _bounded_text(cache.get("mode"), 32),
            "added_count": max(0, int(cache.get("added_count") or 0)),
            "total_count": max(0, int(cache.get("total_count") or 0)),
        },
    }


def _public_favlist_preview(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    return {
        "uid": _bounded_text(value.get("uid"), 24),
        "folder_count": max(0, int(value.get("folder_count") or 0)),
        "public_folder_count": max(
            0, int(value.get("public_folder_count") or 0)
        ),
        "selected_folder_ids": [
            _bounded_text(item, 24)
            for item in (value.get("selected_folder_ids") or [])
        ][:256],
        "folders": [_public_folder(item) for item in (value.get("folders") or [])][
            :256
        ],
    }


def _public_favlist_refresh_result(result: object) -> dict[str, Any]:
    value = result if isinstance(result, dict) else {}
    return {
        "uid": _bounded_text(value.get("uid"), 24),
        "folder_count": max(0, int(value.get("folder_count") or 0)),
        "matched_folder_count": max(
            0, int(value.get("matched_folder_count") or 0)
        ),
        "item_count": max(0, int(value.get("item_count") or 0)),
        "updated_at": float(value.get("updated_at") or 0),
    }


def _require_gatcha_idle() -> None:
    task = gatcha_task_snapshot()
    if task.get("busy"):
        raise InternetRemoteDispatchError(
            "gatcha_busy", str(task.get("message") or "拉取任务执行中，请等待任务结束")
        )


def _public_catalog_item(item: dict[str, Any]) -> dict[str, Any]:
    bvid = str(item.get("bvid") or "")
    try:
        page = max(1, int(item.get("page") or 1))
    except (TypeError, ValueError):
        page = 1
    catalog_id = f"{bvid}_p{page}" if page > 1 else bvid
    public = {
        "catalog_item_id": catalog_id,
        "bvid": bvid,
        "page": page,
        "title": _bounded_text(item.get("title"), 512),
        "owner_name": _bounded_text(
            item.get("owner_name") or item.get("author"), 256
        ),
        "cover_url": _public_bilibili_asset_url(
            item.get("cover_url")
            or item.get("cover")
            or item.get("pic")
            or item.get("pic_url")
            or item.get("thumbnail")
        ),
        "cached": bool(item.get("is_local")),
        "is_local": bool(item.get("is_local")),
    }
    for key, limit in {
        "mid": 24,
        "fav_uid": 24,
        "source": 32,
        "local_source": 32,
        "played_count": 32,
        "preserved_1": 64,
        "rank": 32,
        "tag_1": 128,
        "tag_2": 128,
        "tag_3": 128,
        "tag_4": 128,
        "tag_5": 128,
    }.items():
        value = _bounded_text(item.get(key), limit)
        if value:
            public[key] = value
    return public


def _append_catalog_item(item: Any) -> None:
    try:
        append_catalog_entries_in_background(
            [
                {
                    "mid": str(item.owner_mid or ""),
                    "bvid": item.bvid,
                    "title": item.title or item.display_title,
                    "url": item.resolved_url or item.original_url,
                    "owner_name": item.owner_name,
                    "owner_url": item.owner_url,
                    "cover_url": item.cover_url,
                }
            ]
        )
    except Exception:
        return


def submit_rating_background(
    session_user_name: str, play_id: str, bvid: str, score: int
) -> None:
    def worker() -> None:
        submit_cloudflare_song_rating(
            session_user_name=session_user_name,
            play_id=play_id,
            bvid=bvid,
            score=score,
        )

    threading.Thread(target=worker, daemon=True, name="internet-remote-rating").start()
