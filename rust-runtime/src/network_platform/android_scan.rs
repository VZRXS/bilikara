// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Decode HostNetwork's private JNI arrays. Scanned BSSIDs are consumed here.
use super::{Band, Scan, ScanSource, ScanStatus, physical_ap_count, valid_bssid};
use crate::cast_platform::WifiObservation;
use std::time::{Duration, Instant};

pub fn pacing_link(values: &[i64]) -> Option<(u32, u32)> {
    let &[freq, tx] = values else {
        return None;
    };
    band(freq)?;
    (tx > 0).then_some((freq as u32, u32::try_from(tx).ok()?))
}

fn band(mhz: i64) -> Option<Band> {
    match mhz {
        2400..=2500 => Some(Band::Ghz24),
        4900..=5924 => Some(Band::Ghz5),
        5925..=7125 => Some(Band::Ghz6),
        _ => None,
    }
}

fn bssid(raw: i64) -> Option<[u8; 6]> {
    if !(0..=0xffff_ffff_ffff).contains(&raw) {
        return None;
    }
    raw.to_be_bytes()[2..]
        .try_into()
        .ok()
        .filter(|mac| valid_bssid(*mac))
}

fn ap_count(radios: &[i64]) -> Option<u16> {
    let count = physical_ap_count(radios.iter().copied().filter_map(bssid));
    (count > 0).then_some(count)
}

pub fn observation(values: &[i64]) -> WifiObservation {
    let Some((&[mac, freq, rssi], radios)) = values.split_first_chunk::<3>() else {
        return WifiObservation::default();
    };
    let Some(current) = bssid(mac) else {
        return WifiObservation::default();
    };
    WifiObservation {
        bssid: Some(current),
        frequency_mhz: u32::try_from(freq).ok(),
        rssi_dbm: i32::try_from(rssi).ok(),
        same_ssid_ap_count: ap_count(radios),
    }
}

pub fn scan_result(values: &[i64], now: Instant) -> Scan {
    let (&[code, current], payload) = values.split_first_chunk::<2>().unwrap_or((&[-1; 2], &[]));
    let (rows, trailing) = payload.as_chunks::<4>();
    let code = if trailing.is_empty() { code } else { -1 };
    let samples = rows.iter().filter_map(|&[raw, mhz, rssi, age]| {
        if !(0..=60_000).contains(&age) {
            return None;
        }
        Some((bssid(raw)?, mhz, rssi, age))
    });
    let status = match code {
        0 if samples.clone().next().is_some() => ScanStatus::Ok,
        1 => ScanStatus::NeedsPermission,
        2 => ScanStatus::LocationOff,
        3 => ScanStatus::Throttled,
        4 => ScanStatus::Unsupported,
        _ => ScanStatus::Failed,
    };
    let has_facts = matches!(status, ScanStatus::Ok | ScanStatus::Throttled);
    let (strongest_band, age) = if has_facts {
        // Keep the first strongest observation on RSSI ties, as Android does.
        let strongest = samples
            .clone()
            .min_by_key(|(_, _, rssi, _)| std::cmp::Reverse(*rssi));
        let age = samples.clone().map(|(_, _, _, age)| age).min().unwrap_or(0);
        (strongest.and_then(|(_, mhz, _, _)| band(mhz)), age as u64)
    } else {
        (None, 0)
    };
    Scan {
        source: ScanSource::AndroidScan,
        status,
        ap_count: (status == ScanStatus::Ok)
            .then(|| physical_ap_count(samples.map(|(mac, _, _, _)| mac))),
        strongest_band,
        current_band: has_facts.then(|| band(current)).flatten(),
        observed_at: now.checked_sub(Duration::from_millis(age)).unwrap_or(now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_link_jni_tuple_never_accepts_scan_rows_or_invalid_rates() {
        assert_eq!(pacing_link(&[5240, 1253]), Some((5240, 1253)));
        for values in [
            &[][..],
            &[5240],
            &[5240, 0],
            &[5240, -1],
            &[i64::MAX, 200],
            &[5240, 1253, 1],
        ] {
            assert_eq!(pacing_link(values), None);
        }
    }
    fn scan_values(code: i64, rows: &[[i64; 4]]) -> Vec<i64> {
        let mut values = vec![code, 2412];
        values.extend_from_slice(rows.as_flattened());
        values
    }

    #[test]
    fn fresh_and_throttled_scans_keep_sample_age_but_only_fresh_counts_are_authoritative() {
        let now = Instant::now();
        for code in [0, 3] {
            let scan = scan_result(
                &scan_values(
                    code,
                    &[
                        [0x100102030400, 2412, -65, 1500],
                        [0x100102030500, 5925, -40, 1520],
                        [0x100102030600, 5200, -70, 1700],
                        [0x020000000000, 5200, -10, 0],
                        [0xffffffffffff, 5200, -5, 0],
                    ],
                ),
                now,
            );
            assert!(matches!(scan.source, ScanSource::AndroidScan));
            assert_eq!(
                scan.status,
                if code == 0 {
                    ScanStatus::Ok
                } else {
                    ScanStatus::Throttled
                }
            );
            assert_eq!(scan.ap_count, if code == 0 { Some(3) } else { None });
            assert!(matches!(scan.strongest_band, Some(Band::Ghz6)));
            assert!(matches!(scan.current_band, Some(Band::Ghz24)));
            assert_eq!(now - scan.observed_at, Duration::from_millis(1500));
        }
        assert!(matches!(band(5180), Some(Band::Ghz5)));
        assert!(band(-1).is_none());
    }

    #[test]
    fn active_and_cached_android_scans_count_physical_aps() {
        let radio24 = 0x100102030400;
        let radio5 = 0x1201020304f0;
        let other = 0x100102030500;
        for (radios, expected) in [
            (vec![radio24, radio5, 0x100102030407, 0x010000000001], 1),
            (vec![radio24, radio5, radio24, other, 0x020000000000], 2),
        ] {
            let rows: Vec<_> = radios.iter().map(|&mac| [mac, 5200, -50, 1500]).collect();
            let scan = scan_result(&scan_values(0, &rows), Instant::now());
            assert_eq!(scan.status, ScanStatus::Ok);
            assert_eq!(scan.ap_count, Some(expected));
            let cached = observation(&[&[radio24, 2412, -65][..], &radios].concat());
            assert_eq!(cached.same_ssid_ap_count, Some(expected));
            assert_eq!(cached.bssid, Some([0x10, 1, 2, 3, 4, 0]));
        }
        assert!(
            observation(&[radio24, 2412, -65])
                .same_ssid_ap_count
                .is_none()
        );
    }

    #[test]
    fn unavailable_denied_and_invalid_results_expose_no_wifi_facts() {
        let now = Instant::now();
        let invalid_macs = [
            -1,
            0,
            0x020000000000,
            0x010000000001,
            0xffffffffffff,
            1 << 48,
        ];
        let invalid_scan = scan_values(0, &invalid_macs.map(|mac| [mac, 5000, -30, 0]));
        for mac in invalid_macs {
            let cached = observation(&[mac, 2412, -65, 0x100102030400]);
            assert!(cached.bssid.is_none() && cached.same_ssid_ap_count.is_none());
        }
        for (input, status) in [
            (&[][..], ScanStatus::Failed),
            (&[0, 2400], ScanStatus::Failed),
            (&[0, 2400, 1, 5000, -30], ScanStatus::Failed),
            (&invalid_scan, ScanStatus::Failed),
            (&[0, 2400, 1, 5000, -30, 60_001], ScanStatus::Failed),
            (&[1, 2400, 1, 5000, -30, 0], ScanStatus::NeedsPermission),
            (&[2, 2400, 1, 5000, -30, 0], ScanStatus::LocationOff),
            (&[4, 2400, 1, 5000, -30, 0], ScanStatus::Unsupported),
            (&[5, 2400, 1, 5000, -30, 0], ScanStatus::Failed),
        ] {
            let scan = scan_result(input, now);
            assert_eq!(scan.status, status);
            assert_eq!(scan.ap_count, None);
            assert!(scan.strongest_band.is_none() && scan.current_band.is_none());
            assert_eq!(scan.observed_at, now);
        }
    }
}
