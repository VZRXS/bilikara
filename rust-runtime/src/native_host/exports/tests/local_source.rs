// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::local_source::fixture as local;
use std::io::{Cursor, Read};

fn history() -> Vec<HistoryEntry> {
    let network = |key: &str, url: &str, at: f64| {
        serde_json::from_value(json!({"key":key,"title":"Online","display_title":"Online",
            "original_url":url,"resolved_url":url,"requested_at":at}))
        .unwrap()
    };
    let mut plain = local::history(local::OTHER);
    plain.artist.clear();
    plain.requested_at = 5.;
    vec![
        plain,
        network(
            "BV1z84y1p7oS:p1",
            "https://www.bilibili.com/video/BV1z84y1p7oS",
            1.,
        ),
        local::history(local::FILE),
        network(
            "youtube:YE7VzlLtp-4",
            "https://www.youtube.com/watch?v=YE7VzlLtp-4",
            4.,
        ),
    ]
}

fn render(data: &Value, format: &str, page_size: usize) -> Vec<u8> {
    let dir = crate::native_host_storage::upgrade::Fixture::new();
    let output = dir.dir().join("render");
    let font = Path::new(env!("CARGO_MANIFEST_DIR")).join("../static/fonts/SourceHanSans-VF.ttf");
    let spec = json!({"format":format, "data":data, "pageSize":page_size});
    render_rust_export(&spec.to_string(), &output, &font, "test").unwrap();
    std::fs::read(output).unwrap()
}

#[test]
fn mixed_preview_and_csv_keep_only_the_permitted_label_and_skip_url_inference() {
    let history = history();
    // The title is the whole file name. The artist is not put before it again.
    let titled = local::TITLE;
    let mut baseline = None;
    for scope in [RecordScope::Host, RecordScope::Lan { allow_local: true }] {
        let data = encode(
            1,
            "history",
            project_for(scope, &history, &[], "history").unwrap(),
        )
        .unwrap();
        let rows = data["rows"].as_array().unwrap();
        assert_eq!(rows[1]["title"], titled);
        assert_eq!(
            render_error_for_log(&data, &format!("PRIVATE-OS: {titled}")),
            "export_failed"
        );
        assert_eq!(rows[3]["title"], local::TITLE);
        assert_eq!(rows[1]["at"], 3.);
        assert_eq!(rows[1]["count"], 2);
        assert_eq!(rows[1]["requester"], "Alice");
        assert_eq!(rows[1]["owner_mid"], 0);
        for k in ["bvid", "url", "original_url", "owner", "part"] {
            assert_eq!(rows[1][k], "");
        }
        let csv = render(&data, "csv", 50);
        for marker in [
            local::FILE,
            local::OTHER,
            "PRIVATE-ROOT",
            "PRIVATE-SUB",
            "PRIVATE-BOOKMARK",
            "PRIVATE-TRACK",
            "PRIVATE-EMBEDDED",
            "local:host:",
        ] {
            assert!(!data.to_string().contains(marker));
            assert!(!std::str::from_utf8(&csv).unwrap().contains(marker));
        }
        let mut file = csv::Reader::from_reader(csv.as_slice());
        assert_eq!(file.headers().unwrap().get(11), Some("来源"));
        let records = file.records().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(records.len(), 4);
        assert_eq!(&records[1][1], titled);
        assert_eq!(&records[3][1], local::TITLE);
        assert_eq!(&records[1][6], "2");
        assert!(!records[1][7].is_empty());
        for col in [2, 4, 5, 8, 9, 10] {
            assert!(records[1][col].is_empty());
        }
        assert_eq!(
            records.iter().map(|row| &row[11]).collect::<Vec<_>>(),
            ["哔哩哔哩", "本地视频", "YouTube", "本地视频"]
        );
        if let Some(expected) = baseline.replace(csv.clone()) {
            assert_eq!(expected, csv);
        }
    }
    let network = history
        .iter()
        .filter(|e| !e.source().is_local())
        .cloned()
        .collect::<Vec<_>>();
    let clean = encode(1, "history", project(&network, &[], "history").unwrap()).unwrap();
    assert_eq!(render_error_for_log(&clean, "network"), "network");
    let csv = render(&clean, "csv", 50);
    assert_eq!(
        csv::Reader::from_reader(csv.as_slice())
            .headers()
            .unwrap()
            .len(),
        11
    );
    for scope in [RecordScope::Public, RecordScope::Lan { allow_local: false }] {
        let rows = project_for(scope, &history, &[], "history").unwrap();
        let filtered = encode(1, "history", rows).unwrap();
        assert_eq!(clean, filtered);
        assert_eq!(csv, render(&filtered, "csv", 50));
    }
}

#[test]
fn csv_and_image_show_a_whole_file_name_once() {
    for (title, artist) in [("林 - 春", "林"), ("夏空", "")] {
        let mut entry = local::history(local::FILE);
        entry.title = title.into();
        entry.display_title = title.into();
        entry.artist = artist.into();
        let data = |entry: &HistoryEntry| {
            let rows = project(std::slice::from_ref(entry), &[], "history").unwrap();
            encode(1, "history", rows).unwrap()
        };
        let named = data(&entry);
        assert_eq!(named["rows"][0]["title"], title);
        let csv = render(&named, "csv", 50);
        let mut file = csv::Reader::from_reader(csv.as_slice());
        assert_eq!(&file.records().next().unwrap().unwrap()[1], title);
        entry.artist.clear();
        let plain = data(&entry);
        assert!(render(&named, "image", 50) == render(&plain, "image", 50));
    }
}

#[test]
fn images_use_the_authorized_preview_for_both_png_and_every_zip_page() {
    let data = encode(1, "history", project(&history(), &[], "history").unwrap()).unwrap();
    let png = render(&data, "image", 50);
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let mut zip = zip::ZipArchive::new(Cursor::new(render(&data, "image", 2))).unwrap();
    assert_eq!(zip.len(), 2);
    for i in 0..zip.len() {
        let mut page = zip.by_index(i).unwrap();
        assert!(!page.name().contains("PRIVATE"));
        let mut bytes = Vec::new();
        page.read_to_end(&mut bytes).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        for forbidden in [
            local::FILE,
            local::OTHER,
            "PRIVATE-BOOKMARK",
            "PRIVATE-ROOT",
        ] {
            assert!(
                !bytes
                    .windows(forbidden.len())
                    .any(|b| b == forbidden.as_bytes())
            );
        }
    }
}

#[test]
fn archived_plays_use_the_same_scope_for_counts_selection_and_download() {
    let local = local::play(local::FILE, "queue", 10.);
    let online = serde_json::from_value(
        json!({"key":"BV1z84y1p7oS:p1","item_id":"net","original_url":"",
        "resolved_url":"","display_title":"Online","title":"Online","part_title":"","page":1,
        "aid":1,"cid":2,"bvid":"BV1z84y1p7oS","played_at":20.}),
    )
    .unwrap();
    let all = vec![
        crate::SessionArchiveSeed {
            file_name: "played-old.json".into(),
            session_started_at: 1.,
            items: vec![local.clone()],
        },
        crate::SessionArchiveSeed {
            file_name: "played-mixed.json".into(),
            session_started_at: 9.,
            items: vec![local.clone(), online],
        },
    ];
    let mut app = crate::app_state::AppState::default();
    let seed = serde_json::from_value(json!({"session_started_at":30.,"updated_at":35.,
        "session_played_file":"played-new.json","session_archives":all,"session_played":[local]}))
    .unwrap();
    app.native_execute(crate::AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    })
    .unwrap();
    for scope in [
        RecordScope::Host,
        RecordScope::Lan { allow_local: true },
        RecordScope::Lan { allow_local: false },
        RecordScope::Public,
    ] {
        let list = session_list(all.clone(), scope);
        let visible = scope.includes_local();
        let n = 1 + usize::from(visible);
        assert_eq!(list.as_array().unwrap().len(), n);
        assert_eq!(list[0]["count"], n);
        assert_eq!(list[0]["id"], "played-mixed.json");
        let (rev, rows) = selected_rows(&mut app, "played-mixed.json", scope).unwrap();
        assert_eq!(rows.len(), n);
        let data = encode(rev, "played-mixed.json", rows).unwrap();
        let csv = String::from_utf8(render(&data, "csv", 50)).unwrap();
        assert_eq!(csv.contains(local::TITLE), visible);
        assert!(!csv.contains(local::FILE));
        assert_eq!(
            selected_rows(&mut app, "played-old.json", scope).is_ok(),
            visible
        );
        assert_eq!(
            selected_rows(&mut app, "played", scope).unwrap().1.len(),
            usize::from(visible)
        );
    }
}
