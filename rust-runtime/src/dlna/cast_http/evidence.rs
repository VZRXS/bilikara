// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Project only numbers and fixed protocol vocabulary. A trace may retain this
//! handle after listener shutdown without keeping sockets or media leases alive.
use super::Reason;
use serde::{Serialize, Serializer};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Default)]
pub(crate) struct HttpEvidence(Arc<Mutex<Records>>);

impl Serialize for HttpEvidence {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // JSON formatting must not hold the mutex shared with active writers.
        let snapshot = self.lock().clone();
        snapshot.serialize(serializer)
    }
}

#[derive(Clone, Default, Serialize)]
struct Records {
    #[serde(skip)]
    active: BTreeMap<u64, Active>,
    connections: VecDeque<ConnectionEnd>,
    dropped_connections: u64,
    lag_jumps: u64,
    expired_jumps: u64,
    jumps: VecDeque<Jump>,
    dropped_jumps: u64,
    delivery_timeline: VecDeque<Delivery>,
    dropped_delivery_samples: u64,
}

#[derive(Clone)]
struct Active {
    started: Duration,
    range: Option<RequestedRange>,
    admitted_get: bool,
}

#[derive(Clone, Copy, Serialize)]
struct RequestedRange {
    start: Option<u64>,
    end: Option<u64>,
    suffix_length: Option<u64>,
}

fn requested_range(value: &str) -> Option<RequestedRange> {
    let (unit, span) = value.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (start, end) = span.trim().split_once('-')?;
    if start.is_empty() {
        return Some(RequestedRange {
            start: None,
            end: None,
            suffix_length: Some(super::protocol::unsigned(end)?),
        });
    }
    Some(RequestedRange {
        start: Some(super::protocol::unsigned(start)?),
        end: if end.is_empty() {
            None
        } else {
            Some(super::protocol::unsigned(end)?)
        },
        suffix_length: None,
    })
}

#[derive(Clone, Serialize)]
struct ConnectionEnd {
    connection_id: u64,
    generation: Option<u64>,
    at_ms: u64,
    duration_ms: u64,
    end_reason: &'static str,
    bytes_written: u64,
    range: Option<RequestedRange>,
    concurrent_gets: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum JumpReason {
    Lag,
    Expired,
}

#[derive(Clone, Serialize)]
struct Jump {
    connection_id: u64,
    at_ms: u64,
    reason: JumpReason,
    lag_ms: u64,
}

#[derive(Clone, Serialize)]
struct Delivery {
    at_ms: u64,
    bytes_written: u64,
}

fn push<T>(tail: &mut VecDeque<T>, value: T) -> u64 {
    let dropped = tail.len() == 512;
    if dropped {
        tail.pop_front();
    }
    tail.push_back(value);
    u64::from(dropped)
}

impl HttpEvidence {
    pub(crate) fn detached(&self) -> Self {
        Self(Arc::new(Mutex::new(self.lock().clone())))
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Records> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn accepted(&self, id: u64, started: Duration) {
        self.lock().active.insert(
            id,
            Active {
                started,
                range: None,
                admitted_get: false,
            },
        );
    }
    pub(super) fn range(&self, id: u64, value: &str) {
        if let Some(c) = self.lock().active.get_mut(&id) {
            c.range = requested_range(value);
        }
    }
    pub(super) fn admitted(&self, id: u64) {
        if let Some(c) = self.lock().active.get_mut(&id) {
            c.admitted_get = true;
        }
    }
    pub(super) fn ended(&self, event: &super::HttpStageResult, reason: Reason) {
        let mut r = self.lock();
        let concurrent_gets = r.active.values().filter(|c| c.admitted_get).count();
        let Some(c) = r.active.remove(&event.connection_id) else {
            return;
        };
        let end = ConnectionEnd {
            connection_id: event.connection_id,
            generation: event.generation,
            at_ms: event.elapsed.as_millis() as u64,
            duration_ms: event.elapsed.saturating_sub(c.started).as_millis() as u64,
            end_reason: match reason {
                Reason::Cancelled => "server_stopped",
                Reason::IncompleteHeader => "peer_closed",
                _ => reason.as_str(),
            },
            bytes_written: event.bytes_written,
            range: c.range,
            concurrent_gets,
        };
        r.dropped_connections += push(&mut r.connections, end);
    }
    pub(super) fn jump(&self, connection_id: u64, at: Duration, reason: JumpReason, lag_ms: u64) {
        let mut r = self.lock();
        match reason {
            JumpReason::Lag => r.lag_jumps += 1,
            JumpReason::Expired => r.expired_jumps += 1,
        }
        r.dropped_jumps += push(
            &mut r.jumps,
            Jump {
                connection_id,
                at_ms: at.as_millis() as u64,
                reason,
                lag_ms,
            },
        );
    }
    pub(super) fn sample(&self, from: u64, through: u64, bytes_written: u64) {
        let mut r = self.lock();
        let first = from.max(through.saturating_sub(511));
        r.dropped_delivery_samples += first - from;
        for period in first..=through {
            r.dropped_delivery_samples += push(
                &mut r.delivery_timeline,
                Delivery {
                    at_ms: period * 10_000,
                    bytes_written,
                },
            );
        }
    }
}
