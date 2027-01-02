// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Adapt private v2 records to the typed policy and explicitly project public fields.
//! Only already-ranked songs are eligible for local display hints at publication.
use super::*;
use policy::{ClockCoverage, Play, Scope, SessionRow, TagUnavailable};
use std::collections::BTreeMap;

// The index is bounded by the rankings, not by the account or library.
// Look up exactly these IDs, after rechecking the caller, even on a cache hit.
pub(super) fn enrich(
    value: &mut Value,
    app: &AppState,
    catalog: Option<&gatcha::Snapshot>,
    hints: &display::Hints,
) {
    let mut wanted = BTreeMap::<String, DisplaySong>::new();
    visit(value, |_, id| {
        wanted.entry(id.to_owned()).or_default();
    });
    if wanted.is_empty() {
        return;
    }
    for (id, title, owner, cover) in app.stats_song_sources() {
        if let Some(display) = wanted.get_mut(id) {
            display.fill(if title.trim() == id { "" } else { title }, owner, cover);
        }
    }
    for (id, display) in &mut wanted {
        if let Some(Some(hint)) = hints.get(id) {
            display.fill(&hint.title, &hint.owner, &hint.cover);
        }
        if let Some(index) = catalog
            && let Some((title, owner, cover)) = index.display(id)
        {
            display.fill(title, owner, cover);
        }
    }
    visit(value, |song, id| {
        if matches!(hints.get(id), Some(None)) {
            return;
        }
        let display = &wanted[id];
        for (key, text) in [
            ("title", &display.title),
            ("owner_name", &display.owner),
            ("cover_url", &display.cover),
        ] {
            if !text.is_empty() {
                song[key] = json!(text);
            }
        }
    });
}

pub(super) fn visit(value: &mut Value, mut f: impl FnMut(&mut Value, &str)) {
    let mut apply = |song: &mut Value| {
        if let Some(id) = song["bvid"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
        {
            f(song, &id);
        }
    };
    for song in value["top_songs"].as_array_mut().into_iter().flatten() {
        apply(song);
    }
    for king in value["karaoke_king"].as_array_mut().into_iter().flatten() {
        apply(&mut king["favorite_song"]);
    }
    if let Some(song) = value["night_owl"].get_mut("song") {
        apply(song);
    }
}

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct DisplaySong {
    pub(super) title: String,
    #[serde(rename = "owner_name")]
    pub(super) owner: String,
    #[serde(rename = "cover_url")]
    pub(super) cover: String,
}
impl DisplaySong {
    pub(super) fn fill(&mut self, title: &str, owner: &str, cover: &str) {
        for (field, raw, limit) in [(&mut self.title, title, 512), (&mut self.owner, owner, 400)] {
            if field.is_empty() {
                field.extend(raw.trim().chars().filter(|c| !c.is_control()).take(limit));
            }
        }
        if self.cover.is_empty() && !cover.is_empty() {
            self.cover = internet::asset_url(&json!(cover));
        }
    }
}

#[test]
fn scoped_display_bounds_and_sanitizes_local_song_hints() {
    let mut display = DisplaySong::default();
    display.fill(
        &format!(" \n歌\t{}", "名".repeat(600)),
        &format!("\rU\n{}", "P".repeat(500)),
        "https://other.example/cover",
    );
    assert_eq!(display.title, format!("歌{}", "名".repeat(511)));
    assert_eq!(display.owner, format!("U{}", "P".repeat(399)));
    assert!(display.cover.is_empty());
    display.fill("later", "ignored", "//i0.hdslb.com/cover#fragment");
    assert_eq!(display.cover, "https://i0.hdslb.com/cover");
    assert!(display.title.starts_with('歌'));
}

fn tags<'a>(
    catalog: Option<&'a gatcha::Snapshot>,
    ids: impl Iterator<Item = &'a str>,
) -> Option<policy::Catalog<'a>> {
    let catalog = catalog?;
    Some(
        ids.filter_map(|id| Some((id, catalog.tags(id)?.iter().map(AsRef::as_ref).collect())))
            .collect(),
    )
}
fn seconds(ms: u64) -> f64 {
    ms as f64 / 1000.0
}

pub(super) fn render(
    p: &Pending,
    key: &Key,
    now: u64,
    catalog: Option<&gatcha::Snapshot>,
) -> Result<(Value, Option<u64>), ApiError> {
    let mut extras = BTreeMap::new();
    let mut metadata = BTreeMap::new();
    let (scope, range, summary) = match (&p.view, &p.account) {
        (View::Session, None) => {
            let room = p.room.as_ref().ok_or_else(changed)?;
            let rows = room
                .rows
                .values()
                .filter(|r| key.include_local || !bilikara_rust::media_source::is_local_key(&r.key))
                .map(|r| {
                    let song = bilikara_rust::media_source::stats_song_key(&r.key, &r.bvid);
                    if r.qualified && r.ended_ms.is_some_and(|t| t >= r.started_ms && t <= now) {
                        let latest = metadata.entry(song).or_insert(r);
                        if (r.ended_ms, &r.event_id) > (latest.ended_ms, &latest.event_id) {
                            *latest = r;
                        }
                    }
                    SessionRow {
                        play: Play {
                            event_id: &r.event_id,
                            session_id: &room.session_id,
                            started_ms: r.started_ms,
                            ended_ms: r.ended_ms,
                            qualified: r.qualified,
                            end_offset_min: r.end_offset_min,
                            bvid: &r.bvid,
                            page: r.page.try_into().unwrap_or_default(),
                        },
                        member: r.member_id.as_deref().map(|id| policy::Singer {
                            id,
                            label: &r.requester_name,
                        }),
                        fallback_key: &r.key,
                    }
                })
                .collect::<Vec<_>>();
            let tags = tags(
                catalog,
                metadata
                    .keys()
                    .copied()
                    .filter(|key| !bilikara_rust::media_source::is_local_key(key)),
            );
            (
                "session",
                None,
                policy::summarize(
                    Scope::Session {
                        session_id: &room.session_id,
                        rows: &rows,
                        partial: room.partial_since_upgrade,
                    },
                    now,
                    tags.as_ref(),
                ),
            )
        }
        (View::Account(period), account) => {
            let mut snapshot = if let Some(history) = &p.history {
                policy::Account {
                    uid: &history.uid,
                    ..Default::default()
                }
            } else {
                let (uid, a) = account.as_ref().ok_or_else(changed)?;
                a.project(uid).ok_or_else(changed)?
            };
            if let Some(mirror) = &p.mirror {
                mirror.project(&mut snapshot, &mut extras);
            }
            let tags = tags(
                catalog,
                snapshot
                    .rows
                    .iter()
                    .map(|(_, r)| r.play.bvid)
                    .chain(snapshot.legacy.iter().map(|r| r.bvid)),
            );
            let range = match period {
                Period::All => "all",
                Period::Last30Days => "30d",
            };
            (
                "account",
                Some(range),
                policy::summarize(
                    Scope::Account {
                        snapshot: &snapshot,
                        period: *period,
                        singer_id: p.singer.as_deref(),
                    },
                    now,
                    tags.as_ref(),
                ),
            )
        }
        _ => return Err(changed()),
    };
    let s = summary.map_err(|_| invalid())?;
    let stats = &s.stats;
    let song = |id: &str| match metadata.get(id) {
        Some(r) => {
            json!({"bvid":r.bvid,"title":r.title,"owner_name":r.owner_name,"cover_url":r.cover_url})
        }
        None if p.history.is_some() => json!({"bvid":id,"title":""}),
        None if p.account.is_some() => json!({"bvid":id}),
        None => json!({"bvid":id,"title":id,"cover_url":""}),
    };
    let songs = stats
        .top_songs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut v = song(t.song);
            v["rank"] = json!(i + 1);
            v["count"] = json!(t.count);
            v["last_played_at"] = json!(seconds(t.last_end_ms));
            v["top_singer"] = json!(t.top_singer.map(|r| r.label));
            v
        })
        .collect::<Vec<_>>();
    let kings=stats.karaoke_king.iter().enumerate().map(|(i,k)|{
        let mut favorite=song(k.favorite);
        favorite["count"]=json!(k.favorite_count);
        json!({"rank":i+1,"singer":k.singer.label,"count":k.count,"distinct_songs":k.distinct_songs,
            "favorite_song":favorite,"share":k.share})
    }).collect::<Vec<_>>();
    let top_tags=stats.top_tags.iter().enumerate().map(|(i,t)|json!({
        "rank":i+1,"tag":t.tag,"count":t.count,"distinct_songs":t.distinct_songs,"cover_bvids":t.covers,"share":t.share
    })).collect::<Vec<_>>();
    let owl=stats.night_owl.as_ref().map(|o|json!({"singer":o.singer.label,
        "latest_local_time":format!("{:02}:{:02}",o.local_minute/60,o.local_minute%60),
        "latest_at":seconds(o.ended_ms),"night_minutes":o.night_minutes,"song":song(o.song),"late_night_count":o.late_night_count}));
    let mut availability = json!({});
    for (name, coverage) in [
        ("nights", stats.nights_coverage),
        ("night_owl", stats.night_owl_coverage),
    ] {
        availability[name] = match coverage {
            ClockCoverage::Complete => continue,
            ClockCoverage::Partial => json!("partial"),
            ClockCoverage::MissingClock => json!("missing_clock"),
        };
    }
    if let Some(reason) = stats.tag_unavailable {
        availability["top_tags"] = json!(match reason {
            TagUnavailable::NoCatalog => "no_catalog",
            TagUnavailable::LowCoverage => "partial",
        });
    }
    let mut value = json!({
        "schema":2,"scope":scope,"range":range,"revision":key.version.revision.to_string(),
        "access_revision":key.version.access.to_string(),"from":s.from_ms.map(seconds),"to":seconds(now),"generated_at":seconds(now),
        "timezone":key.timezone,"utc_offset_minutes":key.offset/60,
        "counting":{"threshold_only":true,"merge_pages":true,"day_boundary_local":"05:00"},
        "coverage":{"trimmed":s.coverage.trimmed,"partial_30d":s.coverage.partial_30d,"partial_since_upgrade":s.coverage.partial_since_upgrade},
        "availability":availability,
        "totals":{"plays":stats.plays,"distinct_songs":stats.distinct_songs,"distinct_singers":stats.distinct_singers,
            "unnamed_plays":stats.unnamed_plays,"sessions":stats.sessions,"nights":stats.nights},
        "top_songs":songs,"karaoke_king":kings,"night_owl":owl,"top_tags":top_tags,
        "tag_coverage":stats.tag_coverage,"tag_unavailable":stats.tag_unavailable.is_some()
    });
    // As in the device report. Without local videos the reply stays as it was.
    if stats.tag_unavailable.is_none() && stats.tag_plays != stats.plays {
        value["tag_plays"] = json!(stats.tag_plays);
    }
    if let Some(mirror) = &p.mirror {
        mirror.annotate(&mut value, &s, p.history.is_some());
        if let Some(history) = &p.history {
            history.annotate(mirror, &mut value, p.singer.as_deref(), now);
        }
    }
    if let (Some((_, a)), Some(sync)) = (&p.account, &s.sync) {
        value["sync"] = json!({"as_of":a.last_pull_ms.map(seconds),"pending":sync.pending,"offline":a.offline()});
        value["lifetime"] = json!({"confirmed_plays":sync.confirmed_plays});
    }
    if p.history.is_some() {
        value["lifetime"] = json!({"confirmed_plays":s.legacy_plays});
    }
    if matches!(p.view, View::Account(_)) {
        let mut profiles = p
            .account
            .as_ref()
            .map(|(_, a)| access::profiles(a, key.version.access))
            .unwrap_or_default();
        for (id, label) in extras {
            if s.legacy_singers.contains(id) {
                profiles
                    .push(json!({"handle":access::handle(key.version.access,id),"label":label}));
            }
        }
        value["profiles"] = json!(profiles);
    }
    Ok((value, s.next_change_ms))
}
