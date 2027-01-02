// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! LAN ear-monitor transport. Clock samples share the playback-anchor origin.
//! GET /api/ear-monitor/clock is authenticated before sampling and bypasses
//! ordinary API slots. Listener leases are transient; only Q5 is persisted.
use super::*;
use crate::app_state::AppState;
use axum::body::HttpBody;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::Instant;

mod policy;
pub(crate) mod transcode;

// Initialized only by the clock endpoint, outside the AppState lock. Validation
// merely reads it: a client cannot cause entropy acquisition under that lock.
static CLOCK_EPOCH: std::sync::OnceLock<Result<String, ()>> = std::sync::OnceLock::new();
pub(crate) fn clock_epoch() -> Result<&'static str, ApiError> {
    CLOCK_EPOCH
        .get_or_init(|| token().map_err(|_| ()))
        .as_ref()
        .map(String::as_str)
        .map_err(|_| ApiError::new(503, "ear_clock_unavailable", "无法标定播放时钟"))
}

const MAX_CLOCK_RTT_MS: f64 = 20.0;
pub(crate) const MAX_CALIBRATION_AGE_MS: f64 = 30_000.0;
const MAX_SAMPLE_SPAN_MS: f64 = 5.0;
const MAX_FUTURE_MS: f64 = 15.0;
// Budget 5ms for timer quantization and short-term clock drift which a very
// small RTT does not encode. This is below the unchanged 15ms hard guard;
// accepted future estimates are still clamped to receipt, never extrapolated.
const MIN_FUTURE_TOLERANCE_MS: f64 = 5.0;

#[derive(Debug)]
pub(crate) enum ObservationTiming {
    Receipt,
    DegradedReceipt(&'static str),
    Sampled {
        at: f64,
        age: f64,
        rtt: f64,
        calibration_age: f64,
        span: f64,
    },
    Rejected(&'static str),
}

pub(crate) fn observation_timing(body: &Value, received: f64) -> ObservationTiming {
    use ObservationTiming::{DegradedReceipt, Receipt, Rejected, Sampled};
    let Some(timing) = body.get("observation_timing") else {
        return Receipt;
    };
    if !received.is_finite() || received < 0.0 {
        return Rejected("invalid");
    }
    if !timing.is_object() {
        return DegradedReceipt("invalid");
    }
    // Missing/bad quality must not mask a positively identified foreign epoch
    // or a grossly future stamp. These guards precede ordinary fallback cases.
    if let Some(epoch) = timing["clock_epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
        && !matches!(CLOCK_EPOCH.get(), Some(Ok(expected)) if epoch == expected.as_str())
    {
        return Rejected("epoch");
    }
    if timing["sampled_host_mono_ms"]
        .as_f64()
        .is_some_and(|at| at.is_finite() && at > received + MAX_FUTURE_MS)
    {
        return Rejected("future");
    }
    if timing["version"].as_u64() != Some(1) {
        return DegradedReceipt("invalid");
    }
    match timing["status"].as_str() {
        Some("calibrated") => {}
        Some("uncalibrated") => return DegradedReceipt("uncalibrated"),
        Some("disabled") => return DegradedReceipt("disabled"),
        Some("sampling_gap") => return DegradedReceipt("sampling_gap"),
        _ => return DegradedReceipt("invalid"),
    }
    if !matches!(CLOCK_EPOCH.get(), Some(Ok(epoch)) if timing["clock_epoch"].as_str() == Some(epoch.as_str()))
    {
        return DegradedReceipt("invalid");
    }
    let number = |key: &str| timing[key].as_f64().filter(|n| n.is_finite() && *n >= 0.0);
    let (Some(at), Some(rtt), Some(calibration_age), Some(span)) = (
        number("sampled_host_mono_ms"),
        number("rtt_ms"),
        number("calibration_age_ms"),
        number("sample_span_ms"),
    ) else {
        return DegradedReceipt("invalid");
    };
    if span > MAX_SAMPLE_SPAN_MS {
        return DegradedReceipt("sampling_gap");
    }
    if rtt > MAX_CLOCK_RTT_MS {
        return DegradedReceipt("quality");
    }
    // Client quality cannot extend the fixed server-side future budget.
    let future_tolerance =
        (rtt / 2.0 + span / 2.0 + 1.0).clamp(MIN_FUTURE_TOLERANCE_MS, MAX_FUTURE_MS);
    if at > received + future_tolerance {
        return DegradedReceipt("future");
    }
    let age = (received - at).max(0.0);
    // Queueing ages the observation, not the measured position. Keep its
    // sampling instant while the original calibration's total drift budget
    // remains valid; relabeling a late sample as receipt would add that delay
    // to the position error. Identity, epoch, sequence and quality stay checked.
    if calibration_age + age > MAX_CALIBRATION_AGE_MS {
        return DegradedReceipt("quality");
    }
    Sampled {
        at: at.min(received),
        age,
        rtt,
        calibration_age,
        span,
    }
}

#[derive(Default)]
pub(crate) struct TimingDiagnostics {
    sampled: u64,
    legacy_receipts: u64,
    degraded_receipts: u64,
    rejected: u64,
    last: Value,
}
impl TimingDiagnostics {
    pub(crate) fn record(&mut self, timing: &ObservationTiming) {
        self.last = match timing {
            ObservationTiming::Receipt => {
                self.legacy_receipts = self.legacy_receipts.saturating_add(1);
                json!({"source":"receipt","reason":"legacy_missing"})
            }
            ObservationTiming::DegradedReceipt(reason) => {
                self.degraded_receipts = self.degraded_receipts.saturating_add(1);
                json!({"source":"receipt","reason":reason})
            }
            ObservationTiming::Rejected(reason) => {
                self.rejected = self.rejected.saturating_add(1);
                json!({"source":"rejected","reason":reason})
            }
            ObservationTiming::Sampled {
                age,
                rtt,
                calibration_age,
                span,
                ..
            } => {
                self.sampled = self.sampled.saturating_add(1);
                json!({"source":"sampled","age_ms":age,"rtt_ms":rtt,
                    "calibration_age_ms":calibration_age,"sample_span_ms":span})
            }
        };
    }
    pub(crate) fn snapshot(&self) -> Value {
        json!({"sampled":self.sampled,"legacy_receipts":self.legacy_receipts,
            "degraded_receipts":self.degraded_receipts,"rejected":self.rejected,"last":self.last})
    }
}

#[derive(Default)]
pub(crate) struct ClockRequests(HashMap<String, VecDeque<Instant>>);

impl ClockRequests {
    fn admit(&mut self, token: &str, instant: Instant) -> Result<(), ApiError> {
        // A rolling second, with bounded digests only; client/tab headers cannot
        // evade the per-device budget. Expired devices need no background task.
        self.0.retain(|_, requests| {
            while requests
                .front()
                .is_some_and(|t| instant.saturating_duration_since(*t) >= Duration::from_secs(1))
            {
                requests.pop_front();
            }
            !requests.is_empty()
        });
        let digest = format!("{:x}", Sha256::digest(token.as_bytes()));
        if !self.0.contains_key(&digest) && self.0.len() >= 1024 {
            return Err(busy());
        }
        let requests = self.0.entry(digest).or_default();
        if requests.len() >= 10 {
            return Err(busy());
        }
        requests.push_back(instant);
        Ok(())
    }
}

fn busy() -> ApiError {
    ApiError::new(429, "ear_monitor_busy", "垫音请求较多，请稍后重试")
}

fn lan_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            // S2: match the existing private cast transport's RFC 6598 rule.
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || (octets[0] == 100 && octets[1] & 0xc0 == 0x40)
        }
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            || ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
            |ip| lan_address(IpAddr::V4(ip)),
        ),
    }
}

fn authorize_clock(
    app: &mut AppState,
    identity: &Identity,
    address: IpAddr,
    instant: Instant,
) -> Result<(), ApiError> {
    app.native_authorize(identity, false)?;
    if !app.native_ear_enabled()? {
        return Err(ApiError::new(
            403,
            "ear_monitor_disabled",
            "Host 已关闭耳机原唱垫音",
        ));
    }
    if !lan_address(address) {
        return Err(ApiError::new(
            403,
            "ear_monitor_unavailable",
            "耳机原唱垫音仅限局域网使用",
        ));
    }
    app.native()
        .ear_clock_requests
        .admit(&identity.token, instant)
}

pub(super) async fn clock(
    identity: Identity,
    address: IpAddr,
    rtt: Option<u64>,
) -> Result<Response, ApiError> {
    let measure = state_task(move |app| {
        authorize_clock(app, &identity, address, Instant::now())?;
        let measure =
            app.native().network_diagnostics && !app.native_authorize(&identity, false)?;
        if measure && let Some(ms) = rtt {
            super::network_diagnostics::lan_reply(ms);
        }
        Ok(measure)
    })
    .await?;
    let epoch = clock_epoch()?;
    // Stamp after authorization: no snapshot serialization or I/O between this
    // sample and the response, and no AppState lock while reading the clock.
    let mut data = json!({"host_mono_ms":host_mono_ms(),"clock_epoch":epoch});
    if measure {
        data["report_rtt"] = json!(true);
    }
    Ok(json_response(200, json!({"ok":true,"data":data})))
}

pub(super) fn heartbeat(revision: u64) -> String {
    format!(
        "event: heartbeat\ndata: {{\"state_revision\":{revision},\"host_mono_ms\":{}}}\n\n",
        host_mono_ms()
    )
}

#[derive(Default)]
pub(crate) struct Listeners(HashMap<String, Listener>);
struct Listener {
    generation: u64,
    last_seen: Instant,
    in_flight: usize,
    track_id: String,
    bytes: u64,
}
impl Listeners {
    fn admit(&mut self, device: &str, track: &str, generation: u64) -> Result<(), ApiError> {
        let instant = Instant::now();
        self.0.retain(|_, listener| {
            listener.in_flight > 0
                || instant.saturating_duration_since(listener.last_seen) < Duration::from_secs(60)
        });
        if self.0.len() >= 256 && !self.0.contains_key(device) {
            return Err(busy());
        }
        let listener = self.0.entry(device.into()).or_insert_with(|| Listener {
            generation,
            last_seen: instant,
            in_flight: 0,
            track_id: String::new(),
            bytes: 0,
        });
        if listener.in_flight >= 3 {
            return Err(busy());
        }
        if listener.generation != generation {
            listener.generation = generation;
            listener.bytes = 0;
        }
        listener.last_seen = instant;
        listener.in_flight += 1;
        listener.track_id = track.into();
        Ok(())
    }
    fn release(&mut self, device: &str, generation: u64, bytes: u64) {
        if let Some(listener) = self.0.get_mut(device) {
            listener.in_flight = listener.in_flight.saturating_sub(1);
            if listener.generation == generation {
                listener.bytes = listener.bytes.saturating_add(bytes);
            }
        }
    }
    pub(crate) fn diagnostics(&self, generation: u64) -> Value {
        let instant = Instant::now();
        let current = self
            .0
            .values()
            .filter(|listener| listener.generation == generation);
        let active_connections: usize = current.clone().map(|listener| listener.in_flight).sum();
        let mut recent = current
            .filter(|listener| {
                instant.saturating_duration_since(listener.last_seen) < Duration::from_secs(60)
            })
            .collect::<Vec<_>>();
        recent.sort_by_key(|listener| std::cmp::Reverse(listener.last_seen));
        json!({"listeners":recent.len(),"active_connections":active_connections,
            "recent":recent.into_iter().take(16).map(|listener| json!({
                "last_seen_ago_s":instant.saturating_duration_since(listener.last_seen).as_secs_f64(),
                "bytes":listener.bytes
            })).collect::<Vec<_>>()})
    }

    pub(crate) fn snapshot(&self, generation: u64, name: impl Fn(&str) -> Option<String>) -> Value {
        let instant = Instant::now();
        let mut listeners = self.0.iter().filter_map(|(key, listener)| {
            let age = instant.saturating_duration_since(listener.last_seen).as_secs_f64();
            (age < 60.0 && listener.generation == generation).then(|| name(key).map(|name| (listener.last_seen, json!({
                "device_name":name, "last_seen_ago_s":age, "track_id":listener.track_id, "bytes":listener.bytes
            })))).flatten()
        }).collect::<Vec<_>>();
        listeners.sort_by_key(|(last, _)| std::cmp::Reverse(*last));
        json!({"listeners":listeners.len(),"recent":listeners.into_iter().take(16).map(|(_, value)| value).collect::<Vec<_>>()})
    }
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn unavailable() -> ApiError {
    ApiError::new(403, "ear_monitor_unavailable", "耳机原唱垫音仅限局域网使用")
}
fn authorize_audio(
    app: &AppState,
    identity: &Identity,
    address: IpAddr,
) -> Result<(String, u64), ApiError> {
    let device = app.native_ear_authorize(identity)?;
    if !lan_address(address) {
        return Err(unavailable());
    }
    let (_, _, generation) = app.native_ktv_identity(identity).ok_or_else(unavailable)?;
    Ok((device, generation))
}
fn candidates(
    app: &AppState,
) -> Result<Vec<(crate::app_state::PlaylistItem, &'static str)>, ApiError> {
    let input = app.current_program()?;
    Ok(input
        .current_item
        .into_iter()
        .map(|item| (item, "current"))
        .chain(input.next_item.into_iter().map(|item| (item, "next")))
        .collect())
}
/// What is known before a track was inspected. Every track of a local video
/// ends in `.m4a`, also a lossless one: its preparation recorded the codec.
fn flac_hint(
    app: &AppState,
    item: &crate::app_state::PlaylistItem,
    variant: &serde_json::Map<String, Value>,
) -> bool {
    app.local_artifact(item).map_or_else(
        || {
            variant["audio_url"]
                .as_str()
                .is_some_and(|url| url.ends_with(".flac"))
        },
        |group| {
            group
                .audio
                .iter()
                .any(|track| variant["page"] == track.page && track.codec == "flac")
        },
    )
}
// Immutable native facts take precedence over the pre-inspection FLAC hint.
fn needs_transcode(
    app: &AppState,
    item: &crate::app_state::PlaylistItem,
    variant: &serde_json::Map<String, Value>,
) -> bool {
    let key = transcode::Key::new(&item.artifact_set_id, variant["id"].as_str().unwrap_or(""));
    app.native_ear_transcode()
        .facts(&key)
        .map_or_else(|| flac_hint(app, item, variant), policy::needs_transcode)
}
fn tracks(app: &AppState, query: &str) -> Result<Value, ApiError> {
    let mut requested = None;
    let mut want = None;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if !identifier(&value) {
            return Err(ApiError::invalid("无效的音轨标识"));
        }
        let slot = match key.as_ref() {
            "item_id" => &mut requested,
            "want" => &mut want,
            _ => return Err(ApiError::invalid("无效的音轨参数")),
        };
        if slot.replace(value.into_owned()).is_some() {
            return Err(ApiError::invalid("重复的音轨参数"));
        }
    }
    let items = candidates(app)?;
    let include_local = app.record_scope(false).includes_local();
    if requested
        .as_ref()
        .is_some_and(|id| !items.iter().any(|(item, _)| &item.id == id))
    {
        return Err(ApiError::new(404, "not_current", "歌曲不在当前播放窗口"));
    }
    Ok(
        json!({"items":items.into_iter().filter(|(item, _)| item.cache_status == "ready" && requested.as_ref().is_none_or(|id| id == &item.id))
        .map(|(item, role)| {
            let tracks = item.audio_variants.iter().filter_map(|variant| {
                let id = variant["id"].as_str()?;
                if !identifier(id) || !identifier(&item.id) || !identifier(&item.artifact_set_id) { return None; }
                let required = needs_transcode(app, &item, variant);
                let flac = flac_hint(app, &item, variant);
                // The container, which is MP4 for every track of a local video.
                let raw_flac = variant["audio_url"].as_str().is_some_and(|url| url.ends_with(".flac"));
                let label = if !include_local && item.media_source.is_local() {
                    json!(variant["page"].to_string())
                } else {
                    variant["label"].clone()
                };
                let mut track = json!({"id":id,"label":label,"page":variant["page"],
                    "mime":if raw_flac {"audio/flac"} else {"audio/mp4"},"codec":if flac {json!("flac")} else {Value::Null},
                    "delivery":"original","state":"ready","source_codec":if flac {json!("flac")} else {Value::Null},"source_rate":Value::Null,
                    "url":format!("/api/ear-monitor/audio/{}/{}/{}?v={}",item.id,item.artifact_set_id,id,policy::PARAMETERS_VERSION)});
                app.native_ear_transcode().project(&transcode::Key::new(&item.artifact_set_id, id), &mut track);
                if required { track["original_url"] = json!(format!("/api/ear-monitor/original/{}/{}/{}",item.id,item.artifact_set_id,id)); }
                Some(track)
            }).collect::<Vec<_>>();
            json!({"item_id":item.id,"artifact_set_id":item.artifact_set_id,"role":role,"host_selected_variant_id":item.selected_audio_variant_id,"tracks":tracks})
        }).collect::<Vec<_>>() }),
    )
}
fn audio_version(query: Option<&str>) -> Result<bool, ApiError> {
    let Some(query) = query else {
        return Ok(false);
    };
    if query == format!("v={}", policy::PARAMETERS_VERSION) {
        Ok(true)
    } else {
        Err(ApiError::new(410, "stale_parameters", "音轨转码参数已更新"))
    }
}
fn select(app: &AppState, path: &str) -> Result<(String, String), ApiError> {
    let pieces = path
        .trim_start_matches("/api/ear-monitor/")
        .split('/')
        .collect::<Vec<_>>();
    if pieces.len() != 4
        || !matches!(pieces[0], "audio" | "original")
        || !pieces[1..].iter().all(|s| identifier(s))
    {
        return Err(ApiError::new(404, "not_current", "无效的音轨地址"));
    }
    let item = candidates(app)?
        .into_iter()
        .find(|(item, _)| item.id == pieces[1])
        .map(|(item, _)| item)
        .ok_or_else(|| ApiError::new(404, "not_current", "歌曲不在当前播放窗口"))?;
    if item.artifact_set_id != pieces[2] {
        return Err(ApiError::new(410, "stale_artifact", "音轨缓存已替换"));
    }
    if item.cache_status != "ready" {
        return Err(ApiError::new(404, "not_current", "音轨尚未就绪"));
    }
    let variant = item
        .audio_variants
        .iter()
        .find(|variant| variant["id"] == pieces[3])
        .ok_or_else(|| ApiError::new(404, "not_current", "音轨不存在"))?;
    if pieces[0] == "original" && !needs_transcode(app, &item, variant) {
        return Err(ApiError::new(
            404,
            "not_transcoded_track",
            "普通音轨无需原始文件回退",
        ));
    }
    let path = variant["audio_url"]
        .as_str()
        .filter(|url| url.starts_with(&format!("/media/{}/", item.artifact_relative_directory)))
        .filter(|url| {
            url.strip_prefix("/media/")
                .and_then(files::safe_relative)
                .is_some()
        })
        .ok_or_else(|| ApiError::new(404, "not_current", "音轨地址无效"))?;
    Ok((path.into(), pieces[3].into()))
}

struct AudioLease {
    device: String,
    generation: u64,
    // Accumulate locally; the AppState lock is entered once when retiring the
    // response, including partial reads followed by client cancellation.
    bytes: u64,
    _permit: tokio::sync::OwnedSemaphorePermit,
}
impl Drop for AudioLease {
    fn drop(&mut self) {
        let device = std::mem::take(&mut self.device);
        let generation = self.generation;
        let bytes = self.bytes;
        retire_state(move |app| {
            app.native()
                .ear_listeners
                .release(&device, generation, bytes);
            Ok(())
        });
    }
}
struct AudioReader {
    body: Body,
    buffered: axum::body::Bytes,
    lease: AudioLease,
}
impl tokio::io::AsyncRead for AudioReader {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if buffer.remaining() == 0 {
            return std::task::Poll::Ready(Ok(()));
        }
        while self.buffered.is_empty() {
            match std::pin::Pin::new(&mut self.body).poll_frame(cx) {
                std::task::Poll::Pending => return std::task::Poll::Pending,
                std::task::Poll::Ready(None) => return std::task::Poll::Ready(Ok(())),
                std::task::Poll::Ready(Some(Err(error))) => {
                    return std::task::Poll::Ready(Err(std::io::Error::other(error)));
                }
                std::task::Poll::Ready(Some(Ok(frame))) => {
                    if let Ok(bytes) = frame.into_data() {
                        self.buffered = bytes;
                    }
                }
            }
        }
        let bytes = self.buffered.len().min(buffer.remaining());
        buffer.put_slice(&self.buffered.split_to(bytes));
        super::network_diagnostics::add(super::network_diagnostics::RemoteUp, bytes as u64);
        self.lease.bytes = self.lease.bytes.saturating_add(bytes as u64);
        std::task::Poll::Ready(Ok(()))
    }
}

pub(super) async fn route(
    context: Arc<HostContext>,
    identity: Identity,
    address: IpAddr,
    request: Request<Body>,
) -> Result<Response, ApiError> {
    let path = request.uri().path().to_owned();
    if path == "/api/ear-monitor/settings" && request.method() == Method::POST {
        let auth = identity.clone();
        state_task(move |app| app.native_authorize(&auth, true)).await?;
        let _permit = context
            .api_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        if !request
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("application/json"))
        {
            return Err(ApiError::new(415, "content_type", "仅支持 JSON 请求"));
        }
        let bytes =
            tokio::time::timeout(Duration::from_secs(5), to_bytes(request.into_body(), 1024))
                .await
                .map_err(|_| ApiError::new(408, "timeout", "请求接收超时"))?
                .map_err(|_| ApiError::invalid("设置请求过大"))?;
        let body: Value =
            serde_json::from_slice(&bytes).map_err(|_| ApiError::invalid("无效的垫音设置"))?;
        let enabled = body["enabled"]
            .as_bool()
            .ok_or_else(|| ApiError::invalid("缺少垫音开关状态"))?;
        let snapshot = state_task(move |app| {
            app.native_authorize(&identity, true)?;
            app.native_execute(crate::app_state::AppStateRequest::SetEarMonitorEnabled {
                schema_version: 1,
                enabled,
                now: now(),
            })?;
            app.native_snapshot(true)
        })
        .await?;
        return Ok(json_response(200, json!({"ok":true,"data":snapshot})));
    }
    if path == "/api/ear-monitor/tracks" && request.method() == Method::GET {
        let query = request.uri().query().unwrap_or("").to_owned();
        let auth = identity.clone();
        state_task(move |app| authorize_audio(app, &auth, address)).await?;
        let ctx = context.clone();
        let auth = identity.clone();
        let preparing_query = query.clone();
        let _permit = context
            .ear_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        tokio::task::spawn_blocking(move || {
            transcode::prepare(&ctx, &auth, address, &preparing_query, true)
        })
        .await
        .map_err(|_| ApiError::new(500, "task", "音轨检查失败"))??;
        let value = state_task(move |app| {
            authorize_audio(app, &identity, address)?;
            tracks(app, &query)
        })
        .await?;
        return Ok(json_response(200, json!({"ok":true,"data":value})));
    }
    if !(path.starts_with("/api/ear-monitor/audio/")
        || path.starts_with("/api/ear-monitor/original/"))
        || !matches!(*request.method(), Method::GET | Method::HEAD)
    {
        return Err(ApiError::new(404, "not_found", "垫音接口不存在"));
    }
    let auth = identity.clone();
    state_task(move |app| authorize_audio(app, &auth, address)).await?;
    let versioned = if path.starts_with("/api/ear-monitor/audio/") {
        audio_version(request.uri().query())?
    } else {
        false
    };
    let permit = context
        .ear_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let ctx = context.clone();
    let auth = identity.clone();
    let checked_path = path.clone();
    tokio::task::spawn_blocking(move || {
        with_app(|app| {
            authorize_audio(app, &auth, address)?;
            select(app, &checked_path.replacen("/original/", "/audio/", 1))
        })?;
        let pieces: Vec<_> = checked_path.split('/').collect();
        transcode::prepare(
            &ctx,
            &auth,
            address,
            &format!("item_id={}&want={}", pieces[4], pieces[6]),
            false,
        )
    })
    .await
    .map_err(|_| ApiError::new(500, "task", "音轨检查失败"))??;
    let (media, derived, immutable, lease) = state_task(move |app| {
        let (device, generation) = authorize_audio(app, &identity, address)?;
        let (media, track) = select(app, &path)?;
        let pieces: Vec<_> = path.split('/').collect();
        let immutable = path.starts_with("/api/ear-monitor/original/")
            || (versioned
                && !app
                    .native_ear_transcode()
                    .failed(&transcode::Key::new(pieces[5], &track)));
        let derived = if path.starts_with("/api/ear-monitor/audio/") {
            app.native()
                .ear_transcode
                .audio(&transcode::Key::new(pieces[5], &track))?
        } else {
            None
        };
        app.native()
            .ear_listeners
            .admit(&device, &track, generation)?;
        Ok((
            media,
            derived,
            immutable,
            AudioLease {
                device,
                generation,
                bytes: 0,
                _permit: permit,
            },
        ))
    })
    .await?;
    let head = request.method() == Method::HEAD;
    let response = if let Some(file) = derived {
        transcode::serve(file, request.headers(), head).await?
    } else {
        files::media(&context, &media, request.headers(), head).await?
    };
    let (mut parts, body) = response.into_parts();
    if !head && matches!(parts.status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
        parts.headers.insert(
            "cache-control",
            if immutable {
                "private, max-age=31536000, immutable"
            } else {
                "private, no-store"
            }
            .parse()
            .unwrap(),
        );
        let reader = AudioReader {
            body,
            buffered: axum::body::Bytes::new(),
            lease,
        };
        return Ok(Response::from_parts(
            parts,
            Body::from_stream(tokio_util::io::ReaderStream::with_capacity(
                reader,
                64 * 1024,
            )),
        ));
    }
    drop(lease);
    if head && parts.status.is_success() {
        parts.headers.insert(
            "cache-control",
            if immutable {
                "private, max-age=31536000, immutable"
            } else {
                "private, no-store"
            }
            .parse()
            .unwrap(),
        );
    }
    Ok(Response::from_parts(parts, body))
}

/// The one track of `item` as a phone sees it before anything was inspected.
#[cfg(test)]
pub(super) fn test_track(app: &AppState, item: &str) -> Value {
    tracks(app, &format!("item_id={item}")).unwrap()["items"][0]["tracks"][0].clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::{AppStateRequest, CacheEvent};

    fn calibrated_body(at: f64) -> Value {
        json!({"observation_timing":{"version":1,"status":"calibrated",
            "clock_epoch":clock_epoch().unwrap(),"sampled_host_mono_ms":at,
            "rtt_ms":2,"calibration_age_ms":0,"sample_span_ms":0}})
    }

    #[test]
    fn ear_observation_future_budget_has_a_small_floor_and_keeps_hard_guards() {
        for (rtt, span, tolerance) in [(0.0, 0.0, 5.0), (2.0, 0.0, 5.0), (20.0, 5.0, 13.5)] {
            let mut body = calibrated_body(10_000.0 + tolerance);
            body["observation_timing"]["rtt_ms"] = json!(rtt);
            body["observation_timing"]["sample_span_ms"] = json!(span);
            assert!(
                matches!(
                    observation_timing(&body, 10_000.0),
                    ObservationTiming::Sampled {
                        at: 10_000.0,
                        age: 0.0,
                        ..
                    }
                ),
                "a small future estimate is bounded at receipt, rtt={rtt}"
            );
            body["observation_timing"]["sampled_host_mono_ms"] = json!(10_000.001 + tolerance);
            assert!(matches!(
                observation_timing(&body, 10_000.0),
                ObservationTiming::DegradedReceipt("future")
            ));
            body["observation_timing"]["sampled_host_mono_ms"] = json!(10_015.001);
            assert!(matches!(
                observation_timing(&body, 10_000.0),
                ObservationTiming::Rejected("future")
            ));
            body["observation_timing"]["sampled_host_mono_ms"] = json!(10_000.0);
            body["observation_timing"]["clock_epoch"] = json!("foreign-clock");
            assert!(matches!(
                observation_timing(&body, 10_000.0),
                ObservationTiming::Rejected("epoch")
            ));
        }
    }

    #[test]
    fn ear_observation_timing_boundaries_epoch_and_untrusted_quality() {
        let base = calibrated_body(10_000.0);
        assert!(matches!(
            observation_timing(&json!({}), 10_000.0),
            ObservationTiming::Receipt
        ));
        assert!(matches!(
            observation_timing(&base, 10_000.0),
            ObservationTiming::Sampled { at: 10_000.0, .. }
        ));
        for (key, value, reason, suspicious) in [
            ("version", json!(2), "invalid", false),
            ("status", json!("private-path-or-error"), "invalid", false),
            ("status", json!("uncalibrated"), "uncalibrated", false),
            ("status", json!("disabled"), "disabled", false),
            ("status", json!("sampling_gap"), "sampling_gap", false),
            ("clock_epoch", json!("previous-process"), "epoch", true),
            ("clock_epoch", Value::Null, "invalid", false),
            ("sampled_host_mono_ms", json!(-1), "invalid", false),
            ("sampled_host_mono_ms", json!("NaN"), "invalid", false),
            (
                "sampled_host_mono_ms",
                json!(f64::INFINITY),
                "invalid",
                false,
            ),
            ("sampled_host_mono_ms", json!(10_005.1), "future", false),
            ("sampled_host_mono_ms", json!(f64::MAX), "future", true),
            ("rtt_ms", json!(-1), "invalid", false),
            ("rtt_ms", json!(20.1), "quality", false),
            ("calibration_age_ms", json!(30_000.1), "quality", false),
            ("calibration_age_ms", json!("0"), "invalid", false),
            ("sample_span_ms", json!(5.1), "sampling_gap", false),
        ] {
            let mut body = base.clone();
            body["observation_timing"][key] = value;
            match observation_timing(&body, 10_000.0) {
                ObservationTiming::Rejected(found) => {
                    assert!(suspicious, "{key}");
                    assert_eq!(found, reason);
                }
                ObservationTiming::DegradedReceipt(found) => {
                    assert!(!suspicious, "{key}");
                    assert_eq!(found, reason);
                }
                other => panic!("unexpected timing for {key}: {other:?}"),
            }
        }
        for timing in [Value::Null, json!([]), json!("private-credential")] {
            assert!(matches!(
                observation_timing(&json!({"observation_timing":timing}), 10_000.0),
                ObservationTiming::DegradedReceipt("invalid")
            ));
        }
        let mut oldest = calibrated_body(8000.0);
        oldest["observation_timing"]["calibration_age_ms"] = json!(28_000);
        assert!(matches!(
            observation_timing(&oldest, 10_000.0),
            ObservationTiming::Sampled { age: 2000.0, .. }
        ));
        oldest["observation_timing"]["calibration_age_ms"] = json!(28_000.1);
        assert!(matches!(
            observation_timing(&oldest, 10_000.0),
            ObservationTiming::DegradedReceipt("quality")
        ));
        let mut future = calibrated_body(10_013.5);
        future["observation_timing"]["rtt_ms"] = json!(20);
        future["observation_timing"]["sample_span_ms"] = json!(5);
        assert!(matches!(
            observation_timing(&future, 10_000.0),
            ObservationTiming::Sampled { at: 10_000.0, .. }
        ));
        future["observation_timing"]["sampled_host_mono_ms"] = json!(10_015.1);
        assert!(matches!(
            observation_timing(&future, 10_000.0),
            ObservationTiming::Rejected("future")
        ));
        // Suspicious timestamps must not be hidden behind an uncalibrated or
        // unsupported metadata envelope to obtain a receipt fallback.
        future["observation_timing"]["status"] = json!("uncalibrated");
        assert!(matches!(
            observation_timing(&future, 10_000.0),
            ObservationTiming::Rejected("future")
        ));
        future["observation_timing"]["clock_epoch"] = json!("other-process");
        assert!(matches!(
            observation_timing(&future, 10_000.0),
            ObservationTiming::Rejected("epoch")
        ));
    }

    #[test]
    fn ear_sampled_anchor_accounts_for_frontend_and_native_queue_delay() {
        let body = calibrated_body(10_000.0);
        for delay in [0.0, 50.0, 426.0, 500.0, 2000.0, 2000.1, 5000.0, 30_000.0] {
            let ObservationTiming::Sampled { at, age, .. } =
                observation_timing(&body, 10_000.0 + delay)
            else {
                panic!("valid queued sample rejected");
            };
            let remote_now = 10_000.0 + delay + 100.0;
            let truth = 61.0 + (delay + 100.0) / 1000.0;
            assert_eq!(at, 10_000.0);
            assert_eq!(61.0 + (remote_now - at) / 1000.0, truth);
            let receipt_target = 61.0 + 0.1;
            assert!((truth - receipt_target - delay / 1000.0).abs() < 1e-12);
            assert!((age - delay).abs() < 1e-9);
        }
        assert!(matches!(
            observation_timing(&body, 40_000.1),
            ObservationTiming::DegradedReceipt("quality")
        ));
        let mut aged = body.clone();
        aged["observation_timing"]["calibration_age_ms"] = json!(25_000);
        assert!(matches!(
            observation_timing(&aged, 15_000.0),
            ObservationTiming::Sampled {
                at: 10_000.0,
                age: 5000.0,
                ..
            }
        ));
        assert!(matches!(
            observation_timing(&aged, 15_000.1),
            ObservationTiming::DegradedReceipt("quality")
        ));
        aged["observation_timing"]["clock_epoch"] = json!("forged");
        assert!(matches!(
            observation_timing(&aged, 15_000.0),
            ObservationTiming::Rejected("epoch")
        ));
        assert_eq!(clock_epoch().unwrap(), clock_epoch().unwrap());
    }

    #[test]
    fn ear_monitor_diagnostic_counts_are_anonymous_and_generation_scoped() {
        let mut listeners = Listeners::default();
        listeners
            .admit("private-token-digest", "private-song-title", 1)
            .unwrap();
        listeners
            .admit("private-token-digest", "private-song-title", 1)
            .unwrap();
        listeners.release("private-token-digest", 1, 123);
        listeners
            .admit("old-device-credential", "old-title", 0)
            .unwrap();
        listeners.admit("idle", "idle-title", 1).unwrap();
        listeners.release("idle", 1, 9);
        listeners.0.get_mut("idle").unwrap().last_seen -= Duration::from_secs(61);
        let safe = listeners.diagnostics(1);
        assert_eq!(safe["listeners"], 1);
        assert_eq!(safe["active_connections"], 1);
        assert_eq!(safe["recent"][0]["bytes"], 123);
        assert_eq!(safe["recent"].as_array().unwrap().len(), 1);
        for private in [
            "private-token-digest",
            "private-song-title",
            "old-device-credential",
            "old-title",
            "idle-title",
        ] {
            assert!(!safe.to_string().contains(private));
        }
        listeners
            .0
            .get_mut("private-token-digest")
            .unwrap()
            .last_seen -= Duration::from_secs(61);
        assert_eq!(listeners.diagnostics(1)["listeners"], 0);
        assert_eq!(
            listeners.diagnostics(1)["active_connections"],
            1,
            "long responses remain counted"
        );
        assert_eq!(listeners.diagnostics(2)["active_connections"], 0);
    }

    fn phone(app: &mut AppState, token: &str) -> Identity {
        let identity = Identity {
            token: app.native_join_remote("", token.into()).unwrap(),
            loopback: false,
            client: token.into(),
        };
        app.native_register(&identity, &json!({"name":"Alice","claim":true}), false, 3.0)
            .unwrap();
        identity
    }
    pub(super) fn fixture(root: &Path) -> (AppState, Identity, Identity) {
        fixture_with_audio(root, b"0123456789")
    }
    pub(super) fn fixture_with_audio(root: &Path, audio: &[u8]) -> (AppState, Identity, Identity) {
        let (mut app, host) = crate::app_state::native_session::ear_monitor_tests::setup();
        app.open_artifact_lifetime(root).unwrap();
        let template = app.native_core_snapshot().unwrap().current_item.unwrap();
        for id in ["next", "later"] {
            let mut item = template.clone();
            item.id = id.into();
            app.native_execute(AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Alice".into(),
                requester_user_id: None,
                reset_av_delay: false,
                allow_repeat: true,
                now: 2.0,
            })
            .unwrap();
        }
        for id in ["first", "next", "later"] {
            let snapshot = app.native_core_snapshot().unwrap();
            let item = snapshot
                .current_item
                .iter()
                .chain(&snapshot.playlist)
                .find(|item| item.id == id)
                .unwrap();
            let reserved = app
                .native_execute(AppStateRequest::BeginCacheAttempt {
                    schema_version: 1,
                    item_id: id.into(),
                    expected_item_incarnation_id: item.item_incarnation_id.clone(),
                })
                .unwrap();
            let relative = reserved["artifact_relative_directory"].as_str().unwrap();
            let directory = root.join(relative);
            std::fs::create_dir_all(&directory).unwrap();
            for file in ["video.mp4", "audio.m4a", "audio.flac"] {
                std::fs::write(
                    directory.join(file),
                    if file == "video.mp4" {
                        &b"0123456789"[..]
                    } else {
                        audio
                    },
                )
                .unwrap();
            }
            let event: CacheEvent = serde_json::from_value(json!({"kind":"ready","message":"ready",
                "video_relative_path":format!("{relative}/video.mp4"),"video_media_url":format!("/media/{relative}/video.mp4"),
                "audio_variants":[{"id":"aac","label":"AAC","page":1,"audio_url":format!("/media/{relative}/audio.m4a")},
                    {"id":"flac","label":"FLAC","page":1,"audio_url":format!("/media/{relative}/audio.flac")}],
                "selected_audio_variant_id":"aac","item_incarnation_id":reserved["item_incarnation_id"],
                "artifact_set_id":reserved["artifact_set_id"],"artifact_relative_directory":relative})).unwrap();
            app.native_execute(AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id: id.into(),
                cache_attempt_token: reserved["cache_attempt_token"].as_u64().unwrap(),
                event,
                now: 3.0,
            })
            .unwrap();
        }
        let remote = phone(&mut app, "ear-phone");
        (app, host, remote)
    }
    pub(super) fn context(directory: &Path) -> Arc<HostContext> {
        Arc::new(HostContext {
            directory: directory.into(),
            cache_root: directory.into(),
            assets: Arc::new(|_| None),
            sample_root: None,
            stop: Arc::new(AtomicBool::new(false)),
            api_slots: Arc::new(Semaphore::new(0)),
            ear_slots: Arc::new(Semaphore::new(16)),
            export_slots: Arc::new(Semaphore::new(1)),
            stats: Default::default(),
            export_renderer: Default::default(),
            prepared_diagnostic: Default::default(),
            port: 9123,
            desktop: true,
            bind_address: std::net::Ipv4Addr::LOCALHOST,
            network: Default::default(),
            allowed_hosts: Default::default(),
            bbdown: None,
            aria2: Default::default(),
            aria2_prepare: Default::default(),
            shutdown_token: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            local_media: std::sync::Mutex::default(),
            desktop_installation: None,
            cleanup: Default::default(),
            workers: Default::default(),
        })
    }
    pub(super) fn request(path: &str, method: Method, range: Option<&str>) -> Request<Body> {
        let mut request = Request::builder().uri(path).method(method);
        if let Some(range) = range {
            request = request.header("range", range);
        }
        request.body(Body::empty()).unwrap()
    }

    #[test]
    fn local_track_names_follow_lan_access_without_revoking_ear_audio() {
        use crate::app_state::local_source::fixture as local;
        let mut app = AppState::default();
        let item = local::item(local::FILE);
        app.native_execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(
                serde_json::from_value(json!({
                    "session_started_at":1,"session_played_file":"played.json","updated_at":2,"current_item":item
                }))
                .unwrap(),
            ),
        })
        .unwrap();
        let current = app.native_core_snapshot().unwrap().current_item.unwrap();
        let group = app
            .reserve_runtime_attempt(&item.id, &current.item_incarnation_id)
            .unwrap();
        app.native_execute(AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: item.id,
            cache_attempt_token: group.cache_attempt_token,
            event: local::ready(&group, &[1, 3]),
            now: 3.,
        })
        .unwrap();
        let open = tracks(&app, "").unwrap();
        assert_eq!(open["items"][0]["tracks"][1]["label"], "PRIVATE-TRACK-3");
        app.native().desktop = true;
        let limited = tracks(&app, "").unwrap();
        assert!(!limited.to_string().contains("PRIVATE-"));
        assert_eq!(limited["items"][0]["tracks"][1]["label"], "3");
        assert_eq!(
            limited["items"][0]["tracks"][1]["url"],
            open["items"][0]["tracks"][1]["url"]
        );
        app.native_execute(AppStateRequest::SetEarMonitorEnabled {
            schema_version: 1,
            enabled: true,
            now: 4.,
        })
        .unwrap();
        let lan = app.native_snapshot(false).unwrap();
        assert_eq!(
            lan["current_item"]["artifact_set_id"],
            limited["items"][0]["artifact_set_id"]
        );
        let public = app
            .native_snapshot_for(crate::app_state::native_session::RecordScope::Public)
            .unwrap();
        assert!(public["current_item"].get("artifact_set_id").is_none());
    }

    #[test]
    fn ear_audio_window_original_urls_authorization_and_path_injection() {
        let root = std::env::temp_dir().join(format!("ear-auth-{}", token().unwrap()));
        let (mut app, host, remote) = fixture(&root);
        let data = tracks(&app, "want=flac").unwrap();
        assert_eq!(data["items"].as_array().unwrap().len(), 2);
        assert_eq!(data["items"][0]["role"], "current");
        assert_eq!(data["items"][1]["role"], "next");
        assert_eq!(data["items"][0]["tracks"][1]["delivery"], "original");
        let audio = data["items"][0]["tracks"][1]["url"].as_str().unwrap();
        let uri: axum::http::Uri = audio.parse().unwrap();
        assert_eq!(
            uri.query(),
            Some(format!("v={}", policy::PARAMETERS_VERSION).as_str())
        );
        assert!(audio_version(uri.query()).unwrap());
        assert!(!audio_version(None).unwrap());
        for stale in ["v=0", "v=2", "v=1&v=0", "", "unrelated=1"] {
            assert_eq!(audio_version(Some(stale)).unwrap_err().status, 410);
        }
        let audio = uri.path();
        let original = data["items"][0]["tracks"][1]["original_url"]
            .as_str()
            .unwrap();
        assert_eq!(
            select(&app, audio).unwrap(),
            select(&app, original).unwrap()
        );
        assert!(data["items"][0]["tracks"][0].get("original_url").is_none());
        assert_eq!(
            select(&app, &original.replace("/flac", "/aac"))
                .unwrap_err()
                .code,
            "not_transcoded_track"
        );
        assert_eq!(tracks(&app, "item_id=later").unwrap_err().status, 404);
        for url in [audio, original] {
            assert_eq!(
                select(&app, &url.replace("/first/", "/later/"))
                    .unwrap_err()
                    .status,
                404
            );
            assert_eq!(
                select(
                    &app,
                    &url.replace(data["items"][0]["artifact_set_id"].as_str().unwrap(), "old")
                )
                .unwrap_err()
                .status,
                410
            );
            for injected in ["..", "%2e%2e", "C:", "a%2fb", "a\\b", "https:"] {
                assert!(select(&app, &url.replace("/flac", &format!("/{injected}"))).is_err());
            }
        }
        let local = "192.168.1.2".parse().unwrap();
        assert!(authorize_audio(&app, &remote, local).is_ok());
        assert_eq!(authorize_audio(&app, &host, local).unwrap_err().status, 403);
        assert_eq!(
            authorize_audio(&app, &remote, "8.8.8.8".parse().unwrap())
                .unwrap_err()
                .status,
            403
        );
        let visitor = Identity {
            token: app.native_join_remote("", "visitor".into()).unwrap(),
            ..remote.clone()
        };
        assert_eq!(
            authorize_audio(&app, &visitor, local).unwrap_err().status,
            403
        );
        app.native_execute(AppStateRequest::SetEarMonitorEnabled {
            schema_version: 1,
            enabled: false,
            now: 5.0,
        })
        .unwrap();
        assert_eq!(
            app.native_snapshot(false).unwrap()["capabilities"]["ear_monitor"],
            false
        );
        assert_eq!(
            authorize_audio(&app, &remote, local).unwrap_err().code,
            "ear_monitor_disabled"
        );
        assert!(
            app.native_snapshot(false)
                .unwrap()
                .get("ear_monitor")
                .is_none()
        );
        app.native_execute(AppStateRequest::SetEarMonitorEnabled {
            schema_version: 1,
            enabled: true,
            now: 6.0,
        })
        .unwrap();
        app.native_execute(AppStateRequest::BeginSession {
            schema_version: 1,
            new_session: crate::app_state::SessionArchiveSeed {
                file_name: "new.json".into(),
                session_started_at: 7.0,
                items: vec![],
            },
            now: 7.0,
        })
        .unwrap();
        assert_eq!(
            authorize_audio(&app, &remote, local).unwrap_err().status,
            403
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn continued_session_listener_is_counted_until_its_registration_is_revoked() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let local = "127.0.0.1".parse().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for revoke in ["remove_user", "new_session"] {
            let root = std::env::temp_dir().join(format!("ear-continued-{}", token().unwrap()));
            let (mut fixture, _, remote) = fixture(&root);
            let audio = tracks(&fixture, "").unwrap()["items"][0]["tracks"][1]["url"]
                .as_str()
                .unwrap()
                .to_owned();
            // A Host restart that continues the session keeps only the saved
            // registration; the still-open Remote does not register again.
            fixture.native_forget_device_records();
            with_app(|app| {
                *app = fixture;
                Ok(())
            })
            .unwrap();
            let context = context(&root);
            runtime.block_on(async {
                let response = route(
                    context.clone(),
                    remote.clone(),
                    local,
                    request(&audio, Method::GET, Some("bytes=2-4")),
                )
                .await
                .unwrap();
                assert_eq!(response.status(), 206);
                assert_eq!(
                    to_bytes(response.into_body(), 100).await.unwrap().as_ref(),
                    b"234"
                );
            });
            with_app(|app| {
                let ear = app.native_snapshot(true)?["ear_monitor"].clone();
                assert_eq!(ear["listeners"], 1, "{ear}");
                assert_eq!(ear["recent"][0]["device_name"], "Alice");
                assert!(app.native_snapshot(false)?.get("ear_monitor").is_none());
                let now = 8.0;
                if revoke == "remove_user" {
                    app.native_execute(AppStateRequest::RemoveSessionUser {
                        schema_version: 1,
                        name: "Alice".into(),
                        now,
                    })?;
                } else {
                    app.native_execute(AppStateRequest::BeginSession {
                        schema_version: 1,
                        new_session: crate::app_state::SessionArchiveSeed {
                            file_name: "continued-new.json".into(),
                            session_started_at: now,
                            items: vec![],
                        },
                        now,
                    })?;
                }
                assert_eq!(
                    app.native_snapshot(true)?["ear_monitor"]["listeners"],
                    0,
                    "{revoke}"
                );
                assert_eq!(
                    authorize_audio(app, &remote, local).unwrap_err().status,
                    403,
                    "{revoke}"
                );
                Ok(())
            })
            .unwrap();
            runtime.block_on(async {
                let refused = route(
                    context.clone(),
                    remote.clone(),
                    local,
                    request(&audio, Method::GET, Some("bytes=2-4")),
                )
                .await;
                assert_eq!(
                    refused
                        .map(|r| r.status().as_u16())
                        .unwrap_or_else(|e| e.status),
                    403,
                    "{revoke}"
                );
            });
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn ear_audio_range_head_reader_lease_and_response_limits() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let root = std::env::temp_dir().join(format!("ear-stream-{}", token().unwrap()));
        let (fixture, _, remote) = fixture(&root);
        let data = tracks(&fixture, "").unwrap();
        let audio = data["items"][0]["tracks"][1]["url"]
            .as_str()
            .unwrap()
            .to_owned();
        let original = data["items"][0]["tracks"][1]["original_url"]
            .as_str()
            .unwrap()
            .to_owned();
        let artifact = root.join(
            fixture
                .native_core_snapshot()
                .unwrap()
                .current_item
                .unwrap()
                .artifact_relative_directory,
        );
        with_app(|app| {
            *app = fixture;
            Ok(())
        })
        .unwrap();
        let context = context(&root);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let local = "127.0.0.1".parse().unwrap();
        runtime.block_on(async {
            for path in [&audio, &original] {
                let response = route(
                    context.clone(),
                    remote.clone(),
                    local,
                    request(path, Method::GET, Some("bytes=2-4")),
                )
                .await
                .unwrap();
                assert_eq!(response.status(), 206);
                assert_eq!(response.headers()["content-range"], "bytes 2-4/10");
                assert_eq!(response.headers()["content-type"], "audio/flac");
                assert!(
                    response.headers()["cache-control"]
                        .to_str()
                        .unwrap()
                        .contains(if path == &original {
                            "immutable"
                        } else {
                            "no-store"
                        })
                );
                assert_eq!(
                    to_bytes(response.into_body(), 100).await.unwrap().as_ref(),
                    b"234"
                );
                let response = route(
                    context.clone(),
                    remote.clone(),
                    local,
                    request(path, Method::HEAD, None),
                )
                .await
                .unwrap();
                assert_eq!(response.headers()["content-length"], "10");
                assert!(
                    to_bytes(response.into_body(), 100)
                        .await
                        .unwrap()
                        .is_empty()
                );
                let response = route(
                    context.clone(),
                    remote.clone(),
                    local,
                    request(path, Method::GET, Some("bytes=100-")),
                )
                .await
                .unwrap();
                assert_eq!(response.status(), 416);
                assert_eq!(response.headers()["content-range"], "bytes */10");
            }
            let mut held = Vec::new();
            for _ in 0..3 {
                held.push(
                    route(
                        context.clone(),
                        remote.clone(),
                        local,
                        request(&audio, Method::GET, None),
                    )
                    .await
                    .unwrap(),
                );
            }
            assert_eq!(
                route(
                    context.clone(),
                    remote.clone(),
                    local,
                    request(&original, Method::GET, None)
                )
                .await
                .unwrap_err()
                .status,
                429
            );
            for n in 1..6 {
                let phone = with_app(|app| Ok(phone(app, &format!("listener-{n}")))).unwrap();
                for _ in 0..3 {
                    if held.len() == 16 {
                        break;
                    }
                    held.push(
                        route(
                            context.clone(),
                            phone.clone(),
                            local,
                            request(&original, Method::GET, None),
                        )
                        .await
                        .unwrap(),
                    );
                }
            }
            assert_eq!(context.ear_slots.available_permits(), 0);
            assert_eq!(
                route(
                    context.clone(),
                    remote.clone(),
                    local,
                    request(&audio, Method::HEAD, None)
                )
                .await
                .unwrap_err()
                .status,
                429
            );
            let stats =
                with_app(|app| Ok(app.native_snapshot(true)?["ear_monitor"].clone())).unwrap();
            assert_eq!(stats["listeners"], 6);
            assert!(!stats.to_string().contains("listener-"));
            drop(held);
            assert_eq!(context.ear_slots.available_permits(), 16);
            let response = route(
                context.clone(),
                remote.clone(),
                local,
                request(&original, Method::GET, None),
            )
            .await
            .unwrap();
            with_app(|app| {
                app.native_execute(AppStateRequest::RemoveItem {
                    schema_version: 1,
                    item_id: "first".into(),
                    expected_queue_version: None,
                    reset_av_delay: false,
                    now: 8.0,
                })?;
                Ok(())
            })
            .unwrap();
            assert_eq!(maintenance::collect(&root, false).unwrap(), 0);
            assert!(artifact.exists());
            assert_eq!(
                to_bytes(response.into_body(), 100).await.unwrap().as_ref(),
                b"0123456789"
            );
            assert_eq!(with_app(|app| Ok(app.artifact_reader_count())).unwrap(), 0);
            assert_eq!(maintenance::collect(&root, false).unwrap(), 1);
            assert!(!artifact.exists());
        });
        with_app(|app| {
            *app = AppState::default();
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ear_audio_byte_totals_commit_once_when_response_lease_releases() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let root = std::env::temp_dir().join(format!("ear-accounting-{}", token().unwrap()));
        let audio = vec![7; 128 * 1024];
        let (fixture, _, remote) = fixture_with_audio(&root, &audio);
        let data = tracks(&fixture, "").unwrap();
        let url = data["items"][0]["tracks"][1]["original_url"]
            .as_str()
            .unwrap()
            .to_owned();
        let (device, _) = authorize_audio(&fixture, &remote, "127.0.0.1".parse().unwrap()).unwrap();
        with_app(|app| {
            *app = fixture;
            Ok(())
        })
        .unwrap();
        let observed = || {
            with_app(|app| {
                let listener = app.native().ear_listeners.0.get(&device).unwrap();
                Ok((listener.bytes, listener.in_flight))
            })
            .unwrap()
        };
        let context = context(&root);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let response = route(
                context.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&url, Method::GET, None),
            )
            .await
            .unwrap();
            let mut body = response.into_body();
            let frame = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx))
                .await
                .unwrap()
                .unwrap();
            let read = frame.into_data().unwrap().len();
            assert!(
                read > 0 && read < audio.len(),
                "cancel before the complete source has been read"
            );
            assert_eq!(
                observed(),
                (0, 1),
                "reading a chunk must not enter AppState to publish progress"
            );
            assert_eq!(context.ear_slots.available_permits(), 15);
            drop(body);
            assert_eq!(
                observed(),
                (read as u64, 0),
                "cancellation commits only the bytes actually read"
            );
            assert_eq!(context.ear_slots.available_permits(), 16);
            let response = route(
                context.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&url, Method::GET, Some("bytes=0-2")),
            )
            .await
            .unwrap();
            assert_eq!(
                to_bytes(response.into_body(), 100).await.unwrap().as_ref(),
                &[7, 7, 7]
            );
            assert_eq!(
                observed(),
                (read as u64 + 3, 0),
                "EOF commits the complete range once"
            );
            let response = route(
                context.clone(),
                remote,
                "127.0.0.1".parse().unwrap(),
                request(&url, Method::HEAD, None),
            )
            .await
            .unwrap();
            assert!(
                to_bytes(response.into_body(), 100)
                    .await
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                observed(),
                (read as u64 + 3, 0),
                "HEAD contributes no audio bytes"
            );
        });
        with_app(|app| {
            *app = AppState::default();
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ear_audio_retirement_counts_bytes_only_in_the_matching_session() {
        let mut listeners = Listeners::default();
        listeners.admit("device", "old", 1).unwrap();
        listeners.admit("device", "new", 2).unwrap();
        listeners.admit("device", "new", 2).unwrap();
        assert_eq!(listeners.admit("device", "new", 2).unwrap_err().status, 429);
        listeners.release("device", 1, 100);
        assert_eq!(
            (listeners.0["device"].bytes, listeners.0["device"].in_flight),
            (0, 2)
        );
        listeners.release("device", 2, 7);
        listeners.release("device", 2, 9);
        assert_eq!(
            (listeners.0["device"].bytes, listeners.0["device"].in_flight),
            (16, 0)
        );
    }

    #[test]
    fn clock_authorization_and_rolling_device_budget() {
        let (mut app, _) = crate::app_state::native_session::ear_monitor_tests::setup();
        let revision = app.native().revision;
        let host = Identity {
            token: "host".into(),
            loopback: true,
            client: "tab".into(),
        };
        let local = "127.0.0.1".parse().unwrap();
        let instant = Instant::now();
        assert!(
            authorize_clock(
                &mut app,
                &Identity {
                    token: "forged".into(),
                    ..host.clone()
                },
                local,
                instant
            )
            .is_err()
        );
        assert!(
            authorize_clock(
                &mut app,
                &Identity {
                    loopback: false,
                    ..host.clone()
                },
                local,
                instant
            )
            .is_err()
        );
        let remote = Identity {
            token: app.native_join_remote("", "phone".into()).unwrap(),
            loopback: false,
            client: "phone-tab".into(),
        };
        assert_eq!(
            authorize_clock(&mut app, &remote, "8.8.8.8".parse().unwrap(), instant)
                .unwrap_err()
                .code,
            "ear_monitor_unavailable"
        );
        for i in 0..10 {
            let identity = Identity {
                client: format!("tab-{i}"),
                ..remote.clone()
            };
            authorize_clock(&mut app, &identity, "192.168.1.2".parse().unwrap(), instant).unwrap();
        }
        let error = authorize_clock(
            &mut app,
            &remote,
            local,
            instant + Duration::from_millis(999),
        )
        .unwrap_err();
        assert_eq!(error.status, 429);
        assert_eq!(error.code, "ear_monitor_busy");
        authorize_clock(&mut app, &host, local, instant).unwrap();
        authorize_clock(&mut app, &remote, local, instant + Duration::from_secs(1)).unwrap();
        assert_eq!(app.native().revision, revision);
    }

    #[test]
    fn clock_rejects_public_peers_and_accepts_lan_address_families() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.1.2",
            "192.168.1.1",
            "100.64.0.1",
            "100.127.255.254",
            "169.254.1.2",
            "::1",
            "fd12::1",
            "fe80::1",
            "::ffff:192.168.1.2",
        ] {
            assert!(lan_address(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "172.32.1.1",
            "100.63.255.255",
            "100.128.0.1",
            "0.0.0.0",
            "::",
            "2001:4860:4860::8888",
            "::ffff:8.8.8.8",
        ] {
            assert!(!lan_address(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn heartbeat_uses_the_same_monotonic_clock_without_state_changes() {
        let before = host_mono_ms();
        let frame = heartbeat(42);
        let after = host_mono_ms();
        assert!(frame.starts_with("event: heartbeat\ndata: "));
        let data: Value = serde_json::from_str(
            frame
                .lines()
                .nth(1)
                .unwrap()
                .strip_prefix("data: ")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(data["state_revision"], 42);
        let stamp = data["host_mono_ms"].as_f64().unwrap();
        assert!(stamp.is_finite() && stamp >= before && stamp <= after);
    }

    #[test]
    fn clock_route_bypasses_saturated_api_slots_but_keeps_authorization() {
        let _lock = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (fixture, _) = crate::app_state::native_session::ear_monitor_tests::setup();
        with_app(|app| {
            *app = fixture;
            Ok(())
        })
        .unwrap();
        let context = Arc::new(HostContext {
            directory: PathBuf::new(),
            cache_root: PathBuf::new(),
            assets: Arc::new(|_| None),
            sample_root: None,
            stop: Arc::new(AtomicBool::new(false)),
            api_slots: Arc::new(Semaphore::new(0)),
            ear_slots: Arc::new(Semaphore::new(16)),
            export_slots: Arc::new(Semaphore::new(1)),
            stats: Default::default(),
            export_renderer: Default::default(),
            prepared_diagnostic: Default::default(),
            port: 9123,
            desktop: true,
            bind_address: std::net::Ipv4Addr::LOCALHOST,
            network: Default::default(),
            allowed_hosts: Default::default(),
            bbdown: None,
            aria2: Default::default(),
            aria2_prepare: Default::default(),
            shutdown_token: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            local_media: std::sync::Mutex::default(),
            desktop_installation: None,
            cleanup: Default::default(),
            workers: Default::default(),
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let make_request = |token: &str| {
                Request::builder()
                    .uri("/api/ear-monitor/clock")
                    .header("host", "127.0.0.1:9123")
                    .header("cookie", format!("bilikara_native={token}"))
                    .body(Body::empty())
                    .unwrap()
            };
            let before = host_mono_ms();
            let response = handle_inner(
                context.clone(),
                "127.0.0.1:23456".parse().unwrap(),
                make_request("host"),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), 200);
            let value: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(value["ok"], true);
            assert!(value["data"]["host_mono_ms"].as_f64().unwrap() >= before);
            assert_eq!(value["data"]["clock_epoch"], clock_epoch().unwrap());
            assert_ne!(value["data"]["clock_epoch"], "host");
            let result = handle_inner(
                context,
                "127.0.0.1:23456".parse().unwrap(),
                make_request("forged"),
            )
            .await;
            assert_eq!(result.unwrap_err().status, 403);
        });
        with_app(|app| {
            *app = AppState::default();
            Ok(())
        })
        .unwrap();
    }
}
