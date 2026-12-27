// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Pictures for the receiver test, made by the real composited pipeline: a
//! cached song (or black) with a large number on it, then the same at another
//! size. A song's own test shows what a receiver does with other people's
//! streams; this one shows what it does with ours, and how fast we make it.
use super::*;
use crate::dlna::diagnostics::MachineCheck;
use crate::experimental_libav::live_audio::composite::{OverlayRegions, OverlaySource};
use bilikara_rust::cast_capability::{Speed, encoding_speed};

const CARD_US: i64 = 6_000_000;
/// A computer that needs longer for one card is no candidate for a cast.
const LIMIT: Duration = Duration::from_secs(15);

pub(in crate::native_host::cast_session) struct Cards {
    pub start: CastStart,
    pub bytes: Vec<u8>,
    /// Range, session time and whether a receiver can start there.
    pub chunks: Vec<(std::ops::Range<usize>, i64, bool)>,
    pub duration_us: i64,
    pub mpeg2: bool,
    /// Highest number in the stream.
    pub numbers: u8,
    pub machine: MachineCheck,
}

/// The one still overlay of a card.
struct Number(Vec<u8>, (u32, u32));
impl Number {
    fn new(number: u8, (width, height): (u32, u32)) -> Self {
        let mut rgba = vec![0; (width * height * 4) as usize];
        let mut fill = |[x, y, w, h]: [u32; 4], color: [u8; 4]| {
            for row in y..(y + h).min(height) {
                for column in x..(x + w).min(width) {
                    let at = ((row * width + column) * 4) as usize;
                    rgba[at..at + 4].copy_from_slice(&color);
                }
            }
        };
        // One unit is a sixteenth of the height; the box is 7 by 10 units.
        let unit = height / 16;
        let (left, top) = ((width - 7 * unit) / 2, 3 * unit);
        fill([left, top, 7 * unit, 10 * unit], [10, 10, 14, 255]);
        let segments: &[[u32; 4]] = match number {
            1 => &[[3, 1, 1, 8], [2, 2, 1, 1], [2, 8, 1, 1], [4, 8, 1, 1]],
            _ => &[
                [1, 1, 5, 1],
                [5, 2, 1, 3],
                [1, 4, 5, 1],
                [1, 5, 1, 3],
                [1, 8, 5, 1],
            ],
        };
        for [x, y, w, h] in segments {
            let area = [left + x * unit, top + y * unit, w * unit, h * unit];
            fill(area, [255, 255, 255, 255]);
        }
        Self(rgba, (width, height))
    }
}
impl OverlaySource for Number {
    fn read(
        &self,
        generation: &mut u64,
        rgba: &mut [u8],
        width: u32,
        height: u32,
        _: &mut OverlayRegions,
    ) -> Result<(), ProbeError> {
        if *generation == 0 && (width, height) == self.1 {
            rgba.copy_from_slice(&self.0);
            *generation = 1;
        }
        Ok(())
    }
}

/// Blocking; the companion handle stays on this thread.
pub(in crate::native_host::cast_session) fn record(
    context: &HostContext,
    quality: Quality,
    permits_mpeg2: bool,
    stop: &AtomicBool,
) -> Result<Cards, &'static str> {
    let probe = media::probe().map_err(|_| "companion_not_available")?;
    if !probe.live_l1_available() {
        return Err("l1_unavailable");
    }
    let kinds = probe.composite_kinds();
    let session = Arc::new(Session::default());
    let plan = plan_at(kinds, cast_compositor::installed(), quality)?;
    let plan = confirm_plan(plan, kinds, permits_mpeg2, quality, stop, |plan| {
        h264_usable(&session, |nv12| probe_transcode(&probe, plan, stop, nv12))
    })?;
    let song = cached_song(context, &probe, stop);
    // A song that is too short or damaged says nothing about the machine.
    for song in song.as_ref().map(Some).into_iter().chain([None]) {
        match cards(&probe, &plan, &session, song, stop) {
            Ok(cards) => return Ok(cards),
            Err(_) if song.is_some() && !stop.load(Ordering::Acquire) => {}
            Err(error) => return Err(error),
        }
    }
    Err("composite_unavailable")
}

type Song = (media::Inputs, i64);

fn cards(
    probe: &LibavMetadataProbe,
    plan: &Plan,
    session: &Arc<Session>,
    song: Option<&Song>,
    stop: &AtomicBool,
) -> Result<Cards, &'static str> {
    let mpeg2 = matches!(plan.video, Video::Transcode(TranscodeCodec::Mpeg2));
    let mut cards = Cards {
        start: CastStart {
            source_start_us: 0,
            timestamp_origin_us: 0,
            profile: -1,
            level: -1,
            width: plan.width,
            height: plan.height,
            has_b_frames: false,
            audio_transcoded: true,
        },
        bytes: Vec::new(),
        chunks: Vec::new(),
        duration_us: 0,
        mpeg2,
        numbers: 1,
        machine: MachineCheck {
            encoder: plan.encoder().to_owned(),
            width: plan.width,
            height: plan.height,
            fps: FPS.0 / FPS.1,
            bit_rate: plan.bit_rate,
            speed_milli: 0,
            speed: "",
            with_song: song.is_some(),
        },
    };
    let mut pcr = splice::StreamClock::default();
    let mut encoder = None;
    let sizes = [(plan.width, plan.height), smaller(plan.width, plan.height)];
    for (number, size) in (1..).zip(sizes) {
        let began = Instant::now();
        let work = Work {
            probe,
            plan,
            session,
            song,
            number,
            size,
            stop,
        };
        let made = card(&work, &mut cards, &mut pcr, &mut encoder);
        if number == 1 {
            let media = cards.duration_us.max(0) as u128 * 1000;
            cards.machine.speed_milli =
                (media / began.elapsed().as_micros().max(1)).min(100_000) as u32;
            cards.machine.speed = match encoding_speed(cards.machine.speed_milli) {
                Speed::TooSlow => "too_slow",
                Speed::Tight => "tight",
                Speed::Enough => "enough",
                Speed::Ample => "ample",
            };
            if let Some(encoder) = encoder {
                cards.machine.encoder = Encoder::name(encoder).to_owned();
            }
        }
        match made {
            Ok(()) => cards.numbers = number,
            // The other size is a question of its own.
            Err(_) if number > 1 && !stop.load(Ordering::Acquire) => break,
            Err(error) => return Err(error),
        }
    }
    Ok(cards)
}

/// Still 16:9 and even; 1080p becomes the 720p of an ordinary stream.
fn smaller(width: u32, height: u32) -> (u32, u32) {
    let two_thirds = |length: u32| (length * 2 / 3) & !1;
    (two_thirds(width), two_thirds(height))
}

/// A cached song and where to take pictures from it: beginnings are often
/// black and cost nothing.
fn cached_song(
    context: &HostContext,
    probe: &LibavMetadataProbe,
    stop: &AtomicBool,
) -> Option<Song> {
    let items = with_app(|app| {
        let state = app.native_core_snapshot()?;
        Ok((state.current_item.into_iter())
            .chain(state.playlist)
            .collect::<Vec<_>>())
    });
    (items.ok()?.iter()).find_map(|item| {
        let inputs = media::inputs_for(context, item, true).ok()?;
        let metadata = probe.probe_metadata(&inputs.video, stop).ok()?;
        let duration = metadata.duration_us?;
        let start = (duration / 3).clamp(0, 30_000_000);
        (duration - start >= 2 * CARD_US).then_some((inputs, start))
    })
}

struct Work<'a> {
    probe: &'a LibavMetadataProbe,
    plan: &'a Plan,
    session: &'a Arc<Session>,
    song: Option<&'a Song>,
    number: u8,
    size: (u32, u32),
    stop: &'a AtomicBool,
}

fn card(
    card: &Work<'_>,
    cards: &mut Cards,
    pcr: &mut splice::StreamClock,
    encoder: &mut Option<Encoder>,
) -> Result<(), &'static str> {
    let (width, height) = card.size;
    let overlay = Number::new(card.number, card.size);
    let input = card.song.map(|(input, _)| input);
    let start_us = card.song.map_or(0, |(_, start)| *start) + i64::from(card.number - 1) * CARD_US;
    let end_us = start_us + CARD_US;
    let source = match input {
        Some(_) => CompositeSource::Play,
        None => CompositeSource::Blank,
    };
    let mut platform = match &card.plan.video {
        Video::External(compositor) => {
            let request = cast_compositor::Request {
                video: input.map(|i| i.video.clone()),
                source: match input {
                    Some(_) => cast_compositor::Source::Play,
                    None => cast_compositor::Source::Blank,
                },
                start_us,
                end_us,
                width,
                height,
                fps: FPS,
                bit_rate: card.plan.bit_rate,
                generation: u64::from(card.number),
            };
            let mut stream = (compositor.open(&request, card.session)).map_err(|_| "encoder")?;
            let whole = [cast_compositor::Rect::frame(card.size)];
            stream
                .set_overlay(cast_compositor::Overlay {
                    rgba: &overlay.0,
                    damage: None,
                    visible: &whole,
                    countdown: None,
                })
                .map_err(|_| "overlay")?;
            Some(stream)
        }
        Video::Transcode(_) => None,
    };
    let mut next = || -> Result<Option<EncodedUnit>, ProbeError> {
        let stream = platform.as_mut().expect("external video");
        let unit =
            (stream.next(card.stop)).map_err(|e| ProbeError::BackendFailure(e.to_string()))?;
        Ok(unit.map(|u| EncodedUnit {
            data: u.data,
            key: u.key,
            pts_us: u.pts_us,
            dts_us: u.dts_us,
        }))
    };
    let video = match card.plan.video {
        Video::External(_) => CompositeVideo::External {
            width,
            height,
            long_gops: false,
            next: &mut next,
        },
        Video::Transcode(codec) => CompositeVideo::Transcode {
            codec,
            width,
            height,
        },
    };
    let external = matches!(video, CompositeVideo::External { .. });
    let tracks: Vec<_> = (input.into_iter())
        .flat_map(|i| i.tracks.iter().map(|(_, path)| path.as_path()))
        .collect();
    let began = Instant::now();
    let offset_us = cards.duration_us;
    let mut clock = splice::SegmentClock::default();
    let mut first = None;
    let mut late = false;
    let mut broken = false;
    let report = card.probe.render_composited_ts_with_events(
        input.map(|i| i.video.as_path()),
        &tracks,
        start_us,
        card.stop,
        &mut |event| {
            let Event::Data {
                bytes,
                time_us,
                key,
            } = event
            else {
                return true;
            };
            late = began.elapsed() > LIMIT;
            let first = *first.get_or_insert(time_us);
            let shift = splice::ticks(offset_us) - splice::ticks(first);
            let from = cards.bytes.len();
            cards.bytes.extend_from_slice(bytes);
            broken = !splice::shift(&mut cards.bytes[from..], shift, &mut clock, pcr);
            // Delivery times never go back, as in a show.
            let at =
                (offset_us + time_us - first).max(cards.chunks.last().map_or(0, |(_, at, _)| *at));
            cards.chunks.push((from..cards.bytes.len(), at, key));
            !late && !broken
        },
        &mut || Ok(neutral_control()),
        Composite {
            video,
            source,
            fps: FPS,
            bit_rate: card.plan.bit_rate,
            end_us,
            overlay: (!external).then_some(&overlay as _),
            options: TranscodeOptions {
                encoder: *encoder,
                stall_ms: ENCODER_STALL_MS,
                generation: u64::from(card.number),
                nv12: card.session.nv12(),
                place: card.session.place(),
                ..Default::default()
            },
        },
    );
    let end = clock.end_us(offset_us);
    if let (Some(end), false) = (end, broken) {
        cards.duration_us = end;
    }
    match report {
        Ok(report) if end.is_some() => {
            if !external {
                *encoder = Some(report.encoder);
            }
            Ok(())
        }
        Err(_) if card.stop.load(Ordering::Acquire) => Err("cancelled"),
        // Late with something to show: its speed is the answer.
        Err(_) if late && end.is_some() => Ok(()),
        failed => {
            if let Err(error) = failed {
                eprintln!("[cast] test card {} failed: {error}", card.number);
            }
            Err("composite_unavailable")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_a_white_figure_on_a_dark_box_and_leaves_the_rest_clear() {
        for number in [1, 2] {
            let (width, height) = (1280, 720);
            let picture = Number::new(number, (width, height));
            let mut rgba = vec![9; picture.0.len()];
            let mut generation = 0;
            picture
                .read(
                    &mut generation,
                    &mut rgba,
                    width,
                    height,
                    &mut Default::default(),
                )
                .unwrap();
            assert_eq!((generation, &rgba), (1, &picture.0));
            let at = |x: u32, y: u32| &rgba[((y * width + x) * 4) as usize..][..4];
            assert_eq!(at(10, 10), [0; 4]);
            let white = rgba.chunks_exact(4).filter(|p| p[0] == 255).count();
            let dark = rgba.chunks_exact(4).filter(|p| p[0] == 10).count();
            let unit = (height / 16) as usize;
            let cells = if number == 1 { 11 } else { 20 };
            assert_eq!(
                (white, white + dark),
                (cells * unit * unit, 70 * unit * unit)
            );
        }
        assert_eq!(smaller(1920, 1080), (1280, 720));
        assert_eq!(smaller(1280, 720), (852, 480));
    }
}
