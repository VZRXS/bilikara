//! Retained next QR contracts and actual Host process fixture. Network coverage
//! lives in T2/T4/T5/T9 and the Node receiver scripts.
use super::*;

fn qr(base: &str, token: &str) -> String {
    let mut inner = Url::parse("https://conn.dolphinstar.cn/Remote").unwrap();
    inner
        .query_pairs_mut()
        .append_pair("url", base)
        .append_pair("token", token)
        .append_pair("name", "Fixture room");
    let mut outer = Url::parse("https://wx.chunk.cn/projection/login").unwrap();
    outer
        .query_pairs_mut()
        .append_pair(
            "projection_url",
            &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(inner.as_str()),
        )
        .append_pair("place_code", "fixture");
    outer.into()
}

#[test]
fn third_party_cast_codes_return_the_same_actionable_error_for_prepare_and_assistance() {
    for (url, code) in [
        ("https://tv.hpplay.cn/cast?token=synthetic", "purek_qr_lebo"),
        ("youzicast://pair?token=synthetic", "purek_qr_youzi"),
        (
            "https://qr.dangbei.com/cast?token=synthetic",
            "purek_qr_dangbei",
        ),
    ] {
        let error = Room::from_input(url).err().unwrap();
        assert_eq!(error.code, code);
        assert!(!error.message.contains("synthetic"));
    }
}

#[test]
fn home_code_uses_the_authorized_prepare_adapter_and_sanitized_projection() {
    let raw = "http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678&name=%B2%E2%CA%D4";
    let room = Room::from_input(raw).unwrap();
    assert_eq!(room.connection_type(), "purek");
    assert_eq!(room.room_kind(), Some("home"));
    assert_eq!(room.name, "测试");
    let private_link = room.authorization_url().unwrap().to_owned();
    assert_eq!(
        Room::from_input(&private_link).unwrap().room_kind(),
        Some("home")
    );
    let state = RoomState {
        room: Some(room),
        ..Default::default()
    };
    let snapshot = state.room_snapshot();
    assert_eq!(snapshot["room_kind"], "home");
    for secret in ["1234abcd", "192.168", "conn.dolphinstar"] {
        assert!(!snapshot.to_string().contains(secret));
    }
}
#[test]
fn qr_uses_t9_bounds_and_keeps_private_authorization_out_of_snapshots() {
    let raw = qr("http://192.168.1.8:1234/render", "a+b/c=&<");
    let room = Room::parse(&raw).unwrap();
    assert_eq!(room.authorization_url(), Some(raw.as_str()));
    assert_eq!(
        room.description.as_str(),
        "http://192.168.1.8:1234/render/description.xml"
    );
    for raw in [
        raw.replace("wx.chunk.cn", "evil.example"),
        format!("{raw}&place_code=duplicate"),
        qr("http://8.8.8.8", "x"),
        qr("http://user:pass@192.168.1.8", "x"),
    ] {
        assert!(Room::parse(&raw).is_err());
    }
    let state = RoomState {
        room: Some(room),
        ..Default::default()
    };
    let snapshot = state.room_snapshot().to_string();
    assert!(!snapshot.contains("a+b"));
    assert!(!snapshot.contains("projection_url"));
    assert!(!snapshot.contains("192.168"));
}

#[test]
fn ordinary_dlna_input_is_local_explicit_and_has_no_vendor_authorization() {
    let room = Room::from_input("http://192.168.1.8:8200/renderer/device.xml").unwrap();
    assert_eq!(room.connection_type(), "dlna");
    assert!(room.authorization.is_none());
    assert_eq!(room.description.path(), "/renderer/device.xml");
    for input in [
        "https://example.com/device.xml",
        "http://8.8.8.8/device.xml",
        "file:///tmp/device.xml",
        "http://user:pass@192.168.1.8/device.xml",
        "http://192.168.1.8/device.xml?token=secret",
        "http://192.168.1.8/device.xml#fragment",
        "http://[::1]/device.xml",
        "http://169.254.1.8/device.xml",
        "http://192.168.1.8/\ndevice.xml",
    ] {
        assert!(
            Room::from_input(input).is_err(),
            "invalid description input accepted"
        );
    }
    assert_eq!(
        Room::from_input(&qr("http://192.168.1.8", "opaque"))
            .unwrap()
            .connection_type(),
        "purek"
    );
    let state = RoomState {
        room: Some(room),
        ..Default::default()
    }
    .room_snapshot()
    .to_string();
    assert!(!state.contains("192.168") && !state.contains("device.xml"));
}

#[test]
fn qr_image_decode_works_without_browser_barcode_detector() {
    let raw = qr("http://192.168.1.8", "fixture");
    let code = crate::qr_image::encode_qr(&raw).unwrap();
    let width = (code.width() + 8) * 3;
    let mut pixels = vec![255; width * width];
    for y in 0..code.width() {
        for x in 0..code.width() {
            if code[(x, y)] == qrcode::Color::Dark {
                for yy in (y + 4) * 3..(y + 5) * 3 {
                    for xx in (x + 4) * 3..(x + 5) * 3 {
                        pixels[yy * width + xx] = 0;
                    }
                }
            }
        }
    }
    assert_eq!(
        decode(
            None,
            &json!({"width":width,"height":width,"pixels":STANDARD.encode(&pixels)})
        )
        .unwrap(),
        raw
    );
    assert!(decode(None, &json!({"width":577,"height":576,"pixels":""})).is_err());
    assert!(
        decode(
            None,
            &json!({"width":width,"height":width,"pixels":STANDARD.encode(vec![255;width*width])})
        )
        .is_err()
    );
}

#[test]
fn dense_room_qr_survives_a_photographed_screen() {
    // Synthetic camera frame: dense modules, skewed screen, antialiasing and
    // uneven screen brightness. No venue credentials or user photo is stored.
    let raw = format!(
        "{}&bill_id={}",
        qr("http://192.168.1.8", "fixture"),
        "7".repeat(90)
    );
    let code = crate::qr_image::encode_qr(&raw).unwrap();
    let width = 324;
    let height = 576;
    let mut pixels = vec![35; width * height];
    for y in 200..385 {
        for x in 45..225 {
            let mut level = 0.0;
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (px, py) = (x as f64 + dx, y as f64 + dy);
                let mut v = (py - 210.0) / 156.0;
                let mut u = 0.0;
                for _ in 0..4 {
                    let left = 62.0 - 10.0 * v;
                    u = (px - left) / (152.0 + 2.0 * v);
                    v = (py - 210.0 - 3.0 * u) / (150.0 + 9.0 * u);
                }
                let inside = (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v);
                let sx = (u * (code.width() + 8) as f64).floor() as isize - 4;
                let sy = (v * (code.width() + 8) as f64).floor() as isize - 4;
                let dark = inside
                    && sx >= 0
                    && sy >= 0
                    && sx < code.width() as isize
                    && sy < code.width() as isize
                    && code[(sx as usize, sy as usize)] == qrcode::Color::Dark;
                level += if !inside {
                    35.0
                } else if dark {
                    35.0 + 15.0 * u
                } else {
                    245.0 - 20.0 * v
                };
            }
            pixels[y * width + x] = (level / 4.0).round() as u8;
        }
    }
    assert_eq!(
        decode(
            None,
            &json!({"width":width,"height":height,"pixels":STANDARD.encode(pixels)})
        )
        .unwrap(),
        raw
    );
}

#[test]
fn photo_with_multiple_valid_rooms_is_ambiguous() {
    let width = 576;
    let height = 288;
    let mut pixels = vec![255; width * height];
    for (left, raw) in [
        (20, qr("http://192.168.1.8", "one")),
        (310, qr("http://192.168.1.9", "two")),
    ] {
        let code = crate::qr_image::encode_qr(&raw).unwrap();
        assert!((code.width() + 8) * 3 < height);
        for y in 0..code.width() {
            for x in 0..code.width() {
                if code[(x, y)] == qrcode::Color::Dark {
                    for yy in (y + 4) * 3..(y + 5) * 3 {
                        for xx in left + (x + 4) * 3..left + (x + 5) * 3 {
                            pixels[yy * width + xx] = 0;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        decode(
            None,
            &json!({"width":width,"height":height,"pixels":STANDARD.encode(pixels)})
        )
        .unwrap_err()
        .code,
        "purek_qr_image"
    );
}
/// The actual Host over HTTP on an isolated home, for a Node receiver script.
fn receiver_host(font: bool) -> (PathBuf, super::super::NativeHost) {
    use crate::app_state::AppStateRequest;
    let directory =
        PathBuf::from(std::env::var_os("BILIKARA_TEST_PUREK_HOME").expect("isolated test home"));
    let companion =
        PathBuf::from(std::env::var_os("BILIKARA_TEST_LIBAV_COMPANION").expect("P1 companion"));
    // A test process has one trusted companion; R1's fixture transport is
    // selected by the caller and still uses the admitted cancellation token.
    crate::media_routing::configure(crate::media_routing::Configuration {
        mode: Default::default(),
        companion: Some(companion),
    })
    .unwrap();
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
    let seed=serde_json::from_value(json!({"session_users":["Fixture singer"],"session_started_at":1.0,"session_played_file":"fixture.json","updated_at":1.0})).unwrap();
    assert!(
        crate::initialize_native_host(&directory, seed)
            .error()
            .is_none()
    );
    // The Node receiver suites exercise file Range, Seek, retry and rendered
    // DSP contracts before explicitly selecting live or composited delivery.
    // Its synthetic UDN is declared by tests/cast_receiver_support.mjs.
    with_app(|app| {
        use crate::app_state::cast::{Device, Mode};
        use sha2::{Digest, Sha256};
        let digest = format!("{:x}", Sha256::digest(b"uuid:node-cast-fixture"));
        let key = &digest[..32];
        let revision = app.native_core_snapshot()?.revision;
        app.cast_set_device(
            key,
            revision,
            Device {
                mode: Mode::File,
                ..Default::default()
            },
        )
    })
    .unwrap();
    let host = super::super::start(
        &directory,
        Arc::new(move |name| match name {
            "index.html" | "remote.html" => Some(Asset {
                bytes: b"<!doctype html><title>bilikara fixture</title>".to_vec(),
                mime: "text/html".into(),
            }),
            "fonts/SourceHanSans-VF.ttf" if font => Some(Asset {
                bytes: std::fs::read(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../static/fonts/SourceHanSans-VF.ttf"),
                )
                .unwrap(),
                mime: "font/ttf".into(),
            }),
            _ => None,
        }),
        true,
        None,
    )
    .unwrap();
    (directory, host)
}
#[test]
#[ignore = "requires Node 24 and real P1 companion; invoked by npm run test:purek-output"]
fn node_receiver_live_output_integration() {
    use crate::app_state::{AppStateRequest, CacheEvent};
    let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap();
    let composited = std::env::var_os("BILIKARA_TEST_PUREK_COMPOSITED").is_some();
    let (directory, host) = receiver_host(composited);
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tests/fixtures/bbdown");
    let l1 = std::env::var_os("BILIKARA_TEST_PUREK_L1").is_some();
    // This ignored fixture runs as the sole test in its own native process.
    if std::env::var_os("BILIKARA_TEST_PUREK_MONITOR").is_some()
        && std::env::var_os("BILIKARA_TEST_PUREK_EOF").is_none()
    {
        crate::cast_platform::install(Arc::new(
            crate::cast_platform::test_support::RecordingPlatform::default(),
        ))
        .unwrap();
        with_app(|app| {
            app.native().cast.fixture_network_wait = Some(Duration::from_secs(3));
            Ok(())
        })
        .unwrap();
    }
    let original_audio = std::env::var_os("BILIKARA_TEST_PUREK_AUDIO")
        .map(PathBuf::from)
        .unwrap_or_else(|| fixtures.join("audio.m4a"));
    let instrumental_audio = std::env::var_os("BILIKARA_TEST_PUREK_SECOND_AUDIO")
        .map(PathBuf::from)
        .unwrap_or_else(|| fixtures.join("audio-flac.mp4"));
    let long_video = directory.join("synthetic-l1-video.mp4");
    if l1 {
        if let Some(video) = std::env::var_os("BILIKARA_TEST_PUREK_VIDEO") {
            std::fs::copy(video, &long_video).unwrap();
        } else {
            extend_idr_fixture(&fixtures.join("video-reordered-start.mp4"), &long_video);
        }
    }
    with_app(|app|{
        for index in 0..if composited || std::env::var_os("BILIKARA_TEST_PUREK_CONTROLLER").is_some() || std::env::var_os("BILIKARA_TEST_PUREK_EOF").is_some(){3}else{2} {
            let id=format!("purek-fixture-{index}");
            let item=serde_json::from_value(json!({"id":id,"original_url":"https://example.test/song","resolved_url":"https://example.test/song","bvid":"BV1xx411c7mD","aid":1,"cid":index+1,"title":"Fixture song","part_title":"P1","display_title":"Fixture song","cover_url":"","embed_url":"","selected_pages":[1],"selected_cids":[index+1],"selected_durations":[1],"selected_parts":["P1"],"available_pages":[1],"available_cids":[index+1],"available_durations":[1],"available_parts":["P1"]})).unwrap();
            app.native_execute(AppStateRequest::AddItem{schema_version:1,item,position:"tail".into(),requester_name:"Fixture singer".into(),requester_user_id:None,reset_av_delay:false,allow_repeat:true,now:2.0})?;
            if index==2 && !composited {continue;}
            let item=app.native_core_snapshot()?.current_item.into_iter().chain(app.native_core_snapshot()?.playlist).find(|i|i.id==id).unwrap();
            let reservation=app.reserve_runtime_attempt(&id,&item.item_incarnation_id).unwrap();
            let relative=&reservation.artifact_relative_directory;
            let path=host.context.cache_root.join(relative);std::fs::create_dir_all(&path).unwrap();
            std::fs::copy(if l1{long_video.clone()}else{fixtures.join("video-reordered-start.mp4")},path.join("video.mp4")).unwrap();
            std::fs::copy(&original_audio,path.join("audio.m4a")).unwrap();
            let mut variants=vec![json!({"id":"original","label":"Original","page":1,"audio_url":format!("/media/{relative}/audio.m4a")})];
            if l1 {std::fs::copy(&instrumental_audio,path.join("instrumental.mp4")).unwrap();variants.push(json!({"id":"instrumental","label":"Instrumental","page":1,"audio_url":format!("/media/{relative}/instrumental.mp4")}));}
            let event:CacheEvent=serde_json::from_value(json!({"kind":"ready","message":"ready","video_relative_path":format!("{relative}/video.mp4"),"video_media_url":format!("/media/{relative}/video.mp4"),"audio_variants":variants,"selected_audio_variant_id":"original","item_incarnation_id":reservation.item_incarnation_id,"artifact_set_id":reservation.artifact_set_id,"artifact_relative_directory":relative})).unwrap();
            app.native_execute(AppStateRequest::ApplyCacheEvent{schema_version:1,item_id:id,cache_attempt_token:reservation.cache_attempt_token,event,now:3.0})?;
        }Ok(())
    }).unwrap();
    let result = std::process::Command::new(
        std::env::var_os("BILIKARA_TEST_NODE").expect("Node executable"),
    )
    .arg(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(
                if std::env::var_os("BILIKARA_TEST_PUREK_MONITOR").is_some() {
                    "tests/purek_monitor_receiver.mjs"
                } else if std::env::var_os("BILIKARA_TEST_PUREK_COMPOSITED").is_some() {
                    "tests/cast_l2_receiver.mjs"
                } else if std::env::var_os("BILIKARA_TEST_PUREK_COMPATIBILITY").is_some() {
                    "tests/purek_compatibility_receiver.mjs"
                } else if std::env::var_os("BILIKARA_TEST_PUREK_CONTROLLER").is_some() {
                    "tests/purek_controller_receiver.mjs"
                } else {
                    "tests/purek_output.test.mjs"
                },
            ),
    )
    .arg(if l1 { "--receiver-l1" } else { "--receiver" })
    .env("BILIKARA_TEST_PUREK_BOOTSTRAP", host.bootstrap_url())
    .output()
    .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        String::from_utf8(result.stdout)
            .unwrap()
            .contains("purek-node-receiver-ok")
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while with_app(|app| Ok(app.artifact_reader_count())).unwrap() != 0 && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(with_app(|app| Ok(app.artifact_reader_count())).unwrap(), 0);
    drop(host);
    crate::execute_app_state(AppStateRequest::Shutdown { schema_version: 1 });
}

/// A long-running Host for `tests/run_cast_l2_endurance.mjs`: the driver
/// controls it over HTTP like the real pages do, and asks here only for what
/// needs a network otherwise, a requested song and its finished download.
#[test]
#[ignore = "endurance run; invoked by tests/run_cast_l2_endurance.mjs"]
fn node_receiver_endurance_host() {
    use std::io::{BufRead, BufReader, Write};
    let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap();
    let (_, host) = receiver_host(true);
    // "200-1600": how long every sync of a save takes (milliseconds).
    let _slow = std::env::var("BILIKARA_ENDURANCE_SLOW_DISK")
        .ok()
        .and_then(|range| {
            let (from, to) = range.split_once('-')?;
            Some(crate::native_host_storage::slow_disk::SlowDisk::between(
                from.parse().ok()?,
                to.parse().ok()?,
            ))
        });
    let mut child = std::process::Command::new(
        std::env::var_os("BILIKARA_TEST_NODE").expect("Node executable"),
    )
    .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/cast_l2_endurance.mjs"))
    .env("BILIKARA_TEST_PUREK_BOOTSTRAP", host.bootstrap_url())
    .env("BILIKARA_TEST_HOST_PID", std::process::id().to_string())
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .spawn()
    .unwrap();
    let mut answers = child.stdin.take().unwrap();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        let Some(request) = line.strip_prefix("@host ") else {
            println!("{line}");
            continue;
        };
        let request: Value = serde_json::from_str(request).unwrap();
        let ready = request["ready"].as_bool().unwrap();
        endurance_song(&host.context.cache_root, &request, ready);
        let readers = with_app(|app| Ok(app.artifact_reader_count())).unwrap();
        writeln!(answers, "{}", json!({"readers": readers})).unwrap();
    }
    assert!(child.wait().unwrap().success(), "the driver failed");
    drop(host);
    crate::execute_app_state(crate::app_state::AppStateRequest::Shutdown { schema_version: 1 });
}
/// Requests a song unless it already waits, and publishes its download when
/// `ready`. Without that the Host's own download runs and fails offline.
fn endurance_song(cache_root: &Path, request: &Value, ready: bool) {
    use crate::app_state::AppStateRequest;
    let (id, title, song) = (
        request["id"].as_str().unwrap(),
        &request["title"],
        &request["song"],
    );
    let seconds = &song["seconds"];
    let item: crate::app_state::PlaylistItem = serde_json::from_value(json!({
        "id":id,"original_url":"https://example.test/song","resolved_url":"https://example.test/song",
        "bvid":song["bvid"],"aid":1,"cid":1,"title":title,"part_title":"P1","display_title":title,"cover_url":"","embed_url":"",
        "selected_pages":[1],"selected_cids":[1],"selected_durations":[seconds],"selected_parts":["P1"],
        "available_pages":[1],"available_cids":[1],"available_durations":[seconds],"available_parts":["P1"]
    }))
    .unwrap();
    let waiting = |app: &mut crate::app_state::AppState| {
        let snapshot = app.native_core_snapshot().unwrap();
        let mut items = snapshot.current_item.into_iter().chain(snapshot.playlist);
        items.find(|item| item.id == id)
    };
    // Every step commits by itself, like the requests and downloads it stands for.
    with_app(|app| {
        if waiting(app).is_none() {
            app.native_execute(AppStateRequest::AddItem {
                schema_version: 1,
                item,
                position: "tail".into(),
                requester_name: "Fixture singer".into(),
                requester_user_id: None,
                reset_av_delay: false,
                allow_repeat: true,
                now: super::super::now(),
            })?;
        }
        Ok(())
    })
    .unwrap();
    let files: Vec<_> = [
        ("video", &song["video"]),
        ("original", &song["audio"]["original"]),
        ("instrumental", &song["audio"]["instrumental"]),
    ]
    .into_iter()
    .map(|(track, source)| {
        let source = Path::new(source.as_str().unwrap());
        let name = format!("{track}.{}", source.extension().unwrap().to_str().unwrap());
        (track, source, name)
    })
    .collect();
    let mut published = !ready;
    while !published {
        let attempt = with_app(|app| {
            let incarnation = waiting(app).unwrap().item_incarnation_id;
            Ok(app.reserve_runtime_attempt(id, &incarnation).unwrap())
        })
        .unwrap();
        let relative = &attempt.artifact_relative_directory;
        let directory = cache_root.join(relative);
        std::fs::create_dir_all(&directory).unwrap();
        for (_, source, name) in &files {
            // Cached files are never rewritten; a link spares a loaded disk.
            let target = directory.join(name);
            if std::fs::hard_link(source, &target).is_err() {
                std::fs::copy(source, &target).unwrap();
            }
        }
        let url = |name: &str| format!("/media/{relative}/{name}");
        let variants: Vec<_> = files[1..]
            .iter()
            .map(
                |(track, _, name)| json!({"id":track,"label":track,"page":1,"audio_url":url(name)}),
            )
            .collect();
        let event = serde_json::from_value(json!({
            "kind":"ready","message":"ready","video_relative_path":format!("{relative}/{}", files[0].2),
            "video_media_url":url(&files[0].2),"audio_variants":variants,"selected_audio_variant_id":"original",
            "item_incarnation_id":attempt.item_incarnation_id,"artifact_set_id":attempt.artifact_set_id,
            "artifact_relative_directory":relative
        }))
        .unwrap();
        let result = with_app(|app| {
            app.native_execute(AppStateRequest::ApplyCacheEvent {
                schema_version: 1,
                item_id: id.into(),
                cache_attempt_token: attempt.cache_attempt_token,
                event,
                now: super::super::now(),
            })
        });
        // The Host's own attempt may have started in between; it is replaced.
        published = match result {
            Ok(_) => true,
            Err(error) if error.code == "cache_attempt_superseded" => false,
            Err(error) => panic!("{error:?}"),
        };
    }
}

// Repeat only an existing IDR packet, without a video encoder/CLI. This longer
// test-only file makes real Host parameter edits occur before pipeline EOF.
fn extend_idr_fixture(source: &Path, destination: &Path) {
    use mp4::{
        AvcConfig, MediaConfig, Mp4Config, Mp4Reader, Mp4Sample, Mp4Writer, TrackConfig, TrackType,
    };
    // mp4 0.14 does not provide reliable fragmented sample byte offsets. First
    // use the real validated copy-remuxer, then read its ordinary sample table.
    let companion = crate::media_routing::output_companion().unwrap();
    let probe = unsafe { crate::experimental_libav::LibavMetadataProbe::load(companion) }.unwrap();
    let flat = destination.with_extension("flat.mp4");
    probe
        .copy_remux_mp4(
            &crate::experimental_libav::CopyRemuxRequest {
                source,
                destination: &flat,
                expected_kind: crate::ExpectedMediaKind::Video,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    let file = std::fs::File::open(flat).unwrap();
    let length = file.metadata().unwrap().len();
    let mut reader = Mp4Reader::read_header(file, length).unwrap();
    let (&id, track) = reader.tracks().iter().next().unwrap();
    let config = AvcConfig {
        width: track.width(),
        height: track.height(),
        seq_param_set: track.sequence_parameter_set().unwrap().to_vec(),
        pic_param_set: track.picture_parameter_set().unwrap().to_vec(),
    };
    let sample = reader.read_sample(id, 1).unwrap().unwrap();
    assert!(sample.is_sync);
    let file = std::fs::File::create(destination).unwrap();
    let mut writer = Mp4Writer::write_start(
        file,
        &Mp4Config {
            major_brand: "isom".parse().unwrap(),
            minor_version: 512,
            compatible_brands: vec!["isom".parse().unwrap(), "avc1".parse().unwrap()],
            timescale: 1000,
        },
    )
    .unwrap();
    writer
        .add_track(&TrackConfig {
            track_type: TrackType::Video,
            timescale: 24000,
            language: "und".into(),
            media_conf: MediaConfig::AvcConfig(config),
        })
        .unwrap();
    let frames = if std::env::var_os("BILIKARA_TEST_PUREK_MONITOR").is_some()
        && std::env::var_os("BILIKARA_TEST_PUREK_EOF").is_none()
    {
        864
    } else {
        144
    };
    for n in 0..frames {
        writer
            .write_sample(
                1,
                &Mp4Sample {
                    start_time: n * 1001,
                    duration: 1001,
                    rendering_offset: 0,
                    is_sync: true,
                    bytes: sample.bytes.clone(),
                },
            )
            .unwrap();
    }
    writer.write_end().unwrap();
}
