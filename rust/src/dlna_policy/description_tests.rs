// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::dlna_policy::{MAX_XML_DEPTH, VendorClass};

const LOCATION: &str = "http://192.168.40.2:49152/desc/device.xml";

fn service(kind: &str, control: &str) -> String {
    format!(
        "<service><serviceType>{kind}</serviceType><serviceId>x</serviceId><controlURL>{control}</controlURL></service>"
    )
}

fn transport(control: &str) -> String {
    service(&format!("{AV_TRANSPORT}1"), control)
}

fn device(kind: &str, fields: &str, services: &str) -> String {
    format!(
        "<device><deviceType>{kind}</deviceType>{fields}<serviceList>{services}</serviceList></device>"
    )
}

fn root(content: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\">{content}</root>"
    )
}

fn read(source: &str) -> Result<RendererDescription, PolicyError> {
    read_description(source, LOCATION, "", "", AddressScope::Lan)
}

fn with_services(services: &str) -> Result<RendererDescription, PolicyError> {
    read(&root(&device(RENDERER_DEVICE, "", services)))
}

fn control(base: &str, control: &str) -> Result<String, PolicyError> {
    let device = device(RENDERER_DEVICE, "", &transport(control));
    read(&root(&format!("{base}{device}"))).map(|found| found.av_transport.control_url)
}

/// UDA 1.1 2.3, all elements that are used.
#[test]
fn a_complete_description_is_read_and_trimmed() {
    let fields = "<friendlyName>\n  客厅 &amp; Sofa </friendlyName><manufacturer> Example Works </manufacturer><modelName>Sofa 2</modelName><modelDescription>A screen</modelDescription><UDN> uuid:SOFA-1 </UDN>";
    let services = [
        transport(" /av/control "),
        service(&format!("{CONNECTION_MANAGER}1"), "/cm/control"),
        service(&format!("{RENDERING_CONTROL}1"), "rc/control"),
        service("urn:example-com:service:Sofa:1", "http://203.0.113.9/x"),
    ]
    .concat();
    let found = read(&root(&device(RENDERER_DEVICE, fields, &services))).unwrap();
    let endpoint = |kind: &str, url: &str| ServiceEndpoint {
        service_type: format!("{kind}1"),
        control_url: format!("http://192.168.40.2:49152{url}"),
    };
    assert_eq!(
        found,
        RendererDescription {
            id: "uuid:sofa-1".into(),
            name: "客厅 & Sofa".into(),
            location: LOCATION.into(),
            av_transport: endpoint(AV_TRANSPORT, "/av/control"),
            connection_manager: Some(endpoint(CONNECTION_MANAGER, "/cm/control")),
            rendering_control: Some(endpoint(RENDERING_CONTROL, "/desc/rc/control")),
            manufacturer: "Example Works".into(),
            model_name: "Sofa 2".into(),
            model_description: "A screen".into(),
            vendor_class: VendorClass::Generic,
        }
    );
}

/// UDA 1.1 2.3, deviceType: any version of the standard type.
#[test]
fn only_a_media_renderer_of_any_version_counts() {
    for version in ["1", "2", "3", "17"] {
        let kind = format!(" urn:schemas-upnp-org:device:MediaRenderer:{version} ");
        assert!(read(&root(&device(&kind, "", &transport("/c")))).is_ok());
    }
    for kind in [
        "urn:schemas-upnp-org:device:MediaServer:1",
        "urn:schemas-upnp-org:device:MediaRenderer:",
        "urn:schemas-upnp-org:device:MediaRenderer:0",
        "urn:schemas-upnp-org:device:MediaRenderer:x",
        "urn:example-com:device:MediaRenderer:1",
        "",
    ] {
        assert_eq!(
            read(&root(&device(kind, "", &transport("/c")))),
            Err(PolicyError::NotRenderer),
            "{kind}"
        );
    }
    assert_eq!(read(&root("")), Err(PolicyError::NotRenderer));
    assert_eq!(
        read("<html><body>Hi</body></html>"),
        Err(PolicyError::NotRenderer)
    );
}

/// UDA 1.1 2.3, deviceList: the renderer may be embedded. Name, identity and
/// services are then its own and not those of the device around it.
#[test]
fn an_embedded_renderer_is_found_with_its_own_fields() {
    let inner = device(
        RENDERER_DEVICE,
        "<friendlyName>Screen</friendlyName><UDN>uuid:screen</UDN>",
        &transport("/screen"),
    );
    let outer = format!(
        "<device><deviceType>urn:schemas-upnp-org:device:Basic:1</deviceType><friendlyName>Box</friendlyName><UDN>uuid:box</UDN><serviceList>{}</serviceList><deviceList>{inner}</deviceList></device>",
        transport("/box")
    );
    let found = read(&root(&outer)).unwrap();
    assert_eq!(
        (found.name.as_str(), found.id.as_str()),
        ("Screen", "uuid:screen")
    );
    assert!(found.av_transport.control_url.ends_with("/screen"));

    let bare = format!(
        "<device><deviceType>{RENDERER_DEVICE}</deviceType><deviceList>{}</deviceList></device>",
        device("urn:example-com:device:Box:1", "", &transport("/box"))
    );
    assert_eq!(read(&root(&bare)), Err(PolicyError::MissingAvTransport));
}

/// Namespaces in XML 1.0 4: a prefix is only an abbreviation. Receivers also
/// declare a wrong namespace or none.
#[test]
fn namespaces_and_prefixes_do_not_matter() {
    let plain = root(&device(RENDERER_DEVICE, "", &transport("/c")));
    let expected = read(&plain);
    assert!(expected.is_ok());
    for namespace in [
        "",
        " xmlns=\"urn:example\"",
        " xmlns=\"urn:schemas-upnp-org:device-1-0\"",
    ] {
        let source = plain.replace(" xmlns=\"urn:schemas-upnp-org:device-1-0\"", namespace);
        assert_eq!(read(&source), expected);
    }
    let prefixed = plain
        .replace("xmlns=", "xmlns:p=")
        .replace("</", "</p:")
        .replace("<root", "<p:root")
        .replace("<device", "<p:device")
        .replace("<service", "<p:service")
        .replace("<controlURL", "<p:controlURL");
    assert_eq!(read(&prefixed), expected);
}

/// XML 1.0 2.5 and 2.7: comments are no text, CDATA is.
#[test]
fn a_text_may_be_split_by_comments_and_cdata() {
    let fields = "<friendlyName>So<!-- - -->fa <![CDATA[<2>]]></friendlyName>";
    let found = read(&root(&device(RENDERER_DEVICE, fields, &transport("/c")))).unwrap();
    assert_eq!(found.name, "Sofa <2>");
}

/// UDA 1.1 1.2.2 and 2.3, serviceType: higher versions stay compatible.
#[test]
fn the_highest_version_with_a_control_address_is_used() {
    let versions = |list: &[(&str, &str)]| {
        let services: String = list
            .iter()
            .map(|(version, control)| service(&format!("{AV_TRANSPORT}{version}"), control))
            .collect();
        with_services(&services).map(|found| {
            let url = found.av_transport.control_url;
            let path = url
                .trim_start_matches("http://192.168.40.2:49152")
                .to_owned();
            (found.av_transport.service_type, path)
        })
    };
    let expected =
        |version: &str, path: &str| Ok((format!("{AV_TRANSPORT}{version}"), path.into()));
    assert_eq!(
        versions(&[("1", "/one"), ("3", "/three"), ("2", "/two")]),
        expected("3", "/three")
    );
    assert_eq!(
        versions(&[("1", "/one"), ("3", " "), ("2", "/two")]),
        expected("2", "/two")
    );
    assert_eq!(
        versions(&[("2", "/first"), ("2", "/second")]),
        expected("2", "/first")
    );
    assert_eq!(
        versions(&[("0", "/zero"), ("x", "/x"), ("1", "/one")]),
        expected("1", "/one")
    );
    assert_eq!(
        versions(&[("1", ""), ("2", "")]),
        Err(PolicyError::MissingAvTransport)
    );
}

/// UDA 1.1 2.3: a service may be absent. Without AVTransport nothing plays.
#[test]
fn only_av_transport_is_required() {
    let found = with_services(&transport("/c")).unwrap();
    assert_eq!(found.connection_manager, None);
    assert_eq!(found.rendering_control, None);
    let others = service(&format!("{CONNECTION_MANAGER}1"), "/cm")
        + &service(&format!("{RENDERING_CONTROL}1"), "/rc");
    assert_eq!(with_services(&others), Err(PolicyError::MissingAvTransport));
    assert_eq!(with_services(""), Err(PolicyError::MissingAvTransport));
    let silent = transport("/c") + &service(&format!("{CONNECTION_MANAGER}1"), "");
    assert_eq!(with_services(&silent).unwrap().connection_manager, None);
}

/// RFC 3986 5.4.1, the kinds of references a description can contain.
#[test]
fn control_addresses_are_resolved_against_the_location() {
    for (reference, expected) in [
        ("/control", "/control"),
        ("control", "/desc/control"),
        ("./control", "/desc/control"),
        ("../control", "/control"),
        ("a/b?c=1&amp;d=x:y", "/desc/a/b?c=1&d=x:y"),
        ("?c=1", "/desc/device.xml?c=1"),
        ("//192.168.40.2:49152/control", "/control"),
        ("http://192.168.40.2:49152/control", "/control"),
        ("HTTP://192.168.40.2:49152/control", "/control"),
    ] {
        assert_eq!(
            control("", reference),
            Ok(format!("http://192.168.40.2:49152{expected}")),
            "{reference}"
        );
    }
    // Another port or scheme of the same receiver is fine.
    for url in ["http://192.168.40.2:8080/c", "https://192.168.40.2/c"] {
        assert_eq!(control("", url), Ok(url.into()));
    }
}

/// RFC 3986 4.2: such a segment needs "./" in front, which receivers omit.
#[test]
fn a_first_segment_with_a_colon_is_a_path() {
    for reference in [
        "urn:schemas-upnp-org:service:AVTransport:1/control",
        "_urn:schemas-upnp-org:service:AVTransport_control",
        "AVTransport:1",
        "uuid:sofa-1/AVTransport/control.xml?a=b",
        "upnp:control//twice",
        "1:2",
        "http:control",
    ] {
        assert_eq!(
            control("", reference),
            Ok(format!("http://192.168.40.2:49152/desc/{reference}")),
            "{reference}"
        );
        assert_eq!(
            control(
                "<URLBase>http://192.168.40.2:49152/base/</URLBase>",
                reference
            ),
            Ok(format!("http://192.168.40.2:49152/base/{reference}")),
            "{reference}"
        );
    }
}

/// UDA 1.1 2.3, last paragraphs: URLBase, if specified, else the location.
#[test]
fn a_url_base_of_the_same_origin_is_used() {
    for (base, expected) in [
        ("http://192.168.40.2:49152/base/", "/base/control"),
        ("http://192.168.40.2:49152/base", "/control"),
        ("http://192.168.40.2:49152", "/control"),
        (" http://192.168.40.2:49152/base/#top ", "/base/control"),
    ] {
        assert_eq!(
            control(&format!("<URLBase>{base}</URLBase>"), "control"),
            Ok(format!("http://192.168.40.2:49152{expected}")),
            "{base}"
        );
    }
}

/// RFC 9110 4.3.1 for the origin. Following such a base would only turn a
/// working receiver into one with foreign control addresses.
#[test]
fn a_url_base_of_another_origin_or_without_sense_is_ignored() {
    for base in [
        "",
        "/base/",
        "192.168.40.2:49152",
        "not a url",
        "http://",
        "http://192.168.40.2/base/",
        "http://192.168.40.2:49153/base/",
        "https://192.168.40.2:49152/base/",
        "http://192.168.40.3:49152/base/",
        "http://203.0.113.9:49152/base/",
        "http://me@192.168.40.2:49152/base/",
    ] {
        assert_eq!(
            control(&format!("<URLBase>{base}</URLBase>"), "control"),
            Ok("http://192.168.40.2:49152/desc/control".into()),
            "{base}"
        );
    }
}

/// Own rule: a description must not send our commands to another machine.
#[test]
fn foreign_control_addresses_are_refused_with_their_facts() {
    for (reference, error, class, same_port) in [
        (
            "http://192.168.40.3:49152/c",
            PolicyError::ExternalControl,
            "same_subnet_24",
            Some(true),
        ),
        (
            "http://10.1.1.1/c",
            PolicyError::ExternalControl,
            "other_private",
            Some(false),
        ),
        (
            "http://100.64.9.9/c",
            PolicyError::ExternalControl,
            "other_private",
            Some(false),
        ),
        (
            "http://100.128.9.9/c",
            PolicyError::AddressNotAllowed,
            "public",
            Some(false),
        ),
        (
            "//192.168.40.3/c",
            PolicyError::ExternalControl,
            "same_subnet_24",
            Some(false),
        ),
        (
            "http://203.0.113.9:49152/c",
            PolicyError::AddressNotAllowed,
            "public",
            Some(true),
        ),
        (
            "http://127.0.0.1:49152/c",
            PolicyError::AddressNotAllowed,
            "loopback",
            Some(true),
        ),
        (
            "http://sofa.local/c",
            PolicyError::AddressNotAllowed,
            "unknown",
            Some(false),
        ),
        (
            "http://192.168.40.2:0/c",
            PolicyError::InvalidUrl,
            "same_subnet_24",
            Some(false),
        ),
        (
            "/c#part",
            PolicyError::InvalidUrl,
            "same_subnet_24",
            Some(true),
        ),
        // Cannot be resolved at all.
        (
            "http://192.168.40.2:99999/c",
            PolicyError::InvalidUrl,
            "unknown",
            None,
        ),
    ] {
        for (services, name) in [
            (transport(reference), "AVTransport"),
            (
                transport("/c") + &service(&format!("{CONNECTION_MANAGER}1"), reference),
                "ConnectionManager",
            ),
            (
                transport("/c") + &service(&format!("{RENDERING_CONTROL}1"), reference),
                "RenderingControl",
            ),
        ] {
            let mut facts = DescriptionFailure::default();
            let result = read_description_observed(
                &root(&device(RENDERER_DEVICE, "", &services)),
                LOCATION,
                "",
                "",
                AddressScope::Lan,
                &mut facts,
            );
            assert_eq!(result, Err(error), "{name} {reference}");
            assert_eq!(
                facts,
                DescriptionFailure {
                    control_address_class: Some(class),
                    control_port_same: same_port,
                    ..Default::default()
                },
                "{name} {reference}"
            );
        }
    }
}

/// UDA 1.1 1.2.2: UDN and the start of the USN are the same identifier.
#[test]
fn the_identity_is_the_udn_then_the_usn_then_the_location() {
    let id = |udn: &str, usn: &str| {
        let source = root(&device(RENDERER_DEVICE, udn, &transport("/c")));
        let location = "HTTP://192.168.40.2:80/x/../device.xml";
        let found = read_description(&source, location, usn, "", AddressScope::Lan).unwrap();
        assert_eq!(found.location, "http://192.168.40.2/device.xml");
        found.id
    };
    let usn = "uuid:From-USN::upnp:rootdevice";
    assert_eq!(id("<UDN>UUID:From-XML</UDN>", usn), "uuid:from-xml");
    for udn in ["", "<UDN/>", "<UDN> </UDN>", "<UDN>uuid:</UDN>"] {
        assert_eq!(id(udn, usn), "uuid:from-usn");
        assert_eq!(id(udn, ""), "http://192.168.40.2/device.xml");
        assert_eq!(id(udn, "upnp:rootdevice"), "http://192.168.40.2/device.xml");
    }
}

/// UDA 1.1 2.3 demands a friendlyName. Without one the address is what a
/// person can still recognize.
#[test]
fn a_missing_name_is_the_host() {
    for fields in ["", "<friendlyName/>", "<friendlyName> \n </friendlyName>"] {
        let found = read(&root(&device(RENDERER_DEVICE, fields, &transport("/c")))).unwrap();
        assert_eq!(found.name, "192.168.40.2");
    }
}

/// UDA 1.1 2.3 and SERVER of 1.3.3: vendors sign in any of these fields.
#[test]
fn every_descriptive_text_reaches_the_vendor_class() {
    for tag in [
        "manufacturer",
        "modelName",
        "modelDescription",
        "friendlyName",
    ] {
        let source = root(&device(
            RENDERER_DEVICE,
            &format!("<{tag}>PureK box</{tag}>"),
            &transport("/c"),
        ));
        assert_eq!(
            read(&source).unwrap().vendor_class,
            VendorClass::Dolphinstar
        );
    }
    let plain = root(&device(RENDERER_DEVICE, "", &transport("/c")));
    let found = read_description(&plain, LOCATION, "", "Lebo/1", AddressScope::Lan).unwrap();
    assert_eq!(found.vendor_class, VendorClass::Lebo);
}

/// RFC 3986 5.1.3: the location is the base of everything else, so it comes
/// first.
#[test]
fn a_location_outside_the_scope_is_refused_before_the_text_is_read() {
    let good = root(&device(RENDERER_DEVICE, "", &transport("/c")));
    for (location, error) in [
        ("http://203.0.113.9/d.xml", PolicyError::AddressNotAllowed),
        ("http://sofa.local/d.xml", PolicyError::AddressNotAllowed),
        ("d.xml", PolicyError::InvalidUrl),
    ] {
        for source in [good.as_str(), "<broken"] {
            assert_eq!(
                read_description(source, location, "", "", AddressScope::Lan),
                Err(error)
            );
        }
    }
    let secure = "https://192.168.40.2/d.xml";
    assert!(read_description(&good, secure, "", "", AddressScope::Lan).is_ok());
}

/// The shared XML limits apply, and a report learns where the text broke.
#[test]
fn bounds_and_syntax_errors_come_from_the_shared_reader() {
    let mut facts = DescriptionFailure::default();
    let mut observed = |source: &str| {
        read_description_observed(source, LOCATION, "", "", AddressScope::Lan, &mut facts)
    };
    assert_eq!(
        observed("<root>\n  <device></root>"),
        Err(PolicyError::InvalidXml)
    );
    assert_eq!(facts.xml_line, Some(2));
    assert!(facts.xml_column.is_some());
    assert_eq!(facts.control_address_class, None);

    assert_eq!(
        read(&" ".repeat(MAX_DESCRIPTION_BYTES + 1)),
        Err(PolicyError::TooLarge)
    );
    let deep = "<a>".repeat(MAX_XML_DEPTH + 1) + &"</a>".repeat(MAX_XML_DEPTH + 1);
    assert_eq!(read(&deep), Err(PolicyError::TooDeep));
    assert_eq!(read(""), Err(PolicyError::InvalidXml));
}
