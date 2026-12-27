// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Pairing with a scanned receiver. Every request is bounded, bound to the
//! local address that the receiver is told, and sent once.

use super::description::{Description, salted};
use super::*;
use std::io;
use std::net::SocketAddrV4;

const SERVICE: &str = "urn:schemas-upnp-org:service:ConnectionManager:1";
/// The vendor's page puts this behind the address in the code. The description
/// may name another path.
const REGISTRATION_PATH: &str = "/_urn:schemas-upnp-org:service:ConnectionManager_control";
/// How long Disconnect waits for the answer to a withdrawal, which decides
/// nothing. A LAN answers within milliseconds; a lost first packet is sent
/// again after one second (RFC 6298, 2.1). Two seconds cover that and are about
/// as long as a person waits before the press seems lost.
const RELEASE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct PureKClient {
    pub(super) policy: AddressScope,
    /// `None` reads the addresses of this machine whenever they are needed.
    pub(super) interfaces: Option<Vec<Ipv4Addr>>,
    pub(super) timeout: Duration,
    /// `None` does not ask first whether the receiver can be reached.
    pub(super) reach: Option<Duration>,
    pub(super) route: fn(Ipv4Addr) -> Result<Ipv4Addr, DlnaError>,
    /// Blocking.
    pub(super) resolve: fn(&str, u16) -> io::Result<Vec<IpAddr>>,
}

impl Default for PureKClient {
    fn default() -> Self {
        Self::new()
    }
}

/// How this Host reaches one receiver.
struct Link {
    /// Always with a literal address: a name is resolved once per connection.
    location: Url,
    address: Ipv4Addr,
    local: Ipv4Addr,
    http: reqwest::Client,
}

/// What was asked of the receiver, kept so that it can be withdrawn.
struct Registration {
    url: Url,
    device: Ipv4Addr,
    token: String,
}

/// A receiver that was read and, unless only inspected, admitted this Host.
pub struct Session {
    pub(super) client: PureKClient,
    link: Link,
    context: DeviceContext,
    seen: Description,
    registration: Option<Registration>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("registered", &self.is_registered())
            .finish_non_exhaustive()
    }
}

/// One step on its way into the report.
struct Step {
    phase: Phase,
    stage: Stage,
    since: Instant,
    status: Option<u16>,
    nonconforming: Option<PolicyError>,
    facts: PhaseFacts,
}

impl Step {
    fn new(phase: Phase) -> Self {
        Self {
            phase,
            stage: match phase {
                Phase::Parse | Phase::Resolve | Phase::Route => Stage::Route,
                Phase::Reach => Stage::Reach,
                Phase::DescriptionBefore | Phase::Confirm => Stage::Description,
                Phase::Register | Phase::Revoke => {
                    Stage::Action(SoapAction::SetDeviceAuthorization)
                }
            },
            since: Instant::now(),
            status: None,
            nonconforming: None,
            facts: PhaseFacts::default(),
        }
    }
}

#[derive(Default)]
struct Steps {
    done: Vec<PhaseResult>,
    /// Known as soon as there is an address, better after a description.
    context: Option<DeviceContext>,
}

impl Steps {
    fn end<T>(&mut self, step: Step, result: Result<T, PureKError>) -> Result<T, PureKError> {
        let outcome = result
            .as_ref()
            .map(|_| ())
            .map_err(|error| error.cause.clone());
        let mut stage = StageResult::new(step.stage, step.since, step.status, &outcome);
        stage.nonconforming_body = step.nonconforming;
        stage.context = self.context.clone();
        self.done.push(PhaseResult {
            schema_version: 1,
            phase: step.phase,
            stage,
            error_code: result.as_ref().err().map(|error| error.code),
            facts: PhaseFacts {
                observed_at: Some(Instant::now()),
                ..step.facts
            },
        });
        result
    }
}

fn system_resolve(host: &str, port: u16) -> io::Result<Vec<IpAddr>> {
    use std::net::ToSocketAddrs;
    Ok((host, port).to_socket_addrs()?.map(|a| a.ip()).collect())
}

/// The keys that leave this module are salted per connection. The report
/// hashes the stable ones with its own key, as for any other receiver.
fn identify(
    location: &Url,
    udn: Option<&str>,
    route: Option<RouteFacts>,
    salt: &[u8; 32],
) -> DeviceContext {
    let plain = DeviceContext::new(
        DiscoverySource::Manual,
        location.as_str(),
        udn.unwrap_or_default(),
        "",
    );
    DeviceContext {
        device_key: salted(salt, &plain.device_key),
        udn_hash: plain.udn_hash.as_deref().map(|hash| salted(salt, hash)),
        diagnostic_identity: Some(Box::new(DiagnosticIdentity {
            device: plain.device_key,
            udn: plain.udn_hash,
        })),
        route,
        ..plain
    }
}

impl PureKClient {
    pub fn new() -> Self {
        Self {
            policy: AddressScope::Lan,
            interfaces: None,
            timeout: HTTP_TIMEOUT,
            reach: None,
            route: discovery::system_route_source,
            resolve: system_resolve,
        }
    }

    /// Asks first whether the receiver can be reached, for so long at most.
    pub(crate) fn reaching(mut self, limit: Option<Duration>) -> Self {
        self.reach = limit;
        self
    }

    /// Reads the code and registers this Host.
    pub async fn connect(
        &self,
        raw: &str,
        approval: AddressApproval,
        cancel: &CancellationToken,
    ) -> PureKOperation<Session> {
        let since = Instant::now();
        let room = Room::parse_with_discovery(raw, self.policy, None);
        self.connect_parsed(room, approval, cancel, since).await
    }

    /// A refused code still reports its step. `since` is when it was read.
    pub async fn connect_parsed(
        &self,
        room: Result<Room, PureKError>,
        approval: AddressApproval,
        cancel: &CancellationToken,
        since: Instant,
    ) -> PureKOperation<Session> {
        self.open(room, approval, cancel, since, true).await
    }

    /// Reads the receiver and registers nothing.
    pub async fn inspect(
        &self,
        room: Room,
        approval: AddressApproval,
        cancel: &CancellationToken,
    ) -> PureKOperation<Session> {
        self.open(Ok(room), approval, cancel, Instant::now(), false)
            .await
    }

    async fn open(
        &self,
        room: Result<Room, PureKError>,
        approval: AddressApproval,
        cancel: &CancellationToken,
        since: Instant,
        register: bool,
    ) -> PureKOperation<Session> {
        let mut steps = Steps::default();
        let result = self
            .take_steps(room, approval, cancel, since, register, &mut steps)
            .await;
        PureKOperation {
            result,
            stages: steps.done,
        }
    }

    async fn take_steps(
        &self,
        room: Result<Room, PureKError>,
        approval: AddressApproval,
        cancel: &CancellationToken,
        since: Instant,
        register: bool,
        steps: &mut Steps,
    ) -> Result<Session, PureKError> {
        let mut step = Step::new(Phase::Parse);
        step.since = since;
        step.facts.qr = room.as_ref().ok().map(|room| room.facts().clone());
        let room = steps.end(step, room)?;
        let address = self.address(&room, approval, cancel, steps).await?;
        let (link, salt) = self.route(&room, address, steps)?;
        self.ask_for(&link, cancel, steps).await?;

        // A venue admits a phone on its own page. Until it did, the receiver
        // refuses its description, and the token is not sent at all. At home
        // the code is the authorization and nothing can be read before it.
        let before = if register && room.kind() == RoomKind::Home {
            None
        } else {
            let phase = Phase::DescriptionBefore;
            Some(
                self.describe(&link, phase, None, &salt, cancel, steps)
                    .await?,
            )
        };
        let seen = match before {
            Some(seen) if !register => {
                return Ok(self.session(link, steps, seen, None));
            }
            before => before,
        };
        if cancel.is_cancelled() {
            return steps.end(Step::new(Phase::Register), Err(PureKError::cancelled()));
        }
        let registration = Registration::new(&link, &room);
        let confirmed = async {
            let mut step = Step::new(Phase::Register);
            let answer = registration
                .ask(&link, room.kind(), cancel, &mut step)
                .await;
            let uuid = steps.end(step, answer)?;
            let before = Before {
                seen: seen.as_ref(),
                uuid: uuid.as_deref(),
            };
            self.describe(&link, Phase::Confirm, Some(before), &salt, cancel, steps)
                .await
        }
        .await;
        match confirmed {
            Ok(seen) => Ok(self.session(link, steps, seen, Some(registration))),
            Err(error) => {
                // The receiver may have taken it although the answer is lost.
                // Only a fault at home says for certain that it did not; the
                // answers of a venue are not that clear.
                let fault = matches!(
                    error.cause.code,
                    ErrorCode::Policy(PolicyError::SoapFault(_))
                );
                if !(fault && room.kind() == RoomKind::Home) {
                    let _ = registration.withdraw(&link, steps).await;
                }
                Err(error)
            }
        }
    }

    fn session(
        &self,
        link: Link,
        steps: &mut Steps,
        seen: Description,
        registration: Option<Registration>,
    ) -> Session {
        Session {
            client: self.clone(),
            link,
            context: steps.context.clone().expect("a described receiver"),
            seen,
            registration,
        }
    }

    /// A name needs the person's approval, and all it stands for must be LAN
    /// addresses. The first one is used from here on; nothing asks again.
    async fn address(
        &self,
        room: &Room,
        approval: AddressApproval,
        cancel: &CancellationToken,
        steps: &mut Steps,
    ) -> Result<Ipv4Addr, PureKError> {
        let mut step = Step::new(Phase::Resolve);
        step.facts.address_class = Some(room.facts().address_class);
        let policy = self.policy;
        let refused = || {
            PureKError::new(
                PureKErrorCode::AddressNotAllowed,
                PolicyError::AddressNotAllowed,
            )
        };
        let url = room.description_url();
        let result = match url.host() {
            _ if cancel.is_cancelled() => Err(PureKError::cancelled()),
            Some(url::Host::Ipv4(address)) if policy.admits(address) => Ok(address),
            Some(url::Host::Domain(_)) if approval != AddressApproval::ConfirmHostname => {
                Err(PureKError::new(
                    PureKErrorCode::AddressConfirmationRequired,
                    PolicyError::AddressNotAllowed,
                ))
            }
            Some(url::Host::Domain(name)) => {
                let (resolve, name) = (self.resolve, name.to_owned());
                let port = url.port_or_known_default().unwrap_or(80);
                let lookup = tokio::task::spawn_blocking(move || resolve(&name, port));
                let found = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(ErrorCode::Cancelled),
                    found = tokio::time::timeout(self.timeout, lookup) => match found {
                        Ok(Ok(Ok(found))) if !found.is_empty() => Ok(found),
                        Ok(_) => Err(ErrorCode::Io),
                        Err(_) => Err(ErrorCode::Timeout),
                    },
                };
                found
                    .map_err(|code| PureKError::new(PureKErrorCode::Resolve, DlnaError::new(code)))
                    .and_then(|found| {
                        let allowed: Option<Vec<_>> = found
                            .into_iter()
                            .map(|address| match address {
                                IpAddr::V4(address) if policy.admits(address) => Some(address),
                                _ => None,
                            })
                            .collect();
                        allowed
                            .and_then(|all| all.first().copied())
                            .ok_or_else(refused)
                    })
            }
            _ => Err(refused()),
        };
        steps.end(step, result)
    }

    /// The local address towards the receiver: it is registered there, so all
    /// requests have to come from it.
    fn route(
        &self,
        room: &Room,
        address: Ipv4Addr,
        steps: &mut Steps,
    ) -> Result<(Link, [u8; 32]), PureKError> {
        let mut step = Step::new(Phase::Route);
        step.facts.address_class = Some(AddressClass::of(address));
        let mut location = room.description_url().clone();
        let result = (|| {
            let unavailable =
                |code| PureKError::new(PureKErrorCode::Unavailable, DlnaError::new(code));
            let mut salt = [0; 32];
            getrandom::fill(&mut salt).map_err(|_| unavailable(ErrorCode::Unavailable))?;
            location
                .set_ip_host(address.into())
                .map_err(|()| PureKError::new(PureKErrorCode::Route, PolicyError::InvalidUrl))?;
            let (local, route) = self.local_source(address);
            steps.context = Some(identify(&location, None, route, &salt));
            let local = local?;
            step.facts.local_address_class = Some(AddressClass::of(local));
            step.facts.same_subnet_24 = Some(local.octets()[..3] == address.octets()[..3]);
            let http = http_client(local, self.timeout)
                .map_err(|cause| PureKError::new(PureKErrorCode::Unavailable, cause))?;
            Ok((
                Link {
                    location,
                    address,
                    local,
                    http,
                },
                salt,
            ))
        })();
        steps.end(step, result)
    }

    /// Ends the connection before a registration or a description is asked of a
    /// receiver that nothing arrives at.
    async fn ask_for(
        &self,
        link: &Link,
        cancel: &CancellationToken,
        steps: &mut Steps,
    ) -> Result<(), PureKError> {
        let Some(limit) = self.reach else {
            return Ok(());
        };
        let port = link.location.port_or_known_default().unwrap_or(80);
        let target = SocketAddrV4::new(link.address, port);
        let (mut stage, result) = reach(Some(link.local), target, limit, cancel).await;
        stage.context = steps.context.clone();
        let result = result.map_err(|cause| PureKError::new(PureKErrorCode::Unreachable, cause));
        steps.done.push(PhaseResult {
            schema_version: 1,
            phase: Phase::Reach,
            stage,
            error_code: result.as_ref().err().map(|error| error.code),
            facts: PhaseFacts {
                observed_at: Some(Instant::now()),
                ..PhaseFacts::default()
            },
        });
        result
    }

    fn local_source(
        &self,
        address: Ipv4Addr,
    ) -> (Result<Ipv4Addr, PureKError>, Option<RouteFacts>) {
        let mut context = DeviceContext::new(DiscoverySource::Manual, "", "", "");
        let local = discovery::choose_source(
            address,
            None,
            &self.local_addresses(),
            self.policy,
            self.route,
            &mut context,
        )
        .map_err(|cause| PureKError::new(PureKErrorCode::Route, cause));
        (local, context.route)
    }

    fn local_addresses(&self) -> Vec<Ipv4Addr> {
        self.interfaces
            .clone()
            .unwrap_or_else(|| local_ipv4(self.policy))
    }

    async fn describe(
        &self,
        link: &Link,
        phase: Phase,
        before: Option<Before<'_>>,
        salt: &[u8; 32],
        cancel: &CancellationToken,
        steps: &mut Steps,
    ) -> Result<Description, PureKError> {
        let mut step = Step::new(phase);
        let mut result = link.read(self.policy, cancel, &mut step).await;
        if let Ok(now) = &result {
            step.facts.services = Some(now.summary(salt));
            let route = steps.context.take().and_then(|context| context.route);
            steps.context = Some(identify(&link.location, now.udn.as_deref(), route, salt));
            if before.is_some_and(|before| before.differs(now, &mut step.facts)) {
                result = Err(PureKError::new(
                    PureKErrorCode::IdentityChanged,
                    DlnaError::new(ErrorCode::Unavailable),
                ));
            }
        }
        steps.end(step, result)
    }
}

/// What the description after a registration is compared with.
#[derive(Clone, Copy)]
struct Before<'a> {
    seen: Option<&'a Description>,
    uuid: Option<&'a str>,
}

impl Before<'_> {
    /// Whether another receiver answers now. More or other services after the
    /// registration are expected.
    fn differs(self, now: &Description, facts: &mut PhaseFacts) -> bool {
        let Some(seen) = self.seen else {
            // Nobody has shown that a receiver at home answers with its own
            // UDN, so this is noted for the report and decides nothing.
            facts.udn_same = self
                .uuid
                .map(|uuid| now.udn.as_deref() == Some(&dlna_policy::device_udn(uuid)));
            return false;
        };
        let same = now.udn == seen.udn;
        facts.udn_same = Some(same);
        facts.registration_endpoint_changed =
            Some(!now.connection_managers().eq(seen.connection_managers()));
        facts.services_changed_after_auth = Some(now.services != seen.services);
        !same
    }
}

impl Link {
    async fn read(
        &self,
        policy: AddressScope,
        cancel: &CancellationToken,
        step: &mut Step,
    ) -> Result<Description, PureKError> {
        let mut facts = DescriptionFacts::default();
        let result = async {
            let reply = http_request_observed(
                &self.http,
                self.location.clone(),
                None,
                dlna_policy::MAX_DESCRIPTION_BYTES,
                cancel,
                Some(&mut facts),
            )
            .await?;
            step.status = Some(reply.status);
            if reply.authorization_required() {
                return Err(DlnaError::new(ErrorCode::AuthorizationRequired).status(204));
            }
            if !(200..300).contains(&reply.status) {
                return Err(DlnaError::new(ErrorCode::HttpStatus).status(reply.status));
            }
            Description::parse(&reply.body, &self.location, policy, &mut facts.failure)
                .map_err(|error| DlnaError::from(error).status(reply.status))
        }
        .await;
        step.facts.description = Some(Box::new(facts.clone()));
        result.map_err(|cause| {
            let code = match cause.code {
                ErrorCode::AuthorizationRequired => PureKErrorCode::AuthorizationRequired,
                ErrorCode::HttpStatus => PureKErrorCode::Http,
                _ => PureKErrorCode::Description,
            };
            PureKError::new(code, cause.description(facts))
        })
    }
}

impl Registration {
    fn new(link: &Link, room: &Room) -> Self {
        let mut url = link.location.clone();
        url.set_path(&room.path_on_receiver(REGISTRATION_PATH));
        url.set_query(None);
        Self {
            url,
            device: link.local,
            token: room.token.clone(),
        }
    }

    /// One request, never repeated by itself.
    async fn send(
        &self,
        link: &Link,
        enable: bool,
        cancel: &CancellationToken,
    ) -> Result<HttpReply, DlnaError> {
        let action = SoapAction::SetDeviceAuthorization;
        let body = dlna_policy::action_request(
            SERVICE,
            action,
            &[
                ("DeviceIP", &self.device.to_string()),
                ("Token", &self.token),
                ("Enable", if enable { "1" } else { "0" }),
            ],
        )?;
        http_request(
            &link.http,
            self.url.clone(),
            Some((SERVICE, action.as_str(), body)),
            dlna_policy::MAX_SOAP_BYTES,
            cancel,
        )
        .await
    }

    /// The `Uuid` of the answer. A venue may answer 200 without one: that is
    /// no refusal, and the next description decides.
    async fn ask(
        &self,
        link: &Link,
        kind: RoomKind,
        cancel: &CancellationToken,
        step: &mut Step,
    ) -> Result<Option<String>, PureKError> {
        let answer = match self.send(link, true, cancel).await {
            Ok(reply) => {
                step.status = Some(reply.status);
                refusal(&reply)?;
                dlna_policy::pairing_uuid(&reply.body)
                    .map_err(|error| DlnaError::from(error).status(reply.status))
            }
            // A body that cannot be read, after a head that says 200.
            Err(cause) if cause.http_status == Some(200) => Err(cause),
            Err(cause) => return Err(PureKError::new(PureKErrorCode::Http, cause)),
        };
        match answer {
            Ok(uuid) => Ok(Some(uuid)),
            // An answer that broke off says nothing about the code.
            Err(cause) if kind == RoomKind::Home && cause.is_network() => {
                Err(PureKError::new(PureKErrorCode::Http, cause))
            }
            Err(cause) if kind == RoomKind::Home => Err(PureKError::new(
                PureKErrorCode::AuthorizationRejected,
                cause,
            )),
            Err(cause) => {
                step.facts.unconfirmed_response = true;
                if let ErrorCode::Policy(error) = cause.code {
                    step.nonconforming = Some(error);
                }
                Ok(None)
            }
        }
    }

    /// The vendor's page has no such call, so its answer is only noted. The
    /// token of a cancelled operation must not stop it.
    async fn withdraw(self, link: &Link, steps: &mut Steps) -> Result<(), PureKError> {
        let mut step = Step::new(Phase::Revoke);
        let never = CancellationToken::new();
        let sent = tokio::time::timeout(RELEASE_TIMEOUT, self.send(link, false, &never)).await;
        let result = match sent.unwrap_or_else(|_| Err(DlnaError::new(ErrorCode::Timeout))) {
            Ok(reply) => {
                step.status = Some(reply.status);
                refusal(&reply).map(|()| {
                    step.nonconforming = answer(&reply).err();
                    step.facts.unconfirmed_response = step.nonconforming.is_some();
                })
            }
            Err(cause) => Err(PureKError::new(PureKErrorCode::Http, cause)),
        };
        steps.end(step, result)
    }
}

fn answer(reply: &HttpReply) -> Result<(), PolicyError> {
    dlna_policy::validate_soap_response(&reply.body, SoapAction::SetDeviceAuthorization)
}

/// A fault may come with any status, also with 200.
fn refusal(reply: &HttpReply) -> Result<(), PureKError> {
    let refused = |code, cause: DlnaError| Err(PureKError::new(code, cause.status(reply.status)));
    match (answer(reply), reply.status) {
        (Err(fault @ PolicyError::SoapFault(_)), _) => {
            refused(PureKErrorCode::AuthorizationRejected, fault.into())
        }
        (_, 200) => Ok(()),
        (_, 404) => refused(
            PureKErrorCode::MissingRegistrationService,
            DlnaError::new(ErrorCode::HttpStatus),
        ),
        _ => refused(PureKErrorCode::Http, DlnaError::new(ErrorCode::HttpStatus)),
    }
}

impl Session {
    pub fn context(&self) -> &DeviceContext {
        &self.context
    }

    pub fn is_registered(&self) -> bool {
        self.registration.is_some()
    }

    /// The receiver as plain DLNA knows it. A room may lack AVTransport.
    pub fn renderer(&self) -> Result<Renderer, PureKError> {
        match &self.seen.renderer {
            Ok(description) => Ok(Renderer {
                description: description.clone(),
                local_address: self.link.local,
                context: self.context.clone(),
            }),
            Err(error) => Err(PureKError::new(PureKErrorCode::Description, *error)),
        }
    }

    pub fn control_client(&self) -> Result<control::ControlClient, PureKError> {
        control::ControlClient::with_policy(
            self.renderer()?,
            &self.client.local_addresses(),
            self.client.policy,
            self.client.timeout,
        )
        .map_err(|cause| PureKError::new(PureKErrorCode::Description, cause))
    }

    /// Reads only: whether the room still is what was connected, reached from
    /// the address that is registered there.
    pub async fn check_retained(&self, cancel: &CancellationToken) -> Result<(), PureKErrorCode> {
        let local = self.client.local_source(self.link.address).0;
        if local.map_err(|error| error.code)? != self.link.local {
            return Err(PureKErrorCode::RouteChanged);
        }
        let mut step = Step::new(Phase::Confirm);
        let now = self
            .link
            .read(self.client.policy, cancel, &mut step)
            .await
            .map_err(|error| error.code)?;
        if now.udn != self.seen.udn || now.services != self.seen.services {
            return Err(PureKErrorCode::IdentityChanged);
        }
        Ok(())
    }

    /// Withdraws the registration once and waits for `RELEASE_TIMEOUT` at most.
    /// Later calls and sessions without a registration do nothing.
    pub async fn release(&mut self) -> PureKOperation<()> {
        let mut steps = Steps {
            context: Some(self.context.clone()),
            ..Default::default()
        };
        let result = match self.registration.take() {
            Some(registration) => registration.withdraw(&self.link, &mut steps).await,
            None => Ok(()),
        };
        PureKOperation {
            result,
            stages: steps.done,
        }
    }
}
