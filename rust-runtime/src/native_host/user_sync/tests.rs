use super::*;
use crate::app_state::{execute_app_state, initialize_native_host};
use std::path::Path;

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
    open_host(directory)
}
fn open_host(directory: &Path) -> NativeHost {
    let seed = serde_json::from_value(
        json!({"session_started_at":1,"updated_at":1,"session_played_file":"native.json"}),
    )
    .unwrap();
    assert!(initialize_native_host(directory, seed).error().is_none());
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
    let h = open_host(&directory);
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
    assert_eq!(deliver(g, true).unwrap_err().status, 429);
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
    let b = host(&directory.join("B"));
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
    let b = host(&directory.join("B"));
    assert_eq!(api(&b, "/api/user-sync", None)["status"], "disabled");
    assert_sync_denied(&b);
    drop(b);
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
