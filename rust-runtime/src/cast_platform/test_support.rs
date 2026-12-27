// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Thread-scoped registry: tests exercise production acquire/install paths without
//! replacing the process platform or affecting concurrent tests/worker threads.
use super::*;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

thread_local! {
    static REGISTRY: RefCell<Option<Arc<OnceLock<Installed>>>> = const { RefCell::new(None) };
}
pub(super) fn registry() -> Option<Arc<OnceLock<Installed>>> {
    REGISTRY.with(|slot| slot.borrow().clone())
}
pub(crate) fn scoped<T>(action: impl FnOnce() -> T) -> T {
    struct Reset(Option<Arc<OnceLock<Installed>>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            REGISTRY.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let _reset = Reset(REGISTRY.with(|slot| slot.replace(Some(Arc::new(OnceLock::new())))));
    action()
}

#[derive(Default)]
pub(crate) struct RecordingPlatform {
    active: Mutex<BTreeSet<u64>>,
    pub events: Mutex<Vec<(u64, bool)>>,
    pub output_events: Mutex<Vec<(u64, bool)>>,
    output_modes: Mutex<BTreeMap<u64, ServiceOutputMode>>,
    pub facts_reads: std::sync::atomic::AtomicUsize,
    pub on_begin: Option<fn()>,
}
impl RecordingPlatform {
    pub fn active(&self) -> usize {
        self.active.lock().unwrap().len()
    }
    pub fn assert_finished(&self, scans: usize) {
        assert_eq!(self.active(), 0, "discovery lease leaked");
        let events = self.events.lock().unwrap();
        assert_eq!(
            events.len(),
            scans * 2,
            "missing or duplicate discovery lease"
        );
        for pair in events.chunks_exact(2) {
            assert!(pair[0].1);
            assert_eq!(pair[1], (pair[0].0, false));
        }
    }
}
impl CastPlatform for RecordingPlatform {
    fn discovery_begin(&self, id: u64) -> bool {
        assert!(self.active.lock().unwrap().insert(id));
        self.events.lock().unwrap().push((id, true));
        if let Some(check) = self.on_begin {
            check();
        }
        true
    }
    fn discovery_end(&self, id: u64) {
        assert!(self.active.lock().unwrap().remove(&id));
        self.events.lock().unwrap().push((id, false));
    }
    fn output_active(&self, id: u64, active: bool) -> Result<(), PlatformError> {
        self.output_mode(id, if active { 2 } else { 0 })
    }
    fn output_mode(&self, id: u64, mode: i32) -> Result<(), PlatformError> {
        let mut modes = self.output_modes.lock().unwrap();
        match mode {
            0 => {
                modes.remove(&id);
            }
            1 => {
                modes.insert(id, ServiceOutputMode::Retained);
            }
            2 => {
                modes.insert(id, ServiceOutputMode::Playing);
            }
            _ => panic!("unexpected output lease mode {mode}"),
        }
        self.output_events.lock().unwrap().push((id, mode != 0));
        Ok(())
    }
    fn network_facts(&self) -> NetworkFacts {
        self.facts_reads.fetch_add(1, Ordering::Relaxed);
        let modes = self.output_modes.lock().unwrap();
        let output_mode = if modes
            .values()
            .any(|mode| *mode == ServiceOutputMode::Playing)
        {
            ServiceOutputMode::Playing
        } else if modes.is_empty() {
            ServiceOutputMode::Stopped
        } else {
            ServiceOutputMode::Retained
        };
        NetworkFacts {
            output_mode: Some(output_mode),
            ..Default::default()
        }
    }
}
