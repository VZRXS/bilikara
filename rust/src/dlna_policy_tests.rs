// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

fn parse(source: &str) -> Result<RendererDescription, PolicyError> {
    read_description(
        source,
        "http://192.168.1.12/device.xml",
        "",
        "",
        AddressScope::Lan,
    )
}

fn description(control: &str) -> String {
    format!(
        "<root><device><deviceType>{RENDERER_DEVICE}</deviceType><friendlyName>电视 &amp; 音响</friendlyName><UDN>uuid:living-room</UDN><serviceList><service><serviceType>{AV_TRANSPORT}1</serviceType><controlURL>{control}</controlURL></service></serviceList></device></root>"
    )
}

#[test]
fn deeply_nested_xml_is_rejected_on_a_two_mib_stack_at_every_entry() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let source = format!("<root>{}{}</root>", "<a>".repeat(5000), "</a>".repeat(5000));
            assert!(source.len() < MAX_DESCRIPTION_BYTES);
            assert!(source.len() < MAX_SOAP_BYTES);
            assert_eq!(parse(&source), Err(PolicyError::TooDeep));
            assert_eq!(
                validate_soap_response(&source, SoapAction::Play),
                Err(PolicyError::TooDeep)
            );
            assert_eq!(parse_sink_protocol_info(&source), Err(PolicyError::TooDeep));
            assert_eq!(transport_state(&source), Err(PolicyError::TooDeep));
            assert_eq!(parse_position_info(&source), Err(PolicyError::TooDeep));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn xml_depth_preflight_handles_limits_quotes_comments_cdata_and_unicode_names() {
    let nested = |count: usize| format!("{}{}", "<a>".repeat(count), "</a>".repeat(count));
    assert!(bounded_xml(&nested(64), MAX_DESCRIPTION_BYTES).is_ok());
    assert_eq!(
        bounded_xml(&nested(65), MAX_DESCRIPTION_BYTES).unwrap_err(),
        PolicyError::TooDeep
    );
    let unicode = format!("{}{}", "<设备 x='/>'>".repeat(5000), "</设备>".repeat(5000));
    assert_eq!(
        bounded_xml(&unicode, MAX_DESCRIPTION_BYTES).unwrap_err(),
        PolicyError::TooDeep
    );
    let disguise = format!(
        "<a>{}{}{}{}</a>",
        "<!-- </a> -->".repeat(80),
        "<![CDATA[</a><a/>]]>".repeat(80),
        "<a quote='/>'>".repeat(64),
        "</a>".repeat(64)
    );
    assert_eq!(
        bounded_xml(&disguise, MAX_DESCRIPTION_BYTES).unwrap_err(),
        PolicyError::TooDeep
    );
    let harmless = format!(
        "<root value=\"/>\">{}{}<empty /></root>",
        "<!-- <fake> -->".repeat(100),
        "<![CDATA[<fake>]]>".repeat(100)
    );
    assert!(bounded_xml(&harmless, MAX_DESCRIPTION_BYTES).is_ok());
    for source in [
        "<a x='unterminated",
        "<!-- missing end",
        "<![CDATA[broken",
        "<?broken",
        "</a>",
    ] {
        assert_eq!(
            bounded_xml(source, MAX_DESCRIPTION_BYTES).unwrap_err(),
            PolicyError::InvalidXml
        );
    }
}

#[test]
fn track_uri_distinguishes_opaque_urls_and_missing_receiver_data() {
    let published = "http://receiver.test/a?x=1&y=2";
    for (field, expected) in [
        ("", TrackRelation::Unknown),
        ("<TrackURI/>", TrackRelation::Unknown),
        (
            "<TrackURI>NOT_IMPLEMENTED</TrackURI>",
            TrackRelation::Unknown,
        ),
        (
            "<TrackURI>http://receiver.test/a?x=1&amp;y=2</TrackURI>",
            TrackRelation::Same,
        ),
        (
            "<TrackURI>http://receiver.test/a?x=1&amp;y=3</TrackURI><RelTime>broken</RelTime>",
            TrackRelation::Different,
        ),
    ] {
        assert_eq!(
            track_relation(&response("GetPositionInfo", field), published),
            expected
        );
    }
}

#[test]
fn track_uri_normalizes_only_http_spelling_and_unreserved_octets() {
    let published = "http://receiver.test:80/Case/%7e/%2F?id=%61%2B&amp=1";
    for (uri, expected) in [
        (
            "HTTP://RECEIVER.TEST/Case/~/%2f?id=a%2b&amp;amP=1",
            TrackRelation::Different,
        ),
        (
            "HTTP://RECEIVER.TEST/Case/~/%2f?id=a%2b&amp;amp=1",
            TrackRelation::Same,
        ),
        (
            "http://receiver.test/case/~/%2F?id=a%2B&amp;amp=1",
            TrackRelation::Different,
        ),
        (
            "http://receiver.test/Case/~//?id=a%2B&amp;amp=1",
            TrackRelation::Different,
        ),
        (
            "http://receiver.test/Case/~/%2F?id=a+&amp;amp=1",
            TrackRelation::Different,
        ),
        (
            "http://receiver.test/Case/~/%2F?amp=1&amp;id=a%2B",
            TrackRelation::Different,
        ),
        (
            "http://receiver.test/other/../Case/~/%2F?id=a%2B&amp;amp=1",
            TrackRelation::Different,
        ),
        (
            "http://receiver.test:81/Case/~/%2F?id=a%2B&amp;amp=1",
            TrackRelation::Different,
        ),
    ] {
        assert_eq!(
            track_relation(
                &response("GetPositionInfo", &format!("<TrackURI>{uri}</TrackURI>")),
                published
            ),
            expected,
            "{uri}"
        );
    }
    assert_eq!(
        track_relation(
            &response(
                "GetPositionInfo",
                "<TrackURI>HTTPS://[::1]:443/%41</TrackURI>"
            ),
            "https://[::1]/A"
        ),
        TrackRelation::Same
    );
}

#[test]
fn another_players_address_is_told_apart_by_kind_only() {
    let own = "http://192.168.1.20:50201/description.xml";
    for (uri, expected) in [
        ("", None),
        ("http://192.168.1.20:8080/idle.jpg", Some("receiver")),
        ("http://127.0.0.1/idle", Some("receiver")),
        ("http://192.168.1.7/song.ts", Some("local_network")),
        ("HTTP://[fe80::1]:80/song", Some("local_network")),
        ("https://video.test/song?a=1", Some("internet")),
        ("http://8.8.8.8", Some("internet")),
        ("file:///sdcard/idle.mp4", Some("no_web_address")),
        ("standby", Some("no_web_address")),
    ] {
        let body = response("GetPositionInfo", &format!("<TrackURI>{uri}</TrackURI>"));
        assert_eq!(other_track_place(&body, own), expected, "{uri}");
    }
}

fn response(action: &str, fields: &str) -> String {
    format!(
        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:{action}Response xmlns:u=\"{AV_TRANSPORT}1\">{fields}</u:{action}Response></s:Body></s:Envelope>"
    )
}

#[test]
fn vendor_badges_do_not_filter_ordinary_renderers() {
    for field in ["HPPLAY", "LeBo TV", "客厅乐播"] {
        assert_eq!(vendor_class(&[field]), VendorClass::Lebo);
        for tag in [
            "manufacturer",
            "modelName",
            "modelDescription",
            "friendlyName",
        ] {
            let source = description("/control")
                .replace("</device>", &format!("<{tag}>{field}</{tag}></device>"));
            let source = if tag == "friendlyName" {
                source.replace("<friendlyName>电视 &amp; 音响</friendlyName>", "")
            } else {
                source
            };
            assert_eq!(parse(&source).unwrap().vendor_class, VendorClass::Lebo);
        }
        assert_eq!(
            read_description(
                &description("/control"),
                "http://192.168.1.12/device.xml",
                "",
                field,
                AddressScope::Lan
            )
            .unwrap()
            .vendor_class,
            VendorClass::Lebo
        );
    }
    for field in ["DolphinStar", "chunk.cn", "PureK", "纯K", "海豚星空"] {
        assert_eq!(vendor_class(&[field]), VendorClass::Dolphinstar);
    }
    assert_eq!(
        vendor_class(&["普通电视", "Samsung", "Sony"]),
        VendorClass::Generic
    );
}

#[test]
fn soap_status_position_and_faults_remain_structured() {
    let fault = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><detail><UPnPError><errorCode>701</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>";
    assert_eq!(
        validate_soap_response(fault, SoapAction::Stop),
        Err(PolicyError::SoapFault(Some(701)))
    );
    assert_eq!(
        validate_soap_response("<ok/>", SoapAction::Stop),
        Err(PolicyError::InvalidSoap)
    );
    for (raw, state) in [
        ("PLAYING", TransportState::Playing),
        ("PAUSED_PLAYBACK", TransportState::Paused),
        ("PAUSED_RECORDING", TransportState::Paused),
        ("TRANSITIONING", TransportState::Transitioning),
        ("STOPPED", TransportState::Stopped),
        ("NO_MEDIA_PRESENT", TransportState::NoMedia),
        ("OTHER", TransportState::Unknown),
    ] {
        assert_eq!(
            transport_state(&response(
                "GetTransportInfo",
                &format!("<CurrentTransportState>{raw}</CurrentTransportState>")
            ))
            .unwrap(),
            state
        );
    }
    assert!(transport_state(&response("GetTransportInfo", "")).is_err());
    for (status, error) in [("ERROR_OCCURRED", true), ("OK", false), ("", false)] {
        let body = response(
            "GetTransportInfo",
            &format!(
                "<CurrentTransportState>STOPPED</CurrentTransportState><CurrentTransportStatus>{status}</CurrentTransportStatus>"
            ),
        );
        assert_eq!(transport_error(&body), error, "{status}");
    }
    assert!(!transport_error(&response("GetTransportInfo", "")));
    let position = parse_position_info(&response(
        "GetPositionInfo",
        "<RelTime>0:01:02.250</RelTime><TrackDuration>NOT_IMPLEMENTED</TrackDuration>",
    ))
    .unwrap();
    assert_eq!(position.position, Some(Duration::from_millis(62_250)));
    assert_eq!(position.duration, None);
    for (relative, duration, expected_position, expected_duration) in [
        ("0", "0", 0, 0),
        ("0", "00:04:06", 0, 246),
        ("00:04:05", "0", 245, 0),
    ] {
        let info = parse_position_info(&response(
            "GetPositionInfo",
            &format!("<RelTime>{relative}</RelTime><TrackDuration>{duration}</TrackDuration>"),
        ))
        .unwrap();
        assert_eq!(info.position, Some(Duration::from_secs(expected_position)));
        assert_eq!(info.duration, Some(Duration::from_secs(expected_duration)));
    }
}

#[test]
fn dpsplayer_live_position_survives_invalid_track_duration() {
    // Live GetPositionInfo reply of DpsPlayer 5.2.0.2.
    // Original field order and values, with an anonymized TrackURI.
    let info = parse_position_info(&response(
        "GetPositionInfo",
        "<Track>1</Track>
<TrackDuration>-577014:-32:-22</TrackDuration>
<TrackMetaData></TrackMetaData>
<TrackURI>http://192.0.2.1/cast/x/1.ts</TrackURI>
<RelTime>00:00:13</RelTime>
<AbsTime>NOT_IMPLEMENTED</AbsTime>
<RelCount>2147483647</RelCount>
<AbsCount>2147483647</AbsCount>",
    ))
    .unwrap();
    assert_eq!(info.position, Some(Duration::from_secs(13)));
    assert_eq!(info.duration, None);
    assert!(info.invalid_duration);
    let unavailable = parse_position_info(&response(
        "GetPositionInfo",
        "<TrackDuration>NOT_IMPLEMENTED</TrackDuration><RelTime>0</RelTime>",
    ))
    .unwrap();
    assert_eq!(unavailable.position, Some(Duration::ZERO));
    assert!(!unavailable.invalid_duration);
}

#[test]
fn invalid_relative_time_never_becomes_zero_or_unknown() {
    assert_eq!(
        parse_position_info(&response(
            "GetPositionInfo",
            "<TrackDuration>-577014:-32:-22</TrackDuration><RelTime>NOT_IMPLEMENTED</RelTime>",
        )),
        Err(PolicyError::InvalidTime)
    );
    for duration in ["00:03:30", "-577014:-32:-22", "NOT_IMPLEMENTED"] {
        let body = format!("<TrackDuration>{duration}</TrackDuration><RelTime>broken</RelTime>");
        assert_eq!(
            parse_position_info(&response("GetPositionInfo", &body)),
            Err(PolicyError::InvalidTime)
        );
    }
}

#[test]
fn times_handle_fraction_unavailable_and_overflow() {
    for (raw, millis) in [
        ("0:00:00", 0),
        ("01:02:03.4", 3_723_400),
        ("1:02:03.04", 3_723_040),
        ("123:59:59.999", 446_399_999),
    ] {
        let duration = parse_upnp_time(raw).unwrap().unwrap();
        assert_eq!(duration, Duration::from_millis(millis));
        assert_eq!(
            parse_upnp_time(&format_upnp_time(duration)).unwrap(),
            Some(duration)
        );
    }
    for raw in ["", "NOT_IMPLEMENTED", " not_implemented "] {
        assert_eq!(parse_upnp_time(raw), Ok(None));
    }
    for raw in [
        "1:60:00",
        "1:00:60",
        "-1:00:00",
        "+1:00:00",
        "1:0:00",
        "1:00:1",
        "1:00:00.",
        "1:00:00.1234",
        "1:00:00.bad",
        "18446744073709551615:00:00",
        "00:01",
        "NaN",
    ] {
        assert_eq!(parse_upnp_time(raw), Err(PolicyError::InvalidTime), "{raw}");
    }
}
