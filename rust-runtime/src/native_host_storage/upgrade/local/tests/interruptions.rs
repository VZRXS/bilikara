// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use LocalVideoEnableError::*;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[test]
fn unknown_capacity_does_not_mean_the_storage_is_full() {
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::Other,
        io::ErrorKind::StorageFull,
    ] {
        let mut error =
            NativeStorageError::space_query("Check permanent backup space", kind.into());
        assert_eq!(error.kind, "native_storage_io");
        assert_eq!(
            error.message,
            format!("Check permanent backup space: {kind:?}")
        );
        error.details["io_kind"] = json!("StorageFull");
        assert!(!error.is_space_failure());
    }
}

#[test]
fn ordinary_write_errors_and_the_manifest_size_limit_are_not_disk_exhaustion() {
    let mut error = NativeStorageError::io("Write record", io::ErrorKind::PermissionDenied.into());
    assert_eq!(error.kind, "native_storage_io");
    assert_eq!(error.details["io_kind"], "PermissionDenied");
    assert!(!error.is_space_failure());
    error.details = json!({"io_kind":"QuotaExceeded","os_error":112});
    error.message = "StorageFull".into();
    assert!(!error.is_space_failure());
    let mut bounded = BoundedWriter {
        inner: Vec::new(),
        remaining: 1,
    };
    let error = serde_json::to_writer(&mut bounded, "too long").unwrap_err();
    let limit = NativeStorageError::checkpoint_write(error, bounded.remaining);
    assert_eq!(limit.kind, "native_storage_full");
    assert!(!limit.is_space_failure());
}

#[test]
fn write_failures_preserve_the_space_class_through_json_serialization() {
    struct Full(io::Error);
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(std::mem::replace(&mut self.0, io::ErrorKind::Other.into()))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let check = |make: &dyn Fn() -> io::Error| {
        let mut io = NativeStorageError::io("Write record", make());
        assert_eq!(io.kind, "native_storage_io");
        io.message.clear();
        io.details = json!({});
        assert!(io.is_space_failure());
        let during_write = serde_json::to_writer(Full(make()), "record").unwrap_err();
        let error = NativeStorageError::checkpoint_write(during_write, MAX_CHECKPOINT_BYTES);
        assert_eq!(error.kind, "native_storage_write");
        assert_eq!(error.message, "Write checkpoint failed (Io)");
        assert!(error.is_space_failure());
    };
    for kind in [io::ErrorKind::StorageFull, io::ErrorKind::QuotaExceeded] {
        check(&|| kind.into());
    }
    #[cfg(windows)]
    for code in [39, 112, 1295] {
        check(&|| io::Error::from_raw_os_error(code));
    }
}

fn attempt(
    db: &mut NativeHostStorage,
    seed: &AppStateSeed,
    injected: Injected,
) -> (Option<Result<u32, LocalVideoEnableError>>, Vec<String>) {
    INJECTED.with(|v| *v.borrow_mut() = injected);
    let outcome = catch_unwind(AssertUnwindSafe(|| db.enable_local_videos(seed)));
    let ended = INJECTED.with(|v| v.take());
    let result = match outcome {
        Ok(result) => Some(result),
        Err(panic) => {
            let text = panic
                .downcast_ref::<String>()
                .expect("injected interruption");
            assert_eq!(text, &format!("stopped at {}", ended.steps.last().unwrap()));
            assert!(ended.stop.is_some());
            None
        }
    };
    (result, ended.steps)
}

#[cfg(windows)]
#[test]
fn a_busy_manifest_allows_saves_and_activation_after_the_handle_closes() {
    use std::os::windows::fs::OpenOptionsExt;

    // Exclusive at first read, exclusive at the final source check and
    // subsequent recheck, or readable but not replaceable (FILE_SHARE_READ).
    for (lock_after_backup, share) in [(false, 0), (true, 0), (false, 1)] {
        let dir = Fixture::new();
        let mut seed = populated(&dir, 4);
        let original = dir.archive();
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        let lock = (!lock_after_backup).then(|| {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(dir.dir().join(CHECKPOINT_FILE))
                .unwrap()
        });
        let (outcome, steps) = attempt(
            &mut db,
            &seed,
            Injected {
                lock_after_backup,
                ..Default::default()
            },
        );
        drop(lock);
        let Some(Err(UnchangedRetryable(source))) = outcome else {
            panic!("busy manifest must be retryable: {outcome:?}");
        };
        assert_eq!(source.kind, "native_storage_io");
        assert!(!source.is_space_failure());
        if share == 0 {
            assert_eq!(source.details["os_error"], 32);
        } else {
            assert_eq!(source.details["io_kind"], "PermissionDenied");
        }
        assert_eq!(
            steps.contains(&"local_copy_checked".into()),
            lock_after_backup || share == 1
        );
        assert_eq!(dir.archive(), original);
        seed.playlist.push(song("after-unlock"));
        db.save(seed.clone()).unwrap();
        assert_eq!(dir.manifest().schema_version, 4);
        assert_eq!(db.enable_local_videos(&seed).unwrap(), 7);
        assert_eq!(db.load().unwrap(), Some(seed));
    }
}

#[test]
fn interruptions_during_the_preliminary_save_resume_before_backing_up() {
    let prepare = |version| {
        let dir = Fixture::new();
        let seed = if version == 0 {
            populated(&Fixture::new(), 3)
        } else {
            populated(&dir, version)
        };
        let (db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        (dir, seed, db)
    };
    for version in 0..=2 {
        let (_dir, seed, mut db) = prepare(version);
        let (result, steps) = attempt(&mut db, &seed, Injected::default());
        assert_eq!(result.unwrap().unwrap(), 6);
        let end = steps
            .iter()
            .position(|s| s == "local_source_checked")
            .unwrap();
        assert!(steps[..end].iter().any(|s| s == "manifest_replaced"));
        eprintln!("v{version} preliminary save, {end} stops + {end} IO failures");
        for (step, name) in steps[..end].iter().enumerate() {
            let (dir, seed, mut db) = prepare(version);
            let (result, observed) = attempt(
                &mut db,
                &seed,
                Injected {
                    fail: Some((step, io::ErrorKind::QuotaExceeded)),
                    ..Default::default()
                },
            );
            if name == "manifest_replaced" {
                // Ordinary saves accept their committed manifest even on a
                // directory sync warning. The subsequent switch still has
                // to verify its source and pass its own sync and read-back.
                assert_eq!(observed, steps);
                assert_eq!(result.unwrap().unwrap(), 6);
            } else {
                assert_eq!(observed, steps[..=step]);
                let Some(Err(UnchangedRetryable(source))) = result else {
                    panic!("preliminary save failed at {name}: {result:?}");
                };
                assert!(source.is_space_failure());
                assert!(!dir.copies().exists());
                let saved = NativeHostStorage::read_checkpoint(&dir.dir()).unwrap();
                assert_eq!(saved.map(|(c, _)| c.schema_version).unwrap_or(0), version);
                assert_eq!(db.enable_local_videos(&seed).unwrap(), 6);
            }
            assert_eq!(db.load().unwrap(), Some(seed));
        }
        for stop in 0..end {
            let (dir, seed, mut db) = prepare(version);
            let (outcome, _) = attempt(
                &mut db,
                &seed,
                Injected {
                    stop: Some(stop),
                    ..Default::default()
                },
            );
            assert!(outcome.is_none());
            drop(db);
            assert!(!dir.copies().exists());
            let (mut db, saved) = NativeHostStorage::open(&dir.dir()).unwrap();
            if saved.is_some() || version > 0 {
                assert_eq!(saved.as_ref(), Some(&seed));
            }
            assert_eq!(db.enable_local_videos(&seed).unwrap(), 6);
            assert_eq!(db.load().unwrap().as_ref(), Some(&seed));
            let (original, _) = NativeHostStorage::read_checkpoint(&permanent(&dir))
                .unwrap()
                .unwrap();
            assert_eq!(original.schema_version, 3);
            assert_eq!(original.state, seed);
        }
    }
}

#[test]
fn damage_to_the_source_during_activation_fences_further_writes() {
    for version in [3, 5] {
        for manifest in [true, false] {
            let dir = Fixture::new();
            let seed = populated(&dir, version);
            let original = dir.archive();
            let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
            db.fault = Some(Fault::DamagedSource { manifest });
            let Err(UnchangedBlocked(source)) = db.enable_local_videos(&seed) else {
                panic!("damage must fence the original writer");
            };
            assert_eq!(source.kind, "native_storage_invalid");
            db.fault = None;
            let before = tree::data_tree(&dir.dir(), None, true).unwrap();
            assert!(db.save(seed.clone()).is_err());
            assert!(db.verify_all().is_err());
            assert!(matches!(
                db.enable_local_videos(&seed),
                Err(UnchangedBlocked(_))
            ));
            drop(db);
            assert!(NativeHostStorage::open(&dir.dir()).is_err());
            assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);
            assert_eq!(
                tree::data_tree(&permanent(&dir), None, false).unwrap(),
                original
            );
        }
    }
}

fn assert_no_partial_copy(dir: &Fixture) {
    let parent = dir.copies();
    let copies = local_copies(&parent).unwrap();
    assert!(copies.iter().all(|copy| parent.join(&copy.name).is_dir()));
    if parent.exists() {
        assert!(fs::read_dir(parent).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".staging")
        }));
    }
}

#[test]
fn every_activation_step_survives_power_loss_and_storage_full() {
    for version in 3..=5 {
        let dir = Fixture::new();
        let seed = populated(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        let (result, steps) = attempt(&mut db, &seed, Injected::default());
        assert_eq!(result.unwrap().unwrap(), version + 3);
        let commit = steps.iter().position(|s| s == "manifest_replaced").unwrap();
        let at = |name: &str| steps.iter().position(|s| s == name).unwrap();
        assert!(at("copy_verified") < at("copy_renamed"));
        assert!(at("local_copy_checked") < at("written"));
        assert_eq!(steps.iter().filter(|s| *s == "replaced").count(), 2);
        assert!(at("local_records_synced") < at("manifest_written"));
        assert!(at("manifest_synced") < at("local_pending_checked"));
        assert!(at("local_pending_checked") < commit);
        assert!(commit < at("local_read_back"));
        assert!(at("local_read_back") < at("local_accepted"));
        eprintln!(
            "v{version} activation, {} stops + {} IO failures: {steps:?}",
            steps.len(),
            steps.len()
        );

        for stop in 0..steps.len() {
            for interrupt in [true, false] {
                let dir = Fixture::new();
                let seed = populated(&dir, version);
                let before = dir.bytes();
                let archive = dir.archive();
                let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
                let (outcome, observed) = attempt(
                    &mut db,
                    &seed,
                    Injected {
                        stop: interrupt.then_some(stop),
                        fail: (!interrupt).then_some((stop, io::ErrorKind::StorageFull)),
                        ..Default::default()
                    },
                );
                assert_eq!(observed, steps[..=stop]);
                if interrupt {
                    assert!(outcome.is_none());
                } else {
                    let source = match outcome.unwrap().unwrap_err() {
                        UnchangedRetryable(source) if stop < commit => {
                            assert_eq!(dir.bytes(), before);
                            assert_eq!(dir.archive(), archive);
                            assert_eq!(db.enable_local_videos(&seed).unwrap(), version + 3);
                            source
                        }
                        CommittedUnverified {
                            version: saved,
                            source,
                        } if stop >= commit => {
                            assert_eq!(saved, version + 3);
                            assert_eq!(dir.manifest().schema_version, saved);
                            assert!(db.save(seed.clone()).is_err());
                            assert!(db.verify_all().is_err());
                            assert!(matches!(
                                db.enable_local_videos(&seed),
                                Err(CommittedUnverified { version, .. }) if version == saved
                            ));
                            source
                        }
                        other => panic!("unexpected result at {}: {other:?}", steps[stop]),
                    };
                    assert_eq!(source.details["io_kind"], "StorageFull");
                    assert!(source.is_space_failure());
                }
                drop(db);
                let (mut db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
                assert_eq!(loaded.as_ref(), Some(&seed), "{}", steps[stop]);
                // Opening alone must settle an owned half-copy even if
                // the user never attempts activation again.
                assert_no_partial_copy(&dir);
                if interrupt && stop < commit {
                    assert_eq!(dir.bytes(), before);
                    assert_eq!(dir.archive(), archive);
                } else {
                    assert_eq!(dir.manifest().schema_version, version + 3);
                }
                assert_eq!(db.enable_local_videos(&seed).unwrap(), version + 3);
                assert_eq!(db.load().unwrap().as_ref(), Some(&seed));
                assert_eq!(
                    tree::data_tree(&permanent(&dir), None, false).unwrap(),
                    archive
                );
                assert!(!dir.dir().join(JOURNAL).exists());
                assert_no_partial_copy(&dir);
            }
        }
    }
}

#[test]
fn insufficient_space_including_a_partial_copy_leaves_a_retryable_original() {
    for version in 3..=5 {
        let dir = Fixture::new();
        let seed = populated(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        let (checkpoint, bytes) = NativeHostStorage::read_checkpoint(&dir.dir())
            .unwrap()
            .unwrap();
        let original = dir.archive();
        let tree = tree::data_tree(&dir.dir(), None, true).unwrap();
        let err = db
            .backup_before_local(&CopySource {
                checkpoint: &checkpoint,
                bytes: &bytes,
                available: 0,
            })
            .unwrap_err();
        assert_eq!(err.details["io_kind"], "StorageFull");
        assert!(err.is_space_failure());
        assert!(err.details["required_bytes"].as_u64().unwrap() > MAX_CHECKPOINT_BYTES);
        assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), tree);
        for fault in [Fault::PartialCopy, Fault::PartialRecord, Fault::Publish] {
            db.fault = Some(fault);
            let Err(UnchangedRetryable(error)) = db.enable_local_videos(&seed) else {
                panic!("expected a retryable error at {fault:?}");
            };
            assert_eq!(error.details["io_kind"], "StorageFull", "{fault:?}");
            assert!(error.is_space_failure(), "{fault:?}");
            assert_eq!(dir.archive(), original);
        }
        db.fault = None;
        db.enable_local_videos(&seed).unwrap();
        assert_eq!(
            tree::data_tree(&permanent(&dir), None, false).unwrap(),
            original
        );
    }
}

#[test]
fn failed_final_read_back_fences_the_writer_and_keeps_the_evidence() {
    for fault in [Fault::Different, Fault::Unreadable] {
        let dir = Fixture::new();
        let seed = populated(&dir, 5);
        let original = dir.archive();
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.fault = Some(fault);
        let Err(CommittedUnverified { version: 8, source }) = db.enable_local_videos(&seed) else {
            panic!("unverified commit must fence the writer");
        };
        assert_eq!(source.kind, "native_storage_invalid");
        let evidence = tree::data_tree(&dir.dir(), None, true).unwrap();
        db.fault = None;
        assert!(db.save(seed.clone()).is_err());
        assert!(db.verify_all().is_err());
        assert!(matches!(
            db.enable_local_videos(&seed),
            Err(CommittedUnverified { version: 8, .. })
        ));
        drop(db);
        let reopened = NativeHostStorage::open(&dir.dir());
        if fault == Fault::Different {
            let (mut db, got) = reopened.unwrap();
            assert_eq!(got.as_ref(), Some(&seed));
            assert_eq!(db.enable_local_videos(&seed).unwrap(), 8);
        } else {
            assert_eq!(reopened.unwrap_err().kind, "native_storage_invalid");
        }
        assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), evidence);
        assert_eq!(
            tree::data_tree(&permanent(&dir), None, false).unwrap(),
            original
        );
    }
}

#[test]
fn damaged_backup_or_replaced_queue_piece_is_rejected_before_commit() {
    for fault in [
        Fault::CorruptBackup,
        Fault::CorruptPending,
        Fault::ChangedAfterRename { same_size: true },
    ] {
        let dir = Fixture::new();
        let seed = populated(&dir, 5);
        let original = dir.archive();
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.fault = Some(fault);
        let Err(UnchangedRetryable(source)) = db.enable_local_videos(&seed) else {
            panic!("the original is intact");
        };
        assert_eq!(source.kind, "native_storage_invalid");
        assert_eq!(dir.archive(), original);
        let old_copy = permanent(&dir);
        let saved = tree::data_tree(&old_copy, None, false).unwrap();
        db.fault = None;
        assert_eq!(db.enable_local_videos(&seed).unwrap(), 8);
        assert_eq!(tree::data_tree(&old_copy, None, false).unwrap(), saved);
        let copies = local_copies(&dir.copies()).unwrap();
        assert_eq!(
            copies.len(),
            if fault == Fault::CorruptBackup { 2 } else { 1 }
        );
        #[cfg(feature = "native-host")]
        assert_eq!(
            db.local_backup_check().unwrap().verified(),
            fault != Fault::CorruptBackup
        );
        assert!(copies.iter().any(|c| {
            tree::data_tree(&dir.copies().join(&c.name), None, false).unwrap() == original
        }));
    }
}
