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
    let seed = serde_json::from_value(
        json!({"session_started_at":1,"updated_at":1,"session_played_file":"native.json"}),
    )
    .unwrap();
    assert!(initialize_native_host(directory, seed).error().is_none());
    NativeHost::start(directory, Arc::new(|_| None)).unwrap()
}
fn wait(mut f: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(std::time::Instant::now() < end, "Host sync timeout");
        thread::sleep(Duration::from_millis(40));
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
    // Retiring before archive leaves only the checkpoint draft. Login seals it.
    drop(h);
    command(json!({"command":"shutdown"}));
    let h = host(&directory);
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
    api(&a, "/api/session-users/add", Some(json!({"name":"小梅"})));
    for bv in ["BV1xx411c7mD", "BV1z84y1p7oS"] {
        api(
            &a,
            "/api/playlist/add",
            Some(
                json!({"url":format!("https://www.bilibili.com/video/{bv}"),"requester_name":"小梅"}),
            ),
        );
    }
    let state = api(&a, "/api/state", None);
    let item = &state["current_item"]["id"];
    command(json!({"command":"mark_current_item_started","item_id":item}));
    command(json!({"command":"mark_session_played_threshold","item_id":item}));
    api(
        &a,
        "/api/player/next",
        Some(
            json!({"expected_queue_version":state["queue_version"],"playback_generation":state["playback_generation"]}),
        ),
    );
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
    api(
        &b,
        "/api/user-sync",
        Some(
            json!({"action":"delete","generation":v["generation"],"singer_id":v["view"]["singers"][0]["singer_id"]}),
        ),
    );
    let v = api(&b, "/api/user-sync", None);
    assert!(v["view"]["songs"].as_array().unwrap().is_empty());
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
