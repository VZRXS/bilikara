// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

pub const IDLE_MS: u64 = 60_000;

/// A cycle is the monotonic ordinal of an actual new performance, not a track switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timer {
    pub cycle: u64,
    pub generation: u64,
    pub deadline_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Idle,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Authoritative combined output state after rejecting stale status sequences.
    Observe {
        cycle: u64,
        generation: u64,
        output: Playback,
    },
    /// Caller samples all outputs again at the timer boundary.
    Tick { timer: Timer, output: Playback },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct IdleState {
    pub cycle: Option<u64>,
    pub generation: u64,
    pub fired: bool,
    pub timer: Option<Timer>,
    /// The one-shot deadline elapsed with unknown output. Do not arm a poll.
    /// Like the timer, this flag belongs only to the current process.
    pub awaiting_confirmation: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    pub state: IdleState,
    /// Check on both Tick and Observe. Commit this and the seal atomically.
    /// No transport request for an empty draft.
    pub fire: bool,
}

/// now_ms is monotonic within this process. Never restore an old process's timer.
pub fn transition(mut state: IdleState, signal: Signal, now_ms: u64) -> Transition {
    let mut fire = false;
    match signal {
        Signal::Observe {
            cycle,
            generation,
            output,
        } if state.cycle < Some(cycle) => {
            if output == Playback::Playing {
                state = IdleState {
                    cycle: Some(cycle),
                    generation,
                    ..IdleState::default()
                };
            }
        }
        Signal::Observe {
            cycle,
            generation,
            output,
        } if state.cycle == Some(cycle) && generation >= state.generation => {
            state.generation = generation;
            // Preserve the original deadline across generation changes and
            // transient gaps. Unknown alone never starts or confirms idle.
            if let Some(timer) = &mut state.timer {
                timer.generation = generation;
            }
            match output {
                Playback::Playing => {
                    state.timer = None;
                    state.awaiting_confirmation = false;
                }
                Playback::Idle if !state.fired && state.awaiting_confirmation => fire = true,
                Playback::Idle if !state.fired && state.timer.is_none() => {
                    state.timer = now_ms.checked_add(IDLE_MS).map(|deadline_ms| Timer {
                        cycle,
                        generation,
                        deadline_ms,
                    });
                }
                _ => {}
            }
        }
        Signal::Tick { timer, output }
            if state.timer == Some(timer)
                && state.cycle == Some(timer.cycle)
                && state.generation == timer.generation
                && !state.fired =>
        {
            if output == Playback::Playing {
                state.timer = None;
            } else if now_ms >= timer.deadline_ms {
                state.timer = None;
                state.awaiting_confirmation = output == Playback::Unknown;
                fire = output == Playback::Idle;
            }
        }
        _ => {}
    }
    if fire {
        state.fired = true;
        state.awaiting_confirmation = false;
    }
    Transition { state, fire }
}
