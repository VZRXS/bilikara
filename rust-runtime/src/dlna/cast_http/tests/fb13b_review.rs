// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! FB-13B review reproductions (bilikara-next-35). Each test states the
//! behavior a reviewer expects; a failure demonstrates the reported defect.
use super::*;
use crate::dlna::{
    HTTP_TIMEOUT,
    control::{CapabilityQuery, ControlClient, DeliveryPolicy, StartRequest},
    dlna_policy::{AddressScope, SoapAction},
    test_support::{Fixture, Reply as SoapReply, fault},
};
use std::io::{Read as _, Write as _};

fn stopped() -> SoapReply {
    SoapReply::fields(
        SoapAction::GetTransportInfo,
        "<CurrentTransportState>STOPPED</CurrentTransportState>",
    )
}

#[test]
fn handoff_does_not_poll_while_slow_set_uri_or_play_is_pending() {
    run(async {
        let temp = Temp::new();
        let path = temp.file("song.ts", &[0x47u8; 188 * 4]);
        let endpoint = endpoint().await;
        let media = fixture_file(&endpoint, 1, &path, false, false);
        let address = endpoint.local_addr();
        let target = target(&media.uri).to_owned();
        let delay = Duration::from_millis(500);
        let fixture = Fixture::start_with_request_hook(
            vec![
                SoapReply::ok(SoapAction::Stop),
                stopped(),
                SoapReply::ok(SoapAction::SetAVTransportURI).delayed(delay),
                SoapReply::ok(SoapAction::Play).delayed(delay),
                SoapReply::fields(SoapAction::GetMediaInfo, "<CurrentURI/>"),
                stopped(),
            ],
            move |index, _| {
                if index == 5 {
                    pull(address, target.clone(), Duration::ZERO);
                }
            },
        );
        let client = ControlClient::with_policy(
            fixture.renderer(),
            &[Ipv4Addr::LOCALHOST],
            AddressScope::LoopbackOnly,
            HTTP_TIMEOUT,
        )
        .unwrap();
        client
            .start_observed(
                StartRequest {
                    uri: &media.uri,
                    title: "fixture",
                    file: None,
                    capabilities: CapabilityQuery::Skip,
                },
                &CancellationToken::new(),
                Some((&endpoint, 1, DeliveryPolicy::RetryOnce)),
                Some(Default::default()),
            )
            .await
            .result
            .unwrap();
        let requests = tokio::task::spawn_blocking(move || fixture.join())
            .await
            .unwrap();
        assert_eq!(requests.len(), 6);
        assert!(requests[3].at.duration_since(requests[2].at) >= delay);
        assert!(requests[4].at.duration_since(requests[3].at) >= delay);
    });
}

#[test]
fn candidate_track_delivery_has_one_seven_second_deadline_across_both_attempts() {
    run(async {
        let temp = Temp::new();
        let path = temp.file("track.ts", &[0x47; 188 * 4]);
        let endpoint = endpoint().await;
        let media = fixture_file(&endpoint, 1, &path, false, false);
        let fixture = Fixture::start(vec![
            SoapReply::ok(SoapAction::Stop),
            stopped(),
            SoapReply::ok(SoapAction::SetAVTransportURI),
            SoapReply::ok(SoapAction::Play),
            SoapReply::ok(SoapAction::Stop),
            stopped(),
            // Both Play calls succeed, but the receiver never reads the file.
            // Independent 3s windows plus this SOAP delay would take over 8s.
            SoapReply::ok(SoapAction::SetAVTransportURI).delayed(Duration::from_secs(2)),
            SoapReply::ok(SoapAction::Play),
        ]);
        let client = ControlClient::with_policy(
            fixture.renderer(),
            &[Ipv4Addr::LOCALHOST],
            AddressScope::LoopbackOnly,
            HTTP_TIMEOUT,
        )
        .unwrap();
        let cancel = CancellationToken::new();
        let op = tokio::time::timeout(
            Duration::from_millis(7300),
            client.start_with_delivery(
                StartRequest {
                    uri: &media.uri,
                    title: "track",
                    file: None,
                    capabilities: CapabilityQuery::Skip,
                },
                &cancel,
                Some((&endpoint, 1, DeliveryPolicy::CandidateTrack)),
            ),
        )
        .await
        .expect("the second SOAP exchange must use the original 7s budget");
        assert_eq!(
            op.result.unwrap_err().code,
            crate::dlna::ErrorCode::ReceiverStalled
        );
        let last = op.stages.last().unwrap();
        assert_eq!(last.stage, crate::dlna::Stage::DeliveryConfirmation);
        assert_eq!(last.attempt, 2);
        assert!(last.elapsed >= Duration::from_secs(7));
        assert_eq!(
            tokio::task::spawn_blocking(move || fixture.join())
                .await
                .unwrap()
                .len(),
            8
        );
    });
}

/// Simulated receiver pull from a plain thread (the fixture hook is sync).
fn pull(address: std::net::SocketAddr, path: String, receiver_delay: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(receiver_delay);
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        let _ = write!(socket, "GET {path} HTTP/1.1\r\nHost: fixture\r\n\r\n");
        let mut sink = [0u8; 4096];
        while matches!(socket.read(&mut sink), Ok(n) if n > 0) {}
    });
}

#[test]
fn candidate_retry_leaves_time_for_a_body_when_neither_stop_is_confirmed() {
    run(async {
        let temp = Temp::new();
        let path = temp.file("track.ts", &[0x47; 188 * 4]);
        let endpoint = endpoint().await;
        let media = fixture_file(&endpoint, 1, &path, false, false);
        let address = endpoint.local_addr();
        let path = target(&media.uri).to_owned();
        let fixture = Fixture::start_with_request_hook(
            vec![
                SoapReply::ok(SoapAction::Stop),
                stopped().delayed(Duration::from_secs(2)),
                SoapReply::ok(SoapAction::SetAVTransportURI),
                SoapReply::ok(SoapAction::Play),
                SoapReply::ok(SoapAction::Stop),
                stopped().delayed(Duration::from_secs(2)),
                SoapReply::ok(SoapAction::SetAVTransportURI),
                SoapReply::ok(SoapAction::Play),
            ],
            move |index, _| {
                if index == 7 {
                    pull(address, path.clone(), Duration::from_millis(1500));
                }
            },
        );
        let client = ControlClient::with_policy(
            fixture.renderer(),
            &[Ipv4Addr::LOCALHOST],
            AddressScope::LoopbackOnly,
            HTTP_TIMEOUT,
        )
        .unwrap();
        let op = client
            .start_with_delivery(
                StartRequest {
                    uri: &media.uri,
                    title: "track",
                    file: None,
                    capabilities: CapabilityQuery::Skip,
                },
                &CancellationToken::new(),
                Some((&endpoint, 1, DeliveryPolicy::CandidateTrack)),
            )
            .await;
        op.result.unwrap();
        assert_eq!(
            op.stages
                .iter()
                .filter(|s| s.stage == crate::dlna::Stage::StopUnconfirmed)
                .count(),
            2
        );
        let requests = tokio::task::spawn_blocking(move || fixture.join())
            .await
            .unwrap();
        assert_eq!(requests.len(), 8);
        assert_eq!(requests[2].body, requests[6].body);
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
                    pull(address, target.clone(), Duration::ZERO);
                }
            },
        );
        let client = ControlClient::with_policy(
            fixture.renderer(),
            &[Ipv4Addr::LOCALHOST],
            AddressScope::LoopbackOnly,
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

#[test]
fn stalled_retry_keeps_a_late_receipt_in_the_reconnected_report() {
    use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
    run(async {
        let temp = Temp::new();
        let endpoint = endpoint().await;
        let media = fixture_file(
            &endpoint,
            1,
            &temp.file("track.ts", b"retired"),
            false,
            false,
        );
        let fixture = Fixture::start(vec![
            SoapReply::ok(SoapAction::Stop),
            stopped(),
            SoapReply::ok(SoapAction::SetAVTransportURI),
            SoapReply::ok(SoapAction::Play),
            SoapReply::ok(SoapAction::Stop),
            stopped(),
            SoapReply::ok(SoapAction::SetAVTransportURI),
            SoapReply::ok(SoapAction::Play),
        ]);
        let client = ControlClient::with_policy(
            fixture.renderer(),
            &[Ipv4Addr::LOCALHOST],
            AddressScope::LoopbackOnly,
            HTTP_TIMEOUT,
        )
        .unwrap();
        let op = client
            .start_with_delivery(
                StartRequest {
                    uri: &media.uri,
                    title: "track",
                    file: None,
                    capabilities: CapabilityQuery::Skip,
                },
                &CancellationToken::new(),
                Some((&endpoint, 1, DeliveryPolicy::RetryOnce)),
            )
            .await;
        assert_eq!(
            op.result.as_ref().unwrap_err().code,
            crate::dlna::ErrorCode::ReceiverStalled
        );
        let trace = || SessionTrace::new(Platform::Windows, TargetKind::Generic, "1", "1").unwrap();
        let first = trace();
        first.record_operation(Some(first.begin_connection()), None, &op);
        first.end_failure("cast_receiver_stalled");
        let next = trace();
        next.inherit_history(
            &first,
            crate::dlna::diagnostics::TraceReplacement::Connection,
        );
        let receipt = || {
            next.report().diagnostics()["cast"]["previous_sessions"][0]["stages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["late_get"]
                .clone()
        };
        assert_eq!(receipt()["state"], "observing");
        let addr = endpoint.local_addr();
        endpoint.clear_generation();
        let observation = tokio::spawn(
            endpoint
                .retire()
                .await
                .unwrap()
                .observe(std::future::pending()),
        );
        let mut socket = TcpStream::connect(addr).await.unwrap();
        socket
            .write_all(
                format!("GET {} HTTP/1.1\r\nHost: test\r\n\r\n", target(&media.uri)).as_bytes(),
            )
            .await
            .unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 404"));
        timeout(Duration::from_secs(2), observation)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt()["state"], "arrived");
        assert!(receipt()["late_get_ms"].as_u64().unwrap() >= 3000);
        assert!(!next.report().text().contains(&media.uri));
        fixture.join();
    })
}
