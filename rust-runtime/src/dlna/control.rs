// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Cancellable SOAP control, independent of the media producer and session store.

use super::*;
use dlna_policy::{
    AV_TRANSPORT, CONNECTION_MANAGER, FileMetadata, PositionInfo, RENDERING_CONTROL,
    ServiceEndpoint, TransportState, action_request, format_upnp_time, live_protocol_info,
    local_url, local_web_url, media_item, own_address, parse_position_info,
    parse_sink_protocol_info, parse_volume, service_version, transport_state,
    validate_soap_response,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolInfoState {
    NotChecked,
    Reported,
    Empty,
    Unavailable,
}

#[derive(Clone, Debug)]
pub enum CapabilityQuery {
    Query,
    Skip,
    Known(Vec<String>),
}

pub struct StartRequest<'a> {
    pub uri: &'a str,
    pub title: &'a str,
    pub file: Option<FileMetadata>,
    pub capabilities: CapabilityQuery,
}

#[derive(Clone, Copy)]
pub enum DeliveryPolicy {
    RetryOnce,
    // Only a playing, explicitly selected live seek may defer the second Stop.
    LiveSeek,
    // Give an automatic live URI one uninterrupted receiver request window.
    AutoLive,
    // The selected track is committed only after bytes reach the receiver.
    CandidateTrack,
    RestoreTrack,
}

const CANDIDATE_DELIVERY_LIMIT: Duration = Duration::from_secs(7);
const RETRY_SET_PLAY_AND_BODY: Duration = Duration::from_secs(2);
/// The standard has no number for this. A second lets a receiver read the
/// beginning of a song and is short for people who wait for it.
const PLAY_AGAIN_AFTER: Duration = Duration::from_secs(1);
/// Polls of one kind in a row before they count: one lost packet or one odd
/// answer happens on a good link too, and three polls take only some seconds.
const POLLS_IN_A_ROW: u8 = 3;
/// The pause doubles with each step, so this is the one of eight seconds.
const LONGEST_PAUSE: u8 = 3;
/// The pause counts from an answer, but the polls count from the question. A
/// poll that is early by the travel of an answer must not wait for the next.
const EARLY_POLL: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartResult {
    pub protocol_info: String,
    pub protocol_info_state: ProtocolInfoState,
    // Only the final SetURI attempt can authorize a one-shot readback.
    pub(crate) confirmed_set: Option<tokio::time::Instant>,
}

#[derive(Clone)]
pub struct ControlClient {
    renderer: Renderer,
    client: reqwest::Client,
    policy: AddressScope,
    /// Of the last transport query (`CurrentTransportStatus`).
    transport_error: Arc<AtomicBool>,
}

impl ControlClient {
    pub fn new(renderer: Renderer) -> Result<Self, DlnaError> {
        Self::with_policy(
            renderer,
            &local_ipv4(AddressScope::Lan),
            AddressScope::Lan,
            HTTP_TIMEOUT,
        )
    }

    pub(super) fn with_policy(
        renderer: Renderer,
        interfaces: &[Ipv4Addr],
        policy: AddressScope,
        timeout: Duration,
    ) -> Result<Self, DlnaError> {
        Self::with_route_lookup(
            renderer,
            interfaces,
            policy,
            timeout,
            super::discovery::system_route_source,
        )
    }

    fn with_route_lookup(
        mut renderer: Renderer,
        interfaces: &[Ipv4Addr],
        policy: AddressScope,
        timeout: Duration,
        lookup: fn(Ipv4Addr) -> Result<Ipv4Addr, DlnaError>,
    ) -> Result<Self, DlnaError> {
        let (location, address) = local_web_url(&renderer.description.location, policy)?;
        own_address(renderer.local_address, interfaces, policy)?;
        // A valid interface fallback must survive VPN/TUN route changes.
        // Binding the chosen local source is the transport constraint.
        let routed = lookup(address).ok();
        let previous = renderer.context.route.take();
        renderer.context.route = Some(RouteFacts {
            selection: Some(
                previous
                    .as_ref()
                    .and_then(|r| r.selection)
                    .unwrap_or(LocalSourceKind::Explicit),
            ),
            routed_source_is_local: routed
                .map(|source| own_address(source, interfaces, policy).is_ok()),
            route_matches_selected: routed.map(|source| source == renderer.local_address),
            route_matches_reply: previous.and_then(|r| r.route_matches_reply),
        });
        for (service, prefix) in [
            (Some(&renderer.description.av_transport), AV_TRANSPORT),
            (
                renderer.description.connection_manager.as_ref(),
                CONNECTION_MANAGER,
            ),
            (
                renderer.description.rendering_control.as_ref(),
                RENDERING_CONTROL,
            ),
        ] {
            if let Some(service) = service {
                if service_version(&service.service_type, prefix).is_none() {
                    return Err(PolicyError::InvalidService.into());
                }
                let failure = |code| {
                    let mut facts = DescriptionFacts::default();
                    facts
                        .failure
                        .control(&location, Url::parse(&service.control_url).ok().as_ref());
                    DlnaError::from(code).description(facts)
                };
                if local_web_url(&service.control_url, policy)
                    .map_err(failure)?
                    .1
                    != address
                {
                    return Err(failure(PolicyError::ExternalControl));
                }
            }
        }
        Ok(Self {
            client: http_client(renderer.local_address, timeout)?,
            renderer,
            policy,
            transport_error: Arc::default(),
        })
    }

    pub fn transport_error(&self) -> bool {
        self.transport_error.load(Ordering::Relaxed)
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    async fn invoke(
        &self,
        endpoint: Option<&ServiceEndpoint>,
        action: SoapAction,
        args: &[(&str, &str)],
        cancel: &CancellationToken,
    ) -> Operation<String> {
        let since = Instant::now();
        let mut status = None;
        let mut nonconforming_body = None;
        let result = async {
            if cancel.is_cancelled() {
                return Err(DlnaError::new(ErrorCode::Cancelled));
            }
            let endpoint = endpoint.ok_or_else(|| DlnaError::new(ErrorCode::Unavailable))?;
            let service_type = if matches!(action, SoapAction::GetVolume | SoapAction::SetVolume) {
                "urn:schemas-upnp-org:service:RenderingControl:1"
            } else {
                &endpoint.service_type
            };
            let body = action_request(service_type, action, args)?;
            let (url, _) = local_web_url(&endpoint.control_url, self.policy)?;
            let reply = http_request(
                &self.client,
                url,
                Some((service_type, action.as_str(), body)),
                dlna_policy::MAX_SOAP_BYTES,
                cancel,
            )
            .await?;
            status = Some(reply.status);
            let parsed = validate_soap_response(&reply.body, action);
            if let Err(PolicyError::SoapFault(code)) = parsed {
                return Err(DlnaError::from(PolicyError::SoapFault(code)).status(reply.status));
            }
            if !(200..300).contains(&reply.status) {
                return Err(DlnaError::new(ErrorCode::HttpStatus).status(reply.status));
            }
            if let Err(error) = parsed {
                if matches!(
                    action,
                    SoapAction::GetProtocolInfo
                        | SoapAction::GetTransportInfo
                        | SoapAction::GetMediaInfo
                        | SoapAction::GetPositionInfo
                        | SoapAction::GetVolume
                        | SoapAction::SetVolume
                ) {
                    return Err(DlnaError::from(error).status(reply.status));
                }
                // Parsing is still bounded, and a recognizable Fault wins above.
                nonconforming_body = Some(error);
            }
            Ok(reply.body)
        }
        .await;
        let mut stage = StageResult::new(Stage::Action(action), since, status, &result);
        stage.nonconforming_body = nonconforming_body;
        stage.context = Some(self.renderer.context.clone());
        Operation {
            result,
            stages: vec![stage],
            dropped_stages: 0,
        }
    }

    async fn transport(
        &self,
        action: SoapAction,
        args: &[(&str, &str)],
        cancel: &CancellationToken,
    ) -> Operation<String> {
        self.invoke(
            Some(&self.renderer.description.av_transport),
            action,
            args,
            cancel,
        )
        .await
    }

    /// GetProtocolInfo is advisory in all states, including not yet queried.
    pub async fn get_protocol_info(&self, cancel: &CancellationToken) -> Operation<Vec<String>> {
        parsed(
            self.invoke(
                self.renderer.description.connection_manager.as_ref(),
                SoapAction::GetProtocolInfo,
                &[],
                cancel,
            )
            .await,
            parse_sink_protocol_info,
        )
    }

    /// Stop errors are recorded and ignored here. Standalone stop still reports errors.
    pub async fn start(
        &self,
        request: StartRequest<'_>,
        cancel: &CancellationToken,
    ) -> Operation<StartResult> {
        self.start_with_delivery(request, cancel, None).await
    }

    pub async fn start_with_delivery(
        &self,
        request: StartRequest<'_>,
        cancel: &CancellationToken,
        delivery: Option<(&cast_http::CastEndpoint, u64, DeliveryPolicy)>,
    ) -> Operation<StartResult> {
        self.start_observed(request, cancel, delivery, None).await
    }

    pub(crate) async fn start_observed(
        &self,
        request: StartRequest<'_>,
        cancel: &CancellationToken,
        delivery: Option<(&cast_http::CastEndpoint, u64, DeliveryPolicy)>,
        transition: Option<diagnostics::TransitionTrace>,
    ) -> Operation<StartResult> {
        let mut stages = Vec::new();
        let since = Instant::now();
        let deadline = matches!(delivery, Some((_, _, DeliveryPolicy::CandidateTrack)))
            .then(|| tokio::time::Instant::now() + CANDIDATE_DELIVERY_LIMIT);
        let start = self.start_inner(
            request,
            cancel,
            delivery,
            deadline,
            &mut stages,
            transition.as_ref(),
        );
        let result = if let Some(deadline) = deadline {
            match tokio::time::timeout_at(deadline, start).await {
                Ok(result) => result,
                Err(_) => {
                    let result = Err(DlnaError::new(ErrorCode::ReceiverStalled));
                    let mut stage =
                        StageResult::new(Stage::DeliveryConfirmation, since, None, &result)
                            .for_device(&self.renderer.context);
                    stage.attempt = if stages
                        .iter()
                        .any(|s| s.stage == Stage::DeliveryConfirmation)
                    {
                        2
                    } else {
                        1
                    };
                    stages.push(stage);
                    result
                }
            }
        } else {
            start.await
        };
        Operation {
            result,
            stages,
            dropped_stages: 0,
        }
    }

    async fn start_inner(
        &self,
        request: StartRequest<'_>,
        cancel: &CancellationToken,
        delivery: Option<(&cast_http::CastEndpoint, u64, DeliveryPolicy)>,
        candidate_deadline: Option<tokio::time::Instant>,
        stages: &mut Vec<StageResult>,
        transition: Option<&diagnostics::TransitionTrace>,
    ) -> Result<StartResult, DlnaError> {
        if cancel.is_cancelled() {
            return Err(DlnaError::new(ErrorCode::Cancelled));
        }
        if local_url(request.uri, self.policy)?.1 != self.renderer.local_address {
            return Err(PolicyError::RouteNotLocal.into());
        }
        let (entries, protocol_info_state) = match request.capabilities {
            CapabilityQuery::Query => {
                let mut operation = self.get_protocol_info(cancel).await;
                if operation
                    .result
                    .as_ref()
                    .is_err_and(|error| !error.is_cancelled())
                {
                    operation.stages[0].disposition = Disposition::Ignored;
                }
                stages.extend(operation.stages);
                match operation.result {
                    Ok(entries) => {
                        let state = if entries.is_empty() {
                            ProtocolInfoState::Empty
                        } else {
                            ProtocolInfoState::Reported
                        };
                        (entries, state)
                    }
                    Err(error) if error.is_cancelled() => return Err(error),
                    Err(_) => (Vec::new(), ProtocolInfoState::Unavailable),
                }
            }
            CapabilityQuery::Skip => (Vec::new(), ProtocolInfoState::NotChecked),
            CapabilityQuery::Known(entries) => {
                let state = if entries.is_empty() {
                    ProtocolInfoState::Empty
                } else {
                    ProtocolInfoState::Reported
                };
                (entries, state)
            }
        };
        let protocol_info = live_protocol_info(&entries);
        let metadata = media_item(request.uri, request.title, &protocol_info, request.file);
        let auto_live = matches!(delivery, Some((_, _, DeliveryPolicy::AutoLive)));
        let mut readback_started = false;
        let mut confirmed_set = None;
        for attempt in 1..=2 {
            let confirm_by = candidate_deadline
                .filter(|_| attempt == 2)
                .map(|deadline| deadline - RETRY_SET_PLAY_AND_BODY);
            if let Some(trace) = transition {
                trace.start();
            }
            let stopped = self
                .stop_for_start(cancel, stages, confirm_by, transition)
                .await?;
            let receipt = delivery.map(|(endpoint, generation, policy)| {
                if let Some(trace) = transition {
                    endpoint.observe_get(generation, trace.clone());
                }
                endpoint.expect_get(
                    generation,
                    matches!(
                        policy,
                        DeliveryPolicy::CandidateTrack | DeliveryPolicy::RestoreTrack
                    ),
                )
            });
            // A receiver can pull as soon as SetURI arrives, or wait for Play.
            // A slow SetURI acknowledgement must not consume the latter's window.
            if let Some(trace) = transition {
                trace.set_uri();
            }
            let set_at = tokio::time::Instant::now();
            let play_sent = self
                .set_and_play(request.uri, &metadata, cancel, stages)
                .await?;
            // Keep diagnostic SOAP traffic out of the SetURI/Play exchange.
            let _observer = transition
                .filter(|_| receipt.is_some())
                .map(|trace| self.sample_until_get(trace.clone()));
            if let Some(trace) = transition
                && !readback_started
            {
                self.observe_current_uri(request.uri, cancel.clone(), trace.clone());
                readback_started = true;
            }
            let deadline = play_sent + Duration::from_secs(if auto_live { 10 } else { 3 });
            let Some(mut receipt) = receipt else { break };
            let late = match delivery {
                Some((
                    endpoint,
                    generation,
                    DeliveryPolicy::RetryOnce | DeliveryPolicy::LiveSeek,
                )) if attempt == 2 => endpoint.watch_get(generation, play_sent, deadline),
                _ => None,
            };
            let since = Instant::now();
            let mut accepted = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(DlnaError::new(ErrorCode::Cancelled)),
                result = tokio::time::timeout_at(deadline, &mut receipt) => {
                    if let (Some(watch), Ok(Ok(at))) = (&late, &result) { watch.arrived(*at); }
                    matches!(result, Ok(Ok(at)) if at <= deadline)
                }
            };
            if !accepted
                && attempt == 1
                && let Some((endpoint, generation, DeliveryPolicy::LiveSeek)) = delivery
            {
                // Keep this receipt armed through the cutoff, including when
                // Play acknowledged late. Never extend the second attempt.
                let cutoff = deadline + Duration::from_millis(500);
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(DlnaError::new(ErrorCode::Cancelled)),
                    _ = tokio::time::sleep_until(cutoff) => {}
                }
                accepted = endpoint.confirm_live_seek_get(generation, deadline, cutoff);
            }
            let result = if accepted {
                if late.is_some()
                    && let Some((endpoint, _, _)) = delivery
                {
                    endpoint.cancel_watch();
                }
                Ok(())
            } else {
                let mut error = DlnaError::new(ErrorCode::ReceiverStalled);
                error.late_get = late;
                Err(error)
            };
            let mut stage = StageResult::new(Stage::DeliveryConfirmation, since, None, &result)
                .for_device(&self.renderer.context);
            stage.attempt = attempt;
            // Retrying would send another Stop/SetURI for an address
            // the Host no longer serves. The session must bind a new one.
            if !accepted
                && attempt == 1
                && !auto_live
                && !delivery.is_some_and(|(endpoint, _, _)| endpoint.is_closed())
            {
                stage.disposition = Disposition::Retrying;
                stages.push(stage);
                continue;
            }
            stages.push(stage);
            result?;
            // Our generation's endpoint observed the GET. A Play response
            // alone, or a stop with no non-playing observation, isn't enough.
            confirmed_set = stopped.then_some(set_at);
            break;
        }
        Ok(StartResult {
            protocol_info,
            protocol_info_state,
            confirmed_set,
        })
    }

    /// Gives the receiver the address and starts it. Returns when the Play that
    /// worked was sent, because the receiver's time to fetch counts from there.
    ///
    /// Each stage is kept before anything else happens: a caller with a time
    /// limit drops this future and still wants to know how far it came.
    async fn set_and_play(
        &self,
        uri: &str,
        metadata: &str,
        cancel: &CancellationToken,
        stages: &mut Vec<StageResult>,
    ) -> Result<tokio::time::Instant, DlnaError> {
        let offer = self.set_uri(uri, metadata, cancel).await;
        // Metadata are optional, and some receivers stumble only over them.
        let refused = offer
            .result
            .as_ref()
            .is_err_and(|error| !metadata.is_empty() && error.metadata_retry());
        let mut set = keep_stages(stages, offer, 1, refused);
        if refused {
            set = keep_stages(stages, self.set_uri(uri, "", cancel).await, 2, false);
        }
        set?;

        let mut sent = tokio::time::Instant::now();
        let play = self.play(cancel).await;
        // A receiver that is still loading refuses with many codes, or does not
        // answer at all. If it plays already, a second Play changes nothing.
        let early = play
            .result
            .as_ref()
            .is_err_and(|error| !error.is_cancelled());
        let mut played = keep_stages(stages, play, 1, early);
        if early {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(DlnaError::new(ErrorCode::Cancelled)),
                _ = tokio::time::sleep(PLAY_AGAIN_AFTER) => {}
            }
            sent = tokio::time::Instant::now();
            played = keep_stages(stages, self.play(cancel).await, 2, false);
        }
        played.map(|()| sent)
    }

    fn sample_until_get(&self, trace: diagnostics::TransitionTrace) -> tokio_util::sync::DropGuard {
        let client = self.clone();
        let cancel = CancellationToken::new();
        let guard = cancel.clone().drop_guard();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
                if !trace.awaiting_get() {
                    break;
                }
                let poll = client.get_transport_info(&cancel).await;
                if !cancel.is_cancelled() {
                    trace.capture(poll.result.ok());
                }
            }
        });
        guard
    }

    fn observe_current_uri(
        &self,
        uri: &str,
        cancel: CancellationToken,
        trace: diagnostics::TransitionTrace,
    ) {
        let client = self.clone();
        let sent = uri.to_owned();
        tokio::spawn(async move {
            let reply = client
                .transport(SoapAction::GetMediaInfo, &[("InstanceID", "0")], &cancel)
                .await;
            let reported = reply
                .result
                .ok()
                .and_then(|body| dlna_policy::parse_current_uri(&body).ok());
            trace.readback(diagnostics::UriCheck::compare(&sent, reported.as_deref()));
        });
    }

    async fn stop_for_start(
        &self,
        cancel: &CancellationToken,
        stages: &mut Vec<StageResult>,
        confirm_by: Option<tokio::time::Instant>,
        transition: Option<&diagnostics::TransitionTrace>,
    ) -> Result<bool, DlnaError> {
        let mut stopping = self.stop(cancel).await;
        if let Err(error) = &stopping.result {
            if error.is_cancelled() {
                stages.extend(stopping.stages);
                return Err(error.clone());
            }
            stopping.stages[0].disposition = Disposition::Ignored;
        }
        stages.extend(stopping.stages);
        let since = Instant::now();
        let full_confirmation = tokio::time::Instant::now() + Duration::from_millis(1500);
        let deadline = confirm_by
            .unwrap_or(full_confirmation)
            .min(full_confirmation);
        let confirm = async {
            loop {
                let mut poll = self.get_transport_info(cancel).await;
                if let Some(trace) = transition {
                    trace.capture(poll.result.as_ref().ok().copied());
                }
                if matches!(
                    poll.result,
                    Ok(TransportState::Stopped | TransportState::NoMedia)
                ) {
                    poll.stages[0].elapsed = since.elapsed();
                    stages.extend(poll.stages);
                    break;
                }
                poll.stages[0].disposition = Disposition::Ignored;
                stages.extend(poll.stages);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(DlnaError::new(ErrorCode::Cancelled)),
            result = tokio::time::timeout_at(deadline, confirm) => {
                if result.is_err() {
                    let mut stage = StageResult::new(Stage::StopUnconfirmed, since, None,
                        &Err::<(),_>(DlnaError::new(ErrorCode::Timeout))).for_device(&self.renderer.context);
                    stage.disposition = Disposition::Ignored;
                    stages.push(stage);
                }
                Ok(result.is_ok())
            }
        }
    }

    pub async fn set_uri(
        &self,
        uri: &str,
        metadata: &str,
        cancel: &CancellationToken,
    ) -> Operation<()> {
        // Public commands enforce the same route as start, even outside its sequence.
        if let Err(error) = local_url(uri, self.policy)
            .map_err(DlnaError::from)
            .and_then(|(_, address)| {
                if address == self.renderer.local_address {
                    Ok(())
                } else {
                    Err(PolicyError::RouteNotLocal.into())
                }
            })
        {
            let result = Err(error);
            return Operation {
                stages: vec![
                    StageResult::new(
                        Stage::Action(SoapAction::SetAVTransportURI),
                        Instant::now(),
                        None,
                        &result,
                    )
                    .for_device(&self.renderer.context),
                ],
                result,
                dropped_stages: 0,
            };
        }
        unit(
            self.transport(
                SoapAction::SetAVTransportURI,
                &[
                    ("InstanceID", "0"),
                    ("CurrentURI", uri),
                    ("CurrentURIMetaData", metadata),
                ],
                cancel,
            )
            .await,
        )
    }

    pub async fn stop(&self, cancel: &CancellationToken) -> Operation<()> {
        unit(
            self.transport(SoapAction::Stop, &[("InstanceID", "0")], cancel)
                .await,
        )
    }
    pub async fn play(&self, cancel: &CancellationToken) -> Operation<()> {
        unit(
            self.transport(
                SoapAction::Play,
                &[("InstanceID", "0"), ("Speed", "1")],
                cancel,
            )
            .await,
        )
    }
    pub async fn pause(&self, cancel: &CancellationToken) -> Operation<()> {
        unit(
            self.transport(SoapAction::Pause, &[("InstanceID", "0")], cancel)
                .await,
        )
    }
    pub async fn seek(&self, position: Duration, cancel: &CancellationToken) -> Operation<()> {
        let target = format_upnp_time(position);
        unit(
            self.transport(
                SoapAction::Seek,
                &[
                    ("InstanceID", "0"),
                    ("Unit", "REL_TIME"),
                    ("Target", &target),
                ],
                cancel,
            )
            .await,
        )
    }
    pub async fn get_transport_info(
        &self,
        cancel: &CancellationToken,
    ) -> Operation<TransportState> {
        let operation = self
            .transport(SoapAction::GetTransportInfo, &[("InstanceID", "0")], cancel)
            .await;
        if let Ok(body) = &operation.result {
            self.transport_error
                .store(dlna_policy::transport_error(body), Ordering::Relaxed);
        }
        parsed(operation, transport_state)
    }
    pub async fn get_position_info(&self, cancel: &CancellationToken) -> Operation<PositionInfo> {
        self.position_for("", None, cancel).await.0
    }

    /// A single paired observation at delivery, before any live-consumption
    /// wait or file Seek. Never learn from an ordinary poll or a later Play.
    pub(crate) async fn starting_alias(
        &self,
        published: &str,
        start: &StartResult,
        cancel: &CancellationToken,
        observed: impl FnOnce(Instant, Option<TransportState>),
    ) -> Option<dlna_policy::TrackAlias> {
        let now = tokio::time::Instant::now();
        let deadline =
            (start.confirmed_set? + Duration::from_secs(3)).min(now + Duration::from_millis(600));
        if now >= deadline {
            return None;
        }
        tokio::time::timeout_at(deadline, async {
            let state = self.get_transport_info(cancel).await.result.ok();
            observed(Instant::now(), state);
            if state? != TransportState::Playing {
                return None;
            }
            let body = self
                .transport(SoapAction::GetPositionInfo, &[("InstanceID", "0")], cancel)
                .await
                .result
                .ok()?;
            if cancel.is_cancelled() || tokio::time::Instant::now() >= deadline {
                return None;
            }
            dlna_policy::start_alias(&body, published)
        })
        .await
        .ok()
        .flatten()
    }

    pub(crate) async fn position_for(
        &self,
        published: &str,
        alias: Option<&dlna_policy::TrackAlias>,
        cancel: &CancellationToken,
    ) -> (
        Operation<PositionInfo>,
        dlna_policy::TrackRelation,
        Option<Duration>,
        Option<&'static str>,
    ) {
        let response = self
            .transport(SoapAction::GetPositionInfo, &[("InstanceID", "0")], cancel)
            .await;
        // Even a malformed RelTime must not hide a valid foreign TrackURI.
        let relation = response
            .result
            .as_ref()
            .ok()
            .filter(|_| !published.is_empty())
            .map(|body| dlna_policy::track_relation_with_alias(body, published, alias))
            .unwrap_or_default();
        let place = response
            .result
            .as_ref()
            .ok()
            .filter(|_| relation == dlna_policy::TrackRelation::Different)
            .and_then(|body| {
                let own = &self.renderer.description.location;
                dlna_policy::other_track_place(body, own)
            });
        // A malformed duration still fails the ordinary position operation,
        // including its stage and all playback decisions. Only handback can
        // use the recovered RelTime. Never parse the SOAP response twice.
        let mut handback = None;
        let operation = parsed(response, |body| {
            let info = parse_position_info(body)?;
            if info.invalid_duration {
                handback = info.position;
                return Err(PolicyError::InvalidTime);
            }
            Ok(info)
        });
        (operation, relation, handback, place)
    }

    pub async fn get_volume(&self, cancel: &CancellationToken) -> Operation<u8> {
        parsed(
            self.invoke(
                self.renderer.description.rendering_control.as_ref(),
                SoapAction::GetVolume,
                &[("InstanceID", "0"), ("Channel", "Master")],
                cancel,
            )
            .await,
            parse_volume,
        )
    }

    pub async fn set_volume(&self, volume: u8, cancel: &CancellationToken) -> Operation<()> {
        unit(
            self.invoke(
                self.renderer.description.rendering_control.as_ref(),
                SoapAction::SetVolume,
                &[
                    ("InstanceID", "0"),
                    ("Channel", "Master"),
                    ("DesiredVolume", &volume.min(100).to_string()),
                ],
                cancel,
            )
            .await,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorDecision {
    /// The receiver said what it does. Doing nothing is an answer too.
    Observed,
    /// It answered, but not what was asked.
    ProtocolFailure,
    /// This time it did not answer.
    TransientFailure,
    /// It has no useful answer to this question, so it is asked only now and then.
    Disabled,
    /// It has not answered for several polls.
    Disconnected,
    Cancelled,
}

#[derive(Debug)]
pub struct MonitorSample {
    pub decision: MonitorDecision,
    pub state: Option<TransportState>,
    /// None if nothing was asked or the caller did not wait for the answer.
    pub operation: Option<Operation<TransportState>>,
}

impl MonitorSample {
    fn without_answer(decision: MonitorDecision) -> Self {
        Self {
            decision,
            state: None,
            operation: None,
        }
    }
}

/// What the last polls showed about the link to the receiver, and how many of
/// them in a row. A poll of another kind begins a new row.
#[derive(Clone, Copy, Debug, Default)]
enum Link {
    #[default]
    Good,
    Refusing(u8),
    Silent(u8),
}

/// Asks a receiver what it does, and learns how well it can be asked. Whether
/// a song or the casting is over is not decided here.
#[derive(Clone, Debug, Default)]
pub struct TransportMonitor {
    link: Link,
    /// The end of the pause, as long as the receiver is asked only now and then.
    retry_at: Option<Instant>,
    /// The pauses since the last good answer, counted up to the longest one.
    retry_step: u8,
}

impl TransportMonitor {
    /// The receiver has not refused to say what it does, as far as is known.
    pub(crate) fn answers(&self) -> bool {
        !matches!(self.link, Link::Refusing(_))
    }
    pub async fn poll(
        &mut self,
        client: &ControlClient,
        cancel: &CancellationToken,
    ) -> MonitorSample {
        if cancel.is_cancelled() {
            return MonitorSample::without_answer(MonitorDecision::Cancelled);
        }
        if let Some(at) = self.retry_at {
            if at.saturating_duration_since(Instant::now()) > EARLY_POLL {
                return MonitorSample::without_answer(MonitorDecision::Disabled);
            }
            // Before the question, because the caller may drop it on its way.
            self.pause_longer();
        }
        let operation = client.get_transport_info(cancel).await;
        MonitorSample {
            decision: self.judge(&operation.result),
            state: operation.result.as_ref().ok().copied(),
            operation: Some(operation),
        }
    }

    /// The caller gave the last poll up before it returned.
    pub(crate) fn timed_out(&mut self) -> MonitorSample {
        self.note_silence();
        MonitorSample::without_answer(MonitorDecision::TransientFailure)
    }

    fn judge(&mut self, answer: &Result<TransportState, DlnaError>) -> MonitorDecision {
        match answer {
            // A receiver with a word of its own for this state will use it again,
            // so one such answer weighs as much as a whole row.
            Ok(TransportState::Unknown) => self.note_refusal(POLLS_IN_A_ROW),
            Ok(_) => {
                *self = Self::default();
                MonitorDecision::Observed
            }
            Err(error) if error.is_cancelled() => MonitorDecision::Cancelled,
            // With a status, the head of an answer came: the receiver is there.
            Err(error) if error.is_network() && error.http_status.is_none() => {
                if self.note_silence() < POLLS_IN_A_ROW {
                    MonitorDecision::TransientFailure
                } else {
                    MonitorDecision::Disconnected
                }
            }
            Err(_) => self.note_refusal(1),
        }
    }

    fn note_refusal(&mut self, weight: u8) -> MonitorDecision {
        let before = match self.link {
            Link::Refusing(polls) => polls,
            Link::Good | Link::Silent(_) => 0,
        };
        let polls = before.saturating_add(weight);
        self.link = Link::Refusing(polls);
        if self.retry_at.is_some() {
            self.pause();
        } else if polls >= POLLS_IN_A_ROW {
            self.pause_longer();
        } else {
            return MonitorDecision::ProtocolFailure;
        }
        MonitorDecision::Disabled
    }

    /// Returns for how many polls the receiver has been silent.
    fn note_silence(&mut self) -> u8 {
        let before = match self.link {
            Link::Silent(polls) => polls,
            Link::Good | Link::Refusing(_) => 0,
        };
        let polls = before.saturating_add(1);
        self.link = Link::Silent(polls);
        if self.retry_at.is_some() {
            self.pause();
        }
        polls
    }

    fn pause_longer(&mut self) {
        self.retry_step = self.retry_step.saturating_add(1).min(LONGEST_PAUSE);
        self.pause();
    }

    /// Counts from now: a slow question must not use its own pause up.
    fn pause(&mut self) {
        self.retry_at = Some(Instant::now() + Duration::from_secs(1 << self.retry_step));
    }
}

/// Adds the stages of one exchange. `again`: another attempt follows it.
fn keep_stages<T>(
    stages: &mut Vec<StageResult>,
    operation: Operation<T>,
    attempt: u8,
    again: bool,
) -> Result<T, DlnaError> {
    stages.extend(operation.stages.into_iter().map(|mut stage| {
        stage.attempt = attempt;
        if again {
            stage.disposition = Disposition::Retrying;
        }
        stage
    }));
    operation.result
}

fn unit(operation: Operation<String>) -> Operation<()> {
    Operation {
        result: operation.result.map(|_| ()),
        stages: operation.stages,
        dropped_stages: operation.dropped_stages,
    }
}

fn parsed<T>(
    mut operation: Operation<String>,
    parse: impl FnOnce(&str) -> Result<T, PolicyError>,
) -> Operation<T> {
    let result = operation.result.and_then(|body| {
        parse(&body).map_err(|error| {
            let mut error = DlnaError::from(error);
            if let Some(stage) = operation.stages.last_mut() {
                error.http_status = stage.http_status;
                stage.result = Err(error.clone());
            }
            error
        })
    });
    Operation {
        result,
        stages: operation.stages,
        dropped_stages: operation.dropped_stages,
    }
}

#[cfg(test)]
mod tests;
