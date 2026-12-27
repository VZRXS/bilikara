// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

const ORIGINAL: [u8; 6] = [2, 3, 4, 5, 6, 7];
const TARGET: [u8; 6] = [2, 3, 4, 5, 6, 8];

#[test]
fn pacing_does_not_query_location_sensitive_opcodes_on_24h2() {
    assert_eq!(pacing_opcode(Some(22631)), None);
    assert_eq!(pacing_opcode(Some(26100)), Some(19));
    assert_eq!(pacing_opcode(Some(28000)), Some(19));
    assert_eq!(pacing_opcode(None), None);
}

#[test]
fn pacing_realtime_link_accepts_only_an_unambiguous_radio() {
    // SDK 10.0.26100 wlanapi.h, fixed header + first link.
    assert_eq!(std::mem::offset_of!(ConnectionQuality, first), 24);
    assert_eq!(std::mem::offset_of!(LinkInfo, frequency), 4);
    assert_eq!(size_of::<ConnectionQuality>(), 296);
    for frequency in [5240, 5_240_000] {
        assert_eq!(
            realtime_link(1_253_000, frequency, 1, 0),
            Some((5240, 1253))
        );
    }
    assert_eq!(realtime_link(206_000, 2462000, 1, 0), Some((2462, 206)));
    for (tx, freq, count, mlo) in [
        (0, 5240, 1, 0),
        (500_000, 0, 1, 0),
        (500_000, 5240, 2, 0),
        (500_000, 5240, 1, 1),
    ] {
        assert_eq!(realtime_link(tx, freq, count, mlo), None);
    }
}

fn link() -> Link {
    Link {
        interface: GUID::from_u128(42),
        ssid: vec![b'A', 0, 0xff],
        profile: vec![70, 0],
        bssid: ORIGINAL,
        secure: true,
    }
}

#[test]
fn bss_selection_requires_exact_ssid_and_infrastructure_and_deduplicates_radios() {
    let link = link();
    let entry = WLAN_BSS_ENTRY {
        dot11Ssid: link.native_ssid(),
        dot11BssType: dot11_BSS_type_infrastructure,
        dot11Bssid: ORIGINAL,
        lRssi: -70,
        ulChCenterFrequency: 2_412_000,
        ..Default::default()
    };
    let mut foreign = entry;
    foreign.dot11Ssid.ucSSID[2] = 0;
    let rows = radios(
        &[
            entry,
            foreign,
            WLAN_BSS_ENTRY {
                dot11Bssid: TARGET,
                lRssi: -49,
                ulChCenterFrequency: 5_180_000,
                ..entry
            },
            WLAN_BSS_ENTRY {
                lRssi: -79,
                ..entry
            },
            WLAN_BSS_ENTRY {
                dot11Bssid: [2, 0, 0, 0, 0, 0],
                ..entry
            },
            WLAN_BSS_ENTRY {
                dot11BssType: dot11_BSS_type_independent,
                dot11Bssid: [0, 1, 2, 3, 4, 5],
                ..entry
            },
        ],
        &link,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].rssi, -70);
    let survey = Survey {
        link,
        rows,
        at: Instant::now(),
    };
    let scan = survey.summary();
    assert_eq!(scan.ap_count, Some(1));
    assert!(matches!(scan.current_band, Some(Band::Ghz24)));
    assert!(matches!(scan.strongest_band, Some(Band::Ghz5)));
}

#[test]
fn wlan_error_mapping_distinguishes_location_denial_from_unavailable_service() {
    assert!(matches!(
        status(ERROR_ACCESS_DENIED),
        Err(SwitchError::Permission)
    ));
    assert_eq!(
        capability(SwitchError::Permission),
        Capability::NeedsPermission
    );
    assert!(matches!(
        status(ERROR_SERVICE_NOT_ACTIVE),
        Err(SwitchError::Unsupported)
    ));
    assert!(matches!(status(12345), Err(SwitchError::Failed)));
}

#[test]
fn connection_events_require_interface_profile_ssid_and_reason_code() {
    let link = link();
    let (sender, rx) = mpsc::sync_channel(8);
    let mut sink = Sink {
        link: link.clone(),
        connecting: true,
        sender,
    };
    let mut payload = WLAN_CONNECTION_NOTIFICATION_DATA {
        dot11Ssid: link.native_ssid(),
        ..Default::default()
    };
    payload.strProfileName[0] = 71;
    let mut data = L2_NOTIFICATION_DATA {
        NotificationSource: WLAN_NOTIFICATION_SOURCE_ACM,
        NotificationCode: wlan_notification_acm_connection_complete as u32,
        InterfaceGuid: link.interface,
        dwDataSize: size_of_val(&payload) as u32,
        pData: null_mut(),
    };
    let mut fire = |data: &mut L2_NOTIFICATION_DATA,
                    payload: &mut WLAN_CONNECTION_NOTIFICATION_DATA| {
        data.pData = std::ptr::from_mut(payload).cast();
        // SAFETY: both callback arguments and the notice payload live until the receiver is checked.
        unsafe {
            callback(data, std::ptr::from_mut(&mut sink).cast());
        }
        rx.try_recv().ok()
    };
    assert_eq!(fire(&mut data, &mut payload), None);
    payload.strProfileName[0] = 70;
    data.InterfaceGuid = GUID::from_u128(11);
    assert_eq!(fire(&mut data, &mut payload), None);
    data.InterfaceGuid = link.interface;
    data.dwDataSize = 1;
    assert_eq!(fire(&mut data, &mut payload), None);
    data.dwDataSize = size_of_val(&payload) as u32;
    payload.dot11Ssid.uSSIDLength = 1;
    assert_eq!(fire(&mut data, &mut payload), None);
    payload.dot11Ssid = link.native_ssid();
    assert_eq!(fire(&mut data, &mut payload), Some(true));
    payload.wlanReasonCode = 123;
    assert_eq!(fire(&mut data, &mut payload), Some(false));
    payload.wlanReasonCode = 0;
    data.NotificationCode = wlan_notification_acm_connection_attempt_fail as u32;
    assert_eq!(fire(&mut data, &mut payload), Some(false));
}

#[test]
fn association_requires_both_completion_and_the_requested_ap_on_the_saved_profile() {
    let original = link();
    let run = |event: Option<bool>, actual: Link, cancelled: bool| {
        let (tx, rx) = mpsc::sync_channel(1);
        if let Some(done) = event {
            tx.send(done).unwrap();
        }
        drop(tx);
        let cancel = CancellationToken::new();
        if cancelled {
            cancel.cancel();
        }
        verify_connection(
            &original,
            TARGET,
            Instant::now() + Duration::from_secs(1),
            &cancel,
            &rx,
            || Ok(actual),
        )
        .is_ok()
    };
    let mut target = original.clone();
    target.bssid = TARGET;
    assert!(run(Some(true), target.clone(), false));
    assert!(!run(Some(true), original.clone(), false));
    assert!(!run(Some(false), target.clone(), false));
    assert!(!run(None, target.clone(), false));
    assert!(!run(Some(true), target.clone(), true));
    target.profile[0] += 1;
    assert!(!run(Some(true), target, false));
}

#[test]
#[ignore = "requires a connected Windows Wi-Fi adapter and granted desktop location access"]
fn scan_connected_wifi_without_changing_association() {
    let platform = WindowsWifi::default();
    let scan = platform.detect(Instant::now() + Duration::from_secs(10));
    assert_eq!(scan.status, ScanStatus::Ok);
    assert!(scan.ap_count.is_some_and(|n| n >= 1));
    assert_eq!(platform.capability(), Capability::Supported);
    assert!(
        platform
            .association(Instant::now() + Duration::from_secs(2))
            .is_ok()
    );
}
