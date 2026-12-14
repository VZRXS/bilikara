use super::*;

#[test]
fn only_current_active_room_can_yield_and_held_room_rejects_late_advances() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap();
    let generation = with_app(|app| {
        let generation = app.native_cast_input()?.playback_generation;
        let s = &mut app.native().cast;
        s.connected = true;
        s.owns_playback = true;
        s.output_enabled = true;
        s.operation = 5;
        s.connection_id = Some("fixture".to_owned());
        s.phase = Phase::Active;
        s.playback_generation = generation;
        Ok(generation)
    })
    .unwrap();
    let before = host.snapshot();
    let binding = before["cast"]["handoff_binding"].clone();
    assert!(binding.is_object());
    for field in [
        "connection_id",
        "operation_id",
        "room_generation",
        "playback_generation",
        "output_generation",
        "revision",
    ] {
        let mut old = binding.clone();
        old[field] = Value::Null;
        assert_eq!(
            host.post("/api/cast/yield", old).unwrap_err().code,
            "cast_handoff_stale"
        );
    }
    for phase in [Phase::Recovering, Phase::Connecting, Phase::WaitingNetwork] {
        with_app(|app| {
            app.native().cast.phase = phase;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            host.post("/api/cast/yield", binding.clone())
                .unwrap_err()
                .code,
            "cast_handoff_busy"
        );
    }
    with_app(|app| {
        app.native().cast.phase = Phase::Active;
        Ok(())
    })
    .unwrap();
    host.post("/api/cast/yield", binding).unwrap();
    assert!(!worker::finish_song(5, generation).unwrap());
    assert_eq!(
        worker::advance(5, generation).unwrap_err().code,
        "cast_yielded"
    );
    assert_eq!(host.snapshot()["playback_generation"], generation);
    assert_eq!(host.snapshot()["queue_version"], before["queue_version"]);
}

fn assert_held_settings(foreign: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let remote = with_app(|app| {
        let remote = Identity {
            token: app.native_join_remote("", "remote".into())?,
            loopback: false,
            client: "remote".into(),
        };
        let generation = app.native_cast_input()?.playback_generation;
        let s = &mut app.native().cast;
        s.connected = true;
        s.owns_playback = true;
        s.output_enabled = true;
        s.l1 = true;
        s.phase = Phase::Active;
        s.playback_generation = generation;
        s.begin_hold(foreign);
        s.parked();
        Ok(remote)
    })
    .unwrap();
    let original = host.snapshot()["player_settings"].clone();
    assert!(original.is_object());
    let mut outcomes = Vec::new();
    for (path, body) in [
        ("/api/player/key-shift", json!({"key_shift":2})),
        (
            "/api/player/av-delay-action",
            json!({"type":"adjust","delta_ms":20}),
        ),
    ] {
        let result = api::dispatch(&host.context, &remote, false, &Method::POST, path, "", body);
        outcomes.push(result.err().map(|e| (e.status, e.code)));
    }
    assert_eq!(outcomes, vec![Some((409, "cast_yielded".to_owned())); 2]);
    assert_eq!(host.snapshot()["player_settings"], original);
}

#[test]
fn remote_cannot_edit_pitch_and_delay_when_yielded() {
    assert_held_settings(false)
}

#[test]
fn remote_cannot_edit_pitch_and_delay_with_foreign_track() {
    assert_held_settings(true)
}

fn connect(host: &Host, receiver: &Receiver, show: bool) -> Value {
    host.use_long_media();
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    let ready = |s: &Value| {
        let receiver = receiver.state.lock().unwrap();
        s["cast"]["receiver_state"] == "playing"
            && s["cast"]["phase"] == "active"
            && s["media_output"]["room_handoff"]["can_yield"] == true
            && receiver
                .actions
                .iter()
                .rev()
                .take_while(|a| *a != "Play")
                .any(|a| a == "GetPositionInfo")
    };
    let playing = host.wait(ready);
    if !show {
        return playing;
    }
    host.post("/api/cast/command",json!({"command":"cast.set_device_picture","device_key":playing["cast"]["selected"],"revision":playing["revision"],"picture":"composited"})).unwrap();
    host.wait(|s| {
        s["media_output"]["pipeline_level"] == "L2"
            && ready(s)
            && !s["cast"]["busy"].as_bool().unwrap()
    })
}

fn writes(receiver: &Receiver) -> Vec<String> {
    receiver
        .state
        .lock()
        .unwrap()
        .actions
        .iter()
        .filter(|a| !a.starts_with("Get"))
        .cloned()
        .collect()
}

fn disconnect(host: &Host) {
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
}

fn foreign(show: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::with_duration(30);
    let first = connect(&host, &receiver, show);
    // A single stale read followed by our published URI discards that poll,
    // without requiring a manual takeover. Missing URI is covered at startup.
    let (position_reads, first_uri) = {
        let mut state = receiver.state.lock().unwrap();
        state.stale_once = true;
        state.track_uri = state.uri.clone();
        (
            state
                .actions
                .iter()
                .filter(|a| *a == "GetPositionInfo")
                .count(),
            state.uri.clone(),
        )
    };
    let before = host.wait(|s| {
        let state = receiver.state.lock().unwrap();
        state
            .actions
            .iter()
            .filter(|a| *a == "GetPositionInfo")
            .count()
            >= position_reads + 2
            && s["media_output"]["room_handoff"]["state"] == "active"
    });
    assert_eq!(first_uri, receiver.state.lock().unwrap().uri);
    assert_eq!(first["playback_generation"], before["playback_generation"]);
    let commands = writes(&receiver);
    let stats = with_app(|app| Ok(app.stats_events().len())).unwrap();
    {
        let mut r = receiver.state.lock().unwrap();
        r.track_uri = Some("http://outside.invalid/other-song".into());
        r.duration = 30;
        r.position = 30;
        r.state = "STOPPED";
    }
    thread::sleep(Duration::from_secs(8));
    let after = host.snapshot();
    assert_eq!(after["playback_generation"], before["playback_generation"]);
    assert_eq!(after["session_history"], before["session_history"]);
    assert_eq!(writes(&receiver), commands);
    assert_eq!(with_app(|app| Ok(app.stats_events().len())).unwrap(), stats);
    assert_eq!(after["media_output"]["room_handoff"]["state"], "foreign");
    let diagnostic = api::dispatch(
        &host.context,
        &host.identity,
        true,
        &Method::GET,
        "/api/cast/report",
        "",
        json!({}),
    )
    .unwrap();
    let proof = &diagnostic["diagnostics"]["cast"]["session_evidence"]["handoff"];
    assert_eq!(proof["uri_relation"], "different");
    assert_eq!(proof["yield_reason"], "foreign_track");
    assert_eq!(proof["stop_suppressed"], true);
    assert!(!diagnostic.to_string().contains("outside.invalid"));
    assert_eq!(after["cast"]["phase"], "active");
    assert_eq!(after["media_output"]["room_handoff"]["can_yield"], true);
    if show {
        host.post("/api/cast/yield", after["cast"]["handoff_binding"].clone())
            .unwrap();
        let held = host.snapshot();
        assert_eq!(held["media_output"]["room_handoff"]["state"], "yielded");
        assert_eq!(held["cast"]["phase"], "yielded");
        assert_eq!(writes(&receiver), commands);
    }
    disconnect(&host);
    let after = writes(&receiver);
    assert_eq!(&after[commands.len()..], ["SetDeviceAuthorization"]);
    assert_eq!(receiver.state.lock().unwrap().releases, 1);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn foreign_tail_does_not_advance() {
    foreign(false)
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn foreign_show_does_not_restart() {
    foreign(true)
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn yield_resume_and_delete() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for show in [false, true] {
        let receiver = Receiver::new();
        let host = Host::with_duration(30);
        let active = connect(&host, &receiver, show);
        let binding = &active["cast"]["handoff_binding"];
        let remote = Identity {
            token: with_app(|app| app.native_join_remote("", "remote".into())).unwrap(),
            loopback: false,
            client: "remote".into(),
        };
        for path in ["/api/cast/yield", "/api/cast/resume"] {
            assert_eq!(
                api::dispatch(
                    &host.context,
                    &remote,
                    false,
                    &Method::POST,
                    path,
                    "",
                    binding.clone()
                )
                .unwrap_err()
                .code,
                "forbidden"
            );
        }
        let remote_view = with_app(|app| app.native_snapshot(false)).unwrap();
        assert_eq!(
            remote_view["media_output"]["room_handoff"]["can_yield"],
            false
        );
        assert!(remote_view["cast"]["handoff_binding"].is_null());
        let before = writes(&receiver);
        host.post("/api/cast/yield", binding.clone()).unwrap();
        let held = host.wait(|s| s["media_output"]["room_handoff"]["state"] == "yielded");
        assert_eq!(held["cast"]["is_paused"], true);
        let remote_held = with_app(|app| app.native_snapshot(false)).unwrap();
        assert_eq!(
            remote_held["media_output"]["room_handoff"]["state"],
            "yielded"
        );
        assert_eq!(
            remote_held["media_output"]["room_handoff"]["can_resume"],
            false
        );
        for (path, body) in [
            (
                "/api/player/control",
                json!({"action":"play","item_id":held["current_item"]["id"],"playback_generation":held["playback_generation"]}),
            ),
            (
                "/api/player/next",
                json!({"playback_generation":held["playback_generation"]}),
            ),
        ] {
            let denied =
                api::dispatch(&host.context, &remote, false, &Method::POST, path, "", body)
                    .unwrap_err();
            assert_eq!((denied.status, denied.code.as_str()), (409, "cast_yielded"));
        }
        let parked_actions = receiver.state.lock().unwrap().actions.clone();
        thread::sleep(Duration::from_millis(2300));
        assert_eq!(receiver.state.lock().unwrap().actions, parked_actions);
        assert_eq!(
            host.snapshot()["playback_generation"],
            held["playback_generation"]
        );
        assert_eq!(host.snapshot()["session_history"], held["session_history"]);
        assert_eq!(
            host.post("/api/cast/resume", binding.clone())
                .unwrap_err()
                .code,
            "cast_handoff_stale"
        );
        assert_eq!(
            host.post(
                "/api/cast/command",
                json!({"action":"next","playback_generation":held["playback_generation"]})
            )
            .unwrap_err()
            .code,
            "cast_yielded"
        );
        host.post("/api/playlist/remove",json!({"item_id":held["current_item"]["id"],"expected_queue_version":held["queue_version"]})).unwrap();
        let next = host.wait(|s| s["current_item"]["id"] == "song-two");
        assert_eq!(
            host.post("/api/cast/resume", held["cast"]["handoff_binding"].clone())
                .unwrap_err()
                .code,
            "cast_handoff_stale"
        );
        assert_eq!(writes(&receiver), before);
        host.post("/api/cast/resume", next["cast"]["handoff_binding"].clone())
            .unwrap();
        let resumed = host.wait(|s| {
            s["media_output"]["room_handoff"]["state"] == "active"
                && s["media_output"]["room_handoff"]["can_yield"] == true
                && s["cast"]["receiver_state"] == "playing"
        });
        assert_eq!(resumed["current_item"]["id"], "song-two");
        let returned = writes(&receiver);
        assert!(
            returned[before.len()..]
                .windows(3)
                .any(|w| w == ["Stop", "SetAVTransportURI", "Play"]),
            "{returned:?}"
        );
        assert_eq!(
            writes(&receiver)
                .iter()
                .filter(|a| *a == "SetDeviceAuthorization")
                .count(),
            1
        );
        host.post(
            "/api/cast/yield",
            resumed["cast"]["handoff_binding"].clone(),
        )
        .unwrap();
        host.wait(|s| s["media_output"]["room_handoff"]["state"] == "yielded");
        let before = writes(&receiver);
        receiver.state.lock().unwrap().gated = true;
        host.post(
            "/api/cast/resume",
            host.snapshot()["cast"]["handoff_binding"].clone(),
        )
        .unwrap();
        let rejected =
            host.wait(|s| s["media_output"]["room_handoff"]["error_code"] == "purek_authorization");
        assert_eq!(rejected["cast"]["is_paused"], true);
        assert_eq!(writes(&receiver), before);
        if !show {
            disconnect(&host);
            assert_eq!(receiver.state.lock().unwrap().releases, 1);
            receiver.state.lock().unwrap().gated = false;
            host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
                .unwrap();
            host.wait(|s| s["cast"]["phase"] == "active");
            assert_eq!(
                writes(&receiver)
                    .iter()
                    .filter(|a| *a == "SetDeviceAuthorization")
                    .count(),
                3
            );
            disconnect(&host);
            continue;
        }
        drop(host);
        let after = writes(&receiver);
        assert_eq!(&after[before.len()..], ["SetDeviceAuthorization"]);
        assert_eq!(receiver.state.lock().unwrap().releases, 1);
    }
}
