// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use LocalVideoEnableError::UnchangedRetryable;

#[cfg(feature = "native-host")]
fn check_export(dir: &Fixture, events: &serde_json::Value) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let request = serde_json::from_value(json!({
        "app_home":dir.dir(), "log_dir":dir.dir().join("logs"), "system":{},
        "tools_and_tasks":{}, "cache_policy":{}, "connectivity_override":{},
        "runtime_state":{"diagnostics":events}
    }))
    .unwrap();
    let export = crate::diagnostics::build_diagnostic_artifact(&request).unwrap();
    let bytes = STANDARD
        .decode(&export.files["runtime-state.json"])
        .unwrap();
    let runtime: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        runtime["diagnostics"]["checkpoint_storage"],
        events["checkpoint_storage"]
    );
    assert!(!runtime.to_string().contains("pre-local-v"));
}

#[cfg(feature = "native-host")]
#[test]
fn diagnostics_verify_only_permanent_backup_contents_without_changing_files() {
    for damage in ["manifest", "piece", "owner", "missing", "extra"] {
        let dir = Fixture::new();
        let seed = populated(&dir, 5);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert!(db.local_backup_check().is_none());
        assert!(!db.published_copies().unwrap().is_empty());
        assert_eq!(db.enable_local_videos(&seed).unwrap(), 8);
        drop(db);
        let backup = permanent(&dir);
        let mut app = AppState::default();
        let init = app.initialize_mode(&dir.dir(), seed.clone(), Mode::Stored);
        assert!(init.error().is_none(), "{:?}", init.error());
        let good = app.native_diagnostics();
        assert_eq!(
            good["checkpoint_storage"],
            json!({"local_video_backup_verified":true})
        );
        check_export(&dir, &good);
        let snapshot = app.native_diagnostic_snapshot();
        let name = backup.file_name().unwrap().to_string_lossy();
        let marker = dir.copies().join(format!(".{name}.owner"));
        match damage {
            "manifest" => fs::write(backup.join(CHECKPOINT_FILE), b"torn").unwrap(),
            "piece" => fs::write(small_piece(&backup), b"{}").unwrap(),
            "owner" => fs::write(&marker, b"foreign").unwrap(),
            "missing" => fs::rename(&backup, dir.0.join("moved")).unwrap(),
            "extra" => fs::write(backup.join("extra"), b"extra").unwrap(),
            _ => unreachable!(),
        }
        let before = tree::data_tree(&dir.copies(), None, false).unwrap();
        for events in [snapshot.render(false).0, app.native_diagnostics()] {
            assert_eq!(
                events["checkpoint_storage"],
                json!({"local_video_backup_verified":false})
            );
            check_export(&dir, &events);
        }
        drop(app);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(db.enable_local_videos(&seed).unwrap(), 8);
        assert!(!db.local_backup_check().unwrap().verified());
        assert_eq!(tree::data_tree(&dir.copies(), None, false).unwrap(), before);
    }
}

#[test]
fn a_colliding_file_and_foreign_staging_tree_survive_activation_and_reopen() {
    for collision in ["file", "staging", "foreign-owner"] {
        let dir = Fixture::new();
        let seed = populated(&dir, 3);
        let original = dir.archive();
        let name = format!(
            "pre-local-v3-{:x}-{:x}",
            Sha256::digest(dir.bytes()),
            Sha256::digest(&original)
        );
        let parent = dir.copies();
        fs::create_dir_all(&parent).unwrap();
        let unrelated = parent.join("readme");
        fs::write(&unrelated, b"keep").unwrap();
        let path = parent.join(&name);
        let owner = parent.join(format!(".{name}.owner"));
        let stage = parent.join(format!(".{name}.staging"));
        let foreign = if collision == "file" {
            path.clone()
        } else {
            fs::create_dir(&stage).unwrap();
            if collision == "foreign-owner" {
                fs::write(&owner, format!("stats-upgrade-3 {name} 1 staging 0")).unwrap();
            }
            stage.join("manual")
        };
        fs::write(&foreign, b"untouched").unwrap();
        let old_marker = fs::read(&owner).ok();

        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(db.enable_local_videos(&seed).unwrap(), 6);
        drop(db);
        let (_db, got) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(got, Some(seed));
        let backup = permanent(&dir);
        assert_ne!(backup, path);
        assert_eq!(tree::data_tree(&backup, None, false).unwrap(), original);
        assert_eq!(fs::read(&unrelated).unwrap(), b"keep");
        assert_eq!(fs::read(&foreign).unwrap(), b"untouched");
        assert_eq!(fs::read(&owner).ok(), old_marker);
    }
}

#[test]
fn occupied_backup_directory_name_does_not_replace_a_file_or_fence_the_writer() {
    let dir = Fixture::new();
    let seed = populated(&dir, 4);
    let before = dir.archive();
    fs::write(dir.copies(), b"manual file").unwrap();
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    assert!(matches!(
        db.enable_local_videos(&seed),
        Err(UnchangedRetryable(_))
    ));
    assert_eq!(dir.archive(), before);
    assert_eq!(fs::read(dir.copies()).unwrap(), b"manual file");
    fs::rename(dir.copies(), dir.dir().join("manual")).unwrap();
    assert_eq!(db.enable_local_videos(&seed).unwrap(), 7);
    assert_eq!(
        tree::data_tree(&permanent(&dir), None, false).unwrap(),
        before
    );
}

#[test]
fn only_a_successful_normal_open_cleans_the_interrupted_copy() {
    for damage in ["none", "missing", "torn"] {
        let dir = Fixture::new();
        let seed = populated(&dir, 3);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.fault = Some(Fault::PartialCopy);
        assert!(matches!(
            db.enable_local_videos(&seed),
            Err(UnchangedRetryable(_))
        ));
        drop(db);
        let name = local_copies(&dir.copies()).unwrap().pop().unwrap().name;
        let stage = dir.copies().join(format!(".{name}.staging"));
        let owner = dir.copies().join(format!(".{name}.owner"));
        assert!(stage.join(CHECKPOINT_FILE).is_file());
        assert!(owner.is_file());
        let before = tree::data_tree(&dir.copies(), None, false).unwrap();
        #[cfg(feature = "native-host")]
        {
            drop(NativeHostStorage::open_for_import(&dir.dir()).unwrap());
            assert_eq!(tree::data_tree(&dir.copies(), None, false).unwrap(), before);
        }
        let manifest = dir.dir().join(CHECKPOINT_FILE);
        match damage {
            "missing" => fs::remove_file(manifest).unwrap(),
            "torn" => fs::write(manifest, b"torn").unwrap(),
            _ => {
                let (_db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
                assert_eq!(loaded, Some(seed));
                assert!(!stage.exists());
                assert!(!owner.exists());
                continue;
            }
        }
        assert_eq!(
            NativeHostStorage::open(&dir.dir()).unwrap_err().kind,
            "native_storage_invalid"
        );
        assert_eq!(tree::data_tree(&dir.copies(), None, false).unwrap(), before);
    }
}

#[test]
fn an_enabled_library_recovers_its_only_finalized_stage_or_preserves_the_evidence() {
    for (version, case) in [
        (3, "intact"),
        (4, "intact"),
        (5, "intact"),
        (5, "missing piece"),
        (4, "extra file"),
        (3, "occupied"),
    ] {
        let dir = Fixture::new();
        let mut seed = populated(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(db.enable_local_videos(&seed).unwrap(), version + 3);
        // The active library may have advanced since the backup.
        seed.playlist.reverse();
        db.save(seed.clone()).unwrap();
        drop(db);
        let live = dir.archive();
        let backup = permanent(&dir);
        let name = backup.file_name().unwrap().to_str().unwrap();
        let stage = dir.copies().join(format!(".{name}.staging"));
        let owner = dir.copies().join(format!(".{name}.owner"));
        let marker = fs::read(&owner).unwrap();
        fs::rename(&backup, &stage).unwrap();
        match case {
            "missing piece" => fs::remove_file(small_piece(&stage)).unwrap(),
            "extra file" => fs::write(stage.join("manual"), b"keep").unwrap(),
            "occupied" => fs::create_dir(&backup).unwrap(),
            _ => (),
        }
        let before = tree::data_tree(&stage, None, false).unwrap();
        #[cfg(feature = "native-host")]
        {
            drop(NativeHostStorage::open_for_import(&dir.dir()).unwrap());
            assert!(stage.is_dir());
        }
        for _ in 0..2 {
            let (_db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
            assert_eq!(loaded.as_ref(), Some(&seed));
            assert_eq!(dir.archive(), live);
            assert_eq!(fs::read(&owner).unwrap(), marker);
            let recovered = case == "intact";
            assert_eq!(stage.exists(), !recovered);
            assert_eq!(backup.exists(), recovered || case == "occupied");
            if case == "occupied" {
                assert_eq!(fs::read_dir(&backup).unwrap().count(), 0);
            }
            let kept = if recovered { &backup } else { &stage };
            assert_eq!(tree::data_tree(kept, None, false).unwrap(), before);
            #[cfg(feature = "native-host")]
            assert_eq!(_db.local_backup_check().unwrap().verified(), recovered);
        }
    }
}

#[test]
fn only_a_verified_published_copy_allows_cleanup_of_another_finalized_stage() {
    for damaged in [false, true] {
        let dir = Fixture::new();
        let mut seed = populated(&dir, 3);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.fault = Some(Fault::Publish);
        assert!(matches!(
            db.enable_local_videos(&seed),
            Err(UnchangedRetryable(_))
        ));
        let first = permanent(&dir);
        db.fault = None;
        seed.playlist.reverse();
        db.save(seed.clone()).unwrap();
        db.enable_local_videos(&seed).unwrap();
        drop(db);
        let parent = dir.copies();
        let second = local_copies(&parent)
            .unwrap()
            .into_iter()
            .find(|copy| parent.join(&copy.name) != first)
            .unwrap();
        let path = parent.join(&second.name);
        let owner = parent.join(format!(".{}.owner", second.name));
        let stage = parent.join(format!(".{}.staging", second.name));
        fs::rename(&path, &stage).unwrap();
        if damaged {
            fs::write(small_piece(&first), b"{}").unwrap();
        }
        let original = tree::data_tree(&first, None, false).unwrap();
        for _ in 0..2 {
            let (_db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
            assert_eq!(loaded.as_ref(), Some(&seed));
            assert_eq!(tree::data_tree(&first, None, false).unwrap(), original);
            assert!(!stage.exists());
            assert_eq!(path.is_dir(), damaged);
            assert_eq!(owner.exists(), damaged);
            #[cfg(feature = "native-host")]
            assert_eq!(_db.local_backup_check().unwrap().verified(), !damaged);
        }
    }
}
