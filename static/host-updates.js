// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// One Host update action contract; OS verification/consent stays in its adapter.
(function (root) {
  "use strict";
  function create({platform, desktop, android, ios, request}) {
    if (platform === "desktop") return {
      manualRelease: true,
      preferences: desktop?.updatePreferences,
      environment: async () => undefined,
      install: includePreview => desktop.startUpdate(includePreview),
      cancel: () => desktop.cancelUpdate(),
      applyPrepared: status => desktop.applyUpdate(status),
    };
    if (platform === "ios") return {
      manualRelease: true,
      environment: async () => undefined,
      async openRelease(url) {
        if (typeof url !== "string" || url.length > 160
          || !/^https:\/\/github\.com\/VZRXS\/bilikara\/releases(?:\/tag\/v[A-Za-z0-9.-]{0,79})?$/.test(url)) {
          throw new Error("invalid_release_url");
        }
        if (!ios?.openReleasePage) throw new Error("ios_release_opener_unavailable");
        const result = await ios.openReleasePage(url);
        if (result?.opened !== true) throw new Error("ios_release_opener_failed");
        return result;
      },
    };
    // The operations this page takes care of.
    const own = new Set();
    let starting = false;
    const settle = async (operation, outcome) => {
      let result = "failed", finished;
      try {
        result = (await outcome()).result;
      } finally {
        // The native APK adapter verifies signatures and requests system consent;
        // shared Rust settles its operation, including failed adapter calls.
        finished = await request("/api/app/update/finish", {operation, result});
      }
      return finished;
    };
    if (platform === "android") return {
      manualRelease: false,
      preferences: android?.updatePreferences,
      environment: async () => android?.environment().catch(() => ({})) || {},
      async install(includePreview) {
        if (!android) throw new Error("Android update adapter unavailable");
        let status;
        starting = true;
        try {
          status = await request("/api/app/update/install", {include_preview: includePreview});
          own.add(status.operation);
        } finally { starting = false; }
        if (!status.android_package) return status;
        return settle(status.operation, () => android.installUpdate(status.android_package));
      },
      // A page that was loaded during a download did not start it: it asks the App
      // how it ends, so that the update does not stay busy until its time is over.
      async resume(status) {
        if (!android || starting || status?.state !== "downloading" || !status.operation || own.has(status.operation)) return undefined;
        own.add(status.operation);
        return settle(status.operation, () => android.updateOutcome());
      },
    };
    return null;
  }
  if (typeof module === "object" && module.exports) module.exports = {create};
  if (root.document?.documentElement?.dataset?.nativeHost === "true") {
    root.BilikaraHostUpdates = create({
      platform: root.document.documentElement.dataset.hostPlatform,
      desktop: root.BilikaraDesktopPlatform, android: root.BilikaraAndroidPlatform,
      ios: root.BilikaraIosPlatform,
      request: (...args) => root.apiPost(...args),
    });
  }
})(globalThis);
