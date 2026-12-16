//! Loss of the Host listener, independently of SOAP and receiver health.
use super::*;
use crate::dlna::cast_http::diagnostic_fixture;

fn count(receiver: &Receiver, action: &str) -> usize {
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

fn lose_endpoint(paused: bool, file: bool, output_off: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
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
    assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
    if paused {
        paused_session(&host, &receiver, point);
        host.command("play");
    }
    let recovered = streaming(&host, &receiver, point);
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
fn output_reenabled_after_listener_closed_rebinds() {
    lose_endpoint(false, false, true);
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
