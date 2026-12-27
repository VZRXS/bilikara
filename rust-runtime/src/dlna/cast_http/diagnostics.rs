// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::{DeviceContext, Reason};
use crate::experimental_libav::cast_mux::CastStart;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, oneshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpStage {
    Listener,
    Get,
    Head,
    PeerMismatch,
    FirstByte,
    BytesWritten,
    LiveJump,
    Rejected,
    Disconnect,
}

impl HttpStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Listener => "http.listener",
            Self::Get => "http.get",
            Self::Head => "http.head",
            Self::PeerMismatch => "http.peer_mismatch",
            Self::FirstByte => "http.first_byte",
            Self::BytesWritten => "http.bytes_written",
            Self::LiveJump => "http.live_jump",
            Self::Rejected => "http.rejected",
            Self::Disconnect => "http.disconnect",
        }
    }
}

/// T2-style recordable facts. No URI, capability token, address or raw IO error
/// is retained. connection_id correlates request / first byte / disconnect.
#[derive(Clone, Debug)]
pub struct HttpStageResult {
    pub stage: HttpStage,
    pub context: DeviceContext,
    pub generation: Option<u64>,
    pub connection_id: u64,
    pub elapsed: Duration,
    pub http_status: Option<u16>,
    pub result: Result<(), Reason>,
    pub bytes_written: u64,
    pub disconnect_reason: Option<Reason>,
    /// Join/jump watermark relative to live_start.timestamp_origin_us. Thus
    /// source timestamp = origin + media_time_us; presentation elapsed from
    /// the source start = origin + media_time_us - source_start_us.
    pub media_time_us: Option<i64>,
    pub live_start: Option<CastStart>,
}

#[derive(Clone, Debug)]
pub struct HttpDiagnostics {
    pub stages: Vec<HttpStageResult>,
    pub dropped_stages: usize,
    /// Body bytes, including progress not yet in a terminal BytesWritten stage.
    pub bytes_written: u64,
    pub peer_mismatches: u64,
    pub rejected: u64,
    /// Retained independently of the bounded stage log so subscribers can
    /// recover after broadcast lag. Reset on publishing a new generation.
    pub first_get_written: bool,
    pub delivery_complete: bool,
    /// Where the unbroken stretch of the file that reaches its last byte
    /// begins, as a part of its length. A receiver that jumped never completes
    /// the file; one that only read its end for the length starts close to 1.
    pub tail_sent_from: Option<f64>,
    pub generation: Option<u64>,
}

struct Records {
    stages: VecDeque<HttpStageResult>,
    dropped: usize,
    bytes: u64,
    sampled_period: u64,
    mismatches: u64,
    rejected: u64,
    first: bool,
    // Armed immediately before SetURI, including on a retry of the same URI.
    transition: Option<crate::dlna::diagnostics::TransitionTrace>,
    pending_get: Option<(bool, oneshot::Sender<tokio::time::Instant>)>,
    complete: bool,
    // Merged half-open ranges. A tail probe or repeated Range GET alone
    // cannot certify that this generation's whole file was delivered.
    ranges: Vec<(u64, u64)>,
    // The same for the end of the file only. A receiver that reads in many
    // pieces fills `ranges` long before it gets here.
    tail: Vec<(u64, u64)>,
    tail_sent_from: Option<f64>,
    generation: Option<u64>,
}

/// Adds a half-open range to merged ones and returns the stretch it joined.
fn merge(ranges: &mut Vec<(u64, u64)>, mut span: (u64, u64)) -> (u64, u64) {
    ranges.retain(|&(lo, hi)| {
        if hi < span.0 || lo > span.1 {
            return true;
        }
        span = (lo.min(span.0), hi.max(span.1));
        false
    });
    span
}

pub(super) struct Diagnostics {
    pub(super) evidence: super::HttpEvidence,
    records: Mutex<Records>,
    capacity: usize,
    pub(super) events: broadcast::Sender<HttpStageResult>,
    pub(super) clock: Instant,
    pub(super) context: DeviceContext,
}

impl Diagnostics {
    pub(super) fn new(context: DeviceContext, capacity: usize) -> Self {
        Self {
            evidence: Default::default(),
            records: Mutex::new(Records {
                sampled_period: 0,
                stages: VecDeque::new(),
                dropped: 0,
                bytes: 0,
                mismatches: 0,
                rejected: 0,
                first: false,
                transition: None,
                pending_get: None,
                complete: false,
                ranges: Vec::new(),
                tail: Vec::new(),
                tail_sent_from: None,
                generation: None,
            }),
            capacity,
            events: broadcast::channel(capacity).0,
            clock: Instant::now(),
            context,
        }
    }

    pub(super) fn generation(&self, generation: u64) {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        r.generation = Some(generation);
        r.first = false;
        r.pending_get = None;
        r.transition = None;
        r.complete = false;
        r.ranges.clear();
        r.tail.clear();
        r.tail_sent_from = None;
    }

    pub(super) fn file_written(&self, generation: u64, start: u64, bytes: u64, length: u64) {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.generation != Some(generation) || bytes == 0 || r.complete {
            return;
        }
        let written = (start, start + bytes);
        let tail = merge(&mut r.tail, written);
        if tail.1 >= length {
            r.tail_sent_from = Some(tail.0 as f64 / length as f64);
        }
        // Here the start of the file is what may be forgotten.
        r.tail.push(tail);
        if r.tail.len() > 64
            && let Some(first) = (0..r.tail.len()).min_by_key(|&i| r.tail[i])
        {
            r.tail.swap_remove(first);
        }
        let span = merge(&mut r.ranges, written);
        r.complete = span == (0, length);
        // Bound memory on fragmented reads. Forgetting coverage can only
        // defer confirmation, never certify unwritten bytes.
        if r.ranges.len() < 64 {
            r.ranges.push(span);
        }
    }

    pub(super) fn live_completed(&self, generation: u64) {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.generation == Some(generation) {
            r.complete = true;
        }
    }

    pub(super) fn expect_get(
        &self,
        generation: u64,
        require_body: bool,
    ) -> oneshot::Receiver<tokio::time::Instant> {
        let (tx, rx) = oneshot::channel();
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.generation == Some(generation) {
            r.pending_get = Some((require_body, tx));
        }
        rx
    }

    pub(super) fn observe_get(
        &self,
        generation: u64,
        trace: crate::dlna::diagnostics::TransitionTrace,
    ) {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.generation == Some(generation) {
            r.transition = Some(trace);
        }
    }

    pub(super) fn accepted_get(&self, generation: u64) -> Option<tokio::time::Instant> {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.generation == Some(generation)
            && let Some(trace) = r.transition.take()
        {
            trace.first_get();
        }
        if r.generation == Some(generation)
            && matches!(r.pending_get, Some((false, _)))
            && let Some((_, tx)) = r.pending_get.take()
        {
            // Tag only the request that actually satisfied this observation.
            let at = tokio::time::Instant::now();
            return tx.send(at).ok().map(|()| at);
        }
        None
    }

    pub(super) fn written(&self, bytes: usize, generation: u64) {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        self.sample_until(&mut r, self.clock.elapsed());
        r.bytes = r.bytes.saturating_add(bytes as u64);
        if r.generation == Some(generation) {
            r.first = true;
            if let Some((true, _)) = r.pending_get.as_ref()
                && let Some((_, tx)) = r.pending_get.take()
            {
                let _ = tx.send(tokio::time::Instant::now());
            }
        }
    }

    fn sample_until(&self, records: &mut Records, elapsed: Duration) {
        let period = elapsed.as_secs() / 10;
        if period > records.sampled_period {
            self.evidence
                .sample(records.sampled_period + 1, period, records.bytes);
            records.sampled_period = period;
        }
    }

    pub(super) fn sample_delivery(&self) {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        self.sample_until(&mut r, self.clock.elapsed());
    }

    pub(super) fn record(&self, event: HttpStageResult) {
        if let Some(reason) = event.disconnect_reason {
            self.evidence.ended(&event, reason);
        }
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.stages.len() == self.capacity {
            r.stages.pop_front();
            r.dropped = r.dropped.saturating_add(1);
        }
        if event.stage == HttpStage::PeerMismatch {
            r.mismatches = r.mismatches.saturating_add(1);
        }
        if event.stage == HttpStage::Rejected {
            r.rejected = r.rejected.saturating_add(1);
        }
        r.stages.push_back(event.clone());
        // Publish under the same short lock to preserve stage ordering.
        let _ = self.events.send(event);
    }

    pub(super) fn snapshot(&self) -> HttpDiagnostics {
        let r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        HttpDiagnostics {
            stages: r.stages.iter().cloned().collect(),
            dropped_stages: r.dropped,
            bytes_written: r.bytes,
            peer_mismatches: r.mismatches,
            rejected: r.rejected,
            first_get_written: r.first,
            delivery_complete: r.complete,
            tail_sent_from: r.tail_sent_from,
            generation: r.generation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sent_end_of_a_file_survives_many_pieces() {
        let d = Diagnostics::new(super::super::tests::context(), 1);
        d.generation(1);
        let from = |d: &Diagnostics| d.snapshot().tail_sent_from;
        // Pieces with holes between them fill the ranges of the whole file.
        for i in 0..100 {
            d.file_written(1, i * 20, 10, 10_000);
        }
        assert_eq!(from(&d), None);
        // A look at the end, then the last part in interleaved pieces.
        d.file_written(1, 9_990, 10, 10_000);
        assert_eq!(from(&d), Some(0.999));
        for start in [9_000, 9_010] {
            for i in 0..50 {
                d.file_written(1, start + i * 20, 10, 10_000);
            }
        }
        assert_eq!(from(&d), Some(0.9));
        assert!(!d.snapshot().delivery_complete);
        // Bytes of an earlier file prove nothing.
        d.generation(2);
        d.file_written(1, 0, 10_000, 10_000);
        assert_eq!(from(&d), None);
        d.file_written(2, 0, 10_000, 10_000);
        assert_eq!(from(&d), Some(0.0));
        assert!(d.snapshot().delivery_complete);
    }

    #[test]
    fn ten_second_delivery_samples_hold_the_total_across_idle_intervals() {
        let d = Diagnostics::new(super::super::tests::context(), 1);
        d.written(300, 1);
        {
            let mut r = d.records.lock().unwrap();
            for second in [9, 10, 29] {
                d.sample_until(&mut r, Duration::from_secs(second));
            }
        }
        d.written(40, 1);
        d.sample_until(&mut d.records.lock().unwrap(), Duration::from_secs(41));
        assert_eq!(
            serde_json::json!(d.evidence)["delivery_timeline"],
            serde_json::json!([
                {"at_ms":10000,"bytes_written":300},{"at_ms":20000,"bytes_written":300},
                {"at_ms":30000,"bytes_written":340},{"at_ms":40000,"bytes_written":340}
            ])
        );
    }
}
