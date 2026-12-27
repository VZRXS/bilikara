// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Optional preferences under the existing NativeHostStorage lifetime lock.
//! A corrupt file never prevents Host startup and is never overwritten.
use super::Preferences;
#[cfg(feature = "native-host")]
use crate::native_host_storage::publish_sidecar;
use crate::native_host_storage::regular_sidecar as regular;
#[cfg(feature = "native-host")]
use std::path::PathBuf;
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

const LIMIT: u64 = 256 * 1024;
#[derive(Debug)]
pub(crate) struct Storage {
    #[cfg(feature = "native-host")]
    directory: PathBuf,
    #[cfg(feature = "native-host")]
    protected: bool,
}
fn read(path: &Path) -> io::Result<Preferences> {
    regular(path)?;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Cast preferences too large"));
    }
    let prefs: Preferences = serde_json::from_slice(&bytes)?;
    prefs
        .validate()
        .map_err(|_| io::Error::other("Invalid cast preferences"))?;
    Ok(prefs)
}
impl Storage {
    pub fn load(directory: &Path) -> (Self, Preferences) {
        let path = directory.join("cast-devices.json");
        let (preferences, protected) = match read(&path) {
            Ok(p) => (p, false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Preferences::default(), false),
            Err(_) => {
                eprintln!("[cast-storage] preferences unavailable; preserving original file");
                (Preferences::default(), true)
            }
        };
        #[cfg(not(feature = "native-host"))]
        let _ = protected;
        (
            Self {
                #[cfg(feature = "native-host")]
                directory: directory.to_owned(),
                #[cfg(feature = "native-host")]
                protected,
            },
            preferences,
        )
    }

    #[cfg(feature = "native-host")]
    pub fn writable(&self) -> bool {
        !self.protected
    }

    #[cfg(feature = "native-host")]
    pub fn save(&self, preferences: &Preferences) -> io::Result<()> {
        if self.protected {
            return Err(io::Error::other("Original cast preferences protected"));
        }
        preferences
            .validate()
            .map_err(|_| io::Error::other("Invalid cast preferences"))?;
        let path = self.directory.join("cast-devices.json");
        regular(&path)?;
        // Preserve the first valid version before replacement, like native
        // checkpoint backups. Never replace or trust a malformed original.
        if path.exists() {
            read(&path)?;
            let backup = self.directory.join("cast-devices.v1.backup.json");
            regular(&backup)?;
            if !backup.exists() {
                publish_sidecar(&self.directory, &backup, &fs::read(&path)?)?;
            }
        }
        let bytes = serde_json::to_vec(preferences)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("Cast preferences too large"));
        }
        publish_sidecar(&self.directory, &path, &bytes)
    }
}
