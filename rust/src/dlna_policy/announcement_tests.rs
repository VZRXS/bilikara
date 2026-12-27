// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

const LOCATION: &str = "http://192.168.40.2:49152/device.xml";

fn present(udn: &str, server: &str) -> Option<Announcement> {
    Some(Announcement::Present {
        location: LOCATION.into(),
        udn: udn.into(),
        server: server.into(),
    })
}

fn gone(udn: &str) -> Option<Announcement> {
    Some(Announcement::Gone { udn: udn.into() })
}

/// The example of UDA 1.1 1.3.3 with values.
fn reply() -> String {
    format!(
        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nDATE: Sat, 01 Jan 2022 00:00:00 GMT\r\nEXT:\r\nLOCATION: {LOCATION}\r\nSERVER: ExampleOS/3 UPnP/1.1 Sofa/2\r\nST: {}\r\nUSN: uuid:sofa-1::{}\r\nBOOTID.UPNP.ORG: 7\r\n\r\n",
        crate::dlna_policy::RENDERER_DEVICE,
        crate::dlna_policy::RENDERER_DEVICE
    )
}

fn notify(kind: &str, fields: &str) -> String {
    format!("NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nNTS: {kind}\r\n{fields}\r\n")
}

/// UDA 1.1 1.2.2: the USN is the UDN, alone or before a double colon. 1.1.4:
/// the hexadecimal digits have no fixed case, and any string must be accepted.
#[test]
fn a_device_has_one_spelling() {
    for text in [
        "uuid:2FAC1234-31f8-11b4-a222-08002b34c003",
        "uuid:2fac1234-31f8-11b4-a222-08002b34c003::upnp:rootdevice",
        "  UUID:2fac1234-31F8-11b4-a222-08002b34c003 ::urn:schemas-upnp-org:device:MediaRenderer:1",
        "2fac1234-31f8-11b4-a222-08002b34c003",
        "uuid: 2fac1234-31f8-11b4-a222-08002b34c003",
    ] {
        let udn = device_udn(text);
        assert_eq!(udn, "uuid:2fac1234-31f8-11b4-a222-08002b34c003", "{text}");
        assert_eq!(device_udn(&udn), udn);
    }
    assert_eq!(device_udn("uuid:Not a real one"), "uuid:not a real one");
}

/// Own rule: a type is no identity, or all devices that send it would be one.
#[test]
fn a_text_that_names_no_device_has_no_udn() {
    for text in [
        "",
        "  ",
        "uuid:",
        "uuid: ::upnp:rootdevice",
        "::upnp:rootdevice",
        "upnp:rootdevice",
        "urn:schemas-upnp-org:device:MediaRenderer:1",
        "http://192.168.40.2/device.xml",
    ] {
        assert_eq!(device_udn(text), "", "{text:?}");
    }
}

/// UDA 1.1 1.3.3.
#[test]
fn a_search_reply_names_the_device() {
    assert_eq!(
        read_search_reply(reply().as_bytes()),
        present("uuid:sofa-1", "ExampleOS/3 UPnP/1.1 Sofa/2")
    );
}

/// UDA 1.1 1.1.1 and RFC 9112 4: version, 200, and a reason that means nothing.
#[test]
fn a_search_reply_needs_status_200_of_http_1() {
    for start in [
        "HTTP/1.0 200 OK",
        "HTTP/1.1 200",
        "HTTP/1.1 200 Fine by me",
        "HTTP/1.1   200    OK",
        "HTTP/1.1\t200 OK ",
    ] {
        let packet = reply().replace("HTTP/1.1 200 OK", start);
        assert!(read_search_reply(packet.as_bytes()).is_some(), "{start}");
    }
    for start in [
        "HTTP/1.1 404 Not Found",
        "HTTP/1.1 2000 OK",
        "HTTP/1.1 OK 200",
        "HTTP/2 200 OK",
        "HTTP/1.1",
        "HTTP/1.1200 OK",
        "NOTIFY * HTTP/1.1",
        "",
    ] {
        let packet = reply().replace("HTTP/1.1 200 OK", start);
        assert_eq!(read_search_reply(packet.as_bytes()), None, "{start}");
    }
}

/// UDA 1.1 1.2.2, 1.2.3 and 1.2.4.
#[test]
fn alive_and_update_are_present_and_byebye_is_gone() {
    let fields = format!("LOCATION: {LOCATION}\r\nUSN: uuid:Sofa-1::upnp:rootdevice\r\n");
    // UDA has these values in lower case only; some devices do not.
    for kind in ["ssdp:alive", "ssdp:update", "SSDP:ALIVE", "ssdp:Update"] {
        assert_eq!(
            read_notify(notify(kind, &fields).as_bytes()),
            present("uuid:sofa-1", "")
        );
    }
    assert_eq!(
        read_notify(notify("ssdp:byebye", &fields).as_bytes()),
        gone("uuid:sofa-1")
    );
    for kind in ["ssdp:byebye", "Ssdp:ByeBye"] {
        assert_eq!(
            read_notify(notify(kind, "USN: uuid:Sofa-1\r\n").as_bytes()),
            gone("uuid:sofa-1")
        );
    }
}

/// UDA 1.1 1.2.2, "Request line" and NTS.
#[test]
fn a_notify_needs_its_request_line_and_one_known_kind() {
    let fields = format!("LOCATION: {LOCATION}\r\nUSN: uuid:sofa-1\r\n");
    let good = notify("ssdp:alive", &fields);
    let blanks = good.replace("NOTIFY * HTTP/1.1", "NOTIFY  *   HTTP/1.1");
    assert_eq!(read_notify(blanks.as_bytes()), present("uuid:sofa-1", ""));
    for start in [
        "NOTIFY * HTTP/1.0",
        "NOTIFY /x HTTP/1.1",
        "NOTIFY *",
        "NOTIFY * HTTP/1.1 x",
        "M-SEARCH * HTTP/1.1",
        "HTTP/1.1 200 OK",
    ] {
        let packet = good.replace("NOTIFY * HTTP/1.1", start);
        assert_eq!(read_notify(packet.as_bytes()), None, "{start}");
    }
    for kind in [
        "",
        "ssdp:propchange",
        "upnp:propchange",
        "ssdp:alive\r\nNTS: ssdp:byebye",
    ] {
        assert_eq!(
            read_notify(notify(kind, &fields).as_bytes()),
            None,
            "{kind}"
        );
    }
    let without = good.replace("NTS: ssdp:alive\r\n", "");
    assert_eq!(read_notify(without.as_bytes()), None);
}

/// RFC 9110 5.1: names ignore case. RFC 9112 2.2: a single LF may end a line.
/// RFC 9112 5.1 forbids a blank before the colon; some devices send it.
#[test]
fn header_names_ignore_case_and_blanks_and_lines_may_end_with_lf() {
    let packet = format!(
        "HTTP/1.1 200 OK\n  location\t:   {LOCATION}  \nuSn :uuid:sofa-1\nServer:Sofa/2\t\n\n"
    );
    assert_eq!(
        read_search_reply(packet.as_bytes()),
        present("uuid:sofa-1", "Sofa/2")
    );
}

/// UDA 1.1 1.1.3 and 1.1.5: skip what is not understood.
#[test]
fn lines_that_are_no_header_are_skipped() {
    let mut packet =
        b"HTTP/1.1 200 OK\r\nno colon here\r\n: no name\r\n\xff\xfe\x00\r\n   \r\nX-\xff: \xff\r\n"
            .to_vec();
    packet.extend(format!("LOCATION: {LOCATION}\r\n\r\n").bytes());
    assert_eq!(read_search_reply(&packet), present("", ""));
}

/// UDA 1.1 1.1: a body may follow and is ignored.
#[test]
fn the_empty_line_ends_the_header() {
    let packet = format!("{}LOCATION: http://192.168.40.99/\r\n\r\n", reply());
    assert_eq!(
        read_search_reply(packet.as_bytes()),
        read_search_reply(reply().as_bytes())
    );
    let late = format!("HTTP/1.1 200 OK\r\n\r\nLOCATION: {LOCATION}\r\n\r\n");
    assert_eq!(read_search_reply(late.as_bytes()), None);
}

/// UDA 1.1 1.3.3, SERVER: it only describes the device.
#[test]
fn a_server_that_is_not_utf8_is_dropped_and_the_device_stays() {
    let mut packet = b"HTTP/1.1 200 OK\r\nSERVER: \xb5\xe7\xca\xd3/1.0\r\n".to_vec();
    packet.extend(format!("LOCATION: {LOCATION}\r\nUSN: uuid:sofa-1\r\n\r\n").bytes());
    assert_eq!(read_search_reply(&packet), present("uuid:sofa-1", ""));
}

/// UDA 1.1 1.2.2 and 1.3.3: LOCATION is one absolute URL. RFC 9110 5.3: a field
/// that is no list must not be repeated.
#[test]
fn a_present_device_needs_one_location() {
    let with = |fields: &[u8]| {
        let mut packet = b"HTTP/1.1 200 OK\r\nUSN: uuid:sofa-1\r\n".to_vec();
        packet.extend(fields);
        packet.extend(b"\r\n");
        read_search_reply(&packet)
    };
    let line = format!("LOCATION: {LOCATION}\r\n");
    let repeated = format!("{line}Location:{LOCATION}\r\n");
    assert_eq!(with(repeated.as_bytes()), present("uuid:sofa-1", ""));
    let different = format!("{line}LOCATION: http://192.168.40.3/\r\n");
    let one_empty = format!("{line}LOCATION:\r\n");
    for fields in [
        &b""[..],
        b"LOCATION:\r\n",
        b"LOCATION:  \t \r\n",
        b"LOCATION: http://192.168.40.2/\xff.xml\r\n",
        different.as_bytes(),
        one_empty.as_bytes(),
    ] {
        assert_eq!(with(fields), None, "{}", String::from_utf8_lossy(fields));
    }
    let alive = notify("ssdp:alive", "USN: uuid:sofa-1\r\n");
    assert_eq!(read_notify(alive.as_bytes()), None);
}

/// UDA 1.1 1.2.3: a farewell without a USN says nothing. UDA demands a USN in
/// the other messages too; there the description can still name the device.
#[test]
fn only_a_farewell_needs_a_usn() {
    for usn in [
        &b""[..],
        b"USN:\r\n",
        b"USN: upnp:rootdevice\r\n",
        b"USN: uuid:\xff\r\n",
        b"USN: uuid:sofa-1\r\nUSN: uuid:chair-2\r\n",
    ] {
        let mut packet = b"NOTIFY * HTTP/1.1\r\nNTS: ssdp:byebye\r\n".to_vec();
        packet.extend(usn);
        packet.extend(b"\r\n");
        assert_eq!(read_notify(&packet), None);
        let mut packet = format!("HTTP/1.1 200 OK\r\nLOCATION: {LOCATION}\r\n").into_bytes();
        packet.extend(usn);
        packet.extend(b"\r\n");
        assert_eq!(read_search_reply(&packet), present("", ""));
    }
    let same = "USN: uuid:sofa-1\r\nUSN: UUID:SOFA-1::upnp:rootdevice\r\n";
    assert_eq!(
        read_notify(notify("ssdp:byebye", same).as_bytes()),
        gone("uuid:sofa-1")
    );
}

/// UDA 1.1 1.2.2 demands the closing empty line. Own rule: a datagram is never
/// cut, so a message without its final line ends is complete.
#[test]
fn the_final_line_ends_may_be_missing() {
    for start in ["HTTP/1.1 200 OK", "NOTIFY * HTTP/1.1\r\nNTS: ssdp:alive"] {
        for end in ["", "\r", "\n", "\r\n", "\r\n\r\n"] {
            let packet = format!("{start}\r\nUSN: uuid:sofa-1\r\nLOCATION: {LOCATION}{end}");
            let found = read_search_reply(packet.as_bytes()).or(read_notify(packet.as_bytes()));
            assert_eq!(found, present("uuid:sofa-1", ""), "{packet:?}");
        }
    }
    let farewell = b"NOTIFY * HTTP/1.1\r\nNTS: ssdp:byebye\r\nUSN: uuid:sofa-1";
    assert_eq!(read_notify(farewell), gone("uuid:sofa-1"));
}

/// UDA 1.1 1.2.3 and 1.3.3: without the field that names the device a message
/// is nothing, wherever it ends.
#[test]
fn an_incomplete_message_never_panics() {
    let whole = reply();
    let value_begins = whole.find(LOCATION).unwrap();
    for end in 0..=whole.len() {
        let found = read_search_reply(&whole.as_bytes()[..end]);
        assert_eq!(found.is_some(), end > value_begins, "{end}");
    }
    let farewell = notify("ssdp:byebye", "USN: uuid:sofa-1\r\n");
    let usn_begins = farewell.find("USN").unwrap();
    for end in 0..=usn_begins {
        assert_eq!(read_notify(&farewell.as_bytes()[..end]), None, "{end}");
    }
}

/// UDA 1.1 1.1.5: discard what is no SSDP message. The size is our own bound.
#[test]
fn oversized_and_senseless_packets_are_nothing() {
    let filler = |size: usize| {
        let head = format!("HTTP/1.1 200 OK\r\nLOCATION: {LOCATION}\r\nX: ");
        let rest = size - head.len() - 4;
        format!("{head}{}\r\n\r\n", "x".repeat(rest)).into_bytes()
    };
    assert_eq!(filler(MAX_SSDP_BYTES).len(), MAX_SSDP_BYTES);
    assert!(read_search_reply(&filler(MAX_SSDP_BYTES)).is_some());
    assert_eq!(read_search_reply(&filler(MAX_SSDP_BYTES + 1)), None);
    for packet in [
        &b""[..],
        b"\n",
        b"\r\n\r\n",
        b":\n:\n",
        b"\0\0\0",
        &[0xff; 64],
        &[b'\n'; 64],
    ] {
        assert_eq!(read_search_reply(packet), None);
        assert_eq!(read_notify(packet), None);
    }
}

/// Own rule, stricter than UDA 1.1 1.2.2 and 1.3.3.
#[test]
fn a_device_announces_only_itself() {
    let sender = Ipv4Addr::new(192, 168, 40, 2);
    let (url, address) = announced_at(LOCATION, sender, AddressScope::Lan).unwrap();
    assert_eq!((url.as_str(), address), (LOCATION, sender));
    for (location, error) in [
        (
            "http://192.168.40.3/d.xml",
            PolicyError::AdvertisementSourceMismatch,
        ),
        ("http://203.0.113.9/d.xml", PolicyError::AddressNotAllowed),
        ("http://sofa.local/d.xml", PolicyError::AddressNotAllowed),
        ("https://192.168.40.2/d.xml", PolicyError::InvalidUrl),
        ("d.xml", PolicyError::InvalidUrl),
    ] {
        assert_eq!(
            announced_at(location, sender, AddressScope::Lan),
            Err(error),
            "{location}"
        );
    }
}
