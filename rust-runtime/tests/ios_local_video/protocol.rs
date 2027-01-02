// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use crate::{
    files::{SUCCESS, code, failure},
    policy::{Action, Requests, parse, script},
};
use bilikara_runtime::native_host::{Selection, local_source::Failure};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

const KEY: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn the_page_can_only_announce_or_pick_one_file_or_folder() {
    assert!(matches!(
        parse(r#"{"id":"document","op":"document"}"#),
        Some((_, Action::Document))
    ));
    for kind in ["file", "folder"] {
        let request = json!({"op":"pick","id":"a","kind":kind});
        let (_, Action::Pick(choice)) = parse(&request.to_string()).unwrap() else {
            panic!()
        };
        assert_eq!(choice.kind == Selection::Files, kind == "file");
    }
}

#[test]
fn only_files_can_supply_a_location_and_only_known_messages_pass() {
    for mut op in [
        json!({"op":"register","paths":["/a"]}),
        json!({"op":"check_save","target":"a"}),
        json!({"op":"documents"}),
        json!({"op":"list","path":null}),
        json!({"op":"pick","kind":"files","token":"secret"}),
        json!({"op":"pick","kind":"tree","bookmark":"abc"}),
        json!({"op":"pick","kind":"tree"}),
        json!({"op":"pick","kind":"file","root_id":null}),
        json!({"op":"pick","kind":"folder","path":"private"}),
        json!({"op":"list"}),
        json!({"op":"reset"}),
        json!({"op":"pick","kind":"files","root_id":32}),
        json!({"op":"pick","kind":"tree","root_id":"a".repeat(31)}),
        json!({"op":"refresh","root_id":KEY.to_uppercase()}),
        json!({"op":"cancel","job_id":"../a"}),
        json!({"op":"remove","root_id":null}),
        json!({"op":"reset","nested":{"path":"a"}}),
        json!({"op":"rename","file_id":KEY,"title":"a","artist":null}),
        json!({"op":"rename","file_id":"a","title":"a","artist":""}),
        json!({"op":"set_allow_lan","allow_lan":1}),
        json!({"op":"document"}),
        json!({"op":"unknown"}),
    ] {
        op["id"] = json!("1");
        assert!(
            matches!(parse(&op.to_string()), Some((_, Action::Invalid))),
            "{op}"
        );
    }
    for body in [
        r#"{"op":"list","op":"reset","id":"1"}"#,
        r#"{"op":"pick","id":"1","kind":"tree","kind":"files"}"#,
        r#"{"op":"document","id":"document","extra":1}"#,
    ] {
        assert!(matches!(parse(body), Some((_, Action::Invalid))));
    }
    for body in [
        "{}",
        "[]",
        "{",
        r#"{"op":"list","id":null}"#,
        r#"{"op":"list","id":"1","id":"2"}"#,
    ] {
        assert!(parse(body).is_none());
    }
}

#[test]
fn ids_and_utf16_payloads_are_bounded_like_nsstring() {
    for id in ["", "a_b", "a+", "/", "歌", &"a".repeat(65)] {
        assert!(parse(&json!({"id":id,"op":"list"}).to_string()).is_none());
    }
    let id = "aZ9-".repeat(16);
    let mut body = json!({"id":id,"op":"pick","kind":"file"}).to_string();
    body.push_str(&" ".repeat(4096 - body.encode_utf16().count()));
    assert!(matches!(parse(&body), Some((_, Action::Pick(_)))));
    body.push(' ');
    assert!(matches!(parse(&body), Some((_, Action::Invalid))));
}

fn payload(script: &str) -> Value {
    let value = script
        .split_once("bilikara:local-video-reply',{detail:")
        .unwrap()
        .1
        .strip_suffix("}))")
        .unwrap();
    let text: String = serde_json::from_str(value).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn foundation_statuses_reach_the_page_by_name_independent_of_declaration_order() {
    let header = include_str!("../../../src-tauri/src/ios_local_video/files.h");
    let statuses = header
        .split_once("enum {")
        .unwrap()
        .1
        .split_once("};")
        .unwrap()
        .0
        .split(',')
        .map(|line| {
            let (name, value) = line.split_once('=').expect("status needs a fixed value");
            (name.trim(), value.trim().parse::<i32>().unwrap())
        })
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(statuses.len(), 8);
    assert_eq!(statuses["BKLVSuccess"], SUCCESS);
    assert_eq!(SUCCESS, 0);
    for (name, number, expected, reason) in [
        ("BKLVCancelled", 1, Failure::Cancelled, "busy"),
        ("BKLVOffline", 2, Failure::Offline, "unavailable"),
        (
            "BKLVPermissionLost",
            3,
            Failure::PermissionLost,
            "permission",
        ),
        ("BKLVUnseekable", 4, Failure::Unseekable, "invalid_file"),
        (
            "BKLVNotDownloaded",
            5,
            Failure::NotDownloaded,
            "unavailable",
        ),
        ("BKLVMissing", 6, Failure::Missing, "file_gone"),
        ("BKLVReadFailed", 7, Failure::Read, "unavailable"),
    ] {
        assert_eq!(statuses[name], number, "{name}");
        let error = failure(statuses[name]);
        assert_eq!(error, expected, "{name}");
        assert_eq!(payload(&script(KEY, "a", Err(code(error))))["code"], reason);
    }
    assert_eq!(failure(i32::MAX), Failure::Read);
    assert_eq!(
        payload(&script(KEY, "a", Err(code(Failure::TooMany))))["code"],
        "too_many_files"
    );
    assert_eq!(
        payload(&script(KEY, "a", Err("read_timeout")))["code"],
        "unavailable"
    );
}

#[test]
fn replies_use_fixed_codes_and_one_quoted_json_string_for_the_original_document() {
    let data = json!({"label":"');bad(\"\\\n🎤"});
    let js = script(KEY, "video-1", Ok(data.clone()));
    assert!(js.contains("BilikaraIosPlatform?.available?.()"));
    assert!(js.contains(&format!("remoteMode.documentId()===\"{KEY}\"")));
    assert_eq!(payload(&js), json!({"id":"video-1","ok":true,"data":data}));
    for code in [
        "permission",
        "invalid_file",
        "file_gone",
        "unavailable",
        "overlap",
        "too_many_files",
        "busy",
    ] {
        assert_eq!(payload(&script(KEY, "a", Err(code)))["code"], code);
    }
    let error = script(KEY, "a", Err("raw system error: /private/name.mp4"));
    assert!(!error.contains("private"));
    assert_eq!(payload(&error)["code"], "unavailable");
}

#[test]
fn both_channels_must_announce_the_document_in_either_order() {
    let mut requests = Requests::default();
    requests.announce();
    assert_eq!(requests.document(), None);
    assert_eq!(requests.admit("a").unwrap_err(), "forbidden");
    requests.platform(Some("first"));
    assert_eq!(requests.document(), Some("first"));
    let (_, first) = requests.admit("a").unwrap();
    requests.platform(Some("second"));
    assert!(first.load(Ordering::Acquire));
    assert_eq!(requests.admit("a").unwrap_err(), "forbidden");
    requests.announce();
    let (_, second) = requests.admit("a").unwrap();
    requests.announce();
    assert!(second.load(Ordering::Acquire));
    requests.platform(None);
    assert_eq!(requests.document(), None);
    requests.platform(Some("restored"));
    assert_eq!(requests.admit("a").unwrap_err(), "forbidden");
    requests.announce();
    assert!(requests.admit("a").is_ok());
}

#[test]
fn a_removed_picker_frees_its_slot_before_reselection_and_cannot_finish_twice() {
    let mut requests = Requests::default();
    requests.platform(Some(KEY));
    requests.announce();
    let (old, retired) = requests.admit("old").unwrap();
    assert_eq!(requests.admit("next").unwrap_err(), "busy");
    let cancelled = Ok(Value::Null);
    assert_eq!(
        requests.finish(old, cancelled.clone()),
        Some(("old".into(), cancelled))
    );
    assert!(retired.load(Ordering::Acquire));
    let (fresh, live) = requests.admit("next").unwrap();
    let answer = Ok(json!({"grant":KEY,"name":"folder"}));
    assert!(requests.finish(old, answer.clone()).is_none());
    assert!(requests.picking());
    assert!(!live.load(Ordering::Acquire));
    assert_eq!(
        requests.finish(fresh, answer.clone()),
        Some(("next".into(), answer))
    );
}

#[test]
fn navigation_or_bfcache_retires_picks_and_late_replies_despite_reused_web_ids() {
    let mut requests = Requests::default();
    requests.platform(Some("a"));
    requests.announce();
    let (old, retired) = requests.admit("video-1").unwrap();
    requests.platform(None);
    assert!(retired.load(Ordering::Acquire));
    assert!(!requests.picking());
    requests.platform(Some("b"));
    requests.announce();
    let (next, fresh) = requests.admit("video-1").unwrap();
    assert_ne!(old, next);
    assert!(requests.finish(old, Ok(json!({}))).is_none());
    assert!(!fresh.load(Ordering::Acquire));
    assert!(requests.finish(next, Ok(Value::Null)).is_some());
}
