// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Files of the user on a receiver: registered, split by the real cache worker
//! and cast. Pictures flash and tracks sound at the same moments of the source.
use super::endpoint::{count, start_show};
use super::show_state::{SmallShow, seek};
use super::*;
use crate::cache_runtime::{CacheRuntimeCommand, download_hook, execute_cache_runtime};
use crate::native_host::local_video;
use std::collections::HashMap;

/// No part of the path or of the name of a source may leave the Host.
const MARK: &str = "PRIVATE_INPUT";
/// The tone of the first track; each further one is that much higher.
const TONE: f64 = 440.0;

struct Source {
    name: &'static str,
    codecs: &'static [&'static str],
    /// The pages that a split keeps.
    pages: &'static [u32],
    options: &'static [&'static str],
    /// Seconds without a picture or a sound at the start.
    late: [f64; 2],
}
const fn source(
    name: &'static str,
    codecs: &'static [&'static str],
    pages: &'static [u32],
) -> Source {
    Source {
        name,
        codecs,
        pages,
        options: &[],
        late: [0.0, 0.0],
    }
}
const SOUND_LATE: Source = Source {
    late: [0.0, 0.5],
    ..source("sound-late.mkv", &["aac"], &[1])
};
const PICTURE_LATE: Source = Source {
    late: [0.25, 0.0],
    ..source("picture-late.mkv", &["aac"], &[1])
};
const ALL_LATE: Source = Source {
    options: &["-output_ts_offset", "1"],
    ..source("all-late.mkv", &["aac"], &[1])
};
const SURROUND: Source = Source {
    options: &["-ac", "6"],
    ..source("surround.mkv", &["aac"], &[1])
};
const LOSSLESS: Source = source("lossless.mkv", &["flac"], &[1]);
const THIRD: Source = source("third.mkv", &["pcm_s16le", "pcm_s16le", "aac"], &[3]);
const FOUR: Source = source("four.mkv", &["aac", "mp3", "flac", "aac"], &[1, 2, 3, 4]);

fn ffmpeg() -> std::process::Command {
    let program = std::env::var_os("BILIKARA_TEST_FIXTURE_FFMPEG");
    let mut command = std::process::Command::new(program.unwrap_or_else(|| "ffmpeg".into()));
    command.args(["-nostdin", "-hide_banner", "-y"]);
    command
}

fn generate(host: &Host, source: &Source, seconds: u64) -> PathBuf {
    // Half a second out of two, on the even seconds, but not at the start.
    let now = "lt(mod(t,2),0.5)*gt(t,1)";
    let path = (host.context.directory).join(format!("{MARK}-{}", source.name));
    let mut command = ffmpeg();
    command.args(["-v", "error", "-f", "lavfi", "-i"]);
    command.arg(format!(
        "color=c=black:s=320x180:r=30:d={seconds},drawbox=c=white:t=fill:enable='{now}',trim=start={}",
        source.late[0]
    ));
    for n in 1..=source.codecs.len() {
        command.args(["-f", "lavfi", "-i"]).arg(format!(
            "aevalsrc='0.5*sin(2*PI*{}*t)*{now}':s=48000:d={seconds},atrim=start={}",
            TONE * n as f64,
            source.late[1]
        ));
    }
    command.args([
        "-copyts",
        "-map",
        "0:v",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
    ]);
    command.args(["-g", "60", "-sc_threshold", "0", "-pix_fmt", "yuv420p"]);
    for (n, codec) in source.codecs.iter().enumerate() {
        command.args(["-map", &format!("{}:a", n + 1), &format!("-c:a:{n}"), codec]);
    }
    let status = command.args(source.options).arg(&path).status();
    assert!(
        status.expect("a fixture FFmpeg").success(),
        "{}",
        source.name
    );
    path
}

/// Splits the file once for each of `ids`, as the only songs of the queue.
fn split(host: &mut Host, source: &Source, ids: &[&str], seconds: u64) {
    let _ = crate::media_routing::configure(crate::media_routing::Configuration {
        companion: std::env::var_os("BILIKARA_TEST_CAST_COMPANION").map(PathBuf::from),
        ..Default::default()
    });
    assert!(
        local_video::media::load().is_some(),
        "local video companion"
    );
    let file = generate(host, source, seconds);
    let original = std::fs::read(&file).unwrap();
    let data = host.context.directory.clone();
    local_video::register_sources(&data, &[&file]);
    let library = local_video::Library::test_library(&data);
    let mut template = library.first_test_input().item().unwrap();
    template.title = "Local song".into();
    template.display_title = "Local song".into();
    // Requested while its file was still being looked at.
    template.duration_ms = None;
    for id in ["song-one", "song-two", "song-three"] {
        host.post("/api/playlist/remove", json!({"item_id":id}))
            .unwrap();
    }
    Arc::get_mut(&mut host.context).unwrap().desktop = true;
    with_app(|app| {
        app.local_video = Some(library);
        app.native().desktop = true;
        app.native().local_split_ready = true;
        app.native().cache_policy.max_cache_items = 5;
        app.ensure_local_checkpoint().unwrap();
        for id in ids {
            let mut item = template.clone();
            item.id = (*id).into();
            app.native_execute(AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Alice".into(),
                requester_user_id: None,
                reset_av_delay: false,
                allow_repeat: true,
                now: 3.0,
            })?;
        }
        Ok(())
    })
    .unwrap();
    execute_cache_runtime(CacheRuntimeCommand::Start {}).unwrap();
    let (mut last, mut seen) = (String::new(), HashMap::new());
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        crate::native_host::cache::tick(&host.context, &mut last, &mut seen).unwrap();
        let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
        let mut items = snapshot.current_item.iter().chain(&snapshot.playlist);
        if items.all(|item| item.cache_status == "ready") {
            break;
        }
        let items = snapshot.current_item.iter().chain(&snapshot.playlist);
        for item in items {
            assert_ne!(item.cache_status, "failed", "{}", item.cache_message);
        }
        assert!(Instant::now() < deadline, "{} was not split", source.name);
        thread::sleep(Duration::from_millis(20));
    }
    execute_cache_runtime(CacheRuntimeCommand::Shutdown {}).unwrap();
    Arc::get_mut(&mut host.context).unwrap().desktop = false;
    let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
    for item in snapshot.current_item.iter().chain(&snapshot.playlist) {
        let known = item.duration_ms.unwrap();
        assert!(known.abs_diff(seconds * 1000) <= 1100, "{known} ms");
    }
    let kept: Vec<_> = (snapshot.current_item.unwrap().audio_variants.iter())
        .map(|track| track["page"].as_u64().unwrap() as u32)
        .collect();
    assert_eq!(kept, source.pages, "{}", source.name);
    assert_eq!(
        std::fs::read(&file).unwrap(),
        original,
        "the source is read only"
    );
}

/// Both locks: the cache worker and the state are those of the process.
fn serial() -> [std::sync::MutexGuard<'static, ()>; 2] {
    [&download_hook::SERIAL, &GLOBAL_APP_TEST_LOCK]
        .map(|lock| lock.lock().unwrap_or_else(|p| p.into_inner()))
}

/// The moments at which pictures flash and tones begin in a stream.
fn moments(path: &Path) -> [Vec<f64>; 2] {
    let output = ffmpeg()
        .arg("-i")
        .arg(path)
        .args(["-map", "0:v:0", "-vf"])
        .arg("scale=1:1:flags=area,signalstats,metadata=print:key=lavfi.signalstats.YAVG")
        .args(["-f", "null", "-", "-map", "0:a:0", "-af"])
        .args(["silencedetect=noise=-35dB:d=0.3", "-f", "null", "-"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    let after = |line: &str, key: &str| -> Option<f64> {
        let rest = line.split_once(key)?.1.trim_start();
        rest.split_whitespace().next()?.parse().ok()
    };
    let (mut at, mut dark) = (0.0, true);
    let mut found = [Vec::new(), Vec::new()];
    for line in text.lines() {
        if let Some(time) = after(line, "pts_time:") {
            at = time;
        } else if let Some(level) = after(line, "signalstats.YAVG=") {
            if dark && level > 150.0 {
                found[0].push(at);
            }
            dark = level < 100.0;
        } else if let Some(time) = after(line, "silence_end:") {
            found[1].push(time);
        }
    }
    found
}

/// The frequency of the last whole tone.
fn last_tone(path: &Path) -> f64 {
    let output = ffmpeg()
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "s16le", "-",
        ])
        .output()
        .unwrap();
    let samples: Vec<_> = (output.stdout.chunks_exact(2))
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    let blocks: Vec<_> = samples.chunks_exact(480).collect();
    let loud = |block: &&[i16]| block.iter().any(|s| s.unsigned_abs() > 2000);
    let mut run = 0;
    let mut last = 0..0;
    for (n, block) in blocks.iter().enumerate() {
        run = if loud(block) { run + 1 } else { 0 };
        // 200 of its 500 ms.
        if run == 30 {
            last = (n - 24) * 480..(n - 4) * 480;
        }
    }
    let tone = &samples[last];
    assert!(!tone.is_empty(), "no tone");
    let crossings = tone.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    crossings as f64 / 2.0 / (tone.len() as f64 / 48000.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    File(bool),
    Live(bool),
    Composited,
}
const WAYS: [Way; 5] = [
    Way::File(false),
    Way::File(true),
    Way::Live(false),
    Way::Live(true),
    Way::Composited,
];

struct Cast {
    host: Host,
    receiver: Receiver,
    way: Way,
    _plain: Option<WithoutL1>,
    _small: SmallShow,
}
impl Cast {
    fn new(host: Host, way: Way) -> Self {
        let small = SmallShow::new();
        let plain = matches!(way, Way::File(false) | Way::Live(false)).then(WithoutL1::new);
        if way == Way::File(true) {
            // Any edit makes the file a render that grows while it plays.
            host.post("/api/player/key-shift", json!({"key_shift":2}))
                .unwrap();
        }
        let receiver = if way == Way::Composited {
            // This begins at twelve seconds, with the first bytes unread.
            start_show(&host, "composited", false, false).0
        } else {
            let receiver = Receiver::new();
            receiver.state.lock().unwrap().captured_ts = Some(Vec::new());
            let mode = if matches!(way, Way::File(_)) {
                "file"
            } else {
                "live"
            };
            host.connect_mode(receiver.renderer(), mode);
            receiver
        };
        let cast = Self {
            host,
            receiver,
            way,
            _plain: plain,
            _small: small,
        };
        cast.plays("local-1");
        let level = match way {
            Way::File(l1) | Way::Live(l1) => ["L0", "L1"][usize::from(l1)],
            Way::Composited => "L2",
        };
        assert_eq!(
            cast.host.snapshot()["media_output"]["pipeline_level"],
            level
        );
        cast
    }
    fn plays(&self, id: &str) -> Value {
        self.host.wait(|s| {
            s["current_item"]["id"] == id
                && s["cast"]["owns_playback"] == true
                && s["cast"]["busy"] == false
                && s["cast"]["receiver_state"] == "playing"
                // Until then the pages keep the choice of a track closed.
                && s["media_output"]["audio_track_switch"] != "pending"
                && self.receiver.state.lock().unwrap().bytes > 0
        })
    }
    /// What the receiver reads within the next `seconds`.
    fn reads(&self, seconds: f64) -> PathBuf {
        thread::sleep(Duration::from_secs_f64(seconds));
        let ts = self.receiver.state.lock().unwrap().captured_ts.clone();
        let path = self.host.context.directory.join("captured.ts");
        std::fs::write(&path, ts.unwrap()).unwrap();
        path
    }
    fn forget(&self) {
        self.receiver.state.lock().unwrap().captured_ts = Some(Vec::new());
    }
    fn tone(&self, page: u32) -> f64 {
        let shift = if self.way == Way::File(true) {
            2.0
        } else {
            0.0
        };
        TONE * f64::from(page) * 2f64.powf(shift / 12.0)
    }
    fn keeps_the_source_private(&self) {
        let report = api::dispatch(
            &self.host.context,
            &self.host.identity,
            true,
            &Method::GET,
            "/api/cast/report",
            "",
            json!({}),
        )
        .unwrap()
        .to_string();
        let state = self.receiver.state.lock().unwrap();
        for text in state.set_uris.iter().chain([&report]) {
            assert!(!text.contains(MARK), "{text}");
        }
        let cast = self.host.snapshot()["cast"].to_string();
        assert!(!cast.contains(MARK), "{cast}");
    }
}

fn cast_with_tone(source: &Source, way: Way) {
    let mut host = Host::with_storage(40, false);
    split(&mut host, source, &["local-1"], 40);
    let cast = Cast::new(host, way);
    if way == Way::Composited {
        // Its first address was read before anything was kept.
        cast.forget();
        seek(&cast.host, 5.0);
        cast.host
            .wait(|_| count(&cast.receiver, "SetAVTransportURI") == 1);
        cast.plays("local-1");
    }
    let path = cast.reads(9.0);
    let [pictures, sounds] = moments(&path);
    let mut offsets = Vec::new();
    for at in &pictures {
        let nearest = (sounds.iter().map(|s| s - at)).min_by(|a, b| a.abs().total_cmp(&b.abs()));
        offsets.extend(nearest.filter(|offset| offset.abs() < 0.9));
    }
    eprintln!("{} {way:?} sound after picture {offsets:.3?}", source.name);
    assert!(offsets.len() >= 3, "{pictures:?} {sounds:?}");
    // The first one can be cut by the start of the stream.
    for offset in &offsets[1..offsets.len() - 1] {
        assert!(offset.abs() < 0.06, "{offsets:?}");
    }
    let (heard, expected) = (last_tone(&path), cast.tone(source.pages[0]));
    assert!((heard / expected - 1.0).abs() < 0.03, "{heard} {expected}");
    cast.keeps_the_source_private();
}

#[test]
#[ignore = "real local split and cast; needs a fixture FFmpeg"]
fn late_starts_stay_in_step_on_the_receiver() {
    let _serial = serial();
    for source in [&SOUND_LATE, &PICTURE_LATE, &ALL_LATE] {
        for way in WAYS {
            // Pictures that begin late come out at 29.8 a second in so short a
            // song. The MPEG-2 encoder of the test companion refuses that rate.
            if source.late[0] == 0.25 && way == Way::Composited && !cfg!(windows) {
                continue;
            }
            cast_with_tone(source, way);
        }
    }
}

#[test]
#[ignore = "real local split and cast; needs a fixture FFmpeg"]
fn converted_and_leftover_tracks_reach_the_receiver() {
    let _serial = serial();
    for source in [&SURROUND, &LOSSLESS, &THIRD] {
        for way in WAYS {
            cast_with_tone(source, way);
        }
    }
}

#[test]
#[ignore = "real local split and cast; needs a fixture FFmpeg"]
fn each_of_four_tracks_can_be_chosen_on_the_receiver() {
    let _serial = serial();
    // What is sent live and undecoded keeps its track, as with any song.
    for way in WAYS.into_iter().filter(|way| *way != Way::Live(false)) {
        let mut host = Host::with_storage(60, false);
        split(&mut host, &FOUR, &["local-1"], 60);
        let cast = Cast::new(host, way);
        for page in [2, 3, 4, 1] {
            // The last tone is that of the new track, whatever was read before.
            cast.forget();
            let item = cast.host.snapshot()["current_item"].clone();
            cast.host
                .post(
                    "/api/player/audio-variant",
                    json!({"item_id":item["id"],
                        "expected_item_incarnation_id":item["item_incarnation_id"],
                        "variant_id":format!("p{page}_track_{page}")}),
                )
                .unwrap();
            thread::sleep(Duration::from_millis(500));
            let snapshot = cast.plays("local-1");
            assert!(snapshot["cast"]["track_error"].is_null());
            let path = cast.reads(6.0);
            let (heard, expected) = (last_tone(&path), cast.tone(page));
            eprintln!("{way:?} track {page}: {heard:.0} Hz of {expected:.0}");
            assert!((heard / expected - 1.0).abs() < 0.03, "{heard} {expected}");
        }
        let played = cast.host.snapshot()["session_played"].clone();
        assert_eq!(played.as_array().unwrap().len(), 1);
    }
}

/// Ten songs, alternately from the user's file and from the network.
#[test]
#[ignore = "real local split and cast; needs a fixture FFmpeg"]
fn ten_songs_from_both_sources_follow_each_other() {
    let _serial = serial();
    for way in WAYS {
        let mut host = Host::with_storage(30, false);
        let locals = ["local-1", "local-2", "local-3", "local-4", "local-5"];
        split(&mut host, &FOUR, &locals, 30);
        let mut order = Vec::new();
        for (n, local) in locals.into_iter().enumerate() {
            let network = format!("network-{}", n + 1);
            host.song(&network, 30);
            order.extend([local.to_owned(), network]);
        }
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/native_host/cast_session/fixtures");
        let snapshot = with_app(|app| app.native_core_snapshot()).unwrap();
        for item in snapshot
            .playlist
            .iter()
            .filter(|i| !i.media_source.is_local())
        {
            let folder = (host.context.cache_root).join(&item.artifact_relative_directory);
            for (from, to) in [
                ("keyframes-30s.mp4", "video.mp4"),
                ("audio-30s.m4a", "audio.m4a"),
            ] {
                std::fs::copy(fixtures.join(from), folder.join(to)).unwrap();
            }
        }
        for (index, id) in order[1..].iter().enumerate() {
            host.post("/api/playlist/reorder", json!({"item_id":id,"index":index}))
                .unwrap();
        }
        let snapshot = host.snapshot();
        let queue: Vec<_> = (snapshot["playlist"].as_array().unwrap().iter())
            .map(|item| item["id"].as_str().unwrap())
            .collect();
        assert_eq!(queue, order[1..]);
        let cast = Cast::new(host, way);
        for (n, id) in order.iter().enumerate() {
            let snapshot = cast.plays(id);
            assert!(
                snapshot["cast"]["error_code"].is_null(),
                "{}",
                snapshot["cast"]
            );
            // On record once the receiver shows it, in order and only once.
            let snapshot = (cast.host).wait(|s| s["session_played"].as_array().unwrap().len() > n);
            let played: Vec<_> = (snapshot["session_played"].as_array().unwrap().iter())
                .map(|play| play["item_id"].as_str().unwrap())
                .collect();
            assert_eq!(played, order[..=n]);
            if n + 1 == order.len() {
                break;
            }
            thread::sleep(Duration::from_millis(700));
            assert_eq!(cast.host.snapshot()["current_item"]["id"], **id);
            let generation = cast.host.snapshot()["playback_generation"].clone();
            cast.host
                .post(
                    "/api/player/next",
                    json!({"playback_generation":generation}),
                )
                .unwrap();
        }
        let sets = count(&cast.receiver, "SetAVTransportURI");
        eprintln!("{way:?} ten songs, {sets} addresses");
        cast.keeps_the_source_private();
    }
}
