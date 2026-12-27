// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host_storage::upgrade::{Fault, Fixture};
use serde_json::json;

fn setup() -> (Fixture, NativeHostStorage, AppStateSeed, PathBuf, PathBuf) {
    let dir = Fixture::new();
    dir.seed(4);
    let (mut w, seed) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    let mut s = seed.unwrap();
    let mut stats = crate::app_state::stats_v2::Store::default();
    stats.accounts.insert("42".into(), Default::default());
    s.stats_v2 = Some(stats);
    w.save(s.clone()).unwrap();
    let root = dir.dir().join("host-records");
    let a = root.join(&w.parts.accounts["42"].window[0]);
    let b = root.join(&w.parts.user_sync["42"].window[0]);
    (dir, w, s, a, b)
}

fn hidden_damage(path: &Path) {
    let f = File::open(path).unwrap();
    let time = f.metadata().unwrap().modified().unwrap();
    let mut data = fs::read(path).unwrap();
    data[0] ^= 1;
    fs::write(path, data).unwrap();
    OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    assert_eq!(f.metadata().unwrap().modified().unwrap(), time);
}

#[test]
fn verified_stamps_do_not_trigger_spurious_repair_or_full_comparison() {
    let (dir, mut db, mut s, _, _) = setup();
    for i in 0..20 {
        s.gatcha_pool_preferences.insert("change".into(), json!(i));
        db.save(s.clone()).unwrap();
    }
    assert_eq!(db.integrity.full_comparisons, 0);
    assert_eq!(db.integrity.repaired.get(), 0);
    drop(db);
    let (mut db, seed) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    assert_eq!(seed, Some(s.clone()));
    s.gatcha_pool_preferences.clear();
    db.save(s).unwrap();
    assert_eq!(db.integrity.full_comparisons, 0);
    assert_eq!(db.integrity.repaired.get(), 0);
}

#[test]
fn changed_stamp_on_close_forces_a_second_verification() {
    let (_dir, mut db, mut s, _, _) = setup();
    db.fault = Some(Fault::StampMismatch);
    s.gatcha_pool_preferences.clear();
    db.save(s.clone()).unwrap();
    assert!(db.integrity.stamp_rechecks.get() > 0);
    db.fault = None;
    db.save(s.clone()).unwrap();
    assert_eq!(db.integrity.full_comparisons, 0);
    assert_eq!(db.load().unwrap(), Some(s));
}

#[test]
fn same_directory_replace_preserves_verified_length_and_modification_time() {
    let dir = Fixture::new();
    let pending = dir.dir().join("record.pending");
    let target = dir.dir().join("test.part");
    for contents in [b"new".as_slice(), b"replacement".as_slice()] {
        fs::write(&pending, contents).unwrap();
        let before = stamp(&pending, 0).unwrap();
        replace(&pending, &target).unwrap();
        let after = stamp(&target, 0).unwrap();
        assert_eq!((after.len, after.modified), (before.len, before.modified));
    }
}

#[test]
fn changes_between_replace_and_manifest_are_repaired_on_the_next_save() {
    for same_size in [false, true] {
        let (dir, mut db, mut s, _, _) = setup();
        db.fault = Some(Fault::ChangedAfterRename { same_size });
        s.gatcha_pool_preferences.insert("edit".into(), json!(42));
        db.save(s.clone()).unwrap();
        db.fault = None;
        let name = format!(
            "{:x}.part",
            Sha256::digest(serde_json::to_vec(&s.gatcha_pool_preferences).unwrap())
        );
        let slot = db.integrity.published[&name].slot;
        db.integrity.round = (slot + 1) % SWEEP;
        assert!(db.load().is_err());
        db.save(s.clone()).unwrap();
        assert_eq!(db.integrity.repaired.get(), 1);
        drop(db);
        assert_eq!(
            NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5)
                .unwrap()
                .1,
            Some(s)
        );
    }
}

#[test]
fn metadata_mismatch_immediately_repairs_all_accounts_including_hidden_damage() {
    let (dir, mut db, mut s, a, b) = setup();
    let slot = db.integrity.published[&db.parts.accounts["42"].window[0]].slot;
    let other = db.integrity.published[&db.parts.user_sync["42"].window[0]].slot;
    db.integrity.round = (0..SWEEP).find(|&s| s != slot && s != other).unwrap();
    fs::write(&a, b"bad").unwrap();
    hidden_damage(&b);
    s.gatcha_pool_preferences.clear();
    db.save(s.clone()).unwrap();
    assert_eq!(db.integrity.repaired.get(), 2);
    drop(db);
    assert_eq!(
        NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5)
            .unwrap()
            .1,
        Some(s)
    );
}
#[test]
fn rotation_covers_same_size_same_timestamp_in_sixteen_saves() {
    let (_dir, mut db, mut s, a, _) = setup();
    let slot = db.integrity.published[&db.parts.accounts["42"].window[0]].slot;
    db.integrity.round = (slot + 1) % SWEEP;
    hidden_damage(&a);
    for i in 1..=16 {
        s.gatcha_pool_preferences.insert("test".into(), json!(i));
        db.save(s.clone()).unwrap();
        assert_eq!(db.integrity.repaired.get(), u64::from(i == 16));
    }
    assert_eq!(db.load().unwrap(), Some(s));
}
#[test]
fn verify_pending_rejects_torn_bytes_before_publication() {
    let (dir, mut db, s, _, _) = setup();
    let old = dir.bytes();
    let mut change = s.clone();
    change.gatcha_pool_preferences.clear();
    db.fault = Some(Fault::CorruptPending);
    assert!(db.save(change).is_err());
    assert_eq!(dir.bytes(), old);
    assert_eq!(db.load().unwrap(), Some(s));
}
#[test]
fn deleted_record_repair_retries_after_error_and_limits_evidence() {
    let (dir, mut db, mut seed, a, b) = setup();
    fs::remove_file(&a).unwrap();
    seed.gatcha_pool_preferences.clear();
    let original = dir.bytes();
    db.fault = Some(Fault::CorruptPending);
    assert!(db.save(seed.clone()).is_err());
    assert_eq!(dir.bytes(), original);
    db.fault = None;
    db.save(seed.clone()).unwrap();
    for _ in 0..12 {
        fs::write(&b, b"broken").unwrap();
        db.save(seed.clone()).unwrap();
    }
    let n = fs::read_dir(dir.dir().join("host-records"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
        .count();
    assert_eq!(n, EVIDENCE);
    assert_eq!(db.load().unwrap(), Some(seed));
    #[cfg(feature = "native-host")]
    assert_eq!(db.health().unwrap()["repaired_pieces"], 13);
}

#[cfg(windows)]
#[test]
fn occupied_record_does_not_commit_until_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, mut db, mut s, a, _) = setup();
    fs::write(&a, b"broken").unwrap();
    let occupied = OpenOptions::new().read(true).share_mode(1).open(a).unwrap();
    let old = dir.bytes();
    s.gatcha_pool_preferences.clear();
    assert!(db.save(s.clone()).is_err());
    assert_eq!(dir.bytes(), old);
    drop(occupied);
    db.save(s.clone()).unwrap();
    assert_eq!(db.load().unwrap(), Some(s));
}

#[test]
fn shutdown_and_export_detect_damage_without_waiting_for_rotation() {
    use crate::app_state::{AppState, AppStateRequest};
    let (dir, db, s, a, b) = setup();
    drop(db);
    let mut app = AppState::default();
    let response = app.initialize_mode(&dir.dir(), s, Mode::IsolatedV5);
    assert!(response.error().is_none(), "{:?}", response.error());
    let original_a = fs::read(&a).unwrap();
    let original_b = fs::read(&b).unwrap();
    hidden_damage(&a);
    hidden_damage(&b);
    #[cfg(feature = "native-host")]
    {
        app.verify_export_checkpoint().unwrap();
        assert_eq!(fs::read(&a).unwrap(), original_a);
        assert_eq!(fs::read(&b).unwrap(), original_b);
        hidden_damage(&a);
        hidden_damage(&b);
    }
    let result = app.execute(AppStateRequest::Shutdown { schema_version: 1 });
    assert!(result.error().is_none(), "{:?}", result.error());
    drop(app);
    let _db = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    assert_eq!(fs::read(a).unwrap(), original_a);
    assert_eq!(fs::read(b).unwrap(), original_b);
}

#[test]
fn unsuccessful_repair_retries_even_outside_the_next_sweep_slot() {
    let (_dir, mut db, s, a, _) = setup();
    let slot = db.integrity.published[&db.parts.accounts["42"].window[0]].slot;
    hidden_damage(&a);
    db.integrity.round = slot;
    db.fault = Some(Fault::CorruptPending);
    assert!(db.save(s.clone()).is_err());
    db.integrity.round = (slot + 1) % SWEEP;
    db.fault = None;
    db.save(s.clone()).unwrap();
    assert_eq!(db.integrity.repaired.get(), 1);
    assert_eq!(db.load().unwrap(), Some(s));
}

#[test]
fn cached_name_must_belong_to_the_last_published_generation() {
    let (dir, mut db, mut s, _, _) = setup();
    let old = dir.bytes();
    let name = format!("{:x}.part", Sha256::digest(b"orphan"));
    assert!(!db.known(&name));
    fs::write(dir.dir().join("host-records").join(&name), b"orphan").unwrap();
    db.parts.accounts.get_mut("42").unwrap().window[0] = name;
    s.gatcha_pool_preferences.clear();
    assert!(db.save(s).is_err());
    assert_eq!(dir.bytes(), old);
}

#[test]
fn kill_before_replacement_preserves_prior_damage_after_replacement_reopens() {
    const VAR: &str = "BILIKARA_TEST_KILL_DIR";
    if let Some(path) = std::env::var_os(VAR) {
        let path = PathBuf::from(path);
        upgrade::require_fixture(&path).unwrap();
        assert_eq!(fs::read(path.join("kill-permit")).unwrap(), b"fixture");
        let (mut db, s) = NativeHostStorage::open_mode(&path, Mode::IsolatedV5).unwrap();
        if let Ok(count) = std::env::var("BILIKARA_TEST_DAMAGE") {
            let c: Checkpoint =
                serde_json::from_slice(&fs::read(path.join(CHECKPOINT_FILE)).unwrap()).unwrap();
            fs::write(
                path.join("host-records").join(&c.records["stats_v2"][0]),
                b"bad",
            )
            .unwrap();
            if count == "2" {
                fs::write(
                    path.join("host-records").join(&c.records["user_sync"][0]),
                    b"bad",
                )
                .unwrap();
            }
        }
        db.fault = Some(Fault::Crash);
        let mut next = s.unwrap();
        next.gatcha_pool_preferences
            .insert("changed".into(), json!(1));
        db.save(next).unwrap();
        panic!("missed crash point");
    }
    for damaged in 0..=2 {
        for point in [
            "evidence",
            "written",
            "synced",
            "verified",
            "replaced",
            "all_replaced",
            "manifest_written",
            "manifest_synced",
            "manifest_replaced",
        ] {
            if damaged == 0 && matches!(point, "evidence" | "all_replaced") {
                continue;
            }
            let (dir, db, mut s, a, b) = setup();
            let original_a = fs::read(&a).unwrap();
            let original_b = fs::read(&b).unwrap();
            let manifest = dir.bytes();
            drop(db);
            fs::write(dir.dir().join("kill-permit"), b"fixture").unwrap();
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.args(["--exact",&format!("{}::kill_before_replacement_preserves_prior_damage_after_replacement_reopens",module_path!().split_once("::").unwrap().1)])
                .env(VAR,dir.dir()).env("BILIKARA_TEST_CRASH_STEP",point);
            command.env_remove("BILIKARA_TEST_DAMAGE");
            if damaged > 0 {
                command.env("BILIKARA_TEST_DAMAGE", damaged.to_string());
            }
            let mut child = command.spawn().unwrap();
            let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
            while !dir.dir().join("kill-ready").exists() {
                assert!(child.try_wait().unwrap().is_none(), "missed {point}");
                if std::time::Instant::now() > end {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("timeout {point}");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            child.kill().unwrap();
            child.wait().unwrap();
            let reopened = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5);
            if (damaged > 0 && matches!(point, "evidence" | "written" | "synced" | "verified"))
                || (damaged == 2 && point == "replaced")
            {
                let e = reopened.unwrap_err();
                assert_eq!(e.details["recovery"], "restore_verified_pre_upgrade_copy");
                assert_eq!(dir.bytes(), manifest);
                assert_eq!(fs::read(&a).unwrap(), b"bad");
                if damaged == 2 && point != "replaced" {
                    assert_eq!(fs::read(&b).unwrap(), b"bad");
                } else {
                    assert_eq!(fs::read(&b).unwrap(), original_b);
                }
                // Fixing only the original damage must suffice.
                fs::write(a, original_a).unwrap();
                fs::write(b, original_b).unwrap();
                assert_eq!(
                    NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5)
                        .unwrap()
                        .1,
                    Some(s)
                );
            } else {
                if point == "manifest_replaced" {
                    s.gatcha_pool_preferences.insert("changed".into(), json!(1));
                }
                assert_eq!(reopened.unwrap().1, Some(s), "{point}");
            }
            assert!(!dir.dir().join("host-state.pending").exists());
            assert!(!dir.dir().join("host-records/record.pending").exists());
        }
    }
}
