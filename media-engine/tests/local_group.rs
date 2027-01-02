// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Prepared local songs on real pipelines. `BILIKARA_TEST_PREPARED_SONGS` names a
//! folder with one folder per song: `video.mp4`, `audio.m4a` and, for a second
//! track, `other.m4a`. Every song flashes and sounds at 1, 3, 5... seconds of its
//! original file. `control` is the same song without any late start. Run like `live.rs`.
mod support;

use bilikara_media_engine::{
    AudioOutput, ClockMode, Command, Engine, EngineConfig, FrameSink, MediaSource, ObservationKind,
    VideoFrame,
};
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use support::*;

#[derive(Default)]
struct Light(Mutex<Vec<(Instant, u8)>>);

impl FrameSink for Light {
    fn present(&self, frame: Arc<VideoFrame>) {
        // BGRx: green stands for gray.
        let middle =
            frame.height as usize / 2 * frame.stride as usize + frame.width as usize / 2 * 4;
        let value = frame.data()[middle + 1];
        self.0.lock().unwrap().push((Instant::now(), value));
    }
    fn clear(&self) {}
}

/// Moments at which `loud` begins after at least 300 ms without it.
fn beginnings(values: impl Iterator<Item = (Instant, bool)>) -> Vec<Instant> {
    let (mut found, mut last) = (Vec::new(), None::<Instant>);
    for (at, loud) in values {
        if loud {
            if last.is_none_or(|last| at.saturating_duration_since(last).as_millis() > 300) {
                found.push(at);
            }
            last = Some(at);
        }
    }
    found
}

fn signed_ms(at: Instant, from: Instant) -> f64 {
    at.saturating_duration_since(from).as_secs_f64() * 1000.0
        - from.saturating_duration_since(at).as_secs_f64() * 1000.0
}

#[derive(Debug)]
struct Song {
    first_sound: f64,
    first_picture_held: f64,
    /// Start, other track, seek and replay: how late the sound is.
    late: Vec<f64>,
}

fn play(folder: &Path) -> Song {
    let (pcm, light) = (Arc::new(Capture::default()), Arc::new(Light::default()));
    let (sender, seen) = mpsc::channel();
    let sender = Mutex::new(sender);
    let engine = Engine::start(
        EngineConfig {
            audio: AudioOutput::Capture(pcm.clone()),
            clock: ClockMode::System,
            hardware_decoding: false,
        },
        light.clone(),
        Arc::new(move |observation| {
            let _ = sender.lock().unwrap().send(observation);
        }),
    )
    .unwrap();
    let command = |command| engine.command(command).unwrap();
    let load = |variant: &str, file: &str, start_seconds| {
        command(Command::Load {
            program: program(1, variant),
            media: MediaSource {
                video_uri: uri(&folder.join("video.mp4")),
                audio_uri: uri(&folder.join(file)),
                cookies: Vec::new(),
            },
            start_seconds,
            play: true,
        })
    };
    let listen = |settle, listen| {
        std::thread::sleep(Duration::from_millis(settle));
        let from = Instant::now();
        std::thread::sleep(Duration::from_millis(listen));
        let flashes = beginnings(
            light
                .0
                .lock()
                .unwrap()
                .iter()
                .map(|(at, v)| (*at, *v > 180)),
        );
        let pulses = beginnings(pcm.chunks.lock().unwrap().iter().flat_map(|chunk| {
            let samples = chunk.samples.clone();
            let at = chunk.at;
            (0..samples.len() / 2).map(move |n| {
                (
                    at + Duration::from_secs_f64(n as f64 / 48_000.0),
                    samples[n * 2].abs() > 0.2,
                )
            })
        }));
        let mut late: Vec<f64> = flashes
            .iter()
            .filter(|at| **at >= from)
            .filter_map(|flash| {
                pulses
                    .iter()
                    .map(|pulse| signed_ms(*pulse, *flash))
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                    .filter(|late| late.abs() < 700.0)
            })
            .collect();
        assert!(
            !late.is_empty(),
            "no flash with a pulse: {}",
            folder.display()
        );
        late.sort_by(f64::total_cmp);
        late[late.len() / 2]
    };
    load("p1", "audio.m4a", 0.0);
    let mut late = vec![listen(0, 5200)];
    let frames = light.0.lock().unwrap().clone();
    let first = frames[0].0;
    let second = frames
        .iter()
        .find(|(_, value)| value.abs_diff(frames[0].1) > 20)
        .unwrap()
        .0;
    let sound = pcm
        .chunks
        .lock()
        .unwrap()
        .iter()
        .find_map(|chunk| {
            let n = chunk.samples.iter().position(|v| v.abs() > 0.004)? / 2;
            Some(chunk.at + Duration::from_secs_f64(n as f64 / 48_000.0))
        })
        .unwrap();
    let mut variant = "p1";
    if folder.join("other.m4a").exists() {
        variant = "p2";
        load(variant, "other.m4a", 5.2);
        late.push(listen(1000, 4200));
    }
    for seconds in [13.4, 0.0] {
        command(Command::Seek {
            program: program(1, variant),
            seconds,
            play: Some(true),
        });
        late.push(listen(500, 4500));
    }
    engine.shutdown();
    for observation in seen.try_iter() {
        assert!(
            !matches!(observation.kind, ObservationKind::Error { .. }),
            "{observation:?}"
        );
    }
    Song {
        first_sound: signed_ms(sound, first),
        first_picture_held: signed_ms(second, first),
        late,
    }
}

#[test]
#[ignore = "live GStreamer and BILIKARA_TEST_PREPARED_SONGS"]
fn prepared_local_songs_keep_picture_and_sound_together() {
    require_live();
    let songs = std::env::var_os("BILIKARA_TEST_PREPARED_SONGS").expect("prepared songs");
    let songs = Path::new(&songs);
    let control = play(&songs.join("control"));
    println!("control {control:?}");
    let expected = control.late[0];
    for (name, sound, picture) in [
        ("sound-late", 500.0, 0.0),
        ("picture-late", 0.0, 250.0),
        ("both-late", 0.0, 0.0),
    ] {
        let song = play(&songs.join(name));
        println!("{name} {song:?}");
        for late in &song.late {
            assert!(
                (late - expected).abs() < 45.0,
                "{name} {song:?} {control:?}"
            );
        }
        assert!(
            (song.first_sound - control.first_sound - sound).abs() < 60.0,
            "{name}"
        );
        assert!(
            (song.first_picture_held - control.first_picture_held - picture).abs() < 45.0,
            "{name}"
        );
    }
}
