// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Host Wi-Fi adapters. Raw association identifiers never enter serialized state.
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[cfg(any(target_os = "android", test))]
pub mod android_scan;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Supported,
    NeedsPermission,
    #[default]
    Unsupported,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanSource {
    AndroidScan,
    WindowsScan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanStatus {
    Ok,
    NeedsPermission,
    LocationOff,
    Throttled,
    Unsupported,
    Failed,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub enum Band {
    #[serde(rename = "2.4")]
    Ghz24,
    #[serde(rename = "5")]
    Ghz5,
    #[serde(rename = "6")]
    Ghz6,
}

pub struct Scan {
    pub source: ScanSource,
    pub status: ScanStatus,
    pub ap_count: Option<u16>,
    pub strongest_band: Option<Band>,
    pub current_band: Option<Band>,
    pub observed_at: Instant,
}

pub struct Candidate {
    pub bssid: [u8; 6],
    pub rssi_dbm: i32,
}

pub(crate) fn valid_bssid(mac: [u8; 6]) -> bool {
    mac != [0; 6] && mac != [2, 0, 0, 0, 0, 0] && mac[0] & 1 == 0
}

/// Estimate physical APs within one SSID. Multi-band and virtual BSSIDs
/// commonly differ in the last octet or in the locally administered bit.
pub(crate) fn physical_ap_key([first, b, c, d, e, _]: [u8; 6]) -> [u8; 5] {
    [first & !0x02, b, c, d, e]
}

/// Count physical APs for one SSID, ignoring redacted and non-unicast addresses.
pub fn physical_ap_count(bssids: impl IntoIterator<Item = [u8; 6]>) -> u16 {
    let groups: BTreeSet<_> = bssids
        .into_iter()
        .filter(|mac| valid_bssid(*mac))
        .map(physical_ap_key)
        .collect();
    u16::try_from(groups.len()).unwrap_or(u16::MAX)
}

/// The adapter pins the original interface and saved profile for this entire transaction.
pub trait Association: Send {
    fn original(&self) -> [u8; 6];
    fn candidates(&self) -> Vec<Candidate>;
    fn connect(
        &mut self,
        bssid: [u8; 6],
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<(), SwitchError>;
}

#[derive(Clone, Copy)]
pub enum SwitchError {
    Permission,
    LocationOff,
    Failed,
    Unsupported,
}
impl SwitchError {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Permission => "network_switch_permission",
            Self::LocationOff => "network_switch_location_off",
            Self::Failed => "network_switch_failed",
            Self::Unsupported => "network_switch_unsupported",
        }
    }
}
pub trait WifiPlatform: Send + Sync {
    /// Frequency (MHz), transmit speed (Mbps) for the cast source address.
    /// Never scan or request permission from this periodic observation.
    fn pacing_link(&self, _local: std::net::Ipv4Addr) -> Option<(u32, u32)> {
        None
    }
    fn observation(&self) -> Option<crate::cast_platform::WifiObservation> {
        None
    }
    /// Read cached OS capability only. Detection must never request permission.
    fn capability(&self) -> Capability {
        Capability::Unsupported
    }
    fn detect(&self, deadline: Instant) -> Scan;
    fn association(&self, _deadline: Instant) -> Result<Box<dyn Association>, SwitchError> {
        Err(SwitchError::Unsupported)
    }
}
static WIFI: OnceLock<Arc<dyn WifiPlatform>> = OnceLock::new();
pub fn install_wifi_platform(platform: Arc<dyn WifiPlatform>) -> Result<(), Arc<dyn WifiPlatform>> {
    WIFI.set(platform)
}
pub(crate) fn wifi() -> Option<&'static Arc<dyn WifiPlatform>> {
    WIFI.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_ap_count_filters_invalid_radios_before_grouping() {
        let invalid = [[0; 6], [2, 0, 0, 0, 0, 0], [1, 2, 3, 4, 5, 6], [0xff; 6]];
        let home = [
            [0x10, 1, 2, 3, 4, 0],
            [0x12, 1, 2, 3, 4, 9],
            [0x10, 1, 2, 3, 4, 7],
        ];
        assert_eq!(physical_ap_count(invalid), 0);
        assert_eq!(physical_ap_count(invalid.into_iter().chain(home)), 1);
        assert_eq!(
            physical_ap_count(
                invalid
                    .into_iter()
                    .chain(home)
                    .chain([[0x12, 1, 2, 3, 5, 0]])
            ),
            2
        );
    }
}
