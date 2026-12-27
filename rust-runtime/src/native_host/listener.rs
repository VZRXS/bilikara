// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The Host's listening socket, opened again when the system has taken it.
//!
//! iOS drops the sockets of a suspended app. The Host page and every Remote
//! know only this port, so the same port is opened again; no other one is.
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};

/// More resets than this in a row, without one accepted client, are the
/// socket's own state rather than clients that went away.
const RESETS: u32 = 16;
const RETRY: Duration = Duration::from_secs(1);

pub(super) fn bind(address: SocketAddr) -> io::Result<std::net::TcpListener> {
    #[cfg(not(windows))]
    let socket = std::net::TcpListener::bind(address)?;
    #[cfg(windows)]
    let socket = bind_exclusive(address)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

// Without exclusivity Windows can accept a wildcard bind while another
// listener receives the shell's private requests to 127.0.0.1 on that port.
#[cfg(windows)]
fn bind_exclusive(address: SocketAddr) -> io::Result<std::net::TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        SO_EXCLUSIVEADDRUSE, SOCKET_ERROR, SOL_SOCKET, WSAGetLastError, setsockopt,
    };

    let socket = Socket::new(
        Domain::for_address(address),
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    let enabled = 1i32;
    // SAFETY: the socket is live and the option points to a WinSock BOOL
    // for the duration of this synchronous call.
    unsafe {
        if setsockopt(
            socket.as_raw_socket() as _,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&raw const enabled).cast(),
            size_of_val(&enabled) as i32,
        ) == SOCKET_ERROR
        {
            return Err(io::Error::from_raw_os_error(WSAGetLastError()));
        }
    }
    socket.bind(&address.into())?;
    socket.listen(128)?;
    Ok(socket.into())
}

pub(super) struct Health {
    checks: watch::Sender<u64>,
    reopened: AtomicU64,
}
impl Default for Health {
    fn default() -> Self {
        Self {
            checks: watch::Sender::new(0),
            reopened: AtomicU64::new(0),
        }
    }
}
impl Health {
    /// Asks every listener whether it still answers, after a possible suspension.
    pub(super) fn check(&self) {
        self.checks.send_modify(|count| *count += 1);
    }
    pub(super) fn reopened(&self) -> u64 {
        self.reopened.load(Ordering::Relaxed)
    }
}

pub(super) struct Listener {
    socket: Option<TcpListener>,
    address: SocketAddr,
    health: Arc<Health>,
    checks: watch::Receiver<u64>,
    resets: u32,
}
impl Listener {
    pub(super) fn new(socket: std::net::TcpListener, health: Arc<Health>) -> io::Result<Self> {
        let address = socket.local_addr()?;
        Ok(Self {
            socket: Some(TcpListener::from_std(socket)?),
            address,
            checks: health.checks.subscribe(),
            health,
            resets: 0,
        })
    }
    fn open(&self) -> io::Result<TcpListener> {
        TcpListener::from_std(bind(self.address)?)
    }
    async fn failed(&mut self, error: io::Error) {
        if matches!(
            error.kind(),
            io::ErrorKind::ConnectionRefused
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::ConnectionReset
        ) {
            self.resets += 1;
            if self.resets < RESETS {
                return;
            }
        } else if exhausted(&error) {
            // The socket is fine; other files have to be closed first.
            sleep(RETRY).await;
            return;
        }
        self.socket = None;
    }
}
fn exhausted(error: &io::Error) -> bool {
    #[cfg(unix)]
    let codes = [libc::EMFILE, libc::ENFILE, libc::ENOBUFS, libc::ENOMEM];
    // WSAEMFILE and WSAENOBUFS.
    #[cfg(windows)]
    let codes = [10024, 10055];
    error
        .raw_os_error()
        .is_some_and(|code| codes.contains(&code))
}
async fn answers(address: SocketAddr) -> bool {
    let ip = match address {
        SocketAddr::V4(v4) if !v4.ip().is_unspecified() => *v4.ip(),
        _ => Ipv4Addr::LOCALHOST,
    };
    matches!(
        timeout(RETRY, TcpStream::connect((ip, address.port()))).await,
        Ok(Ok(_))
    )
}

impl axum::serve::Listener for Listener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        loop {
            let Some(socket) = &self.socket else {
                match self.open() {
                    Ok(socket) => {
                        self.socket = Some(socket);
                        self.resets = 0;
                        self.health.reopened.fetch_add(1, Ordering::Relaxed);
                        eprintln!("[native-host] listener reopened");
                    }
                    Err(_) => sleep(RETRY).await,
                }
                continue;
            };
            tokio::select! {
                accepted = socket.accept() => match accepted {
                    Ok(client) => {
                        self.resets = 0;
                        return client;
                    }
                    Err(error) => self.failed(error).await,
                },
                asked = self.checks.changed() => {
                    if asked.is_ok() && !answers(self.address).await {
                        self.socket = None;
                    }
                }
            }
        }
    }
    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.address)
    }
}

#[cfg(all(test, windows))]
#[tokio::test]
async fn wildcard_reopens_with_a_live_client_but_not_a_loopback_listener() {
    use axum::serve::Listener as _;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let socket = bind((Ipv4Addr::UNSPECIFIED, 0).into()).unwrap();
    let mut listener = Listener::new(socket, Arc::default()).unwrap();
    let address = (Ipv4Addr::LOCALHOST, listener.address.port());
    let mut client = TcpStream::connect(address).await.unwrap();
    let (mut accepted, _) = timeout(RETRY, listener.accept()).await.unwrap();
    listener.socket = None;
    listener.socket = Some(listener.open().unwrap());
    client.write_all(b"x").await.unwrap();
    assert_eq!(
        timeout(RETRY, accepted.read_u8()).await.unwrap().unwrap(),
        b'x'
    );
    drop((client, accepted));
    listener.socket = None;
    let _held = std::net::TcpListener::bind(address).unwrap();
    assert!(listener.open().is_err());
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use axum::serve::{Listener as _, ListenerExt};
    use std::os::fd::AsRawFd;

    /// How a socket ends behind its owner's back, as in a suspension.
    #[derive(Clone, Copy, Debug)]
    enum Loss {
        /// Accepting fails from then on. Apple systems refuse to do this.
        #[cfg(target_os = "linux")]
        Reported,
        /// The owner waits for ever.
        Silent,
    }
    const LOSSES: &[Loss] = &[
        #[cfg(target_os = "linux")]
        Loss::Reported,
        Loss::Silent,
    ];
    /// A second handle of a listening socket whose first one has an owner.
    struct Held(std::net::TcpListener, std::os::fd::RawFd);
    impl Held {
        fn take_away(self, loss: Loss, health: &Health) {
            let Self(socket, owned) = self;
            match loss {
                #[cfg(target_os = "linux")]
                Loss::Reported => {
                    // SAFETY: a descriptor this test owns.
                    let ended = unsafe { libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR) };
                    assert_eq!(ended, 0);
                }
                Loss::Silent => {
                    let other = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
                    // SAFETY: both descriptors are open; the owner closes its
                    // own as before, whatever it refers to.
                    let replaced = unsafe { libc::dup2(other.as_raw_fd(), owned) };
                    assert_eq!(replaced, owned);
                    drop(socket);
                    health.check();
                }
            }
        }
    }
    fn local() -> (Held, std::net::TcpListener, SocketAddr) {
        let socket = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.set_nonblocking(true).unwrap();
        let address = socket.local_addr().unwrap();
        let held = Held(socket.try_clone().unwrap(), socket.as_raw_fd());
        (held, socket, address)
    }

    #[tokio::test]
    async fn a_lost_socket_comes_back_on_the_same_port() {
        for loss in LOSSES {
            let (held, socket, address) = local();
            let health = Arc::new(Health::default());
            let mut listener = Listener::new(socket, health.clone()).unwrap();
            let serving = tokio::spawn(async move {
                loop {
                    drop(listener.accept().await);
                }
            });
            assert!(TcpStream::connect(address).await.is_ok());
            held.take_away(*loss, &health);
            timeout(Duration::from_secs(10), async {
                while TcpStream::connect(address).await.is_err() {
                    sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{loss:?}: the same port answers again"));
            assert_eq!(health.reopened(), 1, "{loss:?}");
            // A healthy socket stays: neither a check nor its own probe replaces it.
            health.check();
            sleep(Duration::from_millis(100)).await;
            assert!(TcpStream::connect(address).await.is_ok());
            assert_eq!(health.reopened(), 1, "{loss:?}");
            serving.abort();
        }
    }

    #[tokio::test]
    async fn a_check_finds_a_socket_that_reports_no_error() {
        let (_held, socket, _) = local();
        let health = Arc::new(Health::default());
        let mut listener = Listener::new(socket, health.clone()).unwrap();
        // Bound but never listening: it waits for ever and refuses clients.
        let silent = tokio::net::TcpSocket::new_v4().unwrap();
        silent.bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
        listener.address = silent.local_addr().unwrap();
        let address = listener.address;
        drop(silent);
        let serving = tokio::spawn(async move {
            loop {
                drop(listener.accept().await);
            }
        });
        assert!(TcpStream::connect(address).await.is_err());
        health.check();
        timeout(Duration::from_secs(10), async {
            while TcpStream::connect(address).await.is_err() {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the check opened the port");
        assert_eq!(health.reopened(), 1);
        serving.abort();
    }

    #[tokio::test]
    async fn open_requests_of_the_page_survive_a_new_socket() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (held, socket, address) = local();
        let health = Arc::new(Health::default());
        let listener = Listener::new(socket, health.clone()).unwrap();
        let router = axum::Router::new().fallback(
            |axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>| async move {
                peer.ip().to_string()
            },
        );
        let serving = tokio::spawn(
            axum::serve(
                listener.tap_io(|_| {}),
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .into_future(),
        );
        let ask = |mut stream: TcpStream| async move {
            stream
                .write_all(b"GET / HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).await.unwrap();
            assert!(
                answer.starts_with("HTTP/1.1 200") && answer.ends_with("127.0.0.1"),
                "{answer}"
            );
        };
        let early = TcpStream::connect(address).await.unwrap();
        sleep(Duration::from_millis(50)).await;
        held.take_away(Loss::Silent, &health);
        ask(early).await;
        let late = timeout(Duration::from_secs(10), async {
            loop {
                if let Ok(stream) = TcpStream::connect(address).await {
                    break stream;
                }
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        ask(late).await;
        serving.abort();
    }
}
