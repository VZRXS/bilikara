// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The Host of a locked phone goes on with the song of its page.
use super::*;
use crate::native_host::background::{BLOCK, RATE, Speaker};
use crate::native_host::lifecycle::{Lifecycle, Phase as Screen};

#[derive(Default)]
struct Heard {
    opened: usize,
    closed: usize,
    playing: bool,
    frames: usize,
    loud: bool,
    broken: bool,
    /// What the page was told, in order.
    held: Vec<bool>,
}
/// Takes sound as fast as a device would.
struct Fake {
    heard: Arc<Mutex<Heard>>,
    began: Instant,
    taken: usize,
}
impl Speaker for Fake {
    fn space(&self) -> bool {
        self.taken < (self.began.elapsed().as_secs_f64() * RATE) as usize + 12 * BLOCK
    }
    fn push(&mut self, samples: &[f32]) -> bool {
        let mut heard = self.heard.lock().unwrap();
        self.taken += samples.len() / 2;
        heard.frames += samples.len() / 2;
        heard.loud |= samples.iter().any(|s| s.abs() > 0.001);
        !heard.broken
    }
    fn start(&mut self) -> bool {
        self.heard.lock().unwrap().playing = true;
        true
    }
    fn pause(&mut self) {
        self.heard.lock().unwrap().playing = false;
    }
}
impl Drop for Fake {
    fn drop(&mut self) {
        let mut heard = self.heard.lock().unwrap();
        heard.closed += 1;
        heard.playing = false;
    }
}
fn install(host: &Host) -> Arc<Mutex<Heard>> {
    let heard = Arc::new(Mutex::new(Heard::default()));
    let (device, page) = (heard.clone(), heard.clone());
    let open = Box::new(move || {
        device.lock().unwrap().opened += 1;
        Some(Box::new(Fake {
            heard: device.clone(),
            began: Instant::now(),
            taken: 0,
        }) as Box<dyn Speaker>)
    });
    let hold = Box::new(move |on| page.lock().unwrap().held.push(on));
    assert!(host.context.network.background.install(open, hold));
    heard
}
fn until(what: &str, heard: &Mutex<Heard>, done: impl Fn(&Heard) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(&heard.lock().unwrap()) {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}

static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// The page plays the first song and tells the Host, as it does twice a second.
fn page_plays(host: &Host, seconds: f64, paused: bool) {
    claim_page(host);
    page_report(host, seconds, paused, None);
}
fn claim_page(host: &Host) {
    let s = host.snapshot();
    let (item, generation) = (&s["current_item"], &s["playback_generation"]);
    host.post(
        "/api/player/claim-program",
        json!({"playback_generation":generation,"item_incarnation_id":item["item_incarnation_id"],
            "artifact_set_id":item["artifact_set_id"]}),
    )
    .unwrap();
}

fn page_report(host: &Host, seconds: f64, paused: bool, applied: Option<Value>) {
    page_sample(host, seconds, paused, applied, None);
}
/// `intent`: the last control that the reported play intent contains.
fn page_sample(
    host: &Host,
    seconds: f64,
    paused: bool,
    applied: Option<Value>,
    intent: Option<u64>,
) {
    let s = host.snapshot();
    let mut report = json!({"playback_generation":s["playback_generation"],"item_id":s["current_item"]["id"],"status_sequence":SEQUENCE.fetch_add(1, Ordering::Relaxed),
            "observed_phase":if paused {"paused"} else {"playing"},"is_paused":paused,
            "play_intent":!paused,"current_time":seconds,"duration":120.0});
    if let Some(seq) = applied {
        report["last_applied_control_seq"] = seq;
    }
    if let Some(seq) = intent {
        report["play_intent_control_seq"] = json!(seq);
    }
    host.post("/api/player/status", report).unwrap();
}

fn applied_report(host: &Host, seconds: f64, paused: bool) {
    page_report(host, seconds, paused, Some(json!(last_control())));
}
fn last_control() -> u64 {
    with_app(|app| Ok(app.last_player_control_sequence())).unwrap()
}
fn position(s: &Value) -> f64 {
    s["media_output"]["position"].as_f64().unwrap()
}

#[test]
fn a_locked_phone_with_nothing_playing_stays_silent() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let background = &host.context.network.background;
    let heard = install(&host);
    let leave = || {
        background.away(&host.context);
        background.join();
        assert_eq!(host.snapshot()["media_output"]["target"], "local");
    };
    leave(); // the page reported nothing
    page_plays(&host, 3.0, true);
    leave();
    page_plays(&host, 3.0, false);
    with_app(|app| {
        app.native().cast.connected = true;
        Ok(())
    })
    .unwrap();
    leave(); // a receiver plays, not the phone
    with_app(|app| {
        app.native().cast.connected = false;
        Ok(())
    })
    .unwrap();
    background.enable(false);
    leave();
    assert_eq!(background.report()["runs"], 0);
    assert_eq!(heard.lock().unwrap().opened, 0);
    assert!(heard.lock().unwrap().held.is_empty());
}

fn web_control(host: &Host, action: &str, value: f64) {
    let s = host.snapshot();
    host.post(
        "/api/player/control",
        json!({"action":action,"playback_generation":s["playback_generation"],
        "item_id":s["current_item"]["id"],"target_seconds":value,"delta_seconds":value}),
    )
    .unwrap();
}

fn unlock_at_forty(paused: bool) -> Host {
    use crate::native_host::native_output::controller::{enter_background, leave_background};
    let host = Host::new();
    page_plays(&host, 18., false);
    assert!(with_app(|app| Ok(enter_background(app))).unwrap());
    start_native_controller(&host);
    web_control(&host, "seek-absolute", 40.);
    host.wait(|s| position(s) == 40.);
    if paused {
        web_control(&host, "pause", 0.);
        host.wait(|s| s["media_output"]["desired_playing"] == false);
    }
    with_app(|app| {
        leave_background(app);
        Ok(())
    })
    .unwrap();
    let returned = host.wait(|s| s["media_output"]["target"] == "local");
    assert_eq!(returned["player_control_command"]["target_seconds"], 40.);
    assert_eq!(returned["player_control_command"]["play_intent"], !paused);
    claim_page(&host);
    host
}

fn relock() -> bool {
    with_app(|app| Ok(crate::native_host::native_output::controller::enter_background(app)))
        .unwrap()
}

#[test]
fn lock_screen_pending_pause_survives_an_early_playing_report_and_acks() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(true);
    page_plays(&host, 18., false);
    for action in ["seek-absolute", "pause"] {
        let head = host.snapshot()["player_control_command"].clone();
        assert_eq!(head["action"], action);
        assert!(!relock());
        assert_eq!(host.snapshot()["player_control_command"], head);
        host.post("/api/player/control-ack", json!({"seq":head["seq"]}))
            .unwrap();
    }
    page_plays(&host, 18., false);
    assert!(!relock());
    page_plays(&host, 40., true);
    assert!(!relock());
}

#[test]
fn lock_screen_new_play_overrides_the_returned_pause() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for action in ["play", "toggle-play"] {
        for stale in [false, true] {
            let host = unlock_at_forty(true);
            if stale {
                page_plays(&host, 18., false);
            }
            web_control(&host, action, 0.);
            assert!(relock(), "{action}");
            assert_eq!(position(&host.snapshot()), 40., "{action} stale={stale}");
        }
    }
}

#[test]
fn lock_screen_a_queued_next_survives_a_report_from_before_it() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for returned in [false, true] {
        let host = if returned {
            unlock_at_forty(false)
        } else {
            let host = Host::new();
            page_plays(&host, 18., false);
            host
        };
        ack_commands(&host);
        let before = last_control();
        remote_control(&host, "next-track", None);
        page_report(&host, 41., false, Some(json!(before)));
        assert!(relock());
        // The snapshot hides the queue from the page while the Host plays.
        let head = with_app(|app| Ok(app.native_output_control())).unwrap();
        assert_eq!(head.unwrap()["action"], "next-track", "returned={returned}");
        start_native_controller(&host);
        host.wait(|s| s["current_item"]["id"] == "song-two");
    }
}

#[test]
fn lock_screen_keeps_a_pause_queued_after_a_confirmed_return() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for acked in [false, true] {
        let host = unlock_at_forty(false);
        ack_commands(&host);
        applied_report(&host, 41., false);
        web_control(&host, "pause", 0.);
        if acked {
            ack_commands(&host);
        }
        assert!(!relock(), "acked={acked}");
        assert_eq!(host.snapshot()["player_control_command"].is_null(), acked);
    }
}

#[test]
fn lock_screen_a_reclaimed_page_owns_the_place_once_it_reports() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for (reports, wanted) in [(false, 40.), (true, 90.)] {
        let host = unlock_at_forty(false);
        ack_commands(&host);
        with_app(|app| {
            app.native_release_claim();
            Ok(())
        })
        .unwrap();
        claim_page(&host);
        if reports {
            page_report(&host, 90., false, Some(json!(0)));
        }
        assert!(relock());
        let at = position(&host.snapshot());
        assert!((wanted..=wanted + 10.).contains(&at), "{reports} {at}");
    }
}

#[test]
fn lock_screen_applies_a_toggle_once_whatever_arrives_first() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for was_playing in [true, false] {
        for settled in [true, false] {
            for ack in ["none", "before", "after"] {
                let host = Host::new();
                page_plays(&host, 18., !was_playing);
                web_control(&host, "toggle-play", 0.);
                let seq = last_control();
                if ack == "before" {
                    ack_commands(&host);
                }
                // The page reports the result while it runs the command.
                let applied = if settled { json!(seq) } else { Value::Null };
                page_sample(&host, 19., was_playing, Some(applied), Some(seq));
                if ack == "after" {
                    ack_commands(&host);
                }
                let case = format!("was_playing={was_playing} settled={settled} ack={ack}");
                assert_eq!(relock(), !was_playing, "{case}");
            }
        }
    }
}

#[test]
fn lock_screen_applies_a_settling_relative_seek_once() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for acked in [false, true] {
        let host = Host::new();
        page_plays(&host, 3., false);
        web_control(&host, "seek-relative", 12.);
        // The page shows the target at once; the media are not there yet.
        page_sample(&host, 15., false, Some(Value::Null), Some(last_control()));
        if acked {
            ack_commands(&host);
        }
        assert!(relock());
        assert_eq!(position(&host.snapshot()), 15., "acked={acked}");
    }
}

#[test]
fn lock_screen_repeated_returns_keep_the_unapplied_seek() {
    use crate::native_host::native_output::controller::leave_background;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    for report in [false, true] {
        if report {
            page_plays(&host, 18., false);
            ack_commands(&host);
        }
        assert!(relock());
        // No speaker in this fixture, so no time elapses between locks.
        assert_eq!(position(&host.snapshot()), 40.);
        with_app(|app| {
            leave_background(app);
            Ok(())
        })
        .unwrap();
        host.wait(|s| s["media_output"]["target"] == "local");
    }
}

#[test]
fn lock_screen_later_seeks_override_the_return_position_in_order() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    web_control(&host, "seek-absolute", 55.);
    web_control(&host, "seek-relative", -3.);
    ack_commands(&host);
    page_plays(&host, 18., false);
    assert!(relock());
    assert_eq!(position(&host.snapshot()), 52.);
}

#[test]
fn lock_screen_unapplied_return_does_not_follow_a_song_change() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    with_app(|app| {
        app.native_execute(crate::app_state::AppStateRequest::AdvanceToNext {
            expected_queue_version: None,
            schema_version: 1,
            expected_playback_generation: app.current_program()?.playback_generation,
            reset_av_delay: false,
            now: 12.,
        })?;
        Ok(())
    })
    .unwrap();
    assert_eq!(host.snapshot()["current_item"]["id"], "song-two");
    page_plays(&host, 2., false);
    assert!(relock());
    assert!((2.0..=12.0).contains(&position(&host.snapshot())));
}

#[test]
fn lock_screen_page_seek_before_confirmation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    ack_commands(&host);
    // The user drags the page's own bar before its first playing report.
    applied_report(&host, 90., false);
    applied_report(&host, 95., false);
    applied_report(&host, 100., false);
    let locked = relock();
    let at = position(&host.snapshot());
    assert!(
        locked && (100.0..=110.0).contains(&at),
        "relock={locked} position={at}"
    );
}

#[test]
fn lock_screen_page_pause_before_confirmation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    ack_commands(&host);
    applied_report(&host, 40., true);
    assert!(!relock(), "the phone sings a song the user paused");
}

#[test]
fn lock_screen_confirmed_then_late_ack() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    applied_report(&host, 40.2, false);
    applied_report(&host, 45.2, false);
    ack_commands(&host);
    applied_report(&host, 90., false);
    let locked = relock();
    let at = position(&host.snapshot());
    assert!(
        locked && (90.0..=100.0).contains(&at),
        "relock={locked} position={at}"
    );
}

#[test]
fn lock_screen_pause_long_after_missed_confirmation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    ack_commands(&host);
    applied_report(&host, 42., false);
    applied_report(&host, 70., false);
    applied_report(&host, 70., true);
    assert!(!relock(), "the phone sings a song the user paused");
}

#[test]
fn lock_screen_page_seek_and_pause_need_only_one_settled_report() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    ack_commands(&host);
    applied_report(&host, 90., true);
    assert!(!relock());
}

#[test]
fn lock_screen_settled_page_pause_wins_before_the_last_ack() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    let seek = host.snapshot()["player_control_command"]["seq"].clone();
    host.post("/api/player/control-ack", json!({"seq":seek}))
        .unwrap();
    assert_eq!(host.snapshot()["player_control_command"]["action"], "play");
    applied_report(&host, 90., true);
    assert!(!relock());
    assert_eq!(host.snapshot()["player_control_command"]["action"], "play");
}

#[test]
fn lock_screen_report_must_cover_the_latest_control() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    let old = with_app(|app| Ok(app.last_player_control_sequence())).unwrap();
    web_control(&host, "pause", 0.);
    ack_commands(&host);
    page_report(&host, 40., false, Some(json!(old)));
    assert!(!relock());
    applied_report(&host, 50., false);
    assert!(relock());
    assert!(position(&host.snapshot()) >= 50.);
}

#[test]
fn lock_screen_old_and_settling_reports_cannot_confirm_a_pause() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(true);
    let seek = host.snapshot()["player_control_command"]["seq"].clone();
    ack_commands(&host);
    for seq in [json!(0), seek, Value::Null, json!(99999)] {
        page_report(&host, 40., true, Some(seq));
        page_report(&host, 18., false, Some(json!(0)));
        assert!(!relock());
    }
    applied_report(&host, 90., false);
    assert!(relock());
    assert!(position(&host.snapshot()) >= 90.);
}

#[test]
fn lock_screen_a_new_page_after_drain_gets_its_own_clock() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    ack_commands(&host);
    with_app(|app| {
        app.native_release_claim();
        Ok(())
    })
    .unwrap();
    claim_page(&host);
    page_report(&host, 90., true, Some(json!(0)));
    assert!(!relock());
}

#[test]
fn lock_screen_legacy_match_survives_until_ack_or_a_new_command() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for newer in [false, true] {
        let host = unlock_at_forty(false);
        page_report(&host, 40.2, false, None);
        page_report(&host, 45.2, false, None);
        if newer {
            web_control(&host, "pause", 0.);
        }
        ack_commands(&host);
        page_report(&host, 90., false, None);
        assert_eq!(relock(), !newer);
        if !newer {
            assert!(position(&host.snapshot()) >= 90.);
        }
    }
}

#[test]
fn lock_screen_confirmed_return_uses_the_page_clock() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = unlock_at_forty(false);
    ack_commands(&host);
    page_plays(&host, 40., false);
    page_plays(&host, 46., false);
    assert!(relock());
    assert!((46.0..=56.0).contains(&position(&host.snapshot())));
}

#[test]
fn lock_screen_advance_rejects_the_previous_song_before_and_after_stop() {
    switch_song(false);
}

#[test]
fn lock_screen_next_before_first_sound_rejects_a_late_start() {
    switch_song(true);
}

fn switch_song(manual: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.post("/api/player/advance-delay", json!({"delay_seconds":3}))
        .unwrap();
    page_plays(&host, 18., false);
    with_app(|app| {
        crate::native_host::native_output::controller::test_background_switch(app, manual);
        Ok(())
    })
    .unwrap();
}

#[test]
fn lock_screen_relocks_before_the_page_reports_a_playing_handback() {
    relock_before_page_report(LockStart::Handback, false);
}

#[test]
fn lock_screen_relocks_paused_after_remote_pauses_a_handback() {
    relock_before_page_report(LockStart::Handback, true);
}

#[test]
fn lock_screen_relocks_paused_after_remote_pauses_local_playback() {
    relock_before_page_report(LockStart::Local, true);
}

#[test]
fn lock_screen_relocks_playing_the_next_song() {
    relock_before_page_report(LockStart::NextTrack, false);
}

#[test]
fn lock_screen_relocks_paused_on_the_next_song() {
    relock_before_page_report(LockStart::NextTrack, true);
}

enum LockStart {
    Handback,
    Local,
    NextTrack,
}

fn relock_before_page_report(start: LockStart, pause: bool) {
    use crate::native_host::native_output::controller::{enter_background, leave_background};
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    // With a handback, the page's old intent is the opposite of the receiver's.
    let handback = matches!(start, LockStart::Handback);
    page_plays(&host, 18.0, handback);
    let s = host.snapshot();
    with_app(|app| {
        if handback {
            let cast = &mut app.native().cast;
            cast.operation = 1;
            cast.resume = Some(json!({"item_id":s["current_item"]["id"],
                "playback_generation":s["playback_generation"],"position":18.0,
                "is_paused":false,"operation_id":1}));
            projection::resume_local(app)?;
        }
        assert!(enter_background(app));
        Ok(())
    })
    .unwrap();
    start_native_controller(&host);
    if matches!(start, LockStart::NextTrack) {
        remote_control(&host, "next-track", None);
        let next = host.wait(|s| s["current_item"]["id"] == "song-two");
        assert_ne!(next["playback_generation"], s["playback_generation"]);
    }
    // Far from the last report of the page.
    remote_control(&host, "seek-absolute", Some(24.0));
    host.wait(|s| position(s) == 24.0);
    if pause {
        remote_control(&host, "pause", None);
        host.wait(|s| {
            s["media_output"]["target"] == "native" && s["media_output"]["desired_playing"] == false
        });
    }
    with_app(|app| {
        leave_background(app);
        Ok(())
    })
    .unwrap();
    let returned = host.wait(|s| s["media_output"]["target"] == "local");
    let command = &returned["player_control_command"];
    assert_eq!(command["item_id"], returned["current_item"]["id"]);
    assert_eq!(
        command["playback_generation"],
        returned["playback_generation"]
    );
    assert_eq!(command["play_intent"], !pause);
    assert_eq!(command["target_seconds"], 24.0);
    assert_eq!(returned["player_status"]["current_time"], 24.0);
    assert_eq!(returned["player_status"]["is_paused"], pause);
    if !pause {
        // The page has begun the seek, but reported nothing from there.
        ack_commands(&host);
    }
    assert_eq!(with_app(|app| Ok(enter_background(app))).unwrap(), !pause);
    let intent = with_app(|app| Ok(app.native().cast.local_play_intent.clone())).unwrap();
    let (generation, item, playing) = intent.unwrap();
    assert_eq!(returned["playback_generation"], generation);
    assert_eq!(returned["current_item"]["id"], item);
    assert_eq!(playing, !pause);
    if pause {
        assert_eq!(&host.snapshot()["player_control_command"], command);
    } else {
        let locked = host.snapshot();
        assert_eq!(locked["media_output"]["desired_playing"], true);
        assert_eq!(position(&locked), 24.0);
    }
}

#[test]
fn a_phone_locked_again_at_once_takes_its_song_back() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let background = &host.context.network.background;
    let heard = install(&host);
    start_native_controller(&host);
    page_plays(&host, 18.0, false);
    background.away(&host.context);
    host.wait(|s| s["media_output"]["target"] == "native");
    // The first run has not looked at its end yet, and the page has nothing.
    background.back();
    background.away(&host.context);
    host.wait(|_| background.report()["runs"] == 2);
    let s = host.snapshot();
    assert_eq!(s["media_output"]["target"], "native");
    assert_eq!(s["media_output"]["desired_playing"], true);
    assert_eq!(heard.lock().unwrap().held, [true, false, true]);
    background.back();
    host.wait(|s| s["media_output"]["target"] == "local");
    background.join();
    assert_eq!(heard.lock().unwrap().held, [true, false, true, false]);
}

#[test]
fn a_locked_phone_carries_out_what_its_page_did_not() {
    use crate::native_host::native_output::controller::enter_background;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    page_plays(&host, 18.0, false);
    remote_control(&host, "seek-absolute", Some(24.0));
    remote_control(&host, "pause", None);
    assert!(with_app(|app| Ok(enter_background(app))).unwrap());
    // No intermediate play while the controller drains the two commands.
    assert_eq!(host.snapshot()["media_output"]["desired_playing"], false);
    start_native_controller(&host);
    let s = host.wait(|s| s["media_output"]["desired_playing"] == false);
    assert_eq!(s["media_output"]["target"], "native");
    assert_eq!(position(&s), 24.0);
}

fn remote_control(host: &Host, action: &str, seconds: Option<f64>) {
    let s = host.snapshot();
    host.post(
        "/api/player/control",
        json!({"action":action,"playback_generation":s["playback_generation"],
            "item_id":s["current_item"]["id"],"target_seconds":seconds}),
    )
    .unwrap();
}

#[test]
#[ignore = "requires the same-build cast companion"]
fn a_locked_phone_sings_on_and_hands_the_song_back() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    let heard = install(&host);
    start_native_controller(&host);
    page_plays(&host, 3.0, false);
    let screen = Lifecycle(Arc::downgrade(&host.context));
    let control = |action: &str, seconds: Option<f64>| {
        let s = host.snapshot();
        host.post(
            "/api/player/control",
            json!({"action":action,"playback_generation":s["playback_generation"],
                "item_id":s["current_item"]["id"],"target_seconds":seconds}),
        )
        .unwrap();
    };

    // The Host goes on where the page was.
    screen.enter(Screen::Background, None);
    until("the song", &heard, |h| {
        h.playing && h.loud && h.frames > 24_000
    });
    let s = host.wait(|s| s["player_status"]["observed_phase"] == "playing" && position(s) > 3.5);
    assert_eq!(s["media_output"]["target"], "native");
    assert!(position(&s) < 9.0, "{}", position(&s));

    // Remotes keep their Host: pause, play, seek.
    control("pause", None);
    until("the pause", &heard, |h| !h.playing);
    let held = position(&host.wait(|s| s["player_status"]["is_paused"] == true));
    let frames = heard.lock().unwrap().frames;
    thread::sleep(Duration::from_millis(400));
    assert_eq!(heard.lock().unwrap().frames, frames);
    control("play", None);
    until("the song again", &heard, |h| h.playing && h.frames > frames);
    host.wait(|s| s["player_status"]["is_paused"] == false && position(s) >= held);
    control("seek-absolute", Some(27.0));
    host.wait(|s| s["player_status"]["is_paused"] == false && position(s) >= 27.5);

    // A call takes the device: the clock waits for the sound.
    let opened = {
        let mut heard = heard.lock().unwrap();
        heard.broken = true;
        heard.opened
    };
    until("the lost device", &heard, |h| h.closed >= opened);
    heard.lock().unwrap().broken = false;

    // The next song follows by itself, and history has the first.
    let s = host.wait(|s| {
        s["current_item"]["id"] == "song-two" && s["player_status"]["is_paused"] == false
    });
    assert_eq!(s["playlist"].as_array().unwrap().len(), 1);
    let later = position(&host.wait(|s| position(s) > 1.0));

    // The page is back: it gets the place, and the phone is silent.
    screen.enter(Screen::Foreground, None);
    until("the end", &heard, |h| h.closed == h.opened && !h.playing);
    let s = host
        .wait(|s| s["media_output"]["target"] == "local" && !s["player_control_command"].is_null());
    let command = &s["player_control_command"];
    assert_eq!(command["action"], "seek-absolute", "{command}");
    assert_eq!(command["play_intent"], true, "{command}");
    assert!(
        command["target_seconds"].as_f64().unwrap() >= later,
        "{command}"
    );
    assert_eq!(heard.lock().unwrap().held, [true, false]);
    let report = host.context.network.background.report();
    assert_eq!(report["failure"], "sound", "{report}");
    assert_eq!(
        (&report["runs"], &report["songs"].as_u64().map(|n| n >= 2)),
        (&json!(1), &Some(true))
    );
}

#[test]
fn lock_screen_does_not_repeat_a_relative_seek_while_ack_is_in_flight() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    page_plays(&host, 3., false);
    web_control(&host, "seek-relative", 12.);
    let reported = Instant::now();
    applied_report(&host, 15., false);
    assert!(!host.snapshot()["player_control_command"].is_null());
    assert!(relock());
    start_native_controller(&host);
    host.wait(|_| with_app(|app| Ok(app.native_output_control().is_none())).unwrap());
    // The only movement allowed is extrapolation since the page reported.
    let at = position(&host.snapshot());
    assert!(
        (15.0..=15.0 + reported.elapsed().as_secs_f64().min(10.) + 0.01).contains(&at),
        "{at}"
    );
}

#[test]
fn lock_screen_loading_page_intent_changes_no_media_observation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    page_plays(&host, 18., false);
    with_app(|app| {
        app.native_execute(crate::app_state::AppStateRequest::AdvanceToNext {
            expected_queue_version: None,
            schema_version: 1,
            expected_playback_generation: app.current_program()?.playback_generation,
            reset_av_delay: false,
            now: 12.,
        })?;
        Ok(())
    })
    .unwrap();
    claim_page(&host);
    let s = host.snapshot();
    let generation = &s["playback_generation"];
    assert_eq!(s["current_item"]["id"], "song-two");
    assert!(
        host.post(
            "/api/player/status",
            json!({
                "item_id":"song-one", "playback_generation":generation, "status_sequence":1,
                "intent_only":true, "play_intent":false
            })
        )
        .is_err()
    );
    let intent = |playing, seq| {
        host.post(
            "/api/player/status",
            json!({
                "item_id":"song-two", "playback_generation":generation, "status_sequence":seq,
                "intent_only":true, "play_intent":playing
            }),
        )
    };
    let paused = intent(false, 1);
    assert!(!relock(), "a pause while loading must prevent playback");
    paused.unwrap();
    let held = host.snapshot();
    assert_eq!(held["player_status"], s["player_status"]);
    assert_eq!(held["playback_generation"], *generation);
    intent(true, 2).unwrap();
    assert!(intent(false, 1).is_err());
    assert!(relock());
}

/// The page reports a choice while the song still loads. `covers`: the last
/// control that this choice already contains.
fn loading_intent(host: &Host, playing: bool, covers: u64) {
    let s = host.snapshot();
    host.post(
        "/api/player/status",
        json!({"item_id":s["current_item"]["id"],"playback_generation":s["playback_generation"],
            "status_sequence":SEQUENCE.fetch_add(1, Ordering::Relaxed),
            "intent_only":true,"play_intent":playing,"play_intent_control_seq":covers}),
    )
    .unwrap();
}

#[test]
fn lock_screen_a_choice_after_the_return_replaces_its_play_state_while_loading() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for returned_paused in [false, true] {
        for chosen in [false, true] {
            for acked in [false, true] {
                let host = unlock_at_forty(returned_paused);
                // A report from before the return does not name its controls.
                loading_intent(&host, returned_paused, last_control() - 2);
                loading_intent(&host, chosen, last_control());
                if acked {
                    ack_commands(&host);
                }
                let case = format!("returned_paused={returned_paused} acked={acked}");
                assert_eq!(relock(), chosen, "{case}");
                if chosen {
                    assert_eq!(position(&host.snapshot()), 40., "{case}");
                }
            }
        }
    }
}

#[test]
fn lock_screen_an_intent_from_before_the_return_does_not_replace_it() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for returned_paused in [false, true] {
        for acked in [false, true] {
            let host = unlock_at_forty(returned_paused);
            loading_intent(&host, returned_paused, last_control() - 2);
            if acked {
                ack_commands(&host);
            }
            assert_eq!(relock(), !returned_paused, "acked={acked}");
        }
    }
}

#[test]
fn lock_screen_a_remote_command_after_the_loading_choice_still_counts() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for chosen in [false, true] {
        let host = unlock_at_forty(false);
        loading_intent(&host, chosen, last_control());
        web_control(&host, "toggle-play", 0.);
        assert_eq!(relock(), !chosen);
    }
}

#[test]
fn lock_screen_applies_a_toggle_once_while_the_next_song_loads() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // The page can also answer a toggle by going on with its start.
    for (was_playing, result) in [(true, false), (false, true), (true, true)] {
        for ack in ["none", "before", "after"] {
            let host = Host::new();
            page_plays(&host, 18., false);
            with_app(|app| {
                app.native_execute(crate::app_state::AppStateRequest::AdvanceToNext {
                    expected_queue_version: None,
                    schema_version: 1,
                    expected_playback_generation: app.current_program()?.playback_generation,
                    reset_av_delay: false,
                    now: 12.,
                })?;
                Ok(())
            })
            .unwrap();
            claim_page(&host);
            loading_intent(&host, was_playing, last_control());
            web_control(&host, "toggle-play", 0.);
            if ack == "before" {
                ack_commands(&host);
            }
            loading_intent(&host, result, last_control());
            if ack == "after" {
                ack_commands(&host);
            }
            assert_eq!(relock(), result, "was_playing={was_playing} ack={ack}");
        }
    }
}

#[test]
fn lock_screen_carries_a_pending_pause_without_starting_or_replaying_it() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for action in ["pause", "toggle-play"] {
        let host = Host::new();
        page_plays(&host, 18., false);
        web_control(&host, action, 0.);
        let pending = host.snapshot()["player_control_command"].clone();
        if relock() {
            start_native_controller(&host);
            let s = host.wait(|s| {
                s["player_control_command"].is_null()
                    && s["media_output"]["desired_playing"] == false
            });
            assert_ne!(s["media_output"]["status"], "streaming");
        } else {
            assert_eq!(host.snapshot()["player_control_command"], pending);
        }
    }
}

fn unreported_pause(next_song: bool, action: &str, acked: bool) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    page_plays(&host, 18.0, false);
    if next_song {
        with_app(|app| {
            app.native_execute(crate::app_state::AppStateRequest::AdvanceToNext {
                expected_queue_version: None,
                schema_version: 1,
                expected_playback_generation: app.current_program()?.playback_generation,
                reset_av_delay: false,
                now: 12.0,
            })?;
            Ok(())
        })
        .unwrap();
    }
    web_control(&host, action, 0.);
    if acked {
        ack_commands(&host);
    }
    assert!(!relock(), "{action} next_song={next_song} acked={acked}");
    assert_eq!(
        host.snapshot()["player_control_command"].is_null(),
        acked,
        "a pause the page has not consumed stays queued"
    );
    // The page plays again and says so: locking works as before.
    ack_commands(&host);
    web_control(&host, "play", 0.);
    ack_commands(&host);
    page_plays(&host, 5.0, false);
    assert!(relock(), "next_song={next_song} acked={acked}");
}

#[test]
fn lock_screen_keeps_a_queued_pause() {
    unreported_pause(false, "pause", false);
}

#[test]
fn lock_screen_keeps_an_acked_pause() {
    unreported_pause(false, "pause", true);
}

#[test]
fn lock_screen_keeps_a_queued_pause_when_loading() {
    unreported_pause(true, "pause", false);
}

#[test]
fn lock_screen_keeps_an_acked_pause_when_loading() {
    unreported_pause(true, "pause", true);
}

#[test]
fn lock_screen_keeps_a_queued_toggle() {
    unreported_pause(false, "toggle-play", false);
}

#[test]
fn lock_screen_keeps_an_acked_toggle() {
    unreported_pause(false, "toggle-play", true);
}

#[test]
fn lock_screen_pending_pause_survives_reload_until_the_new_page_reports() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    page_plays(&host, 18., false);
    web_control(&host, "pause", 0.);
    ack_commands(&host);
    page_report(&host, 19., false, Some(json!(0)));
    assert!(!relock());
    with_app(|app| {
        app.native_release_claim();
        Ok(())
    })
    .unwrap();
    claim_page(&host);
    assert!(!relock());
    page_report(&host, 20., false, Some(json!(0)));
    assert!(relock());
}

#[test]
fn lock_screen_new_play_or_toggle_can_reverse_an_unreported_pause() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for action in ["play", "toggle-play"] {
        let host = Host::new();
        page_plays(&host, 18., false);
        web_control(&host, "pause", 0.);
        ack_commands(&host);
        web_control(&host, action, 0.);
        assert!(relock(), "{action}");
    }
}

#[test]
fn lock_screen_bounds_the_wait_for_a_previous_controller() {
    use crate::native_host::native_output::controller::leave_background;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let heard = install(&host);
    page_plays(&host, 3., false);
    assert!(relock());
    // With no maintenance worker, the handoff cannot finish.
    with_app(|app| {
        leave_background(app);
        Ok(())
    })
    .unwrap();
    let background = &host.context.network.background;
    background.away(&host.context);
    background.back();
    background.join();
    assert!(background.report()["failure"].is_null());
    let started = Instant::now();
    background.away(&host.context);
    while background.report()["failure"].is_null() && started.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(20));
    }
    background.close();
    assert_eq!(background.report()["failure"], "return_timeout");
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert!(heard.lock().unwrap().held.is_empty());
}

/// `gap`: from the unlock to the next lock. The earlier run needs up to 0.35 s
/// to hand its song back.
fn relock_after(gap: u64, paused: bool) {
    let host = Host::new();
    host.use_long_media();
    let heard = install(&host);
    page_plays(&host, 3.0, false);
    start_native_controller(&host);
    let background = &host.context.network.background;
    background.away(&host.context);
    until("first sound", &heard, |h| h.playing && h.frames > 0);
    host.wait(|s| s["media_output"]["status"] == "streaming" && position(s) > 3.5);
    if paused {
        web_control(&host, "pause", 0.);
        host.wait(|s| s["media_output"]["desired_playing"] == false);
        until("silence", &heard, |h| !h.playing);
    }
    let before = position(&host.snapshot());
    background.back();
    thread::sleep(Duration::from_millis(gap));
    background.away(&host.context);
    if paused {
        thread::sleep(Duration::from_millis(1200));
        assert!(!heard.lock().unwrap().playing, "gap={gap}");
    } else {
        until(&format!("sound after a relock, gap={gap}"), &heard, |h| {
            h.playing && h.held == [true, false, true]
        });
        host.wait(|s| s["media_output"]["status"] == "streaming");
        let now = position(&host.snapshot());
        assert!(
            (before - 1.0..before + 4.0).contains(&now),
            "{before} {now}"
        );
    }
    background.close();
    if paused {
        assert_eq!(heard.lock().unwrap().held, [true, false], "gap={gap}");
    }
}
#[test]
#[ignore = "requires the same-build cast companion"]
fn lock_screen_relocked_during_the_return_goes_on_playing() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for gap in [0, 120, 280, 900] {
        relock_after(gap, false);
    }
}
#[test]
#[ignore = "requires the same-build cast companion"]
fn lock_screen_relocked_during_the_return_stays_paused() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for gap in [0, 120, 280] {
        relock_after(gap, true);
    }
}
