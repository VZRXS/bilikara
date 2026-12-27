// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Cast session end summaries that survive a Host restart (diagnostics only).
//! A bounded `cast-session-ends.json` beside `cast-devices.json`, outside the
//! checkpoint. Records are typed: names must exactly match the classified
//! vocabularies of the cast trace (`dlna::diagnostics::history::vocabulary`),
//! numbers are typed per field and the version follows the installed version
//! syntax, so no address, URL, title, body or credential can be kept. The same
//! check applies when a record is written and when the file is read back; a
//! file that fails it is never overwritten and is only reported unavailable.
//!
//! File IO never runs under the AppState lock: AppState records into a small
//! shared store, and a single writer thread (started once the data directory
//! is owned) loads the file and persists the latest version after Ready.
use crate::dlna::diagnostics::{StageFacts, vocabulary as names};
use crate::native_host_storage::{publish_sidecar, regular_sidecar as regular};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::JoinHandle,
    time::Duration,
};

mod context;
pub(crate) use context::*;

pub(crate) const FILE: &str = "cast-session-ends.json";
const LIMIT: u64 = 64 * 1024;
pub(crate) const MAX_ENTRIES: usize = 5;
pub(crate) const MAX_STAGES: usize = 12;
const MAX_VERSION: usize = 64;
/// Attempts per version before waiting for a newer record.
const WRITE_ATTEMPTS: u32 = 3;
#[cfg(not(test))]
const RETRY_DELAY: Duration = Duration::from_secs(2);
#[cfg(test)]
const RETRY_DELAY: Duration = Duration::from_millis(20);
/// How long a diagnostics export waits for the initial load.
const LOAD_WAIT: Duration = Duration::from_millis(500);

/// Why a record was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Event {
    /// The session ended with an error and no automatic recovery.
    Ended,
    /// Automatic reconnects were exhausted; the session waits for the network.
    WaitingNetwork,
    /// The network wait expired and the session disconnected.
    WaitExpired,
}

/// One classified stage of the archived session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageRecord {
    pub stage: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upnp_code: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<String>,
}

impl StageRecord {
    /// From the trace's typed stage facts; names outside the vocabularies
    /// (a variant this build does not list) drop the stage or the field.
    pub(crate) fn from_facts(facts: &StageFacts) -> Option<Self> {
        Some(Self {
            stage: names::stage(facts.stage)?.to_owned(),
            at_ms: Some(facts.at_ms),
            attempt: Some(facts.attempt),
            elapsed_ms: facts.elapsed_ms,
            transport_error: facts
                .transport_error
                .and_then(names::transport_error)
                .map(str::to_owned),
            http_status: facts.http_status,
            upnp_code: facts.upnp_code,
            disposition: names::disposition(facts.disposition).map(str::to_owned),
        })
    }

    fn valid(&self) -> bool {
        names::stage(&self.stage).is_some()
            && self
                .transport_error
                .as_deref()
                .is_none_or(|value| names::transport_error(value).is_some())
            && self
                .disposition
                .as_deref()
                .is_none_or(|value| names::disposition(value).is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub event: Event,
    pub at_unix_ms: u64,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_mechanism: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<StageRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<FailureContext>,
}

impl Record {
    fn valid(&self) -> bool {
        names::reason(&self.reason).is_some()
            && self
                .stage
                .as_deref()
                .is_none_or(|value| names::stage(value).is_some())
            && self
                .end_mechanism
                .as_deref()
                .is_none_or(|value| names::end_mechanism(value).is_some())
            && self.app_version.as_deref().is_none_or(version)
            && self.context.as_ref().is_none_or(FailureContext::valid)
            && self.stages.len() <= MAX_STAGES
            && self.stages.iter().all(StageRecord::valid)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema_version: u32,
    entries: VecDeque<Record>,
}

/// `MAJOR.MINOR.PATCH` of up to nine digits each.
fn version_core(value: &str) -> bool {
    let numbers: Vec<_> = value.split('.').collect();
    numbers.len() == 3
        && numbers
            .iter()
            .all(|n| !n.is_empty() && n.len() <= 9 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The only stored version forms: the release core, or the core of a
/// development build (`0.9.0`, `0.9.0-dev`). Labels and build metadata are
/// free text (a pre-release or `+build` suffix can carry anything), so they
/// are never stored.
fn version(value: &str) -> bool {
    version_core(value.strip_suffix("-dev").unwrap_or(value))
}

/// The installed version reduced to a stored form: `0.9.0-dev-batch8 (9000016)`
/// becomes `0.9.0-dev`, `0.9.0+build` becomes `0.9.0`; a label whose core
/// is not `MAJOR.MINOR.PATCH` is none.
pub(crate) fn app_version(raw: Option<String>) -> Option<String> {
    let label = raw?.split_whitespace().next()?.to_owned();
    let label = label.split('+').next()?;
    let (core, pre) = label.split_once('-').unwrap_or((label, ""));
    if !version_core(core) || core.len() > MAX_VERSION {
        return None;
    }
    Some(if pre.starts_with("dev") {
        format!("{core}-dev")
    } else {
        core.to_owned()
    })
}

fn read(path: &Path) -> io::Result<VecDeque<Record>> {
    regular(path)?;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Cast session ends too large"));
    }
    let file: File = serde_json::from_slice(&bytes)?;
    if !matches!(file.schema_version, 1 | 2)
        || (file.schema_version == 1 && file.entries.iter().any(|e| e.context.is_some()))
        || file.entries.len() > MAX_ENTRIES
        || !file.entries.iter().all(Record::valid)
    {
        return Err(io::Error::other("Invalid cast session ends"));
    }
    Ok(file.entries)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Load {
    Loading,
    Available,
    /// The original file is malformed: preserve it, never write.
    Protected,
}

#[derive(Debug)]
struct Inner {
    load: Load,
    entries: VecDeque<Record>,
    /// Incremented per accepted record; `written` is the persisted version.
    version: u64,
    written: u64,
    /// A version that failed WRITE_ATTEMPTS times waits for a newer one.
    abandoned: u64,
    ready: bool,
    stop: bool,
    /// Set while the writer has no pending work (tests wait for it).
    idle: bool,
}

#[derive(Debug)]
struct Shared {
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Inner {
    fn pending(&self) -> bool {
        self.ready
            && self.load == Load::Available
            && self.version > self.written
            && self.version > self.abandoned
    }

    /// The file bytes of the current entries, dropping the oldest records
    /// when the encoding exceeds the size limit.
    fn encode(&mut self) -> Option<Vec<u8>> {
        let mut file = File {
            schema_version: 2,
            entries: self.entries.clone(),
        };
        let mut bytes = serde_json::to_vec(&file).ok()?;
        while bytes.len() as u64 > LIMIT && file.entries.len() > 1 {
            file.entries.pop_front();
            bytes = serde_json::to_vec(&file).ok()?;
        }
        if bytes.len() as u64 > LIMIT {
            return None;
        }
        self.entries = file.entries;
        Some(bytes)
    }
}

/// Test hooks for a directory: before each write (returning false makes that
/// write fail) and before the initial load.
#[cfg(test)]
pub(crate) type WriteHook = Arc<dyn Fn(&Path) -> bool + Send + Sync>;
#[cfg(test)]
pub(crate) static BEFORE_WRITE: Mutex<Vec<WriteHook>> = Mutex::new(Vec::new());
#[cfg(test)]
pub(crate) static BEFORE_LOAD: Mutex<Vec<WriteHook>> = Mutex::new(Vec::new());

#[cfg(test)]
fn run_hooks(hooks: &Mutex<Vec<WriteHook>>, directory: &Path) -> bool {
    let hooks = hooks.lock().unwrap_or_else(|p| p.into_inner()).clone();
    // Every hook runs (they may block or count), even after one fails.
    let mut ok = true;
    for hook in hooks {
        ok &= hook(directory);
    }
    ok
}

fn writer(shared: Arc<Shared>, directory: PathBuf) {
    let path = directory.join(FILE);
    #[cfg(test)]
    run_hooks(&BEFORE_LOAD, &directory);
    let loaded = read(&path);
    {
        let mut inner = shared.lock();
        match loaded {
            Ok(mut entries) => {
                // Records made while loading are newer than the file.
                entries.extend(inner.entries.drain(..));
                while entries.len() > MAX_ENTRIES {
                    entries.pop_front();
                }
                inner.entries = entries;
                inner.load = Load::Available;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                inner.load = Load::Available;
            }
            Err(_) => {
                eprintln!("[cast-storage] session ends unavailable; preserving original file");
                inner.load = Load::Protected;
            }
        }
        shared.changed.notify_all();
    }
    // Consecutive failures of one version; a newer version starts afresh.
    let mut failures = 0;
    let mut failing_version = 0;
    loop {
        let mut inner = shared.lock();
        while !inner.stop && !inner.pending() {
            inner.idle = true;
            shared.changed.notify_all();
            inner = shared
                .changed
                .wait(inner)
                .unwrap_or_else(|p| p.into_inner());
        }
        if !inner.pending() {
            inner.idle = true;
            shared.changed.notify_all();
            return;
        }
        inner.idle = false;
        let version = inner.version;
        let Some(bytes) = inner.encode() else {
            inner.abandoned = version;
            continue;
        };
        if version != failing_version {
            failing_version = version;
            failures = 0;
        }
        let stopping = inner.stop;
        drop(inner);
        #[cfg(test)]
        let result = if run_hooks(&BEFORE_WRITE, &directory) {
            publish_sidecar(&directory, &path, &bytes)
        } else {
            Err(io::Error::other("test write failure"))
        };
        #[cfg(not(test))]
        let result = publish_sidecar(&directory, &path, &bytes);
        let mut inner = shared.lock();
        if result.is_ok() {
            inner.written = inner.written.max(version);
            failures = 0;
            continue;
        }
        eprintln!("[cast-storage] session ends could not be saved");
        failures += 1;
        if stopping || failures >= WRITE_ATTEMPTS {
            // Kept in memory for this process; a newer record retries.
            inner.abandoned = version;
            failures = 0;
            continue;
        }
        let _ = shared
            .changed
            .wait_timeout_while(inner, RETRY_DELAY, |inner| !inner.stop)
            .unwrap_or_else(|p| p.into_inner());
    }
}

/// The typed export of the store: built only from validated records, so the
/// diagnostics artifact may include it after redaction.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Report {
    available: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    loading: bool,
    entries: VecDeque<Record>,
}

impl Report {
    pub(crate) fn value(&self) -> Value {
        if self.entries.len() > MAX_ENTRIES || !self.entries.iter().all(Record::valid) {
            return serde_json::json!({"available": false, "entries": []});
        }
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// Waits (bounded) for a store's initial load; held outside the AppState lock.
pub(crate) struct LoadWaiter(Arc<Shared>);

impl LoadWaiter {
    pub(crate) fn wait(&self) {
        let inner = self.0.lock();
        let _ = self
            .0
            .changed
            .wait_timeout_while(inner, LOAD_WAIT, |inner| inner.load == Load::Loading);
    }
}

/// The session end summaries of this data directory. Dropping the store
/// stops its writer after it persisted any pending records (Ready only).
#[derive(Debug)]
pub(crate) struct Store {
    shared: Arc<Shared>,
    writer: Option<JoinHandle<()>>,
}

impl Store {
    /// Called once the data directory is owned. `ready` is false while a
    /// native startup is pending: records stay in memory until `set_ready`.
    pub(crate) fn open(directory: &Path, ready: bool) -> Self {
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                load: Load::Loading,
                entries: VecDeque::new(),
                version: 0,
                written: 0,
                abandoned: 0,
                ready,
                stop: false,
                idle: false,
            }),
            changed: Condvar::new(),
        });
        let writer = {
            let shared = shared.clone();
            let directory = directory.to_owned();
            std::thread::Builder::new()
                .name("cast-session-ends".into())
                .spawn(move || writer(shared, directory))
        };
        let writer = match writer {
            Ok(handle) => Some(handle),
            Err(_) => {
                eprintln!("[cast-storage] session ends writer unavailable");
                shared.lock().load = Load::Protected;
                None
            }
        };
        Self { shared, writer }
    }

    /// Never blocks on file IO. Discard invalid optional context before
    /// validating the terminal evidence. On-disk records remain strictly checked.
    pub(crate) fn record(&self, mut record: Record) {
        record.context = record.context.filter(FailureContext::valid);
        if !record.valid() {
            return;
        }
        let mut inner = self.shared.lock();
        if inner.entries.len() == MAX_ENTRIES {
            inner.entries.pop_front();
        }
        inner.entries.push_back(record);
        inner.version += 1;
        inner.idle = false;
        self.shared.changed.notify_all();
    }

    /// Native startup is Ready: pending records may now be written.
    pub(crate) fn set_ready(&self) {
        let mut inner = self.shared.lock();
        inner.ready = true;
        self.shared.changed.notify_all();
    }

    /// Oldest first, for the Host diagnostics export. Never waits: it runs
    /// under the AppState lock, so an export first waits for the initial load
    /// outside that lock (`load_waiter`).
    pub(crate) fn report(&self) -> Report {
        let inner = self.shared.lock();
        Report {
            available: inner.load == Load::Available,
            loading: inner.load == Load::Loading,
            entries: inner.entries.clone(),
        }
    }

    /// A handle to wait for the initial load without the AppState lock.
    pub(crate) fn load_waiter(&self) -> LoadWaiter {
        LoadWaiter(self.shared.clone())
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Value {
        self.report().value()
    }

    /// Waits until the writer has loaded the file and has nothing pending.
    #[cfg(test)]
    pub(crate) fn settle(&self) {
        let inner = self.shared.lock();
        let (inner, timeout) = self
            .shared
            .changed
            .wait_timeout_while(inner, Duration::from_secs(10), |inner| {
                inner.load == Load::Loading || inner.pending() || !inner.idle
            })
            .unwrap_or_else(|p| p.into_inner());
        assert!(
            !timeout.timed_out(),
            "session ends writer did not settle: {inner:?}"
        );
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_all();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "cast-session-ends-{name}-{}-{}",
            std::process::id(),
            crate::native_host::token().unwrap()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn stage() -> StageRecord {
        StageRecord {
            stage: "Play".into(),
            at_ms: Some(0),
            attempt: Some(2),
            elapsed_ms: Some(3012),
            transport_error: Some("timeout".into()),
            http_status: None,
            upnp_code: None,
            disposition: Some("retrying".into()),
        }
    }

    fn record(reason: &str, at: u64) -> Record {
        Record {
            event: Event::Ended,
            at_unix_ms: at,
            reason: reason.into(),
            stage: Some("delivery_confirmation".into()),
            end_mechanism: Some("delivery_stalled".into()),
            app_version: Some("0.9.0-dev".into()),
            stages: vec![stage()],
            context: None,
        }
    }

    fn reopen(dir: &Path) -> Value {
        let store = Store::open(dir, true);
        store.settle();
        store.snapshot()
    }

    #[test]
    fn records_survive_a_restart_with_a_bounded_count_and_size() {
        let dir = directory("restart");
        let store = Store::open(&dir, false);
        store.record(record("cast_receiver_stalled", 1));
        store.settle();
        assert!(!dir.join(FILE).exists(), "nothing is written before Ready");
        store.set_ready();
        for at in 2..=8 {
            store.record(record("cast_receiver_unreachable", at));
        }
        store.settle();
        drop(store);
        let snapshot = reopen(&dir);
        let entries = &snapshot["entries"];
        assert_eq!(entries.as_array().unwrap().len(), MAX_ENTRIES);
        assert_eq!(entries[0]["at_unix_ms"], 4);
        assert_eq!(entries[4]["at_unix_ms"], 8);
        assert_eq!(entries[4]["stages"][0]["stage"], "Play");
        assert_eq!(snapshot["available"], true);
        assert!(fs::metadata(dir.join(FILE)).unwrap().len() <= LIMIT);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn records_keep_only_classified_names_and_typed_numbers() {
        let dir = directory("redaction");
        let store = Store::open(&dir, true);
        for invalid in [
            "",
            "token=secret",
            "192.168.1.20",
            "192.168.1.20:8200/desc",
            "歌名",
            "sample_user",
            "fd00::1",
            &"x".repeat(65),
        ] {
            store.record(record(invalid, 1));
        }
        for (field, value) in [
            ("stage", "http://receiver/"),
            ("stage", "Cookie:example"),
            ("end_mechanism", "sample_user"),
            ("app_version", "192.0.2.1"),
            ("app_version", "0.9"),
            ("app_version", "0.9.0-"),
            ("app_version", "0.9.0-a..b"),
            // A label or build suffix can carry free text; only the core
            // (and the -dev marker) is ever stored.
            ("app_version", "0.9.0-sampleuser"),
            ("app_version", "0.9.0-dev+192.0.2.1"),
            ("app_version", "0.9.0-dev-batch8"),
        ] {
            let mut bad = record("cast_receiver_stalled", 2);
            match field {
                "stage" => bad.stage = Some(value.into()),
                "end_mechanism" => bad.end_mechanism = Some(value.into()),
                _ => bad.app_version = Some(value.into()),
            }
            store.record(bad);
        }
        let mut bad_stage = record("cast_receiver_stalled", 3);
        bad_stage.stages[0].stage = "sample_user".into();
        store.record(bad_stage);
        let mut bad_error = record("cast_receiver_stalled", 3);
        bad_error.stages[0].transport_error = Some("opaque_token".into());
        store.record(bad_error);
        store.settle();
        assert!(!dir.join(FILE).exists());
        // Legitimate controls: a SOAP action stage, zero values, a prerelease
        // version and every typed field.
        let mut good = record("cast_receiver_stalled", 0);
        good.app_version = app_version(Some("0.9.0-dev-batch8 (9000016)".into()));
        assert_eq!(good.app_version.as_deref(), Some("0.9.0-dev"));
        good.stages[0].at_ms = Some(0);
        good.stages[0].http_status = Some(500);
        good.stages[0].upnp_code = Some(0);
        store.record(good.clone());
        store.settle();
        drop(store);
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        for private in ["192.168", "http:", "token", "歌名", "sample_user", "fd00"] {
            assert!(!text.contains(private), "{private}");
        }
        assert_eq!(reopen(&dir)["entries"], json!([good]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_context_preserves_the_terminal_204_on_write_and_restart() {
        let dir = directory("invalid-context");
        let store = Store::open(&dir, true);
        let mut expected = record("cast_purek_authorization_required", 1);
        expected.stage = Some("purek_description_before".into());
        expected.end_mechanism = None;
        expected.stages[0].stage = "purek_description_before".into();
        expected.stages[0].http_status = Some(204);
        expected.stages[0].transport_error = None;
        expected.stages[0].disposition = None;

        let mut entry = expected.clone();
        entry.context = Some(
            serde_json::from_value(json!({"connection_path":"initial","reconnect_count":1}))
                .unwrap(),
        );
        store.record(entry.clone());
        entry.reason = "unclassified".into();
        store.record(entry);
        store.settle();
        assert_eq!(store.report().value()["entries"], json!([expected]));
        drop(store);
        assert_eq!(reopen(&dir)["entries"], json!([expected]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_loss_is_checked_on_load_and_after_redaction() {
        let dir = directory("first-loss");
        let path = dir.join(FILE);
        let mut entry = record("authorization_required", 1);
        entry.context = Some(
            serde_json::from_value(json!({
                "connection_path":"auto_retry","reconnect_count":255,
                "first_loss":{"reason":"cast_receiver_stalled","end_mechanism":"delivery_stalled"},
                "output":{"delivery":"live","pipeline":"l1","paused":false},
                "transport":{"kind":"seek_absolute","before_ms":30000},
                "volume":{"kind":"mute","path":"receiver","before_ms":0}
            }))
            .unwrap(),
        );
        let file = json!({"schema_version":2,"entries":[entry]});
        fs::write(&path, file.to_string()).unwrap();
        assert_eq!(read(&path).unwrap()[0], entry);
        for (pointer, value) in [
            ("/connection_path", json!("initial")),
            ("/reconnect_count", json!(256)),
            ("/first_loss/reason", json!("sample_user")),
            ("/first_loss/end_mechanism", json!("192.0.2.1")),
            ("/output/delivery", json!("auto")),
            ("/transport/before_ms", json!(30001)),
            ("/volume/path", json!("unknown")),
            ("/volume/before_ms", json!(-1)),
            (
                "/volume",
                json!({"kind":"mute","path":"receiver","before_ms":0,"extra":0}),
            ),
        ] {
            let mut bad = file.clone();
            *bad["entries"][0]["context"].pointer_mut(pointer).unwrap() = value;
            fs::write(&path, bad.to_string()).unwrap();
            assert!(read(&path).is_err(), "{pointer}");
        }
        let mut old = file;
        old["schema_version"] = json!(1);
        fs::write(&path, old.to_string()).unwrap();
        assert!(read(&path).is_err());
        entry
            .context
            .as_mut()
            .unwrap()
            .volume
            .as_mut()
            .unwrap()
            .before_ms = 30_001;
        let report = Report {
            entries: VecDeque::from([entry]),
            available: true,
            loading: false,
        };
        assert_eq!(report.value(), json!({"available":false,"entries":[]}));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_malformed_oversized_or_untyped_file_is_preserved_and_reported() {
        for (name, bytes) in [
            ("malformed", b"{not json".to_vec()),
            ("unknown", br#"{"schema_version":1,"entries":[],"extra":1}"#.to_vec()),
            ("schema", br#"{"schema_version":3,"entries":[]}"#.to_vec()),
            ("private", br#"{"schema_version":1,"entries":[{"event":"ended","at_unix_ms":1,"reason":"http://x/"}]}"#.to_vec()),
            // Shape-valid but not classified: an address, a credential-like
            // stage, an IPv4 "version", a user name and a text number.
            ("untyped", br#"{"schema_version":1,"entries":[{"event":"ended","at_unix_ms":1,"reason":"fd00::1","stage":"Cookie:example","app_version":"192.0.2.1","stages":[{"stage":"sample_user","attempt":"opaque_token","http_status":"sample_body"}]}]}"#.to_vec()),
            ("version-suffix", br#"{"schema_version":1,"entries":[{"event":"ended","at_unix_ms":1,"reason":"timeout","app_version":"0.9.0-sampleuser+192.0.2.1"}]}"#.to_vec()),
            ("unclassified", br#"{"schema_version":1,"entries":[{"event":"ended","at_unix_ms":1,"reason":"sample_user"}]}"#.to_vec()),
            ("large", vec![b' '; LIMIT as usize + 1]),
        ] {
            let dir = directory(name);
            fs::write(dir.join(FILE), &bytes).unwrap();
            let store = Store::open(&dir, true);
            store.settle();
            assert_eq!(store.snapshot(), json!({"available":false,"entries":[]}), "{name}");
            store.record(record("cast_receiver_stalled", 1));
            store.settle();
            drop(store);
            assert_eq!(fs::read(dir.join(FILE)).unwrap(), bytes, "{name}");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_blocked_write_never_blocks_recording_and_the_latest_version_lands() {
        let dir = directory("blocked");
        let (entered, wait_entered) = std::sync::mpsc::channel();
        let (release, wait_release) = std::sync::mpsc::channel::<()>();
        let wait_release = Arc::new(Mutex::new(wait_release));
        let target = dir.clone();
        let hook: WriteHook = Arc::new(move |path: &Path| {
            if path == target {
                let _ = entered.send(());
                // Bounded, so a failure before the release cannot hang the cleanup.
                let _ = wait_release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
            }
            true
        });
        BEFORE_WRITE.lock().unwrap().push(hook.clone());
        let store = Store::open(&dir, true);
        store.record(record("cast_receiver_stalled", 1));
        wait_entered.recv().unwrap();
        // The writer is blocked in IO: recording and reading still proceed.
        for at in 2..=7 {
            store.record(record("cast_receiver_unreachable", at));
        }
        assert_eq!(
            store.snapshot()["entries"].as_array().unwrap().len(),
            MAX_ENTRIES
        );
        release.send(()).unwrap();
        wait_entered.recv().unwrap();
        release.send(()).unwrap();
        store.settle();
        drop(store);
        BEFORE_WRITE
            .lock()
            .unwrap()
            .retain(|other| !Arc::ptr_eq(other, &hook));
        let entries = reopen(&dir)["entries"].clone();
        let at: Vec<_> = entries
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["at_unix_ms"].as_u64().unwrap())
            .collect();
        assert_eq!(at, [3, 4, 5, 6, 7]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_installed_version_is_reduced_to_its_core_or_the_dev_marker() {
        for (raw, stored) in [
            ("0.9.0", Some("0.9.0")),
            ("0.9.0-dev-batch8 (9000016)", Some("0.9.0-dev")),
            ("0.9.0-dev", Some("0.9.0-dev")),
            ("0.9.0-sampleuser+192.0.2.1", Some("0.9.0")),
            ("1.2.3+build.5", Some("1.2.3")),
            ("192.0.2.1", None),
            ("sample", None),
            ("", None),
        ] {
            assert_eq!(app_version(Some(raw.into())).as_deref(), stored, "{raw}");
        }
    }

    #[test]
    fn stage_facts_drop_only_unclassified_fields() {
        let facts = |stage, error, disposition| StageFacts {
            stage,
            at_ms: 0,
            attempt: 1,
            elapsed_ms: Some(0),
            transport_error: error,
            http_status: Some(503),
            upnp_code: None,
            disposition,
        };
        let kept =
            StageRecord::from_facts(&facts("Play", Some("opaque_token"), "sample_user")).unwrap();
        assert_eq!(kept.transport_error, None);
        assert_eq!(kept.disposition, None);
        assert_eq!(
            (kept.at_ms, kept.attempt, kept.http_status),
            (Some(0), Some(1), Some(503))
        );
        assert!(
            StageRecord::from_facts(&facts("sample_user", Some("timeout"), "applied")).is_none()
        );
        let full = StageRecord::from_facts(&facts("Play", Some("timeout"), "applied")).unwrap();
        assert_eq!(
            (full.transport_error.as_deref(), full.disposition.as_deref()),
            (Some("timeout"), Some("applied"))
        );
    }

    #[test]
    fn a_newer_version_gets_its_own_write_attempts() {
        // Version A fails twice; B arrives during A's retry and fails once,
        // then the disk recovers: B must still be written.
        let dir = directory("attempts");
        let (signal, wait_signal) = std::sync::mpsc::channel();
        let (go, wait_go) = std::sync::mpsc::channel::<()>();
        let wait_go = Arc::new(Mutex::new(wait_go));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let target = dir.clone();
        let counter = calls.clone();
        let hook: WriteHook = Arc::new(move |path: &Path| {
            if path != target {
                return true;
            }
            let call = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if call == 2 {
                let _ = signal.send(());
                // Bounded, so a failure before the release cannot hang the cleanup.
                let _ = wait_go
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
            }
            call > 3
        });
        BEFORE_WRITE.lock().unwrap().push(hook.clone());
        let store = Store::open(&dir, true);
        store.record(record("cast_receiver_stalled", 1));
        wait_signal.recv().unwrap();
        store.record(record("cast_receiver_unreachable", 2));
        go.send(()).unwrap();
        store.settle();
        drop(store);
        BEFORE_WRITE
            .lock()
            .unwrap()
            .retain(|other| !Arc::ptr_eq(other, &hook));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 4);
        assert_eq!(reopen(&dir)["entries"].as_array().unwrap().len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_slow_initial_load_never_blocks_the_report() {
        let dir = directory("slow-load");
        fs::write(
            dir.join(FILE),
            br#"{"schema_version":1,"entries":[{"event":"ended","at_unix_ms":1,"reason":"timeout"}]}"#,
        )
        .unwrap();
        let (release, wait_release) = std::sync::mpsc::channel::<()>();
        let wait_release = Arc::new(Mutex::new(wait_release));
        let target = dir.clone();
        let hook: WriteHook = Arc::new(move |path: &Path| {
            if path == target {
                // Bounded, so a failure before the release cannot hang the cleanup.
                let _ = wait_release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
            }
            true
        });
        BEFORE_LOAD.lock().unwrap().push(hook.clone());
        let store = Store::open(&dir, true);
        let started = std::time::Instant::now();
        assert_eq!(
            store.snapshot(),
            json!({"available":false,"loading":true,"entries":[]})
        );
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "{:?}",
            started.elapsed()
        );
        // The bounded wait is for callers outside the AppState lock.
        let started = std::time::Instant::now();
        store.load_waiter().wait();
        assert!(started.elapsed() >= LOAD_WAIT);
        release.send(()).unwrap();
        // Each wait is bounded; a slow disk may need more than one.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while store.snapshot()["loading"] == true {
            assert!(std::time::Instant::now() < deadline, "never loaded");
            store.load_waiter().wait();
        }
        assert_eq!(store.snapshot()["entries"].as_array().unwrap().len(), 1);
        drop(store);
        BEFORE_LOAD
            .lock()
            .unwrap()
            .retain(|other| !Arc::ptr_eq(other, &hook));
        fs::remove_dir_all(dir).unwrap();
    }
}
