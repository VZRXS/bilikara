// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[test]
#[ignore = "creates 20,001 synthetic files and measures the complete scan separately"]
fn twenty_thousand_real_files() {
    let fixture = Fixture::new();
    for n in 0..20_000 {
        fs::write(
            fixture
                .source
                .join(format!("林{n:05} - カラオケ 春天{n:05} 🎵.mp4")),
            b"test",
        )
        .unwrap();
    }
    let mut library = fixture.library(&[&fixture.source]);
    let probe = Counter::default();
    let start = Instant::now();
    fixture
        .run(&mut library, &probe, scan::STABILITY, || Ok(()))
        .unwrap();
    let initial = start.elapsed();
    assert_eq!(probe.calls(), 20_000);
    drop(library);
    let start = Instant::now();
    let mut library = Library::load(&fixture.dir).unwrap();
    let load = start.elapsed();
    let start = Instant::now();
    let cold = query(&mut library, "からおけ");
    let first_search = start.elapsed();
    assert_eq!(cold["matched_count"], 20_000);
    let mut elapsed = Vec::new();
    for i in 0..100 {
        let q = ["", "🎵", "春天 018", "林01 からおけ", "不存在"][i % 5];
        let start = Instant::now();
        let result = page(&library.snapshot(), query::Audience::Host, q, 6, 6).unwrap();
        elapsed.push(start.elapsed());
        assert_eq!(
            result["items"].as_array().unwrap().len(),
            if i % 5 == 4 { 0 } else { 6 }
        );
    }
    elapsed.sort();
    let start = Instant::now();
    fixture
        .run(&mut library, &probe, scan::STABILITY, || Ok(()))
        .unwrap();
    let repeat = start.elapsed();
    assert_eq!(probe.calls(), 20_000);
    println!(
        "20k initial={initial:?} load={load:?} cold_query={first_search:?} p50={:?} p95={:?} rescan={repeat:?} additional_probes=0",
        elapsed[49], elapsed[94]
    );
    fs::write(fixture.source.join("extra.mp4"), b"sample").unwrap();
    assert_eq!(
        fixture.scan(&mut library, &probe),
        Err(Reason::TooManyFiles)
    );
    assert_eq!(query(&mut library, "")["matched_count"], 20_000);
    assert_eq!(library.list()["roots"][0]["reason"], "too_many_files");
    assert_eq!(probe.calls(), 20_000);
    fs::remove_file(fixture.source.join("林00000 - カラオケ 春天00000 🎵.mp4")).unwrap();
    fixture.scan(&mut library, &probe).unwrap();
    let mut loaded = Library::load(&fixture.dir).unwrap();
    assert_eq!(first(&mut loaded, "extra")["state"], "available");
    assert_eq!(query(&mut loaded, "")["matched_count"], 20_000);
    assert_eq!(probe.calls(), 20_001);
}

#[test]
fn utf8_envelopes_handle_full_length_components_and_consume_every_offset() {
    use query::{Audience, Page, Screen};
    let f = Fixture::new();
    let mut expected = std::collections::HashSet::new();
    for n in 0..125 {
        // NTFS limits components in UTF-16 units, Unix filesystems in bytes.
        let title = if cfg!(windows) {
            format!("{}{:03}", "歌".repeat(248), n)
        } else {
            format!("{}{:05}", "歌".repeat(82), n)
        };
        fs::write(f.source.join(format!("{title}.mp4")), b"song").unwrap();
        expected.insert(title);
    }
    let mut library = f.library(&[&f.source]);
    f.scan(&mut library, &Counter::default()).unwrap();
    let snapshot = library.snapshot();
    for audience in [Audience::Host, Audience::Lan] {
        let mut missing = expected.clone();
        let mut offset = 0;
        loop {
            let result = snapshot
                .page(
                    audience,
                    true,
                    &Screen::default(),
                    1,
                    Some(Page {
                        q: String::new(),
                        offset,
                        limit: 96,
                        scoped: false,
                    }),
                )
                .unwrap();
            let bytes = serde_json::to_vec(&json!({"ok":true,"data":result}))
                .unwrap()
                .len();
            assert!(bytes < 65536);
            let items = result["items"].as_array().unwrap();
            assert_eq!(result["matched_count"], 125);
            if cfg!(windows) && offset == 0 {
                assert!(items.len() < 96);
            }
            assert!(!items.is_empty());
            for row in items {
                assert!(missing.remove(row["title"].as_str().unwrap()));
            }
            offset += items.len() as u32;
            if result["has_more"] == false {
                assert!(result["next_offset"].is_null());
                break;
            }
            assert_eq!(result["next_offset"], offset);
        }
        assert!(missing.is_empty());
    }
}

#[test]
fn v1_matches_shared_titles_only_and_merges_only_global_results() {
    use query::{Audience::*, Page, Screen};
    let f = Fixture::new();
    let child = f.source.join("private");
    fs::create_dir(&child).unwrap();
    for dir in [&child, &f.source] {
        fs::write(dir.join("林 - Ｓong.mp4"), b"song").unwrap();
    }
    let mut library = f.library(&[&f.source]);
    f.scan(&mut library, &Counter::default()).unwrap();
    let snapshot = library.snapshot();
    let page = |audience, q: &str, scoped| {
        snapshot
            .page(
                audience,
                true,
                &Screen::default(),
                1,
                Some(Page {
                    q: q.into(),
                    offset: 0,
                    limit: 96,
                    scoped,
                }),
            )
            .unwrap()
    };
    let owner = page(Host, "private SONG", false);
    assert_eq!(owner["matched_count"], 1);
    let row = &owner["items"][0];
    assert_eq!(
        row,
        &json!({"title":"林 - Ｓong","file_id":row["file_id"],"song":"Ｓong","artist":"林","folder":"private","audio_tracks":2,"duration":42.0,"size":4,"supported":true,"device":{"id":"host","name":"bilikara","kind":"computer","own":true,"host":true}})
    );
    for secret in ["private", "mp4"] {
        assert_eq!(page(Lan, secret, true)["matched_count"], 0);
    }
    assert_eq!(page(Lan, "林 song", false)["matched_count"], 1);
    let lan = page(Lan, "song", true);
    assert_eq!(lan["matched_count"], 2);
    for row in lan["items"].as_array().unwrap() {
        assert_eq!(
            row,
            &json!({"title":"林 - Ｓong","file_id":row["file_id"],"size":4,"supported":true,"device":{"id":"host","name":"bilikara","kind":"computer","own":false,"host":true}})
        );
    }
}
