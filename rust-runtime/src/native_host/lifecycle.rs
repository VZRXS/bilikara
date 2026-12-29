// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! When the system moved the app to the background, and whether it ran there.
//!
//! Phases and seconds only, for diagnostics. The file survives a kill, so the
//! next start can tell how long the app had been in the background by then.
use super::*;
use serde::{Deserialize, Serialize};
use std::{io::Read, sync::Mutex};

const FILE: &str = "host-lifecycle.json";
const KEPT: usize = 24;
/// The monitor looks once a second. A longer pause than this is no busy phone.
const SUSPENDED: f64 = 5.0;
const HEARTBEAT: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Active,
    Inactive,
    Background,
    Foreground,
    /// The system ended the extra time it had granted in the background.
    TimeOver,
    /// Nothing ran for this long.
    Suspended,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    phase: Phase,
    /// Seconds since the Host started.
    at: u64,
    /// `Background`: extra time granted. `Suspended`: length of the pause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seconds: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    schema_version: u32,
    alive: u64,
    entries: Vec<Entry>,
}
impl Run {
    fn push(&mut self, entry: Entry) {
        if self.entries.len() == KEPT {
            self.entries.remove(0);
        }
        self.entries.push(entry);
    }
    /// Where the run was: a pause or an end of extra time changes nothing.
    fn phase(&self) -> Option<Entry> {
        self.entries
            .iter()
            .rfind(|e| !matches!(e.phase, Phase::Suspended | Phase::TimeOver))
            .copied()
    }
    fn background(&self) -> bool {
        self.phase().is_some_and(|e| e.phase == Phase::Background)
    }
}

struct State {
    run: Run,
    previous: Option<Run>,
    began: f64,
    seen: f64,
    saved: f64,
    changed: bool,
}
pub(super) struct Log {
    state: Mutex<State>,
    /// When the App came back to the screen last.
    returned: tokio::sync::watch::Sender<Option<std::time::Instant>>,
    away: AtomicBool,
}
impl Default for Log {
    fn default() -> Self {
        let now = now();
        let state = Mutex::new(State {
            run: Run {
                schema_version: 1,
                ..Run::default()
            },
            previous: None,
            began: now,
            seen: now,
            saved: 0.0,
            changed: false,
        });
        Self {
            state,
            returned: tokio::sync::watch::Sender::new(None),
            away: AtomicBool::new(false),
        }
    }
}
impl Log {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub(super) fn returned(&self) -> Option<std::time::Instant> {
        *self.returned.borrow()
    }
    /// The App is not on the screen, where iOS refuses it the graphics device and
    /// the video encoder. Never blocks.
    pub(super) fn away(&self) -> bool {
        self.away.load(Ordering::Acquire)
    }
    /// Resolves when the App comes back to the screen the next time.
    pub(super) async fn returns(&self) {
        let mut returned = self.returned.subscribe();
        if returned.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
    fn enter(&self, phase: Phase, seconds: Option<f64>, now: f64) {
        let mut state = self.state();
        state.look(now);
        let at = (now - state.began).max(0.0) as u64;
        state.run.push(Entry {
            phase,
            at,
            seconds: seconds
                .filter(|s| s.is_finite() && (0.0..=86_400.0).contains(s))
                .map(|s| s as u64),
        });
        state.changed = true;
    }
    /// The monitor's look, once a second.
    pub(super) fn tick(&self, directory: &Path, now: f64) {
        let bytes = {
            let mut state = self.state();
            if state.run.entries.is_empty() {
                state.seen = now;
                return;
            }
            state.look(now);
            let due = state.run.background() && now - state.saved >= HEARTBEAT;
            if !state.changed && !due {
                return;
            }
            state.changed = false;
            state.saved = now;
            state.run.alive = (now - state.began).max(0.0) as u64;
            serde_json::to_vec(&state.run)
        };
        let saved = bytes.map_err(std::io::Error::from).and_then(|bytes| {
            crate::native_host_storage::publish_sidecar(directory, &directory.join(FILE), &bytes)
        });
        if saved.is_err() {
            eprintln!("[host-lifecycle] could not save");
        }
    }
    /// Takes the record that an ended run could not remove itself.
    pub(super) fn recall(&self, directory: &Path) {
        let path = directory.join(FILE);
        let read = || -> std::io::Result<Run> {
            crate::native_host_storage::regular_sidecar(&path)?;
            let mut bytes = Vec::new();
            std::fs::File::open(&path)?
                .take(16_384)
                .read_to_end(&mut bytes)?;
            Ok(serde_json::from_slice(&bytes)?)
        };
        let previous = read()
            .ok()
            .filter(|run| run.schema_version == 1 && run.entries.len() <= KEPT);
        let _ = std::fs::remove_file(&path);
        self.state().previous = previous;
    }
    pub(super) fn close(&self, directory: &Path) {
        let mut state = self.state();
        if !std::mem::take(&mut state.run.entries).is_empty() {
            let _ = std::fs::remove_file(directory.join(FILE));
        }
    }
    pub(super) fn report(&self) -> Value {
        let state = self.state();
        let previous = state.previous.as_ref().map(|run| {
            json!({
                "ended_in": run.phase().map(|e| e.phase),
                "seconds_there": run.phase().map(|e| run.alive.saturating_sub(e.at)),
                "entries": run.entries,
            })
        });
        json!({"entries": state.run.entries, "previous_run_not_closed": previous})
    }
}
impl State {
    fn look(&mut self, now: f64) {
        let pause = now - self.seen;
        if pause >= SUSPENDED && !self.run.entries.is_empty() {
            self.run.push(Entry {
                phase: Phase::Suspended,
                at: (self.seen - self.began).max(0.0) as u64,
                seconds: Some(pause as u64),
            });
            self.changed = true;
        }
        self.seen = now;
    }
}

/// The shell's reports. It keeps no Host alive.
#[derive(Clone)]
pub struct Lifecycle(pub(super) std::sync::Weak<HostContext>);
impl Lifecycle {
    /// Never blocks on files or the application state: UIKit calls it on the
    /// main thread.
    pub fn enter(&self, phase: Phase, seconds: Option<f64>) {
        let Some(context) = self.0.upgrade() else {
            return;
        };
        context.network.lifecycle.enter(phase, seconds, now());
        match phase {
            Phase::Background => context
                .network
                .lifecycle
                .away
                .store(true, Ordering::Release),
            Phase::Foreground | Phase::Active => {
                context
                    .network
                    .lifecycle
                    .away
                    .store(false, Ordering::Release);
                context.network.continued.ask();
            }
            _ => {}
        }
        #[cfg(any(target_os = "ios", test))]
        match phase {
            Phase::Background => context.network.background.away(&context),
            Phase::Foreground => context.network.background.back(),
            _ => {}
        }
        if phase == Phase::Foreground {
            context.network.listener.check();
            let now = Some(std::time::Instant::now());
            context.network.lifecycle.returned.send_replace(now);
            crate::cast_compositor::back_on_screen();
            context.network.wake(network::RefreshReason::Resume);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("bilikara-lifecycle-{}", token().unwrap()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn log(began: f64) -> Log {
        let log = Log::default();
        {
            let mut state = log.state();
            state.began = began;
            state.seen = began;
        }
        log
    }

    #[test]
    fn a_killed_run_tells_how_long_it_had_been_in_the_background() {
        let directory = Directory::new();
        let first = log(1000.0);
        // A platform that reports nothing leaves no file.
        first.tick(&directory.0, 1001.0);
        assert!(!directory.0.join(FILE).exists());
        first.enter(Phase::Active, None, 1001.0);
        first.enter(Phase::Background, Some(29.6), 1002.0);
        for second in 1002..1031 {
            first.tick(&directory.0, f64::from(second));
        }
        // Killed here. The file is at most one heartbeat old.
        let second = log(2000.0);
        second.recall(&directory.0);
        assert!(!directory.0.join(FILE).exists());
        let report = second.report();
        let previous = &report["previous_run_not_closed"];
        assert_eq!(previous["ended_in"], "background");
        assert_eq!(previous["seconds_there"], 20);
        assert_eq!(
            previous["entries"][1],
            json!({"phase":"background","at":2,"seconds":29})
        );
        assert_eq!(report["entries"], json!([]));
    }

    #[test]
    fn a_pause_is_measured_before_the_return_and_a_closed_run_leaves_nothing() {
        let directory = Directory::new();
        let log = log(1000.0);
        log.enter(Phase::Background, None, 1001.0);
        log.tick(&directory.0, 1002.0);
        log.enter(Phase::TimeOver, None, 1005.0);
        log.enter(Phase::Foreground, None, 1305.0);
        log.tick(&directory.0, 1306.0);
        assert_eq!(
            log.report()["entries"],
            json!([
                {"phase":"background","at":1},
                {"phase":"time_over","at":5},
                {"phase":"suspended","at":5,"seconds":300},
                {"phase":"foreground","at":305},
            ])
        );
        assert!(directory.0.join(FILE).exists());
        log.close(&directory.0);
        assert!(!directory.0.join(FILE).exists());
    }

    #[test]
    fn the_record_is_bounded_and_a_damaged_one_is_dropped() {
        let directory = Directory::new();
        let log = log(0.0);
        for second in 0..100 {
            log.enter(Phase::Inactive, Some(f64::NAN), f64::from(second));
        }
        log.tick(&directory.0, 100.0);
        let entries = log.report()["entries"].as_array().unwrap().clone();
        assert_eq!(entries.len(), KEPT);
        assert_eq!(entries[KEPT - 1], json!({"phase":"inactive","at":99}));
        std::fs::write(directory.0.join(FILE), b"{\"entries\":").unwrap();
        log.recall(&directory.0);
        assert!(log.report()["previous_run_not_closed"].is_null());
        assert!(!directory.0.join(FILE).exists());
    }
}
