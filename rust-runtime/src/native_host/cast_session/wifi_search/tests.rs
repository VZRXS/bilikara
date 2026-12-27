// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use std::cell::RefCell;

const HOME: [u8; 6] = [8; 6];
type ProgressEvent = (String, usize, usize, Option<String>);
struct Fake {
    now: Instant,
    entered: Vec<[u8; 6]>,
    events: RefCell<Vec<ProgressEvent>>,
    find_at: usize,
    cancel_at: usize,
    fail_restore: bool,
    elapsed: Duration,
}
impl Default for Fake {
    fn default() -> Self {
        Self {
            now: Instant::now(),
            entered: Vec::new(),
            events: Default::default(),
            find_at: 0,
            cancel_at: 0,
            fail_restore: false,
            elapsed: Duration::ZERO,
        }
    }
}
impl Search for Fake {
    fn now(&self) -> Instant {
        self.now
    }
    fn progress(
        &self,
        phase: &str,
        attempt: usize,
        total: usize,
        result: Option<&str>,
        _: Option<SwitchError>,
    ) {
        self.events
            .borrow_mut()
            .push((phase.into(), attempt, total, result.map(str::to_owned)));
    }
    fn connect(
        &mut self,
        bssid: [u8; 6],
        deadline: Instant,
        cancel: &CancellationToken,
    ) -> Result<(), SwitchError> {
        assert!(!cancel.is_cancelled());
        self.entered.push(bssid);
        self.now = (self.now + self.elapsed).min(deadline);
        if bssid == HOME && self.fail_restore {
            Err(SwitchError::Failed)
        } else {
            Ok(())
        }
    }
    async fn find(&mut self, deadline: Instant, cancel: &CancellationToken) -> bool {
        self.now = (self.now + self.elapsed).min(deadline);
        if self.entered.len() == self.cancel_at {
            cancel.cancel();
        }
        self.entered.len() == self.find_at
    }
}

#[tokio::test]
async fn switch_stops_on_discovery_restores_on_exhaustion_and_cancellation_and_bounds_all_work() {
    let aps = [[2; 6], [4; 6], [6; 6], [10; 6]];
    for (find_at, cancel_at, fail_restore, expected, result) in [
        (2, 0, false, vec![aps[0], aps[1]], "found"),
        (
            0,
            0,
            false,
            vec![aps[0], aps[1], aps[2], aps[3], HOME],
            "restored",
        ),
        (0, 1, false, vec![aps[0], HOME], "cancelled"),
        (0, 1, true, vec![aps[0], HOME], "restore_failed"),
    ] {
        let mut fake = Fake {
            find_at,
            cancel_at,
            fail_restore,
            ..Default::default()
        };
        let end = fake.now + SEARCH_BUDGET;
        run(&mut fake, HOME, &aps, end, &CancellationToken::new()).await;
        assert_eq!(fake.entered, expected);
        let events = fake.events.into_inner();
        assert_eq!(events.last().unwrap().3.as_deref(), Some(result));
        assert_eq!(events.first().unwrap().1, 1);
        assert!(
            events
                .iter()
                .all(|(_, attempt, total, _)| *attempt <= 4 && *total == 4)
        );
    }
    let mut fake = Fake {
        elapsed: SEARCH_BUDGET,
        ..Default::default()
    };
    let end = fake.now + SEARCH_BUDGET;
    run(&mut fake, HOME, &aps, end, &CancellationToken::new()).await;
    assert_eq!(fake.entered, [aps[0], HOME]);
    assert!(fake.now <= end);
}

#[test]
fn dual_band_and_virtual_bssids_count_once_and_select_only_the_strongest_other_radio() {
    let home_24 = [0x10, 1, 2, 3, 4, 0];
    let home_5 = [0x12, 1, 2, 3, 4, 0xf0];
    let home_virtual = [0x10, 1, 2, 3, 4, 7];
    let other_24 = [0x10, 1, 2, 3, 5, 0];
    let other_5 = [0x12, 1, 2, 3, 5, 9];
    assert_eq!(
        network_platform::physical_ap_count([home_24, home_5, home_virtual]),
        1
    );
    assert_eq!(
        network_platform::physical_ap_count([home_24, home_5, other_5, other_24]),
        2
    );
    let radios = [
        (home_24, -50),
        (home_virtual, -42),
        (home_5, -28),
        (other_24, -80),
        (other_5, -61),
    ];
    let entries = |rows: &[([u8; 6], i32)]| {
        rows.iter()
            .map(|&(bssid, rssi_dbm)| Candidate { bssid, rssi_dbm })
            .collect()
    };
    assert!(candidates(entries(&radios[..3]), home_24).is_empty());
    assert_eq!(candidates(entries(&radios), home_24), [other_5]);
}

#[test]
fn classify_discovery_and_rank_only_distinct_alternative_aps() {
    for (cancelled, ok, renderer, gated, expected) in [
        (false, true, false, false, "empty"),
        (false, true, true, true, "found"),
        (false, true, false, true, "gated_only"),
        (false, false, false, false, "failed"),
        (true, true, true, false, "cancelled"),
    ] {
        assert_eq!(outcome(cancelled, ok, renderer, gated), expected);
    }
    let aps = vec![
        (8, -10),
        (2, -40),
        (4, -80),
        (2, -20),
        (3, -42),
        (5, -43),
        (6, -44),
    ]
    .into_iter()
    .map(|(b, rssi_dbm)| Candidate {
        bssid: [b; 6],
        rssi_dbm,
    })
    .collect();
    assert_eq!(candidates(aps, HOME), [[2; 6], [3; 6], [5; 6], [6; 6]]);
    let mut state = State {
        discovery_outcome: Some("failed"),
        ..Default::default()
    };
    state.update_discovery_hint(Some(2));
    assert_eq!(state.discovery_hint, Some("same_ssid_multi_ap"));
    state.update_discovery_hint(None);
    assert_eq!(state.discovery_hint, Some("generic"));
    state.discovery_outcome = Some("gated_only");
    state.update_discovery_hint(Some(4));
    assert_eq!(state.discovery_hint, None);
}
