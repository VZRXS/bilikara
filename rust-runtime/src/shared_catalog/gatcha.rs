//! Daily, read-only Sheets snapshot for category/tag draws.
use super::{CatalogError, CatalogRequest, sheets, with_catalog};
use crate::gatcha_repository::{candidate_payload, random_index};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::Path,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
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

#[derive(Debug)]
pub(super) struct Index {
    songs: Vec<Value>,
    pools: HashMap<String, Vec<usize>>,
    fetched_at: SystemTime,
}

impl Index {
    fn parse(csv: &[u8], fetched_at: SystemTime) -> Result<Self, CatalogError> {
        let rows = sheets::parse_rows(csv, false)?;
        if rows.is_empty() {
            return Err(unavailable());
        }
        let mut ids = HashMap::new();
        let mut songs = Vec::new();
        let mut pools: HashMap<String, Vec<usize>> =
            RULES.keys().map(|key| (key.clone(), Vec::new())).collect();
        for row in rows {
            let fields = ["tag_1", "tag_2", "tag_3", "tag_4", "tag_5"]
                .map(|k| row[k].as_str().unwrap_or("").to_ascii_lowercase());
            // Browse filters individual rows before GROUP BY bvid. Duplicate rows can
            // have different tags, but each song gets just one ticket per scope.
            let index = *ids
                .entry(row["bvid"].as_str().unwrap().to_owned())
                .or_insert_with(|| {
                    songs.push(candidate_payload(row.as_object().unwrap(), "sheets", None));
                    songs.len() - 1
                });
            for (scope, patterns) in RULES.iter() {
                if patterns.iter().any(|p| {
                    if p.full {
                        fields.iter().any(|f| f.contains(&p.needle))
                    } else {
                        fields[3].contains(&p.needle)
                    }
                }) {
                    pools.get_mut(scope).unwrap().push(index);
                }
            }
        }
        for indices in pools.values_mut() {
            indices.sort_unstable();
            indices.dedup();
        }
        Ok(Self {
            songs,
            pools,
            fetched_at,
        })
    }

    fn draw(&self, scope: &str, now: SystemTime) -> Result<Value, CatalogError> {
        let pool = self
            .pools
            .get(scope)
            .filter(|p| !p.is_empty())
            .ok_or_else(|| {
                CatalogError::new(404, "gatcha_catalog_empty", "这个范围暂时没有歌曲")
            })?;
        let mut candidate = self.songs[pool[random_index(pool.len())]].clone();
        candidate["catalog_stale"] = json!(remaining(self.fetched_at, now).is_zero());
        Ok(candidate)
    }
}

pub(crate) fn draw(scope: &str) -> Result<Value, CatalogError> {
    let index = with_catalog(|state| state.gatcha.clone().ok_or_else(unavailable))?;
    index.draw(scope, SystemTime::now())
}

fn remaining(at: SystemTime, now: SystemTime) -> Duration {
    now.duration_since(at)
        .map(|age| DAY.saturating_sub(age))
        .unwrap_or_default()
}

fn restore(dir: &Path) -> Option<Index> {
    let file = fs::File::open(dir.join("snapshot.csv")).ok()?;
    let fetched_at = file.metadata().ok()?.modified().ok()?;
    let mut csv = Vec::new();
    file.take((sheets::MAX_BYTES + 1) as u64)
        .read_to_end(&mut csv)
        .ok()?;
    Index::parse(&csv, fetched_at).ok()
}

fn refresh(
    dir: &Path,
    now: SystemTime,
    fetch: impl FnOnce() -> Result<Vec<u8>, CatalogError>,
) -> Result<Index, CatalogError> {
    fs::create_dir_all(dir).map_err(|_| unavailable())?;
    // Record the attempt before I/O, so failures and restarts share the daily budget.
    fs::File::create(dir.join("attempt"))
        .and_then(|f| f.set_modified(now))
        .map_err(|_| unavailable())?;
    let csv = fetch()?;
    let index = Index::parse(&csv, now)?;
    let staging = dir.join("snapshot.tmp");
    let publish = || -> std::io::Result<()> {
        let mut file = fs::File::create(&staging)?;
        file.write_all(&csv)?;
        file.set_modified(now)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, dir.join("snapshot.csv"))
    };
    if publish().is_err() {
        let _ = fs::remove_file(staging);
        return Err(unavailable());
    }
    Ok(index)
}

fn publish(index: Index) {
    let index = Arc::new(index);
    let _ = with_catalog(|state| Ok(state.gatcha.replace(index)));
}

// The process can open another Host after this one has shut down.
pub(crate) fn retire() {
    let _ = with_catalog(|state| Ok(state.gatcha.take()));
}

pub(crate) fn maintain(cache: &Path, stop: &AtomicBool) {
    let mut request = CatalogRequest::for_host();
    request.sheets_url = std::env::var("BILIKARA_CATALOG_SHEETS_URL").ok();
    let Some(endpoint) = sheets::endpoint(&request) else {
        return;
    };
    let dir = cache
        .join(".gatcha")
        .join(format!("{:x}", Sha256::digest(endpoint.as_bytes())));
    let now = SystemTime::now();
    let mut wait = fs::metadata(dir.join("attempt"))
        .and_then(|f| f.modified())
        .map(|at| remaining(at, now))
        .unwrap_or_default();
    if let Some(index) = restore(&dir) {
        wait = wait.max(remaining(index.fetched_at, now));
        publish(index);
    }
    let mut due = Instant::now() + wait;
    while !stop.load(Ordering::Acquire) {
        if Instant::now() >= due {
            due = Instant::now() + DAY;
            if let Ok(index) = refresh(&dir, SystemTime::now(), || {
                sheets::download(&endpoint, &request, true)
            }) {
                publish(index);
            }
        }
        std::thread::sleep(
            due.saturating_duration_since(Instant::now())
                .min(Duration::from_secs(1)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CSV: &[u8] = include_bytes!("../../../tests/fixtures/gatcha-catalog.csv");

    #[test]
    fn gatcha_categories_match_browse_fields_and_draw_distinct_bvids() {
        let now = SystemTime::now();
        let index = Index::parse(CSV, now).unwrap();
        assert_eq!(index.songs.len(), 3);
        assert_eq!(index.pools["category:idol"].len(), 2);
        assert_eq!(index.pools["category:vocaloid"].len(), 1);
        for _ in 0..20 {
            assert_eq!(index.draw("tag:偶像", now).unwrap()["bvid"], "BV1234567890");
            assert_eq!(
                index.draw("category:vocaloid", now).unwrap()["bvid"],
                "BV1234567891"
            );
            let picked = index.draw("category:idol", now).unwrap();
            assert!(matches!(
                picked["bvid"].as_str(),
                Some("BV1234567890" | "BV1234567891")
            ));
        }
        assert_eq!(
            index.draw("category:yuri", now).unwrap_err().kind,
            "gatcha_catalog_empty"
        );
        assert!(!valid_scope("tag:unknown"));
        assert!(!valid_scope("category:gourmet"));
    }

    #[test]
    fn gatcha_failed_refresh_preserves_disk_index_and_daily_attempt() {
        let dir = std::env::temp_dir().join(format!("gatcha-sheets-{}", std::process::id()));
        let now = SystemTime::now();
        let old = now - DAY;
        let previous = refresh(&dir, old, || Ok(CSV.to_vec())).unwrap();
        assert_eq!(
            remaining(old, now - Duration::from_secs(1)),
            Duration::from_secs(1)
        );
        assert!(remaining(old, now).is_zero());
        assert!(refresh(&dir, now, || Err(unavailable())).is_err());
        assert!(refresh(&dir, now, || Ok(b"<html>".to_vec())).is_err());
        assert!(
            remaining(
                fs::metadata(dir.join("attempt"))
                    .unwrap()
                    .modified()
                    .unwrap(),
                now + Duration::from_secs(1)
            ) > DAY / 2
        );
        for index in [previous, restore(&dir).unwrap()] {
            let song = index
                .draw("tag:偶像", now + Duration::from_secs(1))
                .unwrap();
            assert_eq!(song["bvid"], "BV1234567890");
            assert_eq!(song["catalog_stale"], true);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
