// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Only the background maintainer can replace the local CSV and its validators.
use super::*;
use flate2::write::MultiGzDecoder;
use reqwest::{Client, StatusCode, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::atomic::Ordering,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, sleep, sleep_until};

const SNAPSHOT_PATH: &str = "/catalog-snapshot.csv";
const IDLE: Duration = Duration::from_secs(30);
const RATE: usize = 4 * 1024 * 1024;
const MAX_TRANSFER_BYTES: usize = 2 * sheets::MAX_BYTES;
const MAX_ETAG_BYTES: usize = 512;

fn usable_etag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= MAX_ETAG_BYTES
}

fn read_saved_etag<'de, D: serde::Deserializer<'de>>(data: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(data)?.filter(|tag| usable_etag(tag)))
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Receipt {
    alternate: bool,
    source: String,
    endpoint: String,
    #[serde(default, deserialize_with = "read_saved_etag")]
    etag: Option<String>,
    validated: u64,
    next_attempt: u64,
    failures: u32,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pending_shrinks: HashMap<String, ShrinkObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shrink_reason: Option<ShrinkReason>,
    #[serde(default)]
    shrink_notice_until: u64,
    #[serde(default)]
    last_validation_was_shrink: bool,
}

#[derive(Clone, Deserialize, Serialize)]
struct ShrinkObservation {
    songs: usize,
    #[serde(default, deserialize_with = "read_saved_etag")]
    etag: Option<String>,
    digest: String,
    consecutive: u32,
    first_rejected: u64,
}

impl Receipt {
    fn confirm_shrink(
        &mut self,
        source: &str,
        songs: usize,
        etag: Option<&str>,
        digest: String,
        at: u64,
    ) -> bool {
        if songs == 0 {
            self.pending_shrinks.remove(source);
            return false;
        }
        let previous = self.pending_shrinks.get(source).filter(|obs| {
            obs.songs == songs
                && (obs.digest == digest || etag.is_some() && obs.etag.as_deref() == etag)
        });
        let consecutive = previous.map_or(1, |obs| obs.consecutive.saturating_add(1));
        let first_rejected = previous.map_or(at, |obs| obs.first_rejected);
        self.pending_shrinks.insert(
            source.into(),
            ShrinkObservation {
                songs,
                etag: etag.map(str::to_owned),
                digest,
                consecutive,
                first_rejected,
            },
        );
        consecutive >= 3 && at.saturating_sub(first_rejected) >= 2 * DAY.as_secs()
    }
    fn file(&self) -> &str {
        if self.alternate {
            "snapshot-alt.csv"
        } else {
            "snapshot.csv"
        }
    }
    fn protects_against_shrink_from(&self, source: &str, at: u64) -> bool {
        self.source != source
            && !self.last_validation_was_shrink
            && self.validated != 0
            && at.saturating_sub(self.validated) < DAY.as_secs()
    }
    fn save(&self, dir: &Path) -> std::io::Result<()> {
        let staging = dir.join("receipt.tmp");
        fs::write(&staging, serde_json::to_vec(self)?)?;
        fs::rename(staging, dir.join("receipt.json"))
    }
    fn fail(&mut self, at: u64, retry_after: u64) {
        self.failures = self.failures.saturating_add(1);
        let backoff = 3600 << (self.failures - 1).min(5);
        self.next_attempt = at + retry_after.max(backoff).min(DAY.as_secs());
    }
}

struct Response {
    replacement: Option<(Index, String)>,
    validator: Option<String>,
}

struct CsvWriter<'a, W> {
    output: W,
    remaining: usize,
    digest: Sha256,
    stop: &'a AtomicBool,
}

impl<W: Write> Write for CsvWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.stop.load(Ordering::Acquire) {
            return Err(io::Error::other("catalog download cancelled"));
        }
        if bytes.len() > self.remaining {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "catalog CSV exceeds size limit",
            ));
        }
        let n = self.output.write(bytes)?;
        self.digest.update(&bytes[..n]);
        self.remaining -= n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

async fn copy_body(
    mut res: reqwest::Response,
    writer: &mut impl Write,
    limit: usize,
) -> Result<(), CatalogError> {
    let start = Instant::now();
    let mut transferred = 0;
    while let Some(chunk) = res.chunk().await.map_err(|_| unavailable())? {
        if chunk.len() > limit - transferred {
            return Err(unavailable());
        }
        transferred += chunk.len();
        writer.write_all(&chunk).map_err(|_| unavailable())?;
        sleep_until(start + Duration::from_secs_f64(transferred as f64 / RATE as f64)).await;
    }
    Ok(())
}

async fn download(
    client: &Client,
    url: &url::Url,
    etag: Option<&str>,
    dir: &Path,
    stop: &AtomicBool,
    retry_after: &mut u64,
) -> Result<Response, CatalogError> {
    let mut request = client
        .get(url.clone())
        .header(header::ACCEPT, "text/csv")
        .header(header::ACCEPT_ENCODING, "gzip");
    if let Some(value) = etag {
        request = request.header(header::IF_NONE_MATCH, value);
    }
    let res = tokio::time::timeout(IDLE, request.send())
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    let validator = res
        .headers()
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .filter(|s| usable_etag(s))
        .map(str::to_owned);
    if res.status() == StatusCode::NOT_MODIFIED && etag.is_some() {
        return Ok(Response {
            replacement: None,
            validator: validator.or_else(|| etag.map(str::to_owned)),
        });
    }
    if matches!(
        res.status(),
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS
    ) && let Some(seconds) = res
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
    {
        *retry_after = seconds.max(*retry_after);
    }
    if res.status() != StatusCode::OK
        || !res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| {
                s.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("text/csv")
            })
    {
        return Err(unavailable());
    }
    let mut encodings = res.headers().get_all(header::CONTENT_ENCODING).iter();
    let encoding = encodings
        .next()
        .map(|v| v.to_str())
        .transpose()
        .map_err(|_| unavailable())?
        .unwrap_or("identity");
    if encodings.next().is_some() {
        return Err(unavailable());
    }
    let staging = dir.join("snapshot.tmp");
    let mut file = CsvWriter {
        output: fs::File::create(&staging).map_err(|_| unavailable())?,
        remaining: sheets::MAX_BYTES,
        digest: Sha256::new(),
        stop,
    };
    if encoding.eq_ignore_ascii_case("gzip") {
        let mut decoder = MultiGzDecoder::new(&mut file);
        copy_body(res, &mut decoder, MAX_TRANSFER_BYTES).await?;
        decoder.finish().map_err(|_| unavailable())?;
    } else if encoding.eq_ignore_ascii_case("identity") {
        copy_body(res, &mut file, MAX_TRANSFER_BYTES).await?;
    } else {
        return Err(unavailable());
    }
    let digest = format!("{:x}", file.digest.finalize());
    drop(file.output);
    let index = Index::parse(fs::File::open(staging).map_err(|_| unavailable())?, stop)?;
    Ok(Response {
        replacement: Some((index, digest)),
        validator,
    })
}

fn worker_url(base: &str) -> Option<url::Url> {
    let u = url::Url::parse(base).ok()?;
    let local = matches!(u.host_str(), Some("localhost" | "[::1]" | "127.0.0.1"));
    if !(u.scheme() == "https" || local && u.scheme() == "http")
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.fragment().is_some()
        || u.query().is_some()
    {
        return None;
    }
    u.join(SNAPSHOT_PATH).ok()
}

fn publish(index: &Option<Arc<Index>>, meta: &Receipt, base: &str) {
    if let Some(index) = index {
        let snapshot = Snapshot {
            index: index.clone(),
            source: meta.source.clone(),
            validated: meta.validated,
            failed: meta.failures != 0,
            shrink_reason: meta.shrink_reason,
            shrink_notice_until: meta.shrink_notice_until,
            base: base.into(),
        };
        let _ = with_catalog(|s| Ok(s.gatcha.replace(snapshot)));
    }
}

fn log_shrink(
    source: &str,
    reason: ShrinkReason,
    previous: usize,
    current: usize,
    observation: Option<&ShrinkObservation>,
) {
    let event = match reason {
        ShrinkReason::ShrinkRejected => "gatcha-snapshot-rejected",
        ShrinkReason::ShrinkAcceptedAfterConfirm => "gatcha-snapshot-accepted",
    };
    let _ = crate::app_state::native_session::with_app(|app| {
        app.native_diagnostic(
            &json!({"event":event, "kind":source, "reason":reason, "message":format!("{previous} → {current}"),
                "consecutive":observation.map_or(0, |o| o.consecutive), "first_rejected":observation.map(|o| o.first_rejected)}),
            now() as f64,
        );
        Ok(())
    });
}

struct Update<'a> {
    source: &'a str,
    url: &'a url::Url,
    etag: Option<String>,
    index: Option<Index>,
}

impl Update<'_> {
    fn install(
        self,
        dir: &Path,
        meta: &mut Receipt,
        index: &mut Option<Arc<Index>>,
        confirmed: bool,
    ) -> io::Result<()> {
        let mut next = meta.clone();
        let at = now();
        if confirmed {
            next.pending_shrinks.clear();
            next.shrink_notice_until = at + DAY.as_secs();
        } else {
            next.pending_shrinks.remove(self.source);
        }
        next.last_validation_was_shrink = confirmed;
        next.shrink_reason = confirmed.then_some(ShrinkReason::ShrinkAcceptedAfterConfirm);
        if self.index.is_some() {
            next.alternate = !meta.alternate;
            let file = if confirmed {
                "confirmed.tmp"
            } else {
                "snapshot.tmp"
            };
            fs::rename(dir.join(file), dir.join(next.file()))?;
        }
        next.etag = self.etag;
        next.source = self.source.into();
        next.endpoint = self.url.to_string();
        next.validated = at;
        next.next_attempt = at + DAY.as_secs();
        next.failures = 0;
        next.save(dir)?;
        if let Some(new_index) = self.index {
            if confirmed && let Some(old) = index.as_ref() {
                log_shrink(
                    self.source,
                    ShrinkReason::ShrinkAcceptedAfterConfirm,
                    old.songs.len(),
                    new_index.songs.len(),
                    meta.pending_shrinks.get(self.source),
                );
            }
            *index = Some(Arc::new(new_index));
            let _ = fs::remove_file(dir.join(meta.file()));
        }
        *meta = next;
        Ok(())
    }
}

async fn run(cache: &Path, stop: &AtomicBool) {
    let mut request = CatalogRequest::for_host();
    request.sheets_url = std::env::var("BILIKARA_CATALOG_SHEETS_URL").ok();
    let google = sheets::endpoint(&request).and_then(|s| sheets::google_url(&s).ok());
    let providers = [
        ("worker", worker_url(&request.base_url)),
        ("google", google.clone()),
    ];
    if providers.iter().all(|(_, u)| u.is_none()) {
        return;
    }
    let root = cache.join(".gatcha");
    let hash = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    let dir = root.join(hash(&format!(
        "{}\n{}",
        request.base_url,
        google.as_ref().map_or("", |u| u.as_str())
    )));
    // Adopt an older Sheets-only cache directory in place. The receipt below carries
    // its modification time across the migration, including an interrupted first start.
    if !dir.exists()
        && let Some(url) = &google
    {
        let old = root.join(hash(url.as_str()));
        if old.join("snapshot.csv").is_file() {
            let _ = fs::rename(old, &dir);
        }
    }
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    struct Staging(std::path::PathBuf);
    impl Drop for Staging {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _staging = Staging(dir.join("snapshot.tmp"));
    let confirmed_file = Staging(dir.join("confirmed.tmp"));
    let mut meta = fs::read(dir.join("receipt.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Receipt>(&b).ok())
        .unwrap_or_default();
    // Receipts predating the notice deadline used the acceptance time as validated.
    if meta.shrink_notice_until == 0
        && matches!(
            meta.shrink_reason,
            Some(ShrinkReason::ShrinkAcceptedAfterConfirm)
        )
    {
        meta.shrink_notice_until = meta.validated.saturating_add(DAY.as_secs());
        meta.last_validation_was_shrink = true;
    }
    // One-time import of a previously validated Sheets snapshot. Preserve its actual age.
    if !dir.join("receipt.json").exists()
        && let Some(url) = &google
    {
        let legacy = dir.join("snapshot.csv");
        if let Ok(modified) = fs::metadata(&legacy).and_then(|m| m.modified()) {
            meta.validated = modified
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            meta.source = "google".into();
            meta.endpoint = url.to_string();
            meta.next_attempt = meta.validated.saturating_add(DAY.as_secs());
            let _ = meta.save(&dir);
        }
    }
    let mut index = (meta.validated != 0)
        .then(|| fs::File::open(dir.join(meta.file())).ok())
        .flatten()
        .and_then(|f| Index::parse(f, stop).ok())
        .filter(|index| !index.songs.is_empty())
        .map(Arc::new);
    if index.is_none() && meta.failures == 0 {
        meta.next_attempt = 0;
    }
    publish(&index, &meta, &request.base_url);
    let Ok(client) = crate::http_client::async_builder()
        // Keep chunk lengths in wire bytes even when another crate enables a decoder.
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(IDLE)
        .user_agent(&request.user_agent)
        .build()
    else {
        return;
    };
    loop {
        sleep(Duration::from_secs(
            meta.next_attempt.saturating_sub(now()).min(DAY.as_secs()),
        ))
        .await;
        let mut retry_after = 0;
        let mut success = false;
        let mut deferred = None;
        let mut rejections = Vec::new();
        for (name, url) in &providers {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let Some(url) = url else { continue };
            let etag = meta
                .etag
                .as_deref()
                .filter(|_| index.is_some() && meta.endpoint == url.as_str());
            let Ok(result) = download(&client, url, etag, &dir, stop, &mut retry_after).await
            else {
                if !stop.load(Ordering::Acquire) && meta.pending_shrinks.remove(*name).is_some() {
                    let _ = meta.save(&dir);
                }
                continue;
            };
            if stop.load(Ordering::Acquire) {
                return;
            }
            let mut update = Update {
                source: name,
                url,
                etag: result.validator,
                index: None,
            };
            if let Some((fresh, digest)) = result.replacement {
                let count = fresh.songs.len();
                if let Some(old) = &index
                    && count < old.songs.len().div_ceil(2)
                {
                    let at = now();
                    let confirmed =
                        meta.confirm_shrink(name, count, update.etag.as_deref(), digest, at);
                    rejections.push((
                        *name,
                        old.songs.len(),
                        count,
                        meta.pending_shrinks.get(*name).cloned(),
                    ));
                    // Persist the observation even if the next request is interrupted.
                    let _ = meta.save(&dir);
                    if confirmed
                        && deferred.is_none()
                        && !meta.protects_against_shrink_from(name, at)
                        && fs::rename(dir.join("snapshot.tmp"), &confirmed_file.0).is_ok()
                    {
                        // Retain only the CSV while trying the other provider on memory-limited Hosts.
                        deferred = Some(update);
                    }
                    continue;
                }
                if count == 0 {
                    continue;
                }
                update.index = Some(fresh);
            }
            // A full response or 304 takes priority over every deferred shrink.
            success = update.install(&dir, &mut meta, &mut index, false).is_ok();
            deferred = None;
            break;
        }
        if stop.load(Ordering::Acquire) {
            return;
        }
        let mut accepted = None;
        if let Some(mut update) = deferred
            && let Some(fresh) = fs::File::open(&confirmed_file.0)
                .ok()
                .and_then(|f| Index::parse(f, stop).ok())
        {
            let name = update.source;
            update.index = Some(fresh);
            success = !stop.load(Ordering::Acquire)
                && update.install(&dir, &mut meta, &mut index, true).is_ok();
            accepted = success.then_some(name);
        }
        let _ = fs::remove_file(&confirmed_file.0);
        let rejected = !rejections.is_empty();
        for (name, old, count, obs) in rejections {
            if accepted != Some(name) {
                log_shrink(name, ShrinkReason::ShrinkRejected, old, count, obs.as_ref());
            }
        }
        if !success {
            if stop.load(Ordering::Acquire) {
                return;
            }
            meta.fail(now(), retry_after);
            meta.shrink_reason = rejected.then_some(ShrinkReason::ShrinkRejected);
            let _ = meta.save(&dir);
        }
        publish(&index, &meta, &request.base_url);
        let _ = fs::remove_file(dir.join("snapshot.tmp"));
    }
}

pub(crate) fn maintain(
    cache: &Path,
    stop: &AtomicBool,
    shutdown: tokio::sync::oneshot::Receiver<()>,
) {
    if std::env::var("BILIKARA_GATCHA_SNAPSHOT_ENABLED").as_deref() == Ok("0") {
        return;
    }
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(async {
        tokio::select! {
            _ = run(cache,stop) => {},
            _ = shutdown => {},
        }
    });
    runtime.shutdown_background();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn transfer_limit_applies_before_gzip_decoding() {
        let mut compressor = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        compressor.write_all(b"csv").unwrap();
        let wire = compressor.finish().unwrap();
        for limit in [wire.len() - 1, wire.len()] {
            let response = axum::http::Response::new(wire.clone()).into();
            let mut decoded = MultiGzDecoder::new(Vec::new());
            let result = copy_body(response, &mut decoded, limit).await;
            if limit < wire.len() {
                assert!(result.is_err());
                assert!(decoded.get_ref().is_empty());
            } else {
                result.unwrap();
                assert_eq!(decoded.finish().unwrap(), b"csv");
            }
        }
    }

    #[test]
    fn restored_validators_obey_the_same_byte_limit_for_both_receipt_fields() {
        let mut meta = Receipt::default();
        for length in [MAX_ETAG_BYTES, MAX_ETAG_BYTES + 1] {
            let tag = format!("W/\"{}\"", "x".repeat(length - 4));
            meta.etag = Some(tag.clone());
            meta.confirm_shrink("worker", 3, Some(&tag), "digest".into(), 100);
            let restored: Receipt =
                serde_json::from_value(serde_json::to_value(&meta).unwrap()).unwrap();
            let expected = (length == MAX_ETAG_BYTES).then_some(tag.as_str());
            assert_eq!(restored.etag.as_deref(), expected);
            assert_eq!(restored.pending_shrinks["worker"].etag.as_deref(), expected);
        }
    }

    #[test]
    fn shrink_confirmation_requires_three_matching_results_and_48_hours_per_source() {
        let mut meta = Receipt::default();
        let due = 100 + 2 * DAY.as_secs();
        assert!(!meta.confirm_shrink("worker", 4, Some("v1"), "a".into(), 100));
        assert!(!meta.confirm_shrink("google", 4, Some("v1"), "a".into(), due));
        assert!(!meta.confirm_shrink("worker", 4, Some("v1"), "b".into(), due - 2));
        assert!(!meta.confirm_shrink("worker", 4, Some("v2"), "b".into(), due - 1));
        assert!(meta.confirm_shrink("worker", 4, None, "b".into(), due));
        assert!(!meta.confirm_shrink("worker", 3, None, "b".into(), due));
        assert_eq!(meta.pending_shrinks["worker"].consecutive, 1);
        assert!(!meta.confirm_shrink("worker", 0, None, "empty".into(), due));
        assert!(!meta.pending_shrinks.contains_key("worker"));
    }

    #[test]
    fn another_sources_full_validation_protects_the_cache_for_one_day() {
        let mut meta = Receipt {
            source: "google".into(),
            validated: 100,
            ..Receipt::default()
        };
        let expiry = meta.validated + DAY.as_secs();
        assert!(meta.protects_against_shrink_from("worker", expiry - 1));
        assert!(!meta.protects_against_shrink_from("google", expiry - 1));
        assert!(!meta.protects_against_shrink_from("worker", expiry));
        meta.last_validation_was_shrink = true;
        assert!(!meta.protects_against_shrink_from("worker", expiry - 1));
    }

    #[test]
    fn gzip_budget_is_enforced_on_decoded_bytes() {
        let csv = [b'x'; 8192];
        let mut compressor = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        compressor.write_all(&csv).unwrap();
        let wire = compressor.finish().unwrap();
        assert!(wire.len() < csv.len() - 1);
        let stop = AtomicBool::new(false);
        for limit in [csv.len() - 1, csv.len()] {
            let mut output = Vec::new();
            let mut decoder = MultiGzDecoder::new(CsvWriter {
                output: &mut output,
                remaining: limit,
                digest: Sha256::new(),
                stop: &stop,
            });
            let result = decoder
                .write_all(&wire)
                .and_then(|_| decoder.finish().map(drop));
            if limit == csv.len() {
                result.unwrap();
                assert_eq!(output, csv);
            } else {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
                assert!(output.len() <= limit);
            }
        }
    }

    #[test]
    fn retries_follow_exponential_delays_and_the_bounded_provider_hint() {
        let mut meta = Receipt::default();
        for hours in [1, 2, 4, 8, 16, 24, 24] {
            meta.fail(100, 0);
            assert_eq!(meta.next_attempt, 100 + hours * 3600);
        }
        let mut meta = Receipt::default();
        meta.fail(10, 7200);
        assert_eq!(meta.next_attempt, 7210);
        meta.fail(10, u64::MAX);
        assert_eq!(meta.next_attempt, 10 + DAY.as_secs());
    }
}
