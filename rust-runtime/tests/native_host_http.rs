// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

#![cfg(feature = "native-host")]

use bilikara_runtime::{
    AppStateRequest, AppStateSeed, execute_app_state, initialize_native_host,
    local_lan_ipv4_addresses,
    native_host::{Asset, NativeHost},
};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[test]
fn standalone_host_http_preserves_auth_identity_queue_and_media_boundaries() {
    let directory = std::env::temp_dir().join(format!(
        "bilikara-native-http-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let seed: AppStateSeed = serde_json::from_value(
        json!({"session_started_at":1.0,"session_played_file":"test.json","updated_at":1.0,"session_archives":[{"file_name":"played-2026-09-25_12-00.json","session_started_at":1.0,"items":[]}]}),
    )
    .unwrap();
    assert!(initialize_native_host(&directory, seed).error().is_none());
    let obsolete = format!(
        "i-{}-0000000000000001/a-{}-0000000000000001",
        "a".repeat(32),
        "a".repeat(32)
    );
    for kind in ["artifacts", ".staging", ".retired"] {
        let path = directory.join("media").join(kind).join(&obsolete);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("obsolete.mp4"), b"old generated test media").unwrap();
    }
    let untouched = directory.join("media/artifacts/not-an-owned-identity");
    std::fs::create_dir_all(&untouched).unwrap();
    std::fs::write(untouched.join("keep.txt"), b"do not remove unknown data").unwrap();
    std::fs::write(
        directory.join("host-network.json"),
        b"corrupt network settings",
    )
    .unwrap();
    let host = NativeHost::start(
        &directory,
        Arc::new(|path| match path {
            "index.html" | "remote.html" | "display-identifier.html" => Some(Asset {
                bytes: b"<!doctype html><html lang=\"en\">shared UI<script src=\"/internet-remote-host.js\" defer></script></html>".to_vec(),
                mime: "text/html".into(),
            }),
            _ => None,
        }),
    )
    .unwrap();
    for kind in ["artifacts", ".staging", ".retired"] {
        assert!(!directory.join("media").join(kind).join(&obsolete).exists());
    }
    assert!(untouched.join("keep.txt").is_file());
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{}", host.local_port());
    let anonymous = client.get(format!("{base}/api/state")).send().unwrap();
    assert_eq!(anonymous.status(), 403);
    // Real WebView startup is a top-level cross-site navigation from Tauri's
    // asset origin. Test it separately from ordinary same-origin HTTP requests.
    let bootstrap = client
        .get(host.bootstrap_url())
        .header("sec-fetch-site", "cross-site")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document")
        .send()
        .unwrap();
    assert_eq!(bootstrap.status(), 200);
    assert!(bootstrap.headers().get("location").is_none());
    assert_eq!(bootstrap.headers()["referrer-policy"], "no-referrer");
    assert_eq!(bootstrap.headers()["cache-control"], "no-store");
    assert!(
        bootstrap.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    let cookie = bootstrap.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    // This Host is embedded, without a desktop grant provider. Even a
    // valid Host session may not read a private desktop cover through it.
    for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
        let response = client
            .request(
                method,
                format!("{base}/api/local-videos/covers/{}", "a".repeat(32)),
            )
            .header("cookie", &cookie)
            .send()
            .unwrap();
        assert_eq!(response.status(), 403);
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
    let mut streams = Vec::new();
    for _ in 0..13 {
        let response = client
            .get(format!("{base}/api/events"))
            .header("cookie", &cookie)
            .send()
            .unwrap();
        assert_eq!(
            response.status(),
            200,
            "SSE admission must not depend on a lifetime/global twelve-stream quota"
        );
        streams.push(response);
    }
    drop(streams);
    assert!(
        bootstrap.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .contains("HttpOnly")
    );
    assert!(
        bootstrap.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .contains("SameSite=Strict")
    );
    let entry_html = bootstrap.text().unwrap();
    assert!(entry_html.contains("url=/\""));
    assert!(entry_html.contains("正在进入 bilikara…"));
    assert!(!entry_html.contains(cookie.split('=').nth(1).unwrap()));
    // A fresh identifier WebView has no cookie. Its protected bootstrap must
    // commit the Strict session before the same-origin document navigation.
    let identifier =
        format!("{base}/display-identifier.html?number=2&theme=dark&language=ja&role=audience");
    assert_eq!(client.get(&identifier).send().unwrap().status(), 403);
    let entry = client
        .get(format!(
            "{}?page=display-identifier&number=2&theme=dark&language=ja&role=audience",
            host.bootstrap_url()
        ))
        .header("sec-fetch-site", "cross-site")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document")
        .send()
        .unwrap();
    assert_eq!(entry.status(), 200);
    assert!(
        entry.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .starts_with(&cookie)
    );
    let html = entry.text().unwrap();
    assert!(html.contains("<body></body>"));
    assert!(!html.contains("正在进入"));
    assert!(html.contains(
        "url=/display-identifier.html?number=2&amp;theme=dark&amp;language=ja&amp;role=audience"
    ));
    assert!(!html.contains(cookie.split('=').nth(1).unwrap()));
    assert_eq!(
        client
            .get(&identifier)
            .header("cookie", &cookie)
            .send()
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!(
                "{base}/bootstrap/{}?page=display-identifier",
                "a".repeat(43)
            ))
            .send()
            .unwrap()
            .status(),
        403
    );
    // Real native startup seeds the desktop defaults before login/refresh.
    let defaults: Value = client
        .get(format!("{base}/api/gatcha/uids"))
        .header("cookie", &cookie)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(defaults["data"]["count"], 27);
    assert_eq!(defaults["data"]["uids"][0], "3145040");
    for (mode, dest) in [
        ("cors", "empty"),
        ("no-cors", "image"),
        ("navigate", "iframe"),
    ] {
        let forbidden = client
            .get(host.bootstrap_url())
            .header("sec-fetch-site", "cross-site")
            .header("sec-fetch-mode", mode)
            .header("sec-fetch-dest", dest)
            .send()
            .unwrap();
        assert_eq!(forbidden.status(), 403);
        assert!(forbidden.headers().get("set-cookie").is_none());
    }
    let forged = client
        .get(format!("{base}/bootstrap/{}", "a".repeat(43)))
        .header("sec-fetch-site", "cross-site")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document")
        .send()
        .unwrap();
    assert_eq!(forged.status(), 403);
    assert!(forged.headers().get("set-cookie").is_none());
    let rebinding = client
        .get(host.bootstrap_url())
        .header("host", format!("evil.test:{}", host.local_port()))
        .send()
        .unwrap();
    assert_eq!(rebinding.status(), 403);
    assert!(rebinding.headers().get("set-cookie").is_none());
    let same_origin = client
        .get(format!("{base}/api/state"))
        .header("cookie", &cookie)
        .header("origin", &base)
        .header("sec-fetch-site", "same-origin")
        .send()
        .unwrap();
    assert_eq!(same_origin.status(), 200);
    for path in [
        "/",
        "/api/state",
        "/api/health",
        "/api/events",
        "/media/test.mp4",
    ] {
        let cross_site = client
            .get(format!("{base}{path}"))
            .header("cookie", &cookie)
            .header("sec-fetch-site", "cross-site")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .send()
            .unwrap();
        assert_eq!(cross_site.status(), 403);
        assert_eq!(cross_site.json::<Value>().unwrap()["code"], "origin");
    }
    let post = |path: &str, body: Value, cookie: &str| {
        client
            .post(format!("{base}{path}"))
            .header("cookie", cookie)
            .header("x-bilikara-client", "test-host")
            .json(&body)
            // Each diagnostic probe has a five-second deadline; unreachable
            // targets can use several probes before rendering the result.
            // Keep ordinary HTTP checks short, with a separate diagnostic
            // budget for offline/low-priority test execution.
            .timeout(Duration::from_secs(
                if path.starts_with("/api/diagnostics/") {
                    30
                } else {
                    5
                },
            ))
            .send()
            .unwrap()
    };
    for origin in ["https://evil.test", "http://tauri.localhost", "null"] {
        let foreign = client
            .post(format!("{base}/api/session-users/add"))
            .header("cookie", &cookie)
            .header("origin", origin)
            .json(&json!({"name":"Attacker"}))
            .send()
            .unwrap();
        assert_eq!(foreign.status(), 403);
    }
    assert_eq!(
        post("/api/session-users/add", json!({"name":"Alice"}), &cookie).status(),
        200
    );
    let snapshot: Value = client
        .get(format!("{base}/api/state"))
        .header("cookie", &cookie)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(snapshot["data"]["session_users"], json!(["Alice"]));
    assert_eq!(snapshot["data"]["capabilities"]["native_host"], true);
    assert!(!snapshot.to_string().contains("host-token"));
    let network = &snapshot["data"]["network"];
    assert_eq!(
        network["port"],
        json!({"value":host.local_port(),"status":"new","previous":null})
    );
    assert_eq!(network["settings"], json!({"auto_switch_same_ssid":false}));
    assert_eq!(network["switch_capability"], "unsupported");
    assert_eq!(network.get("same_ssid"), Some(&Value::Null));
    assert!(network["switch"].is_null());
    let mut changes = host.subscribe_network();
    let before = *changes.borrow_and_update();
    let refreshed = client
        .post(format!("{base}/api/network/refresh"))
        .header("cookie", &cookie)
        .header("x-bilikara-client", "test-host")
        .send()
        .unwrap();
    assert_eq!(refreshed.status(), 200);
    let refreshed: Value = refreshed.json().unwrap();
    assert_eq!(
        refreshed["data"]["network"]["generation"],
        before.generation + 1
    );
    assert_eq!(refreshed["data"]["network"]["last_reason"], "manual");
    assert_eq!(
        refreshed["data"]["remote_access"],
        snapshot["data"]["remote_access"]
    );
    assert!(changes.has_changed().unwrap());
    assert_eq!(
        changes.borrow_and_update().generation,
        before.generation + 1
    );
    assert_eq!(
        post(
            "/api/network/settings",
            json!({"auto_switch_same_ssid":"true"}),
            &cookie
        )
        .status(),
        400
    );
    let unavailable = post(
        "/api/network/settings",
        json!({"auto_switch_same_ssid":true}),
        &cookie,
    );
    assert_eq!(unavailable.status(), 409);
    assert_eq!(
        unavailable.json::<Value>().unwrap()["code"],
        "network_switch_unsupported"
    );
    assert_eq!(
        post(
            "/api/network/settings",
            json!({"auto_switch_same_ssid":false}),
            &cookie
        )
        .json::<Value>()
        .unwrap()["data"],
        json!({"settings":{"auto_switch_same_ssid":false}})
    );
    let settings: Value =
        serde_json::from_slice(&std::fs::read(directory.join("host-network.json")).unwrap())
            .unwrap();
    assert_eq!(
        settings,
        json!({"schema_version":1,"port":host.local_port(),"auto_switch_same_ssid":false})
    );
    let remote_url = snapshot["data"]["remote_access"]["local_url"]
        .as_str()
        .unwrap();
    assert_eq!(remote_url, format!("{base}/remote"));
    let port = url::Url::parse(&base).unwrap().port();
    let lan_urls = snapshot["data"]["remote_access"]["lan_urls"]
        .as_array()
        .unwrap();
    let mut published = Vec::new();
    for address in lan_urls {
        let url = url::Url::parse(address.as_str().unwrap()).unwrap();
        assert_eq!(url.path(), "/remote");
        assert!(url.query().is_none());
        assert_eq!(url.port(), port);
        published.push(url.host_str().unwrap().to_owned());
    }
    // The running Host publishes the shared LAN policy's current addresses.
    assert_eq!(published, local_lan_ipv4_addresses());
    assert_eq!(
        snapshot["data"]["remote_access"]["preferred_url"],
        lan_urls
            .first()
            .cloned()
            .unwrap_or_else(|| json!(remote_url))
    );
    for (mode, dest) in [
        ("cors", "empty"),
        ("no-cors", "image"),
        ("navigate", "iframe"),
    ] {
        let forbidden = client
            .get(remote_url)
            .header("sec-fetch-mode", mode)
            .header("sec-fetch-dest", dest)
            .send()
            .unwrap();
        assert_eq!(forbidden.status(), 403);
        assert!(forbidden.headers().get("set-cookie").is_none());
    }
    let join = client
        .get(remote_url)
        .header("sec-fetch-site", "cross-site")
        .header("sec-fetch-mode", "navigate")
        .header("sec-fetch-dest", "document")
        .send()
        .unwrap();
    assert_eq!(join.status(), 200);
    assert!(join.headers().get("location").is_none());
    let remote_cookie = join.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    assert_ne!(remote_cookie, cookie);
    let entry_html = join.text().unwrap();
    assert!(entry_html.contains("url=/remote\""));
    assert!(!entry_html.contains(remote_cookie.split('=').nth(1).unwrap()));
    // A refresh renders the page directly, reusing either Remote or Host
    // identity. Opening Remote in the Host's browser must not replace its cookie.
    for existing in [&remote_cookie, &cookie] {
        let page = client
            .get(remote_url)
            .header("cookie", existing)
            .send()
            .unwrap();
        assert_eq!(page.status(), 200);
        assert!(page.headers().get("set-cookie").is_none());
        assert!(page.text().unwrap().contains("shared UI"));
    }
    // First visits, legacy links and a stale cookie after restart all join
    // without invitation validation. These are still Remote-only identities.
    for suffix in ["/remote/", "/remote.html", "/remote?invite=expired"] {
        let entry = client
            .get(format!("{base}{suffix}"))
            .header("cookie", "bilikara_native=previous-host-lifetime")
            .send()
            .unwrap();
        assert_eq!(entry.status(), 200);
        assert!(entry.headers().get("set-cookie").is_some());
    }
    assert_eq!(
        post(
            "/api/session-users/add",
            json!({"name":"MustNotAdd"}),
            &remote_cookie
        )
        .status(),
        403
    );
    assert_eq!(
        post(
            "/api/remote-identity/register",
            json!({"name":"Alice"}),
            &remote_cookie
        )
        .status(),
        409
    );
    let registered: Value = post(
        "/api/remote-identity/register",
        json!({"name":"Alice","claim":true}),
        &remote_cookie,
    )
    .json()
    .unwrap();
    assert_eq!(registered["data"]["name"], "Alice");
    let snapshot: Value = client
        .get(format!("{base}/api/state"))
        .header("cookie", &remote_cookie)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert!(snapshot["data"].get("remote_access").is_none());
    assert!(snapshot["data"].get("network").is_none());
    assert_eq!(
        post("/api/network/refresh", json!({}), &remote_cookie).status(),
        403
    );
    assert_eq!(
        post(
            "/api/network/settings",
            json!({"auto_switch_same_ssid":false}),
            &remote_cookie
        )
        .status(),
        403
    );
    assert!(snapshot["data"]["bbdown"].get("login").is_none());
    // Device locale initializes the Host once; Remote peers cannot read/change it.
    let read_language = |credential: &str| {
        client
            .get(format!("{base}/api/ui-language"))
            .header("cookie", credential)
            .send()
            .unwrap()
    };
    assert_eq!(read_language(&remote_cookie).status(), 403);
    assert_eq!(
        post("/api/ui-language", json!({"language":"en"}), &remote_cookie).status(),
        403
    );
    assert!(read_language(&cookie).json::<Value>().unwrap()["data"]["language"].is_null());
    for body in [
        json!({"language":"ja","initialize_only":true}),
        json!({"language":"en","initialize_only":true}),
    ] {
        assert_eq!(
            post("/api/ui-language", body, &cookie)
                .json::<Value>()
                .unwrap()["data"]["language"],
            "ja",
            "A later first-run request must not overwrite the saved choice"
        );
    }
    for body in [
        json!({}),
        json!({"language":"xx"}),
        json!({"language":null}),
        json!({"language":"en","unknown":true}),
    ] {
        assert_eq!(post("/api/ui-language", body, &cookie).status(), 400);
    }
    assert_eq!(
        post(
            "/api/cache-policy",
            json!({"max_cache_items":5}),
            &remote_cookie
        )
        .status(),
        403
    );
    let policy = post(
        "/api/cache-policy",
        json!({"max_cache_items":4,"video_quality":"1080P 高清"}),
        &cookie,
    )
    .json::<Value>()
    .unwrap();
    assert_eq!(policy["data"]["cache_policy"]["max_cache_items"], 4);
    assert_eq!(
        policy["data"]["cache_policy"]["video_quality"],
        "1080P 高清"
    );
    assert!(
        policy["data"]["state_revision"].as_u64().unwrap()
            > snapshot["data"]["state_revision"].as_u64().unwrap()
    );
    assert_eq!(
        post(
            "/api/cache-policy",
            json!({"max_cache_items":2,"video_quality":"bad"}),
            &cookie
        )
        .status(),
        400
    );
    let saved: Value =
        serde_json::from_slice(&std::fs::read(directory.join("native-preferences.json")).unwrap())
            .unwrap();
    assert_eq!(saved["cache"]["max_cache_items"], 4);
    assert_eq!(saved["cache"]["video_quality"], "1080P 高清");
    assert_eq!(saved["language"], "ja", "Cache updates retain UI language");
    // A failed write cannot publish an in-memory change or destroy the prior file.
    std::fs::create_dir(directory.join("native-preferences.pending")).unwrap();
    assert_eq!(
        post("/api/cache-policy", json!({"max_cache_items":1}), &cookie).status(),
        503
    );
    assert_eq!(
        post("/api/ui-language", json!({"language":"en"}), &cookie).status(),
        503
    );
    assert_eq!(
        read_language(&cookie).json::<Value>().unwrap()["data"]["language"],
        "ja"
    );
    std::fs::remove_dir(directory.join("native-preferences.pending")).unwrap();
    let unchanged = client
        .get(format!("{base}/api/state"))
        .header("cookie", &cookie)
        .send()
        .unwrap()
        .json::<Value>()
        .unwrap();
    assert_eq!(
        unchanged["data"]["cache_policy"],
        policy["data"]["cache_policy"]
    );
    assert_eq!(
        post("/api/ui-language", json!({"language":"zh"}), &cookie)
            .json::<Value>()
            .unwrap()["data"]["language"],
        "zh"
    );
    let saved_language: Value =
        serde_json::from_slice(&std::fs::read(directory.join("native-preferences.json")).unwrap())
            .unwrap();
    assert_eq!(
        saved_language["cache"], saved["cache"],
        "Language updates retain cache settings"
    );
    assert_eq!(saved_language["language"], "zh");
    // Local fixtures: pagination/search/random must not contact D1 or Bilibili.
    let entries: Vec<Value> = (0..221).map(|index| json!({
        "bvid":format!("BV{index:010}"),"title":format!("卡拉 高达 {index}"),"mid":"123",
        "url":format!("https://www.bilibili.com/video/BV{index:010}"),"owner_name":"Fixture",
        "fav_uid":"123","fav_folder_id":"456"
    })).collect();
    for (file, value) in [
        (
            "gatcha_uids.json",
            json!({"schema_version":2,"uids":["123"],"profiles":{}}),
        ),
        (
            "gatcha_cache.json",
            json!({"schema_version":3,"uids":{"123":entries},"profiles":{}}),
        ),
        (
            "gatcha_favlist.json",
            json!({"schema_version":2,"uids":["123"],"folders":[{"id":"456","uid":"123","title":"卡拉","media_count":221}],"items":entries}),
        ),
    ] {
        std::fs::write(directory.join(file), serde_json::to_vec(&value).unwrap()).unwrap();
    }
    let get = |path: &str| {
        client
            .get(format!("{base}{path}"))
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
    };
    for route in [
        "/api/gatcha/browse?uid=123",
        "/api/gatcha/favlist/browse?folder_id=123:456",
    ] {
        let mut ids = std::collections::HashSet::new();
        for offset in [0, 100, 200] {
            let page: Value = get(&format!("{route}&limit=100&offset={offset}"))
                .json()
                .unwrap();
            assert_eq!(page["ok"], true, "{page}");
            assert_eq!(page["data"]["matched_count"], 221);
            assert_eq!(page["data"]["has_more"], offset < 200);
            for item in page["data"]["items"].as_array().unwrap() {
                assert!(ids.insert(item["bvid"].as_str().unwrap().to_owned()));
            }
        }
        assert_eq!(ids.len(), 221);
        let page: Value = get(&format!("{route}&q=%E9%AB%98%E8%BE%BE%20220"))
            .json()
            .unwrap();
        assert_eq!(page["data"]["matched_count"], 1);
    }
    assert_eq!(get("/api/gatcha/browse?offset=-1").status(), 400);
    assert_eq!(
        get("/api/gatcha/browse?uid=123").json::<Value>().unwrap()["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        221
    );
    assert_eq!(
        get("/api/gatcha/favlist/browse?folder_id=123:456")
            .json::<Value>()
            .unwrap()["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        221
    );
    assert_eq!(
        get("/api/gatcha/search?q=220").json::<Value>().unwrap()["data"]["items"][0]["bvid"],
        "BV0000000220"
    );
    let config: Value = post(
        "/api/gatcha/pool-config",
        json!({"uid_weight":0,"favlist_weight":100}),
        &remote_cookie,
    )
    .json()
    .unwrap();
    assert_eq!(config["data"]["uid_options"][0]["count"], 221);
    assert_eq!(config["data"]["favlist_folder_options"][0]["id"], "123:456");
    assert_eq!(
        get("/api/gatcha/candidate").json::<Value>().unwrap()["data"]["source"],
        "favlist"
    );
    assert_eq!(
        post(
            "/api/gatcha/uids/preview",
            json!({"uid":"123","cookie":"fake"}),
            &cookie
        )
        .json::<Value>()
        .unwrap()["code"],
        "missing_cookie"
    );
    // Local fixtures: pagination/search/random must not contact D1 or Bilibili.
    let entries: Vec<Value> = (0..221).map(|index| json!({
        "bvid":format!("BV{index:010}"),"title":format!("卡拉 高达 {index}"),"mid":"123",
        "url":format!("https://www.bilibili.com/video/BV{index:010}"),"owner_name":"Fixture",
        "fav_uid":"123","fav_folder_id":"456"
    })).collect();
    for (file, value) in [
        (
            "gatcha_uids.json",
            json!({"schema_version":2,"uids":["123"],"profiles":{}}),
        ),
        (
            "gatcha_cache.json",
            json!({"schema_version":3,"uids":{"123":entries},"profiles":{}}),
        ),
        (
            "gatcha_favlist.json",
            json!({"schema_version":2,"uids":["123"],"folders":[{"id":"456","uid":"123","title":"卡拉","media_count":221}],"items":entries}),
        ),
    ] {
        std::fs::write(directory.join(file), serde_json::to_vec(&value).unwrap()).unwrap();
    }
    let get = |path: &str| {
        client
            .get(format!("{base}{path}"))
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
    };
    for route in [
        "/api/gatcha/browse?uid=123",
        "/api/gatcha/favlist/browse?folder_id=123:456",
    ] {
        let mut ids = std::collections::HashSet::new();
        for offset in [0, 100, 200] {
            let page: Value = get(&format!("{route}&limit=100&offset={offset}"))
                .json()
                .unwrap();
            assert_eq!(page["ok"], true, "{page}");
            assert_eq!(page["data"]["matched_count"], 221);
            assert_eq!(page["data"]["has_more"], offset < 200);
            for item in page["data"]["items"].as_array().unwrap() {
                assert!(ids.insert(item["bvid"].as_str().unwrap().to_owned()));
            }
        }
        assert_eq!(ids.len(), 221);
        let page: Value = get(&format!("{route}&q=%E9%AB%98%E8%BE%BE%20220"))
            .json()
            .unwrap();
        assert_eq!(page["data"]["matched_count"], 1);
    }
    assert_eq!(get("/api/gatcha/browse?offset=-1").status(), 400);
    assert_eq!(
        get("/api/gatcha/search?q=220").json::<Value>().unwrap()["data"]["items"][0]["bvid"],
        "BV0000000220"
    );
    let config: Value = post(
        "/api/gatcha/pool-config",
        json!({"uid_weight":0,"favlist_weight":100}),
        &remote_cookie,
    )
    .json()
    .unwrap();
    assert_eq!(config["data"]["uid_options"][0]["count"], 221);
    assert_eq!(config["data"]["favlist_folder_options"][0]["id"], "123:456");
    assert_eq!(
        get("/api/gatcha/candidate").json::<Value>().unwrap()["data"]["source"],
        "favlist"
    );
    assert_eq!(
        post(
            "/api/gatcha/uids/preview",
            json!({"uid":"123","cookie":"fake"}),
            &cookie
        )
        .json::<Value>()
        .unwrap()["code"],
        "missing_cookie"
    );
    assert_eq!(
        client
            .get(format!("{base}/"))
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("{base}/remote"))
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{base}/media/host-state.json"))
            .header("cookie", &cookie)
            .send()
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        post(
            "/api/playlist/add",
            json!({"url":"http://127.0.0.1/private","requester_name":"Alice"}),
            &cookie
        )
        .status(),
        400
    );
    assert_eq!(
        post("/api/player/volume", json!({"volume_percent":40}), &cookie).status(),
        200
    );
    let boosted: Value = post(
        "/api/player/volume",
        json!({"volume_percent":500}),
        &remote_cookie,
    )
    .json()
    .unwrap();
    assert_eq!(boosted["data"]["player_settings"]["volume_percent"], 500);
    let stale_volume = post(
        "/api/player/volume",
        json!({"volume_percent": 400, "expected_item_incarnation_id": "i-00000000000000000000000000000000-0000000000000001"}),
        &remote_cookie,
    );
    assert_eq!(stale_volume.status(), 409);
    for (path, body) in [
        ("/api/player/volume", json!({"is_muted":true})),
        ("/api/player/key-shift", json!({"key_shift":3})),
        (
            "/api/player/av-delay-action",
            json!({"type":"adjust","delta_ms":200}),
        ),
    ] {
        let mut body = body;
        body["expected_item_incarnation_id"] = json!("obsolete-song");
        assert_eq!(post(path, body, &remote_cookie).status(), 409, "{path}");
    }
    let after_stale: Value = client
        .get(format!("{base}/api/state"))
        .header("Cookie", &cookie)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(
        after_stale["data"]["player_settings"]["volume_percent"],
        500
    );
    let clamped = post("/api/player/volume", json!({"volume_percent":501}), &cookie);
    assert_eq!(clamped.status(), 200);
    assert_eq!(
        clamped.json::<Value>().unwrap()["data"]["player_settings"]["volume_percent"],
        500
    );
    assert_eq!(post("/api/player/volume", json!({}), &cookie).status(), 400);
    assert_eq!(
        post("/api/history/remove", json!({"key":"  "}), &cookie).status(),
        400
    );
    let delay: Value = post(
        "/api/player/av-delay-action",
        json!({"type":"adjust","delta_ms":100}),
        &remote_cookie,
    )
    .json()
    .unwrap();
    assert_eq!(delay["data"]["effective_delay_ms"], 100);
    assert_eq!(
        delay["data"]["state"]["player_settings"]["av_offset_ms"],
        100
    );
    assert_eq!(
        post("/api/diagnostics/markdown", json!({}), &remote_cookie).status(),
        403
    );
    assert_eq!(
        post("/api/rating/submit", json!({}), &remote_cookie).status(),
        400
    );
    assert_eq!(
        post(
            "/api/rating/submit",
            json!({"play_id":"never-played","bvid":"BV1z84y1p7oS","score":4}),
            &remote_cookie
        )
        .status(),
        409
    );
    assert_eq!(
        post(
            "/api/rating/log",
            json!({"message":"do not retain raw client text"}),
            &remote_cookie
        )
        .status(),
        200
    );
    for source in ["played", "history"] {
        let url = format!("{base}/api/playlist/export-data?source={source}");
        assert_eq!(
            client
                .get(&url)
                .header("cookie", &remote_cookie)
                .send()
                .unwrap()
                .status(),
            403
        );
        let exported = client.get(&url).header("cookie", &cookie).send().unwrap();
        assert_eq!(exported.status(), 200);
        let payload: Value = exported.json().unwrap();
        assert_eq!(payload["data"]["source"], source);
        assert!(payload["data"]["rows"].is_array());
        assert!(
            !payload
                .to_string()
                .contains(cookie.split('=').nth(1).unwrap())
        );
    }
    assert_eq!(
        client
            .get(format!(
                "{base}/api/playlist/export-data?source=../host-state.json"
            ))
            .header("cookie", &cookie)
            .send()
            .unwrap()
            .status(),
        400
    );
    for source in ["played", "history"] {
        let url = format!("{base}/api/playlist/export-data?source={source}");
        assert_eq!(
            client
                .get(&url)
                .header("cookie", &remote_cookie)
                .send()
                .unwrap()
                .status(),
            403
        );
        let exported = client.get(&url).header("cookie", &cookie).send().unwrap();
        assert_eq!(exported.status(), 200);
        let payload: Value = exported.json().unwrap();
        assert_eq!(payload["data"]["source"], source);
        assert!(payload["data"]["rows"].is_array());
        assert!(
            !payload
                .to_string()
                .contains(cookie.split('=').nth(1).unwrap())
        );
    }
    assert_eq!(
        client
            .get(format!(
                "{base}/api/playlist/export-data?source=../host-state.json"
            ))
            .header("cookie", &cookie)
            .send()
            .unwrap()
            .status(),
        400
    );
    let os_paths: Vec<String> = ["USERNAME", "USER", "LOGNAME"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .filter(|name| name.len() >= 3)
        .map(|name| format!("/Users/{name}/native-diagnostic-fixture"))
        .collect();
    let diagnostic: Value = post(
        "/api/diagnostics/markdown",
        json!({"browser":{"user_agent":os_paths.join(" ")}}),
        &cookie,
    )
    .json()
    .unwrap();
    let markdown = diagnostic["data"]["markdown"].as_str().unwrap();
    assert!(markdown.contains("rust-native"));
    assert!(markdown.contains("## Host network") && markdown.contains("wifi_bssid_hash"));
    assert!(!markdown.contains(cookie.split('=').nth(1).unwrap()));
    assert!(!markdown.contains("bilibili-login.json"));
    for path in os_paths {
        assert!(
            !markdown.contains(&path),
            "OS usernames must be redacted from diagnostic paths"
        );
        assert!(markdown.contains("native-diagnostic-fixture"));
    }
    // Browser export uses the native renderer callback, not a Host IPC bridge.
    // Inject only the platform renderer here; use real auth/projection/HTTP.
    let mode = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let renderer_mode = mode.clone();
    host.set_export_renderer(Arc::new(move |spec, path| {
        let data: Value = serde_json::from_str(spec).unwrap();
        assert!(data["data"]["rows"].is_array());
        assert_eq!(data["data"]["schema_version"], 1);
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("remote-export-")
        );
        std::fs::write(path, b"\xef\xbb\xbfCSV fixture").unwrap();
        match renderer_mode.load(std::sync::atomic::Ordering::SeqCst) {
            1 => return Err("injected renderer failure".into()),
            2 => std::thread::sleep(Duration::from_millis(500)),
            _ => {}
        }
        Ok(())
    }))
    .unwrap();
    let export_url = format!("{base}/api/playlist/export?format=csv&source=history&page_size=50");
    assert_eq!(client.get(&export_url).send().unwrap().status(), 403);
    assert_eq!(
        client
            .get(&export_url)
            .header("cookie", &remote_cookie)
            .header("origin", "https://evil.test")
            .send()
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!(
                "{base}/api/playlist/export?format=csv&source=../host-state.json"
            ))
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
            .status(),
        400
    );
    let exported = client
        .get(&export_url)
        .header("cookie", &remote_cookie)
        .send()
        .unwrap();
    assert_eq!(exported.status(), 200);
    assert_eq!(
        exported.headers()["content-type"],
        "text/csv; charset=utf-8"
    );
    assert_eq!(exported.headers()["cache-control"], "no-store");
    assert!(
        exported.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .ends_with(".csv\"")
    );
    assert_eq!(
        exported.bytes().unwrap().as_ref(),
        b"\xef\xbb\xbfCSV fixture"
    );
    let sessions: Value = client
        .get(format!("{base}/api/played-sessions"))
        .header("cookie", &remote_cookie)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(sessions["data"][0]["id"], "played-2026-09-25_12-00.json");
    assert_eq!(sessions["data"][0]["started_at"], 1.0);
    let archived = client
        .get(format!(
            "{base}/api/playlist/export?format=csv&source=played-2026-09-25_12-00.json"
        ))
        .header("cookie", &remote_cookie)
        .send()
        .unwrap();
    assert_eq!(archived.status(), 200);
    assert_eq!(
        archived.bytes().unwrap().as_ref(),
        b"\xef\xbb\xbfCSV fixture"
    );
    assert_eq!(
        client
            .get(format!(
                "{base}/api/playlist/export?format=csv&source=played-missing.json"
            ))
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
            .status(),
        404
    );
    mode.store(1, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        client
            .get(&export_url)
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
            .status(),
        503
    );
    mode.store(2, std::sync::atomic::Ordering::SeqCst);
    let parallel_client = client.clone();
    let parallel_url = export_url.clone();
    let parallel_cookie = remote_cookie.clone();
    let download = std::thread::spawn(move || {
        parallel_client
            .get(parallel_url)
            .header("cookie", parallel_cookie)
            .send()
            .unwrap()
            .bytes()
            .unwrap()
    });
    let scratch = directory.join("remote-exports");
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::fs::read_dir(&scratch).unwrap().count() == 0 && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        client
            .get(&export_url)
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
            .status(),
        429
    );
    download.join().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        std::fs::read_dir(&scratch).unwrap().count(),
        0,
        "Completed and failed renders leave no private files"
    );
    for index in 0..3 {
        let item = serde_json::from_value(json!({"id":format!("queue-{index}"),"original_url":"https://www.bilibili.com/video/BV1z84y1p7oS","resolved_url":"https://www.bilibili.com/video/BV1z84y1p7oS?p=1","bvid":"BV1z84y1p7oS","aid":1,"cid":index+1,"page":index+1,"title":"Fixture","part_title":"Fixture","display_title":"Fixture","cover_url":"","embed_url":""})).unwrap();
        assert!(
            execute_app_state(AppStateRequest::AddItem {
                requester_user_id: None,

                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Alice".into(),
                reset_av_delay: false,
                allow_repeat: true,
                now: 10.0
            })
            .error()
            .is_none()
        );
    }
    let read_queue = || -> Value {
        client
            .get(format!("{base}/api/state"))
            .header("cookie", &remote_cookie)
            .send()
            .unwrap()
            .json::<Value>()
            .unwrap()["data"]
            .clone()
    };
    let before_defer = read_queue();
    // This embedded Host has no desktop grants. Loading the optional media
    // companion alone must never enable local requests on it or its Remote.
    assert!(before_defer["capabilities"].get("local_videos").is_none());
    for client in [&cookie, &remote_cookie] {
        let request = json!({"local_video":{"device_id":"host","file_id":"a".repeat(32)},
            "position":"tail","allow_repeat":false});
        let refused = post("/api/playlist/add", request, client);
        assert_eq!(refused.status(), 404);
        let error = refused.json::<Value>().unwrap();
        assert_eq!(error["code"], "not_found");
        assert_eq!(error["error"], "not_found");
    }
    assert_eq!(read_queue()["queue_version"], before_defer["queue_version"]);
    let audio_request = json!({"item_id":before_defer["current_item"]["id"],"expected_item_incarnation_id":before_defer["current_item"]["item_incarnation_id"],"page":999});
    assert_eq!(
        post("/api/cache/audio", audio_request.clone(), "").status(),
        403
    );
    for authorized in [&cookie, &remote_cookie] {
        for page in [json!(0), json!(-1), json!(1.5), json!("2"), json!(999)] {
            let mut body = audio_request.clone();
            body["page"] = page;
            assert_eq!(post("/api/cache/audio", body, authorized).status(), 400);
        }
        let mut stale = audio_request.clone();
        stale["expected_item_incarnation_id"] = json!("stale");
        assert_eq!(post("/api/cache/audio", stale, authorized).status(), 409);
    }
    let after_audio = read_queue();
    assert_eq!(after_audio["audio_supplements"], json!({}));
    assert_eq!(
        after_audio["playlist"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| &v["id"])
            .collect::<Vec<_>>(),
        before_defer["playlist"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| &v["id"])
            .collect::<Vec<_>>()
    );
    let defer = json!({
        "item_id": before_defer["current_item"]["id"],
        "expected_item_incarnation_id": before_defer["current_item"]["item_incarnation_id"],
        "playback_generation": before_defer["playback_generation"],
        "expected_playlist_item_ids": ["queue-1", "queue-2"], "index": 1,
    });
    // Experimental gesture is Host-only; the existing Remote operations below
    // keep their unchanged permissions and behavior.
    assert_eq!(
        post("/api/playlist/defer-current", defer.clone(), &remote_cookie).status(),
        403
    );
    let deferred = post("/api/playlist/defer-current", defer.clone(), &cookie);
    assert_eq!(deferred.status(), 200);
    let after_defer = deferred.json::<Value>().unwrap()["data"].clone();
    assert_eq!(after_defer["current_item"]["id"], "queue-1");
    assert_eq!(after_defer["playlist"][1]["id"], "queue-0");
    assert_eq!(
        post("/api/playlist/defer-current", defer, &cookie).status(),
        409
    );
    let invalid = json!({
        "item_id": "queue-1", "expected_item_incarnation_id": after_defer["current_item"]["item_incarnation_id"],
        "playback_generation": after_defer["playback_generation"],
        "expected_playlist_item_ids": ["queue-2", "queue-0"], "index": -1,
    });
    assert_eq!(
        post("/api/playlist/defer-current", invalid, &cookie).status(),
        400
    );
    // Keep exercising real Remote mutations, not a move of the already-first
    // item or play-now on the song the deferral just made current.
    assert_eq!(read_queue()["playlist"][0]["id"], "queue-2");
    assert_eq!(
        post(
            "/api/playlist/move-next",
            json!({"item_id":"queue-0"}),
            &remote_cookie
        )
        .status(),
        200
    );
    assert_eq!(read_queue()["playlist"][0]["id"], "queue-0");
    assert_eq!(
        post(
            "/api/playlist/play-now",
            json!({"item_id":"queue-2"}),
            &remote_cookie
        )
        .status(),
        200
    );
    assert_eq!(read_queue()["current_item"]["id"], "queue-2");
    assert_eq!(
        post(
            "/api/playlist/remove",
            json!({"item_id":"queue-0"}),
            &remote_cookie
        )
        .status(),
        200
    );
    assert!(
        !read_queue()["playlist"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "queue-0")
    );
    assert_eq!(
        post("/api/playlist/clear", json!({}), &remote_cookie).status(),
        403
    );
    let song_log = directory.join("logs/native/exit-fixture.log");
    std::fs::create_dir_all(song_log.parent().unwrap()).unwrap();
    std::fs::write(&song_log, b"download log").unwrap();
    let diagnostic = directory.join("logs/startup.log");
    std::fs::write(&diagnostic, b"keep startup diagnostic").unwrap();
    drop(host);
    assert!(!song_log.exists());
    assert!(diagnostic.exists());
    assert!(untouched.join("keep.txt").is_file());
    std::thread::sleep(Duration::from_millis(500));
    execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    // Only this test's uniquely named private directory is removed.
    std::fs::remove_dir_all(&directory).unwrap();
}
