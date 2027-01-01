// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Interruptible HTTP I/O for the synchronous download coordinator. Dropping a
//! pending reqwest future aborts that request; all range workers still join
//! before staging files or an attempt reservation can be released.
use super::*;
use std::future::Future;
use std::io;

#[derive(Clone)]
pub(super) struct Client<'a> {
    #[cfg(feature = "native-host")]
    cache_transfer: bool,
    pacing: Option<Arc<crate::download_pacing::Track>>,
    http: reqwest::Client,
    runtime: Arc<tokio::runtime::Runtime>,
    cancel: &'a CancelCheck<'a>,
    stopped: Option<Arc<AtomicBool>>,
    /// Goes on with a piece whose connection broke.
    pub(super) patient: bool,
    idle_timeout: Option<Duration>,
    // Native cache's 30-minute budget covers one track attempt, including
    // all candidates, mirror variants, ranges and their retry backoff.
    // Only time blocked by the shared pacing gate is excluded.
    deadline: Option<Instant>,
}

impl<'a> Client<'a> {
    pub(super) fn new(
        request: &DownloadRequest,
        redirects: reqwest::redirect::Policy,
        cancel: &'a CancelCheck<'a>,
        idle_timeout: Option<Duration>,
        _purpose: TransferPurpose,
    ) -> Result<Self, DownloadError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|_| {
                DownloadError::new(
                    DownloadErrorKind::Network,
                    "failed to initialize HTTP runtime",
                )
            })?;
        let http = {
            let _entered = runtime.enter();
            let redirects = if request.candidates.iter().any(|candidate| {
                crate::http_client::has_credentials(
                    &candidate.url,
                    candidate.headers.iter().map(|h| h.name.as_str()),
                )
            }) {
                crate::http_client::credential_redirects(redirects)
            } else {
                redirects
            };
            let mut builder = crate::http_client::async_builder()
                .redirect(redirects)
                .connect_timeout(Duration::from_millis(request.connect_timeout_ms));
            // reqwest's wall timer also runs while the body is deliberately
            // not polled. Paced cache reads use wait()'s active and idle clocks.
            if idle_timeout.is_none() || !matches!(_purpose, TransferPurpose::Cache(Some(_))) {
                builder = builder.timeout(Duration::from_millis(request.request_timeout_ms));
            }
            builder.build().map_err(|_| {
                DownloadError::new(
                    DownloadErrorKind::Network,
                    "failed to initialize HTTP client",
                )
            })?
        };
        Ok(Self {
            #[cfg(feature = "native-host")]
            cache_transfer: matches!(_purpose, TransferPurpose::Cache(_)),
            patient: matches!(_purpose, TransferPurpose::Other { patient: true, .. }),
            pacing: match _purpose {
                TransferPurpose::Cache(track) => track,
                _ => None,
            },
            http,
            runtime: Arc::new(runtime),
            cancel,
            stopped: None,
            idle_timeout,
            deadline: idle_timeout
                .map(|_| Instant::now() + Duration::from_millis(request.request_timeout_ms)),
        })
    }

    pub(super) fn with_stop(&self, stopped: Arc<AtomicBool>) -> Self {
        Self {
            stopped: Some(stopped),
            ..self.clone()
        }
    }

    /// The waits before a piece is asked for again.
    pub(super) fn backoff(&self) -> &'static [Duration] {
        match self.patient {
            true => &RELEASE_BACKOFF,
            false => &SEGMENT_BACKOFF,
        }
    }

    pub(super) fn cancelled(&self) -> bool {
        (self.cancel)()
            || self
                .stopped
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    pub(super) fn expired(&self) -> bool {
        let now = Instant::now();
        self.deadline.is_some_and(|deadline| {
            now >= deadline
                && self
                    .pacing
                    .as_ref()
                    .is_none_or(|track| now.duration_since(deadline) >= track.local_wait(now))
        })
    }

    fn wait<T, F: Future<Output = Result<T, reqwest::Error>>>(
        &self,
        last_data: Instant,
        action: impl FnOnce() -> F,
    ) -> io::Result<T> {
        self.runtime.block_on(async {
            // Cancellation or the total deadline may have elapsed during backoff.
            // Construct the request only after the checks below admit its first poll.
            let mut future = Box::pin(async { action().await });
            loop {
                if self.cancelled() {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "download cancelled",
                    ));
                }
                if self.expired() {
                    return Err(io::Error::other("download deadline exceeded"));
                }
                if self
                    .idle_timeout
                    .is_some_and(|timeout| last_data.elapsed() >= timeout)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "download idle timeout",
                    ));
                }
                match tokio::time::timeout(Duration::from_millis(50), &mut future).await {
                    Ok(result) => return result.map_err(io::Error::other),
                    Err(_) => continue,
                }
            }
        })
    }

    fn admit(&self) -> io::Result<()> {
        if self.cancelled() {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "download cancelled",
            ))
        } else if self.expired() {
            Err(io::Error::other("download deadline exceeded"))
        } else {
            Ok(())
        }
    }

    pub(super) fn build_get(
        &self,
        url: &str,
        headers: HeaderMap,
    ) -> Result<reqwest::Request, reqwest::Error> {
        // Check the actual variant, including any Basic auth derived from its URL.
        // reqwest 0.13.4 also strips these on scheme changes after a redirect.
        let mut request = self.http.get(url).headers(headers).build()?;
        if request.url().scheme() != "https" {
            crate::http_client::remove_credentials(request.headers_mut());
        }
        Ok(request)
    }

    pub(super) fn get(&self, url: &str, headers: HeaderMap) -> io::Result<Response<'a>> {
        let slot = self
            .pacing
            .as_ref()
            .map(|t| t.request(false, || self.admit()))
            .transpose()?;
        let last_data = Instant::now();
        let response = self.wait(last_data, || async move {
            self.http.execute(self.build_get(url, headers)?).await
        })?;
        Ok(Response {
            client: self.clone(),
            _slot: slot,
            response,
            buffer: Vec::new(),
            offset: 0,
            last_data,
        })
    }
}

pub(super) struct Response<'a> {
    _slot: Option<crate::download_pacing::Slot>,
    client: Client<'a>,
    response: reqwest::Response,
    buffer: Vec<u8>,
    offset: usize,
    last_data: Instant,
}

impl Response<'_> {
    pub(super) fn status(&self) -> StatusCode {
        self.response.status()
    }
    pub(super) fn headers(&self) -> &HeaderMap {
        self.response.headers()
    }
    pub(super) fn content_length(&self) -> Option<u64> {
        self.response.content_length()
    }
}

impl Read for Response<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        if self.client.cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "download cancelled",
            ));
        }
        let (limit, revision) = if let Some(track) = &self.client.pacing {
            let began = Instant::now();
            let budget = track.read_budget(output.len(), || self.client.admit())?;
            // Local backpressure is not CDN silence. Preserve any previous
            // network idle time, cancellation checks and the active deadline.
            self.last_data += began.elapsed();
            budget
        } else {
            (output.len(), None)
        };
        let mut arrived = 0;
        while self.offset == self.buffer.len() {
            let Some(chunk) = self.client.wait(self.last_data, || self.response.chunk())? else {
                return Ok(0);
            };
            if !chunk.is_empty() {
                self.last_data = Instant::now();
                arrived = chunk.len();
            }
            #[cfg(feature = "native-host")]
            if self.client.cache_transfer {
                crate::native_host::network_diagnostics::add(
                    crate::native_host::network_diagnostics::Download,
                    chunk.len() as u64,
                );
            }
            self.buffer = chunk.to_vec();
            self.offset = 0;
        }
        let count = limit.min(self.buffer.len() - self.offset);
        if let Some(track) = &self.client.pacing {
            track.charged(count, arrived, limit - count, revision);
        }
        output[..count].copy_from_slice(&self.buffer[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}
