// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Shared transient player delivery, extracted from native_session's FIFO.
//! LAN HTTP/FFI and native Host use this one queue under the AppState mutex.
use super::*;
use std::collections::VecDeque;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerControlInput {
    #[serde(default)]
    pub expected_queue_version: Option<String>,
    pub action: String,
    pub playback_generation: u64,
    pub item_id: String,
    #[serde(default)]
    pub delta_seconds: f64,
    pub target_seconds: Option<f64>,
    /// Resulting play intent of an absolute seek, applied atomically by the
    /// Host player. Issued by local handback restoration (Cast and native
    /// output) so the restored position never settles through an
    /// unintended pause before a separate play command arrives.
    #[serde(default)]
    pub play_intent: Option<bool>,
}

#[derive(Debug, Default)]
pub(super) struct PlayerControls {
    sequence: u64,
    pub(super) revision: u64,
    commands: VecDeque<Value>,
    #[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
    pub(super) page: PageDelivery,
}

// Web ACKs retire FIFO entries. A status sampled before the ACK can still
// be in flight, or the settled status can arrive first. Keep the effects of
// just the missing ACKs/reports, never a second queue or a playback clock.
#[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
#[derive(Debug, Default)]
pub(super) struct PageDelivery {
    /// The last report of a choice made while the song was loading.
    pub(super) loading_sequence: u64,
    /// Commands the page has begun, named by its ACK or by a report.
    begun: u64,
    /// Their effects that no report has shown yet.
    pub(super) acked: LockCommands,
}

#[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct LockCommands {
    pub playing: Option<bool>,
    pub position: Option<f64>,
    pub through: u64,
    pub queued_seek: bool,
}

#[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
impl LockCommands {
    pub(super) fn apply(&mut self, cmd: &Value, base: bilikara_rust::output_controller::Transport) {
        use bilikara_rust::output_controller::{Transport, control};
        let Ok(action) = crate::native_host::native_output::controller::transport_command(cmd)
        else {
            return;
        };
        let state = Transport {
            playing: self.playing.unwrap_or(base.playing),
            position: self.position.unwrap_or(base.position),
            ..base
        };
        if let Ok(intent) = control(state, action) {
            if intent.restart {
                self.position = Some(intent.transport.position);
                self.playing = cmd["play_intent"].as_bool().or(self.playing);
            } else {
                self.playing = Some(intent.transport.playing);
            }
            self.through = cmd["seq"].as_u64().unwrap_or_default();
        }
    }
}

impl PlayerControls {
    pub(super) fn is_full(&self) -> bool {
        self.commands.len() >= 16
    }

    pub(super) fn clear(&mut self) {
        #[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
        {
            self.page = PageDelivery::default();
        }
        if !self.commands.is_empty() {
            self.commands.clear();
            self.revision = self.revision.saturating_add(1);
        }
        // Keep the sequence across reinitialization: late ACKs cannot name new commands.
    }

    pub(super) fn head(&self) -> Option<&Value> {
        self.commands.front()
    }

    fn acknowledge(&mut self, seq: u64) -> bool {
        if self.head().is_some_and(|command| command["seq"] == seq) {
            self.commands.pop_front();
            self.revision = self.revision.saturating_add(1);
            true
        } else {
            false
        }
    }
}

impl AppState {
    #[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
    pub(crate) fn lock_commands(
        &self,
        base: bilikara_rust::output_controller::Transport,
    ) -> LockCommands {
        let queue = &self.player_controls;
        // Each command counts once, also while its ACK is on the way.
        let mut result = queue.page.acked;
        for cmd in &queue.commands {
            // Next still belongs to the controller, including its version check.
            if cmd["action"] == "next-track" {
                break;
            }
            let seq = cmd["seq"].as_u64().unwrap_or_default();
            if seq <= queue.page.begun {
                result.through = seq;
                continue;
            }
            if cmd["play_intent"].is_null()
                && matches!(
                    cmd["action"].as_str(),
                    Some("seek-absolute" | "seek-relative")
                )
            {
                result.queued_seek = true;
            }
            result.apply(cmd, base);
        }
        result
    }

    /// The play intent of the page contains this control.
    #[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
    pub(crate) fn page_intent_covers(&self, seq: u64) -> bool {
        self.player_controls.page.begun >= seq
    }

    /// The page has begun every command up to `through`. `base` is its state
    /// before them, so this comes before storing the report that says so.
    #[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
    pub(super) fn begin_page_commands(
        &mut self,
        through: u64,
        base: bilikara_rust::output_controller::Transport,
    ) {
        let PlayerControls { commands, page, .. } = &mut self.player_controls;
        for cmd in &*commands {
            let seq = cmd["seq"].as_u64().unwrap_or_default();
            if seq > through || cmd["action"] == "next-track" {
                break;
            }
            if seq > page.begun {
                page.acked.apply(cmd, base);
            }
        }
        page.begun = page.begun.max(through);
    }

    #[cfg(all(feature = "native-host", any(target_os = "ios", test)))]
    pub(crate) fn accept_lock_commands(&mut self, through: u64) {
        let queue = &mut self.player_controls;
        while let Some(seq) = queue.head().and_then(|cmd| cmd["seq"].as_u64())
            && seq <= through
        {
            queue.acknowledge(seq);
        }
        queue.page = PageDelivery::default();
    }

    #[cfg(feature = "native-host")]
    pub(crate) fn last_player_control_sequence(&self) -> u64 {
        self.player_controls.sequence
    }

    pub(super) fn player_control_head(&self) -> Option<Value> {
        self.player_controls.head().cloned()
    }

    pub(super) fn enqueue_player_control(
        &mut self,
        control: PlayerControlInput,
        now: f64,
    ) -> Result<Value, ExecuteError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| rejected("uninitialized", "AppState is unavailable"))?;
        if control.action == "next-track"
            && control
                .expected_queue_version
                .as_ref()
                .is_some_and(|v| v != &data.queue_version())
        {
            return Err(rejected_with_details(
                "queue_changed",
                "队列已更新，请刷新后重试",
                json!({"snapshot":data.snapshot().ok()}),
            ));
        }
        if control.playback_generation != data.playback_generation
            || data.current_item.as_ref().map(|item| item.id.as_str()) != Some(&control.item_id)
        {
            return Err(rejected("stale_command", "歌曲已切换，请重试当前操作"));
        }
        if ![
            "toggle-play",
            "play",
            "pause",
            "seek-relative",
            "seek-absolute",
            "next-track",
        ]
        .contains(&control.action.as_str())
        {
            return Err(rejected("invalid_player_control", "无效的播放操作"));
        }
        if !control.delta_seconds.is_finite()
            || control.delta_seconds.abs() > 300.0
            || control.target_seconds.is_some_and(|value| {
                !value.is_finite() || !(0.0..=PLAYER_STATUS_MAX_SECONDS).contains(&value)
            })
            || (control.action == "seek-absolute" && control.target_seconds.is_none())
        {
            return Err(rejected("invalid_player_control", "跳转范围无效"));
        }
        if control.play_intent.is_some() && control.action != "seek-absolute" {
            return Err(rejected("invalid_player_control", "无效的播放操作"));
        }
        let queue = &mut self.player_controls;
        if queue.commands.len() >= 16 {
            return Err(rejected("player_busy", "播放器仍在处理操作，请稍后再试"));
        }
        let sequence = queue
            .sequence
            .checked_add(1)
            .filter(|seq| *seq <= MAX_SAFE_JSON_INTEGER)
            .ok_or_else(|| ExecuteError::Internal("Player control sequence overflow".into()))?;
        let command = json!({"seq":sequence,"action":control.action,
            "playback_generation":control.playback_generation,"item_id":control.item_id,
            "delta_seconds":control.delta_seconds,"target_seconds":control.target_seconds,"issued_at":now});
        let mut command = command;
        if let Some(play_intent) = control.play_intent {
            command["play_intent"] = json!(play_intent);
        }
        if control.action == "next-track" {
            command["expected_queue_version"] = json!(
                control
                    .expected_queue_version
                    .unwrap_or_else(|| data.queue_version())
            );
        }
        queue.sequence = sequence;
        queue.commands.push_back(command.clone());
        queue.revision = queue.revision.saturating_add(1);
        Ok(command)
    }

    pub(super) fn execute_player_control(&mut self, request: AppStateRequest) -> AppStateResponse {
        let Some(data) = &self.data else {
            return uninitialized_response();
        };
        let snapshot = match data.snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => return execute_error_response(error),
        };
        let persistence = data.persistence_snapshot();
        let result = match request {
            AppStateRequest::IssuePlayerControl { control, now, .. } => {
                match self.enqueue_player_control(control, now) {
                    Ok(command) => json!({"command":command}),
                    Err(error) => return execute_error_response(error),
                }
            }
            AppStateRequest::AckPlayerControl { seq, .. } => {
                if seq > MAX_SAFE_JSON_INTEGER {
                    return invalid_request_response(
                        "invalid_sequence",
                        "Invalid player ACK sequence",
                    );
                }
                let acknowledged = self.player_controls.acknowledge(seq);
                #[cfg(feature = "native-host")]
                if acknowledged && self.player_controls.head().is_none() {
                    self.native_session.cast.confirm_handback_on_ack(seq);
                }
                json!({"acknowledged":acknowledged})
            }
            AppStateRequest::PlayerControlSnapshot { .. } => {
                json!({"command":self.player_control_head()})
            }
            _ => unreachable!("player delivery request group changed"),
        };
        AppStateResponse::Success(Box::new(AppStateSuccess {
            schema_version: SCHEMA_VERSION,
            status: "completed",
            committed: false,
            snapshot: Some(snapshot),
            persistence: Some(persistence),
            effects: PersistenceEffects::default(),
            result,
        }))
    }
}
