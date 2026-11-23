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
    pending: Option<Level>,
    in_flight: Option<Level>,
    output_cancel: CancellationToken,
}

impl ReceiverVolume {
    pub(super) fn reset_connection(&mut self, retain_confirmed: bool) {
        self.output_cancel.cancel();
        let confirmed = self
            .confirmed
            .filter(|_| retain_confirmed && self.in_flight.is_none());
        let renderer = self.renderer.take().filter(|_| confirmed.is_some());
        *self = Self {
            renderer,
            confirmed,
            ..Self::default()
        };
    }

    pub(super) fn connect(&mut self, renderer: String, declared: bool) {
        if self.renderer.as_ref() != Some(&renderer) || !declared {
            *self = Self::default();
        }
        self.renderer = Some(renderer);
        self.declared = declared;
        // Only automatic reconnection carries a confirmed level through reset.
        // GetVolume is still required on a fresh, manual connection.
        self.pending = self.confirmed.take();
    }

    pub(super) fn suspend_output(&mut self) {
        self.output_cancel.cancel();
        self.output_cancel = CancellationToken::new();
        self.pending = None;
        self.in_flight = None;
        self.confirmed = None;
        self.failed = false;
    }

    pub(super) fn recovered(&mut self) {
        self.failed = false;
        if self.pending.is_none() && self.in_flight.is_none() {
            self.pending = self.confirmed;
        }
    }

    pub(super) fn declared(&self) -> bool {
        self.declared
    }

    pub(super) fn level(&self) -> Option<Level> {
        self.confirmed.filter(|_| self.declared && !self.failed)
    }

    pub(super) fn requested_level(&self) -> Option<Level> {
        self.pending.or(self.in_flight).or(self.level())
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
        (self.confirmed.is_none() && self.pending.is_none()).then_some(Command::Read)
    }

    fn complete(&mut self, result: Result<Level, ()>) {
        self.in_flight = None;
        match result {
            Ok(level) => {
                self.confirmed = Some(level);
            }
            Err(()) => {
                self.failed = true;
                self.pending = None;
                self.confirmed = None;
            }
        }
    }
}

fn active(cast: &State, operation: u64) -> bool {
    cast.operation == operation
        && cast.owns_playback
        && cast.connected
        && cast.output_enabled
        && !cast.volume_host_gain
        && cast.phase == Phase::Active
}

pub(super) async fn run(operation: u64, client: Arc<ControlClient>, cancel: CancellationToken) {
    let mut last_write: Option<Instant> = None;
    let mut restore_volume = None;
    while !cancel.is_cancelled() {
        let (suspended, work) = with_app(|app| {
            let cast = &app.native().cast;
            if cast.operation == operation && (!cast.output_enabled || cast.volume_host_gain) {
                return Ok((true, None));
            }
            let playing_program = cast.playback_generation;
            if !active(cast, operation) || !app.native_cast_program_matches(playing_program) {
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
                    cast.receiver_volume.complete(result);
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
    if let Some(percent) = restore_volume {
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
    fn cast_volume_reconnect_replays_only_the_same_receivers_confirmed_level() {
        let mut volume = ReceiverVolume::default();
        let initial = Level {
            percent: 41,
            muted: false,
        };
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Read)));
        volume.complete(Ok(initial));
        assert!(volume.enqueue(Level {
            percent: 90,
            muted: false
        }));

        volume.reset_connection(true);
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Write(level)) if level == initial));
        volume.complete(Ok(initial));
        assert!(volume.next(true).is_none());

        // A manual Connect reads the device, even when the same renderer is selected.
        volume.reset_connection(false);
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Read)));
        volume.complete(Ok(initial));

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
        volume.complete(Ok(initial));
        assert!(volume.enqueue(Level {
            percent: 75,
            muted: false
        }));
        assert!(matches!(volume.next(true), Some(Command::Write(_))));
        volume.reset_connection(true);
        volume.connect("replacement".into(), true);
        assert!(matches!(volume.next(true), Some(Command::Read)));
    }
}
