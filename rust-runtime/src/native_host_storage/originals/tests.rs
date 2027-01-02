// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Real files, moved the way a user would while the Host is closed.
use super::*;
use crate::native_host::local_video::register_sources;
use upgrade::Fixture;

const VIDEO: &[u8] = b"synthetic original video";

struct Closed {
    library: Fixture,
    state: AppStateSeed,
    folder: PathBuf,
    single: PathBuf,
}

impl Closed {
    /// An enabled library with a folder and a single file, not running.
    fn new() -> Self {
        let library = Fixture::new();
        let state = library.seed(3);
        let (mut db, _) = NativeHostStorage::open(&library.dir()).unwrap();
        db.enable_local_videos(&state).unwrap();
        drop(db);
        let base = library.dir().parent().unwrap().canonicalize().unwrap();
        // Selections keep the ordinary drive form.
        let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
        let folder = base.join("练歌 🎤");
        fs::create_dir_all(folder.join("inner")).unwrap();
        fs::write(folder.join("inner/a - song.mp4"), VIDEO).unwrap();
        let single = base.join("single.mp4");
        fs::write(&single, VIDEO).unwrap();
        register_sources(&library.dir(), &[&folder, &single]);
        Self {
            library,
            state,
            folder,
            single,
        }
    }

    fn dir(&self) -> PathBuf {
        self.library.dir()
    }

    fn open(&self) -> (NativeHostStorage, AppStateSeed) {
        let (db, state) = NativeHostStorage::open(&self.dir()).unwrap();
        (db, state.unwrap())
    }

    /// An interrupted copy of either kind, as its writer leaves it.
    fn staging(&self, local: bool) -> (PathBuf, PathBuf) {
        let hash = "a".repeat(64);
        let (name, marker) = if local {
            let name = format!("pre-local-v3-{hash}-{hash}");
            let marker = format!("local-upgrade-1 {name} staging");
            (name, marker)
        } else {
            let name = format!("pre-stats-v3-{hash}-{hash}");
            let marker = format!("stats-upgrade-3 {name} 7 staging 0");
            (name, marker)
        };
        let copies = self.dir().join(COPIES);
        let stage = copies.join(format!(".{name}.staging"));
        fs::create_dir_all(stage.join("host-records")).unwrap();
        fs::write(stage.join(CHECKPOINT_FILE), b"{").unwrap();
        let owner = copies.join(format!(".{name}.owner"));
        fs::write(&owner, marker).unwrap();
        (stage, owner)
    }

    fn damage_table(&self) {
        for name in ["local-videos.json", "local-videos.previous.json"] {
            fs::write(self.dir().join(name), b"{torn").unwrap();
        }
    }
}

fn deferred(db: &NativeHostStorage) -> bool {
    db.health()
        .is_some_and(|health| health["rollback_cleanup_deferred"] == true)
}

#[test]
fn staging_that_received_an_original_is_kept_until_it_is_moved_out() {
    for local in [false, true] {
        for what in ["folder", "subfolder", "video", "single"] {
            let closed = Closed::new();
            let (stage, owner) = closed.staging(local);
            let (other, other_owner) = closed.staging(!local);
            let from = match what {
                "folder" => closed.folder.clone(),
                "subfolder" => closed.folder.join("inner"),
                "video" => closed.folder.join("inner/a - song.mp4"),
                _ => closed.single.clone(),
            };
            let to = stage.join("host-records").join(from.file_name().unwrap());
            fs::rename(&from, &to).unwrap();
            let before = tree::data_tree(&stage, None, false).unwrap();
            for _ in 0..2 {
                let (db, state) = closed.open();
                assert_eq!(state, closed.state);
                assert!(deferred(&db));
                assert_eq!(tree::data_tree(&stage, None, false).unwrap(), before);
                assert!(owner.exists());
                // One occupied target does not stop the cleanup of another.
                assert!(!other.exists() && !other_owner.exists());
            }
            fs::rename(&to, &from).unwrap();
            let (db, _) = closed.open();
            assert!(!deferred(&db));
            assert!(!stage.exists() && !owner.exists());
            assert!(from.exists());
        }
    }
}

#[test]
fn occupied_pending_names_are_neither_cleared_nor_truncated_by_saves() {
    for damaged in [false, true] {
        for name in ["host-state.pending", "host-records/record.pending"] {
            let closed = Closed::new();
            let target = closed.dir().join(name);
            fs::rename(&closed.single, &target).unwrap();
            if damaged {
                closed.damage_table();
            }
            let (mut db, mut state) = closed.open();
            assert!(deferred(&db));
            state.updated_at += 1.0;
            state.session_users.push("Bob".into());
            state.session_played[0].title = "Changed".into();
            db.save(state.clone()).unwrap();
            drop(db);
            assert_eq!(fs::read(&target).unwrap(), VIDEO);
            let (db, saved) = closed.open();
            assert_eq!(saved, state);
            drop(db);
            assert_eq!(fs::read(&target).unwrap(), VIDEO);
            // Nothing is left under the temporary names either.
            for dir in [closed.dir(), closed.dir().join("host-records")] {
                assert!(fs::read_dir(dir).unwrap().all(|e| {
                    let path = e.unwrap().path();
                    path == target || path.extension().is_none_or(|e| e != "pending")
                }));
            }
        }
    }
}

#[test]
fn previous_registry_still_identifies_the_original_and_allows_unrelated_cleanup() {
    let closed = Closed::new();
    let (stage, owner) = closed.staging(true);
    let (other, other_owner) = closed.staging(false);
    let moved = stage.join("host-records/moved.data");
    fs::rename(closed.folder.join("inner/a - song.mp4"), &moved).unwrap();
    fs::write(closed.dir().join("local-videos.json"), b"{torn").unwrap();
    assert_eq!(original_at(&closed.dir(), &stage), Some(true));
    assert_eq!(original_at(&closed.dir(), &other), Some(false));
    let (db, state) = closed.open();
    assert_eq!(state, closed.state);
    assert!(deferred(&db) && owner.exists());
    assert_eq!(fs::read(&moved).unwrap(), VIDEO);
    assert!(!other.exists() && !other_owner.exists());
}

#[test]
fn a_damaged_private_table_keeps_what_it_cannot_check_and_opens_the_library() {
    let closed = Closed::new();
    let (stage, owner) = closed.staging(false);
    let to = stage.join("moved.mp4");
    fs::rename(&closed.single, &to).unwrap();
    closed.damage_table();
    let (mut db, mut state) = closed.open();
    assert_eq!(state, closed.state);
    assert!(deferred(&db));
    state.updated_at += 1.0;
    db.save(state).unwrap();
    assert_eq!(fs::read(&to).unwrap(), VIDEO);
    assert!(owner.exists());
}

#[test]
fn an_original_under_the_journal_name_is_not_a_journal() {
    for damaged in [false, true] {
        let closed = Closed::new();
        let journal = closed.dir().join("host-state.upgrade");
        // Longer than any marker, for the case without a readable table.
        let bytes = VIDEO.repeat(100);
        fs::write(&closed.single, &bytes).unwrap();
        fs::rename(&closed.single, &journal).unwrap();
        if damaged {
            closed.damage_table();
        }
        for mode in [Mode::Stored, Mode::Upgrade(None)] {
            let (db, state) = NativeHostStorage::open_mode(&closed.dir(), mode).unwrap();
            assert_eq!(state.unwrap(), closed.state);
            assert!(deferred(&db));
            assert_eq!(db.stored_version, Some(6));
            assert_eq!(db.upgrade_failure().is_some(), mode != Mode::Stored);
            drop(db);
            assert_eq!(fs::read(&journal).unwrap(), bytes);
        }
        // A real one is still finished, with or without the table, even if it
        // has the number of a deleted video. Writing in place keeps that number.
        fs::write(&journal, b"pre-stats-v6-torn").unwrap();
        let (db, _) = closed.open();
        assert_eq!(db.stored_version, Some(6));
        assert!(!journal.exists());
    }
}

#[test]
fn an_occupied_pending_name_postpones_the_statistics_upgrade() {
    let closed = Closed::new();
    let target = closed.dir().join("host-state.pending");
    fs::rename(&closed.single, &target).unwrap();
    let open = || NativeHostStorage::open_mode(&closed.dir(), Mode::Upgrade(None)).unwrap();
    let (db, _) = open();
    assert_eq!(db.stored_version, Some(6));
    assert!(db.upgrade_failure().is_some());
    drop(db);
    assert_eq!(fs::read(&target).unwrap(), VIDEO);
    fs::rename(&target, &closed.single).unwrap();
    let (db, _) = open();
    assert_eq!(db.stored_version, Some(8));
}

#[test]
fn an_expired_copy_stays_while_it_holds_an_alias_of_an_original() {
    for aliased in [true, false] {
        let closed = Closed::new();
        let open = || NativeHostStorage::open_mode(&closed.dir(), Mode::Upgrade(None)).unwrap();
        drop(open());
        let copy = fs::read_dir(closed.dir().join(COPIES))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                name.starts_with("pre-stats-v6-")
            })
            .unwrap();
        if aliased {
            let link = closed.single.with_file_name("alias.mp4");
            fs::hard_link(copy.join(CHECKPOINT_FILE), &link).unwrap();
            register_sources(&closed.dir(), &[&link]);
        }
        let (db, _) = open();
        db.expire_copies(unix_seconds() + 31 * 24 * 60 * 60);
        assert_eq!(copy.exists(), aliased);
        assert_eq!(deferred(&db), aliased);
    }
}

#[test]
fn a_library_without_sources_cleans_as_before() {
    let closed = Closed::new();
    let (stage, owner) = closed.staging(true);
    for name in ["local-videos.json", "local-videos.previous.json"] {
        fs::remove_file(closed.dir().join(name)).unwrap();
    }
    for name in [MANIFEST_PENDING, "host-records/record.pending"] {
        fs::write(closed.dir().join(name), b"{").unwrap();
    }
    let (db, _) = closed.open();
    assert!(db.health().is_none());
    assert!(!stage.exists() && !owner.exists());
    assert!(!closed.dir().join(MANIFEST_PENDING).exists());
    assert!(!closed.dir().join("host-records/record.pending").exists());
}
