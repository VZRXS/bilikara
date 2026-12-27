// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function (root) {
  "use strict";
  if (root.document?.documentElement?.dataset?.nativeHost !== "true" || root.document.documentElement.dataset.hostPlatform !== "android") return;
  const bridge = root.BilikaraHostPlatform;
  if (!bridge?.postMessage) return;
  const pending = new Map();
  let sequence = 0;
  bridge.onmessage = event => {
    let result;
    try { result = JSON.parse(event.data); } catch { return; }
    const request = pending.get(result.id);
    if (!request) return;
    pending.delete(result.id);
    clearTimeout(request.timeout);
    if (result.ok) request.resolve(result.data);
    else {
      const error = new Error(result.error || "Android 系统操作失败");
      if (typeof result.code === "string" && /^[a-z_]{1,64}$/.test(result.code)) error.code = result.code;
      request.reject(error);
    }
  };
  function call(action, data = {}, timeoutMs = 30000) {
    if (pending.size >= 8) return Promise.reject(new Error("Android 系统操作繁忙"));
    return new Promise((resolve, reject) => {
      const id = `platform-${++sequence}`;
      const timeout = setTimeout(() => {
        pending.delete(id);
        const error = new Error("Android 系统操作超时");
        error.code = "timeout";
        reject(error);
      }, timeoutMs);
      pending.set(id, { resolve, reject, timeout });
      try { bridge.postMessage(JSON.stringify({ ...data, action, id })); }
      catch (error) { clearTimeout(timeout); pending.delete(id); reject(error); }
    });
  }
  root.BilikaraAndroidPlatform = {
    remoteMode: {
      // A lost bridge reply or a page reload must never arm the new-session
      // countdown while this Host is still resolving its return from Remote.
      awaitingStartup: true,
      validate: target => call("validate-remote-target", {target}),
      // The App's bundled Remote follows this phone's theme and language.
      enter: (target, pausedItem, resume) => call("enter-remote-mode", {target, pausedItem, ...(resume ? {resume} : {}),
        appearance: {theme: document.documentElement.getAttribute("data-theme") || "light",
          language: String(document.documentElement.lang || "zh").slice(0, 2)}}),
      startup: () => call("remote-mode-startup"),
      completeReturn: returnId => call("complete-remote-return", {returnId}),
    },
    updatePreferences: {
      load: () => call("get-update-preferences"),
      save: preferences => call("save-update-preferences", {preferences}),
    },
    openLoginLink: url => call("open-bilibili-login", {url}),
    openQrWebLink: url => call("open-qr-web-link", {url}),
    openBilibiliVideo: url => call("open-bilibili-video", {url}),
    openWifiSettings: () => call("open-wifi-settings"),
    openLocationSettings: () => call("open-location-settings"),
    requestWifiDetectionPermission: () => call("request-wifi-detection-permission", {}, 120000),
    // Resolves {state}: granted, denied, blocked or unavailable; the system request
    // is shown only while the permission can still be requested.
    requestCameraPermission: () => call("camera-permission", {}, 120000),
    openAppSettings: () => call("open-app-settings"),
    environment: () => call("environment"),
    // A system-service query, made only for a diagnostics export.
    previousExit: () => call("previous-exit", {}, 4000),
    webviewDiagnostics: () => call("webview-diagnostics"),
    shareCastReport: () => call("share-cast-report", {}, 60000),
    shareDiagnostics: (token, format) => call("share-diagnostics", {token, format}, 60000),
    copyDiagnostics: token => call("copy-diagnostics", {token}),
    installUpdate: candidate => call("install-update", {package:candidate}, 3900000),
    // How the download that runs, or the last one, ends: for a page that was loaded during it.
    updateOutcome: () => call("update-outcome", {}, 3900000),
  };
  const diagnosticsButton = document.getElementById("webview-diagnostics-button");
  if (diagnosticsButton) {
    diagnosticsButton.hidden = false;
    diagnosticsButton.addEventListener("click", async () => {
      if (diagnosticsButton.disabled) return;
      diagnosticsButton.disabled = true;
      diagnosticsButton.setAttribute("aria-busy", "true");
      try { await root.BilikaraAndroidPlatform.webviewDiagnostics(); }
      catch (error) { root.dispatchEvent(new CustomEvent("bilikara:webview-diagnostics-error", {detail: error.message})); }
      finally { diagnosticsButton.disabled = false; diagnosticsButton.removeAttribute("aria-busy"); }
    });
  }
})(globalThis);
