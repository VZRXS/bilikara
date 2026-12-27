// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Private Host credential, deliberately outside snapshots, sync and diagnostic config files.
use super::*;
use crate::cloudflare_service::AppendAuthorization;
use crate::native_host_storage::{publish_sidecar, regular_sidecar};

const FILE: &str = "pool-contributor.key";

fn storage_error() -> ApiError {
    ApiError::new(
        503,
        "contributor_storage",
        "Contributor key storage unavailable",
    )
}

fn valid(key: &str) -> bool {
    key.len() <= 512
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn read(directory: &Path) -> Result<String, ApiError> {
    use std::io::Read;
    let path = directory.join(FILE);
    regular_sidecar(&path).map_err(|_| storage_error())?;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(_) => return Err(storage_error()),
    };
    let mut key = String::new();
    file.take(513)
        .read_to_string(&mut key)
        .map_err(|_| storage_error())?;
    if !valid(&key) {
        return Err(storage_error());
    }
    Ok(key)
}

pub(super) fn configured(directory: &Path) -> Result<bool, ApiError> {
    Ok(!read(directory)?.is_empty())
}

pub(super) fn authorization(directory: &Path) -> AppendAuthorization {
    AppendAuthorization::bearer(&read(directory).unwrap_or_default())
}

// Caller serializes changes under the Host authorization check.
pub(super) fn settings(directory: &Path, method: &Method, body: &Value) -> Result<Value, ApiError> {
    let configured = match *method {
        Method::GET => configured(directory)?,
        Method::POST => {
            let key = body["key"]
                .as_str()
                .filter(|key| valid(key))
                .ok_or_else(|| ApiError::invalid("Invalid contributor key"))?;
            publish_sidecar(directory, &directory.join(FILE), key.as_bytes())
                .map_err(|_| storage_error())?;
            !key.is_empty()
        }
        _ => return Err(ApiError::new(405, "method", "Unsupported method")),
    };
    Ok(json!({"configured":configured}))
}
