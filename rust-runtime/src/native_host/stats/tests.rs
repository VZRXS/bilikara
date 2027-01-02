// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
mod account_history;
pub(super) mod display;
mod legacy;
use crate::app_state::{AppState, AppStateRequest, AppStateSeed};

const EPOCH: &str = "abcdefghijklmnopqrstuv";
fn lan(app: &mut AppState) -> Identity {
    Identity {
        loopback: false,
        client: "test".into(),
        token: app.native_join_remote("", "test-lan".into()).unwrap(),
    }
}
const ALL: &str = "scope=account&range=all";

#[test]
fn device_summary_rechecks_the_lan_grant_before_returning_a_report() {
    use crate::app_state::local_source::fixture as local;
    let (mut app, _) = seeded(json!({"session_played":[local::play(local::FILE, "one", 3.)]}));
    let caller = lan(&mut app);
    let opened = app.record_scope(false);
    let (events, has_local) = app.stats_events_for(opened);
    assert!(has_local);
    let report = json!({"title":events[0].title});
    assert_eq!(report["title"], local::TITLE);
    assert_eq!(
        publish_device(&app, &caller, opened, (report.clone(), has_local)).unwrap(),
        report
    );

    // Simulate a desktop grant withdrawal between computing the report
    // (or finding it in the cache) and acquiring the publication lock.
    app.native().desktop = true;
    let error = publish_device(&app, &caller, opened, (report, has_local)).unwrap_err();
    assert_eq!((error.status, error.code.as_str()), (409, "access_changed"));
    assert!(!error.extra.to_string().contains(local::TITLE));

    let network = json!({"title":"Online"});
    assert_eq!(
        publish_device(&app, &caller, opened, (network.clone(), false)).unwrap(),
        network
    );
}

#[test]
fn scoped_shared_cache_rechecks_http_peer_and_account_on_publish() {
    let (mut app, g) = fixture();
    ready(&mut app, g);
    let cache = scoped::Cache::default();
    let lan = lan(&mut app);
    let mut fake = lan.clone();
    fake.token = "test-host".into();
    assert!(scoped::http(&mut app, &fake, ALL).is_err());
    assert!(
        scoped::http(&mut app, &lan, "scope=account&uid=42")
            .is_err_and(|e| e.code == "stats_forbidden")
    );
    peer(&mut app, true);
    let account = |app: &AppState| json!({"scope":"account","range":"all","access_revision":app.stats_capability(false).unwrap()["access_revision"]});
    let denied = account(&app);
    assert!(
        scoped::peer(&mut app, "test-peer", &denied).is_err_and(|e| e.code == "stats_forbidden")
    );
    app.stats_share("42", g, true).unwrap();
    assert!(
        scoped::peer(&mut app, "test-peer", &denied).is_err_and(|e| e.code == "access_changed")
    );
    let query = account(&app);
    assert!(scoped::peer(&mut app, "not-a-peer", &query).is_err());
    let lan_read = |app: &mut AppState| {
        scoped::http(app, &lan, ALL)
            .unwrap()
            .render(&cache)
            .unwrap()
    };
    let remote = |app: &mut AppState| {
        scoped::peer(app, "test-peer", &query)
            .unwrap()
            .render(&cache)
            .unwrap()
    };
    let first = lan_read(&mut app).publish(&app, &cache).unwrap();
    let hit = remote(&mut app);
    assert!(hit.hit());
    assert_eq!(hit.publish(&app, &cache).unwrap(), first);
    // Even when the cached cloud image is old only the Host can request a pull.
    assert!(
        !app.stats_v2_store().unwrap().accounts["42"]
            .delivery
            .needs_pull
    );
    let gone = remote(&mut app);
    let replaced = remote(&mut app);
    peer(&mut app, false);
    assert!(gone.publish(&app, &cache).is_err());
    peer(&mut app, true);
    assert!(replaced.publish(&app, &cache).is_err());
    let hit = lan_read(&mut app);
    assert!(hit.hit());
    app.native_forget_device_records();
    assert!(hit.publish(&app, &cache).is_err());
    let hit = remote(&mut app);
    app.stats_share("42", g, false).unwrap();
    assert!(hit.publish(&app, &cache).is_err());
    fake.loopback = true;
    let fresh = scoped::http(&mut app, &fake, ALL)
        .unwrap()
        .render(&cache)
        .unwrap();
    assert!(
        app.stats_v2_store().unwrap().accounts["42"]
            .delivery
            .needs_pull
    );
    app.sync_change(|s| {
        s.login(Some("43".into()), "pending");
        Ok(())
    })
    .unwrap();
    assert!(fresh.publish(&app, &cache).is_err());
}

#[test]
fn scoped_http_preserves_duplicate_fields_and_legacy_summary() {
    let (mut app, g) = fixture();
    ready(&mut app, g);
    let lan = lan(&mut app);
    app.stats_share("42", g, true).unwrap();
    for bad in [
        "scope=session&scope=session",
        "scope=account&range=all&range=30d",
        "scope=account&range=all&host=1",
        "scope=session&peer_id=test-peer",
    ] {
        assert!(scoped::http(&mut app, &lan, bad).is_err_and(|e| e.code == "invalid_stats_query"));
    }
    assert!(!is_scoped("range=30d"));
    assert!(!is_scoped(""));
    assert!(is_scoped("%73cope=session"));
    let cache = scoped::Cache::default();
    let read = scoped::http(&mut app, &lan, "scope=session")
        .unwrap()
        .render(&cache)
        .unwrap();
    let value = read.publish(&app, &cache).unwrap();
    assert_eq!(value["scope"], "session");
    assert_eq!(value["schema"], 2);
}
#[test]
fn session_rankings_are_filtered_before_aggregation_and_cache_reuse() {
    use crate::app_state::local_source::fixture as local;
    let (mut app, g) = seeded(json!({"session_users":["Alice"]}));
    ready(&mut app, g);
    let host = Identity {
        loopback: true,
        client: "host".into(),
        token: "test-host".into(),
    };
    let lan = lan(&mut app);
    peer(&mut app, true);
    assert!(!app.stats_events_for(RecordScope::Public).1);
    let restricted = RecordScope::Lan { allow_local: false };
    let marks = |app: &AppState, scope| {
        let state = app.native_snapshot_for(scope).unwrap();
        (
            state["played_stats_revision"].clone(),
            state["capabilities"]["stats_v2"]["session_revision"].clone(),
        )
    };
    let before = marks(&app, restricted);
    assert!(before.0.is_string() && before.1.is_string());
    let cache = scoped::Cache::default();
    let network = scoped::http(&mut app, &lan, "scope=session")
        .unwrap()
        .render(&cache)
        .unwrap();
    app.native().desktop = true;
    assert!(
        network.publish(&app, &cache).is_ok(),
        "a grant change cannot invalidate a network-only read"
    );
    app.native().desktop = false;
    assert_eq!(
        marks(&app, RecordScope::Public),
        (Value::Null, before.1.clone())
    );
    for (index, file) in [local::FILE, local::FILE, local::OTHER].iter().enumerate() {
        let item = local::item(file);
        let item_id = item.id.clone();
        let now = 10. + index as f64 * 5.;
        app.native_execute(AppStateRequest::AddItem {
            schema_version: 1,
            item,
            requester_name: "Alice".into(),
            requester_user_id: None,
            position: "tail".into(),
            reset_av_delay: false,
            allow_repeat: true,
            now,
        })
        .unwrap();
        app.native_execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: item_id.clone(),
            now: now + 1.,
        })
        .unwrap();
        app.native_execute(AppStateRequest::MarkSessionPlayedThreshold {
            schema_version: 1,
            item_id,
            now: now + 2.,
        })
        .unwrap();
        assert_eq!(marks(&app, restricted), before);
        let expected_playback_generation = app.native_core_snapshot().unwrap().playback_generation;
        app.native_execute(AppStateRequest::AdvanceToNext {
            schema_version: 1,
            expected_playback_generation,
            expected_queue_version: None,
            reset_av_delay: false,
            now: now + 3.,
        })
        .unwrap();
        assert_eq!(marks(&app, restricted), before);
        assert_eq!(marks(&app, RecordScope::Public).1, before.1);
        assert_ne!(marks(&app, RecordScope::Host).1, before.1);
    }
    let cache = scoped::Cache::default();
    let query = json!({"scope":"session","access_revision":app.stats_capability(false).unwrap()["access_revision"]});
    for viewer in [Some(&host), None, None, Some(&lan), Some(&host), None] {
        let request = match viewer {
            Some(caller) => scoped::http(&mut app, caller, "scope=session").unwrap(),
            None => scoped::peer(&mut app, "test-peer", &query).unwrap(),
        };
        let value = request
            .render(&cache)
            .unwrap()
            .publish(&app, &cache)
            .unwrap();
        if viewer.is_some() {
            assert_eq!(value["totals"]["plays"], 3);
            assert_eq!(value["totals"]["distinct_songs"], 2);
            assert_eq!(value["karaoke_king"][0]["count"], 3);
            assert_eq!(value["top_songs"][0]["count"], 2);
            assert_eq!(value["top_songs"][0]["title"], local::TITLE);
            assert_eq!(value["top_songs"][0]["cover_url"], "");
            assert_eq!(value["top_songs"][0]["bvid"], "");
        } else {
            assert_eq!(value["totals"]["plays"], 0);
            assert_eq!(value["top_songs"], json!([]));
            assert_eq!(value["karaoke_king"], json!([]));
            assert!(!value.to_string().contains("PRIVATE-"));
        }
        assert!(!value.to_string().contains(local::FILE));
        assert!(!value.to_string().contains(local::OTHER));
    }
    for scope in [
        RecordScope::Public,
        RecordScope::Lan { allow_local: false },
        RecordScope::Host,
        RecordScope::Lan { allow_local: true },
    ] {
        let (events, has_local) = app.stats_events_for(scope);
        assert!(has_local);
        assert_eq!(events.len(), if scope.includes_local() { 3 } else { 0 });
    }
    let pending = scoped::http(&mut app, &lan, "scope=session")
        .unwrap()
        .render(&cache)
        .unwrap();
    app.native().desktop = true;
    assert!(
        pending.publish(&app, &cache).is_err(),
        "a late open report must be refused"
    );
    let limited = scoped::http(&mut app, &lan, "scope=session")
        .unwrap()
        .render(&cache)
        .unwrap()
        .publish(&app, &cache)
        .unwrap();
    assert_eq!(limited["totals"]["plays"], 0);
    assert!(!limited.to_string().contains("PRIVATE-"));
}

#[test]
fn scoped_session_of_a_room_open_during_the_upgrade_starts_at_zero() {
    let song = |n| {
        json!({"key":format!("BV0000000001_p{n}"),"item_id":format!("old-{n}"),"bvid":"BV0000000001",
        "page":n,"aid":1,"cid":n,"title":"Legacy","display_title":"Legacy","part_title":"","original_url":"",
        "resolved_url":"","requester_name":"Singer","threshold_reached":true,"played_at":100,"ended_at":150})
    };
    let mut old: AppStateSeed =
        serde_json::from_value(json!({"session_started_at":1,"updated_at":1,
        "session_played_file":"demo.json","session_played":[song(1),song(2)]}))
        .unwrap();
    old.user_sync.root = "https://fixture.invalid".into();
    old.user_sync.login(Some("42".into()), "pending");
    let mut app = AppState::default();
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(crate::app_state::upgraded(&old)),
    })
    .unwrap();
    app.native().state_epoch = "fixture".into();
    app.native().host_token = "test-host".into();
    app.admit_stats_fixture();
    let lan = lan(&mut app);
    let cache = scoped::Cache::default();
    let read = scoped::http(&mut app, &lan, "scope=session")
        .unwrap()
        .render(&cache)
        .unwrap();
    let value = read.publish(&app, &cache).unwrap();
    assert_eq!(value["totals"]["plays"], 0);
    assert_eq!(value["coverage"]["partial_since_upgrade"], true);
    assert_eq!(value["range"], Value::Null);
    for account_only in ["profiles", "sync", "lifetime", "legacy", "account_revision"] {
        assert!(value.get(account_only).is_none(), "{account_only}");
    }
    let remote = app.stats_capability(false).unwrap();
    assert_eq!(remote["session"], true);
    assert_eq!(remote["account"], false);
}
fn fixture() -> (AppState, u64) {
    seeded(json!({}))
}
fn seeded(extra: Value) -> (AppState, u64) {
    let mut app = AppState::default();
    let mut initial = json!({
        "session_started_at":1,"updated_at":1,"session_played_file":"demo.json"
    });
    initial
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let mut seed: AppStateSeed = serde_json::from_value(initial).unwrap();
    seed.stats_v2 = Some(Default::default());
    seed.user_sync.root = "https://fixture.invalid".into();
    seed.user_sync.login(Some("42".into()), "pending");
    let g = seed.user_sync.generation;
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    })
    .unwrap();
    app.native().state_epoch = "fixture".into();
    app.native().host_token = "test-host".into();
    (app, g)
}

fn ready(app: &mut AppState, g: u64) {
    app.admit_stats_fixture();
    app.stats_v2_change("42", g, |a| {
        a.epoch = Some("1".into());
        a.rev = Some("3".into());
        a.last_pull_ms = Some(1);
        Ok(())
    })
    .unwrap();
}

pub(super) fn peer(app: &mut AppState, open: bool) {
    let mut request =
        json!({"command":"close_internet_remote_peer","schema_version":1,"peer_id":"test-peer"});
    if open {
        request["command"] = json!("open_internet_remote_peer");
        request["epoch"] = json!(EPOCH);
        request["profile"] = json!("viewer");
    }
    app.native_execute(serde_json::from_value(request).unwrap())
        .unwrap();
}

fn dispatch(app: &mut AppState, epoch: &str, seq: u64, body: Value) -> Result<Value, ApiError> {
    app.native_execute(AppStateRequest::DispatchInternetRemoteMessage {
        schema_version: 1,
        peer_id: "test-peer".into(),
        lane: serde_json::from_str("\"control\"").unwrap(),
        message: json!({"v":1,"lane":"control","epoch":epoch,"seq":seq,
        "id":"123e4567-e89b-42d3-a456-426614174000","kind":"stats.summary.v2","body":body})
        .to_string(),
        reset_av_delay: false,
        now: 1.0,
    })
}

#[test]
fn scoped_capability_requires_admission_and_never_delegates_host_rights() {
    let (mut app, g) = fixture();
    for host in [false, true] {
        let c = &app.native_snapshot(host).unwrap()["capabilities"];
        assert_eq!(c["stats"], true);
        assert!(c.get("stats_v2").is_none());
    }
    ready(&mut app, g);
    for host in [false, true] {
        assert_eq!(
            app.native_snapshot(host).unwrap()["capabilities"]["stats_v2"],
            app.stats_capability(host).unwrap()
        );
    }
    assert_eq!(app.stats_capability(false).unwrap()["account"], false);
    assert_eq!(app.stats_capability(true).unwrap()["account"], true);
}

#[test]
fn scoped_peer_requires_live_epoch_sequence_and_strict_envelope() {
    let (mut app, g) = fixture();
    ready(&mut app, g);
    let rev = app.stats_capability(false).unwrap()["access_revision"].clone();
    let body = json!({"scope":"session","access_revision":rev});
    assert!(dispatch(&mut app, EPOCH, 1, body.clone()).is_err());
    peer(&mut app, true);
    assert!(dispatch(&mut app, "xxxxxxxxxxxxxxxxxxxxxx", 1, body.clone()).is_err());
    let device = json!({"scope":"device","range":"all","access_revision":rev});
    assert!(dispatch(&mut app, EPOCH, 1, device).is_err());
    let mut bad = body.clone();
    bad["peer_id"] = json!("someone-else");
    assert!(dispatch(&mut app, EPOCH, 1, bad).is_err());
    let result = dispatch(&mut app, EPOCH, 1, body.clone()).unwrap();
    assert_eq!(
        result["_host_effect"],
        json!({"kind":"stats_summary_v2","scope":"session","access_revision":rev})
    );
    assert!(dispatch(&mut app, EPOCH, 1, body.clone()).is_err());
    peer(&mut app, false);
    assert!(dispatch(&mut app, EPOCH, 2, body).is_err());
}
