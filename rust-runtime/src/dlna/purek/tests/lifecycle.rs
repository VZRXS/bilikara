// Adapted from bilikara-next 7750dca, native_host/purek/tests.rs (MIT), with
// ChunK-Helper 3b00533 lifecycle behavior (MIT). See THIRD_PARTY_NOTICES.md.
use super::*;

#[test]
fn retained_check_never_registers_or_releases_on_a_route_or_identity_change() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        device("uuid:fixture", true),
        device("uuid:other", true),
        authorized(),
    ]);
    let mut session = connect(&client(), &fixture).result.unwrap();
    let cancel = CancellationToken::new();
    assert_eq!(run(session.check_retained(&cancel)), Ok(()));
    session.client.route_lookup = |_| Ok(Ipv4Addr::new(127, 0, 0, 2));
    assert_eq!(
        run(session.check_retained(&cancel)),
        Err(PureKErrorCode::RouteChanged)
    );
    session.client.route_lookup = |_| Ok(Ipv4Addr::LOCALHOST);
    assert_eq!(
        run(session.check_retained(&cancel)),
        Err(PureKErrorCode::IdentityChanged)
    );
    assert!(session.is_registered());
    run(session.release()).result.unwrap();
    assert_eq!(fixture.join().len(), 6);
}

#[test]
fn home_code_pairs_the_routed_host_ip_before_description_then_can_control_and_revoke() {
    let host = Ipv4Addr::new(127, 0, 0, 2);
    let mut client = client();
    if !crate::dlna::test_support::loopback_aliases("home pairing", &[host]) {
        return;
    }
    client.route_lookup = |_| Ok(Ipv4Addr::new(127, 0, 0, 2));
    let fixture = Fixture::start(vec![
        pairing_reply("<Uuid>uuid:private-pairing-id</Uuid>"),
        device("uuid:1234abcd-5678-synthetic", true),
        Reply::ok(SoapAction::Play),
        authorized(),
    ]);
    let raw = format!(
        "http://conn.dolphinstar.cn/Remote?url=http://{}&token=1234abcd-5678&name=%B2%E2%CA%D4",
        fixture.address
    );
    let operation = run(client.connect(
        &raw,
        AddressApproval::LanLiteralOnly,
        &CancellationToken::new(),
    ));
    let trace = format!("{:?}", operation.stages);
    assert_eq!(
        operation
            .stages
            .iter()
            .find(|s| s.phase == Phase::Confirm)
            .unwrap()
            .facts
            .udn_same,
        Some(false)
    );
    for secret in ["private-pairing-id", "1234abcd-5678", &raw] {
        assert!(!trace.contains(secret));
    }
    let mut session = operation.result.unwrap();
    assert!(session.is_registered());
    run(session
        .control_client()
        .unwrap()
        .play(&CancellationToken::new()))
    .result
    .unwrap();
    run(session.release()).result.unwrap();
    assert_ne!(fixture.address.ip(), IpAddr::V4(host));
    let requests = fixture.join();
    assert!(
        requests[1]
            .headers
            .starts_with("GET /description.xml HTTP/1.1\r\n")
    );
    for (index, enabled) in [(0, "1"), (3, "0")] {
        assert!(requests[index].headers.starts_with(
            "POST /_urn:schemas-upnp-org:service:ConnectionManager_control HTTP/1.1\r\n"
        ));
        assert_eq!(
            requests[index].header("content-type"),
            Some("text/xml; charset=\"utf-8\"")
        );
        assert_eq!(
            requests[index].header("SOAPAction"),
            Some("\"urn:schemas-upnp-org:service:ConnectionManager:1#SetDeviceAuthorization\"")
        );
        assert_eq!(requests[index].peer.ip(), IpAddr::V4(host));
        assert!(
            requests[index]
                .body
                .contains(&format!("<DeviceIP>{host}</DeviceIP>"))
        );
        assert!(
            requests[index]
                .body
                .contains("<Token>1234abcd-5678</Token>")
        );
        assert!(
            requests[index]
                .body
                .contains(&format!("<Enable>{enabled}</Enable>"))
        );
    }
}

fn pairing_reply(fields: &str) -> Reply {
    let body = format!(
        "<s:Envelope xmlns:s='http://schemas.xmlsoap.org/soap/envelope/'><s:Body><u:SetDeviceAuthorizationResponse xmlns:u='urn:schemas-upnp-org:service:ConnectionManager:1'>{fields}</u:SetDeviceAuthorizationResponse></s:Body></s:Envelope>"
    );
    authorization(200, &body)
}

#[test]
fn home_discovered_location_is_preserved_and_route_change_only_releases_the_old_lease() {
    if !crate::dlna::test_support::loopback_aliases(
        "home route change",
        &[Ipv4Addr::new(127, 0, 0, 2)],
    ) {
        return;
    }
    let fixture = Fixture::start(vec![
        pairing_reply("<Uuid>uuid:FIXTURE</Uuid>"),
        device("uuid:fixture", true),
        device("uuid:fixture", true),
        authorized(),
    ]);
    let location = format!("http://{}/upnp/device.xml?instance=2", fixture.address);
    let room = Room::parse_with_discovery(
        "https://conn.dolphinstar.cn/Remote?token=1234abcd-5678",
        NetworkPolicy::LoopbackFixture,
        Some(&location),
    );
    let cancel = CancellationToken::new();
    let operation = run(client().connect_parsed(
        room,
        AddressApproval::LanLiteralOnly,
        &cancel,
        Instant::now(),
    ));
    let confirm = operation
        .stages
        .iter()
        .find(|s| s.phase == Phase::Confirm)
        .unwrap();
    assert_eq!(confirm.facts.udn_same, Some(true));
    let mut session = operation.result.unwrap();
    session.record_transport_poll(
        1,
        Some(dlna_policy::TransportState::Playing),
        Some(true),
        Instant::now(),
    );
    session.client.route_lookup = |_| Ok(Ipv4Addr::new(127, 0, 0, 2));
    let health = run(session.poll_health(&cancel));
    assert_eq!(health.result.unwrap(), HealthState::Offline);
    assert!(
        health
            .stages
            .iter()
            .any(|s| s.error_code == Some(PureKErrorCode::RouteChanged))
    );
    assert!(!session.is_registered());
    let requests = fixture.join();
    assert_eq!(requests.len(), 4);
    assert!(
        requests[0].headers.starts_with(
            "POST /_urn:schemas-upnp-org:service:ConnectionManager_control HTTP/1.1\r\n"
        )
    );
    assert!(requests[0].body.contains("<Enable>1</Enable>"));
    for request in &requests[1..3] {
        assert!(
            request
                .headers
                .starts_with("GET /upnp/device.xml?instance=2 HTTP/1.1\r\n")
        );
    }
    assert!(requests[3].body.contains("<DeviceIP>127.0.0.1</DeviceIP>"));
    assert!(requests[3].body.contains("<Enable>0</Enable>"));
}

#[test]
fn failed_home_pairing_never_loads_description() {
    let mut non_ok = pairing_reply("<Uuid>uuid:private-pairing-id</Uuid>");
    non_ok.status = 503;
    for rejection in [
        authorization(500, &fault(606)),
        authorization(200, &fault(606)),
        authorization(204, ""),
        authorization(200, ""),
        pairing_reply(""),
        pairing_reply("<Uuid> </Uuid>"),
        pairing_reply("<Uuid>private-pairing-id</Uuid>"),
        pairing_reply("<Uuid>uuid:</Uuid>"),
        pairing_reply("<Uuid>uuid: </Uuid>"),
        authorization(200, "<unrelated><Uuid>private</Uuid></unrelated>"),
        non_ok,
    ] {
        let expected = if matches!(rejection.status, 204 | 503) {
            PureKErrorCode::Http
        } else {
            PureKErrorCode::AuthorizationRejected
        };
        let fixture = Fixture::start(vec![rejection]);
        let raw = format!(
            "http://conn.dolphinstar.cn/Remote?url=http://{}&token=1234abcd-5678",
            fixture.address
        );
        let operation = run(client().connect(
            &raw,
            AddressApproval::LanLiteralOnly,
            &CancellationToken::new(),
        ));
        assert_eq!(operation.result.unwrap_err().code, expected);
        assert!(
            operation
                .stages
                .iter()
                .any(|step| step.phase == Phase::Register && step.error_code == Some(expected))
        );
        assert!(
            !operation
                .stages
                .iter()
                .any(|step| matches!(step.phase, Phase::Revoke | Phase::Confirm))
        );
        let requests = fixture.join();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].body.contains("<Enable>1</Enable>"));
    }
}

#[test]
fn home_pairing_revokes_a_confirmed_lease_when_description_fails() {
    let fixture = Fixture::start(vec![
        pairing_reply("<Uuid>uuid:fixture</Uuid>"),
        Reply::raw(None, 200, "<root/>"),
        authorized(),
    ]);
    let raw = format!(
        "http://conn.dolphinstar.cn/Remote?url=http://{}&token=1234abcd-5678",
        fixture.address
    );
    let operation = run(client().connect(
        &raw,
        AddressApproval::LanLiteralOnly,
        &CancellationToken::new(),
    ));
    assert_eq!(
        operation.result.unwrap_err().code,
        PureKErrorCode::Description
    );
    let requests = fixture.join();
    assert_eq!(requests.len(), 3);
    assert!(requests[0].body.contains("<Enable>1</Enable>"));
    assert!(requests[1].headers.starts_with("GET /description.xml "));
    assert!(requests[2].body.contains("<Enable>0</Enable>"));
}

#[test]
fn confirmation_retries_route_loss_before_recovery_or_five_failure_cleanup() {
    if !crate::dlna::test_support::loopback_aliases(
        "confirmation_retries_route_loss_before_recovery_or_five_failure_cleanup",
        &[Ipv4Addr::new(127, 1, 0, 1)],
    ) {
        return;
    }
    use std::sync::atomic::{AtomicUsize, Ordering};
    static ROUTES: AtomicUsize = AtomicUsize::new(0);
    static FAILURES: AtomicUsize = AtomicUsize::new(0);
    for failure_count in [1, 5] {
        ROUTES.store(0, Ordering::SeqCst);
        FAILURES.store(failure_count, Ordering::SeqCst);
        let mut client = client();
        // A different /24 prevents a same-subnet fallback from hiding the
        // simulated missing route. Both addresses are local loopback fixtures.
        client.interfaces = Some(vec![Ipv4Addr::new(127, 1, 0, 1)]);
        client.route_lookup = |_| {
            let call = ROUTES.fetch_add(1, Ordering::SeqCst);
            if call > 0 && call <= FAILURES.load(Ordering::SeqCst) {
                Err(DlnaError::new(ErrorCode::RouteUnavailable))
            } else {
                Ok(Ipv4Addr::new(127, 1, 0, 1))
            }
        };
        let mut replies = vec![device("uuid:fixture", false), authorized()];
        if failure_count == 1 {
            replies.push(device("uuid:fixture", true));
        }
        replies.push(authorized());
        let fixture = Fixture::start(replies);
        let operation = connect(&client, &fixture);
        let failed_routes: Vec<_> = operation
            .stages
            .iter()
            .filter(|stage| stage.phase == Phase::Route && stage.stage.result.is_err())
            .collect();
        assert_eq!(failed_routes.len(), failure_count);
        for (index, stage) in failed_routes.iter().enumerate() {
            assert_eq!(stage.stage.attempt as usize, index + 1);
            assert_eq!(
                stage.stage.disposition,
                if index < 4 {
                    Disposition::Retrying
                } else {
                    Disposition::Applied
                }
            );
        }
        if failure_count == 1 {
            assert!(
                !operation
                    .stages
                    .iter()
                    .any(|stage| stage.phase == Phase::Revoke)
            );
            let confirmed = operation
                .stages
                .iter()
                .find(|stage| stage.phase == Phase::Confirm)
                .unwrap();
            assert_eq!(confirmed.stage.attempt, 2);
            let mut session = operation.result.unwrap();
            assert!(session.is_registered());
            run(session.release()).result.unwrap();
        } else {
            assert_eq!(operation.result.unwrap_err().code, PureKErrorCode::Route);
            assert!(
                operation
                    .stages
                    .iter()
                    .any(|stage| stage.phase == Phase::Revoke)
            );
        }
        let requests = fixture.join();
        assert_eq!(requests.len(), if failure_count == 1 { 4 } else { 3 });
        let last = requests.last().unwrap();
        assert!(last.body.contains("<Enable>0</Enable>"));
        assert!(last.body.contains("<DeviceIP>127.1.0.1</DeviceIP>"));
        assert_eq!(
            requests[0].peer.ip(),
            IpAddr::V4(Ipv4Addr::new(127, 1, 0, 1))
        );
    }
}

#[test]
fn qr_receiver_query_never_reaches_description_soap_or_notify() {
    let receiver = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let mut client = client();
    client.notify_destination = receiver.local_addr().unwrap();
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        Reply::ok(SoapAction::Play),
        authorized(),
    ]);
    let raw = room_qr(
        &format!(
            "http://{}/room?room=qr-private-room&bill=qr-private-bill#qr-private-fragment",
            fixture.address
        ),
        "opaque+token",
    );
    let operation = run(client.connect(
        &raw,
        AddressApproval::LanLiteralOnly,
        &CancellationToken::new(),
    ));
    let mut diagnostics = format!("{:?}", operation.stages);
    let mut session = operation.result.unwrap();
    assert_eq!(
        session.renderer().unwrap().description.location,
        format!("http://{}/room/description.xml", fixture.address)
    );
    let control = run(session
        .control_client()
        .unwrap()
        .play(&CancellationToken::new()));
    control.result.unwrap();
    let release = run(session.release());
    release.result.unwrap();
    diagnostics.push_str(&format!(
        "{:?}{:?}{session:?}",
        control.stages, release.stages
    ));
    let address = fixture.address;
    let requests = fixture.join();
    for index in [0, 2] {
        assert!(
            requests[index]
                .headers
                .starts_with("GET /room/description.xml HTTP/1.1\r\n")
        );
    }
    // Query supplied by the service description is a separate protocol field;
    // preserve it while removing every parameter inherited from the QR URL.
    for index in [1, 4] {
        assert!(
            requests[index]
                .headers
                .starts_with("POST /cm?opaque=room HTTP/1.1\r\n")
        );
    }
    assert!(requests[3].headers.starts_with("POST /av HTTP/1.1\r\n"));
    let mut buffer = [0; 4096];
    for _ in 0..10 {
        let (size, _) = receiver.recv_from(&mut buffer).unwrap();
        let packet = std::str::from_utf8(&buffer[..size]).unwrap();
        if packet.contains("NTS: ssdp:alive") {
            assert!(packet.contains(&format!(
                "LOCATION: http://{}/room/description.xml\r\n",
                address
            )));
        } else {
            assert!(packet.contains("NTS: ssdp:byebye"));
            assert!(!packet.contains("LOCATION:"));
        }
        for private in ["qr-private-room", "qr-private-bill", "qr-private-fragment"] {
            assert!(!packet.contains(private));
        }
    }
    for private in ["qr-private-room", "qr-private-bill", "qr-private-fragment"] {
        assert!(!diagnostics.contains(private));
        assert!(
            requests
                .iter()
                .all(|request| !request.headers.contains(private))
        );
    }
}

#[test]
fn auth_unlocks_avtransport_then_t2_control_and_release_use_real_endpoints() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        Reply::ok(SoapAction::Play),
        authorized(),
    ]);
    let operation = connect(&client(), &fixture);
    let before = operation
        .stages
        .iter()
        .find(|step| step.phase == Phase::DescriptionBefore)
        .unwrap();
    assert_eq!(
        before.facts.services.as_ref().unwrap().entries,
        vec![ServiceSummaryEntry {
            kind: ServiceKind::ConnectionManager,
            version: 1
        }]
    );
    let confirmed = operation
        .stages
        .iter()
        .find(|step| step.phase == Phase::Confirm)
        .unwrap();
    assert_eq!(confirmed.facts.udn_same, Some(true));
    assert_eq!(confirmed.facts.services_changed_after_auth, Some(true));
    assert_eq!(confirmed.facts.services.as_ref().unwrap().entries.len(), 2);
    assert!(
        !operation
            .stages
            .iter()
            .any(|step| step.phase == Phase::Revoke)
    );
    let mut session = operation.result.unwrap();
    assert!(session.is_registered());
    assert!(session.renderer().is_ok());
    run(session
        .control_client()
        .unwrap()
        .play(&CancellationToken::new()))
    .result
    .unwrap();
    let release = run(session.release());
    assert!(release.result.is_ok());
    assert!(!session.is_registered());
    assert!(session.renderer().is_err());
    assert!(run(session.release()).stages.is_empty());
    let requests = fixture.join();
    assert!(
        requests[1]
            .headers
            .starts_with("POST /cm?opaque=room HTTP/1.1")
    );
    assert!(requests[3].headers.starts_with("POST /av HTTP/1.1"));
    assert!(requests[4].body.contains("<Enable>0</Enable>"));
}

#[test]
fn authorization_soap_uses_kirakara_envelope_and_chunk_action_arguments() {
    // Check T2/Kirakara SOAP bytes with ChunK's action argument names. ChunK's
    // own serializer omits the XML declaration and uses an unquoted charset;
    // this fixture does not claim byte-for-byte equality with that request.
    let sender = Ipv4Addr::new(127, 0, 0, 2);
    if !crate::dlna::test_support::loopback_aliases("KTV routed sender", &[sender]) {
        return;
    }
    let mut client = client();
    client.route_lookup = |_| Ok(Ipv4Addr::new(127, 0, 0, 2));
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        authorized(),
    ]);
    let mut session = connect(&client, &fixture).result.unwrap();
    run(session.release()).result.unwrap();
    let requests = fixture.join();
    for (index, enable) in [(1, "1"), (3, "0")] {
        let request = &requests[index];
        let expected = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:SetDeviceAuthorization xmlns:u=\"urn:schemas-upnp-org:service:ConnectionManager:1\"><DeviceIP>{sender}</DeviceIP><Token>token+a/b=&amp;&lt;secret&gt;</Token><Enable>{enable}</Enable></u:SetDeviceAuthorization></s:Body></s:Envelope>"
        );
        assert_eq!(request.body, expected);
        assert_eq!(
            request.header("Content-Type"),
            Some("text/xml; charset=\"utf-8\"")
        );
        assert_eq!(
            request.header("SOAPAction"),
            Some("\"urn:schemas-upnp-org:service:ConnectionManager:1#SetDeviceAuthorization\"")
        );
        assert_eq!(
            request
                .header("Content-Length")
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            expected.len()
        );
        assert_eq!(request.header("Connection"), Some("close"));
        assert_eq!(request.peer.ip(), IpAddr::V4(sender));
    }
    for index in [0, 2] {
        assert!(
            requests[index]
                .headers
                .starts_with("GET /room/description.xml ")
        );
        assert_eq!(requests[index].peer.ip(), IpAddr::V4(sender));
    }
}

#[test]
fn failed_ktv_registration_never_withdraws_an_unannounced_receiver() {
    let listener = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut client = client();
    client.notify_destination = listener.local_addr().unwrap();
    let fixture = Fixture::start(vec![
        device("uuid:fixture", true),
        authorization(500, &fault(606)),
        authorized(),
    ]);
    let operation = connect(&client, &fixture);
    assert_eq!(
        operation.result.unwrap_err().code,
        PureKErrorCode::AuthorizationRejected
    );
    assert!(
        operation
            .stages
            .iter()
            .any(|stage| stage.phase == Phase::Revoke)
    );
    assert!(
        operation
            .stages
            .iter()
            .filter(|stage| stage.phase == Phase::Announcement)
            .all(|stage| stage.facts.announcements_sent == 0)
    );
    let mut packet = [0; 2048];
    assert_eq!(
        listener.recv(&mut packet).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(fixture.join().len(), 3);
}

#[test]
fn nonstandard_http_200_ack_is_recorded_and_confirmation_still_succeeds() {
    for body in ["", "OK", "<vendorResponse/>", "<unclosed"] {
        let fixture = Fixture::start(vec![
            device("uuid:fixture", false),
            authorization(200, body),
            device("uuid:fixture", true),
            authorized(),
        ]);
        let operation = connect(&client(), &fixture);
        let stage = operation
            .stages
            .iter()
            .find(|step| step.phase == Phase::Register)
            .unwrap();
        assert!(stage.stage.result.is_ok());
        assert!(stage.facts.unconfirmed_response);
        assert!(stage.stage.nonconforming_body.is_some());
        let mut session = operation.result.unwrap();
        run(session.release()).result.unwrap();
        fixture.join();
    }
}

#[test]
fn fault_http500_timeout_and_deep_xml_are_distinct_and_all_attempt_cleanup() {
    for (reply, expected, cause, status, upnp) in [
        (
            authorization(500, &fault(606)),
            PureKErrorCode::AuthorizationRejected,
            ErrorCode::Policy(PolicyError::SoapFault(Some(606))),
            Some(500),
            Some(606),
        ),
        (
            authorization(200, &fault(501)),
            PureKErrorCode::AuthorizationRejected,
            ErrorCode::Policy(PolicyError::SoapFault(Some(501))),
            Some(200),
            Some(501),
        ),
        (
            authorization(500, "<html>error</html>"),
            PureKErrorCode::Http,
            ErrorCode::HttpStatus,
            Some(500),
            None,
        ),
        (
            authorization(204, ""),
            PureKErrorCode::Http,
            ErrorCode::HttpStatus,
            Some(204),
            None,
        ),
        (
            authorized().delayed(Duration::from_millis(600)),
            PureKErrorCode::Http,
            ErrorCode::Timeout,
            None,
            None,
        ),
        (
            authorization(200, &"<a>".repeat(10_000)),
            PureKErrorCode::Http,
            ErrorCode::Policy(PolicyError::TooDeep),
            Some(200),
            None,
        ),
    ] {
        // Only a reply that comes too late needs a short limit. A slow machine would miss
        // it with the others as well.
        let mut client = client();
        if cause == ErrorCode::Timeout {
            client.timeout = Duration::from_millis(250);
        }
        let fixture = Fixture::start(vec![device("uuid:fixture", false), reply, authorized()]);
        let operation = connect(&client, &fixture);
        let error = operation.result.unwrap_err();
        assert_eq!(error.code, expected);
        assert_eq!(error.cause.code, cause);
        assert_eq!(error.cause.http_status, status);
        assert_eq!(error.cause.upnp_code, upnp);
        let stage = operation
            .stages
            .iter()
            .find(|step| step.phase == Phase::Register)
            .unwrap();
        assert_eq!(stage.error_code, Some(expected));
        assert!(
            operation
                .stages
                .iter()
                .any(|step| step.phase == Phase::Revoke)
        );
        let requests = fixture.join();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].body.contains("<DeviceIP>127.0.0.1</DeviceIP>"));
        assert!(requests[2].body.contains("<Enable>0</Enable>"));
    }
}

#[test]
fn confirmation_retries_temporary_description_failure_without_revoking_registration() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        Reply::raw(None, 503, "busy"),
        device("uuid:fixture", true),
        authorized(),
    ]);
    let operation = connect(&client(), &fixture);
    let confirms: Vec<_> = operation
        .stages
        .iter()
        .filter(|step| step.phase == Phase::Confirm)
        .collect();
    assert_eq!(confirms.len(), 2);
    assert_eq!(confirms[0].stage.disposition, Disposition::Retrying);
    let failed = confirms[0].stage.result.as_ref().unwrap_err();
    assert_eq!(serde_json::json!(failed.description)["body_bytes"], 4);
    assert!(confirms[1].facts.description.is_some());
    assert_eq!(confirms[1].stage.attempt, 2);
    assert!(
        !operation
            .stages
            .iter()
            .any(|step| step.phase == Phase::Revoke)
    );
    let mut session = operation.result.unwrap();
    run(session.release()).result.unwrap();
    let requests = fixture.join();
    assert!(requests[3].headers.starts_with("GET "));
    assert!(requests[4].body.contains("<Enable>0</Enable>"));
}

#[test]
fn identity_change_during_confirmation_revokes_and_never_announces_alive() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:different", true),
        authorized(),
    ]);
    let operation = connect(&client(), &fixture);
    assert_eq!(
        operation.result.unwrap_err().code,
        PureKErrorCode::IdentityChanged
    );
    let stage = operation
        .stages
        .iter()
        .find(|step| step.phase == Phase::Confirm)
        .unwrap();
    assert_eq!(stage.facts.udn_same, Some(false));
    assert!(
        !operation
            .stages
            .iter()
            .any(|step| step.facts.alive == Some(true))
    );
    assert!(fixture.join()[3].body.contains("<Enable>0</Enable>"));
}

#[test]
fn registration_endpoint_and_service_changes_are_diagnostic_and_revoke_uses_original_interface() {
    let after = describe(
        "UUID:FIXTURE",
        &format!(
            "{}{}",
            service("ConnectionManager", "2", "/new-cm"),
            service("AVTransport", "3", "/new-av")
        ),
    );
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        Reply::raw(None, 200, &after),
        Reply::raw(None, 200, &after),
        authorized(),
    ]);
    let operation = connect(&client(), &fixture);
    let stage = operation
        .stages
        .iter()
        .find(|step| step.phase == Phase::Confirm)
        .unwrap();
    assert_eq!(stage.facts.registration_endpoint_changed, Some(true));
    let mut session = operation.result.unwrap();
    let health = run(session.poll_health(&CancellationToken::new()));
    assert_eq!(health.result.unwrap(), HealthState::Online);
    assert!(
        session
            .renderer()
            .unwrap()
            .description
            .av_transport
            .control_url
            .ends_with("/new-av")
    );
    run(session.release()).result.unwrap();
    assert!(
        fixture.join()[4]
            .headers
            .starts_with("POST /cm?opaque=room HTTP/1.1")
    );
}

#[test]
fn route_change_reregisters_once_and_cleans_each_exact_registered_ip() {
    if !crate::dlna::test_support::loopback_aliases(
        "route_change_reregisters_once_and_cleans_each_exact_registered_ip",
        &[Ipv4Addr::new(127, 0, 0, 2)],
    ) {
        return;
    }
    use std::sync::atomic::{AtomicUsize, Ordering};
    static ROUTES: AtomicUsize = AtomicUsize::new(0);
    ROUTES.store(0, Ordering::SeqCst);
    let mut client = client();
    client.route_lookup = |_| {
        Ok(if ROUTES.fetch_add(1, Ordering::SeqCst) == 0 {
            Ipv4Addr::LOCALHOST
        } else {
            Ipv4Addr::new(127, 0, 0, 2)
        })
    };
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        authorized(),
        authorized(),
        device("uuid:fixture", true),
        authorized(),
    ]);
    let operation = connect(&client, &fixture);
    assert!(
        operation
            .stages
            .iter()
            .any(|step| step.facts.route_changed == Some(true))
    );
    assert_eq!(
        operation
            .stages
            .iter()
            .filter(|step| step.phase == Phase::Register)
            .count(),
        2
    );
    let mut session = operation.result.unwrap();
    run(session.release()).result.unwrap();
    let requests = fixture.join();
    for (index, ip, enable) in [
        (1, "127.0.0.1", "1"),
        (3, "127.0.0.1", "0"),
        (4, "127.0.0.2", "1"),
        (6, "127.0.0.2", "0"),
    ] {
        assert!(
            requests[index]
                .body
                .contains(&format!("<DeviceIP>{ip}</DeviceIP>"))
        );
        assert!(
            requests[index]
                .body
                .contains(&format!("<Enable>{enable}</Enable>"))
        );
        assert_eq!(requests[index].peer.ip().to_string(), ip);
    }
}

#[test]
fn announce_is_best_effort_and_wire_uses_real_receiver_location_and_identities() {
    let receiver = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let mut client = client();
    client.notify_destination = receiver.local_addr().unwrap();
    let fixture = Fixture::start(vec![
        device("uuid:real-receiver", false),
        authorized(),
        device("uuid:real-receiver", true),
        authorized(),
    ]);
    let operation = connect(&client, &fixture);
    let announcement = operation
        .stages
        .iter()
        .find(|step| step.phase == Phase::Announcement)
        .unwrap();
    assert_eq!(announcement.facts.announcements_sent, 5);
    let mut buffer = [0; 4096];
    let mut nts = Vec::new();
    for _ in 0..5 {
        let (size, peer) = receiver.recv_from(&mut buffer).unwrap();
        let packet = std::str::from_utf8(&buffer[..size]).unwrap();
        assert!(packet.starts_with("NOTIFY * HTTP/1.1\r\n"));
        assert!(packet.contains(&format!(
            "LOCATION: http://{}/room/description.xml\r\n",
            fixture.address
        )));
        assert!(packet.contains("CACHE-CONTROL: max-age=60\r\n"));
        assert!(packet.contains("USN: uuid:real-receiver"));
        assert!(packet.contains("NTS: ssdp:alive\r\n"));
        assert!(!packet.contains("token+"));
        assert!(!packet.contains("secret-query"));
        assert_eq!(peer.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        nts.push(
            packet
                .lines()
                .find(|line| line.starts_with("NT:"))
                .unwrap()
                .to_owned(),
        );
    }
    assert!(nts.contains(&"NT: urn:schemas-upnp-org:service:AVTransport:1".into()));
    assert!(nts.contains(&"NT: upnp:rootdevice".into()));
    let mut session = operation.result.unwrap();
    run(session.release()).result.unwrap();
    for _ in 0..5 {
        let (size, _) = receiver.recv_from(&mut buffer).unwrap();
        let packet = std::str::from_utf8(&buffer[..size]).unwrap();
        assert!(packet.contains("NTS: ssdp:byebye"));
        assert!(!packet.contains("LOCATION:"));
    }
    fixture.join();

    let mut client = super::client();
    client.notify_destination = "[::1]:1900".parse().unwrap(); // IPv4 socket cannot send here.
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        authorized(),
    ]);
    let operation = connect(&client, &fixture);
    let stage = operation
        .stages
        .iter()
        .find(|step| step.phase == Phase::Announcement)
        .unwrap();
    assert!(stage.stage.result.is_err());
    assert_eq!(stage.stage.disposition, Disposition::Ignored);
    let mut session = operation.result.unwrap();
    assert!(session.renderer().is_ok());
    run(session.release()).result.unwrap();
    fixture.join();
}

#[test]
fn health_tolerates_transient_description_failures_and_only_releases_after_five() {
    let mut replies = vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        Reply::raw(None, 503, "busy"),
        device("uuid:fixture", true),
    ];
    replies.extend((0..5).map(|_| Reply::raw(None, 503, "busy")));
    replies.push(authorized());
    let fixture = Fixture::start(replies);
    let mut session = connect(&client(), &fixture).result.unwrap();
    assert_eq!(session.health_interval(), NORMAL_INTERVAL);
    assert_eq!(
        run(session.poll_health(&CancellationToken::new()))
            .result
            .unwrap(),
        HealthState::Suspect
    );
    assert!(session.is_registered());
    assert_eq!(session.health_interval(), RETRY_INTERVAL);
    assert_eq!(
        run(session.poll_health(&CancellationToken::new()))
            .result
            .unwrap(),
        HealthState::Online
    );
    assert_eq!(session.health_interval(), NORMAL_INTERVAL);
    use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
    let trace =
        SessionTrace::with_capacity(Platform::Windows, TargetKind::Purek, "1", "1", 1).unwrap();
    let connection = trace.begin_receiver_connection();
    let last_write = Instant::now() - Duration::from_secs(25);
    for attempt in 1..=5 {
        let operation =
            run(session
                .poll_health_with_delivery_time(&CancellationToken::new(), || Some(last_write)));
        trace.record_purek_operation(connection, &operation);
        assert_eq!(
            operation.result.unwrap(),
            if attempt == 5 {
                HealthState::Offline
            } else {
                HealthState::Suspect
            }
        );
        assert_eq!(
            operation
                .stages
                .iter()
                .find(|step| step.phase == Phase::Health)
                .unwrap()
                .facts
                .consecutive_failures,
            attempt
        );
        assert_eq!(session.is_registered(), attempt < 5);
    }
    trace.end_failure("cast_receiver_unreachable");
    let report = trace.report();
    let end = &report.diagnostics()["cast"]["previous_sessions"][0];
    assert_eq!(end["end_mechanism"], "health_offline");
    let chain = end["evidence"]["health_failures"].as_array().unwrap();
    assert_eq!(chain.len(), 5);
    for (i, read) in chain.iter().enumerate() {
        assert_eq!(read["consecutive_failures"], i + 1);
        assert_eq!(read["transport_error"], "http_status");
        assert_eq!(read["http_status"], 503);
        assert_eq!(read["description"]["body_bytes"], 4);
        assert!(read["elapsed_ms"].is_u64());
    }
    assert_eq!(chain[4]["offline"]["recent_delivery"], false);
    assert!(
        chain[4]["offline"]["since_last_delivery_ms"]
            .as_u64()
            .unwrap()
            >= 25_000
    );
    assert!(chain[4]["offline"]["since_first_failure_ms"].is_u64());
    assert!(report.text().contains("health_offline"));
    assert!(!report.text().contains("uuid:fixture"));
    assert_eq!(fixture.join().len(), 11);
}

#[test]
fn health_identity_change_releases_even_while_delivering_and_service_changes_do_not() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        device("uuid:fixture", false),
        device("uuid:another", true),
        authorized(),
    ]);
    let mut session = connect(&client(), &fixture).result.unwrap();
    session.record_delivery(1_000);
    assert_eq!(
        run(session.poll_health(&CancellationToken::new()))
            .result
            .unwrap(),
        HealthState::Online
    );
    assert!(session.is_registered());
    session.record_transport_poll(
        1,
        Some(dlna_policy::TransportState::Playing),
        Some(true),
        Instant::now(),
    );
    let sample = run(session.poll_health(&CancellationToken::new()));
    assert_eq!(sample.result, Ok(HealthState::IdentityChanged));
    use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
    let trace = SessionTrace::new(Platform::Windows, TargetKind::Purek, "1", "1").unwrap();
    trace.record_purek_operation(trace.begin_receiver_connection(), &sample);
    trace.end_failure("cast_purek_unavailable");
    let report = trace.report();
    let end = &report.diagnostics()["cast"]["previous_sessions"][0];
    assert_eq!(end["end_mechanism"], "health_identity_changed");
    assert!(
        end["evidence"]["health_failures"][0]["description"]["body_bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(!report.json().contains("uuid:another"));
    assert!(!session.is_registered());
    assert_eq!(fixture.join().len(), 6);
}

#[test]
fn advancing_receiver_vetoes_are_exported_through_offline_and_reconnect() {
    use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
    use dlna_policy::TransportState::{Playing, Stopped};
    let mut replies = vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
    ];
    replies.extend((0..7).map(|_| Reply::raw(None, 503, "busy")));
    replies.push(authorized());
    let fixture = Fixture::start(replies);
    let mut session = connect(&client(), &fixture).result.unwrap();
    let trace =
        || SessionTrace::with_capacity(Platform::Windows, TargetKind::Purek, "1", "1", 1).unwrap();
    let first = trace();
    let connection = first.begin_receiver_connection();
    let cancel = CancellationToken::new();
    for attempt in 1..=7 {
        let state = if attempt == 7 { Stopped } else { Playing };
        session.record_transport_poll(1, Some(state), Some(true), Instant::now());
        session.record_output_delivery(Some(1), 0);
        let op = run(session.poll_health(&cancel));
        assert_eq!(
            op.result,
            Ok(if attempt == 7 {
                HealthState::Offline
            } else {
                HealthState::Suspect
            })
        );
        assert_eq!(session.is_registered(), attempt < 7);
        first.record_purek_operation(connection, &op);
    }
    first.end_failure("cast_receiver_unreachable");
    let next = trace();
    next.inherit_history(
        &first,
        crate::dlna::diagnostics::TraceReplacement::Connection,
    );
    let report = next.report();
    let evidence = &report.diagnostics()["cast"]["previous_sessions"][0]["evidence"];
    let failures = evidence["health_failures"].as_array().unwrap();
    assert_eq!(failures.len(), 7);
    assert!(failures[3]["veto"].is_null());
    assert_eq!(failures[4]["veto"]["count"], 1);
    assert_eq!(failures[5]["veto"]["count"], 2);
    assert!(failures[6]["veto"].is_null());
    assert_eq!(
        evidence["last_health_veto"],
        serde_json::json!({"count":2, "reason":"playing_position_advanced"})
    );
    assert!(report.text().contains("playing_position_advanced"));
    fixture.join();
}

#[test]
fn fresh_delivery_extends_health_failure_tolerance_in_real_http_probes() {
    let mut replies = vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
    ];
    replies.extend((0..6).map(|_| Reply::raw(None, 503, "busy")));
    replies.push(authorized());
    let fixture = Fixture::start(replies);
    let mut session = connect(&client(), &fixture).result.unwrap();
    for total in 1..=6 {
        session.record_delivery(total);
        let operation = run(session.poll_health(&CancellationToken::new()));
        assert_eq!(operation.result.unwrap(), HealthState::Suspect);
        assert!(
            !operation
                .stages
                .iter()
                .any(|step| step.phase == Phase::Revoke)
        );
    }
    run(session.release()).result.unwrap();
    fixture.join();
}

#[test]
fn cancellation_after_register_request_reaches_receiver_attempts_independent_revoke() {
    let cancel = CancellationToken::new();
    let request_cancel = cancel.clone();
    let fixture = Fixture::start_with_request_hook(
        vec![
            device("uuid:fixture", false),
            authorized().delayed(Duration::from_millis(400)),
            authorized(),
        ],
        move |index, request| {
            if index == 1 {
                assert!(request.body.contains("<Enable>1</Enable>"));
                // Cancel while registration is awaiting its delayed reply,
                // regardless of how long the preceding description took.
                request_cancel.cancel();
            }
        },
    );
    let client = client();
    let raw = fixture_qr(&fixture);
    let operation = run(client.connect(&raw, AddressApproval::LanLiteralOnly, &cancel));
    assert_eq!(
        operation.result.unwrap_err().code,
        PureKErrorCode::Cancelled
    );
    assert!(
        operation
            .stages
            .iter()
            .any(|step| step.phase == Phase::Revoke && step.stage.result.is_ok())
    );
    assert!(fixture.join()[2].body.contains("<Enable>0</Enable>"));
}

#[test]
fn maintain_cancellation_attempts_revoke_and_cleanup_errors_are_only_diagnostic() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        authorization(500, &fault(606)),
    ]);
    let mut session = connect(&client(), &fixture).result.unwrap();
    let (_bytes, receiver) = tokio::sync::watch::channel(0);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut stages = Vec::new();
    assert_eq!(
        run(session.maintain(&cancel, receiver, |stage| stages.push(stage))),
        HealthState::Cancelled
    );
    let stage = stages
        .iter()
        .find(|step| step.phase == Phase::Revoke)
        .unwrap();
    assert!(stage.stage.result.is_err());
    assert_eq!(stage.stage.disposition, Disposition::Ignored);
    assert!(!session.is_registered());
    fixture.join();
}

#[test]
fn self_test_can_inspect_after_rejected_registration_without_registering_or_announcing() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorization(500, &fault(606)),
        authorized(),
        device("uuid:fixture", true),
    ]);
    let client = client();
    assert!(connect(&client, &fixture).result.is_err());
    let room = Room::parse_on(&fixture_qr(&fixture), NetworkPolicy::LoopbackFixture).unwrap();
    let operation = run(client.inspect(
        room,
        AddressApproval::LanLiteralOnly,
        &CancellationToken::new(),
    ));
    let mut session = operation.result.unwrap();
    assert!(session.renderer().is_ok());
    assert!(!session.is_registered());
    assert!(
        !operation
            .stages
            .iter()
            .any(|step| step.phase == Phase::Register || step.phase == Phase::Announcement)
    );
    assert!(run(session.release()).stages.is_empty());
    fixture.join();
}

#[test]
fn all_phase_records_and_debug_are_redacted_and_hashes_are_salted_per_attempt() {
    use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
    let fixture = Fixture::start(
        (0..2)
            .flat_map(|_| {
                [
                    device("uuid:room-secret-udn", false),
                    authorized(),
                    device("uuid:room-secret-udn", true),
                    device("uuid:room-secret-udn", true),
                    authorized(),
                ]
            })
            .collect(),
    );
    let mut keys = Vec::new();
    let mut exported = Vec::new();
    for _ in 0..2 {
        let operation = connect(&client(), &fixture);
        let trace = SessionTrace::new(Platform::Windows, TargetKind::Purek, "1", "1").unwrap();
        trace.record_purek_operation(trace.begin_connection(), &operation);
        let report = trace.report();
        let devices = report.diagnostics()["cast"]["devices"].as_array().unwrap();
        assert_eq!(devices.len(), 1);
        let device = &devices[0]["device"];
        exported.push((
            device["device_key"].as_str().unwrap().to_owned(),
            device["udn_hash"].as_str().unwrap().to_owned(),
        ));
        let text = format!("{operation:?}{}{}", report.json(), report.text());
        let mut stages = operation.stages;
        let mut session = operation.result.unwrap();
        keys.push(session.context.udn_hash.clone().unwrap());
        stages.extend(run(session.poll_health(&CancellationToken::new())).stages);
        stages.extend(run(session.release()).stages);
        let text = format!("{text}{stages:?}");
        for secret in [
            "token+a/b",
            "secret-query",
            "secret-place",
            "secret-bill",
            "secret-app",
            "Room Secret Label",
            "Secret Room Label",
            "127.0.0.1",
            "uuid:room-secret-udn",
            "wx.chunk.cn",
            "dolphinstar.cn",
            "http://",
        ] {
            assert!(!text.contains(secret), "leaked {secret}");
        }
        assert!(
            stages
                .iter()
                .all(|step| step.schema_version == 1 && step.stage.context.is_some())
        );
    }
    fixture.join();
    assert_ne!(keys[0], keys[1]);
    assert_eq!(exported[0], exported[1]);
}

#[test]
fn cancellation_during_route_renewal_never_starts_a_new_registration() {
    if !crate::dlna::test_support::loopback_aliases(
        "cancellation_during_route_renewal_never_starts_a_new_registration",
        &[Ipv4Addr::new(127, 0, 0, 2)],
    ) {
        return;
    }
    use std::sync::atomic::{AtomicUsize, Ordering};
    static ROUTES: AtomicUsize = AtomicUsize::new(0);
    ROUTES.store(0, Ordering::SeqCst);
    let mut client = client();
    client.route_lookup = |_| {
        Ok(if ROUTES.fetch_add(1, Ordering::SeqCst) == 0 {
            Ipv4Addr::LOCALHOST
        } else {
            Ipv4Addr::new(127, 0, 0, 2)
        })
    };
    let cancel = CancellationToken::new();
    let request_cancel = cancel.clone();
    let fixture = Fixture::start_with_request_hook(
        vec![
            device("uuid:fixture", false),
            authorized(),
            device("uuid:fixture", true),
            authorized().delayed(Duration::from_millis(500)),
            authorized(),
        ],
        move |index, request| {
            if index == 3 {
                assert!(request.body.contains("<Enable>0</Enable>"));
                // The old route's revoke must have reached the receiver before
                // cancellation can test that renewal never registers again.
                request_cancel.cancel();
            }
        },
    );
    let raw = fixture_qr(&fixture);
    let operation = run(client.connect(&raw, AddressApproval::LanLiteralOnly, &cancel));
    assert_eq!(
        operation.result.unwrap_err().code,
        PureKErrorCode::Cancelled
    );
    let requests = fixture.join();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.body.contains("<Enable>1</Enable>"))
            .count(),
        1
    );
    assert!(requests[4].body.contains("<DeviceIP>127.0.0.1</DeviceIP>"));
    assert!(requests[4].body.contains("<Enable>0</Enable>"));
}

#[test]
fn maintain_renews_due_announcement_for_thirty_seconds_without_immediate_health_probe() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        authorized(),
    ]);
    let mut session = connect(&client(), &fixture).result.unwrap();
    assert!(run(session.renew_announcement(&CancellationToken::new())).is_none());
    session.next_announcement = Instant::now();
    let (_, receiver) = tokio::sync::watch::channel(0);
    let cancel = CancellationToken::new();
    let mut stages = Vec::new();
    let state = run(async {
        tokio::join!(
            session.maintain(&cancel, receiver, |stage| stages.push(stage)),
            async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                cancel.cancel();
            }
        )
        .0
    });
    assert_eq!(state, HealthState::Cancelled);
    assert_eq!(
        stages
            .iter()
            .filter(|stage| stage.facts.alive == Some(true))
            .count(),
        1
    );
    assert!(stages.iter().any(|stage| stage.facts.alive == Some(false)));
    assert!(
        session
            .next_announcement
            .saturating_duration_since(Instant::now())
            > Duration::from_secs(28)
    );
    assert!(!stages.iter().any(|stage| stage.phase == Phase::Health));
    assert_eq!(fixture.join().len(), 4);
}

#[test]
fn cancelled_health_sample_records_the_phase_and_cleans_the_lease() {
    let fixture = Fixture::start(vec![
        device("uuid:fixture", false),
        authorized(),
        device("uuid:fixture", true),
        authorized(),
    ]);
    let mut session = connect(&client(), &fixture).result.unwrap();
    let cancel = CancellationToken::new();
    cancel.cancel();
    let operation = run(session.poll_health(&cancel));
    assert_eq!(operation.result.unwrap(), HealthState::Cancelled);
    assert!(
        operation
            .stages
            .iter()
            .any(|stage| stage.phase == Phase::Health
                && stage.error_code == Some(PureKErrorCode::Cancelled))
    );
    assert!(
        operation
            .stages
            .iter()
            .any(|stage| stage.phase == Phase::Revoke)
    );
    assert!(session.announcement_delay().is_none());
    assert!(!session.is_registered());
    assert_eq!(fixture.join().len(), 4);
}

#[test]
fn confirmation_exhausts_five_failures_before_releasing_and_initial_probe_failure_never_registers()
{
    let mut replies = vec![device("uuid:fixture", false), authorized()];
    replies.extend((0..5).map(|_| Reply::raw(None, 503, "busy")));
    replies.push(authorized());
    let fixture = Fixture::start(replies);
    let operation = connect(&client(), &fixture);
    assert_eq!(
        operation.result.unwrap_err().code,
        PureKErrorCode::Description
    );
    assert_eq!(
        operation
            .stages
            .iter()
            .filter(|stage| stage.phase == Phase::Confirm)
            .count(),
        5
    );
    assert_eq!(fixture.join().len(), 8);
    let fixture = Fixture::start(vec![Reply::raw(None, 503, "busy")]);
    let operation = connect(&client(), &fixture);
    assert_eq!(
        operation.result.unwrap_err().code,
        PureKErrorCode::Description
    );
    assert!(
        !operation
            .stages
            .iter()
            .any(|stage| stage.phase == Phase::Register || stage.phase == Phase::Revoke)
    );
    assert_eq!(fixture.join().len(), 1);
}

#[test]
fn ktv_gated_description_never_sends_credentials_to_the_home_pairing_endpoint() {
    for (content_type, body, code, cause) in [
        (
            "text/xml",
            "",
            PureKErrorCode::AuthorizationRequired,
            ErrorCode::AuthorizationRequired,
        ),
        (
            "text/html",
            "<html>Authorization required</html>",
            PureKErrorCode::AuthorizationRequired,
            ErrorCode::AuthorizationRequired,
        ),
        (
            "application/xml",
            "<root/>",
            PureKErrorCode::Description,
            ErrorCode::HttpStatus,
        ),
    ] {
        let fixture = Fixture::start(vec![Reply::verbatim(
            204,
            format!(
                "HTTP/1.1 204 No Content\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )]);
        let operation = connect(&client(), &fixture);
        let error = operation.result.unwrap_err();
        assert_eq!(
            (error.code, error.cause.code, error.cause.http_status),
            (code, cause, Some(204))
        );
        let stage = operation.stages.last().unwrap();
        assert_eq!(stage.phase, Phase::DescriptionBefore);
        assert_eq!(stage.error_code, Some(code));
        assert_eq!(stage.stage.http_status, Some(204));
        let facts = serde_json::json!(stage.stage.result.as_ref().unwrap_err().description);
        assert_eq!(facts["body_bytes"], 0);
        assert!(facts["xml_line"].is_null());
        let requests = fixture.join();
        assert_eq!(requests.len(), 1);
        assert!(
            requests[0]
                .headers
                .starts_with("GET /room/description.xml ")
        );
        assert!(requests[0].body.is_empty());
    }
}

#[test]
fn rejected_room_control_address_exports_response_and_endpoint_classes() {
    let body = describe(
        "uuid:private",
        &service("AVTransport", "1", "http://0.0.0.0:8123/private"),
    );
    let fixture = Fixture::start(vec![Reply::raw(None, 200, &body)]);
    let op = connect(&client(), &fixture);
    assert!(op.result.is_err());
    use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
    let trace = SessionTrace::new(Platform::Windows, TargetKind::Purek, "1", "1").unwrap();
    trace.record_purek_operation(trace.begin_connection(), &op);
    let report = trace.report();
    let stage = report.diagnostics()["cast"]["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["stage"] == "purek_description_before")
        .unwrap();
    let facts = &stage["description"];
    assert_eq!(facts["body_bytes"], body.len());
    assert_eq!(facts["control_address_class"], "unspecified");
    assert_eq!(facts["control_port_same"], false);
    for secret in ["0.0.0.0", "127.0.0.1", "/private", "uuid:private"] {
        assert!(!report.json().contains(secret));
        assert!(!report.text().contains(secret));
    }
    fixture.join();
}
