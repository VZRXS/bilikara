// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Whether the thread that composes still comes back from the companion. A
//! graphics driver that stopped answering keeps a call forever: no deadline and
//! no cancellation inside of it can end it, so somebody else has to look.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub struct Pulse {
    born: Instant,
    /// Milliseconds since `born`, plus one, of the last sign of life inside a
    /// call; 0 while no call runs.
    beat: AtomicU64,
    #[cfg(test)]
    skipped: AtomicU64,
}
impl Default for Pulse {
    fn default() -> Self {
        Self {
            born: Instant::now(),
            beat: AtomicU64::new(0),
            #[cfg(test)]
            skipped: AtomicU64::new(0),
        }
    }
}
/// A call into the companion, for as long as it lives.
pub struct Call<'a>(&'a Pulse);
impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.0.beat.store(0, Ordering::Release);
    }
}
impl Pulse {
    fn now(&self) -> u64 {
        let now = self.born.elapsed().as_millis() as u64 + 1;
        #[cfg(test)]
        let now = now + self.skipped.load(Ordering::Acquire);
        now
    }
    pub fn enter(&self) -> Call<'_> {
        self.beat.store(self.now(), Ordering::Release);
        Call(self)
    }
    /// The call came back to us, if one runs.
    pub fn beat(&self) {
        let now = self.now();
        let _ = self
            .beat
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                (old != 0).then_some(now)
            });
    }
    /// As if so much time had gone by.
    #[cfg(test)]
    pub fn skip(&self, time: Duration) {
        let time = time.as_millis() as u64;
        self.skipped.fetch_add(time, Ordering::AcqRel);
    }
    /// How long the call that runs has not come back; `None` without one.
    pub fn silent(&self) -> Option<Duration> {
        let beat = self.beat.load(Ordering::Acquire);
        (beat != 0).then(|| Duration::from_millis(self.now().saturating_sub(beat)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_call_that_does_not_come_back_is_silent() {
        let pulse = Pulse::default();
        pulse.beat();
        assert_eq!(pulse.silent(), None, "no call runs");
        let call = pulse.enter();
        std::thread::sleep(Duration::from_millis(30));
        assert!(pulse.silent().unwrap() >= Duration::from_millis(29));
        pulse.beat();
        assert!(pulse.silent().unwrap() < Duration::from_millis(29));
        drop(call);
        assert_eq!(pulse.silent(), None);
    }
}
