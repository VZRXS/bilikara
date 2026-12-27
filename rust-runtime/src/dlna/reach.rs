// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Whether a receiver can be reached at all, asked before anything is said to
//! it. Networks of one name need not be connected with each other, and a request
//! into the wrong one waits for its whole time limit.
use super::*;
use std::io;
use std::net::SocketAddrV4;

/// A LAN answers within milliseconds. TCP repeats a lost first packet after one
/// second (RFC 6298, 2.1), so one loss is covered.
pub const REACH_LIMIT: Duration = Duration::from_secs(2);

/// Names in reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reach {
    Answered,
    /// Something is there and does not listen (RFC 9293, 3.5.2). What follows
    /// knows more about that.
    Refused,
    Silent,
    NoRoute,
    /// This machine could not ask.
    Unknown,
}

impl Reach {
    /// Whether nothing that is said to this address would arrive.
    pub fn fails(self) -> bool {
        matches!(self, Self::Silent | Self::NoRoute)
    }

    /// Of the newest question among these steps, and how long it took.
    pub fn among<'a>(
        steps: impl DoubleEndedIterator<Item = &'a StageResult>,
    ) -> Option<(Self, Duration)> {
        let step = steps.rev().find(|step| step.stage == Stage::Reach)?;
        let outcome = match (&step.result, step.disposition) {
            (Ok(()), _) => Self::Answered,
            (Err(e), _) if e.is_cancelled() => return None,
            (Err(e), Disposition::Applied) if e.code == ErrorCode::Timeout => Self::Silent,
            (Err(_), Disposition::Applied) => Self::NoRoute,
            (Err(e), _) if e.code == ErrorCode::Connect => Self::Refused,
            (Err(_), _) => Self::Unknown,
        };
        Some((outcome, step.elapsed))
    }

    fn of(error: &io::Error) -> Self {
        // The standard library has no name for a host that is down.
        #[cfg(unix)]
        const HOST_DOWN: i32 = libc::EHOSTDOWN;
        #[cfg(windows)]
        const HOST_DOWN: i32 = 10064;
        match error.kind() {
            io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset => Self::Refused,
            io::ErrorKind::TimedOut => Self::Silent,
            io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::NetworkDown => Self::NoRoute,
            _ if error.raw_os_error() == Some(HOST_DOWN) => Self::NoRoute,
            _ => Self::Unknown,
        }
    }
}

/// Opens one connection and closes it again. `local` is where the requests
/// after it come from; without it the system chooses. An error ends the
/// connection that this step belongs to.
pub(crate) async fn reach(
    local: Option<Ipv4Addr>,
    target: SocketAddrV4,
    limit: Duration,
    cancel: &CancellationToken,
) -> (StageResult, Result<(), DlnaError>) {
    let since = Instant::now();
    let connect = async {
        #[cfg(test)]
        if silence::holds(target) {
            return std::future::pending().await;
        }
        let socket = tokio::net::TcpSocket::new_v4()?;
        if let Some(local) = local {
            socket.bind(SocketAddrV4::new(local, 0).into())?;
        }
        socket.connect(target.into()).await.map(drop)
    };
    let answer = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(DlnaError::new(ErrorCode::Cancelled)),
        answer = tokio::time::timeout(limit, connect) => match answer {
            Ok(Ok(())) => Ok(Reach::Answered),
            Ok(Err(error)) => Ok(Reach::of(&error)),
            Err(_) => Ok(Reach::Silent),
        },
    };
    let goes_on = answer.as_ref().is_ok_and(|outcome| !outcome.fails());
    let result = answer.and_then(|outcome| match outcome {
        Reach::Answered => Ok(()),
        Reach::Silent => Err(DlnaError::new(ErrorCode::Timeout)),
        Reach::Refused | Reach::NoRoute => Err(DlnaError::new(ErrorCode::Connect)),
        Reach::Unknown => Err(DlnaError::new(ErrorCode::Io)),
    });
    let mut step = StageResult::new(Stage::Reach, since, None, &result);
    if goes_on {
        if result.is_err() {
            step.disposition = Disposition::Ignored;
        }
        return (step, Ok(()));
    }
    (step, result)
}

/// Addresses that take no notice of anybody, as in a network that is not
/// connected with this one.
#[cfg(test)]
pub(crate) mod silence {
    use super::SocketAddrV4;
    use std::net::SocketAddr;
    use std::sync::Mutex;

    static ADDRESSES: Mutex<Vec<SocketAddr>> = Mutex::new(Vec::new());

    pub(super) fn holds(target: SocketAddrV4) -> bool {
        addresses().contains(&target.into())
    }
    fn addresses() -> std::sync::MutexGuard<'static, Vec<SocketAddr>> {
        ADDRESSES.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Lasts until it is dropped.
    pub(crate) struct Silent(SocketAddr);
    impl Silent {
        pub fn new(address: SocketAddr) -> Self {
            addresses().push(address);
            Self(address)
        }
    }
    impl Drop for Silent {
        fn drop(&mut self) {
            addresses().retain(|address| *address != self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::run;
    use super::*;
    use std::net::{SocketAddr, TcpListener};

    fn ask(target: SocketAddr, limit: Duration) -> (Reach, Duration, Result<(), DlnaError>) {
        let SocketAddr::V4(target) = target else {
            panic!("IPv4")
        };
        let local = Some(Ipv4Addr::LOCALHOST);
        let (step, result) = run(reach(local, target, limit, &CancellationToken::new()));
        let (outcome, elapsed) = Reach::among([&step].into_iter()).unwrap();
        (outcome, elapsed, result)
    }

    #[test]
    fn an_open_and_a_closed_port_answer_at_once() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (outcome, elapsed, result) = ask(address, REACH_LIMIT);
        assert_eq!((outcome, result), (Reach::Answered, Ok(())));
        assert!(elapsed < Duration::from_millis(500), "{elapsed:?}");
        // Nothing was said on it.
        let (mut open, _) = listener.accept().unwrap();
        assert_eq!(io::Read::read(&mut open, &mut [0; 8]).unwrap(), 0);
        drop(listener);
        let (outcome, elapsed, result) = ask(address, REACH_LIMIT);
        assert_eq!((outcome, result), (Reach::Refused, Ok(())));
        // Windows asks a closed port three times, half a second apart.
        assert!(elapsed < Duration::from_millis(1_900), "{elapsed:?}");
    }

    /// A full backlog drops the packets of further connections, as a network
    /// does that is not connected with this one.
    #[cfg(target_os = "linux")]
    #[test]
    fn dropped_packets_cost_the_limit_and_no_more() {
        use std::os::fd::AsRawFd;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        // SAFETY: a second listen on an open socket only changes its backlog.
        assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
        let address = listener.local_addr().unwrap();
        let waiting: Vec<_> = (0..4)
            .map_while(|_| {
                std::net::TcpStream::connect_timeout(&address, Duration::from_millis(100)).ok()
            })
            .collect();
        assert!(waiting.len() < 4, "the backlog is full");
        let (outcome, elapsed, result) = ask(address, REACH_LIMIT);
        assert_eq!(outcome, Reach::Silent);
        assert_eq!(result, Err(DlnaError::new(ErrorCode::Timeout)));
        assert!(elapsed >= REACH_LIMIT && elapsed < REACH_LIMIT + Duration::from_millis(500));
    }

    #[test]
    fn a_cancelled_question_ends_at_once_and_says_nothing_about_the_network() {
        let address: SocketAddr = (Ipv4Addr::LOCALHOST, 9).into();
        let _silent = silence::Silent::new(address);
        let cancel = CancellationToken::new();
        let SocketAddr::V4(target) = address else {
            unreachable!()
        };
        let (step, result) = run(async {
            let asked = reach(None, target, REACH_LIMIT, &cancel);
            tokio::pin!(asked);
            tokio::select! {
                _ = &mut asked => panic!("nobody answers"),
                _ = tokio::time::sleep(Duration::from_millis(30)) => cancel.cancel(),
            }
            asked.await
        });
        assert!(result.unwrap_err().is_cancelled());
        assert!(step.elapsed < Duration::from_millis(500));
    }

    #[test]
    fn only_a_way_that_is_missing_ends_a_connection() {
        use io::ErrorKind::*;
        for (kind, expected) in [
            (ConnectionRefused, Reach::Refused),
            (ConnectionReset, Reach::Refused),
            (TimedOut, Reach::Silent),
            (HostUnreachable, Reach::NoRoute),
            (NetworkUnreachable, Reach::NoRoute),
            (NetworkDown, Reach::NoRoute),
            (AddrNotAvailable, Reach::Unknown),
            (PermissionDenied, Reach::Unknown),
        ] {
            assert_eq!(Reach::of(&kind.into()), expected, "{kind}");
        }
        let failing = [Reach::Silent, Reach::NoRoute];
        for outcome in [Reach::Answered, Reach::Refused, Reach::Unknown] {
            assert!(!outcome.fails());
        }
        assert!(failing.iter().all(|outcome| outcome.fails()));
    }
}
