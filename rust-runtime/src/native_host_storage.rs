// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Opt-in storage for an in-process Host. It is not the desktop JSON adapter.
//! AppState supplies restart-safe snapshots and publishes mutations only after
//! the new checkpoint has atomically replaced the old one.
use crate::app_state::AppStateSeed;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

mod integrity;
#[cfg(test)]
mod local_records;
mod originals;
mod retention;
pub(crate) mod stats_parts;
#[cfg(test)]
thread_local! {
    static BACKUP_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn regular_sidecar(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(io::Error::other("Storage must be a regular file")),
    }
}

pub(crate) fn publish_sidecar(directory: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let pending = path.with_extension("pending");
    regular_sidecar(path)?;
    regular_sidecar(&pending)?;
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options
            .write(true)
            .create(true)
            .truncate(true)
            .open(&pending)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&pending, path)?;
        // Rename commits the transaction even when directory sync fails.
        if crate::native_host_storage::sync_directory(directory).is_err() {
            eprintln!("[native-storage] committed; directory sync failed");
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}

const CHECKPOINT_VERSION: u32 = 3;
// Hosts without account records keep the ordinary v3 checkpoint.
const ACCOUNT_CHECKPOINT_VERSION: u32 = 4;
const STATS_VERSION: u32 = 5;
// v6/v7/v8 have exactly the account format of v3/v4/v5 respectively.
// Their only additional records are the current song and the waiting queue.
const LOCAL_OFFSET: u32 = 3;
const FIRST_LOCAL_VERSION: u32 = CHECKPOINT_VERSION + LOCAL_OFFSET;
const LATEST_VERSION: u32 = STATS_VERSION + LOCAL_OFFSET;

fn base_version(version: u32) -> u32 {
    match version {
        FIRST_LOCAL_VERSION..=LATEST_VERSION => version - LOCAL_OFFSET,
        _ => version,
    }
}

fn has_local_records(version: u32) -> bool {
    (FIRST_LOCAL_VERSION..=LATEST_VERSION).contains(&version)
}

// A version conflict must not enter the interrupted statistics upgrade's
// damaged-file recovery path, which is allowed to replace a torn manifest.
fn local_version_error() -> NativeStorageError {
    NativeStorageError::new(
        "native_storage_version",
        "Local records require checkpoint version 6 or later; original files preserved",
    )
}

fn check_local_format(version: u32, state: &AppStateSeed) -> Result<(), NativeStorageError> {
    if !has_local_records(version) && state.contains_local_records() {
        return Err(local_version_error());
    }
    Ok(())
}

// An invalid local ID can fail strict deserialization before the typed check.
// Recognize only source/key fields on records, never arbitrary text (a song
// may be called "local") or user-defined preference maps.
fn local_record_marker(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Array(entries) => entries.iter().any(local_record_marker),
        serde_json::Value::Object(fields) => {
            value["media_source"]["provider"] == "local"
                || value["key"]
                    .as_str()
                    .is_some_and(|key| key.starts_with("local:"))
                || fields.iter().any(|(field, part)| {
                    matches!(
                        field.as_str(),
                        "current_item"
                            | "playlist"
                            | "backup"
                            | "history"
                            | "session_history"
                            | "session_played"
                            | "session_archives"
                            | "previous_session"
                            | "played_session"
                            | "items"
                    ) && local_record_marker(part)
                })
        }
        _ => false,
    }
}

const RECOVERY: &str = "restore_verified_pre_upgrade_copy";
#[cfg(any(test, feature = "native-host"))]
pub(crate) mod tree;
#[cfg(any(test, feature = "native-host"))]
pub(crate) mod upgrade;

/// What a caller wants to do with the format on disk. The file alone decides
/// which one is read and written. Statistics never change the queue format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode<'a> {
    #[default]
    Stored,
    /// Turns an older checkpoint into v5 or v8 before anybody uses it, or opens it
    /// as it is. A Host names its login: only a library that syncs this
    /// account is upgraded.
    #[cfg_attr(not(any(test, feature = "native-host")), allow(dead_code))]
    Upgrade(Option<&'a str>),
    // Leaves the upgrade to the next save, so that a test can stop in between.
    #[cfg(test)]
    IsolatedV5,
}

impl Mode<'_> {
    fn isolated(self) -> bool {
        #[cfg(test)]
        return self == Self::IsolatedV5;
        #[cfg(not(test))]
        false
    }
}

#[cfg_attr(not(feature = "native-host"), allow(dead_code))]
mod upgrade_files;
use originals::{MANIFEST_PENDING, RECORD_PENDING};
#[cfg(any(test, feature = "native-host"))]
use upgrade_files::COPIES;
use upgrade_files::{CHECKPOINT_FILE, has_upgrade_files};
#[cfg(test)]
const V1_BACKUP_FILE: &str = "host-state.v1.backup.json";
const MAX_CHECKPOINT_BYTES: u64 = 32 * 1024 * 1024;
const RECORD_CHUNK_BYTES: usize = 1024 * 1024;

/// A read-only diagnostic task. Its path never enters serialized state.
#[cfg(feature = "native-host")]
pub(crate) struct LocalBackupCheck(PathBuf);

#[derive(Debug)]
pub(crate) struct NativeStorageError {
    pub(crate) kind: &'static str,
    pub(crate) message: String,
    pub(crate) details: serde_json::Value,
    space_failure: bool,
}

/// Outcome of the local-format switch, independent of the underlying I/O
/// error. Only UnchangedRetryable allows another attempt on this writer.
#[cfg(any(test, feature = "native-host"))]
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))] // Used by the source registration caller.
pub(crate) enum LocalVideoEnableError {
    UnchangedRetryable(NativeStorageError),
    UnchangedBlocked(NativeStorageError),
    CommittedUnverified {
        version: u32,
        source: NativeStorageError,
    },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(any(test, feature = "native-host")), allow(dead_code))]
enum WriteBlock {
    DamagedSource,
    CommittedUnverified(u32),
}

impl NativeStorageError {
    fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            details: serde_json::json!({}),
            space_failure: false,
        }
    }

    /// True only for a failed space budget or a confirmed full disk/quota.
    /// Independent of the public failure kind, wording and JSON details.
    #[cfg(any(test, feature = "native-host"))]
    pub(crate) fn is_space_failure(&self) -> bool {
        self.space_failure
    }

    #[cfg(any(test, feature = "native-host"))]
    fn space_query(operation: &str, error: io::Error) -> Self {
        let mut failure = Self::io(operation, error);
        // A failed query establishes no limit on the available capacity.
        failure.space_failure = false;
        failure
    }

    fn checkpoint_write(error: serde_json::Error, remaining: u64) -> Self {
        if remaining == 0 {
            return Self::new(
                "native_storage_full",
                "Checkpoint exceeds the 32 MiB storage limit",
            );
        }
        let mut failure = Self::new(
            "native_storage_write",
            format!("Write checkpoint failed ({:?})", error.classify()),
        );
        if error.is_io() {
            failure.space_failure = out_of_space(&error.into());
        }
        failure
    }

    pub(crate) fn io(operation: &str, error: io::Error) -> Self {
        // Return actionable error classes, not platform paths or saved contents.
        let mut failure = Self::new(
            "native_storage_io",
            format!("{operation}: {:?}", error.kind()),
        );
        failure.space_failure = out_of_space(&error);
        failure.details["io_kind"] = serde_json::json!(format!("{:?}", error.kind()));
        failure.details["os_error"] = serde_json::json!(error.raw_os_error());
        failure
    }
}

fn out_of_space(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            ERROR_DISK_FULL, ERROR_DISK_QUOTA_EXCEEDED, ERROR_HANDLE_DISK_FULL,
        };
        if matches!(
            error.raw_os_error().map(|code| code as u32),
            Some(ERROR_HANDLE_DISK_FULL | ERROR_DISK_FULL | ERROR_DISK_QUOTA_EXCEEDED)
        ) {
            return true;
        }
    }
    matches!(
        error.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

/// Describe malformed persisted JSON without echoing saved values or secrets.
pub(crate) fn json_error_detail(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let missing = text
        .strip_prefix("missing field `")
        .and_then(|rest| rest.split_once('`'))
        .map(|(field, _)| field)
        .filter(|field| {
            field
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        });
    let reason = match error.classify() {
        serde_json::error::Category::Eof => "JSON is truncated or incomplete".into(),
        serde_json::error::Category::Syntax => "Invalid JSON syntax".into(),
        serde_json::error::Category::Io => "Cannot read JSON".into(),
        serde_json::error::Category::Data => match missing {
            Some(field) => format!("Missing required field `{field}`"),
            None if text.starts_with("unknown field ") => "Unrecognized JSON field".into(),
            None => "Invalid JSON field type or record shape".into(),
        },
    };
    if error.line() == 0 {
        reason
    } else {
        format!(
            "{reason} (line {}, column {})",
            error.line(),
            error.column()
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    schema_version: u32,
    state: AppStateSeed,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_records"
    )]
    records: BTreeMap<String, Vec<String>>,
}

// BTreeMap's ordinary deserializer silently replaces a duplicate record.
fn unique_records<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Vec<String>>, D::Error> {
    struct Records;
    impl<'de> serde::de::Visitor<'de> for Records {
        type Value = BTreeMap<String, Vec<String>>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a checkpoint record map")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut entries: A,
        ) -> Result<Self::Value, A::Error> {
            let mut records = BTreeMap::new();
            while let Some((name, files)) = entries.next_entry()? {
                if records.insert(name, files).is_some() {
                    return Err(serde::de::Error::custom("duplicate checkpoint record"));
                }
            }
            Ok(records)
        }
    }
    deserializer.deserialize_map(Records)
}

impl Checkpoint {
    // The same whitelist applies to a live manifest and a rollback manifest
    // whose references the collector must protect.
    fn valid_manifest(&self, bytes: &[u8]) -> bool {
        const FIELDS: [&str; 9] = [
            "history",
            "session_history",
            "session_played",
            "session_archives",
            "previous_session",
            "backup",
            "gatcha_pool_preferences",
            "user_sync",
            "stats_v2",
        ];
        let count = match base_version(self.schema_version) {
            1 => 0,
            2 => 6,
            3 => 7,
            4 => 8,
            5 => 9,
            _ => return false,
        };
        let local = has_local_records(self.schema_version);
        let queue = if local {
            &["current_item", "playlist"][..]
        } else {
            &[]
        };
        self.records.len() == count + queue.len()
            && FIELDS[..count].iter().chain(queue).all(|name| {
                self.records.get(*name).is_some_and(|files| {
                    !files.is_empty() && files.iter().all(|s| retention::piece(s))
                })
            })
            && self.state.user_sync.is_empty()
            && (!local || self.empty_inline_records(bytes))
    }

    // AppStateSeed defaults both fields when absent in legacy files. The new
    // formats require explicit null and [] so old readers reach the version check.
    fn empty_inline_records(&self, bytes: &[u8]) -> bool {
        #[derive(Deserialize)]
        struct Manifest {
            #[serde(rename = "state")]
            _state: Slots,
        }
        #[derive(Deserialize)]
        struct Slots {
            #[serde(rename = "current_item")]
            _current: (),
            #[serde(rename = "playlist")]
            _waiting: [(); 0],
        }
        let s = &self.state;
        s.history.is_empty()
            && s.session_history.is_empty()
            && s.session_played.is_empty()
            && s.session_archives.is_empty()
            && s.previous_session.is_none()
            && s.backup.is_none()
            && s.gatcha_pool_preferences.is_empty()
            && serde_json::from_slice::<Manifest>(bytes).is_ok()
    }
}

#[derive(Debug)]
pub(crate) struct NativeHostStorage {
    directory: PathBuf,
    // Keep the stable lock file open for the lifetime of this state authority.
    // Never unlink it: replacing a lock inode could admit a second writer.
    lock: File,
    // Present only after this directory has used the explicit import tool.
    // A shared lifetime lock excludes a concurrent offline directory switch.
    _import_lock: Option<File>,
    retention: retention::Retention,
    integrity: integrity::Integrity,
    last_state: Option<AppStateSeed>,
    // Set from the committed manifest only, never from an authority sidecar.
    stored_version: Option<u32>,
    // An unreadable source or unconfirmed local upgrade must be reopened
    // before changes (including integrity repairs) may touch this library.
    write_blocked: Option<WriteBlock>,
    // Fixed scratch names that hold, or may hold, a registered original.
    held_pending: Vec<&'static str>,
    pub(crate) parts: stats_parts::Index,
    // This checkpoint uses scoped statistics, or its next save enables them.
    stats_format: bool,
    // Why this start kept the older format, for the user and the diagnostics.
    #[cfg(any(test, feature = "native-host"))]
    upgrade_failure: Option<upgrade::Reason>,
    #[cfg(test)]
    pub(crate) fault: Option<upgrade::Fault>,
    #[cfg(test)]
    pub(crate) verify_us: std::cell::Cell<u128>,
    #[cfg(test)]
    pub(crate) bytes_written: std::cell::Cell<u64>,
}

pub(crate) fn import_guard_path(directory: &Path, suffix: &str) -> Result<PathBuf, String> {
    let parent = directory
        .parent()
        .ok_or("Import destination has no parent")?;
    let name = directory
        .file_name()
        .ok_or("Import destination needs a directory name")?;
    let mut leaf = std::ffi::OsString::from(".");
    leaf.push(name);
    leaf.push(format!(".bilikara-import.{suffix}"));
    Ok(parent.join(leaf))
}

fn import_lock(directory: &Path) -> Result<Option<File>, NativeStorageError> {
    let invalid = |message| NativeStorageError::new("desktop_import_pending", message);
    let pending =
        import_guard_path(directory, "json").map_err(|_| invalid("Invalid import guard path"))?;
    if fs::symlink_metadata(&pending).is_ok() {
        return Err(invalid(
            "Unfinished data import; run the desktop import tool to recover",
        ));
    }
    let path =
        import_guard_path(directory, "lock").map_err(|_| invalid("Invalid import lock path"))?;
    check_regular_or_missing(&path)?;
    match private_options().read(true).open(path) {
        Ok(file) => {
            fs2::FileExt::try_lock_shared(&file)
                .map_err(|_| invalid("The desktop import tool owns this data directory"))?;
            Ok(Some(file))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(NativeStorageError::io("Open import lock", e)),
    }
}

#[cfg(any(test, feature = "native-host"))]
fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let file = private_options().read(true).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

fn private_options() -> OpenOptions {
    let options = OpenOptions::new();
    #[cfg(unix)]
    let options = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = options;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        options
    };
    options
}

fn check_regular_or_missing(path: &Path) -> Result<(), NativeStorageError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(NativeStorageError::io("Inspect storage file", error)),
        _ => Err(NativeStorageError::new(
            "native_storage_invalid",
            "Storage files must be regular files, not links or directories",
        )),
    }
}

impl NativeHostStorage {
    #[cfg(any(test, feature = "native-host"))]
    pub(crate) fn open(
        directory: &Path,
    ) -> Result<(Self, Option<AppStateSeed>), NativeStorageError> {
        Self::open_mode(directory, Mode::Stored)
    }
    pub(crate) fn open_mode(
        directory: &Path,
        mode: Mode,
    ) -> Result<(Self, Option<AppStateSeed>), NativeStorageError> {
        // No test may upgrade a library that it did not make.
        #[cfg(test)]
        if mode != Mode::Stored {
            upgrade::require_fixture(directory)?;
        }
        Self::open_inner(directory, false, mode).map_err(|mut error| {
            if error.details.get("startup_stage").is_none() {
                error.details["startup_stage"] = serde_json::json!("storage_open");
            }
            error
        })
    }

    /// Only the offline installer, already holding the parent exclusive import
    /// lock, may validate a checkpoint while its recovery guard is present.
    #[cfg(feature = "native-host")]
    pub(crate) fn open_for_import(
        directory: &Path,
    ) -> Result<(Self, Option<AppStateSeed>), NativeStorageError> {
        Self::open_inner(directory, true, Mode::Stored)
    }

    fn open_inner(
        directory: &Path,
        offline_import: bool,
        mode: Mode,
    ) -> Result<(Self, Option<AppStateSeed>), NativeStorageError> {
        if !directory.is_absolute() {
            return Err(NativeStorageError::new(
                "native_storage_path",
                "Native storage requires an absolute app-private directory",
            ));
        }
        let import_lock = if offline_import {
            None
        } else {
            import_lock(directory)?
        };
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(directory)
            .map_err(|error| NativeStorageError::io("Create storage directory", error))?;
        let directory = directory
            .canonicalize()
            .map_err(|error| NativeStorageError::io("Resolve storage directory", error))?;
        check_regular_or_missing(&directory.join("host-state.lock"))?;
        let lock = private_options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("host-state.lock"))
            .map_err(|error| NativeStorageError::io("Open storage lock", error))?;
        fs2::FileExt::try_lock_exclusive(&lock).map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock
                || error.raw_os_error() == fs2::lock_contended_error().raw_os_error()
            {
                let mut failure = NativeStorageError::new(
                    "native_storage_in_use",
                    "Another Host already owns this storage directory",
                );
                failure.details["io_kind"] = serde_json::json!(format!("{:?}", error.kind()));
                failure.details["os_error"] = serde_json::json!(error.raw_os_error());
                failure
            } else {
                NativeStorageError::io("Lock storage directory", error)
            }
        })?;
        if !offline_import
            && fs::symlink_metadata(import_guard_path(&directory, "json").map_err(|_| {
                NativeStorageError::new("native_storage_path", "Invalid import guard path")
            })?)
            .is_ok()
        {
            return Err(NativeStorageError::new(
                "desktop_import_pending",
                "Unfinished data import; run the desktop import tool to recover",
            ));
        }
        let mut storage = Self {
            retention: Default::default(),
            integrity: Default::default(),
            directory,
            lock,
            _import_lock: import_lock,
            last_state: None,
            stored_version: None,
            write_blocked: None,
            held_pending: Vec::new(),
            parts: Default::default(),
            stats_format: mode.isolated(),
            #[cfg(any(test, feature = "native-host"))]
            upgrade_failure: None,
            #[cfg(test)]
            fault: upgrade::injected_fault(),
            #[cfg(test)]
            verify_us: Default::default(),
            #[cfg(test)]
            bytes_written: Default::default(),
        };
        if !offline_import {
            storage.hold_occupied_pending();
        }
        if mode.isolated() {
            storage.clear_pending();
        }
        let mut layouts = stats_parts::Layouts::default();
        let loaded = storage.load_with_layouts(&mut layouts).map(|saved| {
            saved.map(|checkpoint| {
                storage.stored_version = Some(checkpoint.schema_version);
                checkpoint.state
            })
        });
        #[cfg(any(test, feature = "native-host"))]
        let loaded = if offline_import {
            loaded
        } else {
            // A partial copy or even its marker can be the only evidence
            // of a lost checkpoint. Never clean up before reading the live
            // library, or during offline import verification.
            if matches!(loaded, Ok(Some(_))) {
                storage.clear_staging();
                storage.clear_local_staging();
            }
            storage.upgrade_at_start(loaded, mode, &mut layouts)
        };
        let state = loaded.map_err(|mut error| {
            error.details["startup_stage"] = serde_json::json!("checkpoint_restore");
            if mode.isolated() {
                error.details["recovery"] = serde_json::json!(RECOVERY);
            }
            error
        })?;
        if !offline_import
            && (storage.stored_version.is_some_and(has_local_records)
                || state.as_ref().is_some_and(|s| s.stats_v2.is_some()))
        {
            storage.clear_pending();
        }
        if let Some(saved) = state.as_ref().filter(|s| s.stats_v2.is_some()) {
            storage.stats_format = true;
            let raw = Self::read_backup(&storage.directory.join(CHECKPOINT_FILE))
                .map_err(|e| NativeStorageError::io("Read verified manifest", e))?;
            let c: Checkpoint = serde_json::from_slice(&raw).map_err(|_| {
                NativeStorageError::new("native_storage_invalid", "Invalid verified manifest")
            })?;
            storage.install_generation(storage.prepare_generation(&c)?);
            storage.last_state = Some(saved.clone());
        }
        #[cfg(any(test, feature = "native-host"))]
        if !offline_import {
            if storage.last_state.is_some() {
                storage.retire_older_copies();
            }
            storage.expire_copies(unix_seconds());
        }
        storage.parts.layouts = layouts;
        storage.retention.scan(&storage.directory);
        Ok((storage, state))
    }

    #[cfg(feature = "native-host")]
    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    pub(crate) fn is_directory(&self, directory: &Path) -> bool {
        directory
            .canonicalize()
            .is_ok_and(|path| path == self.directory)
    }

    #[cfg(test)]
    pub(crate) fn load(&self) -> Result<Option<AppStateSeed>, NativeStorageError> {
        Ok(self
            .load_with_layouts(&mut Default::default())?
            .map(|c| c.state))
    }

    fn load_with_layouts(
        &self,
        layouts: &mut stats_parts::Layouts,
    ) -> Result<Option<Checkpoint>, NativeStorageError> {
        let Some((checkpoint, bytes)) = Self::read_with_layouts(&self.directory, layouts)? else {
            return Ok(None);
        };
        #[cfg(test)]
        if self.stats_format && base_version(checkpoint.schema_version) < STATS_VERSION {
            self.backup_before_upgrade(&checkpoint, &bytes)?;
        }
        if !self.stats_format && checkpoint.schema_version < CHECKPOINT_VERSION {
            self.preserve_checkpoint(checkpoint.schema_version, &bytes)?;
        }
        Ok(Some(checkpoint))
    }

    /// Same checkpoint/chunk validation as startup, without creating directories,
    /// lock files or old-schema backups. Inspection never opens an AppState.
    #[cfg(feature = "native-host")]
    pub(crate) fn inspect(directory: &Path) -> Result<Option<AppStateSeed>, NativeStorageError> {
        Self::read_checkpoint(directory).map(|saved| saved.map(|(checkpoint, _)| checkpoint.state))
    }

    fn read_checkpoint(
        directory: &Path,
    ) -> Result<Option<(Checkpoint, Vec<u8>)>, NativeStorageError> {
        Self::read_with_layouts(directory, &mut Default::default())
    }

    fn read_with_layouts(
        directory: &Path,
        layouts: &mut stats_parts::Layouts,
    ) -> Result<Option<(Checkpoint, Vec<u8>)>, NativeStorageError> {
        let saved = Self::read_manifest(directory, &directory.join(CHECKPOINT_FILE), layouts)?;
        // Both kinds of upgrade require an existing checkpoint. Losing the
        // live manifest must never turn such a directory into a fresh library.
        if saved.is_none()
            && has_upgrade_files(directory)
                .map_err(|e| NativeStorageError::io("Inspect upgrade directory", e))?
        {
            let mut error = NativeStorageError::new(
                "native_storage_invalid",
                "Missing checkpoint beside upgrade backups; remaining files preserved",
            );
            error.details["recovery"] = serde_json::json!(RECOVERY);
            return Err(error);
        }
        Ok(saved)
    }

    fn read_manifest(
        directory: &Path,
        path: &Path,
        layouts: &mut stats_parts::Layouts,
    ) -> Result<Option<(Checkpoint, Vec<u8>)>, NativeStorageError> {
        check_regular_or_missing(path)?;
        let file = match private_options().read(true).open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(NativeStorageError::io("Open checkpoint", error)),
        };
        let metadata = file
            .metadata()
            .map_err(|error| NativeStorageError::io("Inspect checkpoint", error))?;
        if !metadata.is_file() || metadata.len() > MAX_CHECKPOINT_BYTES {
            return Err(NativeStorageError::new(
                "native_storage_invalid",
                "Checkpoint must be a regular file no larger than 32 MiB",
            ));
        }
        let mut bytes = Vec::new();
        file.take(MAX_CHECKPOINT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| NativeStorageError::io("Read checkpoint", error))?;
        if bytes.len() as u64 > MAX_CHECKPOINT_BYTES {
            return Err(NativeStorageError::new(
                "native_storage_invalid",
                "Checkpoint exceeds 32 MiB",
            ));
        }
        let mut checkpoint: Checkpoint = serde_json::from_slice(&bytes).map_err(|error| {
            if let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&bytes)
                && matches!(raw["schema_version"].as_u64(), Some(1..=5))
                && local_record_marker(&raw["state"])
            {
                return local_version_error();
            }
            NativeStorageError::new(
                "native_storage_invalid",
                format!("Checkpoint is incomplete or incompatible: host-state.json: {}; the original file has been preserved", json_error_detail(&error)),
            )
        })?;
        let version = checkpoint.schema_version;
        if !(1..=LATEST_VERSION).contains(&version) {
            return Err(NativeStorageError::new(
                "native_storage_version",
                format!(
                    "Unsupported host-state.json checkpoint version {version}; supported versions: 1 through {LATEST_VERSION}; the original file has been preserved"
                ),
            ));
        }
        check_local_format(version, &checkpoint.state)?;
        if !checkpoint.valid_manifest(&bytes) {
            return Err(NativeStorageError::new(
                "native_storage_invalid",
                "host-state.json: record manifest is incomplete; original files preserved",
            ));
        }
        // Check inline fields before pieces can replace them, then the full
        // library. Live reads, copy verification and offline import share this.
        let restored = Self::restore_records(directory, &mut checkpoint, layouts)
            .and_then(|()| check_local_format(version, &checkpoint.state));
        if has_local_records(version) || version == STATS_VERSION {
            // Startup, inspection and import all refuse the same damage here.
            restored
                .and_then(|()| {
                    crate::app_state::validate_upgrade(&checkpoint.state).map_err(|_| {
                        NativeStorageError::new(
                            "native_storage_invalid",
                            "Invalid checkpoint; restore the verified pre-upgrade backup",
                        )
                    })
                })
                .map_err(|mut error| {
                    error.details["recovery"] = serde_json::json!(RECOVERY);
                    error
                })?;
        } else {
            restored?;
        }
        Ok(Some((checkpoint, bytes)))
    }

    /// Only published names are authoritative. A busy temporary file can be
    /// cleaned at the next open. Actual saves still require writable files.
    fn clear_pending(&self) {
        let clean = |directory: &Path, name| {
            let pending = directory.join(name);
            if !self.held_pending.contains(&name)
                && fs::symlink_metadata(&pending).is_ok_and(|m| m.is_file())
                && fs::remove_file(pending).is_err()
            {
                eprintln!("[native-storage] pending cleanup deferred");
            }
        };
        clean(&self.directory, MANIFEST_PENDING);
        let records = self.directory.join("host-records");
        if fs::symlink_metadata(&records).is_ok_and(|m| m.is_dir()) {
            clean(&records, RECORD_PENDING);
        }
    }

    fn read_backup(path: &Path) -> io::Result<Vec<u8>> {
        #[cfg(test)]
        BACKUP_READS.with(|n| n.set(n.get() + 1));
        read_limited(path, MAX_CHECKPOINT_BYTES)
    }

    fn preserve_checkpoint(&self, version: u32, bytes: &[u8]) -> Result<(), NativeStorageError> {
        let root = &self.directory;
        let digest = format!("{:x}", Sha256::digest(bytes));
        // Never overwrite or adopt an unreadable file, including an earlier
        // backup whose name promises our digest but whose bytes differ.
        for slot in 0..=u32::MAX {
            let id = match slot {
                0 => String::new(),
                1 => digest.clone(),
                _ => format!("{digest}-{}", slot - 1),
            };
            let name = if slot == 0 {
                format!("host-state.v{version}.backup.json")
            } else {
                format!("host-state.v{version}.{id}.backup.json")
            };
            let backup = root.join(name);
            match fs::symlink_metadata(&backup) {
                Ok(meta) => {
                    if meta.is_file() && Self::read_backup(&backup).is_ok_and(|b| b == bytes) {
                        return Ok(());
                    }
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(NativeStorageError::io("Inspect rollback backup", e)),
            }
            retention::publish_backup(&backup, bytes)
                .map_err(|e| NativeStorageError::io("Publish legacy backup", e))?;
            #[cfg(test)]
            if self.fault == Some(upgrade::Fault::CorruptBackup) {
                fs::write(&backup, b"damaged after publication").unwrap();
            }
            if Self::read_backup(&backup)
                .map_err(|e| NativeStorageError::io("Verify legacy backup", e))?
                != bytes
            {
                return Err(NativeStorageError::new(
                    "native_storage_invalid",
                    "Rollback backup digest mismatch; originals preserved",
                ));
            }
            if slot != 0 {
                self.remember_backup(version, id);
            }
            return Ok(());
        }
        Err(NativeStorageError::io(
            "No free backup name",
            io::ErrorKind::AlreadyExists.into(),
        ))
    }

    fn record_directory(&self) -> Result<PathBuf, NativeStorageError> {
        let directory = self.directory.join("host-records");
        match fs::symlink_metadata(&directory) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&directory)
                    .map_err(|e| NativeStorageError::io("Create record directory", e))?;
            }
            _ => {
                return Err(NativeStorageError::new(
                    "native_storage_invalid",
                    "Record storage must be a directory",
                ));
            }
        }
        Ok(directory)
    }

    /// Also used when switching formats. Only these two fields move on that
    /// write, so even non-canonical older records keep their original pieces.
    fn split_queue(
        &self,
        directory: &Path,
        checkpoint: &mut Checkpoint,
    ) -> Result<(), NativeStorageError> {
        macro_rules! record {
            ($field:ident) => {{
                let value = std::mem::take(&mut checkpoint.state.$field);
                let bytes = serde_json::to_vec(&value).map_err(|_| {
                    NativeStorageError::new("native_storage_write", "Cannot serialize queue")
                })?;
                checkpoint.records.insert(
                    stringify!($field).into(),
                    self.write_pieces(directory, &bytes)?,
                );
            }};
        }
        record!(current_item);
        record!(playlist);
        Ok(())
    }

    fn split_records(
        &self,
        checkpoint: &mut Checkpoint,
    ) -> Result<stats_parts::Index, NativeStorageError> {
        let directory = self.record_directory()?;
        // Immutable, content-addressed pieces are written before the manifest.
        // The manifest rename remains the single commit point for every field.
        // Serialize each typed field directly; do not allocate a second JSON
        // tree containing the entire history on every durable mutation.
        macro_rules! record {
            ($field:ident) => {{
                let value = std::mem::take(&mut checkpoint.state.$field);
                (
                    stringify!($field),
                    serde_json::to_vec(&value).map_err(|_| {
                        NativeStorageError::new("native_storage_write", "Cannot serialize records")
                    })?,
                )
            }};
        }
        let records = [
            record!(history),
            record!(session_history),
            record!(session_played),
            record!(session_archives),
            record!(previous_session),
            record!(backup),
            record!(gatcha_pool_preferences),
        ];

        for (field, bytes) in records {
            checkpoint
                .records
                .insert(field.into(), self.write_pieces(&directory, &bytes)?);
        }
        let mut index = stats_parts::Index::default();
        let mut reused = Vec::new();
        if has_local_records(checkpoint.schema_version) {
            self.split_queue(&directory, checkpoint)?;
        }
        if base_version(checkpoint.schema_version) >= ACCOUNT_CHECKPOINT_VERSION {
            let sync = std::mem::take(&mut checkpoint.state.user_sync);
            let files = if self.stats_format {
                self.write_legacy(&directory, sync, &mut index, &mut reused)?
            } else {
                let bytes = serde_json::to_vec(&sync).map_err(|_| {
                    NativeStorageError::new(
                        "native_storage_write",
                        "Cannot serialize account records",
                    )
                })?;
                self.write_pieces(&directory, &bytes)?
            };
            checkpoint.records.insert("user_sync".into(), files);
        }
        if let Some(store) = checkpoint.state.stats_v2.take() {
            let files = self.write_stats(&directory, store, &mut index, &mut reused)?;
            checkpoint.records.insert("stats_v2".into(), files);
            if !reused.iter().all(|name| self.known(name)) {
                return Err(NativeStorageError::new(
                    "native_storage_invalid",
                    "Reused piece not in published manifest",
                ));
            }
        }
        sync_directory(&directory)?;
        Ok(index)
    }

    fn write_pieces(
        &self,
        directory: &Path,
        bytes: &[u8],
    ) -> Result<Vec<String>, NativeStorageError> {
        let mut files = Vec::new();
        for chunk in bytes.chunks(RECORD_CHUNK_BYTES) {
            let name = format!("{:x}.part", Sha256::digest(chunk));
            let path = directory.join(&name);
            check_regular_or_missing(&path)?;
            // A damaged existing piece must never be carried into the next
            // committed manifest just because its filename matches.
            let mut repair = false;
            let needs_write = match private_options().read(true).open(&path) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    file.take(chunk.len() as u64 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| NativeStorageError::io("Verify record", e))?;
                    if bytes != chunk && self.stats_format {
                        repair = true;
                        self.preserve_damage(directory, &name);
                        #[cfg(test)]
                        self.crash_point("evidence")?;
                    }
                    bytes != chunk
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => true,
                Err(error) => return Err(NativeStorageError::io("Verify record", error)),
            };
            if needs_write {
                let pending = self.pending_file(directory, RECORD_PENDING)?;
                check_regular_or_missing(&pending)?;
                let mut options = private_options();
                if self.stats_format {
                    options.read(true);
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::OpenOptionsExt;
                        options
                            .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
                    }
                }
                let mut output = options
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(&pending)
                    .map_err(|e| NativeStorageError::io("Create record", e))?;
                #[cfg(test)]
                if self.fault == Some(upgrade::Fault::PartialRecord) {
                    output
                        .write_all(&chunk[..chunk.len() / 2])
                        .map_err(|e| NativeStorageError::io("Partial record", e))?;
                    return Err(NativeStorageError::io(
                        "Write record",
                        io::ErrorKind::StorageFull.into(),
                    ));
                }
                output
                    .write_all(chunk)
                    .map_err(|e| NativeStorageError::io("Write record", e))?;
                #[cfg(test)]
                self.crash_point("written")?;
                if self.stats_format {
                    output
                        .set_modified(std::time::SystemTime::now())
                        .map_err(|e| NativeStorageError::io("Set pending modification time", e))?;
                }
                #[cfg(all(test, feature = "native-host"))]
                slow_disk::sync();
                output
                    .sync_all()
                    .map_err(|e| NativeStorageError::io("Write record", e))?;
                #[cfg(test)]
                self.crash_point("synced")?;
                if self.stats_format {
                    self.verify_pending(output, &pending, chunk, &name)?;
                    #[cfg(test)]
                    self.crash_point("verified")?;
                } else {
                    drop(output);
                }
                #[cfg(test)]
                self.bytes_written
                    .set(self.bytes_written.get() + chunk.len() as u64);
                if self.stats_format {
                    integrity::replace(&pending, &path)
                        .map_err(|e| NativeStorageError::io("Replace record", e))?;
                    #[cfg(test)]
                    self.crash_point("replaced")?;
                    if repair || self.known(&name) {
                        Self::read_piece(directory, &name)?;
                    }
                    #[cfg(test)]
                    if let Some(upgrade::Fault::ChangedAfterRename { same_size }) = self.fault {
                        let mut data = chunk.to_vec();
                        data[0] ^= 1;
                        if !same_size {
                            data.push(0);
                        }
                        fs::write(&path, data).unwrap();
                        File::options()
                            .write(true)
                            .open(&path)
                            .unwrap()
                            .set_modified(
                                std::time::UNIX_EPOCH
                                    + std::time::Duration::from_secs(1_600_000_000),
                            )
                            .unwrap();
                    }
                    if self.known(&name) {
                        self.integrity
                            .repaired
                            .set(self.integrity.repaired.get().saturating_add(1));
                        eprintln!("[native-storage] repaired damaged record");
                    }
                } else {
                    fs::rename(&pending, &path)
                        .map_err(|e| NativeStorageError::io("Publish record", e))?;
                    #[cfg(test)]
                    self.crash_point("replaced")?;
                }
            }
            files.push(name);
        }

        Ok(files)
    }

    fn read_piece(directory: &Path, name: &str) -> Result<Vec<u8>, NativeStorageError> {
        let invalid = || {
            NativeStorageError::new(
                "native_storage_invalid",
                "Saved records are incomplete or corrupt; original files preserved",
            )
        };
        if !retention::piece(name) {
            return Err(invalid());
        }
        let path = directory.join(name);
        check_regular_or_missing(&path)?;
        let mut chunk = Vec::new();
        private_options()
            .read(true)
            .open(path)
            .map_err(|e| NativeStorageError::io("Open record", e))?
            .take(RECORD_CHUNK_BYTES as u64 + 1)
            .read_to_end(&mut chunk)
            .map_err(|e| NativeStorageError::io("Read record", e))?;
        if chunk.is_empty()
            || chunk.len() > RECORD_CHUNK_BYTES
            || format!("{:x}.part", Sha256::digest(&chunk)) != name
        {
            return Err(invalid());
        }
        #[cfg(test)]
        if directory
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("pre-stats-"))
        {
            tree::CONTENT_BYTES.with(|n| n.set(n.get() + chunk.len() as u64));
        }

        Ok(chunk)
    }
    fn restore_records(
        root: &Path,
        checkpoint: &mut Checkpoint,
        layouts: &mut stats_parts::Layouts,
    ) -> Result<(), NativeStorageError> {
        if checkpoint.records.is_empty() {
            return Ok(());
        }
        let directory = root.join("host-records");
        match fs::symlink_metadata(&directory) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => (),
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(NativeStorageError::io("Inspect record directory", e));
            }
            _ => {
                return Err(NativeStorageError::new(
                    "native_storage_invalid",
                    "host-records: missing or invalid record directory; original files preserved",
                ));
            }
        }
        let invalid = || {
            NativeStorageError::new(
                "native_storage_invalid",
                "Saved records are incomplete or corrupt; original files preserved",
            )
        };
        let mut value = serde_json::to_value(&checkpoint.state).map_err(|_| invalid())?;
        let mut stats = None;
        let mut legacy = None;
        // valid_manifest checked the exact field set before any file I/O.
        for (field, files) in &checkpoint.records {
            let mut bytes = Vec::new();
            for name in files {
                let chunk = Self::read_piece(&directory, name)?;
                bytes.extend(chunk);
            }
            if field == "user_sync" && base_version(checkpoint.schema_version) == STATS_VERSION {
                legacy = Some(stats_parts::decode_legacy(&bytes).ok_or_else(invalid)?);
            } else if field == "stats_v2" {
                let store = stats_parts::decode_stats(&bytes, layouts).ok_or_else(invalid)?;
                if !has_local_records(checkpoint.schema_version) && store.contains_local_records() {
                    return Err(local_version_error());
                }
                if !store.valid() {
                    return Err(invalid());
                }
                stats = Some(store);
            } else {
                value[field] = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
                if !has_local_records(checkpoint.schema_version)
                    && !matches!(field.as_str(), "gatcha_pool_preferences" | "user_sync")
                    && local_record_marker(&value[field])
                {
                    return Err(local_version_error());
                }
            }
        }
        checkpoint.state = serde_json::from_value(value).map_err(|_| invalid())?;
        if let Some(sync) = legacy {
            checkpoint.state.user_sync = sync;
        }
        checkpoint.state.stats_v2 = stats;
        Ok(())
    }

    pub(crate) fn save(&mut self, state: AppStateSeed) -> Result<(), NativeStorageError> {
        if let Some(checkpoint) = self.write(state)? {
            self.retention.collect(&self.directory, &checkpoint);
        }
        Ok(())
    }

    fn ensure_writable(&self) -> Result<(), NativeStorageError> {
        if self.write_blocked.is_some() {
            return Err(NativeStorageError::new(
                "native_storage_invalid",
                "Checkpoint verification failed; reopen storage before saving",
            ));
        }
        Ok(())
    }

    #[cfg(feature = "native-host")]
    pub(crate) fn local_checkpoint_ready(&self) -> Result<bool, NativeStorageError> {
        self.ensure_writable()?;
        Ok(self.stored_version.is_some_and(has_local_records))
    }

    fn version_for(&self, base: u32) -> u32 {
        if self.stored_version.is_some_and(has_local_records) {
            base + LOCAL_OFFSET
        } else {
            base
        }
    }

    /// Publishes a checkpoint and leaves the records of the one before.
    fn write(&mut self, mut state: AppStateSeed) -> Result<Option<Checkpoint>, NativeStorageError> {
        self.ensure_writable()?;
        if self.stats_format {
            #[cfg(test)]
            let start = std::time::Instant::now();
            self.check_integrity(false)?;
            #[cfg(test)]
            self.verify_us.set(start.elapsed().as_micros());
        }
        // Keep legacy preferences on import or failed migration. AppState
        // omits them once the separate file has been published.
        // Progress, revision and playback-lifetime churn are not durable changes.
        // Ignore the projection timestamp when the restart-safe state is equal.
        if let Some(previous) = &self.last_state {
            let now = state.updated_at;
            state.updated_at = previous.updated_at;
            if &state == previous {
                return Ok(None);
            }
            state.updated_at = now;
        }
        if self.stats_format != state.stats_v2.is_some() {
            return Err(NativeStorageError::new(
                "native_storage_version",
                "Private record and checkpoint mode disagree",
            ));
        }
        let version = self.version_for(if self.stats_format {
            STATS_VERSION
        } else if state.user_sync.is_empty() {
            CHECKPOINT_VERSION
        } else {
            ACCOUNT_CHECKPOINT_VERSION
        });
        check_local_format(version, &state)?;
        if version == self.version_for(ACCOUNT_CHECKPOINT_VERSION)
            && self.stored_version == Some(self.version_for(CHECKPOINT_VERSION))
            && (has_local_records(version) || self.last_state.is_some())
            && let Some((previous, bytes)) = Self::read_checkpoint(&self.directory)?
            && Some(previous.schema_version) == self.stored_version
        {
            self.preserve_checkpoint(previous.schema_version, &bytes)?;
        }
        let mut checkpoint = Checkpoint {
            schema_version: version,
            state: state.clone(),
            records: BTreeMap::new(),
        };
        if self.stats_format {
            self.begin_pieces();
        }
        let repairs = self.integrity.repaired.get();
        let parts = self.split_records(&mut checkpoint)?;
        if repairs != self.integrity.repaired.get() {
            self.verify_all()?;
        }
        let generation = if self.stats_format {
            Some(self.prepare_generation(&checkpoint)?)
        } else {
            None
        };
        self.publish_checkpoint(&checkpoint, |_| Ok(()))?;
        // A normal save is committed. Do not leave the live authority older
        // than the disk, even if directory sync was unavailable.
        if self.sync_checkpoint().is_err() {
            eprintln!("[native-storage] checkpoint committed; directory sync failed");
        }
        if let Some(g) = generation {
            self.install_generation(g);
        }
        self.stored_version = Some(version);
        self.last_state = Some(state);
        self.parts = parts;
        Ok(Some(checkpoint))
    }

    fn publish_checkpoint(
        &self,
        checkpoint: &Checkpoint,
        before_replace: impl FnOnce(&Path) -> Result<(), NativeStorageError>,
    ) -> Result<(), NativeStorageError> {
        // A fixed scratch name is safe under the lifetime lock. An abandoned
        // file is never read as a checkpoint, and is truncated on the next save.
        let temp = self.pending_file(&self.directory, MANIFEST_PENDING)?;
        check_regular_or_missing(&temp)?;
        let result = (|| {
            let file = private_options()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&temp)
                .map_err(|error| NativeStorageError::io("Create pending checkpoint", error))?;
            let mut writer = BoundedWriter {
                inner: io::BufWriter::new(file),
                remaining: MAX_CHECKPOINT_BYTES,
            };
            serde_json::to_writer(&mut writer, checkpoint)
                .map_err(|e| NativeStorageError::checkpoint_write(e, writer.remaining))?;
            writer
                .flush()
                .map_err(|error| NativeStorageError::io("Flush checkpoint", error))?;
            #[cfg(all(test, feature = "native-host"))]
            slow_disk::sync();
            #[cfg(test)]
            self.crash_point("manifest_written")?;
            writer
                .inner
                .get_ref()
                .sync_all()
                .map_err(|error| NativeStorageError::io("Sync checkpoint", error))?;
            #[cfg(test)]
            self.bytes_written
                .set(self.bytes_written.get() + MAX_CHECKPOINT_BYTES - writer.remaining);
            drop(writer);
            #[cfg(test)]
            self.crash_point("manifest_synced")?;
            before_replace(&temp)?;
            #[cfg(test)]
            if self.fault == Some(upgrade::Fault::ExitBeforeReplace) {
                std::process::exit(91);
            }
            #[cfg(test)]
            if self.fault == Some(upgrade::Fault::Publish) {
                return Err(NativeStorageError::io(
                    "Publish checkpoint",
                    io::ErrorKind::StorageFull.into(),
                ));
            }
            // The only commit point. A failure returned here still leaves
            // the previous manifest authoritative.
            fs::rename(&temp, self.directory.join(CHECKPOINT_FILE))
                .map_err(|error| NativeStorageError::io("Replace checkpoint", error))?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        Ok(())
    }

    fn sync_checkpoint(&self) -> Result<(), NativeStorageError> {
        #[cfg(test)]
        self.crash_point("manifest_replaced")?;
        sync_directory(&self.directory)
    }
}

/// Lets a test make every sync of a save as slow as a busy disk makes it.
#[cfg(all(test, feature = "native-host"))]
pub(crate) mod slow_disk {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SHORTEST: AtomicU64 = AtomicU64::new(0);
    static LONGEST: AtomicU64 = AtomicU64::new(0);
    static SYNCS: AtomicU64 = AtomicU64::new(0);

    /// Until this is dropped every sync takes between the two (milliseconds).
    pub(crate) struct SlowDisk;
    impl SlowDisk {
        pub(crate) fn between(shortest: u64, longest: u64) -> Self {
            SHORTEST.store(shortest, Ordering::SeqCst);
            LONGEST.store(longest.max(shortest), Ordering::SeqCst);
            Self
        }
    }
    impl Drop for SlowDisk {
        fn drop(&mut self) {
            SHORTEST.store(0, Ordering::SeqCst);
            LONGEST.store(0, Ordering::SeqCst);
        }
    }
    pub(super) fn sync() {
        let (from, to) = (
            SHORTEST.load(Ordering::SeqCst),
            LONGEST.load(Ordering::SeqCst),
        );
        if to > 0 {
            // Spread evenly, and the same in every run.
            let step = SYNCS.fetch_add(1, Ordering::SeqCst).wrapping_mul(618_033);
            let ms = from + step % 1_000_000 * (to - from) / 1_000_000;
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }
}

pub(crate) fn sync_directory(directory: &Path) -> Result<(), NativeStorageError> {
    #[cfg(all(test, feature = "native-host"))]
    slow_disk::sync();
    #[cfg(unix)]
    File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|e| NativeStorageError::io("Sync storage directory", e))?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

impl Drop for NativeHostStorage {
    fn drop(&mut self) {
        // Closing the descriptor is not a deterministic release. A flock lives on
        // the open file description, so any child forked while this Host was
        // running keeps that description - and the lock - alive until it execs.
        // Unlock first: that clears the lock on the shared description itself, so
        // the directory is free the moment this authority goes away.
        let _ = fs2::FileExt::unlock(&self.lock);
        if let Some(lock) = &self._import_lock {
            let _ = fs2::FileExt::unlock(lock);
        }
    }
}

struct BoundedWriter<W> {
    inner: W,
    remaining: u64,
}

impl<W: Write> Write for BoundedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            self.remaining = 0;
            return Err(io::Error::other("checkpoint size limit exceeded"));
        }
        let written = self.inner.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_diagnostics_identify_missing_fields_and_locations_without_saved_values() {
        for (bytes, expected) in [
            (
                br#"{"schema_version":1,"state":{}}"#.as_slice(),
                "Missing required field `session_started_at`",
            ),
            (
                br#"{"schema_version":1,"state":{"session_started_at":"private-cookie-value"}}"#,
                "Invalid JSON field type or record shape",
            ),
            (
                br#"{"schema_version":1,"private-cookie-value":true}"#,
                "Unrecognized JSON field",
            ),
            (
                b"{\"schema_version\":1,\n\"state\":{",
                "JSON is truncated or incomplete",
            ),
        ] {
            let error = serde_json::from_slice::<Checkpoint>(bytes).err().unwrap();
            let detail = json_error_detail(&error);
            assert!(
                detail.contains(expected) && detail.contains("line ") && detail.contains("column "),
                "{detail}"
            );
            assert!(!detail.contains("private-cookie-value"));
        }
    }

    #[test]
    fn upgrade_keeps_original_v1_bytes_and_repairs_corrupt_reused_chunks() {
        let directory = std::env::temp_dir().join(format!(
            "bilikara-storage-upgrade-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&directory).unwrap();
        let original = br#"{"schema_version":1,"state":{"session_started_at":1,"session_played_file":"test.json","updated_at":1}}"#;
        fs::write(directory.join(CHECKPOINT_FILE), original).unwrap();
        let (mut storage, seed) = NativeHostStorage::open(&directory).unwrap();
        let mut seed = seed.unwrap();
        assert_eq!(fs::read(directory.join(V1_BACKUP_FILE)).unwrap(), original);
        storage.save(seed.clone()).unwrap();
        let manifest: Checkpoint =
            serde_json::from_slice(&fs::read(directory.join(CHECKPOINT_FILE)).unwrap()).unwrap();
        let piece = directory
            .join("host-records")
            .join(&manifest.records["history"][0]);
        fs::write(&piece, b"damaged").unwrap();
        assert!(storage.load().is_err());
        seed.updated_at += 1.0;
        seed.session_users.push("Alice".into());
        storage.save(seed.clone()).unwrap();
        assert_eq!(storage.load().unwrap().unwrap(), seed);
        assert_eq!(fs::read(directory.join(V1_BACKUP_FILE)).unwrap(), original);
        drop(storage);
        // A deliberate rollback and a second upgrade preserve the first backup.
        let changed = String::from_utf8(original.to_vec())
            .unwrap()
            .replace("\"updated_at\":1", "\"updated_at\":2");
        fs::write(directory.join(CHECKPOINT_FILE), changed).unwrap();
        let (storage, _) = NativeHostStorage::open(&directory).unwrap();
        assert_eq!(fs::read(directory.join(V1_BACKUP_FILE)).unwrap(), original);
        drop(storage);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn split_records_roundtrip_large_history_and_detect_missing_chunks() {
        let directory = std::env::temp_dir().join(format!(
            "bilikara-records-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (mut storage, _) = NativeHostStorage::open(&directory).unwrap();
        let entry = serde_json::json!({"key":"song", "item_id":"song", "display_title":"x".repeat(4096), "title":"Song", "part_title":"P1", "original_url":"https://example.test/video", "resolved_url":"https://example.test/video", "bvid":"BV1z84y1p7oS", "aid":1, "cid":2, "page":1,"played_at":10});
        let seed: AppStateSeed = serde_json::from_value(serde_json::json!({"session_started_at":1,"session_played_file":"played.json","updated_at":1,"session_played":vec![entry;9000]})).unwrap();
        storage.save(seed.clone()).unwrap();
        assert_eq!(storage.load().unwrap().unwrap(), seed);
        assert!(fs::metadata(directory.join(CHECKPOINT_FILE)).unwrap().len() < 32 * 1024);
        for file in fs::read_dir(directory.join("host-records"))
            .unwrap()
            .flatten()
        {
            assert!(file.metadata().unwrap().len() <= RECORD_CHUNK_BYTES as u64);
        }
        let manifest: Checkpoint =
            serde_json::from_slice(&fs::read(directory.join(CHECKPOINT_FILE)).unwrap()).unwrap();
        fs::remove_file(
            directory
                .join("host-records")
                .join(&manifest.records["session_played"][0]),
        )
        .unwrap();
        assert!(storage.load().is_err());
        drop(storage);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn bounded_writer_never_writes_beyond_the_limit() {
        let mut writer = BoundedWriter {
            inner: Vec::new(),
            remaining: 4,
        };
        writer.write_all(b"123").unwrap();
        assert!(writer.write_all(b"45").is_err());
        assert_eq!(writer.inner, b"123");
    }

    #[test]
    fn version_two_migrates_all_preferences_and_keeps_backup_record_dependencies() {
        let directory = std::env::temp_dir().join(format!(
            "bilikara-v2-migration-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (mut storage, _) = NativeHostStorage::open(&directory).unwrap();
        let mut seed: AppStateSeed = serde_json::from_value(serde_json::json!({"session_started_at":1,"session_played_file":"test.json","updated_at":1})).unwrap();
        for index in 0..300 {
            seed.gatcha_pool_preferences.insert(
                format!("user:{index}"),
                serde_json::json!({"uid_weight":index % 100}),
            );
        }
        storage.save(seed.clone()).unwrap();
        let path = directory.join(CHECKPOINT_FILE);
        let mut legacy: Checkpoint = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        legacy.schema_version = 2;
        legacy.records.remove("gatcha_pool_preferences");
        legacy.state.gatcha_pool_preferences = seed.gatcha_pool_preferences.clone();
        let original = serde_json::to_vec(&legacy).unwrap();
        fs::write(&path, &original).unwrap();
        drop(storage);
        let (mut storage, loaded) = NativeHostStorage::open(&directory).unwrap();
        assert_eq!(loaded.unwrap(), seed);
        seed.gatcha_pool_preferences.insert("user:large".into(), serde_json::json!({"excluded_uids": (0..100_000).map(|i|i.to_string()).collect::<Vec<_>>() }));
        storage.save(seed.clone()).unwrap();
        assert_eq!(storage.load().unwrap().unwrap(), seed);
        assert_eq!(
            fs::read(directory.join("host-state.v2.backup.json")).unwrap(),
            original
        );
        for name in legacy.records.values().flatten() {
            assert!(directory.join("host-records").join(name).is_file());
        }
        assert!(fs::metadata(&path).unwrap().len() < 32 * 1024);
        drop(storage);
        fs::remove_dir_all(directory).unwrap();
    }
}
