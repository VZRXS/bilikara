//! Loss of the Host listener, independently of SOAP and receiver health.
use super::*;
use crate::dlna::cast_http::diagnostic_fixture;

pub(super) fn count(receiver: &Receiver, action: &str) -> usize {
    receiver
        .state
        .lock()
        .unwrap()
        .actions
        .iter()
        .filter(|a| *a == action)
        .count()
}

fn local(host: &Host, paused: bool) {
    round1::start_local_playback(host);
    let s = host.snapshot();
    host.post(
        "/api/player/status",
        json!({
            "playback_generation":s["playback_generation"], "item_id":s["current_item"]["id"],
            "status_sequence":2, "observed_phase":if paused {"paused"} else {"playing"},
            "is_paused":paused, "play_intent":!paused, "current_time":12.0, "duration":120
        }),
    )
    .unwrap();
    assert_eq!(host.snapshot()["player_status"]["is_paused"], paused);
}

fn paused_session(host: &Host, receiver: &Receiver, position: f64) {
    let s = host.wait(|s| s["cast"]["phase"] == "active" && s["cast"]["busy"] == false);
    let cast = &s["cast"];
    assert_eq!(cast["connected"], true);
    assert_eq!(cast["output_enabled"], true);
    assert_eq!(cast["owns_playback"], true);
    assert_eq!(cast["is_paused"], true);
    assert_eq!(cast["position"], position);
    assert_eq!(s["media_output"]["status"], "paused");
    for action in ["Stop", "SetAVTransportURI", "Play", "Pause"] {
        assert_eq!(count(receiver, action), 0, "{action}");
    }
}

fn streaming(host: &Host, receiver: &Receiver, position: f64) -> Value {
    let s = host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    assert_eq!(s["cast"]["output_enabled"], true);
    assert_eq!(s["cast"]["is_paused"], false);
    assert!(
        (s["cast"]["position"].as_f64().unwrap() - position).abs() <= 2.0,
        "{}",
        s["cast"]
    );
    assert_eq!(count(receiver, "SetAVTransportURI"), 1);
    assert_eq!(count(receiver, "Play"), 1);
    assert_eq!(count(receiver, "Pause"), 0);
    s
}

fn offline_route() -> HookGuard {
    worker::TEST_NO_LAN.store(true, Ordering::Release);
    HookGuard(&worker::TEST_NO_LAN)
}

fn lose_wifi(paused: bool) -> (Host, Receiver, Value, HookGuard, Instant) {
    let host = Host::new();
    host.use_long_media();
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(90));
    host.connect(receiver.renderer());
    host.wait(|s| {
        s["media_output"]["status"] == "streaming" && receiver.state.lock().unwrap().bytes > 0
    });
    receiver.state.lock().unwrap().position = 12;
    host.wait(|s| s["cast"]["position"] == 12.0);
    if paused {
        assert_eq!(host.command("pause")["cast"]["is_paused"], true);
        assert!(
            recent_outputs()
                .iter()
                .any(|o| o["live_pause"]["method"] == "in_place")
        );
    }
    let before = host.snapshot();
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    receiver.state.lock().unwrap().actions.clear();
    let offline = offline_route();
    host.context.test_android_network(false);
    let at = Instant::now();
    diagnostic_fixture::fail_accept(&uri);
    if paused {
        thread::sleep(Duration::from_millis(1100));
        let held = host.snapshot();
        assert_eq!(held["cast"]["phase"], "active");
        assert_eq!(held["cast"]["is_paused"], true);
        assert_eq!(held["cast"]["position"], before["cast"]["position"]);
        assert!(held["cast"]["auto_reconnect"].is_null());
        assert_eq!(count(&receiver, "Stop"), 0);
    }
    (host, receiver, before, offline, at)
}

fn verify_wifi_return(host: &Host, receiver: &Receiver, before: &Value, paused: bool) {
    let point = before["cast"]["position"].as_f64().unwrap();
    if paused {
        paused_session(host, receiver, point);
        host.command("play");
    }
    let after = streaming(host, receiver, point);
    assert_eq!(after["playback_generation"], before["playback_generation"]);
    assert_eq!(after["current_item"]["id"], before["current_item"]["id"]);
    assert_ne!(after["cast"]["generation"], before["cast"]["generation"]);
    assert!(after["cast"]["auto_reconnect"].is_null());
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_short_pause_wakes_on_android_return() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, before, offline, at) = lose_wifi(true);
    drop(offline);
    host.context.test_android_network(true);
    let loss = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert!(
        at.elapsed() < Duration::from_secs(6),
        "return must interrupt the 8s grace"
    );
    assert_eq!(loss["cast"]["resume"]["is_paused"], true);
    assert_eq!(loss["player_control_command"]["play_intent"], false);
    verify_wifi_return(&host, &receiver, &before, true);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_lost_paused_retries_route_until_network_returns() {
    recover_after_wifi_loss(true);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_lost_playing_retries_route_until_network_returns() {
    recover_after_wifi_loss(false);
}

fn recover_after_wifi_loss(paused: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, before, offline, at) = lose_wifi(paused);
    let loss = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    if paused {
        assert!(at.elapsed() >= Duration::from_secs(8));
        assert!(recent_outputs().iter().any(|o| {
            let pause = &o["live_pause"];
            pause["duration_ms"].as_u64().is_some_and(|n| n >= 8000)
                && pause["fallback"].is_null()
                && pause["learned"] == "unknown"
        }));
    } else {
        assert!(
            at.elapsed() < Duration::from_secs(6),
            "playing must not wait for pause grace"
        );
    }
    assert_eq!(loss["cast"]["resume"]["is_paused"], paused);
    assert_eq!(loss["player_control_command"]["play_intent"], !paused);
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    // Same routing failure, but a LAN interface may still be present.
    if !paused {
        host.context.test_android_network(true);
    }
    for attempt in [2, 3] {
        host.wait(|s| {
            assert_ne!(
                s["cast"]["phase"], "idle",
                "unexpected terminal error: {}",
                s["cast"]["error_code"]
            );
            s["cast"]["auto_reconnect"]["attempt"] == attempt
        });
    }
    assert_eq!(
        trace.last_end().unwrap().end_mechanism,
        Some("host_endpoint_closed")
    );
    let waiting = host.wait(|s| s["cast"]["phase"] == "waiting_network");
    assert_eq!(waiting["cast"]["waiting_network"]["limit_ms"], 600000);
    let (request, _) =
        crate::native_host::diagnostics::capture(&host.context, &host.identity, &json!({}))
            .unwrap();
    assert_eq!(
        request.runtime_state["cast"]["waiting_network"]["route_status"],
        if paused {
            "no_host_lan"
        } else {
            "no_route_to_receiver"
        }
    );
    assert_eq!(
        waiting["cast"]["resume"]["position"],
        before["cast"]["position"]
    );
    assert_eq!(count(&receiver, "Stop"), 0);
    drop(offline);
    host.context.test_android_network(true);
    verify_wifi_return(&host, &receiver, &before, paused);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_pause_grace_allows_controls_and_disconnect() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for action in ["disconnect", "seek-absolute", "play", "next"] {
        let (host, receiver, before, _offline, at) = lose_wifi(true);
        if action == "disconnect" {
            host.post("/api/cast/disconnect", json!({})).unwrap();
            let idle = host.wait(|s| s["cast"]["phase"] == "idle");
            assert!(idle["cast"]["auto_reconnect"].is_null());
        } else {
            let mut body =
                json!({"action":action, "playback_generation":before["playback_generation"]});
            if action == "seek-absolute" {
                body["target_seconds"] = json!(18);
            }
            host.post("/api/cast/command", body).unwrap();
            let loss = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
            let resume = &loss["cast"]["resume"];
            assert_eq!(resume["is_paused"], action == "seek-absolute");
            assert_eq!(resume["playback_generation"], loss["playback_generation"]);
            match action {
                "next" => {
                    assert_eq!(resume["item_id"], "song-two");
                    assert_eq!(resume["position"], 0.0);
                }
                "play" => assert_eq!(resume["position"], before["cast"]["position"]),
                _ => assert_eq!(resume["position"], 18.0),
            }
        }
        assert!(at.elapsed() < Duration::from_secs(6));
        assert_eq!(count(&receiver, "Stop"), 0);
        assert_eq!(count(&receiver, "Play"), 0);
    }
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_pause_grace_honors_probe_and_delivery_restart() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for probe in [true, false] {
        let (host, receiver, before, offline, at) = lose_wifi(true);
        if probe {
            host.post("/api/cast/probe", json!({})).unwrap();
        } else {
            host.post("/api/cast/command", json!({"command":"cast.set_device_mode",
                "device_key":before["cast"]["selected"],"revision":host.snapshot()["revision"],"mode":"file"})).unwrap();
        }
        let loss = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
        assert!(at.elapsed() < Duration::from_secs(6));
        assert_eq!(loss["cast"]["resume"]["is_paused"], true);
        assert_eq!(count(&receiver, "GetProtocolInfo"), usize::from(probe));
        with_app(|app| {
            let state = &app.native().cast;
            assert!(
                !state.control_busy && state.control.is_none() && !state.capability_probe_running
            );
            Ok(())
        })
        .unwrap();
        drop(offline);
        host.context.test_android_network(true);
        paused_session(
            &host,
            &receiver,
            before["cast"]["position"].as_f64().unwrap(),
        );
        assert_eq!(
            host.snapshot()["cast"]["effective_mode"],
            if probe { "live" } else { "file" }
        );
    }
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_pause_grace_yields_room_immediately() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    host.use_long_media();
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    host.wait(|s| {
        s["media_output"]["room_handoff"]["can_yield"] == true
            && receiver.state.lock().unwrap().bytes > 0
    });
    let paused = host.command("pause");
    assert_eq!(paused["cast"]["is_paused"], true);
    assert!(
        recent_outputs()
            .iter()
            .any(|o| o["live_pause"]["method"] == "in_place")
    );
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    receiver.state.lock().unwrap().actions.clear();
    let at = Instant::now();
    diagnostic_fixture::fail_accept(&uri);
    thread::sleep(Duration::from_millis(1100));
    host.post("/api/cast/yield", paused["cast"]["handoff_binding"].clone())
        .unwrap();
    let held = host.wait(|s| s["cast"]["phase"] == "yielded");
    assert!(
        at.elapsed() < Duration::from_secs(6),
        "yield waited for grace"
    );
    assert_eq!(held["cast"]["busy"], false);
    assert!(held["cast"]["auto_reconnect"].is_null());
    assert_eq!(count(&receiver, "Stop"), 0);
    let report = trace.report();
    assert!(
        report.diagnostics()["cast"]["recent_outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["live_pause"]["duration_ms"]
                .as_u64()
                .is_some_and(|ms| ms >= 1000))
    );
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_no_route_on_manual_connect_does_not_retry() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let _offline = offline_route();
    host.post(
        "/api/purek/prepare",
        json!({"url":receiver.renderer().description.location}),
    )
    .unwrap();
    host.post("/api/cast/connect", json!({})).unwrap();
    let failed = host.wait(|s| !s["cast"]["error_code"].is_null());
    assert_eq!(failed["cast"]["error_code"], "route_not_local");
    assert!(failed["cast"]["auto_reconnect"].is_null());
    assert_eq!(count(&receiver, "Play"), 0);
}

fn queue_network_wait(host: &Host, renderer: Renderer, paused_at: Option<f64>) {
    let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.operation = 1;
        cast.playback_generation = generation;
        cast.owns_playback = true;
        cast.output_enabled = true;
        cast.connected = true;
        if let Some(position) = paused_at {
            cast.paused = true;
            cast.position = position;
        }
        cast.selected = Some(renderer_key(&renderer));
        cast.renderers.push(renderer);
        Ok(())
    })
    .unwrap();
    worker::restore(1, Some("cast_receiver_unreachable".into()));
    assert_eq!(
        host.post("/api/cast/discover", json!({})).unwrap_err().code,
        "cast_busy"
    );
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.pending.take();
        cast.reconnect.as_mut().unwrap().deadline = Instant::now();
        Ok(())
    })
    .unwrap();
    worker::restore(1, Some("timeout".into()));
}

// Drive the real worker into its cancellable wait, skipping only backoff.
fn waiting_host(host: &Host, renderer: Renderer, paused_at: Option<f64>) -> CancellationToken {
    queue_network_wait(host, renderer, paused_at);
    let cancel = with_app(|app| {
        ensure_worker(app, &host.context)?;
        Ok(app.native().cast.cancel.clone())
    })
    .unwrap();
    host.wait(|s| {
        s["cast"]["phase"] == "waiting_network"
            && with_app(|app| Ok(app.native().cast.pending.is_none())).unwrap()
    });
    cancel
}

#[test]
fn lock_screen_supersedes_a_network_wait_search_before_it_connects() {
    use crate::native_host::native_output::controller::{enter_background, leave_background};
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    host.post(
        "/api/purek/prepare",
        json!({"url":receiver.renderer().description.location}),
    )
    .unwrap();
    queue_network_wait(&host, receiver.renderer(), None);
    let (operation, request) = worker_takes_request(true);
    assert!(matches!(request, Some(Request::WaitNetwork)));
    ack_commands(&host);
    local(&host, false);
    // Hold discovery between the wake in wait_network and prepare_reconnect.
    let (retry, cancel) = with_app(|app| {
        let cast = &mut app.native().cast;
        let retry = cast.reconnect.clone().unwrap();
        assert!(retry.wait.is_some());
        assert!(!cast.resume_status_pending);
        cast.phase = Phase::Recovering;
        let cancel = cast.cancel.clone();
        cast.room_busy = true;
        assert!(!enter_background(app));
        assert!(!cancel.is_cancelled());
        app.native().cast.room_busy = false;
        assert!(enter_background(app));
        assert!(cancel.is_cancelled());
        leave_background(app);
        Ok((retry, cancel))
    })
    .unwrap();
    start_native_controller(&host);
    let returned = host.wait(|s| s["media_output"]["target"] == "local");
    let command = &returned["player_control_command"];
    assert_eq!(command["action"], "seek-absolute");
    assert!(command["target_seconds"].as_f64().unwrap() >= 12.0);
    // The page is back, so native ownership alone cannot fence the old result.
    assert!(cancel.is_cancelled());
    assert_eq!(
        worker::prepare_reconnect(operation, &retry, Some(receiver.renderer()))
            .unwrap_err()
            .code,
        "cast_reconnect_superseded"
    );
    worker::restore(operation, Some("cancelled".into()));
    let (disconnect, request) = worker_takes_request(false);
    assert!(matches!(request, Some(Request::Disconnect)));
    worker::restore(disconnect, None);
    with_app(|app| {
        let cast = &app.native().cast;
        assert!(!cast.connected && !cast.room_busy && cast.reconnect.is_none());
        assert!(
            cast.pending.is_none()
                && cast.held_output.is_none()
                && cast.platform_output_id.is_none()
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(&host.snapshot()["player_control_command"], command);
    assert_eq!(count(&receiver, "Play"), 0);
}

#[test]
fn lock_screen_ends_network_wait_only_after_local_playback_is_confirmed() {
    use crate::native_host::native_output::controller::enter_background;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let cancel = waiting_host(&host, receiver.renderer(), None);
    let enter = || with_app(|app| Ok(enter_background(app))).unwrap();
    local(&host, false);
    assert_eq!(host.snapshot()["cast"]["resume_pending"], true);
    assert!(!enter());
    ack_commands(&host);
    assert!(!enter()); // The page has not reported the result of the seek.
    assert!(!cancel.is_cancelled());

    let s = host.snapshot();
    host.post(
        "/api/player/status",
        json!({
            "playback_generation":s["playback_generation"], "item_id":s["current_item"]["id"],
            "status_sequence":3, "observed_phase":"playing", "is_paused":false,
            "play_intent":true, "current_time":16.0, "duration":120
        }),
    )
    .unwrap();
    assert_eq!(host.snapshot()["cast"]["resume_pending"], false);
    with_app(|app| {
        assert!(enter_background(app));
        assert!(cancel.is_cancelled());
        let cast = &app.native().cast;
        assert!(cast.reconnect.is_none());
        assert!(cast.held_output.is_none());
        assert!(matches!(cast.pending, Some(Request::Disconnect)));
        Ok(())
    })
    .unwrap();

    // Wake the old wait while its cancellation and Disconnect drain.
    host.context.test_android_network(true);
    // The cancelled wait can already report idle before Disconnect runs.
    let after = host.wait(|s| {
        s["cast"]["phase"] == "idle"
            && s["cast"]["error_code"].is_null()
            && with_app(|app| Ok(app.native().cast.pending.is_none())).unwrap()
    });
    assert_eq!(after["media_output"]["target"], "native");
    assert!(after["media_output"]["position"].as_f64().unwrap() >= 16.0);
    assert!(after["cast"]["waiting_network"].is_null());
    assert!(after["cast"]["auto_reconnect"].is_null());
    assert_eq!(
        host.post("/api/cast/retry-now", json!({}))
            .unwrap_err()
            .code,
        "cast_not_waiting"
    );
    assert_eq!(count(&receiver, "Play"), 0);
    with_app(|app| {
        assert!(app.native().cast.pending.is_none());
        assert!(app.native().cast.platform_output_id.is_none());
        assert!(app.native_output_control().is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn wifi_wait_only_manual_discovery_replaces_wait_and_releases_lease() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let cancel = waiting_host(&host, receiver.renderer(), None);
    let lease = with_app(|app| {
        let cast = &mut app.native().cast;
        cast.auto_discovery = true;
        Ok(cast.held_output.as_ref().unwrap().id())
    })
    .unwrap();
    auto_discover(&host.context).unwrap();
    assert!(
        host.post(
            "/api/cast/discover",
            json!({"description_url":"https://example.org/"})
        )
        .is_err()
    );
    assert!(!cancel.is_cancelled());
    assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");

    let admitted = host.post("/api/cast/discover", json!({})).unwrap();
    assert!(cancel.is_cancelled());
    let after = host.snapshot();
    assert!(after["cast"]["waiting_network"].is_null());
    assert!(after["cast"]["auto_reconnect"].is_null());
    with_app(|app| {
        let cast = &app.native().cast;
        assert!(cast.held_output.is_none());
        assert!(cast.platform_output_id.is_none());
        Ok(())
    })
    .unwrap();
    platform_stopped(lease, crate::cast_platform::stop_reason::SERVICE_FAILURE);
    assert_eq!(
        host.snapshot()["cast"]["operation_id"],
        admitted["operation_id"]
    );
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_wait_manual_connect_replaces_wait_for_same_other_and_prepared_receiver() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for target in ["same", "other", "prepared"] {
        let host = Host::new();
        host.use_long_media();
        let receiver = Receiver::new();
        let renderer = receiver.renderer();
        let key = renderer_key(&renderer);
        let mut previous = renderer.clone();
        if target == "other" {
            previous.description.id = "uuid:old-room".into();
            assert_ne!(renderer_key(&previous), key);
        }
        if target == "prepared" {
            host.post(
                "/api/purek/prepare",
                json!({"url":renderer.description.location}),
            )
            .unwrap();
        }
        let cancel = waiting_host(&host, previous, None);
        if target == "other" {
            with_app(|app| {
                app.native().cast.renderers.push(renderer);
                Ok(())
            })
            .unwrap();
        }
        let body = if target == "prepared" {
            json!({"address_confirmed":false})
        } else {
            json!({"device_key":key})
        };
        host.post("/api/cast/connect", body).unwrap();
        assert!(cancel.is_cancelled(), "{target}");
        assert!(host.snapshot()["cast"]["waiting_network"].is_null());
        let active = host.wait(|s| s["cast"]["phase"] == "active" && s["cast"]["busy"] == false);
        assert_eq!(active["cast"]["selected"], key);
        assert_eq!(active["cast"]["connected"], true);
        assert!(active["cast"]["auto_reconnect"].is_null());
        assert_eq!(count(&receiver, "Play"), 1);
    }
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn wifi_wait_paused_same_receiver_starts_only_on_play() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    let cancel = waiting_host(&host, renderer, Some(12.0));
    let before = host.snapshot();
    assert_eq!(before["cast"]["resume_pending"], true);
    assert_eq!(before["cast"]["resume"]["is_paused"], true);

    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    assert!(cancel.is_cancelled());
    paused_session(&host, &receiver, 12.0);
    let active = host.snapshot();
    assert_eq!(active["cast"]["selected"], key);
    assert!(active["cast"]["waiting_network"].is_null());
    assert!(active["cast"]["auto_reconnect"].is_null());

    host.command("play");
    let after = streaming(&host, &receiver, 12.0);
    assert_eq!(after["playback_generation"], before["playback_generation"]);
    assert_eq!(after["current_item"]["id"], before["current_item"]["id"]);
}

#[test]
fn wifi_wait_only_valid_room_preparation_cancels_retry() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let wait = waiting_host(&host, receiver.renderer(), None);
    assert!(
        host.post("/api/purek/prepare", json!({"qr_url":"invalid"}))
            .is_err()
    );
    assert!(!wait.is_cancelled());
    host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap();
    assert!(wait.is_cancelled());
    let snap = host.snapshot();
    assert_eq!(snap["cast"]["phase"], "idle");
    assert!(snap["cast"]["waiting_network"].is_null());
    assert!(snap["purek"]["room_name"].is_string());
    assert_eq!(count(&receiver, "Play"), 0);
}

fn l2_session(room: bool, paused: bool) -> (Host, Receiver, String) {
    let host = Host::with_duration(30);
    let (receiver, uri) = start_l2(&host, room, paused);
    (host, receiver, uri)
}

pub(super) fn start_l2(host: &Host, room: bool, paused: bool) -> (Receiver, String) {
    host.use_long_media();
    local(host, false);
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(90));
    let key = if room {
        host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
            .unwrap();
        host.wait(|s| s["cast"]["phase"] == "active" && s["cast"]["busy"] == false)["cast"]["selected"].clone()
    } else {
        let renderer = receiver.renderer();
        let key = renderer_key(&renderer);
        with_app(|app| {
            app.native().cast.renderers.push(renderer);
            Ok(())
        })
        .unwrap();
        json!(key)
    };
    host.post(
        "/api/cast/command",
        json!({"command":"cast.set_device_picture",
        "device_key":key,"revision":host.snapshot()["revision"],"picture":"composited"}),
    )
    .unwrap();
    if !room {
        host.post("/api/cast/connect", json!({"device_key":key}))
            .unwrap();
    }
    host.wait(|s| {
        s["media_output"]["pipeline_level"] == "L2"
            && s["cast"]["receiver_state"] == "playing"
            && s["cast"]["busy"] == false
            && (!room || s["media_output"]["room_handoff"]["can_yield"] == true)
            && receiver.state.lock().unwrap().bytes > 0
    });
    if paused {
        assert_eq!(host.command("pause")["cast"]["is_paused"], true);
        assert_eq!(count(&receiver, "Pause"), 0);
    }
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    receiver.state.lock().unwrap().actions.clear();
    (receiver, uri)
}

pub(super) fn preference(host: &Host, field: &str, value: &str) {
    let snap = host.snapshot();
    host.post(
        "/api/cast/command",
        json!({
            "command":format!("cast.set_device_{field}"),"device_key":snap["cast"]["selected"],
            "revision":snap["revision"],(field):value
        }),
    )
    .unwrap();
}

fn paused_picture_switch(mode: &str) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, _) = l2_session(false, true);
    preference(&host, "mode", mode);
    let before = host.snapshot();
    let point = before["cast"]["position"].as_f64().unwrap();
    assert!(point > 0.0);
    receiver.state.lock().unwrap().play_after_paused_poll = true;
    preference(&host, "picture", "pure");
    host.wait(|s| s["cast"]["busy"] == false && count(&receiver, "Stop") > 0);
    // Three normal transport intervals. In particular, do not briefly start
    // the renderer and rely on a compensating Pause to keep the intent.
    let until = Instant::now() + Duration::from_millis(6300);
    let mut stayed_active = true;
    let mut frozen = true;
    loop {
        let s = host.snapshot();
        assert_eq!(s["media_output"]["desired_playing"], false);
        stayed_active &= s["cast"]["phase"] == "active";
        assert_eq!(s["cast"]["owns_playback"], true);
        assert_eq!(s["cast"]["is_paused"], true);
        assert_eq!(s["playback_generation"], before["playback_generation"]);
        assert_eq!(s["current_item"]["id"], before["current_item"]["id"]);
        frozen &=
            s["cast"]["position"] == point && s["player_status"]["anchor"]["play_intent"] == false;
        if Instant::now() >= until {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(stayed_active && frozen);
    assert_eq!(count(&receiver, "Stop"), 1);
    assert_eq!(count(&receiver, "Pause"), 0);
    let start = if mode == "file" {
        host.post(
            "/api/cast/command",
            json!({"action":"seek-absolute",
            "playback_generation":before["playback_generation"],"target_seconds":7}),
        )
        .unwrap();
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["position"] == 7.0);
        assert_eq!(count(&receiver, "Seek"), 0);
        7.0
    } else {
        point
    };
    for action in ["SetAVTransportURI", "Play"] {
        assert_eq!(count(&receiver, action), 0, "{action}");
    }
    host.command("play");
    let resumed = streaming(&host, &receiver, start);
    assert_eq!(
        resumed["playback_generation"],
        before["playback_generation"]
    );
    assert_eq!(
        resumed["media_output"]["delivery_mode"],
        if mode == "file" { "file" } else { "live" }
    );
    assert_eq!(count(&receiver, "SetAVTransportURI"), 1);
    assert_eq!(count(&receiver, "Play"), 1);
}

#[test]
#[ignore = "real composited cast and transport polls"]
fn l2_picture_pause_live() {
    paused_picture_switch("live");
}

#[test]
#[ignore = "real composited cast and transport polls"]
fn l2_picture_pause_file() {
    paused_picture_switch("file");
}

#[test]
#[ignore = "real composited cast and transport polls"]
fn l2_picture_pause_auto() {
    paused_picture_switch("auto");
}

enum ReverseSwitch {
    Normal,
    StaleLocalPlay,
    DuringPureDispatch,
}

fn paused_pure_to_show(switch: ReverseSwitch) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.use_long_media();
    let stale_local_play = matches!(switch, ReverseSwitch::StaleLocalPlay);
    if stale_local_play {
        local(&host, false);
    } else {
        round1::start_local_playback(&host);
    }
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(90));
    host.connect(receiver.renderer());
    // Separate control for the reported nine-second auto startup boundary.
    thread::sleep(Duration::from_secs(9));
    assert_eq!(host.command("pause")["cast"]["is_paused"], true);
    assert_eq!(host.snapshot()["media_output"]["pipeline_level"], "L1");
    receiver.state.lock().unwrap().actions.clear();
    preference(&host, "mode", "live");
    preference(&host, "mode", "auto");
    thread::sleep(Duration::from_millis(2200));
    let paused = host.snapshot();
    assert_eq!(paused["cast"]["is_paused"], true);
    assert_eq!(
        with_app(|app| Ok(app
            .native()
            .cast
            .local_play_intent
            .as_ref()
            .map(|(_, _, playing)| *playing)))
        .unwrap(),
        stale_local_play.then_some(true)
    );
    let point = paused["cast"]["position"].as_f64().unwrap();
    assert!(point > 0.0);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0);
    let dispatch = matches!(switch, ReverseSwitch::DuringPureDispatch).then(|| {
        worker::TEST_PURE_DISPATCH_HELD.store(false, Ordering::Release);
        worker::TEST_HOLD_PURE_DISPATCH.store(true, Ordering::Release);
        let guard = HookGuard(&worker::TEST_HOLD_PURE_DISPATCH);
        host.wait(|_| worker::TEST_PURE_DISPATCH_HELD.load(Ordering::Acquire));
        guard
    });
    preference(&host, "picture", "composited");
    // Trap an erroneous pure restart before it can publish another URI,
    // even if the snapshot loop would miss a transient unpause.
    let restart = dispatch.is_some().then(|| {
        worker::TEST_RESTART_HELD.store(false, Ordering::Release);
        worker::TEST_HOLD_RESTART.store(true, Ordering::Release);
        HookGuard(&worker::TEST_HOLD_RESTART)
    });
    drop(dispatch);
    let show = host.wait(|s| {
        if restart.is_some() {
            assert!(
                !worker::TEST_RESTART_HELD.load(Ordering::Acquire),
                "the old pure pipeline consumed the picture restart"
            );
        }
        assert_eq!(
            s["cast"]["is_paused"],
            true,
            "level={}, generation={}, SetURI={}, Play={}",
            s["media_output"]["pipeline_level"],
            s["cast"]["generation"],
            count(&receiver, "SetAVTransportURI"),
            count(&receiver, "Play")
        );
        s["media_output"]["pipeline_level"] == "L2" && s["cast"]["busy"] == false
    });
    drop(restart);
    assert_eq!(
        show["cast"]["generation"],
        paused["cast"]["generation"].as_u64().unwrap() + 1,
        "switch straight to the show without an intermediate pure output"
    );
    // The TV plays the silent still. Its PLAYING response must not run the
    // program, even after the encoder lead and several transport polls.
    // The first on-air record converts the original position to whole µs.
    let still = (point * 1_000_000.0) as i64 as f64 / 1_000_000.0;
    let until = Instant::now() + Duration::from_millis(6300);
    loop {
        let held = host.snapshot();
        assert_eq!(held["cast"]["is_paused"], true);
        assert_eq!(held["media_output"]["desired_playing"], false);
        let at = held["cast"]["position"].as_f64().unwrap();
        assert!(
            at == point || at == still,
            "paused at {point}, moved to {at}"
        );
        assert_eq!(held["playback_generation"], paused["playback_generation"]);
        assert_eq!(held["current_item"]["id"], paused["current_item"]["id"]);
        if Instant::now() >= until {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(count(&receiver, "SetAVTransportURI"), 1);
    assert_eq!(count(&receiver, "Play"), 1);
    assert_eq!(count(&receiver, "Pause"), 0);
    host.command("play");
    let moving = host.wait(|s| {
        s["cast"]["position"]
            .as_f64()
            .is_some_and(|x| x > point + 0.25)
    });
    assert_eq!(moving["cast"]["is_paused"], false);
    assert_eq!(moving["playback_generation"], paused["playback_generation"]);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 1);
    assert_eq!(count(&receiver, "Play"), 1);
}

#[test]
#[ignore = "real pure startup, transport polls and composited cast"]
fn l2_picture_pause_reverse_and_unchanged_delivery() {
    paused_pure_to_show(ReverseSwitch::Normal);
}

#[test]
#[ignore = "real paused L1 with a picture change inside the control dispatch window"]
fn l2_picture_pause_reverse_during_pure_dispatch() {
    paused_pure_to_show(ReverseSwitch::DuringPureDispatch);
}

#[test]
#[ignore = "real pure startup, transport polls and composited cast"]
fn l2_picture_pause_reverse_ignores_pre_cast_play_intent() {
    paused_pure_to_show(ReverseSwitch::StaleLocalPlay);
}

#[test]
#[ignore = "real composited cast and room handoff"]
fn l2_picture_pause_allows_probe_next_and_yield() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for room in [false, true] {
        let (host, receiver, _) = l2_session(room, true);
        preference(&host, "picture", "pure");
        host.wait(|s| !s["cast"]["busy"].as_bool().unwrap() && count(&receiver, "Stop") > 0);
        host.post("/api/cast/probe", json!({})).unwrap();
        let held =
            host.wait(|s| s["cast"]["busy"] == false && count(&receiver, "GetProtocolInfo") > 0);
        assert_eq!(held["cast"]["is_paused"], true);
        assert_eq!(count(&receiver, "Play"), 0);
        if room {
            let ready = host.wait(|s| s["media_output"]["room_handoff"]["can_yield"] == true);
            host.post("/api/cast/yield", ready["cast"]["handoff_binding"].clone())
                .unwrap();
            host.wait(|s| s["cast"]["phase"] == "yielded");
            assert_eq!(count(&receiver, "Play"), 0);
        } else {
            host.command("next");
            let next = host.wait(|s| s["media_output"]["status"] == "streaming");
            assert_eq!(next["current_item"]["id"], "song-two");
            assert_eq!(count(&receiver, "Play"), 1);
            let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
            assert_eq!(
                trace.report().diagnostics()["cast"]["output"]["entered_by"],
                "manual_next"
            );
        }
    }
}

enum L2Loss {
    Playing,
    ShortPause,
    LongPause,
    Reopen,
}

fn recover_l2(scenario: L2Loss) {
    let paused = !matches!(scenario, L2Loss::Playing);
    let long = matches!(scenario, L2Loss::LongPause);
    let reopen = matches!(scenario, L2Loss::Reopen);
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, old_uri) = l2_session(false, paused);
    let before = host.snapshot();
    let point = before["cast"]["position"].as_f64().unwrap();
    assert!(point > 0.0);
    if reopen {
        host.post("/api/cast/output", json!({"enabled":false}))
            .unwrap();
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["owns_playback"] == false);
        receiver.state.lock().unwrap().actions.clear();
    }
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let offline = offline_route();
    host.context.test_android_network(false);
    let at = Instant::now();
    diagnostic_fixture::fail_accept(&old_uri);
    if reopen {
        host.post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
    } else if paused {
        thread::sleep(Duration::from_millis(1100));
        let held = host.snapshot();
        assert_eq!(held["cast"]["error_code"], Value::Null);
        assert_eq!(held["cast"]["phase"], "active");
        assert_eq!(held["cast"]["owns_playback"], true);
        assert_eq!(held["cast"]["is_paused"], true);
        assert!(held["cast"]["auto_reconnect"].is_null());
        if !long {
            host.context.test_android_network(true);
        }
    }
    let loss = host.wait(|s| {
        s["cast"]["auto_reconnect"]["attempt"] == 1 || s["cast"]["output_enabled"] == false
    });
    assert_eq!(loss["cast"]["error_code"], "cast_receiver_unreachable");
    assert_eq!(loss["cast"]["resume"]["is_paused"], paused);
    assert_eq!(loss["player_control_command"]["play_intent"], !paused);
    assert_eq!(
        trace.last_end().unwrap().end_mechanism,
        Some("host_endpoint_closed")
    );
    if long {
        assert!(at.elapsed() >= Duration::from_secs(8));
        host.wait(|s| s["cast"]["phase"] == "waiting_network");
    } else {
        assert!(at.elapsed() < Duration::from_secs(6));
    }
    assert_eq!(count(&receiver, "Stop"), 0);
    drop(offline);
    host.context.test_android_network(true);
    let back = host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["media_output"]["pipeline_level"] == "L2"
            && s["cast"]["busy"] == false
    });
    assert!(back["cast"]["auto_reconnect"].is_null());
    assert_eq!(back["cast"]["is_paused"], paused);
    assert_ne!(
        receiver.state.lock().unwrap().uri.as_deref(),
        Some(old_uri.as_str())
    );
    assert_eq!(count(&receiver, "SetAVTransportURI"), 1);
    assert_eq!(count(&receiver, "Play"), 1);
    if paused {
        assert_eq!(back["cast"]["position"], point);
        // Hold past the lead and receiver buffer: the fresh URI must be still.
        thread::sleep(Duration::from_secs(4));
        assert_eq!(host.snapshot()["cast"]["position"], point);
        host.command("play");
    }
    let moving = host.wait(|s| {
        s["cast"]["position"]
            .as_f64()
            .is_some_and(|x| x > point + 0.25)
    });
    assert_eq!(moving["cast"]["is_paused"], false);
    assert_eq!(moving["playback_generation"], before["playback_generation"]);
    assert_eq!(moving["current_item"]["id"], before["current_item"]["id"]);
    assert_eq!(count(&receiver, "Play"), 1);
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_short_pause_rebinds_to_a_still() {
    recover_l2(L2Loss::ShortPause);
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_first_loss_survives_reconnect_refusal() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(30, false);
    let (receiver, uri) = start_l2(&host, true, true);
    // End recovery with a different error so that a terminal session record
    // is exported and cannot simply report the most recent failure as first.
    receiver.state.lock().unwrap().gated = true;
    diagnostic_fixture::fail_accept(&uri);
    host.wait(|s| s["cast"]["phase"] == "idle" && s["purek"]["error_stage"] == "description");
    let report = export_session_ends(&host);
    let end = &report["entries"][0];
    assert_eq!(
        end["reason"], "cast_purek_authorization_required",
        "{report}"
    );
    assert_eq!(end["context"]["reconnect_count"], 1);
    assert_eq!(
        end["context"]["first_loss"],
        json!({"reason":"cast_receiver_unreachable","end_mechanism":"host_endpoint_closed"})
    );
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_long_pause_waits_for_network_then_holds() {
    recover_l2(L2Loss::LongPause);
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_playing_rebinds_without_pause_grace() {
    recover_l2(L2Loss::Playing);
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_reopen_detects_closed_endpoint_before_publish() {
    recover_l2(L2Loss::Reopen);
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_producer_exit_with_healthy_listener_only_disables_output() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, uri) = l2_session(false, true);
    diagnostic_fixture::stop_live_producer(&uri);
    let failed = host.wait(|s| s["cast"]["output_enabled"] == false);
    assert_eq!(failed["cast"]["error_code"], "cast_prepare_failed");
    assert_eq!(failed["media_output"]["failure"]["stage"], "media_pipeline");
    assert_eq!(failed["cast"]["connected"], true);
    assert!(failed["cast"]["auto_reconnect"].is_null());
    assert_eq!(count(&receiver, "Stop"), 0);
}

/// The receiver is told to take no more addresses while the show restarts at
/// 60 pictures: 30 come first, pure media after that, and the choice stays.
#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_refused_pictures_are_halved_before_the_show_is_given_up() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, _) = l2_session(false, true);
    let key = host.snapshot()["cast"]["selected"].clone();
    let sets = count(&receiver, "SetAVTransportURI");
    receiver.state.lock().unwrap().fault_on = Some("SetAVTransportURI");
    let choose = json!({"command":"cast.set_device_frame_rate","device_key":key,"frame_rate":60});
    host.post("/api/cast/command", choose).unwrap();
    let pure = host.wait(|s| s["media_output"]["composite_reason"] == "receiver_rejected");
    assert_eq!(pure["media_output"]["composite_slower"], true);
    assert_eq!(pure["cast"]["connected"], true);
    // One address at 60, one at 30, and at least one of pure media.
    host.wait(|_| count(&receiver, "SetAVTransportURI") >= sets + 3);
    let row = &pure["cast"]["profiles"][key.as_str().unwrap()];
    assert_eq!(row["frame_rate"], 60);
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_pause_grace_allows_yield_and_disconnect() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for room in [true, false] {
        let (host, receiver, uri) = l2_session(room, true);
        let binding = host.snapshot()["cast"]["handoff_binding"].clone();
        let at = Instant::now();
        diagnostic_fixture::fail_accept(&uri);
        thread::sleep(Duration::from_millis(1100));
        assert_eq!(host.snapshot()["cast"]["owns_playback"], true);
        let phase = if room {
            host.post("/api/cast/yield", binding).unwrap();
            "yielded"
        } else {
            host.post("/api/cast/disconnect", json!({})).unwrap();
            "idle"
        };
        let done = host.wait(|s| s["cast"]["phase"] == phase);
        assert!(at.elapsed() < Duration::from_secs(6));
        assert!(done["cast"]["auto_reconnect"].is_null());
        assert_eq!(count(&receiver, "Stop"), 0);
    }
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_endpoint_closes_during_delivery_confirmation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, _) = l2_session(false, true);
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    host.wait(|s| s["cast"]["busy"] == false && s["cast"]["owns_playback"] == false);
    {
        let mut r = receiver.state.lock().unwrap();
        r.actions.clear();
        r.skip_pulls = 1;
    }
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    host.wait(|_| count(&receiver, "Play") == 1);
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    let offline = offline_route();
    diagnostic_fixture::fail_accept(&uri);
    let loss = host
        .wait(|s| !s["cast"]["auto_reconnect"].is_null() || s["cast"]["output_enabled"] == false);
    assert_eq!(loss["cast"]["error_code"], "cast_receiver_unreachable");
    assert_eq!(
        count(&receiver, "Stop"),
        1,
        "no second attempt on a dead URI"
    );
    assert_eq!(count(&receiver, "SetAVTransportURI"), 1);
    drop(offline);
    host.wait(|s| s["cast"]["phase"] == "active" && s["media_output"]["pipeline_level"] == "L2");
}

#[test]
#[ignore = "real composited cast and loopback listener"]
fn l2_pause_grace_dispatches_probe_restart_and_next() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for action in ["probe", "restart", "next"] {
        let (host, receiver, uri) = l2_session(false, true);
        let before = host.snapshot();
        let at = Instant::now();
        diagnostic_fixture::fail_accept(&uri);
        thread::sleep(Duration::from_millis(1100));
        assert_eq!(host.snapshot()["cast"]["owns_playback"], true);
        if action == "probe" {
            host.post("/api/cast/probe", json!({})).unwrap();
        } else if action == "restart" {
            host.post("/api/cast/command", json!({"command":"cast.set_device_picture",
                "device_key":before["cast"]["selected"],"revision":host.snapshot()["revision"],"picture":"pure"})).unwrap();
        } else {
            host.post(
                "/api/cast/command",
                json!({"action":"next","playback_generation":before["playback_generation"]}),
            )
            .unwrap();
        }
        let loss = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
        assert!(at.elapsed() < Duration::from_secs(6));
        assert_eq!(count(&receiver, "GetProtocolInfo"), 0, "dead endpoint");
        assert_eq!(count(&receiver, "Stop"), 0);
        assert_eq!(loss["cast"]["resume"]["is_paused"], action != "next");
        if action == "probe" {
            let back = host.wait(|s| {
                s["cast"]["phase"] == "active"
                    && s["media_output"]["pipeline_level"] == "L2"
                    && s["cast"]["busy"] == false
            });
            assert_eq!(back["cast"]["is_paused"], true);
            // Only the standard connect and show-start queries, no queued third probe.
            assert_eq!(count(&receiver, "GetProtocolInfo"), 2);
        } else if action == "restart" {
            paused_session(
                &host,
                &receiver,
                before["cast"]["position"].as_f64().unwrap(),
            );
            assert_eq!(host.snapshot()["cast"]["picture"], "pure");
        } else if action == "next" {
            assert_eq!(loss["cast"]["resume"]["item_id"], "song-two");
            assert_eq!(loss["cast"]["resume"]["position"], 0.0);
        }
    }
}

fn fail_bind() -> HookGuard {
    worker::TEST_FAIL_BIND.store(true, Ordering::Release);
    HookGuard(&worker::TEST_FAIL_BIND)
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn initial_bind_failure_is_a_local_endpoint_error() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers = vec![renderer];
        Ok(())
    })
    .unwrap();
    let _failure = fail_bind();
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    let failed = host.wait(|s| !s["cast"]["error_code"].is_null());
    assert_eq!(failed["cast"]["error_code"], "cast_endpoint");
    assert!(failed["cast"]["auto_reconnect"].is_null());
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn bind_failures_exhaust_retries_and_wait_for_network() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    host.wait(|s| s["media_output"]["status"] == "streaming");
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    receiver.state.lock().unwrap().actions.clear();
    let failure = fail_bind();
    diagnostic_fixture::fail_accept(&uri);
    for attempt in 1..=3 {
        let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == attempt);
        assert_eq!(lost["cast"]["error_code"], "cast_receiver_unreachable");
    }
    let waiting = host.wait(|s| s["cast"]["phase"] == "waiting_network");
    assert_eq!(
        waiting["cast"]["waiting_network"]["cause"],
        "cast_receiver_unreachable"
    );
    assert_eq!(waiting["cast"]["waiting_network"]["limit_ms"], 600000);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0);
    drop(failure);
    host.post("/api/cast/retry-now", json!({})).unwrap();
    let recovered = streaming(
        &host,
        &receiver,
        waiting["cast"]["resume"]["position"].as_f64().unwrap(),
    );
    assert!(recovered["cast"]["waiting_network"].is_null());
}

fn lose_endpoint(paused: bool, file: bool, output_off: bool) {
    recover_endpoint(paused, file, output_off, 0.0, 120);
}

fn recover_endpoint(paused: bool, file: bool, output_off: bool, advance: f64, metadata_secs: u64) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(metadata_secs);
    host.use_long_media();
    let snap = host.snapshot();
    let item = &snap["current_item"];
    host.post("/api/player/claim-program",json!({
        "playback_generation":snap["playback_generation"],"item_incarnation_id":item["item_incarnation_id"],
        "artifact_set_id":item["artifact_set_id"]
    })).unwrap();
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(60));
    if file {
        host.connect_file(receiver.renderer());
    } else {
        host.connect(receiver.renderer());
    }
    host.wait(|s| s["media_output"]["status"] == "streaming");
    receiver.state.lock().unwrap().position = 12;
    let initial = host.wait(|s| s["cast"]["position"] == 12.0);
    assert_eq!(
        initial["cast"]["effective_mode"],
        if file { "file" } else { "live" }
    );
    if paused {
        assert_eq!(host.command("pause")["cast"]["is_paused"], true);
        assert_eq!(count(&receiver, "Pause"), 1);
    }
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    if output_off {
        host.post("/api/cast/output", json!({"enabled":false}))
            .unwrap();
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["owns_playback"] == false);
    }
    let point = host.snapshot()["cast"]["position"].as_f64().unwrap();
    receiver.state.lock().unwrap().actions.clear();
    diagnostic_fixture::fail_accept(&uri);
    if output_off {
        host.post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
    }
    let lost = host
        .wait(|s| !s["cast"]["auto_reconnect"].is_null() || s["media_output"]["status"] == "error");
    assert_eq!(lost["cast"]["error_code"], "cast_receiver_unreachable");
    assert_eq!(lost["cast"]["auto_reconnect"]["attempt"], 1);
    assert_eq!(lost["cast"]["resume"]["is_paused"], paused);
    assert_eq!(lost["cast"]["phase"], "recovering");
    assert_eq!(lost["player_control_command"]["play_intent"], !paused);
    assert_eq!(lost["player_control_command"]["target_seconds"], point);
    for action in ["seek-absolute", if paused { "pause" } else { "play" }] {
        let command = host.snapshot()["player_control_command"].clone();
        assert_eq!(command["action"], action);
        host.post("/api/player/control-ack", json!({"seq":command["seq"]}))
            .unwrap();
    }
    host.post(
        "/api/player/status",
        json!({
            "playback_generation":lost["playback_generation"],"item_id":item["id"],
            "status_sequence":1, "observed_phase":if paused {"paused"} else {"playing"},
            "is_paused":paused, "play_intent":!paused, "current_time":point, "duration":120
        }),
    )
    .unwrap();
    if advance > 0.0 {
        // Consecutive same-program observations after the seek/play ACKs.
        // Use media time so the test doesn't depend on wall-clock speed.
        for (seq, delta) in [(2, advance / 2.0), (3, advance)] {
            let result = host
                .post(
                    "/api/player/status",
                    json!({
                        "playback_generation": lost["playback_generation"], "item_id": item["id"],
                        "status_sequence": seq, "observed_phase":"playing", "is_paused":false,
                        "play_intent":true, "current_time":point + delta, "duration":120
                    }),
                )
                .unwrap();
            assert_eq!(result["accepted"], true);
        }
    }
    assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
    if paused {
        paused_session(&host, &receiver, point);
        host.command("play");
    }
    let latest = point + advance;
    let last_start = metadata_secs as f64 - 1.0;
    let recovered = streaming(&host, &receiver, latest.min(last_start));
    if latest >= metadata_secs as f64 {
        assert!(
            recovered["cast"]["position"].as_f64().unwrap() <= last_start,
            "local progress {latest}s resumed too late: {}",
            recovered["cast"]["position"]
        );
    }
    assert_ne!(
        recovered["cast"]["generation"],
        initial["cast"]["generation"]
    );
    assert!(recovered["cast"]["auto_reconnect"].is_null());
    assert_ne!(
        receiver.state.lock().unwrap().uri.as_deref(),
        Some(uri.as_str())
    );
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn file_pause_rebinds_without_play() {
    lose_endpoint(true, true, false);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn live_pause_rebinds_without_play() {
    lose_endpoint(true, false, false);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn live_playing_rebinds_and_resumes() {
    lose_endpoint(false, false, false);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn live_resume_tracks_latest_local_playback() {
    recover_endpoint(false, false, false, 8.0, 120);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn live_resume_bounds_local_progress_past_metadata_end() {
    // Metadata ends at 26 s, but the Host player reports 26.5 s (12 + 14.5).
    // The real 30 s fixture has keyframes at 24 and 26 s, so an unbounded
    // restart would succeed at 26 s instead of backing up to the 24 s frame.
    recover_endpoint(false, false, false, 14.5, 26);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn output_reenabled_after_listener_closed_rebinds() {
    lose_endpoint(false, false, true);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn manual_next_loses_endpoint_before_live_preparation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    let first = host.wait(|s| s["media_output"]["status"] == "streaming");
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    worker::TEST_RESTART_HELD.store(false, Ordering::Release);
    worker::TEST_HOLD_RESTART.store(true, Ordering::Release);
    let hold = HookGuard(&worker::TEST_HOLD_RESTART);
    host.post(
        "/api/player/next",
        json!({"playback_generation":first["playback_generation"]}),
    )
    .unwrap();
    let next = host.wait(|_| worker::TEST_RESTART_HELD.load(Ordering::Acquire));
    assert_ne!(first["current_item"]["id"], next["current_item"]["id"]);
    receiver.state.lock().unwrap().actions.clear();
    diagnostic_fixture::fail_accept(&uri);
    drop(hold);
    let lost = host.wait(|s| !s["cast"]["error_code"].is_null());
    assert_eq!(lost["cast"]["error_code"], "cast_receiver_unreachable");
    assert_eq!(lost["cast"]["auto_reconnect"]["attempt"], 1);
    let recovered = streaming(&host, &receiver, 0.0);
    assert_eq!(recovered["current_item"]["id"], next["current_item"]["id"]);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn manual_connect_paused_waits_for_play() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    local(&host, true);
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    paused_session(&host, &receiver, 12.0);
    host.command("play");
    streaming(&host, &receiver, 12.0);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn manual_connect_playing_starts_immediately() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    local(&host, false);
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    streaming(&host, &receiver, 12.0);
}
