// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::super::{ApiError, with_app};
use super::{Library, Reason, cover::Store, library::Write, scan};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

enum Event {
    Checkpoint,
    Reading,
    Batch(scan::Batch),
    Finished(Result<(), Reason>),
}

type Output = std::sync::mpsc::SyncSender<Event>;
type Permission = std::sync::mpsc::Receiver<()>;

// Count batches across single-file grants too. A foreground pause saves
// immediately, even during the first observation or settling interval.
pub(super) struct Checkpoints {
    batches: Cell<usize>,
    last: Cell<Instant>,
    interval: Cell<Duration>,
    batch_floor: Cell<Duration>,
}

impl Checkpoints {
    pub(super) fn new() -> Self {
        Self {
            batches: Cell::new(0),
            last: Cell::new(Instant::now()),
            interval: Cell::new(Duration::from_secs(30)),
            batch_floor: Cell::new(Duration::ZERO),
        }
    }

    pub(super) fn accepted(&self) {
        self.batches.set(self.batches.get() + 1);
    }

    pub(super) fn due(&self) -> bool {
        self.due_at(Instant::now())
    }

    fn due_at(&self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last.get());
        self.batches.get() != 0
            && (elapsed >= self.interval.get()
                || self.batches.get() >= 512 && elapsed >= self.batch_floor.get())
    }

    // Only dirty indexes are rewritten. Pace a large library by size and
    // cap the cost of repeated saves, including on the fast batch path.
    fn saved_write(&self, rows: usize, cost: Duration) {
        let cap = Duration::from_secs(180);
        let by_size = Duration::from_secs(30 + 10 * (rows / 2_000) as u64);
        let floor = cost.saturating_mul(20).min(cap);
        self.interval.set(by_size.clamp(floor, cap));
        self.batch_floor.set(floor);
        self.saved();
    }

    pub(super) fn saved(&self) {
        self.batches.set(0);
        self.last.set(Instant::now());
    }
}

/// The caller holds the library writer until the in-memory view is updated.
/// Cancellation can interrupt a reader but cannot retire an accepted batch.
pub(super) fn save(dir: &Path, writer: &Arc<Mutex<()>>, write: Write) -> Result<(), Reason> {
    if let Some(saved) = write.save(dir)? {
        with_app(|app| {
            let library = app.local_library()?;
            if !Arc::ptr_eq(writer, &library.writer) {
                return Err(Reason::SourceChanged.into());
            }
            library.commit_write(saved);
            Ok(())
        })
        .map_err(|_| Reason::SourceChanged)?;
    }
    Ok(())
}

fn checkpoint(
    dir: &Path,
    writer: &Arc<Mutex<()>>,
    finished: Option<&scan::Work>,
    progress: &Checkpoints,
) -> Result<(), Reason> {
    let _guard = writer.lock().map_err(|_| Reason::BackendFailure)?;
    let write = with_app(|app| {
        let library = app.local_library()?;
        if !Arc::ptr_eq(writer, &library.writer) {
            return Err(Reason::SourceChanged.into());
        }
        Ok(match finished {
            Some(work) => library.scan_write(work)?,
            None => library.checkpoint(),
        })
    })
    .map_err(|_| Reason::SourceChanged)?;
    if let Some(write) = write {
        let rows = write.rows_to_save();
        let start = Instant::now();
        save(dir, writer, write)?;
        progress.saved_write(rows, start.elapsed());
    } else if finished.is_none() {
        progress.saved();
    }
    Ok(())
}

// Also yield during cast setup/recovery, before the receiver owns playback,
// and while the system has a phone Host in the background.
fn busy(app: &mut crate::app_state::AppState) -> bool {
    app.local_scan_busy() || app.native().cast.busy() || !super::source::foreground()
}

static READS: super::readers::Budget = super::readers::Budget::new();

/// The detached reader has no AppState callback or data directory. Only
/// this coordinator can accept a batch. Dropping the receiver is final.
fn read(
    work: &scan::Work,
    stop: &AtomicBool,
    timeout: Duration,
    now: impl Fn() -> Instant,
    run: impl FnOnce(scan::Work, Output, Permission) + Send + 'static,
    mut checkpoint: impl FnMut() -> Result<bool, Reason>,
    mut publish: impl FnMut(scan::Batch) -> Result<(), Reason>,
) -> Result<(), Reason> {
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};
    let (output, events) = sync_channel(1);
    let (resume, permission) = sync_channel(1);
    let mut input = work.clone();
    let reader = READS.spawn("local-video-read", move |cancel| {
        // Lower the scan threads, but leave interactive selection and
        // save checks on the shared reader API at ordinary priority.
        super::desktop::lower_priority();
        input.cancel = cancel;
        run(input, output, permission);
    })?;
    let mut idle = Duration::ZERO;
    let interrupted = || stop.load(Ordering::Acquire) || work.cancel.load(Ordering::Acquire);
    let outcome = loop {
        if interrupted() {
            break Err(Reason::SourceChanged);
        }
        // Charge only time waiting for the reader. A synchronous save in
        // checkpoint() can itself outlast the whole source timeout.
        let start = now();
        let event = events.recv_timeout(Duration::from_millis(50));
        idle += now().saturating_duration_since(start);
        if interrupted() {
            break Err(Reason::SourceChanged);
        }
        // Poll while in libav, not just between files. Time deliberately
        // spent yielding to foreground work isn't a disk timeout.
        match checkpoint() {
            Err(error) => break Err(error),
            Ok(true) => idle = Duration::ZERO,
            Ok(false) => {}
        }
        match event {
            Ok(Event::Reading) => {}
            Ok(Event::Checkpoint) => {
                work.resume_after_checkpoint();
                if resume.send(()).is_err() {
                    break Err(Reason::SourceChanged);
                }
            }
            Ok(Event::Batch(batch)) => {
                if let Err(error) = publish(batch) {
                    break Err(error);
                }
            }
            Ok(Event::Finished(result)) => break result,
            Err(RecvTimeoutError::Timeout) if idle < timeout => continue,
            Err(RecvTimeoutError::Timeout) => break Err(Reason::ReadTimeout),
            Err(RecvTimeoutError::Disconnected) => break Err(Reason::BackendFailure),
        }
        idle = Duration::ZERO;
    };
    drop(events);
    drop(resume);
    drop(reader);
    work.interrupt.store(true, Ordering::Release);
    outcome
}

fn scan_source(
    work: scan::Work,
    output: Output,
    permission: Permission,
    factory: impl Fn(super::probe::Activity) -> Box<dyn super::probe::Probe> + Send + Sync + 'static,
    stability: Duration,
    limits: scan::Limits,
) {
    let mut last = None;
    let events = output.clone();
    let adapter = factory(super::probe::Activity::default());
    let reads = scan::FileReads::new(
        factory,
        move || {
            let _ = events.try_send(Event::Reading);
        },
        limits,
    );
    let outcome = scan::run_with(
        &work,
        &*adapter,
        reads,
        stability,
        || {
            if work.cancel.load(Ordering::Acquire) {
                return Err(Reason::SourceChanged);
            }
            if work.interrupt.load(Ordering::Acquire)
                || last.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(40))
            {
                output
                    .send(Event::Checkpoint)
                    .map_err(|_| Reason::SourceChanged)?;
                permission.recv().map_err(|_| Reason::SourceChanged)?;
                last = Some(Instant::now());
            }
            Ok(())
        },
        |batch| {
            batch.prepare(&work.grant);
            output
                .send(Event::Batch(batch))
                .map_err(|_| Reason::SourceChanged)
        },
    );
    let _ = output.send(Event::Finished(outcome));
}

pub(super) fn ensure(
    library: &mut Library,
    dir: PathBuf,
    stop: Arc<AtomicBool>,
) -> Result<(), Reason> {
    ensure_with(library, dir, stop, |work, output, permission| {
        scan_source(
            work,
            output,
            permission,
            |progress| Box::new(super::probe::watched(progress)),
            scan::STABILITY,
            scan::Limits::default(),
        );
    })
}

#[cfg(test)]
pub(super) fn ensure_for_test(
    library: &mut Library,
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    adapter: impl super::probe::Probe + Clone + Send + Sync + 'static,
) -> Result<(), Reason> {
    ensure_with(library, dir, stop, move |work, output, permission| {
        scan_source(
            work,
            output,
            permission,
            move |_| Box::new(adapter.clone()),
            Duration::ZERO,
            scan::Limits::default(),
        );
    })
}

fn ensure_with(
    library: &mut Library,
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    source: impl FnOnce(scan::Work, Output, Permission) + Clone + Send + 'static,
) -> Result<(), Reason> {
    if library.running {
        return Ok(());
    }
    let repair = library
        .repair
        .then(|| (library.writer.clone(), library.registry.clone()));
    thread::Builder::new()
        .name("local-video-scan".into())
        .spawn(move || {
            super::desktop::lower_priority();
            if let Some((writer, registry)) = repair
                && let Ok(_guard) = writer.lock()
                && !stop.load(Ordering::Acquire)
            {
                // No external grants opened and no AppState lock held. If
                // storage is read-only the previous generation remains usable.
                let _ = super::storage::repair(&dir, &registry);
            }
            let mut covers = Store::open(&dir);
            let collect = |covers: &mut Store| {
                let mut deferred = false;
                if let Ok(Some(indexes)) = with_app(|app| {
                    let library = app.local_library()?;
                    covers.protect(library);
                    // A quarantined index can still account for files that
                    // are missing from this in-memory view.
                    if library.incomplete {
                        return Ok(None);
                    }
                    Ok(Some(library.cover_indexes()))
                }) {
                    let mut last = None;
                    covers.collect(indexes, || {
                        if stop.load(Ordering::Acquire) {
                            return true;
                        }
                        if last.is_some_and(|t: Instant| t.elapsed() < Duration::from_millis(40)) {
                            return false;
                        }
                        last = Some(Instant::now());
                        deferred = with_app(|app| Ok(busy(app))).unwrap_or(true);
                        deferred
                    });
                }
                deferred
            };
            collect(&mut covers);
            let mut collected = None;
            let progress = Checkpoints::new();
            while !stop.load(Ordering::Acquire) {
                let begun = super::source::departures();
                let away = !super::source::foreground();
                let Ok(Some((work, writer, sweep))) = with_app(|app| {
                    if stop.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    let active = busy(app);
                    let library = app.local_library()?;
                    if active {
                        library.foreground_at(Instant::now());
                    }
                    if away && library.rest() {
                        return Ok(Some((None, library.writer.clone(), false)));
                    }
                    let work = library.next();
                    // Keep ownership through the final sweep. A new job or
                    // revocation can arrive while the lock is released.
                    let sweep =
                        work.is_none() && !library.running && collected != Some(library.access);
                    if sweep {
                        library.running = true;
                        collected = Some(library.access);
                    }
                    Ok((work.is_some() || library.running)
                        .then(|| (work, library.writer.clone(), sweep)))
                }) else {
                    break;
                };
                if sweep {
                    if collect(&mut covers) {
                        // Revocation of the last grant leaves no future scan
                        // to finish this work. Wait without a directory handle
                        // or writer lock, then take a fresh snapshot.
                        collected = None;
                        while !stop.load(Ordering::Acquire)
                            && with_app(|app| Ok(app.local_video.is_some() && busy(app)))
                                .unwrap_or(false)
                        {
                            thread::sleep(Duration::from_millis(125));
                        }
                    }
                    continue;
                }
                let Some(mut work) = work else {
                    // A delayed writing retry must not hold the queue or a
                    // reader slot, nor postpone a new user request.
                    thread::sleep(Duration::from_millis(125));
                    continue;
                };
                collected = None;
                let left = Cell::new(false);
                let ready = |work: &scan::Work| {
                    let mut paused = false;
                    loop {
                        if stop.load(Ordering::Acquire) || work.cancel.load(Ordering::Acquire) {
                            return Err(Reason::SourceChanged);
                        }
                        if super::source::departures() != begun {
                            // End the reader and its calls into the system
                            // now. Its late results have no receiver.
                            left.set(true);
                            return Err(Reason::SourceChanged);
                        }
                        let busy = with_app(|app| {
                            let busy = busy(app);
                            app.local_library()?.paused(work, busy)?;
                            Ok(busy)
                        })
                        .map_err(|_| Reason::SourceChanged)?;
                        if busy {
                            work.pause_for_foreground();
                        }
                        if (busy && !paused) || progress.due() {
                            checkpoint(&dir, &writer, None, &progress)?;
                        }
                        if !busy {
                            break;
                        }
                        paused = true;
                        thread::sleep(Duration::from_millis(125));
                    }
                    Ok(paused)
                };
                let prepared = covers.prepare(&mut work, |w| ready(w).map(|_| ()));
                let mut outcome = prepared.and_then(|()| {
                    read(
                        &work,
                        &stop,
                        Duration::from_secs(30),
                        Instant::now,
                        source.clone(),
                        || ready(&work),
                        |mut batch| {
                            if stop.load(Ordering::Acquire) || work.cancel.load(Ordering::Acquire) {
                                return Err(Reason::SourceChanged);
                            }
                            let _writer = writer.lock().map_err(|_| Reason::BackendFailure)?;
                            // Revocation also takes the writer. Recheck after
                            // acquiring it before touching any derived files.
                            if stop.load(Ordering::Acquire) || work.cancel.load(Ordering::Acquire) {
                                return Err(Reason::SourceChanged);
                            }
                            covers.stage(&work, &mut batch);
                            with_app(|app| {
                                if stop.load(Ordering::Acquire) {
                                    return Err(Reason::SourceChanged.into());
                                }
                                app.local_library()?.merge(&work, batch)?;
                                if app.local_library()?.scan_changed(Instant::now(), false) {
                                    app.native().revision += 1;
                                }
                                progress.accepted();
                                Ok(())
                            })
                            .map_err(|_| Reason::SourceChanged)
                        },
                    )
                });
                if stop.load(Ordering::Acquire) {
                    break;
                }
                if work.cancel.load(Ordering::Acquire) {
                    continue;
                }
                if left.get() {
                    let _ = checkpoint(&dir, &writer, None, &progress);
                    let waits =
                        with_app(|app| Ok(app.local_library()?.postpone(&work, Instant::now())?));
                    if waits.unwrap_or(true) {
                        continue;
                    }
                    outcome = Ok(());
                }
                let saved = checkpoint(&dir, &writer, Some(&work), &progress);
                let _: Result<(), ApiError> = with_app(|app| {
                    if stop.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    let library = app.local_library()?;
                    library.finish(&work, saved.and(outcome))?;
                    library.scan_changed(Instant::now(), true);
                    app.native().revision += 1;
                    Ok(())
                });
            }
        })
        .map_err(|_| Reason::BackendFailure)?;
    library.running = true;
    library.repair = false;
    Ok(())
}

pub(super) fn close(dir: &Path) {
    let Ok(Some(writer)) = with_app(|app| Ok(app.local_video.as_ref().map(|l| l.writer.clone())))
    else {
        return;
    };
    // Host stop is already set. Never wait for the source reader or publish
    // concurrently with a stuck writer. Only save accepted in-memory rows.
    let until = Instant::now() + Duration::from_secs(2);
    let guard = loop {
        match writer.try_lock() {
            Ok(guard) => break Some(guard),
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() < until => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break None,
        }
    };
    let Ok(Some(library)) = with_app(|app| Ok(app.local_video.take())) else {
        return;
    };
    let pending = library.checkpoint();
    drop(library);
    if guard.is_some()
        && let Some(write) = pending
    {
        let _ = write.save(dir);
    }
}

#[cfg(test)]
mod host_tests;

#[cfg(test)]
mod tests {
    use super::super::{
        desktop::{Grant, Kind, NativePath},
        id,
    };
    use super::*;
    use std::{fs, io::Read, sync::mpsc};

    #[test]
    fn checkpoints_are_due_on_either_limit_and_idle_ticks_do_not_write() {
        let progress = Checkpoints::new();
        progress.last.set(Instant::now() - Duration::from_secs(31));
        assert!(!progress.due());
        progress.accepted();
        assert!(progress.due());
        progress.saved();
        for _ in 0..511 {
            progress.accepted();
        }
        assert!(!progress.due());
        progress.accepted();
        assert!(progress.due());
        progress.saved();
        assert!(!progress.due());
    }

    #[test]
    fn large_and_slow_indexes_back_off_without_delaying_the_next_small_save() {
        let progress = Checkpoints::new();
        progress.saved_write(20_000, Duration::from_secs(1));
        progress.accepted();
        let start = progress.last.get();
        assert!(!progress.due_at(start + Duration::from_secs(129)));
        assert!(progress.due_at(start + Duration::from_secs(130)));

        progress.saved_write(10, Duration::from_secs(4));
        for _ in 0..512 {
            progress.accepted();
        }
        let start = progress.last.get();
        assert!(!progress.due_at(start + Duration::from_secs(79)));
        assert!(progress.due_at(start + Duration::from_secs(80)));

        progress.saved_write(20_000, Duration::from_secs(45));
        progress.accepted();
        let start = progress.last.get();
        assert!(!progress.due_at(start + Duration::from_secs(179)));
        assert!(progress.due_at(start + Duration::from_secs(180)));
        progress.saved_write(100, Duration::from_millis(10));
        progress.accepted();
        assert!(progress.due_at(progress.last.get() + Duration::from_secs(30)));
    }

    fn source(grant: Arc<Grant>) -> scan::Work {
        scan::Work {
            root_id: id().unwrap(),
            recheck: None,
            resume: None,
            #[cfg(target_os = "linux")]
            reselected: false,
            grant,
            previous: Arc::default(),
            others: vec![],
            cancel: Arc::default(),
            interrupt: Arc::default(),
            pause_started: Arc::default(),
            visible: Arc::default(),
            stored: Arc::default(),
            failed_covers: Arc::default(),
            skip_covers: Arc::default(),
            defer_upgrades: false,
        }
    }

    #[test]
    fn a_long_save_during_a_quiet_poll_does_not_time_out_the_source() {
        let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(id().unwrap());
        fs::create_dir(&dir).unwrap();
        let work = source(Arc::new(
            Grant::trial(Kind::Tree, NativePath(dir.clone())).unwrap(),
        ));
        let (release, ready) = mpsc::channel();
        let clock = Cell::new(Instant::now());
        let mut saved = false;
        read(
            &work,
            &AtomicBool::new(false),
            Duration::from_secs(30),
            || clock.get(),
            move |_, tx, _| {
                ready.recv_timeout(Duration::from_secs(5)).unwrap();
                tx.send(Event::Finished(Ok(()))).unwrap();
            },
            || {
                if !saved {
                    saved = true;
                    clock.set(clock.get() + Duration::from_secs(45));
                    release.send(()).unwrap();
                }
                Ok(false)
            },
            |_| panic!("unexpected batch"),
        )
        .unwrap();
        assert!(saved);
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn stalled_reads_have_no_commit_path_after_timeout_shutdown_or_cancellation() {
        let _owned = crate::app_state::native_session::GLOBAL_APP_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("video-read-{}", id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("original.mp4");
        fs::write(&path, b"original").unwrap();
        let grant = Arc::new(Grant::trial(Kind::Tree, NativePath(dir.clone())).unwrap());
        for cause in ["timeout", "shutdown", "cancel"] {
            // Sending the rejected reply is earlier than giving back the
            // permit. Do not charge the next case for that scheduling gap.
            let deadline = Instant::now() + Duration::from_secs(10);
            while READS.active() != 0 {
                assert!(
                    Instant::now() < deadline,
                    "enumerator still holds its permit"
                );
                thread::sleep(Duration::from_millis(5));
            }
            let stop = Arc::<AtomicBool>::default();
            let work = source(grant.clone());
            let (release, blocked) = mpsc::channel();
            let (finished, late) = mpsc::channel();
            let stop_reader = stop.clone();
            let cancel = work.cancel.clone();
            let entered = Arc::<std::sync::OnceLock<Instant>>::default();
            let reading = entered.clone();
            let clock = Cell::new(Instant::now());
            let timeout = Duration::from_secs(30);
            let result = read(
                &work,
                &stop,
                timeout,
                || {
                    // Advance only after opening the real file, and only
                    // for the timeout case. The other two need their signal.
                    if cause == "timeout" && entered.get().is_some() {
                        clock.set(clock.get() + timeout);
                    }
                    clock.get()
                },
                move |input, tx, _| {
                    let mut original = None;
                    let outcome = input.grant.enumerate(
                        || Ok(()),
                        |candidate| {
                            original = Some(input.grant.open(&candidate.locator)?);
                            super::super::readers::stalled_source(|| {
                                reading.set(Instant::now()).unwrap();
                                match cause {
                                    "shutdown" => stop_reader.store(true, Ordering::Release),
                                    "cancel" => cancel.store(true, Ordering::Release),
                                    _ => {}
                                }
                                blocked.recv_timeout(Duration::from_secs(10)).unwrap();
                            });
                            // No further source operation after retirement.
                            Err(Reason::SourceChanged)
                        },
                    );
                    assert_eq!(outcome, Err(Reason::SourceChanged));
                    finished
                        .send((
                            input.cancel.load(Ordering::Acquire),
                            tx.send(Event::Batch(scan::Batch::default())).is_err(),
                            original.unwrap(),
                        ))
                        .unwrap();
                },
                || {
                    assert!(Instant::now() < deadline, "enumerator did not stall");
                    Ok(false)
                },
                |_| panic!("late batch published"),
            );
            assert_eq!(
                result,
                Err(if cause == "timeout" {
                    Reason::ReadTimeout
                } else {
                    Reason::SourceChanged
                })
            );
            assert!(entered.get().unwrap().elapsed() < Duration::from_secs(2));
            release.send(()).unwrap();
            let (cancelled, rejected, mut original) =
                late.recv_timeout(Duration::from_secs(4)).unwrap();
            assert!(cancelled && rejected);
            let mut data = vec![];
            original.read_to_end(&mut data).unwrap();
            assert_eq!(data, b"original");
        }
        assert_eq!(fs::read(&path).unwrap(), b"original");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
