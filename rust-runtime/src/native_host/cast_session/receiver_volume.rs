// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! RenderingControl belongs to the current cast connection, independently of Host gain.
use super::*;
use crate::dlna::control::ControlClient;
use std::time::Instant;

const SEND_INTERVAL: Duration = Duration::from_millis(150);
const POLL_INTERVAL: Duration = Duration::from_millis(30);
const SOAP_TIMEOUT: Duration = Duration::from_secs(3);
const RESTORE_TIMEOUT: Duration = Duration::from_millis(750);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Level {
    pub percent: u8,
    pub muted: bool,
}

#[derive(Clone, Copy)]
enum Command {
    Read,
    Write(Level),
}

#[derive(Default)]
pub(in crate::native_host) struct ReceiverVolume {
    renderer: Option<String>,
    declared: bool,
    pub(super) failed: bool,
    confirmed: Option<Level>,
    unconfirmed: Option<Level>,
    read_unavailable: bool,
    reconnecting: bool,
    pending: Option<Level>,
    in_flight: Option<Level>,
    output_cancel: CancellationToken,
}

impl ReceiverVolume {
    pub(super) fn reset_connection(&mut self, reconnect: bool) {
        self.output_cancel.cancel();
        if !reconnect || (!self.declared && !self.reconnecting) {
            *self = Self::default();
            return;
        }
        // An interrupted write may have reached the receiver. Replay a newer
        // queued request, or read back before using an older value again.
        if !self.reconnecting && !self.failed && self.pending.is_none() && self.in_flight.is_none()
        {
            self.pending = self.unconfirmed.or(self.confirmed);
        }
        self.in_flight = None;
        self.reconnecting = true;
        self.declared = false;
        self.failed = false;
        self.output_cancel = CancellationToken::new();
    }

    pub(super) fn connect(&mut self, renderer: String, declared: bool) {
        if self.renderer.as_ref() != Some(&renderer) || !declared {
            self.reset_connection(false);
        }
        self.renderer = Some(renderer);
        self.declared = declared;
    }

    pub(super) fn suspend_output(&mut self) {
        self.output_cancel.cancel();
        self.output_cancel = CancellationToken::new();
        self.pending = None;
        self.in_flight = None;
        self.confirmed = None;
        self.unconfirmed = None;
        self.read_unavailable = false;
        self.reconnecting = false;
        self.failed = false;
    }

    pub(super) fn recovered(&mut self) {
        if std::mem::take(&mut self.failed) && self.pending.is_none() {
            self.confirmed = None;
            self.unconfirmed = None;
        }
        if !self.reconnecting && self.pending.is_none() && self.in_flight.is_none() {
            self.pending = self.unconfirmed.or(self.confirmed);
            if self.pending.is_none() {
                self.read_unavailable = false;
            }
        }
    }

    pub(super) fn declared(&self) -> bool {
        self.declared
    }

    pub(super) fn level(&self) -> Option<Level> {
        self.confirmed
            .filter(|_| (self.declared || self.reconnecting) && !self.failed)
    }

    pub(super) fn can_write(&self) -> bool {
        self.declared
            && !self.failed
            && !self.reconnecting
            && (self.confirmed.is_some() || self.read_unavailable)
    }

    pub(super) fn reconnecting(&self) -> bool {
        self.reconnecting
    }

    pub(super) fn unconfirmed(&self) -> bool {
        self.read_unavailable
    }

    pub(super) fn requested_level(&self) -> Option<Level> {
        if self.failed {
            return None;
        }
        self.pending
            .or(self.in_flight)
            .or(self.unconfirmed)
            .or(self.level())
    }

    pub(super) fn enqueue(&mut self, level: Level) -> bool {
        if self.requested_level() == Some(level) {
            return false;
        }
        self.pending = Some(level);
        true
    }

    fn next(&mut self, can_write: bool) -> Option<Command> {
        if !self.declared || self.failed || self.in_flight.is_some() {
            return None;
        }
        if can_write && let Some(level) = self.pending.take() {
            self.in_flight = Some(level);
            return Some(Command::Write(level));
        }
        (self.pending.is_none()
            && (self.reconnecting || (self.confirmed.is_none() && !self.read_unavailable)))
            .then_some(Command::Read)
    }

    fn complete(&mut self, command: Command, result: Result<Level, ()>) {
        self.in_flight = None;
        self.reconnecting = false;
        match (command, result) {
            (Command::Write(_), Ok(level)) if self.read_unavailable => {
                self.unconfirmed = Some(level);
            }
            (_, Ok(level)) => {
                self.confirmed = Some(level);
                self.unconfirmed = None;
                self.read_unavailable = false;
            }
            (Command::Read, Err(())) => {
                self.confirmed = None;
                self.unconfirmed = None;
                self.read_unavailable = true;
            }
            (Command::Write(_), Err(())) => {
                // Stop writing on this transport, but keep newer unsent intent
                // in case the transport itself is about to reconnect.
                self.failed = true;
            }
        }
    }
}

fn active(cast: &State, operation: u64) -> bool {
    cast.operation == operation
        && !cast.room_held()
        && cast.owns_playback
        && cast.connected
        && cast.output_enabled
        && !cast.volume_host_gain
        && cast.phase == Phase::Active
}

pub(super) async fn run(operation: u64, client: Arc<ControlClient>, cancel: CancellationToken) {
    let fence = with_app(|app| Ok(app.native().cast.handoff.suppress.clone())).ok();
    let mut last_write: Option<Instant> = None;
    let mut restore_volume = None;
    while !cancel.is_cancelled() {
        if fence
            .as_ref()
            .is_some_and(|f| f.load(std::sync::atomic::Ordering::Acquire))
        {
            restore_volume = None;
            tokio::time::sleep(POLL_INTERVAL).await;
            continue;
        }
        let (suspended, work) = with_app(|app| {
            let cast = &app.native().cast;
            if cast.operation == operation && (!cast.output_enabled || cast.volume_host_gain) {
                return Ok((true, None));
            }
            let playing_program = cast.playback_generation;
            if !active(cast, operation) || !app.is_current_program(playing_program) {
                return Ok((false, None));
            }
            let can_write = last_write.is_none_or(|last| last.elapsed() >= SEND_INTERVAL);
            let receiver = &mut app.native().cast.receiver_volume;
            let confirmed = receiver.level();
            Ok((
                false,
                receiver
                    .next(can_write)
                    .map(|command| (command, receiver.output_cancel.clone(), confirmed)),
            ))
        })
        .unwrap_or_default();
        if suspended && let Some(percent) = restore_volume {
            if restore_muted_volume(&client, percent).await {
                restore_volume = None;
            }
            // Try once per suspension; keep a failed restore for teardown.
            while !cancel.is_cancelled() {
                let still_suspended = with_app(|app| {
                    let cast = &app.native().cast;
                    Ok(cast.operation == operation
                        && (!cast.output_enabled || cast.volume_host_gain))
                })
                .unwrap_or(false);
                if !still_suspended {
                    break;
                }
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(POLL_INTERVAL) => {}
                }
            }
        }
        if let Some((command, output_cancel, confirmed)) = work {
            if let Command::Write(level) = command
                && level.muted
            {
                restore_volume
                    .get_or_insert(confirmed.map_or(level.percent, |level| level.percent));
            }
            let request = async {
                match command {
                    Command::Read => {
                        client
                            .get_volume(&output_cancel)
                            .await
                            .result
                            .map(|percent| Level {
                                percent,
                                muted: false,
                            })
                    }
                    Command::Write(level) => client
                        .set_volume(if level.muted { 0 } else { level.percent }, &output_cancel)
                        .await
                        .result
                        .map(|()| level),
                }
            };
            let writing = matches!(command, Command::Write(_));
            if writing {
                last_write = Some(Instant::now());
            }
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = output_cancel.cancelled() => continue,
                result = tokio::time::timeout(SOAP_TIMEOUT, request) => result,
            };
            if writing {
                last_write = Some(Instant::now());
                if let Ok(Ok(level)) = result.as_ref() {
                    restore_volume = level.muted.then_some(level.percent);
                }
            }
            let _ = with_app(|app| {
                let cast = &mut app.native().cast;
                if cast.operation == operation
                    && cast.owns_playback
                    && cast.output_enabled
                    && !cast.volume_host_gain
                    && !cancel.is_cancelled()
                    && !output_cancel.is_cancelled()
                {
                    let result = result.ok().and_then(Result::ok).ok_or(());
                    cast.receiver_volume.complete(command, result);
                    app.native().revision += 1;
                }
                Ok(())
            });
        }
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
    if let Some(percent) = restore_volume
        && !fence.is_some_and(|f| f.load(std::sync::atomic::Ordering::Acquire))
    {
        restore_muted_volume(&client, percent).await;
    }
}

async fn restore_muted_volume(client: &ControlClient, percent: u8) -> bool {
    let cancel = CancellationToken::new();
    tokio::time::timeout(RESTORE_TIMEOUT, client.set_volume(percent, &cancel))
        .await
        .is_ok_and(|response| response.result.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cast_volume_reconnect_keeps_pending_intent_and_last_confirmation() {
        let mut volume = ReceiverVolume::default();
        let initial = Level {
            percent: 41,
            muted: false,
        };
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Read)));
        volume.complete(Command::Read, Ok(initial));
        let requested = Level {
            percent: 90,
            muted: false,
        };
        assert!(volume.enqueue(requested));
        assert_eq!(volume.level(), Some(initial));
        assert_eq!(volume.requested_level(), Some(requested));

        volume.reset_connection(true);
        assert!(volume.reconnecting());
        assert!(!volume.can_write());
        assert_eq!(volume.level(), Some(initial));
        assert_eq!(volume.requested_level(), Some(requested));
        volume.reset_connection(true); // A failed automatic connection attempt.
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Write(level)) if level == requested));
        volume.complete(Command::Write(requested), Ok(requested));
        assert_eq!(volume.level(), Some(requested));
        assert!(!volume.reconnecting());
        assert!(volume.next(true).is_none());

        volume.reset_connection(true);
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Write(level)) if level == requested));

        // A manual Connect reads the device, even when the same renderer is selected.
        volume.reset_connection(false);
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Read)));
        volume.complete(Command::Read, Ok(initial));

        assert!(volume.enqueue(Level {
            percent: 72,
            muted: true
        }));
        volume.reset_connection(true);
        volume.connect("replacement".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Read)));
        assert!(volume.level().is_none());

        // A cancelled request may have changed the physical volume before its
        // SOAP reply; automatic reconnect must read it instead of replaying 41.
        volume.complete(Command::Read, Ok(initial));
        assert!(volume.enqueue(Level {
            percent: 75,
            muted: false
        }));
        assert!(matches!(volume.next(true), Some(Command::Write(_))));
        volume.reset_connection(true);
        volume.connect("replacement".into(), true);
        assert!(volume.reconnecting());
        assert_eq!(volume.level(), Some(initial));
        assert!(matches!(volume.next(true), Some(Command::Read)));
    }

    #[test]
    fn cast_volume_write_failure_keeps_newer_unsent_intent_for_reconnect() {
        let mut volume = ReceiverVolume::default();
        let confirmed = Level {
            percent: 41,
            muted: false,
        };
        let sending = Level {
            percent: 25,
            muted: false,
        };
        let pending = Level {
            percent: 15,
            muted: false,
        };
        volume.connect("receiver".into(), true);
        volume.complete(Command::Read, Ok(confirmed));
        volume.enqueue(sending);
        assert!(matches!(volume.next(true), Some(Command::Write(level)) if level == sending));
        volume.enqueue(pending);
        volume.complete(Command::Write(sending), Err(()));
        assert!(!volume.can_write());
        assert!(volume.next(true).is_none());
        volume.reset_connection(true);
        assert_eq!(volume.level(), Some(confirmed));
        volume.connect("receiver".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Write(level)) if level == pending));
    }
}
