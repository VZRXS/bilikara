// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Restart policy belongs to AppState, not to a Tauri or Python adapter.
use super::*;
use crate::native_host_storage::{Mode, NativeHostStorage, NativeStorageError};

fn restart_item(item: &mut PlaylistItem) {
    if item.content.as_ref().is_some_and(|c| !c.checked) {
        item.content = None;
    }
    if let Some(check) = &mut item.content {
        // Imported snapshots cannot choose the external site offered by the UI.
        check.official_url = item
            .media_source
            .canonical_url()
            .unwrap_or_else(|| crate::native_video::official_video(&item.bvid, item.aid));
    }
    item.item_incarnation_id.clear();
    clear_committed_artifact(item, true);
    item.cache_status = default_cache_status();
    item.cache_progress = 0.0;
    item.cache_activity_at = 0.0;
    item.cache_message = default_cache_message();
    item.restore_content_failure();
}

fn restart_seed(seed: &mut AppStateSeed) {
    seed.current_item_started = false;
    seed.player_settings.local_av_delay_ms = 0;
    for item in seed.current_item.iter_mut().chain(seed.playlist.iter_mut()) {
        restart_item(item);
    }
    if let Some(backup) = &mut seed.backup {
        for item in backup
            .current_item
            .iter_mut()
            .chain(backup.playlist.iter_mut())
        {
            restart_item(item);
        }
    }
}

/// Desktop import uses the same restart invalidation and seed contract, without
/// constructing another AppState or trusting saved media paths.
#[cfg(feature = "native-host")]
pub(crate) fn prepare_import(mut seed: AppStateSeed) -> Result<AppStateSeed, String> {
    if let Some(stats) = &mut seed.stats_v2 {
        stats.reset_sharing();
    }
    seed.playback_mode = default_playback_mode();
    let mut seen = HashSet::new();
    seed.session_users = seed
        .session_users
        .iter()
        .map(|name| normalize_session_user_name(name))
        .filter(|name| !name.is_empty() && seen.insert(name.clone()))
        .take(MAX_SESSION_USERS)
        .collect();
    let settings = &mut seed.player_settings;
    settings.volume_percent = settings.volume_percent.clamp(0, 100);
    settings.key_shift = settings.key_shift.clamp(MIN_KEY_SHIFT, MAX_KEY_SHIFT);
    settings.song_advance_delay_seconds = settings
        .song_advance_delay_seconds
        .clamp(0, MAX_SONG_ADVANCE_DELAY_SECONDS);
    settings.global_av_delay_ms = settings.global_av_delay_ms.clamp(
        -bilikara_rust::MAX_AV_DELAY_MS,
        bilikara_rust::MAX_AV_DELAY_MS,
    );
    restart_seed(&mut seed);
    validate_seed(&seed).map_err(|_| "Invalid desktop state contract".to_owned())?;
    Ok(seed)
}

impl AppStateData {
    pub(super) fn native_checkpoint(&self) -> AppStateSeed {
        let mut seed = AppStateSeed {
            stats_v2: self.stats_v2.clone(),
            user_sync: self.user_sync.checkpoint(),
            last_playback_generation: self.playback_generation,
            queue_departures: self.queue_departures.clone(),
            stable_cycle_cursor: self.stable_cycle_cursor.clone(),
            automatic_volume: self.automatic_volume.clone(),
            playback_mode: self.playback_mode.clone(),
            player_settings: self.player_settings.clone(),
            current_item: self.current_item.clone(),
            current_item_started: false,
            playlist: self.playlist.clone(),
            history: self.history.clone(),
            session_history: self.session_history.clone(),
            session_users: self.session_users.clone(),
            session_user_ids: self.session_user_ids.clone(),
            session_join_order: Some(self.session_join_order.clone()),
            requester_user_ids: self.requester_user_ids.clone(),
            remote_identities: self.remote_identities.clone(),
            gatcha_pool_preferences: self.gatcha_pool_preferences.clone(),
            session_started_at: self.session_started_at,
            session_played_file: self.session_played_file.clone(),
            session_played: self.session_played.clone(),
            session_archives: self.session_archives.clone(),
            previous_session: self.previous_session.clone(),
            backup: self.backup.clone(),
            updated_at: self.updated_at,
        };
        restart_seed(&mut seed);
        seed
    }

    fn save_native_checkpoint(
        &self,
        storage: &mut NativeHostStorage,
        pacing: Option<&mut cast::pacing::Storage>,
    ) -> Result<(), NativeStorageError> {
        let mut checkpoint = self.native_checkpoint();
        if let Some(store) = pacing {
            store.migrate(&mut checkpoint.player_settings);
        }
        storage.save(checkpoint)
    }
}

impl AppState {
    #[cfg(feature = "native-host")]
    pub(crate) fn verify_export_checkpoint(&mut self) -> Result<(), NativeStorageError> {
        if let Some(storage) = &mut self.native_storage {
            storage.verify_all()?;
        }
        Ok(())
    }
    #[cfg(feature = "native-host")]
    pub(crate) fn initialize_native_startup(
        &mut self,
        directory: &Path,
        initial: AppStateSeed,
    ) -> AppStateResponse {
        if self.data.is_some() {
            return self.initialize_native(directory, initial);
        }
        self.native_startup_pending = true;
        let response = self.initialize_native(directory, initial);
        if response.error().is_some() {
            self.native_startup_pending = false;
        }
        response
    }

    #[cfg(feature = "native-host")]
    pub(crate) fn commit_native_startup(&mut self) -> AppStateResponse {
        if self.native_startup_pending {
            let Some(data) = self.data.as_ref() else {
                return uninitialized_response();
            };
            let Some(storage) = self.native_storage.as_mut() else {
                return invalid_request_response(
                    "native_storage_conflict",
                    "Native startup has no persistence owner",
                );
            };
            if let Err(error) =
                data.save_native_checkpoint(storage, self.cast_pacing_storage.as_mut())
            {
                return storage_error_response(error);
            }
            self.native_startup_pending = false;
            if let Some(store) = &mut self.cast_pacing_storage {
                store.ready(data.cast_pacing);
            }
            #[cfg(feature = "native-host")]
            if let Some(store) = self.cast_session_ends.as_ref() {
                store.set_ready();
            }
            if self.cast_startup_dirty {
                if let Some(storage) = &self.cast_storage
                    && storage.save(&data.cast).is_err()
                {
                    eprintln!(
                        "[cast-storage] startup preferences unavailable; preserving original file"
                    );
                }
                self.cast_startup_dirty = false;
            }
        }
        self.execute(AppStateRequest::Snapshot {
            schema_version: SCHEMA_VERSION,
        })
    }

    pub(super) fn initialize_native(
        &mut self,
        directory: &Path,
        initial: AppStateSeed,
    ) -> AppStateResponse {
        #[cfg(feature = "native-host")]
        if let Some(account) = self.upgrade_account.take() {
            return self.initialize_mode(directory, initial, Mode::Upgrade(Some(&account)));
        }
        self.initialize_mode(directory, initial, Mode::Stored)
    }

    #[cfg(feature = "native-host")]
    pub(crate) fn storage_directory(&self) -> Option<&Path> {
        Some(self.native_storage.as_ref()?.directory())
    }

    /// The upgrade that this start gave up, in the words for the user.
    #[cfg(feature = "native-host")]
    pub(crate) fn upgrade_notice(&self) -> Option<&'static str> {
        use crate::native_host_storage::upgrade::Reason;
        let reason = self.native_storage.as_ref()?.upgrade_failure()?;
        Some(match reason {
            Reason::StorageFull => {
                "K 歌统计这次没有升级成功（磁盘空间不足），已照旧使用原来的格式，记录没有改动，下次启动会再试"
            }
            Reason::PermissionDenied => {
                "K 歌统计这次没有升级成功（没有写入权限），已照旧使用原来的格式，记录没有改动，下次启动会再试"
            }
            Reason::Busy => {
                "K 歌统计这次没有升级成功（文件被其他程序占用），已照旧使用原来的格式，记录没有改动，下次启动会再试"
            }
            Reason::Other => {
                "K 歌统计这次没有升级成功，已照旧使用原来的格式，记录没有改动，下次启动会再试"
            }
        })
    }

    pub(crate) fn initialize_mode(
        &mut self,
        directory: &Path,
        initial: AppStateSeed,
        mode: Mode,
    ) -> AppStateResponse {
        if self.data.is_some() {
            return if self
                .native_storage
                .as_ref()
                .is_some_and(|storage| storage.is_directory(directory))
            {
                self.execute(AppStateRequest::Snapshot {
                    schema_version: SCHEMA_VERSION,
                })
            } else {
                invalid_request_response(
                    "native_storage_conflict",
                    "AppState is already initialized with a different persistence owner",
                )
            };
        }
        #[cfg(feature = "native-host")]
        let opened_at = std::time::Instant::now();
        let (storage, loaded) = match NativeHostStorage::open_mode(directory, mode) {
            Ok(value) => value,
            Err(error) => return storage_error_response(error),
        };
        let needs_session_choice = loaded.as_ref().is_some_and(|seed| {
            seed.current_item.is_some()
                || !seed.playlist.is_empty()
                || !seed.session_users.is_empty()
                || !seed.session_played.is_empty()
                || !seed.session_history.is_empty()
        });
        #[cfg(test)]
        let upgrading = loaded.as_ref().is_some_and(|s| s.stats_v2.is_none());
        #[cfg(not(test))]
        let upgrading = false;
        let mut seed = loaded.unwrap_or(initial);
        // Validate before normalization. A malformed saved file is not a new
        // installation, and must never be overwritten by an empty default seed.
        if let Err(error) = validate_seed(&seed) {
            return execute_error_response(error);
        }
        #[cfg(test)]
        if matches!(mode, Mode::IsolatedV5) {
            seed.stats_v2.get_or_insert_default();
        }
        if let Some(stats) = &mut seed.stats_v2 {
            stats.reset_sharing();
            stats.initialize(upgrading);
            seed.user_sync.items.clear();
        }
        restart_seed(&mut seed);
        #[cfg(feature = "native-host")]
        seed.user_sync.loaded_accounts(opened_at);
        #[cfg(feature = "native-host")]
        super::native_session::bound_saved_remote_state(&mut seed);
        self.native_storage = Some(storage);
        self.cast_pacing_storage = Some(cast::pacing::Storage::new(directory));
        let response = self.initialize_once(seed);
        if response.error().is_some() {
            self.native_storage = None;
            self.cast_pacing_storage = None;
        } else if let Some(data) = self.data.as_mut() {
            // Process-local decision, never persisted as an already answered
            // prompt. Reloading a WebView/re-entering initialization is not a
            // new launch; reopening the checkpoint in a new process is.
            data.native_session_choice_pending = needs_session_choice;
            let (storage, preferences) = cast::storage::Storage::load(directory);
            data.cast = preferences;
            self.cast_storage = Some(storage);
            // The data directory is owned now. The store's writer reads and
            // writes its file outside this lock.
            #[cfg(feature = "native-host")]
            {
                self.cast_session_ends = Some(cast::session_ends::Store::open(
                    directory,
                    !self.native_startup_pending,
                ));
            }
        }
        response
    }

    pub(super) fn persist_native(&mut self, next: &AppStateData) -> Result<(), NativeStorageError> {
        // The dedicated toggle command changes only this Host preference.
        // Publish before committing memory, without touching the checkpoint.
        if let Some(store) = &mut self.cast_pacing_storage
            && self
                .data
                .as_ref()
                .is_some_and(|old| old.cast_pacing != next.cast_pacing)
        {
            return store.change(next.cast_pacing, self.native_startup_pending);
        }
        if self.native_startup_pending {
            // Startup workers can update AppState before Ready. The final
            // startup commit saves their latest authoritative checkpoint once.
            return Ok(());
        }
        if let Some(storage) = self.native_storage.as_mut() {
            next.save_native_checkpoint(storage, self.cast_pacing_storage.as_mut())?;
            // Direct initialization has no pending Ready phase. Also retry
            // a deferred optional write after a transient startup IO error.
            if let Some(store) = &mut self.cast_pacing_storage {
                store.ready(next.cast_pacing);
            }
        }
        Ok(())
    }
}

pub(super) fn storage_error_response(error: NativeStorageError) -> AppStateResponse {
    AppStateResponse::Failure(AppStateFailure {
        schema_version: SCHEMA_VERSION,
        status: "persistence_error",
        error: AppStateError {
            kind: error.kind.to_owned(),
            message: error.message,
            details: Some(error.details),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static DIRECTORY_ID: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "bilikara-native-storage-test-{}-{}",
                std::process::id(),
                DIRECTORY_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn bytes(&self) -> Vec<u8> {
            fs::read(self.0.join("host-state.json")).unwrap()
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn seed() -> AppStateSeed {
        serde_json::from_value(json!({
            "session_started_at": 10, "updated_at": 10,
            "session_played_file": "native-session.json", "session_users": ["Alice"]
        }))
        .unwrap()
    }

    fn played() -> SessionPlayedEntry {
        serde_json::from_value(json!({"key":"song:1", "item_id":"song", "display_title":"Song", "title":"Song", "part_title":"P1", "original_url":"https://example.test/video", "resolved_url":"https://example.test/video?p=1", "bvid":"BV1z84y1p7oS", "aid":1, "cid":2, "page":1, "played_at":10})).unwrap()
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn failed_native_startup_keeps_the_checkpoint_and_generation_until_commit() {
        let directory = TestDirectory::new();
        let mut first = AppState::default();
        let mut initial = seed();
        initial.last_playback_generation = 13;
        assert_eq!(
            snapshot(first.initialize_native(&directory.0, initial)).playback_generation,
            14
        );
        drop(first);
        let before = directory.bytes();

        let mut app = AppState::default();
        let pending = snapshot(app.initialize_native_startup(&directory.0, seed()));
        assert_eq!(pending.playback_generation, 15);
        assert_eq!(directory.bytes(), before);
        assert_eq!(
            snapshot(app.initialize_native_startup(&directory.0, seed())),
            pending
        );
        snapshot(app.execute(AppStateRequest::SetVolume {
            schema_version: 1,
            volume_percent: 35,
            expected_item_incarnation_id: None,
            now: 20.0,
        }));
        assert_eq!(directory.bytes(), before);
        app.execute(AppStateRequest::Shutdown { schema_version: 1 });
        assert!(app.native_storage.is_none());
        assert!(!app.native_startup_pending);
        assert_eq!(directory.bytes(), before);

        let restored = snapshot(app.initialize_native_startup(&directory.0, seed()));
        assert_eq!(restored.playback_generation, 15);
        assert_eq!(restored.player_settings.volume_percent, 100);
        assert_eq!(directory.bytes(), before);
        snapshot(app.commit_native_startup());
        assert_eq!(saved(&directory).last_playback_generation, 15);
        assert!(!app.native_startup_pending);
        snapshot(app.execute(AppStateRequest::SetVolume {
            schema_version: 1,
            volume_percent: 45,
            expected_item_incarnation_id: None,
            now: 21.0,
        }));
        assert_eq!(saved(&directory).player_settings.volume_percent, 45);
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn fresh_native_startup_writes_its_first_checkpoint_only_on_commit() {
        let directory = TestDirectory::new();
        let mut app = AppState::default();
        let pending = snapshot(app.initialize_native_startup(&directory.0, seed()));
        assert_eq!(pending.playback_generation, 1);
        assert!(!directory.0.join("host-state.json").exists());
        assert_eq!(snapshot(app.commit_native_startup()), pending);
        let committed = directory.bytes();
        assert_eq!(saved(&directory).last_playback_generation, 1);
        assert_eq!(snapshot(app.commit_native_startup()), pending);
        assert_eq!(directory.bytes(), committed);
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn cast_preferences_wait_for_ready_and_failed_startup_discards_pending_changes() {
        use super::cast::{Device, Mode};
        let directory = TestDirectory::new();
        let path = directory.0.join("cast-devices.json");
        let key = "0123456789abcdef0123456789abcdef";
        let mut app = AppState::default();
        let revision = snapshot(app.initialize_native_startup(&directory.0, seed())).revision;
        app.cast_set_device(
            key,
            revision,
            Device {
                mode: Mode::Live,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!path.exists());
        assert!(!directory.0.join("cast-devices.pending").exists());
        app.execute(AppStateRequest::Shutdown { schema_version: 1 });
        let revision = snapshot(app.initialize_native_startup(&directory.0, seed())).revision;
        assert!(app.cast_preferences().unwrap().devices.is_empty());
        app.cast_set_device(
            key,
            revision,
            Device {
                mode: Mode::File,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!path.exists());
        snapshot(app.commit_native_startup());
        let stored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored["devices"][key]["mode"], "file");
        assert!(!String::from_utf8_lossy(&directory.bytes()).contains("\"cast\""));
        app.execute(AppStateRequest::Shutdown { schema_version: 1 });
        std::fs::write(&path, b"{broken").unwrap();
        let revision = snapshot(app.initialize_native_startup(&directory.0, seed())).revision;
        assert_eq!(
            app.cast_set_device(key, revision, Device::default())
                .unwrap_err()
                .code,
            "persistence_error"
        );
        snapshot(app.commit_native_startup());
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn opening_old_checkpoint_bounds_devices_without_discarding_user_configuration() {
        let directory = TestDirectory::new();
        let mut initial = seed();
        for index in 0..300 {
            initial
                .remote_identities
                .insert(format!("{index:064x}"), "Alice".into());
            initial
                .gatcha_pool_preferences
                .insert(format!("user:{index}"), json!({"updated_at":index}));
        }
        let (mut storage, _) = NativeHostStorage::open(&directory.0).unwrap();
        storage.save(initial).unwrap();
        drop(storage);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        let data = app.data.as_ref().unwrap();
        assert_eq!(data.remote_identities.len(), 256);
        assert_eq!(data.gatcha_pool_preferences.len(), 300);
        let saved = app
            .native_storage
            .as_ref()
            .unwrap()
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(saved.remote_identities.len(), 256);
        assert_eq!(saved.gatcha_pool_preferences.len(), 300);
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn personal_pool_preferences_survive_restart_and_reset_all_users() {
        let directory = TestDirectory::new();
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        app.native_save_pool_config(
            "user:Alice".into(),
            json!({"uid_weight":0,"favlist_weight":100}),
        )
        .unwrap();
        app.native_save_pool_config(
            "user:Bob".into(),
            json!({"uid_weight":100,"favlist_weight":0}),
        )
        .unwrap();
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        assert_eq!(
            app.native_pool_config("user:Alice", &Value::Null)["uid_weight"],
            0
        );
        assert_eq!(
            app.native_pool_config("user:Bob", &Value::Null)["uid_weight"],
            100
        );
        snapshot(app.execute(AppStateRequest::ResetRuntime {
            schema_version: 1,
            new_session: SessionArchiveSeed {
                file_name: "reset.json".into(),
                session_started_at: 20.0,
                items: vec![],
            },
            now: 20.0,
        }));
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        assert_eq!(
            app.native_pool_config("user:Alice", &json!({"uid_weight":0}))["uid_weight"],
            50
        );
        assert_eq!(
            app.native_pool_config("user:Bob", &json!({"uid_weight":0}))["uid_weight"],
            50
        );
    }

    #[test]
    fn default_audio_track_checkpoint_and_queue_restore() {
        let directory = TestDirectory::new();
        let mut initial = serde_json::to_value(seed()).unwrap();
        initial["player_settings"]
            .as_object_mut()
            .unwrap()
            .remove("default_audio_track");
        initial["backup"] = json!({"current_item":item("backup"),"updated_at":10});
        let mut backup_with_host_setting = initial["backup"].clone();
        backup_with_host_setting["default_audio_track"] = json!("prefer_off_vocal");
        assert!(serde_json::from_value::<BackupSeed>(backup_with_host_setting).is_err());
        fs::write(
            directory.0.join("host-state.json"),
            serde_json::to_vec(&json!({"schema_version":1,"state":initial})).unwrap(),
        )
        .unwrap();
        let mut app = AppState::default();
        let before = snapshot(app.initialize_native(&directory.0, seed()));
        assert_eq!(
            before.player_settings.default_audio_track,
            DefaultAudioTrack::Default
        );
        for invalid in [
            json!("off"),
            json!(null),
            json!(false),
            json!(1),
            json!({"prefer_off_vocal":null}),
        ] {
            assert!(serde_json::from_value::<AppStateRequest>(json!({
                "command":"set_default_audio_track","schema_version":1,"now":20,"default_audio_track":invalid
            })).is_err());
            assert!(
                serde_json::from_value::<PlayerSettingsSeed>(
                    json!({"default_audio_track":invalid})
                )
                .is_err()
            );
        }
        let changed = snapshot(app.execute(AppStateRequest::SetDefaultAudioTrack {
            schema_version: 1,
            default_audio_track: DefaultAudioTrack::PreferOffVocal,
            now: 20.0,
        }));
        assert_eq!(before.playback_generation, changed.playback_generation);
        assert_eq!(changed.history, before.history);
        assert_eq!(changed.playlist, before.playlist);
        assert!(changed.backup.available);
        let restored = snapshot(app.execute(AppStateRequest::RestoreBackup {
            schema_version: 1,
            reset_av_delay: false,
            now: 21.0,
        }));
        assert_eq!(restored.current_item.unwrap().id, "backup");
        assert_eq!(
            restored.player_settings.default_audio_track,
            DefaultAudioTrack::PreferOffVocal
        );
        assert_eq!(
            saved(&directory).player_settings.default_audio_track,
            DefaultAudioTrack::PreferOffVocal
        );
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        assert_eq!(
            resolve_session(&mut app, true)
                .player_settings
                .default_audio_track,
            DefaultAudioTrack::PreferOffVocal
        );
    }

    #[test]
    fn version_one_checkpoint_upgrades_without_losing_records() {
        let directory = TestDirectory::new();
        fs::create_dir_all(&directory.0).unwrap();
        let mut initial = seed();
        initial.session_played = vec![played()];
        initial.session_archives = (0..1001)
            .map(|n| SessionArchiveSeed {
                file_name: format!("closed-{n}.json"),
                session_started_at: 1.0,
                items: vec![played()],
            })
            .collect();
        fs::write(
            directory.0.join("host-state.json"),
            serde_json::to_vec(&json!({"schema_version":1,"state":initial})).unwrap(),
        )
        .unwrap();
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        snapshot(app.execute(AppStateRequest::AddSessionUser {
            schema_version: 1,
            name: "Bob".into(),
            now: 20.0,
        }));
        drop(app);
        let manifest: Value =
            serde_json::from_slice(&fs::read(directory.0.join("host-state.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["schema_version"], 3);
        let saved = saved(&directory);
        assert_eq!(saved.session_archives, initial.session_archives);
        assert_eq!(saved.session_played, initial.session_played);
        assert_eq!(saved.session_users, vec!["Alice", "Bob"]);
    }

    #[test]
    fn join_order_migrates_old_rosters_and_keeps_the_next_number_across_restart() {
        let directory = TestDirectory::new();
        let mut initial = seed();
        initial.session_users = vec!["Bob".into(), "Alice".into(), "Carol".into()];
        fs::write(
            directory.0.join("host-state.json"),
            serde_json::to_vec(&json!({"schema_version":1,"state":initial})).unwrap(),
        )
        .unwrap();
        let mut app = AppState::default();
        let first = snapshot(app.initialize_native(&directory.0, seed()));
        assert_eq!(json!(first.session_user_entries)[1]["join_order"], 1);
        let run = |app: &mut AppState, mut v: Value| {
            v["schema_version"] = json!(1);
            snapshot(app.execute(serde_json::from_value(v).unwrap()))
        };
        run(
            &mut app,
            json!({"command":"remove_session_user","name":"Carol","now":11.0}),
        );
        let moved = run(
            &mut app,
            json!({"command":"move_session_user_to_index","name":"Alice","target_index":0,"now":12.0}),
        );
        assert_eq!(json!(moved.session_user_entries)[0]["join_order"], 1);
        drop(app);
        let mut app = AppState::default();
        let restart = snapshot(app.initialize_native(&directory.0, seed()));
        assert_eq!(restart.session_user_entries, moved.session_user_entries);
        let joined = run(
            &mut app,
            json!({"command":"add_session_user","name":"Carol","now":13.0}),
        );
        assert_eq!(json!(joined.session_user_entries)[2]["join_order"], 3);
        let cleared = run(
            &mut app,
            json!({"command":"resolve_native_session","continue_previous":false,
          "new_session":{"file_name":"fresh.json","session_started_at":14.0},"now":14.0}),
        );
        assert!(cleared.session_user_entries.is_empty());
        let first = run(
            &mut app,
            json!({"command":"add_session_user","name":"Dana","now":15.0}),
        );
        assert_eq!(json!(first.session_user_entries)[0]["join_order"], 0);
    }

    #[test]
    fn reset_retains_closed_and_current_played_records_after_restart() {
        let directory = TestDirectory::new();
        let mut initial = seed();
        initial.current_item = Some(item("queued"));
        initial.session_played = vec![played()];
        initial.session_archives = vec![SessionArchiveSeed {
            file_name: "closed.json".into(),
            session_started_at: 1.0,
            items: vec![played()],
        }];
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, initial.clone()));
        snapshot(app.execute(AppStateRequest::ResetRuntime {
            schema_version: 1,
            new_session: SessionArchiveSeed {
                file_name: "reset.json".into(),
                session_started_at: 20.0,
                items: vec![],
            },
            now: 20.0,
        }));
        drop(app);
        let mut app = AppState::default();
        let restored = snapshot(app.initialize_native(&directory.0, seed()));
        assert!(
            restored.current_item.is_none()
                && restored.playlist.is_empty()
                && restored.session_users.is_empty()
        );
        assert_eq!(restored.session_played, initial.session_played);
        assert_eq!(saved(&directory).session_archives, initial.session_archives);
        assert_eq!(
            saved(&directory).session_played_file,
            initial.session_played_file
        );
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn native_previous_session_uses_checkpoint_archive_and_can_be_closed_again() {
        let directory = TestDirectory::new();
        let archive = SessionArchiveSeed {
            file_name: "previous.json".into(),
            session_started_at: 1.0,
            items: vec![played()],
        };
        let mut initial = seed();
        initial.previous_session = Some(archive.clone());
        initial.session_archives = vec![archive.clone()];
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, initial));
        let result = app
            .native_execute(AppStateRequest::ContinuePreviousSession {
                schema_version: 1,
                archive: None,
                now: 20.0,
            })
            .unwrap();
        assert_eq!(result["changed"], true);
        let restored = app.native_core_snapshot().unwrap();
        assert_eq!(restored.session_played, archive.items);
        assert!(!restored.previous_session.available);
        assert!(saved(&directory).session_archives.is_empty());
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        resolve_session(&mut app, false);
        assert_eq!(saved(&directory).session_archives, [archive]);
    }

    #[test]
    fn local_av_delay_is_not_written_but_global_and_lock_survive() {
        let directory = TestDirectory::new();
        let mut initial = seed();
        initial.player_settings.global_av_delay_ms = 120;
        initial.player_settings.local_av_delay_ms = 300;
        initial.player_settings.av_delay_locked = true;
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, initial));
        assert_eq!(saved(&directory).player_settings.local_av_delay_ms, 0);
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        let settings = &app.data.as_ref().unwrap().player_settings;
        assert_eq!(settings.local_av_delay_ms, 0);
        assert_eq!(settings.global_av_delay_ms, 120);
        assert!(settings.av_delay_locked);
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn import_normalizes_legacy_names_and_settings_without_changing_checkpoint_validation() {
        let mut initial = seed();
        initial.playback_mode = "online".into();
        initial.session_users = vec![" A  b ".into(), "A b".into(), " ".into()];
        initial.player_settings.volume_percent = 150;
        initial.player_settings.key_shift = -99;
        initial.player_settings.song_advance_delay_seconds = 100;
        initial.player_settings.global_av_delay_ms = 9000;
        assert!(validate_seed(&initial).is_err());
        let imported = prepare_import(initial).unwrap();
        assert_eq!(imported.session_users, ["A b"]);
        assert_eq!(imported.playback_mode, "local");
        assert_eq!(imported.player_settings.volume_percent, 100);
        assert_eq!(imported.player_settings.key_shift, -6);
        assert_eq!(imported.player_settings.song_advance_delay_seconds, 30);
        assert_eq!(imported.player_settings.global_av_delay_ms, 5000);
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn remote_registration_survives_continue_but_is_revoked_by_new_session() {
        use super::super::native_session::Identity;
        let directory = TestDirectory::new();
        let remote = Identity {
            token: "private-remote-token".into(),
            loopback: false,
            client: "phone".into(),
        };
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        app.native_join_remote("", remote.token.clone()).unwrap();
        app.native_register(&remote, &json!({"name":"Alice","claim":true}), false, 11.0)
            .unwrap();
        assert!(
            !String::from_utf8(directory.bytes())
                .unwrap()
                .contains(&remote.token)
        );
        assert!(
            !app.native_snapshot(true)
                .unwrap()
                .to_string()
                .contains("remote_identities")
        );
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        resolve_session(&mut app, true);
        assert_eq!(
            app.native_identity(&remote).unwrap()["name"],
            "Alice",
            "a still-open phone reconnects without navigating to /remote"
        );
        assert_eq!(
            app.native_join_remote(&remote.token, "unused".into())
                .unwrap(),
            remote.token
        );
        assert_eq!(app.native_identity(&remote).unwrap()["name"], "Alice");
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        resolve_session(&mut app, false);
        assert_eq!(
            app.native_join_remote(&remote.token, "new".into()).unwrap(),
            "new"
        );
        assert!(saved(&directory).remote_identities.is_empty());
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn ear_monitor_follows_the_registration_a_continued_session_shows() {
        use super::super::native_session::Identity;
        let directory = TestDirectory::new();
        let remote = Identity {
            token: "private-ear-remote-token".into(),
            loopback: false,
            client: "phone".into(),
        };
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        app.native_join_remote("", remote.token.clone()).unwrap();
        app.native_register(&remote, &json!({"name":"Alice","claim":true}), false, 11.0)
            .unwrap();
        assert!(app.native_ear_authorize(&remote).is_ok());
        drop(app);
        // The Host restarts and continues; the phone's page stays open and its
        // event stream reconnects without navigating to /remote.
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        resolve_session(&mut app, true);
        assert_eq!(app.native_identity(&remote).unwrap()["registered"], true);
        assert!(
            app.native_ear_authorize(&remote).is_ok(),
            "the Remote shows this device as registered, so its ear monitor is authorized"
        );
        drop(app);
        let mut app = AppState::default();
        snapshot(app.initialize_native(&directory.0, seed()));
        resolve_session(&mut app, false);
        assert_eq!(
            app.native_identity(&remote).unwrap_or_default()["registered"],
            Value::Null
        );
        let error = app.native_ear_authorize(&remote).unwrap_err();
        assert_eq!((error.status, error.code.as_str()), (403, "forbidden"));
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn content_gate_import_and_continue_preserve_pending_checks() {
        let directory = TestDirectory::new();
        let mut initial = seed();
        initial.current_item = Some(item("old"));
        let mut denied = item("blocked");
        denied.content = Some(ContentCheck {
            checked: true,
            code: Some("content_paid".into()),
            ..Default::default()
        });
        initial.playlist = vec![denied];
        let imported = prepare_import(initial).unwrap();
        assert!(imported.current_item.as_ref().unwrap().content.is_none());
        let mut first = AppState::default();
        snapshot(first.initialize_native(&directory.0, imported));
        drop(first);
        let mut second = AppState::default();
        snapshot(second.initialize_native(&directory.0, seed()));
        let continued = resolve_session(&mut second, true);
        assert!(continued.current_item.unwrap().content.is_none());
        assert_eq!(continued.playlist[0].cache_status, "failed");
        assert_eq!(continued.playlist[0].cache_message, "content_paid");
        assert!(
            continued.playlist[0]
                .content
                .as_ref()
                .unwrap()
                .official_url
                .starts_with("https://www.bilibili.com/video/")
        );
    }

    fn resolve_session(state: &mut AppState, continue_previous: bool) -> AppSnapshot {
        snapshot(state.execute(AppStateRequest::ResolveNativeSession {
            schema_version: 1,
            continue_previous,
            new_session: SessionArchiveSeed {
                file_name: "next-session.json".into(),
                session_started_at: 99.0,
                items: vec![],
            },
            now: 99.0,
        }))
    }

    #[test]
    fn session_choice_is_process_local_continue_preserves_state_and_new_clears_only_this_session() {
        let directory = TestDirectory::new();
        let mut initial = seed();
        initial.current_item = Some(item("current"));
        initial.playlist = vec![item("queued")];
        initial.player_settings.volume_percent = 64;
        initial.history = vec![serde_json::from_value(json!({
            "key":"song:1", "display_title":"Test song", "original_url":"https://example.test/video",
            "resolved_url":"https://example.test/video?p=1", "requested_at":10, "title":"Test song",
            "part_title":"P1", "requester_name":"Alice", "request_count":1
        })).unwrap()];
        initial.session_history = initial.history.clone();
        initial.session_played = vec![serde_json::from_value(json!({
            "key":"song:1", "item_id":"current", "display_title":"Test song", "title":"Test song", "part_title":"P1",
            "original_url":"https://example.test/video", "resolved_url":"https://example.test/video?p=1",
            "bvid":"BV1z84y1p7oS", "aid":1, "cid":2, "page":1, "played_at":10
        })).unwrap()];
        let mut first = AppState::default();
        snapshot(first.initialize_native(&directory.0, initial.clone()));
        assert!(!first.data.as_ref().unwrap().native_session_choice_pending);
        drop(first);

        let mut second = AppState::default();
        snapshot(second.initialize_native(&directory.0, seed()));
        assert!(second.data.as_ref().unwrap().native_session_choice_pending);
        let continued = resolve_session(&mut second, true);
        assert!(!second.data.as_ref().unwrap().native_session_choice_pending);
        assert_eq!(continued.session_users, initial.session_users);
        assert_eq!(continued.session_played, initial.session_played);
        assert_eq!(continued.playlist.len(), 1);
        assert_eq!(second.data.as_ref().unwrap().session_started_at, 10.0);
        // Duplicate/opposite UI submission must not accidentally erase a session.
        assert_eq!(resolve_session(&mut second, false), continued);
        snapshot(second.initialize_native(&directory.0, seed()));
        assert!(!second.data.as_ref().unwrap().native_session_choice_pending);
        drop(second);

        let mut third = AppState::default();
        let restored = snapshot(third.initialize_native(&directory.0, seed()));
        assert!(third.data.as_ref().unwrap().native_session_choice_pending);
        let fresh = resolve_session(&mut third, false);
        assert!(fresh.current_item.is_none() && fresh.playlist.is_empty());
        assert!(
            fresh.session_users.is_empty()
                && fresh.session_played.is_empty()
                && fresh.session_history.is_empty()
        );
        assert_eq!(fresh.history, initial.history);
        assert_eq!(
            third.data.as_ref().unwrap().player_settings,
            initial.player_settings
        );
        assert!(fresh.session_generation > restored.session_generation);
        assert_eq!(saved(&directory).session_played_file, "next-session.json");
        assert_eq!(saved(&directory).session_archives.len(), 1);
        assert_eq!(
            saved(&directory).session_archives[0].items,
            initial.session_played
        );
        drop(third);
        // An empty new session does not demand a pointless choice on next launch.
        let mut fourth = AppState::default();
        snapshot(fourth.initialize_native(&directory.0, seed()));
        assert!(!fourth.data.as_ref().unwrap().native_session_choice_pending);
        assert_eq!(
            fourth.data.as_ref().unwrap().session_archives[0].items,
            initial.session_played
        );
    }

    fn item(id: &str) -> PlaylistItem {
        serde_json::from_value(json!({
            "id": id, "original_url": "https://example.test/video", "resolved_url": "https://example.test/video?p=1",
            "bvid": "BV1z84y1p7oS", "aid": 1, "cid": 2, "title": "Test song", "part_title": "P1",
            "display_title": "Test song - P1", "cover_url": "", "embed_url": "", "requester_name": "Alice"
        })).unwrap()
    }

    #[cfg(feature = "native-host")]
    mod pacing {
        use super::*;

        const FILE: &str = "cast-download-pacing.json";

        fn command(enabled: bool, expected_version: u64) -> AppStateRequest {
            AppStateRequest::SetCastDownloadPacing {
                schema_version: 1,
                enabled,
                expected_version,
                now: 20.0,
            }
        }

        fn assert_pacing(response: AppStateResponse, enabled: bool, version: u64) {
            let settings = snapshot(response).player_settings;
            assert_eq!(settings.cast_download_pacing_enabled, enabled);
            assert_eq!(settings.cast_download_pacing_version, version);
        }

        fn legacy(directory: &TestDirectory, enabled: bool, version: u64) -> Vec<u8> {
            let mut app = AppState::default();
            let mut initial = seed();
            initial.session_played.push(played());
            snapshot(app.initialize_native(&directory.0, initial));
            drop(app);
            let mut checkpoint: Value = serde_json::from_slice(&directory.bytes()).unwrap();
            assert!(checkpoint["records"]["session_played"].is_array());
            let settings = &mut checkpoint["state"]["player_settings"];
            settings["cast_download_pacing_enabled"] = json!(enabled);
            settings["cast_download_pacing_version"] = json!(version);
            let bytes = serde_json::to_vec(&checkpoint).unwrap();
            fs::write(directory.0.join("host-state.json"), &bytes).unwrap();
            bytes
        }

        #[test]
        fn pacing_legacy_checkpoint_migrates_only_on_ready_and_reopens() {
            let dir = TestDirectory::new();
            let original = legacy(&dir, false, 7);
            let path = dir.0.join(FILE);
            let mut app = AppState::default();
            assert_pacing(app.initialize_native_startup(&dir.0, seed()), false, 7);
            assert_eq!(dir.bytes(), original);
            assert!(!path.exists());
            app.execute(AppStateRequest::Shutdown { schema_version: 1 });
            assert_eq!(dir.bytes(), original);
            assert!(!path.exists());
            assert_pacing(app.initialize_native_startup(&dir.0, seed()), false, 7);
            assert_pacing(app.commit_native_startup(), false, 7);
            assert_eq!(
                serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
                json!({"schema_version":1,"enabled":false,"version":7})
            );
            assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast"));
            assert_eq!(saved(&dir).session_played, vec![played()]);
            drop(app);
            let mut reopened = AppState::default();
            assert_pacing(reopened.initialize_native(&dir.0, seed()), false, 7);
            let clean = dir.bytes();
            assert_pacing(reopened.execute(command(true, 7)), true, 8);
            assert_eq!(clean, dir.bytes());
            drop(reopened);
            fs::write(dir.0.join("host-state.json"), original).unwrap();
            let mut app = AppState::default();
            assert_pacing(app.initialize_native(&dir.0, seed()), true, 8);
            assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast"));
        }

        #[test]
        fn pacing_failed_migration_reopens_with_legacy_value_and_retries() {
            for deferred in [true, false] {
                let dir = TestDirectory::new();
                legacy(&dir, false, 7);
                let path = dir.0.join(FILE);
                let pending = path.with_extension("pending");
                fs::create_dir(&pending).unwrap();
                let mut app = AppState::default();
                if deferred {
                    assert_pacing(app.initialize_native_startup(&dir.0, seed()), false, 7);
                    assert_pacing(app.commit_native_startup(), false, 7);
                } else {
                    assert_pacing(app.initialize_native(&dir.0, seed()), false, 7);
                }
                assert!(!path.exists());
                drop(app);

                fs::remove_dir(pending).unwrap();
                let mut reopened = AppState::default();
                assert_pacing(reopened.initialize_native_startup(&dir.0, seed()), false, 7);
                let settings = saved(&dir).player_settings;
                assert_eq!(settings.cast_download_pacing_enabled, Some(false));
                assert_eq!(settings.cast_download_pacing_version, Some(7));
                assert!(!path.exists());
                assert_pacing(reopened.commit_native_startup(), false, 7);
                assert_eq!(
                    serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap(),
                    json!({"schema_version":1,"enabled":false,"version":7})
                );
                assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast"));
                assert_eq!(saved(&dir).session_played, vec![played()]);
            }
        }

        #[test]
        fn pacing_migration_publishes_before_checkpoint_cleanup() {
            let dir = TestDirectory::new();
            let original = legacy(&dir, false, 7);
            let mut app = AppState::default();
            assert_pacing(app.initialize_native_startup(&dir.0, seed()), false, 7);
            // Only the old durable value may survive a failed Ready commit.
            assert_pacing(app.execute(command(true, 7)), true, 8);
            assert!(!dir.0.join(FILE).exists());
            let pending = dir.0.join("host-state.pending");
            fs::create_dir(&pending).unwrap();
            assert!(app.commit_native_startup().error().is_some());
            assert_eq!(dir.bytes(), original);
            assert_eq!(
                serde_json::from_slice::<Value>(&fs::read(dir.0.join(FILE)).unwrap()).unwrap(),
                json!({"schema_version":1,"enabled":false,"version":7})
            );
            drop(app);
            fs::remove_dir(pending).unwrap();
            let mut reopened = AppState::default();
            assert_pacing(reopened.initialize_native(&dir.0, seed()), false, 7);
            assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast"));
        }

        #[test]
        fn pacing_import_retains_legacy_preference_until_host_migration() {
            let dir = TestDirectory::new();
            let mut imported = seed();
            imported.player_settings.cast_download_pacing_enabled = Some(false);
            imported.player_settings.cast_download_pacing_version = Some(7);
            let (mut storage, _) = NativeHostStorage::open(&dir.0).unwrap();
            storage.save(prepare_import(imported).unwrap()).unwrap();
            drop(storage);
            assert!(!dir.0.join(FILE).exists());
            let mut app = AppState::default();
            assert_pacing(app.initialize_native(&dir.0, seed()), false, 7);
            assert!(dir.0.join(FILE).is_file());
            assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast"));
        }

        #[test]
        fn pacing_pending_change_is_deferred_and_checkpoint_never_contains_it() {
            let dir = TestDirectory::new();
            let path = dir.0.join(FILE);
            let mut app = AppState::default();
            assert_pacing(app.initialize_native_startup(&dir.0, seed()), true, 0);
            assert_pacing(app.execute(command(false, 0)), false, 1);
            assert!(!path.exists());
            assert!(!dir.0.join("host-state.json").exists());
            assert_pacing(app.commit_native_startup(), false, 1);
            assert!(path.is_file());
            assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast"));
            drop(app);
            let mut app = AppState::default();
            assert_pacing(app.initialize_native(&dir.0, seed()), false, 1);
            assert!(app.execute(command(true, 0)).error().is_some());
            assert_pacing(app.execute(command(true, 1)), true, 2);
        }

        #[test]
        fn pacing_failed_write_keeps_live_value_version_and_checkpoint() {
            let dir = TestDirectory::new();
            let mut app = AppState::default();
            assert_pacing(app.initialize_native(&dir.0, seed()), true, 0);
            let clean = dir.bytes();
            let pending = dir.0.join(FILE).with_extension("pending");
            fs::create_dir(&pending).unwrap();
            assert!(app.execute(command(false, 0)).error().is_some());
            assert_pacing(
                app.execute(AppStateRequest::Snapshot { schema_version: 1 }),
                true,
                0,
            );
            assert_eq!(clean, dir.bytes());
            fs::remove_dir(pending).unwrap();
            assert_pacing(app.execute(command(false, 0)), false, 1);
            assert_eq!(clean, dir.bytes());
        }

        #[test]
        fn pacing_corrupt_optional_preference_is_protected_not_fatal() {
            for broken in [
                b"{bad".as_slice(),
                br#"{"schema_version":1,"enabled":false,"version":9007199254740992}"#,
            ] {
                let dir = TestDirectory::new();
                let original = legacy(&dir, false, 3);
                let path = dir.0.join(FILE);
                fs::write(&path, broken).unwrap();
                let mut app = AppState::default();
                assert_pacing(app.initialize_native_startup(&dir.0, seed()), true, 0);
                assert_eq!(original, dir.bytes());
                assert_pacing(app.commit_native_startup(), true, 0);
                assert!(app.execute(command(false, 0)).error().is_some());
                assert_pacing(
                    app.execute(AppStateRequest::Snapshot { schema_version: 1 }),
                    true,
                    0,
                );
                assert_eq!(fs::read(path).unwrap(), broken);
                assert!(!String::from_utf8_lossy(&dir.bytes()).contains("cast"));
            }
        }
    }

    fn snapshot(response: AppStateResponse) -> AppSnapshot {
        response
            .snapshot()
            .unwrap_or_else(|| panic!("Native state failed: {:?}", response.error()))
            .clone()
    }

    fn saved(directory: &TestDirectory) -> AppStateSeed {
        let checkpoint: Value = serde_json::from_slice(&directory.bytes()).unwrap();
        let mut state = checkpoint["state"].clone();
        if let Some(fields) = checkpoint["records"].as_object() {
            for (field, files) in fields {
                let bytes: Vec<u8> = files
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|file| {
                        fs::read(
                            directory
                                .0
                                .join("host-records")
                                .join(file.as_str().unwrap()),
                        )
                        .unwrap()
                    })
                    .collect();
                state[field] = serde_json::from_slice(&bytes).unwrap();
            }
        }
        serde_json::from_value(state).unwrap()
    }

    #[test]
    fn content_gate_review_restart_only_preserves_explicit_refusals() {
        for code in [
            "content_no_media",
            "content_youtube_restricted",
            "content_duration_mismatch",
            "content_preview",
        ] {
            let mut song = item("queued");
            song.content = Some(ContentCheck {
                checked: true,
                code: Some(code.into()),
                ..Default::default()
            });
            restart_item(&mut song);
            let confirmed = code == "content_preview";
            assert_eq!(
                song.cache_status,
                if confirmed { "failed" } else { "pending" },
                "{code}"
            );
            assert_eq!(
                song.content.unwrap().code.as_deref(),
                confirmed.then_some(code)
            );
        }
    }

    #[test]
    fn restart_policy_preserves_page_selection_but_strips_artifacts_from_live_items_and_backups() {
        let mut queued = item("queued");
        queued.page = 2;
        queued.selected_pages = vec![2, 3];
        queued.manual_selection = true;
        queued.cache_status = "ready".into();
        queued.cache_message = "Ready".into();
        queued.cache_progress = 100.0;
        queued.item_incarnation_id = "old-incarnation".into();
        queued.artifact_set_id = "old-artifact".into();
        queued.artifact_relative_directory = "old-directory".into();
        queued.video_relative_path = "old-video.mp4".into();
        queued.video_media_url = "/old-media".into();
        queued.audio_variants = vec![Map::new()];
        queued.selected_audio_variant_id = "old-audio".into();
        let mut initial = seed();
        initial.current_item_started = true;
        initial.current_item = Some(queued.clone());
        initial.playlist = vec![queued.clone()];
        initial.backup = Some(BackupSeed {
            stable_cycle_cursor: None,
            current_item: Some(queued.clone()),
            playlist: vec![queued],
            played_session: None,
            updated_at: 10.0,
        });
        restart_seed(&mut initial);
        assert!(!initial.current_item_started);
        let backup = initial.backup.as_ref().unwrap();
        for restored in initial
            .current_item
            .iter()
            .chain(&initial.playlist)
            .chain(&backup.current_item)
            .chain(&backup.playlist)
        {
            assert_eq!(restored.page, 2);
            assert_eq!(restored.selected_pages, [2, 3]);
            assert!(restored.manual_selection);
            assert_eq!(restored.cache_status, "pending");
            assert_eq!(restored.cache_progress, 0.0);
            assert_eq!(restored.cache_message, default_cache_message());
            assert!(restored.item_incarnation_id.is_empty());
            assert!(restored.artifact_set_id.is_empty());
            assert!(restored.artifact_relative_directory.is_empty());
            assert!(restored.video_relative_path.is_empty());
            assert!(restored.video_media_url.is_empty());
            assert!(restored.audio_variants.is_empty());
            assert!(restored.selected_audio_variant_id.is_empty());
        }
    }

    #[test]
    fn discarded_backup_stays_discarded_after_reopening_the_host() {
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        let mut initial = seed();
        initial.backup = Some(BackupSeed {
            stable_cycle_cursor: None,
            current_item: Some(item("backup")),
            playlist: vec![],
            played_session: None,
            updated_at: 10.0,
        });
        snapshot(state.initialize_native(&directory.0, initial));
        snapshot(state.execute(AppStateRequest::DiscardBackup {
            schema_version: 1,
            new_session: SessionArchiveSeed {
                file_name: "discarded.json".into(),
                session_started_at: 20.0,
                items: vec![],
            },
            now: 20.0,
        }));
        drop(state);
        let mut second = AppState::default();
        snapshot(second.initialize_native(&directory.0, seed()));
        assert!(second.data.as_ref().unwrap().backup.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_checkpoint_is_not_treated_as_a_new_installation() {
        let directory = TestDirectory::new();
        let target = directory.0.join("absent.json");
        std::os::unix::fs::symlink(&target, directory.0.join("host-state.json")).unwrap();
        let mut state = AppState::default();
        assert_eq!(
            state
                .initialize_native(&directory.0, seed())
                .error()
                .unwrap()
                .kind,
            "native_storage_invalid"
        );
        assert!(state.data.is_none());
        assert!(!target.exists());
        assert!(
            fs::symlink_metadata(directory.0.join("host-state.json"))
                .unwrap()
                .is_symlink()
        );
    }

    #[test]
    fn round_trip_keeps_queue_settings_and_archives_but_not_live_credentials() {
        let directory = TestDirectory::new();
        let mut initial = seed();
        initial.current_item = Some(item("playing"));
        initial.playlist = vec![item("queued")];
        initial.player_settings.volume_percent = 64;
        initial.player_settings.global_av_delay_ms = 120;
        initial.history = vec![serde_json::from_value(json!({
            "key": "song:1", "display_title": "Test song", "original_url": "https://example.test/video",
            "resolved_url": "https://example.test/video?p=1", "requested_at": 10, "title": "Test song",
            "part_title": "P1", "requester_name": "Alice", "request_count": 1
        })).unwrap()];
        initial.session_history = initial.history.clone();
        initial.session_played = vec![serde_json::from_value(json!({
            "key": "song:1", "item_id": "playing", "display_title": "Test song", "title": "Test song",
            "part_title": "P1", "original_url": "https://example.test/video", "resolved_url": "https://example.test/video?p=1",
            "bvid": "BV1z84y1p7oS", "aid": 1, "cid": 2, "page": 1, "played_at": 10, "requester_name": "Alice"
        })).unwrap()];
        initial.previous_session = Some(SessionArchiveSeed {
            file_name: "previous.json".into(),
            session_started_at: 1.0,
            items: initial.session_played.clone(),
        });
        initial.backup = Some(BackupSeed {
            stable_cycle_cursor: None,
            current_item: initial.current_item.clone(),
            playlist: initial.playlist.clone(),
            played_session: initial.previous_session.clone(),
            updated_at: 10.0,
        });
        let mut first = AppState::default();
        let before = snapshot(first.initialize_native(&directory.0, initial.clone()));
        snapshot(first.execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: "playing".into(),
            now: 11.0,
        }));
        let incarnation = before
            .current_item
            .as_ref()
            .unwrap()
            .item_incarnation_id
            .clone();
        assert!(!incarnation.is_empty());
        let reservation = first.execute(AppStateRequest::BeginCacheAttempt {
            schema_version: 1,
            item_id: "playing".into(),
            expected_item_incarnation_id: incarnation.clone(),
        });
        assert!(reservation.error().is_none());
        assert!(
            !first
                .data
                .as_ref()
                .unwrap()
                .active_cache_attempts
                .is_empty()
        );
        assert!(first.data.as_ref().unwrap().current_item_started);
        drop(first); // Simulates process exit without an explicit Shutdown command.

        let mut second = AppState::default();
        let after = snapshot(second.initialize_native(&directory.0, seed()));
        assert_eq!(after.playlist.len(), 1);
        assert_eq!(after.playlist[0].id, "queued");
        assert_eq!(after.session_users, initial.session_users);
        assert_eq!(after.history, initial.history);
        assert_eq!(after.session_history, initial.session_history);
        assert_eq!(after.session_played, initial.session_played);
        assert_eq!(
            second.data.as_ref().unwrap().previous_session,
            initial.previous_session
        );
        assert_eq!(
            second.data.as_ref().unwrap().player_settings,
            initial.player_settings
        );
        assert_eq!(second.data.as_ref().unwrap().backup, initial.backup);
        assert!(!after.current_item_started);
        let current = after.current_item.unwrap();
        assert_ne!(current.item_incarnation_id, incarnation);
        assert_eq!(current.cache_status, "pending");
        assert!(current.artifact_set_id.is_empty());
        assert!(
            second
                .data
                .as_ref()
                .unwrap()
                .active_cache_attempts
                .is_empty()
        );
        assert_eq!(second.internet_remote_peers, InternetRemotePeers::default());
        let bytes = String::from_utf8(directory.bytes()).unwrap();
        assert!(!bytes.contains(&incarnation));
        assert!(!bytes.contains("active_cache_attempts"));
        assert!(!bytes.contains("internet_remote_peers"));
    }

    #[test]
    fn repeated_initialization_is_read_only_and_cannot_replace_the_persistence_owner() {
        let directory = TestDirectory::new();
        let other = TestDirectory::new();
        let mut state = AppState::default();
        snapshot(state.initialize_native(&directory.0, seed()));
        let changed = snapshot(state.execute(AppStateRequest::SetVolume {
            schema_version: 1,
            volume_percent: 35,
            expected_item_incarnation_id: None,
            now: 20.0,
        }));
        let bytes = directory.bytes();
        assert_eq!(
            snapshot(state.initialize_native(&directory.0, seed())),
            changed
        );
        assert_eq!(directory.bytes(), bytes);
        assert_eq!(saved(&directory).player_settings.volume_percent, 35);
        for response in [
            state.initialize_native(&other.0, seed()),
            state.execute(AppStateRequest::Initialize {
                schema_version: 1,
                state: Box::new(seed()),
            }),
        ] {
            assert_eq!(response.error().unwrap().kind, "native_storage_conflict");
        }
        assert!(!other.0.join("host-state.json").exists());
        assert_eq!(directory.bytes(), bytes);
        assert_eq!(
            snapshot(state.execute(AppStateRequest::Snapshot { schema_version: 1 })),
            changed
        );
    }

    #[test]
    fn storage_lock_excludes_a_second_writer_and_shutdown_releases_it() {
        let directory = TestDirectory::new();
        let mut first = AppState::default();
        let mut second = AppState::default();
        snapshot(first.initialize_native(&directory.0, seed()));
        assert_eq!(
            second
                .initialize_native(&directory.0, seed())
                .error()
                .unwrap()
                .kind,
            "native_storage_in_use"
        );
        assert!(second.data.is_none());
        assert!(second.native_storage.is_none());
        first.execute(AppStateRequest::Shutdown { schema_version: 1 });
        snapshot(second.initialize_native(&directory.0, seed()));
    }

    #[test]
    fn defer_current_storage_failure_retains_both_songs_and_can_retry() {
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        snapshot(state.initialize_native(&directory.0, seed()));
        for id in ["a", "b"] {
            snapshot(state.execute(AppStateRequest::AddItem {
                schema_version: 1,
                item: item(id),
                position: "tail".into(),
                requester_name: "Alice".into(),
                requester_user_id: None,
                reset_av_delay: false,
                allow_repeat: true,
                now: 11.0,
            }));
        }
        let before = snapshot(state.execute(AppStateRequest::Snapshot { schema_version: 1 }));
        let original = before.current_item.as_ref().unwrap();
        let command = AppStateRequest::DeferCurrentItem {
            schema_version: 1,
            item_id: original.id.clone(),
            expected_item_incarnation_id: original.item_incarnation_id.clone(),
            expected_playback_generation: before.playback_generation,
            expected_playlist_item_ids: vec!["b".into()],
            target_index: 0,
            reset_av_delay: false,
            now: 12.0,
        };
        let pending = directory.0.join("host-state.pending");
        fs::create_dir(&pending).unwrap();
        assert_eq!(
            state.execute(command.clone()).error().unwrap().kind,
            "native_storage_invalid"
        );
        assert_eq!(
            snapshot(state.execute(AppStateRequest::Snapshot { schema_version: 1 })),
            before
        );
        assert_eq!(saved(&directory).current_item.unwrap().id, "a");
        fs::remove_dir(pending).unwrap();
        let after = snapshot(state.execute(command));
        assert_eq!(after.current_item.unwrap().id, "b");
        assert_eq!(after.playlist[0].id, "a");
        assert_eq!(saved(&directory).playlist[0].id, "a");
    }

    #[test]
    fn failed_replace_keeps_old_checkpoint_state_and_identity_allocator_then_allows_retry() {
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        let before = snapshot(state.initialize_native(&directory.0, seed()));
        let bytes = directory.bytes();
        let before_counter = state.next_item_incarnation_id;
        let checkpoint = directory.0.join("host-state.json");
        let original = directory.0.join("retained.json");
        fs::rename(&checkpoint, &original).unwrap();
        fs::create_dir(&checkpoint).unwrap(); // Deterministic replacement failure on every platform.
        let request = || AppStateRequest::AddItem {
            requester_user_id: None,

            schema_version: 1,
            item: item("new"),
            position: "tail".into(),
            requester_name: "Alice".into(),
            reset_av_delay: false,
            allow_repeat: false,
            now: 20.0,
        };
        assert_eq!(
            state.execute(request()).error().unwrap().kind,
            "native_storage_io"
        );
        assert_eq!(
            snapshot(state.execute(AppStateRequest::Snapshot { schema_version: 1 })),
            before
        );
        assert_eq!(state.next_item_incarnation_id, before_counter);
        assert_eq!(fs::read(&original).unwrap(), bytes);
        assert!(!directory.0.join("host-state.pending").exists());
        fs::remove_dir(&checkpoint).unwrap();
        fs::rename(&original, &checkpoint).unwrap();
        assert_eq!(
            snapshot(state.execute(request())).current_item.unwrap().id,
            "new"
        );
        assert_eq!(saved(&directory).current_item.unwrap().id, "new");
    }

    #[cfg(feature = "native-host")]
    #[test]
    fn remote_registration_failure_does_not_add_a_singer_or_discard_guest_preferences() {
        use super::super::native_session::Identity;
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        snapshot(state.initialize_native(&directory.0, seed()));
        state.native().host_token = "host".into();
        let token = state.native_join_remote("", "guest".into()).unwrap();
        let remote = Identity {
            token,
            loopback: false,
            client: "phone".into(),
        };
        let key = state.native_pool_key(&remote, "").unwrap();
        state
            .native_save_pool_config(key.clone(), json!({"uid_weight":17}))
            .unwrap();
        let before = state.native_core_snapshot().unwrap();
        let pending = directory.0.join("host-state.pending");
        fs::create_dir(&pending).unwrap();
        assert!(
            state
                .native_register(&remote, &json!({"name":"Bob"}), false, 20.0)
                .is_err()
        );
        assert_eq!(state.native_core_snapshot().unwrap(), before);
        assert_eq!(state.native_identity(&remote).unwrap()["registered"], false);
        assert_eq!(
            state.native_pool_config(&key, &Value::Null)["uid_weight"],
            17
        );
        assert!(!saved(&directory).session_users.contains(&"Bob".into()));
        fs::remove_dir(pending).unwrap();
        state
            .native_register(&remote, &json!({"name":"Bob"}), false, 21.0)
            .unwrap();
        let saved = saved(&directory);
        assert!(saved.session_users.contains(&"Bob".into()));
        assert!(saved.remote_identities.values().any(|name| name == "Bob"));
        assert_eq!(saved.gatcha_pool_preferences["user:Bob"]["uid_weight"], 17);
        assert_eq!(
            state.native_core_snapshot().unwrap().revision,
            before.revision + 1
        );
    }

    #[test]
    fn bad_or_newer_checkpoint_is_never_replaced_by_defaults() {
        for contents in [
            b"{incomplete".to_vec(),
            serde_json::to_vec(&json!({"schema_version": 999, "state": seed()})).unwrap(),
            serde_json::to_vec(&json!({"schema_version": 1, "state": {"session_started_at": -1, "updated_at": 10, "session_played_file": "bad.json"}})).unwrap(),
        ] {
            let directory = TestDirectory::new();
            fs::write(directory.0.join("host-state.json"), &contents).unwrap();
            let mut state = AppState::default();
            assert!(state.initialize_native(&directory.0, seed()).error().is_some());
            assert!(state.data.is_none());
            assert!(state.native_storage.is_none());
            assert_eq!(directory.bytes(), contents);
            assert!(!directory.0.join("host-state.pending").exists());
        }
    }

    #[test]
    fn oversized_checkpoint_and_failed_first_save_do_not_initialize_empty_state() {
        let directory = TestDirectory::new();
        let checkpoint = directory.0.join("host-state.json");
        let file = fs::File::create(&checkpoint).unwrap();
        file.set_len(32 * 1024 * 1024 + 1).unwrap();
        drop(file);
        let mut state = AppState::default();
        assert_eq!(
            state
                .initialize_native(&directory.0, seed())
                .error()
                .unwrap()
                .kind,
            "native_storage_invalid"
        );
        assert!(state.data.is_none());
        assert_eq!(
            fs::metadata(&checkpoint).unwrap().len(),
            32 * 1024 * 1024 + 1
        );
        fs::remove_file(&checkpoint).unwrap();
        let pending = directory.0.join("host-state.pending");
        fs::create_dir(&pending).unwrap();
        assert_eq!(
            state
                .initialize_native(&directory.0, seed())
                .error()
                .unwrap()
                .kind,
            "native_storage_invalid"
        );
        assert!(state.data.is_none());
        assert!(state.native_storage.is_none());
        assert!(!checkpoint.exists());
        fs::remove_dir(&pending).unwrap();
        snapshot(state.initialize_native(&directory.0, seed()));
    }

    #[test]
    fn confirmed_start_is_persisted_once_and_retained_after_reopening() {
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        let mut initial = seed();
        initial.current_item = Some(item("playing"));
        snapshot(state.initialize_native(&directory.0, initial));
        assert!(saved(&directory).session_played.is_empty());
        snapshot(state.execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: "playing".into(),
            now: 40.0,
        }));
        let confirmed = saved(&directory).session_played;
        assert_eq!(confirmed.len(), 1);
        assert_eq!(confirmed[0].played_at, 40.0);
        drop(state);
        let mut reopened = AppState::default();
        snapshot(reopened.initialize_native(&directory.0, seed()));
        snapshot(reopened.execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: "playing".into(),
            now: 80.0,
        }));
        assert_eq!(saved(&directory).session_played, confirmed);
    }

    #[test]
    fn eos_finalization_during_cast_transition_persists_before_promotion_and_is_idempotent() {
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        let mut initial = seed();
        initial.current_item = Some(item("first"));
        initial.playlist = vec![item("second")];
        let current = snapshot(state.initialize_native(&directory.0, initial));
        snapshot(state.execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: "first".into(),
            now: 40.0,
        }));
        let eos = |now| AppStateRequest::FinalizeCurrentPlayback {
            schema_version: 1,
            expected_playback_generation: current.playback_generation,
            now,
        };
        // This timestamp exposed a one-ULP change with serde_json's default
        // float parser when a checkpoint was read back and committed again.
        let eos_at = 1_796_261_913.564_424_3;
        let ended = snapshot(state.execute(eos(eos_at)));
        assert_eq!(ended.current_item.as_ref().unwrap().id, "first");
        assert_eq!(ended.playback_generation, current.playback_generation);
        let committed = saved(&directory);
        assert_eq!(committed.session_played.len(), 1);
        assert_eq!(committed.session_played[0].ended_at, Some(eos_at));
        let bytes = directory.bytes();
        snapshot(state.execute(eos(eos_at + 1.0)));
        assert_eq!(directory.bytes(), bytes);

        drop(state);
        let mut reopened = AppState::default();
        let restored = snapshot(reopened.initialize_native(&directory.0, seed()));
        assert_eq!(restored.session_played, committed.session_played);
        assert_eq!(
            reopened.execute(eos(eos_at + 10.0)).error().unwrap().kind,
            "playback_generation_mismatch"
        );
        let promoted = snapshot(reopened.execute(AppStateRequest::AdvanceToNext {
            schema_version: 1,
            expected_playback_generation: restored.playback_generation,
            expected_queue_version: None,
            reset_av_delay: false,
            now: eos_at + 11.0,
        }));
        assert_eq!(promoted.current_item.unwrap().id, "second");
        assert_eq!(saved(&directory).session_played, committed.session_played);
    }

    #[test]
    fn runtime_only_changes_do_not_rewrite_checkpoint_and_reset_cannot_revive_backup() {
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        let mut initial = seed();
        initial.current_item = Some(item("playing"));
        // Reconfirming an already recorded start only changes transient flags.
        let mut entry = played();
        entry.item_id = "playing".into();
        initial.session_played = vec![entry];
        initial.backup = Some(BackupSeed {
            stable_cycle_cursor: None,
            current_item: Some(item("backup")),
            playlist: vec![],
            played_session: None,
            updated_at: 10.0,
        });
        snapshot(state.initialize_native(&directory.0, initial));
        let before = directory.bytes();
        snapshot(state.execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: "playing".into(),
            now: 40.0,
        }));
        assert_eq!(directory.bytes(), before);
        let incarnation = state
            .data
            .as_ref()
            .unwrap()
            .current_item
            .as_ref()
            .unwrap()
            .item_incarnation_id
            .clone();
        state.execute(AppStateRequest::BeginCacheAttempt {
            schema_version: 1,
            item_id: "playing".into(),
            expected_item_incarnation_id: incarnation,
        });
        let active = state.data.as_ref().unwrap().active_cache_attempts["playing"].clone();
        snapshot(state.execute(AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: "playing".into(),
            cache_attempt_token: active.token,
            event: CacheEvent::Progress {
                download: None,
                progress: 0.5,
                message: Some("Downloading".into()),
            },
            now: 41.0,
        }));
        assert_eq!(directory.bytes(), before);
        snapshot(state.execute(AppStateRequest::ResetRuntime {
            schema_version: 1,
            new_session: SessionArchiveSeed {
                file_name: "reset.json".into(),
                session_started_at: 50.0,
                items: vec![],
            },
            now: 50.0,
        }));
        drop(state);
        let mut reopened = AppState::default();
        let after = snapshot(reopened.initialize_native(&directory.0, seed()));
        assert!(after.current_item.is_none());
        assert!(after.playlist.is_empty());
        assert!(after.session_users.is_empty());
        assert!(reopened.data.as_ref().unwrap().backup.is_none());
    }
    #[test]
    fn r7_priority_restart_preserves_cursor_order_and_private_departure_ring() {
        let directory = TestDirectory::new();
        let mut state = AppState::default();
        let mut initial = seed();
        initial.session_users = vec!["Alice".into(), "Bob".into(), "Carol".into()];
        let mut a = item("a");
        a.requester_name = "Alice".into();
        let mut b = item("b");
        b.requester_name = "Bob".into();
        let mut c = item("c");
        c.requester_name = "Carol".into();
        initial.current_item = Some(a);
        initial.playlist = vec![b, c];
        snapshot(state.initialize_native(&directory.0, initial));
        for request in [
            json!({"schema_version":1,"command":"move_to_next","item_id":"c","now":20}),
            json!({"schema_version":1,"command":"advance_to_next","expected_playback_generation":1,"now":21}),
        ] {
            snapshot(state.execute(serde_json::from_value(request).unwrap()));
        }
        let before = saved(&directory);
        let old_incarnation = before
            .current_item
            .as_ref()
            .unwrap()
            .item_incarnation_id
            .clone();
        let old_cursor = before.stable_cycle_cursor.clone();
        let events = before.queue_departures.clone();
        assert_eq!(before.current_item.as_ref().unwrap().id, "c");
        assert_eq!(
            before
                .playlist
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        drop(state);
        let mut reopened = AppState::default();
        let after = snapshot(reopened.initialize_native(&directory.0, seed()));
        let restored = saved(&directory);
        assert_eq!(restored.stable_cycle_cursor, old_cursor);
        assert_eq!(restored.queue_departures, events);
        assert!(after.playback_generation > before.last_playback_generation);
        let rejected = reopened.execute(
            serde_json::from_value(json!({"schema_version":1,"command":"advance_to_next",
            "expected_playback_generation":before.last_playback_generation,"now":30}))
            .unwrap(),
        );
        assert_eq!(
            rejected.error().unwrap().kind,
            "playback_generation_mismatch"
        );
        assert_eq!(after.current_item.as_ref().unwrap().id, "c");
        assert_ne!(
            after.current_item.as_ref().unwrap().item_incarnation_id,
            old_incarnation
        );
        assert_eq!(
            after
                .playlist
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        assert_eq!(
            after.current_item.as_ref().unwrap().queue_slot_type,
            "priority"
        );
    }
}
