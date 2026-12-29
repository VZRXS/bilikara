// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! What a test found out about each receiver, how its composited picture is
//! encoded, and how fast this machine makes one. `cast-profiles.json` lies beside `cast-devices.json`: versions
//! without it refuse that whole file for one unknown field.
use bilikara_rust::cast_capability::{Evidence, usual_bit_rate};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, io, io::Read, path::Path};

const FILE: &str = "cast-profiles.json";
const KEPT: usize = 128;
/// Raised when the test's own stream changes what an answer means.
const TEST: u32 = 1;
/// A television gets new firmware, and people forget why something is off.
const VALID_SECONDS: i64 = 180 * 24 * 3600;
/// kbit/s of the composited picture; the first is usual for 30 pictures.
pub(crate) const BIT_RATES: [u32; 6] = [8_000, 4_000, 6_000, 12_000, 16_000, 20_000];
/// The most pictures a second that composited songs keep; the first is usual.
pub(crate) const FRAME_RATES: [u32; 2] = [30, 60];
/// Lines of the composited picture; the first is usual. A song of the same size
/// can go through undecoded, one of another size is composed.
pub(crate) const HEIGHTS: [u32; 2] = [1080, 720];

/// How composited pictures are made for one receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Quality {
    /// In kbit/s.
    pub bit_rate: u32,
    pub frame_rate: u32,
    pub height: u32,
}
impl Default for Quality {
    fn default() -> Self {
        Self {
            bit_rate: BIT_RATES[0],
            frame_rate: FRAME_RATES[0],
            height: HEIGHTS[0],
        }
    }
}
impl Quality {
    /// Of the whole picture.
    pub fn size(self) -> (u32, u32) {
        match self.height {
            720 => (1280, 720),
            _ => (1920, 1080),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Tested {
    pub test: u32,
    pub at: i64,
    /// Of the receiver's own description of itself; another one is another
    /// device or another firmware.
    pub receiver: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composited: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_change: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mp4: Option<bool>,
}
impl Tested {
    pub fn new(evidence: &Evidence, receiver: String, at: i64) -> Self {
        Self {
            test: TEST,
            at,
            receiver,
            composited: evidence.composited,
            size_change: evidence.size_change,
            live: evidence.live,
            file: evidence.file,
            mp4: evidence.mp4,
        }
    }
    pub fn evidence(&self) -> Evidence {
        Evidence {
            composited: self.composited,
            size_change: self.size_change,
            live: self.live,
            file: self.file,
            mp4: self.mp4,
        }
    }
    fn valid(&self, now: i64) -> bool {
        self.test == TEST && (0..VALID_SECONDS).contains(&now.saturating_sub(self.at))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Profile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tested: Option<Tested>,
    /// "Use anyway": answers can be wrong. The next test ends it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub anyway: bool,
    /// Chosen by hand; `None` is automatic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Only the screens between songs are composited (`Picture::Transitions`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub transitions: bool,
    /// Pure media by choice. `cast-devices.json` cannot tell that from a
    /// receiver whose picture was never chosen: there it is automatic.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pure: bool,
    pub used: i64,
    /// The receiver has no lasting identity: for this run only.
    #[serde(skip)]
    pub transient: bool,
}
impl Profile {
    /// What the Host page offers no longer: it did not play in the test, and
    /// nobody insists on it.
    pub fn refused(&self, now: i64) -> Vec<&'static str> {
        let Some(evidence) = self
            .test(now)
            .filter(|_| !self.anyway)
            .map(Tested::evidence)
        else {
            return Vec::new();
        };
        [
            ("composited", evidence.composited),
            // It needs the same screens, only fewer of them.
            ("transitions", evidence.composited),
            ("live", evidence.any_live()),
            ("file", evidence.file),
        ]
        .into_iter()
        .filter_map(|(what, works)| (works == Some(false)).then_some(what))
        .collect()
    }
    pub fn refuses_composited(&self, now: i64) -> bool {
        self.refused(now).contains(&"composited")
    }
    pub fn test(&self, now: i64) -> Option<&Tested> {
        self.tested.as_ref().filter(|t| t.valid(now))
    }
    pub fn quality(&self) -> Quality {
        self.quality_up_to(u32::MAX)
    }
    /// With at most `most` pictures a second. The automatic bit rate follows
    /// the pictures; no receiver is asked for more than 30 without a choice,
    /// because a test does not show more.
    pub fn quality_up_to(&self, most: u32) -> Quality {
        self.quality_at(self.height.unwrap_or(HEIGHTS[0]), most)
    }
    fn quality_at(&self, height: u32, most: u32) -> Quality {
        let frame_rate = self.frame_rate.unwrap_or(FRAME_RATES[0]).min(most);
        let usual = usual_bit_rate(frame_rate, height);
        Quality {
            bit_rate: self.bit_rate.unwrap_or(usual),
            frame_rate,
            height,
        }
    }
}

/// A measured run of this machine's own composited pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Machine {
    at: i64,
    /// Media time per wall time at 30 pictures a second, in thousandths.
    speed_milli: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profiles {
    schema_version: u32,
    devices: BTreeMap<String, Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine: Option<Machine>,
}
impl Default for Profiles {
    fn default() -> Self {
        Self {
            schema_version: 1,
            devices: BTreeMap::new(),
            machine: None,
        }
    }
}
impl Profiles {
    /// The last measured speed, while it still counts.
    pub fn machine(&self, now: i64) -> Option<u32> {
        let measured = self.machine?;
        let counts = (0..VALID_SECONDS).contains(&now.saturating_sub(measured.at));
        counts.then_some(measured.speed_milli)
    }
    /// `None`: it cannot make them at the moment.
    pub fn measured(&mut self, now: i64, speed_milli: Option<u32>) {
        self.machine = speed_milli.map(|speed_milli| Machine {
            at: now,
            speed_milli,
        });
    }
    pub fn get(&self, key: &str) -> Option<&Profile> {
        self.devices.get(key)
    }
    #[cfg(test)]
    pub fn quality(&self, key: &str) -> Quality {
        self.quality_up_to(key, u32::MAX)
    }
    pub fn quality_up_to(&self, key: &str, most: u32) -> Quality {
        let profile = self.get(key);
        profile.map_or_else(Quality::default, |p| p.quality_up_to(most))
    }
    /// Of a picture whose size nobody chose: the screens between songs, and the
    /// test, which also measures this machine.
    pub fn quality_at_full_size(&self, key: &str, most: u32) -> Quality {
        let profile = self.get(key);
        profile.map_or_else(Quality::default, |p| p.quality_at(HEIGHTS[0], most))
    }
    /// Another firmware or device under a known key: its old answers are gone.
    pub fn meet(&mut self, key: &str, receiver: &str) {
        if let Some(profile) = self.devices.get_mut(key)
            && (profile.tested.as_ref()).is_some_and(|t| t.receiver != receiver)
        {
            profile.tested = None;
            profile.anyway = false;
        }
    }
    pub fn change(&mut self, key: &str, now: i64, change: impl FnOnce(&mut Profile)) {
        if !self.devices.contains_key(key) && self.devices.len() >= KEPT {
            let oldest = self.devices.iter().min_by_key(|(_, p)| p.used);
            let oldest = oldest.map(|(key, _)| key.clone()).expect("not empty");
            self.devices.remove(&oldest);
        }
        let profile = self.devices.entry(key.to_owned()).or_default();
        profile.used = now;
        change(profile);
    }

    /// For a report: no receiver is named.
    pub fn report(&self, key: &str, now: i64) -> serde_json::Value {
        let Some(profile) = self.get(key) else {
            return serde_json::Value::Null;
        };
        let test = profile.tested.as_ref().map(|t| {
            serde_json::json!({"days_ago": now.saturating_sub(t.at) / (24 * 3600),
                "counts": t.valid(now), "composited": t.composited,
                "size_change": t.size_change, "live": t.live, "file": t.file, "mp4": t.mp4})
        });
        let Quality {
            bit_rate,
            frame_rate,
            height,
        } = profile.quality();
        serde_json::json!({"tested": test, "anyway": profile.anyway, "bit_rate": bit_rate,
            "frame_rate": frame_rate, "height": height, "transitions": profile.transitions, "pure": profile.pure,
            "automatic_rates": [profile.bit_rate.is_none(), profile.frame_rate.is_none(), profile.height.is_none()]})
    }

    /// For the Host page: answers that still count, by receiver.
    pub fn snapshot(&self, now: i64) -> serde_json::Value {
        let rows = self.devices.iter().map(|(key, profile)| {
            let test = profile.test(now).map(|t| {
                serde_json::json!({"at": t.at, "composited": t.composited,
                    "size_change": t.size_change, "live": t.live, "file": t.file, "mp4": t.mp4})
            });
            let quality = profile.quality();
            let row = serde_json::json!({"tested": test, "bit_rate": quality.bit_rate,
                "frame_rate": quality.frame_rate, "height": quality.height, "refused": profile.refused(now), "anyway": profile.anyway,
                "automatic": {"bit_rate": profile.bit_rate.is_none(), "frame_rate": profile.frame_rate.is_none(), "height": profile.height.is_none()}});
            (key.clone(), row)
        });
        serde_json::Value::Object(rows.collect())
    }

    pub fn load(directory: &Path) -> Self {
        match Self::read(directory) {
            Ok(profiles) => profiles,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("[cast] unreadable receiver profiles; starting without them");
                }
                Self::default()
            }
        }
    }
    fn read(directory: &Path) -> io::Result<Self> {
        let path = directory.join(FILE);
        crate::native_host_storage::regular_sidecar(&path)?;
        let mut bytes = Vec::new();
        File::open(path)?.take(256 * 1024).read_to_end(&mut bytes)?;
        let profiles: Self = serde_json::from_slice(&bytes)?;
        let known = |p: &Profile| {
            let quality = p.quality();
            BIT_RATES.contains(&quality.bit_rate)
                && FRAME_RATES.contains(&quality.frame_rate)
                && HEIGHTS.contains(&quality.height)
        };
        if profiles.schema_version != 1
            || profiles.devices.len() > KEPT
            || !(profiles.devices.iter()).all(|(key, p)| super::valid_key(key) && known(p))
        {
            return Err(io::Error::other("Invalid receiver profiles"));
        }
        Ok(profiles)
    }
    pub fn save(&self, directory: &Path) -> io::Result<()> {
        let mut lasting = self.clone();
        lasting.devices.retain(|_, p| !p.transient);
        crate::native_host_storage::publish_sidecar(
            directory,
            &directory.join(FILE),
            &serde_json::to_vec(&lasting)?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    fn refused() -> Evidence {
        Evidence {
            composited: Some(false),
            live: Some(true),
            ..Evidence::default()
        }
    }

    #[test]
    fn an_answer_counts_until_it_ages_the_receiver_changes_or_someone_insists() {
        let mut profiles = Profiles::default();
        let day = 24 * 3600;
        profiles.change(KEY, 10 * day, |p| {
            p.tested = Some(Tested::new(&refused(), "tv/1".into(), 10 * day));
        });
        let refuses = |p: &Profiles, now| p.get(KEY).unwrap().refuses_composited(now);
        assert!(refuses(&profiles, 11 * day));
        assert!(!refuses(&profiles, 190 * day), "too old");
        assert!(!refuses(&profiles, 9 * day), "the clock was wrong");
        profiles.meet(KEY, "tv/1");
        assert!(refuses(&profiles, 11 * day));
        assert_eq!(profiles.report(KEY, 13 * day)["tested"]["days_ago"], 3);
        assert_eq!(profiles.report(KEY, 190 * day)["tested"]["counts"], false);
        assert!(profiles.report(OTHER, 0).is_null());
        profiles.change(KEY, 11 * day, |p| p.anyway = true);
        assert!(!refuses(&profiles, 11 * day));
        // New firmware: neither the answer nor the insistence survives.
        profiles.meet(KEY, "tv/2");
        assert_eq!(profiles.get(KEY).unwrap().test(11 * day), None);
        assert!(!profiles.get(KEY).unwrap().anyway);
        // Nobody could tell, or nobody asked: nothing is refused.
        profiles.change(KEY, 12 * day, |p| {
            p.tested = Some(Tested::new(&Evidence::default(), "tv/2".into(), 12 * day));
        });
        assert!(!refuses(&profiles, 12 * day));
    }

    #[test]
    fn lasting_receivers_survive_a_restart_and_a_damaged_file_is_no_obstacle() {
        let directory =
            std::env::temp_dir().join(format!("bilikara-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        assert_eq!(Profiles::load(&directory), Profiles::default());
        let mut profiles = Profiles::default();
        profiles.change(KEY, 5, |p| {
            p.bit_rate = Some(12_000);
            p.tested = Some(Tested::new(&refused(), "tv/1".into(), 5));
        });
        profiles.change(OTHER, 6, |p| p.transient = true);
        profiles.save(&directory).unwrap();
        let again = Profiles::load(&directory);
        assert_eq!(again.get(KEY), profiles.get(KEY));
        assert_eq!(again.quality(KEY).bit_rate, 12_000);
        assert_eq!(again.get(OTHER), None);
        for bad in [
            "{",
            r#"{"schema_version":2,"devices":{}}"#,
            r#"{"schema_version":1,"devices":{"x":{}}}"#,
            r#"{"schema_version":1,"devices":{"0123456789abcdef0123456789abcdef":{"bit_rate":9}}}"#,
            r#"{"schema_version":1,"devices":{"0123456789abcdef0123456789abcdef":{"height":9}}}"#,
        ] {
            std::fs::write(directory.join(FILE), bad).unwrap();
            assert_eq!(Profiles::load(&directory), Profiles::default(), "{bad}");
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn automatic_rates_follow_the_pictures_and_a_choice_stays() {
        let of = |bit_rate, frame_rate, most| {
            let profile = Profile {
                bit_rate,
                frame_rate,
                ..Profile::default()
            };
            let quality = profile.quality_up_to(most);
            (quality.bit_rate, quality.frame_rate)
        };
        assert_eq!(of(None, None, u32::MAX), (8_000, 30));
        assert_eq!(of(None, Some(60), u32::MAX), (12_000, 60));
        assert_eq!(of(None, Some(60), 30), (8_000, 30));
        assert_eq!(of(Some(20_000), Some(60), 30), (20_000, 30));
        assert_eq!(Profile::default().quality(), Quality::default());
        for (rate, height) in [30, 60].into_iter().flat_map(|r| HEIGHTS.map(|h| (r, h))) {
            assert!(BIT_RATES.contains(&usual_bit_rate(rate, height)));
        }
    }

    #[test]
    fn a_smaller_picture_is_a_choice_that_only_the_whole_picture_follows() {
        let mut profiles = Profiles::default();
        profiles.change(KEY, 5, |p| p.height = Some(720));
        let quality = profiles.quality(KEY);
        assert_eq!((quality.size(), quality.bit_rate), ((1280, 720), 4_000));
        let full = profiles.quality_at_full_size(KEY, u32::MAX);
        assert_eq!(full, Quality::default());
        profiles.change(KEY, 6, |p| p.bit_rate = Some(12_000));
        let quality = profiles.quality(KEY);
        assert_eq!((quality.size(), quality.bit_rate), ((1280, 720), 12_000));
        for height in HEIGHTS {
            let (width, lines) = Quality { height, ..quality }.size();
            assert!(lines == height && width % 2 == 0);
        }
    }

    #[test]
    fn a_measured_speed_counts_for_half_a_year() {
        let mut profiles = Profiles::default();
        assert_eq!(profiles.machine(0), None);
        profiles.measured(1_000, Some(2_300));
        assert_eq!(profiles.machine(1_000), Some(2_300));
        assert_eq!(profiles.machine(999), None, "the clock was wrong");
        assert_eq!(profiles.machine(1_000 + VALID_SECONDS), None);
        let text = serde_json::to_string(&profiles).unwrap();
        assert_eq!(serde_json::from_str::<Profiles>(&text).unwrap(), profiles);
        // Files of versions that did not keep it.
        let before = r#"{"schema_version":1,"devices":{}}"#;
        assert_eq!(
            serde_json::from_str::<Profiles>(before).unwrap(),
            Profiles::default()
        );
    }

    #[test]
    fn the_longest_unused_receiver_makes_room() {
        let mut profiles = Profiles::default();
        for index in 0..KEPT as i64 {
            profiles.change(&format!("{index:032x}"), 100 - index.min(50), |_| {});
        }
        profiles.change(KEY, 200, |_| {});
        assert_eq!(profiles.devices.len(), KEPT);
        assert!(profiles.get(KEY).is_some() && profiles.get(&format!("{:032x}", 0)).is_some());
        assert_eq!(profiles.get(&format!("{:032x}", 50)), None);
    }
}
