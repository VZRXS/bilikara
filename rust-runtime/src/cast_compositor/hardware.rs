// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a phone's system says about its chip and its video encoder. A phone
//! is judged by this; computers are measured instead.
use bilikara_rust::cast_capability::{Encoder, Speed};
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hardware {
    /// The chip as the system names it, for reports and for the person who
    /// reads the result. Empty when it has no name for it.
    pub chip: String,
    pub encoder: Encoder,
}

impl Hardware {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"chip": self.chip, "hardware": self.encoder.hardware,
            "fps30": self.encoder.fps30, "fps60": self.encoder.fps60,
            "speed": self.encoder.speed().map(speed_name)})
    }
}

pub fn speed_name(speed: Speed) -> &'static str {
    match speed {
        Speed::TooSlow => "too_slow",
        Speed::Tight => "tight",
        Speed::Enough => "enough",
        Speed::Ample => "ample",
    }
}

static HARDWARE: OnceLock<Hardware> = OnceLock::new();

/// Keeps the installed platform's answer. Asking it can take a while, so it
/// is asked once, away from every lock.
pub(super) fn learn(compositor: &std::sync::Arc<dyn super::Compositor>) {
    let compositor = compositor.clone();
    let asked = std::thread::Builder::new().name("cast-hardware".into());
    let _ = asked.spawn(move || {
        if let Some(hardware) = compositor.hardware() {
            let _ = HARDWARE.set(hardware);
        }
    });
}

/// `None` on computers, and on a phone that has not answered yet.
pub fn hardware() -> Option<Hardware> {
    #[cfg(test)]
    if let Some(replacement) = super::tests::replacement() {
        return replacement.hardware();
    }
    #[cfg(target_os = "ios")]
    return Some(HARDWARE.get_or_init(|| apple(&apple_model())).clone());
    #[cfg(not(target_os = "ios"))]
    HARDWARE.get().cloned()
}

/// Every iPhone and iPad of the supported systems encodes H.264 at 1080p in
/// hardware. Compositing at 60 pictures a second is offered from the A12 on.
#[cfg(any(target_os = "ios", test))]
fn apple(model: &str) -> Hardware {
    let newer = bilikara_rust::cast_capability::apple_a12_or_newer(model);
    Hardware {
        chip: model.to_owned(),
        encoder: Encoder {
            hardware: newer.map(|_| true),
            fps30: newer.map(|_| true),
            fps60: newer,
        },
    }
}

#[cfg(target_os = "ios")]
fn apple_model() -> String {
    // SAFETY: a zeroed `utsname` is valid, `uname` fills it with
    // NUL-terminated strings, and `machine` is read within its array.
    unsafe {
        let mut name: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut name) != 0 {
            return String::new();
        }
        let bytes = name.machine.iter().map(|byte| *byte as u8);
        let bytes: Vec<u8> = bytes.take_while(|byte| *byte != 0).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_iphone_is_judged_by_its_model() {
        let of = |model| apple(model).json();
        assert_eq!(of("iPhone17,3")["speed"], "ample");
        assert_eq!(of("iPhone9,1")["speed"], "enough");
        assert_eq!(of("iPhone9,1")["fps60"], false);
        // A simulator, or a name of the future: nothing is claimed.
        assert!(of("arm64")["speed"].is_null());
    }
}
