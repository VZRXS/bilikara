// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::cast_platform::{DefaultNetwork, NetworkFacts, WifiObservation};
use crate::networking::{self, InterfaceAddress};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fingerprint {
    pub(super) addresses: Vec<IpAddr>,
    pub(super) lan: Vec<String>,
    default_network: DefaultNetwork,
    bssid_hash: Option<String>,
}

pub(super) struct Observation {
    pub fingerprint: Fingerprint,
    pub report: Value,
}

impl Observation {
    pub fn collect(context: &HostContext) -> Self {
        Self::from_interfaces(
            context.bind_address,
            &networking::local_interfaces(),
            crate::cast_platform::network_facts(),
            crate::network_platform::wifi()
                .and_then(|p| p.observation())
                .unwrap_or_else(crate::cast_platform::wifi_observation),
            &context.network.salt,
        )
    }

    pub fn from_interfaces(
        bind: Ipv4Addr,
        interfaces: &[InterfaceAddress],
        facts: NetworkFacts,
        wifi: WifiObservation,
        salt: &str,
    ) -> Self {
        let mut allowed = networking::transport_addresses(interfaces);
        allowed.sort_unstable();
        allowed.dedup();
        let ranked = networking::lan_ipv4_addresses(interfaces);
        let lan = if bind.is_unspecified() {
            ranked
        } else if bind.is_loopback() || !allowed.contains(&IpAddr::V4(bind)) {
            vec![]
        } else {
            vec![bind.to_string()]
        };
        let default_network = if facts.default_network == DefaultNetwork::Unknown {
            interfaces
                .iter()
                .filter(|entry| entry.has_default_route && entry.is_up != Some(false))
                .min_by_key(|entry| {
                    (
                        entry.route_metric.unwrap_or(u32::MAX),
                        &entry.interface_type,
                    )
                })
                .map(|entry| match entry.interface_type.as_str() {
                    "ethernet" => DefaultNetwork::Ethernet,
                    "wifi" => DefaultNetwork::Wifi,
                    "cellular" => DefaultNetwork::Cellular,
                    "tunnel" => DefaultNetwork::Vpn,
                    _ => DefaultNetwork::Unknown,
                })
                .unwrap_or_default()
        } else {
            facts.default_network
        };
        let bssid_hash = wifi
            .bssid
            .filter(|bytes| crate::network_platform::valid_bssid(*bytes))
            .map(|bytes| {
                format!(
                    "{:x}",
                    Sha256::new()
                        .chain_update(salt.as_bytes())
                        .chain_update(bytes)
                        .finalize()
                )
            });
        let interfaces: BTreeSet<_> = interfaces
            .iter()
            .filter_map(|entry| {
                let ip = networking::lan_interface_address(entry)?;
                let kind = match entry.interface_type.as_str() {
                    kind @ ("wifi" | "ethernet" | "physical" | "hotspot" | "virtual" | "tunnel"
                    | "container" | "bluetooth" | "cellular") => kind,
                    _ => "unknown",
                };
                let subnet = ip.is_private().then(|| {
                    let [a, b, c, _] = ip.octets();
                    format!("{a}.{b}.{c}.0/24")
                });
                // Deduplicate aliases on one adapter. Its OS name stays local.
                Some((kind, subnet, &entry.name))
            })
            .collect();
        let interfaces: Vec<_> = interfaces
            .into_iter()
            .map(|(kind, subnet, _)| json!({"type":kind,"private_subnet":subnet}))
            .collect();
        let band = wifi.frequency_mhz.and_then(|mhz| match mhz {
            2400..=2500 => Some("2.4"),
            4900..=5924 => Some("5"),
            5925..=7125 => Some("6"),
            _ => None,
        });
        let rssi = wifi.rssi_dbm.and_then(|dbm| match dbm {
            -60..=0 => Some("strong"),
            -75..=-61 => Some("moderate"),
            -126..=-76 => Some("weak"),
            _ => None,
        });
        let report = json!({
            "interfaces": interfaces,
            "default_network": default_network,
            "wifi_connected": facts.wifi_connected,
            "wifi_validated": facts.wifi_validated,
            "vpn_active": facts.vpn_active,
            "multicast_acquired": facts.multicast_acquired,
            "network_hint": facts.network_hint(),
            "wifi_bssid_hash": bssid_hash,
            "wifi_frequency_band": band,
            "wifi_rssi_bucket": rssi,
            "same_ssid_ap_count": wifi.same_ssid_ap_count
        });
        Self {
            fingerprint: Fingerprint {
                addresses: allowed,
                lan,
                default_network,
                bssid_hash,
            },
            report,
        }
    }
}
