// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a device says about itself over SSDP.

use super::{AddressScope, MAX_SSDP_BYTES, PolicyError, local_url};
use std::net::Ipv4Addr;
use url::Url;

/// One spelling per device, from a USN or a UDN: `uuid:` and the identifier in
/// lower case. Empty when the text names no device, so that two devices with a
/// broken USN such as `upnp:rootdevice` are never taken for one.
pub fn device_udn(usn: &str) -> String {
    let device = usn.split("::").next().unwrap_or_default().trim();
    let identifier = match device.split_once(':') {
        Some((scheme, rest)) if scheme.trim().eq_ignore_ascii_case("uuid") => rest.trim(),
        Some(_) => "",
        // Some descriptions leave the prefix out.
        None => device,
    };
    if identifier.is_empty() {
        String::new()
    } else {
        format!("uuid:{}", identifier.to_ascii_lowercase())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Announcement {
    /// `udn` is empty when the device did not say who it is.
    Present {
        location: String,
        udn: String,
        server: String,
    },
    Gone {
        udn: String,
    },
}

/// A unicast answer to our own search.
pub fn read_search_reply(packet: &[u8]) -> Option<Announcement> {
    let message = Message::read(packet)?;
    match message.start.as_slice() {
        [b"HTTP/1.1" | b"HTTP/1.0", b"200", ..] => message.present(),
        _ => None,
    }
}

/// A multicast message that a device sent by itself.
pub fn read_notify(packet: &[u8]) -> Option<Announcement> {
    let message = Message::read(packet)?;
    if message.start.as_slice() != [&b"NOTIFY"[..], b"*", b"HTTP/1.1"] {
        return None;
    }
    // UPnP fixes the case of the value. A device that ignores it still works.
    match message.agreed("NTS")?.to_ascii_lowercase().as_str() {
        "ssdp:alive" | "ssdp:update" => message.present(),
        "ssdp:byebye" => Some(message.udn())
            .filter(|udn| !udn.is_empty())
            .map(|udn| Announcement::Gone { udn }),
        _ => None,
    }
}

/// The address to fetch the description from. UPnP does not demand that a
/// device announces only itself. We do: a packet of one machine must not make
/// us call another one.
pub fn announced_at(
    location: &str,
    sender: Ipv4Addr,
    scope: AddressScope,
) -> Result<(Url, Ipv4Addr), PolicyError> {
    let (url, address) = local_url(location, scope)?;
    if address != sender {
        return Err(PolicyError::AdvertisementSourceMismatch);
    }
    Ok((url, address))
}

/// Works on bytes: one field that is not UTF-8 must not hide the others.
struct Message<'a> {
    /// The first line, in words.
    start: Vec<&'a [u8]>,
    fields: Vec<(&'a [u8], &'a [u8])>,
}

impl<'a> Message<'a> {
    fn read(packet: &'a [u8]) -> Option<Self> {
        if packet.len() > MAX_SSDP_BYTES {
            return None;
        }
        // A datagram arrives whole or not at all. So a last line without its
        // end is complete; some devices leave out the final line ends.
        let mut lines = packet
            .split(|byte| *byte == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line));
        let start = lines
            .next()?
            .split(u8::is_ascii_whitespace)
            .filter(|word| !word.is_empty())
            .collect();
        let fields = lines
            .take_while(|line| !line.is_empty())
            .filter_map(|line| {
                let colon = line.iter().position(|byte| *byte == b':')?;
                Some((line[..colon].trim_ascii(), line[colon + 1..].trim_ascii()))
            })
            .collect();
        Some(Self { start, fields })
    }

    fn values(&self, name: &str) -> impl Iterator<Item = &'a [u8]> {
        self.fields
            .iter()
            .filter(move |(field, _)| field.eq_ignore_ascii_case(name.as_bytes()))
            .map(|(_, value)| *value)
    }

    /// A field that must be there once. Repeating the same value is harmless,
    /// two different ones leave no way to tell which is meant.
    fn agreed(&self, name: &str) -> Option<&'a str> {
        let mut values = self.values(name);
        let first = values.next().filter(|value| !value.is_empty())?;
        if values.any(|value| value != first) {
            return None;
        }
        std::str::from_utf8(first).ok()
    }

    /// Empty without a USN, and also when several name different devices.
    fn udn(&self) -> String {
        let mut devices = self
            .values("USN")
            .map(|usn| std::str::from_utf8(usn).map_or_else(|_| String::new(), device_udn));
        match devices.next() {
            Some(first) if devices.all(|other| other == first) => first,
            _ => String::new(),
        }
    }

    fn present(&self) -> Option<Announcement> {
        Some(Announcement::Present {
            location: self.agreed("LOCATION")?.to_owned(),
            udn: self.udn(),
            // Only a description of the device, so a broken one is dropped.
            server: self
                .values("SERVER")
                .next()
                .and_then(|server| std::str::from_utf8(server).ok())
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

#[cfg(test)]
#[path = "announcement_tests.rs"]
mod tests;
