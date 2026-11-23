//! FB-13B review reproductions (bilikara-next-35). Each test states the
//! behavior a reviewer expects; a failure demonstrates the reported defect.
use super::*;
use crate::dlna::{
    HTTP_TIMEOUT,
    control::{CapabilityQuery, ControlClient, DeliveryPolicy, StartRequest},
    dlna_policy::{NetworkPolicy, SoapAction},
    test_support::{Fixture, Reply as SoapReply, fault},
};
use std::io::{Read as _, Write as _};

fn stopped() -> SoapReply {
    SoapReply::fields(
        SoapAction::GetTransportInfo,
        "<CurrentTransportState>STOPPED</CurrentTransportState>",
    )
}

/// Simulated receiver pull from a plain thread (the fixture hook is sync).
fn pull(address: std::net::SocketAddr, path: String) {
    std::thread::spawn(move || {
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        let _ = write!(socket, "GET {path} HTTP/1.1\r\nHost: fixture\r\n\r\n");
        let mut sink = [0u8; 4096];
        while matches!(socket.read(&mut sink), Ok(n) if n > 0) {}
    });
}

/// R1: `play_sent` is captured before the first Play. When that Play fails
/// (UPnP 701 "transition not available" while the receiver is still loading)
/// the existing 1 s Play retry is not re-anchored, so a receiver that pulls
/// immediately after the retried Play is declared stalled, stopped and sent
/// the same URI again. Expected: one SetAVTransportURI, start succeeds.
#[test]
fn delivery_window_follows_the_retried_play() {
    run(async {
        let temp = Temp::new();
        let path = temp.file("song.ts", &[0x47u8; 188 * 4]);
        let endpoint = endpoint().await;
        let media = fixture_file(&endpoint, 1, &path, false, false);
        let address = endpoint.local_addr();
        let target = target(&media.uri).to_owned();
        let fixture = Fixture::start_with_request_hook(
            vec![
                SoapReply::ok(SoapAction::Stop),
                stopped(),
                SoapReply::ok(SoapAction::SetAVTransportURI),
                SoapReply::raw(Some(SoapAction::Play), 500, fault(701))
                    .delayed(Duration::from_millis(2200)),
                SoapReply::ok(SoapAction::Play),
            ],
            move |index, _| {
                // The receiver accepts the retried Play and pulls at once.
                if index == 4 {
                    pull(address, target.clone());
                }
            },
        );
        let client = ControlClient::with_policy(
            fixture.renderer(),
            &[Ipv4Addr::LOCALHOST],
            NetworkPolicy::LoopbackFixture,
            HTTP_TIMEOUT,
        )
        .unwrap();
        let operation = client
            .start_with_delivery(
                StartRequest {
                    uri: &media.uri,
                    title: "fixture",
                    file: None,
                    capabilities: CapabilityQuery::Skip,
                },
                &CancellationToken::new(),
                Some((&endpoint, 1, DeliveryPolicy::RetryOnce)),
            )
            .await;
        let requests = tokio::task::spawn_blocking(move || fixture.join())
            .await
            .unwrap();
        let sets = requests
            .iter()
            .filter(|r| {
                r.header("soapaction")
                    .is_some_and(|a| a.ends_with("#SetAVTransportURI\""))
            })
            .count();
        assert!(
            operation.result.is_ok(),
            "receiver pulled right after the retried Play but start failed: {:?}; stages: {:?}",
            operation.result.as_ref().err().map(|e| e.code),
            operation
                .stages
                .iter()
                .map(|s| (s.stage.as_str(), s.attempt, s.disposition))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            sets, 1,
            "same URI was re-sent to a receiver that had pulled"
        );
    });
}
