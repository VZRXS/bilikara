// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The local executor is created only by the native Host. Wire requests use
//! the ordinary network executor and cannot supply a read grant or a path.
use super::*;
use crate::app_state::AppState;
use crate::native_host::local_video::{
    Reason,
    input::{Input, Revision},
    media, readers,
};
use bilikara_rust::media_source::LOCAL_HOST;

#[cfg(test)]
pub(crate) mod fixture;
mod group;
mod priority;
mod queue;
mod read;
#[cfg(test)]
mod tests;

pub(crate) use crate::native_host::local_video::input::single_file;
pub(crate) use group::LocalArtifact;
pub(super) use queue::Queue;
pub(crate) use queue::{Window, clear_before, update};
pub(crate) use read::staging_in_use;

pub(crate) fn error(reason: Reason) -> CacheRuntimeError {
    CacheRuntimeError::new(reason.code(), reason.code())
}

fn id(source: &MediaSource) -> Result<&str, Reason> {
    match source {
        MediaSource::Local { file_id, device_id } if device_id == LOCAL_HOST => Ok(file_id),
        _ => Err(Reason::LocalMissing),
    }
}

pub(crate) fn job(
    item: &crate::PlaylistItem,
    revision: Revision,
    root: &Path,
    log_file: PathBuf,
) -> Result<CacheJobSpec, Reason> {
    id(&item.media_source)?;
    let spec = CacheJobSpec {
        schema_version: 1,
        executor: Executor::LocalSplit(revision),
        media_source: item.media_source.clone(),
        item_id: item.id.clone(),
        item_incarnation_id: item.item_incarnation_id.clone(),
        cache_root: root.into(),
        log_file,
        display_title: String::new(),
        supplement_page: None,
        video_only_page: None,
        youtube_streams: Default::default(),
        bvid: String::new(),
        aid: 0,
        video_page: 0,
        pages: Vec::new(),
        cookie: String::new(),
        user_agent: String::new(),
        referer: String::new(),
        timeout_ms: 0,
        video_quality: String::new(),
        avc_quality_cap: String::new(),
        audio_hires: false,
        selected_audio_variant_id: String::new(),
        reported_ready: false,
        existing_video_relative_path: String::new(),
        existing_audio_variants: Vec::new(),
        // Only a Bilibili song is asked about before its download.
        unasked: None,
    };
    validate(&spec)?;
    Ok(spec)
}

pub(super) fn validate(job: &CacheJobSpec) -> Result<(), Reason> {
    #[cfg(test)]
    fixture::check(&job.cache_root, fixture::Point::Validate)?;
    id(&job.media_source)?;
    if !job.executor.local()
        || job.schema_version != 1
        || !valid_item_id(&job.item_id)
        || !crate::app_state::valid_authoritative_identity(&job.item_incarnation_id, 'i')
        || !job.cache_root.is_absolute()
        || !job.log_file.is_absolute()
        || !job
            .log_file
            .ends_with(Path::new("local_split").join(format!("{}.log", job.item_id)))
        || !job.display_title.is_empty()
        || !job.bvid.is_empty()
        || job.aid != 0
        || job.video_page != 0
        || job.video_only_page.is_some()
        || job.supplement_page.is_some()
        || !job.pages.is_empty()
        || !job.cookie.is_empty()
        || job.youtube_streams.get().is_some()
        || !job.user_agent.is_empty()
        || !job.referer.is_empty()
        || job.timeout_ms != 0
        || !job.video_quality.is_empty()
        || !job.avc_quality_cap.is_empty()
        || job.audio_hires
        || job.reported_ready
        || !job.selected_audio_variant_id.is_empty()
        || !job.existing_video_relative_path.is_empty()
        || !job.existing_audio_variants.is_empty()
    {
        return Err(Reason::InvalidRequest);
    }
    Ok(())
}

pub(super) fn input(app: &mut AppState, job: &CacheJobSpec) -> Result<Input, Reason> {
    let Executor::LocalSplit(revision) = job.executor else {
        return Err(Reason::MissingComponent);
    };
    if !app.native().local_split_ready {
        return Err(Reason::MissingComponent);
    }
    app.local_library()?
        .verified_input(id(&job.media_source)?, revision)
}

fn authorize(app: &mut AppState, job: &QueuedJob) -> Result<Input, Reason> {
    let reservation = &job.reservation;
    let item = app
        .cache_runtime_item(&job.spec.item_id, job.cache_attempt_token)
        .map_err(|_| Reason::Forbidden)?;
    if item.media_source != job.spec.media_source
        || item.item_incarnation_id != reservation.item_incarnation_id
        || !app.local_attempt_in_window(reservation)
    {
        return Err(Reason::Forbidden);
    }
    input(app, &job.spec)
}

fn inspect_state<T>(action: impl FnOnce(&mut AppState) -> Result<T, Reason>) -> Result<T, Reason> {
    crate::app_state::with_cache_application(action).map_err(|_| Reason::BackendFailure)?
}

pub(super) fn run(
    shared: &Arc<SharedRuntime>,
    job: &QueuedJob,
    cancel: &Arc<AtomicBool>,
) -> JobOutcome {
    let result = read::split(shared, job, cancel);
    if cancel.load(Ordering::Acquire) || lock_state(shared).stopping {
        return JobOutcome::Cancelled;
    }
    match result {
        Ok(ready) => JobOutcome::Ready(ready),
        Err(Reason::Forbidden) => JobOutcome::Cancelled,
        Err(reason) => JobOutcome::Failed(error(reason)),
    }
}
