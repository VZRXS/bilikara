// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* A locked iPhone goes on with its song: the Host plays it while the page may
   not, and gives it back. This keeps the user's choice, which is on by itself.
   The Host forgets it with every start, so each page repeats it. */
(function (scope) {
  "use strict";
  const KEY = "bilikara.playback.background";
  const document = scope.document, root = document?.documentElement;
  if (root?.dataset.nativeHost !== "true" || root.dataset.hostPlatform !== "ios") return;
  const row = document.getElementById("background-playback-settings"), toggle = document.getElementById("background-playback-toggle");
  if (!row || !toggle) return;
  const tell = on => Promise.resolve(scope.BilikaraIosPlatform?.backgroundPlayback?.(on)).catch(() => null);
  const show = () => toggle.setAttribute("aria-checked", String(toggle.checked));
  try { toggle.checked = scope.localStorage.getItem(KEY) !== "off"; } catch { toggle.checked = true; }
  show();
  toggle.addEventListener("change", () => {
    show();
    try { scope.localStorage.setItem(KEY, toggle.checked ? "on" : "off"); } catch { /* This visit only. */ }
    void tell(toggle.checked);
  });
  // An app without this ability answers nothing and offers nothing.
  void tell(toggle.checked).then(answer => { row.hidden = typeof answer?.active !== "boolean"; });
})(globalThis);
