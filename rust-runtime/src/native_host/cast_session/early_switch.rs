// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.
//! The Host projects the active wait, never a second player or timer.
use super::*;
use crate::dlna::diagnostics::SongSwitch;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SongGap {
    pub state: &'static str,
    pub remaining_seconds: u64,
    pub next_item_id: String,
}

/// The output and the song that a gap belongs to: operation, output
/// generation and playback generation. A gap of any other is over.
pub(crate) type GapOwner = (u64, u64, u64);

#[derive(Default)]
pub(crate) struct EarlySwitch {
    /// Counts changes of the selected receiver's switch.
    pub revision: u64,
    pub gap: Option<(GapOwner, SongGap)>,
    /// The song that is over but still the current one, also while the user
    /// holds its gap with a pause.
    pub over: Option<GapOwner>,
    /// The song that already had its one automatic Pause.
    pub attempted: Option<u64>,
    /// Results of this run, for one receiver at a time.
    device: Option<String>,
    last: Option<SongSwitch>,
    fallbacks: u32,
}

impl EarlySwitch {
    /// Results never outlive a change to another receiver.
    pub fn select(&mut self, device: &str) {
        if self.device.as_deref() != Some(device) {
            self.device = Some(device.to_owned());
            self.last = None;
            self.fallbacks = 0;
        }
    }

    pub fn forget(&mut self, device: &str) {
        if self.device.as_deref() == Some(device) {
            self.device = None;
            self.last = None;
            self.fallbacks = 0;
        }
    }

    pub fn record(&mut self, device: &str, result: SongSwitch) {
        self.select(device);
        match result.path {
            "early_direct" | "early_pause" => self.fallbacks = 0,
            // Only what the receiver itself cannot provide. A missed window
            // or a missing next song says nothing about it.
            "fallback_natural"
                if matches!(
                    result.reason,
                    Some("position_untrusted" | "duration_unavailable" | "duration_mismatch")
                ) =>
            {
                self.fallbacks = self.fallbacks.saturating_add(1);
            }
            _ => {}
        }
        self.last = Some(result);
    }

    fn result(&self, device: &str) -> (Option<SongSwitch>, u32) {
        if self.device.as_deref() == Some(device) {
            (self.last, self.fallbacks)
        } else {
            (None, 0)
        }
    }
}

impl State {
    pub(super) fn early_enabled(&self) -> bool {
        self.selected
            .as_deref()
            .is_some_and(|key| self.early_settings.enabled(key))
    }

    pub(super) fn record_switch(&mut self, result: SongSwitch) {
        if self.early_enabled()
            && let Some(key) = &self.selected
        {
            self.early.record(key, result);
        }
    }

    /// Another track of its file has nothing left to play.
    pub(crate) fn song_over(&self) -> bool {
        self.early.over == Some((self.operation, self.generation, self.playback_generation))
    }

    /// Another track of the current song has a playback generation of its own.
    /// That the song is over, or that the App left the screen during it, stays
    /// true.
    pub(crate) fn follow_track(&mut self, generation: u64) {
        let before = std::mem::replace(&mut self.playback_generation, generation);
        if let Some((_, _, song)) = &mut self.early.over
            && *song == before
        {
            *song = generation;
        }
        if self.left_screen == Some(before) {
            self.left_screen = Some(generation);
        }
    }

    pub(crate) fn song_gap(&self) -> Option<&SongGap> {
        let (owner, gap) = self.early.gap.as_ref()?;
        (*owner == (self.operation, self.generation, self.playback_generation)
            && self.connected
            && self.output_enabled
            && self.owns_playback
            && !self.paused
            && !self.room_held()
            && self.phase == Phase::Active)
            .then_some(gap)
    }

    /// `composed`: the picture that carries the songs in one stream of ours,
    /// which has no end between two songs to avoid.
    pub(super) fn early_row(
        &self,
        key: &str,
        composed: Option<Picture>,
    ) -> serde_json::Map<String, Value> {
        let (last, fallbacks) = self.early.result(key);
        serde_json::Map::from_iter([
            (
                "early_switch_enabled".into(),
                json!(self.early_settings.enabled(key)),
            ),
            ("early_switch_applicable".into(), json!(composed.is_none())),
            ("early_switch_reason".into(), json!(composed)),
            ("early_switch_last".into(), json!(last)),
            ("early_switch_fallbacks".into(), json!(fallbacks)),
        ])
    }
}

/// A cast that waits for its next song, for projections outside the session.
#[cfg(test)]
pub(crate) fn test_gap(app: &mut crate::app_state::AppState) {
    let cast = &mut app.native().cast;
    cast.connected = true;
    cast.output_enabled = true;
    cast.owns_playback = true;
    cast.phase = Phase::Active;
    let owner = (cast.operation, cast.generation, cast.playback_generation);
    let gap = SongGap {
        state: "waiting",
        remaining_seconds: 4,
        next_item_id: "next".into(),
    };
    cast.early.gap = Some((owner, gap));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_receiver_fallbacks_count() {
        let mut state = EarlySwitch::default();
        for (path, reason, count) in [
            ("fallback_natural", "position_untrusted", 1),
            ("natural_end", "no_next", 1),
            ("fallback_natural", "window_missed", 1),
            ("fallback_natural", "duration_mismatch", 2),
            ("fallback_natural", "duration_unavailable", 3),
            ("early_direct", "pause_timeout", 0),
        ] {
            let result = SongSwitch {
                path,
                reason: Some(reason),
            };
            state.record("tv", result);
            assert_eq!(state.result("tv"), (Some(result), count));
        }
    }

    #[test]
    fn results_belong_to_one_receiver() {
        let result = SongSwitch {
            path: "fallback_natural",
            reason: Some("position_untrusted"),
        };
        let mut state = EarlySwitch::default();
        state.record("tv", result);
        assert_eq!(state.result("box"), (None, 0));
        state.forget("box");
        state.select("tv");
        assert_eq!(state.result("tv"), (Some(result), 1));
        state.select("box");
        assert_eq!(state.result("tv"), (None, 0));
        state.record("box", result);
        state.forget("box");
        assert_eq!(state.result("box"), (None, 0));
    }

    #[test]
    fn another_track_is_still_the_same_song() {
        let mut state = State {
            operation: 1,
            generation: 2,
            playback_generation: 3,
            left_screen: Some(3),
            ..Default::default()
        };
        state.early.over = Some((1, 2, 3));
        state.follow_track(4);
        assert_eq!(state.playback_generation, 4);
        assert!(state.song_over());
        assert_eq!(state.left_screen, Some(4));
        // What belongs to an earlier song stays there.
        state.early.over = Some((1, 2, 2));
        state.left_screen = Some(2);
        state.follow_track(5);
        assert!(!state.song_over());
        assert_eq!(state.left_screen, Some(2));
    }

    #[test]
    fn a_gap_ends_with_its_output_song_and_right_to_play() {
        let gap = SongGap {
            state: "waiting",
            remaining_seconds: 3,
            next_item_id: "next".into(),
        };
        let state = || State {
            operation: 1,
            generation: 2,
            playback_generation: 3,
            connected: true,
            output_enabled: true,
            owns_playback: true,
            phase: Phase::Active,
            early: EarlySwitch {
                gap: Some(((1, 2, 3), gap.clone())),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(state().song_gap(), Some(&gap));
        let over: [fn(&mut State); 8] = [
            |s| s.operation += 1,
            |s| s.generation += 1,
            |s| s.playback_generation += 1,
            |s| s.connected = false,
            |s| s.output_enabled = false,
            |s| s.owns_playback = false,
            |s| s.paused = true,
            |s| s.phase = Phase::Idle,
        ];
        for change in over {
            let mut state = state();
            change(&mut state);
            assert_eq!(state.song_gap(), None);
        }
    }
}
