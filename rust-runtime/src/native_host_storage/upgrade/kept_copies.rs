// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Where the copy from before the upgrade lies, what is in it and how long.
use super::*;

const DAY: u64 = 24 * 60 * 60;

fn files(root: &Path) -> BTreeSet<PathBuf> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeSet<PathBuf>) {
        for entry in fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(path.strip_prefix(root).unwrap().into());
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(root, root, &mut out);
    out
}

fn upgrade(dir: &Fixture) -> AppStateSeed {
    let (mut db, mut state) = dir.open();
    state.stats_v2.get_or_insert_default();
    db.save(state.clone()).unwrap();
    state
}

/// A junction needs no privilege on Windows.
fn link_directory(target: &Path, link: &Path) {
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .args([link, target])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn a_copy_holds_the_checkpoint_alone_and_stays_inside_the_library() {
    let dir = Fixture::new();
    dir.seed(4);
    let root = dir.dir();
    let original = dir.bytes();
    let mut expected: BTreeSet<PathBuf> = dir
        .manifest()
        .records
        .into_values()
        .flatten()
        .map(|name| Path::new("host-records").join(name))
        .collect();
    expected.insert(CHECKPOINT_FILE.into());

    // What a phone or a desktop keeps in the same directory.
    fs::write(root.join("BBDown.data"), b"synthetic login").unwrap();
    fs::write(root.join("native-preferences.json"), b"{}").unwrap();
    fs::create_dir_all(root.join("media")).unwrap();
    let media = File::create(root.join("media/song.m4s")).unwrap();
    #[cfg(windows)]
    mark_sparse(&media);
    media.set_len(1 << 34).unwrap();
    let old = b"no longer named by the checkpoint";
    let old = format!("host-records/{:x}.part", Sha256::digest(old));
    fs::write(root.join(&old), b"no longer named by the checkpoint").unwrap();
    let outside = dir.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"untouched").unwrap();
    link_directory(&outside, &root.join("app_webview"));

    // Any amount of media is no reason to ask for that much space.
    let (db, _) = NativeHostStorage::open(&root).unwrap();
    let (c, bytes) = NativeHostStorage::read_checkpoint(&root).unwrap().unwrap();
    db.backup_with_space(&c, &bytes, 64 * 1024 * 1024).unwrap();
    drop(db);
    upgrade(&dir);
    assert_eq!(files(&dir.backup()), expected);
    assert_eq!(
        fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap(),
        original
    );
    let mut beside: Vec<_> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    beside.sort();
    assert_eq!(beside, ["data", "outside"]);
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"untouched");
}

#[cfg(unix)]
#[test]
fn an_upgrade_needs_no_rights_above_the_library() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Fixture::new();
    dir.seed(4);
    let normal = fs::metadata(&dir.0).unwrap().permissions();
    fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o555)).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        upgrade(&dir);
        drop(dir.open());
    }));
    fs::set_permissions(&dir.0, normal).unwrap();
    result.unwrap();
    assert_eq!(dir.manifest().schema_version, 5);
    assert!(dir.backup().is_dir());
}

#[test]
fn a_copy_ends_thirty_days_after_the_upgraded_library_was_opened() {
    let dir = Fixture::new();
    dir.seed(4);
    let since = || owned_copies(&dir.copies()).unwrap()[0].since;
    // An upgrade that did not succeed leaves its copy for no longer.
    let (db, _) = dir.open();
    let unused = since();
    assert_ne!(unused, 0);
    db.expire_copies(unused + 30 * DAY);
    assert!(!dir.copies().exists());
    drop(db);

    let start = unix_seconds();
    let state = upgrade(&dir);
    let (db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    let opened = since();
    assert!((start..=unix_seconds()).contains(&opened));
    db.expire_copies(opened + 30 * DAY - 1);
    assert!(dir.backup().is_dir());
    assert_eq!(since(), opened, "Later openings do not start it again");
    // A clock that was ahead must not keep the copy for years.
    db.expire_copies(opened - DAY);
    assert_eq!(since(), opened - DAY);
    db.expire_copies(opened + 29 * DAY);
    assert!(!dir.copies().exists(), "Nothing of it is left");
    drop(db);
    assert_eq!(
        NativeHostStorage::open(&dir.dir()).unwrap().1,
        Some(state),
        "The library does not depend on it"
    );
}

#[test]
fn a_moved_library_still_loses_its_old_copy_but_never_one_in_use() {
    for used in ["", "edited", "opened", "media"] {
        let dir = Fixture::new();
        dir.seed(4);
        upgrade(&dir);
        drop(dir.open());
        let moved = dir.0.join("moved");
        fs::create_dir(&moved).unwrap();
        tree::data_tree(&dir.dir(), Some(&moved), true).unwrap();
        let copies = owned_copies(&moved.join(COPIES)).unwrap();
        let copy = &copies[0];
        // Copying gave its files other times.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        File::options()
            .write(true)
            .open(copy.path.join(CHECKPOINT_FILE))
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(!copy.matches_metadata());
        match used {
            "edited" => overwrite_preserving_stamp(&small_piece(&copy.path), b"{}"),
            "opened" => {
                let (mut old, seed) = NativeHostStorage::open(&copy.path).unwrap();
                let mut seed = seed.unwrap();
                seed.player_settings.volume_percent = 12;
                old.save(seed).unwrap();
            }
            "media" => {
                fs::create_dir(copy.path.join("cache")).unwrap();
                fs::write(copy.path.join("cache/song"), b"downloaded there").unwrap();
            }
            _ => (),
        }
        let before = tree::data_tree(&copy.path, None, true).unwrap();
        let (db, _) = NativeHostStorage::open(&moved).unwrap();
        db.expire_copies(copy.since + 31 * DAY);
        assert_eq!(copy.path.exists(), !used.is_empty(), "{used}");
        if !used.is_empty() {
            assert_eq!(tree::data_tree(&copy.path, None, true).unwrap(), before);
            assert!(db.integrity.changed_copy.get());
        }
    }
}

#[test]
fn something_else_in_its_place_stops_the_upgrade_but_not_the_host() {
    for kind in ["file", "link"] {
        for upgraded in [false, true] {
            let dir = Fixture::new();
            dir.seed(4);
            if upgraded {
                upgrade(&dir);
                fs::remove_dir_all(dir.copies()).unwrap();
            }
            let outside = dir.0.join("outside");
            fs::create_dir(&outside).unwrap();
            match kind {
                "file" => fs::write(dir.copies(), b"mine").unwrap(),
                _ => link_directory(&outside, &dir.copies()),
            }
            let before = dir.bytes();
            assert_eq!(
                NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).is_ok(),
                upgraded,
                "{kind}"
            );
            let (db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
            db.expire_copies(1000 * DAY);
            assert_eq!(dir.bytes(), before);
            assert!(fs::symlink_metadata(dir.copies()).is_ok());
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        }
    }
}
