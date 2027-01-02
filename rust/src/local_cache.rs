// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Deterministic policy for local video cache work. This module knows neither
//! file locations nor available space on any particular volume.

use std::ops::Range;

const MIB: u64 = 1 << 20;
const SPARE: u64 = 256 * MIB;

/// Distinct parts of the original read during one split pass. A demuxer can
/// jump to the index at the end, then go back to the beginning of the media.
#[derive(Default)]
pub struct SplitReads {
    spans: Vec<Range<u64>>,
    bytes: u64,
}

impl SplitReads {
    pub fn record(&mut self, mut read: Range<u64>) -> u64 {
        if read.is_empty() {
            return self.bytes;
        }
        let first = self.spans.partition_point(|span| span.end < read.start);
        let mut after = first;
        while let Some(span) = self.spans.get(after).filter(|s| s.start <= read.end) {
            read.start = read.start.min(span.start);
            read.end = read.end.max(span.end);
            self.bytes -= span.end - span.start;
            after += 1;
        }
        // With the table full, a new region, even a run of sequential reads,
        // goes uncounted until a read touches a recorded span or space opens.
        // This can undercount, but never counts an unread gap.
        if first == after && self.spans.len() >= 64 {
            return self.bytes;
        }
        self.bytes += read.end - read.start;
        self.spans.splice(first..after, [read]);
        self.bytes
    }
}

/// Verification and publication still have to succeed after the last read.
pub fn split_percent(read: u64, length: u64) -> Option<u8> {
    (u128::from(read) * 100)
        .checked_div(u128::from(length))
        .map(|percent| percent.min(99) as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub max_bytes: u64,
}

impl Budget {
    /// Allow every usable sound stream to be encoded, including a late AAC or
    /// FLAC stream requiring a new silent lead. The encoder targets 96 kb/s
    /// per output channel, downmixing surround to stereo. Keep the original
    /// bytes in the estimate even when a new encoding will replace them.
    pub fn for_group(input: u64, span_us: u64, audio_count: usize) -> Option<Self> {
        if input == 0 || span_us == 0 || audio_count == 0 {
            return None;
        }
        let seconds = span_us.div_ceil(1_000_000);
        let encoded = seconds
            .checked_mul(2 * 96_000 / 8)?
            .checked_mul(u64::try_from(audio_count).ok()?)?;
        let payload = input.checked_add(encoded)?;
        let allowance = (64 * MIB).max(payload.div_ceil(20));
        Some(Self {
            max_bytes: payload.checked_add(allowance)?,
        })
    }

    pub fn required(self, other_writes: u64) -> Option<u64> {
        self.max_bytes.checked_add(Self::floor(other_writes)?)
    }

    /// Space already consumed by the current split is reflected in the
    /// filesystem free-space observation. Never subtract it twice.
    pub fn floor(other_writes: u64) -> Option<u64> {
        SPARE.checked_add(other_writes)
    }
}

/// Do not start speculative reads during an output transition. Allow a
/// momentary seek to finish without discarding useful work. After a stall
/// require a quiet interval before starting the next synchronous call.
/// A page that comes back to the screen has to catch up first. For a while
/// that costs a running split only time and not its work.
/// An output whose state nobody knows holds them back for a while only, and
/// never withdraws one: that would throw its work away for a guess.
#[derive(Clone, Debug, Default)]
pub struct Prefetch {
    held_since_ms: Option<u64>,
    absent_ms: Option<u64>,
    /// The first and the last moment of an unknown state.
    unsettled_ms: Option<(u64, u64)>,
    resume_at_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Admission {
    pub start: bool,
    pub withdraw: bool,
}

/// How long an output may take to catch up after the App returned.
const RETURN_MS: u64 = 10_000;
/// Longer than a change of the song or the output that goes well.
const UNSETTLED_LIMIT_MS: u64 = 5_000;
const QUIET_MS: u64 = 2_000;

impl Prefetch {
    /// The App is not on the screen, and nothing is prepared.
    pub fn absent(&mut self, now_ms: u64) {
        self.absent_ms = Some(now_ms);
    }

    /// `unstable`: the output struggles. `unsettled`: its state is not known.
    pub fn observe(&mut self, now_ms: u64, unstable: bool, unsettled: bool) -> Admission {
        // A state that comes and goes does not get its whole time again.
        // Only a known one ends it, however far apart the questions are.
        if !unsettled
            && self
                .unsettled_ms
                .is_some_and(|(_, last)| now_ms.saturating_sub(last) >= QUIET_MS)
        {
            self.unsettled_ms = None;
        }
        if unsettled {
            let first = self.unsettled_ms.map_or(now_ms, |(first, _)| first);
            self.unsettled_ms = Some((first, now_ms));
            let end = first.saturating_add(UNSETTLED_LIMIT_MS);
            if now_ms < end {
                self.resume_at_ms = now_ms
                    .saturating_add(QUIET_MS)
                    .min(end)
                    .max(self.resume_at_ms);
            }
        }
        if unstable {
            let first = self.held_since_ms.get_or_insert(now_ms);
            self.resume_at_ms = now_ms.saturating_add(QUIET_MS);
            Admission {
                start: false,
                withdraw: now_ms.saturating_sub(*first) >= 1_000
                    && self
                        .absent_ms
                        .is_none_or(|last| now_ms.saturating_sub(last) >= RETURN_MS),
            }
        } else {
            self.held_since_ms = None;
            Admission {
                start: now_ms >= self.resume_at_ms,
                withdraw: false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_progress_counts_only_distinct_ranges_and_never_claims_publication() {
        let mut reads = SplitReads::default();
        assert_eq!(reads.record(90..100), 10);
        assert_eq!(reads.record(0..20), 30);
        assert_eq!(reads.record(10..50), 60);
        assert_eq!(reads.record(0..50), 60);
        assert_eq!(reads.record(45..90), 100);
        assert_eq!(reads.record(0..100), 100);
        assert_eq!(split_percent(60, 0), None);
        assert_eq!(split_percent(1, 3), Some(33));
        assert_eq!(split_percent(u64::MAX / 2, u64::MAX), Some(49));
        assert_eq!(split_percent(100, 100), Some(99));
        assert_eq!(split_percent(u64::MAX, 100), Some(99));
    }

    #[test]
    fn fragmented_reads_are_bounded_and_can_still_join_up() {
        let mut reads = SplitReads::default();
        for n in 0..1000 {
            assert!(reads.record(n * 2..n * 2 + 1) <= 64);
        }
        assert_eq!(reads.record(0..2000), 2000);
    }

    #[test]
    fn budget_counts_aligned_surround_audio_muxing_and_other_pending_writes() {
        let b = Budget::for_group(4 * MIB, 180_000_001, 3).unwrap();
        assert_eq!(b.max_bytes, 68 * MIB + 181 * 24_000 * 3);
        assert_eq!(b.required(7 * MIB), Some(b.max_bytes + 263 * MIB));
        assert_eq!(Budget::floor(7 * MIB), Some(263 * MIB));
        let payload = 4_000 * MIB + 24_000;
        assert_eq!(
            Budget::for_group(4_000 * MIB, 100_000, 1)
                .unwrap()
                .max_bytes,
            payload + payload.div_ceil(20)
        );
        assert_eq!(Budget::for_group(1, 0, 1), None);
        assert_eq!(Budget::for_group(1, 1, 0), None);
        assert_eq!(Budget::for_group(u64::MAX, 1, 1), None);
        assert_eq!(Budget::for_group(1, u64::MAX, 512), None);
        assert_eq!(b.required(u64::MAX), None);
    }

    #[test]
    fn a_short_hold_blocks_start_without_cancelling_and_a_long_hold_has_hysteresis() {
        let mut prefetch = Prefetch::default();
        assert!(prefetch.observe(0, false, false).start);
        assert_eq!(prefetch.observe(10, true, false), Admission::default());
        assert_eq!(prefetch.observe(1_009, true, false), Admission::default());
        assert!(prefetch.observe(1_010, true, false).withdraw);
        assert_eq!(prefetch.observe(2_900, false, false), Admission::default());
        assert_eq!(prefetch.observe(3_000, true, false), Admission::default());
        assert_eq!(prefetch.observe(4_900, false, false), Admission::default());
        assert!(prefetch.observe(5_000, false, false).start);
    }

    #[test]
    fn an_output_of_unknown_state_holds_for_five_seconds_and_withdraws_nothing() {
        let mut prefetch = Prefetch::default();
        let mut at = |now, unsettled| {
            let admission = prefetch.observe(now, false, unsettled);
            assert!(!admission.withdraw);
            admission.start
        };
        assert!(at(0, false));
        // At once, so that a song that begins to play has the disk.
        assert!((1_000..6_000).step_by(200).all(|now| !at(now, true)));
        assert!(at(6_000, true) && at(60_000, true));
        // Known for a while, the next unknown state gets its own time.
        assert!(at(61_000, false) && at(62_000, false));
        assert!(!at(63_000, true) && !at(64_000, false) && at(65_000, false));
        // One that comes and goes ends as well.
        assert!(
            (70_000..75_000)
                .step_by(200)
                .all(|now| !at(now, now % 1_000 < 400))
        );
        assert!(
            (75_000..90_000)
                .step_by(200)
                .all(|now| at(now, now % 1_000 < 400))
        );
    }

    #[test]
    fn a_struggling_output_holds_without_a_limit() {
        let mut prefetch = Prefetch::default();
        assert!(!prefetch.observe(0, true, true).start);
        for now in (1_000..90_000).step_by(200) {
            let admission = prefetch.observe(now, true, true);
            assert!(!admission.start && admission.withdraw);
        }
        assert!(!prefetch.observe(91_000, false, false).start);
        assert!(prefetch.observe(91_800, false, false).start);
    }
}
