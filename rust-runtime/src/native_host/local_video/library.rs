// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! All mutations here run under the existing AppState lock. The indexes and
//! grants shared with readers are immutable views, never separate authorities.
use super::{
    Reason,
    desktop::{Grant, Kind, NativePath},
    id,
    query::Snapshot,
    scan::{Batch, Change, Later, Other, Resume, Work},
    storage::{self, Index, Registry, Root, Transaction},
};
use crate::app_state::AppState;
use bilikara_rust::local_library::MAX_VIDEOS;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

struct Job {
    id: String,
    cancel: Arc<AtomicBool>,
    recheck: Option<std::time::Instant>,
    background: bool,
    retry_read: bool,
    borrows_grants: bool,
    /// Files to read again instead of a walk, and how many of them the
    /// running read has settled.
    resume: Option<Resume>,
    settled: usize,
    #[cfg(target_os = "linux")]
    reselected: bool,
}

impl Job {
    fn new(id: String) -> Self {
        Self {
            id,
            cancel: Arc::default(),
            recheck: None,
            background: false,
            retry_read: false,
            borrows_grants: false,
            resume: None,
            settled: 0,
            #[cfg(target_os = "linux")]
            reselected: false,
        }
    }
}

pub(super) struct Slot {
    pub(super) index: Arc<Index>,
    // Grant lifetime, independent of scan cancellation and LAN visibility.
    pub(super) revoked: Arc<AtomicBool>,
    #[cfg(unix)]
    rebind: Option<Arc<Grant>>,
    skipped: HashMap<NativePath, Reason>,
    retry: Option<(String, std::time::Instant)>,
    later: Option<Box<Later>>,
    attempts: usize,
    job: Option<Job>,
    state: &'static str,
    issue: Option<Reason>,
    dirty: bool,
}

impl Slot {
    fn new(index: Index) -> Self {
        Self {
            index: Arc::new(index),
            revoked: Arc::default(),
            #[cfg(unix)]
            rebind: None,
            skipped: HashMap::new(),
            retry: None,
            later: None,
            attempts: 0,
            job: None,
            state: "idle",
            issue: None,
            dirty: false,
        }
    }

    pub(super) fn blocking_issue(&self) -> Option<Reason> {
        self.issue.filter(|reason| {
            matches!(
                reason,
                Reason::Overlap
                    | Reason::Offline
                    | Reason::ReadTimeout
                    | Reason::PermissionLost
                    | Reason::SourceChanged
                    | Reason::NotDownloaded
            )
        })
    }

    /// The job's own files for a later read.
    fn later(&mut self) -> &mut Later {
        let id = &self.job.as_ref().unwrap().id;
        self.later
            .get_or_insert_with(|| Box::new(Later::new(id.clone())))
    }

    fn cancel(&mut self) {
        self.retry = None;
        if self
            .later
            .as_ref()
            .is_some_and(|later| later.has_interrupted())
        {
            self.state = "cancelled";
        }
        self.later = None;
        self.attempts = 0;
        if let Some(old) = self.job.take() {
            old.cancel.store(true, Ordering::Release);
            self.state = "cancelled";
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release);
        self.cancel();
    }
}

pub(crate) struct Library {
    pub(super) registry: Registry,
    pub(super) offers: super::offers::Offers,
    pub(super) damaged: bool,
    pub(crate) revision: u64,
    pub(super) folder_revision: u64,
    last_scan_notice: Option<std::time::Instant>,
    pub(super) published: Option<Arc<Snapshot>>,
    pub(super) incomplete: bool,
    pub(super) repair: bool,
    slots: HashMap<String, Slot>,
    // A replaced bookmark may still be used by a preparation that opened
    // the old grant. Do not keep it alive once that reader has gone away.
    retiring: Vec<std::sync::Weak<Grant>>,
    queue: VecDeque<String>,
    pub(super) running: bool,
    pub(super) writer: Arc<Mutex<()>>,
    pub(super) trial: Arc<AtomicBool>,
    search: std::sync::OnceLock<Arc<Snapshot>>,
    pub(super) access: u64,
    pub(super) visible: Arc<Mutex<Vec<String>>>,
    failed_covers: Arc<HashSet<String>>,
    last_busy: Option<std::time::Instant>,
    pub(crate) last_cover_issue: Option<&'static str>,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalLibrary")
            .field("sources", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl Library {
    fn empty(registry: Registry) -> Self {
        Self {
            registry,
            offers: Default::default(),
            slots: HashMap::new(),
            retiring: Vec::new(),
            queue: VecDeque::new(),
            running: false,
            writer: Arc::default(),
            search: Default::default(),
            access: 0,
            visible: Arc::default(),
            failed_covers: Arc::default(),
            last_busy: None,
            last_cover_issue: None,
            trial: Arc::default(),
            revision: 0,
            folder_revision: 0,
            last_scan_notice: None,
            published: None,
            damaged: false,
            incomplete: false,
            repair: false,
        }
    }

    pub(in crate::native_host) fn open(directory: &Path) -> Self {
        match Self::load(directory) {
            Ok(library) => library,
            Err(Reason::Damaged) if storage::reset(directory).is_ok() => Self::empty(Registry {
                allow_lan: false,
                archived: true,
                ..Registry::default()
            }),
            Err(_) => {
                // A read-only disk may delay quarantine. Fail closed for this
                // feature only, and retry on the next open.
                let mut library = Self::empty(Registry::default());
                library.registry.allow_lan = false;
                library.damaged = true;
                library
            }
        }
    }

    pub(super) fn load(directory: &Path) -> Result<Self, Reason> {
        let (registry, repair) = storage::recover(directory)?;
        let mut library = Self::empty(registry);
        // Revoking the last source can leave an on-disk table equal to
        // the defaults. It still needs a backup check and an orphan sweep.
        library.repair = repair || directory.join(storage::TABLE).is_file();
        let older = storage::OlderIndexes::default();
        let mut files = HashMap::<String, super::desktop::Version>::new();
        for root in &library.registry.roots {
            // A corrupt source must not invalidate another index or add
            // partial identities to the cross-source alias/capacity checks.
            let mut accept = |index: Index| {
                let mut added = HashMap::new();
                for entry in index.values() {
                    if let Some(key) = files.get(&entry.file_id) {
                        if !key.same_record(entry.version) {
                            return None;
                        }
                    } else if added
                        .insert(entry.file_id.clone(), entry.version)
                        .is_some_and(|key| !key.same_record(entry.version))
                        || files.len() + added.len() > MAX_VIDEOS
                    {
                        return None;
                    }
                }
                files.extend(added);
                Some(index)
            };
            let slot = match storage::load_index(directory, root)
                .ok()
                .and_then(&mut accept)
            {
                Some(index) => Slot::new(index),
                None => {
                    let previous = older.get(directory, root).and_then(accept);
                    storage::quarantine_index(directory, root);
                    library.incomplete = true;
                    let mut slot = Slot::new(previous.unwrap_or_default());
                    // A single-file index has exactly one row. A failed trial
                    // leaves it absent until the device comes back.
                    slot.dirty = root.grant.kind == Kind::Tree || !slot.index.is_empty();
                    slot
                }
            };
            for entry in slot.index.values() {
                entry.text(&root.grant);
            }
            library.slots.insert(root.root_id.clone(), slot);
        }
        Ok(library)
    }

    pub(super) fn disable(&mut self, root_id: &str, reason: Reason) {
        if let Some(slot) = self.slots.get_mut(root_id) {
            slot.cancel();
            if slot.issue != Some(reason) {
                self.published = None;
                self.revision += 1;
            }
            slot.issue = Some(reason);
            slot.state = "error";
            self.search.take();
        }
    }

    /// The internal state of every visible source, for the tests.
    #[cfg(test)]
    pub(super) fn list(&self) -> Value {
        let roots: Vec<_> = self
            .registry
            .roots
            .iter()
            .filter(|r| !r.private)
            .enumerate()
            .map(|(pos, root)| {
                let slot = &self.slots[&root.root_id];
                let later = slot.later.as_ref().filter(|later| later.has_interrupted());
                let count = |state| {
                    let issue = slot.blocking_issue();
                    let rows = slot.index.values();
                    rows.filter(|entry| entry.state(issue).0 == state).count()
                };
                let skipped = slot.skipped.keys().filter(|p| !slot.index.contains_key(*p));
                json!({
                    "root_id":root.root_id,"number":pos+1,"name":owner_name(&root.grant),
                    "state":slot.state,"reason":slot.issue,"scanned":slot.index.len(),
                    "available":count("available"),"failed":count("unavailable")+skipped.count(),
                    "job_id":slot.job.as_ref().map(|job| &job.id).or(later.map(|later| &later.id)),
                })
            })
            .collect();
        json!({"roots":roots})
    }

    /// A folder that was set aside at startup must not keep the others from
    /// being read again.
    pub(super) fn folder_ids(&self) -> Vec<String> {
        self.registry
            .roots
            .iter()
            .filter(|r| !r.private && r.grant.kind == Kind::Tree)
            .filter(|r| self.slots[&r.root_id].issue != Some(Reason::Overlap))
            .map(|r| r.root_id.clone())
            .collect()
    }

    pub(super) fn folders(&self, offset: usize) -> Result<Value, super::ApiError> {
        let mut folders = Vec::new();
        let mut bytes = 0;
        let mut count = 0;
        let mut updated_at = None;
        let mut total = 0;
        let mut unsupported = 0;
        for root in self
            .registry
            .roots
            .iter()
            .filter(|r| !r.private && r.grant.kind == Kind::Tree)
        {
            let slot = &self.slots[&root.root_id];
            let failed = slot
                .index
                .values()
                .filter(|e| e.result.unplayable())
                .count();
            count += slot.index.len();
            unsupported += failed;
            updated_at = updated_at.max(root.updated_at);
            total += 1;
            if total != offset + folders.len() + 1 || folders.len() >= 96 {
                continue;
            }
            let mut row = json!({"id":root.root_id,"name":owner_name(&root.grant),"count":slot.index.len(),"unsupported":failed,"updated_at":root.updated_at,"state":"ready"});
            if let Some(issue) = slot
                .blocking_issue()
                .or(slot.issue.filter(|r| *r == Reason::LocalMissing))
            {
                row["state"] = json!("unreadable");
                row["reason"] = json!(if issue == Reason::PermissionLost {
                    "permission"
                } else {
                    "unavailable"
                });
            }
            if super::api::fits(&mut bytes, &row) {
                folders.push(row);
            }
        }
        let next = offset + folders.len();
        let mut value = json!({"revision":self.folder_revision,"sharing":self.lan_enabled(),"count":count,"unsupported":unsupported,"updated_at":updated_at,"folders":folders,"has_more":next<total,"next_offset":(next<total).then_some(next)});
        if self.damaged
            || self.registry.archived
                && !self.registry.archive_acknowledged
                && self.registry.roots.is_empty()
        {
            value["notice"] = json!(if self.damaged { "disabled" } else { "archived" });
        }
        Ok(value)
    }

    fn changed(&mut self) {
        self.folder_revision += 1;
        self.revision += 1;
        self.published = None;
    }

    pub(super) fn scan_changed(&mut self, now: std::time::Instant, finished: bool) -> bool {
        // Ordinary progress is throttled until the final queued source.
        // A change in folder access resets the timer in finish().
        if (!finished || !self.queue.is_empty())
            && self.last_scan_notice.is_some_and(|last| {
                now.saturating_duration_since(last) < std::time::Duration::from_secs(5)
            })
        {
            return false;
        }
        self.last_scan_notice = Some(now);
        self.revision += 1;
        self.published = None;
        true
    }

    fn view(&self) -> &Arc<Snapshot> {
        self.search.get_or_init(|| Arc::new(Snapshot::new(self)))
    }

    pub(super) fn snapshot(&mut self) -> Arc<Snapshot> {
        self.view().clone()
    }

    pub(crate) fn cover_id(&self, file_id: &str, host: bool) -> Option<String> {
        if self.damaged || (!host && !self.lan_enabled()) {
            return None;
        }
        self.view().cover_id(file_id, host)
    }

    pub(super) fn cover_indexes(&self) -> Vec<Arc<Index>> {
        self.slots.values().map(|slot| slot.index.clone()).collect()
    }

    pub(super) fn private_indexes(&self) -> impl Iterator<Item = Arc<Index>> + '_ {
        self.roots()
            .filter(|(r, _)| r.private)
            .map(|(_, slot)| slot.index.clone())
    }

    pub(super) fn sources(
        &self,
    ) -> impl Iterator<Item = (Arc<Grant>, Arc<Index>, Option<Reason>)> + '_ {
        self.registry
            .roots
            .iter()
            .filter(|root| !root.private)
            .map(|root| {
                let slot = &self.slots[&root.root_id];
                (
                    root.grant.clone(),
                    slot.index.clone(),
                    slot.blocking_issue(),
                )
            })
    }

    #[cfg(test)]
    pub(super) fn set_test_probe(&mut self, result: super::probe::ProbeResult) {
        let slot = self.slots.values_mut().next().unwrap();
        let entry = Arc::make_mut(&mut slot.index).values_mut().next().unwrap();
        *entry = Arc::new(entry.revised(result, None));
    }

    #[cfg(test)]
    pub(super) fn publish_test_cover(&mut self, id: &str) {
        let slot = self.slots.values_mut().next().unwrap();
        let entry = Arc::make_mut(&mut slot.index).values_mut().next().unwrap();
        let mut updated = entry.revised(entry.result, entry.issue);
        updated.cover = Some(
            serde_json::from_value(json!({
                "algorithm":1,"sides":[null,null],"image":{"id":id,"digest":vec![0;32]}
            }))
            .unwrap(),
        );
        *entry = Arc::new(updated);
        self.search.take();
        self.scan_changed(std::time::Instant::now(), true);
    }

    pub(super) fn roots(&self) -> impl Iterator<Item = (&Root, &Slot)> {
        self.registry
            .roots
            .iter()
            .map(|root| (root, &self.slots[&root.root_id]))
    }

    pub(super) fn fat_folders(&self) -> Vec<Arc<Grant>> {
        #[cfg(target_os = "linux")]
        return self
            .registry
            .roots
            .iter()
            .map(|root| &root.grant)
            .filter(|grant| grant.kind == Kind::Tree && grant.key().fat())
            .cloned()
            .collect();
        #[cfg(not(target_os = "linux"))]
        Vec::new()
    }

    /// Scannable roots, including private files kept by the queue.
    pub(super) fn ids(&self) -> Vec<String> {
        self.roots()
            .filter(|(_, slot)| slot.issue != Some(Reason::Overlap))
            .map(|(root, _)| root.root_id.clone())
            .collect()
    }

    /// Idle sources with the answer their grant gave last.
    pub(super) fn answered(&self) -> Vec<(String, Arc<Grant>, Option<Reason>)> {
        self.registry
            .roots
            .iter()
            .filter(|root| self.slots[&root.root_id].job.is_none())
            .map(|root| {
                (
                    root.root_id.clone(),
                    root.grant.clone(),
                    self.slots[&root.root_id].blocking_issue(),
                )
            })
            .collect()
    }

    pub(super) fn knows(&self, object: super::desktop::Object) -> bool {
        self.registry
            .roots
            .iter()
            .any(|root| root.grant.key() == object)
            || self
                .slots
                .values()
                .any(|slot| slot.index.values().any(|e| e.version.object == object))
    }

    /// Every grant of a mobile system that a committed source still needs.
    /// Damaged records name none, which must not give all of them back.
    pub(super) fn tokens(&self) -> Option<Vec<String>> {
        (!self.damaged).then(|| {
            self.registry
                .roots
                .iter()
                .filter_map(|root| root.grant.document.as_ref())
                .map(|binding| binding.token.clone())
                .chain(
                    self.retiring
                        .iter()
                        .filter_map(|grant| grant.upgrade())
                        .filter_map(|grant| grant.document.as_ref().map(|d| d.token.clone())),
                )
                .chain(self.offers.tokens())
                .collect()
        })
    }

    // Only IDs obtained from an authorized snapshot reach this bounded
    // retry set. A failed read never synchronously opens a user's video.
    pub(super) fn retry_cover(&mut self, id: &str) {
        if self.failed_covers.len() < MAX_VIDEOS && !self.failed_covers.contains(id) {
            Arc::make_mut(&mut self.failed_covers).insert(id.to_owned());
        }
    }

    pub(super) fn schedule(&mut self, ids: &[String], job_id: &str) -> Result<(), Reason> {
        if ids.iter().any(|key| !self.slots.contains_key(key)) {
            return Err(Reason::LocalMissing);
        }
        if ids
            .iter()
            .any(|key| self.slots[key].issue == Some(Reason::Overlap))
        {
            return Err(Reason::Overlap);
        }
        let selected: HashSet<_> = ids.iter().collect();
        self.queue.retain(|key| !selected.contains(key));
        for key in ids {
            let slot = self.slots.get_mut(key).unwrap();
            slot.cancel();
            slot.job = Some(Job::new(job_id.into()));
            slot.state = "queued";
            self.queue.push_back(key.clone());
        }
        Ok(())
    }

    pub(super) fn next(&mut self) -> Option<Work> {
        self.next_at(std::time::Instant::now())
    }

    pub(super) fn foreground_at(&mut self, now: std::time::Instant) {
        self.last_busy = Some(now);
    }

    pub(super) fn next_at(&mut self, now: std::time::Instant) -> Option<Work> {
        if self.queue.is_empty() {
            for (key, slot) in &mut self.slots {
                if slot.retry.as_ref().is_some_and(|(_, when)| *when <= now) {
                    let (id, _) = slot.retry.take().unwrap();
                    slot.later = None;
                    slot.job = Some(Job::new(id));
                    self.queue.push_back(key.clone());
                }
            }
        }
        if self.queue.is_empty() {
            for (key, slot) in &mut self.slots {
                let Some(later) = &mut slot.later else {
                    continue;
                };
                let mut resume = None;
                if later.take(now, self.last_busy, &mut resume) {
                    let mut job = Job::new(later.id.clone());
                    job.resume = resume;
                    slot.job = Some(job);
                    if later.empty() {
                        slot.later = None;
                    }
                    self.queue.push_back(key.clone());
                    break;
                }
            }
        }
        while !self.queue.is_empty() {
            // Observe new files in every scheduled grant, including pending
            // single-file stability checks, before upgrading saved verdicts.
            let mut foreground = self.queue.iter().enumerate().filter_map(|(i, key)| {
                self.slots
                    .get(key)?
                    .job
                    .as_ref()
                    .filter(|job| !job.background)
                    .map(|_| i)
            });
            let next = foreground.next().unwrap_or(0);
            let defer_upgrades = foreground.next().is_some();
            let key = self.queue.remove(next)?;
            let Some(slot) = self.slots.get_mut(&key) else {
                continue;
            };
            let Some(job) = slot.job.as_mut() else {
                continue;
            };
            // A private selection is already bound to an exact version.
            // Even a writing retry must never enumerate a replacement.
            let root = self.registry.roots.iter().find(|r| r.root_id == key)?;
            let recheck = job.recheck.take().or_else(|| root.private.then_some(now));
            let resume = job.resume.take();
            job.settled = 0;
            let walk = recheck.is_none() && resume.is_none();
            if walk {
                slot.skipped.clear();
            }
            job.borrows_grants = walk && self.registry.roots.len() > 1;
            let cancel = job.cancel.clone();
            // Only the first walk may use the picker result. Neither a
            // restarted borrower nor a deferred upgrade can inherit it.
            #[cfg(target_os = "linux")]
            let reselected = std::mem::take(&mut job.reselected);
            let previous = slot.index.clone();
            slot.state = "scanning";
            let grant = root.grant.clone();
            #[cfg(unix)]
            let grant = slot.rebind.clone().unwrap_or(grant);
            let others = self
                .registry
                .roots
                .iter()
                .filter(|root| {
                    walk && !root.private
                        && root.root_id != key
                        && self.slots[&root.root_id].issue != Some(Reason::Overlap)
                })
                .filter_map(|root| {
                    let index = &self.slots[&root.root_id].index;
                    (!index.is_empty()).then(|| Other {
                        root_id: root.root_id.clone(),
                        grant: root.grant.clone(),
                        index: index.clone(),
                    })
                })
                .collect();
            return Some(Work {
                root_id: key,
                grant,
                previous,
                others,
                cancel,
                interrupt: Arc::default(),
                pause_started: Arc::default(),
                defer_upgrades,
                visible: self.visible.clone(),
                stored: Arc::default(),
                failed_covers: self.failed_covers.clone(),
                skip_covers: Arc::default(),
                recheck,
                resume,
                #[cfg(target_os = "linux")]
                reselected,
            });
        }
        self.running = self
            .slots
            .values()
            .any(|s| s.retry.is_some() || s.later.is_some());
        None
    }

    /// While a phone Host is away every job keeps its place. False if none waits.
    pub(super) fn rest(&mut self) -> bool {
        for key in &self.queue {
            if let Some(slot) = self.slots.get_mut(key).filter(|slot| slot.job.is_some()) {
                slot.state = "paused";
            }
        }
        !self.queue.is_empty()
            || self
                .slots
                .values()
                .any(|slot| slot.retry.is_some() || slot.later.is_some())
    }

    /// The same job starts again after the return. What it found so far stays,
    /// and of a list of files only those that are not settled are read again.
    /// False if nothing of that list is left, so that the job can finish.
    pub(super) fn postpone(
        &mut self,
        work: &Work,
        now: std::time::Instant,
    ) -> Result<bool, Reason> {
        let slot = self.current(work)?;
        let job = slot.job.as_mut().unwrap();
        // A targeted retry already carries its exact version. Copying a
        // private root's synthetic stability check back into the job would
        // make finish queue a fresh read even when the slow retry must wait.
        if work.resume.is_none() {
            job.recheck = work.recheck;
        }
        if let Some(resume) = &work.resume {
            // A slow file has used up its quiet time and waits for another.
            let (slow, rest): (Vec<_>, Vec<_>) = resume
                .iter()
                .skip(job.settled)
                .cloned()
                .partition(|retry| retry.slow());
            let left = !rest.is_empty();
            job.resume = left.then(|| Arc::new(rest));
            for retry in slow {
                slot.later().push(retry, now);
            }
            if !left {
                return Ok(false);
            }
        }
        slot.state = "paused";
        self.queue.push_front(work.root_id.clone());
        Ok(true)
    }

    #[cfg(test)]
    pub(super) fn settled(&self) -> usize {
        let jobs = self.slots.values().filter_map(|slot| slot.job.as_ref());
        jobs.map(|job| job.settled).sum()
    }

    fn current(&mut self, work: &Work) -> Result<&mut Slot, Reason> {
        self.slots
            .get_mut(&work.root_id)
            .filter(|slot| {
                slot.job.as_ref().is_some_and(|job| {
                    Arc::ptr_eq(&job.cancel, &work.cancel) && !job.cancel.load(Ordering::Acquire)
                })
            })
            .ok_or(Reason::SourceChanged)
    }

    pub(super) fn paused(&mut self, work: &Work, busy: bool) -> Result<(), Reason> {
        if busy {
            self.foreground_at(std::time::Instant::now());
        }
        self.current(work)?.state = if busy { "paused" } else { "scanning" };
        Ok(())
    }

    pub(super) fn merge(&mut self, work: &Work, batch: Batch) -> Result<(), Reason> {
        self.current(work)?;
        if !matches!(batch.changes[..], [Change::Settled(_)]) {
            self.search.take();
        }
        for change in batch.changes {
            match change {
                Change::Picture(..) => unreachable!("only a cover writer consumes picture bytes"),
                #[cfg(unix)]
                Change::Rebind(grant, index) => {
                    let slot = self.current(work)?;
                    // Capacity reclamation can win the race with revalidation.
                    // Retry on that newer committed view.
                    if !Arc::ptr_eq(&slot.index, &work.previous)
                        && index.keys().any(|path| !slot.index.contains_key(path))
                    {
                        return Err(Reason::SourceChanged);
                    }
                    slot.index = index;
                    slot.rebind = Some(grant);
                    slot.dirty = true;
                }
                Change::Skipped(skipped) => self.current(work)?.skipped = skipped,
                Change::Recheck(when) => {
                    self.current(work)?.job.as_mut().unwrap().recheck = Some(when);
                }
                Change::DeferUpgrades => {
                    self.current(work)?.job.as_mut().unwrap().background = true;
                }
                Change::Later(retry) => {
                    self.current(work)?
                        .later()
                        .push(*retry, std::time::Instant::now());
                }
                Change::Settled(count) => {
                    self.current(work)?.job.as_mut().unwrap().settled = count;
                }
                Change::CoverIssue(reason) => self.last_cover_issue = Some(reason),
                Change::RetryRead => {
                    self.current(work)?.job.as_mut().unwrap().retry_read = true;
                }
                Change::Put(entry) => {
                    let slot = self.slots.get_mut(&work.root_id).unwrap();
                    let index = Arc::make_mut(&mut slot.index);
                    if let Some(previous) =
                        index.insert(entry.locator.relative.clone(), entry.clone())
                        && let Some(key) = previous.image()
                        && entry.image() != Some(key)
                        && self.failed_covers.contains(&key.id)
                    {
                        Arc::make_mut(&mut self.failed_covers).remove(&key.id);
                    }
                    slot.dirty = true;
                }
                Change::Forget { root_id, path } => {
                    if let Some(slot) = self.slots.get_mut(&root_id)
                        && (root_id == work.root_id
                            || slot
                                .index
                                .get(&path)
                                .is_some_and(|e| e.issue == Some(Reason::LocalMissing)))
                    {
                        Arc::make_mut(&mut slot.index).remove(&path);
                        slot.dirty = true;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn scan_write(&mut self, work: &Work) -> Result<Option<Write>, Reason> {
        let current = self.current(work)?.job.as_ref().unwrap();
        if work.grant.kind == Kind::Files {
            let batch = current.id.clone();
            // One publication after the final single-file observation,
            // including the shared settling pass of a multiselection.
            if current.recheck.is_some()
                || self.queue.iter().any(|key| {
                    self.slots
                        .get(key)
                        .and_then(|s| s.job.as_ref())
                        .is_some_and(|j| j.id == batch)
                })
            {
                return Ok(None);
            }
        }
        if work.grant.kind == Kind::Tree {
            let mut write = self.snapshot_write();
            let root = write
                .tx
                .next
                .roots
                .iter_mut()
                .find(|r| r.root_id == work.root_id)
                .ok_or(Reason::LocalMissing)?;
            let updated_at = Some(crate::native_host::now() as u64);
            if root.updated_at == updated_at && !write.entries.iter().any(|(_, _, dirty)| *dirty) {
                return Ok(None);
            }
            root.updated_at = updated_at;
            return Ok(Some(write));
        }
        Ok(self.checkpoint())
    }

    // Also used between batches, while paused and when the Host retires.
    // Only entries already accepted under the current grant can be saved.
    pub(super) fn checkpoint(&self) -> Option<Write> {
        self.slots
            .values()
            .any(|slot| slot.dirty)
            .then(|| self.snapshot_write())
    }

    pub(super) fn finish(&mut self, work: &Work, result: Result<(), Reason>) -> Result<(), Reason> {
        if work.grant.kind == Kind::Files
            && let Err(reason) = result
        {
            self.current(work)?;
            self.last_cover_issue = Some(reason.code());
        }
        let slot = self.current(work)?;
        if result.is_ok()
            && slot
                .job
                .as_ref()
                .is_some_and(|j| j.recheck.is_some() || work.defer_upgrades && j.background)
        {
            slot.job.as_mut().unwrap().borrows_grants = false;
            slot.state = "queued";
            self.queue.push_back(work.root_id.clone());
            return Ok(());
        }
        let job = slot.job.take().unwrap();
        if result.is_err() {
            slot.later = None;
            slot.retry = None;
        }
        let writing = result == Err(Reason::Writing)
            || result.is_ok()
                && slot.retry.is_none()
                && (slot
                    .index
                    .values()
                    .any(|e| e.issue == Some(Reason::Writing))
                    || slot
                        .skipped
                        .values()
                        .any(|reason| *reason == Reason::Writing));
        // A single grant has no directory walk to protect. Opening or
        // rechecking its descriptor can fail before any batch is staged.
        let single_read =
            work.grant.kind == Kind::Files && result.is_err_and(Reason::temporary_read);
        let delays: &[u64] = if (job.retry_read && result.is_ok()) || single_read {
            &[10, 30, 90]
        } else if writing {
            &[3, 10, 30, 90]
        } else {
            &[]
        };
        if let Some(delay) = delays.get(slot.attempts) {
            slot.retry = Some((
                job.id,
                std::time::Instant::now() + std::time::Duration::from_secs(*delay),
            ));
            slot.attempts += 1;
        }
        let issue_changed = slot.issue != result.err();
        slot.issue = result.err();
        slot.state = match slot.issue {
            None if slot
                .later
                .as_ref()
                .is_some_and(|later| later.has_interrupted()) =>
            {
                "queued"
            }
            None => "idle",
            Some(Reason::Offline) => "offline",
            Some(Reason::PermissionLost) => "permission_lost",
            Some(_) => "error",
        };
        // The worker publishes immediately after finish. Permission and
        // connectivity transitions must bypass the progress throttle even
        // while another directory is waiting.
        if issue_changed {
            self.last_scan_notice = None;
        }
        self.search.take();
        Ok(())
    }

    /// A scan can use a different source to verify a hard link. Retire that
    /// work just like the source's own scan, then resume from the committed
    /// batches with a fresh grant set. Keep the caller's cancellation ID.
    fn restart_borrowers(&mut self) {
        for (key, slot) in &mut self.slots {
            if let Some(job) = &mut slot.job
                && job.borrows_grants
            {
                job.cancel.store(true, Ordering::Release);
                job.cancel = Arc::default();
                job.borrows_grants = false;
                slot.state = "queued";
                self.queue.push_front(key.clone());
            }
        }
    }

    pub(super) fn remove(&mut self, dir: &Path, root_id: &str) -> Result<(), Reason> {
        let mut tx = Transaction::new(&self.registry);
        tx.remove(root_id)?;
        self.registry = tx.publish(dir, &self.registry)?;
        self.slots.remove(root_id);
        self.queue.retain(|key| key != root_id);
        self.restart_borrowers();
        self.changed();
        self.access += 1;
        self.search.take();
        Ok(())
    }

    pub(super) fn set_allow_lan(&mut self, dir: &Path, enabled: bool) -> Result<(), Reason> {
        if enabled != self.registry.allow_lan {
            let mut tx = Transaction::new(&self.registry);
            tx.next.allow_lan = enabled;
            self.registry = tx.publish(dir, &self.registry)?;
            self.changed();
            self.access += 1;
        }
        Ok(())
    }

    // Commit the verified mount identity with the rows it describes.
    // Keep the old registry unchanged until publication succeeds.
    fn with_remounts(&self, tx: Transaction) -> Transaction {
        #[cfg(unix)]
        {
            let mut tx = tx;
            for root in &mut tx.next.roots {
                if let Some(grant) = &self.slots[&root.root_id].rebind {
                    root.grant = grant.clone();
                }
            }
            tx
        }
        #[cfg(windows)]
        tx
    }

    pub(super) fn snapshot_write(&self) -> Write {
        Write {
            current: self.registry.clone(),
            tx: self.with_remounts(Transaction::new(&self.registry)),
            entries: self
                .slots
                .iter()
                .map(|(key, slot)| (key.clone(), slot.index.clone(), slot.dirty))
                .collect(),
        }
    }

    pub(super) fn commit_write(&mut self, write: Saved) {
        self.registry = write.registry;
        for (key, index, _) in write.entries {
            let slot = self
                .slots
                .get_mut(&key)
                .expect("writer excludes topology changes");
            slot.index = index;
            #[cfg(unix)]
            {
                slot.rebind = None;
            }
            slot.dirty = false;
        }
        self.search.take();
    }

    #[cfg(test)]
    pub(super) fn touch(&mut self) {
        self.slots.values_mut().for_each(|slot| slot.dirty = true);
    }

    #[cfg(test)]
    pub(super) fn save_scan(&mut self, dir: &Path, work: &Work) -> Result<usize, Reason> {
        let Some(write) = self.scan_write(work)? else {
            return Ok(0);
        };
        let saved = write.save(dir)?.expect("dirty scan");
        let count = saved.entries.len();
        self.commit_write(saved);
        Ok(count)
    }
}

/// A single writer serializes grants, sharing and generation-checked batches.
/// Clone only references under the AppState lock. Copy-on-write, serialization
/// and the large immutable index writes take place after releasing that lock.
pub(super) struct Write {
    current: Registry,
    tx: Transaction,
    entries: Vec<(String, Arc<Index>, bool)>,
}

pub(super) struct Saved {
    registry: Registry,
    entries: Vec<(String, Arc<Index>, bool)>,
}

impl Write {
    pub(super) fn rows_to_save(&self) -> usize {
        self.entries
            .iter()
            .filter(|(_, _, dirty)| *dirty)
            .map(|(_, index, _)| index.len())
            .sum()
    }

    // The single writer protects both generations and the in-memory commit.
    // No AppState lock across encoding, sync, rename or reclamation.
    pub(super) fn save(mut self, dir: &Path) -> Result<Option<Saved>, Reason> {
        self.entries.retain(|(_, _, dirty)| *dirty);
        if self.entries.is_empty() && self.current == self.tx.next {
            return Ok(None);
        }
        for (key, index, _) in &self.entries {
            self.tx.index(dir, key, index)?;
        }
        Ok(Some(Saved {
            registry: self.tx.publish(dir, &self.current)?,
            entries: self.entries,
        }))
    }
}

fn owner_name(grant: &Grant) -> String {
    use bilikara_rust::local_library::{MAX_LABEL, split_name, valid_label};
    let leaf = grant
        .path
        .0
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let leaf: String = bilikara_rust::local_library::display_text(&leaf)
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL)
        .collect();
    let name = match grant.kind {
        Kind::Tree => &leaf,
        Kind::Files => split_name(&leaf).map_or("", |(title, _)| title),
    };
    let name = bilikara_rust::local_library::display_text(name);
    if valid_label(&name) {
        name.into_owned()
    } else {
        String::new()
    }
}

#[derive(Clone, Default)]
pub(super) struct Registration {
    pub(super) file_version: Option<super::desktop::Version>,
    pub(super) grants: Vec<Grant>,
    #[cfg(target_os = "linux")]
    moved_from: Option<Arc<Grant>>,
}

impl Registration {
    // Called on the bounded trial thread, outside AppState and writer locks.
    // Two mounted cards may share a serial and the same folder layout.
    pub(super) fn checked(
        grants: Vec<Grant>,
        folders: &[Arc<Grant>],
        cancel: &AtomicBool,
    ) -> Result<Self, Reason> {
        #[cfg(not(target_os = "linux"))]
        let _ = (folders, cancel);
        #[cfg(target_os = "linux")]
        let mut moved_from = None;
        #[cfg(target_os = "linux")]
        if let [picked] = grants.as_slice()
            && picked.kind == Kind::Tree
            && picked.document.is_none()
            && picked.key().fat()
            && !folders
                .iter()
                .any(|old| old.path == picked.path && old.same_fat_folder(picked))
        {
            for old in folders.iter().filter(|old| old.same_fat_folder(picked)) {
                if cancel.load(Ordering::Acquire) {
                    return Err(Reason::Offline);
                }
                if old.fat_folder_present()? {
                    continue;
                }
                if moved_from.replace(old.clone()).is_some() {
                    return Err(Reason::SourceChanged);
                }
            }
        }
        Ok(Self {
            file_version: None,
            grants,
            #[cfg(target_os = "linux")]
            moved_from,
        })
    }
}

/// Both Add Folder and Grant Access Again are explicit choices. A reused
/// inode must never cause either to replace a different registered folder.
#[cfg(target_os = "linux")]
fn picked_fat_folder(
    registry: &Registry,
    grant: &Grant,
    by_object: Option<usize>,
    moved_from: Option<&Arc<Grant>>,
) -> Result<Option<usize>, Reason> {
    if grant.kind != Kind::Tree || grant.document.is_some() || !grant.key().fat() {
        return Ok(None);
    }
    let mut matching = registry.roots.iter().enumerate().filter(|(_, root)| {
        // Only the immutable grant actually checked on the trial thread
        // can move. A concurrent replacement cannot borrow its result.
        if let Some(previous) = moved_from {
            return Arc::ptr_eq(previous, &root.grant);
        }
        root.grant.path == grant.path
            && (root.grant.same_live_grant(grant) || root.grant.same_fat_folder(grant))
    });
    let selected = matching.next();
    if matching.next().is_some()
        || (moved_from.is_some() && selected.is_none())
        || by_object.is_some_and(|i| selected.is_none_or(|(j, _)| i != j))
    {
        return Err(Reason::SourceChanged);
    }
    Ok(selected.map(|(i, _)| i))
}

/// Trial opens and overlap checks must already have completed. Nothing
/// fallible after publication may turn a committed selection into a failure.
pub(super) fn register(
    app: &mut AppState,
    dir: &Path,
    prepared: Registration,
) -> Result<Value, Reason> {
    let grants = prepared.grants;
    if grants.is_empty() {
        return Err(Reason::InvalidRequest);
    }
    let library = app.local_library()?;
    let mut tx = Transaction::new(&library.registry);
    let mut keys: HashMap<_, _> = tx
        .next
        .roots
        .iter()
        .enumerate()
        .map(|(i, r)| (r.grant.key(), i))
        .collect();
    let mut ids = Vec::new();
    let mut selected = HashSet::new();
    let mut retired = HashSet::new();
    let mut rebound = false;
    #[cfg(target_os = "linux")]
    let mut reselected = None;
    let job_id = id()?;
    for grant in grants {
        if !selected.insert(grant.key()) {
            continue;
        }
        #[cfg(target_os = "linux")]
        if let Some(&i) = keys.get(&grant.key()) {
            tx.next.roots[i].grant.confirm_trial(&grant);
        }
        #[cfg(target_os = "linux")]
        if let Some(i) = picked_fat_folder(
            &tx.next,
            &grant,
            keys.get(&grant.key()).copied(),
            prepared.moved_from.as_ref(),
        )? {
            // The choice authorizes the new handle, not reuse of any file.
            // Keep the prior index as evidence for the cancellable worker.
            let root = &mut tx.next.roots[i];
            if !root.grant.same_live_grant(&grant) {
                root.grant = Arc::new(grant);
                rebound = true;
            }
            reselected = Some(root.root_id.clone());
            ids.push(root.root_id.clone());
            continue;
        }
        if let Some(&i) = keys.get(&grant.key()) {
            let key = tx.next.roots[i].root_id.clone();
            if *tx.next.roots[i].grant != grant {
                rebound = true;
                if tx.reauthorize(i, grant) {
                    retired.insert(key.clone());
                }
            }
            ids.push(key);
            continue;
        }
        if tx.next.roots.len() >= MAX_VIDEOS {
            return Err(Reason::TooManyFiles);
        }
        let root_id = id()?;
        keys.insert(grant.key(), tx.next.roots.len());
        tx.next.roots.push(Root {
            root_id: root_id.clone(),
            private: false,
            updated_at: None,
            grant: Arc::new(grant),
            index_id: None,
        });
        ids.push(root_id);
    }
    app.enable_local_library()?;
    let library = app.local_library()?;
    library.registry = tx.publish(dir, &library.registry)?;
    if rebound {
        library.restart_borrowers();
    }
    for key in &ids {
        if retired.contains(key) {
            library.slots.remove(key);
        }
        let slot = library
            .slots
            .entry(key.clone())
            .or_insert_with(|| Slot::new(Index::new()));
        // The picker has just verified access to this root. The scan
        // will publish a new issue if the volume disappears again.
        if slot.blocking_issue().is_some() || slot.issue == Some(Reason::LocalMissing) {
            slot.issue = None;
        }
        #[cfg(unix)]
        {
            slot.rebind = None;
        }
    }
    library.search.take();
    // A formerly visible child directory may now itself be a private root.
    library.access += 1;
    library.changed();
    library.schedule(&ids, &job_id)?;
    #[cfg(target_os = "linux")]
    if let Some(key) = reselected {
        let slot = library.slots.get_mut(&key).expect("selected root");
        slot.job.as_mut().expect("scheduled scan").reselected = true;
    }
    Ok(json!({"root_ids":ids,"job_id":job_id}))
}

impl Library {
    pub(super) fn reap_bookmarks(&mut self) -> (bool, bool) {
        let before = self.retiring.len();
        self.retiring.retain(|grant| grant.strong_count() != 0);
        (before != self.retiring.len(), !self.retiring.is_empty())
    }

    pub(super) fn is_private(&self, file_id: &str) -> bool {
        self.registry.roots.iter().any(|r| {
            r.private
                && self.slots[&r.root_id]
                    .index
                    .values()
                    .any(|e| e.file_id == file_id)
        })
    }

    pub(super) fn has_private(&self) -> bool {
        self.registry.roots.iter().any(|r| r.private)
    }

    fn queue_frame(&mut self, key: String, rebound: bool) {
        let slot = self.slots.get_mut(&key).unwrap();
        if slot.issue == Some(Reason::Overlap) || (!rebound && slot.job.is_some()) {
            return;
        }
        slot.cancel();
        slot.issue = None;
        // Explicit reselection may revisit a negative result. Startup and
        // automatic retries retain it; a successful image is never reset.
        if slot
            .index
            .values()
            .any(|e| e.cover.is_some() && e.image().is_none())
        {
            for entry in Arc::make_mut(&mut slot.index).values_mut() {
                let mut fresh = entry.revised(entry.result, entry.issue);
                fresh.cover = None;
                *entry = Arc::new(fresh);
            }
        }
        slot.job = Some(Job::new(key.clone()));
        slot.state = "queued";
        self.queue.retain(|queued| queued != &key);
        self.queue.push_back(key);
    }

    pub(super) fn release_private(
        &mut self,
        dir: &Path,
        keep: &HashSet<String>,
    ) -> Result<bool, Reason> {
        let obsolete: HashSet<_> = self
            .registry
            .roots
            .iter()
            .filter(|r| {
                r.private
                    && !self.slots[&r.root_id]
                        .index
                        .values()
                        .any(|e| keep.contains(&e.file_id))
            })
            .map(|r| r.root_id.clone())
            .collect();
        if obsolete.is_empty() {
            return Ok(false);
        }
        let mut tx = Transaction::new(&self.registry);
        tx.next.roots.retain(|r| !obsolete.contains(&r.root_id));
        self.registry = tx.publish(dir, &self.registry)?;
        self.slots.retain(|key, _| !obsolete.contains(key));
        self.queue.retain(|key| !obsolete.contains(key));
        self.access += 1;
        self.search.take();
        Ok(true)
    }
}

/// A single selection is ready for admission without a tree walk. Use the
/// version sampled on the picker reader, then recheck on every cache open.
pub(super) fn register_file(
    app: &mut AppState,
    dir: &Path,
    mut prepared: Registration,
) -> Result<Value, Reason> {
    let grant = prepared
        .grants
        .pop()
        .filter(|g| g.kind == Kind::Files)
        .ok_or(Reason::InvalidRequest)?;
    let version = prepared.file_version.ok_or(Reason::InvalidRequest)?;
    let library = app.local_library()?;
    let mut tx = Transaction::new(&library.registry);
    let existing = tx
        .next
        .roots
        .iter_mut()
        .find(|r| r.grant.key() == grant.key());
    if let Some(root) = existing {
        let old = library.slots[&root.root_id]
            .index
            .values()
            .find(|e| e.version == version)
            .ok_or(Reason::SourceChanged)?;
        let reply = json!({"device_id":super::query::DEVICE,"file_id":old.file_id});
        if !root.private {
            return Ok(reply);
        }
        let key = root.root_id.clone();
        let rebound = *root.grant != grant;
        if rebound {
            // Publish a fresh bookmark for future opens without replacing
            // the slot, cancelling its readers or resetting probe results.
            let previous = Arc::downgrade(&root.grant);
            let mobile = root.grant.document.is_some();
            root.grant = Arc::new(grant);
            library.registry = tx.publish(dir, &library.registry)?;
            if mobile && previous.strong_count() != 0 {
                library.retiring.push(previous);
            }
        }
        library.queue_frame(key, rebound);
        return Ok(reply);
    }
    if tx.next.roots.len() >= MAX_VIDEOS
        || library.slots.values().map(|s| s.index.len()).sum::<usize>() >= MAX_VIDEOS
    {
        return Err(Reason::TooManyFiles);
    }
    let root_id = id()?;
    let file_id = id()?;
    tx.next.roots.push(Root {
        root_id: root_id.clone(),
        grant: Arc::new(grant),
        private: true,
        updated_at: None,
        index_id: None,
    });
    let reply = json!({"device_id":super::query::DEVICE,"file_id":file_id});
    let locator = super::desktop::Locator::whole();
    let index = Index::from([(
        locator.relative.clone(),
        Arc::new(storage::Entry {
            locator,
            version,
            file_id,
            issue: None,
            result: super::probe::ProbeResult::Checking,
            probe_version: None,
            cover: None,
            display: Default::default(),
        }),
    )]);
    app.enable_local_library()?;
    let library = app.local_library()?;
    tx.index(dir, &root_id, &index)?;
    let notice = library.registry.archived && !library.registry.archive_acknowledged;
    library.registry = tx.publish(dir, &library.registry)?;
    library.slots.insert(root_id.clone(), Slot::new(index));
    library.queue_frame(root_id, false);
    if notice {
        library.changed();
    }
    Ok(reply)
}
