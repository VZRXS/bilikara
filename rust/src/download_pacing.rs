// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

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

/// Estimate buffered time only when the receiver position is inside one
/// continuous span actually written for this file. Positions are relative
/// to the published file (a growing L1 file can start after source zero).
pub fn file_lead_ms(length: u64, span: (u64, u64), duration: f64, position: f64) -> Option<i64> {
    let (start, end) = span;
    if !duration.is_finite()
        || duration <= 0.
        || !position.is_finite()
        || position < 0.
        || start >= end
        || end > length
    {
        return None;
    }
    let seconds = |byte: u64| duration * (byte as f64 / length as f64);
    let lead = seconds(end) - position;
    (position >= seconds(start) && lead >= 0.).then_some((lead * 1000.).floor() as i64)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileBuffer {
    #[default]
    Unconfirmed,
    /// Enough evidence for flow control, not enough to increase traffic.
    Steady,
    DeepOrComplete,
}

/// Keep the startup / post-Seek reserve until several receiver polls
/// confirm consumption. A completed contiguous tail needs no more reads.
pub fn file_buffered(
    lead_ms: Option<i64>,
    through_end: bool,
    advancing_ms: u64,
    reading: bool,
    pending_ms: u64,
) -> FileBuffer {
    match lead_ms {
        Some(lead) if through_end || lead >= 20_000 => FileBuffer::DeepOrComplete,
        Some(lead) if advancing_ms >= 6000 && reading && lead >= 3000 && pending_ms < 5000 => {
            FileBuffer::Steady
        }
        _ => FileBuffer::Unconfirmed,
    }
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
                Some(lead) if lead < 1500 && self.lead_loss_ms >= 150 => Health::Congested,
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
    pub file_buffer: FileBuffer,
    pub gap: bool,
    pub pending_ms: u64,
    pub lag_ms: u64,
    pub need_bps: Option<u64>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Input {
    /// Frequency in MHz and current transmit PHY rate in Mbps on the cast route.
    pub link: Option<(u32, u32)>,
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
    normal_before_priority: u32,
    priority_after: u64,
    recovering: bool,
}

pub const URGENT_KBPS: u32 = 64_000;

/// The PHY rate is a ceiling hint, never evidence that the receiver is healthy.
/// Both directions share airtime with Wi-Fi overhead and sometimes a second hop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkLimits {
    pub band: &'static str,
    pub tx_link_mbps: Option<u32>,
    pub normal_kbps: u32,
    pub urgent_kbps: u32,
}
impl LinkLimits {
    pub fn for_link(link: Option<(u32, u32)>) -> Self {
        let (mhz, tx) = link.unwrap_or_default();
        let band = match mhz {
            2400..=2500 => "2.4GHz",
            4900..=5924 => "5GHz",
            5925..=7125 => "6GHz",
            _ => "unknown",
        };
        let tx_link_mbps = (1..=100_000).contains(&tx).then_some(tx);
        let fast = tx_link_mbps
            .filter(|v| *v >= 400 && matches!(band, "5GHz" | "6GHz"))
            .map(|v| (v * 250).min(384_000));
        Self {
            band,
            tx_link_mbps,
            normal_kbps: fast.unwrap_or(48_000),
            urgent_kbps: fast.unwrap_or(URGENT_KBPS),
        }
    }

    /// Apply the prefetch ceiling without losing the measured route.
    pub fn for_buffer(self, buffer: FileBuffer) -> Self {
        if buffer == FileBuffer::Steady {
            Self {
                band: self.band,
                tx_link_mbps: self.tx_link_mbps,
                ..Self::for_link(None)
            }
        } else {
            self
        }
    }
}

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
        // A short prefetch can include seconds of unacknowledged writes.
        // Retain head priority, but never carry PHY speeds or ramp time
        // from a deeper reserve into this window.
        let shallow = input.delivery.file_buffer == FileBuffer::Steady;
        let can_grow = input.health == Health::Healthy && !shallow;
        let limits = LinkLimits::for_link(input.link).for_buffer(input.delivery.file_buffer);
        p.kbps = p.kbps.min(limits.normal_kbps);
        p.normal_before_priority = p.normal_before_priority.min(limits.normal_kbps);
        let delivery = input.delivery;
        let severe = delivery.pending_ms >= 5000 || delivery.lag_ms > 2000;
        // Normal live flow control can block a send for almost a second.
        // Use the delivery-specific health signal, not a pending socket alone.
        let blocked =
            delivery.lag_ms > 0 || matches!(input.health, Health::Danger | Health::FileStall);
        let pressure = input.health >= Health::FileStall;
        if severe || delivery.gap {
            return Self {
                stream: input.stream,
                paused: severe,
                recovering: true,
                kbps: if severe { 0 } else { RECOVERY_KBPS },
                priority_after: now.saturating_add(2000),
                ..Self::default()
            };
        }
        // With no cache traffic a soft live watermark dip cannot be caused
        // by the downloader. Keep the next transfer's initial budget, not
        // a history of reductions (or growth) accumulated while idle.
        if !input.downloading && input.next.is_none() {
            let protected = blocked || (p.recovering && now < p.priority_after);
            return Self {
                stream: input.stream,
                kbps: if protected { RECOVERY_KBPS } else { 16_000 },
                recovering: protected,
                priority_after: if blocked {
                    now.saturating_add(2000)
                } else {
                    p.priority_after
                },
                ..Self::default()
            };
        }
        if blocked && p.urgent.is_some() {
            return Self {
                stream: input.stream,
                kbps: p.normal_before_priority,
                reduced: Some(now),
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
            p.kbps = p.normal_before_priority;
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
            if !held {
                p.normal_before_priority = p.kbps;
            }
            let fallback = delivery
                .need_bps
                .filter(|bps| *bps > 0)
                .map_or(16000, |bps| {
                    (bps / 500).clamp(1, u64::from(URGENT_KBPS)) as u32
                })
                .max(p.normal_before_priority);
            let fast = limits.urgent_kbps > URGENT_KBPS;
            if !held {
                // Fast routes start at the same bounded priority rate, then
                // earn the remainder of the PHY ceiling through healthy samples.
                p.urgent_kbps = fallback;
                p.reduced = None;
                p.healthy = None;
            }
            if !can_grow {
                p.healthy = None;
            }
            if pressure && p.reduced.is_none_or(|at| now.saturating_sub(at) >= 600) {
                p.urgent_kbps = (p.urgent_kbps / 2).max(8000).min(p.urgent_kbps);
                p.reduced = Some(now);
            } else if p.reduced.is_some()
                && can_grow
                && now.saturating_sub(*p.healthy.get_or_insert(now)) >= 2000
            {
                p.reduced = None;
                p.healthy = Some(now);
            }
            if fast
                && can_grow
                && p.reduced.is_none()
                && now.saturating_sub(*p.healthy.get_or_insert(now)) >= 1000
            {
                p.urgent_kbps = (p.urgent_kbps * 3 / 2).max(8000);
                p.healthy = Some(now);
            }
            let ceiling = if fast { limits.urgent_kbps } else { fallback };
            return Self {
                urgent_kbps: if p.reduced.is_some() || fast || shallow {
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
        if !can_grow || !input.downloading {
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
            Health::Healthy if input.downloading && can_grow => {
                let since = *p.healthy.get_or_insert(now);
                if p.reduced.is_some() {
                    if now.saturating_sub(since) >= 2000 {
                        p.reduced = None;
                        p.kbps = p.kbps.max(8000);
                        p.healthy = Some(now);
                    }
                } else if now.saturating_sub(since) >= 1000 {
                    p.kbps = (p.kbps * 3 / 2).min(limits.normal_kbps);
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
            rate => Self::parallel_ranges(rate),
        }
    }

    pub fn urgent_slots(self) -> usize {
        Self::parallel_ranges(self.urgent_kbps)
    }

    fn parallel_ranges(kbps: u32) -> usize {
        // 9000036: 42 simultaneous ranges delivered 406 Mbps. Allow a
        // little headroom per connection; the byte bucket still limits all.
        kbps.div_ceil(8000).clamp(2, 48) as usize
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
    fn file_buffered_requires_contiguous_coverage_and_stable_consumption() {
        use FileBuffer::{DeepOrComplete, Steady, Unconfirmed};
        for (lead, end, advancing, reading, pending, expected) in [
            (None, true, 6000, true, 0, Unconfirmed),
            (Some(0), true, 0, false, 0, DeepOrComplete),
            (Some(0), false, 6000, true, 0, Unconfirmed),
            (Some(20_000), false, 0, false, 5000, DeepOrComplete),
            (Some(19_999), false, 0, true, 800, Unconfirmed),
            (Some(2999), false, 6000, true, 800, Unconfirmed),
            (Some(3000), false, 5999, true, 800, Unconfirmed),
            (Some(3000), false, 6000, false, 0, Unconfirmed),
            (Some(3000), false, 6000, true, 4999, Steady),
            (Some(3000), false, 6000, true, 5000, Unconfirmed),
            (Some(3935), false, 8000, true, 3839, Steady),
        ] {
            assert_eq!(
                file_buffered(lead, end, advancing, reading, pending),
                expected,
                "{lead:?} end={end} advancing={advancing} reading={reading} pending={pending}"
            );
        }
    }

    #[test]
    fn steady_prefetch_caps_inherited_rates_and_never_recovers_a_reduced_budget() {
        let fast = |ms| Input {
            link: Some((5240, 2401)),
            ..active(ms)
        };
        let full = (0..10).fold(Policy::default(), |p, t| p.step(fast(t * 1000)));
        assert_eq!(full.kbps, 384_000);
        let mut shallow = fast(10_000);
        shallow.delivery.file_buffer = FileBuffer::Steady;
        shallow.delivery.need_bps = Some(3_000_000);
        let mut normal = full.step(shallow);
        assert_eq!(normal.kbps, 48_000);
        shallow.next = due(10_000).next;
        for (need, expected) in [(3_000_000, 48_000), (40_000_000, 64_000)] {
            shallow.delivery.need_bps = Some(need);
            let priority = normal.step(shallow);
            assert_eq!(priority.urgent_kbps, expected);
            assert_eq!(
                priority
                    .step(Input {
                        now_ms: 14_000,
                        ..shallow
                    })
                    .urgent_kbps,
                expected
            );
        }
        let slow = Input {
            health: Health::Congested,
            ..fast(0)
        };
        normal = Policy::default().step(slow).step(Input {
            now_ms: 600,
            ..slow
        });
        assert_eq!(normal.kbps, 4000);
        shallow.next = None;
        for ms in [1000, 3000, 6000] {
            normal = normal.step(Input {
                now_ms: ms,
                ..shallow
            });
            assert_eq!(normal.kbps, 4000);
        }
        assert_eq!(normal.step(fast(7000)).kbps, 4000);
        assert_eq!(normal.step(fast(7000)).step(fast(9000)).kbps, 8000);
    }

    #[test]
    fn recovery_priority_halves_on_congestion_and_ignores_paced_eta() {
        let mut input = due(0);
        input.delivery.need_bps = Some(40_000_000);
        let p = Policy::default().step(input);
        input.health = Health::Congested;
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
                lead_loss_ms: 150,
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
    fn wifi_link_priority_preserves_budget_across_receiver_flow_control() {
        let ordinary = (0..=3).fold(Policy::default(), |p, t| p.step(active(t * 1000)));
        let priority = ordinary.step(due(3200));
        assert_eq!(priority.urgent_kbps, 48000);
        let mut next = due(3400);
        next.delivery.pending_ms = 919;
        assert_eq!(priority.step(next).urgent_kbps, 48000);
        for health in [Health::Danger, Health::FileStall] {
            let revoked = priority.step(Input { health, ..next });
            assert!(revoked.urgent.is_none());
            assert_eq!(revoked.kbps, 48000);
        }
        next.delivery.lag_ms = 1;
        assert_eq!(priority.step(next).kbps, 48000);
        let mut unknown = due(0);
        unknown.delivery.need_bps = None;
        assert_eq!(Policy::default().step(unknown).urgent_kbps, 16000);
    }
    #[test]
    fn wifi_link_low_watermark_ignores_frame_jitter() {
        let health = |lead_loss_ms| {
            Sample {
                lead_ms: Some(1499),
                lead_loss_ms,
                ..Default::default()
            }
            .health()
        };
        for loss in [1, 40, 149] {
            assert_eq!(health(loss), Health::Unknown);
        }
        assert_eq!(health(150), Health::Congested);
    }
    #[test]
    fn wifi_link_caps_and_roaming_are_live_not_latched() {
        let step = |p: Policy, t, link| p.step(Input { link, ..active(t) });
        for (link, expected) in [
            (None, 48000),
            (Some((2462, 206)), 48000),
            (Some((2462, 1253)), 48000),
            (Some((5240, 206)), 48000),
            (Some((5240, 0)), 48000),
            (Some((0, 1253)), 48000),
            (Some((5240, 1253)), 313250),
            (Some((6115, 2593)), 384000),
        ] {
            let p = (0..12).fold(Policy::default(), |p, t| step(p, t * 1000, link));
            assert_eq!(p.kbps, expected, "{link:?}");
            assert_eq!(step(p, 11200, Some((2462, 206))).kbps, 48000);
            assert_eq!(step(p, 11200, None).kbps, 48000);
        }
    }
    #[test]
    fn wifi_link_fast_priority_starts_from_fallback_and_ramps() {
        let mut input = due(0);
        input.link = Some((5240, 1253));
        input.delivery.need_bps = Some(12_000_000);
        let ordinary = Policy {
            kbps: 8000,
            stream: input.stream,
            ..Default::default()
        };
        let urgent = ordinary.step(input);
        assert_eq!(urgent.urgent_kbps, 24000);
        assert_eq!(
            urgent
                .step(Input {
                    now_ms: 1000,
                    ..input
                })
                .urgent_kbps,
            36000
        );
        input.delivery.need_bps = None;
        assert_eq!(ordinary.step(input).urgent_kbps, 16000);
        input.delivery.need_bps = Some(70_000_000);
        assert_eq!(ordinary.step(input).urgent_kbps, 64000);
    }

    #[test]
    fn wifi_link_fast_path_still_backs_off_and_revokes_priority() {
        let link = Some((5240, 1253));
        let fast = |t| Input { link, ..active(t) };
        let p = (0..12).fold(Policy::default(), |p, t| p.step(fast(t * 1000)));
        let slow = p.step(Input {
            health: Health::Danger,
            ..fast(11200)
        });
        assert_eq!(slow.kbps, 156625);
        assert_eq!(slow.step(fast(11400)).kbps, 156625);
        let due = |t| Input { link, ..due(t) };
        let urgent = p.step(due(11200));
        assert_eq!(urgent.urgent_kbps, 313250);
        assert_eq!(
            urgent
                .step(Input {
                    link: None,
                    ..due(11400)
                })
                .urgent_kbps,
            48000
        );
        assert_eq!(
            urgent
                .step(Input {
                    health: Health::Congested,
                    ..due(11400)
                })
                .urgent_kbps,
            156625
        );
        let mut wait = due(11400);
        wait.delivery.pending_ms = 919;
        assert_eq!(urgent.step(wait).urgent_kbps, 313250);
        wait.health = Health::Danger;
        let withdrawn = urgent.step(wait);
        assert!(withdrawn.urgent.is_none());
        assert_eq!(withdrawn.kbps, 313250);
        wait.delivery.pending_ms = 5000;
        assert!(urgent.step(wait).paused);
        let first = Policy::default().step(due(0));
        assert_eq!(first.urgent_kbps, 16000);
        assert_eq!(
            (1..12)
                .fold(first, |p, t| p.step(due(t * 1000)))
                .urgent_kbps,
            313250
        );
    }
    #[test]
    fn recovery_caps_urgent_at_twice_media_demand_or_prior_budget() {
        let mut input = due(0);
        assert_eq!(Policy::default().step(input).urgent_kbps, 16000);
        input.delivery.need_bps = Some(12_000_000);
        assert_eq!(Policy::default().step(input).urgent_kbps, 24000);
        input.delivery.need_bps = Some(55_000_000);
        assert_eq!(Policy::default().step(input).urgent_kbps, 64000);
    }

    #[test]
    fn recovery_withdraws_urgent_on_file_stall_or_live_lag() {
        let priority = Policy::default().step(due(0));
        assert!(priority.urgent.is_some());
        for (pending_ms, lag_ms) in [(500, 0), (0, 1)] {
            let mut input = due(200);
            if pending_ms >= 500 {
                input.health = Health::FileStall;
            }
            input.delivery.pending_ms = pending_ms;
            input.delivery.lag_ms = lag_ms;
            let blocked = priority.step(input);
            assert!(blocked.urgent.is_none());
            assert_eq!(blocked.kbps, 16000);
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
    fn idle_live_flow_control_does_not_bank_backoff_for_the_next_download() {
        let idle = |now_ms| Input {
            downloading: false,
            health: Sample {
                lead_ms: Some(92),
                lead_loss_ms: 400,
                pending_ms: 1773,
                ..Default::default()
            }
            .health(),
            delivery: Delivery {
                pending_ms: 1773,
                ..Default::default()
            },
            ..active(now_ms)
        };
        let p = (0..=15).fold(Policy::default(), |p, t| p.step(idle(t * 200)));
        assert_eq!(p.kbps, 16_000);
        let fresh = p.step(active(3200));
        assert_eq!(fresh.kbps, 16_000);
        assert_eq!(fresh.step(active(4200)).kbps, 24_000);
        let mut severe = idle(3400);
        severe.delivery.pending_ms = 5000;
        assert!(p.step(severe).paused);
        let mut gap = idle(3600);
        gap.delivery.gap = true;
        assert_eq!(p.step(gap).kbps, 4000);
        let mut lagging = idle(3600);
        lagging.health = Health::Danger;
        lagging.delivery.lag_ms = 500;
        assert_eq!(p.step(lagging).kbps, 4000);
        let mut busy = idle(3800);
        busy.downloading = true;
        assert_eq!(fresh.step(busy).kbps, 8000);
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
