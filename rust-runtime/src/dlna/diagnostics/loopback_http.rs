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

pub(crate) async fn bind(context: DeviceContext) -> CastEndpoint {
    CastEndpoint::bind_on(
        Ipv4Addr::LOCALHOST,
        Ipv4Addr::LOCALHOST,
        context,
        ServerIdentity::new("Windows", "11").unwrap(),
        Arc::new(Semaphore::new(MAX_SESSIONS)),
        DEFAULT_STAGES,
    )
    .await
    .unwrap()
}
