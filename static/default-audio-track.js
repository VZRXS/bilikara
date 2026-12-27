// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(() => {
  "use strict";
  const select = document.getElementById("default-audio-track");
  let saving = false;

  function sync(settings) {
    if (saving) return;
    select.disabled = !settings?.default_audio_track;
    select.value = settings?.default_audio_track || "default";
  }

  select.addEventListener("change", async () => {
    if (saving || select.disabled) return;
    saving = true;
    select.disabled = true;
    select.setAttribute("aria-busy", "true");
    try {
      await apiPostStateSnapshot("/api/player/default-audio-track", { default_audio_track: select.value });
    } catch (error) {
      setAppMessage(error.message, true);
    } finally {
      saving = false;
      select.removeAttribute("aria-busy");
      sync(state.data?.player_settings);
    }
  });

  window.BilikaraDefaultAudioTrack = { sync };
})();
