// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::user_sync::{Rows, Singer, Song};
use crate::native_host::stats::scoped::display::serve;

const ROUTE: &str = "/api/stats/song-display";
const ONE: &str = "BV9000000001";
const TWO: &str = "BV9000000002";

fn fixture() -> (Host, Value) {
    let host = Host::new();
    std::fs::create_dir_all(&host.context.cache_root).unwrap();
    with_app(|app| {
        app.sync_change(|s| {
            s.root = "https://fixture.invalid".into();
            s.login(Some("42".into()), "pending");
            let mut rows = Rows::default();
            for (n, bv) in [ONE, TWO].into_iter().enumerate() {
                let id = format!("77000000-0000-4000-8000-{n:012}");
                rows.singers.push(Singer {
                    singer_id: id.clone(),
                    display_name: format!("Singer{n}"),
                    name_updated_at: 1,
                    last_used_at: 2,
                });
                rows.songs.push(Song {
                    event_id: format!("88000000-0000-4000-8000-{n:012}"),
                    singer_id: id,
                    page: 1,
                    bvid: bv.into(),
                    ended_at: (crate::native_host::now() * 1000.) as u64
                        - 1000
                        - n as u64 * 31 * 86400000,
                });
            }
            s.account_mut().unwrap().restore(rows);
            s.status = "ready".into();
            Ok(())
        })
        .unwrap();
        Ok(())
    })
    .unwrap();
    let c = &host.snapshot()["capabilities"]["account_history"];
    assert_eq!(c["account"], true);
    (
        host,
        json!({"access_revision":c["access_revision"],"account_revision":c["account_revision"],"range":"all","bvids":[TWO,ONE]}),
    )
}
fn summary(h: &Host, q: &Value) -> Value {
    api::dispatch(
        &h.context,
        &h.identity,
        true,
        &Method::GET,
        "/api/stats/summary",
        &format!(
            "scope=account&range=all&access_revision={}",
            q["access_revision"].as_str().unwrap()
        ),
        Value::Null,
    )
    .unwrap()
}
fn metadata(bv: &str) -> Value {
    json!({"code":0,"data":{"bvid":bv,"title":" Guest song ","owner":{"name":"Uploader"},"pic":"//i0.hdslb.com/demo.jpg#fragment"}})
}

#[test]
fn song_display_authenticates_before_validation_and_rejects_changed_or_unranked_ids() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (h, q) = fixture();
    let lan = Identity {
        token: with_app(|a| a.native_join_remote("", "remote".into())).unwrap(),
        loopback: false,
        client: "phone".into(),
    };
    for body in [Value::Null, q.clone()] {
        let e = api::dispatch(&h.context, &lan, true, &Method::POST, ROUTE, "", body).unwrap_err();
        assert_eq!((e.status, e.code.as_str()), (403, "forbidden"));
    }
    let profiles = summary(&h, &q)["profiles"].clone();
    let handle = &profiles
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["label"] == "Singer0")
        .unwrap()["handle"];
    for (field, v) in [
        ("bvids", json!([ONE, "BV0000000003"])),
        ("bvids", json!([ONE, ONE])),
        ("bvids", json!([])),
        (
            "bvids",
            json!((1..=12).map(|i| format!("BV{i:010}")).collect::<Vec<_>>()),
        ),
        ("bvids", json!(["BV00000000/1"])),
        ("range", json!("7d")),
        ("range", json!("30d")),
        ("singer", handle.clone()),
        ("singer", json!("expired")),
        ("uid", json!("42")),
        ("account_revision", json!("wrong")),
        ("access_revision", json!("0")),
    ] {
        let mut invalid = q.clone();
        invalid[field] = v;
        let err = serve(&h.context, &h.identity, "", invalid, |_| {
            panic!("unexpected lookup")
        })
        .unwrap_err();
        assert_eq!(
            err.code,
            if field.ends_with("revision") {
                "access_changed"
            } else {
                "invalid_stats_query"
            },
            "{field}"
        );
    }
    let mut single = q.clone();
    single["singer"] = handle.clone();
    single["bvids"] = json!([ONE]);
    let e = serve(&h.context, &h.identity, "", single, |bv| {
        assert_eq!(bv, ONE);
        // Work is outside the AppState lock. A different recipient cannot
        // inherit the first page's answer while metadata is being fetched.
        with_app(|app| {
            app.sync_change(|s| {
                s.login(Some("43".into()), "pending");
                Ok(())
            })
            .unwrap();
            Ok(())
        })
        .unwrap();
        Ok(metadata(bv))
    })
    .unwrap_err();
    assert_eq!(e.code, "access_changed");
}

#[test]
fn song_display_host_cache_clear_evicts_disk_and_warm_summary_hints() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (h, mut q) = fixture();
    q["bvids"] = json!([TWO]);
    let answer = serve(&h.context, &h.identity, "", q.clone(), |bv| {
        Ok(metadata(bv))
    })
    .unwrap();
    assert_eq!(answer["songs"][0]["title"], "Guest song");
    let file = h.context.cache_root.join(".stats-song-display.json");
    assert!(file.is_file());
    assert!(summary(&h, &q).to_string().contains("Guest song"));
    crate::native_host::cache::clear(&h.context).unwrap();
    assert!(!file.exists());
    assert!(!summary(&h, &q).to_string().contains("Guest song"));
}

#[test]
fn song_display_cache_survives_summary_hits_without_revision_or_state_push() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (h, q) = fixture();
    let before = summary(&h, &q);
    let state = h.snapshot();
    let frame = with_app(|app| app.native_sse_frame(true)).unwrap();
    let answer = serve(&h.context, &h.identity, "", q.clone(), |bv| {
        assert_eq!(bv, TWO, "use request order");
        let busy = serve(&h.context, &h.identity, "", q.clone(), |_| {
            panic!("second page")
        })
        .unwrap();
        assert_eq!(busy["pending"], json!([TWO, ONE]));
        Ok(metadata(bv))
    })
    .unwrap();
    assert_eq!(
        answer["songs"],
        json!([{"bvid":TWO,"title":"Guest song","owner_name":"Uploader","cover_url":"https://i0.hdslb.com/demo.jpg"}])
    );
    assert_eq!(answer["pending"], json!([ONE]));
    assert!(answer["retry_after_ms"].as_u64().unwrap() > 0);
    let after = summary(&h, &q);
    assert_eq!(after["generated_at"], before["generated_at"]);
    assert_eq!(after["totals"], before["totals"]);
    let second = |v: &Value| {
        v["top_songs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["bvid"] == TWO)
            .unwrap()
            .clone()
    };
    assert_eq!(second(&before)["title"], "");
    assert_eq!(second(&after)["title"], "Guest song");
    assert_eq!(second(&after)["cover_url"], answer["songs"][0]["cover_url"]);
    for key in ["access_revision", "account_revision"] {
        assert_eq!(after[key], q[key]);
        assert_eq!(answer[key], q[key])
    }
    assert_eq!(h.snapshot()["state_revision"], state["state_revision"]);
    assert_eq!(with_app(|app| app.native_sse_frame(true)).unwrap(), frame);
    let mut cached = q.clone();
    cached["bvids"] = json!([TWO]);
    assert_eq!(h.post(ROUTE, cached.clone()).unwrap()["pending"], json!([]));
}

#[test]
fn song_display_rechecks_data_revision_during_lookup_and_keeps_its_result() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (h, mut q) = fixture();
    q["bvids"] = json!([ONE]);
    let e = serve(&h.context, &h.identity, "", q.clone(), |bv| {
        with_app(|app| {
            app.sync_change(|s| {
                s.status = "retry".into();
                Ok(())
            })
            .unwrap();
            Ok(())
        })
        .unwrap();
        Ok(metadata(bv))
    })
    .unwrap_err();
    assert_eq!(e.code, "access_changed");
    let c = &h.snapshot()["capabilities"]["account_history"];
    assert_eq!(c["access_revision"], q["access_revision"]);
    q["account_revision"] = c["account_revision"].clone();
    for _ in 0..2 {
        let answer = serve(&h.context, &h.identity, "", q.clone(), |_| {
            panic!("looked up again")
        })
        .unwrap();
        assert_eq!(answer["pending"], json!([]));
        assert_eq!(answer["songs"][0]["bvid"], ONE);
        assert_eq!(answer["retry_after_ms"], 0);
    }
}

#[test]
fn song_display_page_samples_match_the_answers() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let page: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/account_stats_v2/song_display.json"
    )))
    .unwrap();
    // The samples show placeholder numbers, revisions and rounded waits.
    let sample = |name: &str| {
        let text = page["replies"][name].to_string();
        let text = text
            .replace("BV0000000001", ONE)
            .replace("BV0000000002", TWO);
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let same = |name: &str, mut real: Value, q: &Value| {
        let mut sample = sample(name);
        for key in ["access_revision", "account_revision"] {
            assert_eq!(real[key], q[key], "{name}");
            sample[key] = q[key].clone();
        }
        let wait = sample["retry_after_ms"].as_u64().unwrap();
        let shown = real["retry_after_ms"].as_u64().unwrap();
        assert!(
            shown <= wait && shown >= wait.saturating_sub(999),
            "{name}: {shown}"
        );
        real["retry_after_ms"] = json!(wait);
        assert_eq!(real, sample, "{name}");
    };
    let error = |status| crate::bilibili_service::BilibiliServiceError {
        kind: "network".into(),
        message: String::new(),
        status_code: Some(status),
        api_code: None,
    };
    let song = |bv: &str| {
        Ok(if bv == ONE {
            json!({"code":0,"data":{"bvid":bv,"title":"Song","owner":{"name":"Uploader"},"pic":"https://i0.hdslb.com/cover.jpg"}})
        } else {
            json!({"code":0,"data":{"bvid":bv,"title":"Another song"}})
        })
    };
    for (name, status) in [("offline", 503), ("cooldown", 429)] {
        let (h, mut q) = fixture();
        q["bvids"] = json!([ONE, TWO]);
        let real = serve(&h.context, &h.identity, "", q.clone(), |_| {
            Err(error(status))
        })
        .unwrap();
        same(name, real, &q);
    }
    let (h, mut q) = fixture();
    q["bvids"] = json!([ONE, TWO]);
    let real = serve(&h.context, &h.identity, "", q.clone(), song).unwrap();
    same("partial", real, &q);
    // The page asks again after the wait, for what is still missing.
    std::thread::sleep(std::time::Duration::from_millis(1001));
    let mut rest = q.clone();
    rest["bvids"] = json!([TWO]);
    let real = serve(&h.context, &h.identity, "", rest, song).unwrap();
    same("complete", real, &q);
    let real = serve(&h.context, &h.identity, "", q.clone(), |_| {
        panic!("both are known")
    })
    .unwrap();
    same("cached", real, &q);
    drop(h);
    let (h, mut q) = fixture();
    q["bvids"] = json!([ONE]);
    let real = serve(&h.context, &h.identity, "", q.clone(), |_| Err(error(404))).unwrap();
    same("missing", real, &q);
}
