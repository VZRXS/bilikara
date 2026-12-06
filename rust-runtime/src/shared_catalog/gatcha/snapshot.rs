//! Only the background maintainer can replace the local CSV and its validators.
use super::*;
use reqwest::{Client, StatusCode, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    sync::atomic::Ordering,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, sleep, sleep_until};

const SNAPSHOT_PATH: &str = "/catalog-snapshot.csv";
const IDLE: Duration = Duration::from_secs(30);
const RATE: usize = 4 * 1024 * 1024;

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
    etag: Option<String>,
    validated: u64,
    next_attempt: u64,
    failures: u32,
}
impl Receipt {
    fn file(&self) -> &str {
        if self.alternate {
            "snapshot-alt.csv"
        } else {
            "snapshot.csv"
        }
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

enum Response {
    Unchanged,
    Downloaded(Index, Option<String>),
}

async fn download(
    client: &Client,
    url: &url::Url,
    etag: Option<&str>,
    dir: &Path,
    stop: &AtomicBool,
    retry_after: &mut u64,
) -> Result<Response, CatalogError> {
    let mut request = client.get(url.clone()).header(header::ACCEPT, "text/csv");
    if let Some(value) = etag {
        request = request.header(header::IF_NONE_MATCH, value);
    }
    let mut res = tokio::time::timeout(IDLE, request.send())
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    if res.status() == StatusCode::NOT_MODIFIED && etag.is_some() {
        return Ok(Response::Unchanged);
    }
    if res.status() == StatusCode::SERVICE_UNAVAILABLE
        || res.status() == StatusCode::TOO_MANY_REQUESTS
    {
        if let Some(seconds) = res
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
        {
            *retry_after = seconds.max(*retry_after);
        }
    }
    if res.status() != StatusCode::OK
        || res
            .content_length()
            .is_some_and(|n| n > sheets::MAX_BYTES as u64)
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
    let validator = res
        .headers()
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty() && v.len() <= 512)
        .map(str::to_owned);
    let staging = dir.join("snapshot.tmp");
    let mut file = fs::File::create(&staging).map_err(|_| unavailable())?;
    let start = Instant::now();
    let mut size = 0;
    while let Some(chunk) = res.chunk().await.map_err(|_| unavailable())? {
        size += chunk.len();
        if size > sheets::MAX_BYTES || stop.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        file.write_all(&chunk).map_err(|_| unavailable())?;
        sleep_until(start + Duration::from_secs_f64(size as f64 / RATE as f64)).await;
    }
    drop(file);
    let index = Index::parse(fs::File::open(staging).map_err(|_| unavailable())?, stop)?;
    Ok(Response::Downloaded(index, validator))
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
            base: base.into(),
        };
        let _ = with_catalog(|s| Ok(s.gatcha.replace(snapshot)));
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
    let mut meta = fs::read(dir.join("receipt.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Receipt>(&b).ok())
        .unwrap_or_default();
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
                continue;
            };
            if stop.load(Ordering::Acquire) {
                return;
            }
            let mut next = meta.clone();
            let mut replacement = None;
            if let Response::Downloaded(fresh, validator) = result {
                let count = fresh.songs.len();
                if let Some(old) = &index
                    && count < old.songs.len().div_ceil(2)
                {
                    let _ = crate::app_state::native_session::with_app(|app| {
                        app.native_diagnostic(
                            &json!({"event":"gatcha-snapshot-rejected", "kind":name, "reason":"缩水，拒绝",
                                "message":format!("有效歌曲数从 {} 降至 {count}", old.songs.len())}),
                            now() as f64,
                        );
                        Ok(())
                    });
                    continue;
                }
                if count == 0 {
                    continue;
                }
                next.alternate = !meta.alternate;
                if fs::rename(dir.join("snapshot.tmp"), dir.join(next.file())).is_err() {
                    break;
                }
                next.etag = validator;
                replacement = Some(Arc::new(fresh));
            }
            next.source = (*name).into();
            next.endpoint = url.to_string();
            next.validated = now();
            next.next_attempt = next.validated + DAY.as_secs();
            next.failures = 0;
            if next.save(&dir).is_err() {
                break;
            }
            if let Some(new_index) = replacement {
                index = Some(new_index);
                let _ = fs::remove_file(dir.join(meta.file()));
            }
            meta = next;
            success = true;
            break;
        }
        if !success {
            if stop.load(Ordering::Acquire) {
                return;
            }
            meta.fail(now(), retry_after);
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
