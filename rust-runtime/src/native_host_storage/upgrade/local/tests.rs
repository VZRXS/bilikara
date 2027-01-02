// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use stored_format::song;
mod interruptions;
mod ownership;
mod retention;
mod timing;

fn populated(dir: &Fixture, version: u32) -> AppStateSeed {
    let songs = |s: &mut AppStateSeed| {
        s.current_item = Some(song("now"));
        s.playlist = vec![song("next"), song("later")];
    };
    if version < 5 {
        return dir.seed_with(version, songs);
    }
    let mut seed = dir.seed_v5(70);
    songs(&mut seed);
    NativeHostStorage::open(&dir.dir())
        .unwrap()
        .0
        .save(seed.clone())
        .unwrap();
    seed
}

fn permanent(dir: &Fixture) -> PathBuf {
    let mut copies = local_copies(&dir.copies()).unwrap();
    assert_eq!(copies.len(), 1);
    dir.copies().join(copies.pop().unwrap().name)
}

#[test]
fn an_unsettled_statistics_journal_prevents_activation() {
    let dir = Fixture::new();
    let seed = populated(&dir, 4);
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    fs::write(dir.dir().join(JOURNAL), b"torn").unwrap();
    let before = tree::data_tree(&dir.dir(), None, true).unwrap();
    assert!(matches!(
        db.enable_local_videos(&seed),
        Err(LocalVideoEnableError::UnchangedRetryable(_))
    ));
    assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);
    drop(db);
    let (mut db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
    assert_eq!(loaded.as_ref(), Some(&seed));
    assert!(!dir.dir().join(JOURNAL).exists());
    assert_eq!(db.enable_local_videos(&seed).unwrap(), 7);
}

#[test]
fn a_multi_piece_queue_reuses_the_exact_old_record_bytes() {
    let dir = Fixture::new();
    let seed = dir.seed_with(4, |seed| {
        let mut item = song("current");
        item.title = "a".repeat(RECORD_CHUNK_BYTES);
        seed.current_item = Some(item);
        seed.playlist = (0..3)
            .map(|i| {
                let mut item = song(&format!("waiting-{i}"));
                item.title = "b".repeat(RECORD_CHUNK_BYTES / 2);
                item
            })
            .collect();
    });
    // A semantically identical but non-canonical record and an unreferenced
    // old piece. Neither re-encoding nor copying the whole directory is safe.
    stored_format::rewrite_record(&dir.dir(), "user_sync", |raw| format!(" {raw}\n"));
    let original = dir.manifest();
    let fingerprint = dir.archive();
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    assert_eq!(db.enable_local_videos(&seed).unwrap(), 7);
    let next = dir.manifest();
    for key in ["current_item", "playlist"] {
        assert_eq!(next.records[key].len(), 2);
    }
    assert_eq!(original.records["user_sync"], next.records["user_sync"]);
    assert_eq!(
        tree::data_tree(&permanent(&dir), None, false).unwrap(),
        fingerprint
    );
    assert_eq!(db.load().unwrap(), Some(seed));
}

#[test]
fn a_manual_copy_or_foreign_owner_is_never_adopted_or_removed() {
    for owner in [None, Some("stats-upgrade-3"), Some("local-upgrade-1")] {
        let dir = Fixture::new();
        let seed = populated(&dir, 3);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.fault = Some(Fault::Publish);
        assert!(db.enable_local_videos(&seed).is_err());
        let first = permanent(&dir);
        let name = first.file_name().unwrap().to_str().unwrap();
        let marker = dir.copies().join(format!(".{name}.owner"));
        if let Some(owner) = owner {
            fs::write(&marker, format!("{owner} {name} 1 staging 0")).unwrap();
        } else {
            fs::remove_file(&marker).unwrap();
        }
        let before = tree::data_tree(&first, None, false).unwrap();
        let text = fs::read(&marker).ok();
        assert!(local_copies(&dir.copies()).unwrap().is_empty());
        db.fault = None;
        assert_eq!(db.enable_local_videos(&seed).unwrap(), 6);
        assert_ne!(permanent(&dir), first);
        db.retire_older_copies();
        db.expire_copies(unix_seconds() + KEEP_SECONDS + 1);
        assert!(db.published_copies().unwrap().is_empty());
        assert_eq!(tree::data_tree(&first, None, false).unwrap(), before);
        assert_eq!(fs::read(&marker).ok(), text);
    }
}

#[test]
fn activation_keeps_every_record_and_an_independent_permanent_copy() {
    for version in 3..=5 {
        let dir = Fixture::new();
        let mut seed = populated(&dir, version);
        let (mut db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(loaded.as_ref(), Some(&seed));
        db.save(seed.clone()).unwrap(); // last_state already equals the queue
        let old = dir.manifest();
        let before = dir.bytes();
        let fingerprint = dir.archive();
        let stats = owned_copies(&dir.copies()).unwrap().len();
        let new_version = version + 3;
        assert_eq!(db.enable_local_videos(&seed).unwrap(), new_version);

        let copy = permanent(&dir);
        assert!(
            copy.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&format!("pre-local-v{version}-"))
        );
        assert_eq!(tree::data_tree(&copy, None, false).unwrap(), fingerprint);
        let (backup, bytes) = NativeHostStorage::read_checkpoint(&copy).unwrap().unwrap();
        assert_eq!(bytes, before);
        assert_eq!(backup.state, seed);
        assert_eq!(owned_copies(&dir.copies()).unwrap().len(), stats);
        assert!(!dir.dir().join(JOURNAL).exists());

        let current = dir.manifest();
        assert_eq!(current.schema_version, new_version);
        assert_eq!(current.records.len(), old.records.len() + 2);
        assert!(current.state.current_item.is_none() && current.state.playlist.is_empty());
        for (key, names) in old.records {
            assert_eq!(current.records[&key], names);
        }
        assert_eq!(db.load().unwrap().as_ref(), Some(&seed));
        let unchanged = tree::data_tree(&dir.dir(), None, true).unwrap();
        assert_eq!(db.enable_local_videos(&seed).unwrap(), new_version);
        db.save(seed.clone()).unwrap();
        assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), unchanged);

        seed.current_item = None;
        seed.playlist.clear();
        seed.session_played.clear();
        db.save(seed.clone()).unwrap();
        drop(db);
        let (mut reopened, got) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(got, Some(seed.clone()));
        assert_eq!(reopened.enable_local_videos(&seed).unwrap(), new_version);
        assert_eq!(permanent(&dir), copy);
        assert_eq!(tree::data_tree(&copy, None, false).unwrap(), fingerprint);
    }
}

#[test]
fn new_and_legacy_libraries_get_a_normal_checkpoint_first() {
    let initial = Fixture::new().seed(3);
    for version in 0..=2 {
        let dir = Fixture::new();
        let expected = if version == 0 {
            initial.clone()
        } else {
            populated(&dir, version)
        };
        let before = (version != 0).then(|| dir.bytes());
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(db.enable_local_videos(&initial).unwrap(), 6);
        assert_eq!(db.load().unwrap().as_ref(), Some(&expected));
        let (copy, _) = NativeHostStorage::read_checkpoint(&permanent(&dir))
            .unwrap()
            .unwrap();
        assert_eq!(copy.schema_version, 3);
        assert_eq!(copy.state, expected);
        if let Some(before) = before {
            assert_eq!(
                fs::read(dir.dir().join(format!("host-state.v{version}.backup.json"))).unwrap(),
                before
            );
        }
    }
}

#[test]
fn missing_or_damaged_data_stops_writes_even_when_the_caller_offers_a_seed() {
    for version in [3, 4, 5] {
        for enabled in [false, true] {
            for name in ["manifest", "piece"] {
                let dir = Fixture::new();
                let seed = populated(&dir, version);
                let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
                if enabled {
                    db.enable_local_videos(&seed).unwrap();
                }
                if name == "manifest" {
                    fs::remove_file(dir.dir().join(CHECKPOINT_FILE)).unwrap();
                } else {
                    let part = &dir.manifest().records["session_played"][0];
                    fs::write(dir.dir().join("host-records").join(part), b"torn").unwrap();
                }
                let before = tree::data_tree(&dir.dir(), None, true).unwrap();
                assert!(matches!(
                    db.enable_local_videos(&seed),
                    Err(LocalVideoEnableError::UnchangedBlocked(_))
                ));
                assert!(db.verify_all().is_err());
                assert!(db.save(seed).is_err());
                drop(db);
                if enabled || name == "piece" {
                    assert!(NativeHostStorage::open(&dir.dir()).is_err());
                    #[cfg(feature = "native-host")]
                    assert!(NativeHostStorage::inspect(&dir.dir()).is_err());
                }
                assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);
            }
        }
    }
}
