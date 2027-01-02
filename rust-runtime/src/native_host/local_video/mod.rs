// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Local library of the native Host. Only the shell names an original. The
//! Host page manages folders, admitted sessions can search and request.
mod add;
pub(super) use add::playlist_add;
pub(crate) use query::device;
pub(super) mod api;
mod cover;
mod desktop;
pub(super) mod importing;
pub(crate) mod input;
mod library;
pub(crate) mod media;
mod offers;
pub(crate) mod pace;
mod probe;
pub(crate) mod protection;
mod query;
pub(crate) mod readers;
mod reason;
mod scan;
mod shell;
pub mod source;
mod storage;
#[cfg(test)]
mod tests;
mod worker;

#[cfg(test)]
pub(crate) use tests::register_sources;

#[cfg(test)]
pub(super) fn test_path(path: &std::path::Path) -> serde_json::Value {
    serde_json::json!(desktop::NativePath(path.canonicalize().unwrap()))
}

use super::{
    ApiError, Body, HostContext, Identity, Request, Response, json_response, state_task, with_app,
};
use desktop::{Kind, NativePath};
pub(crate) use library::Library;
pub(crate) use reason::Reason;
pub use shell::{LocalVideos, Picked, Selection};

/// Native shell only. Use the same volume and file ID format on Windows
/// (including filesystems offering only the older file index).
#[cfg(windows)]
pub fn local_video_save_identity(file: &std::fs::File) -> Option<serde_json::Value> {
    desktop::object(file)
        .ok()
        .map(|object| serde_json::json!(object))
}
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn id() -> Result<String, Reason> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Reason::BackendFailure)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

fn valid_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn ready(context: &HostContext, mut library: Library) {
    // The cache pump starts before this Ready boundary. Resolve the trusted
    // optional companion once, outside the AppState lock.
    let local_split_ready = media::load().is_some();
    let _ = with_app(|app| {
        if library.has_private() {
            let mut keep = app.queued_local_files();
            app.retain_backup_files(&mut keep);
            let _ = library.release_private(&context.directory, &keep);
            if library.has_private() {
                offers::ensure(&mut library.offers, context)?;
            }
        }
        let keys = library.ids();
        // Recovery also sweeps covers after the last grant was revoked.
        // Library::load schedules it for every persisted registry.
        if library.repair || !keys.is_empty() {
            worker::ensure(
                &mut library,
                context.directory.clone(),
                context.stop.clone(),
            )?;
            library.schedule(&keys, &id()?)?;
        }
        app.local_video = Some(library);
        app.native().local_split_ready = local_split_ready;
        app.native().revision += 1;
        Ok(())
    });
    if source::installed() {
        close_unused();
    }
}

/// Give back the system's grants of removed sources, and of selections that
/// never became one. Include pending offers through promotion and old
/// bookmarks while a reader still owns the original grant.
fn close_unused() {
    let Ok(source) = source::platform() else {
        return;
    };
    // Serialize retention passes. Persist settles the platform handoff;
    // after that, the Host's token set protects the selection.
    static ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _order = ORDER.lock().unwrap_or_else(|p| p.into_inner());
    if let Ok(Some(tokens)) = with_app(|app| Ok(app.local_library()?.tokens())) {
        source.retain(&tokens);
    }
}

pub(super) fn close(dir: &std::path::Path) {
    offers::retire();
    worker::close(dir);
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Offer {
        kind: offers::Kind,
        path: NativePath,
    },
    RetireOffers {},
    CheckSave {
        target: NativePath,
    },
}

/// The operation can only read. A timed-out trial cannot commit later or
/// hold up the Tokio blocking pool when the Host shuts down.
async fn external<T: Send + 'static>(
    stop: Arc<AtomicBool>,
    check_save: bool,
    action: impl FnOnce(Arc<AtomicBool>) -> Result<T, Reason> + Send + 'static,
) -> Result<T, ApiError> {
    external_until(stop, check_save, Duration::from_secs(12), action).await
}

async fn external_until<T: Send + 'static>(
    stop: Arc<AtomicBool>,
    check_save: bool,
    timeout: Duration,
    action: impl FnOnce(Arc<AtomicBool>) -> Result<T, Reason> + Send + 'static,
) -> Result<T, ApiError> {
    use tokio::sync::oneshot;
    let (send, mut receive) = oneshot::channel();
    static TRIALS: readers::Budget = readers::Budget::new();
    let _reader = TRIALS
        .spawn("local-video-trial", move |cancel| {
            let _ = send.send(action(cancel));
        })
        .map_err(|reason| {
            if check_save && reason == Reason::ReadTimeout {
                ApiError::new(429, "busy", "busy")
            } else {
                reason.into()
            }
        })?;
    let until = std::time::Instant::now() + timeout;
    while !stop.load(Ordering::Acquire) {
        let remaining = until.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(Reason::ReadTimeout.into());
        }
        match tokio::time::timeout(remaining.min(Duration::from_millis(100)), &mut receive).await {
            Ok(result) => return Ok(result.map_err(|_| Reason::BackendFailure)??),
            Err(_) => continue,
        }
    }
    Err(Reason::Forbidden.into())
}

/// The system may end every access when the App leaves the screen. What a
/// trial tells after that, good or bad, counts for nothing: it runs again
/// after the return, and nobody has to select the videos a second time.
/// A trial may begin before the App is on screen again, but the system may
/// refuse it only for that: such a failure is no answer either.
async fn attended<T, F: Future<Output = Result<T, ApiError>>>(
    stop: &AtomicBool,
    trial: impl Fn() -> F,
) -> Result<T, ApiError> {
    let pause = || tokio::time::sleep(Duration::from_millis(50));
    loop {
        let begun = source::departures();
        let visible = source::foreground();
        let left = async {
            while source::departures() == begun {
                pause().await;
            }
        };
        tokio::select! {
            result = trial() => {
                let seen = visible && source::foreground();
                if source::departures() == begun && (seen || result.is_ok()) {
                    return result;
                }
            }
            () = left => {}
        }
        while !source::foreground() {
            if stop.load(Ordering::Acquire) {
                return Err(Reason::Forbidden.into());
            }
            pause().await;
        }
    }
}

struct Trial(Arc<AtomicBool>);
impl Trial {
    fn begin(flag: Arc<AtomicBool>) -> Result<Self, ApiError> {
        if flag.swap(true, Ordering::AcqRel) {
            return Err(ApiError::new(429, "busy", "busy"));
        }
        Ok(Self(flag))
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

async fn manage(context: Arc<HostContext>, command: Command) -> Result<Value, ApiError> {
    match command {
        Command::Offer { kind, path } => {
            offers::offer(context, kind.into(), offers::Input::Path(path)).await
        }
        Command::RetireOffers {} => {
            tokio::task::spawn_blocking(offers::retire)
                .await
                .map_err(|_| Reason::BackendFailure)?;
            Ok(json!({"ok":true}))
        }
        Command::CheckSave { target } => {
            let dir = context.directory.clone();
            external(context.stop.clone(), true, move |cancel| {
                protection::save(&dir, &target.0, &cancel)
            })
            .await
        }
    }
}

fn authorized<'a>(
    app: &'a mut crate::app_state::AppState,
    identity: &Identity,
) -> Result<(&'a mut Library, query::Audience), ApiError> {
    if identity.client.starts_with("native-internet:") {
        return Err(Reason::Forbidden.into());
    }
    let host = app
        .native_authorize(identity, false)
        .map_err(|_| Reason::Forbidden)?;
    if !host && !app.native_identity(identity)?["user_id"].is_string() {
        return Err(Reason::Forbidden.into());
    }
    let library = app.local_library()?;
    if !host && !library.registry.allow_lan {
        return Err(Reason::LanDisabled.into());
    }
    if library.damaged {
        return Err(Reason::Damaged.into());
    }
    Ok((
        library,
        if host {
            query::Audience::Host
        } else {
            query::Audience::Lan
        },
    ))
}

// A session or a winning binding may change while the private store is
// being read. Validate both sides of that unlocked operation.
fn checked_cover(
    identity: &Identity,
    id: &str,
    stop: &AtomicBool,
    fetch: impl FnOnce(&cover::Stored) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, ApiError> {
    let (mut snapshot, access, audience) = with_app(|app| {
        let (library, audience) = authorized(app, identity)?;
        Ok((library.snapshot(), library.access, audience))
    })?;
    let key = snapshot
        .cover(id, audience)
        .ok_or(Reason::LocalMissing)?
        .clone();
    let Some(bytes) = fetch(&key) else {
        with_app(|app| {
            let (library, current) = authorized(app, identity)?;
            if current == audience && library.access == access {
                library.retry_cover(&key.id);
            }
            Ok(())
        })?;
        return Err(Reason::LocalMissing.into());
    };
    // The file read and deduplication stay outside AppState. A concurrent
    // batch can change the winning binding even without revoking a grant.
    loop {
        let newer = with_app(|app| {
            let (library, current) = authorized(app, identity)?;
            if current != audience || library.access != access || stop.load(Ordering::Acquire) {
                return Err(Reason::Forbidden.into());
            }
            let now = library.snapshot();
            Ok((!Arc::ptr_eq(&now, &snapshot)).then_some(now))
        })?;
        let Some(now) = newer else { break };
        if now.cover(id, audience) != Some(&key) {
            return Err(Reason::LocalMissing.into());
        }
        snapshot = now;
    }
    Ok(bytes)
}

pub(super) async fn serve_cover(
    context: Arc<HostContext>,
    identity: Identity,
    request: Request<Body>,
    id: &str,
) -> Result<Response, ApiError> {
    use axum::http::Method;
    if !context.desktop && !source::installed() {
        return Err(Reason::Forbidden.into());
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD)
        || request.uri().query().is_some()
        || !valid_id(id)
    {
        return Err(Reason::InvalidRequest.into());
    }
    let _permit = context
        .api_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::new(429, "busy", "busy"))?;
    let head = request.method() == Method::HEAD;
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || {
        let bytes = checked_cover(&identity, &id, &context.stop, |key| {
            cover::read(&context.directory, key)
        })?;
        Response::builder()
            .header("content-type", "image/jpeg")
            .header("content-length", bytes.len())
            .header("cross-origin-resource-policy", "same-origin")
            .body(if head {
                Body::empty()
            } else {
                Body::from(bytes)
            })
            .map_err(|_| Reason::BackendFailure.into())
    })
    .await
    .map_err(|_| Reason::BackendFailure)?
}

/// For the supervising shell alone. Its path never reaches a page.
pub(super) async fn shell_route(
    context: Arc<HostContext>,
    identity: Identity,
    request: Request<Body>,
) -> Result<Response, ApiError> {
    if !context.desktop {
        return Err(Reason::Forbidden.into());
    }
    if !identity.loopback
        || context.shutdown_token.as_deref().is_none_or(|expected| {
            expected.is_empty()
                || request
                    .headers()
                    .get("x-bilikara-shutdown-token")
                    .and_then(|v| v.to_str().ok())
                    != Some(expected)
        })
    {
        return Err(Reason::HostOnly.into());
    }
    if request.method() != axum::http::Method::POST
        || request.uri().query().is_some()
        || request
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(';').next())
            .map(str::trim)
            != Some("application/json")
    {
        return Err(Reason::InvalidRequest.into());
    }
    let _permit = context
        .api_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::new(429, "busy", "busy"))?;
    let bytes = tokio::time::timeout(
        Duration::from_secs(5),
        axum::body::to_bytes(request.into_body(), 64 << 10),
    )
    .await
    .map_err(|_| Reason::InvalidRequest)?
    .map_err(|_| Reason::InvalidRequest)?;
    let command = serde_json::from_slice(&bytes).map_err(|_| Reason::InvalidRequest)?;
    let value = manage(context, command).await?;
    Ok(json_response(200, json!({"ok":true,"data":value})))
}
