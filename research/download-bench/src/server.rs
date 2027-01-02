// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Loopback fixture. Every connection, including a rejected one, has its own
//! fault schedule. Count the plaintext accepted by the transport in wire.rs.
use crate::wire::{Socket, Wire};
use crate::{Result, fill, now_us};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::{Method, Request, Response, StatusCode, header};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio_rustls::{TlsAcceptor, rustls};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Http,
    Tls,
    Alpn,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub protocol: Protocol,
    pub port: u16,
    pub total: u64,
    pub rate_bps: u64,
    pub burst: u64,
    pub every: u64,
    pub skip: u64,
    pub first: u64,
    pub slow_bps: u64,
    pub slow_after_bytes: Option<u64>,
    pub slow_after_ms: Option<u64>,
    pub stall_after: Option<u64>,
    pub stall_ms: u64,
    pub pause_percent: Option<u64>,
    pub reset_after: Option<u64>,
    pub limit: Option<usize>,
    pub reject: Option<u16>,
    pub no_range: bool,
    pub slow_pieces: u64,
    pub cold_node: bool,
    pub damage_at: Option<u64>,
}

impl Config {
    pub(super) fn selected(&self, number: u64) -> bool {
        let index = number.saturating_sub(self.skip);
        index > 0
            && (self.first == 0 || index <= self.first)
            && (index - 1).is_multiple_of(self.every.max(1))
    }
}

#[derive(Serialize)]
pub struct Ready {
    pub port: u16,
    pub tls: bool,
    pub cert: Option<std::path::PathBuf>,
}

#[derive(Default, Serialize)]
pub struct Report {
    pub connections: Vec<Connection>,
    pub requests: Vec<Hit>,
    pub unique_bytes: u64,
    pub pause_us: Option<u64>,
    pub pause_bytes: Option<u64>,
    pub t90_us: Option<u64>,
    #[serde(skip)]
    coverage: HashMap<String, Coverage>,
    #[serde(skip)]
    index: HashMap<(usize, u32), usize>,
}

#[derive(Serialize, Default)]
pub struct Connection {
    pub id: usize,
    pub accepted_us: u64,
    pub handshake_us: Option<u64>,
    pub protocol: Option<&'static str>,
    pub selected: bool,
    pub rejected: bool,
    pub wire_bytes: u64,
    pub tcp_sent: Option<u64>,
    pub tcp_retrans: Option<u64>,
    pub reset: bool,
    pub stalled: bool,
    pub slow: bool,
    pub close_us: Option<u64>,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct Hit {
    pub connection: usize,
    pub stream: u32,
    pub path: String,
    pub method: String,
    pub range: Option<String>,
    pub status: u16,
    pub start: u64,
    pub expected: u64,
    pub bytes: u64,
    pub aborted: bool,
    pub request_us: u64,
    pub first_us: Option<u64>,
    pub last_us: Option<u64>,
}

// Keep a union of non-touching half-open spans, including across retries,
// the discarded probe, overlapping hedges and server-side range fallback.
#[derive(Default)]
struct Coverage(BTreeMap<u64, u64>);

impl Coverage {
    fn add(&mut self, mut a: u64, mut b: u64) -> u64 {
        let mut old = 0;
        if let Some((&x, &y)) = self.0.range(..=a).next_back()
            && y >= a
        {
            a = x;
        }
        while let Some((&x, &y)) = self.0.range(a..).next() {
            if x > b {
                break;
            }
            old += y - x;
            b = b.max(y);
            self.0.remove(&x);
        }
        self.0.insert(a, b);
        b - a - old
    }
}

pub(super) type Log = Arc<Mutex<Report>>;

impl Report {
    pub(super) fn length(&self, id: usize, stream: u32) -> u64 {
        self.requests[self.index[&(id, stream)]].expected
    }

    pub(super) fn sent(&mut self, id: usize, stream: u32, n: u64, total: u64) {
        let hit = &mut self.requests[self.index[&(id, stream)]];
        let now = now_us();
        let start = hit.start + hit.bytes;
        hit.bytes += n;
        assert!(hit.bytes <= hit.expected);
        hit.aborted = hit.bytes != hit.expected;
        hit.first_us.get_or_insert(now);
        hit.last_us = Some(now);
        self.unique_bytes += self
            .coverage
            .get_mut(&hit.path)
            .unwrap()
            .add(start, start + n);
        if total > 0 && self.unique_bytes >= total - total / 10 {
            self.t90_us.get_or_insert(now);
        }
    }
}

fn decimal(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // A very large decimal end still means "through EOF".
    Some(s.parse().unwrap_or(u64::MAX))
}

fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (unit, span) = value.trim().split_once('=')?;
    if size == 0 || !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (a, b) = span.split_once('-')?;
    if a.is_empty() {
        let count = decimal(b)?;
        return (count > 0).then(|| (size.saturating_sub(count), size));
    }
    let start = decimal(a)?;
    let end = if b.is_empty() {
        size
    } else {
        decimal(b)?.saturating_add(1).min(size)
    };
    (start < end).then_some((start, end))
}

struct Data {
    damage: Option<u64>,
    pos: u64,
    end: u64,
    seed: u64,
}

impl Data {
    fn next(&mut self, capacity: usize) -> Bytes {
        let n = (self.end - self.pos).min(capacity as u64) as usize;
        let mut buf = vec![0; n];
        fill(self.pos, self.seed, &mut buf);
        if let Some(at) = self.damage
            && (self.pos..self.pos + n as u64).contains(&at)
        {
            buf[(at - self.pos) as usize] ^= 1;
        }
        self.pos += n as u64;
        Bytes::from(buf)
    }
}

impl Body for Data {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, Infallible>>> {
        if self.is_end_stream() {
            return Poll::Ready(None);
        }
        Poll::Ready(Some(Ok(Frame::data(self.next(16 * 1024)))))
    }

    fn is_end_stream(&self) -> bool {
        self.pos == self.end
    }
    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.end - self.pos)
    }
}

#[derive(Clone)]
pub(super) struct Peer {
    pub id: usize,
    pub config: Arc<Config>,
    pub log: Log,
    pub selected: bool,
    pub fault_start: Arc<std::sync::atomic::AtomicU64>,
    pub accepted: u64,
    rejected: bool,
}

impl Peer {
    fn respond<B>(&self, req: Request<B>, stream: u32) -> Response<Data> {
        let path = req.uri().path();
        let resource = path
            .strip_prefix('/')
            .and_then(|p| p.split_once('/'))
            .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)));
        let (size, seed) = resource.unwrap_or_default();
        let all_ranges = req.headers().get_all(header::RANGE);
        let mut fields = all_ranges.iter();
        let raw = fields
            .next()
            .map(|v| v.to_str().unwrap_or("<invalid>").to_owned());
        let head = req.method() == Method::HEAD;
        let mut response = Response::builder();
        let (status, start, end) = if self.rejected {
            (self.config.reject.unwrap_or(429), 0, 0)
        } else if resource.is_none() {
            (404, 0, 0)
        } else if !head && req.method() != Method::GET {
            (405, 0, 0)
        } else if let Some(value) = &raw
            && !self.config.no_range
            && !head
        {
            if let Some((a, b)) = range(value, size).filter(|_| fields.next().is_none()) {
                response =
                    response.header(header::CONTENT_RANGE, format!("bytes {a}-{}/{size}", b - 1));
                (206, a, b)
            } else {
                response = response.header(header::CONTENT_RANGE, format!("bytes */{size}"));
                (416, 0, 0)
            }
        } else {
            (200, 0, size)
        };
        let expected = if head { 0 } else { end - start };
        let mut log = self.log.lock().unwrap();
        let i = log.requests.len();
        let unit = 5 * 1024 * 1024;
        if self.config.slow_pieces > 0
            && i > 0 // The length GET may now also be a bounded Range.
            && status == 206
            && req.uri().query().is_none()
            && start / unit < self.config.slow_pieces
            && (self.config.cold_node || start.is_multiple_of(unit))
        {
            self.fault_start
                .store(start % unit, std::sync::atomic::Ordering::Release);
            log.connections[self.id - 1].selected = true;
        }
        let damage = self.config.damage_at.filter(|at| {
            status == 206
                && !log
                    .requests
                    .iter()
                    .any(|h| h.status == 206 && (h.start..h.start + h.expected).contains(at))
        });
        log.index.insert((self.id, stream), i);
        log.coverage.entry(path.to_owned()).or_default();
        log.requests.push(Hit {
            connection: self.id,
            stream,
            path: path.into(),
            method: req.method().to_string(),
            range: raw,
            status,
            start,
            expected,
            bytes: 0,
            aborted: expected > 0,
            request_us: now_us(),
            first_us: None,
            last_us: None,
        });
        response
            .status(StatusCode::from_u16(status).unwrap())
            .header(header::CONTENT_LENGTH, (end - start).to_string())
            .header(
                header::ACCEPT_RANGES,
                if self.config.no_range {
                    "none"
                } else {
                    "bytes"
                },
            )
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Data {
                damage,
                pos: start,
                end: start + expected,
                seed,
            })
            .unwrap()
    }

    async fn serve<T: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        self,
        io: T,
        h2: bool,
    ) -> Result<()> {
        self.log.lock().unwrap().connections[self.id - 1].protocol =
            Some(if h2 { "h2" } else { "http/1.1" });
        let io = Wire::new(io, self.clone(), h2);
        if h2 {
            let mut conn = h2::server::handshake(io).await?;
            let mut streams = JoinSet::new();
            while let Some(next) = conn.accept().await {
                let (req, mut tx) = next?;
                let response = self.respond(req, tx.stream_id().as_u32());
                let (parts, mut body) = response.into_parts();
                let Ok(mut send) =
                    tx.send_response(Response::from_parts(parts, ()), body.is_end_stream())
                else {
                    continue;
                };
                while streams.try_join_next().is_some() {}
                streams.spawn(async move {
                    while !body.is_end_stream() {
                        send.reserve_capacity((body.end - body.pos).min(16384) as usize);
                        let Some(Ok(n)) = poll_fn(|cx| send.poll_capacity(cx)).await else {
                            break;
                        };
                        let bytes = body.next(n);
                        if send.send_data(bytes, body.is_end_stream()).is_err() {
                            break;
                        }
                    }
                });
            }
        } else {
            let seq = std::sync::atomic::AtomicU32::new(1);
            let service = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                let number = seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                std::future::ready(Ok::<_, Infallible>(self.respond(req, number)))
            });
            hyper::server::conn::http1::Builder::new()
                .writev(false)
                .serve_connection(TokioIo::new(io), service)
                .await?;
        }
        Ok(())
    }

    async fn connect(self, socket: Socket, tls: Option<TlsAcceptor>) -> Result<()> {
        if let Some(acceptor) = tls {
            let stream = acceptor.accept(socket).await?;
            self.log.lock().unwrap().connections[self.id - 1].handshake_us = Some(now_us());
            let h2 = stream.get_ref().1.alpn_protocol() == Some(&b"h2"[..]);
            self.serve(stream, h2).await
        } else {
            self.serve(socket, false).await
        }
    }
}

pub struct Server {
    pub ready: Ready,
    config: Arc<Config>,
    listener: TcpListener,
    tls: Option<TlsAcceptor>,
    _dir: Option<tempfile::TempDir>,
}

impl Server {
    pub async fn bind(config: Config) -> Result<Self> {
        if !matches!(config.reject, None | Some(403 | 429)) {
            return Err("reject must be 403 or 429".into());
        }
        let listener = TcpListener::bind(("127.0.0.1", config.port)).await?;
        let mut ready = Ready {
            port: listener.local_addr()?.port(),
            tls: config.protocol != Protocol::Http,
            cert: None,
        };
        let mut dir = None;
        let mut tls = None;
        if ready.tls {
            let key = rcgen::generate_simple_self_signed(vec![
                "localhost".to_owned(),
                "127.0.0.1".to_owned(),
            ])?;
            let tmp = tempfile::tempdir()?;
            let path = tmp.path().join("localhost.pem");
            std::fs::write(&path, key.cert.pem())?;
            ready.cert = Some(path);
            dir = Some(tmp);
            let pk = rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der());
            let mut server = rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![key.cert.der().clone()], pk.into())?;
            server.alpn_protocols = if config.protocol == Protocol::Alpn {
                vec![b"h2".to_vec(), b"http/1.1".to_vec()]
            } else {
                vec![b"http/1.1".to_vec()]
            };
            tls = Some(TlsAcceptor::from(Arc::new(server)));
        }
        Ok(Self {
            ready,
            config: Arc::new(config),
            listener,
            tls,
            _dir: dir,
        })
    }

    pub async fn run(self, stop: impl Future<Output = ()>) -> Result<Report> {
        tokio::pin!(stop);
        let log = Log::default();
        let mut tasks = JoinSet::<()>::new();
        loop {
            tokio::select! {
                _ = &mut stop => break,
                Some(done) = tasks.join_next(), if !tasks.is_empty() => done?,
                accepted = self.listener.accept() => {
                    let (stream, _) = accepted?;
                    stream.set_nodelay(true)?;
                    let mut report = log.lock().unwrap();
                    let id = report.connections.len()+1;
                    let live = report.connections.iter().filter(|c| c.close_us.is_none()).count();
                    let rejected = self.config.limit.is_some_and(|n| live >= n);
                    let selected = self.config.slow_pieces == 0 && self.config.selected(id as u64);
                    let accepted = now_us();
                    report.connections.push(Connection { id, accepted_us: accepted, selected, rejected,
                        ..Connection::default() });
                    drop(report);
                    let peer = Peer { id, config: self.config.clone(), log: log.clone(), selected,
                        fault_start: Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX)),
                        rejected, accepted };
                    let socket = Socket::new(stream, peer.clone());
                    let tls = self.tls.clone();
                    let records = log.clone();
                    tasks.spawn(async move {
                        let result = peer.connect(socket, tls).await;
                        let mut log = records.lock().unwrap();
                        let conn = &mut log.connections[id-1];
                        conn.close_us = Some(now_us());
                        if conn.error.is_none() {
                            conn.error = result.err().map(|e| e.to_string());
                        }
                    });
                }
            }
        }
        tasks.abort_all();
        while let Some(done) = tasks.join_next().await {
            if let Err(e) = done
                && !e.is_cancelled()
            {
                return Err(e.into());
            }
        }
        let report = std::mem::take(&mut *log.lock().unwrap());
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges() {
        for (input, want) in [
            ("bytes=0-0", Some((0, 1))),
            ("bytes=4-", Some((4, 5))),
            ("bytes=0-5", Some((0, 5))),
            ("bytes=-1", Some((4, 5))),
            ("bytes=-50", Some((0, 5))),
            ("bytes=0-18446744073709551616", Some((0, 5))),
            ("bytes=5-", None),
            ("bytes=-0", None),
            ("bytes=3-2", None),
            ("bytes=-", None),
            ("bytes=1-2,4-4", None),
            ("bytes=+2-3", None),
            ("units=1-2", None),
        ] {
            assert_eq!(range(input, 5), want, "{input}");
        }
        assert_eq!(range("bytes=0-", 0), None);
        assert_eq!(range("bytes=-2", u64::MAX), Some((u64::MAX - 2, u64::MAX)));
    }

    #[test]
    fn duplicate_payload_is_not_new_progress() {
        let mut spans = Coverage::default();
        for (lo, hi, new) in [(7, 9, 2), (2, 5, 3), (4, 8, 2), (3, 5, 0), (0, 10, 3)] {
            assert_eq!(spans.add(lo, hi), new);
        }
    }
}
