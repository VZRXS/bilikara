// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use AddressScope::{Lan, LoopbackOnly};

fn ip(text: &str) -> Ipv4Addr {
    text.parse().unwrap()
}

/// RFC 1918 3, RFC 3927 2.1, RFC 6598 7: first and last address of each range,
/// and their neighbours outside.
#[test]
fn lan_is_exactly_the_private_link_local_and_shared_ranges() {
    for inside in [
        "10.0.0.0",
        "10.255.255.255",
        "172.16.0.0",
        "172.31.255.255",
        "192.168.0.0",
        "192.168.255.255",
        "169.254.0.0",
        "169.254.255.255",
        "100.64.0.0",
        "100.127.255.255",
    ] {
        assert!(Lan.admits(ip(inside)), "{inside}");
        assert!(!LoopbackOnly.admits(ip(inside)), "{inside}");
    }
    for outside in [
        "9.255.255.255",
        "11.0.0.0",
        "172.15.255.255",
        "172.32.0.0",
        "192.167.255.255",
        "192.169.0.0",
        "169.253.255.255",
        "169.255.0.0",
        "100.63.255.255",
        "100.128.0.0",
        "0.0.0.0",
        "127.0.0.1",
        "224.0.0.251",
        "239.255.255.250",
        "255.255.255.255",
        "203.0.113.9",
    ] {
        assert!(!Lan.admits(ip(outside)), "{outside}");
    }
}

/// RFC 1122 3.2.1.3 (g): all of 127/8 is this machine.
#[test]
fn the_test_scope_is_exactly_loopback() {
    assert!(LoopbackOnly.admits(ip("127.0.0.0")));
    assert!(LoopbackOnly.admits(ip("127.255.255.255")));
    assert!(!LoopbackOnly.admits(ip("126.255.255.255")));
    assert!(!LoopbackOnly.admits(ip("128.0.0.0")));
}

/// RFC 3986 6.2.2 and 6.2.3: scheme and default port have one normal form.
#[test]
fn urls_are_returned_normalized_with_their_address() {
    for (text, normal) in [
        ("http://10.4.5.6:49152/d.xml", "http://10.4.5.6:49152/d.xml"),
        (" HTTP://10.4.5.6:80 ", "http://10.4.5.6/"),
        ("http://10.4.5.6:/a/../b?c=1", "http://10.4.5.6/b?c=1"),
        ("http://10.4.5.6/a b", "http://10.4.5.6/a%20b"),
    ] {
        let (url, address) = local_url(text, Lan).unwrap();
        assert_eq!(url.as_str(), normal);
        assert_eq!(address, ip("10.4.5.6"));
        assert_eq!(local_web_url(text, Lan).unwrap().0, url);
    }
}

/// RFC 9110 4.2.1 and 4.2.2: two schemes with the same form.
#[test]
fn only_the_web_variant_takes_https() {
    let text = "https://192.168.40.2:8443/x";
    assert_eq!(local_url(text, Lan), Err(PolicyError::InvalidUrl));
    let (url, address) = local_web_url(text, Lan).unwrap();
    assert_eq!((url.as_str(), address), (text, ip("192.168.40.2")));
}

/// RFC 3986 3 and 3.2: scheme, authority, user information, port, fragment.
#[test]
fn what_is_no_plain_url_is_invalid() {
    for text in [
        "",
        "living room",
        "192.168.40.2",
        "/device.xml",
        "//192.168.40.2/x",
        "http:",
        "http://",
        "http:///192.168.40.2/x",
        "http:192.168.40.2/x",
        "http:\\\\192.168.40.2\\x",
        "ftp://192.168.40.2/x",
        "file:///etc/hosts",
        "http://me@192.168.40.2/",
        "http://me:secret@192.168.40.2/",
        "http://@192.168.40.2/",
        "http://192.168.40.2/x#part",
        "http://192.168.40.2/#",
        "http://192.168.40.2:0/",
        "http://192.168.40.2:65536/",
        "http://192.168.40.2:x/",
        "http://192.168.\n40.2/",
        "http://192.168.40.2/\u{0}",
    ] {
        assert_eq!(
            local_web_url(text, Lan),
            Err(PolicyError::InvalidUrl),
            "{text:?}"
        );
        assert_eq!(
            local_url(text, Lan),
            Err(PolicyError::InvalidUrl),
            "{text:?}"
        );
    }
}

/// RFC 3986 3.2.2: only four decimal numbers are an IPv4 address. 7.4 names the
/// other spellings, which some systems resolve all the same.
#[test]
fn names_ipv6_foreign_and_disguised_addresses_are_not_allowed() {
    for text in [
        "http://television.local/",
        "http://localhost/",
        "http://192.168.40.2.example/",
        "http://[fe80::1]/",
        "http://[::ffff:192.168.40.2]:80/",
        "http://203.0.113.9/",
        "http://127.0.0.1/",
        "http://0.0.0.0/",
        "http://192.168.258/",
        "http://3232245762/",
        "http://0xc0a82802/",
        "http://0300.0250.050.02/",
        "http://192.168.40.%32/",
        "http://192.168.40.2./",
    ] {
        assert_eq!(
            local_url(text, Lan),
            Err(PolicyError::AddressNotAllowed),
            "{text}"
        );
    }
    assert_eq!(
        local_url("http://192.168.40.2/", LoopbackOnly),
        Err(PolicyError::AddressNotAllowed)
    );
    assert!(local_url("http://127.0.0.9:81/", LoopbackOnly).is_ok());
}

/// Own rule: packets leave only through an interface that is really ours.
#[test]
fn an_own_address_is_an_interface_in_scope() {
    let interfaces = [ip("192.168.40.7"), ip("203.0.113.9")];
    assert_eq!(
        own_address(ip("192.168.40.7"), &interfaces, Lan),
        Ok(ip("192.168.40.7"))
    );
    for source in ["192.168.40.8", "203.0.113.9", "0.0.0.0"] {
        assert_eq!(
            own_address(ip(source), &interfaces, Lan),
            Err(PolicyError::RouteNotLocal),
            "{source}"
        );
    }
    assert_eq!(
        own_address(ip("192.168.40.7"), &interfaces, LoopbackOnly),
        Err(PolicyError::RouteNotLocal)
    );
    assert_eq!(
        own_address(ip("192.168.40.7"), &[], Lan),
        Err(PolicyError::RouteNotLocal)
    );
}

/// UDA 1.1 1.3.3: a device answers on the interface that the search came in
/// on, so the interface of a reply reaches it.
#[test]
fn a_source_is_the_route_then_the_reply_interface_then_the_same_subnet() {
    let target = ip("192.168.40.2");
    let [wire, radio, near] = ["10.1.1.5", "172.20.0.5", "192.168.40.7"].map(ip);
    let interfaces = [wire, radio, near];
    let tunnel = Some(ip("10.99.0.1"));
    for (routed, reply_on, address, kind) in [
        (Some(wire), Some(radio), wire, LocalSourceKind::Route),
        (tunnel, Some(radio), radio, LocalSourceKind::ReplyInterface),
        (None, Some(radio), radio, LocalSourceKind::ReplyInterface),
        (tunnel, tunnel, near, LocalSourceKind::SameSubnet),
        (None, None, near, LocalSourceKind::SameSubnet),
    ] {
        assert_eq!(
            pick_source(target, routed, reply_on, &interfaces, Lan),
            Ok(LocalSource { address, kind })
        );
    }
}

/// Own rule: no guess when nothing fits, and no source that is not ours.
#[test]
fn without_an_own_interface_there_is_no_source() {
    let target = ip("192.168.40.2");
    // The third number differs, so this is another /24.
    let interfaces = [ip("192.168.41.7"), ip("203.0.113.9")];
    for candidate in [None, Some(ip("192.168.40.9")), Some(ip("203.0.113.9"))] {
        assert_eq!(
            pick_source(target, candidate, candidate, &interfaces, Lan),
            Err(PolicyError::RouteNotLocal)
        );
    }
    assert_eq!(
        pick_source(target, None, None, &[], Lan),
        Err(PolicyError::RouteNotLocal)
    );
}

/// Own rule: the scope of the target comes before any choice.
#[test]
fn a_target_outside_the_scope_has_no_source_at_all() {
    let own = ip("203.0.113.9");
    assert_eq!(
        pick_source(ip("203.0.113.10"), Some(own), Some(own), &[own], Lan),
        Err(PolicyError::AddressNotAllowed)
    );
}
