// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Actual loopback SOAP and HTTP reads with T3's trusted companion.
use super::*;
use crate::app_state::{AppStateRequest, native_session::GLOBAL_APP_TEST_LOCK};
use crate::dlna::purek::sample_codes;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    time::Instant,
};

#[test]
#[ignore = "requires the same-build cast companion"]
fn pacing_l1_worker_counts_the_rebuilt_file_origin_once() {
    use crate::dlna::cast_http::{CastEndpoint, Observation};
    use bilikara_rust::download_pacing::Health;

    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.use_long_media();
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().read_tail_first = true;
    host.connect_file(receiver.renderer());
    let first = host.wait(|s| {
        s["media_output"]["status"] == "streaming"
            && !receiver.state.lock().unwrap().tail_reads.is_empty()
    });
    let generation = first["cast"]["generation"].as_u64().unwrap();
    receiver.state.lock().unwrap().position = 8;
    host.wait(|s| s["cast"]["position"] == 8.0);
    // A tail-reading receiver gets a new file cut at a later keyframe.
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["pipeline_level"] == "L1"
            && s["media_output"]["status"] == "streaming"
    });
    let origin = with_app(|app| Ok(app.native().cast.file_origin)).unwrap();
    assert!((4.0..=14.0).contains(&origin), "cut origin {origin}");
    {
        let mut r = receiver.state.lock().unwrap();
        r.duration = 100;
        r.position = 12;
    }
    host.wait(|s| {
        s["cast"]["position"] == origin + 12.0
            && with_app(|app| {
                Ok(app
                    .native()
                    .cast
                    .fresh_file_sample(Instant::now())
                    .is_some())
            })
            .unwrap()
    });
    receiver.state.lock().unwrap().position = 14;
    host.wait(|s| {
        s["cast"]["position"] == origin + 14.0
            && with_app(|app| Ok(app.native().cast.file_playback_progressing(Instant::now())))
                .unwrap()
                == Some(true)
    });

    // Loopback is exempt from download pacing. Supply only the endpoint
    // admission and HTTP statistics; keep the worker's actual SOAP samples.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let endpoint = rt.block_on(CastEndpoint::bind_pipeline()).unwrap();
    let (thin, buffered) = with_app(|app| {
        let session = app.native();
        let key = (session.cast.operation, session.cast.generation);
        let previous = session.pacing.endpoint.replace((
            key.0,
            endpoint.observer(),
            std::net::Ipv4Addr::new(192, 168, 0, 2),
        ));
        let observe = |end| {
            session.pacing_observation(
                key,
                Some(Observation {
                    kind: "file",
                    file_bytes: Some(100_000_000),
                    file_range: Some((0, end)),
                    health: Health::FileStall,
                    readers: 1,
                    pending_ms: 800,
                    ..Default::default()
                }),
            )
        };
        let result = (observe(30_000_000), observe(35_000_000));
        session.pacing.endpoint = previous;
        Ok(result)
    })
    .unwrap();
    rt.block_on(endpoint.shutdown());
    let thin = thin.unwrap();
    assert_eq!(thin.lead_ms, Some(16_000), "L1 cut origin {origin}");
    assert_eq!(thin.health, Health::FileStall);
    assert_eq!(thin.delivery().pending_ms, 800);
    let buffered = buffered.unwrap();
    assert_eq!(buffered.lead_ms, Some(21_000));
    assert_eq!(buffered.health, Health::Healthy);
}

#[tokio::test]
async fn pacing_file_buffer_cycles_admit_the_due_head_but_not_a_stalled_reader() {
    use crate::app_state::native_session::NativeSession;
    use crate::dlna::cast_http::{CastEndpoint, Observation};
    use bilikara_rust::download_pacing::{Health, Input, Next, Policy};

    let endpoint = CastEndpoint::bind_pipeline().await.unwrap();
    let mut session = NativeSession::default();
    session.pacing.endpoint = Some((
        7,
        endpoint.observer(),
        std::net::Ipv4Addr::new(192, 168, 0, 2),
    ));
    let cast = &mut session.cast;
    cast.operation = 7;
    cast.generation = 3;
    cast.mode = Mode::File;
    cast.phase = Phase::Active;
    cast.output_enabled = true;
    cast.owns_playback = true;
    cast.duration = 100.;
    let now = Instant::now();
    for age in [6, 4, 2, 0] {
        cast.observe_file_position(now - Duration::from_secs(age), Some(70. - age as f64));
    }
    let observe = |session: &NativeSession, end, pending_ms| {
        session
            .pacing_observation(
                (7, 3),
                Some(Observation {
                    kind: "file",
                    file_bytes: Some(100_000_000),
                    file_range: Some((0, end)),
                    readers: usize::from(pending_ms > 0),
                    pending_ms,
                    health: if pending_ms >= 500 {
                        Health::FileStall
                    } else {
                        Health::Congested
                    },
                    ..Default::default()
                }),
            )
            .unwrap()
    };
    let mut p = Policy::default();
    // 9000036 08:02:12–16, normalized to the same receiver position.
    for (t, lead, pending) in [
        (0, 7935, 835),
        (1, 5935, 1837),
        (2, 5935, 2838),
        (3, 3935, 3839),
        (4, 7412, 468),
    ] {
        let obs = observe(&session, 70_000_000 + lead * 1000, pending);
        p = p.step(Input {
            now_ms: t * 1000,
            stream: Some((7, 3)),
            next: Some(Next {
                token: 42,
                playback: 1,
                remaining_ms: 30_000 - t * 1000,
            }),
            health: obs.health,
            delivery: obs.delivery(),
            link: Some((5240, 2401)),
            downloading: true,
            ..Default::default()
        });
        assert_eq!(
            p.urgent.map(|n| n.token),
            Some(42),
            "lead {lead}, pending {pending}"
        );
        assert_eq!(obs.pending_ms, pending);
        assert_eq!(p.urgent_kbps, 16_000, "no PHY growth at {lead} ms");
    }
    let stuck = observe(&session, 76_000_000, 5000);
    assert_eq!(stuck.delivery().pending_ms, 5000);
    assert!(
        p.step(Input {
            stream: Some((7, 3)),
            delivery: stuck.delivery(),
            ..Default::default()
        })
        .paused
    );
    let thin = observe(&session, 72_999_000, 800);
    assert_eq!(thin.health, Health::FileStall);
    assert_eq!(thin.delivery().pending_ms, 800);
    assert_eq!(observe(&session, 73_000_000, 800).health, Health::Healthy);
    assert_eq!(observe(&session, 73_000_000, 4999).health, Health::Healthy);
    assert!(observe(&session, 78_000_000, 0).delivery().gap);
    session.cast.observe_file_position(now, Some(70.));
    assert_eq!(observe(&session, 78_000_000, 800).health, Health::FileStall);
    endpoint.shutdown().await;
}

#[tokio::test]
async fn pacing_file_only_deep_or_complete_coverage_earns_fast_link_growth() {
    use crate::app_state::native_session::NativeSession;
    use crate::dlna::cast_http::{CastEndpoint, Observation};
    use bilikara_rust::download_pacing::{Health, Input, Next, Policy};

    let endpoint = CastEndpoint::bind_pipeline().await.unwrap();
    let mut session = NativeSession::default();
    session.pacing.endpoint = Some((
        7,
        endpoint.observer(),
        std::net::Ipv4Addr::new(192, 168, 0, 2),
    ));
    let cast = &mut session.cast;
    cast.operation = 7;
    cast.generation = 3;
    cast.owns_playback = true;
    cast.output_enabled = true;
    cast.duration = 100.;
    cast.position = 70.;
    let now = Instant::now();
    cast.advancing_file_for_pacing_test(now - Duration::from_secs(4));
    cast.observe_file_position(now - Duration::from_secs(2), Some(72.));
    cast.observe_file_position(now, Some(74.));
    let sample = |ms, end, due: bool| {
        let obs = session
            .pacing_observation(
                (7, 3),
                Some(Observation {
                    kind: "file",
                    file_bytes: Some(100_000_000),
                    file_range: Some((0, end)),
                    pending_ms: 835,
                    readers: 1,
                    health: Health::FileStall,
                    ..Default::default()
                }),
            )
            .unwrap();
        Input {
            now_ms: ms,
            stream: Some((7, 3)),
            link: Some((5240, 2401)),
            downloading: true,
            health: obs.health,
            delivery: obs.delivery(),
            next: due.then_some(Next {
                token: 42,
                playback: 1,
                remaining_ms: 25_000,
            }),
            ..Default::default()
        }
    };
    for due in [false, true] {
        let budget = |p: Policy| if due { p.urgent_kbps } else { p.kbps };
        let mut p = Policy::default();
        for t in 0..=5 {
            p = p.step(sample(t * 1000, 77_000_000, due));
            assert_eq!(p.urgent.is_some(), due);
            assert_eq!(budget(p), 16_000);
        }
        // The shallow window must not prepay the first second of ramp.
        p = p.step(sample(6000, 94_000_000, due));
        assert_eq!(budget(p), 16_000);
        p = p.step(sample(7000, 94_000_000, due));
        assert_eq!(budget(p), 24_000);
        for t in 8..=16 {
            p = p.step(sample(t * 1000, 94_000_000, due));
        }
        assert_eq!(budget(p), 384_000);
        p = p.step(sample(17_000, 80_000_000, due));
        assert_eq!(budget(p), if due { 16_000 } else { 48_000 });
    }
    endpoint.shutdown().await;
}

#[tokio::test]
async fn pacing_file_fully_delivered_tail_is_not_a_reconnect_gap() {
    use crate::app_state::native_session::NativeSession;
    use crate::dlna::cast_http::{CastEndpoint, Observation};
    use bilikara_rust::download_pacing::Health;
    let endpoint = CastEndpoint::bind_pipeline().await.unwrap();
    let mut session = NativeSession::default();
    session.pacing.endpoint = Some((
        7,
        endpoint.observer(),
        std::net::Ipv4Addr::new(192, 168, 0, 2),
    ));
    let cast = &mut session.cast;
    cast.operation = 7;
    cast.mode = Mode::File;
    cast.phase = Phase::Active;
    cast.output_enabled = true;
    cast.owns_playback = true;
    cast.duration = 100.;
    let now = Instant::now();
    cast.observe_file_position(now - Duration::from_secs(2), Some(86.));
    cast.observe_file_position(now, Some(88.));
    let observe = |span| {
        session
            .pacing_observation(
                (7, session.cast.generation),
                Some(Observation {
                    kind: "file",
                    file_bytes: Some(100_000_000),
                    file_range: Some(span),
                    ..Default::default()
                }),
            )
            .unwrap()
    };
    let complete = observe((0, 100_000_000));
    assert!(!complete.delivery().gap);
    assert_eq!(complete.health, Health::Healthy);
    let mut p = bilikara_rust::download_pacing::Policy::default();
    for now_ms in [0, 1000] {
        p = p.step(bilikara_rust::download_pacing::Input {
            now_ms,
            stream: Some((7, 3)),
            link: Some((5240, 2401)),
            downloading: true,
            delivery: complete.delivery(),
            health: complete.health,
            ..Default::default()
        });
    }
    assert_eq!(p.kbps, 24_000);
    assert!(observe((0, 99_999_999)).delivery().gap);
    assert!(observe((90_000_000, 100_000_000)).delivery().gap);
    endpoint.shutdown().await;
}

impl State {
    pub(crate) fn advancing_file_for_pacing_test(&mut self, now: Instant) {
        self.phase = Phase::Active;
        self.mode = Mode::File;
        self.observe_file_position(now - Duration::from_secs(2), Some(self.position - 2.));
        self.observe_file_position(now, Some(self.position));
    }
}

#[tokio::test]
async fn pacing_buffered_file_uses_only_fresh_receiver_progress() {
    use crate::app_state::native_session::NativeSession;
    use crate::dlna::cast_http::{CastEndpoint, Observation};
    use bilikara_rust::download_pacing::{Health, Input, Next, Policy};

    let endpoint = CastEndpoint::bind_pipeline().await.unwrap();
    let mut session = NativeSession::default();
    session.pacing.endpoint = Some((
        7,
        endpoint.observer(),
        std::net::Ipv4Addr::new(192, 168, 0, 2),
    ));
    let cast = &mut session.cast;
    cast.mode = Mode::File;
    cast.operation = 7;
    cast.generation = 3;
    cast.phase = Phase::Active;
    cast.output_enabled = true;
    cast.owns_playback = true;
    cast.duration = 100.0;

    let range = std::cell::Cell::new(Some((0, 52_500_000)));
    let observe = |session: &NativeSession, pending_ms| {
        let sample = Observation {
            kind: "file",
            file_bytes: Some(125_000_000),
            file_range: range.get(),
            health: if pending_ms >= 500 {
                Health::FileStall
            } else {
                Health::Unknown
            },
            readers: usize::from(pending_ms > 0),
            pending_ms,
            ..Default::default()
        };
        let obs = session.pacing_observation((7, 3), Some(sample)).unwrap();
        assert_eq!((obs.readers, obs.pending_ms), (sample.readers, pending_ms));
        let p = Policy::default().step(Input {
            stream: Some((7, 3)),
            health: obs.health,
            delivery: obs.delivery(),
            next: Some(Next {
                token: 42,
                playback: 3,
                remaining_ms: 29_000,
            }),
            downloading: true,
            ..Default::default()
        });
        (obs, p)
    };
    let now = Instant::now();
    for (age, value) in [(10, 12.), (8, 14.), (2, 20.)] {
        session
            .cast
            .observe_file_position(now - Duration::from_secs(age), Some(value));
        assert_eq!(observe(&session, 0).1.kbps, 4000);
    }
    session.cast.observe_file_position(now, Some(22.));
    for pending in [0, 6100] {
        let (obs, policy) = observe(&session, pending);
        assert_eq!(obs.health, Health::Healthy);
        assert!(!policy.paused);
        assert_eq!(policy.urgent.unwrap().token, 42);
        assert_eq!(policy.urgent_kbps, 20_000);
    }
    // 100 s, 125 MB, receiver at 22 s. Missing, thin or disjoint
    // coverage must not turn an actual FileStall into healthy playback.
    for span in [None, Some((0, 52_498_750)), Some((35_000_000, 125_000_000))] {
        range.set(span);
        let (obs, p) = observe(&session, 800);
        assert_eq!(obs.health, Health::FileStall);
        assert_eq!(obs.delivery().pending_ms, 800);
        assert!(p.urgent.is_none());
        assert!(observe(&session, 6100).1.paused);
        assert_eq!(observe(&session, 0).1.kbps, 4000);
    }
    // L1 starts at source time 20. A quarter of its 80s file is
    // delivered (20s); the receiver has already played two seconds.
    session.cast.file_origin = 20.;
    range.set(Some((0, 31_250_000)));
    assert_eq!(observe(&session, 800).0.health, Health::FileStall);
    range.set(Some((0, 34_375_000)));
    assert_eq!(observe(&session, 800).0.health, Health::Healthy);
    session.cast.phase = Phase::Recovering;
    assert_eq!(observe(&session, 0).1.kbps, 4000);
    session.cast.phase = Phase::Active;
    session.cast.playback_generation += 1;
    assert_eq!(observe(&session, 0).1.kbps, 4000);
    session.cast.observe_file_position(now, Some(23.));
    session.cast.observe_file_position(now, Some(23.));
    assert_eq!(observe(&session, 0).1.kbps, 4000);
    assert!(observe(&session, 6100).1.paused);
    session.cast.observe_file_position(now, None);
    assert_eq!(observe(&session, 0).1.kbps, 4000);
    endpoint.shutdown().await;
}

#[test]
fn receivers_needing_scan_authorization_are_projected_without_names_or_connect_targets() {
    let mut state = State::default();
    state
        .authorization_required
        .push(crate::dlna::GatedReceiver {
            authority: "192.168.31.183:49152".into(),
            udn: "uuid:b73f7bba".into(),
            server: "Portable SDK for UPnP devices/17.1.8".into(),
            local_address: std::net::Ipv4Addr::new(192, 168, 31, 156),
            device_key: "gated-key".into(),
        });
    let snapshot = state.snapshot(&crate::app_state::cast::Preferences::default());
    assert_eq!(
        snapshot["authorization_required"],
        serde_json::json!([{"device_key":"gated-key","address":"192.168.31.183:49152","reason":"authorization_required"}])
    );
    // Not a renderer: it can neither be connected nor named from discovery.
    assert_eq!(snapshot["renderers"], serde_json::json!([]));
    assert!(state.discovered_pairing_location(None).is_none());
    assert_eq!(snapshot["room_target"], serde_json::Value::Null);
}

#[test]
fn purek_pairing_fallback_uses_only_a_selected_or_unambiguous_discovered_receiver() {
    let fixture = crate::dlna::test_support::Fixture::start(vec![]);
    let mut receiver = fixture.renderer();
    fixture.join();
    let mut state = State::default();
    state.renderers.push(receiver.clone());
    assert_eq!(state.discovered_pairing_location(None), None);
    receiver.description.vendor_class = crate::dlna::dlna_policy::VendorClass::Dolphinstar;
    receiver.description.id = "uuid:first".into();
    let key = renderer_key(&receiver);
    let location = receiver.description.location.clone();
    state.renderers.push(receiver.clone());
    assert_eq!(
        state.discovered_pairing_location(None),
        Some(location.as_str())
    );
    receiver.description.id = "uuid:second".into();
    receiver.description.location = "http://10.2.3.4:50201/description.xml".into();
    state.renderers.push(receiver);
    assert_eq!(state.discovered_pairing_location(None), None);
    state.selected = Some(key);
    assert_eq!(
        state.discovered_pairing_location(None),
        Some(location.as_str())
    );
    assert_eq!(state.discovered_pairing_location(Some("stale")), None);
}

#[path = "tests/background.rs"]
mod background;
#[path = "tests/early_switch.rs"]
mod early_switch;
#[path = "tests/ended_on_host.rs"]
mod ended_on_host;
#[path = "tests/endpoint.rs"]
mod endpoint;
#[path = "tests/host_only.rs"]
mod host_only;
#[path = "tests/live_pause.rs"]
mod live_pause;
#[path = "tests/local_video.rs"]
mod local_video;
#[path = "tests/network_retry.rs"]
mod network_retry;
#[path = "tests/pipeline_faults.rs"]
mod pipeline_faults;
#[path = "tests/show_control.rs"]
mod show_control;
#[path = "tests/show_link.rs"]
mod show_link;
#[path = "tests/show_state.rs"]
mod show_state;
#[path = "tests/stays_stopped.rs"]
mod stays_stopped;
#[path = "tests/tail_start.rs"]
mod tail_start;
#[path = "tests/tail_wait.rs"]
mod tail_wait;
#[path = "tests/without_length.rs"]
mod without_length;

const OTHER_APP: &str = "http://fixture.invalid/another-app";

/// Media that plays in real time and stops at its end.
struct Media {
    end: f64,
    position: f64,
    at: Instant,
    /// Where the song really was when a command took it off the screen.
    pauses: Vec<f64>,
    stops: Vec<f64>,
    ended: usize,
}
impl ReceiverState {
    fn tick(&mut self, action: &str) {
        let now = Instant::now();
        let playing = self.state == "PLAYING";
        let Some(media) = &mut self.media else {
            return;
        };
        if playing && !self.stalled && !self.loading.load(Ordering::Acquire) {
            media.position += now.duration_since(media.at).as_secs_f64();
        }
        media.at = now;
        match action {
            "Pause" if playing => media.pauses.push(media.position),
            "Stop" if self.state != "STOPPED" => media.stops.push(media.position),
            "SetAVTransportURI" => media.position = 0.0,
            _ => {}
        }
        if self.state != "TRANSITIONING" {
            self.waiting = None;
        }
        if let (true, true, Some(_)) = (playing, media.position >= media.end, self.waits_at_end) {
            media.position = media.end;
            self.state = "TRANSITIONING";
            self.waiting = Some(now);
        } else if self.stops_between_reads && action != "GetPositionInfo" {
            media.position = media.position.min(media.end);
        } else if self
            .waits_at_end
            .zip(self.waiting)
            .is_some_and(|(most, since)| now - since >= most)
            || playing && media.position >= media.end
        {
            media.ended += 1;
            media.position = if self.keeps_time_at_end {
                media.end
            } else {
                0.0
            };
            self.over_after.get_or_insert(self.actions.len());
            if self.taken_between {
                self.track_uri = Some(OTHER_APP.into());
            }
            self.state = "STOPPED";
        }
        self.position = media.position as u64;
        self.position_ms = (media.position.fract() * 1000.0) as u64;
    }
}
struct ReceiverState {
    media: Option<Media>,
    /// At the end of its media it waits this long for more, on the last
    /// picture, before it stops.
    waits_at_end: Option<Duration>,
    waiting: Option<Instant>,
    /// It stops after it named its state and before it is asked for the
    /// position, which is zero by then.
    stops_between_reads: bool,
    /// Another app took it over at that moment and ends right after.
    taken_between: bool,
    /// It stops with its clock still at the end.
    keeps_time_at_end: bool,
    /// The first question for its state after that gets no answer: "error",
    /// or "hang" until the Host gives up.
    fails_when_over: Option<&'static str>,
    /// How many requests had come when its media was over.
    over_after: Option<usize>,
    /// Questions of the monitor without an answer yet, and the most at once.
    asking: (usize, usize),
    /// A file ends where its metadata says; after a reconnect it holds only
    /// the rest of the song.
    declared_length: bool,
    /// Reads a file where it plays: its first quarter on Play, and on a Seek
    /// from here to there of the rest. Many receivers never ask for what they
    /// skipped.
    jumps: Option<(f64, f64)>,
    /// What it asked for on the last Seek is not all there yet. It waits: a
    /// file that is still being rendered can take seconds.
    loading: Arc<AtomicBool>,
    /// With all of that there it still takes this much longer to begin, up to
    /// two seconds of it after a Play.
    starts_late: Duration,
    /// These Seeks are answered but not followed.
    ignore_seeks: usize,
    /// A Seek lands on a picture this many seconds before its target.
    seek_short: f64,
    /// After a Seek, this many polls say STOPPED before PLAYING returns.
    stopped_after_seek: usize,
    stopped_polls: usize,
    ignore_pause: bool,
    /// It answers everything and does not play any more.
    stays_stopped: bool,
    play_after_paused_poll: bool,
    ignore_resume: bool,
    stop_reading_paused: bool,
    eof_after_playing_poll: bool,
    pause_hidden_until: Option<Instant>,
    hide_pause: bool,
    /// Goes on saying PLAYING after a Stop, until the next Play.
    hide_stop: bool,
    pull_timeout: Option<Duration>,
    captured_ts: Option<Vec<u8>>,
    description_resource: Option<&'static str>,
    fault_on: Option<&'static str>,
    volume_service: bool,
    volume: u8,
    volume_writes: Vec<(Instant, u8)>,
    live_http_error: Option<(&'static str, u16)>,
    http_error_on: Option<&'static str>,
    hang_on: Option<&'static str>,
    no_pull: bool,
    skip_pulls: usize,
    next_pull_delay: Duration,
    /// The next one begins to read only when this is let go.
    next_pull_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// It says that it plays, and its picture stands still.
    stalled: bool,
    stop_reply_delay: Duration,
    set_reply_delay: Duration,
    // Keep answering PLAYING even after the first body reader leaves.
    cut_pull: bool,
    fixed_rel_time: Option<u64>,
    clients: usize,
    different_peer: bool,
    synchronize_pulls: bool,
    reject_files: bool,
    reject_live: bool,
    live_range_churn: bool,
    read_tail_first: bool,
    ignore_seek: bool,
    /// After a Seek, RelTime reports this many seconds beyond the target (a
    /// receiver still reporting an old, later position of another file).
    overshoot_seek: Option<u64>,
    /// Report RelTime with milliseconds: `position` plus `position_ms`, and a
    /// Seek keeps its millisecond target (real receivers report fractions).
    millisecond_rel_time: bool,
    position_ms: u64,
    /// After each Play, report TRANSITIONING for this long.
    transitioning_for: Option<Duration>,
    played_at: Option<Instant>,
    tail_reads: Vec<(u16, usize)>,
    reject_next_sets: usize,
    file_uri: bool,
    state: &'static str,
    position: u64,
    duration: u64,
    offline: bool,
    hang: bool,
    response_delay: Duration,
    completed: Vec<String>,
    no_position: bool,
    missing_rel_time: bool,
    invalid_live_duration: bool,
    invalid_rel_time: bool,
    unsupported: bool,
    actions: Vec<String>,
    timeline: Vec<(Instant, String)>,
    set_uris: Vec<String>,
    uri: Option<String>,
    reported_uri: Option<String>,
    track_uri: Option<String>,
    rewrite_on_next_set: Option<String>,
    stale_once: bool,
    // After the optional stale reply, echo the actual SetURI exactly once
    // after this many ordinary GetPositionInfo replies.
    echo_once_after: Option<usize>,
    gated: bool,
    gate_confirmation: bool,
    /// Connections without a request, and descriptions that were asked for.
    knocks: usize,
    descriptions: usize,
    releases: usize,
    bytes: u64,
}
struct Receiver {
    address: std::net::SocketAddr,
    state: Arc<Mutex<ReceiverState>>,
    stop: Arc<AtomicBool>,
    release_ready: Arc<AtomicBool>,
    release_hold: Arc<AtomicBool>,
    query_hold: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
/// Requests `from..to` of a file, both as parts of its length. `loading` holds
/// until it is there.
fn read_part(
    uri: String,
    from: f64,
    to: f64,
    loading: Arc<AtomicBool>,
    late: Duration,
) -> thread::JoinHandle<()> {
    struct Loaded(Arc<AtomicBool>);
    impl Drop for Loaded {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    loading.store(true, Ordering::Release);
    let loaded = Loaded(loading);
    thread::spawn(move || {
        let _loaded = loaded;
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let length = client.head(&uri).send().ok().and_then(|r| {
            let length = r.headers().get("content-length")?;
            length.to_str().ok()?.parse::<f64>().ok()
        });
        let Some(length) = length else { return };
        let (from, to) = ((from * length) as u64, (to.min(1.0) * length) as u64);
        let range = format!("bytes={from}-{}", to.max(from + 1) - 1);
        if let Ok(mut body) = client.get(&uri).header("Range", range).send() {
            let _ = std::io::copy(&mut body, &mut std::io::sink());
        }
        thread::sleep(late);
    })
}
fn field<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    s.split_once(&format!("<{name}>"))?
        .1
        .split_once(&format!("</{name}>"))
        .map(|v| v.0)
}
fn time(v: u64) -> String {
    format!("{:02}:{:02}:{:02}", v / 3600, v / 60 % 60, v % 60)
}
impl Receiver {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(ReceiverState {
            media: None,
            waits_at_end: None,
            waiting: None,
            stops_between_reads: false,
            taken_between: false,
            keeps_time_at_end: false,
            fails_when_over: None,
            over_after: None,
            asking: (0, 0),
            declared_length: false,
            jumps: None,
            loading: Default::default(),
            starts_late: Duration::ZERO,
            ignore_seeks: 0,
            seek_short: 0.0,
            stopped_after_seek: 0,
            stopped_polls: 0,
            ignore_pause: false,
            play_after_paused_poll: false,
            ignore_resume: false,
            stop_reading_paused: false,
            eof_after_playing_poll: false,
            pause_hidden_until: None,
            hide_pause: false,
            hide_stop: false,
            pull_timeout: None,
            captured_ts: None,
            description_resource: None,
            fault_on: None,
            volume_service: false,
            volume: 41,
            volume_writes: Vec::new(),
            live_http_error: None,
            http_error_on: None,
            hang_on: None,
            no_pull: false,
            skip_pulls: 0,
            next_pull_delay: Duration::ZERO,
            next_pull_gate: None,
            stalled: false,
            stop_reply_delay: Duration::ZERO,
            set_reply_delay: Duration::ZERO,
            cut_pull: false,
            stays_stopped: false,
            fixed_rel_time: None,
            clients: 1,
            different_peer: false,
            synchronize_pulls: false,
            reject_files: false,
            reject_live: false,
            live_range_churn: false,
            read_tail_first: false,
            ignore_seek: false,
            overshoot_seek: None,
            millisecond_rel_time: false,
            position_ms: 0,
            transitioning_for: None,
            played_at: None,
            tail_reads: Vec::new(),
            reject_next_sets: 0,
            file_uri: false,
            state: "PLAYING",
            position: 12,
            duration: 120,
            offline: false,
            hang: false,
            response_delay: Duration::ZERO,
            completed: Vec::new(),
            no_position: false,
            missing_rel_time: false,
            invalid_live_duration: false,
            invalid_rel_time: false,
            unsupported: false,
            actions: Vec::new(),
            timeline: Vec::new(),
            set_uris: Vec::new(),
            uri: None,
            reported_uri: None,
            track_uri: None,
            rewrite_on_next_set: None,
            stale_once: false,
            echo_once_after: None,
            gated: false,
            gate_confirmation: false,
            releases: 0,
            knocks: 0,
            descriptions: 0,
            bytes: 0,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let release_ready = Arc::new(AtomicBool::new(false));
        let release_hold = Arc::new(AtomicBool::new(false));
        let query_hold = Arc::new(AtomicBool::new(false));
        let holding_query = query_hold.clone();
        let releasing = release_ready.clone();
        let holding_release = release_hold.clone();
        let stopping = stop.clone();
        let shared = state.clone();
        let worker = thread::spawn(move || {
            let mut pulls = Vec::new();
            let mut hung = Vec::new();
            while !stopping.load(Ordering::Acquire) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                // Winsock can inherit the nonblocking listener mode. A partial
                // request must wait for its body instead of returning a bogus
                // description and resetting a concurrent revoke/transport call.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut data = Vec::new();
                let mut buf = [0u8; 4096];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    data.extend_from_slice(&buf[..n]);
                    if let Some(end) = data.windows(4).position(|v| v == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
                        let length = header
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("content-length:")?
                                    .trim()
                                    .parse::<usize>()
                                    .ok()
                            })
                            .unwrap_or(0);
                        if data.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                if data.is_empty() {
                    // Somebody only wanted to know whether it can be reached.
                    shared.lock().unwrap().knocks += 1;
                    continue;
                }
                let raw = String::from_utf8_lossy(&data);
                let action = raw
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("soapaction:"))
                    .and_then(|l| l.rsplit_once('#'))
                    .map(|(_, a)| a.trim_matches(['"', '\r', ' ']).to_owned());
                let mut state = shared.lock().unwrap();
                let delay =
                    if action.as_deref() == Some("Stop") && !state.stop_reply_delay.is_zero() {
                        state.stop_reply_delay
                    } else if action.as_deref() == Some("SetAVTransportURI")
                        && !state.set_reply_delay.is_zero()
                    {
                        state.set_reply_delay
                    } else if action.is_some() {
                        state.response_delay
                    } else {
                        Duration::ZERO
                    };
                let completed_action = action.clone();
                let (status, body) = if let Some(action) = action {
                    state.actions.push(action.clone());
                    state.timeline.push((Instant::now(), action.clone()));
                    state.tick(&action);
                    let rendering = matches!(action.as_str(), "GetVolume" | "SetVolume");
                    if rendering {
                        assert!(state.volume_service);
                        assert!(raw.starts_with("POST /rendering HTTP/1.1\r\n"));
                        assert!(raw.lines().any(|line| {
                            line.to_ascii_lowercase().starts_with("soapaction:")
                                && line.ends_with(&format!(
                                    "\"urn:schemas-upnp-org:service:RenderingControl:1#{action}\""
                                ))
                        }));
                        assert_eq!(field(&raw, "InstanceID"), Some("0"));
                        assert_eq!(field(&raw, "Channel"), Some("Master"));
                    }
                    while action == "GetProtocolInfo"
                        && holding_query.load(Ordering::Acquire)
                        && !stopping.load(Ordering::Acquire)
                    {
                        thread::sleep(Duration::from_millis(1));
                    }
                    if action == "SetAVTransportURI" {
                        let uri = field(&raw, "CurrentURI").map(str::to_owned);
                        state.set_uris.push(uri.clone().unwrap());
                        if uri != state.uri {
                            state.file_uri = raw.contains("size=");
                            state.uri = uri;
                        }
                    }
                    let reject_set = action == "SetAVTransportURI" && state.reject_next_sets > 0;
                    if reject_set {
                        state.reject_next_sets -= 1;
                    }
                    if reject_set
                        || state.fault_on == Some(action.as_str())
                            && !(action == "SetDeviceAuthorization"
                                && field(&raw, "Enable") == Some("0"))
                        || (action == "SetAVTransportURI" && state.reject_live && !state.file_uri)
                        || (action == "SetAVTransportURI" && state.reject_files && state.file_uri)
                    {
                        let code = match action.as_str() {
                            "Seek" => 710,
                            "Pause" => 701,
                            _ => 714,
                        };
                        let body = format!(
                            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><detail><UPnPError><errorCode>{code}</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
                        );
                        let _ = write!(
                            stream,
                            "HTTP/1.1 500 Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        continue;
                    }
                    let status = state
                        .live_http_error
                        .filter(|(name, _)| *name == action && !state.file_uri)
                        .map(|(_, status)| status)
                        .or_else(|| (state.http_error_on == Some(action.as_str())).then_some(500));
                    if let Some(status) = status {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        continue;
                    }
                    if action == "GetTransportInfo"
                        && state.over_after.is_some()
                        && let Some(failure) = state.fails_when_over.take()
                    {
                        if failure == "hang" {
                            hung.push(stream);
                        } else {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 500 Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                        }
                        continue;
                    }
                    if state.hang || state.hang_on == Some(action.as_str()) {
                        hung.push(stream);
                        continue;
                    }
                    if state.offline {
                        continue;
                    }
                    let fields = match action.as_str() {
                        "GetVolume" => format!("<CurrentVolume>{}</CurrentVolume>", state.volume),
                        "SetVolume" => {
                            let volume: u8 = field(&raw, "DesiredVolume").unwrap().parse().unwrap();
                            assert!(volume <= 100);
                            state.volume = volume;
                            state.volume_writes.push((Instant::now(), volume));
                            String::new()
                        }
                        "GetProtocolInfo" => {
                            "<Source></Source><Sink>http-get:*:video/MP2T:*</Sink>".to_owned()
                        }
                        "SetAVTransportURI" => {
                            state.uri = field(&raw, "CurrentURI").map(|s| s.replace("&amp;", "&"));
                            if let Some(uri) = state.rewrite_on_next_set.take() {
                                state.track_uri = Some(uri);
                            } else if state.media.is_some() {
                                state.track_uri = state.uri.clone();
                            }
                            if state.declared_length
                                && state.file_uri
                                && let Some((_, rest)) = raw.split_once("duration=")
                            {
                                let end = rest
                                    .trim_start_matches(|c: char| !c.is_ascii_digit())
                                    .split(|c: char| !matches!(c, '0'..='9' | ':' | '.'))
                                    .next()
                                    .unwrap()
                                    .split(':')
                                    .fold(0.0, |v, p| v * 60.0 + p.parse::<f64>().unwrap());
                                state.duration = end as u64;
                                state.media.as_mut().unwrap().end = end;
                            }
                            state.position = state.fixed_rel_time.unwrap_or(0);
                            String::new()
                        }
                        "Play" if state.state == "PAUSED_PLAYBACK" && !state.file_uri => {
                            if !state.ignore_resume {
                                state.state = "PLAYING";
                            }
                            String::new()
                        }
                        "Play" => {
                            state.state = if state.stays_stopped {
                                "STOPPED"
                            } else {
                                "PLAYING"
                            };
                            state.played_at = Some(Instant::now());
                            let skip = state.skip_pulls > 0;
                            state.skip_pulls = state.skip_pulls.saturating_sub(1);
                            if let Some(uri) = state.uri.clone().filter(|_| !state.no_pull && !skip)
                            {
                                let client = reqwest::blocking::Client::builder()
                                    .no_proxy()
                                    .local_address(state.different_peer.then_some(
                                        std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 2)),
                                    ))
                                    .timeout(state.pull_timeout.unwrap_or(Duration::from_secs(30)))
                                    .build()
                                    .unwrap();
                                if state.jumps.is_some() && state.file_uri {
                                    let loading = Arc::<AtomicBool>::default();
                                    if !state.starts_late.is_zero() {
                                        state.loading = loading.clone();
                                    }
                                    let late = state.starts_late.min(Duration::from_secs(2));
                                    pulls.push(read_part(uri, 0.0, 0.25, loading, late));
                                } else if state.live_range_churn && !state.file_uri {
                                    // An IJK-style segment reader: every live request asks
                                    // for a fixed window and is dropped after the first bytes.
                                    let client = client.clone();
                                    pulls.push(thread::spawn(move || {
                                        for _ in 0..80 {
                                            if let Ok(mut response) = client
                                                .get(uri.as_str())
                                                .header("Range", "bytes=0-624999")
                                                .send()
                                            {
                                                let mut data = [0u8; 1880];
                                                let _ = response.read(&mut data);
                                            }
                                            thread::sleep(Duration::from_millis(15));
                                        }
                                    }));
                                } else {
                                    let mut release_reads = Vec::new();
                                    for _ in 0..state.clients {
                                        let uri = uri.clone();
                                        let client = client.clone();
                                        let shared = shared.clone();
                                        let delay = std::mem::take(&mut state.next_pull_delay);
                                        let gate = state.next_pull_gate.take();
                                        let synchronize = state.synchronize_pulls;
                                        let (ready, received) = std::sync::mpsc::channel();
                                        let (release, read) = std::sync::mpsc::channel();
                                        let tail_first = state.read_tail_first && state.file_uri;
                                        let prefix = state.cut_pull && state.file_uri;
                                        let stopping_read = stopping.clone();
                                        pulls.push(thread::spawn(move || {
                                            if let Some(gate) = gate {
                                                let _ = gate.recv_timeout(Duration::from_secs(10));
                                            }
                                            if !delay.is_zero() {
                                                thread::sleep(delay);
                                            }
                                            if tail_first {
                                                // An IJK-style receiver reads the end of a file
                                                // (its duration) before playing it.
                                                let read = client
                                                    .head(uri.as_str())
                                                    .send()
                                                    .ok()
                                                    .and_then(|r| {
                                                        r.headers()
                                                            .get("content-length")?
                                                            .to_str()
                                                            .ok()?
                                                            .parse::<u64>()
                                                            .ok()
                                                    })
                                                    .map(|length| {
                                                        let start = length.saturating_sub(188 * 4);
                                                        match client
                                                            .get(uri.as_str())
                                                            .header(
                                                                "Range",
                                                                format!(
                                                                    "bytes={start}-{}",
                                                                    length - 1
                                                                ),
                                                            )
                                                            .send()
                                                        {
                                                            Ok(mut r) => {
                                                                let mut body = Vec::new();
                                                                let _ = r.read_to_end(&mut body);
                                                                (r.status().as_u16(), body.len())
                                                            }
                                                            Err(_) => (0, 0),
                                                        }
                                                    });
                                                shared
                                                    .lock()
                                                    .unwrap()
                                                    .tail_reads
                                                    .push(read.unwrap_or((0, 0)));
                                            }
                                            let request = client.get(uri);
                                            let response = if prefix {
                                                request.header("Range", "bytes=0-8191").send()
                                            } else {
                                                request.send()
                                            };
                                            if synchronize {
                                                // A successful response header is the endpoint's
                                                // acknowledgement of this GET, not merely an attempt.
                                                let _ = ready.send(
                                                    response
                                                        .as_ref()
                                                        .map(|r| r.status())
                                                        .map_err(ToString::to_string),
                                                );
                                                if read
                                                    .recv_timeout(Duration::from_secs(30))
                                                    .is_err()
                                                {
                                                    return;
                                                }
                                            }
                                            if let Ok(mut response) = response {
                                                if !response.status().is_success() {
                                                    return;
                                                } // superseded URI
                                                let mut data = [0u8; 8192];
                                                loop {
                                                    if stopping_read.load(Ordering::Acquire) {
                                                        break;
                                                    }
                                                    let paused = {
                                                        let s = shared.lock().unwrap();
                                                        s.stop_reading_paused
                                                            && s.state == "PAUSED_PLAYBACK"
                                                    };
                                                    if paused {
                                                        thread::sleep(Duration::from_millis(10));
                                                        continue;
                                                    }
                                                    let Ok(n) = response.read(&mut data) else {
                                                        break;
                                                    };
                                                    if n == 0 {
                                                        break;
                                                    }
                                                    let mut state = shared.lock().unwrap();
                                                    state.bytes += n as u64;
                                                    if let Some(ts) = &mut state.captured_ts {
                                                        // The stand-in's memory, not a rate: a stream has 10 Mbit/s.
                                                        assert!(ts.len() + n <= 32 * 1024 * 1024);
                                                        ts.extend_from_slice(&data[..n]);
                                                    }
                                                    if std::mem::take(&mut state.cut_pull) {
                                                        break;
                                                    }
                                                }
                                            }
                                        }));
                                        if synchronize {
                                            let status = received
                                                .recv_timeout(Duration::from_secs(30))
                                                .expect("endpoint must acknowledge each GET")
                                                .expect("loopback GET must reach the endpoint");
                                            assert!(status.is_success(), "loopback GET: {status}");
                                            // Keep earlier readers open until the Nth GET is admitted.
                                            // In particular the fifth GET must evict an active reader.
                                            release_reads.push(release);
                                        }
                                    }
                                    for release in release_reads {
                                        let _ = release.send(());
                                    }
                                }
                            }
                            String::new()
                        }
                        "Pause" => {
                            if !state.ignore_pause {
                                state.state = "PAUSED_PLAYBACK";
                            }
                            String::new()
                        }
                        "Stop" => {
                            state.state = "STOPPED";
                            String::new()
                        }
                        "Seek" if state.ignore_seek => String::new(),
                        "Seek" if state.ignore_seeks > 0 => {
                            state.ignore_seeks -= 1;
                            String::new()
                        }
                        "Seek" => {
                            let target = field(&raw, "Target")
                                .unwrap()
                                .split(':')
                                .fold(0.0, |v, p| v * 60.0 + p.parse::<f64>().unwrap());
                            state.position = target as u64 + state.overshoot_seek.unwrap_or(0);
                            state.stopped_polls = state.stopped_after_seek;
                            let short = state.seek_short;
                            if let Some(media) = &mut state.media {
                                media.position = (target - short).max(0.0);
                                let from = media.position / media.end;
                                if let (Some(part), Some(uri)) = (state.jumps, state.uri.clone()) {
                                    let at = |part| from + (1.0 - from) * part;
                                    state.loading = Default::default();
                                    let loading = state.loading.clone();
                                    let late = state.starts_late;
                                    pulls.push(read_part(
                                        uri,
                                        at(part.0),
                                        at(part.1),
                                        loading,
                                        late,
                                    ));
                                }
                            }
                            if state.millisecond_rel_time {
                                state.position_ms =
                                    ((target.fract() * 1000.0).round() as u64).min(999);
                            }
                            String::new()
                        }
                        "GetTransportInfo" => format!(
                            "<CurrentTransportState>{}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>",
                            match (state.transitioning_for, state.played_at) {
                                _ if state.state == "PLAYING" && state.stopped_polls > 0 => {
                                    state.stopped_polls -= 1;
                                    "STOPPED"
                                }
                                _ if state.state == "PLAYING"
                                    && state.loading.load(Ordering::Acquire) =>
                                {
                                    "TRANSITIONING"
                                }
                                _ if state.state == "PAUSED_PLAYBACK"
                                    && state.play_after_paused_poll =>
                                {
                                    // A newly started renderer acknowledges Pause, then plays
                                    // without a second SOAP Play on the next observation.
                                    state.play_after_paused_poll = false;
                                    state.state = "PLAYING";
                                    "PAUSED_PLAYBACK"
                                }
                                _ if state.state == "PLAYING" && state.eof_after_playing_poll => {
                                    // One receiver PLAYING poll, then EOF even before
                                    // the Host's corresponding GetPositionInfo.
                                    state.eof_after_playing_poll = false;
                                    state.state = "STOPPED";
                                    state.position = 0;
                                    "PLAYING"
                                }
                                _ if state.state == "PAUSED_PLAYBACK"
                                    && (state.hide_pause
                                        || state
                                            .pause_hidden_until
                                            .is_some_and(|until| Instant::now() < until)) =>
                                    "PLAYING",
                                _ if state.state == "STOPPED" && state.hide_stop => "PLAYING",
                                (Some(span), Some(at))
                                    if state.state == "PLAYING" && at.elapsed() < span =>
                                {
                                    "TRANSITIONING"
                                }
                                _ => state.state,
                            }
                        ),
                        "GetMediaInfo" => format!(
                            "<CurrentURI>{}</CurrentURI>",
                            state
                                .reported_uri
                                .as_ref()
                                .or(state.uri.as_ref())
                                .map(|s| s.replace('&', "&amp;"))
                                .unwrap_or_default()
                        ),
                        "GetPositionInfo" => {
                            let taken = state.taken_between
                                && state.track_uri.as_deref() == Some(OTHER_APP);
                            let uri = if std::mem::take(&mut state.stale_once) {
                                Some("http://fixture.invalid/previous")
                            } else if state.echo_once_after == Some(0) {
                                state.echo_once_after = None;
                                state.uri.as_deref()
                            } else {
                                if let Some(remaining) = state.echo_once_after.as_mut() {
                                    *remaining -= 1;
                                }
                                state.track_uri.as_deref()
                            };
                            let answer = format!(
                                "<Track>1</Track>{}<TrackDuration>{}</TrackDuration><RelTime>{}</RelTime>",
                                uri.map(|uri| format!(
                                    "<TrackURI>{}</TrackURI>",
                                    uri.replace('&', "&amp;")
                                ))
                                .unwrap_or_default(),
                                if state.no_position {
                                    "NOT_IMPLEMENTED".into()
                                } else if state.invalid_live_duration && !state.file_uri {
                                    // As reported by DpsPlayer for a live URI.
                                    "-577014:-32:-22".into()
                                } else {
                                    time(state.duration)
                                },
                                if state.invalid_rel_time {
                                    "broken".into()
                                } else if state.no_position || state.missing_rel_time {
                                    "NOT_IMPLEMENTED".into()
                                } else {
                                    if state.millisecond_rel_time {
                                        format!("{}.{:03}", time(state.position), state.position_ms)
                                    } else {
                                        time(state.position)
                                    }
                                }
                            );
                            if taken {
                                state.track_uri = None;
                            }
                            answer
                        }
                        "SetDeviceAuthorization" => {
                            if state.gate_confirmation && field(&raw, "Enable") == Some("1") {
                                state.gated = true;
                            }
                            if field(&raw, "Enable") == Some("0") {
                                state.releases += 1;
                                releasing.store(true, Ordering::Release);
                                while holding_release.load(Ordering::Acquire)
                                    && !stopping.load(Ordering::Acquire)
                                {
                                    thread::sleep(Duration::from_millis(1));
                                }
                                thread::sleep(Duration::from_millis(200));
                            }
                            "<Uuid>uuid:cast-fixture</Uuid>".into()
                        }
                        _ => String::new(),
                    };
                    if state.unsupported
                        && matches!(
                            action.as_str(),
                            "GetTransportInfo" | "GetPositionInfo" | "GetVolume"
                        )
                    {
                        (500,"<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>401</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>".to_owned())
                    } else {
                        let service = if rendering {
                            "RenderingControl"
                        } else if action == "SetDeviceAuthorization" {
                            "ConnectionManager"
                        } else {
                            "AVTransport"
                        };
                        (
                            200,
                            format!(
                                "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:{action}Response xmlns:u=\"urn:schemas-upnp-org:service:{service}:1\">{fields}</u:{action}Response></s:Body></s:Envelope>"
                            ),
                        )
                    }
                } else if state.gated {
                    state.descriptions += 1;
                    (204, String::new())
                } else if state
                    .description_resource
                    .is_some_and(|path| raw.split_ascii_whitespace().nth(1) != Some(path))
                {
                    (404, String::new())
                } else {
                    state.descriptions += 1;
                    let rendering = if state.volume_service {
                        "<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/rendering</controlURL></service>"
                    } else {
                        ""
                    };
                    (
                        200,
                        format!(
                            "<root><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>Fixture TV</friendlyName><UDN>uuid:cast-fixture</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/av</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><controlURL>/cm</controlURL></service>{rendering}</serviceList></device></root>"
                        ),
                    )
                };
                let question = matches!(
                    completed_action.as_deref(),
                    Some("GetTransportInfo" | "GetPositionInfo")
                );
                if question {
                    state.asking.0 += 1;
                    state.asking.1 = state.asking.1.max(state.asking.0);
                }
                drop(state);
                let response = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nContent-Type: text/xml\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let shared = shared.clone();
                let respond = move || {
                    if !delay.is_zero() {
                        thread::sleep(delay);
                    }
                    if question {
                        shared.lock().unwrap().asking.0 -= 1;
                    }
                    if stream.write_all(response.as_bytes()).is_ok()
                        && let Some(action) = completed_action
                    {
                        shared.lock().unwrap().completed.push(action);
                    }
                };
                if delay.is_zero() {
                    respond();
                } else {
                    pulls.push(thread::spawn(respond));
                }
            }
            for pull in pulls {
                pull.join().unwrap();
            }
        });
        Self {
            address,
            state,
            stop,
            release_ready,
            release_hold,
            query_hold,
            worker: Some(worker),
        }
    }
    fn renderer(&self) -> Renderer {
        let location = format!("http://{}/description", self.address);
        let description = reqwest::blocking::get(&location).unwrap().text().unwrap();
        crate::dlna::session_fixture::renderer(&location, &description)
    }
    fn qr(&self) -> String {
        sample_codes::venue(&self.address.to_string())
    }
    /// The code that the same room shows next.
    fn next_qr(&self) -> String {
        sample_codes::venue_with(&self.address.to_string(), sample_codes::NEXT_TOKEN)
    }
}

#[path = "tests/qr_retry.rs"]
mod qr_retry;

#[path = "tests/android_output.rs"]
mod android_output;
#[path = "tests/handoff.rs"]
mod handoff;
impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn connected_composite_tv() -> (State, crate::app_state::cast::Preferences) {
    use crate::app_state::cast::{Device, Preferences};

    let mut preferences = Preferences::default();
    preferences.devices.insert(
        "tv".into(),
        Device {
            mode: Mode::File,
            picture: Picture::Composited,
            ..Default::default()
        },
    );
    let mut state = State {
        selected: Some("tv".into()),
        connected: true,
        delivery_support: Some(DeliverySupport {
            probe_failed: false,
            live: true,
            composite_kinds: crate::experimental_libav::live_audio::composite::KIND_H264,
        }),
        ..Default::default()
    };
    state.configure_delivery(&preferences.devices["tv"]);
    (state, preferences)
}

/// A device row without the early song change, which depends only on whether
/// the picture is composed.
fn plain_row(row: &Value) -> Value {
    let mut plain = row.clone();
    let fields = plain.as_object_mut().unwrap();
    assert_eq!(
        json!([
            fields.remove("early_switch_enabled"),
            fields.remove("early_switch_applicable"),
            fields.remove("early_switch_reason"),
            fields.remove("early_switch_last"),
            fields.remove("early_switch_fallbacks"),
        ]),
        json!([
            false,
            row["delivery_locked"].is_null(),
            row["delivery_locked"],
            null,
            0
        ])
    );
    plain
}

#[test]
fn disconnected_device_snapshot_uses_edited_pure_preference() {
    let (mut state, mut preferences) = connected_composite_tv();
    let active = state.snapshot(&preferences);
    assert_eq!(active["devices"]["tv"]["delivery_locked"], "composited");
    assert_eq!(active["devices"]["tv"]["effective_mode"], "live");

    // Disconnect retains selected and the last configured runtime picture.
    state.connected = false;
    preferences.devices.get_mut("tv").unwrap().picture = Picture::Pure;
    let offline = state.snapshot(&preferences);
    assert_eq!(
        plain_row(&offline["devices"]["tv"]),
        json!({"mode":"file","learned_mode":null,"picture":"pure","picture_automatic":true,
               "effective_mode":"file","delivery_locked":null})
    );
}

#[test]
fn disconnected_device_snapshot_forgets_previous_composite_refusal() {
    let (mut state, preferences) = connected_composite_tv();
    state.composite_refusal = Some("receiver_rejected");
    state.mode = state.pure_mode;
    let refused = state.snapshot(&preferences);
    assert_eq!(
        plain_row(&refused["devices"]["tv"]),
        json!({"mode":"file","learned_mode":null,"picture":"composited","picture_automatic":false,
               "effective_mode":"file","delivery_locked":null})
    );

    state.connected = false;
    let offline = state.snapshot(&preferences);
    assert_eq!(
        plain_row(&offline["devices"]["tv"]),
        json!({"mode":"file","learned_mode":null,"picture":"composited","picture_automatic":false,
               "effective_mode":"live","delivery_locked":"composited"})
    );
}

#[test]
fn device_snapshot_keeps_refusal_during_recovery_and_playback() {
    let (mut state, preferences) = connected_composite_tv();
    state.composite_refusal = Some("receiver_rejected");
    state.mode = state.pure_mode;
    let expected = state.snapshot(&preferences)["devices"]["tv"].clone();
    state.connected = false;
    state.owns_playback = true;
    assert_eq!(state.snapshot(&preferences)["devices"]["tv"], expected);
    state.owns_playback = false;
    state.phase = Phase::WaitingNetwork;
    assert_eq!(state.snapshot(&preferences)["devices"]["tv"], expected);
    state.phase = Phase::Recovering;
    state.reconnect = Some(Reconnect {
        failure_context: state.failure_context(Instant::now()),
        id: 1,
        cause: "cast_receiver_unreachable".into(),
        generation: 1,
        room_generation: 0,
        device: "tv".into(),
        position: 0.0,
        local_progress: None,
        handback_position_observed: false,
        was_paused: false,
        replay: Default::default(),
        attempt: 1,
        stopped: false,
        alive: false,
        deadline: Instant::now() + WAIT_NETWORK_LIMIT,
        wait: None,
    });
    assert_eq!(state.snapshot(&preferences)["devices"]["tv"], expected);
}

#[test]
fn offline_device_snapshot_assumes_support_before_first_probe() {
    let (_, mut preferences) = connected_composite_tv();
    preferences
        .devices
        .insert("auto".into(), Default::default());
    let snapshot = State::default().snapshot(&preferences);
    assert_eq!(snapshot["devices"]["tv"]["delivery_locked"], "composited");
    assert_eq!(snapshot["devices"]["tv"]["effective_mode"], "live");
    assert_eq!(snapshot["devices"]["auto"]["effective_mode"], "live");
    assert_eq!(snapshot["devices"]["auto"]["delivery_locked"], Value::Null);
}

#[test]
fn delivery_probe_runs_once_and_refreshes_offline_device_snapshot() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    let before = DELIVERY_PROBES.load(Ordering::SeqCst);
    let revision = with_app(|app| {
        let session = app.native();
        session.cast.renderers.push(renderer);
        Ok(session.revision)
    })
    .unwrap();
    let edit = || {
        host.post(
            "/api/cast/command",
            json!({
                "command":"cast.set_device_picture", "picture":"composited",
                "device_key":key, "revision":host.snapshot()["revision"],
            }),
        )
        .unwrap()
    };
    // The command builds its response under the same lock that publishes
    // the worker's result, so this first snapshot is always optimistic.
    let initial = edit();
    assert_eq!(
        initial["cast"]["devices"][&key]["delivery_locked"],
        "composited"
    );
    assert_eq!(initial["cast"]["devices"][&key]["effective_mode"], "live");
    host.wait(|_| with_app(|app| Ok(app.native().cast.delivery_support.is_some())).unwrap());
    let refreshed = host.snapshot();
    with_app(|app| {
        let session = app.native();
        assert!(
            session.revision >= revision + 2,
            "preference and probe both publish"
        );
        let support = session.cast.delivery_support.as_ref().unwrap();
        let row = &refreshed["cast"]["devices"][&key];
        if !support.live {
            assert_eq!(row["effective_mode"], "file");
            assert_eq!(row["delivery_locked"], Value::Null);
        } else {
            assert_eq!(row["effective_mode"], "live");
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(
        edit()["cast"]["devices"][&key],
        refreshed["cast"]["devices"][&key]
    );
    // A later explicit discovery also uses the same result.
    host.post(
        "/api/cast/discover",
        json!({"description_url":"http://192.168.254.254/description"}),
    )
    .unwrap();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert_eq!(DELIVERY_PROBES.load(Ordering::SeqCst), before + 1);
}

#[test]
fn delivery_probe_retries_failed_load_on_explicit_connect_until_success() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = attempts.clone();
    let context = host.context.clone();
    with_app(|app| {
        app.native().cast.worker_started = true;
        Ok(())
    })
    .unwrap();
    host.context
        .spawn("dlna-session", move || {
            worker::run_with_probe(context, &|| {
                // A successful negotiation may legitimately report no live mux.
                (count.fetch_add(1, Ordering::SeqCst) >= 2).then(DeliverySupport::default)
            });
        })
        .unwrap();

    for expected in [1, 2, 3, 3] {
        // The worker rejects the raw QR locally after the delivery probe.
        // Each request therefore completes without a receiver or a companion.
        host.post("/api/cast/connect", json!({"purek_qr":"invalid-qr"}))
            .unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
        assert_eq!(attempts.load(Ordering::SeqCst), expected);
    }
}

#[test]
fn offline_device_snapshot_respects_local_delivery_support() {
    let (mut state, mut preferences) = connected_composite_tv();
    state.connected = false;
    state.delivery_support.as_mut().unwrap().composite_kinds = 0;
    preferences.devices.get_mut("tv").unwrap().mode = Mode::Auto;
    state
        .session_devices
        .insert("other".into(), preferences.devices["tv"].clone());

    // Both selected and unselected preferences can use pure live, but
    // neither can be locked without a compatible compositor.
    let live = state.snapshot(&preferences);
    for key in ["tv", "other"] {
        assert_eq!(
            plain_row(&live["devices"][key]),
            json!({"mode":"auto","learned_mode":null,"picture":"composited","picture_automatic":false,
                   "effective_mode":"live","delivery_locked":null})
        );
    }
    state.delivery_support.as_mut().unwrap().live = false;
    let file = state.snapshot(&preferences);
    for key in ["tv", "other"] {
        assert_eq!(file["devices"][key]["effective_mode"], "file");
        assert_eq!(
            file["devices"][key].get("delivery_locked"),
            Some(&Value::Null)
        );
    }
    // As on connection, an explicit live choice is never silently changed.
    preferences.devices.get_mut("tv").unwrap().mode = Mode::Live;
    assert_eq!(
        state.snapshot(&preferences)["devices"]["tv"]["effective_mode"],
        "live"
    );
}

#[test]
fn device_snapshot_tracks_composite_refusal_and_selection() {
    use crate::app_state::cast::{Device, Preferences};

    let mut preferences = Preferences::default();
    preferences.devices.insert(
        "tv".into(),
        Device {
            picture: Picture::Composited,
            learned_mode: Some(LearnedMode::File),
            ..Default::default()
        },
    );
    let mut state = State {
        selected: Some("tv".into()),
        connected: true,
        delivery_support: Some(DeliverySupport {
            probe_failed: false,
            live: true,
            composite_kinds: crate::experimental_libav::live_audio::composite::KIND_H264,
        }),
        ..Default::default()
    };
    let box_device = Device::default();
    state
        .session_devices
        .insert("box".into(), box_device.clone());
    state.configure_delivery(&preferences.devices["tv"]);

    let accepted = state.snapshot(&preferences);
    assert_eq!(accepted["effective_mode"], "live");
    assert_eq!(accepted["devices"].as_object().unwrap().len(), 2);
    assert_eq!(
        plain_row(&accepted["devices"]["tv"]),
        json!({"mode":"auto","learned_mode":"file","picture":"composited","picture_automatic":false,
               "effective_mode":"live","delivery_locked":"composited"})
    );
    assert_eq!(
        plain_row(&accepted["devices"]["box"]),
        json!({"mode":"auto","learned_mode":null,"picture":"pure","picture_automatic":true,
               "effective_mode":"live","delivery_locked":null})
    );

    // The worker falls back for this connection without changing the preference.
    state.composite_refusal = Some("receiver_rejected");
    state.mode = state.pure_mode;
    let refused = state.snapshot(&preferences);
    assert_eq!(refused["effective_mode"], "file");
    assert_eq!(
        plain_row(&refused["devices"]["tv"]),
        json!({"mode":"auto","learned_mode":"file","picture":"composited","picture_automatic":false,
               "effective_mode":"file","delivery_locked":null})
    );
    assert_eq!(refused["devices"]["box"], accepted["devices"]["box"]);

    // Only the selected device sees runtime constraints. The TV's old
    // refusal no longer applies, and the box falls back from automatic live.
    state.selected = Some("box".into());
    state.composite_refusal = None;
    state.configure_delivery(&box_device);
    assert!(state.fallback_to_file(diagnostics::DeliveryReason::AutoFallbackRejected));
    let switched = state.snapshot(&preferences);
    assert_eq!(switched["effective_mode"], "file");
    assert_eq!(switched["devices"]["tv"], accepted["devices"]["tv"]);
    assert_eq!(
        plain_row(&switched["devices"]["box"]),
        json!({"mode":"auto","learned_mode":null,"picture":"pure","picture_automatic":true,
               "effective_mode":"file","delivery_locked":null})
    );
}

/// A receiver that did not show composited pictures in its test is not asked
/// again until someone insists, it changes, or the next test says otherwise.
#[test]
fn a_tested_receiver_gets_what_it_can_play() {
    use crate::app_state::cast::{Device, Preferences};
    use bilikara_rust::cast_capability::Evidence;

    let now = chrono::Utc::now().timestamp();
    let device = Device {
        picture: Picture::Composited,
        ..Default::default()
    };
    let mut preferences = Preferences::default();
    preferences.devices.insert("tv".into(), device.clone());
    let mut state = State {
        selected: Some("tv".into()),
        delivery_support: Some(DeliverySupport {
            probe_failed: false,
            live: true,
            composite_kinds: crate::experimental_libav::live_audio::composite::KIND_H264,
        }),
        ..Default::default()
    };
    let learn = |state: &mut State, composited, live, file| {
        let evidence = Evidence {
            composited,
            live,
            file,
            ..Default::default()
        };
        state.profiles.change("tv", now, |p| {
            p.anyway = false;
            p.tested = Some(profiles::Tested::new(&evidence, "firmware".into(), now));
        });
        state.composite_refusal = state.tested_refusal();
        state.configure_delivery(&device);
        let snapshot = state.snapshot(&preferences);
        (
            state.composite_refusal,
            state.mode,
            state.learned_live,
            snapshot["devices"]["tv"]["delivery_locked"].clone(),
        )
    };
    let locked = json!("composited");
    let tested = Some("receiver_tested");
    assert_eq!(
        learn(&mut state, Some(false), Some(true), None),
        (tested, Mode::Live, Some(true), Value::Null)
    );
    let row = |state: &State| state.snapshot(&Preferences::default())["profiles"]["tv"].clone();
    assert_eq!(row(&state)["refused"], json!(["composited", "transitions"]));
    assert_eq!(row(&state)["tested"]["composited"], false);
    assert_eq!(
        learn(&mut state, Some(false), Some(false), Some(false)),
        (tested, Mode::Live, Some(false), Value::Null)
    );
    assert_eq!(
        row(&state)["refused"],
        json!(["composited", "transitions", "live", "file"])
    );
    // Our own pictures arrive although a song's stream does not: live works.
    assert_eq!(
        learn(&mut state, Some(true), Some(false), Some(true)),
        (None, Mode::Live, Some(true), locked.clone())
    );
    // Nobody could tell.
    assert_eq!(
        learn(&mut state, None, None, None),
        (None, Mode::Live, None, locked)
    );
    learn(&mut state, Some(false), None, None);
    state.profiles.change("tv", now, |p| p.anyway = true);
    assert_eq!(state.tested_refusal(), None);
    assert_eq!(row(&state)["refused"], json!([]));
}

#[test]
fn a_receivers_quality_and_insistence_are_kept_on_disk() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(20, false);
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers = vec![renderer];
        Ok(())
    })
    .unwrap();
    let command = |body: Value| host.post("/api/cast/command", body);
    for rate in [json!(9_000), json!("8000"), Value::Null] {
        let body = json!({"command":"cast.set_device_bit_rate","device_key":key,"bit_rate":rate});
        assert!(command(body).is_err());
    }
    command(json!({"command":"cast.set_device_bit_rate","device_key":key,"bit_rate":12_000}))
        .unwrap();
    for rate in [json!(50), json!("60"), Value::Null] {
        let body =
            json!({"command":"cast.set_device_frame_rate","device_key":key,"frame_rate":rate});
        assert!(command(body).is_err());
    }
    command(json!({"command":"cast.set_device_frame_rate","device_key":key,"frame_rate":60}))
        .unwrap();
    for lines in [json!(360), json!("720"), Value::Null] {
        let body = json!({"command":"cast.set_device_height","device_key":key,"height":lines});
        assert!(command(body).is_err());
    }
    command(json!({"command":"cast.set_device_height","device_key":key,"height":720})).unwrap();
    command(json!({"command":"cast.use_anyway","device_key":key})).unwrap();
    let kept = profiles::Profiles::load(&host.context.directory);
    let profile = kept.get(&key).unwrap();
    let chosen = Quality {
        bit_rate: 12_000,
        frame_rate: 60,
        height: 720,
    };
    assert_eq!((profile.quality(), profile.anyway), (chosen, true));
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.selected = Some(key.clone());
        assert_eq!(cast.quality(), chosen);
        // The screens between songs take the size of the song.
        let picture = std::mem::replace(&mut cast.picture, Picture::Transitions);
        assert_eq!(cast.quality().height, 1080);
        cast.picture = picture;
        // What helps depends on what runs.
        cast.owns_playback = true;
        cast.connected = true;
        cast.mode = Mode::Live;
        cast.composited = Some("companion_h264");
        assert_eq!(cast.safer(), Some(json!({"frame_rate":30})));
        // It already failed with as many pictures: the choice itself stays.
        cast.composite_slower = true;
        assert_eq!(
            (cast.quality().frame_rate, cast.quality().bit_rate),
            (30, 12_000)
        );
        assert_eq!(cast.safer(), Some(json!({"picture":"pure"})));
        cast.composited = None;
        assert_eq!(cast.safer(), Some(json!({"mode":"file"})));
        cast.mode = Mode::File;
        assert_eq!(cast.safer(), None);
        cast.owns_playback = false;
        cast.connected = false;
        Ok(())
    })
    .unwrap();
}

/// The most that automatic composes: screens between songs, where the machine
/// encodes them as H.264 like the songs themselves.
fn automatic_screens() -> &'static str {
    match show::expected_codec() {
        "h264" => "transitions",
        _ => "pure",
    }
}

/// Automatic composes screens between songs once the receiver was seen to show
/// them and this machine is known to keep up, and never the songs themselves.
/// A choice by hand wins, also that of pure media.
#[test]
fn an_automatic_picture_follows_the_test_and_this_machine() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(20, false);
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers = vec![renderer];
        Ok(())
    })
    .unwrap();
    let command = |body: Value| host.post("/api/cast/command", body).unwrap();
    let directory = host.context.directory.clone();
    let known = |composited, speed: Option<u32>| {
        with_app(|app| {
            app.cast_change_profile(&directory, &key, |profile, now| {
                let evidence = bilikara_rust::cast_capability::Evidence {
                    composited,
                    live: Some(true),
                    ..Default::default()
                };
                profile.tested = Some(profiles::Tested::new(&evidence, "tv".into(), now));
            })?;
            speed.map_or(Ok(()), |speed| {
                app.cast_measured_machine(&directory, Some(speed))
            })
        })
        .unwrap();
        let cast = host.snapshot()["cast"].clone();
        (
            cast["devices"][&key]["picture"].clone(),
            cast["machine"]["refused"].clone(),
        )
    };
    let revision = host.snapshot()["revision"].clone();
    command(
        json!({"command":"cast.set_device_mode","device_key":key,"revision":revision,"mode":"auto"}),
    );
    assert_eq!(known(Some(true), None), (json!("pure"), json!([])));
    for (composited, speed, picture, refused) in [
        (Some(true), 3_000, automatic_screens(), json!([])),
        (Some(true), 1_200, automatic_screens(), json!(["60"])),
        (
            Some(true),
            700,
            "pure",
            json!(["composited", "transitions", "60"]),
        ),
        (None, 3_000, "pure", json!([])),
        (Some(false), 3_000, "pure", json!([])),
        (Some(true), 5_000, automatic_screens(), json!([])),
    ] {
        assert_eq!(
            known(composited, Some(speed)),
            (json!(picture), refused),
            "{speed}"
        );
    }
    // It is on disk: another start knows it as well.
    let now = chrono::Utc::now().timestamp();
    let kept = profiles::Profiles::load(&host.context.directory);
    assert_eq!(kept.machine(now), Some(5_000));

    let rates = || {
        let row = host.snapshot()["cast"]["profiles"][&key].clone();
        (
            row["bit_rate"].clone(),
            row["frame_rate"].clone(),
            row["automatic"].clone(),
        )
    };
    let automatic = |bit_rate: bool, frame_rate: bool| json!({"bit_rate":bit_rate,"frame_rate":frame_rate,"height":true});
    assert_eq!(rates(), (json!(8_000), json!(30), automatic(true, true)));
    command(json!({"command":"cast.set_device_frame_rate","device_key":key,"frame_rate":60}));
    assert_eq!(rates(), (json!(12_000), json!(60), automatic(true, false)));
    command(json!({"command":"cast.set_device_bit_rate","device_key":key,"bit_rate":20_000}));
    command(json!({"command":"cast.set_device_frame_rate","device_key":key,"frame_rate":"auto"}));
    assert_eq!(rates(), (json!(20_000), json!(30), automatic(false, true)));
    command(json!({"command":"cast.set_device_bit_rate","device_key":key,"bit_rate":"auto"}));
    assert_eq!(rates(), (json!(8_000), json!(30), automatic(true, true)));

    let revision = host.snapshot()["revision"].clone();
    command(
        json!({"command":"cast.set_device_picture","device_key":key,"revision":revision,"picture":"pure"}),
    );
    assert_eq!(known(Some(true), None).0, "pure");

    // Wanted although the test says no: one command stores both.
    assert_eq!(known(Some(false), None).0, "pure");
    let row = || host.snapshot()["cast"]["profiles"][&key].clone();
    assert_eq!(row()["refused"], json!(["composited", "transitions"]));
    let revision = host.snapshot()["revision"].clone();
    command(
        json!({"command":"cast.set_device_picture","device_key":key,"revision":revision,"picture":"transitions","anyway":true}),
    );
    let device = host.snapshot()["cast"]["devices"][&key].clone();
    assert_eq!(
        (
            device["picture"].clone(),
            device["picture_automatic"].clone()
        ),
        (json!("transitions"), json!(false))
    );
    assert_eq!(
        (row()["refused"].clone(), row()["anyway"].clone()),
        (json!([]), json!(true))
    );
}

/// A test may be all that is known about a receiver: nobody chose anything
/// for it and no way of sending a song worked.
#[test]
fn a_tested_receiver_without_a_choice_shows_what_automatic_does() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(20, false);
    let renderer = Receiver::new().renderer();
    let key = renderer_key(&renderer);
    let directory = host.context.directory.clone();
    with_app(|app| {
        app.native().cast.renderers = vec![renderer];
        app.native().cast.operation = 1;
        app.cast_measured_machine(&directory, Some(3_000))
    })
    .unwrap();
    // Only the early song change is known of a receiver nobody touched.
    let untouched = host.snapshot()["cast"]["devices"][&key].clone();
    assert_eq!(untouched["picture"], Value::Null);
    assert_eq!(untouched["early_switch_enabled"], false);
    assert_eq!(untouched.as_object().unwrap().len(), 5);
    with_app(|app| {
        app.cast_change_profile(&directory, &key, |profile, now| {
            let evidence = bilikara_rust::cast_capability::Evidence {
                composited: Some(true),
                ..Default::default()
            };
            profile.tested = Some(profiles::Tested::new(&evidence, "tv".into(), now));
        })
    })
    .unwrap();
    let device = host.snapshot()["cast"]["devices"][&key].clone();
    assert_eq!(
        (
            &device["picture"],
            &device["picture_automatic"],
            &device["effective_mode"]
        ),
        (&json!(automatic_screens()), &json!(true), &json!("live"))
    );
    // A check that makes no picture ends what an earlier one said.
    with_app(|app| app.cast_measured_machine(&directory, None)).unwrap();
    assert_eq!(host.snapshot()["cast"]["devices"][&key]["picture"], "pure");
}

#[test]
fn a_picture_between_songs_is_kept_beside_what_older_versions_read() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(20, false);
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers = vec![renderer];
        Ok(())
    })
    .unwrap();
    let choose = |picture: &str| {
        let revision = host.snapshot()["revision"].clone();
        let body = json!({"command":"cast.set_device_picture","device_key":key,"revision":revision,"picture":picture});
        host.post("/api/cast/command", body)
    };
    let stored = || {
        let file = host.context.directory.join("cast-devices.json");
        let kept: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let profiles = profiles::Profiles::load(&host.context.directory);
        let known = |f: fn(&profiles::Profile) -> bool| profiles.get(&key).is_some_and(f);
        (
            kept["devices"][&key]["picture"].clone(),
            known(|p| p.transitions),
            known(|p| p.pure),
        )
    };
    let shown = || {
        let device = host.snapshot()["cast"]["devices"][&key].clone();
        (
            device["picture"].clone(),
            device["picture_automatic"].clone(),
        )
    };
    let composited = json!("composited");
    for (picture, kept) in [
        ("composited", (composited.clone(), false, false)),
        ("transitions", (Value::Null, true, false)),
        ("composited", (composited, false, false)),
        ("transitions", (Value::Null, true, false)),
        ("pure", (Value::Null, false, true)),
        ("transitions", (Value::Null, true, false)),
    ] {
        choose(picture).unwrap();
        assert_eq!(shown(), (json!(picture), json!(false)), "{picture}");
        assert_eq!(stored(), kept, "{picture}");
    }
    // Automatic is the absence of a choice, like a receiver nobody touched.
    choose("auto").unwrap();
    assert_eq!(shown(), (json!("pure"), json!(true)));
    assert_eq!(stored(), (Value::Null, false, false));
    assert!(choose("between").is_err());

    // Which songs pass depends on what the receiver was seen to follow.
    let passes = |picture, size_change| {
        let evidence = bilikara_rust::cast_capability::Evidence {
            composited: Some(true),
            size_change,
            ..Default::default()
        };
        let now = chrono::Utc::now().timestamp();
        let mut state = State {
            selected: Some("tv".into()),
            picture,
            ..Default::default()
        };
        state.profiles.change("tv", now, |profile| {
            profile.tested = Some(profiles::Tested::new(&evidence, "tv".into(), now));
        });
        state.passes().map(|p| (p.screens, p.notices))
    };
    for (seen, between, composited) in [
        (None, Some((Screens::Song, false)), None),
        (Some(false), Some((Screens::Fixed, false)), None),
        (
            Some(true),
            Some((Screens::Song, false)),
            Some((Screens::AsHigh, true)),
        ),
    ] {
        assert_eq!(passes(Picture::Transitions, seen), between, "{seen:?}");
        assert_eq!(passes(Picture::Composited, seen), composited, "{seen:?}");
        assert_eq!(passes(Picture::Pure, seen), None);
    }
}

#[test]
fn unavailable_live_pipeline_preserves_file_selection_without_learning() {
    let mut state = State::default();
    let device = crate::app_state::cast::Device::default();
    state.configure_delivery(&device);
    assert_eq!(state.mode, Mode::File);
    assert_eq!(
        state.delivery_reason(),
        diagnostics::DeliveryReason::LiveUnavailable
    );
    assert_eq!(state.learned_live, None);
    assert_eq!(state.auto_fallback, None);
}

mod stats_playback;
mod stats_routes;

struct Host {
    context: Arc<HostContext>,
    identity: Identity,
}
impl Host {
    fn new() -> Self {
        Self::with_duration(120)
    }
    fn with_duration(duration: u64) -> Self {
        Self::with_initial_storage(duration, None, false)
    }
    fn with_storage(duration: u64, corrupt: bool) -> Self {
        Self::with_initial_storage(duration, Some(corrupt), false)
    }
    fn with_initial_storage(duration: u64, storage: Option<bool>, alternate: bool) -> Self {
        Self::with_seed(duration, storage, alternate, false)
    }
    fn with_seed(duration: u64, storage: Option<bool>, alternate: bool, stats: bool) -> Self {
        crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".tmp")
            .join(format!("cast-session-{}", token().unwrap()));
        std::fs::create_dir_all(&directory).unwrap();
        let seed=serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1,"session_played_file":"session.json","updated_at":1})).unwrap();
        if storage == Some(true) {
            std::fs::write(directory.join("cast-devices.json"), b"{broken").unwrap();
        }
        let mut seed: crate::app_state::AppStateSeed = seed;
        if stats {
            seed.stats_v2 = Some(Default::default());
            seed.user_sync.root = "https://fixture.invalid".into();
            seed.user_sync.login(Some("42".into()), "pending");
        }
        // A render thread of the previous Host keeps its media until it ends,
        // and AppState refuses to start before that. Only a further request
        // collects the media it released.
        let drained = Instant::now() + Duration::from_secs(20);
        loop {
            let initialized = if storage.is_some() {
                crate::app_state::initialize_native_host(&directory, seed.clone())
            } else {
                crate::execute_app_state(AppStateRequest::Initialize {
                    schema_version: 1,
                    state: Box::new(seed.clone()),
                })
            };
            match initialized.error() {
                None => break,
                Some(error)
                    if error.kind == "artifact_drain_pending" && Instant::now() < drained =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
                }
                Some(error) => panic!("{error:?}"),
            }
        }
        let context = Arc::new(HostContext {
            directory: directory.clone(),
            cache_root: directory.join("media"),
            assets: Arc::new(|_| None),
            sample_root: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../resources/cast-samples"),
            ),
            stop: Arc::new(AtomicBool::new(false)),
            api_slots: Arc::new(Semaphore::new(1)),
            ear_slots: Arc::new(Semaphore::new(16)),
            export_slots: Arc::new(Semaphore::new(1)),
            stats: Default::default(),
            export_renderer: Default::default(),
            prepared_diagnostic: Default::default(),
            port: 0,
            desktop: false,
            bind_address: std::net::Ipv4Addr::LOCALHOST,
            network: Default::default(),
            allowed_hosts: Default::default(),
            bbdown: None,
            aria2: Mutex::new(None),
            aria2_prepare: Mutex::new(()),
            shutdown_token: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            local_media: std::sync::Mutex::default(),
            desktop_installation: None,
            cleanup: Default::default(),
            workers: Mutex::new(Vec::new()),
        });
        crate::app_state::with_cache_application(|app| {
            app.open_artifact_lifetime(&context.cache_root)
        })
        .unwrap()
        .unwrap();
        with_app(|app| {
            app.native().host_token = "fixture-host".into();
            Ok(())
        })
        .unwrap();
        let host = Self {
            context,
            identity: Identity {
                token: "fixture-host".into(),
                loopback: true,
                client: "fixture".into(),
            },
        };
        for id in ["song-one", "song-two", "song-three"] {
            host.song_with_audio(id, duration, alternate);
        }
        host
    }
    fn song(&self, id: &str, duration: u64) {
        self.song_with_audio(id, duration, false);
    }
    fn song_with_audio(&self, id: &str, duration: u64, alternate: bool) {
        self.queue_song(id, duration);
        self.cache_song(id, alternate);
    }
    fn queue_song(&self, id: &str, duration: u64) {
        let item=serde_json::from_value(json!({"id":id,"original_url":"https://example.test/video","resolved_url":"https://example.test/video","bvid":id,"aid":1,"cid":2,"page":1,"title":id,"part_title":"P1","display_title":id,"cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[2],"selected_durations":[duration],"selected_parts":["P1"],"available_pages":[1],"available_cids":[2],"available_durations":[duration],"available_parts":["P1"]})).unwrap();
        assert!(
            crate::execute_app_state(AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Alice".into(),
                requester_user_id: None,
                reset_av_delay: false,
                allow_repeat: true,
                now: 2.0
            })
            .error()
            .is_none()
        );
    }
    fn cache_song(&self, id: &str, alternate: bool) {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown");
        self.cache_files(
            id,
            alternate,
            [
                &fixtures.join("video-reordered-start.mp4"),
                &fixtures.join("audio.m4a"),
            ],
        );
    }
    fn cache_files(&self, id: &str, alternate: bool, files: [&Path; 2]) {
        let snap = with_app(|app| app.native_core_snapshot()).unwrap();
        let item = snap
            .current_item
            .iter()
            .chain(&snap.playlist)
            .find(|i| i.id == id)
            .unwrap();
        let r = crate::app_state::begin_cache_attempt_for_runtime(id, &item.item_incarnation_id)
            .unwrap();
        let dir = self.context.cache_root.join(&r.artifact_relative_directory);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, name) in files.into_iter().zip(["video.mp4", "audio.m4a"]) {
            std::fs::copy(file, dir.join(name)).unwrap();
        }
        let relative = &r.artifact_relative_directory;
        let mut variants = vec![
            json!({"id":"p1","page":1,"label":"P1","audio_url":format!("/media/{relative}/audio.m4a")}),
        ];
        if alternate {
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/bbdown/audio.m4a"),
                dir.join("alternate.m4a"),
            )
            .unwrap();
            variants.push(json!({"id":"alternate","page":2,"label":"Alternate","audio_url":format!("/media/{relative}/alternate.m4a")}));
        }
        let event=serde_json::from_value(json!({"kind":"ready","message":"ready","video_relative_path":format!("{relative}/video.mp4"),"video_media_url":format!("/media/{relative}/video.mp4"),"audio_variants":variants,"selected_audio_variant_id":"p1","item_incarnation_id":r.item_incarnation_id,"artifact_set_id":r.artifact_set_id,"artifact_relative_directory":relative})).unwrap();
        assert!(
            crate::execute_app_state(AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id: id.into(),
                cache_attempt_token: r.cache_attempt_token,
                event,
                now: 3.0
            })
            .error()
            .is_none()
        );
    }
    fn post(&self, path: &str, body: Value) -> Result<Value, ApiError> {
        api::dispatch(
            &self.context,
            &self.identity,
            true,
            &Method::POST,
            path,
            "",
            body,
        )
    }
    fn snapshot(&self) -> Value {
        with_app(|app| app.native_snapshot(true)).unwrap()
    }
    fn use_long_media(&self) {
        // The short upstream fixture ends around 1s. A live pause under CPU
        // load can legitimately resume later; use actual 30s media, not a
        // fictitious duration or a longer assertion deadline.
        self.use_video("keyframes-30s.mp4");
    }
    /// The same length for the other track, for songs that change it and play on.
    fn use_long_tracks(&self) {
        self.use_long_media();
        let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
        for item in snapshot.current_item.iter().chain(&snapshot.playlist) {
            let video = self
                .context
                .cache_root
                .join(item.video_media_url.strip_prefix("/media/").unwrap());
            let audio = video.with_file_name("audio.m4a");
            std::fs::copy(audio, video.with_file_name("alternate.m4a")).unwrap();
        }
    }
    fn use_video(&self, name: &str) {
        let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/native_host/cast_session/fixtures");
        for item in snapshot.current_item.iter().chain(&snapshot.playlist) {
            let video = self
                .context
                .cache_root
                .join(item.video_media_url.strip_prefix("/media/").unwrap());
            std::fs::copy(fixtures.join(name), &video).unwrap();
            std::fs::copy(
                fixtures.join("audio-30s.m4a"),
                video.with_file_name("audio.m4a"),
            )
            .unwrap();
        }
    }
    fn wait(&self, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snap = self.snapshot();
            if predicate(&snap) {
                return snap;
            }
            assert!(
                Instant::now() < deadline,
                "cast={} current={} generation={}",
                snap["cast"],
                snap["current_item"]["id"],
                snap["playback_generation"]
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    fn connect_file(&self, renderer: Renderer) {
        self.connect_mode(renderer, "file");
    }
    fn connect_mode(&self, renderer: Renderer, mode: &str) {
        let key = renderer_key(&renderer);
        with_app(|app| {
            app.native().cast.renderers = vec![renderer.clone()];
            Ok(())
        })
        .unwrap();
        self.post(
            "/api/cast/command",
            json!({"command":"cast.set_device_mode",
            "device_key":key,"revision":self.snapshot()["revision"],"mode":mode}),
        )
        .unwrap();
        self.connect(renderer);
    }
    fn connect(&self, renderer: Renderer) {
        self.ask_to_connect(renderer);
        self.wait(|s| s["cast"]["phase"] == "active");
    }
    /// For a connection the Host refuses.
    fn ask_to_connect(&self, renderer: Renderer) {
        let key = renderer_key(&renderer);
        with_app(|app| {
            app.native().cast.renderers = vec![renderer];
            Ok(())
        })
        .unwrap();
        self.post("/api/cast/connect", json!({"device_key":key}))
            .unwrap();
    }
    fn command(&self, action: &str) -> Value {
        let generation = self.snapshot()["playback_generation"].clone();
        self.post(
            "/api/cast/command",
            json!({"action":action,"playback_generation":generation}),
        )
        .unwrap();
        self.wait(|s| s["cast"]["busy"] == false)
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.context.stop.store(true, Ordering::Release);
        let workers = std::mem::take(&mut *self.context.workers.lock().unwrap());
        for worker in workers {
            worker.join().unwrap();
        }
        crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
        std::fs::remove_dir_all(&self.context.directory).unwrap();
    }
}

#[test]
fn cast_volume_rendering_control_coalesces_and_fences_writes() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().volume_service = true;
    let renderer = receiver.renderer();
    let client = Arc::new(crate::dlna::session_fixture::control(renderer.clone()).unwrap());
    let host = Host::new();
    let initial_host_volume =
        with_app(|app| Ok(app.native_core_snapshot()?.player_settings.volume_percent)).unwrap();
    with_app(|app| {
        let program = app.current_program()?.playback_generation;
        let cast = &mut app.native().cast;
        cast.operation = 1;
        cast.generation = 1;
        cast.playback_generation = program;
        cast.owns_playback = true;
        cast.output_enabled = true;
        cast.connected = true;
        cast.phase = Phase::Active;
        cast.mode = Mode::File;
        cast.l1 = true;
        cast.admit_volume_delivery(Mode::File);
        cast.receiver_volume.connect(renderer_key(&renderer), true);
        Ok(())
    })
    .unwrap();

    async fn await_cast_volume(mut predicate: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(6), async {
            while !predicate() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("volume state did not arrive");
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let cancel = CancellationToken::new();
            let task = tokio::spawn(receiver_volume::run(1, client, cancel.clone()));
            await_cast_volume(|| host.snapshot()["media_output"]["volume_control"] == "receiver")
                .await;
            assert_eq!(
                host.snapshot()["media_output"]["receiver_volume"]["level"]["percent"],
                41
            );
            assert_eq!(
                host.snapshot()["player_settings"]["volume_percent"],
                initial_host_volume
            );
            let lan = with_app(|app| app.native_snapshot(false)).unwrap();
            assert_eq!(
                lan["media_output"]["receiver_volume"]["level"]["percent"],
                41
            );
            assert_eq!(
                lan["player_settings"]["volume_percent"],
                initial_host_volume
            );
            assert_eq!(host.snapshot()["media_output"]["pipeline_level"], "L1");
            assert_eq!(
                host.post(
                    "/api/player/volume",
                    json!({"volume_percent":50,"expected_item_incarnation_id":"old"})
                )
                .unwrap_err()
                .code,
                "stale_item"
            );
            let stale = with_app(|app| {
                Ok(app
                    .native_execute(AppStateRequest::SetVolume {
                        schema_version: 1,
                        volume_percent: 50,
                        expected_item_incarnation_id: Some("old".into()),
                        now: 2.0,
                    })
                    .unwrap_err()
                    .code)
            })
            .unwrap();
            assert_eq!(stale, "item_incarnation_mismatch");
            assert_eq!(
                host.post(
                    "/api/player/volume",
                    json!({"volume_percent":50,"expected_receiver_connection":2})
                )
                .unwrap_err()
                .code,
                "stale_receiver"
            );

            let write = |level: u8| {
                host.post("/api/player/volume", json!({"volume_percent": level}))
                    .unwrap()
            };
            write(135);
            await_cast_volume(|| receiver.state.lock().unwrap().volume_writes.len() == 1).await;
            for level in 36..=48 {
                let next = write(level);
                assert_eq!(
                    next["media_output"]["receiver_volume"]["requested_level"]["percent"],
                    level
                );
            }
            await_cast_volume(|| receiver.state.lock().unwrap().volume_writes.len() == 2).await;
            {
                let state = receiver.state.lock().unwrap();
                let writes = &state.volume_writes;
                assert_eq!([writes[0].1, writes[1].1], [100, 48]);
                assert!(writes[1].0.duration_since(writes[0].0) >= Duration::from_millis(150));
            }
            host.post("/api/player/volume", json!({"is_muted":true}))
                .unwrap();
            await_cast_volume(|| receiver.state.lock().unwrap().volume == 0).await;
            host.post("/api/player/volume", json!({"is_muted":false}))
                .unwrap();
            await_cast_volume(|| receiver.state.lock().unwrap().volume == 48).await;
            await_cast_volume(|| {
                with_app(|app| {
                    Ok(app.native().cast.receiver_volume.level()
                        == Some(receiver_volume::Level {
                            percent: 48,
                            muted: false,
                        }))
                })
                .unwrap()
            })
            .await;

            // The pending receiver volume belongs to the same connection during redelivery.
            with_app(|app| {
                app.native().cast.phase = Phase::Connecting;
                Ok(())
            })
            .unwrap();
            host.post(
                "/api/player/volume",
                json!({"volume_percent":75,"expected_receiver_connection":1}),
            )
            .unwrap();
            assert_eq!(
                host.snapshot()["media_output"]["receiver_volume"]["level"]["percent"],
                48
            );
            receiver.state.lock().unwrap().response_delay = Duration::from_millis(200);
            with_app(|app| {
                let cast = &mut app.native().cast;
                cast.generation += 1;
                cast.phase = Phase::Active;
                Ok(())
            })
            .unwrap();
            await_cast_volume(|| receiver.state.lock().unwrap().volume_writes.len() == 5).await;
            assert_eq!(receiver.state.lock().unwrap().volume, 75);
            assert_eq!(
                host.snapshot()["media_output"]["receiver_volume"]["level"]["percent"],
                48
            );
            with_app(|app| {
                let cast = &mut app.native().cast;
                cast.generation += 1;
                cast.phase = Phase::Connecting;
                Ok(())
            })
            .unwrap();
            await_cast_volume(|| {
                host.snapshot()["media_output"]["receiver_volume"]["level"]["percent"] == 75
            })
            .await;
            receiver.state.lock().unwrap().response_delay = Duration::ZERO;
            with_app(|app| {
                app.native().cast.phase = Phase::Active;
                Ok(())
            })
            .unwrap();

            host.post("/api/player/volume", json!({"is_muted":true}))
                .unwrap();
            await_cast_volume(|| {
                host.snapshot()["media_output"]["receiver_volume"]["level"]["muted"] == true
            })
            .await;
            host.post("/api/cast/output", json!({"enabled":false}))
                .unwrap();
            await_cast_volume(|| receiver.state.lock().unwrap().volume == 75).await;
            assert!(host.snapshot()["media_output"]["receiver_volume"].is_null());
            with_app(|app| {
                let cast = &mut app.native().cast;
                cast.output_enabled = true;
                cast.control_busy = false;
                Ok(())
            })
            .unwrap();
            await_cast_volume(|| {
                host.snapshot()["media_output"]["receiver_volume"]["level"]["percent"] == 75
            })
            .await;

            receiver.state.lock().unwrap().fault_on = Some("SetVolume");
            write(66);
            await_cast_volume(|| {
                host.snapshot()["media_output"]["volume_error"] == "cast_receiver_volume_failed"
            })
            .await;
            let failed = host.snapshot();
            assert_eq!(failed["media_output"]["volume_control"], "unavailable");
            assert_eq!(failed["cast"]["phase"], "active");
            assert_eq!(
                host.post("/api/player/volume", json!({"volume_percent":67}))
                    .unwrap_err()
                    .code,
                "cast_volume_unavailable"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(
                receiver
                    .state
                    .lock()
                    .unwrap()
                    .actions
                    .iter()
                    .filter(|name| *name == "SetVolume")
                    .count(),
                8
            );
            assert_eq!(
                with_app(|app| Ok(app.native_core_snapshot()?.player_settings.volume_percent))
                    .unwrap(),
                initial_host_volume
            );

            {
                let mut state = receiver.state.lock().unwrap();
                state.fault_on = None;
                state.hang_on = Some("SetVolume");
            }
            with_app(|app| {
                app.native().cast.receiver_volume.recovered();
                Ok(())
            })
            .unwrap();
            await_cast_volume(|| host.snapshot()["media_output"]["volume_control"] == "receiver")
                .await;
            write(67);
            await_cast_volume(|| {
                host.snapshot()["media_output"]["volume_error"] == "cast_receiver_volume_failed"
            })
            .await;
            assert_eq!(
                host.snapshot()["media_output"]["volume_control"],
                "unavailable"
            );
            assert_eq!(
                receiver
                    .state
                    .lock()
                    .unwrap()
                    .actions
                    .iter()
                    .filter(|name| *name == "SetVolume")
                    .count(),
                9
            );
            {
                let mut state = receiver.state.lock().unwrap();
                state.hang_on = None;
                state.unsupported = true;
            }
            with_app(|app| {
                app.native().cast.receiver_volume.recovered();
                Ok(())
            })
            .unwrap();
            await_cast_volume(|| host.snapshot()["media_output"]["volume_control"] == "receiver")
                .await;
            let output = host.snapshot()["media_output"].clone();
            assert!(output["volume_error"].is_null());
            assert!(output["receiver_volume"]["level"].is_null());
            assert!(output["receiver_volume"]["requested_level"].is_null());
            assert_eq!(output["receiver_volume"]["unconfirmed"], true);
            assert_eq!(
                host.post("/api/player/volume", json!({"is_muted":true}))
                    .unwrap_err()
                    .code,
                "cast_volume_unavailable"
            );
            assert_eq!(receiver.state.lock().unwrap().volume, 75);
            let next = write(53);
            assert_eq!(
                next["media_output"]["receiver_volume"]["requested_level"]["percent"],
                53
            );
            await_cast_volume(|| receiver.state.lock().unwrap().volume == 53).await;
            let write_only = &host.snapshot()["media_output"]["receiver_volume"];
            assert!(write_only["level"].is_null());
            assert_eq!(write_only["requested_level"]["percent"], 53);
            assert_eq!(write_only["unconfirmed"], true);

            receiver.state.lock().unwrap().unsupported = false;
            with_app(|app| {
                let volume = &mut app.native().cast.receiver_volume;
                volume.reset_connection(false);
                volume.connect(renderer_key(&renderer), true);
                Ok(())
            })
            .unwrap();
            await_cast_volume(|| {
                host.snapshot()["media_output"]["receiver_volume"]["level"]["percent"] == 53
            })
            .await;
            host.post("/api/player/volume", json!({"is_muted":true}))
                .unwrap();
            await_cast_volume(|| {
                host.snapshot()["media_output"]["receiver_volume"]["level"]["muted"] == true
            })
            .await;
            cancel.cancel();
            task.await.unwrap();
            assert_eq!(receiver.state.lock().unwrap().volume, 53);
        });
}

#[test]
fn cast_volume_without_rendering_control_rejects_writes() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    assert!(renderer.description.rendering_control.is_none());
    let host = Host::new();
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.owns_playback = true;
        cast.output_enabled = true;
        cast.connected = true;
        cast.phase = Phase::Active;
        cast.receiver_volume.connect(renderer_key(&renderer), false);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        host.snapshot()["media_output"]["volume_control"],
        "unavailable"
    );
    assert_eq!(
        host.post("/api/player/volume", json!({"volume_percent":35}))
            .unwrap_err()
            .code,
        "cast_volume_unavailable"
    );
    assert!(receiver.state.lock().unwrap().actions.is_empty());
}

#[test]
fn failed_room_connection_survives_repeated_discovery_in_the_export() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    receiver.state.lock().unwrap().fault_on = Some("SetDeviceAuthorization");
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    let failed = host.wait(|s| s["cast"]["busy"] == false && s["cast"]["error_code"].is_string());
    let code = failed["cast"]["error_code"].as_str().unwrap();

    // Exercise the discovery worker with a local receiver. Production's route
    // validation intentionally excludes the loopback fixture address.
    for _ in 0..4 {
        with_app(|app| {
            let cast = &mut app.native().cast;
            cast.replace(
                Request::Discover(Some(format!("http://{}/description", receiver.address))),
                Phase::Discovering,
            );
            ensure_worker(app, &host.context)
        })
        .unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    }
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let request = serde_json::from_value(json!({"app_home":host.context.directory, "log_dir":host.context.directory.join("logs"),
        "system":{}, "tools_and_tasks":{}, "cache_policy":{}, "runtime_state":{}, "connectivity_override":{}})).unwrap();
    let artifact = trace.report().artifact(&request).unwrap();
    let bytes = STANDARD
        .decode(&artifact.files["diagnostics.cast.json"])
        .unwrap();
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    let cast = &report["diagnostics"]["cast"];
    assert!(
        cast["stages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["stage"] == "description")
    );
    let ends = cast["previous_sessions"].as_array().unwrap();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0]["reason"], code);
    assert_eq!(ends[0]["stage"], "purek_register");
    let dlna = artifact.markdown.split_once("## DLNA").unwrap().1;
    assert!(dlna.contains(code) && dlna.contains("purek_register"));
}

#[test]
fn cancelling_discovery_does_not_issue_a_local_resume() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    host.post(
        "/api/cast/discover",
        json!({"description_url":"http://192.168.254.254/description"}),
    )
    .unwrap();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    let snap = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert_eq!(snap["cast"]["owns_playback"], false);
    assert!(snap["cast"]["resume"].is_null());
}

#[test]
fn platform_callback_fences_old_output() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.operation = 1;
        cast.platform_output_id = Some(12);
        cast.owns_playback = true;
        cast.phase = Phase::Active;
        Ok(())
    })
    .unwrap();
    platform_stopped(11, 1);
    platform_stopped(12, 99);
    assert_eq!(host.snapshot()["cast"]["phase"], "active");
    let previous_cancel = with_app(|app| Ok(app.native().cast.cancel.clone())).unwrap();
    platform_stopped(12, 1);
    with_app(|app| {
        let cast = &mut app.native().cast;
        assert!(previous_cancel.is_cancelled());
        assert!(!cast.cancel.is_cancelled());
        assert!(matches!(cast.pending, Some(Request::Disconnect)));
        cast.pending = None;
        Ok(())
    })
    .unwrap();
    worker::restore(2, None);
    assert_eq!(host.snapshot()["cast"]["owns_playback"], false);
    assert_eq!(host.snapshot()["cast"]["local_media"], "host");
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.platform_output_id = Some(14);
        Ok(())
    })
    .unwrap();
    platform_stopped(14, 3);
    worker::restore(2, None); // Superseded connection finishes before disconnect.
    with_app(|app| {
        assert_eq!(
            app.native().cast.platform_stop_error,
            Some("cast_platform_unavailable")
        );
        app.native().cast.pending = None;
        Ok(())
    })
    .unwrap();
    worker::restore(3, None);
    assert_eq!(
        host.snapshot()["cast"]["error_code"],
        "cast_platform_unavailable"
    );
}

#[test]
fn rediscovery_matches_udn_after_address_change_and_rejects_a_reused_address() {
    let fixture = Receiver::new();
    let old = fixture.renderer();
    let expected = preference_key(&old).unwrap();
    let mut wrong = old.clone();
    wrong.description.id = "uuid:other-room".into();
    let mut moved = old.clone();
    moved.description.location = "http://192.168.4.52:8000/description".into();
    assert!(rediscovered_receiver(vec![wrong.clone()], &expected).is_none());
    let matched = rediscovered_receiver(vec![wrong, moved.clone()], &expected).unwrap();
    let mut state = State::default();
    state.admit_renderer(&old);
    state.admit_renderer(&matched);
    assert_eq!(state.renderers.len(), 1);
    assert_eq!(
        state.renderers[0].description.location,
        moved.description.location
    );
}

#[test]
fn reconnect_deadline_and_user_disconnect_fence_pending_attempts() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
    let casting = || {
        with_app(|app| {
            let state = &mut app.native().cast;
            state.operation = 12;
            state.playback_generation = generation;
            state.owns_playback = true;
            state.output_enabled = true;
            state.connected = true;
            state.selected = Some("receiver".into());
            state.position = 21.0;
            state.paused = false;
            Ok(())
        })
        .unwrap()
    };
    casting();
    worker::restore(12, Some("cast_receiver_unreachable".into()));
    let recovering = host.snapshot();
    assert_eq!(recovering["cast"]["auto_reconnect"]["attempt"], 1);
    assert_eq!(recovering["cast"]["resume"]["is_paused"], false);
    assert_eq!(recovering["player_control_command"]["play_intent"], true);
    assert_eq!(recovering["player_control_command"]["target_seconds"], 21.0);
    with_app(|app| {
        let state = &mut app.native().cast;
        state.pending.take();
        state.reconnect.as_mut().unwrap().deadline = Instant::now();
        Ok(())
    })
    .unwrap();
    worker::restore(12, Some("timeout".into()));
    let exhausted = host.snapshot();
    assert_eq!(exhausted["cast"]["phase"], "waiting_network");
    assert_eq!(
        exhausted["cast"]["waiting_network"]["cause"],
        "cast_receiver_unreachable"
    );
    assert_eq!(exhausted["cast"]["waiting_network"]["limit_ms"], 600000);
    assert_eq!(exhausted["cast"]["waiting_network"]["attempts"], 0);
    assert_eq!(
        exhausted["media_output"]["pipeline_reason"],
        "waiting_network"
    );
    assert_eq!(exhausted["media_output"]["target"], "local");
    assert_eq!(exhausted["cast"]["busy"], false);
    assert_eq!(exhausted["media_output"]["busy"], false);
    assert_eq!(exhausted["cast_connection"]["busy"], false);
    assert!(exhausted["cast"]["auto_reconnect"].is_null());
    assert_eq!(exhausted["cast"]["resume"], recovering["cast"]["resume"]);
    // This test drives the worker clock itself. Observe the real route's wake
    // permit before advancing the deadline without starting a second worker.
    let (wake, room_generation) = with_app(|app| {
        let state = &mut app.native().cast;
        state.worker_started = true;
        Ok((
            state
                .reconnect
                .as_ref()
                .unwrap()
                .wait
                .as_ref()
                .unwrap()
                .wake
                .clone(),
            state.room_generation,
        ))
    })
    .unwrap();
    let accepted = host.post("/api/cast/retry-now", json!({})).unwrap();
    assert_eq!(accepted, json!({"accepted":true,"operation_id":12}));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        tokio::time::timeout(Duration::from_millis(100), wake.notified())
            .await
            .unwrap()
    });
    let gate = with_app(|app| Ok(app.native().pacing.gate.clone())).unwrap();
    let sample = || {
        let stats = gate.stats(None).0;
        with_app(|app| {
            let session = app.native();
            session.pacing.observe_download(&session.cast, stats.quiet);
            Ok(())
        })
        .unwrap();
    };
    rt.block_on(async {
        let tick = Duration::from_millis(50);
        sample();
        for token in [1, 2] {
            let transfer = gate.track(token);
            sample();
            assert!(tokio::time::timeout(tick, wake.notified()).await.is_err());
            drop(transfer);
            sample();
            tokio::time::timeout(tick, wake.notified()).await.unwrap();
            sample();
            assert!(tokio::time::timeout(tick, wake.notified()).await.is_err());
        }
    });
    with_app(|app| {
        let state = &mut app.native().cast;
        state.worker_started = false;
        assert_eq!(state.room_generation, room_generation);
        assert_eq!(
            state.platform_output_id,
            Some(state.held_output.as_ref().unwrap().id())
        );
        state.pending.take();
        state.reconnect.as_mut().unwrap().deadline = Instant::now();
        Ok(())
    })
    .unwrap();
    worker::restore(12, Some("timeout".into()));
    let expired = host.snapshot();
    assert_eq!(expired["cast"]["phase"], "recovering");
    assert_eq!(expired["cast"]["error_code"], "cast_network_wait_expired");
    assert!(expired["cast"]["waiting_network"].is_null());
    assert!(with_app(|app| Ok(app.native().cast.held_output.is_none())).unwrap());
    assert_eq!(
        host.post("/api/cast/retry-now", json!({}))
            .unwrap_err()
            .code,
        "cast_not_waiting"
    );
    assert_eq!(
        host.post("/api/cast/retry-now", json!({"device_key":"unexpected"}))
            .unwrap_err()
            .status,
        400
    );

    casting();
    worker::restore(12, Some("cast_receiver_unreachable".into()));
    host.post("/api/cast/disconnect", json!({})).unwrap();
    let idle = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert!(idle["cast"]["auto_reconnect"].is_null());
    assert_eq!(idle["playback_generation"], generation);
    with_app(|app| {
        assert!(app.native().cast.pending.is_none());
        Ok(())
    })
    .unwrap();
    casting();
    worker::restore(12, None);
    let voluntary = host.snapshot();
    assert!(voluntary["cast"]["auto_reconnect"].is_null());
    assert_eq!(voluntary["cast"]["resume"]["is_paused"], false);
}

#[test]
fn disconnect_while_waiting_for_network_releases_platform_output() {
    use crate::cast_platform::{self, test_support};
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    test_support::scoped(|| {
        let platform = Arc::new(test_support::RecordingPlatform::default());
        cast_platform::install(platform.clone()).unwrap();
        let host = Host::new();
        let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
        with_app(|app| {
            let cast = &mut app.native().cast;
            cast.operation = 1;
            cast.playback_generation = generation;
            cast.owns_playback = true;
            cast.output_enabled = true;
            cast.connected = true;
            cast.selected = Some("receiver".into());
            Ok(())
        })
        .unwrap();
        worker::restore(1, Some("cast_receiver_unreachable".into()));
        with_app(|app| {
            let cast = &mut app.native().cast;
            cast.pending.take();
            cast.reconnect.as_mut().unwrap().deadline = Instant::now();
            Ok(())
        })
        .unwrap();
        worker::restore(1, Some("timeout".into()));
        let waiting = host.snapshot();
        assert_eq!(waiting["cast"]["phase"], "waiting_network");
        assert_eq!(waiting["cast"]["busy"], false);
        let lease = with_app(|app| {
            let cast = &app.native().cast;
            let id = cast.held_output.as_ref().unwrap().id();
            assert_eq!(cast.platform_output_id, Some(id));
            Ok(id)
        })
        .unwrap();
        let retained = platform.output_events.lock().unwrap().clone();
        assert!(!retained.is_empty() && retained.iter().all(|event| *event == (lease, true)));

        host.post("/api/cast/disconnect", json!({})).unwrap();
        let idle = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
        assert_eq!(idle["cast"]["waiting_network"], Value::Null);
        assert_eq!(idle["cast"]["error_code"], Value::Null);
        with_app(|app| {
            let cast = &app.native().cast;
            assert!(cast.held_output.is_none());
            assert_eq!(cast.platform_output_id, None);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            &platform.output_events.lock().unwrap()[retained.len()..],
            &[(lease, false)]
        );
    });
}

#[test]
fn local_reports_keep_backoff_and_a_requested_seek_reports_it() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for was_paused in [true, false] {
        let host = Host::new();
        let snapshot = host.snapshot();
        let generation = snapshot["playback_generation"].as_u64().unwrap();
        let item = &snapshot["current_item"];
        host.post("/api/player/claim-program", json!({"playback_generation":generation,"item_incarnation_id":item["item_incarnation_id"],"artifact_set_id":item["artifact_set_id"]})).unwrap();
        with_app(|app| {
            let state = &mut app.native().cast;
            state.operation = 12;
            state.playback_generation = generation;
            state.owns_playback = true;
            state.output_enabled = true;
            state.connected = true;
            state.selected = Some("receiver".into());
            state.position = 21.0;
            state.paused = was_paused;
            Ok(())
        })
        .unwrap();
        worker::restore(12, Some("cast_receiver_unreachable".into()));
        assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
        let report = |sequence, playing, position| {
            host.post("/api/player/status", json!({
            "playback_generation":generation,"item_id":item["id"],"status_sequence":sequence,
            "observed_phase":if playing {"playing"} else {"paused"},"is_paused":!playing,
            "play_intent":playing,"current_time":position,"duration":120
        })).unwrap()
        };
        // Before the handback seek and play/pause are applied the Web report can still
        // carry the pre-cast intent. It must not cancel recovery.
        let progress = || {
            with_app(|app| Ok(app.native().cast.reconnect.as_ref().unwrap().local_progress))
                .unwrap()
        };
        report(1, true, 29.0);
        assert_eq!(progress(), None, "still waiting for handback ACKs");
        for _ in 0..2 {
            let seq = host.snapshot()["player_control_command"]["seq"].clone();
            host.post("/api/player/control-ack", json!({"seq":seq}))
                .unwrap();
        }
        report(2, false, 21.0);
        assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
        if was_paused {
            // A requested control reports the recovery instead of silently
            // ending it; the user picks local playback or a retry explicitly
            // (playback_controls_during_recovery_report_it_and_offer_local_or_retry).
            let before = host.snapshot();
            let refused = host.post("/api/player/control", json!({"action":"seek-absolute","item_id":item["id"],"playback_generation":generation,"target_seconds":31})).unwrap_err();
            assert_eq!(refused.code, "cast_recovering");
            let after = host.snapshot();
            assert_eq!(after["cast"]["auto_reconnect"]["attempt"], 1);
            // The refused seek leaves the paused handback and its program as they were.
            for key in [
                "player_control_command",
                "playback_generation",
                "player_status",
            ] {
                assert_eq!(after[key], before[key], "{key}");
            }
            assert_eq!(after["cast"]["resume"], before["cast"]["resume"]);
        }
        // Even an unexpected playing report after a paused handback is
        // not an explicit choice of the "local" recovery action.
        report(3, true, 26.0);
        let expected = (!was_paused).then_some(26.0);
        assert_eq!(progress(), expected);
        with_app(|app| {
            let cast = &mut app.native().cast;
            cast.observe_playing_handback(generation + 1, 38.0);
            cast.observe_playing_handback(generation, 3.0);
            Ok(())
        })
        .unwrap();
        assert_eq!(progress(), expected, "wrong generation or pre-seek sample");
        let local = host.snapshot();
        assert_eq!(local["cast"]["auto_reconnect"]["attempt"], 1);
        assert_eq!(local["cast"]["resume"]["is_paused"], was_paused);
        assert_eq!(local["player_status"]["current_time"], 26.0);
        assert_eq!(local["player_status"]["is_paused"], false);
        assert!(local["player_control_command"].is_null());
    }
}

#[test]
fn l0_live_rejects_part_selection_without_leaving_a_pending_command() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_initial_storage(30, None, true);
    with_app(|app| {
        let generation = app.current_program()?.playback_generation;
        let state = &mut app.native().cast;
        state.operation = 1;
        state.playback_generation = generation;
        state.phase = Phase::Active;
        state.connected = true;
        state.delivered = true;
        state.output_enabled = true;
        state.owns_playback = true;
        state.mode = Mode::Live;
        Ok(())
    })
    .unwrap();
    let before = host.snapshot();
    let item = &before["current_item"];
    let rejected = host.post("/api/player/audio-variant", json!({"item_id":item["id"],"expected_item_incarnation_id":item["item_incarnation_id"],"variant_id":"alternate"})).unwrap_err();
    assert_eq!(rejected.status, 409);
    assert_eq!(rejected.code, "cast_track_file_required");
    let after = host.snapshot();
    assert_eq!(after["current_item"], *item);
    assert_eq!(after["playback_generation"], before["playback_generation"]);
    assert_eq!(after["cast"]["busy"], false);
    assert_eq!(after["cast"]["connected"], true);
    assert_eq!(after["media_output"]["audio_track_switch"], "file_required");
}

#[test]
fn restore_without_a_program_still_releases_the_receiver() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    with_app(|app| {
        assert!(app.current_program().is_err());
        let state = &mut app.native().cast;
        state.operation = 42;
        state.owns_playback = true;
        state.connected = true;
        state.output_enabled = true;
        state.control_busy = true;
        Ok(())
    })
    .unwrap();
    worker::restore(42, Some("cast_receiver_unreachable".into()));
    with_app(|app| {
        let state = &app.native().cast;
        assert!(
            !state.connected
                && !state.owns_playback
                && !state.output_enabled
                && !state.control_busy
        );
        assert!(state.reconnect.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real T3 mux + loopback receiver"]
fn receiver_lifecycle_pause_seek_next_natural_end_disconnect_and_cancellation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    assert!(host.snapshot().get("cast").is_none());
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
        json!({"pipeline_available":true,"l0_available":true,"l1_available":true,
            "backend_reason":null})
    );
    host.connect_file(receiver.renderer());
    host.wait(|s| s["cast"]["duration"] == 120.0);
    receiver.state.lock().unwrap().state = "PAUSED_PLAYBACK";
    host.wait(|s| s["cast"]["is_paused"] == true);
    host.command("play");
    assert_eq!(
        host.snapshot()["cast"]["local_media"],
        "retain_paused_muted"
    );
    assert_eq!(
        host.command("pause")["cast"]["is_paused"],
        true,
        "{}",
        host.snapshot()["cast"]
    );
    assert_eq!(host.command("play")["cast"]["is_paused"], false);
    let generation = host.snapshot()["playback_generation"].clone();
    host.post(
        "/api/cast/command",
        json!({"action":"seek-relative","delta_seconds":15,"playback_generation":generation}),
    )
    .unwrap();
    host.wait(|s| s["cast"]["busy"] == false);
    assert_eq!(receiver.state.lock().unwrap().position, 15);
    // The app selects the next item before the worker replaces the output; the
    // previous output stays "active" (with the same duration) until
    // start_output bumps the output generation. Wait for the new output,
    // otherwise its SetAVTransportURI can reset receiver state set below.
    let established = |previous: u64| {
        move |s: &Value| {
            s["cast"]["generation"].as_u64().unwrap() > previous
                && s["cast"]["phase"] == "active"
                && s["cast"]["duration"] == 120.0
        }
    };
    let first = host.snapshot()["cast"]["generation"].as_u64().unwrap();
    assert_eq!(host.command("next")["current_item"]["id"], "song-two");
    let second = host.wait(established(first))["cast"]["generation"]
        .as_u64()
        .unwrap();
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let manual = trace.report();
    assert_eq!(
        manual.diagnostics()["cast"]["output"]["entered_by"],
        "manual_next"
    );
    assert_eq!(
        manual.diagnostics()["cast"]["previous_output"]["ended_by"],
        "manual"
    );
    assert!(manual.diagnostics()["cast"]["previous_output"]["eof_gap"].is_null());
    {
        let s = receiver.state.lock().unwrap();
        let play = s.actions.iter().rposition(|a| a == "Play").unwrap();
        assert_eq!(
            &s.actions[play - 3..=play],
            ["Stop", "GetTransportInfo", "SetAVTransportURI", "Play"]
        );
    }
    let reads_before_outage = {
        let mut s = receiver.state.lock().unwrap();
        s.fault_on = Some("GetTransportInfo");
        s.actions
            .iter()
            .filter(|action| *action == "GetTransportInfo")
            .count()
    };
    // Keep the position service reachable while the real worker backs off a
    // failing transport monitor. A terminal state on recovery must still
    // advance this delivered program and leave the connection attached.
    host.wait(|s| {
        s["cast"]["generation"] == second
            && receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .filter(|action| *action == "GetTransportInfo")
                .count()
                >= reads_before_outage + 3
    });
    {
        let mut s = receiver.state.lock().unwrap();
        s.fault_on = None;
        s.position = 119;
        s.state = "STOPPED";
    }
    let third = host.wait(established(second));
    assert_eq!(third["current_item"]["id"], "song-three");
    receiver.state.lock().unwrap().position = 37;
    host.wait(|s| s["cast"]["position"] == 37.0);
    let active_report = api::dispatch(
        &host.context,
        &host.identity,
        true,
        &Method::GET,
        "/api/cast/report",
        "",
        json!({}),
    )
    .unwrap();
    assert_eq!(
        active_report["delivery"]["generation"],
        third["cast"]["generation"]
    );
    assert!(matches!(
        active_report["delivery"]["pipeline_level"].as_str(),
        Some("L0" | "L1")
    ));
    assert_eq!(active_report["delivery"]["first_get_written"], true);
    let began = Instant::now();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    let state = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert!(began.elapsed() < Duration::from_secs(3));
    assert_eq!(state["cast"]["resume"]["position"], 37.0);
    assert_eq!(state["cast"]["owns_playback"], false);
    let (actions, uri) = {
        let s = receiver.state.lock().unwrap();
        assert!(s.bytes > 0);
        (s.actions.len(), s.uri.clone().unwrap())
    };
    thread::sleep(Duration::from_millis(2200));
    assert_eq!(receiver.state.lock().unwrap().actions.len(), actions);
    assert!(reqwest::blocking::get(uri).is_err());
    let report = api::dispatch(
        &host.context,
        &host.identity,
        true,
        &Method::GET,
        "/api/cast/report",
        "",
        json!({}),
    )
    .unwrap();
    assert!(!report.to_string().contains("127.0.0.1"));
    assert_eq!(report["delivery"]["pipeline_level"], Value::Null);
    assert_eq!(report["delivery"]["generation"], Value::Null);
    assert_eq!(report["delivery"]["first_get_written"], false);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real T3 mux + loopback receiver"]
fn receiver_failures_recover_to_local_and_unsupported_monitors_keep_session() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().volume_service = true;
    let host = Host::new();
    host.use_long_media();
    host.connect_file(receiver.renderer());
    host.wait(|s| s["media_output"]["receiver_volume"]["level"]["percent"] == 41);
    receiver.state.lock().unwrap().position = 25;
    host.wait(|s| s["cast"]["position"] == 25.0);
    host.command("pause");
    host.wait(|s| s["cast"]["is_paused"] == true);
    receiver.state.lock().unwrap().offline = true;
    host.wait(|s| s["cast"]["phase"] == "recovering" && s["cast"]["connected"] == true);
    for percent in [27, 63] {
        host.post("/api/player/volume", json!({"volume_percent":percent}))
            .unwrap();
    }
    let snap = host.wait(|s| s["cast"]["phase"] == "recovering" && s["cast"]["connected"] == false);
    assert_eq!(snap["cast"]["resume"]["position"], 25.0);
    assert_eq!(snap["cast"]["resume"]["is_paused"], true);
    assert_eq!(snap["cast"]["error_code"], "cast_receiver_unreachable");
    let volume = &snap["media_output"]["receiver_volume"];
    assert_eq!(snap["media_output"]["target"], "local");
    assert_eq!(volume["reconnecting"], true);
    assert_eq!(volume["level"]["percent"], 41);
    assert_eq!(volume["requested_level"]["percent"], 63);
    {
        let mut s = receiver.state.lock().unwrap();
        assert!(s.volume_writes.is_empty());
        s.actions.clear();
        s.offline = false;
        s.unsupported = true;
    }
    host.wait(|s| {
        s["cast"]["phase"] == "active"
            && s["cast"]["auto_reconnect"].is_null()
            && s["cast"]["is_paused"] == true
    });
    assert_eq!(host.snapshot()["cast"]["position"], 25.0);
    {
        let state = receiver.state.lock().unwrap();
        assert!(!state.actions.iter().any(|action| matches!(
            action.as_str(),
            "SetAVTransportURI" | "Play" | "Pause" | "Seek"
        )));
    }
    assert_eq!(host.command("play")["cast"]["is_paused"], false);
    // The recovered TS begins at the 24s keyframe. Seek is relative to the
    // replacement file; the Host continues to report the song's timeline.
    let relative = receiver.state.lock().unwrap().position;
    assert!(
        relative <= 1,
        "receiver sought {relative}s into the replacement"
    );
    let resumed = host.wait(|s| {
        s["cast"]["position"]
            .as_f64()
            .is_some_and(|p| (p - 25.0).abs() < 1.1)
    });
    assert_eq!(resumed["playback_generation"], snap["playback_generation"]);
    let restored = host.wait(|s| s["media_output"]["receiver_volume"]["level"]["percent"] == 63);
    assert_eq!(
        restored["media_output"]["receiver_volume"]["reconnecting"],
        false
    );
    let state = receiver.state.lock().unwrap();
    assert_eq!(state.volume, 63);
    assert_eq!(state.volume_writes.len(), 1);
}

fn start_native_controller(host: &Host) {
    let ctx = host.context.clone();
    host.context
        .spawn("native-output", move || {
            super::super::native_output::controller::maintain(ctx)
        })
        .unwrap();
}

fn select_native_preview() {
    with_app(|app| {
        app.native().local_output.controller =
            super::super::native_output::controller::Controller::selected_preview_for_test();
        Ok(())
    })
    .unwrap();
}

#[test]
fn connecting_a_found_receiver_replaces_discovery_and_keeps_found_rows() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let (key, discovery) = with_app(|app| {
        let cast = &mut app.native().cast;
        cast.replace(Request::Discover(None), Phase::Discovering);
        let renderer = receiver.renderer();
        let key = renderer_key(&renderer);
        cast.renderers.push(renderer);
        Ok((key, cast.cancel.clone()))
    })
    .unwrap();
    // The Host UI offers Connect on rows found while the scan runs.
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    assert!(discovery.is_cancelled(), "Connect stops the running scan");
    with_app(|app| {
        let cast = &mut app.native().cast;
        assert_eq!(cast.discovery_outcome, Some("cancelled"));
        assert_ne!(cast.phase, Phase::Discovering);
        assert!(cast.renderers.iter().any(|r| renderer_key(r) == key));
        Ok(())
    })
    .unwrap();
}

#[test]
fn preparing_ktv_supersedes_queued_discovery_but_preserves_other_pending_work() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let (operation, generation, cancel) = with_app(|app| {
        let cast = &mut app.native().cast;
        cast.replace(Request::Discover(None), Phase::Discovering);
        Ok((cast.operation, cast.room_generation, cast.cancel.clone()))
    })
    .unwrap();
    assert!(
        host.post("/api/purek/prepare", json!({"qr_url":"invalid"}))
            .is_err()
    );
    assert!(!cancel.is_cancelled());
    host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap();
    assert!(cancel.is_cancelled());
    with_app(|app| {
        let cast = &mut app.native().cast;
        assert!(cast.pending.is_none());
        assert_eq!(cast.operation, operation + 1);
        assert_eq!(cast.room_generation, generation + 1);
        assert_eq!(cast.discovery_outcome, Some("cancelled"));
        assert_eq!(cast.phase, Phase::Idle);
        cast.replace(Request::Disconnect, Phase::Recovering);
        Ok(())
    })
    .unwrap();
    let error = host
        .post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap_err();
    assert_eq!(error.code, "cast_busy");
    assert_eq!(error.extra["diagnostic"]["reason"], "pending");
    with_app(|app| {
        let cast = &app.native().cast;
        assert!(matches!(cast.pending, Some(Request::Disconnect)));
        assert!(!cast.cancel.is_cancelled());
        assert_eq!(cast.room_generation, generation + 1);
        Ok(())
    })
    .unwrap();
    assert!(receiver.state.lock().unwrap().actions.is_empty());
}

#[test]
fn denied_ktv_registration_leaves_local_playback_and_controls_running() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    let initial = host.snapshot();
    let generation = &initial["playback_generation"];
    let item = &initial["current_item"];
    host.post(
        "/api/player/claim-program",
        json!({
            "playback_generation":generation, "item_incarnation_id":item["item_incarnation_id"],
            "artifact_set_id":item["artifact_set_id"]
        }),
    )
    .unwrap();
    let observe =
        |sequence, position| {
            host.post("/api/player/status", json!({
            "playback_generation":generation, "item_id":item["id"], "status_sequence":sequence,
            "observed_phase":"playing", "is_paused":false, "play_intent":true,
            "current_time":position, "duration":120
        })).unwrap();
        };
    observe(1, 12.0);
    receiver.state.lock().unwrap().fault_on = Some("SetDeviceAuthorization");
    receiver.release_hold.store(true, Ordering::Release);
    host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap();
    host.post("/api/cast/connect", json!({})).unwrap();
    let checking = host.wait(|_| receiver.release_ready.load(Ordering::Acquire));
    let discover = host.post("/api/cast/discover", json!({}));
    observe(2, 16.0);
    receiver.release_hold.store(false, Ordering::Release);
    assert_eq!(discover.unwrap_err().code, "cast_busy");
    assert_eq!(checking["cast_connection"]["busy"], true);
    assert_eq!(checking["cast"]["owns_playback"], false);
    assert_eq!(checking["media_output"]["target"], "local");
    assert_eq!(checking["media_output"]["requested_target"], "local");
    let denied =
        host.wait(|s| s["cast"]["phase"] == "idle" && s["cast_connection"]["busy"] == false);
    assert_eq!(
        denied["cast_connection"]["error_code"],
        "purek_authorization"
    );
    assert_eq!(denied["cast_connection"]["error_stage"], "authorization");
    assert_eq!(denied["cast"]["resume"], Value::Null);
    assert_eq!(denied["player_control_command"], Value::Null);
    assert_eq!(denied["player_status"]["current_time"], 16.0);
    assert_eq!(denied["player_status"]["is_paused"], false);
    assert_eq!(&denied["playback_generation"], generation);
    assert_eq!(denied["current_item"]["id"], item["id"]);
    assert_eq!(
        receiver.state.lock().unwrap().actions,
        ["SetDeviceAuthorization", "SetDeviceAuthorization"]
    );
}

#[test]
fn purek_native_handoff_times_out_without_admitting_a_receiver() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    select_native_preview();
    host.post("/api/purek/prepare", json!({"url":receiver.qr()}))
        .unwrap();
    assert_eq!(
        host.snapshot()["media_output"]["requested_target"],
        "native"
    );
    // No controller worker acknowledges this stop.
    let error = host.post("/api/cast/connect", json!({})).unwrap_err();
    assert_eq!(error.code, "cast_native_output_active");
    assert_eq!(
        projection::public_error(&error.code),
        "cast_native_output_active"
    );
    assert_eq!(error.extra["diagnostic"]["reason"], "native_output");
    assert_eq!(host.snapshot()["media_output"]["requested_target"], "local");
    assert!(receiver.state.lock().unwrap().actions.is_empty());
    with_app(|app| {
        assert!(!app.native().cast.room_busy);
        let events = app.native_diagnostics()["events"].clone();
        assert_eq!(
            events.as_array().unwrap().last().unwrap()["reason"],
            "native_output"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn purek_native_handoff_is_cancelled_when_the_prepared_room_changes() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for path in ["/api/purek/prepare", "/api/cast/disconnect"] {
        let host = Host::new();
        let receiver = Receiver::new();
        let replacement = Receiver::new();
        select_native_preview();
        host.post("/api/purek/prepare", json!({"url":receiver.qr()}))
            .unwrap();
        thread::scope(|scope| {
            let connect = scope.spawn(|| host.post("/api/cast/connect", json!({})));
            host.wait(|s| s["media_output"]["requested_target"] == "local");
            let body = if path == "/api/purek/prepare" {
                json!({"url":replacement.qr()})
            } else {
                json!({})
            };
            host.post(path, body).unwrap();
            assert_eq!(connect.join().unwrap().unwrap_err().code, "cast_cancelled");
        });
        let snapshot = host.snapshot();
        assert_eq!(snapshot["cast_connection"]["connected"], false);
        assert!(!with_app(|app| Ok(app.native().cast.room_busy)).unwrap());
        assert!(receiver.state.lock().unwrap().actions.is_empty());
        assert!(replacement.state.lock().unwrap().actions.is_empty());
    }
}

#[test]
fn purek_native_handoff_connects_prepared_and_assisted_rooms() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for assisted in [false, true] {
        let host = Host::new();
        let receiver = Receiver::new();
        assert!(
            crate::execute_app_state(AppStateRequest::SetCurrentItem {
                schema_version: 1,
                expected_queue_version: None,
                item_id: None,
                reset_av_delay: false,
                now: 5.0,
            })
            .error()
            .is_none()
        );
        select_native_preview();

        if assisted {
            let (identity, connection) = with_app(|app| {
                app.native().state_epoch = "fixture-host-epoch".into();
                let token = app.native_join_remote("", "phone".into())?;
                let identity = Identity {
                    token,
                    loopback: false,
                    client: "phone".into(),
                };
                app.native_register(&identity, &json!({"name":"Alice","claim":true}), false, 2.0)?;
                let id = super::super::purek::assistance::open_lan(app, &identity)?;
                Ok((identity, id))
            })
            .unwrap();
            let remote = |request| {
                super::super::purek::assistance::lan_route(
                    &host.context,
                    &identity,
                    &json!({"connection_id":connection,"request":request}),
                )
            };
            let session = remote(json!({"operation":"ktv.scan.request"})).unwrap();
            let id = &session["session"]["request_id"];
            let epoch = &session["host_epoch"];
            host.post(
                "/api/ktv/host",
                json!({"operation":"approve","request_id":id,"host_epoch":epoch}),
            )
            .unwrap();
            remote(json!({"operation":"ktv.scan.submit","request_id":id,"host_epoch":epoch,"url":receiver.qr()})).unwrap();
            assert_eq!(host.snapshot()["media_output"]["target"], "native");
            let check =
                json!({"operation":"ktv.authorization.check","request_id":id,"host_epoch":epoch});
            let error = remote(check.clone()).unwrap_err();
            assert_eq!(error.code, "cast_native_output_active");
            assert_eq!(error.extra["diagnostic"]["reason"], "native_output");
            assert!(receiver.state.lock().unwrap().actions.is_empty());
            start_native_controller(&host);
            remote(check).unwrap();
        } else {
            host.post("/api/purek/prepare", json!({"url":receiver.qr()}))
                .unwrap();
            assert_eq!(host.snapshot()["media_output"]["target"], "native");
            start_native_controller(&host);
            host.post("/api/cast/connect", json!({})).unwrap();
        }
        let snapshot = host.wait(|s| s["cast_connection"]["connected"] == true);
        assert_eq!(snapshot["cast"]["output_enabled"], true);
        assert_eq!(snapshot["media_output"]["requested_target"], "cast");
        assert!(!with_app(|app| Ok(app.native().local_output.controller.owns_playback)).unwrap());
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle");
    }
}

#[test]
fn purek_connected_home_rejects_all_connect_inputs_without_another_authorization() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    assert!(
        crate::execute_app_state(AppStateRequest::SetCurrentItem {
            schema_version: 1,
            expected_queue_version: None,
            item_id: None,
            reset_av_delay: false,
            now: 5.0,
        })
        .error()
        .is_none()
    );
    let raw = format!(
        "http://conn.dolphinstar.cn/Remote?url=http://{}&token=1234abcd-5678",
        receiver.address
    );
    let mut discovered = receiver.renderer();
    let resource = "/upnp/room.xml?instance=2";
    receiver.state.lock().unwrap().description_resource = Some(resource);
    discovered.description.vendor_class = crate::dlna::dlna_policy::VendorClass::Dolphinstar;
    discovered.description.location = format!("http://{}{resource}", receiver.address);
    with_app(|app| {
        app.native().cast.renderers = vec![discovered];
        Ok(())
    })
    .unwrap();
    host.post(
        "/api/purek/prepare",
        json!({"qr_url":"https://conn.dolphinstar.cn/Remote?token=1234abcd-5678"}),
    )
    .unwrap();
    host.post("/api/cast/connect", json!({})).unwrap();
    let active = host.wait(|s| s["cast_connection"]["connected"] == true);
    for body in [
        json!({}),
        json!({"url":raw}),
        json!({"purek_qr":raw}),
        json!({"device_key":"other"}),
        json!({"device_key":"other","purek_qr":raw}),
        json!({"description_url":format!("http://{}/description", receiver.address)}),
    ] {
        let err = host.post("/api/cast/connect", body).unwrap_err();
        assert_eq!((err.status, err.code.as_str()), (409, "cast_busy"));
    }
    assert_eq!(
        host.post("/api/purek/prepare", json!({"qr_url":raw}))
            .unwrap_err()
            .status,
        409
    );
    let err = host
        .post("/api/cast/self-test/start", json!({"generation":0}))
        .unwrap_err();
    assert_eq!((err.status, err.code.as_str()), (409, "cast_busy"));
    assert_eq!(
        host.snapshot()["cast"]["operation_id"],
        active["cast"]["operation_id"]
    );
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    let receiver = receiver.state.lock().unwrap();
    assert_eq!(receiver.releases, 1);
    assert_eq!(
        receiver
            .actions
            .iter()
            .filter(|action| *action == "SetDeviceAuthorization")
            .count(),
        2
    );
}

#[test]
fn scan_authorization_rows_survive_preparation_and_failure_and_merge_after_pairing() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    let gated = |authority: String, udn: &str, key: &str| crate::dlna::GatedReceiver {
        authority,
        udn: udn.into(),
        server: String::new(),
        local_address: std::net::Ipv4Addr::LOCALHOST,
        device_key: key.into(),
    };
    let mut discovered = receiver.renderer();
    let resource = "/upnp/room.xml?instance=2";
    receiver.state.lock().unwrap().description_resource = Some(resource);
    discovered.description.vendor_class = crate::dlna::dlna_policy::VendorClass::Dolphinstar;
    discovered.description.location = format!("http://{}{resource}", receiver.address);
    with_app(|app| {
        let cast = &mut app.native().cast;
        cast.renderers = vec![discovered];
        // Seen before pairing without a UDN: matched by host:port.
        cast.authorization_required = vec![
            gated(receiver.address.to_string(), "", "gated-same"),
            gated("192.168.1.250:49152".into(), "uuid:other", "gated-other"),
        ];
        Ok(())
    })
    .unwrap();
    // Authoritative Rust state (the projection is covered separately).
    let keys = |_: &Value| -> Vec<String> {
        with_app(|app| {
            Ok(app
                .native()
                .cast
                .authorization_required
                .iter()
                .map(|row| row.device_key.clone())
                .collect())
        })
        .unwrap()
    };
    let prepare = || {
        host.post(
            "/api/purek/prepare",
            json!({"qr_url":"https://conn.dolphinstar.cn/Remote?token=1234abcd-5678"}),
        )
        .unwrap();
    };
    select_native_preview();
    prepare();
    assert_eq!(
        keys(&host.snapshot()),
        ["gated-same", "gated-other"],
        "preparing sends nothing and keeps rows"
    );
    receiver.state.lock().unwrap().fault_on = Some("SetDeviceAuthorization");
    start_native_controller(&host);
    host.post("/api/cast/connect", json!({})).unwrap();
    let failed = host.wait(|s| {
        s["cast"]["busy"] == false
            && s["cast"]["phase"] != "connecting"
            && s["cast_connection"]["connected"] != true
            && s["cast"]["operation_id"] != 0
    });
    assert_ne!(failed["cast_connection"]["connected"], true);
    assert_eq!(failed["media_output"]["requested_target"], "local");
    assert_eq!(failed["media_output"]["target"], "local");
    assert_eq!(
        keys(&failed),
        ["gated-same", "gated-other"],
        "a failed pairing keeps the row"
    );
    receiver.state.lock().unwrap().fault_on = None;
    if host.snapshot()["cast_connection"]["room_name"].is_null() {
        prepare();
    }
    host.post("/api/cast/connect", json!({})).unwrap();
    let paired = host.wait(|s| s["cast_connection"]["connected"] == true);
    let report = api::dispatch(
        &host.context,
        &host.identity,
        true,
        &Method::GET,
        "/api/cast/report",
        "",
        json!({}),
    )
    .unwrap();
    let previous = &report["diagnostics"]["cast"]["previous_sessions"][0];
    assert!(failed["cast"]["error_code"].is_string());
    assert_eq!(previous["reason"], failed["cast"]["error_code"]);
    assert_eq!(previous["stage"], "purek_register");
    assert!(report["text"].as_str().unwrap().contains("purek_register"));
    assert_eq!(
        keys(&paired),
        ["gated-other"],
        "the paired receiver is a normal device now"
    );
    assert_eq!(
        paired["cast"]["authorization_required"],
        json!([{"device_key":"gated-other","address":"192.168.1.250:49152","reason":"authorization_required"}])
    );
    host.post("/api/cast/disconnect", json!({})).unwrap();
    let idle = host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert_eq!(keys(&idle), ["gated-other"]);
    // The report closes a session after the snapshot already says idle.
    let deadline = Instant::now() + Duration::from_secs(10);
    let ends = loop {
        let report = api::dispatch(
            &host.context,
            &host.identity,
            true,
            &Method::GET,
            "/api/cast/report",
            "",
            json!({}),
        )
        .unwrap();
        let ends = report["diagnostics"]["cast"]["previous_sessions"].clone();
        if ends.as_array().unwrap().len() > 1 || Instant::now() >= deadline {
            break ends;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let ends = ends.as_array().unwrap();
    assert_eq!(ends.len(), 2);
    assert_eq!(ends[1]["end_mechanism"], "user");
    let receiver = receiver.state.lock().unwrap();
    assert!(
        receiver
            .actions
            .iter()
            .filter(|a| *a == "SetDeviceAuthorization")
            .count()
            >= 3,
        "failed attempt, successful pairing and release all reached the receiver: {:?}",
        receiver.actions
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; T9 loopback room"]
fn purek_disconnect_and_replacement_await_enable_zero() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    let qr = receiver.qr();
    host.post("/api/cast/connect", json!({"purek_qr":qr}))
        .unwrap();
    host.wait(|s| s["cast"]["phase"] == "active");
    host.post("/api/cast/connect", json!({"purek_qr":qr}))
        .unwrap();
    host.wait(|s| s["cast"]["phase"] == "active" && s["cast"]["operation_id"] == 2);
    assert_eq!(receiver.state.lock().unwrap().releases, 1);
    let releasing = Instant::now();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    // Capture before taking the room's mutex: its delayed HTTP response holds
    // that mutex, which must not accidentally satisfy this timing assertion.
    let until_idle = releasing.elapsed();
    let (releases, actions) = {
        let s = receiver.state.lock().unwrap();
        (s.releases, s.actions.clone())
    };
    assert_eq!(
        releases,
        2,
        "state={} actions={actions:?} report={}",
        host.snapshot()["cast"],
        api::dispatch(
            &host.context,
            &host.identity,
            true,
            &Method::GET,
            "/api/cast/report",
            "",
            json!({})
        )
        .unwrap()
    );
    assert!(
        until_idle >= Duration::from_millis(200),
        "Idle must await Enable=0 response"
    );
}

#[test]
fn api_device_revision_permissions_busy_and_live_seek_restart() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers.push(renderer);
        Ok(())
    })
    .unwrap();
    let revision = host.snapshot()["revision"].clone();
    let request = json!({"command":"cast.set_device_mode","device_key":key,"revision":revision,"mode":"live"});
    let remote = Identity {
        token: "unknown".into(),
        loopback: false,
        client: "remote".into(),
    };
    assert_eq!(
        api::dispatch(
            &host.context,
            &remote,
            false,
            &Method::POST,
            "/api/cast/command",
            "",
            request.clone()
        )
        .unwrap_err()
        .code,
        "forbidden"
    );
    assert_eq!(
        api::dispatch(
            &host.context,
            &remote,
            false,
            &Method::POST,
            "/api/cast/mark-problem",
            "",
            json!({})
        )
        .unwrap_err()
        .code,
        "forbidden"
    );
    assert_eq!(
        host.post("/api/cast/mark-problem", json!({}))
            .unwrap_err()
            .code,
        "cast_report_unavailable"
    );
    let result = host.post("/api/cast/command", request.clone()).unwrap();
    assert_eq!(result["cast"]["devices"][&key]["mode"], "live");
    assert_eq!(
        host.post("/api/cast/command", request).unwrap_err().code,
        "cast_revision_conflict"
    );
    with_app(|app| {
        let state = &mut app.native().cast;
        state.phase = Phase::Active;
        state.owns_playback = true;
        state.mode = Mode::Live;
        state.operation = 1;
        state.position = 30.0;
        state.duration = 120.0;
        Ok(())
    })
    .unwrap();
    let generation = host.snapshot()["playback_generation"].clone();
    // Live delivery accepts Seek: the worker restarts the producer at the
    // target instead of seeking the receiver. Only one command is pending.
    host.post(
        "/api/cast/command",
        json!({"action":"seek-relative","delta_seconds":15,"playback_generation":generation}),
    )
    .unwrap();
    with_app(|app| {
        let state = &mut app.native().cast;
        assert!(matches!(state.control, Some(Control::Seek(target)) if target == 45.0));
        assert!(state.control_busy);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        host.post(
            "/api/cast/command",
            json!({"action":"pause","playback_generation":generation})
        )
        .unwrap_err()
        .code,
        "cast_busy"
    );
    with_app(|app| {
        let state = &mut app.native().cast;
        state.control = None;
        state.control_busy = false;
        Ok(())
    })
    .unwrap();
    host.post(
        "/api/cast/command",
        json!({"action":"pause","playback_generation":generation}),
    )
    .unwrap();
    assert_eq!(
        host.post(
            "/api/cast/command",
            json!({"action":"play","playback_generation":generation})
        )
        .unwrap_err()
        .code,
        "cast_busy"
    );
    assert_eq!(
        host.post("/api/player/key-shift", json!({"key_shift":2}))
            .unwrap_err()
            .code,
        "cast_setting_unavailable"
    );
    assert_eq!(
        host.post(
            "/api/player/av-delay-action",
            json!({"type":"adjust","delta_ms":20})
        )
        .unwrap_err()
        .code,
        "cast_setting_unavailable"
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual live producer and HTTP endpoint"]
fn learned_live_mode_pause_resume_mode_switch_and_connect_cancellation() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    host.use_long_media();
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers.push(renderer.clone());
        Ok(())
    })
    .unwrap();
    host.post("/api/cast/command",json!({"command":"cast.set_device_learning","device_key":key,"revision":host.snapshot()["revision"],"learned_mode":"live","learned_variant":"original"})).unwrap();
    host.connect(renderer.clone());
    assert_eq!(host.snapshot()["cast"]["effective_mode"], "live");
    host.wait(|_| receiver.state.lock().unwrap().bytes > 0);
    let first = host.snapshot()["cast"]["generation"].as_u64().unwrap();
    assert_eq!(host.command("pause")["cast"]["is_paused"], true);
    host.command("play");
    assert_eq!(host.snapshot()["cast"]["generation"], first);
    host.command("pause");
    host.post("/api/cast/command",json!({"command":"cast.set_device_mode","device_key":key,"revision":host.snapshot()["revision"],"mode":"file"})).unwrap();
    let snap = host.wait(|s| {
        s["cast"]["effective_mode"] == "file"
            && s["cast"]["busy"] == false
            && s["cast"]["is_paused"] == true
    });
    assert_eq!(
        snap["cast"]["learned_mode"], "live",
        "manual choice must not erase learned preference"
    );
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    let began = Instant::now();
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle" && s["cast"]["busy"] == false);
    assert!(began.elapsed() < Duration::from_secs(3));
    let count = receiver.state.lock().unwrap().actions.len();
    thread::sleep(Duration::from_millis(2200));
    assert_eq!(receiver.state.lock().unwrap().actions.len(), count);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual live producer and HTTP endpoint"]
fn long_gop_live_keeps_l1_dsp_and_keyframe_seeks() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    host.use_video("long-gop-12s.mp4");
    let renderer = receiver.renderer();
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers.push(renderer.clone());
        Ok(())
    })
    .unwrap();
    host.post("/api/cast/command",json!({"command":"cast.set_device_learning","device_key":key,"revision":host.snapshot()["revision"],"learned_mode":"live","learned_variant":"original"})).unwrap();
    host.connect(renderer);
    host.wait(|_| receiver.state.lock().unwrap().bytes > 0);
    let snap = host.snapshot();
    assert_eq!(snap["cast"]["effective_mode"], "live");
    assert_eq!(snap["media_output"]["pipeline_level"], "L1");
    assert_eq!(snap["media_output"]["pipeline_reason"], Value::Null);
    let uri = receiver.state.lock().unwrap().uri.clone();
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    // Playback must remain in the same generation beyond the old cutoff at
    // four media seconds. The producer leads the receiver by at most 1.9 s.
    thread::sleep(Duration::from_secs(5));
    assert_eq!(host.snapshot()["media_output"]["pipeline_level"], "L1");
    assert_eq!(receiver.state.lock().unwrap().uri, uri);
    // Live Seek restarts the producer (a new generation and URI) from the
    // keyframe before the target, never with a receiver SOAP Seek.
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    let playback = snap["playback_generation"].clone();
    let sought = Instant::now();
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":11,"playback_generation":playback}),
    )
    .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["busy"] == false
            && s["cast"]["generation"].as_u64().unwrap() > generation
            && s["media_output"]["status"] == "streaming"
    });
    assert_ne!(receiver.state.lock().unwrap().uri, uri);
    assert!(
        !receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| a == "Seek")
    );
    // The producer starts at the 10 s keyframe. The receiver plays during the
    // live start check (a sustained read takes 2 s), so the clock may be past
    // the origin by that check; it never starts at the 11 s target itself.
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    let report = trace.report();
    let start = &report.diagnostics()["cast"]["output"]["live_start"]["source_start_us"];
    let origin = start.as_i64().unwrap() as f64 / 1_000_000.0;
    assert!((9.9..=10.1).contains(&origin), "keyframe origin: {start}");
    // The clock starts at the origin and cannot run ahead of the real time
    // since the Seek (the live start check included); 0.25 s covers rounding.
    let elapsed = sought.elapsed().as_secs_f64();
    let position = snap["cast"]["position"].as_f64().unwrap();
    assert!(
        position >= origin && position <= origin + elapsed + 0.25,
        "position {position} from origin {origin} within {elapsed:.2} s"
    );
    assert_eq!(snap["media_output"]["pipeline_level"], "L1");
    assert_eq!(snap["media_output"]["pipeline_reason"], Value::Null);
}

fn set_count(receiver: &Receiver) -> usize {
    receiver
        .state
        .lock()
        .unwrap()
        .actions
        .iter()
        .filter(|a| *a == "SetAVTransportURI")
        .count()
}

fn recent_outputs() -> Vec<Value> {
    let trace = with_app(|app| Ok(app.native().cast.trace.clone().unwrap())).unwrap();
    trace.report().diagnostics()["cast"]["recent_outputs"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn tail_reading_receiver_resumes_a_dsp_restart_from_a_complete_render() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().read_tail_first = true;
    let host = Host::new();
    host.use_long_media();
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    assert_eq!(snap["media_output"]["pipeline_level"], "L1");
    assert_eq!(snap["media_output"]["file_regenerating"], false);
    assert_eq!(
        snap["media_output"]["file_settings"],
        json!({"av_offset_ms":0,"key_shift":0})
    );
    // The neutral copy is complete: its tail read succeeds and is learned.
    host.wait(|_| !receiver.state.lock().unwrap().tail_reads.is_empty());
    assert_eq!(receiver.state.lock().unwrap().tail_reads[0], (206, 188 * 4));
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    // Past the first keyframes, so the restart has a later keyframe to use.
    thread::sleep(Duration::from_secs(6));
    let before = host.snapshot();
    let seeks = |since: usize| {
        receiver.state.lock().unwrap().actions[since..]
            .iter()
            .filter(|a| *a == "Seek")
            .count()
    };
    let mark = receiver.state.lock().unwrap().actions.len();
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    host.wait(|s| s["media_output"]["file_regenerating"] == true);
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert_eq!(snap["media_output"]["file_regenerating"], false);
    assert_eq!(
        snap["media_output"]["file_settings"],
        json!({"av_offset_ms":0,"key_shift":2})
    );
    assert_eq!(snap["playback_generation"], before["playback_generation"]);
    assert_eq!(snap["queue_version"], before["queue_version"]);
    assert_eq!(snap["current_item"]["id"], before["current_item"]["id"]);
    // The regenerated L1 file was complete before SetURI: its tail is readable.
    host.wait(|_| receiver.state.lock().unwrap().tail_reads.len() >= 2);
    assert_eq!(
        *receiver.state.lock().unwrap().tail_reads.last().unwrap(),
        (206, 188 * 4)
    );
    let outputs = recent_outputs();
    let restart = &outputs.last().unwrap()["file_restart"];
    assert_eq!(restart["complete_render"], true, "{restart}");
    assert!(
        restart["compensation_ms"].as_u64().unwrap() > 0,
        "{restart}"
    );
    // This receiver reads file tails first (an IJK player): a Seek into a
    // group of the file it just started shows a broken picture. The complete
    // render is cut at the keyframe nearest the target and played from its
    // start, without a Seek.
    assert_eq!(restart["strategy"], "keyframe_cut", "{restart}");
    assert_eq!(restart["seek"], "not_needed", "{restart}");
    assert_eq!(restart["seek_attempts"], 0, "{restart}");
    let origin = restart["origin_s"].as_f64().unwrap();
    let target = restart["target_s"].as_f64().unwrap();
    assert!(origin > 0.0, "{restart}");
    assert!(
        (origin - target).abs() <= FIXTURE_GOP_S / 2.0 + 0.1,
        "nearest keyframe: {restart}"
    );
    assert_eq!(seeks(mark), 0, "no Seek after the regeneration");
    assert!(snap["cast"]["position"].as_f64().unwrap() >= origin);

    // Back to neutral: the T3 copy starts at the keyframe before the predicted
    // target, again without a Seek.
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    let mark = receiver.state.lock().unwrap().actions.len();
    host.post("/api/player/key-shift", json!({"key_shift":0}))
        .unwrap();
    host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
            && s["media_output"]["file_settings"] == json!({"av_offset_ms":0,"key_shift":0})
    });
    let outputs = recent_outputs();
    let restart = &outputs.last().unwrap()["file_restart"];
    assert_eq!(restart["strategy"], "keyframe_start", "{restart}");
    assert_eq!(restart["seek"], "not_needed", "{restart}");
    let origin = restart["origin_s"].as_f64().unwrap();
    let target = restart["target_s"].as_f64().unwrap();
    assert!(origin > 0.0, "{restart}");
    assert!(
        target >= origin && target - origin <= FIXTURE_GOP_S + 0.1,
        "keyframe before the predicted target: {restart}"
    );
    assert_eq!(seeks(mark), 0, "no Seek after the neutral copy");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn receiver_that_drops_seek_is_rebuilt_from_the_keyframe() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().ignore_seek = true;
    let host = Host::new();
    host.use_long_media();
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    // Let the sender clock move past the first keyframes.
    thread::sleep(Duration::from_secs(6));
    host.post("/api/player/key-shift", json!({"key_shift":1}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    let before = host.snapshot();
    // Back to neutral: a T3 copy from 0 needs a Seek, which this receiver drops.
    host.post("/api/player/key-shift", json!({"key_shift":0}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation + 1
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert_eq!(snap["playback_generation"], before["playback_generation"]);
    assert_eq!(snap["queue_version"], before["queue_version"]);
    assert_eq!(snap["current_item"]["id"], before["current_item"]["id"]);
    assert!(with_app(|app| Ok(app.native().cast.seek_unreliable)).unwrap());
    let outputs = recent_outputs();
    let n = outputs.len();
    let ignored = &outputs[n - 2]["file_restart"];
    assert_eq!(ignored["strategy"], "seek", "{ignored}");
    assert_eq!(ignored["seek"], "ignored", "{ignored}");
    assert_eq!(ignored["seek_attempts"], 2, "{ignored}");
    assert_eq!(ignored["origin_s"], 0.0, "{ignored}");
    assert_rebuilt_within_gop(ignored, &outputs[n - 1]["file_restart"]);
    // The rebuilt file needs no Seek: only the two dropped ones were sent.
    assert_eq!(
        receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter(|a| *a == "Seek")
            .count(),
        2
    );

    // A new explicit connection learns Seek behavior again.
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
    receiver.state.lock().unwrap().ignore_seek = false;
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    assert!(!with_app(|app| Ok(app.native().cast.seek_unreliable)).unwrap());
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    thread::sleep(Duration::from_secs(4));
    host.post("/api/player/key-shift", json!({"key_shift":1}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    host.post("/api/player/key-shift", json!({"key_shift":0}))
        .unwrap();
    host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    let outputs = recent_outputs();
    let restart = &outputs.last().unwrap()["file_restart"];
    assert_eq!(restart["strategy"], "seek", "{restart}");
    assert_eq!(restart["seek"], "verified", "{restart}");
}

/// keyframes-30s.mp4 has two-second closed GOPs.
const FIXTURE_GOP_S: f64 = 2.0;

/// The rebuilt file starts at the keyframe before a target that includes
/// the preparation time, and is at least the target the dropped Seek aimed at.
fn assert_rebuilt_within_gop(failed: &Value, rebuilt: &Value) {
    assert_eq!(rebuilt["strategy"], "rebuild", "{rebuilt}");
    assert_eq!(rebuilt["seek"], "not_needed", "{rebuilt}");
    let target = rebuilt["target_s"].as_f64().unwrap();
    let origin = rebuilt["origin_s"].as_f64().unwrap();
    assert!(origin > 0.0, "{rebuilt}");
    assert!(
        target >= origin && target - origin <= FIXTURE_GOP_S + 0.1,
        "rebuilt origin within one GOP before the target: {rebuilt}"
    );
    assert!(
        rebuilt["compensation_ms"].as_u64().unwrap() > 0,
        "{rebuilt}"
    );
    assert!(
        target >= failed["target_s"].as_f64().unwrap(),
        "{failed} {rebuilt}"
    );
}

/// A Seek that cannot be trusted (RelTime stuck at an old, later position;
/// a refused Seek request; a receiver that is not PLAYING within the wait)
/// rebuilds once at the compensated target instead of committing a wrong clock.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn file_restart_seek_failures_rebuild_at_the_compensated_target() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for (case, expected) in [
        ("stale", "ignored"),
        ("fault", "request_failed"),
        ("transitioning", "not_playing"),
    ] {
        let receiver = Receiver::new();
        let host = Host::new();
        host.use_long_media();
        host.connect_file(receiver.renderer());
        let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
        let generation = snap["cast"]["generation"].as_u64().unwrap();
        thread::sleep(Duration::from_secs(6));
        host.post("/api/player/key-shift", json!({"key_shift":1}))
            .unwrap();
        let snap = host.wait(|s| {
            s["cast"]["generation"].as_u64().unwrap() > generation
                && s["cast"]["busy"] == false
                && s["media_output"]["status"] == "streaming"
        });
        let generation = snap["cast"]["generation"].as_u64().unwrap();
        let first_action = {
            let mut state = receiver.state.lock().unwrap();
            match case {
                // Later than target + played time (4 s check) + tolerance.
                "stale" => state.overshoot_seek = Some(15),
                "fault" => state.fault_on = Some("Seek"),
                _ => state.transitioning_for = Some(Duration::from_secs(7)),
            }
            state.actions.len()
        };
        // Back to neutral: a T3 copy from 0 that needs a Seek.
        host.post("/api/player/key-shift", json!({"key_shift":0}))
            .unwrap();
        host.wait(|s| {
            s["cast"]["generation"].as_u64().unwrap() > generation + 1
                && s["cast"]["busy"] == false
                && s["media_output"]["status"] == "streaming"
        });
        assert!(
            with_app(|app| Ok(app.native().cast.seek_unreliable)).unwrap(),
            "{case}"
        );
        let outputs = recent_outputs();
        let n = outputs.len();
        let failed = &outputs[n - 2]["file_restart"];
        assert_eq!(failed["strategy"], "seek", "{case}: {failed}");
        assert_eq!(failed["seek"], expected, "{case}: {failed}");
        assert_rebuilt_within_gop(failed, &outputs[n - 1]["file_restart"]);
        // SOAP Seeks sent: two dropped ones, one refused, none before PLAYING;
        // the rebuilt file is never sought.
        let seeks = receiver.state.lock().unwrap().actions[first_action..]
            .iter()
            .filter(|a| *a == "Seek")
            .count();
        let expected_seeks = match case {
            "stale" => 2,
            "fault" => 1,
            _ => 0,
        };
        assert_eq!(seeks, expected_seeks, "{case}");
        assert_eq!(failed["seek_attempts"], expected_seeks, "{case}: {failed}");
        // A Seek offset is recorded only when a Seek was sent.
        assert_eq!(
            failed["seek_offset_ms"].as_u64().unwrap() > 0,
            expected_seeks > 0,
            "{case}: {failed}"
        );
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle");
    }
}

/// Clears a test hook flag when the test ends, even on failure.
struct HookGuard(&'static AtomicBool);
impl Drop for HookGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A settled DSP restart's compensation belongs to its program. The restart is
/// held after the old output ended and before the new one is prepared (where
/// the earlier session timestamp was still waiting to be taken); the song
/// changes there, and the next song starts at 0 without the held time.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn settings_restart_compensation_does_not_carry_into_the_next_song() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    host.use_long_media();
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    let item = snap["current_item"]["id"].clone();
    thread::sleep(Duration::from_secs(6));
    worker::TEST_RESTART_HELD.store(false, Ordering::Release);
    worker::TEST_HOLD_RESTART.store(true, Ordering::Release);
    let hold = HookGuard(&worker::TEST_HOLD_RESTART);
    host.post("/api/player/key-shift", json!({"key_shift":1}))
        .unwrap();
    host.wait(|_| worker::TEST_RESTART_HELD.load(Ordering::Acquire));
    let held = host.snapshot();
    // Cast controls are refused while the restart is in flight; a playlist
    // edit is not. Removing the current song promotes the next one (R7).
    host.post(
        "/api/playlist/remove",
        json!({"item_id":item,"expected_queue_version":held["queue_version"]}),
    )
    .unwrap();
    host.wait(|s| s["current_item"]["id"] != item);
    // Time an old restart timestamp would have added to the next song.
    thread::sleep(Duration::from_secs(3));
    drop(hold);
    let snap = host.wait(|s| {
        s["current_item"]["id"] != item
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert!(
        snap["media_output"]["position"].as_f64().unwrap() < 2.0,
        "{}",
        snap["media_output"]
    );
    let outputs = recent_outputs();
    let restart = &outputs.last().unwrap()["file_restart"];
    assert!(
        restart.is_null() || restart["compensation_ms"] == 0,
        "{restart}"
    );
}

/// A complete render for a tail-reading receiver is cancelled by a song
/// change: the held render exits through its own stop flag, and the old
/// program's file never reaches the receiver.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn song_change_cancels_a_complete_render_before_its_uri_is_sent() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().read_tail_first = true;
    let host = Host::new();
    host.use_long_media();
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    let item = snap["current_item"]["id"].clone();
    host.wait(|_| !receiver.state.lock().unwrap().tail_reads.is_empty());
    thread::sleep(Duration::from_secs(4));
    assert_eq!(media::TEST_RUNNING_RENDERS.load(Ordering::Acquire), 0);
    media::TEST_HOLD_COMPLETE_RENDER.store(true, Ordering::Release);
    let hold = HookGuard(&media::TEST_HOLD_COMPLETE_RENDER);
    let sets = set_count(&receiver);
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    // The settled edit starts a complete L1 render, held at its first data.
    host.wait(|_| media::TEST_RUNNING_RENDERS.load(Ordering::Acquire) == 1);
    let held = host.snapshot();
    host.post(
        "/api/playlist/remove",
        json!({"item_id":item,"expected_queue_version":held["queue_version"]}),
    )
    .unwrap();
    // Still held: only the attempt's stop flag can end the render.
    let deadline = Instant::now() + Duration::from_secs(5);
    while media::TEST_RUNNING_RENDERS.load(Ordering::Acquire) != 0 {
        assert!(
            Instant::now() < deadline,
            "the superseded render kept running"
        );
        thread::sleep(Duration::from_millis(20));
    }
    drop(hold);
    let snap = host.wait(|s| {
        s["current_item"]["id"] != item
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert_eq!(snap["media_output"]["file_applied"], Value::Null);
    // Only the new song's file was sent after the edit.
    assert_eq!(set_count(&receiver), sets + 1);
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn file_mode_regenerates_dsp_edits_once_and_defers_them_while_paused() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    let host = Host::new();
    host.use_video("long-gop-12s.mp4");
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    assert_eq!(snap["cast"]["effective_mode"], "file");
    // The ten-second GOP stays eligible for regeneration with DSP.
    assert_eq!(snap["media_output"]["pipeline_level"], "L1");
    assert_eq!(snap["media_output"]["pipeline_reason"], Value::Null);
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    let sets = set_count(&receiver);
    host.post("/api/player/key-shift", json!({"key_shift":1}))
        .unwrap();
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert_eq!(set_count(&receiver), sets + 1, "one settled regeneration");
    let first = snap["media_output"]["file_applied"].clone();
    assert_eq!(first["key_shift"], 2, "{first}");
    assert_eq!(first["item_id"], snap["current_item"]["id"], "{first}");
    assert_eq!(snap["media_output"]["pipeline_level"], "L1");
    assert_eq!(snap["media_output"]["pipeline_reason"], Value::Null);
    // The growing render starts at the keyframe before the position: the
    // receiver is not seeked into it.
    assert!(
        !receiver
            .state
            .lock()
            .unwrap()
            .actions
            .iter()
            .any(|a| a == "Seek")
    );
    // Paused: the edit waits for Play instead of replaying the receiver.
    host.command("pause");
    let paused = host.snapshot()["cast"]["generation"].as_u64().unwrap();
    let sets = set_count(&receiver);
    host.post("/api/player/key-shift", json!({"key_shift":0}))
        .unwrap();
    thread::sleep(Duration::from_millis(2500));
    let snap = host.snapshot();
    assert_eq!(snap["cast"]["generation"].as_u64().unwrap(), paused);
    assert_eq!(snap["cast"]["is_paused"], true);
    assert_eq!(set_count(&receiver), sets);
    // Nothing was committed while paused: the earlier confirmation stands.
    assert_eq!(snap["media_output"]["file_applied"], first);
    host.command("play");
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > paused
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert_eq!(snap["cast"]["is_paused"], false);
    assert_eq!(set_count(&receiver), sets + 1);
    // Play rebuilt with the edit made while paused: a new confirmation.
    let applied = &snap["media_output"]["file_applied"];
    assert_eq!(applied["key_shift"], 0, "{applied}");
    assert!(
        applied["sequence"].as_u64().unwrap() > first["sequence"].as_u64().unwrap(),
        "{applied}"
    );
    // A song change retires it.
    host.post(
        "/api/player/next",
        json!({"playback_generation":snap["playback_generation"]}),
    )
    .unwrap();
    let next = host.wait(|s| {
        s["current_item"]["id"] != snap["current_item"]["id"]
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert_eq!(next["media_output"]["file_applied"], Value::Null);
}

// Hold the global AppState test lock while using this fixture. The native T3
// producer and receiver remain real; only the L1 capability result is replaced.
struct WithoutL1;

impl WithoutL1 {
    fn new() -> Self {
        assert!(!media::TEST_L1_UNAVAILABLE.swap(true, Ordering::AcqRel));
        Self
    }
}

impl Drop for WithoutL1 {
    fn drop(&mut self) {
        media::TEST_L1_UNAVAILABLE.store(false, Ordering::Release);
    }
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file mux and HTTP endpoint"]
fn file_mode_without_l1_keeps_t3_and_rejects_dsp_edits() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _without_l1 = WithoutL1::new();
    let receiver = Receiver::new();
    let host = Host::new();
    host.use_video("long-gop-12s.mp4");
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    assert_eq!(snap["cast"]["effective_mode"], "file");
    assert_eq!(snap["media_output"]["pipeline_level"], "L0");
    assert_eq!(snap["media_output"]["pipeline_reason"], "l1_unavailable");
    assert_eq!(
        host.post("/api/player/key-shift", json!({"key_shift":2}))
            .unwrap_err()
            .code,
        "cast_setting_unavailable"
    );
}

fn with_l0_file_tracks(check: impl FnOnce(&Host, &Receiver, &Value)) {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _without_l1 = WithoutL1::new();
    let receiver = Receiver::new();
    let host = Host::with_initial_storage(30, None, true);
    host.use_video("long-gop-12s.mp4");
    host.connect_file(receiver.renderer());
    let before = host.wait(|s| s["media_output"]["audio_track_switch"] == "remux");
    check(&host, &receiver, &before);
}

fn track_file_bytes(receiver: &Receiver) -> Vec<u8> {
    let uri = receiver.state.lock().unwrap().uri.clone().unwrap();
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .build()
        .unwrap()
        .get(uri)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .unwrap()
        .to_vec()
}

fn select_file_part(host: &Host, before: &Value, variant: &str) -> Result<Value, ApiError> {
    let item = &before["current_item"];
    host.post("/api/player/audio-variant", json!({"item_id":item["id"],"expected_item_incarnation_id":item["item_incarnation_id"],"variant_id":variant}))
}

fn pause_before_track_switch(host: &Host) {
    host.command("pause");
    host.wait(|s| {
        s["media_output"]["status"] == "paused"
            && s["media_output"]["audio_track_switch"] == "remux"
    });
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file mux and HTTP endpoint"]
fn l0_file_track_commit_requires_receiver_delivery_and_rejected_uri_restores_old_track() {
    with_l0_file_tracks(|host, receiver, before| {
        let original_bytes = track_file_bytes(receiver);
        let select = |variant| select_file_part(host, before, variant);
        let original = receiver.state.lock().unwrap().uri.clone();
        assert_eq!(select("missing").unwrap_err().code, "cast_track_not_cached");
        assert_eq!(
            host.snapshot()["playback_generation"],
            before["playback_generation"]
        );
        receiver.state.lock().unwrap().reject_next_sets = 2;
        select("alternate").unwrap();
        let rolled_back = host.wait(|s| {
            s["cast"]["error_code"] == "cast_track_rejected" && s["cast"]["busy"] == false
        });
        assert_eq!(
            rolled_back["current_item"]["selected_audio_variant_id"],
            "p1"
        );
        assert_eq!(
            rolled_back["playback_generation"],
            before["playback_generation"]
        );
        assert_eq!(
            rolled_back["media_output"]["last_error"],
            "cast_track_rejected"
        );
        assert_ne!(receiver.state.lock().unwrap().uri, original);
        assert_eq!(track_file_bytes(receiver), original_bytes);
        assert!(
            receiver
                .state
                .lock()
                .unwrap()
                .actions
                .iter()
                .any(|a| a == "Seek")
        );
    });
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file mux and HTTP endpoint"]
fn l0_file_track_two_missed_deliveries_restore_original_body_and_selection() {
    with_l0_file_tracks(|host, receiver, before| {
        let original_bytes = track_file_bytes(receiver);
        let select = |variant| select_file_part(host, before, variant);
        pause_before_track_switch(host);
        let baseline = receiver.state.lock().unwrap().set_uris.len();
        receiver.state.lock().unwrap().skip_pulls = 2;
        select("alternate").unwrap();
        host.wait(|s| s["media_output"]["audio_track_switch"] == "switching");
        assert_eq!(
            with_app(|app| app.native_snapshot(false)).unwrap()["media_output"]["audio_track_switch"],
            "switching"
        );
        assert_eq!(select("alternate").unwrap_err().code, "cast_track_pending");
        let restored = host.wait(|s| {
            s["media_output"]["last_error"] == "cast_track_no_delivery"
                && s["cast"]["busy"] == false
        });
        assert_eq!(restored["media_output"]["status"], "paused");
        assert_eq!(restored["current_item"]["selected_audio_variant_id"], "p1");
        assert_eq!(
            restored["playback_generation"],
            before["playback_generation"]
        );
        assert_eq!(track_file_bytes(receiver), original_bytes);
        assert_eq!(receiver.state.lock().unwrap().state, "PAUSED_PLAYBACK");
        let state = receiver.state.lock().unwrap();
        let uris = &state.set_uris[baseline..];
        assert_eq!(uris.len(), 3);
        assert_eq!(uris[0], uris[1]);
        assert_ne!(uris[1], uris[2]);
    });
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file mux and HTTP endpoint"]
fn l0_file_track_retry_seeks_and_pauses_without_intervening_queries() {
    with_l0_file_tracks(|host, receiver, before| {
        pause_before_track_switch(host);
        host.post("/api/cast/command", json!({"action":"seek-absolute","playback_generation":before["playback_generation"],"target_seconds":5})).unwrap();
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["position"] == 5.0);
        let mark = {
            let mut r = receiver.state.lock().unwrap();
            r.skip_pulls = 1;
            r.actions.len()
        };
        select_file_part(host, before, "alternate").unwrap();
        let switched = host.wait(|s| {
            s["current_item"]["selected_audio_variant_id"] == "alternate"
                && s["cast"]["busy"] == false
        });
        assert_eq!(switched["media_output"]["status"], "paused");
        assert_eq!(switched["cast"]["position"], 5.0);
        let r = receiver.state.lock().unwrap();
        assert_eq!(r.state, "PAUSED_PLAYBACK");
        assert_eq!(r.position, 5);
        let calls = &r.actions[mark..];
        let start = calls.iter().position(|a| a == "GetProtocolInfo").unwrap();
        let pause = calls.iter().position(|a| a == "Pause").unwrap();
        assert_eq!(
            &calls[start..=pause],
            [
                "GetProtocolInfo",
                "Stop",
                "GetTransportInfo",
                "SetAVTransportURI",
                "Play",
                "Stop",
                "GetTransportInfo",
                "SetAVTransportURI",
                "Play",
                "Seek",
                "Pause"
            ]
        );
    });
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file mux and HTTP endpoint"]
fn l0_file_track_playing_seeks_before_learning_rewritten_uri() {
    with_l0_file_tracks(|host, receiver, before| {
        host.post("/api/cast/command", json!({"action":"seek-absolute","playback_generation":before["playback_generation"],"target_seconds":5})).unwrap();
        host.wait(|s| {
            s["cast"]["busy"] == false && s["cast"]["position"].as_f64().is_some_and(|p| p >= 5.0)
        });
        let mark = {
            let mut r = receiver.state.lock().unwrap();
            r.rewrite_on_next_set = Some("http://rewritten.invalid/new-track".into());
            r.actions.len()
        };
        select_file_part(host, before, "alternate").unwrap();
        let switched = host.wait(|s| {
            s["current_item"]["selected_audio_variant_id"] == "alternate"
                && s["cast"]["busy"] == false
        });
        assert_eq!(switched["media_output"]["status"], "streaming");
        {
            let r = receiver.state.lock().unwrap();
            let calls = &r.actions[mark..];
            let start = calls.iter().position(|a| a == "GetProtocolInfo").unwrap();
            let read = calls
                .iter()
                .enumerate()
                .skip(start)
                .find(|(_, a)| *a == "GetPositionInfo")
                .unwrap()
                .0;
            assert_eq!(
                &calls[start..=read],
                [
                    "GetProtocolInfo",
                    "Stop",
                    "GetTransportInfo",
                    "SetAVTransportURI",
                    "Play",
                    "Seek",
                    "GetTransportInfo",
                    "GetPositionInfo"
                ]
            );
        }
        host.wait(|_| {
            api::dispatch(
                &host.context,
                &host.identity,
                true,
                &Method::GET,
                "/api/cast/report",
                "",
                json!({}),
            )
            .unwrap()["diagnostics"]["cast"]["session_evidence"]["uri_relation"]
                == "alias"
        });
    });
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file mux and HTTP endpoint"]
fn l0_file_track_first_delivery_missed_retry_commits_new_body_and_selection() {
    with_l0_file_tracks(|host, receiver, before| {
        let original_bytes = track_file_bytes(receiver);
        let select = |variant| select_file_part(host, before, variant);
        pause_before_track_switch(host);
        let baseline = receiver.state.lock().unwrap().set_uris.len();
        let retry_start = {
            let mut state = receiver.state.lock().unwrap();
            state.skip_pulls = 1;
            state.actions.len()
        };
        select("alternate").unwrap();
        let after = host.wait(|s| {
            s["current_item"]["selected_audio_variant_id"] == "alternate"
                && s["cast"]["busy"] == false
        });
        assert_eq!(after["current_item"]["id"], before["current_item"]["id"]);
        assert_eq!(
            after["playback_generation"].as_u64().unwrap(),
            before["playback_generation"].as_u64().unwrap() + 1
        );
        assert_eq!(after["media_output"]["pipeline_level"], "L0");
        assert_eq!(after["media_output"]["status"], "paused");
        assert_eq!(receiver.state.lock().unwrap().state, "PAUSED_PLAYBACK");
        assert_ne!(track_file_bytes(receiver), original_bytes);
        {
            let state = receiver.state.lock().unwrap();
            let uris = &state.set_uris[baseline..];
            assert_eq!(uris.len(), 2);
            assert_eq!(uris[0], uris[1]);
            assert_eq!(
                state.actions[retry_start..]
                    .windows(4)
                    .filter(|a| *a == ["Stop", "GetTransportInfo", "SetAVTransportURI", "Play"])
                    .count(),
                2
            );
        }
        assert_eq!(after["playlist"], before["playlist"]);
        assert_eq!(after["queue_version"], before["queue_version"]);
        // This receiver accepts the new file but rejects REL_TIME for every URI.
        host.post("/api/cast/command", json!({"action":"seek-absolute","playback_generation":after["playback_generation"],"target_seconds":5})).unwrap();
        host.wait(|s| s["cast"]["busy"] == false && s["cast"]["position"] == 5.0);
        let start = {
            let mut state = receiver.state.lock().unwrap();
            state.fault_on = Some("Seek");
            state.actions.len()
        };
        select("p1").unwrap();
        let switched = host.wait(|s| {
            s["current_item"]["selected_audio_variant_id"] == "p1" && s["cast"]["busy"] == false
        });
        assert_eq!(switched["cast"]["position"], 0.0);
        assert_eq!(switched["media_output"]["status"], "paused");
        assert_eq!(switched["cast"]["connected"], true);
        let state = receiver.state.lock().unwrap();
        assert!(
            state.actions[start..].windows(6).any(|a| a
                == [
                    "Stop",
                    "GetTransportInfo",
                    "SetAVTransportURI",
                    "Play",
                    "Seek",
                    "Pause"
                ]),
            "{:?}",
            &state.actions[start..]
        );
    });
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real T3 and a held SOAP query"]
fn l0_file_track_does_not_publish_after_current_is_replaced_during_capability_query() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _without_l1 = WithoutL1::new();
    let host = Host::with_initial_storage(30, None, true);
    let receiver = Receiver::new();
    host.connect_file(receiver.renderer());
    let before = host.wait(|s| s["media_output"]["audio_track_switch"] == "remux");
    let sets = set_count(&receiver);
    receiver.query_hold.store(true, Ordering::Release);
    host.post(
        "/api/player/audio-variant",
        json!({
            "item_id":before["current_item"]["id"],
            "expected_item_incarnation_id":before["current_item"]["item_incarnation_id"],
            "variant_id":"alternate",
        }),
    )
    .unwrap();
    let negotiating =
        host.wait(|_| with_app(|app| Ok(app.native().cast.capability_probe_running)).unwrap());
    assert_eq!(
        negotiating["cast"]["generation"], before["cast"]["generation"],
        "the original file is still published"
    );
    host.post(
        "/api/playlist/remove",
        json!({"item_id":before["current_item"]["id"]}),
    )
    .unwrap();
    receiver.query_hold.store(false, Ordering::Release);
    let next = host.wait(|s| {
        s["current_item"]["id"] == "song-two" && s["media_output"]["audio_track_switch"] == "remux"
    });
    assert_eq!(set_count(&receiver), sets + 1, "only the new song was sent");
    assert_eq!(
        next["cast"]["generation"].as_u64().unwrap(),
        before["cast"]["generation"].as_u64().unwrap() + 1
    );
    assert_eq!(
        next["playback_generation"].as_u64().unwrap(),
        before["playback_generation"].as_u64().unwrap() + 1
    );
}

#[path = "platform_tests.rs"]
mod platform_tests;
#[path = "tests_round1.rs"]
mod round1;

#[path = "self_test/scenarios.rs"]
mod self_test_scenarios;

/// The Host's paused scrub reaches Rust only through a status receipt.
#[test]
fn review_round2_host_page_paused_seek_during_backoff_keeps_the_new_position() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let snapshot = host.snapshot();
    let generation = snapshot["playback_generation"].as_u64().unwrap();
    let item = &snapshot["current_item"];
    host.post("/api/player/claim-program", json!({"playback_generation":generation,"item_incarnation_id":item["item_incarnation_id"],"artifact_set_id":item["artifact_set_id"]})).unwrap();
    with_app(|app| {
        let state = &mut app.native().cast;
        state.operation = 12;
        state.playback_generation = generation;
        state.owns_playback = true;
        state.output_enabled = true;
        state.connected = true;
        state.selected = Some("receiver".into());
        state.position = 21.0;
        Ok(())
    })
    .unwrap();
    worker::restore(12, Some("cast_receiver_unreachable".into()));
    assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
    let report =
        |sequence, position| {
            host.post("/api/player/status", json!({
            "playback_generation":generation,"item_id":item["id"],"status_sequence":sequence,
            "observed_phase":"paused","is_paused":true,
            "play_intent":false,"current_time":position,"duration":120
        })).unwrap()
        };
    report(1, 0.0);
    assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
    for _ in 0..2 {
        let seq = host.snapshot()["player_control_command"]["seq"].clone();
        host.post("/api/player/control-ack", json!({"seq":seq}))
            .unwrap();
    }
    report(2, 21.0);
    report(3, 20.0);
    report(4, 22.0);
    assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
    // The user drags the Host progress bar while paused (app.js local branch of
    // handlePresentationHostControl / native video controls): no
    // /api/player/control request, only the new observed position.
    report(5, 50.0);
    assert!(host.snapshot()["cast"]["auto_reconnect"].is_null());
    worker::restore(12, Some("cancelled".into()));
    let local = host.snapshot();
    assert_eq!(local["player_status"]["current_time"], 50.0);
    assert_eq!(local["player_status"]["is_paused"], true);
    assert!(local["player_control_command"].is_null());
}

/// Review round 3 (A-F1 follow-up) repro: the Host posts its status and the
/// handback ACK from the same tick on separate connections, so Rust can accept
/// a report sampled before the handback seek (the paused-muted position kept
/// during casting) after the ACK. Without first seeing the Host reach the
/// handback point, that stale sample reads as a user scrub and ends recovery.
#[test]
fn review_round3_stale_pre_handback_report_after_ack_keeps_reconnect() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let snapshot = host.snapshot();
    let generation = snapshot["playback_generation"].as_u64().unwrap();
    let item = &snapshot["current_item"];
    host.post("/api/player/claim-program", json!({"playback_generation":generation,"item_incarnation_id":item["item_incarnation_id"],"artifact_set_id":item["artifact_set_id"]})).unwrap();
    with_app(|app| {
        let state = &mut app.native().cast;
        state.operation = 12;
        state.playback_generation = generation;
        state.owns_playback = true;
        state.output_enabled = true;
        state.connected = true;
        state.selected = Some("receiver".into());
        state.position = 21.0;
        Ok(())
    })
    .unwrap();
    worker::restore(12, Some("cast_receiver_unreachable".into()));
    for _ in 0..2 {
        let seq = host.snapshot()["player_control_command"]["seq"].clone();
        host.post("/api/player/control-ack", json!({"seq":seq}))
            .unwrap();
    }
    let report =
        |sequence, position| {
            host.post("/api/player/status", json!({
            "playback_generation":generation,"item_id":item["id"],"status_sequence":sequence,
            "observed_phase":"paused","is_paused":true,
            "play_intent":false,"current_time":position,"duration":120
        }))
        };
    // Sampled before the seek was applied, delivered after the ACK.
    report(1, 3.0).unwrap();
    assert_eq!(
        host.snapshot()["cast"]["auto_reconnect"]["attempt"],
        1,
        "a pre-handback sample ended automatic recovery"
    );
    report(3, 21.0).unwrap();
    assert_eq!(report(2, 3.0).unwrap_err().code, "stale_status");
    assert_eq!(host.snapshot()["cast"]["auto_reconnect"]["attempt"], 1);
    report(4, 50.0).unwrap();
    let local = host.snapshot();
    assert!(local["cast"]["auto_reconnect"].is_null());
    assert_eq!(local["player_status"]["current_time"], 50.0);
    assert_eq!(local["player_status"]["is_paused"], true);
}

#[test]
fn remote_mode_admission_is_rechecked_under_the_output_mutation_lock() {
    let _global = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    // Deterministically interleave after the HTTP dispatch's first guard. The
    // actual route below must not rely on that now-obsolete admission.
    with_app(|app| app.native_remote_mode_guard()).unwrap();
    let document = "a".repeat(32);
    let lease=with_app(|app| {
        let snapshot=app.native_snapshot(true)?;
        app.native_remote_mode(&host.identity,&json!({"action":"begin","document_id":document,"attempt_id":"c".repeat(32),
            "state_epoch":snapshot["state_epoch"],"playback_generation":snapshot["playback_generation"],"item_id":snapshot["current_item"]["id"]}))
    }).unwrap();
    let before = host.snapshot()["cast"].clone();
    for path in [
        "/api/cast/discover",
        "/api/cast/command",
        "/api/cast/self-test/start",
    ] {
        let error = route(
            &host.context,
            &host.identity,
            &Method::POST,
            path,
            &json!({}),
        )
        .unwrap_err();
        assert_eq!(error.code, "host_remote_mode", "{path}");
        assert_eq!(host.snapshot()["cast"], before, "{path}");
    }
    let error = super::super::purek::route(
        &host.context,
        &Method::POST,
        "/api/purek/prepare",
        &json!({"url":"http://192.168.1.8:8200/renderer/device.xml"}),
    )
    .unwrap_err();
    assert_eq!(error.code, "host_remote_mode");
    assert_eq!(host.snapshot()["cast"], before);
    let error = super::super::native_output::controller::command(
        &host.identity,
        &json!({"target":"native"}),
    )
    .unwrap_err();
    assert_eq!(error.code, "host_remote_mode");
    let automatic_volume = host.snapshot()["automatic_volume"].clone();
    let error =
        super::super::automatic_volume::command(&host.identity, &json!({"action":"resume"}))
            .unwrap_err();
    assert_eq!(error.code, "host_remote_mode");
    assert_eq!(host.snapshot()["automatic_volume"], automatic_volume);
    with_app(|app| {
        app.native_remote_mode(
            &host.identity,
            &json!({"action":"end","document_id":document,"lease_id":lease["lease_id"]}),
        )
    })
    .unwrap();
}

/// Live start verdicts: threshold, sustained readers and receivers that read
/// open-ended (Pure K, ordinary DLNA renderers) are never churn.
#[test]
fn live_start_verdict_matrix() {
    use crate::dlna::cast_http::LiveConsumptionFacts;
    use std::time::Duration;
    let facts = |churned, active, sustained| LiveConsumptionFacts {
        requests: churned + active,
        bounded_ranges: churned,
        short_closes: churned,
        churned,
        active,
        sustained,
    };
    let grace = Duration::from_millis(2500);
    let at = Some(Duration::ZERO);
    // One below the limit keeps watching; the limit with no open read decides.
    assert_eq!(worker::live_verdict(&facts(19, 0, false), at), None);
    assert_eq!(
        worker::live_verdict(&facts(20, 0, false), at),
        Some("range_churn")
    );
    // Twenty probes, then a reader that is still open: wait for it.
    assert_eq!(worker::live_verdict(&facts(20, 1, false), at), None);
    assert_eq!(
        worker::live_verdict(&facts(20, 1, true), at),
        Some("sustained")
    );
    // An open read that never became sustained within the grace: churn.
    assert_eq!(
        worker::live_verdict(&facts(20, 1, false), Some(grace)),
        Some("range_churn")
    );
    // A sustained reader wins even after many probes.
    assert_eq!(
        worker::live_verdict(&facts(40, 0, true), Some(grace)),
        Some("sustained")
    );
    // Pure K and ordinary renderers: open-ended requests, short reconnects
    // without bounded windows, probes closed before media bytes. None churn.
    let open_reader = LiveConsumptionFacts {
        requests: 30,
        bounded_ranges: 0,
        short_closes: 30,
        churned: 0,
        active: 1,
        sustained: false,
    };
    assert_eq!(worker::live_verdict(&open_reader, Some(grace)), None);
    let mixed = LiveConsumptionFacts {
        requests: 40,
        bounded_ranges: 25,
        short_closes: 25,
        churned: 10,
        active: 0,
        sustained: false,
    };
    assert_eq!(worker::live_verdict(&mixed, Some(grace)), None);
    // Without a recorded churn start the limit alone does not decide.
    assert_eq!(worker::live_verdict(&facts(20, 0, false), None), None);
}

#[test]
fn seek_verification_bounds_reltime_on_both_sides() {
    // Played 2 s since an 8 s Seek: 5..=13 s is applied.
    assert!(worker::seek_applied(8.0, 8.0, 2.0));
    assert!(worker::seek_applied(5.0, 8.0, 2.0));
    assert!(worker::seek_applied(13.0, 8.0, 2.0));
    assert!(
        !worker::seek_applied(4.9, 8.0, 2.0),
        "still at the file start"
    );
    assert!(
        !worker::seek_applied(13.1, 8.0, 2.0),
        "beyond the played time"
    );
    assert!(!worker::seek_applied(150.0, 8.0, 2.0), "old file position");
}

#[tokio::test]
async fn attempt_stop_follows_its_cancellation_and_the_connection() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let connection = Arc::new(AtomicBool::new(false));
    let cancel = CancellationToken::new();
    let flag = worker::attempt_stop(&cancel, &connection);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!flag.load(Ordering::Acquire));
    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(1), async {
        while !flag.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a cancelled attempt stops its render");
    let flag = worker::attempt_stop(&CancellationToken::new(), &connection);
    connection.store(true, Ordering::Release);
    tokio::time::timeout(Duration::from_secs(1), async {
        while !flag.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a stopped connection stops the render");
}

#[test]
fn position_start_stays_before_the_actual_media_end() {
    let media = Some((0, 30_000_000));
    assert_eq!(media::position_start_us(12.5, media), 12_500_000);
    // At or past the end (a compensated target, or a listed duration longer
    // than the file): the final second, never the song from 0.
    assert_eq!(media::position_start_us(30.0, media), 29_000_000);
    assert_eq!(media::position_start_us(41.3, media), 29_000_000);
    // A source that starts later keeps the same margin before its end.
    assert_eq!(
        media::position_start_us(80.0, Some((2_000_000, 30_000_000))),
        31_000_000
    );
    // Without media facts the target is used as is.
    assert_eq!(media::position_start_us(7.0, None), 7_000_000);
    // Very short media (about 1 s, starting at 21 ms): the end clamp reaches
    // back to its first second, which is the ordinary file from 0, not a file
    // whose origin would shift every Seek target by 21 ms.
    assert_eq!(media::position_start_us(37.0, Some((21_000, 1_000_000))), 0);
    assert_eq!(media::position_start_us(37.0, Some((21_000, 1_019_000))), 0);
    // A target within the first second of longer media starts from 0 too.
    assert_eq!(media::position_start_us(0.5, Some((0, 30_000_000))), 0);
    assert_eq!(
        media::position_start_us(1.0, Some((0, 30_000_000))),
        1_000_000
    );
}

/// A rebuild near the end of a song (the compensated target passes the actual
/// file end because the receiver dropped two Seeks, taking longer than the
/// remaining seconds) starts at the final keyframe, not at 0, and keeps the
/// connection and the current song.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn rebuild_past_the_media_end_starts_at_the_final_keyframe() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().ignore_seek = true;
    let host = Host::new();
    // 30 s of media while the item lists 120 s.
    host.use_long_media();
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    let item = snap["current_item"]["id"].clone();
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    host.post("/api/player/key-shift", json!({"key_shift":1}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    // The receiver reports a position two seconds before the media end.
    receiver.state.lock().unwrap().position = 28;
    host.wait(|s| s["cast"]["position"].as_f64().unwrap() >= 27.5);
    host.post("/api/player/key-shift", json!({"key_shift":0}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation + 1
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    let outputs = recent_outputs();
    let n = outputs.len();
    let failed = &outputs[n - 2]["file_restart"];
    assert_eq!(failed["seek"], "ignored", "{failed}");
    let rebuilt = &outputs[n - 1]["file_restart"];
    assert_eq!(rebuilt["strategy"], "rebuild", "{rebuilt}");
    let origin = rebuilt["origin_s"].as_f64().unwrap();
    let target = rebuilt["target_s"].as_f64().unwrap();
    // keyframes-30s.mp4: the last keyframe before 29 s is at 28 s.
    assert!((26.0..30.0).contains(&origin), "final keyframe: {rebuilt}");
    assert!(target <= 30.1 && target >= origin, "{rebuilt}");
    assert!(snap["cast"]["position"].as_f64().unwrap() >= origin);
    assert_eq!(snap["cast"]["connected"], true);
    assert_eq!(snap["current_item"]["id"], item, "no extra advance");
    // The URI the receiver got is the rebuilt file, and no Seek followed it.
    let state = receiver.state.lock().unwrap();
    assert_eq!(state.actions.iter().filter(|a| *a == "Seek").count(), 2);
}

#[test]
fn a_rebuild_from_zero_is_rejected_only_past_the_seek_tolerance() {
    // Within 3 s the first keyframe (0 s) is an acceptable start.
    assert!(!worker::rebuild_lost_target(Some(3.0), 0.0));
    assert!(worker::rebuild_lost_target(Some(3.001), 0.0));
    assert!(worker::rebuild_lost_target(Some(40.0), 0.0));
    assert!(!worker::rebuild_lost_target(Some(40.0), 28.0));
    assert!(!worker::rebuild_lost_target(None, 0.0));
}

#[test]
fn playback_controls_during_recovery_report_it_and_offer_local_or_retry() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
    let operation = with_app(|app| {
        let state = &mut app.native().cast;
        state.operation += 1;
        state.playback_generation = generation;
        state.owns_playback = true;
        state.output_enabled = true;
        state.connected = true;
        state.selected = Some("receiver".into());
        state.position = 21.0;
        state.paused = false;
        Ok(state.operation)
    })
    .unwrap();
    let remote = with_app(|app| {
        Ok(Identity {
            token: app.native_join_remote("", "recovery-phone".into())?,
            loopback: false,
            client: "recovery-phone".into(),
        })
    })
    .unwrap();
    let as_remote = |path: &str, body: Value| {
        api::dispatch(&host.context, &remote, false, &Method::POST, path, "", body)
    };
    let item = host.snapshot()["current_item"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let play = json!({"action":"play","item_id":item,"playback_generation":generation});
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    let held = host.snapshot()["player_control_command"].clone();
    let recovery_id = host.snapshot()["media_output"]["recovery"]["id"]
        .as_u64()
        .unwrap();
    let ends =
        || with_app(|app| Ok(app.native_diagnostics()["cast_session_ends"].clone())).unwrap();
    let ends_before = ends();

    // Automatic reconnect: controls report the recovery and keep the cast.
    for refused in [
        host.post("/api/player/control", play.clone()).unwrap_err(),
        as_remote("/api/player/control", play.clone()).unwrap_err(),
        host.post(
            "/api/player/next",
            json!({"playback_generation":generation}),
        )
        .unwrap_err(),
    ] {
        assert_eq!(
            (refused.status, refused.code.as_str()),
            (409, "cast_recovering")
        );
        let recovery = &refused.extra["recovery"];
        assert_eq!(recovery["phase"], "recovering");
        assert_eq!(recovery["retry_available"], false);
        let remaining = recovery["remaining_ms"].as_u64().unwrap();
        assert!(remaining > 0 && remaining <= 30_000, "{remaining}");
        // The refusal names its recovery and carries the snapshot it was
        // made against, so a client can tell a late refusal from a live one.
        assert_eq!(recovery["id"], recovery_id);
        assert_eq!(
            refused.extra["data"]["media_output"]["recovery"]["id"],
            recovery_id
        );
        assert!(refused.extra["data"]["state_revision"].is_u64());
    }
    // Ordinary refusals are not session ends.
    assert_eq!(ends(), ends_before);
    let snapshot = host.snapshot();
    assert_eq!(snapshot["playback_generation"], generation);
    assert_eq!(snapshot["cast"]["auto_reconnect"]["attempt"], 1);
    assert_eq!(snapshot["player_control_command"], held);
    assert_eq!(snapshot["media_output"]["recovery"]["phase"], "recovering");
    let remote_view = with_app(|app| app.native_snapshot(false)).unwrap();
    assert_eq!(
        remote_view["media_output"]["recovery"]["phase"],
        "recovering"
    );
    let action = |action: &str, id: u64| json!({"action":action,"recovery_id":id});
    let early = as_remote("/api/player/cast-recovery", action("retry", recovery_id)).unwrap_err();
    assert_eq!(early.code, "cast_recovering");
    assert_eq!(early.extra["recovery"]["retry_available"], false);

    // Network wait: the same report, and an immediate retry wakes the worker.
    with_app(|app| {
        let state = &mut app.native().cast;
        state.pending.take();
        state.reconnect.as_mut().unwrap().deadline = Instant::now();
        Ok(())
    })
    .unwrap();
    worker::restore(operation, Some("timeout".into()));
    // Entering the network wait is itself a recorded session end.
    let ends_waiting = ends();
    assert_eq!(
        ends_waiting["entries"].as_array().unwrap().len(),
        ends_before["entries"].as_array().unwrap().len() + 1
    );
    let refused = as_remote("/api/player/control", play.clone()).unwrap_err();
    assert_eq!(refused.code, "cast_recovering");
    assert_eq!(refused.extra["recovery"]["phase"], "waiting_network");
    assert_eq!(refused.extra["recovery"]["retry_available"], true);
    assert!(refused.extra["recovery"]["remaining_ms"].as_u64().unwrap() <= 600_000);
    // The wait continues the same recovery.
    assert_eq!(refused.extra["recovery"]["id"], recovery_id);
    assert_eq!(ends(), ends_waiting);
    let wake = with_app(|app| {
        let state = &mut app.native().cast;
        state.worker_started = true;
        Ok(state
            .reconnect
            .as_ref()
            .unwrap()
            .wait
            .as_ref()
            .unwrap()
            .wake
            .clone())
    })
    .unwrap();
    // A duplicate retry (a second tap or a second client) for the same
    // recovery only wakes it again; an action naming another recovery is refused.
    as_remote("/api/player/cast-recovery", action("retry", recovery_id)).unwrap();
    host.post("/api/player/cast-recovery", action("retry", recovery_id))
        .unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(Duration::from_millis(100), wake.notified())
                .await
                .unwrap()
        });
    let other = as_remote(
        "/api/player/cast-recovery",
        action("local", recovery_id + 1),
    )
    .unwrap_err();
    assert_eq!(
        (other.status, other.code.as_str()),
        (409, "cast_not_recovering")
    );
    let waiting = host.snapshot();
    assert_eq!(waiting["media_output"]["recovery"]["id"], recovery_id);
    assert_eq!(
        waiting["media_output"]["recovery"]["phase"],
        "waiting_network"
    );
    assert_eq!(waiting["player_control_command"], held);
    for invalid in [
        json!({}),
        json!({"action":"local"}),
        json!({"action":"local","recovery_id":recovery_id.to_string()}),
        json!({"action":"disconnect","recovery_id":recovery_id}),
        json!({"action":"local","recovery_id":recovery_id,"x":1}),
    ] {
        assert_eq!(
            as_remote("/api/player/cast-recovery", invalid)
                .unwrap_err()
                .status,
            400
        );
    }

    // Local playback: the cast ends and the receiver's playing state continues
    // locally at the recovery position once the worker drains.
    as_remote("/api/player/cast-recovery", action("local", recovery_id)).unwrap();
    let drained = with_app(|app| {
        let state = &mut app.native().cast;
        assert!(state.reconnect.is_none());
        assert!(matches!(state.pending.take(), Some(Request::Disconnect)));
        state.worker_started = false;
        Ok(state.operation)
    })
    .unwrap();
    worker::restore(drained, None);
    let local = host.snapshot();
    assert_eq!(local["cast"]["phase"], "idle");
    assert_eq!(local["media_output"]["target"], "local");
    assert!(local["media_output"]["recovery"].is_null());
    assert_eq!(local["player_control_command"]["play_intent"], true);
    assert_eq!(local["player_control_command"]["target_seconds"], 21.0);
    // A late second action (A -> end) changes nothing; local controls work again.
    for late in ["retry", "local"] {
        let late = as_remote("/api/player/cast-recovery", action(late, recovery_id)).unwrap_err();
        assert_eq!(late.code, "cast_not_recovering");
    }
    assert_eq!(
        host.snapshot()["player_control_command"],
        local["player_control_command"]
    );
    as_remote("/api/player/control", play).unwrap();
}

#[test]
fn cast_session_ends_survive_a_host_restart_in_the_diagnostics_export() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    let directory = host.context.directory.clone();
    let cast = |reconnect_left: bool| {
        let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
        with_app(|app| {
            let state = &mut app.native().cast;
            state.reconnect = None;
            state.pending = None;
            state.operation += 1;
            state.playback_generation = generation;
            state.owns_playback = true;
            state.output_enabled = true;
            state.connected = true;
            state.selected = Some("receiver".into());
            state.position = 21.0;
            if !reconnect_left {
                state.phase = Phase::Active;
            }
            Ok(state.operation)
        })
        .unwrap()
    };
    let expire = || {
        with_app(|app| {
            let state = &mut app.native().cast;
            state.pending.take();
            state.reconnect.as_mut().unwrap().deadline = Instant::now();
            Ok(())
        })
        .unwrap()
    };
    let ends =
        || with_app(|app| Ok(app.native_diagnostics()["cast_session_ends"].clone())).unwrap();
    // An ordinary user disconnect is not a failure and writes nothing.
    let operation = cast(false);
    worker::restore(operation, None);
    assert_eq!(ends()["entries"], json!([]));
    // Reconnects exhausted -> network wait -> wait expired.
    let operation = cast(false);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    assert_eq!(
        ends()["entries"],
        json!([]),
        "an automatic reconnect is still recovering"
    );
    expire();
    worker::restore(operation, Some("timeout".into()));
    expire();
    worker::restore(operation, Some("timeout".into()));
    // A non-transient failure ends the session without recovery.
    let operation = cast(false);
    worker::restore(operation, Some("cast_live_rejected".into()));
    let summary = |value: &Value| {
        value["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|end| {
                (
                    end["event"].as_str().unwrap().to_owned(),
                    end["reason"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };
    let expected = vec![
        (
            "waiting_network".to_owned(),
            "cast_receiver_unreachable".to_owned(),
        ),
        (
            "wait_expired".to_owned(),
            "cast_network_wait_expired".to_owned(),
        ),
        ("ended".to_owned(), "cast_live_rejected".to_owned()),
    ];
    let before = ends();
    assert_eq!(summary(&before), expected);
    assert_eq!(before["available"], true);
    assert!(before["entries"][0]["at_unix_ms"].as_u64().unwrap() > 1_700_000_000_000);
    with_app(|app| {
        app.cast_session_ends_settle();
        Ok(())
    })
    .unwrap();
    let saved = std::fs::read_to_string(directory.join("cast-session-ends.json")).unwrap();
    assert!(
        !saved.contains("receiver\""),
        "no device identity is saved: {saved}"
    );
    // A new Host process: the trace is gone, the saved summaries are exported.
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    let seed = serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1,
        "session_played_file":"session.json","updated_at":1}))
    .unwrap();
    assert!(
        crate::app_state::initialize_native_host(&directory, seed)
            .error()
            .is_none()
    );
    // The new process loads the file on its writer thread.
    with_app(|app| {
        app.cast_session_ends_settle();
        Ok(())
    })
    .unwrap();
    let after = ends();
    assert_eq!(summary(&after), expected);
    assert!(with_app(|app| Ok(app.native_diagnostics()["cast"].is_null())).unwrap());
    // The final artifact (no trace in this process) carries the typed
    // summaries in runtime-state.json, the Markdown and the ZIP.
    let exported = export_session_ends(&host);
    assert_eq!(summary(&exported), expected);
    assert_eq!(exported["entries"], before["entries"]);
    let first_loss = &exported["entries"][0]["context"]["first_loss"];
    assert_eq!(first_loss["reason"], "cast_receiver_unreachable");
    assert_eq!(&exported["entries"][1]["context"]["first_loss"], first_loss);
    assert!(
        exported["entries"][2]["context"]
            .get("first_loss")
            .is_none()
    );
    assert_eq!(exported["available"], true);
    // With a trace in this process the same summaries are exported.
    with_app(|app| {
        app.native().cast.trace = Some(Arc::new(
            crate::dlna::diagnostics::SessionTrace::new(
                worker::platform(),
                crate::dlna::diagnostics::TargetKind::Generic,
                "0.9.0",
                "11",
            )
            .unwrap(),
        ));
        Ok(())
    })
    .unwrap();
    assert_eq!(summary(&export_session_ends(&host)), expected);
    // A corrupt file is preserved and exported as unavailable.
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    std::fs::write(directory.join("cast-session-ends.json"), b"{broken").unwrap();
    let seed = serde_json::from_value(json!({"session_users":["Alice"],"session_started_at":1,
        "session_played_file":"session.json","updated_at":1}))
    .unwrap();
    assert!(
        crate::app_state::initialize_native_host(&directory, seed)
            .error()
            .is_none()
    );
    assert_eq!(
        export_session_ends(&host),
        json!({"available":false,"entries":[]})
    );
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live endpoint failure and description refusal"]
fn first_loss_keeps_host_endpoint_closed_on_204() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    host.use_long_media();
    round1::start_local_playback(&host);
    let receiver = Receiver::new();
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    let uri = {
        let mut state = receiver.state.lock().unwrap();
        state.gated = true;
        state.uri.clone().unwrap()
    };
    crate::dlna::cast_http::diagnostic_fixture::fail_accept(&uri);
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
        json!({"reason":"cast_receiver_unreachable",
        "end_mechanism":"host_endpoint_closed"})
    );
    assert!(end["context"].get("transport").is_none());
}

#[test]
fn first_loss_manual_recheck_does_not_infer_an_automatic_retry() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().gated = true;
    host.post("/api/purek/prepare", json!({"qr_url":receiver.qr()}))
        .unwrap();
    for path in ["initial", "manual_recheck"] {
        host.post("/api/cast/connect", json!({})).unwrap();
        host.wait(|s| {
            s["cast"]["phase"] == "idle" && s["cast_connection"]["error_stage"] == "description"
        });
        let report = export_session_ends(&host);
        let entry = report["entries"].as_array().unwrap().last().unwrap();
        assert_eq!(
            entry["context"],
            json!({"connection_path":path,"reconnect_count":0})
        );
    }
    assert!(receiver.state.lock().unwrap().actions.is_empty());
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live seek and real description refusals"]
fn first_loss_survives_reconnect_description_refusal() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    host.use_long_media();
    let receiver = Receiver::new();
    let renderer = receiver.renderer();
    round1::start_local_playback(&host);
    receiver.state.lock().unwrap().gated = true;
    let refused = |s: &Value| {
        s["cast"]["phase"] == "idle" && s["cast_connection"]["error_stage"] == "description"
    };
    host.post("/api/cast/connect", json!({"purek_qr":receiver.qr()}))
        .unwrap();
    host.wait(refused);
    let report = export_session_ends(&host);
    let first = &report["entries"][0];
    assert_eq!(
        first["context"],
        json!({"connection_path":"initial","reconnect_count":0}),
        "{report}"
    );
    assert_eq!(first["reason"], "cast_purek_authorization_required");
    let has_204 = |entry: &Value| {
        entry["stages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["stage"] == "purek_description_before" && s["http_status"] == 204)
    };
    assert!(has_204(first), "{first}");
    receiver.state.lock().unwrap().gated = false;
    let key = renderer_key(&renderer);
    with_app(|app| {
        app.native().cast.renderers.push(renderer.clone());
        Ok(())
    })
    .unwrap();
    host.post("/api/cast/command",json!({"command":"cast.set_device_mode","device_key":key,"revision":host.snapshot()["revision"],"mode":"live"})).unwrap();
    host.post("/api/cast/connect", json!({"purek_qr":receiver.next_qr()}))
        .unwrap();
    let snap =
        host.wait(|s| s["media_output"]["status"] == "streaming" && s["cast"]["busy"] == false);
    assert_eq!(snap["media_output"]["pipeline_level"], "L1");
    host.post("/api/player/volume", json!({"volume_percent":37}))
        .unwrap();
    {
        let mut state = receiver.state.lock().unwrap();
        state.no_pull = true;
        state.gated = true;
    }
    host.post(
        "/api/cast/command",
        json!({"action":"seek-absolute","target_seconds":9,
        "playback_generation":snap["playback_generation"]}),
    )
    .unwrap();
    host.wait(refused);
    let report = export_session_ends(&host);
    let last = &report["entries"][1];
    assert_eq!(last["reason"], first["reason"], "{report}");
    assert!(has_204(last), "{last}");
    let context = &last["context"];
    assert_eq!(context["connection_path"], "auto_retry", "{last}");
    assert_eq!(context["reconnect_count"], 1);
    assert_eq!(
        context["first_loss"],
        json!({"reason":"cast_receiver_stalled","end_mechanism":"delivery_stalled"})
    );
    assert_eq!(
        context["output"],
        json!({"delivery":"live","pipeline":"l1","paused":false})
    );
    assert_eq!(context["transport"]["kind"], "seek_absolute");
    assert_eq!(context["volume"]["kind"], "volume");
    assert_eq!(context["volume"]["path"], "host_gain");
    assert!(
        context["transport"]["before_ms"].as_u64().unwrap()
            <= context["volume"]["before_ms"].as_u64().unwrap()
    );
    assert!(!report.to_string().contains("127.0."));
}

/// Exports diagnostics through the native capture and final assembly and
/// returns `cast_session_ends` as read back from the ZIP's runtime-state.json,
/// after checking the Markdown carries the same report.
fn export_session_ends(host: &Host) -> Value {
    use std::io::Read as _;
    // A re-initialized Host has a new token; restore the fixture's.
    with_app(|app| {
        app.native().host_token = "fixture-host".into();
        Ok(())
    })
    .unwrap();
    let (mut request, cast) =
        crate::native_host::diagnostics::capture(&host.context, &host.identity, &json!({}))
            .unwrap();
    request.connectivity_override = Some(json!({}));
    // A same-named field from any other source keeps the generic redaction.
    request.runtime_state["frontend"]["cast_session_ends"] = json!({"entries":["sample_user"]});
    let artifact = crate::native_host::diagnostics::assemble(&request, cast.as_ref()).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(artifact.zip_base64)
        .unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut runtime = String::new();
    zip.by_name("runtime-state.json")
        .unwrap()
        .read_to_string(&mut runtime)
        .unwrap();
    let runtime: Value = serde_json::from_str(&runtime).unwrap();
    assert_eq!(runtime["frontend"]["cast_session_ends"], "[REDACTED]");
    let report = runtime["diagnostics"]["cast_session_ends"].clone();
    assert!(report.is_object(), "{report}");
    // The Markdown renders the same sanitized runtime state.
    assert!(artifact.markdown.contains("\"cast_session_ends\": {"));
    for entry in report["entries"].as_array().unwrap() {
        let reason = format!("\"reason\": \"{}\"", entry["reason"].as_str().unwrap());
        assert!(artifact.markdown.contains(&reason), "{reason}");
    }
    report
}

/// Casting state for the recovery tests: a receiver that owns playback at
/// 21 s of the current program. Returns the session's operation.
fn cast_for_recovery(host: &Host) -> u64 {
    let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
    with_app(|app| {
        let state = &mut app.native().cast;
        state.reconnect = None;
        state.pending = None;
        state.operation += 1;
        state.playback_generation = generation;
        state.owns_playback = true;
        state.output_enabled = true;
        state.connected = true;
        state.selected = Some("receiver".into());
        state.position = 21.0;
        state.paused = false;
        Ok(state.operation)
    })
    .unwrap()
}

fn recovery_id(host: &Host) -> u64 {
    host.snapshot()["media_output"]["recovery"]["id"]
        .as_u64()
        .unwrap()
}

/// The worker takes the queued request (it is now running or waiting on it).
fn worker_takes_request(start_worker: bool) -> (u64, Option<Request>) {
    with_app(|app| {
        let state = &mut app.native().cast;
        let request = state.pending.take();
        state.worker_started = start_worker;
        Ok((state.operation, request))
    })
    .unwrap()
}

fn ack_commands(host: &Host) {
    for _ in 0..4 {
        let seq = host.snapshot()["player_control_command"]["seq"].clone();
        if seq.is_null() {
            return;
        }
        host.post("/api/player/control-ack", json!({"seq":seq}))
            .unwrap();
    }
}

#[test]
fn public_pause_during_recovery_keeps_only_the_public_state_in_the_refusal() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let epoch = "abcdefghijklmnopqrstuv";
    host.post(
        "/api/internet-remote/peer/open",
        json!({"peer_id":"cast-peer","epoch":epoch,"profile":"controller"}),
    )
    .unwrap();
    let send = |seq: u64, kind: &str, body: Value| {
        host.post(
            "/api/internet-remote/dispatch",
            json!({"peer_id":"cast-peer","lane":"control","message":json!({
                "v":1,"lane":"control","epoch":epoch,"seq":seq,
                "id":format!("123e4567-e89b-42d3-a456-42661417400{seq}"),"kind":kind,"body":body
            }).to_string()}),
        )
    };
    assert_eq!(
        send(1, "session.set_identity", json!({"name":"Guest"})).unwrap()["accepted"],
        true
    );
    let operation = cast_for_recovery(&host);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    let id = recovery_id(&host);
    let before = host.snapshot();
    let target = json!({"item_id":before["current_item"]["id"],"playback_generation":before["playback_generation"]});
    let refusal = send(2, "playback.pause", target).unwrap_err();
    assert_eq!(
        (refusal.status, refusal.code.as_str()),
        (409, "cast_recovering")
    );
    assert_eq!(refusal.extra["recovery"]["id"], id);
    let view = &refusal.extra["data"];
    assert_eq!(view["v"], 1);
    assert_eq!(view["queue_version"], before["queue_version"]);
    for field in [
        "cast",
        "backup",
        "player_control_command",
        "session_history",
        "bbdown",
    ] {
        assert!(view.get(field).is_none(), "{field}");
    }
    let after = host.snapshot();
    assert!(after["cast"].is_object());
    assert_eq!(
        after["player_control_command"],
        before["player_control_command"]
    );
    assert_eq!(after["current_item"], before["current_item"]);
}

#[test]
fn a_recovery_that_reacquired_its_output_still_reports_itself() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let operation = cast_for_recovery(&host);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    let id = recovery_id(&host);
    // The reconnect attempt has reacquired the output but is not Active yet.
    worker_takes_request(true);
    with_app(|app| {
        let state = &mut app.native().cast;
        state.owns_playback = true;
        state.phase = Phase::Connecting;
        Ok(())
    })
    .unwrap();
    let snapshot = host.snapshot();
    let generation = snapshot["playback_generation"].clone();
    let item = snapshot["current_item"]["id"].clone();
    for (path, body) in [
        (
            "/api/player/control",
            json!({"action":"pause","item_id":item,"playback_generation":generation}),
        ),
        (
            "/api/player/next",
            json!({"playback_generation":generation}),
        ),
    ] {
        let refused = host.post(path, body).unwrap_err();
        assert_eq!(
            (refused.status, refused.code.as_str()),
            (409, "cast_recovering"),
            "{path}"
        );
        assert_eq!(refused.extra["recovery"]["id"], id);
    }
    // The way out is still offered and works.
    host.post(
        "/api/player/cast-recovery",
        json!({"action":"local","recovery_id":id}),
    )
    .unwrap();
    let (disconnect, request) = worker_takes_request(false);
    assert!(matches!(request, Some(Request::Disconnect)));
    worker::restore(disconnect, None);
    assert_eq!(host.snapshot()["media_output"]["target"], "local");
}

#[test]
fn recovery_local_hands_back_once_without_overwriting_later_commands() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for pause in [true, false] {
        let host = Host::new();
        let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
        let operation = cast_for_recovery(&host);
        worker::restore(operation, Some("cast_receiver_unreachable".into()));
        let id = recovery_id(&host);
        // The worker is waiting on its reconnect attempt.
        let (attempt, _) = worker_takes_request(true);
        host.post(
            "/api/player/cast-recovery",
            json!({"action":"local","recovery_id":id}),
        )
        .unwrap();
        let handback = host.snapshot()["player_control_command"].clone();
        assert_eq!(handback["target_seconds"], 21.0);
        assert_eq!(handback["play_intent"], true);
        ack_commands(&host);
        // The user changes the song and then pauses or seeks it.
        host.post(
            "/api/player/next",
            json!({"playback_generation":generation}),
        )
        .unwrap();
        let next = host.snapshot();
        let next_generation = next["playback_generation"].as_u64().unwrap();
        assert!(next_generation > generation);
        let item = next["current_item"]["id"].clone();
        let command = if pause {
            json!({"action":"pause","item_id":item,"playback_generation":next_generation})
        } else {
            json!({"action":"seek-absolute","item_id":item,"playback_generation":next_generation,"target_seconds":5})
        };
        host.post("/api/player/control", command).unwrap();
        let user = host.snapshot()["player_control_command"].clone();
        assert!(!user.is_null());
        // Only now does the cancelled attempt return, then the Disconnect
        // drains. Neither hands back again: the user's command stands.
        worker::restore(attempt, Some("cancelled".into()));
        assert_eq!(host.snapshot()["player_control_command"], user);
        let (disconnect, request) = worker_takes_request(false);
        assert!(matches!(request, Some(Request::Disconnect)));
        assert!(disconnect > attempt);
        worker::restore(disconnect, None);
        let after = host.snapshot();
        assert_eq!(after["player_control_command"], user, "pause={pause}");
        assert_eq!(after["playback_generation"], next_generation);
        assert_eq!(after["media_output"]["target"], "local");
        assert!(with_app(|app| Ok(app.native().cast.local_handback.is_none())).unwrap());
    }
}

#[test]
fn an_action_for_an_ended_recovery_does_not_touch_the_next_one() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    // Recovery A ends through local playback.
    let operation = cast_for_recovery(&host);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    let a = recovery_id(&host);
    worker_takes_request(true);
    host.post(
        "/api/player/cast-recovery",
        json!({"action":"local","recovery_id":a}),
    )
    .unwrap();
    let (disconnect, _) = worker_takes_request(false);
    worker::restore(disconnect, None);
    ack_commands(&host);
    // A later cast loses its receiver: recovery B.
    let operation = cast_for_recovery(&host);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    let b = recovery_id(&host);
    assert!(b > a);
    let before = host.snapshot();
    for action in ["local", "retry"] {
        let late = host
            .post(
                "/api/player/cast-recovery",
                json!({"action":action,"recovery_id":a}),
            )
            .unwrap_err();
        assert_eq!(
            (late.status, late.code.as_str()),
            (409, "cast_not_recovering")
        );
    }
    let after = host.snapshot();
    for key in ["player_control_command", "playback_generation"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    assert_eq!(after["media_output"]["recovery"]["id"], b);
    assert_eq!(
        after["cast"]["auto_reconnect"],
        before["cast"]["auto_reconnect"]
    );
    // B's own action still works.
    worker_takes_request(true);
    host.post(
        "/api/player/cast-recovery",
        json!({"action":"local","recovery_id":b}),
    )
    .unwrap();
    let (disconnect, request) = worker_takes_request(false);
    assert!(matches!(request, Some(Request::Disconnect)));
    worker::restore(disconnect, None);
    assert!(host.snapshot()["media_output"]["recovery"].is_null());
}

#[test]
fn a_blocked_session_end_write_does_not_hold_up_the_handback() {
    use crate::app_state::cast::session_ends::{BEFORE_WRITE, WriteHook};
    use std::sync::mpsc;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    let directory = host.context.directory.clone();
    let (entered, wait_entered) = mpsc::channel();
    let (release, wait_release) = mpsc::channel::<()>();
    let wait_release = Arc::new(Mutex::new(wait_release));
    let target = directory.clone();
    let hook: WriteHook = Arc::new(move |path: &Path| {
        if path == target {
            let _ = entered.send(());
            // Bounded, so a failure before the release cannot hang the cleanup.
            let _ = wait_release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
        }
        true
    });
    BEFORE_WRITE.lock().unwrap().push(hook.clone());
    let end_session = || {
        let operation = cast_for_recovery(&host);
        with_app(|app| {
            app.native().cast.phase = Phase::Active;
            Ok(())
        })
        .unwrap();
        worker::restore(operation, Some("cast_live_rejected".into()));
    };
    end_session();
    // The writer is now blocked inside its file write.
    wait_entered.recv_timeout(Duration::from_secs(10)).unwrap();
    // The handback has already been published and state operations proceed.
    let snapshot = host.snapshot();
    assert_eq!(snapshot["media_output"]["target"], "local");
    assert!(!snapshot["player_control_command"].is_null());
    ack_commands(&host);
    let item = snapshot["current_item"]["id"].clone();
    host.post(
        "/api/player/control",
        json!({"action":"pause","item_id":item,"playback_generation":snapshot["playback_generation"]}),
    )
    .unwrap();
    // A second end while the first write is still blocked.
    ack_commands(&host);
    end_session();
    release.send(()).unwrap();
    wait_entered.recv_timeout(Duration::from_secs(10)).unwrap();
    release.send(()).unwrap();
    with_app(|app| {
        app.cast_session_ends_settle();
        Ok(())
    })
    .unwrap();
    BEFORE_WRITE
        .lock()
        .unwrap()
        .retain(|other| !Arc::ptr_eq(other, &hook));
    let saved: Value =
        serde_json::from_slice(&std::fs::read(directory.join("cast-session-ends.json")).unwrap())
            .unwrap();
    let entries = saved["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|e| e["reason"] == "cast_live_rejected"));
    assert!(entries[0]["at_unix_ms"].as_u64() <= entries[1]["at_unix_ms"].as_u64());
}

#[test]
fn shutdown_keeps_the_directory_until_the_session_end_writer_drains() {
    use crate::app_state::cast::session_ends::{BEFORE_WRITE, WriteHook};
    use crate::native_host_storage::NativeHostStorage;
    use std::sync::mpsc;
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_storage(120, false);
    let directory = host.context.directory.clone();
    let (entered, wait_entered) = mpsc::channel();
    let (release, wait_release) = mpsc::channel::<()>();
    let wait_release = Arc::new(Mutex::new(wait_release));
    let target = directory.clone();
    let hook: WriteHook = Arc::new(move |path: &Path| {
        if path == target {
            let _ = entered.send(());
            // Bounded, so a failure before the release cannot hang the cleanup.
            let _ = wait_release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
        }
        true
    });
    BEFORE_WRITE.lock().unwrap().push(hook.clone());
    let operation = cast_for_recovery(&host);
    with_app(|app| {
        app.native().cast.phase = Phase::Active;
        Ok(())
    })
    .unwrap();
    worker::restore(operation, Some("cast_live_rejected".into()));
    wait_entered.recv_timeout(Duration::from_secs(10)).unwrap();
    // Shut down while the writer is blocked inside its write.
    let shutdown = std::thread::spawn(|| {
        crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 })
    });
    std::thread::sleep(Duration::from_millis(200));
    // The AppState lock is free while the writer drains...
    let started = Instant::now();
    let _ = crate::execute_app_state(AppStateRequest::Snapshot { schema_version: 1 });
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    // ...and no other owner can take the directory before it has finished.
    assert!(!shutdown.is_finished());
    assert!(NativeHostStorage::open(&directory).is_err());
    release.send(()).unwrap();
    shutdown.join().unwrap();
    BEFORE_WRITE
        .lock()
        .unwrap()
        .retain(|other| !Arc::ptr_eq(other, &hook));
    let (storage, _) = NativeHostStorage::open(&directory).unwrap();
    drop(storage);
    let saved: Value =
        serde_json::from_slice(&std::fs::read(directory.join("cast-session-ends.json")).unwrap())
            .unwrap();
    assert_eq!(saved["entries"][0]["reason"], "cast_live_rejected");
}

#[test]
fn an_export_waits_for_a_slow_initial_load_outside_the_app_state_lock() {
    use crate::app_state::cast::session_ends::{BEFORE_LOAD, WriteHook};
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // Host fixture directories are serialized by the lock above.
    let (release, wait_release) = std::sync::mpsc::channel::<()>();
    let wait_release = Arc::new(Mutex::new(wait_release));
    let hook: WriteHook = Arc::new(move |path: &Path| {
        if path.to_string_lossy().contains("cast-session-")
            && path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == ".tmp")
        {
            // Bounded, so a failure before the release cannot hang the cleanup.
            let _ = wait_release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
        }
        true
    });
    BEFORE_LOAD.lock().unwrap().push(hook.clone());
    let host = Host::with_storage(120, false);
    let context = host.context.clone();
    let identity = host.identity.clone();
    let export = std::thread::spawn(move || {
        let started = Instant::now();
        let (request, _) =
            crate::native_host::diagnostics::capture(&context, &identity, &json!({})).unwrap();
        (
            started.elapsed(),
            request.cast_session_ends.unwrap().value(),
        )
    });
    std::thread::sleep(Duration::from_millis(100));
    // While the export waits for the load, Host operations proceed.
    let started = Instant::now();
    host.snapshot();
    with_app(|app| Ok(app.native_diagnostics())).unwrap();
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "{:?}",
        started.elapsed()
    );
    let (elapsed, report) = export.join().unwrap();
    assert!(elapsed >= Duration::from_millis(400), "{elapsed:?}");
    assert_eq!(report["loading"], true);
    release.send(()).unwrap();
    with_app(|app| {
        app.cast_session_ends_settle();
        Ok(())
    })
    .unwrap();
    BEFORE_LOAD
        .lock()
        .unwrap()
        .retain(|other| !Arc::ptr_eq(other, &hook));
    let report = with_app(|app| Ok(app.native_diagnostics()["cast_session_ends"].clone())).unwrap();
    assert_eq!(report["available"], true);
    assert!(report.get("loading").is_none());
}

#[test]
fn an_action_for_a_recovery_of_an_earlier_host_process_is_refused() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // The first recovery of Host process A, as a stale page still shows it.
    let host = Host::new();
    let operation = cast_for_recovery(&host);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    let old = recovery_id(&host);
    // Host process B (restart) enters its own first recovery.
    let host = Host::new();
    let operation = cast_for_recovery(&host);
    worker::restore(operation, Some("cast_receiver_unreachable".into()));
    let new = recovery_id(&host);
    assert_ne!(
        old, new,
        "a restart must not restart ids at a fixed point (collision chance about 2^-51)"
    );
    assert!(
        old < 1 << 52 && new < 1 << 52,
        "ids stay JavaScript safe integers"
    );
    let before = host.snapshot();
    for action in ["local", "retry"] {
        let stale = host
            .post(
                "/api/player/cast-recovery",
                json!({"action":action,"recovery_id":old}),
            )
            .unwrap_err();
        assert_eq!(
            (stale.status, stale.code.as_str()),
            (409, "cast_not_recovering")
        );
    }
    let after = host.snapshot();
    assert_eq!(after["media_output"]["recovery"]["id"], new);
    assert_eq!(
        after["player_control_command"],
        before["player_control_command"]
    );
    worker_takes_request(true);
    host.post(
        "/api/player/cast-recovery",
        json!({"action":"local","recovery_id":new}),
    )
    .unwrap();
    let (disconnect, request) = worker_takes_request(false);
    assert!(matches!(request, Some(Request::Disconnect)));
    worker::restore(disconnect, None);
}

#[test]
fn seek_check_shows_the_file_origin_and_keeps_the_handback_point() {
    let mut state = State {
        position: 92.0,
        ..Default::default()
    };
    worker::begin_seek_check(&mut state, 0.0);
    assert_eq!(
        state.position, 0.0,
        "the receiver plays from the file origin"
    );
    assert_eq!(state.handback_position, Some(92.0));
    // A second check (the retry) keeps the original handback point.
    worker::begin_seek_check(&mut state, 4.0);
    assert_eq!(state.handback_position, Some(92.0));
    worker::restore_handback(&mut state);
    assert_eq!(state.position, 92.0);
    assert_eq!(state.handback_position, None);
    // Nothing kept: nothing changes.
    worker::restore_handback(&mut state);
    assert_eq!(state.position, 92.0);
}

/// During the Seek check the snapshot clock shows the file origin, not the
/// local resume point; a start that then fails hands back the original point.
#[test]
fn a_failed_seek_check_hands_back_the_original_position() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::new();
    let generation = host.snapshot()["playback_generation"].as_u64().unwrap();
    with_app(|app| {
        let state = &mut app.native().cast;
        state.operation = 12;
        state.playback_generation = generation;
        state.owns_playback = true;
        state.output_enabled = true;
        state.connected = true;
        state.selected = Some("receiver".into());
        state.position = 92.0;
        state.paused = false;
        worker::begin_seek_check(state, 0.0);
        Ok(())
    })
    .unwrap();
    assert_eq!(host.snapshot()["cast"]["position"], 0.0);
    worker::restore(12, Some("cast_receiver_unreachable".into()));
    let handed_back = host.snapshot();
    assert_eq!(handed_back["cast"]["resume"]["position"], 92.0);
    assert_eq!(
        handed_back["player_control_command"]["target_seconds"],
        92.0
    );
    assert!(with_app(|app| Ok(app.native().cast.handback_position.is_none())).unwrap());
}

#[test]
fn nearest_keyframe_picks_the_closest_group_boundary() {
    let keys = [(10_000_000, 0), (12_000_000, 5_000), (14_000_000, 9_000)];
    assert_eq!(media::nearest_keyframe(&keys, 9_000_000), Some(0));
    assert_eq!(media::nearest_keyframe(&keys, 12_900_000), Some(1));
    assert_eq!(media::nearest_keyframe(&keys, 13_100_000), Some(2));
    // A tie keeps the earlier group (repeat rather than skip).
    assert_eq!(media::nearest_keyframe(&keys, 13_000_000), Some(1));
    assert_eq!(media::nearest_keyframe(&keys, 40_000_000), Some(2));
    assert_eq!(media::nearest_keyframe(&[], 1), None);
}

#[test]
fn psi_prefix_takes_the_first_pat_and_its_pmt() {
    let packet = |pid: u16, unit_start: bool, payload: &[u8]| {
        let mut p = vec![0xff; 188];
        p[0] = 0x47;
        p[1] = (if unit_start { 0x40 } else { 0 }) | ((pid >> 8) as u8 & 0x1f);
        p[2] = pid as u8;
        p[3] = 0x10;
        p[4..4 + payload.len()].copy_from_slice(payload);
        p
    };
    // PAT: pointer 0, table 0, length, tsid, version, section numbers, then
    // program 1 -> PMT PID 0x1000.
    let pat = packet(
        0,
        true,
        &[
            0x00, 0x00, 0xb0, 0x0d, 0x00, 0x01, 0xc1, 0x00, 0x00, 0x00, 0x01, 0xf0, 0x00,
        ],
    );
    let pmt = packet(0x1000, true, &[0x00, 0x02]);
    let video = packet(0x100, true, &[0x00, 0x00, 0x01, 0xe0]);
    let head = [
        video.clone(),
        pat.clone(),
        video.clone(),
        pmt.clone(),
        pat.clone(),
    ]
    .concat();
    assert_eq!(
        media::psi_prefix(&head),
        Some([pat.clone(), pmt.clone()].concat())
    );
    // Without the named PMT there is no usable prefix.
    assert_eq!(media::psi_prefix(&[pat, video.clone()].concat()), None);
    // A broken sync byte is not a TS.
    let mut broken = video;
    broken[0] = 0;
    assert_eq!(media::psi_prefix(&broken), None);
}

/// A paused restart on a long GOP (keyframes at 0 and 10 s) at 4 s: the
/// nearest keyframe (0 s) is 4 s from the target, beyond the deviation limit,
/// so the complete render is sought to the paused point instead of
/// restarting the song from its start.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn long_gop_keyframe_resume_beyond_the_deviation_limit_seeks_instead() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().read_tail_first = true;
    let host = Host::new();
    host.use_video("long-gop-12s.mp4");
    host.connect_file(receiver.renderer());
    host.wait(|s| s["media_output"]["status"] == "streaming");
    host.wait(|_| !receiver.state.lock().unwrap().tail_reads.is_empty());
    receiver.state.lock().unwrap().position = 4;
    host.wait(|s| {
        s["cast"]["position"]
            .as_f64()
            .is_some_and(|p| (3.9..=4.5).contains(&p))
    });
    host.command("pause");
    let paused = host.wait(|s| s["cast"]["is_paused"] == true && s["cast"]["busy"] == false);
    let generation = paused["cast"]["generation"].as_u64().unwrap();
    let mark = receiver.state.lock().unwrap().actions.len();
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    host.command("play");
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    let outputs = recent_outputs();
    let restart = &outputs.last().unwrap()["file_restart"];
    assert_eq!(restart["strategy"], "seek", "{restart}");
    assert!(
        receiver.state.lock().unwrap().actions[mark..]
            .iter()
            .any(|a| a == "Seek"),
        "the complete render is sought to the paused point"
    );
    assert!(
        snap["cast"]["position"].as_f64().unwrap() >= 3.0,
        "not restarted from the song start: {}",
        snap["cast"]
    );
}

/// A song change while a keyframe cut is being copied ends the copy through
/// the attempt's stop flag; only the new song's file reaches the receiver.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn song_change_cancels_a_keyframe_cut_copy() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().read_tail_first = true;
    let host = Host::new();
    host.use_long_media();
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    let item = snap["current_item"]["id"].clone();
    host.wait(|_| !receiver.state.lock().unwrap().tail_reads.is_empty());
    thread::sleep(Duration::from_secs(6));
    assert_eq!(media::TEST_CUTTING.load(Ordering::Acquire), 0);
    media::TEST_HOLD_CUT.store(true, Ordering::Release);
    let hold = HookGuard(&media::TEST_HOLD_CUT);
    let sets = set_count(&receiver);
    host.post("/api/player/key-shift", json!({"key_shift":2}))
        .unwrap();
    host.wait(|_| media::TEST_CUTTING.load(Ordering::Acquire) == 1);
    let held = host.snapshot();
    host.post(
        "/api/playlist/remove",
        json!({"item_id":item,"expected_queue_version":held["queue_version"]}),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while media::TEST_CUTTING.load(Ordering::Acquire) != 0 {
        assert!(Instant::now() < deadline, "the superseded cut kept copying");
        thread::sleep(Duration::from_millis(20));
    }
    drop(hold);
    host.wait(|s| {
        s["current_item"]["id"] != item
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    assert_eq!(set_count(&receiver), sets + 1, "only the new song's file");
}

/// A keyframe cut that fails keeps the complete render and its checked Seek:
/// real Seeks, a positive offset, unconfirmed within 3 s and verified beyond,
/// and a verified Seek moves the clock to the target.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn a_failed_keyframe_cut_keeps_the_checked_seek() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // 2 s GOP: the render starts within 2 s of the position (short offset);
    // 10 s GOP from 6 s: the render starts at 0 (long offset).
    for (video, long_offset) in [(None, false), (Some("long-gop-12s.mp4"), true)] {
        let receiver = Receiver::new();
        {
            let mut state = receiver.state.lock().unwrap();
            state.read_tail_first = true;
            state.millisecond_rel_time = true;
        }
        let host = Host::new();
        match video {
            Some(name) => host.use_video(name),
            None => host.use_long_media(),
        }
        host.connect_file(receiver.renderer());
        let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
        host.wait(|_| !receiver.state.lock().unwrap().tail_reads.is_empty());
        receiver.state.lock().unwrap().position = 6;
        host.wait(|s| s["cast"]["position"].as_f64().is_some_and(|p| p >= 5.9));
        let generation = snap["cast"]["generation"].as_u64().unwrap();
        media::TEST_FAIL_CUT.store(true, Ordering::Release);
        let fail = HookGuard(&media::TEST_FAIL_CUT);
        let mark = receiver.state.lock().unwrap().actions.len();
        host.post("/api/player/key-shift", json!({"key_shift":2}))
            .unwrap();
        let snap = host.wait(|s| {
            s["cast"]["generation"].as_u64().unwrap() > generation
                && s["cast"]["busy"] == false
                && s["media_output"]["status"] == "streaming"
        });
        drop(fail);
        let outputs = recent_outputs();
        let restart = &outputs.last().unwrap()["file_restart"];
        assert_eq!(restart["strategy"], "seek", "{restart}");
        assert_eq!(restart["complete_render"], true, "{restart}");
        let seeks = receiver.state.lock().unwrap().actions[mark..]
            .iter()
            .filter(|a| *a == "Seek")
            .count();
        assert!(seeks >= 1, "{restart}");
        assert_eq!(restart["seek_attempts"], seeks, "{restart}");
        let offset_ms = restart["seek_offset_ms"].as_u64().unwrap();
        assert!(offset_ms > 0, "{restart}");
        assert_eq!(offset_ms > 3000, long_offset, "{restart}");
        assert_eq!(
            restart["seek"],
            if long_offset {
                "verified"
            } else {
                "unconfirmed"
            },
            "{restart}"
        );
        if long_offset {
            // RelTime is reported in milliseconds here; target_s is rounded
            // to 0.1 s. The clock sits at the target on both sides.
            let target = restart["target_s"].as_f64().unwrap();
            assert!(
                (snap["cast"]["position"].as_f64().unwrap() - target).abs() <= 0.3,
                "a verified Seek moves the clock to the target: {}",
                snap["cast"]
            );
        }
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle");
    }
}

#[test]
fn keyframe_resume_accepts_only_starts_within_the_seek_tolerance() {
    assert!(worker::keyframe_resume_fits(8.0, 8.0));
    assert!(worker::keyframe_resume_fits(5.0, 8.0));
    assert!(worker::keyframe_resume_fits(11.0, 8.0));
    // A long GOP: the start at 0 s for a target at 4 s.
    assert!(!worker::keyframe_resume_fits(0.0, 4.0));
    // The last group of a song (20 s) for a target at 28 s.
    assert!(!worker::keyframe_resume_fits(20.0, 28.0));
    assert!(!worker::keyframe_resume_fits(11.01, 8.0));
}

#[test]
fn keyframe_source_time_ignores_leading_audio() {
    // First video at source 4 s with DTS 0.25 s after audio at DTS 0: the
    // timestamp origin is 3.75 s. The next keyframe at DTS 2.25 s is at 6 s,
    // not 4 s + 2.25 s.
    assert_eq!(
        media::keyframe_source_us(4_000_000, 3_750_000, true, 0),
        4_000_000
    );
    assert_eq!(
        media::keyframe_source_us(4_000_000, 3_750_000, false, 2_250_000),
        6_000_000
    );
}

/// A neutral T3 keyframe start predicted from a slow previous copy (4.2 s)
/// while this copy and the receiver start fast: the copy begins at the
/// keyframe about 4 s past the receiver's position. It must not start there
/// without a Seek; it is prepared once more the ordinary way and sought.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; actual file render and HTTP endpoint"]
fn a_keyframe_start_past_a_fast_receiver_is_prepared_again_and_sought() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().read_tail_first = true;
    let host = Host::new();
    host.use_long_media();
    host.connect_file(receiver.renderer());
    let snap = host.wait(|s| s["media_output"]["status"] == "streaming");
    host.wait(|_| !receiver.state.lock().unwrap().tail_reads.is_empty());
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    thread::sleep(Duration::from_secs(4));
    host.post("/api/player/key-shift", json!({"key_shift":1}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
    });
    let generation = snap["cast"]["generation"].as_u64().unwrap();
    // The receiver holds a position 0.3 s past a whole second, off the 2 s
    // keyframe grid (the copy keyframes and the previous cut origin share that
    // grid), so the copy below starts about 3.7 s past it: beyond the 3 s limit
    // plus this copy's own preparation, within the 1 s start lead that hid it.
    {
        let mut state = receiver.state.lock().unwrap();
        state.millisecond_rel_time = true;
        state.position = 4;
        state.position_ms = 300;
    }
    let before = host.wait(|s| {
        s["cast"]["position"]
            .as_f64()
            .is_some_and(|p| p >= 4.0 && (0.2..0.6).contains(&p.fract()))
    });
    let position = before["cast"]["position"].as_f64().unwrap();
    // The previous copy on this connection was slow (3 s): the predicted
    // target is the position + 4 s, and its keyframe about 3.7 s ahead.
    with_app(|app| {
        app.native().cast.t3_prep = Some(Duration::from_millis(3000));
        Ok(())
    })
    .unwrap();
    let mark = receiver.state.lock().unwrap().actions.len();
    host.post("/api/player/key-shift", json!({"key_shift":0}))
        .unwrap();
    let snap = host.wait(|s| {
        s["cast"]["generation"].as_u64().unwrap() > generation
            && s["cast"]["busy"] == false
            && s["media_output"]["status"] == "streaming"
            && s["media_output"]["file_settings"] == json!({"av_offset_ms":0,"key_shift":0})
    });
    let outputs = recent_outputs();
    let restart = &outputs.last().unwrap()["file_restart"];
    let actions = receiver.state.lock().unwrap().actions[mark..].to_vec();
    let seeks = actions.iter().filter(|a| *a == "Seek").count();
    let sets = actions.iter().filter(|a| *a == "SetAVTransportURI").count();
    assert_eq!(restart["strategy"], "seek", "{restart}");
    assert_eq!(restart["origin_s"], 0.0, "prepared again from 0: {restart}");
    assert!(
        seeks >= 1,
        "the receiver is sought to its position: {restart}"
    );
    assert_eq!(restart["seek_attempts"], seeks, "{restart}");
    assert_eq!(sets, 1, "one published file for the neutral restart");
    let target = restart["target_s"].as_f64().unwrap();
    assert!(
        target >= position && target < position + 3.0,
        "target at the receiver's position, not the predicted copy start: {restart}"
    );
    let clock = snap["cast"]["position"].as_f64().unwrap();
    assert!(
        clock < position + 3.0,
        "the clock is not ahead of the receiver: {}",
        snap["cast"]
    );
}

/// Two sizes of one song in one continuous stream, at a measured speed.
#[test]
#[ignore = "requires an L2 companion"]
fn real_test_cards_join_two_sizes_and_measure_the_machine() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let host = Host::with_duration(30);
    host.use_long_media();
    let cards = show::cards::record(
        &host.context,
        Quality::default(),
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    eprintln!("{:?}", cards.machine);
    assert!(cards.machine.with_song && cards.machine.speed_milli > 0);
    assert_eq!(cards.numbers, 2);
    let expected = 6_000_000 * i64::from(cards.numbers);
    assert!(
        (cards.duration_us - expected).abs() < 200_000,
        "{}",
        cards.duration_us
    );
    assert!(cards.chunks.first().is_some_and(|c| c.1 == 0));
    assert!(
        cards
            .chunks
            .windows(2)
            .all(|c| c[0].1 <= c[1].1 && c[0].0.end == c[1].0.start)
    );
    assert!(cards.bytes.len().is_multiple_of(188));
    if let Some(path) = std::env::var_os("BILIKARA_TEST_CARDS_TS") {
        std::fs::write(path, &cards.bytes).unwrap();
    }
    // A song that ends within the first card: black instead.
    let host = Host::with_duration(30);
    let blank = show::cards::record(
        &host.context,
        Quality::default(),
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(!blank.machine.with_song);
    assert_eq!(blank.numbers, cards.numbers);
    let stop = AtomicBool::new(true);
    assert!(show::cards::record(&host.context, Quality::default(), true, &stop).is_err());
}
