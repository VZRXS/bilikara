// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::user_sync::AFTER_SETTINGS_COUNT;

const PATH: &str = "/api/user-sync";

fn get(host: &Host) -> Result<Value, ApiError> {
    api::dispatch(
        &host.context,
        &host.identity,
        true,
        &Method::GET,
        PATH,
        "",
        Value::Null,
    )
}

fn commit_data() {
    with_app(|app| {
        app.sync_change(|s| {
            s.status = "ready".into();
            Ok(())
        })?;
        let g = app.sync_store()?.generation;
        app.stats_v2_change("42", g, |a| {
            a.rev = Some("4".into());
            a.last_pull_ms = Some(4000);
            Ok(())
        })
        .unwrap();
        Ok(())
    })
    .unwrap();
}

fn changed(result: Result<Value, ApiError>) {
    let error = result.unwrap_err();
    assert_eq!((error.status, error.code.as_str()), (409, "access_changed"));
}

#[test]
fn get_retakes_the_full_summary_once_for_a_data_only_commit() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = stats_host();
    let before = get(&host).unwrap();
    AFTER_SETTINGS_COUNT.set(Some(commit_data));
    let fresh = get(&host).unwrap();
    assert_eq!(fresh, get(&host).unwrap());
    assert_eq!(fresh["access_revision"], before["access_revision"]);
    assert_ne!(
        fresh["stats_v2"]["revision"],
        before["stats_v2"]["revision"]
    );
    assert_eq!(fresh["status"], "ready");
    assert_eq!(fresh["stats_v2"]["rev"], "4");
    assert_eq!(fresh["stats_v2"]["as_of"], 4.0);
}

#[test]
fn get_rejects_a_second_commit_during_the_recount() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = stats_host();
    AFTER_SETTINGS_COUNT.set(Some(|| {
        commit_data();
        AFTER_SETTINGS_COUNT.set(Some(commit_data));
    }));
    changed(get(&host));
    assert!(
        AFTER_SETTINGS_COUNT.take().is_none(),
        "expected exactly one recount"
    );
}

fn switch_uid() {
    with_app(|app| {
        app.sync_change(|s| {
            s.login(Some("43".into()), "pending");
            Ok(())
        })
    })
    .unwrap();
}

fn relogin() {
    with_app(|app| {
        app.sync_change(|s| {
            s.login(Some("42".into()), "pending");
            Ok(())
        })
    })
    .unwrap();
}

fn share(enabled: bool) {
    with_app(|app| {
        let g = app.sync_store()?.generation;
        app.stats_share("42", g, enabled).unwrap();
        Ok(())
    })
    .unwrap();
}

fn lose_readiness() {
    with_app(|app| {
        let g = app.sync_store()?.generation;
        app.stats_v2_change("42", g, |a| {
            a.last_pull_ms = None;
            Ok(())
        })
        .unwrap();
        Ok(())
    })
    .unwrap();
}

#[test]
fn get_cannot_refresh_across_an_identity_permission_or_readiness_change() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for commit in [switch_uid, relogin, lose_readiness] {
        let host = stats_host();
        AFTER_SETTINGS_COUNT.set(Some(commit));
        changed(get(&host));
    }
    {
        let host = stats_host();
        share(true);
        AFTER_SETTINGS_COUNT.set(Some(|| share(false)));
        changed(get(&host));
    }
    let host = stats_host();
    AFTER_SETTINGS_COUNT.set(Some(|| {
        commit_data();
        AFTER_SETTINGS_COUNT.set(Some(switch_uid));
    }));
    changed(get(&host));
    assert!(AFTER_SETTINGS_COUNT.take().is_none());
}

#[test]
fn get_reauthorizes_the_host_before_publishing_the_recount() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = stats_host();
    AFTER_SETTINGS_COUNT.set(Some(|| {
        commit_data();
        AFTER_SETTINGS_COUNT.set(Some(|| {
            with_app(|app| {
                app.native().host_token.clear();
                Ok(())
            })
            .unwrap();
        }));
    }));
    assert_eq!(get(&host).unwrap_err().status, 403);
}

#[test]
fn a_finished_command_answers_with_the_latest_settings() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let post = |host: &Host, before: &Value, access: &Value| {
        host.post(
            PATH,
            json!({
                "action":"remote_account_records", "enabled":true,
                "generation":before["generation"], "expected_access_revision":access
            }),
        )
    };
    let commits: [fn(); 6] = [
        commit_data,
        lose_readiness,
        relogin,
        switch_uid,
        || share(false),
        // The switch starts a new generation.
        || {
            with_app(|app| {
                app.sync_change(|s| {
                    s.generation += 1;
                    Ok(())
                })
            })
            .unwrap();
        },
    ];
    for commit in commits {
        let host = stats_host();
        let before = get(&host).unwrap();
        AFTER_SETTINGS_COUNT.set(Some(commit));
        let reply = post(&host, &before, &before["access_revision"]).unwrap();
        assert!(AFTER_SETTINGS_COUNT.take().is_none());
        assert_eq!(reply, get(&host).unwrap());
    }

    // Once only, however often the reply is read again.
    let host = stats_host();
    let before = get(&host).unwrap();
    AFTER_SETTINGS_COUNT.set(Some(commit_data));
    let after = post(&host, &before, &before["access_revision"]).unwrap();
    assert_eq!(after["allow_remote_account_records"], true);
    let revision = |v: &Value| {
        let revision = v["stats_v2"]["revision"].as_str().unwrap();
        revision.parse::<u64>().unwrap()
    };
    assert_eq!(revision(&after), revision(&before) + 2);

    // A command that was refused has done nothing and says so.
    let host = stats_host();
    let before = get(&host).unwrap();
    changed(post(&host, &before, &json!("0")));
    assert_eq!(get(&host).unwrap(), before);

    // Nobody reads the settings who may no longer do so.
    AFTER_SETTINGS_COUNT.set(Some(|| {
        with_app(|app| {
            app.native().host_token.clear();
            Ok(())
        })
        .unwrap();
    }));
    let reply = post(&host, &before, &before["access_revision"]);
    assert_eq!(reply.unwrap_err().status, 403);
}

#[test]
fn a_name_from_the_statistics_is_listed_and_chosen_by_name() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = stats_host();
    let version = with_app(|app| {
        let g = app.sync_store()?.generation;
        app.stats_v2_change("42", g, |a| {
            let p = json!({"display_name":"Zoe","profile_rev":"1","last_used_ms":100});
            let id = "44444444-0000-4000-8000-000000000001".to_owned();
            a.profiles.insert(id, serde_json::from_value(p).unwrap());
            Ok(())
        })
        .unwrap();
        Ok(app.native_snapshot(true)?["session_users_version"].clone())
    })
    .unwrap();
    let before = get(&host).unwrap();
    let zoe = |v: &Value| {
        let rows = v["past_names"].as_array().unwrap();
        let mut rows = rows.iter().filter(|r| r["display_name"] == "Zoe");
        let row = rows.next().unwrap().clone();
        assert!(rows.next().is_none());
        row
    };
    assert!(zoe(&before).get("singer_id").is_none());
    let after = host
        .post(
            PATH,
            json!({"action":"bind","name":"Zoe","version":version,"generation":before["generation"]}),
        )
        .unwrap();
    assert!(zoe(&after)["member"].is_string());
    // v1 does not learn the name.
    assert!(zoe(&after).get("singer_id").is_none());
    assert_eq!(after["view"]["singers"], before["view"]["singers"]);
}

#[test]
fn only_the_host_reads_what_names_a_singer_across_revisions() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = stats_host();
    with_app(|app| {
        let g = app.sync_store()?.generation;
        app.stats_v2_change("42", g, |a| {
            for (i, name) in ["Zoe", "Yan"].into_iter().enumerate() {
                let p = json!({"display_name":name,"profile_rev":"1","last_used_ms":100});
                let id = format!("44444444-0000-4000-8000-00000000000{i}");
                a.profiles.insert(id, serde_json::from_value(p).unwrap());
            }
            Ok(())
        })
        .unwrap();
        Ok(())
    })
    .unwrap();
    share(true);
    let settings = get(&host).unwrap();
    let rows = settings["stats_v2"]["profiles"].as_array().unwrap();
    let refs: Vec<_> = rows.iter().map(|p| p["ref"].as_str().unwrap()).collect();
    assert_eq!(refs.len(), 2);

    let lan = Identity {
        token: with_app(|app| app.native_join_remote("", "phone".into())).unwrap(),
        loopback: false,
        client: "phone".into(),
    };
    let read = |path: &str, query: &str| {
        let get = &Method::GET;
        api::dispatch(&host.context, &lan, false, get, path, query, Value::Null)
    };
    assert!(read("/api/user-sync", "").is_err());
    let account = read("/api/stats/summary", "scope=account&range=all").unwrap();
    // The Remote does read both singers, by the handles of this revision.
    let listed = account["profiles"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    for p in listed {
        let keys: Vec<_> = p.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["handle", "label"]);
        assert!(rows.iter().any(|row| row["handle"] == p["handle"]));
    }
    let replies = [
        account,
        read("/api/stats/summary", "scope=session").unwrap(),
        read("/api/state", "").unwrap(),
        host.post("/api/internet-remote/state", json!({})).unwrap(),
    ];
    for reply in replies.map(|r| r.to_string()) {
        assert!(!reply.contains("\"ref\""));
        assert!(refs.iter().all(|r| !reply.contains(r)));
    }
}
