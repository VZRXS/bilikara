// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What is known about this machine's composited pictures: on a phone what
//! its system says about the encoder, on a computer a measured run.
use super::profiles::{FRAME_RATES, Profiles};
use crate::cast_compositor::{Hardware, hardware};
use bilikara_rust::cast_capability::{Speed, encoding_speed, keeps_up};
use serde_json::{Value, json};

pub(super) struct Machine {
    hardware: Option<Hardware>,
    measured: Option<u32>,
}

impl Machine {
    pub fn of(profiles: &Profiles, now: i64) -> Self {
        Self {
            hardware: hardware(),
            measured: profiles.machine(now),
        }
    }

    pub fn speed(&self) -> Option<Speed> {
        let measured = self.measured.map(encoding_speed);
        match &self.hardware {
            // The pictures of a receiver's test are made here as well: a
            // phone that fell behind then is not judged by its data sheet.
            Some(_) if measured == Some(Speed::TooSlow) => measured,
            Some(hardware) => hardware.encoder.speed(),
            None => measured,
        }
    }

    fn keeps_up(&self, frame_rate: u32) -> Option<bool> {
        let said = self.hardware.as_ref().map(|h| h.encoder);
        if frame_rate > FRAME_RATES[0] && said.is_some_and(|e| e.fps60 == Some(false)) {
            return Some(false);
        }
        let measured = self.measured.filter(|_| said.is_none());
        keeps_up(self.speed(), measured, frame_rate)
    }

    /// For the Host page: `refused` names what this machine cannot make.
    pub fn snapshot(&self) -> Value {
        let mut refused = Vec::new();
        if self.keeps_up(FRAME_RATES[0]) == Some(false) {
            refused.extend(["composited".to_owned(), "transitions".to_owned()]);
        }
        let fast = FRAME_RATES.iter().filter(|rate| **rate > FRAME_RATES[0]);
        refused.extend(
            fast.filter(|rate| self.keeps_up(**rate) == Some(false))
                .map(u32::to_string),
        );
        json!({
            "known": self.speed().is_some(),
            "speed": self.speed().map(crate::cast_compositor::hardware::speed_name),
            "chip": self.hardware.as_ref().map(|h| &h.chip),
            "speed_milli": self.measured,
            "refused": refused,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bilikara_rust::cast_capability::Encoder;

    fn machine(encoder: Option<Encoder>, measured: Option<u32>) -> Machine {
        Machine {
            hardware: encoder.map(|encoder| Hardware {
                chip: "chip".into(),
                encoder,
            }),
            measured,
        }
    }

    #[test]
    fn what_a_machine_cannot_make_is_named() {
        let encoder = |fps30, fps60| {
            Some(Encoder {
                hardware: Some(true),
                fps30,
                fps60,
            })
        };
        let all = json!(["composited", "transitions", "60"]);
        for (encoder, measured, speed, refused) in [
            (None, None, Value::Null, json!([])),
            (None, Some(800), json!("too_slow"), all.clone()),
            (None, Some(1_700), json!("enough"), json!(["60"])),
            (None, Some(2_600), json!("enough"), json!([])),
            (
                encoder(Some(true), Some(true)),
                None,
                json!("ample"),
                json!([]),
            ),
            (encoder(Some(true), None), None, json!("enough"), json!([])),
            (
                encoder(Some(true), Some(false)),
                None,
                json!("enough"),
                json!(["60"]),
            ),
            // A measured run counts against a phone, never for it.
            (
                encoder(Some(true), Some(true)),
                Some(900),
                json!("too_slow"),
                all.clone(),
            ),
            (
                encoder(Some(true), Some(true)),
                Some(1_200),
                json!("ample"),
                json!([]),
            ),
            (encoder(None, None), Some(5_000), Value::Null, json!([])),
        ] {
            let shown = machine(encoder, measured).snapshot();
            assert_eq!(shown["speed"], speed, "{shown}");
            assert_eq!(shown["refused"], refused, "{shown}");
            assert_eq!(shown["known"], !speed.is_null());
        }
    }
}
