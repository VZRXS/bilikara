//! Session controller: authority and attempt selection live under AppState.
//! The single sampler reads the sockets and publishes the bucket outside it.
use super::{AppState, with_app};
use crate::{
    dlna::cast_http::{Observation, Observer},
    download_pacing::{Gate, Stats},
};
use bilikara_rust::download_pacing::{Delivery, Health, Input, LinkLimits, Next, Policy};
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
        if !cast.owns_playback
            || cast.room_held()
            || !cast.output_enabled
            || cast.paused
            || playback != data.playback_generation
            || playback != cast.playback_generation
            || data.current_item.is_none()
            || session.cache_policy.max_cache_items < 2
            || now.saturating_duration_since(at) > Duration::from_secs(2)
            || !cast.duration.is_finite()
            || cast.duration <= 0.
            || !cast.position.is_finite()
            || cast.position < 0.
            || cast.control.is_some()
        {
            return None;
        }
        let head = data.playlist.first()?;
        let attempt = data.active_cache_attempts.get(&head.id)?;
        if matches!(head.cache_status.as_str(), "ready" | "failed")
            || attempt.refresh
            || attempt.terminal_event.is_some()
            || attempt.supplement_page.is_some()
            || attempt.reservation.item_incarnation_id != head.item_incarnation_id
        {
            return None;
        }
        Some(Next {
            token: attempt.token,
            playback,
            remaining_ms: ((cast.duration - cast.position).max(0.) * 1000.).ceil() as u64,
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
        if let Some(mut obs) = sample {
            if let Some(length) = obs.file_bytes {
                if cast.duration.is_finite() && cast.duration > 0.0 {
                    obs.need_bps = Some((length as f64 * 8.0 / cast.duration) as u64);
                }
                // Progress alone does not distinguish a full prefetch from
                // a receiver about to starve after startup or Seek.
                obs.lead_ms = obs
                    .file_range
                    .zip(cast.file_delivery_clock(Instant::now()))
                    .and_then(|(span, (duration, position))| {
                        bilikara_rust::download_pacing::file_lead_ms(
                            length, span, duration, position,
                        )
                    });
                obs.file_progressing = obs.lead_ms.is_some_and(|lead| lead >= 20_000);
                if obs.file_progressing {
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
        Delivery {
            gap: (self.readers == 0 && !self.file_progressing) || self.kind == "recovering",
            // Keep the actual socket delay on the diagnostic observation.
            pending_ms: if self.file_progressing {
                0
            } else {
                self.pending_ms
            },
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
        waiting: bool,
        limits: LinkLimits,
    ) -> Self {
        let rate = |n: u64, last: u64| n.saturating_sub(last).saturating_mul(8000) / elapsed.max(1);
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
            } else if o.health >= Health::FileStall {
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
            head_waiting: waiting,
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
                    head.is_some() && !running,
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
            false,
            LinkLimits::for_link(link),
        );
        let value = serde_json::json!(record);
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
