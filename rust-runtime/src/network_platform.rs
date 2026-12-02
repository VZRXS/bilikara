//! Host Wi-Fi adapters. Raw association identifiers never enter serialized state.
use serde::Serialize;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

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
