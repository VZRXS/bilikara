// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::native_host::native_output::controller::{
    BackgroundSound, background_song, background_sound, enter_background, leave_background,
};
use bilikara_rust::account_stats::Playback::{self, Idle, Playing, Unknown};

fn output() -> Playback {
    with_app(|app| Ok(app.stats_output())).unwrap()
}
fn rows() -> Vec<(String, bool, bool)> {
    with_app(|app| {
        Ok(app
            .stats_v2_store()
            .unwrap()
            .room
            .rows
            .values()
            .map(|p| (p.event_id.clone(), p.qualified, p.ended_ms.is_some()))
            .collect())
    })
    .unwrap()
}
fn cycle() -> u64 {
    with_app(|app| Ok(app.stats_v2_store().unwrap().idle.cycle)).unwrap()
}
fn claim(host: &Host) -> u64 {
    let snap = host.snapshot();
    let g = snap["playback_generation"].as_u64().unwrap();
    let item = &snap["current_item"];
    let reply=host.post("/api/player/claim-program", json!({"playback_generation":g,
        "item_incarnation_id":item["item_incarnation_id"],"artifact_set_id":item["artifact_set_id"]})).unwrap();
    assert_eq!(reply["claimed"], true);
    g
}
fn status(host: &Host, g: u64, seq: u64, at: f64, paused: bool) {
    host.post(
        "/api/player/status",
        json!({"item_id":"song-one","playback_generation":g,
        "status_sequence":seq,"observed_phase":if paused {"paused"}else{"playing"},
        "is_paused":paused,"current_time":at,"duration":120,"play_intent":!paused}),
    )
    .unwrap();
}
fn playing() -> (Host, u64) {
    let host = super::stats_routes::stats_host();
    with_app(|app| {
        app.stats_attach(
            std::sync::mpsc::sync_channel(1).0,
            std::sync::mpsc::sync_channel(1).0,
        );
        Ok(())
    })
    .unwrap();
    let g = claim(&host);
    status(&host, g, 1, 24.0, false);
    assert_eq!(output(), Playing);
    assert_eq!(cycle(), 1);
    (host, g)
}
fn take_over(host: &Host, g: u64, paused: bool) -> u64 {
    let operation = cast_for_recovery(host);
    with_app(|app| {
        let state = &mut app.native().cast;
        state.phase = Phase::Connecting;
        state.duration = 120.;
        state.position = 74.;
        state.delivered = false;
        Ok(())
    })
    .unwrap();
    assert_eq!(output(), Unknown);
    with_app(|app| {
        let state = &mut app.native().cast;
        state.phase = Phase::Active;
        state.paused = paused;
        state.delivered = true;
        state.handback_position = Some(56.);
        app.native_cast_observation(operation, g)
    })
    .unwrap();
    assert_eq!(output(), if paused { Idle } else { Playing });
    assert_eq!(host.snapshot()["player_status"]["current_time"], 74.);
    assert!(
        !rows()[0].1,
        "the displayed estimate is already over half, the receiver is not"
    );
    operation
}
#[test]
fn stats_loss_handback_playing_and_paused_abandon_and_replay_one_performance() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for pause in [false, true] {
        let (host, g) = playing();
        let original = rows();
        let operation = take_over(&host, g, pause);
        worker::restore(operation, Some("cast_receiver_unreachable".into()));
        assert_eq!(output(), Unknown);
        let id = recovery_id(&host);
        worker_takes_request(true);
        host.post(
            "/api/player/cast-recovery",
            json!({"action":"local","recovery_id":id}),
        )
        .unwrap();
        let control = &host.snapshot()["player_control_command"];
        assert_eq!(control["target_seconds"], 56.);
        assert_eq!(control["play_intent"], !pause);
        assert_eq!(output(), Unknown);
        ack_commands(&host);
        status(&host, g, 2, 56., pause);
        assert_eq!(output(), if pause { Idle } else { Playing });
        status(&host, g, 3, 59.9, false);
        assert_eq!(rows(), original);
        status(&host, g, 4, 60., false);
        status(&host, g, 5, 56., false);
        status(&host, g, 6, 61., false);
        assert_eq!(cycle(), 1);
        host.post("/api/player/next", json!({"playback_generation":g}))
            .unwrap();
        assert_eq!(rows(), vec![(original[0].0.clone(), true, true)]);
        assert_eq!(output(), Idle);
    }
}
#[test]
fn stats_network_wait_retry_and_receiver_resume_keep_the_same_cycle() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let operation = take_over(&host, g, false);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    with_app(|app| {
        let state = &mut app.native().cast;
        state.pending.take();
        state.reconnect.as_mut().unwrap().deadline = Instant::now();
        Ok(())
    })
    .unwrap();
    worker::restore(operation, Some("timeout".into()));
    assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");
    assert_eq!(output(), Unknown);
    let id = recovery_id(&host);
    worker_takes_request(true);
    host.post(
        "/api/player/cast-recovery",
        json!({"action":"retry","recovery_id":id}),
    )
    .unwrap();
    assert_eq!(output(), Unknown);
    // Simulate the renderer's first confirmed delivery after the wake.
    let new = cast_for_recovery(&host);
    with_app(|app| {
        let state = &mut app.native().cast;
        state.error_code = None;
        state.phase = Phase::Active;
        state.delivered = true;
        state.position = 60.;
        state.duration = 120.;
        app.native_cast_observation(new, g)
    })
    .unwrap();
    assert_eq!(output(), Playing);
    assert_eq!(cycle(), 1);
    assert!(rows()[0].1);
}
#[test]
fn stats_receiver_poll_uses_the_worker_loss_anchor_even_when_display_is_ahead() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let id = rows()[0].0.clone();
    let operation = take_over(&host, g, false);
    for anchor in [56., 60.] {
        with_app(|app| {
            app.native().cast.handback_position = None;
            worker::test_receiver_poll(app, operation, anchor)
        })
        .unwrap();
        assert_eq!(host.snapshot()["player_status"]["current_time"], 74.);
        assert_performance(&id, anchor >= 60.);
    }
}

#[test]
fn stats_next_fences_old_loss_and_late_receiver_observation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let operation = take_over(&host, g, false);
    host.post("/api/player/next", json!({"playback_generation":g}))
        .unwrap();
    // Next commits just before the previous receiver reports the loss.
    with_app(|app| {
        assert!(matches!(
            app.native().cast.control.take(),
            Some(Control::Next)
        ));
        Ok(())
    })
    .unwrap();
    worker::advance(operation, g).unwrap();
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    assert!(with_app(|app| app.native_cast_observation(operation, g)).is_err());
    assert_ne!(host.snapshot()["current_item"]["id"], "song-one");
    assert_eq!(rows().len(), 1);
    assert!(!rows()[0].1);
    assert!(rows()[0].2);
    assert_ne!(output(), Playing);
}

#[test]
fn stats_live_receiver_uses_the_loss_anchor_and_never_advances_during_recovery() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let operation = take_over(&host, g, false);
    for (phase, source, expected) in [
        (Phase::Active, None, false),
        (Phase::Active, Some(59.), false),
        (Phase::Recovering, Some(65.), false),
        (Phase::Active, Some(60.), true),
    ] {
        with_app(|app| {
            let state = &mut app.native().cast;
            state.handback_position = None;
            state.phase = phase;
            state.position = if source == Some(60.) { 45. } else { 90. };
            app.native_cast_observation_at(operation, g, source)
        })
        .unwrap();
        assert_eq!(rows()[0].1, expected);
    }
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    assert_eq!(output(), Unknown);
}

fn threshold() -> bool {
    with_app(|app| {
        let snapshot = app.native_core_snapshot()?;
        assert_eq!(snapshot.session_played.len(), 1);
        Ok(snapshot.session_played[0].threshold_reached)
    })
    .unwrap()
}
fn assert_performance(id: &str, qualified: bool) {
    assert_eq!(
        (threshold(), rows()),
        (qualified, vec![(id.to_owned(), qualified, false)])
    );
    assert_eq!(cycle(), 1);
}
fn recover(host: &Host, g: u64, pause: bool, wait: bool) {
    let operation = take_over(host, g, pause);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    if wait {
        with_app(|app| {
            let state = &mut app.native().cast;
            state.pending.take();
            state.reconnect.as_mut().unwrap().deadline = Instant::now();
            Ok(())
        })
        .unwrap();
        worker::restore(operation, Some("timeout".into()));
        assert_eq!(host.snapshot()["cast"]["phase"], "waiting_network");
    }
    assert_eq!(
        host.snapshot()["player_control_command"]["target_seconds"],
        56.
    );
    assert_eq!(output(), Unknown);
}
fn hold(host: &Host, g: u64, seq: u64, transition: bool) {
    host.post(
        "/api/player/status",
        json!({"item_id":"song-one","playback_generation":g,
       "status_sequence":seq,"observed_phase":"ready-paused","is_paused":true,
       "current_time":80.,"duration":120,"play_intent":!transition,"transition_hold":transition}),
    )
    .unwrap();
    assert_eq!(output(), Unknown);
}

#[test]
fn stats_confirmed_web_handback_counts_while_reconnecting_or_waiting() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for wait in [false, true] {
        let (host, g) = playing();
        let id = rows()[0].0.clone();
        recover(&host, g, false, wait);
        // The previous display position must not qualify before the seek ACK.
        status(&host, g, 2, 85., false);
        assert_eq!(output(), Unknown);
        assert_performance(&id, false);
        ack_commands(&host);
        assert_eq!(output(), Unknown);
        status(&host, g, 3, 56., false);
        let confirmed = output();
        hold(&host, g, 4, true);
        hold(&host, g, 5, false);
        status(&host, g, 6, 59.9, false);
        assert_performance(&id, false);
        status(&host, g, 7, 60., false);
        assert_performance(&id, true);
        assert_eq!(confirmed, Playing);
        assert!(with_app(|app| Ok(app.native().cast.reconnect.is_some())).unwrap());
        // Reacquisition first has no delivery. Crossing again uses the same event.
        let operation = cast_for_recovery(&host);
        with_app(|app| {
            let state = &mut app.native().cast;
            state.phase = Phase::Connecting;
            state.delivered = false;
            state.error_code = None;
            Ok(())
        })
        .unwrap();
        assert_eq!(output(), Unknown);
        for at in [56., 61.] {
            with_app(|app| {
                let state = &mut app.native().cast;
                state.phase = Phase::Active;
                state.delivered = true;
                state.duration = 120.;
                state.position = at;
                state.handback_position = Some(at);
                app.native_cast_observation(operation, g)
            })
            .unwrap();
            assert_eq!(output(), Playing);
            assert_performance(&id, true);
        }
    }
}

#[test]
fn stats_paused_receiver_stays_idle_until_page_plays_without_local_progress() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for resume in [false, true] {
        let (host, g) = playing();
        let id = rows()[0].0.clone();
        recover(&host, g, true, false);
        let timer = with_app(|app| Ok(app.native().stats.idle.timer.unwrap())).unwrap();
        ack_commands(&host);
        status(&host, g, 2, 56., true);
        let paused = output();
        status(&host, g, 3, 56., true);
        assert_performance(&id, false);
        if !resume {
            assert_eq!(paused, Idle);
            // A paused seek may report a position past halfway without singing.
            status(&host, g, 4, 85., true);
            assert_performance(&id, false);
            continue;
        }
        status(&host, g, 4, 57., false);
        let resumed = output();
        with_app(|app| {
            assert!(
                app.native()
                    .cast
                    .reconnect
                    .as_ref()
                    .unwrap()
                    .local_progress
                    .is_none()
            );
            app.stats_tick(timer, app.stats_output(), timer.deadline_ms)
                .unwrap();
            assert_eq!(app.native().stats.fires, 0);
            Ok(())
        })
        .unwrap();
        status(&host, g, 5, 117., false);
        assert_performance(&id, true);
        assert_eq!((paused, resumed), (Idle, Playing));
    }
}
#[test]
fn stats_web_finishes_after_loss_with_both_threshold_flags() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for paused in [false, true] {
        let (host, g) = playing();
        let id = rows()[0].0.clone();
        recover(&host, g, paused, false);
        ack_commands(&host);
        if paused {
            // An ACK without a confirming page sample cannot settle this timer.
            let fires = with_app(|app| {
                let timer = app.native().stats.idle.timer.unwrap();
                app.stats_tick(timer, app.stats_output(), timer.deadline_ms)
                    .unwrap();
                Ok(app.native().stats.fires)
            })
            .unwrap();
            assert_eq!(fires, 0);
        }
        status(&host, g, 2, 56., paused);
        status(&host, g, 3, 57., false);
        status(&host, g, 4, 117., false);
        host.post(
            "/api/player/status",
            json!({"item_id":"song-one","playback_generation":g,
            "status_sequence":5,"observed_phase":"ended","is_paused":true,
            "current_time":120,"duration":120,"play_intent":false}),
        )
        .unwrap();
        assert_performance(&id, true);
        assert_eq!(output(), Idle);
    }
}
#[test]
fn stats_same_local_song_with_and_without_pause_qualifies_once() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for paused in [false, true] {
        let (host, g) = playing();
        let id = rows()[0].0.clone();
        status(&host, g, 2, 56., paused);
        assert_eq!(output(), if paused { Idle } else { Playing });
        status(&host, g, 3, 57., false);
        assert_performance(&id, false);
        status(&host, g, 4, 60., false);
        status(&host, g, 5, 117., false);
        assert_performance(&id, true);
    }
}
// Event IDs are generated independently by each Host. Resolve every row
// against the first ID seen for that song before comparing the two runs.
#[derive(Debug, PartialEq)]
struct Marks {
    rows: Vec<(usize, bool, bool)>,
    cycle: u64,
    thresholds: Vec<bool>,
}
fn marks(ids: &[&str]) -> Marks {
    let mut events = rows()
        .into_iter()
        .map(|(id, qualified, ended)| {
            (
                ids.iter()
                    .position(|expected| *expected == id)
                    .expect("performance replaced"),
                qualified,
                ended,
            )
        })
        .collect::<Vec<_>>();
    events.sort_unstable();
    assert_eq!(events.len(), ids.len());
    let history = with_app(|app| Ok(app.native_core_snapshot()?.session_played)).unwrap();
    assert_eq!(history.len(), ids.len());
    for (index, row) in events.iter().enumerate() {
        assert_eq!(row.0, index);
        assert_eq!(row.1, history[index].threshold_reached);
        assert_eq!(row.2, history[index].ended_at.is_some());
    }
    if ids.len() == 1 {
        assert_eq!(threshold(), events[0].1);
    }
    Marks {
        rows: events,
        cycle: cycle(),
        thresholds: history.iter().map(|p| p.threshold_reached).collect(),
    }
}

fn start_sound(host: &Host, previous: Option<&str>) {
    // Use the actual output worker. Only the speaker's first callback is synthetic.
    host.wait(|_| {
        with_app(|app| {
            let Some(song) = background_song(app) else {
                return Ok(false);
            };
            // Next publishes the new queue head before the next speaker
            // program is necessarily ready to receive a Started callback.
            if previous == Some(song.program.as_str()) {
                return Ok(false);
            }
            background_sound(app, &song.program, BackgroundSound::Started(120.));
            Ok(true)
        })
        .unwrap()
    });
    assert_eq!(output(), Playing);
}
fn lock_playing(host: &Host) {
    assert!(with_app(|app| Ok(enter_background(app))).unwrap());
    start_native_controller(host);
    start_sound(host, None);
}
fn unlock(host: &Host, playing: bool) -> f64 {
    with_app(|app| {
        leave_background(app);
        Ok(())
    })
    .unwrap();
    let s = host.wait(|s| s["media_output"]["target"] == "local");
    let command = &s["player_control_command"];
    assert_eq!(command["action"], "seek-absolute");
    assert_eq!(command["item_id"], s["current_item"]["id"]);
    assert_eq!(command["playback_generation"], s["playback_generation"]);
    assert_eq!(command["play_intent"], playing);
    command["target_seconds"].as_f64().unwrap()
}
fn remote_control(host: &Host, action: &str) {
    let remote = Identity {
        token: with_app(|app| app.native_join_remote("", "phone".into())).unwrap(),
        loopback: false,
        client: "phone".into(),
    };
    let s = host.snapshot();
    let body = json!({
        "action":action,"playback_generation":s["playback_generation"],"item_id":s["current_item"]["id"]
    });
    api::dispatch(
        &host.context,
        &remote,
        false,
        &Method::POST,
        "/api/player/control",
        "",
        body,
    )
    .unwrap();
}
fn handback_pair(wait: bool) {
    let mut return_at = 0.;
    let [locked, web] = [true, false].map(|locked| {
        let (host, g) = playing();
        let id = rows()[0].0.clone();
        // A missing room rejects discovery with the same error as a
        // superseded search. Keep a usable receiver through the handback.
        let receiver = wait.then(Receiver::new);
        if let Some(receiver) = &receiver {
            host.post(
                "/api/purek/prepare",
                json!({"url":receiver.renderer().description.location}),
            )
            .unwrap();
        }
        recover(&host, g, false, wait);
        let (operation, request) = worker_takes_request(true);
        if !wait {
            host.post(
                "/api/player/cast-recovery",
                json!({"action":"local","recovery_id":recovery_id(&host)}),
            )
            .unwrap();
            assert!(with_app(|app| Ok(app.native().cast.reconnect.is_none())).unwrap());
        }
        ack_commands(&host);
        status(&host, g, 2, 57., false);
        assert_eq!(output(), Playing);
        assert_performance(&id, false);
        let mut steps = vec![marks(&[&id])];
        let late = if locked && wait {
            assert!(matches!(request, Some(Request::WaitNetwork)));
            let (retry, cancel) = with_app(|app| {
                let cast = &mut app.native().cast;
                let retry = cast.reconnect.clone().unwrap();
                cast.phase = Phase::Recovering;
                Ok((retry, cast.cancel.clone()))
            })
            .unwrap();
            assert!(retry.wait.is_some());
            assert!(!cancel.is_cancelled());
            with_app(|app| {
                crate::native_host::native_output::controller::test_background_playback(app);
                Ok(())
            })
            .unwrap();
            assert!(cancel.is_cancelled());
            assert!(with_app(|app| Ok(app.native().cast.reconnect.is_none())).unwrap());
            assert_performance(&id, true);
            start_native_controller(&host);
            Some(retry)
        } else {
            None
        };
        if locked {
            if !wait {
                lock_playing(&host);
            }
            // The test callback can paint ahead. Wait for the real return
            // clock as well, so the page receives the position we compare.
            let frame = host.snapshot()["player_status"]["status_sequence"].clone();
            host.wait(|s| {
                s["player_status"]["status_sequence"] != frame
                    && s["media_output"]["position"]
                        .as_f64()
                        .is_some_and(|p| p >= 60.)
            });
            assert_eq!(output(), Playing);
            assert_performance(&id, true);
            steps.push(marks(&[&id]));
            return_at = unlock(&host, true);
            assert!(return_at >= 60.);
            assert_eq!(output(), Unknown);
            assert_performance(&id, true);
            if let Some(retry) = late {
                let command = host.snapshot()["player_control_command"].clone();
                let receiver = receiver.unwrap();
                assert!(with_app(|app| Ok(app.native().cast.room.is_some())).unwrap());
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
                assert_eq!(host.snapshot()["player_control_command"], command);
                assert_eq!(steps.last().unwrap(), &marks(&[&id]));
                assert!(with_app(|app| Ok(app.native().cast.reconnect.is_none())).unwrap());
            }
            ack_commands(&host);
            assert_eq!(output(), Unknown);
            assert_performance(&id, true);
        } else {
            status(&host, g, 3, return_at, false);
            steps.push(marks(&[&id]));
        }
        status(&host, g, 4, return_at, false);
        assert_eq!(output(), Playing);
        status(&host, g, 5, 90., false);
        assert_eq!(output(), Playing);
        assert_performance(&id, true);
        steps.push(marks(&[&id]));
        steps
    });
    assert_eq!(locked, web);
}
#[test]
fn stats_lock_after_confirmed_handback_crosses_half_then_returns_to_web() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    handback_pair(false);
}
#[test]
fn stats_waiting_for_network_counts_the_same_with_background_sound_and_web() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    handback_pair(true);
}

#[test]
fn stats_remote_pause_survives_unlock_and_relock_before_page_reports() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut at = 0.;
    let [locked, web] = [true, false].map(|locked| {
        let (host, g) = playing();
        let id = rows()[0].0.clone();
        if locked {
            lock_playing(&host);
        }
        remote_control(&host, "pause");
        if locked {
            let paused = host.wait(|s| s["media_output"]["status"] == "paused");
            at = paused["media_output"]["position"].as_f64().unwrap();
            assert!(at < 60.);
            assert_eq!(output(), Idle);
            assert!(with_app(|app| Ok(background_song(app).is_none())).unwrap());
            let tick = host.wait(|s| {
                s["player_status"]["status_sequence"] != paused["player_status"]["status_sequence"]
            });
            assert_eq!(tick["media_output"]["position"], at);
            assert_eq!(output(), Idle);
            assert_performance(&id, false);
            let timer = with_app(|app| Ok(app.native().stats.idle.timer))
                .unwrap()
                .unwrap();
            assert_eq!(unlock(&host, false), at);
            assert_eq!(output(), Idle);
            let command = host.snapshot()["player_control_command"].clone();
            assert!(!with_app(|app| Ok(enter_background(app))).unwrap());
            assert_eq!(host.snapshot()["player_control_command"], command);
            assert_eq!(output(), Idle);
            ack_commands(&host);
            assert_eq!(output(), Idle);
            assert_eq!(
                with_app(|app| Ok(app.native().stats.idle.timer)).unwrap(),
                Some(timer)
            );
        } else {
            ack_commands(&host);
        }
        status(&host, g, 2, at, true);
        assert_eq!(output(), Idle);
        let mut steps = vec![marks(&[&id])];
        assert_performance(&id, false);
        remote_control(&host, "play");
        ack_commands(&host);
        status(&host, g, 3, at, false);
        assert_eq!(output(), Playing);
        status(&host, g, 4, 60., false);
        assert_performance(&id, true);
        steps.push(marks(&[&id]));
        steps
    });
    assert_eq!(locked, web);
}

#[test]
fn stats_locked_next_settles_old_progress_and_fences_late_web_reports() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for qualified in [false, true] {
        let mut at = 0.;
        let [locked, web] = [true, false].map(|locked| {
            let (host, g) = playing();
            let old = rows()[0].0.clone();
            status(&host, g, 2, if qualified { 70. } else { 25. }, false);
            if locked {
                lock_playing(&host);
            }
            assert_performance(&old, qualified);
            let mut steps = vec![marks(&[&old])];
            let previous =
                locked.then(|| with_app(|app| Ok(background_song(app).unwrap().program)).unwrap());
            remote_control(&host, "next-track");
            if locked {
                host.wait(|s| s["current_item"]["id"] == "song-two");
                start_sound(&host, previous.as_deref());
                host.wait(|_| rows().len() == 2);
                at = unlock(&host, true);
                assert!(at < 60.);
                ack_commands(&host);
            } else {
                ack_commands(&host);
                host.post("/api/player/next", json!({"playback_generation":g}))
                    .unwrap();
            }
            let next = claim(&host);
            assert_ne!(g, next);
            if locked {
                // The old page speaks first. It must neither resume the new
                // event nor finish qualifying the old one on its way out.
                let before = (rows(), cycle());
                let stale = json!({
                    "item_id":"song-one","playback_generation":g,"status_sequence":98,
                    "observed_phase":"playing","is_paused":false,"current_time":119,"duration":120
                });
                assert_eq!(
                    host.post("/api/player/status", stale).unwrap_err().code,
                    "stale_player"
                );
                assert_eq!(output(), Unknown);
                assert_eq!((rows(), cycle()), before);
            }
            let report = |seq: u64, position: f64| {
                let body = json!({
                    "item_id":"song-two","playback_generation":next,"status_sequence":seq,
                    "observed_phase":"playing","is_paused":false,
                    "current_time":position,"duration":120
                });
                host.post("/api/player/status", body).unwrap()
            };
            report(3, at);
            let new = rows().into_iter().find(|r| r.0 != old).unwrap().0;
            let pair = [old.as_str(), new.as_str()];
            let before = marks(&pair);
            assert_eq!(before.rows, vec![(0, qualified, true), (1, false, false)]);
            assert_eq!(before.cycle, 2);
            let stale = json!({
                "item_id":"song-one","playback_generation":g,"status_sequence":99,
                "observed_phase":"playing","is_paused":false,"current_time":119,"duration":120
            });
            let error = host.post("/api/player/status", stale).unwrap_err();
            assert_eq!(error.code, "stale_player");
            assert_eq!(marks(&pair), before);
            steps.push(before);
            report(4, 60.);
            let after = marks(&pair);
            assert_eq!(after.rows, vec![(0, qualified, true), (1, true, false)]);
            assert_eq!(after.cycle, 2);
            steps.push(after);
            steps
        });
        assert_eq!(locked, web);
    }
}
#[test]
fn stats_unlock_rejects_stale_sequences_and_exact_replays_until_fresh_status() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let id = rows()[0].0.clone();
    status(&host, g, 7, 25., false);
    lock_playing(&host);
    let at = unlock(&host, true);
    ack_commands(&host);
    for seq in [6, 7] {
        let body = json!({
            "item_id":"song-one","playback_generation":g,"status_sequence":seq,
            "observed_phase":"playing","is_paused":false,"current_time":119,"duration":120
        });
        assert_eq!(
            host.post("/api/player/status", body).unwrap_err().code,
            "stale_status"
        );
        assert_eq!(output(), Unknown);
        assert_performance(&id, false);
    }
    // The unlock replaced the observation of report 7 but kept its sequence.
    // Even an exact replay is now stale and changes nothing. The page numbers
    // every report anew, so its next one is accepted.
    let state = || {
        let marker = with_app(|app| Ok(app.native().stats.background_return)).unwrap();
        (
            output(),
            marks(&[id.as_str()]),
            marker,
            host.snapshot()["player_status"].clone(),
        )
    };
    let before = state();
    assert_eq!(before.2, Some((g, true)));
    assert_eq!(before.3["status_sequence"], 7);
    assert!(before.3["current_time"].as_f64().unwrap() > 25.);
    let replay = json!({
        "item_id":"song-one","playback_generation":g,"status_sequence":7,
        "observed_phase":"playing","is_paused":false,"current_time":25.,"duration":120,
        "play_intent":true
    });
    assert_eq!(
        host.post("/api/player/status", replay).unwrap_err().code,
        "stale_status"
    );
    assert_eq!(state(), before);
    assert_eq!(output(), Unknown);
    assert_performance(&id, false);
    status(&host, g, 8, at, false);
    assert_eq!(output(), Playing);
    assert_performance(&id, false);
    status(&host, g, 9, 60., false);
    assert_performance(&id, true);
}

#[test]
fn stats_early_playing_before_queued_pause_cannot_cancel_idle_or_qualify() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let id = rows()[0].0.clone();
    lock_playing(&host);
    remote_control(&host, "pause");
    host.wait(|s| s["media_output"]["status"] == "paused");
    let timer = with_app(|app| Ok(app.native().stats.idle.timer))
        .unwrap()
        .unwrap();
    unlock(&host, false);
    // Visibility can start Web playback before the page fetches the pause.
    status(&host, g, 2, 24.5, false);
    assert_eq!(output(), Idle);
    assert_eq!(
        with_app(|app| Ok(app.native().stats.idle.timer)).unwrap(),
        Some(timer)
    );
    let seq = host.snapshot()["player_control_command"]["seq"].clone();
    host.post("/api/player/control-ack", json!({"seq":seq}))
        .unwrap();
    assert_eq!(host.snapshot()["player_control_command"]["action"], "pause");
    status(&host, g, 3, 61., false);
    assert_performance(&id, false);
    ack_commands(&host);
    assert_eq!(output(), Idle);
    assert_eq!(
        with_app(|app| Ok(app.native().stats.idle.timer)).unwrap(),
        Some(timer)
    );
    remote_control(&host, "play");
    ack_commands(&host);
    assert_eq!(output(), Idle);
    status(&host, g, 4, 60., false);
    assert_performance(&id, true);
    assert_eq!(output(), Playing);
}

#[test]
fn stats_queued_control_on_new_song_ignores_previous_unlock_marker() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    lock_playing(&host);
    unlock(&host, true);
    ack_commands(&host);
    host.post("/api/player/next", json!({"playback_generation":g}))
        .unwrap();
    let next = claim(&host);
    assert_ne!(next, g);
    remote_control(&host, "play");
    assert!(host.snapshot()["player_control_command"]["seq"].is_number());
    assert_eq!(
        with_app(|app| Ok(app.native().stats.background_return)).unwrap(),
        Some((g, true))
    );
    host.post("/api/player/status",json!({"item_id":"song-two","playback_generation":next,
        "status_sequence":2,"observed_phase":"playing","is_paused":false,"current_time":61,"duration":120})).unwrap();
    assert!(
        rows()
            .iter()
            .any(|(_, qualified, ended)| *qualified && !ended)
    );
    assert!(
        with_app(|app| Ok(app
            .native_core_snapshot()?
            .session_played
            .last()
            .unwrap()
            .threshold_reached))
        .unwrap()
    );
}

#[test]
fn stats_return_binds_only_one_generation_and_yields_to_cast() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for paused in [false, true] {
        let (host, g) = playing();
        lock_playing(&host);
        if paused {
            remote_control(&host, "pause");
            host.wait(|s| s["media_output"]["status"] == "paused");
        }
        unlock(&host, !paused);
        ack_commands(&host);
        assert_eq!(output(), if paused { Idle } else { Unknown });
        host.post("/api/player/next", json!({"playback_generation":g}))
            .unwrap();
        assert_eq!(output(), Idle);
        let new = claim(&host);
        assert_ne!(new, g);
        let body = json!({"item_id":"song-two","playback_generation":new,"status_sequence":2,
            "observed_phase":"playing","is_paused":false,"current_time":10,"duration":120});
        host.post("/api/player/status", body).unwrap();
        assert_eq!(output(), Playing);
        assert_eq!(cycle(), 2);
    }
    let (host, g) = playing();
    lock_playing(&host);
    unlock(&host, true);
    ack_commands(&host);
    assert_eq!(output(), Unknown);
    take_over(&host, g, false);
    assert!(with_app(|app| Ok(app.native().stats.background_return.is_none())).unwrap());
}

#[test]
fn stats_late_speaker_started_in_the_next_gap_cannot_transfer_progress() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let old = rows()[0].0.clone();
    status(&host, g, 2, 70., false);
    // Hold the controller between queue commit and the first new program.
    let previous = with_app(|app| {
        crate::native_host::native_output::controller::test_background_playback(app);
        let previous = background_song(app).unwrap().program;
        app.native_execute(crate::app_state::AppStateRequest::AdvanceToNext {
            schema_version: 1,
            expected_queue_version: None,
            expected_playback_generation: g,
            reset_av_delay: false,
            now: now(),
        })?;
        Ok(previous)
    })
    .unwrap();
    let end =
        || with_app(|app| Ok(app.stats_v2_store().unwrap().room.rows[&old].ended_ms)).unwrap();
    let closed = end().unwrap();
    with_app(|app| {
        background_sound(app, &previous, BackgroundSound::Started(120.));
        Ok(())
    })
    .unwrap();
    assert_eq!(rows(), vec![(old.clone(), true, true)]);
    start_native_controller(&host);
    start_sound(&host, Some(&previous));
    host.wait(|_| rows().len() == 2);
    let new = rows().into_iter().find(|r| r.0 != old).unwrap().0;
    let pair = marks(&[&old, &new]);
    assert_eq!(pair.rows, vec![(0, true, true), (1, false, false)]);
    assert_eq!(pair.cycle, 2);
    assert_eq!(end(), Some(closed));
}

#[test]
fn stats_disabled_unlock_preserves_existing_page_and_threshold_behavior() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_seed(120, None, true, true);
    assert!(!with_app(|app| Ok(app.stats_enabled())).unwrap());
    let g = claim(&host);
    status(&host, g, 1, 24., false);
    lock_playing(&host);
    let at = unlock(&host, true);
    assert!(with_app(|app| Ok(app.native().stats.background_return.is_none())).unwrap());
    ack_commands(&host);
    assert_eq!(output(), Playing);
    assert_eq!(host.snapshot()["player_status"]["status_sequence"], 1);
    assert!(!threshold());
    status(&host, g, 2, at, false);
    status(&host, g, 3, 60., false);
    assert!(threshold());
}

#[test]
fn stats_playing_handback_rejects_transition_hold_and_cancelled_play_intent() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let id = rows()[0].0.clone();
    recover(&host, g, false, true);
    ack_commands(&host);
    status(&host, g, 2, 56., false);
    for (seq, hold, intent) in [(3, true, true), (4, false, false)] {
        let body = json!({
            "item_id":"song-one","playback_generation":g,"status_sequence":seq,
            "observed_phase":"playing","is_paused":false,"current_time":61.,"duration":120,
            "transition_hold":hold,"play_intent":intent
        });
        host.post("/api/player/status", body).unwrap();
        assert_performance(&id, false);
    }
    status(&host, g, 5, 61., false);
    assert_performance(&id, true);
}

#[test]
fn stats_reconnect_without_a_started_song_or_web_report_is_unknown() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = super::stats_routes::stats_host();
    assert_eq!(output(), Idle);
    let operation = cast_for_recovery(&host);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    ack_commands(&host);
    // Isolate recovery from the independent pending-seek and started-song guards.
    let (recovering, started) = with_app(|app| {
        app.native_clear_output_controls();
        Ok((
            app.native().cast.reconnect.is_some(),
            app.native_core_snapshot()?.current_item_started,
        ))
    })
    .unwrap();
    assert!(recovering && !started);
    assert!(rows().is_empty());
    assert_eq!(output(), Unknown);
    with_app(|app| {
        app.native().cast.reconnect = None;
        Ok(())
    })
    .unwrap();
    assert_eq!(output(), Idle);
}

#[test]
fn stats_disabled_keeps_display_and_page_threshold_even_during_reconnect() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for receiver in [true, false] {
        let host = Host::with_seed(120, None, true, true);
        let g = claim(&host);
        status(&host, g, 1, 24., false);
        let operation = cast_for_recovery(&host);
        with_app(|app| {
            assert!(!app.stats_enabled());
            let state = &mut app.native().cast;
            state.duration = 120.;
            state.phase = Phase::Active;
            state.delivered = true;
            state.position = if receiver { 74. } else { 56. };
            state.handback_position = Some(56.);
            app.native_cast_observation(operation, g)
        })
        .unwrap();
        assert_eq!(threshold(), receiver);
        if !receiver {
            worker::restore(operation, Some("cast_receiver_unreachable".into()));
            status(&host, g, 2, 85., false);
            assert!(threshold());
        }
    }
}
#[test]
fn stats_switch_track_rebinds_generation_without_restarting_the_song() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (host, g) = playing();
    let original = rows();
    select_file_part(&host, &host.snapshot(), "alternate").unwrap();
    let next = claim(&host);
    assert_ne!(g, next);
    assert_eq!(output(), Unknown);
    status(&host, next, 2, 60., false);
    assert_eq!(rows(), vec![(original[0].0.clone(), true, false)]);
    assert_eq!(cycle(), 1);
}

#[test]
fn history_only_v1_records_web_receiver_and_locked_handback_at_authoritative_end() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for mode in ["below", "web", "receiver", "handback", "locked"] {
        let host = Host::new();
        let remote = Identity {
            loopback: false,
            client: "phone".into(),
            token: with_app(|app| app.native_join_remote("", "test-lan".into())).unwrap(),
        };
        let read = |id: &Identity, query: &str| {
            api::dispatch(
                &host.context,
                id,
                id.loopback,
                &Method::GET,
                "/api/stats/summary",
                query,
                Value::Null,
            )
        };
        let denied = || {
            let e = read(&remote, "scope=account&range=all&access_revision=1").unwrap_err();
            assert_eq!((e.status, e.code.as_str()), (400, "invalid_request"));
            assert_eq!(
                read(&remote, "unknown=true").unwrap_err().message,
                e.message
            );
            assert_eq!(read(&remote, "range=all").unwrap()["scope"], "device");
            assert!(
                host.post("/api/internet-remote/state", json!({})).unwrap()["capabilities"]
                    .get("account_history")
                    .is_none()
            );
            assert!(
                with_app(|app| Ok(app.native_snapshot(false)?["capabilities"]
                    .get("account_history")
                    .is_none()))
                .unwrap()
            );
        };
        denied();
        with_app(|app| {
            app.sync_change(|s| {
                s.root = "https://fixture.invalid".into();
                s.login(Some("42".into()), "ready");
                s.account_mut().unwrap().restore(Default::default());
                Ok(())
            })
        })
        .unwrap();
        // Queue a valid BV after login, not one of the pre-login fixture IDs.
        let bv = "BV0000000012";
        host.song(bv, 120);
        let next = || {
            let g = host.snapshot()["playback_generation"].clone();
            host.post("/api/player/next", json!({"playback_generation":g}))
                .unwrap();
        };
        for _ in 0..3 {
            next();
        }
        assert_eq!(host.snapshot()["current_item"]["id"], bv);
        let g = claim(&host);
        let sample = |seq: u64, position: f64| {
            host.post("/api/player/status",json!({"item_id":bv,"playback_generation":g,"status_sequence":seq,
              "observed_phase":"playing","is_paused":false,"current_time":position,"duration":120,"play_intent":true})).unwrap();
        };
        let before = host.snapshot()["capabilities"]["account_history"].clone();
        let q = format!(
            "scope=account&range=all&access_revision={}",
            before["access_revision"].as_str().unwrap()
        );
        sample(1, 24.);
        if matches!(mode, "receiver" | "handback" | "locked") {
            let op = cast_for_recovery(&host);
            with_app(|app| {
                let s = &mut app.native().cast;
                s.phase = Phase::Active;
                s.delivered = true;
                s.duration = 120.;
                s.position = if mode == "receiver" { 64. } else { 57. };
                s.handback_position = Some(s.position);
                app.native_cast_observation(op, g)
            })
            .unwrap();
            worker::restore(op, Some("cast_receiver_unreachable".into()));
            host.post(
                "/api/player/cast-recovery",
                json!({"action":"local","recovery_id":recovery_id(&host)}),
            )
            .unwrap();
            ack_commands(&host);
        }
        match mode {
            "receiver" | "below" => sample(2, 58.),
            "locked" => {
                sample(2, 59.);
                lock_playing(&host);
                host.wait(|s| {
                    s["media_output"]["position"]
                        .as_f64()
                        .is_some_and(|p| p >= 60.)
                });
                let at = unlock(&host, true);
                ack_commands(&host);
                assert!(at >= 60.);
                sample(3, at);
            }
            _ => sample(2, 64.),
        }
        assert_eq!(read(&host.identity, &q).unwrap()["totals"]["plays"], 0);
        next();
        let expected = usize::from(mode != "below");
        let after = read(&host.identity, &q).unwrap();
        assert_eq!(after["totals"]["plays"], expected, "{mode}");
        assert_eq!(after["sync"]["pending"], expected);
        assert_eq!(
            after["account_revision"] != before["account_revision"],
            expected == 1
        );
        with_app(|app| {
            assert!(app.stats_v2_store().is_none());
            let songs = &app.sync_store()?.accounts["42"].view.songs;
            assert_eq!(songs.len(), expected);
            if expected == 1 {
                assert_eq!(songs[0].bvid, bv);
            }
            Ok(())
        })
        .unwrap();
        denied();
    }
}
