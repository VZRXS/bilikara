// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Read-only device play statistics. The caller supplies time, UTC offsets and catalog facts.
use serde::Serialize;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) const MONTH: f64 = 30.0 * 86_400.0;

#[derive(Default, Clone)]
pub(crate) struct Event {
    pub session: usize,
    pub song_key: String,
    pub page: i64,
    pub bvid: String,
    pub title: String,
    pub cover_url: String,
    pub owner_name: String,
    pub singer_key: String,
    pub singer_name: String,
    pub at: f64,
    pub threshold: bool,
}

pub(crate) fn singer_key(name: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfc()
        .normalize(&super::normalize_session_user_name(name))
        .into_owned()
}

#[derive(Serialize)]
pub(crate) struct Totals {
    plays: usize,
    distinct_songs: usize,
    distinct_singers: usize,
    unnamed_plays: usize,
    sessions: usize,
    nights: usize,
}
#[derive(Serialize)]
struct Song<'a> {
    bvid: &'a str,
    title: &'a str,
    cover_url: &'a str,
}
impl<'a> From<&'a Event> for Song<'a> {
    fn from(e: &'a Event) -> Self {
        Self {
            bvid: &e.bvid,
            title: &e.title,
            cover_url: &e.cover_url,
        }
    }
}
#[derive(Serialize)]
struct TopSong<'a> {
    rank: usize,
    #[serde(flatten)]
    song: Song<'a>,
    owner_name: &'a str,
    count: usize,
    last_played_at: f64,
    top_singer: Option<&'a str>,
}
#[derive(Serialize)]
struct Favorite<'a> {
    #[serde(flatten)]
    song: Song<'a>,
    count: usize,
}
#[derive(Serialize)]
struct King<'a> {
    rank: usize,
    singer: &'a str,
    count: usize,
    distinct_songs: usize,
    favorite_song: Favorite<'a>,
    share: f64,
}
#[derive(Serialize)]
struct Tag<'a> {
    rank: usize,
    tag: &'a str,
    count: usize,
    distinct_songs: usize,
    cover_bvids: Vec<&'a str>,
    share: f64,
}
#[derive(Serialize)]
struct Owl<'a> {
    singer: &'a str,
    latest_local_time: String,
    latest_at: f64,
    night_minutes: i64,
    song: Song<'a>,
    late_night_count: usize,
}
#[derive(Serialize)]
pub(crate) struct Summary<'a> {
    pub from: Option<f64>,
    totals: Totals,
    top_songs: Vec<TopSong<'a>>,
    top_tags: Vec<Tag<'a>>,
    /// Plays that can carry a tag: tags belong to videos of Bilibili only.
    tag_plays: usize,
    tag_coverage: f64,
    tag_unavailable: bool,
    night_owl: Option<Owl<'a>>,
    karaoke_king: Vec<King<'a>>,
    #[serde(skip)]
    pub expires_after: f64,
}

// Resolve simultaneous pages deterministically; identical pages retain input order.
#[derive(Clone, Copy)]
struct Count<'a> {
    n: usize,
    latest: &'a Event,
}
type Counts<'a> = BTreeMap<&'a str, Count<'a>>;
fn add<'a>(map: &mut Counts<'a>, key: &'a str, e: &'a Event) {
    let count = map.entry(key).or_insert(Count { n: 0, latest: e });
    count.n += 1;
    if (e.at, e.page) >= (count.latest.at, count.latest.page) {
        count.latest = e;
    }
}
fn ranked<'a>(map: &Counts<'a>, limit: usize) -> Vec<(&'a str, Count<'a>)> {
    let mut rows: Vec<_> = map.iter().map(|(&key, &count)| (key, count)).collect();
    rows.sort_by(|(a, x), (b, y)| {
        y.n.cmp(&x.n)
            .then_with(|| y.latest.at.total_cmp(&x.latest.at))
            .then_with(|| a.cmp(b))
    });
    rows.truncate(limit);
    rows
}

pub(crate) fn summarize<'a>(
    events: &'a [Event],
    now: f64,
    monthly: bool,
    offset_at: impl Fn(f64) -> i32,
    catalog_available: bool,
    tags: impl Fn(&str) -> Option<&'a [Arc<str>]>,
) -> Summary<'a> {
    let lower = if monthly {
        now - MONTH
    } else {
        f64::NEG_INFINITY
    };
    let mut songs = Counts::new();
    let mut singers = Counts::new();
    let mut by_singer = BTreeMap::<&str, Counts>::new();
    let mut by_song = BTreeMap::<&str, Counts>::new();
    let mut late = BTreeMap::<&str, usize>::new();
    let mut sessions = BTreeSet::new();
    let mut nights = BTreeSet::new();
    let mut candidates = Vec::new();
    let (mut plays, mut unnamed, mut late_total) = (0, 0, 0);
    let mut first: Option<f64> = None;
    let mut expires_after = f64::INFINITY;
    for e in events.iter().filter(|e| e.threshold && e.at >= lower) {
        if e.at > now {
            // A clock correction/import can place an event in the future.
            expires_after = expires_after.min(e.at - 0.000_001);
            continue;
        }
        first = Some(first.map_or(e.at, |x| x.min(e.at)));
        if monthly {
            expires_after = expires_after.min(e.at + MONTH);
        }
        plays += 1;
        sessions.insert(e.session);
        // Song and tag rankings include plays with no named singer.
        add(&mut songs, &e.song_key, e);
        let local = (e.at.floor() as i64).saturating_add(i64::from(offset_at(e.at)));
        let minute = local.rem_euclid(86_400) / 60;
        if minute < 300 {
            late_total += 1;
            nights.insert(local.div_euclid(86_400));
            *late.entry(&e.singer_key).or_default() += 1;
        }
        if e.singer_key.is_empty() {
            unnamed += 1;
            continue;
        }
        add(&mut singers, &e.singer_key, e);
        add(by_singer.entry(&e.singer_key).or_default(), &e.song_key, e);
        add(by_song.entry(&e.song_key).or_default(), &e.singer_key, e);
        candidates.push((e, minute));
    }

    let night_owl = candidates
        .into_iter()
        .max_by(|(a, x), (b, y)| {
            ((x + 1140) % 1440)
                .cmp(&((y + 1140) % 1440))
                .then_with(|| {
                    late.get(a.singer_key.as_str())
                        .cmp(&late.get(b.singer_key.as_str()))
                })
                .then_with(|| a.at.total_cmp(&b.at))
                .then_with(|| b.singer_key.cmp(&a.singer_key))
        })
        .map(|(e, minute)| Owl {
            singer: &singers[e.singer_key.as_str()].latest.singer_name,
            latest_local_time: format!("{:02}:{:02}", minute / 60, minute % 60),
            latest_at: e.at,
            night_minutes: (minute + 1140) % 1440,
            song: songs[e.song_key.as_str()].latest.into(),
            late_night_count: late_total,
        });
    let share = |n| n as f64 / plays.max(1) as f64;
    let top_songs = ranked(&songs, 5)
        .into_iter()
        .enumerate()
        .map(|(i, (key, c))| TopSong {
            rank: i + 1,
            song: c.latest.into(),
            owner_name: &c.latest.owner_name,
            count: c.n,
            last_played_at: c.latest.at,
            top_singer: by_song.get(key).and_then(|m| {
                ranked(m, 1)
                    .first()
                    .map(|(k, _)| singers[k].latest.singer_name.as_str())
            }),
        })
        .collect();
    let karaoke_king = ranked(&singers, 5)
        .into_iter()
        .enumerate()
        .map(|(i, (key, c))| {
            let favorites = &by_singer[key];
            let (favorite, f) = ranked(favorites, 1)[0];
            King {
                rank: i + 1,
                singer: &c.latest.singer_name,
                count: c.n,
                distinct_songs: favorites.len(),
                favorite_song: Favorite {
                    song: songs[favorite].latest.into(),
                    count: f.n,
                },
                share: share(c.n),
            }
        })
        .collect();
    let mut tag_songs = BTreeMap::<&str, Counts>::new();
    let mut tag_counts = Counts::new();
    let mut covered = 0;
    let mut tag_plays = 0;
    for (&key, &c) in &songs {
        if c.latest.bvid.is_empty() {
            continue;
        }
        tag_plays += c.n;
        let Some(tokens) = tags(&c.latest.bvid).filter(|v| !v.is_empty()) else {
            continue;
        };
        covered += c.n;
        for token in tokens.iter().map(AsRef::as_ref).filter(|&s| s != "音乐") {
            tag_songs.entry(token).or_default().insert(key, c);
            let count = tag_counts.entry(token).or_insert(Count {
                n: 0,
                latest: c.latest,
            });
            count.n += c.n;
            if c.latest.at.total_cmp(&count.latest.at) == Ordering::Greater {
                count.latest = c.latest;
            }
        }
    }
    let share = |n| n as f64 / tag_plays.max(1) as f64;
    let tag_coverage = share(covered);
    let tag_unavailable = !catalog_available || tag_coverage < 0.5;
    let top_tags = ranked(&tag_counts, if tag_unavailable { 0 } else { 5 })
        .into_iter()
        .enumerate()
        .map(|(i, (tag, c))| {
            let tracks = &tag_songs[tag];
            Tag {
                rank: i + 1,
                tag,
                count: c.n,
                distinct_songs: tracks.len(),
                share: share(c.n),
                cover_bvids: ranked(tracks, 3)
                    .iter()
                    .map(|(_, v)| v.latest.bvid.as_str())
                    .collect(),
            }
        })
        .collect();
    Summary {
        from: if monthly { Some(lower) } else { first },
        expires_after,
        totals: Totals {
            plays,
            distinct_singers: singers.len(),
            distinct_songs: songs.len(),
            unnamed_plays: unnamed,
            nights: nights.len(),
            sessions: sessions.len(),
        },
        top_songs,
        top_tags,
        tag_plays,
        tag_coverage,
        tag_unavailable,
        karaoke_king,
        night_owl,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn play(id: &str, name: &str, at: f64) -> Event {
        Event {
            bvid: id.into(),
            song_key: id.into(),
            page: 1,
            title: id.into(),
            singer_key: singer_key(name),
            singer_name: name.into(),
            at,
            threshold: true,
            ..Default::default()
        }
    }
    fn report(events: &[Event], offset: i32) -> Value {
        let tags = vec![Arc::from("音乐"), Arc::from("Rock")];
        json!(summarize(
            events,
            MONTH * 2.,
            false,
            |_| offset,
            true,
            |_| Some(&tags)
        ))
    }
    #[test]
    fn threshold_applies_to_every_ranking() {
        let mut ignored = play("B", "Bob", 1.);
        ignored.threshold = false;
        assert_eq!(
            report(&[play("A", "Ann", 10.), ignored], 0),
            report(&[play("A", "Ann", 10.)], 0)
        );
    }
    #[test]
    fn pages_share_video_identity_and_newest_metadata() {
        let mut second = play("A", "Ann", 2.);
        second.page = 2;
        second.title = "new video title".into();
        second.cover_url = "latest".into();
        let s = report(&[second, play("A", "Bob", 1.)], 0);
        assert_eq!(s["totals"]["distinct_songs"], 1);
        assert_eq!(s["top_songs"][0]["count"], 2);
        assert_eq!(s["top_songs"][0]["title"], "new video title");
        assert_eq!(s["top_songs"][0]["cover_url"], "latest");
        assert_eq!(s["top_tags"][0]["count"], 2);
        assert_eq!(s["top_tags"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn anonymous_counts_but_never_wins() {
        let s = report(&[play("A", "  ", 17999.), play("B", "Ann", 15000.)], 0);
        assert_eq!(s["totals"]["unnamed_plays"], 1);
        assert_eq!(s["totals"]["plays"], 2);
        assert_eq!(s["totals"]["distinct_singers"], 1);
        assert_eq!(s["night_owl"]["singer"], "Ann");
        assert_eq!(s["night_owl"]["late_night_count"], 2);
        assert!(s["top_songs"][0]["top_singer"].is_null());
        let anon = report(&[play("A", "", 20.)], 0);
        assert_eq!(anon["top_songs"][0]["count"], 1);
        assert_eq!(anon["top_tags"][0]["count"], 1);
        assert!(anon["night_owl"].is_null());
        assert_eq!(anon["karaoke_king"], json!([]));
    }
    #[test]
    fn songs_from_elsewhere_count_but_never_lower_the_share_of_a_tag() {
        let mut other = play("", "Ann", 30.);
        other.song_key = "youtube:YE7VzlLtp-4".into();
        let events = [play("A", "Ann", 10.), other.clone(), other.clone(), other];
        let s = report(&events, 0);
        assert_eq!(s["totals"]["plays"], 4);
        assert_eq!(s["karaoke_king"][0]["count"], 4);
        assert_eq!(s["top_songs"][0]["count"], 3);
        assert_eq!(s["tag_plays"], 1);
        assert_eq!(s["tag_coverage"], 1.0);
        assert_eq!(s["tag_unavailable"], false);
        assert_eq!(s["top_tags"][0]["count"], 1);
        assert_eq!(s["top_tags"][0]["share"], 1.0);
        let none = report(&events[1..], 0);
        assert_eq!(none["tag_plays"], 0);
        assert_eq!(none["top_tags"], json!([]));
    }
    #[test]
    fn local_plays_count_in_all_shares_but_not_in_those_of_a_tag() {
        let mut events = vec![play("BV1z84y1p7oS", "Alice", 1.)];
        for (i, file) in ["1", "1", "2"].iter().enumerate() {
            let mut event = play("", "Alice", 2. + i as f64);
            event.song_key = format!("local:host:{}", file.repeat(32));
            event.title = "Same title".into();
            events.push(event);
        }
        let tags = vec![Arc::from("Rock")];
        let report = |rows: &[Event]| {
            json!(summarize(
                rows,
                MONTH * 2.,
                false,
                |_| 0,
                true,
                |bv| { (bv == "BV1z84y1p7oS").then_some(&tags) }
            ))
        };
        let mixed = report(&events[..]);
        assert_eq!(mixed["totals"]["plays"], 4);
        assert_eq!(mixed["totals"]["distinct_songs"], 3);
        assert_eq!(mixed["top_songs"][0]["count"], 2);
        assert_eq!(mixed["karaoke_king"][0]["count"], 4);
        assert_eq!(mixed["tag_plays"], 1);
        assert_eq!(mixed["tag_coverage"], 1.);
        assert_eq!(mixed["top_tags"][0]["share"], 1.);
        let only = report(&events[1..]);
        assert_eq!(only["totals"]["plays"], 3);
        assert_eq!(only["tag_plays"], 0);
        assert_eq!(only["tag_coverage"], 0.);
        assert_eq!(only["tag_unavailable"], true);
        assert_eq!(only["top_songs"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn unnamed_plays_contribute_to_song_and_tag_rankings() {
        let s = report(
            &[
                play("A", "Ann", 50.),
                play("A", " ", 17999.),
                play("B", "", 15000.),
            ],
            0,
        );
        assert_eq!(s["totals"]["plays"], 3);
        assert_eq!(s["totals"]["unnamed_plays"], 2);
        assert_eq!(s["totals"]["distinct_songs"], 2);
        assert_eq!(s["top_songs"][0]["count"], 2);
        assert_eq!(s["top_songs"][0]["top_singer"], "Ann");
        assert_eq!(s["top_songs"][1]["count"], 1);
        assert!(s["top_songs"][1]["top_singer"].is_null());
        assert_eq!(s["top_tags"][0]["distinct_songs"], 2);
        assert_eq!(s["top_tags"][0]["count"], 3);
        assert_eq!(s["tag_coverage"], 1.0);
        assert_eq!(s["karaoke_king"][0]["count"], 1);
        assert_eq!(s["night_owl"]["latest_at"], 50.0);
        assert_eq!(s["night_owl"]["late_night_count"], 3);
    }
    #[test]
    fn normalize_nfc_and_whitespace_preserves_case_and_latest_spelling() {
        let s = report(
            &[
                play("A", "Ké vin", 1.),
                play("B", " Ké  vin ", 2.),
                play("C", "ké vin", 3.),
            ],
            0,
        );
        assert_eq!(s["totals"]["distinct_singers"], 2);
        assert_eq!(s["karaoke_king"][0]["singer"], " Ké  vin ");
        assert_eq!(s["karaoke_king"][0]["count"], 2);
    }
    #[test]
    fn local_five_boundary_in_east_and_west_offsets() {
        for offset in [32400, -18000] {
            let at = (86400 + 17940 - offset) as f64;
            let s = report(
                &[play("A", "Early", at), play("B", "Five", at + 60.)],
                offset,
            );
            assert_eq!(s["night_owl"]["night_minutes"], 1439);
            assert_eq!(s["night_owl"]["latest_local_time"], "04:59");
            let daytime = report(&[play("B", "Five", at + 60.)], offset);
            assert_eq!(daytime["night_owl"]["night_minutes"], 0);
            assert_eq!(daytime["night_owl"]["late_night_count"], 0);
        }
    }
    #[test]
    fn tied_minute_prefers_night_count_then_later_start() {
        let mut events = vec![
            play("A", "A", 17940.),
            play("B", "B", 17999.),
            play("A", "A", 50.),
        ];
        assert_eq!(report(&events, 0)["night_owl"]["singer"], "A");
        events.push(play("B", "B", 60.));
        assert_eq!(report(&events, 0)["night_owl"]["singer"], "B");
    }
    #[test]
    fn month_includes_exact_boundary_and_expires_after_it() {
        let entries = [
            play("A", "A", 10.),
            play("B", "B", 9.99),
            play("C", "C", MONTH + 11.),
        ];
        let summary = summarize(&entries, MONTH + 10., true, |_| 0, false, |_| None);
        assert_eq!(summary.totals.plays, 1);
        assert_eq!(summary.expires_after, MONTH + 10.);
    }
    #[test]
    fn partial_or_unavailable_local_catalog() {
        let entries = [play("A", "A", 1.), play("B", "B", 2.), play("C", "C", 3.)];
        let tokens = vec![Arc::from("Rock")];
        let partial = summarize(
            &entries,
            10.,
            false,
            |_| 0,
            true,
            |s| (s == "A").then_some(tokens.as_slice()),
        );
        assert!(partial.tag_unavailable && partial.top_tags.is_empty());
        let none = summarize(&entries, 10., false, |_| 0, false, |_| None);
        assert!(none.tag_unavailable && none.top_tags.is_empty());
    }
}
