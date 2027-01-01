// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use crate::app_state::{
    CacheAttemptReservation, authorize_cache_publication_for_runtime,
    begin_cache_attempt_for_runtime,
};
use crate::bilibili_service::{BilibiliDashRequest, BilibiliStream, fetch_dash_playurl};
use crate::http_downloader::{
    DownloadCandidate, DownloadError, DownloadErrorKind, DownloadRequest, HttpHeader, TrackFacts,
    download_cache, download_to_path,
};
use crate::media_backend::{
    ExpectedMediaKind, MediaNormalizeRequest, MediaProbe, cached_audio_requires_refresh,
};
use bilikara_rust::media_source::MediaSource;
use bilikara_rust::{
    AudioStreamDescriptor, AudioStreamSelection, AudioStreamSelectionRequest, CurrentDownload,
    QualityPolicyRequest, VideoCodec, VideoStreamDescriptor, VideoStreamSelection,
    VideoStreamSelectionRequest, decide_quality_policy, place_current_download,
    select_audio_stream, select_video_stream,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) mod aria2;
pub(crate) mod bbdown;
mod child;
pub(crate) mod durl;
#[cfg(feature = "native-host")]
pub(crate) mod local;

pub(crate) mod orchestration;

/// Captured at Host admission. The wire/FFI always defaults to Native and cannot
/// supply a program path or select a desktop executor.
#[derive(Clone, Debug, Default)]
pub(crate) enum Executor {
    #[default]
    Native,
    #[cfg(feature = "native-host")]
    LocalSplit(crate::native_host::local_video::input::Revision),
    Downkyi {
        executable: aria2::Executable,
        force_avc: bool,
    },
    Bbdown {
        executable: bbdown::Executable,
        force_avc: bool,
    },
}

impl Executor {
    fn local(&self) -> bool {
        #[cfg(feature = "native-host")]
        if let Self::LocalSplit(_) = self {
            return true;
        }
        false
    }

    fn source(&self) -> &'static str {
        match self {
            Self::Native => "native",
            #[cfg(feature = "native-host")]
            Self::LocalSplit(_) => "local_split",
            Self::Bbdown { .. } => "bbdown",
            Self::Downkyi { .. } => "downkyi",
        }
    }
    fn attempts(&self) -> u32 {
        match self {
            Self::Native | Self::Downkyi { .. } => TRACK_ATTEMPTS,
            Self::Bbdown { .. } => 1,
            #[cfg(feature = "native-host")]
            Self::LocalSplit(_) => 1,
        }
    }
}

const MAX_CACHE_JOBS: usize = 256;
const MAX_JOB_PAGES: usize = 32;
const MAX_EVENTS: usize = 4096;
const MAX_DRAIN_EVENTS: usize = 512;
const MAX_PARALLEL_TRACK_DOWNLOADS: usize = 4;
const TRACK_ATTEMPTS: u32 = 10;
const TRACK_RETRY_DELAY: Duration = Duration::from_secs(3);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(30);
// Cancellation reason recorded for window preemption (see preempt_locked).
const CANCEL_PREEMPTED: &str = "preempted for a waiting item";
// This follows the yielding song into Remote state and diagnostic archives.
pub(crate) const WAITING_FOR_PRIORITY: &str = "等待优先缓存";
static ATTEMPT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CachePageSpec {
    pub page: u32,
    pub cid: u64,
    #[serde(default)]
    pub duration_seconds: Option<f64>,
    #[serde(default)]
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExistingAudioVariant {
    pub id: String,
    pub label: String,
    pub page: u32,
    pub relative_path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheJobSpec {
    #[serde(skip)]
    pub(crate) supplement_page: Option<u32>,
    #[serde(default)]
    pub media_source: bilikara_rust::media_source::MediaSource,
    #[serde(skip)]
    youtube_streams:
        Arc<std::sync::OnceLock<Result<crate::youtube::Streams, crate::youtube::Error>>>,
    /// Set for a song that still has to be asked about before its download; the
    /// tracks share one answer.
    #[serde(skip)]
    pub(crate) unasked: Option<Arc<Mutex<bool>>>,
    #[serde(skip)]
    pub(crate) executor: Executor,
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    pub item_id: String,
    #[serde(default)]
    pub display_title: String,
    pub item_incarnation_id: String,
    pub bvid: String,
    #[serde(default)]
    pub aid: u64,
    pub video_page: u32,
    #[serde(skip)]
    pub(crate) video_only_page: Option<CachePageSpec>,
    pub pages: Vec<CachePageSpec>,
    pub cache_root: PathBuf,
    pub log_file: PathBuf,
    #[serde(default)]
    pub cookie: String,
    #[serde(default = "default_user_agent")]
    pub user_agent: String,
    #[serde(default = "default_referer")]
    pub referer: String,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub video_quality: String,
    #[serde(default)]
    pub avc_quality_cap: String,
    #[serde(default)]
    pub audio_hires: bool,
    #[serde(default)]
    pub selected_audio_variant_id: String,
    #[serde(default)]
    pub reported_ready: bool,
    #[serde(default)]
    pub existing_video_relative_path: String,
    #[serde(default)]
    pub existing_audio_variants: Vec<ExistingAudioVariant>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheJobPriority {
    #[default]
    Normal,
    Front,
    Urgent,
    Supplement,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum CacheRuntimeCommand {
    Start {},
    Sync {
        cache_root: PathBuf,
        #[serde(default)]
        current_ids: Vec<String>,
        #[serde(default)]
        current_item_incarnations: HashMap<String, String>,
        #[serde(default)]
        retained_ids: Vec<String>,
        #[serde(default)]
        jobs: Vec<CacheJobSpec>,
        #[serde(default)]
        ordered_ids: Vec<String>,
        /// The song that plays now; without files it is fetched at once.
        #[serde(default)]
        current_item_id: String,
    },
    Submit {
        job: CacheJobSpec,
        #[serde(default)]
        priority: CacheJobPriority,
    },
    Retry {
        job: CacheJobSpec,
        #[serde(default)]
        urgent: bool,
    },
    Cancel {
        item_id: String,
        #[serde(default)]
        reason: String,
    },
    Clear {
        cache_root: PathBuf,
    },
    Metrics {
        cache_root: PathBuf,
    },
    Snapshot {},
    DrainEvents {
        #[serde(default = "default_event_limit")]
        max_events: usize,
    },
    ProcessEvents {
        #[serde(default = "default_event_limit")]
        max_events: usize,
        max_cache_items: usize,
    },
    Shutdown {},
}

#[derive(Clone, Debug, Serialize)]
pub struct CacheRuntimeError {
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_code: Option<i64>,
}

impl CacheRuntimeError {
    fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_owned(),
            message: message.into(),
            status_code: None,
            api_code: None,
        }
    }
}

impl std::fmt::Display for CacheRuntimeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CacheRuntimeError {}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RuntimeEvent {
    pub(crate) sequence: u64,
    pub(crate) generation: u64,
    pub(crate) cache_attempt_token: u64,
    pub(crate) item_id: String,
    pub(crate) kind: String,
    pub(crate) payload: Value,
}

#[derive(Clone)]
struct QueuedJob {
    generation: u64,
    cache_attempt_token: u64,
    reservation: CacheAttemptReservation,
    spec: CacheJobSpec,
}

struct ActiveJob {
    generation: u64,
    cache_attempt_token: u64,
    reservation: CacheAttemptReservation,
    cancel: Arc<AtomicBool>,
    urgent: bool,
}

#[derive(Clone)]
struct CompletedJob {
    generation: u64,
    cache_attempt_token: u64,
    reservation: CacheAttemptReservation,
    result: CacheReadyResult,
}

#[derive(Default)]
struct RuntimeState {
    stopping: bool,
    next_generation: u64,
    next_event_sequence: u64,
    jobs: HashMap<String, QueuedJob>,
    normal_queue: VecDeque<String>,
    urgent_queue: VecDeque<String>,
    supplement_queue: VecDeque<String>,
    #[cfg(feature = "native-host")]
    local: local::Queue,
    queued_priorities: HashMap<String, CacheJobPriority>,
    active: HashMap<String, ActiveJob>,
    primary_active_item_id: Option<String>,
    urgent_active_item_id: Option<String>,
    // While this song has the second lane, the ordinary worker starts nothing new.
    current_item_id: String,
    manual_front: Option<(String, u64)>,
    cancel_reasons: HashMap<(String, u64), String>,
    completed: HashMap<String, CompletedJob>,
    terminal_events: HashMap<String, RuntimeEvent>,
    events: VecDeque<RuntimeEvent>,
}

struct SharedRuntime {
    pacing: Mutex<Option<Arc<crate::download_pacing::Gate>>>,
    state: Mutex<RuntimeState>,
    wake: Condvar,
    preparation_cancel: Mutex<(String, Arc<AtomicBool>)>,
}

struct CacheRuntime {
    shared: Arc<SharedRuntime>,
    workers: Mutex<Vec<JoinHandle<()>>>,
    reserve_cache_attempt: CacheAttemptReserver,
    reserve_eviction: CacheAttemptReserver,
    application: Mutex<crate::cache_application::CacheApplication>,
    orchestration: Mutex<orchestration::Orchestration>,
}

type CacheAttemptReserver = Arc<
    dyn Fn(&str, &str) -> Result<CacheAttemptReservation, CacheRuntimeError>
        + Send
        + Sync
        + 'static,
>;

#[derive(Clone, Debug, Serialize)]
struct CacheAttemptIdentity {
    generation: u64,
    cache_attempt_token: u64,
    item_incarnation_id: String,
    artifact_set_id: String,
    artifact_relative_directory: String,
    refresh: bool,
}

#[derive(Clone, Copy)]
enum WorkerKind {
    Primary,
    Urgent,
    Supplement,
    #[cfg(feature = "native-host")]
    Local,
}

#[derive(Clone)]
struct TrackSpec {
    audio_extraction_page: Option<u32>,
    key: String,
    label: String,
    order: usize,
    page: CachePageSpec,
    kind: ExpectedMediaKind,
}

struct TrackResult {
    spec: TrackSpec,
    temporary_path: PathBuf,
    final_name: String,
    probe: TrackValidation,
}

enum TrackValidation {
    Normalized(MediaProbe),
    Inspected(crate::media_routing::Metadata),
}

impl TrackValidation {
    fn file_bytes(&self) -> u64 {
        match self {
            Self::Normalized(probe) => probe.file_bytes,
            Self::Inspected(metadata) => metadata.size,
        }
    }

    #[cfg(test)]
    fn codec(&self) -> Option<&str> {
        match self {
            Self::Normalized(probe) => Some(&probe.codec),
            Self::Inspected(metadata) => metadata.streams.first()?.codec.as_deref(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct ReadyAudioVariant {
    id: String,
    label: String,
    page: u32,
    audio_url: String,
}

#[derive(Clone, Debug, Serialize)]
struct CacheReadyResult {
    video_relative_path: String,
    video_media_url: String,
    audio_variants: Vec<ReadyAudioVariant>,
    selected_audio_variant_id: String,
    item_incarnation_id: String,
    artifact_set_id: String,
    artifact_relative_directory: String,
}

/// Test-only replacement for the network transfer of jobs under one cache
/// root, so Host-loop tests can run real workers without Bilibili. Compiled
/// only for tests: no feature flag, no environment variable, absent from
/// product builds. Process-wide, so every user holds `SERIAL` and the guard
/// returned by `install` removes the hook again.
#[cfg(all(test, feature = "native-host"))]
pub(crate) mod download_hook {
    use super::*;

    pub(crate) enum Outcome {
        /// Publish one video and one audio track for page 1.
        Ready,
        Media(Vec<u8>, Vec<u8>),
        Failed(&'static str),
        Cancelled,
    }

    pub(crate) struct Download<'a> {
        pub(crate) item_id: &'a str,
        pub(crate) generation: u64,
        pub(crate) token: u64,
        pub(crate) progress: &'a dyn Fn(u64),
        pub(crate) artifact_set_id: &'a str,
        pub(crate) cancel: &'a AtomicBool,
    }

    type Hook = Arc<dyn Fn(&Download<'_>) -> Outcome + Send + Sync>;
    static HOOK: Mutex<Option<(PathBuf, Hook)>> = Mutex::new(None);
    /// Serializes every test that installs the hook.
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) struct Installed;

    impl Drop for Installed {
        fn drop(&mut self) {
            *HOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        }
    }

    pub(crate) fn install(
        cache_root: PathBuf,
        hook: impl Fn(&Download<'_>) -> Outcome + Send + Sync + 'static,
    ) -> Installed {
        *HOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((cache_root, Arc::new(hook)));
        Installed
    }

    pub(crate) fn installed() -> bool {
        HOOK.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    /// Sees every attempt that reaches a worker, including one already
    /// cancelled before it started, so a scenario can count all of them.
    pub(super) fn run(
        shared: &SharedRuntime,
        job: &QueuedJob,
        cancel: &AtomicBool,
    ) -> Option<JobOutcome> {
        let hook = {
            let installed = HOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let (root, hook) = installed.as_ref()?;
            if root != &job.spec.cache_root {
                return None;
            }
            Arc::clone(hook)
        };
        let download = Download {
            item_id: &job.spec.item_id,
            generation: job.generation,
            token: job.cache_attempt_token,
            progress: &|bytes| {
                let tracks = track_specs(&job.spec).unwrap();
                emit_track_progress(
                    shared,
                    job,
                    &tracks[0],
                    "downloading",
                    1,
                    (bytes, 100_000_000),
                );
            },
            artifact_set_id: &job.reservation.artifact_set_id,
            cancel,
        };
        Some(match hook(&download) {
            Outcome::Cancelled => JobOutcome::Cancelled,
            Outcome::Failed(message) => {
                JobOutcome::Failed(CacheRuntimeError::new("selection", message))
            }
            outcome @ (Outcome::Ready | Outcome::Media(_, _)) => {
                let (picture, sound) = match outcome {
                    Outcome::Media(video, audio) => (video, audio),
                    _ => (b"hook video".to_vec(), b"hook audio".to_vec()),
                };
                let directory = &job.reservation.artifact_relative_directory;
                let video = format!("{directory}/video-p1.mp4");
                let audio = format!("{directory}/audio-p1.m4a");
                let _ = fs::create_dir_all(job.spec.cache_root.join(directory));
                fs::write(job.spec.cache_root.join(&video), picture).unwrap();
                fs::write(job.spec.cache_root.join(&audio), sound).unwrap();
                JobOutcome::Ready(CacheReadyResult {
                    video_media_url: format!("/media/{video}"),
                    video_relative_path: video,
                    audio_variants: vec![ReadyAudioVariant {
                        id: "p1_track_1".to_owned(),
                        label: "P1".to_owned(),
                        page: 1,
                        audio_url: format!("/media/{audio}"),
                    }],
                    selected_audio_variant_id: "p1_track_1".to_owned(),
                    item_incarnation_id: job.reservation.item_incarnation_id.clone(),
                    artifact_set_id: job.reservation.artifact_set_id.clone(),
                    artifact_relative_directory: directory.clone(),
                })
            }
        })
    }
}

enum JobOutcome {
    Ready(CacheReadyResult),
    Cancelled,
    Failed(CacheRuntimeError),
}

static CACHE_RUNTIME: OnceLock<Mutex<Option<Arc<CacheRuntime>>>> = OnceLock::new();

fn schema_version() -> u32 {
    1
}

fn default_user_agent() -> String {
    "Mozilla/5.0 bilikara Rust Runtime".to_owned()
}

fn default_referer() -> String {
    "https://www.bilibili.com/".to_owned()
}

fn default_timeout_ms() -> u64 {
    15_000
}

fn default_event_limit() -> usize {
    128
}

fn runtime_slot() -> &'static Mutex<Option<Arc<CacheRuntime>>> {
    CACHE_RUNTIME.get_or_init(|| Mutex::new(None))
}

#[cfg(feature = "native-host")]
pub(crate) fn attach_pacing(
    gate: Arc<crate::download_pacing::Gate>,
) -> Result<(), CacheRuntimeError> {
    *active_runtime()?
        .shared
        .pacing
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(gate);
    Ok(())
}

impl SharedRuntime {
    fn transfer(&self, job: &QueuedJob) -> Option<Arc<crate::download_pacing::Track>> {
        let gate = self
            .pacing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()?;
        Some(gate.track(job.cache_attempt_token))
    }
    fn external_slot(
        &self,
        job: &QueuedJob,
        cancel: &AtomicBool,
    ) -> Result<Option<crate::download_pacing::Slot>, CacheRuntimeError> {
        self.transfer(job)
            .map(|track| {
                track.request(true, || {
                    if cancel.load(Ordering::Acquire) {
                        Err(std::io::ErrorKind::Interrupted.into())
                    } else {
                        Ok(())
                    }
                })
            })
            .transpose()
            .map_err(|_| CacheRuntimeError::new("cancelled", "cache cancelled"))
    }
}

fn active_runtime() -> Result<Arc<CacheRuntime>, CacheRuntimeError> {
    let mut slot = runtime_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = slot.as_ref() {
        return Ok(Arc::clone(runtime));
    }
    let runtime = Arc::new(CacheRuntime::new()?);
    *slot = Some(Arc::clone(&runtime));
    Ok(runtime)
}

// A legacy caller may supply a network-looking spec for a live local queue
// item. Check the authoritative incarnation before any reuse, logging or I/O.
// Evictions still use ordinary cache attempt reservations for all providers.
fn local_target(app: &crate::AppState, job: &CacheJobSpec) -> bool {
    job.media_source.is_local() || app.is_local_cache_item(&job.item_id, &job.item_incarnation_id)
}

fn check_network_target(job: &CacheJobSpec) -> Result<(), CacheRuntimeError> {
    if crate::app_state::with_cache_application(|app| local_target(app, job))
        .map_err(|e| CacheRuntimeError::new(&e.kind, e.message))?
    {
        return Err(local_unavailable());
    }
    Ok(())
}

pub fn execute_cache_runtime(command: CacheRuntimeCommand) -> Result<Value, CacheRuntimeError> {
    match command {
        CacheRuntimeCommand::Start {} => Ok(active_runtime()?.snapshot()),
        CacheRuntimeCommand::Sync {
            cache_root,
            current_ids,
            current_item_incarnations,
            retained_ids,
            mut jobs,
            ordered_ids,
            current_item_id,
        } => {
            let current: HashSet<String> = current_ids
                .into_iter()
                .filter(|value| valid_item_id(value))
                .collect();
            if current.len() != current_item_incarnations.len()
                || current
                    .iter()
                    .any(|item_id| !current_item_incarnations.contains_key(item_id))
            {
                return Err(CacheRuntimeError::new(
                    "invalid_request",
                    "current cache item identities are inconsistent",
                ));
            }
            crate::app_state::with_cache_application(|app| {
                jobs.retain(|job| {
                    if job.executor.local() {
                        job.media_source.is_local()
                            && app.is_local_cache_item(&job.item_id, &job.item_incarnation_id)
                    } else {
                        !local_target(app, job)
                    }
                })
            })
            .map_err(|e| CacheRuntimeError::new(&e.kind, e.message))?;
            active_runtime()?.sync(
                &cache_root,
                current_item_incarnations,
                retained_ids,
                jobs,
                ordered_ids,
                &current_item_id,
            )
        }
        CacheRuntimeCommand::Submit { job, priority } => {
            check_network_target(&job)?;
            validate_job(&job)?;
            let attempt = active_runtime()?.submit(job, priority, false)?;
            Ok(json!({
                "generation": attempt.generation,
                "cache_attempt_token": attempt.cache_attempt_token,
                "item_incarnation_id": attempt.item_incarnation_id,
                "artifact_set_id": attempt.artifact_set_id,
                "artifact_relative_directory": attempt.artifact_relative_directory,
                "refresh": attempt.refresh,
            }))
        }
        CacheRuntimeCommand::Retry { job, urgent } => {
            check_network_target(&job)?;
            validate_job(&job)?;
            let supplement = job.supplement_page.is_some();
            let attempt = active_runtime()?.submit(
                job,
                if supplement {
                    CacheJobPriority::Supplement
                } else if urgent {
                    CacheJobPriority::Urgent
                } else {
                    CacheJobPriority::Front
                },
                true,
            )?;
            Ok(json!({
                "generation": attempt.generation,
                "cache_attempt_token": attempt.cache_attempt_token,
                "item_incarnation_id": attempt.item_incarnation_id,
                "artifact_set_id": attempt.artifact_set_id,
                "artifact_relative_directory": attempt.artifact_relative_directory,
                "refresh": attempt.refresh,
            }))
        }
        CacheRuntimeCommand::Cancel { item_id, reason } => {
            let cancelled = active_runtime()?.cancel_item(
                item_id.trim(),
                if reason.trim().is_empty() {
                    "cache cancelled"
                } else {
                    reason.trim()
                },
            );
            Ok(json!({"cancelled": cancelled}))
        }
        CacheRuntimeCommand::Clear { cache_root } => {
            validate_cache_root(&cache_root)?;
            let runtime = active_runtime()?;
            let reservations = runtime.cancel_all("cache cleared");
            if !runtime.wait_until_idle(SHUTDOWN_WAIT) {
                return Err(CacheRuntimeError::new(
                    "busy",
                    "Rust cache workers did not stop before the clear deadline",
                ));
            }
            settle_drained_artifacts(&reservations);
            clear_directory(&cache_root)?;
            Ok(runtime.snapshot())
        }
        CacheRuntimeCommand::Metrics { cache_root } => {
            validate_cache_root(&cache_root)?;
            Ok(cache_metrics(&cache_root))
        }
        CacheRuntimeCommand::Snapshot {} => Ok(active_runtime()?.snapshot()),
        CacheRuntimeCommand::DrainEvents { max_events } => {
            let runtime = active_runtime()?;
            let application = runtime
                .application
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if application.owner.is_some() {
                return Err(CacheRuntimeError::new(
                    "event_owner",
                    "Runtime events belong to the application service",
                ));
            }
            Ok(runtime.drain_events(max_events))
        }
        CacheRuntimeCommand::ProcessEvents {
            max_events,
            max_cache_items,
        } => process_cache_events(
            crate::cache_application::HostContract::Default { max_cache_items },
            max_events,
        )
        .and_then(|batch| {
            serde_json::to_value(batch)
                .map_err(|error| CacheRuntimeError::new("internal", error.to_string()))
        }),
        CacheRuntimeCommand::Shutdown {} => {
            let runtime = runtime_slot()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(runtime) = runtime {
                runtime.shutdown();
            }
            Ok(json!({"stopped": true}))
        }
    }
}

/// One serialized drain/application owner per Runtime. Neither Host receives raw
/// events. Runtime state is released before taking AppState; no worker joins here.
#[derive(Serialize)]
pub(crate) struct ProcessedCacheEvents {
    pub(crate) effects: crate::cache_application::ApplicationEffects,
    snapshot: Value,
}

pub(crate) fn process_cache_events(
    contract: crate::cache_application::HostContract,
    max_events: usize,
) -> Result<ProcessedCacheEvents, CacheRuntimeError> {
    let runtime = active_runtime()?;
    runtime.process_events(contract, max_events)
}

impl CacheRuntime {
    fn new() -> Result<Self, CacheRuntimeError> {
        let mut runtime =
            Self::new_with_attempt_reserver(Arc::new(|item_id, item_incarnation_id| {
                begin_cache_attempt_for_runtime(item_id, item_incarnation_id)
                    .map_err(|error| CacheRuntimeError::new(&error.kind, error.message))
            }))?;
        runtime.reserve_eviction = Arc::new(|id, incarnation| {
            crate::app_state::begin_runtime_attempt(id, incarnation, true)
                .map_err(|error| CacheRuntimeError::new(&error.kind, error.message))
        });
        Ok(runtime)
    }

    fn new_with_attempt_reserver(
        reserve_cache_attempt: CacheAttemptReserver,
    ) -> Result<Self, CacheRuntimeError> {
        Self::with_worker_factory(reserve_cache_attempt, |name, kind, state| {
            thread::Builder::new()
                .name(format!("bilikara-cache-{name}"))
                .spawn(move || worker_loop(state, kind))
        })
    }

    fn with_worker_factory(
        reserve_cache_attempt: CacheAttemptReserver,
        mut spawn: impl FnMut(&str, WorkerKind, Arc<SharedRuntime>) -> std::io::Result<JoinHandle<()>>,
    ) -> Result<Self, CacheRuntimeError> {
        let shared = Arc::new(SharedRuntime {
            pacing: Mutex::default(),
            state: Mutex::new(RuntimeState::default()),
            wake: Condvar::new(),
            preparation_cancel: Mutex::new(Default::default()),
        });
        let mut workers = Vec::new();
        for (name, kind) in [
            ("primary", WorkerKind::Primary),
            ("urgent", WorkerKind::Urgent),
            ("supplement", WorkerKind::Supplement),
            #[cfg(feature = "native-host")]
            ("local", WorkerKind::Local),
        ] {
            match spawn(name, kind, Arc::clone(&shared)) {
                Ok(handle) => workers.push(handle),
                Err(error) => {
                    lock_state(&shared).stopping = true;
                    shared.wake.notify_all();
                    for handle in workers {
                        let _ = handle.join();
                    }
                    return Err(CacheRuntimeError::new("thread", error.to_string()));
                }
            }
        }
        Ok(Self {
            shared,
            workers: Mutex::new(workers),
            reserve_eviction: reserve_cache_attempt.clone(),
            reserve_cache_attempt,
            application: Mutex::new(Default::default()),
            orchestration: Mutex::new(Default::default()),
        })
    }

    #[cfg(test)]
    fn new_without_workers(reserve_cache_attempt: CacheAttemptReserver) -> Self {
        Self {
            shared: Arc::new(SharedRuntime {
                pacing: Mutex::default(),
                state: Mutex::new(RuntimeState::default()),
                wake: Condvar::new(),
                preparation_cancel: Mutex::new(Default::default()),
            }),
            workers: Mutex::new(Vec::new()),
            reserve_eviction: reserve_cache_attempt.clone(),
            reserve_cache_attempt,
            application: Mutex::new(Default::default()),
            orchestration: Mutex::new(Default::default()),
        }
    }

    fn submit(
        &self,
        job: CacheJobSpec,
        priority: CacheJobPriority,
        replace: bool,
    ) -> Result<CacheAttemptIdentity, CacheRuntimeError> {
        validate_job(&job)?;
        let supplement_page = job.supplement_page;
        let mut state = lock_state(&self.shared);
        if let Some(page) = supplement_page
            && let Some(existing) = state.jobs.get(&job.item_id)
        {
            if existing.reservation.item_incarnation_id != job.item_incarnation_id {
                return Err(CacheRuntimeError::new(
                    "item_incarnation_mismatch",
                    "The live item changed",
                ));
            }
            if existing.spec.supplement_page.is_none() {
                return Err(CacheRuntimeError::new(
                    "audio_supplement_busy",
                    "This item is already being refreshed",
                ));
            }
            if existing.spec.supplement_page != Some(page) {
                return Err(CacheRuntimeError::new(
                    "audio_supplement_busy",
                    "Another audio supplement is running",
                ));
            }
            return Ok(CacheAttemptIdentity {
                generation: existing.generation,
                cache_attempt_token: existing.cache_attempt_token,
                item_incarnation_id: existing.reservation.item_incarnation_id.clone(),
                artifact_set_id: existing.reservation.artifact_set_id.clone(),
                artifact_relative_directory: existing
                    .reservation
                    .artifact_relative_directory
                    .clone(),
                refresh: true,
            });
        }
        if let Some(page) = supplement_page
            && let Some(done) = state.completed.get(&job.item_id)
            && done.reservation.item_incarnation_id == job.item_incarnation_id
            && done.result.audio_variants.iter().any(|v| v.page == page)
            && completed_artifacts_ready(&job.cache_root, &done.result)
        {
            return Ok(CacheAttemptIdentity {
                generation: done.generation,
                cache_attempt_token: done.cache_attempt_token,
                item_incarnation_id: done.reservation.item_incarnation_id.clone(),
                artifact_set_id: done.reservation.artifact_set_id.clone(),
                artifact_relative_directory: done.reservation.artifact_relative_directory.clone(),
                refresh: done.reservation.refresh,
            });
        }
        let result = Self::submit_locked(&mut state, job, priority, replace, |id, incarnation| {
            let reservation = self.reserve_attempt(id, incarnation)?;
            if let Some(page) = supplement_page {
                let marked = crate::app_state::with_cache_application(|app| {
                    app.mark_audio_supplement(id, reservation.cache_attempt_token, page)
                })
                .map_err(|e| CacheRuntimeError::new(&e.kind, e.message))?;
                if let Err(error) = marked {
                    let _ = crate::app_state::with_cache_application(|app| {
                        app.settle_artifact_reservation(&reservation)
                    });
                    return Err(CacheRuntimeError::new(&error.kind, error.message));
                }
            }
            Ok(reservation)
        });
        self.shared.wake.notify_all();
        result
    }

    fn submit_locked(
        state: &mut RuntimeState,
        job: CacheJobSpec,
        priority: CacheJobPriority,
        replace: bool,
        mut reserve: impl FnMut(&str, &str) -> Result<CacheAttemptReservation, CacheRuntimeError>,
    ) -> Result<CacheAttemptIdentity, CacheRuntimeError> {
        let item_id = job.item_id.clone();
        if state.stopping {
            return Err(CacheRuntimeError::new(
                "stopped",
                "Rust cache runtime is stopping",
            ));
        }
        if state.jobs.len() >= MAX_CACHE_JOBS && !state.jobs.contains_key(&item_id) {
            return Err(CacheRuntimeError::new(
                "queue_full",
                "Rust cache queue is full",
            ));
        }
        if !replace {
            if let Some(existing) = state.jobs.get(&item_id)
                && existing.reservation.item_incarnation_id == job.item_incarnation_id
            {
                return Ok(CacheAttemptIdentity {
                    generation: existing.generation,
                    cache_attempt_token: existing.cache_attempt_token,
                    item_incarnation_id: existing.reservation.item_incarnation_id.clone(),
                    artifact_set_id: existing.reservation.artifact_set_id.clone(),
                    artifact_relative_directory: existing
                        .reservation
                        .artifact_relative_directory
                        .clone(),
                    refresh: existing.reservation.refresh,
                });
            }
            if !state.jobs.contains_key(&item_id) {
                if let Some(active) = state.active.get(&item_id)
                    && active.reservation.item_incarnation_id == job.item_incarnation_id
                {
                    return Ok(CacheAttemptIdentity {
                        generation: active.generation,
                        cache_attempt_token: active.cache_attempt_token,
                        item_incarnation_id: active.reservation.item_incarnation_id.clone(),
                        artifact_set_id: active.reservation.artifact_set_id.clone(),
                        artifact_relative_directory: active
                            .reservation
                            .artifact_relative_directory
                            .clone(),
                        refresh: active.reservation.refresh,
                    });
                }
                if let Some(completed) = state.completed.get(&item_id)
                    && completed.reservation.item_incarnation_id == job.item_incarnation_id
                    && completed_artifacts_ready(&job.cache_root, &completed.result)
                {
                    return Ok(CacheAttemptIdentity {
                        generation: completed.generation,
                        cache_attempt_token: completed.cache_attempt_token,
                        item_incarnation_id: completed.reservation.item_incarnation_id.clone(),
                        artifact_set_id: completed.reservation.artifact_set_id.clone(),
                        artifact_relative_directory: completed
                            .reservation
                            .artifact_relative_directory
                            .clone(),
                        refresh: completed.reservation.refresh,
                    });
                }
            }
        }
        let next_generation = state
            .next_generation
            .checked_add(1)
            .filter(|generation| *generation > 0)
            .ok_or_else(|| {
                CacheRuntimeError::new("generation_exhausted", "cache generation is exhausted")
            })?;
        let replace_existing =
            replace || state.active.contains_key(&item_id) || state.jobs.contains_key(&item_id);
        let reservation = reserve(&job.item_id, &job.item_incarnation_id)?;
        let cache_attempt_token = reservation.cache_attempt_token;
        state.completed.remove(&item_id);
        if replace_existing {
            if let Some(active) = state.active.get(&item_id) {
                active.cancel.store(true, Ordering::Release);
                let generation = active.generation;
                state.cancel_reasons.insert(
                    (item_id.clone(), generation),
                    if replace {
                        "retry requested"
                    } else {
                        "item incarnation replaced"
                    }
                    .to_owned(),
                );
            }
            remove_queued_locked(state, &item_id);
        }
        state.terminal_events.remove(&item_id);
        state.next_generation = next_generation;
        let generation = next_generation;
        state.jobs.insert(
            item_id.clone(),
            QueuedJob {
                generation,
                cache_attempt_token,
                reservation: reservation.clone(),
                spec: job,
            },
        );
        queue_locked(state, &item_id, priority);
        push_event_locked(
            state,
            generation,
            cache_attempt_token,
            &item_id,
            "queued",
            json!({"priority": priority_name(priority)}),
        );
        Ok(CacheAttemptIdentity {
            generation,
            cache_attempt_token,
            item_incarnation_id: reservation.item_incarnation_id,
            artifact_set_id: reservation.artifact_set_id,
            artifact_relative_directory: reservation.artifact_relative_directory,
            refresh: reservation.refresh,
        })
    }

    fn reserve_attempt(
        &self,
        item_id: &str,
        expected_item_incarnation_id: &str,
    ) -> Result<CacheAttemptReservation, CacheRuntimeError> {
        Self::reserve_using(
            &self.reserve_cache_attempt,
            item_id,
            expected_item_incarnation_id,
        )
    }

    fn reserve_using(
        reserve: &CacheAttemptReserver,
        item_id: &str,
        expected_item_incarnation_id: &str,
    ) -> Result<CacheAttemptReservation, CacheRuntimeError> {
        let reservation = reserve(item_id, expected_item_incarnation_id)?;
        if reservation.cache_attempt_token == 0
            || reservation.item_id != item_id
            || reservation.item_incarnation_id != expected_item_incarnation_id
            || reservation.item_incarnation_id.is_empty()
            || reservation.artifact_set_id.is_empty()
            || reservation.artifact_relative_directory.is_empty()
        {
            return Err(CacheRuntimeError::new(
                "invalid_cache_attempt_reservation",
                "AppState returned an invalid cache attempt reservation",
            ));
        }
        Ok(reservation)
    }

    fn sync(
        &self,
        cache_root: &Path,
        current_item_incarnations: HashMap<String, String>,
        retained_ids: Vec<String>,
        jobs: Vec<CacheJobSpec>,
        ordered_ids: Vec<String>,
        current_item_id: &str,
    ) -> Result<Value, CacheRuntimeError> {
        validate_cache_root(cache_root)?;
        if jobs.len() > MAX_CACHE_JOBS {
            return Err(CacheRuntimeError::new(
                "invalid_request",
                "too many cache jobs",
            ));
        }
        for job in &jobs {
            validate_job(job)?;
            if job.cache_root != cache_root {
                return Err(CacheRuntimeError::new(
                    "invalid_request",
                    "cache job root does not match sync root",
                ));
            }
        }
        let current: HashSet<String> = current_item_incarnations.keys().cloned().collect();
        if current.iter().any(|item_id| {
            current_item_incarnations
                .get(item_id)
                .is_none_or(|item_incarnation_id| item_incarnation_id.is_empty())
        }) {
            return Err(CacheRuntimeError::new(
                "invalid_request",
                "current cache item incarnation is missing",
            ));
        }
        let retained: HashSet<String> = retained_ids
            .into_iter()
            .filter(|value| current.contains(value))
            .collect();
        {
            let mut state = lock_state(&self.shared);
            let desired = jobs.iter().map(|job| job.item_id.clone());
            // Ready refreshes deliberately have no new spec. Their original
            // attempt remains desired only while that incarnation is in N.
            #[cfg(feature = "native-host")]
            let desired = desired.chain(
                state
                    .jobs
                    .values()
                    .filter(|job| {
                        job.spec.executor.local()
                            && state.local.includes(job)
                            && current_item_incarnations.get(&job.spec.item_id)
                                == Some(&job.reservation.item_incarnation_id)
                    })
                    .map(|job| job.spec.item_id.clone()),
            );
            let desired: HashSet<_> = desired.collect();
            state.current_item_id = current_item_id.trim().to_owned();
            let mut eviction_tokens = HashMap::new();
            for item_id in current.difference(&retained) {
                if !state.active.contains_key(item_id) && !state.jobs.contains_key(item_id) {
                    let expected_item_incarnation_id =
                        current_item_incarnations.get(item_id).ok_or_else(|| {
                            CacheRuntimeError::new(
                                "invalid_request",
                                "current cache item incarnation is missing",
                            )
                        })?;
                    eviction_tokens.insert(
                        item_id.clone(),
                        Self::reserve_using(
                            &self.reserve_eviction,
                            item_id,
                            expected_item_incarnation_id,
                        )?,
                    );
                }
            }
            state
                .terminal_events
                .retain(|item_id, _| current.contains(item_id));
            state.completed.retain(|item_id, completed| {
                current.contains(item_id)
                    && current_item_incarnations.get(item_id)
                        == Some(&completed.reservation.item_incarnation_id)
                    && completed_artifacts_ready(cache_root, &completed.result)
            });
            let queued_ids: Vec<String> = state.jobs.keys().cloned().collect();
            for item_id in queued_ids {
                if desired.contains(&item_id)
                    || state.active.contains_key(&item_id)
                    || (current.contains(&item_id) && !retained.contains(&item_id))
                {
                    continue;
                }
                if let Some(job) = state.jobs.remove(&item_id) {
                    remove_queued_locked(&mut state, &item_id);
                    push_event_locked(
                        &mut state,
                        job.generation,
                        job.cache_attempt_token,
                        &item_id,
                        "cancelled",
                        json!({"reason": "outside cache window"}),
                    );
                }
            }
            let active_ids: Vec<(String, u64)> = state
                .active
                .iter()
                .filter(|(item_id, _)| !desired.contains(*item_id))
                .map(|(item_id, active)| (item_id.clone(), active.generation))
                .collect();
            for (item_id, generation) in active_ids {
                if let Some(active) = state.active.get(&item_id) {
                    active.cancel.store(true, Ordering::Release);
                }
                state
                    .cancel_reasons
                    .insert((item_id, generation), "outside cache window".to_owned());
            }
            for item_id in current.difference(&retained) {
                state.completed.remove(item_id);
                if state.active.contains_key(item_id) {
                    continue;
                }
                if let Some(job) = state.jobs.remove(item_id) {
                    remove_queued_locked(&mut state, item_id);
                    push_event_locked(
                        &mut state,
                        job.generation,
                        job.cache_attempt_token,
                        item_id,
                        "evicted",
                        json!({"reason": "outside cache window"}),
                    );
                } else {
                    push_event_locked(
                        &mut state,
                        0,
                        eviction_tokens
                            .get(item_id)
                            .ok_or_else(|| {
                                CacheRuntimeError::new(
                                    "cache_attempt_not_reserved",
                                    "eviction cache attempt was not reserved",
                                )
                            })?
                            .cache_attempt_token,
                        item_id,
                        "evicted",
                        json!({"reason": "outside cache window"}),
                    );
                }
            }
        }

        let mut generations = serde_json::Map::new();
        let mut cache_attempt_tokens = serde_json::Map::new();
        for job in jobs {
            if existing_artifacts_ready(&job) {
                continue;
            }
            if self.completed_artifacts_ready(&job, cache_root) {
                continue;
            }
            let mut state = lock_state(&self.shared);
            // A worker can fail after the Host reads its pending/downloading
            // projection, but before this admission. Keep that failure terminal
            // until explicit Retry or a different item incarnation. Check and
            // submit under the same lock; a second unlocked snapshot still races.
            if !state.jobs.contains_key(&job.item_id)
                && !state.active.contains_key(&job.item_id)
                && terminally_failed_locked(&state, &job.item_id, &job.item_incarnation_id)
            {
                continue;
            }
            let attempt = Self::submit_locked(
                &mut state,
                job.clone(),
                CacheJobPriority::Normal,
                false,
                |id, incarnation| self.reserve_attempt(id, incarnation),
            )?;
            drop(state);
            self.shared.wake.notify_all();
            generations.insert(job.item_id.clone(), json!(attempt.generation));
            cache_attempt_tokens.insert(job.item_id, json!(attempt.cache_attempt_token));
        }
        self.start_current(&ordered_ids, &mut generations, &mut cache_attempt_tokens)?;
        self.reorder(&ordered_ids);
        Ok(json!({
            "generations": generations,
            "cache_attempt_tokens": cache_attempt_tokens,
            "snapshot": self.snapshot(),
        }))
    }

    // Runs after this sync's admissions. Only a job that still waits in line
    // moves: a failed, finished or running song changes nothing, so each change
    // of the current song makes at most one download give way.
    fn start_current(
        &self,
        order: &[String],
        generations: &mut serde_json::Map<String, Value>,
        cache_attempt_tokens: &mut serde_json::Map<String, Value>,
    ) -> Result<(), CacheRuntimeError> {
        let mut state = lock_state(&self.shared);
        let state = &mut *state;
        let current = state.current_item_id.clone();
        // Former current songs that have not started go back in line.
        for id in state.urgent_queue.clone() {
            if id != current {
                queue_locked(state, &id, CacheJobPriority::Normal);
            }
        }
        if !state.normal_queue.contains(&current) {
            return Ok(());
        }
        let running = |id: &Option<String>| {
            id.clone().filter(|id| {
                state
                    .active
                    .get(id)
                    .is_some_and(|active| !active.cancel.load(Ordering::Acquire))
            })
        };
        let ordinary = running(&state.primary_active_item_id);
        let second = running(&state.urgent_active_item_id);
        let place = place_current_download(order, ordinary.as_deref(), second.as_deref());
        let yields = match place {
            CurrentDownload::InsteadOfOrdinary => ordinary,
            CurrentDownload::InsteadOfSecond => second,
            CurrentDownload::InOrder | CurrentDownload::Beside => None,
        };
        if let Some(previous) = yields.and_then(|id| state.jobs.get(&id).cloned()) {
            let id = previous.spec.item_id.clone();
            let attempt = Self::submit_locked(
                state,
                previous.spec,
                CacheJobPriority::Normal,
                true,
                |id, incarnation| self.reserve_attempt(id, incarnation),
            )?;
            state.cancel_reasons.insert(
                (id.clone(), previous.generation),
                CANCEL_PREEMPTED.to_owned(),
            );
            Self::queued_message_locked(state, &id, attempt.generation, WAITING_FOR_PRIORITY);
            generations.insert(id.clone(), json!(attempt.generation));
            cache_attempt_tokens.insert(id, json!(attempt.cache_attempt_token));
        }
        if matches!(
            place,
            CurrentDownload::Beside | CurrentDownload::InsteadOfSecond
        ) {
            queue_locked(state, &current, CacheJobPriority::Urgent);
        }
        Ok(())
    }

    fn reorder(&self, ordered_ids: &[String]) {
        Self::reorder_locked(&mut lock_state(&self.shared), ordered_ids);
        self.shared.wake.notify_all();
    }

    fn queued_message_locked(state: &mut RuntimeState, item: &str, generation: u64, message: &str) {
        if let Some(event) = state.events.iter_mut().rev().find(|event| {
            event.item_id == item && event.generation == generation && event.kind == "queued"
        }) {
            event.payload["message"] = json!(message);
        }
    }

    fn reorder_locked(state: &mut RuntimeState, ordered_ids: &[String]) {
        #[cfg(feature = "native-host")]
        state.local.order(ordered_ids);
        let queued: HashSet<String> = state.normal_queue.drain(..).collect();
        if let Some((id, generation)) = &state.manual_front
            && queued.contains(id)
            && state
                .jobs
                .get(id)
                .is_some_and(|job| job.generation == *generation)
        {
            state.normal_queue.push_back(id.clone());
        }
        for item_id in ordered_ids {
            if queued.contains(item_id)
                && !state.normal_queue.contains(item_id)
                && state
                    .queued_priorities
                    .get(item_id)
                    .is_some_and(|priority| !matches!(priority, CacheJobPriority::Urgent))
            {
                state.normal_queue.push_back(item_id.clone());
            }
        }
        for item_id in queued {
            if !state.normal_queue.contains(&item_id) {
                state.normal_queue.push_back(item_id);
            }
        }
    }

    fn cancel_item(&self, item_id: &str, reason: &str) -> bool {
        if !valid_item_id(item_id) {
            return false;
        }
        let result = Self::cancel_item_locked(&mut lock_state(&self.shared), item_id, reason);
        self.shared.wake.notify_all();
        result
    }

    fn cancel_item_locked(state: &mut RuntimeState, item_id: &str, reason: &str) -> bool {
        if state
            .manual_front
            .as_ref()
            .is_some_and(|(id, _)| id == item_id)
        {
            state.manual_front = None;
        }
        state.completed.remove(item_id);
        let mut cancelled = false;
        #[cfg(feature = "native-host")]
        if state.local.forget(item_id) {
            cancelled = true;
        }
        if let Some(active) = state.active.get(item_id) {
            active.cancel.store(true, Ordering::Release);
            let generation = active.generation;
            state
                .cancel_reasons
                .insert((item_id.to_owned(), generation), reason.to_owned());
            cancelled = true;
        }
        if let Some(job) = state.jobs.remove(item_id) {
            remove_queued_locked(state, item_id);
            if state
                .active
                .get(item_id)
                .is_none_or(|a| a.generation != job.generation)
            {
                push_event_locked(
                    state,
                    job.generation,
                    job.cache_attempt_token,
                    item_id,
                    "cancelled",
                    json!({"reason": reason}),
                );
            }
            cancelled = true;
        }
        cancelled
    }

    fn cancel_all(&self, reason: &str) -> Vec<CacheAttemptReservation> {
        let mut state = lock_state(&self.shared);
        let reservations = resource_reservations(&state);
        let active: Vec<(String, u64)> = state
            .active
            .iter()
            .map(|(item_id, active)| {
                active.cancel.store(true, Ordering::Release);
                (item_id.clone(), active.generation)
            })
            .collect();
        for key in active {
            state.cancel_reasons.insert(key, reason.to_owned());
        }
        let queued: Vec<QueuedJob> = state.jobs.values().cloned().collect();
        state.jobs.clear();
        state.normal_queue.clear();
        state.urgent_queue.clear();
        state.supplement_queue.clear();
        #[cfg(feature = "native-host")]
        state.local.clear();
        state.queued_priorities.clear();
        state.manual_front = None;
        state.completed.clear();
        state.terminal_events.clear();
        for job in queued {
            if state
                .active
                .get(&job.spec.item_id)
                .is_none_or(|a| a.generation != job.generation)
            {
                push_event_locked(
                    &mut state,
                    job.generation,
                    job.cache_attempt_token,
                    &job.spec.item_id,
                    "cancelled",
                    json!({"reason": reason}),
                );
            }
        }
        self.shared.wake.notify_all();
        reservations
    }

    fn wait_until_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock_state(&self.shared);
        while !state.active.is_empty() && Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let (next, _) = self
                .shared
                .wake
                .wait_timeout(state, remaining.min(Duration::from_millis(250)))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
        }
        state.active.is_empty()
    }

    fn snapshot(&self) -> Value {
        let state = lock_state(&self.shared);
        snapshot_locked(&state)
    }

    fn completed_artifacts_ready(&self, job: &CacheJobSpec, cache_root: &Path) -> bool {
        let mut state = lock_state(&self.shared);
        let ready = state.completed.get(&job.item_id).is_some_and(|completed| {
            completed.reservation.item_incarnation_id == job.item_incarnation_id
                && completed_artifacts_ready(cache_root, &completed.result)
        });
        if !ready {
            state.completed.remove(&job.item_id);
        }
        ready
    }

    fn drain_events(&self, max_events: usize) -> Value {
        let limit = max_events.clamp(1, MAX_DRAIN_EVENTS);
        let mut state = lock_state(&self.shared);
        let events: Vec<RuntimeEvent> = (0..limit)
            .filter_map(|_| state.events.pop_front())
            .collect();
        json!({"events": events, "snapshot": snapshot_locked(&state)})
    }

    fn process_events(
        &self,
        contract: crate::cache_application::HostContract,
        max_events: usize,
    ) -> Result<ProcessedCacheEvents, CacheRuntimeError> {
        self.process_events_with(contract, max_events, |application, events, now| {
            crate::app_state::with_cache_application(|app| {
                application.apply(app, events, contract, now)
            })
            .map_err(|error| CacheRuntimeError::new(&error.kind, error.message))
        })
    }

    fn process_events_with(
        &self,
        contract: crate::cache_application::HostContract,
        max_events: usize,
        apply: impl FnOnce(
            &mut crate::cache_application::CacheApplication,
            Vec<RuntimeEvent>,
            f64,
        )
            -> Result<crate::cache_application::ApplicationEffects, CacheRuntimeError>,
    ) -> Result<ProcessedCacheEvents, CacheRuntimeError> {
        let mut application = self.application.lock().unwrap_or_else(|p| p.into_inner());
        if application.owner.is_some_and(|owner| {
            std::mem::discriminant(&owner) != std::mem::discriminant(&contract)
        }) {
            return Err(CacheRuntimeError::new(
                "event_owner",
                "CacheRuntime already has a Host event owner",
            ));
        }
        application.owner = Some(contract);
        let (events, snapshot, ids, sequences) = {
            let mut state = lock_state(&self.shared);
            let limit = state
                .events
                .len()
                .min(max_events.clamp(1, MAX_DRAIN_EVENTS));
            let mut events: Vec<_> = state.events.drain(..limit).collect();
            let mut recovery: Vec<_> = state.terminal_events.values().cloned().collect();
            recovery.sort_by_key(|event| event.sequence);
            events.extend(recovery);
            let ids = state
                .jobs
                .keys()
                .chain(state.active.keys())
                .chain(state.completed.keys())
                .chain(state.terminal_events.keys())
                .chain(state.events.iter().map(|e| &e.item_id))
                .cloned()
                .collect();
            let mut snapshot = snapshot_locked(&state);
            snapshot.as_object_mut().unwrap().remove("terminal_events");
            let sequences = state
                .events
                .iter()
                .chain(state.terminal_events.values())
                .map(|event| event.sequence)
                .collect();
            (events, snapshot, ids, sequences)
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let effects = apply(&mut application, events, now)?;
        if !effects.rejected_groups.is_empty() {
            let mut state = lock_state(&self.shared);
            for (id, token) in &effects.rejected_groups {
                if state
                    .completed
                    .get(id)
                    .is_some_and(|done| done.cache_attempt_token == *token)
                {
                    state.completed.remove(id);
                }
            }
        }
        application.retain(&ids, &sequences);
        Ok(ProcessedCacheEvents { effects, snapshot })
    }

    fn shutdown(&self) {
        self.shared
            .preparation_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .1
            .store(true, Ordering::Release);
        let reservations = {
            let mut state = lock_state(&self.shared);
            let reservations = resource_reservations(&state);
            state.stopping = true;
            let active: Vec<(String, u64)> = state
                .active
                .iter()
                .map(|(item_id, active)| {
                    active.cancel.store(true, Ordering::Release);
                    (item_id.clone(), active.generation)
                })
                .collect();
            for key in active {
                state.cancel_reasons.insert(key, "cache stopped".to_owned());
            }
            state.normal_queue.clear();
            state.urgent_queue.clear();
            state.supplement_queue.clear();
            #[cfg(feature = "native-host")]
            state.local.clear();
            state.queued_priorities.clear();
            state.jobs.clear();
            state.completed.clear();
            self.shared.wake.notify_all();
            reservations
        };
        let handles = std::mem::take(
            &mut *self
                .workers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for handle in handles {
            let _ = handle.join();
        }
        settle_drained_artifacts(&reservations);
    }
}

fn resource_reservations(state: &RuntimeState) -> Vec<CacheAttemptReservation> {
    state
        .jobs
        .values()
        .map(|job| &job.reservation)
        .chain(state.active.values().map(|job| &job.reservation))
        .chain(state.completed.values().map(|job| &job.reservation))
        .cloned()
        .collect()
}

fn settle_drained_artifacts(reservations: &[CacheAttemptReservation]) {
    // No cache-worker mutex is held while entering AppState. Only reservations
    // captured before cancellation and settled after the drain can be released.
    let _ = crate::app_state::with_cache_application(|app| {
        for reservation in reservations {
            app.settle_artifact_reservation(reservation);
        }
    });
}

fn lock_state(shared: &SharedRuntime) -> std::sync::MutexGuard<'_, RuntimeState> {
    shared
        .state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn worker_loop(shared: Arc<SharedRuntime>, kind: WorkerKind) {
    loop {
        let (job, cancel) = {
            let mut state = lock_state(&shared);
            loop {
                if state.stopping {
                    return;
                }
                let item_id = match kind {
                    WorkerKind::Primary if current_has_its_own_lane(&state) => None,
                    WorkerKind::Primary => state.normal_queue.pop_front(),
                    WorkerKind::Urgent => state.urgent_queue.pop_front(),
                    WorkerKind::Supplement => state.supplement_queue.pop_front(),
                    #[cfg(feature = "native-host")]
                    WorkerKind::Local => local::Queue::next(&mut state),
                };
                let Some(item_id) = item_id else {
                    state = shared
                        .wake
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    continue;
                };
                if state.active.contains_key(&item_id) {
                    match kind {
                        WorkerKind::Primary => state.normal_queue.push_back(item_id),
                        WorkerKind::Urgent => state.urgent_queue.push_back(item_id),
                        WorkerKind::Supplement => state.supplement_queue.push_back(item_id),
                        #[cfg(feature = "native-host")]
                        WorkerKind::Local => state.local.pending.push_back(item_id),
                    }
                    let (next, _) = shared
                        .wake
                        .wait_timeout(state, Duration::from_millis(100))
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state = next;
                    continue;
                }
                let Some(job) = state.jobs.get(&item_id).cloned() else {
                    state.queued_priorities.remove(&item_id);
                    continue;
                };
                state.queued_priorities.remove(&item_id);
                let cancel = Arc::new(AtomicBool::new(false));
                state.active.insert(
                    item_id.clone(),
                    ActiveJob {
                        generation: job.generation,
                        cache_attempt_token: job.cache_attempt_token,
                        reservation: job.reservation.clone(),
                        cancel: Arc::clone(&cancel),
                        urgent: matches!(kind, WorkerKind::Urgent | WorkerKind::Supplement),
                    },
                );
                match kind {
                    WorkerKind::Primary => state.primary_active_item_id = Some(item_id.clone()),
                    WorkerKind::Urgent => state.urgent_active_item_id = Some(item_id.clone()),
                    WorkerKind::Supplement => {}
                    #[cfg(feature = "native-host")]
                    WorkerKind::Local => break (job, cancel),
                }
                let initial_tracks = initial_track_payloads(&job.spec).unwrap_or_default();
                push_event_locked(
                    &mut state,
                    job.generation,
                    job.cache_attempt_token,
                    &item_id,
                    "started",
                    json!({"tracks": initial_tracks,"source":job.spec.executor.source()}),
                );
                break (job, cancel);
            }
        };

        let outcome = run_job(&shared, &job, &cancel);
        let mut state = lock_state(&shared);
        settle_job_locked(&mut state, &job, outcome);
        shared.wake.notify_all();
    }
}

// The current song gets the whole line as soon as what already ran is done.
fn current_has_its_own_lane(state: &RuntimeState) -> bool {
    let id = &state.current_item_id;
    !id.is_empty()
        && (state.urgent_queue.contains(id) || state.urgent_active_item_id.as_ref() == Some(id))
}

// Cancellation reasons written to the per-item log come from this fixed set;
// any other text (for example a caller-supplied Cancel reason) is logged as the
// generic value, so the log never carries free text, URLs or item titles.
fn logged_cancel_reason(reason: Option<&str>) -> &'static str {
    match reason {
        Some(CANCEL_PREEMPTED) => CANCEL_PREEMPTED,
        Some("retry requested") => "retry requested",
        Some("item incarnation replaced") => "item incarnation replaced",
        Some("outside cache window") => "outside cache window",
        Some("cache stopped") => "cache stopped",
        Some("cache cleared") => "cache cleared",
        _ => "cache cancelled",
    }
}

// The last attempt for this item incarnation failed: that failure stays
// terminal until an explicit Retry or a different incarnation.
fn terminally_failed_locked(
    state: &RuntimeState,
    item_id: &str,
    item_incarnation_id: &str,
) -> bool {
    state.terminal_events.get(item_id).is_some_and(|event| {
        event.kind == "failed" && event.payload["item_incarnation_id"] == item_incarnation_id
    })
}

fn settle_job_locked(state: &mut RuntimeState, job: &QueuedJob, outcome: JobOutcome) {
    let outcome = if job.spec.executor.local()
        && (state.stopping
            || state
                .jobs
                .get(&job.spec.item_id)
                .is_none_or(|j| j.generation != job.generation)
            || state
                .active
                .get(&job.spec.item_id)
                .is_some_and(|a| a.cancel.load(Ordering::Acquire)))
    {
        JobOutcome::Cancelled
    } else {
        outcome
    };
    if state
        .manual_front
        .as_ref()
        .is_some_and(|(id, generation)| id == &job.spec.item_id && *generation == job.generation)
    {
        state.manual_front = None;
    }
    if state
        .active
        .get(&job.spec.item_id)
        .is_some_and(|active| active.generation == job.generation)
    {
        state.active.remove(&job.spec.item_id);
    }
    if state.primary_active_item_id.as_deref() == Some(job.spec.item_id.as_str())
        && !state.active.contains_key(&job.spec.item_id)
    {
        state.primary_active_item_id = None;
    }
    if state.urgent_active_item_id.as_deref() == Some(job.spec.item_id.as_str())
        && !state.active.contains_key(&job.spec.item_id)
    {
        state.urgent_active_item_id = None;
    }
    let current_generation = state
        .jobs
        .get(&job.spec.item_id)
        .map(|value| value.generation);
    if current_generation == Some(job.generation) {
        state.jobs.remove(&job.spec.item_id);
    }
    let cancellation_reason = state
        .cancel_reasons
        .remove(&(job.spec.item_id.clone(), job.generation))
        .unwrap_or_else(|| "cache cancelled".to_owned());
    match outcome {
        JobOutcome::Ready(result) => {
            if current_generation.is_none() || current_generation == Some(job.generation) {
                state.completed.insert(
                    job.spec.item_id.clone(),
                    CompletedJob {
                        generation: job.generation,
                        cache_attempt_token: job.cache_attempt_token,
                        reservation: job.reservation.clone(),
                        result: result.clone(),
                    },
                );
            }
            push_event_locked(
                state,
                job.generation,
                job.cache_attempt_token,
                &job.spec.item_id,
                "ready",
                serde_json::to_value(result).unwrap_or_else(|_| json!({})),
            )
        }
        JobOutcome::Cancelled => push_event_locked(
            state,
            job.generation,
            job.cache_attempt_token,
            &job.spec.item_id,
            "cancelled",
            json!({"reason": cancellation_reason}),
        ),
        JobOutcome::Failed(error) => {
            let mut payload = serde_json::to_value(&error).unwrap_or_else(|_| {
                json!({"kind": "invalid_response", "message": "cache error serialization failed"})
            });
            payload["item_incarnation_id"] = json!(job.reservation.item_incarnation_id);
            push_event_locked(
                state,
                job.generation,
                job.cache_attempt_token,
                &job.spec.item_id,
                "failed",
                payload,
            );
        }
    }
}

fn run_job(shared: &Arc<SharedRuntime>, job: &QueuedJob, cancel: &Arc<AtomicBool>) -> JobOutcome {
    #[cfg(feature = "native-host")]
    if job.spec.executor.local() {
        return local::run(shared, job, cancel);
    }
    if job.spec.media_source.is_local() {
        return JobOutcome::Failed(local_unavailable());
    }
    #[cfg(all(test, feature = "native-host"))]
    if let Some(outcome) = download_hook::run(shared, job, cancel) {
        return outcome;
    }
    if cancel.load(Ordering::Acquire) {
        return JobOutcome::Cancelled;
    }
    let staging_dir = job
        .spec
        .cache_root
        .join(".staging")
        .join(&job.reservation.item_incarnation_id)
        .join(&job.reservation.artifact_set_id);
    if let Some(parent) = staging_dir.parent()
        && let Err(error) = create_directory_within_cache_root(&job.spec.cache_root, parent)
    {
        return JobOutcome::Failed(error);
    }
    if let Err(error) = fs::create_dir(&staging_dir) {
        return JobOutcome::Failed(CacheRuntimeError::new("io", error.to_string()));
    }
    if let Err(error) = canonical_directory_within_cache_root(&job.spec.cache_root, &staging_dir) {
        return JobOutcome::Failed(error);
    }
    append_log(
        &job.spec.log_file,
        &format!(
            "start cache: {} (generation {})",
            log_title(&job.spec),
            job.generation
        ),
    );
    let track_specs = match track_specs(&job.spec) {
        Ok(tracks) => tracks,
        Err(error) => return JobOutcome::Failed(error),
    };
    let mut results = Vec::new();
    let mut failures = Vec::new();
    for batch in track_specs.chunks(MAX_PARALLEL_TRACK_DOWNLOADS) {
        let mut handles = Vec::with_capacity(batch.len());
        for track in batch.iter().cloned() {
            let shared = Arc::clone(shared);
            let job = job.clone();
            let track_cancel = Arc::clone(cancel);
            match thread::Builder::new()
                .name(format!("bilikara-cache-track-{}", track.key))
                .spawn(move || {
                    let result = run_track(&shared, &job, &track, &track_cancel);
                    if result.is_err() {
                        track_cancel.store(true, Ordering::Release);
                    }
                    result
                }) {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    failures.push(CacheRuntimeError::new("thread", error.to_string()));
                    cancel.store(true, Ordering::Release);
                }
            }
        }
        for handle in handles {
            match handle.join() {
                Ok(Ok(result)) => results.push(result),
                Ok(Err(error)) => {
                    if error.kind != "cancelled" {
                        failures.push(error);
                    }
                    cancel.store(true, Ordering::Release);
                }
                Err(_) => {
                    failures.push(CacheRuntimeError::new(
                        "worker_panic",
                        "Rust cache track worker panicked",
                    ));
                    cancel.store(true, Ordering::Release);
                }
            }
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
    }
    if !failures.is_empty() {
        let _ = fs::remove_dir_all(&staging_dir);
        let error = failures.remove(0);
        append_log(
            &job.spec.log_file,
            &format!("cache failed: {}", error.message),
        );
        return JobOutcome::Failed(error);
    }
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_dir_all(&staging_dir);
        let reason = logged_cancel_reason(
            lock_state(shared)
                .cancel_reasons
                .get(&(job.spec.item_id.clone(), job.generation))
                .map(String::as_str),
        );
        append_log(
            &job.spec.log_file,
            &format!("cache cancelled (generation {}): {reason}", job.generation),
        );
        return JobOutcome::Cancelled;
    }
    match publish_tracks_for_attempt(&job.spec, &job.reservation, results) {
        Ok(result) => {
            append_log(&job.spec.log_file, "cache ready");
            JobOutcome::Ready(result)
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&staging_dir);
            append_log(
                &job.spec.log_file,
                &format!("publish failed: {}", error.message),
            );
            JobOutcome::Failed(error)
        }
    }
}

fn reuse_track(
    shared: &Arc<SharedRuntime>,
    job: &QueuedJob,
    track: &TrackSpec,
    relative: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<TrackResult, CacheRuntimeError> {
    if cancel.load(Ordering::Acquire) {
        return Err(CacheRuntimeError::new("cancelled", "cache cancelled"));
    }
    let source = safe_relative_cache_path(&job.spec.cache_root, relative)
        .ok_or_else(|| CacheRuntimeError::new("invalid_cache_path", "Invalid reuse path"))?;
    let canonical_root = job
        .spec
        .cache_root
        .canonicalize()
        .map_err(|_| CacheRuntimeError::new("invalid_cache_path", "Invalid cache root"))?;
    if !fs::symlink_metadata(&source).is_ok_and(|m| m.file_type().is_file())
        || !source
            .canonicalize()
            .is_ok_and(|p| p.starts_with(&canonical_root))
    {
        return Err(CacheRuntimeError::new(
            "invalid_cache_path",
            "Invalid reuse source",
        ));
    }
    let final_name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| CacheRuntimeError::new("invalid_cache_path", "Invalid reuse filename"))?
        .to_owned();
    let directory = job
        .spec
        .cache_root
        .join(".staging")
        .join(&job.reservation.item_incarnation_id)
        .join(&job.reservation.artifact_set_id)
        .join(format!("reuse-{}", track.key));
    fs::create_dir(&directory).map_err(|e| CacheRuntimeError::new("storage", e.to_string()))?;
    let destination = directory.join(&final_name);
    if fs::hard_link(&source, &destination).is_err() {
        fs::copy(&source, &destination)
            .map_err(|e| CacheRuntimeError::new("storage", e.to_string()))?;
    }
    let request = crate::media_backend::MediaPathRequest {
        schema_version: 1,
        source: destination.clone(),
        expected_kind: track.kind,
    };
    let container = {
        let mut bytes = [0u8; 8];
        match File::open(&destination).and_then(|mut f| f.read_exact(&mut bytes)) {
            Ok(_) if &bytes[..4] == b"fLaC" => "flac",
            Ok(_) if &bytes[4..8] == b"ftyp" => "mp4",
            _ => "unknown",
        }
    };
    let probe = match crate::media_backend::probe_cached_media(&request, cancel) {
        Ok(p) => TrackValidation::Normalized(p),
        Err(error) => {
            append_log(
                &job.spec.log_file,
                &format!(
                    "cache_validation: {}",
                    json!({
                "stage":"reused_track_portable_probe","container":container,"codec":if container == "flac" {"flac"} else {"unknown"},
                "expected_kind":track.kind,"category":error.kind.as_str()})
                ),
            );
            if cancel.load(Ordering::Acquire) {
                return Err(CacheRuntimeError::new(
                    "cancelled",
                    "cache validation cancelled",
                ));
            }
            if !error.kind.allows_backend_fallback() {
                return Err(CacheRuntimeError::new(
                    error.kind.as_str(),
                    format!(
                        "Cached track validation failed at portable_probe ({container}, {}): {}",
                        error.kind.as_str(),
                        error.message
                    ),
                ));
            }
            let inspected = bbdown::validate_reused_track(&job.spec, track, &destination, cancel)
                .map_err(|fallback| {
                    if fallback.kind == "unavailable" {
                        CacheRuntimeError::new(error.kind.as_str(), format!(
                            "Cached track requires an unavailable codec validator (portable_probe: {container}, {})",
                            error.kind.as_str()))
                    } else { fallback }
                })?;
            TrackValidation::Inspected(inspected)
        }
    };
    let codec = match &probe {
        TrackValidation::Normalized(p) => p.codec.as_str(),
        TrackValidation::Inspected(metadata) => metadata
            .streams
            .first()
            .and_then(|stream| stream.codec.as_deref())
            .unwrap_or("unknown"),
    };
    append_log(
        &job.spec.log_file,
        &format!(
            "cache_validation: {}",
            json!({
                "stage":"reused_track_validated", "container":container, "codec":codec,
                "expected_kind":track.kind,"category":"ok"
            })
        ),
    );
    let size = probe.file_bytes();
    emit_track_progress(shared, job, track, "ready", 1, (size, size));
    Ok(TrackResult {
        spec: track.clone(),
        temporary_path: destination,
        final_name,
        probe,
    })
}

fn run_track(
    shared: &Arc<SharedRuntime>,
    job: &QueuedJob,
    track: &TrackSpec,
    cancel: &Arc<AtomicBool>,
) -> Result<TrackResult, CacheRuntimeError> {
    if job.spec.supplement_page.is_some() {
        let existing = if track.kind == ExpectedMediaKind::Video {
            Some(job.spec.existing_video_relative_path.as_str())
        } else {
            job.spec
                .existing_audio_variants
                .iter()
                .find(|v| v.page == track.page.page)
                .map(|v| v.relative_path.as_str())
        };
        if let Some(relative) = existing {
            return reuse_track(shared, job, track, relative, cancel);
        }
    }
    if let Executor::Bbdown { executable, .. } = &job.spec.executor {
        // BBDown owns its internal transfer retry budget. Do not wrap it in
        // Native's ten-attempt resolver/download loop.
        return bbdown::run_track(executable, shared, job, track, cancel);
    }
    if matches!(job.spec.executor, Executor::Downkyi { .. })
        && let Some(message) =
            crate::desktop_login::download_login_error("downkyi", &job.spec.cookie)
    {
        return Err(CacheRuntimeError::new("authentication", message));
    }
    run_download_track(shared, job, track, cancel, None)
}

fn run_download_track(
    shared: &Arc<SharedRuntime>,
    job: &QueuedJob,
    track: &TrackSpec,
    cancel: &Arc<AtomicBool>,
    initial: Option<ResolvedTrack>,
) -> Result<TrackResult, CacheRuntimeError> {
    let facts = TrackFacts::default();
    let result = download_attempts(shared, job, track, cancel, initial, &facts);
    if !facts.0.lock().unwrap().address.is_empty() {
        append_log(
            &job.spec.log_file,
            &format!("{}: {}", track.label, facts.summary()),
        );
    }
    result
}

fn download_attempts(
    shared: &Arc<SharedRuntime>,
    job: &QueuedJob,
    track: &TrackSpec,
    cancel: &Arc<AtomicBool>,
    mut initial: Option<ResolvedTrack>,
    facts: &TrackFacts,
) -> Result<TrackResult, CacheRuntimeError> {
    let mut last_error = CacheRuntimeError::new("download", "track download failed");
    for attempt in 1..=TRACK_ATTEMPTS {
        if cancel.load(Ordering::Acquire) {
            return Err(CacheRuntimeError::new("cancelled", "cache cancelled"));
        }
        emit_track_progress(shared, job, track, "resolving", attempt, (0, 0));
        let ResolvedTrack { stream, extraction } = match initial
            .take()
            .map(Ok)
            .unwrap_or_else(|| resolve_track_stream_controlled(&job.spec, track, cancel))
        {
            Ok(stream) => stream,
            Err(error) => {
                last_error = error;
                if is_terminal_track_error(&last_error) {
                    return Err(last_error);
                }
                emit_track_progress(shared, job, track, "retrying", attempt, (0, 0));
                if !wait_for_retry(cancel, attempt) {
                    return Err(CacheRuntimeError::new("cancelled", "cache cancelled"));
                }
                continue;
            }
        };
        let mut extracting;
        let track = if extraction.is_some() && track.kind == ExpectedMediaKind::Audio {
            extracting = track.clone();
            extracting.audio_extraction_page = Some(track.page.page);
            &extracting
        } else {
            track
        };
        let extension = match track.kind {
            ExpectedMediaKind::Video => "mp4",
            ExpectedMediaKind::Audio if stream.codec_name.as_deref() == Some("flac") => "flac",
            ExpectedMediaKind::Audio => "m4a",
        };
        let final_name = match track.kind {
            ExpectedMediaKind::Video => format!("video-p{}.{}", track.page.page, extension),
            ExpectedMediaKind::Audio => format!("audio-p{}.{}", track.page.page, extension),
        };
        let attempt_dir = job
            .spec
            .cache_root
            .join(".staging")
            .join(&job.reservation.item_incarnation_id)
            .join(&job.reservation.artifact_set_id)
            .join(format!(
                "track-{}-{}",
                job.generation,
                ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
        if let Err(error) = fs::create_dir_all(&attempt_dir) {
            return Err(CacheRuntimeError::new("io", error.to_string()));
        }
        let raw_path = attempt_dir.join(format!(".{final_name}.raw"));
        let normalized_path = attempt_dir.join(&final_name);
        emit_track_progress(shared, job, track, "downloading", attempt, (0, 0));
        let download = if extraction.is_none()
            && let Executor::Downkyi { executable, .. } = &job.spec.executor
        {
            let _slot = shared.external_slot(job, cancel)?;
            aria2::download(executable, &job.spec, &stream, &raw_path, cancel, |bytes| {
                emit_track_progress(shared, job, track, "downloading", attempt, bytes);
            })
        } else {
            let request = match download_request(&job.spec, &stream, raw_path.clone()) {
                Ok(request) => request,
                Err(error) => {
                    let _ = fs::remove_dir_all(&attempt_dir);
                    return Err(error);
                }
            };
            // Downloader callbacks also poll cancellation while a socket is idle.
            // Only forward transfer activity or an explicit retry to AppState.
            let mut last_bytes = (0, 0);
            let mut phase = "downloading";
            download_cache(&request, cancel, shared.transfer(job), facts.clone(), job.spec.media_source.is_bilibili(), |progress, retry| {
                let bytes = (progress.downloaded_bytes, progress.total_bytes.unwrap_or(0));
                if let Some(reason) = retry {
                    append_log(&job.spec.log_file, &format!("{}: {reason}", track.label));
                    phase = "retrying";
                } else if bytes.0 > last_bytes.0 {
                    phase = "downloading";
                }
                if retry.is_some() || bytes != last_bytes {
                    emit_track_progress(shared, job, track, phase, attempt, bytes);
                    last_bytes = bytes;
                }
                !cancel.load(Ordering::Acquire)
            })
            .map(|_| ())
            .map_err(|error| {
                let mut error = cache_download_error(track, error);
                if extraction.is_some() && error.kind != "cancelled" {
                    append_log(&job.spec.log_file, &error.message);
                    error.message = format!("P{} [durl_download] 整段视频下载失败 ({})", track.page.page, error.kind);
                }
                if matches!(job.spec.media_source, MediaSource::YouTube { .. }) {
                    // Do not suggest Bilibili login or copy signed media URLs
                    // into the queue/diagnostic message for a YouTube transfer.
                    error.message = format!("{}: YouTube media transfer failed ({}, HTTP {}); check network access or retry", track.label, error.kind, error.status_code.map_or_else(|| "n/a".into(), |code| code.to_string()));
                }
                error
            })
        };
        if let Err(error) = download {
            let _ = fs::remove_dir_all(&attempt_dir);
            if error.kind == "cancelled" {
                return Err(CacheRuntimeError::new("cancelled", "cache cancelled"));
            }
            last_error = error;
            append_log(
                &job.spec.log_file,
                &format!(
                    "{} attempt {}/{} failed: {}",
                    track.label, attempt, TRACK_ATTEMPTS, last_error.message
                ),
            );
            if is_terminal_track_error(&last_error) {
                return Err(last_error);
            }
            emit_track_progress(shared, job, track, "retrying", attempt, (0, 0));
            if !wait_for_retry(cancel, attempt) {
                return Err(CacheRuntimeError::new("cancelled", "cache cancelled"));
            }
            continue;
        }
        emit_track_progress(shared, job, track, "validating", attempt, (0, 0));
        let normalized = if let Some(companion) = extraction {
            durl::extract_and_normalize(
                &companion,
                &job.spec,
                track,
                &raw_path,
                &normalized_path,
                cancel,
            )
            .map(TrackValidation::Normalized)
        } else if bbdown::default_passthrough(&job.spec, track.kind, stream.codec_name.as_deref()) {
            bbdown::validate_default_track(&job.spec, track, &raw_path, cancel).and_then(
                |metadata| {
                    fs::rename(&raw_path, &normalized_path).map_err(|_| {
                        CacheRuntimeError::new("storage", "Cannot stage validated media")
                    })?;
                    Ok(TrackValidation::Inspected(metadata))
                },
            )
        } else {
            normalize_track(&job.spec, track, &raw_path, &normalized_path, cancel)
                .map(TrackValidation::Normalized)
        };
        let _ = fs::remove_file(&raw_path);
        match normalized {
            Ok(probe) => {
                let size = probe.file_bytes();
                emit_track_progress(shared, job, track, "ready", attempt, (size, size));
                return Ok(TrackResult {
                    spec: track.clone(),
                    temporary_path: normalized_path,
                    final_name,
                    probe,
                });
            }
            Err(error) => {
                last_error = error;
                let _ = fs::remove_dir_all(&attempt_dir);
            }
        }
        append_log(
            &job.spec.log_file,
            &format!(
                "{} attempt {}/{} failed: {}",
                track.label, attempt, TRACK_ATTEMPTS, last_error.message
            ),
        );
        if is_terminal_track_error(&last_error) {
            return Err(last_error);
        }
        emit_track_progress(shared, job, track, "retrying", attempt, (0, 0));
        if !wait_for_retry(cancel, attempt) {
            return Err(CacheRuntimeError::new("cancelled", "cache cancelled"));
        }
    }
    last_error.message = format!(
        "{} failed after {} attempts: {}",
        track.label, TRACK_ATTEMPTS, last_error.message
    );
    Err(last_error)
}

/// Shared validation and normalization for both acquisition paths. Publication
/// and duration/track contracts are identical regardless of executor.
fn normalize_track(
    job: &CacheJobSpec,
    track: &TrackSpec,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<MediaProbe, CacheRuntimeError> {
    let normalized = crate::media_routing::normalize(
        &MediaNormalizeRequest {
            schema_version: 1,
            source: source.to_path_buf(),
            destination: destination.to_path_buf(),
            expected_kind: track.kind,
        },
        cancel,
        &|| false,
    );
    let diagnostic = match &normalized {
        Ok(result) => Some(&result.diagnostic),
        Err(error) => error.diagnostic.as_ref(),
    };
    if let Some(diagnostic) = diagnostic {
        append_log(
            &job.log_file,
            &format!("media_diagnostic: {}", json!(diagnostic)),
        );
    }
    let probe = normalized
        .map_err(|error| {
            CacheRuntimeError::new(error.kind, format!("{}: {}", track.label, error.message))
        })?
        .media
        .output;
    if probe.duration_seconds < 1.0 {
        return Err(CacheRuntimeError::new(
            "invalid_media",
            format!("{} has an invalid duration", track.label),
        ));
    }
    // Page metadata may describe the longer audio track. Normalization already
    // validates this track's structure and preserved media; a shorter video
    // timeline alone is not evidence of an incomplete download.
    Ok(probe)
}

fn cache_download_error(track: &TrackSpec, error: DownloadError) -> CacheRuntimeError {
    let status_code = error.http_status;
    let (kind, message) = match (error.kind, status_code) {
        (DownloadErrorKind::HttpStatus, Some(401)) => (
            "authentication",
            format!(
                "{}: Bilibili login/Cookie is invalid or expired (HTTP 401)",
                track.label
            ),
        ),
        (DownloadErrorKind::HttpStatus, Some(402)) => (
            "unavailable",
            format!(
                "{}: Bilibili media access is unavailable or requires payment (HTTP 402)",
                track.label
            ),
        ),
        (DownloadErrorKind::HttpStatus, Some(403)) => (
            "forbidden",
            format!(
                "{}: Bilibili media access was forbidden (HTTP 403)",
                track.label
            ),
        ),
        (kind, _) => {
            let kind = match kind {
                DownloadErrorKind::InvalidRequest => "invalid_request",
                DownloadErrorKind::DestinationExists => "destination_exists",
                DownloadErrorKind::Network => "network",
                DownloadErrorKind::HttpStatus => "http_status",
                // This is a local write/flush/publication error, not media
                // input I/O. Starting another track download cannot fix it.
                DownloadErrorKind::Io => "storage",
                DownloadErrorKind::LengthMismatch => "length_mismatch",
                DownloadErrorKind::SizeLimit => "size_limit",
                // Only release packages have a digest.
                DownloadErrorKind::DigestMismatch => "digest_mismatch",
                DownloadErrorKind::EmptyBody => "empty_body",
                DownloadErrorKind::Cancelled => "cancelled",
            };
            (kind, format!("{}: {}", track.label, error.message))
        }
    };
    CacheRuntimeError {
        kind: kind.to_owned(),
        message,
        status_code,
        api_code: None,
    }
}

/// Projects a [`MediaErrorKind`] onto the flat track-error namespace shared
/// with download failures. The names must match the kind's own wire encoding,
/// because Python reads that encoding directly off the media FFI boundary and
/// applies the same retry and fallback decisions to it.
#[cfg(test)]
fn media_error_kind(kind: crate::MediaErrorKind) -> &'static str {
    kind.as_str()
}

fn is_terminal_track_error(error: &CacheRuntimeError) -> bool {
    if error.kind.starts_with("youtube_") || error.kind.starts_with("durl_") {
        return true;
    }
    if matches!(
        error.kind.as_str(),
        "authentication"
            | "forbidden"
            | "invalid_request"
            | "media_contract_violation"
            | crate::refused_content::KIND
            | "risk_control"
            | "selection"
            | "source_missing"
            | "storage"
            | "destination_exists"
            | "unavailable"
            | "unsupported"
            | "unsupported_codec"
            | "unsupported_container_layout"
    ) {
        return true;
    }
    matches!(
        (error.kind.as_str(), error.status_code),
        ("http_status", Some(401..=403)) | ("http", Some(400 | 401 | 402 | 403 | 404 | 412))
    )
}

fn wait_for_retry(cancel: &AtomicBool, attempt: u32) -> bool {
    if attempt >= TRACK_ATTEMPTS {
        return true;
    }
    let deadline = Instant::now() + TRACK_RETRY_DELAY;
    while Instant::now() < deadline {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

struct ResolvedTrack {
    stream: BilibiliStream,
    extraction: Option<Box<crate::experimental_libav::LibavMetadataProbe>>,
}

impl ResolvedTrack {
    fn direct(stream: BilibiliStream) -> Self {
        Self {
            stream,
            extraction: None,
        }
    }
}

fn resolve_track_stream_controlled(
    job: &CacheJobSpec,
    track: &TrackSpec,
    cancel: &Arc<AtomicBool>,
) -> Result<ResolvedTrack, CacheRuntimeError> {
    if job.media_source.is_local() {
        return Err(local_unavailable());
    }
    if let MediaSource::YouTube { video_id } = &job.media_source {
        // Both track workers share exactly one resolution; no duplicate player
        // fetch/JS execution, and no signed URLs written to persistent state.
        let streams = job
            .youtube_streams
            .get_or_init(|| {
                crate::youtube::resolve(
                    video_id,
                    &job.video_quality,
                    &job.avc_quality_cap,
                    cancel.clone(),
                )
            })
            .as_ref()
            .map_err(|e| CacheRuntimeError::new(e.code, e.message))?;
        let video = track.kind == ExpectedMediaKind::Video;
        return Ok(ResolvedTrack::direct(BilibiliStream {
            // Existing transport descriptor only; source routing above never
            // invokes the Bilibili API or derives a BV/CID for this stream.
            url: if video {
                &streams.video_url
            } else {
                &streams.audio_url
            }
            .clone(),
            backup_urls: Vec::new(),
            codec_name: Some(if video { "avc" } else { "aac" }.into()),
            mime_type: None,
            codecs: None,
            codec_id: None,
            width: None,
            height: None,
            quality_id: None,
            bandwidth: None,
            order: None,
        }));
    }
    #[cfg(test)]
    if let Some(stream) = tests::ACQUIRED_STREAM.with(|s| s.borrow().clone()) {
        return Ok(ResolvedTrack::direct(stream));
    }
    #[cfg(test)]
    if let Some(dash) = tests::ACQUIRED_PLAYURL.with(|s| s.borrow().clone()) {
        return resolve_bilibili(job, track, dash, cancel, || Ok(None));
    }
    refuse_marked(job, || {
        let client = crate::bilibili_service::BilibiliHttpClient::for_video(
            &job.cookie,
            &job.user_agent,
            &job.referer,
            job.timeout_ms,
        )?;
        crate::refused_content::check(&client, &job.bvid, job.aid)
    })?;
    let mut request = BilibiliDashRequest {
        schema_version: 1,
        bvid: job.bvid.clone(),
        cid: track.page.cid,
        avid: job.aid,
        qn: 127,
        fnval: 4048,
        cookie: job.cookie.clone(),
        user_agent: job.user_agent.clone(),
        referer: job.referer.clone(),
        timeout_ms: job.timeout_ms,
    };
    let dash = fetch_dash_playurl(&request).map_err(|error| CacheRuntimeError {
        kind: error.kind,
        message: error.message,
        status_code: error.status_code,
        api_code: error.api_code,
    })?;
    resolve_bilibili(job, track, dash, cancel, || {
        request.fnval = 0;
        match fetch_dash_playurl(&request) {
            Ok(response) => Ok(response.durl),
            Err(error) if error.kind == "unsupported" => Ok(None),
            Err(error) => Err(CacheRuntimeError {
                kind: error.kind,
                message: format!("P{} [durl_download] 获取整段视频地址失败", track.page.page),
                status_code: error.status_code,
                api_code: error.api_code,
            }),
        }
    })
}

/// A failed question leaves the song unasked, so the next attempt asks again.
fn refuse_marked(
    job: &CacheJobSpec,
    ask: impl FnOnce() -> Result<(), crate::bilibili_service::BilibiliServiceError>,
) -> Result<(), CacheRuntimeError> {
    let Some(unasked) = &job.unasked else {
        return Ok(());
    };
    let mut unasked = unasked.lock().unwrap_or_else(|e| e.into_inner());
    if *unasked {
        ask().map_err(|error| {
            let error = crate::bilibili_service::playurl_error(error);
            CacheRuntimeError {
                kind: error.kind,
                message: error.message,
                status_code: error.status_code,
                api_code: error.api_code,
            }
        })?;
        *unasked = false;
    }
    Ok(())
}

fn resolve_bilibili(
    job: &CacheJobSpec,
    track: &TrackSpec,
    dash: crate::bilibili_service::BilibiliDashResult,
    cancel: &AtomicBool,
    alternative: impl FnOnce() -> Result<Option<crate::bilibili_service::Durl>, CacheRuntimeError>,
) -> Result<ResolvedTrack, CacheRuntimeError> {
    if durl::needs_extraction(&dash, track.kind) {
        return durl::resolve(track, dash.durl, cancel, alternative);
    }
    match track.kind {
        ExpectedMediaKind::Video => select_video(&dash.video, job),
        ExpectedMediaKind::Audio if matches!(job.executor, Executor::Bbdown { .. }) => {
            bbdown::preflight_audio(&dash)
        }
        ExpectedMediaKind::Audio if matches!(job.executor, Executor::Downkyi { .. }) => {
            aria2::select_audio(&dash, job.audio_hires)
        }
        ExpectedMediaKind::Audio => select_audio(&dash.audio, dash.flac.as_ref(), job.audio_hires),
    }
    .map(ResolvedTrack::direct)
}

fn select_video(
    streams: &[BilibiliStream],
    job: &CacheJobSpec,
) -> Result<BilibiliStream, CacheRuntimeError> {
    let quality = decide_quality_policy(&QualityPolicyRequest {
        raw_quality: job.video_quality.clone(),
        raw_cap: job.avc_quality_cap.clone(),
        choice_index: None,
    });
    let descriptors: Vec<VideoStreamDescriptor> = streams
        .iter()
        .enumerate()
        .map(|(index, stream)| VideoStreamDescriptor {
            original_index: index,
            quality_id: stream.quality_id.unwrap_or(0),
            bandwidth: i64::try_from(stream.bandwidth.unwrap_or(0)).unwrap_or(i64::MAX),
            codec: VideoCodec::from_name(stream.codec_name.as_deref().unwrap_or("")),
        })
        .collect();
    let force_avc = !matches!(
        job.executor,
        Executor::Bbdown {
            force_avc: false,
            ..
        } | Executor::Downkyi {
            force_avc: false,
            ..
        }
    );
    let selection = select_video_stream(&VideoStreamSelectionRequest {
        max_quality_id: quality.dash_max_quality_id,
        codec_filter: force_avc.then_some(VideoCodec::Avc),
        max_avc_quality_id: quality.optional_cap.map(|cap| cap.dash_quality_id()),
        streams: descriptors,
    })
    .map_err(|_| CacheRuntimeError::new("selection", "invalid video stream selection"))?;
    let VideoStreamSelection::Selected { selected_index, .. } = selection else {
        return Err(CacheRuntimeError::new(
            "selection",
            "no video stream is available",
        ));
    };
    let stream = streams
        .get(selected_index)
        .cloned()
        .ok_or_else(|| CacheRuntimeError::new("selection", "invalid selected video stream"))?;
    if force_avc && stream.codec_name.as_deref() != Some("avc") {
        return Err(CacheRuntimeError::new(
            "selection",
            "Rust Native found no compatible AVC video stream",
        ));
    }
    Ok(stream)
}

fn select_audio(
    regular: &[BilibiliStream],
    flac: Option<&BilibiliStream>,
    audio_hires: bool,
) -> Result<BilibiliStream, CacheRuntimeError> {
    if audio_hires && let Some(flac) = flac {
        return Ok(flac.clone());
    }
    let descriptors: Vec<AudioStreamDescriptor> = regular
        .iter()
        .enumerate()
        .map(|(index, stream)| AudioStreamDescriptor {
            original_index: index,
            quality_id: stream.quality_id.unwrap_or(0),
            bandwidth: i64::try_from(stream.bandwidth.unwrap_or(0)).unwrap_or(i64::MAX),
        })
        .collect();
    let selection = select_audio_stream(&AudioStreamSelectionRequest {
        audio_hires,
        regular_streams: descriptors,
    })
    .map_err(|_| CacheRuntimeError::new("selection", "invalid audio stream selection"))?;
    let AudioStreamSelection::Selected { selected_index, .. } = selection else {
        return Err(CacheRuntimeError::new(
            "selection",
            "no audio stream is available",
        ));
    };
    regular
        .get(selected_index)
        .cloned()
        .ok_or_else(|| CacheRuntimeError::new("selection", "invalid selected audio stream"))
}

fn download_request(
    job: &CacheJobSpec,
    stream: &BilibiliStream,
    destination: PathBuf,
) -> Result<DownloadRequest, CacheRuntimeError> {
    let mut urls = Vec::new();
    if !stream.url.trim().is_empty() {
        urls.push(stream.url.trim().to_owned());
    }
    for url in &stream.backup_urls {
        let value = url.trim();
        if !value.is_empty() && !urls.iter().any(|existing| existing == value) {
            urls.push(value.to_owned());
        }
    }
    if urls.is_empty() {
        return Err(CacheRuntimeError::new(
            "selection",
            "selected media stream has no URL",
        ));
    }
    let headers = vec![
        HttpHeader {
            name: "Origin".to_owned(),
            value: match &job.media_source {
                MediaSource::Bilibili => "https://www.bilibili.com",
                MediaSource::YouTube { .. } => "https://www.youtube.com",
                MediaSource::Local { .. } => return Err(local_unavailable()),
            }
            .to_owned(),
        },
        HttpHeader {
            name: "Referer".to_owned(),
            value: job.referer.clone(),
        },
        HttpHeader {
            name: "User-Agent".to_owned(),
            value: job.user_agent.clone(),
        },
    ];
    Ok(DownloadRequest {
        schema_version: 1,
        candidates: urls
            .into_iter()
            .map(|url| DownloadCandidate {
                url,
                headers: headers.clone(),
            })
            .collect(),
        destination,
        connect_timeout_ms: 15_000,
        request_timeout_ms: 30 * 60 * 1000,
        attempts_per_candidate: 1,
    })
}

fn publish_tracks_for_attempt(
    job: &CacheJobSpec,
    reservation: &CacheAttemptReservation,
    tracks: Vec<TrackResult>,
) -> Result<CacheReadyResult, CacheRuntimeError> {
    let result =
        publish_tracks_with_authorizer(job, reservation, tracks, |item_id, reservation| {
            authorize_cache_publication_for_runtime(item_id, reservation)
                .map_err(|error| CacheRuntimeError::new(&error.kind, error.message))
        })?;
    let registered = crate::app_state::with_cache_application(|app| {
        app.register_runtime_publication(reservation, &job.cache_root)
    })
    .map_err(|e| CacheRuntimeError::new(&e.kind, e.message))?
    .map_err(|e| CacheRuntimeError::new("artifact_registration", e.to_string()))?;
    if !registered {
        return Err(CacheRuntimeError::new(
            "artifact_registration",
            "published artifact owner changed",
        ));
    }
    Ok(result)
}

fn publish_tracks_with_authorizer<F>(
    job: &CacheJobSpec,
    reservation: &CacheAttemptReservation,
    mut tracks: Vec<TrackResult>,
    authorize: F,
) -> Result<CacheReadyResult, CacheRuntimeError>
where
    F: FnOnce(&str, &CacheAttemptReservation) -> Result<(), CacheRuntimeError>,
{
    tracks.sort_by_key(|track| track.spec.order);
    if tracks.len() != job.pages.len() + 1 {
        return Err(CacheRuntimeError::new(
            "publish",
            "cache job did not produce every requested track",
        ));
    }
    let staging_dir = job
        .cache_root
        .join(".staging")
        .join(&reservation.item_incarnation_id)
        .join(&reservation.artifact_set_id);
    let complete_dir = staging_dir.join("complete");
    let canonical_staging = canonical_directory_within_cache_root(&job.cache_root, &staging_dir)?;
    fs::create_dir(&complete_dir)
        .map_err(|error| CacheRuntimeError::new("publish", error.to_string()))?;
    let mut final_names = HashSet::with_capacity(tracks.len());
    for track in &tracks {
        if track.probe.file_bytes() == 0
            || !track.temporary_path.is_file()
            || !final_names.insert(track.final_name.clone())
        {
            return Err(CacheRuntimeError::new(
                "publish",
                "validated cache track is missing or has a duplicate path",
            ));
        }
        let canonical_track = track
            .temporary_path
            .canonicalize()
            .map_err(|error| CacheRuntimeError::new("publish", error.to_string()))?;
        if !canonical_track.starts_with(&canonical_staging) {
            return Err(CacheRuntimeError::new(
                "invalid_cache_path",
                "validated cache track escaped its attempt staging directory",
            ));
        }
        fs::rename(&track.temporary_path, complete_dir.join(&track.final_name))
            .map_err(|error| CacheRuntimeError::new("publish", error.to_string()))?;
    }
    authorize(&job.item_id, reservation)?;
    let committed_dir =
        safe_relative_cache_path(&job.cache_root, &reservation.artifact_relative_directory)
            .ok_or_else(|| {
                CacheRuntimeError::new(
                    "invalid_cache_publication_identity",
                    "Rust artifact directory escaped the cache root",
                )
            })?;
    if committed_dir.exists() {
        return Err(CacheRuntimeError::new(
            "artifact_destination_exists",
            "immutable artifact destination already exists",
        ));
    }
    let committed_parent = committed_dir.parent().ok_or_else(|| {
        CacheRuntimeError::new("publish", "immutable artifact destination has no parent")
    })?;
    create_directory_within_cache_root(&job.cache_root, committed_parent)?;
    crate::file_publication::publish_directory_no_replace(&complete_dir, &committed_dir)
        .map_err(|error| CacheRuntimeError::new("publish", error.to_string()))?;
    for track in &tracks {
        if let Some(parent) = track.temporary_path.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
    let _ = fs::remove_dir_all(&staging_dir);
    let video = tracks
        .iter()
        .find(|track| track.spec.kind == ExpectedMediaKind::Video)
        .ok_or_else(|| CacheRuntimeError::new("publish", "video track is missing"))?;
    let video_relative_path = format!(
        "{}/{}",
        reservation.artifact_relative_directory, video.final_name
    );
    let mut audio_variants = Vec::new();
    for (index, track) in tracks
        .iter()
        .filter(|track| track.spec.kind == ExpectedMediaKind::Audio)
        .enumerate()
    {
        let reused = job.supplement_page.and_then(|_| {
            job.existing_audio_variants
                .iter()
                .find(|variant| variant.page == track.spec.page.page)
        });
        audio_variants.push(ReadyAudioVariant {
            id: reused.map_or_else(
                || variant_id(track.spec.page.page, &track.spec.page.label, index),
                |variant| variant.id.clone(),
            ),
            label: reused.map_or_else(
                || track.spec.page.label.clone(),
                |variant| variant.label.clone(),
            ),
            page: track.spec.page.page,
            audio_url: media_url(&format!(
                "{}/{}",
                reservation.artifact_relative_directory, track.final_name
            )),
        });
    }
    let selected = if audio_variants
        .iter()
        .any(|variant| variant.id == job.selected_audio_variant_id)
    {
        job.selected_audio_variant_id.clone()
    } else {
        audio_variants
            .iter()
            .find(|variant| variant.page == job.video_page)
            .or_else(|| audio_variants.first())
            .map(|variant| variant.id.clone())
            .unwrap_or_default()
    };
    Ok(CacheReadyResult {
        video_media_url: media_url(&video_relative_path),
        video_relative_path,
        audio_variants,
        selected_audio_variant_id: selected,
        item_incarnation_id: reservation.item_incarnation_id.clone(),
        artifact_set_id: reservation.artifact_set_id.clone(),
        artifact_relative_directory: reservation.artifact_relative_directory.clone(),
    })
}

fn validate_job(job: &CacheJobSpec) -> Result<(), CacheRuntimeError> {
    validate_job_fields(job)?;
    validate_cache_root(&job.cache_root)
}

fn local_unavailable() -> CacheRuntimeError {
    CacheRuntimeError::new("missing_component", "missing_component")
}

pub(crate) fn validate_job_fields(job: &CacheJobSpec) -> Result<(), CacheRuntimeError> {
    #[cfg(feature = "native-host")]
    if job.executor.local() {
        return local::validate(job).map_err(local::error);
    }
    let bilibili = match &job.media_source {
        MediaSource::Bilibili => true,
        MediaSource::YouTube { .. } => false,
        MediaSource::Local { .. } => return Err(local_unavailable()),
    };
    if job.schema_version != 1 {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "unsupported cache job schema",
        ));
    }
    if !valid_item_id(&job.item_id) {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache item ID is invalid",
        ));
    }
    if job.item_incarnation_id.trim().is_empty() {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache item incarnation ID is missing",
        ));
    }
    if !job.media_source.is_valid()
        || (bilibili && (!job.bvid.starts_with("BV") || job.bvid.len() < 10 || job.bvid.len() > 32))
    {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache job BVID is invalid",
        ));
    }
    if !job.log_file.is_absolute() || job.log_file.file_name().is_none() {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache log path must be absolute",
        ));
    }
    if job.pages.is_empty() || job.pages.len() > MAX_JOB_PAGES {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache job must contain between 1 and 32 audio pages",
        ));
    }
    let mut pages = HashSet::new();
    for page in job.pages.iter().chain(job.video_only_page.iter()) {
        if page.page == 0 || (bilibili && page.cid == 0) || !pages.insert(page.page) {
            return Err(CacheRuntimeError::new(
                "invalid_request",
                "cache job pages must be unique and have valid CIDs",
            ));
        }
        if page
            .duration_seconds
            .is_some_and(|duration| !duration.is_finite() || duration <= 0.0)
        {
            return Err(CacheRuntimeError::new(
                "invalid_request",
                "cache job page duration is invalid",
            ));
        }
    }
    if !pages.contains(&job.video_page) {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache video page is not selected",
        ));
    }
    if matches!(job.media_source, MediaSource::YouTube { .. })
        && (!matches!(job.executor, Executor::Native)
            || !job.bvid.is_empty()
            || job.aid != 0
            || job.pages.len() != 1
            || job.pages[0].page != 1
            || job.pages[0].cid != 0
            || job.video_page != 1
            || job.video_only_page.is_some()
            || !job.cookie.is_empty())
    {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "Invalid YouTube cache identity/executor/credentials",
        ));
    }
    if job.timeout_ms < 100 {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache quality or timeout is invalid",
        ));
    }
    Ok(())
}

fn validate_cache_root(cache_root: &Path) -> Result<(), CacheRuntimeError> {
    if !cache_root.is_absolute() {
        return Err(CacheRuntimeError::new(
            "invalid_request",
            "cache root must be absolute",
        ));
    }
    fs::create_dir_all(cache_root).map_err(|error| CacheRuntimeError::new("io", error.to_string()))
}

fn valid_item_id(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value.len() <= 160
        && Path::new(value).components().count() == 1
        && Path::new(value)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn queue_locked(state: &mut RuntimeState, item_id: &str, priority: CacheJobPriority) {
    remove_queued_locked(state, item_id);
    #[cfg(feature = "native-host")]
    if state
        .jobs
        .get(item_id)
        .is_some_and(|j| j.spec.executor.local())
    {
        state.local.forget(item_id);
        state.local.pending.push_back(item_id.to_owned());
        return;
    }
    match priority {
        CacheJobPriority::Normal => state.normal_queue.push_back(item_id.to_owned()),
        CacheJobPriority::Front => state.normal_queue.push_front(item_id.to_owned()),
        CacheJobPriority::Urgent => state.urgent_queue.push_back(item_id.to_owned()),
        CacheJobPriority::Supplement => state.supplement_queue.push_back(item_id.to_owned()),
    }
    state.queued_priorities.insert(item_id.to_owned(), priority);
}

fn remove_queued_locked(state: &mut RuntimeState, item_id: &str) {
    #[cfg(feature = "native-host")]
    state.local.pending.retain(|value| value != item_id);
    state.normal_queue.retain(|value| value != item_id);
    state.urgent_queue.retain(|value| value != item_id);
    state.supplement_queue.retain(|value| value != item_id);
    state.queued_priorities.remove(item_id);
}

fn priority_name(priority: CacheJobPriority) -> &'static str {
    match priority {
        CacheJobPriority::Normal => "normal",
        CacheJobPriority::Front => "front",
        CacheJobPriority::Urgent => "urgent",
        CacheJobPriority::Supplement => "supplement",
    }
}

fn terminal_event(kind: &str) -> bool {
    matches!(kind, "ready" | "failed" | "cancelled" | "evicted")
}

fn push_event_locked(
    state: &mut RuntimeState,
    generation: u64,
    cache_attempt_token: u64,
    item_id: &str,
    kind: &str,
    payload: Value,
) {
    state.next_event_sequence = state.next_event_sequence.saturating_add(1).max(1);
    let event = RuntimeEvent {
        sequence: state.next_event_sequence,
        generation,
        cache_attempt_token,
        item_id: item_id.to_owned(),
        kind: kind.to_owned(),
        payload,
    };
    if terminal_event(kind) {
        state
            .terminal_events
            .insert(item_id.to_owned(), event.clone());
    }
    if state.events.len() >= MAX_EVENTS {
        state.events.pop_front();
    }
    state.events.push_back(event);
}

fn emit_track_progress(
    shared: &SharedRuntime,
    job: &QueuedJob,
    track: &TrackSpec,
    phase: &str,
    attempt: u32,
    bytes: (u64, u64),
) {
    let mut state = lock_state(shared);
    push_event_locked(
        &mut state,
        job.generation,
        job.cache_attempt_token,
        &job.spec.item_id,
        "progress",
        json!({
            "source": job.spec.executor.source(),
            "track": {
                "key": track.key,
                "label": track.label,
                "order": track.order,
                "page": track.page.page,
                "stream_kind": match track.kind { ExpectedMediaKind::Video => "video", ExpectedMediaKind::Audio => "audio" },
                "audio_extraction_page": track.audio_extraction_page,
                "phase": phase,
                "attempt": attempt,
                "max_attempts": job.spec.executor.attempts(),
                "current_bytes": bytes.0,
                "target_bytes": bytes.1,
                "done": phase == "ready",
            }
        }),
    );
}

fn snapshot_locked(state: &RuntimeState) -> Value {
    let mut active_ids: Vec<String> = state.active.keys().cloned().collect();
    active_ids.sort();
    let mut urgent_ids: Vec<String> = state
        .active
        .iter()
        .filter(|(_, active)| active.urgent)
        .map(|(item_id, _)| item_id.clone())
        .collect();
    urgent_ids.sort();
    let mut terminal_events: Vec<RuntimeEvent> = state.terminal_events.values().cloned().collect();
    terminal_events.sort_by_key(|event| event.sequence);
    let pending = state
        .normal_queue
        .iter()
        .chain(&state.urgent_queue)
        .chain(&state.supplement_queue);
    #[cfg(feature = "native-host")]
    let pending = pending.chain(&state.local.pending);
    json!({
        "stopping": state.stopping,
        "primary_active_item_id": state.primary_active_item_id,
        "active_item_ids": active_ids,
        "urgent_item_ids": urgent_ids,
        "pending_ids": pending.cloned().collect::<Vec<_>>(),
        "terminal_events": terminal_events,
        "event_count": state.events.len(),
        "last_event_sequence": state.next_event_sequence,
    })
}

fn track_specs(job: &CacheJobSpec) -> Result<Vec<TrackSpec>, CacheRuntimeError> {
    let video_page = job
        .pages
        .iter()
        .find(|page| page.page == job.video_page)
        .or(job.video_only_page.as_ref())
        .cloned()
        .ok_or_else(|| {
            CacheRuntimeError::new(
                "validation",
                "video_page does not reference a validated page",
            )
        })?;
    let mut tracks = vec![TrackSpec {
        audio_extraction_page: None,
        key: format!("video-p{}", video_page.page),
        label: format!("视频轨P{}", video_page.page),
        order: 0,
        page: video_page,
        kind: ExpectedMediaKind::Video,
    }];
    tracks.extend(job.pages.iter().enumerate().map(|(index, page)| TrackSpec {
        audio_extraction_page: None,
        key: format!("audio-p{}", page.page),
        label: format!("音轨P{}", page.page),
        order: index + 1,
        page: page.clone(),
        kind: ExpectedMediaKind::Audio,
    }));
    Ok(tracks)
}

fn initial_track_payloads(job: &CacheJobSpec) -> Result<Vec<Value>, CacheRuntimeError> {
    Ok(track_specs(job)?
        .into_iter()
        .map(|track| {
            json!({
                "key": track.key,
                "label": track.label,
                "order": track.order,
                "page": track.page.page,
                "stream_kind": match track.kind { ExpectedMediaKind::Video => "video", ExpectedMediaKind::Audio => "audio" },
                "phase": "queued",
                "attempt": 0,
                "max_attempts": job.executor.attempts(),
                "current_bytes": 0,
                "target_bytes": 0,
                "done": false,
            })
        })
        .collect())
}

pub(crate) fn variant_id(page: u32, label: &str, index: usize) -> String {
    let mut normalized = String::new();
    let mut separator = false;
    for character in label.to_lowercase().chars() {
        if character.is_ascii_lowercase() || character.is_ascii_digit() {
            if separator && !normalized.is_empty() {
                normalized.push('_');
            }
            separator = false;
            normalized.push(character);
        } else {
            separator = true;
        }
    }
    let suffix = if normalized.is_empty() {
        format!("track_{}", index + 1)
    } else {
        normalized
    };
    format!("p{}_{}", page.max(1), suffix)
}

fn media_url(relative_path: &str) -> String {
    format!("/media/{}", relative_path.replace('\\', "/"))
}

fn clear_directory(root: &Path) -> Result<(), CacheRuntimeError> {
    let entries =
        fs::read_dir(root).map_err(|error| CacheRuntimeError::new("io", error.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|error| CacheRuntimeError::new("io", error.to_string()))?;
        let path = entry.path();
        // Workers have drained, but live HTTP bodies and Host programs may
        // still own immutable artifacts. Only staging belongs to this cleanup.
        if entry.file_name() != ".staging" {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(path)
                .map_err(|error| CacheRuntimeError::new("io", error.to_string()))?;
        } else {
            fs::remove_file(path)
                .map_err(|error| CacheRuntimeError::new("io", error.to_string()))?;
        }
    }
    Ok(())
}

/// No job, source lookup, hard-link reuse or network audio profile is
/// involved in checking a published local group after the drive went away.
pub(crate) fn local_artifacts_ready(root: &Path, item: &crate::PlaylistItem) -> bool {
    local_group_intact(root, item, None)
}

/// An imported or older committed group need not have in-memory measurements.
/// Fresh native publications also have to match their exact final byte counts.
pub(crate) fn local_group_intact(
    root: &Path,
    item: &crate::PlaylistItem,
    measured: Option<&[u64]>,
) -> bool {
    use crate::app_state::{
        local_source::track_page, valid_artifact_relative_directory, valid_authoritative_identity,
    };
    let relative = &item.artifact_relative_directory;
    if !item.media_source.is_local()
        || item.cache_status != "ready"
        || item.audio_variants.is_empty()
        || !valid_authoritative_identity(&item.item_incarnation_id, 'i')
        || !valid_authoritative_identity(&item.artifact_set_id, 'a')
        || !valid_artifact_relative_directory(
            relative,
            &item.item_incarnation_id,
            &item.artifact_set_id,
        )
        || item.video_relative_path != format!("{relative}/video-p1.mp4")
        || item.video_media_url != media_url(&item.video_relative_path)
        || measured.is_some_and(|lengths| lengths.len() != 1 + item.audio_variants.len())
    {
        return false;
    }
    let ordinary = |p: &Path| {
        let meta = fs::symlink_metadata(p).ok()?;
        #[cfg(feature = "native-host")]
        if crate::native_host::local_video::protection::redirect(&meta) {
            return None;
        }
        (!meta.is_symlink()).then_some(meta)
    };
    let mut directory = root.to_path_buf();
    for part in relative.split('/') {
        directory.push(part);
        if !ordinary(&directory).is_some_and(|m| m.is_dir()) {
            return false;
        }
    }
    let intact = |path: &Path, index: usize| {
        ordinary(path).is_some_and(|m| {
            m.is_file() && m.len() > 0 && measured.is_none_or(|sizes| m.len() == sizes[index])
        })
    };
    let mut pages = HashSet::new();
    let mut selected = false;
    intact(&directory.join("video-p1.mp4"), 0)
        && item.audio_variants.iter().enumerate().all(|(n, v)| {
            let Some(id) = v.get("id").and_then(Value::as_str) else {
                return false;
            };
            let Some(page) = track_page(id) else {
                return false;
            };
            selected |= id == item.selected_audio_variant_id;
            let name = format!("audio-p{page}.m4a");
            let path = directory.join(&name);
            pages.insert(page)
                && v.get("page").and_then(Value::as_u64) == Some(page.into())
                && v.get("audio_url").and_then(Value::as_str)
                    == Some(format!("/media/{relative}/{name}").as_str())
                && intact(&path, n + 1)
                && !cached_audio_requires_refresh(&path)
        })
        && selected
}

pub(crate) fn existing_artifacts_ready(job: &CacheJobSpec) -> bool {
    if job.media_source.is_local() {
        return false;
    }
    if !job.reported_ready || job.existing_audio_variants.is_empty() {
        return false;
    }
    let Some(video_path) =
        safe_relative_cache_path(&job.cache_root, &job.existing_video_relative_path)
    else {
        return false;
    };
    if !nonempty_file(&video_path) {
        return false;
    }
    job.existing_audio_variants.iter().all(|variant| {
        safe_relative_cache_path(&job.cache_root, &variant.relative_path)
            .is_some_and(|path| reusable_audio_file(&path))
    })
}

fn completed_artifacts_ready(cache_root: &Path, result: &CacheReadyResult) -> bool {
    let Some(video_path) = safe_relative_cache_path(cache_root, &result.video_relative_path) else {
        return false;
    };
    if !nonempty_file(&video_path) || result.audio_variants.is_empty() {
        return false;
    }
    result.audio_variants.iter().all(|variant| {
        variant
            .audio_url
            .strip_prefix("/media/")
            .and_then(|relative| safe_relative_cache_path(cache_root, relative))
            .is_some_and(|path| reusable_audio_file(&path))
    })
}

fn reusable_audio_file(path: &Path) -> bool {
    nonempty_file(path) && !cached_audio_requires_refresh(path)
}

fn safe_relative_cache_path(root: &Path, relative: &str) -> Option<PathBuf> {
    let normalized = relative.trim().replace('\\', "/");
    let path = Path::new(&normalized);
    if normalized.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(root.join(path))
}

fn canonical_directory_within_cache_root(
    cache_root: &Path,
    directory: &Path,
) -> Result<PathBuf, CacheRuntimeError> {
    let canonical_root = cache_root
        .canonicalize()
        .map_err(|error| CacheRuntimeError::new("invalid_cache_path", error.to_string()))?;
    let canonical_directory = directory
        .canonicalize()
        .map_err(|error| CacheRuntimeError::new("invalid_cache_path", error.to_string()))?;
    if !canonical_directory.starts_with(&canonical_root) {
        return Err(CacheRuntimeError::new(
            "invalid_cache_path",
            "cache directory escaped the configured cache root",
        ));
    }
    Ok(canonical_directory)
}

fn create_directory_within_cache_root(
    cache_root: &Path,
    directory: &Path,
) -> Result<(), CacheRuntimeError> {
    let relative = directory.strip_prefix(cache_root).map_err(|_| {
        CacheRuntimeError::new(
            "invalid_cache_path",
            "cache directory is outside the configured cache root",
        )
    })?;
    let mut cursor = cache_root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(component) = component else {
            return Err(CacheRuntimeError::new(
                "invalid_cache_path",
                "cache directory contains an invalid path component",
            ));
        };
        cursor.push(component);
        match fs::symlink_metadata(&cursor) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(CacheRuntimeError::new(
                    "invalid_cache_path",
                    "cache directory contains a symbolic-link ancestor",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(CacheRuntimeError::new(
                    "invalid_cache_path",
                    error.to_string(),
                ));
            }
        }
    }
    fs::create_dir_all(directory)
        .map_err(|error| CacheRuntimeError::new("io", error.to_string()))?;
    canonical_directory_within_cache_root(cache_root, directory).map(|_| ())
}

fn nonempty_file(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

pub(crate) fn excluded_from_cache_usage(directory: &std::ffi::OsStr) -> bool {
    const EXCLUDED_ROOT_DIRS: &[&str] = &[".ear", ".gatcha"];
    EXCLUDED_ROOT_DIRS.iter().any(|&name| directory == name)
}

fn cache_metrics(cache_root: &Path) -> Value {
    let mut item_bytes = serde_json::Map::new();
    let mut total_bytes = 0_u64;
    let mut item_count = 0_u64;
    if let Ok(entries) = fs::read_dir(cache_root) {
        for entry in entries.flatten() {
            if excluded_from_cache_usage(&entry.file_name()) {
                continue;
            }
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let size = directory_size(&path);
            total_bytes = total_bytes.saturating_add(size);
            if size > 0 {
                item_count = item_count.saturating_add(1);
            }
            item_bytes.insert(entry.file_name().to_string_lossy().to_string(), json!(size));
        }
    }
    json!({
        "item_bytes": item_bytes,
        "total_bytes": total_bytes,
        "item_count": item_count,
    })
}

fn directory_size(root: &Path) -> u64 {
    let mut total = 0_u64;
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        let Ok(entries) = fs::read_dir(path) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if let Ok(metadata) = path.metadata() {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    total
}

fn log_title(job: &CacheJobSpec) -> String {
    let title = if job.display_title.trim().is_empty() {
        &job.bvid
    } else {
        &job.display_title
    };
    title
        .chars()
        .take(1000)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub(crate) fn append_log(path: &Path, message: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let local_now = chrono::Local::now();
    let timestamp = local_now.format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{timestamp}] {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_metrics_excludes_ear_and_catalog_storage() {
        let root = std::env::temp_dir().join(format!("ear-metrics-{}", std::process::id()));
        fs::create_dir_all(root.join("artifacts")).unwrap();
        fs::create_dir_all(root.join(".cast")).unwrap();
        fs::write(root.join("artifacts/audio"), b"12345").unwrap();
        fs::write(root.join(".cast/output"), b"678").unwrap();
        let before = cache_metrics(&root);
        fs::create_dir_all(root.join(".gatcha/fixture")).unwrap();
        fs::write(root.join(".gatcha/fixture/snapshot.csv"), b"catalog").unwrap();
        fs::create_dir_all(root.join(".ear/private")).unwrap();
        fs::write(root.join(".ear/private/output"), b"not counted").unwrap();
        assert_eq!(cache_metrics(&root), before);
        assert_eq!(before["total_bytes"], 8);
        assert_eq!(before["item_count"], 2);
        fs::remove_dir_all(root).unwrap();
    }
    use crate::MediaErrorKind;

    thread_local! {
        // Test-only Bilibili acquisition adapter. HTTP transfer, run_track,
        // media I/O, attempt paths and publication checks are real.
        pub(super) static ACQUIRED_PLAYURL: std::cell::RefCell<Option<crate::bilibili_service::BilibiliDashResult>> = const { std::cell::RefCell::new(None) };
        pub(super) static ACQUIRED_STREAM: std::cell::RefCell<Option<BilibiliStream>> = const { std::cell::RefCell::new(None) };
    }

    #[cfg(unix)]
    #[test]
    fn downkyi_retries_a_truncated_media_download_and_publishes_the_second_attempt() {
        use std::os::unix::fs::PermissionsExt;
        let root = publication_root("validation-retry");
        fs::create_dir_all(&root).unwrap();
        crate::media_backend::tests::write_h264_fixture(&root.join("valid.mp4"));
        let executable = root.join("aria2-fixture");
        fs::write(
            &executable,
            r#"#!/usr/bin/env python3
import pathlib,sys
root=pathlib.Path(__file__).parent
count=root/'attempts'
n=int(count.read_text())+1 if count.exists() else 1
count.write_text(str(n))
source=pathlib.Path(sys.argv[sys.argv.index('--input-file')+1]).read_text()
name=next(line.strip()[4:] for line in source.splitlines() if line.strip().startswith('out='))
pathlib.Path(name).write_bytes(b'truncated' if n == 1 else (root/'valid.mp4').read_bytes())
"#,
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let runtime =
            CacheRuntime::new_without_workers(Arc::new(|_, _| panic!("already reserved")));
        let mut spec = job(&root);
        spec.cookie = "SESSDATA=fixture; bili_jct=fixture".into();
        spec.pages[0].duration_seconds = Some(25.0);
        spec.executor = Executor::Downkyi {
            executable: aria2::Executable {
                path: executable,
                version: "fixture".into(),
                connections: 1,
            },
            force_avc: false,
        };
        let reservation = reservation(901);
        let queued = QueuedJob {
            generation: 1,
            cache_attempt_token: reservation.cache_attempt_token,
            reservation,
            spec,
        };
        ACQUIRED_STREAM.with(|s| {
            *s.borrow_mut() = Some(BilibiliStream {
                url: "https://example.test/video".into(),
                backup_urls: vec![],
                codec_id: Some(7),
                codec_name: Some("h264".into()),
                codecs: None,
                mime_type: None,
                width: None,
                height: None,
                quality_id: None,
                bandwidth: None,
                order: None,
            })
        });
        let track = TrackSpec {
            audio_extraction_page: None,
            key: "video".into(),
            label: "video".into(),
            order: 0,
            page: queued.spec.pages[0].clone(),
            kind: ExpectedMediaKind::Video,
        };
        let result = run_track(
            &runtime.shared,
            &queued,
            &track,
            &Arc::new(AtomicBool::new(false)),
        );
        ACQUIRED_STREAM.with(|s| *s.borrow_mut() = None);
        let result = result.unwrap();
        assert_eq!(fs::read_to_string(root.join("attempts")).unwrap(), "2");
        assert!(result.temporary_path.is_file());
        assert_eq!(result.probe.codec(), Some("h264"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires same-build companion and synthetic fixtures; run in a fresh test process"]
    fn live_default_media_through_native_track() {
        use std::io::Read;
        use std::net::TcpListener;
        let fixtures =
            PathBuf::from(std::env::var_os("BILIKARA_LIBAV_FIXTURES").expect("fixtures"));
        let companion =
            PathBuf::from(std::env::var_os("BILIKARA_LIBAV_COMPANION").expect("companion"));
        assert!(companion.is_file());
        let legacy = std::env::var("BILIKARA_MEDIA_BACKEND").as_deref() == Ok("legacy");
        let loads_before = crate::experimental_libav::TEST_LOADS.load(Ordering::Relaxed);
        crate::media_routing::configure(crate::media_routing::Configuration {
            mode: if legacy {
                crate::media_routing::Mode::Legacy
            } else {
                crate::media_routing::Mode::Default
            },
            companion: Some(companion),
        })
        .unwrap();
        let root = publication_root("live-media");
        fs::create_dir_all(&root).unwrap();
        let runtime =
            CacheRuntime::new_without_workers(Arc::new(|_, _| panic!("already reserved")));
        let reservation = reservation(601);
        let mut spec = job(&root);
        spec.pages[0].duration_seconds = Some(1.0);
        let queued = QueuedJob {
            generation: 71,
            cache_attempt_token: reservation.cache_attempt_token,
            reservation: reservation.clone(),
            spec,
        };
        let mut tracks = Vec::new();
        for (name, kind, codec) in [
            ("video.mp4", ExpectedMediaKind::Video, "h264"),
            ("aac.m4a", ExpectedMediaKind::Audio, "aac"),
            ("flac.mp4", ExpectedMediaKind::Audio, "flac"),
        ] {
            let bytes = fs::read(fixtures.join(name)).unwrap();
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/synthetic", server.local_addr().unwrap());
            let transfer = thread::spawn(move || {
                let (mut socket, _) = server.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(30)))
                    .unwrap();
                let mut request = [0; 4096];
                assert!(socket.read(&mut request).unwrap() > 0);
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                )
                .unwrap();
                socket.write_all(&bytes).unwrap();
            });
            ACQUIRED_STREAM.with(|s| {
                *s.borrow_mut() = Some(BilibiliStream {
                    url,
                    backup_urls: vec![],
                    codec_id: None,
                    codec_name: Some(codec.into()),
                    codecs: None,
                    mime_type: None,
                    width: None,
                    height: None,
                    quality_id: None,
                    bandwidth: None,
                    order: None,
                })
            });
            let track = TrackSpec {
                audio_extraction_page: None,
                key: codec.into(),
                label: "synthetic".into(),
                order: 0,
                page: queued.spec.pages[0].clone(),
                kind,
            };
            let result = run_track(
                &runtime.shared,
                &queued,
                &track,
                &Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
            ACQUIRED_STREAM.with(|s| *s.borrow_mut() = None);
            transfer.join().unwrap();
            assert!(result.temporary_path.is_file());
            assert!(
                result.temporary_path.starts_with(
                    root.join(".staging")
                        .join(&reservation.item_incarnation_id)
                        .join(&reservation.artifact_set_id)
                )
            );
            assert_eq!(result.probe.codec(), Some(codec));
            if codec != "aac" {
                tracks.push(result);
            }
        }
        let log = fs::read_to_string(&queued.spec.log_file).unwrap();
        let loads_after = crate::experimental_libav::TEST_LOADS.load(Ordering::Relaxed);
        if legacy {
            assert_eq!(loads_before, loads_after, "legacy must not even load libav");
        } else {
            assert_eq!(loads_after - loads_before, 3);
        }
        let diagnostics: Vec<Value> = log
            .lines()
            .filter_map(|l| l.split_once("media_diagnostic: "))
            .map(|(_, j)| serde_json::from_str(j).unwrap())
            .collect();
        assert_eq!(diagnostics.len(), 3);
        for d in diagnostics {
            assert_eq!(d["backend"], if legacy { "pure_rust" } else { "libav" });
            assert_eq!(d["outcome"], "success");
        }
        let newer = root.join("artifacts/newer/video.mp4");
        fs::create_dir_all(newer.parent().unwrap()).unwrap();
        fs::write(&newer, b"newer competitor").unwrap();
        let error =
            publish_tracks_with_authorizer(&queued.spec, &reservation, tracks, |_, seen| {
                assert_eq!(seen.cache_attempt_token, 601);
                assert_eq!(seen.artifact_set_id, reservation.artifact_set_id);
                Err(CacheRuntimeError::new(
                    "cache_attempt_superseded",
                    "removed or replaced",
                ))
            })
            .unwrap_err();
        assert_eq!(error.kind, "cache_attempt_superseded");
        assert_eq!(fs::read(newer).unwrap(), b"newer competitor");
        assert!(!root.join(&reservation.artifact_relative_directory).exists());
        fs::remove_dir_all(root).unwrap();
    }

    /// Run alone because the same-build companion registration is process-wide.
    /// ffmpeg here only creates synthetic inputs. Product extraction uses the ABI.
    #[test]
    #[ignore = "requires BILIKARA_TEST_LIBAV_COMPANION and a fixture ffmpeg"]
    fn durl_two_page_cache_retries_extracts_and_decodes_both_tracks() {
        use crate::app_state::AppStateRequest;
        use crate::bilibili_service::parse_playurl_payload;
        use std::net::TcpListener;
        let companion = std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").unwrap();
        crate::media_routing::configure(crate::media_routing::Configuration {
            mode: crate::media_routing::Mode::Default,
            companion: Some(companion.into()),
        })
        .unwrap();
        let lib = crate::media_routing::durl_companion().unwrap();
        let root = publication_root("durl");
        fs::create_dir_all(&root).unwrap();
        let fixture = |args: &[&str]| {
            assert!(
                std::process::Command::new("ffmpeg")
                    .current_dir(&root)
                    .args(["-nostdin", "-v", "error", "-y"])
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        fixture(&[
            "-f",
            "lavfi",
            "-i",
            "color=s=64x64:r=10:d=2",
            "-c:v",
            "libx264",
            "-bf",
            "0",
            "video.mp4",
        ]);
        fixture(&[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:a",
            "aac",
            "original.m4a",
        ]);
        fixture(&[
            "-i",
            "video.mp4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:duration=2",
            "-af",
            "volume=0.25",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "off.mp4",
        ]);
        fixture(&["-i", "off.mp4", "-c", "copy", "off.flv"]);
        let cancelled_path = root.join("cancelled.m4a");
        let cancelled = lib.copy_profile(
            &crate::experimental_libav::CopyRemuxRequest {
                source: &root.join("off.flv"),
                destination: &cancelled_path,
                expected_kind: ExpectedMediaKind::Audio,
            },
            crate::experimental_libav::CopyProfile::Durl,
            &AtomicBool::new(true),
        );
        assert!(matches!(
            cancelled,
            Err(crate::experimental_libav::ProbeError::Cancelled)
        ));
        assert!(!cancelled_path.exists());
        let runtime =
            CacheRuntime::new_without_workers(Arc::new(|_, _| panic!("already reserved")));
        for (index, container) in ["mp4", "flv"].into_iter().enumerate() {
            let (mut app, reserved) = crate::cache_application::tests::fixture();
            let reservation: CacheAttemptReservation = serde_json::from_value(reserved).unwrap();
            let mut spec = job(&root);
            spec.item_id.clone_from(&reservation.item_id);
            spec.item_incarnation_id
                .clone_from(&reservation.item_incarnation_id);
            spec.pages[0].label = "original".into();
            spec.pages[0].duration_seconds = Some(2.0);
            spec.pages.push(CachePageSpec {
                page: 2,
                cid: 3,
                label: "off".into(),
                duration_seconds: Some(2.0),
            });
            let queued = QueuedJob {
                generation: 1,
                cache_attempt_token: reservation.cache_attempt_token,
                reservation: reservation.clone(),
                spec,
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let mut results = Vec::new();
            for track in track_specs(&queued.spec).unwrap() {
                let server = TcpListener::bind("127.0.0.1:0").unwrap();
                let url = format!("http://{}/media", server.local_addr().unwrap());
                let data = if track.page.page == 2 {
                    json!({"format":container,"durl":[{"url":url}]})
                } else {
                    json!({"dash":{"video":[{"baseUrl":url,"id":64,"codecid":7}],"audio":[{"baseUrl":url,"id":30280}]}})
                };
                let parsed = parse_playurl_payload(&json!({"code":0,"data":data})).unwrap();
                ACQUIRED_PLAYURL.with(|s| *s.borrow_mut() = Some(parsed));
                let name = [
                    "video.mp4".into(),
                    "original.m4a".into(),
                    format!("off.{container}"),
                ][track.order]
                    .clone();
                let bytes = fs::read(root.join(name)).unwrap();
                let retry = track.page.page == 2 && index == 0;
                let transfer = thread::spawn(move || {
                    for attempt in 0..=usize::from(retry) {
                        let (mut socket, _) = server.accept().unwrap();
                        let mut buf = [0; 4096];
                        assert!(socket.read(&mut buf).unwrap() > 0);
                        if retry && attempt == 0 {
                            write!(socket,"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                            continue;
                        }
                        write!(
                            socket,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        )
                        .unwrap();
                        socket.write_all(&bytes).unwrap();
                    }
                });
                let result = run_track(&runtime.shared, &queued, &track, &cancel).unwrap();
                ACQUIRED_PLAYURL.with(|s| *s.borrow_mut() = None);
                transfer.join().unwrap();
                assert!(matches!(result.probe, TrackValidation::Normalized(_)));
                results.push(result);
            }
            let ready =
                publish_tracks_with_authorizer(&queued.spec, &reservation, results, |_, _| Ok(()))
                    .unwrap();
            assert!(completed_artifacts_ready(&root, &ready));
            assert_eq!(ready.audio_variants.len(), 2);
            assert_eq!(ready.selected_audio_variant_id, ready.audio_variants[0].id);
            let mut event = json!(&ready);
            event["kind"] = json!("ready");
            event["message"] = json!("ready");
            let applied = app.execute(AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id: queued.spec.item_id.clone(),
                cache_attempt_token: reservation.cache_attempt_token,
                event: serde_json::from_value(event).unwrap(),
                now: 2.0,
            });
            assert!(applied.error().is_none(), "{applied:?}");
            let mut generation = applied.snapshot().unwrap().playback_generation;
            let mut levels = Vec::new();
            for (step, index) in [0, 1, 0].into_iter().enumerate() {
                let variant = &ready.audio_variants[index];
                if step > 0 {
                    let switched = app.execute(AppStateRequest::SetAudioVariant {
                        schema_version: 1,
                        item_id: queued.spec.item_id.clone(),
                        expected_item_incarnation_id: reservation.item_incarnation_id.clone(),
                        variant_id: variant.id.clone(),
                        now: 3.0 + step as f64,
                    });
                    assert!(switched.error().is_none(), "{switched:?}");
                    let snapshot = switched.snapshot().unwrap();
                    generation += 1;
                    assert_eq!(snapshot.playback_generation, generation);
                    let program = snapshot.playback_program.as_ref().unwrap();
                    assert_eq!(program.selected_audio_variant_id, variant.id);
                    assert_eq!(
                        program.artifact_set_id.as_ref(),
                        Some(&reservation.artifact_set_id)
                    );
                }
                let path = root.join(variant.audio_url.strip_prefix("/media/").unwrap());
                let measured = lib.integrated_loudness(&path, &cancel).unwrap();
                assert!((measured.duration_seconds - 2.0).abs() < 0.1);
                levels.push(measured.integrated_lufs);
            }
            assert!(levels[0] - levels[1] > 9.0, "{levels:?}");
            assert_eq!(levels[0], levels[2]);
        }
        fs::remove_dir_all(root).unwrap();
    }

    fn reservation(token: u64) -> CacheAttemptReservation {
        let item_incarnation_id = format!("i-{:032x}-{token:016x}", 1_u128);
        let artifact_set_id = format!("a-{:032x}-{token:016x}", 2_u128);
        CacheAttemptReservation {
            cache_attempt_token: token,
            item_id: "song-a".to_owned(),
            artifact_relative_directory: format!(
                "artifacts/{item_incarnation_id}/{artifact_set_id}"
            ),
            item_incarnation_id,
            artifact_set_id,
            refresh: false,
        }
    }

    fn reservation_for(
        token: u64,
        item_id: &str,
        item_incarnation_id: &str,
    ) -> CacheAttemptReservation {
        let mut reservation = reservation(token);
        reservation.item_id = item_id.to_owned();
        reservation.item_incarnation_id = item_incarnation_id.to_owned();
        reservation.artifact_relative_directory = format!(
            "artifacts/{}/{}",
            reservation.item_incarnation_id, reservation.artifact_set_id
        );
        reservation
    }

    fn current_item_incarnations(job: &CacheJobSpec) -> HashMap<String, String> {
        HashMap::from([(job.item_id.clone(), job.item_incarnation_id.clone())])
    }

    fn completed_result(reservation: &CacheAttemptReservation) -> CacheReadyResult {
        CacheReadyResult {
            video_relative_path: format!(
                "{}/video-p1.mp4",
                reservation.artifact_relative_directory
            ),
            video_media_url: format!(
                "/media/{}/video-p1.mp4",
                reservation.artifact_relative_directory
            ),
            audio_variants: vec![ReadyAudioVariant {
                id: "p1_track_1".to_owned(),
                label: "P1".to_owned(),
                page: 1,
                audio_url: format!(
                    "/media/{}/audio-p1.m4a",
                    reservation.artifact_relative_directory
                ),
            }],
            selected_audio_variant_id: "p1_track_1".to_owned(),
            item_incarnation_id: reservation.item_incarnation_id.clone(),
            artifact_set_id: reservation.artifact_set_id.clone(),
            artifact_relative_directory: reservation.artifact_relative_directory.clone(),
        }
    }

    pub(super) fn job(root: &Path) -> CacheJobSpec {
        CacheJobSpec {
            media_source: Default::default(),
            youtube_streams: Default::default(),
            unasked: None,
            executor: Executor::Native,
            display_title: "Fixture song".to_owned(),
            schema_version: 1,
            item_id: "song-a".to_owned(),
            item_incarnation_id: reservation(1).item_incarnation_id,
            bvid: "BV1xx411c7mD".to_owned(),
            aid: 1,
            video_page: 1,
            video_only_page: None,
            pages: vec![CachePageSpec {
                page: 1,
                cid: 2,
                duration_seconds: Some(180.0),
                label: "伴奏".to_owned(),
            }],
            cache_root: root.to_path_buf(),
            log_file: root.join("song-a.log"),
            cookie: String::new(),
            user_agent: default_user_agent(),
            referer: default_referer(),
            timeout_ms: default_timeout_ms(),
            video_quality: "1080P 高清".to_owned(),
            avc_quality_cap: String::new(),
            audio_hires: false,
            selected_audio_variant_id: String::new(),
            reported_ready: false,
            supplement_page: None,
            existing_video_relative_path: String::new(),
            existing_audio_variants: Vec::new(),
        }
    }

    pub(super) fn publication_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-{label}-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn complete_video_shorter_than_page_metadata_normalizes_but_truncation_fails() {
        use mp4::{
            AvcConfig, MediaConfig, Mp4Config, Mp4Sample, Mp4Writer, TrackConfig, TrackType,
        };
        let root = publication_root("unequal-track-durations");
        fs::create_dir_all(&root).unwrap();
        let source = root.join("video.mp4");
        let mut writer = Mp4Writer::write_start(
            fs::File::create(&source).unwrap(),
            &Mp4Config {
                major_brand: "isom".parse().unwrap(),
                minor_version: 512,
                compatible_brands: vec!["isom".parse().unwrap(), "avc1".parse().unwrap()],
                timescale: 1000,
            },
        )
        .unwrap();
        writer
            .add_track(&TrackConfig {
                track_type: TrackType::Video,
                timescale: 1000,
                language: "und".into(),
                media_conf: MediaConfig::AvcConfig(AvcConfig {
                    width: 64,
                    height: 64,
                    seq_param_set: vec![
                        0x67, 0x42, 0xc0, 0x1e, 0xda, 0x02, 0x80, 0xb7, 0xfe, 0x5c, 0x05, 0x05,
                        0x05, 0x02,
                    ],
                    pic_param_set: vec![0x68, 0xce, 0x3c, 0x80],
                }),
            })
            .unwrap();
        writer
            .write_sample(
                1,
                &Mp4Sample {
                    start_time: 0,
                    duration: 241868,
                    rendering_offset: 0,
                    is_sync: true,
                    bytes: vec![0, 0, 0, 2, 0x65, 0].into(),
                },
            )
            .unwrap();
        writer.write_end().unwrap();
        drop(writer.into_writer());
        let mut spec = job(&root);
        spec.pages[0].duration_seconds = Some(247.0);
        let track = track_specs(&spec).unwrap().remove(0);
        let normalized = normalize_track(
            &spec,
            &track,
            &source,
            &root.join("normalized.mp4"),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!((normalized.duration_seconds - 241.868).abs() < 0.001);
        assert_eq!(normalized.sample_count, 1);
        assert_eq!(normalized.sample_bytes, 6);
        assert!(normalized.fast_start);

        let bytes = fs::read(&source).unwrap();
        fs::write(&source, &bytes[..bytes.len() - 32]).unwrap();
        let rejected = root.join("rejected.mp4");
        let error = normalize_track(&spec, &track, &source, &rejected, &AtomicBool::new(false))
            .unwrap_err();
        assert_eq!(error.kind, "invalid_media");
        assert!(!rejected.exists());
        fs::remove_dir_all(root).unwrap();
    }

    fn publication_tracks(
        job: &CacheJobSpec,
        reservation: &CacheAttemptReservation,
    ) -> Vec<TrackResult> {
        let staging = job
            .cache_root
            .join(".staging")
            .join(&reservation.item_incarnation_id)
            .join(&reservation.artifact_set_id);
        fs::create_dir_all(&staging).expect("staging directory");
        track_specs(job)
            .expect("publication track specs")
            .into_iter()
            .map(|spec| {
                let kind = spec.kind;
                let final_name = if kind == ExpectedMediaKind::Video {
                    format!("video-p{}.mp4", spec.page.page)
                } else {
                    format!("audio-p{}.m4a", spec.page.page)
                };
                let track_dir = staging.join(format!("track-{}", spec.order));
                fs::create_dir(&track_dir).expect("track directory");
                let temporary_path = track_dir.join(&final_name);
                fs::write(&temporary_path, format!("fixture-{final_name}")).expect("track fixture");
                let file_bytes = temporary_path.metadata().expect("metadata").len();
                TrackResult {
                    spec,
                    probe: TrackValidation::Normalized(MediaProbe {
                        path: temporary_path.clone(),
                        kind,
                        codec: if kind == ExpectedMediaKind::Video {
                            "h264".to_owned()
                        } else {
                            "aac".to_owned()
                        },
                        duration_seconds: 1.0,
                        sample_count: 1,
                        sample_bytes: file_bytes,
                        file_bytes,
                        fragmented: false,
                        fast_start: true,
                    }),
                    temporary_path,
                    final_name,
                }
            })
            .collect()
    }

    #[test]
    fn audio_supplement_admission_deduplicates_and_rejects_stale_incarnations() {
        let root = publication_root("supplement-admission");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|_, _| {
            panic!("must not reserve a duplicate")
        }));
        let mut spec = job(&root);
        spec.supplement_page = Some(2);
        let r = reservation(1);
        CacheRuntime::submit_locked(
            &mut lock_state(&runtime.shared),
            spec.clone(),
            CacheJobPriority::Supplement,
            true,
            |_, _| Ok(r.clone()),
        )
        .unwrap();
        assert_eq!(
            runtime
                .submit(spec.clone(), CacheJobPriority::Supplement, true)
                .unwrap()
                .cache_attempt_token,
            r.cache_attempt_token
        );
        let mut stale = spec.clone();
        stale.item_incarnation_id = "stale".into();
        assert_eq!(
            runtime
                .submit(stale, CacheJobPriority::Supplement, true)
                .unwrap_err()
                .kind,
            "item_incarnation_mismatch"
        );
        let mut other = spec.clone();
        other.supplement_page = Some(3);
        assert_eq!(
            runtime
                .submit(other, CacheJobPriority::Supplement, true)
                .unwrap_err()
                .kind,
            "audio_supplement_busy"
        );
        let mut result = completed_result(&r);
        result.audio_variants[0].page = 2;
        fs::create_dir_all(root.join(&r.artifact_relative_directory)).unwrap();
        fs::write(root.join(&result.video_relative_path), b"video").unwrap();
        fs::write(
            root.join(
                result.audio_variants[0]
                    .audio_url
                    .strip_prefix("/media/")
                    .unwrap(),
            ),
            b"audio",
        )
        .unwrap();
        {
            let mut state = lock_state(&runtime.shared);
            state.jobs.clear();
            remove_queued_locked(&mut state, &spec.item_id);
            state.completed.insert(
                spec.item_id.clone(),
                CompletedJob {
                    generation: 1,
                    cache_attempt_token: r.cache_attempt_token,
                    reservation: r.clone(),
                    result,
                },
            );
        }
        assert_eq!(
            runtime
                .submit(spec, CacheJobPriority::Supplement, true)
                .unwrap()
                .cache_attempt_token,
            r.cache_attempt_token
        );
        assert!(lock_state(&runtime.shared).supplement_queue.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn audio_supplement_has_an_independent_bounded_worker() {
        let runtime =
            CacheRuntime::new_with_attempt_reserver(Arc::new(|_, _| panic!("no work admitted")))
                .unwrap();
        let names: Vec<_> = runtime
            .workers
            .lock()
            .unwrap()
            .iter()
            .map(|w| w.thread().name().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                "bilikara-cache-primary",
                "bilikara-cache-urgent",
                "bilikara-cache-supplement",
                #[cfg(feature = "native-host")]
                "bilikara-cache-local",
            ]
        );
        let mut queues = RuntimeState::default();
        queue_locked(&mut queues, "ordinary", CacheJobPriority::Normal);
        queue_locked(&mut queues, "manual", CacheJobPriority::Urgent);
        queue_locked(&mut queues, "audio", CacheJobPriority::Supplement);
        assert_eq!(
            queues.supplement_queue.pop_front().as_deref(),
            Some("audio")
        );
        assert_eq!(queues.normal_queue.pop_front().as_deref(), Some("ordinary"));
        assert_eq!(queues.urgent_queue.pop_front().as_deref(), Some("manual"));
        runtime.shutdown();
    }

    #[test]
    #[ignore = "requires BILIKARA_TEST_LIBAV_COMPANION; run separately to isolate media configuration"]
    fn audio_supplement_reuses_validated_passthrough_after_downloader_change() {
        let companion = std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION")
            .expect("set the current native companion path");
        crate::media_routing::configure(crate::media_routing::Configuration {
            mode: Default::default(),
            companion: Some(companion.into()),
        })
        .unwrap();
        let root = publication_root("supplement-passthrough");
        fs::create_dir_all(root.join("existing")).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|_, _| panic!("reserved")));
        for (index, filename, kind) in [
            (0, "video-hevc.mp4", ExpectedMediaKind::Video),
            (1, "audio-eac3.m4a", ExpectedMediaKind::Audio),
            (2, "audio-flac.mp4", ExpectedMediaKind::Audio),
        ] {
            let relative = format!("existing/{filename}");
            fs::copy(fixture.join(filename), root.join(&relative)).unwrap();
            let original = fs::read(root.join(&relative)).unwrap();
            let mut spec = job(&root);
            spec.supplement_page = Some(2);
            assert!(matches!(spec.executor, Executor::Native));
            let reservation = reservation(950 + index);
            fs::create_dir_all(
                root.join(".staging")
                    .join(&reservation.item_incarnation_id)
                    .join(&reservation.artifact_set_id),
            )
            .unwrap();
            let queued = QueuedJob {
                spec,
                generation: 1,
                cache_attempt_token: reservation.cache_attempt_token,
                reservation,
            };
            let track = track_specs(&queued.spec)
                .unwrap()
                .into_iter()
                .find(|t| t.kind == kind)
                .unwrap();
            let result = reuse_track(
                &runtime.shared,
                &queued,
                &track,
                &relative,
                &Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
            assert_eq!(fs::read(result.temporary_path).unwrap(), original);
            assert_eq!(fs::read(root.join(&relative)).unwrap(), original);
            if filename != "audio-flac.mp4" {
                assert!(matches!(result.probe, TrackValidation::Inspected(_)));
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn supplementary_cache_revalidates_native_published_flac_without_a_desktop_companion() {
        let root = publication_root("supplement-native-flac");
        fs::create_dir_all(root.join("existing")).unwrap();
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown/audio-flac.mp4");
        let published = root.join("existing/audio-p1.flac");
        crate::media_backend::normalize_media(&crate::media_backend::MediaNormalizeRequest {
            schema_version: 1,
            source,
            destination: published.clone(),
            expected_kind: ExpectedMediaKind::Audio,
        })
        .unwrap();
        let original = fs::read(&published).unwrap();
        assert_eq!(&original[..4], b"fLaC");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|_, _| panic!("no admission")));
        let mut spec = job(&root);
        spec.supplement_page = Some(2);
        let reservation = reservation(990);
        fs::create_dir_all(
            root.join(".staging")
                .join(&reservation.item_incarnation_id)
                .join(&reservation.artifact_set_id),
        )
        .unwrap();
        let queued = QueuedJob {
            spec,
            generation: 1,
            cache_attempt_token: reservation.cache_attempt_token,
            reservation,
        };
        let track = track_specs(&queued.spec)
            .unwrap()
            .into_iter()
            .find(|t| t.kind == ExpectedMediaKind::Audio)
            .unwrap();
        let result = reuse_track(
            &runtime.shared,
            &queued,
            &track,
            "existing/audio-p1.flac",
            &Arc::new(AtomicBool::new(false)),
        );
        assert!(
            result.is_ok(),
            "a real native publication must be reusable without libav: {:?}",
            result.as_ref().err()
        );
        assert_eq!(fs::read(result.unwrap().temporary_path).unwrap(), original);
        assert_eq!(fs::read(published).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn audio_supplement_reuses_original_bytes_and_downloads_only_the_missing_track() {
        use std::io::Read;
        use std::net::TcpListener;
        let root = publication_root("audio-supplement");
        fs::create_dir_all(root.join("existing")).unwrap();
        crate::media_backend::tests::write_h264_fixture(&root.join("existing/video-p1.mp4"));
        let audio_fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown/audio.m4a");
        fs::copy(&audio_fixture, root.join("existing/audio-p1.m4a")).unwrap();
        fs::copy(&audio_fixture, root.join("fixture-audio.m4a")).unwrap();
        let video = fs::read(root.join("existing/video-p1.mp4")).unwrap();
        let audio = fs::read(root.join("existing/audio-p1.m4a")).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/missing-audio", server.local_addr().unwrap());
        let bytes = fs::read(root.join("fixture-audio.m4a")).unwrap();
        let transfer = thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(socket.read(&mut request).unwrap() > 0);
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            socket.write_all(&bytes).unwrap();
        });
        let mut spec = job(&root);
        spec.supplement_page = Some(2);
        spec.pages[0].label = "原声".into();
        spec.pages.push(CachePageSpec {
            page: 2,
            cid: 3,
            label: "伴奏".into(),
            duration_seconds: None,
        });
        // Reordered non-ASCII labels must not regenerate a cached variant ID.
        spec.pages.reverse();
        spec.selected_audio_variant_id = "legacy-original-voice".into();
        spec.existing_video_relative_path = "existing/video-p1.mp4".into();
        spec.existing_audio_variants = vec![ExistingAudioVariant {
            id: "legacy-original-voice".into(),
            label: "原声（已缓存）".into(),
            page: 1,
            relative_path: "existing/audio-p1.m4a".into(),
        }];
        let reservation = reservation(901);
        let stage = root
            .join(".staging")
            .join(&reservation.item_incarnation_id)
            .join(&reservation.artifact_set_id);
        fs::create_dir_all(&stage).unwrap();
        let queued = QueuedJob {
            spec,
            generation: 1,
            cache_attempt_token: reservation.cache_attempt_token,
            reservation,
        };
        let runtime = CacheRuntime::new_without_workers(Arc::new(|_, _| panic!("reserved")));
        ACQUIRED_STREAM.with(|s| {
            *s.borrow_mut() = Some(BilibiliStream {
                url,
                backup_urls: vec![],
                codec_id: None,
                codec_name: Some("aac".into()),
                codecs: None,
                mime_type: None,
                width: None,
                height: None,
                quality_id: None,
                bandwidth: None,
                order: None,
            })
        });
        let tracks = track_specs(&queued.spec)
            .unwrap()
            .iter()
            .map(|t| {
                run_track(
                    &runtime.shared,
                    &queued,
                    t,
                    &Arc::new(AtomicBool::new(false)),
                )
                .unwrap()
            })
            .collect();
        ACQUIRED_STREAM.with(|s| *s.borrow_mut() = None);
        transfer.join().unwrap();
        let result = publish_tracks_with_authorizer(
            &queued.spec,
            &queued.reservation,
            tracks,
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(result.audio_variants.len(), 2);
        let reused = result.audio_variants.iter().find(|v| v.page == 1).unwrap();
        assert_eq!(reused.id, "legacy-original-voice");
        assert_eq!(reused.label, "原声（已缓存）");
        assert_eq!(result.selected_audio_variant_id, "legacy-original-voice");
        assert_eq!(
            fs::read(root.join(&result.video_relative_path)).unwrap(),
            video
        );
        assert_eq!(
            fs::read(
                root.join(&queued.reservation.artifact_relative_directory)
                    .join("audio-p1.m4a")
            )
            .unwrap(),
            audio
        );
        assert_eq!(fs::read(root.join("existing/video-p1.mp4")).unwrap(), video);
        assert_eq!(fs::read(root.join("existing/audio-p1.m4a")).unwrap(), audio);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn publication_uses_bound_video_audio_without_overriding_explicit_selection() {
        for (selection, video_page, expected) in [
            ("", 2, "p2_on_vocal"),
            ("stale-selection", 2, "p2_on_vocal"),
            ("p1_off_vocal", 2, "p1_off_vocal"),
            ("", 3, "p1_off_vocal"),
        ] {
            let root = publication_root("bound-audio-selection");
            let mut job = job(&root);
            job.video_page = video_page;
            job.pages[0].label = "Off Vocal".to_owned();
            job.pages.push(CachePageSpec {
                page: 2,
                cid: 3,
                duration_seconds: Some(180.0),
                label: "On Vocal".to_owned(),
            });
            job.selected_audio_variant_id = selection.to_owned();
            if video_page == 3 {
                job.video_only_page = Some(CachePageSpec {
                    page: 3,
                    cid: 4,
                    duration_seconds: Some(180.0),
                    label: "video only".to_owned(),
                });
            }
            let reservation = reservation(300);
            let tracks = publication_tracks(&job, &reservation);
            let result = publish_tracks_with_authorizer(&job, &reservation, tracks, |_, _| Ok(()))
                .expect("complete set publication");
            assert_eq!(result.selected_audio_variant_id, expected);
            assert_eq!(result.audio_variants.len(), 2);
            assert_eq!(result.audio_variants[0].page, 1);
            assert_eq!(result.audio_variants[1].page, 2);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn native_publication_atomically_installs_one_complete_immutable_directory() {
        let root = publication_root("atomic-publication");
        let job = job(&root);
        let reservation = reservation(301);
        let tracks = publication_tracks(&job, &reservation);
        let result =
            publish_tracks_with_authorizer(&job, &reservation, tracks, |_item_id, _reservation| {
                Ok(())
            })
            .expect("complete set publication");
        let committed = root.join(&reservation.artifact_relative_directory);
        assert_eq!(
            fs::read(committed.join("video-p1.mp4")).unwrap(),
            b"fixture-video-p1.mp4"
        );
        assert_eq!(
            fs::read(committed.join("audio-p1.m4a")).unwrap(),
            b"fixture-audio-p1.m4a"
        );
        assert_eq!(result.artifact_set_id, reservation.artifact_set_id);
        assert!(
            !root
                .join(".staging")
                .join(&reservation.item_incarnation_id)
                .join(&reservation.artifact_set_id)
                .exists()
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn stale_or_partial_native_publication_never_changes_a_committed_set() {
        let root = publication_root("stale-publication");
        let job = job(&root);
        let old = root.join("artifacts/old-item/old-set");
        fs::create_dir_all(&old).expect("old committed directory");
        fs::write(old.join("video-p1.mp4"), b"old-video").expect("old video");

        let stale = reservation(302);
        let stale_error = publish_tracks_with_authorizer(
            &job,
            &stale,
            publication_tracks(&job, &stale),
            |_item_id, _reservation| {
                Err(CacheRuntimeError::new(
                    "cache_attempt_superseded",
                    "stale attempt",
                ))
            },
        )
        .expect_err("stale publication must fail");
        assert_eq!(stale_error.kind, "cache_attempt_superseded");
        assert!(!root.join(&stale.artifact_relative_directory).exists());
        assert_eq!(fs::read(old.join("video-p1.mp4")).unwrap(), b"old-video");

        let partial = reservation(303);
        let mut partial_tracks = publication_tracks(&job, &partial);
        fs::remove_file(&partial_tracks[1].temporary_path).expect("remove audio fixture");
        let partial_error = publish_tracks_with_authorizer(
            &job,
            &partial,
            std::mem::take(&mut partial_tracks),
            |_item_id, _reservation| Ok(()),
        )
        .expect_err("partial publication must fail");
        assert_eq!(partial_error.kind, "publish");
        assert!(!root.join(&partial.artifact_relative_directory).exists());
        assert_eq!(fs::read(old.join("video-p1.mp4")).unwrap(), b"old-video");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_publication_refuses_an_existing_committed_destination() {
        let root = publication_root("destination-collision");
        let job = job(&root);
        let reservation = reservation(304);
        let committed = root.join(&reservation.artifact_relative_directory);
        fs::create_dir_all(&committed).expect("preexisting destination");
        fs::write(committed.join("marker"), b"existing").expect("collision marker");
        let error = publish_tracks_with_authorizer(
            &job,
            &reservation,
            publication_tracks(&job, &reservation),
            |_item_id, _reservation| Ok(()),
        )
        .expect_err("immutable destination collision must fail");
        assert_eq!(error.kind, "artifact_destination_exists");
        assert_eq!(fs::read(committed.join("marker")).unwrap(), b"existing");
        assert!(!committed.join("video-p1.mp4").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn native_publication_rejects_a_symlinked_committed_ancestor() {
        use std::os::unix::fs::symlink;

        let root = publication_root("symlinked-artifact-root");
        let outside = publication_root("symlinked-artifact-outside");
        fs::create_dir_all(&root).expect("cache root");
        fs::create_dir_all(&outside).expect("outside root");
        symlink(&outside, root.join("artifacts")).expect("artifact root symlink");
        let job = job(&root);
        let reservation = reservation(305);

        let error = publish_tracks_with_authorizer(
            &job,
            &reservation,
            publication_tracks(&job, &reservation),
            |_item_id, _reservation| Ok(()),
        )
        .expect_err("symlinked committed ancestor must fail closed");

        assert_eq!(error.kind, "invalid_cache_path");
        assert!(
            fs::read_dir(&outside)
                .expect("outside listing")
                .next()
                .is_none()
        );
        let _ = fs::remove_file(root.join("artifacts"));
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn validates_job_paths_pages_and_identity() {
        let root = std::env::temp_dir().join("bilikara-cache-runtime-validation");
        let valid = job(&root);
        assert!(validate_job(&valid).is_ok());
        let mut invalid = valid.clone();
        invalid.item_id = "../escape".to_owned();
        assert!(validate_job(&invalid).is_err());
        let mut duplicate = valid;
        duplicate.pages.push(duplicate.pages[0].clone());
        assert!(validate_job(&duplicate).is_err());
    }

    #[test]
    fn queued_bbdown_attempt_keeps_source_and_settings_until_explicit_replacement() {
        let root = publication_root("captured-bbdown");
        let issued = Arc::new(AtomicU64::new(0));
        let runtime = CacheRuntime::new_without_workers(Arc::new(move |id, incarnation| {
            Ok(reservation_for(
                issued.fetch_add(1, Ordering::Relaxed) + 1,
                id,
                incarnation,
            ))
        }));
        let mut selected = job(&root);
        selected.executor = Executor::Bbdown {
            executable: bbdown::Executable::fixture(root.join("BBDown 空")),
            force_avc: true,
        };
        selected.cookie = "synthetic-old-cookie".into();
        selected.audio_hires = true;
        let first = runtime
            .submit(selected, CacheJobPriority::Normal, false)
            .unwrap();
        let observed = runtime
            .submit(job(&root), CacheJobPriority::Normal, false)
            .unwrap();
        assert_eq!(first.cache_attempt_token, observed.cache_attempt_token);
        {
            let state = lock_state(&runtime.shared);
            let captured = &state.jobs["song-a"].spec;
            assert_eq!(captured.executor.source(), "bbdown");
            assert_eq!(captured.executor.attempts(), 1);
            assert!(captured.audio_hires);
            assert_eq!(captured.cookie, "synthetic-old-cookie");
        }
        let replacement = runtime
            .submit(job(&root), CacheJobPriority::Normal, true)
            .unwrap();
        assert_ne!(replacement.cache_attempt_token, first.cache_attempt_token);
        let state = lock_state(&runtime.shared);
        assert_eq!(state.jobs["song-a"].spec.executor.source(), "native");
        assert_eq!(
            state.jobs["song-a"].spec.executor.attempts(),
            TRACK_ATTEMPTS
        );
    }

    #[test]
    fn native_submission_reserves_once_and_carries_the_exact_token() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-reservation-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let issued = Arc::new(AtomicU64::new(40));
        let requested = Arc::new(Mutex::new(Vec::new()));
        let runtime = CacheRuntime::new_without_workers(Arc::new({
            let issued = Arc::clone(&issued);
            let requested = Arc::clone(&requested);
            move |item_id, expected_item_incarnation_id| {
                requested
                    .lock()
                    .expect("reservation request lock")
                    .push(item_id.to_owned());
                Ok(reservation_for(
                    issued.fetch_add(1, Ordering::Relaxed) + 1,
                    item_id,
                    expected_item_incarnation_id,
                ))
            }
        }));

        let first = runtime
            .submit(job(&root), CacheJobPriority::Normal, false)
            .expect("reserve first native attempt");
        let retry = runtime
            .submit(job(&root), CacheJobPriority::Front, true)
            .expect("reserve retry native attempt");

        assert_eq!(first.cache_attempt_token, 41);
        assert_eq!(retry.cache_attempt_token, 42);
        assert!(retry.generation > first.generation);
        assert_eq!(
            *requested.lock().expect("reservation requests"),
            ["song-a", "song-a"]
        );
        let state = lock_state(&runtime.shared);
        let queued = state.jobs.get("song-a").expect("queued retry");
        assert_eq!(queued.cache_attempt_token, retry.cache_attempt_token);
        assert!(state.events.iter().all(|event| {
            event.item_id != "song-a"
                || event.cache_attempt_token == 41
                || event.cache_attempt_token == 42
        }));
        assert_eq!(
            state.events.back().map(|event| event.cache_attempt_token),
            Some(retry.cache_attempt_token)
        );
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mismatched_injected_reservation_changes_no_runtime_state_or_output() {
        let root = publication_root("mismatched-reservation");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|item_id, _expected| {
            Ok(reservation_for(
                90,
                item_id,
                &reservation(2).item_incarnation_id,
            ))
        }));
        let before = runtime.snapshot();

        let error = runtime
            .submit(job(&root), CacheJobPriority::Normal, false)
            .expect_err("mismatched reservation must fail");

        assert_eq!(error.kind, "invalid_cache_attempt_reservation");
        assert_eq!(runtime.snapshot(), before);
        assert!(fs::read_dir(&root).is_ok_and(|mut entries| entries.next().is_none()));
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn same_incarnation_active_and_queued_submissions_deduplicate() {
        let root = publication_root("same-incarnation-dedup");
        let issued = Arc::new(AtomicU64::new(100));
        let issued_for_reserver = Arc::clone(&issued);
        let runtime = CacheRuntime::new_without_workers(Arc::new(move |item_id, incarnation| {
            Ok(reservation_for(
                issued_for_reserver.fetch_add(1, Ordering::Relaxed) + 1,
                item_id,
                incarnation,
            ))
        }));
        let submitted_job = job(&root);
        let queued = runtime
            .submit(submitted_job.clone(), CacheJobPriority::Normal, false)
            .expect("queue first incarnation");
        let queued_duplicate = runtime
            .submit(submitted_job.clone(), CacheJobPriority::Normal, false)
            .expect("deduplicate queued incarnation");
        assert_eq!(
            queued_duplicate.cache_attempt_token,
            queued.cache_attempt_token
        );
        assert_eq!(issued.load(Ordering::Relaxed), 101);

        {
            let mut state = lock_state(&runtime.shared);
            let queued_job = state.jobs["song-a"].clone();
            state.active.insert(
                "song-a".to_owned(),
                ActiveJob {
                    generation: queued_job.generation,
                    cache_attempt_token: queued_job.cache_attempt_token,
                    reservation: queued_job.reservation,
                    cancel: Arc::new(AtomicBool::new(false)),
                    urgent: false,
                },
            );
        }
        let active_duplicate = runtime
            .submit(submitted_job, CacheJobPriority::Normal, false)
            .expect("deduplicate active incarnation");
        assert_eq!(
            active_duplicate.cache_attempt_token,
            queued.cache_attempt_token
        );
        assert_eq!(issued.load(Ordering::Relaxed), 101);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn different_incarnation_replaces_one_queued_job() {
        let root = publication_root("queued-incarnation-replacement");
        let issued = Arc::new(AtomicU64::new(110));
        let issued_for_reserver = Arc::clone(&issued);
        let runtime = CacheRuntime::new_without_workers(Arc::new(move |item_id, incarnation| {
            Ok(reservation_for(
                issued_for_reserver.fetch_add(1, Ordering::Relaxed) + 1,
                item_id,
                incarnation,
            ))
        }));
        let old_job = job(&root);
        let old_attempt = runtime
            .submit(old_job, CacheJobPriority::Normal, false)
            .expect("queue old incarnation");
        let mut new_job = job(&root);
        new_job.item_incarnation_id = reservation(2).item_incarnation_id;

        let new_attempt = runtime
            .submit(new_job.clone(), CacheJobPriority::Normal, false)
            .expect("replace queued incarnation");

        assert_ne!(
            new_attempt.cache_attempt_token,
            old_attempt.cache_attempt_token
        );
        let state = lock_state(&runtime.shared);
        assert_eq!(state.jobs.len(), 1);
        assert_eq!(
            state.normal_queue.iter().collect::<Vec<_>>(),
            [&"song-a".to_owned()]
        );
        let queued = &state.jobs["song-a"];
        assert_eq!(queued.spec.item_incarnation_id, new_job.item_incarnation_id);
        assert_eq!(
            queued.reservation.item_incarnation_id,
            new_job.item_incarnation_id
        );
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn queued_replacement_shadows_cancelled_active_attempt_and_survives_old_settlement() {
        let root = publication_root("active-incarnation-replacement");
        let issued = Arc::new(AtomicU64::new(120));
        let issued_for_reserver = Arc::clone(&issued);
        let old_incarnation = reservation(1).item_incarnation_id;
        let new_incarnation = reservation(2).item_incarnation_id;
        let authoritative_incarnation = Arc::new(Mutex::new(old_incarnation.clone()));
        let authoritative_for_reserver = Arc::clone(&authoritative_incarnation);
        let runtime = CacheRuntime::new_without_workers(Arc::new(move |item_id, incarnation| {
            let authoritative = authoritative_for_reserver
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if authoritative.as_str() != incarnation {
                return Err(CacheRuntimeError::new(
                    "item_incarnation_mismatch",
                    "playlist item incarnation changed before cache reservation",
                ));
            }
            Ok(reservation_for(
                issued_for_reserver.fetch_add(1, Ordering::Relaxed) + 1,
                item_id,
                incarnation,
            ))
        }));
        let old_spec = job(&root);
        runtime
            .submit(old_spec, CacheJobPriority::Normal, false)
            .expect("queue old incarnation");
        let (old_job, old_cancel) = {
            let mut state = lock_state(&runtime.shared);
            let old_job = state.jobs["song-a"].clone();
            let old_cancel = Arc::new(AtomicBool::new(false));
            state.active.insert(
                "song-a".to_owned(),
                ActiveJob {
                    generation: old_job.generation,
                    cache_attempt_token: old_job.cache_attempt_token,
                    reservation: old_job.reservation.clone(),
                    cancel: Arc::clone(&old_cancel),
                    urgent: false,
                },
            );
            (old_job, old_cancel)
        };
        let mut new_job = job(&root);
        new_job.item_incarnation_id = new_incarnation.clone();
        *authoritative_incarnation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = new_incarnation;

        let new_attempt = runtime
            .submit(new_job.clone(), CacheJobPriority::Normal, false)
            .expect("queue new incarnation behind cancelled active job");
        assert!(old_cancel.load(Ordering::Acquire));
        {
            let mut state = lock_state(&runtime.shared);
            let event_count = state.events.len();
            let next_generation = state.next_generation;
            let queued_event = state
                .events
                .back()
                .expect("queued replacement event")
                .clone();
            let queued_before = state.jobs["song-a"].clone();
            drop(state);

            let stale_error = runtime
                .submit(
                    CacheJobSpec {
                        item_incarnation_id: old_incarnation,
                        ..new_job.clone()
                    },
                    CacheJobPriority::Normal,
                    false,
                )
                .expect_err("stale active incarnation must reach AppState precondition");
            assert_eq!(stale_error.kind, "item_incarnation_mismatch");
            let repeated_new = runtime
                .submit(new_job.clone(), CacheJobPriority::Normal, false)
                .expect("new queued incarnation must deduplicate");
            assert_eq!(repeated_new.generation, new_attempt.generation);
            assert_eq!(
                repeated_new.cache_attempt_token,
                new_attempt.cache_attempt_token
            );

            state = lock_state(&runtime.shared);
            assert_eq!(state.events.len(), event_count);
            assert_eq!(state.next_generation, next_generation);
            let queued_event_after = state.events.back().expect("queued replacement event");
            assert_eq!(queued_event_after.sequence, queued_event.sequence);
            assert_eq!(queued_event_after.generation, queued_event.generation);
            assert_eq!(
                queued_event_after.cache_attempt_token,
                queued_event.cache_attempt_token
            );
            assert_eq!(queued_event_after.kind, queued_event.kind);
            assert_eq!(queued_event_after.payload, queued_event.payload);
            assert_eq!(state.jobs["song-a"].generation, queued_before.generation);
            assert_eq!(
                state.jobs["song-a"].cache_attempt_token,
                queued_before.cache_attempt_token
            );
            assert!(old_cancel.load(Ordering::Acquire));
            settle_job_locked(
                &mut state,
                &old_job,
                JobOutcome::Ready(completed_result(&old_job.reservation)),
            );
            assert!(!state.active.contains_key("song-a"));
            assert_eq!(state.jobs["song-a"].generation, new_attempt.generation);
            assert_eq!(
                state.jobs["song-a"].spec.item_incarnation_id,
                new_job.item_incarnation_id
            );
            assert!(!state.completed.contains_key("song-a"));
            assert_eq!(
                state
                    .normal_queue
                    .iter()
                    .filter(|item_id| *item_id == "song-a")
                    .count(),
                1
            );
            assert!(state.events.iter().any(|event| {
                event.kind == "ready"
                    && event.generation == old_job.generation
                    && event.cache_attempt_token == old_job.cache_attempt_token
            }));
            assert!(state.events.iter().any(|event| {
                event.kind == "queued"
                    && event.generation == new_attempt.generation
                    && event.cache_attempt_token == new_attempt.cache_attempt_token
            }));
        }
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_reservation_failure_queues_no_job_and_starts_no_output() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-reservation-failure-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let runtime = CacheRuntime::new_without_workers(Arc::new(|_, _| {
            Err(CacheRuntimeError::new(
                "cache_attempt_token_exhausted",
                "attempt allocator exhausted",
            ))
        }));
        let before = runtime.snapshot();

        let error = runtime
            .submit(job(&root), CacheJobPriority::Normal, false)
            .expect_err("reservation must fail");

        assert_eq!(error.kind, "cache_attempt_token_exhausted");
        assert_eq!(runtime.snapshot(), before);
        assert!(!root.join("song-a").exists());
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn queued_eviction_reuses_the_jobs_attempt_without_terminal_conflict() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-queued-eviction-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let current_job = job(&root);
        let runtime = CacheRuntime::new_without_workers(Arc::new(|item_id, incarnation| {
            Ok(reservation_for(73, item_id, incarnation))
        }));
        let submitted = runtime
            .submit(current_job.clone(), CacheJobPriority::Normal, false)
            .expect("queue native cache job");

        runtime
            .sync(
                &root,
                current_item_incarnations(&current_job),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                "",
            )
            .expect("evict queued job");

        let state = lock_state(&runtime.shared);
        let terminal_events = state
            .events
            .iter()
            .filter(|event| terminal_event(&event.kind))
            .collect::<Vec<_>>();
        assert_eq!(terminal_events.len(), 1);
        assert_eq!(terminal_events[0].kind, "evicted");
        assert_eq!(
            terminal_events[0].cache_attempt_token,
            submitted.cache_attempt_token
        );
        assert!(!state.jobs.contains_key("song-a"));
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    fn thrash_fixture(label: &str) -> (PathBuf, CacheRuntime, CacheJobSpec, CacheJobSpec) {
        let root = publication_root(label);
        let runtime = CacheRuntime::new_without_workers(Arc::new(|item_id, incarnation| {
            Ok(reservation_for(91, item_id, incarnation))
        }));
        let mut failed = job(&root);
        failed.item_id = "song-failed".to_owned();
        failed.log_file = root.join("song-failed.log");
        let mut next = job(&root);
        next.item_id = "song-next".to_owned();
        next.log_file = root.join("song-next.log");
        (root, runtime, failed, next)
    }

    fn thrash_incarnations(jobs: &[&CacheJobSpec]) -> HashMap<String, String> {
        jobs.iter()
            .map(|job| (job.item_id.clone(), job.item_incarnation_id.clone()))
            .collect()
    }

    // The Host tick re-syncs after every cancellation. A failed current item
    // stays first in the window's order but never runs again (failure is
    // terminal until an explicit retry), so nothing restarts for it.
    #[test]
    fn a_failed_current_song_does_not_restart_the_next_one() {
        let (root, runtime, failed, next) = thrash_fixture("preempt-failed-front");
        let incarnations = thrash_incarnations(&[&failed, &next]);
        let order = vec![failed.item_id.clone(), next.item_id.clone()];
        let mut generations = Vec::new();
        for _ in 0..5 {
            // AppState shows the current item as failed: it gets no job.
            let result = runtime
                .sync(
                    &root,
                    incarnations.clone(),
                    order.clone(),
                    vec![next.clone()],
                    order.clone(),
                    &failed.item_id,
                )
                .expect("sync cache window");
            generations.push(
                result["generations"][&next.item_id]
                    .as_u64()
                    .expect("generation"),
            );
        }
        assert!(
            generations.windows(2).all(|pair| pair[0] == pair[1]),
            "next item restarted: {generations:?}"
        );
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // Same, while AppState still shows the failed item as pending: the
    // runtime's terminal failure keeps it from running.
    #[test]
    fn a_current_song_that_failed_in_the_runtime_does_not_restart_the_next_one() {
        let (root, runtime, failed, next) = thrash_fixture("preempt-terminal-front");
        {
            let mut state = lock_state(&runtime.shared);
            state.terminal_events.insert(
                failed.item_id.clone(),
                RuntimeEvent {
                    sequence: 1,
                    generation: 1,
                    cache_attempt_token: 91,
                    item_id: failed.item_id.clone(),
                    kind: "failed".to_owned(),
                    payload: json!({"item_incarnation_id": failed.item_incarnation_id}),
                },
            );
        }
        let incarnations = thrash_incarnations(&[&failed, &next]);
        let order = vec![failed.item_id.clone(), next.item_id.clone()];
        let mut generations = Vec::new();
        for _ in 0..5 {
            let result = runtime
                .sync(
                    &root,
                    incarnations.clone(),
                    order.clone(),
                    vec![failed.clone(), next.clone()],
                    order.clone(),
                    &failed.item_id,
                )
                .expect("sync cache window");
            generations.push(
                result["generations"][&next.item_id]
                    .as_u64()
                    .expect("generation"),
            );
        }
        assert!(
            generations.windows(2).all(|pair| pair[0] == pair[1]),
            "next item restarted: {generations:?}"
        );
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // ---- Host-loop scenarios (115's regression plan) -------------------------
    // `tick` reproduces native_host::cache::tick for these items: plan with the
    // real cache planner (failed items are blocked), give jobs to desired items
    // that are not failed, and sync. `claim_primary` is the primary worker
    // taking its next job; tests settle that job instead of downloading.

    struct TickItem {
        job: CacheJobSpec,
        status: &'static str,
    }

    fn tick_item(root: &Path, id: &str, status: &'static str) -> TickItem {
        let mut spec = job(root);
        spec.item_id = id.to_owned();
        spec.log_file = root.join(format!("{id}.log"));
        TickItem { job: spec, status }
    }

    fn tick(runtime: &CacheRuntime, root: &Path, items: &[&TickItem], max_items: usize) -> Value {
        use bilikara_rust::{CacheItem, CachePlanRequest, plan_cache_window};
        let running: Vec<String> =
            serde_json::from_value(runtime.snapshot()["active_item_ids"].clone())
                .unwrap_or_default();
        let plan = plan_cache_window(CachePlanRequest {
            items: items
                .iter()
                .enumerate()
                .map(|(index, item)| CacheItem {
                    original_index: index,
                    item_id: item.job.item_id.clone(),
                    cache_ready: item.status == "ready",
                    cache_blocked: item.status == "failed",
                })
                .collect(),
            max_items,
            retention_limit: 3,
            active_item_ids: Vec::new(),
            primary_active_item_id: None,
            urgent_item_ids: Vec::new(),
        })
        .expect("plan cache window");
        let jobs = items
            .iter()
            .filter(|item| {
                (plan.desired_ids.contains(&item.job.item_id)
                    || running.contains(&item.job.item_id))
                    && item.status != "failed"
            })
            .map(|item| item.job.clone())
            .collect();
        runtime
            .sync(
                root,
                items
                    .iter()
                    .map(|item| {
                        (
                            item.job.item_id.clone(),
                            item.job.item_incarnation_id.clone(),
                        )
                    })
                    .collect(),
                plan.retained_ids.into_iter().chain(running).collect(),
                jobs,
                plan.pending_order,
                &items[0].job.item_id,
            )
            .expect("sync cache window")
    }

    fn claim_primary(runtime: &CacheRuntime) -> (QueuedJob, Arc<AtomicBool>) {
        let item_id = lock_state(&runtime.shared)
            .normal_queue
            .front()
            .cloned()
            .expect("a queued job");
        claim_item(runtime, &item_id)
    }

    // The primary worker taking one specific queued job (tests only).
    fn claim_item(runtime: &CacheRuntime, item_id: &str) -> (QueuedJob, Arc<AtomicBool>) {
        let mut state = lock_state(&runtime.shared);
        state.normal_queue.retain(|queued| queued != item_id);
        let item_id = item_id.to_owned();
        let job = state.jobs.get(&item_id).cloned().expect("queued job spec");
        state.queued_priorities.remove(&item_id);
        let cancel = Arc::new(AtomicBool::new(false));
        state.active.insert(
            item_id.clone(),
            ActiveJob {
                generation: job.generation,
                cache_attempt_token: job.cache_attempt_token,
                reservation: job.reservation.clone(),
                cancel: Arc::clone(&cancel),
                urgent: false,
            },
        );
        state.primary_active_item_id = Some(item_id);
        (job, cancel)
    }

    // The second worker taking the job that waits for it.
    fn claim_second(runtime: &CacheRuntime) -> (QueuedJob, Arc<AtomicBool>) {
        let mut state = lock_state(&runtime.shared);
        let item_id = state
            .urgent_queue
            .pop_front()
            .expect("a job for the second lane");
        let job = state.jobs.get(&item_id).cloned().expect("queued job spec");
        state.queued_priorities.remove(&item_id);
        let cancel = Arc::new(AtomicBool::new(false));
        state.active.insert(
            item_id.clone(),
            ActiveJob {
                generation: job.generation,
                cache_attempt_token: job.cache_attempt_token,
                reservation: job.reservation.clone(),
                cancel: Arc::clone(&cancel),
                urgent: true,
            },
        );
        state.urgent_active_item_id = Some(item_id);
        (job, cancel)
    }

    // B finished: the Host now reports it ready with its published files.
    fn mark_ready(root: &Path, item: &mut TickItem) {
        let directory = root.join(&item.job.item_id);
        fs::create_dir_all(&directory).expect("create published fixture");
        fs::write(directory.join("video-p1.mp4"), b"video").expect("write video");
        fs::write(directory.join("audio-p1.m4a"), b"audio").expect("write audio");
        item.status = "ready";
        item.job.reported_ready = true;
        item.job.existing_video_relative_path = format!("{}/video-p1.mp4", item.job.item_id);
        item.job.existing_audio_variants = vec![ExistingAudioVariant {
            id: "p1_track_1".to_owned(),
            label: "P1".to_owned(),
            page: 1,
            relative_path: format!("{}/audio-p1.m4a", item.job.item_id),
        }];
    }

    // B downloads across many Host syncs (each 2 s integrity recompute is one
    // more sync), keeps its generation, publishes video and audio, then C
    // starts. With `failed_front` the failed current item A stays first in the
    // queue and is never retried automatically.
    fn running_download_survives_syncs(label: &str, failed_front: bool, with_copy: bool) {
        let root = publication_root(label);
        fs::create_dir_all(&root).expect("create root");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|item_id, incarnation| {
            Ok(reservation_for(97, item_id, incarnation))
        }));
        let a = tick_item(&root, "a-failed", "failed");
        let mut b = tick_item(&root, "b-running", "pending");
        // C: the same BV and cid as B, queued again under another item id.
        let c = tick_item(&root, "c-same-media", "pending");
        fn members<'x>(
            a: &'x TickItem,
            b: &'x TickItem,
            c: &'x TickItem,
            front: bool,
            copy: bool,
        ) -> Vec<&'x TickItem> {
            let mut list = Vec::new();
            if front {
                list.push(a);
            }
            list.push(b);
            if copy {
                list.push(c);
            }
            list
        }
        tick(
            &runtime,
            &root,
            &members(&a, &b, &c, failed_front, with_copy),
            3,
        );
        let (b_job, b_cancel) = claim_primary(&runtime);
        assert_eq!(b_job.spec.item_id, "b-running");
        for _ in 0..6 {
            tick(
                &runtime,
                &root,
                &members(&a, &b, &c, failed_front, with_copy),
                3,
            );
        }
        {
            let state = lock_state(&runtime.shared);
            assert!(
                !b_cancel.load(Ordering::Acquire),
                "B was cancelled during its download"
            );
            assert_eq!(state.active["b-running"].generation, b_job.generation);
            // The worker keeps the claimed job's entry until it settles; a
            // requeue would replace it with a new generation.
            assert!(
                state
                    .jobs
                    .get("b-running")
                    .is_none_or(|queued| queued.generation == b_job.generation),
                "B was requeued under a new generation"
            );
            assert!(
                !state.jobs.contains_key("a-failed") && !state.active.contains_key("a-failed"),
                "A was retried"
            );
            assert!(
                state.cancel_reasons.is_empty(),
                "{:?}",
                state.cancel_reasons
            );
        }
        {
            let mut state = lock_state(&runtime.shared);
            settle_job_locked(
                &mut state,
                &b_job,
                JobOutcome::Ready(completed_result(&b_job.reservation)),
            );
            assert!(state.events.iter().any(|event| event.kind == "ready"
                && event.item_id == "b-running"
                && event.generation == b_job.generation));
        }
        mark_ready(&root, &mut b);
        tick(
            &runtime,
            &root,
            &members(&a, &b, &c, failed_front, with_copy),
            3,
        );
        if with_copy {
            let (next, _) = claim_primary(&runtime);
            assert_eq!(next.spec.item_id, "c-same-media", "C starts after B");
        } else {
            assert!(lock_state(&runtime.shared).normal_queue.is_empty());
        }
        assert!(!lock_state(&runtime.shared).jobs.contains_key("a-failed"));
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_front_item_with_a_copy_lets_the_running_download_finish() {
        running_download_survives_syncs("scenario-abc", true, true);
    }

    #[test]
    fn failed_front_item_lets_the_only_following_download_finish() {
        running_download_survives_syncs("scenario-ab", true, false);
    }

    #[test]
    fn without_the_failed_item_two_copies_download_in_order() {
        running_download_survives_syncs("scenario-bc", false, true);
    }

    #[test]
    fn a_single_download_goes_on() {
        running_download_survives_syncs("scenario-b", false, false);
    }

    fn numbered_runtime(label: &str) -> (PathBuf, CacheRuntime) {
        let root = publication_root(label);
        fs::create_dir_all(&root).expect("create root");
        // Every reservation gets a new token, so an equal token proves that a
        // download was not started again.
        let tokens = Arc::new(AtomicU64::new(102));
        let runtime = CacheRuntime::new_without_workers(Arc::new(move |item_id, incarnation| {
            Ok(reservation_for(
                tokens.fetch_add(1, Ordering::Relaxed),
                item_id,
                incarnation,
            ))
        }));
        (root, runtime)
    }

    // The song that is made current starts at once; the download that already
    // runs keeps its attempt, also when its song falls out of the window.
    #[test]
    fn the_current_song_starts_beside_the_running_download() {
        let (root, runtime) = numbered_runtime("current-beside");
        let [a, b, c, d] = ["a-current", "b-running", "c-waiting", "d-waiting"]
            .map(|id| tick_item(&root, id, "pending"));
        tick(&runtime, &root, &[&b, &c, &d], 3);
        let (b_job, b_cancel) = claim_primary(&runtime);
        for _ in 0..3 {
            tick(&runtime, &root, &[&a, &c, &d, &b], 3);
        }
        {
            let state = lock_state(&runtime.shared);
            assert_eq!(state.urgent_queue, ["a-current"]);
            assert!(!b_cancel.load(Ordering::Acquire), "B was cancelled");
            assert_eq!(
                state.active["b-running"].cache_attempt_token,
                b_job.cache_attempt_token
            );
            assert!(state.cancel_reasons.is_empty());
            assert_eq!(state.normal_queue, ["c-waiting", "d-waiting"]);
        }
        // B is done while A still loads: nothing new shares the line with A.
        let (a_job, _) = claim_second(&runtime);
        settle_cancelled(&runtime, &b_job);
        assert!(current_has_its_own_lane(&lock_state(&runtime.shared)));
        settle_cancelled(&runtime, &a_job);
        assert!(!current_has_its_own_lane(&lock_state(&runtime.shared)));
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // The wait for the current song ends when another song becomes current.
    #[test]
    fn a_former_current_song_does_not_hold_the_others_back() {
        let (root, runtime) = numbered_runtime("former-current");
        let [a, b, c] =
            ["a-current", "b-running", "c-next"].map(|id| tick_item(&root, id, "pending"));
        let mut ready = tick_item(&root, "r-ready", "pending");
        mark_ready(&root, &mut ready);
        tick(&runtime, &root, &[&b], 3);
        claim_primary(&runtime);
        tick(&runtime, &root, &[&a, &b, &c], 3);
        let (a_job, a_cancel) = claim_second(&runtime);
        assert!(current_has_its_own_lane(&lock_state(&runtime.shared)));
        tick(&runtime, &root, &[&ready, &c, &a, &b], 4);
        let state = lock_state(&runtime.shared);
        assert!(!current_has_its_own_lane(&state));
        assert!(!a_cancel.load(Ordering::Acquire));
        assert_eq!(state.active["a-current"].generation, a_job.generation);
        assert_eq!(state.normal_queue, ["c-next"]);
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // With two running, the one that is played later makes room, once, and
    // waits for its turn again.
    #[test]
    fn a_third_current_song_replaces_the_download_that_is_played_later() {
        for ordinary_is_later in [true, false] {
            let (root, runtime) = numbered_runtime(if ordinary_is_later {
                "third-a"
            } else {
                "third-b"
            });
            let [a, b, mut w] =
                ["a-first", "b-running", "w-third"].map(|id| tick_item(&root, id, "pending"));
            w.job.display_title = "PRIVATE-DRIVE-TITLE".into();
            tick(&runtime, &root, &[&b], 3);
            let (_, b_cancel) = claim_primary(&runtime);
            tick(&runtime, &root, &[&a, &b], 3);
            let (_, a_cancel) = claim_second(&runtime);
            let order: [&TickItem; 3] = if ordinary_is_later {
                [&w, &a, &b]
            } else {
                [&w, &b, &a]
            };
            for _ in 0..4 {
                tick(&runtime, &root, &order, 3);
            }
            let state = lock_state(&runtime.shared);
            assert_eq!(b_cancel.load(Ordering::Acquire), ordinary_is_later);
            assert_eq!(a_cancel.load(Ordering::Acquire), !ordinary_is_later);
            assert_eq!(state.cancel_reasons.len(), 1, "{:?}", state.cancel_reasons);
            let yielded = if ordinary_is_later {
                "b-running"
            } else {
                "a-first"
            };
            let event = state
                .events
                .iter()
                .rev()
                .find(|e| e.item_id == yielded && e.kind == "queued")
                .unwrap();
            assert_eq!(event.payload["message"], "等待优先缓存");
            assert!(!event.payload.to_string().contains("PRIVATE-"));
            assert!(
                state
                    .cancel_reasons
                    .values()
                    .all(|reason| reason == CANCEL_PREEMPTED)
            );
            // W takes the place of the one that leaves, which waits behind it.
            if ordinary_is_later {
                assert_eq!(state.normal_queue, ["w-third", "b-running"]);
                assert!(state.urgent_queue.is_empty());
            } else {
                assert_eq!(state.normal_queue, ["a-first"]);
                assert_eq!(state.urgent_queue, ["w-third"]);
            }
            drop(state);
            runtime.shutdown();
            let _ = fs::remove_dir_all(root);
        }
    }

    // Two changes before the second worker woke up: only the last one counts.
    #[test]
    fn a_current_song_that_has_not_started_goes_back_in_line() {
        let (root, runtime) = numbered_runtime("not-started");
        let [a, b, w] =
            ["a-first", "b-running", "w-last"].map(|id| tick_item(&root, id, "pending"));
        tick(&runtime, &root, &[&b], 3);
        let (_, b_cancel) = claim_primary(&runtime);
        tick(&runtime, &root, &[&a, &b], 3);
        tick(&runtime, &root, &[&w, &a, &b], 3);
        let state = lock_state(&runtime.shared);
        assert_eq!(state.urgent_queue, ["w-last"]);
        assert_eq!(state.normal_queue, ["a-first"]);
        assert!(!b_cancel.load(Ordering::Acquire));
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // An explicit retry resubmits the failed current song; it starts beside the
    // running download like any other.
    #[test]
    fn an_explicit_retry_makes_the_failed_item_runnable_again() {
        let (root, runtime) = numbered_runtime("scenario-retry");
        let mut a = tick_item(&root, "a-failed", "failed");
        let b = tick_item(&root, "b-running", "pending");
        tick(&runtime, &root, &[&a, &b], 3);
        let (_, b_cancel) = claim_primary(&runtime);
        tick(&runtime, &root, &[&a, &b], 3);
        let retried = runtime
            .submit(a.job.clone(), CacheJobPriority::Front, true)
            .expect("explicit retry");
        a.status = "pending";
        tick(&runtime, &root, &[&a, &b], 3);
        let state = lock_state(&runtime.shared);
        assert_eq!(state.jobs["a-failed"].generation, retried.generation);
        assert_eq!(state.urgent_queue, ["a-failed"]);
        assert!(!b_cancel.load(Ordering::Acquire));
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // A queued item that leaves the window is still evicted; the running
    // download is untouched.
    #[test]
    fn a_queued_item_outside_the_window_is_evicted_without_touching_the_download() {
        let root = publication_root("scenario-window");
        fs::create_dir_all(&root).expect("create root");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|item_id, incarnation| {
            Ok(reservation_for(100, item_id, incarnation))
        }));
        let a = tick_item(&root, "a-failed", "failed");
        let b = tick_item(&root, "b-running", "pending");
        let c = tick_item(&root, "c-same-media", "pending");
        tick(&runtime, &root, &[&a, &b, &c], 3);
        let (_b_job, b_cancel) = claim_primary(&runtime);
        assert!(
            lock_state(&runtime.shared)
                .jobs
                .contains_key("c-same-media")
        );
        tick(&runtime, &root, &[&a, &b, &c], 2);
        let state = lock_state(&runtime.shared);
        assert!(!state.jobs.contains_key("c-same-media"));
        assert!(
            state
                .events
                .iter()
                .any(|event| event.item_id == "c-same-media"
                    && event.payload["reason"] == "outside cache window")
        );
        assert!(!b_cancel.load(Ordering::Acquire));
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    fn settle_cancelled(runtime: &CacheRuntime, job: &QueuedJob) {
        let mut state = lock_state(&runtime.shared);
        settle_job_locked(&mut state, job, JobOutcome::Cancelled);
    }

    // A front item queued for the urgent worker runs on its own worker:
    // the running download must not be cancelled for it, in this sync or later.
    #[test]
    fn an_urgent_front_item_does_not_cancel_the_running_download() {
        let root = publication_root("urgent-front");
        fs::create_dir_all(&root).expect("create root");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|item_id, incarnation| {
            Ok(reservation_for(104, item_id, incarnation))
        }));
        let a = tick_item(&root, "a-urgent", "pending");
        let b = tick_item(&root, "b-running", "pending");
        tick(&runtime, &root, &[&b], 3);
        let (b_job, b_cancel) = claim_item(&runtime, "b-running");
        runtime
            .submit(a.job.clone(), CacheJobPriority::Urgent, true)
            .expect("urgent retry");
        for _ in 0..3 {
            tick(&runtime, &root, &[&a, &b], 3);
            let state = lock_state(&runtime.shared);
            assert!(state.urgent_queue.iter().any(|id| id == "a-urgent"));
            assert_eq!(state.active["b-running"].generation, b_job.generation);
            assert_eq!(
                state.active["b-running"].cache_attempt_token,
                b_job.cache_attempt_token
            );
        }
        assert!(
            !b_cancel.load(Ordering::Acquire),
            "B was cancelled for an urgent item"
        );
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // A finished and published, but the Host has not projected it yet (still
    // pending): A has no work left, so the running B must not be cancelled.
    #[test]
    fn a_finished_but_unprojected_current_song_changes_nothing() {
        let root = publication_root("unprojected-front");
        fs::create_dir_all(&root).expect("create root");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|item_id, incarnation| {
            Ok(reservation_for(103, item_id, incarnation))
        }));
        let a = tick_item(&root, "a-front", "pending");
        let b = tick_item(&root, "b-running", "pending");
        tick(&runtime, &root, &[&a, &b], 3);
        let (a_job, _) = claim_item(&runtime, "a-front");
        let result = completed_result(&a_job.reservation);
        for relative in [
            result.video_relative_path.clone(),
            result.audio_variants[0]
                .audio_url
                .trim_start_matches("/media/")
                .to_owned(),
        ] {
            let path = root.join(&relative);
            fs::create_dir_all(path.parent().expect("artifact directory"))
                .expect("create artifact directory");
            fs::write(path, b"media").expect("write artifact");
        }
        {
            let mut state = lock_state(&runtime.shared);
            settle_job_locked(&mut state, &a_job, JobOutcome::Ready(result));
        }
        let (b_job, b_cancel) = claim_item(&runtime, "b-running");
        for _ in 0..3 {
            tick(&runtime, &root, &[&a, &b], 3);
        }
        let state = lock_state(&runtime.shared);
        assert!(
            !b_cancel.load(Ordering::Acquire),
            "B was cancelled for a finished item"
        );
        assert_eq!(state.active["b-running"].generation, b_job.generation);
        assert!(state.urgent_queue.is_empty());
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    // The per-item log only carries reasons from the fixed set.
    #[test]
    fn cancellation_reasons_are_logged_from_a_fixed_set() {
        assert_eq!(
            logged_cancel_reason(Some(CANCEL_PREEMPTED)),
            CANCEL_PREEMPTED
        );
        for known in [
            "retry requested",
            "item incarnation replaced",
            "outside cache window",
            "cache stopped",
            "cache cleared",
        ] {
            assert_eq!(logged_cancel_reason(Some(known)), known);
        }
        for free_text in [
            "https://example.invalid/?token=placeholder",
            "user placeholder-name\nsecond line",
            "缓存文件已清空，等待重新缓存",
            "",
        ] {
            assert_eq!(logged_cancel_reason(Some(free_text)), "cache cancelled");
        }
        assert_eq!(logged_cancel_reason(None), "cache cancelled");
    }

    #[test]
    fn variant_ids_match_the_python_compatibility_format() {
        assert_eq!(variant_id(2, "Off Vocal", 0), "p2_off_vocal");
        assert_eq!(variant_id(1, "伴奏", 1), "p1_track_2");
    }

    #[test]
    fn signed_in_media_candidates_never_receive_the_api_cookie() {
        let root = std::env::temp_dir().join("bilikara-cache-authenticated-media");
        let mut signed_in = job(&root);
        signed_in.cookie = "SESSDATA=synthetic".into();
        let stream = BilibiliStream {
            url: "https://upos-edge.bilivideo.com/video.m4s".into(),
            backup_urls: vec!["https://edge.akamaized.net/video.m4s".into()],
            codec_id: None,
            codec_name: None,
            codecs: None,
            mime_type: None,
            width: None,
            height: None,
            quality_id: None,
            bandwidth: None,
            order: None,
        };
        let request = download_request(&signed_in, &stream, root.join("signed-in.m4s")).unwrap();
        assert_eq!(request.candidates.len(), 2);
        for item in request.candidates {
            assert!(
                item.headers
                    .iter()
                    .all(|h| !h.name.eq_ignore_ascii_case("cookie"))
            );
        }
        assert_eq!(signed_in.cookie, "SESSDATA=synthetic");
    }

    #[test]
    fn guest_download_request_omits_cookie_header() {
        let root = std::env::temp_dir().join("bilikara-cache-runtime-guest-headers");
        let guest_job = job(&root);
        let stream = BilibiliStream {
            url: "https://media.example/video.m4s".to_owned(),
            backup_urls: vec!["https://backup.example/video.m4s".to_owned()],
            codec_id: Some(7),
            codec_name: Some("avc".to_owned()),
            codecs: Some("avc1.640028".to_owned()),
            mime_type: Some("video/mp4".to_owned()),
            width: Some(1280),
            height: Some(720),
            quality_id: Some(64),
            bandwidth: Some(1_000_000),
            order: None,
        };
        let request = download_request(&guest_job, &stream, root.join("guest.m4s"))
            .expect("guest download request");
        assert_eq!(request.candidates.len(), 2);
        assert!(request.candidates.iter().all(|candidate| {
            candidate
                .headers
                .iter()
                .all(|header| !header.name.eq_ignore_ascii_case("cookie"))
        }));
    }

    #[test]
    fn native_host_media_candidates_keep_the_desktop_compatible_web_headers() {
        let root = std::env::temp_dir().join("bilikara-native-web-profile");
        let mut native_job = job(&root);
        native_job.user_agent = crate::native_video::USER_AGENT.to_owned();
        let stream = BilibiliStream {
            url: "https://media.example/audio.m4s".into(),
            backup_urls: vec!["https://backup.example/audio.m4s".into()],
            codec_id: None,
            codec_name: None,
            codecs: Some("mp4a.40.2".into()),
            mime_type: Some("audio/mp4".into()),
            width: None,
            height: None,
            quality_id: Some(30280),
            bandwidth: Some(207072),
            order: None,
        };
        let request = download_request(&native_job, &stream, root.join("audio.m4s")).unwrap();
        assert_eq!(request.candidates.len(), 2);
        for candidate in request.candidates {
            let header = |name: &str| {
                candidate
                    .headers
                    .iter()
                    .find(|header| header.name.eq_ignore_ascii_case(name))
                    .map(|header| header.value.as_str())
            };
            assert_eq!(
                header("user-agent"),
                Some(concat!(
                    "Mozilla/5.0 (X11; Linux x86_64) ",
                    "AppleWebKit/537.36 (KHTML, like Gecko) ",
                    "Chrome/123.0.0.0 Safari/537.36"
                ))
            );
            assert_eq!(header("referer"), Some("https://www.bilibili.com/"));
            assert_eq!(header("origin"), Some("https://www.bilibili.com"));
            assert_eq!(header("cookie"), None);
        }
    }

    #[test]
    fn guest_quality_uses_best_available_lower_avc_stream() {
        let root = std::env::temp_dir().join("bilikara-cache-runtime-guest-quality");
        let mut guest_job = job(&root);
        guest_job.video_quality = "1080P 高清".to_owned();
        let stream = |quality_id, bandwidth| BilibiliStream {
            url: format!("https://media.example/{quality_id}.m4s"),
            backup_urls: Vec::new(),
            codec_id: Some(7),
            codec_name: Some("avc".to_owned()),
            codecs: Some("avc1.640028".to_owned()),
            mime_type: Some("video/mp4".to_owned()),
            width: Some(1280),
            height: Some(720),
            quality_id: Some(quality_id),
            bandwidth: Some(bandwidth),
            order: None,
        };
        let selected = select_video(&[stream(32, 500_000), stream(64, 1_000_000)], &guest_job)
            .expect("guest stream selection");
        assert_eq!(selected.quality_id, Some(64));
    }

    #[test]
    fn download_storage_failure_stops_track_retries() {
        let track = TrackSpec {
            audio_extraction_page: None,
            key: "audio-p1".to_owned(),
            label: "audio P1".to_owned(),
            order: 0,
            page: CachePageSpec {
                page: 1,
                cid: 456,
                duration_seconds: Some(120.0),
                label: "P1".to_owned(),
            },
            kind: ExpectedMediaKind::Audio,
        };
        let error = cache_download_error(
            &track,
            DownloadError {
                kind: DownloadErrorKind::Io,
                message:
                    "failed to publish completed download (io_kind=PermissionDenied, os_error=13)"
                        .to_owned(),
                candidate_index: Some(0),
                http_status: None,
            },
        );
        assert_eq!(error.kind, "storage");
        assert!(error.message.contains("os_error=13"));
        assert!(is_terminal_track_error(&error));
        // Keep the existing media-input I/O taxonomy independent of failed
        // writes/publishes in the downloader; do not change backend fallback.
        assert!(!is_terminal_track_error(&CacheRuntimeError::new(
            "io",
            "media read failed"
        )));
        assert!(!is_terminal_track_error(&CacheRuntimeError::new(
            "network", "reset"
        )));
    }

    #[test]
    fn terminal_track_errors_are_distinct_from_transient_failures() {
        let track = TrackSpec {
            audio_extraction_page: None,
            key: "video-p1".to_owned(),
            label: "video P1".to_owned(),
            order: 0,
            page: CachePageSpec {
                page: 1,
                cid: 456,
                duration_seconds: Some(120.0),
                label: "P1".to_owned(),
            },
            kind: ExpectedMediaKind::Video,
        };
        let authentication = cache_download_error(
            &track,
            DownloadError {
                kind: DownloadErrorKind::HttpStatus,
                message: "HTTP 401".to_owned(),
                candidate_index: Some(0),
                http_status: Some(401),
            },
        );
        let forbidden = cache_download_error(
            &track,
            DownloadError {
                kind: DownloadErrorKind::HttpStatus,
                message: "HTTP 403".to_owned(),
                candidate_index: Some(0),
                http_status: Some(403),
            },
        );
        let unknown_api = CacheRuntimeError::new("api", "unknown API error");
        let transient = CacheRuntimeError::new("network", "connection reset");
        let incomplete = CacheRuntimeError::new("length_mismatch", "short body");
        let unsupported = CacheRuntimeError::new("unsupported_codec", "codec rejected");

        assert_eq!(authentication.kind, "authentication");
        assert!(authentication.message.contains("invalid or expired"));
        assert_eq!(forbidden.kind, "forbidden");
        assert!(forbidden.message.contains("media access was forbidden"));
        assert!(is_terminal_track_error(&authentication));
        assert!(is_terminal_track_error(&forbidden));
        assert!(is_terminal_track_error(&unsupported));
        assert!(!is_terminal_track_error(&unknown_api));
        assert!(!is_terminal_track_error(&transient));
        assert!(!is_terminal_track_error(&incomplete));
        // Cancellation is settled before the media taxonomy is ever consulted,
        // so it must keep its own kind and stay out of the retry decision.
        let cancelled = cache_download_error(
            &track,
            DownloadError {
                kind: DownloadErrorKind::Cancelled,
                message: "cache cancelled".to_owned(),
                candidate_index: None,
                http_status: None,
            },
        );
        assert_eq!(cancelled.kind, "cancelled");
        assert!(
            !MEDIA_ERROR_KINDS
                .iter()
                .any(|(_, wire, _, _)| *wire == cancelled.kind)
        );
    }

    /// Every media error kind, with the wire name it crosses the FFI boundary
    /// as, whether it stops the track attempt, and whether a different backend
    /// may be offered the same input. The last two are independent: a contract
    /// violation stops the attempt exactly as an unsupported codec does, yet
    /// only the codec may be handed on.
    const MEDIA_ERROR_KINDS: [(MediaErrorKind, &str, bool, bool); 8] = [
        (
            MediaErrorKind::InvalidRequest,
            "invalid_request",
            true,
            false,
        ),
        (MediaErrorKind::SourceMissing, "source_missing", true, false),
        (
            MediaErrorKind::DestinationExists,
            "destination_exists",
            true,
            false,
        ),
        (
            MediaErrorKind::UnsupportedCodec,
            "unsupported_codec",
            true,
            true,
        ),
        (
            MediaErrorKind::UnsupportedContainerLayout,
            "unsupported_container_layout",
            true,
            true,
        ),
        (
            MediaErrorKind::MediaContractViolation,
            "media_contract_violation",
            true,
            false,
        ),
        (MediaErrorKind::InvalidMedia, "invalid_media", false, false),
        (MediaErrorKind::Io, "io", false, false),
    ];

    #[test]
    fn a_song_that_was_not_asked_about_is_asked_once_before_its_tracks() {
        use crate::refused_content::{KIND, refusal};
        use bilikara_rust::refused_content::RefusedContent;
        let mut spec = job(Path::new("unused"));
        refuse_marked(&spec, || panic!("this run admitted the song itself")).unwrap();
        spec.unasked = Some(Arc::new(Mutex::new(true)));
        // The tracks run in threads of their own with copies of the job.
        let other = spec.clone();
        let offline = || {
            Err(crate::bilibili_service::BilibiliServiceError {
                kind: "network".into(),
                message: "offline".into(),
                status_code: None,
                api_code: None,
            })
        };
        let error = refuse_marked(&spec, offline).unwrap_err();
        assert!(!is_terminal_track_error(&error), "{error:?}");
        let error = refuse_marked(&other, || Err(refusal(RefusedContent::Licensed))).unwrap_err();
        assert_eq!(error.kind, KIND);
        assert!(is_terminal_track_error(&error));
        refuse_marked(&spec, || Ok(())).unwrap();
        refuse_marked(&other, || panic!("asked twice")).unwrap();
    }

    #[test]
    fn every_media_error_kind_fixes_its_retry_and_fallback_decision() {
        for (kind, wire, terminal, fallback) in MEDIA_ERROR_KINDS {
            // The name the runtime routes on must be the name Python reads off
            // the media FFI response, or the two consumers would diverge.
            assert_eq!(media_error_kind(kind), wire, "{kind:?}");
            assert_eq!(
                serde_json::to_value(kind).expect("serialize media error kind"),
                json!(wire),
                "{kind:?}"
            );

            let error = CacheRuntimeError::new(media_error_kind(kind), "media failure");
            assert_eq!(is_terminal_track_error(&error), terminal, "{kind:?}");
            assert_eq!(kind.allows_backend_fallback(), fallback, "{kind:?}");

            // Downloading again and handing the same bytes to another backend
            // are mutually exclusive answers, never both.
            assert!(!fallback || terminal, "{kind:?}");
        }

        // Only genuinely recoverable failures may spend another download, and
        // only capability limits may spend another backend.
        let retryable: Vec<&str> = MEDIA_ERROR_KINDS
            .iter()
            .filter(|(_, _, terminal, _)| !terminal)
            .map(|(_, wire, _, _)| *wire)
            .collect();
        assert_eq!(retryable, vec!["invalid_media", "io"]);
        let eligible: Vec<&str> = MEDIA_ERROR_KINDS
            .iter()
            .filter(|(kind, _, _, _)| kind.allows_backend_fallback())
            .map(|(_, wire, _, _)| *wire)
            .collect();
        assert_eq!(
            eligible,
            vec!["unsupported_codec", "unsupported_container_layout"]
        );
    }

    #[test]
    fn sync_keeps_complete_reported_cache_out_of_the_worker_queue() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-ready-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let item_dir = root.join("song-a");
        fs::create_dir_all(&item_dir).expect("create cache fixture");
        fs::write(item_dir.join("video-p1.mp4"), b"video").expect("write video fixture");
        fs::write(item_dir.join("audio-p1.m4a"), b"audio").expect("write audio fixture");
        let mut ready_job = job(&root);
        ready_job.reported_ready = true;
        ready_job.existing_video_relative_path = "song-a/video-p1.mp4".to_owned();
        ready_job.existing_audio_variants = vec![ExistingAudioVariant {
            id: "p1_track_1".to_owned(),
            label: "P1".to_owned(),
            page: 1,
            relative_path: "song-a/audio-p1.m4a".to_owned(),
        }];
        let current_item_incarnations = current_item_incarnations(&ready_job);
        let runtime = CacheRuntime::new().expect("start cache runtime");

        let result = runtime
            .sync(
                &root,
                current_item_incarnations,
                vec!["song-a".to_owned()],
                vec![ready_job],
                Vec::new(),
                "",
            )
            .expect("sync ready cache");

        assert_eq!(result["generations"], json!({}));
        assert_eq!(result["snapshot"]["pending_ids"], json!([]));
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sync_does_not_readmit_a_failure_before_host_event_projection() {
        let root = publication_root("failed-before-projection");
        fs::create_dir_all(&root).unwrap();
        let reserved = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&reserved);
        let runtime = CacheRuntime::new_without_workers(Arc::new(move |id, incarnation| {
            let token = counter.fetch_add(1, Ordering::Relaxed) + 1;
            Ok(reservation_for(token, id, incarnation))
        }));
        let spec = job(&root);
        let first = runtime
            .submit(spec.clone(), CacheJobPriority::Normal, false)
            .unwrap();
        {
            let mut state = lock_state(&runtime.shared);
            let queued = state.jobs[&spec.item_id].clone();
            remove_queued_locked(&mut state, &spec.item_id);
            settle_job_locked(
                &mut state,
                &queued,
                JobOutcome::Failed(CacheRuntimeError::new("subprocess", "fixture exit 7")),
            );
        }
        // The pump read a pending/downloading projection before the worker's
        // failure. Sync must not interpret that stale job as another admission.
        for _ in 0..3 {
            let result = runtime
                .sync(
                    &root,
                    current_item_incarnations(&spec),
                    vec![spec.item_id.clone()],
                    vec![spec.clone()],
                    vec![spec.item_id.clone()],
                    "",
                )
                .unwrap();
            assert_eq!(
                reserved.load(Ordering::Relaxed),
                1,
                "automatic Sync re-admitted a terminal failed attempt"
            );
            assert_eq!(result["generations"], json!({}));
            assert_eq!(result["snapshot"]["pending_ids"], json!([]));
        }
        let retry = runtime
            .submit(spec.clone(), CacheJobPriority::Urgent, true)
            .unwrap();
        assert!(retry.generation > first.generation);
        assert_eq!(
            reserved.load(Ordering::Relaxed),
            2,
            "explicit retry remains allowed"
        );
        let coalesced = runtime
            .sync(
                &root,
                current_item_incarnations(&spec),
                vec![spec.item_id.clone()],
                vec![spec.clone()],
                vec![spec.item_id.clone()],
                "",
            )
            .unwrap();
        assert_eq!(coalesced["generations"][&spec.item_id], retry.generation);
        assert_eq!(reserved.load(Ordering::Relaxed), 2);
        {
            let mut state = lock_state(&runtime.shared);
            let queued = state.jobs[&spec.item_id].clone();
            remove_queued_locked(&mut state, &spec.item_id);
            settle_job_locked(
                &mut state,
                &queued,
                JobOutcome::Failed(CacheRuntimeError::new("subprocess", "fixture exit 7")),
            );
        }
        let mut replacement = spec.clone();
        replacement.item_incarnation_id = reservation(99).item_incarnation_id;
        let result = runtime
            .sync(
                &root,
                current_item_incarnations(&replacement),
                vec![spec.item_id.clone()],
                vec![replacement],
                vec![spec.item_id.clone()],
                "",
            )
            .unwrap();
        assert_eq!(
            reserved.load(Ordering::Relaxed),
            3,
            "reusing an item ID does not inherit its old incarnation's failure"
        );
        assert!(result["generations"][&spec.item_id].as_u64().unwrap() > retry.generation);
        runtime.shutdown();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sync_does_not_resubmit_published_cache_before_ready_event_projection() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-completed-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let completed_reservation = reservation(70);
        let item_dir = root.join(&completed_reservation.artifact_relative_directory);
        fs::create_dir_all(&item_dir).expect("create cache fixture");
        fs::write(item_dir.join("video-p1.mp4"), b"video").expect("write video fixture");
        fs::write(item_dir.join("audio-p1.m4a"), b"audio").expect("write audio fixture");
        let runtime = CacheRuntime::new_without_workers(Arc::new(|_, _| {
            Err(CacheRuntimeError::new(
                "unexpected_reservation",
                "same-incarnation completed reuse reserved a new attempt",
            ))
        }));
        {
            let mut state = lock_state(&runtime.shared);
            state.next_generation = 7;
            state.completed.insert(
                "song-a".to_owned(),
                CompletedJob {
                    generation: 7,
                    cache_attempt_token: 70,
                    reservation: completed_reservation.clone(),
                    result: completed_result(&completed_reservation),
                },
            );
        }

        let mut current_job = job(&root);
        current_job.item_incarnation_id = completed_reservation.item_incarnation_id.clone();

        let result = runtime
            .sync(
                &root,
                current_item_incarnations(&current_job),
                vec!["song-a".to_owned()],
                vec![current_job.clone()],
                vec!["song-a".to_owned()],
                "",
            )
            .expect("sync stale host state");

        assert_eq!(result["generations"], json!({}));
        assert_eq!(result["snapshot"]["pending_ids"], json!([]));
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sync_queues_new_incarnation_when_old_completed_files_still_exist() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-reused-item-id-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let old_reservation = reservation(70);
        let new_reservation = reservation(71);
        let old_item_dir = root.join(&old_reservation.artifact_relative_directory);
        fs::create_dir_all(&old_item_dir).expect("create old completed fixture");
        fs::write(old_item_dir.join("video-p1.mp4"), b"old-video")
            .expect("write old video fixture");
        fs::write(old_item_dir.join("audio-p1.m4a"), b"old-audio")
            .expect("write old audio fixture");
        let reserved = Arc::new(AtomicU64::new(0));
        let reserved_for_attempt = Arc::clone(&reserved);
        let next_reservation = new_reservation.clone();
        let runtime = CacheRuntime::new_without_workers(Arc::new(move |item_id, expected| {
            assert_eq!(item_id, "song-a");
            assert_eq!(expected, next_reservation.item_incarnation_id);
            reserved_for_attempt.fetch_add(1, Ordering::Relaxed);
            Ok(next_reservation.clone())
        }));
        {
            let mut state = lock_state(&runtime.shared);
            state.next_generation = 7;
            let old_result = completed_result(&old_reservation);
            state.completed.insert(
                "song-a".to_owned(),
                CompletedJob {
                    generation: 7,
                    cache_attempt_token: old_reservation.cache_attempt_token,
                    reservation: old_reservation.clone(),
                    result: old_result.clone(),
                },
            );
            push_event_locked(
                &mut state,
                7,
                old_reservation.cache_attempt_token,
                "song-a",
                "ready",
                serde_json::to_value(old_result).expect("serialize old ready result"),
            );
        }
        let mut replacement_job = job(&root);
        replacement_job.item_incarnation_id = new_reservation.item_incarnation_id.clone();

        let result = runtime
            .sync(
                &root,
                current_item_incarnations(&replacement_job),
                vec!["song-a".to_owned()],
                vec![replacement_job.clone()],
                vec!["song-a".to_owned()],
                "",
            )
            .expect("sync replacement incarnation");

        assert_eq!(reserved.load(Ordering::Relaxed), 1);
        assert_eq!(result["generations"]["song-a"], json!(8));
        assert_eq!(
            result["cache_attempt_tokens"]["song-a"],
            json!(new_reservation.cache_attempt_token)
        );
        assert_eq!(result["snapshot"]["pending_ids"], json!(["song-a"]));
        assert_eq!(result["snapshot"]["terminal_events"], json!([]));
        assert_eq!(
            fs::read(old_item_dir.join("video-p1.mp4")).expect("read retained old video"),
            b"old-video"
        );
        let state = lock_state(&runtime.shared);
        assert!(!state.completed.contains_key("song-a"));
        let queued = state.jobs.get("song-a").expect("new incarnation queued");
        assert_eq!(
            queued.reservation.item_incarnation_id,
            new_reservation.item_incarnation_id
        );
        assert_eq!(
            queued.cache_attempt_token,
            new_reservation.cache_attempt_token
        );
        assert!(
            state.events.iter().any(|event| {
                event.kind == "ready"
                    && event.generation == 7
                    && event.cache_attempt_token == old_reservation.cache_attempt_token
            }),
            "old terminal evidence must remain distinguishable as stale"
        );
        assert!(
            state.events.iter().any(|event| {
                event.kind == "queued"
                    && event.generation == 8
                    && event.cache_attempt_token == new_reservation.cache_attempt_token
            }),
            "new incarnation must own the queued attempt"
        );
        drop(state);
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn sync_never_retires_artifacts_without_a_safe_process_boundary() {
        let root = std::env::temp_dir().join(format!(
            "bilikara-cache-runtime-active-orphan-{}-{}",
            std::process::id(),
            ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let item_dir = root.join("song-a");
        fs::create_dir_all(&item_dir).expect("create active cache fixture");
        fs::write(item_dir.join("worker-owned.tmp"), b"active").expect("write active fixture");
        let runtime = CacheRuntime::new().expect("start cache runtime");
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut state = lock_state(&runtime.shared);
            state.active.insert(
                "song-a".to_owned(),
                ActiveJob {
                    generation: 1,
                    cache_attempt_token: 10,
                    reservation: reservation(10),
                    cancel: Arc::clone(&cancel),
                    urgent: false,
                },
            );
            state.primary_active_item_id = Some("song-a".to_owned());
        }

        runtime
            .sync(
                &root,
                HashMap::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                "",
            )
            .expect("sync active orphan");

        assert!(cancel.load(Ordering::Acquire));
        assert!(item_dir.exists());
        {
            let mut state = lock_state(&runtime.shared);
            state.active.remove("song-a");
            state.primary_active_item_id = None;
        }
        runtime
            .sync(
                &root,
                HashMap::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                "",
            )
            .expect("sync after worker completion");
        assert!(item_dir.exists());
        runtime.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn application_recovers_overflow_once_and_has_one_host_owner() {
        use crate::cache_application::{HostContract, tests::fixture};
        let (mut app, reservation) = fixture();
        let token = reservation["cache_attempt_token"].as_u64().unwrap();
        let runtime = CacheRuntime::new_without_workers(Arc::new(|_, _| panic!("no admission")));
        {
            let mut state = lock_state(&runtime.shared);
            push_event_locked(
                &mut state,
                1,
                token,
                "song",
                "failed",
                json!({"message":"fixture failure"}),
            );
            for _ in 0..MAX_EVENTS {
                push_event_locked(
                    &mut state,
                    1,
                    token,
                    "song",
                    "progress",
                    json!({"track":{"key":"v"}}),
                );
            }
        }
        let contract = HostContract::Default { max_cache_items: 1 };
        let first = runtime
            .process_events_with(contract, 1, |service, events, now| {
                Ok(service.apply(&mut app, events, contract, now))
            })
            .unwrap();
        assert_eq!(
            first
                .effects
                .observation
                .unwrap()
                .snapshot()
                .unwrap()
                .current_item
                .as_ref()
                .unwrap()
                .cache_status,
            "failed"
        );
        assert_eq!(first.snapshot["event_count"], MAX_EVENTS - 1);
        assert!(first.snapshot.get("terminal_events").is_none());
        let second = runtime
            .process_events_with(contract, 128, |service, events, now| {
                Ok(service.apply(&mut app, events, contract, now))
            })
            .unwrap();
        let wire = serde_json::to_value(second).unwrap();
        assert_eq!(wire["effects"]["observation"]["committed"], false);
        assert_eq!(wire["effects"]["settlements"], json!([]));
        let conflict = runtime.process_events_with(HostContract::Native, 128, |_, _, _| {
            panic!("second owner must not drain")
        });
        assert_eq!(conflict.err().unwrap().kind, "event_owner");
        runtime.shutdown();
        assert!(lock_state(&runtime.shared).stopping);
        // A final observation after workers join cannot reopen the terminal attempt.
        let final_batch = runtime
            .process_events_with(contract, 128, |service, events, now| {
                Ok(service.apply(&mut app, events, contract, now))
            })
            .unwrap();
        assert_eq!(
            final_batch
                .effects
                .observation
                .unwrap()
                .snapshot()
                .unwrap()
                .current_item
                .as_ref()
                .unwrap()
                .cache_status,
            "failed"
        );
    }

    #[test]
    fn terminal_event_remains_recoverable_after_progress_overflow() {
        let runtime = CacheRuntime::new().expect("start cache runtime");
        {
            let mut state = lock_state(&runtime.shared);
            push_event_locked(
                &mut state,
                1,
                10,
                "song-a",
                "ready",
                json!({
                    "video_relative_path": "song-a/video-p1.mp4",
                    "video_media_url": "/media/song-a/video-p1.mp4",
                    "audio_variants": [{
                        "id": "p1_track_1",
                        "label": "P1",
                        "page": 1,
                        "audio_url": "/media/song-a/audio-p1.m4a"
                    }],
                    "selected_audio_variant_id": "p1_track_1"
                }),
            );
            for index in 0..MAX_EVENTS {
                push_event_locked(
                    &mut state,
                    2,
                    20,
                    "song-b",
                    "progress",
                    json!({"track": {"key": "video-p1", "current_bytes": index}}),
                );
            }
        }

        let drained = runtime.drain_events(MAX_DRAIN_EVENTS);
        assert!(
            drained["events"]
                .as_array()
                .is_some_and(|events| events.iter().all(|event| event["item_id"] != "song-a"))
        );
        let recovered = drained["snapshot"]["terminal_events"]
            .as_array()
            .expect("terminal recovery snapshot");
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0]["item_id"], "song-a");
        assert_eq!(recovered[0]["kind"], "ready");
        assert_eq!(
            recovered[0]["payload"]["selected_audio_variant_id"],
            "p1_track_1"
        );
        runtime.shutdown();
    }

    #[test]
    fn command_wire_is_strict_and_flattened() {
        let command: CacheRuntimeCommand = serde_json::from_value(json!({
            "command": "snapshot"
        }))
        .expect("snapshot command");
        assert!(matches!(command, CacheRuntimeCommand::Snapshot {}));
        assert!(
            serde_json::from_value::<CacheRuntimeCommand>(json!({
                "command": "snapshot",
                "unknown": true
            }))
            .is_err()
        );
    }
}
#[cfg(test)]
mod youtube_tests {
    use super::tests::{job, publication_root};
    use super::*;
    #[test]
    fn youtube_cache_headers_never_forward_bilibili_credentials() {
        let root = publication_root("youtube-headers");
        let mut spec = job(&root);
        spec.media_source = bilikara_rust::media_source::MediaSource::YouTube {
            video_id: "YE7VzlLtp-4".into(),
        };
        spec.bvid.clear();
        spec.aid = 0;
        spec.pages[0].cid = 0;
        let _ = spec.youtube_streams.set(Ok(crate::youtube::Streams {
            video_url: "https://rr1.googlevideo.com/videoplayback?test=video".into(),
            audio_url: "https://rr1.googlevideo.com/videoplayback?test=audio".into(),
        }));
        assert!(validate_job_fields(&spec).is_ok());
        spec.cookie = "SESSDATA=must-not-leak".into();
        assert!(validate_job_fields(&spec).is_err());
        let stream = BilibiliStream {
            url: "https://rr1.googlevideo.com/videoplayback".into(),
            backup_urls: vec![],
            codec_id: None,
            codec_name: None,
            codecs: None,
            mime_type: None,
            width: None,
            height: None,
            quality_id: None,
            bandwidth: None,
            order: None,
        };
        let request = download_request(&spec, &stream, root.join("video.mp4")).unwrap();
        assert!(
            request.candidates[0]
                .headers
                .iter()
                .all(|h| h.name != "Cookie")
        );
        assert_eq!(
            request.candidates[0]
                .headers
                .iter()
                .find(|h| h.name == "Origin")
                .unwrap()
                .value,
            "https://www.youtube.com"
        );
        assert!(is_terminal_track_error(&CacheRuntimeError::new(
            "youtube_unavailable",
            "login required"
        )));
        assert!(is_terminal_track_error(&CacheRuntimeError::new(
            "youtube_signature",
            "unsupported player"
        )));
    }

    #[test]
    #[ignore = "Downloads public CC Big Buck Bunny tracks and validates the native playback artifacts"]
    fn youtube_live_native_download_and_normalize() {
        let root = publication_root("youtube-live");
        fs::create_dir_all(&root).unwrap();
        let mut spec = job(&root);
        spec.media_source = bilikara_rust::media_source::MediaSource::YouTube {
            video_id: "YE7VzlLtp-4".into(),
        };
        spec.bvid.clear();
        spec.aid = 0;
        spec.pages[0].cid = 0;
        spec.pages[0].duration_seconds = Some(597.0);
        spec.video_quality = "360P 流畅".into();
        spec.user_agent = crate::youtube::USER_AGENT.into();
        spec.referer = "https://www.youtube.com/".into();
        let cancel = Arc::new(AtomicBool::new(false));
        let tracks = track_specs(&spec).unwrap();
        for track in tracks {
            let stream = resolve_track_stream_controlled(&spec, &track, &cancel).unwrap();
            let raw = root.join(format!("{:?}.raw", track.kind));
            let output = root.join(format!("{:?}.mp4", track.kind));
            let request = download_request(&spec, &stream.stream, raw.clone()).unwrap();
            let result = download_to_path(&request, |_| true).unwrap();
            let probe = normalize_track(&spec, &track, &raw, &output, &cancel).unwrap();
            assert!(probe.duration_seconds > 590.0);
            assert!(result.bytes_written > 1000);
            eprintln!(
                "{:?}: {} bytes, {:?} seconds",
                track.kind, result.bytes_written, probe.duration_seconds
            );
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
