// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::app_state::local_source::fixture as local;
use crate::native_host_storage::upgrade::Fixture;

fn request(item: PlaylistItem, repeat: bool, now: f64) -> AppStateRequest {
    AppStateRequest::AddItem {
        schema_version: 1,
        item,
        requester_name: "Alice".into(),
        requester_user_id: None,
        position: "tail".into(),
        reset_av_delay: false,
        allow_repeat: repeat,
        now,
    }
}

fn data(app: &AppState) -> &AppStateData {
    app.data.as_ref().unwrap()
}

fn current(app: &AppState) -> &PlaylistItem {
    data(app).current_item.as_ref().unwrap()
}

fn publish(app: &mut AppState, pages: &[u32], now: f64) {
    let id = current(app).id.clone();
    let (token, reservation) = begin_cache_attempt(app, &id);
    let ready = local::ready(&cache_reservation(&reservation), pages);
    success(apply_cache(app, &id, token, ready, now));
}

fn start(app: &mut AppState, now: f64) {
    let item_id = current(app).id.clone();
    success(app.execute(AppStateRequest::MarkCurrentItemStarted {
        schema_version: 1,
        item_id: item_id.clone(),
        now,
    }));
    success(app.execute(AppStateRequest::MarkSessionPlayedThreshold {
        schema_version: 1,
        item_id,
        now: now + 0.1,
    }));
}

fn next(app: &mut AppState, now: f64) {
    let expected_playback_generation = data(app).playback_generation;
    success(app.execute(AppStateRequest::AdvanceToNext {
        schema_version: 1,
        expected_queue_version: None,
        expected_playback_generation,
        reset_av_delay: false,
        now,
    }));
}

fn new_session() -> SessionArchiveSeed {
    SessionArchiveSeed {
        file_name: "played-next.json".into(),
        session_started_at: 80.,
        items: vec![],
    }
}

#[test]
fn native_add_local_before_enable_leaves_memory_and_checkpoint_unchanged() {
    let dir = Fixture::new();
    let mut app = AppState::default();
    success(app.initialize_native(&dir.dir(), seed()));
    success(app.execute(request(item("net", "BV1z84y1p7oS", ""), false, 11.)));
    let bytes = dir.bytes();
    let before = data(&app).native_checkpoint();
    let revision = data(&app).revision;
    let rejected = failure(app.execute(request(local::item(local::FILE), false, 12.)));
    assert_eq!(rejected.status, "persistence_error");
    assert_eq!(rejected.error.kind, "native_storage_version");
    assert_eq!(data(&app).revision, revision);
    assert_eq!(data(&app).native_checkpoint(), before);
    assert_eq!(dir.bytes(), bytes);
    app.native_storage
        .as_mut()
        .unwrap()
        .enable_local_videos(&before)
        .unwrap();
    success(app.execute(request(local::item(local::FILE), false, 13.)));
    assert_eq!(current(&app).id, "net");
    assert_eq!(data(&app).playlist.len(), 1);
}

#[test]
fn local_tracks_duplicates_and_renames_keep_one_file_identity_across_restart_and_archive() {
    let dir = Fixture::new();
    let mut app = AppState::default();
    success(app.initialize_native(&dir.dir(), seed()));
    let before = data(&app).native_checkpoint();
    app.native_storage
        .as_mut()
        .unwrap()
        .enable_local_videos(&before)
        .unwrap();

    let first = local::item(local::FILE);
    let second = local::item(local::OTHER);
    let key = first.media_source.local_key().unwrap();
    let other_key = second.media_source.local_key().unwrap();
    let mut renamed = local::item(local::FILE);
    renamed.title = "New title".into();
    renamed.display_title.clone_from(&renamed.title);
    renamed.artist = "New artist".into();
    success(app.execute(request(first.clone(), false, 11.)));
    success(app.execute(request(second.clone(), false, 12.)));
    success(app.execute(request(item("net", "BV1z84y1p7oS", ""), false, 13.)));
    assert_ne!(first.id, second.id);
    assert_ne!(first.id, renamed.id);
    assert_ne!(first.id, local::FILE);
    let incarnation = item_incarnation(&app, &first.id);
    publish(&mut app, &[1, 3], 14.);
    for (variant, changed) in [("p2_track_2", false), ("p3_track_3", true)] {
        let select = success(app.execute(AppStateRequest::SetAudioVariant {
            schema_version: 1,
            item_id: first.id.clone(),
            expected_item_incarnation_id: incarnation.clone(),
            variant_id: variant.into(),
            now: 15.,
        }));
        assert_eq!(select.committed, changed);
    }
    assert_eq!(current(&app).preferred_audio_page, Some(3));
    assert_eq!(current(&app).selected_audio_variant_id, "p3_track_3");
    let duplicate = success(app.execute(AppStateRequest::QueryDuplicate {
        schema_version: 1,
        item: renamed.clone(),
    }));
    assert_eq!(duplicate.result, json!({"active":true,"session":false}));
    let error = failure(app.execute(request(renamed.clone(), false, 16.))).error;
    assert_eq!(error.kind, "duplicate_session_request");
    assert_eq!(error.message, error.kind);
    assert!(error.details.is_none());
    let (token, _) = begin_cache_attempt(&mut app, &first.id);
    assert_eq!(
        app.mark_audio_supplement(&first.id, token, 3)
            .unwrap_err()
            .kind,
        "invalid_audio_supplement"
    );
    start(&mut app, 17.);
    assert!(data(&app).history.is_empty());
    assert_eq!(data(&app).session_played.len(), 1);
    drop(app);

    let mut app = AppState::default();
    success(app.initialize_native(&dir.dir(), seed()));
    success(app.execute(AppStateRequest::ResolveNativeSession {
        schema_version: 1,
        continue_previous: true,
        new_session: new_session(),
        now: 20.,
    }));
    for restore in [false, true] {
        if restore {
            success(app.execute(AppStateRequest::RestoreBackup {
                schema_version: 1,
                reset_av_delay: false,
                now: 21.,
            }));
        }
        let active = current(&app);
        assert_eq!(active.id, first.id);
        assert_ne!(active.item_incarnation_id, incarnation);
        assert_eq!(active.media_source, first.media_source);
        assert_eq!(active.preferred_audio_page, Some(3));
        assert!(active.selected_audio_variant_id.is_empty());
        assert!(active.audio_variants.is_empty() && active.video_media_url.is_empty());
        assert_eq!(active.cache_status, "pending");
        assert_eq!(
            data(&app)
                .playlist
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            [&second.id, "net"]
        );
    }
    let (token, _) = begin_cache_attempt(&mut app, &first.id);
    success(apply_cache(
        &mut app,
        &first.id,
        token,
        CacheEvent::Failed {
            message: "offline".into(),
        },
        22.,
    ));
    assert_eq!(current(&app).id, first.id);
    assert_eq!(current(&app).cache_message, "offline");
    publish(&mut app, &[1, 3], 23.);
    assert_eq!(current(&app).selected_audio_variant_id, "p3_track_3");
    start(&mut app, 24.);
    assert_eq!(data(&app).session_played.len(), 1);
    next(&mut app, 25.);
    assert_eq!(current(&app).id, second.id);
    let entry = &data(&app).history[0];
    assert_eq!(entry.key, key);
    assert_eq!(entry.title, local::TITLE);
    assert_eq!(entry.artist, local::ARTIST);
    assert_eq!(entry.source(), first.media_source);
    assert_eq!(data(&app).session_played[0].ended_at, Some(25.));
    let query = success(app.execute(AppStateRequest::QueryDuplicate {
        schema_version: 1,
        item: renamed.clone(),
    }));
    assert_eq!(query.result, json!({"active":false,"session":true}));
    assert_eq!(
        failure(app.execute(request(renamed.clone(), false, 26.)))
            .error
            .kind,
        "duplicate_session_request"
    );
    success(app.execute(request(renamed.clone(), true, 27.)));
    for now in [30., 40., 50.] {
        start(&mut app, now);
        next(&mut app, now + 2.);
    }
    let d = data(&app);
    assert_eq!(d.history.len(), 3);
    assert_eq!(d.history[0].key, key);
    assert_eq!(d.history[0].request_count, 2);
    assert_eq!(d.history[0].artist, renamed.artist);
    assert_eq!(d.history[2].key, other_key);
    assert_eq!(d.session_played.len(), 4);
    assert_eq!(d.session_played[0].artist, local::ARTIST);
    assert_eq!(d.session_played[3].artist, renamed.artist);
    assert!(d.session_played[2].media_source.is_none());
    drop(app);
    let mut app = AppState::default();
    success(app.initialize_native(&dir.dir(), seed()));
    success(app.execute(AppStateRequest::ResolveNativeSession {
        schema_version: 1,
        continue_previous: false,
        new_session: new_session(),
        now: 80.,
    }));
    assert_eq!(data(&app).session_archives[0].items.len(), 4);
    assert!(data(&app).session_played.is_empty());
    success(app.execute(AppStateRequest::RemoveHistoryEntry {
        schema_version: 1,
        key,
        now: 81.,
    }));
    assert_eq!(data(&app).history.len(), 2);
    assert_eq!(data(&app).history[1].key, other_key);
    drop(app);
    let mut app = AppState::default();
    success(app.initialize_native(&dir.dir(), seed()));
    let d = data(&app);
    assert_eq!(d.history.len(), 2);
    assert_eq!(d.session_archives[0].items[0].source(), first.media_source);
    assert_eq!(d.session_archives[0].items[1].source(), second.media_source);
    assert_eq!(
        d.session_archives[0].items[2].source(),
        MediaSource::Bilibili
    );
}

#[test]
fn initial_local_track_survives_restart_without_a_manual_switch() {
    let dir = Fixture::new();
    let mut app = AppState::default();
    success(app.initialize_native(&dir.dir(), seed()));
    let before = data(&app).native_checkpoint();
    app.native_storage
        .as_mut()
        .unwrap()
        .enable_local_videos(&before)
        .unwrap();
    success(app.execute(request(local::item(local::FILE), false, 11.)));
    publish(&mut app, &[3], 12.);
    assert_eq!(current(&app).preferred_audio_page, Some(3));
    drop(app);

    let mut app = AppState::default();
    success(app.initialize_native(&dir.dir(), seed()));
    success(app.execute(AppStateRequest::ResolveNativeSession {
        schema_version: 1,
        continue_previous: true,
        new_session: new_session(),
        now: 20.,
    }));
    assert!(current(&app).selected_audio_variant_id.is_empty());
    publish(&mut app, &[1, 3], 21.);
    assert_eq!(current(&app).selected_audio_variant_id, "p3_track_3");
}

#[test]
fn local_unplayed_removal_missing_track_and_foreign_device_do_not_guess_a_source() {
    let mut app = AppState::default();
    let mut initial = seed();
    let mut foreign = local::item(local::FILE);
    if let MediaSource::Local { device_id, .. } = &mut foreign.media_source {
        *device_id = "future-device".into();
    }
    initial.current_item = Some(foreign.clone());
    initialize(&mut app, initial);
    assert_eq!(current(&app).media_source, foreign.media_source);
    let (token, group) = begin_cache_attempt(&mut app, &foreign.id);
    let fake = local::ready(&cache_reservation(&group), &[1]);
    assert!(
        apply_cache(&mut app, &foreign.id, token, fake, 11.)
            .error()
            .is_some()
    );
    success(app.execute(AppStateRequest::RemoveItem {
        schema_version: 1,
        item_id: foreign.id.clone(),
        expected_queue_version: None,
        reset_av_delay: false,
        now: 12.,
    }));
    assert_eq!(
        failure(app.execute(request(foreign, false, 13.)))
            .error
            .kind,
        "local_missing"
    );
    let mut local = local::item(local::FILE);
    local.preferred_audio_page = Some(2);
    success(app.execute(request(local, false, 14.)));
    publish(&mut app, &[1, 3], 15.);
    assert_eq!(current(&app).selected_audio_variant_id, "p1_track_1");
    assert_eq!(current(&app).preferred_audio_page, Some(1));
    next(&mut app, 16.);
    assert!(data(&app).session_played.is_empty());
    assert!(data(&app).history.is_empty());
}

#[test]
fn neither_network_catalog_callback_can_admit_a_local_registration() {
    for catalog in ["BV1ab411c7mD", "youtube:YE7VzlLtp-4"] {
        let mut app = AppState::default();
        initialize(&mut app, seed());
        let peer = "peer-one";
        let epoch = "abcdefghijklmnopqrstuv";
        success(app.execute(AppStateRequest::OpenInternetRemotePeer {
            schema_version: 1,
            peer_id: peer.into(),
            epoch: epoch.into(),
            profile: RemoteProfile::Controller,
        }));
        remote_message(
            &mut app,
            peer,
            epoch,
            1,
            "session.set_identity",
            json!({"name":"Alice"}),
            10.,
        );
        let revision = data(&app).revision;
        let pending = remote_message(
            &mut app,
            peer,
            epoch,
            2,
            "playlist.add",
            json!({"catalog_item_id":catalog, "position":"tail", "allow_repeat":false,
                "expected_revision":revision}),
            11.,
        );
        let response = app.execute(AppStateRequest::CompleteInternetRemotePlaylistAdd {
            schema_version: 1,
            peer_id: peer.into(),
            request_id: pending.result["request_id"].as_str().unwrap().into(),
            item: local::item(local::FILE),
            reset_av_delay: false,
            now: 12.,
        });
        let error = failure(response).error;
        assert_eq!(error.kind, "internet_remote_catalog_item_mismatch");
        assert!(!error.message.contains("PRIVATE-") && error.details.is_none());
        assert!(data(&app).current_item.is_none() && data(&app).playlist.is_empty());
    }
}

#[test]
fn only_registered_metadata_and_own_numbered_cache_files_can_be_published() {
    let mut app = AppState::default();
    initialize(&mut app, seed());
    let item = local::item(local::FILE);
    for (field, value) in [
        ("id", json!(local::FILE)),
        ("bvid", json!("BV1z84y1p7oS")),
        (
            "original_url",
            json!(r"E:\PRIVATE-ROOT\PRIVATE-FILENAME.mp4"),
        ),
        ("resolved_url", json!("content://PRIVATE-BOOKMARK")),
        ("cover_url", json!("file:///PRIVATE-EMBEDDED")),
        ("owner_name", json!("PRIVATE-SUB")),
        ("artist", json!("PRIVATE-ROOT/PRIVATE-SUB")),
        ("selected_pages", json!([3])),
        ("cache_message", json!("PRIVATE-OS")),
        ("video_relative_path", json!("PRIVATE-ROOT/video-p1.mp4")),
        ("selected_audio_variant_id", json!("PRIVATE-TRACK")),
        ("preferred_audio_page", json!(0)),
        ("duration_ms", json!(0)),
        ("cid", json!(1)),
    ] {
        let mut bad = json!(item);
        bad[field] = value;
        let response = app.execute(request(serde_json::from_value(bad).unwrap(), false, 11.));
        let error = failure(response).error;
        assert_eq!(error.kind, "invalid_item", "{field}");
        assert!(!error.message.contains("PRIVATE-") && error.details.is_none());
        assert!(data(&app).current_item.is_none());
    }
    let mut wrong = local::history(local::FILE);
    wrong.key = local::history(local::OTHER).key;
    assert!(validate_history_entry(&wrong).is_err());
    let mut orphan = local::play(local::FILE, "play", 12.);
    orphan.media_source = None;
    assert!(validate_session_played_entry(&orphan).is_err());
    success(app.execute(request(item.clone(), false, 12.)));
    let (token, reserve) = begin_cache_attempt(&mut app, &item.id);
    let group = cache_reservation(&reserve);
    for pages in [&[3, 1][..], &[1, 3][..]] {
        let mut event = local::ready(&group, pages);
        if pages[0] == 1
            && let CacheEvent::Ready { audio_variants, .. } = &mut event
        {
            audio_variants[1].insert(
                "audio_url".into(),
                json!(format!(
                    "/media/{}/PRIVATE-TRACK.m4a",
                    group.artifact_relative_directory
                )),
            );
        }
        let error = failure(apply_cache(&mut app, &item.id, token, event, 13.)).error;
        assert!(!error.message.contains("PRIVATE-"));
        assert!(current(&app).artifact_set_id.is_empty());
    }
    let mut event = local::ready(&group, &[1, 3]);
    if let CacheEvent::Ready { audio_variants, .. } = &mut event {
        audio_variants[1].insert("label".into(), json!(r"E:\PRIVATE-ROOT\PRIVATE-SUB"));
    }
    success(apply_cache(&mut app, &item.id, token, event, 14.));
    let clean = current(&app);
    assert_eq!(clean.audio_variants[1]["label"], "");
    assert_eq!(clean.audio_variants[1]["id"], "p3_track_3");
    assert!(!json!(clean).to_string().contains("PRIVATE-ROOT"));
}
