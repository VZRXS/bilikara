// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::stats_v2::{Event, Profile};
pub(super) const PERSON: &str = "11111111-0000-4000-8000-000000000001";
pub(in crate::native_host::stats) fn library(n: usize) -> (AppState, Identity, u64) {
    let played = json!({"key":"BV0000000001:p1","item_id":"local","title":"Room title","display_title":"Room title",
    "part_title":"","owner_name":"Author","bvid":"BV0000000001","cover_url":"http://i0.hdslb.com/allowed.jpg#frag",
    "original_url":"","resolved_url":"","aid":1,"cid":1,"page":1,"played_at":100,"ended_at":150});
    let history = |i| {
        json!({"key":format!("BV{i:010}:p1"),"title":format!("History {i}"),"display_title":"Local","owner_name":"Other",
    "original_url":"","resolved_url":"","requested_at":2})
    };
    let (mut app, g) =
        seeded(json!({"session_played":[played],"history":[history(1),history(2),history(99)]}));
    ready(&mut app, g);
    app.stats_v2_change("42", g, |a| {
        a.profiles.insert(
            PERSON.into(),
            Profile {
                display_name: "Singer".into(),
                profile_rev: "1".into(),
                last_used_ms: 10,
                granted_ms: 1,
                ..Default::default()
            },
        );
        a.confirmed_plays = n as u64;
        a.totals.insert(PERSON.into(), n as u64);
        let events = Arc::make_mut(&mut a.confirmed);
        for i in 0..n {
            let id = format!("00000000-0000-4000-8000-{i:012}");
            let bvid = format!("BV{:010}", if i < 2 { i + 2 } else { 1 });
            events.insert(
                id.clone(),
                Event {
                    event_id: id,
                    session_id: "22222222-0000-4000-8000-000000000001".into(),
                    partial_session: false,
                    singer_id: PERSON.into(),
                    consent_id: PERSON.into(),
                    consent_rev: "1".into(),
                    bvid,
                    page: 1,
                    started_ms: 100,
                    ended_ms: 3_600_000 + i as u64,
                    end_offset_min: Some(0),
                    tzid: None,
                    qualified: true,
                    rule: "progress_50_v1".into(),
                    origin: "native_v2".into(),
                },
            );
        }
        Ok(())
    })
    .unwrap();
    let id = lan(&mut app);
    (app, id, g)
}
#[test]
fn scoped_enrichment_only_looks_up_ranked_songs_after_authorization() {
    let (mut app, lan, g) = library(3000);
    let cache = scoped::Cache::default();
    for query in [
        ALL,
        "scope=account&range=all&bvid=BV0000000099",
        "scope=account&range=all&singer=BV0000000099",
    ] {
        assert!(scoped::http(&mut app, &lan, query).is_err_and(|e| e.code == "stats_forbidden"));
    }
    app.stats_share("42", g, true).unwrap();
    assert!(scoped::http(&mut app, &lan, "scope=account&range=all&bvid=BV0000000099").is_err());
    let read = |app: &mut AppState| {
        scoped::http(app, &lan, ALL)
            .unwrap()
            .render(&cache)
            .unwrap()
    };
    let value = read(&mut app).publish(&app, &cache).unwrap();
    assert_eq!(value["totals"]["plays"], 3000);
    assert!(!value.to_string().contains("History 99"));
    let songs = value["top_songs"].as_array().unwrap();
    for song in [
        &songs[0],
        &value["karaoke_king"][0]["favorite_song"],
        &value["night_owl"]["song"],
    ] {
        assert_eq!(song["title"], "Room title");
        assert_eq!(song["owner_name"], "Author");
        assert_eq!(song["cover_url"], "https://i0.hdslb.com/allowed.jpg");
    }
    assert_eq!(
        songs.iter().find(|s| s["bvid"] == "BV0000000002").unwrap()["title"],
        "History 2"
    );
    let unknown = songs.iter().find(|s| s["bvid"] == "BV0000000003").unwrap();
    for field in ["title", "owner_name", "cover_url"] {
        assert!(unknown.get(field).is_none());
    }
    let hit = read(&mut app);
    assert!(hit.hit());
    app.stats_share("42", g, false).unwrap();
    assert!(
        hit.publish(&app, &cache)
            .is_err_and(|e| e.code == "stats_forbidden")
    );
}

#[test]
fn scoped_account_revision_tracks_offline_and_recovery_without_refresh_on_every_retry() {
    let (mut app, _, g) = library(3);
    app.stats_share("42", g, true).unwrap();
    let tokens = |app: &AppState| {
        [true, false].map(|host| app.stats_capability(host).unwrap()["account_revision"].clone())
    };
    let mut before = tokens(&app);
    for (failures, changed) in [(1, true), (2, false), (0, true)] {
        app.stats_v2_change("42", g, |a| {
            a.delivery.failures = failures;
            Ok(())
        })
        .unwrap();
        let now = tokens(&app);
        for i in 0..2 {
            assert_eq!(now[i] != before[i], changed);
        }
        before = now;
    }
}

#[test]
fn scoped_no_account_token_for_a_remote_without_access() {
    let (mut app, _, g) = library(3);
    let state = |app: &AppState, host| {
        app.native_snapshot(host).unwrap()["capabilities"]["stats_v2"].clone()
    };
    let private = state(&app, true);
    assert!(private["account_revision"].is_string());
    assert!(private["session_revision"].is_string());
    let remote = state(&app, false);
    assert_eq!(remote["session_revision"], private["session_revision"]);
    assert!(remote.get("account_revision").is_none());
    app.stats_share("42", g, true).unwrap();
    let shared = state(&app, false);
    let mut local = state(&app, true);
    assert!(shared["account_revision"].is_string());
    assert_ne!(shared["account_revision"], local["account_revision"]);
    local["account_revision"] = shared["account_revision"].clone();
    assert_eq!(shared, local);
    app.stats_share("42", g, false).unwrap();
    assert!(state(&app, false).get("account_revision").is_none());
    app.sync_change(|s| {
        s.login(Some("43".into()), "pending");
        Ok(())
    })
    .unwrap();
    assert!(state(&app, true).get("account_revision").is_none());
    app.sync_change(|s| {
        s.login(Some("42".into()), "pending");
        Ok(())
    })
    .unwrap();
    let g = app.sync_store().unwrap().generation;
    let again = state(&app, true);
    assert_ne!(private["account_revision"], again["account_revision"]);
    assert_eq!(private["session_revision"], again["session_revision"]);
    app.stats_v2_change("42", g, |a| {
        a.last_pull_ms = None;
        Ok(())
    })
    .unwrap();
    assert!(state(&app, true).get("account_revision").is_none());
}
