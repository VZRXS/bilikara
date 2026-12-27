// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Volatile observations only. No user values, positions or identifiers are persisted.
use super::{Mode, State};
use crate::app_state::cast::session_ends::{
    ACTION_WINDOW_MS, ConnectionPath, FailureContext, Output, Pipeline, Transport, TransportAction,
    Volume, VolumeAction, VolumePath,
};
use std::time::Instant;

#[derive(Default)]
pub(in crate::native_host) struct RecentActions {
    pub(super) connection: Option<ConnectionPath>,
    pub(super) at_failure: Option<FailureContext>,
    output: Option<(u64, Mode, Pipeline)>,
    transport: Option<(u64, Instant, TransportAction)>,
    volume: Option<(u64, Instant, VolumeAction, VolumePath)>,
}

impl State {
    pub(super) fn note_delivery(&mut self, mode: Mode) {
        let level = if self.composited.is_some() {
            Pipeline::L2
        } else if self.l1 {
            Pipeline::L1
        } else {
            Pipeline::L0
        };
        self.recent.output = Some((self.playback_generation, mode, level));
    }

    pub(super) fn note_transport(&mut self, kind: TransportAction) {
        self.recent.transport = Some((self.playback_generation, Instant::now(), kind));
    }

    pub(crate) fn note_volume(&mut self, kind: VolumeAction, path: VolumePath) {
        self.recent.volume = Some((self.playback_generation, Instant::now(), kind, path));
    }

    pub(super) fn failure_context(&self, now: Instant) -> FailureContext {
        let mut context = FailureContext {
            connection_path: self.recent.connection.unwrap_or(ConnectionPath::Unknown),
            reconnect_count: 0,
            first_loss: None,
            output: None,
            transport: None,
            volume: None,
        };
        if !self.connected {
            return context;
        }
        context.connection_path = ConnectionPath::Active;
        if !self.owns_playback || !self.output_enabled {
            return context;
        }
        // The new live generation clears l1 before SetURI. Retain the last
        // admitted pipeline of this program even if the new GET never arrives.
        if let Some((program, delivery, pipeline)) = self.recent.output
            && program == self.playback_generation
        {
            context.output = Some(Output {
                delivery,
                pipeline,
                paused: self.paused,
            });
        }
        let age = |program, at| {
            let ms = now.checked_duration_since(at)?.as_millis();
            (program == self.playback_generation && ms <= u128::from(ACTION_WINDOW_MS))
                .then_some(ms as u16)
        };
        if let Some((program, at, kind)) = self.recent.transport {
            context.transport = age(program, at).map(|before_ms| Transport { kind, before_ms });
        }
        if let Some((program, at, kind, path)) = self.recent.volume {
            context.volume = age(program, at).map(|before_ms| Volume {
                kind,
                path,
                before_ms,
            });
        }
        context
    }
}

#[test]
fn first_loss_actions_are_independent_and_expire_with_the_program() {
    use std::time::Duration;
    let mut state = State {
        connected: true,
        owns_playback: true,
        output_enabled: true,
        playback_generation: 7,
        ..Default::default()
    };
    state.note_delivery(Mode::Live);
    state.note_transport(TransportAction::SeekRelative);
    state.note_volume(VolumeAction::Mute, VolumePath::Receiver);
    let now = Instant::now();
    let context = state.failure_context(now);
    assert_eq!(context.output.unwrap().pipeline, Pipeline::L0);
    assert_eq!(
        context.transport.unwrap().kind,
        TransportAction::SeekRelative
    );
    assert_eq!(context.volume.unwrap().path, VolumePath::Receiver);
    let stale = state.failure_context(now + Duration::from_secs(31));
    assert!(stale.transport.is_none() && stale.volume.is_none());
    state.playback_generation += 1;
    let next = state.failure_context(now);
    assert!(next.output.is_none() && next.transport.is_none() && next.volume.is_none());
}
