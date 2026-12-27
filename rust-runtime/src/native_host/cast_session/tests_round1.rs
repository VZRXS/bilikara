// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; file/live delivery and receiver clock"]
fn tail_eof_advances_once_and_preserves_transition_evidence() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for scenario in [
        "frozen",
        "live_frozen",
        "stopped",
        "reset",
        "freeze_then_stop",
    ] {
        let host = Host::new();
        let receiver = Receiver::new();
        let frozen = matches!(scenario, "frozen" | "live_frozen");
        if scenario == "live_frozen" {
            host.connect(receiver.renderer());
        } else {
            host.connect_file(receiver.renderer());
        }
        let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
        // The fixture reports RelTime zero. Live starts at its actual first keyframe,
        // while a T3 file uses the receiver timeline directly.
        let before = host.wait(|s| {
            s["cast"]["receiver_state"] == "playing"
                && trace.report().diagnostics()["cast"]["output"]["last_polls"][0]["state"]
                    == "playing"
        });
        let origin = if scenario == "live_frozen" {
            trace.report().diagnostics()["cast"]["output"]["last_polls"][0]["receiver_position_s"]
                .as_f64()
                .unwrap()
        } else {
            0.0
        };
        assert_eq!(before["cast"]["duration"], 120.0 + origin);
        let marked = host.post("/api/cast/mark-problem", json!({})).unwrap();
        assert!(
            host.post(
                "/api/cast/mark-problem",
                json!({"url":"https://private.test/?token=secret"})
            )
            .is_err()
        );
        {
            let mut s = receiver.state.lock().unwrap();
            s.position = 115;
            if scenario == "stopped" {
                s.state = "STOPPED";
            }
        }
        if matches!(scenario, "reset" | "freeze_then_stop") {
            let count = if scenario == "reset" { 1 } else { 3 };
            host.wait(|s| {
                assert_eq!(s["current_item"]["id"], "song-one");
                trace.report().diagnostics()["cast"]["output"]["end_attempts"]
                    .as_array()
                    .unwrap()
                    .len()
                    >= count
            });
            let mut s = receiver.state.lock().unwrap();
            s.position = 0;
            s.state = if scenario == "reset" {
                "NO_MEDIA_PRESENT"
            } else {
                "STOPPED"
            };
        }
        let next = host.wait(|s| {
            assert_ne!(s["cast"]["phase"], "recovering", "{scenario}");
            assert_eq!(s["cast"]["connected"], true);
            s["current_item"]["id"] == "song-two"
                && s["cast"]["phase"] == "active"
                && s["cast"]["receiver_state"] == "playing"
        });
        assert_eq!(
            next["playback_generation"],
            before["playback_generation"].as_u64().unwrap() + 1
        );
        assert!(next["queue_version"].is_string());
        assert_ne!(next["queue_version"], before["queue_version"]);
        let remaining = with_app(|app| Ok(app.native_core_snapshot()?.playlist)).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "song-three");
        let history = with_app(|app| Ok(app.native_core_snapshot()?.session_played)).unwrap();
        assert_eq!(
            history.iter().filter(|h| h.item_id == "song-one").count(),
            1
        );
        let report = trace.report();
        let cast = &report.diagnostics()["cast"];
        let first = &cast["recent_outputs"][0];
        assert_eq!(first["id"], marked["output"]);
        assert_eq!(
            first["mode"],
            if scenario == "live_frozen" {
                "live"
            } else {
                "file"
            }
        );
        assert_eq!(first["entered_by"], "initial");
        assert_eq!(first["ended_by"], "natural_eof");
        assert!(first["preparation_ms"].is_u64());
        assert!(first["eof_gap"]["stop_ms"].is_u64());
        assert!(
            first["eof_gap"]["set_uri_ms"].as_u64().unwrap()
                >= first["eof_gap"]["stop_ms"].as_u64().unwrap()
        );
        assert!(first["eof_gap"]["states"][0]["since_eof_ms"].is_u64());
        let checks = first["end_attempts"].as_array().unwrap();
        let accepted = checks.last().unwrap();
        assert_eq!(checks.iter().filter(|c| c["accepted"] == true).count(), 1);
        assert_eq!(accepted["attempt"], checks.len());
        assert_eq!(accepted["effective_position_s"], 115.0 + origin);
        assert_eq!(accepted["effective_duration_s"], 120.0);
        assert_eq!(accepted["delivery_complete"], true);
        assert_eq!(
            accepted["grace"][0],
            if frozen {
                "frozen_position"
            } else {
                "tail_stop"
            }
        );
        if frozen {
            assert_eq!(checks[0]["rejection"], "freeze_pending");
            assert!(accepted["frozen_samples"].as_u64().unwrap() >= 4);
        }
        assert_eq!(
            first["last_polls"].as_array().unwrap().last().unwrap()["state"],
            accepted["poll"]["state"]
        );
        assert_eq!(cast["output"]["entered_by"], "auto_advance");
        assert!(cast["output"]["prefetch_hit"].is_boolean());
        let mark = &cast["session_evidence"]["problem_marks"][0];
        assert!(mark["at_ms"].is_u64());
        assert_eq!(mark["output"], first["id"]);
        assert_eq!(mark["playback_generation"], before["playback_generation"]);
        for secret in ["http://", "https://", "?token=", "fixture-host", "song-one"] {
            assert!(!cast.to_string().contains(secret), "{secret}");
        }
    }
}

#[test]
fn confirmed_eof_consumes_each_generation_once_and_retains_empty_room() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    with_app(|app| {
        let input = app.current_program()?;
        let s = &mut app.native().cast;
        s.phase = Phase::Active;
        s.connected = true;
        s.owns_playback = true;
        s.output_enabled = true;
        s.operation = 4;
        s.playback_generation = input.playback_generation;
        Ok(())
    })
    .unwrap();
    for (before, after) in [
        ("song-one", Some("song-two")),
        ("song-two", Some("song-three")),
        ("song-three", None),
    ] {
        let snap = host.snapshot();
        assert_eq!(snap["current_item"]["id"], before);
        let generation = snap["playback_generation"].as_u64().unwrap();
        with_app(|app| {
            app.native().cast.position = 118.0;
            app.native().cast.duration = 120.0;
            app.native_cast_observation(4, generation)?;
            app.native().cast.control = Some(Control::Next);
            Ok(())
        })
        .unwrap();
        assert!(!worker::finish_song(4, generation).unwrap());
        assert_eq!(host.snapshot()["current_item"]["id"], before);
        with_app(|app| {
            app.native().cast.control = None;
            Ok(())
        })
        .unwrap();
        assert!(!worker::finish_song(3, generation).unwrap());
        let earliest_end = now();
        assert!(worker::finish_song(4, generation).unwrap());
        assert!(!worker::finish_song(4, generation).unwrap());
        let history = with_app(|app| Ok(app.native_core_snapshot()?.session_played)).unwrap();
        let entries: Vec<_> = history
            .iter()
            .filter(|entry| entry.item_id == before)
            .collect();
        assert_eq!(entries.len(), 1);
        let ended_at = entries[0].ended_at.unwrap();
        assert!(ended_at >= earliest_end && ended_at <= now());
        let snap = host.snapshot();
        assert_eq!(snap["current_item"]["id"].as_str(), after);
        assert_eq!(snap["playback_generation"], generation + 1);
        assert_eq!(snap["cast"]["phase"], "active");
        assert_eq!(snap["cast"]["receiver_state"], "stopped");
        assert_eq!(snap["cast"]["connected"], true);
        assert_eq!(snap["cast"]["owns_playback"], after.is_some());
        if after.is_some() {
            let rejected = host
                .post(
                    "/api/cast/command",
                    json!({"action":"pause", "playback_generation":generation+1}),
                )
                .unwrap_err();
            assert_eq!(rejected.code, "cast_busy");
        }
        assert_eq!(snap["cast"]["position"], 0.0);
        assert_eq!(snap["media_output"]["status"], "waiting");
        assert_eq!(snap["media_output"]["last_error"], Value::Null);
        assert_eq!(snap["media_output"]["failure"], Value::Null);
    }
}

pub(super) fn start_local_playback(host: &Host) {
    let s = host.snapshot();
    assert_eq!(
        host.post(
            "/api/player/claim-program",
            json!({
                "playback_generation":s["playback_generation"],
                "item_incarnation_id":s["current_item"]["item_incarnation_id"],
                "artifact_set_id":s["current_item"]["artifact_set_id"]
            })
        )
        .unwrap()["claimed"],
        true
    );
    host.post(
        "/api/player/status",
        json!({
            "playback_generation":s["playback_generation"],"item_id":s["current_item"]["id"],
            "status_sequence":1,"observed_phase":"playing","is_paused":false,
            "current_time":3.0,"duration":120.0
        }),
    )
    .unwrap();
    assert_eq!(host.snapshot()["player_status"]["is_paused"], false);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real Pure K live seek with late GET"]
fn manual_live_seek_grace_preserves_the_reader_and_retries_without_one() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    start_local_playback(&host);
    let receiver = Receiver::new();
    let key = discover(&host, &receiver);
    mode(&host, &key, "live");
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    let streaming = |s: &Value| {
        s["media_output"]["status"] == "streaming"
            && s["media_output"]["delivery_mode"] == "live"
            && s["cast"]["busy"] == false
    };
    let mut snap = host.wait(streaming);
    for (target, attempts) in [(9, 1), (4, 2)] {
        let (uri, start) = {
            let mut state = receiver.state.lock().unwrap();
            if attempts == 1 {
                state.next_pull_delay = Duration::from_millis(3120);
            } else {
                state.skip_pulls = 1;
            }
            (state.uri.clone(), state.actions.len())
        };
        let generation = snap["cast"]["generation"].clone();
        host.post(
            "/api/cast/command",
            json!({"action":"seek-absolute","target_seconds":target,
            "playback_generation":snap["playback_generation"]}),
        )
        .unwrap();
        snap = host.wait(|s| streaming(s) && s["cast"]["generation"] != generation);
        let state = receiver.state.lock().unwrap();
        assert_ne!(state.uri, uri);
        let actions = &state.actions[start..];
        for name in ["Stop", "SetAVTransportURI", "Play"] {
            assert_eq!(
                actions.iter().filter(|a| a.as_str() == name).count(),
                attempts,
                "{actions:?}"
            );
        }
    }
}

#[test]
fn manual_gated_description_preserves_local_playback_and_reports_authorization() {
    use crate::dlna::test_support::{DPSPLAYER_UNPAIRED_204, Fixture, Reply};

    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    start_local_playback(&host);
    let before = host.snapshot();
    let receiver = Fixture::start(vec![Reply::verbatim(204, DPSPLAYER_UNPAIRED_204)]);
    host.post(
        "/api/purek/prepare",
        json!({"url":format!("http://{}/description.xml", receiver.address)}),
    )
    .unwrap();
    host.post("/api/cast/connect", json!({})).unwrap();
    let failed = host.wait(|state| state["cast"]["error_code"] == "authorization_required");
    assert_eq!(failed["media_output"]["target"], "local");
    assert_eq!(failed["cast"]["connected"], false);
    assert_eq!(failed["cast"]["resume"], Value::Null);
    assert_eq!(
        failed["player_control_command"],
        before["player_control_command"]
    );
    assert_eq!(failed["playback_generation"], before["playback_generation"]);
    assert_eq!(
        failed["cast_connection"]["error_code"],
        "cast_authorization_required"
    );
    assert_eq!(failed["cast_connection"]["error_stage"], "description");
    assert_eq!(
        failed["media_output"]["failure"],
        json!({"code":"cast_authorization_required","stage":"description"})
    );
    let requests = receiver.join();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].headers.starts_with("GET /description.xml "));
    assert!(requests[0].header("soapaction").is_none());
}

fn assert_output_failed_with_connection(snapshot: &Value, code: &str, stage: &str) {
    assert_eq!(snapshot["cast"]["connected"], true, "{}", snapshot["cast"]);
    assert_eq!(snapshot["cast"]["phase"], "active");
    assert_eq!(snapshot["cast"]["output_enabled"], false);
    assert_eq!(snapshot["cast"]["owns_playback"], false);
    assert_eq!(snapshot["cast"]["local_media"], "host");
    assert!(snapshot["cast"]["selected"].is_string());
    assert_eq!(snapshot["cast_connection"]["connected"], true);
    assert!(snapshot["cast_connection"]["output"]["target_room_id"].is_string());
    assert_eq!(snapshot["cast_connection"]["error_code"], Value::Null);
    assert_eq!(snapshot["cast_connection"]["error_stage"], Value::Null);
    assert_eq!(snapshot["cast_connection"]["output"]["status"], "error");
    assert_eq!(snapshot["cast_connection"]["output"]["last_error"], code);
    assert_eq!(snapshot["media_output"]["target"], "local");
    assert_eq!(snapshot["media_output"]["requested_target"], "local");
    assert_eq!(snapshot["media_output"]["status"], "error");
    assert_eq!(snapshot["media_output"]["last_error"], code);
    assert_eq!(
        snapshot["media_output"]["failure"],
        json!({"code":code,"stage":stage})
    );
    assert_eq!(snapshot["current_item"]["id"], "song-one");
    assert!(snapshot["player_control_command"].is_object());
    assert_eq!(snapshot["cast"]["resume"]["position"], 3.0);
    assert_eq!(snapshot["cast"]["resume"]["is_paused"], false);
}

#[test]
fn playing_room_without_cast_backend_keeps_connection_and_local_output() {
    // Isolate both the environment and the process-wide media configuration.
    // This regression must also run when its parent uses a test companion.
    if std::env::var_os("BILIKARA_TEST_CAST_ABSENCE_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_host::cast_session::tests::round1::playing_room_without_cast_backend_keeps_connection_and_local_output",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BILIKARA_TEST_CAST_ABSENCE_CHILD", "1")
            .env_remove("BILIKARA_TEST_CAST_COMPANION")
            .env_remove("BILIKARA_TEST_LIBAV_COMPANION")
            .env_remove("BILIKARA_LIBAV_COMPANION")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for vendor in [false, true] {
        for output_mode in ["auto", "file", "live"] {
            let host = Host::new();
            assert_eq!(host.snapshot()["current_item"]["id"], "song-one");
            let capabilities = api::dispatch(
                &host.context,
                &host.identity,
                true,
                &Method::GET,
                "/api/cast/capabilities",
                "",
                json!({}),
            )
            .unwrap();
            assert_eq!(
                capabilities,
                json!({"pipeline_available":false,"l0_available":false,"l1_available":false,
                    "backend_reason":"companion_not_available"})
            );
            start_local_playback(&host);
            let receiver = Receiver::new();
            let key = discover(&host, &receiver);
            mode(&host, &key, output_mode);
            if !vendor {
                host.post(
                    "/api/purek/prepare",
                    json!({"url":format!("http://{}/description", receiver.address)}),
                )
                .unwrap();
            }
            host.post(
                "/api/cast/connect",
                if vendor {
                    json!({"purek_qr":receiver.qr()})
                } else {
                    json!({})
                },
            )
            .unwrap();
            let failed = host.wait(|s| {
                s["cast"]["error_code"] == "cast_backend_unavailable" && s["cast"]["busy"] == false
            });
            assert_output_failed_with_connection(
                &failed,
                "cast_output_backend_unavailable",
                "media_preparation",
            );
            assert_eq!(failed["media_output"]["available"], false);
            let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
            let report = trace.report();
            let attempted = &report.diagnostics()["cast"]["output"];
            if output_mode == "auto" {
                assert_eq!(attempted["mode"], "file");
                assert_eq!(attempted["reason"], "live_unavailable");
            } else {
                assert_eq!(attempted["mode"], output_mode);
                assert_eq!(attempted["reason"], "manual");
            }
            let connection = failed["cast_connection"]["output"]["target_room_id"].clone();
            // Retrying a still unavailable pipeline must fail only the output,
            // without requiring another device admission or revoking Pure K.
            host.post("/api/cast/output", json!({"enabled":true}))
                .unwrap();
            let retried = host.wait(|s| {
                s["cast"]["error_code"] == "cast_backend_unavailable" && s["cast"]["busy"] == false
            });
            assert_output_failed_with_connection(
                &retried,
                "cast_output_backend_unavailable",
                "media_preparation",
            );
            assert_eq!(
                retried["cast_connection"]["output"]["target_room_id"],
                connection
            );
            let state = receiver.state.lock().unwrap();
            assert_eq!(state.releases, 0);
            for action in ["Stop", "SetAVTransportURI", "Play", "Pause", "Seek"] {
                assert!(
                    !state.actions.iter().any(|a| a == action),
                    "{action} without output"
                );
            }
            assert_eq!(
                state
                    .actions
                    .iter()
                    .filter(|a| a.as_str() == "SetDeviceAuthorization")
                    .count(),
                usize::from(vendor)
            );
            drop(state);
            host.post("/api/cast/disconnect", json!({})).unwrap();
            host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
            assert_eq!(receiver.state.lock().unwrap().releases, usize::from(vendor));
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real pipeline failure and retry"]
fn pipeline_failure_can_retry_on_the_same_registered_connection() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for vendor in [false, true] {
        for output_mode in ["file", "live"] {
            let host = Host::new();
            host.use_long_media();
            start_local_playback(&host);
            let snapshot = host.snapshot();
            let video = host.context.cache_root.join(
                snapshot["current_item"]["video_media_url"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("/media/")
                    .unwrap(),
            );
            let valid_video = std::fs::read(&video).unwrap();
            std::fs::write(&video, b"invalid media for pipeline failure").unwrap();
            let receiver = Receiver::new();
            let key = discover(&host, &receiver);
            mode(&host, &key, output_mode);
            host.post(
                "/api/cast/connect",
                if vendor {
                    json!({"purek_qr":receiver.qr()})
                } else {
                    json!({"device_key":key})
                },
            )
            .unwrap();
            let failed = host.wait(|s| {
                s["cast"]["error_code"] == "cast_prepare_failed" && s["cast"]["busy"] == false
            });
            assert_output_failed_with_connection(
                &failed,
                "cast_output_pipeline",
                "media_preparation",
            );
            assert!(failed["cast"]["auto_reconnect"].is_null());
            let connection = failed["cast_connection"]["output"]["target_room_id"].clone();
            assert_eq!(receiver.state.lock().unwrap().releases, 0);
            std::fs::write(&video, valid_video).unwrap();
            host.post("/api/cast/output", json!({"enabled":true}))
                .unwrap();
            let recovered = host
                .wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
            assert_eq!(recovered["cast"]["connected"], true);
            assert_eq!(recovered["cast"]["output_enabled"], true);
            assert_eq!(recovered["cast"]["owns_playback"], true);
            assert_eq!(recovered["cast"]["error_code"], Value::Null);
            assert_eq!(recovered["media_output"]["last_error"], Value::Null);
            assert_eq!(recovered["media_output"]["failure"], Value::Null);
            assert_eq!(recovered["cast_connection"]["connected"], true);
            assert_eq!(
                recovered["cast_connection"]["output"]["target_room_id"],
                connection
            );
            assert_eq!(recovered["cast_connection"]["error_code"], Value::Null);
            let state = receiver.state.lock().unwrap();
            assert!(state.bytes > 0);
            assert_eq!(state.releases, 0);
            assert_eq!(
                state
                    .actions
                    .iter()
                    .filter(|a| a.as_str() == "SetDeviceAuthorization")
                    .count(),
                usize::from(vendor)
            );
            drop(state);
            host.post("/api/cast/disconnect", json!({})).unwrap();
            host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
            assert_eq!(receiver.state.lock().unwrap().releases, usize::from(vendor));
        }
    }
}

#[test]
fn empty_room_connection_and_probe_never_control_unrelated_receiver_playback() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for vendor in [false, true] {
        let host = Host::new();
        assert!(
            crate::execute_app_state(AppStateRequest::BeginSession {
                schema_version: 1,
                new_session: crate::app_state::SessionArchiveSeed {
                    file_name: "empty-room.json".into(),
                    session_started_at: 5.0,
                    items: Vec::new(),
                },
                now: 5.0,
            })
            .error()
            .is_none()
        );
        let receiver = Receiver::new();
        receiver.query_hold.store(true, Ordering::Release);
        if vendor {
            host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
                .unwrap();
        } else {
            let key = discover(&host, &receiver);
            host.post("/api/cast/connect", json!({"device_key":key}))
                .unwrap();
        }
        assert_eq!(
            host.post(
                "/api/player/output",
                json!({"target":"native","experimental":true})
            )
            .unwrap_err()
            .code,
            "cast_busy"
        );
        assert!(!with_app(|app| Ok(app.native().local_output.controller.owns_playback)).unwrap());
        receiver.query_hold.store(false, Ordering::Release);
        let snapshot =
            host.wait(|s| s["cast"]["connected"] == true && s["cast"]["phase"] == "active");
        assert_eq!(snapshot["cast"]["owns_playback"], false);
        assert_eq!(snapshot["media_output"]["status"], "waiting");
        host.post("/api/diagnostics/network", json!({"enabled":true}))
            .unwrap();
        receiver.state.lock().unwrap().fault_on = Some("GetProtocolInfo");
        receiver.query_hold.store(true, Ordering::Release);
        host.post("/api/cast/probe", json!({})).unwrap();
        let probing = host.wait(|s| s["media_output"]["status"] == "probing");
        assert_eq!(probing["cast_connection"]["output"]["status"], "probing");
        receiver.query_hold.store(false, Ordering::Release);
        let unverified = host.wait(|s| s["cast"]["busy"] == false);
        assert_eq!(unverified["media_output"]["status"], "unverified");
        assert_eq!(
            unverified["cast_connection"]["output"]["status"],
            "unverified"
        );
        assert_eq!(
            unverified["cast_connection"]["output"]["capabilities"]["protocol_info_state"],
            "unavailable"
        );
        assert_eq!(
            unverified["media_output"]["last_error"],
            "cast_protocol_info"
        );
        assert_eq!(
            unverified["cast_connection"]["output"]["last_error"],
            "cast_protocol_info"
        );
        assert_eq!(unverified["cast_connection"]["error_code"], Value::Null);
        let measured =
            with_app(|app| Ok(crate::native_host::network_diagnostics::read(app.native())))
                .unwrap();
        assert!(measured["receiver"]["rtt_ms"].is_number(), "{measured}");
        assert_eq!(measured["receiver"]["lost"], 0);
        host.post("/api/diagnostics/network", json!({"enabled":false}))
            .unwrap();
        host.post("/api/cast/output", json!({"enabled":false}))
            .unwrap();
        host.wait(|s| s["cast"]["busy"] == false);
        assert_eq!(host.snapshot()["media_output"]["status"], "unverified");
        receiver.state.lock().unwrap().fault_on = None;
        host.post("/api/cast/probe", json!({})).unwrap();
        host.wait(|s| s["media_output"]["status"] == "authorized");
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
        let state = receiver.state.lock().unwrap();
        for action in ["Stop", "SetAVTransportURI", "Play", "Pause", "Seek"] {
            assert!(
                !state.actions.iter().any(|a| a == action),
                "{action} without media ownership"
            );
        }
        assert!(
            state
                .actions
                .iter()
                .filter(|a| a.as_str() == "GetProtocolInfo")
                .count()
                >= 2
        );
        assert_eq!(state.releases > 0, vendor);
        drop(state);
        if vendor {
            receiver.state.lock().unwrap().fault_on = Some("SetDeviceAuthorization");
            host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
                .unwrap();
            let rejected =
                host.wait(|s| s["cast"]["error_code"].is_string() && s["cast"]["busy"] == false);
            assert_eq!(
                rejected["cast"]["error_code"],
                "cast_purek_authorization_rejected"
            );
            assert_eq!(
                rejected["cast_connection"]["error_code"],
                "purek_authorization"
            );
            assert_eq!(rejected["cast_connection"]["error_stage"], "authorization");
            assert_eq!(rejected["cast_connection"]["connected"], false);
            let actions = receiver.state.lock().unwrap().actions.clone();
            let repeat = host
                .post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
                .unwrap_err();
            assert_eq!(
                (repeat.status, repeat.code.as_str()),
                (409, "purek_qr_unchanged")
            );
            assert_eq!(receiver.state.lock().unwrap().actions, actions);
            assert_eq!(
                host.snapshot()["cast_connection"]["error_code"],
                "purek_authorization"
            );
            host.post("/api/purek/prepare", json!({"qr_url":receiver.next_qr()}))
                .unwrap();
            assert_eq!(
                host.snapshot()["cast_connection"]["error_code"],
                Value::Null
            );
            assert_eq!(
                host.snapshot()["cast_connection"]["error_stage"],
                Value::Null
            );
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real T3 mux + Pure K loopback receiver"]
fn platform_notification_disconnect_revokes_purek_and_restores_local_playback() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    host.wait(|s| s["cast"]["phase"] == "active");
    let lease = with_app(|app| Ok(app.native().cast.platform_output_id.unwrap())).unwrap();
    platform_stopped(lease + 1, 1);
    assert_eq!(host.snapshot()["cast"]["phase"], "active");
    platform_stopped(lease, 1);
    let snap = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert_eq!(snap["cast"]["owns_playback"], false);
    assert_eq!(snap["cast"]["local_media"], "host");
    assert!(receiver.state.lock().unwrap().releases > 0);
}

fn discover(_host: &Host, receiver: &Receiver) -> String {
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers.push(renderer);
        Ok(())
    })
    .unwrap();
    key
}
fn mode(host: &Host, key: &str, mode: &str) {
    host.post("/api/cast/command", json!({"command":"cast.set_device_mode", "device_key":key, "mode":mode, "revision":host.snapshot()["revision"]})).unwrap();
}

fn constant_rel_time_while_playing(delivery: &str) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.use_long_media();
    let receiver = Receiver::new();
    let key = discover(&host, &receiver);
    mode(&host, &key, delivery);
    {
        let mut r = receiver.state.lock().unwrap();
        r.duration = 30;
        r.fixed_rel_time = Some(4);
    }
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    let first = host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["cast"]["receiver_state"] == "playing"
            && receiver.state.lock().unwrap().bytes > 0
    });
    if first["cast"]["is_paused"] == true {
        host.command("play");
    }
    let (uri, bytes) = {
        let r = receiver.state.lock().unwrap();
        (r.uri.clone(), r.bytes)
    };
    for _ in 0..16 {
        thread::sleep(Duration::from_secs(1));
        let snap = host.snapshot();
        assert_eq!(
            snap["cast"]["phase"], "active",
            "constant RelTime is not a stalled clock"
        );
        assert_eq!(first["cast"]["generation"], snap["cast"]["generation"]);
        let r = receiver.state.lock().unwrap();
        assert_eq!(r.state, "PLAYING");
        assert_eq!(r.position, 4);
        assert_eq!(r.uri, uri);
    }
    if delivery == "live" {
        assert!(receiver.state.lock().unwrap().bytes > bytes);
    }
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
}

#[test]
#[ignore = "requires the same-build cast companion"]
fn constant_rel_time_does_not_interrupt_buffered_file() {
    constant_rel_time_while_playing("file");
}

#[test]
#[ignore = "requires the same-build cast companion"]
fn constant_rel_time_does_not_interrupt_live_reads() {
    constant_rel_time_while_playing("live");
}

// A successful first GET and a healthy SOAP control plane must not hide
// the loss of the media connection. Only the first reader cuts out.
fn playing_without_consumption(level: &str, file: bool, prefix_only: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _without_l1 = (level == "L0").then(WithoutL1::new);
    let host = Host::with_duration(if file { 505 } else { 30 });
    host.use_long_media();
    let receiver = Receiver::new();
    let key = discover(&host, &receiver);
    mode(&host, &key, if file { "file" } else { "live" });
    if level == "L2" {
        host.post("/api/cast/command",json!({"command":"cast.set_device_picture","device_key":key,"revision":host.snapshot()["revision"],"picture":"composited"})).unwrap();
    }
    receiver.state.lock().unwrap().cut_pull = file && prefix_only;
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    let first = host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["media_output"]["pipeline_level"] == level
            && s["cast"]["receiver_state"] == "playing"
            && receiver.state.lock().unwrap().bytes > 0
    });
    if first["cast"]["is_paused"] == true {
        host.command("play");
    }
    // The L1 file incident stayed at 18/505 even after HTTP went quiet.
    // A complete download isolates the clock arm from the missing-reader arm.
    let incident = file && level == "L1";
    if incident && prefix_only {
        let uri = receiver.state.lock().unwrap().uri.clone();
        for second in (2..=16).step_by(2) {
            {
                let mut r = receiver.state.lock().unwrap();
                r.duration = 505;
                r.position = second;
            }
            host.wait(|s| {
                assert_eq!(
                    s["cast"]["phase"], "active",
                    "interrupted buffered playback"
                );
                assert_eq!(receiver.state.lock().unwrap().uri, uri);
                s["cast"]["position"] == second as f64
            });
        }
        host.wait(|_| {
            with_app(|app| Ok(app.native().cast.file_playback_progressing(Instant::now()))).unwrap()
                == Some(true)
        });
        receiver.state.lock().unwrap().no_position = true;
        for _ in 0..30 {
            thread::sleep(Duration::from_secs(1));
            assert_eq!(
                host.snapshot()["cast"]["phase"],
                "active",
                "missing RelTime during prefetch"
            );
            assert_eq!(receiver.state.lock().unwrap().uri, uri);
        }
        receiver.state.lock().unwrap().no_position = false;
    } else if !file && level == "L1" {
        receiver.state.lock().unwrap().position = 2;
        host.wait(|s| s["cast"]["position"] == 2.0);
    } else if file {
        let first_second = if incident { 16 } else { 1 };
        receiver.state.lock().unwrap().position = first_second;
        host.wait(|s| s["cast"]["position"] == first_second as f64);
    }
    {
        let mut r = receiver.state.lock().unwrap();
        r.duration = if incident { 505 } else { 30 };
        r.position = if incident { 18 } else { 4 };
    }
    let playing = host.wait(|s| {
        s["cast"]["position"]
            .as_f64()
            .is_some_and(|p| match (incident, file, level) {
                (true, _, _) => p == 18.0,
                (_, false, "L1") => p == 4.0,
                _ => p >= 2.0,
            })
    });
    let position = playing["cast"]["position"].as_f64().unwrap();
    if !file {
        receiver.state.lock().unwrap().cut_pull = true;
    }
    host.wait(|_| !receiver.state.lock().unwrap().cut_pull);
    let (bytes, actions) = {
        let r = receiver.state.lock().unwrap();
        assert_eq!(r.state, "PLAYING");
        (r.bytes, r.actions.len())
    };
    let cut = Instant::now();
    let last_host = std::cell::Cell::new(position);
    let lost = host.wait(|s| {
        assert!(
            cut.elapsed() < Duration::from_secs(15),
            "{level} did not detect a dead reader"
        );
        if s["cast"]["phase"] == "active" {
            last_host.set(s["cast"]["position"].as_f64().unwrap());
        }
        s["cast"]["auto_reconnect"]["attempt"].as_u64().is_some()
    });
    let detected = cut.elapsed();
    let target = lost["cast"]["resume"]["position"].as_f64().unwrap();
    if !file && level == "L1" {
        // The reader closed at 4s. PLAYING and the display can outlive it.
        assert_eq!(target, 4.0);
    } else {
        assert!(
            (last_host.get() - 0.1..=last_host.get() + 2.5).contains(&target),
            "resume {target} did not follow Host {}",
            last_host.get()
        );
    }
    assert_eq!(lost["cast"]["error_code"], "cast_receiver_stalled");
    assert_eq!(lost["media_output"]["recovery"]["phase"], "recovering");
    assert_eq!(lost["cast"]["auto_reconnect"]["attempt"], 1);
    if incident {
        assert_eq!(lost["cast"]["resume"]["position"], 18.0);
    }
    let resumed = host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["media_output"]["pipeline_level"] == level
            && s["cast"]["receiver_state"] == "playing"
            && receiver.state.lock().unwrap().bytes > bytes
    });
    let restored = resumed["cast"]["position"].as_f64().unwrap();
    eprintln!(
        "watchdog {level}: detected {detected:?}, resumed {:?}, host {} -> {target} -> {restored}",
        cut.elapsed(),
        last_host.get()
    );
    assert_eq!(first["playback_generation"], resumed["playback_generation"]);
    // Allow a keyframe of preroll and one poll interval, not the idle window.
    assert!(
        (target - 1.0..=target + 3.0).contains(&restored),
        "{level} lost its resume point: {target} -> {}",
        resumed["cast"]["position"]
    );
    {
        let r = receiver.state.lock().unwrap();
        if incident {
            assert!(r.actions[actions..].iter().any(|a| a == "Seek"));
            assert_eq!(r.position, 18);
        }
        let commands: Vec<_> = r.actions[actions..]
            .iter()
            .map(String::as_str)
            .filter(|a| matches!(*a, "Stop" | "SetAVTransportURI" | "Play"))
            .collect();
        assert!(
            commands
                .windows(3)
                .any(|a| a == ["Stop", "SetAVTransportURI", "Play"]),
            "{commands:?}"
        );
    }
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real HTTP and SOAP"]
fn playing_without_consumption_recovers_l0_file() {
    playing_without_consumption("L0", true, true);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real HTTP and SOAP"]
fn playing_without_consumption_recovers_l1_file() {
    playing_without_consumption("L1", true, true);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; TV frozen after prefetch"]
fn playing_without_consumption_recovers_l1_file_after_prefetch() {
    playing_without_consumption("L1", true, false);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real HTTP and SOAP"]
fn playing_without_consumption_recovers_l1_live() {
    playing_without_consumption("L1", false, false);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real HTTP and SOAP"]
fn playing_without_consumption_recovers_l2_show() {
    playing_without_consumption("L2", false, false);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real file reopen and Seek"]
fn file_reopen_seeks_only_on_confirmed_rewind_once() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.use_long_media();
    let receiver = Receiver::new();
    host.connect_file(receiver.renderer());
    host.wait(|s| {
        s["cast"]["receiver_state"] == "playing" && receiver.state.lock().unwrap().bytes > 0
    });
    let uri = {
        let mut r = receiver.state.lock().unwrap();
        r.position = 18;
        r.duration = 30;
        r.track_uri = r.uri.clone();
        r.uri.clone().unwrap()
    };
    host.wait(|s| s["cast"]["position"] == 18.0);
    let reopen = || {
        let response = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap()
            .get(&uri)
            .header("Range", "bytes=0-65535")
            .send()
            .unwrap();
        assert_eq!(response.bytes().unwrap().len(), 65536);
    };
    let seeks = || {
        receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| *a == "Seek")
            .count()
    };
    let before = seeks();
    reopen();
    receiver.state.lock().unwrap().position = 19;
    host.wait(|s| s["cast"]["position"] == 19.0);
    assert_eq!(seeks(), before, "header reread alone must not seek");
    reopen();
    receiver.state.lock().unwrap().position = 2;
    host.wait(|_| seeks() == before + 1);
    assert_eq!(receiver.state.lock().unwrap().position, 19);
    assert_eq!(receiver.state.lock().unwrap().uri.as_ref(), Some(&uri));
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
}

#[test]
fn reconnecting_a_retained_purek_room_registers_again_after_release() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.post(
        "/api/playlist/clear",
        json!({"expected_queue_version":host.snapshot()["queue_version"]}),
    )
    .unwrap();
    host.post(
        "/api/playlist/remove",
        json!({"item_id":"song-one","expected_queue_version":host.snapshot()["queue_version"]}),
    )
    .unwrap();
    assert_eq!(host.snapshot()["current_item"], Value::Null);
    let receiver = Receiver::new();
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    let first =
        host.wait(|s| s["cast"]["connected"] == true && s["cast_connection"]["busy"] == false);
    let key = first["cast"]["selected"].as_str().unwrap();
    let first_connection = first["cast_connection"]["output"]["target_room_id"].clone();
    host.post("/api/cast/disconnect", json!({"retain_room":true}))
        .unwrap();
    let disconnected = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert_eq!(disconnected["cast_connection"]["connection_type"], "purek");
    assert_eq!(receiver.state.lock().unwrap().releases, 1);

    // Ordinary Disconnect retains authorized room metadata. Entering Remote
    // requires the completed output release, not forgetting that saved room.
    assert!(!disconnected["cast"]["room_target"].is_null());
    let document = "a".repeat(32);
    let remote=host.post("/api/host/remote-mode",json!({"action":"begin","document_id":document,"attempt_id":"b".repeat(32),
        "state_epoch":disconnected["state_epoch"],"playback_generation":disconnected["playback_generation"],"item_id":""})).unwrap();
    assert_eq!(
        remote["snapshot"]["cast"]["room_target"],
        disconnected["cast"]["room_target"]
    );
    host.post(
        "/api/host/remote-mode",
        json!({"action":"end","document_id":document,"lease_id":remote["lease_id"]}),
    )
    .unwrap();

    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    let next =
        host.wait(|s| s["cast"]["connected"] == true && s["cast_connection"]["busy"] == false);
    assert_ne!(
        next["cast_connection"]["output"]["target_room_id"],
        first_connection
    );
    assert_eq!(next["cast_connection"]["connection_type"], "purek");
    let observed = receiver.state.lock().unwrap();
    assert_eq!(observed.releases, 1);
    assert_eq!(
        observed
            .actions
            .iter()
            .filter(|action| *action == "SetDeviceAuthorization")
            .count(),
        3,
        "register, revoke, then register again"
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real file/live output"]
fn live_receiver_refusal_keeps_registered_room_and_allows_file_delivery() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    start_local_playback(&host);
    let receiver = Receiver::new();
    let key = discover(&host, &receiver);
    mode(&host, &key, "file");
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    let first =
        host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    let key = first["cast"]["selected"].as_str().unwrap();
    let connection = first["cast_connection"]["output"]["target_room_id"].clone();
    assert!(receiver.state.lock().unwrap().file_uri);
    receiver.state.lock().unwrap().fault_on = Some("SetAVTransportURI");
    mode(&host, key, "live");

    let failed = host
        .wait(|s| s["cast"]["error_code"] == "cast_live_rejected" && s["cast"]["busy"] == false);
    assert_eq!(failed["cast"]["connected"], true);
    assert_eq!(failed["cast"]["output_enabled"], false);
    assert_eq!(failed["media_output"]["target"], "local");
    assert_eq!(
        failed["media_output"]["failure"],
        json!({"code":"cast_live_rejected","stage":"before_play"})
    );
    assert_eq!(
        failed["cast_connection"]["output"]["target_room_id"],
        connection
    );

    receiver.state.lock().unwrap().fault_on = None;
    mode(&host, key, "file");
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    let recovered =
        host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    assert_eq!(
        recovered["cast_connection"]["output"]["target_room_id"],
        connection
    );
    let observed = receiver.state.lock().unwrap();
    assert!(observed.file_uri);
    assert_eq!(observed.releases, 0);
    assert_eq!(
        observed
            .actions
            .iter()
            .filter(|a| *a == "SetDeviceAuthorization")
            .count(),
        1
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real live and file HTTP delivery"]
fn http_refusal_retries_as_file_only_in_automatic_mode() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for (action, status) in [("SetAVTransportURI", 415), ("Play", 503)] {
        for automatic in [true, false] {
            let host = Host::new();
            host.use_long_media();
            let receiver = Receiver::new();
            receiver.state.lock().unwrap().live_http_error = Some((action, status));
            let key = discover(&host, &receiver);
            if !automatic {
                mode(&host, &key, "live");
            }
            let before = host.snapshot();
            host.post("/api/cast/connect", json!({"device_key":key}))
                .unwrap();
            let after = if automatic {
                host.wait(|s| s["media_output"]["status"] == "streaming")
            } else {
                host.wait(|s| {
                    s["cast"]["error_code"] == "http_status" && s["cast"]["busy"] == false
                })
            };
            assert_eq!(after["playback_generation"], before["playback_generation"]);
            assert_eq!(after["queue_version"], before["queue_version"]);
            assert_eq!(after["current_item"]["id"], before["current_item"]["id"]);
            let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
            let report = trace.report();
            let outputs = report.diagnostics()["cast"]["recent_outputs"]
                .as_array()
                .unwrap();
            assert_eq!(outputs[0]["mode"], "live");
            if automatic {
                assert_eq!(outputs.len(), 2);
                assert_eq!(outputs[1]["mode"], "file");
                assert_eq!(outputs[1]["reason"], "auto_fallback_rejected");
                assert_eq!(outputs[0]["ended_by"], "error");
                assert_eq!(outputs[1]["entered_by"], "auto_fallback");
            } else {
                assert_eq!(outputs.len(), 1);
                assert_eq!(outputs[0]["reason"], "manual");
            }
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real live and file HTTP delivery"]
fn live_range_churn_retries_as_file_only_in_automatic_mode() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for automatic in [true, false] {
        let host = Host::new();
        host.use_long_media();
        let receiver = Receiver::new();
        receiver.state.lock().unwrap().live_range_churn = true;
        let key = discover(&host, &receiver);
        if !automatic {
            mode(&host, &key, "live");
        }
        let before = host.snapshot();
        host.post("/api/cast/connect", json!({"device_key":key}))
            .unwrap();
        let after = if automatic {
            host.wait(|s| {
                s["media_output"]["status"] == "streaming"
                    && s["media_output"]["delivery_mode"] == "file"
            })
        } else {
            host.wait(|s| {
                s["cast"]["error_code"] == "cast_live_unsupported" && s["cast"]["busy"] == false
            })
        };
        assert_eq!(after["playback_generation"], before["playback_generation"]);
        assert_eq!(after["queue_version"], before["queue_version"]);
        assert_eq!(after["current_item"]["id"], before["current_item"]["id"]);
        let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
        let report = trace.report();
        let outputs = report.diagnostics()["cast"]["recent_outputs"]
            .as_array()
            .unwrap();
        assert_eq!(outputs[0]["mode"], "live");
        let live = &outputs[0]["live_consumption"];
        assert_eq!(live["outcome"], "range_churn", "{live}");
        assert_eq!(live["sustained"], false, "{live}");
        assert!(live["bounded_ranges"].as_u64().unwrap() >= 20, "{live}");
        assert!(live["short_closes"].as_u64().unwrap() >= 20, "{live}");
        if automatic {
            assert_eq!(outputs.len(), 2);
            assert_eq!(outputs[1]["mode"], "file");
            assert_eq!(outputs[1]["reason"], "auto_fallback_unsupported");
            assert_eq!(outputs[1]["entered_by"], "auto_fallback");
            assert!(receiver.state.lock().unwrap().file_uri);
        } else {
            assert_eq!(outputs.len(), 1);
            assert_eq!(outputs[0]["reason"], "manual");
            // The receiver stays connected with output off, local playback
            // resumes and the manual live preference is kept.
            assert_eq!(after["cast"]["connected"], true, "{after}");
            assert_eq!(after["cast"]["output_enabled"], false);
            assert_eq!(after["media_output"]["target"], "local");
            assert_eq!(
                after["media_output"]["failure"],
                json!({"code":"cast_live_unsupported","stage":"starting"})
            );
            assert_eq!(after["cast"]["devices"][&key]["mode"], "live");
            // Choosing file delivery and turning output on needs no reconnection.
            receiver.state.lock().unwrap().live_range_churn = false;
            mode(&host, &key, "file");
            host.post("/api/cast/output", json!({"enabled":true}))
                .unwrap();
            let recovered = host.wait(|s| {
                s["media_output"]["status"] == "streaming"
                    && s["media_output"]["delivery_mode"] == "file"
                    && s["cast"]["busy"] == false
            });
            assert_eq!(recovered["cast"]["connected"], true);
            assert!(receiver.state.lock().unwrap().file_uri);
        }
    }
}

/// A manual live receiver that is lost, admitted again by automatic recovery
/// and then reads live only as file windows keeps that re-admitted
/// connection: recovery ends, output turns off, and file delivery needs no
/// second registration (DLNA and Pure K).
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real live and file HTTP delivery"]
fn manual_live_range_churn_after_auto_reconnect_keeps_the_connection() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for purek in [false, true] {
        let host = Host::new();
        host.use_long_media();
        // Same setups as the first-connection tests above: Pure K hands over
        // local playback; DLNA connects by its discovered key. Live is the
        // manual choice before connecting.
        if purek {
            start_local_playback(&host);
        }
        let receiver = Receiver::new();
        let key = discover(&host, &receiver);
        mode(&host, &key, "live");
        let connect = if purek {
            json!({"purek_qr":receiver.qr()})
        } else {
            json!({"device_key":key})
        };
        host.post("/api/cast/connect", connect).unwrap();
        let live = host.wait(|s| {
            s["media_output"]["status"] == "streaming"
                && s["media_output"]["delivery_mode"] == "live"
                && s["cast"]["busy"] == false
        });
        let key = live["cast"]["selected"].as_str().unwrap().to_owned();
        // The receiver stops mid-song: automatic recovery starts.
        receiver.state.lock().unwrap().state = "STOPPED";
        host.wait(|s| s["cast"]["auto_reconnect"]["attempt"].as_u64().is_some());
        // Releases up to here belong to the loss (recovery re-registers).
        let lost_releases = {
            let mut state = receiver.state.lock().unwrap();
            state.state = "PLAYING";
            state.live_range_churn = true;
            state.releases
        };
        let failed = host.wait(|s| {
            s["cast"]["error_code"] == "cast_live_unsupported" && s["cast"]["busy"] == false
        });
        assert_eq!(failed["cast"]["connected"], true, "purek={purek} {failed}");
        assert!(failed["cast"]["auto_reconnect"].is_null(), "{failed}");
        assert_eq!(failed["cast"]["output_enabled"], false);
        assert_eq!(failed["media_output"]["target"], "local");
        assert_eq!(
            failed["media_output"]["failure"],
            json!({"code":"cast_live_unsupported","stage":"starting"})
        );
        assert_eq!(failed["cast"]["devices"][&key]["mode"], "live");
        assert_eq!(failed["cast"]["resume"]["is_paused"], true);
        // Recovery registers the Pure K room again: the re-admitted room is
        // the baseline that must survive the switch to file delivery.
        let room = failed["cast_connection"]["output"]["target_room_id"].clone();
        if purek {
            assert!(room.is_string(), "{failed}");
        }
        // Baseline at the re-admission: no further registration or release.
        let (authorizations, releases) = {
            let state = receiver.state.lock().unwrap();
            (
                state
                    .actions
                    .iter()
                    .filter(|a| *a == "SetDeviceAuthorization")
                    .count(),
                state.releases,
            )
        };
        // The unsupported live output itself released nothing.
        assert_eq!(releases, lost_releases, "purek={purek}");
        receiver.state.lock().unwrap().live_range_churn = false;
        mode(&host, &key, "file");
        host.post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
        // The recovery handed playback back paused, so the file output starts
        // paused at the recovery position.
        let recovered = host.wait(|s| {
            s["cast"]["owns_playback"] == true
                && s["media_output"]["delivery_mode"] == "file"
                && s["cast"]["busy"] == false
        });
        assert_eq!(recovered["cast"]["connected"], true);
        assert_eq!(
            recovered["cast"]["is_paused"], true,
            "{}",
            recovered["cast"]
        );
        if purek {
            assert_eq!(
                recovered["cast_connection"]["output"]["target_room_id"],
                room
            );
        }
        let state = receiver.state.lock().unwrap();
        assert_eq!(state.releases, releases, "purek={purek}");
        assert_eq!(
            state
                .actions
                .iter()
                .filter(|a| *a == "SetDeviceAuthorization")
                .count(),
            authorizations,
            "purek={purek}"
        );
    }
}

/// The song changes while the cleanup of a re-admitted manual live output
/// waits for Stop. The stale recovery must not end as a kept connection for
/// the new song: no restore (seek or play) of the old operation reaches it.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real live and file HTTP delivery"]
fn song_change_during_reconnect_cleanup_sends_nothing_to_the_new_song() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    let receiver = Receiver::new();
    let key = discover(&host, &receiver);
    mode(&host, &key, "live");
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    host.wait(|s| {
        s["media_output"]["status"] == "streaming"
            && s["media_output"]["delivery_mode"] == "live"
            && s["cast"]["busy"] == false
    });
    receiver.state.lock().unwrap().state = "STOPPED";
    host.wait(|s| s["cast"]["auto_reconnect"]["attempt"].as_u64().is_some());
    let mark = {
        let mut state = receiver.state.lock().unwrap();
        state.state = "PLAYING";
        state.live_range_churn = true;
        state.actions.len()
    };
    // The reconnect attempt plays; its cleanup Stop is then held unanswered.
    host.wait(|_| {
        let mut state = receiver.state.lock().unwrap();
        let played = state.actions[mark..].iter().any(|a| a == "Play");
        if played {
            state.hang_on = Some("Stop");
        }
        played
    });
    let play_at = receiver
        .state
        .lock()
        .unwrap()
        .actions
        .iter()
        .rposition(|a| a == "Play")
        .unwrap();
    host.wait(|_| {
        receiver.state.lock().unwrap().actions[play_at..]
            .iter()
            .any(|a| a == "Stop")
    });
    let held = host.snapshot();
    let old = held["current_item"]["id"].clone();
    host.post(
        "/api/playlist/remove",
        json!({"item_id":old,"expected_queue_version":held["queue_version"]}),
    )
    .unwrap();
    let changed = host.wait(|s| s["current_item"]["id"] != old);
    let new = changed["current_item"]["id"].clone();
    receiver.state.lock().unwrap().hang_on = None;
    let settled =
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["auto_reconnect"].is_null());
    // Nothing from the stale cleanup is restored onto the new song.
    let resume = &settled["cast"]["resume"];
    assert!(
        resume.is_null() || resume["item_id"] != new,
        "stale restore for the new song: {resume}"
    );
    let command = &settled["player_control_command"];
    assert!(
        command.is_null()
            || command["item_id"] != new
            || !matches!(command["action"].as_str(), Some("seek-absolute" | "play")),
        "restore command for the new song: {command}"
    );
}

/// A manual live choice on a Pure K room that reads live as file windows keeps
/// the Host-authorized room: no release, no second authorization.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real live and file HTTP delivery"]
fn manual_live_range_churn_keeps_the_purek_room() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    start_local_playback(&host);
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().live_range_churn = true;
    let key = discover(&host, &receiver);
    mode(&host, &key, "live");
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    let failed = host
        .wait(|s| s["cast"]["error_code"] == "cast_live_unsupported" && s["cast"]["busy"] == false);
    let key = failed["cast"]["selected"].as_str().unwrap().to_owned();
    let connection = failed["cast_connection"]["output"]["target_room_id"].clone();
    assert!(!connection.is_null(), "{failed}");
    assert_eq!(failed["cast"]["connected"], true);
    assert_eq!(failed["cast"]["output_enabled"], false);
    assert_eq!(failed["media_output"]["target"], "local");
    assert_eq!(
        failed["media_output"]["failure"],
        json!({"code":"cast_live_unsupported","stage":"starting"})
    );
    assert_eq!(failed["cast"]["devices"][&key]["mode"], "live");
    assert_eq!(receiver.state.lock().unwrap().releases, 0);

    receiver.state.lock().unwrap().live_range_churn = false;
    mode(&host, &key, "file");
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    let recovered =
        host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    assert_eq!(
        recovered["cast_connection"]["output"]["target_room_id"],
        connection
    );
    assert_eq!(recovered["media_output"]["delivery_mode"], "file");
    let observed = receiver.state.lock().unwrap();
    assert!(observed.file_uri);
    assert_eq!(observed.releases, 0);
    assert_eq!(
        observed
            .actions
            .iter()
            .filter(|a| *a == "SetDeviceAuthorization")
            .count(),
        1
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real live and file HTTP delivery"]
fn automatic_live_retries_current_and_remembers_file_until_disconnect() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for reject in [true, false] {
        let host = Host::new();
        host.use_long_media();
        let receiver = Receiver::new();
        {
            let mut state = receiver.state.lock().unwrap();
            state.reject_live = reject;
            state.skip_pulls = usize::from(!reject);
        }
        let before = host.snapshot();
        let started = Instant::now();
        host.connect(receiver.renderer());
        let active = host.wait(|s| s["media_output"]["status"] == "streaming");
        let expected = if reject {
            "auto_fallback_rejected"
        } else {
            "auto_fallback_no_request"
        };
        if !reject {
            assert!(started.elapsed() >= Duration::from_secs(10));
        }
        assert_eq!(active["media_output"]["delivery_reason"], expected);
        assert_eq!(active["media_output"]["delivery_mode"], "file");
        assert!(receiver.state.lock().unwrap().file_uri);
        assert_eq!(active["current_item"]["id"], before["current_item"]["id"]);
        assert_eq!(active["playback_generation"], before["playback_generation"]);
        assert_eq!(active["queue_version"], before["queue_version"]);
        let ids = |s: &Value| {
            s["playlist"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&active), ids(&before));
        let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
        host.wait(|_| {
            trace.report().diagnostics()["cast"]["output"]["transition"]["uri_check"]["result"]
                == "equal"
        });
        let report = trace.report();
        let rows = report.diagnostics()["cast"]["recent_outputs"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["mode"], "live");
        assert_eq!(rows[0]["reason"], "auto_default_live");
        assert_eq!(rows[1]["reason"], expected);
        let transition = &rows[1]["transition"];
        assert_eq!(
            transition["uri_check"],
            json!({"result":"equal","host_kind":"same_host","path_kind":"cast_ts"})
        );
        let first_get = transition["first_get_since_stop_ms"].as_u64().unwrap();
        let states = transition["states"].as_array().unwrap();
        assert!(!states.is_empty());
        assert!(
            states
                .iter()
                .all(|s| s["since_stop_ms"].as_u64().unwrap() <= first_get)
        );
        if !reject {
            let live = &rows[0]["transition"];
            assert!(live["first_get_since_stop_ms"].is_null());
            assert!(
                live["states"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["state"] == "playing")
            );
        }
        for row in rows {
            let video = &row["preflight"];
            assert_eq!(video["video_codec"], "h264");
            assert_eq!(video["width"], 160);
            assert_eq!(video["height"], 90);
            assert_eq!(video["fps_milli"], 30_000);
            assert!(video["profile"].is_number() && video["level"].is_number());
            assert!(video["video_bitrate_bps"].as_u64().unwrap() > 0);
            for private in [
                "127.0.0.1",
                "http://",
                "token=",
                "song-one",
                "Alice",
                "video.mp4",
            ] {
                assert!(!row.to_string().contains(private));
            }
        }
        receiver.state.lock().unwrap().reported_uri =
            Some("http://private-room.invalid/secret-song?auth=hidden-key".into());
        host.command("next");
        let second = host.wait(|s| {
            s["cast"]["generation"].as_u64() > active["cast"]["generation"].as_u64()
                && s["media_output"]["status"] == "streaming"
        });
        assert_eq!(second["current_item"]["id"], "song-two");
        host.wait(|_| {
            trace.report().diagnostics()["cast"]["output"]["transition"]["uri_check"]["result"]
                == "different"
        });
        let report = trace.report();
        let rows = report.diagnostics()["cast"]["recent_outputs"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[2]["transition"]["uri_check"],
            json!({"result":"different","host_kind":"other_host","path_kind":"other"})
        );
        for private in ["private-room", "secret-song", "hidden-key", "?auth="] {
            assert!(!report.diagnostics().to_string().contains(private));
        }
        assert_eq!(rows[2]["mode"], "file");
        assert_eq!(rows[2]["reason"], expected);
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle");
        receiver.state.lock().unwrap().reject_live = false;
        host.connect(receiver.renderer());
        let fresh = host.wait(|s| s["media_output"]["status"] == "streaming");
        assert_eq!(
            fresh["media_output"]["delivery_reason"],
            "auto_default_live"
        );
        assert_eq!(fresh["media_output"]["delivery_mode"], "live");
    }
}

#[test]
fn udn_identity_ignores_diagnostic_salt_and_no_udn_preferences_are_transient() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let mut renderer = receiver.renderer();
    let expected = preference_key(&renderer).unwrap();
    renderer.description.id =
        " UUID:CAST-FIXTURE::urn:schemas-upnp-org:device:MediaRenderer:1 ".into();
    renderer.context.device_key = "0123456789abcdef0123456789abcdef".into();
    assert_eq!(preference_key(&renderer).unwrap(), expected);
    renderer.description.id = renderer.description.location.clone();
    assert!(preference_key(&renderer).is_none());
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers.push(renderer);
        Ok(())
    })
    .unwrap();
    let request = json!({"command":"cast.set_device_mode", "device_key":key, "mode":"live", "revision":host.snapshot()["revision"]});
    let result = host.post("/api/cast/command", request).unwrap();
    assert_eq!(result["cast"]["devices"][&key]["mode"], "live");
    assert!(with_app(|app| Ok(app.cast_preferences()?.is_empty())).unwrap());
    assert_eq!(
        host.post(
            "/api/cast/discover",
            json!({"description_url":"http://8.8.8.8/description"})
        )
        .unwrap_err()
        .status,
        400
    );
    assert!(with_app(|app| Ok(app.cast_preferences()?.is_empty())).unwrap());
}

#[test]
fn learning_clear_removes_metadata_and_unknown_device_cannot_consume_capacity() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let key = discover(&host, &receiver);
    for learned in [Some("live"), None] {
        host.post("/api/cast/command", json!({"command":"cast.set_device_learning", "device_key":key, "learned_mode":learned, "learned_variant":null, "revision":host.snapshot()["revision"]})).unwrap();
        with_app(|app| {
            let saved = &app.cast_preferences()?.devices[&key];
            assert_eq!(saved.learned_at.is_some(), learned.is_some());
            assert_eq!(saved.self_test_report_version.is_some(), learned.is_some());
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(host.post("/api/cast/command", json!({"command":"cast.set_device_mode", "device_key":"0123456789abcdef0123456789abcdef", "mode":"file", "revision":host.snapshot()["revision"]})).unwrap_err().code, "cast_device_preferences_unavailable");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn purek_reconnect_reuses_preference_and_full_store_does_not_block_connect() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let qr = receiver.qr();
    host.post("/api/cast/connect", json!({"purek_qr":qr}))
        .unwrap();
    let first = host.wait(|s| s["cast"]["phase"] == "active");
    let key = first["cast"]["selected"].as_str().unwrap().to_owned();
    assert_eq!(key, preference_key(&receiver.renderer()).unwrap());
    mode(&host, &key, "live");
    host.wait(|s| s["cast"]["phase"] == "active" && s["cast"]["busy"] == false);
    host.post("/api/cast/connect", json!({"purek_qr":qr}))
        .unwrap();
    let second = host.wait(|s| s["cast"]["phase"] == "active" && s["cast"]["operation_id"] == 2);
    assert_eq!(second["cast"]["selected"], key);
    assert_eq!(second["cast"]["effective_mode"], "live");
    assert_eq!(second["cast"]["devices"].as_object().unwrap().len(), 1);
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    with_app(|app| {
        for index in 0..256 {
            app.cast_set_device(
                &format!("{index:032x}"),
                app.native_core_snapshot()?.revision,
                Default::default(),
            )?;
        }
        Ok(())
    })
    .unwrap();
    let mut renderer = receiver.renderer();
    renderer.description.id = "uuid:new-receiver".into();
    host.connect(renderer);
    assert_eq!(host.snapshot()["cast"]["owns_playback"], true);
    assert_eq!(
        host.snapshot()["cast"]["devices"]
            .as_object()
            .unwrap()
            .len(),
        256
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn live_zero_missing_and_stagnant_position_advance_and_pause_is_idempotent() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for reading in ["zero", "missing", "stagnant"] {
        let host = Host::with_duration(8);
        let receiver = Receiver::new();
        let key = discover(&host, &receiver);
        mode(&host, &key, "live");
        {
            let mut state = receiver.state.lock().unwrap();
            state.duration = 0;
            state.position = 0;
            state.no_position = reading == "missing";
        }
        host.connect(receiver.renderer());
        host.command("pause");
        let generation = host.snapshot()["cast"]["generation"].clone();
        host.command("pause");
        assert_eq!(host.snapshot()["cast"]["generation"], generation);
        assert_eq!(host.snapshot()["cast"]["is_paused"], true);
        host.command("play");
        if reading == "stagnant" {
            receiver.state.lock().unwrap().position = 1;
        }
        let before = host.wait(|s| s["cast"]["position"].as_f64().unwrap() >= 7.0);
        {
            let mut state = receiver.state.lock().unwrap();
            state.state = "STOPPED";
            state.position = 0;
        }
        if reading == "stagnant" {
            let stopped = host.wait(|s| {
                assert_eq!(s["current_item"]["id"], "song-one");
                s["cast"]["phase"] == "recovering" && s["cast"]["connected"] == false
            });
            assert_eq!(stopped["cast"]["error_code"], "cast_transport_stopped");
            assert_eq!(
                stopped["playback_generation"],
                before["playback_generation"]
            );
            continue;
        }
        let next =
            host.wait(|s| s["current_item"]["id"] == "song-two" && s["cast"]["phase"] == "active");
        assert_eq!(next["cast"]["owns_playback"], true);
        assert!(next["cast"]["error_code"].is_null());
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn stopped_mid_song_after_pause_and_during_seek_never_advances() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for scenario in ["middle", "paused", "seek"] {
        let host = Host::new();
        let receiver = Receiver::new();
        host.connect_file(receiver.renderer());
        receiver.state.lock().unwrap().position = 40;
        host.wait(|s| s["cast"]["position"] == 40.0);
        if scenario == "paused" {
            host.command("pause");
        }
        if scenario == "seek" {
            host.post("/api/cast/command", json!({"action":"seek-absolute", "target_seconds":100, "playback_generation":host.snapshot()["playback_generation"]})).unwrap();
            host.wait(|s| s["cast"]["busy"] == false);
        }
        let before = host.snapshot();
        let paused = scenario == "paused";
        assert_eq!(before["cast"]["is_paused"], paused, "{scenario}");
        {
            let mut state = receiver.state.lock().unwrap();
            state.state = "STOPPED";
            state.position = if paused { 119 } else { 0 };
        }
        if scenario == "seek" {
            host.wait(|s| s["cast"]["receiver_state"] == "stopped");
            assert_eq!(host.snapshot()["current_item"]["id"], "song-one");
            receiver.state.lock().unwrap().state = "PLAYING";
            host.wait(|s| s["cast"]["receiver_state"] == "playing");
            assert_eq!(host.snapshot()["cast"]["phase"], "active");
        } else {
            host.wait(|s| {
                assert_eq!(
                    s["current_item"]["id"], "song-one",
                    "unexpected natural advance: {scenario}"
                );
                s["cast"]["phase"] == "recovering"
            });
            let snap = host
                .wait(|s| s["cast"]["phase"] == "recovering" && s["cast"]["connected"] == false);
            assert_eq!(snap["current_item"]["id"], "song-one");
            assert_eq!(snap["cast"]["owns_playback"], false);
            // STOPPED freezes the last receiver position throughout recovery.
            // Only a program already paused before loss stays paused locally.
            let position = if paused { 119.0 } else { 40.0 };
            let resume = &snap["cast"]["resume"];
            let command = &snap["player_control_command"];
            assert_eq!(snap["playback_generation"], before["playback_generation"]);
            for record in [resume, command] {
                assert_eq!(record["item_id"], "song-one");
                assert_eq!(record["playback_generation"], before["playback_generation"]);
            }
            assert_eq!(resume["position"], position, "{scenario}");
            assert_eq!(resume["is_paused"], paused, "{scenario}");
            assert_eq!(command["action"], "seek-absolute");
            assert_eq!(command["target_seconds"], position);
            assert_eq!(command["play_intent"], !paused, "{scenario}");
            assert_eq!(snap["cast"]["auto_reconnect"]["attempt"], 1);
            let old_uri = receiver.state.lock().unwrap().uri.clone();
            // An explicit Next is a playback control: during the automatic
            // reconnect it reports the recovery and changes nothing.
            let refused = host
                .post(
                    "/api/player/next",
                    json!({"playback_generation":snap["playback_generation"]}),
                )
                .unwrap_err();
            assert_eq!(
                (refused.status, refused.code.as_str()),
                (409, "cast_recovering"),
                "{scenario}"
            );
            assert_eq!(refused.extra["recovery"]["phase"], "recovering");
            let recovery_id = refused.extra["recovery"]["id"].as_u64().unwrap();
            let held = host.snapshot();
            assert_eq!(held["current_item"]["id"], "song-one");
            assert_eq!(held["playback_generation"], snap["playback_generation"]);
            assert!(!held["cast"]["auto_reconnect"].is_null());
            // Choosing local playback ends the recovery without advancing.
            host.post(
                "/api/player/cast-recovery",
                json!({"action":"local","recovery_id":recovery_id}),
            )
            .unwrap();
            let local = host
                .wait(|s| s["cast"]["auto_reconnect"].is_null() && s["cast"]["phase"] == "idle");
            assert_eq!(
                local["current_item"]["id"], "song-one",
                "unexpected natural advance: {scenario}"
            );
            assert_eq!(local["media_output"]["target"], "local");
            // The explicit Next then advances locally and never reaches the receiver.
            host.post(
                "/api/player/next",
                json!({"playback_generation":local["playback_generation"]}),
            )
            .unwrap();
            let next = host.wait(|s| s["current_item"]["id"] == "song-two");
            // The local choice records its handback for song-one's program; it
            // only applies while that program is current, never to song-two.
            let handback = &next["cast"]["resume"];
            assert_eq!(handback["item_id"], "song-one", "{scenario}: {handback}");
            assert_eq!(
                handback["playback_generation"],
                local["playback_generation"]
            );
            assert_ne!(handback["playback_generation"], next["playback_generation"]);
            assert_eq!(receiver.state.lock().unwrap().uri, old_uri);
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn hung_poll_is_interrupted_by_command_and_recovers_within_deadline() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for delay in [1500, 2500, 3500] {
        slow_receiver_keeps_session_and_changes_program(delay);
    }
    let host = Host::new();
    let receiver = Receiver::new();
    host.connect_file(receiver.renderer());
    host.wait(|s| s["cast"]["duration"] == 120.0);
    let polls = {
        let mut state = receiver.state.lock().unwrap();
        state.hang = true;
        state
            .actions
            .iter()
            .filter(|a| *a == "GetTransportInfo")
            .count()
    };
    let began = Instant::now();
    host.wait(|_| {
        receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| *a == "GetTransportInfo")
            .count()
            > polls
    });
    let command = Instant::now();
    let timed_out = host.command("pause");
    assert_eq!(timed_out["cast"]["error_code"], "timeout");
    // The approved 4s command timeout replaces the old 2s timeout.
    assert!(command.elapsed() < Duration::from_millis(4600));
    host.wait(|s| s["cast"]["phase"] == "recovering");
    // The in-flight command can now consume 4s before the next monitor reply.
    assert!(began.elapsed() < Duration::from_secs(12));
    host.wait(|s| s["cast"]["phase"] == "recovering" && s["cast"]["connected"] == false);
    assert!(began.elapsed() < Duration::from_secs(15));
    assert_eq!(
        host.snapshot()["cast"]["error_code"],
        "cast_receiver_unreachable"
    );
    drop(host);
    // A hung monitor must not delay Next's AppState transition or URI work.
    let host = Host::new();
    receiver.state.lock().unwrap().hang = false;
    host.connect_file(receiver.renderer());
    host.wait(|s| s["cast"]["duration"] == 120.0);
    let polls = {
        let mut state = receiver.state.lock().unwrap();
        state.hang = true;
        state
            .actions
            .iter()
            .filter(|a| *a == "GetTransportInfo")
            .count()
    };
    host.wait(|_| {
        receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| *a == "GetTransportInfo")
            .count()
            > polls
    });
    // A real command timeout must release busy and the worker's queue, even
    // though the receiver keeps the abandoned TCP connection open.
    let timeout_started = Instant::now();
    let timed_out = host.command("pause");
    assert_eq!(timed_out["cast"]["error_code"], "timeout");
    assert_eq!(timed_out["cast"]["busy"], false);
    assert!(timeout_started.elapsed() < Duration::from_millis(4600));
    let began = Instant::now();
    host.post(
        "/api/cast/command",
        json!({"action":"next", "playback_generation":host.snapshot()["playback_generation"]}),
    )
    .unwrap();
    host.wait(|s| s["current_item"]["id"] == "song-two");
    assert!(
        began.elapsed() < Duration::from_millis(600),
        "Next waited for the hung poll"
    );
    let cancel = Instant::now();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert!(cancel.elapsed() < Duration::from_secs(3));
}

fn slow_receiver_keeps_session_and_changes_program(delay_ms: u64) {
    let host = Host::new();
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().response_delay = Duration::from_millis(delay_ms);
    // This timing budget includes SOAP Pause/Play on the same file URI.
    host.connect_file(receiver.renderer());
    // Three complete real SOAP poll pairs, not a sleep followed by one lucky
    // snapshot. Every observed snapshot must retain the session and ownership.
    let assert_active = |s: &Value| {
        assert_eq!(s["cast"]["phase"], "active", "{delay_ms}ms: {}", s["cast"]);
        assert_eq!(s["cast"]["owns_playback"], true);
        assert!(
            s["cast"]["error_code"].is_null(),
            "{delay_ms}ms: {}",
            s["cast"]
        );
    };
    let completed_polls = || {
        receiver
            .state
            .lock()
            .unwrap()
            .completed
            .iter()
            .filter(|a| *a == "GetPositionInfo")
            .count()
    };
    // Only the new 3.5s case needs per-pair waits (>20s for three pairs).
    // Existing cases keep the combined 20s deadline for all three pairs.
    let first_count = if delay_ms == 3500 { 1 } else { 3 };
    for count in first_count..=3 {
        host.wait(|s| {
            assert_active(s);
            completed_polls() >= count
        });
    }
    let paused = host.command("pause");
    assert_active(&paused);
    assert_eq!(paused["cast"]["is_paused"], true);
    assert_eq!(paused["cast"]["receiver_state"], "paused");
    let resumed = host.command("play");
    assert_active(&resumed);
    assert_eq!(resumed["cast"]["is_paused"], false);
    let baseline = completed_polls();
    // Verify monitoring still progresses after controls, not only that busy
    // cleared before an abandoned slow request could back up the receiver.
    for count in 1..=3 {
        host.wait(|s| {
            assert_active(s);
            completed_polls() >= baseline + count
        });
    }
    let next = host.command("next");
    assert_active(&next);
    assert_eq!(next["current_item"]["id"], "song-two");
    host.wait(|s| s["cast"]["duration"] == 120.0);
    {
        let mut state = receiver.state.lock().unwrap();
        state.position = 119;
        state.state = "STOPPED";
    }
    if delay_ms == 3500 {
        // This new case needs two monitor replies plus the next start's SOAP
        // sequence (>20s total). Bound observation and startup separately;
        // retain the original combined deadline for the existing cases.
        host.wait(|s| {
            assert_ne!(s["cast"]["phase"], "recovering");
            assert_ne!(s["cast"]["phase"], "idle");
            assert!(s["cast"]["error_code"].is_null());
            s["current_item"]["id"] == "song-three"
        });
    }
    let next = host.wait(|s| {
        assert_ne!(s["cast"]["phase"], "recovering");
        assert_ne!(s["cast"]["phase"], "idle");
        s["current_item"]["id"] == "song-three" && s["cast"]["phase"] == "active"
    });
    assert_eq!(next["cast"]["operation_id"], 1);
    assert!(next["cast"]["error_code"].is_null());
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn playlist_program_changes_keep_receiver_session() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for action in ["defer", "set", "front", "remove", "reset"] {
        let host = Host::new();
        let receiver = Receiver::new();
        host.connect(receiver.renderer());
        let before = with_app(|app| app.native_core_snapshot()).unwrap();
        let request = match action {
            "defer" => AppStateRequest::DeferCurrentItem {
                schema_version: 1,
                item_id: "song-one".into(),
                expected_item_incarnation_id: before.current_item.unwrap().item_incarnation_id,
                expected_playback_generation: before.playback_generation,
                expected_playlist_item_ids: before.playlist.iter().map(|i| i.id.clone()).collect(),
                target_index: 1,
                reset_av_delay: false,
                now: 4.0,
            },
            "set" => AppStateRequest::SetCurrentItem {
                expected_queue_version: None,
                schema_version: 1,
                item_id: Some("song-two".into()),
                reset_av_delay: false,
                now: 4.0,
            },
            "front" => AppStateRequest::MoveToFront {
                expected_queue_version: None,
                schema_version: 1,
                item_id: "song-two".into(),
                reset_av_delay: false,
                now: 4.0,
            },
            "reset" => AppStateRequest::ResetPlayer {
                schema_version: 1,
                now: 4.0,
            },
            _ => AppStateRequest::RemoveItem {
                reset_av_delay: false,
                expected_queue_version: None,
                schema_version: 1,
                item_id: "song-one".into(),
                now: 4.0,
            },
        };
        assert!(crate::execute_app_state(request).error().is_none());
        // next's queue authority advances a removed current item to the next
        // cached item. T5 must retain the connection for that program change.
        let snap = host.wait(|s| {
            s["cast"]["generation"].as_u64().unwrap() >= 2 && s["cast"]["phase"] == "active"
        });
        assert_eq!(
            snap["current_item"]["id"],
            if action == "reset" {
                "song-one"
            } else {
                "song-two"
            },
            "{action}"
        );
        assert_eq!(snap["cast"]["operation_id"], 1);
        assert_eq!(snap["cast"]["owns_playback"], true);
        assert!(snap["cast"]["resume"].is_null());
        if matches!(action, "set" | "remove") {
            let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
            let report = trace.report();
            assert_eq!(
                report.diagnostics()["cast"]["output"]["entered_by"],
                "manual_select"
            );
            assert_eq!(
                report.diagnostics()["cast"]["previous_output"]["ended_by"],
                "manual"
            );
        }
        assert!(
            receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .filter(|a| *a == "SetAVTransportURI")
                .count()
                >= 2
        );
    }
    let host = Host::new();
    let receiver = Receiver::new();
    host.post(
        "/api/playlist/clear",
        json!({"expected_queue_version":host.snapshot()["queue_version"]}),
    )
    .unwrap();
    host.queue_song("uncached", 120);
    host.queue_song("next-pending", 120);
    host.connect(receiver.renderer());
    let active = host.snapshot();
    let connection = &active["cast_connection"]["output"]["target_room_id"];
    assert!(connection.is_string());
    host.post(
        "/api/playlist/remove",
        json!({"item_id":"song-one","expected_queue_version":active["queue_version"]}),
    )
    .unwrap();
    let waiting = host.wait(|s| s["media_output"]["waiting_reason"] == "cache");
    assert_eq!(waiting["current_item"]["id"], "uncached");
    assert_eq!(
        &waiting["cast_connection"]["output"]["target_room_id"],
        connection
    );
    let incarnation = waiting["current_item"]["item_incarnation_id"]
        .as_str()
        .unwrap();
    let attempt =
        crate::app_state::begin_cache_attempt_for_runtime("uncached", incarnation).unwrap();
    assert!(
        crate::execute_app_state(AppStateRequest::ApplyCacheEvent {
            schema_version: 1,
            item_id: "uncached".into(),
            cache_attempt_token: attempt.cache_attempt_token,
            event: crate::app_state::CacheEvent::Failed {
                message: "fixture".into()
            },
            now: 4.0
        })
        .error()
        .is_none()
    );
    let failed = host.wait(|s| s["media_output"]["waiting_reason"] == "cache_failed");
    assert_eq!(failed["media_output"]["last_error"], "cast_cache_failed");
    let remote = with_app(|app| app.native_snapshot(false)).unwrap();
    assert_eq!(remote["media_output"]["waiting_reason"], "cache_failed");
    assert_eq!(remote["media_output"]["last_error"], "cast_cache_failed");
    assert_eq!(failed["cast"]["connected"], true);
    host.post(
        "/api/player/next",
        json!({"playback_generation":failed["playback_generation"]}),
    )
    .unwrap();
    let next = host.wait(|s| {
        s["current_item"]["id"] == "next-pending" && s["media_output"]["waiting_reason"] == "cache"
    });
    host.cache_song("next-pending", false);
    let resumed = host.wait(|s| {
        s["media_output"]["status"] == "streaming" && !s["cast"]["busy"].as_bool().unwrap()
    });
    assert_eq!(resumed["current_item"]["id"], next["current_item"]["id"]);
    assert_eq!(
        &resumed["cast_connection"]["output"]["target_room_id"],
        connection
    );
    assert!(resumed["media_output"]["last_error"].is_null());

    host.queue_song("replace-while-waiting", 120);
    host.command("next");
    host.wait(|s| s["media_output"]["waiting_reason"] == "cache");
    let old_uri = receiver.state.lock().unwrap().uri.clone();
    let replacement = Receiver::new();
    host.connect(replacement.renderer());
    let moved = host.wait(|s| s["media_output"]["waiting_reason"] == "cache");
    assert_ne!(
        &moved["cast_connection"]["output"]["target_room_id"],
        connection
    );
    host.cache_song("replace-while-waiting", false);
    host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    assert!(replacement.state.lock().unwrap().uri.is_some());
    assert_eq!(receiver.state.lock().unwrap().uri, old_uri);

    host.queue_song("disconnect-while-waiting", 120);
    host.command("next");
    host.wait(|s| s["media_output"]["waiting_reason"] == "cache");
    let last_uri = replacement.state.lock().unwrap().uri.clone();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    host.cache_song("disconnect-while-waiting", false);
    assert_eq!(host.snapshot()["cast"]["connected"], false);
    assert_eq!(replacement.state.lock().unwrap().uri, last_uri);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn corrupt_preferences_do_not_block_cast_and_emit_safe_diagnostic() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, true);
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    assert_eq!(host.snapshot()["cast"]["owns_playback"], true);
    assert!(host.snapshot()["cast"]["error_code"].is_null());
    assert_eq!(
        std::fs::read(host.context.directory.join("cast-devices.json")).unwrap(),
        b"{broken"
    );
    let diagnostics = with_app(|app| Ok(app.native_diagnostics()))
        .unwrap()
        .to_string();
    assert!(diagnostics.contains("cast_preferences_write_failed"));
    assert!(!diagnostics.contains("127.0.0.1"));
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn live_seek_uses_actual_keyframe_for_receiver_position_and_local_resume() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    let receiver = Receiver::new();
    // Replace only this newly created test cache, before it is pinned.
    let item = with_app(|app| Ok(app.native_core_snapshot()?.current_item.unwrap())).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/native_host/cast_session/fixtures/keyframes-30s.mp4");
    let video = host
        .context
        .cache_root
        .join(item.video_media_url.strip_prefix("/media/").unwrap());
    let audio = host.context.cache_root.join(
        item.audio_variants[0]["audio_url"]
            .as_str()
            .unwrap()
            .strip_prefix("/media/")
            .unwrap(),
    );
    std::fs::copy(&source, video).unwrap();
    std::fs::copy(source.with_file_name("audio-30s.m4a"), audio).unwrap();
    receiver.state.lock().unwrap().duration = 30;
    host.connect_file(receiver.renderer());
    host.post("/api/cast/command", json!({"action":"seek-absolute", "target_seconds":21, "playback_generation":host.snapshot()["playback_generation"]})).unwrap();
    host.wait(|s| s["cast"]["busy"] == false);
    let key = host.snapshot()["cast"]["selected"]
        .as_str()
        .unwrap()
        .to_owned();
    mode(&host, &key, "live");
    host.wait(|s| s["cast"]["busy"] == false && s["cast"]["phase"] == "active");
    receiver.state.lock().unwrap().position = 5;
    host.wait(|s| s["cast"]["position"] == 25.0);
    host.post("/api/cast/disconnect", json!({})).unwrap();
    let result = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert_eq!(result["cast"]["resume"]["position"], 25.0);
}

#[test]
fn registered_remote_can_control_but_cannot_manage_cast() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let token = with_app(|app| app.native_join_remote("", "registered-phone".into())).unwrap();
    let remote = Identity {
        token,
        loopback: false,
        client: "remote".into(),
    };
    for (path, body, method) in [
        ("/api/cast/discover", json!({}), Method::POST),
        ("/api/cast/connect", json!({}), Method::POST),
        ("/api/cast/disconnect", json!({}), Method::POST),
        ("/api/cast/report", json!({}), Method::GET),
        (
            "/api/cast/command",
            json!({"command":"cast.set_device_mode"}),
            Method::POST,
        ),
        (
            "/api/cast/command",
            json!({"command":"cast.set_device_learning"}),
            Method::POST,
        ),
    ] {
        assert_eq!(
            route(&host.context, &remote, &method, path, &body)
                .unwrap_err()
                .code,
            "forbidden"
        );
    }
    with_app(|app| {
        let state = &mut app.native().cast;
        state.owns_playback = true;
        state.phase = Phase::Active;
        state.worker_started = true;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        route(
            &host.context,
            &remote,
            &Method::POST,
            "/api/cast/command",
            &json!({"action":"pause", "playback_generation":host.snapshot()["playback_generation"]})
        )
        .unwrap()["accepted"],
        true
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn destructive_session_changes_exit_with_explicit_reason_and_clear_queue_retains_cast() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for action in [
        "clear_current",
        "begin",
        "discard",
        "reset_runtime",
        "restore",
        "clear_queue",
    ] {
        let host = Host::new();
        let receiver = Receiver::new();
        host.connect(receiver.renderer());
        let archive = crate::app_state::SessionArchiveSeed {
            file_name: "next.json".into(),
            session_started_at: 5.0,
            items: Vec::new(),
        };
        let request = match action {
            "clear_current" => AppStateRequest::SetCurrentItem {
                expected_queue_version: None,
                schema_version: 1,
                item_id: None,
                reset_av_delay: false,
                now: 5.0,
            },
            "begin" => AppStateRequest::BeginSession {
                schema_version: 1,
                new_session: archive,
                now: 5.0,
            },
            "discard" => AppStateRequest::DiscardBackup {
                schema_version: 1,
                new_session: archive,
                now: 5.0,
            },
            "reset_runtime" => AppStateRequest::ResetRuntime {
                schema_version: 1,
                new_session: archive,
                now: 5.0,
            },
            "restore" => AppStateRequest::RestoreBackup {
                schema_version: 1,
                reset_av_delay: false,
                now: 5.0,
            },
            _ => AppStateRequest::ClearPlaylist {
                expected_queue_version: None,
                schema_version: 1,
                now: 5.0,
            },
        };
        assert!(crate::execute_app_state(request).error().is_none());
        if action == "clear_queue" {
            thread::sleep(Duration::from_millis(150));
            assert_eq!(host.snapshot()["cast"]["phase"], "active");
            assert_eq!(host.snapshot()["current_item"]["id"], "song-one");
        } else if action == "clear_current" {
            // Clearing the current program inside this session now keeps its registration.
            let waiting = host.wait(|s| s["media_output"]["waiting_reason"] == "song");
            assert_eq!(waiting["cast"]["connected"], true);
            assert_eq!(waiting["cast"]["owns_playback"], false);
            assert!(waiting["cast"]["error_code"].is_null());
        } else {
            let snap = host.wait(|s| s["cast"]["phase"] == "idle");
            assert_eq!(snap["cast"]["owns_playback"], false);
            assert_eq!(
                snap["cast"]["error_code"],
                if action == "restore" {
                    "cast_media_unavailable"
                } else {
                    "cast_queue_finished"
                }
            );
        }
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION"]
fn real_cast_and_mode_write_leave_checkpoint_readable_by_legacy_seed() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    let receiver = Receiver::new();
    host.connect(receiver.renderer());
    let key = host.snapshot()["cast"]["selected"]
        .as_str()
        .unwrap()
        .to_owned();
    mode(&host, &key, "file");
    let checkpoint = std::fs::read(host.context.directory.join("host-state.json")).unwrap();
    let saved: Value = serde_json::from_slice(&checkpoint).unwrap();
    let _: crate::app_state::AppStateSeed = serde_json::from_value(saved["state"].clone()).unwrap();
    assert!(!String::from_utf8_lossy(&checkpoint).contains("\"cast"));
    let prefs = std::fs::read_to_string(host.context.directory.join("cast-devices.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&prefs).unwrap()["devices"][&key]["mode"],
        "file"
    );
    for private in ["Fixture TV", "127.0.0.1", "uuid:cast-fixture"] {
        assert!(!prefs.contains(private));
    }
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert!(
        crate::native_host_storage::NativeHostStorage::inspect(&host.context.directory)
            .unwrap()
            .is_some()
    );
}

// Stabilization item 2 (WebKit ios_output_ui "intent false"): after a failed
// output hands playback back (seek + play), the Host may still report the
// held/seeking local player as paused before it applies that play. A second
// output attempt must not capture that stale pause and hand back seek + pause.
#[test]
fn second_output_attempt_keeps_the_published_resume_intent_over_a_stale_pause() {
    if std::env::var_os("BILIKARA_TEST_CAST_ABSENCE_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_host::cast_session::tests::round1::second_output_attempt_keeps_the_published_resume_intent_over_a_stale_pause",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BILIKARA_TEST_CAST_ABSENCE_CHILD", "1")
            .env_remove("BILIKARA_TEST_CAST_COMPANION")
            .env_remove("BILIKARA_TEST_LIBAV_COMPANION")
            .env_remove("BILIKARA_LIBAV_COMPANION")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    start_local_playback(&host);
    let receiver = Receiver::new();
    discover(&host, &receiver);
    host.post(
        "/api/purek/prepare",
        json!({"url":format!("http://{}/description", receiver.address)}),
    )
    .unwrap();
    host.post("/api/cast/connect", json!({})).unwrap();
    let first = host.wait(|s| {
        s["cast"]["error_code"] == "cast_backend_unavailable" && s["cast"]["busy"] == false
    });
    assert_eq!(first["cast"]["resume"]["is_paused"], false);
    let head = first["player_control_command"].clone();
    assert_eq!(head["action"], "seek-absolute");
    // The page applies the handback seek and reports the momentarily paused
    // player before the queued play has been applied and acknowledged.
    let snapshot = host.snapshot();
    host.post(
        "/api/player/status",
        json!({
            "playback_generation":snapshot["playback_generation"],"item_id":snapshot["current_item"]["id"],
            "status_sequence":2,"observed_phase":"paused","is_paused":true,
            "current_time":3.0,"duration":120.0
        }),
    )
    .unwrap();
    assert_eq!(host.snapshot()["player_status"]["is_paused"], true);
    // The user switches the output to DLNA again; the pipeline still fails.
    host.post("/api/cast/output", json!({"enabled":true}))
        .unwrap();
    let second = host.wait(|s| {
        s["cast"]["error_code"] == "cast_backend_unavailable"
            && s["cast"]["busy"] == false
            && s["player_control_command"]["seq"].as_u64() > head["seq"].as_u64()
    });
    assert_eq!(
        second["cast"]["resume"]["is_paused"], false,
        "the second handback must restore the published play intent, not the stale pause"
    );
    assert_eq!(second["player_control_command"]["action"], "seek-absolute");
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
}

// Stabilization item 2, second pattern: after the handback has been applied,
// WebKit's split player can briefly observe "paused" while playback is still
// intended. Capture follows the reported logical intent, not that hold; a real
// pause (intent false) is still handed back as a pause.
#[test]
fn output_attempt_captures_logical_play_intent_over_a_transient_hold() {
    if std::env::var_os("BILIKARA_TEST_CAST_ABSENCE_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_host::cast_session::tests::round1::output_attempt_captures_logical_play_intent_over_a_transient_hold",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BILIKARA_TEST_CAST_ABSENCE_CHILD", "1")
            .env_remove("BILIKARA_TEST_CAST_COMPANION")
            .env_remove("BILIKARA_TEST_LIBAV_COMPANION")
            .env_remove("BILIKARA_LIBAV_COMPANION")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    start_local_playback(&host);
    let receiver = Receiver::new();
    discover(&host, &receiver);
    host.post(
        "/api/purek/prepare",
        json!({"url":format!("http://{}/description", receiver.address)}),
    )
    .unwrap();
    host.post("/api/cast/connect", json!({})).unwrap();
    host.wait(|s| {
        s["cast"]["error_code"] == "cast_backend_unavailable" && s["cast"]["busy"] == false
    });
    let mut sequence = 1;
    let mut report = |paused: bool, intent: bool, time: f64| {
        sequence += 1;
        let s = host.snapshot();
        host.post(
            "/api/player/status",
            json!({
                "playback_generation":s["playback_generation"],"item_id":s["current_item"]["id"],
                "status_sequence":sequence,"observed_phase":if paused {"paused"} else {"playing"},
                "is_paused":paused,"play_intent":intent,"current_time":time,"duration":120.0
            }),
        )
        .unwrap();
    };
    // The page applies and acknowledges the handback, then reports playing.
    while let Some(seq) = host.snapshot()["player_control_command"]["seq"].as_u64() {
        host.post("/api/player/control-ack", json!({"seq":seq}))
            .unwrap();
    }
    report(false, true, 3.5);
    // A transient hold: observed paused while playback is intended.
    report(true, true, 4.0);
    for expected_paused in [false, true] {
        let before = host.snapshot()["player_control_command"]["seq"].as_u64();
        host.post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
        if expected_paused {
            assert_silent_reopen(&host, &receiver, 4.5);
            continue;
        }
        let after = host.wait(|s| {
            s["cast"]["error_code"] == "cast_backend_unavailable"
                && s["cast"]["busy"] == false
                && s["player_control_command"]["seq"].as_u64() > before
        });
        assert_eq!(
            after["cast"]["resume"]["is_paused"], expected_paused,
            "handback must follow the reported intent"
        );
        while let Some(seq) = host.snapshot()["player_control_command"]["seq"].as_u64() {
            host.post("/api/player/control-ack", json!({"seq":seq}))
                .unwrap();
        }
        report(false, true, 4.2);
        // A real user pause: both observation and intent say paused.
        report(true, false, 4.5);
    }
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
}

// A real pause claims playback without starting a backend or handing the
// song back again. Even a Host without the companion can hold this state.
fn assert_silent_reopen(host: &Host, receiver: &Receiver, at: f64) {
    let held = host.wait(|s| s["cast"]["owns_playback"] == true && s["cast"]["busy"] == false);
    assert_eq!(held["cast"]["is_paused"], true);
    assert_eq!(held["cast"]["position"], at);
    assert!(held["cast"]["error_code"].is_null());
    assert_eq!(held["cast"]["resume_pending"], false);
    assert!(held["player_control_command"].is_null());
    assert_eq!(endpoint::count(receiver, "Play"), 0);
}

// P10-stab review F1: the handback (seek + play) is applied and acknowledged,
// then the user pauses before any other status report. That intent-bearing
// report must end the handback's authority, so the next capture is a pause.
// An observation-only report (no play_intent) cannot separate that pause from
// a transient hold and keeps the published handback.
#[test]
fn user_pause_right_after_an_applied_handback_is_captured() {
    if std::env::var_os("BILIKARA_TEST_CAST_ABSENCE_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_host::cast_session::tests::round1::user_pause_right_after_an_applied_handback_is_captured",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BILIKARA_TEST_CAST_ABSENCE_CHILD", "1")
            .env_remove("BILIKARA_TEST_CAST_COMPANION")
            .env_remove("BILIKARA_TEST_LIBAV_COMPANION")
            .env_remove("BILIKARA_LIBAV_COMPANION")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for with_intent in [true, false] {
        let host = Host::new();
        start_local_playback(&host);
        let receiver = Receiver::new();
        discover(&host, &receiver);
        host.post(
            "/api/purek/prepare",
            json!({"url":format!("http://{}/description", receiver.address)}),
        )
        .unwrap();
        host.post("/api/cast/connect", json!({})).unwrap();
        let first = host.wait(|s| {
            s["cast"]["error_code"] == "cast_backend_unavailable" && s["cast"]["busy"] == false
        });
        assert_eq!(first["cast"]["resume"]["is_paused"], false);
        // The page applies and acknowledges the whole handback.
        while let Some(seq) = host.snapshot()["player_control_command"]["seq"].as_u64() {
            host.post("/api/player/control-ack", json!({"seq":seq}))
                .unwrap();
        }
        // The first report after it is the user's own pause.
        let s = host.snapshot();
        let mut status = json!({
            "playback_generation":s["playback_generation"],"item_id":s["current_item"]["id"],
            "status_sequence":2,"observed_phase":"paused","is_paused":true,
            "current_time":3.2,"duration":120.0
        });
        if with_intent {
            status["play_intent"] = json!(false);
        }
        host.post("/api/player/status", status).unwrap();
        let before = host.snapshot()["player_control_command"]["seq"].as_u64();
        host.post("/api/cast/output", json!({"enabled":true}))
            .unwrap();
        if with_intent {
            assert_silent_reopen(&host, &receiver, 3.2);
            host.post("/api/cast/output", json!({"enabled":false}))
                .unwrap();
        }
        let second = host.wait(|s| {
            (with_intent || s["cast"]["error_code"] == "cast_backend_unavailable")
                && s["cast"]["busy"] == false
                && s["player_control_command"]["seq"].as_u64() > before
        });
        if with_intent {
            assert_eq!(second["cast"]["resume"]["position"], 3.2);
            assert_eq!(second["player_control_command"]["play_intent"], false);
        }
        assert_eq!(
            second["cast"]["resume"]["is_paused"], with_intent,
            "intent-bearing user pause after the handback must be kept (with_intent={with_intent})"
        );
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    }
}
