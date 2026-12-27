// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The transport works on an immutable lease and a private staging image.
//! No checkpoint, cursor or receipt changes until the lease is checked again.
use super::*;
use delivery::{Erase, Failure, Grant, Job, Receipt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A read that needs more pages of changes takes a snapshot instead, which has
/// about 54 pages at most. An interrupted read starts again, and the Worker
/// allows about 180 reads a minute. So two Hosts of one account that are both
/// far behind must fit in there together, or neither would ever arrive.
const CHANGE_PAGES: usize = 60;

/// The Host joins its workers on shutdown. Drop the in-flight future promptly
/// without changing the durable outbox when that happens.
pub(crate) struct Transport {
    client: reqwest::Client,
    runtime: Option<tokio::runtime::Runtime>,
    stop: Arc<AtomicBool>,
}
impl Transport {
    pub fn new(stop: Arc<AtomicBool>) -> Option<Self> {
        let builder = crate::http_client::async_builder()
            // This current-thread runtime only drives IO inside run(). Between
            // sparse uploads it cannot retire sockets closed by the server.
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(12));
        #[cfg(test)]
        let builder = builder.no_proxy();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        Some(Self {
            client: builder.build().ok()?,
            runtime: Some(runtime),
            stop,
        })
    }
    fn run(&self, future: impl Future<Output = Result<Value>>) -> Result<Value> {
        self.runtime.as_ref().unwrap().block_on(async {
            let mut future = std::pin::pin!(future);
            while !self.stop.load(Ordering::Acquire) {
                if let Ok(result) =
                    tokio::time::timeout(Duration::from_millis(100), &mut future).await
                {
                    return result;
                }
            }
            Err(Error::Stale)
        })
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    pub uid: String,
    pub generation: u64,
    pub root: String,
}
#[derive(Clone)]
pub(crate) enum Op {
    Pull,
    Merge(Batch),
    Erase(Erase),
    /// Looks at a job without touching it.
    Status(String),
    /// Does the next part of a job. Repeating it is safe.
    Step(String),
}
pub(crate) struct Work {
    pub identity: Identity,
    pub account: Arc<Account>,
    pub op: Op,
    pub(super) deadline: Option<std::time::Instant>,
}
pub(crate) enum Reply {
    Image(Box<Image>),
    Ack(Receipt),
    Job(Job),
    Blocked(String),
}
#[derive(Debug, PartialEq)]
pub(crate) enum Error {
    Stale,
    Offline,
    Retry(u64),
    RateLimited(u64),
    /// The writes of the day are used up. Reads may go on.
    Paused(u64),
    /// The service has no room for new songs. Nobody knows until when.
    StorageFull(u64),
    ServiceBusy(u64),
    Reject(Failure),
    Expired,
    Invalid,
}

type Result<T> = std::result::Result<T, Error>;

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| Error::Invalid)
}
fn key(v: &Value, k: &str) -> Result<String> {
    v[k].as_str().map(str::to_owned).ok_or(Error::Invalid)
}
fn cursor(v: &Value, k: &str) -> Result<String> {
    let c = key(v, k)?;
    if c.is_empty() || c.len() > 1536 {
        return Err(Error::Invalid);
    }
    Ok(c)
}
fn rows<'a>(v: &'a Value, k: &str) -> Result<&'a [Value]> {
    // The totals of a full account and their sum come on one page.
    let limit = if k == "totals" {
        PROFILE_LIMIT + 1
    } else {
        200
    };
    v[k].as_array()
        .filter(|a| a.len() <= limit)
        .map(Vec::as_slice)
        .ok_or(Error::Invalid)
}

#[derive(Default, Clone)]
pub(crate) struct Image {
    epoch: String,
    high: String,
    cursor: String,
    cut: Option<(u64, String)>,
    profiles: BTreeMap<String, Profile>,
    pub(super) granted: BTreeMap<String, u64>,
    events: BTreeMap<String, Event>,
    totals: BTreeMap<String, u64>,
    plays: u64,
    total_seen: bool,
}
impl Image {
    #[cfg(test)]
    pub(super) fn fixture(epoch: &str, profiles: BTreeMap<String, Profile>) -> Self {
        Self {
            granted: profiles
                .iter()
                .filter(|(_, p)| p.granted_ms > 0)
                .map(|(id, p)| (id.clone(), p.granted_ms))
                .collect(),
            profiles,
            epoch: epoch.into(),
            high: "8".into(),
            cursor: "cursor".into(),
            ..Default::default()
        }
    }
    #[cfg(test)]
    pub(super) fn filled(mut self, rev: u64, events: BTreeMap<String, Event>) -> Self {
        self.high = rev.to_string();
        self.plays = events.len() as u64;
        for e in events.values() {
            *self.totals.entry(e.singer_id.clone()).or_default() += 1;
        }
        self.events = events;
        self
    }
    fn delta(a: &Account) -> Self {
        let known = || a.profiles.iter().filter(|(_, p)| !p.local());
        Self {
            epoch: a.epoch.clone().unwrap_or_default(),
            profiles: known().map(|(k, p)| (k.clone(), p.clone())).collect(),
            granted: known()
                .filter(|(_, p)| p.granted_ms > 0)
                .map(|(k, p)| (k.clone(), p.granted_ms))
                .collect(),
            events: (*a.confirmed).clone(),
            ..Default::default()
        }
    }
    fn page(&mut self, v: &Value) -> Result<()> {
        let epoch = key(v, "epoch")?;
        let high = key(v, "high")?;
        if !rev(&epoch) || epoch == "0" || !rev(&high) {
            return Err(Error::Invalid);
        }
        if !self.epoch.is_empty() && epoch != self.epoch {
            if epoch.parse::<u64>().ok() < self.epoch.parse::<u64>().ok() {
                return Err(Error::Invalid);
            }
            return Err(Error::Reject(Failure::EpochChanged));
        }
        if !self.high.is_empty() && self.high != high {
            return Err(Error::Reject(Failure::RevisionChanged));
        }
        let continuation = !self.high.is_empty();
        self.epoch = epoch;
        self.high = high;
        let coverage = &v["coverage"];
        let cut = match (coverage.get("cut_ms"), coverage.get("cut_id")) {
            (Some(Value::Null), Some(Value::Null)) => None,
            (Some(t), Some(Value::String(id))) if uuid4(id) => {
                Some((t.as_u64().ok_or(Error::Invalid)?, id.clone()))
            }
            _ => return Err(Error::Invalid),
        };
        if continuation && self.cut != cut {
            return Err(Error::Invalid);
        }
        self.cut = cut;
        Ok(())
    }
    fn row(&mut self, section: &str, v: &Value, expected: Option<&str>) -> Result<()> {
        let id = match section {
            "profiles" => {
                let id = key(v, "singer_id")?;
                let p = Profile {
                    display_name: key(v, "display_name")?,
                    profile_rev: key(v, "profile_rev")?,
                    last_used_ms: v["last_used_ms"].as_u64().ok_or(Error::Invalid)?,
                    // The section of the grants comes later.
                    ..Default::default()
                };
                if !uuid4(&id)
                    || !user_sync::name_ok(&p.display_name)
                    || !rev(&p.profile_rev)
                    || p.profile_rev == "0"
                    || p.last_used_ms == 0
                    || p.last_used_ms > MAX_SAFE_JSON_INTEGER
                    || (expected.is_none() && self.profiles.contains_key(&id))
                {
                    return Err(Error::Invalid);
                }
                self.profiles.insert(id.clone(), p);
                id
            }
            "consents" => {
                let g: Grant = decode(v.clone())?;
                let id = g.consent_id.clone();
                if !g.valid() || (expected.is_none() && self.granted.contains_key(&id)) {
                    return Err(Error::Invalid);
                }
                self.granted.insert(id.clone(), g.granted_ms);
                id
            }
            "events" => {
                let e: Event = decode(v.clone())?;
                let id = e.event_id.clone();
                if !e.valid() || (expected.is_none() && self.events.contains_key(&id)) {
                    return Err(Error::Invalid);
                }
                self.events.insert(id.clone(), e);
                id
            }
            "totals" => {
                let n = v["confirmed_plays"]
                    .as_u64()
                    .filter(|n| *n <= MAX_SAFE_JSON_INTEGER)
                    .ok_or(Error::Invalid)?;
                match v.get("singer_id") {
                    Some(Value::Null) => {
                        if self.total_seen {
                            return Err(Error::Invalid);
                        }
                        self.total_seen = true;
                        self.plays = n;
                        String::new()
                    }
                    Some(Value::String(id)) if uuid4(id) => {
                        if self.totals.insert(id.clone(), n).is_some() {
                            return Err(Error::Invalid);
                        }
                        id.clone()
                    }
                    _ => return Err(Error::Invalid),
                }
            }
            _ => return Err(Error::Invalid),
        };
        if expected.is_some_and(|k| k != id) {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    fn change(&mut self, r: &Value) -> Result<()> {
        let kind = key(r, "kind")?;
        let k = key(r, "key")?;
        // Totals only come at the end, as absolute numbers.
        if !matches!(kind.as_str(), "events" | "profiles" | "consents") || !uuid4(&k) {
            return Err(Error::Invalid);
        }
        match r["op"].as_str() {
            Some("upsert") => self.row(&kind, &r["value"], Some(&k)),
            Some("evict") if r.get("value") == Some(&Value::Null) => {
                match kind.as_str() {
                    "events" => {
                        self.events.remove(&k);
                    }
                    _ => return Err(Error::Invalid),
                }
                Ok(())
            }
            _ => Err(Error::Invalid),
        }
    }
    pub(super) fn publish(
        mut self,
        a: &mut Account,
        now: u64,
    ) -> std::result::Result<(), &'static str> {
        let high = self.high.parse::<u64>().map_err(|_| "invalid_high")?;
        if self.profiles.len() > PROFILE_LIMIT
            || self.events.len() > 10000
            || self.totals.keys().any(|k| !self.profiles.contains_key(k))
            || a.epoch.as_ref().is_some_and(|e| e != &self.epoch)
            || a.rev
                .as_ref()
                .is_some_and(|h| h.parse::<u64>().unwrap_or(u64::MAX) > high)
            // Receipts of an older epoch say nothing about this one.
            || (a.epoch.is_some()
                && a.awaiting_pull.iter().any(|b| {
                    b.receipt_rev
                        .as_ref()
                        .and_then(|r| r.parse::<u64>().ok())
                        .is_none_or(|v| v > high)
                }))
            || self
                .totals
                .values()
                .try_fold(0u64, |s, n| s.checked_add(*n))
                != Some(self.plays)
            || self.events.len() as u64 > self.plays
            || self
                .events
                .values()
                .any(|e| !self.granted.contains_key(&e.singer_id))
            || self
                .granted
                .keys()
                .any(|id| !self.profiles.contains_key(id))
        {
            return Err("invalid_image");
        }
        // Only a validated image can retire an obsolete warning. An event
        // outside the detail window can no longer be selected for deletion.
        // Absence does not prove a deletion or a removal count.
        if a.delivery.rejected_erase.as_ref().is_some_and(|e| {
            match (e.kind.as_str(), e.key.as_ref()) {
                ("event", Some(id)) => !self.events.contains_key(id),
                ("profile", Some(id)) => !self.profiles.contains_key(id),
                _ => false,
            }
        }) {
            a.delivery.rejected_erase = None;
        }
        for (id, granted_ms) in &self.granted {
            if let Some(p) = self.profiles.get_mut(id) {
                p.granted_ms = *granted_ms;
            }
        }
        // Epoch 1 has seen no deletion yet, so a first read has nothing to fear.
        if a.epoch.is_none() && self.epoch != "1" {
            a.settle(&self.epoch, &self.profiles)?;
        }
        // A batch that was on its way during the deletion has arrived. v1 is
        // done, and whoever sings under that name now is somebody else.
        let arrived = |w: &mut delivery::Waiting| {
            w.key
                .as_ref()
                .is_some_and(|id| self.profiles.contains_key(id))
        };
        let late: Vec<_> = a.delivery.unmet.extract_if(.., arrived).collect();
        for (id, p) in std::mem::take(&mut a.profiles) {
            if let Some(remote) = self.profiles.get_mut(&id) {
                remote.leaving = p.leaving;
                remote.last_used_ms = remote.last_used_ms.max(p.last_used_ms);
                if remote.granted_ms == 0 {
                    remote.granted_ms = p.granted_ms;
                }
            } else if p.local() {
                self.profiles.insert(id, p);
            }
        }
        if a.delivery.clearing() {
            // Another Host added them before the account is cleared.
            for p in self.profiles.values_mut().filter(|p| !p.local()) {
                p.leaving = true;
            }
        }
        for w in &late {
            let p = w.key.as_ref().and_then(|id| self.profiles.get_mut(id));
            p.expect("late singer").leaving = true;
        }
        if !a.delivery.clearing() {
            a.delivery.queue.extend(late);
        }
        a.epoch = Some(self.epoch);
        a.rev = Some(self.high);
        a.cursor = Some(self.cursor);
        a.cut = self.cut;
        a.profiles = self.profiles;
        // A deletion that waits still has to know whose records are whose.
        let d = &mut a.delivery;
        let waits = d.erase.iter().map(|e| &e.key);
        let waits = waits.chain(d.queue.iter().map(|w| &w.key)).flatten();
        let waits: BTreeSet<_> = waits.collect();
        let kept = &a.profiles;
        d.old_names
            .retain(|id, _| kept.contains_key(id) || waits.contains(id));
        a.confirmed = Arc::new(self.events);
        a.totals = self.totals;
        a.confirmed_plays = self.plays;
        a.awaiting_pull.clear();
        a.last_pull_ms = Some(now);
        a.delivery.needs_pull = false;
        a.join_names();
        a.drop_orphans();
        a.seal_waiting()?;
        a.succeeded();
        Ok(())
    }
}

fn failure(status: u16, v: &Value, after: u64) -> Error {
    use Failure::*;
    let told = v["retry_after_s"].as_u64();
    let long = after.max(told.unwrap_or_default().saturating_mul(1000));
    match (status, v["code"].as_str().unwrap_or_default()) {
        // Whatever the status is.
        (_, "daily_limit") => Error::Paused(if long > 0 { long } else { 3_600_000 }),
        (507, _) | (_, "storage_full") => Error::StorageFull(long),
        // An ordinary limit is over within minutes.
        (429 | 503, _) if long > 600_000 => Error::Paused(long),
        (429, _) => Error::RateLimited(after.max(told.unwrap_or(1).saturating_mul(1000))),
        (503, _) => Error::ServiceBusy(after),
        (500..=599, _) => Error::Retry(after),
        (410, _) | (400, "invalid_cursor") => Error::Expired,
        // The Worker without v2 answers 404 as well, and an unknown route has
        // `not_found`. Neither says anything about the record.
        (404, "stats_target_missing") => Error::Reject(NotFound),
        (413, _) | (422, "batch_size") => Error::Reject(InvalidRecord),
        (422, "invalid_event") => Error::Reject(InvalidEvent),
        (409, "epoch_changed") => Error::Reject(EpochChanged),
        (409, "revision_changed") => Error::Reject(RevisionChanged),
        (409, "event_conflict") => Error::Reject(EventConflict),
        (409, "consent_revoked") => Error::Reject(ConsentRevoked),
        (409, "batch_conflict") => Error::Reject(BatchConflict),
        (422, "consent_capacity") => Error::Reject(ConsentCapacity),
        (422, "profile_capacity") => Error::Reject(ProfileCapacity),
        (400 | 422, "invalid_request" | "invalid_record" | "invalid_batch") => {
            Error::Reject(InvalidRecord)
        }
        _ => Error::Retry(after),
    }
}
fn job(value: Value) -> Result<Reply> {
    if value["status"] == "blocked"
        && value["last_error"] == "unavailable"
        && value.get("epoch").is_none()
    {
        return Ok(Reply::Blocked(key(&value, "job_id")?));
    }
    let j: Job = decode(value)?;
    if !matches!(
        j.status.as_str(),
        "running" | "retrying" | "blocked" | "done"
    ) || j.last_error.as_deref().is_some_and(|e| e != "unavailable")
    {
        return Err(Error::Invalid);
    }
    Ok(Reply::Job(j))
}
impl Work {
    pub fn send(&self, transport: &Transport, current: impl Fn() -> bool) -> Result<Reply> {
        let call = |route: &str, c: Option<&str>, body: Option<Value>| -> Result<Value> {
            let step = matches!(self.op, Op::Step(_));
            let mut url = url::Url::parse(&format!("{}/v2/{route}", self.identity.root))
                .map_err(|_| Error::Invalid)?;
            if let Some(cursor) = c {
                url.query_pairs_mut().append_pair("cursor", cursor);
            }
            let client = &transport.client;
            let req = if let Some(body) = body {
                client.post(url).json(&body)
            } else if step {
                client.post(url)
            } else {
                client.get(url)
            };
            let req = if let Some(end) = self.deadline {
                let remaining = end
                    .checked_duration_since(std::time::Instant::now())
                    .ok_or(Error::Retry(0))?;
                req.timeout(remaining.min(Duration::from_secs(12)))
            } else {
                req
            };
            if !current() {
                return Err(Error::Stale);
            }
            transport.run(async {
                let mut response = req
                    .header("X-Bilikara-UID", &self.identity.uid)
                    .send()
                    .await
                    .map_err(|err| {
                        if err.is_connect() && !err.is_timeout() {
                            Error::Offline
                        } else {
                            Error::Retry(0)
                        }
                    })?;
                let status = response.status().as_u16();
                let after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|h| h.to_str().ok())
                    .and_then(|h| {
                        crate::native_host::user_sync::retry_delay(
                            h,
                            chrono::Utc::now().timestamp_millis() as u64,
                        )
                    })
                    .unwrap_or_default();
                let mut buf = vec![];
                while let Some(chunk) = response.chunk().await.map_err(|_| Error::Retry(0))? {
                    if buf.len() + chunk.len() > 131072 {
                        return Err(Error::Invalid);
                    }
                    buf.extend_from_slice(&chunk);
                }
                let value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                if !matches!(status, 200 | 202) {
                    return Err(failure(status, &value, after));
                }
                Ok(value)
            })
        };
        match &self.op {
            Op::Merge(b) => decode(call("merge", None, Some(b.body()))?).map(Reply::Ack),
            Op::Erase(e) => {
                let sent = chrono::Utc::now().timestamp_millis().max(1) as u64;
                job(call("erase", None, Some(e.body(sent)))?)
            }
            Op::Status(id) | Op::Step(id) => job(call(&format!("jobs/{id}"), None, None)?),
            Op::Pull => self
                .pull(|route, c| call(route, c, None))
                .map(|i| Reply::Image(Box::new(i))),
        }
    }
    fn pull(&self, mut get: impl FnMut(&str, Option<&str>) -> Result<Value>) -> Result<Image> {
        let mut image;
        let start = if let Some(c) = &self.account.cursor {
            image = Image::delta(&self.account);
            c.clone()
        } else {
            image = Image {
                epoch: self.account.epoch.clone().unwrap_or_default(),
                ..Default::default()
            };
            let mut c = None;
            let mut seen = BTreeSet::new();
            let mut sections = vec![];
            loop {
                let v = get("snapshot", c.as_deref())?;
                image.page(&v)?;
                let section = key(&v, "section")?;
                if sections.last() != Some(&section) {
                    sections.push(section.clone());
                }
                for r in rows(&v, "rows")? {
                    image.row(&section, r, None)?;
                }
                if v.get("next") == Some(&Value::Null) {
                    if sections != ["profiles", "consents", "totals", "events"] {
                        return Err(Error::Invalid);
                    }
                    break cursor(&v, "delta_cursor")?;
                }
                if v.get("delta_cursor").is_some() {
                    return Err(Error::Invalid);
                }
                let next = cursor(&v, "next")?;
                if !seen.insert(next.clone()) || seen.len() > 256 {
                    return Err(Error::Invalid);
                }
                c = Some(next);
            }
        };
        let floor = image
            .high
            .parse::<u64>()
            .ok()
            .or_else(|| self.account.rev.as_ref()?.parse().ok())
            .unwrap_or(0);
        image.high.clear();
        let mut pages = 0;
        for _ in 0..3 {
            let mut stage = image.clone();
            stage.total_seen = false;
            stage.totals.clear();
            let mut c = start.clone();
            let mut previous = None;
            let mut seen = BTreeSet::from([start.clone()]);
            loop {
                if pages == CHANGE_PAGES {
                    // Without the cursor the next read is a snapshot. After
                    // one, only wait.
                    return Err(match self.account.cursor {
                        Some(_) => Error::Expired,
                        None => Error::Retry(0),
                    });
                }
                pages += 1;
                let v = match get("changes", Some(&c)) {
                    Err(Error::Reject(Failure::RevisionChanged)) => break,
                    result => result?,
                };
                stage.page(&v)?;
                let high = stage.high.parse::<u64>().map_err(|_| Error::Invalid)?;
                if high < floor {
                    return Err(Error::Invalid);
                }
                for r in rows(&v, "changes")? {
                    let rev = key(r, "rev")?.parse::<u64>().map_err(|_| Error::Invalid)?;
                    let pos = (rev, r["ord"].as_u64().ok_or(Error::Invalid)?);
                    if rev <= floor || rev > high || previous.is_some_and(|v| v >= pos) {
                        return Err(Error::Invalid);
                    }
                    previous = Some(pos);
                    stage.change(r)?;
                }
                let next = cursor(&v, "next")?;
                if v["done"] == true {
                    stage.plays = 0;
                    for r in rows(&v, "totals")? {
                        stage.row("totals", r, None)?;
                    }
                    if !stage.total_seen && !stage.totals.is_empty() {
                        return Err(Error::Invalid);
                    }
                    stage.cursor = next;
                    return Ok(stage);
                }
                if !seen.insert(next.clone()) || v["done"] != false || v.get("totals").is_some() {
                    return Err(Error::Invalid);
                }
                c = next;
            }
        }
        Err(Error::Retry(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_reply_codes_separate_definitive_rejection_from_throttling() {
        assert_eq!(
            failure(
                429,
                &json!({"code":"rate_limited","retry_after_s":60}),
                90_000
            ),
            Error::RateLimited(90_000)
        );
        assert_eq!(
            failure(503, &json!({"code":"unavailable"}), 0),
            Error::ServiceBusy(0)
        );
        let limit = json!({"code":"daily_limit"});
        assert_eq!(failure(429, &limit, 90_000), Error::Paused(90_000));
        assert_eq!(failure(429, &limit, 0), Error::Paused(3_600_000));
        for (status, code) in [(507, ""), (507, "storage_full"), (503, "storage_full")] {
            let full = json!({"code":code});
            assert_eq!(
                failure(status, &full, 9_000_000),
                Error::StorageFull(9_000_000)
            );
        }
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/account_stats_v2/delivery.json"
        ))
        .unwrap();
        for row in fixture["service_limits"].as_array().unwrap() {
            let status = row["status"].as_u64().unwrap() as u16;
            let known = match failure(status, row, 0) {
                Error::Paused(_) => 429,
                Error::StorageFull(_) => 507,
                _ => 200,
            };
            assert_eq!(status, known, "{row}");
        }
        // Without the code, in the header or the body.
        for status in [429, 503] {
            assert_eq!(
                failure(status, &json!({}), 82_800_000),
                Error::Paused(82_800_000)
            );
            let body = json!({"retry_after_s":82_800});
            assert_eq!(failure(status, &body, 0), Error::Paused(82_800_000));
        }
        assert_eq!(
            failure(410, &json!({"code":"cursor_expired"}), 0),
            Error::Expired
        );
        for (status, code, reason) in [
            (422, "consent_capacity", Failure::ConsentCapacity),
            (409, "revision_changed", Failure::RevisionChanged),
            (409, "epoch_changed", Failure::EpochChanged),
            (409, "event_conflict", Failure::EventConflict),
            (422, "invalid_event", Failure::InvalidEvent),
            (400, "invalid_request", Failure::InvalidRecord),
            (413, "body_too_large", Failure::InvalidRecord),
        ] {
            assert_eq!(
                failure(status, &json!({"code":code}), 0),
                Error::Reject(reason)
            );
        }
    }
    #[test]
    fn delta_requires_all_pages_at_one_watermark_and_commits_only_the_final_cursor() {
        let work = Work {
            identity: Identity {
                uid: "42".into(),
                generation: 1,
                root: "https://fixture.invalid".into(),
            },
            account: Arc::new(Account {
                epoch: Some("2".into()),
                rev: Some("4".into()),
                cursor: Some("initial".into()),
                ..Default::default()
            }),
            op: Op::Pull,
            deadline: None,
        };
        let first = json!({"epoch":"2","high":"5","coverage":{"cut_id":null,"cut_ms":null},"changes":[],"done":false,"next":"again"});
        let mut last = first.clone();
        last["next"] = json!("final");
        last["totals"] = json!([]);
        last["done"] = json!(true);
        let pull = |p: &Value, q: &Value| {
            work.pull(|route, c| {
                assert_eq!(route, "changes");
                match c {
                    Some("initial") => Ok(p.clone()),
                    Some("again") => Ok(q.clone()),
                    _ => panic!(),
                }
            })
        };
        let mut stale = last.clone();
        stale["epoch"] = json!("1");
        assert!(matches!(pull(&first, &stale), Err(Error::Invalid)));
        for (k, v) in [("epoch", "3"), ("high", "6"), ("high", "3")] {
            let mut bad = last.clone();
            bad[k] = json!(v);
            assert!(pull(&first, &bad).is_err());
        }
        let mut bad = first.clone();
        bad["totals"] = Value::Null;
        assert!(pull(&bad, &last).is_err());
        let mut bad = last.clone();
        bad["totals"] = Value::Null;
        assert!(pull(&first, &bad).is_err());
        assert_eq!(work.account.cursor.as_deref(), Some("initial"));
        assert_eq!(pull(&first, &last).unwrap().cursor, "final");
        assert_eq!(work.account.cursor.as_deref(), Some("initial"));

        let row = |rev: &str, ord: u64| json!({"rev":rev,"ord":ord,"kind":"events","op":"evict","key":user_sync::id().unwrap(),"value":null});
        let mut a = first.clone();
        let mut b = last.clone();
        a["changes"] = json!([row("5", 1)]);
        b["changes"] = json!([row("5", 2)]);
        assert!(pull(&a, &b).is_ok());
        for invalid in [row("4", 3), row("6", 3), row("5", 1), row("5", 0)] {
            b["changes"] = json!([invalid]);
            assert!(matches!(pull(&a, &b), Err(Error::Invalid)));
        }
        let mut repeated = first.clone();
        repeated["next"] = json!("initial");
        assert!(matches!(pull(&repeated, &last), Err(Error::Invalid)));
        assert!(matches!(pull(&first, &first), Err(Error::Invalid)));

        // 200 singers and their sum. No row of a change holds a total.
        let total = |id: Value| json!({"singer_id":id,"confirmed_plays":1});
        let mut totals = vec![json!({"singer_id":null,"confirmed_plays":200})];
        totals.extend((0..PROFILE_LIMIT).map(|_| total(json!(user_sync::id().unwrap()))));
        let mut full = last.clone();
        full["totals"] = json!(totals);
        let image = pull(&first, &full).unwrap();
        assert_eq!((image.plays, image.totals.len()), (200, PROFILE_LIMIT));
        totals.push(total(json!(user_sync::id().unwrap())));
        full["totals"] = json!(totals);
        assert!(matches!(pull(&first, &full), Err(Error::Invalid)));
        b["changes"] = json!([{"rev":"5","ord":2,"kind":"totals","op":"upsert","key":"",
            "value":{"singer_id":null,"confirmed_plays":1}}]);
        assert!(matches!(pull(&a, &b), Err(Error::Invalid)));

        // The Worker can invalidate an intermediate cursor. Throw away every change
        // from that attempt before restarting at the original cursor.
        let singer = user_sync::id().unwrap();
        a["changes"] = json!([{"rev":"5","ord":0,"kind":"profiles","op":"upsert","key":singer,
            "value":{"singer_id":singer,"display_name":"stale","profile_rev":"1","last_used_ms":10}}]);
        let mut calls = Vec::new();
        let data = work
            .pull(|_, c| {
                calls.push(c.unwrap().to_owned());
                match calls.len() {
                    1 => Ok(a.clone()),
                    2 => Err(Error::Reject(Failure::RevisionChanged)),
                    3 => Ok(last.clone()),
                    _ => panic!("unbounded retry"),
                }
            })
            .unwrap();
        assert_eq!(calls, ["initial", "again", "initial"]);
        assert!(data.profiles.is_empty());
        assert_eq!(data.cursor, "final");
    }

    #[test]
    fn too_many_pages_of_changes_give_the_cursor_up() {
        let page = |rev: usize, change: bool, last: bool| {
            let id = user_sync::id().unwrap();
            let row = json!({"rev":rev.to_string(),"ord":0,"kind":"events","op":"evict","key":id,"value":null});
            let mut v = json!({"epoch":"1","high":"900","coverage":{"cut_id":null,"cut_ms":null},
                "changes":if change { vec![row] } else { vec![] },"done":last,"next":format!("c{rev}")});
            if last {
                v["totals"] = json!([]);
            }
            v
        };
        // Pages in the middle can be empty. Restarts count as well.
        let run = |cursor: Option<&str>, pages: usize, changed: Option<usize>| {
            let work = Work {
                identity: Identity {
                    uid: "42".into(),
                    generation: 1,
                    root: "https://fixture.invalid".into(),
                },
                account: Arc::new(Account {
                    epoch: Some("1".into()),
                    rev: Some("4".into()),
                    cursor: cursor.map(Into::into),
                    ..Default::default()
                }),
                op: Op::Pull,
                deadline: None,
            };
            let mut sections = ["profiles", "consents", "totals", "events"].iter();
            let (mut calls, mut n) = (0, 0);
            let result = work.pull(|route, c| {
                if route == "snapshot" {
                    let section = sections.next().unwrap();
                    let mut v = json!({"epoch":"1","high":"4","coverage":{"cut_id":null,"cut_ms":null},
                        "section":section,"rows":[],"next":format!("after {section}")});
                    if *section == "events" {
                        v["next"] = Value::Null;
                        v["delta_cursor"] = json!("start");
                    }
                    return Ok(v);
                }
                calls += 1;
                if c == Some("start") {
                    n = 0;
                }
                n += 1;
                if changed == Some(calls) {
                    return Err(Error::Reject(Failure::RevisionChanged));
                }
                Ok(page(n + 4, n % 3 == 1, n == pages))
            });
            (result.map(|i| i.cursor), calls)
        };
        for cursor in [Some("start"), None] {
            assert_eq!(run(cursor, 60, None), (Ok("c64".into()), 60));
            assert_eq!(run(cursor, 40, Some(21)), (Err(gave_up(cursor)), 60));
            assert_eq!(run(cursor, 39, Some(21)), (Ok("c43".into()), 60));
            assert_eq!(run(cursor, 61, None), (Err(gave_up(cursor)), 60));
        }
        // From a cursor the next read is a snapshot. After one it only waits.
        fn gave_up(cursor: Option<&str>) -> Error {
            cursor.map_or(Error::Retry(0), |_| Error::Expired)
        }
    }

    #[test]
    fn snapshot_requires_unique_cursors_all_sections_and_a_bounded_delta_restart() {
        let work = Work {
            identity: Identity {
                uid: "42".into(),
                generation: 1,
                root: "https://fixture.invalid".into(),
            },
            account: Default::default(),
            op: Op::Pull,
            deadline: None,
        };
        let page = |section: &str, next: Option<&str>| {
            let mut v = json!({"epoch":"1","high":"4","coverage":{"cut_id":null,"cut_ms":null},"section":section,"rows":[],"next":next});
            if next.is_none() {
                v["delta_cursor"] = json!("start");
            }
            v
        };
        let mut calls = 0;
        assert!(matches!(
            work.pull(|_, _| {
                calls += 1;
                assert!(calls <= 2);
                Ok(page("profiles", Some("again")))
            }),
            Err(Error::Invalid)
        ));
        assert_eq!(calls, 2);
        let mut calls = 0;
        assert!(matches!(
            work.pull(|_, _| {
                calls += 1;
                assert_eq!(calls, 1);
                Ok(page("events", None))
            }),
            Err(Error::Invalid)
        ));
        let run = |delta: Option<Value>| {
            let mut sections = ["profiles", "consents", "totals", "events"]
                .into_iter()
                .peekable();
            let mut tries = 0;
            let result = work.pull(|route, c| {
                if route == "snapshot" {
                    let section = sections.next().unwrap();
                    return Ok(page(section, sections.peek().copied()));
                }
                assert_eq!(c, Some("start"));
                tries += 1;
                if let Some(v) = &delta {
                    Ok(v.clone())
                } else {
                    Err(Error::Reject(Failure::RevisionChanged))
                }
            });
            (result, tries)
        };
        assert!(matches!(run(None), (Err(Error::Retry(0)), 3)));
        let mut delta = json!({"epoch":"1","high":"3","coverage":{"cut_id":null,"cut_ms":null},"changes":[],"done":true,"next":"final","totals":[]});
        assert!(matches!(run(Some(delta.clone())), (Err(Error::Invalid), 1)));
        delta["high"] = json!("4");
        delta["totals"] = json!([{"singer_id":user_sync::id().unwrap(),"confirmed_plays":1}]);
        assert!(matches!(run(Some(delta)), (Err(Error::Invalid), 1)));
    }

    #[test]
    fn first_write_after_server_keepalive_expiry_succeeds_once() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::time::Instant;

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let root = format!("http://{}", server.local_addr().unwrap());
        let (closed, idle) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for n in 0..2 {
                let until = Instant::now() + Duration::from_secs(5);
                let (mut socket, _) = loop {
                    match server.accept() {
                        Ok(pair) => break pair,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < until =>
                        {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("expected a fresh connection: {e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut input = BufReader::new(&socket);
                let mut length = None;
                let mut line = String::new();
                input.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /v2/erase "));
                loop {
                    line.clear();
                    assert_ne!(input.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = Some(size.trim().parse::<usize>().unwrap());
                    }
                }
                let mut body = vec![0; length.unwrap()];
                input.read_exact(&mut body).unwrap();
                let request: Value = serde_json::from_slice(&body).unwrap();
                // The Worker refuses any other field, and nobody needs the name.
                let keys: Vec<_> = request.as_object().unwrap().keys().collect();
                let mut contract: Value = serde_json::from_str(include_str!(
                    "../../../../tests/fixtures/account_stats_v2/contract.json"
                ))
                .unwrap();
                let contract = contract["worker"]["erase"].take();
                assert_eq!(
                    keys,
                    contract.as_object().unwrap().keys().collect::<Vec<_>>()
                );
                assert!(request["sent_ms"].as_u64() > request["confirmed_ms"].as_u64());
                let id = request["request_id"].as_str().unwrap().to_owned();
                let reply = json!({"job_id":id,"epoch":"2","rev":"4",
                    "status":"running","removed":0})
                .to_string();
                requests.push(id);
                write!(socket, "HTTP/1.1 202 Accepted\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}", reply.len(), reply).unwrap();
                if n == 0 {
                    std::thread::sleep(Duration::from_secs(1));
                    drop(socket);
                    closed.send(()).unwrap();
                }
            }
            requests
        });
        let transport = Transport::new(Arc::new(AtomicBool::new(false))).unwrap();
        let send = |id: &str| {
            Work {
                identity: Identity {
                    uid: "42".into(),
                    generation: 1,
                    root: root.clone(),
                },
                account: Arc::default(),
                op: Op::Erase(Erase {
                    request_id: id.into(),
                    epoch: "1".into(),
                    expected_rev: "3".into(),
                    kind: "account".into(),
                    key: None,
                    confirmed_ms: 1,
                    name: Some("Private".into()),
                    old_names: Default::default(),
                    tries: 0,
                    refused: None,
                }),
                deadline: None,
            }
            .send(&transport, || true)
        };
        assert!(matches!(send("first"), Ok(Reply::Job(j)) if j.job_id == "first"));
        idle.recv_timeout(Duration::from_secs(6)).unwrap();
        let result = send("second");
        let requests = worker.join();
        assert!(matches!(result, Ok(Reply::Job(j)) if j.job_id == "second"));
        assert_eq!(requests.unwrap(), ["first", "second"]);
    }

    #[test]
    fn a_step_is_a_post_without_a_body_and_a_look_is_a_get() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let mut requests = vec![];
            for status in ["202 Accepted", "200 OK"] {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(6)))
                    .unwrap();
                let mut bytes = vec![];
                let mut part = [0; 1024];
                while !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = socket.read(&mut part).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&part[..n]);
                }
                let text = String::from_utf8(bytes).unwrap().to_lowercase();
                let (head, body) = text.split_once("\r\n\r\n").unwrap();
                assert!(body.is_empty() && head.contains("x-bilikara-uid: 42"));
                let length = head.lines().find(|l| l.starts_with("content-length"));
                assert!(length.is_none_or(|l| l.ends_with(": 0")));
                assert!(!head.contains("transfer-encoding"));
                requests.push(head.lines().next().unwrap().to_owned());
                let reply =
                    json!({"job_id":"j","status":"running","epoch":"2","rev":"3","removed":100})
                        .to_string();
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
            requests
        });
        let transport = Transport::new(Arc::new(AtomicBool::new(false))).unwrap();
        for op in [Op::Step("j".into()), Op::Status("j".into())] {
            let reply = Work {
                identity: Identity {
                    uid: "42".into(),
                    generation: 1,
                    root: root.clone(),
                },
                account: Arc::default(),
                op,
                deadline: None,
            }
            .send(&transport, || true);
            assert!(matches!(reply, Ok(Reply::Job(j)) if j.removed == 100));
        }
        assert_eq!(
            worker.join().unwrap(),
            ["post /v2/jobs/j http/1.1", "get /v2/jobs/j http/1.1"]
        );
    }

    #[test]
    fn only_the_404_of_a_v2_record_says_that_it_is_missing() {
        // What the Worker answers after a return to v1, byte for byte.
        let v1: Value = serde_json::from_str(r#"{"error":"not_found"}"#).unwrap();
        for body in [v1, json!({"code":"not_found"}), Value::Null] {
            assert!(matches!(failure(404, &body, 0), Error::Retry(0)));
        }
        let missing = json!({"code":"stats_target_missing"});
        assert!(matches!(
            failure(404, &missing, 0),
            Error::Reject(Failure::NotFound)
        ));
    }

    #[test]
    fn upload_shutdown_cancels_pending_http() {
        let stop = Arc::new(AtomicBool::new(false));
        let transport = Transport::new(stop.clone()).unwrap();
        let result = transport.run(async {
            stop.store(true, Ordering::Release);
            std::future::pending().await
        });
        assert_eq!(result, Err(Error::Stale));
    }
}
