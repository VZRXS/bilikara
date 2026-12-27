// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Android window/display operations only; Host navigation and actions are shared.
(() => {
  "use strict";
  if (document.documentElement.dataset.hostPlatform !== "android") return;
  window.bilikaraHostBack = () => {
    const focused = document.activeElement || document.body;
    const dialog = focused.closest("dialog[open]") || document.querySelector("dialog[open]");
    // A help bubble may have opened automatically, without moving focus.
    if ((dialog || document).querySelector(".cache-advanced-info.is-visible") && closeCacheAdvancedInfo()) return true;
    if (dialog) {
      if (dialog.dispatchEvent(new Event("cancel", { cancelable: true }))) dialog.close();
      return true;
    }
    return !focused.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  };
  const fullscreenRemote = document.getElementById("android-fullscreen-remote-button");
  const displayBridge = window.BilikaraAndroidPresentation;
  if (displayBridge) {
    const heartbeat = window.setInterval(() => {
      if (displayBridge.isForeground() && !document.hidden) publishPresentationOutputState();
    }, 250);
    const refreshDisplayDiagnostics = () => displayBridge.refreshDiagnostics().catch(() => {});
    displayBridge.listen("bilikara-presentation-state", refreshDisplayDiagnostics);
    displayBridge.listen("displays-changed", refreshDisplayDiagnostics);
    refreshDisplayDiagnostics();
    window.addEventListener("pagehide", () => window.clearInterval(heartbeat));
  }
  document.addEventListener("fullscreenchange", () => {
    const active = isPlayerPanelFullscreen();
    if (!active) fullscreenRemote.setAttribute("aria-expanded", "false");
    // WebView does not implement screen.orientation.lock(). The scoped native
    // bridge only controls this window, leaving the shared media DOM untouched.
    if (window.BilikaraHostWindow) window.BilikaraHostWindow.postMessage(active ? "enter" : "exit");
    else if (active) setAppMessage(t("mobile.fullscreenOrientationUnavailable"), true);
  });
})();
