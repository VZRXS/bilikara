// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The upgrade while a library is being opened, cut off or refused at every
//! step. Records of the older checkpoint must survive all of it.
use super::*;

type Opened = Result<(NativeHostStorage, Option<AppStateSeed>), NativeStorageError>;

/// Opens the library with one fault. None when the power went before the end.
fn start(dir: &Fixture, mode: Mode, injected: Injected) -> (Option<Opened>, Vec<String>) {
    INJECTED.with(|v| *v.borrow_mut() = injected);
    let path = dir.dir();
    let result = std::panic::catch_unwind(|| NativeHostStorage::open_mode(&path, mode));
    let ended = INJECTED.with(|v| std::mem::take(&mut *v.borrow_mut()));
    let result = match result {
        Ok(result) => Some(result),
        Err(panic) => {
            let text = panic.downcast_ref::<String>().expect("injected panic");
            assert!(text.starts_with("stopped at "), "{text}");
            assert!(ended.stop.is_some());
            None
        }
    };
    (result, ended.steps)
}

fn plain(mode: Mode, dir: &Fixture) -> (NativeHostStorage, AppStateSeed) {
    let (opened, _) = start(dir, mode, Injected::default());
    let (db, seed) = opened.unwrap().unwrap();
    (db, seed.unwrap())
}

/// The records without the ones that only v5 has.
fn older(mut seed: AppStateSeed) -> AppStateSeed {
    seed.stats_v2 = None;
    seed
}

fn copies(dir: &Fixture) -> usize {
    owned_copies(&dir.copies()).unwrap().len()
}

fn assert_settled(dir: &Fixture) {
    for name in [JOURNAL, "host-state.pending", "host-records/record.pending"] {
        assert!(!dir.dir().join(name).exists(), "{name}");
    }
    if dir.copies().exists() {
        for entry in fs::read_dir(dir.copies()).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(!name.ends_with(".staging"), "{name}");
        }
    }
}

#[test]
fn a_start_upgrades_once_and_keeps_every_record() {
    for version in [3, 4] {
        let dir = Fixture::new();
        let seed = dir.seed(version);
        let original = dir.bytes();
        let account = dir.manifest().records.remove("user_sync");
        // Without being asked nothing changes.
        drop(plain(Mode::Stored, &dir));
        assert_eq!(dir.bytes(), original);
        assert!(!dir.copies().exists());

        let (db, loaded) = plain(Mode::Upgrade(None), &dir);
        assert_eq!(db.upgrade_failure(), None);
        assert!(loaded.stats_v2.as_ref().unwrap().room.partial_since_upgrade);
        assert_eq!(older(loaded.clone()), seed);
        assert_settled(&dir);
        assert_eq!(dir.manifest().schema_version, 5);
        assert_eq!(
            fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap(),
            original
        );
        assert_ne!(owned_copies(&dir.copies()).unwrap()[0].since, 0);
        drop(db);

        let upgraded = dir.bytes();
        for mode in [Mode::Upgrade(None), Mode::Stored] {
            let (mut db, again) = plain(mode, &dir);
            assert_eq!(again, loaded);
            assert_eq!((dir.bytes(), copies(&dir)), (upgraded.clone(), 1));
            assert!(db.check_integrity(true).is_ok());
        }
        // Only the first change afterwards lets go of the older records.
        let piece = account.map(|names| dir.dir().join("host-records").join(&names[0]));
        assert!(piece.as_ref().is_none_or(|piece| piece.exists()));
        let (mut db, mut next) = plain(Mode::Upgrade(None), &dir);
        next.player_settings.volume_percent = 41;
        db.save(next.clone()).unwrap();
        assert!(!piece.is_some_and(|piece| piece.exists()));
        drop(db);
        assert_eq!(plain(Mode::Stored, &dir).1, next);
    }
}

#[test]
fn a_named_account_must_be_in_the_library_and_sync() {
    // The account of this library has its sync switched off.
    let dir = Fixture::new();
    dir.seed(4);
    let original = dir.bytes();
    for uid in ["42", "77"] {
        drop(plain(Mode::Upgrade(Some(uid)), &dir));
        assert_eq!(dir.bytes(), original, "{uid}");
        assert!(!dir.copies().exists());
    }
    let (mut db, mut seed) = plain(Mode::Stored, &dir);
    std::sync::Arc::make_mut(seed.user_sync.accounts.get_mut("42").unwrap()).disabled = false;
    db.save(seed).unwrap();
    drop(db);
    let on = dir.bytes();
    drop(plain(Mode::Upgrade(Some("77")), &dir));
    assert_eq!(dir.bytes(), on);
    drop(plain(Mode::Upgrade(Some("42")), &dir));
    assert_eq!(dir.manifest().schema_version, 5);
}

#[test]
fn an_account_with_the_most_songs_is_upgraded() {
    let dir = Fixture::new();
    let seed = dir.seed_with(4, |seed| {
        let account = std::sync::Arc::make_mut(seed.user_sync.accounts.get_mut("42").unwrap());
        let song = account.view.songs[0].clone();
        let first = account.view.songs.len();
        account.view.songs.extend((first..10_000).map(|n| {
            let mut song = song.clone();
            song.event_id = format!("22222222-0000-4000-8000-{n:012}");
            song
        }));
    });
    let (db, loaded) = plain(Mode::Upgrade(None), &dir);
    assert_eq!(db.upgrade_failure(), None);
    assert_eq!(loaded.user_sync.accounts["42"].view.songs.len(), 10_000);
    assert_eq!(older(loaded), seed);
    assert_eq!(dir.manifest().schema_version, 5);
}

#[test]
fn an_app_that_upgraded_at_its_start_goes_on_with_the_new_records() {
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let mut app = AppState::default();
    let r = app.initialize_mode(&dir.dir(), seed.clone(), Mode::Upgrade(None));
    assert!(r.error().is_none(), "{:?}", r.error());
    let session = app.stats_v2_store().unwrap().room.session_id.clone();
    assert!(!session.is_empty());
    #[cfg(feature = "native-host")]
    assert_eq!(app.upgrade_notice(), None);
    drop(app);
    let (saved, _) = NativeHostStorage::read_checkpoint(&dir.dir())
        .unwrap()
        .unwrap();
    assert_eq!(saved.schema_version, 5);
    assert_eq!(saved.state.session_played, seed.session_played);
    assert_eq!(saved.state.stats_v2.unwrap().room.session_id, session);
}

/// `fault` decides which way the upgrade goes. Returns the steps of that way.
fn cut_everywhere(version: u32, fault: Option<Fault>) -> Vec<String> {
    let target = if version >= 6 { 8 } else { 5 };
    let mut stop = 0;
    loop {
        let dir = Fixture::new();
        let seed = if version >= 6 {
            stored_format::with_queue(&dir, version)
        } else {
            dir.seed(version)
        };
        let original = dir.bytes();
        let (opened, steps) = start(
            &dir,
            Mode::Upgrade(None),
            Injected {
                fault,
                stop: Some(stop),
                ..Default::default()
            },
        );
        if opened.is_some() {
            assert_eq!(steps.len(), stop);
            return steps;
        }
        let at = steps.last().unwrap().clone();
        // An import tool or an inspection does not repair, and does not harm.
        let before = tree::data_tree(&dir.dir(), None, true).unwrap();
        #[cfg(feature = "native-host")]
        let _ = NativeHostStorage::inspect(&dir.dir());
        assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);

        // A start that is not allowed to upgrade still settles it.
        let (db, loaded) = plain(Mode::Stored, &dir);
        assert_eq!(older(loaded.clone()), seed, "{at}");
        assert_settled(&dir);
        if dir.manifest().schema_version == target {
            assert!(loaded.stats_v2.is_some());
        } else {
            assert_eq!(dir.bytes(), original, "{at}");
        }
        drop(db);
        let (db, loaded) = plain(Mode::Upgrade(None), &dir);
        assert_eq!(db.upgrade_failure(), None, "{at}");
        assert_eq!(older(loaded), seed, "{at}");
        assert_eq!(dir.manifest().schema_version, target, "{at}");
        assert_eq!(copies(&dir), 1, "{at}");
        assert_settled(&dir);
        stop += 1;
    }
}

#[test]
fn power_loss_at_any_step_leaves_one_complete_checkpoint() {
    for version in [3, 4, 6, 7] {
        let steps = cut_everywhere(version, None);
        for step in [
            "copy_marked",
            "copy_staged",
            "copy_verified",
            "journal",
            "synced",
            "manifest_synced",
            "manifest_replaced",
            "read_back",
            "accepted",
        ] {
            assert!(steps.iter().any(|s| s == step), "{step}: {steps:?}");
        }
    }
}

#[test]
fn failed_statistics_upgrade_keeps_the_split_queue_on_every_subsequent_save() {
    for version in [6, 7] {
        let steps = cut_everywhere(version, Some(Fault::Unreadable));
        assert!(steps.iter().any(|s| s == "older_replaced"));
        for fault in [
            Fault::Different,
            Fault::Unreadable,
            Fault::PartialRecord,
            Fault::Publish,
        ] {
            let dir = Fixture::new();
            let mut seed = stored_format::with_queue(&dir, version);
            let before = dir.bytes();
            let (opened, _) = start(
                &dir,
                Mode::Upgrade(None),
                Injected {
                    fault: Some(fault),
                    ..Default::default()
                },
            );
            let (mut db, loaded) = opened.unwrap().unwrap();
            assert_eq!(loaded, Some(seed.clone()));
            assert!(db.upgrade_failure().is_some());
            assert_eq!(dir.bytes(), before);
            assert_settled(&dir);
            db.fault = None;
            seed.playlist.swap(0, 1);
            db.save(seed.clone()).unwrap();
            assert_eq!(dir.manifest().schema_version, version);
            drop(db);
            let (_db, upgraded) = plain(Mode::Upgrade(None), &dir);
            assert_eq!(older(upgraded), seed);
            assert_eq!(dir.manifest().schema_version, 8);
        }
    }
}

#[test]
fn a_newer_pre_statistics_queue_is_never_replaced_when_damaged() {
    for version in [6, 7] {
        let dir = Fixture::new();
        let mut seed = stored_format::with_queue(&dir, version);
        let (mut db, _) = plain(Mode::Stored, &dir);
        let (old, bytes) = NativeHostStorage::read_checkpoint(&dir.dir())
            .unwrap()
            .unwrap();
        let backup = db.backup_before_upgrade(&old, &bytes).unwrap();
        assert!(backup.name.starts_with(&format!("pre-stats-v{version}-")));
        seed.playlist.swap(0, 1);
        db.save(seed).unwrap();
        drop(db);
        let path = dir
            .dir()
            .join("host-records")
            .join(&dir.manifest().records["playlist"][0]);
        fs::write(path, b"damaged").unwrap();
        for journal in [&backup.name[..], "torn"] {
            fs::write(dir.dir().join(JOURNAL), journal).unwrap();
            assert_refused(&dir, "changed split queue");
        }
        let mut raw: serde_json::Value = serde_json::from_slice(&dir.bytes()).unwrap();
        raw["state"]["current_item"] = json!({"broken":true});
        fs::write(
            dir.dir().join(CHECKPOINT_FILE),
            serde_json::to_vec(&raw).unwrap(),
        )
        .unwrap();
        assert_refused(&dir, "changed queue with unreadable state");
    }
}

#[test]
fn a_statistics_journal_must_not_roll_back_the_other_queue_format() {
    for (source, wrong_target) in [(3, 8), (6, 5)] {
        let dir = Fixture::new();
        if source == 3 {
            dir.seed(source);
        } else {
            stored_format::with_queue(&dir, source);
        }
        let (db, _) = plain(Mode::Stored, &dir);
        let (mut c, bytes) = NativeHostStorage::read_checkpoint(&dir.dir())
            .unwrap()
            .unwrap();
        let backup = db.backup_before_upgrade(&c, &bytes).unwrap();
        drop(db);
        c.schema_version = wrong_target;
        fs::write(
            dir.dir().join(CHECKPOINT_FILE),
            serde_json::to_vec(&c).unwrap(),
        )
        .unwrap();
        for journal in [&backup.name[..], "torn"] {
            fs::write(dir.dir().join(JOURNAL), journal).unwrap();
            assert_refused(&dir, "wrong queue format");
        }
    }
}

#[test]
fn an_upgrade_that_reads_back_wrong_is_undone() {
    for fault in [Fault::Unreadable, Fault::Different] {
        let dir = Fixture::new();
        let seed = dir.seed(4);
        let original = dir.bytes();
        let (opened, _) = start(
            &dir,
            Mode::Upgrade(None),
            Injected {
                fault: Some(fault),
                ..Default::default()
            },
        );
        let (mut db, loaded) = opened.unwrap().unwrap();
        assert_eq!(loaded, Some(seed.clone()));
        assert_eq!(db.upgrade_failure(), Some(Reason::Other));
        assert_eq!(dir.bytes(), original);
        assert_eq!(copies(&dir), 1, "Kept, because this disk is not reliable");
        assert_ne!(owned_copies(&dir.copies()).unwrap()[0].since, 0);
        assert_settled(&dir);
        // The older library goes on, in the older format.
        let mut next = seed;
        next.player_settings.volume_percent = 23;
        db.save(next.clone()).unwrap();
        assert_eq!(dir.manifest().schema_version, 4);
        drop(db);
        let (db, loaded) = plain(Mode::Upgrade(None), &dir);
        assert_eq!((older(loaded), db.upgrade_failure()), (next, None));
        assert_eq!(dir.manifest().schema_version, 5);
    }
}

/// First the read-back fails, then the power goes while the older checkpoint
/// is put back, and then it goes again at every step of the next start.
#[test]
fn power_loss_while_the_older_checkpoint_is_put_back_never_loses_both() {
    let injected = |stop| Injected {
        fault: Some(Fault::Unreadable),
        stop: Some(stop),
        ..Default::default()
    };
    let steps = cut_everywhere(4, Some(Fault::Unreadable));
    let back = steps.iter().position(|s| s == "read_back").unwrap();
    for step in ["written", "synced", "older_written", "older_replaced"] {
        assert!(steps[back..].iter().any(|s| s == step), "{step}");
    }
    for first in back + 1..steps.len() {
        let mut second = 0;
        loop {
            let dir = Fixture::new();
            let seed = dir.seed(4);
            let original = dir.bytes();
            assert!(
                start(&dir, Mode::Upgrade(None), injected(first))
                    .0
                    .is_none()
            );
            let (opened, _) = start(
                &dir,
                Mode::Stored,
                Injected {
                    stop: Some(second),
                    ..Default::default()
                },
            );
            let finished = opened.is_some();
            drop(opened);
            let (_db, loaded) = plain(Mode::Stored, &dir);
            assert_eq!(loaded, seed, "{first} {second}");
            assert_eq!(dir.bytes(), original, "{first} {second}");
            assert_settled(&dir);
            if finished {
                break;
            }
            second += 1;
        }
    }
}

#[test]
fn a_failed_step_keeps_the_older_checkpoint_and_says_why() {
    let reasons = [
        (io::ErrorKind::StorageFull, Reason::StorageFull),
        (io::ErrorKind::PermissionDenied, Reason::PermissionDenied),
        (io::ErrorKind::ReadOnlyFilesystem, Reason::PermissionDenied),
        (io::ErrorKind::ResourceBusy, Reason::Busy),
        (io::ErrorKind::TimedOut, Reason::Other),
    ];
    let mut at = 0;
    loop {
        let (kind, reason) = reasons[at % reasons.len()];
        let dir = Fixture::new();
        let seed = dir.seed(4);
        let original = dir.bytes();
        let (opened, steps) = start(
            &dir,
            Mode::Upgrade(None),
            Injected {
                fail: Some((at, kind)),
                ..Default::default()
            },
        );
        let (mut db, loaded) = opened.unwrap().unwrap();
        let loaded = loaded.unwrap();
        if at >= steps.len() {
            assert_eq!(dir.manifest().schema_version, 5);
            break;
        }
        let step = steps[at].clone();
        if step == "manifest_replaced" {
            // The checkpoint is committed there. Nothing may report a failure.
            assert_eq!(db.upgrade_failure(), None);
            at += 1;
            continue;
        }
        assert_eq!(db.upgrade_failure(), Some(reason), "{step}");
        assert_eq!(loaded, seed, "{step}");
        assert_eq!(dir.bytes(), original, "{step}");
        assert_settled(&dir);
        // Attempts that never got that far leave nothing behind.
        let committed = steps.iter().any(|s| s == "manifest_replaced");
        assert_eq!(copies(&dir), usize::from(committed), "{step}");
        let mut next = seed;
        next.player_settings.volume_percent = 23;
        db.save(next.clone()).unwrap();
        assert_eq!(dir.manifest().schema_version, 4, "{step}");
        drop(db);
        let (db, loaded) = plain(Mode::Upgrade(None), &dir);
        assert_eq!((older(loaded), db.upgrade_failure()), (next, None));
        at += 1;
    }
    assert!(at > 20, "{at} steps");
}

/// The Host may start only with a complete older checkpoint.
#[test]
fn a_failure_while_putting_back_stops_the_host_until_the_next_start() {
    let steps = cut_everywhere(3, Some(Fault::Unreadable));
    let back = steps.iter().position(|s| s == "read_back").unwrap();
    let mut refused = 0;
    for (at, step) in steps.iter().enumerate().skip(back + 1) {
        let dir = Fixture::new();
        let seed = dir.seed(3);
        let original = dir.bytes();
        let (opened, _) = start(
            &dir,
            Mode::Upgrade(None),
            Injected {
                fault: Some(Fault::Unreadable),
                fail: Some((at, io::ErrorKind::StorageFull)),
                ..Default::default()
            },
        );
        if let Err(error) = opened.unwrap() {
            assert_eq!(error.details["recovery"], RECOVERY);
            refused += 1;
        }
        let (_db, loaded) = plain(Mode::Upgrade(None), &dir);
        assert_eq!(older(loaded), seed, "{step}");
        assert!(copies(&dir) <= 1);
        let saved = fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap();
        assert_eq!(saved, original);
    }
    assert!(refused > 0);
}

/// The power goes at this step of an upgrade that succeeds otherwise.
fn cut(step: &str) -> (Fixture, AppStateSeed) {
    let probe = Fixture::new();
    probe.seed(4);
    let (_, steps) = start(&probe, Mode::Upgrade(None), Injected::default());
    let stop = steps.iter().position(|s| s == step);
    assert!(stop.is_some(), "{step}: {steps:?}");
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let injected = Injected {
        stop,
        ..Default::default()
    };
    assert!(start(&dir, Mode::Upgrade(None), injected).0.is_none());
    assert!(dir.dir().join(JOURNAL).exists());
    (dir, seed)
}

fn files(dir: &Fixture) -> Vec<u8> {
    tree::data_tree(&dir.dir(), None, true).unwrap()
}

/// The Host does not start, and every file stays as it was.
fn assert_refused(dir: &Fixture, why: &str) {
    let before = files(dir);
    for mode in [Mode::Stored, Mode::Upgrade(None)] {
        let error = start(dir, mode, Injected::default()).0.unwrap();
        assert!(error.is_err(), "{why}");
        assert!(files(dir) == before, "{why}");
    }
}

fn restored(dir: &Fixture, seed: &AppStateSeed, original: &[u8], why: &str) {
    let (db, loaded) = plain(Mode::Upgrade(None), dir);
    assert_eq!(&loaded, seed, "{why}");
    assert_eq!(db.upgrade_failure(), Some(Reason::Other), "{why}");
    assert_eq!(dir.bytes(), original, "{why}");
    assert_settled(dir);
    drop(db);
    let (db, loaded) = plain(Mode::Upgrade(None), dir);
    assert_eq!(
        (&older(loaded), db.upgrade_failure()),
        (seed, None),
        "{why}"
    );
    assert_eq!(dir.manifest().schema_version, 5, "{why}");
}

/// Damages a record that only the upgraded checkpoint names.
fn tear_new_record(dir: &Fixture) {
    let older: Checkpoint =
        serde_json::from_slice(&fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap()).unwrap();
    let known: Vec<_> = older.records.into_values().flatten().collect();
    let new = dir.manifest();
    assert_eq!(new.schema_version, 5);
    let mut names = new.records.into_values().flatten();
    let name = names.find(|name| !known.contains(name)).unwrap();
    fs::write(dir.dir().join("host-records").join(name), b"torn").unwrap();
}

/// A file system can lose the replaced checkpoint itself in a power loss, or
/// keep it under its temporary name. The journal says that there was one.
#[test]
fn a_checkpoint_lost_in_a_power_loss_comes_back_from_the_copy() {
    for fault in [None, Some(Fault::Unreadable)] {
        let steps = cut_everywhere(4, fault);
        let mut checked = 0;
        for (stop, step) in steps.iter().enumerate() {
            for renamed in [false, true] {
                let dir = Fixture::new();
                let seed = dir.seed(4);
                let original = dir.bytes();
                let injected = Injected {
                    fault,
                    stop: Some(stop),
                    ..Default::default()
                };
                assert!(start(&dir, Mode::Upgrade(None), injected).0.is_none());
                if !dir.dir().join(JOURNAL).exists() {
                    continue;
                }
                checked += 1;
                let why = format!("{fault:?} {step} {renamed}");
                let checkpoint = dir.dir().join(CHECKPOINT_FILE);
                let pending = dir.dir().join("host-state.pending");
                if renamed {
                    fs::rename(&checkpoint, &pending).unwrap();
                } else {
                    fs::remove_file(&checkpoint).unwrap();
                }
                // Without a copy that can be trusted nothing may start, least
                // of all an empty library.
                let piece = small_piece(&dir.backup());
                let good = fs::read(&piece).unwrap();
                fs::write(&piece, b"{}").unwrap();
                let name = dir.backup().file_name().unwrap().to_owned();
                let owner = format!(".{}.owner", name.to_str().unwrap());
                let owner = dir.copies().join(owner);
                let marker = fs::read(&owner).unwrap();
                let refused = start(&dir, Mode::Stored, Injected::default()).0.unwrap();
                let error = refused.map(drop).expect_err(&why);
                assert_eq!(error.details["recovery"], RECOVERY, "{why}");
                assert!(!checkpoint.exists(), "{why}");
                assert!(!renamed || pending.exists(), "{why}");
                assert_refused(&dir, &why);
                fs::write(&piece, good).unwrap();
                fs::write(&owner, marker).unwrap();
                restored(&dir, &seed, &original, &why);
            }
        }
        assert!(checked > 10, "{checked}");
    }
}

/// A journal that came back beside a library in use, for example from another
/// backup, must not undo what was sung since.
#[test]
fn a_journal_from_an_earlier_time_never_replaces_a_library_in_use() {
    let dir = Fixture::new();
    dir.seed(4);
    let (mut db, mut next) = plain(Mode::Upgrade(None), &dir);
    next.player_settings.volume_percent = 41;
    db.save(next.clone()).unwrap();
    drop(db);
    let name = dir.backup().file_name().unwrap().to_owned();
    let journal = dir.dir().join(JOURNAL);
    for text in [name.to_str().unwrap(), "torn"] {
        fs::write(&journal, text).unwrap();
        let (db, loaded) = plain(Mode::Upgrade(None), &dir);
        assert_eq!((loaded, db.upgrade_failure()), (next.clone(), None));
        assert_settled(&dir);
        drop(db);
        // Damaged or missing, the copy is still older than what is lost.
        let bytes = dir.bytes();
        fs::write(&journal, text).unwrap();
        fs::remove_file(dir.dir().join(CHECKPOINT_FILE)).unwrap();
        assert_refused(&dir, text);
        fs::write(dir.dir().join(CHECKPOINT_FILE), &bytes[..bytes.len() / 2]).unwrap();
        assert_refused(&dir, text);
        fs::write(dir.dir().join(CHECKPOINT_FILE), bytes).unwrap();
        fs::remove_file(&journal).unwrap();
    }
}

#[test]
fn a_damaged_upgrade_goes_back_also_when_its_journal_is_damaged() {
    for journal in ["valid", "torn", ""] {
        let (dir, seed) = cut("read_back");
        let original = fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap();
        tear_new_record(&dir);
        if journal != "valid" {
            fs::write(dir.dir().join(JOURNAL), journal).unwrap();
        }
        restored(&dir, &seed, &original, journal);
    }
    // This one says clearly which copy it wants, and that copy is gone.
    let (dir, _) = cut("read_back");
    tear_new_record(&dir);
    let name = dir
        .backup()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    fs::write(dir.dir().join(JOURNAL), format!("{name}0")).unwrap();
    assert_refused(&dir, "another copy");
}

/// The copy reads well, but it is not what the upgrade put there.
#[test]
fn a_changed_copy_is_never_put_back() {
    let (dir, _) = cut("read_back");
    tear_new_record(&dir);
    let checkpoint = dir.backup().join(CHECKPOINT_FILE);
    let mut copy: Checkpoint = serde_json::from_slice(&fs::read(&checkpoint).unwrap()).unwrap();
    copy.state.player_settings.volume_percent = 1;
    let changed = serde_json::to_vec(&copy).unwrap();
    fs::write(&checkpoint, &changed).unwrap();
    assert!(
        NativeHostStorage::read_checkpoint(&dir.backup())
            .unwrap()
            .is_some()
    );
    // The first refusal records that this copy was changed.
    assert!(NativeHostStorage::open(&dir.dir()).is_err());
    assert_refused(&dir, "changed copy");
    assert_eq!(dir.manifest().schema_version, 5);
    assert_eq!(fs::read(&checkpoint).unwrap(), changed);
}

/// A copy that an earlier attempt left is used again, not removed, when the
/// next attempt fails as well.
#[test]
fn a_failed_attempt_keeps_the_copy_of_an_earlier_one() {
    let mut at = 0;
    loop {
        let dir = Fixture::new();
        let seed = dir.seed(4);
        let original = dir.bytes();
        let unreadable = Injected {
            fault: Some(Fault::Unreadable),
            ..Default::default()
        };
        drop(start(&dir, Mode::Upgrade(None), unreadable));
        assert_eq!((dir.bytes(), copies(&dir)), (original.clone(), 1));
        let (opened, steps) = start(
            &dir,
            Mode::Upgrade(None),
            Injected {
                fail: Some((at, io::ErrorKind::StorageFull)),
                ..Default::default()
            },
        );
        let (db, loaded) = opened.unwrap().unwrap();
        let kept = owned_copies(&dir.copies()).unwrap();
        assert_eq!(kept.len(), 1, "{:?}", steps.get(at));
        assert!(verified_copy(&kept[0]), "{:?}", steps.get(at));
        assert_eq!(older(loaded.unwrap()), seed);
        if at >= steps.len() {
            assert_eq!(db.upgrade_failure(), None);
            break;
        }
        at += 1;
    }
    assert!(at > 10, "{at} steps");
}

/// The disk damages what the next start has just put back.
#[test]
fn a_record_that_is_put_back_wrong_stops_the_host() {
    let steps = cut_everywhere(4, Some(Fault::Unreadable));
    let stop = steps.iter().position(|s| s == "older_written");
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let original = dir.bytes();
    let unreadable = Injected {
        fault: Some(Fault::Unreadable),
        stop,
        ..Default::default()
    };
    assert!(start(&dir, Mode::Upgrade(None), unreadable).0.is_none());
    tear_new_record(&dir);
    for _ in 0..2 {
        let again = Injected {
            fault: Some(Fault::LostAgain),
            ..Default::default()
        };
        let error = start(&dir, Mode::Stored, again).0.unwrap().err().unwrap();
        assert_eq!(error.details["recovery"], RECOVERY);
        assert!(dir.dir().join(JOURNAL).exists());
    }
    restored(&dir, &seed, &original, "the disk works again");
}

/// What a start finds when the program was cut off and something else changed.
#[test]
fn an_unfinished_upgrade_is_settled_by_what_the_files_hold() {
    // An older program used the library in between. Its changes stay.
    let (dir, mut seed) = cut("manifest_synced");
    fs::rename(
        dir.dir().join(JOURNAL),
        dir.dir().join("unknown to older programs"),
    )
    .unwrap();
    let name = dir.backup().file_name().unwrap().to_owned();
    let owner = format!(".{}.owner", name.to_str().unwrap());
    let owner = dir.copies().join(owner);
    let marker = fs::read(&owner).unwrap();
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    seed.player_settings.volume_percent = 64;
    db.save(seed.clone()).unwrap();
    drop(db);
    // It does not know the copies either, so none of them starts to age.
    fs::write(&owner, marker).unwrap();
    fs::rename(
        dir.dir().join("unknown to older programs"),
        dir.dir().join(JOURNAL),
    )
    .unwrap();
    // Also when that library is damaged: the copy is older than it.
    let bytes = dir.bytes();
    let records = dir.dir().join("host-records");
    let piece = records.join(&dir.manifest().records["user_sync"][0]);
    let good = fs::read(&piece).unwrap();
    fs::write(&piece, b"torn").unwrap();
    assert_refused(&dir, "used by an older program");
    assert_eq!(dir.bytes(), bytes);
    fs::write(&piece, good).unwrap();
    assert_eq!(plain(Mode::Stored, &dir).1, seed);

    // A complete v5 stays, also when it holds something else than the copy.
    let (dir, mut seed) = cut("read_back");
    let mut on_disk = dir.manifest();
    on_disk.state.player_settings.volume_percent = 1;
    seed.player_settings.volume_percent = 1;
    let bytes = serde_json::to_vec(&on_disk).unwrap();
    fs::write(dir.dir().join(CHECKPOINT_FILE), &bytes).unwrap();
    let (db, loaded) = plain(Mode::Upgrade(None), &dir);
    assert_eq!((older(loaded), db.upgrade_failure()), (seed, None));
    assert_eq!(dir.bytes(), bytes);
    assert_settled(&dir);
    drop(db);

    // Without a usable copy a complete v5 is all there is.
    for journal in ["valid", "torn", "a name that was never made"] {
        let (dir, seed) = cut("read_back");
        if journal != "valid" {
            fs::write(dir.dir().join(JOURNAL), journal).unwrap();
        }
        fs::write(small_piece(&dir.backup()), b"{}").unwrap();
        assert_eq!(older(plain(Mode::Stored, &dir).1), seed, "{journal}");
        assert_eq!(dir.manifest().schema_version, 5);
        assert_settled(&dir);
    }

    // A file that cannot be read right now is no reason to go back.
    let (dir, _) = cut("read_back");
    let before = files(&dir);
    let manifest = dir.dir().join(CHECKPOINT_FILE);
    #[cfg(windows)]
    let held = side_files::exclusive(&manifest);
    #[cfg(unix)]
    let mode = |mode| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&manifest, fs::Permissions::from_mode(mode)).unwrap();
    };
    #[cfg(unix)]
    let usual = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(&manifest).unwrap().permissions().mode()
    };
    #[cfg(unix)]
    mode(0o000);
    // An administrator can read it all the same.
    let unreadable = fs::read(&manifest).is_err();
    let error = NativeHostStorage::open(&dir.dir());
    #[cfg(windows)]
    drop(held);
    #[cfg(unix)]
    mode(usual);
    if !unreadable {
        return;
    }
    assert!(error.is_err());
    // An attempt to put something back would have written `pending`.
    assert!(files(&dir) == before);
    assert_eq!(plain(Mode::Stored, &dir).0.upgrade_failure(), None);
    assert_eq!(dir.manifest().schema_version, 5);
}

/// The file system itself refuses, not a test hook.
#[test]
fn a_protected_or_busy_library_opens_in_the_older_format() {
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let original = dir.bytes();
    #[cfg(windows)]
    let held = {
        // Another program reads the checkpoint and does not share its deletion.
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.dir().join(CHECKPOINT_FILE))
            .unwrap()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir(dir.copies()).unwrap();
        fs::set_permissions(dir.copies(), fs::Permissions::from_mode(0o555)).unwrap();
    }
    let (db, loaded) = plain(Mode::Upgrade(None), &dir);
    assert_eq!(loaded, seed);
    let reason = db.upgrade_failure();
    assert!(
        matches!(reason, Some(Reason::Busy | Reason::PermissionDenied)),
        "{reason:?}"
    );
    #[cfg(feature = "native-host")]
    assert_eq!(
        db.health().unwrap()["upgrade_failure"],
        reason.unwrap().code()
    );
    assert_eq!(dir.bytes(), original);
    assert_settled(&dir);
    drop(db);
    #[cfg(windows)]
    drop(held);
    // Nothing is in it, so the attempt took the protected folder away again.
    #[cfg(unix)]
    assert!(!dir.copies().exists());
    assert_eq!(plain(Mode::Upgrade(None), &dir).0.upgrade_failure(), None);
    assert_eq!(dir.manifest().schema_version, 5);
}

/// The copy takes over the permissions of a folder without the right to write.
#[cfg(unix)]
#[test]
fn a_write_protected_record_folder_leaves_no_staged_copy() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let original = dir.bytes();
    let records = dir.dir().join("host-records");
    fs::set_permissions(&records, fs::Permissions::from_mode(0o555)).unwrap();
    for _ in 0..2 {
        let (db, loaded) = plain(Mode::Upgrade(None), &dir);
        assert_eq!(loaded, seed);
        assert_eq!(db.upgrade_failure(), Some(Reason::PermissionDenied));
        assert_eq!(dir.bytes(), original);
        assert!(!dir.copies().exists());
    }
    fs::set_permissions(&records, fs::Permissions::from_mode(0o755)).unwrap();
    let (db, loaded) = plain(Mode::Upgrade(None), &dir);
    assert_eq!((older(loaded), db.upgrade_failure()), (seed, None));
}

#[test]
fn two_programs_never_upgrade_the_same_library_at_once() {
    const ENV: &str = "BILIKARA_TEST_UPGRADE_AT_START";
    if let Some(path) = std::env::var_os(ENV) {
        let path = PathBuf::from(path);
        while !path.join("go").exists() {
            std::thread::yield_now();
        }
        match NativeHostStorage::open_mode(&path, Mode::Upgrade(None)) {
            Ok((db, seed)) => {
                assert!(seed.unwrap().stats_v2.is_some() && db.upgrade_failure().is_none());
                std::process::exit(90);
            }
            Err(error) => {
                assert_eq!(error.kind, "native_storage_in_use");
                std::process::exit(91);
            }
        }
    }
    let dir = Fixture::new();
    let seed = dir.seed(4);
    let original = dir.bytes();
    let name = "native_host_storage::upgrade::start_tests::two_programs_never_upgrade_the_same_library_at_once";
    let mut programs: Vec<_> = (0..4)
        .map(|_| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name])
                .env(ENV, dir.dir())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    fs::write(dir.dir().join("go"), b"").unwrap();
    let codes: Vec<_> = programs
        .iter_mut()
        .map(|p| p.wait().unwrap().code().unwrap())
        .collect();
    assert!(codes.iter().all(|c| matches!(c, 90 | 91)), "{codes:?}");
    assert!(codes.contains(&90));
    assert_eq!(older(plain(Mode::Stored, &dir).1), seed);
    assert_eq!((dir.manifest().schema_version, copies(&dir)), (5, 1));
    let saved = fs::read(dir.backup().join(CHECKPOINT_FILE)).unwrap();
    assert_eq!(saved, original);
}

#[cfg(feature = "native-host")]
#[test]
fn a_kept_format_is_reported_once_in_the_words_for_its_reason() {
    for (kind, words) in [
        (io::ErrorKind::StorageFull, "（磁盘空间不足）"),
        (io::ErrorKind::PermissionDenied, "（没有写入权限）"),
        (io::ErrorKind::ResourceBusy, "（文件被其他程序占用）"),
        (io::ErrorKind::TimedOut, "没有升级成功，"),
    ] {
        let dir = Fixture::new();
        let seed = dir.seed(4);
        INJECTED.with(|v| {
            *v.borrow_mut() = Injected {
                fail: Some((0, kind)),
                ..Default::default()
            }
        });
        let mut app = AppState::default();
        let r = app.initialize_mode(&dir.dir(), seed.clone(), Mode::Upgrade(None));
        INJECTED.with(|v| *v.borrow_mut() = Default::default());
        assert!(r.error().is_none(), "{:?}", r.error());
        assert!(app.stats_v2_store().is_none());
        let notice = app.upgrade_notice().unwrap();
        assert!(notice.contains(words), "{notice}");
        assert_eq!(notice.matches("没有升级成功").count(), 1);
        drop(app);
        // The next start tries again and has nothing to report.
        let mut app = AppState::default();
        app.initialize_mode(&dir.dir(), seed, Mode::Upgrade(None));
        assert_eq!(app.upgrade_notice(), None);
        assert_eq!(dir.manifest().schema_version, 5);
    }
}
