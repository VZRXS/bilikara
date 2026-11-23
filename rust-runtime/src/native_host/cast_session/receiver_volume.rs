//! RenderingControl belongs to the current cast connection, independently of Host gain.
use super::*;
use crate::dlna::control::ControlClient;
use std::time::Instant;

const SEND_INTERVAL: Duration = Duration::from_millis(150);
const POLL_INTERVAL: Duration = Duration::from_millis(30);
const SOAP_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Level {
    pub percent: u8,
    pub muted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Generation {
    stream: u64,
    program: u64,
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
    level: Option<Level>,
    confirmed: Option<Level>,
    confirmed_on_device: bool,
    pending: Option<(Generation, Level)>,
    reapply: bool,
    delivery_cancel: CancellationToken,
}

impl ReceiverVolume {
    pub(super) fn reset_connection(&mut self, retain_confirmed: bool) {
        self.delivery_cancel.cancel();
        if !retain_confirmed || !self.confirmed_on_device {
            *self = Self::default();
        } else {
            self.delivery_cancel = CancellationToken::new();
            self.declared = false;
            self.failed = false;
            self.level = None;
            self.pending = None;
            self.reapply = false;
        }
    }

    pub(super) fn connect(&mut self, renderer: String, declared: bool) {
        if self.renderer.as_ref() != Some(&renderer) || !declared {
            *self = Self::default();
        }
        self.renderer = Some(renderer);
        self.declared = declared;
        self.reapply = declared && self.confirmed_on_device;
    }

    pub(super) fn start_delivery(&mut self) {
        self.delivery_cancel.cancel();
        self.delivery_cancel = CancellationToken::new();
        self.pending = None;
        if self.level.is_some() {
            self.level = self.confirmed;
        }
    }

    pub(super) fn recovered(&mut self) {
        self.failed = false;
        self.reapply = self.confirmed_on_device;
    }

    pub(super) fn level(&self) -> Option<Level> {
        self.level.filter(|_| self.declared && !self.failed)
    }

    #[cfg(test)]
    pub(super) fn confirmed_level(&self) -> Option<Level> {
        self.confirmed
    }

    pub(super) fn enqueue(&mut self, stream: u64, program: u64, level: Level) -> bool {
        if self.level == Some(level) {
            return false;
        }
        self.level = Some(level);
        self.pending = Some((Generation { stream, program }, level));
        true
    }

    fn next(&mut self, generation: Generation, can_write: bool) -> Option<Command> {
        if !self.declared || self.failed {
            return None;
        }
        if let Some((pending, _)) = self.pending
            && pending != generation
        {
            self.start_delivery();
        }
        if can_write {
            if let Some((_, level)) = self.pending.take() {
                self.reapply = false;
                return Some(Command::Write(level));
            }
            if self.reapply {
                self.reapply = false;
                return self.confirmed.map(Command::Write);
            }
        }
        (self.level.is_none() && !self.reapply).then_some(Command::Read)
    }

    fn complete(&mut self, result: Result<(Level, bool), ()>) {
        match result {
            Ok((level, confirmed_on_device)) => {
                self.confirmed = Some(level);
                self.confirmed_on_device = confirmed_on_device;
                if self.pending.is_none() {
                    self.level = Some(level);
                }
            }
            Err(()) => {
                self.failed = true;
                self.pending = None;
                self.level = None;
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
    while !cancel.is_cancelled() {
        let work = with_app(|app| {
            let cast = &app.native().cast;
            if !active(cast, operation) {
                return Ok(None);
            }
            let generation = Generation {
                stream: cast.generation,
                program: cast.playback_generation,
            };
            if !app.native_cast_program_matches(generation.program) {
                return Ok(None);
            }
            let can_write = last_write.is_none_or(|last| last.elapsed() >= SEND_INTERVAL);
            let receiver = &mut app.native().cast.receiver_volume;
            Ok(receiver
                .next(generation, can_write)
                .map(|command| (generation, command, receiver.delivery_cancel.clone())))
        })
        .ok()
        .flatten();
        if let Some((generation, command, delivery_cancel)) = work {
            let request = async {
                match command {
                    Command::Read => {
                        match client.get_volume(&delivery_cancel).await.result {
                            Ok(percent) => Ok((
                                Level {
                                    percent,
                                    muted: false,
                                },
                                true,
                            )),
                            // Some receivers implement only SetVolume. Invalid Action
                            // leaves it usable; do not write this unverified initial value.
                            Err(error) if error.upnp_code == Some(401) => Ok((
                                Level {
                                    percent: 100,
                                    muted: false,
                                },
                                false,
                            )),
                            Err(error) => Err(error),
                        }
                    }
                    Command::Write(level) => client
                        .set_volume(
                            if level.muted { 0 } else { level.percent },
                            &delivery_cancel,
                        )
                        .await
                        .result
                        .map(|()| (level, true)),
                }
            };
            let writing = matches!(command, Command::Write(_));
            if writing {
                last_write = Some(Instant::now());
            }
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = delivery_cancel.cancelled() => continue,
                result = tokio::time::timeout(SOAP_TIMEOUT, request) => result,
            };
            if writing {
                last_write = Some(Instant::now());
            }
            let _ = with_app(|app| {
                if !app.native_cast_program_matches(generation.program) {
                    return Ok(());
                }
                let cast = &mut app.native().cast;
                if cast.operation == operation
                    && cast.generation == generation.stream
                    && cast.owns_playback
                    && cast.output_enabled
                    && !cast.volume_host_gain
                    && !cancel.is_cancelled()
                    && !delivery_cancel.is_cancelled()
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cast_volume_reconnect_replays_only_the_same_receivers_confirmed_level() {
        let mut volume = ReceiverVolume::default();
        let generation = Generation {
            stream: 1,
            program: 2,
        };
        let initial = Level {
            percent: 41,
            muted: false,
        };
        volume.connect("first".into(), true);
        assert!(matches!(volume.next(generation, true), Some(Command::Read)));
        volume.complete(Ok((initial, true)));
        assert!(volume.enqueue(
            generation.stream,
            generation.program,
            Level {
                percent: 90,
                muted: false
            }
        ));

        volume.reset_connection(true);
        volume.connect("first".into(), true);
        assert!(
            matches!(volume.next(generation, true), Some(Command::Write(level)) if level == initial)
        );
        volume.complete(Ok((initial, true)));
        assert!(volume.next(generation, true).is_none());

        assert!(volume.enqueue(
            generation.stream,
            generation.program,
            Level {
                percent: 72,
                muted: true
            }
        ));
        volume.reset_connection(true);
        volume.connect("replacement".into(), true);
        assert!(matches!(volume.next(generation, true), Some(Command::Read)));
        assert!(volume.level().is_none());
    }
}
