// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[test]
fn a_restarted_borrower_treats_a_disappearance_as_an_ordinary_missing_song() {
    let f = Fixture::new();
    let peer = f.base.join("peer");
    fs::create_dir(&peer).unwrap();
    fs::write(peer.join("peer.mp4"), b"peer").unwrap();
    let song = f.source.join("song.mp4");
    let extra = f.source.join("extra.mp4");
    fs::write(&song, b"original").unwrap();
    let probe = Counter::default();
    let (lib, old_id) = with_test_mount(&[&f.source, &song], FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&f.source, &peer]);
        f.scan(&mut lib, &probe).unwrap();
        let old_id = song_id(&mut lib);
        (lib, old_id)
    });
    fs::write(&extra, b"new").unwrap();
    with_test_mount(&[&f.source, &song, &extra], FAT, 321, 19, 10, || {
        let ids = lib.ids();
        let (mut selected, _) = reselect(&f, lib, &f.source).unwrap();
        let work = selected.next().unwrap();
        assert!(work.reselected);
        assert_eq!(work.others.len(), 1);
        // Remove the peer after the first pass has listed the new song.
        // This invalidates the borrowed grant set and requeues the same job.
        let outcome = scan::run(
            &work,
            &probe,
            Duration::ZERO,
            || {
                if work.cancel.load(Ordering::Acquire) {
                    return Err(Reason::SourceChanged);
                }
                Ok(())
            },
            |batch| {
                batch.prepare(&work.grant);
                selected.merge(&work, batch)?;
                selected.remove(&f.dir, &ids[1])
            },
        );
        assert!(work.cancel.load(Ordering::Acquire));
        assert_eq!(outcome, Err(Reason::SourceChanged));
        assert_eq!(selected.finish(&work, outcome), Err(Reason::SourceChanged));
        fs::remove_file(&song).unwrap();
        f.drain(&mut selected, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        let mut saved = Library::load(&f.dir).unwrap();
        assert_eq!(saved.ids(), ids[..1]);
        let missing = first(&mut saved, "song");
        assert_eq!(missing["file_id"], old_id);
        assert_eq!(missing["reason"], "local_missing");
        assert_eq!(first(&mut saved, "extra")["state"], "available");
    });
}

#[test]
fn failure_midway_through_the_picked_scan_does_not_commit_or_retry_forget() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"old").unwrap();
    let probe = Counter::default();
    let (key, old_id) = with_test_mount(&[&f.source, &song], FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &probe).unwrap();
        (lib.ids().remove(0), song_id(&mut lib))
    });
    fs::remove_file(&song).unwrap();
    let a = f.source.join("a.mp4");
    let b = f.source.join("b.mp4");
    fs::write(&a, b"first").unwrap();
    fs::write(&b, b"second").unwrap();
    with_test_mount(&[&f.source, &a, &b], FAT, 321, 22, 100, || {
        let lib = Library::load(&f.dir).unwrap();
        let (mut chosen, id) = reselect(&f, lib, &f.source).unwrap();
        assert_eq!(id, key);
        // Enumeration has already staged the removal. Interrupt between
        // probes, before negatives can become visible or durable.
        let result = f.drain(&mut chosen, &probe, Duration::ZERO, || {
            if probe.calls() > 1 {
                return Err(Reason::Offline);
            }
            Ok(())
        });
        assert_eq!(result, Err(Reason::Offline));
        assert_eq!(probe.calls(), 2);
        assert_eq!(first(&mut chosen, "song")["file_id"], old_id);
        let mut saved = Library::load(&f.dir).unwrap();
        let row = first(&mut saved, "song");
        assert_eq!(row["file_id"], old_id);
        assert!(row["reason"].is_null());
        f.scan(&mut saved, &probe).unwrap();
        assert_eq!(first(&mut saved, "song")["reason"], "local_missing");
    });
}

#[test]
fn a_second_remount_between_the_picker_and_the_first_walk_requires_new_evidence() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"old").unwrap();
    let probe = Counter::default();
    let (mut chosen, file_id) = with_test_mount(&[&f.source, &song], FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &probe).unwrap();
        let file_id = song_id(&mut lib);
        let (chosen, _) = reselect(&f, lib, &f.source).unwrap();
        (chosen, file_id)
    });
    with_test_mount(&[&f.source, &song], FAT, 321, 22, 100, || {
        assert_eq!(
            f.drain(&mut chosen, &probe, Duration::ZERO, || Ok(())),
            Err(Reason::SourceChanged)
        );
        assert_eq!(first(&mut chosen, "song")["file_id"], file_id);
        assert!(storage::load(&f.dir).unwrap() == chosen.registry);
        f.scan(&mut chosen, &probe).unwrap();
        assert_eq!(first(&mut chosen, "song")["file_id"], file_id);
        assert_eq!(probe.calls(), 1);
    });
}
