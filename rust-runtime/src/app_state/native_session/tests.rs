// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

fn pacing_fixture() -> (AppState, Vec<u64>, std::time::Instant) {
    let (mut app, _) = setup();
    let (snapshot, _) = ready(&mut app);
    let mut song = snapshot.current_item.unwrap();
    song.cache_status = "pending".into();
    song.artifact_set_id.clear();
    song.artifact_relative_directory.clear();
    song.video_media_url.clear();
    song.video_relative_path.clear();
    song.audio_variants.clear();
    app.native().cache_policy.max_cache_items = 3;
    let mut tokens = Vec::new();
    for name in ["second", "third"] {
        song.id = name.to_owned();
        song.item_incarnation_id.clear();
        app.native_execute(AppStateRequest::AddItem {
            schema_version: 1,
            item: song.clone(),
            requester_user_id: None,
            requester_name: "Alice".into(),
            position: "tail".into(),
            reset_av_delay: false,
            allow_repeat: true,
            now: 10.0,
        })
        .unwrap();
        let inc = app
            .data
            .as_ref()
            .unwrap()
            .find_item(name)
            .unwrap()
            .item_incarnation_id
            .clone();
        let reply = app
            .native_execute(AppStateRequest::BeginCacheAttempt {
                schema_version: 1,
                item_id: name.into(),
                expected_item_incarnation_id: inc,
            })
            .unwrap();
        tokens.push(reply["cache_attempt_token"].as_u64().unwrap());
    }
    let current = app.native_core_snapshot().unwrap();
    let now = std::time::Instant::now();
    let cast = &mut app.native().cast;
    cast.playback_generation = current.playback_generation;
    cast.owns_playback = true;
    cast.output_enabled = true;
    cast.duration = 120.;
    cast.position = 90.;
    cast.paused = false;
    app.native().pacing.observed = Some((current.playback_generation, now));
    (app, tokens, now)
}

#[test]
fn local_waiting_head_during_final_thirty_seconds_never_lends_a_transfer_token() {
    let (mut app, tokens, now) = pacing_fixture();
    let gate = app.native().pacing.gate.clone();
    gate.authorize(tokens[0]);
    assert_eq!(app.pacing_next(now).unwrap().remaining_ms, 30_000);
    let head = &mut app.data.as_mut().unwrap().playlist[0];
    head.media_source =
        bilikara_rust::media_source::MediaSource::local_host(&"7".repeat(32)).unwrap();
    for second in [90.0, 110.0, 119.99] {
        app.native().cast.position = second;
        app.revoke_stale_pacing();
        assert_eq!(gate.authorized(), 0);
        assert!(app.pacing_next(now).is_none());
    }
    app.data.as_mut().unwrap().playlist.swap(0, 1);
    assert_eq!(app.pacing_next(now).unwrap().token, tokens[1]);
}

#[test]
fn pacing_commit_revokes_obsolete_authorization_before_the_next_tick() {
    for change in ["generation", "yield", "off", "incarnation", "remove"] {
        let (mut app, tokens, now) = pacing_fixture();
        let gate = app.native().pacing.gate.clone();
        gate.authorize(tokens[0]);
        apply_native_action(&mut app, |_| Ok(())).unwrap();
        assert_eq!(gate.authorized(), tokens[0]);
        apply_native_action(&mut app, |state| {
            match change {
                "generation" => state.native().cast.playback_generation += 1,
                "yield" => {
                    state.native().cast.park_for_pacing_test();
                    // Isolate room ownership from the independent pause guard.
                    state.native().cast.paused = false;
                    assert!(state.native().cast.room_held());
                }
                "off" => state.native().cast.output_enabled = false,
                "incarnation" => state.data.as_mut().unwrap().playlist[0]
                    .item_incarnation_id
                    .push('x'),
                "remove" => {
                    state.native_execute(AppStateRequest::RemoveItem {
                        reset_av_delay: false,
                        expected_queue_version: None,
                        schema_version: 1,
                        item_id: "second".into(),
                        now: 11.0,
                    })?;
                }
                _ => unreachable!(),
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(gate.authorized(), 0, "{change}");
        let expected = (change == "remove").then_some(tokens[1]);
        assert_eq!(app.pacing_next(now).map(|n| n.token), expected, "{change}");
    }
}

#[test]
fn pacing_file_head_survives_poll_jitter_only_while_receiver_progress_is_fresh() {
    let (mut app, tokens, now) = pacing_fixture();
    app.native().cast.advancing_file_for_pacing_test(now);
    let gate = app.native().pacing.gate.clone();
    let _running = gate.track(tokens[0]);
    let delayed = now + std::time::Duration::from_millis(2200);
    let head = app.pacing_next(delayed).unwrap();
    assert_eq!((head.token, head.remaining_ms), (tokens[0], 27_800));
    assert!(gate.stats(Some(head.token)).1);
    assert!(
        app.pacing_next(now + std::time::Duration::from_secs(6))
            .is_none()
    );
    app.native().cast.generation += 1;
    assert!(app.pacing_next(delayed).is_none());
}

#[test]
fn pacing_file_age_brings_the_due_head_forward_without_rewinding_the_clock() {
    let (mut app, _, now) = pacing_fixture();
    let cast = &mut app.native().cast;
    cast.position = 88.;
    cast.advancing_file_for_pacing_test(now);
    let after = |ms| now + std::time::Duration::from_millis(ms);
    assert_eq!(app.pacing_next(after(1999)).unwrap().remaining_ms, 30_001);
    assert_eq!(app.pacing_next(after(2000)).unwrap().remaining_ms, 30_000);
    app.native().cast.position = 119.;
    app.native().cast.advancing_file_for_pacing_test(now);
    assert_eq!(app.pacing_next(after(1700)).unwrap().remaining_ms, 0);
    assert_eq!(app.native().cast.position, 119.);
}

#[test]
fn pacing_follows_only_the_committed_unready_head_and_live_reservation() {
    let (mut app, tokens, now) = pacing_fixture();
    let next = app.pacing_next(now).unwrap();
    assert_eq!(next.remaining_ms, 30_000);
    assert_eq!(next.token, tokens[0]);
    assert!(
        app.pacing_next(now + std::time::Duration::from_millis(2001))
            .is_none()
    );
    app.native().cast.paused = true;
    assert!(app.pacing_next(now).is_none());
    app.native().cast.paused = false;
    app.native().cache_policy.max_cache_items = 1;
    assert!(app.pacing_next(now).is_none());
    app.native().cache_policy.max_cache_items = 3;
    for status in ["failed", "ready"] {
        app.data.as_mut().unwrap().playlist[0].cache_status = status.into();
        assert!(app.pacing_next(now).is_none());
    }
    app.data.as_mut().unwrap().playlist.swap(0, 1);
    assert_eq!(app.pacing_next(now).unwrap().token, tokens[1]);
    app.data
        .as_mut()
        .unwrap()
        .active_cache_attempts
        .get_mut("third")
        .unwrap()
        .supplement_page = Some(2);
    assert!(app.pacing_next(now).is_none());
}

#[test]
fn lan_connections_count_devices_not_tabs_and_exclude_host() {
    let (mut app, host) = setup();
    assert!(app.native_open_lan_connection(&host).unwrap().is_none());
    let token = app.native_join_remote("", "lan-phone".into()).unwrap();
    let phone = Identity {
        token,
        loopback: false,
        client: "tab-one".into(),
    };
    let first = app.native_open_lan_connection(&phone).unwrap().unwrap();
    let revision = app.native().revision;
    let second = app.native_open_lan_connection(&phone).unwrap().unwrap();
    assert_eq!(app.native().revision, revision);
    assert_eq!(
        app.native_snapshot(true).unwrap()["remote_access"]["connected_count"],
        1
    );
    assert!(
        app.native_snapshot(false)
            .unwrap()
            .get("remote_access")
            .is_none()
    );
    app.native_close_lan_connection(&first);
    assert_eq!(
        app.native_snapshot(true).unwrap()["remote_access"]["connected_count"],
        1
    );
    app.native_close_lan_connection(&second);
    assert_eq!(
        app.native_snapshot(true).unwrap()["remote_access"]["connected_count"],
        0
    );
    assert!(
        app.native_open_lan_connection(&Identity {
            token: "forged".into(),
            ..phone
        })
        .is_err()
    );
}

#[test]
fn local_queue_and_backup_are_scoped_before_sse_reuse_and_reconnection() {
    use crate::app_state::local_source::fixture as local;
    let mut app = AppState::default();
    let mut current = local::item(local::FILE);
    current.requester_name = "Alice".into();
    let waiting = local::item(local::OTHER);
    let id = current.id.clone();
    let seed = serde_json::from_value(json!({
        "session_users":["Alice"], "session_started_at":1, "updated_at":5,
        "session_played_file":"now.json","current_item":current,"playlist":[waiting],
        "history":[local::history(local::FILE)],"session_history":[local::history(local::FILE)],
        "session_played":[local::play(local::OTHER,"past",2.)],
        "previous_session":{"file_name":"played-old.json","session_started_at":0.5,
            "items":[local::play(local::FILE,"older",0.6)]},
        "backup":{"current_item":current,"playlist":[waiting],"updated_at":4}
    }))
    .unwrap();
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    })
    .unwrap();
    let incarnation = app
        .native_core_snapshot()
        .unwrap()
        .current_item
        .unwrap()
        .item_incarnation_id;
    let group = app.reserve_runtime_attempt(&id, &incarnation).unwrap();
    for (now, event, expected) in [
        (
            5.1,
            CacheEvent::Started {
                message: String::new(),
            },
            0.,
        ),
        (5.2, CacheEvent::LocalActivity { progress: 42. }, 42.),
        (5.3, CacheEvent::LocalActivity { progress: 0. }, 42.),
        (5.4, CacheEvent::LocalActivity { progress: 100. }, 99.),
    ] {
        app.native_execute(AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: id.clone(),
            cache_attempt_token: group.cache_attempt_token,
            event,
            now,
        })
        .unwrap();
        for host in [true, false] {
            let allowed = app.native_snapshot(host).unwrap();
            assert_eq!(allowed["current_item"]["cache_progress"], expected);
            assert_eq!(allowed["current_item"]["cache_activity_at"], now);
        }
        for scope in [RecordScope::Lan { allow_local: false }, RecordScope::Public] {
            let limited = app.native_snapshot_for(scope).unwrap();
            assert_eq!(limited["current_item"]["cache_progress"], 0.);
            assert_eq!(limited["current_item"]["cache_activity_at"], 0.);
        }
    }
    app.native_execute(AppStateRequest::ApplyCacheEvent {
        schema_version: 1,
        item_id: id,
        cache_attempt_token: group.cache_attempt_token,
        event: local::ready(&group, &[1, 3]),
        now: 6.,
    })
    .unwrap();
    for host in [true, false] {
        let allowed = app.native_snapshot(host).unwrap();
        for row in [
            &allowed["current_item"],
            &allowed["playlist"][0],
            &allowed["session_played"][0],
            &allowed["history"][0],
        ] {
            assert_eq!(row["display_title"], local::TITLE);
            if host {
                assert_eq!(row["artist"], local::ARTIST);
                assert_eq!(row["media_source"]["provider"], "local");
            } else {
                assert!(row.get("artist").is_none());
                assert!(row.get("media_source").is_none());
            }
        }
        if host {
            assert_eq!(
                allowed["backup"]["preview_titles"],
                json!([local::TITLE, local::TITLE])
            );
        } else {
            assert!(allowed["backup"].get("preview_titles").is_none());
        }
        if !host {
            let current = &allowed["current_item"];
            let fields = |v: &Value| {
                v.as_object()
                    .unwrap()
                    .keys()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>()
            };
            let allowed_fields = |names: &str| {
                names
                    .split_whitespace()
                    .map(String::from)
                    .collect::<std::collections::BTreeSet<_>>()
            };
            assert_eq!(
                fields(current),
                allowed_fields(
                    "id item_incarnation_id display_title requester_name requester_user_id cache_status cache_progress cache_activity_at queue_slot_type cache_message local_video duration_ms artifact_set_id video_media_url selected_pages audio_variants selected_audio_variant_id"
                )
            );
            assert_eq!(current["duration_ms"], 30_000);
            for track in current["audio_variants"].as_array().unwrap() {
                assert_eq!(fields(track), allowed_fields("id label page audio_url"));
                assert_eq!(track["label"], "");
            }
            assert_eq!(
                fields(&allowed["session_played"][0]),
                allowed_fields(
                    "item_id key display_title played_at threshold_reached requester_name"
                )
            );
        }
        assert_eq!(allowed["backup"]["playlist_count"], 2);
        assert_eq!(allowed["previous_session"]["item_count"], 1);
        assert_eq!(allowed.to_string().contains("PRIVATE-TRACK-3"), host);
        assert!(!allowed.to_string().contains("PRIVATE-EMBEDDED"));
        assert!(!allowed.to_string().contains("PRIVATE-BOOKMARK"));
        assert!(app.native_sse_frame(host).unwrap().1.contains(local::FILE));
    }
    let scope = RecordScope::Lan { allow_local: false };
    let limited = app.native_snapshot_for(scope).unwrap();
    for field in ["history", "session_history", "session_played"] {
        assert_eq!(limited[field], json!([]));
    }
    assert_eq!(limited["previous_session"], json!({"available":false}));
    assert_eq!(limited["backup"], json!({"available":false}));
    assert!(limited["playback_program"].is_null());
    assert_eq!(
        limited["played_export_preview"],
        json!({"count":0, "titles":[]})
    );
    let controls = &limited["current_item"];
    assert_eq!(controls["video_media_url"], "internet-remote://video");
    assert_eq!(controls["selected_pages"], json!([1, 3]));
    assert_eq!(
        controls["audio_variants"][1]["audio_url"],
        "internet-remote://audio/p3_track_3"
    );
    assert!(limited["playlist"][0].get("video_media_url").is_none());
    let public = app.native_snapshot_for(RecordScope::Public).unwrap();
    assert!(public.get("played_export_preview").is_none());
    assert!(public["current_item"].get("video_media_url").is_none());
    assert_eq!(
        public["current_item"]["audio_variants"],
        json!([
            {"id":"p1_track_1","label":"","page":1},
            {"id":"p3_track_3","label":"","page":3},
        ])
    );
    assert_eq!(
        public["current_item"],
        json!(crate::internet_remote::local_controls(
            app.native_core_snapshot()
                .unwrap()
                .current_item
                .as_ref()
                .unwrap()
        ))
    );
    let frame = app.native_sse_frame_for(scope, false).unwrap().1;
    assert!(frame.contains(local::TITLE) && frame.contains("p3_track_3"));
    for marker in [
        local::ARTIST,
        local::FILE,
        local::OTHER,
        "PRIVATE-TRACK",
        "/media/",
        "PRIVATE-BOOKMARK",
    ] {
        assert!(!frame.contains(marker));
    }
    let again = app.native_sse_frame_for(scope, false).unwrap().1;
    assert!(std::sync::Arc::ptr_eq(&frame, &again));
    assert!(app.native_sse_frame(false).unwrap().1.contains(local::FILE));
    // A desktop library which failed to become Ready cannot grant access.
    app.native().desktop = true;
    assert_eq!(app.record_scope(false), scope);
    assert!(!app.native_sse_frame(false).unwrap().1.contains(local::FILE));
}

#[test]
fn restricted_backup_count_does_not_change_what_the_host_restores() {
    use crate::app_state::local_source::fixture as local;
    let (template, _) = ear_monitor_tests::setup();
    let online = template
        .native_core_snapshot()
        .unwrap()
        .current_item
        .unwrap();
    let current = local::item(local::FILE);
    let mut app = AppState::default();
    let seed = serde_json::from_value(json!({
        "session_users":["Alice"], "session_started_at":1, "updated_at":5,
        "session_played_file":"now.json",
        "backup":{"current_item":current,"playlist":[online],"updated_at":4}
    }))
    .unwrap();
    app.native_execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    })
    .unwrap();
    let restricted = RecordScope::Lan { allow_local: false };
    let lan = app.native_snapshot_for(restricted).unwrap();
    assert_eq!(lan["backup"]["playlist_count"], 1);
    assert_eq!(lan["backup"]["available"], true);
    assert!(lan["backup"].get("preview_titles").is_none());
    assert_eq!(
        app.native_snapshot(true).unwrap()["backup"]["playlist_count"],
        2
    );
    app.native_execute(AppStateRequest::RestoreBackup {
        schema_version: 1,
        reset_av_delay: false,
        now: 6.,
    })
    .unwrap();
    let restored = app.native_core_snapshot().unwrap();
    assert_eq!(
        restored.current_item.unwrap().media_source,
        current.media_source
    );
    assert_eq!(restored.playlist.len(), 1);
    assert_eq!(restored.playlist[0].id, online.id);
    let lan = app.native_snapshot_for(restricted).unwrap();
    assert_eq!(lan["current_item"]["display_title"], local::TITLE);
    assert!(!lan.to_string().contains(local::FILE));
}

#[test]
fn restricted_stats_follow_plays_outside_the_rating_window_and_ignore_device_end_times() {
    let mut app = AppState::default();
    let plays = (0..5).map(|n| json!({
        "item_id":format!("song{n}"),"key":"BV1z84y1p7oS:p1","bvid":"BV1z84y1p7oS","page":1,
        "title":"Song","display_title":"Song","original_url":"","resolved_url":"","part_title":"",
        "aid":1,"cid":2,"played_at":n+1,"threshold_reached":false
    })).collect::<Vec<_>>();
    app.native_execute(AppStateRequest::Initialize {
        schema_version:1,
        state:Box::new(serde_json::from_value(json!({
            "session_started_at":1,"updated_at":8,"session_played_file":"played.json","session_played":plays
        })).unwrap())
    }).unwrap();
    let state = |app: &AppState, allow_local| {
        app.native_snapshot_for(RecordScope::Lan { allow_local })
            .unwrap()
    };
    let limited = state(&app, false);
    assert_eq!(
        limited["played_stats_revision"],
        state(&app, true)["played_stats_revision"]
    );
    let rows = &mut app.data.as_mut().unwrap().session_played;
    rows[0].ended_at = Some(6.);
    assert_eq!(
        limited["played_stats_revision"],
        state(&app, false)["played_stats_revision"]
    );
    app.data.as_mut().unwrap().session_played[0].threshold_reached = true;
    let changed = state(&app, false);
    assert_eq!(limited["session_played"], changed["session_played"]);
    assert_ne!(
        limited["played_stats_revision"],
        changed["played_stats_revision"]
    );
    assert_eq!(
        changed["played_stats_revision"],
        state(&app, true)["played_stats_revision"]
    );
}

#[test]
fn sse_projection_is_shared_until_revision_changes_and_separates_host_fields() {
    let (mut app, _) = setup();
    app.native().startup_warning = "host warning".into();
    let (revision, host) = app.native_sse_frame(true).unwrap();
    let (_, same) = app.native_sse_frame(true).unwrap();
    assert!(std::sync::Arc::ptr_eq(&host, &same));
    let (_, remote) = app.native_sse_frame(false).unwrap();
    assert!(host.contains("host warning"));
    assert!(!remote.contains("host warning"));
    app.native_execute(AppStateRequest::AddSessionUser {
        schema_version: 1,
        name: "Frame Test".into(),
        now: 2.0,
    })
    .unwrap();
    let (changed, next) = app.native_sse_frame(true).unwrap();
    assert!(changed > revision);
    assert!(!std::sync::Arc::ptr_eq(&host, &next));
    assert!(next.contains("Frame Test"));
}

#[test]
fn remote_churn_is_bounded_without_permanently_refusing_new_devices() {
    let (mut app, _) = setup();
    for index in 0..MAX_REMOTE_DEVICES + 20 {
        let token = format!("phone-{index}");
        app.native_join_remote("", token.clone()).unwrap();
        let remote = Identity {
            token,
            loopback: false,
            client: "phone".into(),
        };
        app.native_register(&remote, &json!({"name":"Alice", "claim":true}), false, 2.0)
            .unwrap();
        assert_eq!(app.native_identity(&remote).unwrap()["registered"], true);
        assert!(app.native_session.devices.len() <= MAX_REMOTE_DEVICES);
        assert!(app.data.as_ref().unwrap().remote_identities.len() <= MAX_REMOTE_DEVICES);
    }
    let old = app
        .native_join_remote("phone-0", "replacement".into())
        .unwrap();
    assert_eq!(old, "replacement");
    let recent = format!("phone-{}", MAX_REMOTE_DEVICES + 19);
    assert_eq!(
        app.native_join_remote(&recent, "unused".into()).unwrap(),
        recent
    );
}

#[test]
fn guest_preferences_migrate_to_the_user_and_internet_guests_do_not_change_host_defaults() {
    let (mut app, host) = setup();
    let token = app.native_join_remote("", "guest-phone".into()).unwrap();
    let remote = Identity {
        token,
        loopback: false,
        client: "phone".into(),
    };
    let guest = app.native_pool_key(&remote, "").unwrap();
    app.native_save_pool_config(guest.clone(), json!({"uid_weight":17}))
        .unwrap();
    assert!(
        app.data
            .as_ref()
            .unwrap()
            .gatcha_pool_preferences
            .is_empty()
    );
    app.native_register(&remote, &json!({"name":"Alice", "claim":true}), false, 2.0)
        .unwrap();
    assert!(
        !app.native_session
            .guest_pool_preferences
            .contains_key(&guest)
    );
    assert_eq!(
        app.native_pool_config("user:Alice", &Value::Null)["uid_weight"],
        17
    );
    assert!(app.native_pool_key(&host, "Unregistered").is_err());
    let peer = Identity {
        client: "native-internet:guest-1".into(),
        ..host.clone()
    };
    let key = app.native_pool_key(&peer, "").unwrap();
    app.native_save_pool_config(key.clone(), json!({"uid_weight":29}))
        .unwrap();
    assert_eq!(app.native_pool_config(&key, &Value::Null)["uid_weight"], 29);
    assert_eq!(
        app.native_pool_config("host", &json!({"uid_weight":50}))["uid_weight"],
        50
    );
    assert!(
        !app.data
            .as_ref()
            .unwrap()
            .gatcha_pool_preferences
            .contains_key(&key)
    );
    let exclusions: Vec<String> = (0..20_000).map(|i| format!("1234567{i}")).collect();
    app.native_save_pool_config("user:Alice".into(), json!({"excluded_uids":exclusions}))
        .unwrap();
    assert_eq!(
        app.native_pool_config("user:Alice", &Value::Null)["excluded_uids"]
            .as_array()
            .unwrap()
            .len(),
        20_000
    );
}

#[test]
fn loading_old_remote_state_bounds_devices_and_preserves_every_user_preference() {
    let mut seed: AppStateSeed = serde_json::from_value(
        json!({"session_started_at":1,"session_played_file":"test.json","updated_at":1}),
    )
    .unwrap();
    for index in 0..300 {
        seed.remote_identities
            .insert(format!("digest-{index}"), "Alice".into());
        seed.gatcha_pool_preferences
            .insert(format!("user:{index}"), json!({"updated_at":index}));
    }
    seed.gatcha_pool_preferences
        .insert("device:old".into(), json!({}));
    seed.gatcha_pool_preferences
        .insert("host".into(), json!({"uid_weight":23}));
    bound_saved_remote_state(&mut seed);
    assert_eq!(seed.remote_identities.len(), MAX_REMOTE_DEVICES);
    assert_eq!(seed.gatcha_pool_preferences.len(), 302);
    assert!(seed.gatcha_pool_preferences.contains_key("user:299"));
    assert!(seed.gatcha_pool_preferences.contains_key("user:0"));
    assert!(seed.gatcha_pool_preferences.contains_key("device:old"));
    assert_eq!(seed.gatcha_pool_preferences["host"]["uid_weight"], 23);
}

#[test]
fn pool_preferences_are_user_owned_and_editable_while_refresh_is_running() {
    let (mut app, host) = setup();
    app.native_execute(AppStateRequest::AddSessionUser {
        schema_version: 1,
        name: "Bob".into(),
        now: 1.0,
    })
    .unwrap();
    let token = app.native_join_remote("", "alice-phone".into()).unwrap();
    let remote = Identity {
        token,
        loopback: false,
        client: "remote".into(),
    };
    app.native_register(&remote, &json!({"name":"Alice","claim":true}), false, 2.0)
        .unwrap();
    let alice = app.native_pool_key(&remote, "Bob").unwrap();
    assert_eq!(alice, "user:Alice");
    assert_eq!(alice, app.native_pool_key(&host, "Alice").unwrap());
    let bob = app.native_pool_key(&host, "Bob").unwrap();
    app.native().library_refresh_active = true;
    app.native_save_pool_config(
        alice.clone(),
        json!({"uid_weight":0,"favlist_weight":100,"excluded_uids":["42"]}),
    )
    .unwrap();
    app.native_save_pool_config(bob.clone(), json!({"uid_weight":100,"favlist_weight":0}))
        .unwrap();
    app.native().library_refresh_active = false;
    assert_eq!(
        app.native_pool_config(&alice, &Value::Null)["uid_weight"],
        0
    );
    assert_eq!(
        app.native_pool_config(&bob, &Value::Null)["uid_weight"],
        100
    );
    assert_eq!(
        app.native_pool_config(&alice, &Value::Null)["excluded_uids"],
        json!(["42"])
    );
    assert!(
        app.native_snapshot(false)
            .unwrap()
            .get("gatcha_pool_preferences")
            .is_none()
    );
    app.native_execute(AppStateRequest::ResetRuntime {
        schema_version: 1,
        new_session: SessionArchiveSeed {
            file_name: "reset.json".into(),
            session_started_at: 3.0,
            items: vec![],
        },
        now: 3.0,
    })
    .unwrap();
    for key in [alice, bob] {
        let reset = app.native_pool_config(&key, &json!({"uid_weight":1}));
        assert_eq!(reset["uid_weight"], 50);
        assert_eq!(reset["excluded_uids"], json!([]));
    }
}

#[test]
fn login_diagnostics_are_bounded_not_evicted_by_playback_and_not_in_remote_snapshots() {
    let (mut app, _) = setup();
    for generation in 1..=60 {
        app.native_login_diagnostic(crate::native_host::LoginDiagnostic::new(
            generation, "generate",
        ));
    }
    for n in 0..200 {
        app.native_diagnostic(&json!({"event":"timeupdate"}), n as f64);
    }
    let diagnostics = app.native_diagnostics();
    let log = diagnostics["bilibili_login"].as_array().unwrap();
    assert_eq!(log.len(), 50);
    assert_eq!(log[0]["generation"], 11);
    assert_eq!(log[49]["generation"], 60);
    assert_eq!(diagnostics["events"].as_array().unwrap().len(), 100);
    for is_host in [false, true] {
        assert!(
            !app.native_snapshot(is_host)
                .unwrap()
                .to_string()
                .contains("bilibili_login")
        );
    }
}

fn setup() -> (AppState, Identity) {
    let mut app = AppState::default();
    let seed:AppStateSeed=serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1.0,"session_played_file":"native.json","updated_at":1.0})).unwrap();
    assert!(
        app.execute(AppStateRequest::Initialize {
            schema_version: 1,
            state: Box::new(seed)
        })
        .error()
        .is_none()
    );
    app.native().host_token = "host-token".into();
    let identity = Identity {
        token: "host-token".into(),
        loopback: true,
        client: "host-webview".into(),
    };
    (app, identity)
}

#[test]
fn state_commit_wakes_sse_waiters_without_waiting_for_a_poll_tick() {
    let (mut app, _) = setup();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let changed = state_changes().notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        app.native_execute(AppStateRequest::AddSessionUser {
            schema_version: 1,
            name: "Bob".into(),
            now: 2.0,
        })
        .unwrap();
        tokio::time::timeout(std::time::Duration::from_millis(100), changed)
            .await
            .expect("committed state wakes subscribers");
    });
}

fn ready(app: &mut AppState) -> (AppSnapshot, Value) {
    ready_at(app, None)
}

fn ready_at(app: &mut AppState, cache_root: Option<&Path>) -> (AppSnapshot, Value) {
    let item:PlaylistItem=serde_json::from_value(json!({"id":"first","original_url":"https://www.bilibili.com/video/BV1z84y1p7oS","resolved_url":"https://www.bilibili.com/video/BV1z84y1p7oS?p=1","bvid":"BV1z84y1p7oS","aid":1,"cid":2,"page":1,"title":"Song","part_title":"P1","display_title":"Song","cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[2],"selected_durations":[120],"selected_parts":["P1"],"available_pages":[1],"available_cids":[2],"available_durations":[120],"available_parts":["P1"]})).unwrap();
    app.native_execute(AppStateRequest::AddItem {
        requester_user_id: None,

        schema_version: 1,
        item,
        position: "tail".into(),
        requester_name: "Alice".into(),
        reset_av_delay: false,
        allow_repeat: false,
        now: 2.0,
    })
    .unwrap();
    let item = app.native_core_snapshot().unwrap().current_item.unwrap();
    let reservation = app
        .native_execute(AppStateRequest::BeginCacheAttempt {
            schema_version: 1,
            item_id: item.id.clone(),
            expected_item_incarnation_id: item.item_incarnation_id,
        })
        .unwrap();
    let directory = reservation["artifact_relative_directory"].as_str().unwrap();
    if let Some(root) = cache_root {
        let path = root.join(directory);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("video.mp4"), b"video").unwrap();
        std::fs::write(path.join("audio.m4a"), b"audio").unwrap();
    }
    let event:CacheEvent=serde_json::from_value(json!({"kind":"ready","message":"ready","video_relative_path":format!("{directory}/video.mp4"),"video_media_url":format!("/media/{directory}/video.mp4"),"audio_variants":[{"id":"p1_p1","label":"P1","page":1,"audio_url":format!("/media/{directory}/audio.m4a")}],"selected_audio_variant_id":"p1_p1","item_incarnation_id":reservation["item_incarnation_id"],"artifact_set_id":reservation["artifact_set_id"],"artifact_relative_directory":directory})).unwrap();
    app.native_execute(AppStateRequest::ApplyCacheEvent {
        schema_version: 1,
        item_id: item.id,
        cache_attempt_token: reservation["cache_attempt_token"].as_u64().unwrap(),
        event,
        now: 3.0,
    })
    .unwrap();
    let snapshot = app.native_core_snapshot().unwrap();
    let claim = json!({"playback_generation":snapshot.playback_generation,"item_incarnation_id":reservation["item_incarnation_id"],"artifact_set_id":reservation["artifact_set_id"]});
    (snapshot, claim)
}

#[test]
fn local_ip_is_not_host_authority_and_old_visitors_do_not_fill_the_room() {
    let (mut app, host) = setup();
    assert!(app.native_authorize(&host, true).unwrap());
    let forged = Identity {
        token: String::new(),
        ..host.clone()
    };
    assert!(app.native_authorize(&forged, true).is_err());
    // Even a correct bootstrap token must not grant Host authority to a LAN
    // peer. Cross-site entry handling must preserve the actual peer check.
    let non_loopback = Identity {
        loopback: false,
        ..host.clone()
    };
    assert!(app.native_authorize(&non_loopback, true).is_err());
    let remote = Identity {
        token: "remote0".into(),
        loopback: false,
        client: "phone".into(),
    };
    for index in 0..64 {
        app.native_join_remote("", format!("remote{index}"))
            .unwrap();
    }
    assert_eq!(
        app.native_join_remote("", "visitor65".into()).unwrap(),
        "visitor65"
    );
    assert_eq!(
        app.native_join_remote("remote0", "unused".into()).unwrap(),
        "remote0"
    );
    assert!(app.native_authorize(&remote, true).is_err());
    assert!(!app.native_authorize(&remote, false).unwrap());
    assert!(app.native_requester(&remote, "Alice").is_err());
    assert_eq!(
        app.native_register(&remote, &json!({"name":"Alice"}), false, 2.0)
            .unwrap_err()
            .code,
        "session_user_already_exists"
    );
    app.native_register(&remote, &json!({"name":"Alice","claim":true}), false, 2.0)
        .unwrap();
    assert_eq!(
        app.native_requester(&remote, "Spoofed user").unwrap(),
        "Alice"
    );
    app.execute(AppStateRequest::Shutdown { schema_version: 1 });
    assert!(app.native_authorize(&host, true).is_err());
}

#[test]
fn runtime_reset_reclaims_remote_devices_only_after_a_successful_commit() {
    let (mut app, host) = setup();
    app.data.as_mut().unwrap().native_session_choice_pending = true;
    for index in 0..10 {
        app.native_join_remote("", format!("remote{index}"))
            .unwrap();
    }
    let remote = Identity {
        token: "remote0".into(),
        loopback: false,
        client: "phone".into(),
    };
    app.native_register(&remote, &json!({"name":"Alice", "claim":true}), false, 2.0)
        .unwrap();
    let reset = |file_name: &str| AppStateRequest::ResetRuntime {
        schema_version: 1,
        new_session: SessionArchiveSeed {
            file_name: file_name.into(),
            session_started_at: 3.0,
            items: vec![],
        },
        now: 3.0,
    };
    assert!(app.native_execute(reset("../invalid.json")).is_err());
    assert!(app.native_session_choice_pending());
    assert_eq!(app.native_requester(&remote, "").unwrap(), "Alice");
    assert_eq!(
        app.native_session.devices.len(),
        10,
        "failed reset must preserve admitted devices"
    );
    app.native_execute(reset("next.json")).unwrap();
    assert!(!app.native_session_choice_pending());
    assert!(app.native_authorize(&host, true).unwrap());
    assert!(app.native_authorize(&remote, false).is_err());
    assert!(app.native_core_snapshot().unwrap().session_users.is_empty());
    assert_eq!(
        app.native_join_remote("remote0", "new-remote".into())
            .unwrap(),
        "new-remote"
    );
    assert_eq!(
        app.native_identity(&Identity {
            token: "new-remote".into(),
            ..remote
        })
        .unwrap()["registered"],
        false
    );
}

#[test]
fn remote_identity_revocation_survives_same_name_reuse_and_failed_commits() {
    let (mut app, _) = setup();
    let root = std::env::temp_dir().join(format!(
        "bilikara-identity-revocation-{}",
        crate::native_host::token().unwrap()
    ));
    let seed: AppStateSeed = serde_json::from_value(json!({
        "session_users":["Alice"], "session_started_at":1.0,
        "session_played_file":"native.json", "updated_at":1.0
    }))
    .unwrap();
    app.execute(AppStateRequest::Shutdown { schema_version: 1 });
    assert!(app.initialize_native(&root, seed).error().is_none());
    app.native_join_remote("", "remote".into()).unwrap();
    let remote = Identity {
        token: "remote".into(),
        loopback: false,
        client: "phone".into(),
    };
    app.native_register(&remote, &json!({"name":"Alice", "claim":true}), false, 2.0)
        .unwrap();
    let identity_before = app.native_identity(&remote).unwrap();
    let remove = || AppStateRequest::RemoveSessionUser {
        schema_version: 1,
        name: "Alice".into(),
        now: 3.0,
    };
    // A storage rejection cannot revoke a still-committed singer's identity.
    let before = std::fs::read(root.join("host-state.json")).unwrap();
    std::fs::create_dir(root.join("host-state.pending")).unwrap();
    assert!(app.execute(remove()).error().is_some());
    assert_eq!(app.native_requester(&remote, "").unwrap(), "Alice");
    assert_eq!(app.native_identity(&remote).unwrap(), identity_before);
    assert_eq!(std::fs::read(root.join("host-state.json")).unwrap(), before);
    std::fs::remove_dir(root.join("host-state.pending")).unwrap();

    // Use the shared command boundary, not just the HTTP adapter wrapper.
    assert!(app.execute(remove()).error().is_none());
    assert!(app.native_requester(&remote, "Alice").is_err());
    // SSE may coalesce remove+add into one snapshot with the same user list.
    // Its identity marker must still tell the frontend to recheck registration.
    assert_ne!(
        app.native_snapshot(false).unwrap()["remote_session_id"],
        identity_before["session_id"]
    );
    assert!(
        app.execute(AppStateRequest::AddSessionUser {
            schema_version: 1,
            name: "Alice".into(),
            now: 4.0,
        })
        .error()
        .is_none()
    );
    assert!(app.native_requester(&remote, "Alice").is_err());
    assert_eq!(
        app.native_register(&remote, &json!({"name":"Alice"}), true, 5.0)
            .unwrap_err()
            .code,
        "identity_required"
    );
    assert_eq!(
        app.native_register(&remote, &json!({"name":"Alice"}), false, 5.0)
            .unwrap_err()
            .code,
        "session_user_already_exists"
    );
    // Explicitly claiming a name still works; revocation is not a device ban.
    app.native_register(&remote, &json!({"name":"Alice", "claim":true}), false, 5.0)
        .unwrap();
    assert_eq!(app.native_requester(&remote, "Spoof").unwrap(), "Alice");
    assert!(app.native_authorize(&remote, true).is_err());
    app.execute(AppStateRequest::Shutdown { schema_version: 1 });
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_remote_identity_cannot_use_rename_to_register_in_a_new_session() {
    let (mut app, _) = setup();
    app.native_join_remote("", "remote".into()).unwrap();
    let remote = Identity {
        token: "remote".into(),
        loopback: false,
        client: "phone".into(),
    };
    app.native_register(&remote, &json!({"name":"Alice", "claim":true}), false, 2.0)
        .unwrap();
    app.data.as_mut().unwrap().native_session_choice_pending = true;
    app.native_execute(AppStateRequest::ResolveNativeSession {
        schema_version: 1,
        continue_previous: false,
        new_session: SessionArchiveSeed {
            file_name: "new-session.json".into(),
            session_started_at: 3.0,
            items: vec![],
        },
        now: 3.0,
    })
    .unwrap();
    assert_eq!(app.native_identity(&remote).unwrap()["registered"], false);
    assert_eq!(
        app.native_register(&remote, &json!({"name":"Alice"}), true, 4.0)
            .unwrap_err()
            .code,
        "identity_required"
    );
    assert!(app.native_core_snapshot().unwrap().session_users.is_empty());
}

#[test]
fn remote_registration_claim_and_rename_share_the_session_name_policy() {
    let (mut app, _) = setup();
    app.native_join_remote("", "remote".into()).unwrap();
    let remote = Identity {
        token: "remote".into(),
        loopback: false,
        client: "phone".into(),
    };
    let registered = app
        .native_register(&remote, &json!({"name":"  Alice\t Smith  "}), false, 2.0)
        .unwrap();
    assert_eq!(registered["registered"], true);
    assert_eq!(registered["name"], "Alice Smith");
    assert_eq!(
        app.native_requester(&remote, "Spoof").unwrap(),
        "Alice Smith"
    );

    app.native_join_remote("", "claimant".into()).unwrap();
    let claimant = Identity {
        token: "claimant".into(),
        ..remote.clone()
    };
    assert_eq!(
        app.native_register(&claimant, &json!({"name":"Alice   Smith"}), false, 2.0)
            .unwrap_err()
            .code,
        "session_user_already_exists"
    );
    app.native_register(
        &claimant,
        &json!({"name":"Alice   Smith", "claim":true}),
        false,
        2.0,
    )
    .unwrap();
    let renamed = app
        .native_register(&remote, &json!({"name":" New\n Name "}), true, 3.0)
        .unwrap();
    assert_eq!(renamed["name"], "New Name");
    assert_eq!(app.native_requester(&remote, "").unwrap(), "New Name");
    let other_device = app.native_identity(&claimant).unwrap();
    assert_eq!(other_device["registered"], true);
    assert_eq!(other_device["name"], "New Name");
    assert_eq!(other_device["user_id"], renamed["user_id"]);
}

#[test]
fn defer_current_keeps_ready_artifacts_but_revokes_old_playhead_and_controls() {
    let (mut app, host) = setup();
    let (first, claim) = ready(&mut app);
    let original = first.current_item.unwrap();
    let mut second = original.clone();
    second.id = "second".into();
    second.bvid = "BV-second".into();
    app.native_execute(AppStateRequest::AddItem {
        schema_version: 1,
        item: second,
        position: "tail".into(),
        requester_name: "Alice".into(),
        requester_user_id: None,
        reset_av_delay: false,
        allow_repeat: false,
        now: 4.0,
    })
    .unwrap();
    app.native_claim(&host, &claim, false).unwrap();
    let old_status = json!({"item_id":"first","playback_generation":first.playback_generation,
        "status_sequence":1,"observed_phase":"playing","is_paused":false,"current_time":70.0,"duration":120.0});
    app.native_player_status(&host, &old_status, 5.0).unwrap();
    app.native_control(
        &host,
        &json!({"item_id":"first","playback_generation":first.playback_generation,
        "action":"seek-absolute","target_seconds":80.0}),
        5.0,
    )
    .unwrap();
    app.native_execute(AppStateRequest::DeferCurrentItem {
        schema_version: 1,
        item_id: "first".into(),
        expected_item_incarnation_id: original.item_incarnation_id.clone(),
        expected_playback_generation: first.playback_generation,
        expected_playlist_item_ids: vec!["second".into()],
        target_index: 0,
        reset_av_delay: false,
        now: 6.0,
    })
    .unwrap();
    assert!(app.player_control_head().is_none());
    assert!(app.native_snapshot(false).unwrap()["player_status"].is_null());
    let next = app.native_core_snapshot().unwrap();
    app.native_execute(AppStateRequest::AdvanceToNext {
        expected_queue_version: None,
        schema_version: 1,
        expected_playback_generation: next.playback_generation,
        reset_av_delay: false,
        now: 7.0,
    })
    .unwrap();
    let replay = app.native_core_snapshot().unwrap();
    let returned = replay.current_item.unwrap();
    assert_eq!(returned.item_incarnation_id, original.item_incarnation_id);
    assert_eq!(returned.artifact_set_id, original.artifact_set_id);
    assert_eq!(returned.audio_variants, original.audio_variants);
    assert_eq!(returned.video_media_url, original.video_media_url);
    assert_eq!(
        returned.selected_audio_variant_id,
        original.selected_audio_variant_id
    );
    assert_eq!(returned.cache_status, "ready");
    assert!(replay.playback_generation > next.playback_generation);
    assert!(!replay.current_item_started);
    assert!(app.native_player_status(&host, &old_status, 8.0).is_err());
    assert!(app.native_snapshot(false).unwrap()["player_status"].is_null());
}

#[test]
fn local_prefetch_waits_for_a_fresh_observation_of_the_claimed_generation() {
    let (mut app, host) = setup();
    let (snapshot, claim) = ready(&mut app);
    let generation = snapshot.playback_generation;
    app.native_claim(&host, &claim, false).unwrap();
    assert!(app.native().web_unreported(generation));
    assert!(!app.native().web_unreported(generation + 1));
    let mut report = json!({
        "item_id": "first", "playback_generation": generation, "status_sequence": 1,
        "observed_phase": "playing", "is_paused": false, "current_time": 7.0, "duration": 120.0,
        "local_cache_hold": true
    });
    app.native_player_status(&host, &report, 11.0).unwrap();
    assert!(!app.native().web_unreported(generation));
    assert!(app.native().web_cache_hold(generation));
    assert!(!app.native().web_cache_hold(generation + 1));
    let state = app.native_snapshot(false).unwrap();
    assert!(state["player_status"].get("local_cache_hold").is_none());
    report["local_cache_hold"] = json!(false);
    assert_eq!(
        app.native_player_status(&host, &report, 12.0).unwrap()["duplicate"],
        true
    );
    assert!(app.native().web_cache_hold(generation));
    report["status_sequence"] = json!(2);
    app.native_player_status(&host, &report, 13.0).unwrap();
    assert!(!app.native().web_cache_hold(generation));
    report["local_cache_hold"] = json!(true);
    report["status_sequence"] = json!(1);
    assert!(app.native_player_status(&host, &report, 14.0).is_err());
    assert!(!app.native().web_cache_hold(generation));
}

#[test]
fn a_song_that_waits_for_a_press_leaves_the_disk_to_the_next_local_video() {
    let (mut app, host) = setup();
    let (snapshot, claim) = ready(&mut app);
    app.native_claim(&host, &claim, false).unwrap();
    let mut video =
        crate::PlaylistItem::registered_local(&"a".repeat(32), "video", "", None).unwrap();
    (video.id, video.item_incarnation_id) = ("video".into(), format!("i-{:032x}-{:016x}", 1, 9));
    app.data.as_mut().unwrap().playlist.push(video);
    let mut prefetch = bilikara_rust::local_cache::Prefetch::default();
    let mut starts = |app: &AppState, now| {
        let window = app.local_cache_window();
        assert!(window.output_busy && window.waiting.as_deref() == Some("video"));
        prefetch
            .observe(now, window.unstable, window.unsettled)
            .start
    };
    let mut sequence = 0;
    let mut report = |app: &mut AppState, phase: &str, hold: bool| {
        sequence += 1;
        let status = json!({"item_id":"first","playback_generation":snapshot.playback_generation,
            "status_sequence":sequence,"observed_phase":phase,"is_paused":phase != "playing",
            "current_time":7.0,"duration":120.0,"local_cache_hold":hold});
        app.native_player_status(&host, &status, 30.0).unwrap();
    };
    // After an unlock the page may not play without a press.
    report(&mut app, "needs-user-gesture", false);
    assert!(starts(&app, 0) && starts(&app, 600_000));
    // The press: the song has the disk at once, then its next one again.
    report(&mut app, "starting", false);
    assert!(!starts(&app, 600_200));
    report(&mut app, "playing", false);
    assert!(!starts(&app, 600_400) && starts(&app, 602_200));
    // A start that says nothing more does not hold it for ever.
    report(&mut app, "starting", false);
    assert!(!starts(&app, 700_000) && !starts(&app, 704_800));
    assert!(starts(&app, 705_000));
    // A player that runs short keeps its whole claim.
    report(&mut app, "playing", true);
    assert!(
        (710_000..800_000)
            .step_by(200)
            .all(|now| !starts(&app, now))
    );
}

#[test]
fn the_player_of_the_host_holds_the_next_split_while_a_cast_is_interrupted() {
    let (mut app, host) = setup();
    let (snapshot, claim) = ready(&mut app);
    app.native_claim(&host, &claim, false).unwrap();
    let mut video =
        crate::PlaylistItem::registered_local(&"a".repeat(32), "video", "", None).unwrap();
    (video.id, video.item_incarnation_id) = ("video".into(), format!("i-{:032x}-{:016x}", 1, 9));
    app.data.as_mut().unwrap().playlist.push(video);
    let mut sequence = 0;
    for state in ["aside", "retrying", "over"] {
        app.native().cast.test_between_outputs(state);
        // No observation of this song yet, then a player that runs short.
        for (phase, hold) in [("starting", false), ("playing", true), ("playing", false)] {
            sequence += 1;
            let status = json!({"item_id":"first","playback_generation":snapshot.playback_generation,
                "status_sequence":sequence,"observed_phase":phase,"is_paused":phase != "playing",
                "current_time":7.0,"duration":120.0,"local_cache_hold":hold});
            app.native_player_status(&host, &status, 30.0).unwrap();
            let window = app.local_cache_window();
            assert_eq!(window.casting, state != "over", "{state}");
            assert!(window.output_busy, "{state} {phase}");
            assert_eq!(window.unstable, hold, "{state} {phase}");
            assert_eq!(window.unsettled, phase == "starting", "{state} {phase}");
        }
    }
}

#[test]
fn native_played_timestamp_uses_first_accepted_playing_observation() {
    let (mut app, host) = setup();
    let (snapshot, claim) = ready(&mut app);
    assert!(
        snapshot.session_played.is_empty(),
        "cache readiness is not playback"
    );
    app.native_claim(&host, &claim, false).unwrap();
    let mut status = json!({"item_id":"first","playback_generation":snapshot.playback_generation,
        "status_sequence":1,"observed_phase":"starting","is_paused":true,"current_time":0.0,"duration":120.0});
    app.native_player_status(&host, &status, 30.0).unwrap();
    assert!(
        app.native_core_snapshot()
            .unwrap()
            .session_played
            .is_empty()
    );
    status["status_sequence"] = json!(2);
    status["observed_phase"] = json!("playing");
    status["is_paused"] = json!(false);
    app.native_player_status(&host, &status, 90.0).unwrap();
    let started = app.native_core_snapshot().unwrap();
    assert!(started.current_item_started);
    assert_eq!(started.session_played.len(), 1);
    assert_eq!(started.session_played[0].played_at, 90.0);
    assert_eq!(started.session_played[0].requester_name, "Alice");
    assert_eq!(
        app.native_player_status(&host, &status, 95.0).unwrap()["duplicate"],
        true
    );
    let mut stale = status.clone();
    stale["status_sequence"] = json!(1);
    assert!(app.native_player_status(&host, &stale, 96.0).is_err());
    status["status_sequence"] = json!(3);
    status["current_time"] = json!(5.0);
    status["observed_phase"] = json!("paused");
    status["is_paused"] = json!(true);
    app.native_player_status(&host, &status, 100.0).unwrap();
    // A reset/recovered renderer must not replace a previously confirmed start.
    app.native_execute(AppStateRequest::ResetPlayer {
        schema_version: 1,
        now: 110.0,
    })
    .unwrap();
    app.native_execute(AppStateRequest::MarkCurrentItemStarted {
        schema_version: 1,
        item_id: "first".into(),
        now: 120.0,
    })
    .unwrap();
    let recovered = app.native_core_snapshot().unwrap();
    assert_eq!(recovered.session_played.len(), 1);
    assert_eq!(recovered.session_played[0].played_at, 90.0);
}

#[test]
fn a_player_reset_does_not_give_back_a_permission() {
    let (mut app, _) = setup();
    for request in [
        AppStateRequest::SetKeyShift {
            schema_version: 1,
            key_shift: 2,
            now: 4.0,
        },
        AppStateRequest::SetSongAdvanceDelay {
            schema_version: 1,
            delay_seconds: 9,
            now: 4.0,
        },
        AppStateRequest::SetDefaultAudioTrack {
            schema_version: 1,
            default_audio_track: DefaultAudioTrack::PreferOffVocal,
            now: 4.0,
        },
        AppStateRequest::SetEarMonitorEnabled {
            schema_version: 1,
            enabled: false,
            now: 4.0,
        },
    ] {
        app.native_execute(request).unwrap();
    }
    app.native_execute(AppStateRequest::ResetPlayer {
        schema_version: 1,
        now: 5.0,
    })
    .unwrap();
    let after = app.native_core_snapshot().unwrap().player_settings;
    assert_eq!((after.volume_percent, after.key_shift), (100, 0));
    assert_eq!(after.song_advance_delay_seconds, 3);
    assert_eq!(after.default_audio_track, DefaultAudioTrack::Default);
    assert!(!after.ear_monitor_enabled);
}

#[test]
fn missing_duration_accepts_status_and_playback_commands_without_history() {
    let (mut app, host) = setup();
    let (snapshot, claim) = ready(&mut app);
    app.native_claim(&host, &claim, false).unwrap();
    let generation = snapshot.playback_generation;
    app.native_player_status(
        &host,
        &json!({"item_id":"first","playback_generation":generation,
        "status_sequence":1,"observed_phase":"playing","is_paused":false,"current_time":25.0}),
        4.0,
    )
    .unwrap();
    assert_eq!(
        app.native_snapshot(false).unwrap()["player_status"]["duration"].as_f64(),
        Some(0.0)
    );
    assert!(!app.native_core_snapshot().unwrap().current_item_started);
    for action in ["play", "pause", "seek-absolute", "next-track"] {
        app.native_control(
            &host,
            &json!({"item_id":"first","playback_generation":generation,
            "action":action,"target_seconds":30.0}),
            4.0,
        )
        .unwrap();
    }
    app.native_execute(AppStateRequest::AdvanceToNext {
        expected_queue_version: None,
        schema_version: 1,
        expected_playback_generation: generation,
        reset_av_delay: false,
        now: 5.0,
    })
    .unwrap();
    assert!(app.native_core_snapshot().unwrap().history.is_empty());
}

#[test]
fn playback_claim_status_and_commands_are_exact_generation_bound() {
    let (mut app, host) = setup();
    let (snapshot, claim) = ready(&mut app);
    // An output that has the song says so: the page asks again when it comes back.
    app.native_session.cast.owns_playback = true;
    assert_eq!(
        app.native_claim(&host, &claim, false).unwrap(),
        json!({"claimed":false,"output":true})
    );
    app.native_session.cast.owns_playback = false;
    assert_eq!(
        app.native_claim(&host, &claim, false).unwrap(),
        json!({"claimed":true})
    );
    let intruder = Identity {
        client: "another-webview".into(),
        ..host.clone()
    };
    assert_eq!(
        app.native_claim(&intruder, &claim, false).unwrap(),
        json!({"claimed":false})
    );
    let status = json!({"item_id":"first","playback_generation":snapshot.playback_generation,"status_sequence":1,"observed_phase":"playing","is_paused":false,"current_time":25.0,"duration":120.0});
    app.native_player_status(&host, &status, 4.0).unwrap();
    assert_eq!(
        app.native_snapshot(false).unwrap()["player_status"]["current_time"],
        25.0
    );
    assert!(app.native_player_status(&intruder, &status, 4.0).is_err());
    assert_eq!(
        app.native_player_status(&host, &status, 4.0).unwrap()["duplicate"],
        true
    );
    let mut conflict = status.clone();
    conflict["current_time"] = json!(2.0);
    assert!(app.native_player_status(&host, &conflict, 4.0).is_err());
    let control = json!({"item_id":"first","playback_generation":snapshot.playback_generation,"action":"pause"});
    app.native_control(&host, &control, 4.0).unwrap();
    app.native_execute(AppStateRequest::RestartPlaybackProgram { schema_version: 1 })
        .unwrap();
    assert!(app.native_control(&host, &control, 5.0).is_err());
    assert!(app.native_player_status(&host, &status, 5.0).is_err());
    let view = app.native_snapshot(true).unwrap();
    assert!(view["player_status"].is_null());
    assert!(view["player_control_command"].is_null());
}

#[test]
fn rapid_controls_are_queued_and_future_ack_cannot_drop_them() {
    let (mut app, host) = setup();
    let (snapshot, _) = ready(&mut app);
    let control = json!({"item_id":"first","playback_generation":snapshot.playback_generation,"action":"seek-relative","delta_seconds":15});
    for _ in 0..16 {
        app.native_control(&host, &control, 4.0).unwrap();
    }
    assert_eq!(
        app.native_control(&host, &control, 4.0).unwrap_err().status,
        429
    );
    app.native_ack(&host, &json!({"seq":999})).unwrap();
    assert_eq!(
        app.native_snapshot(true).unwrap()["player_control_command"]["seq"],
        1
    );
    app.native_ack(&host, &json!({"seq":1})).unwrap();
    assert_eq!(
        app.native_snapshot(true).unwrap()["player_control_command"]["seq"],
        2
    );
    assert!(app.native_snapshot(false).unwrap()["player_control_command"].is_null());
}

#[test]
fn playback_delivery_diagnostics_read_the_authoritative_head_without_exposing_owners() {
    let (mut app, host) = setup();
    let (snapshot, _) = ready(&mut app);
    let program = snapshot.playback_program.as_ref().unwrap();
    app.native_claim(&host, &json!({"playback_generation":snapshot.playback_generation,
        "item_incarnation_id":program.item_incarnation_id,"artifact_set_id":program.artifact_set_id}), false).unwrap();
    app.native_player_status(&host, &json!({"item_id":"first","playback_generation":snapshot.playback_generation,
        "status_sequence":1,"observed_phase":"playing","is_paused":false,"current_time":25.0,"duration":120.0}),4.0).unwrap();
    let command = json!({"item_id":"first","playback_generation":snapshot.playback_generation,"action":"pause"});
    app.native_control(&host, &command, 4.0).unwrap();
    let before_revision = app.native().revision;
    let facts = app.native_diagnostics();
    assert_eq!(facts["playback_delivery"]["head"]["seq"], 1);
    assert_eq!(facts["playback_delivery"]["head"]["action"], "pause");
    assert_eq!(
        facts["playback_delivery"]["claim_generation"],
        snapshot.playback_generation
    );
    assert_eq!(
        facts["playback_delivery"]["observation"]["current_time"],
        25.0
    );
    assert_eq!(app.native().revision, before_revision);
    assert!(!facts.to_string().contains("host-token"));
    assert!(!facts.to_string().contains("host-webview"));
    app.native_ack(&host, &json!({"seq":1})).unwrap();
    assert!(app.native_diagnostics()["playback_delivery"]["head"].is_null());
}

#[test]
fn native_and_ffi_controls_share_one_fifo_and_host_only_ack() {
    let (mut app, host) = setup();
    let (snapshot, _) = ready(&mut app);
    let generation = snapshot.playback_generation;
    app.native_control(
        &host,
        &json!({"item_id":"first","playback_generation":generation,
        "action":"seek-relative","delta_seconds":7}),
        4.0,
    )
    .unwrap();
    app.native_execute(AppStateRequest::IssuePlayerControl {
        schema_version: 1,
        control: PlayerControlInput {
            expected_queue_version: None,
            action: "seek-relative".into(),
            playback_generation: generation,
            item_id: "first".into(),
            delta_seconds: 11.0,
            target_seconds: None,
            play_intent: None,
        },
        now: 4.0,
    })
    .unwrap();
    let remote = Identity {
        token: "unknown".into(),
        loopback: false,
        client: "remote".into(),
    };
    assert_eq!(
        app.native_ack(&remote, &json!({"seq":1}))
            .unwrap_err()
            .status,
        403
    );
    assert_eq!(
        app.native_control(&remote, &json!({}), 5.0)
            .unwrap_err()
            .status,
        403
    );
    assert_eq!(
        app.native_snapshot(true).unwrap()["player_control_command"]["delta_seconds"],
        7.0
    );
    app.native_execute(AppStateRequest::AckPlayerControl {
        schema_version: 1,
        seq: 1,
    })
    .unwrap();
    assert_eq!(
        app.native_snapshot(true).unwrap()["player_control_command"]["delta_seconds"],
        11.0
    );
    app.native_ack(&host, &json!({"seq":2})).unwrap();
    assert!(
        app.native_execute(AppStateRequest::PlayerControlSnapshot { schema_version: 1 })
            .unwrap()["command"]
            .is_null()
    );
}

#[test]
fn cache_retirement_waits_for_queue_player_and_all_media_readers() {
    let (mut app, host) = setup();
    let root = std::env::temp_dir().join(format!("bilikara-native-readers-{}", std::process::id()));
    app.open_artifact_lifetime(&root).unwrap();
    let (snapshot, claim) = ready_at(&mut app, Some(&root));
    let item = snapshot.current_item.unwrap();
    let i = &item.item_incarnation_id;
    let a = &item.artifact_set_id;
    assert!(!app.can_retire_artifact(i, a));
    let first = app.native_pin_media(&item.video_media_url).unwrap();
    let second = app.native_pin_media(&item.video_media_url).unwrap();
    app.native_claim(&host, &claim, false).unwrap();
    app.native_execute(AppStateRequest::RemoveItem {
        reset_av_delay: false,
        expected_queue_version: None,
        schema_version: 1,
        item_id: item.id.clone(),
        now: 5.0,
    })
    .unwrap();
    assert!(app.native_pin_media(&item.video_media_url).is_err());
    assert!(!app.can_retire_artifact(i, a));
    app.native_release_claim();
    app.native_unpin_media(&first);
    assert!(!app.can_retire_artifact(i, a));
    app.native_unpin_media(&second);
    assert!(app.can_retire_artifact(i, a));
    assert!(!app.can_retire_artifact("../credentials", a));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cache_retirement_preserves_inflight_publication_reservations() {
    let (mut app, _) = setup();
    let (snapshot, _) = ready(&mut app);
    let item = snapshot.current_item.unwrap();
    let reservation = app
        .native_execute(AppStateRequest::BeginCacheAttempt {
            schema_version: 1,
            item_id: item.id.clone(),
            expected_item_incarnation_id: item.item_incarnation_id.clone(),
        })
        .unwrap();
    let artifact = reservation["artifact_set_id"].as_str().unwrap();
    assert_ne!(artifact, item.artifact_set_id);
    assert!(!app.can_retire_artifact(&item.item_incarnation_id, artifact));
    app.native_execute(AppStateRequest::RemoveItem {
        reset_av_delay: false,
        expected_queue_version: None,
        schema_version: 1,
        item_id: item.id.clone(),
        now: 5.0,
    })
    .unwrap();
    assert!(!app.can_retire_artifact(&item.item_incarnation_id, artifact));
    app.settle_artifact_attempt(
        &item.id,
        reservation["cache_attempt_token"].as_u64().unwrap(),
    );
    assert!(app.can_retire_artifact(&item.item_incarnation_id, artifact));
}

#[test]
fn bounded_native_diagnostics_keep_playback_facts_not_credentials_or_urls() {
    let (mut app, _) = setup();
    for _ in 0..120 {
        app.native_diagnostic(
            &json!({"event":"error", "media_kind":"audio", "paused":true,
            "error_code":4, "action":"reload", "cookie":"secret", "url":"https://private"}),
            1.0,
        );
    }
    let result = app.native_diagnostics();
    let events = result["events"].as_array().unwrap();
    assert_eq!(events.len(), 100);
    assert_eq!(events[0]["paused"], true);
    assert_eq!(events[0]["error_code"], 4);
    assert_eq!(events[0]["action"], "reload");
    assert!(!result.to_string().contains("secret"));
    assert!(!result.to_string().contains("https://private"));
}

#[test]
fn native_diagnostics_preserve_split_output_clock_facts_as_typed_values() {
    let (mut app, _) = setup();
    app.native_diagnostic(
        &json!({
            "event": "sync-wait-for-audio-clock",
            "audio_current_time": 30.1, "video_current_time": 30.4,
            "drift_seconds": 0.3, "effective_av_delay_seconds": 0.0,
            "drift_before_correction_seconds": -0.6,
            "correction_target_audio_time": 30.4,
            "sync_force_correction": true,
            "local_video_held_for_audio": true,
            "local_video_deferred_recovery": false,
            "audio_ready_state": 4, "video_ready_state": 4,
            "audio_paused": false, "video_paused": true,
            "audio_seeking": false, "video_seeking": false,
            "audio_playback_rate": 1.0, "video_playback_rate": 1.0,
            "dropped_video_frames": 2, "total_video_frames": 300,
            "audio_buffered_end": "https://private",
            "video_buffered_end": {"cookie": "secret"},
        }),
        1.0,
    );
    let result = app.native_diagnostics();
    let event = &result["events"][0];
    assert_eq!(event["audio_current_time"], 30.1);
    assert_eq!(event["video_current_time"], 30.4);
    assert_eq!(event["drift_seconds"], 0.3);
    assert_eq!(event["drift_before_correction_seconds"], -0.6);
    assert_eq!(event["correction_target_audio_time"], 30.4);
    assert_eq!(event["sync_force_correction"], true);
    assert_eq!(event["local_video_held_for_audio"], true);
    assert_eq!(event["local_video_deferred_recovery"], false);
    assert_eq!(event["audio_ready_state"], 4);
    assert_eq!(event["audio_paused"], false);
    assert_eq!(event["video_paused"], true);
    assert_eq!(event["audio_seeking"], false);
    assert_eq!(event["audio_playback_rate"], 1.0);
    assert_eq!(event["dropped_video_frames"], 2);
    assert_eq!(event["total_video_frames"], 300);
    assert!(!result.to_string().contains("secret"));
    assert!(!result.to_string().contains("https://private"));
}

#[test]
fn native_sync_decision_measurements_reject_text_and_objects() {
    let (mut app, _) = setup();
    app.native_diagnostic(
        &json!({
            "event": "sync-audio-drift-correction",
            "drift_before_correction_seconds": "secret",
            "correction_target_audio_time": {"url":"https://private"},
            "sync_force_correction": "secret",
            "local_video_held_for_audio": 1,
            "local_video_deferred_recovery": {},
        }),
        1.0,
    );
    let result = app.native_diagnostics();
    let event = &result["events"][0];
    assert_eq!(event.as_object().unwrap().len(), 2); // event and at only
}

#[test]
fn a_phones_decoder_limits_its_downloads_but_never_stops_them() {
    let (mut app, host) = setup();
    let quality = |app: &mut AppState| {
        let session = app.native();
        assert!(!session.desktop);
        crate::native_host::preferences::MediaSelection::for_output(
            &session.cache_policy,
            &session.player_media,
            false,
            false,
        )
        .quality
    };
    assert_eq!(quality(&mut app), "1080P 高帧率");
    for (index, expected) in [(0, "1080P 高帧率"), (1, "1080P 高清"), (2, "720P 高清")] {
        let report =
            json!({"hevc_supported":false,"avc_supported":true,"max_avc_quality_index":index});
        let revision = app.native().revision;
        app.native_media_capabilities(&host, &report).unwrap();
        assert_eq!(quality(&mut app), expected);
        // Pages hear about a limit, not about every report.
        assert_eq!(app.native().revision, revision + u64::from(index > 0));
    }
    let none = json!({"hevc_supported":false,"avc_supported":false,"max_avc_quality_index":4});
    app.native_media_capabilities(&host, &none).unwrap();
    assert_eq!(quality(&mut app), "1080P 高帧率");
    let state = app.native_snapshot(true).unwrap();
    assert_ne!(state["cache_policy"]["enabled"], false);
}

#[test]
fn desktop_player_facts_are_host_owned_transient_and_separate_from_backend_support() {
    let (mut app, host) = setup();
    app.native().desktop = true;
    let report = json!({"hevc_supported":true,"avc_supported":true,"max_avc_quality_index":3});
    assert_eq!(
        app.native_snapshot(true).unwrap()["cache_policy"]["media_capabilities"],
        json!({})
    );
    let response = app.native_media_capabilities(&host, &report).unwrap();
    assert_eq!(response["max_avc_quality"], "480P 清晰");
    let revision = app.native().revision;
    app.native_media_capabilities(&host, &report).unwrap();
    assert_eq!(app.native().revision, revision);
    let before = app.native().player_media.clone();
    assert!(
        app.native_media_capabilities(&host, &json!({"hevc_supported":"yes"}))
            .is_err()
    );
    assert_eq!(app.native().player_media, before);
    app.native_join_remote("", "remote".into()).unwrap();
    let remote = Identity {
        token: "remote".into(),
        loopback: false,
        client: "phone".into(),
    };
    assert_eq!(
        app.native_media_capabilities(&remote, &report)
            .unwrap_err()
            .status,
        403
    );
    let (_, claim) = ready(&mut app);
    app.native_claim(&host, &claim, false).unwrap();
    let other = Identity {
        client: "new-webview".into(),
        ..host.clone()
    };
    assert_eq!(
        app.native_media_capabilities(&other, &report)
            .unwrap_err()
            .code,
        "player_not_owner"
    );
    app.native_claim(&host, &claim, true).unwrap();
    app.native_claim(&other, &claim, false).unwrap();
    assert_eq!(
        app.native_snapshot(true).unwrap()["cache_policy"]["media_capabilities"],
        json!({})
    );
    app.native_media_capabilities(
        &other,
        &json!({"hevc_supported":true,"avc_supported":false}),
    )
    .unwrap();
    let state = app.native_snapshot(true).unwrap();
    assert_eq!(state["cache_policy"]["enabled"], false);
    assert_eq!(
        state["cache_policy"]["media_backend"]["hevc_available"],
        false
    );
    assert_eq!(state["bbdown"]["ready"], false);
}

#[test]
fn desktop_next_consumes_reset_preference_without_resetting_global_delay() {
    for reset in [false, true] {
        let (mut app, _) = setup();
        app.native().desktop = true;
        let (snapshot, _) = ready(&mut app);
        let mut second = snapshot.current_item.unwrap();
        second.id = "second".into();
        clear_committed_artifact(&mut second, true);
        second.cache_status = "pending".into();
        second.cache_progress = 0.0;
        app.native_execute(AppStateRequest::AddItem {
            requester_user_id: None,

            schema_version: 1,
            item: second,
            position: "tail".into(),
            requester_name: "Alice".into(),
            reset_av_delay: false,
            allow_repeat: true,
            now: 4.0,
        })
        .unwrap();
        app.native_execute(AppStateRequest::ApplyAvDelay {
            schema_version: 1,
            action: AvDelayCommand::SetPersistent {
                effective_delay_ms: 320,
            },
            now: 5.0,
        })
        .unwrap();
        app.native_execute(AppStateRequest::ApplyAvDelay {
            schema_version: 1,
            action: AvDelayCommand::SetEffective {
                effective_delay_ms: 620,
            },
            now: 6.0,
        })
        .unwrap();
        app.native().cache_policy.reset_offset_on_next = reset;
        let generation = app.native_core_snapshot().unwrap().playback_generation;
        app.native_execute(AppStateRequest::AdvanceToNext {
            expected_queue_version: None,
            schema_version: 1,
            expected_playback_generation: generation,
            reset_av_delay: !reset,
            now: 7.0,
        })
        .unwrap();
        let settings = app.native_core_snapshot().unwrap().player_settings;
        assert_eq!(settings.av_delay.global_delay_ms, 320);
        assert_eq!(
            settings.av_delay.local_delay_ms,
            if reset { 0 } else { 300 }
        );
    }
}

#[test]
fn public_titles_use_legacy_cleanup_without_changing_raw_records() {
    let (mut app, _) = setup();
    ready(&mut app);
    let mut seed: AppStateSeed = serde_json::from_value(
        json!({"session_started_at":1.0,"session_played_file":"titles.json","updated_at":1.0}),
    )
    .unwrap();
    let mut item = app.native_core_snapshot().unwrap().current_item.unwrap();
    item.title = "【ニコカラ】Song [on vocal]".into();
    item.display_title = "【ニコカラ】Song [on vocal] - P1".into();
    seed.current_item = Some(item.clone());
    let mut queued = item.clone();
    queued.id = "queued".into();
    seed.playlist.push(queued);
    let entry: HistoryEntry = serde_json::from_value(json!({"key":"song:1", "title":item.title,
        "display_title":item.display_title,"part_title":"P1", "original_url":item.original_url,
        "resolved_url":item.resolved_url,"requested_at":1.0}))
    .unwrap();
    seed.history.push(entry.clone());
    seed.session_history.push(entry);
    app.execute(AppStateRequest::Initialize {
        schema_version: 1,
        state: Box::new(seed),
    });
    for host in [true, false] {
        let public = app.native_snapshot(host).unwrap();
        assert_eq!(public["current_item"]["display_title"], "Song [on vocal]");
        for key in ["playlist", "history", "session_history"] {
            assert_eq!(public[key][0]["display_title"], "Song [on vocal]", "{key}");
            assert_eq!(public[key][0]["title"], item.title);
        }
    }
    assert_eq!(
        app.native_core_snapshot()
            .unwrap()
            .current_item
            .unwrap()
            .display_title,
        item.display_title
    );
}

fn remote_mode_begin_body(app: &AppState, document: &str) -> Value {
    let snapshot = app.native_core_snapshot().unwrap();
    json!({"action":"begin","document_id":document,"attempt_id":"c".repeat(32),"state_epoch":app.native_session.state_epoch,
        "playback_generation":snapshot.playback_generation,"item_id":snapshot.current_item.map(|item|item.id).unwrap_or_default()})
}

fn remote_mode_paused_fixture() -> (AppState, Identity, Value) {
    let (mut app, host) = setup();
    app.native_session.state_epoch = "remote-test-epoch".into();
    let (snapshot, claim) = ready(&mut app);
    app.native_claim(&host, &claim, false).unwrap();
    let report = json!({"item_id":"first","playback_generation":snapshot.playback_generation,"status_sequence":1,
        "observed_phase":"paused","is_paused":true,"play_intent":false,"current_time":37.25,"duration":120.0});
    app.native_player_status(&host, &report, 4.0).unwrap();
    (app, host, claim)
}

#[test]
fn remote_mode_lease_is_host_only_and_requires_the_actual_paused_owner() {
    let (mut app, host, _) = remote_mode_paused_fixture();
    let body = remote_mode_begin_body(&app, &"a".repeat(32));
    for identity in [
        Identity {
            token: String::new(),
            ..host.clone()
        },
        Identity {
            loopback: false,
            ..host.clone()
        },
        Identity {
            client: "another-host".into(),
            ..host.clone()
        },
    ] {
        assert!(app.native_remote_mode(&identity, &body).is_err());
        assert!(app.native_session.remote_mode.is_none());
    }
    app.native_session.cast.local_play_intent = Some((
        app.native_core_snapshot().unwrap().playback_generation,
        "first".into(),
        true,
    ));
    assert_eq!(
        app.native_remote_mode(&host, &body).unwrap_err().code,
        "remote_mode_not_paused"
    );
    // A transient split-player media pause is not a user-paused intent.
    assert!(app.native_session.remote_mode.is_none());
}

#[test]
fn remote_mode_does_not_drop_or_ack_pending_controls() {
    let (mut app, host, _) = remote_mode_paused_fixture();
    let generation = app.native_core_snapshot().unwrap().playback_generation;
    app.native_control(
        &host,
        &json!({"action":"play","item_id":"first","playback_generation":generation}),
        5.0,
    )
    .unwrap();
    let before = app.player_control_head().unwrap();
    let begin = remote_mode_begin_body(&app, &"a".repeat(32));
    assert_eq!(
        app.native_remote_mode(&host, &begin).unwrap_err().code,
        "remote_mode_busy"
    );
    assert_eq!(app.player_control_head(), Some(before));
}

#[test]
fn remote_mode_rejects_conflicting_commands_without_changing_the_queue_or_claim() {
    let (mut app, host, claim) = remote_mode_paused_fixture();
    let generation = app.native_core_snapshot().unwrap().playback_generation;
    let begin = remote_mode_begin_body(&app, &"a".repeat(32));
    let lease = app.native_remote_mode(&host, &begin).unwrap();
    assert_eq!(
        lease["snapshot"]["remote_mode"]["attempt_id"],
        begin["attempt_id"]
    );
    assert_eq!(lease["checkpoint"]["current_time"], 37.25);
    assert_eq!(lease["checkpoint"]["variant_id"], "p1_p1");
    for action in [
        "play",
        "pause",
        "toggle-play",
        "next-track",
        "seek-absolute",
    ] {
        let request = json!({"action":action,"item_id":"first","playback_generation":generation,"target_seconds":10.0});
        assert_eq!(
            app.native_control(&host, &request, 6.0).unwrap_err().code,
            "host_remote_mode"
        );
        assert!(app.player_control_head().is_none());
    }
    assert_eq!(
        app.native_claim(&host, &claim, false).unwrap_err().code,
        "host_remote_mode"
    );
    assert_eq!(
        app.native_execute(AppStateRequest::RestartPlaybackProgram { schema_version: 1 })
            .unwrap_err()
            .code,
        "host_remote_mode"
    );
    assert_eq!(
        app.native_execute(AppStateRequest::MoveToFront {
            schema_version: 1,
            expected_queue_version: None,
            item_id: "first".into(),
            reset_av_delay: false,
            now: 7.0
        })
        .unwrap_err()
        .code,
        "host_remote_mode"
    );
    assert_eq!(
        app.native_execute(AppStateRequest::AdvanceToNext {
            schema_version: 1,
            expected_queue_version: None,
            expected_playback_generation: generation,
            reset_av_delay: false,
            now: 7.0
        })
        .unwrap_err()
        .code,
        "host_remote_mode"
    );
    assert_eq!(
        app.native_core_snapshot().unwrap().playback_generation,
        generation
    );
    assert_eq!(
        app.native_session.claim.as_ref().unwrap().client,
        host.client
    );
    assert!(
        app.native_snapshot(false)
            .unwrap()
            .get("remote_mode")
            .is_none()
    );
    assert_eq!(
        app.native_snapshot(true).unwrap()["remote_mode"]["lease_id"],
        lease["lease_id"]
    );
}

#[test]
fn remote_mode_return_restores_only_exact_identity_and_retains_pause_until_explicit_play() {
    let (mut app, host, _) = remote_mode_paused_fixture();
    let document = "a".repeat(32);
    let begin = remote_mode_begin_body(&app, &document);
    let lease = app.native_remote_mode(&host, &begin).unwrap();
    let result = app
        .native_remote_mode(
            &host,
            &json!({"action":"end","document_id":document,"lease_id":lease["lease_id"]}),
        )
        .unwrap();
    assert_eq!(result["restored"], true);
    assert_eq!(result["checkpoint"]["current_time"], 37.25);
    assert_eq!(result["snapshot"]["remote_mode"]["active"], false);
    assert_eq!(
        result["snapshot"]["remote_mode"]["return_hold"]["item_id"],
        "first"
    );
    assert!(app.player_control_head().is_none());
    let generation = app.native_core_snapshot().unwrap().playback_generation;
    assert!(
        app.native_control(
            &host,
            &json!({"action":"play","item_id":"wrong","playback_generation":generation}),
            7.0
        )
        .is_err()
    );
    assert!(app.native_session.remote_mode_return.is_some());
    app.native_control(
        &host,
        &json!({"action":"play","item_id":"first","playback_generation":generation}),
        8.0,
    )
    .unwrap();
    assert!(app.native_session.remote_mode_return.is_none());
}

#[test]
fn remote_mode_late_callback_cannot_release_a_new_lease_and_new_document_can_recover() {
    let (mut app, host, _) = remote_mode_paused_fixture();
    let old_doc = "a".repeat(32);
    let begin = remote_mode_begin_body(&app, &old_doc);
    let old = app.native_remote_mode(&host, &begin).unwrap();
    let new_host = Identity {
        client: "reloaded-host".into(),
        ..host.clone()
    };
    let new_doc = "b".repeat(32);
    let old_end = json!({"action":"end","document_id":old_doc,"lease_id":old["lease_id"]});
    assert!(app.native_remote_mode(&new_host, &old_end).is_err());
    let recovered = app
        .native_remote_mode(
            &new_host,
            &json!({"action":"recover","document_id":new_doc,"lease_id":old["lease_id"]}),
        )
        .unwrap();
    assert_eq!(
        recovered["snapshot"]["remote_mode"]["return_hold"]["item_id"],
        "first"
    );
    let next = app.native_remote_mode(&host, &begin).unwrap();
    assert_ne!(next["lease_id"], old["lease_id"]);
    assert_eq!(
        app.native_remote_mode(&host, &old_end).unwrap_err().code,
        "remote_mode_stale"
    );
    assert_eq!(
        app.native_snapshot(true).unwrap()["remote_mode"]["lease_id"],
        next["lease_id"]
    );
}

#[test]
fn remote_mode_changed_generation_incarnation_or_track_discards_saved_position() {
    for change in ["generation", "incarnation", "track", "epoch"] {
        let (mut app, host, _) = remote_mode_paused_fixture();
        let doc = "a".repeat(32);
        let begin = remote_mode_begin_body(&app, &doc);
        let lease = app.native_remote_mode(&host, &begin).unwrap();
        // An old receipt must not bind to a still-valid snapshot merely
        // because its stable queue item id remains unchanged.
        let checkpoint = &mut app.native_session.remote_mode.as_mut().unwrap().checkpoint;
        match change {
            "generation" => {
                checkpoint["playback_generation"] =
                    json!(checkpoint["playback_generation"].as_u64().unwrap() + 1)
            }
            "incarnation" => checkpoint["item_incarnation_id"] = json!("old-incarnation"),
            "track" => checkpoint["variant_id"] = json!("old-track"),
            _ => checkpoint["state_epoch"] = json!("old-epoch"),
        }
        let result = app
            .native_remote_mode(
                &host,
                &json!({"action":"end","document_id":doc,"lease_id":lease["lease_id"]}),
            )
            .unwrap();
        assert_eq!(result["restored"], false, "{change}");
        assert!(result["checkpoint"].is_null(), "{change}");
        assert_eq!(
            result["snapshot"]["remote_mode"]["return_hold"]["item_id"],
            "first"
        );
    }
}

#[test]
fn remote_mode_empty_host_and_duplicate_begin_are_bounded() {
    let (mut app, host) = setup();
    let doc = "a".repeat(32);
    let begin = remote_mode_begin_body(&app, &doc);
    for attempt in [
        Value::Null,
        json!(""),
        json!("z".repeat(32)),
        json!("a".repeat(33)),
    ] {
        let mut bad = begin.clone();
        bad["attempt_id"] = attempt;
        assert!(app.native_remote_mode(&host, &bad).is_err());
        assert!(app.native_session.remote_mode.is_none());
    }
    let lease = app.native_remote_mode(&host, &begin).unwrap();
    assert_eq!(
        app.native_remote_mode(&host, &begin).unwrap_err().code,
        "host_remote_mode"
    );
    let result = app
        .native_remote_mode(
            &host,
            &json!({"action":"end","document_id":doc,"lease_id":lease["lease_id"]}),
        )
        .unwrap();
    assert_eq!(result["restored"], false);
    assert!(result["snapshot"]["remote_mode"]["return_hold"].is_null());
}

#[test]
fn remote_mode_lost_return_reply_is_idempotent_and_never_rewinds_explicit_play() {
    let (mut app, host, _) = remote_mode_paused_fixture();
    let doc = "a".repeat(32);
    let begin = remote_mode_begin_body(&app, &doc);
    let lease = app.native_remote_mode(&host, &begin).unwrap();
    let end = json!({"action":"end","document_id":doc,"lease_id":lease["lease_id"]});
    app.native_remote_mode(&host, &end).unwrap();
    let retried = app.native_remote_mode(&host, &end).unwrap();
    assert_eq!(retried["restored"], true);
    assert_eq!(retried["checkpoint"]["current_time"], 37.25);
    let generation = app.native_core_snapshot().unwrap().playback_generation;
    app.native_control(
        &host,
        &json!({"action":"play","item_id":"first","playback_generation":generation}),
        8.0,
    )
    .unwrap();
    let pending = app.player_control_head();
    let repeated = app.native_remote_mode(&host, &end).unwrap();
    assert_eq!(repeated["restored"], false);
    assert!(repeated["checkpoint"].is_null());
    assert!(repeated["snapshot"]["remote_mode"]["return_hold"].is_null());
    assert_eq!(app.player_control_head(), pending);
}

#[test]
fn remote_mode_retains_idle_diagnostics_but_rejects_inflight_room_and_output_work() {
    for activity in ["room", "connected", "owns", "pipeline"] {
        let (mut app, host, _) = remote_mode_paused_fixture();
        let body = remote_mode_begin_body(&app, &"a".repeat(32));
        app.native_session.cast.error_code = Some("cast_discovery_failed".into());
        match activity {
            "room" => app.native_session.cast.room_busy = true,
            "connected" => app.native_session.cast.connected = true,
            "owns" => app.native_session.cast.owns_playback = true,
            _ => app.native_session.cast.pipeline_running = true,
        }
        assert_eq!(
            app.native_remote_mode(&host, &body).unwrap_err().code,
            "remote_mode_busy",
            "{activity}"
        );
        app.native_session.cast.room_busy = false;
        app.native_session.cast.connected = false;
        app.native_session.cast.owns_playback = false;
        app.native_session.cast.pipeline_running = false;
        app.native_remote_mode(&host, &body).unwrap();
        assert_eq!(
            app.native_session.cast.error_code.as_deref(),
            Some("cast_discovery_failed")
        );
    }
}

#[test]
fn the_song_waits_when_the_last_singer_leaves_also_on_a_receiver() {
    use crate::native_host::cast_session::{Control, Phase};
    let (mut app, host) = setup();
    let (snapshot, _) = ready(&mut app);
    let first = snapshot.session_user_entries[0].id.clone();
    app.native_execute(
        serde_json::from_value(
            json!({"schema_version":1,"command":"add_session_user","name":"Bob","now":3.0}),
        )
        .unwrap(),
    )
    .unwrap();
    let users = app.native_core_snapshot().unwrap().session_user_entries;
    let leave = |app: &mut AppState, user: &str| {
        let version = app.native_core_snapshot().unwrap().session_users_version;
        let request = json!({"schema_version":1,"command":"edit_session_users","expected_version":version,
            "edit":{"action":"set_away","user_id":user,"away":true},"now":5.0});
        app.native_execute(serde_json::from_value(request).unwrap())
            .unwrap();
    };
    // Somebody is still there.
    for user in &users {
        app.native_pause_for_last(&host, &user.id, 4.0).unwrap();
    }
    assert!(app.player_control_head().is_none());
    for user in users.iter().filter(|user| user.id != first) {
        leave(&mut app, &user.id);
    }

    let cast = &mut app.native().cast;
    (cast.owns_playback, cast.phase, cast.paused) = (true, Phase::Active, false);
    cast.control_busy = true;
    // A press that cannot pause now is refused and can be repeated.
    let busy = app.native_pause_for_last(&host, &first, 4.0).unwrap_err();
    assert_eq!(busy.code, "cast_busy");
    app.native().cast.control_busy = false;
    app.native_pause_for_last(&host, &first, 4.0).unwrap();
    assert!(matches!(
        app.native().cast.control.take(),
        Some(Control::Pause)
    ));
    // One that stands still already needs nothing.
    let cast = &mut app.native().cast;
    (cast.control_busy, cast.paused) = (false, true);
    app.native_pause_for_last(&host, &first, 4.0).unwrap();
    assert!(app.native().cast.control.is_none());
    assert!(app.player_control_head().is_none());

    app.native().cast.owns_playback = false;
    app.native_pause_for_last(&host, &first, 4.0).unwrap();
    assert_eq!(app.player_control_head().unwrap()["action"], "pause");
}
