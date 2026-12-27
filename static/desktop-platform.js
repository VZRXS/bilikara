// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Narrow desktop OS operations. The shell separately checks main-window origin
// and the backend privately authorizes update activation; these flags grant no authority.
(() => {
  if (document.documentElement.dataset.hostPlatform !== "desktop") return;
  const invoke = (...args) => {
    const call = window.__TAURI__?.core?.invoke;
    if (!call) return Promise.reject(new Error("This action requires the desktop application."));
    return call(...args);
  };
  const activating = new Set();
  const windowPreferences = {
    async load() { return {layout: await invoke("get_host_layout"), orientation: "system"}; },
    async saveLayout(mode) {
      if (!["auto", "desktop", "phone"].includes(mode)) throw new Error("invalid_layout");
      return {layout: await invoke("set_host_layout", {mode}), orientation: "system"};
    },
  };
  window.BilikaraDesktopPlatform = Object.freeze({
    windowPreferences,
    updatePreferences: window.__TAURI__?.core?.invoke ? {
      load: () => invoke("get_host_update_preferences"),
      save: preferences => invoke("set_host_update_preferences", {preferences}),
    } : undefined,
    startUpdate(includePreview) { return invoke("start_desktop_update", { includePreview }); },
    cancelUpdate() { return invoke("cancel_desktop_update"); },
    openExternal(url) { return invoke("open_external_web_url", { url }); },
    openLocationSettings() { return invoke("open_location_settings"); },
    openBilibiliLogin() { return invoke("open_bilibili_login"); },
    async applyUpdate(status) {
      const operation = status?.operation;
      if (status?.state !== "prepared" || !Number.isSafeInteger(operation) || activating.has(operation)) return;
      activating.add(operation);
      await invoke("apply_desktop_update", { operation });
    },
  });
})();
