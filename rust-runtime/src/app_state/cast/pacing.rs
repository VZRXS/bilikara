// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Host-wide DLNA pacing preference. Never coupled to a device entry or
//! the current playlist. AppState owns both the value and its revision.
use super::super::{MAX_SAFE_JSON_INTEGER, PlayerSettingsSeed};
use crate::native_host_storage::{NativeStorageError, publish_sidecar, regular_sidecar};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const FILE: &str = "cast-download-pacing.json";
const LIMIT: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preference {
    schema_version: u32,
    pub enabled: bool,
    pub version: u64,
}

impl Default for Preference {
    fn default() -> Self {
        Self {
            schema_version: 1,
            enabled: true,
            version: 0,
        }
    }
}

impl Preference {
    // Keep the two optional fields through the record-manifest JSON round
    // trip. Consume them before constructing any persistence projection.
    pub fn take_legacy(settings: &mut PlayerSettingsSeed) -> Option<Self> {
        let enabled = settings.cast_download_pacing_enabled.take();
        let version = settings.cast_download_pacing_version.take();
        if enabled.is_none() && version.is_none() {
            return None;
        }
        let version = version.unwrap_or_default();
        (version <= MAX_SAFE_JSON_INTEGER).then_some(Self {
            schema_version: 1,
            enabled: enabled.unwrap_or(true),
            version,
        })
    }
}

#[derive(Debug)]
pub(crate) struct Storage {
    directory: PathBuf,
    protected: bool,
    // Already durable in the old checkpoint, unlike a pending Host change.
    migration: Option<Preference>,
    dirty: bool,
}

fn read(path: &Path) -> io::Result<Preference> {
    regular_sidecar(path)?;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Pacing preference too large"));
    }
    let value: Preference = serde_json::from_slice(&bytes)?;
    if value.schema_version != 1 || value.version > MAX_SAFE_JSON_INTEGER {
        return Err(io::Error::other("Invalid pacing preference"));
    }
    Ok(value)
}

impl Storage {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
            protected: false,
            migration: None,
            dirty: false,
        }
    }

    pub fn load(&mut self, legacy: Option<Preference>) -> Preference {
        match read(&self.directory.join(FILE)) {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.migration = legacy;
                legacy.unwrap_or_default()
            }
            Err(_) => {
                self.protected = true;
                eprintln!("[cast-storage] pacing preference unavailable; preserving original file");
                Preference::default()
            }
        }
    }

    fn write(&self, value: Preference) -> io::Result<()> {
        publish_sidecar(
            &self.directory,
            &self.directory.join(FILE),
            &serde_json::to_vec(&value)?,
        )
    }

    // At the Ready boundary publish the original value before removing it
    // from the checkpoint. A crash between writes leaves two readable copies.
    pub fn migrate(&mut self, settings: &mut PlayerSettingsSeed) {
        let Some(legacy) = self.migration else {
            return;
        };
        if self.write(legacy).is_ok() {
            self.migration = None;
        } else {
            settings.cast_download_pacing_enabled = Some(legacy.enabled);
            settings.cast_download_pacing_version = Some(legacy.version);
            eprintln!("[cast-storage] retaining legacy pacing preference for retry");
        }
    }

    fn publish(&mut self, value: Preference) -> io::Result<()> {
        self.write(value)?;
        self.migration = None;
        self.dirty = false;
        Ok(())
    }

    pub fn change(&mut self, value: Preference, pending: bool) -> Result<(), NativeStorageError> {
        if self.protected {
            return Err(NativeStorageError::io(
                "Preserve original pacing preference",
                io::Error::other("Protected pacing preference"),
            ));
        }
        if pending {
            self.dirty = true;
            return Ok(());
        }
        self.publish(value)
            .map_err(|e| NativeStorageError::io("Save pacing preference", e))
    }

    pub fn ready(&mut self, value: Preference) {
        if self.dirty && self.migration.is_none() && self.publish(value).is_err() {
            eprintln!("[cast-storage] could not save startup pacing preference");
        }
    }
}
