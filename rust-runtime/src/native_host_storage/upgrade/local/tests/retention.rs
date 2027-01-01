// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

fn names(c: &Checkpoint) -> BTreeSet<String> {
    c.records.values().flatten().cloned().collect()
}

fn pieces(dir: &Fixture) -> BTreeSet<String> {
    fs::read_dir(dir.dir().join("host-records"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|s| s.ends_with(".part"))
        .collect()
}

#[test]
fn a_thousand_queue_saves_per_format_keep_exactly_live_and_backup_pieces() {
    for version in 3..=5 {
        let dir = Fixture::new();
        let mut seed = populated(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        let target = db.enable_local_videos(&seed).unwrap();
        // Keep both an independent permanent copy and a rollback manifest
        // that still requires pieces from the live directory.
        let protected = seed.clone();
        let original = dir.bytes();
        let backup = dir.manifest();
        db.preserve_checkpoint(target, &original).unwrap();
        let path = dir.dir().join(format!("host-state.v{target}.backup.json"));
        let copies = tree::data_tree(&dir.copies(), None, false).unwrap();
        let mut constant = None;
        // First establish a queue disjoint from the backup's two records.
        for i in 0..=1000 {
            seed.current_item = Some(song(&format!("now-{i:04}")));
            seed.playlist = vec![song(&format!("a-{i:04}")), song(&format!("b-{i:04}"))];
            if i % 2 == 0 {
                seed.playlist.reverse();
            }
            db.save(seed.clone()).unwrap();
            let live = dir.manifest();
            assert_eq!(live.schema_version, target);
            for key in ["current_item", "playlist"] {
                assert_eq!(live.records[key].len(), 1);
            }
            let mut wanted = names(&backup);
            wanted.extend(names(&live));
            let actual = pieces(&dir);
            assert_eq!(actual, wanted, "v{target}, save {i}");
            assert_eq!(actual.len(), *constant.get_or_insert(actual.len()));
        }
        eprintln!(
            "v{target}: {} live + pinned files throughout 1000 queue changes",
            constant.unwrap()
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        let (saved, _) =
            NativeHostStorage::read_manifest(&dir.dir(), &path, &mut Default::default())
                .unwrap()
                .unwrap();
        assert_eq!(saved.state, protected);
        assert_eq!(tree::data_tree(&dir.copies(), None, false).unwrap(), copies);
        db.verify_all().unwrap();
        drop(db);
        let (_, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(loaded, Some(seed));
        assert_eq!(pieces(&dir).len(), constant.unwrap());
        assert_eq!(tree::data_tree(&dir.copies(), None, false).unwrap(), copies);
    }
}

#[test]
fn statistics_rotation_and_expiration_leave_the_permanent_inventory_unchanged() {
    for version in [3, 4] {
        let dir = Fixture::new();
        let mut seed = populated(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        let old = dir.archive();
        let local = db.enable_local_videos(&seed).unwrap();
        let path = permanent(&dir);
        let copies = tree::data_tree(&dir.copies(), None, false).unwrap();
        let mut statistics = Vec::new();
        for volume in 45..48 {
            seed.player_settings.volume_percent = volume;
            db.save(seed.clone()).unwrap();
            let (checkpoint, bytes) = NativeHostStorage::read_checkpoint(&dir.dir())
                .unwrap()
                .unwrap();
            let backup = db.backup_before_upgrade(&checkpoint, &bytes).unwrap();
            assert!(backup.name.starts_with(&format!("pre-stats-v{local}-")));
            statistics.push(dir.copies().join(backup.name));
        }
        assert_eq!(db.published_copies().unwrap().len(), 3);
        // Completing the last upgrade performs normal cold-start retirement.
        drop(db);
        let (db, loaded) = NativeHostStorage::open_mode(&dir.dir(), Mode::Upgrade(None)).unwrap();
        assert_eq!(dir.manifest().schema_version, 8);
        let mut loaded = loaded.unwrap();
        assert!(loaded.stats_v2.take().is_some());
        assert_eq!(loaded, seed);
        assert!(!statistics[0].exists());
        assert!(statistics[1..].iter().all(|p| p.is_dir()));
        let live = db.published_copies().unwrap();
        assert_eq!(live.len(), 2);
        assert!(live.iter().all(|c| c.since > 0 && verified_copy(c)));
        assert_eq!(tree::data_tree(&path, None, false).unwrap(), old);
        db.expire_copies(unix_seconds() + KEEP_SECONDS + 1);
        assert!(db.published_copies().unwrap().is_empty());
        assert!(statistics.iter().all(|p| !p.exists()));
        assert_eq!(tree::data_tree(&dir.copies(), None, false).unwrap(), copies);
    }
}

#[test]
fn a_damaged_journal_can_only_restore_an_untimed_statistics_copy() {
    for version in [3, 4] {
        let dir = Fixture::new();
        let mut seed = populated(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        let target = db.enable_local_videos(&seed).unwrap();
        let permanent_tree = tree::data_tree(&dir.copies(), None, false).unwrap();
        let local_name = permanent(&dir).file_name().unwrap().to_owned();
        seed.playlist.swap(0, 1);
        db.save(seed.clone()).unwrap();
        let (checkpoint, bytes) = NativeHostStorage::read_checkpoint(&dir.dir())
            .unwrap()
            .unwrap();
        drop(db);
        let journal = dir.dir().join(JOURNAL);
        let manifest = dir.dir().join(CHECKPOINT_FILE);
        for invalid in ["torn", local_name.to_str().unwrap()] {
            fs::write(&journal, invalid).unwrap();
            fs::write(&manifest, b"torn").unwrap();
            let before = tree::data_tree(&dir.dir(), None, true).unwrap();
            assert!(NativeHostStorage::open(&dir.dir()).is_err());
            assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);
        }
        fs::write(&manifest, &bytes).unwrap();
        fs::remove_file(&journal).unwrap();
        let (db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.backup_before_upgrade(&checkpoint, &bytes).unwrap();
        assert_eq!(db.published_copies().unwrap()[0].since, 0);
        drop(db);
        fs::write(&journal, b"torn").unwrap();
        fs::remove_file(&manifest).unwrap();
        let (db, got) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(got, Some(seed));
        assert_eq!(dir.manifest().schema_version, target);
        assert_eq!(dir.bytes(), bytes);
        assert!(!journal.exists());
        db.expire_copies(unix_seconds() + KEEP_SECONDS + 1);
        assert_eq!(
            tree::data_tree(&dir.copies(), None, false).unwrap(),
            permanent_tree
        );
    }
}
