use reqwest::StatusCode;
mod transport;
use reqwest::header::{ACCEPT_ENCODING, CONTENT_RANGE, HeaderMap, HeaderName, HeaderValue, RANGE};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use transport::{Client, Response};

const DOWNLOAD_SCHEMA_VERSION: u32 = 1;
const MAX_CANDIDATES: usize = 64;
const MAX_HEADERS: usize = 64;
const MAX_HEADER_VALUE_BYTES: usize = 16 * 1024;
const MAX_ATTEMPTS_PER_CANDIDATE: u32 = 5;
const MAX_TIMEOUT_MS: u64 = 24 * 60 * 60 * 1000;
const COPY_BUFFER_BYTES: usize = 256 * 1024;
const MULTIPART_SEGMENT_BYTES: u64 = 5 * 1024 * 1024;
const MAX_MULTIPART_WORKERS: usize = 16;
pub(crate) const MEDIA_IDLE_TIMEOUT: Duration = Duration::from_secs(25);
const SEGMENT_BACKOFF: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];
const PROGRESS_NOTIFY_INTERVAL: Duration = Duration::from_millis(250);
const BILIBILI_UPOS_MIRROR_HOST: &str = "upos-sz-mirrorcoso1.bilivideo.com";
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn multipart_shape(url: &reqwest::Url) -> (u64, usize) {
    if crate::youtube::media_url_allowed(url) {
        // Short audio tracks can be paced by the CDN on a full-body request.
        // Keep ranges small with bounded concurrency, not an unbounded retry
        // or client-rotation loop. Bilibili/general transfers stay unchanged.
        (1024 * 1024, 4)
    } else {
        (MULTIPART_SEGMENT_BYTES, MAX_MULTIPART_WORKERS)
    }
}

fn default_connect_timeout_ms() -> u64 {
    15_000
}

fn default_request_timeout_ms() -> u64 {
    30 * 60 * 1000
}

fn default_attempts_per_candidate() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadCandidate {
    pub url: String,
    #[serde(default)]
    pub headers: Vec<HttpHeader>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadRequest {
    pub schema_version: u32,
    pub candidates: Vec<DownloadCandidate>,
    pub destination: PathBuf,
    #[serde(default = "default_connect_timeout_ms")]
    pub connect_timeout_ms: u64,
    #[serde(default = "default_request_timeout_ms")]
    pub request_timeout_ms: u64,
    #[serde(default = "default_attempts_per_candidate")]
    pub attempts_per_candidate: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadErrorKind {
    InvalidRequest,
    DestinationExists,
    Network,
    HttpStatus,
    Io,
    LengthMismatch,
    SizeLimit,
    EmptyBody,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DownloadError {
    pub kind: DownloadErrorKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

impl DownloadError {
    fn new(kind: DownloadErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            candidate_index: None,
            http_status: None,
        }
    }

    fn for_candidate(mut self, candidate_index: usize) -> Self {
        self.candidate_index = Some(candidate_index);
        self
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for DownloadError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

// The optional retry description is built only from transfer metadata, never URLs or headers.
type TransferCallback<'a> = dyn FnMut(DownloadProgress, Option<&str>) -> bool + 'a;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DownloadResult {
    pub destination: PathBuf,
    pub bytes_written: u64,
    pub content_length: Option<u64>,
    pub candidate_index: usize,
    pub attempt: u32,
    pub segments_used: usize,
    pub workers_used: usize,
    pub host_rewritten: bool,
    pub transport: String,
    pub final_host: String,
    pub elapsed_ms: u64,
    pub average_bytes_per_second: u64,
}

fn media_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("Too many media redirects");
        }
        if attempt
            .previous()
            .first()
            .is_some_and(crate::youtube::media_url_allowed)
            && !crate::youtube::media_url_allowed(attempt.url())
        {
            return attempt.error("YouTube media redirect left the permitted CDN");
        }
        attempt.follow()
    })
}

pub fn download_to_path<F>(
    request: &DownloadRequest,
    mut continue_download: F,
) -> Result<DownloadResult, DownloadError>
where
    F: FnMut(DownloadProgress) -> bool,
{
    download_with_redirects(
        request,
        TransferPurpose::Other {
            maximum_bytes: None,
        },
        media_redirects(),
        &AtomicBool::new(false),
        Some(MEDIA_IDLE_TIMEOUT),
        &mut |progress, _| continue_download(progress),
    )
}

pub(crate) fn download_to_path_cancellable<F>(
    request: &DownloadRequest,
    cancel: &AtomicBool,
    pacing: Option<Arc<crate::download_pacing::Track>>,
    mut continue_download: F,
) -> Result<DownloadResult, DownloadError>
where
    F: FnMut(DownloadProgress, Option<&str>) -> bool,
{
    download_with_redirects(
        request,
        TransferPurpose::Cache(pacing),
        media_redirects(),
        cancel,
        Some(MEDIA_IDLE_TIMEOUT),
        &mut continue_download,
    )
}

#[cfg(feature = "native-host")]
pub(crate) fn download_release_to_path<F>(
    request: &DownloadRequest,
    maximum_bytes: u64,
    mut continue_download: F,
) -> Result<DownloadResult, DownloadError>
where
    F: FnMut(DownloadProgress) -> bool,
{
    download_with_redirects(
        request,
        TransferPurpose::Other {
            maximum_bytes: Some(maximum_bytes),
        },
        crate::http_client::release_redirects(),
        &AtomicBool::new(false),
        None,
        &mut |progress, _| continue_download(progress),
    )
}

enum TransferPurpose {
    Cache(Option<Arc<crate::download_pacing::Track>>),
    Other { maximum_bytes: Option<u64> },
}

fn download_with_redirects(
    request: &DownloadRequest,
    purpose: TransferPurpose,
    redirects: reqwest::redirect::Policy,
    cancel: &AtomicBool,
    idle_timeout: Option<Duration>,
    continue_download: &mut TransferCallback<'_>,
) -> Result<DownloadResult, DownloadError> {
    validate_request(request)?;
    if request.destination.exists() {
        return Err(DownloadError::new(
            DownloadErrorKind::DestinationExists,
            "download destination already exists",
        ));
    }

    let maximum_bytes = match purpose {
        TransferPurpose::Cache(_) => None,
        TransferPurpose::Other { maximum_bytes } => maximum_bytes,
    };
    let client = Client::new(request, redirects, cancel, idle_timeout, purpose)?;

    let mut last_error =
        DownloadError::new(DownloadErrorKind::Network, "all download candidates failed");
    for (candidate_index, candidate) in request.candidates.iter().enumerate() {
        let headers = candidate_headers(candidate).map_err(|error| {
            DownloadError::new(DownloadErrorKind::InvalidRequest, error)
                .for_candidate(candidate_index)
        })?;
        let mut variants = Vec::with_capacity(2);
        if let Some(url) = bilibili_mirror_url(candidate.url.trim()) {
            variants.push((url, true));
        }
        variants.push((candidate.url.trim().to_string(), false));
        for (url, host_rewritten) in variants {
            for attempt in 1..=request.attempts_per_candidate {
                if cancel.load(Ordering::Acquire) {
                    return Err(DownloadError::new(
                        DownloadErrorKind::Cancelled,
                        "download cancelled",
                    )
                    .for_candidate(candidate_index));
                }
                if client.expired() {
                    return Err(DownloadError::new(
                        DownloadErrorKind::Network,
                        "download deadline exceeded",
                    )
                    .for_candidate(candidate_index));
                }
                let retry = last_error.candidate_index.map(|previous| {
                    let reason = last_error.http_status.map_or_else(
                        || format!("{:?}", last_error.kind), |status| format!("HTTP {status}"),
                    );
                    format!("candidate {} failed ({reason}); trying candidate {} (mirror={host_rewritten}, attempt={attempt})",
                        previous + 1, candidate_index + 1)
                });
                if !continue_download(
                    DownloadProgress {
                        downloaded_bytes: 0,
                        total_bytes: None,
                    },
                    retry.as_deref(),
                ) {
                    return Err(DownloadError::new(
                        DownloadErrorKind::Cancelled,
                        "download cancelled",
                    )
                    .for_candidate(candidate_index));
                }

                let outcome = download_candidate(
                    &client,
                    &url,
                    headers.clone(),
                    &request.destination,
                    candidate_index,
                    attempt,
                    host_rewritten,
                    maximum_bytes,
                    continue_download,
                );
                if cancel.load(Ordering::Acquire) {
                    return Err(DownloadError::new(
                        DownloadErrorKind::Cancelled,
                        "download cancelled",
                    )
                    .for_candidate(candidate_index));
                }
                match outcome {
                    Ok(result) => return Ok(result),
                    // Another CDN or another transfer cannot fix a local file
                    // failure. Preserve that error instead of downloading the
                    // entire body again and possibly masking it as a network error.
                    Err(error)
                        if matches!(
                            error.kind,
                            DownloadErrorKind::Cancelled
                                | DownloadErrorKind::SizeLimit
                                | DownloadErrorKind::Io
                                | DownloadErrorKind::DestinationExists
                                | DownloadErrorKind::InvalidRequest
                        ) =>
                    {
                        return Err(error);
                    }
                    Err(error) => last_error = error,
                }
            }
        }
    }
    Err(last_error)
}

fn validate_request(request: &DownloadRequest) -> Result<(), DownloadError> {
    if request.schema_version != DOWNLOAD_SCHEMA_VERSION {
        return Err(DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "unsupported download request schema",
        ));
    }
    if request.candidates.is_empty() || request.candidates.len() > MAX_CANDIDATES {
        return Err(DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "download request must contain between 1 and 64 candidates",
        ));
    }
    if !request.destination.is_absolute() || request.destination.file_name().is_none() {
        return Err(DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "download destination must be an absolute file path",
        ));
    }
    let Some(parent) = request.destination.parent() else {
        return Err(DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "download destination has no parent directory",
        ));
    };
    if !parent.is_dir() {
        return Err(DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "download destination parent does not exist",
        ));
    }
    if request.connect_timeout_ms == 0
        || request.connect_timeout_ms > MAX_TIMEOUT_MS
        || request.request_timeout_ms == 0
        || request.request_timeout_ms > MAX_TIMEOUT_MS
    {
        return Err(DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "download timeout is outside the supported range",
        ));
    }
    if request.attempts_per_candidate == 0
        || request.attempts_per_candidate > MAX_ATTEMPTS_PER_CANDIDATE
    {
        return Err(DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "attempts_per_candidate must be between 1 and 5",
        ));
    }

    for candidate in &request.candidates {
        let parsed = reqwest::Url::parse(candidate.url.trim()).map_err(|_| {
            DownloadError::new(DownloadErrorKind::InvalidRequest, "invalid candidate URL")
        })?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(DownloadError::new(
                DownloadErrorKind::InvalidRequest,
                "candidate URL must use HTTP or HTTPS",
            ));
        }
        if candidate.headers.len() > MAX_HEADERS {
            return Err(DownloadError::new(
                DownloadErrorKind::InvalidRequest,
                "candidate contains too many headers",
            ));
        }
    }
    Ok(())
}

fn candidate_headers(candidate: &DownloadCandidate) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    for header in &candidate.headers {
        if header.value.len() > MAX_HEADER_VALUE_BYTES {
            return Err("candidate header value is too large".to_string());
        }
        let name = HeaderName::from_bytes(header.name.trim().as_bytes())
            .map_err(|_| "candidate header name is invalid".to_string())?;
        let value = HeaderValue::from_str(&header.value)
            .map_err(|_| "candidate header value is invalid".to_string())?;
        headers.append(name, value);
    }
    if !headers.contains_key(ACCEPT_ENCODING) {
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    }
    Ok(headers)
}

#[allow(clippy::too_many_arguments)]
fn download_candidate(
    client: &Client,
    url: &str,
    headers: HeaderMap,
    destination: &Path,
    candidate_index: usize,
    attempt: u32,
    host_rewritten: bool,
    maximum_bytes: Option<u64>,
    continue_download: &mut TransferCallback<'_>,
) -> Result<DownloadResult, DownloadError> {
    let started = std::time::Instant::now();
    let parsed_url = reqwest::Url::parse(url).map_err(|_| {
        DownloadError::new(
            DownloadErrorKind::InvalidRequest,
            "candidate URL is invalid",
        )
        .for_candidate(candidate_index)
    })?;
    let transport = parsed_url.scheme().to_string();
    let final_host = parsed_url.host_str().unwrap_or_default().to_string();
    let response = client.get(url, headers.clone()).map_err(|_| {
        DownloadError::new(DownloadErrorKind::Network, "HTTP request failed")
            .for_candidate(candidate_index)
    })?;
    let status = response.status();
    if !status.is_success() {
        let mut error = DownloadError::new(
            DownloadErrorKind::HttpStatus,
            format!("HTTP request returned status {}", status.as_u16()),
        )
        .for_candidate(candidate_index);
        error.http_status = Some(status.as_u16());
        return Err(error);
    }

    let content_length = response.content_length();
    if maximum_bytes.is_some_and(|limit| content_length.is_some_and(|size| size > limit)) {
        return Err(DownloadError::new(
            DownloadErrorKind::SizeLimit,
            "download exceeds its byte limit",
        )
        .for_candidate(candidate_index));
    }
    let temp_path = temporary_path(destination);
    let shape = multipart_shape(&parsed_url);
    let result = if content_length.is_some_and(|length| length > shape.0) {
        drop(response);
        match stream_multipart(
            client,
            url,
            headers.clone(),
            content_length.expect("checked multipart content length"),
            &temp_path,
            destination,
            candidate_index,
            attempt,
            host_rewritten,
            shape,
            continue_download,
        ) {
            Err(MultipartError::RangeUnsupported) => {
                let _ = fs::remove_file(&temp_path);
                let fallback = client.get(url, headers).map_err(|_| {
                    DownloadError::new(DownloadErrorKind::Network, "HTTP fallback request failed")
                        .for_candidate(candidate_index)
                })?;
                let status = fallback.status();
                if !status.is_success() {
                    let mut error = DownloadError::new(
                        DownloadErrorKind::HttpStatus,
                        format!("HTTP fallback request returned status {}", status.as_u16()),
                    )
                    .for_candidate(candidate_index);
                    error.http_status = Some(status.as_u16());
                    Err(error)
                } else {
                    stream_response(
                        fallback,
                        &temp_path,
                        destination,
                        candidate_index,
                        attempt,
                        host_rewritten,
                        maximum_bytes,
                        continue_download,
                    )
                }
            }
            Err(MultipartError::Idle) => Err(DownloadError::new(
                DownloadErrorKind::Network,
                "HTTP range idle timeout after segment retries",
            )
            .for_candidate(candidate_index)),
            Err(MultipartError::Download(error)) => Err(error),
            Ok(result) => Ok(result),
        }
    } else {
        stream_response(
            response,
            &temp_path,
            destination,
            candidate_index,
            attempt,
            host_rewritten,
            maximum_bytes,
            continue_download,
        )
    };
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result.map(|mut completed| {
        let elapsed_ms = u64::try_from(started.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        completed.transport = transport;
        completed.final_host = final_host;
        completed.elapsed_ms = elapsed_ms;
        completed.average_bytes_per_second = completed
            .bytes_written
            .saturating_mul(1_000)
            .checked_div(elapsed_ms)
            .unwrap_or(0);
        completed
    })
}

#[allow(clippy::too_many_arguments)]
fn stream_response(
    mut response: Response,
    temp_path: &Path,
    destination: &Path,
    candidate_index: usize,
    attempt: u32,
    host_rewritten: bool,
    maximum_bytes: Option<u64>,
    continue_download: &mut TransferCallback<'_>,
) -> Result<DownloadResult, DownloadError> {
    let content_length = response.content_length();
    if maximum_bytes.is_some_and(|limit| content_length.is_some_and(|size| size > limit)) {
        return Err(DownloadError::new(
            DownloadErrorKind::SizeLimit,
            "download exceeds its byte limit",
        ));
    }
    let mut output = create_temp_file(temp_path, candidate_index)?;
    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    let mut downloaded_bytes = 0_u64;
    let mut last_reported_bytes = 0_u64;
    let mut last_progress_notification = std::time::Instant::now();

    loop {
        let count = response.read(&mut buffer).map_err(|_| {
            DownloadError::new(DownloadErrorKind::Network, "HTTP response body failed")
                .for_candidate(candidate_index)
        })?;
        if count == 0 {
            break;
        }
        if maximum_bytes.is_some_and(|limit| downloaded_bytes.saturating_add(count as u64) > limit)
        {
            return Err(DownloadError::new(
                DownloadErrorKind::SizeLimit,
                "download exceeds its byte limit",
            ));
        }
        output.write_all(&buffer[..count]).map_err(|_| {
            DownloadError::new(DownloadErrorKind::Io, "failed to write temporary download")
                .for_candidate(candidate_index)
        })?;
        downloaded_bytes = downloaded_bytes.saturating_add(count as u64);
        if last_progress_notification.elapsed() >= PROGRESS_NOTIFY_INTERVAL {
            if !continue_download(
                DownloadProgress {
                    downloaded_bytes,
                    total_bytes: content_length,
                },
                None,
            ) {
                return Err(
                    DownloadError::new(DownloadErrorKind::Cancelled, "download cancelled")
                        .for_candidate(candidate_index),
                );
            }
            last_reported_bytes = downloaded_bytes;
            last_progress_notification = std::time::Instant::now();
        }
    }

    if downloaded_bytes == 0 {
        return Err(DownloadError::new(
            DownloadErrorKind::EmptyBody,
            "HTTP response body was empty",
        )
        .for_candidate(candidate_index));
    }
    if let Some(expected) = content_length
        && downloaded_bytes != expected
    {
        return Err(DownloadError::new(
            DownloadErrorKind::LengthMismatch,
            "HTTP response length did not match Content-Length",
        )
        .for_candidate(candidate_index));
    }
    if last_reported_bytes != downloaded_bytes
        && !continue_download(
            DownloadProgress {
                downloaded_bytes,
                total_bytes: content_length,
            },
            None,
        )
    {
        return Err(
            DownloadError::new(DownloadErrorKind::Cancelled, "download cancelled")
                .for_candidate(candidate_index),
        );
    }
    publish_download(
        output,
        temp_path,
        destination,
        downloaded_bytes,
        content_length,
        candidate_index,
        attempt,
        1,
        1,
        host_rewritten,
    )
}

#[derive(Debug)]
enum MultipartError {
    Idle,
    RangeUnsupported,
    Download(DownloadError),
}

enum SegmentMessage {
    Retrying { segment: usize, retry: usize },
    Failed(MultipartError),
    Finished,
}

fn retry_idle_segment(
    client: &Client,
    mut transfer: impl FnMut() -> Result<(), MultipartError>,
    mut notify: impl FnMut(usize),
) -> Result<(), MultipartError> {
    for (index, delay) in SEGMENT_BACKOFF.iter().enumerate() {
        match transfer() {
            Err(MultipartError::Idle) if !client.cancelled() && !client.expired() => {}
            result => return result,
        }
        notify(index + 1);
        let resume = Instant::now() + *delay;
        while !client.cancelled() && !client.expired() && Instant::now() < resume {
            thread::sleep(
                resume
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50)),
            );
        }
    }
    transfer()
}

#[allow(clippy::too_many_arguments)]
fn stream_multipart(
    client: &Client,
    url: &str,
    headers: HeaderMap,
    content_length: u64,
    temp_path: &Path,
    destination: &Path,
    candidate_index: usize,
    attempt: u32,
    host_rewritten: bool,
    (segment_bytes, max_workers): (u64, usize),
    continue_download: &mut TransferCallback<'_>,
) -> Result<DownloadResult, MultipartError> {
    let output = create_temp_file(temp_path, candidate_index).map_err(MultipartError::Download)?;
    output.set_len(content_length).map_err(|_| {
        MultipartError::Download(
            DownloadError::new(
                DownloadErrorKind::Io,
                "failed to preallocate multipart download",
            )
            .for_candidate(candidate_index),
        )
    })?;

    let segments: Vec<(u64, u64)> = (0..content_length)
        .step_by(segment_bytes as usize)
        .map(|start| {
            let end = start
                .saturating_add(segment_bytes - 1)
                .min(content_length - 1);
            (start, end)
        })
        .collect();
    let worker_count = segments.len().clamp(1, max_workers);
    let segments = Arc::new(segments);
    let next_segment = Arc::new(AtomicUsize::new(0));
    let stopped = Arc::new(AtomicBool::new(false));
    let downloaded_bytes = Arc::new(AtomicU64::new(0));
    let (sender, receiver) = mpsc::channel();
    let mut first_error = None;
    let mut range_unsupported = false;

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let client = client.with_stop(stopped.clone());
            let url = url.to_string();
            let headers = headers.clone();
            let temp_path = temp_path.to_path_buf();
            let segments = Arc::clone(&segments);
            let next_segment = Arc::clone(&next_segment);
            let stopped = Arc::clone(&stopped);
            let downloaded_bytes = Arc::clone(&downloaded_bytes);
            let sender = sender.clone();
            scope.spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    let index = next_segment.fetch_add(1, Ordering::Relaxed);
                    let Some(&(start, end)) = segments.get(index) else {
                        break;
                    };
                    let mut next_byte = start;
                    let result = retry_idle_segment(
                        &client,
                        || {
                            download_segment(
                                &client,
                                &url,
                                headers.clone(),
                                &temp_path,
                                &mut next_byte,
                                end,
                                content_length,
                                candidate_index,
                                &downloaded_bytes,
                            )
                        },
                        |retry| {
                            let _ = sender.send(SegmentMessage::Retrying {
                                segment: index,
                                retry,
                            });
                        },
                    );
                    if let Err(error) = result {
                        let _ = sender.send(SegmentMessage::Failed(error));
                        stopped.store(true, Ordering::Release);
                        break;
                    }
                }
                let _ = sender.send(SegmentMessage::Finished);
            });
        }
        drop(sender);

        let mut finished = 0_usize;
        while finished < worker_count {
            let retry = match receiver.recv_timeout(PROGRESS_NOTIFY_INTERVAL) {
                Ok(SegmentMessage::Retrying { segment, retry }) => Some(format!(
                    "candidate {} (mirror={host_rewritten}) segment {} idle; retry {retry}/{}",
                    candidate_index + 1,
                    segment + 1,
                    SEGMENT_BACKOFF.len()
                )),
                Ok(SegmentMessage::Failed(error)) => {
                    if matches!(error, MultipartError::RangeUnsupported) {
                        range_unsupported = true;
                    }
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                    continue;
                }
                Ok(SegmentMessage::Finished) => {
                    finished += 1;
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if first_error.is_none()
                && !continue_download(
                    DownloadProgress {
                        downloaded_bytes: downloaded_bytes.load(Ordering::Relaxed),
                        total_bytes: Some(content_length),
                    },
                    retry.as_deref(),
                )
            {
                stopped.store(true, Ordering::Release);
                first_error = Some(MultipartError::Download(
                    DownloadError::new(DownloadErrorKind::Cancelled, "download cancelled")
                        .for_candidate(candidate_index),
                ));
            }
        }
    });

    if range_unsupported {
        return Err(MultipartError::RangeUnsupported);
    }
    if let Some(error) = first_error {
        return Err(error);
    }
    let downloaded_bytes = downloaded_bytes.load(Ordering::Relaxed);
    if downloaded_bytes != content_length {
        return Err(MultipartError::Download(
            DownloadError::new(
                DownloadErrorKind::LengthMismatch,
                "multipart response length did not match Content-Length",
            )
            .for_candidate(candidate_index),
        ));
    }
    if !continue_download(
        DownloadProgress {
            downloaded_bytes,
            total_bytes: Some(content_length),
        },
        None,
    ) {
        return Err(MultipartError::Download(
            DownloadError::new(DownloadErrorKind::Cancelled, "download cancelled")
                .for_candidate(candidate_index),
        ));
    }

    publish_download(
        output,
        temp_path,
        destination,
        downloaded_bytes,
        Some(content_length),
        candidate_index,
        attempt,
        segments.len(),
        worker_count,
        host_rewritten,
    )
    .map_err(MultipartError::Download)
}

#[allow(clippy::too_many_arguments)]
fn download_segment(
    client: &Client,
    url: &str,
    mut headers: HeaderMap,
    temp_path: &Path,
    next_byte: &mut u64,
    end: u64,
    total: u64,
    candidate_index: usize,
    downloaded_bytes: &AtomicU64,
) -> Result<(), MultipartError> {
    let start = *next_byte;
    headers.insert(
        RANGE,
        HeaderValue::from_str(&format!("bytes={start}-{end}")).expect("numeric range header"),
    );
    let mut response = client.get(url, headers).map_err(|error| {
        if error.kind() == std::io::ErrorKind::TimedOut {
            return MultipartError::Idle;
        }
        MultipartError::Download(
            DownloadError::new(DownloadErrorKind::Network, "HTTP range request failed")
                .for_candidate(candidate_index),
        )
    })?;
    if response.status() == StatusCode::OK {
        return Err(MultipartError::RangeUnsupported);
    }
    if response.status() != StatusCode::PARTIAL_CONTENT {
        let status = response.status();
        let mut error = DownloadError::new(
            DownloadErrorKind::HttpStatus,
            format!("HTTP range request returned status {}", status.as_u16()),
        )
        .for_candidate(candidate_index);
        error.http_status = Some(status.as_u16());
        return Err(MultipartError::Download(error));
    }
    let expected_content_range = format!("bytes {start}-{end}/{total}");
    let content_range_matches = response
        .headers()
        .get(CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case(&expected_content_range));
    if !content_range_matches {
        return Err(MultipartError::Download(
            DownloadError::new(
                DownloadErrorKind::LengthMismatch,
                "HTTP range response returned an unexpected Content-Range",
            )
            .for_candidate(candidate_index),
        ));
    }

    let expected_length = end - start + 1;
    if response
        .content_length()
        .is_some_and(|length| length != expected_length)
    {
        return Err(MultipartError::Download(
            DownloadError::new(
                DownloadErrorKind::LengthMismatch,
                "HTTP range response returned an unexpected Content-Length",
            )
            .for_candidate(candidate_index),
        ));
    }
    let mut output = OpenOptions::new()
        .write(true)
        .open(temp_path)
        .map_err(|_| {
            MultipartError::Download(
                DownloadError::new(
                    DownloadErrorKind::Io,
                    "failed to open multipart temporary download",
                )
                .for_candidate(candidate_index),
            )
        })?;
    output.seek(SeekFrom::Start(start)).map_err(|_| {
        MultipartError::Download(
            DownloadError::new(
                DownloadErrorKind::Io,
                "failed to seek multipart temporary download",
            )
            .for_candidate(candidate_index),
        )
    })?;

    let mut buffer = vec![0_u8; COPY_BUFFER_BYTES];
    let mut written = 0_u64;
    while written < expected_length {
        let remaining = expected_length - written;
        let limit = remaining.min(buffer.len() as u64) as usize;
        let count = response.read(&mut buffer[..limit]).map_err(|error| {
            if error.kind() == std::io::ErrorKind::TimedOut {
                return MultipartError::Idle;
            }
            MultipartError::Download(
                DownloadError::new(
                    DownloadErrorKind::Network,
                    "HTTP range response body failed",
                )
                .for_candidate(candidate_index),
            )
        })?;
        if count == 0 {
            return Err(MultipartError::Download(
                DownloadError::new(
                    DownloadErrorKind::LengthMismatch,
                    "HTTP range response ended before its requested boundary",
                )
                .for_candidate(candidate_index),
            ));
        }
        output.write_all(&buffer[..count]).map_err(|_| {
            MultipartError::Download(
                DownloadError::new(
                    DownloadErrorKind::Io,
                    "failed to write multipart temporary download",
                )
                .for_candidate(candidate_index),
            )
        })?;
        written += count as u64;
        *next_byte += count as u64;
        downloaded_bytes.fetch_add(count as u64, Ordering::Relaxed);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn publish_download(
    output: File,
    temp_path: &Path,
    destination: &Path,
    downloaded_bytes: u64,
    content_length: Option<u64>,
    candidate_index: usize,
    attempt: u32,
    segments_used: usize,
    workers_used: usize,
    host_rewritten: bool,
) -> Result<DownloadResult, DownloadError> {
    output.sync_all().map_err(|error| {
        DownloadError::new(
            DownloadErrorKind::Io,
            crate::file_publication::io_failure_message(
                "failed to flush temporary download",
                &error,
            ),
        )
        .for_candidate(candidate_index)
    })?;
    drop(output);
    crate::file_publication::publish_no_replace(temp_path, destination).map_err(|error| {
        let (kind, message) =
            if error.kind() == std::io::ErrorKind::AlreadyExists || destination.exists() {
                (
                    DownloadErrorKind::DestinationExists,
                    "download destination appeared during transfer".to_owned(),
                )
            } else {
                (
                    DownloadErrorKind::Io,
                    crate::file_publication::io_failure_message(
                        "failed to publish completed download",
                        &error,
                    ),
                )
            };
        DownloadError::new(kind, message).for_candidate(candidate_index)
    })?;
    let _ = fs::remove_file(temp_path);

    Ok(DownloadResult {
        destination: destination.to_path_buf(),
        bytes_written: downloaded_bytes,
        content_length,
        candidate_index,
        attempt,
        segments_used,
        workers_used,
        host_rewritten,
        transport: String::new(),
        final_host: String::new(),
        elapsed_ms: 0,
        average_bytes_per_second: 0,
    })
}

fn bilibili_mirror_url(raw_url: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(raw_url).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let is_bilibili_media = host.ends_with(".bilivideo.com")
        || host.ends_with(".bilivideo.cn")
        || host.ends_with(".bilibilivideo.com")
        || host.ends_with(".akamaized.net");
    if !is_bilibili_media
        || (host == BILIBILI_UPOS_MIRROR_HOST && url.scheme().eq_ignore_ascii_case("http"))
    {
        return None;
    }
    url.set_host(Some(BILIBILI_UPOS_MIRROR_HOST)).ok()?;
    url.set_scheme("http").ok()?;
    url.set_port(None).ok()?;
    Some(url.into())
}

fn create_temp_file(path: &Path, candidate_index: usize) -> Result<File, DownloadError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| {
            DownloadError::new(DownloadErrorKind::Io, "failed to create temporary download")
                .for_candidate(candidate_index)
        })
}

fn temporary_path(destination: &Path) -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = destination
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("download");
    destination.with_file_name(format!(".{name}.{}.{}.part", std::process::id(), sequence))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    const TEST_MULTIPART_BYTES: usize = 20 * 1024 * 1024 * 2 + 17;
    const IDLE_FIXTURE_BYTES: usize = MULTIPART_SEGMENT_BYTES as usize + 17;

    fn test_dir(label: &str) -> PathBuf {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-output")
            .join(format!("{label}-{}-{sequence}", std::process::id()));
        fs::create_dir_all(&path).expect("create test directory");
        path
    }

    fn serve(
        responses: Vec<&'static str>,
    ) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let address = listener.local_addr().expect("test server address");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let handle = thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().expect("accept test request");
                let mut request = vec![0_u8; 16 * 1024];
                let count = stream.read(&mut request).expect("read test request");
                captured
                    .lock()
                    .expect("capture request")
                    .push(String::from_utf8_lossy(&request[..count]).into_owned());
                stream
                    .write_all(response.as_bytes())
                    .expect("write response");
            }
        });
        (format!("http://{address}"), requests, handle)
    }

    fn request(destination: PathBuf, candidates: Vec<DownloadCandidate>) -> DownloadRequest {
        DownloadRequest {
            schema_version: 1,
            candidates,
            destination,
            connect_timeout_ms: 2_000,
            request_timeout_ms: 5_000,
            attempts_per_candidate: 1,
        }
    }

    fn candidate(url: String) -> DownloadCandidate {
        DownloadCandidate {
            url,
            headers: Vec::new(),
        }
    }

    #[test]
    fn bilibili_media_urls_prefer_the_bbdown_mirror_without_changing_the_signature() {
        let source =
            "https://example.mcdn.bilivideo.cn:4483/upgcxcode/track.m4s?deadline=1&upsig=secret";
        let mirrored = bilibili_mirror_url(source).expect("Bilibili media URL is rewritten");
        let parsed = reqwest::Url::parse(&mirrored).expect("parse mirrored URL");

        assert_eq!(parsed.scheme(), "http");
        assert_eq!(parsed.host_str(), Some(BILIBILI_UPOS_MIRROR_HOST));
        assert_eq!(parsed.port(), None);
        assert_eq!(parsed.path(), "/upgcxcode/track.m4s");
        assert_eq!(parsed.query(), Some("deadline=1&upsig=secret"));
        assert!(bilibili_mirror_url(&mirrored).is_none());
        assert!(bilibili_mirror_url("https://example.test/file").is_none());
    }

    #[test]
    fn youtube_small_audio_uses_bounded_ranges_without_changing_other_downloads() {
        let youtube =
            reqwest::Url::parse("https://rr1.googlevideo.com/videoplayback?sig=test").unwrap();
        let bilibili = reqwest::Url::parse("https://example.bilivideo.com/track.m4s").unwrap();
        let unrelated = reqwest::Url::parse("https://example.test/file").unwrap();
        assert_eq!(multipart_shape(&youtube), (1024 * 1024, 4));
        assert_eq!(multipart_shape(&bilibili), (5 * 1024 * 1024, 16));
        assert_eq!(multipart_shape(&unrelated), (5 * 1024 * 1024, 16));
    }

    #[derive(Clone, Copy)]
    enum FirstRangeStall {
        Headers,
        Body(usize),
    }

    fn write_range_response(stream: &mut std::net::TcpStream, bytes: &[u8]) -> bool {
        use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset};
        match stream.write_all(bytes) {
            Ok(()) => true,
            Err(error)
                if matches!(
                    error.kind(),
                    BrokenPipe | ConnectionAborted | ConnectionReset
                ) =>
            {
                false
            }
            Err(error) => panic!("write range response: {error}"),
        }
    }

    #[allow(clippy::type_complexity)]
    fn serve_range_file(
        stall: Option<(FirstRangeStall, usize)>,
    ) -> (
        String,
        Arc<Mutex<Vec<(u64, u64)>>>,
        Arc<AtomicUsize>,
        std::sync::mpsc::Sender<()>,
        thread::JoinHandle<()>,
    ) {
        let file_bytes = if stall.is_some() {
            IDLE_FIXTURE_BYTES
        } else {
            TEST_MULTIPART_BYTES
        };
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind range test server");
        listener
            .set_nonblocking(true)
            .expect("make range listener nonblocking");
        let address = listener.local_addr().expect("range test server address");
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let maximum_active = Arc::new(AtomicUsize::new(0));
        let captured_ranges = Arc::clone(&ranges);
        let captured_maximum = Arc::clone(&maximum_active);
        let (stop, stopping) = std::sync::mpsc::channel();
        let handle = thread::spawn(move || {
            let active = Arc::new(AtomicUsize::new(0));
            let mut handlers = Vec::new();
            loop {
                if !matches!(
                    stopping.try_recv(),
                    Err(std::sync::mpsc::TryRecvError::Empty)
                ) {
                    break;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .set_nonblocking(false)
                            .expect("make range stream blocking");
                        let ranges = Arc::clone(&captured_ranges);
                        let active = Arc::clone(&active);
                        let maximum = Arc::clone(&captured_maximum);
                        handlers.push(thread::spawn(move || {
                            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                            let mut request = Vec::new();
                            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                                let mut chunk = [0_u8; 4096];
                                let count = stream.read(&mut chunk).expect("read range request");
                                if stall.is_some() && request.is_empty() && count == 0 {
                                    // The client can cancel an accepted socket before sending a request.
                                    return;
                                }
                                assert_ne!(count, 0, "range request headers must complete");
                                request.extend_from_slice(&chunk[..count]);
                                assert!(request.len() <= 16 * 1024);
                            }
                            let request = String::from_utf8(request).unwrap();
                            let range = request.lines().find_map(|line| {
                                let value = line.strip_prefix("range: bytes=")?;
                                let (start, end) = value.split_once('-')?;
                                Some((start.parse::<u64>().ok()?, end.parse::<u64>().ok()?))
                            });
                            if let Some((start, end)) = range {
                                let stall_response = {
                                    let mut captured = ranges.lock().expect("capture range");
                                    let previous = captured.iter().filter(|&&range| range == (start, end)).count();
                                    captured.push((start, end));
                                    stall.filter(|(_, count)| start == 0 && previous < *count)
                                };
                                let current = active.fetch_add(1, AtomicOrdering::SeqCst) + 1;
                                maximum.fetch_max(current, AtomicOrdering::SeqCst);
                                thread::sleep(Duration::from_millis(75));
                                let length = end - start + 1;
                                let headers = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {length}\r\nContent-Range: bytes {start}-{end}/{file_bytes}\r\nConnection: close\r\n\r\n"
                                );
                                if let Some((stall, _)) = stall_response {
                                    if let FirstRangeStall::Body(prefix) = stall
                                        && (!write_range_response(&mut stream, headers.as_bytes())
                                            || !write_range_response(&mut stream, &vec![b'x'; prefix])) {
                                        active.fetch_sub(1, AtomicOrdering::SeqCst);
                                        return;
                                    }
                                    let mut byte = [0];
                                    match stream.read(&mut byte) {
                                        Ok(0) => {}
                                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                                        result => panic!("idle socket was not closed: {result:?}"),
                                    }
                                    active.fetch_sub(1, AtomicOrdering::SeqCst);
                                    return;
                                }
                                let block = vec![b'x'; 256 * 1024];
                                let mut remaining = if write_range_response(&mut stream, headers.as_bytes()) { length } else { 0 };
                                while remaining > 0 {
                                    let count = remaining.min(block.len() as u64) as usize;
                                    if !write_range_response(&mut stream, &block[..count]) { break; }
                                    remaining -= count as u64;
                                }
                                active.fetch_sub(1, AtomicOrdering::SeqCst);
                            } else {
                                let headers = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {file_bytes}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                                );
                                let _ = stream.write_all(headers.as_bytes());
                                let block = vec![b'x'; 256 * 1024];
                                let mut remaining = file_bytes;
                                while remaining > 0 {
                                    let count = remaining.min(block.len());
                                    if stream.write_all(&block[..count]).is_err() {
                                        break;
                                    }
                                    remaining -= count;
                                }
                            }
                        }));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("accept range request: {error}"),
                }
            }
            for handler in handlers {
                handler.join().expect("range handler joins");
            }
        });
        (
            format!("http://{address}"),
            ranges,
            maximum_active,
            stop,
            handle,
        )
    }

    #[test]
    fn falls_back_to_the_next_candidate_and_publishes_atomically() {
        let (base, _, server) = serve(vec![
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nvideo",
        ]);
        let root = test_dir("fallback");
        let destination = root.join("track.m4s");
        let mut retries = Vec::new();
        let result = download_to_path_cancellable(
            &request(
                destination.clone(),
                vec![
                    candidate(format!("{base}/primary")),
                    candidate(format!("{base}/backup?sig=private")),
                ],
            ),
            &AtomicBool::new(false),
            None,
            |_, retry| {
                retries.extend(retry.map(str::to_owned));
                true
            },
        )
        .expect("fallback download succeeds");
        server.join().expect("server joins");

        assert_eq!(result.candidate_index, 1);
        assert_eq!(retries.len(), 1);
        assert!(retries[0].contains("trying candidate 2"));
        assert!(!retries[0].contains("private"));
        assert_eq!(result.bytes_written, 5);
        assert_eq!(fs::read(&destination).expect("read output"), b"video");
        assert_eq!(fs::read_dir(&root).expect("read output dir").count(), 1);
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[test]
    fn sends_headers_without_exposing_them_in_results() {
        let (base, requests, server) = serve(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        ]);
        let root = test_dir("headers");
        let destination = root.join("track.m4s");
        let mut input = candidate(format!("{base}/media"));
        input.headers.push(HttpHeader {
            name: "Cookie".to_string(),
            value: "SESSDATA=secret".to_string(),
        });
        download_to_path(&request(destination, vec![input]), |_| true).expect("download succeeds");
        server.join().expect("server joins");

        let request_text = &requests.lock().expect("request capture")[0];
        assert!(request_text.contains("cookie: SESSDATA=secret"));
        assert!(request_text.contains("accept-encoding: identity"));
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[test]
    fn idle_range_retries_only_its_unwritten_bytes_and_publishes_once() {
        for stall in [
            FirstRangeStall::Headers,
            FirstRangeStall::Body(0),
            FirstRangeStall::Body(8192),
        ] {
            let (base, ranges, _, stop, server) = serve_range_file(Some((stall, 1)));
            let root = test_dir("idle-range");
            let input = request(
                root.join("track"),
                vec![candidate(format!("{base}/media?sig=private"))],
            );
            let mut retries = Vec::new();
            let mut previous = 0;
            let result = download_with_redirects(
                &input,
                TransferPurpose::Cache(None),
                media_redirects(),
                &AtomicBool::new(false),
                Some(Duration::from_millis(750)),
                &mut |progress, retry| {
                    assert!(progress.downloaded_bytes >= previous);
                    previous = progress.downloaded_bytes;
                    retries.extend(retry.map(str::to_owned));
                    true
                },
            );
            stop.send(()).unwrap();
            server.join().unwrap();
            let result = result.unwrap();
            let resume = match stall {
                FirstRangeStall::Headers => 0,
                FirstRangeStall::Body(prefix) => prefix as u64,
            };
            let expected = [
                (0, MULTIPART_SEGMENT_BYTES - 1),
                (resume, MULTIPART_SEGMENT_BYTES - 1),
                (MULTIPART_SEGMENT_BYTES, IDLE_FIXTURE_BYTES as u64 - 1),
            ];
            let mut captured = ranges.lock().unwrap().clone();
            captured.sort_unstable();
            assert_eq!(captured, expected);
            assert_eq!(
                retries,
                ["candidate 1 (mirror=false) segment 1 idle; retry 1/2"]
            );
            assert_eq!(previous, IDLE_FIXTURE_BYTES as u64);
            assert_eq!(
                fs::read(result.destination).unwrap(),
                vec![b'x'; IDLE_FIXTURE_BYTES]
            );
            assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn persistent_idle_is_bounded_by_retries_deadline_and_cancellation() {
        for (budget_ms, cancel_on_retry, expected_retries) in
            [(15_000, false, 2), (900, false, 0), (15_000, true, 0)]
        {
            let (base, ranges, _, stop, server) =
                serve_range_file(Some((FirstRangeStall::Headers, usize::MAX)));
            let root = test_dir("idle-budget");
            let mut input = request(root.join("track"), vec![candidate(base)]);
            input.request_timeout_ms = budget_ms;
            let cancel = AtomicBool::new(false);
            let mut notices = 0;
            let result = download_with_redirects(
                &input,
                TransferPurpose::Cache(None),
                media_redirects(),
                &cancel,
                Some(Duration::from_millis(400)),
                &mut |_, retry| {
                    if retry.is_some_and(|notice| notice.contains("segment 1 idle")) {
                        notices += 1;
                        cancel.store(cancel_on_retry, Ordering::Release);
                    }
                    !cancel.load(Ordering::Acquire)
                },
            );
            stop.send(()).unwrap();
            server.join().unwrap();
            assert_eq!(
                result.unwrap_err().kind,
                if cancel_on_retry {
                    DownloadErrorKind::Cancelled
                } else {
                    DownloadErrorKind::Network
                }
            );
            assert_eq!(
                ranges
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|range| range.0 == 0)
                    .count(),
                1 + expected_retries
            );
            if budget_ms == 900 {
                // The total deadline can expire before the first segment idle notice.
                assert!(notices <= 1, "{notices} segment 1 idle notices");
            } else {
                assert_eq!(notices, expected_retries.max(1));
            }
            assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    #[cfg(feature = "native-host")]
    fn pacing_does_not_hide_a_stalled_body() {
        use bilikara_rust::download_pacing::{Input, Policy};
        let (base, ranges, _, stop, server) =
            serve_range_file(Some((FirstRangeStall::Body(0), usize::MAX)));
        let root = test_dir("paced-stall");
        let mut input = request(root.join("media"), vec![candidate(base)]);
        input.request_timeout_ms = 15_000;
        let gate = Arc::new(crate::download_pacing::Gate::default());
        let policy = Policy::default().step(Input {
            stream: Some((1, 1)),
            ..Default::default()
        });
        gate.publish(policy, 0);
        let mut retries = 0;
        let result = download_with_redirects(
            &input,
            TransferPurpose::Cache(Some(gate.track(8))),
            media_redirects(),
            &AtomicBool::new(false),
            Some(Duration::from_millis(500)),
            &mut |_, retry| {
                gate.publish(policy, 0);
                if retry.is_some_and(|r| r.contains("segment 1 idle")) {
                    retries += 1;
                }
                true
            },
        );
        stop.send(()).unwrap();
        server.join().unwrap();
        assert_eq!(result.unwrap_err().kind, DownloadErrorKind::Network);
        assert_eq!(retries, SEGMENT_BACKOFF.len());
        assert_eq!(
            ranges.lock().unwrap().iter().filter(|r| r.0 == 0).count(),
            3
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(feature = "native-host")]
    fn pacing_long_multipart_excludes_wait_without_unthrottling() {
        use bilikara_rust::download_pacing::{Input, Policy};
        // Use the 5 MiB + 17 byte fixture with zero injected stalls.
        let (base, ranges, _, stop, server) = serve_range_file(Some((FirstRangeStall::Headers, 0)));
        let root = test_dir("paced-long");
        let dst = root.join("media");
        let mut input = request(dst.clone(), vec![candidate(base)]);
        input.request_timeout_ms = 2000;
        let gate = Arc::new(crate::download_pacing::Gate::default());
        let track = gate.track(8);
        let policy = Policy::default().step(Input {
            stream: Some((1, 1)),
            downloading: gate.stats(None).0.downloading,
            health: bilikara_rust::download_pacing::Health::Congested,
            ..Default::default()
        });
        assert_eq!(policy.kbps, 8000);
        assert!(policy.urgent.is_none());
        gate.publish(policy, 0);
        let started = Instant::now();
        let download = download_to_path_cancellable(
            &input,
            &AtomicBool::new(false),
            Some(track),
            |_, retry| {
                assert!(retry.is_none());
                gate.publish(policy, started.elapsed().as_millis() as u64);
                true
            },
        );
        stop.send(()).unwrap();
        server.join().unwrap();
        let bytes = fs::read(&dst);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(download.unwrap().bytes_written, IDLE_FIXTURE_BYTES as u64);
        assert!(started.elapsed() >= Duration::from_secs(5));
        assert_eq!(ranges.lock().unwrap().len(), 2);
        assert_eq!(bytes.unwrap(), vec![b'x'; IDLE_FIXTURE_BYTES]);
    }

    #[test]
    #[cfg(feature = "native-host")]
    fn pacing_admits_one_range_then_unblocks_the_same_transfer_when_cast_ends() {
        use bilikara_rust::download_pacing::{Input, Policy};
        let (base, ranges, maximum, stop, server) = serve_range_file(None);
        let root = test_dir("paced");
        let dst = root.join("media");
        let gate = Arc::new(crate::download_pacing::Gate::default());
        let track = gate.track(8);
        gate.publish(
            Policy::default().step(Input {
                stream: Some((1, 1)),
                ..Default::default()
            }),
            0,
        );
        let mut observed = None;
        let download = download_to_path_cancellable(
            &request(dst.clone(), vec![candidate(format!("{base}/media"))]),
            &AtomicBool::new(false),
            Some(track),
            |progress, _| {
                if observed.is_none() && progress.downloaded_bytes > 0 {
                    observed = Some((ranges.lock().unwrap().len(), gate.stats(Some(8)).0));
                    gate.publish(Policy::default(), 0);
                }
                true
            },
        );
        stop.send(()).unwrap();
        server.join().unwrap();
        let result = download.unwrap();
        let (issued, stats) = observed.unwrap();
        assert_eq!(issued, 1);
        assert_eq!(stats.active, 1);
        assert!(stats.waiting > 0);
        assert_eq!(result.bytes_written, TEST_MULTIPART_BYTES as u64);
        assert_eq!(ranges.lock().unwrap().len(), 9);
        assert!(maximum.load(AtomicOrdering::SeqCst) > 1);
        assert_eq!(gate.stats(Some(8)).0.active, 0);
        assert!(!gate.stats(Some(8)).1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(feature = "native-host")]
    fn pacing_fast_budget_admits_parallel_ranges_without_disabling_the_gate() {
        use bilikara_rust::download_pacing::{Health, Input, Policy};
        let (base, ranges, maximum, stop, server) = serve_range_file(None);
        let root = test_dir("paced-fast");
        let dst = root.join("media");
        let gate = Arc::new(crate::download_pacing::Gate::default());
        let policy = (0..10).fold(Policy::default(), |p, t| {
            p.step(Input {
                stream: Some((1, 1)),
                now_ms: t * 1000,
                health: Health::Healthy,
                link: Some((5240, 2882)),
                downloading: true,
                ..Default::default()
            })
        });
        assert_eq!(policy.kbps, 384_000);
        gate.publish(policy, 9000);
        let download = download_to_path_cancellable(
            &request(dst.clone(), vec![candidate(format!("{base}/media"))]),
            &AtomicBool::new(false),
            Some(gate.track(8)),
            |_, _| {
                gate.publish(policy, 9000);
                true
            },
        );
        stop.send(()).unwrap();
        server.join().unwrap();
        let result = download.unwrap();
        let bytes = fs::read(&dst).unwrap();
        fs::remove_dir_all(root).unwrap();
        assert_eq!(result.bytes_written, TEST_MULTIPART_BYTES as u64);
        assert_eq!(bytes.len(), TEST_MULTIPART_BYTES);
        assert!(bytes.iter().all(|&b| b == b'x'));
        assert_eq!(ranges.lock().unwrap().len(), 9);
        assert!(maximum.load(AtomicOrdering::SeqCst) > 2);
        assert!(gate.stats(None).0.granted >= TEST_MULTIPART_BYTES as u64);
    }

    #[test]
    fn large_range_capable_response_uses_concurrent_segments() {
        let (base, ranges, maximum_active, stop, server) = serve_range_file(None);
        let root = test_dir("multipart");
        let destination = root.join("track.m4s");
        let mut progress_updates = Vec::new();
        let result = download_to_path(
            &request(
                destination.clone(),
                vec![candidate(format!("{base}/media"))],
            ),
            |progress| {
                progress_updates.push((Instant::now(), progress));
                true
            },
        );
        // The fixture belongs to this operation, not to a quiet-period timer:
        // a loaded runner may spend over a second preparing a range request.
        stop.send(()).expect("stop range fixture after download");
        server.join().expect("range server joins");
        let result = result.expect("multipart download succeeds");

        let mut captured = ranges.lock().expect("read captured ranges").clone();
        captured.sort_unstable();
        assert!(
            captured.len() > 1,
            "large downloads must use multiple ranges"
        );
        assert!(
            maximum_active.load(AtomicOrdering::SeqCst) > 1,
            "range requests must overlap"
        );
        assert_eq!(captured.first().map(|range| range.0), Some(0));
        assert_eq!(
            captured.last().map(|range| range.1),
            Some(TEST_MULTIPART_BYTES as u64 - 1)
        );
        for pair in captured.windows(2) {
            assert_eq!(pair[0].1 + 1, pair[1].0);
        }
        assert_eq!(captured.len(), 9);
        assert!(
            captured[..8]
                .iter()
                .all(|(start, end)| { end - start + 1 == 5 * 1024 * 1024 })
        );
        assert_eq!(result.bytes_written, TEST_MULTIPART_BYTES as u64);
        assert_eq!(result.segments_used, 9);
        assert_eq!(result.workers_used, 9);
        assert_eq!(result.transport, "http");
        assert_eq!(result.final_host, "127.0.0.1");
        assert!(result.elapsed_ms > 0);
        assert!(result.average_bytes_per_second > 0);
        assert!(
            progress_updates.len() >= 2,
            "start and completion are reported"
        );
        let first_progress = &progress_updates.first().expect("initial progress").1;
        assert_eq!(first_progress.downloaded_bytes, 0);
        assert_eq!(first_progress.total_bytes, None);
        let final_progress = &progress_updates.last().expect("completion progress").1;
        assert_eq!(final_progress.downloaded_bytes, TEST_MULTIPART_BYTES as u64);
        assert_eq!(
            final_progress.total_bytes,
            Some(TEST_MULTIPART_BYTES as u64)
        );
        // Completion is immediate; every earlier update must respect coalescing,
        // regardless of how long the transfer takes on a loaded runner.
        for pair in progress_updates[..progress_updates.len() - 1].windows(2) {
            assert!(
                pair[1].0.duration_since(pair[0].0) >= PROGRESS_NOTIFY_INTERVAL,
                "multipart progress callbacks must be coalesced"
            );
        }
        for pair in progress_updates.windows(2) {
            assert!(pair[1].1.downloaded_bytes >= pair[0].1.downloaded_bytes);
            assert_eq!(pair[1].1.total_bytes, Some(TEST_MULTIPART_BYTES as u64));
        }
        assert_eq!(
            fs::metadata(&destination)
                .expect("read output metadata")
                .len(),
            TEST_MULTIPART_BYTES as u64
        );
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[test]
    fn cancellation_interrupts_stalled_headers_body_and_ranges_and_releases_sockets() {
        use std::net::TcpListener;
        use std::time::Instant;
        for stage in ["headers", "body", "ranges"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            listener.set_nonblocking(true).unwrap();
            let (entered, ready) = mpsc::channel();
            let server = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(6);
                let mut clients = Vec::new();
                let count = if stage == "ranges" { 3 } else { 1 };
                while clients.len() < count {
                    let (mut socket, _) = match listener.accept() {
                        Ok(value) => value,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "missing local test request");
                            thread::sleep(Duration::from_millis(10));
                            continue;
                        }
                        Err(error) => panic!("{error}"),
                    };
                    let entered = entered.clone();
                    clients.push(thread::spawn(move || {
                        // Accepted sockets can inherit the listener's mode on
                        // Windows. Reads here must wait for the bounded timeout.
                        socket.set_nonblocking(false).unwrap();
                        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                        let mut request = Vec::new();
                        while !request.ends_with(b"\r\n\r\n") {
                            let mut byte = [0]; socket.read_exact(&mut byte).unwrap(); request.push(byte[0]);
                        }
                        let request = String::from_utf8(request).unwrap();
                        if stage != "headers" {
                            let range = request.lines().find_map(|line|line.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_owned));
                            let header = if let Some(range) = &range {
                                let (start,end)=range.split_once('-').unwrap();
                                let length=end.parse::<u64>().unwrap()-start.parse::<u64>().unwrap()+1;
                                format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {length}\r\nContent-Range: bytes {range}/6291456\r\nConnection: close\r\n\r\n")
                            } else {
                                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",if stage=="ranges" {6291456} else {1024})
                            };
                            socket.write_all(header.as_bytes()).unwrap();
                            if stage != "ranges" || range.is_some() { entered.send(()).unwrap(); }
                        } else { entered.send(()).unwrap(); }
                        let mut byte=[0];
                        // The peer must actually close its HTTP connection; no
                        // detached reader is allowed to outlive cancellation.
                        // Cancelling an unread response can close with TCP RST
                        // (notably on macOS), rather than a graceful EOF. Both
                        // prove the peer released the socket; a timeout does not.
                        match socket.read(&mut byte) {
                            Ok(0) => {}
                            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
                            result => panic!("stalled socket did not close: {result:?}"),
                        }
                    }));
                }
                for client in clients {
                    client.join().unwrap();
                }
            });
            let root = test_dir(stage);
            let input = request(
                root.join("track.m4s"),
                vec![candidate(format!("{base}/media"))],
            );
            let cancel = AtomicBool::new(false);
            thread::scope(|scope| {
                let download = scope
                    .spawn(|| download_to_path_cancellable(&input, &cancel, None, |_, _| true));
                for _ in 0..if stage == "ranges" { 2 } else { 1 } {
                    ready.recv_timeout(Duration::from_secs(3)).unwrap();
                }
                let started = Instant::now();
                cancel.store(true, Ordering::Release);
                let error = download.join().unwrap().unwrap_err();
                assert_eq!(error.kind, DownloadErrorKind::Cancelled);
                assert!(
                    started.elapsed() < Duration::from_secs(1),
                    "{stage}: cancellation exceeded one second"
                );
                eprintln!("cancel {stage}: {} ms", started.elapsed().as_millis());
            });
            server.join().unwrap();
            assert_eq!(
                fs::read_dir(&root).unwrap().count(),
                0,
                "cancelled staging file leaked"
            );
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn cancellation_and_truncated_bodies_leave_no_output() {
        let (cancel_base, _, cancel_server) = serve(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nvideo",
        ]);
        let cancel_root = test_dir("cancel");
        let cancel_destination = cancel_root.join("track.m4s");
        let error = download_to_path(
            &request(cancel_destination.clone(), vec![candidate(cancel_base)]),
            |progress| progress.downloaded_bytes == 0,
        )
        .expect_err("download is cancelled");
        cancel_server.join().expect("server joins");
        assert_eq!(error.kind, DownloadErrorKind::Cancelled);
        assert!(!cancel_destination.exists());
        assert_eq!(
            fs::read_dir(&cancel_root).expect("read cancel dir").count(),
            0
        );
        fs::remove_dir_all(cancel_root).expect("remove test directory");

        let (short_base, _, short_server) = serve(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nshort",
        ]);
        let short_root = test_dir("short");
        let short_destination = short_root.join("track.m4s");
        let error = download_to_path(
            &request(short_destination.clone(), vec![candidate(short_base)]),
            |_| true,
        )
        .expect_err("truncated response fails");
        short_server.join().expect("server joins");
        assert!(matches!(
            error.kind,
            DownloadErrorKind::Network | DownloadErrorKind::LengthMismatch
        ));
        assert!(!short_destination.exists());
        assert_eq!(
            fs::read_dir(&short_root).expect("read short dir").count(),
            0
        );
        fs::remove_dir_all(short_root).expect("remove test directory");
    }

    #[test]
    fn refuses_to_replace_an_existing_destination() {
        let root = test_dir("existing");
        let destination = root.join("track.m4s");
        fs::write(&destination, b"keep").expect("write existing output");
        let error = download_to_path(
            &request(
                destination.clone(),
                vec![candidate("https://example.invalid/media".to_string())],
            ),
            |_| true,
        )
        .expect_err("existing output is rejected");
        assert_eq!(error.kind, DownloadErrorKind::DestinationExists);
        assert_eq!(
            fs::read(destination).expect("read existing output"),
            b"keep"
        );
        fs::remove_dir_all(root).expect("remove test directory");
    }

    #[test]
    fn local_publication_failure_does_not_redownload_other_candidates() {
        let (base, requests, server) = serve(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nvideo",
        ]);
        let root = test_dir("publication-io");
        let destination = root.join("track.m4s");
        let mut input = request(
            destination.clone(),
            vec![candidate(base.clone()), candidate(base)],
        );
        input.attempts_per_candidate = 2;
        let error = download_to_path(&input, |progress| {
            if progress.downloaded_bytes > 0 {
                // Simulate the OS losing the completed temporary file before
                // publication, through the real transfer/publication boundary.
                for entry in fs::read_dir(&root).unwrap() {
                    fs::remove_file(entry.unwrap().path()).unwrap();
                }
            }
            true
        })
        .expect_err("a local filesystem failure must stop this transfer");
        server.join().unwrap();
        assert_eq!(error.kind, DownloadErrorKind::Io);
        assert_eq!(error.candidate_index, Some(0));
        assert!(
            error
                .message
                .starts_with("failed to publish completed download")
        );
        assert_eq!(requests.lock().unwrap().len(), 1);
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn refuses_to_replace_a_destination_created_during_transfer() {
        let (base, _, server) = serve(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nvideo",
        ]);
        let root = test_dir("destination-race");
        let destination = root.join("track.m4s");
        let raced_destination = destination.clone();
        let error = download_to_path(
            &request(destination.clone(), vec![candidate(base)]),
            move |progress| {
                if progress.downloaded_bytes > 0 && !raced_destination.exists() {
                    fs::write(&raced_destination, b"keep").expect("create raced output");
                }
                true
            },
        )
        .expect_err("raced output is rejected");
        server.join().expect("server joins");

        assert_eq!(error.kind, DownloadErrorKind::DestinationExists);
        assert_eq!(fs::read(&destination).expect("read raced output"), b"keep");
        assert_eq!(fs::read_dir(&root).expect("read output dir").count(), 1);
        fs::remove_dir_all(root).expect("remove test directory");
    }
}
