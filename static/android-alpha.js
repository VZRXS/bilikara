(async () => {
  "use strict";
  const status = document.getElementById("bootstrap-status");
  function showStatus(key, fallback, failed, detail = "") {
    if (window.BilikaraStartupCopy) window.BilikaraStartupCopy.show(key, fallback, failed, detail);
    else status.textContent = (failed ? "启动检查失败：" : "") + fallback + detail;
  }
  function startupError(key, message) {
    const error = new Error(message);
    error.copyKey = key;
    return error;
  }
  const details = document.getElementById("bootstrap-details");
  const diagnostics = document.getElementById("webview-diagnostics");
  if (diagnostics) diagnostics.addEventListener("click", async function () {
    if (diagnostics.disabled) return;
    diagnostics.disabled = true;
    diagnostics.setAttribute("aria-busy", "true");
    try {
      const invoke = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
      if (typeof invoke !== "function") throw startupError("startup.android.entry", "原生入口未就绪，请重新打开 bilikara。");
      await invoke("android_webview_diagnostics");
    } catch (error) { showStatus(error && error.copyKey, (error && error.message) || String(error)); }
    finally { diagnostics.disabled = false; diagnostics.removeAttribute("aria-busy"); }
  });
  var starting = false, needsDiagnostics = false;
  window.bilikaraStartLegacy = function () {
    if (starting) return false;
    start(true);
    return true;
  };
  window.bilikaraBootstrapReady = true;
  async function start(legacy) {
    starting = true;
    needsDiagnostics = false;
    try {
      if (window.isSecureContext !== true || typeof URL !== 'function' || typeof Number.isSafeInteger !== 'function'
        || typeof crypto !== 'object' || crypto === null || typeof crypto.getRandomValues !== 'function'
        || typeof ResizeObserver !== 'function') {
        needsDiagnostics = true;
        throw startupError("startup.android.context", "当前启动页缺少安全上下文或必要 API，请打开 WebView 兼容性自检。无需清除应用数据。");
      }
      const hint = /(?:Chrome|Chromium)\/(\d+)/.exec(navigator.userAgent);
      if (legacy && hint && Number(hint[1]) < 83) throw startupError("startup.android.legacyVersion", "当前 UA 内核提示低于兼容模式基线，请复制 WebView 自检信息。无需清除应用数据。");
      if (legacy && (typeof AbortController !== "function" || typeof crypto !== "object"
        || typeof crypto.getRandomValues !== "function" || typeof Promise.allSettled !== "function"
        || typeof ResizeObserver !== "function")) {
        throw startupError("startup.android.legacyApi", "当前内核未满足兼容模式的 WebView 83 能力要求，请复制自检信息。无需清除应用数据。");
      }
      // Keep this bootstrap parseable by older WebViews so an unsupported engine
      // gets an actionable message before loading the shared modern Host scripts.
      // 93 covers basic JS only. Complete UI also needs inert (102), :has (105),
      // dvh (108) and color-mix (111). OS API level does not establish support.
      if (!legacy && (typeof AbortController !== "function" || typeof Object.hasOwn !== "function"
        || typeof Array.prototype.at !== "function" || typeof String.prototype.replaceAll !== "function"
        || typeof Promise.allSettled !== "function")) {
        needsDiagnostics = true;
        throw startupError("startup.android.modernJs", "Android System WebView 过旧，缺少标准模式所需的 JavaScript 能力（要求 Chromium 111 及以上能力）。请打开“WebView 兼容性自检”，复制实际提供程序及缺失能力信息，符合兼容模式要求时可选择“进入兼容模式”。无需清除应用数据。");
      }
      if (!legacy && (!("inert" in document.createElement("div")) || typeof CSS === "undefined"
        || !CSS.supports("selector(:has(*))") || !CSS.supports("height: 100dvh")
        || !CSS.supports("color: color-mix(in srgb, black, white)"))) {
        needsDiagnostics = true;
        throw startupError("startup.android.modernCss", "当前 WebView 缺少标准模式所需能力（Chromium 111 及以上能力基线）。请点击“WebView 兼容性自检”，复制诊断信息；符合兼容模式要求时可选择“进入兼容模式”；无需清除应用数据。");
      }
      const invoke = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
      if (typeof invoke !== "function") throw startupError("startup.android.openApp", "请在 bilikara beta Android 应用中打开此页面。");
      // Cold launch and return from Remote use the same bootstrap. Only the
      // explicit setup-in-progress signal is transient; preserve other errors.
      const setupDeadline = Date.now() + 12000;
      const setupTimeout = () => startupError("startup.android.timeout", "等待原生 Host 初始化超时，请打开 WebView 兼容性自检。");
      async function readStatus() {
        const remaining = setupDeadline - Date.now();
        if (remaining <= 0) throw setupTimeout();
        let timer;
        try {
          return await Promise.race([invoke("android_alpha_status"), new Promise((_, reject) => {
            timer = setTimeout(() => reject(setupTimeout()), remaining);
          })]);
        } finally { clearTimeout(timer); }
      }
      let result, backoff = 50;
      while (true) {
        try { result = await readStatus(); break; }
        catch (error) {
          if (error !== "android_bootstrap_pending") throw error;
          const remaining = setupDeadline - Date.now();
          if (remaining <= 0) throw setupTimeout();
          await new Promise(resolve => setTimeout(resolve, Math.min(remaining, backoff)));
          backoff = Math.min(500, backoff * 2);
        }
      }
      // ProxyOverride installs asynchronously. Stay on this bootstrap document
      // until the scoped controls can be installed, including in legacy mode.
      const deadline = Math.min(setupDeadline, Date.now() + 5000);
      while (result && result.window_controls_ready === false && Date.now() < deadline) {
        await new Promise(resolve => setTimeout(resolve, Math.min(150, deadline - Date.now())));
        result = await readStatus();
      }
      if (!result || result.schema_version !== 3 || result.stage !== "native-host-alpha" || result.backend !== "rust"
        || !Number.isSafeInteger(result.revision) || result.revision < 0
        || result.host_api_ready !== true || result.persistence_ready !== true || result.playback_ready !== true) {
        throw startupError("startup.android.response", "原生启动检查返回了不兼容的数据。");
      }
      if (result.window_controls_ready !== true) throw startupError("startup.android.bridge", "WebView 网络隔离或原生消息桥未就绪，请打开“WebView 兼容性自检”检查提供程序。");
      const destination = new URL(result.bootstrap_url);
      if (destination.protocol !== "http:" || destination.hostname !== "127.0.0.1"
        || !destination.port || destination.username || destination.password
        || !/^\/bootstrap\/[A-Za-z0-9_-]{43}$/.test(destination.pathname)
        || destination.search || destination.hash) {
        throw startupError("startup.android.origin", "原生 Host 返回了不安全的启动地址。");
      }
      showStatus("startup.android.ready", "Rust Host 已就绪，正在打开点歌和播放界面…");
      // The one-process Host credential is not displayed or logged. The local
      // entry document exchanges it for an HttpOnly cookie before loading shared UI.
      if (legacy) destination.searchParams.set("webviewMode", "legacy");
      window.location.replace(destination.href);
    } catch (error) {
      showStatus(error && error.copyKey, (error && error.message) || String(error), true);
      if (!legacy && needsDiagnostics) {
        const diagnose = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
        if (typeof diagnose === "function") Promise.resolve(diagnose("android_webview_diagnostics")).catch(function () {});
      }
    } finally { starting = false; }
  }
  await start(false);
})();
