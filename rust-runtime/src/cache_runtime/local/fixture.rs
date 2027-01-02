// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Tests hold download_hook::SERIAL and install a hook for one synthetic
//! cache root. Faults can affect neither other fixtures nor a product build.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Point {
    Validate,
    Open,
    BeforePriority,
    PrioritySet,
    PromotionRequested,
    Promoted,
    Admission,
    // Split and Verify can block just before the priority checks. Their
    // corresponding entry events run before the next source callback.
    Split,
    Splitting,
    Read,
    Writing,
    Verify,
    Verifying,
    Publish,
    Published,
}

#[cfg(any(windows, target_os = "linux"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ReaderPriority {
    pub io: i32,
    #[cfg(windows)]
    pub cpu: i32,
}

#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn reader_priority() -> ReaderPriority {
    #[cfg(windows)]
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
    ReaderPriority {
        io: priority::io_priority(),
        // SAFETY: this queries only the reader executing the fixture.
        #[cfg(windows)]
        cpu: unsafe { GetThreadPriority(GetCurrentThread()) },
    }
}

type Hook = Arc<dyn Fn(&Path, Point) -> Result<(), Reason> + Send + Sync>;
static HOOK: Mutex<Option<(PathBuf, PathBuf, Hook)>> = Mutex::new(None);

pub(crate) struct Guard;

// Exercise the macOS/Windows promotion boundary with a real Linux reader.
// This queue belongs to just this Host scenario and is dropped at shutdown.
#[cfg(target_os = "linux")]
pub(crate) fn promote_at_waiting_head() {
    let runtime = active_runtime().unwrap();
    lock_state(&runtime.shared).local.test_promote_at_head = true;
}

pub(crate) fn observed(id: &str) -> (Vec<String>, [u64; 3]) {
    active_runtime()
        .unwrap()
        .application
        .lock()
        .unwrap()
        .local_activity(id)
}

pub(crate) fn activity(id: &str, bytes: u64) {
    let runtime = active_runtime().unwrap();
    let mut state = lock_state(&runtime.shared);
    let job = &state.jobs[id];
    let (generation, token) = (job.generation, job.cache_attempt_token);
    push_event_locked(
        &mut state,
        generation,
        token,
        id,
        "local_activity",
        json!({"bytes_read":bytes,"bytes_written":bytes,"packets":1}),
    );
}

impl Drop for Guard {
    fn drop(&mut self) {
        *HOOK.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}
pub(crate) fn install(
    root: &Path,
    f: impl Fn(&Path, Point) -> Result<(), Reason> + Send + Sync + 'static,
) -> Guard {
    let mut installed = HOOK.lock().unwrap_or_else(|e| e.into_inner());
    assert!(installed.is_none());
    *installed = Some((root.to_owned(), root.canonicalize().unwrap(), Arc::new(f)));
    Guard
}

pub(super) fn check(path: &Path, point: Point) -> Result<(), Reason> {
    let hook = {
        let installed = HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let Some((root, canonical, f)) = &*installed else {
            return Ok(());
        };
        if !path.starts_with(root) && !path.starts_with(canonical) {
            return Ok(());
        }
        f.clone()
    };
    hook(path, point)
}

/// What a finished split records, for a group whose files a test puts there.
/// A blocked one has a picture that receivers do not decode.
pub(crate) fn finished(
    pages: &[u32],
    block: Option<bilikara_rust::local_video::CastBlockReason>,
    revision: Revision,
) -> LocalArtifact {
    let track = |index: u32, page: u32, codec: &str| group::Track {
        stream_index: index,
        page,
        codec: codec.into(),
        bit_depth: None,
        pixel_format: None,
        channel_count: Some(2),
        start_us: 0,
        source_start_us: 0,
        first_frame_duration_us: None,
        max_frame_duration_us: None,
        duration_us: 30_000_000,
        file_bytes: 1,
        packets: 1,
        payload_bytes: 1,
    };
    LocalArtifact {
        video: group::Track {
            bit_depth: Some(8),
            pixel_format: Some("yuv420p".into()),
            channel_count: None,
            first_frame_duration_us: Some(33_333),
            max_frame_duration_us: Some(33_333),
            ..track(0, 1, if block.is_none() { "h264" } else { "hevc" })
        },
        audio: pages.iter().map(|&page| track(page, page, "aac")).collect(),
        cast_eligible: block.is_none(),
        cast_block_reason: block,
        revision,
    }
}
