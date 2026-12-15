//! Windows Native Wifi adapter for the Host network service.
use crate::cast_platform::WifiObservation;
use crate::network_platform::{
    self, Association, Band, Candidate, Capability, Scan, ScanSource, ScanStatus, SwitchError,
    WifiPlatform, valid_bssid,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::NetworkManagement::WiFi::DOT11_SSID;
use windows_sys::core::GUID;
mod client;
use client::Client;

#[derive(Clone)]
struct Link {
    interface: GUID,
    ssid: Vec<u8>,
    profile: Vec<u16>,
    bssid: [u8; 6],
    secure: bool,
    tx_kbps: u32,
}
impl Link {
    fn native_ssid(&self) -> DOT11_SSID {
        // Link is constructed only after validating the OS length (1..=32).
        let mut value = DOT11_SSID {
            uSSIDLength: self.ssid.len() as u32,
            ..Default::default()
        };
        value.ucSSID[..self.ssid.len()].copy_from_slice(&self.ssid);
        value
    }
    fn same_profile(&self, other: &Self) -> bool {
        same_guid(&self.interface, &other.interface)
            && self.secure == other.secure
            && self.ssid == other.ssid
            && self.profile == other.profile
    }
    fn capability(&self) -> Capability {
        if self.profile.len() > 1 && valid_bssid(self.bssid) {
            Capability::Supported
        } else {
            Capability::Unsupported
        }
    }
}
fn same_guid(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}
#[derive(Clone, Copy)]
struct Radio {
    bssid: [u8; 6],
    rssi: i32,
    frequency: u32,
}
fn band(mhz: u32) -> Option<Band> {
    match mhz {
        2400..=2500 => Some(Band::Ghz24),
        4900..=5924 => Some(Band::Ghz5),
        5925..=7125 => Some(Band::Ghz6),
        _ => None,
    }
}
struct Survey {
    link: Link,
    rows: Vec<Radio>,
    at: Instant,
}
impl Survey {
    fn ap_count(&self) -> u16 {
        network_platform::physical_ap_count(self.rows.iter().map(|row| row.bssid))
    }
    fn summary(&self) -> Scan {
        let current = self.rows.iter().find(|r| r.bssid == self.link.bssid);
        Scan {
            source: ScanSource::WindowsScan,
            status: ScanStatus::Ok,
            ap_count: Some(self.ap_count()),
            current_band: current.and_then(|r| band(r.frequency)),
            strongest_band: self
                .rows
                .iter()
                .max_by_key(|r| r.rssi)
                .and_then(|r| band(r.frequency)),
            observed_at: self.at,
        }
    }
}
impl Association for Survey {
    fn original(&self) -> [u8; 6] {
        self.link.bssid
    }
    fn candidates(&self) -> Vec<Candidate> {
        self.rows
            .iter()
            .map(|r| Candidate {
                bssid: r.bssid,
                rssi_dbm: r.rssi,
            })
            .collect()
    }
    fn connect(
        &mut self,
        target: [u8; 6],
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<(), SwitchError> {
        if target != self.link.bssid && !self.rows.iter().any(|r| r.bssid == target) {
            return Err(SwitchError::Failed);
        }
        let mut client = Client::open()?;
        match client.link(self.link.interface) {
            Ok(actual) if !self.link.same_profile(&actual) => return Err(SwitchError::Failed),
            Err(SwitchError::Permission) => return Err(SwitchError::Permission),
            _ => {}
        }
        // A previous request can still be in flight while the original AP is
        // reported. Explicitly supersede it when restoring the saved association.
        client.associate(&self.link, target, deadline, cancel)
    }
}

#[derive(Default)]
struct Cache {
    capability: Capability,
    survey: Option<Survey>,
}
#[derive(Default)]
struct WindowsWifi(Mutex<Cache>);
pub(crate) fn install() {
    let _ = network_platform::install_wifi_platform(Arc::new(WindowsWifi::default()));
}
fn capability(error: SwitchError) -> Capability {
    match error {
        SwitchError::Permission | SwitchError::LocationOff => Capability::NeedsPermission,
        _ => Capability::Unsupported,
    }
}
impl WifiPlatform for WindowsWifi {
    fn pacing_link(&self, local: std::net::Ipv4Addr) -> Option<(u32, u32)> {
        let id = crate::networking::adapter_id(local)?;
        let client = Client::open().ok()?;
        // The existing client checks access before querying the association.
        // Only inspect cached BSS observations, never request an active scan.
        let link = client.link(id).ok()?;
        let mhz = client
            .bss(&link)
            .ok()?
            .into_iter()
            .find(|r| r.bssid == link.bssid)?
            .frequency;
        let tx = link.tx_kbps / 1000;
        (tx > 0).then_some((mhz, tx))
    }
    fn capability(&self) -> Capability {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).capability
    }
    fn observation(&self) -> Option<WifiObservation> {
        let observed = Client::open().and_then(|client| {
            let link = client.connected()?;
            // Read cached BSS facts; a periodic refresh never requests a scan.
            let rows = client.bss(&link)?;
            let current = rows.iter().find(|r| r.bssid == link.bssid);
            let facts = WifiObservation {
                bssid: Some(link.bssid),
                frequency_mhz: current.map(|r| r.frequency),
                rssi_dbm: current.map(|r| r.rssi),
                same_ssid_ap_count: None,
            };
            Ok((link, facts))
        });
        let mut cache = self.0.lock().unwrap_or_else(|p| p.into_inner());
        match observed {
            Ok((link, mut facts)) => {
                cache.capability = link.capability();
                if let Some(s) = cache.survey.as_ref().filter(|s| {
                    s.at.elapsed() < Duration::from_secs(60) && s.link.same_profile(&link)
                }) {
                    facts.same_ssid_ap_count = Some(s.ap_count());
                } else {
                    cache.survey = None;
                }
                Some(facts)
            }
            Err(err) => {
                cache.capability = capability(err);
                cache.survey = None;
                Some(WifiObservation::default())
            }
        }
    }
    fn detect(&self, deadline: Instant) -> Scan {
        let result = (|| {
            let mut client = Client::open()?;
            let link = client.connected()?;
            let rows = client.scan(&link, deadline)?;
            let actual = client.link(link.interface)?;
            if !actual.same_profile(&link) || actual.bssid != link.bssid {
                return Err(SwitchError::Failed);
            }
            Ok(Survey {
                link,
                rows,
                at: Instant::now(),
            })
        })();
        let mut cache = self.0.lock().unwrap_or_else(|p| p.into_inner());
        match result {
            Ok(survey) => {
                let scan = survey.summary();
                cache.capability = survey.link.capability();
                cache.survey = Some(survey);
                scan
            }
            Err(e) => {
                cache.capability = capability(e);
                cache.survey = None;
                let status = match e {
                    SwitchError::Permission => ScanStatus::NeedsPermission,
                    SwitchError::LocationOff => ScanStatus::LocationOff,
                    SwitchError::Unsupported => ScanStatus::Unsupported,
                    SwitchError::Failed => ScanStatus::Failed,
                };
                Scan {
                    source: ScanSource::WindowsScan,
                    status,
                    ap_count: None,
                    strongest_band: None,
                    current_band: None,
                    observed_at: Instant::now(),
                }
            }
        }
    }
    fn association(&self, deadline: Instant) -> Result<Box<dyn Association>, SwitchError> {
        let survey = self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .survey
            .take()
            .ok_or(SwitchError::Failed)?;
        if Instant::now() >= deadline
            || survey.at.elapsed() > Duration::from_secs(30)
            || survey.link.profile.len() < 2
        {
            return Err(SwitchError::Failed);
        }
        let actual = Client::open()?.link(survey.link.interface)?;
        if actual.same_profile(&survey.link)
            && actual.bssid == survey.link.bssid
            && valid_bssid(actual.bssid)
        {
            Ok(Box::new(survey))
        } else {
            Err(SwitchError::Failed)
        }
    }
}
