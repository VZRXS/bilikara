// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What plays, measures and monitors a prepared group. The groups are real; the
//! single template song is the only file the library knows.
use super::*;
use crate::native_host::{ear_monitor, native_output};

fn with_group(name: &str, check: impl Fn(&HostContext, &PlaylistItem)) {
    let sample = media_fixture(name);
    host_scenario(ready_network, |context| {
        let song = setup(context, &sample);
        song.add("song");
        check(context, &committed(context, "song"));
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures, including generateLocalOnly"]
fn a_song_requested_before_its_inspection_has_its_length_once_it_is_ready() {
    let sample = media_fixture("holes.mkv");
    host_scenario(ready_network, |context| {
        let mut song = setup(context, &sample);
        song.template.duration_ms = None;
        assert_eq!(song.add("song").duration_ms, None);
        let ready = committed(context, "song");
        let length = ready.duration_ms.expect("length of the finished group");
        assert!((11_900..=12_100).contains(&length), "{length}");
        // A length that was known at the request stays as it was shown.
        song.template.duration_ms = Some(12_345);
        song.add("again");
        assert_eq!(committed(context, "again").duration_ms, Some(12_345));
    });
    // Two seconds of picture, five of sound: the song ends with the sound.
    let sample = media_fixture("sound-long.mkv");
    host_scenario(ready_network, |context| {
        let mut song = setup(context, &sample);
        song.template.duration_ms = None;
        song.add("song");
        let length = committed(context, "song").duration_ms.unwrap();
        assert!((4_900..=5_100).contains(&length), "{length}");
    });
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures, including generateLocalOnly"]
fn the_local_pipeline_takes_any_track_and_refuses_a_picture_it_cannot_pass_on() {
    // Pages 1, 2 and 3 of `three.mkv`; `holes.mkv` skips one.
    for (name, selected, opened) in [
        ("three.mkv", "p1_track_1", vec!["p1_track_1", "p2_track_2"]),
        ("three.mkv", "p3_track_3", vec!["p1_track_1", "p3_track_3"]),
        ("holes.mkv", "p3_track_3", vec!["p1_track_1", "p3_track_3"]),
        ("lossless.mkv", "p1_track_1", vec!["p1_track_1"]),
    ] {
        with_group(name, |context, item| {
            with_app(|app| {
                app.native_execute(AppStateRequest::SetAudioVariant {
                    schema_version: 1,
                    item_id: item.id.clone(),
                    expected_item_incarnation_id: item.item_incarnation_id.clone(),
                    variant_id: selected.into(),
                    now: 5.0,
                })
            })
            .unwrap();
            assert_eq!(
                native_output::test_prepare(context).unwrap(),
                opened,
                "{name}"
            );
            // Another choice restarts the run where it stands.
            native_output::controller::test_unopened_track(&opened);
        });
    }
    for name in ["hevc.mkv", "chroma.mkv", "long-frame.mp4"] {
        with_group(name, |context, _| {
            let error = native_output::test_prepare(context).unwrap_err();
            assert_eq!(error.code, "cast_output_local_format", "{name}");
            native_output::controller::test_local_format_returns_to_the_player();
        });
    }
}

#[test]
#[ignore = "native companion and generated local_video_cache_fixtures"]
fn headphones_know_a_lossless_local_track_before_it_is_inspected() {
    for (name, flac) in [("lossless.mkv", true), ("surround.mkv", false)] {
        with_group(name, |_, item| {
            with_app(|app| {
                let track = ear_monitor::test_track(app, &item.id);
                assert_eq!(track["mime"], "audio/mp4", "the container");
                assert_eq!(track["codec"], json!(flac.then_some("flac")), "{name}");
                assert_eq!(track["source_codec"], json!(flac.then_some("flac")));
                assert_eq!(track["original_url"].is_string(), flac);
                Ok(())
            })
            .unwrap();
        });
    }
}

/// Leaves every measured track in the folder the caller names. The caller
/// compares each number with an independent meter.
#[test]
#[ignore = "driven by native_host_local_cache.test.mjs"]
fn every_prepared_track_can_be_measured_for_automatic_volume() {
    let out = PathBuf::from(std::env::var_os("BILIKARA_TEST_LOUDNESS_OUT").unwrap());
    let mut report = Vec::new();
    for name in [
        "single.mp4",
        "three.mkv",
        "holes.mkv",
        "sound-late.mp4",
        "picture-late.mp4",
        "surround.mkv",
        "lossless.mkv",
    ] {
        let facts = std::cell::RefCell::new(Vec::new());
        with_group(name, |context, item| {
            for variant in &item.audio_variants {
                let route = variant["audio_url"].as_str().unwrap();
                let source = context
                    .cache_root
                    .join(route.strip_prefix("/media/").unwrap());
                let copy = format!("{name}-{}.m4a", variant["page"]);
                fs::copy(&source, out.join(&copy)).unwrap();
                let measured = crate::native_host::automatic_volume::test_measure(&source);
                // The remembered fact lies beside the files and leaves them whole.
                assert!(crate::cache_runtime::local_artifacts_ready(
                    &context.cache_root,
                    item
                ));
                facts
                    .borrow_mut()
                    .push(json!({"file":copy,"measured":measured}));
            }
        });
        report.extend(facts.into_inner());
    }
    fs::write(
        out.join("report.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
}

/// A desktop Host whose network songs come from a folder, for recordings that
/// put them beside local ones. `network ID` on the standard input adds
/// `network/ID/{video.mp4,audio.m4a}`; local songs arrive by the ordinary route.
#[test]
#[ignore = "driven by local_video_playback_browser.test.mjs"]
fn mixed_playback_host() {
    use std::io::{self, BufRead, Write};
    let _serial = download_hook::SERIAL.lock().unwrap();
    let _global = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
        .lock()
        .unwrap();
    let variable = |key: &str| PathBuf::from(std::env::var_os(key).expect("use the Node driver"));
    let home = variable("BILIKARA_TEST_PLAYBACK_DIR");
    assert_eq!(std::env::var("BILIKARA_HOST").as_deref(), Ok("127.0.0.1"));
    assert_eq!(std::env::var("BILIKARA_PORT").as_deref(), Ok("0"));
    let data = home.join("data");
    fs::create_dir(&data).unwrap();
    let root = data.canonicalize().unwrap().join("cache");
    crate::media_routing::configure(crate::media_routing::Configuration {
        companion: Some(variable("BILIKARA_TEST_LIBAV_COMPANION")),
        ..Default::default()
    })
    .unwrap();
    let media = home.join("network");
    let installed = download_hook::install(root.clone(), move |d| {
        let read = |file: &str| fs::read(media.join(d.item_id).join(file)).unwrap();
        Outcome::Media(read("video.mp4"), read("audio.m4a"))
    });
    fs::create_dir_all(&root).unwrap();
    let assets = crate::native_host::desktop::asset_source(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../static"),
    )
    .unwrap();
    let seed = serde_json::from_value(json!({
        "session_users": ["Alice"], "session_started_at": now(),
        "session_played_file": "native.json", "updated_at": now()
    }))
    .unwrap();
    assert!(crate::initialize_native_host(&data, seed).error().is_none());
    let host = crate::native_host::start(
        &data,
        assets,
        true,
        Some("fixture-shutdown-capability".into()),
    )
    .unwrap();
    let mut ready = fs::File::create_new(home.join("bootstrap.tmp")).unwrap();
    ready.write_all(host.bootstrap_url().as_bytes()).unwrap();
    drop(ready);
    fs::rename(home.join("bootstrap.tmp"), home.join("bootstrap")).unwrap();
    for (number, line) in io::stdin().lock().lines().enumerate() {
        match line.unwrap().trim().split_once(' ') {
            Some(("network", id)) => add_host_items(&[(id, number as u64 + 1)]).unwrap(),
            _ => break,
        }
    }
    drop(host);
    drop(installed);
}
