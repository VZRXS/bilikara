// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::panic::resume_unwind;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::thread::{self, JoinHandle};

/// Environment switch for CI: a missing loopback alias fails instead of skipping.
pub const REQUIRE_LOOPBACK_ALIAS: &str = "BILIKARA_REQUIRE_LOOPBACK_ALIAS";

/// Tests that bind or route through loopback addresses other than 127.0.0.1.
/// Linux and Windows accept all of 127/8; macOS lo0 has only 127.0.0.1 unless
/// aliases are added (`sudo ifconfig lo0 alias <address> up`). Returns false,
/// with the reason on stderr, when one address is not bindable so the caller
/// skips; with BILIKARA_REQUIRE_LOOPBACK_ALIAS=1 (CI) that is a failure.
pub fn loopback_aliases(test: &str, addresses: &[Ipv4Addr]) -> bool {
    loopback_aliases_with(
        test,
        addresses,
        std::env::var(REQUIRE_LOOPBACK_ALIAS).as_deref() == Ok("1"),
    )
}

fn loopback_aliases_with(test: &str, addresses: &[Ipv4Addr], require: bool) -> bool {
    for address in addresses {
        if let Err(error) = std::net::UdpSocket::bind((*address, 0)) {
            let reason = format!(
                "{test}: loopback alias {address} is unavailable ({error}); \
                 on macOS run `sudo ifconfig lo0 alias {address} up`"
            );
            assert!(!require, "{reason} ({REQUIRE_LOOPBACK_ALIAS}=1)");
            eprintln!("skipped {reason}");
            return false;
        }
    }
    true
}

#[test]
fn loopback_alias_probe_skips_or_fails_on_an_unbindable_address() {
    // TEST-NET-1 is never assigned locally, so binding it fails on every OS.
    let unbindable = Ipv4Addr::new(192, 0, 2, 1);
    assert!(loopback_aliases_with("probe", &[Ipv4Addr::LOCALHOST], true));
    assert!(!loopback_aliases_with(
        "probe",
        &[Ipv4Addr::LOCALHOST, unbindable],
        false
    ));
    let required = std::panic::catch_unwind(|| loopback_aliases_with("probe", &[unbindable], true));
    let message = required
        .unwrap_err()
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(
        message.contains("192.0.2.1") && message.contains(REQUIRE_LOOPBACK_ALIAS),
        "{message}"
    );
}

pub fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

fn envelope(body: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>{body}</s:Body></s:Envelope>"
    )
}

/// The answer to an action. `fields` is XML with its out arguments.
pub fn response(action: SoapAction, fields: &str) -> String {
    let name = action.as_str();
    envelope(&format!(
        "<u:{name}Response xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">{fields}</u:{name}Response>"
    ))
}

/// The refusal of an action with a UPnP error code.
pub fn fault(code: u32) -> String {
    envelope(&format!(
        "<s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode><errorDescription>Refused by the test</errorDescription></UPnPError></detail></s:Fault>"
    ))
}

/// A MediaRenderer. `extra` is XML inside its device element. Tests change
/// single parts by replacing text, so each part has to appear only once.
pub fn description(name: &str, extra: &str) -> String {
    let name = name.replace('&', "&amp;").replace('<', "&lt;");
    let service = |kind: &str, path: &str| {
        format!(
            "<service><serviceType>urn:schemas-upnp-org:service:{kind}:1</serviceType><serviceId>urn:upnp-org:serviceId:{kind}</serviceId><SCPDURL>{path}.xml</SCPDURL><controlURL>{path}</controlURL><eventSubURL>{path}/event</eventSubURL></service>"
        )
    };
    format!(
        "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\" configId=\"1\"><specVersion><major>1</major><minor>1</minor></specVersion><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>{name}</friendlyName>{extra}<UDN>uuid:fixture</UDN><serviceList>{}{}</serviceList></device></root>",
        service("AVTransport", "/control"),
        service("ConnectionManager", "/cm"),
    )
}

#[derive(Clone)]
pub struct Reply {
    pub action: Option<SoapAction>,
    pub status: u16,
    pub body: String,
    pub reset: bool,
    pub delay: Option<Duration>,
    pub headers: String,
    pub chunked: bool,
    /// Exact response bytes, for receivers whose framing matters.
    pub verbatim: Option<String>,
}

impl Reply {
    pub fn raw(action: Option<SoapAction>, status: u16, body: impl Into<String>) -> Self {
        Self {
            action,
            status,
            body: body.into(),
            reset: false,
            delay: None,
            headers: String::new(),
            chunked: false,
            verbatim: None,
        }
    }
    pub fn verbatim(status: u16, bytes: impl Into<String>) -> Self {
        Self {
            verbatim: Some(bytes.into()),
            ..Self::raw(None, status, "")
        }
    }
    pub fn ok(action: SoapAction) -> Self {
        Self::fields(action, "")
    }
    pub fn fields(action: SoapAction, fields: &str) -> Self {
        Self::raw(Some(action), 200, response(action, fields))
    }
    pub fn reset(action: SoapAction) -> Self {
        Self {
            reset: true,
            ..Self::ok(action)
        }
    }
    pub fn delayed(mut self, duration: Duration) -> Self {
        self.delay = Some(duration);
        self
    }
}

/// How long the receiver waits for a request, and for a client that does not
/// read its answer. It is longer than a client waits for one answer, because
/// the next request may follow only after that.
const PATIENCE: Duration = HTTP_TIMEOUT.saturating_add(Duration::from_secs(3));
/// Pause between two looks for a connection; tests measure some 50 ms.
const LOOK: Duration = Duration::from_millis(5);
/// Far above the head of any request here.
const MAX_HEAD_BYTES: usize = 64 * 1024;
/// Larger than the pieces of small answers, small enough that a long one
/// passes its limit in the middle of a stream.
const CHUNK_BYTES: usize = 1000;

pub struct Request {
    /// The request line and the header lines, each with its CRLF.
    pub headers: String,
    pub body: String,
    /// When the whole request had arrived.
    pub at: Instant,
    pub peer: SocketAddr,
}

impl Request {
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.trim())
    }
}

fn malformed(reason: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, reason)
}

/// Appends what has arrived, or fails at the end of the stream and of the time.
fn receive(stream: &mut TcpStream, bytes: &mut Vec<u8>, until: Instant) -> io::Result<()> {
    let late = || io::Error::new(ErrorKind::TimedOut, "the client did not finish it");
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(late());
    }
    stream.set_read_timeout(Some(left))?;
    let mut buffer = [0; 4096];
    match stream.read(&mut buffer) {
        Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
        Ok(length) => {
            bytes.extend_from_slice(&buffer[..length]);
            Ok(())
        }
        Err(error) => match error.kind() {
            ErrorKind::Interrupted => Ok(()),
            // Unix and Windows name an expired read differently.
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Err(late()),
            _ => Err(error),
        },
    }
}

fn try_read_request(stream: &mut TcpStream, peer: SocketAddr) -> io::Result<Request> {
    // On Windows and macOS an accepted socket is non-blocking like its listener.
    stream.set_nonblocking(false)?;
    let until = Instant::now() + PATIENCE;
    let mut head = Vec::new();
    let end = loop {
        if let Some(at) = head.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            break at;
        }
        if head.len() > MAX_HEAD_BYTES {
            return Err(malformed("its head is too long"));
        }
        receive(stream, &mut head, until)?;
    };
    let mut body = head.split_off(end + 4);
    head.truncate(end + 2);
    let text = |bytes| String::from_utf8(bytes).map_err(|_| malformed("it is not UTF-8"));
    let mut request = Request {
        headers: text(head)?,
        body: String::new(),
        at: Instant::now(),
        peer,
    };
    if request.header("transfer-encoding").is_some() {
        return Err(malformed("its body has no declared length"));
    }
    let length = match request.header("content-length") {
        Some(value) => value
            .parse()
            .ok()
            .filter(|length| *length <= dlna_policy::MAX_XML_BYTES)
            .ok_or_else(|| malformed("its length is wrong or too large"))?,
        None => 0,
    };
    while body.len() < length {
        receive(stream, &mut body, until)?;
    }
    if body.len() > length {
        return Err(malformed("its body is longer than declared"));
    }
    request.body = text(body)?;
    request.at = Instant::now();
    Ok(request)
}

pub fn read_request(stream: &mut TcpStream, peer: SocketAddr) -> Request {
    try_read_request(stream, peer)
        .unwrap_or_else(|error| panic!("test receiver: no whole request: {error}"))
}

/// The client closed the connection. Tests cancel requests on purpose.
fn client_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
            | ErrorKind::NotConnected
            // macOS refuses options of a socket that was reset.
            | ErrorKind::InvalidInput
    )
}

impl Reply {
    fn bytes(self) -> Vec<u8> {
        if let Some(exact) = self.verbatim {
            return exact.into_bytes();
        }
        let reason = reqwest::StatusCode::from_u16(self.status)
            .ok()
            .and_then(|status| status.canonical_reason())
            .unwrap_or_default();
        let framing = if self.chunked {
            "Transfer-Encoding: chunked".to_owned()
        } else {
            format!("Content-Length: {}", self.body.len())
        };
        let mut bytes = format!(
            "HTTP/1.1 {} {reason}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nServer: Test/1.0 UPnP/1.1 Receiver/1.0\r\nConnection: close\r\n{framing}\r\n{}\r\n",
            self.status, self.headers
        )
        .into_bytes();
        if self.chunked {
            for chunk in self.body.as_bytes().chunks(CHUNK_BYTES) {
                bytes.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
                bytes.extend_from_slice(chunk);
                bytes.extend_from_slice(b"\r\n");
            }
            bytes.extend_from_slice(b"0\r\n\r\n");
        } else {
            bytes.extend_from_slice(self.body.as_bytes());
        }
        bytes
    }
}

/// Answers and closes. The client may be gone by now, so errors are ignored.
pub fn write_reply(mut stream: TcpStream, reply: Reply) {
    if let Some(delay) = reply.delay {
        thread::sleep(delay);
    }
    if reply.reset {
        // Without time to linger, closing sends RST instead of FIN.
        let _ = socket2::SockRef::from(&stream).set_linger(Some(Duration::ZERO));
        return;
    }
    let _ = stream.set_write_timeout(Some(PATIENCE));
    let _ = stream.write_all(&reply.bytes());
}

/// An answer that is held back must not keep the next request waiting.
fn answer<'scope>(scope: &'scope thread::Scope<'scope, '_>, stream: TcpStream, reply: Reply) {
    if reply.delay.is_some() {
        scope.spawn(move || write_reply(stream, reply));
    } else {
        write_reply(stream, reply);
    }
}

/// The next connection, or None when the receiver has to stop or the time is
/// over. An ordinary accept has no time limit, so this one looks repeatedly.
fn accept(
    listener: &TcpListener,
    stop: &AtomicBool,
    until: Option<Instant>,
) -> Option<(TcpStream, SocketAddr)> {
    loop {
        match listener.accept() {
            Ok(connection) => return Some(connection),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == ErrorKind::Interrupted || client_gone(&error) => {}
            Err(error) => panic!("test receiver: accept failed: {error}"),
        }
        if stop.load(Ordering::SeqCst) || until.is_some_and(|until| Instant::now() >= until) {
            return None;
        }
        thread::sleep(LOOK);
    }
}

/// The thread of a receiver. It ends with its owner and passes its panic on,
/// also when a test forgets to ask for the requests.
struct Server<T> {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<T>>,
}

impl<T: Send + 'static> Server<T> {
    fn start(
        serve: impl FnOnce(&TcpListener, &AtomicBool) -> T + Send + 'static,
    ) -> (SocketAddr, Self) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = thread::Builder::new()
            .name("test receiver".into())
            .spawn(move || serve(&listener, &stopping))
            .unwrap();
        let thread = Some(thread);
        (address, Self { stop, thread })
    }
}

impl<T> Drop for Server<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(Err(panic)) = self.thread.take().map(JoinHandle::join)
            && !thread::panicking()
        {
            resume_unwind(panic);
        }
    }
}

/// Answers a fixed list of requests; after the last one its port is closed.
pub struct Fixture {
    pub address: SocketAddr,
    server: Server<Vec<Request>>,
}

impl Fixture {
    pub fn start(replies: Vec<Reply>) -> Self {
        Self::start_with_request_hook(replies, |_, _| {})
    }

    pub fn start_with_request_hook(
        replies: Vec<Reply>,
        on_request: impl Fn(usize, &Request) + Send + 'static,
    ) -> Self {
        let (address, server) = Server::start(move |listener, stop| {
            let mut requests = Vec::with_capacity(replies.len());
            // The scope ends when the answers that were held back are out.
            thread::scope(|scope| {
                for (index, reply) in replies.into_iter().enumerate() {
                    let Some((stream, request)) = next_request(listener, stop, index, &reply)
                    else {
                        return;
                    };
                    on_request(index, &request);
                    requests.push(request);
                    answer(scope, stream, reply);
                }
            });
            requests
        });
        Self { address, server }
    }

    pub fn join(mut self) -> Vec<Request> {
        let thread = self.server.thread.take().expect("a receiver ends once");
        thread.join().unwrap_or_else(|panic| resume_unwind(panic))
    }

    /// What discovery would have made of `description`, without a request.
    pub fn renderer(&self) -> Renderer {
        let location = format!("http://{}/description.xml", self.address);
        let description = dlna_policy::read_description(
            &description("Test receiver", ""),
            &location,
            "",
            "",
            AddressScope::LoopbackOnly,
        )
        .unwrap();
        let mut context = DeviceContext::new(DiscoverySource::Manual, &location, "", "");
        context.udn_hash = Some(identifier_hash(&dlna_policy::device_udn(&description.id)));
        Renderer {
            description,
            local_address: Ipv4Addr::LOCALHOST,
            context,
        }
    }
}

/// The request that `reply` is meant for, or None when the receiver has to stop.
fn next_request(
    listener: &TcpListener,
    stop: &AtomicBool,
    index: usize,
    reply: &Reply,
) -> Option<(TcpStream, Request)> {
    let awaited = reply.action.map_or("any request", SoapAction::as_str);
    let until = Instant::now() + PATIENCE;
    loop {
        let Some((mut stream, peer)) = accept(listener, stop, Some(until)) else {
            assert!(
                stop.load(Ordering::SeqCst),
                "test receiver: request {index} ({awaited}) did not come"
            );
            return None;
        };
        let request = match try_read_request(&mut stream, peer) {
            Ok(request) => request,
            // Nothing was asked yet, so the reply is still due.
            Err(error) if client_gone(&error) => continue,
            Err(error) => panic!("test receiver: request {index} ({awaited}): {error}"),
        };
        if let Some(action) = reply.action {
            let sent = request.header("soapaction").unwrap_or_default();
            assert!(
                sent.starts_with('"') && sent.ends_with(&format!("#{}\"", action.as_str())),
                "test receiver: request {index} ({awaited}) has the action {sent:?}"
            );
        }
        return Some((stream, request));
    }
}

/// DpsPlayer 5.2.0.2's exact answer to an unpaired source's description GET:
/// pupnp declares and sends its built-in 49-byte `text/html` status page.
pub const DPSPLAYER_UNPAIRED_204: &str = "HTTP/1.1 204 No Content\r\nSERVER: UPnP/1.0, Portable SDK for UPnP devices/17.1.8on windows\r\nCONNECTION: close\r\nAccess-Control-Allow-Origin: http://conn.dolphinstar.cn\r\nAccess-Control-Allow-Methods: POST,GET,OPTIONS\r\nAccess-Control-Allow-Headers: content-type,soapaction,DPS-DST\r\nCONTENT-LENGTH: 49\r\nAccept-Ranges: bytes\r\nCONTENT-TYPE: text/html\r\n\r\n<html><body><h1>204 No Content</h1></body></html>";

/// Gives every GET the same answer. Any other method fails the test, so a
/// count also proves that nothing else was asked.
pub struct CountingFixture {
    pub address: SocketAddr,
    count: Arc<AtomicUsize>,
    _server: Server<()>,
}

impl CountingFixture {
    pub fn start(reply: Reply) -> Self {
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        let (address, server) = Server::start(move |listener, stop| {
            thread::scope(|scope| {
                while let Some((mut stream, peer)) = accept(listener, stop, None) {
                    match try_read_request(&mut stream, peer) {
                        Ok(request) => {
                            let line = request.headers.lines().next().unwrap_or_default();
                            assert!(line.starts_with("GET "), "test receiver: {line}");
                            // Before the answer: whoever has it sees the count.
                            counted.fetch_add(1, Ordering::SeqCst);
                            answer(scope, stream, reply.clone());
                        }
                        Err(error) if client_gone(&error) => {}
                        Err(error) => panic!("test receiver: {error}"),
                    }
                }
            });
        });
        Self {
            address,
            count,
            _server: server,
        }
    }

    pub fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}
