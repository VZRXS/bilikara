// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Test-only loopback listener; leaves production route admission unchanged.
use super::*;

// Only constrain the dedicated test connection, never another listener or
// the primary TS capture. A weak handle cannot keep a closed reader alive.
static SLOW: Mutex<Option<(std::net::SocketAddr, std::sync::Weak<pacing::Reader>)>> =
    Mutex::new(None);
pub(crate) fn slow_peer(addr: std::net::SocketAddr) {
    *SLOW.lock().unwrap() = Some((addr, std::sync::Weak::new()));
}
pub(super) fn limit_test_writer(writer: &protocol::Writer<'_>) {
    let mut slow = SLOW.lock().unwrap();
    if let Some((peer, weak)) = slow.as_mut()
        && writer.socket.peer_addr().ok() == Some(*peer)
        && let Some(reader) = writer.reader.as_ref()
    {
        socket2::SockRef::from(&*writer.socket)
            .set_send_buffer_size(4096)
            .unwrap();
        *weak = Arc::downgrade(reader);
    }
}
pub(crate) fn pending() -> Option<u64> {
    let reader = SLOW.lock().unwrap().as_ref()?.1.upgrade()?;
    Some(reader.sample(Some(0))?.pending_ms)
}

// Only injected loopback listeners, keyed by their actual ephemeral port.
// Weak handles cannot extend a session's lifetime or retain a stream.
static LISTENERS: Mutex<std::collections::BTreeMap<u16, std::sync::Weak<Shared>>> =
    Mutex::new(std::collections::BTreeMap::new());

// End the producer without signalling a listener failure.
pub(crate) fn stop_live_producer(uri: &str) {
    let port = url::Url::parse(uri).unwrap().port().unwrap();
    let shared = LISTENERS.lock().unwrap()[&port].upgrade().unwrap();
    let current = shared.current.lock().unwrap();
    let Body::Live(stream) = &current.media.as_ref().unwrap().body else {
        panic!("expected live stream");
    };
    stream.cancel();
}

pub(crate) fn fail_accept(uri: &str) {
    let port = url::Url::parse(uri).unwrap().port().unwrap();
    let shared = LISTENERS.lock().unwrap()[&port].upgrade().unwrap();
    // Same signal as an accept error. The real listen loop clears the
    // generation and wakes a frozen producer as it exits.
    shared.stop.cancel();
}

pub(crate) async fn bind(context: DeviceContext) -> CastEndpoint {
    let endpoint = CastEndpoint::bind_on(
        Ipv4Addr::LOCALHOST,
        Ipv4Addr::LOCALHOST,
        context,
        ServerIdentity::new("Windows", "11").unwrap(),
        Arc::new(Semaphore::new(MAX_SESSIONS)),
        DEFAULT_STAGES,
    )
    .await
    .unwrap();
    let mut listeners = LISTENERS.lock().unwrap();
    listeners.retain(|_, handle| handle.strong_count() > 0);
    listeners.insert(endpoint.address.port(), Arc::downgrade(&endpoint.shared));
    endpoint
}
