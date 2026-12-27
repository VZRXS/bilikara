// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Invented codes in the shapes of `docs/purek-protocol.md` and real requests
//! to a receiver on this machine.
use super::sample_codes::*;
use super::*;
use crate::dlna::test_support::{DPSPLAYER_UNPAIRED_204, Fixture, Reply, Request, fault, run};
use base64::{Engine, engine::general_purpose as base64_alphabets};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const UDN: &str = "uuid:room-fixture";

fn escape(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn parsed(raw: &str) -> Room {
    Room::parse(raw).unwrap()
}

fn refused(raw: &str) -> PureKErrorCode {
    let error = Room::parse(raw).unwrap_err();
    for secret in [TOKEN, NAME, "192.168", "dolphinstar"] {
        assert!(!format!("{error:?}").contains(secret));
    }
    error.code
}

#[test]
fn both_codes_are_read_escaped_and_unescaped() {
    let room = parsed(&home("192.168.31.7:49152"));
    assert_eq!((room.kind(), room.name()), (RoomKind::Home, NAME));
    assert_eq!(room.token, TOKEN);
    assert_eq!(
        room.description_url().as_str(),
        "http://192.168.31.7:49152/description.xml"
    );
    assert_eq!(
        *room.facts(),
        QrFacts {
            place_present: false,
            bill_present: false,
            token_present: true,
            token_bytes: 13,
            name_present: true,
            appid_present: false,
            address_class: AddressClass::Private,
            requires_address_confirmation: false,
        }
    );

    let plain = format!("{}&appid={APPID}", home("192.168.31.7:49152"));
    let escaped = format!(
        "http://conn.dolphinstar.cn/Remote?url={}&token={TOKEN}&name={}&appid={APPID}",
        escape("http://192.168.31.7:49152"),
        escape(NAME)
    );
    assert_eq!(parsed(&escaped).name(), NAME, "the same code at home");
    for inner in [plain, escaped] {
        for encoded in [
            base64_alphabets::STANDARD_NO_PAD.encode(&inner),
            base64_alphabets::STANDARD.encode(&inner),
            base64_alphabets::URL_SAFE_NO_PAD.encode(&inner),
            base64_alphabets::URL_SAFE.encode(&inner),
        ] {
            for value in [encoded.clone(), escape(&encoded)] {
                let raw = format!(
                    "http://wx.chunk.cn/projection/login?bill_id={BILL}&place_code={PLACE}&projection_url={value}"
                );
                let room = parsed(&raw);
                assert_eq!((room.kind(), room.name()), (RoomKind::Ktv, NAME));
                assert_eq!(room.token, TOKEN);
                assert_eq!(room.authorization_url(), raw);
                assert_eq!(
                    room.description_url().as_str(),
                    "http://192.168.31.7:49152/description.xml"
                );
                let facts = room.facts();
                assert!(facts.place_present && facts.bill_present && facts.appid_present);
            }
        }
    }
}

#[test]
fn both_base64_alphabets_really_differ_for_a_room_name() {
    // `>` and `?` at the right place need the two characters that differ.
    let inner = format!("{}?>>>???>>>", home("192.168.31.7:49152"));
    let standard = base64_alphabets::STANDARD_NO_PAD.encode(&inner);
    assert!(standard.contains(['+', '/']), "{standard}");
    let safe = base64_alphabets::URL_SAFE_NO_PAD.encode(&inner);
    for value in [standard, safe] {
        let raw = format!(
            "http://wx.chunk.cn/projection/login?place_code={PLACE}&projection_url={value}"
        );
        assert_eq!(parsed(&raw).name(), format!("{NAME}?>>>???>>>"));
    }
}

#[test]
fn a_room_without_a_name_is_called_the_same_in_every_language() {
    let inner =
        format!("http://conn.dolphinstar.cn/Remote?url=http://10.0.0.8:80&token={TOKEN}&name=");
    let room = parsed(&wrap(&inner));
    assert_eq!(room.name(), PLACE);
    assert!(!room.facts().name_present);
    assert_eq!(parsed(&inner).name(), "KTV");
    let long = home("10.0.0.8:80") + &"长".repeat(400);
    assert_eq!(parsed(&long).name().chars().count(), 100);
}

#[test]
fn a_token_is_handed_on_as_the_code_means_it() {
    // Escaped is what a query cannot hold; `+` is no space here.
    let raw = home("10.0.0.8:80").replace(TOKEN, "a+b%2Fc%3D%26%3C");
    for raw in [raw.clone(), wrap(&raw)] {
        assert_eq!(parsed(&raw).token, "a+b/c=&<");
    }
}

#[test]
fn anything_but_the_known_fields_is_refused() {
    let good = home("192.168.31.7:49152");
    let inner = |change: &dyn Fn(&str) -> String| change(&good);
    let changes: [&dyn Fn(&str) -> String; 13] = [
        &|s| format!("{s}&extra=1"),
        &|s| format!("{s}&token={TOKEN}"),
        &|s| format!("{s}&flag"),
        &|s| format!("{s}&"),
        &|s| s.replace(&format!("&token={TOKEN}"), ""),
        &|s| s.replace(TOKEN, ""),
        &|s| s.replace(TOKEN, "%00"),
        &|s| s.replace(TOKEN, "%ff"),
        &|s| format!("{s}#part"),
        &|s| s.replace("http://conn", "http://user@conn"),
        &|s| s.replace("http://192", "http://user:pass@192"),
        &|s| s.replace("49152&", "49152%23part&"),
        &|s| s.replace("/Remote", "/Other"),
    ];
    for change in changes {
        let changed = inner(change);
        assert_eq!(refused(&changed), PureKErrorCode::InvalidQr, "{changed}");
        assert_eq!(refused(&wrap(&changed)), PureKErrorCode::InvalidQr);
    }
    let good = venue("192.168.31.7:49152");
    for changed in [
        format!("{good}&token={TOKEN}"),
        format!("{good}&place_code={PLACE}"),
        format!("{good}#part"),
        format!("{good}\n"),
        format!("{good}*"),
        good.replace("wx.chunk.cn", "wx.chunk.cn.example.com"),
        good.replace("wx.chunk.cn", "user@wx.chunk.cn"),
        good.replace("http://wx", "ftp://wx"),
        good.replace(&format!("&place_code={PLACE}"), ""),
        good.split("&projection_url").next().unwrap().to_owned(),
        good.replace("bill_id=", &format!("bill_id={}", "0".repeat(32 * 1024))),
        wrap(&good),
        wrap("not a link"),
        "http://192.168.31.7:49152/description.xml".into(),
        String::new(),
    ] {
        assert_eq!(refused(&changed), PureKErrorCode::InvalidQr, "{changed}");
    }
}

#[test]
fn addresses_are_private_and_only_a_venue_may_name_a_host() {
    let class = |raw: String| parsed(&raw).facts().address_class;
    assert_eq!(class(venue("172.16.0.9:80")), AddressClass::Private);
    assert_eq!(class(venue("100.64.0.9:80")), AddressClass::Shared);
    assert_eq!(class(venue("169.254.3.9:80")), AddressClass::LinkLocal);
    let named = parsed(&venue("room.example:49152"));
    assert_eq!(named.facts().address_class, AddressClass::Hostname);
    assert!(named.facts().requires_address_confirmation);
    for address in ["8.8.8.8:80", "127.0.0.1:80", "0.0.0.0:80", "[fd00::1]:80"] {
        for raw in [home(address), venue(address)] {
            assert_eq!(refused(&raw), PureKErrorCode::AddressNotAllowed);
        }
    }
    for address in ["100.64.0.9:80", "169.254.3.9:80", "room.example:80"] {
        assert_eq!(refused(&home(address)), PureKErrorCode::AddressNotAllowed);
    }
    for address in ["192.168.31.7", "192.168.31.7:0", "192.168.31.7:"] {
        assert_eq!(refused(&home(address)), PureKErrorCode::InvalidQr);
    }
    assert_eq!(
        refused(&home("192.168.31.7:80").replace("url=http:", "url=https:")),
        PureKErrorCode::InvalidQr
    );
}

#[test]
fn only_a_home_code_takes_the_discovered_address() {
    let bare = format!("https://conn.dolphinstar.cn/Remote?token={TOKEN}");
    let location = "http://192.168.31.7:49152/upnp/room.xml?instance=2";
    let read = |raw: &str, found| Room::parse_with_discovery(raw, AddressScope::Lan, found);
    let room = read(&bare, Some(location)).unwrap();
    assert_eq!(room.description_url().as_str(), location);
    assert_eq!(
        read(&bare, None).unwrap_err().code,
        PureKErrorCode::InvalidQr
    );
    assert_eq!(
        read(&bare, Some("http://8.8.8.8/")).unwrap_err().code,
        PureKErrorCode::AddressNotAllowed
    );
    assert_eq!(
        read(&wrap(&bare), Some(location)).unwrap_err().code,
        PureKErrorCode::InvalidQr
    );
    // An address in the code wins.
    let own = home("192.168.31.9:49152");
    assert_eq!(
        read(&own, Some(location)).unwrap().description_url(),
        parsed(&own).description_url()
    );
}

#[test]
fn other_casting_apps_are_named_by_scheme_or_domain() {
    use qr::{CastQrVendor::*, cast_qr_vendor, is_official_qr};
    for (raw, vendor) in [
        ("lelink://pair", Some(Lebo)),
        ("HPPLAY:1234", Some(Lebo)),
        ("https://hpplay.cn/a", Some(Lebo)),
        ("https://TV.hpplay.com.cn/a", Some(Lebo)),
        ("youzi:1", Some(Youzi)),
        ("youzicast://pair", Some(Youzi)),
        ("http://qr.youzicast.com", Some(Youzi)),
        ("dangbei:1", Some(Dangbei)),
        ("https://a.b.dangbei.com/x", Some(Dangbei)),
        ("https://nothpplay.cn/a", None),
        ("https://hpplay.cn.example.com/a", None),
        ("https://hpplay.cn@example.com/a", None),
        ("https://example.com/?u=hpplay.cn", None),
        ("plain text", None),
    ] {
        assert_eq!(cast_qr_vendor(raw), vendor, "{raw}");
        let code = Room::parse(raw).unwrap_err().code;
        assert_eq!(
            code,
            vendor.map_or(PureKErrorCode::InvalidQr, PureKErrorCode::ThirdPartyQr)
        );
    }
    for raw in [home("10.0.0.8:80"), venue("10.0.0.8:80")] {
        assert!(is_official_qr(&raw));
        assert_eq!(cast_qr_vendor(&raw), None);
    }
    for raw in [
        "http://wx.chunk.cn.example.com/projection/login",
        "http://192.168.1.8/description.xml",
        "conn",
    ] {
        assert!(!is_official_qr(raw));
    }
}

#[test]
fn a_retry_key_tells_codes_apart_and_depends_on_the_salt() {
    let (one, two) = (parsed(&venue("10.0.0.8:80")), parsed(&venue("10.0.0.9:80")));
    assert_eq!(one.retry_key(&[1; 32]), one.clone().retry_key(&[1; 32]));
    assert_ne!(one.retry_key(&[1; 32]), one.retry_key(&[2; 32]));
    assert_ne!(one.retry_key(&[1; 32]), two.retry_key(&[1; 32]));
}

// ---- Receivers ----

fn described(udn: &str, services: &str) -> Reply {
    Reply::raw(
        None,
        200,
        format!(
            "<root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>{NAME}</friendlyName><UDN>{udn}</UDN><serviceList>{services}</serviceList></device></root>"
        ),
    )
}

fn service(kind: &str, control: &str) -> String {
    format!(
        "<service><serviceType>urn:schemas-upnp-org:service:{kind}</serviceType><controlURL>{control}</controlURL></service>"
    )
}

fn services() -> String {
    service("AVTransport:1", "/av") + &service("ConnectionManager:1", "/cm")
}

fn receiver() -> Reply {
    described(UDN, &services())
}

fn answered(fields: &str) -> Reply {
    Reply::raw(
        Some(SoapAction::SetDeviceAuthorization),
        200,
        format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:SetDeviceAuthorizationResponse xmlns:u=\"urn:schemas-upnp-org:service:ConnectionManager:1\">{fields}</u:SetDeviceAuthorizationResponse></s:Body></s:Envelope>"
        ),
    )
}

fn admitted() -> Reply {
    answered(&format!("<Uuid>{UDN}</Uuid>"))
}

fn registration(status: u16, body: impl Into<String>) -> Reply {
    Reply::raw(Some(SoapAction::SetDeviceAuthorization), status, body)
}

fn closed_door() -> Reply {
    Reply::verbatim(204, DPSPLAYER_UNPAIRED_204)
}

fn phases<T>(operation: &PureKOperation<T>) -> Vec<&'static str> {
    let name = |stage: &PhaseResult| stage.phase.as_str().strip_prefix("purek_").unwrap();
    operation.stages.iter().map(name).collect()
}

fn step<T>(operation: &PureKOperation<T>, phase: Phase) -> &PhaseResult {
    let mut found = operation.stages.iter().filter(|stage| stage.phase == phase);
    let stage = found.next().unwrap();
    assert!(found.next().is_none(), "{phase:?} is reported once");
    stage
}

fn enables(requests: &[Request]) -> Vec<bool> {
    requests
        .iter()
        .filter(|request| request.headers.starts_with("POST "))
        .map(|request| request.body.contains("<Enable>1</Enable>"))
        .collect()
}

/// Nothing in a report may lead back to the room.
fn assert_private<T: std::fmt::Debug>(operation: &PureKOperation<T>, fixture: &Fixture) {
    let text = format!("{operation:?}");
    let port = format!(":{}", fixture.address.port());
    for secret in [
        TOKEN,
        NAME,
        APPID,
        BILL,
        UDN,
        "127.0.0.1",
        port.as_str(),
        "dolphinstar",
        "chunk.cn",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[test]
fn a_venue_is_read_first_and_registers_with_the_exact_request() {
    let fixture = Fixture::start(vec![
        receiver(),
        admitted(),
        described(
            "UUID:Room-Fixture",
            &(services() + &service("RenderingControl:2", "/rc")),
        ),
        admitted(),
    ]);
    let address = fixture.address;
    run(async {
        let connected = diagnostic_fixture::connect(&venue(&address.to_string())).await;
        assert_private(&connected, &fixture);
        assert_eq!(
            phases(&connected),
            [
                "parse",
                "resolve",
                "route",
                "description_before",
                "register",
                "confirm"
            ]
        );
        assert!(connected.stages.iter().all(|stage| {
            stage.stage.result.is_ok() && stage.error_code.is_none() && stage.schema_version == 1
        }));
        let route = &step(&connected, Phase::Route).facts;
        assert_eq!(route.local_address_class, Some(AddressClass::LoopbackOnly));
        assert_eq!(route.same_subnet_24, Some(true));
        assert!(!step(&connected, Phase::Register).facts.unconfirmed_response);
        let after = &step(&connected, Phase::Confirm).facts;
        assert_eq!(after.udn_same, Some(true), "case is no other receiver");
        assert_eq!(after.services_changed_after_auth, Some(true));
        assert_eq!(after.registration_endpoint_changed, Some(false));
        assert_eq!(after.services.as_ref().unwrap().advertised, 3);

        let mut session = connected.result.unwrap();
        assert!(session.is_registered());
        let renderer = session.renderer().unwrap();
        assert_eq!(renderer.local_address, Ipv4Addr::LOCALHOST);
        assert_eq!(renderer.description.name, NAME);
        assert_eq!(renderer.context, *session.context());
        session.control_client().unwrap();

        let released = session.release().await;
        assert_private(&released, &fixture);
        assert_eq!(phases(&released), ["revoke"]);
        released.result.unwrap();
        assert!(!session.is_registered());
        let again = session.release().await;
        assert!(again.result.is_ok() && again.stages.is_empty());
    });
    let requests = fixture.join();
    let line = |request: &Request| request.headers.lines().next().unwrap().to_owned();
    assert_eq!(line(&requests[0]), "GET /description.xml HTTP/1.1");
    assert_eq!(line(&requests[2]), line(&requests[0]));
    for (request, enable) in [(&requests[1], 1), (&requests[3], 0)] {
        assert_eq!(
            line(request),
            "POST /_urn:schemas-upnp-org:service:ConnectionManager_control HTTP/1.1"
        );
        assert_eq!(
            request.header("content-type"),
            Some("text/xml; charset=\"utf-8\"")
        );
        assert_eq!(
            request.header("soapaction"),
            Some("\"urn:schemas-upnp-org:service:ConnectionManager:1#SetDeviceAuthorization\"")
        );
        assert_eq!(
            request.body,
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:SetDeviceAuthorization xmlns:u=\"urn:schemas-upnp-org:service:ConnectionManager:1\"><DeviceIP>127.0.0.1</DeviceIP><Token>{TOKEN}</Token><Enable>{enable}</Enable></u:SetDeviceAuthorization></s:Body></s:Envelope>"
            )
        );
    }
}

#[test]
fn a_path_in_the_code_comes_before_every_request() {
    for (at_home, path) in [(false, "/room"), (false, "/room/"), (true, "/a%20b/c")] {
        let mut replies = vec![admitted(), receiver(), admitted()];
        if !at_home {
            replies.insert(0, receiver());
        }
        let fixture = Fixture::start(replies);
        run(async {
            let address = format!("{}{path}", fixture.address);
            let raw = if at_home {
                home(&address)
            } else {
                venue(&address)
            };
            let connected = diagnostic_fixture::connect(&raw).await;
            connected.result.unwrap().release().await.result.unwrap();
        });
        let below = path.trim_end_matches('/');
        for request in fixture.join() {
            let line = request.headers.lines().next().unwrap();
            let expected = if line.starts_with("GET ") {
                format!("GET {below}/description.xml HTTP/1.1")
            } else {
                format!(
                    "POST {below}/_urn:schemas-upnp-org:service:ConnectionManager_control HTTP/1.1"
                )
            };
            assert_eq!(line, expected);
        }
    }
}

#[test]
fn a_venue_that_has_not_admitted_the_phone_gets_no_token() {
    for reply in [closed_door(), Reply::raw(None, 204, "")] {
        let fixture = Fixture::start(vec![reply]);
        run(async {
            let failed = diagnostic_fixture::connect(&venue(&fixture.address.to_string())).await;
            assert_private(&failed, &fixture);
            assert_eq!(
                phases(&failed),
                ["parse", "resolve", "route", "description_before"]
            );
            let error = failed.result.unwrap_err();
            assert_eq!(error.code, PureKErrorCode::AuthorizationRequired);
            assert_eq!(error.cause.http_status, Some(204));
        });
        let requests = fixture.join();
        assert_eq!(requests.len(), 1);
        assert!(!requests[0].headers.contains(TOKEN));
    }
}

#[test]
fn a_venue_that_cannot_be_read_gets_no_token_either() {
    for (reply, code) in [
        (Reply::raw(None, 503, ""), PureKErrorCode::Http),
        (
            Reply::raw(None, 200, "<html/>"),
            PureKErrorCode::Description,
        ),
        (Reply::raw(None, 200, ""), PureKErrorCode::Description),
    ] {
        let fixture = Fixture::start(vec![reply]);
        run(async {
            let failed = diagnostic_fixture::connect(&venue(&fixture.address.to_string())).await;
            let stage = failed.stages.last().unwrap();
            assert_eq!(stage.phase, Phase::DescriptionBefore);
            assert_eq!(stage.error_code, Some(code));
            assert_eq!(failed.result.unwrap_err().code, code);
        });
        assert_eq!(fixture.join().len(), 1);
    }
}

#[test]
fn a_home_code_registers_before_anything_is_read() {
    // The answer names another Uuid than the description: noted, not refused.
    for (uuid, same) in [(UDN, true), ("uuid:something-else", false)] {
        let fixture = Fixture::start(vec![
            answered(&format!("<Uuid>{uuid}</Uuid>")),
            receiver(),
            admitted(),
        ]);
        run(async {
            let connected = diagnostic_fixture::connect(&home(&fixture.address.to_string())).await;
            assert_private(&connected, &fixture);
            assert_eq!(
                phases(&connected),
                ["parse", "resolve", "route", "register", "confirm"]
            );
            let facts = &step(&connected, Phase::Confirm).facts;
            assert_eq!(facts.udn_same, Some(same));
            assert_eq!(facts.services_changed_after_auth, None);
            connected.result.unwrap().release().await.result.unwrap();
        });
        let requests = fixture.join();
        assert!(requests[0].headers.starts_with("POST /_urn:"));
        assert!(requests[1].headers.starts_with("GET /description.xml "));
        assert_eq!(enables(&requests), [true, false]);
    }
}

/// A 200 whose body ends before its declared length.
fn cut_off() -> Reply {
    Reply::verbatim(
        200,
        "HTTP/1.1 200 OK\r\nContent-Length: 99\r\nConnection: close\r\n\r\ncut",
    )
}

#[test]
fn a_home_receiver_has_to_answer_with_its_uuid() {
    for (reply, code) in [
        (answered(""), PureKErrorCode::AuthorizationRejected),
        (registration(200, ""), PureKErrorCode::AuthorizationRejected),
        (
            registration(200, "ok"),
            PureKErrorCode::AuthorizationRejected,
        ),
        (cut_off(), PureKErrorCode::Http),
    ] {
        let fixture = Fixture::start(vec![reply, answered("")]);
        run(async {
            let failed = diagnostic_fixture::connect(&home(&fixture.address.to_string())).await;
            assert_eq!(
                phases(&failed),
                ["parse", "resolve", "route", "register", "revoke"]
            );
            assert_eq!(failed.result.unwrap_err().code, code);
        });
        assert_eq!(enables(&fixture.join()), [true, false]);
    }
}

#[test]
fn a_fault_is_a_refusal_with_any_status() {
    for (status, at_home) in [(500, false), (200, false), (500, true), (200, true)] {
        // At home a fault leaves nothing to withdraw.
        let fixture = Fixture::start(if at_home {
            vec![registration(status, fault(801))]
        } else {
            vec![receiver(), registration(status, fault(801)), admitted()]
        });
        run(async {
            let address = fixture.address.to_string();
            let raw = if at_home {
                home(&address)
            } else {
                venue(&address)
            };
            let failed = diagnostic_fixture::connect(&raw).await;
            assert_private(&failed, &fixture);
            let refused = step(&failed, Phase::Register);
            assert_eq!(
                refused.error_code,
                Some(PureKErrorCode::AuthorizationRejected)
            );
            assert_eq!(refused.stage.http_status, Some(status));
            assert_eq!(phases(&failed).contains(&"revoke"), !at_home);
            let error = failed.result.unwrap_err();
            assert_eq!(error.code, PureKErrorCode::AuthorizationRejected);
            assert_eq!(error.cause.upnp_code, Some(801));
        });
        let expected: &[bool] = if at_home { &[true] } else { &[true, false] };
        assert_eq!(enables(&fixture.join()), expected);
    }
}

#[test]
fn an_odd_200_from_a_venue_leaves_the_decision_to_the_description() {
    for reply in [
        registration(200, ""),
        registration(200, "<html/>"),
        answered(""),
        cut_off(),
    ] {
        for admitted_after in [true, false] {
            let after = if admitted_after {
                receiver()
            } else {
                closed_door()
            };
            let fixture = Fixture::start(vec![
                receiver(),
                reply.clone(),
                after,
                registration(200, ""),
            ]);
            run(async {
                let answer =
                    diagnostic_fixture::connect(&venue(&fixture.address.to_string())).await;
                let register = step(&answer, Phase::Register);
                assert!(register.facts.unconfirmed_response);
                assert!(register.stage.result.is_ok());
                match answer.result {
                    Ok(mut session) => {
                        assert!(admitted_after && session.is_registered());
                        let released = session.release().await;
                        assert!(step(&released, Phase::Revoke).facts.unconfirmed_response);
                        released.result.unwrap();
                    }
                    Err(error) => {
                        assert!(!admitted_after);
                        assert_eq!(error.code, PureKErrorCode::AuthorizationRequired);
                    }
                }
            });
            assert_eq!(enables(&fixture.join()), [true, false]);
        }
    }
}

#[test]
fn other_answers_to_the_registration_are_transport_errors() {
    for (status, code) in [
        (404, PureKErrorCode::MissingRegistrationService),
        (500, PureKErrorCode::Http),
        (204, PureKErrorCode::Http),
    ] {
        let reply = Reply::verbatim(
            status,
            format!("HTTP/1.1 {status} Fixture\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"),
        );
        let fixture = Fixture::start(vec![receiver(), reply, admitted()]);
        run(async {
            let failed = diagnostic_fixture::connect(&venue(&fixture.address.to_string())).await;
            let error = failed.result.unwrap_err();
            assert_eq!(error.code, code);
            assert_eq!(error.cause.http_status, Some(status));
        });
        assert_eq!(enables(&fixture.join()), [true, false]);
    }
}

#[test]
fn another_receiver_after_the_registration_is_not_connected() {
    let fixture = Fixture::start(vec![
        receiver(),
        admitted(),
        described("uuid:someone-else", &services()),
        admitted(),
    ]);
    run(async {
        let failed = diagnostic_fixture::connect(&venue(&fixture.address.to_string())).await;
        assert!(!format!("{failed:?}").contains("someone-else"));
        let confirm = step(&failed, Phase::Confirm);
        assert_eq!(confirm.facts.udn_same, Some(false));
        assert_eq!(confirm.error_code, Some(PureKErrorCode::IdentityChanged));
        assert_eq!(
            failed.result.unwrap_err().code,
            PureKErrorCode::IdentityChanged
        );
    });
    assert_eq!(enables(&fixture.join()), [true, false]);
}

#[test]
fn a_receiver_without_av_transport_is_connected_but_plays_nothing() {
    let only = service("ConnectionManager:1", "/cm") + &service("Secret-Vendor:7", "/x");
    let fixture = Fixture::start(vec![
        described(UDN, &only),
        admitted(),
        described(UDN, &only),
        admitted(),
    ]);
    run(async {
        let connected = diagnostic_fixture::connect(&venue(&fixture.address.to_string())).await;
        assert!(!format!("{connected:?}").contains("Secret-Vendor"));
        let summary = step(&connected, Phase::Confirm).facts.services.clone();
        let summary = summary.unwrap();
        assert_eq!((summary.advertised, summary.truncated), (2, false));
        assert_eq!(summary.entries[0].kind, ServiceKind::ConnectionManager);
        assert_eq!(summary.entries[1].version, 7);
        let mut session = connected.result.unwrap();
        assert!(session.is_registered());
        let error = session.renderer().unwrap_err();
        assert_eq!(error.code, PureKErrorCode::Description);
        assert_eq!(
            error.cause.code,
            ErrorCode::Policy(PolicyError::MissingAvTransport)
        );
        assert!(session.control_client().is_err());
        session.release().await.result.unwrap();
    });
    fixture.join();
}

#[test]
fn inspecting_reads_the_receiver_and_sends_nothing_else() {
    for raw in [home, venue] {
        let fixture = Fixture::start(vec![receiver()]);
        run(async {
            let room = diagnostic_fixture::parse(&raw(&fixture.address.to_string())).unwrap();
            let seen = diagnostic_fixture::client()
                .inspect(room, AddressApproval::default(), &CancellationToken::new())
                .await;
            assert_eq!(
                phases(&seen),
                ["parse", "resolve", "route", "description_before"]
            );
            let mut session = seen.result.unwrap();
            assert!(!session.is_registered());
            session.renderer().unwrap();
            assert!(session.release().await.stages.is_empty());
        });
        assert_eq!(fixture.join().len(), 1);
    }
}

#[test]
fn a_refused_code_still_reports_its_step() {
    run(async {
        let failed = diagnostic_fixture::connect("http://example.com/").await;
        assert_eq!(phases(&failed), ["parse"]);
        assert_eq!(failed.stages[0].error_code, Some(PureKErrorCode::InvalidQr));
        assert_eq!(failed.result.unwrap_err().code, PureKErrorCode::InvalidQr);
    });
}

#[test]
fn cancelling_ends_every_step_and_withdraws_only_what_was_sent() {
    // The reply that is held back, and the requests the receiver then saw.
    for (held, sent) in [(0, 1), (1, 3), (2, 4)] {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let mut replies = vec![receiver(), admitted(), receiver()];
        replies.truncate(held + 1);
        replies[held] = replies[held].clone().delayed(Duration::from_secs(2));
        if held > 0 {
            replies.push(admitted());
        }
        let fixture = Fixture::start_with_request_hook(replies, move |index, _| {
            if index == held {
                stop.cancel();
            }
        });
        run(async {
            let raw = venue(&fixture.address.to_string());
            let client = diagnostic_fixture::client();
            let since = Instant::now();
            let failed = client
                .connect(&raw, AddressApproval::default(), &cancel)
                .await;
            assert!(since.elapsed() < Duration::from_millis(1800));
            assert_eq!(
                failed.stages.last().unwrap().phase == Phase::Revoke,
                held > 0
            );
            assert_eq!(failed.result.unwrap_err().code, PureKErrorCode::Cancelled);
        });
        let requests = fixture.join();
        assert_eq!(requests.len(), sent);
        assert_eq!(
            enables(&requests),
            if held > 0 { vec![true, false] } else { vec![] }
        );
    }
    // Cancelled before it began: no request at all.
    let fixture = Fixture::start(vec![]);
    run(async {
        let cancel = CancellationToken::new();
        cancel.cancel();
        for raw in [home, venue] {
            let failed = diagnostic_fixture::client()
                .connect(
                    &raw(&fixture.address.to_string()),
                    AddressApproval::default(),
                    &cancel,
                )
                .await;
            assert_eq!(failed.result.unwrap_err().code, PureKErrorCode::Cancelled);
        }
    });
    fixture.join();
}

#[test]
fn a_release_is_bounded_and_not_repeated() {
    // The receiver holds the answer longer than the release may wait.
    let fixture = Fixture::start(vec![
        receiver(),
        admitted(),
        receiver(),
        admitted().delayed(Duration::from_secs(5)),
    ]);
    run(async {
        let mut client = diagnostic_fixture::client();
        client.timeout = HTTP_TIMEOUT;
        let raw = venue(&fixture.address.to_string());
        let connected = client
            .connect(&raw, AddressApproval::default(), &CancellationToken::new())
            .await;
        let mut session = connected.result.unwrap();
        let since = Instant::now();
        let released = session.release().await;
        let waited = since.elapsed();
        assert!(waited >= Duration::from_millis(1900) && waited < Duration::from_millis(3500));
        assert_eq!(released.result.unwrap_err().cause.code, ErrorCode::Timeout);
        assert!(!session.is_registered());
        assert!(session.release().await.stages.is_empty());
    });
    assert_eq!(enables(&fixture.join()), [true, false]);
}

#[test]
fn a_host_name_needs_approval_and_only_allowed_addresses() {
    static LOOKUPS: AtomicUsize = AtomicUsize::new(0);
    fn found(name: &str, _: u16) -> std::io::Result<Vec<IpAddr>> {
        LOOKUPS.fetch_add(1, Ordering::SeqCst);
        match name {
            "one.example" => Ok(vec![Ipv4Addr::LOCALHOST.into()]),
            "mixed.example" => Ok(vec![
                Ipv4Addr::LOCALHOST.into(),
                Ipv4Addr::new(8, 8, 8, 8).into(),
            ]),
            "v6.example" => Ok(vec!["::1".parse().unwrap()]),
            "none.example" => Ok(vec![]),
            _ => Err(std::io::ErrorKind::NotFound.into()),
        }
    }
    let fixture = Fixture::start(vec![receiver(), admitted(), receiver(), admitted()]);
    let port = fixture.address.port();
    run(async {
        let mut client = diagnostic_fixture::client();
        client.resolve = found;
        let connect = async |name: &str, approval| {
            client
                .connect(
                    &venue(&format!("{name}:{port}")),
                    approval,
                    &CancellationToken::new(),
                )
                .await
        };
        let asked = connect("one.example", AddressApproval::LanLiteralOnly).await;
        assert_eq!(phases(&asked), ["parse", "resolve"]);
        assert_eq!(
            asked.result.unwrap_err().code,
            PureKErrorCode::AddressConfirmationRequired
        );
        assert_eq!(LOOKUPS.load(Ordering::SeqCst), 0, "not even looked up");
        for (name, code) in [
            ("mixed.example", PureKErrorCode::AddressNotAllowed),
            ("v6.example", PureKErrorCode::AddressNotAllowed),
            ("none.example", PureKErrorCode::Resolve),
            ("unknown.example", PureKErrorCode::Resolve),
        ] {
            let failed = connect(name, AddressApproval::ConfirmHostname).await;
            assert_eq!(phases(&failed), ["parse", "resolve"]);
            assert!(!format!("{failed:?}").contains("example"));
            assert_eq!(failed.result.unwrap_err().code, code, "{name}");
        }
        LOOKUPS.store(0, Ordering::SeqCst);
        let mut session = connect("one.example", AddressApproval::ConfirmHostname)
            .await
            .result
            .unwrap();
        session.release().await.result.unwrap();
        assert_eq!(LOOKUPS.load(Ordering::SeqCst), 1, "never asked again");
    });
    for request in fixture.join() {
        assert_eq!(
            request.header("host"),
            Some(format!("127.0.0.1:{port}").as_str())
        );
    }
}

#[test]
fn a_retained_room_is_only_read() {
    static ROUTE: AtomicU32 = AtomicU32::new(0);
    let changed = service("AVTransport:1", "/moved") + &service("ConnectionManager:1", "/cm");
    let fixture = Fixture::start(vec![
        receiver(),
        admitted(),
        receiver(),
        receiver(),
        closed_door(),
        described("uuid:someone-else", &services()),
        described(UDN, &changed),
        Reply::raw(None, 503, ""),
        admitted(),
    ]);
    ROUTE.store(Ipv4Addr::LOCALHOST.into(), Ordering::SeqCst);
    run(async {
        let mut client = diagnostic_fixture::client();
        client.interfaces = Some(vec![Ipv4Addr::LOCALHOST, Ipv4Addr::new(127, 0, 0, 2)]);
        client.route = |_| Ok(ROUTE.load(Ordering::SeqCst).into());
        let never = CancellationToken::new();
        let raw = venue(&fixture.address.to_string());
        let mut session = client
            .connect(&raw, AddressApproval::default(), &never)
            .await
            .result
            .unwrap();
        session.check_retained(&never).await.unwrap();
        for code in [
            PureKErrorCode::AuthorizationRequired,
            PureKErrorCode::IdentityChanged,
            PureKErrorCode::IdentityChanged,
            PureKErrorCode::Http,
        ] {
            assert_eq!(session.check_retained(&never).await, Err(code));
        }
        // Another way there, or none: nothing is sent.
        ROUTE.store(Ipv4Addr::new(127, 0, 0, 2).into(), Ordering::SeqCst);
        assert_eq!(
            session.check_retained(&never).await,
            Err(PureKErrorCode::RouteChanged)
        );
        session.client.interfaces = Some(vec![]);
        assert_eq!(
            session.check_retained(&never).await,
            Err(PureKErrorCode::Route)
        );
        assert!(session.is_registered(), "a check changes nothing");
        session.release().await.result.unwrap();
    });
    assert_eq!(enables(&fixture.join()), [true, false]);
}

#[test]
fn debug_output_shows_no_address_name_or_token() {
    let fixture = Fixture::start(vec![admitted(), receiver(), admitted()]);
    run(async {
        let address = fixture.address.to_string();
        let raw = home(&address);
        let room = diagnostic_fixture::parse(&raw).unwrap();
        let connected = diagnostic_fixture::connect(&raw).await;
        let mut session = connected.result.unwrap();
        let text = format!("{room:?} {:?} {session:?}", room.facts());
        for secret in [TOKEN, NAME, UDN, "127.0.0.1", "dolphinstar"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert!(text.contains("Home") && text.contains("registered: true"));
        // Two connections to one receiver share no key outside the report.
        let first = session.context().clone();
        session.release().await.result.unwrap();
        let plain = DeviceContext::new(DiscoverySource::Manual, "", UDN, "");
        assert_ne!(first.device_key, plain.device_key);
        assert_ne!(first.udn_hash, plain.udn_hash);
        assert!(first.udn_hash.is_some());
    });
    fixture.join();
}

#[test]
fn a_missing_way_to_the_receiver_is_a_route_error() {
    run(async {
        let mut client = diagnostic_fixture::client();
        client.interfaces = Some(vec![]);
        let failed = client
            .connect(
                &home("127.0.0.1:9"),
                AddressApproval::default(),
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(phases(&failed), ["parse", "resolve", "route"]);
        assert_eq!(failed.result.unwrap_err().code, PureKErrorCode::Route);
    });
}
