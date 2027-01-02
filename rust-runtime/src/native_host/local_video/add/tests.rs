// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::{
    app_state::native_session::RecordScope,
    native_host::local_video::{self, Library},
};
use serde_json::json;
use std::{fs, path::PathBuf};

struct Fixture {
    app: AppState,
    host: Identity,
    remote: Identity,
    id: String,
    root: PathBuf,
    source: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.app
            .execute(AppStateRequest::Shutdown { schema_version: 1 });
        fs::remove_dir_all(&self.root).unwrap();
    }
}

impl Fixture {
    fn new() -> Self {
        Self::source(false)
    }

    fn source(folder: bool) -> Self {
        let root = std::env::temp_dir().join(format!("local-add-{}", local_video::id().unwrap()));
        let data = root.join("data");
        let folder_path = root.join("folder");
        fs::create_dir_all(&folder_path).unwrap();
        let source = folder_path.join("PRIVATE_FILE.mp4");
        fs::create_dir_all(&data).unwrap();
        fs::write(&source, b"synthetic").unwrap();
        let mut app = AppState::default();
        let seed = serde_json::from_value(json!({
            "session_started_at": 10, "updated_at": 10, "session_played_file":"test.json",
            "session_users":["Alice","Bob"]
        }))
        .unwrap();
        assert!(app.initialize_native_startup(&data, seed).error().is_none());
        assert!(app.commit_native_startup().error().is_none());
        local_video::register_sources(&data, &[if folder { &folder_path } else { &source }]);
        let library = Library::load(&data).unwrap();
        let id = library
            .sources()
            .next()
            .unwrap()
            .1
            .values()
            .next()
            .unwrap()
            .file_id
            .clone();
        app.local_video = Some(library);
        app.native().desktop = true;
        app.native().local_split_ready = true;
        app.native().host_token = "fixture".into();
        let host = Identity {
            token: "fixture".into(),
            loopback: true,
            client: "host".into(),
        };
        let remote = Identity {
            token: app.native_join_remote("", "remote".into()).unwrap(),
            loopback: false,
            client: "remote".into(),
        };
        Self {
            app,
            host,
            remote,
            id,
            root,
            source,
        }
    }

    fn version(&self) -> u64 {
        let bytes = fs::read(self.root.join("data/host-state.json")).unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["schema_version"]
            .as_u64()
            .unwrap()
    }

    fn request(&self) -> Value {
        json!({"local_video":{"device_id":"host","file_id":self.id},
            "position":"tail","allow_repeat":false})
    }

    fn add(&mut self, request: Value) -> Result<Value, ApiError> {
        playlist_add(&mut self.app, &self.host, request)
    }

    fn remote_add(&mut self, request: Value) -> Result<Value, ApiError> {
        playlist_add(&mut self.app, &self.remote, request)
    }

    fn current(&self) -> Option<crate::PlaylistItem> {
        self.app.native_core_snapshot().unwrap().current_item
    }
}

#[test]
fn old_checkpoint_is_enabled_before_add_and_a_duplicate_is_refused() {
    let mut f = Fixture::new();
    let before = f.version();
    assert!(matches!(before, 3..=5));
    f.add(f.request()).unwrap();
    assert_eq!(f.version(), before + 3);
    let current = f.current().unwrap();
    assert_eq!(current.requester_name, "Alice");
    assert_eq!(current.cache_status, "pending");
    let error = f.add(f.request()).unwrap_err();
    assert_eq!(
        (error.status, error.code.as_str()),
        (409, "duplicate_session_request")
    );
    assert_eq!(error.message, error.code);
    let mut last = f.request();
    last["allow_repeat"] = json!(true);
    let mut next = last.clone();
    last["requester_name"] = json!("Bob");
    next["position"] = json!("next");
    f.add(last).unwrap();
    f.add(next).unwrap();
    let view = f.app.native_core_snapshot().unwrap();
    assert_eq!(view.current_item.unwrap().id, current.id);
    let names: Vec<_> = view.playlist.iter().map(|i| &i.requester_name).collect();
    assert_eq!(names, ["Alice", "Bob"]);
}

#[test]
fn retryable_enable_failure_preserves_the_old_format_and_the_private_grant() {
    let mut f = Fixture::new();
    let before = f.version();
    let journal = f.root.join("data/host-state.upgrade");
    fs::write(&journal, b"existing journal").unwrap();
    let problem = f.add(f.request()).unwrap_err();
    assert_eq!(problem.code, "backend_failure");
    assert_eq!(problem.message, problem.code);
    assert_eq!(fs::read(&journal).unwrap(), b"existing journal");
    assert_eq!(f.version(), before);
    assert!(f.app.native_core_snapshot().unwrap().current_item.is_none());
    fs::rename(journal, f.root.join("saved-journal")).unwrap();
    f.add(f.request()).unwrap();
    assert_eq!(f.version(), before + 3);
    assert!(f.current().is_some());
    assert_eq!(fs::read(&f.source).unwrap(), b"synthetic");
}

#[test]
fn blocked_writer_preserves_corruption_and_never_queues_into_an_old_checkpoint() {
    let mut f = Fixture::new();
    let checkpoint = f.root.join("data/host-state.json");
    fs::write(&checkpoint, b"damaged manifest").unwrap();
    for _ in 0..2 {
        let failure = f.add(f.request()).unwrap_err();
        assert_eq!(failure.code, "storage_restart_required");
        assert_eq!(failure.message, failure.code);
        assert_eq!(fs::read(&checkpoint).unwrap(), b"damaged manifest");
        let view = f.app.native_core_snapshot().unwrap();
        assert!(view.current_item.is_none() && view.playlist.is_empty());
    }
    assert_eq!(fs::read(&f.source).unwrap(), b"synthetic");
}

#[test]
fn lan_requests_go_to_the_singer_registered_now_while_sharing_is_on() {
    let mut f = Fixture::new();
    let code = |f: &mut Fixture, r: Value| f.remote_add(r).unwrap_err().code;
    let r = f.request();
    // Without a singer, and without sharing, the page learns nothing of a file.
    assert_eq!(code(&mut f, r.clone()), "not_found");
    let claim = |f: &mut Fixture, name: &str, now| {
        f.app
            .native_register(&f.remote, &json!({"name":name,"claim":true}), false, now)
            .unwrap()
    };
    claim(&mut f, "Alice", 11.);
    let sharing = |f: &mut Fixture, on| {
        let dir = f.root.join("data");
        let library = f.app.local_library().unwrap();
        library.set_allow_lan(&dir, on).unwrap();
    };
    sharing(&mut f, false);
    assert_eq!(code(&mut f, r.clone()), "not_found");
    assert!(f.current().is_none());
    sharing(&mut f, true);
    let bob = claim(&mut f, "Bob", 12.);
    let mut forged = r;
    forged["requester_name"] = json!("Alice");
    f.remote_add(forged).unwrap();
    let item = f.current().unwrap();
    assert_eq!(item.requester_name, "Bob");
    assert_eq!(
        bob["user_id"].as_str().unwrap(),
        item.requester_user_id.unwrap()
    );
}

#[test]
fn capability_depends_on_host_library_component_and_audience() {
    // Other tests stand for a phone with a source of its own meanwhile.
    let _phones = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut f = Fixture::new();
    let cap = |app: &AppState, scope| {
        app.native_snapshot_for(scope).unwrap()["capabilities"]["local_videos"].clone()
    };
    let sources = |app: &AppState, scope| {
        app.native_snapshot_for(scope).unwrap()["capabilities"]["local_video_sources"].clone()
    };
    let lan = RecordScope::Lan { allow_local: true };
    assert_eq!(cap(&f.app, RecordScope::Host), 1);
    assert_eq!(sources(&f.app, RecordScope::Host), true);
    assert_eq!(sources(&f.app, lan), Value::Null);
    assert_eq!(sources(&f.app, RecordScope::Public), Value::Null);
    assert_eq!(cap(&f.app, lan), 1);
    assert_eq!(cap(&f.app, RecordScope::Public), Value::Null);
    assert_eq!(
        cap(&f.app, RecordScope::Lan { allow_local: false }),
        Value::Null
    );
    f.app
        .local_library()
        .unwrap()
        .set_allow_lan(&f.root.join("data"), false)
        .unwrap();
    assert_eq!(cap(&f.app, lan), Value::Null);
    assert_eq!(cap(&f.app, RecordScope::Host), 1);
    f.app.native().desktop = false;
    assert_eq!(cap(&f.app, RecordScope::Host), Value::Null);
    f.app.native().desktop = true;
    f.app.native().local_split_ready = false;
    assert_eq!(cap(&f.app, RecordScope::Host), Value::Null);
    f.add(f.request()).unwrap();
    assert_eq!(f.current().unwrap().cache_status, "pending");
    f.app.native().local_split_ready = true;

    let library = f.app.local_library().unwrap();
    let root = library.ids().remove(0);
    library.remove(&f.root.join("data"), &root).unwrap();
    assert_eq!(cap(&f.app, RecordScope::Host), 1);
    assert_eq!(sources(&f.app, RecordScope::Host), Value::Null);

    f.app.local_video = None;
    assert_eq!(cap(&f.app, RecordScope::Host), Value::Null);
}

#[test]
fn a_replaced_original_is_noticed_and_a_removed_folder_cannot_be_requested() {
    let mut f = Fixture::new();
    let version = f.version();
    let input = f.app.local_library().unwrap().input(&f.id).unwrap();
    let handle = input.open().unwrap();
    fs::rename(&f.source, f.root.join("kept.mp4")).unwrap();
    fs::write(&f.source, b"replacement").unwrap();
    assert_eq!(input.recheck(&handle), Err(Reason::SourceChanged));
    let library = f.app.local_library().unwrap();
    library
        .remove(&f.root.join("data"), &library.ids()[0])
        .unwrap();
    assert_eq!(f.add(f.request()).unwrap_err().code, "not_found");
    assert!(f.current().is_none());
    assert_eq!(f.version(), version);
    assert_eq!(fs::read(f.root.join("kept.mp4")).unwrap(), b"synthetic");
    assert_eq!(fs::read(&f.source).unwrap(), b"replacement");
}

#[test]
fn a_public_client_and_a_malformed_request_are_refused() {
    let mut f = Fixture::new();
    for (key, value) in [
        ("position", json!("play")),
        ("allow_repeat", json!(1)),
        ("requester_name", Value::Null),
        ("executor", json!("local_split")),
    ] {
        let mut request = f.request();
        request[key] = value;
        assert_eq!(f.add(request).unwrap_err().code, "invalid_request");
    }
    let mut request = f.request();
    request["local_video"]["file_id"] = json!("../x");
    assert_eq!(f.add(request).unwrap_err().code, "not_found");
    f.host.client = "native-internet:fixture".into();
    assert_eq!(f.add(f.request()).unwrap_err().code, "not_found");
}

fn exact_fields(value: &Value, fields: &str) {
    use std::collections::BTreeSet;
    assert_eq!(
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        fields.split_whitespace().collect::<BTreeSet<_>>()
    );
}

#[test]
fn search_and_admission_agree_for_every_probe_on_host_and_lan() {
    use Reason::*;
    use local_video::probe::ProbeResult::*;
    use query::Audience::{Host, Lan};

    // Probe, supported, visible on LAN. A previously shared ID may still
    // be requested during a temporary failure even when absent from search.
    let cases = [
        (Checking, None, true),
        (
            Available {
                audio_tracks: Some(2),
                duration_ms: Some(2000),
                video: None,
                picture: None,
            },
            Some(true),
            true,
        ),
        (
            Unsupported {
                reason: UnsupportedCodec,
                duration_ms: Some(2000),
                video: None,
            },
            Some(false),
            true,
        ),
        (Unavailable(UnsupportedFormat), Some(false), true),
        (Unavailable(UnsupportedCodec), Some(false), true),
        (Unavailable(UnsupportedLayout), Some(false), true),
        (Unavailable(NoAudio), Some(false), true),
        (Unavailable(Unseekable), Some(false), true),
        (Unavailable(Damaged), Some(false), true),
        (Unavailable(Decoder), Some(false), true),
        (Unavailable(InvalidRequest), None, false),
        (Unavailable(Forbidden), None, false),
        (Unavailable(HostOnly), None, false),
        (Unavailable(LanDisabled), None, false),
        (Unavailable(LocalMissing), None, false),
        (Unavailable(SourceChanged), None, false),
        (Unavailable(Writing), None, false),
        (Unavailable(Overlap), None, false),
        (Unavailable(PossibleOriginal), None, false),
        (Unavailable(TooManyFiles), None, false),
        (Unavailable(Offline), None, false),
        (Unavailable(ReadTimeout), None, false),
        (Unavailable(PermissionLost), None, false),
        (Unavailable(NotDownloaded), None, false),
        (Unavailable(MissingComponent), None, false),
        (Unavailable(ReadFailed), None, false),
        (Unavailable(WriteFailed), None, false),
        (Unavailable(SpaceUnknown), None, false),
        (Unavailable(StorageRestartRequired), None, false),
        (Unavailable(BackendFailure), None, false),
        (Unavailable(NoSpace), None, false),
    ];
    for (probe, supported, shared) in cases {
        for audience in [Host, Lan] {
            let mut f = Fixture::new();
            f.app
                .native_register(&f.remote, &json!({"name":"Guest"}), false, 11.)
                .unwrap();
            f.app.native().local_split_ready = probe != Unavailable(MissingComponent);
            let library = f.app.local_library().unwrap();
            library.set_test_probe(probe);
            let page = query::Snapshot::new(library)
                .page(
                    audience,
                    true,
                    &query::Screen::default(),
                    1,
                    Some(query::Page {
                        q: String::new(),
                        offset: 0,
                        limit: 1,
                        scoped: true,
                    }),
                )
                .unwrap();
            let blocked = supported == Some(false);
            assert_eq!(probe.unplayable(), blocked, "{probe:?}");
            if audience == Lan && !shared {
                assert_eq!(page["items"], json!([]), "{probe:?}");
            } else {
                let row = &page["items"][0];
                assert_eq!(row.get("supported"), Some(&json!(supported)), "{probe:?}");
                assert_eq!(
                    row.get("reason").cloned(),
                    blocked.then(|| json!("unsupported"))
                );
                if audience == Lan {
                    exact_fields(
                        row,
                        if blocked {
                            "device file_id title size supported reason"
                        } else {
                            "device file_id title size supported"
                        },
                    );
                }
            }
            if let Unavailable(reason) = probe {
                assert_eq!(library.input(&f.id).err(), Some(reason));
            }
            let request = f.request();
            let result = match audience {
                Host => f.add(request),
                Lan => f.remote_add(request),
            };
            if blocked {
                let error = result.unwrap_err();
                assert_eq!(
                    (error.status, error.code.as_str()),
                    (422, "unsupported"),
                    "{probe:?}"
                );
                assert!(f.current().is_none());
            } else {
                result.unwrap();
                assert_eq!(f.current().unwrap().cache_status, "pending", "{probe:?}");
            }
        }
    }
}

#[test]
fn playlist_local_authority_and_recipient_fields_survive_repeats_and_events() {
    let mut f = Fixture::new();
    f.app
        .native_register(&f.remote, &json!({"name":"Guest"}), false, 11.)
        .unwrap();
    let mut request = json!({"local_video":{"device_id":"host","file_id":f.id},"position":"tail","requester_name":"Alice","allow_repeat":false});
    for key in [
        "url",
        "title",
        "size",
        "path",
        "quality",
        "selected_video_page",
        "selected_audio_pages",
    ] {
        let mut bad = request.clone();
        bad[key] = json!("forged");
        assert_eq!(
            playlist_add(&mut f.app, &f.host, bad).unwrap_err().code,
            "invalid_request"
        );
    }
    for key in ["device_id", "file_id"] {
        let mut bad = request.clone();
        bad["local_video"][key] = json!("unknown");
        assert_eq!(
            playlist_add(&mut f.app, &f.host, bad).unwrap_err().code,
            "not_found"
        );
    }
    // The reference still exists but the volume is no longer readable.
    fs::remove_file(&f.source).unwrap();
    let first = playlist_add(&mut f.app, &f.remote, request.clone()).unwrap();
    assert_eq!(first["history"], json!([]));
    assert_eq!(first["session_history"], json!([]));
    let active = f.app.native_core_snapshot().unwrap();
    f.app
        .native_execute(AppStateRequest::MarkCurrentItemStarted {
            schema_version: 1,
            item_id: active.current_item.unwrap().id,
            now: now(),
        })
        .unwrap();
    f.app
        .native_execute(AppStateRequest::AdvanceToNext {
            schema_version: 1,
            expected_queue_version: None,
            expected_playback_generation: active.playback_generation,
            reset_av_delay: false,
            now: now(),
        })
        .unwrap();
    request["allow_repeat"] = json!(true);
    let state = playlist_add(&mut f.app, &f.remote, request.clone()).unwrap();
    request["allow_repeat"] = json!(false);
    let queue = "id item_incarnation_id display_title requester_name requester_user_id cache_status cache_progress cache_activity_at queue_slot_type cache_message local_video";
    let history = "key display_title request_count requester_name requested_at local_video";
    let check = |state: &Value| {
        let current = &state["current_item"];
        exact_fields(current, queue);
        assert_eq!(current["requester_name"], "Guest");
        assert_eq!(
            current["local_video"],
            json!({"size":9,"transferring":false})
        );
        for key in ["history", "session_history"] {
            let row = &state[key][0];
            exact_fields(row, history);
            assert_eq!(
                row["local_video"],
                json!({"device":{"id":"host","name":"bilikara","kind":"computer","own":false,"host":true},"file_id":f.id,"size":9})
            );
        }
    };
    check(&state);
    let event = f.app.native_sse_frame(false).unwrap().1;
    check(&serde_json::from_str(event.split_once("data: ").unwrap().1).unwrap());
    let public = f.app.native_snapshot_for(RecordScope::Public).unwrap();
    assert_eq!(public["history"], json!([]));
    exact_fields(
        &public["current_item"],
        "id item_incarnation_id bvid page display_title cover_url owner_mid owner_name requester_name requester_user_id cache_status cache_progress cache_activity_at cache_download_current_bytes cache_download_total_bytes cache_download_tracks selected_pages selected_durations selected_parts available_pages available_durations available_parts audio_variants selected_audio_variant_id",
    );
    let item = f.app.native_core_snapshot().unwrap().current_item.unwrap();
    assert_eq!(
        public["current_item"],
        json!(crate::internet_remote::local_controls(&item))
    );
    assert_eq!(item.local_size, Some(9));
    let duplicate = playlist_add(&mut f.app, &f.remote, request.clone()).unwrap_err();
    assert_eq!(duplicate.code, "duplicate_session_request");
    exact_fields(&duplicate.extra, "duplicate_item session_entry active_item");
    for key in ["duplicate_item", "active_item"] {
        exact_fields(&duplicate.extra[key], queue);
    }
    exact_fields(&duplicate.extra["session_entry"], history);
    request["allow_repeat"] = json!(true);
    let repeated = playlist_add(&mut f.app, &f.remote, request.clone()).unwrap();
    exact_fields(&repeated["playlist"][0], queue);
    let cover = local_video::id().unwrap();
    let guest = Identity {
        token: f.app.native_join_remote("", "guest".into()).unwrap(),
        loopback: false,
        client: "guest".into(),
    };
    let before = f.app.native_snapshot(true).unwrap();
    f.app.local_library().unwrap().publish_test_cover(&cover);
    f.app.native().revision += 1;
    let check_cover = |state: &Value, visible: bool, host: bool| {
        assert_eq!(state["playback_generation"], before["playback_generation"]);
        for (row, original, fields) in [
            (&state["current_item"], &before["current_item"], queue),
            (&state["playlist"][0], &before["playlist"][0], queue),
            (&state["history"][0], &before["history"][0], history),
            (
                &state["session_history"][0],
                &before["session_history"][0],
                history,
            ),
        ] {
            if !host {
                exact_fields(row, fields);
            }
            let mut expected = original["local_video"].clone();
            if fields == history && !host {
                expected["device"]["own"] = json!(false);
            }
            if visible {
                expected["cover"] = json!(cover);
            }
            assert_eq!(row["local_video"], expected);
        }
    };
    check_cover(&f.app.native_snapshot(true).unwrap(), true, true);
    let internet = Identity {
        token: f.remote.token.clone(),
        loopback: false,
        client: "native-internet:test".into(),
    };
    for (client, visible) in [
        (&f.remote, true),
        (&guest, false),
        (&internet, false),
        (&f.remote, true),
    ] {
        check_cover(
            &f.app.native_snapshot_for_client(false, client).unwrap(),
            visible,
            false,
        );
        let event = f.app.native_sse_frame_for_client(false, client).unwrap().1;
        check_cover(
            &serde_json::from_str(event.split_once("data: ").unwrap().1).unwrap(),
            visible,
            false,
        );
    }
    let guest_failure = |app: &mut AppState| {
        let error = app
            .native_execute_from(
                AppStateRequest::ResortPlaylistByCycle {
                    schema_version: 1,
                    expected_queue_version: Some("stale".into()),
                    now: now(),
                },
                false,
                &guest,
            )
            .unwrap_err();
        assert_eq!(error.code, "queue_changed");
        assert!(!error.extra.to_string().contains(&cover));
        error.extra["snapshot"].clone()
    };
    let reply = f
        .app
        .native_execute_from(
            AppStateRequest::Snapshot { schema_version: 1 },
            false,
            &guest,
        )
        .unwrap();
    check_cover(&reply["snapshot"], false, false);
    check_cover(&guest_failure(&mut f.app), false, false);
    for audience in [query::Audience::Host, query::Audience::Lan] {
        let view = f.app.local_library().unwrap().snapshot();
        let page = view
            .page(
                audience,
                true,
                &query::Screen::default(),
                1,
                Some(query::Page {
                    q: String::new(),
                    offset: 0,
                    limit: 1,
                    scoped: true,
                }),
            )
            .unwrap();
        assert_eq!(page["items"][0]["cover"], cover);
        assert!(view.cover(&cover, audience).is_some());
    }
    assert!(
        !f.app
            .native_snapshot_for(RecordScope::Public)
            .unwrap()
            .to_string()
            .contains(&cover)
    );
    let duplicate = f.remote_add(f.request()).unwrap_err();
    assert_eq!(duplicate.code, "duplicate_session_request");
    assert!(!duplicate.extra.to_string().contains(&cover));
    assert!(
        !fs::read_to_string(f.root.join("data/host-state.json"))
            .unwrap()
            .contains(&cover)
    );
    f.app
        .local_library()
        .unwrap()
        .set_allow_lan(&f.root.join("data"), false)
        .unwrap();
    assert!(
        !f.app
            .native_snapshot_for_client(false, &f.remote)
            .unwrap()
            .to_string()
            .contains(&cover)
    );
    assert!(
        !f.app
            .native_sse_frame_for_client(false, &f.remote)
            .unwrap()
            .1
            .contains(&cover)
    );
    let hidden = guest_failure(&mut f.app);
    let filtered = f.app.native_snapshot_for_client(false, &guest).unwrap();
    for key in ["current_item", "playlist", "history", "session_history"] {
        assert_eq!(hidden[key], filtered[key], "{key}");
        assert!(!hidden[key].to_string().contains("local_video"));
    }
    assert_eq!(hidden["history"], json!([]));
    assert_eq!(hidden["session_history"], json!([]));
    check_cover(&f.app.native_snapshot(true).unwrap(), true, true);
    assert_eq!(
        playlist_add(&mut f.app, &f.remote, request.clone())
            .unwrap_err()
            .code,
        "not_found"
    );
    let lib = f.app.local_library().unwrap();
    lib.remove(&f.root.join("data"), &lib.ids()[0]).unwrap();
    check_cover(&f.app.native_snapshot(true).unwrap(), false, true);
    assert_eq!(
        playlist_add(&mut f.app, &f.host, request).unwrap_err().code,
        "not_found"
    );
}

#[test]
fn projection_keeps_retryable_failures_distinct_from_unsupported_formats() {
    use crate::app_state::CacheEvent;
    for (detail, reason) in [
        ("damaged", None),
        ("decoder", None),
        ("offline", Some("offline")),
        ("not_downloaded", Some("offline")),
        ("read_timeout", Some("offline")),
        ("permission_lost", Some("file_gone")),
        ("writing", None),
        ("missing_component", None),
        ("unsupported_codec", Some("unsupported")),
        ("no_space", Some("storage")),
        ("local_missing", Some("file_gone")),
    ] {
        let mut f = Fixture::new();
        f.add(f.request()).unwrap();
        let item = f.app.native_core_snapshot().unwrap().current_item.unwrap();
        let attempt = f
            .app
            .reserve_runtime_attempt(&item.id, &item.item_incarnation_id)
            .unwrap();
        for event in [
            CacheEvent::Started {
                message: String::new(),
            },
            CacheEvent::Failed {
                message: detail.into(),
            },
        ] {
            f.app
                .native_execute(AppStateRequest::ApplyCacheEvent {
                    schema_version: 1,
                    item_id: item.id.clone(),
                    cache_attempt_token: attempt.cache_attempt_token,
                    event,
                    now: now(),
                })
                .unwrap();
        }
        assert_eq!(
            f.app
                .native_core_snapshot()
                .unwrap()
                .current_item
                .unwrap()
                .id,
            item.id
        );
        for host in [true, false] {
            let state = f.app.native_snapshot(host).unwrap();
            let row = &state["current_item"];
            assert_eq!(row["cache_message"], "");
            assert_eq!(row["local_video"]["detail"], detail);
            assert_eq!(
                row["local_video"].get("reason"),
                reason.map(|r| json!(r)).as_ref()
            );
        }
    }
}

#[test]
fn private_file_survives_expiry_only_while_waiting_or_current() {
    use local_video::{
        desktop::{Grant, Kind, NativePath, Version},
        library::{Registration, register_file},
        offers,
    };
    let mut f = Fixture::new();
    let dir = f.root.join("data");
    f.add(f.request()).unwrap();
    let path = f.root.join("selected.mp4");
    fs::write(&path, b"another synthetic file").unwrap();
    let (grant, file) = Grant::trial_open(Kind::Files, NativePath(path)).unwrap();
    let mut registration = Registration::checked(vec![grant], &[], &false.into()).unwrap();
    registration.file_version = Some(Version::of(&file).unwrap());
    drop(file);
    let reply = register_file(&mut f.app, &dir, registration).unwrap();
    let id = reply["file_id"].as_str().unwrap();
    let selected = f
        .app
        .local_library()
        .unwrap()
        .input(id)
        .unwrap()
        .item()
        .unwrap();
    f.app
        .native_execute(AppStateRequest::AddItem {
            schema_version: 1,
            item: selected,
            requester_user_id: None,
            requester_name: "Alice".into(),
            position: "tail".into(),
            reset_av_delay: false,
            allow_repeat: false,
            now: now(),
        })
        .unwrap();
    for waiting in [true, false] {
        let state = f.app.native_core_snapshot().unwrap();
        assert_eq!(state.playlist.len(), usize::from(waiting));
        assert!(!offers::sweep(&mut f.app, &dir).unwrap());
        assert!(offers::may_request(&mut f.app, id, true).unwrap());
        assert!(!offers::may_request(&mut f.app, id, false).unwrap());
        assert!(Library::load(&dir).unwrap().input(id).is_ok());
        f.app
            .native_execute(AppStateRequest::RemoveItem {
                schema_version: 1,
                item_id: state.current_item.unwrap().id,
                reset_av_delay: false,
                expected_queue_version: None,
                now: now(),
            })
            .unwrap();
    }
    assert!(offers::sweep(&mut f.app, &dir).unwrap());
    assert!(Library::load(&dir).unwrap().input(id).is_err());
}

#[test]
fn a_revoked_folder_keeps_known_requests_and_reports_the_permission_failure() {
    for lan in [true, false] {
        let mut f = Fixture::source(true);
        f.app
            .native_register(&f.remote, &json!({"name":"Guest"}), false, 11.)
            .unwrap();
        let lib = f.app.local_library().unwrap();
        lib.disable(&lib.ids()[0], Reason::PermissionLost);
        let request = f.request();
        if lan {
            f.remote_add(request)
        } else {
            f.add(request)
        }
        .unwrap();
        let item = f.current().unwrap();
        let failure = f.app.local_library().unwrap().input(&f.id).err().unwrap();
        assert_eq!(failure, Reason::PermissionLost);
        let attempt = f
            .app
            .reserve_runtime_attempt(&item.id, &item.item_incarnation_id)
            .unwrap();
        use crate::app_state::CacheEvent;
        for event in [
            CacheEvent::Started {
                message: String::new(),
            },
            CacheEvent::Failed {
                message: failure.code().into(),
            },
        ] {
            f.app
                .native_execute(AppStateRequest::ApplyCacheEvent {
                    schema_version: 1,
                    item_id: item.id.clone(),
                    cache_attempt_token: attempt.cache_attempt_token,
                    event,
                    now: now(),
                })
                .unwrap();
        }
        for host in [true, false] {
            let state = f.app.native_snapshot(host).unwrap();
            assert_eq!(state["current_item"]["cache_status"], "failed");
            assert_eq!(
                state["current_item"]["local_video"]["detail"],
                "permission_lost"
            );
        }
    }
}

#[test]
fn a_backup_only_private_grant_survives_until_the_queue_decision() {
    use local_video::{
        desktop::{Grant, Kind, NativePath, Version},
        library::{Registration, register_file},
        offers,
    };
    for restore in [false, true] {
        let mut f = Fixture::new();
        let dir = f.root.join("data");
        let path = f.root.join("backup.mp4");
        fs::write(&path, b"previous queue").unwrap();
        let (grant, file) = Grant::trial_open(Kind::Files, NativePath(path)).unwrap();
        let mut selection = Registration::checked(vec![grant], &[], &false.into()).unwrap();
        selection.file_version = Some(Version::of(&file).unwrap());
        drop(file);
        let reply = register_file(&mut f.app, &dir, selection).unwrap();
        let id = reply["file_id"].as_str().unwrap();
        let mut item = f
            .app
            .local_library()
            .unwrap()
            .input(id)
            .unwrap()
            .item()
            .unwrap();
        item.id = "previous".into();
        f.app.seed_local_backup(item);
        f.app
            .execute(AppStateRequest::Shutdown { schema_version: 1 });
        let mut app = AppState::default();
        let seed = serde_json::from_value(
            json!({"session_started_at":1,"updated_at":5,"session_played_file":"now.json"}),
        )
        .unwrap();
        assert!(app.initialize_native_startup(&dir, seed).error().is_none());
        assert!(app.commit_native_startup().error().is_none());
        app.native().host_token = "fixture".into();
        app.local_video = Some(Library::load(&dir).unwrap());
        assert!(!offers::may_request(&mut app, id, true).unwrap());
        assert!(!offers::sweep(&mut app, &dir).unwrap());
        assert!(app.local_library().unwrap().input(id).is_ok());
        if restore {
            app.native_execute(AppStateRequest::RestoreBackup {
                schema_version: 1,
                reset_av_delay: false,
                now: 6.,
            })
            .unwrap();
            assert!(offers::may_request(&mut app, id, true).unwrap());
            assert!(!offers::sweep(&mut app, &dir).unwrap());
            app.native_execute(AppStateRequest::RemoveItem {
                schema_version: 1,
                item_id: "previous".into(),
                expected_queue_version: None,
                reset_av_delay: false,
                now: 7.,
            })
            .unwrap();
        } else {
            app.native_execute(AppStateRequest::DiscardBackup {
                schema_version: 1,
                new_session: serde_json::from_value(
                    json!({"file_name":"new.json","session_started_at":6,"items":[]}),
                )
                .unwrap(),
                now: 6.,
            })
            .unwrap();
        }
        assert!(offers::sweep(&mut app, &dir).unwrap());
        assert!(!Library::load(&dir).unwrap().has_private());
    }
}

#[test]
fn local_songs_wait_like_others_while_their_singer_is_away() {
    let mut f = Fixture::new();
    for name in ["Alice", "Alice", "Bob"] {
        let mut request = f.request();
        request["requester_name"] = json!(name);
        request["allow_repeat"] = json!(true);
        f.add(request).unwrap();
    }
    let order = |f: &Fixture| -> Vec<String> {
        let songs = f.app.native_core_snapshot().unwrap().playlist;
        assert!(songs.iter().all(|item| item.media_source.is_local()));
        songs.into_iter().map(|item| item.requester_name).collect()
    };
    assert_eq!(order(&f), ["Bob", "Alice"]);
    for (away, expected) in [(true, ["Alice", "Bob"]), (false, ["Bob", "Alice"])] {
        let users = f.app.native_core_snapshot().unwrap();
        let bob = users.session_user_entries.iter().find(|u| u.name == "Bob");
        let request = json!({"schema_version":1,"command":"edit_session_users",
            "expected_version":users.session_users_version,
            "edit":{"action":"set_away","user_id":bob.unwrap().id,"away":away},"now":20.0});
        f.app
            .native_execute(serde_json::from_value(request).unwrap())
            .unwrap();
        assert_eq!(order(&f), expected);
    }
}
