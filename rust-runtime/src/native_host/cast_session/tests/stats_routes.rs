// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Exercise the actual Host routes and shared app lock. The synthetic Host also
//! supplies the queue, claim and output adapters used by the playback tests.
use super::*;

mod display;
mod user_sync;

#[test]
fn mobile_host_and_remote_stats_roles_use_the_same_routes_with_and_without_admission() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for admitted in [false, true] {
        let host = if admitted {
            stats_host()
        } else {
            Host::with_seed(120, None, true, true)
        };
        let remote = Identity {
            token: with_app(|app| app.native_join_remote("", "mobile-remote".into())).unwrap(),
            loopback: false,
            client: "phone".into(),
        };
        let read = |id: &Identity, qs: &str| {
            api::dispatch(
                &host.context,
                id,
                id.loopback,
                &Method::GET,
                "/api/stats/summary",
                qs,
                Value::Null,
            )
        };
        let cap = host.snapshot()["capabilities"]["stats_v2"].clone();
        assert_eq!(cap.is_object(), admitted);
        for caller in [&host.identity, &remote] {
            for query in ["", "range=all", "range=30d"] {
                if admitted && !caller.loopback {
                    assert_upgrade(read(caller, query).unwrap_err());
                } else {
                    assert_eq!(read(caller, query).unwrap()["scope"], "device");
                }
            }
            let session = read(caller, "scope=session");
            if admitted {
                assert_eq!(session.unwrap()["scope"], "session");
            } else {
                let e = session.unwrap_err();
                assert_eq!((e.status, e.code.as_str()), (400, "invalid_request"));
            }
        }
        let epoch = "abcdefghijklmnopqrstuv";
        host.post(
            "/api/internet-remote/peer/open",
            json!({"peer_id":"device-peer","epoch":epoch,"profile":"viewer"}),
        )
        .unwrap();
        let old_command = |seq: u64| {
            host.post("/api/internet-remote/dispatch",json!({
            "peer_id":"device-peer","lane":"bulk","message":json!({
                "v":1,"lane":"bulk","epoch":epoch,"seq":seq,"id":"123e4567-e89b-42d3-a456-426614174000",
                "kind":"stats.summary","body":{"range":"all"}
            }).to_string()
        }))
        };
        if !admitted {
            assert_eq!(
                old_command(1).unwrap()["data"],
                read(&host.identity, "range=all").unwrap()
            );
            assert_eq!(read(&remote, "scope=device").unwrap_err().status, 400);
            continue;
        }
        assert_upgrade(old_command(1).unwrap_err());
        assert_upgrade(read(&remote, "scope=device&range=all").unwrap_err());
        let generation = with_app(|app| Ok(app.sync_store()?.generation)).unwrap();
        let change = |rev: &Value, enable: bool| json!({"action":"remote_account_records","generation":generation,"expected_access_revision":rev,"enabled":enable});
        let enable = change(&cap["access_revision"], true);
        let path = "/api/user-sync";
        assert!(
            api::dispatch(
                &host.context,
                &remote,
                true,
                &Method::POST,
                path,
                "",
                enable.clone()
            )
            .is_err()
        );
        host.post(path, enable.clone()).unwrap();
        assert_upgrade(old_command(2).unwrap_err());
        for query in [
            "range=all",
            "scope=device",
            "scope=device&host=true",
            "range=30d&scope=device&scope=session",
        ] {
            assert_upgrade(read(&remote, query).unwrap_err());
        }
        let q = "scope=account&range=30d";
        // Only the Host can trigger a refresh of the stale account snapshot.
        let mut summary = read(&host.identity, q).unwrap();
        let remote_summary = read(&remote, q).unwrap();
        // Separate caches sample their own clock, including for empty mirrors.
        for key in ["generated_at", "to", "from"] {
            assert!(remote_summary[key].as_f64().unwrap() >= summary[key].as_f64().unwrap());
            summary[key] = remote_summary[key].clone();
        }
        assert_eq!(remote_summary, summary);
        assert_eq!(host.post(path, enable).unwrap_err().code, "access_changed");
        let revision = &host.snapshot()["capabilities"]["stats_v2"]["access_revision"];
        host.post(path, change(revision, false)).unwrap();
        assert_eq!(read(&remote, q).unwrap_err().code, "stats_forbidden");
        assert!(read(&host.identity, q).is_ok());
    }
}

fn assert_upgrade(e: ApiError) {
    assert_eq!((e.status, e.code.as_str()), (426, "stats_upgrade_required"));
    assert!(e.extra.is_null() || e.extra == json!({}));
}

fn denial(e: ApiError) -> (u16, String, String, Value) {
    (e.status, e.code, e.message, e.extra)
}

#[test]
fn stats_unavailable_and_private_denials_are_independent_of_login_state() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut baseline = None;
    for mode in [
        "v4",
        "unadmitted",
        "private",
        "unread",
        "logout",
        "switched",
    ] {
        let disabled = matches!(mode, "v4" | "unadmitted");
        let host = if disabled {
            Host::with_seed(120, None, true, mode != "v4")
        } else {
            stats_host()
        };
        let lan = Identity {
            token: with_app(|app| app.native_join_remote("", "remote".into())).unwrap(),
            loopback: false,
            client: "phone".into(),
        };
        let epoch = "abcdefghijklmnopqrstuv";
        host.post(
            "/api/internet-remote/peer/open",
            json!({"peer_id":"test-peer","epoch":epoch,"profile":"viewer"}),
        )
        .unwrap();
        if matches!(mode, "unread" | "logout" | "switched") {
            with_app(|app| {
                let g = app.sync_store()?.generation;
                app.stats_share("42", g, true).unwrap();
                if mode == "unread" {
                    app.stats_v2_change("42", g, |a| {
                        a.last_pull_ms = None;
                        Ok(())
                    })
                    .unwrap();
                } else {
                    app.sync_change(|s| {
                        s.login((mode == "switched").then(|| "43".into()), "pending");
                        Ok(())
                    })?;
                }
                Ok(())
            })
            .unwrap();
        }
        // Unknown singers reach the stats policy. An invalid range would be
        // rejected earlier by the transport regardless of the account.
        for (seq, query) in [
            (1, "scope=account&range=all"),
            (2, "scope=account&range=all&singer=missing"),
        ] {
            let mut message = json!({"v":1,"lane":"bulk","epoch":epoch,"seq":seq,
                "id":"123e4567-e89b-42d3-a456-426614174000","kind":"stats.summary.v2",
                "body":{"scope":"account","range":"all","access_revision":"1"}});
            if seq == 2 {
                message["body"]["singer"] = json!("missing");
            }
            let peer = denial(
                host.post(
                    "/api/internet-remote/dispatch",
                    json!({
                        "peer_id":"test-peer","lane":"bulk","message":message.to_string()
                    }),
                )
                .unwrap_err(),
            );
            if disabled {
                assert_eq!((peer.0, peer.1.as_str()), (503, "stats_unavailable"));
                continue;
            }
            let local = denial(
                api::dispatch(
                    &host.context,
                    &lan,
                    false,
                    &Method::GET,
                    "/api/stats/summary",
                    query,
                    Value::Null,
                )
                .unwrap_err(),
            );
            for e in [&local, &peer] {
                assert_eq!((e.0, e.1.as_str()), (403, "stats_forbidden"));
            }
            let pair = (local, peer);
            assert_eq!(
                baseline.get_or_insert_with(|| pair.clone()),
                &pair,
                "{mode} {query}"
            );
        }
    }
}

pub(super) fn stats_host() -> Host {
    let host = Host::with_seed(120, None, true, true);
    with_app(|app| {
        app.admit_stats_fixture();
        let g = app.sync_store().unwrap().generation;
        app.stats_v2_change("42", g, |a| {
            a.epoch = Some("1".into());
            a.rev = Some("3".into());
            a.last_pull_ms = Some(1);
            Ok(())
        })
        .unwrap();
        Ok(())
    })
    .unwrap();
    host
}

#[test]
fn stats_routes_bind_admission_to_transport_on_cache_hits_and_hide_private_errors() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = stats_host();
    let lan = Identity {
        token: with_app(|app| app.native_join_remote("", "test-lan".into())).unwrap(),
        loopback: false,
        client: "phone".into(),
    };
    let read = |id: &Identity, query: &str| {
        api::dispatch(
            &host.context,
            id,
            false,
            &Method::GET,
            "/api/stats/summary",
            query,
            Value::Null,
        )
    };
    assert_upgrade(read(&lan, "range=30d").unwrap_err());
    let account = "scope=account&range=all";
    assert_eq!(read(&lan, account).unwrap_err().code, "stats_forbidden");
    let remote = || {
        host.post("/api/internet-remote/state", json!({})).unwrap()["capabilities"]["stats_v2"]
            .clone()
    };
    assert_eq!(remote()["account"], false);
    assert!(remote().get("account_revision").is_none());
    let room = remote()["session_revision"].clone();
    assert!(room.is_string());
    assert_eq!(
        room,
        host.snapshot()["capabilities"]["stats_v2"]["session_revision"]
    );
    let share = |value| {
        with_app(|app| {
            let g = app.sync_store().unwrap().generation;
            app.stats_share("42", g, value).unwrap();
            Ok(())
        })
        .unwrap()
    };
    let epoch = "abcdefghijklmnopqrstuv";
    host.post(
        "/api/internet-remote/peer/open",
        json!({"peer_id":"test-peer","epoch":epoch,"profile":"viewer"}),
    )
    .unwrap();
    let envelope = |seq: u64, rev: &Value| {
        json!({"peer_id":"test-peer","lane":"bulk","message":json!({
        "v":1,"lane":"bulk","epoch":epoch,"seq":seq,"id":"123e4567-e89b-42d3-a456-426614174000",
        "kind":"stats.summary.v2","body":{"scope":"account","range":"all","access_revision":rev}
    }).to_string()})
    };
    let dispatch = "/api/internet-remote/dispatch";
    let stale = remote()["access_revision"].clone();
    assert_eq!(
        host.post(dispatch, envelope(1, &stale)).unwrap_err().code,
        "stats_forbidden"
    );
    share(true);
    let cap = remote();
    assert_eq!(cap["account"], true);
    assert!(cap["account_revision"].is_string());
    assert_eq!(cap["session_revision"], room);
    let rev = &cap["access_revision"];
    assert_ne!(rev, &stale);
    let changed = host.post(dispatch, envelope(2, &stale)).unwrap_err();
    assert_eq!(changed.code, "access_changed");
    let reply = host.post(dispatch, envelope(3, rev)).unwrap();
    assert_eq!(reply["data"], read(&lan, account).unwrap());
    assert_eq!(reply["data"]["schema"], 2);
    assert!(reply.get("_host_effect").is_none());
    assert!(
        api::dispatch(
            &host.context,
            &lan,
            true,
            &Method::POST,
            dispatch,
            "",
            envelope(4, rev)
        )
        .is_err()
    );
    let mut forged = host.identity.clone();
    forged.loopback = false;
    assert!(read(&forged, account).is_err());
    assert!(
        api::dispatch(
            &host.context,
            &lan,
            false,
            &Method::GET,
            "/api/user-sync",
            "",
            Value::Null
        )
        .is_err()
    );
    let mut invalid = envelope(4, rev);
    let mut message: Value = serde_json::from_str(invalid["message"].as_str().unwrap()).unwrap();
    message["body"]["singer"] = json!("unknown");
    invalid["message"] = json!(message.to_string());
    let bad = host.post(dispatch, invalid).unwrap_err();
    assert_eq!(bad.code, "invalid_stats_query");
    share(false);
    assert!(remote().get("account_revision").is_none());
    assert_eq!(remote()["session_revision"], room);
    assert_eq!(read(&lan, account).unwrap_err().code, "stats_forbidden");
    let denied = host.post(dispatch, envelope(5, rev)).unwrap_err();
    assert_eq!(denied.code, "stats_forbidden");
    host.post(
        "/api/internet-remote/peer/close",
        json!({"peer_id":"test-peer"}),
    )
    .unwrap();
    assert!(host.post(dispatch, envelope(6, rev)).is_err());
}
