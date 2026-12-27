// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::cast_platform::{DefaultNetwork, NetworkFacts, WifiObservation};
use crate::networking::InterfaceAddress;
use std::net::Ipv4Addr;

fn observe(ip: &str, network: DefaultNetwork, bssid: [u8; 6], salt: &str) -> Observation {
    let interfaces = if ip.is_empty() {
        vec![]
    } else {
        vec![InterfaceAddress {
            name: "PRIVATE-adapter".into(),
            description: "PRIVATE-location".into(),
            address: ip.into(),
            interface_type: "wifi".into(),
            is_up: Some(true),
            ..Default::default()
        }]
    };
    Observation::from_interfaces(
        Ipv4Addr::UNSPECIFIED,
        &interfaces,
        NetworkFacts {
            default_network: network,
            ..Default::default()
        },
        WifiObservation {
            bssid: Some(bssid),
            frequency_mhz: Some(5180),
            rssi_dbm: Some(-68),
            same_ssid_ap_count: Some(2),
        },
        salt,
    )
}

#[test]
fn publication_advances_once_for_topology_changes_and_every_manual_refresh() {
    use DefaultNetwork::{Ethernet, Wifi};
    use RefreshReason::*;
    let mut session = NativeSession::default();
    let ap = [0x10, 2, 3, 4, 5, 6];
    let changed_ap = [0x10, 2, 3, 4, 5, 7];
    let ip = "192.168.4.17";
    let start_revision = session.revision;
    let mut last_qr = Value::Null;
    for (reason, address, default, bssid, generation) in [
        (Startup, ip, Wifi, ap, 1),
        (Poll, ip, Wifi, ap, 1),
        (AndroidCallback, ip, Wifi, ap, 1),
        (Manual, ip, Wifi, ap, 2),
        (Manual, ip, Wifi, ap, 3),
        (AndroidCallback, ip, Wifi, changed_ap, 4),
        (WindowsNotify, ip, Ethernet, changed_ap, 5),
        (Poll, "192.168.4.23", Ethernet, changed_ap, 6),
        (Poll, "", DefaultNetwork::None, changed_ap, 7),
        (Poll, ip, Wifi, ap, 8),
    ] {
        let before = session.network.change;
        let observed = observe(address, default, bssid, "salt");
        let urls = lan_urls(20000, &observed.fingerprint.lan);
        let different_urls = session.remote_access["lan_urls"] != json!(urls);
        let access = different_urls.then(|| remote_access(20000, urls).unwrap());
        let changed = publish(&mut session, observed, access, reason);
        assert_eq!(changed, before.generation != generation);
        assert_eq!(session.network.change.generation, generation);
        assert_eq!(session.network.change.lan_available, !address.is_empty());
        assert_eq!(
            session.network.change.last_reason,
            if changed { reason } else { before.last_reason }
        );
        assert_eq!(session.revision, start_revision + generation);
        let preferred = if address.is_empty() {
            "127.0.0.1"
        } else {
            address
        };
        assert_eq!(
            session.remote_access["preferred_url"],
            format!("http://{preferred}:20000/remote")
        );
        assert_eq!(
            session.remote_access["lan_urls"].as_array().unwrap().len(),
            usize::from(!address.is_empty())
        );
        assert_eq!(session.remote_access["qr_image"] != last_qr, different_urls);
        last_qr = session.remote_access["qr_image"].clone();
    }
}

#[test]
fn callback_burst_is_one_refresh_and_manual_cannot_overlap_poll() {
    let (tx, rx) = mpsc::channel();
    let control = Control::default();
    for _ in 0..10 {
        tx.send(RefreshReason::WindowsNotify).unwrap();
    }
    assert_eq!(
        wait_reason(&rx, POLL, COALESCE),
        Some(RefreshReason::WindowsNotify)
    );
    assert_eq!(
        wait_reason(&rx, Duration::ZERO, COALESCE),
        Some(RefreshReason::Poll)
    );
    drop(tx);
    assert_eq!(wait_reason(&rx, POLL, COALESCE), None);
    let guard = control.enter_refresh(RefreshReason::Poll).unwrap();
    let error = std::thread::scope(|scope| {
        scope
            .spawn(|| control.enter_refresh(RefreshReason::Manual).unwrap_err())
            .join()
            .unwrap()
    });
    assert_eq!(
        (error.status, error.code.as_str()),
        (409, "network_refresh_busy")
    );
    drop(guard);
    assert!(control.enter_refresh(RefreshReason::Manual).is_ok());
}

#[test]
fn refresh_requires_ready_and_a_live_monitor() {
    let control = Control::default();
    let (sender, _receiver) = mpsc::sync_channel(1);
    let lifetime = Arc::new(());
    assert!(
        control
            .signal
            .set(MonitorSignal {
                sender,
                worker: Arc::downgrade(&lifetime)
            })
            .is_ok()
    );
    assert_eq!(control.check_ready(false).unwrap_err().status, 503);
    control.ready.store(true, Ordering::Release);
    assert!(control.check_ready(false).is_ok());
    assert_eq!(control.check_ready(true).unwrap_err().status, 503);
    drop(lifetime);
    assert_eq!(
        control.check_ready(false).unwrap_err().code,
        "network_unavailable"
    );
}

#[test]
fn report_and_archive_contain_only_coarse_facts_and_a_session_hash() {
    use crate::diagnostics::{DiagnosticRequest, build_diagnostic_artifact};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::{Cursor, Read};
    let ip = "192.168.4.17";
    let ap = [0x10, 2, 3, 4, 5, 6];
    let sample = |ap, salt| observe(ip, DefaultNetwork::Wifi, ap, salt);
    let observation = sample(ap, "PRIVATE-salt");
    let facts = &observation.report;
    let hash = facts["wifi_bssid_hash"].as_str().unwrap().to_owned();
    assert_eq!(hash.len(), 64);
    assert_eq!(sample(ap, "PRIVATE-salt").report["wifi_bssid_hash"], hash);
    assert_ne!(sample(ap, "another salt").report["wifi_bssid_hash"], hash);
    assert!(sample([2, 0, 0, 0, 0, 0], "salt").report["wifi_bssid_hash"].is_null());
    assert_eq!(
        facts["interfaces"],
        json!([{"type":"wifi","private_subnet":"192.168.4.0/24"}])
    );
    assert_eq!(facts["wifi_frequency_band"], "5");
    assert_eq!(facts["wifi_rssi_bucket"], "moderate");
    assert_eq!(facts["same_ssid_ap_count"], 2);
    let mut session = NativeSession::default();
    publish(&mut session, observation, None, RefreshReason::Startup);
    let report = session.network.diagnostics();
    let directory = std::env::temp_dir().join(format!("host-network-report-{}", token().unwrap()));
    let request: DiagnosticRequest = serde_json::from_value(json!({
        "app_home":directory,"log_dir":directory.join("logs"),"system":{},"tools_and_tasks":{},
        "cache_policy":{},"runtime_state":{"diagnostics":{"network":report}},"connectivity_override":{}
    })).unwrap();
    let result = build_diagnostic_artifact(&request).unwrap();
    assert!(result.markdown.contains("## Host network"));
    let mut zip =
        zip::ZipArchive::new(Cursor::new(STANDARD.decode(result.zip_base64).unwrap())).unwrap();
    for entry in ["diagnostics.md", "runtime-state.json"] {
        let mut content = String::new();
        zip.by_name(entry)
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        assert!(content.contains("192.168.4.0/24") && content.contains(&hash));
        for secret in [ip, "PRIVATE-", "10:02:03:04:05:06"] {
            assert!(!content.contains(secret));
        }
    }
}
