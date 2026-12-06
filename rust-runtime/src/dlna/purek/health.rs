// Adapted from bilikara-next 7750dca, native_host/purek/health.rs (MIT),
// including dd88c12, and ChunK-Helper 3b00533, Network/RendererHealthMonitor.cs
// (MIT). Rewritten with T2 cancellation. See THIRD_PARTY_NOTICES.md.

use super::*;

pub const NORMAL_INTERVAL: Duration = Duration::from_secs(20);
pub const RETRY_INTERVAL: Duration = Duration::from_secs(1);
pub(super) const FAILURE_LIMIT: u8 = 5;
const DELIVERY_RECENT: Duration = Duration::from_secs(15);
const TRANSPORT_RECENT: Duration = Duration::from_secs(10);
const DESCRIPTION_GRACE: Duration = Duration::from_secs(120);
const VETO_BACKOFF: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    NORMAL_INTERVAL,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthState {
    Online,
    Suspect,
    Offline,
    IdentityChanged,
    Cancelled,
    Released,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VetoReason {
    PlayingPositionAdvanced,
    RecentDelivery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct HealthVeto {
    count: u64,
    reason: VetoReason,
}

#[derive(Default)]
pub(super) struct Checks {
    failures: usize,
    playing_progress: Option<(u64, Instant)>,
    last_veto: Option<HealthVeto>,
    first_failure: Option<Instant>,
    last_total_bytes: u64,
    last_byte_at: Option<Instant>,
}
impl Checks {
    fn bytes(&mut self, total: u64, now: Instant) {
        if total > self.last_total_bytes {
            self.last_total_bytes = total;
            self.last_byte_at = Some(now);
        }
    }
    fn transport_poll(
        &mut self,
        generation: u64,
        state: Option<dlna_policy::TransportState>,
        advanced: Option<bool>,
        at: Instant,
    ) {
        use dlna_policy::TransportState::Playing;
        match (state, advanced) {
            (Some(Playing), Some(true)) => self.playing_progress = Some((generation, at)),
            // A repeated timestamp does not refresh a previous positive sample.
            (Some(Playing), Some(false)) => self.retain_generation(Some(generation)),
            _ => self.playing_progress = None,
        }
    }

    fn retain_generation(&mut self, generation: Option<u64>) {
        self.playing_progress = self
            .playing_progress
            .filter(|(g, _)| Some(*g) == generation);
    }

    fn recent_delivery(&self, now: Instant) -> bool {
        self.last_byte_at
            .is_some_and(|at| now.saturating_duration_since(at) < DELIVERY_RECENT)
    }
    fn veto_deadline(&self, reason: VetoReason) -> Option<Instant> {
        match reason {
            VetoReason::PlayingPositionAdvanced => {
                self.playing_progress.map(|(_, at)| at + TRANSPORT_RECENT)
            }
            VetoReason::RecentDelivery => Some(
                (self.last_byte_at? + DELIVERY_RECENT).min(self.first_failure? + DESCRIPTION_GRACE),
            ),
        }
    }

    fn failed(&mut self, now: Instant) -> HealthState {
        self.failures = self.failures.saturating_add(1);
        self.first_failure.get_or_insert(now);
        if self.failures < usize::from(FAILURE_LIMIT) {
            return HealthState::Suspect;
        }
        let Some(reason) = [
            VetoReason::PlayingPositionAdvanced,
            VetoReason::RecentDelivery,
        ]
        .into_iter()
        .find(|&reason| self.veto_deadline(reason).is_some_and(|until| now < until)) else {
            return HealthState::Offline;
        };
        self.last_veto = Some(HealthVeto {
            count: self.last_veto.map_or(1, |v| v.count.saturating_add(1)),
            reason,
        });
        HealthState::Suspect
    }
    fn healthy(&mut self) {
        self.failures = 0;
        self.first_failure = None;
    }
    fn next_probe(&self, last_probe: Instant, now: Instant) -> Instant {
        if self.failures == 0 {
            return last_probe + NORMAL_INTERVAL;
        }
        let retry = last_probe + RETRY_INTERVAL;
        let Some(step) = self.failures.checked_sub(usize::from(FAILURE_LIMIT)) else {
            return retry;
        };
        // Either form of evidence can sustain the veto. Re-evaluate when the
        // last one expires, or earlier if the worker observes a negative poll.
        let valid_until = self
            .veto_deadline(VetoReason::PlayingPositionAdvanced)
            .max(self.veto_deadline(VetoReason::RecentDelivery));
        match valid_until {
            Some(until) if now < until => {
                let backoff = VETO_BACKOFF[step.min(VETO_BACKOFF.len() - 1)];
                (last_probe + backoff).min(until.max(retry))
            }
            _ => retry,
        }
    }
}

impl Session {
    /// Supply the cumulative bytes actually delivered by this admitted T4 lease.
    /// Repeated counters, open connections and elapsed playback time add no evidence.
    pub fn record_delivery(&mut self, total_bytes: u64) {
        self.health.bytes(total_bytes, Instant::now());
    }

    pub(crate) fn record_output_delivery(&mut self, generation: Option<u64>, total_bytes: u64) {
        self.health.retain_generation(generation);
        self.record_delivery(total_bytes);
    }

    /// Only the receiver's measured position from the same completed transport poll qualifies.
    pub(crate) fn record_transport_poll(
        &mut self,
        generation: u64,
        state: Option<dlna_policy::TransportState>,
        advanced: Option<bool>,
        at: Instant,
    ) {
        self.health.transport_poll(generation, state, advanced, at);
    }

    pub fn health_interval(&self) -> Duration {
        let now = Instant::now();
        self.health.next_probe(now, now).duration_since(now)
    }

    pub(crate) fn next_health_probe(&self, last_probe: Instant) -> Instant {
        self.health.next_probe(last_probe, Instant::now())
    }

    /// A single command worker can select this deadline alongside its own
    /// health/command deadlines instead of borrowing the lease in `maintain`.
    pub fn announcement_delay(&self) -> Option<Duration> {
        self.is_registered().then(|| {
            self.next_announcement
                .saturating_duration_since(Instant::now())
        })
    }

    pub async fn renew_announcement(&mut self, cancel: &CancellationToken) -> Option<PhaseResult> {
        if self.announcement_delay()? > Duration::ZERO {
            return None;
        }
        let stage = self.announcement(true, cancel).await;
        self.next_announcement = Instant::now() + ANNOUNCE_INTERVAL;
        Some(stage)
    }

    /// One immediate sample for a worker/self-test. `maintain` owns scheduling.
    pub async fn poll_health(&mut self, cancel: &CancellationToken) -> PureKOperation<HealthState> {
        self.poll_health_with_delivery_time(cancel, || None).await
    }

    pub(crate) async fn poll_health_with_delivery_time(
        &mut self,
        cancel: &CancellationToken,
        last_delivery: impl Fn() -> Option<Instant>,
    ) -> PureKOperation<HealthState> {
        if self.closed {
            return PureKOperation {
                result: Ok(HealthState::Released),
                stages: Vec::new(),
            };
        }
        let mut stages = Vec::new();
        let since = Instant::now();
        let route = self.client.route(self.target, &mut self.context, cancel);
        stages.push(route_stage(
            since,
            &route,
            self.target,
            &self.context,
            self.client.policy,
        ));
        let route = match route {
            Ok(local) => local,
            Err(error) => {
                let now = Instant::now();
                let state = if error.cause.is_cancelled() {
                    HealthState::Cancelled
                } else {
                    self.health.failed(now)
                };
                let mut stage = PhaseResult::new(
                    Phase::Health,
                    since,
                    &Err::<(), _>(error),
                    Some(&self.context),
                );
                stage.facts.consecutive_failures = self.health.failures;
                stage.facts.recent_delivery = self.health.recent_delivery(now);
                if state == HealthState::Suspect {
                    stage.stage.disposition = Disposition::Retrying;
                }
                stages.push(stage);
                return self.finish_health(state, stages, now, last_delivery).await;
            }
        };
        self.local = route;
        let (observed, mut stage) = self.read_description(Phase::Health, cancel).await;
        let now = Instant::now();
        let state = match observed {
            Ok(description) => {
                let previous = self.description.as_ref().expect("session description");
                let same = description.udn.eq_ignore_ascii_case(&previous.udn);
                stage.facts.udn_same = Some(same);
                stage.facts.registration_endpoint_changed =
                    Some(description.manager != previous.manager);
                stage.facts.services_changed_after_auth =
                    Some(description.services_changed(previous));
                let route_changed = self
                    .registration
                    .as_ref()
                    .is_some_and(|registration| registration.local != route);
                stage.facts.route_changed = Some(route_changed);
                if !same {
                    register::fail_stage(
                        &mut stage,
                        &PureKError::new(
                            PureKErrorCode::IdentityChanged,
                            DlnaError::new(ErrorCode::Unavailable),
                        ),
                    );
                    HealthState::IdentityChanged
                } else if route_changed && self.room.kind() == RoomKind::Home {
                    // Release the old routed IP and require an explicit new connection.
                    register::fail_stage(
                        &mut stage,
                        &PureKError::new(
                            PureKErrorCode::RouteChanged,
                            DlnaError::new(ErrorCode::RouteUnavailable),
                        ),
                    );
                    HealthState::Offline
                } else if route_changed {
                    // Reuse confirmation's identity check, single re-registration
                    // and original-IP cleanup. Never re-register a new UDN.
                    stages.push(stage);
                    let result = self.confirm(cancel, &mut stages).await;
                    let state = match result {
                        Ok(()) => {
                            self.health.healthy();
                            HealthState::Online
                        }
                        Err(error) if error.cause.is_cancelled() => HealthState::Cancelled,
                        Err(error) if error.code == PureKErrorCode::IdentityChanged => {
                            HealthState::IdentityChanged
                        }
                        Err(_) => HealthState::Offline,
                    };
                    return self
                        .finish_health(state, stages, Instant::now(), last_delivery)
                        .await;
                } else {
                    self.description = Some(description);
                    self.health.healthy();
                    HealthState::Online
                }
            }
            Err(error) if error.cause.is_cancelled() => HealthState::Cancelled,
            Err(_) => self.health.failed(now),
        };
        stage.facts.consecutive_failures = self.health.failures;
        stage.facts.recent_delivery = self.health.recent_delivery(now);
        if state == HealthState::Suspect {
            stage.stage.disposition = Disposition::Retrying;
        }
        stages.push(stage);
        self.finish_health(state, stages, now, last_delivery).await
    }

    async fn finish_health(
        &mut self,
        state: HealthState,
        mut stages: Vec<PhaseResult>,
        now: Instant,
        last_delivery: impl Fn() -> Option<Instant>,
    ) -> PureKOperation<HealthState> {
        let mut first_failure = self.health.first_failure;
        let mut last = None;
        for stage in &mut stages {
            let description = matches!(stage.phase, Phase::Health | Phase::Confirm);
            // Confirmation after a route change can fail before its next read.
            // Retain that precise route/registration error as the terminal sample.
            let confirmation_failure = last.is_some()
                && matches!(stage.phase, Phase::Route | Phase::Register)
                && stage.stage.result.is_err();
            if description || confirmation_failure {
                if stage.stage.result.is_err() && first_failure.is_none() {
                    first_failure = stage.facts.observed_at;
                }
                stage.facts.health_read = true;
                last = Some(stage);
            }
        }
        if let Some(stage) = last {
            stage.facts.health_decision = Some(state);
            if state == HealthState::Suspect && self.health.failures >= usize::from(FAILURE_LIMIT) {
                stage.facts.veto = self.health.last_veto;
            }
            if state == HealthState::Offline {
                stage.facts.recent_delivery = self.health.recent_delivery(now);
                stage.facts.since_delivery = last_delivery()
                    .or(self.health.last_byte_at)
                    .map(|t| now.saturating_duration_since(t));
                stage.facts.since_first_failure =
                    first_failure.map(|t| now.saturating_duration_since(t));
            }
        }
        if matches!(
            state,
            HealthState::Offline | HealthState::IdentityChanged | HealthState::Cancelled
        ) {
            stages.extend(self.release().await.stages);
        }
        PureKOperation {
            result: Ok(state),
            stages,
        }
    }

    /// Await this in the AppState worker, with the admitted generation's token
    /// and T4 byte counter. Always attempts cleanup before returning, including
    /// cancellation. Callback records are bounded individually, never accumulated.
    pub async fn maintain(
        &mut self,
        cancel: &CancellationToken,
        mut delivered_bytes: tokio::sync::watch::Receiver<u64>,
        mut publish: impl FnMut(PhaseResult),
    ) -> HealthState {
        let mut last_probe = Instant::now();
        let mut evidence_open = true;
        // An old counter is not proof of bytes delivered just now.
        self.health.last_total_bytes = self
            .health
            .last_total_bytes
            .max(*delivered_bytes.borrow_and_update());
        let final_state = loop {
            if self.closed {
                break HealthState::Released;
            }
            let next_probe = self.next_health_probe(last_probe);
            let deadline = if self.registration.is_some() {
                next_probe.min(self.next_announcement)
            } else {
                next_probe
            };
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break HealthState::Cancelled,
                update = delivered_bytes.changed(), if evidence_open => {
                    if update.is_ok() { self.record_delivery(*delivered_bytes.borrow_and_update()); }
                    else { evidence_open = false; }
                }
                _ = tokio::time::sleep_until(deadline.into()) => {}
            }
            if let Some(stage) = self.renew_announcement(cancel).await {
                publish(stage);
            }
            if Instant::now() >= self.next_health_probe(last_probe) {
                let operation = self.poll_health(cancel).await;
                for stage in operation.stages {
                    publish(stage);
                }
                let state = operation.result.unwrap_or(HealthState::Offline);
                if !matches!(state, HealthState::Online | HealthState::Suspect) {
                    break state;
                }
                last_probe = Instant::now();
            }
        };
        for stage in self.release().await.stages {
            publish(stage);
        }
        final_state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn veto_backoff_uses_live_evidence_and_resets_on_recovery() {
        use dlna_policy::TransportState::{Playing, Stopped};
        let start = Instant::now();
        let mut checks = Checks::default();
        for (index, seconds) in [1, 1, 1, 1, 5, 10, 20, 20].into_iter().enumerate() {
            let last = start + Duration::from_secs(index as u64 * 20);
            checks.transport_poll(3, Some(Playing), Some(true), last);
            assert_eq!(checks.failed(last), HealthState::Suspect);
            let mut now = last;
            // Position keeps advancing during the wait. The deadline remains
            // anchored to the probe, even as the evidence window moves.
            for offset in (2..seconds).step_by(2) {
                now = last + Duration::from_secs(offset);
                assert!(checks.next_probe(last, now) > now);
                checks.transport_poll(3, Some(Playing), Some(true), now);
            }
            assert_eq!(
                checks.next_probe(last, now),
                last + Duration::from_secs(seconds)
            );
        }

        let last = start + Duration::from_secs(180);
        checks.transport_poll(3, Some(Playing), Some(true), last);
        assert_eq!(checks.failed(last), HealthState::Suspect);
        assert_eq!(checks.next_probe(last, last), last + TRANSPORT_RECENT);
        assert_eq!(
            checks.next_probe(last, last + TRANSPORT_RECENT),
            last + RETRY_INTERVAL
        );
        checks.transport_poll(3, Some(Stopped), None, last + Duration::from_secs(2));
        assert_eq!(
            checks.next_probe(last, last + Duration::from_secs(2)),
            last + RETRY_INTERVAL
        );
        assert_eq!(
            checks.failed(last + Duration::from_secs(2)),
            HealthState::Offline
        );

        checks.healthy();
        assert_eq!(checks.next_probe(last, last), last + NORMAL_INTERVAL);
        checks.transport_poll(3, Some(Playing), Some(true), last);
        assert_eq!(checks.failed(last), HealthState::Suspect);
        assert_eq!(checks.next_probe(last, last), last + RETRY_INTERVAL);
    }

    #[test]
    fn delivery_veto_backoff_ends_at_grace_even_when_bytes_keep_arriving() {
        let start = Instant::now();
        let mut checks = Checks::default();
        for second in 0..8 {
            let at = start + Duration::from_secs(second);
            checks.bytes(second + 1, at);
            assert_eq!(checks.failed(at), HealthState::Suspect);
        }
        let last = start + DESCRIPTION_GRACE - Duration::from_secs(4);
        checks.bytes(100, last);
        assert_eq!(checks.failed(last), HealthState::Suspect);
        assert_eq!(checks.next_probe(last, last), start + DESCRIPTION_GRACE);
        assert_eq!(
            checks.failed(start + DESCRIPTION_GRACE),
            HealthState::Offline
        );
    }

    #[test]
    fn long_veto_chain_exports_first_five_last_twenty_and_exact_drop_count() {
        use crate::dlna::diagnostics::{Platform, SessionTrace, TargetKind};
        let trace = || {
            SessionTrace::with_capacity(Platform::Windows, TargetKind::Purek, "1", "1", 1).unwrap()
        };
        let previous = trace();
        let connection = previous.begin_receiver_connection();
        let mut checks = Checks::default();
        let start = Instant::now();
        let failure = Err::<(), _>(PureKError::new(
            PureKErrorCode::Description,
            DlnaError::new(ErrorCode::HttpStatus).status(503),
        ));
        let mut phase = PhaseResult::new(Phase::Health, start, &failure, None);
        phase.facts.health_read = true;
        for i in 1..=1000 {
            let now = start + Duration::from_secs(i);
            checks.transport_poll(
                1,
                Some(dlna_policy::TransportState::Playing),
                Some(true),
                now,
            );
            assert_eq!(checks.failed(now), HealthState::Suspect);
            phase.facts.health_decision = Some(HealthState::Suspect);
            phase.facts.consecutive_failures = checks.failures;
            phase.facts.veto = checks.last_veto;
            previous.purek(connection, &phase);
        }
        let inspect = |evidence: &serde_json::Value| {
            let chain = evidence["health_failures"].as_array().unwrap();
            let indices: Vec<_> = chain
                .iter()
                .map(|v| v["consecutive_failures"].as_u64().unwrap())
                .collect();
            assert_eq!(indices, (1..=5).chain(981..=1000).collect::<Vec<_>>());
            assert_eq!(evidence["dropped_health_failures"], 975);
            assert_eq!(chain[24]["veto"]["count"], 996);
        };
        inspect(&previous.report().diagnostics()["cast"]["session_evidence"]);
        previous.archive_cancelled();
        let next = trace();
        next.inherit_history(
            &previous,
            crate::dlna::diagnostics::TraceReplacement::Connection,
        );
        inspect(&next.report().diagnostics()["cast"]["previous_sessions"][0]["evidence"]);

        let mut healthy = PhaseResult::new(Phase::Health, start, &Ok::<_, PureKError>(()), None);
        healthy.facts.health_read = true;
        previous.purek(connection, &healthy);
        inspect(&previous.report().diagnostics()["cast"]["session_evidence"]);
        phase.facts.consecutive_failures = 1;
        phase.facts.veto = None;
        previous.purek(connection, &phase);
        let report = previous.report();
        let evidence = &report.diagnostics()["cast"]["session_evidence"];
        assert_eq!(evidence["dropped_health_failures"], 0);
        assert_eq!(evidence["health_failures"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn buffered_file_stays_suspect_while_the_receiver_advances_beyond_description_grace() {
        let start = Instant::now();
        let mut checks = Checks::default();
        checks.bytes(128_000, start);
        for second in 20..=320 {
            let now = start + Duration::from_secs(second);
            if second % 2 == 0 {
                checks.transport_poll(
                    1,
                    Some(dlna_policy::TransportState::Playing),
                    Some(true),
                    now,
                );
            }
            assert!(!checks.recent_delivery(now));
            assert_eq!(checks.failed(now), HealthState::Suspect);
        }
        assert_eq!(checks.failures, 301);
        assert_eq!(
            checks.last_veto,
            Some(HealthVeto {
                count: 297,
                reason: VetoReason::PlayingPositionAdvanced
            })
        );
        // A stationary PLAYING sample cannot extend the last advancing poll.
        let last = start + Duration::from_secs(320);
        checks.transport_poll(
            1,
            Some(dlna_policy::TransportState::Playing),
            Some(false),
            last + Duration::from_secs(9),
        );
        assert_eq!(
            checks.failed(last + TRANSPORT_RECENT - Duration::from_millis(1)),
            HealthState::Suspect
        );
        assert_eq!(checks.failed(last + TRANSPORT_RECENT), HealthState::Offline);
    }

    #[test]
    fn stopped_failed_or_replaced_transport_cannot_veto_offline() {
        use dlna_policy::TransportState::{Playing, Stopped};
        let now = Instant::now();
        for (state, advance, generation) in [
            (Some(Stopped), Some(true), Some(1)),
            (None, None, Some(1)),                 // failed GetTransportInfo
            (Some(Playing), None, Some(1)),        // failed or missing position read
            (Some(Playing), Some(false), Some(2)), // new publication
            (Some(Playing), Some(false), None),    // no active publication
        ] {
            let mut checks = Checks::default();
            checks.transport_poll(1, Some(Playing), Some(true), now);
            checks.transport_poll(1, state, advance, now);
            checks.retain_generation(generation);
            for _ in 1..FAILURE_LIMIT {
                assert_eq!(checks.failed(now), HealthState::Suspect);
            }
            assert_eq!(checks.failed(now), HealthState::Offline);
            assert_eq!(checks.last_veto, None);
        }
    }

    #[test]
    fn only_fresh_actual_bytes_extend_description_grace_and_never_beyond_120_seconds() {
        let start = Instant::now();
        let mut checks = Checks::default();
        assert_eq!(checks.next_probe(start, start), start + NORMAL_INTERVAL);
        for second in 0..120 {
            checks.bytes(second + 1, start + Duration::from_secs(second));
            assert_eq!(
                checks.failed(start + Duration::from_secs(second)),
                HealthState::Suspect
            );
        }
        assert_eq!(checks.last_veto.unwrap().reason, VetoReason::RecentDelivery);
        checks.bytes(121, start + DESCRIPTION_GRACE);
        assert_eq!(
            checks.failed(start + DESCRIPTION_GRACE),
            HealthState::Offline
        );
        checks.healthy();
        assert_eq!(checks.next_probe(start, start), start + NORMAL_INTERVAL);
        assert_eq!(
            checks.failed(start + DESCRIPTION_GRACE),
            HealthState::Suspect
        );
    }

    #[test]
    fn repeated_or_stalled_byte_counters_do_not_extend_grace() {
        let start = Instant::now();
        let mut checks = Checks::default();
        checks.bytes(42, start);
        for second in 0..15 {
            checks.bytes(42, start + Duration::from_secs(second));
            assert_eq!(
                checks.failed(start + Duration::from_secs(second)),
                HealthState::Suspect
            );
        }
        assert_eq!(checks.failed(start + DELIVERY_RECENT), HealthState::Offline);
        assert_eq!(Checks::default().failed(start), HealthState::Suspect);
    }
}
