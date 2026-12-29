// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Whether the thread that composes still comes back from the companion. A
//! graphics driver that stopped answering keeps a call forever: no deadline and
//! no cancellation inside of it can end it, so somebody else has to look.
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// So much of the time between two looks counts at the most. Whoever watches
/// looks many times a second, or after a question to the receiver ran out of
/// time. A longer gap means that nobody ran: iOS suspends an App that left the
/// screen while the clock goes on, and that is not the driver's silence.
const GAP: Duration = Duration::from_secs(5);

pub struct Pulse(Mutex<Watch>);
struct Watch {
    looked: Instant,
    /// The time that counted, up to the last look.
    counted: Duration,
    /// The last sign of life inside a call, on that clock; `None` while no call runs.
    beat: Option<Duration>,
    #[cfg(test)]
    suspended: Duration,
}
impl Watch {
    fn look(&mut self) -> Duration {
        let gap = self.looked.elapsed();
        #[cfg(test)]
        let gap = gap + std::mem::take(&mut self.suspended);
        self.looked = Instant::now();
        self.counted += gap.min(GAP);
        self.counted
    }
}
impl Default for Pulse {
    fn default() -> Self {
        Self(Mutex::new(Watch {
            looked: Instant::now(),
            counted: Duration::ZERO,
            beat: None,
            #[cfg(test)]
            suspended: Duration::ZERO,
        }))
    }
}
/// A call into the companion, for as long as it lives.
pub struct Call<'a>(&'a Pulse);
impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.0.watch().beat = None;
    }
}
impl Pulse {
    fn watch(&self) -> MutexGuard<'_, Watch> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn enter(&self) -> Call<'_> {
        let mut watch = self.watch();
        watch.beat = Some(watch.look());
        Call(self)
    }
    /// The call came back to us, if one runs.
    pub fn beat(&self) {
        let mut watch = self.watch();
        let now = watch.look();
        if let Some(beat) = &mut watch.beat {
            *beat = now;
        }
    }
    /// As if so much time had gone by under the eyes of somebody who watches.
    #[cfg(test)]
    pub fn skip(&self, time: Duration) {
        self.watch().counted += time;
    }
    /// As if the system had suspended the App for so long.
    #[cfg(test)]
    pub fn suspended(&self, time: Duration) {
        self.watch().suspended += time;
    }
    /// How long the call that runs has not come back; `None` without one.
    pub fn silent(&self) -> Option<Duration> {
        let mut watch = self.watch();
        let now = watch.look();
        watch.beat.map(|beat| now.saturating_sub(beat))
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

    #[test]
    fn time_in_which_nobody_ran_is_not_the_drivers_silence() {
        let pulse = Pulse::default();
        let _call = pulse.enter();
        pulse.suspended(Duration::from_secs(4439));
        let silent = pulse.silent().unwrap();
        assert!((GAP..GAP * 2).contains(&silent), "{silent:?}");
        // What is watched counts in full, before and after.
        pulse.skip(Duration::from_secs(15));
        assert!(pulse.silent().unwrap() >= GAP + Duration::from_secs(15));
        // A sign of life right after the App runs again starts anew.
        pulse.suspended(Duration::from_secs(4439));
        pulse.beat();
        assert!(pulse.silent().unwrap() < GAP);
    }
}
