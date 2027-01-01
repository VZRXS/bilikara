// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Scope changes ride the existing commit notification. Neither progress
//! reports nor snapshot reads should walk the account window.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(crate) struct Revisions {
    session: u64,
    network_session: u64,
    archived_local: std::sync::OnceLock<bool>,
    account: u64,
    legacy: u64,
}

impl AppState {
    pub(in crate::app_state) fn observe_stats(&mut self, next: &AppStateData) {
        if let Some(current) = &self.data {
            // Archives change only when the session changes. Do not scan
            // the entire device history on every LAN snapshot.
            if current.session_generation != next.session_generation {
                self.native_session.stats_revisions.archived_local.take();
            }
            let before = &current.user_sync;
            let after = &next.user_sync;
            if before.active != after.active
                || before.status != after.status
                || after.active.as_ref().is_some_and(|uid| {
                    before.history_sync.get(uid) != after.history_sync.get(uid)
                        || !same_mirror(before.accounts.get(uid), after.accounts.get(uid))
                })
            {
                self.native_session.stats_revisions.legacy += 1;
            }
        }
        if let (Some(old), Some(new)) = (
            self.data.as_ref().and_then(|d| d.stats_v2.as_ref()),
            next.stats_v2.as_ref(),
        ) {
            self.native_session
                .stats_revisions
                .observe(old, new, next.user_sync.active.as_deref());
        }
    }
    pub(crate) fn stats_mirror_revision(&self) -> u64 {
        self.native_session.stats_revisions.legacy
    }

    // Match the device sheet's row comparison, before the snapshot is cut
    // to the rating window. A grant also changes the report if only a past
    // session contains local plays. No local record affects the closed mark.
    pub(in crate::app_state) fn played_stats_revision(&self, include_local: bool) -> String {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut mark = DefaultHasher::new();
        self.native_session.state_epoch.hash(&mut mark);
        if let Some(data) = &self.data {
            // A saved session with the current file name is excluded from
            // device totals but still listed as a separate export choice.
            let archived = include_local
                && *self
                    .native_session
                    .stats_revisions
                    .archived_local
                    .get_or_init(|| {
                        data.session_archives.iter().any(|a| {
                            a.items
                                .iter()
                                .any(|p| p.media_source.as_ref().is_some_and(MediaSource::is_local))
                        })
                    });
            archived.hash(&mut mark);
            for play in &data.session_played {
                if include_local
                    || !play
                        .media_source
                        .as_ref()
                        .is_some_and(MediaSource::is_local)
                {
                    play.item_id.hash(&mut mark);
                    play.threshold_reached.hash(&mut mark);
                }
            }
        }
        format!("{:016x}", mark.finish())
    }
}

// The mirror sorts by recent requests. Rankings only show names with plays.
// Compare the small (<=30) ID maps first so a reorder does not need a
// second walk through the 10k-song window.
fn same_played_names(a: &user_sync::Rows, b: &user_sync::Rows) -> bool {
    fn names(rows: &user_sync::Rows) -> BTreeMap<&str, &str> {
        rows.singers
            .iter()
            .map(|s| (s.singer_id.as_str(), s.display_name.as_str()))
            .collect()
    }
    let before = names(a);
    let after = names(b);
    before == after
        || a.songs.iter().all(|play| {
            let id = play.singer_id.as_str();
            before.get(id) == after.get(id)
        })
}

fn same_mirror(a: Option<&Arc<user_sync::Account>>, b: Option<&Arc<user_sync::Account>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            Arc::ptr_eq(a, b)
                || (a.pending_delete == b.pending_delete
                    && a.disabled == b.disabled
                    && a.needs_pull == b.needs_pull
                    && a.pending_songs().eq(b.pending_songs())
                    && a.view.songs == b.view.songs
                    && same_played_names(&a.view, &b.view))
        }
        _ => false,
    }
}

impl Revisions {
    pub(in crate::app_state) fn history(&self, host: &str, generation: u64) -> String {
        token(host, "account-history", generation, self.legacy)
    }
    fn observe(&mut self, old: &Store, new: &Store, uid: Option<&str>) {
        if !Arc::ptr_eq(&old.room, &new.room) && !old.room.same_results(&new.room, true) {
            self.session += 1;
            if !old.room.same_results(&new.room, false) {
                self.network_session += 1;
            }
        }
        let Some(uid) = uid else { return };
        match (old.accounts.get(uid), new.accounts.get(uid)) {
            (None, None) => {}
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) || a.same_results(b) => {}
            _ => self.account += 1,
        }
    }

    pub(super) fn session(&self, host: &str, generation: u64, include_local: bool) -> String {
        let revision = if include_local {
            self.session
        } else {
            self.network_session
        };
        token(host, "session", generation, revision)
    }
    pub(super) fn account(&self, host: &str, generation: u64, local: bool) -> String {
        if local {
            return token(
                host,
                &format!("host-account/{}", self.legacy),
                generation,
                self.account,
            );
        }
        token(host, "account", generation, self.account)
    }
}

fn token(host: &str, scope: &str, generation: u64, revision: u64) -> String {
    // Host epoch is random on restart. Never put a UID, timestamp, song
    // count or stable account identifier into either scope token.
    let bytes = Sha256::digest(format!(
        "stats/display/{host}/{scope}/{generation}/{revision}"
    ));
    format!(
        "{:032x}",
        u128::from_be_bytes(bytes[..16].try_into().unwrap())
    )
}

impl Room {
    fn results(&self, include_local: bool) -> impl Iterator<Item = (&str, bool, Option<u64>)> {
        self.rows
            .values()
            .filter(|r| r.qualified || r.ended_ms.is_some())
            .filter(move |r| include_local || !bilikara_rust::media_source::is_local_key(&r.key))
            .map(|r| (r.event_id.as_str(), r.qualified, r.ended_ms))
    }
    fn same_results(&self, new: &Self, include_local: bool) -> bool {
        self.session_id == new.session_id
            && self.partial_since_upgrade == new.partial_since_upgrade
            && self.results(include_local).eq(new.results(include_local))
    }
}

impl Account {
    // Event IDs identify immutable plays. Sealing or retrying changes the
    // envelope, not the set of pending performances shown by the panel.
    fn pending_ids(&self) -> BTreeSet<&str> {
        self.unsent().map(|e| e.event_id.as_str()).collect()
    }

    fn labels(profiles: &BTreeMap<String, Profile>) -> impl Iterator<Item = (&String, &String)> {
        profiles.iter().map(|(id, p)| (id, &p.display_name))
    }
    fn same_results(&self, new: &Self) -> bool {
        self.epoch == new.epoch
            && self.readable() == new.readable()
            && self.offline() == new.offline()
            && self.confirmed_plays == new.confirmed_plays
            && self.totals == new.totals
            && self.cut == new.cut
            && self.hidden_events == new.hidden_events
            && Self::labels(&self.profiles).eq(Self::labels(&new.profiles))
            && (Arc::ptr_eq(&self.confirmed, &new.confirmed) || self.confirmed == new.confirmed)
            && self.awaiting_pull == new.awaiting_pull
            && ((self.draft == new.draft && self.sealed == new.sealed)
                || self.pending_ids() == new.pending_ids())
    }
}
