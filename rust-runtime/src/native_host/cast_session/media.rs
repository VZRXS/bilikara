// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::PlaylistItem;
use crate::dlna::cast_http::{Growth, LiveStream};
use crate::experimental_libav::{
    LibavMetadataProbe, ProbeError,
    cast_mux::{CastFile, CastFormat, CastInputs, CastSession, CastSummary, GrowingTs},
    live_audio::{Control, Event},
};
use std::path::Component;

pub(super) struct Inputs {
    pub(super) video: PathBuf,
    pub(super) audio: PathBuf,
    pub(super) tracks: Vec<(String, PathBuf)>,
    _leases: Arc<Leases>,
}

/// Leases given back while the state lock was busy.
#[derive(Default)]
pub(super) struct Returned(std::sync::Mutex<Vec<String>>);
impl Returned {
    /// Waits for the state lock when there is something to release.
    pub(super) fn release(&self) {
        let handles = std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        if !handles.is_empty() {
            unpin(&handles);
        }
    }
}
fn unpin(handles: &[String]) {
    let _ = with_app(|app| {
        for handle in handles {
            app.native_unpin_media(handle);
        }
        Ok(())
    });
}

/// Readers of one item's cached files, which stay on disk until this is
/// dropped. Every route is admitted by AppState when it is pinned.
#[derive(Default)]
pub(super) struct Leases {
    routes: Vec<String>,
    handles: Vec<String>,
    /// Where a holder that must not wait for the state lock leaves them.
    returned: Option<Arc<Returned>>,
}
impl Leases {
    pub(super) fn returning(returned: Arc<Returned>) -> Self {
        Self {
            routes: Vec::new(),
            handles: Vec::new(),
            returned: Some(returned),
        }
    }
    /// Pins the files of `item`; with `l1` also the tracks L1 can switch to.
    pub(super) fn pin(
        &mut self,
        app: &mut crate::app_state::AppState,
        item: &PlaylistItem,
        l1: bool,
    ) -> Result<(), ApiError> {
        if host_only(app, item) {
            return Err(local_only());
        }
        for route in routes(item, l1)? {
            self.handles.push(app.native_pin_media(&route)?);
            self.routes.push(route);
        }
        Ok(())
    }
    pub(super) fn cover(&self, item: &PlaylistItem) -> bool {
        routes(item, true).is_ok_and(|routes| routes == self.routes)
    }
}
impl Drop for Leases {
    fn drop(&mut self) {
        let handles = std::mem::take(&mut self.handles);
        let Some(returned) = &self.returned else {
            unpin(&handles);
            return;
        };
        let release = |app: &mut crate::app_state::AppState| {
            for handle in &handles {
                app.native_unpin_media(handle);
            }
            Ok(())
        };
        if crate::app_state::native_session::try_with_app(release).is_err() {
            returned
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend(handles);
        }
    }
}

fn path(root: &Path, route: &str) -> Result<PathBuf, ApiError> {
    let relative = route
        .strip_prefix("/media/")
        .ok_or_else(|| ApiError::invalid("Invalid media route"))?;
    if relative.contains(['\\', '%', '\0'])
        || !Path::new(relative)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(ApiError::invalid("Invalid media path"));
    }
    let root = root
        .canonicalize()
        .map_err(|_| ApiError::new(409, "cast_media_unavailable", "Cache unavailable"))?;
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|_| ApiError::new(409, "cast_media_unavailable", "Cache unavailable"))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(ApiError::invalid("Invalid media path"));
    }
    Ok(path)
}
pub(super) fn inputs(context: &HostContext, item: &PlaylistItem) -> Result<Inputs, ApiError> {
    inputs_for(context, item, false)
}
/// The companion's L1 ABI renders at most two tracks. Send the selected one
/// and, when cached, the first other cached variant in item order (both in
/// item order). Uncached variants are left out instead of refusing L1;
/// selecting a variant outside these restarts the stream at the current
/// position (worker.rs).
pub(in crate::native_host) fn l1_track_ids(
    variants: &[serde_json::Map<String, Value>],
    selected: &str,
) -> Vec<String> {
    let cached = variants
        .iter()
        .filter(|v| v.get("audio_url").and_then(Value::as_str).is_some())
        .filter_map(|v| {
            v.get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
        })
        .collect::<Vec<_>>();
    let partner = cached.iter().find(|id| **id != selected).copied();
    cached
        .into_iter()
        .filter(|id| *id == selected || Some(*id) == partner)
        .map(str::to_owned)
        .collect()
}
#[cfg(test)]
pub(super) static TEST_L1_UNAVAILABLE: AtomicBool = AtomicBool::new(false);
/// Test hook: an L1 complete render waits at each data block until this is
/// cleared or its stop flag is set.
#[cfg(test)]
pub(super) static TEST_HOLD_COMPLETE_RENDER: AtomicBool = AtomicBool::new(false);
/// Test hook: L1 renders currently running.
#[cfg(test)]
pub(super) static TEST_RUNNING_RENDERS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
/// Test hooks for keyframe cuts: hold the copy at each block, count running
/// copies, and make the next cuts fail.
#[cfg(test)]
pub(super) static TEST_HOLD_CUT: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub(super) static TEST_CUTTING: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(super) static TEST_FAIL_CUT: AtomicBool = AtomicBool::new(false);

/// Copied video does not use the encoder's GOP policy. The T4 ring bounds live
/// output by retained bytes and the file path uses the session's file quota.
fn l1_refusal(probe: &LibavMetadataProbe) -> Option<&'static str> {
    #[cfg(test)]
    if TEST_L1_UNAVAILABLE.load(Ordering::Acquire) {
        return Some("l1_unavailable");
    }
    (!probe.live_l1_available()).then_some("l1_unavailable")
}
pub(super) const UNSUPPORTED_CODEC: &str = "cast_media_unsupported_codec";
pub(super) const LOCAL_ONLY: &str = "cast_local_only";
pub(super) fn local_only() -> ApiError {
    ApiError::new(409, LOCAL_ONLY, "这首只能在主机播放")
}
/// A finished local video that no receiver gets. Its group says so; one
/// without that record is not sent either.
pub(super) fn host_only(app: &crate::app_state::AppState, item: &PlaylistItem) -> bool {
    item.media_source.is_local()
        && item.cache_status == "ready"
        && !app
            .local_artifact(item)
            .is_some_and(|group| group.cast_eligible && group.cast_block_reason.is_none())
}
/// Source-codec refusals are the user's actionable case (re-cache as H.264);
/// every other preparation failure keeps the generic code.
pub(super) fn prepare_error(error: ProbeError, message: &'static str) -> ApiError {
    match error {
        ProbeError::Media(e) if e.kind == crate::MediaErrorKind::UnsupportedCodec => ApiError::new(
            409,
            UNSUPPORTED_CODEC,
            "Casting needs H.264 video; re-cache this song as H.264",
        ),
        _ => ApiError::new(409, "cast_prepare_failed", message),
    }
}
pub(super) fn inputs_for(
    context: &HostContext,
    item: &PlaylistItem,
    l1: bool,
) -> Result<Inputs, ApiError> {
    let mut leases = Leases::default();
    with_app(|app| leases.pin(app, item, l1))?;
    leased_inputs(context, item, Arc::new(leases), l1)
}

fn audio_route<'a>(item: &'a PlaylistItem, track: &str) -> Option<&'a str> {
    item.audio_variants
        .iter()
        .find(|v| v.get("id").and_then(Value::as_str) == Some(track))
        .and_then(|v| v.get("audio_url").and_then(Value::as_str))
}
/// The tracks L1 opens, in item order.
fn l1_routes(item: &PlaylistItem) -> Result<Vec<(String, String)>, ApiError> {
    l1_track_ids(&item.audio_variants, &item.selected_audio_variant_id)
        .into_iter()
        .map(|id| {
            let route = audio_route(item, &id)
                .ok_or_else(|| ApiError::invalid("Uncached L1 track"))?
                .to_owned();
            Ok((id, route))
        })
        .collect()
}
fn routes(item: &PlaylistItem, l1: bool) -> Result<Vec<String>, ApiError> {
    let audio = audio_route(item, &item.selected_audio_variant_id).ok_or_else(|| {
        ApiError::new(
            409,
            "cast_media_unavailable",
            "Cache the selected audio first",
        )
    })?;
    let mut routes = vec![item.video_media_url.clone(), audio.to_owned()];
    if l1 {
        routes.extend(l1_routes(item)?.into_iter().map(|(_, route)| route));
    }
    Ok(routes)
}

/// The files of `item` that `leases` keep. Only what was pinned can be opened.
pub(super) fn leased_inputs(
    context: &HostContext,
    item: &PlaylistItem,
    leases: Arc<Leases>,
    l1: bool,
) -> Result<Inputs, ApiError> {
    let wanted = routes(item, l1)?;
    if !wanted.iter().all(|route| leases.routes.contains(route)) {
        return Err(ApiError::new(404, "stale_media", "媒体已过期"));
    }
    let tracks = if l1 { l1_routes(item)? } else { Vec::new() };
    Ok(Inputs {
        video: path(&context.cache_root, &wanted[0])?,
        audio: path(&context.cache_root, &wanted[1])?,
        tracks: tracks
            .into_iter()
            .map(|(id, route)| Ok((id, path(&context.cache_root, &route)?)))
            .collect::<Result<_, ApiError>>()?,
        _leases: leases,
    })
}
fn open_companion() -> Result<LibavMetadataProbe, &'static str> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("BILIKARA_TEST_CAST_COMPANION") {
        // Explicit test-only same-build companion, never an HTTP input.
        return load_companion(Path::new(&path));
    }
    #[cfg(target_os = "ios")]
    let path = super::super::ios_cast_media::companion()?;
    #[cfg(not(target_os = "ios"))]
    let path = crate::media_routing::output_companion().ok_or("companion_not_available")?;
    load_companion(path)
}

pub(super) fn output_available() -> bool {
    #[cfg(target_os = "ios")]
    {
        // The installed framework is immutable. Preserve a cheap availability
        // check for snapshots while retaining the shared negotiation path.
        static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        return super::super::ios_cast_media::companion().is_ok_and(|path| {
            *AVAILABLE
                .get_or_init(|| load_companion(path).is_ok_and(|probe| probe.cast_mux_available()))
        });
    }
    #[cfg(not(target_os = "ios"))]
    crate::media_routing::output_companion().is_some()
}

fn load_companion(path: &Path) -> Result<LibavMetadataProbe, &'static str> {
    // Only the existing Host-authorized, same-build companion path is accepted.
    unsafe { LibavMetadataProbe::load(path) }.map_err(|error| match error {
        ProbeError::NegotiationFailed(_) => "companion_negotiation_failed",
        _ => "companion_load_failed",
    })
}

pub(super) fn probe() -> Result<LibavMetadataProbe, ApiError> {
    open_companion().map_err(|reason| {
        let mut error = ApiError::new(
            501,
            "cast_backend_unavailable",
            "Cast companion is unavailable",
        );
        error.extra["backend_reason"] = json!(reason);
        error
    })
}

pub(super) fn capabilities() -> Value {
    match open_companion() {
        Ok(probe) => {
            let l0 = probe.cast_mux_available();
            let l1 = l0 && probe.live_l1_available();
            let reason = if !l0 {
                Some("companion_remux_unavailable")
            } else if !l1 {
                Some("companion_l1_unavailable")
            } else {
                None
            };
            json!({"pipeline_available":l0, "l0_available":l0, "l1_available":l1,
                "backend_reason":reason})
        }
        Err(reason) => json!({"pipeline_available":false, "l0_available":false,
            "l1_available":false, "backend_reason":reason}),
    }
}
pub(super) const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// The pitch, delay and track a file-mode output renders into its file.
/// Volume and mute stay with the receiver, as before.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Baked {
    pub key_shift: i32,
    pub offset_ms: i32,
    pub track: String,
}
impl Baked {
    /// The Host's current settings for this item, or None once it is no
    /// longer the current program (T5 retires that output).
    pub(super) fn current(app: &crate::app_state::AppState, item: &PlaylistItem) -> Option<Self> {
        let facts = app.native_output_audio_facts().ok()?;
        (facts.source.0 == item.id
            && facts.source.1 == item.item_incarnation_id
            && facts.source.2 == item.artifact_set_id)
            .then_some(Self {
                key_shift: facts.settings.key_shift,
                offset_ms: facts.settings.av_offset_ms,
                track: facts.track,
            })
    }
    /// Neutral settings keep T3's copied audio: the exact file format the
    /// store self-test qualifies. Anything else is an L1 render.
    pub(super) fn neutral(item: &PlaylistItem) -> Self {
        Self {
            key_shift: 0,
            offset_ms: 0,
            track: item.selected_audio_variant_id.clone(),
        }
    }
    pub(super) fn is_neutral(&self) -> bool {
        self.key_shift == 0 && self.offset_ms == 0
    }
}

// bm_cast_preflight_v1 scans only the selected AVC video track. Its packets
// are MP4 video samples and its byte count excludes audio and TS overhead.
fn video_facts(facts: &CastSummary) -> diagnostics::MediaPreflight {
    let duration = u64::try_from(facts.duration_us).unwrap_or(0);
    let rate = |count: u64, scale: u64| count.checked_mul(scale)?.checked_div(duration);
    diagnostics::MediaPreflight {
        video_codec: Some(diagnostics::Codec::H264),
        width: Some(facts.width),
        height: Some(facts.height),
        profile: (facts.profile >= 0).then_some(facts.profile),
        level: (facts.level >= 0).then_some(facts.level),
        fps_milli: rate(facts.packets, 1_000_000_000).and_then(|n| n.try_into().ok()),
        video_bitrate_bps: rate(facts.bytes, 8_000_000),
        has_b_frames: Some(facts.has_b_frames),
        gop_us: facts.gop_us,
        ..Default::default()
    }
}

pub(super) struct Prepared {
    pub preflight: diagnostics::MediaPreflight,
    pub file: CastFile,
    /// What the published file actually contains.
    pub baked: Baked,
    /// Why later DSP edits cannot be rendered for this source (None: an edit
    /// regenerates the file through L1).
    pub refusal: Option<&'static str>,
    /// An L1 render still in progress behind the file's declared length.
    pub growth: Option<Arc<Growth>>,
    /// Source seconds where the file starts: 0 for T3 copies (the receiver
    /// seeks), the keyframe before the requested position for L1 renders.
    pub origin: f64,
    /// Complete L1 renders: every keyframe group boundary (source
    /// microseconds, byte offset), so the file can start at one of them.
    pub keyframes: Vec<Keyframe>,
}

/// A keyframe group boundary in a complete render: source microseconds and
/// the byte offset where the group starts.
pub(super) type Keyframe = (i64, u64);

/// Source time of a keyframe group in an L1 render: the first group starts at
/// the render's source start; later groups map their video DTS through the
/// render's timestamp origin. Leading audio in the first chunk therefore does
/// not shift later groups.
pub(super) fn keyframe_source_us(
    source_start_us: i64,
    timestamp_origin_us: i64,
    first: bool,
    time_us: i64,
) -> i64 {
    if first {
        source_start_us
    } else {
        timestamp_origin_us.saturating_add(time_us)
    }
}

/// Index of the keyframe whose source time is nearest `target_us` (the
/// earlier one on a tie).
pub(super) fn nearest_keyframe(keys: &[Keyframe], target_us: i64) -> Option<usize> {
    keys.iter()
        .enumerate()
        .min_by_key(|(_, (at, _))| (at.saturating_sub(target_us)).unsigned_abs())
        .map(|(index, _)| index)
}

const TS_PACKET: usize = 188;

fn ts_pid(packet: &[u8]) -> u16 {
    (u16::from(packet[1] & 0x1f) << 8) | u16::from(packet[2])
}

/// The first PAT packet and the first packet of the PMT it names, from the
/// start of a TS: what a file that starts at a later group needs first when
/// that group carries no PSI of its own. None if either is missing.
pub(super) fn psi_prefix(head: &[u8]) -> Option<Vec<u8>> {
    let mut pat: Option<&[u8]> = None;
    let mut pmt_pid = None;
    let mut pmt: Option<&[u8]> = None;
    for packet in head.chunks_exact(TS_PACKET) {
        if packet[0] != 0x47 {
            return None;
        }
        let unit_start = packet[1] & 0x40 != 0;
        if pat.is_none() && unit_start && ts_pid(packet) == 0 {
            let mut at = 4;
            if packet[3] & 0x20 != 0 {
                at += 1 + usize::from(packet[4]);
            }
            // pointer field, then table_id .. last_section_number (8 bytes)
            at += 1 + usize::from(*packet.get(at)?);
            let mut entry = at + 8;
            while entry + 4 <= TS_PACKET {
                let program = u16::from_be_bytes([packet[entry], packet[entry + 1]]);
                if program == 0xffff {
                    break;
                }
                if program != 0 {
                    pmt_pid = Some(
                        (u16::from(packet[entry + 2] & 0x1f) << 8) | u16::from(packet[entry + 3]),
                    );
                    break;
                }
                entry += 4;
            }
            pat = Some(packet);
        } else if pmt.is_none() && unit_start && pmt_pid.is_some_and(|pid| ts_pid(packet) == pid) {
            pmt = Some(packet);
        }
        if pat.is_some() && pmt.is_some() {
            break;
        }
    }
    Some([pat?, pmt?].concat())
}

/// The same complete render starting at the keyframe group at `offset`
/// (source `start_us`): its PSI first when that group carries none, then the
/// group and everything after it. The receiver plays it from its first byte
/// without a Seek, so decoding starts at an IDR of a closed group.
/// `stop` is the attempt's stop flag: a song change, disconnect or recovery
/// cancellation ends the copy between blocks (the partial file is removed).
pub(super) fn cut_at_keyframe(
    session: &CastSession,
    file: &CastFile,
    offset: u64,
    start_us: i64,
    stop: &AtomicBool,
) -> Result<CastFile, ApiError> {
    use std::io::{Read, Seek, SeekFrom};
    let failed = || ApiError::new(409, "cast_prepare_failed", "Cannot cut cast media");
    #[cfg(test)]
    struct Cutting;
    #[cfg(test)]
    impl Drop for Cutting {
        fn drop(&mut self) {
            TEST_CUTTING.fetch_sub(1, Ordering::AcqRel);
        }
    }
    #[cfg(test)]
    TEST_CUTTING.fetch_add(1, Ordering::AcqRel);
    #[cfg(test)]
    let _cutting = Cutting;
    #[cfg(test)]
    if TEST_FAIL_CUT.load(Ordering::Acquire) {
        return Err(failed());
    }
    let mut source = std::fs::File::open(file.path()).map_err(|_| failed())?;
    let mut head = vec![0; 64 * 1024];
    let read = source.read(&mut head).map_err(|_| failed())?;
    head.truncate(read - read % TS_PACKET);
    let mut first = [0u8; TS_PACKET];
    source
        .seek(SeekFrom::Start(offset))
        .and_then(|_| source.read_exact(&mut first))
        .map_err(|_| failed())?;
    if first[0] != 0x47 {
        return Err(failed());
    }
    let prefix = if ts_pid(&first) == 0 {
        Vec::new()
    } else {
        psi_prefix(&head).ok_or_else(failed)?
    };
    let mut out = session
        .growing_ts()
        .map_err(|e| prepare_error(e, "Cannot cut cast media"))?;
    let write = |out: &mut GrowingTs, bytes: &[u8]| {
        out.write(bytes)
            .map_err(|e| prepare_error(e, "Cannot cut cast media"))
    };
    write(&mut out, &prefix)?;
    write(&mut out, &first)?;
    let cancelled = || ApiError::new(409, "cancelled", "Cast cut cancelled");
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        #[cfg(test)]
        while TEST_HOLD_CUT.load(Ordering::Acquire) && !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if stop.load(Ordering::Acquire) {
            return Err(cancelled());
        }
        let n = source.read(&mut buffer).map_err(|_| failed())?;
        if n == 0 {
            break;
        }
        write(&mut out, &buffer[..n])?;
    }
    let end_us = file
        .summary
        .source_start_us
        .saturating_add(file.summary.duration_us);
    let summary = CastSummary {
        source_start_us: start_us,
        duration_us: end_us.saturating_sub(start_us).max(1),
        ..file.summary.clone()
    };
    if stop.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    let length = out.written();
    let cut = out
        .declare(length, summary)
        .map_err(|e| prepare_error(e, "Cannot cut cast media"))?;
    out.finish()
        .map_err(|e| prepare_error(e, "Cannot cut cast media"))?;
    Ok(cut)
}

/// Time kept before the media end when a start position reaches it.
const END_MARGIN_US: i64 = 1_000_000;

/// Source microsecond a file starting at `position` begins at (its keyframe
/// is chosen by the mux). A target at or past the actual media end (a
/// compensated target near the end, or a listed duration longer than the
/// file) is kept `END_MARGIN_US` before the end: the receiver gets the final
/// group of pictures and the normal end-of-song path, never the song from 0.
/// Without media facts the target is used as is. A start within the first
/// `END_MARGIN_US` of the media (a target near its start, or very short media
/// whose end clamp reaches back there) is the ordinary file from 0: its origin
/// stays 0, so Seek targets keep the source position.
pub(super) fn position_start_us(position: f64, media: Option<(i64, i64)>) -> i64 {
    let target = (position.max(0.0) * 1_000_000.0) as i64;
    match media {
        Some((start_us, duration_us)) => {
            let end = start_us.saturating_add(duration_us);
            let kept = target.min(end.saturating_sub(END_MARGIN_US).max(start_us));
            if kept < start_us.saturating_add(END_MARGIN_US) {
                0
            } else {
                kept
            }
        }
        None => target,
    }
}

/// File delivery normally starts at 0 and the receiver seeks over SOAP, so a
/// regeneration keeps the existing position and Seek semantics.
/// `start_at_position` starts a neutral copy at the keyframe before
/// `position` instead (a reconnect, or a receiver that ignores Seek).
/// `complete` renders an L1 file to its exact length before publication,
/// for receivers that read the end of a file before playing it.
#[allow(clippy::too_many_arguments)]
pub(super) fn file(
    context: Arc<HostContext>,
    session: Arc<CastSession>,
    item: PlaylistItem,
    wanted: Baked,
    position: f64,
    start_at_position: bool,
    complete: bool,
    stop: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<Result<Prepared, ApiError>> {
    tokio::task::spawn_blocking(move || {
        let input = inputs(&context, &item)?;
        let probe = probe()?;
        let t3 = |input: &Inputs, start_us| {
            session
                .mux(
                    &probe,
                    &CastInputs {
                        video: &input.video,
                        audio: &input.audio,
                        start_us,
                    },
                    CastFormat::Ts,
                    &stop,
                )
                .map_err(|e| prepare_error(e, "Cannot prepare cast media"))
        };
        let facts = probe.cast_preflight(&input.video, &stop);
        let media = facts
            .as_ref()
            .ok()
            .map(|facts| (facts.source_start_us, facts.duration_us));
        let refusal = l1_refusal(&probe);
        if refusal.is_some()
            || (wanted.is_neutral() && wanted.track == item.selected_audio_variant_id)
        {
            // A receiver may acknowledge Seek without moving its decoder.
            // Start a recovery file at the preceding keyframe when the saved
            // position is on the source timeline.
            let start_us = if start_at_position && position > 0.0 {
                position_start_us(position, media)
            } else {
                0
            };
            let file = t3(&input, start_us)?;
            let origin = if start_us > 0 {
                (file.summary.source_start_us as f64 / 1_000_000.0).max(0.0)
            } else {
                0.0
            };
            let preflight = facts.as_ref().map(video_facts).unwrap_or_else(|_| {
                // Mux summaries include audio: only their video headers are usable here.
                diagnostics::MediaPreflight {
                    video_codec: Some(diagnostics::Codec::H264),
                    width: Some(file.summary.width),
                    height: Some(file.summary.height),
                    profile: (file.summary.profile >= 0).then_some(file.summary.profile),
                    level: (file.summary.level >= 0).then_some(file.summary.level),
                    ..Default::default()
                }
            });
            return Ok(Prepared {
                preflight,
                file,
                baked: Baked::neutral(&item),
                refusal,
                growth: None,
                origin,
                keyframes: Vec::new(),
            });
        }
        let facts = facts.map_err(|e| prepare_error(e, "Cannot inspect cast media"))?;
        // The companion handle is thread-affine (Windows): the renderer
        // thread loads its own and keeps the input leases until it ends.
        let preflight = video_facts(&facts);
        // The L1 render starts at the keyframe before the position: keep it
        // inside the media as well.
        let position = if position > 0.0 {
            position_start_us(position, media) as f64 / 1_000_000.0
        } else {
            0.0
        };
        drop(probe);
        let (ready, declared) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("cast-file-l1".into())
            .spawn(move || {
                render_growing(
                    session, input, facts, wanted, position, complete, stop, ready,
                )
            })
            .map_err(|_| ApiError::new(409, "cast_prepare_failed", "Cannot start cast render"))?;
        let (file, growth, origin, baked, keyframes) = declared
            .recv()
            .map_err(|_| ApiError::new(409, "cast_prepare_failed", "Cast render ended"))??;
        Ok(Prepared {
            preflight,
            file,
            baked: Baked {
                track: item.selected_audio_variant_id.clone(),
                ..baked
            },
            refusal: None,
            growth: Some(growth),
            origin,
            keyframes,
        })
    })
}

/// Seconds of measured bytes added to a growing file's declared length, so a
/// render that runs slightly long is padded rather than truncated.
const DECLARE_MARGIN_S: f64 = 2.0;

type Declared = Result<(CastFile, Arc<Growth>, f64, Baked, Vec<Keyframe>), ApiError>;

/// File delivery with pitch, delay or track edits (B): one L1 render at full
/// speed from the keyframe before `position`, with a fixed control snapshot
/// and the selected track. Its CBR rate is measured from the first rendered
/// seconds; the file is then published at a declared length (`ready`) while
/// rendering continues, and finally padded with null packets to that length.
/// A render that would exceed it is cut at the declared length.
#[allow(clippy::too_many_arguments)]
fn render_growing(
    session: Arc<CastSession>,
    input: Inputs,
    facts: CastSummary,
    wanted: Baked,
    position: f64,
    complete: bool,
    stop: Arc<AtomicBool>,
    ready: std::sync::mpsc::SyncSender<Declared>,
) {
    #[cfg(test)]
    struct Running;
    #[cfg(test)]
    impl Drop for Running {
        fn drop(&mut self) {
            TEST_RUNNING_RENDERS.fetch_sub(1, Ordering::AcqRel);
        }
    }
    #[cfg(test)]
    TEST_RUNNING_RENDERS.fetch_add(1, Ordering::AcqRel);
    #[cfg(test)]
    let _running = Running;
    let growth = Growth::new();
    let mut ready = Some(ready);
    let mut declared: Option<u64> = None;
    let mut truncated = false;
    let result = (|| -> Result<(), ApiError> {
        let failed = |e| prepare_error(e, "Cannot render cast media");
        let probe = probe()?;
        let mut growing = session.growing_ts().map_err(failed)?;
        let control = Control {
            offset_ms: wanted.offset_ms,
            key_shift: wanted.key_shift,
            volume_percent: 100,
            muted: false,
            track: 0,
            mode: bilikara_rust::output_audio::OffsetMode::Splice,
        };
        let end_us = facts.source_start_us.saturating_add(facts.duration_us);
        let mut origin_us = facts.source_start_us;
        let mut mark: Option<(i64, u64)> = None;
        let mut error = None;
        // Complete renders: keyframe group boundaries, delivered with the file.
        let mut keyframes: Vec<Keyframe> = Vec::new();
        let mut timestamp_origin_us = facts.source_start_us;
        let mut declare =
            |growing: &mut GrowingTs, length: u64, origin_us: i64, keyframes: Vec<Keyframe>| {
                let summary = CastSummary {
                    packets: 0,
                    bytes: 0,
                    audio_transcoded: true,
                    source_start_us: origin_us,
                    duration_us: end_us.saturating_sub(origin_us).max(1),
                    ..facts.clone()
                };
                let file = growing.declare(length, summary)?;
                growth.advance(growing.written());
                if let Some(ready) = ready.take() {
                    let _ = ready.send(Ok((
                        file,
                        growth.clone(),
                        origin_us as f64 / 1_000_000.0,
                        wanted.clone(),
                        keyframes,
                    )));
                }
                Ok::<u64, ProbeError>(length)
            };
        let rendered = probe.render_live_ts_with_events(
            &input.video,
            &[input.audio.as_path()],
            (position * 1_000_000.0) as i64,
            &stop,
            &mut |event| match event {
                Event::Start(start) => {
                    origin_us = start.source_start_us;
                    timestamp_origin_us = start.timestamp_origin_us;
                    true
                }
                Event::Data {
                    bytes,
                    time_us,
                    key,
                } => {
                    #[cfg(test)]
                    while complete
                        && TEST_HOLD_COMPLETE_RENDER.load(Ordering::Acquire)
                        && !stop.load(Ordering::Acquire)
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    if growth.abandoned() {
                        return false;
                    }
                    if complete && key {
                        keyframes.push((
                            keyframe_source_us(
                                origin_us,
                                timestamp_origin_us,
                                keyframes.is_empty(),
                                time_us,
                            ),
                            growing.written(),
                        ));
                    }
                    let room = declared.map_or(u64::MAX, |length| length - growing.written());
                    let take = if (bytes.len() as u64) <= room {
                        bytes.len()
                    } else {
                        (room - room % 188) as usize
                    };
                    if let Err(e) = growing.write(&bytes[..take]) {
                        error = Some(e);
                        return false;
                    }
                    if take < bytes.len() {
                        truncated = true;
                        growth.advance(growing.written());
                        return false;
                    }
                    if declared.is_some() {
                        growth.advance(growing.written());
                        return true;
                    }
                    // A complete render is declared at its exact length once
                    // rendering finishes (below), never while it grows.
                    if complete {
                        return true;
                    }
                    // Measure the constant mux rate over two rendered seconds.
                    match mark {
                        None if time_us >= 1_000_000 => mark = Some((time_us, growing.written())),
                        Some((at, bytes_at)) if time_us >= at + 2_000_000 => {
                            let rate = (growing.written() - bytes_at) as f64
                                / ((time_us - at) as f64 / 1_000_000.0);
                            let left = (end_us - origin_us - time_us).max(0) as f64 / 1_000_000.0;
                            let length = growing.written() as f64
                                + rate * (left + DECLARE_MARGIN_S)
                                + 64.0 * 1024.0;
                            match declare(
                                &mut growing,
                                (length as u64).div_ceil(188) * 188,
                                origin_us,
                                Vec::new(),
                            ) {
                                Ok(length) => declared = Some(length),
                                Err(e) => {
                                    error = Some(e);
                                    return false;
                                }
                            }
                        }
                        _ => {}
                    }
                    true
                }
            },
            &mut || Ok(control),
        );
        if let Some(e) = error {
            return Err(failed(e));
        }
        if !truncated {
            rendered.map_err(failed)?;
        }
        if growth.abandoned() {
            return Ok(());
        }
        // Shorter than the measuring window: publish the exact length.
        if declared.is_none() {
            let length = growing.written();
            let keyframes = std::mem::take(&mut keyframes);
            declared = Some(declare(&mut growing, length, origin_us, keyframes).map_err(failed)?);
        }
        growing.finish().map_err(failed)?;
        if !truncated {
            // The renderer fits the audio to the end of the picture.
            growth.ends_at(end_us as f64 / 1_000_000.0);
        }
        growth.complete(growing.written());
        if truncated {
            eprintln!("[cast] file render exceeded its declared length and was cut");
        }
        Ok(())
    })();
    if let Err(e) = result {
        match ready.take() {
            Some(ready) => {
                let _ = ready.send(Err(e));
            }
            None => growth.fail(),
        }
    }
}
pub(super) struct Live {
    pub preflight: diagnostics::MediaPreflight,
    pub stream: Arc<LiveStream>,
    pub l1: bool,
    /// Track ids the L1 producer renders; empty for the raw T3 stream.
    pub tracks: Vec<String>,
    /// Why this live stream is raw T3 instead of L1.
    pub refusal: Option<&'static str>,
    /// Source seconds at which the picture ends, measured before publication.
    /// L1 audio ends with it; copied audio may end later.
    pub video_end: f64,
    task: Option<tokio::task::JoinHandle<Result<(), ApiError>>>,
}
impl Live {
    pub async fn check(&mut self) -> Result<(), ApiError> {
        if self.task.as_ref().is_some_and(|task| task.is_finished()) {
            self.task
                .take()
                .unwrap()
                .await
                .map_err(|_| ApiError::new(409, "cast_prepare_failed", "Live producer failed"))??;
        }
        Ok(())
    }
    pub async fn stop(self) {
        self.stream.cancel();
        if let Some(task) = self.task {
            let _ = task.await;
        }
    }
}
pub(super) async fn live(
    context: Arc<HostContext>,
    item: PlaylistItem,
    position: f64,
    identity: (u64, u64),
    cancel: &CancellationToken,
) -> Result<Live, ApiError> {
    // Fail before publishing a URI when the selected input or companion is absent.
    let (stream, producer) =
        LiveStream::playback().map_err(|_| ApiError::invalid("Invalid live options"))?;
    let producing = stream.clone();
    let (ready, started) = tokio::sync::oneshot::channel();
    let task = tokio::task::spawn_blocking(move || {
        // The companion handle is thread-affine on Windows; initialize and use
        // it on this producer, acknowledge readiness before publishing its URI.
        let prepared = (|| {
            let probe = probe()?;
            let base = inputs(&context, &item)?;
            // Validate the source and reuse its preflight metadata for L1.
            let facts = probe
                .cast_preflight(&base.video, producing.cancellation())
                .map_err(|e| prepare_error(e, "Cannot inspect live media"))?;
            let refusal = l1_refusal(&probe);
            // Keep the base leases until the L1 set holds its own pins.
            let input = if refusal.is_none() {
                inputs_for(&context, &item, true)?
            } else {
                base
            };
            Ok((input, probe, facts, refusal))
        })();
        let (input, probe, facts, refusal) = match prepared {
            Ok(prepared) => prepared,
            Err(e) => {
                let _ = ready.send(Err(e));
                producing.cancel();
                return Ok(());
            }
        };
        let tracks = input.tracks.iter().map(|(id, _)| id.clone()).collect();
        let video_end =
            facts.source_start_us.saturating_add(facts.duration_us) as f64 / 1_000_000.0;
        if ready
            .send(Ok((refusal, tracks, video_facts(&facts), video_end)))
            .is_err()
        {
            producing.cancel();
            return Ok(());
        }
        if refusal.is_none() {
            return super::l1::generate(
                &probe, &input, &item, facts, position, identity, producing, producer,
            );
        }
        producer
            .generate(
                &probe,
                &CastInputs {
                    video: &input.video,
                    audio: &input.audio,
                    start_us: (position * 1_000_000.0) as i64,
                },
                MAX_BYTES,
            )
            .map(|_| ())
            .map_err(|_| ApiError::new(409, "cast_prepare_failed", "Cannot generate live media"))
    });
    let initialized = started.await.unwrap_or_else(|_| {
        Err(ApiError::new(
            409,
            "cast_prepare_failed",
            "Live producer failed",
        ))
    });
    let (refusal, tracks, preflight, video_end) = match initialized {
        Ok(prepared) => prepared,
        Err(e) => {
            stream.cancel();
            let _ = task.await;
            return Err(e);
        }
    };
    let mut live = Live {
        preflight,
        stream,
        l1: refusal.is_none(),
        tracks,
        refusal,
        video_end,
        task: Some(task),
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while live.stream.snapshot().start.is_none() {
        if cancel.is_cancelled() || tokio::time::Instant::now() >= deadline {
            live.stop().await;
            return Err(ApiError::new(
                409,
                "cast_prepare_failed",
                "Live start unavailable",
            ));
        }
        if let Err(error) = live.check().await {
            live.stop().await;
            return Err(error);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Ok(live)
}

#[cfg(test)]
mod android_tests;

#[cfg(test)]
mod selection_tests {
    use super::*;

    fn variants(spec: &[(&str, bool)]) -> Vec<serde_json::Map<String, Value>> {
        spec.iter()
            .map(|(id, cached)| {
                let mut v = json!({"id":id});
                if *cached {
                    v["audio_url"] = json!(format!("/media/{id}.m4a"));
                }
                v.as_object().unwrap().clone()
            })
            .collect()
    }

    #[test]
    fn l1_sends_the_selected_track_and_one_cached_partner_in_item_order() {
        let pair = variants(&[("original", true), ("instrumental", true)]);
        assert_eq!(
            l1_track_ids(&pair, "instrumental"),
            ["original", "instrumental"]
        );
        // More than the ABI's two tracks: the selected one plus the first
        // other cached variant; uncached variants no longer refuse L1.
        let pages = variants(&[("p1", false), ("p2", true), ("p3", true), ("p4", true)]);
        assert_eq!(l1_track_ids(&pages, "p4"), ["p2", "p4"]);
        assert_eq!(l1_track_ids(&pages, "p2"), ["p2", "p3"]);
        assert_eq!(l1_track_ids(&variants(&[("solo", true)]), "solo"), ["solo"]);
        // The selected track must itself be cached (inputs() refuses first).
        assert_eq!(l1_track_ids(&pages, "p1"), ["p2"]);
    }
}
