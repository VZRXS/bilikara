// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Closed diagnostic projections of the authoritative Host session.
use crate::app_state::{PlaylistItem, native_session::NativeSession};
use serde_json::{Value, json};

const KEYS: &[&str] = include!(concat!(env!("OUT_DIR"), "/diagnostic_keys.rs"));

fn known_key(key: &str) -> bool {
    key.len() <= 96 && KEYS.binary_search(&key).is_ok()
}

fn known_code(code: &str) -> bool {
    if code.is_empty() || code.len() > 64 {
        return false;
    }
    // Most displayed codes have an exact catalog entry. Others are stable R1,
    // local-pipeline or bridge codes with a more general translated message.
    known_key(&format!("cast.error.{code}"))
        || known_key(&format!("ktv.error.{code}"))
        || [
            ("purek_", "cast.receiverError"),
            ("cast_", "cast.receiverError"),
            ("ktv_", "ktv.error"),
        ]
        .iter()
        .any(|(prefix, scope)| {
            code.strip_prefix(prefix)
                .is_some_and(|suffix| known_key(&format!("{scope}.{suffix}")))
        })
        || matches!(
            code,
            "cancelled"
                | "no_interfaces"
                | "discovery_unavailable"
                | "socket_bind"
                | "multicast_join"
                | "search_send"
                | "route_unavailable"
                | "http_initialization"
                | "connect"
                | "io"
                | "http_status"
                | "invalid_utf8"
                | "unavailable"
                | "authorization_required"
                | "invalid_url"
                | "external_control"
                | "invalid_xml"
                | "response_too_large"
                | "xml_too_deep"
                | "not_renderer"
                | "missing_av_transport"
                | "invalid_service"
                | "advertisement_source_mismatch"
                | "route_not_local"
                | "invalid_soap"
                | "invalid_time"
                | "cast_cache_failed"
                | "cast_native_output_active"
                | "cast_not_waiting"
                | "cast_recovering"
                | "cast_not_recovering"
                | "cast_preferences_write_failed"
                | "cast_receiver_volume_failed"
                | "cast_reconnect_superseded"
                | "purek_address_confirmation_required"
                | "cast_cancelled"
                | "cast_not_authorized"
                | "cast_output_backend_unavailable"
                | "cast_output_capabilities_unverified"
                | "cast_output_interrupted"
                | "cast_output_no_av_transport"
                | "cast_output_no_connection_manager"
                | "cast_output_codec"
                | "cast_output_local_format"
                | "cast_output_foreground_required"
                | "cast_output_notification_stop"
                | "cast_output_no_video_format"
                | "cast_output_not_requested"
                | "cast_output_request_rejected"
                | "cast_output_no_delivery"
                | "cast_output_not_selected"
                | "cast_output_pipeline"
                | "cast_output_thermal"
                | "cast_protocol_info"
                | "cast_receiver_fault"
                | "cast_stopped"
                | "cast_unavailable"
                | "qr_open_failed"
                | "network_switch_permission"
                | "network_switch_unsupported"
                | "diagnostics_busy"
                | "diagnostics_clipboard_too_large"
                | "diagnostics_copy_unavailable"
                | "diagnostics_share_unavailable"
        )
}

pub(super) fn recent_errors(value: &Value) -> Vec<Value> {
    let rows = value.as_array().map(Vec::as_slice).unwrap_or_default();
    rows[rows.len().saturating_sub(20)..]
        .iter()
        .filter_map(|row| {
            let key = row["key"].as_str().filter(|key| known_key(key))?;
            Some(json!({"key":key,"code":row["code"].as_str().filter(|code| known_code(code))}))
        })
        .collect()
}

fn stage(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        matches!(
            *s,
            "route"
                | "description"
                | "connection_manager"
                | "authorization"
                | "revalidation"
                | "receiver_lost"
                | "receiver_stalled"
                | "transport_stopped"
                | "media_preparation"
                | "media_pipeline"
                | "before_play"
                | "starting"
                | "not_requested"
                | "request_rejected_or_interrupted"
                | "delivered_unverified"
                | "pipeline"
                | "control"
        )
    })
}

pub(super) fn snapshot(session: &NativeSession, current: Option<&PlaylistItem>) -> Value {
    let cast = &session.cast;
    let room = cast.room_snapshot();
    let output = session.media_output_projection(true, current);
    let retry = &room["auto_reconnect"];
    let wait = &room["waiting_network"];
    let failure = &output["failure"];
    json!({
        "cast":{
            "phase":room["phase"], "connected":cast.connected, "owns_playback":cast.owns_playback,
            "busy":{"active":cast.busy(),"room_busy":cast.room_busy,"control_busy":cast.control_busy,"pending":cast.pending.is_some(),
                "pipeline_running":cast.pipeline_running,"self_test_running":cast.self_test.running,
                "reconnect":cast.reconnect.is_some(),"local_output_owns_playback":session.local_output.controller.owns_playback},
            "error_code":cast.error_code.as_deref().or(cast.track_error).filter(|code| known_code(code)),
            "auto_reconnect":retry.is_object().then(||json!({"attempt":retry["attempt"].as_u64(),"limit":retry["limit"].as_u64()})),
            "waiting_network":wait.is_object().then(||json!({"remaining_ms":wait["remaining_ms"].as_u64(),
                "limit_ms":wait["limit_ms"].as_u64(),"attempts":wait["attempts"].as_u64(),
                "route_status":cast.wait_route_status(),
                "cause":wait["cause"].as_str().filter(|code| known_code(code))}))
        },
        "cast_connection":{"connected":cast.connected,"busy":room["busy"],"error_code":room["error_code"].as_str().filter(|code| known_code(code)),
            "error_stage":stage(&room["error_stage"]),"room_present":cast.room.is_some(),"room_kind":room["room_kind"]},
        "media_output":{"target":output["target"],"status":output["status"],"authorized":output["authorized"],
            "failure":failure.is_object().then(||json!({"stage":stage(&failure["stage"]),"code":failure["code"].as_str().filter(|code| known_code(code))}))},
        "ktv_assistance":session.ktv.diagnostic_snapshot()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_errors_preserve_exact_handoff_codes() {
        for (key, code) in [
            ("cast.receiverError.busy", "cast_native_output_active"),
            ("cast.receiverError.network", "cast_network"),
            ("cast.error.cast_cancelled", "cast_cancelled"),
            ("ktv.error.receiver_connected", "ktv_receiver_connected"),
            ("ktv.error.scan_required", "ktv_scan_required"),
            ("castRecovery.title", "cast_recovering"),
            ("castRecovery.title", "cast_not_recovering"),
        ] {
            let row = json!({"key":key, "code":code});
            assert_eq!(recent_errors(&json!([row])), vec![row]);
        }
        let row =
            json!({"key":"cast.receiverError.busy", "code":"cast_native_output_active_private"});
        assert_eq!(recent_errors(&json!([row]))[0]["code"], Value::Null);
    }
}
