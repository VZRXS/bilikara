// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What the clients see of the cast session.
//! No connection, output selection or playback state is owned by this adapter.
use super::*;

/// Codes that already say what a client shows.
const PUBLIC: &[&str] = &[
    "cast_authorization_required",
    "cast_busy",
    "cast_http",
    "cast_identity_changed",
    "cast_native_output_active",
    "cast_network",
    "cast_not_authorized",
    "cast_protocol",
    "cast_protocol_info",
    "cast_receiver_fault",
    "cast_renderer",
    "cast_stopped",
    "cast_unavailable",
];

// Clients get a few codes that name what a person can do. The cast snapshot and
// the report keep the exact one.
pub(super) fn public_error(code: &str) -> &str {
    match code {
        "cast_purek_address_confirmation_required" | "purek_address_confirmation_required" => {
            "purek_qr_invalid"
        }
        "cast_purek_cancelled" | "cancelled" | "cast_cancelled" => "cast_stopped",
        code if code.starts_with("purek_")
            || code.starts_with("cast_output_")
            || PUBLIC.contains(&code) =>
        {
            code
        }
        "cast_track_prepare_failed"
        | "cast_track_rejected"
        | "cast_track_no_delivery"
        | "cast_track_restore_failed"
        | "cast_live_rejected"
        | "cast_live_unsupported"
        | "cast_retry_live"
        | "cast_local_only"
        | "cast_media_unsupported_codec" => code,
        "cast_purek_qr_invalid" | "cast_purek_address_not_allowed" => "purek_qr_invalid",
        "cast_purek_authorization_rejected" | "cast_purek_authorization_required" => {
            "purek_authorization"
        }
        "authorization_required" => "cast_authorization_required",
        "cast_purek_identity_changed" | "cast_purek_route_changed" => "cast_identity_changed",
        "cast_purek_registration_unavailable"
        | "missing_av_transport"
        | "not_renderer"
        | "cast_renderer_unavailable" => "cast_renderer",
        "cast_purek_unavailable" | "unavailable" => "cast_unavailable",
        "cast_purek_http" | "http_status" => "cast_http",
        "cast_purek_description"
        | "invalid_xml"
        | "invalid_utf8"
        | "response_too_large"
        | "xml_too_deep"
        | "invalid_service"
        | "external_control"
        | "invalid_soap" => "cast_protocol",
        "cast_purek_resolve"
        | "cast_purek_route"
        | "route_unavailable"
        | "route_not_local"
        | "no_interfaces"
        | "connect"
        | "timeout"
        | "io"
        | "http_initialization" => "cast_network",
        "soap_fault" => "cast_receiver_fault",
        "cast_backend_unavailable" => "cast_output_backend_unavailable",
        "cast_receiver_unreachable"
        | "cast_network_wait_expired"
        | "cast_reconnect_exhausted"
        | "cast_receiver_stalled"
        | "cast_transport_stopped" => "cast_output_interrupted",
        _ => "cast_output_pipeline",
    }
}

fn public_protocol_error(code: &str) -> &str {
    match code {
        "connect" | "timeout" | "io" => "cast_network",
        "http_status" => "cast_http",
        "unavailable" => "cast_output_no_connection_manager",
        _ => "cast_protocol_info",
    }
}

impl State {
    /// The compatibility test holds local playback while it probes the receiver; it is neither
    /// an output being stopped nor an ordinary requested network output.
    fn self_test_owns_output(&self) -> bool {
        self.self_test.running && self.owns_playback && !self.self_test_handoff_active
    }

    fn status(&self) -> &'static str {
        if self.error_code.as_deref() == Some("missing_av_transport") {
            "unsupported"
        } else if self.error_code.is_some() || self.room_error.is_some() {
            "error"
        } else if self.self_test_owns_output() {
            "probing"
        } else if self.owns_playback && !self.output_enabled {
            "stopping"
        } else if !self.owns_playback
            && (self.capability_probe_running || matches!(self.control, Some(Control::Probe)))
        {
            "probing"
        } else if self.phase == Phase::Connecting || self.room_busy {
            "starting"
        } else if self.connected
            && self.output_enabled
            // A failed capability query is advisory when a successor has
            // already reserved output, and actionable while the room is idle.
            && (self.owns_playback || self.protocol_error.is_none())
            && self.receiver_state == Some("stopped")
            && !self.delivered
        {
            "waiting"
        } else if self.control_busy {
            if self.paused { "starting" } else { "pausing" }
        } else if self.owns_playback {
            if self.paused {
                "paused"
            } else if self.delivered {
                "streaming"
            } else {
                "starting"
            }
        } else if self.connected {
            if self.capability_unverified() {
                "unverified"
            } else if self.output_enabled {
                "waiting"
            } else {
                "authorized"
            }
        } else {
            "stopped"
        }
    }

    /// Whether DSP settings can reach the receiver without file regeneration.
    fn live_l1(&self) -> bool {
        self.l1 && self.mode == Mode::Live
    }

    /// L2 composited, L1 (DSP audio with copied video), L0 (raw T3).
    pub(super) fn pipeline_level(&self) -> Option<&'static str> {
        self.owns_playback.then(|| {
            if self.composited.is_some() {
                "L2"
            } else if self.l1 {
                "L1"
            } else {
                "L0"
            }
        })
    }

    pub(crate) fn pipeline_reason(&self) -> Option<&'static str> {
        if self.phase == Phase::WaitingNetwork {
            return Some("waiting_network");
        }
        if self.owns_playback && self.composited.is_some() {
            return self.composite_fallback;
        }
        (self.owns_playback && !self.l1).then(|| {
            self.l1_refusal.unwrap_or(match self.mode {
                Mode::File => "file_mode",
                _ => "l1_unavailable",
            })
        })
    }

    pub(crate) fn output_projection(
        &self,
        host: bool,
        current: Option<&crate::app_state::PlaylistItem>,
    ) -> Value {
        // The continuous picture still sends a waiting card over the same URI.
        let mut status = self.status();
        if self.composited.is_some()
            && matches!(status, "streaming" | "paused")
            && current.is_none_or(|item| item.cache_status != "ready")
        {
            status = "waiting";
        }
        let mut projection = json!({"schema_version":1,
            "target":if self.owns_playback {"cast"} else {"local"},
            "requested_target":if self.output_enabled || self.self_test_owns_output() || (self.connected && self.aside.is_some()) {"cast"} else {"local"},
            "status":status,"available":super::media::output_available(),
            "authorized":self.connected,"can_manage":host,"experimental":true,"qualified":false,
            "busy":self.phase != Phase::WaitingNetwork && (self.reconnect.is_some() || self.room_busy || self.pending.is_some() || self.control_busy || self.self_test_owns_output()),
            "desired_playing":self.output_enabled && !self.paused,"position":self.position,"duration":self.duration,
            "transition_remaining_ms":0,"pipeline_level":self.pipeline_level(),
            "delivery_mode":self.owns_playback.then_some(self.mode),
            "delivery_reason":self.owns_playback.then(|| self.delivery_reason()),
            // File delivery bakes delay/pitch into the file: whether a regenerated
            // file is pending, and the values the receiver's current file carries.
            "file_regenerating":self.owns_playback && self.mode == Mode::File && self.file_regenerating,
            "file_settings":(self.owns_playback && self.mode == Mode::File).then_some(()).and(self.file_settings)
                .map(|(offset, key)| json!({"av_offset_ms":offset,"key_shift":key})),
            // The committed settings rebuild, for this connection and current item.
            "file_applied":self.file_applied.as_ref()
                .filter(|applied| self.owns_playback && self.mode == Mode::File
                    && applied.connection == self.operation
                    && current.is_some_and(|item| item.id == applied.item_id))
                .map(|applied| json!({"sequence":applied.sequence,"item_id":applied.item_id,
                    "av_offset_ms":applied.av_offset_ms,"key_shift":applied.key_shift})),
            "volume_control":self.volume_control(),
            "receiver_volume":self.receiver_volume_connection()
                .or_else(|| self.receiver_volume.reconnecting().then_some(self.operation))
                .map(|connection| json!({
                    "connection":connection,
                    "level":self.receiver_volume.level(),
                    "requested_level":self.receiver_volume.requested_level(),
                    "unconfirmed":self.receiver_volume.unconfirmed(),
                    "reconnecting":self.receiver_volume.reconnecting()
                })),
            "volume_error":(self.owns_playback && !self.volume_host_gain && self.receiver_volume.failed)
                .then_some("cast_receiver_volume_failed"),
            "pipeline_reason":self.pipeline_reason(),
            // Shared by Host and Remote controls: the stage and time left come
            // from the session, never from a client clock.
            "recovery":self.recovery(),
            "audio_track_switch":if !self.owns_playback {"local"} else if self.switching_track || matches!(self.control, Some(Control::FileTrack { .. })) {"switching"}
                else if self.phase != Phase::Active || self.control_busy || !self.delivered {"pending"}
                else if self.l1 {"direct"} else if self.mode == Mode::File {"remux"} else {"file_required"},
            "picture":self.picture,"composite_encoder":self.composited,
            "composite_reason":if self.connected {self.composite_refusal} else {None},
            "composite_slower":self.connected && self.composite_slower,
            "receiver_capabilities":if self.connected {self.receiver_capabilities()} else {Value::Null},
            "stream_generation":self.generation.max(self.room_generation),"producer_eof":false,"preview_tail_sequence":null,
            "offset_mode":match self.offset_mode {bilikara_rust::output_audio::OffsetMode::Splice=>"splice",bilikara_rust::output_audio::OffsetMode::Gradual=>"gradual"},"last_error":self.output_error(),
            "measured_adjust_latency_ms":null,"position_source":"sender_estimate",
            "thermal_status":null,"thermal_headroom":null,
            "failure":if host {self.failure()} else {Value::Null}});
        if let Some(handoff) = self.room_handoff(host, current) {
            projection["room_handoff"] = handoff;
        }
        if status == "waiting" {
            match current.map(|i| i.cache_status.as_str()) {
                None => projection["waiting_reason"] = json!("song"),
                Some("failed") => {
                    projection["waiting_reason"] = json!("cache_failed");
                    projection["last_error"] = json!("cast_cache_failed");
                }
                Some("ready") => {}
                Some(_) => projection["waiting_reason"] = json!("cache"),
            }
        }
        projection
    }

    fn failure(&self) -> Value {
        self.output_failure
            .as_ref()
            .map(|(code, stage)| (public_error(code), *stage))
            .or_else(|| self.room_error_projection())
            .map(|(code, stage)| json!({"stage":stage,"code":code}))
            .unwrap_or(Value::Null)
    }

    fn room_error_projection(&self) -> Option<(&str, &str)> {
        if self.room_error.is_none()
            && self
                .output_failure
                .as_ref()
                .is_some_and(|(code, _)| self.error_code.as_ref() == Some(code))
        {
            return None;
        }
        let raw = self.room_error.as_deref().or(self.error_code.as_deref())?;
        Some(
            self.room_failure
                .as_ref()
                .map(|(code, stage)| (code.as_str(), *stage))
                .unwrap_or_else(|| {
                    (
                        public_error(raw),
                        match raw {
                            "cast_purek_qr_invalid"
                            | "cast_purek_address_not_allowed"
                            | "cast_purek_address_confirmation_required"
                            | "cast_purek_resolve"
                            | "cast_purek_route"
                            | "cast_purek_unavailable"
                            | "route_unavailable"
                            | "route_not_local" => "route",
                            "cast_purek_authorization_rejected" => "authorization",
                            "cast_purek_identity_changed" | "cast_purek_route_changed" => {
                                "revalidation"
                            }
                            "cast_receiver_unreachable" => "receiver_lost",
                            "cast_reconnect_exhausted" => "receiver_lost",
                            "cast_receiver_stalled" => "receiver_stalled",
                            "cast_transport_stopped" => "transport_stopped",
                            _ => "description",
                        },
                    )
                }),
        )
    }

    fn output_error(&self) -> Option<&str> {
        if let Some((code, _)) = &self.output_failure {
            return Some(public_error(code));
        }
        if self.owns_playback
            && let Some(code) = self.track_error
        {
            return Some(code);
        }
        match self.status() {
            "unsupported" => Some("cast_output_no_av_transport"),
            "unverified" => Some(
                self.protocol_error
                    .as_deref()
                    .map(public_protocol_error)
                    .unwrap_or("cast_output_capabilities_unverified"),
            ),
            _ => self.room_error_projection().map(|(code, _)| code),
        }
    }

    /// What the receiver declared in GetProtocolInfo and learned in its
    /// self-test, and what the current picture needs that it lacks.
    /// "unknown" when the receiver did not say (no list, or wildcards).
    pub(crate) fn receiver_capabilities(&self) -> Value {
        let reported =
            self.protocol_state == Some(crate::dlna::diagnostics::ProtocolState::Reported);
        let formats = self.sink_formats();
        let (mut ts, mut h264, mut mpeg2, mut mp4, mut wildcard) =
            (false, false, false, false, false);
        for format in &formats {
            let mime = format["mime"].as_str().unwrap_or("");
            let profile = format["profile"].as_str().unwrap_or("");
            let ts_profile = profile.starts_with("MPEG_TS") || profile.starts_with("AVC_TS");
            // video/mpeg is also MPEG-PS: only its unprofiled or TS entries count.
            let ts_entry = ts_profile
                || matches!(
                    mime,
                    "video/mp2t" | "video/vnd.dlna.mpeg-tts" | "video/x-mpegts"
                )
                || (mime == "video/mpeg" && profile.is_empty());
            wildcard |= matches!(mime, "*" | "*/*" | "video/*");
            mp4 |= mime == "video/mp4";
            if ts_entry {
                ts = true;
                // A TS type without a profile accepts any TS codec.
                h264 |= profile.is_empty() || profile.starts_with("AVC_TS");
                mpeg2 |= profile.is_empty() || profile.starts_with("MPEG_TS");
            }
        }
        let tri = |yes: bool| {
            if !reported || (!yes && wildcard) {
                "unknown"
            } else if yes {
                "yes"
            } else {
                "no"
            }
        };
        let live = match self.learned_live {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        };
        let codec = match self.composited {
            Some("companion_mpeg2" | "mpeg2_software") => "mpeg2",
            Some(_) => "h264",
            None => super::show::expected_codec(),
        };
        let declared =
            json!({"ts":tri(ts),"h264":tri(h264),"mpeg2":tri(mpeg2),"mp4":tri(mp4),"live":live});
        let lacking = |keys: &[&str]| {
            keys.iter()
                .filter(|k| declared[**k] == "no")
                .map(|k| (*k).to_owned())
                .collect::<Vec<_>>()
        };
        json!({"declared":declared,"composited_codec":codec,
            "missing":{"pure":lacking(&["ts"]),"composited":lacking(&["ts",codec,"live"])}})
    }

    fn sink_formats(&self) -> Vec<Value> {
        let mut formats = Vec::new();
        for entry in &self.sink_protocols {
            let parts: Vec<_> = entry.splitn(4, ':').collect();
            if parts.len() != 4 || !parts[0].eq_ignore_ascii_case("http-get") {
                continue;
            }
            let mime = parts[2]
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if mime.len() > 129
                || !mime
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/!#$&^_.+-*".contains(&b))
            {
                continue;
            }
            let profile = parts[3]
                .split(';')
                .find_map(|p| p.strip_prefix("DLNA.ORG_PN="))
                .filter(|p| {
                    !p.is_empty()
                        && p.len() <= 128
                        && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                });
            let value = json!({"mime":mime,"profile":profile});
            if !formats.contains(&value) {
                formats.push(value);
            }
        }
        formats
    }

    pub(crate) fn capability_unverified(&self) -> bool {
        self.protocol_state != Some(crate::dlna::diagnostics::ProtocolState::Reported)
            || !self.sink_formats().iter().any(|f| {
                // Preserve next's 188-byte AVC/AAC TS assessment. Receiver
                // profiles restrict the advertisement; they do not qualify
                // actual playback or prevent R1's explicit trial.
                let profile = f["profile"].as_str();
                let aac_ts = profile.is_none_or(|p| p.starts_with("AVC_TS_") && p.contains("AAC"));
                match f["mime"].as_str() {
                    Some("video/mp2t") => aac_ts,
                    Some("video/mpeg") => aac_ts && profile.is_none_or(|p| p.ends_with("_ISO")),
                    Some("*" | "video/*") => profile.is_none(),
                    _ => false,
                }
            })
    }

    pub(crate) fn room_snapshot(&self) -> Value {
        let renderer = self
            .selected
            .as_ref()
            .and_then(|key| self.renderers.iter().find(|r| renderer_key(r) == *key));
        json!({"auto_discovery":self.auto_discovery,"busy":self.phase != Phase::WaitingNetwork && (self.reconnect.is_some() || self.room_busy || self.pending.is_some() || self.control_busy),
            "phase":self.projected_phase(),"auto_reconnect":self.auto_reconnect_snapshot(),
            "waiting_network":self.wait_snapshot(),"discovery_outcome":self.discovery_outcome,"discovery_hint":self.discovery_hint,
            "connected":self.connected,"room_name":self.room.as_ref().map(|r| &r.name),
            "connection_type":self.room.as_ref().map(super::super::purek::Room::connection_type),
            "room_kind":self.room.as_ref().and_then(super::super::purek::Room::room_kind),
            "discovered":self.renderers.iter().map(|r|r.description.name.chars().take(100).collect::<String>()).collect::<Vec<_>>(),
            "error_code":if self.error_code.as_deref() == Some("cast_network_wait_expired") {self.error_code.as_deref()} else {self.room_error_projection().map(|(code,_)|code)},
            "error_stage":self.room_error_projection().map(|(_,stage)|stage),
            // Another network that reaches the receiver is enough.
            "network_retry":self.awaits_network(),
            "capabilities":{"dlna_sender":false,"airplay":"system"},
            "output":{"schema_version":1,"target_room_id":self.connection_id,"generation":self.generation.max(self.room_generation),
                "status":self.status(),"capabilities":{
                    "has_av_transport":self.connected && renderer.is_some(),
                    "has_rendering_control":self.connected && renderer.is_some_and(|r|r.description.rendering_control.is_some()),
                    "has_connection_manager":self.connected && renderer.is_some_and(|r|r.description.connection_manager.is_some()),
                    "protocol_info_state":self.protocol_state.unwrap_or(crate::dlna::diagnostics::ProtocolState::NotChecked),"protocol_info_error":self.protocol_error.as_deref().map(public_protocol_error),
                    "supports_play":false,"supports_pause":false,"supports_seek":false,
                    // Runtime capabilities of an admitted live L1 stream only; file
                    // regeneration is reported by pipeline_level, never here.
                    "supports_live_stream":self.live_l1(),"supports_midstream_param_change":self.live_l1(),
                    "supports_runtime_av_offset":self.live_l1(),"supports_track_switch":self.live_l1(),"supports_pitch_shift":self.live_l1(),
                    "sink_formats":self.sink_formats()},
                "pipeline_level":self.pipeline_level(),
                "offset_mode":match self.offset_mode {bilikara_rust::output_audio::OffsetMode::Splice=>"splice",bilikara_rust::output_audio::OffsetMode::Gradual=>"gradual"},"last_error":self.output_error(),
                "measured_adjust_latency_ms":null}})
    }

    pub(crate) fn observation(&self, item: &str, generation: u64) -> Value {
        let current = self.playback_generation == generation;
        let phase = if !current {
            "starting"
        } else if self.error_code.is_some() {
            "failed"
        } else if self.paused {
            "paused"
        } else if self.phase == Phase::Active && self.delivered {
            "playing"
        } else {
            "starting"
        };
        json!({"item_id":item,"playback_generation":generation,"status_sequence":self.observation_sequence.max(1),
            "observed_phase":phase,"is_paused":phase!="playing","current_time":if current {self.position} else {0.0},"duration":if current {self.duration} else {0.0},
            "position_source":"sender_estimate"})
    }
}

/// The B5/B5b command contract remains usable by old Hosts and public Remotes.
pub(crate) fn output_command(
    context: &Arc<HostContext>,
    identity: &Identity,
    body: &Value,
) -> Result<Value, ApiError> {
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::invalid("JSON object required"))?;
    if body.get("offset_mode").is_some() {
        if with_app(|app| Ok(app.native().local_output.controller.owns_playback))? {
            return super::super::native_output::controller::command(identity, body);
        }
        return with_app(|app| {
            let host = app.native_authorize(identity, false)?;
            let mode = match body["offset_mode"].as_str() {
                Some("splice") => bilikara_rust::output_audio::OffsetMode::Splice,
                Some("gradual") => bilikara_rust::output_audio::OffsetMode::Gradual,
                _ => return Err(ApiError::invalid("Invalid offset mode")),
            };
            if object.len() != 1 {
                return Err(ApiError::invalid("offset_mode must be the only field"));
            }
            if !app.native().cast.owns_playback {
                return Err(ApiError::new(
                    409,
                    "cast_output_not_selected",
                    "Select output on Host first",
                ));
            }
            if !app.native().cast.l1 && mode != bilikara_rust::output_audio::OffsetMode::Splice {
                return Err(ApiError::new(
                    409,
                    "cast_output_l1_required",
                    "L1 output is required",
                ));
            }
            app.native().cast.offset_mode = mode;
            app.native().revision += 1;
            app.native_snapshot_for_client(host, identity)
        });
    }
    with_app(|app| app.native_authorize(identity, true))?;
    let target = body["target"]
        .as_str()
        .filter(|t| matches!(*t, "local" | "cast" | "native"))
        .ok_or_else(|| ApiError::invalid("Invalid output target"))?;
    if object
        .keys()
        .any(|k| !matches!(k.as_str(), "target" | "experimental"))
        || (target != "local" && body["experimental"] != true)
    {
        return Err(ApiError::new(
            400,
            "cast_output_experimental",
            "Experimental output requires confirmation",
        ));
    }
    let (connected, local, connecting) = with_app(|app| {
        Ok((
            app.native().cast.connected,
            app.native().local_output.controller.owns_playback,
            app.native().cast.room_busy || app.native().cast.pending.is_some(),
        ))
    })?;
    if target == "native" || (local && target == "local") {
        let result = super::super::native_output::controller::command(identity, body)?;
        if target == "native" {
            pipeline::start(context)?;
        }
        return Ok(result);
    }
    if !connected {
        if connecting {
            return Err(ApiError::new(
                409,
                "cast_busy",
                "Receiver connection is pending",
            ));
        }
        if target == "cast" {
            return Err(ApiError::new(
                409,
                "cast_not_authorized",
                "Connect a receiver first",
            ));
        }
        return with_app(|app| app.native_snapshot(true));
    }
    route(
        context,
        identity,
        &Method::POST,
        "/api/cast/output",
        &json!({"enabled":target=="cast"}),
    )?;
    with_app(|app| app.native_snapshot(true))
}

pub(crate) fn resume_local(app: &mut crate::app_state::AppState) -> Result<(), ApiError> {
    use crate::app_state::{AppStateRequest, PlayerControlInput};
    let resume = app.native().cast.resume.clone();
    if resume == app.native().cast.published_resume {
        return Ok(());
    }
    let Some(resume) = resume else {
        app.native().cast.clear_published_resume();
        return Ok(());
    };
    let input = app.current_program()?;
    let Some(item) = input.current_item else {
        return Ok(());
    };
    if resume["playback_generation"] != input.playback_generation || resume["item_id"] != item.id {
        return Ok(());
    }
    app.native_clear_output_controls();
    for action in [
        "seek-absolute",
        if resume["is_paused"] == true {
            "pause"
        } else {
            "play"
        },
    ] {
        app.native_execute(AppStateRequest::IssuePlayerControl {
            schema_version: 1,
            control: PlayerControlInput {
                expected_queue_version: None,
                action: action.into(),
                playback_generation: input.playback_generation,
                item_id: item.id.clone(),
                delta_seconds: 0.0,
                target_seconds: (action == "seek-absolute")
                    .then(|| resume["position"].as_f64().unwrap_or(0.0)),
                // The restore seek carries the intended play state, so the
                // Host settles directly into it (no transient pause). The
                // following play/pause matches it and remains for clients
                // that predate atomic restoration.
                play_intent: (action == "seek-absolute").then(|| resume["is_paused"] != true),
            },
            now: now(),
        })?;
    }
    let sequence = app.last_player_control_sequence();
    let cast = &mut app.native().cast;
    if let Some(retry) = &mut cast.reconnect {
        retry.handback_position_observed = false;
    }
    cast.resume_control_seq = sequence;
    cast.resume_observed_seq = None;
    cast.published_resume = Some(resume);
    cast.resume_status_pending = true;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_host::native_output::controller::{enter_background, leave_background};

    fn lock_handback(paused: bool) -> (crate::app_state::AppState, Identity, u64) {
        let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
        let generation = app.current_program().unwrap().playback_generation;
        // The receiver's display advanced past the last trustworthy position.
        // Its pause never replaced the page's pre-cast play intent.
        let cast = &mut app.native().cast;
        cast.operation = 1;
        cast.local_play_intent = Some((generation, "first".into(), true));
        cast.position = 21.8;
        cast.duration = 120.0;
        cast.paused = true;
        app.native_cast_observation(1, generation).unwrap();
        app.native().cast.resume = Some(json!({"item_id":"first","playback_generation":generation,
            "position":18.0,"is_paused":paused,"operation_id":1}));
        resume_local(&mut app).unwrap();
        assert_eq!(lock_position(&mut app), 21.8);
        assert!(app.native().cast.resume_status_pending);
        (app, host, generation)
    }

    #[test]
    fn lock_screen_preserves_paused_handback_despite_old_play_intent() {
        let (mut app, host, _) = lock_handback(true);
        let seek = app.native_output_control().unwrap();
        assert!(!enter_background(&mut app));
        leave_background(&mut app);
        assert!(!app.native().local_output.controller.owns_playback);
        assert!(app.native().cast.resume_status_pending);
        assert_eq!(app.native_output_control().unwrap(), seek);
        assert_eq!(seek["target_seconds"], 18.0);
        assert_eq!(seek["play_intent"], false);
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "pause");
        paused_status(&mut app, &host, 1, 18.0);
        assert!(!app.native().cast.resume_status_pending);
        assert!(!enter_background(&mut app));
    }

    #[test]
    fn lock_screen_plays_from_handback_instead_of_display_position() {
        let (mut app, _, _) = lock_handback(false);
        assert!(enter_background(&mut app));
        let view = app.native_snapshot(true).unwrap();
        assert_eq!(view["player_status"]["current_time"], 18.0);
        assert_eq!(view["media_output"]["desired_playing"], true);
        assert_eq!(view["cast"]["resume_pending"], false);
        assert!(app.native_output_control().is_none());
        leave_background(&mut app);
        assert_eq!(lock_position(&mut app), 18.0);
    }

    fn lock_position(app: &mut crate::app_state::AppState) -> f64 {
        app.native_snapshot(true).unwrap()["player_status"]["current_time"]
            .as_f64()
            .unwrap()
    }

    fn web_playing(app: &mut crate::app_state::AppState, host: &Identity, generation: u64) {
        app.native_player_status(
            host,
            &json!({"item_id":"first","playback_generation":generation,
            "status_sequence":1,"observed_phase":"playing","is_paused":false,
            "current_time":32.0,"duration":120.0,"play_intent":true}),
            4.0,
        )
        .unwrap();
    }

    #[test]
    fn lock_screen_does_not_extrapolate_a_pending_seek_from_the_web_clock() {
        let (mut app, host, generation) = lock_handback(false);
        web_playing(&mut app, &host, generation);
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "play");
        assert!(app.native().cast.resume_status_pending);
        assert!(enter_background(&mut app));
        assert_eq!(lock_position(&mut app), 18.0);
    }

    #[test]
    fn lock_screen_playing_handback_overrides_stale_local_pause() {
        let (mut app, host, _) = lock_handback(false);
        paused_status(&mut app, &host, 1, 21.8);
        assert!(enter_background(&mut app));
        assert_eq!(lock_position(&mut app), 18.0);
    }

    #[test]
    fn lock_screen_keeps_an_incomplete_handback_silent() {
        for field in ["is_paused", "position"] {
            let (mut app, _, _) = lock_handback(false);
            let cast = &mut app.native().cast;
            cast.published_resume.as_mut().unwrap()[field] = Value::Null;
            assert!(!enter_background(&mut app), "{field}");
            assert!(app.native().cast.resume_status_pending);
            assert!(app.native_output_control().is_some());
        }
    }

    #[test]
    fn lock_screen_preserves_active_retries_and_unsettled_or_paused_network_waits() {
        for phase in [Phase::Recovering, Phase::WaitingNetwork] {
            let (mut app, host, generation) = lock_handback(false);
            let cast = &mut app.native().cast;
            let now = std::time::Instant::now();
            cast.phase = phase;
            cast.reconnect = Some(Reconnect {
                failure_context: cast.failure_context(now),
                id: 1,
                cause: "cast_receiver_unreachable".into(),
                generation,
                room_generation: cast.room_generation,
                device: "tv".into(),
                position: 18.0,
                local_progress: None,
                handback_position_observed: false,
                was_paused: false,
                replay: Default::default(),
                attempt: 1,
                stopped: false,
                alive: false,
                deadline: now + WAIT_NETWORK_LIMIT,
                wait: (phase == Phase::WaitingNetwork).then(|| WaitNetwork {
                    wake: Arc::default(),
                    attempts: 0,
                    last_attempt: now,
                    network_generation: 0,
                    route_lan_available: None,
                }),
            });
            let seek = app.native_output_control().unwrap();
            assert!(!enter_background(&mut app));
            assert_eq!(app.native_output_control().unwrap(), seek);
            assert!(!app.native().local_output.controller.owns_playback);
            let cast = &app.native().cast;
            assert!(cast.resume_status_pending);
            assert_eq!(cast.phase, phase);
            assert_eq!(cast.reconnect.as_ref().unwrap().id, 1);
            assert!(!cast.cancel.is_cancelled());
            // A queued command still belongs to the page even without a publication.
            app.native().cast.clear_published_resume();
            web_playing(&mut app, &host, generation);
            assert!(!enter_background(&mut app));
            assert_eq!(app.native_output_control().unwrap(), seek);
            ack_head(&mut app, &host, "seek-absolute");
            ack_head(&mut app, &host, "play");
            if phase == Phase::Recovering {
                for attempt in 1..=RECONNECT_BACKOFF.len() {
                    app.native().cast.reconnect.as_mut().unwrap().attempt = attempt;
                    assert!(!enter_background(&mut app), "initial retry {attempt}");
                }
            } else {
                // A Remote pause cannot reach the FIFO during a network wait.
                // The page's own pause below arrives as a status report.
                let refused = app
                    .native_control(
                        &host,
                        &json!({"item_id":"first","playback_generation":generation,"action":"pause"}),
                        4.0,
                    )
                    .unwrap_err();
                assert_eq!(refused.code, "cast_recovering");
                assert!(app.native_output_control().is_none());
            }
            paused_status(&mut app, &host, 2, 18.0);
            assert!(!enter_background(&mut app));
            // A logical play intent alone is not evidence that the page is playing.
            app.native().cast.local_play_intent = Some((generation, "first".into(), true));
            assert!(!enter_background(&mut app));
            assert!(app.native().cast.reconnect.is_some());
            assert!(!app.native().cast.cancel.is_cancelled());
        }
    }

    #[test]
    fn lock_screen_ignores_a_handback_for_another_item_or_generation() {
        for field in ["item_id", "playback_generation"] {
            let (mut app, _, generation) = lock_handback(true);
            let cast = &mut app.native().cast;
            let resume = cast.resume.as_mut().unwrap();
            resume[field] = if field == "item_id" {
                json!("previous")
            } else {
                json!(generation + 1)
            };
            cast.published_resume = Some(resume.clone());
            assert!(enter_background(&mut app), "{field}");
            assert_eq!(lock_position(&mut app), 21.8);
        }
    }

    #[test]
    fn lock_screen_uses_web_status_after_confirmation() {
        let (mut app, host, generation) = lock_handback(true);
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "pause");
        assert!(!enter_background(&mut app)); // ACK alone is not confirmation.
        web_playing(&mut app, &host, generation);
        assert!(!app.native().cast.resume_status_pending);
        assert!(enter_background(&mut app));
        assert!(lock_position(&mut app) >= 32.0);
    }

    #[test]
    fn lock_screen_waits_for_the_users_later_control_even_after_ack() {
        for action in ["play", "pause", "seek-absolute", "seek-relative"] {
            let (mut app, host, generation) = lock_handback(false);
            app.native_control(
                &host,
                &json!({"item_id":"first","playback_generation":generation,
                "action":action,"target_seconds":32.0,"delta_seconds":14.0}),
                4.0,
            )
            .unwrap();
            assert!(!enter_background(&mut app), "{action}");
            ack_head(&mut app, &host, "seek-absolute");
            ack_head(&mut app, &host, "play");
            assert!(!enter_background(&mut app));
            ack_head(&mut app, &host, action);
            assert!(!enter_background(&mut app));
            if action == "pause" {
                paused_status(&mut app, &host, 1, 18.0);
                assert!(!enter_background(&mut app));
            } else {
                web_playing(&mut app, &host, generation);
                assert!(enter_background(&mut app));
                assert!(lock_position(&mut app) >= 32.0);
            }
        }
    }

    #[test]
    fn lock_screen_keeps_ordinary_web_playback_and_transient_hold_behavior() {
        let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
        let generation = app.current_program().unwrap().playback_generation;
        assert!(!enter_background(&mut app));
        app.native().cast.phase = Phase::Recovering; // Historical error, no retry.
        paused_status(&mut app, &host, 1, 21.8);
        assert!(!enter_background(&mut app));
        app.native().cast.local_play_intent = Some((generation, "first".into(), true));
        assert!(enter_background(&mut app));
        assert_eq!(lock_position(&mut app), 21.8);
    }

    #[test]
    fn lock_screen_old_sample_after_ack_cannot_supersede_a_paused_handback() {
        let (mut app, host, generation) = lock_handback(true);
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "pause");
        let pause = app.last_player_control_sequence();
        // A sample can be taken before the pause but arrive after its ACK.
        for (sequence, applied) in [(1, json!(pause - 1)), (2, Value::Null), (3, json!(pause))] {
            app.native_player_status(
                &host,
                &json!({"item_id":"first","playback_generation":generation,
                    "status_sequence":sequence,"observed_phase":"playing","is_paused":false,
                    "current_time":32.0,"duration":120.0,"play_intent":true,
                    "last_applied_control_seq":applied}),
                4.0,
            )
            .unwrap();
            assert_eq!(enter_background(&mut app), sequence == 3);
        }
    }

    #[test]
    fn lock_screen_a_choice_after_a_cast_handback_replaces_its_play_state() {
        for paused in [false, true] {
            for (covers, chosen) in [(true, false), (true, true), (false, false), (false, true)] {
                for acked in [false, true] {
                    let (mut app, host, generation) = lock_handback(paused);
                    if acked {
                        ack_head(&mut app, &host, "seek-absolute");
                        ack_head(&mut app, &host, if paused { "pause" } else { "play" });
                    }
                    // Covering the return means the user chose after it.
                    let seq = app.last_player_control_sequence() - if covers { 0 } else { 2 };
                    app.native_player_status(
                        &host,
                        &json!({"item_id":"first","playback_generation":generation,
                            "status_sequence":1,"intent_only":true,"play_intent":chosen,
                            "play_intent_control_seq":seq}),
                        4.0,
                    )
                    .unwrap();
                    assert!(app.native().cast.resume_status_pending);
                    let plays = if covers { chosen } else { !paused };
                    let case = format!("paused={paused} covers={covers} acked={acked}");
                    assert_eq!(enter_background(&mut app), plays, "{case}");
                    if plays {
                        assert_eq!(lock_position(&mut app), 18.0, "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn lock_screen_keeps_a_pause_acked_after_the_handback_was_confirmed() {
        let (mut app, host, generation) = lock_handback(false);
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "play");
        web_playing(&mut app, &host, generation);
        assert!(!app.native().cast.resume_status_pending);
        app.native_control(
            &host,
            &json!({"item_id":"first","playback_generation":generation,"action":"pause"}),
            4.0,
        )
        .unwrap();
        ack_head(&mut app, &host, "pause");
        assert!(!enter_background(&mut app));
    }

    fn paused_handback() -> (crate::app_state::AppState, Identity, u64) {
        let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
        let generation = app.current_program().unwrap().playback_generation;
        let cast = &mut app.native().cast;
        cast.operation = 1;
        cast.resume = Some(json!({"item_id":"first","playback_generation":generation,
            "position":12.0,"is_paused":true,"operation_id":1}));
        resume_local(&mut app).unwrap();
        (app, host, generation)
    }

    fn ack_head(app: &mut crate::app_state::AppState, host: &Identity, action: &str) {
        let command = app.native_output_control().unwrap();
        assert_eq!(command["action"], action);
        app.native_ack(host, &json!({"seq":command["seq"]}))
            .unwrap();
    }

    fn restart_document(app: &mut crate::app_state::AppState) -> Value {
        app.native_release_claim();
        app.native_execute(crate::app_state::AppStateRequest::RestartPlaybackProgram {
            schema_version: 1,
        })
        .unwrap();
        app.native_snapshot(true).unwrap()
    }

    fn paused_status(
        app: &mut crate::app_state::AppState,
        host: &Identity,
        seq: u64,
        position: f64,
    ) {
        let generation = app.current_program().unwrap().playback_generation;
        app.native_player_status(
            host,
            &json!({"item_id":"first","playback_generation":generation,
            "status_sequence":seq,"observed_phase":"paused","is_paused":true,
            "current_time":position,"duration":120.0,"play_intent":false}),
            4.0,
        )
        .unwrap();
    }

    #[test]
    fn handback_restart_transfers_only_the_unconfirmed_intent_to_the_new_document() {
        for drained in [false, true] {
            let (mut app, host, generation) = paused_handback();
            if drained {
                ack_head(&mut app, &host, "seek-absolute");
                ack_head(&mut app, &host, "pause");
            }
            // A rejected command does not replace the handback.
            assert!(
                app.native_control(
                    &host,
                    &json!({"item_id":"first","action":"play",
                "playback_generation":generation+1}),
                    4.0
                )
                .is_err()
            );
            for expected in [generation + 1, generation + 2] {
                let view = restart_document(&mut app);
                assert_eq!(view["playback_generation"], expected);
                assert!(view["player_control_command"].is_null());
                assert_eq!(view["cast"]["resume_pending"], true);
                let resume = &view["cast"]["resume"];
                assert_eq!(resume["playback_generation"], expected);
                assert_eq!(resume["position"], 12.0);
                assert_eq!(resume["is_paused"], true);
                assert_eq!(resume["item_id"], "first");
                assert_eq!(app.native().cast.published_resume.as_ref(), Some(resume));
                assert!(app.native_snapshot(false).unwrap().get("cast").is_none());
            }
        }
    }

    #[test]
    fn handback_restart_drops_a_superseded_or_confirmed_publication() {
        for action in [
            "play",
            "pause",
            "seek-absolute",
            "seek-relative",
            "next-track",
            "toggle-play",
        ] {
            let (mut app, host, generation) = paused_handback();
            app.native_control(
                &host,
                &json!({"item_id":"first","playback_generation":generation,
                "action":action,"target_seconds":30.0,"delta_seconds":4.0}),
                4.0,
            )
            .unwrap();
            let view = restart_document(&mut app);
            assert_eq!(view["cast"]["resume_pending"], false, "{action}");
            assert!(view["player_control_command"].is_null());
            assert_ne!(
                view["cast"]["resume"]["playback_generation"],
                generation + 1
            );
        }
        let (mut app, host, generation) = paused_handback();
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "pause");
        paused_status(&mut app, &host, 1, 12.0);
        let view = restart_document(&mut app);
        assert_eq!(view["cast"]["resume_pending"], false);
        assert_ne!(
            view["cast"]["resume"]["playback_generation"],
            generation + 1
        );
    }

    #[test]
    fn handback_restart_remembers_an_already_acked_user_control() {
        let (mut app, host, generation) = paused_handback();
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "pause");
        app.native_control(
            &host,
            &json!({"item_id":"first","playback_generation":generation,"action":"play"}),
            4.0,
        )
        .unwrap();
        ack_head(&mut app, &host, "play");
        let view = restart_document(&mut app);
        assert_eq!(view["cast"]["resume_pending"], false);
        assert!(view["cast"]["resume"].is_null());
    }

    #[test]
    fn handback_next_keeps_history_without_an_unconfirmed_publication() {
        let (mut app, _, generation) = paused_handback();
        let history = app.native_snapshot(true).unwrap()["cast"]["resume"].clone();
        app.native_execute(crate::app_state::AppStateRequest::AdvanceToNext {
            schema_version: 1,
            expected_queue_version: None,
            expected_playback_generation: generation,
            reset_av_delay: false,
            now: 5.0,
        })
        .unwrap();
        let view = app.native_snapshot(true).unwrap();
        assert_ne!(view["playback_generation"], generation);
        assert_eq!(view["cast"]["resume"], history);
        assert_eq!(view["cast"]["resume_pending"], false);
        assert!(view["player_control_command"].is_null());
        assert!(app.native().cast.published_resume.is_none());
    }

    #[test]
    fn handback_restart_does_not_transfer_on_an_explicit_player_reset() {
        let (mut app, _, generation) = paused_handback();
        app.native_execute(crate::app_state::AppStateRequest::ResetPlayer {
            schema_version: 1,
            now: 5.0,
        })
        .unwrap();
        let view = app.native_snapshot(true).unwrap();
        assert_ne!(view["playback_generation"], generation);
        assert_eq!(view["cast"]["resume_pending"], false);
    }

    #[test]
    fn handback_ack_accepts_the_pause_report_received_before_the_final_ack() {
        let (mut app, host, _) = paused_handback();
        ack_head(&mut app, &host, "seek-absolute");
        paused_status(&mut app, &host, 1, 12.0);
        app.native_ack(&host, &json!({"seq":999})).unwrap();
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            true
        );
        ack_head(&mut app, &host, "pause");
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            false
        );
    }

    #[test]
    fn handback_ack_uses_the_paused_seek_observation_for_the_next_cast() {
        let (mut app, host, generation) = paused_handback();
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "pause");
        app.native_control(
            &host,
            &json!({"item_id":"first","playback_generation":generation,
            "action":"seek-absolute","target_seconds":30.0}),
            4.0,
        )
        .unwrap();
        paused_status(&mut app, &host, 1, 30.0);
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            true
        );
        ack_head(&mut app, &host, "seek-absolute");
        let view = app.native_snapshot(true).unwrap();
        assert_eq!(view["cast"]["resume_pending"], false);
        let cast = &app.native().cast;
        assert_eq!(local_position(cast, &view), 30.0);
        assert!(local_paused(cast, &view));
    }

    #[test]
    fn handback_ack_uses_only_the_latest_sample_for_the_atomic_restore() {
        for superseded in [false, true] {
            let (mut app, host, _) = paused_handback();
            paused_status(&mut app, &host, 1, 12.0);
            ack_head(&mut app, &host, "seek-absolute");
            assert_eq!(
                app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
                true
            );
            if superseded {
                paused_status(&mut app, &host, 2, 2.0);
            }
            ack_head(&mut app, &host, "pause");
            assert_eq!(
                app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
                superseded
            );
        }
    }

    #[test]
    fn handback_ack_never_confirms_from_an_old_or_pre_seek_observation() {
        let (mut app, host, _) = paused_handback();
        paused_status(&mut app, &host, 1, 12.0);
        // A second publication for the same program cannot borrow that report.
        app.native().cast.clear_published_resume();
        resume_local(&mut app).unwrap();
        ack_head(&mut app, &host, "seek-absolute");
        ack_head(&mut app, &host, "pause");
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            true
        );
        app.native().cast.clear_published_resume();
        resume_local(&mut app).unwrap();
        ack_head(&mut app, &host, "seek-absolute");
        paused_status(&mut app, &host, 2, 2.0);
        ack_head(&mut app, &host, "pause");
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            true
        );
    }

    #[test]
    fn resume_pending_tracks_each_handback_only_on_the_host() {
        let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
        let generation = app.current_program().unwrap().playback_generation;
        let resume = json!({"item_id":"first","playback_generation":generation,
            "position":21.0,"is_paused":false,"operation_id":1});
        app.native().cast.operation = 1;
        app.native().cast.resume = Some(resume.clone());
        resume_local(&mut app).unwrap();
        let pending = app.native_snapshot(true).unwrap();
        assert_eq!(pending["cast"]["resume_pending"], true);
        assert_eq!(pending["cast"]["resume"], resume);
        assert!(app.native_snapshot(false).unwrap().get("cast").is_none());

        for action in ["seek-absolute", "play"] {
            let command = app.native_snapshot(true).unwrap()["player_control_command"].clone();
            assert_eq!(command["action"], action);
            app.native_ack(&host, &json!({"seq":command["seq"]}))
                .unwrap();
        }
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            true
        );
        app.native_player_status(
            &host,
            &json!({"item_id":"first","playback_generation":generation,
            "status_sequence":1,"observed_phase":"playing","is_paused":false,
            "current_time":21.0,"duration":120.0,"play_intent":true}),
            4.0,
        )
        .unwrap();
        let confirmed = app.native_snapshot(true).unwrap();
        assert_eq!(confirmed["cast"]["resume_pending"], false);
        assert_eq!(confirmed["cast"]["resume"], resume);

        // A successful reconnect takes ownership and retires the publication.
        // The next loss can hand back the exact same program and position.
        let cast = &mut app.native().cast;
        cast.owns_playback = true;
        cast.playback_generation = generation;
        cast.resume = None;
        cast.clear_published_resume();
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            false
        );
        let cast = &mut app.native().cast;
        cast.owns_playback = false;
        cast.resume = Some(resume);
        resume_local(&mut app).unwrap();
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            true
        );

        // A new owner discarding the controls supersedes the publication.
        // Unlike the individual ACKs above, this ends the status wait.
        app.native_clear_output_controls();
        assert!(!app.native().cast.resume_status_pending);
        assert_eq!(
            app.native_snapshot(true).unwrap()["cast"]["resume_pending"],
            false
        );
    }

    #[test]
    fn resume_pending_requires_a_present_matching_publication() {
        let mut cast = State {
            resume_status_pending: true,
            ..Default::default()
        };
        let prefs = crate::app_state::cast::Preferences::default();
        assert_eq!(cast.snapshot(&prefs)["resume_pending"], false);
        cast.resume = Some(json!({"operation_id":2}));
        cast.published_resume = Some(json!({"operation_id":1}));
        assert_eq!(cast.snapshot(&prefs)["resume_pending"], false);
    }

    #[test]
    fn receiver_capabilities_follow_declared_profiles_and_the_self_test() {
        let mut state = State {
            connected: true,
            ..Default::default()
        };
        let declared = |state: &State| state.receiver_capabilities()["declared"].clone();
        // Nothing reported: every entry is unknown, nothing is missing.
        assert_eq!(declared(&state)["ts"], "unknown");
        assert_eq!(
            state.receiver_capabilities()["missing"]["composited"],
            json!([])
        );
        state.protocol_state = Some(crate::dlna::diagnostics::ProtocolState::Reported);
        state.sink_protocols = vec![
            "http-get:*:video/mpeg:DLNA.ORG_PN=MPEG_PS_PAL".into(),
            "http-get:*:video/vnd.dlna.mpeg-tts:DLNA.ORG_PN=AVC_TS_HD_50_AC3_T".into(),
            "http-get:*:audio/mpeg:*".into(),
        ];
        state.learned_live = Some(false);
        let caps = state.receiver_capabilities();
        assert_eq!(caps["declared"]["ts"], "yes");
        assert_eq!(caps["declared"]["h264"], "yes");
        assert_eq!(caps["declared"]["mpeg2"], "no", "MPEG-PS is not TS");
        assert_eq!(caps["declared"]["mp4"], "no");
        assert_eq!(caps["declared"]["live"], "no");
        assert_eq!(caps["missing"]["pure"], json!([]));
        let codec = caps["composited_codec"].as_str().unwrap().to_owned();
        let mut wanted = vec!["live".to_owned()];
        if codec == "mpeg2" {
            wanted.insert(0, "mpeg2".into());
        }
        assert_eq!(caps["missing"]["composited"], json!(wanted));
        // An unprofiled TS type accepts either codec; wildcards stay unknown.
        state.sink_protocols = vec!["http-get:*:video/mpeg:*".into(), "http-get:*:*:*".into()];
        state.learned_live = Some(true);
        let caps = state.receiver_capabilities();
        assert_eq!(caps["declared"]["mpeg2"], "yes");
        assert_eq!(caps["declared"]["mp4"], "unknown");
        assert_eq!(caps["missing"]["composited"], json!([]));
        state.sink_protocols = vec!["http-get:*:video/mp4:*".into()];
        assert_eq!(
            state.receiver_capabilities()["missing"]["pure"],
            json!(["ts"])
        );
        assert_eq!(
            state.output_projection(true, None)["receiver_capabilities"]["declared"]["mp4"],
            "yes"
        );
    }

    #[test]
    fn advisory_and_unsupported_snapshots_preserve_next_status_contract() {
        let mut state = State {
            connected: true,
            phase: Phase::Active,
            ..Default::default()
        };
        for protocols in [
            vec![],
            vec!["http-get:*:audio/aac:*".into()],
            vec!["http-get:*:video/MP2T:DLNA.ORG_PN=AVC_TS_HD_50_AC3".into()],
            vec!["http-get:*:video/mpeg:DLNA.ORG_PN=MPEG_PS_PAL".into()],
        ] {
            state.protocol_state = Some(crate::dlna::diagnostics::ProtocolState::Reported);
            state.output_enabled = false;
            state.sink_protocols = protocols;
            assert_eq!(state.output_projection(false, None)["status"], "unverified");
            assert_eq!(state.room_snapshot()["output"]["status"], "unverified");
            assert_eq!(
                state.output_projection(false, None)["last_error"],
                "cast_output_capabilities_unverified"
            );
            state.receiver_state = Some("stopped");
            state.output_enabled = true;
            state.delivered = false;
            assert_eq!(state.output_projection(false, None)["status"], "waiting");
            state.protocol_error = Some("timeout".into());
            assert_eq!(state.output_projection(false, None)["status"], "unverified");
            assert_eq!(state.room_snapshot()["output"]["status"], "unverified");
            state.protocol_error = None;
            // Advisory metadata must not relabel actual, already delivered media.
            state.owns_playback = true;
            state.output_enabled = true;
            state.delivered = true;
            assert_eq!(state.output_projection(false, None)["status"], "streaming");
            state.composited = Some("fixture");
            let card = state.output_projection(false, None);
            assert_eq!(card["status"], "waiting");
            assert_eq!(card["waiting_reason"], "song");
            assert_eq!(card["pipeline_level"], "L2");
            state.composited = None;
            state.owns_playback = false;
        }
        state.connected = false;
        state.error_code = Some("missing_av_transport".into());
        assert_eq!(state.output_projection(true, None)["status"], "unsupported");
        assert_eq!(state.room_snapshot()["output"]["status"], "unsupported");
        assert_eq!(
            state.output_projection(true, None)["last_error"],
            "cast_output_no_av_transport"
        );
        assert_eq!(state.room_snapshot()["error_code"], "cast_renderer");
        assert_eq!(state.room_snapshot()["error_stage"], "description");
    }
}
