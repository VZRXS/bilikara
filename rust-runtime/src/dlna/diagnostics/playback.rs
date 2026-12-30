// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Session-relative facts only. No receiver strings or client-supplied annotations.
use super::evidence::TimedPoll;
use super::*;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EnteredBy {
    #[default]
    Initial,
    AutoAdvance,
    ManualNext,
    ManualSelect,
    Restart,
    AutoFallback,
    Reconnect,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EndedBy {
    NaturalEof,
    Manual,
    Interrupted,
    Error,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HandbackSource {
    Receiver,
    Estimate,
    Host,
}

/// How a song made way for the next one: fixed names only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SongSwitch {
    pub path: &'static str,
    pub reason: Option<&'static str>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub(super) struct PlaybackTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    handback_source: Option<HandbackSource>,
    #[serde(flatten)]
    pub unfinished: super::evidence::Unfinished,
    pub entered_by: EnteredBy,
    pub ended_by: Option<EndedBy>,
    pub playback_generation: Option<u64>,
    pub prefetch_hit: bool,
    pub preparation_ms: Option<u64>,
    pub last_polls: VecDeque<TimedPoll>,
    end_attempts: VecDeque<Decision>,
    eof_gap: Option<EofGap>,
    song_switch: Option<SongSwitch>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct EndAttempt {
    pub poll: TransportPoll,
    pub playback_generation: u64,
    pub effective_position_s: Option<f64>,
    pub effective_duration_s: f64,
    pub poll_interval_ms: u64,
    pub delivery_started: bool,
    pub delivery_complete: bool,
    pub frozen_samples: u32,
}

#[derive(Clone, Debug, Serialize)]
struct Decision {
    at_ms: u64,
    attempt: u64,
    #[serde(flatten)]
    input: EndAttempt,
    accepted: bool,
    rejection: Option<EndCheck>,
    grace: Vec<EndGrace>,
}

#[derive(Clone, Serialize)]
pub(super) struct ProblemMark {
    at_ms: u64,
    output: u64,
    playback_generation: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
struct GapSample {
    since_eof_ms: u64,
    state: Option<Transport>,
}

#[derive(Debug, Default, Serialize)]
struct GapWindow {
    states: VecDeque<GapSample>,
    dropped_states: u64,
    stop_ms: Option<u64>,
    set_uri_ms: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct EofGap {
    start: Instant,
    pub cancel: CancellationToken,
    window: Arc<Mutex<GapWindow>>,
}

impl Serialize for EofGap {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .serialize(serializer)
    }
}

impl EofGap {
    pub(crate) fn capture(&self, state: Option<TransportState>) {
        let mut w = self.window.lock().unwrap_or_else(|p| p.into_inner());
        if self.cancel.is_cancelled() {
            return;
        }
        if w.states.len() == 16 {
            w.states.pop_front();
            w.dropped_states += 1;
        }
        w.states.push_back(GapSample {
            since_eof_ms: ms(self.start.elapsed()),
            state: state.map(Transport::from),
        });
    }

    pub(super) fn stop(&self) {
        self.cancel.cancel();
        self.window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stop_ms
            .get_or_insert(ms(self.start.elapsed()));
    }

    pub(super) fn set_uri(&self) {
        self.window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_uri_ms
            .get_or_insert(ms(self.start.elapsed()));
    }
}

impl SessionTrace {
    pub(crate) fn handback_source(&self, output: u64, source: HandbackSource) {
        if let Some(o) = self.lock().outputs.iter_mut().find(|o| o.id == output) {
            o.playback.handback_source = Some(source);
        }
    }

    pub(crate) fn mark_problem(&self) -> Option<u64> {
        let mut s = self.lock();
        let o = s.outputs.back()?;
        let output = o.id;
        let mark = ProblemMark {
            at_ms: ms(self.elapsed()),
            output,
            playback_generation: o.playback.playback_generation,
        };
        let marks = &mut s.evidence.problem_marks;
        if marks.len() == 32 {
            marks.pop_front();
        }
        marks.push_back(mark);
        Some(output)
    }

    pub(crate) fn entered(&self, output: u64, generation: u64, cause: EnteredBy) {
        if let Some(o) = self.lock().outputs.iter_mut().find(|o| o.id == output) {
            o.playback.entered_by = cause;
            o.playback.playback_generation = Some(generation);
        }
    }

    pub(crate) fn prepared(&self, output: u64, hit: bool) {
        if let Some(o) = self.lock().outputs.iter_mut().find(|o| o.id == output) {
            o.playback.prefetch_hit = hit;
            o.playback.preparation_ms = Some(ms(self.elapsed()).saturating_sub(o.started_ms));
        }
    }

    pub(crate) fn failed_start(&self, generation: u64, cancelled: bool) {
        if let Some(o) = self.lock().outputs.back_mut()
            && o.playback.playback_generation == Some(generation)
            && !matches!(
                o.playback.ended_by,
                Some(EndedBy::NaturalEof | EndedBy::Manual)
            )
        {
            o.playback.ended_by = Some(if cancelled {
                EndedBy::Interrupted
            } else {
                EndedBy::Error
            });
            o.ended_ms.get_or_insert(ms(self.elapsed()));
        }
    }

    pub(crate) fn ended(&self, output: u64, cause: EndedBy) {
        if let Some(o) = self.lock().outputs.iter_mut().find(|o| o.id == output) {
            o.playback.ended_by = Some(cause);
        }
    }

    pub(crate) fn end_attempt(&self, input: EndAttempt, result: Result<Vec<EndGrace>, EndCheck>) {
        // Samples of a receiver that plays or waits in the window are still
        // gathering evidence.
        // Keep the legacy rejection summary for actual terminal decisions.
        if !matches!(input.poll.state, Some("playing" | "transitioning"))
            || !matches!(
                result,
                Err(EndCheck::FreezePending | EndCheck::DeliveryIncomplete)
            )
        {
            self.song_end_check(input.playback_generation, result.clone());
        }
        let mut s = self.lock();
        let Some(o) = s.outputs.iter_mut().find(|o| o.id == input.poll.output) else {
            return;
        };
        let attempts = &mut o.playback.end_attempts;
        let attempt = attempts.back().map_or(1, |d| d.attempt.saturating_add(1));
        if attempts.len() == 32 {
            attempts.pop_front();
        }
        attempts.push_back(Decision {
            at_ms: ms(self.elapsed()),
            attempt,
            input,
            accepted: result.is_ok(),
            rejection: result.as_ref().err().copied(),
            grace: result.unwrap_or_default(),
        });
    }

    pub(crate) fn song_switch(&self, output: u64, result: SongSwitch) {
        if let Some(o) = self.lock().outputs.iter_mut().find(|o| o.id == output) {
            o.playback.song_switch = Some(result);
        }
    }

    pub(crate) fn begin_gap(
        &self,
        output: u64,
        state: TransportState,
        cancel: CancellationToken,
    ) -> EofGap {
        let gap = EofGap {
            start: Instant::now(),
            cancel,
            window: Default::default(),
        };
        gap.capture(Some(state));
        if let Some(o) = self.lock().outputs.iter_mut().find(|o| o.id == output) {
            o.playback.eof_gap = Some(gap.clone());
        }
        gap
    }

    pub(super) fn previous_gap(s: &State, output: u64) -> Option<EofGap> {
        s.outputs
            .iter()
            .rev()
            .find(|o| o.id < output)?
            .playback
            .eof_gap
            .clone()
    }
}
