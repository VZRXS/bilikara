// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Host folder edits and LAN reads share the native session and library.
use super::*;
use crate::app_state::AppState;
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Add {
    expected_revision: u64,
    grant: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Remove {
    expected_revision: u64,
    folder_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Update {
    expected_revision: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    expected_revision: u64,
    sharing: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Register {
    grant: String,
}

pub(super) enum Edit {
    Register(Register),
    Add(Add),
    Remove(Remove),
    Update(Update),
    Settings(Settings),
}

fn error(status: u16, code: &'static str) -> ApiError {
    ApiError::new(status, code, code)
}

pub(in crate::native_host) fn public_error(internal: ApiError) -> ApiError {
    match internal.code.as_str() {
        "invalid_request" => invalid(),
        "local_missing" => error(404, "not_found"),
        "permission_lost" => error(403, "permission"),
        "offline" | "read_timeout" | "not_downloaded" => error(503, "unavailable"),
        _ => internal,
    }
}

fn invalid() -> ApiError {
    error(422, "invalid_file")
}

fn disabled() -> ApiError {
    error(403, "transfer_disabled")
}

fn owner<'a>(app: &'a mut AppState, identity: &Identity) -> Result<&'a mut Library, ApiError> {
    if identity.client.starts_with("native-internet:") {
        return Err(Reason::Forbidden.into());
    }
    app.native_authorize(identity, true)?;
    Ok(app.local_library()?)
}

fn change(
    app: &mut AppState,
    context: &HostContext,
    identity: &Identity,
    edit: Edit,
) -> Result<Value, ApiError> {
    let library = owner(app, identity)?;
    if library.damaged {
        return Err(error(503, "unavailable"));
    }
    let revision = library.folder_revision;
    let check = |v: u64| {
        if v == revision {
            Ok(())
        } else {
            Err(error(409, "library_changed"))
        }
    };
    let dir = &context.directory;
    match edit {
        Edit::Register(Register { grant }) => {
            return offers::exchange(app, &grant, Kind::Files, |app, registration| {
                worker::ensure(app.local_library()?, dir.clone(), context.stop.clone())?;
                let revision = app.local_library()?.revision;
                let file =
                    library::register_file(app, dir, registration).map_err(
                        |reason| match reason {
                            Reason::SourceChanged => invalid(),
                            other => other.into(),
                        },
                    )?;
                if app.local_library()?.revision != revision {
                    app.native().revision += 1;
                }
                Ok(file)
            });
        }
        Edit::Add(Add {
            grant,
            expected_revision,
        }) => {
            return offers::exchange(app, &grant, Kind::Tree, |app, registration| {
                check(expected_revision)?;
                worker::ensure(app.local_library()?, dir.clone(), context.stop.clone())?;
                library::register(app, dir, registration)?;
                app.native().revision += 1;
                Ok(json!({}))
            });
        }
        Edit::Remove(Remove {
            expected_revision,
            folder_id,
        }) => {
            check(expected_revision)?;
            if !library
                .registry
                .roots
                .iter()
                .any(|r| r.root_id == folder_id && !r.private && r.grant.kind == Kind::Tree)
            {
                return Err(error(404, "not_found"));
            }
            library.remove(dir, &folder_id)?;
            let _ = worker::ensure(library, dir.clone(), context.stop.clone());
        }
        Edit::Update(Update { expected_revision }) => {
            check(expected_revision)?;
            let ids = library.folder_ids();
            worker::ensure(library, dir.clone(), context.stop.clone())?;
            library.schedule(&ids, &id()?)?;
            return Ok(json!({}));
        }
        Edit::Settings(Settings {
            expected_revision,
            sharing,
        }) => {
            check(expected_revision)?;
            if library.registry.allow_lan == sharing {
                return Ok(json!({}));
            }
            library.set_allow_lan(dir, sharing)?;
        }
    }
    app.native().revision += 1;
    Ok(json!({}))
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(bytes).map_err(|_| invalid())
}

fn params(query: &str) -> Result<HashMap<String, String>, ApiError> {
    let mut params = HashMap::new();
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if params
            .insert(name.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(params)
}

fn number(params: &mut HashMap<String, String>, key: &str, default: u32) -> Result<u32, ApiError> {
    params
        .remove(key)
        .map_or(Ok(default), |v| v.parse().map_err(|_| invalid()))
}

fn read(identity: Identity, action: &str, query: &str, desktop: bool) -> Result<Value, ApiError> {
    let mut params = params(query)?;
    let offset = number(&mut params, "offset", 0)?;
    let page = match action {
        "folders" if params.is_empty() => {
            return with_app(|app| owner(app, &identity)?.folders(offset as usize));
        }
        "devices" => None,
        "search" => {
            let q = params.remove("q").unwrap_or_default();
            let limit = number(&mut params, "limit", 48)?;
            let device = params.remove("device_id");
            if device.as_deref().is_some_and(|id| id != query::DEVICE) {
                return Err(error(404, "not_found"));
            }
            Some(query::Page {
                q,
                offset,
                limit,
                scoped: device.is_some(),
            })
        }
        "folders" => return Err(invalid()),
        _ => return Err(error(404, "not_found")),
    };
    if !params.is_empty() {
        return Err(invalid());
    }
    let (snapshot, revision, access, audience, screen) = with_app(|app| {
        let (library, audience) = authorized(app, &identity)?;
        let snapshot = match &library.published {
            Some(view) => view.clone(),
            None => {
                let view = library.snapshot();
                library.published = Some(view.clone());
                view
            }
        };
        let (access, revision) = (library.access, library.revision);
        let session = app.native();
        let screen = query::Screen {
            casting: session.cast.owns_playback,
            unplayable: session.player_media.unplayable_pictures(),
        };
        Ok((snapshot, revision, access, audience, screen))
    })?;
    let result = snapshot.page(audience, desktop, &screen, revision, page)?;
    with_app(|app| {
        let (library, current) = authorized(app, &identity)?;
        if current != audience || access != library.access {
            return Err(Reason::Forbidden.into());
        }
        Ok(result)
    })
}

pub(super) fn edit(action: &str, bytes: &[u8]) -> Result<Edit, ApiError> {
    Ok(match action {
        "register" => Edit::Register(parse(bytes).map_err(|_| disabled())?),
        "add" => Edit::Add(parse(bytes)?),
        "remove" => Edit::Remove(parse(bytes)?),
        "update" => Edit::Update(parse(bytes)?),
        "settings" => {
            if parse::<Value>(bytes)?.get("accept_transfers").is_some() {
                return Err(disabled());
            }
            Edit::Settings(parse(bytes)?)
        }
        _ => return Err(error(404, "not_found")),
    })
}

/// Blocks for the record files, and on a phone for the system.
pub(super) fn apply(
    context: &HostContext,
    identity: &Identity,
    edit: Edit,
) -> Result<Value, ApiError> {
    let promotion = match &edit {
        Edit::Register(file) if source::installed() => Some((file.grant.clone(), None)),
        Edit::Add(add) if source::installed() => {
            Some((add.grant.clone(), Some(add.expected_revision)))
        }
        _ => None,
    };
    let publish = || {
        let writer = with_app(|app| Ok(owner(app, identity)?.writer.clone()))?;
        let guard = writer.lock().map_err(|_| Reason::BackendFailure)?;
        let result = with_app(|app| {
            if context.stop.load(Ordering::Acquire)
                || !Arc::ptr_eq(&writer, &owner(app, identity)?.writer)
            {
                return Err(Reason::Forbidden.into());
            }
            change(app, context, identity, edit)
        });
        drop(guard);
        result
    };
    if let Some((grant, revision)) = promotion {
        return offers::persist_selection(
            &grant,
            revision,
            |app| owner(app, identity).map(|_| ()),
            publish,
        );
    }
    let result = publish();
    if result.is_ok() && source::installed() {
        close_unused();
    }
    result
}

pub(in crate::native_host) async fn route(
    context: Arc<HostContext>,
    identity: Identity,
    request: Request<Body>,
    action: &str,
) -> Result<Response, ApiError> {
    use axum::http::Method;
    if !context.desktop && !source::installed() || identity.client.starts_with("native-internet:") {
        return Err(Reason::Forbidden.into());
    }
    let _permit = context
        .api_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| error(429, "busy"))?;
    let value = if request.method() == Method::GET {
        let action = action.to_owned();
        let query = request.uri().query().unwrap_or_default().to_owned();
        tokio::task::spawn_blocking(move || read(identity, &action, &query, context.desktop))
            .await
            .map_err(|_| Reason::BackendFailure)??
    } else {
        if request.method() != Method::POST || request.uri().query().is_some() {
            return Err(invalid());
        }
        let who = identity.clone();
        let host = state_task(move |app| app.native_authorize(&who, false)).await?;
        if matches!(action, "share" | "resume" | "stop" | "block") || action == "register" && !host
        {
            return Err(disabled());
        }
        if request
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .map(str::trim)
            != Some("application/json")
        {
            return Err(invalid());
        }
        let bytes = tokio::time::timeout(
            Duration::from_secs(5),
            axum::body::to_bytes(request.into_body(), 64 << 10),
        )
        .await
        .map_err(|_| invalid())?
        .map_err(|_| invalid())?;
        let edit = edit(action, &bytes)?;
        tokio::task::spawn_blocking(move || apply(&context, &identity, edit))
            .await
            .map_err(|_| Reason::BackendFailure)??
    };
    Ok(json_response(200, json!({"ok":true,"data":value})))
}

// Leave room for the response envelope, safe-integer counts and metadata.
// Measure serialized rows, including escapes, not characters in their labels.
pub(super) fn fits(bytes: &mut usize, row: &Value) -> bool {
    *bytes += 1 + serde_json::to_vec(row).expect("JSON value").len();
    *bytes < 64 * 1024 - 1024
}
