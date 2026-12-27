// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Device-local listener and Wi-Fi preferences. The Host data-root lock covers this sidecar.
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PortStatus {
    #[default]
    New,
    Persisted,
    Fallback,
    Explicit,
}

#[derive(Clone, Copy, Default, Debug, Serialize)]
pub(crate) struct Port {
    pub value: u16,
    pub status: PortStatus,
    pub previous: Option<u16>,
}
impl Port {
    pub(super) fn new(value: u16, status: PortStatus, previous: Option<u16>) -> Self {
        Self {
            value,
            status,
            previous,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    pub auto_switch_same_ssid: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct HostNetworkFile {
    schema_version: u32,
    pub port: Option<u16>,
    pub auto_switch_same_ssid: bool,
}
impl Default for HostNetworkFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            port: None,
            auto_switch_same_ssid: false,
        }
    }
}
impl HostNetworkFile {
    fn read(directory: &Path) -> io::Result<Self> {
        let path = directory.join("host-network.json");
        crate::native_host_storage::regular_sidecar(&path)?;
        let mut bytes = Vec::new();
        File::open(path)?.take(16_385).read_to_end(&mut bytes)?;
        if bytes.len() > 16_384 {
            return Err(io::Error::other("Oversized Host network preferences"));
        }
        let file: Self = serde_json::from_slice(&bytes)?;
        if file.schema_version != 1 || file.port == Some(0) {
            return Err(io::Error::other("Invalid Host network preferences"));
        }
        Ok(file)
    }
    pub fn load(directory: &Path) -> Self {
        match Self::read(directory) {
            Ok(file) => file,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    eprintln!("[host-network] invalid or unreadable preferences; using defaults");
                }
                Self::default()
            }
        }
    }
    pub fn save(&self, directory: &Path) -> io::Result<()> {
        crate::native_host_storage::publish_sidecar(
            directory,
            &directory.join("host-network.json"),
            &serde_json::to_vec(self)?,
        )
    }
    pub fn remember(&mut self, port: Port) -> bool {
        if matches!(port.status, PortStatus::New | PortStatus::Fallback) {
            self.port = Some(port.value);
            true
        } else {
            false
        }
    }
}
