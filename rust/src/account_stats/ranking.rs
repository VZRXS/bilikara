// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::{Catalog, Row, Singer};

#[derive(Debug, PartialEq)]
pub struct SongRank<'a> {
    pub song: &'a str,
    pub count: usize,
    pub last_end_ms: u64,
    pub top_singer: Option<Singer<'a>>,
}

#[derive(Debug, PartialEq)]
pub struct SingerRank<'a> {
    pub singer: Singer<'a>,
    pub count: usize,
    pub distinct_songs: usize,
    pub favorite: &'a str,
    pub favorite_count: usize,
    pub share: f64,
}

#[derive(Debug, PartialEq)]
pub struct NightOwl<'a> {
    pub singer: Singer<'a>,
    pub song: &'a str,
    pub ended_ms: u64,
    pub local_minute: u16,
    pub night_minutes: u16,
    /// All late performances, including anonymous ones, as in the Host card.
    pub late_night_count: usize,
}

#[derive(Debug, PartialEq)]
pub struct TagRank<'a> {
    pub tag: &'a str,
    pub count: usize,
    pub distinct_songs: usize,
    pub covers: Vec<&'a str>,
    pub share: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagUnavailable {
    NoCatalog,
    LowCoverage,
}

/// Only rows with a valid end offset can contribute to local-time metrics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClockCoverage {
    #[default]
    Complete,
    Partial,
    MissingClock,
}

#[derive(Debug, Default, PartialEq)]
pub struct Rankings<'a> {
    pub plays: usize,
    pub distinct_songs: usize,
    pub distinct_singers: usize,
    pub unnamed_plays: usize,
    pub sessions: Option<usize>,
    /// A measured zero is distinct from missing_clock.
    pub nights: Option<usize>,
    pub nights_coverage: ClockCoverage,
    /// Anonymous performances count towards nights but cannot win this award.
    pub night_owl: Option<NightOwl<'a>>,
    pub night_owl_coverage: ClockCoverage,
    pub top_songs: Vec<SongRank<'a>>,
    pub karaoke_king: Vec<SingerRank<'a>>,
    pub top_tags: Vec<TagRank<'a>>,
    /// The plays that could have tags. Local videos never do.
    pub tag_plays: usize,
    pub tag_coverage: f64,
    /// LowCoverage projects as partial. NoCatalog projects as no_catalog.
    pub tag_unavailable: Option<TagUnavailable>,
}

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Copy, Clone)]
struct Count {
    n: usize,
    last: u64,
}
type Counts<'a> = BTreeMap<&'a str, Count>;

impl Count {
    fn add(&mut self, n: usize, end: u64) {
        self.n += n;
        self.last = self.last.max(end);
    }
}

fn ranked<'a>(counts: &Counts<'a>, limit: usize) -> Vec<(&'a str, Count)> {
    let mut items: Vec<_> = counts.iter().map(|(&k, &v)| (k, v)).collect();
    items.sort_unstable_by_key(|&(key, c)| (Reverse(c.n), Reverse(c.last), key));
    items.truncate(limit);
    items
}

pub(super) fn rank<'a>(
    rows: &[Row<'a>],
    account: bool,
    catalog: Option<&Catalog<'a>>,
) -> Rankings<'a> {
    let mut songs = Counts::new();
    let mut singers = Counts::new();
    let mut by_song = BTreeMap::<_, Counts>::new();
    let mut by_singer = BTreeMap::<_, Counts>::new();
    let mut labels = BTreeMap::new();
    let mut unnamed = 0;
    for row in rows {
        songs.entry(row.song).or_default().add(1, row.end);
        let Some(s) = row.singer else {
            unnamed += 1;
            continue;
        };
        singers.entry(s.id).or_default().add(1, row.end);
        by_song
            .entry(row.song)
            .or_default()
            .entry(s.id)
            .or_default()
            .add(1, row.end);
        by_singer
            .entry(s.id)
            .or_default()
            .entry(row.song)
            .or_default()
            .add(1, row.end);
        let name = (row.end, row.id, s.label);
        let latest = labels.entry(s.id).or_insert(name);
        *latest = (*latest).max(name);
    }
    let named = |id| Singer {
        id,
        label: labels[id].2,
    };
    let mut stats = Rankings {
        plays: rows.len(),
        distinct_songs: songs.len(),
        distinct_singers: singers.len(),
        unnamed_plays: unnamed,
        sessions: account.then(|| {
            rows.iter()
                .filter_map(|r| r.session)
                .collect::<BTreeSet<_>>()
                .len()
        }),
        ..Rankings::default()
    };
    for (song, c) in ranked(&songs, 5) {
        let top_singer = by_song
            .get(song)
            .and_then(|counts| ranked(counts, 1).first().map(|&(id, _)| named(id)));
        stats.top_songs.push(SongRank {
            song,
            count: c.n,
            last_end_ms: c.last,
            top_singer,
        });
    }
    for (id, c) in ranked(&singers, 5) {
        let favorites = &by_singer[id];
        let (favorite, hits) = ranked(favorites, 1)[0];
        stats.karaoke_king.push(SingerRank {
            singer: named(id),
            count: c.n,
            distinct_songs: favorites.len(),
            favorite,
            favorite_count: hits.n,
            share: c.n as f64 / rows.len() as f64,
        });
    }
    night_metrics(rows, &mut stats, named);
    tag_metrics(&songs, catalog, &mut stats);
    stats
}

fn night_metrics<'a>(
    rows: &[Row<'a>],
    stats: &mut Rankings<'a>,
    named: impl Fn(&'a str) -> Singer<'a>,
) {
    let mut dates = BTreeSet::new();
    let mut late = BTreeMap::<_, usize>::new();
    let mut total = 0;
    let mut candidates = Vec::new();
    let mut missing = 0;
    for row in rows {
        let Some(offset) = row.offset.filter(|n| (-840..=840).contains(n)) else {
            missing += 1;
            continue;
        };
        let local = (row.end / 60_000) as i64 + i64::from(offset);
        let minute = local.rem_euclid(1440) as u16;
        if minute < 300 {
            dates.insert(local.div_euclid(1440));
            total += 1;
            if let Some(s) = row.singer {
                *late.entry(s.id).or_default() += 1;
            }
        }
        if let Some(s) = row.singer {
            candidates.push((s.id, row, minute, (minute + 1140) % 1440));
        }
    }
    if missing > 0 {
        if missing == rows.len() {
            stats.nights_coverage = ClockCoverage::MissingClock;
            stats.night_owl_coverage = ClockCoverage::MissingClock;
            return;
        }
        stats.nights_coverage = ClockCoverage::Partial;
        // The award also displays the late count, including anonymous plays.
        if stats.distinct_singers > 0 {
            stats.night_owl_coverage = if candidates.is_empty() {
                ClockCoverage::MissingClock
            } else {
                ClockCoverage::Partial
            };
        }
    }
    stats.nights = Some(dates.len());
    stats.night_owl = candidates
        .into_iter()
        .max_by_key(|&(id, row, _, night)| {
            (
                night,
                late.get(id).copied().unwrap_or(0),
                row.end,
                Reverse(id),
                Reverse(row.id),
            )
        })
        .map(|(id, row, local_minute, night_minutes)| NightOwl {
            singer: named(id),
            song: row.song,
            ended_ms: row.end,
            local_minute,
            night_minutes,
            late_night_count: total,
        });
}

fn tag_metrics<'a>(songs: &Counts<'a>, catalog: Option<&Catalog<'a>>, stats: &mut Rankings<'a>) {
    let Some(catalog) = catalog else {
        stats.tag_unavailable = Some(TagUnavailable::NoCatalog);
        return;
    };
    let mut totals = Counts::new();
    let mut by_tag = BTreeMap::<_, Counts>::new();
    let mut covered = 0;
    let mut eligible = 0;
    for (&song, &hits) in songs {
        if crate::media_source::is_local_key(song) {
            continue;
        }
        eligible += hits.n;
        let Some(tags) = catalog.get(song) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        for tag in tags.iter().map(|t| t.trim()) {
            if tag.is_empty() || tag == "音乐" || !seen.insert(tag) {
                continue;
            }
            totals.entry(tag).or_default().add(hits.n, hits.last);
            by_tag.entry(tag).or_default().insert(song, hits);
        }
        if !seen.is_empty() {
            covered += hits.n;
        }
    }
    stats.tag_plays = eligible;
    stats.tag_coverage = covered as f64 / eligible.max(1) as f64;
    if stats.tag_coverage < 0.5 {
        stats.tag_unavailable = Some(TagUnavailable::LowCoverage);
        return;
    }
    for (tag, c) in ranked(&totals, 5) {
        let tracks = &by_tag[tag];
        stats.top_tags.push(TagRank {
            tag,
            count: c.n,
            distinct_songs: tracks.len(),
            covers: ranked(tracks, 3).into_iter().map(|(k, _)| k).collect(),
            share: c.n as f64 / eligible.max(1) as f64,
        });
    }
}
