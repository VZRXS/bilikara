// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::user_sync::{Rows, Singer, Song, Store};
const A: &str = "77000000-0000-4000-8000-000000000001";
const B: &str = "77000000-0000-4000-8000-000000000002";

fn setup() -> (AppState, Identity) {
    let mut app = AppState::default();
    let mut seed: AppStateSeed=serde_json::from_value(json!({
        "session_started_at":1,"updated_at":1,"session_played_file":"s.json",
        "history":[{"key":"BV0000000001:p1","title":"From this Host","display_title":"From this Host",
            "original_url":"","resolved_url":"","requested_at":2}]
    })).unwrap();
    seed.user_sync.root = "https://fixture.invalid".into();
    seed.user_sync.login(Some("42".into()), "pending");
    seed.user_sync.account_mut().unwrap().needs_pull = true;
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    })
    .unwrap();
    app.native().state_epoch = "test-epoch".into();
    app.native().host_token = "test-host".into();
    assert!(app.stats_v2_store().is_none());
    (
        app,
        Identity {
            token: "test-host".into(),
            client: "host".into(),
            loopback: true,
        },
    )
}
fn change(app: &mut AppState, f: impl FnOnce(&mut Store)) {
    app.sync_change(|s| {
        f(s);
        Ok(())
    })
    .unwrap();
}
fn cap(app: &AppState) -> Value {
    assert!(
        app.native_snapshot(false).unwrap()["capabilities"]
            .get("account_history")
            .is_none()
    );
    let c = &app.native_snapshot(true).unwrap()["capabilities"];
    assert!(c.get("stats_v2").is_none());
    c["account_history"].clone()
}
fn query(app: &AppState) -> String {
    format!(
        "{ALL}&access_revision={}",
        cap(app)["access_revision"].as_str().unwrap()
    )
}
fn song(id: &str, n: u64, at: u64) -> Song {
    Song {
        event_id: format!("88000000-0000-4000-8000-{n:012}"),
        singer_id: id.into(),
        page: 1,
        bvid: if id == A {
            "BV0000000001"
        } else {
            "BV0000000002"
        }
        .into(),
        ended_at: at,
    }
}
fn install(app: &mut AppState) {
    let now = chrono::Local::now().timestamp_millis() as u64;
    change(app, |s| {
        let a = s.account_mut().unwrap();
        a.restore(Rows {
            singers: [(A, "Alice"), (B, "Bob")]
                .map(|(id, name)| Singer {
                    singer_id: id.into(),
                    display_name: name.into(),
                    name_updated_at: 1,
                    last_used_at: 2,
                })
                .into(),
            songs: vec![song(A, 1, now - 1000), song(B, 2, now - 31 * 86400000)],
            ..Default::default()
        });
        a.record(Rows {
            songs: vec![song(A, 3, now)],
            ..Default::default()
        });
        s.note_history_sync(now - 1000);
        s.status = "ready".into();
    });
}
fn read(app: &mut AppState, id: &Identity, cache: &scoped::Cache, q: &str) -> Value {
    scoped::http(app, id, q)
        .unwrap()
        .render(cache)
        .unwrap()
        .publish(app, cache)
        .unwrap()
}

#[test]
fn history_only_wire_matches_the_recorded_host_and_remote_responses() {
    let (mut app, host) = setup();
    let at = chrono::Local
        .with_ymd_and_hms(2024, 1, 1, 12, 0, 0)
        .unwrap()
        .timestamp_millis() as u64;
    change(&mut app, |s| {
        s.account_mut().unwrap().restore(Rows {
            singers: vec![Singer {
                singer_id: A.into(),
                display_name: "Alice".into(),
                name_updated_at: 1,
                last_used_at: 2,
            }],
            songs: vec![song(A, 1, at)],
            ..Default::default()
        });
        s.note_history_sync(1_710_000_000_000);
        s.status = "ready".into();
    });
    let query = query(&app);
    let summary = read(&mut app, &host, &scoped::Cache::default(), &query);
    let remote = lan(&mut app);
    let denial = |e: ApiError| json!([e.status, e.code, e.message, e.extra]);
    let local = denial(scoped::http(&mut app, &remote, &query).err().unwrap());
    peer(&mut app, true);
    let public = denial(
        scoped::peer(
            &mut app,
            "test-peer",
            &json!({"scope":"account","range":"all","access_revision":"1"}),
        )
        .err()
        .unwrap(),
    );
    let actual = json!({"capability":cap(&app),"summary":summary,"lan":local,"peer":public});
    // Recorded once and compared byte for byte. Only the Host clock, time
    // zone and the UTC representation of the local noon fixture vary between
    // runs.
    let mut expected: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/account_stats_v2/account_history_wire.json"
    )))
    .unwrap();
    let summary = &mut expected["summary"];
    for key in ["generated_at", "timezone", "utc_offset_minutes"] {
        assert_eq!(summary[key].is_string(), actual["summary"][key].is_string());
        assert!(!actual["summary"][key].is_null());
        summary[key] = actual["summary"][key].clone();
    }
    summary["to"] = summary["generated_at"].clone();
    let noon = json!(at as f64 / 1000.0);
    summary["from"] = noon.clone();
    summary["night_owl"]["latest_at"] = noon.clone();
    summary["top_songs"][0]["last_played_at"] = noon;
    assert_eq!(
        serde_json::to_vec(&actual).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
}

#[test]
fn history_only_requests_keep_the_rank_cache_until_a_visible_name_or_play_changes() {
    let (mut app, id) = setup();
    install(&mut app);
    let cache = scoped::Cache::default();
    let q = query(&app);
    let before = cap(&app);
    let summary = read(&mut app, &id, &cache, &q);
    let c = "77000000-0000-4000-8000-000000000003";
    for (singer, name, at) in [
        (A, "Alice", 3),
        (B, "Bob", 4),
        (c, "Alice", 5),
        (c, "New", 6),
    ] {
        change(&mut app, |s| {
            s.account_mut().unwrap().record(Rows {
                singers: vec![Singer {
                    singer_id: singer.into(),
                    display_name: name.into(),
                    last_used_at: at,
                    name_updated_at: at,
                }],
                ..Default::default()
            })
        });
        assert_eq!(cap(&app), before);
        let reply = scoped::http(&mut app, &id, &q)
            .unwrap()
            .render(&cache)
            .unwrap();
        assert!(reply.hit());
        assert_eq!(reply.publish(&app, &cache).unwrap(), summary);
    }
    change(&mut app, |s| {
        s.account_mut().unwrap().record(Rows {
            songs: vec![song(c, 4, 1234)],
            ..Default::default()
        })
    });
    let played = cap(&app);
    assert_ne!(played["account_revision"], before["account_revision"]);
    change(&mut app, |s| {
        assert!(s.account_mut().unwrap().rename(c, "Alice", 7));
    });
    assert_ne!(cap(&app)["account_revision"], played["account_revision"]);
}

#[test]
fn history_only_ranks_visible_plays_including_pending_and_rechecks_deletions() {
    let (mut app, id) = setup();
    install(&mut app);
    let c = cap(&app);
    let q = query(&app);
    let cache = scoped::Cache::default();
    let all = read(&mut app, &id, &cache, &q);
    assert_eq!(c["status"], "ready");
    assert_eq!(all["account_revision"], c["account_revision"]);
    assert_eq!(all["access_revision"], c["access_revision"]);
    assert_eq!(all["totals"]["plays"], 3);
    assert_eq!(all["totals"]["distinct_singers"], 2);
    assert_eq!(all["sync"]["pending"], 1);
    assert_eq!(all["sync"]["offline"], false);
    let favorite = &all["karaoke_king"][0]["favorite_song"];
    assert_eq!(favorite["title"], "From this Host");
    assert_eq!(all["top_songs"][0]["title"], "From this Host");
    assert_eq!(all["top_songs"][1]["title"], "");
    for field in ["sessions", "streak"] {
        assert_eq!(all["totals"].get(field), Some(&Value::Null));
        assert_eq!(all["availability"][field], "unavailable");
    }
    for private in [A, B, "\"42\""] {
        assert!(!all.to_string().contains(private), "{private}");
    }
    let monthly = read(&mut app, &id, &cache, &q.replace("range=all", "range=30d"));
    assert_eq!(monthly["totals"]["plays"], 2);
    assert_eq!(monthly["legacy"]["songs"], 3);
    let key = all["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["label"] == "Alice")
        .unwrap()["handle"]
        .as_str()
        .unwrap();
    let filter = format!("{q}&singer={key}");
    assert_eq!(read(&mut app, &id, &cache, &filter)["totals"]["plays"], 2);
    let pending = scoped::http(&mut app, &id, &filter)
        .unwrap()
        .render(&cache)
        .unwrap();
    assert!(pending.hit());
    change(&mut app, |s| {
        let a = s.account_mut().unwrap();
        a.pending_delete = Some(A.into());
        a.record(Rows {
            songs: vec![song(A, 4, 1000)],
            ..Default::default()
        });
    });
    assert!(
        pending
            .publish(&app, &cache)
            .is_err_and(|e| e.code == "access_changed")
    );
    assert_eq!(cap(&app)["status"], "deleting");
    assert_eq!(cap(&app)["delete_pending"], true);
    assert_ne!(cap(&app)["account_revision"], c["account_revision"]);
    let visible = read(&mut app, &id, &cache, &q);
    assert_eq!(visible["legacy_delete_pending"], true);
    assert_eq!(visible["totals"]["plays"], 1);
    assert_eq!(visible["sync"]["pending"], 0);
    assert!(!visible.to_string().contains("Alice"));
    assert!(
        scoped::http(&mut app, &id, &filter)
            .is_err_and(|e| e.status == 400 && e.code == "invalid_stats_query")
    );
    change(&mut app, |s| {
        s.account_mut().unwrap().pending_delete = Some(String::new())
    });
    assert_eq!(cap(&app)["account"], false);
    assert_eq!(cap(&app)["status"], "deleting");
    assert!(cap(&app).get("delete_pending").is_none());
    assert!(cap(&app).get("account_revision").is_none());
    assert!(scoped::http(&mut app, &id, &q).is_err_and(|e| e.code == "account_unavailable"));
    change(&mut app, |s| {
        s.finish_delete(false);
    });
    assert_eq!(read(&mut app, &id, &cache, &q)["totals"]["plays"], 4);
}

#[test]
fn history_only_ranks_equal_plays_like_this_device() {
    let (mut app, id) = setup();
    install(&mut app);
    let now = chrono::Local::now().timestamp_millis() as u64;
    let songs: Vec<_> = (0..12)
        .map(|n| Song {
            bvid: format!("BV{n:010}"),
            ..song(
                if n % 3 == 0 { B } else { A },
                n,
                now - n * 7 * 3_600_000 - 1000,
            )
        })
        .collect();
    let device: Vec<_> = songs
        .iter()
        .map(|s| {
            let name = if s.singer_id == A { "Alice" } else { "Bob" };
            play_stats::Event {
                song_key: s.bvid.clone(),
                page: 1,
                bvid: s.bvid.clone(),
                singer_key: play_stats::singer_key(name),
                singer_name: name.into(),
                at: s.ended_at as f64 / 1000.0,
                threshold: true,
                ..Default::default()
            }
        })
        .collect();
    change(&mut app, |s| s.account_mut().unwrap().view.songs = songs);
    let q = query(&app);
    let mine = read(&mut app, &id, &scoped::Cache::default(), &q);
    let offset = |at: f64| {
        let at = chrono::Local.timestamp_opt(at as i64, 0).unwrap();
        at.offset().local_minus_utc()
    };
    let until = now as f64 / 1000.0;
    let device = json!(play_stats::summarize(
        &device,
        until,
        false,
        offset,
        false,
        |_| None
    ));
    assert_eq!(device["top_songs"].as_array().unwrap().len(), 5);
    for (list, fields) in [
        (
            "top_songs",
            &["bvid", "count", "last_played_at", "top_singer"][..],
        ),
        (
            "karaoke_king",
            &["singer", "count", "distinct_songs", "share"][..],
        ),
    ] {
        let rows = device[list].as_array().unwrap();
        assert_eq!(mine[list].as_array().unwrap().len(), rows.len(), "{list}");
        for (i, row) in rows.iter().enumerate() {
            for key in fields {
                assert_eq!(mine[list][i][key], row[key], "{list} {i} {key}");
            }
        }
    }
    for i in 0..2 {
        let favorite = |v: &Value| v["karaoke_king"][i]["favorite_song"]["bvid"].clone();
        assert_eq!(favorite(&mine), favorite(&device), "{i}");
    }
    for key in [
        "singer",
        "latest_local_time",
        "latest_at",
        "night_minutes",
        "late_night_count",
    ] {
        assert_eq!(mine["night_owl"][key], device["night_owl"][key], "{key}");
    }
    assert_eq!(
        mine["night_owl"]["song"]["bvid"],
        device["night_owl"]["song"]["bvid"]
    );
    assert_eq!(mine["totals"]["nights"], device["totals"]["nights"]);
}

#[test]
fn history_only_empty_month_still_counts_the_earlier_plays() {
    let (mut app, id) = setup();
    install(&mut app);
    let cache = scoped::Cache::default();
    let q = query(&app);
    let all = read(&mut app, &id, &cache, &q);
    let profiles = all["profiles"].as_array().unwrap();
    let bob = profiles.iter().find(|r| r["label"] == "Bob").unwrap();
    let q = format!(
        "{}&singer={}",
        q.replace("range=all", "range=30d"),
        bob["handle"].as_str().unwrap()
    );
    let month = read(&mut app, &id, &cache, &q);
    assert_eq!(month["totals"]["plays"], 0);
    assert_eq!(month["top_songs"], json!([]));
    assert_eq!(month["night_owl"], Value::Null);
    assert_eq!(
        month["legacy"],
        json!({"songs":1,"songs_in_range":0,"capped":false})
    );
    assert_eq!(month["profiles"], all["profiles"]);
}

#[test]
fn history_only_deletion_kind_is_visible_before_first_restore_without_identity() {
    let (mut app, _) = setup();
    change(&mut app, |s| s.account_mut().unwrap().prepare_delete(A));
    let state = cap(&app);
    assert_eq!(state["status"], "deleting");
    assert_eq!(state["account"], false);
    assert_eq!(state["delete_pending"], true);
    assert!(!state.to_string().contains(A));
    change(&mut app, |s| {
        s.finish_delete(false);
    });
    assert!(cap(&app).get("delete_pending").is_none());
}

#[test]
fn history_only_status_fences_old_reads_and_preserves_the_offline_mirror() {
    let (mut app, id) = setup();
    let cache = scoped::Cache::default();
    let q = query(&app);
    assert_eq!(cap(&app)["status"], "pending");
    assert_eq!(cap(&app)["account"], false);
    for status in ["pending", "retry"] {
        change(&mut app, |s| s.status = status.into());
        assert!(scoped::http(&mut app, &id, &q).is_err_and(|e| e.status == 503));
    }
    // An account that was restored and holds nothing is a zero, not unknown.
    change(&mut app, |s| {
        s.account_mut().unwrap().restore(Rows::default());
        s.status = "ready".into();
    });
    assert_eq!(read(&mut app, &id, &cache, &q)["totals"]["plays"], 0);
    install(&mut app);
    for bad in [
        ALL.to_owned(),
        q.replace("&range=all", ""),
        q.replace("range=all", "range=7d"),
        format!("{q}&access_revision=1"),
        format!("{q}&range=30d"),
        format!("{q}&uid=42"),
        format!("{q}&singer=unknown"),
        format!("{q}&singer={A}"),
    ] {
        let error = scoped::http(&mut app, &id, &bad).err().expect(&bad);
        assert_eq!(
            (error.status, error.code.as_str()),
            (400, "invalid_stats_query"),
            "{bad}"
        );
    }
    // A copied Host token does not work from another machine.
    let copied = Identity {
        loopback: false,
        ..id.clone()
    };
    assert!(scoped::http(&mut app, &copied, &q).is_err());
    let initial = cap(&app);
    for status in ["pending", "retry"] {
        change(&mut app, |s| {
            s.status = status.into();
            s.account_mut().unwrap().needs_pull = true;
        });
        assert_eq!(cap(&app)["account"], true);
        let old = read(&mut app, &id, &cache, &q);
        assert_eq!(old["sync"]["offline"], status == "retry");
        assert!(old["sync"]["as_of"].as_f64().unwrap() > 1e9);
    }
    let disk = json!(app.sync_store().unwrap());
    assert!(disk.get("history_sync").is_none());
    let mut restored: Store = serde_json::from_value(disk).unwrap();
    restored.root = "https://fixture.invalid".into();
    restored.login(Some("42".into()), "retry");
    let old_access = cap(&app)["access_revision"].clone();
    app.native().state_epoch = "reopened".into();
    change(&mut app, |s| *s = restored);
    let q = query(&app);
    assert_ne!(old_access, cap(&app)["access_revision"]);
    assert_eq!(read(&mut app, &id, &cache, &q)["totals"]["plays"], 3);
    assert!(
        read(&mut app, &id, &cache, &q)["sync"]
            .get("as_of")
            .is_none()
    );
    let stale = scoped::http(&mut app, &id, &q)
        .unwrap()
        .render(&cache)
        .unwrap();
    change(&mut app, |s| {
        s.login(Some("43".into()), "pending");
        s.account_mut().unwrap().needs_pull = true;
    });
    assert!(stale.publish(&app, &cache).is_err());
    assert!(
        scoped::http(&mut app, &id, &q)
            .is_err_and(|e| e.status == 409 && e.code == "access_changed")
    );
    assert_ne!(cap(&app)["access_revision"], initial["access_revision"]);
    for status in [
        "expired",
        "signedOut",
        "conflict",
        "disabled",
        "unconfigured",
    ] {
        change(&mut app, |s| match status {
            "expired" => {
                s.login_expired = true;
                s.generation += 1;
            }
            "disabled" => {
                s.login(Some("42".into()), "ready");
                s.account_mut().unwrap().disable();
            }
            "unconfigured" => s.root.clear(),
            _ => s.login(None, status),
        });
        let current = cap(&app);
        assert_eq!(current["status"], status);
        assert_eq!(current["account"], false);
        assert!(current.get("account_revision").is_none());
        let now = query(&app);
        assert!(scoped::http(&mut app, &id, &now).is_err_and(|e| e.status == 503));
    }
}

#[test]
fn history_only_v4_restart_reads_existing_plays_before_a_successful_pull() {
    use crate::native_host_storage::{Mode, upgrade::Fixture};
    let disk = Fixture::new();
    let mut fallback = disk.seed(4);
    fallback.user_sync = Store::default();
    let mut app = AppState::default();
    let opened = app.initialize_mode(&disk.dir(), fallback, Mode::Stored);
    assert!(opened.error().is_none(), "{:?}", opened.error());
    app.native().state_epoch = "after-restart".into();
    app.native().host_token = "test-host".into();
    let id = Identity {
        token: "test-host".into(),
        client: "host".into(),
        loopback: true,
    };
    change(&mut app, |s| {
        s.root = "https://fixture.invalid".into();
        s.login(Some("42".into()), "pending");
        let a = s.account_mut().unwrap();
        // The v4 fixture starts disabled. No restore, confirmation or sync clock
        // is available in this process. Only the durable songs prove a mirror.
        a.disabled = false;
        a.needs_pull = true;
        assert_eq!(a.view.songs.len(), 21);
    });
    let cache = scoped::Cache::default();
    for status in ["pending", "retry"] {
        change(&mut app, |s| s.status = status.into());
        assert_eq!(cap(&app)["account"], true);
        let q = query(&app);
        let summary = read(&mut app, &id, &cache, &q);
        assert_eq!(summary["totals"]["plays"], 21);
        assert_eq!(summary["sync"]["offline"], status == "retry");
        assert!(summary["sync"].get("as_of").is_none());
    }
    // Without songs only a profile that the service confirmed proves a mirror.
    for confirmed in [false, true] {
        change(&mut app, |s| {
            // Nothing waits to be sent either.
            s.account_mut().unwrap().clear_records();
            s.account_mut().unwrap().restore(if confirmed {
                serde_json::from_value(json!({
                    "singers":[{"singer_id":"11111111-0000-4000-8000-000000000000",
                        "display_name":"Alice","name_updated_at":1,"last_used_at":1}],
                    "songs":[],"favlists":[],"sources":[]
                }))
                .unwrap()
            } else {
                Default::default()
            });
            s.account_mut().unwrap().needs_pull = true;
            s.status = "retry".into();
        });
        assert_eq!(cap(&app)["account"], confirmed);
    }
    assert!(app.stats_v2_store().is_none());
}

#[test]
fn history_only_pending_is_per_singer_and_independent_of_display_period() {
    let (mut app, id) = setup();
    install(&mut app);
    let now = chrono::Local::now().timestamp_millis() as u64;
    change(&mut app, |s| {
        let a = s.account_mut().unwrap();
        a.record(Rows {
            songs: vec![song(B, 4, now - 40 * 86_400_000)],
            ..Default::default()
        });
        a.seal();
        a.record(Rows {
            songs: vec![song(B, 5, now)],
            ..Default::default()
        });
    });
    let cache = scoped::Cache::default();
    let all = query(&app);
    for q in [all.clone(), all.replace("range=all", "range=30d")] {
        let result = read(&mut app, &id, &cache, &q);
        assert_eq!(result["sync"]["pending"], 3);
        for (name, count) in [("Alice", 1), ("Bob", 2)] {
            let handle = result["profiles"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["label"] == name)
                .unwrap()["handle"]
                .as_str()
                .unwrap();
            let one = read(&mut app, &id, &cache, &format!("{q}&singer={handle}"));
            assert_eq!(one["sync"]["pending"], count, "{q} {name}");
            if name == "Bob" {
                assert_eq!(one["totals"]["plays"], if q == all { 3 } else { 1 });
            }
        }
    }
}

#[test]
fn history_only_in_flight_reply_is_rejected_when_v2_is_admitted() {
    // The next start may upgrade the library. Give it the same login, mirror
    // and epoch, so that only the admission tells the two apart.
    let (mut app, _) = setup();
    let id = Identity {
        token: "test-host".into(),
        client: "host".into(),
        loopback: true,
    };
    install(&mut app);
    let cache = scoped::Cache::default();
    let q = query(&app);
    assert_eq!(read(&mut app, &id, &cache, &q)["totals"]["plays"], 3);
    let old = scoped::http(&mut app, &id, &q)
        .unwrap()
        .render(&cache)
        .unwrap();
    assert!(old.hit());
    let (mut app, _) = fixture();
    app.native().state_epoch = "test-epoch".into();
    install(&mut app);
    app.admit_stats_fixture();
    assert!(app.stats_enabled());
    assert!(
        old.publish(&app, &cache)
            .is_err_and(|e| e.status == 409 && e.code == "access_changed")
    );
}

#[test]
fn history_only_cap_and_revisions_follow_songs_names_and_sync_without_v5() {
    let (mut app, id) = setup();
    install(&mut app);
    let q = query(&app);
    let cache = scoped::Cache::default();
    let old = cap(&app);
    change(&mut app, |s| {
        assert!(s.account_mut().unwrap().rename(A, "New", 8));
    });
    let renamed = cap(&app);
    assert_ne!(old["account_revision"], renamed["account_revision"]);
    assert!(read(&mut app, &id, &cache, &q).to_string().contains("New"));
    change(&mut app, |s| s.note_history_sync(100));
    let synced = cap(&app);
    assert_ne!(renamed["account_revision"], synced["account_revision"]);
    change(&mut app, |s| {
        let a = s.account_mut().unwrap();
        a.view.songs = (1..=10_000).map(|i| song(A, i, 10000 + i)).collect();
    });
    assert_ne!(cap(&app)["account_revision"], synced["account_revision"]);
    let view = read(&mut app, &id, &cache, &q);
    assert_eq!(view["legacy"]["capped"], true);
    assert_eq!(view["totals"]["plays"], 10_000);
    assert!(app.stats_v2_store().is_none());
    let (mut admitted, g) = fixture();
    ready(&mut admitted, g);
    assert!(
        admitted.native_snapshot(true).unwrap()["capabilities"]
            .get("account_history")
            .is_none()
    );
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<_> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn history_only_page_samples_have_the_shape_of_real_replies() {
    let page: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/account_stats_v2/account_history.json"
    )))
    .unwrap();
    let state = |name: &str| page["states"][name]["capabilities"]["account_history"].clone();
    let (mut app, id) = setup();
    install(&mut app);
    let cache = scoped::Cache::default();
    let q = query(&app);
    let real = read(&mut app, &id, &cache, &q);
    let same = |name: &str, real: &Value| {
        let sample = &page["summaries"][name];
        assert_eq!(keys(sample), keys(real), "{name}");
        for part in ["coverage", "totals", "sync", "lifetime", "legacy"] {
            assert_eq!(keys(&sample[part]), keys(&real[part]), "{name} {part}");
        }
        for list in ["top_songs", "karaoke_king", "profiles"] {
            assert_eq!(
                keys(&sample[list][0]),
                keys(&real[list][0]),
                "{name} {list}"
            );
        }
        assert_eq!(sample["availability"], real["availability"], "{name}");
    };
    for name in ["all", "monthly", "filtered", "offline", "capped"] {
        same(name, &real);
    }
    assert_eq!(keys(&state("ready")), keys(&cap(&app)));
    change(&mut app, |s| s.account_mut().unwrap().prepare_delete(A));
    assert_eq!(keys(&state("deleting_one")), keys(&cap(&app)));
    let q = query(&app);
    same("deleting_one", &read(&mut app, &id, &cache, &q));
    change(&mut app, |s| {
        s.finish_delete(false);
        s.account_mut().unwrap().prepare_delete("");
    });
    assert_eq!(keys(&state("deleting")), keys(&cap(&app)));
    let error = scoped::http(&mut app, &id, &q).err().unwrap();
    assert_eq!(
        json!({"status":error.status,"code":error.code}),
        page["errors"]["unavailable"]
    );
}
