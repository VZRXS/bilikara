// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What the product does with a checkpoint that already has a format.
//! Nothing here asks for an upgrade: the file alone decides.
use super::*;

/// Replaces one record, the way a writer with that content would.
fn rewrite_record(dir: &Path, field: &str, edit: impl FnOnce(String) -> String) {
    let path = dir.join(CHECKPOINT_FILE);
    let mut c: Checkpoint = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let records = dir.join("host-records");
    let mut bytes = Vec::new();
    for name in &c.records[field] {
        bytes.extend(fs::read(records.join(name)).unwrap());
    }
    let text = String::from_utf8(bytes).unwrap();
    let edited = edit(text.clone());
    assert_ne!(edited, text);
    let names = edited
        .as_bytes()
        .chunks(RECORD_CHUNK_BYTES)
        .map(|chunk| {
            let name = format!("{:x}.part", Sha256::digest(chunk));
            fs::write(records.join(&name), chunk).unwrap();
            name
        })
        .collect();
    c.records.insert(field.into(), names);
    fs::write(path, serde_json::to_vec(&c).unwrap()).unwrap();
}

/// Checkpoints that no reader may accept, with what each one looks like.
pub(crate) fn damaged_v5(dir: &Path, kind: &str) {
    let path = dir.join(CHECKPOINT_FILE);
    let mut c: Checkpoint = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    match kind {
        "record missing" => {
            c.records.remove("stats_v2");
            fs::write(path, serde_json::to_vec(&c).unwrap()).unwrap();
        }
        "piece torn" => {
            let piece = &c.records["stats_v2"][0];
            fs::write(dir.join("host-records").join(piece), b"torn").unwrap();
        }
        "song invalid" => rewrite_record(dir, "stats_v2", |s| {
            s.replace("progress_50_v1", "progress_50_v9")
        }),
        "v1 account invalid" => rewrite_record(dir, "user_sync", |s| {
            s.replace("\"BV0000000001\"", "\"BV\"")
        }),
        "too large" => {
            let file = File::options().write(true).open(path).unwrap();
            file.set_len(MAX_CHECKPOINT_BYTES + 1).unwrap();
        }
        "newer" => {
            c.schema_version = STATS_VERSION + 1;
            fs::write(path, serde_json::to_vec(&c).unwrap()).unwrap();
        }
        _ => unreachable!(),
    }
}
pub(crate) const V5_DAMAGE: &[&str] = &[
    "record missing",
    "piece torn",
    "song invalid",
    "v1 account invalid",
    "too large",
    "newer",
];

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A copy whose path the upgrade itself would refuse.
fn installed(dir: &Fixture) -> PathBuf {
    let path = dir.0.join("installed");
    fs::create_dir(&path).unwrap();
    tree::data_tree(&dir.dir(), Some(&path), true).unwrap();
    assert!(require_fixture(&path).is_err());
    path
}

#[test]
fn the_product_reads_and_extends_v5_without_another_upgrade() {
    let dir = Fixture::new();
    let mut seed = dir.seed_v5(70);
    let path = installed(&dir);
    let around = names(&dir.0);
    fs::write(path.join("host-state.pending"), b"{").unwrap();
    fs::write(path.join("host-records/record.pending"), b"{").unwrap();

    let (mut db, loaded) = NativeHostStorage::open(&path).unwrap();
    assert_eq!(loaded, Some(seed.clone()));
    assert!(!path.join("host-state.pending").exists());
    assert!(!path.join("host-records/record.pending").exists());
    seed.player_settings.volume_percent = 37;
    db.save(seed.clone()).unwrap();
    // The format is not a matter of what a caller hands over.
    let mut old = seed.clone();
    old.stats_v2 = None;
    old.updated_at += 1.;
    let before = fs::read(path.join(CHECKPOINT_FILE)).unwrap();
    assert_eq!(db.save(old).unwrap_err().kind, "native_storage_version");
    assert_eq!(fs::read(path.join(CHECKPOINT_FILE)).unwrap(), before);
    drop(db);

    let (saved, _) = NativeHostStorage::read_checkpoint(&path).unwrap().unwrap();
    assert_eq!((saved.schema_version, saved.records.len()), (5, 9));
    assert_eq!(saved.state, seed);
    #[cfg(feature = "native-host")]
    assert_eq!(NativeHostStorage::inspect(&path).unwrap(), Some(seed));
    assert_eq!(names(&dir.0), around);
}

#[test]
fn a_started_host_keeps_waiting_songs_and_withdraws_sharing() {
    let dir = Fixture::new();
    let seed = dir.seed_v5(3);
    let path = installed(&dir);
    for _ in 0..2 {
        let mut app = AppState::default();
        let r = app.initialize_mode(&path, seed.clone(), Mode::Stored);
        assert!(r.error().is_none(), "{:?}", r.error());
        let store = app.stats_v2_store().unwrap();
        assert_eq!(store.accounts["42"].draft.len(), 3);
        assert!(!store.accounts["42"].allow_remote_account_records);
        assert!(!store.room.partial_since_upgrade);
        // Reading the format does not admit any service.
        #[cfg(feature = "native-host")]
        assert!(!app.stats_enabled());
    }
    let saved = NativeHostStorage::read_checkpoint(&path).unwrap().unwrap();
    assert_eq!(saved.0.schema_version, 5);
}

#[test]
fn damaged_v5_is_refused_alike_and_left_alone() {
    for kind in V5_DAMAGE {
        let dir = Fixture::new();
        dir.seed_v5(3);
        let path = installed(&dir);
        damaged_v5(&path, kind);
        let before = tree::data_tree(&path, None, true).unwrap();
        let opened = NativeHostStorage::open(&path).unwrap_err();
        assert_eq!(
            opened.kind,
            if *kind == "newer" {
                "native_storage_version"
            } else {
                "native_storage_invalid"
            },
            "{kind}"
        );
        if !matches!(*kind, "too large" | "newer" | "record missing") {
            assert_eq!(opened.details["recovery"], RECOVERY, "{kind}");
        }
        #[cfg(feature = "native-host")]
        {
            let inspected = NativeHostStorage::inspect(&path).unwrap_err();
            assert_eq!(inspected.message, opened.message, "{kind}");
            let imported = NativeHostStorage::open_for_import(&path).unwrap_err();
            assert_eq!(imported.message, opened.message, "{kind}");
        }
        assert_eq!(
            tree::data_tree(&path, None, true).unwrap(),
            before,
            "{kind}"
        );
    }
}

/// The bytes of v3 and v4, written down independently of the writer.
#[test]
fn older_formats_keep_their_bytes_and_files() {
    for version in [3, 4] {
        let dir = Fixture::new();
        let seed = dir.seed(version);
        fs::remove_dir_all(dir.dir().join("cache")).unwrap();
        fs::remove_file(dir.dir().join("host-network.json")).unwrap();
        let first = tree::data_tree(&dir.dir(), None, true).unwrap();
        let (mut db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(loaded, Some(seed.clone()));
        db.save(loaded.unwrap()).unwrap();
        drop(db);
        assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), first);

        let mut state = seed;
        let mut records = BTreeMap::new();
        let mut pieces = Vec::new();
        macro_rules! record {
            ($($field:ident)*) => {$({
                let value = std::mem::take(&mut state.$field);
                let list: Vec<_> = serde_json::to_vec(&value)
                    .unwrap()
                    .chunks(1024 * 1024)
                    .map(|chunk| format!("{:x}.part", Sha256::digest(chunk)))
                    .collect();
                pieces.extend(list.clone());
                records.insert(stringify!($field), list);
            })*};
        }
        record!(history session_history session_played session_archives previous_session backup
            gatcha_pool_preferences);
        if version == 4 {
            record!(user_sync);
        }
        let state = serde_json::to_string(&state).unwrap();
        let expected = format!(
            "{{\"schema_version\":{version},\"state\":{state},\"records\":{}}}",
            serde_json::to_string(&records).unwrap()
        );
        assert_eq!(String::from_utf8(dir.bytes()).unwrap(), expected);
        pieces.sort();
        pieces.dedup();
        assert_eq!(names(&dir.dir().join("host-records")), pieces);
        assert_eq!(
            names(&dir.dir()),
            ["host-records", "host-state.json", "host-state.lock"]
        );
        assert_eq!(names(&dir.0), ["data"]);
    }
}
