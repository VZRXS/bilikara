// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Only for native media with explicit stream identity. Workers own sockets;
//! the coordinator alone advances each contiguous prefix and writes the file.
use super::*;
use bilikara_rust::segment_recovery::{
    MAX_HANDOFFS, Sample, Window, helper_faster, shared_drop, slowest,
};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Pending,
    Ranges,
    WholeFile,
}

pub(super) struct Group<'a> {
    pub request: &'a DownloadRequest,
    pub groups: &'a [usize],
    pub id: usize,
    pub mode: Mode,
}

pub(super) struct Source {
    url: String,
    headers: HeaderMap,
    candidate: usize,
    mirror: bool,
    host: String,
}

impl Group<'_> {
    pub fn sources(&self, first: usize, rewritten: bool) -> Result<Vec<Source>, MultipartError> {
        let mut sources = Vec::new();
        for (index, c) in self.request.candidates.iter().enumerate().skip(first) {
            if self.groups[index] != self.id {
                continue;
            }
            let url = c.url.trim();
            let mirror = bilibili_mirror_url(url).filter(|_| index != first || rewritten);
            for (url, mirror) in mirror
                .into_iter()
                .map(|m| (m, true))
                .chain([(url.to_owned(), false)])
            {
                if sources.iter().any(|s: &Source| s.url == url) {
                    continue;
                }
                let headers = candidate_headers(c).map_err(|e| {
                    MultipartError::Download(
                        DownloadError::new(DownloadErrorKind::InvalidRequest, e)
                            .for_candidate(index),
                    )
                })?;
                let host = reqwest::Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_default();
                sources.push(Source {
                    url,
                    headers,
                    candidate: index,
                    mirror,
                    host,
                });
            }
        }
        Ok(sources)
    }
}

// The track deadline subtracts the union of waits. Speed needs the wait of
// this request alone, including a slot or read that is still queued.
pub(super) struct Clock(Mutex<Timing>);

struct Timing {
    origin: Instant,
    awaiting_data: bool,
    paused: Option<Instant>,
    window: Window,
}

impl Timing {
    fn active(&self) -> Duration {
        if self.awaiting_data {
            return Duration::ZERO;
        }
        self.paused
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(self.origin)
    }
}

impl Clock {
    fn new(awaiting_data: bool) -> Self {
        Self(Mutex::new(Timing {
            awaiting_data,
            origin: Instant::now(),
            paused: None,
            window: Window::default(),
        }))
    }

    pub fn during_wait<T>(&self, operation: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        self.0.lock().unwrap().paused = Some(start);
        let value = operation();
        let mut clock = self.0.lock().unwrap();
        clock.origin += start.elapsed();
        clock.paused = None;
        value
    }

    fn received(&self, bytes: u64) {
        let mut clock = self.0.lock().unwrap();
        if clock.awaiting_data {
            clock.origin = Instant::now();
            clock.awaiting_data = false;
        }
        let active = clock.active();
        clock.window.record(active, bytes);
    }

    fn sample(&self, remaining: u64) -> Sample {
        let clock = self.0.lock().unwrap();
        clock.window.sample(clock.active(), remaining)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Primary,
    Replacement,
    Assist,
    Probe,
}

impl Role {
    fn parallel(self) -> bool {
        matches!(self, Self::Assist | Self::Probe)
    }
}

struct Task {
    id: usize,
    segment: usize,
    source: usize,
    start: u64,
    received: u64,
    role: Role,
    advanced: u64,
    clock: Arc<Clock>,
    stop: Arc<AtomicBool>,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

// Even a server closing after one byte each time must eventually lose its
// turn. Allow several times the ordinary idle budget for useful reconnects.
const MAX_REQUESTS_PER_ROUTE: u8 = 12;

// A speculative connection must start paying off within the minimum
// expected saving. Normal media idle rules apply once data starts arriving.
const HELPER_START: Duration = Duration::from_secs(3);

// A minute covers even a long bandwidth dip without repeatedly opening
// parallel connections. Ordinary retries are never gated by this timer.
const PROBE_BACKOFF: Duration = Duration::from_secs(60);
// Two silent routes cost six seconds. Reserve a final original-server try.
const MAX_SILENT_HELPERS: usize = 2;
// A 5 MiB piece making this much progress is not a rapid tiny-read loop.
const USEFUL_PROGRESS: u64 = 256 * 1024;

struct Piece {
    timed_out: Vec<usize>,
    assist_after: Instant,
    initial: Option<usize>,
    reconnected: bool,
    replacing: bool,
    next: u64,
    end: u64,
    handoffs: usize,
    // Consecutive failures for each route; progress buys a fresh idle budget.
    failures: Vec<usize>,
    requests: Vec<u8>,
    retry: Option<usize>,
    ready: Instant,
}

impl Piece {
    fn new(start: u64, end: u64, count: usize) -> Self {
        Self {
            timed_out: Vec::new(),
            assist_after: Instant::now(),
            next: start,
            end,
            handoffs: 0,
            initial: None,
            reconnected: false,
            replacing: false,
            failures: vec![0; count],
            requests: vec![0; count],
            retry: None,
            ready: Instant::now(),
        }
    }

    // Only committed bytes count: a racing helper may have read duplicates.
    fn defer_reuse(&mut self, source: usize, advanced: u64) {
        if advanced < USEFUL_PROGRESS
            && let Some(index) = self.requests[source].checked_sub(1)
        {
            self.ready =
                Instant::now() + SEGMENT_BACKOFF[(index as usize).min(SEGMENT_BACKOFF.len() - 1)];
        }
    }
}

enum Event {
    Bytes(usize, Vec<u8>),
    End(usize, Result<(), MultipartError>),
}

fn receive(
    client: &Client,
    source: &Source,
    range: (u64, u64),
    total: u64,
    idle: Option<Duration>,
    id: usize,
    tx: &mpsc::SyncSender<Event>,
) -> Result<(), MultipartError> {
    let (start, end) = range;
    let clock = client.clock.as_ref().expect("range clock");
    let mut response = range_response(
        client,
        &source.url,
        source.headers.clone(),
        start,
        end,
        total,
        source.candidate,
    )?;
    let mut left = end - start + 1;
    let mut buffer = vec![0; COPY_BUFFER_BYTES];
    while left > 0 {
        let limit = left.min(COPY_BUFFER_BYTES as u64) as usize;
        match response.read(&mut buffer[..limit]) {
            Ok(n) if n > 0 => {
                left -= n as u64;
                clock.received(n as u64);
                if response
                    .deliver(idle, || tx.send(Event::Bytes(id, buffer[..n].to_vec())))
                    .is_err()
                {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Err(MultipartError::Idle),
            _ => {
                return Err(failure(
                    source,
                    DownloadErrorKind::Network,
                    "HTTP range response interrupted",
                ));
            }
        }
    }
    Ok(())
}

fn failure(source: &Source, kind: DownloadErrorKind, message: &str) -> MultipartError {
    MultipartError::Download(DownloadError::new(kind, message).for_candidate(source.candidate))
}

fn notice(source: &Source, segment: usize, next: u64, why: &str) -> String {
    format!(
        "segment {} at byte {next}: {why}; candidate {} (mirror={})",
        segment + 1,
        source.candidate + 1,
        source.mirror
    )
}

struct Routes<'a> {
    sources: &'a [Source],
    bad: Vec<bool>,
    preferred: usize,
    departures: Vec<usize>,
    only_unsupported: bool,
}

impl<'a> Routes<'a> {
    fn new(sources: &'a [Source]) -> Self {
        Self {
            sources,
            bad: vec![false; sources.len()],
            preferred: 0,
            departures: vec![0; sources.len()],
            only_unsupported: true,
        }
    }

    // Count at most once per piece, and only after a successful switch.
    fn completed(&mut self, initial: usize, winner: usize) {
        if initial != winner && !self.bad[winner] {
            self.departures[initial] += 1;
            if initial == self.preferred && self.departures[initial] >= 2 {
                self.preferred = winner;
            }
        }
    }

    fn retry(
        &mut self,
        p: &mut Piece,
        task: &Task,
        error: MultipartError,
        running: Option<usize>,
        notes: &mut Vec<String>,
    ) -> Result<(), MultipartError> {
        let sources = self.sources;
        let segment = task.segment;
        let old = task.source;
        let idle = matches!(error, MultipartError::Idle);
        // The short speculative timeout says nothing about the viability
        // of this source for a normal 25-second request.
        if task.role.parallel() && idle && task.received == 0 {
            p.timed_out.push(old);
            if running.is_some() {
                return Ok(());
            }
            p.retry = Some(old);
            p.defer_reuse(old, 0);
            return Ok(());
        }
        let transient = idle
            || matches!(&error, MultipartError::Download(e) if e.kind == DownloadErrorKind::Network);
        let reason = match &error {
            MultipartError::Idle => "idle".to_owned(),
            MultipartError::RangeUnsupported => "range unsupported".to_owned(),
            MultipartError::Download(e) => e
                .http_status
                .map_or_else(|| format!("{:?}", e.kind), |s| format!("HTTP {s}")),
        };
        self.only_unsupported &= matches!(error, MultipartError::RangeUnsupported);
        if task.received == 0 {
            p.failures[old] += 1;
        }
        if !transient
            || (old != 0 && p.failures[old] >= 2)
            || p.failures[old] > SEGMENT_BACKOFF.len()
        {
            self.bad[old] = true;
        }
        let retry = p.failures[old].max(1);
        let other = self.alternative(old, p, false);
        if let Some(current) = running {
            // Never cancel a live response because a speculative one failed.
            if let Some(next) = self.helper(current, p) {
                p.defer_reuse(next, task.advanced);
            }
            return Ok(());
        }
        if idle && retry <= SEGMENT_BACKOFF.len() {
            notes.push(format!(
                "candidate {} (mirror={}) segment {} idle; retry {retry}/{}",
                sources[old].candidate + 1,
                sources[old].mirror,
                segment + 1,
                SEGMENT_BACKOFF.len()
            ));
        }
        if let Some(new) = other {
            notes.push(notice(
                &sources[new],
                segment,
                p.next,
                &format!("switch after {reason}"),
            ));
            p.retry = Some(new);
            p.defer_reuse(new, task.advanced);
            if self.bad[self.preferred] {
                self.preferred = new;
            }
        } else if !self.bad[old] && p.requests[old] < MAX_REQUESTS_PER_ROUTE {
            p.retry = Some(old);
            p.defer_reuse(old, task.advanced);
        } else {
            notes.push(notice(
                &sources[old],
                segment,
                p.next,
                &format!("ranges exhausted after {reason}"),
            ));
            return Err(match error {
                MultipartError::RangeUnsupported
                    if !self.only_unsupported || !self.bad.iter().all(|&bad| bad) =>
                {
                    failure(
                        &sources[old],
                        DownloadErrorKind::HttpStatus,
                        "no usable range source",
                    )
                }
                e => e,
            });
        }
        Ok(())
    }

    fn helper(&self, current: usize, piece: &Piece) -> Option<usize> {
        self.alternative(current, piece, true).or_else(|| {
            (!piece.reconnected
                && !self.bad[current]
                && piece.requests[current] < MAX_REQUESTS_PER_ROUTE)
                .then_some(current)
        })
    }

    fn alternative(&self, old: usize, piece: &Piece, parallel: bool) -> Option<usize> {
        (0..self.sources.len())
            .filter(|&i| i != old && !self.bad[i] && piece.requests[i] < MAX_REQUESTS_PER_ROUTE)
            .filter(|i| {
                !parallel
                    || (piece.timed_out.len() < MAX_SILENT_HELPERS && !piece.timed_out.contains(i))
            })
            .min_by_key(|&i| {
                (
                    piece.requests[i] != 0,
                    piece.failures[i],
                    self.sources[i].host == self.sources[old].host,
                    i != self.preferred,
                )
            })
    }
}

fn takeover(
    tasks: &[Task],
    pieces: &[Piece],
    routes: &Routes,
    rates: &[u64],
    idle: Duration,
    probe_after: Instant,
) -> Option<(usize, usize, Role)> {
    let mut eligible = Vec::new();
    let mut samples = Vec::new();
    for (id, t) in tasks.iter().enumerate() {
        let piece = &pieces[t.segment];
        if piece.next > piece.end || t.stop.load(Ordering::Acquire) {
            continue;
        }
        let target = routes.helper(t.source, piece).filter(|_| {
            piece.handoffs < MAX_HANDOFFS
                && piece.ready <= Instant::now()
                && piece.assist_after <= Instant::now()
                && tasks.iter().filter(|a| a.segment == t.segment).count() == 1
        });
        // Keep the other live rates as context even when those pieces
        // cannot themselves be taken over.
        eligible.push(target.map(|other| (id, other)));
        samples.push(t.clock.sample(if target.is_some() {
            piece.end - piece.next + 1
        } else {
            0
        }));
    }
    let index = slowest(&samples, rates, idle)?;
    let (id, source) = eligible[index]?;
    let role = if shared_drop(&samples) {
        if Instant::now() < probe_after || tasks.iter().any(|t| t.role == Role::Probe) {
            return None;
        }
        Role::Probe
    } else {
        Role::Assist
    };
    Some((id, source, role))
}

// Connections can leave the same dip a few reads apart. Keep the affected
// pieces on cooldown even when the first recovery ends the shared drop.
fn cool_down_probe(tasks: &[Task], pieces: &mut [Piece], after: Instant) {
    for task in tasks {
        if shared_drop(&[task.clock.sample(0)]) {
            pieces[task.segment].assist_after = after;
        }
    }
}

// Check even when all slots are occupied. The coordinator can stop a
// redundant reader without invalidating any bytes already committed.
fn assess_helpers(tasks: &mut [Task], pieces: &mut [Piece], probe_after: &mut Instant) {
    for i in 0..tasks.len() {
        let helper = &tasks[i];
        if !helper.role.parallel() || helper.received == 0 || helper.stop.load(Ordering::Acquire) {
            continue;
        }
        let Some(original) = tasks.iter().find(|other| {
            other.segment == helper.segment
                && other.id != helper.id
                && !other.stop.load(Ordering::Acquire)
        }) else {
            // The original ended. This reader now owns the remaining suffix.
            tasks[i].role = Role::Primary;
            continue;
        };
        match helper_faster(original.clock.sample(0), helper.clock.sample(0)) {
            Some(false) => {
                helper.stop.store(true, Ordering::Release);
                let after = Instant::now() + PROBE_BACKOFF;
                pieces[helper.segment].assist_after = after;
                if helper.role == Role::Probe {
                    *probe_after = after;
                    cool_down_probe(tasks, pieces, after);
                }
            }
            Some(true) => tasks[i].role = Role::Primary,
            None => {}
        }
    }
}

pub(super) fn run(
    client: &Client,
    sources: &[Source],
    segments: &[(u64, u64)],
    workers: usize,
    total: u64,
    path: &Path,
    progress: &mut TransferCallback<'_>,
) -> Result<u64, MultipartError> {
    let io = |_| {
        failure(
            &sources[0],
            DownloadErrorKind::Io,
            "failed to write multipart download",
        )
    };
    let mut file = OpenOptions::new().write(true).open(path).map_err(io)?;
    let mut pieces: Vec<_> = segments
        .iter()
        .map(|&(start, end)| Piece::new(start, end, sources.len()))
        .collect();
    let mut routes = Routes::new(sources);
    let mut rates = Vec::new();
    let mut downloaded = 0;
    let mut last = Instant::now();
    let mut notes = Vec::new();
    let mut probe_after = Instant::now();
    let result = thread::scope(|scope| {
        // Dropping tasks interrupts all outstanding socket waits. Drop the
        // bounded receiver before joining so a blocked producer also exits.
        let (tx, rx) = mpsc::sync_channel(workers);
        let mut tasks: Vec<Task> = Vec::new();
        let mut sequence = 0;
        let mut schedule = true;
        while downloaded < total {
            if client.cancelled() {
                return Err(failure(
                    &sources[0],
                    DownloadErrorKind::Cancelled,
                    "download cancelled",
                ));
            }
            if client.expired() {
                return Err(failure(
                    &sources[0],
                    DownloadErrorKind::Network,
                    "download deadline exceeded",
                ));
            }
            let tick = last.elapsed() >= PROGRESS_NOTIFY_INTERVAL;
            if tick || !notes.is_empty() {
                if tick {
                    last = Instant::now();
                }
                for note in notes.drain(..).map(Some).chain(tick.then_some(None)) {
                    if !progress(
                        DownloadProgress {
                            downloaded_bytes: downloaded,
                            total_bytes: Some(total),
                        },
                        note.as_deref(),
                    ) {
                        return Err(failure(
                            &sources[0],
                            DownloadErrorKind::Cancelled,
                            "download cancelled",
                        ));
                    }
                }
            }
            if tick {
                assess_helpers(&mut tasks, &mut pieces, &mut probe_after);
            }
            while (tick || schedule) && tasks.len() < workers {
                let available = pieces.iter().enumerate().find(|(i, p)| {
                    p.next <= p.end
                        && p.ready <= Instant::now()
                        && !tasks.iter().any(|t| t.segment == *i)
                });
                let (segment, source, role) = if let Some((i, p)) = available {
                    let source = p.retry.unwrap_or(routes.preferred);
                    let source =
                        if routes.bad[source] || p.requests[source] >= MAX_REQUESTS_PER_ROUTE {
                            routes.alternative(source, p, false).ok_or_else(|| {
                                failure(
                                    &sources[source],
                                    DownloadErrorKind::Network,
                                    "no usable range source",
                                )
                            })?
                        } else {
                            source
                        };
                    (
                        i,
                        source,
                        if p.replacing {
                            Role::Replacement
                        } else {
                            Role::Primary
                        },
                    )
                } else if tick
                    && let Some((id, other, role)) = takeover(
                        &tasks,
                        &pieces,
                        &routes,
                        &rates,
                        client.idle_timeout.unwrap_or(MEDIA_IDLE_TIMEOUT),
                        probe_after,
                    )
                {
                    let old = &tasks[id];
                    let i = old.segment;
                    let p = &mut pieces[i];
                    p.reconnected |= old.source == other;
                    notes.push(notice(
                        &sources[old.source],
                        i,
                        p.next,
                        "slow range handoff",
                    ));
                    notes.push(notice(
                        &sources[other],
                        i,
                        p.next,
                        "switch after slow range",
                    ));
                    if client
                        .pacing
                        .as_ref()
                        .is_some_and(|track| track.single_slot())
                    {
                        // Wait for End, including any queued bytes and the
                        // release of the response, before taking the slot.
                        p.retry = Some(other);
                        p.replacing = true;
                        old.stop.store(true, Ordering::Release);
                        break;
                    }
                    (i, other, role)
                } else {
                    break;
                };
                let p = &mut pieces[segment];
                // The initial main request can be rescued even if it stalls
                // at startup. Give retries, new routes and helpers their
                // full observation window *after* the first body bytes.
                let awaiting_data = p.initial.is_some() || source != 0;
                p.initial.get_or_insert(source);
                p.replacing = false;
                p.requests[source] += 1;
                p.retry = None;
                let (start, end) = (p.next, p.end);
                let stop = Arc::new(AtomicBool::new(false));
                let clock = Arc::new(Clock::new(awaiting_data));
                let mut worker = client.with_stop(stop.clone());
                worker.clock = Some(clock.clone());
                let idle = worker.idle_timeout;
                if role.parallel() {
                    worker.idle_timeout =
                        Some(idle.unwrap_or(MEDIA_IDLE_TIMEOUT).min(HELPER_START));
                }
                tasks.push(Task {
                    id: sequence,
                    segment,
                    source,
                    start,
                    received: 0,
                    role,
                    advanced: 0,
                    clock,
                    stop,
                });
                let tx = tx.clone();
                let id = sequence;
                sequence += 1;
                scope.spawn(move || {
                    let result = receive(
                        &worker,
                        &sources[source],
                        (start, end),
                        total,
                        idle,
                        id,
                        &tx,
                    );
                    let _ = tx.send(Event::End(id, result));
                });
            }
            schedule = false;
            let Ok(event) = rx.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            let id = match event {
                Event::Bytes(id, _) | Event::End(id, _) => id,
            };
            let index = tasks.iter().position(|t| t.id == id).expect("live range");
            let task = &mut tasks[index];
            let segment = task.segment;
            let p = &mut pieces[segment];
            match event {
                Event::Bytes(_, bytes) => {
                    let offset = task.start + task.received;
                    if task.role != Role::Primary && task.received == 0 {
                        p.handoffs += 1;
                    }
                    task.received += bytes.len() as u64;
                    // Both responses cover the same suffix. Never seek back
                    // over a committed byte, even if the other worker raced us.
                    let skip = (p.next - offset).min(bytes.len() as u64) as usize;
                    if skip == bytes.len() {
                        continue;
                    }
                    file.seek(SeekFrom::Start(p.next)).map_err(io)?;
                    file.write_all(&bytes[skip..]).map_err(io)?;
                    let added = (bytes.len() - skip) as u64;
                    task.advanced += added;
                    p.next += added;
                    downloaded += added;
                    p.failures[task.source] = 0;
                    if p.next > p.end {
                        routes.completed(p.initial.expect("started piece"), task.source);
                        if task.start == segments[segment].0 {
                            // Keep one recent wave of rates even on very large files.
                            if rates.len() == MAX_MULTIPART_WORKERS {
                                rates.remove(0);
                            }
                            rates.push(task.clock.sample(0).rate() as u64);
                        }
                        for t in tasks.iter().filter(|t| t.segment == segment) {
                            t.stop.store(true, Ordering::Release);
                        }
                    }
                }
                Event::End(_, result) => {
                    schedule = true;
                    let task = tasks.swap_remove(index);
                    if task.stop.load(Ordering::Acquire) || p.next > p.end {
                        continue;
                    }
                    let Err(error) = result else { continue };
                    // A 200 response disqualifies just this route. Only an
                    // untouched file with exclusively unsupported routes can
                    // restart as a single stream.
                    routes.only_unsupported &= downloaded == 0;
                    let running = tasks
                        .iter()
                        .find(|t| t.segment == segment && !t.stop.load(Ordering::Acquire))
                        .map(|t| t.source);
                    routes.retry(p, &task, error, running, &mut notes)?;
                }
            }
        }
        Ok(downloaded)
    });
    // The last Bytes or End may finish the loop before the next progress tick.
    for note in notes {
        if !progress(
            DownloadProgress {
                downloaded_bytes: downloaded,
                total_bytes: Some(total),
            },
            Some(&note),
        ) {
            return Err(failure(
                &sources[0],
                DownloadErrorKind::Cancelled,
                "download cancelled",
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_downloader::tests::{candidate, request};

    fn pair() -> [Source; 2] {
        [0, 1].map(|candidate| Source {
            url: String::new(),
            headers: HeaderMap::new(),
            candidate,
            mirror: false,
            host: String::new(),
        })
    }

    fn primary(segment: usize) -> Task {
        Task {
            id: segment,
            segment,
            source: 0,
            start: 0,
            received: 1024,
            role: Role::Primary,
            advanced: 1024,
            clock: Arc::new(Clock::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    fn shared_dip_with_probe() -> [Task; 3] {
        let mut tasks = [primary(0), primary(1), primary(0)];
        tasks[2].role = Role::Probe;
        tasks[2].id = 2;
        tasks[2].source = 1;
        for t in &tasks {
            let mut clock = t.clock.0.lock().unwrap();
            // Freeze ten seconds of active reads with a slow last window.
            clock.paused = Some(clock.origin + Duration::from_secs(10));
            clock.window.record(Duration::from_secs(7), 7_000_000);
            clock.window.record(Duration::from_secs(10), 60_000);
        }
        tasks
    }

    fn dip_pieces() -> [Piece; 2] {
        [
            Piece::new(0, 5_000_000, 2),
            Piece::new(5_000_001, 10_000_000, 2),
        ]
    }

    fn selected_probe(tasks: &[Task], pieces: &[Piece], after: Instant) -> Option<usize> {
        let sources = pair();
        let routes = Routes::new(&sources);
        takeover(
            tasks,
            pieces,
            &routes,
            &[1_000_000],
            MEDIA_IDLE_TIMEOUT,
            after,
        )
        .map(|(index, _, _)| index)
    }

    #[test]
    fn shared_probe_excludes_a_second_in_flight_probe() {
        let tasks = shared_dip_with_probe();
        let pieces = dip_pieces();
        let now = Instant::now();
        assert!(selected_probe(&tasks, &pieces, now).is_none());
        assert!(selected_probe(&tasks[..2], &pieces, now).is_some());
    }

    #[test]
    fn shared_probe_cooldown_covers_new_pieces() {
        let mut tasks = shared_dip_with_probe();
        let mut after = Instant::now();
        assess_helpers(&mut tasks, &mut dip_pieces(), &mut after);
        // No outstanding probe or per-piece delay in this new wave.
        let fresh = dip_pieces();
        assert!(selected_probe(&tasks[..2], &fresh, after).is_none());
        assert!(selected_probe(&tasks[..2], &fresh, Instant::now()).is_some());
    }

    #[test]
    fn staggered_recovery_does_not_bypass_a_failed_probe_cooldown() {
        let mut pieces = dip_pieces();
        let mut tasks = shared_dip_with_probe();
        let mut after = Instant::now();
        assess_helpers(&mut tasks, &mut pieces, &mut after);
        assert!(tasks[2].stop.load(Ordering::Acquire));
        tasks[0]
            .clock
            .0
            .lock()
            .unwrap()
            .window
            .record(Duration::from_secs(10), 3_000_000);
        assert!(selected_probe(&tasks[..2], &pieces, after).is_none());
        pieces[1].assist_after = Instant::now();
        assert_eq!(selected_probe(&tasks[..2], &pieces, after), Some(1));
    }

    #[test]
    fn tiny_cuts_keep_the_delay_and_exhaust_the_request_budget() {
        let sources = pair();
        let mut routes = Routes::new(&sources[..1]);
        let mut piece = Piece::new(0, 1_000_000, 1);
        for attempt in 1..=MAX_REQUESTS_PER_ROUTE {
            piece.requests[0] = attempt;
            piece.next += 1024;
            let now = Instant::now();
            let cut = failure(&sources[0], DownloadErrorKind::Network, "cut");
            let result = routes.retry(&mut piece, &primary(0), cut, None, &mut Vec::new());
            assert_eq!(result.is_err(), attempt == MAX_REQUESTS_PER_ROUTE);
            if result.is_ok() {
                assert!(piece.ready >= now + SEGMENT_BACKOFF[usize::from(attempt > 1)]);
            }
        }
    }

    #[test]
    fn speculative_timeouts_never_poison_a_normal_retry() {
        let sources = pair();
        let mut routes = Routes::new(&sources);
        for _ in 0..2 {
            let mut piece = Piece::new(0, 8191, 2);
            let mut task = primary(0);
            task.role = Role::Probe;
            task.source = 1;
            task.received = 0;
            task.advanced = 0;
            assert!(
                routes
                    .retry(
                        &mut piece,
                        &task,
                        MultipartError::Idle,
                        Some(0),
                        &mut Vec::new()
                    )
                    .is_ok()
            );
            assert_eq!(piece.failures[1], 0);
            assert_eq!(routes.helper(0, &piece), Some(0));
            assert_eq!(routes.alternative(0, &piece, false), Some(1));
        }
    }

    #[test]
    fn switching_one_piece_does_not_redirect_the_next_piece() {
        let sources = pair();
        let mut routes = Routes::new(&sources);
        for segment in 0..2 {
            let mut piece = Piece::new(1024, 2047, 2);
            piece.requests[0] = 1;
            let task = primary(segment);
            let cut = failure(&sources[0], DownloadErrorKind::Network, "cut");
            assert!(
                routes
                    .retry(&mut piece, &task, cut, None, &mut Vec::new())
                    .is_ok()
            );
            assert_eq!(piece.retry, Some(1));
            assert_eq!(routes.preferred, 0);
            routes.completed(0, 1);
            assert_eq!(routes.preferred, segment);
        }
    }

    #[test]
    fn mirror_variants_inherit_the_stream_and_duplicate_mirrors_collapse() {
        let input = request(
            PathBuf::new(),
            vec![
                candidate("https://a.bilivideo.com/track".into()),
                candidate("https://b.bilivideo.com/track".into()),
                candidate("https://c.bilivideo.com/different".into()),
            ],
        );
        let group = Group {
            request: &input,
            groups: &[5, 5, 6],
            id: 5,
            mode: Mode::Pending,
        };
        let sources = group.sources(0, true).unwrap();
        assert_eq!(sources.len(), 3);
        assert!(sources[0].mirror);
        assert_eq!(sources[0].host, BILIBILI_UPOS_MIRROR_HOST);
        assert_eq!(sources[1].host, "a.bilivideo.com");
        assert_eq!(sources[2].host, "b.bilivideo.com");
        assert_eq!(sources[2].candidate, 1);
    }
}
