// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Body-only telemetry. No cache or AppState calls from the socket task.
use super::*;
use bilikara_rust::download_pacing::{Health, Sample};
use std::{sync::Weak, time::Instant};

#[derive(Clone)]
pub(crate) struct Observer(pub(super) Weak<Shared>);

#[derive(Default, Clone, Copy)]
pub(crate) struct Observation {
    pub health: Health,
    pub written_bps: Option<u64>,
    pub need_bps: Option<u64>,
    pub file_bytes: Option<u64>,
    pub file_range: Option<(u64, u64)>,
    pub file_buffer: bilikara_rust::download_pacing::FileBuffer,
    pub lead_ms: Option<i64>,
    pub lag_ms: u64,
    pub pending_ms: u64,
    pub readers: usize,
    pub kind: &'static str,
}

#[derive(Default)]
pub(super) struct Readers {
    streams: Mutex<Vec<Weak<Reader>>>,
    last_write: Arc<Mutex<Option<Instant>>>,
    file: Arc<Mutex<FileWindow>>,
}

/// Only the newest request can extend its contiguous interval. An old
/// reader finishing after a Seek must not restore pre-Seek credit.
#[derive(Default)]
struct FileWindow {
    serial: u64,
    span: Option<(u64, u64)>,
}

impl FileWindow {
    fn begin(&mut self, offset: Option<u64>) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.span = offset.map(|at| match self.span {
            Some((start, end)) if end == at => (start, end),
            _ => (at, at),
        });
        self.serial
    }
}

struct FileWriter {
    window: Arc<Mutex<FileWindow>>,
    serial: u64,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct ReaderActivity {
    pub attached: bool,
    pub written: Option<Instant>,
}

impl CastEndpoint {
    /// Preserve byte totals and media cursors, but never interpret paused
    /// wall time as a slow write or low lead on the resumed stream.
    pub(crate) fn resume_live_pacing(&self, generation: u64) {
        let current = self
            .shared
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(media) = current.media.as_ref().filter(|m| m.id == generation) {
            let readers = media
                .readers
                .streams
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for reader in readers.iter().filter_map(Weak::upgrade) {
                let mut progress = reader.lock();
                progress.history.clear();
                progress.low_since = None;
                progress.writing = progress.writing.map(|_| Instant::now());
            }
        }
    }

    pub(crate) fn reset_file_pacing(&self, generation: u64) {
        let current = self
            .shared
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(media) = current.media.as_ref().filter(|m| m.id == generation) {
            media
                .readers
                .file
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .begin(None);
        }
    }

    /// A late first GET counts only while its own reader still has a live
    /// body stream. Aggregate counters could pair a closed probe with a
    /// different client that has only read headers.
    pub(crate) fn confirm_live_seek_get(
        &self,
        generation: u64,
        deadline: tokio::time::Instant,
        cutoff: tokio::time::Instant,
    ) -> bool {
        let current = self
            .shared
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(media) = current
            .media
            .as_ref()
            .filter(|m| m.id == generation && !m.cancel.is_cancelled())
        else {
            return false;
        };
        !self.is_closed()
            && media
                .readers
                .streams
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter_map(Weak::upgrade)
                .any(|reader| reader.confirmed_in_grace(deadline, cutoff))
    }

    /// HEAD, rejected GETs and tail probes never attach. Keep the last
    /// successful write even after a reader leaves, including between ranges.
    pub(crate) fn reader_activity(&self, generation: u64) -> Option<ReaderActivity> {
        let current = self
            .shared
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let media = current.media.as_ref().filter(|m| m.id == generation)?;
        let readers = &media.readers;
        let attached = readers
            .streams
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(Weak::upgrade)
            .any(|r| !r.cancel.is_cancelled());
        let written = *readers.last_write.lock().unwrap_or_else(|e| e.into_inner());
        Some(ReaderActivity { attached, written })
    }
}

impl Readers {
    #[cfg(test)]
    pub(super) fn age_last_write_for_test(&self, age: Duration) {
        *self.last_write.lock().unwrap() = Some(Instant::now() - age);
    }
    #[cfg(test)]
    pub(super) fn attach(&self, cancel: CancellationToken) -> Arc<Reader> {
        self.attach_at(cancel, None)
    }

    pub(super) fn attach_at(&self, cancel: CancellationToken, offset: Option<u64>) -> Arc<Reader> {
        self.attach_reader(cancel, offset, None)
    }

    pub(super) fn attach_live(
        &self,
        cancel: CancellationToken,
        first_get: Option<tokio::time::Instant>,
    ) -> Arc<Reader> {
        self.attach_reader(cancel, None, first_get)
    }

    fn attach_reader(
        &self,
        cancel: CancellationToken,
        offset: Option<u64>,
        first_get: Option<tokio::time::Instant>,
    ) -> Arc<Reader> {
        let reader = Arc::new(Reader {
            first_get,
            cancel,
            file: offset.map(|at| FileWriter {
                serial: self
                    .file
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .begin(Some(at)),
                window: self.file.clone(),
            }),
            last_write: self.last_write.clone(),
            state: Mutex::default(),
        });
        let mut list = self.streams.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|r| r.strong_count() != 0);
        list.push(Arc::downgrade(&reader));
        reader
    }
}

pub(super) struct Reader {
    first_get: Option<tokio::time::Instant>,
    cancel: CancellationToken,
    file: Option<FileWriter>,
    state: Mutex<Progress>,
    last_write: Arc<Mutex<Option<Instant>>>,
}

#[derive(Default)]
struct Progress {
    first_write: Option<tokio::time::Instant>,
    writing: Option<Instant>,
    last: Option<Instant>,
    waited: Duration,
    bytes: u64,
    watermark: Option<(i64, i64)>,
    jumped: bool,
    low_since: Option<Instant>,
    history: VecDeque<Point>,
}

#[derive(Clone, Copy)]
struct Point {
    at: Instant,
    bytes: u64,
    waited: Duration,
    media: Option<i64>,
    lead_ms: Option<i64>,
}

#[test]
fn live_seek_grace_boundaries_use_play_and_first_body_times() {
    let play = tokio::time::Instant::now();
    let at = |ms| play + Duration::from_millis(ms);
    for (get, body, expected) in [
        (2990, 3000, false), // handled by the ordinary receipt
        (3000, 3001, false),
        (3010, 3011, true),
        (3490, 3500, true),
        (3490, 3501, false),
        (3510, 3511, false),
    ] {
        let reader = Readers::default().attach_live(CancellationToken::new(), Some(at(get)));
        reader.lock().first_write = Some(at(body));
        assert_eq!(reader.confirmed_in_grace(at(3000), at(3500)), expected);
    }
}

impl Reader {
    fn confirmed_in_grace(
        &self,
        deadline: tokio::time::Instant,
        cutoff: tokio::time::Instant,
    ) -> bool {
        self.first_get
            .is_some_and(|at| at > deadline && at <= cutoff)
            && self.lock().first_write.is_some_and(|at| at <= cutoff)
            && !self.cancel.is_cancelled()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Progress> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn writing(&self) {
        self.lock().writing.get_or_insert_with(Instant::now);
    }
    pub(super) fn written(&self, size: usize) {
        let mut p = self.lock();
        let now = Instant::now();
        if let Some(t) = p.writing.take() {
            p.waited += now.saturating_duration_since(t);
        }
        if size > 0 && self.first_get.is_some() {
            p.first_write.get_or_insert_with(tokio::time::Instant::now);
        }
        p.last = Some(now);
        p.bytes += size as u64;
        drop(p);
        *self.last_write.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
        if let Some(file) = &self.file {
            let mut window = file.window.lock().unwrap_or_else(|e| e.into_inner());
            if window.serial == file.serial
                && let Some((_, end)) = &mut window.span
            {
                *end = end.saturating_add(size as u64);
            }
        }
    }
    pub(super) fn complete(&self, mark: (i64, i64), jump: bool) {
        let mut p = self.lock();
        p.watermark = Some(mark);
        if jump {
            p.jumped = true;
            p.history.clear();
            p.low_since = None;
        }
    }
    pub(super) fn sample(&self, clock: Option<i64>) -> Option<Observation> {
        if self.cancel.is_cancelled() {
            return None;
        }
        let mut p = self.lock();
        let now = Instant::now();
        let pending = p
            .writing
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        let pending_ms = pending.as_millis() as u64;
        let file = clock.is_none();
        if file
            && p.writing.is_none()
            && p.last
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            p.history.clear();
            return None;
        }
        let media = p.watermark.map(|(end, _)| end);
        let lead_ms = media.zip(clock).map(|(end, play)| (end - play) / 1000);
        let lag_ms = p.watermark.zip(clock).map_or(0, |((end, slack), play)| {
            (play - end - slack).max(0) as u64 / 1000
        });
        let point = Point {
            at: now,
            bytes: p.bytes,
            waited: p.waited + pending,
            media,
            lead_ms,
        };
        let window = Duration::from_secs(if file { 2 } else { 1 });
        let low_for_ms = if lead_ms.is_some_and(|lead| lead < 1000) {
            now.saturating_duration_since(*p.low_since.get_or_insert(now))
                .as_millis() as u64
        } else {
            p.low_since = None;
            0
        };
        let mut sample = Sample {
            file,
            pending_ms,
            lead_ms,
            low_for_ms,
            lag_ms,
            jump: std::mem::take(&mut p.jumped),
            ..Default::default()
        };
        let mut out = Observation {
            lead_ms,
            lag_ms,
            pending_ms,
            ..Default::default()
        };
        while p.history.get(1).is_some_and(|b| b.at.elapsed() >= window) {
            p.history.pop_front();
        }
        if let Some(old) = p.history.front().filter(|v| v.at.elapsed() >= window) {
            let elapsed = now.saturating_duration_since(old.at).as_micros() as u64;
            let bits = (point.bytes - old.bytes).saturating_mul(8_000_000);
            out.written_bps = Some(bits / elapsed.max(1));
            sample.progressing = point.bytes > old.bytes;
            sample.waiting_ms = point.waited.saturating_sub(old.waited).as_millis() as u64;
            if let Some((then, current)) = old.lead_ms.zip(lead_ms) {
                sample.lead_loss_ms = ((then - current).max(0) as u64)
                    .saturating_mul(1_000_000)
                    .div_ceil(elapsed.max(1));
            }
            // Compare the same bytes over wall time and over their actual
            // media span. VBR, CBR and changes in TS padding need no preset.
            if let Some((then, end)) = old.media.zip(media).filter(|(a, b)| b > a && bits > 0) {
                let span = (end - then) as u64;
                out.need_bps = Some(bits / span);
                sample.ratio_permille = Some(span.saturating_mul(1000) / elapsed.max(1));
            }
        }
        if p.history.len() >= 16 {
            p.history.pop_front();
        }
        p.history.push_back(point);
        out.health = sample.health();
        Some(out)
    }
}

#[test]
fn pacing_late_reader_cannot_recredit_a_replaced_file_range() {
    let readers = Readers::default();
    let old = readers.attach_at(CancellationToken::new(), Some(0));
    old.written(500);
    let new = readers.attach_at(CancellationToken::new(), Some(200));
    new.written(30);
    old.written(500);
    assert_eq!(readers.file.lock().unwrap().span, Some((200, 230)));
    readers.file.lock().unwrap().begin(None);
    new.written(70);
    assert_eq!(readers.file.lock().unwrap().span, None);
}

#[test]
fn pacing_pending_file_write_survives_the_five_second_threshold() {
    let reader = Readers::default().attach(CancellationToken::new());
    reader.lock().writing = Some(Instant::now() - Duration::from_secs(6));
    assert!(reader.sample(None).unwrap().pending_ms >= 5000);
}

impl Observer {
    /// The weak observer cannot keep the listener or its file lease alive.
    pub(crate) fn sample(&self, generation: u64) -> Option<Observation> {
        let shared = self.0.upgrade()?;
        let media = shared
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .media
            .clone()?;
        if media.id != generation || shared.stop.is_cancelled() || media.cancel.is_cancelled() {
            return None;
        }
        let (clock, kind) = match &media.body {
            Body::Live(stream) => (Some(stream.playback_us()), "live"),
            Body::File(f) if f.growth.is_some() => (None, "growing"),
            Body::File(_) => (None, "file"),
        };
        let list = media
            .readers
            .streams
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut worst = None;
        let mut pending_ms = 0;
        let mut lag_ms = 0;
        let mut need_bps = None;
        let mut readers = 0;
        for reader in list.iter().filter_map(Weak::upgrade) {
            if let Some(value) = reader.sample(clock) {
                readers += 1;
                pending_ms = pending_ms.max(value.pending_ms);
                lag_ms = lag_ms.max(value.lag_ms);
                if let Some(bps) = value.need_bps.filter(|v| *v > 0) {
                    need_bps = Some(bps.min(need_bps.unwrap_or(bps)));
                }
                if worst
                    .as_ref()
                    .is_none_or(|other: &Observation| value.health >= other.health)
                {
                    worst = Some(value);
                }
            }
        }
        // A file can play from a previous Range for minutes. Preserve
        // its size even without a reader so the session can use RelTime.
        if clock.is_some()
            && readers == 0
            && media.published.elapsed() >= Duration::from_secs(2)
            && media
                .readers
                .last_write
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            return None;
        }
        Some(Observation {
            readers,
            kind,
            file_range: if clock.is_none() {
                media
                    .readers
                    .file
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .span
                    .filter(|(a, b)| a < b)
            } else {
                None
            },
            file_bytes: match &media.body {
                Body::File(f) => Some(f.length),
                Body::Live(_) => None,
            },
            lag_ms,
            pending_ms,
            need_bps,
            ..worst.unwrap_or_default()
        })
    }
}
