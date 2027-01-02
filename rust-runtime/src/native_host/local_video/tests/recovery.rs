// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

fn archived(dir: &Path, expected: &[u8]) -> bool {
    fs::read_dir(dir).unwrap().flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .starts_with(storage::ARCHIVE)
            && fs::read(entry.path()).unwrap() == expected
    })
}

#[test]
fn every_confirmed_grant_survives_one_bad_table_before_the_first_scan() {
    use super::super::protection::{Operation, check_path};
    for broken in [storage::TABLE, storage::PREVIOUS] {
        let f = Fixture::new();
        let other = f.base.join("second");
        fs::create_dir(&other).unwrap();
        let song = f.base.join("song.mp4");
        fs::write(&song, b"keep").unwrap();
        let mut first = f.library(&[&f.source]);
        first.set_allow_lan(&f.dir, false).unwrap();
        let added = f.library(&[&other, &song]);
        assert!(added.registry.roots.iter().all(|r| r.index_id.is_none()));
        fs::write(f.dir.join(broken), b"broken").unwrap();
        let mut read = Library::load(&f.dir).unwrap();
        assert_eq!(read.ids(), added.ids());
        assert_eq!(read.registry.roots.len(), 3);
        assert!(!read.registry.allow_lan);
        for source in [&f.source, &other, &song] {
            assert_eq!(
                check_path(&f.dir, source, Operation::Replace),
                Err(Reason::Overlap)
            );
        }
        read.remove(&f.dir, &added.ids()[1]).unwrap();
        let other_copy = if broken == storage::TABLE {
            storage::PREVIOUS
        } else {
            storage::TABLE
        };
        fs::write(f.dir.join(other_copy), b"broken-again").unwrap();
        let fallback = Library::load(&f.dir).unwrap();
        assert_eq!(fallback.ids(), read.ids());
        assert!(!fallback.registry.allow_lan);
        check_path(&f.dir, &other, Operation::Replace).unwrap();
        assert_eq!(fs::read(song).unwrap(), b"keep");
    }
}

#[test]
fn an_old_fallback_is_resealed_without_waiting_for_an_offline_source() {
    let f = Fixture::new();
    f.library(&[&f.source]);
    let previous = f.dir.join(storage::PREVIOUS);
    let old = fs::read(&previous).unwrap();
    let extra = f.base.join("offline");
    fs::create_dir(&extra).unwrap();
    let registered = f.library(&[&extra]);
    fs::rename(&extra, f.base.join("detached")).unwrap();
    fs::write(&previous, old).unwrap();
    let loaded = Library::load(&f.dir).unwrap();
    assert!(loaded.repair);
    storage::repair(&f.dir, &loaded.registry).unwrap();
    fs::write(f.dir.join(storage::TABLE), b"bad").unwrap();
    assert_eq!(Library::load(&f.dir).unwrap().ids(), registered.ids());
}

#[test]
fn the_first_selection_requires_a_writable_second_copy() {
    let f = Fixture::new();
    let block = f.dir.join(storage::PREVIOUS);
    fs::create_dir(&block).unwrap();
    let current = storage::Registry::default();
    let mut tx = Transaction::new(&current);
    tx.next.roots.push(Root {
        root_id: id().unwrap(),
        private: false,
        updated_at: None,
        grant: Arc::new(Grant::trial(Kind::Tree, NativePath(f.source.clone())).unwrap()),
        index_id: None,
    });
    assert!(tx.publish(&f.dir, &current).is_err());
    assert!(!f.dir.join(storage::TABLE).exists());
    assert!(block.is_dir());
    fs::remove_dir(block).unwrap();
    assert!(storage::load(&f.dir).unwrap() == current);
}

#[cfg(windows)]
#[test]
fn a_denied_primary_rename_rolls_back_the_prepared_grants() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    let f = Fixture::new();
    let first = f.library(&[&f.source]);
    let extra = f.base.join("new.mp4");
    fs::write(&extra, b"original").unwrap();
    let mut tx = Transaction::new(&first.registry);
    tx.next.roots.push(Root {
        root_id: id().unwrap(),
        private: false,
        updated_at: None,
        grant: Arc::new(Grant::trial(Kind::Files, NativePath(extra.clone())).unwrap()),
        index_id: None,
    });
    // The old primary can be read, so this fails only after the new
    // secondary has been installed. No administrator privileges required.
    let main = f.dir.join(storage::TABLE);
    let lock = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&main)
        .unwrap();
    assert!(tx.publish(&f.dir, &first.registry).is_err());
    drop(lock);
    assert!(!f.dir.join(storage::BEFORE_GRANT).exists());
    assert!(storage::load(&f.dir).unwrap() == first.registry);
    fs::write(main, b"broken").unwrap();
    assert!(storage::load(&f.dir).unwrap() == first.registry);
    assert_eq!(fs::read(extra).unwrap(), b"original");
}

#[test]
fn an_interrupted_selection_never_exposes_a_partial_authorization() {
    let f = Fixture::new();
    let song = f.base.join("song.mp4");
    fs::write(&song, b"keep").unwrap();
    let first = f.library(&[&f.source]);
    let before = fs::read(f.dir.join(storage::TABLE)).unwrap();
    let both = f.library(&[&song]);
    assert!(!f.dir.join(storage::BEFORE_GRANT).exists());
    let after = fs::read(f.dir.join(storage::TABLE)).unwrap();
    assert_ne!(first.ids(), both.ids());
    // Simulate loss of the process after installing just the secondary,
    // then after installing both files but before the commit point.
    for main in [&before, &after] {
        fs::write(f.dir.join(storage::BEFORE_GRANT), &before).unwrap();
        fs::write(f.dir.join(storage::TABLE), main).unwrap();
        fs::write(f.dir.join(storage::PREVIOUS), &after).unwrap();
        let (visible, restore) = storage::recover(&f.dir).unwrap();
        assert!(restore && visible == first.registry);
        storage::repair(&f.dir, &visible).unwrap();
        assert!(!f.dir.join(storage::BEFORE_GRANT).exists());
        fs::write(f.dir.join(storage::TABLE), b"bad").unwrap();
        assert!(storage::load(&f.dir).unwrap() == first.registry);
    }
    assert_eq!(fs::read(song).unwrap(), b"keep");
}

#[test]
fn matching_tables_alone_cannot_prove_an_interrupted_grant_was_confirmed() {
    let f = Fixture::new();
    let first = f.library(&[&f.source]);
    let before = fs::read(f.dir.join(storage::TABLE)).unwrap();
    let song = f.base.join("unconfirmed.mp4");
    fs::write(&song, b"original").unwrap();
    f.library(&[&song]);
    // Both renames can finish before the commit point. Even identical,
    // valid copies can contain the unconfirmed grant at this point.
    assert_eq!(
        fs::read(f.dir.join(storage::TABLE)).unwrap(),
        fs::read(f.dir.join(storage::PREVIOUS)).unwrap()
    );
    let rollback = f.dir.join(storage::BEFORE_GRANT);
    fs::write(&rollback, before).unwrap();
    assert!(storage::load(&f.dir).unwrap() == first.registry);
    fs::write(&rollback, b"").unwrap();
    assert!(storage::load(&f.dir).is_err());
}

#[test]
fn unreadable_or_future_tables_are_not_quarantined_or_replaced() {
    let f = Fixture::new();
    let mut lib = f.library(&[&f.source]);
    let table = f.dir.join(storage::TABLE);
    let previous = f.dir.join(storage::PREVIOUS);
    let original = fs::read(&table).unwrap();
    let newer = br#"{"schema_version":2,"new_data":{}}"#;
    fs::write(&table, newer).unwrap();
    assert_eq!(Library::open(&f.dir).ids(), lib.ids());
    assert_eq!(
        storage::repair(&f.dir, &lib.registry),
        Err(Reason::ReadFailed)
    );
    assert_eq!(lib.set_allow_lan(&f.dir, false), Err(Reason::ReadFailed));
    assert_eq!(fs::read(&table).unwrap(), newer);
    fs::write(&previous, newer).unwrap();
    assert!(Library::open(&f.dir).damaged);
    assert_eq!(storage::reset(&f.dir), Err(Reason::ReadFailed));
    assert!(!f.dir.join(storage::DAMAGED).exists());
    assert_eq!(fs::read(&previous).unwrap(), newer);
    fs::write(&table, &original).unwrap();
    assert_eq!(lib.set_allow_lan(&f.dir, false), Err(Reason::ReadFailed));
    assert_eq!(fs::read(&previous).unwrap(), newer);
    fs::write(&previous, &original).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let lock = |p| {
            fs::File::options()
                .read(true)
                .share_mode(0)
                .open(p)
                .unwrap()
        };
        let locked = lock(&table);
        assert_eq!(Library::open(&f.dir).ids(), lib.ids());
        assert_eq!(
            storage::repair(&f.dir, &lib.registry),
            Err(Reason::ReadFailed)
        );
        let other = lock(&previous);
        assert!(Library::open(&f.dir).damaged);
        assert_eq!(storage::reset(&f.dir), Err(Reason::ReadFailed));
        assert!(!f.dir.join(storage::DAMAGED).exists());
        drop((locked, other));
    }
    assert_eq!(Library::open(&f.dir).ids(), lib.ids());
    assert_eq!(fs::read(&table).unwrap(), original);
    lib.set_allow_lan(&f.dir, false).unwrap();
}

#[test]
fn fallback_never_revives_removed_grants_or_lan_and_can_be_repaired() {
    let f = Fixture::new();
    let track = f.source.join("中.mp4");
    fs::write(&track, b"original").unwrap();
    let mut lib = f.library(&[&f.source, &track]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    lib.set_allow_lan(&f.dir, false).unwrap();
    let removed = lib.ids()[0].clone();
    lib.remove(&f.dir, &removed).unwrap();
    fs::write(f.dir.join(storage::TABLE), b"bad-primary").unwrap();
    let (fallback, stale) = storage::recover(&f.dir).unwrap();
    assert!(stale && !fallback.allow_lan);
    assert_eq!(fallback.roots.len(), 1);
    assert_ne!(fallback.roots[0].root_id, removed);
    storage::repair(&f.dir, &fallback).unwrap();
    assert!(archived(&f.dir, b"bad-primary"));
    assert!(!storage::recover(&f.dir).unwrap().1);
    assert!(storage::load(&f.dir).unwrap() == fallback);
    assert_eq!(fs::read(track).unwrap(), b"original");
}

#[test]
fn a_broken_index_recovers_the_last_known_id_and_does_not_touch_another_source() {
    let f = Fixture::new();
    fs::write(f.source.join("track.mp4"), b"original").unwrap();
    let other = f.base.join("other.mp4");
    fs::write(&other, b"second").unwrap();
    let mut lib = f.library(&[&f.source, &other]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    let track = first(&mut lib, "track")["file_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let untouched = first(&mut lib, "other")["file_id"].clone();
    resave(&f, &mut lib);
    let root = &lib.registry.roots[0];
    let bad = storage::index_path(&f.dir, root.index_id.as_ref().unwrap());
    fs::write(&bad, b"bad-index").unwrap();
    let mut recovered = Library::load(&f.dir).unwrap();
    assert!(!bad.exists() && archived(&f.dir, b"bad-index"));
    assert_eq!(recovered.ids(), lib.ids());
    f.scan(&mut recovered, &PendingProbe).unwrap();
    let mut reopened = Library::load(&f.dir).unwrap();
    assert_eq!(first(&mut reopened, "track")["file_id"], track);
    assert_eq!(first(&mut reopened, "other")["file_id"], untouched);
    fs::write(f.dir.join(storage::TABLE), b"bad-after-rebuild").unwrap();
    let mut previous = Library::load(&f.dir).unwrap();
    assert_eq!(first(&mut previous, "track")["file_id"], track);
    assert_eq!(fs::read(other).unwrap(), b"second");
}

#[test]
fn missing_index_without_a_previous_generation_rescans_under_the_same_grant() {
    let f = Fixture::new();
    fs::write(f.source.join("track.mp4"), b"original").unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    let root = &lib.registry.roots[0];
    let path = storage::index_path(&f.dir, root.index_id.as_ref().unwrap());
    fs::remove_file(path).unwrap();
    let mut recovered = Library::load(&f.dir).unwrap();
    assert_eq!(recovered.ids(), lib.ids());
    f.scan(&mut recovered, &PendingProbe).unwrap();
    assert_eq!(
        query(&mut Library::load(&f.dir).unwrap(), "")["matched_count"],
        1
    );
}

#[test]
fn one_broken_index_checks_unknown_videos_even_with_a_readable_previous_index() {
    use super::super::protection::{Operation, check_path, startup};
    let f = Fixture::new();
    let song = f.source.join("source.mp4");
    fs::write(&song, b"registered").unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    resave(&f, &mut lib);
    let root = &lib.registry.roots[0];
    let broken = storage::index_path(&f.dir, root.index_id.as_ref().unwrap());
    fs::write(&broken, b"bad-index").unwrap();
    assert!(storage::OlderIndexes::default().get(&f.dir, root).is_some());
    let target = f.dir.join("cache/stale-job");
    fs::create_dir_all(&target).unwrap();
    let unknown = target.join("unknown.MP4");
    for op in [Operation::Replace, Operation::Import] {
        check_path(&f.dir, &target, op).unwrap();
        fs::write(&unknown, b"unknown").unwrap();
        for candidate in [&target, &unknown] {
            assert_eq!(
                check_path(&f.dir, candidate, op),
                Err(Reason::PossibleOriginal)
            );
        }
        check_path(&f.dir, &unknown, Operation::Save).unwrap();
        assert_eq!(fs::read(&unknown).unwrap(), b"unknown");
        fs::rename(&unknown, f.base.join(id().unwrap())).unwrap();
    }
    fs::write(&unknown, b"unknown").unwrap();
    let (lib, cleanup) = startup(&f.dir, None);
    assert!(lib.incomplete && !lib.damaged);
    assert!(!cleanup.permits(&target));
    assert_eq!(fs::read(unknown).unwrap(), b"unknown");
    assert_eq!(fs::read(song).unwrap(), b"registered");
}

#[test]
fn damage_is_archived_before_starting_empty_with_sharing_off() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"media").unwrap();
    let mut lib = f.library(&[&f.source]);
    f.scan(&mut lib, &PendingProbe).unwrap();
    let index = storage::index_path(&f.dir, lib.registry.roots[0].index_id.as_ref().unwrap());
    let bytes = fs::read(&index).unwrap();
    assert_eq!(storage::reset(&f.dir), Err(Reason::InvalidRequest));
    for name in [storage::TABLE, storage::PREVIOUS] {
        fs::write(f.dir.join(name), name).unwrap();
    }
    for _ in 0..2 {
        storage::quarantine(&f.dir).unwrap();
        for name in [storage::TABLE, storage::PREVIOUS] {
            assert!(!f.dir.join(name).exists());
            assert!(archived(&f.dir, name.as_bytes()));
        }
        assert!(matches!(storage::load(&f.dir), Err(Reason::Damaged)));
    }
    let recovered = Library::open(&f.dir);
    assert!(recovered.registry.archived && !recovered.damaged);
    assert!(!recovered.lan_enabled());
    assert_eq!(recovered.folders(0).unwrap()["notice"], "archived");
    assert!(!index.exists() && archived(&f.dir, &bytes));
    let reopened = Library::open(&f.dir);
    assert!(!reopened.lan_enabled() && reopened.ids().is_empty() && !reopened.damaged);
    assert_eq!(fs::read(song).unwrap(), b"media");
    let mut added = f.library(&[&f.source]);
    added.remove(&f.dir, &added.ids()[0]).unwrap();
    let empty = Library::open(&f.dir);
    assert!(
        empty.registry.archived,
        "conservative checks must remain enabled"
    );
    assert!(empty.folders(0).unwrap().get("notice").is_none());
}

#[test]
fn corrupt_registries_allow_clean_maintenance_but_block_an_unknown_video() {
    use super::super::protection::{Operation, check_path, update};
    let f = Fixture::new();
    let install = f.base.join("installed");
    let workspace = f.base.join("update-test");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&workspace).unwrap();
    fs::write(install.join("host.exe"), b"host").unwrap();
    let id = |c| format!("{c}-{}-{}", "0".repeat(32), "a".repeat(16));
    let saved = f.dir.join("cache/artifacts").join(id('i')).join(id('a'));
    fs::create_dir_all(&saved).unwrap();
    fs::write(saved.join("video-p3.mp4"), b"cached").unwrap();
    let moved = install.join("unknown.MOV");
    fs::write(&moved, b"keep").unwrap();
    // No registry means no new refusal, no damage marker, no path validation.
    update(&f.dir, &install, Some(&workspace)).unwrap();
    check_path(&f.dir, Path::new("not-absolute"), Operation::Replace).unwrap();
    assert!(!f.dir.join(storage::DAMAGED).exists());
    for name in [storage::TABLE, storage::PREVIOUS] {
        fs::write(f.dir.join(name), b"bad").unwrap();
    }
    assert_eq!(
        update(&f.dir, &install, Some(&workspace)),
        Err(Reason::PossibleOriginal)
    );
    check_path(&f.dir, &install, Operation::ReadSource).unwrap();
    assert_eq!(fs::read(&moved).unwrap(), b"keep");
    fs::rename(moved, f.base.join("kept.MOV")).unwrap();
    update(&f.dir, &install, Some(&workspace)).unwrap();
    // External data is not replaced. Only its reports and update jobs
    // participate. A portable installation moves the same data as a tree.
    let unrelated = saved.join("unexpected.mp4");
    fs::write(&unrelated, b"original").unwrap();
    update(&f.dir, &install, Some(&workspace)).unwrap();
    let report = crate::update_installer::native::reports(&f.dir).join("original.mp4");
    fs::create_dir_all(report.parent().unwrap()).unwrap();
    fs::rename(&unrelated, &report).unwrap();
    assert_eq!(
        update(&f.dir, &install, Some(&workspace)),
        Err(Reason::PossibleOriginal)
    );
    fs::rename(&report, &unrelated).unwrap();
    let portable = install.join("runtime/data");
    fs::create_dir_all(portable.parent().unwrap()).unwrap();
    fs::rename(&f.dir, &portable).unwrap();
    let unexpected = portable.join(unrelated.strip_prefix(&f.dir).unwrap());
    assert_eq!(
        update(&portable, &install, Some(&workspace)),
        Err(Reason::PossibleOriginal)
    );
    assert_eq!(fs::read(&unexpected).unwrap(), b"original");
    fs::rename(unexpected, f.base.join("external.mp4")).unwrap();
    // The recognized video-p3.mp4 remains in the portable cache.
    update(&portable, &install, Some(&workspace)).unwrap();
    for path in [
        workspace.join("original.ts"),
        install.join("cast-samples/sample-b.ts"),
        install
            .with_file_name("installed.previous-update-test")
            .join("original.mp4"),
        install
            .with_file_name("installed.incoming-update-test")
            .join("original.mp4"),
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"original").unwrap();
        assert_eq!(
            update(&portable, &install, Some(&workspace)),
            Err(Reason::PossibleOriginal)
        );
        assert_eq!(fs::read(&path).unwrap(), b"original");
        fs::rename(&path, f.base.join(super::id().unwrap())).unwrap();
    }
    update(&portable, &install, Some(&workspace)).unwrap();
}

#[test]
fn conflicts_disable_only_the_matching_source_and_keep_other_jobs_collectible() {
    let f = Fixture::new();
    let other = f.base.join("other.mp4");
    fs::write(&other, b"other").unwrap();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"song").unwrap();
    let mut original = f.library(&[&f.source, &other]);
    f.scan(&mut original, &PendingProbe).unwrap();
    let key = original.ids().remove(0);
    let occupied = f.dir.join("cache/.cast").join("c".repeat(32));
    let retired = occupied.with_file_name("a".repeat(32));
    let logs = f.dir.join("logs/native");
    for dir in [&occupied, &retired, &logs] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::hard_link(&song, occupied.join("renamed.part")).unwrap();
    fs::hard_link(&song, logs.join("occupied.log")).unwrap();
    fs::write(logs.join("other.log"), b"log").unwrap();
    let (mut library, cleanup) = super::super::protection::startup(&f.dir, None);
    assert_eq!(library.list()["roots"][0]["reason"], "overlap");
    assert_eq!(library.ids().len(), 1);
    assert_eq!(
        library.schedule(std::slice::from_ref(&key), "job"),
        Err(Reason::Overlap)
    );
    assert!(cleanup.permits(&retired));
    assert!(!cleanup.permits(&occupied));
    crate::native_host::cache::clear_song_logs(&f.dir, &cleanup).unwrap();
    assert!(!logs.join("other.log").exists());
    assert_eq!(fs::read(logs.join("occupied.log")).unwrap(), b"song");
    let _lease = crate::experimental_libav::cast_mux::CastSession::new_checked(
        &f.dir.join("cache"),
        16,
        false,
        |path| cleanup.permits(path),
    )
    .unwrap();
    assert!(!retired.exists());
    assert_eq!(fs::read(occupied.join("renamed.part")).unwrap(), b"song");
    assert!(!occupied.join(".lease").exists());
    library.remove(&f.dir, &key).unwrap();
    assert_eq!(fs::read(song).unwrap(), b"song");
}

#[test]
fn an_archive_failure_keeps_the_original_and_disables_only_local_videos() {
    let f = Fixture::new();
    fs::write(f.dir.join(storage::TABLE), b"bad").unwrap();
    fs::create_dir(f.dir.join(storage::DAMAGED)).unwrap();
    let lib = Library::open(&f.dir);
    assert!(lib.damaged && !lib.lan_enabled());
    assert_eq!(lib.folders(0).unwrap()["notice"], "disabled");
    assert!(archived(&f.dir, b"bad") || fs::read(f.dir.join(storage::TABLE)).unwrap() == b"bad");
}

#[test]
fn scans_do_not_invalidate_folder_edits_and_publish_at_most_every_five_seconds() {
    let f = Fixture::new();
    let mut lib = f.library(&[&f.source]);
    let start = Instant::now();
    assert!(lib.scan_changed(start, false));
    assert!(!lib.scan_changed(start + Duration::from_secs(4), false));
    assert!(lib.scan_changed(start + Duration::from_secs(5), false));
    lib.schedule(&lib.ids(), "another folder").unwrap();
    assert!(!lib.scan_changed(start + Duration::from_secs(6), true));
    assert!(lib.next().is_some(), "the last queued source is being read");
    assert!(lib.scan_changed(start + Duration::from_secs(6), true));
    assert_eq!((lib.revision, lib.folder_revision), (3, 0));
    lib.set_allow_lan(&f.dir, false).unwrap();
    assert_eq!((lib.revision, lib.folder_revision), (4, 1));
    lib.set_allow_lan(&f.dir, false).unwrap();
    assert_eq!((lib.revision, lib.folder_revision), (4, 1));
}

#[test]
fn folder_access_changes_bypass_the_scan_throttle_with_more_folders_waiting() {
    let f = Fixture::new();
    let second = f.base.join("other");
    fs::create_dir(&second).unwrap();
    let mut lib = f.library(&[&f.source, &second]);
    let now = Instant::now();
    assert!(lib.scan_changed(now, false));
    for (failure, reason) in [
        (Some(Reason::PermissionLost), Some("permission")),
        (Some(Reason::Offline), Some("unavailable")),
        (None, None),
    ] {
        lib.schedule(&lib.ids(), &id().unwrap()).unwrap();
        let work = lib.next().unwrap();
        let revision = lib.revision;
        lib.finish(&work, failure.map_or(Ok(()), Err)).unwrap();
        assert!(lib.scan_changed(now, true));
        assert_eq!(lib.revision, revision + 1);
        assert_eq!(lib.folder_revision, 0);
        let folders = lib.folders(0).unwrap();
        let row = folders["folders"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == work.root_id)
            .unwrap();
        assert_eq!(row["reason"], json!(reason));
        assert_eq!(
            row["state"],
            if failure.is_some() {
                "unreadable"
            } else {
                "ready"
            }
        );
        let other = lib.next().unwrap();
        lib.finish(&other, Ok(())).unwrap();
    }
}
