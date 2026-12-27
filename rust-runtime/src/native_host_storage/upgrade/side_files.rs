// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! First-open guarantees. No test retries an unsuccessful upgrade.
use super::*;

#[cfg(windows)]
pub(super) fn exclusive(path: &Path) -> File {
    use std::os::windows::fs::OpenOptionsExt;
    File::options().read(true).share_mode(0).open(path).unwrap()
}

#[test]
fn busy_interrupted_stage_defers_cleanup_without_blocking_upgrade_or_cold_open() {
    for cold in [false, true] {
        let dir = Fixture::new();
        let mut state = dir.seed(4);
        let original = dir.bytes();
        // Reserve the exact name the upgrade would normally use.
        let digest = dir.archive();
        let mut name = format!(
            "pre-stats-v4-{:x}-{:x}",
            Sha256::digest(&original),
            Sha256::digest(digest)
        );
        if cold {
            state.stats_v2 = Some(Default::default());
            dir.open().0.save(state.clone()).unwrap();
            name.push_str(&format!("-{}", "a".repeat(32)));
        }
        let owner = dir.copies().join(format!(".{name}.owner"));
        let marker = format!("{MARKER} {name} 2 staging 0");
        fs::create_dir_all(dir.copies()).unwrap();
        fs::write(&owner, &marker).unwrap();
        let stage = dir.copies().join(format!(".{name}.staging"));
        let records = stage.join("host-records");
        fs::create_dir_all(&records).unwrap();
        let part = records.join("unfinished");
        fs::write(&part, b"incomplete").unwrap();
        #[cfg(windows)]
        let held = exclusive(&part);
        // Elsewhere an open file can be removed. Something that is not a
        // directory in its place is not removed either.
        #[cfg(not(windows))]
        {
            fs::remove_dir_all(&stage).unwrap();
            fs::write(&stage, b"not a directory").unwrap();
        }
        let entries = || {
            fs::read_dir(dir.copies())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect::<std::collections::BTreeSet<_>>()
        };
        let mut first = None;
        for _ in 0..10 {
            let (db, loaded) = dir.open();
            assert_eq!(loaded, state);
            #[cfg(feature = "native-host")]
            assert_eq!(db.health().unwrap()["rollback_cleanup_deferred"], true);
            let published = db.published_copies().unwrap();
            assert_eq!(published.len(), 1);
            assert!(published[0].matches_metadata());
            let (_, bytes) = NativeHostStorage::read_checkpoint(&published[0].path)
                .unwrap()
                .unwrap();
            assert_eq!(bytes, original);
            drop(db);
            assert_eq!(fs::read_to_string(&owner).unwrap(), marker);
            assert!(stage.exists());
            assert!(!dir.copies().join(&name).exists());
            let current = entries();
            assert_eq!(first.get_or_insert_with(|| current.clone()), &current);
        }
        #[cfg(windows)]
        drop(held);
        #[cfg(not(windows))]
        fs::remove_file(&stage).unwrap();
        let (db, loaded) = dir.open();
        assert_eq!(loaded, state);
        #[cfg(feature = "native-host")]
        assert!(db.health().is_none());
        drop(db);
        assert!(!stage.exists() && !owner.exists());
        assert_eq!(owned_copies(&dir.copies()).unwrap().len(), 1);
    }
}

fn obstruct(path: &Path, kind: &str) -> Option<File> {
    match kind {
        "empty" => fs::write(path, []).unwrap(),
        "invalid" => fs::write(path, [0xff, 0xfe]).unwrap(),
        "large" => {
            let file = File::create(path).unwrap();
            #[cfg(windows)]
            mark_sparse(&file);
            file.set_len(MAX_CHECKPOINT_BYTES + 1).unwrap();
        }
        "directory" => {
            if path.is_file() {
                fs::remove_file(path).unwrap();
            }
            fs::create_dir(path).unwrap();
            fs::write(path.join("keep"), b"untouched").unwrap();
        }
        #[cfg(windows)]
        "locked" => {
            if !path.exists() {
                fs::write(path, b"busy").unwrap();
            }
            return Some(exclusive(path));
        }
        _ => unreachable!(),
    }
    None
}

const DAMAGE: &[&str] = &[
    "empty",
    "invalid",
    "large",
    "directory",
    #[cfg(windows)]
    "locked",
];

fn unchanged(path: &Path, kind: &str) {
    match kind {
        "directory" => assert_eq!(fs::read(path.join("keep")).unwrap(), b"untouched"),
        "large" => assert_eq!(fs::metadata(path).unwrap().len(), MAX_CHECKPOINT_BYTES + 1),
        "empty" => assert_eq!(fs::metadata(path).unwrap().len(), 0),
        "invalid" => assert_eq!(fs::read(path).unwrap(), [0xff, 0xfe]),
        "locked" => assert_eq!(fs::read(path).unwrap(), b"busy"),
        _ => unreachable!(),
    }
}

#[test]
fn bad_owner_is_reported_but_never_claimed() {
    for &kind in DAMAGE {
        let dir = Fixture::new();
        dir.seed(4);
        drop(dir.open());
        let original = dir.backup();
        let owner = dir.copies().join(format!(
            ".{}.owner",
            original.file_name().unwrap().to_string_lossy()
        ));
        let before = fs::read(&owner).unwrap();
        let held = obstruct(&owner, kind);
        let (db, _) = dir.open();
        #[cfg(feature = "native-host")]
        assert_eq!(
            db.health().unwrap()["unreadable_rollback_owner"],
            true,
            "{kind}"
        );
        drop(db);
        drop(held);
        if kind == "locked" {
            assert_eq!(fs::read(&owner).unwrap(), before);
        } else {
            unchanged(&owner, kind);
        }
        assert!(original.exists());
        assert_eq!(
            fs::read_dir(dir.copies())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("pre-stats-"))
                .count(),
            2
        );
    }
}

#[test]
fn invalid_automatic_index_never_evicts_and_rebuilds_at_first_upgrade() {
    for version in [1, 2] {
        for damaged in [b"[".as_slice(), b"", b"[\"../fake\"]", &[0xff]] {
            let dir = Fixture::new();
            let seed = dir.seed(version);
            let main = dir.bytes();
            let base = dir.dir().join(format!("host-state.v{version}.backup.json"));
            fs::write(&base, b"previous").unwrap();
            let old = dir.dir().join(format!(
                "host-state.v{version}.{:x}.backup.json",
                Sha256::digest(b"older")
            ));
            fs::write(&old, b"older").unwrap();
            let index = dir
                .dir()
                .join(format!("host-state.v{version}.automatic.json"));
            fs::write(&index, damaged).unwrap();
            let (db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
            assert_eq!(loaded, Some(seed));
            assert_eq!(dir.bytes(), main);
            assert_eq!(fs::read(old).unwrap(), b"older");
            assert_eq!(fs::read(base).unwrap(), b"previous");
            let digest = format!("{:x}", Sha256::digest(&main));
            assert_eq!(
                fs::read(
                    dir.dir()
                        .join(format!("host-state.v{version}.{digest}.backup.json"))
                )
                .unwrap(),
                main
            );
            assert_eq!(
                serde_json::from_slice::<Vec<String>>(&fs::read(index).unwrap()).unwrap(),
                [digest]
            );
            #[cfg(feature = "native-host")]
            assert_eq!(db.health().unwrap()["unreadable_rollback_index"], true);
            drop(db);
        }
    }
}

#[test]
fn product_preserves_obstructed_names_and_verifies_an_alternate_backup() {
    for version in [1, 2] {
        for suffix in ["canonical", "digest", "pending"] {
            for &kind in DAMAGE {
                let dir = Fixture::new();
                let seed = dir.seed(version);
                let main = dir.bytes();
                let root = dir.dir();
                let canonical = root.join(format!("host-state.v{version}.backup.json"));
                let blocked = match suffix {
                    "canonical" => canonical.clone(),
                    "digest" => {
                        fs::write(&canonical, b"earlier").unwrap();
                        root.join(format!(
                            "host-state.v{version}.{:x}.backup.json",
                            Sha256::digest(&main)
                        ))
                    }
                    _ => root.join(format!("host-state.v{version}.backup.pending")),
                };
                let held = obstruct(&blocked, kind);
                for _ in 0..2 {
                    let (_, loaded) = NativeHostStorage::open(&root).unwrap();
                    assert_eq!(loaded, Some(seed.clone()));
                    assert_eq!(dir.bytes(), main);
                    let count = fs::read_dir(&root)
                        .unwrap()
                        .flatten()
                        .filter(|e| {
                            let name = e.file_name();
                            let s = name.to_string_lossy();
                            s.starts_with("host-state.v")
                                && s.ends_with(".backup.json")
                                && e.path() != blocked
                                && fs::read(e.path()).is_ok_and(|b| b == main)
                        })
                        .count();
                    assert_eq!(count, 1, "v{version} {suffix} {kind}");
                }
                drop(held);
                unchanged(&blocked, kind);
            }
        }
    }
}

#[test]
fn mandatory_backup_corruption_still_aborts_before_main_manifest_changes() {
    let dir = Fixture::new();
    let seed = dir.seed(3);
    let main = dir.bytes();
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    db.fault = Some(Fault::CorruptBackup);
    let err = db.preserve_checkpoint(3, &main).unwrap_err();
    assert_eq!(err.kind, "native_storage_invalid");
    assert_eq!(dir.bytes(), main);
    assert_eq!(db.load().unwrap(), Some(seed));
    assert!(!dir.dir().join("host-state.v3.automatic.json").exists());
}

#[test]
fn owner_refresh_uses_a_fresh_pending_file() {
    for &kind in DAMAGE {
        let dir = Fixture::new();
        dir.seed(4);
        drop(dir.open());
        let original = dir.backup();
        let pending = dir.copies().join(format!(
            ".{}.pending",
            original.file_name().unwrap().to_string_lossy()
        ));
        let held = obstruct(&pending, kind);
        drop(dir.open());
        let copies = owned_copies(&dir.copies()).unwrap();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].path, original);
        assert_eq!(copies[0].sequence, 2);
        drop(held);
        unchanged(&pending, kind);
    }
}

#[cfg(windows)]
#[test]
fn busy_pending_and_rollback_piece_do_not_block_cold_open_or_mark_changed() {
    let dir = Fixture::new();
    let mut seed = dir.seed(4);
    for v in [31, 32, 33] {
        seed.player_settings.volume_percent = v;
        NativeHostStorage::open(&dir.dir())
            .unwrap()
            .0
            .save(seed.clone())
            .unwrap();
        drop(dir.open());
    }
    let (mut db, mut state) = dir.open();
    state.stats_v2 = Some(Default::default());
    db.save(state.clone()).unwrap();
    drop(db);
    let copies = owned_copies(&dir.copies()).unwrap();
    let oldest = &copies[0].path;
    let marker = dir.copies().join(format!(
        ".{}.owner",
        oldest.file_name().unwrap().to_string_lossy()
    ));
    let saved: Checkpoint =
        serde_json::from_slice(&fs::read(oldest.join(CHECKPOINT_FILE)).unwrap()).unwrap();
    let part = oldest
        .join("host-records")
        .join(&saved.records["history"][0]);
    let held = exclusive(&part);
    // The first of these openings starts the clock of the copies.
    assert_eq!(dir.open().1, state);
    let before = fs::read(&marker).unwrap();
    assert!(!String::from_utf8_lossy(&before).contains("changed"));
    let pending = [
        dir.dir().join("host-state.pending"),
        dir.dir().join("host-records/record.pending"),
    ];
    for path in &pending {
        let busy = obstruct(path, "locked");
        assert_eq!(dir.open().1, state);
        assert_eq!(fs::read(&marker).unwrap(), before);
        assert_eq!(owned_copies(&dir.copies()).unwrap().len(), 3);
        drop(busy);
        unchanged(path, "locked");
    }
    drop(held);
    assert_eq!(dir.open().1, state);
    assert!(!oldest.exists());
    assert_eq!(owned_copies(&dir.copies()).unwrap().len(), 2);
    assert!(pending.iter().all(|p| !p.exists()));
}
