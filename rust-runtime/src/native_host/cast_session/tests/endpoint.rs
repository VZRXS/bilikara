// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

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
fn coming_back_to_the_app_tries_a_lost_receiver_at_once() {
    use crate::native_host::lifecycle::{Lifecycle, Phase};
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let cancel = waiting_host(&host, receiver.renderer(), None);
    let attempts = || {
        with_app(|app| {
            let wait = app.native().cast.reconnect.as_ref();
            Ok(wait.and_then(|r| r.wait.as_ref()).map(|wait| wait.attempts))
        })
        .unwrap()
    };
    let before = attempts().unwrap();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(attempts(), Some(before), "nothing changed yet");
    Lifecycle(Arc::downgrade(&host.context)).enter(Phase::Foreground, None);
    let until = Instant::now() + Duration::from_secs(2);
    while attempts() == Some(before) {
        assert!(Instant::now() < until, "still waiting");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!cancel.is_cancelled());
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

// Only the composited URI fails. Rejecting the file as well would hide
// an unintended Play followed by a compensating Pause.
fn paused_refusal(no_encoder: bool, next: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _encoder = no_encoder.then(|| {
        show::TEST_NO_ENCODER.store(true, Ordering::Release);
        HookGuard(&show::TEST_NO_ENCODER)
    });
    let _l0 = next.then(WithoutL1::new);
    let host = Host::with_storage(30, false);
    host.use_long_media();
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().reject_live = !no_encoder;
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        let device = crate::app_state::cast::Device {
            mode: crate::app_state::cast::Mode::File,
            picture: crate::app_state::cast::Picture::Composited,
            ..Default::default()
        };
        let revision = app.native_core_snapshot()?.revision;
        if preference_key(&renderer).is_some() {
            app.cast_set_device(&key, revision, device)?;
        } else {
            app.cast_set_session_device(&key, revision, device)?;
        }
        Ok(())
    })
    .unwrap();
    let cancel = waiting_host(&host, renderer, Some(12.0));
    let old = host.snapshot();
    assert_eq!(old["cast"]["resume_pending"], true);
    assert_eq!(
        old["cast"]["devices"][key.as_str()]["picture"],
        "composited"
    );
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    assert!(cancel.is_cancelled());
    let reason = if no_encoder {
        "composite_unavailable"
    } else {
        "receiver_rejected"
    };
    let back = host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["cast"]["busy"] == false
            && (s["media_output"]["composite_reason"] == reason
                || s["media_output"]["composite_reason"] == "composite_timeout")
    });
    assert_eq!(count(&receiver, "Play"), 0);
    assert_eq!(count(&receiver, "Pause"), 0);
    // A busy machine can miss the deadline for the first picture before the
    // receiver is asked. Name that cause instead of a bare wait timeout.
    assert_eq!(
        back["media_output"]["composite_reason"], reason,
        "no first composite keyframe before the deadline"
    );
    assert_eq!(count(&receiver, "SetAVTransportURI") == 0, no_encoder);
    assert_eq!(back["cast"]["effective_mode"], "file");
    let saved = &back["cast"]["devices"][key.as_str()]["picture"];
    assert_eq!(saved, "composited", "a refusal does not change the choice");
    assert!(back["cast"]["auto_reconnect"].is_null());
    assert_eq!(back["cast"]["resume_pending"], false);
    assert_eq!(back["current_item"]["id"], old["current_item"]["id"]);
    assert_eq!(back["playback_generation"], old["playback_generation"]);
    assert_eq!(back["cast"]["position"], 12.0);
    assert_eq!(back["cast"]["is_paused"], true);
    assert_eq!(back["media_output"]["status"], "paused");
    assert_eq!(back["media_output"]["desired_playing"], false);
    assert_eq!(back["media_output"]["busy"], false);
    receiver.state.lock().unwrap().actions.clear();
    host.command(if next { "next" } else { "play" });
    let active = streaming(&host, &receiver, if next { 0.0 } else { 12.0 });
    assert_eq!(
        active["current_item"]["id"],
        if next { "song-two" } else { "song-one" }
    );
    assert_eq!(
        active["media_output"]["pipeline_level"],
        if next { "L0" } else { "L1" }
    );
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn paused_picture_refusal_must_not_start_file() {
    paused_refusal(false, false);
}

#[test]
#[ignore = "real cast companion and loopback receiver"]
fn paused_picture_no_encoder_holds_until_play() {
    paused_refusal(true, false);
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn paused_picture_refusal_allows_next_as_l0() {
    paused_refusal(false, true);
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn l2_reconnect_refusal_respects_the_saved_intent() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for paused in [true, false] {
        let (host, receiver, uri) = l2_session(false, paused);
        preference(&host, "mode", "file");
        let before = host.snapshot();
        let offline = offline_route();
        host.context.test_android_network(false);
        diagnostic_fixture::fail_accept(&uri);
        host.context.test_android_network(true);
        let loss = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
        let point = loss["cast"]["resume"]["position"].as_f64().unwrap();
        assert_eq!(loss["cast"]["resume"]["is_paused"], paused);
        {
            let mut r = receiver.state.lock().unwrap();
            r.actions.clear();
            r.reject_live = true;
        }
        drop(offline);
        host.context.test_android_network(true);
        let back = host.wait(|s| {
            s["cast"]["phase"] == "active"
                && s["cast"]["busy"] == false
                && s["media_output"]["composite_reason"] == "receiver_rejected"
        });
        assert!(count(&receiver, "SetAVTransportURI") > 0);
        assert_eq!(count(&receiver, "Play"), usize::from(!paused));
        assert_eq!(count(&receiver, "Pause"), 0);
        assert!(back["cast"]["auto_reconnect"].is_null());
        assert_eq!(back["cast"]["resume_pending"], false);
        assert_eq!(back["playback_generation"], before["playback_generation"]);
        assert_eq!(back["cast"]["is_paused"], paused);
        if paused {
            assert_eq!(back["cast"]["position"], point);
            assert_eq!(back["media_output"]["status"], "paused");
            receiver.state.lock().unwrap().actions.clear();
            host.command("play");
            streaming(&host, &receiver, point);
        } else {
            assert_eq!(back["media_output"]["status"], "streaming");
        }
    }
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
    assert!(snap["cast_connection"]["room_name"].is_string());
    assert_eq!(count(&receiver, "Play"), 0);
}

fn l2_session(room: bool, paused: bool) -> (Host, Receiver, String) {
    let host = Host::with_duration(30);
    let (receiver, uri) = start_l2(&host, room, paused);
    (host, receiver, uri)
}

pub(super) fn start_l2(host: &Host, room: bool, paused: bool) -> (Receiver, String) {
    host.use_long_media();
    start_show(host, "composited", room, paused)
}

/// With one of the two pictures that send one stream for all songs. They must
/// last longer than the twelve seconds at which it begins.
pub(super) fn start_show(
    host: &Host,
    picture: &str,
    room: bool,
    paused: bool,
) -> (Receiver, String) {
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
        "device_key":key,"revision":host.snapshot()["revision"],"picture":picture}),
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
        // The receiver's own, as soon as it plays.
        host.wait(|s| s["cast"]["receiver_state"] == "paused" && s["cast"]["busy"] == false);
        assert_eq!(count(&receiver, "Pause"), 1);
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

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn paused_output_off_hands_back_the_seek_once_and_reopens_silently() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, _) = l2_session(false, true);
    preference(&host, "mode", "file");
    preference(&host, "picture", "pure");
    let old = host.wait(|s| s["cast"]["busy"] == false && count(&receiver, "Stop") > 0);
    // A previous loss anchor must not override the user's new seek.
    with_app(|app| {
        app.native().cast.handback_position = Some(3.0);
        Ok(())
    })
    .unwrap();
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute",
        "playback_generation":old["playback_generation"],"target_seconds":7}),
    )
    .unwrap();
    host.wait(|s| s["cast"]["busy"] == false && s["cast"]["position"] == 7.0);
    assert_eq!(
        with_app(|app| Ok(app.native().cast.handback_position)).unwrap(),
        None
    );
    receiver.state.lock().unwrap().actions.clear();
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    let back = host.wait(|s| s["cast"]["busy"] == false && s["cast"]["owns_playback"] == false);
    assert_eq!(back["cast"]["resume_pending"], true);
    assert_eq!(back["cast"]["resume"]["is_paused"], true);
    assert_eq!(back["cast"]["resume"]["position"], 7.0);
    assert_eq!(
        back["cast"]["resume"]["playback_generation"],
        old["playback_generation"]
    );
    let command = &back["player_control_command"];
    assert_eq!(command["action"], "seek-absolute");
    assert_eq!(command["target_seconds"], 7.0);
    assert_eq!(command["play_intent"], false);
    host.post("/api/player/control-ack", json!({"seq":command["seq"]}))
        .unwrap();
    let pause = host.snapshot()["player_control_command"].clone();
    assert_eq!(pause["action"], "pause");
    host.post("/api/player/control-ack", json!({"seq":pause["seq"]}))
        .unwrap();
    let observed = with_app(|app| Ok(app.native().cast.observation_sequence)).unwrap();
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    // Let the disabled worker visit the same connection again after both ACKs.
    host.wait(|_| with_app(|app| Ok(app.native().cast.observation_sequence > observed)).unwrap());
    assert!(host.snapshot()["player_control_command"].is_null());
    assert_eq!(
        with_app(|app| Ok(app.last_player_control_sequence())).unwrap(),
        pause["seq"]
    );
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    paused_session(&host, &receiver, 7.0);
    assert_eq!(host.snapshot()["cast"]["resume_pending"], false);
    assert!(host.snapshot()["player_control_command"].is_null());
    host.command("play");
    streaming(&host, &receiver, 7.0);
}

#[test]
#[ignore = "real cast companion and loopback receiver"]
fn output_on_again_while_the_receiver_stops_keeps_the_position() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(60));
    host.connect(receiver.renderer());
    host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    receiver.state.lock().unwrap().position = 12;
    host.wait(|s| s["cast"]["position"] == 12.0);
    {
        let mut r = receiver.state.lock().unwrap();
        r.actions.clear();
        r.stop_reply_delay = Duration::from_secs(3);
    }
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    host.wait(|_| count(&receiver, "Stop") == 1);
    receiver.state.lock().unwrap().stop_reply_delay = Duration::ZERO;
    // A restart that was still running when the output went off ends by
    // releasing the controls, so the switch works during this Stop.
    with_app(|app| {
        app.native().cast.control_busy = false;
        Ok(())
    })
    .unwrap();
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    streaming(&host, &receiver, 12.0);
}

#[test]
#[ignore = "real cast companion and loopback receiver"]
fn paused_output_reopen_does_not_apply_an_old_seek_to_the_next_song() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for (old, new) in [(15, 30), (30, 15)] {
        change_song_while_output_is_off(old, new);
    }
    let host = Host::new();
    host.use_long_media();
    local(&host, true);
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    paused_session(&host, &receiver, 12.0);
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    let old = host.wait(|s| s["cast"]["busy"] == false && s["cast"]["owns_playback"] == false);
    assert_eq!(old["cast"]["resume"]["position"], 12.0);
    assert_eq!(old["player_control_command"]["action"], "seek-absolute");
    assert_eq!(old["cast"]["resume_pending"], true);
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    paused_session(&host, &receiver, 12.0);
    assert_eq!(host.snapshot()["cast"]["resume_pending"], false);
    assert!(with_app(|app| Ok(app.native().cast.published_resume.is_none())).unwrap());
    assert!(host.snapshot()["player_control_command"].is_null());
    host.command("next");
    let next = streaming(&host, &receiver, 0.0);
    assert_eq!(next["current_item"]["id"], "song-two");
    assert_ne!(next["playback_generation"], old["playback_generation"]);
    assert_eq!(next["cast"]["resume_pending"], false);
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn l2_rejected_reopen_bounds_seeks_to_the_new_song() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.song("replacement", 15);
    let (receiver, _) = start_l2(&host, false, false);
    host.wait(|s| s["media_output"]["duration"] == 30.0);
    host.post("/api/cast/output", json!({"enabled":false}))
        .unwrap();
    host.wait(|s| s["cast"]["busy"] == false && s["cast"]["owns_playback"] == false);
    host.post("/api/playlist/play-now", json!({"item_id":"replacement"}))
        .unwrap();
    local(&host, true);
    let generation = host.snapshot()["playback_generation"].clone();
    {
        let mut r = receiver.state.lock().unwrap();
        r.actions.clear();
        r.reject_live = true;
    }
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    let held = host.wait(|s| {
        s["cast"]["busy"] == false && s["media_output"]["composite_reason"] == "receiver_rejected"
    });
    assert_eq!(held["cast"]["owns_playback"], true);
    assert_eq!(held["cast"]["is_paused"], true);
    assert_eq!(held["cast"]["position"], 12.0);
    assert_eq!(held["media_output"]["duration"], 15.0);
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute",
        "playback_generation":generation,"target_seconds":20}),
    )
    .unwrap();
    let after = host.wait(|s| s["cast"]["busy"] == false);
    assert_eq!(after["cast"]["position"], 15.0);
    assert_eq!(count(&receiver, "Play"), 0);
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn l2_follow_program_updates_duration_before_the_next_show_sample() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.song("replacement", 15);
    let (_receiver, _) = start_l2(&host, false, false);
    host.wait(|s| s["media_output"]["duration"] == 30.0);
    // Retain the AppState lock across the transition. The next show poll
    // must not be able to repair an inconsistent snapshot before we see it.
    let (old, input, generation, position, duration) = with_app(|app| {
        let old = app.native().cast.playback_generation;
        app.native_execute(crate::app_state::AppStateRequest::MoveToFront {
            schema_version: 1,
            expected_queue_version: None,
            item_id: "replacement".into(),
            reset_av_delay: false,
            now: 12.0,
        })?;
        worker::follow_program(app)?;
        let input = app.current_program()?;
        let s = &app.native().cast;
        Ok((old, input, s.playback_generation, s.position, s.duration))
    })
    .unwrap();
    assert_ne!(old, input.playback_generation);
    assert_eq!(input.current_item.unwrap().id, "replacement");
    assert_eq!(generation, input.playback_generation);
    assert_eq!(position, 0.0);
    assert_eq!(duration, 15.0);
}

fn change_song_while_output_is_off(old: u64, new: u64) {
    let host = Host::with_duration(old);
    host.song("replacement", new);
    host.use_long_media();
    local(&host, true);
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    paused_session(&host, &receiver, 12.0);
    let disable = || {
        host.post("/api/cast/output", json!({"enabled":false}))
            .unwrap();
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["owns_playback"] == false)
    };
    let enable = || {
        host.post("/api/cast/output", json!({"enabled":true}))
            .unwrap()
    };
    let before = disable();
    host.post("/api/playlist/play-now", json!({"item_id":"replacement"}))
        .unwrap();
    round1::start_local_playback(&host);
    let current = host.snapshot();
    let generation = &current["playback_generation"];
    assert_ne!(generation, &before["playback_generation"]);
    assert_eq!(current["current_item"]["id"], "replacement");
    host.post(
        "/api/player/status",
        json!({
            "playback_generation":generation, "item_id":"replacement",
            "status_sequence":2, "observed_phase":"paused", "is_paused":true,
            "play_intent":false, "current_time":6.0, "duration":new
        }),
    )
    .unwrap();
    enable();
    paused_session(&host, &receiver, 6.0);
    assert_eq!(host.snapshot()["media_output"]["duration"], new as f64);
    // Cross the shorter song's end in either direction. Only the new
    // duration can bound a seek while there is no active producer.
    let target = new.min(20) as f64;
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute",
        "playback_generation":generation,"target_seconds":20}),
    )
    .unwrap();
    paused_session(&host, &receiver, target);
    let back = disable();
    assert_eq!(&back["cast"]["resume"]["playback_generation"], generation);
    assert_eq!(back["cast"]["resume"]["position"], target);
    assert_eq!(back["cast"]["resume"]["is_paused"], true);
    enable();
    paused_session(&host, &receiver, target);
    host.command("play");
    streaming(&host, &receiver, target);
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
    host.wait(|s| {
        s["cast"]["phase"] == "idle" && s["cast_connection"]["error_stage"] == "description"
    });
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
    let sets = receiver.state.lock().unwrap().set_uris.len();
    receiver.state.lock().unwrap().fault_on = Some("SetAVTransportURI");
    let choose = json!({"command":"cast.set_device_frame_rate","device_key":key,"frame_rate":60});
    host.post("/api/cast/command", choose).unwrap();
    let pure = host.wait(|s| s["media_output"]["composite_reason"] == "receiver_rejected");
    assert_eq!(pure["media_output"]["composite_slower"], true);
    assert_eq!(pure["cast"]["connected"], true);
    // One address at 60 and one at 30. A 714 retries the same address
    // without metadata. Pure media needs an explicit Play.
    let held = host.wait(|s| s["cast"]["busy"] == false);
    assert_eq!(held["media_output"]["status"], "paused");
    let mut attempts = receiver.state.lock().unwrap().set_uris[sets..].to_vec();
    attempts.dedup();
    assert_eq!(attempts.len(), 2);
    assert_eq!(count(&receiver, "Play"), 0);
    {
        let mut state = receiver.state.lock().unwrap();
        state.fault_on = None;
        state.actions.clear();
    }
    host.command("play");
    let resumed = streaming(&host, &receiver, held["cast"]["position"].as_f64().unwrap());
    assert_ne!(resumed["media_output"]["pipeline_level"], "L2");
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

fn assert_playing_loss(host: &Host, expected: std::ops::RangeInclusive<f64>) {
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    let cast = &lost["cast"];
    assert_eq!(cast["error_code"], "cast_receiver_unreachable");
    assert_eq!(cast["resume"]["is_paused"], false);
    let point = cast["resume"]["position"].as_f64().unwrap();
    assert!(
        expected.contains(&point),
        "resume {point}, expected {expected:?}"
    );
    let command = &lost["player_control_command"];
    assert_eq!(command["action"], "seek-absolute");
    assert_eq!(command["target_seconds"], point);
}

fn dps_start(duration: u64, baseline: bool) -> (Host, Receiver) {
    let host = Host::with_duration(duration);
    host.use_long_media();
    let receiver = Receiver::new();
    {
        let mut r = receiver.state.lock().unwrap();
        r.invalid_live_duration = true;
        // Force the same InvalidTime result as the pre-salvage parser.
        r.invalid_rel_time = baseline;
        r.pull_timeout = Some(Duration::from_secs(60));
    }
    host.connect(receiver.renderer());
    host.wait(|s| s["cast"]["receiver_state"] == "playing");
    (host, receiver)
}

fn dps_reading(host: &Host, receiver: &Receiver, second: u64) -> Value {
    receiver.state.lock().unwrap().position = second;
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|_| {
        trace.report().diagnostics()["cast"]["output"]["last_polls"]
            .as_array()
            .and_then(|polls| polls.last())
            .is_some_and(|p| p["receiver_position_s"] == second as f64)
    })
}

fn dps_live() -> (Host, Receiver) {
    let (host, receiver) = dps_start(60, false);
    for second in [12, 13] {
        dps_reading(&host, &receiver, second);
    }
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let report = trace.report();
    let polls = &report.diagnostics()["cast"]["session_evidence"]["transport_polls"];
    assert!(
        polls.as_array().unwrap().iter().any(|p| {
            p["receiver_position_s"] == 13.0
                && p["receiver_duration_s"].is_null()
                && p["duration_error"] == "invalid_time"
                && p["position_error"].is_null()
        }),
        "{polls}"
    );
    (host, receiver)
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_playing_loss() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    {
        let mut r = receiver.state.lock().unwrap();
        r.offline = true;
        r.cut_pull = true;
    }
    assert_playing_loss(&host, 13.0..=13.0);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_position_past_the_song_end_is_not_handed_back() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // A player with a broken duration can report a broken position as well.
    let (host, receiver) = dps_start(60, false);
    for second in [500, 502] {
        dps_reading(&host, &receiver, second);
    }
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    // Neither the reported time nor the end of the song at 60s.
    assert_playing_loss(&host, 0.0..=50.0);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_frozen_progress_with_reader_keeps_last_position() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    let before = receiver.state.lock().unwrap().bytes;
    // A salvaged clock cannot arm the consumption watchdog. Even after
    // ten seconds, the handback clock must remember proven progress.
    thread::sleep(Duration::from_secs(12));
    assert!(receiver.state.lock().unwrap().bytes > before);
    assert!(host.snapshot()["cast"]["auto_reconnect"].is_null());
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, 13.0..=13.0);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_mid_song_stop_does_not_advance() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    let generation = host.snapshot()["playback_generation"].clone();
    receiver.state.lock().unwrap().state = "STOPPED";
    host.wait(|s| {
        assert_eq!(s["current_item"]["id"], "song-one");
        assert_eq!(s["playback_generation"], generation);
        s["cast"]["error_code"] == "cast_transport_stopped"
    });
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_paused_loss() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    let paused = host.command("pause");
    assert_eq!(paused["cast"]["is_paused"], true);
    assert_ne!(paused["cast"]["position"], 13.0);
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    assert_eq!(lost["cast"]["resume"]["position"], 13.0);
    assert_eq!(lost["player_control_command"]["play_intent"], false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_pause_then_kill_after_seek() {
    dps_pause_kill(false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_pending_first_reading_at_pause_keeps_host_position() {
    // Hypothetical: unlike the inferred 0/2/4 sequence, no early positions
    // are available. The previous +1 can still mask +4 until it advances.
    dps_pause_kill(true);
}

fn assert_handback_source(trace: &crate::dlna::diagnostics::SessionTrace, source: &str) {
    let report = trace.report();
    let end = report.diagnostics()["cast"]["previous_sessions"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    let output = end["recent_outputs"].as_array().unwrap().last().unwrap();
    assert_eq!(output["handback_source"], source);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_startup_zero_host_pause() {
    dps_startup_zero(false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_startup_zero_remote_pause() {
    dps_startup_zero(true);
}

fn dps_startup_zero(remote: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_start(60, false);
    let old = dps_reading(&host, &receiver, 0);
    let plays = count(&receiver, "Play");
    {
        let mut r = receiver.state.lock().unwrap();
        r.fixed_rel_time = Some(0);
        r.no_pull = true;
    }
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
            "playback_generation":old["playback_generation"]}),
    )
    .unwrap();
    host.wait(|_| count(&receiver, "Play") > plays);
    let (kill, pull) = dps_body(&receiver);
    // runs-try t4: the socket drains and PLAYING is true but decoding
    // has not started. The Host display is already four seconds ahead.
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|s| {
        s["cast"]["generation"] != old["cast"]["generation"]
            && s["cast"]["position"].as_f64().is_some_and(|p| p >= 21.8)
            && trace.report().diagnostics()["cast"]["output"]["last_polls"]
                .as_array()
                .is_some_and(|polls| {
                    polls.len() >= 2 && polls.iter().all(|p| p["receiver_position_s"] == 18.0)
                })
    });
    if remote {
        receiver.state.lock().unwrap().state = "PAUSED_PLAYBACK";
    } else {
        host.command("pause");
    }
    let paused = host.wait(|s| {
        s["cast"]["is_paused"] == true
            && trace.report().diagnostics()["cast"]["output"]["last_polls"]
                .as_array()
                .and_then(|p| p.last())
                .is_some_and(|p| p["state"] == "paused" && p["receiver_position_s"] == 18.0)
    });
    assert!(paused["cast"]["position"].as_f64().unwrap() >= 21.8);
    // No new reads are guaranteed once frozen. Close the socket directly.
    receiver.state.lock().unwrap().offline = true;
    kill.shutdown(std::net::Shutdown::Both).unwrap();
    let _ = pull.join().unwrap();
    host.wait(|_| {
        trace.report().diagnostics()["cast"]["output"]["live_pause"]["fallback"] == "reader_closed"
    });
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    assert_eq!(lost["cast"]["resume"]["position"], 18.0);
    assert_handback_source(&trace, "receiver");
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_startup_slow_set_uri_allows_early_media() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_start(60, false);
    let old = dps_reading(&host, &receiver, 0);
    let sets = count(&receiver, "SetAVTransportURI");
    {
        let mut r = receiver.state.lock().unwrap();
        r.set_reply_delay = Duration::from_secs(3);
        r.no_pull = true;
        r.fixed_rel_time = Some(3);
    }
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
            "playback_generation":old["playback_generation"]}),
    )
    .unwrap();
    host.wait(|_| count(&receiver, "SetAVTransportURI") > sets);
    let requested = Instant::now();
    let (kill, pull) = dps_body(&receiver);
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|s| s["cast"]["generation"] != old["cast"]["generation"]
        && trace.report().diagnostics()["cast"]["output"]["last_polls"][0]["receiver_position_s"] == 21.0);
    let report = trace.report();
    let output = &report.diagnostics()["cast"]["output"];
    assert!(output["transition"]["starting_alias"].is_null());
    assert_eq!(output["last_polls"].as_array().unwrap().len(), 1);
    assert!(requested.elapsed() >= Duration::from_millis(2500));
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, 21.0..=21.0);
    let _ = kill.shutdown(std::net::Shutdown::Both);
    let _ = pull.join().unwrap();
}

fn dps_body(receiver: &Receiver) -> (TcpStream, thread::JoinHandle<std::io::Result<u64>>) {
    let uri = url::Url::parse(receiver.state.lock().unwrap().uri.as_ref().unwrap()).unwrap();
    let mut reader = TcpStream::connect(uri.socket_addrs(|| None).unwrap()[0]).unwrap();
    write!(
        reader,
        "GET {} HTTP/1.1\r\nHost: fixture\r\n\r\n",
        &uri[url::Position::BeforePath..]
    )
    .unwrap();
    let kill = reader.try_clone().unwrap();
    let pull = thread::spawn(move || std::io::copy(&mut reader, &mut std::io::sink()));
    (kill, pull)
}

fn dps_rejoin(
    host: &Host,
    receiver: &Receiver,
) -> (TcpStream, thread::JoinHandle<std::io::Result<u64>>, f64) {
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    // The second reader uses the very same URI. Stop the first body
    // and wait for its disconnect before reopening beyond the first GOP.
    receiver.state.lock().unwrap().cut_pull = true;
    host.wait(|s| {
        s["cast"]["position"].as_f64().is_some_and(|p| p >= 4.0)
            && trace.report().diagnostics()["cast"]["stages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| {
                    e["stage"] == "http.disconnect"
                        && e["facts"]["bytes_written"].as_u64().is_some_and(|n| n > 0)
                })
    });
    let (kill, pull) = dps_body(receiver);
    let offset = std::cell::Cell::new(0);
    host.wait(|_| {
        let report = trace.report();
        let cast = &report.diagnostics()["cast"];
        let mut gets = cast["stages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["output"] == cast["output"]["id"] && e["stage"] == "http.get");
        let Some(join) = gets.nth(1) else {
            return false;
        };
        offset.set(join["facts"]["media_time_us"].as_u64().unwrap());
        true
    });
    let offset = offset.get();
    assert!(offset >= 4_000_000);
    let first = offset as f64 / 1_000_000.0;
    (kill, pull, first)
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_rejoin_missing_position_keeps_advancing() {
    dps_rejoin_without_clock(true);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_rejoin_zero_position_keeps_advancing() {
    dps_rejoin_without_clock(false);
}

fn dps_rejoin_without_clock(missing: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_start(60, missing);
    let (kill, pull, first) = dps_rejoin(&host, &receiver);
    // The second GET starts near +4. After another 24 seconds the old
    // early return in MidwayJoin still handed back that very first frame.
    let joined = Instant::now();
    thread::sleep(Duration::from_secs(24));
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    let point = first + joined.elapsed().as_secs_f64();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, point - 5.0..=point + 1.0);
    let _ = kill.shutdown(std::net::Shutdown::Both);
    let _ = pull.join().unwrap();
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_late_join_same_uri_never_adds_an_offset() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for relative in [Some(true), Some(false), None] {
        let (host, receiver) = dps_start(60, false);
        let (kill, pull, first) = dps_rejoin(&host, &receiver);
        let expected = if let Some(relative) = relative {
            let rel = if relative {
                1
            } else {
                first.round() as u64 + 1
            };
            dps_reading(&host, &receiver, rel);
            rel as f64
        } else {
            // Same URI: the original zero sample is unchanged.
            0.0
        };
        let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
        diagnostic_fixture::fail_accept(&uri);
        assert_playing_loss(&host, expected - 0.01..=expected + 0.01);
        let _ = kill.shutdown(std::net::Shutdown::Both);
        let _ = pull.join().unwrap();
    }
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_late_first_get_playing_loss() {
    dps_late_get(9235, false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_late_first_get_pause_then_kill() {
    dps_late_get(8033, true);
}

fn dps_late_get(wait_ms: u64, pause: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(60);
    host.use_long_media();
    let receiver = Receiver::new();
    {
        let mut r = receiver.state.lock().unwrap();
        r.invalid_live_duration = true;
        r.pull_timeout = Some(Duration::from_secs(60));
    }
    host.connect_mode(receiver.renderer(), "live");
    let old = dps_reading(&host, &receiver, if pause { 0 } else { 4 });
    let plays = count(&receiver, "Play");
    // Reproduce Stop to GET across one delivery retry.
    // Keep the successful SetURI to GET under 3s for starting_alias.
    // Use the 18s keyframe instead of 85.067 / 25.067. The new stream
    // must really start there, so +2 is valid at the first ordinary poll.
    {
        let mut r = receiver.state.lock().unwrap();
        r.stop_reply_delay = Duration::from_millis(2000);
        r.no_pull = true;
        r.fixed_rel_time = Some(2);
    }
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
        "playback_generation":old["playback_generation"]}),
    )
    .unwrap();
    host.wait(|_| count(&receiver, "Play") >= plays + 2);
    receiver.state.lock().unwrap().stop_reply_delay = Duration::ZERO;
    // Two 2s Stops and the 3.5s manual seek retry window.
    thread::sleep(Duration::from_millis(wait_ms - 7500));
    let (kill, pull) = dps_body(&receiver);
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|s| {
        s["cast"]["generation"] != old["cast"]["generation"]
            && trace.report().diagnostics()["cast"]["output"]["last_polls"][0]["receiver_position_s"] == 20.0
    });
    // The poll can arrive after wait took its snapshot. Read the Host
    // position after observing the receiver's sample.
    let active = host.snapshot();
    let report = trace.report();
    let cast = &report.diagnostics()["cast"];
    let output = &cast["output"];
    let elapsed = output["transition"]["first_get_since_stop_ms"]
        .as_u64()
        .unwrap();
    assert!(elapsed >= wait_ms - 50, "{elapsed}ms");
    assert_eq!(output["transition"]["starting_alias"]["state"], "playing");
    let first = cast["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["output"] == output["id"] && e["stage"] == "http.first_byte")
        .expect("successful body write");
    assert_eq!(
        first["facts"]["media_time_us"], 0,
        "late GET after {elapsed}ms skipped the opening GOP"
    );
    assert!((19.0..=21.5).contains(&active["cast"]["position"].as_f64().unwrap()));
    if pause {
        host.command("pause");
        host.wait(|_| {
            trace.report().diagnostics()["cast"]["output"]["last_polls"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["state"] == "paused" && p["receiver_position_s"] == 20.0)
                .count()
                >= 3
        });
    }
    receiver.state.lock().unwrap().offline = true;
    kill.shutdown(std::net::Shutdown::Both).unwrap();
    let _ = pull.join().unwrap();
    if pause {
        host.wait(|_| {
            trace.report().diagnostics()["cast"]["output"]["live_pause"]["fallback"]
                == "reader_closed"
        });
    }
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["position"], 20.0);
    assert_eq!(lost["cast"]["resume"]["is_paused"], pause);
    assert_handback_source(&trace, "receiver");
}

fn dps_pause_kill(missing_early: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // DpsPlayer 5.2.0.2 killed while paused. Translate the
    // 25.067s origin to the fixture's 18s keyframe. The TV stopped at +4
    // while the Host displayed +6.169. Only +4 remains in last_polls.
    // Earlier 0 and +2 are inferred from the TV and Host samples.
    let (host, receiver) = dps_start(60, false);
    let old = dps_reading(&host, &receiver, 1);
    let plays = count(&receiver, "Play");
    // Own this GET so we can close it even while playback sends no bytes.
    {
        let mut r = receiver.state.lock().unwrap();
        r.no_pull = true;
        r.invalid_rel_time = missing_early;
    }
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
            "playback_generation":old["playback_generation"]}),
    )
    .unwrap();
    host.wait(|_| count(&receiver, "Play") > plays);
    let (kill, pull) = dps_body(&receiver);
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    if missing_early {
        host.wait(|s| {
            s["cast"]["generation"] != old["cast"]["generation"]
                && trace.report().diagnostics()["cast"]["output"]["last_polls"]
                    .as_array()
                    .is_some_and(|polls| {
                        polls
                            .iter()
                            .filter(|p| p["position_error"] == "invalid_time")
                            .count()
                            >= 2
                    })
        });
    }
    for rel in [0, 2, 4]
        .into_iter()
        .filter(|rel| !missing_early || *rel == 4)
    {
        {
            let mut r = receiver.state.lock().unwrap();
            r.invalid_rel_time = false;
            r.position = rel;
        }
        host.wait(|s| {
            s["cast"]["generation"] != old["cast"]["generation"]
                && trace.report().diagnostics()["cast"]["output"]["last_polls"]
                    .as_array()
                    .and_then(|polls| polls.last())
                    .is_some_and(|p| {
                        p["state"] == "playing"
                            && p["duration_error"] == "invalid_time"
                            && p["receiver_position_s"] == (18 + rel) as f64
                    })
        });
    }
    let paused = host.command("pause");
    let shown = paused["cast"]["position"].as_f64().unwrap();
    assert!(
        shown > 23.0,
        "Host display {shown} must lead the paused receiver"
    );
    assert_eq!(
        trace.report().diagnostics()["cast"]["output"]["transition"]["starting_alias"]["state"],
        "playing"
    );
    // One immediate paused observation and ten more (9628..29867ms).
    for n in [1, 6, 11] {
        host.wait(|s| {
            assert_eq!(s["cast"]["position"], shown);
            trace.report().diagnostics()["cast"]["output"]["last_polls"]
                .as_array()
                .is_some_and(|polls| {
                    polls
                        .iter()
                        .rev()
                        .take_while(|p| {
                            p["state"] == "paused"
                                && p["receiver_position_s"] == 22.0
                                && p["duration_error"] == "invalid_time"
                        })
                        .count()
                        >= n
                })
        });
    }
    receiver.state.lock().unwrap().offline = true;
    kill.shutdown(std::net::Shutdown::Both).unwrap();
    let _ = pull.join().unwrap(); // EOF or connection reset on shutdown
    host.wait(|s| {
        assert_eq!(s["cast"]["position"], shown);
        trace.report().diagnostics()["cast"]["output"]["live_pause"]["fallback"] == "reader_closed"
    });
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(
        trace.last_end().unwrap().end_mechanism,
        Some("receiver_silent")
    );
    assert_eq!(lost["cast"]["error_code"], "cast_receiver_unreachable");
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    assert_eq!(lost["player_control_command"]["play_intent"], false);
    let point = lost["cast"]["resume"]["position"].as_f64().unwrap();
    if missing_early {
        assert_eq!(point, shown);
        assert_handback_source(&trace, "host");
    } else {
        let recorded = 25.067 + (point - 18.0);
        assert!(
            (recorded - 29.067).abs() < 0.001,
            "resume {point} (recorded timeline {recorded}), Host {shown}"
        );
        assert_handback_source(&trace, "receiver");
    }
}

// Let the paused HTTP request time out while the receiver can still
// answer control requests. The retired stream's last trusted position
// (+12) must never override a later target or the next generation.
fn dps_retired_pause() -> (Host, Receiver, Value) {
    let host = Host::with_duration(60);
    host.use_long_media();
    let receiver = Receiver::new();
    {
        let mut r = receiver.state.lock().unwrap();
        r.invalid_live_duration = true;
        r.pull_timeout = Some(Duration::from_secs(12));
    }
    host.connect(receiver.renderer());
    host.wait(|s| s["cast"]["receiver_state"] == "playing");
    dps_reading(&host, &receiver, 10);
    dps_reading(&host, &receiver, 12);
    let paused = host.command("pause");
    assert_eq!(paused["cast"]["is_paused"], true);
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|_| {
        trace.report().diagnostics()["cast"]["output"]["live_pause"]["fallback"] == "reader_closed"
    });
    {
        let mut r = receiver.state.lock().unwrap();
        r.pull_timeout = Some(Duration::from_secs(60));
        r.fixed_rel_time = Some(1);
    }
    (host, receiver, paused)
}

fn dps_loss_after_new_generation(action: &str) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, old) = dps_retired_pause();
    let active = host.command(action);
    assert_ne!(active["cast"]["generation"], old["cast"]["generation"]);
    assert_eq!(
        active["current_item"]["id"] != old["current_item"]["id"],
        action == "next"
    );
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|_| {
        trace.report().diagnostics()["cast"]["output"]["last_polls"]
            .as_array()
            .and_then(|p| p.last())
            .is_some_and(|p| p["receiver_position_s"].is_number())
    });
    let report = trace.report();
    let point = report.diagnostics()["cast"]["output"]["last_polls"][0]["receiver_position_s"]
        .as_f64()
        .unwrap();
    assert_ne!(point, 12.0);
    assert_eq!(host.command("pause")["cast"]["is_paused"], true);
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["position"], point);
    assert_eq!(
        lost["cast"]["resume"]["item_id"],
        active["current_item"]["id"]
    );
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_retired_pause_cannot_override_rebuilt_stream() {
    dps_loss_after_new_generation("play");
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_retired_pause_cannot_override_next_song() {
    dps_loss_after_new_generation("next");
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_retired_pause_cannot_override_seek() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, old) = dps_retired_pause();
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":16,
        "playback_generation":old["playback_generation"]}),
    )
    .unwrap();
    host.wait(|s| s["cast"]["busy"] == false && s["cast"]["position"] == 16.0);
    receiver.state.lock().unwrap().offline = true;
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["position"], 16.0);
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    assert_eq!(lost["player_control_command"]["play_intent"], false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_pause_then_hang() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // DpsPlayer 5.2.0.2, relative to the stream's 25.067s origin.
    // The fixture starts at 0. The TV paused at +4 (Host +6.095).
    let (host, receiver) = dps_start(60, false);
    for second in [0, 2, 4] {
        dps_reading(&host, &receiver, second);
    }
    let paused = host.command("pause");
    assert_eq!(paused["cast"]["is_paused"], true);
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|_| {
        trace.report().diagnostics()["cast"]["output"]["last_polls"]
            .as_array()
            .is_some_and(|polls| {
                polls
                    .iter()
                    .rev()
                    .take_while(|p| p["state"] == "paused" && p["receiver_position_s"] == 4.0)
                    .count()
                    >= 3
            })
    });
    let shown = host.snapshot()["cast"]["position"].as_f64().unwrap();
    assert_eq!(paused["cast"]["position"], shown);
    assert!((shown - 4.0).abs() > 0.1);
    receiver.state.lock().unwrap().hang_on = Some("GetTransportInfo");
    let recovering = host.wait(|s| s["cast"]["phase"] == "recovering");
    assert_eq!(recovering["cast"]["position"], shown);
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    assert_eq!(lost["player_control_command"]["play_intent"], false);
    assert_eq!(lost["cast"]["resume"]["position"], 4.0);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_remote_resume_loss_uses_receiver_clock() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_start(60, false);
    dps_reading(&host, &receiver, 21);
    dps_reading(&host, &receiver, 23);
    let generation = host.snapshot()["cast"]["generation"].clone();
    receiver.state.lock().unwrap().state = "PAUSED_PLAYBACK";
    host.wait(|s| s["cast"]["is_paused"] == true);
    receiver.state.lock().unwrap().state = "PLAYING";
    host.wait(|s| s["cast"]["is_paused"] == false);
    dps_reading(&host, &receiver, 25);
    dps_reading(&host, &receiver, 27);
    // DpsPlayer can keep playing several seconds ahead of the Host display
    // after a remote resume. Only handback may follow the recovered clock.
    let resumed = host.snapshot();
    assert_eq!(resumed["cast"]["generation"], generation);
    assert!(resumed["cast"]["position"].as_f64().unwrap() < 24.0);
    {
        let mut r = receiver.state.lock().unwrap();
        r.offline = true;
        r.cut_pull = true;
    }
    assert_playing_loss(&host, 27.0..=27.0);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_paused_seek_supersedes_receiver_position() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    let paused = host.command("pause");
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
            "playback_generation":paused["playback_generation"]}),
    )
    .unwrap();
    host.wait(|s| s["cast"]["position"] == 18.0 && s["cast"]["busy"] == false);
    diagnostic_fixture::fail_accept(&uri);
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(lost["cast"]["resume"]["position"], 18.0);
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    assert_eq!(lost["player_control_command"]["play_intent"], false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_single_position_uses_alias_playing_time() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_start(60, false);
    let old = dps_reading(&host, &receiver, 0);
    receiver.state.lock().unwrap().fixed_rel_time = Some(2);
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
            "playback_generation":old["playback_generation"]}),
    )
    .unwrap();
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|s| {
        s["cast"]["generation"] != old["cast"]["generation"]
            && trace.report().diagnostics()["cast"]["output"]["last_polls"]
                .as_array()
                .and_then(|p| p.last())
                .is_some_and(|p| p["receiver_position_s"] == 20.0)
    });
    let report = trace.report();
    let output = &report.diagnostics()["cast"]["output"];
    let transition = &output["transition"];
    let early = &transition["starting_alias"];
    assert_eq!(early["state"], "playing");
    assert!(
        early["since_stop_ms"].as_u64().unwrap()
            >= transition["first_get_since_stop_ms"].as_u64().unwrap()
    );
    assert_eq!(output["last_polls"].as_array().unwrap().len(), 1);
    // +2 would be too high if timing started at the first ordinary poll.
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, 20.0..=20.0);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_transitioning_accepts_two_advancing_positions() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_start(60, false);
    let old = dps_reading(&host, &receiver, 0);
    {
        let mut r = receiver.state.lock().unwrap();
        r.transitioning_for = Some(Duration::from_secs(60));
        r.fixed_rel_time = Some(1);
    }
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
            "playback_generation":old["playback_generation"]}),
    )
    .unwrap();
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    for rel in [1, 3] {
        // SetAVTransportURI seeds +1. Subsequent polls read position.
        if rel == 3 {
            receiver.state.lock().unwrap().position = rel;
        }
        host.wait(|s| {
            s["cast"]["generation"] != old["cast"]["generation"]
                && s["cast"]["receiver_state"] == "transitioning"
                && trace.report().diagnostics()["cast"]["output"]["last_polls"]
                    .as_array()
                    .and_then(|p| p.last())
                    .is_some_and(|p| p["receiver_position_s"] == (18 + rel) as f64)
        });
    }
    let report = trace.report();
    let output = &report.diagnostics()["cast"]["output"];
    assert_eq!(
        output["transition"]["starting_alias"]["state"],
        "transitioning"
    );
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, 21.0..=21.0);
}

fn dps_stale_seek(old: u64, baseline: bool) -> (Host, Receiver, Value) {
    let (host, receiver) = dps_start(43, baseline);
    for second in 1..=if old == 25 { 4 } else { 7 } {
        receiver.state.lock().unwrap().position = second;
        thread::sleep(Duration::from_secs(1));
    }
    let before = host.snapshot();
    receiver.state.lock().unwrap().fixed_rel_time = Some(old);
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":18,
            "playback_generation":before["playback_generation"]}),
    )
    .unwrap();
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let shown = host.wait(|s| {
        s["cast"]["generation"] != before["cast"]["generation"]
            && s["media_output"]["status"] == "streaming"
            && trace.report().diagnostics()["cast"]["output"]["last_polls"]
                .as_array()
                .and_then(|polls| polls.last())
                .is_some_and(|p| {
                    if baseline {
                        p["position_error"] == "invalid_time"
                    } else {
                        p["receiver_position_s"] == (18 + old) as f64
                    }
                })
    });
    assert!((18.0..=21.0).contains(&shown["cast"]["position"].as_f64().unwrap()));
    (host, receiver, shown)
}

fn dps_tail_decision(baseline: bool) -> (f64, Value) {
    // A stale 25s plus the new 18s origin is exactly the 43s song end.
    let (host, receiver, shown) = dps_stale_seek(25, baseline);
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let report = trace.report();
    let output = &report.diagnostics()["cast"]["output"];
    let poll = output["last_polls"].as_array().unwrap().last().unwrap();
    assert!(poll["end_duration_source"].is_null());
    assert!(poll["position_advanced"].is_null());
    {
        let mut r = receiver.state.lock().unwrap();
        r.state = "STOPPED";
        r.position = 0;
    }
    let stopped = host.wait(|s| {
        assert_eq!(s["current_item"]["id"], "song-one");
        assert_eq!(s["playback_generation"], shown["playback_generation"]);
        s["cast"]["error_code"] == "cast_transport_stopped"
    });
    let report = trace.report();
    let output = &report.diagnostics()["cast"]["output"];
    let check = output["end_attempts"].as_array().unwrap().last().unwrap();
    assert_eq!(check["accepted"], false);
    assert_eq!(check["frozen_samples"], 0);
    (
        shown["cast"]["position"].as_f64().unwrap(),
        json!([
            check["rejection"],
            check["frozen_samples"],
            stopped["current_item"]["id"]
        ]),
    )
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_stale_seek_tail_stop_cannot_advance() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    dps_tail_decision(false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_salvaged_clock_matches_invalid_time_host_decisions() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (old_position, old_decision) = dps_tail_decision(true);
    let (position, decision) = dps_tail_decision(false);
    // Separate HTTP connections can open a fraction of a second apart.
    assert!(
        (position - old_position).abs() <= 1.0,
        "{position} vs {old_position}"
    );
    assert_eq!(decision, old_decision);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_stale_seek_pause_and_loss_keep_new_origin() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver, _) = dps_stale_seek(7, false);
    let paused = host.command("pause");
    assert!((18.0..=21.0).contains(&paused["cast"]["position"].as_f64().unwrap()));
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    let lost = host.wait(|s| s["cast"]["auto_reconnect"]["attempt"] == 1);
    assert_eq!(
        lost["cast"]["resume"]["position"],
        paused["cast"]["position"]
    );
    assert_eq!(lost["cast"]["resume"]["is_paused"], true);
    assert_eq!(lost["player_control_command"]["play_intent"], false);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_missing_position_during_playback_uses_transport_reply() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_start(60, false);
    // Keep playing for eight seconds while position requests hang. The
    // second PLAYING is followed by disconnection during its paired read.
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    for second in 1..=8 {
        receiver.state.lock().unwrap().position = second;
        thread::sleep(Duration::from_secs(1));
    }
    let reads = count(&receiver, "GetPositionInfo");
    receiver.state.lock().unwrap().hang_on = Some("GetPositionInfo");
    thread::sleep(Duration::from_secs(8));
    assert!(count(&receiver, "GetPositionInfo") >= reads + 2);
    {
        let mut r = receiver.state.lock().unwrap();
        r.offline = true;
        r.cut_pull = true;
    }
    assert_playing_loss(&host, 11.0..=17.0);
    assert_handback_source(&trace, "estimate");
}

fn dps_replacement_loss(seek: Option<u64>) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    // All three targets are exact keyframes in the long fixture.
    let before = dps_reading(&host, &receiver, 14);
    // DpsPlayer reported the old 7s before resetting to zero on a live
    // seek. Simulate that race with no TrackURI to identify the old stream.
    receiver.state.lock().unwrap().fixed_rel_time = Some(7);
    let origin = if let Some(target) = seek {
        host.post(
            "/api/cast/command",
            json!({"action":"seek-absolute", "target_seconds":target,
                "playback_generation":before["playback_generation"]}),
        )
        .unwrap();
        target as f64
    } else {
        let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
        diagnostic_fixture::fail_accept(&uri);
        assert_playing_loss(&host, 14.0..=14.0);
        14.0
    };
    host.wait(|s| {
        s["cast"]["generation"] != before["cast"]["generation"]
            && s["cast"]["auto_reconnect"].is_null()
            && s["media_output"]["status"] == "streaming"
    });
    // A reconnect creates a new trace. Check the raw observation so a
    // missing poll cannot accidentally satisfy the handback assertion.
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    host.wait(|_| {
        trace.report().diagnostics()["cast"]["output"]["last_polls"]
            .as_array()
            .is_some_and(|polls| {
                polls
                    .iter()
                    .any(|p| p["receiver_position_s"] == origin + 7.0)
            })
    });
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, origin..=origin);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_seek_loss_ignores_previous_stream_time() {
    dps_replacement_loss(Some(18));
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_backward_seek_ignores_previous_stream_time() {
    dps_replacement_loss(Some(6));
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_reconnect_ignores_previous_stream_time() {
    dps_replacement_loss(None);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_seek_loss() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    lose_live_after_seek_before_poll(&host, &receiver, 20.0);
}

#[test]
#[ignore = "real live delivery and DpsPlayer SOAP fixture"]
fn live_dps_closed_window_keeps_last_position() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = dps_live();
    // Closing the window leaves SOAP reporting PLAYING at the same second.
    let reads = count(&receiver, "GetPositionInfo");
    receiver.state.lock().unwrap().cut_pull = true;
    host.wait(|s| {
        assert_eq!(s["current_item"]["id"], "song-one");
        count(&receiver, "GetPositionInfo") >= reads + 2
    });
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, 13.0..=13.0);
}

#[test]
#[ignore = "real live delivery after a seek with no monitor reply"]
fn live_loss_before_first_poll_after_seek_uses_new_origin() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.use_long_media();
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    lose_live_after_seek_before_poll(&host, &receiver, 18.0);
}

#[test]
#[ignore = "real live delivery and receiver silence through the recovery window"]
fn live_silent_receiver_after_seek_hands_back_at_new_origin() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.use_long_media();
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    seek_live_without_monitor_reply(&host, &receiver, 18.0);
    // Keep the media listener up and accept SOAP requests without answering.
    receiver.state.lock().unwrap().hang = true;
    assert_playing_loss(&host, 18.0..=18.0);
    assert_eq!(
        trace.last_end().unwrap().end_mechanism,
        Some("receiver_silent")
    );
}

fn seek_live_without_monitor_reply(host: &Host, receiver: &Receiver, target: f64) -> String {
    let before = host.snapshot();
    // Let the new Play and HTTP reader start, but withhold every monitor reply.
    let old_uri = {
        let mut r = receiver.state.lock().unwrap();
        r.hang_on = Some("GetTransportInfo");
        r.uri.clone().unwrap()
    };
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute", "target_seconds":target,
            "playback_generation":before["playback_generation"]}),
    )
    .unwrap();
    host.wait(|s| {
        s["cast"]["generation"] != before["cast"]["generation"]
            && s["media_output"]["status"] == "streaming"
    });
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    assert_ne!(uri, old_uri);
    uri
}

fn lose_live_after_seek_before_poll(host: &Host, receiver: &Receiver, target: f64) {
    let uri = seek_live_without_monitor_reply(host, receiver, target);
    // Model a display ahead of the exact keyframe without racing a timeout.
    // Only a receiver observation could move the handback past the origin.
    with_app(|app| {
        let cast = &mut app.native().cast;
        assert!(cast.handback_position.is_none());
        cast.position = target + 3.0;
        diagnostic_fixture::fail_accept(&uri);
        Ok(())
    })
    .unwrap();
    assert_playing_loss(host, target..=target);
}

#[test]
#[ignore = "real file delivery after the receiver stops reporting RelTime"]
fn file_loss_uses_last_receiver_position_after_clock_disappears() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(60);
    host.use_long_media();
    let receiver = Receiver::new();
    host.connect_file(receiver.renderer());
    receiver.state.lock().unwrap().position = 12;
    host.wait(|s| s["cast"]["position"] == 12.0);
    let uri = {
        let mut r = receiver.state.lock().unwrap();
        r.no_position = true;
        r.uri.clone().unwrap()
    };
    // One more PLAYING reply at the two-second poll interval confirms
    // about 14s. Neither the old 12s sample nor a second interval counts.
    host.wait(|s| s["cast"]["position"].as_f64().is_some_and(|p| p > 13.0));
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, 13.5..=14.75);
}

#[derive(Clone, Copy, PartialEq)]
enum MonitorLoss {
    PositionTimeoutListenerClosed,
    PositionTimeoutReceiverOffline,
    UnsupportedListenerClosed,
    UnsupportedReceiverOffline,
}

fn loss_with_limited_monitoring(file: bool, loss: MonitorLoss) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(60);
    host.use_long_media();
    let receiver = Receiver::new();
    {
        let mut r = receiver.state.lock().unwrap();
        r.pull_timeout = Some(Duration::from_secs(60));
        if matches!(
            loss,
            MonitorLoss::PositionTimeoutListenerClosed
                | MonitorLoss::PositionTimeoutReceiverOffline
        ) {
            r.hang_on = Some("GetPositionInfo");
        } else {
            r.unsupported = true;
        }
    }
    if file {
        host.connect_file(receiver.renderer());
    } else {
        host.connect(receiver.renderer());
    }
    // Measure playback from the receiver's Play, independently of the Host
    // display and HTTP buffering.
    let played_at = receiver.state.lock().unwrap().played_at.unwrap();
    let shown = host.wait(|_| played_at.elapsed() >= Duration::from_secs(12));
    if loss == MonitorLoss::PositionTimeoutReceiverOffline {
        // Cut the connection just after PLAYING, while its paired read is
        // hanging. The entire remaining timeout must not count as playback.
        let reads = count(&receiver, "GetPositionInfo");
        host.wait(|_| count(&receiver, "GetPositionInfo") > reads);
    }
    let at_loss = {
        let mut r = receiver.state.lock().unwrap();
        let at_loss = played_at.elapsed().as_secs_f64();
        if matches!(
            loss,
            MonitorLoss::UnsupportedReceiverOffline | MonitorLoss::PositionTimeoutReceiverOffline
        ) {
            r.offline = true;
            r.cut_pull = true;
        } else {
            diagnostic_fixture::fail_accept(r.uri.as_ref().unwrap());
        }
        at_loss
    };
    assert_eq!(
        shown["cast"]["effective_mode"],
        if file { "file" } else { "live" }
    );
    // Even a local listener failure can fall between unsupported probes.
    // Keep the last reply in both cases: replay at most one backoff (8s)
    // or one hanging poll (4s), plus 1s. Never skip more than 1s.
    let repeat = match loss {
        MonitorLoss::UnsupportedListenerClosed | MonitorLoss::UnsupportedReceiverOffline => 9.0,
        MonitorLoss::PositionTimeoutListenerClosed
        | MonitorLoss::PositionTimeoutReceiverOffline => 5.0,
    };
    assert_playing_loss(&host, at_loss - repeat..=at_loss + 1.0);
}

#[test]
#[ignore = "real file delivery with unanswered position reads"]
fn file_loss_during_position_timeout_keeps_playing_reply() {
    loss_with_limited_monitoring(true, MonitorLoss::PositionTimeoutListenerClosed);
}

#[test]
#[ignore = "real live delivery with unanswered position reads"]
fn live_loss_during_position_timeout_keeps_playing_reply() {
    loss_with_limited_monitoring(false, MonitorLoss::PositionTimeoutListenerClosed);
}

#[test]
#[ignore = "real file delivery with unanswered position reads and receiver offline"]
fn file_loss_during_position_timeout_receiver_offline() {
    loss_with_limited_monitoring(true, MonitorLoss::PositionTimeoutReceiverOffline);
}

#[test]
#[ignore = "real live delivery with unanswered position reads and receiver offline"]
fn live_loss_during_position_timeout_receiver_offline() {
    loss_with_limited_monitoring(false, MonitorLoss::PositionTimeoutReceiverOffline);
}

#[test]
#[ignore = "real file delivery with unsupported monitor actions"]
fn file_loss_during_monitor_backoff_keeps_last_reply() {
    loss_with_limited_monitoring(true, MonitorLoss::UnsupportedListenerClosed);
}

#[test]
#[ignore = "real live delivery with unsupported monitor actions"]
fn live_loss_during_monitor_backoff_keeps_last_reply() {
    loss_with_limited_monitoring(false, MonitorLoss::UnsupportedListenerClosed);
}

#[test]
#[ignore = "real file delivery with unsupported monitors and receiver offline"]
fn file_loss_during_monitor_backoff_receiver_offline() {
    loss_with_limited_monitoring(true, MonitorLoss::UnsupportedReceiverOffline);
}

#[test]
#[ignore = "real live delivery with unsupported monitors and receiver offline"]
fn live_loss_during_monitor_backoff_receiver_offline() {
    loss_with_limited_monitoring(false, MonitorLoss::UnsupportedReceiverOffline);
}

fn file_loss_after_seek(expected: f64, seek: impl FnOnce(&Host, &Receiver)) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(60);
    host.use_long_media();
    let receiver = Receiver::new();
    host.connect_file(receiver.renderer());
    receiver.state.lock().unwrap().position = 12;
    host.wait(|s| s["cast"]["position"] == 12.0);
    seek(&host, &receiver);
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    diagnostic_fixture::fail_accept(&uri);
    assert_playing_loss(&host, expected..=expected);
}

#[test]
#[ignore = "real file delivery after a remote seek while paused"]
fn file_loss_after_play_keeps_remote_paused_seek() {
    file_loss_after_seek(40.0, |host, receiver| {
        assert_eq!(host.command("pause")["cast"]["is_paused"], true);
        receiver.state.lock().unwrap().position = 40;
        host.wait(|s| s["cast"]["position"] == 40.0);
        receiver.state.lock().unwrap().hang_on = Some("GetTransportInfo");
        assert_eq!(host.command("play")["cast"]["is_paused"], false);
    });
}

#[test]
#[ignore = "real file delivery after an accepted seek"]
fn file_loss_after_seek_before_poll_keeps_target() {
    file_loss_after_seek(20.0, |host, receiver| {
        receiver.state.lock().unwrap().hang_on = Some("GetTransportInfo");
        host.post(
            "/api/cast/command",
            json!({"action":"seek-absolute","target_seconds":20,
                "playback_generation":host.snapshot()["playback_generation"]}),
        )
        .unwrap();
        host.wait(|s| s["cast"]["position"] == 20.0 && s["cast"]["busy"] == false);
    });
}

#[test]
#[ignore = "real endpoint loss with a reserved Seek handback"]
fn file_loss_during_seek_check_preserves_original_handback() {
    file_loss_after_seek(12.0, |host, receiver| {
        // Inject the reservation while an output still exists so the
        // failure path sees both a saved point and a competing observation.
        with_app(|app| {
            worker::begin_seek_check(&mut app.native().cast, 0.0);
            Ok(())
        })
        .unwrap();
        receiver.state.lock().unwrap().position = 3;
        host.wait(|s| s["cast"]["position"] == 3.0);
    });
}

fn clockless_loss(file: bool, receiver_offline: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(60);
    host.use_long_media();
    let receiver = Receiver::new();
    {
        let mut r = receiver.state.lock().unwrap();
        r.no_position = true;
        r.pull_timeout = Some(Duration::from_secs(60));
    }
    if file {
        host.connect_file(receiver.renderer());
    } else {
        host.connect(receiver.renderer());
    }
    // Poll at startup and every two seconds. HTTP alone can move the
    // live display, so wait for the seventh reply as well as the clock.
    let shown = host.wait(|s| {
        s["cast"]["position"].as_f64().is_some_and(|p| p >= 12.0)
            && receiver
                .state
                .lock()
                .unwrap()
                .completed
                .iter()
                .filter(|a| *a == "GetPositionInfo")
                .count()
                >= 7
    });
    assert_eq!(
        shown["cast"]["effective_mode"],
        if file { "file" } else { "live" }
    );
    if receiver_offline {
        let mut r = receiver.state.lock().unwrap();
        r.offline = true;
        r.cut_pull = true;
    } else {
        let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
        diagnostic_fixture::fail_accept(&uri);
    }
    assert_playing_loss(&host, 11.5..=13.0);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn clockless_file_loss_keeps_playing_progress() {
    clockless_loss(true, false);
}

#[test]
#[ignore = "real cast companion and loopback listener"]
fn clockless_live_loss_keeps_playing_progress() {
    clockless_loss(false, false);
}

#[test]
#[ignore = "real live delivery with both SOAP and HTTP lost"]
fn clockless_live_receiver_offline_keeps_playing_progress() {
    clockless_loss(false, true);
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
#[ignore = "real cast companion and loopback receiver"]
fn a_receiver_that_refuses_files_keeps_its_connection() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().reject_files = true;
    host.connect(receiver.renderer());
    streaming(&host, &receiver, 0.0);
    preference(&host, "mode", "file");
    let refused = host.wait(|s| s["cast"]["error_code"] == "cast_retry_live");
    assert_eq!(refused["cast"]["connected"], true);
    assert_eq!(refused["media_output"]["last_error"], "cast_retry_live");
    assert_eq!(refused["media_output"]["target"], "local");
    // As the message says: choose live and try again, without a new connection.
    preference(&host, "mode", "live");
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    host.wait(|s| s["media_output"]["status"] == "streaming");
    assert!(host.snapshot()["cast"]["error_code"].is_null());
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
