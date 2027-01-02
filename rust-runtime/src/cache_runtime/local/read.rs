// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The reader owns the borrowed descriptor, never AppState or publication.
//! Dropping the channel at shutdown only revokes delivery. No blocked syscall
//! can be joined by the Host, and a late reader merely drops its own stage.
use super::*;
use crate::experimental_libav::local_video::{
    LocalError, LocalInput, LocalProgress, ProgressSnapshot, SplitRequest,
};
use crate::native_host::local_source::departures;
use crate::native_host::local_video::pace::{Original, Pace};
use bilikara_rust::{
    DefaultAudioTrack,
    local_cache::{Budget, split_percent},
};
use std::sync::mpsc::{self, RecvTimeoutError};

static READS: readers::Budget = readers::Budget::new();
static STAGES: Mutex<Vec<StageLease>> = Mutex::new(Vec::new());
const INTERVAL: Duration = Duration::from_millis(200);
const POLL: Duration = Duration::from_millis(40);
const CANCEL_GRACE: Duration = Duration::from_secs(2);
/// Pages offer a retry after five seconds without a sign of life.
const WAITING: Duration = Duration::from_secs(2);

struct Stage {
    key: (String, String),
    path: PathBuf,
}

struct StageLease {
    key: (String, String),
    stalled_source: Option<String>,
}

pub(crate) fn staging_in_use(incarnation: &str, artifact: &str) -> bool {
    STAGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|lease| lease.key.0 == incarnation && lease.key.1 == artifact)
}

pub(super) fn stalled(spec: &CacheJobSpec) -> bool {
    let Ok(source) = id(&spec.media_source) else {
        return false;
    };
    STAGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|lease| {
            lease
                .stalled_source
                .as_deref()
                .is_some_and(|file| file == source || lease.key.0 == spec.item_incarnation_id)
        })
}

impl Stage {
    fn create(job: &QueuedJob) -> Result<Self, Reason> {
        let root = job.spec.cache_root.canonicalize().map_err(Reason::write)?;
        let key = (
            job.reservation.item_incarnation_id.clone(),
            job.reservation.artifact_set_id.clone(),
        );
        let parent = root.join(".staging").join(&key.0);
        create_directory_within_cache_root(&root, &parent).map_err(|_| Reason::WriteFailed)?;
        if parent.canonicalize().map_err(Reason::write)? != parent {
            return Err(Reason::WriteFailed);
        }
        let path = parent.join(&key.1);
        fs::create_dir(&path).map_err(Reason::write)?;
        STAGES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(StageLease {
                key: key.clone(),
                stalled_source: None,
            });
        Ok(Self { key, path })
    }

    fn stalled(&self, source: &str) {
        let mut stages = STAGES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(lease) = stages.iter_mut().find(|lease| lease.key == self.key) {
            lease.stalled_source = Some(source.to_owned());
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // The companion's StagedTracks owns every created file, including
        // identity checks. Never recursively remove unexpected neighbours.
        // There is exactly one set directory for this lease. A failed
        // reopen or deletion leaves it nonempty. Count once per set, never
        // for an occupied shared parent. Startup recovery can retry after
        // the lease below is gone.
        let _removed = fs::remove_dir(&self.path);
        #[cfg(windows)]
        if _removed.is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound) {
            readers::cleanup_failed();
        }
        if let Some(parent) = self.path.parent() {
            let _ = fs::remove_dir(parent);
        }
        let mut stages = STAGES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(idx) = stages.iter().position(|lease| lease.key == self.key) else {
            return;
        };
        let stalled = stages.swap_remove(idx).stalled_source.is_some();
        drop(stages);
        if stalled {
            // Queue::next checks STAGES under the runtime lock. Release
            // STAGES first, then synchronize with its condvar wait. A Host
            // may have restarted while we were blocked. Never start one.
            let shared = runtime_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|runtime| runtime.shared.clone());
            if let Some(shared) = shared {
                let _guard = lock_state(&shared);
                shared.wake.notify_all();
            }
        }
    }
}

fn log(path: &Path) -> Result<File, Reason> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(Reason::write)?;
    if !single_file(&file) {
        return Err(Reason::WriteFailed);
    }
    Ok(file)
}

fn space(root: &Path, budget: Option<Budget>) -> Result<(), Reason> {
    #[cfg(test)]
    fixture::check(
        root,
        if budget.is_some() {
            fixture::Point::Admission
        } else {
            fixture::Point::Writing
        },
    )?;
    let other = inspect_state(|app| app.local_pending_writes())?;
    let required = match budget {
        Some(b) => b.required(other),
        None => Budget::floor(other),
    }
    .ok_or(Reason::SpaceUnknown)?;
    let available = fs2::available_space(root).map_err(|_| Reason::SpaceUnknown)?;
    if available < required {
        Err(Reason::NoSpace)
    } else {
        Ok(())
    }
}

fn admit(root: &Path, budget: Budget) -> Result<(), Reason> {
    let result = space(root, Some(budget));
    if result == Err(Reason::NoSpace) {
        let _ = crate::app_state::artifact_lifetime::collect_artifacts(None);
        return space(root, Some(budget));
    }
    result
}

enum Report {
    Planned(Vec<Value>, Budget),
    /// And whether the App left the screen on the way.
    Finished(Result<Box<group::Verified>, Reason>, bool),
}

struct Request {
    input: Input,
    stage: Arc<Stage>,
    reservation: CacheAttemptReservation,
    preference: DefaultAudioTrack,
    progress: Arc<LocalProgress>,
    proceed: mpsc::Receiver<()>,
    reports: mpsc::SyncSender<Report>,
    background: bool,
    promote: Arc<AtomicBool>,
    pace: Arc<Pace>,
}

impl Request {
    fn run(self, cancel: &AtomicBool) {
        let begun = departures();
        let result = self.read(cancel).map(Box::new);
        let left = departures() != begun;
        let _ = self.reports.send(Report::Finished(result, left));
    }

    fn read(&self, cancel: &AtomicBool) -> Result<group::Verified, Reason> {
        #[cfg(test)]
        fixture::check(&self.stage.path, fixture::Point::BeforePriority)?;
        let restore = self.background.then(priority::lower);
        #[cfg(test)]
        fixture::check(&self.stage.path, fixture::Point::PrioritySet)?;
        // Do not share the request's channel receiver with the I/O callback.
        let promote = &self.promote;
        #[cfg(test)]
        let path = &self.stage.path;
        let before_read = || {
            #[cfg(test)]
            let _ = fixture::check(path, fixture::Point::Read);
            if promote.load(Ordering::Acquire)
                && promote.swap(false, Ordering::AcqRel)
                && let Some(restore) = &restore
            {
                restore();
                #[cfg(test)]
                let _ = fixture::check(path, fixture::Point::Promoted);
            }
        };
        let original = Original::new(&self.input, &self.pace, cancel, &before_read);
        original.turn(|_| Ok(()))?;
        let native_input = || LocalInput::reads(&original, original.length());
        let result = (|| {
            #[cfg(test)]
            fixture::check(&self.stage.path, fixture::Point::Open)?;
            let probe = media::load().ok_or(Reason::MissingComponent)?;
            let source = probe
                .probe_local_video(native_input(), cancel, &LocalProgress::default())
                .map_err(media::error)?;
            let plan = group::Plan::new(&source, self.input.length())?;
            self.reports
                .send(Report::Planned(plan.tracks(), plan.budget))
                .map_err(|_| Reason::Forbidden)?;
            self.proceed.recv().map_err(|_| Reason::Forbidden)?;
            #[cfg(test)]
            fixture::check(&self.stage.path, fixture::Point::Split)?;
            // The same thread opens and writes staging files, and later
            // assembles the group. Promotion may arrive between source reads.
            before_read();
            #[cfg(test)]
            fixture::check(path, fixture::Point::Splitting)?;
            let audio = plan.audio_indices();
            let request = SplitRequest::new(
                Some(plan.video_index()),
                &audio,
                &self.stage.path,
                plan.budget.max_bytes,
            );
            let tracks = probe
                .split_matching_video(
                    native_input(),
                    &request,
                    cancel,
                    &self.progress,
                    Some(&source),
                )
                .map_err(|failure| {
                    if failure.error == LocalError::SizeLimit {
                        Reason::NoSpace
                    } else {
                        media::error(failure.error)
                    }
                })?
                .ok_or(Reason::SourceChanged)?;
            #[cfg(test)]
            fixture::check(&self.stage.path, fixture::Point::Verify)?;
            before_read();
            #[cfg(test)]
            fixture::check(path, fixture::Point::Verifying)?;
            plan.verify(
                tracks,
                &self.stage.path,
                &self.reservation,
                self.input.revision(),
                self.preference,
            )
        })();
        if cancel.load(Ordering::Acquire) {
            return Err(Reason::Forbidden);
        }
        #[cfg(test)]
        if result.is_ok() {
            fixture::check(&self.stage.path, fixture::Point::Publish)?;
        }
        // Assembly can take time on a slow volume. Check both the original
        // handle and the grant after the last staging operation, while a
        // blocked source is still isolated behind the cancellable reader.
        if cancel.load(Ordering::Acquire) || self.input.revoked.load(Ordering::Acquire) {
            return Err(Reason::Forbidden);
        }
        if let Some(reason) = original.refused() {
            return Err(reason);
        }
        original.recheck()?;
        result
    }
}

fn event(shared: &SharedRuntime, job: &QueuedJob, kind: &str, payload: Value) {
    let mut state = lock_state(shared);
    if !state.stopping
        && state
            .jobs
            .get(&job.spec.item_id)
            .is_some_and(|j| j.generation == job.generation)
    {
        push_event_locked(
            &mut state,
            job.generation,
            job.cache_attempt_token,
            &job.spec.item_id,
            kind,
            payload,
        );
    }
}

struct Sampler {
    counts: ProgressSnapshot,
    next: Instant,
    length: u64,
    sent: Instant,
}

impl Sampler {
    fn sample(&mut self, now: Instant, p: ProgressSnapshot) -> Option<Value> {
        if now < self.next || p == self.counts {
            return None;
        }
        self.next = now + INTERVAL;
        self.sent = now;
        self.counts = p;
        Some(json!({
            "bytes_read":p.bytes_read.saturating_add(p.staging_bytes_read),
            "bytes_written":p.bytes_written,
            "packets":p.packets,
            "percent":split_percent(p.split_bytes_read, self.length),
        }))
    }

    /// A split that waits for its turn is not a stalled one.
    fn waiting(&mut self, now: Instant) -> Option<Value> {
        (now.saturating_duration_since(self.sent) >= WAITING).then(|| {
            self.sent = now;
            json!({"waiting":true})
        })
    }
}

pub(super) fn split(
    shared: &SharedRuntime,
    job: &QueuedJob,
    cancel: &AtomicBool,
) -> Result<CacheReadyResult, Reason> {
    validate(&job.spec)?;
    let (input, preference, prefetch) = inspect_state(|app| {
        Ok((
            authorize(app, job)?,
            app.local_selection_preference(),
            app.current_cache_item_id() != Some(&job.spec.item_id),
        ))
    })?;
    if stalled(&job.spec) {
        // A demotion between selection and authorization makes the old
        // window stale. Let the Host re-plan instead of failing a prefetch.
        return Err(if prefetch {
            Reason::Forbidden
        } else {
            Reason::ReadTimeout
        });
    }
    let mut log = log(&job.spec.log_file)?;
    writeln!(log, "local_split probe").map_err(Reason::write)?;
    let stage = Arc::new(Stage::create(job)?);
    let (reports, rx) = mpsc::sync_channel(1);
    let (proceed, ready) = mpsc::sync_channel(1);
    let progress = Arc::new(LocalProgress::default());
    let revoked = input.revoked.clone();
    let promote = Arc::<AtomicBool>::default();
    let mut background = prefetch && !lock_state(shared).local.normal_priority(&job.spec.item_id);
    let pace = Arc::<Pace>::default();
    lock_state(shared).local.pace(&job.spec.item_id, &pace);
    let length = input.length();
    let request = Request {
        input,
        preference,
        background,
        promote: promote.clone(),
        pace: pace.clone(),
        stage: stage.clone(),
        reservation: job.reservation.clone(),
        progress: progress.clone(),
        proceed: ready,
        reports,
    };
    let reader = READS.spawn_holding("local-video-split", stage.clone(), move |flag| {
        request.run(&flag)
    })?;
    let mut proceed = Some(proceed);
    let root = &job.spec.cache_root;
    let mut sampler = Sampler {
        counts: ProgressSnapshot::default(),
        next: Instant::now(),
        length,
        sent: Instant::now(),
    };
    let mut failure = None;
    let mut check_at = None;
    let verified = loop {
        let state = lock_state(shared);
        if state.stopping {
            // Explicit ordering: no delivery after shutdown, even if the
            // reader wakes during CancelSynchronousIo.
            drop(state);
            drop(rx);
            stage.stalled(id(&job.spec.media_source)?);
            return Err(Reason::Forbidden);
        }
        let promote_reader = background && state.local.normal_priority(&job.spec.item_id);
        state.local.pace(&job.spec.item_id, &pace);
        drop(state);
        if promote_reader {
            background = false;
            promote.store(true, Ordering::Release);
            #[cfg(test)]
            fixture::check(&stage.path, fixture::Point::PromotionRequested)?;
        }
        if revoked.load(Ordering::Acquire) {
            failure = Some(Reason::PermissionLost);
        }
        if cancel.load(Ordering::Acquire) || failure.is_some() {
            // Revoke delivery first. A late reader holds its own permit and
            // stage until it returns, even across an in-process restart.
            drop(rx);
            drop(proceed);
            reader.cancel();
            let deadline = Instant::now() + CANCEL_GRACE;
            while !reader.finished() && Instant::now() < deadline && !lock_state(shared).stopping {
                thread::sleep(POLL);
            }
            if !reader.finished() {
                stage.stalled(id(&job.spec.media_source)?);
            }
            return Err(failure.unwrap_or(Reason::Forbidden));
        }
        match rx.recv_timeout(POLL) {
            Ok(Report::Planned(tracks, budget)) => {
                let plan = admit(root, budget)
                    .and_then(|_| inspect_state(|app| authorize(app, job)).map(|_| ()));
                if let Err(reason) = plan {
                    failure = Some(reason);
                    continue;
                }
                if cancel.load(Ordering::Acquire) {
                    continue;
                }
                let _ = writeln!(log, "local_split tracks={}", tracks.len());
                event(
                    shared,
                    job,
                    "started",
                    json!({"source":"local_split","tracks":tracks}),
                );
                check_at = Some(Instant::now() + INTERVAL);
                let _ = proceed.take().expect("one plan").send(());
            }
            Ok(Report::Finished(result, left)) => {
                if revoked.load(Ordering::Acquire) {
                    return Err(Reason::PermissionLost);
                }
                if cancel.load(Ordering::Acquire) {
                    return Err(Reason::Forbidden);
                }
                if left
                    && matches!(&result, Err(e) if !matches!(e, Reason::WriteFailed | Reason::NoSpace))
                {
                    Queue::again(&mut lock_state(shared), job);
                    return Err(Reason::Forbidden);
                }
                // Also check short splits and writes which failed before a poll.
                if result.is_ok() || matches!(result, Err(Reason::WriteFailed)) {
                    space(root, None)?;
                }
                break *result?;
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(failure.unwrap_or(Reason::BackendFailure));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if check_at.is_some_and(|at| Instant::now() >= at) {
            let now = Instant::now();
            check_at = Some(now + INTERVAL);
            if let Err(reason) = space(root, None) {
                failure = Some(reason);
                continue;
            }
            let sample = sampler.sample(now, progress.snapshot());
            let quiet = || pace.held().then(|| sampler.waiting(now)).flatten();
            if let Some(payload) = sample.or_else(quiet) {
                event(shared, job, "local_activity", payload);
            }
        }
    };
    authorize_cache_publication_for_runtime(&job.spec.item_id, &job.reservation)
        .map_err(|_| Reason::Forbidden)?;
    inspect_state(|app| {
        if revoked.load(Ordering::Acquire) {
            return Err(Reason::PermissionLost);
        }
        authorize(app, job)?;
        app.publish_local_group(
            &job.reservation,
            &verified.complete,
            verified.metadata,
            cancel,
        )
    })?;
    let _ = writeln!(log, "local_split complete");
    #[cfg(test)]
    fixture::check(&stage.path, fixture::Point::Published)?;
    Ok(verified.result)
}

#[test]
fn a_split_without_a_known_length_reports_activity_without_a_percentage() {
    let start = Instant::now();
    let mut samples = Sampler {
        counts: ProgressSnapshot::default(),
        next: start,
        length: 0,
        sent: start,
    };
    let activity = samples
        .sample(
            start,
            ProgressSnapshot {
                bytes_read: 1024,
                split_bytes_read: 1024,
                ..ProgressSnapshot::default()
            },
        )
        .unwrap();
    assert_eq!(activity["bytes_read"], 1024);
    assert!(activity["percent"].is_null(), "{activity}");
}

#[test]
fn many_thousand_packet_updates_sample_the_whole_group_and_leave_the_network_events_intact() {
    let start = Instant::now();
    let mut samples = Sampler {
        counts: ProgressSnapshot::default(),
        next: start + INTERVAL,
        length: 40_000,
        sent: start,
    };
    let mut state = RuntimeState::default();
    push_event_locked(
        &mut state,
        1,
        1,
        "local",
        "started",
        json!({"source":"local_split","tracks":[{"key":"video-p1"},{"key":"audio-p3"}]}),
    );
    for i in 1..=10_000 {
        let p = ProgressSnapshot {
            bytes_read: i * 3,
            split_bytes_read: i,
            bytes_written: i * 2,
            staging_bytes_read: i,
            packets: i,
        };
        if let Some(payload) = samples.sample(start + Duration::from_millis(i), p) {
            push_event_locked(&mut state, 1, 1, "local", "local_activity", payload);
        }
        if i % 100 == 0 {
            push_event_locked(
                &mut state,
                2,
                2,
                "network",
                "progress",
                json!({"track":{"key":"audio-p1","current_bytes":i}}),
            );
        }
    }
    assert!(
        samples
            .sample(start + Duration::from_secs(11), samples.counts)
            .is_none()
    );
    push_event_locked(&mut state, 1, 1, "local", "ready", json!({}));
    assert_eq!(state.events.len(), 152);
    assert_eq!(state.events.front().unwrap().kind, "started");
    assert_eq!(state.events.back().unwrap().kind, "ready");
    let local: Vec<_> = state
        .events
        .iter()
        .filter(|e| e.kind == "local_activity")
        .collect();
    assert_eq!(local.len(), 50);
    assert_eq!(
        local.last().unwrap().payload,
        json!({"bytes_read":40000,"bytes_written":20000,"packets":10000,"percent":25})
    );
    assert_eq!(
        state
            .events
            .iter()
            .filter(|e| e.item_id == "network")
            .count(),
        100
    );
}
