// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The retired capability can identify a late request but can never serve media.
use super::*;
use tokio::time::Instant;

const WINDOW: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub(crate) struct LateGet {
    play: Instant,
    cutoff: Instant,
    outcome: Arc<OnceLock<Outcome>>,
}
#[derive(Debug, Clone, Copy)]
enum Outcome {
    Arrived(u64),
    Cancelled,
    NotArrived,
}

impl PartialEq for LateGet {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.outcome, &other.outcome)
    }
}
impl Eq for LateGet {}

impl serde::Serialize for LateGet {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (state, late_get_ms) = match self.outcome.get() {
            Some(Outcome::Arrived(ms)) => ("arrived", Some(*ms)),
            Some(Outcome::Cancelled) => ("cancelled", None),
            Some(Outcome::NotArrived) => ("not_arrived", None),
            None if Instant::now() >= self.end() => ("not_arrived", None),
            None => ("observing", None),
        };
        serde_json::json!({"state": state, "late_get_ms": late_get_ms}).serialize(serializer)
    }
}
impl LateGet {
    pub(super) fn new(play: Instant, cutoff: Instant) -> Self {
        Self {
            play,
            cutoff,
            outcome: Default::default(),
        }
    }
    fn end(&self) -> Instant {
        self.cutoff + WINDOW
    }
    pub(crate) fn arrived(&self, at: Instant) {
        if at > self.cutoff && at <= self.end() {
            let _ = self.outcome.set(Outcome::Arrived(
                at.duration_since(self.play).as_millis() as u64
            ));
        }
    }
    fn cancel(&self) {
        let _ = self.outcome.set(Outcome::Cancelled);
    }
}
pub(super) struct Watch {
    pub target: String,
    pub receipt: LateGet,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.receipt.cancel();
    }
}
impl Watch {
    pub(super) fn request(&self, request: &protocol::Request, at: Instant) {
        if request.method == "GET" && protocol::same_target(&request.target, &self.target) {
            self.receipt.arrived(at);
        }
    }
}

pub(crate) struct RetiredEndpoint {
    pub(super) listener: TcpListener,
    pub(super) watch: Watch,
}

impl RetiredEndpoint {
    // The regular listener has already drained active readers and released
    // its session permit. Only this socket and the revoked target survive.
    pub(crate) async fn observe(self, cancelled: impl Future<Output = ()>) {
        let Self { listener, watch } = self;
        tokio::pin!(cancelled);
        let mut readers = JoinSet::new();
        loop {
            if watch.receipt.outcome.get().is_some() {
                break;
            }
            tokio::select! {
                biased;
                _ = &mut cancelled => break,
                _ = tokio::time::sleep_until(watch.receipt.end()) => {
                    let _ = watch.receipt.outcome.set(Outcome::NotArrived);
                    break;
                }
                item = readers.join_next(), if !readers.is_empty() => {
                    if let Some(Ok(Some((request, at)))) = item { watch.request(&request, at); }
                }
                accepted = listener.accept(), if readers.len() < MAX_HEADERS_PER_PEER => {
                    let Ok((mut socket, peer)) = accepted else { break; };
                    if protocol::private_peer(peer.ip()) {
                        readers.spawn(async move {
                            let header = protocol::read_header(&mut socket, &CancellationToken::new()).await.ok()?;
                            let request = protocol::parse(&header).ok()?;
                            let at = Instant::now();
                            let _ = socket.try_write(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                            Some((request, at))
                        });
                    }
                }
            }
        }
        readers.shutdown().await;
    }
}

#[test]
fn expired_observer_reports_no_arrival_and_releases_the_listener() {
    super::super::test_support::run(async {
        // Another test may be given the port as soon as it is free. A listener
        // that is still open would be reached every time.
        let mut released = false;
        for _ in 0..5 {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let addr = listener.local_addr().unwrap();
            let cutoff = Instant::now() - WINDOW;
            let receipt = LateGet::new(cutoff - Duration::from_secs(3), cutoff);
            let watch = Watch {
                target: "/retired".into(),
                receipt: receipt.clone(),
            };
            RetiredEndpoint { listener, watch }
                .observe(std::future::pending())
                .await;
            assert_eq!(serde_json::json!(receipt)["state"], "not_arrived");
            assert!(serde_json::json!(receipt)["late_get_ms"].is_null());
            released |= TcpStream::connect(addr).await.is_err();
        }
        assert!(released);
    })
}
