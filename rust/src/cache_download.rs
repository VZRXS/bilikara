// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use url::Url;
pub const PIECE: u64 = 5 * 1024 * 1024;
pub const MIRROR: &str = "upos-sz-mirrorcoso1.bilivideo.com";
pub fn class(url: &Url) -> &'static str {
    let host = url.domain().unwrap_or_default();
    if url.port().is_some() || host.contains("mcdn") || host.contains("szbdyd") {
        return "other";
    }
    if host == MIRROR {
        return "mirror";
    }
    if host.ends_with(".akamaized.net")
        || host.starts_with("upos-") && host.ends_with(".bilivideo.com")
    {
        "given"
    } else {
        "other"
    }
}
pub fn preferred(speeds: &[u64]) -> Option<usize> {
    let best = (1..speeds.len()).rev().max_by_key(|&i| speeds[i])?;
    (speeds[best] > 0 && speeds[best] as u128 * 2 >= speeds[0] as u128 * 3).then_some(best)
}
pub fn first_total(range: &str, length: Option<u64>, piece: u64) -> Option<u64> {
    let total = range.split_once('/')?.1.parse::<u64>().ok()?;
    let size = total.min(piece);
    if size == 0 || length.is_some_and(|n| n != size) {
        return None;
    }
    range
        .eq_ignore_ascii_case(&format!("bytes 0-{}/{total}", size - 1))
        .then_some(total)
}
pub fn refused(code: u16) -> bool {
    matches!(code, 401 | 402 | 403 | 412 | 429 | 567)
}
type Samples = std::collections::VecDeque<(u64, u64)>;
fn speed(history: &mut Samples, now: u64, bytes: u64, ms: u64) -> f64 {
    history.push_back((now, bytes));
    while history.get(1).is_some_and(|&(t, _)| now - t >= ms) {
        history.pop_front();
    }
    let (t, start) = history[0];
    if now - t < ms {
        0.0
    } else {
        (bytes - start) as f64 * 1000.0 / (now - t) as f64
    }
}
/// Half-open. A claim remains owned even while its disk write is outstanding.
#[derive(Default)]
pub struct Piece {
    pub next: u64,
    pub end: u64,
    silent_at: u64,
    samples: Samples,
}
impl Piece {
    pub fn new(next: u64, end: u64, now: u64) -> Self {
        Self {
            next,
            end,
            silent_at: now.saturating_add(5000),
            ..Self::default()
        }
    }
    pub fn sent(&mut self, now: u64) {
        *self = Self::new(self.next, self.end, now);
    }
    pub fn claim(&mut self, n: usize, now: u64) -> (usize, bool) {
        let take = (self.end - self.next).min(n as u64);
        self.next += take;
        self.silent_at = now + 2500;
        (take as usize, self.next == self.end)
    }
}
#[derive(Default)]
pub struct Adapt {
    file: Samples,
    full_share: f64,
    trial: Option<(u64, u64, f64, usize)>,
    limited: Option<(usize, f64)>,
    handovers: std::collections::HashMap<u64, u8>,
}
impl Adapt {
    pub fn cut<P: std::ops::DerefMut<Target = Piece>>(
        &mut self,
        pieces: &mut [P],
        now: u64,
        written: u64,
        free: bool,
    ) -> Option<(usize, u64, u64)> {
        let rate = speed(&mut self.file, now, written, 1000);
        let active = pieces.iter().filter(|p| p.next < p.end).count();
        if let Some((at, before, old, n)) = self.trial.filter(|t| now - t.0 >= 1000) {
            let gain = (written - before) as f64 * 1000.0 / (now - at) as f64;
            if gain * 10.0 < old * 11.0 {
                self.limited.get_or_insert((n, old));
            }
            self.trial = None;
        }
        if !free && now >= 2000 {
            self.full_share = written as f64 * 1000.0 / now as f64 / pieces.len() as f64;
        }
        if !free || self.trial.is_some() {
            return None;
        }
        self.limited = self
            .limited
            .filter(|&(n, old)| active >= n || rate >= old * 0.75);
        let (mut best, shared) = (None, active == 1 && self.full_share > 0.0);
        for (i, p) in pieces.iter_mut().enumerate() {
            let p = &mut **p;
            if shared && p.samples.is_empty() {
                p.silent_at = p.silent_at.max(now + 2500);
            }
            let (left, bps) = (p.end - p.next, speed(&mut p.samples, now, p.next, 2000));
            let slow = left >= 524288
                && p.silent_at > now + 1500
                && bps > 0.0
                && left as f64 > 3.0 * bps
                && (!shared || bps.max(rate) * 1.1 < self.full_share)
                && (self.limited.is_none() || bps * 4.0 * (active as f64) < rate);
            let silent = now >= p.silent_at
                && self.handovers.get(&(p.next / PIECE)).copied().unwrap_or(0) < 3;
            if left > 0 && (silent || slow) {
                let keep = if slow { bps } else { 0.0 };
                let eta = left as f64 / keep;
                if best.is_none_or(|(_, _, old)| eta > old) {
                    best = Some((i, keep.ceil() as u64, eta));
                }
            }
        }
        let (i, keep, _) = best?;
        self.trial = Some((now, written, rate, active));
        let p = &mut pieces[i];
        if keep == 0 {
            *self.handovers.entry(p.next / PIECE).or_default() += 1;
        }
        let cut = p.next + keep;
        Some((i, cut, std::mem::replace(&mut p.end, cut)))
    }
}

#[cfg(test)]
mod tests;
