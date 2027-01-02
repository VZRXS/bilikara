// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Serial incremental scans. All operations that can touch a source take
//! place on a disposable worker with no Host, storage or AppState lock.
use super::{
    Reason,
    cover::{self, Inputs, Pictures},
    desktop::{Candidate, Grant, Kind, NativePath, Object},
    id,
    probe::{Probe, ProbeResult},
    storage::{Entry, Index},
};
use bilikara_rust::local_library::MAX_VIDEOS;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const BATCH: usize = 128;
pub(super) const STABILITY: Duration = Duration::from_secs(2);
mod inspection;
mod revisit;
use inspection::Failure;
pub(super) use inspection::{FileReads, Limits};
use revisit::Retry;
pub(super) use revisit::{Later, Resume};

#[derive(Clone)]
pub(super) struct Work {
    pub root_id: String,
    pub grant: Arc<Grant>,
    pub previous: Arc<Index>,
    pub others: Vec<Other>,
    pub cancel: Arc<AtomicBool>,
    /// Set by the coordinator even while a synchronous media call is in
    /// progress. Only a successful checkpoint can clear this flag.
    pub interrupt: Arc<AtomicBool>,
    pub pause_started: Arc<Mutex<Option<Instant>>>,
    pub stored: Arc<cover::Inventory>,
    pub failed_covers: Arc<HashSet<String>>,
    pub skip_covers: Arc<AtomicBool>,
    pub defer_upgrades: bool,
    pub visible: Arc<Mutex<Vec<String>>>,
    pub recheck: Option<Instant>,
    pub resume: Option<Resume>,
    /// A single scan requested by picking this exact FAT folder again.
    #[cfg(target_os = "linux")]
    pub reselected: bool,
}

impl Work {
    // A targeted retry must not reopen all inherited covers in a copied
    // library. The current index remains the authority for each binding.
    pub(super) fn images(&self) -> impl Iterator<Item = &cover::Stored> {
        let all = self
            .resume
            .is_none()
            .then_some(&self.previous)
            .into_iter()
            .flat_map(|index| index.values());
        let queued = self
            .resume
            .iter()
            .flat_map(|batch| batch.iter())
            .filter_map(|retry| self.previous.get(&retry.task.entry.locator.relative));
        all.chain(queued).filter_map(|entry| entry.image())
    }

    pub(super) fn pause_for_foreground(&self) {
        if !self.interrupt.load(Ordering::Acquire) {
            *self
                .pause_started
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
            self.interrupt.store(true, Ordering::Release);
        }
    }

    pub(super) fn resume_after_checkpoint(&self) {
        if self.interrupt.load(Ordering::Acquire) {
            *self
                .pause_started
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            self.interrupt.store(false, Ordering::Release);
        }
    }
}

#[derive(Clone)]
pub(super) struct Other {
    pub root_id: String,
    pub grant: Arc<Grant>,
    pub index: Arc<Index>,
}

pub(super) enum Change {
    #[cfg(unix)]
    Rebind(Arc<Grant>, Arc<Index>),
    Put(Arc<Entry>),
    Picture(Arc<Entry>, cover::Picture),
    Skipped(HashMap<NativePath, Reason>),
    Recheck(Instant),
    DeferUpgrades,
    Later(Box<Retry>),
    RetryRead,
    CoverIssue(&'static str),
    /// So many files from the start of `Work::resume` need no other read now.
    Settled(usize),
    Forget {
        root_id: String,
        path: NativePath,
    },
}

#[derive(Default)]
pub(super) struct Batch {
    pub changes: Vec<Change>,
}

impl Batch {
    // A picture includes both an index update and up to 24 KiB of bytes.
    // Bound queued pixels just as tightly as when these travelled separately.
    fn ready(&self) -> bool {
        let count = self.changes.len();
        let pictures = || {
            self.changes
                .iter()
                .filter(|change| matches!(change, Change::Picture(..)))
                .count()
        };
        count >= 24 || count >= 12 && count + pictures() >= 24
    }

    pub(super) fn prepare(&self, grant: &Grant) {
        for change in &self.changes {
            if let Change::Put(entry) | Change::Picture(entry, _) = change {
                entry.text(grant);
            }
        }
    }
}

struct Alias {
    grant: Arc<Grant>,
    entry: Arc<Entry>,
}

impl Alias {
    fn matches(&self, work: &Work, candidate: &Candidate) -> bool {
        if self.entry.version != candidate.version {
            return false;
        }
        // Another root may still have the pre-rename record for this object.
        // Reuse a different binding only if it is a live, verified hard link.
        if self.grant.document.is_some() {
            // The system names one object the same under every grant.
            return work.grant.document.is_some();
        }
        let here = work.grant.path.0.join(&candidate.locator.relative.0);
        let there = self.grant.path.0.join(&self.entry.locator.relative.0);
        if here == there
            && self
                .grant
                .chain
                .iter()
                .chain(&self.entry.locator.parents)
                .eq(work.grant.chain.iter().chain(&candidate.locator.parents))
        {
            return true;
        }
        self.grant.open(&self.entry.locator).is_ok_and(|file| {
            // A case-only rename can leave the old spelling openable
            // on a case-insensitive volume even with a single link.
            (self.grant.filename(&self.entry.locator) == work.grant.filename(&candidate.locator)
                || super::desktop::multiple_links(&file) == Ok(true))
                && self.grant.live_version(&file) == Ok(candidate.version)
        })
    }
}

struct Selection {
    aliases: HashMap<Object, Vec<Alias>>,
    references: HashMap<String, usize>,
    in_root: usize,
    pending: Vec<(Arc<Entry>, bool)>,
    changes: Batch,
}

impl Selection {
    fn new(work: &Work) -> Self {
        let mut result = Self {
            aliases: HashMap::new(),
            references: HashMap::new(),
            in_root: work.previous.len(),
            pending: vec![],
            changes: Batch::default(),
        };
        // Include live bindings in this root too. A newly created hard
        // link can be listed before the name already stored in the index.
        for (grant, index) in work
            .others
            .iter()
            .map(|other| (&other.grant, &other.index))
            .chain([(&work.grant, &work.previous)])
        {
            for entry in index.values() {
                if entry.issue.is_none() {
                    result
                        .aliases
                        .entry(entry.version.object)
                        .or_default()
                        .push(Alias {
                            grant: grant.clone(),
                            entry: entry.clone(),
                        });
                }
                *result.references.entry(entry.file_id.clone()).or_default() += 1;
            }
        }
        result
    }

    fn release(&mut self, entry: &Entry) -> Result<(), Reason> {
        let count = self
            .references
            .get_mut(&entry.file_id)
            .ok_or(Reason::ReadFailed)?;
        *count -= 1;
        if *count == 0 {
            self.references.remove(&entry.file_id);
        }
        Ok(())
    }

    fn stage(
        &mut self,
        change: Change,
        publish: &mut impl FnMut(Batch) -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        self.changes.changes.push(change);
        if self.changes.changes.len() >= BATCH {
            publish(std::mem::take(&mut self.changes))?;
        }
        Ok(())
    }

    /// Returns the unaccepted candidate when the result depends on the
    /// negative half of the comparison. Never reclaim a suspected absence.
    fn accept(
        &mut self,
        work: &Work,
        candidate: Candidate,
        adapter: &dyn Probe,
        publish: &mut impl FnMut(Batch) -> Result<(), Reason>,
    ) -> Result<Option<Candidate>, Reason> {
        let old = work.previous.get(&candidate.locator.relative);
        // A confirmed absence retires this binding. An interrupted walk or
        // disconnected drive never records LocalMissing in the first place.
        let same = old.filter(|e| {
            #[cfg(target_os = "linux")]
            if work.reselected && e.issue == Some(Reason::SourceChanged) {
                // The picker permits this scan but could not prove the
                // previous version, even if an inode happened to survive.
                return false;
            }
            e.issue != Some(Reason::LocalMissing)
                && e.locator == candidate.locator
                && e.version == candidate.version
        });
        let entry = if let Some(previous) = same {
            previous.clone()
        } else {
            let alias = self
                .aliases
                .get(&candidate.version.object)
                .and_then(|matches| matches.iter().rev().find(|a| a.matches(work, &candidate)))
                .map(|a| a.entry.clone());
            let replaces = old.is_some_and(|e| self.references.get(&e.file_id) == Some(&1));
            if (old.is_none() && self.in_root >= MAX_VIDEOS)
                || (alias.is_none() && !replaces && self.references.len() >= MAX_VIDEOS)
            {
                return Ok(Some(candidate));
            }
            if let Some(old) = old {
                self.release(old)?;
            } else {
                self.in_root += 1;
            }
            let file_id = match &alias {
                Some(entry) => entry.file_id.clone(),
                None => id()?,
            };
            *self.references.entry(file_id.clone()).or_default() += 1;
            let entry = Arc::new(Entry {
                file_id,
                locator: candidate.locator,
                version: candidate.version,
                probe_version: alias.as_ref().and_then(|e| e.probe_version),
                result: alias.map_or(ProbeResult::Checking, |e| e.result),
                issue: None,
                cover: None,
                display: OnceLock::new(),
            });
            self.stage(Change::Put(entry.clone()), publish)?;
            entry
        };
        if same.is_none() {
            self.aliases
                .entry(entry.version.object)
                .or_default()
                .push(Alias {
                    grant: work.grant.clone(),
                    entry: entry.clone(),
                });
        }
        let check = needs_probe(&entry, adapter)
            || (entry.result == ProbeResult::Checking && same.is_none());
        if check || entry.result != ProbeResult::Checking {
            self.pending.push((entry, check));
        }
        Ok(None)
    }

    fn complete(
        &mut self,
        work: &Work,
        seen: &HashSet<NativePath>,
        deferred: Vec<Candidate>,
        adapter: &dyn Probe,
        checkpoint: &mut impl FnMut() -> Result<(), Reason>,
        publish: &mut impl FnMut(Batch) -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        let mut missing: Vec<_> = work
            .previous
            .iter()
            .filter(|(path, _)| !seen.contains(*path))
            .collect();
        missing.sort_unstable_by_key(|(path, _)| *path);
        // Keep missing entries visible until the library needs their slots.
        // Recycle only confirmed absences, starting with this complete walk.
        let mut elsewhere = work.others.iter().flat_map(|other| {
            other
                .index
                .iter()
                .filter(|(_, e)| e.issue == Some(Reason::LocalMissing))
                .map(move |(p, e)| (&other.root_id, p, e))
        });
        for mut candidate in deferred {
            while let Some(retry) = self.accept(work, candidate, adapter, publish)? {
                checkpoint()?;
                let (root_id, path, entry) = if let Some((path, entry)) = missing.pop() {
                    self.in_root -= 1;
                    (&work.root_id, path, entry)
                } else if let Some(other) = elsewhere.next() {
                    other
                } else {
                    return Err(Reason::TooManyFiles);
                };
                self.release(entry)?;
                self.stage(
                    Change::Forget {
                        root_id: root_id.clone(),
                        path: path.clone(),
                    },
                    publish,
                )?;
                candidate = retry;
            }
        }
        for (_, old) in missing {
            #[cfg(target_os = "linux")]
            if work.reselected {
                checkpoint()?;
                self.stage(
                    Change::Forget {
                        root_id: work.root_id.clone(),
                        path: old.locator.relative.clone(),
                    },
                    publish,
                )?;
                continue;
            }
            if old.issue != Some(Reason::LocalMissing) {
                checkpoint()?;
                self.stage(
                    Change::Put(Arc::new(
                        old.revised(old.result, Some(Reason::LocalMissing)),
                    )),
                    publish,
                )?;
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Task {
    entry: Arc<Entry>,
    probe: bool,
    held: bool,
    inputs: Inputs,
}

fn outdated(entry: &Entry, adapter: &dyn Probe) -> bool {
    entry.result != ProbeResult::Checking && entry.probe_version != Some(adapter.version())
}

fn needs_probe(entry: &Entry, adapter: &dyn Probe) -> bool {
    !entry.version.reusable()
        || entry.issue.is_some()
        || adapter.retry(entry.result)
        || outdated(entry, adapter)
}

// Hints may arrive during a long scan. Preserve the original ordering for
// everything outside the requested page and never perturb admission order.
#[derive(Default)]
struct Pending {
    tasks: Vec<Option<Task>>,
    by_id: HashMap<String, Vec<usize>>,
    next: usize,
}

impl Pending {
    fn push(&mut self, task: Task) {
        self.by_id
            .entry(task.entry.file_id.clone())
            .or_default()
            .push(self.tasks.len());
        self.tasks.push(Some(task));
    }

    fn take(&mut self, work: &Work) -> Option<Task> {
        if let Ok(mut page) = work.visible.lock() {
            for pos in (0..page.len()).rev() {
                if let Some(offsets) = self.by_id.get(&page[pos]) {
                    page.remove(pos);
                    for &i in offsets {
                        if let Some(task) = self.tasks[i].take() {
                            return Some(task);
                        }
                    }
                }
            }
        }
        while self.next < self.tasks.len() {
            self.next += 1;
            if let Some(task) = self.tasks[self.next - 1].take() {
                return Some(task);
            }
        }
        None
    }
}

struct Checked {
    issue: Option<Reason>,
    entry: Arc<Entry>,
    picture: Option<cover::Picture>,
}

impl Checked {
    fn stage(self, retry: Retry, batch: &mut Batch) {
        if let Some(reason) = self.issue {
            batch.changes.push(Change::CoverIssue(reason.code()));
            if reason.temporary_read() && !retry.task.inputs.side_only {
                let probe = self.entry.issue.is_some() || self.entry.result.video().is_none();
                batch.changes.extend(retry.clone().failed(probe));
            }
        } else if self.entry.cover.is_some()
            && self.entry.image().is_none()
            && self.entry.result.video().is_some()
        {
            batch.changes.push(Change::CoverIssue("no_frame"));
        }
        if !retry.task.inputs.side_only
            && self
                .entry
                .cover
                .as_ref()
                .is_some_and(cover::Record::retry_sidecar)
        {
            batch.changes.push(retry.sidecar());
        }
        batch.changes.push(match self.picture {
            Some(picture) => Change::Picture(self.entry, picture),
            None => Change::Put(self.entry),
        });
    }

    fn failed(entry: &Entry, reason: Reason) -> Self {
        let mut row = entry.revised(ProbeResult::Checking, Some(reason));
        row.cover = None;
        Self {
            issue: Some(reason),
            entry: Arc::new(row),
            picture: None,
        }
    }
}

fn inspect_once(
    work: &Work,
    task: &Task,
    known: Option<ProbeResult>,
    adapter: &dyn Probe,
) -> Result<Checked, Reason> {
    let entry = &task.entry;
    let skip_covers = work.skip_covers.load(Ordering::Acquire);
    let inputs = if task.held || skip_covers {
        Inputs::default()
    } else {
        task.inputs.observe(&work.grant)
    };
    if !task.probe && !task.held && (skip_covers || inputs.current(entry, &work.stored)) {
        return Ok(Checked {
            issue: None,
            entry: entry.clone(),
            picture: None,
        });
    }
    let file = work.grant.open(&entry.locator)?;
    let before = work.grant.live_version(&file)?;
    if before != entry.version || before.size == 0 {
        return Err(Reason::Writing);
    }
    let result = if task.probe {
        known.unwrap_or_else(|| adapter.probe(&file, file.offset(), file.length(), &work.interrupt))
    } else {
        entry.result
    };
    let mut row = entry.revised(result, None);
    if task.probe {
        row.probe_version = (result != ProbeResult::Checking).then(|| adapter.version());
    }
    let mut issue = match result {
        ProbeResult::Checking if adapter.retry(result) => Some(Reason::ReadFailed),
        ProbeResult::Unavailable(reason) => Some(reason),
        _ => None,
    };
    let mut picture = None;
    if !task.held && !work.skip_covers.load(Ordering::Acquire)
        && result != ProbeResult::Checking
        && !work.interrupt.load(Ordering::Acquire)
        // A previously missing companion can now supply the duration
        // without invalidating a perfectly good sidecar.
        && !(((result == entry.result && row.probe_version == entry.probe_version) || entry.image().is_some())
            && entry.version.reusable()
            && inputs.current(entry, &work.stored))
    {
        let (record, jpeg, failure) = inputs.make(work, adapter, &file, result);
        issue = failure.or(issue);
        if inputs.side_only
            && (jpeg.is_none()
                || (entry.image().is_some()
                    && record.as_ref().is_some_and(cover::Record::retry_sidecar)))
        {
            // A failed automatic retry must not replace the fallback,
            // convert the failure into a negative hit, or decode video again.
            return Ok(Checked {
                issue: None,
                entry: entry.clone(),
                picture: None,
            });
        }
        row.cover = record;
        picture = jpeg;
    }
    if work.interrupt.load(Ordering::Acquire) {
        return Err(Reason::SourceChanged);
    }
    // Check both the borrowed object and the binding, including after
    // thumbnail extraction. A replacement can leave the descriptor valid.
    if work.grant.live_version(&file)? != before
        || work.grant.live_version(&work.grant.open(&entry.locator)?)? != before
    {
        return Err(Reason::Writing);
    }
    Ok(Checked {
        issue,
        entry: Arc::new(row),
        picture,
    })
}

#[cfg(test)]
pub(super) fn run(
    work: &Work,
    adapter: &dyn Probe,
    stability: Duration,
    checkpoint: impl FnMut() -> Result<(), Reason>,
    publish: impl FnMut(Batch) -> Result<(), Reason>,
) -> Result<(), Reason> {
    run_with(
        work,
        adapter,
        FileReads::inline(),
        stability,
        checkpoint,
        publish,
    )
}

/// Only batches accepted by the currently scheduled task are visible.
/// An interrupt never runs the negative half of the directory comparison.
pub(super) fn run_with(
    work: &Work,
    adapter: &dyn Probe,
    mut reads: FileReads,
    stability: Duration,
    mut checkpoint: impl FnMut() -> Result<(), Reason>,
    mut publish: impl FnMut(Batch) -> Result<(), Reason>,
) -> Result<(), Reason> {
    if let Some(resume) = &work.resume {
        let current = resume.iter().enumerate().filter_map(|(place, retry)| {
            let saved = &retry.task.entry;
            let row = work.previous.get(&saved.locator.relative)?;
            if row.file_id != saved.file_id
                || row.locator != saved.locator
                || row.version != saved.version
                || (retry.task.inputs.side_only
                    && (row.issue.is_some()
                        || !row.cover.as_ref().is_some_and(cover::Record::retry_sidecar)))
            {
                return None;
            }
            let mut retry = retry.clone();
            retry.task.entry = row.clone();
            Some((place + 1, retry))
        });
        return run_bound(
            work,
            current,
            adapter,
            &mut reads,
            &mut checkpoint,
            &mut publish,
        );
    }
    if let Some(stable_at) = work.recheck {
        // A queued single-file grant already has a first observation. Use
        // that version.
        let entry = work.previous.values().next().ok_or(Reason::SourceChanged)?;
        wait_until(stable_at, &mut checkpoint)?;
        let task = Task {
            entry: entry.clone(),
            probe: needs_probe(entry, adapter),
            held: false,
            inputs: Inputs::default(),
        };
        return run_bound(
            work,
            [(1, Retry::new(task))],
            adapter,
            &mut reads,
            &mut checkpoint,
            &mut publish,
        );
    }
    #[cfg(unix)]
    let refreshed = remount::verified(work, &mut checkpoint, &mut publish)?;
    #[cfg(unix)]
    let work = refreshed.as_ref().unwrap_or(work);
    let mut selection = Selection::new(work);
    let mut seen = HashSet::new();
    let mut skipped = HashMap::new();
    let mut deferred = Vec::new();
    // Negative changes and capacity replacements are provisional until
    // each newly observed file has also passed its first read.
    let mut withheld = Vec::new();
    let mut count_before_limit = None;
    let mut pictures = Pictures::default();
    let enumeration = work
        .grant
        .walk_with_pictures(
            &mut checkpoint,
            |item| {
                let candidate = match item {
                    Ok(candidate) => candidate,
                    Err((path, reason)) => {
                        // Disappearance during enumeration does not establish a
                        // deletion. In particular, do not retire its file ID.
                        let reason = if reason == Reason::LocalMissing {
                            Reason::ReadFailed
                        } else {
                            reason
                        };
                        skipped.insert(path, reason);
                        if skipped.len() > MAX_VIDEOS {
                            return Err(Reason::TooManyFiles);
                        }
                        return Ok(());
                    }
                };
                #[cfg(target_os = "linux")]
                let candidate = candidate.on_live_mount(&work.grant);
                if !seen.insert(candidate.locator.relative.clone()) {
                    return Err(Reason::ReadFailed);
                }
                if seen.len() > MAX_VIDEOS {
                    return Err(Reason::TooManyFiles);
                }
                if let Some(candidate) = selection.accept(work, candidate, adapter, &mut publish)? {
                    deferred.push(candidate);
                }
                Ok(())
            },
            (!work.skip_covers.load(Ordering::Acquire)).then_some(&mut pictures),
        )
        .and_then(|()| {
            if !skipped.is_empty() {
                // Mark only affected, already known entries. Unrelated unseen
                // rows, including absent ones, keep their prior state.
                for (path, entry) in work.previous.iter() {
                    if !seen.contains(path)
                        && let Some(reason) = path.0.ancestors().find_map(|part| skipped.get(part))
                        && entry.issue != Some(*reason)
                    {
                        checkpoint()?;
                        selection.stage(
                            Change::Put(Arc::new(entry.revised(entry.result, Some(*reason)))),
                            &mut publish,
                        )?;
                    }
                }
                return selection.stage(Change::Skipped(skipped), &mut publish);
            }
            if !selection.changes.changes.is_empty() {
                publish(std::mem::take(&mut selection.changes))?;
            }
            count_before_limit = Some(selection.pending.len());
            let completed = selection.complete(
                work,
                &seen,
                deferred,
                adapter,
                &mut checkpoint,
                &mut |batch| {
                    withheld.push(batch);
                    Ok(())
                },
            );
            if !selection.changes.changes.is_empty() {
                withheld.push(std::mem::take(&mut selection.changes));
            }
            completed
        });
    if !selection.changes.changes.is_empty() {
        publish(std::mem::take(&mut selection.changes))?;
    }
    if let Err(error) = enumeration
        && error != Reason::TooManyFiles
    {
        return Err(error);
    }
    if pictures.overflow {
        // An arbitrary number of unrelated photos must neither consume
        // video slots nor determine which of the accepted videos get art.
        pictures.restrict(&seen);
        work.grant
            .walk_with_pictures(&mut checkpoint, |_| Ok(()), Some(&mut pictures))?;
    }
    let mut pending = Pending::default();
    let mut upgrades = Pending::default();
    for (i, (entry, probe)) in std::mem::take(&mut selection.pending)
        .into_iter()
        .enumerate()
    {
        checkpoint()?;
        let skip_covers = work.skip_covers.load(Ordering::Acquire);
        let inputs = if skip_covers {
            Inputs::default()
        } else {
            pictures.inputs(&work.grant, &entry)
        };
        if probe || (!skip_covers && !inputs.current(&entry, &work.stored)) {
            // Leave existing verdicts visible until their replacements are
            // ready. Even a visible old row must yield to a new file.
            let queue = if outdated(&entry, adapter) {
                &mut upgrades
            } else {
                &mut pending
            };
            queue.push(Task {
                entry,
                probe,
                held: count_before_limit.is_some_and(|count| i >= count),
                inputs,
            });
        }
    }
    if work.defer_upgrades
        && !upgrades.tasks.is_empty()
        && enumeration.is_ok()
        && withheld.is_empty()
    {
        // Return through the grant before rechecking. No source handles,
        // uncommitted edits or provisional removals survive this deferral.
        let mut changes = vec![Change::DeferUpgrades];
        if work.grant.kind == Kind::Files {
            changes.push(Change::Recheck(Instant::now() + stability));
        }
        publish(Batch { changes })?;
        upgrades = Pending::default();
    }
    if pending.tasks.is_empty() && upgrades.tasks.is_empty() {
        if enumeration.is_ok() && !withheld.is_empty() {
            checkpoint()?;
            work.grant.check()?;
            for batch in withheld {
                publish(batch)?;
            }
        }
        return enumeration;
    }
    let stable_at = Instant::now() + stability;
    // Keep a single reader. Observe the rest of a multi-selection while
    // the first file settles instead of sleeping once per selected file.
    if work.grant.kind == Kind::Files && !stability.is_zero() {
        return publish(Batch {
            changes: vec![Change::Recheck(stable_at)],
        });
    }
    wait_until(stable_at, &mut checkpoint)?;
    let mut results = HashMap::new();
    let mut partial = false;
    let mut held_results = Batch::default();
    let mut held_covers = Vec::new();
    let mut flushed = Instant::now();
    while let Some(task) = pending.take(work).or_else(|| upgrades.take(work)) {
        let entry = &task.entry;
        let known = results.get(&entry.file_id).copied();
        let checked = match reads.inspect(work, &task, known, adapter, &mut checkpoint) {
            Ok(found) if Arc::ptr_eq(entry, &found.entry) => continue,
            Ok(found) => {
                if found.entry.probe_version == Some(adapter.version()) {
                    results.insert(entry.file_id.clone(), found.entry.result);
                }
                found
            }
            Err(Failure::Stop(reason)) => {
                if !selection.changes.changes.is_empty() {
                    publish(selection.changes)?;
                }
                return Err(reason);
            }
            Err(Failure::Interrupted) => {
                partial |= task.held;
                selection.stage(Retry::new(task).interrupted(), &mut publish)?;
                continue;
            }
            Err(Failure::Stalled) => {
                partial |= task.held;
                reads.record(work, &task, &mut selection.changes, &mut publish)?;
                continue;
            }
            Err(Failure::File(reason)) => {
                // Do not turn a disconnected source into thousands of
                // errors, or infer a deletion before a complete listing.
                if !partial || matches!(reason, Reason::Offline | Reason::ReadTimeout) {
                    checkpoint()?;
                    work.grant.check()?;
                }
                partial = true;
                Checked::failed(
                    entry,
                    if reason == Reason::LocalMissing {
                        Reason::ReadFailed
                    } else {
                        reason
                    },
                )
            }
        };
        if task.held {
            let entry = checked.entry;
            // At the limit there is no spare disk allocation. Verify all
            // replacement videos before retiring any old binding, then read
            // their pictures in bounded batches once those slots are free.
            if entry.result != ProbeResult::Checking
                && entry.issue.is_none()
                && !work.skip_covers.load(Ordering::Acquire)
            {
                held_covers.push(Task {
                    entry: entry.clone(),
                    probe: false,
                    held: false,
                    inputs: task.inputs,
                });
            }
            held_results.changes.push(Change::Put(entry));
            if held_results.changes.len() >= BATCH {
                withheld.push(std::mem::take(&mut held_results));
            }
        } else {
            checked.stage(Retry::new(task), &mut selection.changes);
        }
        if selection.changes.ready() || flushed.elapsed() >= Duration::from_millis(250) {
            publish(std::mem::take(&mut selection.changes))?;
            flushed = Instant::now();
        }
    }
    if !selection.changes.changes.is_empty() {
        publish(selection.changes)?;
    }
    if partial || !withheld.is_empty() {
        checkpoint()?;
        work.grant.check()?;
    }
    if !partial && enumeration.is_ok() && !withheld.is_empty() {
        for batch in withheld {
            publish(batch)?;
        }
        if !held_results.changes.is_empty() {
            publish(held_results)?;
        }
        run_bound(
            work,
            (1..).zip(held_covers.into_iter().map(Retry::new)),
            adapter,
            &mut reads,
            &mut checkpoint,
            &mut publish,
        )?;
    }
    enumeration
}

// These rows have already earned their slots. Reopen each through its
// grant; neither a prior attempt nor the queue carries a reader handle.
fn run_bound(
    work: &Work,
    retries: impl IntoIterator<Item = (usize, Retry)>,
    adapter: &dyn Probe,
    reads: &mut FileReads,
    checkpoint: &mut impl FnMut() -> Result<(), Reason>,
    publish: &mut impl FnMut(Batch) -> Result<(), Reason>,
) -> Result<(), Reason> {
    let mut batch = Batch::default();
    let mut flushed = Instant::now();
    for (count, retry) in retries {
        let task = &retry.task;
        // Also a file that fails again as before is settled. The mark travels
        // with its results, so that the owner of the queue has both or neither.
        let mut settled = work.resume.is_some().then_some(Change::Settled(count));
        match reads.inspect(work, task, None, adapter, checkpoint) {
            Ok(result) if Arc::ptr_eq(&task.entry, &result.entry) => {}
            Ok(result) => result.stage(retry, &mut batch),
            Err(Failure::Interrupted) => batch.changes.push(retry.interrupted()),
            Err(Failure::Stalled) => {
                batch.changes.extend(settled.take());
                reads.record(work, task, &mut batch, publish)?;
            }
            Err(Failure::File(reason)) if task.inputs.side_only => {
                if matches!(reason, Reason::Offline | Reason::ReadTimeout) {
                    checkpoint()?;
                    work.grant.check()?;
                }
            }
            Err(Failure::File(Reason::Writing)) => {
                batch.changes.push(Change::Put(
                    Checked::failed(&task.entry, Reason::Writing).entry,
                ));
            }
            Err(Failure::File(reason)) if work.grant.kind == Kind::Tree => {
                checkpoint()?;
                work.grant.check()?;
                let reason = if reason == Reason::LocalMissing {
                    Reason::ReadFailed
                } else {
                    reason
                };
                Checked::failed(&task.entry, reason).stage(retry, &mut batch);
            }
            Err(Failure::File(error) | Failure::Stop(error)) => {
                if !batch.changes.is_empty() {
                    publish(batch)?;
                }
                return Err(error);
            }
        }
        let single = settled.is_some();
        batch.changes.extend(settled);
        if !batch.changes.is_empty()
            && (single || batch.ready() || flushed.elapsed() >= Duration::from_millis(250))
        {
            publish(std::mem::take(&mut batch))?;
            flushed = Instant::now();
        }
    }
    if !batch.changes.is_empty() {
        publish(batch)?;
    }
    Ok(())
}

fn wait_until(
    stable_at: Instant,
    checkpoint: &mut impl FnMut() -> Result<(), Reason>,
) -> Result<(), Reason> {
    while let Some(wait) = stable_at.checked_duration_since(Instant::now()) {
        checkpoint()?;
        thread::sleep(wait.min(Duration::from_millis(50)));
    }
    Ok(())
}

#[cfg(unix)]
mod remount;
