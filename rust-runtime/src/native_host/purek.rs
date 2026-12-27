// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! P5 QR and next KTV assistance adapter. T5 is the sole receiver authority.
use super::*;
use crate::dlna::purek as t9;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::time::Instant;
#[cfg(test)]
use url::Url;
pub(crate) mod assistance;
mod room;
use super::cast_session::State as RoomState;
pub(crate) use room::Room;
fn busy(app: &mut crate::app_state::AppState, reason: &'static str) -> ApiError {
    ApiError::new(409, "cast_busy", "房间操作正在进行，请稍后重试").with_reason(app, reason)
}
pub(super) fn authorization_error(error: &t9::PureKError) -> ApiError {
    use crate::dlna::ErrorCode as Cause;
    use t9::PureKErrorCode as Code;
    let (status, code) = match error.code {
        Code::ThirdPartyQr(vendor) => {
            return ApiError::new(400, vendor.error_code(), "请扫描投屏设备的二维码");
        }
        Code::InvalidQr | Code::AddressNotAllowed => (400, "purek_qr_invalid"),
        Code::AddressConfirmationRequired => (409, "purek_address_confirmation_required"),
        Code::IdentityChanged | Code::RouteChanged => (409, "cast_identity_changed"),
        Code::MissingRegistrationService => (502, "cast_renderer"),
        Code::AuthorizationRequired | Code::AuthorizationRejected => (502, "purek_authorization"),
        Code::Cancelled => (409, "cast_cancelled"),
        Code::Unavailable => (503, "cast_unavailable"),
        _ => match error.cause.code {
            Cause::HttpStatus => (502, "cast_http"),
            Cause::Policy(_) | Cause::InvalidUtf8 => (502, "cast_protocol"),
            _ => (502, "cast_network"),
        },
    };
    let mut facts = json!({});
    if let Some(status) = error.cause.http_status {
        facts["http_status"] = json!(status);
    }
    if matches!(
        error.cause.code,
        Cause::Policy(bilikara_rust::dlna_policy::PolicyError::SoapFault(_))
    ) {
        facts["soap_fault"] = json!(true);
        facts["upnp_error"] = json!(error.cause.upnp_code);
    }
    if error.cause.is_network() {
        facts["transport"] = json!(error.cause.code.as_str());
    }
    ApiError::new(
        status,
        code,
        match code {
            "purek_qr_invalid" => "这不是可用的房间二维码，或内容不完整，请对准接收端屏幕上的二维码重新扫描。",
            "purek_address_confirmation_required" => "二维码用主机名指向接收端，而 Host 只连接局域网的 IPv4 地址，请确认链接来自当前门店房台后重试。",
            "purek_authorization" => "接收端未接受 Host 的登记，请先在微信中完成授权，再重试。",
            "cast_identity_changed" => "连接途中应答的不再是同一台接收端，或 Host 的网络发生了变化，请重新扫描二维码。",
            "cast_renderer" => "接收端有响应，但不提供登记设备的方式，请在 Host 用“查找设备”连接。",
            _ => "连接步骤没有完成，请检查 Host 是否连着房间的 Wi-Fi，以及授权是否已完成。",
        },
    )
    .with_diagnostic(facts)
}

fn decode(discovered_location: Option<&str>, body: &Value) -> Result<String, ApiError> {
    let width = body["width"]
        .as_u64()
        .filter(|v| (32..=576).contains(v))
        .ok_or_else(|| ApiError::new(400, "purek_qr_image", "二维码图片尺寸无效"))?
        as usize;
    let height = body["height"]
        .as_u64()
        .filter(|v| (32..=576).contains(v))
        .ok_or_else(|| ApiError::new(400, "purek_qr_image", "二维码图片尺寸无效"))?
        as usize;
    let encoded = body["pixels"]
        .as_str()
        .filter(|v| v.len() <= 576 * 576 * 4 / 3 + 4)
        .ok_or_else(|| ApiError::new(400, "purek_qr_image", "二维码图片过大"))?;
    let pixels = STANDARD
        .decode(encoded)
        .map_err(|_| ApiError::new(400, "purek_qr_image", "二维码图片无效"))?;
    if pixels.len() != width * height {
        return Err(ApiError::new(400, "purek_qr_image", "二维码图片尺寸不匹配"));
    }
    // Use the perspective-aware QR reader for camera photos. Keep decoding
    // local, QR-only and bounded by the same grayscale input limits.
    let mut hints = rxing::DecodeHints {
        PossibleFormats: Some(std::collections::HashSet::from([
            rxing::BarcodeFormat::QR_CODE,
        ])),
        ..Default::default()
    };
    let values: Vec<_> = rxing::helpers::detect_multiple_in_luma_with_hints(
        pixels,
        width as u32,
        height as u32,
        &mut hints,
    )
    .unwrap_or_default()
    .into_iter()
    .map(|result| result.getText().to_owned())
    .filter(|s| {
        Room::parse_at(s, discovered_location).is_ok() || t9::qr::cast_qr_vendor(s).is_some()
    })
    .collect();
    if values.len() != 1 {
        return Err(ApiError::new(
            400,
            "purek_qr_image",
            "请使用只含一个房间投屏二维码的清晰图片",
        ));
    }
    Ok(values.into_iter().next().unwrap())
}

pub(crate) fn snapshot(session: &crate::app_state::native_session::NativeSession) -> Value {
    let mut value = session.cast.room_snapshot();
    value["revision"] = json!(session.revision);
    value["state_epoch"] = json!(session.state_epoch);
    value
}
pub(super) fn route(
    _context: &Arc<HostContext>,
    method: &Method,
    path: &str,
    body: &Value,
) -> Result<Value, ApiError> {
    if !matches!(path, "/api/purek/prepare" | "/api/purek/decode") {
        return Err(ApiError::new(
            410,
            "purek_retired",
            "此接口已退役，请使用 /api/cast/*",
        ));
    }
    if method != Method::POST || !body.is_object() {
        return Err(ApiError::invalid("此接口需要 JSON POST"));
    }
    let location = with_app(|app| {
        Ok(app
            .native()
            .cast
            .discovered_pairing_location(None)
            .map(str::to_owned))
    })?;
    let location = location.as_deref();
    let room = if path.ends_with("/decode") {
        Room::parse_at(&decode(location, body)?, location)?
    } else if let Some(raw) = body.get("url") {
        if body.as_object().is_none_or(|v| v.len() != 1) {
            return Err(ApiError::invalid("url must be the only field"));
        }
        Room::from_input_at(
            raw.as_str()
                .ok_or_else(|| ApiError::invalid("url required"))?,
            location,
        )?
    } else {
        Room::parse_at(
            body["qr_url"]
                .as_str()
                .ok_or_else(|| ApiError::invalid("qr_url required"))?,
            location,
        )?
    };
    with_app(|app| {
        app.native_remote_mode_guard()?;
        let session = app.native();
        let cast = &session.cast;
        let reason = if cast.self_test.running {
            Some("self_test")
        } else if cast.room_busy {
            Some("room_busy")
        } else if cast.connected {
            Some("receiver_connected")
        } else {
            cast.prepare_blocked_by_request().then_some("pending")
        };
        if let Some(reason) = reason {
            return Err(busy(app, reason));
        }
        session
            .cast
            .check_scan(room.authorization.as_ref(), session.network.generation())?;
        session.cast.cancel_for_prepare();
        session.cast.room_generation += 1;
        session.cast.reset_pause_room = Some(session.cast.room_generation);
        session.cast.room_error = None;
        session.cast.error_code = None;
        session.cast.room_failure = None;
        let value = json!({"room_name":room.name,"connection_type":room.connection_type(),"room_kind":room.room_kind(),
                "authorization_url":room.authorization_url()});
        session.cast.room = Some(room);
        session.revision += 1;
        Ok(value)
    })
}
pub(super) fn assisted_connect(
    context: &Arc<HostContext>,
    remote: &str,
    binding: (&str, &str),
) -> Result<Value, ApiError> {
    super::cast_session::with_connect_handoff(|app, handoff| {
        assistance::validate_connect(app, remote, binding)?;
        if context.stop.load(Ordering::Acquire) {
            return Err(ApiError::new(503, "stopped", "Host stopped"));
        }
        if app.native().cast.self_test.running {
            return Err(busy(app, "self_test"));
        }
        if !handoff.ready(app)? {
            return Ok(None);
        }
        let room = app
            .native()
            .cast
            .room
            .clone()
            .ok_or_else(|| assistance::missing_room(app))?;
        let output = if room.room_kind() == Some("ktv") {
            crate::cast_platform::OutputLease::acquire_retained()
        } else {
            crate::cast_platform::OutputLease::acquire()
        }
        .map_err(|e| ApiError::new(409, e.code(), e.code()))?;
        assistance::begin_check(app, remote, binding)?;
        let generation = app.native().cast.room_generation + 1;
        app.native().cast.room_generation = generation;
        app.native().cast.reset_pause_room = Some(generation);
        app.native().ktv.connecting = Some((generation, binding.1.to_owned()));
        let grant = super::cast_session::Assisted {
            remote: remote.to_owned(),
            request: binding.0.to_owned(),
            epoch: binding.1.to_owned(),
            generation,
        };
        if let Err(error) =
            super::cast_session::admit_prepared(app, context, room, output, false, Some(grant))
        {
            assistance::checked(app, remote, false, Some(error.code.clone()));
            assistance::release_io(app, generation, binding.1);
            return Err(error);
        }
        Ok(Some(assistance::connection_frame(app, remote)))
    })
}
pub(super) fn maintain(context: Arc<HostContext>) {
    let mut discovery = std::time::Instant::now() - Duration::from_secs(60);
    while !context.stop.load(Ordering::Acquire) {
        if discovery.elapsed() >= Duration::from_secs(60) {
            let _ = super::cast_session::auto_discover(&context);
            discovery = std::time::Instant::now();
        }
        let _ = with_app(|app| {
            assistance::refresh(app);
            Ok(())
        });
        thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests;
