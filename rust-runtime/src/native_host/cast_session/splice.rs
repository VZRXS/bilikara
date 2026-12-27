// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Continuous composited cast: each program segment is muxed on its own
//! clock (starting near zero). Splicing shifts every PCR, PTS and DTS of a
//! segment onto the session clock, so the receiver sees one MPEG-TS stream.
//! Continuity counters are rewritten per HTTP reader (`cast_http`).

pub(super) const PACKET: usize = 188;
/// 33-bit PCR base / PTS / DTS arithmetic.
const WRAP: i64 = 1 << 33;

/// Round nonnegative times as the muxer does, including at AAC boundaries.
pub(super) fn ticks(us: i64) -> i64 {
    (us * 9 + 50) / 100
}

fn micros(ticks: i64) -> i64 {
    (ticks * 100 + 4) / 9
}

// The L2 companion emits exactly one 1024-sample, 48 kHz AAC frame per
// PES. Track accepted PES, not AVIO chunks (even one frame can span chunks).
// L2 encoders must not emit B frames: drain_silence infers display cadence
// from consecutive pictures in decode order.
const AAC_TICKS: i64 = 1024 * 90_000 / 48_000;

#[derive(Clone, Copy, Default)]
pub(super) struct SegmentClock {
    first_audio: Option<i64>,
    audio_end: i64,
    video_pts: Option<i64>,
    frame_ticks: Option<i64>,
    drain_from: Option<i64>,
    missing: i64,
}

impl SegmentClock {
    fn observe(&mut self, stream: u8, pts: i64) {
        match stream {
            0xc0..=0xdf => {
                if self.first_audio.is_some() {
                    self.missing += (pts - self.audio_end).max(0);
                } else {
                    self.first_audio = Some(pts);
                }
                self.audio_end = pts + AAC_TICKS;
            }
            0xe0..=0xef => {
                if let Some(prev) = self.video_pts {
                    if pts <= prev {
                        return;
                    }
                    self.frame_ticks = Some(pts - prev);
                }
                self.video_pts = Some(pts);
            }
            _ => {}
        }
    }

    /// Audio already sent minus the newest picture's time. Positive while the
    /// audio that belongs to a picture precedes it, as L2 requires.
    pub(super) fn audio_minus_video_us(&self) -> Option<i64> {
        self.first_audio?;
        Some(micros(self.audio_end - self.video_pts?))
    }

    pub(super) fn end_us(&self, offset_us: i64) -> Option<i64> {
        // L2 sends priming AAC before the first picture; Events keeps that
        // whole prefix. Without AAC no playable picture was committed (e.g.
        // cancelled during startup). Advancing on DTS would invent a gap.
        Some(micros(
            ticks(offset_us) + self.audio_end - self.first_audio?,
        ))
    }

    /// Hold may retain the source cadence. Use the actual frame interval
    /// when available and the show rate for a single picture. A one-tick
    /// tolerance handles rounding of fractional frame rates.
    pub(super) fn drain_silence(&mut self) -> bool {
        let Some(pts) = self.video_pts else {
            return false;
        };
        let from = *self.drain_from.get_or_insert(self.audio_end);
        let frame = self.frame_ticks.unwrap_or(90_000 / 30);
        // Bound the wait even on malformed or stalled encoder timestamps.
        self.audio_end + 1 >= pts + frame || self.audio_end - from >= 9_000
    }

    pub(super) fn silence_fill_us(&self) -> Option<i64> {
        Some(micros(self.audio_end - self.drain_from?))
    }

    pub(super) fn audio_gap_us(&self) -> i64 {
        let end = self.video_pts.unwrap_or_default();
        let uncovered = if self.drain_from.is_some() {
            // Allow one tick of cadence rounding, as in drain_silence.
            (end + self.frame_ticks.unwrap_or(90_000 / 30) - self.audio_end - 1).max(0)
        } else {
            (end - self.audio_end).max(0)
        };
        micros(self.missing + uncovered)
    }
}

fn add(value: i64, offset: i64) -> i64 {
    (value + offset).rem_euclid(WRAP)
}

fn read_timestamp(b: &[u8]) -> i64 {
    (i64::from(b[0] >> 1) & 7) << 30
        | i64::from(b[1]) << 22
        | (i64::from(b[2]) >> 1) << 15
        | i64::from(b[3]) << 7
        | i64::from(b[4]) >> 1
}

fn write_timestamp(b: &mut [u8], value: i64) {
    // Keep the 4-bit prefix and the marker bits.
    b[0] = (b[0] & 0xf1) | (((value >> 30) & 7) as u8) << 1;
    b[1] = (value >> 22) as u8;
    b[2] = (((value >> 15) & 0x7f) as u8) << 1 | 1;
    b[3] = (value >> 7) as u8;
    b[4] = ((value & 0x7f) as u8) << 1 | 1;
}

/// The newest times of the whole stream. A segment ends at its audio, but its
/// PCR runs ahead with the last picture's bytes, so the next one can start
/// behind it. A receiver takes a step back for a new clock and waits. The next
/// one can also begin with a song in its own pictures, whose first is decoded
/// earlier before it is shown than the last picture of a screen.
#[derive(Clone, Copy, Default)]
pub(super) struct StreamClock {
    pcr: Option<i64>,
    decoded: Option<i64>,
}

fn after(value: i64, last: i64) -> bool {
    let step = (value - last).rem_euclid(WRAP);
    step != 0 && step < WRAP / 2
}

impl StreamClock {
    fn advance(&mut self, base: i64) -> bool {
        let ahead = self.pcr.is_none_or(|last| after(base, last));
        if ahead {
            self.pcr = Some(base);
        }
        ahead
    }

    /// The decoding time of the next picture: a tick after the last one where
    /// its own is not later, and never after it is shown.
    fn decode(&mut self, dts: i64, pts: i64) -> i64 {
        let time = match self.decoded {
            Some(last) if !after(dts, last) => match add(last, 1) {
                next if after(next, pts) => pts,
                next => next,
            },
            _ => dts,
        };
        self.decoded = Some(time);
        time
    }
}

/// Shifts every PCR and PES PTS/DTS in whole TS packets by `offset` 90 kHz
/// ticks, drops a PCR and moves a picture's DTS that would not advance the
/// stream. PSI and payload bytes are untouched. Returns false for bytes that are not whole,
/// synchronized packets.
pub(super) fn shift(
    bytes: &mut [u8],
    offset: i64,
    clock: &mut SegmentClock,
    stream: &mut StreamClock,
) -> bool {
    if !bytes.len().is_multiple_of(PACKET) {
        return false;
    }
    for p in bytes.chunks_exact_mut(PACKET) {
        if p[0] != 0x47 {
            return false;
        }
        let control = (p[3] >> 4) & 3;
        let mut payload = 4;
        if control & 2 != 0 {
            let length = usize::from(p[4]);
            if length > 183 {
                return false;
            }
            // PCR: 33-bit base, 6 reserved bits, 9-bit extension.
            if length >= 7 && p[5] & 0x10 != 0 {
                let base = i64::from(p[6]) << 25
                    | i64::from(p[7]) << 17
                    | i64::from(p[8]) << 9
                    | i64::from(p[9]) << 1
                    | i64::from(p[10]) >> 7;
                let base = add(base, offset);
                p[6] = (base >> 25) as u8;
                p[7] = (base >> 17) as u8;
                p[8] = (base >> 9) as u8;
                p[9] = (base >> 1) as u8;
                p[10] = (p[10] & 0x7f) | ((base & 1) as u8) << 7;
                // Our muxer writes no other optional field that would move up.
                if !stream.advance(base) && p[5] & 0x0f == 0 {
                    p[5] &= !0x10;
                    p[6..12].fill(0xff);
                }
            }
            payload = 5 + length;
        }
        if control & 1 == 0 || p[1] & 0x40 == 0 || payload + 19 > PACKET {
            continue;
        }
        let pes = &mut p[payload..];
        // A PES start with an optional header (not padding/private_2/PSM...).
        if pes[..3] != [0, 0, 1]
            || matches!(
                pes[3],
                0xbc | 0xbe | 0xbf | 0xf0 | 0xf1 | 0xf2 | 0xf8 | 0xff
            )
        {
            continue;
        }
        if pes[6] & 0xc0 != 0x80 {
            continue;
        }
        let flags = pes[7] >> 6;
        if flags & 2 == 0 {
            continue;
        }
        let pts = read_timestamp(&pes[9..14]);
        clock.observe(pes[3], pts);
        let shown = add(pts, offset);
        write_timestamp(&mut pes[9..14], shown);
        let mut decoded = match flags {
            3 => add(read_timestamp(&pes[14..19]), offset),
            _ => shown,
        };
        if matches!(pes[3], 0xe0..=0xef) {
            decoded = stream.decode(decoded, shown);
        }
        if flags == 3 {
            write_timestamp(&mut pes[14..19], decoded);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shift(bytes: &mut [u8], offset: i64) -> bool {
        super::shift(
            bytes,
            offset,
            &mut SegmentClock::default(),
            &mut StreamClock::default(),
        )
    }

    #[test]
    fn a_clock_behind_the_stream_is_left_out_until_it_catches_up() {
        let mut stream = StreamClock::default();
        let mut run = |pcr: i64, offset: i64| {
            let mut bytes = packets(pcr + 9_000, pcr + 9_000, pcr);
            let (mut expected, mut clock) = (bytes.clone(), SegmentClock::default());
            assert!(super::shift(&mut bytes, offset, &mut clock, &mut stream));
            assert!(shift(&mut expected, offset));
            let kept = bytes[5] & 0x10 != 0;
            // Only the clock's own bytes ever differ.
            assert_eq!(bytes[..5], expected[..5]);
            assert_eq!(bytes[12..], expected[12..]);
            assert_eq!(
                bytes[6..12],
                *if kept {
                    &expected[6..12]
                } else {
                    &[0xff; 6][..]
                }
            );
            kept
        };
        assert!(run(90_000, 0) && run(91_800, 0));
        // The next segment starts 2.5 ms behind the last picture's bytes.
        assert!(!run(0, 91_575) && !run(225, 91_575));
        assert!(run(1_800, 91_575));
        // The 33-bit clock wraps forward, not back.
        assert!(run(WRAP / 2, 91_575 - WRAP / 2 + 45_000));
        let mut wrapping = StreamClock {
            pcr: Some(WRAP - 900),
            ..Default::default()
        };
        assert!(wrapping.advance(900) && !wrapping.advance(WRAP - 900) && !wrapping.advance(900));
    }

    #[test]
    fn a_song_after_a_screen_is_not_decoded_before_its_last_picture() {
        let mut stream = StreamClock::default();
        let mut run = |pts: i64, dts: i64, offset: i64| {
            let mut bytes = packets(pts, dts, dts);
            let mut clock = SegmentClock::default();
            assert!(super::shift(&mut bytes, offset, &mut clock, &mut stream));
            let (pts, dts, ..) = timestamps(&bytes);
            (pts, dts)
        };
        // A screen of 30 pictures a second, decoded when they are shown.
        assert_eq!(run(90_000, 90_000, 0), (90_000, 90_000));
        assert_eq!(run(93_000, 93_000, 0), (93_000, 93_000));
        // Then 25 a second with two reordered: the first two are decoded 80
        // and 40 ms before the first is shown, which is 65 ms after the last.
        let song = 93_000 + 5_850;
        assert_eq!(run(7_200, 0, song - 7_200), (song, 93_001));
        assert_eq!(
            run(14_400, 3_600, song - 7_200),
            (song + 7_200, song - 3_600)
        );
        assert_eq!(run(10_800, 7_200, song - 7_200), (song + 3_600, song));
        // Never later than it is shown, and forward across the 33-bit clock.
        let mut stream = StreamClock {
            decoded: Some(WRAP - 1),
            ..Default::default()
        };
        assert_eq!(stream.decode(WRAP - 90, 45), 0);
        assert_eq!(stream.decode(WRAP - 60, 0), 0);
        assert_eq!(stream.decode(9, 45), 9);
    }

    #[test]
    fn splice_counts_actual_aac_gaps_and_carries_fractional_frame_time() {
        let mut offset = 0;
        for _ in 0..300 {
            let mut clock = SegmentClock::default();
            clock.observe(0xc0, 90_000);
            clock.observe(0xe0, 91_919);
            assert_eq!(clock.audio_gap_us(), 0);
            offset = clock.end_us(offset).unwrap();
        }
        assert_eq!(offset, 6_400_000);
        let mut clock = SegmentClock::default();
        clock.observe(0xc0, 90_000);
        clock.observe(0xc0, 93_840);
        clock.observe(0xe0, 96_660);
        assert_eq!(clock.audio_gap_us(), 31_333);
    }

    #[test]
    fn cancelled_silence_drains_whole_aac_frames_through_the_last_picture() {
        let mut clock = SegmentClock::default();
        clock.observe(0xc0, 90_000);
        clock.observe(0xe0, 90_000);
        clock.observe(0xc0, 91_920);
        clock.observe(0xe0, 93_750); // 24 fps hold
        assert!(!clock.drain_silence());
        clock.observe(0xc0, 93_840);
        assert!(!clock.drain_silence());
        clock.observe(0xc0, 95_760);
        assert!(clock.drain_silence());
        assert_eq!(clock.silence_fill_us(), Some(42_667));
        assert_eq!(clock.end_us(0), Some(85_333));
    }

    /// A video PES start with PCR, PTS and DTS, and a PAT.
    fn packets(pts: i64, dts: i64, pcr: i64) -> Vec<u8> {
        let mut video = [0xff_u8; PACKET];
        video[..4].copy_from_slice(&[0x47, 0x41, 0x00, 0x30]);
        video[4] = 7;
        video[5] = 0x10;
        video[6] = (pcr >> 25) as u8;
        video[7] = (pcr >> 17) as u8;
        video[8] = (pcr >> 9) as u8;
        video[9] = (pcr >> 1) as u8;
        video[10] = ((pcr & 1) as u8) << 7 | 0x7e;
        video[11] = 0x2a;
        let pes = &mut video[12..];
        pes[..9].copy_from_slice(&[0, 0, 1, 0xe0, 0, 0, 0x80, 0xc0, 10]);
        pes[9] = 0x31;
        write_timestamp(&mut pes[9..14], pts);
        pes[14] = 0x11;
        write_timestamp(&mut pes[14..19], dts);
        let mut pat = [0xff_u8; PACKET];
        pat[..8].copy_from_slice(&[0x47, 0x40, 0x00, 0x10, 0x00, 0x00, 0xb0, 0x0d]);
        [video, pat].concat()
    }

    fn timestamps(bytes: &[u8]) -> (i64, i64, i64, u8) {
        let pcr = i64::from(bytes[6]) << 25
            | i64::from(bytes[7]) << 17
            | i64::from(bytes[8]) << 9
            | i64::from(bytes[9]) << 1
            | i64::from(bytes[10]) >> 7;
        (
            read_timestamp(&bytes[21..26]),
            read_timestamp(&bytes[26..31]),
            pcr,
            bytes[11],
        )
    }

    #[test]
    fn shifts_pcr_pts_and_dts_and_keeps_markers_psi_and_extension() {
        let mut bytes = packets(180_000, 171_000, 126_000);
        let original = bytes.clone();
        assert!(shift(&mut bytes, ticks(10_000_000)));
        assert_eq!(timestamps(&bytes), (1_080_000, 1_071_000, 1_026_000, 0x2a));
        // Prefix nibbles, marker bits, the PCR extension and the PAT stay.
        assert_eq!(bytes[21] & 0xf1, original[21] & 0xf1);
        assert_eq!(bytes[26] & 0xf1, original[26] & 0xf1);
        assert_eq!(bytes[10] & 0x7f, 0x7e);
        assert_eq!(bytes[PACKET..], original[PACKET..]);
        // Wraps at 33 bits like the receiver's clock.
        let mut bytes = packets(WRAP - 90, WRAP - 90, WRAP - 90);
        assert!(shift(&mut bytes, 180));
        assert_eq!(timestamps(&bytes).0, 90);
        assert_eq!(timestamps(&bytes).2, 90);
        // Round trip.
        assert!(shift(&mut bytes, -180));
        assert_eq!(timestamps(&bytes).0, WRAP - 90);
        assert!(!shift(&mut bytes[..100], 1));
    }
}
