// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Parent-shell adapter. No AppState or caller-selected path in this process.
use crate::backend_process::BackendProcess;
use bilikara_runtime::{experimental_libav::LocalPcm, native_host::android_local::Program};
use serde_json::json;
use std::{
    fs::File,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

// One shell process owns the private local-media endpoint. Never reuse an
// acquisition ID, including after bridge recreation or a lost response.
static NEXT_LEASE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub(crate) struct Source {
    backend: BackendProcess,
    available: bool,
    #[cfg(target_os = "windows")]
    preference: PathBuf,
}
impl Source {
    pub(crate) fn new(
        backend: BackendProcess,
        #[cfg(target_os = "windows")] preference: PathBuf,
    ) -> Self {
        let available = backend
            .local_media(json!({"op":"status"}))
            .is_ok_and(|v| v["available"] == true);
        Self {
            backend,
            available,
            #[cfg(target_os = "windows")]
            preference,
        }
    }
    #[cfg(target_os = "windows")]
    pub(crate) fn preferred(&self) -> bool {
        use crate::native_media::{EnginePreference, load_preference};
        load_preference(&self.preference).ok().flatten() == Some(EnginePreference::Windows)
    }
    #[cfg(target_os = "windows")]
    pub(crate) fn set_preference(&self, enabled: bool) -> Result<(), String> {
        use crate::native_media::{EnginePreference, save_preference};
        save_preference(
            &self.preference,
            if enabled {
                EnginePreference::Windows
            } else {
                EnginePreference::Legacy
            },
        )
    }
    pub(crate) fn available(&self) -> bool {
        self.available
    }
    pub(crate) fn open(&self, client: String, identity: Program) -> Option<(LocalProgram, File)> {
        let retired: Vec<_> = self
            .backend
            .retired_local_media
            .lock()
            .ok()?
            .iter()
            .copied()
            .collect();
        if !retired.into_iter().all(|id| release(&self.backend, id)) {
            return None;
        }
        let id = NEXT_LEASE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()?;
        // The guard exists before sending the request. Even a response lost
        // after Host admission must eventually retire the exact pins.
        let lease = Lease {
            backend: self.backend.clone(),
            id,
            running: Arc::new(AtomicBool::new(true)),
        };
        let acquire = json!({"op":"acquire", "lease":id, "client_id":client, "program":identity});
        let result = self
            .backend
            .local_media(acquire.clone())
            .or_else(|_| self.backend.local_media(acquire))
            .ok()?;
        if result["lease"].as_u64() != Some(id) {
            return None;
        }
        let path = |name: &str| -> Option<PathBuf> {
            let p = PathBuf::from(result[name].as_str()?);
            (p.is_absolute() && p.is_file()).then_some(p)
        };
        let video = File::open(path("video")?).ok()?;
        let pcm = LocalPcm::open(&path("companion")?, File::open(path("audio")?).ok()?)?;
        let valid = Arc::new(AtomicBool::new(true));
        let worker_valid = valid.clone();
        let running = lease.running.clone();
        let backend = lease.backend.clone();
        let _monitor = thread::Builder::new()
            .name("desktop-media-lease".into())
            .spawn(move || {
                let mut failures = 0;
                while running.load(Ordering::Acquire) {
                    match backend
                        .local_media(json!({"op":"valid","lease":id}))
                        .ok()
                        .and_then(|reply| reply["valid"].as_bool())
                    {
                        Some(true) => failures = 0,
                        Some(false) => break,
                        None => {
                            failures += 1;
                            if failures == 3 {
                                break;
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                worker_valid.store(false, Ordering::Release);
            })
            .ok()?;
        Some((
            LocalProgram {
                pcm,
                valid,
                _lease: lease,
            },
            video,
        ))
    }
}
struct Lease {
    backend: BackendProcess,
    id: u64,
    running: Arc<AtomicBool>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        let backend = self.backend.clone();
        let id = self.id;
        if let Ok(mut retired) = backend.retired_local_media.lock() {
            retired.insert(id);
        }
        // Do not occupy the media worker while waiting for a private HTTP
        // response. A later open also reconciles any unacknowledged release.
        let _ = thread::Builder::new()
            .name("desktop-media-release".into())
            .spawn(move || {
                for delay in [0, 200, 800] {
                    thread::sleep(Duration::from_millis(delay));
                    if release(&backend, id) {
                        break;
                    }
                }
            });
    }
}
fn release(backend: &BackendProcess, id: u64) -> bool {
    if !backend
        .local_media(json!({"op":"release","lease":id}))
        .is_ok_and(|reply| reply["released"] == true)
    {
        return false;
    }
    if let Ok(mut retired) = backend.retired_local_media.lock() {
        retired.remove(&id);
    }
    true
}

pub(crate) struct LocalProgram {
    pcm: LocalPcm,
    valid: Arc<AtomicBool>,
    _lease: Lease,
}
impl LocalProgram {
    pub(crate) fn valid(&self) -> bool {
        self.valid.load(Ordering::Acquire)
    }
    pub(crate) fn audio_end_frames(&self) -> i64 {
        self.pcm.end_frames()
    }
    pub(crate) fn read(&mut self, start: i64, key: f32, out: &mut [f32]) -> bool {
        self.pcm.read(start, key, out)
    }
}
