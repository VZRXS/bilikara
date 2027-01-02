// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

mod identity;
mod interruption;
mod mounted;

fn reselect(f: &Fixture, lib: Library, path: &Path) -> Result<(Library, String), Reason> {
    use crate::native_host::local_video::library;
    let mut app = crate::app_state::AppState::default();
    let seed = serde_json::from_value(json!({
        "session_started_at":1.0, "session_played_file":"native.json", "updated_at":1.0
    }))
    .unwrap();
    assert!(
        app.initialize_native_startup(&f.dir, seed)
            .error()
            .is_none()
    );
    assert!(app.commit_native_startup().error().is_none());
    let grant = Grant::trial(Kind::Tree, NativePath(path.to_owned())).unwrap();
    let picked =
        library::Registration::checked(vec![grant], &lib.fat_folders(), &AtomicBool::default())?;
    app.local_video = Some(lib);
    let reply = library::register(&mut app, &f.dir, picked)?;
    let id = reply["root_ids"][0].as_str().unwrap().to_owned();
    Ok((app.local_video.take().unwrap(), id))
}

#[test]
fn reselecting_a_different_serial_at_the_same_path_keeps_the_original_grant() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &song];
    let old = with_test_mount(paths, FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &PendingProbe).unwrap();
        lib.registry
    });
    with_test_mount(paths, FAT, 654, 19, 10, || {
        let mut lib = Library::load(&f.dir).unwrap();
        assert_eq!(f.scan(&mut lib, &PendingProbe), Err(Reason::SourceChanged));
        // The refused reading moves only the time. The selection leaves the whole row alone.
        let mut root = old.roots[0].clone();
        let read = lib.registry.roots[0].updated_at;
        assert!(read >= root.updated_at);
        root.updated_at = read;
        let (selected, id) = reselect(&f, lib, &f.source).unwrap();
        assert_ne!(root.root_id, id);
        assert_eq!(selected.ids(), [root.root_id.clone(), id]);
        assert!(storage::load(&f.dir).unwrap().roots[0] == root);
    });
}

// Exercise the real registration and job hand-off.
fn replace_one_song_with_two(whole_drive: bool) {
    let f = Fixture::new();
    let album = f.source.join("album");
    fs::create_dir(&album).unwrap();
    let root = if whole_drive { &f.source } else { &album };
    let song = album.join("song.mp4");
    let deleted = album.join("removed.mp4");
    let extra = album.join("extra.mp4");
    let another = album.join("another.mp4");
    fs::write(&song, b"original").unwrap();
    fs::write(&deleted, b"removed").unwrap();
    let probe = Counter::default();
    let (key, edited, retired) = with_test_mount(
        &[&f.source, &album, &song, &deleted],
        EXFAT,
        321,
        19,
        10,
        || {
            let mut lib = f.library(&[root]);
            f.scan(&mut lib, &probe).unwrap();
            song_id(&mut lib);
            (
                lib.ids().remove(0),
                first(&mut lib, "song"),
                first(&mut lib, "removed"),
            )
        },
    );
    fs::remove_file(&deleted).unwrap();
    fs::write(&extra, b"extra").unwrap();
    fs::write(&another, b"another").unwrap();
    with_test_mount(
        &[&f.source, &album, &song, &extra, &another],
        EXFAT,
        321,
        19,
        100,
        || {
            let mut lib = Library::load(&f.dir).unwrap();
            assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
            assert_eq!(probe.calls(), 2);
            let (mut selected, id) = reselect(&f, lib, root).unwrap();
            assert_eq!(id, key);
            assert_eq!(selected.ids(), [id]);
            f.drain(&mut selected, &probe, Duration::ZERO, || Ok(()))
                .unwrap();
            assert_eq!(selected.list()["roots"][0]["state"], "idle");
            assert_eq!(first(&mut selected, "song"), edited);
            assert_eq!(query(&mut selected, "removed")["matched_count"], 0);
            assert_eq!(probe.calls(), 4);
            let mut reopened = Library::load(&f.dir).unwrap();
            f.scan(&mut reopened, &probe).unwrap();
            assert_eq!(reopened.ids(), [key]);
            assert_eq!(reopened.list()["roots"][0]["number"], 1);
            assert_eq!(query(&mut reopened, "")["matched_count"], 3);
            assert_eq!(first(&mut reopened, "song"), edited);
            for name in ["extra", "another"] {
                let row = first(&mut reopened, name);
                assert_eq!(row["state"], "available");
                assert_ne!(row["file_id"], retired["file_id"]);
                assert_ne!(row["file_id"], edited["file_id"]);
            }
            let lan = page(&reopened.snapshot(), query::Audience::Lan, "", 0, 80).unwrap();
            assert_eq!(lan["matched_count"], 3);
            assert_eq!(probe.calls(), 4);
        },
    );
}

#[test]
fn reselecting_after_one_deletion_and_two_additions_preserves_matching_ids() {
    replace_one_song_with_two(false);
    replace_one_song_with_two(true);
}

#[test]
fn explicit_reselection_can_start_over_when_no_song_matches() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &song];
    let probe = Counter::default();
    let (key, old) = with_test_mount(paths, FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &probe).unwrap();
        (lib.ids().remove(0), song_id(&mut lib))
    });
    fs::write(&song, b"replacement").unwrap();
    with_test_mount(paths, FAT, 321, 22, 100, || {
        let mut lib = Library::load(&f.dir).unwrap();
        assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
        let (mut selected, id) = reselect(&f, lib, &f.source).unwrap();
        assert_eq!(id, key);
        f.drain(&mut selected, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        let mut reopened = Library::load(&f.dir).unwrap();
        f.scan(&mut reopened, &probe).unwrap();
        assert_eq!(reopened.ids(), [key]);
        assert_ne!(first(&mut reopened, "song")["file_id"], old);
        assert_eq!(probe.calls(), 2);
    });
}

#[test]
fn only_the_volume_relative_folder_can_follow_the_picker_to_a_new_mount_point() {
    let f = Fixture::new();
    let album = f.source.join("album");
    fs::create_dir(&album).unwrap();
    let song = album.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let probe = Counter::default();
    let (key, old) = with_test_mount(&[&f.source, &album, &song], FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&album]);
        f.scan(&mut lib, &probe).unwrap();
        (lib.ids().remove(0), song_id(&mut lib))
    });
    let relocated = f.base.join("new-mount");
    fs::rename(&f.source, &relocated).unwrap();
    let album = relocated.join("album");
    let song = album.join("song.mp4");
    with_test_mount(&[&relocated, &album, &song], FAT, 321, 22, 100, || {
        let lib = Library::load(&f.dir).unwrap();
        let (mut selected, id) = reselect(&f, lib, &album).unwrap();
        assert_eq!(id, key);
        f.drain(&mut selected, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        assert_eq!(selected.ids(), [key]);
        assert_eq!(first(&mut selected, "song")["file_id"], old);
        assert_eq!(probe.calls(), 1);
    });
}

#[test]
fn a_picker_cannot_transfer_unverified_ids_after_an_anonymous_card_changes() {
    let f = Fixture::new();
    let song = f.source.join("song.mp4");
    let other = f.source.join("other.mp4");
    fs::write(&song, b"original").unwrap();
    fs::write(&other, b"other").unwrap();
    let paths: &[&Path] = &[&f.source, &song, &other];
    let probe = Counter::default();
    let (root, old_id) = with_test_mount(paths, FAT, 0, 19, 10, || {
        let mut lib = f.library(&[&f.source]);
        f.scan(&mut lib, &probe).unwrap();
        (lib.ids().remove(0), song_id(&mut lib))
    });
    // Keep the old inode allocated. Only this file's identity changes.
    fs::rename(&other, f.base.join("old.mp4")).unwrap();
    fs::write(&other, b"replacement").unwrap();
    with_test_mount(paths, FAT, 0, 19, 10, || {
        let mut lib = Library::load(&f.dir).unwrap();
        assert_eq!(f.scan(&mut lib, &probe), Err(Reason::SourceChanged));
        let (mut chosen, id) = reselect(&f, lib, &f.source).unwrap();
        assert_eq!(id, root);
        f.drain(&mut chosen, &probe, Duration::ZERO, || Ok(()))
            .unwrap();
        assert_ne!(first(&mut chosen, "song")["file_id"], old_id);
        assert_eq!(probe.calls(), 4);
    });
}

#[test]
fn reselecting_one_folder_only_rebinds_that_folder_on_the_same_card() {
    let f = Fixture::new();
    let one = f.source.join("one");
    let two = f.source.join("two");
    fs::create_dir(&one).unwrap();
    fs::create_dir(&two).unwrap();
    let song = one.join("song.mp4");
    fs::write(&song, b"original").unwrap();
    let paths: &[&Path] = &[&f.source, &one, &two, &song];
    let (old, id) = with_test_mount(paths, FAT, 321, 19, 10, || {
        let mut lib = f.library(&[&one, &two]);
        f.scan(&mut lib, &Counter::default()).unwrap();
        let id = song_id(&mut lib);
        (lib.registry, id)
    });
    with_test_mount(paths, FAT, 321, 22, 100, || {
        let lib = Library::load(&f.dir).unwrap();
        let (mut selected, chosen) = reselect(&f, lib, &two).unwrap();
        assert_eq!(chosen, old.roots[1].root_id);
        f.drain(
            &mut selected,
            &Counter::default(),
            Duration::ZERO,
            || Ok(()),
        )
        .unwrap();
        let saved = storage::load(&f.dir).unwrap();
        assert_eq!(saved.roots.len(), 2);
        assert!(saved.roots[0] == old.roots[0]);
        let index = storage::load_index(&f.dir, &saved.roots[0]).unwrap();
        assert_eq!(index.values().next().unwrap().file_id, id);
        assert_eq!(saved.roots[1].root_id, chosen);
        assert!(saved.roots[1].grant != old.roots[1].grant);
        assert_eq!(saved.roots[1].grant.path.0, two);
    });
}

#[test]
fn a_deferred_upgrade_does_not_inherit_the_picker_authority() {
    let f = Fixture::new();
    let one = f.source.join("one");
    let two = f.source.join("two");
    fs::create_dir(&one).unwrap();
    fs::create_dir(&two).unwrap();
    let paths: &[&Path] = &[&f.source, &one, &two];
    with_test_mount(paths, FAT, 321, 19, 10, || {
        let lib = f.library(&[&one, &two]);
        let ids = lib.ids();
        let (mut lib, chosen) = reselect(&f, lib, &one).unwrap();
        assert_eq!(chosen, ids[0]);
        lib.schedule(&ids[1..], &id().unwrap()).unwrap();
        let first = lib.next().unwrap();
        assert_eq!(first.root_id, chosen);
        assert!(first.reselected && first.defer_upgrades);
        let batch = scan::Batch {
            changes: vec![scan::Change::DeferUpgrades],
        };
        lib.merge(&first, batch).unwrap();
        lib.finish(&first, Ok(())).unwrap();
        let other = lib.next().unwrap();
        assert_eq!(other.root_id, ids[1]);
        assert!(!other.reselected);
        lib.finish(&other, Ok(())).unwrap();
        let upgrade = lib.next().unwrap();
        assert_eq!(upgrade.root_id, chosen);
        assert!(!upgrade.reselected);
    });
}
