// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::local_video::desktop::{Version, with_test_mount};

const FAT: u32 = 0x4d44;
const EXFAT: u32 = 0x2011_bab0;

mod reselection;

fn song_id(lib: &mut Library) -> String {
    let id = &first(lib, "song")["file_id"];
    id.as_str().unwrap().to_owned()
}

// A refused reading still counts as the last one, in whole seconds. Nothing else may change.
fn assert_only_read_again(f: &Fixture, old: &storage::Registry) {
    let mut saved = storage::load(&f.dir).unwrap();
    assert_eq!(saved.roots.len(), old.roots.len());
    for (root, old) in saved.roots.iter_mut().zip(&old.roots) {
        assert!(root.updated_at >= old.updated_at);
        root.updated_at = old.updated_at;
    }
    assert!(saved == *old);
}

fn holds(lib: &mut Library, id: &str) -> bool {
    let rows = query(lib, "");
    let mut rows = rows["items"].as_array().unwrap().iter();
    rows.any(|row| row["file_id"] == id)
}

// The mountpoint keeps its inode. Every object below it is renumbered.
fn replug(magic: u32, mount: u32, whole_drive: bool) {
    let f = Fixture::new();
    let album = f.source.join("album");
    fs::create_dir(&album).unwrap();
    let song = album.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &album, &song];
    let root = if whole_drive { &f.source } else { &album };
    let probe = Counter::default();
    let (roots, old, edited) = with_test_mount(paths, magic, 321, mount, 10, || {
        let mut lib = f.library(&[root]);
        f.scan(&mut lib, &probe).unwrap();
        song_id(&mut lib);
        (
            lib.ids(),
            lib.registry.roots[0].grant.clone(),
            first(&mut lib, "song"),
        )
    });
    with_test_mount(paths, magic, 321, mount, 100, || {
        assert_eq!(old.root().is_ok(), whole_drive);
        let mut lib = Library::load(&f.dir).unwrap();
        f.scan(&mut lib, &probe).unwrap();
        let mut reopened = Library::load(&f.dir).unwrap();
        assert_eq!(reopened.ids(), roots);
        assert_eq!(first(&mut reopened, "song"), edited);
        assert_eq!(probe.calls(), 1);
        let root = &reopened.registry.roots[0];
        let saved = storage::load_index(&f.dir, root).unwrap();
        let entry = saved.values().next().unwrap();
        let opened = root.grant.open(&entry.locator).unwrap();
        assert!(Version::of(&opened).unwrap() == entry.version);
    });
}

#[test]
fn a_reused_mount_id_allows_renumbered_fat_subfolders() {
    for magic in [FAT, EXFAT] {
        replug(magic, 19, false);
    }
}

#[test]
fn an_unchanged_fat_root_and_mount_id_still_require_file_revalidation() {
    for magic in [FAT, EXFAT] {
        replug(magic, 19, true);
    }
}

#[test]
fn an_unknown_saved_mount_id_never_skips_file_revalidation() {
    replug(FAT, 0, true);
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &song];
    let old = with_test_mount(paths, FAT, 321, 0, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &PendingProbe).unwrap();
        lib.registry
    });
    fs::write(&song, b"replacement").unwrap();
    with_test_mount(paths, FAT, 321, 0, 20, || {
        let mut reopened = Library::load(&f.dir).unwrap();
        assert_eq!(
            f.scan(&mut reopened, &PendingProbe),
            Err(Reason::SourceChanged)
        );
        assert_only_read_again(&f, &old);
    });
}

#[test]
fn the_same_mount_and_inodes_do_not_replace_a_missing_or_different_serial() {
    for (saved, current) in [(0, 123), (123, 0), (123, 987)] {
        let f = Fixture::new();
        let song = f.source.join("same.mp4");
        fs::write(&song, b"original").unwrap();
        let paths: &[&Path] = &[&f.source, &song];
        let probe = Counter::default();
        let old = with_test_mount(paths, FAT, saved, 19, 10, || {
            let mut lib = f.library(&[&f.source]);
            f.scan(&mut lib, &probe).unwrap();
            lib.registry
        });
        with_test_mount(paths, FAT, current, 19, 10, || {
            let mut lib = Library::load(&f.dir).unwrap();
            assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
            assert_only_read_again(&f, &old);
            assert_eq!(probe.calls(), 1);
        });
    }
}

#[test]
fn losing_the_serial_on_a_live_mount_keeps_the_index_and_read_handles_valid() {
    for magic in [FAT, EXFAT] {
        let f = Fixture::new();
        let album = f.source.join("album");
        let sub = album.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let song = sub.join("song.mp4");
        let new = sub.join("new.mp4");
        fs::write(&song, b"original").unwrap();
        let probe = Counter::default();
        let (mut lib, id) = with_test_mount(
            &[&f.source, &album, &sub, &song],
            magic,
            321,
            19,
            10,
            || {
                let mut lib = f.library(&[&album]);
                f.scan(&mut lib, &probe).unwrap();
                let id = song_id(&mut lib);
                (lib, id)
            },
        );
        let original = lib.registry.clone();
        let input = lib.input(&id).unwrap();
        fs::write(&new, b"new").unwrap();
        let paths: &[&Path] = &[&f.source, &album, &sub, &song, &new];
        let added = with_test_mount(paths, magic, 0, 19, 10, || {
            let file = input.open().unwrap();
            input.recheck(&file).unwrap();
            assert_eq!(check_file(&f.dir, &file), Err(Reason::Overlap));
            assert_eq!(
                check_path(&f.dir, &sub.join("save.png"), Operation::Save),
                Err(Reason::Overlap)
            );
            f.scan(&mut lib, &probe).unwrap();
            assert!(lib.registry.roots[0].grant == original.roots[0].grant);
            assert_eq!(lib.list()["roots"][0]["failed"], 0);
            assert_eq!(lib.list()["roots"][0]["available"], 2);
            assert_eq!(first(&mut lib, "song")["file_id"], id);
            lib.input(&id).unwrap().open().unwrap();
            assert_eq!(probe.calls(), 2);
            first(&mut lib, "new")
        });
        with_test_mount(paths, magic, 321, 19, 10, || {
            let mut lib = Library::load(&f.dir).unwrap();
            f.scan(&mut lib, &probe).unwrap();
            assert_eq!(first(&mut lib, "song")["file_id"], id);
            assert_eq!(first(&mut lib, "new"), added);
            lib.input(added["file_id"].as_str().unwrap())
                .unwrap()
                .open()
                .unwrap();
            assert_eq!(probe.calls(), 2);
        });
    }
}

#[test]
fn a_live_serial_gap_does_not_hide_a_subdirectory_swapped_during_enumeration() {
    let f = Fixture::new();
    let sub = f.source.join("sub");
    let other = f.base.join("replacement");
    fs::create_dir(&sub).unwrap();
    fs::create_dir(&other).unwrap();
    let song = sub.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &sub, &other, &song];
    let grant = with_test_mount(paths, FAT, 321, 19, 10, || {
        Grant::trial(Kind::Tree, NativePath(f.source.clone())).unwrap()
    });
    with_test_mount(paths, FAT, 0, 19, 10, || {
        let mut swapped = false;
        let mut skipped = Vec::new();
        grant
            .walk(
                || Ok(()),
                |item| {
                    match item {
                        Ok(row) => {
                            assert_eq!(row.locator.relative.0, Path::new("sub/song.mp4"));
                            fs::rename(&sub, f.base.join("held")).unwrap();
                            fs::rename(&other, &sub).unwrap();
                            swapped = true;
                        }
                        Err((path, reason)) => skipped.push((path.0, reason)),
                    }
                    Ok(())
                },
            )
            .unwrap();
        assert!(swapped);
        assert_eq!(skipped, [(PathBuf::from("sub"), Reason::SourceChanged)]);
    });
}

#[test]
fn a_saved_fat_serial_must_be_observed_again_after_restart() {
    for (magic, single) in [(FAT, false), (EXFAT, false), (FAT, true)] {
        let f = Fixture::new();
        let song = f.source.join("song.mp4");
        fs::write(&song, b"original").unwrap();
        let paths: &[&Path] = &[&f.source, &song];
        let probe = Counter::default();
        let (old, id) = with_test_mount(paths, magic, 321, 19, 10, || {
            let mut lib = f.library(&[if single { &song } else { &f.source }]);
            f.scan(&mut lib, &probe).unwrap();
            let id = song_id(&mut lib);
            let data = serde_json::to_value(&lib.registry.roots[0].grant).unwrap();
            assert_eq!(data.as_object().unwrap().len(), 3);
            (lib.registry, id)
        });
        let mut restarted = Library::load(&f.dir).unwrap();
        with_test_mount(paths, magic, 0, 19, 10, || {
            // A queue read must also fail before the startup scan runs.
            assert!(matches!(
                restarted.input(&id).unwrap().open(),
                Err(Reason::SourceChanged)
            ));
            assert_eq!(f.scan(&mut restarted, &probe), Err(Reason::SourceChanged));
            assert_eq!(restarted.list()["roots"][0]["reason"], "source_changed");
            // A completed folder attempt records its time even on failure.
            // Only that second may change, never the grant or index.
            let mut saved = storage::load(&f.dir).unwrap();
            if !single {
                assert!(saved.roots[0].updated_at.is_some());
                saved.roots[0].updated_at = old.roots[0].updated_at;
            }
            assert!(saved == old);
        });
        // A regular refresh can confirm the root, after which a temporary
        // loss is safe within this run. Neither scan should reprobe the song.
        for serial in [321, 0] {
            with_test_mount(paths, magic, serial, 19, 10, || {
                f.scan(&mut restarted, &probe).unwrap();
                assert_eq!(restarted.ids(), [old.roots[0].root_id.clone()]);
                let song = first(&mut restarted, "song");
                assert_eq!(song["file_id"], id);
                assert_eq!(song["state"], "available");
                restarted.input(&id).unwrap().open().unwrap();
                assert_eq!(probe.calls(), 1);
            });
        }
    }
}

#[test]
fn serial_confirmation_belongs_to_one_root_and_ends_when_the_mount_changes() {
    let f = Fixture::new();
    let left = f.source.join("left");
    let right = f.source.join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let paths: &[&Path] = &[&f.source, &left, &right];
    let library = with_test_mount(paths, FAT, 321, 19, 10, || {
        let lib = f.library(&[&left, &right]);
        lib.registry.roots[0].grant.root().unwrap();
        lib
    });
    let left = &library.registry.roots[0].grant;
    let right = &library.registry.roots[1].grant;
    with_test_mount(paths, FAT, 0, 19, 10, || {
        left.root().unwrap();
        assert!(matches!(right.root(), Err(Reason::SourceChanged)));
    });
    for mount in [22, 19] {
        with_test_mount(paths, FAT, 0, mount, 10, || {
            assert!(matches!(left.root(), Err(Reason::SourceChanged)));
        });
    }
}

#[test]
fn a_renumbered_single_file_still_requires_the_original_version() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &song];
    let probe = Counter::default();
    let old = with_test_mount(paths, FAT, 123, 9, 10, || {
        let mut lib = f.library(&[&song]);
        f.scan(&mut lib, &probe).unwrap();
        lib.registry
    });
    fs::write(&song, b"replacement").unwrap();
    with_test_mount(paths, FAT, 123, 9, 20, || {
        let mut lib = Library::load(&f.dir).unwrap();
        assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
        assert!(storage::load(&f.dir).unwrap() == old);
        assert_eq!(probe.calls(), 1);
    });
}

#[test]
fn fat_remount_rebinds_the_entire_index_and_protects_it_before_rescan() {
    for fs_type in [FAT, EXFAT] {
        let f = Fixture::new();
        let sub = f.source.join("中🎵");
        fs::create_dir(&sub).unwrap();
        let song = sub.join("song.mp4");
        let other = f.source.join("other.mp4");
        fs::write(&song, b"original").unwrap();
        fs::write(&other, b"second").unwrap();
        let paths: &[&Path] = &[&f.source, &sub, &song, &other];
        let probe = Counter::default();
        let (old, ids, rows) = with_test_mount(paths, fs_type, 321, 11, 10, || {
            let mut lib = f.library(&[&f.source, &song]);
            f.scan(&mut lib, &probe).unwrap();
            song_id(&mut lib);
            (lib.registry.clone(), lib.ids(), query(&mut lib, ""))
        });
        let calls = probe.calls();
        with_test_mount(paths, fs_type, 321, 22, 20, || {
            // The root inode is unchanged. The mount, child and single
            // selection identities changed. Do not relax a live open.
            assert!(matches!(
                old.roots[0].grant.root(),
                Err(Reason::SourceChanged)
            ));
            assert_eq!(
                check_path(&f.dir, &sub.join("export.png"), Operation::Save),
                Err(Reason::Overlap)
            );
            assert_eq!(
                check_path(&f.dir, &f.source, Operation::Replace),
                Err(Reason::Overlap)
            );
            assert_eq!(
                check_file(&f.dir, &File::open(&song).unwrap()),
                Err(Reason::Overlap)
            );
            let work = f.base.join("replace");
            fs::create_dir(&work).unwrap();
            // An independent tree containing an original under a different
            // name must be retained, even after inode renumbering.
            fs::rename(&other, work.join("scratch.bin")).unwrap();
            assert_eq!(
                check_path(&f.dir, &work, Operation::Replace),
                Err(Reason::Overlap)
            );
            fs::rename(work.join("scratch.bin"), &other).unwrap();
            let mut lib = Library::load(&f.dir).unwrap();
            f.scan(&mut lib, &probe).unwrap();
            assert_eq!(lib.ids(), ids);
            assert_eq!(query(&mut lib, ""), rows);
            assert_eq!(probe.calls(), calls);
            let mut persisted = Library::load(&f.dir).unwrap();
            for root in &persisted.registry.roots {
                root.grant.root().unwrap();
                for entry in storage::load_index(&f.dir, root).unwrap().values() {
                    root.grant.open(&entry.locator).unwrap();
                }
            }
            f.scan(&mut persisted, &probe).unwrap();
            assert_eq!(query(&mut persisted, ""), rows);
            assert_eq!(probe.calls(), calls);
            assert_eq!(fs::read(&song).unwrap(), b"original");
        });
    }
}

#[test]
fn renumbered_fat_root_requires_evidence_and_does_not_relax_live_opens() {
    let f = Fixture::new();
    let drive = f.base.join("drive");
    let album = drive.join("songs");
    let song = album.join("original.mp4");
    fs::create_dir_all(&album).unwrap();
    fs::write(&song, b"unchanged").unwrap();
    let paths: &[&Path] = &[&drive, &album, &song];
    let probe = Counter::default();
    let old = with_test_mount(paths, FAT, 9, 19, 10, || {
        let mut lib = f.library(&[&album]);
        f.scan(&mut lib, &probe).unwrap();
        let rows = query(&mut lib, "");
        (lib.registry, rows, probe.calls())
    });
    with_test_mount(paths, FAT, 9, 82, 20, || {
        let mut lib = Library::load(&f.dir).unwrap();
        assert!(matches!(
            old.0.roots[0].grant.root(),
            Err(Reason::SourceChanged)
        ));
        assert_eq!(
            check_path(&f.dir, &album.join("playlist.csv"), Operation::Save),
            Err(Reason::Overlap)
        );
        f.scan(&mut lib, &probe).unwrap();
        assert_eq!(query(&mut lib, ""), old.1);
        assert_eq!(probe.calls(), old.2);
        lib.registry.roots[0].grant.root().unwrap();
    });
}

#[test]
fn a_fat_volume_needs_the_same_serial_kind_relative_names_and_ancestors() {
    for change in [
        "serial",
        "missing-id",
        "kind",
        "path",
        "not-fat",
        "ancestor",
    ] {
        let f = Fixture::new();
        let folder = f.source.join("album");
        let sub = folder.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let mut song = sub.join("song.mp4");
        let sibling = sub.join("ok.mp4");
        fs::write(&song, b"original").unwrap();
        fs::write(&sibling, b"sibling").unwrap();
        let probe = Counter::default();
        let old = with_test_mount(&[&folder, &sub, &song, &sibling], EXFAT, 123, 9, 10, || {
            let mut lib = f.library(&[&folder]);
            f.scan(&mut lib, &probe).unwrap();
            lib.registry
        });
        let calls = probe.calls();
        let (mut magic, mut serial) = (EXFAT, 123);
        match change {
            "serial" => serial = 124,
            "missing-id" => serial = 0,
            "kind" => magic = FAT,
            "not-fat" => magic = 0xef53,
            "path" => {
                let new = sub.join("renamed.mp4");
                fs::rename(&song, &new).unwrap();
                song = new;
            }
            "ancestor" => {
                let moved = f.base.join("old");
                fs::rename(&f.source, &moved).unwrap();
                fs::create_dir(&f.source).unwrap();
                fs::rename(moved.join("album"), &folder).unwrap();
            }
            _ => unreachable!(),
        }
        let paths: &[&Path] = &[&folder, &sub, &song, &sibling];
        with_test_mount(paths, magic, serial, 25, 20, || {
            let mut lib = Library::load(&f.dir).unwrap();
            assert_eq!(
                f.scan(&mut lib, &probe),
                Err(Reason::SourceChanged),
                "{change}"
            );
            assert_eq!(lib.list()["roots"][0]["reason"], "source_changed");
            assert_only_read_again(&f, &old);
            assert_eq!(probe.calls(), calls);
        });
    }
}

#[test]
fn changed_fat_files_get_fresh_ids_without_discarding_unchanged_neighbors() {
    // The first two cases are the ordinary scanner, with no FAT rebind.
    for (magic, mount, offset, change_size) in [
        (0xef53, 9, 10, true),
        (0xef53, 9, 10, false),
        (EXFAT, 9, 10, true),
        (EXFAT, 9, 20, false),
        (EXFAT, 25, 20, true),
        (EXFAT, 25, 20, false),
    ] {
        let f = Fixture::new();
        let folder = f.source.join("album");
        fs::create_dir(&folder).unwrap();
        let song = folder.join("song.mp4");
        let sibling = folder.join("sibling.mp4");
        fs::write(&song, b"original").unwrap();
        fs::write(&sibling, b"sibling").unwrap();
        let paths: &[&Path] = &[&f.source, &folder, &song, &sibling];
        let probe = Counter::default();
        let (root_ids, old_id, untouched) = with_test_mount(paths, magic, 123, 9, 10, || {
            let mut lib = f.library(&[&folder]);
            f.scan(&mut lib, &probe).unwrap();
            let id = song_id(&mut lib);
            (lib.ids(), id, first(&mut lib, "sibling"))
        });
        let old_time = fs::metadata(&song).unwrap().modified().unwrap();
        let modified = if change_size {
            fs::write(&song, b"longer replacement").unwrap();
            old_time
        } else {
            std::time::UNIX_EPOCH + Duration::from_secs(1_200_000_000)
        };
        File::options()
            .write(true)
            .open(&song)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        with_test_mount(paths, magic, 123, mount, offset, || {
            let mut lib = Library::load(&f.dir).unwrap();
            f.scan(&mut lib, &probe).unwrap();
            let mut reopened = Library::load(&f.dir).unwrap();
            assert_eq!(reopened.ids(), root_ids);
            assert_eq!(first(&mut reopened, "sibling"), untouched);
            assert_ne!(first(&mut reopened, "song")["file_id"], old_id);
            assert_eq!(probe.calls(), 3);
        });
    }
}

#[test]
fn a_cloned_serial_needs_at_least_one_complete_old_record_before_any_publication() {
    for (mount, offset, whole_drive) in [
        (22, 10, true),
        (19, 100, true),
        (19, 100, false),
        (22, 100, false),
        (0, 100, true),
    ] {
        let f = Fixture::new();
        let album = f.source.join("album");
        fs::create_dir(&album).unwrap();
        let root = if whole_drive { &f.source } else { &album };
        let song = album.join("song.mp4");
        let second = album.join("other.mp4");
        fs::write(&song, b"original").unwrap();
        fs::write(&second, b"second").unwrap();
        let paths: &[&Path] = &[&f.source, &album, &song, &second];
        let probe = Counter::default();
        let (old, file_id) = with_test_mount(paths, FAT, 123, 19, 10, || {
            let mut lib = f.library(&[root]);
            f.scan(&mut lib, &probe).unwrap();
            let file_id = song_id(&mut lib);
            (lib.registry, file_id)
        });
        // The first path matches only the time, the second only the size.
        // A third file with the old size and time has a different path.
        let time = fs::metadata(&song).unwrap().modified().unwrap();
        let other_path = album.join("new.mp4");
        for (path, bytes, timestamp) in [
            (&song, &b"longer version"[..], time),
            (
                &second,
                b"change",
                std::time::UNIX_EPOCH + Duration::from_secs(1_200_000_000),
            ),
            (&other_path, b"original", time),
        ] {
            fs::write(path, bytes).unwrap();
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(timestamp)
                .unwrap();
        }
        with_test_mount(
            &[&f.source, &album, &song, &second, &other_path],
            FAT,
            123,
            mount,
            offset,
            || {
                let mut lib = Library::load(&f.dir).unwrap();
                assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
                assert_eq!(lib.list()["roots"][0]["reason"], "source_changed");
                assert_eq!(first(&mut lib, "song")["file_id"], file_id);
                assert_eq!(query(&mut lib, "")["matched_count"], 2);
                assert_only_read_again(&f, &old);
                assert_eq!(probe.calls(), 2);
            },
        );
    }
}

#[test]
fn adding_a_song_after_a_remount_keeps_the_verified_song_and_its_edit() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    let extra = f.source.join("extra.mp4");
    fs::write(&song, b"original").unwrap();
    let probe = Counter::default();
    let file_id = with_test_mount(&[&f.source, &song], EXFAT, 321, 19, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &probe).unwrap();
        song_id(&mut lib)
    });
    fs::write(&extra, b"extra").unwrap();
    with_test_mount(&[&f.source, &song, &extra], EXFAT, 321, 22, 100, || {
        let mut lib = Library::load(&f.dir).unwrap();
        f.scan(&mut lib, &probe).unwrap();
        assert_eq!(first(&mut lib, "song")["file_id"], file_id);
        assert_eq!(first(&mut lib, "extra")["state"], "available");
        assert_eq!(probe.calls(), 2);
    });
}

#[test]
fn a_live_fat_card_without_a_serial_can_be_refreshed_and_reopened() {
    for (magic, mount) in [(FAT, 0), (FAT, 19), (EXFAT, 19)] {
        let f = Fixture::new();
        let album = f.source.join("album");
        fs::create_dir(&album).unwrap();
        let song = album.join("song.mp4");
        fs::write(&song, b"original").unwrap();
        let probe = Counter::default();
        with_test_mount(&[&f.source, &album, &song], magic, 0, mount, 10, || {
            let mut lib = f.library(&[&album]);
            f.scan(&mut lib, &probe).unwrap();
            let id = song_id(&mut lib);
            f.scan(&mut lib, &probe).unwrap();
            let mut reopened = Library::load(&f.dir).unwrap();
            f.scan(&mut reopened, &probe).unwrap();
            assert_eq!(first(&mut reopened, "song")["file_id"], id);
            assert_eq!(probe.calls(), 1);
        });
    }
}

#[test]
fn a_fat_card_without_a_serial_cannot_recover_across_a_changed_mount_root_or_file_id() {
    for (saved, mount, offset, folder) in [
        (0, 22, 10, false),
        (0, 19, 100, true),
        (0, 19, 100, false),
        (321, 22, 10, false),
        (321, 19, 100, true),
        (321, 19, 100, false),
    ] {
        let f = Fixture::new();
        let album = f.source.join("album");
        fs::create_dir(&album).unwrap();
        let song = album.join("song.mp4");
        fs::write(&song, b"original").unwrap();
        let paths: &[&Path] = &[&f.source, &album, &song];
        let root = if folder { &album } else { &f.source };
        let probe = Counter::default();
        let mut lib = with_test_mount(paths, FAT, saved, 19, 10, || {
            let mut lib = f.library(&[root]);
            f.scan(&mut lib, &probe).unwrap();
            lib
        });
        let old = lib.registry.clone();
        with_test_mount(paths, FAT, 0, mount, offset, || {
            assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
            assert_only_read_again(&f, &old);
            assert_eq!(probe.calls(), 1);
        });
    }
}

#[test]
fn editing_the_only_song_in_place_on_live_fat_is_an_ordinary_change() {
    for serial in [0, 321] {
        let f = Fixture::new();
        let song = f.source.join("song.mp4");
        fs::write(&song, b"original").unwrap();
        let probe = Counter::default();
        with_test_mount(&[&f.source, &song], FAT, serial, 19, 10, || {
            let mut lib = f.library(&[&f.source]);
            f.scan(&mut lib, &probe).unwrap();
            let old = song_id(&mut lib);
            fs::write(&song, b"replacement").unwrap();
            f.scan(&mut lib, &probe).unwrap();
            assert_eq!(lib.list()["roots"][0]["state"], "idle");
            assert_ne!(first(&mut lib, "song")["file_id"], old);
            assert_eq!(probe.calls(), 2);
        });
    }
}

#[test]
fn deleting_the_last_song_on_live_fat_retires_it_without_disabling_the_folder() {
    for serial in [0, 321] {
        let f = Fixture::new();
        let song = f.source.join("song.mp4");
        fs::write(&song, b"original").unwrap();
        let probe = Counter::default();
        let (root, file_id) = with_test_mount(&[&f.source, &song], FAT, serial, 19, 10, || {
            let mut lib = f.library(&[&f.source]);
            f.scan(&mut lib, &probe).unwrap();
            (lib.ids().remove(0), song_id(&mut lib))
        });
        fs::remove_file(&song).unwrap();
        with_test_mount(&[&f.source], FAT, serial, 19, 10, || {
            let mut lib = Library::load(&f.dir).unwrap();
            f.scan(&mut lib, &probe).unwrap();
            assert_eq!(lib.list()["roots"][0]["state"], "idle");
            assert_eq!(first(&mut lib, "song")["reason"], "local_missing");
            let lan = page(&lib.snapshot(), query::Audience::Lan, "", 0, 80).unwrap();
            assert_eq!(lan["matched_count"], 0);
        });
        fs::write(&song, b"replacement").unwrap();
        with_test_mount(&[&f.source, &song], FAT, serial, 19, 10, || {
            let mut lib = Library::load(&f.dir).unwrap();
            f.scan(&mut lib, &probe).unwrap();
            assert_eq!(lib.ids(), [root]);
            assert_ne!(first(&mut lib, "song")["file_id"], file_id);
            assert_eq!(probe.calls(), 2);
        });
    }
}
