// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::dlna::test_support::*;

#[test]
fn deeply_nested_soap_reply_is_rejected_over_tcp() {
    let source = format!("<root>{}{}</root>", "<a>".repeat(5000), "</a>".repeat(5000));
    assert!(source.len() < dlna_policy::MAX_SOAP_BYTES);
    let fixture = Fixture::start(vec![Reply::raw(
        Some(SoapAction::GetTransportInfo),
        200,
        source,
    )]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let operation = run(client.get_transport_info(&CancellationToken::new()));
    assert_eq!(
        operation.result.unwrap_err().code,
        ErrorCode::Policy(PolicyError::TooDeep)
    );
    assert_eq!(operation.stages[0].http_status, Some(200));
    fixture.join();
}

fn fixture_client(fixture: &Fixture, timeout: Duration) -> ControlClient {
    ControlClient::with_policy(
        fixture.renderer(),
        &[Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        timeout,
    )
    .unwrap()
}

fn stopped_reply() -> Reply {
    Reply::fields(
        SoapAction::GetTransportInfo,
        "<CurrentTransportState>STOPPED</CurrentTransportState>",
    )
}

fn request(uri: &str, capabilities: CapabilityQuery) -> StartRequest<'_> {
    StartRequest {
        uri,
        title: "歌曲 <一> & \"二\"",
        file: None,
        capabilities,
    }
}

fn text(source: &str, name: &str) -> String {
    dlna_policy::bounded_xml(source, dlna_policy::MAX_SOAP_BYTES)
        .unwrap()
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)
        .unwrap()
        .text()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn no_value_actions_accept_2xx_nonconforming_bodies() {
    for (action, status, body) in [
        (SoapAction::SetAVTransportURI, 200, ""),
        (SoapAction::SetAVTransportURI, 200, "OK"),
        (
            SoapAction::SetAVTransportURI,
            200,
            "<s:Envelope xmlns:s='x'><s:Body/></s:Envelope>",
        ),
        (SoapAction::Play, 204, ""),
        (SoapAction::Pause, 202, "accepted"),
        (SoapAction::Seek, 200, "<unrelated/>"),
        (SoapAction::Stop, 200, ""),
    ] {
        let fixture = Fixture::start(vec![Reply::raw(Some(action), status, body)]);
        let client = fixture_client(&fixture, HTTP_TIMEOUT);
        let cancel = CancellationToken::new();
        let uri = format!("http://{}/cast.ts", fixture.address);
        let operation = run(async {
            match action {
                SoapAction::SetAVTransportURI => client.set_uri(&uri, "", &cancel).await,
                SoapAction::Play => client.play(&cancel).await,
                SoapAction::Pause => client.pause(&cancel).await,
                SoapAction::Seek => client.seek(Duration::from_secs(1), &cancel).await,
                SoapAction::Stop => client.stop(&cancel).await,
                _ => unreachable!(),
            }
        });
        fixture.join();
        assert!(
            operation.result.is_ok(),
            "{action:?} HTTP {status}: {:?}",
            operation.result
        );
        assert!(operation.stages[0].nonconforming_body.is_some());
    }
}

#[test]
fn empty_success_bodies_start_without_metadata_or_play_retries() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        stopped_reply(),
        Reply::raw(Some(SoapAction::SetAVTransportURI), 200, ""),
        Reply::raw(Some(SoapAction::Play), 200, ""),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!("http://{}/cast.ts", fixture.address);
    let operation = run(client.start(
        request(&uri, CapabilityQuery::Skip),
        &CancellationToken::new(),
    ));
    assert!(operation.result.is_ok());
    assert_eq!(operation.stages.len(), 4);
    assert!(
        operation.stages[2..]
            .iter()
            .all(|stage| stage.attempt == 1 && stage.nonconforming_body.is_some())
    );
    assert_eq!(fixture.join().len(), 4);
}

#[test]
fn successful_http_queries_still_require_values_and_faults_still_fail() {
    for action in [
        SoapAction::GetProtocolInfo,
        SoapAction::GetTransportInfo,
        SoapAction::GetPositionInfo,
        SoapAction::Play,
    ] {
        for body in ["", "<unrelated/>", &fault(501)] {
            let fixture = Fixture::start(vec![Reply::raw(Some(action), 200, body)]);
            let client = fixture_client(&fixture, HTTP_TIMEOUT);
            let result = run(async {
                let cancel = CancellationToken::new();
                match action {
                    SoapAction::GetProtocolInfo => {
                        client.get_protocol_info(&cancel).await.result.map(|_| ())
                    }
                    SoapAction::GetTransportInfo => {
                        client.get_transport_info(&cancel).await.result.map(|_| ())
                    }
                    SoapAction::GetPositionInfo => {
                        client.get_position_info(&cancel).await.result.map(|_| ())
                    }
                    _ => client.play(&cancel).await.result,
                }
            });
            fixture.join();
            if action == SoapAction::Play && !body.contains("Fault") {
                assert!(result.is_ok());
            } else {
                assert!(result.is_err());
            }
        }
    }
}

#[test]
fn every_stop_error_is_ignored_and_set_uri_is_sent() {
    let stop = SoapAction::Stop;
    let mut cases: Vec<_> = [701, 402, 501]
        .into_iter()
        .map(|code| Reply::raw(Some(stop), 500, fault(code)))
        .collect();
    cases.extend([
        Reply::raw(Some(stop), 405, "method not allowed"),
        Reply::raw(Some(stop), 200, "<not-soap/>"),
        Reply::reset(stop),
    ]);
    for reply in cases {
        let nonconforming = reply.status == 200 && !reply.reset;
        let fixture = Fixture::start(vec![
            reply,
            stopped_reply(),
            Reply::ok(SoapAction::SetAVTransportURI),
            Reply::ok(SoapAction::Play),
        ]);
        let client = fixture_client(&fixture, HTTP_TIMEOUT);
        let uri = format!("http://{}/cast.ts", fixture.address);
        let result = run(client.start(
            request(&uri, CapabilityQuery::Skip),
            &CancellationToken::new(),
        ));
        assert!(result.result.is_ok(), "{:?}", result.result);
        if nonconforming {
            assert!(result.stages[0].result.is_ok());
            assert!(result.stages[0].nonconforming_body.is_some());
        } else {
            assert!(result.stages[0].result.is_err());
            assert_eq!(result.stages[0].disposition, Disposition::Ignored);
        }
        assert_eq!(fixture.join().len(), 4);
    }
}

#[test]
fn stop_timeout_is_advisory_and_no_media_confirms_stop_in_one_poll() {
    assert!(HTTP_TIMEOUT >= Duration::from_secs(3));
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop).delayed(Duration::from_millis(300)),
        Reply::fields(
            SoapAction::GetTransportInfo,
            "<CurrentTransportState>NO_MEDIA_PRESENT</CurrentTransportState>",
        ),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::ok(SoapAction::Play),
    ]);
    let client = fixture_client(&fixture, Duration::from_millis(100));
    let uri = format!("http://{}/cast.ts", fixture.address);
    let operation = run(client.start(
        request(&uri, CapabilityQuery::Skip),
        &CancellationToken::new(),
    ));
    operation.result.unwrap();
    assert_eq!(
        operation.stages[0].result.as_ref().unwrap_err().code,
        ErrorCode::Timeout
    );
    assert_eq!(operation.stages[0].disposition, Disposition::Ignored);
    assert_eq!(
        operation.stages[1].stage,
        Stage::Action(SoapAction::GetTransportInfo)
    );
    assert_eq!(fixture.join().len(), 4);
}

#[test]
fn paused_stop_confirmation_is_recorded_and_waits_for_stopped() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        Reply::fields(
            SoapAction::GetTransportInfo,
            "<CurrentTransportState>PAUSED_PLAYBACK</CurrentTransportState>",
        ),
        stopped_reply(),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::ok(SoapAction::Play),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!("http://{}/cast.ts", fixture.address);
    let operation = run(client.start(
        request(&uri, CapabilityQuery::Skip),
        &CancellationToken::new(),
    ));
    operation.result.unwrap();
    assert_eq!(
        operation.stages[1].stage,
        Stage::Action(SoapAction::GetTransportInfo)
    );
    assert_eq!(operation.stages[1].disposition, Disposition::Ignored);
    assert_eq!(
        operation.stages[2].stage,
        Stage::Action(SoapAction::GetTransportInfo)
    );
    assert_ne!(operation.stages[2].disposition, Disposition::Ignored);
    assert_eq!(fixture.join().len(), 5);
}

#[test]
fn unresponsive_stop_confirmation_releases_set_uri_at_1500_ms() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        stopped_reply().delayed(Duration::from_secs(2)),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::ok(SoapAction::Play),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!("http://{}/cast.ts", fixture.address);
    let operation = run(client.start(
        request(&uri, CapabilityQuery::Skip),
        &CancellationToken::new(),
    ));
    operation.result.unwrap();
    assert_eq!(operation.stages[1].stage, Stage::StopUnconfirmed);
    assert_eq!(operation.stages[1].disposition, Disposition::Ignored);
    let requests = fixture.join();
    let elapsed = requests[2].at.duration_since(requests[1].at);
    // Allow for socket dispatch and scheduler resolution around the deadline.
    assert!(
        (Duration::from_millis(1450)..Duration::from_millis(1650)).contains(&elapsed),
        "{elapsed:?}"
    );
}

#[test]
fn metadata_retry_is_bounded_and_does_not_retry_transport_errors() {
    {
        let reply = Reply::reset(SoapAction::SetAVTransportURI);
        let fixture = Fixture::start(vec![Reply::ok(SoapAction::Stop), stopped_reply(), reply]);
        let client = fixture_client(&fixture, HTTP_TIMEOUT);
        let uri = format!("http://{}/cast.ts", fixture.address);
        assert!(
            run(client.start(
                request(&uri, CapabilityQuery::Skip),
                &CancellationToken::new()
            ))
            .result
            .is_err()
        );
        assert_eq!(fixture.join().len(), 3);
    }
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        stopped_reply(),
        Reply::raw(Some(SoapAction::SetAVTransportURI), 500, fault(714)),
        Reply::raw(Some(SoapAction::SetAVTransportURI), 500, fault(714)),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!("http://{}/cast.ts", fixture.address);
    let operation = run(client.start(
        request(&uri, CapabilityQuery::Skip),
        &CancellationToken::new(),
    ));
    assert_eq!(operation.result.unwrap_err().upnp_code, Some(714));
    assert_eq!(fixture.join().len(), 4);
}

#[test]
fn protocol_info_failure_timeout_empty_or_unchecked_never_blocks_play() {
    let query = SoapAction::GetProtocolInfo;
    for (reply, state) in [
        (
            Reply::raw(Some(query), 500, fault(501)),
            ProtocolInfoState::Unavailable,
        ),
        (
            Reply::raw(Some(query), 404, "missing"),
            ProtocolInfoState::Unavailable,
        ),
        (
            Reply::ok(query).delayed(Duration::from_millis(350)),
            ProtocolInfoState::Unavailable,
        ),
        (
            Reply::fields(query, "<Source/><Sink/>"),
            ProtocolInfoState::Empty,
        ),
        (
            Reply::fields(query, "<Sink>http-get:*:video/mp4:*</Sink>"),
            ProtocolInfoState::Reported,
        ),
    ] {
        let fixture = Fixture::start(vec![
            reply,
            Reply::ok(SoapAction::Stop),
            stopped_reply(),
            Reply::ok(SoapAction::SetAVTransportURI),
            Reply::ok(SoapAction::Play),
        ]);
        let client = fixture_client(&fixture, Duration::from_millis(150));
        let uri = format!("http://{}/cast.ts", fixture.address);
        let operation = run(client.start(
            request(&uri, CapabilityQuery::Query),
            &CancellationToken::new(),
        ));
        let started = operation.result.unwrap();
        assert_eq!(started.protocol_info_state, state);
        assert_eq!(started.protocol_info, dlna_policy::FALLBACK_PROTOCOL_INFO);
        assert_eq!(fixture.join().len(), 5);
    }
    for capabilities in [
        CapabilityQuery::Skip,
        CapabilityQuery::Known(Vec::new()),
        CapabilityQuery::Known(vec!["http-get:*:video/mp4:*".into()]),
    ] {
        let fixture = Fixture::start(vec![
            Reply::ok(SoapAction::Stop),
            stopped_reply(),
            Reply::ok(SoapAction::SetAVTransportURI),
            Reply::ok(SoapAction::Play),
        ]);
        let client = fixture_client(&fixture, HTTP_TIMEOUT);
        let uri = format!("http://{}/cast.ts", fixture.address);
        assert!(
            run(client.start(request(&uri, capabilities), &CancellationToken::new()))
                .result
                .is_ok()
        );
        fixture.join();
    }
}

#[test]
fn missing_connection_manager_is_advisory_and_reported_mime_is_used() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        stopped_reply(),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::ok(SoapAction::Play),
    ]);
    let mut renderer = fixture.renderer();
    renderer.description.connection_manager = None;
    let client = ControlClient::with_policy(
        renderer,
        &[Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        HTTP_TIMEOUT,
    )
    .unwrap();
    let uri = format!("http://{}/cast.ts", fixture.address);
    let result = run(client.start(
        request(&uri, CapabilityQuery::Query),
        &CancellationToken::new(),
    ));
    assert_eq!(
        result.stages[0].result.as_ref().unwrap_err().code,
        ErrorCode::Unavailable
    );
    assert_eq!(
        result.result.unwrap().protocol_info_state,
        ProtocolInfoState::Unavailable
    );
    fixture.join();

    let fixture = Fixture::start(vec![
        Reply::fields(
            SoapAction::GetProtocolInfo,
            "<Sink>http-get:*:video/mpeg:DLNA.ORG_PN=MPEG_TS</Sink>",
        ),
        Reply::ok(SoapAction::Stop),
        stopped_reply(),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::ok(SoapAction::Play),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!("http://{}/cast.ts", fixture.address);
    assert_eq!(
        run(client.start(
            request(&uri, CapabilityQuery::Query),
            &CancellationToken::new()
        ))
        .result
        .unwrap()
        .protocol_info,
        "http-get:*:video/mpeg:*"
    );
    assert!(
        text(&fixture.join()[3].body, "CurrentURIMetaData").contains("http-get:*:video/mpeg:*")
    );
}

#[test]
fn play_failure_retries_once_after_one_second() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        stopped_reply(),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::raw(Some(SoapAction::Play), 500, fault(701)),
        Reply::ok(SoapAction::Play),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!("http://{}/cast.ts", fixture.address);
    let operation = run(client.start(
        request(&uri, CapabilityQuery::Skip),
        &CancellationToken::new(),
    ));
    operation.result.unwrap();
    assert_eq!(operation.stages[3].disposition, Disposition::Retrying);
    assert_eq!(operation.stages[4].attempt, 2);
    let requests = fixture.join();
    assert!(requests[4].at.duration_since(requests[3].at) >= Duration::from_secs(1));
}

#[test]
fn cancelling_during_play_retry_does_not_wait_for_the_one_second_delay() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        stopped_reply(),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::raw(Some(SoapAction::Play), 500, fault(701)),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!("http://{}/cast.ts", fixture.address);
    run(async {
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let worker = tokio::spawn(async move {
            client
                .start(request(&uri, CapabilityQuery::Skip), &trigger)
                .await
        });
        // Synchronize on all four actual requests, rather than a fixed timer.
        let requests = tokio::task::spawn_blocking(move || fixture.join())
            .await
            .unwrap();
        assert_eq!(requests.len(), 4);
        cancel.cancel();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), worker)
                .await
                .unwrap()
                .unwrap()
                .result
                .unwrap_err()
                .is_cancelled()
        );
    });
}

#[test]
fn pause_seek_and_position_use_standard_avtransport_actions() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Pause),
        Reply::ok(SoapAction::Seek),
        Reply::fields(
            SoapAction::GetPositionInfo,
            "<RelTime>0:01:02.250</RelTime><TrackDuration>0:03:00</TrackDuration>",
        ),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let cancel = CancellationToken::new();
    run(async {
        client.pause(&cancel).await.result.unwrap();
        client
            .seek(Duration::from_millis(62_250), &cancel)
            .await
            .result
            .unwrap();
        let position = client.get_position_info(&cancel).await.result.unwrap();
        assert_eq!(position.position, Some(Duration::from_millis(62_250)));
        assert_eq!(position.duration, Some(Duration::from_secs(180)));
    });
    let requests = fixture.join();
    assert_eq!(text(&requests[1].body, "Unit"), "REL_TIME");
    assert_eq!(text(&requests[1].body, "Target"), "0:01:02.250");
}

#[test]
fn three_consecutive_protocol_faults_disable_polling_without_disconnect() {
    for reply in [
        Reply::raw(Some(SoapAction::GetTransportInfo), 500, fault(401)),
        Reply::raw(Some(SoapAction::GetTransportInfo), 404, "missing"),
        Reply::raw(Some(SoapAction::GetTransportInfo), 200, "not XML"),
        Reply::ok(SoapAction::GetTransportInfo),
    ] {
        let fixture = Fixture::start(vec![reply; 3]);
        let client = fixture_client(&fixture, HTTP_TIMEOUT);
        let mut monitor = TransportMonitor::default();
        run(async {
            for _ in 0..2 {
                let sample = monitor.poll(&client, &CancellationToken::new()).await;
                assert_eq!(sample.decision, MonitorDecision::ProtocolFailure);
                assert!(sample.operation.unwrap().result.is_err());
            }
            let sample = monitor.poll(&client, &CancellationToken::new()).await;
            assert_eq!(sample.decision, MonitorDecision::Disabled);
            assert!(sample.operation.unwrap().result.is_err());
            assert!(
                monitor
                    .poll(&client, &CancellationToken::new())
                    .await
                    .operation
                    .is_none()
            );
        });
        assert_eq!(fixture.join().len(), 3);
    }
}

#[test]
fn successful_reads_and_network_failures_break_the_protocol_fault_streak() {
    let action = SoapAction::GetTransportInfo;
    let bad = Reply::raw(Some(action), 500, fault(401));
    let playing = Reply::fields(
        action,
        "<CurrentTransportState>PLAYING</CurrentTransportState>",
    );
    let fixture = Fixture::start(vec![
        bad.clone(),
        playing.clone(),
        bad.clone(),
        bad.clone(),
        playing.clone(),
        bad.clone(),
        bad.clone(),
        Reply::reset(action),
        bad.clone(),
        bad.clone(),
        bad,
        playing,
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let cancel = CancellationToken::new();
    let mut monitor = TransportMonitor::default();
    run(async {
        use MonitorDecision::{Observed, ProtocolFailure, TransientFailure};
        for decision in [
            ProtocolFailure,
            Observed,
            ProtocolFailure,
            ProtocolFailure,
            Observed,
            ProtocolFailure,
            ProtocolFailure,
            TransientFailure,
            ProtocolFailure,
            ProtocolFailure,
        ] {
            assert_eq!(monitor.poll(&client, &cancel).await.decision, decision);
        }
        assert_eq!(monitor.timed_out().decision, TransientFailure);
        assert_eq!(
            monitor.poll(&client, &cancel).await.decision,
            ProtocolFailure
        );
        assert_eq!(
            monitor.poll(&client, &cancel).await.state,
            Some(TransportState::Playing)
        );
    });
    fixture.join();
}

#[test]
fn unknown_transport_state_disables_monitoring_without_disconnect() {
    let fixture = Fixture::start(vec![Reply::fields(
        SoapAction::GetTransportInfo,
        "<CurrentTransportState>VENDOR_UNKNOWN</CurrentTransportState>",
    )]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let mut monitor = TransportMonitor::default();
    let sample = run(monitor.poll(&client, &CancellationToken::new()));
    assert_eq!(sample.state, Some(TransportState::Unknown));
    assert_eq!(sample.decision, MonitorDecision::Disabled);
    fixture.join();
}

#[test]
fn disabled_transport_monitor_backs_off_and_reports_a_recovered_terminal_state() {
    use MonitorDecision::{Disabled, Observed};
    let action = SoapAction::GetTransportInfo;
    let fault = Reply::raw(Some(action), 500, fault(401));
    let state = |value| {
        Reply::fields(
            action,
            &format!("<CurrentTransportState>{value}</CurrentTransportState>"),
        )
    };
    let fixture = Fixture::start(vec![
        state("PLAYING"),
        fault.clone(),
        fault.clone(),
        fault.clone(),
        fault.clone(),
        fault.clone(),
        fault,
        state("STOPPED"),
        state("PLAYING"),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let cancel = CancellationToken::new();
    let mut monitor = TransportMonitor::default();
    run(async {
        assert_eq!(
            monitor.poll(&client, &cancel).await.state,
            Some(TransportState::Playing)
        );
        for _ in 0..3 {
            monitor.poll(&client, &cancel).await;
        }
        for delay in [2, 4, 8, 8] {
            let remaining = monitor
                .retry_at
                .unwrap()
                .saturating_duration_since(Instant::now());
            assert!(remaining <= Duration::from_secs(delay));
            assert!(remaining > Duration::from_secs(delay - 1));
            let backed_off = monitor.poll(&client, &cancel).await;
            assert_eq!(backed_off.decision, Disabled);
            assert!(backed_off.operation.is_none());
            monitor.retry_at = Some(Instant::now());
            let probe = monitor.poll(&client, &cancel).await;
            assert!(probe.operation.is_some());
            if probe.decision == Observed {
                assert_eq!(probe.state, Some(TransportState::Stopped));
                assert!(monitor.retry_at.is_none());
            }
        }
        assert_eq!(
            monitor.poll(&client, &cancel).await.state,
            Some(TransportState::Playing)
        );
        assert_eq!(monitor.retry_step, 0);
    });
    assert_eq!(fixture.join().len(), 9);
}

#[test]
fn only_three_consecutive_network_failures_disconnect_and_stopped_is_observational() {
    let action = SoapAction::GetTransportInfo;
    let fixture = Fixture::start(vec![
        Reply::reset(action),
        Reply::fields(
            action,
            "<CurrentTransportState>STOPPED</CurrentTransportState>",
        ),
        Reply::reset(action),
        Reply::reset(action),
        Reply::reset(action),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let mut monitor = TransportMonitor::default();
    run(async {
        let cancel = CancellationToken::new();
        assert_eq!(
            monitor.poll(&client, &cancel).await.decision,
            MonitorDecision::TransientFailure
        );
        let stopped = monitor.poll(&client, &cancel).await;
        assert_eq!(stopped.decision, MonitorDecision::Observed);
        assert_eq!(stopped.state, Some(TransportState::Stopped));
        assert_eq!(
            monitor.poll(&client, &cancel).await.decision,
            MonitorDecision::TransientFailure
        );
        assert_eq!(
            monitor.poll(&client, &cancel).await.decision,
            MonitorDecision::TransientFailure
        );
        assert_eq!(
            monitor.poll(&client, &cancel).await.decision,
            MonitorDecision::Disconnected
        );
    });
    fixture.join();
}

#[test]
fn cancellation_aborts_a_pending_soap_request_within_100ms() {
    // Use the request hook from R1 stabilization 45a2e8d: cancellation must
    // exercise a pending SOAP response, not race the TCP connection setup.
    let (received, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let fixture = Fixture::start_with_request_hook(
        vec![Reply::ok(SoapAction::Stop).delayed(Duration::from_millis(350))],
        move |_, _| received.send(()).unwrap(),
    );
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    run(async {
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let worker = tokio::spawn(async move { client.stop(&trigger).await });
        tokio::time::timeout(Duration::from_secs(2), requests.recv())
            .await
            .unwrap()
            .unwrap();
        let since = Instant::now();
        cancel.cancel();
        let operation = tokio::time::timeout(Duration::from_millis(100), worker)
            .await
            .unwrap()
            .unwrap();
        assert!(operation.result.unwrap_err().is_cancelled());
        assert!(since.elapsed() < Duration::from_millis(100));
    });
    fixture.join();
}

#[test]
fn soap_is_bounded_and_redirects_are_never_followed() {
    for chunked in [false, true] {
        let mut reply = Reply::raw(
            Some(SoapAction::GetTransportInfo),
            200,
            "x".repeat(dlna_policy::MAX_SOAP_BYTES + 1),
        );
        reply.chunked = chunked;
        let fixture = Fixture::start(vec![reply]);
        let client = fixture_client(&fixture, HTTP_TIMEOUT);
        let error = run(client.get_transport_info(&CancellationToken::new()))
            .result
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Policy(PolicyError::TooLarge));
        assert_eq!(error.http_status, Some(200));
        fixture.join();
    }
    let mut reply = Reply::raw(Some(SoapAction::Pause), 302, "moved");
    reply.headers = "Location: http://127.0.0.1:1/admin\r\n".into();
    let fixture = Fixture::start(vec![reply]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let error = run(client.pause(&CancellationToken::new()))
        .result
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::HttpStatus);
    assert_eq!(error.http_status, Some(302));
    fixture.join();
}

#[test]
fn lebo_uses_the_same_control_sequence_and_untrusted_routes_are_rejected() {
    let fixture = Fixture::start(vec![
        Reply::ok(SoapAction::Stop),
        stopped_reply(),
        Reply::ok(SoapAction::SetAVTransportURI),
        Reply::ok(SoapAction::Play),
    ]);
    let mut renderer = fixture.renderer();
    renderer.description.vendor_class = dlna_policy::VendorClass::Lebo;
    assert!(ControlClient::new(renderer.clone()).is_err()); // Production never admits loopback fixtures.
    let client = ControlClient::with_policy(
        renderer.clone(),
        &[Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        HTTP_TIMEOUT,
    )
    .unwrap();
    let uri = format!("http://{}/cast.ts", fixture.address);
    assert!(
        run(client.start(
            request(&uri, CapabilityQuery::Skip),
            &CancellationToken::new()
        ))
        .result
        .is_ok()
    );
    fixture.join();
    renderer.local_address = Ipv4Addr::new(127, 0, 0, 2);
    assert!(
        ControlClient::with_policy(
            renderer,
            &[Ipv4Addr::LOCALHOST],
            AddressScope::LoopbackOnly,
            HTTP_TIMEOUT
        )
        .is_err()
    );
}

#[test]
fn selected_local_interface_is_used_even_when_the_route_changes_to_tun() {
    let fixture = Fixture::start(vec![Reply::ok(SoapAction::Play)]);
    let mut renderer = fixture.renderer();
    renderer.context.source = DiscoverySource::SearchResponse;
    renderer.context.route = Some(RouteFacts {
        selection: Some(LocalSourceKind::ReplyInterface),
        routed_source_is_local: Some(false),
        route_matches_selected: Some(false),
        route_matches_reply: Some(false),
    });
    let client = ControlClient::with_route_lookup(
        renderer,
        &[Ipv4Addr::LOCALHOST],
        AddressScope::LoopbackOnly,
        HTTP_TIMEOUT,
        |_| Ok(Ipv4Addr::new(198, 18, 0, 1)),
    )
    .unwrap();
    let operation = run(client.play(&CancellationToken::new()));
    operation.result.unwrap();
    let context = operation.stages[0].context.as_ref().unwrap();
    assert_eq!(
        context.route.as_ref().unwrap().selection,
        Some(LocalSourceKind::ReplyInterface)
    );
    assert_eq!(
        context.route.as_ref().unwrap().route_matches_selected,
        Some(false)
    );
    assert_eq!(fixture.join()[0].peer.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
}

#[test]
fn rejected_control_endpoint_reports_only_address_class_and_port_match() {
    let fixture = Fixture::start(vec![]);
    let mut renderer = fixture.renderer();
    let location = "http://192.168.1.20:8123/description";
    renderer.description.location = location.into();
    renderer.local_address = Ipv4Addr::new(192, 168, 1, 5);
    for (url, class, same_port) in [
        ("http://127.0.0.1:8123/private", "loopback", true),
        ("http://0.0.0.0/private", "unspecified", false),
        ("http://192.168.1.45:8123/private", "same_subnet_24", true),
        ("http://10.9.8.7/private", "other_private", false),
        ("http://8.8.8.8/private", "public", false),
        ("https://secret-name.invalid/private", "unknown", false),
    ] {
        renderer.description.av_transport.control_url = url.into();
        let e = ControlClient::with_route_lookup(
            renderer.clone(),
            &[renderer.local_address],
            AddressScope::Lan,
            HTTP_TIMEOUT,
            |_| Ok(Ipv4Addr::new(192, 168, 1, 5)),
        )
        .err()
        .unwrap();
        let value = serde_json::json!(e.description.unwrap());
        assert_eq!(value["control_address_class"], class);
        assert_eq!(value["control_port_same"], same_port);
        assert!(
            !value
                .to_string()
                .contains(Url::parse(url).unwrap().host_str().unwrap())
        );
    }
    fixture.join();
}

const SET: SoapAction = SoapAction::SetAVTransportURI;
const PLAY: SoapAction = SoapAction::Play;
const ASK: SoapAction = SoapAction::GetTransportInfo;
const METADATA: &str = "<DIDL-Lite><item><title>Paper Lanterns</title></item></DIDL-Lite>";

/// Only the exchange that gives a receiver its address and starts it. The port
/// closes after the last reply, so a request too many shows as a failed stage.
fn set_and_play(
    replies: Vec<Reply>,
    metadata: &str,
    timeout: Duration,
) -> (
    Result<tokio::time::Instant, DlnaError>,
    Vec<StageResult>,
    Vec<Request>,
) {
    let fixture = Fixture::start(replies);
    let client = fixture_client(&fixture, timeout);
    let uri = format!("http://{}/songs/paper-lanterns.ts", fixture.address);
    let mut stages = Vec::new();
    let result = run(client.set_and_play(&uri, metadata, &CancellationToken::new(), &mut stages));
    (result, stages, fixture.join())
}

/// Action, attempt, disposition and success of each stage.
fn course(stages: &[StageResult]) -> Vec<(SoapAction, u8, Disposition, bool)> {
    let line = |stage: &StageResult| {
        assert!(stage.context.is_some());
        let Stage::Action(action) = stage.stage else {
            panic!("{:?}", stage.stage)
        };
        let ok = stage.result.is_ok();
        (action, stage.attempt, stage.disposition, ok)
    };
    stages.iter().map(line).collect()
}

#[test]
fn an_address_refused_with_metadata_is_offered_without_them() {
    for refusal in [
        Reply::raw(Some(SET), 500, fault(402)),
        // Some receivers send a fault with the status of a success.
        Reply::raw(Some(SET), 200, fault(714)),
        Reply::raw(Some(SET), 501, "no such thing"),
        Reply::raw(Some(SET), 500, "x".repeat(dlna_policy::MAX_SOAP_BYTES + 1)),
    ] {
        let replies = vec![refusal, Reply::ok(SET), Reply::ok(PLAY)];
        let (result, stages, requests) = set_and_play(replies, METADATA, HTTP_TIMEOUT);
        result.unwrap();
        assert_eq!(
            course(&stages),
            [
                (SET, 1, Disposition::Retrying, false),
                (SET, 2, Disposition::Applied, true),
                (PLAY, 1, Disposition::Applied, true),
            ]
        );
        let [with, without] = [&requests[0].body, &requests[1].body];
        assert_eq!(text(with, "CurrentURIMetaData"), METADATA);
        assert_eq!(text(without, "CurrentURIMetaData"), "");
        assert_eq!(text(with, "CurrentURI"), text(without, "CurrentURI"));
    }
}

#[test]
fn an_address_refused_twice_is_not_played_and_the_last_reason_counts() {
    let replies = vec![
        Reply::raw(Some(SET), 500, fault(714)),
        Reply::raw(Some(SET), 500, fault(716)),
    ];
    let (result, stages, _) = set_and_play(replies, METADATA, HTTP_TIMEOUT);
    assert_eq!(result.unwrap_err().upnp_code, Some(716));
    assert_eq!(
        course(&stages),
        [
            (SET, 1, Disposition::Retrying, false),
            (SET, 2, Disposition::Applied, false),
        ]
    );

    // Without metadata there is nothing left to leave out.
    let replies = vec![Reply::raw(Some(SET), 500, fault(714))];
    let (result, stages, _) = set_and_play(replies, "", HTTP_TIMEOUT);
    assert_eq!(result.unwrap_err().upnp_code, Some(714));
    assert_eq!(course(&stages), [(SET, 1, Disposition::Applied, false)]);
}

#[test]
fn an_address_lost_in_the_network_is_not_offered_again() {
    let late = Reply::ok(SET).delayed(Duration::from_millis(600));
    for (reply, code) in [
        (Reply::reset(SET), ErrorCode::Io),
        (late, ErrorCode::Timeout),
    ] {
        let (result, stages, _) = set_and_play(vec![reply], METADATA, Duration::from_millis(200));
        assert_eq!(result.unwrap_err().code, code);
        assert_eq!(course(&stages), [(SET, 1, Disposition::Applied, false)]);
    }
}

#[test]
fn arguments_arrive_as_they_were_given_and_in_the_order_of_the_action() {
    let metadata = "<item title=\"Rain & 'Wind' <live>\">\r\n\t雨と風 🎤 &amp; ]]></item>";
    let fixture = Fixture::start(vec![Reply::ok(SET), Reply::ok(PLAY)]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let uri = format!(
        "http://{}/songs/rain.ts?singer=Ann's&key=+2&mark=%3C%26%3E",
        fixture.address
    );
    let cancel = CancellationToken::new();
    run(client.set_and_play(&uri, metadata, &cancel, &mut Vec::new())).unwrap();
    let requests = fixture.join();
    for (request, action, expected) in [
        (
            &requests[0],
            "SetAVTransportURI",
            vec![
                ("InstanceID", "0"),
                ("CurrentURI", uri.as_str()),
                ("CurrentURIMetaData", metadata),
            ],
        ),
        (
            &requests[1],
            "Play",
            vec![("InstanceID", "0"), ("Speed", "1")],
        ),
    ] {
        let document =
            dlna_policy::bounded_xml(&request.body, dlna_policy::MAX_SOAP_BYTES).unwrap();
        let call = document
            .descendants()
            .find(|node| node.tag_name().name() == action)
            .unwrap();
        let sent: Vec<_> = call
            .children()
            .map(|field| (field.tag_name().name(), field.text().unwrap_or_default()))
            .collect();
        assert_eq!(sent, expected);
    }
}

#[test]
fn play_is_repeated_once_a_second_after_any_failure() {
    for failure in [
        Reply::raw(Some(PLAY), 500, fault(701)),
        Reply::raw(Some(PLAY), 503, "still loading"),
        Reply::reset(PLAY),
    ] {
        let replies = vec![
            Reply::ok(SET),
            failure,
            Reply::ok(PLAY).delayed(Duration::from_millis(300)),
        ];
        let (result, stages, requests) = set_and_play(replies, METADATA, HTTP_TIMEOUT);
        assert_eq!(
            course(&stages),
            [
                (SET, 1, Disposition::Applied, true),
                (PLAY, 1, Disposition::Retrying, false),
                (PLAY, 2, Disposition::Applied, true),
            ]
        );
        // When the second one was sent, not when it was answered.
        let sent = result.unwrap().into_std();
        assert!(sent >= requests[1].at + Duration::from_secs(1));
        assert!(sent <= requests[2].at);
    }
}

#[test]
fn a_slow_answer_to_play_does_not_move_its_moment() {
    let slow = Reply::ok(PLAY).delayed(Duration::from_millis(300));
    let (result, _, requests) = set_and_play(vec![Reply::ok(SET), slow], METADATA, HTTP_TIMEOUT);
    let sent = result.unwrap().into_std();
    assert!(requests[0].at <= sent && sent <= requests[1].at);
}

#[test]
fn play_refused_twice_fails_with_the_last_reason() {
    let replies = vec![
        Reply::ok(SET),
        Reply::raw(Some(PLAY), 500, fault(701)),
        Reply::raw(Some(PLAY), 500, fault(704)),
    ];
    let (result, stages, _) = set_and_play(replies, METADATA, HTTP_TIMEOUT);
    assert_eq!(result.unwrap_err().upnp_code, Some(704));
    assert_eq!(
        course(&stages),
        [
            (SET, 1, Disposition::Applied, true),
            (PLAY, 1, Disposition::Retrying, false),
            (PLAY, 2, Disposition::Applied, false),
        ]
    );
}

#[test]
fn a_start_given_up_before_the_second_play_ends_at_once_and_keeps_its_stages() {
    for dropped in [false, true] {
        let (asked, mut requests) = tokio::sync::mpsc::unbounded_channel();
        let fixture = Fixture::start_with_request_hook(
            vec![Reply::ok(SET), Reply::raw(Some(PLAY), 500, fault(701))],
            move |index, _| asked.send(index).unwrap(),
        );
        let client = fixture_client(&fixture, HTTP_TIMEOUT);
        let uri = format!("http://{}/songs/paper-lanterns.ts", fixture.address);
        let cancel = CancellationToken::new();
        let mut stages = Vec::new();
        run(async {
            let start = client.set_and_play(&uri, METADATA, &cancel, &mut stages);
            let in_the_pause = async {
                while requests.recv().await.is_some_and(|index| index != 1) {}
                // Enough for the refusal to arrive, and less than the pause.
                tokio::time::sleep(Duration::from_millis(400)).await;
            };
            if dropped {
                tokio::select! {
                    _ = start => panic!("no second Play is due yet"),
                    () = in_the_pause => {}
                }
            } else {
                let (result, cancelled) = tokio::join!(start, async {
                    in_the_pause.await;
                    cancel.cancel();
                    Instant::now()
                });
                assert!(result.unwrap_err().is_cancelled());
                assert!(cancelled.elapsed() < Duration::from_millis(300));
            }
        });
        assert_eq!(
            course(&stages),
            [
                (SET, 1, Disposition::Applied, true),
                (PLAY, 1, Disposition::Retrying, false),
            ]
        );
        fixture.join();
    }
}

fn state(value: &str) -> Reply {
    Reply::fields(
        ASK,
        &format!("<CurrentTransportState>{value}</CurrentTransportState>"),
    )
}

fn refusal() -> Reply {
    Reply::raw(Some(ASK), 500, fault(501))
}

/// Ends the pause that was just begun, after a look at its length.
fn skip_pause(monitor: &mut TransportMonitor, seconds: u64) {
    let now = Instant::now();
    let pause = monitor.retry_at.replace(now).unwrap() - now;
    let expected = Duration::from_secs(seconds);
    assert!(
        pause <= expected && pause + Duration::from_millis(500) > expected,
        "{pause:?} instead of {expected:?}"
    );
}

/// The next poll says so without a question.
async fn assert_pausing(monitor: &mut TransportMonitor, client: &ControlClient) {
    let sample = monitor.poll(client, &CancellationToken::new()).await;
    assert_eq!(sample.decision, MonitorDecision::Disabled);
    assert!(sample.state.is_none() && sample.operation.is_none());
}

#[test]
fn every_state_of_the_standard_is_observed() {
    let states = [
        ("PLAYING", TransportState::Playing),
        ("TRANSITIONING", TransportState::Transitioning),
        ("PAUSED_PLAYBACK", TransportState::Paused),
        ("STOPPED", TransportState::Stopped),
        ("NO_MEDIA_PRESENT", TransportState::NoMedia),
    ];
    let fixture = Fixture::start(states.map(|(name, _)| state(name)).to_vec());
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let mut monitor = TransportMonitor::default();
    run(async {
        for (name, state) in states {
            let sample = monitor.poll(&client, &CancellationToken::new()).await;
            assert_eq!(sample.decision, MonitorDecision::Observed, "{name}");
            assert_eq!(sample.state, Some(state));
            assert!(sample.operation.unwrap().result.is_ok());
        }
    });
    fixture.join();
}

#[test]
fn only_silence_in_a_row_disconnects() {
    use MonitorDecision::{Disconnected, Observed, ProtocolFailure, TransientFailure};
    let course = [
        (Reply::reset(ASK), TransientFailure),
        (Reply::reset(ASK), TransientFailure),
        // A refusal comes from a receiver that is there.
        (refusal(), ProtocolFailure),
        (Reply::reset(ASK), TransientFailure),
        (Reply::reset(ASK), TransientFailure),
        (Reply::reset(ASK), Disconnected),
        (Reply::reset(ASK), Disconnected),
        (state("TRANSITIONING"), Observed),
        (Reply::reset(ASK), TransientFailure),
    ];
    let fixture = Fixture::start(course.iter().map(|(reply, _)| reply.clone()).collect());
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let cancel = CancellationToken::new();
    let mut monitor = TransportMonitor::default();
    run(async {
        for (poll, (_, decision)) in course.iter().enumerate() {
            let sample = monitor.poll(&client, &cancel).await;
            assert_eq!(sample.decision, *decision, "poll {poll}");
            assert!(sample.operation.is_some());
        }
        fixture.join();
        // A poll that the caller gave up was a silent one too.
        let sample = monitor.timed_out();
        assert_eq!(sample.decision, TransientFailure);
        assert!(sample.state.is_none() && sample.operation.is_none());
        // Now nobody listens at the port any more.
        assert_eq!(monitor.poll(&client, &cancel).await.decision, Disconnected);
    });
}

#[test]
fn an_answer_that_breaks_off_is_a_bad_answer_and_no_silence() {
    use MonitorDecision::{Disabled, ProtocolFailure};
    let cut = "HTTP/1.1 200 OK\r\nContent-Length: 900\r\nConnection: close\r\n\r\n<s:Envelope";
    let fixture = Fixture::start(vec![Reply::verbatim(200, cut); 3]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let mut monitor = TransportMonitor::default();
    run(async {
        for decision in [ProtocolFailure, ProtocolFailure, Disabled] {
            let sample = monitor.poll(&client, &CancellationToken::new()).await;
            assert_eq!(sample.decision, decision);
            assert!(sample.operation.unwrap().result.unwrap_err().is_network());
        }
    });
    fixture.join();
}

#[test]
fn an_unknown_state_begins_pauses_that_only_a_good_answer_ends() {
    use MonitorDecision::{Disabled, Observed};
    let fixture = Fixture::start(vec![
        state("X_WAITING_FOR_SINGER"),
        state("X_WAITING_FOR_SINGER"),
        refusal(),
        state("PLAYING"),
        state("PLAYING"),
        refusal(),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let cancel = CancellationToken::new();
    let mut monitor = TransportMonitor::default();
    run(async {
        for (pause, state) in [
            (2, Some(TransportState::Unknown)),
            (4, Some(TransportState::Unknown)),
            // One refusal is enough here: it is no way out of the pauses.
            (8, None),
        ] {
            let sample = monitor.poll(&client, &cancel).await;
            assert_eq!((sample.decision, sample.state), (Disabled, state));
            assert!(sample.operation.is_some());
            assert_pausing(&mut monitor, &client).await;
            skip_pause(&mut monitor, pause);
        }
        for _ in 0..2 {
            assert_eq!(monitor.poll(&client, &cancel).await.decision, Observed);
        }
        // The refusals of before are forgotten.
        assert_eq!(
            monitor.poll(&client, &cancel).await.decision,
            MonitorDecision::ProtocolFailure
        );
    });
    fixture.join();
}

#[test]
fn a_receiver_that_falls_silent_during_the_pauses_is_noticed() {
    use MonitorDecision::{Disabled, Disconnected, Observed, TransientFailure};
    let fixture = Fixture::start(vec![
        state("X_WAITING_FOR_SINGER"),
        Reply::reset(ASK),
        Reply::reset(ASK),
        Reply::reset(ASK),
        refusal(),
        state("STOPPED"),
    ]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let cancel = CancellationToken::new();
    let mut monitor = TransportMonitor::default();
    run(async {
        for (decision, pause) in [
            (Disabled, 2),
            (TransientFailure, 4),
            (TransientFailure, 8),
            (Disconnected, 8),
            (Disabled, 8),
        ] {
            let sample = monitor.poll(&client, &cancel).await;
            assert_eq!(sample.decision, decision);
            assert!(sample.operation.is_some());
            assert_pausing(&mut monitor, &client).await;
            skip_pause(&mut monitor, pause);
        }
        let sample = monitor.poll(&client, &cancel).await;
        assert_eq!(sample.decision, Observed);
        assert_eq!(sample.state, Some(TransportState::Stopped));
        assert!(monitor.retry_at.is_none());
    });
    fixture.join();
}

#[test]
fn a_question_that_is_given_up_still_begins_the_next_pause() {
    let slow = || state("PLAYING").delayed(Duration::from_millis(500));
    let (asked, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let fixture = Fixture::start_with_request_hook(
        vec![state("X_WAITING_FOR_SINGER"), slow(), slow(), slow()],
        move |index, _| asked.send(index).unwrap(),
    );
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let mut monitor = TransportMonitor::default();
    run(async {
        let cancel = CancellationToken::new();
        monitor.poll(&client, &cancel).await;
        assert_eq!(requests.recv().await, Some(0));
        skip_pause(&mut monitor, 2);

        // The caller has something more important to do.
        tokio::select! {
            _ = monitor.poll(&client, &cancel) => panic!("the answer is held back"),
            request = requests.recv() => assert_eq!(request, Some(1)),
        }
        assert_pausing(&mut monitor, &client).await;
        skip_pause(&mut monitor, 4);

        // The caller waited as long as the pause that began with the question.
        tokio::select! {
            _ = monitor.poll(&client, &cancel) => panic!("the answer is held back"),
            request = requests.recv() => assert_eq!(request, Some(2)),
        }
        skip_pause(&mut monitor, 8);
        assert_eq!(
            monitor.timed_out().decision,
            MonitorDecision::TransientFailure
        );
        assert_pausing(&mut monitor, &client).await;
        skip_pause(&mut monitor, 8);

        let (sample, ()) = tokio::join!(monitor.poll(&client, &cancel), async {
            assert_eq!(requests.recv().await, Some(3));
            cancel.cancel();
        });
        assert_eq!(sample.decision, MonitorDecision::Cancelled);
        assert!(sample.state.is_none());
        assert_pausing(&mut monitor, &client).await;
    });
    fixture.join();
}

#[test]
fn a_cancelled_poll_asks_nothing_and_changes_nothing() {
    let fixture = Fixture::start(vec![refusal(), refusal(), refusal()]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let [active, cancelled] = [CancellationToken::new(), CancellationToken::new()];
    cancelled.cancel();
    let mut monitor = TransportMonitor::default();
    run(async {
        for decision in [
            MonitorDecision::ProtocolFailure,
            MonitorDecision::ProtocolFailure,
            MonitorDecision::Disabled,
        ] {
            assert_eq!(monitor.poll(&client, &active).await.decision, decision);
            let sample = monitor.poll(&client, &cancelled).await;
            assert_eq!(sample.decision, MonitorDecision::Cancelled);
            assert!(sample.state.is_none() && sample.operation.is_none());
        }
        assert_pausing(&mut monitor, &client).await;
        skip_pause(&mut monitor, 2);
    });
    fixture.join();
}

/// The worker counts its two seconds from the question, the monitor from the
/// answer. The poll after the first pause must ask all the same.
#[test]
fn the_first_pause_lets_a_poll_two_seconds_after_the_question_through() {
    let slow = state("X_WAITING_FOR_SINGER").delayed(Duration::from_millis(100));
    let fixture = Fixture::start(vec![slow, state("PLAYING")]);
    let client = fixture_client(&fixture, HTTP_TIMEOUT);
    let cancel = CancellationToken::new();
    let mut monitor = TransportMonitor::default();
    run(async {
        let question = tokio::time::Instant::now();
        monitor.poll(&client, &cancel).await;
        tokio::time::sleep_until(question + Duration::from_secs(1)).await;
        assert_pausing(&mut monitor, &client).await;
        tokio::time::sleep_until(question + Duration::from_secs(2)).await;
        let sample = monitor.poll(&client, &cancel).await;
        assert_eq!(sample.state, Some(TransportState::Playing));
    });
    fixture.join();
}
