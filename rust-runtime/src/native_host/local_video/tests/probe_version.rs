// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::super::probe::ProbeVersion;
use super::*;
use std::cell::RefCell;

struct Versioned {
    version: ProbeVersion,
    verdict: ProbeResult,
    lengths: RefCell<Vec<u64>>,
}

impl Probe for Versioned {
    fn version(&self) -> ProbeVersion {
        self.version
    }
    fn probe(&self, _: &File, _: u64, length: u64, _: &AtomicBool) -> ProbeResult {
        self.lengths.borrow_mut().push(length);
        self.verdict
    }
}

#[test]
fn upgrades_preserve_ids_and_verdicts_until_new_files_have_been_checked() {
    let f = Fixture::new();
    fs::write(f.source.join("old.mp4"), b"old").unwrap();
    let mut lib = f.library(&[&f.source]);
    let mut backend = Versioned {
        version: ProbeVersion {
            capability: 1,
            rules: 1,
        },
        verdict: ProbeResult::Unavailable(Reason::UnsupportedCodec),
        lengths: RefCell::default(),
    };
    f.scan(&mut lib, &backend).unwrap();
    let old = first(&mut lib, "old");
    let old_id = old["file_id"].as_str().unwrap();
    assert_eq!(old["reason"], "unsupported_codec");
    f.scan(&mut lib, &backend).unwrap();
    assert_eq!(*backend.lengths.borrow(), [3]);
    fs::write(f.source.join("new.mp4"), b"new song").unwrap();
    backend.version.capability += 1;
    backend.verdict = ProbeResult::Available {
        audio_tracks: Some(2),
        duration_ms: Some(2000),
        video: None,
        picture: None,
    };
    let mut lib = Library::load(&f.dir).unwrap();
    // The old row is on the visible page. The new song must still go first.
    assert_eq!(first(&mut lib, "old"), old);
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let work = lib.next().unwrap();
    let mut listed = false;
    scan::run(
        &work,
        &backend,
        Duration::ZERO,
        || Ok(()),
        |batch| {
            lib.merge(&work, batch)?;
            if !listed {
                assert_eq!(first(&mut lib, "old"), old);
                assert_eq!(first(&mut lib, "new")["state"], "checking");
                listed = true;
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(listed);
    assert_eq!(*backend.lengths.borrow(), [3, 8, 3]);
    lib.save_scan(&f.dir, &work).unwrap();
    lib.finish(&work, Ok(())).unwrap();
    let updated = first(&mut lib, "old");
    assert_eq!(updated["file_id"], old_id);
    assert_eq!(updated["state"], "available");
    let mut lib = Library::load(&f.dir).unwrap();
    f.scan(&mut lib, &backend).unwrap();
    assert_eq!(backend.lengths.borrow().len(), 3);
    backend.version.rules += 1;
    backend.verdict = ProbeResult::Unavailable(Reason::UnsupportedFormat);
    f.scan(&mut lib, &backend).unwrap();
    let changed = first(&mut lib, "old");
    assert_eq!(changed["file_id"], old_id);
    assert_eq!(changed["reason"], "unsupported_format");
    assert_eq!(backend.lengths.borrow().len(), 5);
}

#[test]
fn newly_observed_grants_run_before_upgrades_in_an_earlier_directory_or_selection() {
    let f = Fixture::new();
    fs::write(f.source.join("old.mp4"), b"old").unwrap();
    let selected = f.base.join("single.mp4");
    fs::write(&selected, b"single").unwrap();
    let later = f.base.join("later");
    fs::create_dir(&later).unwrap();
    let mut lib = f.library(&[&f.source, &selected, &later]);
    let mut adapter = Versioned {
        version: ProbeVersion {
            capability: 1,
            rules: 1,
        },
        verdict: ProbeResult::Unavailable(Reason::UnsupportedCodec),
        lengths: RefCell::default(),
    };
    f.scan(&mut lib, &adapter).unwrap();
    adapter.lengths.borrow_mut().clear();
    adapter.version.rules += 1;
    fs::write(later.join("new.mp4"), b"new song").unwrap();
    f.run(&mut lib, &adapter, Duration::from_millis(1), || Ok(()))
        .unwrap();
    let lengths = adapter.lengths.borrow();
    assert_eq!(lengths.len(), 3);
    assert_eq!(lengths[0], 8);
    assert!(lengths.contains(&3) && lengths.contains(&6));
}

#[test]
fn a_versionless_saved_decision_is_readable_and_rechecked_only_once() {
    let f = Fixture::new();
    let single = f.source.join("old.mp4");
    fs::write(&single, b"stable").unwrap();
    let mut lib = f.library(&[&single]);
    let adapter = Counter::default();
    f.scan(&mut lib, &adapter).unwrap();
    let original = first(&mut lib, "old");
    let root = &lib.registry.roots[0];
    let mut entries = storage::load_index(&f.dir, root).unwrap();
    let entry = Arc::get_mut(entries.values_mut().next().unwrap()).unwrap();
    entry.probe_version = None;
    assert!(
        serde_json::to_value(&*entry)
            .unwrap()
            .get("probe_version")
            .is_none()
    );
    let mut tx = Transaction::new(&lib.registry);
    tx.index(&f.dir, &root.root_id, &entries).unwrap();
    tx.publish(&f.dir, &lib.registry).unwrap();
    for _ in 0..2 {
        let mut loaded = Library::load(&f.dir).unwrap();
        assert_eq!(first(&mut loaded, "old"), original);
        f.run(&mut loaded, &adapter, Duration::from_millis(1), || Ok(()))
            .unwrap();
        assert_eq!(first(&mut loaded, "old"), original);
        assert_eq!(adapter.calls(), 2);
    }
}

#[test]
fn a_card_names_who_cannot_show_the_picture_and_stays_available() {
    use bilikara_rust::local_video::Picture;
    use query::{Audience, Screen};
    let f = Fixture::new();
    fs::write(f.source.join("song.mp4"), b"song").unwrap();
    let mut lib = f.library(&[&f.source]);
    let mut backend = Versioned {
        version: ProbeVersion {
            capability: 1,
            rules: 1,
        },
        verdict: ProbeResult::Checking,
        lengths: RefCell::default(),
    };
    let local = |picture| ProbeResult::Available {
        audio_tracks: Some(2),
        duration_ms: Some(2000),
        video: Some(0),
        picture,
    };
    let mut hints = |verdict, screen: &Screen| {
        backend.version.rules += 1;
        backend.verdict = verdict;
        f.scan(&mut lib, &backend).unwrap();
        // The hint is no part of the kept answer: it follows the output.
        let view = Library::load(&f.dir).unwrap().snapshot();
        [Audience::Host, Audience::Lan].map(|audience| {
            let all = query::Page {
                q: String::new(),
                offset: 0,
                limit: 96,
                scoped: true,
            };
            let page = view.page(audience, true, screen, 1, Some(all));
            page.unwrap()["items"]
                .as_array()
                .unwrap()
                .first()
                .map(|row| {
                    let hint = row.get("hint").map(|v| v.as_str().unwrap().to_owned());
                    (row["supported"].clone(), hint)
                })
        })
    };
    let row = |hint: Option<&str>| Some((json!(true), hint.map(str::to_owned)));
    let able = Screen::default();
    let unable = Screen {
        casting: false,
        unplayable: vec![Picture::Hevc],
    };
    let casting = Screen {
        casting: true,
        unplayable: vec![],
    };
    let hevc = local(Some(Picture::Hevc));
    assert_eq!(hints(hevc, &able), [row(None), row(None)]);
    assert_eq!(
        hints(hevc, &unable),
        [row(Some("device")), row(Some("host"))]
    );
    assert_eq!(
        hints(hevc, &casting),
        [row(Some("cast")), row(Some("cast"))]
    );
    for screen in [&able, &unable, &casting] {
        assert_eq!(hints(local(None), screen), [row(None), row(None)]);
    }
    assert_eq!(
        hints(local(Some(Picture::Av1)), &unable),
        [row(None), row(None)]
    );
    // A reason why the file cannot be requested leaves no room for a hint.
    let refused = ProbeResult::Unavailable(Reason::UnsupportedCodec);
    assert_eq!(
        hints(refused, &unable),
        [Some((json!(false), None)), Some((json!(false), None))]
    );
}

#[test]
fn a_kept_verdict_without_a_picture_or_with_an_unknown_one_stays_readable() {
    use bilikara_rust::local_video::Picture;
    let read = |value| serde_json::from_value::<ProbeResult>(value).unwrap();
    let old = json!({"available":{"duration_ms":2000,"video":0}});
    assert_eq!(read(old.clone()).picture(), None);
    assert_eq!(serde_json::to_value(read(old.clone())).unwrap(), old);
    let known = json!({"available":{"duration_ms":2000,"video":0,"picture":"hevc_10"}});
    assert_eq!(read(known.clone()).picture(), Some(Picture::Hevc10));
    assert_eq!(serde_json::to_value(read(known.clone())).unwrap(), known);
    let later = json!({"available":{"duration_ms":2000,"video":0,"picture":"vvc"}});
    assert_eq!(read(later).picture(), None);
}
