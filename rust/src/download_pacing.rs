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
                Some(lead) if lead < 1000 && self.low_for_ms >= 2000 => Health::Congested,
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
pub struct Input {
    pub now_ms: u64,
    pub stream: Option<(u64, u64)>,
    pub health: Health,
    pub downloading: bool,
    pub next: Option<Next>,
    pub progress: Option<(u64, u64)>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Policy {
    /// Zero means no network output and no additional cap.
    pub kbps: u32,
    pub urgent: Option<Next>,
    pub block_requests_until: u64,
    stream: Option<(u64, u64)>,
    reduced: Option<u64>,
    healthy: Option<u64>,
    window: Option<(Next, u64, u64)>,
    pub eta_ms: Option<u64>,
}

pub const URGENT_KBPS: u32 = 64_000;

impl Policy {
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
        self.eta_ms = (done > bytes).then(|| {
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
        let held = input.next.is_some_and(|next| p.holds(next));
        if !held && p.urgent.take().is_some() {
            p.kbps = 16000;
            p.reduced = None;
            p.window = None;
            p.eta_ms = None;
        }
        p.estimate(input);
        if held
            || input.next.is_some_and(|n| {
                n.remaining_ms <= 30_000
                    || p.eta_ms
                        .is_some_and(|eta| eta.saturating_add(20_000) >= n.remaining_ms)
            })
        {
            // Latch to this attempt: measuring the boosted rate must not
            // immediately revoke the boost. A seek backwards exits the latch.
            return Self {
                urgent: input.next.map(|mut n| {
                    if let Some(old) = p.urgent {
                        n.remaining_ms = n.remaining_ms.min(old.remaining_ms);
                    }
                    n
                }),
                kbps: 500,
                healthy: None,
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
                p.kbps = p.kbps.max(8000);
                let since = *p.healthy.get_or_insert(now);
                if now.saturating_sub(since) >= 1000 {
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
        assert_eq!(p.step(active(6200)).kbps, 8000);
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
        assert_eq!(healthy.step(active(3799)).kbps, 8000);
        assert_eq!(healthy.step(active(3800)).kbps, 12000);
        assert_eq!(healthy.step(active(50_000)).kbps, 12000);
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
    fn sustained_pressure_not_a_producer_wait_or_single_gop() {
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
