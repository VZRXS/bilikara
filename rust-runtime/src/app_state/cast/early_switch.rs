// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.
//! Separate from both strict legacy preference formats. Only enabled keys are stored.
use crate::app_state::AppState;
use crate::native_host::ApiError;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::Path,
};

const FILE: &str = "cast-early-switch.json";
const VERSION: u32 = 1;
const LIMIT: usize = 256;
const BYTES: u64 = 32 * 1024;
type Keys = BTreeMap<String, i64>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    schema_version: u32,
    devices: Keys,
}

/// The part of the file that every version can read.
#[derive(Deserialize)]
struct Header {
    schema_version: u32,
}

#[derive(Default)]
pub(crate) struct Settings {
    saved: Keys,
    transient: Keys,
    /// A later version saved the file. Nothing else keeps one from being replaced.
    newer: bool,
}

impl Settings {
    /// None when a later version saved the file.
    fn read(directory: &Path) -> io::Result<Option<Keys>> {
        let path = directory.join(FILE);
        crate::native_host_storage::regular_sidecar(&path)?;
        let mut bytes = Vec::new();
        // A later version may allow more: its file is not a broken one.
        File::open(path)?.take(32 * BYTES).read_to_end(&mut bytes)?;
        if serde_json::from_slice::<Header>(&bytes).is_ok_and(|h| h.schema_version > VERSION) {
            return Ok(None);
        }
        if bytes.len() as u64 > BYTES {
            return Err(io::Error::other("Oversized cast preference file"));
        }
        let saved: Saved = serde_json::from_slice(&bytes)?;
        if saved.schema_version != VERSION
            || saved.devices.len() > LIMIT
            || !saved
                .devices
                .iter()
                .all(|(key, at)| super::valid_key(key) && *at >= 0)
        {
            return Err(io::Error::other("Invalid cast preferences"));
        }
        Ok(Some(saved.devices))
    }

    pub fn load(directory: &Path) -> Self {
        match Self::read(directory) {
            Ok(Some(saved)) => Self {
                saved,
                ..Self::default()
            },
            Ok(None) => Self {
                newer: true,
                ..Self::default()
            },
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    eprintln!("[cast] unreadable early switch settings; starting without them");
                }
                Self::default()
            }
        }
    }

    pub fn enabled(&self, key: &str) -> bool {
        self.saved.contains_key(key) || self.transient.contains_key(key)
    }

    fn change(
        &mut self,
        directory: &Path,
        key: &str,
        persistent: bool,
        enabled: bool,
    ) -> io::Result<()> {
        let mut devices = if persistent {
            &self.saved
        } else {
            &self.transient
        }
        .clone();
        devices.remove(key);
        if enabled {
            if devices.len() >= LIMIT
                && let Some((old, _)) = devices.iter().min_by_key(|(_, at)| **at)
            {
                devices.remove(&old.clone());
            }
            devices.insert(key.to_owned(), chrono::Utc::now().timestamp());
        }
        if persistent {
            if self.newer {
                return Err(io::Error::other("Cast preferences of a later version"));
            }
            let saved = Saved {
                schema_version: VERSION,
                devices,
            };
            crate::native_host_storage::publish_sidecar(
                directory,
                &directory.join(FILE),
                &serde_json::to_vec(&saved)?,
            )?;
            self.saved = saved.devices;
            self.transient.remove(key);
        } else {
            self.transient = devices;
        }
        Ok(())
    }
}

impl AppState {
    pub(crate) fn cast_set_early_switch(
        &mut self,
        directory: &Path,
        key: &str,
        persistent: bool,
        revision: u64,
        enabled: bool,
    ) -> Result<(), ApiError> {
        let data = self
            .data
            .as_mut()
            .ok_or_else(|| ApiError::new(503, "state_unavailable", "Host not initialized"))?;
        if revision != data.revision {
            return Err(ApiError::new(
                409,
                "cast_revision_conflict",
                "Refresh device preferences",
            ));
        }
        if persistent && self.native_startup_pending {
            return Err(ApiError::new(
                503,
                "state_unavailable",
                "Host startup pending",
            ));
        }
        let cast = &mut self.native_session.cast;
        if persistent && cast.early_settings.newer {
            return Err(ApiError::new(
                409,
                "cast_early_switch_newer",
                "A later version saved the early switch preference",
            ));
        }
        let before = cast.early_settings.enabled(key);
        cast.early_settings
            .change(directory, key, persistent, enabled)
            .map_err(|_| {
                ApiError::new(
                    503,
                    "persistence_error",
                    "Cannot persist early switch preference",
                )
            })?;
        if !enabled {
            cast.early.forget(key);
        }
        if before != enabled && cast.selected.as_deref() == Some(key) {
            cast.early.revision += 1;
        }
        data.revision += 1;
        self.native_session.revision += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    #[test]
    fn old_readers_keep_both_files_and_bad_switch_data_is_replaced() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.tmp")
            .join(format!("early-switch-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut prefs = super::super::Preferences::default();
        prefs.devices.insert(KEY.into(), Default::default());
        super::super::storage::Storage::load(&root)
            .0
            .save(&prefs)
            .unwrap();
        let mut profiles = super::super::profiles::Profiles::default();
        profiles.change(KEY, 1, |p| p.pure = true);
        profiles.save(&root).unwrap();
        let bytes =
            || ["cast-devices.json", "cast-profiles.json"].map(|f| fs::read(root.join(f)).unwrap());
        let before = bytes();
        let mut settings = Settings::load(&root);
        settings.change(&root, KEY, true, true).unwrap();
        settings.change(&root, OTHER, false, true).unwrap();
        assert!(settings.enabled(OTHER));
        let mut reopened = Settings::load(&root);
        assert!(reopened.enabled(KEY) && !reopened.enabled(OTHER));
        assert_eq!(bytes(), before);
        assert!(
            super::super::storage::Storage::load(&root)
                .1
                .devices
                .contains_key(KEY)
        );
        assert_eq!(super::super::profiles::Profiles::load(&root), profiles);
        reopened.change(&root, KEY, true, false).unwrap();
        assert!(!Settings::load(&root).enabled(KEY));
        // Broken content counts as off, and the next choice is kept again.
        for bad in [
            Vec::new(),
            b"{".to_vec(),
            br#"{"schema_version":0,"devices":{}}"#.to_vec(),
            br#"{"schema_version":1,"devices":{"tv":1}}"#.to_vec(),
            vec![b' '; BYTES as usize + 1],
        ] {
            fs::write(root.join(FILE), &bad).unwrap();
            let mut settings = Settings::load(&root);
            assert!(!settings.enabled(KEY));
            assert_eq!(fs::read(root.join(FILE)).unwrap(), bad);
            settings.change(&root, KEY, true, true).unwrap();
            assert!(settings.enabled(KEY) && Settings::load(&root).enabled(KEY));
        }
        // A later version knows more than this one could write back.
        let filled = format!(
            r#"{{"schema_version":2,"more":"{}"}}"#,
            "x".repeat(BYTES as usize)
        );
        for newer in [r#"{"schema_version":2,"devices":{}}"#, &filled] {
            fs::write(root.join(FILE), newer).unwrap();
            let mut settings = Settings::load(&root);
            for enabled in [true, false] {
                assert!(settings.change(&root, KEY, true, enabled).is_err());
                assert!(!settings.enabled(KEY));
            }
            settings.change(&root, OTHER, false, true).unwrap();
            assert!(settings.enabled(OTHER));
            assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), newer);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
