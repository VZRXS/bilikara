// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Resolve local IDs under AppState. The cache worker opens the file later.
use super::{ApiError, Identity, Reason, authorized, query};
use crate::{
    app_state::{AppState, AppStateRequest},
    native_host::now,
};
use serde::Deserialize;
use serde_json::Value;

#[cfg(test)]
mod tests;

fn conflict(code: &'static str) -> ApiError {
    ApiError::new(409, code, code)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaylistRequest {
    local_video: Selection,
    position: String,
    allow_repeat: bool,
    #[serde(default)]
    requester_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    device_id: String,
    file_id: String,
}

fn singer(
    app: &mut AppState,
    identity: &Identity,
    host: bool,
    name: &str,
) -> Result<(String, String), ApiError> {
    let requested = app
        .native_requester(identity, if host { name } else { "" })
        .map_err(|_| conflict("identity_required"))?;
    let snapshot = app.native_core_snapshot()?;
    let user = snapshot
        .session_user_entries
        .iter()
        .find(|u| (host && requested.is_empty()) || u.name == requested)
        .ok_or_else(|| conflict("session_user_not_found"))?;
    Ok((user.id.clone(), user.name.clone()))
}

pub(in crate::native_host) fn playlist_add(
    app: &mut AppState,
    identity: &Identity,
    body: Value,
) -> Result<Value, ApiError> {
    let request: PlaylistRequest =
        serde_json::from_value(body).map_err(|_| Reason::InvalidRequest)?;
    if !matches!(request.position.as_str(), "tail" | "next")
        || request.requester_name.chars().count() > 256
    {
        return Err(Reason::InvalidRequest.into());
    }
    let missing = || ApiError::new(404, "not_found", "not_found");
    let Selection { device_id, file_id } = request.local_video;
    if device_id != query::DEVICE || !super::valid_id(&file_id) {
        return Err(missing());
    }
    let (_, audience) = authorized(app, identity).map_err(|_| missing())?;
    let host = audience == query::Audience::Host;
    if !super::offers::may_request(app, &file_id, host)? {
        return Err(missing());
    }
    let item = app.local_library()?.selection(&file_id)?;
    let (user_id, requester) = singer(app, identity, host, &request.requester_name)?;
    if !request.allow_repeat
        && let Some(extra) = app.native_local_duplicate(&item, host)?
    {
        let mut error = conflict("duplicate_session_request");
        error.extra = extra;
        return Err(error);
    }
    app.ensure_local_checkpoint()?;
    let reset_av_delay = app.native().cache_policy.reset_offset_on_next;
    app.native_execute(AppStateRequest::AddItem {
        schema_version: 1,
        item,
        requester_user_id: Some(user_id),
        requester_name: requester,
        position: request.position,
        reset_av_delay,
        allow_repeat: request.allow_repeat,
        now: now(),
    })?;
    app.native_snapshot_for_client(host, identity)
}
