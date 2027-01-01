// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The only transition from an authorized selection to the checkpoint format
//! that supports local items. No grant, locator or index enters that checkpoint.
use super::{AppState, CacheAttemptReservation};
use crate::cache_runtime::local::Window;
use crate::native_host::local_video::{Library, Reason};
use crate::native_host_storage::LocalVideoEnableError;
use bilikara_rust::account_stats::Playback;

/// The storage disposition takes precedence over the underlying I/O error.
/// A stopped writer must never advertise an in-process retry, even when
/// out-of-space triggered the final verification failure.
fn enable_error(error: LocalVideoEnableError) -> Reason {
    use LocalVideoEnableError::*;
    match error {
        UnchangedBlocked(_) | CommittedUnverified { .. } => Reason::StorageRestartRequired,
        UnchangedRetryable(error) if error.is_space_failure() => Reason::NoSpace,
        UnchangedRetryable(error) => match error.kind {
            "native_storage_io" | "native_storage_write" => Reason::WriteFailed,
            _ => Reason::BackendFailure,
        },
    }
}

impl AppState {
    /// Match the attempt for this incarnation, including its absence.
    pub(crate) fn local_attempt_token(&self, id: &str, incarnation: &str) -> Option<u64> {
        let attempt = self.data.as_ref()?.active_cache_attempts.get(id)?;
        (attempt.reservation.item_incarnation_id == incarnation).then_some(attempt.token)
    }

    pub(crate) fn local_refresh_matches(
        &self,
        id: &str,
        incarnation: &str,
        source: &super::MediaSource,
        token: Option<u64>,
    ) -> bool {
        self.local_attempt_token(id, incarnation) == token
            && self.data.as_ref().is_some_and(|data| {
                data.current_item
                    .iter()
                    .chain(&data.playlist)
                    .take(self.native_session.cache_policy.max_cache_items)
                    .any(|item| {
                        item.id == id
                            && item.item_incarnation_id == incarnation
                            && &item.media_source == source
                            && item.cache_status == "ready"
                    })
            })
    }

    /// A worker can leave the runtime queue between the event drain and
    /// reconciliation. Its reservation remains live until AppState applies
    /// the terminal event. A second source lookup must not supersede it.
    pub(crate) fn local_attempt_pending(&self, id: &str, incarnation: &str) -> bool {
        self.data
            .as_ref()
            .and_then(|d| d.active_cache_attempts.get(id))
            .is_some_and(|a| {
                a.terminal_event.is_none() && a.reservation.item_incarnation_id == incarnation
            })
    }

    pub(crate) fn local_selection_preference(&self) -> bilikara_rust::DefaultAudioTrack {
        self.data
            .as_ref()
            .map(|d| d.player_settings.default_audio_track)
            .unwrap_or_default()
    }

    pub(crate) fn local_attempt_in_window(&self, reservation: &CacheAttemptReservation) -> bool {
        let Some(data) = &self.data else { return false };
        data.active_cache_attempts
            .get(&reservation.item_id)
            .is_some_and(|active| {
                active.terminal_event.is_none() && active.reservation == *reservation
            })
            && data
                .current_item
                .iter()
                .chain(&data.playlist)
                .take(self.native_session.cache_policy.max_cache_items)
                .any(|item| {
                    item.id == reservation.item_id
                        && item.item_incarnation_id == reservation.item_incarnation_id
                        && item.media_source.is_local()
                })
    }

    pub(crate) fn local_cache_window(&self) -> Window {
        let Some(data) = &self.data else {
            return Window::default();
        };
        let session = &self.native_session;
        let items: Vec<_> = data
            .current_item
            .iter()
            .chain(&data.playlist)
            .take(session.cache_policy.max_cache_items)
            .filter(|item| item.media_source.is_local())
            .map(|item| (item.id.clone(), item.item_incarnation_id.clone()))
            .collect();
        if items.is_empty() {
            return Window::default();
        }
        let output = self.stats_output();
        let cast = &session.cast;
        let current = data.current_item.as_ref();
        let generation = data.playback_generation;
        let web = !cast.owns_playback && !session.local_output.controller.owns_playback;
        // A song that waits for a press does not play, and may wait all
        // evening. The statistics only count it as neither.
        let silent = web
            && !cast.room_held()
            && current
                .and_then(|i| session.stats_web_report(&i.id, generation))
                .is_some_and(|report| report["observed_phase"] == "needs-user-gesture");
        // The Host that has become a Remote is away, also on the screen.
        let remote = self.remote_mode_active();
        Window {
            items,
            current: current.map(|i| i.id.clone()),
            waiting: data.playlist.first().map(|i| i.id.clone()),
            blocked_current: current.is_some_and(|i| {
                i.media_source.is_local() && !matches!(i.cache_status.as_str(), "ready" | "failed")
            }),
            away: remote || !crate::native_host::local_source::foreground(),
            casting: !remote && cast.needs_next_song(),
            uptime_ms: crate::native_host::local_source::uptime_ms(),
            output_busy: output != Playback::Idle || cast.owns_playback,
            unstable: cast.owns_playback && (cast.control.is_some() || session.pacing.local_hold)
                || web && session.web_cache_hold(generation),
            unsettled: output == Playback::Unknown && !silent
                || self.player_controls.head().is_some()
                || web && session.web_unreported(generation),
        }
    }

    /// Only outstanding network bytes still have to fit beside the split.
    /// The existing floor also protects unknown-size and unobserved writes.
    pub(crate) fn local_pending_writes(&self) -> Result<u64, Reason> {
        let data = self.data.as_ref().ok_or(Reason::BackendFailure)?;
        data.active_cache_attempts
            .iter()
            .filter(|(_, attempt)| attempt.terminal_event.is_none())
            .filter_map(|(id, _)| data.find_item(id))
            .filter(|item| !item.media_source.is_local())
            .try_fold(0_u64, |sum, item| {
                sum.checked_add(
                    item.cache_download_total_bytes
                        .saturating_sub(item.cache_download_current_bytes),
                )
            })
            .ok_or(Reason::SpaceUnknown)
    }

    pub(crate) fn local_library(&mut self) -> Result<&mut Library, Reason> {
        if self.native_startup_pending || self.native_storage.is_none() || self.data.is_none() {
            return Err(Reason::BackendFailure);
        }
        self.local_video.as_mut().ok_or(Reason::ReadFailed)
    }

    /// The caller holds the AppState mutation lock. The same AppState owns
    /// the storage lifecycle lock for the entire operation.
    pub(crate) fn enable_local_library(&mut self) -> Result<(), Reason> {
        self.local_library()?;
        let seed = self
            .data
            .as_ref()
            .ok_or(Reason::BackendFailure)?
            .native_checkpoint();
        let storage = self.native_storage.as_mut().ok_or(Reason::BackendFailure)?;
        match storage.enable_local_videos(&seed) {
            Ok(6..=8) => Ok(()),
            Ok(_) => Err(Reason::BackendFailure),
            Err(e) => Err(enable_error(e)),
        }
    }

    /// A desktop import can restore a pre-local checkpoint without changing
    /// any grants. Only that case needs the transition on the request path.
    pub(crate) fn ensure_local_checkpoint(&mut self) -> Result<(), Reason> {
        let storage = self.native_storage.as_ref().ok_or(Reason::BackendFailure)?;
        if storage
            .local_checkpoint_ready()
            .map_err(|_| Reason::StorageRestartRequired)?
        {
            return Ok(());
        }
        self.enable_local_library()
    }

    pub(crate) fn local_scan_busy(&self) -> bool {
        self.stats_output() != Playback::Idle
            || self.native_session.cast.owns_playback
            || self.data.as_ref().is_none_or(|data| {
                // Completed attempts stay for replay. Sync also reserves
                // tokens for out-of-window songs solely to clear them.
                // Neither represents work competing with a file read.
                data.active_cache_attempts
                    .values()
                    .any(|attempt| !attempt.eviction_only && attempt.terminal_event.is_none())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_host_storage::NativeStorageError;

    #[test]
    fn local_video_scans_yield_to_output_transitions_cast_and_cache_attempts() {
        let mut app = AppState::default();
        let seed = serde_json::from_value(serde_json::json!({
            "session_started_at":1, "updated_at":1, "session_played_file":"session.json",
            "current_item":{
                "id":"waiting", "original_url":"https://example.invalid/fixture",
                "resolved_url":"https://example.invalid/fixture", "bvid":"BV1xx411c7mD",
                "aid":1,"cid":2,"page":1,"title":"fixture","part_title":"P1",
                "display_title":"fixture", "cover_url":"", "embed_url":"",
                "selected_pages":[1],"selected_cids":[2],"selected_durations":[120],
                "selected_parts":["P1"]
            }
        }))
        .unwrap();
        app.initialize_once(seed);
        assert!(!app.local_scan_busy());
        app.native_session.cast.owns_playback = true;
        assert!(app.local_scan_busy());
        app.native_session.cast.owns_playback = false;
        // A started item with no fresh observation yet is not known idle.
        app.data.as_mut().unwrap().current_item_started = true;
        assert!(app.local_scan_busy());
        app.data.as_mut().unwrap().current_item_started = false;
        assert!(!app.local_scan_busy());
        let item = app.data.as_ref().unwrap().current_item.clone().unwrap();
        let reservation = app
            .reserve_runtime_attempt(&item.id, &item.item_incarnation_id)
            .unwrap();
        assert!(app.local_scan_busy());
        let settled = app.execute(crate::app_state::AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: item.id,
            cache_attempt_token: reservation.cache_attempt_token,
            event: crate::app_state::CacheEvent::Failed {
                message: "fixture".into(),
            },
            now: 2.0,
        });
        assert!(settled.error().is_none());
        assert!(!app.local_scan_busy());
    }

    #[test]
    fn local_video_storage_stop_takes_precedence_over_a_retryable_space_error() {
        use std::io::ErrorKind;

        use LocalVideoEnableError::*;
        let failure = |kind: ErrorKind| NativeStorageError::io("PRIVATE_PATH", kind.into());
        for kind in [ErrorKind::StorageFull, ErrorKind::QuotaExceeded] {
            assert_eq!(
                enable_error(UnchangedRetryable(failure(kind))),
                Reason::NoSpace
            );
        }
        for (kind, expected) in [
            ("native_storage_io", Reason::WriteFailed),
            ("native_storage_write", Reason::WriteFailed),
            ("native_storage_invalid", Reason::BackendFailure),
            // A manifest size limit says nothing about disk capacity.
            ("native_storage_full", Reason::BackendFailure),
        ] {
            let mut error = failure(ErrorKind::PermissionDenied);
            error.kind = kind;
            error.message = "StorageFull".into();
            error.details = serde_json::json!({"io_kind": "StorageFull"});
            assert_eq!(enable_error(UnchangedRetryable(error)), expected);
        }
        for error in [
            UnchangedBlocked(failure(ErrorKind::StorageFull)),
            CommittedUnverified {
                version: 6,
                source: failure(ErrorKind::QuotaExceeded),
            },
        ] {
            assert_eq!(enable_error(error).code(), "storage_restart_required");
        }
    }
}
