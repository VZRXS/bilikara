// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The messages of control: requests, replies, media metadata and formats.

use super::element::{is_named, text_of};
use super::{
    FileMetadata, MAX_SOAP_BYTES, PolicyError, SoapAction, TransportState, bounded_xml,
    format_upnp_time,
};
use roxmltree::Node;

/// For receivers that do not say what they play. The registered name of
/// MPEG-TS, and no claim that we cannot prove.
pub const FALLBACK_PROTOCOL_INFO: &str = "http-get:*:video/MP2T:*";

/// Names for MPEG-TS in packets of 188 bytes, the clearest group first: the
/// registered one, spellings that receivers made up, and the general MPEG type,
/// which also covers program streams. `video/vnd.dlna.mpeg-tts` is missing on
/// purpose: its packets have 192 bytes.
const LIVE_TYPES: [&[&str]; 3] = [
    &["video/mp2t"],
    &[
        "video/mpegts",
        "video/x-mpegts",
        "video/mpeg-ts",
        "video/mpeg_ts",
    ],
    &["video/mpeg", "video/x-mpeg"],
];

/// The protocolInfo for our live stream, in the receiver's own spelling where
/// it lists a type that fits. The fourth field stays open: we promise no
/// profile and do not repeat the receiver's.
pub fn live_protocol_info(sink_entries: &[String]) -> String {
    sink_entries
        .iter()
        .filter_map(|entry| live_type(entry))
        .min_by_key(|(rank, _)| *rank)
        .map_or_else(
            || FALLBACK_PROTOCOL_INFO.to_owned(),
            |(_, kind)| format!("http-get:*:{kind}:*"),
        )
}

/// Rank and spelling of the type in one entry, if our stream fits it.
fn live_type(entry: &str) -> Option<(usize, &str)> {
    let mut fields = entry.splitn(4, ':').map(str::trim);
    let (protocol, network, kind, info) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    if !protocol.eq_ignore_ascii_case("http-get") || network != "*" || excludes_plain_ts(info) {
        return None;
    }
    let rank = LIVE_TYPES
        .iter()
        .position(|names| names.iter().any(|name| kind.eq_ignore_ascii_case(name)))?;
    Some((rank, kind))
}

/// A profile that names another container, or MPEG-TS with a time stamp before
/// each packet (the ending `_T`).
fn excludes_plain_ts(info: &str) -> bool {
    info.split(';')
        .filter_map(|part| part.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("DLNA.ORG_PN"))
        .is_some_and(|(_, profile)| {
            let profile = profile.trim().to_ascii_uppercase();
            profile.ends_with("_T") || !profile.split('_').any(|part| part == "TS")
        })
}

/// DIDL-Lite for one video. Size and duration are only known for a file.
pub fn media_item(
    uri: &str,
    title: &str,
    protocol_info: &str,
    file: Option<FileMetadata>,
) -> String {
    let file = file.map_or_else(String::new, |file| {
        format!(
            " size=\"{}\" duration=\"{}\"",
            file.size,
            format_upnp_time(file.duration)
        )
    });
    let [uri, title, protocol_info] = [uri, title, protocol_info].map(|text| {
        // A title comes from a website and may contain anything.
        escape(&text.chars().filter(|c| is_xml_char(*c)).collect::<String>())
    });
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
         <item id=\"1\" parentID=\"0\" restricted=\"1\">\
         <dc:title>{title}</dc:title>\
         <upnp:class>object.item.videoItem</upnp:class>\
         <res protocolInfo=\"{protocol_info}\"{file}>{uri}</res>\
         </item></DIDL-Lite>"
    )
}

/// The body of one call. The arguments keep their order, which is part of the
/// action's definition.
pub fn action_request(
    service_type: &str,
    action: SoapAction,
    arguments: &[(&str, &str)],
) -> Result<String, PolicyError> {
    let mut fields = String::new();
    for (name, value) in arguments {
        // Leaving a character out would send another value than the one asked for.
        if !is_simple_name(name) || !value.chars().all(is_xml_char) {
            return Err(PolicyError::InvalidSoap);
        }
        fields.push_str(&format!("<{name}>{}</{name}>", escape(value)));
    }
    if !service_type.chars().all(is_xml_char) {
        return Err(PolicyError::InvalidSoap);
    }
    let service_type = escape(service_type);
    let action = action.as_str();
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{service_type}\">{fields}</u:{action}></s:Body>\
         </s:Envelope>"
    ))
}

/// Hands the reply to `action` to `read`. Whatever is no such reply is an
/// error, so a caller never sees a fault as a result.
pub(super) fn with_reply<T>(
    source: &str,
    action: SoapAction,
    read: impl FnOnce(Node<'_, '_>) -> T,
) -> Result<T, PolicyError> {
    let document = bounded_xml(source, MAX_SOAP_BYTES)?;
    let envelope = Some(document.root_element()).filter(|root| is_named(*root, "Envelope"));
    let body = envelope
        .and_then(|envelope| envelope.children().find(|part| is_named(*part, "Body")))
        .ok_or(PolicyError::InvalidSoap)?;
    // The fault counts, not the HTTP status: some receivers send it with 200.
    // A result beside it would contradict it.
    if let Some(fault) = body.children().find(|entry| is_named(*entry, "Fault")) {
        return Err(PolicyError::SoapFault(error_code(fault)));
    }
    let expected = format!("{}Response", action.as_str());
    body.children()
        .find(|entry| is_named(*entry, &expected))
        .map(read)
        .ok_or(PolicyError::InvalidSoap)
}

/// The number that UPnP puts into the detail of a fault. Where exactly does not
/// matter, because nothing else there has this name.
fn error_code(fault: Node<'_, '_>) -> Option<u32> {
    fault
        .descendants()
        .filter(|node| is_named(*node, "errorCode"))
        .find_map(|node| text_of(node).parse().ok())
}

pub fn validate_soap_response(source: &str, action: SoapAction) -> Result<(), PolicyError> {
    with_reply(source, action, |_| ())
}

/// Names and trimmed values of the reply, in its order.
pub(super) fn response_fields(
    source: &str,
    action: SoapAction,
) -> Result<Vec<(String, String)>, PolicyError> {
    with_reply(source, action, |reply| {
        reply
            .children()
            .filter(Node::is_element)
            .map(|field| (field.tag_name().name().to_owned(), text_of(field)))
            .collect()
    })
}

/// `RECORDING` is a standard value too, but no state of playback.
pub fn transport_state(source: &str) -> Result<TransportState, PolicyError> {
    let (_, state) = response_fields(source, SoapAction::GetTransportInfo)?
        .into_iter()
        .find(|(name, _)| name == "CurrentTransportState")
        .ok_or(PolicyError::InvalidSoap)?;
    Ok(match state.to_ascii_uppercase().as_str() {
        "PLAYING" => TransportState::Playing,
        "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => TransportState::Paused,
        "TRANSITIONING" => TransportState::Transitioning,
        "STOPPED" => TransportState::Stopped,
        "NO_MEDIA_PRESENT" => TransportState::NoMedia,
        _ => TransportState::Unknown,
    })
}

/// XML 1.0 2.2. Everything else is forbidden even as a reference.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// For text and quoted attributes alike. A parser turns line breaks and tabs
/// in an attribute into blanks, and a carriage return everywhere into a line
/// feed, unless they are written as references.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\t' => escaped.push_str("&#9;"),
            '\n' => escaped.push_str("&#10;"),
            '\r' => escaped.push_str("&#13;"),
            _ => escaped.push(c),
        }
    }
    escaped
}

/// The ASCII part of an XML name, without the colon of a prefix.
fn is_simple_name(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
