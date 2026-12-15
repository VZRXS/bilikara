//! Host-wide cache budget. Inputs are monotonic observations, not wall time.
//! No packet delivery or queue mutation is authorized by this policy.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Health {
    Healthy,
    #[default]
    Unknown,
    FileStall,
    Congested,
    Danger,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Sample {
    pub file: bool,
    pub lead_ms: Option<i64>,
    pub low_for_ms: u64,
    pub pending_ms: u64,
    pub previous_pending_ms: u64,
    pub lag_ms: u64,
    pub lead_loss_ms: u64,
    pub ratio_permille: Option<u64>,
    pub jump: bool,
    pub waiting_ms: u64,
    pub progressing: bool,
}

impl Sample {
    pub fn health(self) -> Health {
        let ratio = self.ratio_permille;
        if self.file {
            // A TV can deliberately stop reading after filling its buffer.
            if self.pending_ms >= 5000 {
                return Health::Unknown;
            }
            if self.pending_ms >= 500 {
                return Health::FileStall;
            }
            if self.progressing && self.waiting_ms >= 300 && ratio.is_none_or(|r| r < 850) {
                return Health::Congested;
            }
        } else {
            // Receiver flow control is common even with seconds of buffered media.
            // Only the media watermark establishes pressure on a live stream.
            return match self.lead_ms {
                _ if self.lag_ms > 0 || self.jump => Health::Danger,
                Some(lead) if lead < 1500 && self.lead_loss_ms > 0 => Health::Congested,
                Some(lead) if lead < 1000 && self.low_for_ms >= 2000 => Health::Congested,
                _ if self.lead_loss_ms > 300 => Health::Unknown,
                Some(lead) if lead >= 1500 => Health::Healthy,
                _ => Health::Unknown,
            };
        }
        if self.progressing
            && self.pending_ms < 100
            && self.lag_ms == 0
            && self.lead_loss_ms < 100
            && self.waiting_ms < 100
            && (self.file || ratio.is_some_and(|r| r >= 950))
        {
            Health::Healthy
        } else {
            Health::Unknown
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Next {
    /// Unique for this Host's live reservation, including its item incarnation.
    pub token: u64,
    pub playback: u64,
    pub remaining_ms: u64,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Delivery {
    pub gap: bool,
    pub pending_ms: u64,
    pub lag_ms: u64,
    pub need_bps: Option<u64>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Input {
    pub delivery: Delivery,
    pub now_ms: u64,
    pub stream: Option<(u64, u64)>,
    pub health: Health,
    pub downloading: bool,
    pub next: Option<Next>,
    pub progress: Option<(u64, u64)>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Policy {
    /// Zero is uncapped only when paused is false.
    pub kbps: u32,
    pub urgent: Option<Next>,
    pub block_requests_until: u64,
    stream: Option<(u64, u64)>,
    reduced: Option<u64>,
    healthy: Option<u64>,
    window: Option<(Next, u64, u64)>,
    pub eta_ms: Option<u64>,
    pub paused: bool,
    pub urgent_kbps: u32,
    priority_after: u64,
    recovering: bool,
}

pub const URGENT_KBPS: u32 = 64_000;

const RECOVERY_KBPS: u32 = 4000;

impl Policy {
    pub fn limited(self) -> bool {
        self.paused || self.kbps != 0
    }

    pub fn holds(self, n: Next) -> bool {
        self.urgent.is_some_and(|u| {
            u.playback == n.playback
                && u.token == n.token
                && n.remaining_ms <= u.remaining_ms.max(30_000).saturating_add(5000)
        })
    }

    fn estimate(&mut self, input: Input) {
        let (Some(next), Some((done, total))) = (input.next, input.progress) else {
            self.window = None;
            self.eta_ms = None;
            return;
        };
        let now = input.now_ms;
        let previous = self.window.replace((next, now, done));
        let Some((old, start, bytes)) = previous.filter(|(old, _, bytes)| {
            old.token == next.token && old.playback == next.playback && done >= *bytes
        }) else {
            self.eta_ms = None;
            return;
        };
        if total <= done {
            self.eta_ms = None;
            return;
        }
        let elapsed = now.saturating_sub(start);
        if elapsed < 2000 {
            self.window = Some((old, start, bytes));
            return;
        }
        // Throughput at the local ceiling is a censored sample, not an
        // estimate of available CDN capacity. Leave 10% for chunk jitter.
        let measured_kbps = (done - bytes).saturating_mul(8) / elapsed;
        self.eta_ms = (done > bytes && measured_kbps < u64::from(self.kbps) * 9 / 10).then(|| {
            (total - done)
                .saturating_mul(elapsed)
                .div_ceil(done - bytes)
        });
    }

    pub fn step(self, input: Input) -> Self {
        if input.stream.is_none() {
            return Self::default();
        }
        let now = input.now_ms;
        let mut p = if self.stream != input.stream {
            Self {
                stream: input.stream,
                kbps: 16000,
                ..Self::default()
            }
        } else {
            self
        };
        let delivery = input.delivery;
        let severe = delivery.pending_ms >= 5000 || delivery.lag_ms > 2000;
        // A single blocked send withdraws priority, but does not by itself
        // halve the regular live budget while the media watermark is healthy.
        let blocked = delivery.pending_ms > 0 || delivery.lag_ms > 0;
        let pressure = input.health >= Health::FileStall;
        if severe || delivery.gap || (blocked && p.urgent.is_some()) {
            return Self {
                stream: input.stream,
                paused: severe,
                recovering: true,
                kbps: if severe { 0 } else { RECOVERY_KBPS },
                priority_after: now.saturating_add(2000),
                ..Self::default()
            };
        }
        if p.paused {
            p.paused = false;
            p.kbps = RECOVERY_KBPS;
        }
        if blocked || pressure {
            p.priority_after = now.saturating_add(2000);
        }
        if p.recovering && now < p.priority_after {
            return p;
        }
        p.recovering = false;
        let held = input.next.is_some_and(|next| p.holds(next));
        if !held && p.urgent.take().is_some() {
            p.kbps = 16000;
            p.urgent_kbps = 0;
            p.reduced = None;
            p.window = None;
            p.eta_ms = None;
        }
        if input.health == Health::Healthy
            && !blocked
            && p.reduced.is_none()
            && p.kbps >= 16000
            && !held
        {
            p.estimate(input);
        } else if !held {
            p.window = None;
            p.eta_ms = None;
        }
        if held
            || (now >= p.priority_after
                && input.next.is_some_and(|n| {
                    n.remaining_ms <= 30_000
                        || p.eta_ms
                            .is_some_and(|eta| eta.saturating_add(20_000) >= n.remaining_ms)
                }))
        {
            // Latch to this attempt: measuring the boosted rate must not
            // immediately revoke the boost. A seek backwards exits the latch.
            let ceiling = delivery
                .need_bps
                .filter(|bps| *bps > 0)
                .map_or(RECOVERY_KBPS, |bps| {
                    (bps / 500).clamp(1, u64::from(URGENT_KBPS)) as u32
                });
            if !held {
                p.reduced = None;
                p.healthy = None;
            }
            if input.health != Health::Healthy {
                p.healthy = None;
            }
            if pressure && p.reduced.is_none_or(|at| now.saturating_sub(at) >= 600) {
                p.urgent_kbps = (p.urgent_kbps / 2).max(8000).min(p.urgent_kbps);
                p.reduced = Some(now);
            } else if p.reduced.is_some()
                && input.health == Health::Healthy
                && now.saturating_sub(*p.healthy.get_or_insert(now)) >= 2000
            {
                p.reduced = None;
            }
            return Self {
                urgent_kbps: if p.reduced.is_some() {
                    p.urgent_kbps.min(ceiling)
                } else {
                    ceiling
                },
                urgent: input.next.map(|mut n| {
                    if let Some(old) = p.urgent {
                        n.remaining_ms = n.remaining_ms.min(old.remaining_ms);
                    }
                    n
                }),
                kbps: 500,
                block_requests_until: 0,
                ..p
            };
        }
        if !input.downloading {
            p.kbps = p.kbps.min(16000);
        }
        if input.health != Health::Healthy || !input.downloading {
            p.healthy = None;
        }
        match input.health {
            Health::Danger | Health::Congested | Health::FileStall => {
                if p.reduced.is_none_or(|at| now.saturating_sub(at) >= 600) {
                    let floor = if input.health == Health::FileStall {
                        4000
                    } else {
                        500
                    };
                    p.kbps = (p.kbps / 2).max(floor.min(p.kbps));
                    p.reduced = Some(now);
                }
                if input.health == Health::Danger
                    && (p.block_requests_until == 0
                        || now >= p.block_requests_until.saturating_add(4250))
                {
                    p.block_requests_until = now.saturating_add(750);
                }
            }
            Health::Healthy if input.downloading => {
                let since = *p.healthy.get_or_insert(now);
                if p.reduced.is_some() {
                    if now.saturating_sub(since) >= 2000 {
                        p.reduced = None;
                        p.kbps = p.kbps.max(8000);
                        p.healthy = Some(now);
                    }
                } else if now.saturating_sub(since) >= 1000 {
                    p.kbps = (p.kbps * 3 / 2).min(48000);
                    p.healthy = Some(now);
                }
            }
            Health::Unknown | Health::Healthy => {}
        }
        p
    }
    pub fn slots(self) -> usize {
        match self.kbps {
            0 if self.paused => 0,
            0 => usize::MAX,
            1..=16000 => 1,
            _ => 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(now_ms: u64) -> Input {
        Input {
            now_ms,
            stream: Some((7, 9)),
            downloading: true,
            health: Health::Healthy,
            ..Default::default()
        }
    }
    fn due(now_ms: u64) -> Input {
        Input {
            next: Some(Next {
                token: 3,
                playback: 1,
                remaining_ms: 10_000,
            }),
            delivery: Delivery {
                need_bps: Some(3_500_000),
                ..Default::default()
            },
            ..active(now_ms)
        }
    }

    #[test]
    fn recovery_priority_halves_on_jump_and_ignores_paced_eta() {
        let mut input = due(0);
        input.delivery.need_bps = Some(40_000_000);
        let p = Policy::default().step(input);
        input.health = Health::Danger;
        input.now_ms = 200;
        let p = p.step(input);
        assert_eq!(p.urgent_kbps, 32000);
        assert_eq!(
            p.step(Input {
                now_ms: 400,
                ..input
            })
            .urgent_kbps,
            32000
        );
        let at = |t, bytes, health| Input {
            health,
            progress: Some((bytes, 248_000_000)),
            next: Some(Next {
                remaining_ms: 80_000,
                ..due(t).next.unwrap()
            }),
            ..active(t)
        };
        for (bytes, health) in [(100_000, Health::Congested), (4_000_000, Health::Healthy)] {
            let p = Policy::default()
                .step(at(0, 0, health))
                .step(at(2000, bytes, health));
            assert_eq!(p.eta_ms, None);
            assert!(p.urgent.is_none());
        }
    }
    #[test]
    fn recovery_falling_lead_freezes_ramp_then_backs_off() {
        let sample = Sample {
            lead_ms: Some(1600),
            lead_loss_ms: 301,
            ..Default::default()
        };
        assert_eq!(sample.health(), Health::Unknown);
        assert_eq!(
            Sample {
                lead_loss_ms: 300,
                ..sample
            }
            .health(),
            Health::Healthy
        );
        assert_eq!(
            Sample {
                lead_ms: Some(1499),
                lead_loss_ms: 1,
                ..sample
            }
            .health(),
            Health::Congested
        );
    }
    #[test]
    fn recovery_requires_two_healthy_seconds_before_restoring_floor() {
        let slow = |t| Input {
            health: Health::Congested,
            ..active(t)
        };
        let p = Policy::default().step(slow(0)).step(slow(600));
        assert_eq!(p.kbps, 4000);
        let p = p.step(active(800));
        assert_eq!(p.kbps, 4000);
        assert_eq!(p.step(active(2799)).kbps, 4000);
        assert_eq!(p.step(active(2800)).kbps, 8000);
    }
    #[test]
    fn recovery_caps_urgent_at_twice_media_demand() {
        let mut input = due(0);
        assert_eq!(Policy::default().step(input).urgent_kbps, 7000);
        input.delivery.need_bps = Some(55_000_000);
        assert_eq!(Policy::default().step(input).urgent_kbps, 64000);
    }

    #[test]
    fn recovery_withdraws_urgent_on_first_pending_or_lag() {
        let priority = Policy::default().step(due(0));
        assert!(priority.urgent.is_some());
        for (pending_ms, lag_ms) in [(1, 0), (0, 1)] {
            let mut input = due(200);
            input.delivery.pending_ms = pending_ms;
            input.delivery.lag_ms = lag_ms;
            let blocked = priority.step(input);
            assert!(blocked.urgent.is_none());
            assert!(blocked.kbps > 0 && blocked.kbps <= 4000);
            assert!(blocked.step(due(400)).urgent.is_none());
            assert!(blocked.step(due(2400)).urgent.is_some());
        }
    }

    #[test]
    fn recovery_severe_pressure_pauses_even_the_due_head() {
        for (pending_ms, lag_ms, paused) in [
            (4999, 0, false),
            (5000, 0, true),
            (0, 2000, false),
            (0, 2001, true),
        ] {
            let mut input = due(200);
            input.delivery.pending_ms = pending_ms;
            input.delivery.lag_ms = lag_ms;
            let p = Policy::default().step(input);
            assert_eq!(p.paused, paused);
            assert_eq!(p.kbps == 0, paused);
            assert!(p.step(Input::default()).urgent.is_none());
            assert!(!p.step(Input::default()).paused);
        }
    }

    #[test]
    fn live_healthy_lead_survives_receiver_flow_control() {
        let sample = Sample {
            pending_ms: 873,
            previous_pending_ms: 673,
            lead_ms: Some(1548),
            ..Default::default()
        };
        assert_eq!(sample.health(), Health::Healthy);
        let low = Sample {
            lead_ms: Some(999),
            low_for_ms: 1999,
            ..sample
        };
        assert_eq!(low.health(), Health::Unknown);
        assert_eq!(
            Sample {
                low_for_ms: 2000,
                ..low
            }
            .health(),
            Health::Congested
        );
        assert_eq!(
            Sample {
                lag_ms: 1,
                ..sample
            }
            .health(),
            Health::Danger
        );
    }

    #[test]
    fn live_multiplicative_ramp_and_backoff() {
        let mut p = Policy::default();
        for (t, expected) in [
            (0, 16000),
            (999, 16000),
            (1000, 24000),
            (2000, 36000),
            (3000, 48000),
            (4000, 48000),
        ] {
            p = p.step(active(t));
            assert_eq!(p.kbps, expected);
        }
        for (t, expected) in [
            (4200, 24000),
            (4400, 24000),
            (4800, 12000),
            (5400, 6000),
            (6000, 3000),
        ] {
            p = p.step(Input {
                health: Health::Danger,
                ..active(t)
            });
            assert_eq!(p.kbps, expected);
        }
        assert_eq!(p.step(active(6200)).kbps, 3000);
        assert_eq!(p.step(active(6200)).step(active(8200)).kbps, 8000);
    }

    #[test]
    fn live_estimate_is_bound_to_the_head_and_not_an_instantaneous_burst() {
        let at = |now_ms, token, done, total| Input {
            next: Some(Next {
                token,
                playback: 8,
                remaining_ms: 100_000,
            }),
            progress: Some((done, total)),
            ..active(now_ms)
        };
        let p = Policy::default().step(at(0, 4, 0, 248_600_000));
        assert!(p.urgent.is_none());
        let boost = p.step(at(2000, 4, 2_000_000, 248_600_000));
        assert!(boost.urgent.is_some());
        assert_eq!(boost.eta_ms, Some(246600));
        let faster = boost.step(at(4000, 4, 40_000_000, 248_600_000));
        assert!(faster.urgent.is_some());
        assert!(
            faster
                .step(at(4200, 5, 40_000_000, 248_600_000))
                .urgent
                .is_none()
        );
        assert!(
            p.step(at(2000, 4, 20_000_000, 248_600_000))
                .urgent
                .is_none()
        );
        assert!(p.step(at(2000, 4, 2_000_000, 0)).urgent.is_none());
        assert!(p.step(at(2000, 5, 2_000_000, 248_600_000)).urgent.is_none());
    }

    #[test]
    fn protects_then_recovers_without_new_credit_for_idle_time() {
        let start = Policy::default().step(active(0));
        assert_eq!(start.kbps, 16000);
        let stable = start.step(Input {
            downloading: false,
            ..active(2000)
        });
        assert_eq!(stable.kbps, 16000);
        let slow = |now_ms| Input {
            health: Health::Congested,
            ..active(now_ms)
        };
        let backoff = stable.step(slow(2100));
        assert_eq!(backoff.kbps, 8000);
        assert_eq!(backoff.step(slow(2699)).kbps, 8000);
        let reduced = backoff.step(slow(2700));
        assert_eq!(reduced.kbps, 4000);
        let healthy = reduced.step(active(2800));
        assert_eq!(healthy.step(active(4799)).kbps, 4000);
        let recovered = healthy.step(active(4800));
        assert_eq!(recovered.kbps, 8000);
        assert_eq!(recovered.step(active(5799)).kbps, 8000);
        assert_eq!(recovered.step(active(5800)).kbps, 12000);
        assert_eq!(recovered.step(active(50_000)).kbps, 12000);
        let danger = stable.step(Input {
            health: Health::Danger,
            ..active(2300)
        });
        assert_eq!(danger.kbps, 8000);
        assert!(danger.block_requests_until > 2300);
        assert_eq!(danger.step(Input::default()).kbps, 0);
    }
    #[test]
    fn due_permission_is_bound_to_one_attempt_and_one_song() {
        let due = |time, token, left| Input {
            next: Some(Next {
                token,
                remaining_ms: left,
                playback: 5,
            }),
            ..active(time)
        };
        let p = Policy::default().step(due(1, 10, 30_001));
        assert_eq!(p.urgent, None);
        let p = p.step(due(2, 10, 30_000));
        assert_eq!(p.urgent.map(|u| u.token), Some(10));
        assert_eq!(p.kbps, 500);
        assert!(p.step(due(3, 10, 35_000)).urgent.is_some());
        assert!(p.step(due(3, 10, 35_001)).urgent.is_none());
        assert!(p.step(due(3, 11, 31_000)).urgent.is_none());
        assert!(p.step(active(3)).urgent.is_none());
        assert!(
            p.step(Input {
                next: Some(Next {
                    token: 10,
                    remaining_ms: 31_000,
                    playback: 6
                }),
                ..active(3)
            })
            .urgent
            .is_none()
        );
    }
    #[test]
    fn absent_watermark_or_single_write_does_not_prove_congestion() {
        let low = Sample {
            lead_loss_ms: 401,
            ratio_permille: Some(820),
            ..Default::default()
        };
        assert_eq!(low.health(), Health::Unknown);
        assert_eq!(
            Sample {
                lead_loss_ms: 0,
                ..low
            }
            .health(),
            Health::Unknown
        );
        assert_eq!(
            Sample {
                ratio_permille: None,
                ..low
            }
            .health(),
            Health::Unknown
        );
        assert_eq!(
            Sample {
                pending_ms: 500,
                ..low
            }
            .health(),
            Health::Unknown
        );
        assert_eq!(Sample { lag_ms: 750, ..low }.health(), Health::Danger);
        assert_eq!(
            Sample {
                file: true,
                pending_ms: 500,
                ..Default::default()
            }
            .health(),
            Health::FileStall
        );
        assert_eq!(
            Sample {
                file: true,
                pending_ms: 5000,
                ..Default::default()
            }
            .health(),
            Health::Unknown
        );
    }
}
