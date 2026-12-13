//! Cast session end summaries that survive a Host restart (diagnostics only).
//! A bounded `cast-session-ends.json` beside `cast-devices.json`, outside the
//! checkpoint. Records hold only classified codes, stage names and numbers:
//! no address, URL, title, body or credential. A malformed file never blocks
//! startup and is never overwritten; it is only reported as unavailable.
use crate::native_host_storage::{publish_sidecar, regular_sidecar as regular};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(crate) const FILE: &str = "cast-session-ends.json";
const LIMIT: u64 = 64 * 1024;
pub(crate) const MAX_ENTRIES: usize = 5;
pub(crate) const MAX_STAGES: usize = 12;
const MAX_CODE: usize = 64;
/// The classified stage fields a record keeps; every other field is dropped.
const STAGE_FIELDS: [&str; 8] = [
    "stage",
    "at_ms",
    "attempt",
    "elapsed_ms",
    "transport_error",
    "http_status",
    "upnp_code",
    "disposition",
];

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    pub stages: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema_version: u32,
    entries: VecDeque<Record>,
}

/// A code or stage name (for example `cast_receiver_stalled`, `action:Play`):
/// it starts with a letter, so a bare address never qualifies, and has no
/// separator a URL, path or sentence would need.
pub(crate) fn code(value: &str) -> bool {
    value.len() <= MAX_CODE
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b':'))
}

fn version(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_CODE
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'+'))
}

/// The installed version label without build decorations (for example
/// `0.9.0-dev-batch8` from `0.9.0-dev-batch8 (9000016)`), or none.
pub(crate) fn app_version(raw: Option<String>) -> Option<String> {
    raw.and_then(|raw| raw.split_whitespace().next().map(str::to_owned))
        .filter(|label| version(label))
}

/// Keep only the classified stage fields: strings must be codes, numbers
/// must be non-negative integers. Anything else is dropped, not escaped.
pub(crate) fn stage_summary(source: &Value) -> Option<Map<String, Value>> {
    let source = source.as_object()?;
    let mut stage = Map::new();
    for field in STAGE_FIELDS {
        let Some(value) = source.get(field) else {
            continue;
        };
        let kept = match value {
            Value::String(text) if code(text) => Some(value.clone()),
            Value::Number(number) if number.is_u64() => Some(value.clone()),
            _ => None,
        };
        if let Some(value) = kept {
            stage.insert(field.to_owned(), value);
        }
    }
    stage.get("stage").is_some().then_some(stage)
}

impl Record {
    fn valid(&self) -> bool {
        code(&self.reason)
            && self.stage.as_deref().is_none_or(code)
            && self.end_mechanism.as_deref().is_none_or(code)
            && self.app_version.as_deref().is_none_or(version)
            && self.stages.len() <= MAX_STAGES
            && self
                .stages
                .iter()
                .all(|stage| stage_summary(&Value::Object(stage.clone())).as_ref() == Some(stage))
    }
}

/// The loaded summaries and whether the original file may be replaced.
#[derive(Debug)]
pub(crate) struct Store {
    directory: PathBuf,
    entries: VecDeque<Record>,
    protected: bool,
    dirty: bool,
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
    if file.schema_version != 1
        || file.entries.len() > MAX_ENTRIES
        || !file.entries.iter().all(Record::valid)
    {
        return Err(io::Error::other("Invalid cast session ends"));
    }
    Ok(file.entries)
}

impl Store {
    pub(crate) fn load(directory: &Path) -> Self {
        let (entries, protected) = match read(&directory.join(FILE)) {
            Ok(entries) => (entries, false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (VecDeque::new(), false),
            Err(_) => {
                eprintln!("[cast-storage] session ends unavailable; preserving original file");
                (VecDeque::new(), true)
            }
        };
        Self {
            directory: directory.to_owned(),
            entries,
            protected,
            dirty: false,
        }
    }

    /// Records are diagnostic: an invalid one is dropped rather than failing
    /// the cast operation that produced it.
    pub(crate) fn record(&mut self, record: Record, ready: bool) {
        if !record.valid() {
            return;
        }
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(record);
        self.dirty = true;
        if ready {
            self.flush();
        }
    }

    /// Writes pending records once the native startup is Ready. A write
    /// failure keeps them in memory for the diagnostics of this process.
    pub(crate) fn flush(&mut self) {
        if !self.dirty || self.protected {
            return;
        }
        let mut file = File {
            schema_version: 1,
            entries: self.entries.clone(),
        };
        let mut bytes = serde_json::to_vec(&file).unwrap_or_default();
        while bytes.len() as u64 > LIMIT && file.entries.len() > 1 {
            file.entries.pop_front();
            bytes = serde_json::to_vec(&file).unwrap_or_default();
        }
        if bytes.is_empty() || bytes.len() as u64 > LIMIT {
            return;
        }
        let path = self.directory.join(FILE);
        if publish_sidecar(&self.directory, &path, &bytes).is_ok() {
            self.entries = file.entries;
            self.dirty = false;
        } else {
            eprintln!("[cast-storage] session ends could not be saved");
        }
    }

    /// Oldest first, for the Host diagnostics export.
    pub(crate) fn snapshot(&self) -> Value {
        serde_json::json!({"available":!self.protected,"entries":self.entries})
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

    fn record(reason: &str, at: u64) -> Record {
        Record {
            event: Event::Ended,
            at_unix_ms: at,
            reason: reason.into(),
            stage: Some("delivery_confirmation".into()),
            end_mechanism: Some("delivery_stalled".into()),
            app_version: Some("0.9.0-dev+b1".into()),
            stages: vec![
                stage_summary(&json!({"stage":"action:Play","attempt":2,"elapsed_ms":3012,
                    "transport_error":"timeout","disposition":"retrying"}))
                .unwrap(),
            ],
        }
    }

    #[test]
    fn records_survive_a_restart_with_a_bounded_count_and_size() {
        let dir = directory("restart");
        let mut store = Store::load(&dir);
        store.record(record("cast_receiver_stalled", 1), false);
        assert!(!dir.join(FILE).exists(), "nothing is written before Ready");
        store.flush();
        for at in 2..=8 {
            store.record(record("cast_receiver_unreachable", at), true);
        }
        let reopened = Store::load(&dir);
        let entries = &reopened.snapshot()["entries"];
        assert_eq!(entries.as_array().unwrap().len(), MAX_ENTRIES);
        assert_eq!(entries[0]["at_unix_ms"], 4);
        assert_eq!(entries[4]["at_unix_ms"], 8);
        assert_eq!(entries[4]["stages"][0]["stage"], "action:Play");
        assert_eq!(reopened.snapshot()["available"], true);
        assert!(fs::metadata(dir.join(FILE)).unwrap().len() <= LIMIT);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn records_keep_only_classified_codes_and_numbers() {
        // An address, URL, title or credential never reaches the file.
        let stage = stage_summary(&json!({"stage":"purek_description_before","attempt":1,
            "transport_error":"http://192.168.1.20:8200/desc","location":"http://192.168.1.20/",
            "elapsed_ms":-5,"disposition":"Applied 歌名","http_status":200}))
        .unwrap();
        assert_eq!(
            stage,
            json!({"stage":"purek_description_before","attempt":1,"http_status":200})
                .as_object()
                .unwrap()
                .clone()
        );
        let dir = directory("redaction");
        let mut store = Store::load(&dir);
        for invalid in [
            "",
            "token=secret",
            "192.168.1.20",
            "192.168.1.20:8200/desc",
            "歌名",
            &"x".repeat(65),
        ] {
            store.record(record(invalid, 1), true);
        }
        let mut url_stage = record("cast_receiver_stalled", 2);
        url_stage.stage = Some("http://receiver/".into());
        store.record(url_stage, true);
        assert!(!dir.join(FILE).exists());
        store.record(record("cast_receiver_stalled", 3), true);
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        for private in ["192.168", "http", "token", "歌名"] {
            assert!(!text.contains(private), "{private}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_malformed_or_oversized_file_is_preserved_and_reported() {
        for (name, bytes) in [
            ("malformed", b"{not json".to_vec()),
            ("unknown", br#"{"schema_version":1,"entries":[],"extra":1}"#.to_vec()),
            ("private", br#"{"schema_version":1,"entries":[{"event":"ended","at_unix_ms":1,"reason":"http://x/"}]}"#.to_vec()),
            ("large", vec![b' '; LIMIT as usize + 1]),
        ] {
            let dir = directory(name);
            fs::write(dir.join(FILE), &bytes).unwrap();
            let mut store = Store::load(&dir);
            assert_eq!(store.snapshot(), json!({"available":false,"entries":[]}), "{name}");
            store.record(record("cast_receiver_stalled", 1), true);
            assert_eq!(fs::read(dir.join(FILE)).unwrap(), bytes, "{name}");
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
