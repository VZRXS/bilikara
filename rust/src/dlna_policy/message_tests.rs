// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::dlna_policy::{AV_TRANSPORT, MAX_XML_DEPTH, pairing_uuid, parse_upnp_time};
use roxmltree::Document;
use std::time::Duration;

const DIDL: &str = "urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const UPNP: &str = "urn:schemas-upnp-org:metadata-1-0/upnp/";
const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
const URI: &str = "http://192.168.40.7:50000/live.ts?a=1&b=2";

fn live(entries: &[&str]) -> String {
    let entries: Vec<_> = entries.iter().map(|entry| entry.to_string()).collect();
    live_protocol_info(&entries)
}

fn title_of(source: &str) -> String {
    let document = bounded_xml(source, MAX_SOAP_BYTES).unwrap();
    let title = document
        .descendants()
        .find(|node| node.has_tag_name((DC, "title")))
        .unwrap();
    title.text().unwrap_or_default().to_owned()
}

fn state(fields: &str) -> Result<TransportState, PolicyError> {
    transport_state(&format!(
        "<s:Envelope xmlns:s=\"{SOAP}\"><s:Body><u:GetTransportInfoResponse xmlns:u=\"{AV_TRANSPORT}1\">{fields}</u:GetTransportInfoResponse></s:Body></s:Envelope>"
    ))
}

/// UDA 1.1 3.2.1: envelope, encoding style, one action in the namespace of the
/// service, unqualified arguments in the order of the action.
#[test]
fn a_request_is_a_complete_soap_envelope() {
    let service = format!("{AV_TRANSPORT}1");
    let source = action_request(
        &service,
        SoapAction::Seek,
        &[
            ("InstanceID", "0"),
            ("Unit", "REL_TIME"),
            ("Target", "0:01:00"),
        ],
    )
    .unwrap();
    assert!(source.starts_with("<?xml version=\"1.0\""));
    let document = bounded_xml(&source, MAX_SOAP_BYTES).unwrap();
    let envelope = document.root_element();
    assert!(envelope.has_tag_name((SOAP, "Envelope")));
    assert_eq!(
        envelope.attribute((SOAP, "encodingStyle")),
        Some("http://schemas.xmlsoap.org/soap/encoding/")
    );
    let children: Vec<_> = envelope.children().collect();
    assert_eq!(children.len(), 1);
    assert!(children[0].has_tag_name((SOAP, "Body")));
    let actions: Vec<_> = children[0].children().collect();
    assert_eq!(actions.len(), 1);
    assert!(actions[0].has_tag_name((service.as_str(), "Seek")));
    let arguments: Vec<_> = actions[0]
        .children()
        .map(|node| {
            assert_eq!(node.tag_name().namespace(), None);
            (node.tag_name().name(), node.text().unwrap_or_default())
        })
        .collect();
    assert_eq!(
        arguments,
        [
            ("InstanceID", "0"),
            ("Unit", "REL_TIME"),
            ("Target", "0:01:00")
        ]
    );
}

/// UDA 1.1 3.2.1: arguments only if the action has any. AVTransport:1 2.4.1
/// allows an empty CurrentURIMetaData.
#[test]
fn a_request_may_have_no_arguments_and_empty_values() {
    let request = |arguments: &[(&str, &str)]| {
        action_request("urn:x:service:Y:1", SoapAction::GetProtocolInfo, arguments).unwrap()
    };
    assert!(Document::parse(&request(&[])).is_ok());
    let source = request(&[("CurrentURIMetaData", "")]);
    let document = Document::parse(&source).unwrap();
    let argument = document
        .descendants()
        .find(|node| node.has_tag_name("CurrentURIMetaData"))
        .unwrap();
    assert_eq!(argument.text().unwrap_or_default(), "");
}

/// XML 1.0 2.4 for markup, 2.11 for line ends; AVTransport:1 2.4.1 puts the
/// whole DIDL-Lite text into one argument.
#[test]
fn every_value_survives_the_request() {
    let metadata = media_item(URI, "a & b", FALLBACK_PROTOCOL_INFO, None);
    for value in [
        "a & b < c > d \" e ' f",
        "&amp; ]]> <!-- x -->",
        "tab\tline\nreturn\r\nend",
        "中文 🎤",
        metadata.as_str(),
    ] {
        let source = action_request(
            "urn:x:service:Y:1",
            SoapAction::SetAVTransportURI,
            &[("CurrentURIMetaData", value)],
        )
        .unwrap();
        let document = Document::parse(&source).unwrap();
        let argument = document
            .descendants()
            .find(|node| node.has_tag_name("CurrentURIMetaData"))
            .unwrap();
        assert_eq!(argument.text(), Some(value));
    }
    let odd = "urn:x\"&<y>:1";
    let source = action_request(odd, SoapAction::Play, &[]).unwrap();
    let document = Document::parse(&source).unwrap();
    assert!(
        document
            .descendants()
            .any(|n| n.has_tag_name((odd, "Play")))
    );
}

/// An envelope whose Body holds `entries`.
fn envelope(entries: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>{entries}</s:Body></s:Envelope>"
    )
}

fn volume_reply(fields: &str) -> String {
    envelope(&format!(
        "<u:GetVolumeResponse xmlns:u=\"urn:schemas-upnp-org:service:RenderingControl:1\">{fields}</u:GetVolumeResponse>"
    ))
}

fn volume_fields(source: &str) -> Result<Vec<(String, String)>, PolicyError> {
    let fields = response_fields(source, SoapAction::GetVolume);
    // Both entries agree on what a reply is.
    assert_eq!(
        validate_soap_response(source, SoapAction::GetVolume),
        fields.as_ref().map(|_| ()).map_err(|error| *error)
    );
    fields
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// UDA 1.1 3.2.2: `<Action>Response` with its arguments, unqualified and in
/// order. An action without a result has none.
#[test]
fn a_reply_gives_its_arguments_trimmed_and_in_order() {
    let source = volume_reply(
        "<!-- x --><CurrentVolume>\n 35 </CurrentVolume>\n<Extra>a &amp;<!-- y --> b</Extra><Empty/>",
    );
    assert_eq!(
        volume_fields(&source),
        Ok(pairs(&[
            ("CurrentVolume", "35"),
            ("Extra", "a & b"),
            ("Empty", ""),
        ]))
    );
    assert_eq!(volume_fields(&volume_reply("")), Ok(vec![]));
}

/// UDA 1.1 3.2.2, note: any legal prefix must be accepted. Own rule beyond it:
/// a wrong or missing namespace is accepted as well.
#[test]
fn prefixes_and_namespaces_of_a_reply_do_not_matter() {
    let expected = Ok(pairs(&[("CurrentVolume", "7")]));
    for source in [
        volume_reply("<CurrentVolume>7</CurrentVolume>"),
        volume_reply("<u:CurrentVolume>7</u:CurrentVolume>"),
        volume_reply("<CurrentVolume>7</CurrentVolume>").replace("RenderingControl:1", "AVTransport:9"),
        "<SOAP-ENV:Envelope xmlns:SOAP-ENV=\"http://schemas.xmlsoap.org/soap/envelope/\"><SOAP-ENV:Body><m:GetVolumeResponse xmlns:m=\"urn:x\"><CurrentVolume>7</CurrentVolume></m:GetVolumeResponse></SOAP-ENV:Body></SOAP-ENV:Envelope>".into(),
        "<Envelope xmlns=\"urn:other\"><Header/><Body><GetVolumeResponse><CurrentVolume>7</CurrentVolume></GetVolumeResponse></Body></Envelope>".into(),
        "<Envelope><Body><GetVolumeResponse><CurrentVolume>7</CurrentVolume></GetVolumeResponse></Body></Envelope>".into(),
    ] {
        assert_eq!(volume_fields(&source), expected, "{source}");
    }
}

/// SOAP 1.1 4 and 4.3: Envelope, Body inside it, entries inside that. UDA 1.1
/// 3.2.2: element names have a fixed case.
#[test]
fn what_is_no_reply_to_this_action_is_invalid() {
    let good = volume_reply("<CurrentVolume>7</CurrentVolume>");
    for source in [
        "<ok/>".to_owned(),
        "<GetVolumeResponse/>".to_owned(),
        "<Body><GetVolumeResponse/></Body>".to_owned(),
        "<Envelope/>".to_owned(),
        "<Envelope><GetVolumeResponse/></Envelope>".to_owned(),
        "<Envelope><Header><Body><GetVolumeResponse/></Body></Header></Envelope>".to_owned(),
        "<x><Envelope><Body><GetVolumeResponse/></Body></Envelope></x>".to_owned(),
        envelope(""),
        envelope("GetVolumeResponse"),
        envelope("<GetVolume/>"),
        envelope("<SetVolumeResponse/>"),
        envelope("<x><GetVolumeResponse/></x>"),
        good.replace("Envelope", "envelope"),
        good.replace("GetVolumeResponse", "getVolumeResponse"),
    ] {
        assert_eq!(
            volume_fields(&source),
            Err(PolicyError::InvalidSoap),
            "{source}"
        );
    }
    assert!(volume_fields(&good).is_ok());
}

/// UDA 1.1 3.2.5 and SOAP 1.1 4.4. The function sees no HTTP status, so a fault
/// is one with 200 too. SOAP 1.1 7.1: a result beside a fault is an error.
#[test]
fn a_fault_gives_its_upnp_code_if_there_is_one() {
    let fault = |detail: &str| {
        format!(
            "<s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring>{detail}</s:Fault>"
        )
    };
    let upnp = |code: &str| {
        fault(&format!(
            "<detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode><errorDescription>No</errorDescription></UPnPError></detail>"
        ))
    };
    for (entry, code) in [
        (upnp("402"), Some(402)),
        (upnp(" 701\n"), Some(701)),
        (
            upnp("402")
                .replace("UPnPError", "e:UPnPError")
                .replace("xmlns=", "xmlns:e="),
            Some(402),
        ),
        (upnp(""), None),
        (upnp("none"), None),
        (upnp("-1"), None),
        (upnp("99999999999"), None),
        (fault(""), None),
        (fault("<detail/>"), None),
        ("<s:Fault/>".into(), None),
    ] {
        let expected = Err(PolicyError::SoapFault(code));
        assert_eq!(volume_fields(&envelope(&entry)), expected, "{entry}");
        let result = "<GetVolumeResponse><CurrentVolume>7</CurrentVolume></GetVolumeResponse>";
        assert_eq!(
            volume_fields(&envelope(&format!("{result}{entry}"))),
            expected
        );
    }
}

/// Own rule: an argument that is called like an error is still an argument.
#[test]
fn only_a_body_entry_is_a_fault() {
    let source = volume_reply("<Fault><errorCode>1</errorCode></Fault>");
    assert_eq!(volume_fields(&source), Ok(pairs(&[("Fault", "")])));
}

/// The shared bounds, with the smaller size of a control message.
#[test]
fn a_reply_is_bounded_like_all_network_xml() {
    let empty = volume_reply("<A></A>");
    let filled = |size: usize| {
        let value = "x".repeat(size - empty.len());
        volume_reply(&format!("<A>{value}</A>"))
    };
    assert!(volume_fields(&filled(MAX_SOAP_BYTES)).is_ok());
    assert_eq!(
        volume_fields(&filled(MAX_SOAP_BYTES + 1)),
        Err(PolicyError::TooLarge)
    );
    let deep = "<a>".repeat(MAX_XML_DEPTH) + &"</a>".repeat(MAX_XML_DEPTH);
    assert_eq!(
        volume_fields(&volume_reply(&deep)),
        Err(PolicyError::TooDeep)
    );
    for broken in ["", "not xml", "<Envelope><Body>"] {
        assert_eq!(volume_fields(broken), Err(PolicyError::InvalidXml));
    }
}

/// The pairing code is stricter: there the namespace of the reply counts.
#[test]
fn pairing_needs_the_namespace_and_a_uuid() {
    let reply = |namespace: &str, fields: &str| {
        pairing_uuid(&envelope(&format!(
            "<u:SetDeviceAuthorizationResponse xmlns:u=\"{namespace}\">{fields}</u:SetDeviceAuthorizationResponse>"
        )))
    };
    let service = "urn:schemas-upnp-org:service:ConnectionManager:1";
    let uuid = "<Uuid> uuid:Room-7 </Uuid>";
    assert_eq!(reply(service, uuid), Ok("uuid:Room-7".into()));
    let second = format!("<Uuid/><Uuid>uuid:</Uuid>{uuid}");
    assert_eq!(reply(service, &second), Ok("uuid:Room-7".into()));
    for (namespace, fields) in [
        ("urn:schemas-upnp-org:service:ConnectionManager:2", uuid),
        (service, ""),
        (service, "<Uuid>Room-7</Uuid>"),
        (service, "<Uuid>uuid:Room 7</Uuid>"),
    ] {
        assert_eq!(reply(namespace, fields), Err(PolicyError::InvalidSoap));
    }
}

/// XML 1.0 2.3 for names and 2.2 for characters that no escape can carry.
#[test]
fn what_cannot_be_written_in_xml_is_no_request() {
    for name in ["_a", "A1", "a-b.c_d"] {
        assert!(action_request("urn:x", SoapAction::Play, &[(name, "")]).is_ok());
    }
    for name in [
        "", "1a", "-a", ".a", "a b", "a:b", "a>", "a/", "<a", "a\"", "名",
    ] {
        assert_eq!(
            action_request("urn:x", SoapAction::Play, &[("Speed", "1"), (name, "1")]),
            Err(PolicyError::InvalidSoap),
            "{name:?}"
        );
    }
    for text in ["\u{0}", "a\u{b}", "\u{1f}", "\u{fffe}", "\u{ffff}"] {
        assert_eq!(
            action_request("urn:x", SoapAction::Play, &[("Speed", text)]),
            Err(PolicyError::InvalidSoap)
        );
        assert_eq!(
            action_request(text, SoapAction::Play, &[]),
            Err(PolicyError::InvalidSoap)
        );
    }
}

/// ContentDirectory:1 2.5.4, 7.2 and the DIDL-Lite schema of appendix A.
#[test]
fn an_item_describes_one_video_with_one_resource() {
    let source = media_item(URI, "晚风", FALLBACK_PROTOCOL_INFO, None);
    let document = bounded_xml(&source, MAX_SOAP_BYTES).unwrap();
    let root = document.root_element();
    assert!(root.has_tag_name((DIDL, "DIDL-Lite")));
    let items: Vec<_> = root.children().collect();
    assert_eq!(items.len(), 1);
    assert!(items[0].has_tag_name((DIDL, "item")));
    for required in ["id", "parentID", "restricted"] {
        assert!(items[0].attribute(required).is_some(), "{required}");
    }
    let [title, class, resource] = items[0].children().collect::<Vec<_>>()[..] else {
        panic!("{source}");
    };
    assert!(title.has_tag_name((DC, "title")));
    assert_eq!(title.text(), Some("晚风"));
    assert!(class.has_tag_name((UPNP, "class")));
    assert_eq!(class.text(), Some("object.item.videoItem"));
    assert!(resource.has_tag_name((DIDL, "res")));
    assert_eq!(resource.text(), Some(URI));
    let attributes: Vec<_> = resource
        .attributes()
        .map(|a| (a.name(), a.value()))
        .collect();
    assert_eq!(attributes, [("protocolInfo", FALLBACK_PROTOCOL_INFO)]);
}

/// ContentDirectory:1 appendix A, res@size in bytes and res@duration.
#[test]
fn a_file_also_has_size_and_duration() {
    for (duration, written) in [
        (Duration::from_millis(3_723_045), "1:02:03.045"),
        (Duration::from_secs(245), "0:04:05"),
    ] {
        let file = FileMetadata {
            size: u64::MAX,
            duration,
        };
        let source = media_item(URI, "x", "http-get:*:video/mp2t:*", Some(file));
        let document = Document::parse(&source).unwrap();
        let resource = document
            .descendants()
            .find(|node| node.has_tag_name((DIDL, "res")))
            .unwrap();
        assert_eq!(resource.attribute("size"), Some("18446744073709551615"));
        assert_eq!(resource.attribute("duration"), Some(written));
        assert_eq!(parse_upnp_time(written), Ok(Some(duration)));
    }
}

/// XML 1.0 2.2, 2.4 and 3.3.3.
#[test]
fn any_title_gives_valid_xml() {
    for title in [
        "",
        "晚风 & 海 <现场版> \"二\" 'x'",
        "]]> &amp; <!-- <![CDATA[",
        "🎤\u{85}\u{7f}\u{fffd}\u{10ffff}",
        "two\nlines\r\n\tend",
    ] {
        assert_eq!(title_of(&media_item(URI, title, "*:*:*:*", None)), title);
    }
    let everything: String = (0..=0x2_0000).filter_map(char::from_u32).collect();
    let source = media_item(URI, &everything, "*:*:*:*", None);
    let document = Document::parse(&source).unwrap();
    assert!(
        document
            .descendants()
            .any(|n| n.has_tag_name((DC, "title")))
    );
    let title = "a\u{0}b\u{8}c\u{1b}[1m\u{fffe}d\u{ffff}";
    assert_eq!(
        title_of(&media_item(URI, title, "*:*:*:*", None)),
        "abc[1md"
    );

    let odd = "http-get:*:video/mp2t:a=\"b\"&<c>\t\n";
    let source = media_item("http://192.168.40.7/\u{1}'<&>\"", "x", odd, None);
    let document = Document::parse(&source).unwrap();
    let resource = document
        .descendants()
        .find(|node| node.has_tag_name((DIDL, "res")))
        .unwrap();
    assert_eq!(resource.attribute("protocolInfo"), Some(odd));
    assert_eq!(resource.text(), Some("http://192.168.40.7/'<&>\""));
}

/// ConnectionManager:1 2.5.2 and 5.1.1.1; IANA `video/MP2T`.
#[test]
fn the_fallback_is_http_with_the_registered_type_and_no_claim() {
    let fields: Vec<_> = FALLBACK_PROTOCOL_INFO.split(':').collect();
    assert_eq!(fields, ["http-get", "*", "video/MP2T", "*"]);
}

/// ConnectionManager:1 2.2.2: a list of what the receiver takes. RFC 2045 5.1:
/// types ignore case, so the spelling carries no meaning, but some receivers
/// compare it.
#[test]
fn a_fitting_entry_keeps_its_spelling_and_loses_its_profile() {
    for (entry, expected) in [
        ("http-get:*:video/mp2t:*", "http-get:*:video/mp2t:*"),
        ("http-get:*:video/Mp2T:*", "http-get:*:video/Mp2T:*"),
        (
            " HTTP-GET : * : video/mpegts : * ",
            "http-get:*:video/mpegts:*",
        ),
        (
            "http-get:*:video/x-mpegts:DLNA.ORG_OP=01",
            "http-get:*:video/x-mpegts:*",
        ),
        (
            "http-get:*:video/mpeg:DLNA.ORG_PN=MPEG_TS_SD_EU_ISO;DLNA.ORG_OP=01:x",
            "http-get:*:video/mpeg:*",
        ),
        ("http-get:*:video/mpeg:*", "http-get:*:video/mpeg:*"),
    ] {
        assert_eq!(live(&[entry]), expected, "{entry}");
    }
}

/// The IANA registration of `video/vnd.dlna.mpeg-tts` names packets of 192
/// bytes, and that `video/mpeg` is also in use for transport streams.
#[test]
fn the_clearest_type_wins_and_192_byte_packets_never_do() {
    let timestamped = "http-get:*:video/vnd.dlna.mpeg-tts:DLNA.ORG_PN=AVC_TS_HD_60_AC3_T";
    let general = "http-get:*:video/mpeg:*";
    let made_up = "http-get:*:video/mpeg-ts:*";
    let registered = "http-get:*:video/mp2t:*";
    assert_eq!(live(&[timestamped]), FALLBACK_PROTOCOL_INFO);
    assert_eq!(live(&[timestamped, general]), general);
    assert_eq!(live(&[timestamped, general, made_up]), made_up);
    assert_eq!(
        live(&[timestamped, general, made_up, registered]),
        registered
    );
    assert_eq!(
        live(&["http-get:*:video/MP2T:*", registered]),
        FALLBACK_PROTOCOL_INFO
    );
}

/// DLNA profile names: the container is a part of the name, and the ending
/// `_T` means a time stamp before each packet.
#[test]
fn a_profile_of_another_format_does_not_fit() {
    for profile in ["MPEG_PS_PAL", "MPEG1", "MPEG_TS_SD_EU_T", "mpeg_ts_hd_na_t"] {
        let entry = format!("http-get:*:video/mpeg:DLNA.ORG_OP=01; dlna.org_pn = {profile}");
        assert_eq!(live(&[&entry]), FALLBACK_PROTOCOL_INFO, "{profile}");
        let fitting = "http-get:*:video/mpeg:DLNA.ORG_PN=MPEG_TS_HD_NA_ISO";
        assert_eq!(live(&[&entry, fitting]), "http-get:*:video/mpeg:*");
    }
}

/// ConnectionManager:1 2.5.2: four fields, `*` as network of `http-get`.
#[test]
fn without_a_fitting_entry_the_fallback_is_used() {
    assert_eq!(live(&[]), FALLBACK_PROTOCOL_INFO);
    for entry in [
        "",
        ":::",
        "video/mp2t",
        "http-get:*:video/mp2t",
        "http-get::video/mpeg:*",
        "http-get:*::*",
        "http-get:*:*:*",
        "rtsp-rtp-udp:*:video/mpeg:*",
        "http-get:*:video/mp4:*",
        "http-get:*:audio/mpeg:*",
        "http-get:*:video/mpegurl:*",
        "\u{0}\u{ffff}:&:<:>",
    ] {
        assert_eq!(live(&[entry]), FALLBACK_PROTOCOL_INFO, "{entry:?}");
    }
}

/// AVTransport:1 table 1.1 and 2.4.4. UDA 1.1 3.2.1: values ignore case.
#[test]
fn standard_states_are_known_and_all_others_unknown() {
    for (value, expected) in [
        ("PLAYING", TransportState::Playing),
        (" playing\n", TransportState::Playing),
        ("PAUSED_PLAYBACK", TransportState::Paused),
        ("PAUSED_RECORDING", TransportState::Paused),
        ("TRANSITIONING", TransportState::Transitioning),
        ("STOPPED", TransportState::Stopped),
        ("NO_MEDIA_PRESENT", TransportState::NoMedia),
        ("RECORDING", TransportState::Unknown),
        ("EXAMPLE_COM_WARMING_UP", TransportState::Unknown),
        ("", TransportState::Unknown),
    ] {
        let fields = format!(
            "<CurrentTransportState>{value}</CurrentTransportState><CurrentSpeed>1</CurrentSpeed>"
        );
        assert_eq!(state(&fields), Ok(expected), "{value}");
    }
}

/// UDA 1.1 3.2.2 and 3.2.5.
#[test]
fn a_missing_state_and_a_fault_are_errors() {
    assert_eq!(
        state("<CurrentTransportStatus>OK</CurrentTransportStatus>"),
        Err(PolicyError::InvalidSoap)
    );
    assert_eq!(transport_state("<root/>"), Err(PolicyError::InvalidSoap));
    assert_eq!(transport_state(""), Err(PolicyError::InvalidXml));
    let fault = format!(
        "<s:Envelope xmlns:s=\"{SOAP}\"><s:Body><s:Fault><detail><UPnPError><errorCode>718</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
    );
    assert_eq!(
        transport_state(&fault),
        Err(PolicyError::SoapFault(Some(718)))
    );
}
