// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Immutable source facts and the LAN ear-monitor conversion policy.
//! No device, filesystem, clock or application state participates in this rule.

pub const PARAMETERS_VERSION: u32 = 1;
pub const EXCLUDED_CODECS: &[&str] = &["ac3", "eac3"];
pub const ALWAYS_TRANSCODE: &[&str] = &["flac"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub codec: Option<String>,
    pub rate: Option<u32>,
    pub channels: Option<u32>,
    /// MPEG-4 Audio Object Type, not libav's profile numbering.
    pub aac_object_type: Option<u32>,
}

pub fn needs_transcode(facts: &Facts) -> bool {
    let codec = facts.codec.as_deref().unwrap_or("");
    if EXCLUDED_CODECS.contains(&codec) {
        return false;
    }
    ALWAYS_TRANSCODE.contains(&codec)
        || facts.rate.is_some_and(|rate| rate > 48_000)
        || facts.channels.is_some_and(|channels| channels > 2)
        || (codec == "aac" && facts.aac_object_type != Some(2))
}

/// Read the bounded AAC configuration already extracted by the native MP4
/// reader. Explicit and backward-compatible SBR/PS must not masquerade as LC.
pub fn aac_facts(config: &[u8]) -> Option<Facts> {
    struct Bits<'a>(&'a [u8], usize);
    impl Bits<'_> {
        fn get(&mut self, count: usize) -> Option<u32> {
            let mut value = 0;
            for _ in 0..count {
                value = (value << 1) | ((self.0.get(self.1 / 8)? >> (7 - self.1 % 8)) & 1) as u32;
                self.1 += 1;
            }
            Some(value)
        }
        fn object(&mut self) -> Option<u32> {
            match self.get(5)? {
                31 => Some(32 + self.get(6)?),
                value => Some(value),
            }
        }
        fn rate(&mut self) -> Option<u32> {
            const RATES: &[u32] = &[
                96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000,
                7350,
            ];
            match self.get(4)? {
                15 => self.get(24),
                index => RATES.get(index as usize).copied(),
            }
        }
    }
    let mut bits = Bits(config, 0);
    let mut object = bits.object()?;
    let mut rate = bits.rate()?;
    let channels = match bits.get(4)? {
        code @ 1..=6 => Some(code),
        7 => Some(8),
        _ => None,
    };
    if matches!(object, 5 | 29) {
        rate = bits.rate()?;
    } else {
        // A sync extension follows GASpecificConfig (at least three bits).
        for offset in bits.1 + 3..config.len().saturating_mul(8).min(512) {
            let mut extension = Bits(config, offset);
            if extension.get(11) == Some(0x2b7)
                && extension.object() == Some(5)
                && extension.get(1) == Some(1)
            {
                object = 5;
                rate = extension.rate()?;
                break;
            }
        }
    }
    Some(Facts {
        codec: Some("aac".into()),
        rate: Some(rate),
        channels,
        aac_object_type: Some(object),
    })
}

/// ASC channel configuration zero delegates the layout to a Program Config
/// Element. Preserve the stream probe's layout instead of losing multichannel
/// admission when filling the AAC object type from the container configuration.
pub fn with_aac_config(observed: Facts, config: &[u8]) -> Facts {
    let Some(mut aac) = aac_facts(config) else {
        return observed;
    };
    aac.channels = aac.channels.max(observed.channels);
    aac.rate = aac.rate.max(observed.rate);
    aac
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_conversion_table() {
        for codec in [
            None,
            Some("aac"),
            Some("flac"),
            Some("opus"),
            Some("ac3"),
            Some("eac3"),
        ] {
            for rate in [None, Some(44100), Some(48000), Some(96000)] {
                for channels in [None, Some(1), Some(2), Some(6)] {
                    for profile in [None, Some(2), Some(5), Some(29)] {
                        let facts = Facts {
                            codec: codec.map(str::to_owned),
                            rate,
                            channels,
                            aac_object_type: profile,
                        };
                        let expected = match codec {
                            Some("ac3" | "eac3") => false,
                            Some("flac") => true,
                            _ => {
                                rate == Some(96000)
                                    || channels == Some(6)
                                    || (codec == Some("aac") && profile != Some(2))
                            }
                        };
                        assert_eq!(needs_transcode(&facts), expected, "{facts:?}");
                    }
                }
            }
        }
    }
    #[test]
    fn aac_program_config_keeps_probed_multichannel_and_sbr_rate() {
        let observed = Facts {
            codec: Some("aac".into()),
            rate: Some(96000),
            channels: Some(6),
            aac_object_type: None,
        };
        let merged = with_aac_config(observed, &[0x11, 0x80]); // LC, 48k, layout via PCE
        assert_eq!(merged.channels, Some(6));
        assert_eq!(merged.rate, Some(96000));
        assert_eq!(merged.aac_object_type, Some(2));
        assert!(needs_transcode(&merged));
    }
    #[test]
    fn aac_configuration_distinguishes_lc_and_sbr() {
        let lc = aac_facts(&[0x11, 0x90]).unwrap();
        assert_eq!(
            (lc.rate, lc.channels, lc.aac_object_type),
            (Some(48000), Some(2), Some(2))
        );
        assert!(!needs_transcode(&lc));
        let he = aac_facts(&[0x2b, 0x92, 0x08, 0x00]).unwrap();
        assert_eq!(he.aac_object_type, Some(5));
        assert!(needs_transcode(&he));
        assert!(aac_facts(&[]).is_none());
    }
}
