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
            if self.pending_ms >= 500 || self.lag_ms >= 750 || self.jump {
                return Health::Danger;
            }
            if (self.lead_loss_ms >= 400
                && (self.waiting_ms >= 100 || ratio.is_some_and(|r| r < 900)))
                || self.pending_ms.min(self.previous_pending_ms) >= 200
            {
                return Health::Congested;
            }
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
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Policy {
    /// Zero means no network output and no additional cap.
    pub kbps: u32,
    pub urgent: Option<Next>,
    pub block_requests_until: u64,
    stream: Option<(u64, u64)>,
    start: u64,
    reduced: Option<u64>,
    healthy: Option<u64>,
    downloading: bool,
}

impl Policy {
    pub fn step(self, input: Input) -> Self {
        if input.stream.is_none() {
            return Self::default();
        }
        let now = input.now_ms;
        let mut p = if self.stream != input.stream {
            Self {
                stream: input.stream,
                start: now,
                kbps: 8000,
                ..Self::default()
            }
        } else {
            self
        };
        let due = input.next.filter(|n| {
            let held = p
                .urgent
                .is_some_and(|u| u.playback == n.playback && u.token == n.token);
            n.remaining_ms <= if held { 35_000 } else { 30_000 }
        });
        if due.is_some() {
            return Self {
                urgent: due,
                kbps: 500,
                healthy: None,
                block_requests_until: 0,
                ..p
            };
        }
        if p.urgent.take().is_some() {
            p.start = now;
            p.kbps = 8000;
            p.reduced = None;
        }
        if !input.downloading || !p.downloading {
            p.kbps = p.kbps.min(16000);
            p.healthy = None;
        }
        p.downloading = input.downloading;
        if input.health != Health::Healthy {
            p.healthy = None
        }
        match input.health {
            Health::Danger => {
                p.kbps = 500;
                p.reduced = Some(now);
                if p.block_requests_until == 0 || now >= p.block_requests_until.saturating_add(4250)
                {
                    p.block_requests_until = now.saturating_add(750);
                }
            }
            Health::Congested => {
                if p.reduced.is_none_or(|at| now.saturating_sub(at) >= 600) {
                    p.kbps = (p.kbps / 2).max(500);
                    p.reduced = Some(now);
                }
            }
            Health::FileStall => {
                p.kbps = p.kbps.min(4000);
                p.reduced = Some(now);
            }
            Health::Unknown => p.kbps = p.kbps.min(16000),
            Health::Healthy if input.downloading && now.saturating_sub(p.start) >= 2000 => {
                if p.reduced.is_none() {
                    p.kbps = p.kbps.max(16000)
                }
                let since = *p.healthy.get_or_insert(now);
                if now.saturating_sub(since) >= 3000 {
                    p.kbps = (p.kbps + 2000).min(48000);
                    p.healthy = Some(now.saturating_sub(1000));
                }
            }
            Health::Healthy => {}
        }
        p
    }
    pub fn slots(self) -> usize {
        match self.kbps {
            0 => usize::MAX,
            1..=8000 => 1,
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
    fn protects_then_recovers_without_new_credit_for_idle_time() {
        let start = Policy::default().step(active(0));
        assert_eq!(start.kbps, 8000);
        assert_eq!(start.step(active(1999)).kbps, 8000);
        let stable = start.step(active(2000));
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
        assert_eq!(healthy.step(active(5799)).kbps, 4000);
        assert_eq!(healthy.step(active(5800)).kbps, 6000);
        assert_eq!(healthy.step(active(50_000)).kbps, 6000);
        let danger = stable.step(Input {
            health: Health::Danger,
            ..active(2300)
        });
        assert_eq!(danger.kbps, 500);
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
        assert_eq!(low.health(), Health::Congested);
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
            Health::Danger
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
