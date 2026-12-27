// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::Transport;
use crate::dlna::dlna_policy::TransportState;
use serde::{Serialize, Serializer};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Instant,
};
use url::Url;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum UriMatch {
    Equal,
    Different,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum HostKind {
    SameHost,
    OtherHost,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum PathKind {
    CastTs,
    CastMp4,
    Other,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct UriCheck {
    result: UriMatch,
    host_kind: Option<HostKind>,
    path_kind: Option<PathKind>,
}

impl UriCheck {
    pub(crate) fn compare(expected: &str, reported: Option<&str>) -> Self {
        let unavailable = Self {
            result: UriMatch::Unavailable,
            host_kind: None,
            path_kind: None,
        };
        let Some(raw) = reported else {
            return unavailable;
        };
        let (Ok(actual), Ok(sent)) = (Url::parse(raw), Url::parse(expected)) else {
            return unavailable;
        };
        let mut parts = actual.path().split('/');
        let path_kind = match (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            (Some(""), Some("cast"), Some(token), Some(file), None)
                if !token.is_empty() && file.ends_with(".ts") =>
            {
                PathKind::CastTs
            }
            (Some(""), Some("cast"), Some(token), Some(file), None)
                if !token.is_empty() && file.ends_with(".mp4") =>
            {
                PathKind::CastMp4
            }
            _ => PathKind::Other,
        };
        Self {
            result: if raw == expected {
                UriMatch::Equal
            } else {
                UriMatch::Different
            },
            host_kind: actual.host().map(|host| {
                if Some(host) == sent.host() {
                    HostKind::SameHost
                } else {
                    HostKind::OtherHost
                }
            }),
            path_kind: Some(path_kind),
        }
    }
}

#[derive(Debug, Serialize)]
struct Sample {
    since_stop_ms: u64,
    state: Option<Transport>,
}

#[derive(Debug, Default, Serialize)]
struct Window {
    #[serde(skip)]
    stop: Option<Instant>,
    #[serde(skip)]
    gap: Option<super::EofGap>,
    states: VecDeque<Sample>,
    dropped_states: u64,
    first_get_since_stop_ms: Option<u64>,
    starting_alias: Option<Sample>,
    uri_check: Option<UriCheck>,
}

// Shared only by this output's SOAP observer and generation-bound HTTP receipt.
#[derive(Clone, Debug, Default)]
pub(crate) struct TransitionTrace(Arc<Mutex<Window>>);

impl Serialize for TransitionTrace {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .serialize(serializer)
    }
}

impl TransitionTrace {
    pub(super) fn after_gap(gap: Option<super::EofGap>) -> Self {
        Self(Arc::new(Mutex::new(Window {
            gap,
            ..Default::default()
        })))
    }
    pub(crate) fn start(&self) {
        let mut w = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(gap) = &w.gap {
            gap.stop();
        }
        w.stop.get_or_insert_with(Instant::now);
    }
    pub(crate) fn set_uri(&self) {
        if let Some(gap) = self.0.lock().unwrap_or_else(|e| e.into_inner()).gap.take() {
            gap.set_uri();
        }
    }
    pub(crate) fn capture(&self, state: Option<TransportState>) {
        let mut w = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stop) = w.stop else { return };
        if w.first_get_since_stop_ms.is_some() {
            return;
        }
        if w.states.len() == 64 {
            w.states.pop_front();
            w.dropped_states += 1;
        }
        w.states.push_back(Sample {
            since_stop_ms: super::ms(stop.elapsed()),
            state: state.map(Transport::from),
        });
    }
    pub(crate) fn first_get(&self) {
        let mut w = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stop) = w.stop {
            w.first_get_since_stop_ms
                .get_or_insert_with(|| super::ms(stop.elapsed()));
        }
    }
    pub(crate) fn awaiting_get(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .first_get_since_stop_ms
            .is_none()
    }
    // This paired read happens after the first GET. It must not reopen
    // the pre-delivery sample window or change its cutoff.
    pub(crate) fn starting_alias(&self, at: Instant, state: Option<TransportState>) {
        let mut w = self.0.lock().unwrap_or_else(|e| e.into_inner());
        w.starting_alias = w.stop.map(|stop| Sample {
            since_stop_ms: super::ms(at.saturating_duration_since(stop)),
            state: state.map(Transport::from),
        });
    }

    pub(crate) fn readback(&self, facts: UriCheck) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).uri_check = Some(facts);
    }
}

impl From<TransportState> for Transport {
    fn from(state: TransportState) -> Self {
        match state {
            TransportState::Stopped => Self::Stopped,
            TransportState::Playing => Self::Playing,
            TransportState::Transitioning => Self::Transitioning,
            TransportState::Paused => Self::PausedPlayback,
            TransportState::NoMedia => Self::NoMediaPresent,
            TransportState::Unknown => Self::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn transition_keeps_latest_64_until_first_get_and_freezes_deadline() {
        let trace = TransitionTrace::default();
        trace.start();
        for _ in 0..64 {
            trace.capture(Some(TransportState::Playing));
        }
        trace.capture(None);
        trace.capture(Some(TransportState::Stopped));
        trace.first_get();
        let saved = serde_json::to_value(&trace).unwrap();
        let states = saved["states"].as_array().unwrap();
        assert_eq!(states.len(), 64);
        assert_eq!(saved["dropped_states"], 2);
        assert_eq!(states[61]["state"], "playing");
        assert_eq!(states[62]["state"], serde_json::Value::Null);
        assert_eq!(states[63]["state"], "stopped");
        let cutoff = saved["first_get_since_stop_ms"].as_u64().unwrap();
        assert!(
            states
                .iter()
                .all(|s| s["since_stop_ms"].as_u64().unwrap() <= cutoff)
        );
        trace.capture(Some(TransportState::Transitioning));
        trace.first_get();
        assert_eq!(saved, serde_json::to_value(&trace).unwrap());
    }

    #[test]
    fn uri_comparison_only_exports_closed_categories() {
        let expected = "http://room.lan:8000/cast/secret/song.ts?auth=private";
        let facts = |raw| serde_json::to_value(UriCheck::compare(expected, raw)).unwrap();
        assert_eq!(
            facts(Some(expected)),
            json!({"result":"equal","host_kind":"same_host","path_kind":"cast_ts"})
        );
        assert_eq!(
            facts(Some(
                "http://room.lan:8000/cast/secret/song.ts?auth=changed"
            )),
            json!({"result":"different","host_kind":"same_host","path_kind":"cast_ts"})
        );
        assert_eq!(
            facts(Some(
                "http://user:password@other.lan/cast/key/artist.mp4?q=title"
            )),
            json!({"result":"different","host_kind":"other_host","path_kind":"cast_mp4"})
        );
        assert_eq!(
            facts(Some("file:///private/artist-song.mp4")),
            json!({"result":"different","host_kind":null,"path_kind":"other"})
        );
        for raw in [None, Some(""), Some("NOT_IMPLEMENTED"), Some("secret text")] {
            assert_eq!(
                facts(raw),
                json!({"result":"unavailable","host_kind":null,"path_kind":null})
            );
        }
    }
}
