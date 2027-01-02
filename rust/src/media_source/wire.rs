// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Additive wire representation kept separate from pure source identity policy.
use super::MediaSource;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(tag = "provider", deny_unknown_fields)]
enum SourceWire {
    #[serde(rename = "bilibili")]
    Bilibili,
    #[serde(rename = "youtube")]
    YouTube { video_id: String },
    #[serde(rename = "local")]
    Local { device_id: String, file_id: String },
}

impl Serialize for MediaSource {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::Bilibili => SourceWire::Bilibili,
            Self::YouTube { video_id } => SourceWire::YouTube {
                video_id: video_id.clone(),
            },
            Self::Local { device_id, file_id } => {
                if !self.is_valid() {
                    return Err(serde::ser::Error::custom("invalid local identity"));
                }
                SourceWire::Local {
                    device_id: device_id.clone(),
                    file_id: file_id.clone(),
                }
            }
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MediaSource {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match SourceWire::deserialize(deserializer)? {
            SourceWire::Bilibili => Self::Bilibili,
            SourceWire::YouTube { video_id } => Self::YouTube { video_id },
            SourceWire::Local { device_id, file_id } => {
                let source = Self::Local { device_id, file_id };
                if !source.is_valid() {
                    return Err(serde::de::Error::custom("invalid local identity"));
                }
                source
            }
        })
    }
}
