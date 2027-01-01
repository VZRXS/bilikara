// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Cross-version tests with synthetic, deterministic libraries.
use super::*;
use serde_json::json;
use upgrade::Fixture;

fn local() -> crate::PlaylistItem {
    crate::PlaylistItem::registered_local(&"a".repeat(32), "LOCAL_TITLE", "ARTIST", Some(1000))
        .unwrap()
}

/// Install one complete, correctly hashed record without asking the writer
/// under test to manufacture an incompatible checkpoint.
fn inject(dir: &Fixture, field: &str, value: serde_json::Value) {
    let mut manifest: Checkpoint = serde_json::from_slice(&dir.bytes()).unwrap();
    if let Some(files) = manifest.records.get_mut(field) {
        let bytes = serde_json::to_vec(&value).unwrap();
        let name = format!("{:x}.part", Sha256::digest(&bytes));
        fs::write(dir.dir().join("host-records").join(&name), bytes).unwrap();
        *files = vec![name];
    } else {
        let mut state = serde_json::to_value(&manifest.state).unwrap();
        state[field] = value;
        manifest.state = serde_json::from_value(state).unwrap();
    }
    fs::write(
        dir.dir().join(CHECKPOINT_FILE),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
}

#[test]
fn legacy_format_refuses_local_in_every_slot_before_load_backup_or_import() {
    let item = local();
    let played = json!({
        "key": item.media_source.local_key().unwrap(), "media_source":item.media_source,
        "item_id":item.id, "title":item.title, "display_title":item.display_title, "artist":item.artist,
        "original_url":"","resolved_url":"","part_title":"","bvid":"","aid":0,"cid":0,
        "page":1,"played_at":1,"ended_at":2
    });
    let history = json!([{
        "key":played["key"],"media_source":item.media_source,"title":item.title,
        "display_title":item.display_title,"original_url":"","resolved_url":"","requested_at":2
    }]);
    let archive = json!({"session_started_at":1,"file_name":"test.json","items":[played]});
    for (field, record) in [
        ("current_item", json!(item)),
        ("playlist", json!([item])),
        ("history", history.clone()),
        ("session_history", history),
        ("session_played", json!([played])),
        ("session_archives", json!([archive])),
        ("previous_session", archive.clone()),
        ("backup", json!({"updated_at":2,"current_item":item})),
        ("backup", json!({"updated_at":2,"playlist":[item]})),
        ("backup", json!({"updated_at":2,"played_session":archive})),
    ] {
        for version in 1..=5 {
            let dir = Fixture::new();
            if version == 5 {
                dir.seed_v5(1);
            } else {
                dir.seed(version);
            }
            inject(&dir, field, record.clone());
            let root = dir.dir();
            let before = tree::data_tree(&root, None, true).unwrap();
            let error = NativeHostStorage::open(&root).unwrap_err();
            assert_eq!(error.kind, "native_storage_version", "v{version} {field}");
            assert!(!error.message.contains("LOCAL_TITLE"));
            // Backup verification reads the manifest at its own location.
            let backup = root.join("host-state.v1.backup.json");
            fs::write(&backup, dir.bytes()).unwrap();
            assert!(
                matches!(NativeHostStorage::read_manifest(&root, &backup, &mut Default::default()),
                Err(e) if e.kind == "native_storage_version")
            );
            assert_eq!(fs::read(&backup).unwrap(), dir.bytes());
            fs::remove_file(&backup).unwrap();
            #[cfg(feature = "native-host")]
            {
                assert_eq!(
                    NativeHostStorage::inspect(&root).unwrap_err().kind,
                    error.kind
                );
                assert_eq!(
                    NativeHostStorage::open_for_import(&root).unwrap_err().kind,
                    error.kind
                );
            }
            assert_eq!(
                tree::data_tree(&root, None, true).unwrap(),
                before,
                "v{version} {field}"
            );
        }
    }
}

#[test]
fn interrupted_recovery_checks_the_contents_of_a_complete_legacy_copy() {
    // Only v1-v4 are possible sources for the v5 statistics upgrade.
    for version in 1..=4 {
        for marked in [false, true] {
            let source = Fixture::new();
            source.seed(version);
            if marked {
                inject(&source, "current_item", json!(local()));
            }
            let dir = Fixture::new();
            let root = dir.dir();
            let copies = root.join(COPIES);
            let staging = copies.join("staging");
            fs::create_dir_all(&staging).unwrap();
            tree::snapshot(&source.dir(), Some(&staging), true).unwrap();
            let digest = tree::snapshot(&staging, None, true).unwrap().0;
            let name = format!(
                "pre-stats-v{version}-{:x}-{:x}",
                Sha256::digest(source.bytes()),
                Sha256::digest(digest)
            );
            let copy = copies.join(&name);
            fs::rename(staging, &copy).unwrap();
            let stamp = tree::rollback_stamp(&copy).unwrap();
            fs::write(
                copies.join(format!(".{name}.owner")),
                format!("stats-upgrade-3 {name} 1 {stamp} 0"),
            )
            .unwrap();
            fs::write(root.join("host-state.upgrade"), name).unwrap();
            fs::write(root.join(CHECKPOINT_FILE), b"{").unwrap();
            let before = tree::data_tree(&root, None, true).unwrap();
            let result = NativeHostStorage::open(&root);
            if marked {
                assert_eq!(result.unwrap_err().kind, "native_storage_invalid");
                assert_eq!(tree::data_tree(&root, None, true).unwrap(), before);
            } else {
                drop(result.unwrap());
                assert_eq!(dir.bytes(), source.bytes(), "v{version} control");
            }
        }
    }
}

#[test]
fn interrupted_upgrade_never_rolls_back_a_v5_local_marker_even_with_an_invalid_id() {
    for source in ["control", "inline", "damaged-id", "archived", "room"] {
        let dir = Fixture::new();
        dir.seed(4);
        let root = dir.dir();
        let older = dir.bytes();
        drop(NativeHostStorage::open_mode(&root, Mode::Upgrade(None)).unwrap());
        let name = fs::read_dir(root.join(COPIES))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .find(|n| n.to_string_lossy().starts_with("pre-stats-v4-"))
            .unwrap();
        let name = name.to_str().unwrap();
        // Recreate the state before first successful startup. A copy with
        // a running retention clock is never used for interrupted recovery.
        let marker = root.join(COPIES).join(format!(".{name}.owner"));
        let text = fs::read_to_string(&marker).unwrap();
        let (stamp, _) = text.rsplit_once(' ').unwrap();
        fs::write(marker, format!("{stamp} 0")).unwrap();
        fs::write(root.join("host-state.upgrade"), name).unwrap();
        let path = root.join(CHECKPOINT_FILE);
        if source == "control" {
            // A genuinely interrupted write with the same verified copy
            // would be restored, proving the journal is active.
            fs::write(&path, b"{").unwrap();
            drop(NativeHostStorage::open(&root).unwrap());
            assert_eq!(dir.bytes(), older);
            continue;
        }
        let mut song = json!(local());
        if source != "inline" {
            song["media_source"]["file_id"] = json!("PRIVATE-BAD-ID");
        }
        match source {
            "archived" => inject(&dir, "session_archives", json!([{"items":[song]}])),
            "room" => {
                let m: Checkpoint = serde_json::from_slice(&dir.bytes()).unwrap();
                let bytes = m.records["stats_v2"]
                    .iter()
                    .flat_map(|f| fs::read(root.join("host-records").join(f)).unwrap())
                    .collect::<Vec<_>>();
                let mut records: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                let id = "77000000-0000-4000-8000-000000000001";
                let room = &mut records["state"]["room"];
                room["session_id"] = json!(id);
                room["rows"][id] = json!({
                    "event_id":id,"item_id":"item","incarnation":"incarnation",
                    "playback_generation":1, "requester_name":"Alice", "title":"LOCAL_TITLE",
                    "key":local().media_source.local_key(),"cover_url":"","owner_name":"","bvid":"",
                    "page":1,"started_ms":1000,"ended_ms":2000,"qualified":true
                });
                inject(&dir, "stats_v2", records);
            }
            _ => {
                let mut manifest: serde_json::Value = serde_json::from_slice(&dir.bytes()).unwrap();
                manifest["state"]["current_item"] = song;
                fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
            }
        }
        let before = tree::data_tree(&root, None, true).unwrap();
        for mode in [Mode::Stored, Mode::Upgrade(None)] {
            let error = NativeHostStorage::open_mode(&root, mode).unwrap_err();
            assert_eq!(error.kind, "native_storage_version", "{source}");
            assert!(!error.message.contains("PRIVATE-"));
            assert_eq!(
                tree::data_tree(&root, None, true).unwrap(),
                before,
                "{source}"
            );
        }
    }
}

#[test]
fn enabling_is_required_before_any_piece_is_written_and_never_drops_the_queue() {
    for version in 3..=5 {
        let dir = Fixture::new();
        let mut seed = network_library(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.save(seed.clone()).unwrap();
        let before = tree::data_tree(&dir.dir(), None, true).unwrap();
        let mut mixed = seed.clone();
        mixed.playlist.insert(0, local());
        assert_eq!(
            db.save(mixed.clone()).unwrap_err().kind,
            "native_storage_version"
        );
        assert_eq!(tree::data_tree(&dir.dir(), None, true).unwrap(), before);
        assert_eq!(db.enable_local_videos(&seed).unwrap(), version + 3);
        seed = mixed;
        db.save(seed.clone()).unwrap();
        drop(db);
        assert_eq!(
            NativeHostStorage::open(&dir.dir()).unwrap().1,
            Some(seed.clone())
        );
        #[cfg(feature = "native-host")]
        assert_eq!(
            NativeHostStorage::open_for_import(&dir.dir()).unwrap().1,
            Some(seed)
        );
    }
}

fn network_library(dir: &Fixture, version: u32) -> AppStateSeed {
    let mut seed = if version == 5 {
        dir.seed_v5(2)
    } else {
        dir.seed(version)
    };
    let url = "https://www.youtube.com/watch?v=YE7VzlLtp-4";
    let song = json!({
        "id":"youtube", "media_source":{"provider":"youtube","video_id":"YE7VzlLtp-4"},
        "original_url":url,"resolved_url":url,"title":"YT","display_title":"YT",
        "bvid":"","aid":0,"cid":0,"part_title":"","cover_url":"","embed_url":"",
        "selected_pages":[1],"available_pages":[1],"selected_cids":[0],"available_cids":[0]
    });
    seed.current_item = Some(serde_json::from_value(song).unwrap());
    seed.playlist = serde_json::from_value(json!([{
        "id":"waiting","bvid":"BV0000000001","aid":1,"cid":2,
        "original_url":"https://example.test/song","resolved_url":"https://example.test/song",
        "title":"例曲","display_title":"例曲","part_title":"P1","cover_url":"","embed_url":""
    }]))
    .unwrap();
    seed.history = serde_json::from_value(json!([{
        "key":"youtube:YE7VzlLtp-4","requested_at":2.5,"display_title":"YT",
        "original_url":url,"resolved_url":url
    }]))
    .unwrap();
    seed.session_history = seed.history.clone();
    let archive = crate::app_state::SessionArchiveSeed {
        file_name: "closed.json".into(),
        session_started_at: 0.0,
        items: seed.session_played.clone(),
    };
    seed.previous_session = Some(archive.clone());
    seed.session_archives = vec![archive.clone()];
    seed.backup = Some(crate::app_state::BackupSeed {
        stable_cycle_cursor: None,
        current_item: seed.current_item.clone(),
        playlist: seed.playlist.clone(),
        played_session: Some(archive),
        updated_at: 4.0,
    });
    seed
}

#[test]
fn network_only_checkpoint_and_every_piece_keep_their_original_bytes() {
    for version in 3..=5 {
        let dir = Fixture::new();
        let seed = network_library(&dir, version);
        let (mut db, _) = NativeHostStorage::open(&dir.dir()).unwrap();
        db.save(seed.clone()).unwrap();
        drop(db);
        let bytes = dir.bytes();
        let manifest: Checkpoint = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(manifest.schema_version, version);
        for name in manifest.records.values().flatten() {
            let piece = fs::read(dir.dir().join("host-records").join(name)).unwrap();
            assert_eq!(format!("{:x}.part", Sha256::digest(piece)), *name);
        }
        // Captured from a Host without local videos. The
        // manifest commits to the bytes of every content-addressed piece.
        let expected = match version {
            3 => "538b4ec03ef09d1dcdbce9f2f711b8716d9c3e943b982a855f49e5a1a8851dda",
            4 => "f3de5a3d877e3830e622e3ae50d85ba56473fcd62a4ec33e5ad9d35afe460402",
            5 => "fe2ab740c45d85c8920d1e9b980adcc1e650d4b197462f45bc70d4362039219c",
            _ => unreachable!(),
        };
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected);
        assert_eq!(NativeHostStorage::open(&dir.dir()).unwrap().1, Some(seed));
    }
}
