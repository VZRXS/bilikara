// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Adapt the durable UID partition to the pure statistics policy. No HTTP,
//! transport, or viewer authorization belongs here.
use super::*;
use bilikara_rust::account_stats as policy;

fn positive(rev: &str) -> Option<u64> {
    rev.parse().ok().filter(|n| *n > 0)
}

impl Store {
    // Call only after authorizing the active UID. Label rows from the stored
    // partition key itself.
    pub(crate) fn policy_input(&self, uid: &str) -> Option<policy::Account<'_>> {
        let (key, account) = self.accounts.get_key_value(uid)?;
        account.project(key)
    }
}

impl Account {
    pub(crate) fn project<'a>(&'a self, uid: &'a str) -> Option<policy::Account<'a>> {
        let epoch = positive(self.epoch.as_deref()?)?;
        let mut input = policy::Account {
            uid,
            epoch,
            confirmed_plays: self.confirmed_plays,
            cut: self.cut.as_ref().map(|(ms, id)| (*ms, id.as_str())),
            hidden_events: self.hidden_events.iter().map(String::as_str).collect(),
            ..Default::default()
        };
        for (id, p) in &self.profiles {
            input.profiles.insert(
                id,
                policy::Profile {
                    label: &p.display_name,
                    confirmed_plays: self.totals.get(id).copied().unwrap_or(0),
                },
            );
        }
        let mut add = |source, e: &'a Event| {
            input.rows.push((
                source,
                policy::AccountRow {
                    play: policy::Play {
                        event_id: &e.event_id,
                        session_id: &e.session_id,
                        started_ms: e.started_ms,
                        ended_ms: Some(e.ended_ms),
                        qualified: e.qualified,
                        end_offset_min: e.end_offset_min,
                        bvid: &e.bvid,
                        page: e.page,
                    },
                    uid,
                    singer_id: &e.singer_id,
                    tzid: e.tzid.as_deref(),
                    partial_session: e.partial_session,
                },
            ));
        };
        for event in self.confirmed.values() {
            add(policy::Source::Confirmed, event);
        }
        for event in self.draft.values() {
            add(policy::Source::Draft(epoch), event);
        }
        for batch in &self.sealed {
            let source = policy::Source::Sealed(positive(&batch.epoch)?);
            batch.events.iter().for_each(|e| add(source, e));
        }
        for batch in &self.awaiting_pull {
            let source = policy::Source::AwaitingPull(positive(&batch.epoch)?);
            batch.events.iter().for_each(|e| add(source, e));
        }
        Some(input)
    }
}
