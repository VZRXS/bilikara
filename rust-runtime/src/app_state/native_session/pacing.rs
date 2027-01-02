// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Session controller: authority and attempt selection live under AppState.
//! The single sampler reads the sockets and publishes the bucket outside it.
use super::{AppState, with_app};
use crate::{
    dlna::cast_http::{Observation, Observer},
    download_pacing::{Gate, Stats},
};
use bilikara_rust::download_pacing::{
    Delivery, FileBuffer, Health, Input, LinkLimits, Next, Policy,
};
use std::net::Ipv4Addr;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Controller {
    pub gate: Arc<Gate>,
    pub endpoint: Option<(u64, Observer, Ipv4Addr)>,
    wifi: Option<WifiSample>,
    pub observed: Option<(u64, Instant)>,
    policy: Policy,
    download_active: bool,
    pub(crate) local_hold: bool,
}

#[derive(Clone, Copy)]
struct WifiSample {
    route: (u64, Ipv4Addr),
    at: Instant,
    link: (u32, u32),
}

impl WifiSample {
    fn current(self, route: Option<(u64, Ipv4Addr)>, now: Instant) -> Option<(u32, u32)> {
        (Some(self.route) == route
            && now.saturating_duration_since(self.at) < Duration::from_secs(3))
        .then_some(self.link)
    }
}

// Reuse the LAN monitor; a slow OS query must not stall the 200 ms byte gate.
pub(crate) fn refresh_link() {
    let Some(platform) = crate::network_platform::wifi() else {
        return;
    };
    let Ok(Some(route)) = with_app(|app| Ok(app.native().pacing_route())) else {
        return;
    };
    let at = Instant::now();
    let link = platform.pacing_link(route.1);
    let _ = with_app(|app| {
        let session = app.native();
        if session.pacing_route() == Some(route) {
            session.pacing.wifi = link.map(|link| WifiSample { route, at, link });
        }
        Ok(())
    });
}

impl AppState {
    pub(super) fn pacing_next(&self, now: Instant) -> Option<Next> {
        let data = self.data.as_ref()?;
        let session = &self.native_session;
        let cast = &session.cast;
        let (playback, at) = session.pacing.observed?;
        let file_age = cast.advancing_file_age(now);
        if !cast.owns_playback
            || cast.room_held()
            || !cast.output_enabled
            || cast.paused
            || playback != data.playback_generation
            || playback != cast.playback_generation
            || data.current_item.is_none()
            || session.cache_policy.max_cache_items < 2
            // A normal file poll itself takes two seconds plus SOAP latency.
            // Bridge jitter only with fresh, generation-bound receiver proof.
            || (now.saturating_duration_since(at) > Duration::from_secs(2)
                && file_age.is_none())
            || !cast.duration.is_finite()
            || cast.duration <= 0.
            || !cast.position.is_finite()
            || cast.position < 0.
            || cast.control.is_some()
        {
            return None;
        }
        let head = data.playlist.first()?;
        if head.media_source.is_local() {
            return None;
        }
        let attempt = data.active_cache_attempts.get(&head.id)?;
        if matches!(head.cache_status.as_str(), "ready" | "failed")
            || attempt.refresh
            || attempt.terminal_event.is_some()
            || attempt.supplement_page.is_some()
            || attempt.reservation.item_incarnation_id != head.item_incarnation_id
        {
            return None;
        }
        let remaining_ms = ((cast.duration - cast.position).max(0.) * 1000.).ceil() as u64;
        Some(Next {
            token: attempt.token,
            playback,
            remaining_ms: remaining_ms
                .saturating_sub(file_age.unwrap_or_default().as_millis() as u64),
        })
    }

    // Invalidate the hot-path exception at commit, without taking a bucket lock.
    pub(super) fn revoke_stale_pacing(&self) {
        let gate = &self.native_session.pacing.gate;
        let token = gate.authorized();
        if token != 0
            && !self.pacing_next(Instant::now()).is_some_and(|n| {
                n.token == token
                    && (n.remaining_ms <= 35_000 || self.native_session.pacing.policy.holds(n))
            })
        {
            gate.authorize(0);
        }
    }
}

impl super::NativeSession {
    fn pacing_route(&self) -> Option<(u64, Ipv4Addr)> {
        let (op, _, local) = self.pacing.endpoint.as_ref()?;
        (*op == self.cast.operation
            && self.cast.output_enabled
            && !self.cast.room_held()
            && self.pacing.gate.pacing_enabled())
        .then_some((*op, *local))
    }
    pub(crate) fn pacing_observation(
        &self,
        key: (u64, u64),
        observation: Option<Observation>,
    ) -> Option<Observation> {
        use crate::native_host::cast_session::Phase;
        let cast = &self.cast;
        // Only an admitted non-loopback endpoint protects this operation.
        // Retry temporarily releases ownership; explicit Disconnect changes
        // the operation even though its phase can also be Recovering.
        if cast.room_held() || self.pacing.endpoint.as_ref()?.0 != cast.operation {
            return None;
        }
        let retry = cast.reconnect.is_some()
            || cast.phase == Phase::WaitingNetwork
            || (cast.phase == Phase::Recovering && cast.output_enabled);
        let sample =
            observation.filter(|_| key == (cast.operation, cast.generation) && cast.output_enabled);
        if retry {
            return Some(Observation {
                kind: "recovering",
                ..sample.unwrap_or_default()
            });
        }
        // A frozen live generation has no media demand, even if its
        // last write is still pending or it sends occasional TS null packets.
        if cast.paused
            && cast.mode == crate::app_state::cast::Mode::Live
            && (cast.composited.is_none() || cast.receiver_stands())
        {
            return None;
        }
        if let Some(mut obs) = sample {
            if let Some(length) = obs.file_bytes {
                if cast.duration.is_finite() && cast.duration > 0.0 {
                    obs.need_bps = Some((length as f64 * 8.0 / cast.duration) as u64);
                }
                // Progress alone does not distinguish a full prefetch from
                // a receiver about to starve after startup or Seek.
                if let Some((span, (duration, position, advancing_ms))) =
                    obs.file_range.zip(cast.file_delivery_clock(Instant::now()))
                {
                    obs.lead_ms = bilikara_rust::download_pacing::file_lead_ms(
                        length, span, duration, position,
                    );
                    obs.file_buffer = bilikara_rust::download_pacing::file_buffered(
                        obs.lead_ms,
                        span.1 == length,
                        advancing_ms,
                        obs.readers > 0,
                        obs.pending_ms,
                    );
                }
                if obs.file_buffer != FileBuffer::Unconfirmed {
                    obs.health = Health::Healthy;
                }
            }
            return Some(obs);
        }
        (cast.output_enabled && cast.owns_playback).then_some(Observation {
            kind: "gap",
            ..Default::default()
        })
    }
}

impl Observation {
    pub(crate) fn delivery(self) -> Delivery {
        let buffered = self.file_buffer != FileBuffer::Unconfirmed;
        Delivery {
            file_buffer: self.file_buffer,
            gap: (self.readers == 0 && !buffered) || self.kind == "recovering",
            // Keep the actual socket delay on the diagnostic observation.
            pending_ms: if buffered { 0 } else { self.pending_ms },
            lag_ms: self.lag_ms,
            need_bps: self.need_bps,
        }
    }
}

impl Controller {
    // A low budget or a gap between Range requests is not a pause.
    pub(crate) fn observe_download(
        &mut self,
        cast: &crate::native_host::cast_session::State,
        quiet: bool,
    ) {
        if std::mem::replace(&mut self.download_active, !quiet) && quiet {
            cast.download_released();
        }
    }

    pub(crate) fn step(&mut self, input: Input) -> Policy {
        self.local_hold = input.stream.is_some() && input.health >= Health::FileStall;
        self.policy = self.policy.step(input);
        self.gate
            .authorize(self.policy.urgent.map_or(0, |n| n.token));
        self.policy
    }
}

// Closed schema: never export request/track identities or attempt tokens.
#[derive(Clone, serde::Serialize)]
pub(crate) struct Record {
    pub at_ms: u64,
    output: &'static str,
    phase: &'static str,
    health: &'static str,
    band: &'static str,
    tx_link_mbps: Option<u32>,
    ceiling_bps: u64,
    urgent_ceiling_bps: u64,
    budget_bps: u64,
    head_eta_ms: Option<u64>,
    urgent_budget_bps: Option<u64>,
    media_write_bps: Option<u64>,
    media_need_bps: Option<u64>,
    sent_lead_ms: Option<i64>,
    effective_lag_ms: u64,
    write_pending_ms: u64,
    readers: usize,
    active_requests: usize,
    waiting_requests: usize,
    external_running: usize,
    cache_chunk_bps: u64,
    cache_granted_bps: u64,
    paced_wait_ms: u64,
    head_waiting: bool,
    head_running: bool,
    head_remaining_ms: Option<u64>,
    urgent_active: bool,
    downloads_quiet: bool,
    cast_download_pacing_enabled: bool,
}

impl Record {
    fn make(
        o: Observation,
        policy: Policy,
        stats: Stats,
        prev: Stats,
        elapsed: u64,
        head: Option<(Next, bool)>,
        limits: LinkLimits,
    ) -> Self {
        let rate = |n: u64, last: u64| n.saturating_sub(last).saturating_mul(8000) / elapsed.max(1);
        let limits = limits.for_buffer(o.file_buffer);
        let policy = if stats.pacing_enabled {
            policy
        } else {
            Policy::default()
        };
        Self {
            at_ms: 0,
            cast_download_pacing_enabled: stats.pacing_enabled,
            band: limits.band,
            tx_link_mbps: limits.tx_link_mbps,
            ceiling_bps: u64::from(limits.normal_kbps) * 1000,
            urgent_ceiling_bps: u64::from(limits.urgent_kbps) * 1000,
            output: if policy.limited() { o.kind } else { "off" },
            phase: if policy.paused {
                "paused"
            } else if !policy.limited() {
                "off"
            } else if o.delivery().gap {
                "recovering"
            } else if policy.urgent.is_some() {
                "urgent"
            } else if o.health >= Health::FileStall
                && (stats.downloading || o.health != Health::Congested)
            {
                "backoff"
            } else {
                "limited"
            },
            health: match o.health {
                Health::Healthy => "healthy",
                Health::Unknown => "unknown",
                Health::FileStall => "file_stall",
                Health::Congested => "congested",
                Health::Danger => "danger",
            },
            budget_bps: u64::from(policy.kbps) * 1000,
            head_eta_ms: policy.eta_ms,
            urgent_budget_bps: policy.urgent.map(|_| u64::from(policy.urgent_kbps) * 1000),
            media_write_bps: o.written_bps,
            media_need_bps: o.need_bps,
            sent_lead_ms: o.lead_ms,
            effective_lag_ms: o.lag_ms,
            write_pending_ms: o.pending_ms,
            readers: o.readers,
            active_requests: stats.active,
            waiting_requests: stats.waiting,
            external_running: stats.external,
            cache_chunk_bps: rate(stats.arrived, prev.arrived),
            cache_granted_bps: rate(stats.granted, prev.granted),
            paced_wait_ms: stats.waited_ms.saturating_sub(prev.waited_ms),
            head_waiting: matches!(head, Some((_, false))),
            head_running: matches!(head, Some((_, true))),
            head_remaining_ms: head.map(|(next, _)| next.remaining_ms),
            urgent_active: policy.urgent.is_some(),
            downloads_quiet: stats.quiet,
        }
    }
}

pub(crate) fn run(gate: Arc<Gate>, stop: &AtomicBool) {
    supervise(&gate, || sample_loop(&gate, stop));
}

fn supervise(gate: &Gate, task: impl FnOnce()) {
    struct Reset<'a>(&'a Gate);
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            self.0.authorize(0);
            self.0.publish(Policy::default(), 0);
        }
    }
    let _reset = Reset(gate);
    task();
}

fn sample_loop(gate: &Gate, stop: &AtomicBool) {
    let began = Instant::now();
    let mut last = 0;
    let mut previous = Stats::default();
    let mut mode = (false, false, false, false, true);
    while !stop.load(Ordering::Acquire) {
        let now = Instant::now();
        let ms = began.elapsed().as_millis() as u64;
        let Ok((key, meter, head)) = with_app(|app| {
            let head = app.pacing_next(now);
            let s = app.native();
            let cast = &s.cast;
            let observer = s
                .pacing
                .endpoint
                .as_ref()
                .filter(|(op, _, _)| {
                    *op == cast.operation && cast.output_enabled && !cast.room_held()
                })
                .map(|(_, meter, _)| meter.clone());
            Ok(((cast.operation, cast.generation), observer, head))
        }) else {
            break;
        };
        let observation = meter.and_then(|o| o.sample(key.1));
        let (mut stats, running) = gate.stats(head.map(|h| h.token));
        let Ok((policy, trace, observation, limits)) = with_app(|app| {
            let next = app
                .pacing_next(now)
                .filter(|n| running && Some(n.token) == head.map(|h| h.token));
            let progress = next
                .and_then(|_| app.data.as_ref()?.playlist.first())
                .map(|h| (h.cache_download_current_bytes, h.cache_download_total_bytes));
            let s = app.native();
            let stream = s.pacing_observation(key, observation);
            let cast = &s.cast;
            s.pacing.observe_download(cast, stats.quiet);
            let obs = stream.unwrap_or_default();
            let link = s
                .pacing
                .wifi
                .and_then(|sample| sample.current(s.pacing_route(), now));
            let policy = s.pacing.step(Input {
                link,
                delivery: obs.delivery(),
                now_ms: ms,
                stream: stream.map(|_| (cast.operation, cast.generation)),
                health: obs.health,
                downloading: stats.downloading,
                next,
                progress,
            });
            Ok((policy, cast.trace.clone(), obs, LinkLimits::for_link(link)))
        }) else {
            break;
        };
        gate.publish(policy, ms);
        stats.quiet = gate.downloads_quiet();
        stats.pacing_enabled = gate.pacing_enabled();
        let state = (
            policy.limited(),
            policy.urgent.is_some(),
            policy.paused,
            observation.delivery().gap,
            stats.pacing_enabled,
        );
        if state != mode || ms.saturating_sub(last) >= 1000 {
            if (state.0 || mode.0)
                && let Some(trace) = trace
            {
                trace.record_pacing(Record::make(
                    observation,
                    policy,
                    stats,
                    previous,
                    ms.saturating_sub(last),
                    head.map(|n| (n, running)),
                    limits,
                ));
            }
            previous = stats;
            last = ms;
            mode = state;
        }
        std::thread::sleep(Duration::from_millis(200).saturating_sub(now.elapsed()));
    }
}

#[test]
fn idle_watermark_is_reported_without_claiming_a_download_backoff() {
    let o = Observation {
        readers: 1,
        health: Health::Congested,
        kind: "live",
        ..Default::default()
    };
    let policy = Policy::default().step(Input {
        stream: Some((7, 3)),
        health: o.health,
        ..Default::default()
    });
    let record = Record::make(
        o,
        policy,
        Stats {
            pacing_enabled: true,
            ..Default::default()
        },
        Stats::default(),
        1000,
        None,
        LinkLimits::for_link(None),
    );
    assert_eq!(record.health, "congested");
    assert_eq!(record.phase, "limited");
    assert_eq!(record.budget_bps, 16_000_000);
}

#[test]
fn pacing_diagnostics_follow_file_buffer_limits_without_losing_wifi_evidence() {
    let link = Some((5240, 2401));
    for (file_buffer, normal, urgent) in [
        (FileBuffer::Steady, 48_000_000, 64_000_000),
        (FileBuffer::DeepOrComplete, 384_000_000, 384_000_000),
    ] {
        let obs = Observation {
            kind: "file",
            health: Health::Healthy,
            readers: 1,
            file_buffer,
            ..Default::default()
        };
        let policy = Policy::default().step(Input {
            link,
            stream: Some((7, 3)),
            downloading: true,
            delivery: obs.delivery(),
            health: obs.health,
            ..Default::default()
        });
        let record = Record::make(
            obs,
            policy,
            Stats {
                pacing_enabled: true,
                downloading: true,
                ..Default::default()
            },
            Stats::default(),
            1000,
            None,
            LinkLimits::for_link(link),
        );
        let value = serde_json::json!(record);
        assert_eq!(value["ceiling_bps"], normal);
        assert_eq!(value["urgent_ceiling_bps"], urgent);
        assert_eq!(value["budget_bps"], 16_000_000);
        assert_eq!(value["band"], "5GHz");
        assert_eq!(value["tx_link_mbps"], 2401);
    }
}

#[test]
fn wifi_link_is_route_scoped_fresh_and_anonymous() {
    let at = Instant::now();
    let route = (3, Ipv4Addr::new(192, 168, 10, 12));
    let sample = WifiSample {
        route,
        at,
        link: (5240, 1253),
    };
    assert_eq!(sample.current(Some(route), at), Some(sample.link));
    assert_eq!(sample.current(Some((4, route.1)), at), None);
    assert_eq!(sample.current(Some((3, Ipv4Addr::LOCALHOST)), at), None);
    assert_eq!(
        sample.current(Some(route), at + Duration::from_secs(3)),
        None
    );
    for (link, band, tx, cap) in [
        (Some(sample.link), "5GHz", Some(1253), 313_250_000),
        (Some((2462, 206)), "2.4GHz", Some(206), 48_000_000),
        (None, "unknown", None, 48_000_000),
    ] {
        let record = Record::make(
            Observation::default(),
            Policy::default(),
            Stats::default(),
            Stats::default(),
            1000,
            Some((
                Next {
                    playback: 11,
                    token: 23,
                    remaining_ms: 30_000,
                },
                true,
            )),
            LinkLimits::for_link(link),
        );
        let value = serde_json::json!(record);
        assert_eq!(value["head_running"], true);
        assert_eq!(value["head_waiting"], false);
        assert_eq!(value["head_remaining_ms"], 30_000);
        assert!(!value.to_string().contains("token"));
        assert_eq!(value["band"], band);
        assert_eq!(value["tx_link_mbps"], serde_json::json!(tx));
        assert_eq!(value["ceiling_bps"], cap);
        assert!(!value.to_string().contains("ssid"));
        assert!(!value.to_string().contains(&route.1.to_string()));
    }
}

#[test]
fn controller_panic_releases_downloads_immediately() {
    let gate = Arc::new(Gate::default());
    let track = gate.track(11);
    let worker = gate.clone();
    let failed = std::thread::spawn(move || {
        supervise(&worker, || {
            worker.authorize(99);
            worker.publish(
                Policy::default().step(Input {
                    stream: Some((3, 2)),
                    health: Health::Danger,
                    ..Default::default()
                }),
                0,
            );
            panic!("simulated controller failure");
        });
    });
    assert!(failed.join().is_err());
    assert_eq!(track.read_budget(65536, || Ok(())).unwrap(), (65536, None));
    assert_eq!(gate.authorized(), 0);
}
