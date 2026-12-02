//! Decode the primitive, identifier-free result returned by HostNetwork.detect.
use bilikara_runtime::network_platform::{Band, Scan, ScanSource, ScanStatus};
use std::time::{Duration, Instant};

fn band(mhz: i64) -> Option<Band> {
    match mhz {
        2400..=2500 => Some(Band::Ghz24),
        4900..=5924 => Some(Band::Ghz5),
        5925..=7125 => Some(Band::Ghz6),
        _ => None,
    }
}

pub(super) fn scan_result(values: Option<[i64; 5]>, now: Instant) -> Scan {
    let [code, count, strongest, current, age] = values.unwrap_or([-1; 5]);
    let status = match code {
        0 if (1..=u16::MAX as i64).contains(&count) && (0..=60_000).contains(&age) => {
            ScanStatus::Ok
        }
        1 => ScanStatus::NeedsPermission,
        2 => ScanStatus::LocationOff,
        3 => ScanStatus::Throttled,
        4 => ScanStatus::Unsupported,
        _ => ScanStatus::Failed,
    };
    let has_facts = matches!(status, ScanStatus::Ok | ScanStatus::Throttled);
    let age = if has_facts {
        age.clamp(0, 60_000) as u64
    } else {
        0
    };
    Scan {
        source: ScanSource::AndroidScan,
        status,
        ap_count: (status == ScanStatus::Ok).then_some(count as u16),
        strongest_band: has_facts.then(|| band(strongest)).flatten(),
        current_band: has_facts.then(|| band(current)).flatten(),
        observed_at: now.checked_sub(Duration::from_millis(age)).unwrap_or(now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_and_throttled_scans_keep_sample_age_but_only_fresh_counts_are_authoritative() {
        let now = Instant::now();
        for code in [0, 3] {
            let scan = scan_result(Some([code, 3, 5925, 2412, 1500]), now);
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
    fn unavailable_denied_and_invalid_results_expose_no_wifi_facts() {
        let now = Instant::now();
        for (input, status) in [
            (None, ScanStatus::Failed),
            (Some([0, -1, 5000, 2400, 0]), ScanStatus::Failed),
            (Some([0, 2, 5000, 2400, 60_001]), ScanStatus::Failed),
            (Some([1, 2, 5000, 2400, 0]), ScanStatus::NeedsPermission),
            (Some([2, 2, 5000, 2400, 0]), ScanStatus::LocationOff),
            (Some([4, 2, 5000, 2400, 0]), ScanStatus::Unsupported),
            (Some([5, 2, 5000, 2400, 0]), ScanStatus::Failed),
        ] {
            let scan = scan_result(input, now);
            assert_eq!(scan.status, status);
            assert_eq!(scan.ap_count, None);
            assert!(scan.strongest_band.is_none() && scan.current_band.is_none());
            assert_eq!(scan.observed_at, now);
        }
    }
}
