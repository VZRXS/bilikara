// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::{
    Library, Reason,
    desktop::Grant,
    storage::{Entry, Index},
};
use bilikara_rust::{
    local_library::{MAX_LABEL, Query},
    local_video::{Hint, Picture, hint},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Audience {
    Host,
    Lan,
}

/// What will show the next song, read together with the library.
#[derive(Default)]
pub(super) struct Screen {
    pub casting: bool,
    pub unplayable: Vec<Picture>,
}

impl Screen {
    /// The Host reads about itself, a Remote about the Host.
    fn hint(&self, picture: Option<Picture>, audience: Audience) -> Option<&'static str> {
        Some(match hint(picture, self.casting, &self.unplayable)? {
            Hint::Cast => "cast",
            Hint::Host if audience == Audience::Host => "device",
            Hint::Host => "host",
        })
    }
}

struct Row {
    grant: Arc<Grant>,
    entry: Arc<Entry>,
    issue: Option<Reason>,
    private_folder: Option<bilikara_rust::local_library::SearchFields>,
}

fn listed(entry: &Entry, issue: Option<Reason>, audience: Audience) -> bool {
    audience == Audience::Host
        || entry.state(issue).0 != "unavailable"
        || (issue.is_none() && entry.issue.is_none() && entry.result.unplayable())
}

type Source = (Arc<Grant>, Arc<Index>, Option<Reason>);
type Binding<'a> = (&'a Arc<Grant>, &'a Arc<Entry>, Option<Reason>);
/// Clone immutable indexes under AppState. Deduplication, normalization,
/// sorting, matching and response encoding all happen after releasing it.
pub(super) struct Snapshot {
    sources: Vec<Source>,
    // Only for already authorized queue and history covers, never search.
    private: Vec<Arc<Index>>,
    rows: OnceLock<Vec<Row>>,
    // File id -> (opaque image id, visible in LAN search). Avoid sorting,
    // normalizing titles or scanning the whole index for each history row.
    covers: OnceLock<HashMap<String, (String, bool)>>,
    visible: Arc<Mutex<Vec<String>>>,
}

impl Snapshot {
    // Both routes must choose the very same binding. A single-file grant
    // and a directory grant for the same file may have different covers.
    fn bindings(&self, only: Option<&str>) -> impl Iterator<Item = Binding<'_>> {
        let mut by_id = HashMap::<_, Binding<'_>>::new();
        for (grant, index, issue) in &self.sources {
            for entry in index.values() {
                if only.is_some_and(|id| entry.file_id != id) {
                    continue;
                }
                let candidate = (grant, entry, *issue);
                let previous = match by_id.entry(&entry.file_id) {
                    std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(candidate);
                        continue;
                    }
                };
                // A readable binding wins, then the earlier grant, then
                // the stable native name within that grant.
                let blocked = entry.state(*issue).0 == "unavailable";
                let previous_blocked = previous.1.state(previous.2).0 == "unavailable";
                if previous_blocked && !blocked
                    || (previous_blocked == blocked
                        && Arc::ptr_eq(grant, previous.0)
                        && entry.locator.relative < previous.1.locator.relative)
                {
                    *previous = candidate;
                }
            }
        }
        by_id.into_values()
    }

    pub(super) fn cover_id(&self, file_id: &str, host: bool) -> Option<String> {
        let covers = self.covers.get_or_init(|| {
            self.bindings(None)
                .filter_map(|(_, entry, issue)| {
                    let image = entry.image()?;
                    Some((
                        entry.file_id.clone(),
                        (image.id.clone(), listed(entry, issue, Audience::Lan)),
                    ))
                })
                .chain(
                    self.private
                        .iter()
                        .flat_map(|index| index.values())
                        .filter_map(|entry| {
                            Some((entry.file_id.clone(), (entry.image()?.id.clone(), true)))
                        }),
                )
                .collect()
        });
        let (id, lan) = covers.get(file_id)?;
        (host || *lan).then(|| id.clone())
    }

    pub(super) fn cover(&self, id: &str, audience: Audience) -> Option<&super::cover::Stored> {
        if let Some(image) = self
            .private
            .iter()
            .flat_map(|index| index.values())
            .filter_map(|entry| entry.image())
            .find(|image| image.id == id)
        {
            return Some(image);
        }
        if let Some(rows) = self.rows.get() {
            return rows.iter().find_map(|row| {
                let image = row.entry.image()?;
                (image.id == id && listed(&row.entry, row.issue, audience)).then_some(image)
            });
        }
        // A batch may have invalidated the search snapshot while the JPEG
        // was in flight. Don't normalize or sort 20k titles to reauthorize it.
        let candidate = self
            .sources
            .iter()
            .flat_map(|(_, index, _)| index.values())
            .find(|e| e.image().is_some_and(|key| key.id == id))?;
        let (_, entry, issue) = self.bindings(Some(&candidate.file_id)).next()?;
        entry
            .image()
            .filter(|key| key.id == id && listed(entry, issue, audience))
    }

    pub(super) fn new(library: &Library) -> Self {
        let sources = library.sources().collect();
        Self {
            sources,
            private: library.private_indexes().collect(),
            rows: OnceLock::new(),
            covers: OnceLock::new(),
            visible: library.visible.clone(),
        }
    }

    fn rows(&self) -> &[Row] {
        self.rows.get_or_init(|| {
            let roots: std::collections::HashSet<_> = self
                .sources
                .iter()
                .map(|(grant, _, _)| grant.key())
                .collect();
            let mut rows: Vec<_> = self
                .bindings(None)
                .map(|(grant, entry, issue)| {
                    // A child can also be a separately authorized root.
                    // Withhold that name both from the card and from matching.
                    let private_folder = entry
                        .locator
                        .parents
                        .last()
                        .filter(|key| roots.contains(key))
                        .map(|_| {
                            let text = entry.text(grant);
                            bilikara_rust::local_library::SearchFields::new(
                                &text.title,
                                &text.artist,
                                &grant.filename(&entry.locator).to_string_lossy(),
                                "",
                            )
                        });
                    Row {
                        grant: grant.clone(),
                        entry: entry.clone(),
                        issue,
                        private_folder,
                    }
                })
                .collect();
            rows.sort_unstable_by(|a, b| {
                let a_title = a.entry.text(&a.grant).search.sort_title();
                let b_title = b.entry.text(&b.grant).search.sort_title();
                a_title
                    .cmp(b_title)
                    .then_with(|| a.entry.file_id.cmp(&b.entry.file_id))
            });
            rows
        })
    }
}

pub(super) const DEVICE: &str = bilikara_rust::media_source::LOCAL_HOST;

pub(crate) fn device(own: bool, desktop: bool) -> Value {
    json!({"id":DEVICE,"name":"bilikara","kind":if desktop {"computer"}else{"phone"},"own":own,"host":true})
}

pub(super) struct Page {
    pub q: String,
    pub offset: u32,
    pub limit: u32,
    pub scoped: bool,
}

impl Row {
    fn record(&self, audience: Audience, screen: &Screen, device: &Value) -> Value {
        use super::probe::ProbeResult;
        let e = &self.entry;
        let text = e.text(&self.grant);
        let mut value = json!({"device":device,"file_id":e.file_id,"title":text.stem,"size":e.version.size,"supported":null});
        if audience == Audience::Host {
            if self.private_folder.is_none() && !text.folder.is_empty() {
                value["folder"] = json!(text.folder);
            }
            if let Some(duration) = e.state(self.issue).2 {
                value["duration"] = json!(duration as f64 / 1000.);
            }
            if let ProbeResult::Available {
                audio_tracks: Some(count),
                ..
            } = e.result
            {
                value["audio_tracks"] = json!(count);
            }
            if let Some((song, artist)) = bilikara_rust::local_library::split_name(
                &bilikara_rust::local_library::display_text(
                    &self.grant.filename(&e.locator).to_string_lossy(),
                ),
            ) && !artist.is_empty()
            {
                value["song"] = json!(bilikara_rust::local_library::display_text(song));
                value["artist"] = json!(bilikara_rust::local_library::display_text(artist));
            }
        }
        if let Some(image) = e.image() {
            value["cover"] = json!(image.id);
        }
        match e.result {
            ProbeResult::Available { .. } => {
                value["supported"] = json!(true);
                if let Some(hint) = screen.hint(e.result.picture(), audience) {
                    value["hint"] = json!(hint);
                }
            }
            ProbeResult::Unsupported { .. } | ProbeResult::Unavailable(_) => {
                if e.result.unplayable() {
                    value["supported"] = json!(false);
                    value["reason"] = json!("unsupported");
                }
            }
            ProbeResult::Checking => {}
        }
        value
    }
}

impl Snapshot {
    pub(super) fn page(
        &self,
        audience: Audience,
        desktop: bool,
        screen: &Screen,
        revision: u64,
        page: Option<Page>,
    ) -> Result<Value, Reason> {
        let mut device = device(audience == Audience::Host, desktop);
        let Some(Page {
            q,
            offset,
            limit,
            scoped,
        }) = page
        else {
            device["count"] = json!(
                self.rows()
                    .iter()
                    .filter(|r| listed(&r.entry, r.issue, audience))
                    .count()
            );
            return Ok(json!({"revision":revision,"devices":[device]}));
        };
        if q.chars().count() > MAX_LABEL || !(1..=96).contains(&limit) {
            return Err(Reason::InvalidRequest);
        }
        let query = Query::new(&q);
        let mut seen = std::collections::HashSet::new();
        let mut matched = 0usize;
        let mut bytes = 0;
        let mut items = Vec::new();
        let mut hints = Vec::new();
        for row in self.rows() {
            if !listed(&row.entry, row.issue, audience) {
                continue;
            }
            let text = row.entry.text(&row.grant);
            if !query.matches_title(&text.shared)
                && (audience == Audience::Lan
                    || !query.matches(row.private_folder.as_ref().unwrap_or(&text.search)))
            {
                continue;
            }
            if !scoped && !seen.insert((text.shared.sort_title(), row.entry.version.size)) {
                continue;
            }
            if matched == offset as usize + items.len() && items.len() < limit as usize {
                let value = row.record(audience, screen, &device);
                if super::api::fits(&mut bytes, &value) {
                    hints.push(row.entry.file_id.clone());
                    items.push(value);
                }
            }
            matched += 1;
        }
        if !hints.is_empty()
            && let Ok(mut visible) = self.visible.lock()
        {
            hints.reverse();
            *visible = hints;
        }
        let next = offset as usize + items.len();
        Ok(
            json!({"revision":revision,"offset":offset,"limit":limit,"matched_count":matched,"has_more":next<matched,"next_offset":(next<matched).then_some(next),"items":items}),
        )
    }
}

/// Every binding with the state that its public record leaves out.
#[cfg(test)]
impl Snapshot {
    pub(super) fn inspect(&self, q: &str) -> Value {
        let query = Query::new(q);
        let items: Vec<_> = self
            .rows()
            .iter()
            .filter(|row| {
                let text = row.entry.text(&row.grant);
                query.matches(row.private_folder.as_ref().unwrap_or(&text.search))
            })
            .map(|row| {
                let text = row.entry.text(&row.grant);
                let (state, reason, duration_ms) = row.entry.state(row.issue);
                let folder = if row.private_folder.is_none() {
                    text.folder.as_str()
                } else {
                    ""
                };
                json!({
                    "file_id":row.entry.file_id,"title":text.title,"artist":text.artist,
                    "folder":folder,"state":state,"reason":reason,"duration_ms":duration_ms,
                    "cover_id":row.entry.image().map(|key| &key.id),
                })
            })
            .collect();
        json!({"matched_count":items.len(),"items":items})
    }
}
