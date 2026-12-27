// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Finds receivers in the network (UDA 1.1 1) and loads their descriptions.
//!
//! `search` asks and listens, `places` decides what is loaded and what is
//! forgotten, and `scan` joins the two for the time of one search.

mod places;
mod scan;
mod search;

use super::*;
use dlna_policy::{device_udn, local_url, own_address, pick_source, read_description_observed};
use scan::{Options, discover_on};
use search::SEARCH_WINDOW;
use std::collections::{HashMap, HashSet};
use std::net::{SocketAddrV4, UdpSocket as StdUdpSocket};

#[cfg(test)]
#[path = "diagnostics/loopback_discovery.rs"]
pub(crate) mod diagnostic_fixture;

#[derive(Clone, Debug)]
pub enum DiscoveryUpdate {
    Renderers(Vec<Renderer>),
    /// Advertised receivers that answered their description with an empty
    /// HTTP 204: listed for scan authorization, never connected from here.
    AuthorizationRequired(Vec<GatedReceiver>),
    Stage(StageResult),
    /// Cumulative number omitted from the returned bounded stage buffer.
    StagesDropped(usize),
}

fn discovery_setup() -> (Vec<Ipv4Addr>, AddressScope, Options) {
    #[cfg(test)]
    if let Some(setup) = lease_tests::setup().or_else(diagnostic_fixture::host_scan_setup) {
        return setup;
    }
    (
        local_ipv4(AddressScope::Lan),
        AddressScope::Lan,
        Options::default(),
    )
}

/// Searches for the usual time.
pub async fn discover(
    cancel: &CancellationToken,
    publish: impl FnMut(DiscoveryUpdate),
) -> Operation<Vec<Renderer>> {
    discover_for(SEARCH_WINDOW, cancel, publish).await
}

/// Searches for at most this long.
pub(crate) async fn discover_for(
    window: Duration,
    cancel: &CancellationToken,
    publish: impl FnMut(DiscoveryUpdate),
) -> Operation<Vec<Renderer>> {
    // Android drops every multicast without it.
    let _lease = crate::cast_platform::DiscoveryLease::acquire();
    let (interfaces, scope, mut options) = discovery_setup();
    options.window = options.window.min(window);
    discover_on(interfaces, scope, options, cancel, publish).await
}

/// Our address towards a receiver in the LAN.
pub fn route_source(target: Ipv4Addr) -> Result<Ipv4Addr, DlnaError> {
    route_source_on(target, &local_ipv4(AddressScope::Lan), AddressScope::Lan)
}

/// By the rules of a search, so that a receiver gets our media from the address
/// that its description was loaded from, also when a VPN claims the route.
pub(super) fn route_source_on(
    target: Ipv4Addr,
    interfaces: &[Ipv4Addr],
    scope: AddressScope,
) -> Result<Ipv4Addr, DlnaError> {
    let routed = system_route_source(target).ok();
    let source = pick_source(target, routed, None, interfaces, scope)?;
    Ok(source.address)
}

/// The routing table's answer. Connecting a UDP socket sends nothing.
pub(super) fn system_route_source(target: Ipv4Addr) -> Result<Ipv4Addr, DlnaError> {
    // Any port will do, except 0. This one discards what it gets.
    const DISCARD: u16 = 9;
    let source = StdUdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| {
            socket.connect((target, DISCARD))?;
            socket.local_addr()
        })
        .map(|local| local.ip());
    match source {
        Ok(IpAddr::V4(source)) if !source.is_unspecified() => Ok(source),
        _ => Err(DlnaError::new(ErrorCode::RouteUnavailable)),
    }
}

/// How long a receiver may take.
#[derive(Clone, Copy)]
struct Limits {
    /// To be reached at all; without it nothing asks for that first.
    reach: Option<Duration>,
    answer: Duration,
}
impl From<Duration> for Limits {
    fn from(answer: Duration) -> Self {
        Self {
            reach: None,
            answer,
        }
    }
}

/// Manual description URL fallback uses the same policy and route validation.
pub async fn load_renderer(
    location: &str,
    reach: Option<Duration>,
    cancel: &CancellationToken,
) -> Operation<Renderer> {
    let limits = Limits {
        reach,
        answer: HTTP_TIMEOUT,
    };
    load_on(
        location,
        "",
        "",
        &local_ipv4(AddressScope::Lan),
        AddressScope::Lan,
        limits,
        cancel,
    )
    .await
}

async fn load_on(
    location: &str,
    usn: &str,
    server: &str,
    interfaces: &[Ipv4Addr],
    policy: AddressScope,
    limits: impl Into<Limits>,
    cancel: &CancellationToken,
) -> Operation<Renderer> {
    let limits = limits.into();
    let since = Instant::now();
    let mut context = DeviceContext::new(DiscoverySource::Manual, location, usn, server);
    let route = if cancel.is_cancelled() {
        Err(DlnaError::new(ErrorCode::Cancelled))
    } else {
        local_url(location, policy)
            .map_err(DlnaError::from)
            .and_then(|(url, address)| {
                let local = choose_source(
                    address,
                    None,
                    interfaces,
                    policy,
                    system_route_source,
                    &mut context,
                )?;
                let port = url.port_or_known_default().unwrap_or(80);
                Ok((local, SocketAddrV4::new(address, port)))
            })
    };
    let mut stages = vec![StageResult::new(Stage::Route, since, None, &route).for_device(&context)];
    let way = match (route, limits.reach) {
        (Ok((local, target)), Some(limit)) => {
            let (step, reached) = reach(Some(local), target, limit, cancel).await;
            stages.push(step.for_device(&context));
            reached.map(|()| local)
        }
        (route, _) => route.map(|(local, _)| local),
    };
    let local = match way {
        Ok(local) => local,
        Err(error) => {
            return Operation {
                result: Err(error),
                stages,
                dropped_stages: 0,
            };
        }
    };
    let input = DescriptionRequest {
        location: location.to_owned(),
        usn: usn.to_owned(),
        server: server.to_owned(),
        local,
        context,
        attempt: 1,
    };
    let client = http_client(local, limits.answer);
    let mut operation = load_description(client, input, policy, cancel).await;
    operation.stages.splice(0..0, stages);
    operation
}

pub(super) fn choose_source(
    target: Ipv4Addr,
    reply_on: Option<Ipv4Addr>,
    interfaces: &[Ipv4Addr],
    policy: AddressScope,
    lookup: fn(Ipv4Addr) -> Result<Ipv4Addr, DlnaError>,
    context: &mut DeviceContext,
) -> Result<Ipv4Addr, DlnaError> {
    let routed = lookup(target).ok();
    let selected = pick_source(target, routed, reply_on, interfaces, policy);
    context.route = Some(RouteFacts {
        selection: selected.as_ref().ok().map(|source| source.kind),
        routed_source_is_local: routed
            .map(|source| own_address(source, interfaces, policy).is_ok()),
        route_matches_selected: routed
            .zip(selected.as_ref().ok())
            .map(|(route, selected)| route == selected.address),
        route_matches_reply: routed.zip(reply_on).map(|(route, reply)| route == reply),
    });
    selected.map(|source| source.address).map_err(Into::into)
}

struct DescriptionRequest {
    location: String,
    usn: String,
    server: String,
    local: Ipv4Addr,
    context: DeviceContext,
    attempt: u8,
}

async fn load_description(
    client: Result<reqwest::Client, DlnaError>,
    input: DescriptionRequest,
    policy: AddressScope,
    cancel: &CancellationToken,
) -> Operation<Renderer> {
    let since = Instant::now();
    let mut status = None;
    let mut facts = DescriptionFacts::default();
    let result = async {
        let client = client?;
        let (url, _) = local_url(&input.location, policy)?;
        let reply = http_request_observed(
            &client,
            url,
            None,
            dlna_policy::MAX_DESCRIPTION_BYTES,
            cancel,
            Some(&mut facts),
        )
        .await?;
        status = Some(reply.status);
        // Dolphinstar home receivers withhold everything from an unpaired
        // source with a 204, possibly carrying a short non-XML status page
        // (see `no_content_head`). That is a gate, not malformed XML.
        if reply.authorization_required() {
            return Err(DlnaError::new(ErrorCode::AuthorizationRequired).status(204));
        }
        if !(200..300).contains(&reply.status) {
            return Err(DlnaError::new(ErrorCode::HttpStatus).status(reply.status));
        }
        let description = read_description_observed(
            &reply.body,
            &input.location,
            &input.usn,
            &input.server,
            policy,
            &mut facts.failure,
        )
        .map_err(|error| DlnaError::from(error).status(reply.status))?;
        let mut context = input.context.clone();
        context.udn_hash = (description.id != description.location)
            .then(|| identifier_hash(&device_udn(&description.id)));
        Ok(Renderer {
            description,
            local_address: input.local,
            context,
        })
    }
    .await
    .map_err(|e: DlnaError| e.description(facts));
    let context = result
        .as_ref()
        .map(|renderer| &renderer.context)
        .unwrap_or(&input.context);
    let mut stage =
        StageResult::new(Stage::Description, since, status, &result).for_device(context);
    stage.attempt = input.attempt;
    Operation {
        result,
        stages: vec![stage],
        dropped_stages: 0,
    }
}

#[cfg(test)]
pub(crate) mod lease_tests;
#[cfg(test)]
mod tests;
