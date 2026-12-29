// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A platform pipeline for Linux tests: the FFmpeg command encodes H.264, as
//! a phone's or a desktop's system would. It draws no overlay.
use super::*;
use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::mpsc,
};

pub(crate) struct FixtureEncoder;
impl FixtureEncoder {
    /// In place of the platform, if the caller of the tests asks for it.
    pub(crate) fn asked() -> Option<super::tests::Replaced> {
        std::env::var_os("BILIKARA_TEST_CAST_X264")?;
        Some(super::tests::replace(Arc::new(Self)))
    }
}
/// The song's own rate, halved until it is at most `cap` or as good as that.
fn rate(ffmpeg: &std::ffi::OsStr, video: &std::path::Path, cap: (u32, u32)) -> (u32, u32) {
    let probe = std::path::Path::new(ffmpeg).with_file_name("ffprobe");
    let output = Command::new(probe)
        .args(["-v", "error", "-select_streams", "v:0"])
        .args(["-show_entries", "stream=avg_frame_rate", "-of", "csv=p=0"])
        .arg(video)
        .output();
    let text = output.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    let parsed = text.ok().and_then(|text| {
        let (num, den) = text.split_once('/')?;
        Some((num.parse::<u32>().ok()?, den.parse::<u32>().ok()?))
    });
    let (num, mut den) = parsed
        .filter(|(num, den)| *num > 0 && *den > 0)
        .unwrap_or(cap);
    let above = |den: u32, percent: u64| {
        u64::from(num) * u64::from(cap.1) * 100 > u64::from(cap.0) * u64::from(den) * percent
    };
    while above(den, 103) {
        den *= 2;
    }
    if above(den, 100) { cap } else { (num, den) }
}
impl Compositor for FixtureEncoder {
    fn name(&self) -> &'static str {
        "fixture_x264"
    }
    fn open(&self, request: &Request, _: &Arc<Session>) -> Result<Box<dyn Stream>, Failure> {
        let (width, height) = (request.width, request.height);
        let program =
            std::env::var_os("BILIKARA_TEST_FIXTURE_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
        let (num, den) = match &request.video {
            Some(video) => rate(&program, video, request.fps),
            None => request.fps,
        };
        let mut command = Command::new(program);
        command.args(["-hide_banner", "-loglevel", "error"]);
        let fit = format!(
            "scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:-1:-1,fps={num}/{den}"
        );
        match (&request.video, request.source) {
            (Some(video), Source::Play) => {
                let start = format!("{}us", request.start_us);
                command.args(["-ss", &start, "-i"]).arg(video);
                command.args(["-vf", &fit]);
            }
            (Some(video), Source::Hold) => {
                let start = format!("{}us", request.start_us);
                command.args(["-ss", &start, "-i"]).arg(video);
                command.args(["-vf", &format!("trim=end_frame=1,{fit},loop=-1:1")]);
            }
            _ => {
                let gray = format!("color=0x404040:size={width}x{height}:rate={num}/{den}");
                command.args(["-f", "lavfi", "-i", &gray]);
            }
        }
        let (num_us, den_us) = (i64::from(num), i64::from(den) * 1_000_000);
        // Like the real ones, from the first picture at or after the start,
        // at that picture's own time, to the last one before the end.
        let at = |us: i64| (us * num_us).div_euclid(den_us) + i64::from(us * num_us % den_us > 0);
        let first = at(request.start_us);
        let pictures = (at(request.end_us) - first).max(1);
        command
            .args([
                "-frames:v",
                &pictures.to_string(),
                "-an",
                "-pix_fmt",
                "yuv420p",
            ])
            .args([
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
            ])
            .args(["-profile:v", "main", "-g", &(num / den).max(1).to_string()])
            .args([
                "-x264-params",
                "aud=1:repeat-headers=1:scenecut=0:bframes=0",
            ])
            .args(["-f", "h264", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let failed = |e: std::io::Error| {
            Failure::new(
                FailureKind::Initialization,
                bilikara_rust::codec_selection::CodecSide::Encoder,
                e.to_string(),
            )
        };
        let mut child = command.spawn().map_err(failed)?;
        let mut output = child.stdout.take().expect("piped");
        let (send, units) = mpsc::sync_channel(4);
        let reader = std::thread::spawn(move || {
            let (mut held, mut chunk) = (Vec::new(), vec![0; 65536]);
            // Every unit begins with a delimiter.
            let next = |held: &[u8]| {
                let from = 5.min(held.len());
                let at = held[from..].windows(5).position(|w| w == [0, 0, 0, 1, 9]);
                at.map(|at| at + from)
            };
            while let Ok(count @ 1..) = output.read(&mut chunk) {
                held.extend_from_slice(&chunk[..count]);
                while let Some(end) = next(&held) {
                    let rest = held.split_off(end);
                    if send.send(std::mem::replace(&mut held, rest)).is_err() {
                        return;
                    }
                }
            }
            if !held.is_empty() {
                let _ = send.send(held);
            }
        });
        Ok(Box::new(Encoded {
            child,
            units: Some(units),
            reader: Some(reader),
            sent: first,
            picture: (den_us, num_us),
        }))
    }
}

struct Encoded {
    child: Child,
    units: Option<mpsc::Receiver<Vec<u8>>>,
    reader: Option<std::thread::JoinHandle<()>>,
    /// Pictures of the song before the next one.
    sent: i64,
    /// Microseconds of one, as a fraction.
    picture: (i64, i64),
}
impl Stream for Encoded {
    fn next(&mut self, cancelled: &AtomicBool) -> Result<Option<Unit>, Failure> {
        let units = self.units.as_ref().expect("open");
        loop {
            match units.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(data) => {
                    let key = data
                        .windows(4)
                        .any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 5);
                    let pts_us = self.sent * self.picture.0 / self.picture.1;
                    self.sent += 1;
                    return Ok(Some(Unit {
                        data,
                        key,
                        pts_us,
                        dts_us: pts_us,
                    }));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
                Err(_) if cancelled.load(std::sync::atomic::Ordering::Acquire) => return Ok(None),
                Err(_) => {}
            }
        }
    }
    fn set_overlay(&mut self, _: Overlay<'_>) -> Result<(), String> {
        Ok(())
    }
}
impl Drop for Encoded {
    fn drop(&mut self) {
        let _ = self.child.kill();
        drop(self.units.take());
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let _ = self.child.wait();
    }
}
