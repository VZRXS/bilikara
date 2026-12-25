//! Names for ranked songs that this Host never played, queued or saw in the
//! shared catalog. The open page asks; the Host looks up one video at a time.
//! Only public video data is requested and kept, without account or login.
use super::*;
use crate::bilibili_service::{BilibiliHttpClient, BilibiliServiceError};
use crate::native_video::{USER_AGENT, VIEW_ENDPOINT};
use std::{
    collections::VecDeque,
    fs,
    io::{Read as _, Write as _},
    path::Path,
    time::{Duration, Instant},
};

/// The most songs in the cache, and the most videos remembered as missing.
const LIMIT: usize = 512;
const KEEP: u64 = 30 * 86400;
const FILE: &str = ".stats-song-display.json";
const TEMP: &str = ".stats-song-display.tmp";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    access_revision: String,
    account_revision: String,
    range: String,
    singer: Option<String>,
    bvids: Vec<String>,
}

impl Ask {
    fn parse(body: Value) -> Result<Self, ApiError> {
        let ask: Self = serde_json::from_value(body).map_err(|_| invalid())?;
        let mut seen = BTreeSet::new();
        // Ten ranked songs and the one of the night owl.
        if !(1..=11).contains(&ask.bvids.len())
            || !matches!(ask.range.as_str(), "all" | "30d")
            || ask.bvids.iter().any(|id| !valid(id) || !seen.insert(id))
        {
            return Err(invalid());
        }
        Ok(ask)
    }

    fn read(&self, app: &AppState, identity: &Identity) -> Result<Read, ApiError> {
        app.native_authorize(identity, true)?;
        Read::take(
            app,
            Request {
                monthly: self.range == "30d",
                access: self.access_revision.clone(),
                mark: Some(self.account_revision.clone()),
                singer: self.singer.clone(),
            },
        )
    }

    /// What the summary already names. A song outside of it is refused, so
    /// the route cannot look up arbitrary videos.
    fn named(&self, summary: &mut Value) -> Result<BTreeMap<String, Text>, ApiError> {
        let mut named = BTreeMap::<String, Text>::new();
        songs(summary, &mut |song| {
            let text = |key: &str| song[key].as_str().unwrap_or_default();
            if let Some(id) = self.bvids.iter().find(|id| **id == text("bvid")) {
                named.entry(id.clone()).or_default().fill(&Text {
                    title: text("title").into(),
                    owner_name: text("owner_name").into(),
                    cover_url: text("cover_url").into(),
                });
            }
        });
        if named.len() != self.bvids.len() {
            return Err(invalid());
        }
        Ok(named)
    }

    fn reply(
        &self,
        named: &BTreeMap<String, Text>,
        pending: &BTreeSet<String>,
        wait: u64,
    ) -> Value {
        let songs: Vec<_> = self
            .bvids
            .iter()
            .filter_map(|id| {
                let text = named.get(id).filter(|t| !t.title.is_empty())?;
                let mut song = json!(text);
                song["bvid"] = json!(id);
                Some(song)
            })
            .collect();
        // Everything else was not found and is not worth another request.
        let pending: Vec<_> = self
            .bvids
            .iter()
            .filter(|id| pending.contains(*id))
            .collect();
        json!({"access_revision":self.access_revision,"account_revision":self.account_revision,
            "retry_after_ms":if pending.is_empty() { 0 } else { wait.max(1) },
            "songs":songs,"pending":pending})
    }
}

pub(in crate::native_host) fn http(
    context: &HostContext,
    identity: &Identity,
    query: &str,
    body: Value,
) -> Result<Value, ApiError> {
    serve(context, identity, query, body, lookup)
}

fn serve(
    context: &HostContext,
    identity: &Identity,
    query: &str,
    body: Value,
    fetch: impl FnOnce(&str) -> Result<Value, BilibiliServiceError>,
) -> Result<Value, ApiError> {
    with_app(|app| app.native_authorize(identity, true))?;
    if !query.is_empty() {
        return Err(invalid());
    }
    let ask = Ask::parse(body)?;
    let read = with_app(|app| ask.read(app, identity))?;
    let (titles, root) = (&context.stats.titles, &context.cache_root);
    let catalog = gatcha::local_snapshot();
    let summary = read.summary(&Clock::local(), catalog.as_ref());
    let mut summary = with_app(|app| read.publish(app, identity, summary))?;
    titles.fill(root, catalog.as_ref(), &mut summary);
    let mut named = ask.named(&mut summary)?;
    let blank: Vec<_> = ask
        .bvids
        .iter()
        .filter(|id| named[*id].title.is_empty())
        .cloned()
        .collect();
    let (found, pending, wait) = titles.resolve(root, &blank, |id| classify(id, fetch(id)));
    for (id, text) in found {
        named.entry(id).or_default().fill(&text);
    }
    // The lookup took time. Never answer for records that have changed.
    with_app(|app| read.check(app, identity))?;
    Ok(ask.reply(&named, &pending, wait))
}

fn lookup(bvid: &str) -> Result<Value, BilibiliServiceError> {
    if cfg!(test) {
        return Ok(Value::Null);
    }
    BilibiliHttpClient::for_video("", USER_AGENT, "https://www.bilibili.com/", 5000)?
        .get_video_json(&format!("{VIEW_ENDPOINT}?bvid={bvid}"))
}

fn valid(bvid: &str) -> bool {
    bvid.len() == 12 && bvid.starts_with("BV") && bvid.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Text {
    title: String,
    owner_name: String,
    cover_url: String,
}

impl Text {
    fn clean(title: &str, owner: &str, cover: &str) -> Self {
        let line = |raw: &str, limit| {
            raw.trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(limit)
                .collect()
        };
        Self {
            title: line(title, 512),
            owner_name: line(owner, 400),
            cover_url: internet::asset_url(&json!(cover)),
        }
    }

    fn fill(&mut self, other: &Self) {
        for (to, from) in [
            (&mut self.title, &other.title),
            (&mut self.owner_name, &other.owner_name),
            (&mut self.cover_url, &other.cover_url),
        ] {
            if to.is_empty() {
                to.clone_from(from);
            }
        }
    }

    fn write(&self, song: &mut Value) {
        name_song(song, &self.title, &self.owner_name, &self.cover_url);
    }
}

enum Outcome {
    Found(Text),
    Missing,
    Retry,
    Limited,
}

fn classify(bvid: &str, result: Result<Value, BilibiliServiceError>) -> Outcome {
    let payload = match result {
        Ok(payload) => payload,
        Err(e)
            if e.kind == "risk_control"
                || matches!(e.status_code, Some(412 | 429))
                || matches!(e.api_code, Some(-352 | -412 | -509 | -799 | 412 | 429)) =>
        {
            return Outcome::Limited;
        }
        Err(e)
            if matches!(e.status_code, Some(404 | 410))
                || matches!(e.api_code, Some(-400 | -403 | -404 | 62002 | 62004 | 62012)) =>
        {
            return Outcome::Missing;
        }
        Err(_) => return Outcome::Retry,
    };
    let data = &payload["data"];
    if data.get("v_voucher").is_some() {
        return Outcome::Limited;
    }
    if payload["code"] != 0 || data["bvid"] != bvid {
        return Outcome::Retry;
    }
    let field = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let text = Text::clean(
        &field(&data["title"]),
        &field(&data["owner"]["name"]),
        &field(&data["pic"]),
    );
    if text.title.is_empty() {
        Outcome::Missing
    } else {
        Outcome::Found(text)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Entry {
    fetched: u64,
    song: Text,
}
type Entries = BTreeMap<String, Entry>;

#[derive(Default)]
struct State {
    /// Read from the disk on first use.
    found: Option<Entries>,
    missing: BTreeMap<String, Instant>,
    /// Failed videos, the oldest attempt first.
    retries: VecDeque<String>,
    next: Option<Instant>,
    failures: u8,
    cleared: u64,
}

/// One per Host, shared by all its pages.
#[derive(Default)]
pub(in crate::native_host) struct Titles {
    state: Mutex<State>,
    // A second page must not queue behind a running request.
    lookup: Mutex<()>,
}

fn prune<V, T: Ord>(entries: &mut BTreeMap<String, V>, stamp: impl Fn(&V) -> T) {
    while entries.len() > LIMIT {
        let oldest = entries.iter().min_by_key(|(_, v)| stamp(v));
        let oldest = oldest.expect("more than the limit").0.clone();
        entries.remove(&oldest);
    }
}

fn load(root: &Path, now: u64) -> Option<Entries> {
    let file = root.join(FILE);
    if !file.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    let file = fs::File::open(file).ok()?;
    file.take(8 * 1024 * 1024).read_to_end(&mut data).ok()?;
    let mut entries: Entries = serde_json::from_slice(&data).ok()?;
    if entries.len() > LIMIT {
        return None;
    }
    entries.retain(|id, e| {
        e.song = Text::clean(&e.song.title, &e.song.owner_name, &e.song.cover_url);
        valid(id) && e.fetched <= now && !e.song.title.is_empty()
    });
    Some(entries)
}

fn save(root: &Path, entries: &Entries) -> std::io::Result<()> {
    let temp = root.join(TEMP);
    let mut output = fs::File::create_new(&temp)?;
    let result = output.write_all(&serde_json::to_vec(entries)?);
    drop(output);
    let result = result.and_then(|()| fs::rename(&temp, root.join(FILE)));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

impl State {
    fn refresh(&mut self, root: &Path) -> &mut Entries {
        self.missing.retain(|_, until| *until > Instant::now());
        let now = now() as u64;
        let found = self.found.get_or_insert_with(|| {
            let _ = fs::remove_file(root.join(TEMP));
            load(root, now).unwrap_or_default()
        });
        found.retain(|_, e| now.saturating_sub(e.fetched) < KEEP);
        found
    }

    fn wait(&self) -> u64 {
        self.next.map_or(0, |next| {
            let left = next.saturating_duration_since(Instant::now());
            left.as_nanos().div_ceil(1_000_000) as u64
        })
    }

    fn settle(&mut self, root: &Path, bvid: &str, outcome: Outcome, cleared: u64) {
        let now = Instant::now();
        self.retries.retain(|id| id != bvid);
        let pause: u64 = match outcome {
            Outcome::Retry => 30,
            Outcome::Limited => 60,
            Outcome::Missing | Outcome::Found(_) => 0,
        };
        if pause > 0 {
            if self.retries.len() == LIMIT {
                self.retries.pop_front();
            }
            self.retries.push_back(bvid.to_owned());
            let seconds = (pause << self.failures).min(300);
            self.failures = (self.failures + 1).min(4);
            self.next = Some(now + Duration::from_secs(seconds));
            return;
        }
        self.failures = 0;
        // The user cleared the cache meanwhile. Do not bring a name back.
        if self.cleared != cleared {
            return;
        }
        if let Outcome::Found(song) = outcome {
            let fetched = crate::native_host::now() as u64;
            let found = self.refresh(root);
            found.insert(bvid.to_owned(), Entry { fetched, song });
            prune(found, |e| e.fetched);
            // A full or read-only disk only costs another lookup later.
            let _ = save(root, found);
        } else {
            let until = now + Duration::from_secs(3600);
            self.missing.insert(bvid.to_owned(), until);
            prune(&mut self.missing, |until| *until);
        }
    }

    fn answer(&mut self, root: &Path, ids: &[String]) -> (Vec<(String, Text)>, BTreeSet<String>) {
        self.refresh(root);
        let mut named = Vec::new();
        let mut pending = BTreeSet::new();
        for id in ids {
            if let Some(e) = self.found.as_ref().and_then(|found| found.get(id)) {
                named.push((id.clone(), e.song.clone()));
            } else if !self.missing.contains_key(id) {
                pending.insert(id.clone());
            }
        }
        (named, pending)
    }
}

impl Titles {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(in crate::native_host) fn clear(&self, root: &Path) {
        let mut state = self.state();
        state.found = Some(Entries::default());
        state.missing.clear();
        state.retries.clear();
        state.cleared = state.cleared.wrapping_add(1);
        for name in [FILE, TEMP] {
            let _ = fs::remove_file(root.join(name));
        }
    }

    /// Name what the summary left blank, without a request.
    pub(in crate::native_host::stats) fn fill(
        &self,
        root: &Path,
        catalog: Option<&gatcha::Snapshot>,
        summary: &mut Value,
    ) {
        let mut state = self.state();
        let found = state.refresh(root);
        songs(summary, &mut |song| {
            let Some(id) = song["bvid"].as_str().map(str::to_owned) else {
                return;
            };
            if let Some((title, owner, cover)) = catalog.and_then(|c| c.display(&id)) {
                Text::clean(title, owner, cover).write(song);
            }
            if let Some(entry) = found.get(&id) {
                entry.song.write(song);
            }
        });
    }

    /// Look up one of the songs if it is time. Returns the names, the songs
    /// still without an answer, and how long to wait before asking again.
    fn resolve(
        &self,
        root: &Path,
        ids: &[String],
        fetch: impl FnOnce(&str) -> Outcome,
    ) -> (Vec<(String, Text)>, BTreeSet<String>, u64) {
        let Ok(_one) = self.lookup.try_lock() else {
            let (named, pending) = self.state().answer(root, ids);
            return (named, pending, 1000);
        };
        let mut state = self.state();
        let (_, waiting) = state.answer(root, ids);
        // Songs not tried yet come first, in the order of the page, then the
        // failed ones in turn. One bad video must not hold up the rest.
        let next = ids
            .iter()
            .filter(|id| waiting.contains(*id))
            .min_by_key(|id| state.retries.iter().position(|failed| failed == *id));
        if let Some(id) = next
            && state.wait() == 0
        {
            let cleared = state.cleared;
            state.next = Some(Instant::now() + Duration::from_secs(1));
            drop(state);
            let outcome = fetch(id);
            state = self.state();
            state.settle(root, id, outcome, cleared);
        }
        let (named, pending) = state.answer(root, ids);
        (named, pending, state.wait())
    }
}

#[cfg(test)]
mod tests;
