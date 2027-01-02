// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! A local video that only the Host can play. The receiver gets nothing of it:
//! the output stands aside with its connection, the Host plays the song, and
//! the output goes on with the first song after it that a receiver can take.
use super::*;

/// Whether a composited cast has to end for the current song. Its stream runs
/// ahead: if the song before ended by itself, the receiver first shows the rest
/// of it. A song that somebody chose waits for nothing. Without a show one is
/// about to begin; `before` is the song that the receiver showed last.
pub(super) fn ends_show(
    id: u64,
    shared: Option<&show::Shared>,
    before: Option<&(String, String)>,
) -> Result<bool, ApiError> {
    with_app(|app| {
        let s = &app.native().cast;
        if s.operation != id || !s.output_enabled || s.handoff.blocked() {
            return Ok(false);
        }
        let input = app.current_program()?;
        let Some(item) = (input.current_item.as_ref()).filter(|item| media::host_only(app, item))
        else {
            return Ok(false);
        };
        let (on, program) = (shared.map(|s| s.on()), input.program_epoch);
        if let (Some(shared), Some(on)) = (shared, &on)
            && on.program == program
            && !shared.passed(program)
        {
            return Ok(false);
        }
        let before = on.as_ref().map(|on| &on.song).or(before);
        if before.is_some_and(|(id, inc)| *id != item.id || *inc != item.item_incarnation_id) {
            // Somebody chose it out of another song. Neither the place nor the
            // pause of that one goes with it.
            let s = &mut app.native().cast;
            (s.position, s.paused, s.held_show) = (0.0, false, None);
        }
        Ok(true)
    })
}

/// Turns the output on again once the Host is past the song it stood aside
/// for. Whoever switches it off or on meanwhile has decided instead.
pub(super) fn take_up(id: u64) -> Result<bool, ApiError> {
    with_app(|app| {
        let Some(aside) = app.native().cast.aside.clone() else {
            return Ok(false);
        };
        let input = app.current_program()?;
        let stays = input.current_item.as_ref().is_some_and(|item| {
            if item.cache_status == "ready" {
                media::host_only(app, item)
            } else {
                item.item_incarnation_id == aside
            }
        });
        let native = app.native();
        let s = &mut native.cast;
        if stays
            || native.local_output.controller.owns_playback
            || s.operation != id
            || s.cancel.is_cancelled()
            || s.output_enabled
            || !s.connected
            || s.phase != Phase::Active
            || s.control.is_some()
            || s.control_busy
            || s.reconnect.is_some()
            || s.handoff.blocked()
            || s.self_test.running
            || s.self_test_handoff_active
            || s.pipeline_running
        {
            return Ok(false);
        }
        s.aside = None;
        s.output_failure = None;
        s.error_code = None;
        s.output_enabled = true;
        s.control_busy = true;
        native.revision += 1;
        Ok(true)
    })
}
