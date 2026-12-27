// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Compact local index of the daily catalog snapshot.
use super::{CatalogError, CatalogRequest, sheets, with_catalog};
use crate::gatcha_repository::random_index;
use serde::Deserialize;
use serde_json::{Value, json};
mod snapshot;
pub(crate) use snapshot::maintain;
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Seek},
    sync::{Arc, LazyLock, atomic::AtomicBool},
    time::Duration,
};

const DAY: Duration = Duration::from_secs(86_400);
const DEFINITIONS: &str = include_str!("../../../static/catalog-categories.json");

#[derive(Deserialize)]
struct Category {
    key: String,
    tags: Vec<String>,
    gatcha: bool,
}
#[derive(Deserialize)]
struct Tag {
    tag: String,
    mode: String,
}
#[derive(Deserialize)]
struct Definitions {
    categories: Vec<Category>,
    full_field_tags: Vec<String>,
    gatcha_tags: Vec<Tag>,
}

struct Pattern {
    needle: String,
    full: bool,
}
type Rules = HashMap<String, Vec<Pattern>>;

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    let defs: Definitions = serde_json::from_str(DEFINITIONS).expect("bundled catalog categories");
    // Mode lookup follows the browse UI; the substring comparison below follows SQLite lower().
    let mode_key = |s: &str| {
        icu_normalizer::ComposingNormalizerBorrowed::new_nfkc()
            .normalize(s)
            .trim()
            .to_lowercase()
    };
    let full_fields: std::collections::HashSet<_> =
        defs.full_field_tags.iter().map(|s| mode_key(s)).collect();
    let mut rules = Rules::new();
    for category in defs.categories.into_iter().filter(|c| c.gatcha) {
        let patterns = category
            .tags
            .into_iter()
            .map(|tag| Pattern {
                full: full_fields.contains(&mode_key(&tag)),
                needle: tag.to_ascii_lowercase(),
            })
            .collect();
        rules.insert(format!("category:{}", category.key), patterns);
    }
    for tag in defs.gatcha_tags {
        rules.insert(
            format!("tag:{}", tag.tag),
            vec![Pattern {
                needle: tag.tag.to_ascii_lowercase(),
                full: tag.mode == "full",
            }],
        );
    }
    rules
});

pub(crate) fn valid_scope(scope: &str) -> bool {
    scope == "pool" || RULES.contains_key(scope)
}

fn unavailable() -> CatalogError {
    CatalogError::new(503, "gatcha_catalog_unavailable", "共享曲库暂时不可用")
}

const FIELDS: [&str; 7] = [
    "title",
    "mid",
    "owner_name",
    "owner_url",
    "cover_url",
    "played_count",
    "preserved_1",
];

#[derive(Debug)]
struct Song {
    bvid: [u8; 12],
    // All display text lives in one contiguous arena. Offsets fit in the 32 MiB input limit.
    offsets: [u32; 8],
}
impl Song {
    fn field<'a>(&self, index: usize, arena: &'a str) -> &'a str {
        &arena[self.offsets[index] as usize..self.offsets[index + 1] as usize]
    }
    fn bvid(&self) -> &str {
        std::str::from_utf8(&self.bvid).unwrap()
    }
}

struct Columns {
    bvid: usize,
    url: usize,
    display: [usize; 7],
    tags: [usize; 5],
}
impl Columns {
    fn from_headers(headers: &csv::StringRecord) -> Self {
        let column = |name: &str| headers.iter().position(|h| h == name).unwrap_or(usize::MAX);
        Self {
            bvid: column("bvid"),
            url: column("url"),
            display: FIELDS.map(column),
            tags: ["tag_1", "tag_2", "tag_3", "tag_4", "tag_5"].map(column),
        }
    }
}

#[derive(Debug, Default)]
struct Index {
    songs: Vec<Song>,
    text: String,
    pools: HashMap<String, Vec<u32>>,
    by_bvid: HashMap<[u8; 12], Lookup>,
}
#[derive(Debug)]
struct Lookup {
    song: u32,
    tags: Vec<Arc<str>>,
}
impl Index {
    fn parse(reader: impl Read + Seek, stop: &AtomicBool) -> Result<Self, CatalogError> {
        let mut index = Self::default();
        let mut names = HashSet::<Arc<str>>::new();
        let mut columns = None;
        let mut pools: Vec<_> = RULES
            .iter()
            .map(|(scope, rules)| (scope, rules, Vec::new()))
            .collect();
        sheets::visit_rows(reader, true, stop, |headers, row| {
            let cols = columns.get_or_insert_with(|| Columns::from_headers(headers));
            let get = |i: usize| row.get(i).unwrap_or("").trim();
            let title = get(cols.display[0]);
            if title.is_empty() || title == "已失效视频" {
                return Ok(());
            }
            let Some(bvid) = super::normalize_bvid(get(cols.bvid), get(cols.url)) else {
                return Ok(());
            };
            let id: [u8; 12] = bvid.as_bytes().try_into().unwrap();
            let lookup = index.by_bvid.entry(id).or_insert_with(|| {
                let mut offsets = [0; 8];
                for (i, col) in cols.display.iter().enumerate() {
                    offsets[i] = index.text.len() as u32;
                    index.text.push_str(get(*col));
                }
                offsets[7] = index.text.len() as u32;
                let n = index.songs.len() as u32;
                index.songs.push(Song { bvid: id, offsets });
                Lookup {
                    song: n,
                    tags: Vec::new(),
                }
            });
            let song_id = lookup.song;
            let tags = &mut lookup.tags;
            for token in get(cols.tags[3])
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let name = match names.get(token) {
                    Some(name) => Arc::clone(name),
                    None => {
                        let name = Arc::<str>::from(token);
                        names.insert(name.clone());
                        name
                    }
                };
                if !tags.contains(&name) {
                    tags.push(name);
                }
            }
            let fields = cols.tags.map(|i| get(i).to_ascii_lowercase());
            for (_, rules, matches) in &mut pools {
                if rules.iter().any(|p| {
                    if p.full {
                        fields.iter().any(|f| f.contains(&p.needle))
                    } else {
                        fields[3].contains(&p.needle)
                    }
                }) {
                    matches.push(song_id);
                }
            }
            Ok(())
        })?;
        // Browse filters rows before grouping distinct BV IDs, including differently tagged duplicates.
        for (scope, _, mut matches) in pools {
            matches.sort_unstable();
            matches.dedup();
            index.pools.insert(scope.clone(), matches);
        }
        Ok(index)
    }

    fn draw(
        &self,
        scope: &str,
        excluded_bvids: &HashSet<&str>,
        excluded_mids: &HashSet<&str>,
    ) -> Result<Value, CatalogError> {
        let empty = || CatalogError::new(404, "gatcha_catalog_empty", "这个范围暂时没有歌曲");
        let pool = self
            .pools
            .get(scope)
            .filter(|p| !p.is_empty())
            .ok_or_else(empty)?;
        let eligible = |id: u32| {
            let song = &self.songs[id as usize];
            !excluded_bvids.contains(song.bvid())
                && !excluded_mids.contains(song.field(1, &self.text))
        };
        let mut id = pool[random_index(pool.len())];
        if !eligible(id) {
            let remaining: Vec<_> = pool.iter().copied().filter(|&i| eligible(i)).collect();
            if remaining.is_empty() {
                return Err(empty());
            }
            id = remaining[random_index(remaining.len())];
        }
        let song = &self.songs[id as usize];
        let bvid = song.bvid();
        let mut candidate = json!({"bvid":bvid,"url":format!("https://www.bilibili.com/video/{bvid}"),"source":"sheets"});
        for (i, key) in FIELDS.iter().enumerate() {
            let value = song.field(i, &self.text);
            if i < 4 || !value.is_empty() {
                candidate[*key] = json!(value);
            }
        }
        Ok(candidate)
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ShrinkReason {
    ShrinkRejected,
    ShrinkAcceptedAfterConfirm,
}

#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    index: Arc<Index>,
    source: String,
    validated: u64,
    failed: bool,
    shrink_reason: Option<ShrinkReason>,
    shrink_notice_until: u64,
    base: String,
}

pub(crate) fn draw(scope: &str) -> Result<Value, CatalogError> {
    let (snapshot, exclusions) = with_catalog(|state| {
        if state.exclusions_full {
            return Err(unavailable());
        }
        Ok((
            state.gatcha.clone().ok_or_else(unavailable)?,
            state.exclusions.clone(),
        ))
    })?;
    let mut bvids = HashSet::new();
    let mut mids = HashSet::new();
    for (base, field, value) in &exclusions {
        if *base == snapshot.base {
            if field == "bvid" {
                bvids.insert(value.as_str());
            }
            if field == "mid" {
                mids.insert(value.as_str());
            }
        }
    }
    let mut result = snapshot.index.draw(scope, &bvids, &mids)?;
    result["catalog_source"] = json!(snapshot.source);
    let at = snapshot::now();
    let reason = if at < snapshot.shrink_notice_until {
        Some(ShrinkReason::ShrinkAcceptedAfterConfirm)
    } else {
        snapshot
            .shrink_reason
            .filter(|r| matches!(r, ShrinkReason::ShrinkRejected))
    };
    if let Some(reason) = reason {
        result["catalog_reason"] = json!(reason);
    }
    result["catalog_stale"] =
        json!(snapshot.failed || at.saturating_sub(snapshot.validated) >= DAY.as_secs());
    Ok(result)
}

pub(crate) fn local_snapshot() -> Option<Snapshot> {
    with_catalog(|state| Ok(state.gatcha.clone()))
        .ok()
        .flatten()
}

impl Snapshot {
    pub(crate) fn version(&self) -> (&str, u64) {
        (&self.source, self.validated)
    }

    pub(crate) fn tags(&self, bvid: &str) -> Option<&[Arc<str>]> {
        let key: &[u8; 12] = bvid.as_bytes().try_into().ok()?;
        let found = self.index.by_bvid.get(key)?;
        Some(found.tags.as_slice())
    }

    /// The title, uploader and cover of a song.
    pub(crate) fn display(&self, bvid: &str) -> Option<(&str, &str, &str)> {
        let key: &[u8; 12] = bvid.as_bytes().try_into().ok()?;
        let found = self.index.by_bvid.get(key)?;
        let song = self.index.songs.get(found.song as usize)?;
        let field = |i| song.field(i, &self.index.text);
        Some((field(0), field(2), field(4)))
    }
}

pub(crate) fn retire() {
    let _ = with_catalog(|state| Ok(state.gatcha.take()));
}

#[cfg(test)]
mod tests {
    use super::*;
    impl Snapshot {
        pub(crate) fn fixture() -> Self {
            let file =
                std::io::Cursor::new(include_bytes!("../../../tests/fixtures/gatcha-catalog.csv"));
            let index = Index::parse(file, &AtomicBool::new(false)).unwrap();
            Self {
                index: Arc::new(index),
                source: String::new(),
                validated: 0,
                failed: false,
                shrink_reason: None,
                shrink_notice_until: 0,
                base: String::new(),
            }
        }
    }

    #[test]
    fn compact_scopes_match_browse_and_exclude_process_local_songs() {
        let catalog = Snapshot::fixture();
        let index = &catalog.index;
        assert_eq!(std::mem::size_of::<Song>(), 44);
        assert_eq!(index.songs.len(), 3);
        let tokens: Vec<&str> = index.by_bvid[b"BV1234567890"]
            .tags
            .iter()
            .map(AsRef::as_ref)
            .collect();
        assert_eq!(tokens, ["音乐", "偶像系", "偶像"]);
        assert_eq!(index.pools["category:idol"].len(), 2);
        let empty = HashSet::new();
        for _ in 0..16 {
            assert_eq!(
                index.draw("tag:偶像", &empty, &empty).unwrap()["bvid"],
                "BV1234567890"
            );
            assert_eq!(
                index.draw("category:vocaloid", &empty, &empty).unwrap()["bvid"],
                "BV1234567891"
            );
            assert_eq!(
                index
                    .draw("category:idol", &["BV1234567891"].into(), &empty)
                    .unwrap()["bvid"],
                "BV1234567890"
            );
        }
        assert_eq!(
            index
                .draw("category:idol", &empty, &["1", "2"].into())
                .unwrap_err()
                .kind,
            "gatcha_catalog_empty"
        );
        assert!(!valid_scope("category:gourmet"));
        assert_eq!(
            catalog.display("BV1234567890"),
            Some(("Idol song", "A", ""))
        );
        assert_eq!(catalog.display("BV1234567899"), None);
    }
}
