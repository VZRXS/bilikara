// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! v5 only. Keep the manifest's nine fields, with a typed tuple per UID
//! inside each of the two account records. Boundaries do not depend on the
//! encoded length of earlier fields. Cache names, never unverified bytes.
use super::*;
use crate::app_state::{
    stats_v2::{self as stats, Store},
    user_sync as legacy,
};
use std::{collections::VecDeque, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record<S, T> {
    accounts: BTreeMap<String, T>,
    state: S,
}
type LegacyParts = (Vec<legacy::Song>, VecDeque<legacy::Rows>, legacy::Account);
type Outbox = (Vec<stats::Batch>, Vec<stats::Batch>);
type PrivateParts = (
    Arc<BTreeMap<String, stats::Event>>,
    Vec<Vec<stats::Event>>,
    Outbox,
    stats::Account,
);

pub(super) fn decode_legacy(bytes: &[u8]) -> Option<legacy::Store> {
    let Record {
        accounts,
        mut state,
    }: Record<legacy::Store, LegacyParts> = serde_json::from_slice(bytes).ok()?;
    if !state.accounts.is_empty() {
        return None;
    }
    for (uid, (songs, sealed, mut a)) in accounts {
        if !a.view.songs.is_empty() || !a.sealed.is_empty() {
            return None;
        }
        a.view.songs = songs;
        a.sealed = sealed;
        state.accounts.insert(uid, Arc::new(a));
    }
    Some(state)
}

pub(super) fn decode_stats(bytes: &[u8], layouts: &mut Layouts) -> Option<Store> {
    let Record {
        accounts,
        mut state,
    }: Record<Store, PrivateParts> = serde_json::from_slice(bytes).ok()?;
    if !state.accounts.is_empty() {
        return None;
    }
    for (uid, (confirmed, draft, (sealed, awaiting), mut a)) in accounts {
        if !a.confirmed.is_empty()
            || !a.draft.is_empty()
            || !a.sealed.is_empty()
            || !a.awaiting_pull.is_empty()
        {
            return None;
        }
        a.confirmed = confirmed;
        let mut pages = Vec::new();
        for (i, rows) in draft.into_iter().enumerate() {
            if rows.len() > PAGE_SIZE || (i != 0 && rows.is_empty()) {
                return None;
            }
            let mut ids = Vec::with_capacity(rows.len());
            for row in rows {
                let id = row.event_id.clone();
                if a.draft.insert(id.clone(), row).is_some() {
                    return None;
                }
                ids.push(id);
            }
            pages.push(Page {
                ids: Arc::new(ids),
                files: Vec::new(),
            });
        }
        if pages.is_empty() || pages.len() > page_limit(a.draft.len()) {
            return None;
        }
        layouts.insert(uid.clone(), pages);
        a.sealed = sealed;
        a.awaiting_pull = awaiting;
        state.accounts.insert(uid, Arc::new(a));
    }
    Some(state)
}

#[derive(Default, Debug, PartialEq, Eq, Clone)]
pub(crate) struct Parts {
    pub first: bool,
    pub window: Vec<String>,
    pub pending: Vec<String>,
    pub outbox: Vec<String>,
    pub metadata: Vec<String>,
}

// A page's membership and order are durable. Reconstruct them on open even
// before the first write so repair can reproduce the original digest.
const PAGE_SIZE: usize = 64;
fn page_limit(rows: usize) -> usize {
    (2 * rows.div_ceil(PAGE_SIZE)).max(1)
}

#[derive(Default, Debug, Clone)]
pub(super) struct Page {
    ids: Arc<Vec<String>>,
    files: Vec<String>,
}
pub(super) type Layouts = BTreeMap<String, Vec<Page>>;

fn draft_pages(
    a: &stats::Account,
    old: Option<&stats::Account>,
    layout: Option<&Vec<Page>>,
) -> Vec<Page> {
    let mut pages = layout.cloned().unwrap_or_default();
    if let Some(old) = old.filter(|_| !pages.is_empty()) {
        // Keep the first page even if empty: it carries the opening bracket.
        // All subsequent pages have the same prefix, so whole pages can go.
        let mut first = true;
        pages.retain_mut(|page| {
            if page
                .ids
                .iter()
                .any(|id| old.draft.get(id) != a.draft.get(id))
            {
                page.files.clear();
                Arc::make_mut(&mut page.ids).retain(|id| a.draft.contains_key(id));
            }
            let keep = first || !page.ids.is_empty();
            first = false;
            keep
        });
    }
    let pack = pages.is_empty();
    if pack {
        pages.push(Page::default());
    }
    for id in a.draft.keys() {
        if !pack && old.is_some_and(|o| o.draft.contains_key(id)) {
            continue;
        }
        if pages.last().unwrap().ids.len() == PAGE_SIZE {
            pages.push(Page::default());
        }
        let tail = pages.last_mut().unwrap();
        tail.files.clear();
        Arc::make_mut(&mut tail.ids).push(id.clone());
    }
    if pages.len() > page_limit(a.draft.len()) {
        return draft_pages(a, None, None);
    }
    pages
}

#[derive(Default, Debug, Clone)]
pub(crate) struct Index {
    pub(super) layouts: Layouts,
    pub user_sync: BTreeMap<String, Parts>,
    pub accounts: BTreeMap<String, Parts>,
}

struct Writer<'a> {
    db: &'a NativeHostStorage,
    directory: &'a Path,
    reused: &'a mut Vec<String>,
    files: Vec<String>,
}

fn invalid(_: serde_json::Error) -> NativeStorageError {
    NativeStorageError::new("native_storage_write", "Cannot serialize account records")
}

impl Writer<'_> {
    fn prefix(&self, uid: &str) -> Result<Vec<u8>, NativeStorageError> {
        let mut prefix = if self.files.is_empty() {
            br#"{"accounts":{"#.to_vec()
        } else {
            vec![b',']
        };
        serde_json::to_writer(&mut prefix, uid).map_err(invalid)?;
        prefix.extend_from_slice(b":[");
        Ok(prefix)
    }

    fn part<T: Serialize>(
        &mut self,
        mut prefix: Vec<u8>,
        value: impl FnOnce() -> T,
        end: bool,
        cached: Option<&[String]>,
    ) -> Result<Vec<String>, NativeStorageError> {
        let names = if let Some(names) = cached {
            self.reused.extend_from_slice(names);
            names.to_vec()
        } else {
            serde_json::to_writer(&mut prefix, &value()).map_err(invalid)?;
            if end {
                prefix.push(b']');
            }
            self.db.write_pieces(self.directory, &prefix)?
        };
        self.files.extend_from_slice(&names);
        Ok(names)
    }

    fn finish(mut self, store: impl Serialize) -> Result<Vec<String>, NativeStorageError> {
        let mut bytes = if self.files.is_empty() {
            br#"{"accounts":{},"state":"#.to_vec()
        } else {
            br#"},"state":"#.to_vec()
        };
        serde_json::to_writer(&mut bytes, &store).map_err(invalid)?;
        bytes.push(b'}');
        self.files
            .extend(self.db.write_pieces(self.directory, &bytes)?);
        Ok(self.files)
    }
}

impl NativeHostStorage {
    pub(super) fn write_legacy(
        &self,
        directory: &Path,
        mut store: legacy::Store,
        index: &mut Index,
        reused: &mut Vec<String>,
    ) -> Result<Vec<String>, NativeStorageError> {
        let mut w = Writer {
            db: self,
            directory,
            reused,
            files: Vec::new(),
        };
        for (uid, a) in std::mem::take(&mut store.accounts) {
            let old = self
                .last_state
                .as_ref()
                .and_then(|s| s.user_sync.accounts.get(&uid));
            let cached = self.parts.user_sync.get(&uid);
            let first = w.files.is_empty();
            let window = w.part(
                w.prefix(&uid)?,
                || &a.view.songs,
                false,
                cached
                    .filter(|p| {
                        p.first == first
                            && old
                                .is_some_and(|o| Arc::ptr_eq(o, &a) || o.view.songs == a.view.songs)
                    })
                    .map(|p| p.window.as_slice()),
            )?;
            let pending = w.part(
                vec![b','],
                || &a.sealed,
                false,
                cached
                    .filter(|_| old.is_some_and(|o| Arc::ptr_eq(o, &a) || o.sealed == a.sealed))
                    .map(|p| p.pending.as_slice()),
            )?;
            let metadata = w.part(
                vec![b','],
                || a.without_song_parts(),
                true,
                cached
                    .filter(|_| old.is_some_and(|o| Arc::ptr_eq(o, &a)))
                    .map(|p| p.metadata.as_slice()),
            )?;
            index.user_sync.insert(
                uid,
                Parts {
                    first,
                    window,
                    pending,
                    metadata,
                    ..Default::default()
                },
            );
        }
        w.finish(store)
    }

    pub(super) fn write_stats(
        &self,
        directory: &Path,
        mut store: Store,
        index: &mut Index,
        reused: &mut Vec<String>,
    ) -> Result<Vec<String>, NativeStorageError> {
        let mut w = Writer {
            db: self,
            directory,
            reused,
            files: Vec::new(),
        };
        for (uid, a) in std::mem::take(&mut store.accounts) {
            let old = self
                .last_state
                .as_ref()
                .and_then(|s| s.stats_v2.as_ref())
                .and_then(|s| s.accounts.get(&uid));
            let cached = self.parts.accounts.get(&uid);
            let first = w.files.is_empty();
            let window = w.part(
                w.prefix(&uid)?,
                || &a.confirmed,
                false,
                cached
                    .filter(|p| {
                        p.first == first
                            && old.is_some_and(|o| Arc::ptr_eq(&o.confirmed, &a.confirmed))
                    })
                    .map(|p| p.window.as_slice()),
            )?;
            let same = old.is_some_and(|o| Arc::ptr_eq(o, &a));
            let layout = self.parts.layouts.get(&uid);
            let mut pages = if let Some(layout) = layout.filter(|_| same) {
                layout.clone()
            } else {
                draft_pages(&a, old.map(Arc::as_ref), layout)
            };
            let mut pending = Vec::new();
            for (i, page) in pages.iter_mut().enumerate() {
                let prefix = if i == 0 { b",[".to_vec() } else { vec![b','] };
                if page.files.is_empty() && page.ids.iter().any(|id| *id != a.draft[id].event_id) {
                    return Err(NativeStorageError::new(
                        "native_storage_invalid",
                        "Inconsistent draft event ID",
                    ));
                }
                let files = w.part(
                    prefix,
                    || page.ids.iter().map(|id| &a.draft[id]).collect::<Vec<_>>(),
                    false,
                    cached
                        .filter(|_| !page.files.is_empty())
                        .map(|_| page.files.as_slice()),
                )?;
                pending.extend_from_slice(&files);
                page.files = files;
            }
            index.layouts.insert(uid.clone(), pages);
            let outbox = w.part(
                b"],".to_vec(),
                || (&a.sealed, &a.awaiting_pull),
                false,
                cached
                    .filter(|_| {
                        same || old.is_some_and(|o| {
                            o.sealed == a.sealed && o.awaiting_pull == a.awaiting_pull
                        })
                    })
                    .map(|p| p.outbox.as_slice()),
            )?;
            let metadata = w.part(
                vec![b','],
                || a.without_event_parts(),
                true,
                cached.filter(|_| same).map(|p| p.metadata.as_slice()),
            )?;
            index.accounts.insert(
                uid,
                Parts {
                    first,
                    window,
                    pending,
                    outbox,
                    metadata,
                },
            );
        }
        w.finish(store)
    }
}
#[test]
fn stats_v2_decode_rejects_duplicate_drafts_and_pages_over_64_rows() {
    let row = |id: usize| {
        serde_json::json!({
            "event_id": format!("42000000-0000-4000-8000-{id:012}"),
            "session_id": "session", "partial_session": false, "singer_id": "singer",
            "consent_id": "singer", "consent_rev": "1", "bvid": "BV1z84y1p7oS",
            "page": 1, "started_ms": 1000, "ended_ms": 2000, "qualified": true,
            "rule": "half", "origin": "host"
        })
    };
    let decode = |pages: Vec<Vec<serde_json::Value>>| {
        let data = serde_json::json!({
            "accounts": {"42": [{}, pages, [[], []], stats::Account::default()]},
            "state": Store::default()
        });
        decode_stats(&serde_json::to_vec(&data).unwrap(), &mut Layouts::new())
    };
    let full = (0..64).map(row).collect::<Vec<_>>();
    let valid = decode(vec![full.clone(), vec![row(64)]]).unwrap();
    assert_eq!(valid.accounts["42"].draft.len(), 65);
    assert!(decode(vec![full, vec![row(0)]]).is_none());
    assert!(decode(vec![vec![row(0), row(0)]]).is_none());
    assert!(decode(vec![(0..65).map(row).collect()]).is_none());
}

#[test]
fn stats_v2_growing_first_uid_does_not_rewrite_second_or_room() {
    let dir = upgrade::Fixture::new();
    let (mut storage, _) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    let mut store = Store::default();
    let mut seed: AppStateSeed = serde_json::from_value(serde_json::json!({
        "session_started_at": 1,
        "session_played_file": "test.json",
        "updated_at": 5
    }))
    .unwrap();
    let mut save = |store: &Store| {
        seed.stats_v2 = Some(store.clone());
        storage.save(seed.clone()).unwrap();
        let (saved, _) = NativeHostStorage::read_with_layouts(&dir.dir(), &mut Layouts::default())
            .unwrap()
            .unwrap();
        assert_eq!(saved.state.stats_v2.as_ref(), Some(store));
        saved.records["stats_v2"].clone()
    };
    save(&store);
    store.accounts.insert("42".into(), Default::default());
    store.accounts.insert("43".into(), Default::default());
    let before = save(&store);
    assert_eq!(before.len(), 9);
    Arc::make_mut(store.accounts.get_mut("42").unwrap()).epoch = Some("100".into());
    let after = save(&store);
    assert_eq!(before[..3], after[..3]);
    assert_ne!(before[3], after[3]);
    assert_eq!(before[4..], after[4..]);
    store.accounts.remove("42");
    save(&store);
    store.accounts.insert("41".into(), Default::default());
    save(&store);
}

#[test]
fn stats_v2_reused_parts_recheck_content_and_failed_publish_keeps_old_index() {
    let dir = upgrade::Fixture::new();
    let mut seed = dir.seed(4);
    let (mut storage, _) = NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5).unwrap();
    let mut store = Store::default();
    store.accounts.insert("42".into(), Default::default());
    seed.stats_v2 = Some(store);
    storage.save(seed.clone()).unwrap();
    let old = dir.bytes();
    let mut changed = seed.clone();
    Arc::make_mut(
        changed
            .stats_v2
            .as_mut()
            .unwrap()
            .accounts
            .get_mut("42")
            .unwrap(),
    )
    .epoch = Some("2".into());
    storage.fault = Some(upgrade::Fault::Publish);
    assert!(storage.save(changed).is_err());
    storage.fault = None;
    assert_eq!(dir.bytes(), old);
    seed.gatcha_pool_preferences.clear();
    let broken = [
        storage.parts.accounts["42"].window[0].clone(),
        storage.parts.user_sync["42"].window[0].clone(),
    ];
    for name in broken {
        fs::write(dir.dir().join("host-records").join(name), b"bad").unwrap();
    }
    storage.save(seed.clone()).unwrap();
    drop(storage);
    assert_eq!(
        NativeHostStorage::open_mode(&dir.dir(), Mode::IsolatedV5)
            .unwrap()
            .1,
        Some(seed)
    );
}
