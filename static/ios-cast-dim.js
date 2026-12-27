// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Casting from an iPhone needs the app open. This option makes that bearable:
   without input the screen turns black and dark; one tap brings it back. */
(function (scope) {
  "use strict";
  const IDLE_MS = 120000, CHECK_MS = 5000, KEY = "bilikara.cast.dim";
  const document = scope.document, root = document?.documentElement;
  if (root?.dataset.nativeHost !== "true" || root.dataset.hostPlatform !== "ios") return;
  const row = document.getElementById("cast-dim-settings"), toggle = document.getElementById("cast-dim-toggle");
  if (!row || !toggle) return;
  const cover = document.createElement("dialog");
  cover.className = "cast-dim-cover";
  cover.setAttribute("aria-labelledby", "cast-dim-text");
  const text = document.createElement("p");
  text.id = "cast-dim-text"; text.dataset.i18n = "cast.dim.covered";
  cover.append(text);
  document.body.append(cover);
  let last = Date.now(), timer = 0;

  const casting = () => typeof state !== "undefined" && state.data?.media_output?.target === "cast";
  const bright = dark => { void Promise.resolve(scope.BilikaraIosPlatform?.dimScreen?.(dark)).catch(() => {}); };
  function uncover() {
    last = Date.now();
    if (!cover.open) return;
    bright(false);
    cover.close();
  }
  function look() {
    if (cover.open) { if (!casting()) uncover(); return; }
    if (document.hidden || !casting() || Date.now() - last < IDLE_MS) return;
    text.textContent = scope.t("cast.dim.covered");
    cover.showModal();
    bright(true);
  }
  function apply() {
    toggle.setAttribute("aria-checked", String(toggle.checked));
    clearInterval(timer); timer = 0; last = Date.now();
    if (toggle.checked) timer = setInterval(look, CHECK_MS);
    else uncover();
  }
  // The tap that brings the picture back does nothing else: the cover stays
  // until the tap is complete, so it never reaches what lies below.
  cover.addEventListener("pointerdown", () => bright(false));
  for (const name of ["click", "pointercancel", "cancel"]) cover.addEventListener(name, event => { event.preventDefault(); uncover(); });
  for (const name of ["pointerdown", "keydown", "input"]) document.addEventListener(name, () => { last = Date.now(); }, {capture: true, passive: true});
  scope.addEventListener("bilikara:ios-dock-select", uncover);
  document.addEventListener("visibilitychange", uncover);
  scope.addEventListener("pagehide", uncover);
  toggle.addEventListener("change", () => {
    try { scope.localStorage.setItem(KEY, toggle.checked ? "on" : "off"); } catch { /* This visit only. */ }
    apply();
  });
  try { toggle.checked = scope.localStorage.getItem(KEY) === "on"; } catch { toggle.checked = false; }
  row.hidden = false;
  apply();
})(globalThis);
