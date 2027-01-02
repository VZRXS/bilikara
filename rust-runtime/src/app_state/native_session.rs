// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Native HTTP session state lives under the same AppState mutex as the queue.
//! This is transient transport/player ownership, never a second playlist or a
//! persisted bearer-token store. Only registered LAN token digests are saved.
//! Validated cache preferences are reloaded separately from private storage.
pub(crate) mod pacing;
mod remote_mode;
use super::*;
use crate::native_host::ApiError;
use crate::status_service::{BilibiliLoginFacts, RuntimeStatusService};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_REMOTE_DEVICES: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RecordScope {
    Host,
    Lan { allow_local: bool },
    Public,
}

impl RecordScope {
    pub(crate) fn includes_local(self) -> bool {
        matches!(self, Self::Host | Self::Lan { allow_local: true })
    }
}

/// Remote skips the current play and offers the next one it sees. A hidden
/// previous play must stop that search, never promote an older song.
fn restrict_rating_window(played: &mut Vec<SessionPlayedEntry>, current_id: Option<&str>) {
    played.drain(..played.len().saturating_sub(2));
    for index in (0..played.len()).rev() {
        let play = &played[index];
        if !play.source().is_local() {
            continue;
        }
        if Some(play.item_id.as_str()) == current_id {
            played.remove(index);
        } else {
            played.drain(..=index);
            break;
        }
    }
}

impl AppState {
    // Read the grant under the same lock as each projection. A desktop
    // library that did not reach Ready grants nothing. Other Hosts have
    // no library or switch and keep their existing network-only view.
    pub(crate) fn record_scope(&self, host: bool) -> RecordScope {
        if host {
            RecordScope::Host
        } else {
            RecordScope::Lan {
                allow_local: self
                    .local_video
                    .as_ref()
                    .map_or(!self.native_session.desktop, |library| {
                        library.lan_enabled()
                    }),
            }
        }
    }
}

// LAN pages, including older bundled ones, check for split media before
// enabling playback. Use the same inert addresses as the public adapter
// and only the actual numbered tracks. Never expose a cache address.
fn projected_local_controls(item: &PlaylistItem, scope: RecordScope, ear_monitor: bool) -> Value {
    let controls = crate::internet_remote::local_controls(item);
    let mut row = json!(controls);
    if scope != RecordScope::Public && item.cache_status == "ready" {
        // The independently granted ear-monitor catalog binds a track to
        // the current/next artifact group, including after a cache retry.
        if ear_monitor {
            row["artifact_set_id"] = json!(item.artifact_set_id);
        }
        row["video_media_url"] = json!("internet-remote://video");
        row["selected_pages"] = json!(
            controls
                .audio_variants
                .iter()
                .map(|track| track.page)
                .collect::<Vec<_>>()
        );
        for (i, track) in controls.audio_variants.iter().enumerate() {
            row["audio_variants"][i]["audio_url"] =
                json!(format!("internet-remote://audio/{}", track.id));
        }
    }
    row
}

fn local_status(item: &PlaylistItem) -> Value {
    let mut local = json!({"transferring":false});
    if item.cache_status == "failed" {
        let detail = local_source::failure_code(&item.cache_message);
        local["detail"] = json!(detail);
        let reason = match detail {
            "unsupported_format" | "unsupported_codec" | "unsupported_layout" | "no_audio"
            | "unseekable" => Some("unsupported"),
            "local_missing" | "source_changed" | "permission_lost" => Some("file_gone"),
            "offline" | "not_downloaded" | "read_timeout" => Some("offline"),
            "no_space" | "space_unknown" => Some("storage"),
            // damaged and decoder remain retryable.
            _ => None,
        };
        if let Some(reason) = reason {
            local["reason"] = json!(reason);
        }
    }
    local
}

impl AppState {
    pub(crate) fn local_session_generation(&self) -> Option<u64> {
        self.data.as_ref().map(|data| data.session_generation)
    }

    pub(crate) fn queued_local_files(&self) -> std::collections::HashSet<String> {
        self.data
            .iter()
            .flat_map(|data| data.playlist.iter().chain(&data.current_item))
            .filter_map(|item| match &item.media_source {
                MediaSource::Local { file_id, .. } => Some(file_id.clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn seed_local_backup(&mut self, item: PlaylistItem) {
        let mut previous = self.data.as_ref().unwrap().clone();
        previous.backup = Some(super::BackupSeed {
            current_item: Some(item),
            playlist: Vec::new(),
            stable_cycle_cursor: None,
            played_session: None,
            updated_at: 10.,
        });
        assert!(self.persist_native(&previous).is_ok());
    }

    // Retention is broader than request authority: a backup awaiting a
    // decision may be the only record of the previous queue. Discarding it
    // or starting a new session removes that reference atomically.
    pub(crate) fn retain_backup_files(&self, files: &mut std::collections::HashSet<String>) {
        if let Some(backup) = self.data.as_ref().and_then(|data| data.backup.as_ref()) {
            for item in backup.current_item.iter().chain(&backup.playlist) {
                if let MediaSource::Local { file_id, .. } = &item.media_source {
                    files.insert(file_id.clone());
                }
            }
        }
    }

    fn local_queue_row(
        &self,
        item: &PlaylistItem,
        host: bool,
        playback: Option<bool>,
        ear: bool,
    ) -> Value {
        let mut row = if host {
            let mut row = json!(item);
            row.as_object_mut().unwrap().remove("local_size");
            row
        } else {
            let mut row = json!({"id":item.id,"item_incarnation_id":item.item_incarnation_id,
                "display_title":item.display_title,"requester_name":item.requester_name,
                "requester_user_id":item.requester_user_id,"cache_status":item.cache_status,
                "cache_progress":item.cache_progress,"cache_activity_at":item.cache_activity_at,"queue_slot_type":item.queue_slot_type});
            if let Some(current) = playback
                && item.cache_status == "ready"
            {
                if current && let Some(duration) = item.duration_ms {
                    row["duration_ms"] = json!(duration);
                }
                let mut controls =
                    projected_local_controls(item, RecordScope::Lan { allow_local: true }, ear);
                for key in [
                    "artifact_set_id",
                    "video_media_url",
                    "selected_pages",
                    "audio_variants",
                    "selected_audio_variant_id",
                ] {
                    if let Some(value) = controls.get_mut(key) {
                        row[key] = value.take();
                    }
                }
            }
            row
        };
        row["cache_message"] = json!("");
        row["local_video"] = local_status(item);
        if let Some(size) = item.local_size {
            row["local_video"]["size"] = json!(size);
        }
        row
    }

    fn local_history_row(&self, entry: &HistoryEntry, host: bool) -> Value {
        let MediaSource::Local { file_id, .. } = entry.source() else {
            return json!(entry);
        };
        let mut row = if host {
            let mut row = json!(entry);
            row.as_object_mut().unwrap().remove("local_size");
            row
        } else {
            json!({"key":entry.key,"display_title":entry.display_title,"request_count":entry.request_count,
                "requester_name":entry.requester_name,"requested_at":entry.requested_at})
        };
        row["local_video"] = json!({"device":crate::native_host::local_video::device(host,self.native_session.desktop),"file_id":file_id});
        if let Some(size) = entry.local_size {
            row["local_video"]["size"] = json!(size);
        }
        row
    }

    // The core's local duplicate check deliberately returns only booleans.
    // Resolve its matching rows here, under the same lock, for this recipient.
    pub(crate) fn native_local_duplicate(
        &self,
        item: &PlaylistItem,
        host: bool,
    ) -> Result<Option<Value>, ApiError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::invalid("invalid_request"))?;
        let decision = duplicate_decision(data, item, true, &data.session_history)
            .map_err(|_| ApiError::invalid("invalid_request"))?;
        let active = decision
            .active_duplicate_id
            .as_deref()
            .and_then(|id| data.find_item(id));
        let history = decision
            .history_duplicate_index
            .and_then(|index| data.session_history.get(index));
        if active.is_none() && history.is_none() {
            return Ok(None);
        }
        Ok(Some(json!({
            "duplicate_item":self.local_queue_row(item,host,None,false),
            "active_item":active.map(|item|self.local_queue_row(item,host,None,false)),
            "session_entry":history.map(|entry|self.local_history_row(entry,host))
        })))
    }
}

fn device_digest(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

pub(super) fn bound_saved_remote_state(seed: &mut AppStateSeed) {
    while seed.remote_identities.len() > MAX_REMOTE_DEVICES {
        let key = seed.remote_identities.keys().min().cloned().unwrap();
        seed.remote_identities.remove(&key);
    }
}
mod media;

/// Lightweight immutable output facts, obtained under the existing AppState
/// lock without cloning the queue/history on every audio block.
pub(crate) struct OutputAudioFacts {
    pub source: (String, String, String, u64),
    pub track: String,
    pub cache_ready: bool,
    pub settings: PlayerSettingsSnapshot,
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod ear_monitor_tests {
    use super::*;

    pub(crate) fn setup() -> (AppState, Identity) {
        let mut app = AppState::default();
        let seed = serde_json::from_value(json!({
            "session_users":["Alice"],"session_started_at":1.0,
            "session_played_file":"native.json","updated_at":1.0,
            "player_settings":{"global_av_delay_ms":200,"local_av_delay_ms":50,"key_shift":2},
            "current_item":{"id":"first","original_url":"https://www.bilibili.com/video/BV1z84y1p7oS",
                "resolved_url":"https://www.bilibili.com/video/BV1z84y1p7oS?p=1","bvid":"BV1z84y1p7oS",
                "aid":1,"cid":2,"page":1,"title":"Song","part_title":"P1","display_title":"Song",
                "cover_url":"","embed_url":"","requester_name":"Alice",
                "selected_pages":[1],"selected_cids":[2],"selected_durations":[120],"selected_parts":["P1"],
                "available_pages":[1],"available_cids":[2],"available_durations":[120],"available_parts":["P1"]}
        })).unwrap();
        app.native_execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(seed),
        })
        .unwrap();
        let generation = app.native_core_snapshot().unwrap().playback_generation;
        app.native().host_token = "host".into();
        app.native_session.claim = Some(Claim {
            client: "webview".into(),
            generation,
            incarnation: String::new(),
            artifact: String::new(),
        });
        let host = Identity {
            token: "host".into(),
            loopback: true,
            client: "webview".into(),
        };
        (app, host)
    }

    fn status(app: &AppState) -> Value {
        json!({"item_id":"first","playback_generation":app.native_core_snapshot().unwrap().playback_generation,
            "status_sequence":1,"current_time":61.48,"duration":120.0,"observed_phase":"playing",
            "is_paused":false,"play_intent":true})
    }

    fn sampled_status(app: &AppState) -> Value {
        let epoch = crate::native_host::ear_monitor::clock_epoch().unwrap();
        let mut body = status(app);
        body["observation_timing"] = json!({"version":1,"status":"calibrated",
            "clock_epoch":epoch,"sampled_host_mono_ms":crate::native_host::host_mono_ms(),
            "rtt_ms":2,"calibration_age_ms":0,"sample_span_ms":0});
        body
    }

    #[test]
    fn ear_anchor_carries_transition_hold_without_rewriting_playback_intent() {
        let (mut app, host) = setup();
        let mut body = status(&app);
        body["observed_phase"] = json!("ready-paused");
        body["is_paused"] = json!(true);
        body["transition_hold"] = json!(true);
        app.native_player_status(&host, &body, 4.0).unwrap();
        let view = app.native_snapshot(false).unwrap();
        assert_eq!(view["player_status"]["anchor"]["transition_hold"], true);
        assert_eq!(view["player_status"]["anchor"]["play_intent"], true);
        assert_eq!(view["player_status"]["observed_phase"], "ready-paused");
        body["status_sequence"] = json!(2);
        body["observed_phase"] = json!("playing");
        body["is_paused"] = json!(false);
        body["transition_hold"] = json!(false);
        app.native_player_status(&host, &body, 5.0).unwrap();
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["anchor"]["transition_hold"],
            false
        );
        body["status_sequence"] = json!(3);
        body["transition_hold"] = json!("yes");
        assert!(app.native_player_status(&host, &body, 6.0).is_err());
        body.as_object_mut().unwrap().remove("transition_hold");
        app.native_player_status(&host, &body, 7.0).unwrap();
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["anchor"]["transition_hold"],
            false
        );
    }

    #[test]
    fn ear_sampled_anchor_preserves_sampling_time_and_duplicate_semantics() {
        let (mut app, host) = setup();
        let mut body = sampled_status(&app);
        let at = body["observation_timing"]["sampled_host_mono_ms"].clone();
        app.native_player_status(&host, &body, 4.0).unwrap();
        let anchor = app.native_snapshot(false).unwrap()["player_status"]["anchor"].clone();
        assert_eq!(anchor["host_mono_ms"], at);
        assert_eq!(anchor["audio_time"], json!(61.23));
        let before = app.native_diagnostics()["ear_monitor"]["timing"].clone();
        assert_eq!(before["sampled"], 1);
        assert_eq!(before["last"]["source"], "sampled");
        assert!(before["last"].get("clock_epoch").is_none());
        body["observation_timing"] =
            json!({"version":1,"status":"calibrated","clock_epoch":"forged"});
        assert_eq!(
            app.native_player_status(&host, &body, 5.0).unwrap()["duplicate"],
            true
        );
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["anchor"],
            anchor
        );
        assert_eq!(app.native_diagnostics()["ear_monitor"]["timing"], before);
        body["current_time"] = json!(62.0);
        assert_eq!(
            app.native_player_status(&host, &body, 6.0)
                .unwrap_err()
                .code,
            "stale_status"
        );
        body["status_sequence"] = json!(2);
        app.native_player_status(&host, &body, 7.0).unwrap();
        assert!(
            app.native_snapshot(false).unwrap()["player_status"]
                .get("anchor")
                .is_none()
        );
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["current_time"],
            62.0
        );
        let timing = &app.native_diagnostics()["ear_monitor"]["timing"];
        assert_eq!(timing["rejected"], 1);
        assert_eq!(timing["last"]["reason"], "epoch");
    }

    #[test]
    fn ear_delayed_old_sequence_cannot_replace_a_newer_anchor_or_count_timing() {
        use crate::native_host::ear_monitor::{ObservationTiming, observation_timing};
        let (mut app, host) = setup();
        let mut late = sampled_status(&app);
        late["current_time"] = json!(10.0);
        late["observation_timing"]["sampled_host_mono_ms"] = json!(0.0);
        // Deterministically model five seconds in transit, without sleeping:
        // the widened timing window alone would accept this sampling time.
        assert!(matches!(
            observation_timing(&late, 5000.0),
            ObservationTiming::Sampled {
                at: 0.0,
                age: 5000.0,
                ..
            }
        ));

        let mut newer = sampled_status(&app);
        newer["status_sequence"] = json!(2);
        newer["current_time"] = json!(80.0);
        newer["observed_phase"] = json!("paused");
        newer["is_paused"] = json!(true);
        newer["play_intent"] = json!(false);
        app.native_player_status(&host, &newer, 4.0).unwrap();
        let before = app.native_snapshot(false).unwrap()["player_status"].clone();
        let timing = app.native_diagnostics()["ear_monitor"]["timing"].clone();
        let revision = app.native().revision;
        assert_eq!(before["anchor"]["status_sequence"], 2);
        assert_eq!(before["anchor"]["paused"], true);

        for metadata in [
            late["observation_timing"].clone(),
            json!({"version":1,"status":"uncalibrated"}),
        ] {
            late["observation_timing"] = metadata;
            let error = app.native_player_status(&host, &late, 9.0).unwrap_err();
            assert_eq!(error.status, 409);
            assert_eq!(error.code, "stale_status");
            assert_eq!(app.native_snapshot(false).unwrap()["player_status"], before);
            assert_eq!(app.native_diagnostics()["ear_monitor"]["timing"], timing);
            assert_eq!(app.native().revision, revision);
        }
    }

    #[test]
    fn ear_timing_uses_receipts_for_unusable_metadata_but_not_suspicious_input() {
        let (mut app, host) = setup();
        for (index, (field, value, expected)) in [
            ("status", json!("uncalibrated"), "uncalibrated"),
            ("status", json!("sampling_gap"), "sampling_gap"),
            ("clock_epoch", json!("old-process"), "epoch"),
            ("sampled_host_mono_ms", json!(1e12), "future"),
            ("sampled_host_mono_ms", Value::Null, "invalid"),
            ("rtt_ms", json!(100), "quality"),
            ("calibration_age_ms", json!(30_001), "quality"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut body = sampled_status(&app);
            body["status_sequence"] = json!(index + 1);
            body["observation_timing"][field] = value;
            let before = crate::native_host::host_mono_ms();
            assert_eq!(
                app.native_player_status(&host, &body, 4.0).unwrap()["accepted"],
                true
            );
            let snapshot = app.native_snapshot(false).unwrap();
            assert_eq!(snapshot["player_status"]["status_sequence"], index + 1);
            if expected == "epoch" || expected == "future" {
                assert!(snapshot["player_status"].get("anchor").is_none());
                assert_eq!(
                    app.native_diagnostics()["ear_monitor"]["timing"]["last"]["source"],
                    "rejected"
                );
            } else {
                let at = snapshot["player_status"]["anchor"]["host_mono_ms"]
                    .as_f64()
                    .unwrap();
                assert!(at >= before && at <= crate::native_host::host_mono_ms());
                assert_eq!(
                    app.native_diagnostics()["ear_monitor"]["timing"]["last"]["source"],
                    "receipt"
                );
            }
            assert!(snapshot.get("ear_monitor").is_none());
            assert_eq!(
                app.native_diagnostics()["ear_monitor"]["timing"]["last"]["reason"],
                expected
            );
        }
        let mut legacy = status(&app);
        legacy["status_sequence"] = json!(10);
        app.native_player_status(&host, &legacy, 5.0).unwrap();
        assert!(app.native_snapshot(false).unwrap()["player_status"]["anchor"].is_object());
        let timing = &app.native_diagnostics()["ear_monitor"]["timing"];
        assert_eq!(timing["legacy_receipts"], 1);
        assert_eq!(timing["degraded_receipts"], 5);
        assert_eq!(timing["rejected"], 2);
        assert_eq!(timing["last"]["source"], "receipt");
        assert_eq!(timing["last"]["reason"], "legacy_missing");
    }

    #[test]
    fn ear_first_resume_after_long_pause_has_an_anchor_without_another_observation() {
        let (mut app, host) = setup();
        let mut pause = sampled_status(&app);
        pause["observed_phase"] = json!("paused");
        pause["is_paused"] = json!(true);
        pause["play_intent"] = json!(false);
        pause["current_time"] = json!(12.0);
        app.native_player_status(&host, &pause, 4.0).unwrap();
        // Simulate the helper after a 45-second pause: its old calibration is
        // unavailable. No real sleep, new clock round or heartbeat is needed.
        let mut resume = pause;
        resume["status_sequence"] = json!(2);
        resume["observed_phase"] = json!("playing");
        resume["is_paused"] = json!(false);
        resume["play_intent"] = json!(true);
        resume["observation_timing"] = json!({"version":1,"status":"uncalibrated",
            "clock_epoch":null,"sampled_host_mono_ms":null});
        let before = crate::native_host::host_mono_ms();
        app.native_player_status(&host, &resume, 49.0).unwrap();
        let snapshot = app.native_snapshot(false).unwrap();
        let anchor = &snapshot["player_status"]["anchor"];
        assert_eq!(anchor["status_sequence"], 2);
        assert_eq!(anchor["paused"], false);
        assert_eq!(anchor["media_time"], 12.0);
        assert!(anchor["host_mono_ms"].as_f64().unwrap() >= before);
        assert_eq!(
            app.native_diagnostics()["ear_monitor"]["timing"]["degraded_receipts"],
            1
        );
        assert_eq!(
            app.native_diagnostics()["ear_monitor"]["timing"]["last"]["reason"],
            "uncalibrated"
        );
        let first_anchor = anchor.clone();
        resume["observation_timing"] =
            json!({"version":1,"status":"calibrated","clock_epoch":"forged"});
        assert_eq!(
            app.native_player_status(&host, &resume, 49.5).unwrap()["duplicate"],
            true
        );
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["anchor"],
            first_anchor
        );
        assert_eq!(
            app.native_diagnostics()["ear_monitor"]["timing"]["degraded_receipts"],
            1
        );
        let mut expired = sampled_status(&app);
        expired["status_sequence"] = json!(3);
        expired["observation_timing"]["calibration_age_ms"] = json!(45_000);
        app.native_player_status(&host, &expired, 50.0).unwrap();
        assert!(app.native_snapshot(false).unwrap()["player_status"]["anchor"].is_object());
        assert_eq!(
            app.native_diagnostics()["ear_monitor"]["timing"]["degraded_receipts"],
            2
        );
    }

    #[test]
    fn ear_timing_cannot_bypass_host_loopback_claim_item_or_generation_validation() {
        let (mut app, host) = setup();
        let remote = Identity {
            token: app.native_join_remote("", "remote".into()).unwrap(),
            loopback: false,
            client: host.client.clone(),
        };
        let body = sampled_status(&app);
        for identity in [
            remote,
            Identity {
                loopback: false,
                ..host.clone()
            },
            Identity {
                token: "forged".into(),
                ..host.clone()
            },
        ] {
            assert_eq!(
                app.native_player_status(&identity, &body, 4.0)
                    .unwrap_err()
                    .status,
                403
            );
        }
        let wrong_client = Identity {
            client: "another-tab".into(),
            ..host.clone()
        };
        assert_eq!(
            app.native_player_status(&wrong_client, &body, 4.0)
                .unwrap_err()
                .code,
            "stale_player"
        );
        let mut uncalibrated = body.clone();
        uncalibrated["observation_timing"] = json!({"version":1,"status":"uncalibrated"});
        assert_eq!(
            app.native_player_status(&wrong_client, &uncalibrated, 4.0)
                .unwrap_err()
                .code,
            "stale_player"
        );
        assert_eq!(
            app.native_player_status(
                &Identity {
                    loopback: false,
                    ..host.clone()
                },
                &uncalibrated,
                4.0
            )
            .unwrap_err()
            .status,
            403
        );
        for (field, value) in [
            ("item_id", json!("other")),
            ("playback_generation", json!(999)),
        ] {
            let mut stale = body.clone();
            stale[field] = value;
            assert_eq!(
                app.native_player_status(&host, &stale, 4.0)
                    .unwrap_err()
                    .code,
                "stale_player"
            );
        }
        assert!(app.native_session.observation_anchor.is_none());
        let timing = &app.native_diagnostics()["ear_monitor"]["timing"];
        assert_eq!(timing["sampled"], 0);
        assert_eq!(timing["rejected"], 0);
        assert_eq!(timing["degraded_receipts"], 0);
    }

    #[test]
    fn ear_anchor_retries_keep_receipt_and_do_not_conflict() {
        let (mut app, host) = setup();
        let status = status(&app);
        let before = crate::native_host::host_mono_ms();
        app.native_player_status(&host, &status, 4.0).unwrap();
        let anchor = app.native_snapshot(false).unwrap()["player_status"]["anchor"].clone();
        let stamp = anchor["host_mono_ms"].as_f64().unwrap();
        assert!(stamp >= before && stamp <= crate::native_host::host_mono_ms());
        assert_eq!(anchor["source"], "web");
        assert_eq!(anchor["key_shift"], 2);
        assert_eq!(anchor["play_intent"], true);
        assert_eq!(anchor["rate"], 1);
        assert_eq!(anchor["av_delay_ms"], 250);
        assert!((anchor["audio_time"].as_f64().unwrap() - 61.23).abs() < 1e-9);
        let revision = app.native().revision;
        assert_eq!(
            app.native_player_status(&host, &status, 9999.0).unwrap()["duplicate"],
            true
        );
        assert_eq!(app.native().revision, revision);
        assert_eq!(
            app.native_snapshot(true).unwrap()["player_status"]["anchor"],
            anchor
        );
        let mut conflict = status.clone();
        conflict["current_time"] = json!(2.0);
        assert_eq!(
            app.native_player_status(&host, &conflict, 5.0)
                .unwrap_err()
                .code,
            "stale_status"
        );
        assert_eq!(
            app.native_session.observation_anchor.as_ref().unwrap(),
            &anchor
        );
        app.native_execute(AppStateRequest::RestartPlaybackProgram { schema_version: 1 })
            .unwrap();
        assert!(app.native_snapshot(false).unwrap()["player_status"].is_null());
        assert_eq!(
            app.native_player_status(&host, &status, 6.0)
                .unwrap_err()
                .code,
            "stale_player"
        );
    }

    #[test]
    fn ear_anchor_item_change_and_av_delay_sign() {
        let (mut app, host) = setup();
        let mut report = status(&app);
        app.native_player_status(&host, &report, 4.0).unwrap();
        let anchor = app.native_session.observation_anchor.clone();
        app.data.as_mut().unwrap().player_settings.local_av_delay_ms = -700;
        // Settings commits can shift the target from the recorded delay without
        // manufacturing a fresh playback receipt in the snapshot.
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["anchor"],
            anchor.clone().unwrap()
        );
        report["status_sequence"] = json!(2);
        app.native_player_status(&host, &report, 5.0).unwrap();
        let view = app.native_snapshot(false).unwrap();
        assert_eq!(view["player_status"]["anchor"]["av_delay_ms"], -500);
        assert!(
            (view["player_status"]["anchor"]["audio_time"]
                .as_f64()
                .unwrap()
                - 61.98)
                .abs()
                < 1e-9
        );
        app.data.as_mut().unwrap().player_settings.local_av_delay_ms = 50;
        report["status_sequence"] = json!(3);
        report["current_time"] = json!(0.1);
        report["is_paused"] = json!(true);
        report["observed_phase"] = json!("paused");
        report["play_intent"] = Value::Null;
        app.native_player_status(&host, &report, 6.0).unwrap();
        let view = app.native_snapshot(false).unwrap();
        assert_eq!(view["player_status"]["anchor"]["audio_time"], 0.0);
        assert_eq!(view["player_status"]["anchor"]["paused"], true);
        assert!(view["player_status"]["anchor"]["play_intent"].is_null());
        app.data.as_mut().unwrap().current_item.as_mut().unwrap().id = "other".into();
        assert!(app.native_snapshot(false).unwrap()["player_status"].is_null());
    }

    #[test]
    fn ear_anchor_cast_receipt_is_not_a_web_handback_sequence() {
        let (mut app, host) = setup();
        let report = status(&app);
        app.native_player_status(&host, &report, 4.0).unwrap();
        let generation = app.native_core_snapshot().unwrap().playback_generation;
        let cast = &mut app.native().cast;
        cast.owns_playback = true;
        cast.operation = 7;
        cast.playback_generation = generation;
        cast.observation_sequence = 100;
        cast.phase = crate::native_host::cast_session::Phase::Active;
        cast.delivered = true;
        cast.position = 40.0;
        cast.duration = 120.0;
        app.native_cast_observation(7, generation).unwrap();
        let view = app.native_snapshot(false).unwrap();
        let anchor = &view["player_status"]["anchor"];
        assert_eq!(anchor["source"], "cast");
        assert_eq!(anchor["status_sequence"], 101);
        assert_eq!(anchor["audio_time"], 39.75);
        assert_eq!(anchor["paused"], false);
        let saved = app.native_session.observation_anchor.clone();
        assert!(app.native_cast_observation(6, generation).is_err());
        assert_eq!(app.native_session.observation_anchor, saved);
        app.native().cast.owns_playback = false;
        assert!(
            app.native_snapshot(false).unwrap()["player_status"]
                .get("anchor")
                .is_none()
        );
        let mut next = report;
        next["status_sequence"] = json!(2);
        app.native_player_status(&host, &next, 5.0).unwrap();
        assert_eq!(
            app.native_snapshot(false).unwrap()["player_status"]["anchor"]["source"],
            "web"
        );
        assert_eq!(
            app.native_snapshot(false).unwrap()["capabilities"]["ear_monitor"],
            true
        );
    }
}

pub(crate) struct DiagnosticSnapshot {
    pub events: Value,
    local_backup: Option<crate::native_host_storage::LocalBackupCheck>,
    cast: Option<crate::dlna::diagnostics::ReportSnapshot>,
    self_test: Option<crate::dlna::diagnostics::ReportSnapshot>,
}

impl DiagnosticSnapshot {
    pub(crate) fn render(
        mut self,
        inline: bool,
    ) -> (Value, Option<crate::dlna::diagnostics::Report>) {
        // Read the rollback files only while rendering explicit diagnostics,
        // after the Host has released its state lock.
        if let Some(check) = self.local_backup {
            self.events["checkpoint_storage"]["local_video_backup_verified"] =
                check.verified().into();
        }
        let report = self.cast.map(|s| s.render());
        if inline && let Some(r) = &report {
            self.events["cast_report"] = r.diagnostics().clone();
            self.events["cast"] = r.diagnostics()["cast"].clone();
        }
        if let Some(snapshot) = self.self_test {
            self.events["cast_self_test"] =
                snapshot.render().diagnostics()["cast_self_test"].clone();
        }
        (self.events, report)
    }
}

#[derive(Default)]
pub(crate) struct NativeSession {
    pub stats: super::stats_v2::schedule::Runtime,
    pub stats_revisions: super::stats_v2::revisions::Revisions,
    pub pacing: pacing::Controller,
    remote_mode: Option<remote_mode::Lease>,
    remote_mode_ended: Option<remote_mode::Lease>,
    remote_mode_return: Option<Value>,
    pub cast: crate::native_host::cast_session::State,
    pub desktop: bool,
    pub local_split_ready: bool,
    sse_frames: [Option<(u64, std::sync::Arc<str>)>; 4],
    pub bbdown_available: bool,
    pub aria2_available: bool,
    pub player_media: crate::native_host::preferences::PlayerMedia,
    pub media_client: String,
    pub network_diagnostics: bool,
    pub user_sync_base_url: String,
    pub sync_failures: VecDeque<crate::native_host::user_sync::SyncFailure>,
    pub sync_reconcile: Option<std::sync::mpsc::SyncSender<()>>,
    pub sync_check: Option<std::sync::Arc<crate::native_host::user_sync::Flight>>,
    pub cache_policy: crate::native_host::preferences::CachePolicy,
    pub cache_usage_bytes: u64,
    pub ui_language: Option<crate::native_host::preferences::UiLanguage>,
    pub library_cooldown_until: Option<std::time::Instant>,
    pub library_refresh_active: bool,
    pub library_refresh_parallel: bool,
    pub library_source_active: bool,
    pub library_source_exclusive: bool,
    pub library_queue: crate::native_host::SourceQueue,
    pub source_edit_revisions: [u64; 2],
    // Written with credential commits; read/consumed with task admission.
    // Failed or delayed callers must never write an intent back afterward.
    pub pending_library_refresh: Option<&'static str>,
    pub startup_library_refresh_attempted: bool,
    pub library_credential_scope: String,
    pub favlist_updated_at: f64,
    pub monthly_refresh_active: bool,
    pub owner_enrichment_attempts: HashMap<String, f64>,
    pub ratings: crate::native_host::ratings::RatingLedger,
    pub upload: crate::native_host::catalog_upload::Upload,
    pub invalid_catalog_deletions: VecDeque<(String, std::time::Instant)>,
    /// Videos that this run has seen without a mark of licensed or paid content. The
    /// download asks about every other one: a saved queue, a backup, an older version.
    pub ordinary_videos: std::collections::HashSet<String>,
    pub remote_export_ready: bool,
    pub startup_warning: String,
    pub updates: crate::native_host::updates::UpdateState,
    pub announcements: crate::announcements::State,
    pub local_output: crate::native_host::native_output::LocalOutput,
    pub ktv: crate::native_host::purek::assistance::Assistance,
    pub host_token: String,
    pub state_epoch: String,
    pub cookie: String,
    pub login_checks: crate::native_host::login::LoginChecks,
    pub login: RuntimeStatusService,
    pub login_generation: Option<u64>,
    pub remote_access: Value,
    pub network: crate::native_host::network::State,
    // Live LAN SSE streams grouped by device, excluding Host and WebRTC peers.
    lan_connections: HashMap<String, usize>,
    pub revision: u64,
    devices: HashMap<String, Device>,
    device_order: VecDeque<String>,
    guest_pool_preferences: HashMap<String, Value>,
    identity_revision: u64,
    claim: Option<Claim>,
    observation: Option<Value>,
    // A scheduling hint only. Never part of playback authority or replay.
    local_cache_hold: Option<u64>,
    // Timing metadata is not part of observation equality: retries keep their anchor.
    observation_anchor: Option<Value>,
    ear_timing: crate::native_host::ear_monitor::TimingDiagnostics,
    pub ear_clock_requests: crate::native_host::ear_monitor::ClockRequests,
    pub ear_listeners: crate::native_host::ear_monitor::Listeners,
    pub ear_transcode: crate::native_host::ear_monitor::transcode::State,
    diagnostics: VecDeque<Value>,
    remote_connection_diagnostics: VecDeque<Value>,
    login_diagnostics: VecDeque<crate::native_host::LoginDiagnostic>,
    library_diagnostics: VecDeque<crate::native_host::LibraryDiagnostic>,
}

/// What a thread outside the lock follows of the playback. It is read several
/// times a second, so the rest of the queue and the history are not copied.
pub(crate) struct CurrentProgram {
    pub session_generation: u64,
    pub current_item: Option<PlaylistItem>,
    pub next_item: Option<PlaylistItem>,
    pub playback_generation: u64,
    /// Changes with every new playback generation except that of a new audio
    /// track, which an output with both tracks open follows in place.
    pub program_epoch: u64,
}

/// What a continuous composited cast shows between songs.
pub(crate) struct NativeCastQueue {
    /// Up to `limit` upcoming items after the current one, in order.
    pub upcoming: Vec<PlaylistItem>,
    /// All of them.
    pub waiting: usize,
    /// The incarnation of each.
    pub identities: Vec<String>,
    pub advance_delay_seconds: i32,
}

impl std::fmt::Debug for NativeSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NativeSession")
            .field("revision", &self.revision)
            .field("device_count", &self.devices.len())
            .field("logged_in", &!self.cookie.is_empty())
            .finish_non_exhaustive()
    }
}

impl NativeSession {
    fn web_claimed(&self, generation: u64) -> bool {
        let claim = self.claim.as_ref();
        claim.is_some_and(|claim| claim.generation == generation)
    }

    /// The page said that its player runs short.
    pub(super) fn web_cache_hold(&self, generation: u64) -> bool {
        self.web_claimed(generation) && self.local_cache_hold == Some(generation)
    }

    /// The page took this song and has not said yet what it does with it.
    pub(super) fn web_unreported(&self, generation: u64) -> bool {
        let known = self.observation.as_ref();
        self.web_claimed(generation) && known.is_none_or(|o| o["playback_generation"] != generation)
    }

    pub(super) fn stats_web_report(&self, item: &str, generation: u64) -> Option<&Value> {
        let claim = self.claim.as_ref()?;
        self.observation.as_ref().filter(|s| {
            claim.generation == generation
                && s["status_sequence"].is_u64()
                && s["playback_generation"] == generation
                && s["item_id"] == item
        })
    }

    pub(crate) fn media_output_projection(
        &self,
        host: bool,
        current: Option<&PlaylistItem>,
    ) -> Value {
        if self.local_output.controller.owns_playback {
            self.local_output
                .controller
                .projection(&self.local_output, host)
        } else {
            self.cast.output_projection(host, current)
        }
    }

    pub(crate) fn host_remote_access(&self) -> Value {
        let mut access = self.remote_access.clone();
        access["connected_count"] = json!(self.lan_connections.len());
        access
    }

    pub(crate) fn installed_app_version(&self) -> Option<String> {
        self.updates.version_label().or_else(|| {
            (!self.announcements.version.is_empty()).then(|| self.announcements.version.clone())
        })
    }

    pub(super) fn reconcile_identities(
        &mut self,
        before: &HashMap<String, String>,
        after: &HashMap<String, String>,
        generation: u64,
    ) {
        let mut changed = false;
        for device in self.devices.values_mut() {
            if device.name.is_empty() {
                continue;
            }
            let next = (device.generation == generation)
                .then(|| before.get(&device.name))
                .flatten()
                .and_then(|id| {
                    after
                        .iter()
                        .find(|(_, candidate)| *candidate == id)
                        .map(|(name, _)| name.clone())
                });
            match next {
                Some(name) if name != device.name => {
                    device.name = name;
                    changed = true;
                }
                Some(_) => {}
                None => {
                    device.name.clear();
                    device.generation = 0;
                    changed = true;
                }
            }
        }
        if changed {
            self.identity_revision = self.identity_revision.saturating_add(1);
        }
    }

    fn identity_marker(&self, generation: u64) -> String {
        format!("native-{generation}-{}", self.identity_revision)
    }
}

#[derive(Debug)]
struct Device {
    name: String,
    generation: u64,
}

#[derive(Debug)]
struct Claim {
    client: String,
    generation: u64,
    incarnation: String,
    artifact: String,
}

#[derive(Clone)]
pub(crate) struct Identity {
    pub token: String,
    pub loopback: bool,
    pub client: String,
}

/// The AppState is a process-wide singleton, so the unit tests that own it must
/// run one at a time. Without this the parallel test threads observe each
/// other's native session, storage lock and background leases.
#[cfg(test)]
pub(crate) static GLOBAL_APP_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn state_changes() -> &'static tokio::sync::Notify {
    static CHANGES: OnceLock<tokio::sync::Notify> = OnceLock::new();
    CHANGES.get_or_init(tokio::sync::Notify::new)
}

thread_local! {
    static STATE_TIME: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}
/// How long this thread has waited for the state and worked on it, in all.
pub(crate) fn state_time() -> Duration {
    STATE_TIME.get()
}

pub(crate) fn with_app<T>(
    action: impl FnOnce(&mut AppState) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let begun = Instant::now();
    let result = APP_STATE
        .get_or_init(|| Mutex::new(AppState::default()))
        .lock()
        .map_err(|_| ApiError::new(503, "state_unavailable", "Rust 状态锁不可用"))
        .and_then(|mut state| apply_native_action(&mut state, action));
    STATE_TIME.set(STATE_TIME.get() + begun.elapsed());
    result
}

// Transport destructors must release their leases even when a client cancels.
// Return the untouched action on contention so the caller can move only that
// cleanup to a blocking worker, retaining the ordinary immediate-release path.
pub(crate) fn try_with_app<T, F>(action: F) -> Result<Result<T, ApiError>, F>
where
    F: FnOnce(&mut AppState) -> Result<T, ApiError>,
{
    match APP_STATE
        .get_or_init(|| Mutex::new(AppState::default()))
        .try_lock()
    {
        Ok(mut state) => Ok(apply_native_action(&mut state, action)),
        Err(std::sync::TryLockError::WouldBlock) => Err(action),
        Err(std::sync::TryLockError::Poisoned(_)) => Ok(Err(ApiError::new(
            503,
            "state_unavailable",
            "Rust 状态锁不可用",
        ))),
    }
}

fn apply_native_action<T>(
    state: &mut AppState,
    action: impl FnOnce(&mut AppState) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let before = state.native_session.revision;
    let result = action(state);
    state.stats_signal();
    state.revoke_stale_pacing();
    state.review_show();
    if let Some(data) = &state.data {
        state
            .native_session
            .pacing
            .gate
            .set_enabled(data.cast_pacing.enabled);
    }
    if state.native_session.revision != before {
        state_changes().notify_waiters();
    }
    result
}

pub(crate) fn text(body: &Value, key: &str) -> Result<String, ApiError> {
    body.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 4096)
        .map(str::to_owned)
        .ok_or_else(|| ApiError::invalid(format!("缺少或无效的 {key}")))
}

pub(crate) fn positive(body: &Value, key: &str) -> Result<u64, ApiError> {
    body.get(key)
        .and_then(Value::as_u64)
        .filter(|v| *v > 0 && *v <= MAX_SAFE_JSON_INTEGER)
        .ok_or_else(|| ApiError::invalid(format!("缺少或无效的 {key}")))
}

fn number(body: &Value, key: &str) -> Result<f64, ApiError> {
    body.get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && v.abs() <= PLAYER_STATUS_MAX_SECONDS)
        .ok_or_else(|| ApiError::invalid(format!("缺少或无效的 {key}")))
}

impl AppState {
    pub(crate) fn native_ear_enabled(&self) -> Result<bool, ApiError> {
        self.data
            .as_ref()
            .map(|data| data.player_settings.ear_monitor_enabled)
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host 尚未初始化"))
    }

    pub(crate) fn native_ear_authorize(&self, identity: &Identity) -> Result<String, ApiError> {
        if self.native_authorize(identity, false)? {
            return Err(ApiError::new(
                403,
                "ear_monitor_unavailable",
                "耳机原唱垫音只供局域网 Remote 使用",
            ));
        }
        let digest = device_digest(&identity.token);
        // The same registration the Remote is shown (`native_identity`): a
        // device record of this session, or this session's saved registration.
        // The in-memory record is gone after a Host restart that continues the
        // session, and a still-open Remote reconnects without re-entering
        // /remote. A new session clears saved registrations, so it still
        // requires registering again.
        if self.native_ktv_identity(identity).is_none() {
            return Err(ApiError::new(
                403,
                "ear_monitor_unavailable",
                "请在当前会话中重新登记",
            ));
        }
        if !self.native_ear_enabled()? {
            return Err(ApiError::new(
                403,
                "ear_monitor_disabled",
                "Host 已关闭耳机原唱垫音",
            ));
        }
        Ok(digest)
    }

    pub(crate) fn stats_revision(&self) -> Result<u64, ApiError> {
        Ok(self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host 尚未初始化"))?
            .revision)
    }

    #[cfg(test)]
    pub(crate) fn stats_events(&self) -> Vec<super::play_stats::Event> {
        self.stats_events_for(RecordScope::Host).0
    }

    // Track local entries even when filtering them out. Only those revisions
    // need to partition the device summary by local visibility.
    pub(crate) fn stats_events_for(
        &self,
        scope: RecordScope,
    ) -> (Vec<super::play_stats::Event>, bool) {
        let Some(data) = &self.data else {
            return (Vec::new(), false);
        };
        let mut has_local = false;
        let events = data
            .session_archives
            .iter()
            .filter(|a| a.file_name != data.session_played_file)
            .map(|a| &a.items)
            .chain(std::iter::once(&data.session_played))
            .enumerate()
            .flat_map(|(session, entries)| entries.iter().map(move |e| (session, e)))
            .filter(|(_, e)| {
                let local = e.media_source.as_ref().is_some_and(MediaSource::is_local);
                has_local |= local;
                !local || scope.includes_local()
            })
            .map(|(session, e)| super::play_stats::Event {
                session,
                song_key: bilikara_rust::media_source::stats_song_key(&e.key, &e.bvid).to_owned(),
                page: e.page,
                bvid: e.bvid.clone(),
                title: if e.title.is_empty() {
                    e.display_title.clone()
                } else {
                    e.title.clone()
                },
                cover_url: e.cover_url.clone(),
                owner_name: e.owner_name.clone(),
                singer_key: String::new(),
                singer_name: e.requester_name.clone(),
                at: e.played_at,
                threshold: e.threshold_reached,
            })
            .collect();
        (events, has_local)
    }

    pub(crate) fn native_session_archives(&self) -> Vec<SessionArchiveSeed> {
        self.data
            .as_ref()
            .map(|data| data.session_archives.clone())
            .unwrap_or_default()
    }

    pub(crate) fn native_session_choice_pending(&self) -> bool {
        self.data
            .as_ref()
            .is_some_and(|data| data.native_session_choice_pending)
    }

    pub(crate) fn native(&mut self) -> &mut NativeSession {
        &mut self.native_session
    }

    pub(crate) fn native_ear_transcode(
        &self,
    ) -> &crate::native_host::ear_monitor::transcode::State {
        &self.native_session.ear_transcode
    }

    pub(crate) fn native_ear_artifacts(&self) -> std::collections::HashSet<String> {
        self.data
            .as_ref()
            .into_iter()
            .flat_map(|data| data.current_item.iter().chain(&data.playlist))
            .filter(|item| item.cache_status == "ready")
            .map(|item| item.artifact_set_id.clone())
            .collect()
    }

    pub(crate) fn native_authorize(
        &self,
        identity: &Identity,
        host_only: bool,
    ) -> Result<bool, ApiError> {
        let session = &self.native_session;
        let host = identity.loopback
            && !session.host_token.is_empty()
            && identity.token == session.host_token;
        let digest = device_digest(&identity.token);
        let registered = self
            .data
            .as_ref()
            .is_some_and(|data| data.remote_identities.contains_key(&digest));
        if host || (!host_only && (session.devices.contains_key(&digest) || registered)) {
            Ok(host)
        } else {
            Err(ApiError::new(403, "forbidden", "请重新打开手机点歌页面"))
        }
    }

    pub(crate) fn native_ktv_identity(&self, identity: &Identity) -> Option<(String, String, u64)> {
        if self.native_authorize(identity, false).ok()? {
            return None;
        }
        let data = self.data.as_ref()?;
        let name = self.native_registered_name(&device_digest(&identity.token))?;
        Some((
            name.to_owned(),
            data.session_user_ids.get(name)?.clone(),
            data.session_generation,
        ))
    }

    /// The current registration of a Remote device digest: its device record
    /// of this session generation, or this session's saved registration (the
    /// only one left after a Host restart that continues the session). The name
    /// must still be a session user. Ear-monitor authorization (through
    /// `native_ktv_identity`) and the Host's ear-listener snapshot share it.
    fn native_registered_name(&self, digest: &str) -> Option<&str> {
        let data = self.data.as_ref()?;
        let name = self
            .native_session
            .devices
            .get(digest)
            .filter(|d| d.generation == data.session_generation)
            .map(|d| d.name.as_str())
            .or_else(|| data.remote_identities.get(digest).map(String::as_str))?;
        data.session_user_ids.contains_key(name).then_some(name)
    }

    /// Test support: the in-memory device records a Host restart loses, while
    /// saved registrations remain.
    #[cfg(test)]
    pub(crate) fn native_forget_device_records(&mut self) {
        self.native_session.devices.clear();
        self.native_session.device_order.clear();
    }

    pub(crate) fn native_ktv_internet(
        &self,
    ) -> Vec<crate::native_host::purek::assistance::InternetPresence> {
        self.internet_remote_peers
            .ktv_peers()
            .into_iter()
            .map(|(peer, epoch, name)| {
                let identity = name.and_then(|name| {
                    let data = self.data.as_ref()?;
                    Some((
                        name.clone(),
                        data.session_user_ids.get(&name)?.clone(),
                        data.session_generation,
                    ))
                });
                (peer, epoch, identity)
            })
            .collect()
    }

    pub(crate) fn native_ktv_user_exists(&self, id: &str, generation: u64) -> bool {
        self.data.as_ref().is_some_and(|data| {
            data.session_generation == generation
                && data.session_user_ids.values().any(|current| current == id)
        })
    }

    pub(crate) fn native_open_lan_connection(
        &mut self,
        identity: &Identity,
    ) -> Result<Option<String>, ApiError> {
        if self.native_authorize(identity, false)? {
            return Ok(None);
        }
        let key = device_digest(&identity.token);
        let streams = self
            .native_session
            .lan_connections
            .entry(key.clone())
            .or_default();
        *streams += 1;
        if *streams == 1 {
            self.native_session.revision += 1;
        }
        Ok(Some(key))
    }

    pub(crate) fn native_close_lan_connection(&mut self, key: &str) {
        if let Some(streams) = self.native_session.lan_connections.get_mut(key) {
            *streams -= 1;
            if *streams == 0 {
                self.native_session.lan_connections.remove(key);
                self.native_session.revision += 1;
            }
        }
    }

    pub(crate) fn native_join_remote(
        &mut self,
        existing_token: &str,
        new_token: String,
    ) -> Result<String, ApiError> {
        let digest = device_digest(existing_token);
        if self.native_session.devices.contains_key(&digest) {
            self.native_session
                .device_order
                .retain(|key| key != &digest);
            self.native_session.device_order.push_back(digest);
            return Ok(existing_token.to_owned());
        }
        while self.native_session.devices.len() >= MAX_REMOTE_DEVICES {
            let Some(oldest) = self.native_session.device_order.pop_front() else {
                break;
            };
            self.native_session.devices.remove(&oldest);
            self.native_session
                .guest_pool_preferences
                .remove(&format!("device:{oldest}"));
        }
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host 尚未初始化"))?;
        if let Some(name) = data.remote_identities.get(&digest) {
            self.native_session.device_order.push_back(digest.clone());
            self.native_session.devices.insert(
                digest,
                Device {
                    name: name.clone(),
                    generation: data.session_generation,
                },
            );
            return Ok(existing_token.to_owned());
        }
        let digest = device_digest(&new_token);
        self.native_session.device_order.push_back(digest.clone());
        self.native_session.devices.insert(
            digest,
            Device {
                name: String::new(),
                generation: 0,
            },
        );
        Ok(new_token)
    }

    pub(crate) fn native_identity(&self, identity: &Identity) -> Result<Value, ApiError> {
        self.native_authorize(identity, false)?;
        let snapshot = self.native_core_snapshot()?;
        let name = self
            .native_session
            .devices
            .get(&device_digest(&identity.token))
            .filter(|device| {
                device.generation == snapshot.session_generation
                    && snapshot.session_users.contains(&device.name)
            })
            .map(|device| device.name.as_str())
            .or_else(|| {
                self.data
                    .as_ref()?
                    .remote_identities
                    .get(&device_digest(&identity.token))
                    .map(String::as_str)
            })
            .unwrap_or("");
        Ok(
            json!({"registered":!name.is_empty(),"name":name,"user_id":self.data.as_ref().and_then(|data| data.session_user_ids.get(name)),"session_id":self.native_session.identity_marker(snapshot.session_generation)}),
        )
    }

    pub(crate) fn native_register(
        &mut self,
        identity: &Identity,
        body: &Value,
        rename: bool,
        now: f64,
    ) -> Result<Value, ApiError> {
        if !self.native_authorize(identity, false)? {
            self.native_join_remote(&identity.token, identity.token.clone())?;
        }
        let snapshot = self.native_core_snapshot()?;
        let name = normalize_session_user_name(&text(body, "name")?);
        let current = self
            .native_session
            .devices
            .get(&device_digest(&identity.token))
            .filter(|device| {
                device.generation == snapshot.session_generation
                    && snapshot.session_users.contains(&device.name)
            })
            .map(|d| d.name.clone())
            .unwrap_or_default();
        if rename && current.is_empty() {
            return Err(ApiError::new(403, "identity_required", "请先登记点歌人"));
        }
        if rename
            && (body["expected_name"]
                .as_str()
                .is_some_and(|expected| expected != current)
                || body["user_id"].as_str().is_some_and(|id| {
                    !snapshot
                        .session_user_entries
                        .iter()
                        .any(|user| user.id == id && user.name == current)
                }))
        {
            return Err(ApiError::new(
                409,
                "session_users_changed",
                "用户名已更新，请重新打开修改",
            ));
        }
        if !rename
            && snapshot.session_users.contains(&name)
            && current != name
            && body["claim"] != true
        {
            let mut error = ApiError::new(409, "session_user_already_exists", "该用户已存在");
            error.extra = json!({"name":name});
            return Err(error);
        }
        let digest = device_digest(&identity.token);
        let guest_key = format!("device:{digest}");
        self.native_execute(AppStateRequest::RegisterRemoteUser {
            schema_version: 1,
            name: name.clone(),
            current_name: rename.then_some(current),
            digest: digest.clone(),
            resident_devices: self.native_session.device_order.iter().cloned().collect(),
            guest_config: self
                .native_session
                .guest_pool_preferences
                .get(&guest_key)
                .cloned(),
            now,
        })?;
        self.native_session
            .guest_pool_preferences
            .remove(&guest_key);
        if let Some(device) = self.native_session.devices.get_mut(&digest) {
            device.name = name;
            device.generation = snapshot.session_generation;
            self.native_session.revision += 1;
        }
        self.native_identity(identity)
    }

    pub(crate) fn native_requester(
        &self,
        identity: &Identity,
        requested: &str,
    ) -> Result<String, ApiError> {
        if self.native_authorize(identity, false)? {
            return Ok(requested.to_owned());
        }
        let identity = self.native_identity(identity)?;
        if identity["registered"] != true {
            return Err(ApiError::new(403, "identity_required", "请先登记点歌人"));
        }
        Ok(identity["name"].as_str().unwrap_or_default().to_owned())
    }

    pub(crate) fn native_pool_key(
        &self,
        identity: &Identity,
        requested: &str,
    ) -> Result<String, ApiError> {
        let host = self.native_authorize(identity, false)?;
        let name = if host {
            normalize_session_user_name(requested)
        } else {
            self.native_identity(identity)?["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        if !name.is_empty() {
            if !self
                .data
                .as_ref()
                .is_some_and(|data| data.session_users.contains(&name))
            {
                return Err(ApiError::new(
                    400,
                    "session_user_not_found",
                    "请选择本场用户",
                ));
            }
            return Ok(format!("user:{name}"));
        }
        if host && let Some(peer) = identity.client.strip_prefix("native-internet:") {
            return Ok(format!("peer:{peer}"));
        }
        Ok(if host {
            "host".into()
        } else {
            format!("device:{}", device_digest(&identity.token))
        })
    }

    pub(crate) fn native_pool_config(&self, key: &str, legacy_default: &Value) -> Value {
        if let Some(config) = self.native_session.guest_pool_preferences.get(key) {
            return config.clone();
        }
        self.data
            .as_ref()
            .and_then(|data| {
                data.gatcha_pool_preferences
                    .get(key)
                    .or_else(|| data.gatcha_pool_preferences.get(":default"))
            })
            .cloned()
            .unwrap_or_else(|| legacy_default.clone())
    }

    pub(crate) fn native_migrate_pool_default(&mut self, config: Value) -> Result<(), ApiError> {
        if !self
            .data
            .as_ref()
            .is_some_and(|data| data.gatcha_pool_preferences.contains_key(":default"))
        {
            self.native_save_pool_config(":default".into(), config)?;
        }
        Ok(())
    }

    pub(crate) fn native_save_pool_config(
        &mut self,
        key: String,
        config: Value,
    ) -> Result<(), ApiError> {
        let mut normalized = crate::gatcha_repository::normalize_pool_config(&config);
        normalized["scope"] = json!(config["scope"].as_str().unwrap_or("pool"));
        let config = normalized;
        if key.starts_with("device:") || key.starts_with("peer:") {
            if key
                .strip_prefix("device:")
                .is_some_and(|digest| !self.native_session.devices.contains_key(digest))
            {
                return Err(ApiError::new(
                    403,
                    "identity_required",
                    "请重新打开手机点歌页面",
                ));
            }
            if self.native_session.guest_pool_preferences.len() >= MAX_REMOTE_DEVICES
                && !self
                    .native_session
                    .guest_pool_preferences
                    .contains_key(&key)
                && let Some(oldest) = self
                    .native_session
                    .guest_pool_preferences
                    .keys()
                    .min()
                    .cloned()
            {
                self.native_session.guest_pool_preferences.remove(&oldest);
            }
            self.native_session
                .guest_pool_preferences
                .insert(key, config);
            self.native_session.revision += 1;
            return Ok(());
        }
        let mut next = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host 尚未初始化"))?
            .clone();
        next.gatcha_pool_preferences.insert(key, config);
        self.persist_native(&next)
            .map_err(|e| ApiError::new(503, e.kind, e.message))?;
        self.data = Some(next);
        self.native_session.revision += 1;
        Ok(())
    }

    pub(crate) fn native_core_snapshot(&self) -> Result<AppSnapshot, ApiError> {
        self.data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Rust Host 尚未初始化"))?
            .snapshot()
            .map_err(|_| ApiError::new(500, "snapshot", "无法读取 Rust 状态"))
    }

    pub(crate) fn native_output_control(&self) -> Option<Value> {
        self.player_control_head()
    }

    pub(crate) fn native_clear_output_controls(&mut self) {
        self.player_controls.clear();
        // Ownership changes discard the old handback, unlike individual
        // Web ACKs. A fresh resume_local publication starts its own wait.
        self.native_session.cast.resume_status_pending = false;
    }

    pub(crate) fn native_output_audio_facts(&self) -> Result<OutputAudioFacts, ApiError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Rust Host 尚未初始化"))?;
        let item = data
            .current_item
            .as_ref()
            .ok_or_else(|| ApiError::new(409, "output_media", "当前没有歌曲"))?;
        let av_delay = data.av_snapshot();
        Ok(OutputAudioFacts {
            source: (
                item.id.clone(),
                item.item_incarnation_id.clone(),
                item.artifact_set_id.clone(),
                data.playback_generation,
            ),
            track: item.selected_audio_variant_id.clone(),
            cache_ready: item.cache_status == "ready",
            settings: PlayerSettingsSnapshot {
                ear_monitor_enabled: data.player_settings.ear_monitor_enabled,
                cast_download_pacing_enabled: data.cast_pacing.enabled,
                cast_download_pacing_version: data.cast_pacing.version,
                av_offset_ms: av_delay.effective_delay_ms,
                av_delay,
                volume_percent: data.player_settings.volume_percent,
                is_muted: data.player_settings.is_muted,
                song_advance_delay_seconds: data.player_settings.song_advance_delay_seconds,
                default_audio_track: data.player_settings.default_audio_track,
                key_shift: data.player_settings.key_shift,
            },
        })
    }

    pub(crate) fn native_execute_from(
        &mut self,
        command: AppStateRequest,
        host: bool,
        identity: &Identity,
    ) -> Result<Value, ApiError> {
        let actor = if host {
            QueueActor::Host
        } else {
            QueueActor::LanRemote
        };
        let previous = std::mem::replace(&mut self.queue_actor, actor);
        let result = self.native_execute_for(command, Some((host, identity)));
        self.queue_actor = previous;
        result
    }

    /// Fails while the Host has no session yet.
    pub(crate) fn current_program(&self) -> Result<CurrentProgram, ApiError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host is not initialized"))?;
        Ok(CurrentProgram {
            session_generation: data.session_generation,
            current_item: data.current_item.clone(),
            next_item: data.playlist.first().cloned(),
            playback_generation: data.playback_generation,
            program_epoch: self.native_session.local_output.program_epoch,
        })
    }

    /// Tells a running composited cast what it may still do.
    pub(crate) fn review_show(&mut self) {
        let program = self.native_session.local_output.program_epoch;
        let current = self
            .data
            .as_ref()
            .and_then(|data| data.current_item.as_ref());
        self.native_session.cast.review_show(program, current);
    }

    /// Whether the program that a worker took up with `generation` is still the
    /// one to play. Otherwise the result of its work is void.
    pub(crate) fn is_current_program(&self, generation: u64) -> bool {
        self.data
            .as_ref()
            .is_some_and(|data| data.playback_generation == generation)
    }

    pub(crate) fn native_receiver_connection_matches(&self, expected: u64) -> bool {
        self.native_session.cast.receiver_volume_connection() == Some(expected)
    }

    pub(super) fn execute_receiver_volume(&mut self, request: AppStateRequest) -> AppStateResponse {
        let Some(data) = self.data.as_ref() else {
            return uninitialized_response();
        };
        let unavailable = || {
            execute_error_response(rejected(
                "cast_volume_unavailable",
                "Receiver volume control is unavailable",
            ))
        };
        let cast = &mut self.native_session.cast;
        if cast.volume_control() != Some("receiver") {
            return unavailable();
        }
        use crate::app_state::cast::session_ends::{VolumeAction, VolumePath};
        let kind = if matches!(request, AppStateRequest::SetMuted { .. }) {
            VolumeAction::Mute
        } else {
            VolumeAction::Volume
        };
        let previous = cast.requested_receiver_volume();
        let (level, value) = match request {
            AppStateRequest::SetVolume {
                volume_percent,
                expected_item_incarnation_id,
                ..
            } => {
                if let Err(error) =
                    validate_volume_item(data, expected_item_incarnation_id.as_deref())
                {
                    return execute_error_response(error);
                }
                let percent = volume_percent.clamp(0, 100) as u8;
                let level = crate::native_host::cast_session::ReceiverLevel {
                    percent,
                    muted: previous.is_some_and(|level| level.muted),
                };
                (level, json!(percent))
            }
            AppStateRequest::SetMuted { is_muted, .. } => {
                let Some(mut level) = previous else {
                    return unavailable();
                };
                level.muted = is_muted;
                (level, json!(is_muted))
            }
            _ => unreachable!("only volume and mute commands are routed here"),
        };
        if cast.enqueue_receiver_volume(level) {
            cast.note_volume(kind, VolumePath::Receiver);
            self.native_session.revision += 1;
        }
        let mut response = self.execute_inner(AppStateRequest::Snapshot { schema_version: 1 });
        if let AppStateResponse::Success(success) = &mut response {
            success.result = json!({"value": value});
        }
        response
    }

    pub(crate) fn native_cast_file_candidate(
        &self,
        item_id: &str,
        incarnation: &str,
        variant: &str,
        generation: u64,
    ) -> Result<PlaylistItem, ApiError> {
        let data = self
            .data
            .as_ref()
            .filter(|data| data.playback_generation == generation)
            .ok_or_else(|| ApiError::new(409, "stale_player", "Playback changed"))?;
        let item = data
            .current_item
            .as_ref()
            .filter(|item| item.id == item_id && item.item_incarnation_id == incarnation)
            .ok_or_else(|| ApiError::new(409, "stale_player", "Playback changed"))?;
        let mut candidate = audio_supplement::selection_candidate(data, item, variant)
            .unwrap_or_else(|| item.clone());
        if !candidate.audio_variants.iter().any(|entry| {
            entry["id"] == variant
                && entry["audio_url"]
                    .as_str()
                    .is_some_and(|url| !url.is_empty())
        }) {
            return Err(ApiError::new(
                409,
                "cast_track_not_cached",
                "Cache the audio track before switching on this receiver",
            ));
        }
        candidate.selected_audio_variant_id = variant.to_owned();
        Ok(candidate)
    }

    pub(crate) fn native_cast_queue(&self, limit: usize) -> Result<NativeCastQueue, ApiError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host is not initialized"))?;
        Ok(NativeCastQueue {
            upcoming: data.playlist.iter().take(limit).cloned().collect(),
            waiting: data.playlist.len(),
            identities: (data.playlist.iter())
                .map(|item| item.item_incarnation_id.clone())
                .collect(),
            advance_delay_seconds: data.player_settings.song_advance_delay_seconds,
        })
    }

    pub(crate) fn native_execute(&mut self, command: AppStateRequest) -> Result<Value, ApiError> {
        self.native_execute_for(command, None)
    }

    fn native_execute_for(
        &mut self,
        mut command: AppStateRequest,
        recipient: Option<(bool, &Identity)>,
    ) -> Result<Value, ApiError> {
        if matches!(
            &command,
            AppStateRequest::IssuePlayerControl { .. }
                | AppStateRequest::RestartPlaybackProgram { .. }
                | AppStateRequest::MoveToFront { .. }
                | AppStateRequest::AdvanceToNext { .. }
        ) {
            self.native_remote_mode_guard()?;
        }
        // Native checkpoints own the archive contents. The legacy file adapter
        // supplies its own freshly read archive; its missing/invalid result must
        // continue to revoke the offer instead of reusing a stale cached copy.
        if let AppStateRequest::ContinuePreviousSession { archive, .. } = &mut command
            && archive.is_none()
        {
            *archive = self
                .data
                .as_ref()
                .and_then(|data| data.previous_session.clone());
        }
        if self.native_session.desktop {
            match &mut command {
                AppStateRequest::AdvanceToNext { reset_av_delay, .. }
                | AppStateRequest::RemoveItem { reset_av_delay, .. }
                | AppStateRequest::DeferCurrentItem { reset_av_delay, .. }
                | AppStateRequest::MoveToFront { reset_av_delay, .. }
                | AppStateRequest::SetCurrentItem { reset_av_delay, .. } => {
                    *reset_av_delay = self.native_session.cache_policy.reset_offset_on_next
                }
                _ => {}
            }
        }
        let reset_runtime = matches!(&command, AppStateRequest::ResetRuntime { .. });
        let mut reply = match self.execute(command) {
            AppStateResponse::Success(success) => Ok(success.result),
            AppStateResponse::Failure(AppStateFailure { error, .. }) => {
                let status = match error.kind.as_str() {
                    "player_busy" => 429,
                    "invalid_player_control"
                    | "invalid_session_user"
                    | "duplicate_session_user"
                    | "too_many_session_users" => 400,
                    _ => 409,
                };
                let mut failure = ApiError::new(status, &error.kind, error.message);
                failure.extra = error.details.unwrap_or_else(|| json!({}));
                Err(failure)
            }
        };
        if reset_runtime && reply.is_ok() {
            self.native_session.library_queue.clear();
            self.native_session.guest_pool_preferences.clear();
            // Python rotated the identity registry on data reset. Invalidating
            // names alone leaves old tokens occupying every Remote device slot.
            self.native().devices.clear();
            self.native().device_order.clear();
        }
        // Core details can carry an unfiltered AppSnapshot alongside the
        // normal response. Keep the legacy slot, but only populate it for
        // a known recipient, under the mutation lock that produced it.
        let payload = match &mut reply {
            Ok(value) => value,
            Err(error) => &mut error.extra,
        };
        if let Some(snapshot) = payload.get_mut("snapshot") {
            *snapshot = recipient
                .and_then(|(host, identity)| self.native_snapshot_for_client(host, identity).ok())
                .unwrap_or(Value::Null);
        }
        reply
    }

    pub(crate) fn native_sse_frame(
        &mut self,
        host: bool,
    ) -> Result<(u64, std::sync::Arc<str>), ApiError> {
        self.native_sse_frame_for(self.record_scope(host), host)
    }

    fn may_see_covers(&self, host: bool, identity: &Identity) -> bool {
        !identity.client.starts_with("native-internet:")
            && (host || self.native_ktv_identity(identity).is_some())
    }

    pub(crate) fn native_sse_frame_for_client(
        &mut self,
        host: bool,
        identity: &Identity,
    ) -> Result<(u64, std::sync::Arc<str>), ApiError> {
        let covers = self.may_see_covers(host, identity);
        if host && !covers {
            return Err(ApiError::invalid("invalid_request"));
        }
        if !host && covers {
            return self.native_sse_frame_for(self.record_scope(false), true);
        }
        self.native_sse_frame(host)
    }

    fn native_sse_frame_for(
        &mut self,
        scope: RecordScope,
        covers: bool,
    ) -> Result<(u64, std::sync::Arc<str>), ApiError> {
        let revision = self
            .data
            .as_ref()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host 尚未初始化"))?
            .revision
            .saturating_add(self.native_session.revision)
            .saturating_add(self.player_controls.revision);
        let index = match scope {
            RecordScope::Host => 0,
            RecordScope::Lan { allow_local: true } if covers => 3,
            RecordScope::Lan { allow_local: true } => 1,
            RecordScope::Lan { allow_local: false } => 2,
            RecordScope::Public => return Err(ApiError::invalid("invalid_request")),
        };
        if let Some((cached, frame)) = &self.native_session.sse_frames[index]
            && *cached == revision
        {
            return Ok((revision, frame.clone()));
        }
        let value = self.project_snapshot(scope, covers)?;
        let frame: std::sync::Arc<str> = format!("event: state\ndata: {value}\n\n").into();
        self.native_session.sse_frames[index] = Some((revision, frame.clone()));
        Ok((revision, frame))
    }

    pub(crate) fn native_snapshot(&self, host: bool) -> Result<Value, ApiError> {
        self.native_snapshot_for(self.record_scope(host))
    }

    pub(crate) fn native_snapshot_for_client(
        &self,
        host: bool,
        identity: &Identity,
    ) -> Result<Value, ApiError> {
        self.project_snapshot(self.record_scope(host), self.may_see_covers(host, identity))
    }

    pub(crate) fn native_snapshot_for(&self, scope: RecordScope) -> Result<Value, ApiError> {
        self.project_snapshot(scope, scope == RecordScope::Host)
    }

    fn project_snapshot(&self, scope: RecordScope, covers: bool) -> Result<Value, ApiError> {
        let host = scope == RecordScope::Host;
        let mut snapshot = self.native_core_snapshot()?;
        // Python's to_dict cleaned only the public projection. Preserve the raw
        // titles in authoritative records and apply the same Rust policy here.
        for item in snapshot
            .current_item
            .iter_mut()
            .chain(snapshot.playlist.iter_mut())
        {
            if item.media_source.is_local() {
                continue;
            }
            item.display_title = bilikara_rust::clean_display_title(
                &item.title,
                &item.display_title,
                &item.part_title,
            );
        }
        for item in snapshot
            .history
            .iter_mut()
            .chain(snapshot.session_history.iter_mut())
        {
            if item.source().is_local() {
                continue;
            }
            item.display_title = bilikara_rust::clean_display_title(
                &item.title,
                &item.display_title,
                &item.part_title,
            );
        }
        let current = snapshot.current_item.as_ref();
        let export_preview = matches!(scope, RecordScope::Lan { allow_local: false })
            .then(|| crate::native_host::played_export_preview(&snapshot.session_played));
        if !scope.includes_local() {
            restrict_rating_window(
                &mut snapshot.session_played,
                current.map(|item| item.id.as_str()),
            );
        }
        for item in &mut snapshot.session_played {
            if item.source().is_local() {
                continue;
            }
            item.display_title = bilikara_rust::clean_display_title(
                &item.title,
                &item.display_title,
                &item.part_title,
            );
        }
        let previous = snapshot
            .session_played
            .iter()
            .rev()
            .find(|play| current.is_none_or(|item| item.id != play.item_id));
        let current_rating_play = current
            .filter(|item| item.media_source.is_bilibili())
            .map(|item| item.id.as_str());
        let previous_rating_play = previous
            .filter(|play| play.source().is_bilibili())
            .map(|play| play.item_id.clone());
        if !scope.includes_local() {
            snapshot.history.retain(|entry| !entry.source().is_local());
            snapshot
                .session_history
                .retain(|entry| !entry.source().is_local());
            if let Some(data) = self.data.as_ref() {
                snapshot.backup = data.backup_summary(false);
                // A hidden restore candidate must look just like an absent
                // one, including the backup time and playback mode.
                if snapshot.backup.playlist_count == Some(0) {
                    snapshot.backup.available = false;
                    snapshot.backup.playlist_count = None;
                    snapshot.backup.updated_at = None;
                    snapshot.backup.playback_mode = None;
                }
                snapshot.previous_session.item_count = data
                    .previous_session
                    .as_ref()
                    .map(|s| s.items.iter().filter(|i| !i.source().is_local()).count())
                    .filter(|count| *count > 0);
                snapshot.previous_session.available =
                    snapshot.previous_session.item_count.is_some();
            }
            if current.is_some_and(|item| item.media_source.is_local()) {
                snapshot.playback_program = None;
            }
        }
        // The backup preview is a Host-only control. A Remote can observe
        // the visible count, never the names of songs outside this queue.
        if !host {
            snapshot.backup.preview_titles.clear();
        }
        let mut value = serde_json::to_value(&snapshot)
            .map_err(|_| ApiError::invalid("无法序列化 Host 状态"))?;
        if let Some(preview) = export_preview {
            value["played_export_preview"] = preview;
        }
        if let RecordScope::Lan { allow_local } = scope {
            value["played_stats_revision"] = json!(self.played_stats_revision(allow_local));
        }
        if scope.includes_local() {
            // Resolve from the current search binding, never the checkpoint.
            let with_cover = |mut row: Value, source: &MediaSource| {
                if covers
                    && let MediaSource::Local { file_id, .. } = source
                    && let Some(id) = self
                        .local_video
                        .as_ref()
                        .and_then(|lib| lib.cover_id(file_id, host))
                {
                    row["local_video"]["cover"] = Value::String(id);
                }
                row
            };
            let ear = snapshot.player_settings.ear_monitor_enabled;
            if let Some(item) = current.filter(|item| item.media_source.is_local()) {
                value["current_item"] = with_cover(
                    self.local_queue_row(item, host, Some(true), ear),
                    &item.media_source,
                );
            }
            for (i, item) in snapshot.playlist.iter().enumerate() {
                if item.media_source.is_local() {
                    value["playlist"][i] = with_cover(
                        self.local_queue_row(item, host, Some(false), ear && i == 0),
                        &item.media_source,
                    );
                }
            }
            if !host {
                for (i, entry) in snapshot.session_played.iter().enumerate() {
                    if entry.source().is_local() {
                        value["session_played"][i] = json!({"item_id":entry.item_id,"key":entry.key,
                            "display_title":entry.display_title,"played_at":entry.played_at,
                            "threshold_reached":entry.threshold_reached,"requester_name":entry.requester_name});
                    }
                }
            }
            for (key, entries) in [
                ("history", &snapshot.history),
                ("session_history", &snapshot.session_history),
            ] {
                for (i, entry) in entries.iter().enumerate() {
                    if entry.source().is_local() {
                        value[key][i] =
                            with_cover(self.local_history_row(entry, host), &entry.source());
                    }
                }
            }
        } else {
            let ear_monitor = snapshot.player_settings.ear_monitor_enabled;
            if let Some(item) = current.filter(|item| item.media_source.is_local()) {
                value["current_item"] = projected_local_controls(item, scope, ear_monitor);
            }
            for (index, item) in snapshot.playlist.iter().enumerate() {
                if item.media_source.is_local() {
                    value["playlist"][index] =
                        projected_local_controls(item, scope, ear_monitor && index == 0);
                }
            }
        }
        value["automatic_volume"]["host_controls"] = json!(host);
        if !host && let Some(v) = value["automatic_volume"].as_object_mut() {
            v.remove("context");
            v.remove("can_reference");
            v.remove("can_resume");
        }
        let session = &self.native_session;
        if host {
            let sync = self.sync_store()?;
            value["user_sync"] = json!({"generation":sync.generation,"status":sync.label(),"enabled":sync.enabled(),
                "allow_remote_names":sync.shared_account().is_some(), "qr_prompt":sync.qr_prompt,
                "singer_capacity_reached":sync.singer_capacity_reached()});
            sync.project_delete(&mut value["user_sync"]);
            if self.stats_enabled() {
                let context = self.stats_context(bilikara_rust::account_stats::Viewer::Host)?;
                value["user_sync"]["stats_v2_status"] = json!(context.status());
                value["user_sync"]["erase_rejected"] = json!(context.erase_rejected());
                context.project_sync(&mut value["user_sync"]);
            } else {
                self.project_unsupported(&mut value["user_sync"]);
            }
            value["network_diagnostics_enabled"] = json!(session.network_diagnostics);
            value["startup_warning"] = json!(session.startup_warning);
        }
        value["state_epoch"] = json!(session.state_epoch);
        value["state_revision"] = json!(
            snapshot
                .revision
                .saturating_add(session.revision)
                .saturating_add(self.player_controls.revision)
        );
        value["song_ratings"] = session.ratings.snapshot(
            snapshot.session_generation,
            current_rating_play,
            previous_rating_play.as_deref(),
        );
        value["remote_session_id"] = json!(session.identity_marker(snapshot.session_generation));
        value["player_status"] = session
            .observation
            .as_ref()
            .filter(|status| {
                status["playback_generation"] == snapshot.playback_generation
                    && Some(status["item_id"].as_str().unwrap_or_default())
                        == snapshot.current_item.as_ref().map(|i| i.id.as_str())
            })
            .cloned()
            .unwrap_or(Value::Null);
        value["media_output"] =
            session.media_output_projection(host, snapshot.current_item.as_ref());
        if session.local_output.controller.owns_playback {
            value["player_status"] = snapshot
                .current_item
                .as_ref()
                .map(|i| {
                    session.local_output.controller.observation(
                        &i.id,
                        snapshot.playback_generation,
                        &session.local_output,
                    )
                })
                .unwrap_or(Value::Null);
        }
        value["player_control_command"] = if host
            && !session.cast.owns_playback
            && !session.local_output.controller.owns_playback
        {
            self.player_control_head().unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        if host && (session.cast.visible() || !self.cast_preferences()?.is_empty()) {
            value["cast"] = session.cast.snapshot(self.cast_preferences()?);
        } else if !host && let Some(gap) = session.cast.song_gap() {
            // All a Remote learns from the cast session. It names a song of
            // the shared queue, never the receiver.
            value["cast"] = json!({"song_gap": gap});
        }
        if session.cast.owns_playback {
            value["player_status"] = snapshot
                .current_item
                .as_ref()
                .map(|i| {
                    session
                        .cast
                        .observation(&i.id, snapshot.playback_generation)
                })
                .unwrap_or(Value::Null);
        }
        let source = if session.cast.owns_playback {
            "cast"
        } else if session.local_output.controller.owns_playback {
            "native_output"
        } else {
            "web"
        };
        if let Some(anchor) = &session.observation_anchor
            && value["player_status"].is_object()
            && anchor["source"] == source
            && ["item_id", "playback_generation", "status_sequence"]
                .iter()
                .all(|key| anchor[key] == value["player_status"][key])
            && anchor["media_time"] == value["player_status"]["current_time"]
            && anchor["paused"] == value["player_status"]["is_paused"]
        {
            value["player_status"]["anchor"] = anchor.clone();
        }
        value["capabilities"] = json!({"native_android_alpha":!session.desktop,"native_android_beta":!session.desktop,"desktop_preview":session.desktop,"backend":"rust","platform":if session.desktop {"desktop"} else {"android"},"native_host":true,"event_heartbeat":true,"local_remote":true,"internet_remote":true,"gatcha":true,"shared_search":true,"desktop_tools":false,"playlist_export":session.remote_export_ready,"app_update":true,"announcements":host,"song_rating":true,"catalog_write":true,"maintenance":true});
        let sync = self.sync_store()?;
        let names = self.shared_names();
        if !names.is_empty() {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut marker = DefaultHasher::new();
            sync.generation.hash(&mut marker);
            for row in names {
                row.hash(&mut marker);
            }
            value["capabilities"]["past_names"] = json!(format!("{:016x}", marker.finish()));
        }
        if (session.desktop || crate::native_host::local_source::installed())
            && session.local_split_ready
            && self.local_video.as_ref().is_some_and(|library| {
                host || matches!(scope, RecordScope::Lan { allow_local: true })
                    && library.lan_enabled()
            })
        {
            value["capabilities"]["local_videos"] = json!(1);
            if let Some(library) = &self.local_video {
                value["local_videos"] = json!({"revision":library.revision});
            }
            // Only then does the Host page report what its player cannot show.
            if host
                && self
                    .local_video
                    .as_ref()
                    .is_some_and(|library| library.has_sources())
            {
                value["capabilities"]["local_video_sources"] = json!(true);
            }
        }
        value["capabilities"]["stats"] = json!(true);
        if self.stats_enabled() {
            value["capabilities"]["stats_v2"] = self.stats_capability_for(scope)?;
        } else if host {
            value["capabilities"]["account_history"] = self.account_history()?.capability();
        }
        value["capabilities"]["ear_monitor"] = json!(snapshot.player_settings.ear_monitor_enabled);
        if host {
            value["ear_monitor"] = session
                .ear_listeners
                .snapshot(snapshot.session_generation, |digest| {
                    self.native_registered_name(digest).map(str::to_owned)
                });
            value["ear_monitor"]["transcode"] = session.ear_transcode.diagnostics();
        }
        value["app"] = json!({"version":session.installed_app_version().unwrap_or_else(|| "0.8.0-preview.0".to_owned()),
            "releases_url":"https://github.com/VZRXS/bilikara/releases"});
        if host {
            value["remote_mode"] = self.native_remote_mode_snapshot();
        }
        value["session_flags"] = json!({"auto_restored_backup":false,
            "startup_choice_pending":self.native_session_choice_pending()});
        value["cache_policy"] = session.cache_policy.snapshot_with(
            session.desktop && session.bbdown_available,
            session.desktop && session.aria2_available,
        );
        if session.desktop {
            if !session.aria2_available && session.cache_policy.download_source != "downkyi" {
                value["cache_policy"]["download_source_choices"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"value":"downkyi","label":"DownKyi (aria2c)"}));
            }
            let effective = crate::native_host::preferences::MediaSelection::for_output(
                &session.cache_policy,
                &session.player_media,
                true,
                session.cast.connected,
            );
            value["cache_policy"]["force_avc"] = json!(effective.force_avc);
            value["cache_policy"]["avc_quality_cap"] = json!(session.player_media.avc_quality_cap);
            value["cache_policy"]["media_capabilities"] = session.player_media.snapshot();
            value["cache_policy"]["effective_video_quality"] = json!(effective.quality);
            value["cache_policy"]["media_backend"] = if session.cache_policy.download_source
                == "downkyi"
            {
                json!({"video_codecs":["avc","hevc","av1"],"hevc_available":!effective.force_avc})
            } else {
                json!({"video_codecs":["avc"],"hevc_available":false})
            };
            if !session.player_media.usable()
                && !(session.cache_policy.download_source == "downkyi"
                    && session.player_media.details["hevc_supported"] == true)
            {
                value["cache_policy"]["enabled"] = json!(false);
                value["cache_policy"]["unavailable_reason"] = json!(
                    "Host player reports no AVC decode support; this media backend requires AVC"
                );
            }
        }
        if value["cache_policy"]["enabled"] == false {
            let no_avc = session.desktop
                && !session.player_media.usable()
                && !(session.cache_policy.download_source == "downkyi"
                    && session.player_media.details["hevc_supported"] == true);
            value["cache_policy"]["unavailable_reason"] =
                json!(session.cache_policy.localized_unavailable(
                    session.ui_language,
                    session.bbdown_available,
                    no_avc
                ));
            let message = value["cache_policy"]["unavailable_reason"].clone();
            if let Some(item) = value
                .get_mut("current_item")
                .filter(|item| item.is_object())
            {
                item["cache_message"] = message.clone();
            }
            if let Some(items) = value.get_mut("playlist").and_then(Value::as_array_mut) {
                for item in items {
                    item["cache_message"] = message.clone();
                }
            }
        }
        value["cache_policy"]["usage_bytes"] = json!(session.cache_usage_bytes);
        // Count committed songs, not the staging/artifacts top-level directories.
        value["cache_policy"]["cached_item_count"] = json!(
            snapshot
                .current_item
                .iter()
                .chain(snapshot.playlist.iter())
                .filter(|item| item.cache_status == "ready" && !item.artifact_set_id.is_empty())
                .count()
        );
        value["gatcha"] = json!(session.login.gacha_snapshot());
        value["gatcha"]["source_queue"] = session.library_queue.snapshot();
        value["gatcha"]["source_edit_revisions"] = json!({"uids":session.source_edit_revisions[0],"favorites":session.source_edit_revisions[1]});
        value["capabilities"]["source_queue"] = json!(true);
        value["capabilities"]["source_queue_titles"] = json!(true);
        value["gatcha_favlist_updated_at"] = json!(session.favlist_updated_at);
        if host {
            value["app"]["source_commit_short"] = json!(crate::native_host::short_source_commit(
                crate::native_host::SOURCE_COMMIT
            ));
            // One authoritative update status for both platforms. The desktop
            // check-only loop and the Android loop project the same state the
            // status route returns; there is no second placeholder projection.
            value["app_update"] = session.updates.snapshot();
            value["cast_connection"] = crate::native_host::purek::snapshot(session);
            value["ktv_assistance"] = crate::native_host::purek::assistance::host_snapshot(session);
        }
        value["ktv_room"] =
            crate::native_host::purek::assistance::room_status(&session.cast, &session.ktv);
        value["bbdown"] = json!({"available":session.cache_policy.available_with(session.desktop && session.bbdown_available, session.desktop && session.aria2_available),"download_source":session.cache_policy.download_source,"ready":session.cache_policy.available_with(session.desktop && session.bbdown_available, session.desktop && session.aria2_available),"state":if session.cache_policy.available_with(session.desktop && session.bbdown_available, session.desktop && session.aria2_available) {"ready"} else {"unavailable"},"version":if session.cache_policy.download_source == "bbdown" {"BBDown"} else if session.cache_policy.download_source == "downkyi" {"DownKyi/aria2c"} else {"Rust Native"},"max_cache_items":session.cache_policy.max_cache_items,"message":if !session.cache_policy.available_with(session.desktop && session.bbdown_available, session.desktop && session.aria2_available) {"Imported downloader/preferences unavailable; select supported Native settings explicitly"} else if session.desktop {"Desktop Rust preview"} else {"Android Alpha"}});
        if value["cache_policy"]["enabled"] == false {
            value["bbdown"]["ready"] = json!(false);
            value["bbdown"]["state"] = json!("unavailable");
            value["bbdown"]["message"] = value["cache_policy"]["unavailable_reason"].clone();
        }
        value["bbdown"]["logged_in"] = json!(!session.cookie.is_empty());
        // The shared status chip aggregates these two fields. No external FFmpeg
        // is installed or advertised; media normalization is in-process Rust.
        value["ffmpeg"] =
            json!({"available":true,"ready":true,"state":"ready","version":"Rust Native"});
        if host {
            let mut login =
                serde_json::to_value(session.login.bilibili_snapshot(BilibiliLoginFacts {
                    logged_in: !session.cookie.is_empty(),
                    data_exists: false,
                    data_path: String::new(),
                }))
                .unwrap_or(Value::Null);
            if !session.cookie.is_empty() {
                login["message"] = json!("Bilibili 已登录（设备私有存储）");
            }
            value["bbdown"]["login"] = login;
            value["remote_access"] = session.host_remote_access();
            value["network"] = session.network.snapshot();
        }
        Ok(value)
    }

    pub(crate) fn native_media_capabilities(
        &mut self,
        identity: &Identity,
        body: &Value,
    ) -> Result<Value, ApiError> {
        self.native_authorize(identity, true)?;
        if identity.client.is_empty() || identity.client.len() > 128 {
            return Err(ApiError::invalid("Missing Host player identity"));
        }
        if self
            .native_session
            .claim
            .as_ref()
            .is_some_and(|claim| claim.client != identity.client)
        {
            return Err(ApiError::new(
                409,
                "player_not_owner",
                "Another Host player owns the playback program",
            ));
        }
        let next = crate::native_host::preferences::PlayerMedia::reported(body)?;
        let session = &mut self.native_session;
        if next != session.player_media || session.media_client != identity.client {
            // A phone's snapshot does not contain the report: every page would
            // read the whole state again for nothing.
            let selection = |player| {
                crate::native_host::preferences::MediaSelection::for_output(
                    &session.cache_policy,
                    player,
                    session.desktop,
                    session.cast.connected,
                )
            };
            let shown = session.desktop || selection(&next) != selection(&session.player_media);
            session.player_media = next;
            session.media_client = identity.client.clone();
            session.revision += u64::from(shown);
        }
        Ok(self.native_session.player_media.snapshot())
    }

    pub(crate) fn native_claim(
        &mut self,
        identity: &Identity,
        body: &Value,
        retire: bool,
    ) -> Result<Value, ApiError> {
        self.native_authorize(identity, true)?;
        if !retire {
            self.native_remote_mode_guard()?;
        }
        let generation = positive(body, "playback_generation")?;
        let incarnation = text(body, "item_incarnation_id")?;
        let artifact = text(body, "artifact_set_id")?;
        if identity.client.is_empty() || identity.client.len() > 128 {
            return Err(ApiError::invalid("缺少播放器身份"));
        }
        if retire {
            self.retire_native_program(&identity.client, generation, &incarnation, &artifact);
            let released = self.native_session.claim.as_ref().is_some_and(|claim| {
                claim.client == identity.client
                    && claim.generation == generation
                    && claim.incarnation == incarnation
                    && claim.artifact == artifact
            });
            if released {
                self.native_session.claim = None;
            }
            return Ok(json!({"released":released}));
        }
        if self.native_session.cast.owns_playback
            || self.native_session.local_output.controller.owns_playback
        {
            // The song is not gone for this client: it can ask again once the output gives it back.
            return Ok(json!({"claimed":false,"output":true}));
        }
        let snapshot = self.native_core_snapshot()?;
        let current = snapshot.playback_program.as_ref();
        let matches = !self.artifact_program_retired(&identity.client, generation)
            && snapshot.playback_generation == generation
            && current.is_some_and(|p| {
                p.item_incarnation_id == incarnation
                    && p.artifact_set_id.as_deref() == Some(&artifact)
            });
        let occupied = self
            .native_session
            .claim
            .as_ref()
            .is_some_and(|c| c.generation == generation && c.client != identity.client);
        if matches && !occupied {
            #[cfg(any(target_os = "ios", test))]
            if self.native_session.claim.is_none() && self.player_controls.head().is_none() {
                // A replacement page starts counting at zero. Until it actually
                // reports, a pause must still prevent a lock from starting sound.
                let page = &mut self.player_controls.page;
                let paused = page.acked.playing == Some(false);
                *page = Default::default();
                if paused {
                    page.acked.playing = Some(false);
                }
            }
            if self.native_session.desktop && self.native_session.media_client != identity.client {
                self.native_session.player_media = Default::default();
                self.native_session.media_client = identity.client.clone();
                self.native_session.revision += 1;
            }
            self.native_session.claim = Some(Claim {
                client: identity.client.clone(),
                generation,
                incarnation,
                artifact,
            });
        }
        Ok(json!({"claimed":matches && !occupied}))
    }

    #[cfg(any(target_os = "ios", test))]
    fn page_transport(&self, generation: u64) -> bilikara_rust::output_controller::Transport {
        let session = &self.native_session;
        let last = session
            .observation
            .as_ref()
            .filter(|s| s["playback_generation"] == generation)
            .unwrap_or(&Value::Null);
        bilikara_rust::output_controller::Transport {
            // An unresolved toggle must not start a song.
            playing: session
                .cast
                .local_play_intent
                .as_ref()
                .filter(|(g, _, _)| *g == generation)
                .map_or(last["is_paused"] != true, |(_, _, playing)| *playing),
            position: last["current_time"].as_f64().unwrap_or_default(),
            duration: last["duration"].as_f64().unwrap_or_default(),
        }
    }

    /// The play intent of a report already contains the commands up to
    /// `play_intent_control_seq`, even while a seek still settles.
    #[cfg(any(target_os = "ios", test))]
    fn observe_page_intent(&mut self, body: &Value, generation: u64) {
        let last = self.last_player_control_sequence();
        if let Some(through) = body["play_intent_control_seq"]
            .as_u64()
            .or(body["last_applied_control_seq"].as_u64())
            .filter(|seq| *seq <= last)
        {
            self.begin_page_commands(through, self.page_transport(generation));
            let acked = &mut self.player_controls.page.acked;
            if through >= acked.through {
                acked.playing = None;
            }
        }
    }

    #[cfg(any(target_os = "ios", test))]
    fn observe_page_commands(&mut self, body: &Value, generation: u64, playing: bool) -> bool {
        self.observe_page_intent(body, generation);
        let last = self.last_player_control_sequence();
        let through = match body.get("last_applied_control_seq") {
            Some(value) => {
                let Some(seq) = value.as_u64().filter(|seq| *seq <= last) else {
                    return false; // unsettled seek or unknown command
                };
                seq
            }
            None if self.native_session.cast.resume_status_pending => return true,
            None => {
                // A legacy page can only confirm by matching the requested
                // result. Keep that match even if the ACK arrives much later.
                let wanted = self.lock_commands(self.page_transport(generation));
                if wanted.playing.is_some_and(|p| p != playing)
                    || wanted.position.is_some_and(|at| {
                        body["current_time"]
                            .as_f64()
                            .is_none_or(|actual| (actual - at).abs() > 1.0)
                    })
                {
                    return false;
                }
                last
            }
        };
        self.begin_page_commands(through, self.page_transport(generation));
        let page = &mut self.player_controls.page;
        if through >= page.acked.through {
            page.acked = Default::default();
        }
        through == last
    }

    fn claimed_player(
        &self,
        identity: &Identity,
        generation: u64,
        item: &str,
    ) -> Result<AppSnapshot, ApiError> {
        let snapshot = self.native_core_snapshot()?;
        if generation != snapshot.playback_generation
            || snapshot.current_item.as_ref().map(|i| i.id.as_str()) != Some(item)
            || !self
                .native_session
                .claim
                .as_ref()
                .is_some_and(|c| c.client == identity.client && c.generation == generation)
        {
            return Err(ApiError::new(409, "stale_player", "此播放器已失效"));
        }
        Ok(snapshot)
    }

    pub(crate) fn native_player_status(
        &mut self,
        identity: &Identity,
        body: &Value,
        now: f64,
    ) -> Result<Value, ApiError> {
        // S3: keep receipt time ahead of validation and durable commit I/O.
        let received_mono_ms = crate::native_host::host_mono_ms();
        self.native_authorize(identity, true)?;
        let generation = positive(body, "playback_generation")?;
        if self.native_session.cast.owns_playback
            || self.native_session.local_output.controller.owns_playback
        {
            return Err(ApiError::new(
                409,
                "network_output_active",
                "投屏正在接管播放",
            ));
        }
        let sequence = positive(body, "status_sequence")?;
        let item_id = text(body, "item_id")?;
        #[cfg(any(target_os = "ios", test))]
        {
            if sequence <= self.player_controls.page.loading_sequence {
                return Err(ApiError::new(409, "stale_status", "旧的播放观测已忽略"));
            }
            if body["intent_only"] == true {
                self.claimed_player(identity, generation, &item_id)?;
                let playing = body["play_intent"]
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid("无效的播放意图"))?;
                if self
                    .native_session
                    .observation
                    .as_ref()
                    .is_some_and(|last| {
                        last["playback_generation"] == generation
                            && last["status_sequence"]
                                .as_u64()
                                .is_some_and(|old| old >= sequence)
                    })
                {
                    return Err(ApiError::new(409, "stale_status", "旧的播放观测已忽略"));
                }
                // No position, media phase, playback time or handback confirmation.
                self.player_controls.page.loading_sequence = sequence;
                self.observe_page_intent(body, generation);
                self.native_session.cast.local_play_intent = Some((generation, item_id, playing));
                self.native_session.revision += 1;
                return Ok(json!({"accepted":true}));
            }
        }
        let reported_item = item_id.clone();
        let current_time = number(body, "current_time")?;
        let duration = if body.get("duration").is_none_or(Value::is_null) {
            0.0
        } else {
            number(body, "duration")?
        };
        let phase = text(body, "observed_phase")?;
        if current_time < 0.0
            || duration < 0.0
            || ![
                "playing",
                "paused",
                "ended",
                "ready-paused",
                "starting",
                "needs-user-gesture",
                "failed",
            ]
            .contains(&phase.as_str())
        {
            return Err(ApiError::invalid("无效的播放观测"));
        }
        let paused = body["is_paused"]
            .as_bool()
            .ok_or_else(|| ApiError::invalid("缺少暂停状态"))?;
        // Optional logical intent; is_paused stays the media observation.
        let play_intent = match body.get("play_intent") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(intent)) => Some(*intent),
            Some(_) => return Err(ApiError::invalid("无效的播放意图")),
        };
        let transition_hold = match body.get("transition_hold") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(hold)) => Some(*hold),
            Some(_) => return Err(ApiError::invalid("无效的切歌等待状态")),
        };
        if paused == (phase == "playing") {
            return Err(ApiError::invalid("播放状态不一致"));
        }
        let snapshot = self.claimed_player(identity, generation, &item_id)?;
        let mut observation = json!({"item_id":item_id,"playback_generation":generation,"status_sequence":sequence,"observed_phase":phase,"is_paused":paused,"current_time":current_time,"duration":duration});
        if let Some(hold) = transition_hold {
            observation["transition_hold"] = json!(hold);
        }
        if let Some(previous) = &self.native_session.observation
            && previous["playback_generation"] == generation
        {
            let old_sequence = previous["status_sequence"].as_u64().unwrap_or(0);
            if sequence < old_sequence || (sequence == old_sequence && *previous != observation) {
                return Err(ApiError::new(409, "stale_status", "旧的播放观测已忽略"));
            }
            if sequence == old_sequence {
                return Ok(json!({"accepted":true,"duplicate":true}));
            }
        }
        // The claim, item and generation above bind this sample to the Web
        // player. A receiver retry can outlive the handback by minutes, even
        // when it was paused and has no local_progress. Only a drained seek
        // and actual Web playback can advance this performance during retry.
        let cast = &self.native_session.cast;
        // The page may autoplay as it becomes visible, before consuming the
        // queued seek and pause. Keep recording its observation, but don't
        // start or qualify this performance from that transient position.
        let returning = self
            .native_session
            .stats
            .background_return
            .is_some_and(|(g, _)| g == generation);
        let queued = self.player_controls.head().is_some();
        let recovering = (cast.resume_status_pending || cast.reconnect.is_some())
            && ((cast.resume_status_pending && queued)
                || paused
                || transition_hold == Some(true)
                || play_intent == Some(false));
        let unconfirmed = self.stats_enabled() && ((returning && queued) || recovering);
        self.native_execute(AppStateRequest::ApplyPlayerStatusObservation {
            schema_version: 1,
            expected_playback_generation: generation,
            item_id,
            is_paused: paused,
            current_time,
            duration: if unconfirmed { 0. } else { duration },
            now,
        })?;
        let timing = crate::native_host::ear_monitor::observation_timing(
            body,
            crate::native_host::host_mono_ms(),
        );
        self.native_session.ear_timing.record(&timing);
        let anchor_time = match timing {
            crate::native_host::ear_monitor::ObservationTiming::Receipt
            | crate::native_host::ear_monitor::ObservationTiming::DegradedReceipt(_) => {
                Some(received_mono_ms)
            }
            crate::native_host::ear_monitor::ObservationTiming::Sampled { at, .. } => Some(at),
            crate::native_host::ear_monitor::ObservationTiming::Rejected(_) => None,
        };
        if let Some(at) = anchor_time {
            self.native_record_observation_anchor_at(
                &observation,
                &snapshot.player_settings,
                "web",
                play_intent,
                at,
            );
        } else {
            // Cross-epoch/gross-future input remains untrusted. Ordinary missing
            // or unusable calibration instead retains an explicit receipt above.
            self.native_session.observation_anchor = None;
        }
        // Once the handback commands have drained, a report that carries the
        // Host's logical intent ends the handback's authority: intent already
        // separates a transient split-player hold from a real user pause, so a
        // user pause right after the handback must win (P10-stab review F1).
        // Clients without play_intent only report the media observation; for
        // them a report must agree with the handback, since an observed pause
        // can still be that hold or the handback's own seek.
        #[cfg(any(target_os = "ios", test))]
        let settled = self.observe_page_commands(body, generation, play_intent.unwrap_or(!paused))
            || !self.native_session.cast.resume_status_pending;
        #[cfg(not(any(target_os = "ios", test)))]
        let settled = true;
        let head = self.player_controls.head();
        let drained = head.is_none() && settled;
        let cast = &mut self.native_session.cast;
        if cast.resume_status_pending
            && settled
            && let Some(command) = head
        {
            cast.observe_queued_handback(command, &observation, play_intent);
        }
        // Playback reports can follow the automatic handback or a player
        // remount. Even a contradictory report is not the explicit "local"
        // recovery action. Keep the confirmed paused-seek override.
        if drained && !paused && play_intent != Some(false) {
            cast.observe_playing_handback(generation, current_time);
        }
        if drained
            && play_intent != Some(true)
            && matches!(phase.as_str(), "paused" | "ready-paused")
            && cast.observe_paused_handback(generation, current_time)
        {
            cast.prefer_local_playback();
        }
        cast.local_play_intent = play_intent.map(|playing| (generation, reported_item, playing));
        if cast.resume_status_pending
            && drained
            && (play_intent.is_some()
                || cast
                    .published_resume
                    .as_ref()
                    .is_none_or(|resume| resume["is_paused"].as_bool() == Some(paused)))
        {
            cast.resume_status_pending = false;
        }
        // Only a fresh observation after the last command confirms handback.
        if drained {
            self.native_session.stats.background_return = None;
        }
        self.native_session.local_cache_hold =
            (body["local_cache_hold"] == true).then_some(generation);
        self.native_session.observation = Some(observation);
        self.native_session.revision += 1;
        Ok(json!({"accepted":true,"duplicate":false}))
    }

    pub(crate) fn native_cast_observation(
        &mut self,
        operation: u64,
        generation: u64,
    ) -> Result<(), ApiError> {
        // Show playback publishes its own per-item source position. The
        // regular worker passes its dedicated handback clock explicitly.
        self.native_cast_observation_at(
            operation,
            generation,
            Some(self.native_session.cast.position),
        )
    }

    pub(crate) fn native_cast_observation_at(
        &mut self,
        operation: u64,
        generation: u64,
        handback: Option<f64>,
    ) -> Result<(), ApiError> {
        let received_mono_ms = crate::native_host::host_mono_ms();
        let snapshot = self.native_core_snapshot()?;
        if self.native_session.cast.operation != operation
            || self.native_session.cast.room_held()
            || generation != snapshot.playback_generation
        {
            return Err(ApiError::new(409, "stale_player", "Playback changed"));
        }
        let item = snapshot
            .current_item
            .ok_or_else(|| ApiError::new(409, "cast_no_media", "No current song"))?;
        let state = &self.native_session.cast;
        let (position, duration, paused) = (state.position, state.duration, state.paused);
        let (progress, length) = if self.stats_enabled() {
            if state.stats_active(generation)
                && let Some(at) = state.handback_position.or(handback)
            {
                (at, duration)
            } else {
                (0., 0.)
            }
        } else {
            (position, duration)
        };
        self.native_session.cast.worker_mutation = true;
        let result = self.native_execute(AppStateRequest::ApplyPlayerStatusObservation {
            schema_version: 1,
            expected_playback_generation: generation,
            item_id: item.id.clone(),
            is_paused: paused,
            current_time: progress,
            duration: length,
            now: crate::native_host::now(),
        });
        self.native_session.cast.worker_mutation = false;
        result?;
        self.native_session.pacing.observed = Some((generation, std::time::Instant::now()));
        self.native_session.cast.observation_sequence += 1;
        let projected = self.native_session.cast.observation(&item.id, generation);
        self.native_record_observation_anchor_at(
            &projected,
            &snapshot.player_settings,
            "cast",
            Some(!paused),
            received_mono_ms,
        );
        // Keep the existing handback observation and its sequencing semantics.
        self.native_session.stats.background_return = None;
        self.native_session.observation = Some(
            json!({"item_id":item.id,"playback_generation":generation,"observed_phase":if paused {"paused"} else {"playing"},"is_paused":paused,"current_time":position,"duration":duration}),
        );
        self.native_session.revision += 1;
        Ok(())
    }

    /// What a locked phone gives back to its page. The last report of the page
    /// is from before the lock; its next one replaces this.
    #[cfg(any(target_os = "ios", test))]
    pub(crate) fn native_returned_from_background(
        &mut self,
        playing: bool,
        position: f64,
        duration: f64,
    ) {
        let Ok(input) = self.current_program() else {
            return;
        };
        let Some(item) = input.current_item else {
            return;
        };
        let generation = input.playback_generation;
        let session = &mut self.native_session;
        // Reports that the page sent earlier stay outdated.
        let sequence = session
            .observation
            .as_ref()
            .filter(|last| last["playback_generation"] == generation)
            .map_or(Value::Null, |last| last["status_sequence"].clone());
        session.observation = Some(
            json!({"item_id":item.id,"playback_generation":generation,"status_sequence":sequence,"observed_phase":if playing {"playing"} else {"paused"},"is_paused":!playing,"current_time":position,"duration":duration}),
        );
        session.cast.local_play_intent = Some((generation, item.id, playing));
    }

    /// Called only when committing a playback observation under the AppState lock.
    /// Positive AV delay holds audio behind video, as in syncSplitPlayer.
    pub(crate) fn native_record_observation_anchor(
        &mut self,
        observation: &Value,
        settings: &PlayerSettingsSnapshot,
        source: &str,
        play_intent: Option<bool>,
    ) {
        self.native_record_observation_anchor_at(
            observation,
            settings,
            source,
            play_intent,
            crate::native_host::host_mono_ms(),
        );
    }

    fn native_record_observation_anchor_at(
        &mut self,
        observation: &Value,
        settings: &PlayerSettingsSnapshot,
        source: &str,
        play_intent: Option<bool>,
        anchor_mono_ms: f64,
    ) {
        let media_time = observation["current_time"].as_f64().unwrap_or(0.0);
        let av_delay_ms = settings.av_delay.effective_delay_ms;
        self.native_session.observation_anchor = Some(json!({
            "item_id": observation["item_id"],
            "playback_generation": observation["playback_generation"],
            "status_sequence": observation["status_sequence"],
            "host_mono_ms": anchor_mono_ms,
            "media_time": media_time,
            "audio_time": (media_time - f64::from(av_delay_ms) / 1000.0).max(0.0),
            "av_delay_ms": av_delay_ms,
            "paused": observation["is_paused"],
            "play_intent": play_intent,
            "transition_hold": observation["transition_hold"].as_bool().unwrap_or(false),
            "rate": 1,
            "key_shift": settings.key_shift,
            "source": source,
        }));
    }

    /// `cast_recovering` with the snapshot the recovery is published in.
    pub(crate) fn native_cast_recovery_error(
        &self,
        host: bool,
        identity: &Identity,
    ) -> Option<ApiError> {
        let mut error = self.native_session.cast.recovery_error()?;
        error.extra["data"] = self
            .native_snapshot_for_client(host, identity)
            .unwrap_or(Value::Null);
        Some(error)
    }

    pub(crate) fn native_control(
        &mut self,
        identity: &Identity,
        body: &Value,
        now: f64,
    ) -> Result<(), ApiError> {
        let host = self.native_authorize(identity, false)?;
        self.native_remote_mode_guard()?;
        let generation = positive(body, "playback_generation")?;
        let item_id = text(body, "item_id")?;
        let action = text(body, "action")?;

        let delta = if action == "seek-relative" {
            number(body, "delta_seconds")?
        } else {
            0.0
        };
        let target = if action == "seek-absolute" {
            Some(number(body, "target_seconds")?)
        } else {
            None
        };
        // A reconnecting cast (also once its output is reacquired but not yet
        // Active) keeps its handback paused: a command here would neither reach
        // the receiver nor play locally. Report the recovery with the current
        // snapshot, so a client can tell a late refusal from a live recovery.
        if let Some(error) = self.native_cast_recovery_error(host, identity) {
            return Err(error);
        }
        if self.native_session.cast.owns_playback {
            return crate::native_host::cast_session::enqueue(self, body);
        }
        let clear_return_hold = matches!(action.as_str(), "play" | "toggle-play" | "next-track");
        self.native_execute_for(
            AppStateRequest::IssuePlayerControl {
                schema_version: 1,
                control: PlayerControlInput {
                    expected_queue_version: body
                        .get("expected_queue_version")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    action,
                    playback_generation: generation,
                    item_id,
                    delta_seconds: delta,
                    target_seconds: target,
                    // Remote transport keeps separate seek and play/pause actions.
                    play_intent: None,
                },
                now,
            },
            Some((host, identity)),
        )?;
        if clear_return_hold {
            self.native_session.remote_mode_return = None;
        }
        Ok(())
    }

    /// The song waits once the last one leaves. This is the pause of every pause
    /// button, so that it reaches a TV too. It comes before the change: a player
    /// that is busy for a moment refuses both, and the press can be repeated.
    pub(crate) fn native_pause_for_last(
        &mut self,
        identity: &Identity,
        user_id: &str,
        now: f64,
    ) -> Result<(), ApiError> {
        let Some(data) = self
            .data
            .as_ref()
            .filter(|data| data.last_to_leave(user_id))
        else {
            return Ok(());
        };
        let Some(item) = &data.current_item else {
            return Ok(());
        };
        let pause = json!({"action":"pause","item_id":item.id,
            "playback_generation":data.playback_generation});
        let cast = &self.native_session.cast;
        if cast.owns_playback && cast.paused {
            return Ok(());
        }
        match self.native_control(identity, &pause, now) {
            Err(error)
                if matches!(
                    error.code.as_ref(),
                    "cast_busy" | "cast_not_active" | "player_busy"
                ) =>
            {
                Err(error)
            }
            // A cast that lost its receiver stands still already.
            _ => Ok(()),
        }
    }

    /// The `set_away` effect of a public room, whose peer was admitted under this lock.
    pub(crate) fn native_peer_away(
        &mut self,
        host: &Identity,
        effect: &Value,
        now: f64,
    ) -> Result<(), ApiError> {
        let (user_id, away) = (text(effect, "user_id")?, effect["away"] == true);
        if away {
            self.native_pause_for_last(host, &user_id, now)?;
        }
        self.native_execute(AppStateRequest::EditSessionUsers {
            schema_version: 1,
            expected_version: self.native_core_snapshot()?.session_users_version,
            edit: SessionUserEdit::SetAway { user_id, away },
            now,
        })?;
        Ok(())
    }

    pub(crate) fn native_ack(&mut self, identity: &Identity, body: &Value) -> Result<(), ApiError> {
        self.native_authorize(identity, true)?;
        if self.native_session.cast.owns_playback
            || self.native_session.local_output.controller.owns_playback
        {
            return Err(ApiError::new(
                409,
                "network_output_active",
                "投屏正在接管播放",
            ));
        }
        let seq = positive(body, "seq")?;
        #[cfg(any(target_os = "ios", test))]
        if !self.native_session.cast.resume_status_pending
            && let Some(cmd) = self.player_control_head()
            && cmd["seq"] == seq
        {
            let base = self.page_transport(cmd["playback_generation"].as_u64().unwrap_or_default());
            self.begin_page_commands(seq, base);
        }
        self.native_execute(AppStateRequest::AckPlayerControl {
            schema_version: 1,
            seq,
        })?;
        Ok(())
    }

    pub(crate) fn native_diagnostic(&mut self, body: &Value, now: f64) {
        let fields = [
            "event",
            "phase",
            "reason",
            "kind",
            "message",
            "item_id",
            "playback_generation",
            "action",
            "media_kind",
            "current_time",
            "duration",
            "ready_state",
            "network_state",
            "paused",
            "seeking",
            "ended",
            "error_code",
            "error_message",
            "play_rejection_name",
            "codec",
            "sample_rate",
            "channels",
            "duration_seconds",
            "elapsed_seconds",
            "processing_ratio",
            "reused",
            "companion_metadata",
            "companion_packet_scan",
            "companion_remux",
            "companion_loudness",
            "companion_cast",
            "companion_l1",
        ];
        let mut safe = json!({"at":now});
        for key in fields {
            if let Some(value) = body.get(key) {
                if let Some(text) = value.as_str() {
                    safe[key] = json!(text.chars().take(240).collect::<String>());
                } else if value.is_number() || value.is_boolean() {
                    safe[key] = value.clone();
                }
            }
        }
        // Keep both clocks, not just the media element that emitted an event.
        // Readiness alone cannot explain post-seek output-clock recovery.
        // These additions accept measurements only, never arbitrary text/URLs.
        for key in [
            "consecutive",
            "first_rejected",
            "audio_current_time",
            "video_current_time",
            "drift_seconds",
            "drift_before_correction_seconds",
            "correction_target_audio_time",
            "effective_av_delay_seconds",
            "audio_playback_rate",
            "video_playback_rate",
            "audio_ready_state",
            "video_ready_state",
            "audio_network_state",
            "video_network_state",
            "audio_buffered_end",
            "video_buffered_end",
            "dropped_video_frames",
            "total_video_frames",
        ] {
            if let Some(value) = body.get(key).filter(|v| v.is_number()) {
                safe[key] = value.clone();
            }
        }
        for key in [
            "audio_paused",
            "video_paused",
            "audio_seeking",
            "video_seeking",
            "audio_ended",
            "video_ended",
            "local_should_be_playing",
            "sync_force_correction",
            "local_video_held_for_audio",
            "local_video_deferred_recovery",
        ] {
            if let Some(value) = body.get(key).filter(|v| v.is_boolean()) {
                safe[key] = value.clone();
            }
        }
        // Scanner details are a bounded numeric projection, not parser text.
        if let Some(scan) = body.get("scan").filter(|v| v.is_object()) {
            let mut value = json!({});
            for key in [
                "profile",
                "tracks",
                "sample_rate",
                "channels",
                "declared_seconds",
                "decoded_seconds",
                "packet_index",
            ] {
                if let Some(number) = scan
                    .get(key)
                    .filter(|v| v.as_f64().is_some_and(f64::is_finite))
                {
                    value[key] = number.clone();
                }
            }
            if let Some(codec) = scan
                .get("codec")
                .and_then(Value::as_str)
                .filter(|v| matches!(*v, "aac" | "flac"))
            {
                value["codec"] = json!(codec);
            }
            safe["scan"] = value;
        }
        if let Some(epoch) = body.get("analysis_epoch").and_then(Value::as_u64) {
            safe["analysis_epoch"] = json!(epoch);
        }
        let log = &mut self.native_session.diagnostics;
        if log.len() >= 100 {
            log.pop_front();
        }
        log.push_back(safe);
    }

    #[cfg(test)]
    pub(crate) fn native_diagnostics(&self) -> Value {
        self.native_diagnostic_snapshot().render(true).0
    }

    pub(crate) fn native_diagnostic_snapshot(&self) -> DiagnosticSnapshot {
        let cast = &self.native_session.cast;
        let mut events = json!({"backend":"rust","queue_departures":self.data.as_ref().map(|data| &data.queue_departures),"events":self.native_session.diagnostics,
        "playback_delivery": {
            "head": self.player_control_head(),
            "claim_generation": self.native_session.claim.as_ref().map(|claim| claim.generation),
            "observation": self.native_session.observation,
        },
        "remote_connection":self.native_session.remote_connection_diagnostics,
        "bilibili_login":self.native_session.login_diagnostics,
        "user_sync_failures":self.native_session.sync_failures,
        "library_refresh":self.native_session.library_diagnostics,
        "ratings":self.native_session.ratings.events,
        "cast_connection":null,
        "cast":null,
        "cast_self_test":null,
        "gatcha_task":self.native_session.login.gacha_snapshot(),
        "ear_monitor":{
            "timing":self.native_session.ear_timing.snapshot(),
            "enabled":self.data.as_ref().is_some_and(|data| data.player_settings.ear_monitor_enabled),
            "lan_connected_devices":self.native_session.lan_connections.len(),
            "lan_connections":self.native_session.lan_connections.values().sum::<usize>(),
            "audio":self.native_session.ear_listeners.diagnostics(self.data.as_ref().map_or(0, |data| data.session_generation)),
            "transcode":self.native_session.ear_transcode.diagnostics(),
        }});
        #[cfg(windows)]
        if let Some(failure) = crate::experimental_libav::load_cache::last_windows_failure() {
            events["last_companion_load_failure"] = failure;
        }
        #[cfg(windows)]
        if let Some(counts) = crate::native_host::local_video::readers::diagnostics() {
            events["local_video_cancel"] = counts;
        }
        if let Some(reason) = self
            .local_video
            .as_ref()
            .and_then(|library| library.last_cover_issue)
        {
            events["last_local_video_cover_issue"] = Value::from(reason);
        }
        // Session ends saved across Host restarts (the trace above is per
        // process); absent when this AppState has no native data directory.
        if let Some(report) = self.cast_session_ends_report() {
            events["cast_session_ends"] = report.value();
        }
        if let Some(health) = self.native_storage.as_ref().and_then(|s| s.health()) {
            events["checkpoint_storage"] = health;
        }
        if let Some(stats) = self.stats_v2_store() {
            // Songs that could not be kept. No identifier belongs here.
            let dropped = stats.accounts.values().map(|a| a.delivery.dropped);
            events["stats_v2"] = json!({"dropped":dropped.fold(0, u64::saturating_add)});
        }
        DiagnosticSnapshot {
            events,
            local_backup: self
                .native_storage
                .as_ref()
                .and_then(|s| s.local_backup_check()),
            cast: cast.trace.as_ref().map(|trace| trace.report_snapshot()),
            self_test: cast
                .self_test
                .trace
                .as_ref()
                .map(|trace| trace.report_snapshot()),
        }
    }

    pub(crate) fn native_remote_connection_diagnostic(&mut self, body: &Value, now: f64) {
        let Some(
            event @ ("connected" | "stale" | "out_of_order" | "invalid_state" | "render_error"),
        ) = body["event"].as_str()
        else {
            return;
        };
        let Ok(snapshot) = self.native_core_snapshot() else {
            return;
        };
        let mut safe = json!({"at":now,"event":event,
            "host_revision":snapshot.revision + self.native_session.revision,
            "host_playback_generation":snapshot.playback_generation});
        for key in [
            "revision",
            "received_revision",
            "playback_generation",
            "rendered_generation",
            "stream_state",
            "age_ms",
        ] {
            if let Some(value) = body[key].as_u64() {
                safe[key] = json!(value);
            }
        }
        if let Some(visible) = body["visible"].as_bool() {
            safe["visible"] = json!(visible);
        }
        let log = &mut self.native_session.remote_connection_diagnostics;
        // Rejected frames may arrive frequently. Retain bounded evidence apart
        // from media events without letting repeated errors evict everything.
        if log.back().is_some_and(|last| {
            last["event"] == event && now - last["at"].as_f64().unwrap_or(0.0) < 5.0
        }) {
            return;
        }
        if log.len() >= 60 {
            log.pop_front();
        }
        log.push_back(safe);
    }
    pub(crate) fn native_library_diagnostic(
        &mut self,
        diagnostic: crate::native_host::LibraryDiagnostic,
    ) {
        let log = &mut self.native_session.library_diagnostics;
        if log.len() >= 50 {
            log.pop_front();
        }
        log.push_back(diagnostic);
    }
    pub(crate) fn native_login_diagnostic(
        &mut self,
        diagnostic: crate::native_host::LoginDiagnostic,
    ) {
        // Playback can emit many events per second; it must not evict the
        // evidence for an earlier login failure. Exported to Host diagnostics
        // only, not the shared Remote snapshot. Bounded for long sessions.
        let log = &mut self.native_session.login_diagnostics;
        if log.len() >= 50 {
            log.pop_front();
        }
        log.push_back(diagnostic);
    }
    pub(crate) fn native_release_claim(&mut self) {
        self.native_session.claim = None;
    }

    pub(crate) fn native_ordinary_video(&mut self, item: &PlaylistItem) {
        let known = &mut self.native_session.ordinary_videos;
        if known.len() >= 1_000 {
            known.clear();
        }
        if item.media_source.is_bilibili() {
            known.insert(item.bvid.clone());
        }
    }

    pub(crate) fn native_retire_cache(&mut self) {
        self.native_release_claim();
        if let Some(data) = &mut self.data {
            for item in data.current_item.iter_mut().chain(&mut data.playlist) {
                clear_committed_artifact(item, true);
                item.cache_status = default_cache_status();
                item.cache_progress = 0.0;
                item.cache_message = if item.media_source.is_local() {
                    String::new()
                } else {
                    default_cache_message()
                };
            }
        }
        self.shutdown_artifact_lifetime();
    }
}
