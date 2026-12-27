// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::user_sync::{self, Singer, Song};
const OLD: &str = "77000000-0000-4000-8000-000000000001";
const OTHER: &str = "77000000-0000-4000-8000-000000000002";
fn host() -> Identity {
    Identity {
        token: "test-host".into(),
        loopback: true,
        client: "local".into(),
    }
}
fn get(app: &mut AppState, id: &Identity, cache: &scoped::Cache, q: &str) -> Value {
    scoped::http(app, id, q)
        .unwrap()
        .render(cache)
        .unwrap()
        .publish(app, cache)
        .unwrap()
}
fn amend(app: &mut AppState, f: impl FnOnce(&mut user_sync::Account)) {
    app.sync_change(|s| {
        f(s.account_mut().unwrap());
        Ok(())
    })
    .unwrap();
}
fn old(app: &mut AppState, name: &str, n: usize) {
    let t = chrono::Local::now().timestamp_millis() as u64;
    amend(app, |a| {
        a.view.singers = vec![Singer {
            singer_id: OLD.into(),
            display_name: name.into(),
            last_used_at: 1,
            name_updated_at: 1,
        }];
        a.view.songs = (0..n)
            .map(|i| Song {
                event_id: format!("77000000-0000-4000-8001-{i:012}"),
                singer_id: OLD.into(),
                bvid: "BV0000000004".into(),
                page: 1,
                ended_at: if i == 0 { 1 } else { t - i as u64 },
            })
            .collect();
    })
}
fn token(app: &AppState, host: bool) -> Value {
    app.stats_capability(host).unwrap()["account_revision"].clone()
}
#[test]
fn legacy_song_change_alone_invalidates_host_revision_cache_and_inflight_read() {
    let (mut app, _, g) = display::library(1);
    app.stats_share("42", g, true).unwrap();
    old(&mut app, "Former", 2);
    let cache = scoped::Cache::default();
    let h = host();
    let before = token(&app, true);
    let remote = app.stats_capability(false).unwrap();
    assert_eq!(get(&mut app, &h, &cache, ALL)["legacy"]["songs"], 2);
    let inflight = scoped::http(&mut app, &h, ALL)
        .unwrap()
        .render(&cache)
        .unwrap();
    assert!(inflight.hit());
    amend(&mut app, |a| {
        a.view.songs.pop().unwrap();
    });
    assert_ne!(token(&app, true), before);
    assert_eq!(app.stats_capability(false).unwrap(), remote);
    assert!(
        inflight
            .publish(&app, &cache)
            .is_err_and(|e| e.status == 409)
    );
    assert_eq!(get(&mut app, &h, &cache, ALL)["legacy"]["songs"], 1);
}

#[test]
fn legacy_mirror_is_host_only_including_cache_hits_revisions_and_pending_delete() {
    let (mut app, lan, g) = display::library(3);
    let h = host();
    let cache = scoped::Cache::default();
    app.stats_share("42", g, true).unwrap();
    peer(&mut app, true);
    let q = json!({"scope":"account","range":"all","access_revision":app.stats_capability(false).unwrap()["access_revision"]});
    let public = |app: &mut AppState| {
        scoped::peer(app, "test-peer", &q)
            .unwrap()
            .render(&cache)
            .unwrap()
            .publish(app, &cache)
            .unwrap()
    };
    let before = get(&mut app, &h, &cache, ALL);
    assert!(before.get("legacy").is_none());
    let remote = get(&mut app, &lan, &cache, ALL);
    assert_eq!(remote, public(&mut app));
    let prior = token(&app, true);
    let shared = app.stats_capability(false).unwrap();
    old(&mut app, "Former", 3);
    assert_eq!(app.stats_capability(false).unwrap(), shared);
    let imported = token(&app, true);
    assert_ne!(prior, imported);
    let mixed = get(&mut app, &h, &cache, ALL);
    assert_eq!(
        mixed["legacy"],
        json!({"songs":3,"songs_in_range":3,"capped":false})
    );
    assert_eq!(mixed["lifetime"]["confirmed_plays"], 6);
    assert_eq!(mixed["totals"]["plays"], 6);
    assert_eq!(mixed["totals"]["sessions"], 1);
    assert_eq!(mixed["availability"]["sessions"], "partial");
    assert_eq!(mixed["profiles"].as_array().unwrap().len(), 2);
    assert!(!mixed.to_string().contains(OLD));
    let key = mixed["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["label"] == "Former")
        .unwrap()["handle"]
        .as_str()
        .unwrap();
    let query = format!("scope=account&range=30d&singer={key}");
    assert!(scoped::http(&mut app, &lan, &query).is_err());
    let only = get(&mut app, &h, &cache, &query);
    assert_eq!(
        only["legacy"],
        json!({"songs":3,"songs_in_range":2,"capped":false})
    );
    assert_eq!(only["totals"]["plays"], 2);
    assert!(only["totals"]["sessions"].is_null());
    assert_eq!(only["availability"]["sessions"], "unavailable");
    assert_eq!(only["lifetime"]["confirmed_plays"], 3);
    assert_eq!(only["sync"]["pending"], 0);
    let stale = scoped::http(&mut app, &h, ALL)
        .unwrap()
        .render(&cache)
        .unwrap();
    amend(&mut app, |a| a.pending_delete = Some(OLD.into()));
    assert!(stale.publish(&app, &cache).is_err());
    let hidden = get(&mut app, &h, &cache, ALL);
    assert_eq!(hidden["legacy_delete_pending"], true);
    assert_eq!(hidden["totals"]["plays"], 3);
    assert!(!hidden.to_string().contains("Former"));
    assert!(hidden.get("legacy").is_none());
    // New rows stay hidden with the target until settlement, too.
    amend(&mut app, |a| {
        let mut song = a.view.songs[1].clone();
        song.event_id = OTHER.into();
        a.view.songs.push(song);
    });
    assert_eq!(get(&mut app, &h, &cache, ALL)["totals"], hidden["totals"]);
    let pending = token(&app, true);
    assert_ne!(pending, imported);
    assert_eq!(shared, app.stats_capability(false).unwrap());
    assert_eq!(
        serde_json::to_vec(&public(&mut app)).unwrap(),
        serde_json::to_vec(&remote).unwrap()
    );
    amend(&mut app, |a| a.pending_delete = None);
    assert_ne!(token(&app, true), pending);
    assert_eq!(get(&mut app, &h, &cache, ALL)["legacy"]["songs"], 4);
    amend(&mut app, |a| a.pending_delete = Some(String::new()));
    assert_eq!(shared, app.stats_capability(false).unwrap());
    assert_eq!(get(&mut app, &h, &cache, ALL)["totals"], hidden["totals"]);
    assert_eq!(get(&mut app, &lan, &cache, ALL), remote);
    amend(&mut app, |a| {
        a.pending_delete = None;
        a.view = Default::default()
    });
    assert_eq!(shared, app.stats_capability(false).unwrap());
    assert_eq!(get(&mut app, &h, &cache, ALL)["totals"], before["totals"]);
}
#[test]
fn legacy_names_are_a_unique_display_join_never_a_grant_or_a_cross_uid_join() {
    let (mut app, _, g) = display::library(3);
    let cache = scoped::Cache::default();
    let h = host();
    old(&mut app, " Singer ", 3);
    // Same event on both sides, even though its BV and timestamp differ.
    amend(&mut app, |a| {
        a.view.songs[0].event_id = "00000000-0000-4000-8000-000000000000".into()
    });
    let merged = get(&mut app, &h, &cache, ALL);
    assert_eq!(merged["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(merged["legacy"]["songs"], 2);
    assert_eq!(merged["totals"]["distinct_singers"], 1);
    assert_eq!(merged["totals"]["plays"], 5);
    let query = format!(
        "{ALL}&singer={}",
        merged["profiles"][0]["handle"].as_str().unwrap()
    );
    assert_eq!(
        get(&mut app, &h, &cache, &query)["lifetime"]["confirmed_plays"],
        5
    );
    app.stats_v2_change("42", g, |a| {
        a.profiles
            .insert(OTHER.into(), a.profiles[display::PERSON].clone());
        Ok(())
    })
    .unwrap();
    let ambiguous = get(&mut app, &h, &cache, ALL);
    assert_eq!(ambiguous["profiles"].as_array().unwrap().len(), 3);
    assert_eq!(ambiguous["totals"]["distinct_singers"], 2);
    assert_eq!(
        app.stats_v2_store().unwrap().accounts["42"].profiles.len(),
        2
    );
    app.stats_v2_change("42", g, |a| {
        a.profiles.clear();
        a.totals.clear();
        a.confirmed_plays = 0;
        a.confirmed = Default::default();
        Ok(())
    })
    .unwrap();
    let remaining = get(&mut app, &h, &cache, ALL);
    assert_eq!(remaining["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["legacy"]["songs"], 3);
    let stale = scoped::http(&mut app, &h, ALL)
        .unwrap()
        .render(&cache)
        .unwrap();
    amend(&mut app, |a| a.disabled = true);
    assert!(stale.publish(&app, &cache).is_err());
    assert!(scoped::http(&mut app, &h, ALL).is_err());
    amend(&mut app, |a| a.disabled = false);
    app.sync_change(|s| {
        s.login(None, "pending");
        Ok(())
    })
    .unwrap();
    assert!(scoped::http(&mut app, &h, ALL).is_err());
    app.sync_change(|s| {
        s.login(Some("43".into()), "pending");
        Ok(())
    })
    .unwrap();
    let g = app.sync_store().unwrap().generation;
    app.stats_v2_change("43", g, |a| {
        a.epoch = Some("1".into());
        a.rev = Some("1".into());
        a.last_pull_ms = Some(1);
        Ok(())
    })
    .unwrap();
    let other = get(&mut app, &h, &cache, ALL);
    assert_eq!(other["totals"]["plays"], 0);
    assert!(other.get("legacy").is_none());
}
#[test]
fn legacy_cap_applies_before_filter_and_does_not_claim_complete_coverage() {
    let (mut app, _, _) = display::library(3);
    let cache = scoped::Cache::default();
    let h = host();
    old(&mut app, "Former", 10000);
    let all = get(&mut app, &h, &cache, ALL);
    assert_eq!(all["totals"]["plays"], 10000);
    assert_eq!(
        all["legacy"],
        json!({"songs":10000,"songs_in_range":9999,"capped":true})
    );
    assert_eq!(all["coverage"]["trimmed"], true);
    let key = all["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["label"] == "Singer")
        .unwrap()["handle"]
        .as_str()
        .unwrap();
    let view = get(&mut app, &h, &cache, &format!("{ALL}&singer={key}"));
    assert_eq!(
        view["legacy"],
        json!({"songs":0,"songs_in_range":0,"capped":true})
    );
    assert_eq!(view["totals"]["plays"], 1);
}

#[test]
fn legacy_local_night_and_delete_visibility_follow_the_active_mirror() {
    use chrono::TimeZone;
    let (mut app, _, _) = display::library(0);
    let h = host();
    let cache = scoped::Cache::default();
    old(&mut app, "Former", 2);
    let at = Local
        .with_ymd_and_hms(2020, 1, 2, 1, 30, 0)
        .earliest()
        .unwrap()
        .timestamp_millis() as u64;
    amend(&mut app, |a| {
        let mut singer = a.view.singers[0].clone();
        singer.singer_id = OTHER.into();
        singer.display_name = "Night".into();
        a.view.singers.push(singer);
        a.view.songs[1].singer_id = OTHER.into();
        a.view.songs[1].ended_at = at;
        a.pending_delete = Some(OLD.into());
    });
    let value = get(&mut app, &h, &cache, ALL);
    assert_eq!(value["night_owl"]["latest_local_time"], "01:30");
    assert_eq!(value["night_owl"]["singer"], "Night");
    assert_eq!(value["legacy"]["songs"], 1);
    assert_eq!(value["legacy_delete_pending"], true);
    assert!(!value.to_string().contains("Former"));
    let before = token(&app, true);
    amend(&mut app, |a| a.failures += 1);
    assert_eq!(token(&app, true), before);
    amend(&mut app, |a| a.view.singers[1].display_name = "Late".into());
    assert_ne!(token(&app, true), before);
    assert_eq!(
        get(&mut app, &h, &cache, ALL)["night_owl"]["singer"],
        "Late"
    );
}

#[test]
fn legacy_duplicate_only_does_not_add_a_filter_or_an_annotation() {
    let (mut app, _, _) = display::library(3);
    let cache = scoped::Cache::default();
    let h = host();
    let before = get(&mut app, &h, &cache, ALL);
    old(&mut app, "Former", 1);
    amend(&mut app, |a| {
        a.view.songs[0].event_id = "00000000-0000-4000-8000-000000000000".into()
    });
    let after = get(&mut app, &h, &cache, ALL);
    assert!(after.get("legacy").is_none());
    assert_eq!(after["profiles"], before["profiles"]);
    assert_eq!(after["totals"], before["totals"]);
}
