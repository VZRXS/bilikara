// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The Host's state as the generator sees it, and the generator's own
//! transitions on their way to the Host.
//!
//! AppState stays the only authority. A commit holds its lock until the
//! checkpoint is on disk, which can take seconds, while the receiver plays
//! only what was sent ahead. The generator therefore never waits for that
//! lock: it works from the last copy it could read, and one thread of the show
//! commits what happened, in order, after checking again under the lock that
//! it still applies. Whether the show may send at all does not depend on a
//! copy: `Authority` is read without the lock.
use super::*;
use crate::app_state::{
    AppState,
    native_session::{NativeCastQueue, OutputAudioFacts},
};
use media::{Leases, Returned};
use std::cell::{Cell, RefCell};
use std::sync::Condvar;
use std::sync::atomic::AtomicU8;

/// The songs after the next one that the card may list; it shows those that fit.
pub(super) const LISTED: usize = 8;
/// How old a copy may get while nothing announced a change.
const REFRESH: Duration = Duration::from_millis(250);
/// One song starts, ends and is followed by the next.
const MAX_COMMITS: usize = 3;

// ---- authority ------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Standing {
    Sending,
    /// The output is off or the room is held. The worker ends the show, or
    /// the hold turns out to be transient; nothing is sent meanwhile.
    Held,
    /// Cancelled, replaced or shut down. Final.
    Retired,
}

/// What a show may do now, readable while the state lock is busy.
#[derive(Default)]
pub(crate) struct Authority {
    standing: AtomicU8,
    /// Changes with the current song's program and cached files.
    media: AtomicU64,
}
impl Authority {
    pub(super) fn retired(&self) -> bool {
        self.standing.load(Ordering::Acquire) == Standing::Retired as u8
    }
    pub(super) fn held(&self) -> bool {
        self.standing.load(Ordering::Acquire) == Standing::Held as u8
    }
    fn media(&self) -> u64 {
        self.media.load(Ordering::Acquire)
    }
}

/// AppState's end of `Authority`, updated after every action on the state.
/// Dropping it (a new show, a new state, shutdown) retires the show.
pub(crate) struct Lease {
    pub(crate) identity: (u64, u64),
    authority: Arc<Authority>,
    media: (u64, Option<(String, String, bool)>),
}
impl Lease {
    pub(crate) fn publish(
        &mut self,
        standing: Standing,
        program: u64,
        current: Option<&PlaylistItem>,
    ) {
        let same = self.media.0 == program
            && match (&self.media.1, current) {
                (Some((incarnation, artifact, ready)), Some(item)) => {
                    *incarnation == item.item_incarnation_id
                        && *artifact == item.artifact_set_id
                        && *ready == (item.cache_status == "ready")
                }
                (None, None) => true,
                _ => false,
            };
        if !same {
            self.media = (
                program,
                current.map(|item| {
                    (
                        item.item_incarnation_id.clone(),
                        item.artifact_set_id.clone(),
                        item.cache_status == "ready",
                    )
                }),
            );
            self.authority.media.fetch_add(1, Ordering::AcqRel);
        }
        if !self.authority.retired() {
            self.authority
                .standing
                .store(standing as u8, Ordering::Release);
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.authority
            .standing
            .store(Standing::Retired as u8, Ordering::Release);
    }
}

// ---- the copy -------------------------------------------------------------

/// One consistent copy of what the generator decides from.
pub(in crate::native_host::cast_session) struct View {
    /// Orders copies; taken under the state lock.
    seq: u64,
    /// The `Shared::version` this copy covers.
    pub version: u64,
    /// The `Authority::media` this copy describes.
    media: u64,
    pub program: u64,
    pub current: Option<PlaylistItem>,
    pub queue: NativeCastQueue,
    pub paused: bool,
    pub position: f64,
    audio: Option<(OutputAudioFacts, OffsetMode)>,
    /// Readers of the current song's cached files, or why there are none.
    leases: Option<Result<Arc<Leases>, (u16, String, String)>>,
    /// The same for the song after it, whose first picture stands behind its
    /// announcement.
    next_leases: Option<Arc<Leases>>,
    /// Only the Host can play that song.
    pub next_host_only: bool,
    /// Where phones on this network open the Remote.
    pub address: Option<String>,
}
impl View {
    /// The cached files of the current song. They stay on disk with the lease.
    pub fn leases(&self) -> Result<Arc<Leases>, ApiError> {
        match &self.leases {
            Some(Ok(leases)) => Ok(leases.clone()),
            Some(Err((status, code, message))) => Err(ApiError::new(*status, code, message)),
            None => Err(ApiError::new(
                409,
                "cast_media_unavailable",
                "Cache unavailable",
            )),
        }
    }
    /// Only the Host can play the current song.
    pub fn host_only(&self) -> bool {
        matches!(&self.leases, Some(Err((_, code, _))) if code == media::LOCAL_ONLY)
    }
    /// The cached files of the current song or of the one after it.
    pub fn leases_of(&self, item: &PlaylistItem) -> Result<Arc<Leases>, ApiError> {
        match &self.next_leases {
            Some(leases) if leases.cover(item) => Ok(leases.clone()),
            _ => self.leases(),
        }
    }
    pub fn control(
        &self,
        input: &media::Inputs,
        item: &PlaylistItem,
    ) -> Result<Option<Control>, ApiError> {
        match &self.audio {
            Some((facts, mode)) => super::super::l1::control_of(facts, *mode, input, item),
            None => Ok(None),
        }
    }
}

// ---- transitions ----------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Commit {
    /// The first playable picture of this song was accepted.
    Started {
        item: String,
    },
    Finished,
    Advance,
}

/// Whether the Host knows that a program started.
enum Started {
    No,
    Asked(u64),
    Yes(u64),
    Failed(u64, ApiError),
}

struct Desk {
    /// Each with the program it was decided for.
    commits: VecDeque<(u64, Commit)>,
    /// The one being committed.
    busy: Option<(u64, Commit)>,
    /// The generator found the state lock busy and needs a new copy.
    read: bool,
    closing: bool,
    view: Option<Arc<View>>,
    started: Started,
    ever_started: bool,
    /// The last program whose automatic advance was dealt with.
    advanced: Option<u64>,
    failure: Option<ApiError>,
}

struct Inner {
    context: Arc<HostContext>,
    identity: (u64, u64),
    shared: Arc<Shared>,
    stream: Arc<LiveStream>,
    cancel: CancellationToken,
    authority: Arc<Authority>,
    seq: AtomicU64,
    /// Of the current song and of the one after it.
    leases: Mutex<[Option<Arc<Leases>>; 2]>,
    /// The last program this show advanced from, and the song that followed.
    /// Set under the state lock: a copy of the new song never comes first.
    promoted: Mutex<Option<(u64, (String, String))>>,
    returned: Arc<Returned>,
    desk: Mutex<Desk>,
    /// Work for the committing thread, and news for the generator.
    work: Condvar,
    news: Condvar,
}

enum Admission {
    Now,
    Later,
    Never,
}

impl Inner {
    fn desk(&self) -> std::sync::MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Never waits for the state lock.
    fn cancelled(&self) -> bool {
        self.authority.retired()
            || self.cancel.is_cancelled()
            || self.context.stop.load(Ordering::Acquire)
            || self.stream.cancellation().load(Ordering::Acquire)
    }

    fn capture(&self, app: &mut AppState) -> Result<View, ApiError> {
        // A change announced by now was made before this lock was taken.
        let version = self.shared.version.load(Ordering::Acquire);
        app.review_show();
        let media = self.authority.media();
        let snap = app.current_program()?;
        let queue = app.native_cast_queue(LISTED + 1)?;
        let facts = match app.native_output_audio_facts() {
            Ok(facts) => Some(facts),
            // Between songs there may be none.
            Err(error) if error.code == "output_media" => None,
            Err(error) => return Err(error),
        };
        let (leases, next_leases) = {
            let mut held = self.leases.lock().unwrap_or_else(|e| e.into_inner());
            let [now, next] = &mut *held;
            let leases = self.pin(app, snap.current_item.as_ref(), now);
            let next = self.pin(app, queue.upcoming.first(), next);
            (leases, next.and_then(Result::ok))
        };
        let next_host_only =
            (queue.upcoming.first()).is_some_and(|item| media::host_only(app, item));
        let native = app.native();
        let address = native.remote_access["lan_urls"][0].as_str();
        let address = address.map(str::to_owned);
        let cast = &native.cast;
        if (cast.operation, cast.generation) != self.identity {
            return Err(ApiError::new(409, "cancelled", "Cast output replaced"));
        }
        Ok(View {
            seq: self.seq.fetch_add(1, Ordering::AcqRel) + 1,
            version,
            media,
            program: snap.program_epoch,
            current: snap.current_item,
            queue,
            // A receiver that stands still by itself needs no still picture.
            paused: cast.paused && !cast.receiver_stands(),
            position: cast.position,
            audio: facts.map(|facts| (facts, cast.offset_mode)),
            leases,
            next_leases,
            next_host_only,
            address,
        })
    }

    /// Leases on a song's files; the same ones while it stays.
    fn pin(
        &self,
        app: &mut AppState,
        item: Option<&PlaylistItem>,
        held: &mut Option<Arc<Leases>>,
    ) -> Option<Result<Arc<Leases>, (u16, String, String)>> {
        let Some(item) = item.filter(|item| item.cache_status == "ready") else {
            *held = None;
            return None;
        };
        if let Some(leases) = held.as_ref().filter(|leases| leases.cover(item)) {
            return Some(Ok(leases.clone()));
        }
        *held = None;
        let mut leases = Leases::returning(self.returned.clone());
        Some(match leases.pin(app, item, true) {
            Ok(()) => {
                let leases = Arc::new(leases);
                *held = Some(leases.clone());
                Ok(leases)
            }
            Err(e) => Err((e.status, e.code, e.message)),
        })
    }

    fn publish(&self, desk: &mut Desk, view: View) {
        if desk.view.as_ref().is_none_or(|old| old.seq < view.seq) {
            desk.view = Some(Arc::new(view));
        }
    }

    // ---- the committing thread ----

    fn run(&self) {
        loop {
            enum Work {
                Commit(u64, Commit),
                Read,
                Idle,
                Close,
            }
            let work = {
                let mut desk = self.desk();
                if !desk.closing && desk.commits.is_empty() && !desk.read {
                    desk = self
                        .work
                        .wait_timeout(desk, REFRESH)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                if desk.closing {
                    // What an ended show had not committed yet changes nothing.
                    desk.commits.clear();
                    Work::Close
                } else if let Some((program, commit)) = desk.commits.pop_front() {
                    desk.busy = Some((program, commit.clone()));
                    Work::Commit(program, commit)
                } else if std::mem::take(&mut desk.read) {
                    Work::Read
                } else {
                    Work::Idle
                }
            };
            match work {
                Work::Commit(program, commit) => self.commit(program, commit),
                Work::Read => {
                    let view = with_app(|app| self.capture(app));
                    let mut desk = self.desk();
                    match view {
                        Ok(view) => self.publish(&mut desk, view),
                        Err(error) => desk.failure = Some(error),
                    }
                    self.news.notify_all();
                }
                Work::Idle => {}
                Work::Close => return,
            }
            self.returned.release();
        }
    }

    /// Commits one transition, unless the show or the song it was decided for
    /// is gone. A held show keeps it until the hold is decided.
    fn commit(&self, program: u64, commit: Commit) {
        let settled = loop {
            if self.cancelled() || self.desk().closing {
                break None;
            }
            let mut later = false;
            let result = with_app(|app| {
                match self.admission(app) {
                    Admission::Now => {}
                    Admission::Later => {
                        later = true;
                        return Ok((false, None));
                    }
                    Admission::Never => return Ok((false, None)),
                }
                let generation = generation_of(app, program);
                // Somebody chose this song. Whether the receiver gets it from
                // this stream or from a new address is the worker's decision;
                // until then nobody can say that it started.
                if generation.is_ok()
                    && matches!(commit, Commit::Started { .. })
                    && self.shared.on().program != program
                {
                    later = true;
                    return Ok((false, None));
                }
                let done = match generation {
                    Ok(generation) => self.apply(app, (program, generation), &commit),
                    // The Host moved on: this song's transitions are its own.
                    Err(_) => Ok(false),
                };
                done.map(|done| (done, self.capture(app).ok()))
            });
            if !later {
                break Some(result);
            }
            // The room is held, the output is off or a choice is not yet
            // followed, perhaps for a moment.
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut desk = self.desk();
        desk.busy = None;
        match settled {
            Some(Ok((done, view))) => {
                if let Some(view) = view {
                    self.publish(&mut desk, view);
                }
                match commit {
                    Commit::Started { .. } => {
                        desk.ever_started |= done;
                        // Not admitted yet: the next keyframe asks again.
                        desk.started = if done {
                            Started::Yes(program)
                        } else {
                            Started::No
                        };
                    }
                    Commit::Finished => {}
                    Commit::Advance => desk.advanced = Some(program),
                }
            }
            Some(Err(error)) if matches!(commit, Commit::Started { .. }) => {
                desk.started = Started::Failed(program, error);
            }
            Some(Err(error)) => desk.failure = Some(error),
            None => {}
        }
        self.news.notify_all();
    }

    fn admission(&self, app: &mut AppState) -> Admission {
        app.review_show();
        let cast = &app.native().cast;
        if (cast.operation, cast.generation) != self.identity || self.cancelled() {
            Admission::Never
        } else if cast.room_held() || !cast.output_enabled {
            Admission::Later
        } else {
            Admission::Now
        }
    }

    fn apply(
        &self,
        app: &mut AppState,
        (program, generation): (u64, u64),
        commit: &Commit,
    ) -> Result<bool, ApiError> {
        match commit {
            Commit::Started { item } => {
                if !app.native().cast.owns_playback {
                    return Ok(false);
                }
                app.native_execute(AppStateRequest::MarkCurrentItemStarted {
                    schema_version: 1,
                    item_id: item.clone(),
                    now: now(),
                })?;
            }
            Commit::Finished => {
                app.native_execute(AppStateRequest::FinalizeCurrentPlayback {
                    schema_version: 1,
                    expected_playback_generation: generation,
                    now: now(),
                })?;
            }
            Commit::Advance => {
                worker::advance_locked(app, generation)?;
                worker::follow_program(app)?;
                let on = on_now(app)?;
                self.shared.go_on(on.clone());
                let song = on.song;
                *self.promoted.lock().unwrap_or_else(|e| e.into_inner()) = Some((program, song));
                // A Next or a seek still waiting for the worker was meant for
                // the song that just ended: the queue moves once.
                let cast = &mut app.native().cast;
                if matches!(
                    cast.control,
                    Some(super::super::Control::Next | super::super::Control::Seek(_))
                ) {
                    cast.control = None;
                    cast.control_busy = false;
                }
            }
        }
        Ok(true)
    }
}

/// The generator's end. Lives on its thread.
pub(in crate::native_host::cast_session) struct Link {
    inner: Arc<Inner>,
    view: RefCell<Option<Arc<View>>>,
    read: Cell<Instant>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Link {
    /// Waits for the state once: nothing is playing yet.
    pub fn open(
        context: Arc<HostContext>,
        identity: (u64, u64),
        shared: Arc<Shared>,
        stream: Arc<LiveStream>,
        cancel: CancellationToken,
    ) -> Result<Self, ApiError> {
        let inner = Arc::new(Inner {
            context,
            identity,
            shared,
            stream,
            cancel,
            authority: Arc::default(),
            seq: AtomicU64::new(0),
            leases: Mutex::default(),
            promoted: Mutex::default(),
            returned: Arc::default(),
            desk: Mutex::new(Desk {
                commits: VecDeque::new(),
                busy: None,
                read: false,
                closing: false,
                view: None,
                started: Started::No,
                ever_started: false,
                advanced: None,
                failure: None,
            }),
            work: Condvar::new(),
            news: Condvar::new(),
        });
        let mut link = Self {
            inner: inner.clone(),
            view: RefCell::new(None),
            read: Cell::new(Instant::now()),
            thread: None,
        };
        let view = with_app(|app| {
            let cast = &mut app.native().cast;
            if (cast.operation, cast.generation) != identity {
                return Err(ApiError::new(409, "cancelled", "Cast output replaced"));
            }
            cast.show = Some(Lease {
                identity,
                authority: inner.authority.clone(),
                media: (0, None),
            });
            inner.capture(app)
        })?;
        link.view = RefCell::new(Some(Arc::new(view)));
        link.thread = Some(
            thread::Builder::new()
                .name("cast-show-state".into())
                .spawn(move || inner.run())
                .map_err(|_| ApiError::new(503, "runtime", "Cannot start the cast thread"))?,
        );
        Ok(link)
    }

    pub fn view(&self) -> Arc<View> {
        self.view.borrow().clone().expect("an open link has a copy")
    }
    pub fn cancelled(&self) -> bool {
        self.inner.cancelled()
    }
    pub fn held(&self) -> bool {
        self.inner.authority.held()
    }

    /// Whether the copy still describes the Host's current song and files. A
    /// song that is already playing continues; nothing new may be opened.
    pub fn current(&self) -> bool {
        self.view().media == self.inner.authority.media()
    }

    /// Reads a newer copy if there is one or one is due, without waiting.
    pub fn refresh(&self) -> bool {
        let fresh = self.inner.desk().view.take();
        if fresh.is_some_and(|view| self.adopt(view)) {
            return true;
        }
        let behind = self.view().version != self.inner.shared.version.load(Ordering::Acquire)
            || !self.current();
        if !behind && self.read.get().elapsed() < REFRESH {
            return false;
        }
        match try_with_app(|app| self.inner.capture(app)) {
            Ok(Ok(view)) => self.adopt(Arc::new(view)),
            Ok(Err(error)) => {
                self.inner.desk().failure = Some(error);
                false
            }
            // A commit is on its way to the disk. The committing thread waits
            // for the lock instead, once, however often this asks.
            Err(_) => {
                let mut desk = self.inner.desk();
                if !std::mem::replace(&mut desk.read, true) {
                    self.inner.work.notify_one();
                }
                false
            }
        }
    }
    /// Reads a copy made from now on, waiting for the state up to `wait`. For a
    /// change that nothing announces and that the stream cannot go on without.
    pub fn reread(&self, wait: Duration) {
        let deadline = Instant::now() + wait;
        while !self.inner.cancelled() {
            match try_with_app(|app| self.inner.capture(app)) {
                Ok(Ok(view)) => {
                    self.adopt(Arc::new(view));
                    return;
                }
                Ok(Err(error)) => {
                    self.inner.desk().failure = Some(error);
                    return;
                }
                Err(_) if Instant::now() >= deadline => return,
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    }
    fn adopt(&self, view: Arc<View>) -> bool {
        let mut held = self.view.borrow_mut();
        let newer = held.as_ref().is_none_or(|old| old.seq < view.seq);
        if newer {
            self.read.set(Instant::now());
            *held = Some(view);
        }
        newer
    }

    /// Hands a transition of `program` to the committing thread.
    fn commit(&self, program: u64, commit: Commit) {
        let mut desk = self.inner.desk();
        // Another song's leftovers could only be found out of date.
        desk.commits.retain(|(of, _)| *of == program);
        let job = (program, commit);
        if desk.busy.as_ref() == Some(&job) || desk.commits.contains(&job) {
            return;
        }
        debug_assert!(desk.commits.len() < MAX_COMMITS);
        desk.commits.push_back(job);
        self.inner.work.notify_one();
    }
    /// Asks for `program` to be marked as started, until the Host did.
    pub fn started(&self, program: u64, item: &str) -> Result<(), ApiError> {
        {
            let mut desk = self.inner.desk();
            match std::mem::replace(&mut desk.started, Started::Asked(program)) {
                known @ (Started::Asked(of) | Started::Yes(of)) if of == program => {
                    desk.started = known;
                    return Ok(());
                }
                Started::Failed(of, error) if of == program => {
                    desk.started = Started::No;
                    return Err(error);
                }
                _ => {}
            }
        }
        let item = item.to_owned();
        self.commit(program, Commit::Started { item });
        Ok(())
    }
    pub fn ever_started(&self) -> bool {
        self.inner.desk().ever_started
    }
    pub fn finished(&self, program: u64) {
        self.commit(program, Commit::Finished);
    }
    pub fn advance(&self, program: u64) {
        self.commit(program, Commit::Advance);
    }
    /// Whether the advance of `program` was dealt with, waiting up to `wait`.
    pub fn advanced(&self, program: u64, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let mut desk = self.inner.desk();
        while desk.advanced != Some(program) && desk.failure.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.inner.cancelled() {
                return false;
            }
            desk = self
                .inner
                .news
                .wait_timeout(desk, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        desk.advanced == Some(program)
    }
    /// The song that the show's own advance from `program` made current. None
    /// if somebody else moved the Host on.
    pub fn promoted(&self, program: u64) -> Option<(String, String)> {
        let promoted = self
            .inner
            .promoted
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (of, song) = promoted.as_ref()?;
        (*of == program).then(|| song.clone())
    }
    /// A transition that could not be saved.
    pub fn failed(&self) -> bool {
        self.inner.desk().failure.is_some()
    }
    pub fn failure(&self) -> Option<ApiError> {
        self.inner.desk().failure.take()
    }
    #[cfg(test)]
    pub fn waiting_commits(&self) -> usize {
        self.inner.desk().commits.len()
    }
}
/// Ends within the one commit that may be on its way to the disk. No thread
/// and no lease outlives the show.
impl Drop for Link {
    fn drop(&mut self) {
        {
            let mut desk = self.inner.desk();
            desk.closing = true;
            desk.view = None;
            self.inner.work.notify_all();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.inner.desk().view = None;
        self.view.borrow_mut().take();
        *self.inner.leases.lock().unwrap_or_else(|e| e.into_inner()) = [None, None];
        self.inner.returned.release();
        let identity = self.inner.identity;
        let _ = with_app(|app| {
            let cast = &mut app.native().cast;
            if cast.show.as_ref().is_some_and(|s| s.identity == identity) {
                cast.show = None;
            }
            Ok(())
        });
    }
}
