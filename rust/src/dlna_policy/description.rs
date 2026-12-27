// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! The device description of a renderer.

use super::element::{child_text, is_named};
use super::{
    AV_TRANSPORT, AddressScope, CONNECTION_MANAGER, DescriptionFailure, MAX_DESCRIPTION_BYTES,
    PolicyError, RENDERING_CONTROL, RendererDescription, ServiceEndpoint, bounded_xml_observed,
    device_udn, local_web_url, service_version, vendor_class,
};
use roxmltree::Node;
use std::cmp::Reverse;
use url::Url;

/// What a search asks for. Newer renderers answer to version 1 as well.
pub const RENDERER_DEVICE: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const RENDERER_DEVICE_ANY: &str = "urn:schemas-upnp-org:device:MediaRenderer:";

pub fn read_description(
    source: &str,
    location: &str,
    usn: &str,
    server: &str,
    scope: AddressScope,
) -> Result<RendererDescription, PolicyError> {
    let mut facts = DescriptionFailure::default();
    read_description_observed(source, location, usn, server, scope, &mut facts)
}

/// `facts` receives what a report may say about a description that failed.
pub fn read_description_observed(
    source: &str,
    location: &str,
    usn: &str,
    server: &str,
    scope: AddressScope,
    facts: &mut DescriptionFailure,
) -> Result<RendererDescription, PolicyError> {
    let (location, address) = local_web_url(location, scope)?;
    let document = bounded_xml_observed(source, MAX_DESCRIPTION_BYTES, facts)?;
    let device = document
        .descendants()
        .find(|node| {
            is_named(*node, "device")
                && child_text(*node, "deviceType")
                    .is_some_and(|kind| service_version(&kind, RENDERER_DEVICE_ANY).is_some())
        })
        .ok_or(PolicyError::NotRenderer)?;
    let url_base = child_text(document.root_element(), "URLBase")
        .and_then(|text| usable_base(&text, &location, scope));
    let base = url_base.as_ref().unwrap_or(&location);

    let mut endpoint = |prefix| {
        let Some((service_type, control)) = newest_service(device, prefix) else {
            return Ok(None);
        };
        let resolved = resolve(base, &control);
        let checked = resolved
            .as_ref()
            .ok_or(PolicyError::InvalidUrl)
            .and_then(|url| local_web_url(url.as_str(), scope))
            .and_then(|(url, host)| {
                if host == address {
                    Ok(url)
                } else {
                    Err(PolicyError::ExternalControl)
                }
            });
        match checked {
            Ok(url) => Ok(Some(ServiceEndpoint {
                service_type,
                control_url: url.into(),
            })),
            Err(error) => {
                facts.control(&location, resolved.as_ref());
                Err(error)
            }
        }
    };
    let av_transport = endpoint(AV_TRANSPORT)?.ok_or(PolicyError::MissingAvTransport)?;
    let connection_manager = endpoint(CONNECTION_MANAGER)?;
    let rendering_control = endpoint(RENDERING_CONTROL)?;

    let text = |name| child_text(device, name).unwrap_or_default();
    let manufacturer = text("manufacturer");
    let model_name = text("modelName");
    let model_description = text("modelDescription");
    let name = child_text(device, "friendlyName").unwrap_or_else(|| address.to_string());
    let id = [text("UDN").as_str(), usn]
        .into_iter()
        .map(device_udn)
        .find(|udn| !udn.is_empty())
        .unwrap_or_else(|| location.to_string());
    Ok(RendererDescription {
        vendor_class: vendor_class(&[
            &manufacturer,
            &model_name,
            &model_description,
            &name,
            server,
        ]),
        id,
        name,
        location: location.into(),
        av_transport,
        connection_manager,
        rendering_control,
        manufacturer,
        model_name,
        model_description,
    })
}

/// Type and control address of the highest version that can be called. The
/// device's own services only, not those of a device embedded in it.
fn newest_service(device: Node<'_, '_>, prefix: &str) -> Option<(String, String)> {
    device
        .children()
        .filter(|node| is_named(*node, "serviceList"))
        .flat_map(|list| list.children())
        .filter(|node| is_named(*node, "service"))
        .filter_map(|service| {
            let kind = child_text(service, "serviceType")?;
            let version = service_version(&kind, prefix)?;
            Some((version, kind, child_text(service, "controlURL")?))
        })
        // The first one of equal versions.
        .min_by_key(|(version, ..)| Reverse(*version))
        .map(|(_, kind, control)| (kind, control))
}

/// URLBase counts only where the description itself came from. Some receivers
/// ship one with a fixed address of another network.
fn usable_base(text: &str, location: &Url, scope: AddressScope) -> Option<Url> {
    let without_fragment = text.split('#').next().unwrap_or_default();
    let (base, _) = local_web_url(without_fragment, scope).ok()?;
    (base.origin() == location.origin()).then_some(base)
}

/// RFC 3986 5.2, except for a first path segment with a colon. Such a segment
/// has to be written "./this:that"; receivers write "this:that", which would
/// be read as a scheme. So only a scheme with an authority counts as one.
fn resolve(base: &Url, reference: &str) -> Option<Url> {
    let first = reference.split(['/', '?', '#']).next().unwrap_or_default();
    let absolute = reference[first.len()..].starts_with("//")
        && first.strip_suffix(':').is_some_and(is_scheme);
    if first.contains(':') && !absolute {
        base.join(&format!("./{reference}")).ok()
    } else {
        base.join(reference).ok()
    }
}

/// RFC 3986 3.1.
fn is_scheme(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_alphabetic())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
}

#[cfg(test)]
#[path = "description_tests.rs"]
mod tests;
