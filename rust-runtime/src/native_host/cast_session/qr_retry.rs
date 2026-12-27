// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One volatile, short-lived comparison after a KTV authorization refusal.
//! No raw credential, debug formatter, serialization or persistent identifier.
use super::*;
use crate::dlna::purek::{PureKErrorCode, Room, RoomKind};
use std::time::Instant;

const REPEAT_WINDOW: Duration = Duration::from_secs(30);

struct Failure {
    salt: [u8; 32],
    key: [u8; 16],
    network: u64,
    at: Instant,
}

#[derive(Default)]
pub(in crate::native_host) struct Retry {
    failure: Option<Failure>,
    next_relation: Option<&'static str>,
}

impl Retry {
    fn relation(&mut self, room: &Room, network: u64, now: Instant) -> &'static str {
        let Some(previous) = &self.failure else {
            return "unknown";
        };
        if room.kind() != RoomKind::Ktv
            || previous.network != network
            || now.saturating_duration_since(previous.at) >= REPEAT_WINDOW
        {
            self.failure = None;
            return "unknown";
        }
        if room.retry_key(&previous.salt) == previous.key {
            "same"
        } else {
            "different"
        }
    }

    pub(super) fn begin(&mut self, room: &Room, network: u64) -> &'static str {
        let relation = self.relation(room, network, Instant::now());
        self.next_relation.take().unwrap_or(relation)
    }

    pub(super) fn finish(&mut self, room: &Room, network: u64, error: Option<PureKErrorCode>) {
        self.failure = None;
        if room.kind() != RoomKind::Ktv
            || !matches!(
                error,
                Some(PureKErrorCode::AuthorizationRejected | PureKErrorCode::AuthorizationRequired)
            )
        {
            return;
        }
        let mut salt = [0; 32];
        if getrandom::fill(&mut salt).is_ok() {
            self.failure = Some(Failure {
                key: room.retry_key(&salt),
                salt,
                network,
                at: Instant::now(),
            });
        }
    }
}

impl State {
    // Called only after the Host or the particular assistance grant was checked.
    // An explicit re-check of an existing candidate after official approval
    // carries no new scan and deliberately bypasses this filter.
    pub(in crate::native_host) fn check_scan(
        &mut self,
        room: Option<&Room>,
        network: u64,
    ) -> Result<(), ApiError> {
        let Some(room) = room else {
            self.qr_retry = Retry::default();
            return Ok(());
        };
        let relation = self.qr_retry.relation(room, network, Instant::now());
        let blocked = relation == "same";
        if let Some(trace) = &self.trace {
            trace.pairing_rescan(relation, blocked);
        }
        if blocked {
            return Err(ApiError::new(
                409,
                "purek_qr_unchanged",
                "二维码可能还没刷新，请等房台的码变化后再扫",
            ));
        }
        self.qr_retry.failure = None;
        self.qr_retry.next_relation = Some(relation);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dlna::purek::sample_codes::{BILL, home, venue};
    #[test]
    fn home_code_never_suppressed() {
        let room = Room::parse(&home("10.1.2.3:80")).unwrap();
        let mut retry = Retry::default();
        retry.finish(&room, 1, Some(PureKErrorCode::AuthorizationRejected));
        assert!(
            retry.failure.is_none(),
            "a home code must never be suppressed"
        );
    }
    #[test]
    fn repeat_does_not_extend_window_or_survive_network_change() {
        let code = venue("10.1.2.3:80");
        let room = Room::parse(&code).unwrap();
        let next_bill = BILL.replacen('0', "f", 1);
        let other_bill = Room::parse(&code.replace(BILL, &next_bill)).unwrap();
        let mut retry = Retry::default();
        retry.finish(&room, 1, Some(PureKErrorCode::AuthorizationRequired));
        let now = retry.failure.as_ref().unwrap().at;
        assert_eq!(retry.relation(&other_bill, 1, now), "different");
        assert_eq!(
            retry.relation(&room, 1, now + Duration::from_millis(29_999)),
            "same"
        );
        assert_eq!(retry.relation(&room, 1, now + REPEAT_WINDOW), "unknown");
        retry.finish(&room, 1, Some(PureKErrorCode::AuthorizationRejected));
        assert_eq!(retry.relation(&room, 2, Instant::now()), "unknown");
        retry.finish(&room, 1, Some(PureKErrorCode::AuthorizationRejected));
        retry.finish(&room, 1, None);
        assert_eq!(retry.relation(&room, 1, Instant::now()), "unknown");
    }
}
