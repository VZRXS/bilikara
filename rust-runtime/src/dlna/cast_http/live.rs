// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Whole-GOP, bounded multi-reader storage for T3's schema-2 event stream.
use super::continuity;
use crate::experimental_libav::{LibavMetadataProbe, ProbeError, cast_mux::*};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

const MAX_CHUNK: usize = 188 * 128;
pub const MAX_RING_BYTES: usize = 128 * 1024 * 1024;
/// How far a pause may set the clock back. With the lead of the show, the only
/// producer that asks for it, this stays within the burst.
const PAUSE_BACK: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct LiveOptions {
    /// Never less than ten seconds. Whole GOPs may extend this window.
    pub retention: Duration,
    /// Shared with T3's producer pacing and each reader's initial burst.
    pub burst: Duration,
    pub max_bytes: usize,
    /// Allowed delay behind the wall-clock playback point, excluding the
    /// initial backward keyframe seek. Independent of bitrate and burst bytes.
    pub max_client_lag: Duration,
}

impl Default for LiveOptions {
    fn default() -> Self {
        Self {
            retention: Duration::from_secs(10),
            burst: Duration::from_secs(5),
            max_bytes: 64 * 1024 * 1024,
            max_client_lag: Duration::from_secs(3),
        }
    }
}

impl LiveOptions {
    pub fn pacing(&self) -> CastPacing {
        CastPacing::Realtime { burst: self.burst }
    }

    fn validate(&self) -> Result<(), LiveError> {
        if self.retention < Duration::from_secs(10)
            || self.retention > Duration::from_secs(120)
            || self.burst > self.retention
            || self.max_bytes < MAX_CHUNK
            || self.max_bytes > MAX_RING_BYTES
            || self.max_client_lag.is_zero()
            || self.max_client_lag > self.retention
        {
            return Err(LiveError::InvalidOptions);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveError {
    InvalidOptions,
    InvalidEvent,
    /// The ten-second window / current GOP cannot fit. Never silently retain
    /// less history or block the generator on one HTTP consumer.
    BufferLimit,
    /// External DTS exceeded elapsed playback time plus the configured burst.
    /// Terminal: no bytes are accepted or evicted for the rejected event.
    ProducerAhead,
    ProducerFailed,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct LiveSnapshot {
    pub start: Option<CastStart>,
    pub buffered_bytes: usize,
    pub retained_span: Duration,
    pub keyframes: usize,
    pub finished: bool,
    pub error: Option<LiveError>,
}

struct Chunk {
    index: u64,
    sequence: u64,
    time_us: i64,
    bytes: Arc<[u8]>,
    ends_unit: bool,
}

#[derive(Default)]
struct Ring {
    start: Option<CastStart>,
    chunks: VecDeque<Chunk>,
    keys: VecDeque<(u64, i64, u64)>,
    bytes: usize,
    next: u64,
    next_index: u64,
    last_time: i64,
    finished: bool,
    error: Option<LiveError>,
    began: Option<tokio::time::Instant>,
    frozen: Option<(tokio::time::Instant, bool)>,
    resumed: Option<tokio::time::Instant>,
    pes: continuity::PesBoundary,
}

impl Ring {
    fn elapsed(&self) -> Duration {
        self.began.map_or(Duration::ZERO, |start| {
            self.frozen
                .map_or_else(tokio::time::Instant::now, |(at, _)| at)
                .saturating_duration_since(start)
        })
    }

    fn playback_us(&self) -> i64 {
        self.elapsed().as_micros().min(self.last_time as u128) as i64
    }
}

/// Shared reader/cancellation handle. Only its unique producer can write.
///
/// ```compile_fail
/// use bilikara_runtime::dlna::cast_http::{LiveOptions, LiveStream};
/// use bilikara_runtime::experimental_libav::cast_mux::CastEvent;
/// let (stream, _) = LiveStream::external(LiveOptions::default()).unwrap();
/// stream.push(CastEvent::Data { bytes: &[], time_us: 0, key: true });
/// ```
/// ```compile_fail
/// use bilikara_runtime::dlna::cast_http::{LiveOptions, LiveStream};
/// let (stream, _) = LiveStream::external(LiveOptions::default()).unwrap();
/// stream.finish(true);
/// ```
/// ```compile_fail
/// use bilikara_runtime::dlna::cast_http::LiveStream;
/// use bilikara_runtime::experimental_libav::{LibavMetadataProbe, cast_mux::CastInputs};
/// fn duplicate_writer(stream: &LiveStream, probe: &LibavMetadataProbe, inputs: &CastInputs<'_>) {
///     stream.generate(probe, inputs, 1024);
/// }
/// ```
pub struct LiveStream {
    pub(super) options: LiveOptions,
    start_on_delivery: bool,
    ring: Mutex<Ring>,
    producer_wake: std::sync::Condvar,
    pub(super) wake: Notify,
    stop: AtomicBool,
}

/// One external producer for a fresh stream. Dropping an unfinished producer
/// fails the stream and wakes readers, including during callback unwinding.
/// Keep this handle on the producer worker; individual HTTP readers do not own it.
/// It is not cloneable, and writes require exclusive access.
///
/// ```compile_fail
/// use bilikara_runtime::dlna::cast_http::LiveProducer;
/// fn duplicate<T: Clone>() {}
/// duplicate::<LiveProducer>();
/// ```
/// ```compile_fail
/// use bilikara_runtime::dlna::cast_http::LiveProducer;
/// fn shared_writer(producer: &LiveProducer) {
///     producer.push(&[], 0, true).unwrap();
/// }
/// ```
pub struct LiveProducer {
    stream: Arc<LiveStream>,
    finished: bool,
}

impl LiveProducer {
    /// Submit the actual timestamp basis immediately before producing data.
    /// This starts externally timed streams. Paced playback waits for HTTP.
    pub fn start(&mut self, start: CastStart) -> Result<(), LiveError> {
        self.stream.push_event(CastEvent::Start(start), true)
    }

    /// Nonblocking, bounded copy of a complete TS-aligned callback chunk.
    /// `time_us` is a nonnegative, monotonic DTS watermark relative to Start's
    /// timestamp origin. A key chunk starts a decodable GOP with PSI/IDR.
    /// Like T3, the producer must flush complete muxed packets before changing
    /// the watermark; equal-watermark chunks may continue the same PES.
    /// Exceeding elapsed playback time plus `burst` fails the generation with
    /// `ProducerAhead`, before changing or evicting any buffered data.
    pub fn push(&mut self, bytes: &[u8], time_us: i64, key: bool) -> Result<(), LiveError> {
        self.stream.push_event(
            CastEvent::Data {
                bytes,
                time_us,
                key,
            },
            true,
        )
    }

    pub(crate) fn push_paced(
        &mut self,
        bytes: &[u8],
        time_us: i64,
        key: bool,
        due: Duration,
    ) -> Result<(), LiveError> {
        self.stream.push_when(
            CastEvent::Data {
                bytes,
                time_us,
                key,
            },
            true,
            Some(due),
        )
    }

    /// Borrow for native callbacks (including next's L1). Generation retirement
    /// sets this flag even while no bytes are being produced. Never clear it.
    pub fn cancellation(&self) -> &AtomicBool {
        self.stream.cancellation()
    }

    /// External pacing must use the same lead as the HTTP readers. The ring
    /// never blocks a producer; exceeding its byte budget or lead is an error.
    pub fn pacing(&self) -> CastPacing {
        self.stream.options.pacing()
    }

    /// Close after EOF or failure. Preserve validation/buffer/cancellation errors.
    pub fn finish(mut self, success: bool) -> Result<(), LiveError> {
        self.stream.finish(success);
        self.finished = true;
        self.stream.snapshot().error.map_or(Ok(()), Err)
    }

    /// Consume the unique writer on a worker thread for T3 generation.
    /// Pace the mux callback here so T3's standalone wall clock cannot run
    /// ahead of this generation while the receiver is paused.
    pub fn generate(
        mut self,
        probe: &LibavMetadataProbe,
        inputs: &CastInputs<'_>,
        max_bytes: u64,
    ) -> Result<CastSummary, ProbeError> {
        let result = probe.cast_ts_with_events(
            inputs,
            CastPacing::FullSpeed,
            max_bytes,
            self.cancellation(),
            &mut |event| {
                let due = match &event {
                    CastEvent::Start(_) => None,
                    CastEvent::Data { time_us, .. } => Some(
                        Duration::from_micros((*time_us).max(0) as u64)
                            .saturating_sub(self.stream.options.burst),
                    ),
                };
                self.stream.push_when(event, true, due).is_ok()
            },
        );
        self.stream.finish(result.is_ok());
        self.finished = true;
        result
    }
}

impl Drop for LiveProducer {
    fn drop(&mut self) {
        if !self.finished {
            self.stream.finish(false);
        }
    }
}

pub(super) struct Cursor {
    sequence: Option<u64>,
    index: u64,
    join_slack_us: i64,
    last_media_us: Option<i64>,
    pending_jump: Option<(super::evidence::JumpReason, u64)>,
}

impl Cursor {
    pub(super) fn watermark(&self) -> (i64, i64) {
        (self.last_media_us.unwrap_or_default(), self.join_slack_us)
    }
    pub(super) fn new() -> Self {
        Self {
            sequence: None,
            index: 0,
            join_slack_us: 0,
            last_media_us: None,
            pending_jump: None,
        }
    }
}

pub(super) enum Read {
    Data {
        chunks: Vec<Arc<[u8]>>,
        time_us: i64,
        jump: Option<(super::evidence::JumpReason, u64)>,
        start: CastStart,
        playback_us: i64,
    },
    Wait,
    End(Result<(), LiveError>),
}

impl LiveStream {
    /// Allocate a separate generation and its external producer. Publish the
    /// stream through CastEndpoint::publish_live, then feed the producer from a
    /// worker. Use a fresh pair for every seek/restart. T3 can consume the
    /// producer with `generate`; external producers use `start` / `push`.
    ///
    /// ```no_run
    /// use bilikara_runtime::dlna::cast_http::{LiveError, LiveOptions, LiveStream};
    /// use bilikara_runtime::experimental_libav::cast_mux::CastStart;
    /// use std::sync::atomic::Ordering;
    /// fn feed(start: CastStart, packet: &[u8]) -> Result<(), LiveError> {
    ///     let (stream, mut producer) = LiveStream::external(LiveOptions::default())?;
    ///     let cancelled = stream.cancellation();
    ///     producer.start(start)?;
    ///     if !cancelled.load(Ordering::Acquire) {
    ///         producer.push(packet, 0, true)?;
    ///     }
    ///     producer.finish(true)
    /// }
    /// ```
    pub fn external(options: LiveOptions) -> Result<(Arc<Self>, LiveProducer), LiveError> {
        Self::new(options).map(Self::pair)
    }

    /// For producers that pace themselves by this stream's clock: it waits for
    /// the first consumer.
    pub(crate) fn playback() -> Result<(Arc<Self>, LiveProducer), LiveError> {
        let mut stream = Self::new(LiveOptions::default())?;
        stream.start_on_delivery = true;
        Ok(stream.pair())
    }

    fn pair(self) -> (Arc<Self>, LiveProducer) {
        let stream = Arc::new(self);
        let producer = LiveProducer {
            stream: stream.clone(),
            finished: false,
        };
        (stream, producer)
    }

    pub(super) fn delivered(&self) {
        if self.start_on_delivery {
            let mut r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
            r.began.get_or_insert_with(tokio::time::Instant::now);
            drop(r);
            self.producer_wake.notify_all();
            self.wake.notify_waiters();
        }
    }

    pub(super) fn new(options: LiveOptions) -> Result<Self, LiveError> {
        options.validate()?;
        Ok(Self {
            options,
            start_on_delivery: false,
            ring: Mutex::new(Ring::default()),
            producer_wake: std::sync::Condvar::new(),
            wake: Notify::new(),
            stop: AtomicBool::new(false),
        })
    }

    /// Borrow from the reader handle when a native call also needs a mutable
    /// producer in its callback. Generation retirement sets it; never clear it.
    pub fn cancellation(&self) -> &AtomicBool {
        &self.stop
    }

    // Synthetic ring tests intentionally bypass realtime pacing.
    #[cfg(test)]
    pub(super) fn push(&self, event: CastEvent<'_>) -> Result<(), LiveError> {
        self.push_event(event, false)
    }

    fn push_event(&self, event: CastEvent<'_>, enforce_lead: bool) -> Result<(), LiveError> {
        self.push_when(event, enforce_lead, None)
    }

    // L0/L1 wait on the very clock used for admission, under the same lock.
    // A pause cannot race the next eviction. External push stays nonblocking.
    fn push_when(
        &self,
        event: CastEvent<'_>,
        enforce_lead: bool,
        due: Option<Duration>,
    ) -> Result<(), LiveError> {
        let mut r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(target) = due {
            while !self.stop.load(Ordering::Acquire) && !r.finished && r.start.is_some() {
                if r.frozen.is_some() || (r.began.is_none() && !target.is_zero()) {
                    r = self
                        .producer_wake
                        .wait(r)
                        .unwrap_or_else(|e| e.into_inner());
                } else if let Some(delay) = target.checked_sub(r.elapsed()).filter(|d| !d.is_zero())
                {
                    r = self
                        .producer_wake
                        .wait_timeout(r, delay)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                } else {
                    break;
                }
            }
        }
        if self.stop.load(Ordering::Acquire) {
            return Err(LiveError::Cancelled);
        }
        if let Some(error) = r.error {
            return Err(error);
        }
        let result = if r.finished {
            Err(LiveError::InvalidEvent)
        } else {
            match event {
                CastEvent::Start(start) if r.start.is_none() && r.chunks.is_empty() => {
                    r.start = Some(start);
                    if !self.start_on_delivery {
                        r.began = Some(tokio::time::Instant::now());
                    }
                    Ok(())
                }
                CastEvent::Data {
                    bytes,
                    time_us,
                    key,
                } => self.append(&mut r, bytes, time_us, key, enforce_lead),
                _ => Err(LiveError::InvalidEvent),
            }
        };
        if let Err(error) = result {
            r.error = Some(error);
            r.finished = true;
        }
        drop(r);
        self.wake.notify_waiters();
        result
    }

    fn append(
        &self,
        r: &mut Ring,
        bytes: &[u8],
        time_us: i64,
        key: bool,
        enforce_lead: bool,
    ) -> Result<(), LiveError> {
        if r.start.is_none()
            || (r.chunks.is_empty() && !key)
            || time_us < 0
            || time_us < r.last_time
            || bytes.len() > MAX_CHUNK
            || !continuity::valid(bytes)
        {
            return Err(LiveError::InvalidEvent);
        }
        if enforce_lead
            && Duration::from_micros(time_us as u64)
                > r.elapsed().saturating_add(self.options.burst)
        {
            return Err(LiveError::ProducerAhead);
        }
        let cutoff = time_us.saturating_sub(self.options.retention.as_micros() as i64);
        if r.chunks.back().is_some_and(|c| time_us > c.time_us || key) {
            // T3 flushes AVIO after each complete muxed packet. A changed
            // watermark / new IDR group therefore closes the previous PES.
            r.chunks.back_mut().expect("back exists").ends_unit = true;
            r.pes.reset();
        }
        // Keep the entire GOP containing the beginning of the window.
        while let Some(&(sequence, _, _)) = r.keys.get(1).filter(|(_, time, _)| *time <= cutoff) {
            while r.chunks.front().is_some_and(|c| c.sequence < sequence) {
                r.bytes -= r.chunks.pop_front().expect("front exists").bytes.len();
            }
            r.keys.pop_front();
        }
        if bytes.len() > self.options.max_bytes.saturating_sub(r.bytes) {
            return Err(LiveError::BufferLimit);
        }
        let sequence = r.next;
        r.next = r
            .next
            .checked_add(bytes.len() as u64)
            .ok_or(LiveError::BufferLimit)?;
        r.bytes += bytes.len();
        r.last_time = time_us;
        let index = r.next_index;
        r.next_index = r.next_index.checked_add(1).ok_or(LiveError::BufferLimit)?;
        if key {
            r.keys.push_back((sequence, time_us, index));
        }
        let ends_unit = r.pes.observe(bytes);
        r.chunks.push_back(Chunk {
            index,
            sequence,
            time_us,
            bytes: Arc::from(bytes),
            ends_unit,
        });
        Ok(())
    }

    /// External producers call this after EOF or failure; generate does it for
    /// callers automatically. Already reported ring errors are preserved.
    pub(super) fn finish(&self, success: bool) {
        let mut r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        r.finished = true;
        if let Some(last) = r.chunks.back_mut() {
            last.ends_unit = true;
        }
        if !success && r.error.is_none() {
            r.error = Some(LiveError::ProducerFailed);
        }
        drop(r);
        self.wake.notify_waiters();
    }

    pub fn cancel(&self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            let mut r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
            r.chunks = VecDeque::new();
            r.keys = VecDeque::new();
            r.bytes = 0;
            r.finished = true;
            r.error = Some(LiveError::Cancelled);
        }
        self.producer_wake.notify_all();
        self.wake.notify_waiters();
    }

    pub(super) fn playback_us(&self) -> i64 {
        self.ring
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .playback_us()
    }

    /// One generation owns one active-time clock. Keep the ring, PTS and
    /// reader cursors intact; only the clock origin moves on resume.
    pub(crate) fn set_paused(&self, paused: bool, keepalive: bool) {
        if paused {
            self.pause_at(Duration::MAX, keepalive);
        } else {
            self.resume_from(Duration::ZERO);
        }
    }

    /// Pauses for a receiver that stood still a moment ago, when this much
    /// media time had passed. What is stored since then must stay within the
    /// lead, so the clock goes back by `PAUSE_BACK` at most.
    pub(crate) fn pause_at(&self, passed: Duration, keepalive: bool) {
        let mut r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        let now = tokio::time::Instant::now();
        let at = r.began.and_then(|start| start.checked_add(passed));
        let least = now.checked_sub(PAUSE_BACK).unwrap_or(now);
        let at = at.map_or(now, |at| at.max(least).min(now));
        r.frozen.get_or_insert((at, keepalive));
        drop(r);
        self.producer_wake.notify_all();
        self.wake.notify_waiters();
    }

    /// Resumes for a receiver that went on by itself and has played `since`
    /// then already.
    pub(crate) fn resume_from(&self, since: Duration) {
        let mut r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        let now = tokio::time::Instant::now();
        if let Some((at, _)) = r.frozen.take() {
            if let Some(start) = &mut r.began {
                let held = now.saturating_duration_since(at.max(*start));
                *start += held.saturating_sub(since);
            }
            r.resumed = Some(now);
        }
        drop(r);
        self.producer_wake.notify_all();
        self.wake.notify_waiters();
    }

    pub(crate) fn clock(&self) -> (Duration, Option<bool>) {
        let r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        (r.elapsed(), r.frozen.map(|(_, keep)| keep))
    }

    /// Media time since the first body byte; `None` before it.
    pub(crate) fn elapsed(&self) -> Option<Duration> {
        let r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        r.began.map(|_| r.elapsed())
    }

    /// One whose clock began `ago`.
    #[cfg(test)]
    pub(crate) fn begun(ago: Duration) -> Arc<Self> {
        let stream = Self::new(LiveOptions::default()).expect("valid options");
        stream.set_elapsed(ago);
        Arc::new(stream)
    }

    pub(super) fn write_deadline(&self, deadline: tokio::time::Instant) -> tokio::time::Instant {
        let r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        if r.frozen.is_some() {
            tokio::time::Instant::now() + super::WRITE_STALL
        } else {
            r.resumed
                .map_or(deadline, |at| deadline.max(at + super::WRITE_STALL))
        }
    }

    pub fn snapshot(&self) -> LiveSnapshot {
        let r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        LiveSnapshot {
            start: r.start,
            buffered_bytes: r.bytes,
            retained_span: Duration::from_micros(
                r.chunks
                    .front()
                    .map_or(0, |c| r.last_time - c.time_us)
                    .max(0) as u64,
            ),
            keyframes: r.keys.len(),
            finished: r.finished,
            error: r.error,
        }
    }

    #[cfg(test)]
    pub(super) fn set_elapsed(&self, elapsed: Duration) {
        self.ring.lock().unwrap().began = Some(tokio::time::Instant::now() - elapsed);
    }

    #[cfg(test)]
    pub(super) fn advance_if_running(&self, elapsed: Duration) {
        if let Some(start) = &mut self.ring.lock().unwrap().began {
            *start -= elapsed;
        }
    }

    pub(super) fn read(&self, cursor: &mut Cursor) -> Read {
        if self.stop.load(Ordering::Acquire) {
            return Read::End(Err(LiveError::Cancelled));
        }
        let r = self.ring.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(error) = r.error {
            return Read::End(Err(error));
        }
        // Before paced playback delivers a byte, playback_us stays at zero.
        // Its most recently generated key is ahead of playback, not a join.
        if r.frozen.is_some() {
            return Read::Wait;
        }
        let playback_us = r.playback_us();
        let target = if r.began.is_none() {
            r.keys.front()
        } else {
            r.keys
                .iter()
                .rev()
                .find(|(_, time, _)| *time <= playback_us)
                .or_else(|| r.keys.front())
        };
        match cursor.sequence {
            None => {
                if let Some(&(sequence, time, index)) = target {
                    cursor.sequence = Some(sequence);
                    cursor.index = index;
                    cursor.join_slack_us = playback_us.saturating_sub(time).max(0);
                }
            }
            Some(sequence) => {
                let expired = r.chunks.front().is_some_and(|c| sequence < c.sequence);
                let time = r
                    .chunks
                    .front()
                    .and_then(|front| cursor.index.checked_sub(front.index))
                    .and_then(|offset| usize::try_from(offset).ok())
                    .and_then(|offset| r.chunks.get(offset))
                    .map_or(r.last_time, |c| c.time_us);
                let lagged = playback_us.saturating_sub(time)
                    > self.options.max_client_lag.as_micros() as i64 + cursor.join_slack_us;
                if (expired || lagged)
                    && let Some(&(key_sequence, _, index)) =
                        target.filter(|(key_sequence, _, _)| *key_sequence > sequence)
                {
                    cursor.sequence = Some(key_sequence);
                    cursor.index = index;
                    // Once evicted, the cursor's next chunk is unavailable.
                    // Measure from its last delivered media watermark instead.
                    let (reason, from) = if expired {
                        (
                            super::evidence::JumpReason::Expired,
                            cursor.last_media_us.unwrap_or(time),
                        )
                    } else {
                        (super::evidence::JumpReason::Lag, time)
                    };
                    cursor.pending_jump = Some((
                        reason,
                        playback_us.saturating_sub(from).max(0) as u64 / 1000,
                    ));
                }
            }
        }
        let offset = r
            .chunks
            .front()
            .and_then(|front| cursor.index.checked_sub(front.index))
            .and_then(|offset| usize::try_from(offset).ok());
        let chunk = offset.and_then(|offset| r.chunks.get(offset));
        if let Some(chunk) = chunk.filter(|chunk| cursor.sequence == Some(chunk.sequence)) {
            let offset = offset.expect("chunk offset");
            let Some(end) = r.chunks.iter().skip(offset).position(|c| c.ends_unit) else {
                return Read::Wait;
            };
            let last = &r.chunks[offset + end];
            let chunks = r
                .chunks
                .iter()
                .skip(offset)
                .take(end + 1)
                .map(|c| c.bytes.clone())
                .collect();
            cursor.sequence = Some(last.sequence + last.bytes.len() as u64);
            cursor.index = last.index + 1;
            cursor.last_media_us = Some(last.time_us);
            Read::Data {
                chunks,
                time_us: chunk.time_us,
                jump: cursor.pending_jump.take(),
                start: r.start.expect("validated start"),
                // An evicted prefix cannot be paced against a clock that
                // still waits for this write. Start at the retained key.
                playback_us: if r.began.is_none() {
                    chunk.time_us
                } else {
                    playback_us
                },
            }
        } else if r.finished {
            Read::End(Ok(()))
        } else {
            Read::Wait
        }
    }
}
