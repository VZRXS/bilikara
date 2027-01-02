// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[test]
fn rejected_subdirectory_does_not_stop_siblings_or_retire_unseen_rows() {
    let f = Fixture::new();
    let sub = f.source.join("library");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("blocked.mp4"), b"locked").unwrap();
    let gone = f.source.join("unseen.mp4");
    fs::write(&gone, b"missing").unwrap();
    for name in [
        "System Volume Information",
        "$RECYCLE.BIN",
        "lost+found",
        "LOST+FOUND",
    ] {
        let path = f.source.join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("ignored.mp4"), b"ignored").unwrap();
    }
    let mut lib = f.library(&[&f.source]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    let old = first(&mut lib, "blocked")["file_id"].clone();
    assert_eq!(probe.calls(), 2);
    assert_eq!(query(&mut lib, "")["matched_count"], 2);
    fs::remove_file(gone).unwrap();
    fs::write(f.source.join("sibling.mp4"), b"ok").unwrap();
    let moved = f.base.join("moved");
    let mut count = 0;
    f.run(&mut lib, &probe, Duration::ZERO, || {
        count += 1;
        // Root, root listing, two child notifications, then before
        // descending into the only subdirectory. Unix verifies mounts first.
        if count == 5 + usize::from(cfg!(unix)) {
            fs::rename(&sub, &moved).unwrap();
        }
        Ok(())
    })
    .unwrap();
    assert!(moved.is_dir());
    assert_eq!(lib.list()["roots"][0]["state"], "idle");
    assert!(lib.list()["roots"][0]["reason"].is_null());
    assert_eq!(first(&mut lib, "blocked")["reason"], "read_failed");
    assert_eq!(first(&mut lib, "unseen")["state"], "available");
    assert_eq!(first(&mut lib, "sibling")["state"], "available");
    fs::rename(moved, sub).unwrap();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(first(&mut lib, "blocked")["file_id"], old);
    assert_eq!(first(&mut lib, "unseen")["reason"], "local_missing");
}

#[test]
fn missing_root_during_the_probe_pass_is_offline_and_keeps_the_index() {
    let f = Fixture::new();
    let older = f.source.join("old.mp4");
    fs::write(&older, b"old").unwrap();
    let mut lib = f.library(&[&f.source]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    let id_before = first(&mut lib, "old")["file_id"].clone();
    let saved = f.base.join("old.mp4");
    fs::rename(&older, &saved).unwrap();
    fs::write(f.source.join("new.mp4"), b"new").unwrap();
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let task = lib.next().unwrap();
    let offline = f.base.join("offline");
    let mut unplugged = false;
    let outcome = scan::run(
        &task,
        &probe,
        Duration::ZERO,
        || Ok(()),
        |batch| {
            lib.merge(&task, batch)?;
            if !unplugged {
                fs::rename(&f.source, &offline).unwrap();
                unplugged = true;
            }
            Ok(())
        },
    );
    assert!(unplugged);
    assert_eq!(outcome, Err(Reason::Offline));
    lib.finish(&task, outcome).unwrap();
    assert_eq!(lib.list()["roots"][0]["state"], "offline");
    assert_eq!(first(&mut lib, "old")["reason"], "offline");
    fs::rename(offline, &f.source).unwrap();
    fs::rename(saved, older).unwrap();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(first(&mut lib, "old")["file_id"], id_before);
    assert_eq!(first(&mut lib, "new")["state"], "available");
}

#[test]
fn failed_first_open_is_partial_even_after_a_successful_listing() {
    let f = Fixture::new();
    let old = f.source.join("old.mp4");
    let racing = f.source.join("racing.mp4");
    fs::write(&old, b"one").unwrap();
    let mut lib = f.library(&[&f.source]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    fs::remove_file(old).unwrap();
    fs::write(&racing, b"two").unwrap();
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let task = lib.next().unwrap();
    let mut removed = false;
    scan::run(
        &task,
        &probe,
        Duration::ZERO,
        || Ok(()),
        |batch| {
            lib.merge(&task, batch)?;
            if !removed {
                fs::remove_file(&racing).unwrap();
                removed = true;
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(removed);
    assert_eq!(first(&mut lib, "old")["state"], "available");
    assert_eq!(first(&mut lib, "racing")["reason"], "read_failed");
}

#[cfg(windows)]
#[test]
fn a_sharing_violation_marks_only_its_own_row_and_retries() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let path = f.source.join("held.mp4");
    fs::write(&path, b"original").unwrap();
    let mut lib = f.library(&[&f.source]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    let old = first(&mut lib, "held")["file_id"].clone();
    let handle = File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    fs::write(f.source.join("other.mp4"), b"new").unwrap();
    f.scan(&mut lib, &probe).unwrap();
    assert_eq!(first(&mut lib, "held")["reason"], "writing");
    assert_eq!(first(&mut lib, "other")["state"], "available");
    assert!(lib.list()["roots"][0]["reason"].is_null());
    drop(handle);
    let work = lib
        .next_at(Instant::now() + Duration::from_secs(4))
        .unwrap();
    scan::run(
        &work,
        &probe,
        Duration::ZERO,
        || Ok(()),
        |batch| lib.merge(&work, batch),
    )
    .unwrap();
    lib.finish(&work, Ok(())).unwrap();
    assert_eq!(first(&mut lib, "held")["state"], "available");
    assert_eq!(first(&mut lib, "held")["file_id"], old);
    assert!(
        lib.next_at(Instant::now() + Duration::from_secs(500))
            .is_none()
    );
}

#[test]
fn writing_retry_backoff_is_bounded_cancellable_and_does_not_block_other_jobs() {
    let f = Fixture::new();
    let path = f.source.join("writing.mp4");
    let other = f.base.join("ready.mp4");
    fs::write(&path, b"").unwrap();
    fs::write(&other, b"ready").unwrap();
    let mut lib = f.library(&[&f.source, &other]);
    let probe = Counter::default();
    f.scan(&mut lib, &probe).unwrap();
    let ids = lib.ids();
    lib.schedule(&ids[1..], &id().unwrap()).unwrap();
    let immediate = lib.next().unwrap();
    assert_eq!(immediate.root_id, ids[1]);
    lib.finish(&immediate, Ok(())).unwrap();
    for wait in [3, 10, 30, 90] {
        let now = Instant::now();
        assert!(lib.next_at(now + Duration::from_secs(wait - 1)).is_none());
        let work = lib.next_at(now + Duration::from_secs(wait + 1)).unwrap();
        assert_eq!(work.root_id, ids[0]);
        scan::run(
            &work,
            &probe,
            Duration::ZERO,
            || Ok(()),
            |batch| lib.merge(&work, batch),
        )
        .unwrap();
        lib.finish(&work, Ok(())).unwrap();
    }
    assert!(
        lib.next_at(Instant::now() + Duration::from_secs(600))
            .is_none()
    );
    assert_eq!(probe.calls(), 1);
    let job = id().unwrap();
    lib.schedule(&ids[..1], &job).unwrap();
    let work = lib.next().unwrap();
    lib.finish(&work, Err(Reason::Writing)).unwrap();
    lib.disable(&ids[0], Reason::Offline);
    assert!(
        lib.next_at(Instant::now() + Duration::from_secs(600))
            .is_none()
    );
    f.scan(&mut lib, &probe).unwrap();
    fs::write(&path, b"complete").unwrap();
    let work = lib
        .next_at(Instant::now() + Duration::from_secs(4))
        .unwrap();
    scan::run(
        &work,
        &probe,
        Duration::ZERO,
        || Ok(()),
        |batch| lib.merge(&work, batch),
    )
    .unwrap();
    lib.finish(&work, Ok(())).unwrap();
    assert_eq!(first(&mut lib, "writing")["state"], "available");
    assert_eq!(probe.calls(), 2);
}

#[test]
fn two_hundred_selected_files_commit_one_complete_scan_generation() {
    let f = Fixture::new();
    let paths: Vec<_> = (0..200)
        .map(|i| {
            let path = f.source.join(format!("song-{i}.mp4"));
            fs::write(&path, b"ok").unwrap();
            path
        })
        .collect();
    let mut lib = f.library(&paths.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    let probe = Counter::default();
    lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
    let mut published = 0;
    while let Some(work) = lib.next() {
        scan::run(
            &work,
            &probe,
            Duration::from_millis(1),
            || Ok(()),
            |batch| lib.merge(&work, batch),
        )
        .unwrap();
        let changed = lib.save_scan(&f.dir, &work).unwrap();
        if changed != 0 {
            published += 1;
            assert_eq!(changed, 200);
        }
        lib.finish(&work, Ok(())).unwrap();
    }
    assert_eq!(probe.calls(), 200);
    assert_eq!(published, 1);
    let mut loaded = Library::load(&f.dir).unwrap();
    assert_eq!(query(&mut loaded, "")["matched_count"], 200);
    f.scan(&mut loaded, &probe).unwrap();
    assert_eq!(probe.calls(), 200);
}
