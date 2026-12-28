// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The Host plays on while its receiver is lost. The end of that song is no
//! control for the receiver: nothing would ever report it a second time.
use super::endpoint::{count, start_l2};
use super::show_state::SmallShow;
use super::tail_start::Song;
use super::*;

fn serial() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}
fn generation(host: &Host) -> u64 {
    host.snapshot()["playback_generation"].as_u64().unwrap()
}
fn ended(generation: u64) -> Value {
    json!({"playback_generation":generation,"ended":true})
}
/// The receiver of the first song is lost. With `wait` its retries are used up.
fn lost(host: &Host, wait: bool) {
    let operation = cast_for_recovery(host);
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
}
/// The attempt that was under way and the disconnect behind it are over.
fn drained(attempt: u64) {
    worker::restore(attempt, Some("cancelled".into()));
    let (disconnect, request) = worker_takes_request(false);
    assert!(matches!(request, Some(Request::Disconnect)));
    worker::restore(disconnect, None);
}

#[test]
fn the_end_of_a_song_ends_its_recovery() {
    let _serial = serial();
    for wait in [false, true] {
        let host = Host::new();
        let remote = with_app(|app| {
            Ok(Identity {
                token: app.native_join_remote("", "recovery-phone".into())?,
                loopback: false,
                client: "recovery-phone".into(),
            })
        })
        .unwrap();
        lost(&host, wait);
        let (attempt, _) = worker_takes_request(true);
        let before = host.snapshot();
        let first = generation(&host);
        let owns = |owns: bool| {
            with_app(|app| {
                app.native().cast.owns_playback = owns;
                Ok(())
            })
            .unwrap()
        };
        let refused = |result: Result<Value, ApiError>, case: &str| {
            let error = result.expect_err(case);
            assert_eq!(error.code, "cast_recovering", "{case}");
            let after = host.snapshot();
            assert_eq!(after["playback_generation"], first, "{case}");
            assert_eq!(
                after["media_output"]["recovery"]["id"], before["media_output"]["recovery"]["id"],
                "{case}"
            );
        };
        refused(
            host.post("/api/player/next", json!({"playback_generation":first})),
            "pressed on the Host, or an older page",
        );
        refused(
            api::dispatch(
                &host.context,
                &remote,
                false,
                &Method::POST,
                "/api/player/next",
                "",
                ended(first),
            ),
            "a Remote plays nothing",
        );
        refused(
            host.post("/api/player/next", ended(first + 1)),
            "another song",
        );
        owns(true);
        refused(
            host.post("/api/player/next", ended(first)),
            "the receiver takes over",
        );
        owns(false);
        let step = |step| {
            with_app(|app| {
                app.native().cast.handoff.step = step;
                Ok(())
            })
            .unwrap()
        };
        step(super::super::handoff::Step::Yielding);
        let held = host.post("/api/player/next", ended(first)).unwrap_err();
        assert_eq!(held.code, "cast_yielded");
        assert_eq!(generation(&host), first);
        step(super::super::handoff::Step::Active);

        host.post("/api/player/next", ended(first)).unwrap();
        let next = host.snapshot();
        assert_eq!(next["current_item"]["id"], "song-two");
        assert!(next["cast"]["auto_reconnect"].is_null());
        assert!(next["media_output"]["recovery"].is_null());
        assert_eq!(next["cast"]["owns_playback"], false);
        // The next song is controlled like any other.
        host.post(
            "/api/player/control",
            json!({"action":"pause","item_id":"song-two",
                "playback_generation":next["playback_generation"]}),
        )
        .unwrap();
        let user = host.snapshot()["player_control_command"].clone();
        assert_eq!(user["action"], "pause");
        // A second report of the same end moves nothing, now and later.
        host.post("/api/player/next", ended(first)).unwrap_err();
        // Neither the attempt nor the disconnect takes the song back.
        drained(attempt);
        host.post("/api/player/next", ended(first)).unwrap_err();
        let after = host.snapshot();
        assert_eq!(after["cast"]["phase"], "idle", "wait={wait}");
        assert_eq!(after["current_item"]["id"], "song-two");
        assert_eq!(after["player_control_command"], user);
        assert_eq!(after["media_output"]["target"], "local");
    }
}

/// The report was on its way when the receiver took the song back.
#[test]
fn an_end_that_meets_a_finished_recovery_advances_once() {
    let _serial = serial();
    let host = Host::new();
    lost(&host, false);
    let (operation, _) = worker_takes_request(true);
    let first = generation(&host);
    with_app(|app| {
        let state = &mut app.native().cast;
        state.reconnect = None;
        state.owns_playback = true;
        state.connected = true;
        state.output_enabled = true;
        state.error_code = None;
        state.phase = Phase::Active;
        Ok(())
    })
    .unwrap();
    // The receiver now has the song, so it is the one to move on.
    host.post("/api/player/next", ended(first)).unwrap();
    host.post("/api/player/next", ended(first)).unwrap_err();
    assert_eq!(generation(&host), first);
    let control = with_app(|app| Ok(app.native().cast.control.take())).unwrap();
    assert!(matches!(control, Some(Control::Next)));
    worker::advance(operation, first).unwrap();
    let next = host.snapshot();
    assert_eq!(next["current_item"]["id"], "song-two");
    assert_eq!(next["cast"]["owns_playback"], true);
    host.post("/api/player/next", ended(first)).unwrap_err();
    worker::advance(operation, first).unwrap_err();
    assert_eq!(host.snapshot()["current_item"]["id"], "song-two");
}

#[test]
fn the_end_of_the_last_song_leaves_an_idle_host() {
    let _serial = serial();
    for wait in [false, true] {
        let host = Host::new();
        let waiting = host.snapshot()["playlist"].as_array().unwrap().clone();
        for song in waiting {
            host.post("/api/playlist/remove", json!({"item_id":song["id"]}))
                .unwrap();
        }
        assert!(host.snapshot()["playlist"].as_array().unwrap().is_empty());
        lost(&host, wait);
        let (attempt, _) = worker_takes_request(true);
        host.post("/api/player/next", ended(generation(&host)))
            .unwrap();
        drained(attempt);
        let after = host.snapshot();
        assert!(after["current_item"].is_null(), "wait={wait}");
        assert_eq!(after["cast"]["phase"], "idle");
        assert!(after["cast"]["error_code"].is_null());
        assert!(after["media_output"]["recovery"].is_null());
        assert_eq!(after["media_output"]["target"], "local");
    }
}

/// The receiver is lost in mid-song and is there again before anybody asks.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; song plays in real time"]
fn the_host_goes_on_after_a_lost_receiver() {
    let _serial = serial();
    for mode in ["live", "file"] {
        let song = Song::new(mode, false);
        song.play_until(15.0);
        song.tv(|tv| tv.offline = true);
        let lost = song.until(20.0, |s| !s["cast"]["auto_reconnect"].is_null());
        assert_eq!(lost["current_item"]["id"], "song-one", "{mode}");
        assert_eq!(lost["cast"]["owns_playback"], false, "{mode}");
        assert_eq!(lost["cast"]["resume"]["is_paused"], false, "{mode}");
        let first = generation(&song.host);
        song.host.post("/api/player/next", ended(first)).unwrap();
        song.tv(|tv| tv.offline = false);
        let next = song.until(8.0, |s| s["cast"]["phase"] == "idle");
        assert_eq!(next["current_item"]["id"], "song-two", "{mode}");
        assert!(next["media_output"]["recovery"].is_null(), "{mode}");
        round1::start_local_playback(&song.host);
        // The receiver is not started for a song that nobody sent to it.
        let starts = song.starts();
        thread::sleep(Duration::from_secs(3));
        assert_eq!(song.starts(), starts, "{mode}");
        assert_eq!(song.host.snapshot()["current_item"]["id"], "song-two");
    }
}

#[test]
#[ignore = "real composited cast and loopback receiver"]
fn l2_the_host_goes_on_after_a_lost_show() {
    let _serial = serial();
    let _small = SmallShow::new();
    let host = Host::with_duration(30);
    let (receiver, _) = start_l2(&host, false, false);
    receiver.state.lock().unwrap().offline = true;
    // The Host has the song again until an attempt takes the show over.
    let lost = host
        .wait(|s| !s["cast"]["auto_reconnect"].is_null() && s["cast"]["owns_playback"] == false);
    assert_eq!(lost["current_item"]["id"], "song-one");
    host.post("/api/player/next", ended(generation(&host)))
        .unwrap();
    receiver.state.lock().unwrap().offline = false;
    let next = host.wait(|s| s["cast"]["phase"] == "idle");
    assert_eq!(next["current_item"]["id"], "song-two");
    assert!(next["media_output"]["recovery"].is_null());
    round1::start_local_playback(&host);
    let starts = count(&receiver, "SetAVTransportURI");
    thread::sleep(Duration::from_secs(4));
    assert_eq!(count(&receiver, "SetAVTransportURI"), starts);
    assert_eq!(host.snapshot()["current_item"]["id"], "song-two");
}
