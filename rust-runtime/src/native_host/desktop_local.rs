//! Parent-shell-only media lease. Desktop retains one AppState in its Host
//! child; the shell can open only the currently claimed immutable artifacts.
//! Never route this through the ordinary Host/Remote JSON API.
use super::{ApiError, HostContext, android_local::{PinnedInputs, Program}, token};
use crate::experimental_libav::LocalPcm;
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) struct Lease {
    id: String,
    inputs: PinnedInputs,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Status,
    Acquire { client_id: String, program: Program },
    Valid { lease: String },
    Release { lease: String },
}

pub(super) fn request(context: &HostContext, body: Value) -> Result<Value, ApiError> {
    let request: Request = serde_json::from_value(body)
        .map_err(|_| ApiError::invalid("Invalid native local media operation"))?;
    let companion = crate::media_routing::local_playback_companion();
    let mut slot = context.local_media.lock()
        .map_err(|_| ApiError::invalid("Local media lease unavailable"))?;
    match request {
        Request::Status => Ok(json!({"available": companion.is_some_and(LocalPcm::available)})),
        Request::Acquire { client_id, program } => {
            if slot.is_some() { return Err(ApiError::new(409, "media_busy", "Native media lease still active")); }
            if client_id.is_empty() || client_id.len() > 128 {
                return Err(ApiError::invalid("Invalid native media client"));
            }
            let companion = companion.filter(|path| LocalPcm::available(path))
                .ok_or_else(|| ApiError::new(503, "native_local_unavailable", "Native media unavailable"))?;
            let inputs = PinnedInputs::open(&context.cache_root, client_id, program)
                .ok_or_else(|| ApiError::new(409, "stale_program", "Playback changed"))?;
            let id = token()?;
            let result = json!({"lease":id,"video":inputs.video,"audio":inputs.audio,"companion":companion});
            *slot = Some(Lease { id, inputs });
            Ok(result)
        }
        Request::Valid { lease } => Ok(json!({"valid": slot.as_ref()
            .is_some_and(|current| current.id == lease && current.inputs.valid())})),
        Request::Release { lease } => {
            if slot.as_ref().is_some_and(|current| current.id == lease) {
                drop(slot.take());
            }
            Ok(json!({"released":true}))
        }
    }
}
