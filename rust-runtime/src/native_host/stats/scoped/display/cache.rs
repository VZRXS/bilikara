// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Per-Host public metadata and budget. No AppState access or account keys.
//! Only active HTTP requests can initiate a lookup.
use super::*;
use std::{
    fs,
    io::{Read as _, Write as _},
};

const LIMIT: usize = 512;
const TTL: u64 = 30 * 86400;
const FILE: &str = ".stats-song-display.json";
const TEMP: &str = ".stats-song-display.tmp";

#[cfg(test)]
mod tests;

#[derive(serde::Serialize, serde::Deserialize)]
struct Entry {
    fetched: u64,
    song: DisplaySong,
}
type Entries = BTreeMap<String, Entry>;

#[derive(Default)]
struct State {
    public: Option<Entries>,
    misses: BTreeMap<String, Instant>,
    retries: std::collections::VecDeque<String>,
    next: Option<Instant>,
    failures: u8,
    generation: u64,
}

#[derive(Default)]
pub(in crate::native_host) struct Cache {
    state: Mutex<State>,
    // A second page must not wait for, or line up behind, upstream I/O.
    lookup: Mutex<()>,
}

fn prune<T: Ord + Copy, V>(entries: &mut BTreeMap<String, V>, stamp: impl Fn(&V) -> T) {
    while entries.len() > LIMIT {
        let oldest = entries
            .iter()
            .min_by_key(|(_, v)| stamp(v))
            .unwrap()
            .0
            .clone();
        entries.remove(&oldest);
    }
}

fn read(root: &Path, now: u64) -> Option<Entries> {
    let file = root.join(FILE);
    if !file.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    fs::File::open(file)
        .ok()?
        .take(8 * 1024 * 1024)
        .read_to_end(&mut data)
        .ok()?;
    let mut entries: Entries = serde_json::from_slice(&data).ok()?;
    if entries.len() > LIMIT {
        return None;
    }
    entries.retain(|id, e| {
        if !valid(id) || e.fetched > now || now - e.fetched >= TTL {
            return false;
        }
        let mut clean = DisplaySong::default();
        clean.fill(&e.song.title, &e.song.owner, &e.song.cover);
        e.song = clean;
        !e.song.title.is_empty() && e.song.title != *id
    });
    Some(entries)
}

fn write(root: &Path, entries: &Entries) -> std::io::Result<()> {
    let temp = root.join(TEMP);
    let mut output = fs::File::create_new(&temp)?;
    let result = (|| {
        output.write_all(&serde_json::to_vec(entries)?)?;
        drop(output);
        fs::rename(&temp, root.join(FILE))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

impl State {
    fn refresh(&mut self, root: &Path) {
        let now = now() as u64;
        let entries = self.public.get_or_insert_with(|| {
            let _ = fs::remove_file(root.join(TEMP));
            read(root, now).unwrap_or_default()
        });
        entries.retain(|_, e| e.fetched <= now && now - e.fetched < TTL);
        self.misses.retain(|_, until| *until > Instant::now());
    }

    fn delay(&self) -> u64 {
        self.next.map_or(0, |t| {
            t.saturating_duration_since(Instant::now())
                .as_nanos()
                .div_ceil(1_000_000) as u64
        })
    }

    fn store(&mut self, root: &Path, bv: &str, result: ResultKind) -> Option<Option<DisplaySong>> {
        let now = Instant::now();
        self.retries.retain(|id| id != bv);
        if matches!(result, ResultKind::Retry | ResultKind::Limited) {
            if self.retries.len() == LIMIT {
                self.retries.pop_front();
            }
            self.retries.push_back(bv.to_owned());
            let floor = if matches!(result, ResultKind::Limited) {
                60
            } else {
                30
            };
            let seconds = (floor << self.failures).min(300);
            self.failures = (self.failures + 1).min(4);
            self.next = Some(now + Duration::from_secs(seconds));
            return None;
        }
        self.failures = 0;
        if let ResultKind::Found(song) = result {
            let entries = self.public.get_or_insert_with(Default::default);
            entries.insert(
                bv.to_owned(),
                Entry {
                    fetched: crate::native_host::now() as u64,
                    song: song.clone(),
                },
            );
            prune(entries, |e| e.fetched);
            // This is a disposable cache. A read-only or full disk must not
            // turn an otherwise successful lookup into a failed summary.
            let _ = write(root, entries);
            Some(Some(song))
        } else {
            self.misses
                .insert(bv.to_owned(), now + Duration::from_secs(3600));
            prune(&mut self.misses, |until| *until);
            Some(None)
        }
    }
}

impl Cache {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub(in crate::native_host) fn clear(&self, root: &Path) {
        let mut state = self.state();
        state.public = Some(Default::default());
        state.misses.clear();
        state.retries.clear();
        state.generation = state.generation.wrapping_add(1);
        for name in [FILE, TEMP] {
            let _ = fs::remove_file(root.join(name));
        }
    }

    pub(in crate::native_host::stats::scoped) fn hints(
        &self,
        root: &Path,
        dir: &Path,
        value: &mut Value,
    ) -> Hints {
        self.collect_hints(root, value, |visit| {
            crate::gatcha_repository::loaded_songs(&library::paths(dir), visit);
        })
    }

    fn collect_hints(
        &self,
        root: &Path,
        value: &mut Value,
        personal: impl FnOnce(&mut dyn FnMut(&str, &Value, bool)),
    ) -> Hints {
        let mut hints = Hints::new();
        projection::visit(value, |_, id| {
            hints
                .entry(id.to_owned())
                .or_insert_with(|| Some(DisplaySong::default()));
        });
        if hints.is_empty() {
            return hints;
        }
        let mut expired_ids = BTreeSet::new();
        personal(&mut |id, row, expired| {
            let Some(slot) = hints.get_mut(id) else {
                return;
            };
            if expired {
                expired_ids.insert(id.to_owned());
            } else if let Some(song) = slot {
                let title = text(&row["title"]);
                song.fill(
                    if title.trim() == id { "" } else { title },
                    text(&row["owner_name"]),
                    text(&row["cover_url"]),
                );
            }
        });
        let mut state = self.state();
        state.refresh(root);
        for id in expired_ids {
            state
                .misses
                .entry(id)
                .or_insert_with(|| Instant::now() + Duration::from_secs(3600));
        }
        prune(&mut state.misses, |until| *until);
        for (id, slot) in &mut hints {
            if let Some(song) = slot
                && let Some(e) = state.public.as_ref().and_then(|m| m.get(id))
            {
                song.fill(&e.song.title, &e.song.owner, &e.song.cover);
            }
        }
        hints
    }

    pub(super) fn resolve(
        &self,
        root: &Path,
        ids: &[String],
        ranked: &mut Hints,
        fetch: impl FnOnce(&str) -> ResultKind,
    ) -> u64 {
        let Ok(_permit) = self.lookup.try_lock() else {
            return 1000;
        };
        let mut state = self.state();
        state.refresh(root);
        // Another page may have completed a lookup since our admission.
        let mut candidates = Vec::new();
        for id in ids {
            if matches!(ranked.get(id), Some(Some(song)) if song.title.is_empty()) {
                if state.misses.contains_key(id) {
                    ranked.insert(id.clone(), None);
                } else if let Some(e) = state.public.as_ref().and_then(|m| m.get(id)) {
                    ranked.insert(id.clone(), Some(e.song.clone()));
                } else {
                    candidates.push(id);
                }
            }
        }
        // Keep request order among fresh IDs, then rotate the oldest
        // transient failures first. One bad video must not starve the panel.
        let Some(bv) = candidates
            .into_iter()
            .min_by_key(|id| state.retries.iter().position(|failed| failed == *id))
        else {
            return 0;
        };
        let delay = state.delay();
        if delay > 0 {
            return delay;
        }
        let generation = state.generation;
        state.next = Some(Instant::now() + Duration::from_secs(1));
        drop(state);
        let result = fetch(bv);
        let mut state = self.state();
        // Clearing the cache invalidates a late write, not what the answer says
        // about the provider: a refusal still waits, an answer ends the waits.
        if state.generation != generation
            && !matches!(result, ResultKind::Retry | ResultKind::Limited)
        {
            state.failures = 0;
        } else if let Some(slot) = state.store(root, bv, result) {
            ranked.insert(bv.clone(), slot);
        }
        state.delay()
    }
}
