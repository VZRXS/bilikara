// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::{
    AppState, stats_v2,
    user_sync::{Favlist, Rows, Source, Store, decimal, uuid4},
};
use reqwest::blocking::Client;
use std::io::Read;

mod delivery;
mod reconcile;
pub(super) mod service;
#[cfg(test)]
use delivery::Evidence;
use delivery::{MirrorUse, Operation};
pub(crate) use reconcile::Flight;
pub(super) use reconcile::{network_recovered, start};

// Only closed action/phase labels and locally generated codes enter diagnostics.
// No server body, URL, identifier or account state is retained in the ring.
#[derive(serde::Serialize)]
pub(crate) struct SyncFailure {
    at_ms: u64,
    count: u32,
    action: &'static str,
    phase: &'static str,
    code: &'static str,
    http_status: Option<u16>,
    retry_after_seconds: u64,
    pending_batches: usize,
}
#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    // Exercise a commit in the unlocked window without racing a timer.
    pub(super) static AFTER_SETTINGS_COUNT: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

// Serialize outbox delivery and destructive management. AppState is unlocked during HTTP.
static DELIVERY: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn ms() -> u64 {
    (now() * 1000.0) as u64
}
fn unavailable() -> ApiError {
    ApiError::new(503, "user_sync_unavailable", "账号同步暂不可用")
}
fn stale() -> ApiError {
    ApiError::new(409, "user_sync_changed", "账号状态已变更")
}
fn numbered(mut error: ApiError, id: u64) -> ApiError {
    error.extra["delete_id"] = id.into();
    error
}

// A failed read cannot start a second operation. Distinguish joining the
// existing question from being blocked by an unrelated one. A failed
// checkpoint before a new intent must never inherit the previous number.
fn check_failed(error: ApiError, same: Option<u64>) -> ApiError {
    if error.extra.get("delete_id").is_some()
        || matches!(
            error.code.as_str(),
            "user_sync_changed" | "user_sync_save_failed"
        )
    {
        return error;
    }
    let mut reply = if let Some(id) = same {
        numbered(
            ApiError::new(503, "user_sync_delete_pending", "删除结果待确认"),
            id,
        )
    } else {
        ApiError::new(
            409,
            "user_sync_delete_busy",
            "上一次删除还没核对完，这次没有删，请稍后再试",
        )
    };
    if let Some(wait) = error.extra.get("retry_after_seconds") {
        reply.extra["retry_after_seconds"] = wait.clone();
    }
    reply
}
pub(super) fn root(config: &str, desktop: bool) -> String {
    let override_url = (desktop || cfg!(debug_assertions))
        .then(|| std::env::var("BILIKARA_USER_SYNC_URL").ok())
        .flatten();
    valid_root(override_url.as_deref().unwrap_or(config)).unwrap_or_default()
}
pub(super) fn valid_root(s: &str) -> Option<String> {
    let u = url::Url::parse(s.trim()).ok()?;
    let dev = cfg!(debug_assertions)
        && matches!(u.host_str(), Some("127.0.0.1" | "[::1]"))
        && u.scheme() == "http";
    if (!dev && u.scheme() != "https")
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.path() != "/"
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return None;
    }
    Some(u.origin().ascii_serialization())
}
pub(super) fn mid(nav: &Value) -> Option<String> {
    let v = &nav["data"]["mid"];
    v.as_u64()
        .map(|n| n.to_string())
        .or_else(|| v.as_str().map(str::to_owned))
}
fn extract(cookie: &str, nav: Option<&str>) -> Result<Option<String>, ()> {
    let mut uid = None;
    for s in cookie
        .split(';')
        .filter_map(|p| p.trim().strip_prefix("DedeUserID="))
        .chain(nav)
    {
        if !decimal(s) || uid.as_deref().is_some_and(|id| id != s) {
            return Err(());
        }
        uid = Some(s.to_owned());
    }
    Ok(uid)
}
pub(super) fn expire(app: &mut AppState) -> Result<(), ApiError> {
    let uid = extract(&app.native().cookie, None).ok().flatten();
    let s = app.sync_runtime()?;
    if s.generation == 0 {
        s.active = uid;
    }
    s.login_expired = true;
    s.generation += 1;
    s.qr_prompt = false;
    s.deletion = Default::default();
    reconcile::wake(app);
    Ok(())
}

pub(super) fn login(
    context: &HostContext,
    app: &mut AppState,
    nav: Option<String>,
    qr_completed: bool,
) -> Result<(), ApiError> {
    if app.sync_store().is_err() {
        return Ok(());
    }
    let cookie = app.native().cookie.clone();
    let user = extract(&cookie, nav.as_deref());
    // Credentials have already committed. Fence the previous account even if saving the new outbox fails.
    app.fence_sync_identity(user.as_ref().ok().and_then(|uid| uid.as_deref()))?;
    reconcile::wake(app);
    let (generation, resolve, run) = app.sync_change(|s| {
        let resolve = !cookie.is_empty() && user == Ok(None) && !s.root.is_empty();
        let status = if user.is_err() {
            "conflict"
        } else if cookie.is_empty() {
            "signedOut"
        } else {
            "pending"
        };
        s.resume_retry_limits(ms());
        s.login(user.ok().flatten(), status);
        s.login_prompt(qr_completed);
        let enabled = s.enabled();
        if enabled {
            prepare_pull(s);
        }
        Ok((s.generation, resolve, enabled))
    })?;
    if run || resolve {
        let check = resolve.then(|| login::confirmation(app.native())).flatten();
        let stop = context.stop.clone();
        context
            .spawn("user-sync-login", move || {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                if let Some(check) = check {
                    let uid = match check.run() {
                        login::Nav::Valid(uid) => uid.filter(|s| decimal(s)),
                        login::Nav::Expired => return,
                        login::Nav::Unknown => None,
                    };
                    if with_app(|app| {
                        app.sync_change(|s| {
                            if s.generation != generation {
                                return Err(stale());
                            }
                            if uid.is_some() {
                                s.resolve_identity(uid, "pending");
                            } else {
                                s.status = "conflict".into();
                            }
                            s.login_prompt(qr_completed);
                            if s.enabled() {
                                prepare_pull(s);
                            }
                            Ok(s.enabled())
                        })
                    })
                    .ok()
                        != Some(true)
                    {
                        return;
                    }
                }
                let _ = deliver(generation, true);
            })
            .map_err(|_| unavailable())?;
    }
    Ok(())
}
pub(super) fn archived(context: &HostContext, generation: u64) -> Result<(), ApiError> {
    context
        .spawn("user-sync-archive", move || {
            let _ = deliver(generation, false);
        })
        .map_err(|_| unavailable())
}
fn check(s: &Store, g: u64) -> Result<(), ApiError> {
    if s.generation == g && s.enabled() {
        Ok(())
    } else {
        Err(stale())
    }
}
fn client() -> Result<Client, ApiError> {
    crate::http_client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| unavailable())
}
fn change<T>(g: u64, f: impl FnOnce(&mut Store) -> Result<T, ApiError>) -> Result<T, ApiError> {
    with_app(|app| {
        app.sync_change(|s| {
            check(s, g)?;
            f(s)
        })
    })
}
pub(crate) fn retry_delay(value: &str, now: u64) -> Option<u64> {
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds.saturating_mul(1000));
    }
    chrono::DateTime::parse_from_rfc2822(value)
        .ok()
        .and_then(|d| u64::try_from(d.timestamp_millis()).ok())
        .map(|t| t.saturating_sub(now))
}
fn prepare_pull(s: &mut Store) {
    let account = s.account_mut().unwrap();
    account.needs_pull = true;
    let now = ms();
    if account.server_wait(now) > 0
        || account.network_retry_at > now
        || account
            .background_until
            .is_some_and(|t| t > std::time::Instant::now())
    {
        s.status = "retry".into();
    }
}

pub(super) fn deliver(g: u64, pull_first: bool) -> Result<(), ApiError> {
    dispatch(g, if pull_first { "login" } else { "archive" })
}
fn dispatch(g: u64, action: &'static str) -> Result<(), ApiError> {
    let _lock = DELIVERY.lock().map_err(|_| unavailable())?;
    let _arm = reconcile::Rearm(g);
    let op = Operation { g, action };
    deliver_locked(op, MirrorUse::Restore).inspect_err(|e| op.note_local(e))
}
// The caller still owns DELIVERY. An archive may have been skipped while
// frozen. Drain once, using the ordinary gates, independently of the delete
// response. A failure leaves work for the next ordinary delivery trigger.
fn resume_after_delete(g: u64) {
    let work = with_app(|app| {
        let s = app.sync_store()?;
        check(s, g)?;
        let a = &s.accounts[s.active.as_ref().unwrap()];
        Ok(a.pending_delete.is_none() && (a.needs_pull || !a.sealed.is_empty()))
    });
    if matches!(work, Ok(true)) {
        let op = Operation {
            g,
            action: "archive",
        };
        let _ = deliver_locked(op, MirrorUse::AfterDelete).inspect_err(|e| op.note_local(e));
    }
}
fn deliver_locked(op: Operation, mode: MirrorUse) -> Result<(), ApiError> {
    let pull_first = op.action != "archive";
    let g = op.g;
    let (pending, needs_pull) = with_app(|app| {
        let s = app.sync_store()?;
        check(s, g)?;
        let a = &s.accounts[s.active.as_ref().unwrap()];
        Ok((
            a.pending_delete.is_some(),
            a.needs_pull || s.names_need_pull(),
        ))
    })?;
    if pending && !pull_first {
        // Archive bursts cannot advance the timer or drain frozen batches.
        return Ok(());
    }
    op.endpoint()?;
    let c = client()?;
    if pull_first || needs_pull {
        op.read(&c, pending, mode)?;
    }
    loop {
        let next = with_app(|app| {
            let s = app.sync_store()?;
            check(s, g)?;
            let account = &s.accounts[s.active.as_ref().unwrap()];
            if account.pending_delete.is_some() {
                return Err(numbered(
                    ApiError::new(503, "user_sync_delete_pending", "删除结果待确认"),
                    s.deletion.id,
                ));
            }
            Ok(account.sealed.front().cloned())
        })?;
        let Some(batch) = next else { break };
        let request = c
            .post(format!("{}/merge", op.endpoint()?))
            .json(&batch.merge_body());
        with_app(|app| {
            let s = app.sync_runtime()?;
            check(s, g)?;
            s.mark_upload(std::time::Instant::now());
            Ok(())
        })?;
        op.write("upload", request)?;
        change(g, |s| {
            let a = s.account_mut().unwrap();
            if a.sealed.front() != Some(&batch) {
                return Err(stale());
            }
            a.acknowledge(&batch);
            s.names_sent(&batch);
            s.note_history_sync(ms());
            s.upload_resolved();
            s.status = "ready".into();
            Ok(())
        })?;
    }
    Ok(())
}
fn summary(s: &Store, present: &dyn Fn(&str) -> bool) -> Value {
    let account = s.active.as_ref().and_then(|u| s.accounts.get(u));
    let mut value = json!({"generation":s.generation,"status":s.label(),
      "enabled":s.enabled(),"uid":s.active.as_ref().filter(|_|!s.login_expired),"view":account.filter(|_|s.enabled()).map(|a|&a.view),"bindings":account.filter(|_|s.enabled()).map(|a|&a.bindings),
      // The "choose a previous name" list: each name once, preferring the
      // profile a present room member is already bound to (Rows::past_names).
      "past_names":account.filter(|_|s.enabled()).map(|a|a.view.past_names(|singer|a.bindings.iter()
        .any(|(member,profile)|*profile==singer.singer_id && present(member))))});
    s.project_delete(&mut value);
    value
}
pub(super) fn route(
    context: &Arc<HostContext>,
    identity: &Identity,
    method: &Method,
    body: &Value,
) -> Result<Value, ApiError> {
    let result = handle(context, identity, method, body);
    if let Err(error) = &result {
        let action = match body["action"].as_str() {
            Some("delete") => "delete",
            Some("clear") => "clear",
            Some("rename") => "rename",
            Some("bind") => "bind",
            Some("toggle") => "toggle",
            _ => return result,
        };
        Operation {
            g: body["generation"].as_u64().unwrap_or(0),
            action,
        }
        .note_local(error);
    }
    result
}

fn handle(
    context: &Arc<HostContext>,
    identity: &Identity,
    method: &Method,
    body: &Value,
) -> Result<Value, ApiError> {
    let current = || {
        let capture = |app: &AppState| {
            let mut result = summary(app.sync_store()?, &|member| app.sync_member_present(member));
            let snapshot = app
                .stats_enabled()
                .then(|| app.stats_settings_snapshot(&mut result))
                .transpose()?;
            if let Some(names) = app.host_past_names() {
                result["past_names"] = names;
            }
            Ok((result, snapshot))
        };
        let (mut value, mut pending) = with_app(|app| {
            app.native_authorize(identity, true)?;
            capture(app)
        })?;
        let mut can_refresh = true;
        while let Some(snapshot) = pending {
            snapshot.count(&mut value);
            #[cfg(test)]
            if let Some(commit) = AFTER_SETTINGS_COUNT.take() {
                commit();
            }
            let replacement = with_app(|app| {
                app.native_authorize(identity, true)?;
                // The command is done, and nobody sends it again for the sake
                // of its reply. Nothing can change while the lock is held.
                if *method == Method::POST {
                    if snapshot.data_changed(app).is_ok_and(|changed| !changed) {
                        return Ok(None);
                    }
                    let (mut latest, snapshot) = capture(app)?;
                    if let Some(snapshot) = snapshot {
                        snapshot.count(&mut latest);
                    }
                    return Ok(Some((latest, None)));
                }
                // Check the original identity and retake both views under the
                // same lock. The second count must pass a strict check.
                if !can_refresh {
                    snapshot.check(app)?;
                } else if snapshot.data_changed(app)? {
                    return capture(app).map(Some);
                }
                Ok(None)
            })?;
            let Some(next) = replacement else {
                break;
            };
            (value, pending) = next;
            can_refresh = false;
        }
        Ok(value)
    };
    if *method == Method::GET {
        return current();
    }
    if *method != Method::POST {
        return Err(ApiError::new(405, "method", "GET/POST"));
    }
    let g = body["generation"].as_u64().ok_or_else(stale)?;
    let action = body["action"].as_str().unwrap_or("");
    let id = body["singer_id"].as_str().unwrap_or("");
    let (waiting_for_target, flight) = with_app(|app| {
        app.native_authorize(identity, true)?;
        let s = app.sync_store()?;
        if s.generation != g || s.root.is_empty() || s.active.is_none() || s.login_expired {
            return Err(stale());
        }
        let same = s.pending_target().is_some_and(|target| {
            (action == "clear" && target.is_empty()) || (action == "delete" && target == id)
        });
        let waiting = same.then_some(s.deletion.id);
        let flight = if same {
            app.native()
                .sync_check
                .as_ref()
                .filter(|f| f.g == g)
                .cloned()
        } else {
            None
        };
        if let Some(f) = &flight {
            f.manual.store(true, Ordering::Release);
        }
        Ok((waiting, flight))
    })?;
    if (action.starts_with("stats_") || action == "remote_account_records")
        && with_app(|app| {
            if !app.stats_enabled() {
                return Ok(false);
            }
            app.native_authorize(identity, true)?;
            app.stats_manage(g, action, body, ms())?;
            if action == "stats_erase" {
                app.stats_arm_drain(super::host_mono_ms() as u64);
            }
            Ok(true)
        })?
    {
        return current();
    }
    if action == "remote_names" {
        let allow = body["enabled"].as_bool().ok_or_else(stale)?;
        let suppress = body
            .get("suppress_prompt")
            .map(|v| v.as_bool().ok_or_else(stale))
            .transpose()?;
        return change(g, |s| {
            if let Some(suppress) = suppress {
                if !s.qr_prompt {
                    return Err(stale());
                }
                s.suppress_remote_names_prompt = suppress;
            }
            s.qr_prompt = false;
            s.account_mut().unwrap().allow_remote_names = allow;
            Ok(json!({"enabled":allow}))
        });
    }
    if action == "restore" {
        with_app(|app| {
            if app.stats_enabled() {
                let _ = app.stats_manual(g);
            }
            Ok(())
        })?;
        dispatch(g, "restore")?;
        return current();
    }
    // A switch-off must fence the generation even during a slow check.
    let _lock = if action == "toggle" {
        None
    } else {
        Some(DELIVERY.lock().map_err(|_| unavailable())?)
    };
    with_app(|app| app.stats_refuse_v1(action, id))?;
    match action {
        "toggle" => {
            let enabled = body["enabled"].as_bool().ok_or_else(stale)?;
            let next = with_app(|app| {
                app.sync_change(|s| {
                    if s.generation != g {
                        return Err(stale());
                    }
                    if s.enabled() == enabled {
                        return Ok(None);
                    }
                    s.generation += 1;
                    s.qr_prompt = false;
                    if enabled {
                        s.account_mut().unwrap().disabled = false;
                        prepare_pull(s);
                    } else {
                        s.account_mut().unwrap().disable();
                        s.cancel_items(None);
                    }
                    s.resume_delete();
                    Ok(enabled.then_some(s.generation))
                })
                .inspect(|_| reconcile::wake(app))
            })?;
            if let Some(g) = next {
                context
                    .spawn("user-sync-enable", move || {
                        let _ = dispatch(g, "enable");
                    })
                    .map_err(|_| unavailable())?;
            }
        }
        "rename" => change(g, |s| {
            if s.rename_profile(id, body["name"].as_str().unwrap_or(""), ms()) {
                Ok(())
            } else {
                Err(ApiError::invalid("Invalid name"))
            }
        })?,
        "bind" => with_app(|app| {
            check(app.sync_store()?, g)?;
            let version = body["version"].as_str().unwrap_or("");
            let member = body["member"].as_str();
            match body["name"].as_str().filter(|_| id.is_empty()) {
                Some(name) => app.sync_bind_name(name, version, member, ms()),
                None => app.sync_bind(id, version, member, ms()),
            }
        })?,
        "reimport" | "readd" => {
            let key = body["id"].as_str().unwrap_or("");
            let cookie = with_app(|app| {
                let s = app.sync_store()?;
                check(s, g)?;
                let view = &s.accounts[s.active.as_ref().unwrap()].view;
                if !(if action == "reimport" {
                    view.favlists.iter().any(|f| f.media_id == key)
                } else {
                    view.sources.iter().any(|v| v.source_uid == key)
                }) {
                    return Err(stale());
                }
                Ok(app.native().cookie.clone())
            })?;
            let (path, body) = if action == "readd" {
                ("/api/gatcha/uids/add", json!({"uid":key,"queue":true}))
            } else {
                let client = crate::bilibili_service::BilibiliHttpClient::for_video(
                    &cookie,
                    crate::native_video::USER_AGENT,
                    "https://www.bilibili.com/",
                    5000,
                )
                .map_err(|_| unavailable())?;
                let info = client
                    .get_api_json(
                        &format!("https://api.bilibili.com/x/v3/fav/folder/info?media_id={key}"),
                        "收藏夹信息不可用",
                    )
                    .map_err(|_| unavailable())?;
                let uid = info["data"]["upper"]["mid"]
                    .as_u64()
                    .filter(|v| *v > 0)
                    .ok_or_else(unavailable)?;
                (
                    "/api/gatcha/favlist",
                    json!({"uid":uid.to_string(),"folder_ids":[key],"queue":true}),
                )
            };
            super::library::enqueue_restored(identity, path, &body, g)?;
        }
        "delete" | "clear" => {
            let _arm = reconcile::Rearm(g);
            let target = if action == "clear" {
                ""
            } else {
                if !uuid4(id) {
                    return Err(ApiError::invalid("Invalid singer"));
                }
                id
            };
            let op = Operation {
                g,
                action: if target.is_empty() { "clear" } else { "delete" },
            };
            let (pending, same, removed) = with_app(|app| {
                let s = app.sync_store()?;
                check(s, g)?;
                if waiting_for_target.is_some_and(|n| n != s.deletion.id) {
                    return Err(stale());
                }
                let view = &s.accounts[s.active.as_ref().unwrap()].view;
                let removed = s.deletion.result == Some("removed");
                if waiting_for_target.is_some()
                    && removed
                    && if target.is_empty() {
                        view.count() != 0
                    } else {
                        view.singers.iter().any(|row| row.singer_id == target)
                    }
                {
                    return Err(stale());
                }
                Ok((
                    s.pending_target().is_some(),
                    (s.pending_target() == Some(target)).then_some(s.deletion.id),
                    removed,
                ))
            })?;
            let answer = |number: u64| {
                let value = current().map_err(|e| numbered(e, number))?;
                if value["generation"] != g || value["delete_id"] != number {
                    return Err(numbered(stale(), number));
                }
                Ok(value)
            };
            // DELIVERY is now ours. A check already in flight at admission
            // also owns the answer to this click, including a refused write.
            if let Some(f) = flight {
                f.result
                    .get()
                    .ok_or_else(stale)?
                    .clone()
                    .map_err(|e| check_failed(e, waiting_for_target))?;
            }
            if let Some(number) = waiting_for_target
                && !pending
                && removed
            {
                return answer(number);
            }
            let before = |e| if pending { check_failed(e, same) } else { e };
            let url = op.endpoint().map_err(before)?;
            let c = client().map_err(before)?;
            if pending {
                let removed = op.read(&c, true, MirrorUse::CheckOnly).map_err(before)?;
                if removed.as_deref() == Some(target) {
                    resume_after_delete(g);
                    return answer(same.ok_or_else(stale)?);
                }
                // The read was complete, but an upload may still arrive.
                if with_app(|app| Ok(app.sync_store()?.pending_target().is_some()))? {
                    let open = ApiError::new(503, "user_sync_delete_pending", "删除结果待确认");
                    return Err(before(open));
                }
            }
            let number = change(g, |s| Ok(s.begin_delete(target))).inspect_err(|_| {
                if pending {
                    resume_after_delete(g);
                }
            })?;
            let result = remove(op, &c, &url, target);
            resume_after_delete(g);
            result.map_err(|e| numbered(e, number))?;
            return answer(number);
        }
        _ => return Err(ApiError::invalid("Unknown action")),
    }
    current()
}
/// Sends a deletion that `begin_delete` has saved. No target is the account.
fn remove(op: Operation, c: &Client, url: &str, target: &str) -> Result<(), ApiError> {
    let url = if target.is_empty() {
        url.to_owned()
    } else {
        format!("{url}/singers/{target}")
    };
    let sent = std::time::Instant::now();
    op.write("delete", c.delete(url))?;
    // Another Host may have added to the account since: clear it only once.
    op.deleted(sent, if target.is_empty() { 0 } else { 3 })
}

/// Why the v1 half of a deletion goes on later.
#[derive(Debug)]
pub(super) struct Unfinished {
    pub error: ApiError,
    /// Nothing failed. The service could still undo a deletion, and the error
    /// says how long that lasts.
    pub waits: bool,
}
impl From<ApiError> for Unfinished {
    fn from(error: ApiError) -> Self {
        Self {
            error,
            waits: false,
        }
    }
}

/// The v1 half of a deletion in the account statistics: every previous name
/// that reads the same, or the whole account. Each step is saved, so that a
/// restart goes on where it stopped. Repeating a deletion changes nothing.
pub(super) fn erase_names(i: &stats_v2::cloud::Identity) -> Result<(), Unfinished> {
    let g = i.generation;
    let saved = |r: Result<(), &str>| {
        r.map_err(|e| match e {
            "account_changed" => stale(),
            _ => unavailable(),
        })
    };
    let next = || with_app(|app| app.stats_legacy_next(i).map_err(|_| stale()));
    let _lock = DELIVERY.lock().map_err(|_| unavailable())?;
    let _arm = reconcile::Rearm(g);
    let c = client()?;
    let mut op = Operation {
        g,
        action: "delete",
    };
    let pending = || {
        with_app(|app| {
            let s = app.sync_store()?;
            check(s, g)?;
            Ok(s.pending_target().map(str::to_owned))
        })
    };
    // The next deletion would take the place of one that is still open.
    let settled = || match with_app(|app| Ok(reconcile::due(app.sync_store()?)))? {
        Some(wait) => Err(Unfinished {
            error: delivery::undecided(wait),
            waits: true,
        }),
        None => Ok(()),
    };
    // This Host may never have read or written the v1 account.
    change(g, |s| {
        s.account_mut();
        Ok(())
    })?;
    let first = next()?;
    if let Some(open) = pending()?
        && first != Some(None)
        && first.flatten() != Some(open)
        && with_app(|app| Ok(app.sync_store()?.deletion.retries_left > 0))?
    {
        // The Host still repeats this one for somebody else.
        settled()?;
    }
    if next()?.is_none() {
        // Another Host may have added the name since the last read.
        op.read(&c, pending()?.is_some(), MirrorUse::Restore)?;
        settled()?;
        with_app(|app| saved(app.stats_legacy_found(i)))?;
    }
    while let Some(target) = next()?.flatten() {
        if target.is_empty() {
            op.action = "clear";
        }
        let url = op.endpoint()?;
        // A deletion whose reply was lost comes first, whoever started it.
        if pending()?.is_some() {
            let gone = op.read(&c, true, MirrorUse::CheckOnly)?;
            settled()?;
            if gone.is_some() {
                // The list no longer names it.
                continue;
            }
        }
        change(g, |s| Ok(s.begin_delete(&target)))?;
        if let Err(e) = remove(op, &c, &url, &target) {
            // Done, but an upload without an answer may still arrive.
            if with_app(|app| Ok(app.sync_store()?.deletion.next.is_some()))? {
                settled()?;
            }
            return Err(e.into());
        }
        with_app(|app| saved(app.stats_legacy_gone(i, Some(&target))))?;
    }
    with_app(|app| saved(app.stats_legacy_gone(i, None)))?;
    resume_after_delete(g);
    Ok(())
}

pub(super) fn imported(app: &mut AppState, value: &Value, folders: bool) -> Result<(), ApiError> {
    if !app.sync_store()?.records_locally() {
        return Ok(());
    }
    let now = ms();
    let mut rows = Rows::default();
    if folders {
        rows.favlists = value["imported_media_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| decimal(id))
            .map(|id| Favlist {
                media_id: id.into(),
                imported_at: now,
            })
            .collect();
    } else if let Some(uid) = value["uid"].as_str().filter(|s| decimal(s)) {
        rows.sources.push(Source {
            source_uid: uid.into(),
            added_at: now,
        });
    }
    if rows.count() > 0 {
        app.sync_change(|s| {
            s.account_mut().unwrap().record(rows);
            Ok(())
        })?;
    }
    Ok(())
}
