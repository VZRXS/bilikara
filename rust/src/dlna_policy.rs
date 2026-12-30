// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Protocol rules for finding and controlling a UPnP media renderer: local
//! addresses, announcements, device descriptions, SOAP messages and XML limits.
//! Pure functions of their arguments: no sockets, clocks, state or other I/O.

mod address;
mod announcement;
mod description;
mod element;
mod message;

pub use address::{AddressScope, LocalSource, local_url, local_web_url, own_address, pick_source};
pub use announcement::{Announcement, announced_at, device_udn, read_notify, read_search_reply};
pub use description::{RENDERER_DEVICE, read_description, read_description_observed};
pub use message::{
    FALLBACK_PROTOCOL_INFO, action_request, live_protocol_info, media_item, transport_state,
    validate_soap_response,
};

use address::is_shared;
use element::{is_named, text_of};
use message::{response_fields, with_reply};
use roxmltree::Document;
use std::time::Duration;
use url::Url;

pub const MAX_XML_BYTES: usize = 1024 * 1024;
pub const MAX_DESCRIPTION_BYTES: usize = MAX_XML_BYTES;
pub const MAX_SOAP_BYTES: usize = 64 * 1024;
pub const MAX_SSDP_BYTES: usize = 16 * 1024;
pub const MAX_XML_DEPTH: usize = 64;
pub const MAX_XML_NODES: u32 = 8192;
pub const AV_TRANSPORT: &str = "urn:schemas-upnp-org:service:AVTransport:";
pub const CONNECTION_MANAGER: &str = "urn:schemas-upnp-org:service:ConnectionManager:";
pub const RENDERING_CONTROL: &str = "urn:schemas-upnp-org:service:RenderingControl:";

/// Stable policy codes; adapters may attach transport facts without raw XML.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyError {
    InvalidUrl,
    AddressNotAllowed,
    ExternalControl,
    InvalidXml,
    TooLarge,
    TooDeep,
    NotRenderer,
    MissingAvTransport,
    InvalidService,
    AdvertisementSourceMismatch,
    RouteNotLocal,
    InvalidSoap,
    SoapFault(Option<u32>),
    InvalidTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalSourceKind {
    Route,
    ReplyInterface,
    SameSubnet,
    Explicit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorClass {
    Lebo,
    Dolphinstar,
    Generic,
}

impl VendorClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lebo => "lebo",
            Self::Dolphinstar => "dolphinstar",
            Self::Generic => "generic",
        }
    }
}

/// Classification is advisory: never an admission or capability check.
pub fn vendor_class(fields: &[&str]) -> VendorClass {
    let fields: Vec<_> = fields.iter().map(|s| s.to_lowercase()).collect();
    if fields
        .iter()
        .any(|s| ["hpplay", "lebo", "乐播"].iter().any(|key| s.contains(key)))
    {
        VendorClass::Lebo
    } else if fields.iter().any(|s| {
        ["dolphinstar", "chunk.cn", "purek", "纯k", "海豚星空"]
            .iter()
            .any(|key| s.contains(key))
    }) {
        VendorClass::Dolphinstar
    } else {
        VendorClass::Generic
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceEndpoint {
    pub service_type: String,
    pub control_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RendererDescription {
    pub id: String,
    pub name: String,
    pub location: String,
    pub av_transport: ServiceEndpoint,
    pub connection_manager: Option<ServiceEndpoint>,
    pub rendering_control: Option<ServiceEndpoint>,
    pub manufacturer: String,
    pub model_name: String,
    pub model_description: String,
    pub vendor_class: VendorClass,
}

pub fn service_version(kind: &str, prefix: &str) -> Option<u32> {
    kind.strip_prefix(prefix)?.parse().ok().filter(|&v| v > 0)
}

/// Only coarse address classes and parser positions can cross the trace boundary.
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct DescriptionFailure {
    pub xml_line: Option<u32>,
    pub xml_column: Option<u32>,
    pub control_address_class: Option<&'static str>,
    pub control_port_same: Option<bool>,
}
impl DescriptionFailure {
    pub fn control(&mut self, base: &Url, control: Option<&Url>) {
        let address = control.and_then(Url::host);
        self.control_address_class = Some(match address {
            Some(url::Host::Ipv4(ip)) if ip.is_loopback() => "loopback",
            Some(url::Host::Ipv4(ip)) if ip.is_unspecified() => "unspecified",
            Some(url::Host::Ipv4(ip)) if matches!(base.host(), Some(url::Host::Ipv4(other)) if ip.octets()[..3] == other.octets()[..3]) => {
                "same_subnet_24"
            }
            Some(url::Host::Ipv4(ip)) if ip.is_private() || ip.is_link_local() || is_shared(ip) => {
                "other_private"
            }
            Some(url::Host::Ipv6(ip)) if ip.is_loopback() => "loopback",
            Some(url::Host::Ipv6(ip)) if ip.is_unspecified() => "unspecified",
            Some(url::Host::Ipv6(ip)) if ip.is_unique_local() || ip.is_unicast_link_local() => {
                "other_private"
            }
            Some(url::Host::Ipv4(_) | url::Host::Ipv6(_)) => "public",
            _ => "unknown",
        });
        self.control_port_same = base
            .port_or_known_default()
            .zip(control.and_then(Url::port_or_known_default))
            .map(|(a, b)| a == b);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryMode {
    File,
    Live,
}

pub fn content_features(mode: DeliveryMode, converted: bool) -> String {
    let op = if mode == DeliveryMode::File {
        "01"
    } else {
        "00"
    };
    let ci = u8::from(mode == DeliveryMode::File && converted);
    format!("DLNA.ORG_OP={op};DLNA.ORG_CI={ci};DLNA.ORG_FLAGS=01700000000000000000000000000000")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileMetadata {
    pub size: u64,
    pub duration: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoapAction {
    GetProtocolInfo,
    SetDeviceAuthorization,
    Stop,
    SetAVTransportURI,
    Play,
    Pause,
    Seek,
    GetTransportInfo,
    GetMediaInfo,
    GetPositionInfo,
    SetNextAVTransportURI,
    GetVolume,
    SetVolume,
}

impl SoapAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GetProtocolInfo => "GetProtocolInfo",
            Self::SetDeviceAuthorization => "SetDeviceAuthorization",
            Self::Stop => "Stop",
            Self::SetAVTransportURI => "SetAVTransportURI",
            Self::Play => "Play",
            Self::Pause => "Pause",
            Self::Seek => "Seek",
            Self::GetTransportInfo => "GetTransportInfo",
            Self::GetMediaInfo => "GetMediaInfo",
            Self::GetPositionInfo => "GetPositionInfo",
            Self::SetNextAVTransportURI => "SetNextAVTransportURI",
            Self::GetVolume => "GetVolume",
            Self::SetVolume => "SetVolume",
        }
    }
}

/// Shared network XML entry point: at most 1 MiB, 64 levels and 8192 nodes.
/// Callers may impose smaller budgets (for example, SOAP's 64 KiB limit).
/// B8 bounds ported from bilikara-next integration 3057fb7 (7061f1f).
pub fn bounded_xml(source: &str, limit: usize) -> Result<Document<'_>, PolicyError> {
    bounded_xml_observed(source, limit, &mut DescriptionFailure::default())
}

pub fn bounded_xml_observed<'a>(
    source: &'a str,
    limit: usize,
    facts: &mut DescriptionFailure,
) -> Result<Document<'a>, PolicyError> {
    if source.len() > limit.min(MAX_XML_BYTES) {
        return Err(PolicyError::TooLarge);
    }
    check_xml_depth(source).map_err(|(code, offset)| {
        let before = &source[..offset];
        facts.xml_line = Some(1 + before.bytes().filter(|&b| b == b'\n').count() as u32);
        facts.xml_column = Some(
            1 + before
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count() as u32,
        );
        code
    })?;
    Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES,
        },
    )
    .map_err(|error| {
        let pos = error.pos();
        facts.xml_line = Some(pos.row);
        facts.xml_column = Some(pos.col);
        PolicyError::InvalidXml
    })
}

/// roxmltree 0.20 descends recursively. Bound nesting before it sees any XML,
/// including malformed input. This scanner is iterative and allocates nothing;
/// roxmltree still performs all XML/name/namespace validation afterwards.
fn check_xml_depth(source: &str) -> Result<(), (PolicyError, usize)> {
    let bytes = source.as_bytes();
    let mut cursor = 0;
    let mut depth = 0_usize;
    while let Some(offset) = bytes[cursor..].iter().position(|&byte| byte == b'<') {
        cursor += offset;
        let tail = &bytes[cursor..];
        let marker = if tail.starts_with(b"<!--") {
            Some((&b"-->"[..], 4))
        } else if tail.starts_with(b"<![CDATA[") {
            Some((&b"]]>"[..], 9))
        } else if tail.starts_with(b"<?") {
            Some((&b"?>"[..], 2))
        } else {
            None
        };
        if let Some((end, prefix)) = marker {
            let length = tail[prefix..]
                .windows(end.len())
                .position(|part| part == end)
                .ok_or((PolicyError::InvalidXml, cursor))?;
            cursor += prefix + length + end.len();
            continue;
        }
        // DTDs/entities already are disabled in roxmltree. Reject declarations
        // here too, so none can obscure the depth preflight's token boundaries.
        if tail.starts_with(b"<!") {
            return Err((PolicyError::InvalidXml, cursor));
        }
        let closing = tail.starts_with(b"</");
        if !closing {
            depth += 1;
            if depth > MAX_XML_DEPTH {
                return Err((PolicyError::TooDeep, cursor));
            }
        }
        let mut end = cursor + 1;
        let mut quote = None;
        let mut self_closing = false;
        loop {
            let byte = *bytes
                .get(end)
                .ok_or((PolicyError::InvalidXml, bytes.len()))?;
            // B8: raw '<' is invalid even inside a quoted attribute. Encoded
            // '&lt;' remains valid and cannot hide markup from the preflight.
            if byte == b'<' {
                return Err((PolicyError::InvalidXml, end));
            }
            if let Some(delimiter) = quote {
                if byte == delimiter {
                    quote = None;
                }
            } else if matches!(byte, b'\'' | b'"') {
                quote = Some(byte);
                self_closing = false;
            } else if byte == b'>' {
                break;
            } else {
                self_closing = byte == b'/';
            }
            end += 1;
        }
        if closing || self_closing {
            depth = depth
                .checked_sub(1)
                .ok_or((PolicyError::InvalidXml, cursor))?;
        }
        cursor = end + 1;
    }
    if depth != 0 {
        return Err((PolicyError::InvalidXml, bytes.len()));
    }
    Ok(())
}

/// The standard receiver acknowledges pairing with a private UUID. Validate
/// its presence without copying the value into the session or diagnostics.
pub fn validate_pairing_response(source: &str) -> Result<(), PolicyError> {
    pairing_uuid(source).map(drop)
}

/// Private identity for an in-memory comparison with the subsequent description.
pub fn pairing_uuid(source: &str) -> Result<String, PolicyError> {
    with_reply(source, SoapAction::SetDeviceAuthorization, |reply| {
        if reply.tag_name().namespace() != Some("urn:schemas-upnp-org:service:ConnectionManager:1")
        {
            return None;
        }
        reply
            .children()
            .filter(|field| is_named(*field, "Uuid"))
            .map(text_of)
            .find(|uuid| {
                uuid.strip_prefix("uuid:")
                    .is_some_and(|id| !id.is_empty() && !id.contains(char::is_whitespace))
            })
    })?
    .ok_or(PolicyError::InvalidSoap)
}

/// Raw receiver input for immediate comparison. Never include it in diagnostics.
pub fn parse_current_uri(source: &str) -> Result<String, PolicyError> {
    response_fields(source, SoapAction::GetMediaInfo)?
        .into_iter()
        .find(|(name, _)| name == "CurrentURI")
        .map(|(_, value)| value)
        .ok_or(PolicyError::InvalidSoap)
}

pub fn parse_sink_protocol_info(source: &str) -> Result<Vec<String>, PolicyError> {
    let fields = response_fields(source, SoapAction::GetProtocolInfo)?;
    Ok(fields
        .iter()
        .find(|(name, _)| name == "Sink")
        .map(|(_, value)| {
            value
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

pub fn parse_volume(source: &str) -> Result<u8, PolicyError> {
    response_fields(source, SoapAction::GetVolume)?
        .into_iter()
        .find(|(name, _)| name == "CurrentVolume")
        .and_then(|(_, value)| value.parse::<u8>().ok())
        .filter(|value| *value <= 100)
        .ok_or(PolicyError::InvalidSoap)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportState {
    Playing,
    Paused,
    Transitioning,
    Stopped,
    NoMedia,
    Unknown,
}

/// `CurrentTransportStatus`: a receiver that accepted an address and then
/// could not play it often says so only here.
pub fn transport_error(source: &str) -> bool {
    response_fields(source, SoapAction::GetTransportInfo).is_ok_and(|fields| {
        fields.iter().any(|(name, value)| {
            name == "CurrentTransportStatus" && value.eq_ignore_ascii_case("ERROR_OCCURRED")
        })
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionInfo {
    pub position: Option<Duration>,
    pub duration: Option<Duration>,
    /// Unlike an omitted or NOT_IMPLEMENTED duration, this was malformed.
    pub invalid_duration: bool,
}

/// The receiver's address is comparison-only. It must not be fetched or logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrackRelation {
    Same,
    Alias,
    Different,
    #[default]
    Unknown,
}

impl TrackRelation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Alias => "alias",
            Self::Different => "different",
            Self::Unknown => "unknown",
        }
    }
}

/// Kept solely by the output that owns this SetURI. No serialization or raw accessor.
#[derive(Clone, PartialEq, Eq)]
pub struct TrackAlias(Vec<u8>);

impl std::fmt::Debug for TrackAlias {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TrackAlias(<private>)")
    }
}

// Avoid URL parsers that also remove dot segments, change backslashes to
// slashes or rewrite a query. Only HTTP(S) has a default port here.
fn track_key(uri: &str) -> Vec<u8> {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return uri.as_bytes().to_vec();
    };
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "http" => ":80",
        "https" => ":443",
        _ => return uri.as_bytes().to_vec(),
    };
    let (authority, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if authority.is_empty() || authority.contains(['@', '\\']) {
        return uri.as_bytes().to_vec();
    }
    let host = authority.strip_suffix(default_port).unwrap_or(authority);
    let mut key = scheme.to_ascii_lowercase().into_bytes();
    key.extend_from_slice(b"://");
    for (part, fold) in [(host, true), (tail, false)] {
        let mut bytes = part.as_bytes();
        while let Some((&b, next)) = bytes.split_first() {
            bytes = next;
            let mut value = b;
            if b == b'%' {
                let [hi, lo, rest @ ..] = bytes else {
                    return uri.as_bytes().to_vec();
                };
                let (Some(h), Some(l)) = ((*hi as char).to_digit(16), (*lo as char).to_digit(16))
                else {
                    return uri.as_bytes().to_vec();
                };
                value = (h * 16 + l) as u8;
                bytes = rest;
                if !(value.is_ascii_alphanumeric() || b"-._~".contains(&value)) {
                    key.extend([b'%', hi.to_ascii_uppercase(), lo.to_ascii_uppercase()]);
                    continue;
                }
            }
            key.push(if fold {
                value.to_ascii_lowercase()
            } else {
                value
            });
        }
    }
    key
}

fn reported_track(source: &str) -> Option<Vec<u8>> {
    let fields = response_fields(source, SoapAction::GetPositionInfo).ok()?;
    let uri = fields.iter().find(|(key, _)| key == "TrackURI")?.1.trim();
    (!uri.is_empty() && !uri.eq_ignore_ascii_case("NOT_IMPLEMENTED")).then(|| track_key(uri))
}

/// Only a confirmed start may supply this one observation. A missing or
/// matching value closes the opportunity just like a different one.
pub fn start_alias(source: &str, published: &str) -> Option<TrackAlias> {
    let uri = reported_track(source)?;
    (uri != track_key(published)).then_some(TrackAlias(uri))
}

pub fn track_relation(source: &str, published: &str) -> TrackRelation {
    track_relation_with_alias(source, published, None)
}

pub fn track_relation_with_alias(
    source: &str,
    published: &str,
    alias: Option<&TrackAlias>,
) -> TrackRelation {
    match reported_track(source) {
        None => TrackRelation::Unknown,
        Some(uri) if uri == track_key(published) => TrackRelation::Same,
        Some(uri) if alias.is_some_and(|a| a.0 == uri) => TrackRelation::Alias,
        Some(_) => TrackRelation::Different,
    }
}

/// Whose media a receiver plays instead of ours, without saying which. An
/// address of its own is often the screen it shows while nothing plays.
pub fn other_track_place(source: &str, receiver: &str) -> Option<&'static str> {
    let uri = String::from_utf8(reported_track(source)?).ok()?;
    let host = |uri: &str| {
        let (scheme, rest) = uri.split_once("://")?;
        if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
            return None;
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = rest[..end].rsplit('@').next()?;
        let name = match authority.strip_prefix('[') {
            Some(v6) => v6.split(']').next()?,
            None => authority.split(':').next()?,
        };
        (!name.is_empty()).then(|| name.to_ascii_lowercase())
    };
    let Some(name) = host(&uri) else {
        return Some("no_web_address");
    };
    if host(receiver).is_some_and(|own| own == name) {
        return Some("receiver");
    }
    Some(match name.parse::<std::net::IpAddr>() {
        Ok(ip) if ip.is_loopback() => "receiver",
        Ok(std::net::IpAddr::V4(ip)) if ip.is_private() || ip.is_link_local() => "local_network",
        Ok(std::net::IpAddr::V6(ip)) if ip.is_unique_local() || ip.is_unicast_link_local() => {
            "local_network"
        }
        _ => "internet",
    })
}

pub fn parse_position_info(source: &str) -> Result<PositionInfo, PolicyError> {
    let fields = response_fields(source, SoapAction::GetPositionInfo)?;
    let time = |key| {
        fields
            .iter()
            .find(|(name, _)| name == key)
            // DpsPlayer reports a bare zero before playback and after EOF.
            .map(|(_, value)| {
                if value == "0" {
                    Ok(Some(Duration::ZERO))
                } else {
                    parse_upnp_time(value)
                }
            })
            .unwrap_or(Ok(None))
    };
    // Live receivers can return a broken duration alongside a useful clock.
    let position = time("RelTime")?;
    let (duration, invalid_duration) = match time("TrackDuration") {
        Ok(value) => (value, false),
        Err(PolicyError::InvalidTime) if position.is_some() => (None, true),
        Err(error) => return Err(error),
    };
    Ok(PositionInfo {
        position,
        duration,
        invalid_duration,
    })
}

/// Empty and NOT_IMPLEMENTED are valid unavailable values, not zero positions.
pub fn parse_upnp_time(value: &str) -> Result<Option<Duration>, PolicyError> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("NOT_IMPLEMENTED") {
        return Ok(None);
    }
    let parts: Vec<_> = value.split(':').collect();
    if parts.len() != 3 {
        return Err(PolicyError::InvalidTime);
    }
    let number = |s: &str| -> Result<u64, PolicyError> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(PolicyError::InvalidTime);
        }
        s.parse().map_err(|_| PolicyError::InvalidTime)
    };
    let hours = number(parts[0])?;
    let minutes = number(parts[1])?;
    let (seconds, fraction) = parts[2]
        .split_once('.')
        .map_or((parts[2], None), |(s, f)| (s, Some(f)));
    let seconds = number(seconds)?;
    if parts[1].len() != 2
        || seconds >= 60
        || minutes >= 60
        || parts[2].split('.').next().unwrap_or_default().len() != 2
    {
        return Err(PolicyError::InvalidTime);
    }
    let millis = match fraction {
        Some(fraction) if (1..=3).contains(&fraction.len()) => {
            number(fraction)? * 10_u64.pow(3 - fraction.len() as u32)
        }
        Some(_) => return Err(PolicyError::InvalidTime),
        None => 0,
    };
    let total = hours
        .checked_mul(3600)
        .and_then(|v| v.checked_add(minutes * 60 + seconds))
        .ok_or(PolicyError::InvalidTime)?;
    Ok(Some(Duration::new(total, (millis * 1_000_000) as u32)))
}

pub fn format_upnp_time(value: Duration) -> String {
    let seconds = value.as_secs();
    let base = format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if value.subsec_millis() == 0 {
        base
    } else {
        format!("{base}.{:03}", value.subsec_millis())
    }
}

#[cfg(test)]
#[path = "dlna_policy_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "dlna_policy_xml_tests.rs"]
mod xml_tests;
