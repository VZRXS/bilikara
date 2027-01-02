// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Demand-driven conversion. AppState owns decisions; one joined worker owns
//! blocking reads/encoding. No source path or decoder error enters projections.
use super::{
    policy::{self, Facts},
    *,
};
use crate::experimental_libav::{
    LibavMetadataProbe, ProbeError, StreamType,
    cast_mux::{CastSession, EarFile},
};
use std::collections::HashSet;

pub const QUOTA: u64 = 256 * 1024 * 1024;
const MAX_FAILURES: usize = 1024;
const UNKNOWN_ESTIMATE: u64 = 32 * 1024 * 1024;
fn estimated_bytes(duration_us: Option<i64>) -> u64 {
    duration_us
        .filter(|duration| *duration > 0)
        .map(|duration| (duration as u64).saturating_mul(30_000) / 1_000_000 + 65_536)
        .unwrap_or(UNKNOWN_ESTIMATE)
        .min(QUOTA)
}
const IDLE: Duration = Duration::from_secs(600);
const UNKNOWN_TIMEOUT: Duration = Duration::from_secs(600);
fn transcode_timeout(duration_us: Option<i64>) -> Duration {
    duration_us
        .filter(|duration| *duration > 0)
        .map(|duration| {
            Duration::from_micros((duration as u64).saturating_mul(2))
                .saturating_add(Duration::from_secs(30))
                .min(Duration::from_secs(1800))
        })
        .unwrap_or(UNKNOWN_TIMEOUT)
}
pub(super) const RETRY_MS: u64 = 2000;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    artifact: String,
    variant: String,
    version: u32,
}
impl Key {
    pub(super) fn new(artifact: &str, variant: &str) -> Self {
        Self {
            artifact: artifact.into(),
            variant: variant.into(),
            version: policy::PARAMETERS_VERSION,
        }
    }
}
enum Outcome {
    Original,
    Waiting,
    Queued,
    Running,
    Ready(Arc<EarFile>),
    Failed(&'static str),
    // Once the process failure ledger is full, no new conversions are admitted.
    // This state can be pruned: the process-wide latch prevents later retries.
    Suppressed,
}
struct Entry {
    facts: Facts,
    estimate: u64,
    timeout: Duration,
    route: String,
    outcome: Outcome,
    read_at: Instant,
}

/// Process-local NativeSession state, deliberately excluded from checkpoints.
/// Completed outputs use a 256 MiB independent budget. Failure entries outlive
/// eviction so repeated Remote polls never restart a broken artifact. Reports
/// retain only the last 20 fixed stages/timings and bounded source codec facts.
#[derive(Default)]
pub struct State {
    entries: HashMap<Key, Entry>,
    worker_started: bool,
    worker_thread: Option<thread::Thread>,
    last_request: Option<Instant>,
    attempts: u64,
    completed: u64,
    cancelled: u64,
    failures: usize,
    recent: VecDeque<Value>,
}
impl State {
    fn register(
        &mut self,
        key: Key,
        route: String,
        observation: (Facts, u64, bool, Duration),
        available: bool,
    ) {
        if self.entries.contains_key(&key) {
            return;
        }
        let (facts, estimate, valid, timeout) = observation;
        let failure = if !available {
            Some("ear_transcode_unavailable")
        } else if !valid {
            Some("source_metadata")
        } else {
            None
        };
        let required = policy::needs_transcode(&facts);
        self.entries.insert(
            key.clone(),
            Entry {
                facts,
                estimate,
                timeout,
                route,
                read_at: Instant::now(),
                outcome: if required {
                    if self.failures >= MAX_FAILURES {
                        Outcome::Suppressed
                    } else {
                        Outcome::Waiting
                    }
                } else {
                    Outcome::Original
                },
            },
        );
        if required && let Some(reason) = failure {
            self.finish(&key, Err(reason), Duration::ZERO);
        }
    }
    pub(super) fn touch(&mut self) {
        self.last_request = Some(Instant::now());
    }
    fn active(&self, now: Instant) -> bool {
        self.last_request
            .is_some_and(|at| now.saturating_duration_since(at) < IDLE)
    }
    pub(super) fn facts(&self, key: &Key) -> Option<&Facts> {
        self.entries.get(key).map(|entry| &entry.facts)
    }
    pub(super) fn failed(&self, key: &Key) -> bool {
        self.entries
            .get(key)
            .is_some_and(|entry| matches!(entry.outcome, Outcome::Failed(_) | Outcome::Suppressed))
    }
    pub(super) fn project(&self, key: &Key, track: &mut Value) {
        if let Some(entry) = self.entries.get(key) {
            track["source_codec"] = json!(entry.facts.codec);
            track["source_rate"] = json!(entry.facts.rate);
            if !policy::needs_transcode(&entry.facts) {
                return;
            }
            match &entry.outcome {
                Outcome::Ready(_) => {
                    track["delivery"] = json!("transcoded");
                    track["state"] = json!("ready");
                    track["mime"] = json!("audio/mp4");
                    track["codec"] = json!("mp4a.40.2");
                }
                Outcome::Failed(reason) => {
                    track["delivery"] = json!("original_fallback");
                    track["state"] = json!("failed");
                    track["reason"] = json!(if *reason == "ear_transcode_unavailable" {
                        *reason
                    } else {
                        "ear_transcode_failed"
                    });
                }
                Outcome::Suppressed => {
                    track["delivery"] = json!("original_fallback");
                    track["state"] = json!("failed");
                    track["reason"] = json!("ear_transcode_failed");
                }
                _ => {
                    track["state"] = json!("preparing");
                    track["retry_after_ms"] = json!(RETRY_MS);
                }
            }
        }
    }
    pub(super) fn audio(&mut self, key: &Key) -> Result<Option<Arc<EarFile>>, ApiError> {
        self.touch();
        let Some(entry) = self.entries.get_mut(key) else {
            return Ok(None);
        };
        entry.read_at = Instant::now();
        match &entry.outcome {
            Outcome::Ready(file) => Ok(Some(file.clone())),
            Outcome::Original | Outcome::Failed(_) | Outcome::Suppressed => Ok(None),
            _ => {
                let mut error = ApiError::new(409, "ear_track_preparing", "正在准备音轨");
                error.extra = json!({"retry_after_ms":RETRY_MS});
                Err(error)
            }
        }
    }
    fn enqueue(&mut self, selected: &HashSet<Key>) {
        self.touch();
        for (key, entry) in &mut self.entries {
            if selected.contains(key) && matches!(entry.outcome, Outcome::Waiting) {
                entry.outcome = Outcome::Queued;
            }
        }
        if let Some(worker) = &self.worker_thread {
            worker.unpark();
        }
    }
    fn poll_interval(&self) -> Duration {
        if self
            .entries
            .values()
            .any(|entry| matches!(entry.outcome, Outcome::Queued | Outcome::Running))
        {
            Duration::from_millis(100)
        } else {
            // Ready files only need the once-per-second retirement pass.
            // Keep this bounded so shutdown observes stop within one wait.
            Duration::from_secs(1)
        }
    }
    fn next(&mut self, window: &HashMap<Key, u8>, now: Instant) -> Option<Key> {
        let active = self.active(now);
        for (key, entry) in &mut self.entries {
            if (!active || !window.contains_key(key)) && matches!(entry.outcome, Outcome::Queued) {
                entry.outcome = Outcome::Waiting;
            }
        }
        if !active {
            return None;
        }
        self.entries
            .iter()
            .filter(|(key, entry)| {
                window.contains_key(*key) && matches!(entry.outcome, Outcome::Queued)
            })
            .min_by_key(|(key, entry)| (window[*key], entry.read_at, key.variant.clone()))
            .map(|(key, _)| key.clone())
    }
    fn evict(
        &mut self,
        window: &HashMap<Key, u8>,
        used: u64,
        needed: u64,
        quota: u64,
    ) -> Vec<Arc<EarFile>> {
        let mut eligible: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(key, entry)| match &entry.outcome {
                Outcome::Ready(file)
                    if !window.contains_key(key) && Arc::strong_count(file) == 1 =>
                {
                    Some((key.clone(), entry.read_at))
                }
                _ => None,
            })
            .collect();
        eligible.sort_by_key(|(_, at)| *at);
        let mut available = quota.saturating_sub(used);
        let mut retired = Vec::new();
        for (key, _) in eligible {
            if available >= needed {
                break;
            }
            if let Some(entry) = self.entries.get_mut(&key)
                && let Outcome::Ready(file) = std::mem::replace(
                    &mut entry.outcome,
                    if self.failures >= MAX_FAILURES {
                        Outcome::Suppressed
                    } else {
                        Outcome::Waiting
                    },
                )
            {
                available = available.saturating_add(file.summary.bytes);
                retired.push(file);
            }
        }
        retired
    }
    fn retire_sources(&mut self, artifacts: &HashSet<String>) -> Vec<Arc<EarFile>> {
        let mut retired = Vec::new();
        let obsolete: Vec<_> = self
            .entries
            .iter()
            .filter(|(key, entry)| {
                !artifacts.contains(&key.artifact) && !matches!(entry.outcome, Outcome::Failed(_))
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in obsolete {
            if let Some(Entry {
                outcome: Outcome::Ready(file),
                ..
            }) = self.entries.remove(&key)
            {
                retired.push(file);
            }
        }
        retired
    }
    fn finish(&mut self, key: &Key, result: Result<Arc<EarFile>, &'static str>, elapsed: Duration) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        if matches!(entry.outcome, Outcome::Failed(_) | Outcome::Suppressed) {
            return;
        }
        let stage = match result {
            Ok(file) => {
                entry.outcome = Outcome::Ready(file);
                self.completed += 1;
                "complete"
            }
            Err("cancelled" | "yield") => {
                if !matches!(entry.outcome, Outcome::Running) {
                    return;
                }
                entry.outcome = Outcome::Queued;
                self.cancelled += 1;
                "cancelled"
            }
            Err(reason) => {
                if self.failures < MAX_FAILURES {
                    entry.outcome = Outcome::Failed(reason);
                    self.failures += 1;
                } else {
                    // Concurrent probing can fill the ledger while this one
                    // worker is still encoding. The process latch covers it.
                    entry.outcome = Outcome::Suppressed;
                }
                reason
            }
        };
        self.recent.push_back(
            json!({"stage":stage,"elapsed_ms":elapsed.as_millis().min(u64::MAX as u128) as u64,
            "source_codec":entry.facts.codec,"source_rate":entry.facts.rate}),
        );
        while self.recent.len() > 20 {
            self.recent.pop_front();
        }
        if self.failures >= MAX_FAILURES {
            for entry in self.entries.values_mut() {
                if matches!(entry.outcome, Outcome::Waiting | Outcome::Queued) {
                    entry.outcome = Outcome::Suppressed;
                }
            }
        }
    }
    pub(crate) fn diagnostics(&self) -> Value {
        json!({"queued":self.entries.values().filter(|e| matches!(e.outcome, Outcome::Queued)).count(),
            "running":self.entries.values().filter(|e| matches!(e.outcome, Outcome::Running)).count(),
            "ready":self.entries.values().filter(|e| matches!(e.outcome, Outcome::Ready(_))).count(),
            "failed":self.entries.values().filter(|e| matches!(e.outcome, Outcome::Failed(_))).count(),
            "admission_closed":self.failures >= MAX_FAILURES,
            "attempts":self.attempts,"completed":self.completed,"cancelled":self.cancelled,"recent":self.recent})
    }
}

pub(super) fn window(app: &AppState) -> Result<HashMap<Key, u8>, ApiError> {
    Ok(candidates(app)?
        .iter()
        .filter(|(item, _)| item.cache_status == "ready")
        .flat_map(|(item, role)| {
            item.audio_variants.iter().filter_map(move |variant| {
                Some((
                    Key::new(&item.artifact_set_id, variant["id"].as_str()?),
                    u8::from(*role != "current"),
                ))
            })
        })
        .collect())
}
fn cast_busy(app: &mut AppState) -> bool {
    let cast = &app.native().cast;
    cast.owns_playback
        || cast.pipeline_running
        || cast.self_test.running
        || cast.phase == super::super::cast_session::Phase::Connecting
}
fn stop_reason(
    app: &mut AppState,
    key: &Key,
    elapsed: Duration,
    now: Instant,
) -> Result<Option<&'static str>, ApiError> {
    let timeout = app
        .native()
        .ear_transcode
        .entries
        .get(key)
        .map_or(UNKNOWN_TIMEOUT, |entry| entry.timeout);
    if elapsed >= timeout {
        return Ok(Some("timeout"));
    }
    let window = window(app)?;
    if !window.contains_key(key)
        || !app.native().ear_transcode.active(now)
        || !app.native_ear_enabled()?
    {
        return Ok(Some("cancelled"));
    }
    let current_waiting = window.get(key) == Some(&1)
        && app
            .native()
            .ear_transcode
            .entries
            .iter()
            .any(|(candidate, entry)| {
                window.get(candidate) == Some(&0) && matches!(entry.outcome, Outcome::Queued)
            });
    Ok((cast_busy(app) || current_waiting).then_some("yield"))
}
struct SourceLease(String);
impl Drop for SourceLease {
    fn drop(&mut self) {
        let handle = std::mem::take(&mut self.0);
        retire_state(move |app| {
            app.native_unpin_media(&handle);
            Ok(())
        });
    }
}
fn source_path(context: &HostContext, route: &str) -> Result<PathBuf, &'static str> {
    let relative = route
        .strip_prefix("/media/")
        .and_then(files::safe_relative)
        .ok_or("source")?;
    let root = context.cache_root.canonicalize().map_err(|_| "source")?;
    let path = root.join(relative).canonicalize().map_err(|_| "source")?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("source");
    }
    Ok(path)
}
fn probe() -> Option<LibavMetadataProbe> {
    #[cfg(test)]
    if let Some(path) = std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION") {
        return unsafe { LibavMetadataProbe::load(Path::new(&path)) }.ok();
    }
    let path = crate::media_routing::output_companion()?;
    unsafe { LibavMetadataProbe::load(path) }.ok()
}

fn inspect(
    path: &Path,
    probe: Option<&LibavMetadataProbe>,
    stop: &AtomicBool,
) -> (Facts, u64, bool, Duration) {
    let mut facts = Facts::default();
    let mut duration_us = None;
    if let Some(metadata) = probe.and_then(|p| p.probe_metadata(path, stop).ok()) {
        duration_us = metadata.duration_us;
        if let Some(stream) = metadata
            .streams
            .iter()
            .find(|s| s.media_type == StreamType::Audio)
        {
            facts = Facts {
                codec: stream.codec_name.clone(),
                rate: stream.sample_rate_hz,
                channels: stream.channel_count,
                aac_object_type: None,
            };
        }
    }
    // These are existing Rust container readers, not a semantic fallback or
    // audio decoder. They also supply facts when the optional companion is absent.
    if let Ok(reader) = claxon::FlacReader::open(path) {
        let info = reader.streaminfo();
        facts = Facts {
            codec: Some("flac".into()),
            rate: Some(info.sample_rate),
            channels: Some(info.channels),
            aac_object_type: None,
        };
        duration_us = info
            .samples
            .map(|samples| (samples * 1_000_000 / u64::from(info.sample_rate.max(1))) as i64);
    } else if let Ok(Some(config)) = crate::media_backend::aac_decoder_specific_config(path) {
        facts = policy::with_aac_config(facts, &config);
    }
    let valid = facts.codec.is_some();
    if !valid && path.extension().is_some_and(|ext| ext == "flac") {
        facts.codec = Some("flac".into());
    }
    let estimate = estimated_bytes(duration_us);
    (facts, estimate, valid, transcode_timeout(duration_us))
}

/// Read only missing immutable facts, outside AppState. Authorization and the
/// current/next/artifact window are checked both before and after the read.
pub(super) fn prepare(
    context: &Arc<HostContext>,
    identity: &Identity,
    address: IpAddr,
    query: &str,
    schedule: bool,
) -> Result<(), ApiError> {
    let query_values: HashMap<_, _> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let want = query_values.get("want");
    let inputs = with_app(|app| {
        authorize_audio(app, identity, address)?;
        tracks(app, query)?; // validates query before any I/O or task admission
        let mut inputs = Vec::new();
        for (item, _) in candidates(app)? {
            if item.cache_status != "ready" {
                continue;
            }
            for variant in &item.audio_variants {
                let Some(id) = variant["id"].as_str() else {
                    continue;
                };
                let key = Key::new(&item.artifact_set_id, id);
                if app.native().ear_transcode.entries.contains_key(&key) {
                    continue;
                }
                let route = select(
                    app,
                    &format!(
                        "/api/ear-monitor/audio/{}/{}/{}",
                        item.id, item.artifact_set_id, id
                    ),
                )?
                .0;
                inputs.push((key, route, flac_hint(app, &item, variant)));
            }
        }
        Ok(inputs)
    })?;
    let probe = (!inputs.is_empty()).then(probe).flatten();
    let available = probe
        .as_ref()
        .is_some_and(LibavMetadataProbe::ear_audio_available);
    for (key, route, flac) in inputs {
        let lease = SourceLease(with_app(|app| {
            authorize_audio(app, identity, address)?;
            if !window(app)?.contains_key(&key) {
                return Err(ApiError::new(404, "not_current", "音轨已过期"));
            }
            app.native_pin_media(&route)
        })?);
        let mut observation = source_path(context, &route)
            .map(|path| inspect(&path, probe.as_ref(), &context.stop))
            .unwrap_or_else(|_| {
                (
                    Facts {
                        codec: flac.then(|| "flac".into()),
                        ..Facts::default()
                    },
                    UNKNOWN_ESTIMATE,
                    false,
                    UNKNOWN_TIMEOUT,
                )
            });
        if flac {
            observation.0.codec.get_or_insert_with(|| "flac".into());
        }
        with_app(|app| {
            authorize_audio(app, identity, address)?;
            if window(app)?.contains_key(&key) {
                app.native()
                    .ear_transcode
                    .register(key, route, observation, available);
            }
            Ok(())
        })?;
        drop(lease);
    }
    with_app(|app| {
        authorize_audio(app, identity, address)?;
        app.native().ear_transcode.touch();
        if !schedule {
            return Ok(());
        }
        let selected = candidates(app)?
            .iter()
            .filter(|(item, _)| item.cache_status == "ready")
            .flat_map(|(item, _)| {
                item.audio_variants.iter().filter_map(|variant| {
                    let id = variant["id"].as_str()?;
                    let selection = if query_values.get("item_id").is_none_or(|id| id == &item.id) {
                        want.map(String::as_str)
                            .unwrap_or(&item.selected_audio_variant_id)
                    } else {
                        &item.selected_audio_variant_id
                    };
                    let selection = if item
                        .audio_variants
                        .iter()
                        .any(|v| v["id"].as_str() == Some(selection))
                    {
                        selection
                    } else {
                        &item.selected_audio_variant_id
                    };
                    (id == selection).then(|| Key::new(&item.artifact_set_id, id))
                })
            })
            .collect();
        app.native().ear_transcode.enqueue(&selected);
        ensure_worker(app, context);
        Ok(())
    })
}

fn ensure_worker(app: &mut AppState, context: &Arc<HostContext>) {
    if app.native().ear_transcode.worker_started {
        return;
    }
    let ctx = context.clone();
    if context.spawn("ear-transcode", move || run(ctx)).is_ok() {
        app.native().ear_transcode.worker_started = true;
    } else {
        let state = &mut app.native().ear_transcode;
        let queued: Vec<_> = state
            .entries
            .iter()
            .filter(|(_, entry)| matches!(entry.outcome, Outcome::Queued | Outcome::Waiting))
            .map(|(key, _)| key.clone())
            .collect();
        for key in queued {
            state.finish(&key, Err("ear_transcode_unavailable"), Duration::ZERO);
        }
    }
}
fn low_priority() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
        }
        // Darwin QOS_CLASS_BACKGROUND; affects this worker, not Host rendering.
        pthread_set_qos_class_self_np(0x09, 0);
    }
}
fn render_task(
    context: &HostContext,
    session: &CastSession,
    probe: &LibavMetadataProbe,
    path: &Path,
    poll: &dyn Fn() -> bool,
) -> Result<EarFile, ProbeError> {
    let task_stop = AtomicBool::new(false);
    session.ear_audio(probe, path, &task_stop, &|| {
        context.stop.load(Ordering::Acquire) || poll()
    })
}
fn run(context: Arc<HostContext>) {
    low_priority();
    let _ = with_app(|app| {
        app.native().ear_transcode.worker_thread = Some(thread::current());
        Ok(())
    });
    let mut storage = None;
    let mut collection_at = Instant::now();
    while !context.stop.load(Ordering::Acquire) {
        if collection_at.elapsed() >= Duration::from_secs(1) {
            let retired = with_app(|app| {
                let artifacts = app.native_ear_artifacts();
                Ok(app.native().ear_transcode.retire_sources(&artifacts))
            });
            drop(retired);
            collection_at = Instant::now();
        }
        let idle_delay = std::cell::Cell::new(Duration::from_secs(1));
        let task = with_app(|app| {
            let window = window(app)?;
            let key = app.native().ear_transcode.next(&window, Instant::now());
            idle_delay.set(app.native().ear_transcode.poll_interval());
            if cast_busy(app) || !app.native_ear_enabled()? {
                return Ok(None);
            }
            let Some(key) = key else {
                return Ok(None);
            };
            let route = app.native().ear_transcode.entries[&key].route.clone();
            let pin = match app.native_pin_media(&route) {
                Ok(pin) => pin,
                Err(_) => {
                    app.native()
                        .ear_transcode
                        .finish(&key, Err("source"), Duration::ZERO);
                    return Ok(None);
                }
            };
            let state = &mut app.native().ear_transcode;
            state.entries.get_mut(&key).unwrap().outcome = Outcome::Running;
            state.attempts += 1;
            let timeout = state.entries[&key].timeout;
            Ok(Some((key, route, SourceLease(pin), timeout)))
        })
        .ok()
        .flatten();
        let Some((key, route, lease, timeout)) = task else {
            thread::park_timeout(idle_delay.get());
            continue;
        };
        let started = Instant::now();
        let reason = std::cell::Cell::new("cancelled");
        let last_poll = std::cell::Cell::new(None::<Instant>);
        let poll = || {
            if started.elapsed() >= timeout {
                reason.set("timeout");
                return true;
            }
            if last_poll
                .get()
                .is_some_and(|at| at.elapsed() < Duration::from_millis(50))
            {
                return false;
            }
            last_poll.set(Some(Instant::now()));
            match with_app(|app| stop_reason(app, &key, started.elapsed(), Instant::now())) {
                Ok(None) => false,
                Ok(Some(stage)) => {
                    reason.set(stage);
                    true
                }
                Err(_) => true,
            }
        };
        let result = (|| {
            if poll() {
                return Err(reason.get());
            }
            let probe = probe()
                .filter(LibavMetadataProbe::ear_audio_available)
                .ok_or("ear_transcode_unavailable")?;
            if storage.is_none() {
                storage = Some(
                    CastSession::new_checked(&context.cache_root, QUOTA, true, |p| {
                        context.cleanup.permits(p)
                    })
                    .map_err(|_| "storage")?,
                );
            }
            let session = storage.as_ref().unwrap();
            let retired = with_app(|app| {
                let window = window(app)?;
                let state = &mut app.native().ear_transcode;
                let estimate = state.entries[&key].estimate;
                Ok(state.evict(&window, session.used_bytes(), estimate, QUOTA))
            })
            .map_err(|_| "state")?;
            drop(retired); // filesystem deletion stays outside the AppState lock
            let path = source_path(&context, &route)?;
            render_task(&context, session, &probe, &path, &poll)
                .map(Arc::new)
                .map_err(|error| match error {
                    ProbeError::Cancelled => reason.get(),
                    ProbeError::Unavailable(_) | ProbeError::NegotiationFailed(_) => {
                        "ear_transcode_unavailable"
                    }
                    _ => "encode_or_storage",
                })
        })();
        let _ = with_app(|app| {
            app.native()
                .ear_transcode
                .finish(&key, result, started.elapsed());
            Ok(())
        });
        drop(lease);
    }
    let _ = with_app(|app| {
        app.native().ear_transcode.worker_started = false;
        app.native().ear_transcode.worker_thread = None;
        Ok(())
    });
}

struct Reader {
    file: tokio::io::Take<tokio::fs::File>,
    // Declaration order closes the OS handle before deleting the final lease.
    _lease: Arc<EarFile>,
}
impl tokio::io::AsyncRead for Reader {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.file).poll_read(cx, buf)
    }
}
pub(super) async fn serve(
    lease: Arc<EarFile>,
    headers: &HeaderMap,
    head: bool,
) -> Result<Response, ApiError> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(lease.path())
        .await
        .map_err(|_| ApiError::new(500, "ear_read", "无法读取垫音音轨"))?;
    let length = lease.summary.bytes;
    let (start, end, partial) =
        match files::byte_range(headers.get("range").and_then(|v| v.to_str().ok()), length) {
            Ok(range) => range,
            Err(error) => {
                let mut response = error.response();
                response.headers_mut().insert(
                    "content-range",
                    format!("bytes */{length}").parse().unwrap(),
                );
                return Ok(response);
            }
        };
    file.seek(std::io::SeekFrom::Start(start))
        .await
        .map_err(|_| ApiError::new(500, "ear_seek", "音轨跳转失败"))?;
    let body = if head {
        Body::empty()
    } else {
        Body::from_stream(tokio_util::io::ReaderStream::with_capacity(
            Reader {
                file: file.take(end - start + 1),
                _lease: lease,
            },
            64 * 1024,
        ))
    };
    let mut response = body.into_response();
    *response.status_mut() = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let headers = response.headers_mut();
    headers.insert("content-type", "audio/mp4".parse().unwrap());
    headers.insert("accept-ranges", "bytes".parse().unwrap());
    headers.insert(
        "content-length",
        (end - start + 1).to_string().parse().unwrap(),
    );
    if partial {
        headers.insert(
            "content-range",
            format!("bytes {start}-{end}/{length}").parse().unwrap(),
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{context, fixture, fixture_with_audio, request};
    use super::*;
    use crate::experimental_libav::ear_audio::EarAudioSummary;

    fn root() -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".tmp")
            .join(format!("ear-h2-{}", token().unwrap()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }
    fn entry(outcome: Outcome) -> Entry {
        Entry {
            facts: Facts {
                codec: Some("flac".into()),
                rate: Some(96000),
                channels: Some(2),
                aac_object_type: None,
            },
            estimate: 4,
            timeout: UNKNOWN_TIMEOUT,
            route: "/media/artifacts/secret/audio.flac".into(),
            outcome,
            read_at: Instant::now(),
        }
    }
    fn bytes(session: &CastSession, value: &[u8]) -> Arc<EarFile> {
        Arc::new(
            session
                .render_ear(&AtomicBool::new(false), &|| false, |path, _| {
                    std::fs::write(path, value).unwrap();
                    Ok(EarAudioSummary {
                        bytes: value.len() as u64,
                        packets: 1,
                        frames: 1,
                    })
                })
                .unwrap(),
        )
    }
    #[test]
    fn cancellation_counts_running_attempts_once_and_ignores_queue_retirement() {
        let mut state = State::default();
        let key = Key::new("old", "flac");
        state.entries.insert(key.clone(), entry(Outcome::Running));
        state.finish(&key, Err("cancelled"), Duration::from_secs(1));
        state.finish(&key, Err("cancelled"), Duration::from_secs(1));
        assert_eq!(state.diagnostics()["cancelled"], 1);
        assert!(state.next(&HashMap::new(), Instant::now()).is_none());
        assert_eq!(state.diagnostics()["cancelled"], 1);
        state.enqueue(&HashSet::from([key.clone()]));
        assert!(state.next(&HashMap::new(), Instant::now()).is_none());
        assert_eq!(state.diagnostics()["cancelled"], 1);
        state.entries.get_mut(&key).unwrap().outcome = Outcome::Running;
        state.finish(&key, Err("yield"), Duration::from_secs(1));
        assert_eq!(state.diagnostics()["cancelled"], 2);
    }
    #[test]
    fn unknown_duration_reserves_space_without_evicting_every_ready_file() {
        for duration in [None, Some(0), Some(-1)] {
            assert_eq!(estimated_bytes(duration), 32 * 1024 * 1024);
        }
        assert_eq!(estimated_bytes(Some(1_000_000)), 95_536);
        assert_eq!(estimated_bytes(Some(i64::MAX)), QUOTA);
        let root = root();
        let storage = CastSession::new_ear(&root, QUOTA).unwrap();
        let mut state = State::default();
        for artifact in ["a", "b", "c"] {
            state.entries.insert(
                Key::new(artifact, "flac"),
                entry(Outcome::Ready(bytes(&storage, b"1234"))),
            );
        }
        // Other pinned outputs occupy the balance. Unknown duration needs only
        // four additional bytes here, not the entire 256 MiB budget.
        assert!(
            state
                .evict(
                    &HashMap::new(),
                    QUOTA - UNKNOWN_ESTIMATE,
                    estimated_bytes(None),
                    QUOTA
                )
                .is_empty()
        );
        let retired = state.evict(
            &HashMap::new(),
            QUOTA - UNKNOWN_ESTIMATE + 4,
            estimated_bytes(None),
            QUOTA,
        );
        assert_eq!(retired.len(), 1);
        assert_eq!(state.diagnostics()["ready"], 2);
        drop(retired);
        drop(state);
        drop(storage);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn retirement_prunes_states_and_bounded_failures_never_retry() {
        let mut state = State::default();
        for outcome in [
            Outcome::Original,
            Outcome::Waiting,
            Outcome::Queued,
            Outcome::Suppressed,
        ] {
            state
                .entries
                .insert(Key::new("retired", "a"), entry(outcome));
            assert!(state.retire_sources(&HashSet::new()).is_empty());
            assert!(state.entries.is_empty());
        }
        let pending = Key::new("pending", "a");
        let running = Key::new("in-flight", "a");
        state
            .entries
            .insert(running.clone(), entry(Outcome::Running));
        state
            .entries
            .insert(pending.clone(), entry(Outcome::Queued));
        for index in 0..MAX_FAILURES {
            let key = Key::new(&format!("failed-{index}"), "a");
            state.register(
                key,
                "/media/private.flac".into(),
                (entry(Outcome::Waiting).facts, 4, true, UNKNOWN_TIMEOUT),
                false,
            );
        }
        assert!(matches!(
            state.entries[&pending].outcome,
            Outcome::Suppressed
        ));
        state.finish(&running, Err("decode"), Duration::from_secs(1));
        assert!(matches!(
            state.entries[&running].outcome,
            Outcome::Suppressed
        ));
        assert_eq!(state.failures, MAX_FAILURES);
        drop(state.retire_sources(&HashSet::new()));
        assert_eq!(state.entries.len(), MAX_FAILURES);
        for index in 0..20 {
            let key = Key::new(&format!("new-{index}"), "a");
            state.register(
                key.clone(),
                "/media/private.flac".into(),
                (entry(Outcome::Waiting).facts, 4, true, UNKNOWN_TIMEOUT),
                true,
            );
            assert!(state.failed(&key));
            assert!(state.audio(&key).unwrap().is_none());
            state.enqueue(&HashSet::from([key.clone()]));
            assert!(
                state
                    .next(&HashMap::from([(key, 0)]), Instant::now())
                    .is_none()
            );
            drop(state.retire_sources(&HashSet::new()));
            assert_eq!(state.entries.len(), MAX_FAILURES);
        }
        let old = Key::new("failed-0", "a");
        state.register(
            old.clone(),
            "new path".into(),
            (entry(Outcome::Waiting).facts, 4, true, UNKNOWN_TIMEOUT),
            true,
        );
        assert!(matches!(
            state.entries[&old].outcome,
            Outcome::Failed("ear_transcode_unavailable")
        ));
        assert_eq!(state.diagnostics()["failed"], MAX_FAILURES);
        assert_eq!(state.diagnostics()["admission_closed"], true);
        let root = root();
        let storage = CastSession::new_ear(&root, QUOTA).unwrap();
        let ready = Key::new("previous-success", "a");
        state.entries.insert(
            ready.clone(),
            entry(Outcome::Ready(bytes(&storage, b"1234"))),
        );
        drop(state.evict(&HashMap::new(), QUOTA, 4, QUOTA));
        state.enqueue(&HashSet::from([ready.clone()]));
        assert!(matches!(state.entries[&ready].outcome, Outcome::Suppressed));
        assert!(
            state
                .next(&HashMap::from([(ready, 0)]), Instant::now())
                .is_none()
        );
        drop(state);
        drop(storage);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn ready_files_use_maintenance_interval_until_work_needs_progress() {
        let root = root();
        let storage = CastSession::new_ear(&root, QUOTA).unwrap();
        let mut state = State::default();
        let ready = Key::new("ready", "flac");
        let other = Key::new("other", "flac");
        state.entries.insert(
            ready.clone(),
            entry(Outcome::Ready(bytes(&storage, b"1234"))),
        );
        assert_eq!(state.poll_interval(), Duration::from_secs(1));
        for outcome in [
            Outcome::Original,
            Outcome::Waiting,
            Outcome::Failed("decode"),
            Outcome::Suppressed,
        ] {
            state.entries.insert(other.clone(), entry(outcome));
            assert_eq!(state.poll_interval(), Duration::from_secs(1));
        }
        for outcome in [Outcome::Queued, Outcome::Running] {
            state.entries.insert(other.clone(), entry(outcome));
            assert_eq!(state.poll_interval(), Duration::from_millis(100));
        }
        state.entries.remove(&other);
        state.enqueue(&HashSet::from([ready]));
        assert_eq!(state.poll_interval(), Duration::from_secs(1));
        assert_eq!(state.diagnostics()["ready"], 1);
        drop(state);
        drop(storage);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn idle_worker_backs_off_and_enqueue_wakes_it() {
        let mut state = State::default();
        let key = Key::new("current", "flac");
        assert!(state.poll_interval() >= Duration::from_secs(1));
        state.entries.insert(key.clone(), entry(Outcome::Waiting));
        assert!(state.poll_interval() >= Duration::from_secs(1));
        let (send, receive) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            // unpark retains a token even if enqueue wins the race to park.
            thread::park_timeout(Duration::from_secs(5));
            send.send(()).unwrap();
        });
        state.worker_thread = Some(worker.thread().clone());
        state.enqueue(&HashSet::from([key.clone()]));
        receive
            .recv_timeout(Duration::from_secs(1))
            .expect("enqueue must wake the idle worker");
        worker.join().unwrap();
        assert_eq!(
            state
                .next(&HashMap::from([(key, 0)]), Instant::now())
                .unwrap()
                .artifact,
            "current"
        );
    }
    #[test]
    fn timeout_scales_with_duration_and_bounds_unknown_or_extreme_inputs() {
        assert_eq!(transcode_timeout(Some(1_000_000)), Duration::from_secs(32));
        assert_eq!(
            transcode_timeout(Some(300_000_000)),
            Duration::from_secs(630)
        );
        assert_eq!(
            transcode_timeout(Some(3_600_000_000)),
            Duration::from_secs(1800)
        );
        assert_eq!(transcode_timeout(Some(i64::MAX)), Duration::from_secs(1800));
        for duration in [None, Some(0), Some(-1)] {
            assert_eq!(transcode_timeout(duration), UNKNOWN_TIMEOUT);
        }
        let root = root();
        let (mut app, _, _) = fixture(&root);
        let key = Key::new(
            &app.current_program()
                .unwrap()
                .current_item
                .unwrap()
                .artifact_set_id,
            "flac",
        );
        let mut value = entry(Outcome::Running);
        value.timeout = transcode_timeout(Some(300_000_000));
        app.native()
            .ear_transcode
            .entries
            .insert(key.clone(), value);
        app.native().ear_transcode.touch();
        let now = Instant::now();
        assert_eq!(
            stop_reason(&mut app, &key, Duration::from_secs(629), now).unwrap(),
            None
        );
        assert_eq!(
            stop_reason(&mut app, &key, Duration::from_secs(630), now).unwrap(),
            Some("timeout")
        );
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn task_diagnostics_are_host_only_and_contain_no_source_paths() {
        let root = root();
        let (mut app, _, _) = fixture(&root);
        app.native().ear_transcode.register(
            Key::new("artifact", "flac"),
            "private source path".into(),
            (entry(Outcome::Waiting).facts, 100, true, UNKNOWN_TIMEOUT),
            false,
        );
        let host = app.native_snapshot(true).unwrap();
        let diagnostics = &host["ear_monitor"]["transcode"];
        assert_eq!(diagnostics["failed"], 1);
        assert_eq!(
            diagnostics["recent"][0]["stage"],
            "ear_transcode_unavailable"
        );
        assert_eq!(diagnostics["recent"][0]["source_rate"], 96000);
        assert!(!diagnostics.to_string().contains("private"));
        assert!(
            app.native_snapshot(false)
                .unwrap()
                .get("ear_monitor")
                .is_none()
        );
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unavailable_is_permanent_but_normal_aac_remains_original() {
        let key = Key::new("artifact", "flac");
        let facts = entry(Outcome::Waiting).facts;
        let mut state = State::default();
        state.register(
            key.clone(),
            "private source path".into(),
            (facts.clone(), 100, true, UNKNOWN_TIMEOUT),
            false,
        );
        state.register(
            key.clone(),
            "private source path".into(),
            (facts, 100, true, UNKNOWN_TIMEOUT),
            true,
        );
        state.enqueue(&HashSet::from([key.clone()]));
        assert!(matches!(
            state.entries[&key].outcome,
            Outcome::Failed("ear_transcode_unavailable")
        ));
        assert!(
            state
                .next(&HashMap::from([(key, 0)]), Instant::now())
                .is_none()
        );
        let aac = Key::new("artifact", "aac");
        state.register(
            aac.clone(),
            "private source path".into(),
            (
                policy::aac_facts(&[0x11, 0x90]).unwrap(),
                100,
                true,
                UNKNOWN_TIMEOUT,
            ),
            false,
        );
        assert!(matches!(state.entries[&aac].outcome, Outcome::Original));
        assert_eq!(state.diagnostics()["recent"].as_array().unwrap().len(), 1);
        assert!(!state.diagnostics().to_string().contains("private"));
    }
    #[test]
    fn running_work_yields_to_cast_current_idle_and_retirement() {
        let root = root();
        let (mut app, _, _) = fixture(&root);
        let inputs = app.current_program().unwrap();
        let current = Key::new(&inputs.current_item.unwrap().artifact_set_id, "flac");
        let next = Key::new(&inputs.next_item.unwrap().artifact_set_id, "flac");
        app.native().ear_transcode.touch();
        assert_eq!(
            stop_reason(&mut app, &current, Duration::ZERO, Instant::now()).unwrap(),
            None
        );
        app.native().cast.pipeline_running = true;
        assert_eq!(
            stop_reason(&mut app, &current, Duration::ZERO, Instant::now()).unwrap(),
            Some("yield")
        );
        app.native().cast.pipeline_running = false;
        app.native()
            .ear_transcode
            .entries
            .insert(current.clone(), entry(Outcome::Queued));
        assert_eq!(
            stop_reason(&mut app, &next, Duration::ZERO, Instant::now()).unwrap(),
            Some("yield")
        );
        assert_eq!(
            stop_reason(&mut app, &current, UNKNOWN_TIMEOUT, Instant::now()).unwrap(),
            Some("timeout")
        );
        assert_eq!(
            stop_reason(&mut app, &current, Duration::ZERO, Instant::now() + IDLE).unwrap(),
            Some("cancelled")
        );
        assert_eq!(
            stop_reason(
                &mut app,
                &Key::new("old", "flac"),
                Duration::ZERO,
                Instant::now()
            )
            .unwrap(),
            Some("cancelled")
        );
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn current_priority_window_idle_cancellation_and_failure_never_retry() {
        let a = Key::new("a", "track");
        let b = Key::new("b", "track");
        let window = HashMap::from([(a.clone(), 0), (b.clone(), 1)]);
        let mut state = State::default();
        state.entries.insert(b.clone(), entry(Outcome::Waiting));
        state.entries.insert(a.clone(), entry(Outcome::Waiting));
        state.enqueue(&HashSet::from([a.clone(), b.clone()]));
        assert_eq!(state.next(&window, Instant::now()), Some(a.clone()));
        state.finish(&a, Err("decode"), Duration::from_millis(41));
        state.enqueue(&HashSet::from([a.clone()]));
        assert_eq!(state.next(&window, Instant::now()), Some(b.clone()));
        let mut projected = json!({});
        state.project(&a, &mut projected);
        assert_eq!(projected["delivery"], "original_fallback");
        assert_eq!(projected["state"], "failed");
        assert!(state.audio(&a).unwrap().is_none());
        assert_eq!(state.next(&HashMap::new(), Instant::now()), None);
        assert!(matches!(state.entries[&b].outcome, Outcome::Waiting));
        state.enqueue(&HashSet::from([b.clone()]));
        assert_eq!(state.next(&window, Instant::now() + IDLE), None);
        assert!(matches!(state.entries[&b].outcome, Outcome::Waiting));
        state.finish(&b, Err("ear_transcode_unavailable"), Duration::ZERO);
        state.enqueue(&HashSet::from([b.clone()]));
        state.project(&b, &mut projected);
        assert_eq!(projected["reason"], "ear_transcode_unavailable");
        assert_eq!(state.next(&window, Instant::now()), None);
        let diagnostics = state.diagnostics().to_string();
        assert!(!diagnostics.contains("secret"));
        assert!(!diagnostics.contains("artifacts"));
        assert!(diagnostics.contains("elapsed_ms"));
    }
    #[test]
    fn lru_respects_window_and_readers_then_releases_retired_sources() {
        let root = root();
        let storage = CastSession::new_ear(&root, 16).unwrap();
        let mut state = State::default();
        let keys: Vec<_> = ["current", "next", "reader", "old"]
            .iter()
            .map(|id| Key::new(id, "a"))
            .collect();
        for (index, key) in keys.iter().enumerate() {
            let mut value = entry(Outcome::Ready(bytes(&storage, b"1234")));
            value.read_at -= Duration::from_secs(10 + index as u64);
            state.entries.insert(key.clone(), value);
        }
        let reader = state.audio(&keys[2]).unwrap().unwrap();
        let reader_path = reader.path().to_owned();
        let open_reader = std::fs::File::open(&reader_path).unwrap();
        let window = HashMap::from([(keys[0].clone(), 0), (keys[1].clone(), 1)]);
        let retired = state.evict(&window, storage.used_bytes(), 12, 16);
        assert_eq!(retired.len(), 1);
        assert!(matches!(state.entries[&keys[3]].outcome, Outcome::Waiting));
        drop(retired);
        assert_eq!(storage.used_bytes(), 12);
        assert!(
            state
                .evict(&window, storage.used_bytes(), 12, 16)
                .is_empty()
        );
        let retired = state.retire_sources(&HashSet::from(["current".into(), "next".into()]));
        drop(retired);
        assert_eq!(state.entries.len(), 2);
        assert!(!state.entries.contains_key(&keys[2]));
        assert!(!state.entries.contains_key(&keys[3]));
        assert!(reader_path.exists());
        assert_eq!(CastSession::recover_ear(&root).retained_live, 1);
        drop(open_reader);
        drop(reader);
        assert!(!reader_path.exists());
        assert_eq!(storage.used_bytes(), 8);
        drop(state);
        drop(storage);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn preparing_audio_is_409_original_is_range_and_retired_source_is_not_listed() {
        let _serial = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let root = root();
        let (mut fixture, _, remote) = fixture(&root);
        let item = fixture.current_program().unwrap().current_item.unwrap();
        let key = Key::new(&item.artifact_set_id, "flac");
        let source = item.audio_variants[1]["audio_url"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut waiting = entry(Outcome::Queued);
        waiting.route = source;
        fixture
            .native()
            .ear_transcode
            .entries
            .insert(key.clone(), waiting);
        let tracks = super::super::tracks(&fixture, "").unwrap();
        assert_eq!(tracks["items"][0]["tracks"][1]["state"], "preparing");
        assert!(
            tracks["items"][0]["tracks"][0]
                .get("original_url")
                .is_none()
        );
        let audio = tracks["items"][0]["tracks"][1]["url"]
            .as_str()
            .unwrap()
            .to_owned();
        let original = tracks["items"][0]["tracks"][1]["original_url"]
            .as_str()
            .unwrap()
            .to_owned();
        with_app(|app| {
            *app = fixture;
            Ok(())
        })
        .unwrap();
        let ctx = context(&root);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let error = route(
                ctx.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&audio, Method::GET, None),
            )
            .await
            .unwrap_err();
            assert_eq!(error.code, "ear_track_preparing");
            assert_eq!(error.extra["retry_after_ms"], 2000);
            let response = route(
                ctx.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&original, Method::GET, Some("bytes=2-4")),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), 206);
            assert_eq!(
                to_bytes(response.into_body(), 100).await.unwrap().as_ref(),
                b"234"
            );
            let response = route(
                ctx.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&original, Method::HEAD, None),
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
            let error = route(
                ctx.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&original.replace("/flac", "/aac"), Method::GET, None),
            )
            .await
            .unwrap_err();
            assert_eq!(error.code, "not_transcoded_track");
        });
        with_app(|app| {
            app.native()
                .ear_transcode
                .finish(&key, Err("decode"), Duration::ZERO);
            let track = super::super::tracks(app, "")?["items"][0]["tracks"][1].clone();
            assert_eq!(track["delivery"], "original_fallback");
            assert_eq!(track["original_url"], original);
            Ok(())
        })
        .unwrap();
        runtime.block_on(async {
            let response = route(
                ctx.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&audio, Method::GET, None),
            )
            .await
            .unwrap();
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            assert_eq!(
                to_bytes(response.into_body(), 100).await.unwrap().as_ref(),
                b"0123456789"
            );
        });
        with_app(|app| {
            app.native_execute(crate::app_state::AppStateRequest::RemoveItem {
                schema_version: 1,
                item_id: "first".into(),
                expected_queue_version: None,
                reset_av_delay: false,
                now: 10.0,
            })?;
            assert!(
                super::super::tracks(app, "")?["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|item| item["item_id"] != "first")
            );
            Ok(())
        })
        .unwrap();
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
        drop(ctx);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn derived_http_range_head_and_last_reader_release() {
        let root = root();
        let storage = CastSession::new_ear(&root, 100).unwrap();
        let file = bytes(&storage, b"0123456789");
        let path = file.path().to_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut headers = HeaderMap::new();
            headers.insert("range", "bytes=2-4".parse().unwrap());
            let response = serve(file.clone(), &headers, false).await.unwrap();
            assert_eq!(response.status(), 206);
            assert_eq!(response.headers()["content-range"], "bytes 2-4/10");
            let head = serve(file.clone(), &headers, true).await.unwrap();
            assert_eq!(head.headers()["content-length"], "3");
            assert!(to_bytes(head.into_body(), 100).await.unwrap().is_empty());
            headers.insert("range", "bytes=50-".parse().unwrap());
            assert_eq!(
                serve(file.clone(), &headers, false).await.unwrap().status(),
                416
            );
            drop(file);
            drop(storage);
            assert!(path.exists());
            assert_eq!(
                to_bytes(response.into_body(), 100).await.unwrap().as_ref(),
                b"234"
            );
            assert!(!path.exists());
        });
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "requires freshly built companion and fixture_audio.mjs outputs"]
    fn real_companion_cancel_keeps_host_http_alive() {
        use std::io::{Read, Write};
        let _serial = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let companion =
            std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").expect("fresh companion required");
        let inputs = PathBuf::from(
            std::env::var_os("BILIKARA_TEST_EAR_FIXTURES").expect("ear fixtures required"),
        );
        let probe = unsafe { LibavMetadataProbe::load(Path::new(&companion)) }.unwrap();
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
        let seed = serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1,"session_played_file":"session.json","updated_at":1})).unwrap();
        assert!(
            crate::execute_app_state(crate::AppStateRequest::Initialize {
                schema_version: 1,
                state: Box::new(seed)
            })
            .error()
            .is_none()
        );
        let root = root();
        let host = crate::native_host::NativeHost::start(&root, Arc::new(|_| None)).unwrap();
        let ctx = host.context.clone();
        let token = with_app(|app| Ok(app.native().host_token.clone())).unwrap();
        let assert_http = |path: &str| {
            let mut socket =
                std::net::TcpStream::connect(("127.0.0.1", host.local_port())).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            write!(socket, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: bilikara_native={token}\r\nConnection: close\r\n\r\n", host.local_port()).unwrap();
            let mut response = String::new();
            socket.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 200 "), "{path}: {response}");
        };
        assert_http("/api/health");
        let storage = CastSession::new_ear(&ctx.cache_root, QUOTA).unwrap();
        let directory = std::fs::read_dir(ctx.cache_root.join(".ear"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.is_dir())
            .unwrap();
        let written = std::cell::Cell::new(false);
        let input = inputs.join("flac-24-96.flac");
        let result = render_task(&ctx, &storage, &probe, &input, &|| {
            let partial = std::fs::read_dir(&directory).unwrap().any(|entry| {
                let path = entry.unwrap().path();
                path.extension().is_some_and(|ext| ext == "part")
                    && std::fs::metadata(path).unwrap().len() > 1024
            });
            written.set(written.get() || partial);
            partial
        });
        assert!(matches!(result, Err(ProbeError::Cancelled)));
        assert!(
            written.get(),
            "cancel after actual encoder writes, not before admission"
        );
        assert_eq!(storage.used_bytes(), 0);
        // Let the real Host graceful-shutdown watcher observe any poisoned stop.
        thread::sleep(Duration::from_millis(350));
        assert_http("/api/health");
        assert_http("/api/state");
        assert!(!ctx.stop.load(Ordering::Acquire));
        drop(render_task(&ctx, &storage, &probe, &input, &|| false).unwrap());
        assert_eq!(storage.used_bytes(), 0);
        ctx.stop.store(true, Ordering::Release);
        let polled = std::cell::Cell::new(false);
        assert!(matches!(
            render_task(&ctx, &storage, &probe, &input, &|| {
                polled.set(true);
                false
            }),
            Err(ProbeError::Cancelled)
        ));
        assert!(
            !polled.get(),
            "process shutdown cancels a task before its own poll"
        );
        drop(storage);
        drop(host);
        drop(ctx);
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "requires freshly built companion and fixture_audio.mjs outputs"]
    fn real_companion_transcode_read_and_evict() {
        let companion =
            std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").expect("fresh companion required");
        let _serial = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let root = root();
        let inputs = PathBuf::from(
            std::env::var_os("BILIKARA_TEST_EAR_FIXTURES").expect("generate ear fixtures first"),
        );
        let source = std::fs::read(inputs.join("flac-24-96.flac")).unwrap();
        let (fixture, _, remote) = fixture_with_audio(&root, &source);
        with_app(|app| {
            *app = fixture;
            Ok(())
        })
        .unwrap();
        let ctx = context(&root);
        prepare(
            &ctx,
            &remote,
            "127.0.0.1".parse().unwrap(),
            "item_id=first&want=flac",
            true,
        )
        .unwrap();
        let started = Instant::now();
        let (key, file) = loop {
            let result = with_app(|app| {
                let item = app.current_program()?.current_item.unwrap();
                let key = Key::new(&item.artifact_set_id, "flac");
                if let Some(Entry {
                    outcome: Outcome::Failed(reason),
                    ..
                }) = app.native().ear_transcode.entries.get(&key)
                {
                    panic!("conversion failed: {reason}");
                }
                Ok(app
                    .native()
                    .ear_transcode
                    .audio(&key)
                    .ok()
                    .flatten()
                    .map(|file| (key, file)))
            })
            .unwrap();
            if let Some(result) = result {
                break result;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "worker did not complete"
            );
            thread::sleep(Duration::from_millis(50));
        };
        let probe = unsafe { LibavMetadataProbe::load(Path::new(&companion)) }.unwrap();
        let metadata = probe
            .probe_metadata(file.path(), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(metadata.streams[0].codec_name.as_deref(), Some("aac"));
        assert_eq!(metadata.streams[0].sample_rate_hz, Some(48000));
        assert_eq!(metadata.streams[0].channel_count, Some(2));
        let path = file.path().to_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let url = format!("/api/ear-monitor/audio/first/{}/flac", key.artifact);
            for (address, cache) in [
                (url.clone(), "private, no-store"),
                (
                    format!("{url}?v={}", policy::PARAMETERS_VERSION),
                    "private, max-age=31536000, immutable",
                ),
            ] {
                let response = route(
                    ctx.clone(),
                    remote.clone(),
                    "127.0.0.1".parse().unwrap(),
                    request(&address, Method::HEAD, None),
                )
                .await
                .unwrap();
                assert_eq!(response.status(), 200);
                assert_eq!(response.headers()["cache-control"], cache);
            }
            let stale = route(
                ctx.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&format!("{url}?v=0"), Method::GET, None),
            )
            .await
            .unwrap_err();
            assert_eq!(stale.code, "stale_parameters");
            let url = format!("{url}?v={}", policy::PARAMETERS_VERSION);
            let response = route(
                ctx.clone(),
                remote.clone(),
                "127.0.0.1".parse().unwrap(),
                request(&url, Method::GET, None),
            )
            .await
            .unwrap();
            assert_eq!(response.headers()["content-type"], "audio/mp4");
            assert_eq!(
                response.headers()["cache-control"],
                "private, max-age=31536000, immutable"
            );
            let size = file.summary.bytes;
            drop(file);
            let retired = with_app(|app| {
                let retired =
                    app.native()
                        .ear_transcode
                        .evict(&HashMap::new(), QUOTA, QUOTA, QUOTA);
                assert!(matches!(
                    app.native().ear_transcode.entries[&key].outcome,
                    Outcome::Ready(_)
                ));
                Ok(retired)
            })
            .unwrap();
            drop(retired);
            assert_eq!(
                to_bytes(response.into_body(), QUOTA as usize)
                    .await
                    .unwrap()
                    .len() as u64,
                size
            );
        });
        let retired = with_app(|app| {
            let projected = super::super::tracks(app, "")?;
            assert_eq!(projected["items"][0]["tracks"][1]["delivery"], "transcoded");
            assert!(projected["items"][0]["tracks"][1]["original_url"].is_string());
            Ok(app
                .native()
                .ear_transcode
                .evict(&HashMap::new(), QUOTA, QUOTA, QUOTA))
        })
        .unwrap();
        assert!(!retired.is_empty());
        drop(retired);
        assert!(!path.exists());
        with_app(|app| {
            assert!(matches!(
                app.native().ear_transcode.entries[&key].outcome,
                Outcome::Waiting
            ));
            Ok(())
        })
        .unwrap();
        ctx.stop.store(true, Ordering::Release);
        for worker in ctx.workers.lock().unwrap().drain(..) {
            worker.join().unwrap();
        }
        crate::execute_app_state(crate::AppStateRequest::Shutdown { schema_version: 1 });
        drop(ctx);
        std::fs::remove_dir_all(root).unwrap();
    }
}
