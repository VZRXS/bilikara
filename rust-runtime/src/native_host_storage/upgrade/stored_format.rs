// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What the product does with a checkpoint that already has a format.
//! Nothing here asks for an upgrade: the file alone decides.
use super::*;

/// Replaces one record, the way a writer with that content would.
pub(super) fn rewrite_record(dir: &Path, field: &str, edit: impl FnOnce(String) -> String) {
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
            c.schema_version = 9;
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

pub(super) fn song(id: &str) -> crate::PlaylistItem {
    serde_json::from_value(json!({
        "id":id, "bvid":"BV0000000001", "aid":1, "cid":2, "title":"例曲",
        "part_title":"P1", "display_title":"例曲", "cover_url":"", "embed_url":"",
        "original_url":"https://example.test/song", "resolved_url":"https://example.test/song",
        "requester_name":"Alice", "queue_slot_type":"manual"
    }))
    .unwrap()
}

/// Build the two additional records independently of both save and activation.
pub(super) fn with_queue(dir: &Fixture, version: u32) -> AppStateSeed {
    let mut seed = match version {
        6 | 7 => dir.seed(version - 3),
        8 => dir.seed_v5(70),
        _ => unreachable!(),
    };
    let mut c = dir.manifest();
    c.schema_version = version;
    seed.current_item = Some(song("now"));
    seed.playlist = vec![song("first"), song("second")];
    for (key, value) in [
        ("current_item", json!(seed.current_item)),
        ("playlist", json!(seed.playlist)),
    ] {
        let bytes = serde_json::to_vec(&value).unwrap();
        let name = format!("{:x}.part", Sha256::digest(&bytes));
        fs::write(dir.dir().join("host-records").join(&name), bytes).unwrap();
        c.records.insert(key.into(), vec![name]);
    }
    fs::write(
        dir.dir().join(CHECKPOINT_FILE),
        serde_json::to_vec(&c).unwrap(),
    )
    .unwrap();
    seed
}

#[test]
fn split_queue_roundtrips_without_changing_the_account_format() {
    for (version, count) in [(6, 9), (7, 10), (8, 11)] {
        let dir = Fixture::new();
        let mut seed = with_queue(&dir, version);
        let before = dir.manifest();
        let (mut db, got) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(got, Some(seed.clone()));
        seed.playlist.swap(0, 1);
        seed.current_item = Some(song("next"));
        db.save(seed.clone()).unwrap();
        let saved = dir.manifest();
        assert_eq!(
            (saved.schema_version, saved.records.len()),
            (version, count)
        );
        assert!(saved.state.current_item.is_none() && saved.state.playlist.is_empty());
        for key in ["user_sync", "stats_v2"] {
            assert_eq!(saved.records.get(key), before.records.get(key));
        }
        if version == 8 {
            let piece = dir
                .dir()
                .join("host-records")
                .join(&saved.records["playlist"][0]);
            fs::write(&piece, b"torn").unwrap();
            db.verify_all().unwrap();
            assert_eq!(
                fs::read(piece).unwrap(),
                serde_json::to_vec(&seed.playlist).unwrap()
            );
        }
        drop(db);
        let (mut db, got) = NativeHostStorage::open(&dir.dir()).unwrap();
        assert_eq!(got, Some(seed.clone()));
        seed.playlist.clear();
        seed.current_item = None;
        db.save(seed.clone()).unwrap();
        assert_eq!(dir.manifest().schema_version, version);
        drop(db);
        assert_eq!(
            NativeHostStorage::open(&dir.dir()).unwrap().1,
            Some(seed.clone())
        );
        #[cfg(feature = "native-host")]
        {
            assert_eq!(
                NativeHostStorage::inspect(&dir.dir()).unwrap(),
                Some(seed.clone())
            );
            assert_eq!(
                NativeHostStorage::open_for_import(&dir.dir()).unwrap().1,
                Some(seed)
            );
        }
    }
}

#[test]
fn split_queue_requires_the_exact_manifest_and_complete_distinct_items() {
    for version in 6..=8 {
        let dir = Fixture::new();
        let seed = with_queue(&dir, version);
        let raw: serde_json::Value = serde_json::from_slice(&dir.bytes()).unwrap();
        let refuse = |bytes: &[u8]| {
            fs::write(dir.dir().join(CHECKPOINT_FILE), bytes).unwrap();
            let before = tree::data_tree(&dir.dir(), None, true).unwrap();
            let error = NativeHostStorage::open(&dir.dir()).unwrap_err();
            assert_eq!(error.kind, "native_storage_invalid");
            #[cfg(feature = "native-host")]
            {
                assert!(NativeHostStorage::inspect(&dir.dir()).is_err());
                assert!(NativeHostStorage::open_for_import(&dir.dir()).is_err());
            }
            assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);
        };
        for key in ["current_item", "playlist"] {
            let mut c = raw.clone();
            c["state"].as_object_mut().unwrap().remove(key);
            refuse(&serde_json::to_vec(&c).unwrap());
            c["state"][key] = json!(seed)[key].clone();
            refuse(&serde_json::to_vec(&c).unwrap());
            let mut c = raw.clone();
            let record = c["records"].as_object_mut().unwrap().remove(key).unwrap();
            refuse(&serde_json::to_vec(&c).unwrap());
            c["records"]["other"] = record;
            refuse(&serde_json::to_vec(&c).unwrap());
            for files in [
                json!([]),
                json!(["../wrong.part"]),
                raw["records"]["session_played"].clone(),
            ] {
                let mut c = raw.clone();
                c["records"][key] = files;
                refuse(&serde_json::to_vec(&c).unwrap());
            }
        }
        let mut c = raw.clone();
        c["schema_version"] = json!(version - 3);
        refuse(&serde_json::to_vec(&c).unwrap());
        for key in ["session_played", "gatcha_pool_preferences"] {
            let mut c = raw.clone();
            c["state"][key] = json!(seed)[key].clone();
            refuse(&serde_json::to_vec(&c).unwrap());
        }
        let empty = format!("{:x}.part", Sha256::digest(b""));
        fs::write(dir.dir().join("host-records").join(&empty), b"").unwrap();
        let mut c = raw.clone();
        c["records"]["playlist"]
            .as_array_mut()
            .unwrap()
            .push(json!(empty));
        refuse(&serde_json::to_vec(&c).unwrap());
        let duplicate =
            raw.to_string()
                .replacen("\"records\":{", "\"records\":{\"playlist\":[],", 1);
        refuse(duplicate.as_bytes());
        fs::write(
            dir.dir().join(CHECKPOINT_FILE),
            serde_json::to_vec(&raw).unwrap(),
        )
        .unwrap();
        rewrite_record(&dir.dir(), "playlist", |s| {
            s.replace("\"first\"", "\"now\"")
        });
        refuse(&dir.bytes());
        let name = raw["records"]["current_item"][0].as_str().unwrap();
        fs::write(dir.dir().join("host-records").join(name), b"damaged").unwrap();
        refuse(&serde_json::to_vec(&raw).unwrap());
    }
}

#[test]
fn enabling_accounts_keeps_the_split_queue_and_the_v6_rollback_pieces() {
    let dir = Fixture::new();
    let mut seed = with_queue(&dir, 6);
    let bytes = dir.bytes();
    let records = dir.manifest().records;
    let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
    seed.user_sync = Fixture::new().seed(4).user_sync;
    seed.playlist.clear();
    db.save(seed.clone()).unwrap();
    assert_eq!(dir.manifest().schema_version, 7);
    assert_eq!(
        fs::read(dir.dir().join("host-state.v6.backup.json")).unwrap(),
        bytes
    );
    drop(db);
    let (mut db, loaded) = NativeHostStorage::open(&dir.dir()).unwrap();
    assert_eq!(loaded, Some(seed.clone()));
    seed.current_item = None;
    db.save(seed).unwrap();
    assert!(!db.retention.degraded);
    for name in records.values().flatten() {
        NativeHostStorage::read_piece(&dir.dir().join("host-records"), name).unwrap();
    }
}
