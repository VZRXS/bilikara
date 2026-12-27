// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Test-only access to the existing private loopback transport; no production API change.
use super::*;
use std::net::SocketAddr;
use std::sync::Mutex;
use tokio::net::UdpSocket;

static HOST_SCANS: Mutex<Option<(SocketAddr, Duration)>> = Mutex::new(None);

/// Restores ordinary discovery when dropped.
pub(crate) struct HostScans(());
impl Drop for HostScans {
    fn drop(&mut self) {
        *HOST_SCANS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Send every `discover()` in this process to a loopback SSDP fixture. Whole
/// Host tests need this: the cast worker scans on its own thread, outside the
/// thread-local lease-test setup. Sockets, collection and publication are real.
pub(crate) fn route_host_scans(destination: SocketAddr, window: Duration) -> HostScans {
    *HOST_SCANS.lock().unwrap_or_else(|e| e.into_inner()) = Some((destination, window));
    HostScans(())
}

pub(super) fn host_scan_setup() -> Option<(Vec<Ipv4Addr>, AddressScope, Options)> {
    let (destination, window) = (*HOST_SCANS.lock().unwrap_or_else(|e| e.into_inner()))?;
    Some((
        vec![Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        Options {
            window,
            destination,
            notify_port: 0,
            route_lookup: |_| Ok(Ipv4Addr::LOCALHOST),
        },
    ))
}

pub(crate) async fn discover(
    location: String,
    trace: &super::super::diagnostics::SessionTrace,
    connection: u64,
) -> Renderer {
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let destination = udp.local_addr().unwrap();
    let cancel = CancellationToken::new();
    let stopping = cancel.clone();
    let worker = tokio::spawn(async move {
        let mut buffer = [0; 4096];
        loop {
            let (_, peer) = tokio::select! {
                biased;
                _ = stopping.cancelled() => break,
                response = udp.recv_from(&mut buffer) => response.unwrap(),
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nLOCATION: {location}\r\nUSN: uuid:fixture::upnp:rootdevice\r\nSERVER: fixture/1\r\n\r\n"
            );
            udp.send_to(response.as_bytes(), peer).await.unwrap();
        }
    });
    let mut found = None;
    let operation = discover_on(
        vec![Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        Options {
            window: SEARCH_WINDOW,
            destination,
            notify_port: 0,
            route_lookup: |_| Ok(Ipv4Addr::LOCALHOST),
        },
        &cancel,
        |update| {
            trace.discovery(connection, &update);
            if let DiscoveryUpdate::Renderers(renderers) = update
                && let Some(renderer) = renderers.into_iter().next()
            {
                found = Some(renderer);
                cancel.cancel();
            }
        },
    )
    .await;
    cancel.cancel();
    worker.await.unwrap();
    assert!(operation.result.unwrap_err().is_cancelled());
    found.expect("discovery must publish the real HTTP description before cancellation")
}

pub(crate) async fn load_offline(
    location: &str,
    cancel: &CancellationToken,
) -> Operation<Renderer> {
    // Exercise the real Stage::Route with no eligible Host interface.
    load_on(
        location,
        "",
        "",
        &[],
        AddressScope::LoopbackOnly,
        HTTP_TIMEOUT,
        cancel,
    )
    .await
}

pub(crate) async fn load(
    location: &str,
    reach: Option<Duration>,
    cancel: &CancellationToken,
) -> Operation<Renderer> {
    let limits = Limits {
        reach,
        answer: HTTP_TIMEOUT,
    };
    load_on(
        location,
        "",
        "",
        &[Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        limits,
        cancel,
    )
    .await
}
