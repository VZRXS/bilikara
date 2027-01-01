// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Interruptible HTTP I/O for the synchronous download coordinator. Dropping a
//! pending reqwest future aborts that request; all range workers still join
//! before staging files or an attempt reservation can be released.
use super::*;
use std::future::Future;
use std::io;

/// The end of a file never waits for a name lookup that no request needs any more.
struct Background(Option<tokio::runtime::Runtime>);
impl std::ops::Deref for Background {
    type Target = tokio::runtime::Runtime;
    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("kept until the drop")
    }
}
impl Drop for Background {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

#[derive(Clone)]
pub(super) struct Client<'a> {
    #[cfg(feature = "native-host")]
    cache_transfer: bool,
    pub(super) media: bool,
    pub(super) facts: TrackFacts,
    pacing: Option<Arc<crate::download_pacing::Track>>,
    http: reqwest::Client,
    runtime: Arc<Background>,
    cancel: &'a CancelCheck<'a>,
    poll: Duration,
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
        let media = matches!(_purpose, TransferPurpose::Cache(_, Some(_)));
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
            if media {
                builder = builder.http1_only();
            }
            #[cfg(test)]
            if let Some(address) = super::cache::PROXY.get() {
                builder = builder.proxy(reqwest::Proxy::http(format!("http://{address}")).unwrap());
            }
            // reqwest's wall timer also runs while the body is deliberately
            // not polled. Paced cache reads use wait()'s active and idle clocks.
            if idle_timeout.is_none() || !matches!(_purpose, TransferPurpose::Cache(Some(_), _)) {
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
            cache_transfer: matches!(_purpose, TransferPurpose::Cache(..)),
            media,
            facts: if let TransferPurpose::Cache(_, Some(f)) = &_purpose {
                f.clone()
            } else {
                TrackFacts::default()
            },
            patient: matches!(_purpose, TransferPurpose::Other { patient: true, .. }),
            pacing: match _purpose {
                TransferPurpose::Cache(track, _) => track,
                _ => None,
            },
            http,
            runtime: Arc::new(Background(Some(runtime))),
            cancel,
            poll: Duration::from_millis(50),
            stopped: None,
            idle_timeout,
            deadline: idle_timeout
                .map(|_| Instant::now() + Duration::from_millis(request.request_timeout_ms)),
        })
    }

    pub(super) fn limited(&self) -> bool {
        self.pacing.as_ref().is_some_and(|p| p.limited())
    }
    pub(super) fn interruptible(&self, cancel: &'a CancelCheck<'a>, ms: u64) -> Self {
        Self {
            cancel,
            poll: Duration::from_millis(ms),
            ..self.clone()
        }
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
                match tokio::time::timeout(self.poll, &mut future).await {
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
        self.get_when_ready(url, headers, || {})
    }
    pub(super) fn get_when_ready(
        &self,
        url: &str,
        headers: HeaderMap,
        sent: impl FnOnce(),
    ) -> io::Result<Response<'a>> {
        let slot = self
            .pacing
            .as_ref()
            .map(|t| t.request(false, || self.admit()))
            .transpose()?;
        let mut request = self.build_get(url, headers).map_err(io::Error::other)?;
        if self.media {
            request.headers_mut().remove(reqwest::header::COOKIE);
        }
        let parsed = request.url().clone();
        if self.media && self.facts.denied(&parsed).is_some() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let last_data = Instant::now();
        let response = self.wait(last_data, || async move {
            sent();
            self.http.execute(request).await
        })?;
        let code = response.status().as_u16();
        if self.media && cache_download::refused(code) {
            for host in [parsed.host_str(), response.url().host_str()]
                .into_iter()
                .flatten()
            {
                self.facts
                    .0
                    .lock()
                    .unwrap()
                    .refused
                    .insert(host.into(), code);
                SPEEDS
                    .lock()
                    .unwrap()
                    .insert(host.into(), (Instant::now() + REMEMBER, 0));
            }
        }
        Ok(Response {
            client: self.clone(),
            _slot: slot,
            total: None,
            response,
            buffer: Vec::new(),
            offset: 0,
            last_data,
        })
    }
}

pub(super) struct Response<'a> {
    pub(super) total: Option<u64>,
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
        self.total.or_else(|| self.response.content_length())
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

#[cfg(test)]
impl Client<'_> {
    pub(super) fn local_proxy(&mut self, address: std::net::SocketAddr) {
        self.http = reqwest::Client::builder()
            .proxy(reqwest::Proxy::http(format!("http://{address}")).unwrap())
            .http1_only()
            .build()
            .unwrap();
    }
}

#[cfg(test)]
#[test]
fn the_end_does_not_wait_for_a_lookup_that_hangs() {
    let (release, hangs) = std::sync::mpsc::channel::<()>();
    let (ended, end) = std::sync::mpsc::channel();
    let (started, start) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let runtime = Background(Some(runtime));
        runtime.spawn_blocking(move || {
            started.send(()).unwrap();
            let _ = hangs.recv();
        });
        start.recv().unwrap();
        drop(runtime);
        ended.send(()).unwrap();
    });
    end.recv_timeout(Duration::from_secs(5))
        .expect("dropped at once");
    drop(release);
}
