// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A Host-only presentation suspension lease. AppState remains the sole owner
//! of playback identity and command admission; no saved JS snapshot is replayed.
use super::*;

pub(super) struct Lease {
    id: String,
    document: String,
    client: String,
    attempt: String,
    pub(super) checkpoint: Value,
}

impl AppState {
    pub(crate) fn remote_mode_active(&self) -> bool {
        self.native_session.remote_mode.is_some()
    }

    pub(crate) fn native_remote_mode_guard(&self) -> Result<(), ApiError> {
        if self.native_session.remote_mode.is_some() {
            Err(ApiError::new(
                409,
                "host_remote_mode",
                "本机 Host 正处于 Remote 模式，请返回 Host 后操作",
            ))
        } else {
            Ok(())
        }
    }

    pub(crate) fn native_remote_mode_snapshot(&self) -> Value {
        if self.native_session.remote_mode.is_none()
            && self.native_session.remote_mode_return.is_none()
        {
            return json!({"active":false,"return_hold":null});
        }
        let current = self.native_core_snapshot().ok();
        let hold = self
            .native_session
            .remote_mode_return
            .as_ref()
            .filter(|hold| {
                current.as_ref().is_some_and(|snapshot| {
                    hold["state_epoch"] == self.native_session.state_epoch
                        && hold["playback_generation"] == snapshot.playback_generation
                        && snapshot.current_item.as_ref().is_some_and(|item| {
                            hold["item_id"] == item.id
                                && hold["item_incarnation_id"] == item.item_incarnation_id
                        })
                })
            });
        match &self.native_session.remote_mode {
            Some(lease) => {
                json!({"active":true,"lease_id":lease.id,"document_id":lease.document,"client_id":lease.client,"attempt_id":lease.attempt})
            }
            None => json!({"active":false,"return_hold":hold}),
        }
    }

    pub(crate) fn native_remote_mode(
        &mut self,
        identity: &Identity,
        body: &Value,
    ) -> Result<Value, ApiError> {
        self.native_authorize(identity, true)?;
        let fields = body
            .as_object()
            .ok_or_else(|| ApiError::invalid("Invalid Remote mode request"))?;
        if fields.keys().any(|key| {
            ![
                "action",
                "document_id",
                "attempt_id",
                "lease_id",
                "state_epoch",
                "playback_generation",
                "item_id",
            ]
            .contains(&key.as_str())
        }) || identity.client.is_empty()
            || identity.client.len() > 128
        {
            return Err(ApiError::invalid("Invalid Remote mode request"));
        }
        let action = text(body, "action")?;
        let document = text(body, "document_id")?;
        if document.len() != 32 || !document.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ApiError::invalid("Invalid Host document"));
        }
        if action == "begin" {
            let attempt = text(body, "attempt_id")?;
            if attempt.len() != 32 || !attempt.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(ApiError::invalid("Invalid Remote mode attempt"));
            }
            self.native_remote_mode_guard()?;
            let snapshot = self.native_core_snapshot()?;
            let current_id = snapshot
                .current_item
                .as_ref()
                .map_or("", |item| item.id.as_str());
            if body["state_epoch"] != self.native_session.state_epoch
                || body["playback_generation"] != snapshot.playback_generation
                || body["item_id"].as_str() != Some(current_id)
            {
                return Err(ApiError::new(
                    409,
                    "remote_mode_changed",
                    "播放状态已变化，请重试",
                ));
            }
            let cast = self.native_session.cast.snapshot(self.cast_preferences()?);
            if self.player_control_head().is_some()
                || !self.native_session.local_output.remote_mode_ready()
                || cast["phase"].as_str() != Some("idle")
                || cast["busy"] == true
                || cast["connected"] == true
                || cast["owns_playback"] == true
                || cast["self_test"]["running"] == true
                || cast["pipeline_running"] == true
                || self.native_session.cast.room_busy
            {
                return Err(ApiError::new(
                    409,
                    "remote_mode_busy",
                    "请先断开正在使用的投屏/输出，并等待播放控制完成",
                ));
            }
            let observation = self.native_session.observation.as_ref();
            if let Some(claim) = &self.native_session.claim
                && (claim.client != identity.client
                    || claim.generation != snapshot.playback_generation
                    || !observation.is_some_and(|value| {
                        value["item_id"] == current_id
                            && value["playback_generation"] == snapshot.playback_generation
                            && value["is_paused"] == true
                    })
                    || !self
                        .native_session
                        .cast
                        .local_play_intent
                        .as_ref()
                        .is_some_and(|(generation, item, playing)| {
                            *generation == snapshot.playback_generation
                                && item == current_id
                                && !playing
                        }))
            {
                return Err(ApiError::new(
                    409,
                    "remote_mode_not_paused",
                    "尚未确认本机播放已暂停，请重试",
                ));
            }
            let item = snapshot.current_item.as_ref();
            let position = observation
                .filter(|value| {
                    value["item_id"] == current_id
                        && value["playback_generation"] == snapshot.playback_generation
                        && value["is_paused"] == true
                })
                .and_then(|value| value["current_time"].as_f64())
                .filter(|value| value.is_finite() && *value >= 0.0);
            let checkpoint = json!({"state_epoch":self.native_session.state_epoch,"playback_generation":snapshot.playback_generation,
                "item_id":current_id,"item_incarnation_id":item.map(|item|&item.item_incarnation_id),
                "variant_id":item.map(|item|&item.selected_audio_variant_id),"current_time":position});
            let id = crate::native_host::token()?;
            self.native_session.remote_mode = Some(Lease {
                id: id.clone(),
                document,
                client: identity.client.clone(),
                attempt,
                checkpoint: checkpoint.clone(),
            });
            self.native_session.remote_mode_return = None;
            self.native_session.revision += 1;
            return Ok(
                json!({"lease_id":id,"checkpoint":checkpoint,"snapshot":self.native_snapshot(true)?}),
            );
        }
        if !["check", "end", "recover"].contains(&action.as_str()) {
            return Err(ApiError::invalid("Invalid Remote mode action"));
        }
        let id = text(body, "lease_id")?;
        if self.native_session.remote_mode.is_none()
            && action == "end"
            && self
                .native_session
                .remote_mode_ended
                .as_ref()
                .is_some_and(|lease| {
                    lease.id == id && lease.client == identity.client && lease.document == document
                })
        {
            // The release reply may be lost. An exact retry only reads state.
            // Preserve position while its pause hold is still current, but
            // never rewind a new generation, variant or explicit queued play.
            let checkpoint = self
                .native_session
                .remote_mode_ended
                .as_ref()
                .unwrap()
                .checkpoint
                .clone();
            let snapshot = self.native_core_snapshot()?;
            let valid = self.player_control_head().is_none()
                && self.native_remote_mode_snapshot()["return_hold"].is_object()
                && checkpoint["state_epoch"] == self.native_session.state_epoch
                && checkpoint["playback_generation"] == snapshot.playback_generation
                && snapshot.current_item.as_ref().is_some_and(|item| {
                    checkpoint["item_id"] == item.id
                        && checkpoint["item_incarnation_id"] == item.item_incarnation_id
                        && checkpoint["variant_id"] == json!(item.selected_audio_variant_id)
                });
            return Ok(
                json!({"restored":valid,"checkpoint":valid.then_some(checkpoint),"snapshot":self.native_snapshot(true)?}),
            );
        }
        let lease = self
            .native_session
            .remote_mode
            .as_ref()
            .filter(|lease| lease.id == id)
            .ok_or_else(|| ApiError::new(409, "remote_mode_stale", "此 Remote 会话已失效"))?;
        // A newly admitted Host document may recover an abandoned lease using
        // the Host-only snapshot. Late close/check callbacks still need the
        // exact lease, so they cannot unlock a later Remote session.
        if action != "recover" && (lease.client != identity.client || lease.document != document) {
            return Err(ApiError::new(
                409,
                "remote_mode_stale",
                "此 Remote 会话不属于当前页面",
            ));
        }
        if action == "check" {
            return Ok(json!({"active":true,"checkpoint":lease.checkpoint}));
        }
        let checkpoint = lease.checkpoint.clone();
        let snapshot = self.native_core_snapshot()?;
        let current = snapshot.current_item.as_ref();
        let valid = checkpoint["state_epoch"] == self.native_session.state_epoch
            && checkpoint["playback_generation"] == snapshot.playback_generation
            && current.is_some_and(|item| {
                checkpoint["item_id"] == item.id
                    && checkpoint["item_incarnation_id"] == item.item_incarnation_id
                    && checkpoint["variant_id"] == json!(item.selected_audio_variant_id)
            });
        self.native_session.remote_mode_ended = self.native_session.remote_mode.take();
        self.native_session.remote_mode_return = current.map(|item|json!({"state_epoch":self.native_session.state_epoch,
            "playback_generation":snapshot.playback_generation,"item_id":item.id,"item_incarnation_id":item.item_incarnation_id}));
        self.native_session.revision += 1;
        Ok(
            json!({"restored":valid,"checkpoint":valid.then_some(checkpoint),"snapshot":self.native_snapshot(true)?}),
        )
    }
}
