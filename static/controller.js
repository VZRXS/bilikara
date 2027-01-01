// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function initializePresentationOutput() {
  "use strict";

  const androidDisplay = window.BilikaraNativePresentation;
  if (androidDisplay) document.documentElement.dataset.outputPlatform = androidDisplay.platform || "android";
  const invoke = androidDisplay?.invoke || window.__TAURI__?.core?.invoke || null;
  const listen = androidDisplay?.listen || window.__TAURI__?.event?.listen || null;
  const sceneApi = window.BilikaraPresentationScene;
  const renderer = window.BilikaraPresentationRenderer;
  const sync = window.BilikaraPresentationSync;
  const expectedGeneration = Number(
    new URLSearchParams(window.location.search).get("presentationGeneration"),
  );
  const senderId = `output-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  const cursorHideDelayMs = 1800;

  const state = {
    session: null,
    lastMasterEnvelope: null,
    lastMasterAt: 0,
    lastDiagnosticsAt: 0,
    scene: null,
    sceneKey: "",
    remoteAccessKey: "",
    localQrSource: null,
    hostRemoteMenuVisible: false,
    internetRemoteKey: "",
    requestNoticeKey: "",
    actionFeedbackKey: "",
    clock: null,
    lastClockSeekAt: null,
    forceClockSeek: false,
    video: null,
    channel: null,
    sequence: 0,
    readyGeneration: -1,
    failedClosed: false,
    language: "zh",
    translations: {},
    translationCatalog: {},
    unlisteners: [],
    cursorHideTimer: null,
    remoteQrPinned: false,
    lastPointerType: "",
    outputRequestTimer: null,
    geometryFrame: null,
    geometryKey: "",
    videoSequence: 0,
    stopGeometryObservation: null,
  };

  const elements = {
    shell: document.getElementById("controller-shell"),
    frame: document.getElementById("controller-stage-frame"),
    empty: document.getElementById("controller-empty"),
    status: document.getElementById("controller-status"),
    outputControl: document.getElementById("controller-output-control"),
    exit: document.getElementById("controller-exit"),
    remotePopover: document.getElementById("controller-remote-popover"),
    remoteAccessCard: document.querySelector("#controller-remote-popover .remote-access-card"),
    remoteQrImage: document.getElementById("controller-remote-qr-image"),
    remoteQrPlaceholder: document.getElementById("controller-remote-qr-placeholder"),
    remoteUrlLink: document.getElementById("controller-remote-url-link"),
    remoteUrlHint: document.getElementById("controller-remote-url-hint"),
    internetRemoteMeta: document.getElementById("controller-internet-remote-meta"),
    internetRemoteConnectionCount: document.getElementById("controller-internet-remote-connection-count"),
    internetRemoteRoom: document.getElementById("controller-internet-remote-room"),
    internetRemoteQrImage: document.getElementById("controller-internet-remote-qr-image"),
    internetRemoteQrPlaceholder: document.getElementById("controller-internet-remote-qr-placeholder"),
    internetRemotePassword: document.getElementById("controller-internet-remote-password"),
    error: document.getElementById("controller-error"),
    unavailable: document.getElementById("controller-unavailable"),
  };

  const requestNotice = window.BilikaraIncomingRequest.create(
    document.getElementById("controller-request-toast"), t,
  );
  const actionFeedback = window.BilikaraPresentationFeedback.create(
    document.getElementById("controller-feedback"), t,
  );

  function t(key) {
    return String(state.translations[key] || key);
  }

  function preferredLanguage() {
    const languages = Array.isArray(navigator.languages)
      ? navigator.languages
      : [navigator.language];
    for (const language of languages) {
      const normalized = String(language || "").toLowerCase();
      if (normalized.startsWith("ja")) return "ja";
      if (normalized.startsWith("en")) return "en";
      if (normalized.startsWith("zh")) return "zh";
    }
    return "zh";
  }

  function updateDocumentTitle(title) {
    const stage = state.translations["document.stage"] || document.querySelector("title").dataset.fallback;
    document.title = title ? `${title} · ${stage}` : stage;
  }

  function applyLanguage(language) {
    const nextLanguage = ["zh", "en", "ja"].includes(language) ? language : "zh";
    state.language = nextLanguage;
    state.translations = state.translationCatalog[nextLanguage]
      || state.translationCatalog.zh
      || {};
    document.documentElement.lang = nextLanguage === "zh" ? "zh-CN" : nextLanguage;
    // The idle screen is out of the document while a song plays.
    const all = (selector) => [...document.querySelectorAll(selector),
      ...(elements.empty.isConnected ? [] : elements.empty.querySelectorAll(selector))];
    all("[data-i18n]").forEach((element) => {
      const translated = state.translations[element.dataset.i18n];
      if (translated) element.textContent = translated;
    });
    all("[data-i18n-aria-label]").forEach((element) => {
      const translated = state.translations[element.dataset.i18nAriaLabel];
      if (translated) element.setAttribute("aria-label", translated);
    });
    all("[data-i18n-alt]").forEach((element) => {
      const translated = state.translations[element.dataset.i18nAlt];
      if (translated) element.setAttribute("alt", translated);
    });
    updateDocumentTitle(state.scene?.title);
    syncExitExpandedWidth();
  }

  function syncExitExpandedWidth() {
    const button = elements.exit;
    const label = button?.querySelector(".presentation-output-exit-label");
    const exitIcon = button?.querySelector(".presentation-output-exit-icon");
    if (!button || !label || !exitIcon) return;
    const buttonStyle = getComputedStyle(button);
    const iconStyle = getComputedStyle(exitIcon);
    const controlStyle = getComputedStyle(elements.outputControl);
    const number = (value) => Number.parseFloat(value) || 0;
    const labelWidth = Math.max(label.scrollWidth, label.getBoundingClientRect().width);
    const expandedWidth = Math.ceil(
      number(buttonStyle.paddingLeft)
        + number(buttonStyle.paddingRight)
        + number(buttonStyle.borderLeftWidth)
        + number(buttonStyle.borderRightWidth)
        + number(iconStyle.width)
        + number(controlStyle.getPropertyValue("--presentation-action-label-gap"))
        + labelWidth,
    );
    elements.outputControl.style.setProperty(
      "--presentation-action-expanded-width",
      `${Math.max(112, expandedWidth)}px`,
    );
    elements.outputControl.style.setProperty(
      "--presentation-action-label-width",
      `${Math.ceil(labelWidth)}px`,
    );
  }

  async function loadTranslations() {
    try {
      const response = await fetch("/i18n.json", { cache: "no-store" });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const catalog = await response.json();
      state.translationCatalog = catalog?.languages || {};
    } catch {
      state.translationCatalog = {};
    }
    applyLanguage(globalThis.BilikaraFirstPaint?.language || preferredLanguage());
    globalThis.BilikaraFirstPaint?.ready();
  }

  function normalizedHttpUrl(value) {
    try {
      const url = new URL(String(value || "").trim());
      return ["http:", "https:"].includes(url.protocol) ? url.href : "";
    } catch { return ""; }
  }

  function renderRemoteAccess(candidate) {
    const count = Math.max(0, Math.trunc(Number(candidate?.connected_count) || 0));
    document.querySelectorAll("[data-local-connection-count]").forEach(node => { node.textContent = String(count); });
    document.querySelectorAll("[data-local-connection-label]").forEach(node => {
      node.textContent = t("remote.connectionCount").replace("{count}", String(count));
    });
    const preferredUrl = normalizedHttpUrl(candidate?.preferred_url);
    const localUrl = normalizedHttpUrl(candidate?.local_url);
    const url = preferredUrl || localUrl;
    if (!url) {
      elements.remoteUrlLink.removeAttribute("href");
      elements.remoteUrlLink.setAttribute("aria-disabled", "true");
      elements.remoteUrlLink.textContent = t("remote.noAddress");
      elements.remoteUrlHint.textContent = candidate?.unavailable_message || t("remote.accessWaiting");
      elements.remoteQrImage.onload = null;
      elements.remoteQrImage.onerror = null;
      state.localQrSource = null;
      elements.remoteQrImage.removeAttribute("src");
      elements.remoteQrImage.classList.add("hidden");
      elements.remoteQrPlaceholder.textContent = elements.remoteUrlHint.textContent;
      elements.remoteQrPlaceholder.classList.remove("hidden");
      return;
    }
    elements.remoteUrlLink.setAttribute("aria-disabled", "false");
    if (elements.remoteUrlLink.href !== url) elements.remoteUrlLink.href = url;
    elements.remoteUrlLink.textContent = (new URL(url).origin + new URL(url).pathname);
    elements.remoteUrlHint.textContent = t("internetRemote.localSameNetwork");
    const candidateQr = String(candidate?.qr_image || "");
    const hostQr = candidateQr.startsWith("data:image/svg+xml;base64,") ? candidateQr : "";
    if (state.localQrSource?.url === url && state.localQrSource.hostQr === hostQr) return;
    const source = { url, hostQr };
    state.localQrSource = source;
    let qrUrl = hostQr;
    if (!qrUrl) {
      try {
        const code = window.qrcode(0, "M");
        // URL.href already encodes Unicode. The card owns the white frame.
        code.addData(url, "Byte");
        code.make();
        qrUrl = "data:image/svg+xml," + encodeURIComponent(code.createSvgTag(1, 0));
      } catch {
        // Keep the clickable address available if it cannot fit in a QR code.
      }
    }
    elements.remoteQrImage.classList.add("hidden");
    elements.remoteQrPlaceholder.textContent = t("remote.qrLoading");
    elements.remoteQrPlaceholder.classList.remove("hidden");
    if (!qrUrl) {
      elements.remoteQrImage.removeAttribute("src");
      elements.remoteQrPlaceholder.textContent = t("remote.qrImageFailed");
      return;
    }
    elements.remoteQrImage.onload = () => {
      if (state.localQrSource !== source) return;
      elements.remoteQrImage.classList.remove("hidden");
      elements.remoteQrPlaceholder.classList.add("hidden");
      renderIdleInvite();
    };
    elements.remoteQrImage.onerror = () => {
      if (state.localQrSource !== source) return;
      elements.remoteQrImage.classList.add("hidden");
      elements.remoteQrPlaceholder.textContent = t("remote.qrImageFailed");
      elements.remoteQrPlaceholder.classList.remove("hidden");
      renderIdleInvite();
    };
    elements.remoteQrImage.src = qrUrl;
  }

  function renderInternetRemote(candidate) {
    const active = Boolean(candidate?.active);
    elements.remoteAccessCard.classList.toggle("is-local-only-preview", !active);
    const connectedCount = active
      ? Math.max(0, Math.trunc(Number(candidate?.connected_count) || 0))
      : 0;
    elements.internetRemoteMeta.textContent = active
      ? t("internetRemote.createdStatus").replace("{count}", String(connectedCount))
      : t("internetRemote.notCreated");
    elements.internetRemoteMeta.classList.toggle("is-active", active);
    elements.internetRemoteConnectionCount.textContent = String(connectedCount);
    elements.internetRemoteRoom.classList.toggle("hidden", !active);
    elements.internetRemotePassword.textContent = active
      ? String(candidate?.password || "").slice(0, 32)
      : "";
    const candidateQr = String(candidate?.qr_image || "");
    const qrImage = active && (candidateQr.startsWith("data:image/png;base64,")
      || candidateQr.startsWith("data:image/svg+xml;base64,"))
      ? candidateQr
      : "";
    if (!qrImage) {
      elements.internetRemoteQrPlaceholder.textContent = t(!active ? "internetRemote.notCreated" : candidate?.qr_error ? "remote.qrFailed" : "remote.qrLoading");
      elements.internetRemoteQrPlaceholder.classList.toggle("hidden", !active);
    }
    if (elements.internetRemoteQrImage.__bilikaraQrImage === qrImage) return;
    elements.internetRemoteQrImage.__bilikaraQrImage = qrImage;
    elements.internetRemoteQrImage.classList.add("hidden");
    if (!qrImage) {
      elements.internetRemoteQrImage.removeAttribute("src");
      return;
    }
    elements.internetRemoteQrPlaceholder.textContent = t("remote.qrLoading");
    elements.internetRemoteQrPlaceholder.classList.remove("hidden");
    elements.internetRemoteQrImage.onload = () => {
      if (elements.internetRemoteQrImage.__bilikaraQrImage !== qrImage) return;
      elements.internetRemoteQrImage.classList.remove("hidden");
      elements.internetRemoteQrPlaceholder.classList.add("hidden");
    };
    elements.internetRemoteQrImage.onerror = () => {
      if (elements.internetRemoteQrImage.__bilikaraQrImage !== qrImage) return;
      elements.internetRemoteQrImage.classList.add("hidden");
      elements.internetRemoteQrPlaceholder.textContent = t("remote.qrImageFailed");
      elements.internetRemoteQrPlaceholder.classList.remove("hidden");
    };
    elements.internetRemoteQrImage.src = qrImage;
  }

  // Nothing to play: the largest screen in the room asks for the next song.
  function renderIdleInvite() {
    const invite = elements.empty.querySelector("#controller-idle-invite");
    const source = elements.remoteQrImage.getAttribute("src");
    const idle = elements.status?.dataset.i18n === "controller.noSong"
      && Boolean(source) && !elements.remoteQrImage.classList.contains("hidden");
    invite.hidden = !idle;
    elements.empty.classList.toggle("is-inviting", idle);
    if (!idle) return;
    const image = invite.querySelector("#controller-idle-qr");
    if (image.getAttribute("src") !== source) image.src = source;
    invite.querySelector("#controller-idle-url").textContent = elements.remoteUrlLink.textContent;
  }

  function setRemoteQrPinned(pinned) {
    state.remoteQrPinned = Boolean(pinned);
    elements.outputControl.classList.toggle("is-qr-pinned", state.remoteQrPinned);
    elements.exit.setAttribute("aria-expanded", String(state.remoteQrPinned));
  }

  function activationUsesTouch(event) {
    const pointerType = state.lastPointerType;
    state.lastPointerType = "";
    if (pointerType) return pointerType === "touch";
    return Boolean(
      event?.detail
      && window.matchMedia?.("(hover: none), (pointer: coarse)")?.matches,
    );
  }

  async function openExternalUrl(url) {
    const normalized = normalizedHttpUrl(url);
    if (!normalized) return;
    try {
      const response = await fetch("/api/app/open-url", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ url: normalized }),
      });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
    } catch {
      window.open(normalized, "_blank", "noopener,noreferrer");
    }
  }

  function setError(message = "", key = "") {
    if (key) elements.error.dataset.i18n = key;
    else delete elements.error.dataset.i18n;
    const normalized = message === key ? "" : String(message || "").trim();
    elements.error.textContent = normalized;
    elements.error.classList.toggle("hidden", !normalized);
    if (state.failedClosed) {
      // The generic status is already shown in the empty stage; avoid overlapping alerts.
      elements.unavailable.classList.toggle("hidden", Boolean(normalized));
    }
  }

  function failClosed(message = "", key = "") {
    if (androidDisplay) setRemoteQrPinned(false);
    requestNotice.hide();
    actionFeedback.hide();
    state.actionFeedbackKey = "";
    state.video?.pause();
    state.failedClosed = true;
    state.session = null;
    elements.exit.disabled = true;
    elements.unavailable.classList.remove("hidden");
    if (elements.status) {
      elements.status.dataset.i18n = "controller.unavailable";
      elements.status.textContent = elements.unavailable.textContent;
    }
    renderIdleInvite();
    if (message) setError(message, key);
  }

  function normalizeSession(candidate) {
    if (!candidate || typeof candidate !== "object") return null;
    const generation = Number(candidate.generation);
    if (
      !["singleScreen", "localDualScreen"].includes(candidate.mode)
      || !["inactive", "activating", "active", "recovering"].includes(candidate.phase)
      || !Number.isSafeInteger(generation)
      || generation < 0
      || candidate.playbackAuthority !== "host"
      || candidate.mediaRendererOwner !== "host"
    ) {
      return null;
    }
    return {
      mode: candidate.mode,
      phase: candidate.phase,
      generation,
      controllerReady: Boolean(candidate.controllerReady),
    };
  }

  function renderSession() {
    const session = state.session;
    elements.exit.disabled = state.failedClosed
      || !session
      || !["activating", "active"].includes(session.phase);
    if (!state.scene?.videoUrl && elements.status) {
      elements.status.dataset.i18n = session?.phase === "active"
        ? "controller.noSong"
        : "controller.statusActivating";
      elements.status.textContent = t(elements.status.dataset.i18n);
    }
    renderIdleInvite();
  }

  function applySession(candidate) {
    if (state.failedClosed) return null;
    const session = normalizeSession(candidate);
    if (!session) {
      failClosed(t("controller.invalidState"), "controller.invalidState");
      return null;
    }
    if (
      Number.isSafeInteger(expectedGeneration)
      && expectedGeneration > 0
      && session.generation !== expectedGeneration
    ) {
      failClosed(t("controller.staleWindow"), "controller.staleWindow");
      return null;
    }
    state.session = session;
    renderSession();
    return session;
  }

  async function ensureOutputReady(session) {
    if (
      session?.phase !== "activating"
      || session.controllerReady
      || state.readyGeneration === session.generation
    ) {
      return session;
    }
    state.readyGeneration = session.generation;
    try {
      return applySession(await invoke("mark_presentation_controller_ready", {
        generation: session.generation,
      }));
    } catch (error) {
      state.readyGeneration = -1;
      throw error;
    }
  }

  // Ask the Host, through the shell, to replay its current output. Browser
  // channels are only a fast path; desktop WebViews need not share storage.
  function requestOutputState() {
    const generation = state.session?.generation;
    if (
      androidDisplay
      || state.failedClosed
      || !Number.isSafeInteger(generation)
      || !["activating", "active"].includes(state.session?.phase)
    ) {
      return;
    }
    invoke("request_presentation_output_state", { generation }).catch(() => {});
  }

  function requestOutputStateUntilReceived() {
    requestOutputState();
    if (androidDisplay || state.outputRequestTimer !== null) return;
    let attempts = 0;
    state.outputRequestTimer = window.setInterval(() => {
      attempts += 1;
      if (state.lastMasterEnvelope || state.failedClosed || attempts > 10) {
        window.clearInterval(state.outputRequestTimer);
        state.outputRequestTimer = null;
        return;
      }
      requestOutputState();
    }, 1500);
  }

  function postEnvelope(type, payload = {}) {
    if (!sync) return;
    const envelope = sync.makeEnvelope(type, payload, {
      senderId,
      sequence: ++state.sequence,
      sentAt: Date.now(),
    });
    state.channel?.postMessage(envelope);
    try {
      localStorage.setItem(sync.storageKey, JSON.stringify(envelope));
      localStorage.removeItem(sync.storageKey);
    } catch {
      // BroadcastChannel is primary; storage is only a same-origin fallback.
    }
  }

  function preserveOverlayAndReplace(...nodes) {
    const overlay = elements.frame.querySelector(".player-delay-overlay");
    const download = elements.frame.querySelector(".presentation-download-status");
    elements.frame.replaceChildren(...nodes);
    if (overlay) elements.frame.appendChild(overlay);
    if (download) elements.frame.appendChild(download);
  }

  function showEmpty(key) {
    retireVideo();
    if (elements.status) {
      elements.status.dataset.i18n = key;
      elements.status.textContent = t(key);
    }
    renderIdleInvite();
    preserveOverlayAndReplace(elements.empty);
    state.video = null;
  }

  function retireVideo() {
    state.nativeTracker?.dispose();
    state.nativeTracker = null;
    if (document.documentElement.dataset.nativeVideo) delete document.documentElement.dataset.nativeVideo;
    state.video?.bilikaraNativeOutputRelease?.();
    state.stopGeometryObservation?.();
    state.stopGeometryObservation = null;
    if (state.geometryFrame !== null) window.cancelAnimationFrame(state.geometryFrame);
    state.geometryFrame = null;
    state.geometryKey = "";
    elements.frame.classList.remove("has-video-aspect");
    elements.frame.style.removeProperty("--presentation-video-aspect");
    if (!state.video) return;
    state.video.pause();
    state.video.removeAttribute("src");
    state.video.load();
    state.video = null;
  }

  function renderOverlay() {
    if (!renderer || !state.scene) return;
    renderer.renderScene(elements.frame, state.scene, {
      compact: false,
      manageVisibility: true,
      showDownloadProgress: true,
      now: Date.now(),
    });
  }

  function safeSeek(targetTime) {
    const video = state.video;
    if (!video || video.readyState < 1 || video.seeking) return false;
    const duration = Number.isFinite(video.duration) ? video.duration : Number.POSITIVE_INFINITY;
    try {
      const target = Math.max(0, Math.min(Number(targetTime || 0), duration));
      if (Math.abs(video.currentTime - target) <= sync.softSyncThresholdSeconds) return false;
      video.currentTime = target;
      state.lastClockSeekAt = Date.now();
      state.forceClockSeek = false;
      return true;
    } catch {
      // Metadata readiness events retry the latest clock.
      return false;
    }
  }

  function finishClockSeek(video) {
    if (state.video !== video) return;
    // A slow decoder needs the correction interval after its seek completes,
    // rather than spending that interval seeking and immediately seeking again.
    state.lastClockSeekAt = Date.now();
    applyClock();
  }

  function applyClock() {
    const video = state.video;
    const now = Date.now();
    const stale = now - state.lastMasterAt > sync.maxClockAgeMs
      || (state.clock?.sampledAt > 0 && now - state.clock.sampledAt > sync.maxClockAgeMs);
    if (state.failedClosed || stale || (androidDisplay && (
      !androidDisplay.isForeground() || state.session?.phase !== "active"
    ))) {
      video?.pause();
      reportOutputDiagnostics(stale);
      return;
    }
    if (
      !video
      || !state.clock
      || state.clock.itemIdentity !== state.scene?.currentItemIdentity
    ) {
      return;
    }
    if(state.scene?.nativeOutput) {
      video.playbackRate=1;
      if(state.clock.paused){video.bilikaraNativeOutputRelease?.pause();video.pause();}else video.bilikaraNativeOutputRelease?.resume();
      return;
    }
    const correction = sync.planClockCorrection(state.clock, {
      currentTime: video.currentTime,
      paused: video.paused,
      seeking: video.seeking,
      lastSeekAt: state.lastClockSeekAt,
      forceSeek: state.forceClockSeek,
    }, now);
    reportOutputDiagnostics(false, correction.driftSeconds);
    if (correction.action === "seek") safeSeek(correction.targetTime);
    // Some decoders implement a rate change as another pipeline seek. Finish
    // the position correction before applying the latest requested rate.
    if (correction.action !== "seek" && correction.action !== "wait"
      && Math.abs(Number(video.playbackRate || 1) - correction.playbackRate) > 0.001) {
      video.playbackRate = correction.playbackRate;
    }
    if (!correction.shouldPlay) {
      if (!video.paused) video.pause();
      return;
    }
    if (correction.action !== "wait" && video.paused && !video.ended && video.readyState >= 1) {
      video.play().catch((error) => {
        // pause(), a new scene and a stale Host clock can retire an unfinished
        // WebKit play promise. Its rejection is not an autoplay policy failure.
        if (error?.name === "AbortError" || state.video !== video || state.failedClosed || video.error
          || !video.paused || state.clock?.paused
          || Date.now() - state.lastMasterAt > sync.maxClockAgeMs) return;
        setError(t("controller.autoplayBlocked"), "controller.autoplayBlocked");
      });
    }
  }

  function reportOutputDiagnostics(stale, drift = 0) {
    if (!androidDisplay || Date.now() - state.lastDiagnosticsAt < 1000) return;
    state.lastDiagnosticsAt = Date.now();
    const video = state.video;
    const quality = video?.getVideoPlaybackQuality?.();
    androidDisplay.reportOutput({
      drift_ms: Math.round(drift * 1000), current_time: Number(video?.currentTime || 0),
      ready_state: Number(video?.readyState || 0), error_code: Number(video?.error?.code || 0),
      dropped_frames: Number(quality?.droppedVideoFrames || 0), total_frames: Number(quality?.totalVideoFrames || 0),
      paused: !video || video.paused, seeking: Boolean(video?.seeking), stale,
    });
  }

  // Measure only media/layout events, never the playback-clock interval. The
  // desktop logger is best effort and receives numeric geometry, not media URLs.
  function observeVideoGeometry(video) {
    if (androidDisplay || typeof invoke !== "function") return;
    const videoSequence = ++state.videoSequence;
    const rect = element => {
      const bounds = element.getBoundingClientRect();
      return { x: bounds.x, y: bounds.y, width: bounds.width, height: bounds.height };
    };
    const report = () => {
      state.geometryFrame = null;
      if (state.failedClosed || state.video !== video || !video.isConnected) return;
      const generation = state.session?.generation;
      if (!Number.isSafeInteger(generation) || !["activating", "active"].includes(state.session?.phase)) return;
      const geometry = {
        videoSequence, videoWidth: video.videoWidth, videoHeight: video.videoHeight,
        videoBounds: rect(video), frameBounds: rect(elements.frame),
        viewportWidth: window.innerWidth, viewportHeight: window.innerHeight,
        windowWidth: window.outerWidth, windowHeight: window.outerHeight,
        devicePixelRatio: window.devicePixelRatio,
      };
      const key = JSON.stringify({ generation, geometry });
      if (key === state.geometryKey) return;
      state.geometryKey = key;
      invoke("record_presentation_video_geometry", { generation, geometry }).catch(() => {
        // A missing/closing shell or unavailable log must never interrupt playback.
      });
    };
    const schedule = () => {
      if (state.video === video && state.geometryFrame === null) {
        state.geometryFrame = window.requestAnimationFrame(report);
      }
    };
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(schedule) : null;
    observer?.observe(elements.frame);
    observer?.observe(video);
    video.addEventListener("loadedmetadata", schedule);
    video.addEventListener("resize", schedule);
    window.addEventListener("resize", schedule);
    state.stopGeometryObservation = () => {
      observer?.disconnect();
      video.removeEventListener("loadedmetadata", schedule);
      video.removeEventListener("resize", schedule);
      window.removeEventListener("resize", schedule);
    };
    schedule();
  }

  // Size the element to the contained picture once its dimensions are known,
  // so letterbox bars are page background rather than part of the video
  // surface that WebView2 may composite above the exit/QR control.
  function syncVideoAspect(video) {
    if (state.video !== video) return;
    const ratio = video.videoWidth / video.videoHeight;
    const known = Number.isFinite(ratio) && ratio > 0;
    elements.frame.classList.toggle("has-video-aspect", known);
    if (known) elements.frame.style.setProperty("--presentation-video-aspect", String(ratio));
    else elements.frame.style.removeProperty("--presentation-video-aspect");
  }

  // Reports only this window's stage rectangle; the Audience never receives
  // engine commands (its capability admits set_media_engine_surface alone).
  function trackNativeStage(stage) {
    if (typeof invoke !== "function") return null;
    let frame = null, lastKey = "", disposed = false;
    const send = (surface) => {
      const key = JSON.stringify(surface);
      if (key === lastKey) return;
      lastKey = key;
      invoke("set_media_engine_surface", { surface }).catch(() => { lastKey = ""; });
    };
    const measure = () => {
      frame = null;
      if (disposed) return;
      const rect = stage.getBoundingClientRect();
      send({ visible: stage.isConnected && rect.width >= 2 && rect.height >= 2,
        x: rect.x, y: rect.y, width: rect.width, height: rect.height });
    };
    const schedule = () => {
      if (!disposed && frame === null) frame = window.requestAnimationFrame(measure);
    };
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(schedule) : null;
    observer?.observe(stage);
    window.addEventListener("resize", schedule);
    schedule();
    return {
      dispose() {
        if (disposed) return;
        disposed = true;
        observer?.disconnect();
        window.removeEventListener("resize", schedule);
        if (frame !== null) window.cancelAnimationFrame(frame);
        lastKey = "";
        send({ visible: false, x: 0, y: 0, width: 0, height: 0 });
      },
    };
  }

  // The Host's native engine decodes once; this window only exposes a
  // transparent stage whose rectangle the shell composites into.
  function mountNativeSurface(scene) {
    retireVideo();
    document.documentElement.dataset.theme = scene.theme;
    syncPlaybackAmbience(scene);
    updateDocumentTitle(scene.title);
    const stage = document.createElement("div");
    stage.className = "native-video-stage";
    stage.dataset.presentationOutputVideo = "native";
    preserveOverlayAndReplace(stage);
    document.documentElement.dataset.nativeVideo = "active";
    state.nativeTracker = trackNativeStage(stage);
    renderOverlay();
  }

  function syncPlaybackAmbience(scene) {
    if (scene?.ambience === true) document.documentElement.dataset.playbackAmbience = "on";
    else delete document.documentElement.dataset.playbackAmbience;
  }

  function mountScene(scene) {
    // An error stays with its program: the Host repeats its state several times a second.
    setError("");
    if (scene.nativeSurface) {
      mountNativeSurface(scene);
      return;
    }
    const retained=state.video;
    if(scene.nativeOutput&&retained?.bilikaraNativeOutputRelease){
      retained.bilikaraNativeOutputRelease.source(scene.videoUrl,{period:scene.nativeOutputPeriod,error:()=>setError(t('controller.outputVideoFailed'),'controller.outputVideoFailed')});
      document.documentElement.dataset.theme=scene.theme;syncPlaybackAmbience(scene);
      updateDocumentTitle(scene.title);
      renderOverlay();applyClock();return;
    }
    retireVideo();
    state.lastClockSeekAt = null;
    state.forceClockSeek = true;
    document.documentElement.dataset.theme = scene.theme;
    syncPlaybackAmbience(scene);
    updateDocumentTitle(scene.title);
    if (!scene.videoUrl) {
      showEmpty("controller.noSong");
      renderOverlay();
      return;
    }
    const video = document.createElement("video");
    video.dataset.presentationOutputVideo = "true";
    video.playsInline = true;
    video.preload = "auto";
    video.autoplay = false;
    video.controls = false;
    video.muted = !scene.nativeOutput;
    video.defaultMuted = !scene.nativeOutput;
    if(!scene.nativeOutput)video.setAttribute("muted", "");
    if(androidDisplay?.platform === "ios") renderer?.keepVideoLocal?.(video, "ios", globalThis.BILIKARA_IOS_VIDEO_HANDOFF_CONTROL === true);
    if(scene.nativeOutput) {
      BilikaraNativeOutput.attach(video,scene.videoUrl,{period:scene.nativeOutputPeriod,error:()=>setError(t('controller.outputVideoFailed'),'controller.outputVideoFailed')})
        .then(release=>{if(state.video===video)video.bilikaraNativeOutputRelease=release;else release();});
    } else video.src=scene.videoUrl;
    video.addEventListener("loadedmetadata", () => syncVideoAspect(video));
    video.addEventListener("resize", () => syncVideoAspect(video));
    video.addEventListener("loadedmetadata", applyClock);
    video.addEventListener("canplay", applyClock);
    video.addEventListener("playing", () => { if (state.video === video) setError(""); });
    video.addEventListener("seeked", () => finishClockSeek(video));
    // The Host has already said why this song shows no picture.
    video.addEventListener("error", () => {
      if (state.video === video && state.scene?.displayMetadata?.cacheStatus !== "failed") {
        setError(t("controller.outputVideoFailed"), "controller.outputVideoFailed");
      }
    });
    state.video = video;
    preserveOverlayAndReplace(video);
    observeVideoGeometry(video);
    renderOverlay();
    applyClock();
  }

  function handleMasterMessage(candidate) {
    if (
      candidate?.type !== "master-state"
      || !sync?.acceptsEnvelope(state.lastMasterEnvelope, candidate)
    ) {
      return;
    }
    if (state.failedClosed || candidate.payload?.scene?.generation !== state.session?.generation) return;
    state.lastMasterEnvelope = candidate;
    state.lastMasterAt = Date.now();
    const nextScene = sceneApi?.normalizePresentationScene(candidate.payload?.scene);
    const nextClock = sync.normalizeClock(candidate.payload?.clock);
    if (!nextScene || nextScene.generation !== state.session?.generation) return;
    const language = ["zh", "en", "ja"].includes(candidate.payload?.language) ? candidate.payload.language : "zh";
    const languageChanged = language !== state.language;
    if (languageChanged) applyLanguage(candidate.payload?.language);
    const remoteAccessKey = JSON.stringify([language, candidate.payload?.remoteAccess]);
    if (remoteAccessKey !== state.remoteAccessKey) {
      state.remoteAccessKey = remoteAccessKey;
      renderRemoteAccess(candidate.payload?.remoteAccess);
      // An address that went away or changed takes its invitation with it.
      renderIdleInvite();
    }
    const internetRemoteKey = JSON.stringify([language, candidate.payload?.internetRemote]);
    if (internetRemoteKey !== state.internetRemoteKey) {
      state.internetRemoteKey = internetRemoteKey;
      renderInternetRemote(candidate.payload?.internetRemote);
    }
    const hostRemoteMenuVisible = candidate.payload?.remoteMenuVisible === true;
    if (androidDisplay && state.hostRemoteMenuVisible !== hostRemoteMenuVisible) {
      // Follow explicit Host toggles. A replay or an address refresh must not
      // reopen a panel that was dismissed on this Audience.
      state.hostRemoteMenuVisible = hostRemoteMenuVisible;
      setRemoteQrPinned(hostRemoteMenuVisible);
    }
    const shouldMount = !state.scene
      || nextScene.currentItemIdentity !== state.scene.currentItemIdentity
      || nextScene.videoUrl !== state.scene.videoUrl
      || Boolean(nextScene.nativeSurface) !== Boolean(state.scene.nativeSurface)
      || nextScene.nativeOutputPeriod !== state.scene.nativeOutputPeriod;
    const sceneKey = JSON.stringify(nextScene);
    const sceneChanged = sceneKey !== state.sceneKey;
    // Drift caused by a stalled master is not a fresh user seek. Only a new
    // seek/pause target may bypass the decoder's correction cooldown.
    if (!state.clock || state.clock.itemIdentity !== nextClock.itemIdentity
      || (nextClock.seeking && !state.clock.seeking)
      || ((nextClock.paused || nextClock.seeking)
        && Math.abs(sync.predictedMediaTime(state.clock, nextClock.sampledAt) - nextClock.mediaTime)
          > sync.hardSyncThresholdSeconds)) state.forceClockSeek = true;
    state.scene = nextScene;
    state.sceneKey = sceneKey;
    state.clock = nextClock;
    if (sceneChanged && nextScene.displayMetadata.cacheStatus === "failed"
      && elements.error.dataset.i18n === "controller.outputVideoFailed") setError("");
    const requestNoticeKey = JSON.stringify([language, candidate.payload?.incomingRequest]);
    if (requestNoticeKey !== state.requestNoticeKey) {
      state.requestNoticeKey = requestNoticeKey;
      requestNotice.show(candidate.payload?.incomingRequest);
    }
    const actionFeedbackKey = JSON.stringify([language, candidate.payload?.actionFeedback]);
    if (actionFeedbackKey !== state.actionFeedbackKey) {
      state.actionFeedbackKey = actionFeedbackKey;
      actionFeedback.show(candidate.payload?.actionFeedback);
    }
    if (shouldMount) {
      mountScene(nextScene);
    } else {
      if (sceneChanged) {
        document.documentElement.dataset.theme = nextScene.theme;
        syncPlaybackAmbience(nextScene);
        updateDocumentTitle(nextScene.title);
        renderOverlay();
      }
      applyClock();
    }
  }

  function revealCursor() {
    document.body.classList.remove("is-cursor-hidden");
    if (state.cursorHideTimer) window.clearTimeout(state.cursorHideTimer);
    state.cursorHideTimer = window.setTimeout(() => {
      state.cursorHideTimer = null;
      document.body.classList.add("is-cursor-hidden");
    }, cursorHideDelayMs);
  }

  async function start() {
    await loadTranslations();
    renderRemoteAccess(null);
    renderInternetRemote(null);
    if (
      typeof invoke !== "function"
      || typeof listen !== "function"
      || !sceneApi
      || !renderer
      || !sync
      || !Number.isSafeInteger(expectedGeneration)
      || expectedGeneration < 1
    ) {
      failClosed(t("controller.tauriRequired"), "controller.tauriRequired");
      return;
    }
    if (androidDisplay) {
      state.unlisteners.push(await listen("master-state", event => handleMasterMessage(event.payload)));
      state.unlisteners.push(await listen("foreground", () => {
        if (!androidDisplay.isForeground()) state.lastMasterAt = 0;
        applyClock();
      }));
    } else if (typeof BroadcastChannel === "function") {
      state.channel = new BroadcastChannel(sync.channelName);
      state.channel.addEventListener("message", (event) => handleMasterMessage(event.data));
    }
    window.addEventListener("storage", (event) => {
      if (event.key !== sync.storageKey || !event.newValue) return;
      try {
        handleMasterMessage(JSON.parse(event.newValue));
      } catch {
        // Ignore malformed same-origin fallback messages.
      }
    });
    if (!androidDisplay) {
      state.unlisteners.push(await listen("bilikara-presentation-output-state", (event) => {
        handleMasterMessage(event?.payload);
      }));
    }
    state.unlisteners.push(await listen("bilikara-presentation-state", async (event) => {
      const session = applySession(event?.payload?.session);
      try {
        await ensureOutputReady(session);
      } catch (error) {
        failClosed(error?.message || String(error));
      }
    }));
    const session = applySession(await invoke("get_presentation_session"));
    await ensureOutputReady(session);
    postEnvelope("output-ready", { generation: expectedGeneration });
    requestOutputStateUntilReceived();
    window.setInterval(() => {
      applyClock();
      if (state.scene?.overlay?.visible) renderOverlay();
    }, 100);
  }

  window.BilikaraFullscreenControls.bind(elements.outputControl, {
    onEnter: syncExitExpandedWidth,
  });

  elements.exit.addEventListener("pointerdown", (event) => {
    state.lastPointerType = String(event.pointerType || "");
  });

  elements.exit.addEventListener("click", async (event) => {
    const generation = state.session?.generation;
    if (!Number.isSafeInteger(generation) || elements.exit.disabled) return;
    if (activationUsesTouch(event) && !state.remoteQrPinned) {
      setRemoteQrPinned(true);
      return;
    }
    setRemoteQrPinned(false);
    setError("");
    elements.exit.disabled = true;
    elements.exit.setAttribute("aria-busy", "true");
    try {
      applySession(await invoke("deactivate_local_presentation", { generation }));
    } catch (error) {
      setError(error?.message || String(error));
      renderSession();
    } finally {
      elements.exit.removeAttribute("aria-busy");
    }
  });

  elements.remoteUrlLink.addEventListener("click", (event) => {
    event.preventDefault();
    openExternalUrl(elements.remoteUrlLink.href);
  });

  document.addEventListener("click", (event) => {
    if (state.remoteQrPinned && !event.target.closest("#controller-output-control")) {
      setRemoteQrPinned(false);
    }
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && state.remoteQrPinned) {
      setRemoteQrPinned(false);
      elements.exit.focus({ preventScroll: true });
      event.preventDefault();
    }
  });

  ["pointermove", "pointerdown", "keydown"].forEach((eventName) => {
    document.addEventListener(eventName, revealCursor, { passive: true });
  });
  window.addEventListener("pagehide", () => {
    retireVideo();
    if (state.cursorHideTimer) window.clearTimeout(state.cursorHideTimer);
    if (state.outputRequestTimer !== null) window.clearInterval(state.outputRequestTimer);
    state.unlisteners.splice(0).forEach((unlisten) => unlisten?.());
    state.channel?.close();
  });

  revealCursor();
  start().catch((error) => failClosed(error?.message || String(error)));
})();
