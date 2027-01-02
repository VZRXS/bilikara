// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

// The original grant is stale so checking whether it still opens cannot
// accidentally mask a missing comparison of the full volume-relative path.
#[test]
fn a_different_folder_on_the_same_card_is_a_new_source() {
    let f = Fixture::new();
    let left = f.source.join("left");
    let right = f.source.join("right");
    let original = left.join("album");
    let other = right.join("album");
    fs::create_dir_all(&original).unwrap();
    fs::create_dir_all(&other).unwrap();
    let song = original.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &left, &right, &original, &other, &song];
    let old = with_test_mount(paths, FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&original]);
        f.scan(&mut lib, &Counter::default()).unwrap();
        song_id(&mut lib);
        lib.registry
    });
    with_test_mount(paths, FAT, 321, 22, 100, || {
        let root = &old.roots[0];
        assert!(matches!(root.grant.root(), Err(Reason::SourceChanged)));
        let lib = Library::load(&f.dir).unwrap();
        let (mut selected, added) = reselect(&f, lib, &other).unwrap();
        assert_ne!(added, root.root_id);
        f.drain(&mut selected, &PendingProbe, Duration::ZERO, || Ok(()))
            .unwrap();
        let saved = Library::load(&f.dir).unwrap();
        assert_eq!(saved.ids(), [root.root_id.clone(), added]);
        assert!(&saved.registry.roots[0] == root);
        assert!(saved.registry.roots[1].grant.path.0 == other);
    });
}

#[test]
fn an_offline_grant_cannot_follow_a_different_folder_on_the_relocated_card() {
    let f = Fixture::new();
    let left = f.source.join("left");
    let original = left.join("album");
    let other = f.source.join("right/album");
    fs::create_dir_all(&original).unwrap();
    fs::create_dir_all(&other).unwrap();
    let song = original.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    fs::copy(&song, other.join("song.mp4")).unwrap();
    let probe = Counter::default();
    let paths: &[&Path] = &[&f.source, &left, &original, &song];
    let (old, id) = with_test_mount(paths, FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&original]);
        f.scan(&mut lib, &probe).unwrap();
        let id = song_id(&mut lib);
        (lib.registry.roots[0].clone(), id)
    });

    // Move the whole card away from the old mount. The serial and leaf
    // name still match, but right/album must not claim left/album.
    let moved = f.base.join("new-mount");
    fs::rename(&f.source, &moved).unwrap();
    let right = moved.join("right");
    let picked = right.join("album");
    let copy = picked.join("song.mp4");
    with_test_mount(&[&moved, &right, &picked, &copy], FAT, 321, 22, 100, || {
        assert!(matches!(old.grant.root(), Err(Reason::Offline)));
        let lib = Library::load(&f.dir).unwrap();
        let (mut selected, added) = reselect(&f, lib, &picked).unwrap();
        assert_ne!(added, old.root_id);
        f.drain(&mut selected, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        let mut saved = Library::load(&f.dir).unwrap();
        assert_eq!(saved.ids(), [old.root_id.clone(), added]);
        assert!(saved.registry.roots[0] == old);
        assert!(saved.registry.roots[1].grant.path.0 == picked);
        assert!(holds(&mut saved, &id));
        let index = storage::load_index(&f.dir, &saved.registry.roots[1]).unwrap();
        let row = index.values().next().unwrap();
        assert_ne!(row.file_id, id);
    });
}

#[test]
fn two_live_cards_with_the_same_serial_and_folder_keep_separate_sources() {
    let f = Fixture::new();
    let second = f.base.join("clone");
    let original = f.source.join("album");
    let copy = second.join("album");
    fs::create_dir_all(&original).unwrap();
    fs::create_dir_all(&copy).unwrap();
    let song = original.join("song.mp4");
    let clone = copy.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    fs::copy(&song, &clone).unwrap();
    File::options()
        .write(true)
        .open(&clone)
        .unwrap()
        .set_modified(fs::metadata(&song).unwrap().modified().unwrap())
        .unwrap();
    let probe = Counter::default();
    with_test_mount(&[&f.source, &original, &song], FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&original]);
        f.scan(&mut lib, &probe).unwrap();
        let id = song_id(&mut lib);
        let old = lib.registry.roots[0].clone();
        // Both synthetic mount identities are active during the inner scope.
        with_test_mount(&[&second, &copy, &clone], FAT, 321, 22, 100, || {
            old.grant.root().unwrap();
            let (mut selected, added) = reselect(&f, lib, &copy).unwrap();
            assert_ne!(added, old.root_id);
            f.drain(&mut selected, &probe, Duration::ZERO, || Ok(()))
                .unwrap();
            let mut saved = Library::load(&f.dir).unwrap();
            assert_eq!(saved.ids(), [old.root_id.clone(), added.clone()]);
            assert!(saved.registry.roots[0] == old);
            assert!(saved.registry.roots[1].grant.path.0 == copy);
            for root in &saved.registry.roots {
                root.grant.root().unwrap();
            }
            f.scan(&mut saved, &probe).unwrap();
            assert_eq!(query(&mut saved, "")["matched_count"], 2);
            assert!(holds(&mut saved, &id));
            let second_index = storage::load_index(&f.dir, &saved.registry.roots[1]).unwrap();
            let row = second_index.values().next().unwrap();
            assert_ne!(row.file_id, id);
            assert_eq!(probe.calls(), 2);
            let (again, key) = reselect(&f, saved, &copy).unwrap();
            assert_eq!(key, added);
            assert_eq!(again.ids(), [old.root_id, added]);
        });
    });
}

#[test]
fn a_clone_cannot_take_over_a_mounted_folder_when_the_uuid_link_moves() {
    // With and without a refresh after the second mount. The last two cases
    // leave a remounted original awaiting rescan.
    for (serial, mount, restart, refresh) in [
        (0, 19, false, true),
        (0, 19, false, false),
        (0, 19, true, false),
        (0, 19, true, true),
        (321, 20, true, false),
        (0, 20, true, false),
    ] {
        let f = Fixture::new();
        let original = f.source.join("album");
        let second = f.base.join("clone");
        let copy = second.join("album");
        fs::create_dir(&original).unwrap();
        fs::create_dir_all(&copy).unwrap();
        let song = original.join("song.mp4");
        let clone = copy.join("song.mp4");
        fs::write(&song, b"original").unwrap();
        fs::write(&clone, b"clone-only").unwrap();
        let paths: &[&Path] = &[&f.source, &original, &song];
        let probe = Counter::default();
        let (mut lib, id) = with_test_mount(paths, FAT, 321, 19, 10, || {
            let mut lib = f.library(&[&original]);
            f.scan(&mut lib, &probe).unwrap();
            let id = song_id(&mut lib);
            (lib, id)
        });
        let old = lib.registry.roots[0].clone();
        if restart {
            lib = Library::load(&f.dir).unwrap();
        }
        with_test_mount(paths, FAT, serial, mount, 10, || {
            with_test_mount(&[&second, &copy, &clone], FAT, 321, 22, 100, || {
                if refresh {
                    let result = f.scan(&mut lib, &probe);
                    if restart {
                        assert_eq!(result, Err(Reason::SourceChanged));
                    } else {
                        result.unwrap();
                    }
                    assert!(holds(&mut lib, &id));
                }
                // Refresh records its own timestamp, even on a rejected
                // mount. The subsequent selection must leave that row intact.
                let before = lib.registry.roots[0].clone();
                let mut expected = old.clone();
                if refresh {
                    expected.updated_at = before.updated_at;
                }
                assert!(before == expected);
                let (mut lib, added) = reselect(&f, lib, &copy).unwrap();
                assert_ne!(added, old.root_id);
                f.drain(&mut lib, &probe, Duration::ZERO, || Ok(()))
                    .unwrap();
                let mut saved = Library::load(&f.dir).unwrap();
                assert_eq!(saved.ids(), [old.root_id.clone(), added]);
                assert!(saved.registry.roots[0] == before);
                assert!(saved.registry.roots[1].grant.path.0 == copy);
                assert!(holds(&mut saved, &id));
                let index = storage::load_index(&f.dir, &saved.registry.roots[1]).unwrap();
                let row = index.values().next().unwrap();
                assert_ne!(row.file_id, id);
                if !restart {
                    let (mut same, key) = reselect(&f, lib, &original).unwrap();
                    assert_eq!(key, old.root_id);
                    f.drain(&mut same, &probe, Duration::ZERO, || Ok(()))
                        .unwrap();
                    assert!(same.registry.roots[0].grant == old.grant);
                    assert!(holds(&mut same, &id));
                }
                assert_eq!(probe.calls(), 2);
            });
        });
    }
}

#[test]
fn a_picker_can_confirm_the_exact_saved_mount_before_the_first_refresh() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &song];
    let probe = Counter::default();
    let (mut lib, id, key) = with_test_mount(paths, FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &probe).unwrap();
        let id = song_id(&mut lib);
        let key = lib.ids().remove(0);
        let cold = Library::load(&f.dir).unwrap();
        let (selected, found) = reselect(&f, cold, &f.source).unwrap();
        assert_eq!(found, key);
        (selected, id, key)
    });
    with_test_mount(paths, FAT, 0, 19, 10, || {
        f.drain(&mut lib, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        assert_eq!(lib.ids(), [key]);
        assert!(holds(&mut lib, &id));
        lib.input(&id).unwrap().open().unwrap();
        assert_eq!(probe.calls(), 1);
    });
}

#[test]
fn a_known_different_card_at_the_old_path_does_not_block_explicit_reconnection() {
    let f = Fixture::new();
    let original = f.source.join("album");
    let moved = f.base.join("moved");
    let album = moved.join("album");
    fs::create_dir(&original).unwrap();
    let old = with_test_mount(&[&f.source, &original], FAT, 321, 19, 10, || {
        f.library(&[&original]).ids().remove(0)
    });
    fs::rename(&f.source, &moved).unwrap();
    fs::create_dir_all(&original).unwrap();
    with_test_mount(&[&f.source, &original], FAT, 654, 19, 10, || {
        with_test_mount(&[&moved, &album], FAT, 321, 22, 100, || {
            let saved = Library::load(&f.dir).unwrap();
            let (selected, key) = reselect(&f, saved, &album).unwrap();
            assert_eq!(key, old);
            assert_eq!(selected.ids(), [old]);
            assert!(selected.registry.roots[0].grant.path.0 == album);
        });
    });
}

#[test]
fn a_move_cannot_choose_between_two_offline_cards_with_the_same_serial() {
    let f = Fixture::new();
    let other = f.base.join("other");
    let third = f.base.join("third");
    fs::create_dir(&other).unwrap();
    fs::create_dir(&third).unwrap();
    let old = with_test_mount(&[&f.source], FAT, 321, 19, 10, || {
        with_test_mount(&[&other], FAT, 321, 22, 100, || {
            f.library(&[&f.source, &other]).registry
        })
    });
    fs::remove_dir(&f.source).unwrap();
    fs::remove_dir(&other).unwrap();
    with_test_mount(&[&third], FAT, 321, 23, 200, || {
        let lib = Library::load(&f.dir).unwrap();
        assert!(matches!(
            reselect(&f, lib, &third),
            Err(Reason::SourceChanged)
        ));
        assert!(storage::load(&f.dir).unwrap() == old);
    });
}
