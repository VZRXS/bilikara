// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The UDP side of a search: what is asked and when, and where answers and
//! announcements arrive.

use super::*;
use dlna_policy::{AV_TRANSPORT, RENDERER_DEVICE};
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use std::io;
use std::net::{SocketAddr, SocketAddrV4};
use std::task::Poll;
use tokio::io::ReadBuf;
use tokio::net::UdpSocket;

/// UDA 1.1 1.3.2.
pub(super) const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);

/// The usual search time. Some receivers are only heard through what they
/// announce by themselves. UDA leaves the interval to them; this covers one of
/// half a minute and the time for its description. Nobody has to wait for the
/// end, because what is found is shown at once.
pub(super) const SEARCH_WINDOW: Duration = Duration::from_secs(45);

/// UDA 1.1 1.3.2 allows 1 to 5. Devices spread their answers over this many
/// seconds. Two are enough for a home, and with them an answer comes within
/// the three seconds that the Windows firewall leaves for it after a multicast.
const MX: u64 = 2;

/// The default of UDA 1.1 1.3.2. Nothing beyond the own network is accepted.
const TTL: u32 = 2;

/// When the last answers to a question must be here: MX and a second for a
/// slow way, such as a radio that has to wake up.
const ANSWERED_AFTER: Duration = Duration::from_secs(MX + 1);

/// Four questions at once would overrun the receive queue of a weak device.
const QUESTION_GAP: Duration = Duration::from_millis(250);

/// Seconds after the start. Wi-Fi sends a multicast once and without a receipt,
/// so UDA asks to repeat it: two more rounds, each as soon as the answers to
/// the last one are in. The later ones are for receivers that wake up or are
/// switched on meanwhile, and keep the ones in the list from expiring.
const ROUNDS: [u64; 6] = [0, 3, 6, 16, 26, 36];

/// A socket that failed is left alone for this long. An interface that went
/// down fails at once each time, and asking it again would only spin.
const REST: Duration = Duration::from_millis(250);

/// The largest payload of UDP over IPv4 fits, because Windows reports a longer
/// datagram as an error. What is too long for SSDP is refused when it is read.
pub(super) const DATAGRAM_BYTES: usize = 64 * 1024;

/// A receiver may answer to only one of these. The one with the fewest answers
/// comes first, and `ssdp:all`, to which each device sends a whole set, last.
fn targets() -> [String; 4] {
    [
        RENDERER_DEVICE.to_owned(),
        format!("{AV_TRANSPORT}1"),
        "upnp:rootdevice".to_owned(),
        "ssdp:all".to_owned(),
    ]
}

/// UDA 1.1 1.3.2. HOST names the group, wherever a test sends the message.
fn question(target: &str) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {GROUP}\r\nMAN: \"ssdp:discover\"\r\nMX: {MX}\r\nST: {target}\r\nUSER-AGENT: {}\r\n\r\n",
        user_agent()
    )
}

/// All questions of a search of this length, each with its time after the
/// start. A round that could not be answered in time is left out, except for
/// the first one.
pub(super) fn questions(window: Duration) -> Vec<(Duration, String)> {
    let messages = targets().map(|target| question(&target));
    ROUNDS
        .into_iter()
        .map(Duration::from_secs)
        .filter(|start| start.is_zero() || *start + ANSWERED_AFTER <= window)
        .flat_map(|start| {
            (0..)
                .map(move |place| start + QUESTION_GAP * place)
                .zip(messages.clone())
        })
        .collect()
}

/// When the question planned for `planned` may go out, if the one before it
/// went out at `sent`. After a delay the missed ones must not come in a burst.
pub(super) fn question_time(planned: Instant, sent: Option<Instant>) -> Instant {
    sent.map_or(planned, |sent| planned.max(sent + QUESTION_GAP))
}

pub(super) struct Ear {
    socket: UdpSocket,
    /// Of a socket that asks and gets the answers. None for the one that only
    /// listens to announcements.
    pub(super) interface: Option<Ipv4Addr>,
    has_asked: bool,
    rests_until: Option<Instant>,
}

impl Ear {
    pub(super) fn new(socket: UdpSocket, interface: Option<Ipv4Addr>) -> Self {
        Self {
            socket,
            interface,
            has_asked: false,
            rests_until: None,
        }
    }
}

pub(super) struct Ears {
    pub(super) list: Vec<Ear>,
    /// Where the next look begins.
    first: usize,
}

pub(super) struct Datagram {
    pub(super) length: usize,
    pub(super) sender: SocketAddr,
    /// The interface that asked for it. None for an announcement.
    pub(super) reply_on: Option<Ipv4Addr>,
}

impl Ears {
    pub(super) fn new(list: Vec<Ear>) -> Self {
        Self { list, first: 0 }
    }

    /// One socket per interface to ask with, because a multicast leaves through
    /// a single one, and one that listens on all of them. Listening is a help
    /// only: without it the search still works.
    pub(super) fn open(
        interfaces: &[Ipv4Addr],
        notify_port: u16,
        report: &mut impl FnMut(StageResult),
    ) -> Self {
        let mut list = Vec::new();
        for interface in interfaces {
            let since = Instant::now();
            let socket =
                asking_socket(*interface).map_err(|_| DlnaError::new(ErrorCode::SocketBind));
            report(StageResult::new(Stage::SearchBind, since, None, &socket));
            list.extend(socket.ok().map(|socket| Ear::new(socket, Some(*interface))));
        }
        let mut report_listening = |stage, since, result: Result<(), DlnaError>| {
            let mut stage = StageResult::new(stage, since, None, &result);
            if result.is_err() {
                stage.disposition = Disposition::Ignored;
            }
            report(stage);
        };
        let since = Instant::now();
        match listening_socket(notify_port) {
            Err(_) => report_listening(
                Stage::NotifyListen,
                since,
                Err(DlnaError::new(ErrorCode::SocketBind)),
            ),
            Ok(socket) => {
                report_listening(Stage::NotifyListen, since, Ok(()));
                let mut joined = false;
                for interface in interfaces {
                    let since = Instant::now();
                    let result = socket
                        .join_multicast_v4(*GROUP.ip(), *interface)
                        .map_err(|_| DlnaError::new(ErrorCode::MulticastJoin));
                    joined |= result.is_ok();
                    report_listening(Stage::MulticastJoin, since, result);
                }
                if joined {
                    list.push(Ear::new(socket, None));
                }
            }
        }
        Self::new(list)
    }

    /// Sends one question on each interface. A failure is not the end of an
    /// interface: one that sleeps or changes its network may work next time.
    pub(super) fn ask(
        &mut self,
        message: &str,
        to: SocketAddr,
        report: &mut impl FnMut(StageResult),
    ) {
        for ear in self.list.iter_mut().filter(|ear| ear.interface.is_some()) {
            let since = Instant::now();
            // Not through tokio, which would wait while the queue is full. The
            // question is repeated anyway.
            let sent = SockRef::from(&ear.socket)
                .send_to(message.as_bytes(), &to.into())
                .map_err(|_| DlnaError::new(ErrorCode::SearchSend));
            // One success per interface shows that it works.
            if sent.is_err() || !std::mem::replace(&mut ear.has_asked, true) {
                report(StageResult::new(Stage::SearchSend, since, None, &sent));
            }
        }
    }

    /// The next datagram, or None after a failure of a socket. Each look begins
    /// behind the socket that spoke last, so that a flood on one of them does
    /// not drown the others. Nothing is lost when the future is dropped.
    pub(super) async fn receive(&mut self, buffer: &mut [u8]) -> Option<Datagram> {
        std::future::poll_fn(|context| {
            let now = Instant::now();
            for step in 0..self.list.len() {
                let index = (self.first + step) % self.list.len();
                let ear = &mut self.list[index];
                if ear.rests_until.is_some_and(|until| now < until) {
                    continue;
                }
                ear.rests_until = None;
                let mut space = ReadBuf::new(buffer);
                let Poll::Ready(received) = ear.socket.poll_recv_from(context, &mut space) else {
                    continue;
                };
                self.first = index + 1;
                return Poll::Ready(match received {
                    Ok(sender) => Some(Datagram {
                        length: space.filled().len(),
                        sender,
                        reply_on: ear.interface,
                    }),
                    Err(_) => {
                        ear.rests_until = Some(now + REST);
                        None
                    }
                });
            }
            Poll::Pending
        })
        .await
    }

    /// When a socket that failed is to be looked at again.
    pub(super) fn wake_at(&self) -> Option<Instant> {
        self.list.iter().filter_map(|ear| ear.rests_until).min()
    }

    /// Whether the time of [`Self::wake_at`] has come for a socket.
    pub(super) fn end_rests(&mut self, now: Instant) {
        for ear in &mut self.list {
            ear.rests_until = ear.rests_until.filter(|until| now < *until);
        }
    }
}

fn udp_socket() -> io::Result<Socket> {
    Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
}

fn into_async(socket: Socket) -> io::Result<UdpSocket> {
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

fn asking_socket(interface: Ipv4Addr) -> io::Result<UdpSocket> {
    let socket = udp_socket()?;
    socket.bind(&SocketAddr::from((interface, 0)).into())?;
    // The address of a socket does not choose the way of a multicast.
    socket.set_multicast_if_v4(&interface)?;
    socket.set_multicast_ttl_v4(TTL)?;
    into_async(socket)
}

pub(super) fn listening_socket(port: u16) -> io::Result<UdpSocket> {
    let socket = udp_socket()?;
    // Other programs listen here too, on Windows even a service of the system.
    // Every socket gets its own copy of a multicast.
    socket.set_reuse_address(true)?;
    // macOS and iOS share a port only with this. If it fails, bind decides.
    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())?;
    into_async(socket)
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
