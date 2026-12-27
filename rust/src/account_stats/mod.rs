// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Stats v2 policy. Inputs are validated, immutable projections of one Host snapshot.
//! No wire types. Keys in results are private joins for the caller, never public handles.
mod access;
mod idle;
mod ranking;

pub use access::*;
pub use idle::*;
pub use ranking::*;

use std::collections::{BTreeMap, BTreeSet};

pub const DETAIL_LIMIT: usize = 10_000;
pub const MONTH_MS: u64 = 30 * 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    All,
    Last30Days,
}

/// Only v2 playback starts have an ID. Keep the original start and final end clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Play<'a> {
    pub event_id: &'a str,
    pub session_id: &'a str,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub qualified: bool,
    pub end_offset_min: Option<i16>,
    pub bvid: &'a str,
    pub page: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Singer<'a> {
    pub id: &'a str,
    pub label: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionRow<'a> {
    pub play: Play<'a>,
    pub member: Option<Singer<'a>>,
    /// When BV is absent supply a stable, non-BV local song key.
    pub fallback_key: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountRow<'a> {
    pub play: Play<'a>,
    pub uid: &'a str,
    pub singer_id: &'a str,
    pub tzid: Option<&'a str>,
    pub partial_session: bool,
}

/// Confirmed rows belong to the current snapshot, including survivors of an erase.
/// Only pending writes carry the deletion epoch frozen at their creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Confirmed,
    AwaitingPull(u64),
    Sealed(u64),
    Draft(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile<'a> {
    pub label: &'a str,
    pub confirmed_plays: u64,
}

/// Host-only v1 mirror. No session or start time can be inferred.
#[derive(Debug, Clone, Copy)]
pub struct LegacyPlay<'a> {
    pub uid: &'a str,
    pub event_id: &'a str,
    pub singer_id: &'a str,
    pub bvid: &'a str,
    pub ended_ms: u64,
    pub offset_min: Option<i16>,
}

/// Absolute totals, profiles and deletion fences must come from the same UID.
#[derive(Debug, Default)]
pub struct Account<'a> {
    pub uid: &'a str,
    pub epoch: u64,
    pub profiles: BTreeMap<&'a str, Profile<'a>>,
    pub hidden_events: BTreeSet<&'a str>,
    /// Monotone inclusive eviction watermark from the server, including the ID tie break.
    pub cut: Option<(u64, &'a str)>,
    pub confirmed_plays: u64,
    pub rows: Vec<(Source, AccountRow<'a>)>,
    pub legacy: Vec<LegacyPlay<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub enum Scope<'snapshot, 'a> {
    Session {
        session_id: &'a str,
        rows: &'snapshot [SessionRow<'a>],
        partial: bool,
    },
    Account {
        snapshot: &'snapshot Account<'a>,
        period: Period,
        singer_id: Option<&'a str>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    InvalidSession,
    InvalidUid,
    UnknownSinger,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub trimmed: bool,
    pub partial_30d: bool,
    pub partial_since_upgrade: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncCounts {
    /// Distinct eligible drafts and sealed plays for the selected profile, all dates.
    pub pending: usize,
    pub confirmed_plays: u64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Summary<'a> {
    pub legacy_plays: usize,
    pub legacy_in_range: usize,
    pub legacy_singers: BTreeSet<&'a str>,
    pub stats: Rankings<'a>,
    pub sync: Option<SyncCounts>,
    pub coverage: Coverage,
    pub from_ms: Option<u64>,
    /// Recompute at this instant, including the first ms outside the inclusive range.
    pub next_change_ms: Option<u64>,
    /// Private diagnostics. Do not publish event IDs to viewers.
    pub conflicts: BTreeSet<&'a str>,
    pub clock_errors: BTreeSet<&'a str>,
}

/// BV -> distinct or repeated tag labels. None means no catalog.
pub type Catalog<'a> = BTreeMap<&'a str, Vec<&'a str>>;

/// Compare exact positions without multiplying two possibly large integers.
pub fn reached_half(position_ms: u64, duration_ms: u64) -> bool {
    duration_ms != 0 && position_ms >= duration_ms.div_ceil(2)
}

struct Row<'a> {
    id: &'a str,
    session: Option<&'a str>,
    song: &'a str,
    end: u64,
    offset: Option<i16>,
    singer: Option<Singer<'a>>,
    partial: bool,
}

impl<'a> Summary<'a> {
    fn schedule(&mut self, at: u64) {
        self.next_change_ms = Some(self.next_change_ms.map_or(at, |old| old.min(at)));
    }

    fn expiry(&mut self, end: u64) {
        if let Some(at) = end.checked_add(MONTH_MS + 1) {
            self.schedule(at);
        }
    }

    fn completed(&mut self, play: Play<'a>, now: u64) -> Option<u64> {
        let end = play.ended_ms?;
        if !play.qualified || play.event_id.is_empty() || play.session_id.is_empty() {
            return None;
        }
        if end < play.started_ms {
            self.clock_errors.insert(play.event_id);
            return None;
        }
        if end > now {
            self.schedule(end);
            return None;
        }
        Some(end)
    }

    fn room(
        &mut self,
        session: &'a str,
        rows: &[SessionRow<'a>],
        now: u64,
    ) -> Result<Vec<Row<'a>>, InputError> {
        if session.is_empty() {
            return Err(InputError::InvalidSession);
        }
        let mut unique = BTreeMap::new();
        for r in rows.iter().filter(|r| r.play.session_id == session) {
            let p = r.play;
            let Some(end) = self.completed(p, now) else {
                continue;
            };
            if let Some((previous, _)) = unique.insert(p.event_id, (r, end)) {
                if previous != r {
                    self.conflicts.insert(p.event_id);
                }
            }
        }
        Ok(unique
            .into_iter()
            .filter(|(id, _)| !self.conflicts.contains(id))
            .map(|(id, (r, end))| Row {
                id,
                session: Some(session),
                end,
                song: if r.play.bvid.is_empty() {
                    r.fallback_key
                } else {
                    r.play.bvid
                },
                offset: r.play.end_offset_min,
                singer: r.member.filter(|s| !s.id.is_empty()),
                partial: false,
            })
            .collect())
    }

    fn account_rows(
        &mut self,
        a: &Account<'a>,
        period: Period,
        filter: Option<&str>,
        now: u64,
    ) -> Result<Vec<Row<'a>>, InputError> {
        if !valid_uid(a.uid) {
            return Err(InputError::InvalidUid);
        }
        let confirmed_plays = match filter {
            None => a.confirmed_plays,
            Some(id) => {
                a.profiles
                    .get(id)
                    .ok_or(InputError::UnknownSinger)?
                    .confirmed_plays
            }
        };
        let mut sync = SyncCounts {
            confirmed_plays,
            pending: 0,
        };
        let mut eligible: Vec<_> = a
            .rows
            .iter()
            .filter(|(source, r)| a.admits(*source, r))
            .collect();
        eligible.sort_unstable_by_key(|(_, r)| r.play.event_id);
        let mut rows = Vec::new();
        for group in eligible.chunk_by(|a, b| a.1.play.event_id == b.1.play.event_id) {
            let Some((source, r)) = self.resolve(group) else {
                continue;
            };
            let p = r.play;
            let Some(end) = self.completed(p, now) else {
                continue;
            };
            // Backlog and lifetime are independent of the detail window.
            if matches!(source, Source::Draft(_) | Source::Sealed(_))
                && filter.is_none_or(|id| id == r.singer_id)
            {
                sync.pending += 1;
            }
            if a.cut.is_some_and(|cut| (end, p.event_id) <= cut) {
                continue;
            }
            let singer = Singer {
                id: r.singer_id,
                label: a.profiles[r.singer_id].label,
            };
            rows.push(Row {
                id: p.event_id,
                session: Some(p.session_id),
                song: p.bvid,
                end,
                offset: p.end_offset_min,
                singer: Some(singer),
                partial: r.partial_session,
            });
        }
        if !a.legacy.is_empty() {
            // v2 owns an event even if hidden or outside its detail window.
            let mut seen: BTreeSet<_> = a
                .rows
                .iter()
                .filter(|(_, r)| r.uid == a.uid)
                .map(|(_, r)| r.play.event_id)
                .chain(a.hidden_events.iter().copied())
                .collect();
            for old in &a.legacy {
                if old.uid != a.uid || old.event_id.is_empty() || !seen.insert(old.event_id) {
                    continue;
                }
                let Some(profile) = a.profiles.get(old.singer_id) else {
                    continue;
                };
                if old.ended_ms > now {
                    self.schedule(old.ended_ms);
                    continue;
                }
                self.legacy_singers.insert(old.singer_id);
                if filter.is_none_or(|id| id == old.singer_id) {
                    self.legacy_plays += 1;
                }
                rows.push(Row {
                    id: old.event_id,
                    session: None,
                    song: old.bvid,
                    end: old.ended_ms,
                    offset: old.offset_min,
                    singer: Some(Singer {
                        id: old.singer_id,
                        label: profile.label,
                    }),
                    partial: false,
                });
            }
            sync.confirmed_plays = sync
                .confirmed_plays
                .saturating_add(self.legacy_plays as u64);
        }
        self.sync = Some(sync);

        // A singer or time filter cannot bring back an evicted event.
        rows.sort_unstable_by_key(|r| std::cmp::Reverse((r.end, r.id)));
        let cut = rows.get(DETAIL_LIMIT).map(|r| (r.end, r.id)).max(a.cut);
        rows.truncate(DETAIL_LIMIT);
        let lower = now.saturating_sub(MONTH_MS);
        self.coverage.trimmed = cut.is_some();
        if let Some((end, _)) = cut.filter(|&(end, _)| end >= lower) {
            self.coverage.partial_30d = true;
            self.expiry(end);
        }
        rows.retain(|r| filter.is_none_or(|id| r.singer.is_some_and(|s| s.id == id)));
        if period == Period::Last30Days {
            self.from_ms = Some(lower);
            rows.retain(|r| r.end >= lower);
            if let Some(last) = rows.last() {
                self.expiry(last.end);
            }
        }
        self.coverage.partial_since_upgrade = rows.iter().any(|r| r.partial);
        self.legacy_in_range = rows.iter().filter(|r| r.session.is_none()).count();
        Ok(rows)
    }

    // Exact duplicates collapse across all queue states. Never elect an arbitrary
    // pending winner in a collision or overwrite a row from the confirmed snapshot.
    fn resolve(&mut self, group: &[&(Source, AccountRow<'a>)]) -> Option<(Source, AccountRow<'a>)> {
        let &(source, row) = group.iter().copied().min_by_key(|(s, _)| match s {
            Source::Confirmed => 0,
            Source::AwaitingPull(_) => 1,
            Source::Sealed(_) => 2,
            Source::Draft(_) => 3,
        })?;
        for &&(other, r) in group {
            if r != row {
                self.conflicts.insert(row.play.event_id);
                if source != Source::Confirmed || other == Source::Confirmed {
                    return None;
                }
            }
        }
        Some((source, row))
    }
}

pub fn valid_uid(uid: &str) -> bool {
    (1..=20).contains(&uid.len())
        && !uid.starts_with('0')
        && uid.bytes().all(|c| c.is_ascii_digit())
}

impl Account<'_> {
    fn admits(&self, source: Source, r: &AccountRow<'_>) -> bool {
        let current = match source {
            Source::Confirmed => true,
            Source::AwaitingPull(e) | Source::Sealed(e) | Source::Draft(e) => e == self.epoch,
        };
        let p = r.play;
        current
            && self.uid == r.uid
            && !self.hidden_events.contains(p.event_id)
            && !r.singer_id.is_empty()
            && self.profiles.contains_key(r.singer_id)
            && p.qualified
            && p.ended_ms.is_some()
            && !p.session_id.is_empty()
            && !p.event_id.is_empty()
            && (1..=10_000).contains(&p.page)
            && p.bvid.len() == 12
            && p.bvid.starts_with("BV")
            && p.bvid.bytes().all(|b| b.is_ascii_alphanumeric())
    }
}

/// The caller must authorize access before passing any private input to this function.
/// now_ms is UTC Unix time, independent of the monotonic idle timer.
pub fn summarize<'a>(
    scope: Scope<'_, 'a>,
    now_ms: u64,
    catalog: Option<&Catalog<'a>>,
) -> Result<Summary<'a>, InputError> {
    let mut summary = Summary::default();
    let rows = match scope {
        Scope::Session {
            session_id,
            rows,
            partial,
        } => {
            summary.coverage.partial_since_upgrade = partial;
            summary.room(session_id, rows, now_ms)?
        }
        Scope::Account {
            snapshot,
            period,
            singer_id,
        } => summary.account_rows(snapshot, period, singer_id, now_ms)?,
    };
    if summary.from_ms.is_none() {
        summary.from_ms = rows.iter().map(|r| r.end).min();
    }
    summary.stats = ranking::rank(&rows, summary.sync.is_some(), catalog);
    if summary.legacy_in_range > 0 && summary.legacy_in_range == rows.len() {
        summary.stats.sessions = None;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests;
