// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a receiver says about itself, as far as pairing needs it.

use super::*;
use dlna_policy::{
    AV_TRANSPORT, CONNECTION_MANAGER, DescriptionFailure, MAX_DESCRIPTION_BYTES, RENDERING_CONTROL,
    bounded_xml_observed, device_udn, read_description_observed, service_version,
};

/// As many entries as a report prints.
const MAX_SUMMARY: usize = 32;

/// Compared in memory only. The raw values never leave this module.
pub(super) struct Description {
    pub udn: Option<String>,
    /// Service type and control address, as written and in a fixed order.
    pub services: Vec<(String, String)>,
    /// A receiver without AVTransport can still be paired.
    pub renderer: Result<RendererDescription, PolicyError>,
}

impl Description {
    pub fn parse(
        source: &str,
        location: &Url,
        policy: AddressScope,
        failure: &mut DescriptionFailure,
    ) -> Result<Self, PolicyError> {
        let document = bounded_xml_observed(source, MAX_DESCRIPTION_BYTES, failure)?;
        let child = |node: roxmltree::Node<'_, '_>, name: &str| {
            node.children()
                .find(|child| child.has_tag_name_local(name))
                .and_then(|child| child.text())
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        let devices = || {
            document
                .descendants()
                .filter(|node| node.has_tag_name_local("device"))
        };
        let device = devices()
            .find(|device| {
                child(*device, "deviceType").is_some_and(|kind| {
                    service_version(&kind, "urn:schemas-upnp-org:device:MediaRenderer:").is_some()
                })
            })
            .or_else(|| devices().next())
            .ok_or(PolicyError::NotRenderer)?;
        let mut services: Vec<_> = device
            .children()
            .filter(|node| node.has_tag_name_local("serviceList"))
            .flat_map(|list| list.children())
            .filter(|node| node.has_tag_name_local("service"))
            .filter_map(|service| {
                let control = child(service, "controlURL").unwrap_or_default();
                Some((child(service, "serviceType")?, control))
            })
            .collect();
        services.sort();
        Ok(Self {
            udn: child(device, "UDN").map(|udn| device_udn(&udn)),
            services,
            renderer: read_description_observed(source, location.as_str(), "", "", policy, failure),
        })
    }

    pub fn connection_managers(&self) -> impl Iterator<Item = &(String, String)> {
        self.services
            .iter()
            .filter(|(kind, _)| service_version(kind, CONNECTION_MANAGER).is_some())
    }

    pub fn summary(&self, salt: &[u8; 32]) -> ServiceSummary {
        let entry = |(kind, _): &(String, String)| {
            for (prefix, known) in [
                (AV_TRANSPORT, ServiceKind::AvTransport),
                (CONNECTION_MANAGER, ServiceKind::ConnectionManager),
                (RENDERING_CONTROL, ServiceKind::RenderingControl),
            ] {
                if let Some(version) = service_version(kind, prefix) {
                    return ServiceSummaryEntry {
                        kind: known,
                        version,
                    };
                }
            }
            ServiceSummaryEntry {
                kind: ServiceKind::Other {
                    salted_digest: salted(salt, kind),
                },
                version: kind
                    .rsplit_once(':')
                    .and_then(|(_, version)| version.parse().ok())
                    .unwrap_or(0),
            }
        };
        ServiceSummary {
            entries: self.services.iter().take(MAX_SUMMARY).map(entry).collect(),
            advertised: self.services.len(),
            truncated: self.services.len() > MAX_SUMMARY,
        }
    }
}

trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}

impl LocalName for roxmltree::Node<'_, '_> {
    /// Receivers differ in the namespace they declare, so it is not compared.
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}

/// Correlates within one connection and cannot be looked up elsewhere.
pub(super) fn salted(salt: &[u8; 32], value: &str) -> String {
    Sha256::new()
        .chain_update(salt)
        .chain_update(value)
        .finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
