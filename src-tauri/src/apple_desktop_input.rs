//! Parent-shell adapter. No AppState or caller-selected path in this process.
use crate::backend_process::BackendProcess;
use bilikara_runtime::{experimental_libav::LocalPcm, native_host::android_local::Program};
use serde_json::json;
use std::{fs::File, path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread, time::Duration};

#[derive(Clone)]
pub(crate) struct Source {
    backend: BackendProcess,
    available: bool,
}
impl Source {
    pub(crate) fn new(backend: BackendProcess) -> Self {
        let available = backend.local_media(json!({"op":"status"}))
            .is_ok_and(|v| v["available"] == true);
        Self { backend, available }
    }
    pub(crate) fn available(&self) -> bool { self.available }
    pub(crate) fn open(&self, client: String, identity: Program) -> Option<(LocalProgram, File)> {
        let result = self.backend.local_media(json!({
            "op":"acquire", "client_id":client, "program":identity
        })).ok()?;
        let id = result["lease"].as_str()?.to_owned();
        let lease = Lease { backend: self.backend.clone(), id, running: Arc::new(AtomicBool::new(true)) };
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
        let id = lease.id.clone();
        let _monitor = thread::Builder::new().name("apple-media-lease".into()).spawn(move || {
            while running.load(Ordering::Acquire) {
                if !backend.local_media(json!({"op":"valid","lease":id}))
                    .is_ok_and(|v| v["valid"] == true)
                {
                    worker_valid.store(false, Ordering::Release);
                    break;
                }
                thread::sleep(Duration::from_millis(200));
            }
        }).ok()?;
        Some((LocalProgram { pcm, valid, _lease: lease }, video))
    }
}
struct Lease {
    backend: BackendProcess,
    id: String,
    running: Arc<AtomicBool>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        let _ = self.backend.local_media(json!({"op":"release","lease":self.id}));
    }
}
pub(crate) struct LocalProgram {
    pcm: LocalPcm,
    valid: Arc<AtomicBool>,
    _lease: Lease,
}
impl LocalProgram {
    pub(crate) fn valid(&self) -> bool { self.valid.load(Ordering::Acquire) }
    pub(crate) fn audio_end_frames(&self) -> i64 { self.pcm.end_frames() }
    pub(crate) fn read(&mut self, start: i64, key: f32, out: &mut [f32]) -> bool {
        self.pcm.read(start, key, out)
    }
}
