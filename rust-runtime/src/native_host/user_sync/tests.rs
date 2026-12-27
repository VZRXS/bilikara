// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::{execute_app_state, initialize_native_host};
use std::path::Path;
mod erase_wait;
mod new_names;

#[test]
fn deletion_evidence_requires_a_complete_unambiguous_id_list() {
    let id = "00000000-0000-4000-8000-000000000001";
    let row = json!({"singer_id":id,"name_updated_at":0});
    let cloud =
        json!({"singers":[row],"songs":[{"singer_id":id,"page":0}],"favlists":[],"sources":[]});
    let proof = Evidence::parse(&serde_json::to_vec(&cloud).unwrap()).unwrap();
    assert!(!proof.absent(id));
    assert!(!proof.absent(""));
    assert!(proof.absent("00000000-0000-4000-8000-000000000002"));
    for song in [
        json!({"singer_id":"00000000-0000-4000-8000-000000000002"}),
        json!({}),
        json!([id]),
        Value::Null,
    ] {
        let mut broken = cloud.clone();
        broken["songs"].as_array_mut().unwrap().push(song);
        assert!(Evidence::parse(&serde_json::to_vec(&broken).unwrap()).is_none());
    }
    for singers in [
        json!([{}]),
        json!([row, row]),
        json!([{"singer_id":"BAD"}]),
        Value::Null,
    ] {
        let mut broken = cloud.clone();
        broken["singers"] = singers;
        assert!(Evidence::parse(&serde_json::to_vec(&broken).unwrap()).is_none());
    }
    for document in [
        r#"[[],[],[],[]]"#,
        r#"{"singers":[],"songs":[{}],"favlists":[],"sources":[]}"#,
        r#"{"singers":[["00000000-0000-4000-8000-000000000001"]],"songs":[],"favlists":[],"sources":[]}"#,
        r#"{"singers":[],"songs":[],"favlists":[]}"#,
        r#"{"singers":[],"songs":[],"favlists":[],"sources":[]"#,
        r#"{"singers":[],"songs":[],"favlists":[],"sources":[],"next":null}"#,
        r#"{"singers":[{}],"singers":[],"songs":[],"favlists":[],"sources":[]}"#,
    ] {
        assert!(Evidence::parse(document.as_bytes()).is_none());
    }
}

#[test]
fn extract_uid_across_login_entries_and_pause_conflicts() {
    for (cookie, nav, expected) in [
        (
            "DedeUserID=42; SESSDATA=foo",
            Some("42"),
            Ok(Some("42".into())),
        ),
        ("SESSDATA=foo", Some("123"), Ok(Some("123".into()))),
        ("DedeUserID=42", None, Ok(Some("42".into()))),
        ("DedeUserID=42", Some("43"), Err(())),
        ("DedeUserID=42; DedeUserID=43", None, Err(())),
        ("DedeUserID=０１", None, Err(())),
        ("SESSDATA=foo", None, Ok(None)),
    ] {
        assert_eq!(extract(cookie, nav), expected);
    }
    for url in [
        "",
        "https://example.invalid/?key=x",
        "http://example.invalid",
        "https://example.invalid/v1",
    ] {
        assert_eq!(valid_root(url), None);
    }
}

#[test]
fn history_only_successful_restore_and_upload_each_advance_summary_as_of() {
    use crate::app_state::{AppStateRequest, AppStateSeed, native_session::GLOBAL_APP_TEST_LOCK};
    use crate::native_host::{stats::scoped, transport_concurrency_tests::http_context};
    use axum::{
        Json, Router,
        routing::{get, post},
    };

    // Exercise both real delivery commits separately. The synthetic node has
    // no credentials, external routes or background sync trigger.
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = Router::new()
        .route("/v1/users/42", get(|| async { Json(Rows::default()) }))
        .route(
            "/v1/users/42/merge",
            post(|| async { Json(json!({"ok":true})) }),
        );
    rt.spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let context = http_context(addr.port(), Arc::new(|_| None));
    let id = Identity {
        token: "test-host".into(),
        client: "history".into(),
        loopback: true,
    };
    let mut seed: AppStateSeed = serde_json::from_value(json!({
        "session_started_at":1,"updated_at":1,"session_played_file":"test.json"
    }))
    .unwrap();
    seed.user_sync.root = format!("http://{addr}");
    seed.user_sync.login(Some("42".into()), "ready");
    seed.user_sync.account_mut().unwrap().needs_pull = true;
    seed.user_sync.note_history_sync(1000);
    let g = seed.user_sync.generation;
    let mut fixture = AppState::default();
    fixture
        .native_execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(seed),
        })
        .unwrap();
    fixture.native().state_epoch = "history".into();
    fixture.native().host_token = id.token.clone();
    struct RestoreApp(AppState);
    impl Drop for RestoreApp {
        fn drop(&mut self) {
            let _ = with_app(|app| {
                std::mem::swap(app, &mut self.0);
                Ok(())
            });
        }
    }
    let _restore = RestoreApp(with_app(|app| Ok(std::mem::replace(app, fixture))).unwrap());
    let as_of = || {
        let read = with_app(|app| {
            let access = app.account_history()?.access;
            scoped::http(
                app,
                &id,
                &format!("scope=account&range=all&access_revision={access}"),
            )
        })
        .unwrap();
        read.finish(&context).unwrap()["sync"]["as_of"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(as_of(), 1.);
    deliver(g, true).unwrap();
    assert!(as_of() > 1.);

    // Distinct sentinel so even two receipts in the same millisecond are testable.
    change(g, |s| {
        let a = s.account_mut().unwrap();
        a.record(
            serde_json::from_value(json!({
                "singers":[{"singer_id":"77000000-0000-4000-8000-000000000001",
                    "display_name":"Alice","name_updated_at":1,"last_used_at":2}],
                "songs":[], "sources":[], "favlists":[]
            }))
            .unwrap(),
        );
        a.seal();
        s.note_history_sync(2000);
        Ok(())
    })
    .unwrap();
    assert_eq!(as_of(), 2.);
    deliver(g, false).unwrap();
    assert!(as_of() > 2.);
    assert!(with_app(|app| Ok(app.sync_store()?.accounts["42"].sealed.is_empty())).unwrap());
}

/// The v1 half of a deletion in the account statistics, over HTTP.
#[test]
fn a_statistics_deletion_removes_every_v1_singer_of_that_name() {
    use crate::app_state::{AppStateRequest, AppStateSeed, native_session::GLOBAL_APP_TEST_LOCK};
    use axum::{
        Json, Router,
        extract::{Path, State},
        http::StatusCode,
        routing::{delete, get, post},
    };
    #[derive(Default)]
    struct Node {
        rows: Rows,
        calls: Vec<String>,
        /// The next deletion fails. True: it was done all the same.
        fail: Option<bool>,
    }
    type Shared = Arc<std::sync::Mutex<Node>>;
    fn erase(node: &Shared, id: &str) -> StatusCode {
        let mut n = node.lock().unwrap();
        n.calls.push(id.into());
        let fail = n.fail.take();
        if fail != Some(false) {
            n.rows
                .singers
                .retain(|s| !id.is_empty() && s.singer_id != id);
        }
        if fail.is_some() {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::OK
        }
    }
    fn merge(node: &Shared, rows: &Value) -> StatusCode {
        let mut n = node.lock().unwrap();
        if n.fail.take().is_some() {
            return StatusCode::SERVICE_UNAVAILABLE;
        }
        for row in rows["singers"].as_array().unwrap() {
            let old = n.rows.singers.iter_mut();
            let mut old = old.filter(|s| s.singer_id == row["singer_id"]);
            *old.next().unwrap() = serde_json::from_value(row.clone()).unwrap();
        }
        StatusCode::OK
    }
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let node = Shared::default();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let ok = |status| (status, Json(json!({"ok":true})));
    let routes =
        Router::new()
            .route(
                "/v1/users/42",
                get(|State(n): State<Shared>| async move { Json(n.lock().unwrap().rows.clone()) })
                    .delete(move |State(n): State<Shared>| async move { ok(erase(&n, "")) }),
            )
            .route(
                "/v1/users/42/singers/{id}",
                delete(
                    move |State(n): State<Shared>, Path(id): Path<String>| async move {
                        ok(erase(&n, &id))
                    },
                ),
            )
            .route(
                "/v1/users/42/merge",
                post(
                    move |State(n): State<Shared>, Json(rows): Json<Value>| async move {
                        ok(merge(&n, &rows))
                    },
                ),
            )
            .with_state(node.clone());
    rt.spawn(async move { axum::serve(listener, routes).await.unwrap() });

    let mut seed: AppStateSeed = serde_json::from_value(json!({
        "session_started_at":1,"updated_at":1,"session_played_file":"test.json"
    }))
    .unwrap();
    seed.user_sync.root = root.clone();
    seed.user_sync.login(Some("42".into()), "ready");
    seed.stats_v2 = Some(Default::default());
    let g = seed.user_sync.generation;
    let mut fixture = AppState::default();
    fixture
        .native_execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(seed),
        })
        .unwrap();
    fixture.admit_stats_fixture();
    struct RestoreApp(AppState);
    impl Drop for RestoreApp {
        fn drop(&mut self) {
            let _ = with_app(|app| {
                std::mem::swap(app, &mut self.0);
                Ok(())
            });
        }
    }
    let _restore = RestoreApp(with_app(|app| Ok(std::mem::replace(app, fixture))).unwrap());

    let id = |n: u32| format!("66000000-0000-4000-8000-{n:012}");
    let i = stats_v2::cloud::Identity {
        uid: "42".into(),
        generation: g,
        root,
    };
    // An accepted deletion in the statistics leaves this behind.
    let accepted = |name: Option<&str>| {
        let names = name.map(|n| [n.to_owned()].into());
        with_app(|app| {
            app.stats_v2_change("42", g, |a| {
                a.delivery.legacy = Some(stats_v2::delivery::Legacy::new(names));
                Ok(())
            })
            .map_err(|_| unavailable())
        })
        .unwrap();
    };
    let left = || {
        with_app(|app| {
            let legacy = &app.stats_v2_store().unwrap().accounts["42"].delivery.legacy;
            Ok(legacy
                .as_ref()
                .map(|l| l.ids.clone().unwrap_or_default().len()))
        })
        .unwrap()
    };
    let people = |names: &[(u32, &str)]| {
        let rows = names
            .iter()
            .map(|(n, name)| json!({"singer_id":id(*n),"display_name":name,"name_updated_at":1,"last_used_at":2}))
            .collect::<Vec<_>>();
        let mut n = node.lock().unwrap();
        n.rows = serde_json::from_value(json!({"singers":rows})).unwrap();
        n.calls.clear();
    };
    let mirror = || {
        with_app(|app| {
            let s = app.sync_store()?;
            assert!(s.pending_target().is_none());
            let singers = &s.accounts["42"].view.singers;
            Ok(singers
                .iter()
                .map(|s| s.display_name.clone())
                .collect::<Vec<_>>())
        })
        .unwrap()
    };

    // This Host has never read them. "é" was written in two ways.
    people(&[(1, "Rene\u{301}"), (2, "Bob"), (3, "Ren\u{e9}")]);
    accepted(Some("Ren\u{e9}"));
    for _ in 0..2 {
        // Refused twice. Nothing is gone, and the list is not read again.
        node.lock().unwrap().fail = Some(false);
        assert!(erase_names(&i).is_err());
        assert_eq!(left(), Some(2));
    }
    // Somebody new with that name is not concerned: the list is complete.
    node.lock().unwrap().rows.singers.push(
        serde_json::from_value(json!({"singer_id":id(4),"display_name":"Ren\u{e9}",
            "name_updated_at":1,"last_used_at":2}))
        .unwrap(),
    );
    erase_names(&i).unwrap();
    assert_eq!(left(), None);
    let names = |n: &Shared| {
        let n = n.lock().unwrap();
        n.rows
            .singers
            .iter()
            .map(|s| s.singer_id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&node), [id(2), id(4)]);
    assert!(!mirror().is_empty());

    // Done on the server, but the reply was lost: not sent a second time.
    people(&[(1, "Bob"), (2, "Eve")]);
    accepted(Some("Bob"));
    node.lock().unwrap().fail = Some(true);
    assert!(erase_names(&i).is_err());
    assert_eq!(left(), Some(1));
    erase_names(&i).unwrap();
    assert_eq!(left(), None);
    assert_eq!(node.lock().unwrap().calls, [id(1)]);
    assert_eq!(mirror(), ["Eve"]);

    // An older deletion of somebody else was done, and its reply was lost. It
    // says nothing about this one.
    people(&[(1, "Rob"), (5, "Eve")]);
    accepted(Some("Rob"));
    node.lock().unwrap().fail = Some(false);
    assert!(erase_names(&i).is_err());
    change(g, |s| {
        s.account_mut().unwrap().pending_delete = None;
        Ok(s.begin_delete(&id(5)))
    })
    .unwrap();
    node.lock().unwrap().rows.singers.pop();
    erase_names(&i).unwrap();
    assert!(node.lock().unwrap().rows.singers.is_empty());
    assert_eq!(node.lock().unwrap().calls, [id(1), id(1)]);

    // Nobody has the name in v1.
    people(&[(2, "Eve")]);
    accepted(Some("Bob"));
    erase_names(&i).unwrap();
    assert_eq!(left(), None);
    assert!(node.lock().unwrap().calls.is_empty());

    accepted(None);
    erase_names(&i).unwrap();
    assert_eq!(left(), None);
    assert!(node.lock().unwrap().rows.singers.is_empty() && mirror().is_empty());
    assert_eq!(node.lock().unwrap().calls.last().unwrap(), "");

    // Previous names that followed a rename are sent again after a failure.
    // From then on a deletion on any Host finds them.
    people(&[(1, "Bob"), (2, "Eve")]);
    dispatch(g, "restore").unwrap();
    let settled = || with_app(|app| Ok(app.sync_store()?.names_settled())).unwrap();
    assert!(settled());
    change(g, |s| {
        s.rename_all("Bob", "Rob", 9);
        Ok(())
    })
    .unwrap();
    let on_server = || node.lock().unwrap().rows.singers[0].display_name.clone();
    node.lock().unwrap().fail = Some(false);
    assert!(deliver(g, false).is_err());
    assert!(deliver(g, false).is_err(), "the pause of v1 applies");
    assert_eq!((on_server(), settled()), ("Bob".to_owned(), false));
    change(g, |s| {
        s.account_mut().unwrap().network_retry_at = 0;
        Ok(())
    })
    .unwrap();
    deliver(g, false).unwrap();
    assert_eq!((on_server(), settled()), ("Rob".to_owned(), true));
    accepted(Some("Rob"));
    // The first of the two uploads may still arrive after this deletion.
    assert!(erase_names(&i).unwrap_err().waits);
    assert_eq!(left(), Some(1));
    with_app(|app| {
        app.sync_runtime()?.end_wait();
        Ok(())
    })
    .unwrap();
    erase_names(&i).unwrap();
    assert_eq!(node.lock().unwrap().calls, [id(1)]);
    assert_eq!(names(&node), [id(2)]);
    assert_eq!(mirror(), ["Eve"]);
}

#[test]
fn disabled_and_unconfigured_block_dispatch_before_http() {
    let mut store = Store::default();
    store.login(Some("42".into()), "pending");
    assert!(check(&store, store.generation).is_err());
    store.root = "https://example.invalid".into();
    store.account_mut().unwrap().disable();
    assert!(check(&store, store.generation).is_err());
}

fn api(host: &NativeHost, path: &str, body: Option<Value>) -> Value {
    let reply = host
        .json_client()
        .execute(NativeJsonRequest {
            method: if body.is_some() { "POST" } else { "GET" }.into(),
            path: path.into(),
            client_id: "sync-e2e".into(),
            body,
        })
        .unwrap();
    assert_eq!(reply.status, 200, "{path}: {}", reply.body);
    reply.body["data"].clone()
}
fn command(mut value: Value) {
    value["schema_version"] = json!(1);
    if value["command"] != "shutdown" {
        value["now"] = json!(now());
    }
    let response = execute_app_state(serde_json::from_value(value).unwrap());
    assert!(response.error().is_none(), "{:?}", response.error());
}
fn host(directory: &Path) -> NativeHost {
    fixture_host(directory, false)
}
fn fixture_host(directory: &Path, isolated_v5: bool) -> NativeHost {
    std::fs::create_dir_all(directory).unwrap();
    for (name, data) in [
        (
            "bilibili-login.json",
            json!({"schema_version":1,"cookie":"DedeUserID=42; SESSDATA=test; bili_jct=test"}),
        ),
        ("native-library-defaults.json", json!({"schema_version":1})),
        (
            "gatcha_uids.json",
            json!({"schema_version":2,"uids":[],"profiles":{}}),
        ),
    ] {
        std::fs::write(directory.join(name), data.to_string()).unwrap();
    }
    open_host(directory, isolated_v5)
}
fn open_host(directory: &Path, isolated_v5: bool) -> NativeHost {
    let seed = serde_json::from_value(
        json!({"session_started_at":1,"updated_at":1,"session_played_file":"native.json"}),
    )
    .unwrap();
    let response = if isolated_v5 {
        // The services of these cases are not on the list and know only v1.
        service::ONLY_NAMED.store(true, Ordering::Release);
        with_app(|app| {
            Ok(app.initialize_mode(
                directory,
                seed,
                crate::native_host_storage::Mode::IsolatedV5,
            ))
        })
        .unwrap()
    } else {
        initialize_native_host(directory, seed)
    };
    assert!(response.error().is_none(), "{:?}", response.error());
    NativeHost::start(directory, Arc::new(|_| None)).unwrap()
}
#[test]
#[ignore = "requires the local login and sync fixtures in tests/user_sync_e2e.test.mjs"]
fn login_expiry() {
    use crate::bilibili_service::BilibiliHttpClient;
    use std::fs;
    let directory = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    let ca = fs::read(directory.join("certs/ca.pem")).unwrap();
    crate::http_client::TEST_ROOT
        .set(reqwest::Certificate::from_pem(&ca).unwrap())
        .unwrap();
    let h = host(&directory);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
    perform_first_song(&h);
    let current = api(&h, "/api/state", None)["current_item"]["id"].clone();
    with_app(|app| {
        app.sync_change(|s| {
            s.account_mut().unwrap().seal();
            Ok(())
        })
    })
    .unwrap();
    drop(h);
    command(json!({"command":"shutdown"}));

    let path = directory.join("bilibili-login.json");
    let saved = json!({"schema_version":1,"cookie":"SESSDATA=expired; bili_jct=test"}).to_string();
    fs::write(&path, &saved).unwrap();
    // An unclear check leaves the login and the owner of requested songs alone.
    let h = open_host(&directory, false);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "conflict");
    assert_eq!(api(&h, "/api/state", None)["bbdown"]["logged_in"], true);
    let items = with_app(|app| Ok(json!(app.sync_store()?)["items"].clone())).unwrap();
    assert_eq!(items[current.as_str().unwrap()]["uid"], "42");
    drop(h);
    command(json!({"command":"shutdown"}));
    let h = open_host(&directory, false);
    let sync = || api(&h, "/api/user-sync", None);
    let login = || api(&h, "/api/state", None)["bbdown"].clone();
    let start = |force| api(&h, "/api/bbdown/login/start", Some(json!({"force":force})));
    let expired = || {
        let b = login();
        assert_eq!(b["logged_in"], false);
        assert_eq!(b["login"]["logged_in"], false);
        assert_eq!(b["login"]["state"], "failed");
        assert_eq!(b["login"]["message"], "登录已过期，请重新扫码");
        assert_eq!(sync()["status"], "signedOut");
        assert!(
            with_app(|app| Ok(app.native_snapshot(false)?["bbdown"].get("login").is_none()))
                .unwrap()
        );
    };
    wait(|| matches!(sync()["status"].as_str(), Some("conflict" | "signedOut")));
    api(
        &h,
        "/api/session/startup-choice",
        Some(json!({"choice":"continue"})),
    );
    expired();
    assert_sync_denied(&h);
    start(false);
    wait(|| login()["login"]["state"] == "waiting");
    let web = |op, body: Value| super::super::login::web_login(&h.context, op, &body).unwrap();
    let next = web("begin", json!({}));
    web("cancel", next);
    assert_eq!(login()["logged_in"], false);
    assert_eq!(login()["login"]["state"], "failed");
    assert!(fs::read_to_string(&path).unwrap() == saved);
    start(true);
    wait(|| sync()["status"] == "ready");
    assert_eq!(sync()["uid"], "42");
    assert_eq!(login()["logged_in"], true);
    assert_room_names(&h);
    with_app(|app| {
        let s = app.sync_store()?;
        assert!(s.accounts["42"].sealed.is_empty());
        assert_eq!(json!(s)["items"][current.as_str().unwrap()]["uid"], "42");
        Ok(())
    })
    .unwrap();
    let client = with_app(|app| Ok(app.native().cookie.clone())).unwrap();
    let api_client =
        BilibiliHttpClient::new(&client, "test", "https://www.bilibili.com/", 5000).unwrap();
    for i in 0..7 {
        let url = format!("https://api.bilibili.com/x/v3/fav/folder/info?bad={i}");
        let _ = api_client.get_api_json(&url, "fixture");
        assert_eq!(login()["logged_in"], true);
    }
    let generation = sync()["generation"].as_u64().unwrap();
    for i in 0..4 {
        let url = format!("https://api.bilibili.com/x/v3/fav/folder/info?probe={i}");
        let _ = api_client.get_api_json(&url, "fixture");
        wait(|| with_app(|app| Ok(app.native().login_checks.retry_at.is_some())).unwrap());
        let _ = api_client.get_api_json(&format!("{url}&repeat"), "fixture");
        assert_eq!(login()["logged_in"], true);
        with_app(|app| {
            // Advance past the cooldown without sleeping for ten minutes.
            app.native().login_checks.retry_at = None;
            Ok(())
        })
        .unwrap();
    }
    std::thread::scope(|scope| {
        for i in 0..4 {
            let client = &api_client;
            scope.spawn(move || {
                let url = format!("https://api.bilibili.com/x/v3/fav/folder/info?media_id={i}");
                assert_eq!(
                    client.get_api_json(&url, "fixture").unwrap_err().api_code,
                    Some(-101)
                );
            });
        }
    });
    wait(|| login()["logged_in"] == false);
    expired();
    assert_eq!(sync()["generation"], generation + 1);
    start(false);
    wait(|| sync()["status"] == "ready");
    assert_eq!(sync()["uid"], "77");
    assert_room_names(&h);
    let _ = api_client.get_api_json(
        "https://api.bilibili.com/x/v3/fav/folder/info?late",
        "fixture",
    );
    assert_eq!(login()["logged_in"], true);
    assert!(sync()["view"]["songs"].as_array().unwrap().is_empty());
    let cookie = with_app(|app| Ok(app.native().cookie.clone())).unwrap();
    let request =
        serde_json::from_value(json!({"bvid":"BV1xx411c7mD","cid":987,"cookie":cookie})).unwrap();
    // Keep candidate validation in flight while the previous login expires.
    let host = h.json_client();
    std::thread::scope(|scope| {
        let candidate = scope.spawn(move || {
            host.execute(NativeJsonRequest {
                method: "POST".into(),
                path: "/api/config/cookie".into(),
                client_id: "sync-e2e".into(),
                body: Some(json!({"sessdata":"candidate","bili_jct":"test"})),
            })
            .unwrap()
            .status
        });
        wait(|| directory.join("validating").exists());
        assert_eq!(
            crate::bilibili_service::fetch_dash_playurl(&request)
                .unwrap_err()
                .api_code,
            Some(-101)
        );
        wait(|| login()["logged_in"] == false);
        expired();
        fs::write(directory.join("resume"), []).unwrap();
        assert_eq!(candidate.join().unwrap(), 200);
    });
    wait(|| sync()["status"] == "ready");
    assert_eq!(sync()["uid"], "42");
    assert_eq!(login()["logged_in"], true);
    drop(h);
    command(json!({"command":"shutdown"}));
}

fn wait(mut f: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(std::time::Instant::now() < end, "Host sync timeout");
        thread::sleep(Duration::from_millis(40));
    }
}
// The next look at an open deletion is only due when no upload can arrive.
fn held() -> bool {
    let soon = std::time::Instant::now() + Duration::from_secs(60);
    with_app(|app| Ok(app.sync_store()?.deletion.next.is_some_and(|t| t > soon))).unwrap()
}
// Two minutes later. Only the age of the test's own upload changes.
fn after_the_wait() {
    with_app(|app| {
        app.sync_runtime()?.age_uploads(Duration::from_secs(121));
        network_recovered(app);
        Ok(())
    })
    .unwrap();
}
#[test]
#[ignore = "requires the scripted loopback responses in tests/user_sync_e2e.test.mjs"]
fn automatic_reconciliation() {
    let directory = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    let case = std::env::var("BILIKARA_TEST_RECONCILE_CASE").unwrap();
    let h = host(&directory);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
    let state = api(&h, "/api/user-sync", None);
    assert!(state.get("delete_state").is_none());
    let snapshot = |h: &NativeHost| api(h, "/api/state", None)["user_sync"].clone();
    assert!(snapshot(&h).get("delete_state").is_none());
    assert_eq!(state["delete_id"], 0);
    assert_eq!(snapshot(&h)["delete_id"], 0);
    let epoch = api(&h, "/api/state", None)["state_epoch"].clone();
    let action = if matches!(case.as_str(), "clear" | "busy_clear") {
        "clear"
    } else {
        "delete"
    };
    let g = state["generation"].as_u64().unwrap();
    let request = |action: &str, index: usize| NativeJsonRequest {
        method: "POST".into(),
        path: "/api/user-sync".into(),
        client_id: "sync-e2e".into(),
        body: Some(json!({"action":action,"generation":g,
            "singer_id":state["view"]["singers"][index]["singer_id"]})),
    };
    let send = |action: &str| h.json_client().execute(request(action, 0)).unwrap().body;
    let archive = || {
        change(g, |s| {
            let a = s.account_mut().unwrap();
            a.record(serde_json::from_value(json!({
                "singers":[{"singer_id":"00000000-0000-4000-8000-000000000002","display_name":"other","name_updated_at":1,"last_used_at":1}],
                "songs":[{"singer_id":"00000000-0000-4000-8000-000000000002","event_id":"00000000-0000-4000-8000-000000000003","bvid":"BV1xx411c7mD","page":1,"ended_at":1}]
            })).unwrap());
            a.seal();
            Ok(())
        }).unwrap();
    };
    // The same provisional profile is a valid match on a normal restore.
    // A restart with an uncertain batch or either deletion read must keep it.
    if case.starts_with("names_") {
        archive();
        let h = match case.as_str() {
            "names_restart" => {
                // A completed login pull left needs_pull=false on disk. Only
                // Host startup can mark this head batch as potentially sent.
                assert!(!with_app(|app| Ok(app.sync_store()?.accounts["42"].needs_pull)).unwrap());
                drop(h);
                command(json!({"command":"shutdown"}));
                host(&directory)
            }
            "names_normal" => {
                dispatch(g, "restore").unwrap();
                h
            }
            "names_check" | "names_followup" | "names_kept" => {
                change(g, |s| {
                    let a = s.account_mut().unwrap();
                    if case == "names_check" {
                        // Keep the timer out of the manual check.
                        a.background_until =
                            Some(std::time::Instant::now() + Duration::from_secs(60));
                    } else {
                        a.needs_pull = true;
                    }
                    Ok(())
                })
                .unwrap();
                assert_eq!(send("delete")["code"], "user_sync_delete_pending");
                if case == "names_check" {
                    with_app(|app| {
                        app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
                        Ok(())
                    })
                    .unwrap();
                    dispatch(g, "restore").unwrap();
                }
                h
            }
            _ => unreachable!(),
        };
        wait(|| {
            let data = api(&h, "/api/user-sync", None);
            data["status"] == "ready" && data["unsent_songs"] == 0
        });
        let data = api(&h, "/api/user-sync", None);
        if !matches!(case.as_str(), "names_normal" | "names_restart") {
            assert_eq!(data["delete_state"], "kept");
        }
        let view = &data["view"];
        let normal = case == "names_normal";
        assert_eq!(
            view["singers"].as_array().unwrap().len(),
            if normal { 2 } else { 3 },
            "{case}: unexpected merge"
        );
        assert_eq!(view["songs"].as_array().unwrap().len(), 1);
        assert_eq!(
            view["songs"][0]["singer_id"],
            if normal {
                "00000000-0000-4000-8000-000000000004"
            } else {
                "00000000-0000-4000-8000-000000000002"
            }
        );
        return;
    }
    if case.starts_with("elsewhere") {
        // Both have a song that was not uploaded. Another device deletes the
        // one that the service knew; the other has never been there.
        const NEW: &str = "00000000-0000-4000-8000-000000000009";
        change(g, |s| {
            let a = s.account_mut().unwrap();
            for (id, event) in [("00000000-0000-4000-8000-000000000002", 4), (NEW, 3)] {
                a.record(serde_json::from_value(json!({
                    "singers":[{"singer_id":id,"display_name":id,"name_updated_at":1,"last_used_at":1}],
                    "songs":[{"singer_id":id,"event_id":format!("00000000-0000-4000-8000-{event:012}"),"bvid":"BV1xx411c7mD","page":1,"ended_at":1}]
                })).unwrap());
            }
            a.seal();
            Ok(())
        })
        .unwrap();
        let first = send("delete");
        assert_eq!(first["code"], "user_sync_delete_pending", "{first}");
        if case == "elsewhere_restore" {
            // A restore settles the deletion before the background check does.
            with_app(|app| {
                app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
                Ok(())
            })
            .unwrap();
            dispatch(g, "restore").unwrap();
        }
        let state = || api(&h, "/api/user-sync", None);
        wait(|| state()["status"] == "ready" && state()["unsent_songs"] == 0);
        let result = state();
        assert_eq!(result["delete_state"], "kept");
        let mut ids: Vec<_> = result["view"]["singers"]
            .as_array()
            .unwrap()
            .iter()
            .collect();
        ids.sort_by_key(|row| row["singer_id"].to_string());
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[1]["singer_id"], NEW);
        assert_eq!(result["view"]["songs"].as_array().unwrap().len(), 1);
        return;
    }
    if case.starts_with("local_") {
        // The target has never been seen on the service, and the answer to its
        // deletion is lost.
        const NEW: &str = "00000000-0000-4000-8000-000000000002";
        let clear = case.starts_with("local_clear");
        let click = |clear: bool| {
            let body =
                json!({"action":if clear {"clear"} else {"delete"},"generation":g,"singer_id":NEW});
            let client = h.json_client();
            client
                .execute(NativeJsonRequest {
                    method: "POST".into(),
                    path: "/api/user-sync".into(),
                    client_id: "sync-e2e".into(),
                    body: Some(body),
                })
                .unwrap()
                .body
        };
        if !clear {
            change(g, |s| {
                let a = s.account_mut().unwrap();
                let mut rows = json!({
                    "singers":[{"singer_id":NEW,"display_name":"new","name_updated_at":1,"last_used_at":1}],
                    "songs":[{"singer_id":NEW,"event_id":"00000000-0000-4000-8000-000000000005","bvid":"BV1xx411c7mD","page":1,"ended_at":1}]
                });
                if case == "local_gone" {
                    rows["songs"].as_array_mut().unwrap().push(json!({"singer_id":"00000000-0000-4000-8000-000000000001",
                        "event_id":"00000000-0000-4000-8000-000000000003","bvid":"BV1xx411c7mD","page":1,"ended_at":1}));
                }
                a.record(serde_json::from_value(rows).unwrap());
                a.seal();
                Ok(())
            })
            .unwrap();
        }
        if case == "local_late" {
            // This upload has no answer either, so it may arrive at any time.
            assert_eq!(deliver(g, false).unwrap_err().code, "user_sync_network");
        }
        let first = click(clear);
        assert_eq!(first["code"], "user_sync_delete_pending", "{first}");
        assert_eq!(first["delete_id"], 1);
        if case == "local_late" {
            wait(held);
            // The network comes back during the wait: nothing is read for it.
            with_app(|app| {
                app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
                network_recovered(app);
                Ok(())
            })
            .unwrap();
            thread::sleep(Duration::from_millis(300));
            assert!(held());
            let now = snapshot(&h);
            assert_eq!(now["delete_state"], "pending");
            assert_eq!(now["unsent_songs"], 1);
            let same = click(false);
            assert_eq!(same["code"], "user_sync_delete_pending", "{same}");
            assert_eq!(same["delete_id"], 1);
            let other = click(true);
            assert_eq!(other["code"], "user_sync_delete_busy", "{other}");
            assert!(other.get("delete_id").is_none());
            assert_eq!(snapshot(&h)["delete_state"], "pending");
            after_the_wait();
        }
        wait(|| snapshot(&h)["delete_state"] != "pending");
        drop(DELIVERY.lock().unwrap());
        let kept = case == "local_clear_kept";
        let result = api(&h, "/api/user-sync", None);
        assert_eq!(result["delete_id"], 1);
        assert_eq!(
            result["delete_state"],
            if kept { "kept" } else { "removed" }
        );
        assert_eq!(result["status"], "ready");
        assert_eq!(result["unsent_songs"], 0);
        assert_eq!(
            result["view"]["favlists"].as_array().unwrap().len(),
            usize::from(kept)
        );
        let singers = result["view"]["singers"].as_array().unwrap();
        assert_eq!(singers.len(), usize::from(!clear));
        assert!(singers.iter().all(|row| row["singer_id"] != NEW));
        return;
    }
    if case == "changed" {
        let client = h.json_client();
        let req = request(action, 0);
        let join = thread::spawn(move || client.execute(req).unwrap().body);
        wait(|| directory.join("reading").exists());
        api(
            &h,
            "/api/user-sync",
            Some(json!({"action":"toggle","generation":g,"enabled":false})),
        );
        let err = join.join().unwrap();
        assert_eq!(err["code"], "user_sync_changed");
        assert_eq!(err["delete_id"], 1);
        assert!(snapshot(&h).get("delete_id").is_none());
        return;
    }
    if case == "resume_manual" {
        archive();
    }
    if case.starts_with("save_") {
        with_app(|app| {
            app.sync_runtime()?.account_mut().unwrap().background_until =
                Some(std::time::Instant::now() + Duration::from_secs(60));
            Ok(())
        })
        .unwrap();
    }
    let first = send(action);
    if case.starts_with("save_") {
        let file = directory.join("host-state.json");
        let saved = directory.join("saved");
        let err = if case == "save_after" {
            first
        } else {
            std::fs::rename(&file, &saved).unwrap();
            std::fs::create_dir(&file).unwrap();
            send("clear")
        };
        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(saved, file).unwrap();
        assert_eq!(err["code"], "user_sync_save_failed", "{err}");
        assert_eq!(
            err.get("delete_id"),
            (case == "save_after").then_some(&json!(1))
        );
        let now = snapshot(&h);
        assert_eq!(now["delete_id"], 1);
        assert_eq!(
            now["delete_state"],
            if case == "save_new" {
                "removed"
            } else {
                "pending"
            }
        );
        return;
    }
    if matches!(case.as_str(), "resume_manual" | "successive") {
        assert_eq!(first["data"]["delete_id"], 1, "{first}");
        assert_eq!(first["data"]["status"], "ready");
        if case == "successive" {
            let clear = send("clear");
            assert_eq!(clear["data"]["delete_id"], 2);
            assert_eq!(snapshot(&h)["delete_id"], 2);
        }
        return;
    }
    assert_eq!(first["delete_id"], 1, "{first}");
    if case.starts_with("busy") {
        let other = send(if action == "clear" { "delete" } else { "clear" });
        assert_eq!(other["code"], "user_sync_delete_busy");
        assert!(other.get("delete_id").is_none());
        assert!(other["retry_after_seconds"].as_u64().unwrap() > 0);
        let same = send(action);
        assert_eq!(same["code"], "user_sync_delete_pending");
        assert_eq!(same["delete_id"], 1);
        assert_eq!(snapshot(&h)["delete_state"], "pending");
        return;
    }
    if case == "refused_unsaved" {
        // The automatic repeat is refused while the checkpoint cannot be
        // written. The question stays open, but nothing may be sent again.
        let saved = directory.join("saved");
        wait(|| saved.exists());
        let lock = DELIVERY.lock().unwrap();
        let file = directory.join("host-state.json");
        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(saved, file).unwrap();
        with_app(|app| {
            let s = app.sync_runtime()?;
            assert_eq!(
                s.pending_target(),
                Some("00000000-0000-4000-8000-000000000001")
            );
            s.account_mut().unwrap().network_retry_at = 0;
            network_recovered(app);
            Ok(())
        })
        .unwrap();
        drop(lock);
        wait(|| snapshot(&h)["delete_state"] == "kept");
        assert_eq!(api(&h, "/api/user-sync", None)["view"], state["view"]);
        return;
    }
    if case.starts_with("conflict") {
        let client = h.json_client();
        let b = request("delete", 1);
        let join = thread::spawn(move || client.execute(b).unwrap().body);
        wait(|| directory.join("reading").exists());
        let a = send("delete");
        let b = join.join().unwrap();
        if case == "conflict_lost" {
            // The other deletion is open now. This click asked about the
            // first one, so it neither checks nor deletes anything.
            assert_eq!(b["code"], "user_sync_delete_pending", "{b}");
            assert_eq!(b["delete_id"], 2);
            assert_eq!(a["code"], "user_sync_changed", "{a}");
            assert_eq!(snapshot(&h)["delete_id"], 2);
            return;
        }
        assert_eq!(b["data"]["delete_id"], 2);
        assert_eq!(a["code"], "user_sync_changed", "{a}");
        assert_ne!(a["delete_id"], 2);
        let after = api(&h, "/api/user-sync", None);
        assert_eq!(after["delete_id"], 2);
        assert_eq!(
            after["view"]["singers"],
            json!([state["view"]["singers"][0]])
        );
        return;
    }
    if case.starts_with("resume_") {
        archive();
        deliver(g, false).unwrap();
        assert_eq!(snapshot(&h)["unsent_songs"], 1);
        if case.starts_with("resume_click_") {
            // Settle by a manual click while the failed DELETE's network
            // deadline still blocks automatic delivery. The song belongs to
            // neither of the two deletion targets.
            assert_eq!(first["code"], "user_sync_delete_pending");
            assert!(
                with_app(|app| Ok(app.sync_store()?.accounts["42"].network_retry_at > ms()))
                    .unwrap()
            );
            let index = usize::from(case == "resume_click_other");
            let reply = h
                .json_client()
                .execute(request("delete", index))
                .unwrap()
                .body;
            let data = &reply["data"];
            assert_eq!(data["delete_state"], "removed", "{reply}");
            assert_eq!(
                data["delete_id"],
                if case == "resume_click_removed" { 1 } else { 2 }
            );
            assert_eq!(data["status"], "ready");
            assert_eq!(data["unsent_songs"], 0);
            assert_eq!(snapshot(&h)["unsent_songs"], 0);
            return;
        }
    }
    if matches!(case.as_str(), "needs_pull" | "retry_pull") {
        change(g, |s| {
            s.account_mut().unwrap().needs_pull = true;
            Ok(())
        })
        .unwrap();
    }
    let pending =
        || with_app(|app| Ok(app.sync_store()?.accounts["42"].pending_delete.is_some())).unwrap();
    if case == "refused" {
        assert_eq!(first["code"], "user_sync_rejected");
        assert!(!pending());
        thread::sleep(Duration::from_millis(2300));
    } else {
        assert_eq!(first["code"], "user_sync_delete_pending");
        assert!(pending());
        assert_eq!(api(&h, "/api/user-sync", None)["delete_state"], "pending");
        assert_eq!(snapshot(&h)["delete_state"], "pending");
    }
    if matches!(
        case.as_str(),
        "off_during_read" | "manual_during_read" | "manual_refused" | "during_write" | "logout"
    ) {
        wait(|| directory.join("reading").exists());
    }
    let h = match case.as_str() {
        "restart" => {
            drop(h);
            command(json!({"command":"shutdown"}));
            let h = host(&directory);
            assert_ne!(api(&h, "/api/state", None)["state_epoch"], epoch);
            assert_eq!(snapshot(&h)["generation"], g);
            h
        }
        "off" | "off_during_read" | "logout" => {
            if case == "logout" {
                with_app(|app| {
                    app.native().cookie.clear();
                    login(&h.context, app, None, false)
                })
                .unwrap();
                assert!(
                    api(&h, "/api/user-sync", None)
                        .get("delete_state")
                        .is_none()
                );
            } else {
                let off = api(
                    &h,
                    "/api/user-sync",
                    Some(json!({"action":"toggle","generation":g,"enabled":false})),
                );
                assert!(off.get("delete_state").is_none());
            }
            thread::sleep(Duration::from_millis(2400));
            assert!(pending());
            assert!(snapshot(&h).get("delete_state").is_none());
            assert!(snapshot(&h).get("delete_id").is_none());
            assert!(snapshot(&h).get("unsent_songs").is_none());
            drop(h);
            command(json!({"command":"shutdown"}));
            return;
        }
        "manual_refused" | "during_write" => {
            let reply = h
                .json_client()
                .execute(NativeJsonRequest {
                    method: "POST".into(),
                    path: "/api/user-sync".into(),
                    client_id: "sync-e2e".into(),
                    body: Some(json!({"action":"delete","generation":g,
                    "singer_id":state["view"]["singers"][0]["singer_id"]})),
                })
                .unwrap();
            assert_eq!(reply.body["code"], "user_sync_rejected");
            assert_eq!(reply.body["delete_id"], 1);
            h
        }
        "manual" | "manual_during_read" => {
            api(
                &h,
                "/api/user-sync",
                Some(json!({"action":"delete","generation":g,
                "singer_id":state["view"]["singers"][0]["singer_id"]})),
            );
            thread::sleep(Duration::from_millis(2300));
            h
        }
        "limit" | "diagnostic" => {
            // Expire only test-owned local deadlines after each actual write.
            // No test-specific scheduler or retry policy in production.
            for failures in 1..=if case == "limit" { 4 } else { 3 } {
                wait(|| {
                    with_app(|app| Ok(app.sync_store()?.accounts["42"].failures >= failures))
                        .unwrap()
                });
                let _lock = DELIVERY.lock().unwrap();
                with_app(|app| {
                    app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
                    network_recovered(app);
                    Ok(())
                })
                .unwrap();
            }
            h
        }
        "retry_after" => {
            for _ in 0..12 {
                with_app(|app| {
                    network_recovered(app);
                    Ok(())
                })
                .unwrap();
                deliver(g, false).unwrap();
            }
            h
        }
        _ => h,
    };
    wait(|| !pending());
    drop(DELIVERY.lock().unwrap());
    let result = api(&h, "/api/user-sync", None);
    assert_eq!(result["delete_id"], 1);
    assert_eq!(snapshot(&h)["delete_id"], 1);
    if case == "diagnostic" {
        with_app(|app| {
            let history = &app.native().sync_failures;
            assert_eq!(history.len(), 2);
            assert_eq!(history[1].count, 2);
            Ok(())
        })
        .unwrap();
    }
    if case.starts_with("resume_") {
        let failed = case == "resume_failed";
        assert_eq!(result["unsent_songs"], usize::from(failed));
        assert_eq!(
            result["delete_state"],
            if case == "resume_kept" {
                "kept"
            } else {
                "removed"
            }
        );
        assert_eq!(result["status"], if failed { "retry" } else { "ready" });
        return;
    }
    if matches!(case.as_str(), "retry_refused" | "needs_pull" | "retry_pull") {
        assert_eq!(result["status"], "ready");
    }
    assert_eq!(snapshot(&h)["delete_state"], result["delete_state"]);
    let removed = matches!(
        case.as_str(),
        "gone"
            | "retry_after"
            | "retry"
            | "manual"
            | "manual_during_read"
            | "delayed"
            | "needs_pull"
            | "retry_pull"
            | "diagnostic"
    );
    assert_eq!(
        result["view"]["singers"].as_array().unwrap().is_empty(),
        removed
    );
    assert_eq!(
        result["delete_state"],
        if removed { "removed" } else { "kept" }
    );
    assert!(with_app(|app| Ok(app.sync_store()?.deletion.next.is_none())).unwrap());
    drop(h);
    command(json!({"command":"shutdown"}));
}

#[test]
#[ignore = "requires the scripted loopback responses in tests/user_sync_e2e.test.mjs"]
fn management_failures() {
    let directory =
        PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap()).join("manage");
    let h = host(&directory);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
    let initial = api(&h, "/api/user-sync", None);
    let id = &initial["view"]["singers"][0]["singer_id"];
    let g = &initial["generation"];
    let perform = |action: &str, status, code: &str| {
        let r = h
            .json_client()
            .execute(NativeJsonRequest {
                method: "POST".into(),
                path: "/api/user-sync".into(),
                client_id: "sync-e2e".into(),
                body: Some(json!({"action":action,"generation":g,"singer_id":id})),
            })
            .unwrap();
        assert_eq!(r.status, status, "{}", r.body);
        assert_eq!(r.body["code"], code);
        let text = r.body.to_string();
        assert!(
            !text.contains("must-not-leak")
                && !text.contains("uid")
                && !text.contains(id.as_str().unwrap())
        );
        r.body
    };
    let account = || with_app(|app| Ok(app.sync_store()?.accounts["42"].clone())).unwrap();
    api(
        &h,
        "/api/user-sync",
        Some(json!({"action":"rename","generation":g,"singer_id":id,"name":"local"})),
    );
    let before = account();
    for action in ["delete", "clear"] {
        perform(action, 502, "user_sync_rejected");
        assert_eq!(account(), before);
        assert_eq!(api(&h, "/api/user-sync", None)["status"], "ready");
    }
    perform("delete", 503, "user_sync_delete_pending");
    assert!(account().pending_delete.is_some());
    change(g.as_u64().unwrap(), |s| {
        let a = s.account_mut().unwrap();
        a.record(before.view.clone());
        a.seal();
        Ok(())
    })
    .unwrap();
    assert!(!account().sealed.is_empty());
    assert!(
        perform("restore", 429, "backoff")["retry_after_seconds"]
            .as_u64()
            .unwrap()
            > 0
    );
    // The timer owns the check and must not POST the frozen batch. A paged
    // answer is not evidence. A burst of archives cannot bypass its wait.
    wait(|| {
        with_app(|app| {
            Ok(app
                .native()
                .sync_failures
                .iter()
                .any(|e| e.action == "reconcile" && e.code == "user_sync_invalid_data"))
        })
        .unwrap()
    });
    for _ in 0..10 {
        deliver(g.as_u64().unwrap(), false).unwrap();
    }
    assert!(account().pending_delete.is_some() && !account().sealed.is_empty());
    for _ in 0..3 {
        assert_eq!(
            perform("delete", 503, "user_sync_delete_pending")["delete_id"],
            3
        );
        let a = account();
        assert!(a.pending_delete.is_some());
        assert!(!a.sealed.is_empty());
        assert_eq!(a.view, before.view);
    }
    let after = api(
        &h,
        "/api/user-sync",
        Some(json!({"action":"delete","generation":g,"singer_id":id})),
    );
    assert_eq!(after["status"], "ready");
    assert_eq!(account().failures, 0);
    assert!(account().pending_delete.is_none() && account().view.singers.is_empty());
    for _ in 0..11 {
        let r = perform("clear", 429, "user_sync_rate_limited");
        assert!(r["retry_after_seconds"].as_u64().unwrap() > 0);
        assert!(account().pending_delete.is_none());
        assert_eq!(account().failures, 0);
    }
    use base64::{Engine, engine::general_purpose::STANDARD};
    let diagnostics =
        with_app(|app| Ok(app.native_diagnostics()["user_sync_failures"].clone())).unwrap();
    let request = serde_json::from_value(json!({
        "app_home":directory,"log_dir":directory.join("logs"),"system":{},"tools_and_tasks":{},"cache_policy":{},
        "runtime_state":{"diagnostics":{"user_sync_failures":diagnostics}},"connectivity_override":{}
    })).unwrap();
    let package = crate::diagnostics::build_diagnostic_artifact(&request).unwrap();
    let runtime: Value = serde_json::from_slice(
        &STANDARD
            .decode(&package.files["runtime-state.json"])
            .unwrap(),
    )
    .unwrap();
    let events = runtime["diagnostics"]["user_sync_failures"]
        .as_array()
        .unwrap();
    assert_eq!(events.len(), 8);
    assert!(
        events
            .iter()
            .any(|e| e["action"] == "delete" && e["http_status"] == 503)
    );
    assert!(
        events
            .iter()
            .any(|e| e["phase"] == "reconcile" && e["code"] == "user_sync_invalid_data")
    );
    assert_eq!(events[7]["action"], "clear");
    assert_eq!(events[7]["count"], 10);
    assert_eq!(events[6]["http_status"], 429);
    assert!(events[7]["retry_after_seconds"].as_u64().unwrap() > 0);
    for needle in [
        "uid",
        "singer_id",
        "must-not-leak",
        "tester",
        "BV1xx411c7mD",
        id.as_str().unwrap(),
    ] {
        assert!(!runtime.to_string().contains(needle));
    }
    drop(h);
    command(json!({"command":"shutdown"}));

    let restarted = host(&directory);
    let state = api(&restarted, "/api/user-sync", None);
    let blocked = restarted
        .json_client()
        .execute(NativeJsonRequest {
            method: "POST".into(),
            path: "/api/user-sync".into(),
            client_id: "sync-e2e".into(),
            body: Some(json!({"action":"clear","generation":state["generation"]})),
        })
        .unwrap();
    assert_eq!(blocked.body["code"], "user_sync_rate_limited");
    drop(restarted);
    command(json!({"command":"shutdown"}));

    // Lost reply. The script has no second DELETE: a complete empty mirror
    // settles a previously confirmed ID. After a restart only when no earlier
    // upload can arrive. Exercise both private storage modes.
    for restart in [false, true] {
        let fixture = crate::native_host_storage::upgrade::Fixture::new();
        let h = fixture_host(&fixture.dir(), restart);
        wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
        let state = api(&h, "/api/user-sync", None);
        let body = json!({"action":"delete","generation":state["generation"],"singer_id":id});
        let reply = h
            .json_client()
            .execute(NativeJsonRequest {
                method: "POST".into(),
                path: "/api/user-sync".into(),
                client_id: "sync-e2e".into(),
                body: Some(body.clone()),
            })
            .unwrap();
        assert_eq!(reply.body["code"], "user_sync_delete_pending");
        assert!(account().pending_delete.is_some());
        let h = if restart {
            drop(h);
            command(json!({"command":"shutdown"}));
            let reopened = open_host(&fixture.dir(), true);
            wait(held);
            assert!(account().pending_delete.is_some());
            after_the_wait();
            wait(|| api(&reopened, "/api/user-sync", None)["status"] == "ready");
            reopened
        } else {
            api(&h, "/api/user-sync", Some(body));
            h
        };
        assert!(account().view.singers.is_empty() && account().pending_delete.is_none());
        assert_eq!(account().failures, 0);
        drop(h);
        command(json!({"command":"shutdown"}));
    }
}
#[test]
#[ignore = "requires the local service and the slow connection in tests/user_sync_e2e.test.mjs"]
fn a_late_upload_around_a_deletion() {
    let directory = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    let case = std::env::var("BILIKARA_TEST_RECONCILE_CASE").unwrap();
    let clear = case.starts_with("clear");
    let id = if case.starts_with("known") {
        "00000000-0000-4000-8000-000000000002"
    } else {
        "00000000-0000-4000-8000-000000000007"
    };
    let h = host(&directory);
    let state = |h: &NativeHost| api(h, "/api/user-sync", None);
    wait(|| state(&h)["status"] == "ready");
    let g = state(&h)["generation"].as_u64().unwrap();
    change(g, |s| {
        let a = s.account_mut().unwrap();
        a.record(serde_json::from_value(json!({
            "singers":[{"singer_id":id,"display_name":"target","name_updated_at":1,"last_used_at":1}],
            "songs":[{"singer_id":id,"event_id":"00000000-0000-4000-8000-000000000017","bvid":"BV1xx411c7mD","page":1,"ended_at":1}]
        })).unwrap());
        a.seal();
        Ok(())
    })
    .unwrap();
    // The connection breaks. The service gets this batch when the test says so.
    assert_eq!(deliver(g, false).unwrap_err().code, "user_sync_network");
    if case.starts_with("repeated") {
        with_app(|app| {
            app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
            Ok(())
        })
        .unwrap();
        deliver(g, false).unwrap();
        assert_eq!(state(&h)["unsent_songs"], 0);
    }
    let body = json!({"action":if clear {"clear"} else {"delete"},"generation":g,"singer_id":id});
    let client = h.json_client();
    let click = thread::spawn(move || {
        client
            .execute(NativeJsonRequest {
                method: "POST".into(),
                path: "/api/user-sync".into(),
                client_id: "sync-e2e".into(),
                body: Some(body),
            })
            .unwrap()
            .body
    });
    let slow = case == "slow";
    if slow {
        // The upload arrives and its two minutes end while the answer to the
        // deletion is on its way.
        wait(|| directory.join("deleted").exists());
        std::fs::write(directory.join("deliver"), "").unwrap();
        wait(|| directory.join("arrived").exists());
        with_app(|app| {
            app.sync_runtime()?.end_wait();
            Ok(())
        })
        .unwrap();
        thread::sleep(Duration::from_millis(20));
        std::fs::write(directory.join("answer"), "").unwrap();
    }
    let reply = click.join().unwrap();
    assert_eq!(reply["code"], "user_sync_delete_pending", "{reply}");
    assert_eq!(reply["delete_id"], 1);
    let restart = case.ends_with("restart");
    let h = if restart {
        drop(h);
        command(json!({"command":"shutdown"}));
        host(&directory)
    } else {
        h
    };
    if !slow {
        wait(held);
        assert_eq!(state(&h)["delete_state"], "pending");
        if case == "clear_ok" {
            // Somebody the service knew sings on during the wait.
            change(g, |s| {
                let a = s.account_mut().unwrap();
                a.record(
                    serde_json::from_value(json!({"songs":[{
                        "singer_id":"00000000-0000-4000-8000-000000000001",
                        "event_id":"00000000-0000-4000-8000-000000000018",
                        "bvid":"BV1xx411c7mD","page":1,"ended_at":2}]
                    }))
                    .unwrap(),
                );
                a.seal();
                Ok(())
            })
            .unwrap();
        }
        std::fs::write(directory.join("deliver"), "").unwrap();
        wait(|| directory.join("arrived").exists());
        assert_eq!(state(&h)["delete_state"], "pending");
        after_the_wait();
    }
    wait(|| state(&h)["delete_state"] != "pending");
    wait(|| state(&h)["status"] == "ready" && state(&h)["unsent_songs"] == 0);
    let result = state(&h);
    // Neither a clear nor a question from before a restart is sent again.
    let kept = clear || restart;
    assert_eq!(
        result["delete_state"],
        if kept { "kept" } else { "removed" }
    );
    assert_eq!(result["delete_id"], 1);
    assert_eq!(result["unsent_songs"], 0);
    let singers = result["view"]["singers"].as_array().unwrap();
    assert_eq!(singers.iter().any(|row| row["singer_id"] == id), kept);
    // The list is what the service has now, not what it had before.
    let count = match case.as_str() {
        "clear_ok" => 2,
        "clear_lost" | "known_ok" | "known_lost" => 1,
        _ if restart => 3,
        _ => 2,
    };
    assert_eq!(singers.len(), count);
    assert_eq!(result["view"]["songs"].as_array().unwrap().len(), count);
}
#[test]
#[ignore = "requires the scripted loopback responses in tests/user_sync_e2e.test.mjs"]
fn background_failures_without_wait() {
    let directory =
        PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap()).join("background");
    let h = host(&directory);
    let state = || api(&h, "/api/user-sync", None);
    let account = || with_app(|app| Ok(app.sync_store()?.accounts["42"].clone())).unwrap();
    let retry = || {
        assert_eq!(state()["status"], "retry");
        let a = account();
        assert_eq!((a.failures, a.network_retry_at, a.retry_at), (0, 0, 0));
    };
    // A refused login pull must transition from pending to retry.
    wait(|| with_app(|app| Ok(!app.native().sync_failures.is_empty())).unwrap());
    retry();
    let g = state()["generation"].as_u64().unwrap();
    let restore = || {
        api(
            &h,
            "/api/user-sync",
            Some(json!({"generation":g,"action":"restore"})),
        )
    };
    for _ in 0..10 {
        assert_eq!(deliver(g, true).unwrap_err().code, "backoff");
    }
    for code in ["user_sync_rate_limited", "user_sync_invalid_data"] {
        restore();
        assert_eq!(state()["status"], "ready");
        let error = deliver(g, true).unwrap_err();
        assert_eq!(error.code, code);
        let blocked = deliver(g, true).unwrap_err();
        assert_eq!(blocked.code, "backoff");
        if code == "user_sync_rate_limited" {
            assert!((55..=60).contains(&blocked.extra["retry_after_seconds"].as_u64().unwrap()));
        }
        retry();
    }
    restore();
    with_app(|app| imported(app, &json!({"uid":"3145040"}), false)).unwrap();
    change(g, |s| {
        s.account_mut().unwrap().seal();
        Ok(())
    })
    .unwrap();
    let batch = account().sealed.clone();
    assert_eq!(batch.len(), 1);
    assert_eq!(state()["status"], "ready");
    assert_eq!(deliver(g, false).unwrap_err().code, "user_sync_rejected");
    retry();
    assert_eq!(account().sealed, batch);
    for _ in 0..8 {
        assert_eq!(deliver(g, false).unwrap_err().code, "backoff");
        thread::sleep(Duration::from_millis(50));
    }
    let id = state()["view"]["singers"][0]["singer_id"].clone();
    api(
        &h,
        "/api/user-sync",
        Some(json!({"generation":g,"action":"delete","singer_id":id})),
    );
    retry();
    assert_eq!(account().sealed, batch);
    restore();
    assert_eq!(state()["status"], "ready");
    assert!(account().sealed.is_empty());
    drop(h);
    command(json!({"command":"shutdown"}));
}

#[test]
#[ignore = "requires the scripted loopback responses in tests/user_sync_e2e.test.mjs"]
fn bounded_retry_and_stalled_response() {
    let directory =
        PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap()).join("delays");
    let h = host(&directory);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
    let g = api(&h, "/api/user-sync", None)["generation"]
        .as_u64()
        .unwrap();
    let pull = Operation {
        g,
        action: "restore",
    };
    let err = pull
        .read(
            &Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap(),
            false,
            MirrorUse::Restore,
        )
        .unwrap_err();
    assert_eq!((err.status, err.code.as_str()), (504, "user_sync_timeout"));
    let op = Operation { g, action: "clear" };
    let err = op
        .write("delete", client().unwrap().delete(op.endpoint().unwrap()))
        .unwrap_err();
    assert_eq!(err.code, "user_sync_rate_limited");
    assert_eq!(err.extra["retry_after_seconds"], 3600);
    let legacy = || {
        change(g, |s| {
            s.account_mut().unwrap().retry_at = ms() + 31_536_000_000;
            Ok(())
        })
        .unwrap()
    };
    legacy();
    assert!(
        op.endpoint().unwrap_err().extra["retry_after_seconds"]
            .as_u64()
            .unwrap()
            <= 3600
    );
    legacy();
    drop(h);
    command(json!({"command":"shutdown"}));
    let reopened = host(&directory);
    let deadline = with_app(|app| Ok(app.sync_store()?.accounts["42"].retry_at)).unwrap();
    assert!((ms() + 3_500_000..=ms() + 3_600_000).contains(&deadline));
    drop(reopened);
    command(json!({"command":"shutdown"}));
}

fn perform_first_song(host: &NativeHost) {
    api(host, "/api/session-users/add", Some(json!({"name":"小梅"})));
    for bv in ["BV1xx411c7mD", "BV1z84y1p7oS"] {
        api(
            host,
            "/api/playlist/add",
            Some(
                json!({"url":format!("https://www.bilibili.com/video/{bv}"),"requester_name":"小梅"}),
            ),
        );
    }
    let state = api(host, "/api/state", None);
    let item = &state["current_item"]["id"];
    command(json!({"command":"mark_current_item_started","item_id":item}));
    command(json!({"command":"mark_session_played_threshold","item_id":item}));
    api(
        host,
        "/api/player/next",
        Some(
            json!({"expected_queue_version":state["queue_version"],"playback_generation":state["playback_generation"]}),
        ),
    );
}

#[test]
#[ignore = "requires the local video and account fixtures in tests/user_sync_e2e.test.mjs"]
fn same_name_restore() {
    crate::http_client::TEST_ROOT
        .set(
            reqwest::Certificate::from_pem(include_bytes!(
                "../../../../tests/fixtures/video_service/ca.pem"
            ))
            .unwrap(),
        )
        .unwrap();
    let root = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    let mut counts = vec![];
    for restart in [false, true] {
        let dir = root.join(if restart {
            "overnight"
        } else {
            "before_restore"
        });
        let h = host(&dir);
        wait(|| api(&h, "/api/user-sync", None)["status"] == "retry");
        perform_first_song(&h);
        let saved = || with_app(|app| Ok(json!(app.sync_store()?))).unwrap();
        let before = saved();
        let view = &before["accounts"]["42"]["view"];
        let old = &view["singers"][0]["singer_id"];
        assert_eq!(view["songs"].as_array().unwrap().len(), 1);
        assert_eq!(view["songs"][0]["singer_id"], *old);
        let item = api(&h, "/api/state", None)["current_item"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(before["items"][&item]["singer_id"], *old);
        let g = api(&h, "/api/user-sync", None)["generation"]
            .as_u64()
            .unwrap();
        let h = if restart {
            change(g, |s| {
                s.account_mut().unwrap().seal();
                Ok(())
            })
            .unwrap();
            drop(h);
            command(json!({"command":"shutdown"}));
            let h = host(&dir);
            wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
            h
        } else {
            with_app(|app| {
                app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
                Ok(())
            })
            .unwrap();
            // A failed checkpoint publishes no partial reassignment.
            let file = dir.join("host-state.json");
            let path = dir.join("previous");
            let raw = std::fs::read(&file).unwrap();
            std::fs::rename(&file, &path).unwrap();
            std::fs::create_dir(&file).unwrap();
            let err = dispatch(g, "restore").unwrap_err();
            std::fs::remove_dir(&file).unwrap();
            std::fs::rename(path, &file).unwrap();
            assert_eq!(err.code, "user_sync_save_failed");
            assert_eq!(std::fs::read(file).unwrap(), raw);
            assert_eq!(saved(), before);
            dispatch(g, "restore").unwrap();
            h
        };
        drop(DELIVERY.lock().unwrap());
        let after = saved();
        let a = &after["accounts"]["42"];
        let singers = a["view"]["singers"].as_array().unwrap();
        counts.push(singers.len());
        let target = "00000000-0000-4000-8000-000000000001";
        let songs = a["view"]["songs"].as_array().unwrap();
        assert_eq!(songs.len(), 2);
        if singers.len() == 1 {
            assert!(songs.iter().all(|s| s["singer_id"] == target));
            assert!(
                songs
                    .iter()
                    .any(|s| s["event_id"] == view["songs"][0]["event_id"])
            );
            assert_eq!(after["items"][&item]["singer_id"], target);
            assert_eq!(
                after["items"][&item]["event_id"],
                before["items"][&item]["event_id"]
            );
            assert_eq!(singers[0]["name_updated_at"], 1);
            assert!(
                a["bindings"]
                    .as_object()
                    .unwrap()
                    .values()
                    .all(|id| id == target)
            );
            assert_eq!(
                api(&h, "/api/user-sync", None)["unsent_songs"],
                usize::from(!restart)
            );
        }
        drop(h);
        command(json!({"command":"shutdown"}));
    }
    assert_eq!(
        counts,
        [1, 1],
        "profiles after live restore and overnight restart"
    );
}

#[test]
#[ignore = "requires the local account fixture in tests/user_sync_e2e.test.mjs"]
fn same_name_after_upload() {
    let root = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    for (name, code, count) in [
        ("unknown", "user_sync_timeout", 2),
        ("rejected", "user_sync_rejected", 1),
    ] {
        let dir = root.join(name);
        let h = host(&dir);
        let state = || api(&h, "/api/user-sync", None);
        wait(|| state()["status"] == "ready");
        let g = state()["generation"].as_u64().unwrap();
        let id = "00000000-0000-4000-8000-000000000002";
        change(g, |s| {
            let a = s.account_mut().unwrap();
            a.record(serde_json::from_value(json!({
                "singers":[{"singer_id":id,"display_name":"小梅","name_updated_at":10,"last_used_at":10}],
                "songs":[{"event_id":"10000000-0000-4000-8000-000000000002","singer_id":id,
                    "bvid":"BV1xx411c7mD","page":1,"ended_at":10}],
                "favlists":[],"sources":[]
            })).unwrap());
            a.seal();
            Ok(())
        }).unwrap();
        let restored = last_synced();
        assert!(restored.is_some());
        assert_eq!(dispatch(g, "archive").unwrap_err().code, code);
        assert_eq!(state()["unsent_songs"], 1);
        assert_eq!(last_synced(), restored, "a failed upload is no sync");
        with_app(|app| {
            app.sync_runtime()?.account_mut().unwrap().network_retry_at = 0;
            Ok(())
        })
        .unwrap();
        dispatch(g, "restore").unwrap();
        let data = state();
        let view = &data["view"];
        assert_eq!(view["singers"].as_array().unwrap().len(), count);
        let songs = view["songs"].as_array().unwrap();
        assert_eq!(songs.len(), 2);
        assert_eq!(
            songs.iter().filter(|e| e["singer_id"] == id).count(),
            count - 1
        );
        assert_eq!(data["unsent_songs"], 0);
        drop(h);
        command(json!({"command":"shutdown"}));
    }
}

// Renames, deletes and clears against the actual service. Its answer decides
// what the Host may say. The caller counts the requests and reads the database.
#[test]
#[ignore = "requires the local service in tests/user_sync_e2e.test.mjs"]
fn management_with_the_local_service() {
    let dir = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap()).join("host");
    let refused = std::env::var_os("BILIKARA_TEST_DELETE_REFUSED").is_some();
    let id = |n: u64| format!("00000000-0000-4000-8000-{n:012}");
    let names = |state: &Value| -> Vec<String> {
        let rows = state["view"]["singers"].as_array().unwrap();
        let mut names: Vec<_> = rows
            .iter()
            .map(|s| s["display_name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    };
    let h = host(&dir);
    let state = || api(&h, "/api/user-sync", None);
    wait(|| state()["status"] == "ready");
    let g = state()["generation"].as_u64().unwrap();
    // A rename waits for the delivery in progress.
    let delivery = DELIVERY.lock().unwrap();
    let client = h.json_client();
    let body = json!({"action":"rename","generation":g,"singer_id":id(1),"name":"renamed"});
    let rename = thread::spawn(move || {
        client
            .execute(NativeJsonRequest {
                method: "POST".into(),
                path: "/api/user-sync".into(),
                client_id: "sync-e2e".into(),
                body: Some(body),
            })
            .unwrap()
    });
    thread::sleep(Duration::from_millis(300));
    assert!(!rename.is_finished());
    assert_eq!(names(&state()), ["singer 1", "singer 2", "singer 3"]);
    drop(delivery);
    assert_eq!(rename.join().unwrap().status, 200);
    change(g, |s| {
        s.account_mut().unwrap().seal();
        Ok(())
    })
    .unwrap();
    let restored = last_synced();
    std::thread::sleep(Duration::from_millis(5));
    dispatch(g, "archive").unwrap();
    assert!(last_synced() > restored && restored.is_some());
    assert_eq!(names(&state()), ["renamed", "singer 2", "singer 3"]);
    for (body, left) in [
        (
            json!({"action":"delete","generation":g,"singer_id":id(2)}),
            vec!["renamed", "singer 3"],
        ),
        (json!({"action":"clear","generation":g}), vec![]),
    ] {
        let reply = h
            .json_client()
            .execute(NativeJsonRequest {
                method: "POST".into(),
                path: "/api/user-sync".into(),
                client_id: "sync-e2e".into(),
                body: Some(body),
            })
            .unwrap();
        let after = state();
        if refused {
            assert_eq!(reply.body["code"], "user_sync_rejected", "{}", reply.body);
            assert_ne!(after["delete_state"], "removed");
            assert_eq!(names(&after), ["renamed", "singer 2", "singer 3"]);
            assert_eq!(after["view"]["songs"].as_array().unwrap().len(), 3);
        } else {
            assert_eq!(reply.status, 200, "{}", reply.body);
            assert_eq!(after["delete_state"], "removed");
            assert_eq!(names(&after), left);
        }
        with_app(|app| {
            assert_eq!(app.sync_store()?.pending_target(), None);
            Ok(())
        })
        .unwrap();
    }
    drop(h);
    command(json!({"command":"shutdown"}));
    let h = open_host(&dir, false);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
    // Longer than the first background check of an unsettled deletion.
    std::thread::sleep(Duration::from_secs(3));
    let kept = if refused { 3 } else { 0 };
    assert_eq!(names(&api(&h, "/api/user-sync", None)).len(), kept);
    drop(h);
    command(json!({"command":"shutdown"}));
}

// When the statistics say the records were last in step with the cloud.
fn last_synced() -> Option<u64> {
    with_app(|app| Ok(app.sync_store()?.history_sync.get("42").copied())).unwrap()
}

fn assert_room_names(host: &NativeHost) {
    let state = api(host, "/api/state", None);
    assert_eq!(state["current_item"]["requester_name"], "小梅");
    for field in ["session_played", "session_history"] {
        let entries = state[field].as_array().unwrap();
        assert!(!entries.is_empty());
        assert!(
            entries
                .iter()
                .all(|entry| entry["requester_name"] == "小梅")
        );
    }
    for source in ["history", "played"] {
        let export = api(
            host,
            &format!("/api/playlist/export-data?source={source}"),
            None,
        );
        let rows = export["rows"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row["requester"] == "小梅"));
    }
}

fn assert_sync_denied(host: &NativeHost) {
    let g = api(host, "/api/user-sync", None)["generation"]
        .as_u64()
        .unwrap();
    for action in ["restore", "clear", "delete"] {
        let reply = host
            .json_client()
            .execute(NativeJsonRequest {
                method: "POST".into(),
                path: "/api/user-sync".into(),
                client_id: "e2e".into(),
                body: Some(json!({"action":action,"generation":g})),
            })
            .unwrap();
        assert!(reply.status >= 400);
    }
    archived(&host.context, g).unwrap();
}
#[test]
#[ignore = "requires local fixture"]
fn unconfigured_host() {
    let directory = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    let h = host(&directory.join("unconfigured"));
    assert_eq!(api(&h, "/api/user-sync", None)["status"], "unconfigured");
    assert_sync_denied(&h);
    drop(h);
    command(json!({"command":"shutdown"}));
}
#[test]
#[ignore = "requires local fixture"]
fn retry_after_restart() {
    let directory =
        PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap()).join("retry");
    let h = host(&directory);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
    with_app(|app| imported(app, &json!({"uid":"3145040"}), false)).unwrap();
    api(&h, "/api/session-users/add", Some(json!({"name":"歌手"})));
    // Reopening an active session restores the draft, without sending it.
    drop(h);
    command(json!({"command":"shutdown"}));
    let h = host(&directory);
    wait(|| api(&h, "/api/user-sync", None)["status"] == "ready");
    assert!(with_app(|app| Ok(app.sync_store()?.accounts["42"].sealed.is_empty())).unwrap());
    assert_eq!(
        api(&h, "/api/user-sync", None)["view"]["sources"][0]["source_uid"],
        "3145040"
    );
    std::fs::write(directory.join("archiving"), b"").unwrap();
    api(
        &h,
        "/api/session/startup-choice",
        Some(json!({"choice":"new"})),
    );
    wait(|| api(&h, "/api/user-sync", None)["status"] == "retry");
    let deadline = with_app(|app| Ok(app.sync_store()?.accounts["42"].retry_at)).unwrap();
    assert!(
        deadline >= ms() + 2000,
        "respects the fixture's three-second Retry-After"
    );
    drop(h);
    command(json!({"command":"shutdown"}));
    let h = host(&directory);
    let g = api(&h, "/api/user-sync", None)["generation"]
        .as_u64()
        .unwrap();
    let blocked = deliver(g, true).unwrap_err();
    assert_eq!(blocked.status, 429);
    assert_eq!(blocked.code, "user_sync_rate_limited");
    assert!(blocked.extra["retry_after_seconds"].as_u64().unwrap() > 0);
    drop(h);
    command(json!({"command":"shutdown"}));
    wait(|| ms() >= deadline);
    let h = host(&directory);
    wait(|| with_app(|app| Ok(app.sync_store()?.accounts["42"].sealed.is_empty())).unwrap());
    assert_eq!(
        api(&h, "/api/user-sync", None)["view"]["sources"][0]["source_uid"],
        "3145040"
    );
    drop(h);
    command(json!({"command":"shutdown"}));
}
#[test]
#[ignore = "requires the local Miniflare and non-forwarding Bilibili fixtures in tests/user_sync_e2e.test.mjs"]
fn two_hosts_with_local_d1() {
    let directory = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    let endpoint = std::env::var("BILIKARA_USER_SYNC_URL").unwrap();
    assert_eq!(
        url::Url::parse(&endpoint).unwrap().host_str(),
        Some("127.0.0.1")
    );
    crate::http_client::TEST_ROOT
        .set(
            reqwest::Certificate::from_pem(include_bytes!(
                "../../../../tests/fixtures/video_service/ca.pem"
            ))
            .unwrap(),
        )
        .unwrap();
    let a = host(&directory.join("A"));
    wait(|| api(&a, "/api/user-sync", None)["status"] == "ready");
    perform_first_song(&a);
    wait(|| api(&a, "/api/state", None)["gatcha"]["background_busy"] != true);
    api(
        &a,
        "/api/gatcha/uids/add",
        Some(json!({"uid":"3145040","queue":true})),
    );
    api(
        &a,
        "/api/gatcha/favlist",
        Some(json!({"uid":"42","folder_ids":["7654321"],"queue":true})),
    );
    wait(|| {
        let v = api(&a, "/api/user-sync", None);
        v["view"]["favlists"][0]["media_id"] == "7654321"
            && v["view"]["sources"][0]["source_uid"] == "3145040"
    });
    assert_eq!(
        api(&a, "/api/user-sync", None)["view"]["songs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    std::fs::write(directory.join("ending"), b"").unwrap();
    api(&a, "/api/backup/discard", Some(json!({})));
    wait(|| with_app(|app| Ok(app.sync_store()?.accounts["42"].sealed.is_empty())).unwrap());
    drop(a);
    command(json!({"command":"shutdown"}));
    let second = crate::native_host_storage::upgrade::Fixture::new();
    let b = host(&second.dir());
    wait(|| api(&b, "/api/user-sync", None)["status"] == "ready");
    let v = api(&b, "/api/user-sync", None);
    assert_eq!(v["view"]["songs"][0]["bvid"], "BV1xx411c7mD");
    assert_eq!(
        v["view"]["songs"][0]["singer_id"],
        v["view"]["singers"][0]["singer_id"]
    );
    assert_eq!(v["view"]["singers"][0]["display_name"], "小梅");
    assert_eq!(v["view"]["favlists"][0]["media_id"], "7654321");
    assert_eq!(v["view"]["sources"][0]["source_uid"], "3145040");
    assert!(
        api(&b, "/api/state", None)["session_users"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    perform_first_song(&b);
    let profile = &v["view"]["singers"][0]["singer_id"];
    let records = api(&b, "/api/user-sync", None);
    assert_eq!(records["view"]["singers"].as_array().unwrap().len(), 1);
    assert_eq!(records["view"]["songs"].as_array().unwrap().len(), 2);
    assert!(
        records["view"]["songs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| &s["singer_id"] == profile)
    );
    let renamed = api(
        &b,
        "/api/user-sync",
        Some(
            json!({"action":"rename","generation":v["generation"],"singer_id":profile,"name":"新名字"}),
        ),
    );
    assert_eq!(renamed["view"]["singers"][0]["display_name"], "新名字");
    assert_room_names(&b);
    api(
        &b,
        "/api/user-sync",
        Some(
            json!({"action":"delete","generation":v["generation"],"singer_id":v["view"]["singers"][0]["singer_id"]}),
        ),
    );
    let v = api(&b, "/api/user-sync", None);
    assert!(v["view"]["songs"].as_array().unwrap().is_empty());
    assert_room_names(&b);
    api(
        &b,
        "/api/user-sync",
        Some(json!({"action":"clear","generation":v["generation"]})),
    );
    api(
        &b,
        "/api/user-sync",
        Some(json!({"action":"toggle","generation":v["generation"],"enabled":false})),
    );
    drop(b);
    command(json!({"command":"shutdown"}));
    let b = host(&second.dir());
    assert_eq!(api(&b, "/api/user-sync", None)["status"], "disabled");
    assert_sync_denied(&b);
    drop(b);
    command(json!({"command":"shutdown"}));

    // An upgraded library with a service that is not on the list. Check the
    // real GET handler (including authorization and the optional snapshot).
    let h = fixture_host(&second.dir(), true);
    with_app(|app| {
        assert!(app.stats_v2_store().is_some());
        assert!(!app.stats_enabled());
        assert!(!app.sync_store()?.root.is_empty());
        Ok(())
    })
    .unwrap();
    let v = api(&h, "/api/user-sync", None);
    assert!(v.get("generation").is_some());
    assert_eq!(v["status"], "disabled");
    assert!(v.get("stats_v2").is_none());
    drop(h);
    command(json!({"command":"shutdown"}));
}

// The Host "choose a previous name" dialog lists each written name once:
// a present member's bound profile when there is one, else the most recently
// used profile. Width and case variants stay separate; management still sees
// every profile.
#[test]
fn host_past_names_list_each_written_name_once() {
    let mut store = Store::default();
    store.root = "https://example.invalid".into();
    store.login(Some("42".into()), "pending");
    let profile = |i: u64, name: &str| {
        serde_json::from_value::<crate::app_state::user_sync::Singer>(json!({
            "singer_id": format!("00000000-0000-4000-8000-{i:012}"),
            "display_name": name, "name_updated_at": 1, "last_used_at": 100 - i,
        }))
        .unwrap()
    };
    store.account_mut().unwrap().view.singers = vec![
        profile(1, "VZRXS"),
        profile(2, "kevin"),
        profile(3, "VZRXS"),
        profile(4, "ＫＥＶＩＮ"),
    ];
    store.account_mut().unwrap().bindings.insert(
        "member".into(),
        "00000000-0000-4000-8000-000000000003".into(),
    );
    let id = |i: u64| format!("00000000-0000-4000-8000-{i:012}");
    let shown = |value: &Value| -> Vec<(String, String)> {
        value["past_names"]
            .as_array()
            .expect("past_names")
            .iter()
            .map(|s| {
                (
                    s["display_name"].as_str().unwrap().to_owned(),
                    s["singer_id"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let absent = summary(&store, &|_| false);
    assert_eq!(
        shown(&absent),
        [("VZRXS", 1), ("kevin", 2), ("ＫＥＶＩＮ", 4)].map(|(n, i)| (n.to_owned(), id(i)))
    );
    let present = summary(&store, &|member| member == "member");
    assert_eq!(shown(&present)[0], ("VZRXS".to_owned(), id(3)));
    assert_eq!(present["view"]["singers"].as_array().unwrap().len(), 4);
}

/// Stops the Host and opens the library again as the product does.
fn product_host(directory: &Path) -> NativeHost {
    crate::app_state::allow_upgrade(service::upgrade_account(directory, false));
    host(directory)
}

/// How a library meets the service that it syncs with. Each case has a
/// process of its own. The test in Node checks what reached the service.
#[test]
#[ignore = "requires the local account service of tests/user_sync_e2e.test.mjs"]
fn account_service() {
    crate::http_client::TEST_ROOT
        .set(
            reqwest::Certificate::from_pem(include_bytes!(
                "../../../../tests/fixtures/video_service/ca.pem"
            ))
            .unwrap(),
        )
        .unwrap();
    let home = PathBuf::from(std::env::var_os("BILIKARA_TEST_SYNC_HOME").unwrap());
    let case = std::env::var("BILIKARA_TEST_SERVICE_CASE").unwrap();
    let library = crate::native_host_storage::upgrade::Fixture::new();
    let dir = library.dir();
    let memory = dir.join("stats-service.json");
    let set = |name: &str, on: bool| {
        let path = home.join(name);
        if on {
            std::fs::write(path, b"").unwrap();
        } else {
            let _ = std::fs::remove_file(path);
        }
    };
    let phase = |name: &str| std::fs::write(home.join("phase"), name).unwrap();
    let version = || {
        let bytes = std::fs::read(dir.join("host-state.json")).unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["schema_version"]
            .as_u64()
            .unwrap()
    };
    let stop = |h: NativeHost| {
        drop(h);
        command(json!({"command":"shutdown"}));
    };
    let synced = |h: &NativeHost| wait(|| api(h, "/api/user-sync", None)["status"] == "ready");
    let new_session = |h: &NativeHost| {
        let choice = json!({"choice":"new"});
        api(h, "/api/session/startup-choice", Some(choice));
        wait(|| with_app(|app| Ok(app.sync_store()?.accounts["42"].sealed.is_empty())).unwrap());
    };
    let state = |h: &NativeHost| api(h, "/api/state", None);
    let generation = |h: &NativeHost| api(h, "/api/user-sync", None)["generation"].clone();

    phase("first");
    match case.as_str() {
        // At an address that is not on the list, whatever the service declares,
        // and at one that is on the list while the service declares nothing.
        "unnamed" | "undeclared" => {
            service::ONLY_NAMED.store(case == "unnamed", Ordering::Release);
            let h = product_host(&dir);
            synced(&h);
            perform_first_song(&h);
            stop(h);
            phase("second");
            let h = product_host(&dir);
            synced(&h);
            new_session(&h);
            assert!(state(&h)["capabilities"].get("stats_v2").is_none());
            stop(h);
            assert!(version() < 5);
            let mut names: Vec<_> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            std::fs::write(home.join("files"), json!(names).to_string()).unwrap();
        }
        "upgraded" => {
            set("declares", true);
            let h = product_host(&dir);
            synced(&h);
            assert!(memory.is_file());
            perform_first_song(&h);
            assert!(state(&h)["capabilities"].get("stats_v2").is_none());
            stop(h);
            assert!(version() < 5, "never while a Host is running");

            // The service takes v1 only from here on. The library stays v5.
            phase("closed");
            set("declares", false);
            let h = product_host(&dir);
            assert_eq!(version(), 5);
            assert_eq!(state(&h)["startup_warning"], "");
            synced(&h);
            new_session(&h);
            perform_first_song(&h);
            let sync = state(&h)["user_sync"].clone();
            assert_eq!(sync["unsent_songs"], 1);
            assert_ne!(sync["stats_v2_status"], "ready");
            wait(|| home.join("asked-v2").exists());
            assert!(memory.is_file(), "no longer looked at");
            stop(h);

            // At an address that is not on the list nothing of v2 is sent.
            phase("unlisted");
            service::ONLY_NAMED.store(true, Ordering::Release);
            let h = product_host(&dir);
            synced(&h);
            new_session(&h);
            perform_first_song(&h);
            let now = state(&h);
            assert_eq!(now["user_sync"]["stats_v2_status"], "unsupported");
            assert_eq!(now["user_sync"]["unsent_songs"], 2);
            let history = &now["capabilities"]["account_history"];
            assert_eq!(history["status"], "unsupported");
            assert_eq!(history["account"], false);
            assert!(now["capabilities"].get("stats_v2").is_none());
            stop(h);
            assert_eq!(version(), 5);

            phase("back");
            set("asked-v2", false);
            service::ONLY_NAMED.store(false, Ordering::Release);
            let h = product_host(&dir);
            synced(&h);
            new_session(&h);
            wait(|| home.join("asked-v2").exists());
            assert_eq!(state(&h)["user_sync"]["unsent_songs"], 2);
            let switch = |on: bool| {
                let body = json!({"action":"toggle","enabled":on,"generation":generation(&h)});
                let reply = h
                    .json_client()
                    .execute(NativeJsonRequest {
                        method: "POST".into(),
                        path: "/api/user-sync".into(),
                        client_id: "sync-e2e".into(),
                        body: Some(body),
                    })
                    .unwrap();
                assert_eq!(reply.status, 200, "{}", reply.body);
            };
            switch(false);
            assert!(state(&h)["user_sync"].get("unsent_songs").is_none());
            switch(true);
            assert_eq!(state(&h)["user_sync"]["unsent_songs"], 0);
            stop(h);
        }
        "withdrawn" => {
            set("declares", true);
            let h = product_host(&dir);
            synced(&h);
            let g = generation(&h).as_u64().unwrap();
            assert!(memory.is_file());
            // A read that failed says nothing.
            set("down", true);
            assert!(deliver(g, true).is_err());
            assert!(memory.is_file());
            set("down", false);
            set("declares", false);
            // Neither does a reply that cannot be read.
            // The failure above has to end its pause first.
            set("garbled", true);
            wait(|| {
                assert!(deliver(g, true).is_err());
                home.join("garbled-sent").exists()
            });
            assert!(memory.is_file());
            set("garbled", false);
            wait(|| deliver(g, true).is_ok());
            assert!(!memory.exists());
            stop(h);
            phase("second");
            let h = product_host(&dir);
            synced(&h);
            assert!(version() < 5);
            set("declares", true);
            let g = generation(&h).as_u64().unwrap();
            deliver(g, true).unwrap();
            assert!(memory.is_file());
            stop(h);
            // The start itself asks nobody.
            phase("offline");
            set("down", true);
            let h = product_host(&dir);
            assert_eq!(version(), 5);
            assert!(state(&h)["capabilities"].get("stats_v2").is_some());
            stop(h);
        }
        other => panic!("{other}"),
    }
}
