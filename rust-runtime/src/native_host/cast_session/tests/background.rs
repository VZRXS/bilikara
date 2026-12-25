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
    let s = host.snapshot();
    let (item, generation) = (&s["current_item"], &s["playback_generation"]);
    host.post(
        "/api/player/claim-program",
        json!({"playback_generation":generation,"item_incarnation_id":item["item_incarnation_id"],
            "artifact_set_id":item["artifact_set_id"]}),
    )
    .unwrap();
    host.post(
        "/api/player/status",
        json!({"playback_generation":generation,"item_id":item["id"],"status_sequence":SEQUENCE.fetch_add(1, Ordering::Relaxed),
            "observed_phase":if paused {"paused"} else {"playing"},"is_paused":paused,
            "play_intent":!paused,"current_time":seconds,"duration":30.0}),
    )
    .unwrap();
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
