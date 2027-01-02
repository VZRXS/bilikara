// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The composited cast's link to the Host while the state lock is busy. No
//! companion: only what the generator reads and what it hands over.
use super::show::{Shared, host::Link};
use super::*;
use crate::dlna::cast_http::{LiveOptions, LiveProducer, LiveStream};
use crate::native_host_storage::slow_disk::SlowDisk;
use std::sync::mpsc;

const SHOW: (u64, u64) = (7, 3);

struct Fixture {
    link: Link,
    shared: Arc<Shared>,
    stream: Arc<LiveStream>,
    cancel: CancellationToken,
    _producer: LiveProducer,
}
fn open(host: &Host) -> Fixture {
    let cancel = CancellationToken::new();
    with_app(|app| {
        let program = app.current_program()?.playback_generation;
        let cast = &mut app.native().cast;
        (cast.operation, cast.generation) = SHOW;
        cast.playback_generation = program;
        cast.owns_playback = true;
        cast.output_enabled = true;
        cast.connected = true;
        cast.phase = Phase::Active;
        cast.cancel = cancel.clone();
        Ok(())
    })
    .unwrap();
    let shared = Arc::new(Shared::default());
    follow(&shared);
    let (stream, producer) = LiveStream::external(LiveOptions::default()).unwrap();
    let link = Link::open(
        host.context.clone(),
        SHOW,
        shared.clone(),
        stream.clone(),
        cancel.clone(),
    )
    .unwrap();
    Fixture {
        link,
        shared,
        stream,
        cancel,
        _producer: producer,
    }
}

/// Runs `change` in an action that keeps the state locked until it is let go.
pub(super) struct Busy {
    release: mpsc::Sender<()>,
    thread: thread::JoinHandle<()>,
}
impl Busy {
    pub(super) fn after(
        change: impl FnOnce(&mut crate::app_state::AppState) + Send + 'static,
    ) -> Self {
        let (locked, ready) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let thread = thread::spawn(move || {
            // The end of the first action announces the change; the next one
            // is what keeps everybody waiting.
            with_app(|app| {
                change(app);
                app.review_show();
                locked.send(()).unwrap();
                let _ = released.recv();
                Ok(())
            })
            .unwrap();
        });
        ready.recv().unwrap();
        Self { release, thread }
    }
    pub(super) fn end(self) {
        self.release.send(()).unwrap();
        self.thread.join().unwrap();
    }
}
/// For what can be asked again while the state stays locked. An answer that
/// waits is late every time, one that the machine held up is not.
fn quickly<T>(what: &str, mut action: impl FnMut() -> T) -> T {
    let mut late = Vec::new();
    while late.len() < 5 {
        let began = Instant::now();
        let result = action();
        let took = began.elapsed();
        if took < Duration::from_millis(150) {
            return result;
        }
        late.push(took);
    }
    panic!("{what} took {late:?}");
}
/// The worker lets the show go on with what the Host is at.
fn follow(shared: &Shared) {
    with_app(|app| {
        shared.go_on(super::show::on_now(app)?);
        Ok(())
    })
    .unwrap();
}
/// The queue moves to another song, as after a Next.
fn move_on(app: &mut crate::app_state::AppState) {
    let generation = app.current_program().unwrap().playback_generation;
    worker::advance_locked(app, generation).unwrap();
}
pub(super) fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}
pub(super) fn readers() -> usize {
    with_app(|app| Ok(app.artifact_reader_count())).unwrap()
}
fn current(host: &Host) -> String {
    host.snapshot()["current_item"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}
/// The songs that started, and whether their end was recorded.
fn played() -> Vec<(String, bool)> {
    let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
    snapshot
        .session_played
        .iter()
        .map(|entry| (entry.item_id.clone(), entry.ended_at.is_some()))
        .collect()
}
pub(super) fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |tasks| {
        tasks
            .flatten()
            .filter(|t| {
                std::fs::read_to_string(t.path().join("comm"))
                    .is_ok_and(|name| name.trim() == "cast-show-state")
            })
            .count()
    })
}

#[test]
fn a_busy_state_cannot_hide_the_end_of_a_show() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    type Change = fn(&mut crate::app_state::AppState);
    let endings: [(&str, Change); 5] = [
        ("cancelled", |app| app.native().cast.cancel.cancel()),
        ("replaced", |app| app.native().cast.operation += 1),
        ("restarted", |app| app.native().cast.generation += 1),
        ("another show", |app| app.native().cast.show = None),
        ("shut down", |app| {
            *app.native() = Default::default();
        }),
    ];
    for (name, end) in endings {
        let show = open(&host);
        assert!(!show.link.cancelled(), "{name}");
        let busy = Busy::after(end);
        quickly(name, || assert!(show.link.cancelled(), "{name}"));
        busy.end();
        assert!(show.link.cancelled(), "{name} is final");
    }
    // The Host's own stop and the stream's end need no state at all.
    let show = open(&host);
    let busy = Busy::after(|_| ());
    show.cancel.cancel();
    assert!(show.link.cancelled());
    busy.end();
    drop(show);
    let show = open(&host);
    let busy = Busy::after(|_| ());
    show.stream.cancel();
    assert!(show.link.cancelled());
    busy.end();
    drop(show);
    assert_eq!(readers(), 0);
}

#[test]
fn a_held_show_sends_nothing_and_continues_only_when_the_hold_ends() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let show = open(&host);
    assert!(!show.link.held());
    for (name, hold, end) in [
        (
            "output off",
            (|app| app.native().cast.output_enabled = false) as fn(&mut crate::app_state::AppState),
            (|app| app.native().cast.output_enabled = true) as fn(&mut crate::app_state::AppState),
        ),
        (
            "room held",
            |app| app.native().cast.begin_hold(true),
            |app| app.native().cast.clear_transient_track(false),
        ),
    ] {
        let busy = Busy::after(hold);
        quickly(name, || assert!(show.link.held(), "{name}"));
        // Its transitions wait too: the receiver may not be showing it.
        let program = show.link.view().program;
        show.link.finished(program);
        busy.end();
        thread::sleep(Duration::from_millis(100));
        assert!(!played().iter().any(|(_, ended)| *ended), "{name}");
        assert!(show.link.held() && !show.link.cancelled(), "{name}");
        let busy = Busy::after(end);
        assert!(!show.link.held(), "{name}");
        busy.end();
    }
}

#[test]
fn a_stale_copy_keeps_its_files_but_opens_nothing_revoked() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let show = open(&host);
    let view = show.link.view();
    let item = view.current.clone().unwrap();
    let open_item = |view: &super::show::host::View| {
        media::leased_inputs(&host.context, &item, view.leases().unwrap(), true)
    };
    let opened = open_item(&view).unwrap();
    assert!(show.link.current());
    // The song leaves the queue while something else keeps the state busy.
    let busy = Busy::after(move_on);
    quickly("refresh", || {
        for _ in 0..200 {
            assert!(!show.link.refresh());
        }
    });
    // The copy is out of date and says so: the generator opens nothing from
    // it. What it had open stays readable until it lets go.
    assert_eq!(show.link.view().program, view.program);
    assert!(!show.link.current());
    assert!(opened.video.is_file() && opened.audio.is_file());
    // The next song's first picture stands behind its announcement: its files
    // are at hand as well, and stay while the state is busy.
    let next = view.queue.upcoming[0].clone();
    let still =
        media::leased_inputs(&host.context, &next, view.leases_of(&next).unwrap(), false).unwrap();
    assert!(still.video.is_file());
    // Leases admit exactly what AppState admitted.
    let mut other = item.clone();
    other.video_media_url = view.queue.upcoming[0].video_media_url.clone();
    let refused = media::leased_inputs(&host.context, &other, view.leases().unwrap(), true);
    assert_eq!(refused.err().unwrap().code, "stale_media");
    busy.end();
    eventually("a new copy", || {
        show.link.refresh();
        show.link.view().program != view.program && show.link.current()
    });
    assert_eq!(show.link.view().current.as_ref().unwrap().id, "song-two");
    drop((opened, still, view));
    drop(show);
    assert_eq!(readers(), 0, "no lease outlives the show");
}

#[test]
fn an_announced_change_waits_for_a_copy_that_covers_it() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let show = open(&host);
    let before = show.link.view();
    with_app(|app| {
        app.native().cast.paused = true;
        Ok(())
    })
    .unwrap();
    let busy = Busy::after(|_| ());
    show.shared.retarget();
    assert!(!quickly("refresh", || show.link.refresh()));
    assert_eq!(show.link.view().version, before.version);
    assert!(!show.link.view().paused, "decided from the last copy");
    busy.end();
    eventually("the pause", || {
        show.link.refresh();
        show.link.view().version != before.version
    });
    assert!(show.link.view().paused);
}

#[test]
fn transitions_are_few_and_saved_in_order_without_holding_the_show() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    let show = open(&host);
    let program = show.link.view().program;
    let item = show.link.view().current.as_ref().unwrap().id.clone();
    let busy = Busy::after(|_| ());
    // Each round on its own: the sum only measures the machine.
    for _ in 0..500 {
        quickly("one round of a whole song", || {
            show.link.started(program, &item).unwrap();
            show.link.finished(program);
            show.link.advance(program);
            show.link.refresh();
        });
    }
    quickly("an early question", || {
        assert!(!show.link.ever_started());
        assert!(!show.link.advanced(program, Duration::from_millis(20)));
    });
    // One of them is already waiting for the lock.
    assert!(show.link.waiting_commits() <= 3);
    let slow = SlowDisk::between(100, 200);
    busy.end();
    // The end of the song is on the disk before the next one is promoted.
    let saved = host.context.directory.join("host-state.json");
    let read = || -> Value { serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap() };
    eventually("the promotion", || {
        let on_disk = read();
        let id = &on_disk["state"]["current_item"]["id"];
        assert!(id == "song-one" || id == "song-two", "{id}");
        id == "song-two"
    });
    drop(slow);
    eventually("the answer", || {
        show.link.advanced(program, Duration::from_millis(50))
    });
    assert!(show.link.ever_started() && !show.link.failed());
    let (promoted, _) = show.link.promoted(program).unwrap();
    assert_eq!(promoted, "song-two", "announced by this show already");
    eventually("a copy of the next song", || {
        show.link.refresh();
        show.link.view().program != program
    });
    let after = host.snapshot();
    assert_eq!(after["current_item"]["id"], "song-two");
    assert_eq!(after["playlist"].as_array().unwrap().len(), 1);
    assert_eq!(played(), [("song-one".to_owned(), true)]);
}

/// Nothing announces a change of the track. One outside the opened pair ends
/// the segment, and the next one has to open the new track.
#[test]
fn a_change_of_track_is_read_before_it_is_opened() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_initial_storage(30, None, true);
    let show = open(&host);
    with_app(|app| {
        let cast = &mut app.native().cast;
        (cast.l1, cast.delivered) = (true, true);
        Ok(())
    })
    .unwrap();
    let track = || {
        let view = show.link.view();
        let item = view.current.as_ref().unwrap();
        item.selected_audio_variant_id.clone()
    };
    assert_ne!(track(), "alternate");
    let item = host.snapshot()["current_item"].clone();
    host.post(
        "/api/player/audio-variant",
        json!({"item_id":item["id"],"expected_item_incarnation_id":item["item_incarnation_id"],
            "variant_id":"alternate"}),
    )
    .unwrap();
    show.link.reread(Duration::from_secs(20));
    assert_eq!(track(), "alternate");
    // A commit on its way to the disk holds the stream up only for so long.
    let busy = Busy::after(|_| {});
    let read = show.link.view();
    quickly("a copy that cannot be had", || {
        show.link.reread(Duration::from_millis(50))
    });
    assert!(Arc::ptr_eq(&show.link.view(), &read));
    busy.end();
    assert!(!show.link.failed());
}

/// A chosen song usually gets an address of its own. The old stream may have
/// begun to compose it by then, but nobody will see that.
#[test]
fn a_chosen_song_has_not_started_before_the_worker_follows() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for same_stream in [false, true] {
        let host = Host::new();
        let show = open(&host);
        let first = show.link.view().program;
        with_app(|app| {
            move_on(app);
            Ok(())
        })
        .unwrap();
        eventually("a copy of the chosen song", || {
            show.link.refresh();
            show.link.view().program != first
        });
        let chosen = show.link.view().program;
        show.link.started(chosen, "song-two").unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(!show.link.ever_started());
        assert_eq!(played(), []);
        if same_stream {
            follow(&show.shared);
            eventually("the start", || show.link.ever_started());
            assert_eq!(played(), [("song-two".to_owned(), false)]);
        } else {
            show.cancel.cancel();
            drop(show);
            assert_eq!(played(), []);
        }
    }
}

#[test]
fn a_waiting_advance_moves_the_queue_once_whoever_is_first() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // Another song was chosen while the advance waited for the disk.
    {
        let host = Host::new();
        let show = open(&host);
        let program = show.link.view().program;
        let busy = Busy::after(move_on);
        show.link.finished(program);
        show.link.advance(program);
        busy.end();
        eventually("an answer", || {
            show.link.advanced(program, Duration::from_millis(50))
        });
        assert_eq!(current(&host), "song-two");
        assert!(!show.link.failed());
        assert_eq!(show.link.promoted(program), None, "not by this show");
    }
    // Next was accepted for the ending song, but the worker had not taken it.
    {
        let host = Host::new();
        let show = open(&host);
        let program = show.link.view().program;
        let busy = Busy::after(|app| {
            let cast = &mut app.native().cast;
            cast.control = Some(Control::Next);
            cast.control_busy = true;
        });
        show.link.advance(program);
        busy.end();
        eventually("an answer", || {
            show.link.advanced(program, Duration::from_millis(50))
        });
        with_app(|app| {
            let cast = &app.native().cast;
            assert!(cast.control.is_none() && !cast.control_busy);
            Ok(())
        })
        .unwrap();
        assert_eq!(current(&host), "song-two");
    }
}

#[test]
fn an_ended_show_commits_nothing_and_leaves_nothing_behind() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    for end in [
        (|app| app.native().cast.cancel.cancel()) as fn(&mut crate::app_state::AppState),
        |app| app.native().cast.output_enabled = false,
        |app| app.native().cast.generation += 1,
    ] {
        let show = open(&host);
        let program = show.link.view().program;
        assert!(readers() > 0);
        let busy = Busy::after(end);
        show.link.finished(program);
        show.link.advance(program);
        busy.end();
        // The generator ends the link; at most one save is on its way.
        let slow = SlowDisk::between(150, 150);
        let began = Instant::now();
        drop(show);
        let took = began.elapsed();
        drop(slow);
        assert!(took < Duration::from_secs(2), "{took:?}");
        // It was joined; the system may list it for another moment.
        eventually("no detached thread", || threads() == 0);
        assert_eq!(readers(), 0, "no lease");
        thread::sleep(Duration::from_millis(50));
        let after = host.snapshot();
        assert_eq!(after["current_item"]["id"], "song-one");
        assert!(!played().iter().any(|(_, ended)| *ended));
    }
}
