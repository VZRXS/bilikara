// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Injected platform failures through the whole cast session: the selecting
//! compositor, the show, the worker and a loopback receiver. The platform
//! emits real H.264 units, so only its behaviour is scripted.
use super::endpoint::{count, preference, start_l2};
use super::*;
use crate::cast_compositor::{
    self, CodecCandidate, CodecSide, Failure, FailureKind, Overlay, Request, Source, Unit,
    frame::{Copies, Frame, Track},
    select::{Candidates, CodecPlatform, CodecStream, Limits, Poll, Selecting},
    telemetry::StreamFacts,
    wire,
};

#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Work,
    /// Never a picture.
    Silent,
    /// Works, then stops without an error.
    StallAfter(u32),
}
#[derive(Default)]
struct Device {
    started: usize,
    live: usize,
    most_live: usize,
}
struct Platform {
    picture: Arc<Vec<u8>>,
    /// For each start in order; the last one repeats.
    script: Arc<Mutex<Vec<Behaviour>>>,
    device: Arc<Mutex<Device>>,
}
fn codec(name: &str) -> CodecCandidate {
    CodecCandidate {
        name: name.into(),
        hardware: Some(true),
        software_only: Some(false),
        supports_format: true,
        surface: true,
        ..Default::default()
    }
}
/// The fixture's first picture as one Annex B unit with its parameter sets.
fn picture() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/native_host/cast_session/fixtures/keyframes-30s.mp4");
    let file = std::fs::File::open(path).unwrap();
    let size = file.metadata().unwrap().len();
    let mut reader = mp4::Mp4Reader::read_header(std::io::BufReader::new(file), size).unwrap();
    let (id, track) = reader
        .tracks()
        .iter()
        .find(|(_, t)| t.track_type().ok() == Some(mp4::TrackType::Video))
        .map(|(id, t)| (*id, t))
        .unwrap();
    let mut unit = Vec::new();
    for set in [
        track.sequence_parameter_set().unwrap(),
        track.picture_parameter_set().unwrap(),
    ] {
        unit.extend_from_slice(&[0, 0, 0, 1]);
        unit.extend_from_slice(set);
    }
    let sample = reader.read_sample(id, 1).unwrap().unwrap();
    let mut rest = &sample.bytes[..];
    while rest.len() >= 4 {
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        unit.extend_from_slice(&[0, 0, 0, 1]);
        unit.extend_from_slice(&rest[4..4 + len]);
        rest = &rest[4 + len..];
    }
    unit
}
struct Stream {
    picture: Arc<Vec<u8>>,
    behaviour: Behaviour,
    request: Request,
    frame: u32,
    device: Arc<Mutex<Device>>,
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.device.lock().unwrap().live -= 1;
    }
}
impl CodecStream for Stream {
    fn poll(&mut self, wait: Duration) -> Result<Poll, Failure> {
        let limit = match self.behaviour {
            Behaviour::Work => u32::MAX,
            Behaviour::Silent => 0,
            Behaviour::StallAfter(frames) => frames,
        };
        if self.frame >= limit {
            thread::sleep(wait);
            return Ok(Poll::Pending);
        }
        let time = self.request.start_us + i64::from(self.frame) * 1_000_000 / 30;
        if time >= self.request.end_us {
            return Ok(Poll::Ended);
        }
        self.frame += 1;
        Ok(Poll::Unit(Unit {
            data: self.picture.to_vec(),
            key: true,
            pts_us: time,
            dts_us: time,
        }))
    }
    fn set_overlay(&mut self, _: Overlay<'_>) -> Result<(), String> {
        Ok(())
    }
    /// In the Android bridge's own format, one overlay upload per stream.
    fn facts(&mut self) -> StreamFacts {
        let newest = i64::from(self.frame.saturating_sub(1)) * 1_000_000 / 30;
        let mut values = [0; 17];
        values[0] = i64::from(self.frame);
        values[7] = 320 * 180;
        values[9] = i64::from(self.frame > 0);
        values[11] = 1;
        values[14] = self.request.start_us + newest;
        values[15] = values[14];
        let track = |width, height| Track {
            frame: Frame {
                generation: self.request.generation,
                ..Frame::whole(width, height)
            },
            fps_milli: Some(30_000),
        };
        let input = (self.request.source != Source::Blank).then(|| track(160, 90));
        let output = track(self.request.width, self.request.height);
        wire::facts(&values, input, output, Copies::default())
    }
}
impl CodecPlatform for Platform {
    fn name(&self) -> &'static str {
        "test_platform"
    }
    fn candidates(&self, _: &Request) -> Result<Candidates, Failure> {
        Ok(Candidates {
            decoders: vec![codec("test.decoder")],
            encoders: vec![codec("test.encoder")],
        })
    }
    fn start(
        &self,
        request: &Request,
        _: Option<&CodecCandidate>,
        _: &CodecCandidate,
        _: i64,
    ) -> Result<Box<dyn CodecStream>, Failure> {
        let behaviour = {
            let mut script = self.script.lock().unwrap();
            if script.len() > 1 {
                script.remove(0)
            } else {
                script[0]
            }
        };
        let mut device = self.device.lock().unwrap();
        device.started += 1;
        device.live += 1;
        device.most_live = device.most_live.max(device.live);
        // A single hardware instance, like a small device.
        if device.live > 1 {
            device.live -= 1;
            return Err(Failure::new(
                FailureKind::Resources,
                CodecSide::Encoder,
                "one instance",
            ));
        }
        Ok(Box::new(Stream {
            picture: self.picture.clone(),
            behaviour,
            request: request.clone(),
            frame: 0,
            device: self.device.clone(),
        }))
    }
}
struct Injected {
    script: Arc<Mutex<Vec<Behaviour>>>,
    device: Arc<Mutex<Device>>,
    _replaced: cast_compositor::tests::Replaced,
}
fn inject(script: &[Behaviour]) -> Injected {
    let platform = Platform {
        picture: Arc::new(picture()),
        script: Arc::new(Mutex::new(script.to_vec())),
        device: Arc::default(),
    };
    let (script, device) = (platform.script.clone(), platform.device.clone());
    let compositor = Selecting::with_limits(
        platform,
        Limits {
            poll: Duration::from_millis(20),
            first: Duration::from_millis(300),
            start: Duration::from_millis(900),
            stall: Duration::from_millis(400),
            backoff: Duration::from_millis(20),
        },
    );
    Injected {
        script,
        device,
        _replaced: cast_compositor::tests::replace(Arc::new(compositor)),
    }
}
fn pipeline(host: &Host) -> Value {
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
    report["diagnostics"]["cast"]["output"]["composite_pipeline"].clone()
}

#[test]
#[ignore = "real composited cast with an injected platform"]
fn l2_without_a_first_picture_uses_pure_media_and_can_be_chosen_again() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let injected = inject(&[Behaviour::Work]);
    let host = Host::with_duration(30);
    let (receiver, _) = start_l2(&host, false, false);
    assert_eq!(
        host.snapshot()["media_output"]["composite_encoder"],
        "test_platform"
    );
    preference(&host, "picture", "pure");
    host.wait(|s| s["media_output"]["pipeline_level"] != "L2" && s["cast"]["busy"] == false);
    // The encoder stops working between two uses.
    *injected.script.lock().unwrap() = vec![Behaviour::Silent];
    let song = host.snapshot()["current_item"]["id"].clone();
    let begun = Instant::now();
    preference(&host, "picture", "composited");
    let refused = host.wait(|s| {
        s["media_output"]["composite_reason"] == "composite_timeout"
            && s["cast"]["receiver_state"] == "playing"
            && s["cast"]["busy"] == false
    });
    assert!(begun.elapsed() < Duration::from_secs(15), "bounded");
    assert_eq!(refused["cast"]["connected"], true);
    assert_eq!(refused["cast"]["output_enabled"], true);
    assert_ne!(refused["media_output"]["pipeline_level"], "L2");
    assert_eq!(
        refused["current_item"]["id"], song,
        "no song was passed over"
    );
    assert_eq!(injected.device.lock().unwrap().live, 0);
    assert_eq!(injected.device.lock().unwrap().most_live, 1);
    // Choosing it again after the device recovered works.
    *injected.script.lock().unwrap() = vec![Behaviour::Work];
    preference(&host, "picture", "pure");
    host.wait(|s| s["media_output"]["composite_reason"].is_null() && s["cast"]["busy"] == false);
    preference(&host, "picture", "composited");
    host.wait(|s| {
        s["media_output"]["pipeline_level"] == "L2" && s["cast"]["receiver_state"] == "playing"
    });
    assert!(receiver.state.lock().unwrap().bytes > 0);
}

#[test]
#[ignore = "real composited cast with an injected platform"]
fn l2_stall_while_playing_resumes_the_same_song_on_the_same_address() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let injected = inject(&[Behaviour::StallAfter(150), Behaviour::Work]);
    let host = Host::with_duration(30);
    let (receiver, uri) = start_l2(&host, false, false);
    let before = host.snapshot();
    let until = Instant::now() + Duration::from_secs(15);
    while pipeline(&host)["failures"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < until, "the stall is noticed");
        thread::sleep(Duration::from_millis(100));
    }
    thread::sleep(Duration::from_secs(3));
    let after = host.snapshot();
    assert_eq!(after["media_output"]["pipeline_level"], "L2");
    assert_eq!(after["current_item"]["id"], before["current_item"]["id"]);
    assert_eq!(after["playback_generation"], before["playback_generation"]);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0, "no new address");
    assert_eq!(receiver.state.lock().unwrap().uri.as_deref(), Some(&*uri));
    let report = pipeline(&host);
    let failure = &report["failures"][0];
    assert_eq!(failure["kind"], "stalled", "{report}");
    assert_eq!(failure["segment"], "play");
    assert_eq!(failure["action"], "retry");
    assert_eq!(report["failures"].as_array().unwrap().len(), 1);
    assert_eq!(report["encoder"]["name"], "test.encoder");
    // Both runs of the song kept the contract, and their counters joined.
    assert_eq!(report["frame_faults"], json!({}), "{report}");
    assert_eq!(report["frame_storage"], "surface_texture");
    assert!(report["newest_sent_us"].is_i64(), "{report}");
    assert!(
        report["counters"]["frames"].as_u64() > Some(150),
        "{report}"
    );
    let copies = &report["counters"]["copies"];
    assert_eq!(copies["overlay_upload"]["count"], 2, "{copies}");
    assert_eq!(copies["overlay_upload"]["bytes"], 2 * 320 * 180 * 4);
    assert_eq!(copies["picture_readback"], json!({"count": 0, "bytes": 0}));
    assert_eq!(copies["encoder_input"], Value::Null, "the system's own");
    assert_eq!(report["system_copies"], "unknown");
    for mark in ["first_keyframe_ms", "published_ms"] {
        assert!(report["milestones"][mark].is_u64(), "{mark}: {report}");
    }
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
    assert_eq!(injected.device.lock().unwrap().live, 0);
}

/// The switch, the show, the worker and a receiver around a GPU that works,
/// is paused, and is then lost twice while the song plays. The companion's stand-ins
/// script the device only. The switch is read from the environment, so this
/// runs in its own process.
#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; stand-in GPU and encoder"]
fn l2_lost_gpu_is_replaced_once_and_then_done_without() {
    if std::env::var_os("BILIKARA_TEST_CAST_GPU_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_host::cast_session::tests::pipeline_faults::l2_lost_gpu_is_replaced_once_and_then_done_without",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BILIKARA_TEST_CAST_GPU_CHILD", "1")
            .env("BILIKARA_CAST_GPU", "on")
            // The stand-in encoder does not compress.
            .env("BILIKARA_TEST_CAST_SHOW_SIZE", "64x36")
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
    let companion = media::probe().unwrap();
    // SAFETY: only the same-build test companion exports these.
    let (encoders, gpu) = unsafe {
        (
            std::mem::transmute::<*mut std::ffi::c_void, unsafe extern "C" fn(u32)>(
                companion.test_symbol(c"bm_test_l2_v1"),
            ),
            std::mem::transmute::<*mut std::ffi::c_void, unsafe extern "C" fn(u32, u32) -> u32>(
                companion.test_symbol(c"bm_test_l2_gpu_v1"),
            ),
        )
    };
    const DEVICE_LOST: u32 = 7;
    unsafe {
        encoders(15);
        gpu(0, 0);
    }
    let host = Host::with_duration(30);
    let (receiver, uri) = start_l2(&host, false, false);
    // It gets a still picture for a pause.
    receiver.state.lock().unwrap().fault_on = Some("Pause");
    let before = host.snapshot();
    let report = pipeline(&host);
    assert_eq!(report["gpu_api"], "d3d11_warp", "{report}");
    assert_eq!(report["first_level"], "gpu_full", "{report}");
    assert_eq!(report["level"], "gpu_full", "{report}");
    assert_eq!(report["level_steps"], json!([]), "{report}");
    // The song is short: wait for what has to happen, not for a time.
    let until = |what: &str, happened: &dyn Fn(&Value) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let report = pipeline(&host);
            if happened(&report) {
                return report;
            }
            assert!(Instant::now() < deadline, "{what}: {report}");
            thread::sleep(Duration::from_millis(50));
        }
    };
    let count_of = |report: &Value, name: &str| report["counters"][name].as_u64().unwrap();
    let pause = || {
        let held = count_of(&pipeline(&host), "held");
        host.command("pause");
        until("a pause", &|report| count_of(report, "held") > held)
    };
    let play = || {
        let moving = |report: &Value| count_of(report, "frames") - count_of(report, "held");
        let shown = moving(&pipeline(&host));
        host.command("play");
        until("playing", &|report| moving(report) > shown + 15)
    };
    // A pause is composed in system memory for the same encoder, and the song
    // returns to the GPU.
    let paused = pause();
    assert_eq!(paused["frame_storage"], "cpu_planes", "{paused}");
    let resumed = play();
    assert_eq!(resumed["frame_storage"], "d3d11_texture", "{resumed}");
    assert_eq!(resumed["failures"], json!([]), "{resumed}");

    // Lost once: a new device continues the song at the same level.
    let opened = unsafe { gpu(DEVICE_LOST | 256, 30) };
    assert!(opened >= 2, "opened again after the pause: {opened}");
    let steps_taken = |report: &Value| report["level_steps"].as_array().unwrap().len();
    until("the first loss", &|report| steps_taken(report) == 1);
    let frames = count_of(&pipeline(&host), "frames");
    let replaced = until("the new device", &|report| {
        count_of(report, "frames") > frames + 15
    });
    assert_eq!(replaced["level"], "gpu_full", "{replaced}");
    assert_eq!(replaced["frame_storage"], "d3d11_texture", "{replaced}");
    // Lost again: the processor composes from here on.
    let opened = opened + 1;
    assert_eq!(unsafe { gpu(DEVICE_LOST, 30) }, opened);
    until("the second loss", &|report| {
        report["level"] == "cpu_hw_encode"
    });
    // The device would work again; this output does not ask any more.
    pause();
    play();
    assert_eq!(unsafe { gpu(0, 0) }, opened, "off for this output");
    let after = host.snapshot();
    assert_eq!(after["media_output"]["pipeline_level"], "L2");
    assert_eq!(after["current_item"]["id"], before["current_item"]["id"]);
    assert_eq!(after["playback_generation"], before["playback_generation"]);
    assert_eq!(count(&receiver, "SetAVTransportURI"), 0, "no new address");
    assert_eq!(receiver.state.lock().unwrap().uri.as_deref(), Some(&*uri));
    let report = pipeline(&host);
    let failures = report["failures"].as_array().unwrap();
    assert_eq!(failures.len(), 2, "{report}");
    for failure in failures {
        assert_eq!(failure["kind"], "gpu_context_lost");
        assert_eq!(failure["side"], "pipeline");
        assert_eq!(failure["segment"], "play");
        assert_eq!(failure["action"], "retry");
    }
    let steps = |report: &Value| -> Vec<[String; 3]> {
        let steps = report["level_steps"].as_array().unwrap();
        let text = |step: &Value, key: &str| step[key].as_str().unwrap().to_owned();
        steps
            .iter()
            .map(|step| ["from", "cause", "to"].map(|key| text(step, key)))
            .collect()
    };
    assert_eq!(
        steps(&report),
        [
            ["gpu_full", "device_lost", "gpu_full"],
            ["gpu_full", "device_lost", "cpu_hw_encode"],
        ]
    );
    assert_eq!(report["level"], "cpu_hw_encode");
    assert_eq!(report["frame_storage"], "cpu_planes");
    assert_eq!(report["encoder"]["name"], "media_foundation_hardware");
    assert_eq!(report["output"]["pixel_format"], "nv12");
    // The next output does not start above what last worked in this process.
    let key = before["cast"]["selected"].clone();
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    host.wait(|s| {
        s["media_output"]["pipeline_level"] == "L2" && s["cast"]["receiver_state"] == "playing"
    });
    let next = pipeline(&host);
    assert_eq!(next["level"], "cpu_hw_encode", "{next}");
    assert_eq!(next["first_level"], "cpu_hw_encode", "{next}");
    assert_eq!(next["level_steps"], json!([]), "{next}");
    assert_eq!(unsafe { gpu(0, 0) }, opened, "and asks for no device");
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
    unsafe { encoders(0) };
}

#[test]
#[ignore = "real composited cast with an injected platform"]
fn l2_cancelled_starts_release_the_device_for_the_next_one() {
    let _serial = GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let injected = inject(&[Behaviour::Work]);
    let host = Host::with_duration(30);
    let (_receiver, _) = start_l2(&host, false, false);
    let key = host.snapshot()["cast"]["selected"].clone();
    for _ in 0..3 {
        *injected.script.lock().unwrap() = vec![Behaviour::Silent];
        host.post("/api/cast/disconnect", json!({})).unwrap();
        host.wait(|s| s["cast"]["phase"] == "idle");
        host.post("/api/cast/connect", json!({"device_key":key}))
            .unwrap();
        thread::sleep(Duration::from_millis(150));
    }
    host.post("/api/cast/disconnect", json!({})).unwrap();
    host.wait(|s| s["cast"]["phase"] == "idle");
    assert_eq!(injected.device.lock().unwrap().live, 0);
    *injected.script.lock().unwrap() = vec![Behaviour::Work];
    host.post("/api/cast/connect", json!({"device_key":key}))
        .unwrap();
    host.wait(|s| {
        s["media_output"]["pipeline_level"] == "L2" && s["cast"]["receiver_state"] == "playing"
    });
    assert_eq!(injected.device.lock().unwrap().most_live, 1);
}
