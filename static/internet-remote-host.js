// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function installInternetRemoteHost() {
  "use strict";

  const SIGNAL_ORIGIN = "https://rtc.kevinx96.icu";
  const MILLISECONDS_PER_HOUR = 60 * 60 * 1000;
  const DEFAULT_ROOM_LIFETIME_HOURS = 12;
  const MIN_ROOM_LIFETIME_HOURS = 1;
  const MAX_ROOM_LIFETIME_HOURS = 24;
  const transport = window.BilikaraInternetTransport;
  if (!transport) return;

  const diagnosticEvents = [];
  const DIAGNOSTIC_EVENT_LIMIT = 64;
  const iceProvisioning = transport.createIceProvisioning();
  const peerLifecycle = new Map();

  const peers = new Map();
  let measureFrame = null;
  const countSent = frame => measureFrame?.("up", frame);
  const state = {
    mode: "local",
    internetExpanded: false,
    available: typeof RTCPeerConnection !== "undefined",
    busy: false,
    roomOperation: "",
    roomId: "",
    hostToken: "",
    joinToken: "",
    hostPeerId: "",
    expiresAt: 0,
    expired: false,
    password: "",
    lifetimeHours: 0,
    remoteUrl: "",
    qrImage: "",
    qrLoading: false,
    qrError: false,
    roomFailure: false,
    language: "zh",
    socket: null,
    reconnectTimer: null,
    expiryTimer: null,
    roomDeadline: 0,
    stopped: true,
    authFailures: [],
    catalogRequests: [],
    gatchaNetworkRequests: [],
    messages: {},
  };

  let elements = null;

  function diagnosticError(error) {
    const name = String(error?.name || "Error").slice(0, 64);
    const errorCode = ["AbortError", "TimeoutError"].includes(name)
      ? "timeout"
      : name === "TypeError"
        ? "network_error"
        : name.replace(/[^A-Za-z0-9_.-]/gu, "_").toLowerCase() || "error";
    const errorMessage = String(error?.message || error || "unknown error")
      .replace(/https?:\/\/[^\s]+/giu, "[REDACTED_URL]")
      .replace(/[A-Za-z0-9_-]{20,}/gu, "[REDACTED_VALUE]")
      .replace(/[\r\n]+/gu, " ")
      .slice(0, 256);
    return { errorCode, errorMessage };
  }

  function pageOriginClass() {
    const protocol = String(window.location.protocol || "").toLowerCase();
    const hostname = String(window.location.hostname || "").toLowerCase();
    if (protocol === "tauri:" || hostname === "tauri.localhost") return "tauri";
    if (["127.0.0.1", "localhost", "::1", "[::1]"].includes(hostname)) return "loopback";
    if (/^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/u.test(hostname)) return "lan";
    return "other";
  }

  function recordDiagnostic(stage, status, details = {}) {
    const event = {
      timestamp: new Date().toISOString(),
      stage: String(stage || "unknown").slice(0, 64),
      status: String(status || "unknown").slice(0, 32),
      httpStatus: Number.isInteger(details.httpStatus) ? details.httpStatus : null,
      elapsedMs: Number.isFinite(details.elapsedMs) ? Math.max(0, Math.round(details.elapsedMs)) : null,
      peerCount: peers.size,
      originClass: pageOriginClass(),
      errorCode: details.errorCode ? String(details.errorCode).slice(0, 64) : null,
      errorMessage: details.errorMessage ? String(details.errorMessage).slice(0, 256) : null,
      operation: details.operation
        ? String(details.operation).replace(/[^a-z0-9._-]/giu, "_").slice(0, 64)
        : null,
      accepted: typeof details.accepted === "boolean" ? details.accepted : null,
      stale: typeof details.stale === "boolean" ? details.stale : null,
      transport: details.transport || null,
    };
    diagnosticEvents.push(event);
    if (diagnosticEvents.length > DIAGNOSTIC_EVENT_LIMIT) diagnosticEvents.shift();
  }

  window.BilikaraInternetRemoteDiagnostics = Object.freeze({
    getSnapshot() {
      return diagnosticEvents.map((event) => ({
        ...event,
        transport: event.transport ? JSON.parse(JSON.stringify(event.transport)) : null,
      }));
    },
  });

  function tr(key, fallback, values = {}) {
    let message = state.messages[key] || fallback;
    for (const [name, value] of Object.entries(values)) {
      message = message.split(`{${name}}`).join(String(value));
    }
    return message;
  }

  // Several of them read the same to a person; the diagnostics name the one that happened.
  function reportPeerError(kind, error) {
    const cause = transport.errorCopyKey(error.message);
    recordDiagnostic("peer.message", kind, { errorCode: cause });
    setStatus(tr(`transport.${kind}`, kind === "rejected" ? "已断开一台 Remote：{message}" : "没能发送给 Remote：{message}", {message: tr(cause, error.message)}), "bad");
  }

  function setStatus(message, tone = "") {
    elements.status.textContent = message;
    elements.status.classList.toggle("is-good", tone === "good");
    elements.status.classList.toggle("is-error", tone === "bad");
  }

  function notifyAction(message, isError = false) {
    document.dispatchEvent(new CustomEvent("bilikara:internet-remote-feedback", {
      detail: { message, error: Boolean(isError) },
    }));
  }

  function roomBusyLabel() {
    return state.roomOperation === "close"
      ? tr("internetRemote.closing", "关闭中…")
      : tr("internetRemote.creating", "创建中…");
  }

  function roomCreationProblem() {
    if (window.isSecureContext === false || !window.crypto?.subtle) {
      return tr("internetRemote.insecureContext", "当前页面不能使用建房所需的加密功能。请在这台电脑上通过 127.0.0.1 或 localhost 打开 Host 后重试。");
    }
    return state.available ? "" : tr("internetRemote.unavailable", "当前浏览器不支持公网房间");
  }

  function publishInternetRemoteDisplay() {
    const online = state.mode === "internet" && Boolean(state.roomId && !state.expired);
    const active = Boolean(
      online
      && state.roomId
      && state.remoteUrl
      && !state.expired,
    );
    const connectedCount = [...peers.values()].filter((peer) => peer.authorized).length;
    const hint = state.busy ? roomBusyLabel() : !online
      ? tr("internetRemote.localHint", "同一局域网内直接扫码")
      : state.expired
          ? tr("internetRemote.expired", "公网房间已过期，请重建房间")
          : active
            ? tr("internetRemote.createdStatus", "已创建 · 连接 {count}", { count: connectedCount })
            : tr("internetRemote.notCreated", "未创建");
    document.dispatchEvent(new CustomEvent("bilikara:internet-remote-display", {
      detail: {
        mode: online ? "internet" : "local",
        active,
        url: active ? state.remoteUrl : "",
        qr_image: active ? state.qrImage : "",
        qr_error: active && state.qrError,
        password: active ? state.password : "",
        connected_count: active ? connectedCount : 0,
        hint,
      },
    }));
  }

  function render() {
    const creationProblem = roomCreationProblem();
    if (creationProblem) setStatus(creationProblem, "bad");
    const online = state.mode === "internet";
    const fullMenuOpen = elements.settings.classList.contains("is-qr-pinned");
    const roomActive = Boolean(state.roomId && !state.expired);
    const connectedCount = [...peers.values()].filter((peer) => peer.authorized).length;
    const roomResultAvailable = Boolean(roomActive && state.remoteUrl);
    elements.card.classList.toggle(
      "is-local-only-preview",
      !fullMenuOpen && !roomResultAvailable,
    );
    const passwordDraftChanged = roomActive
      && elements.password.value.trim() !== state.password;
    const lifetimeDraftChanged = roomActive
      && Number(elements.duration.value.trim()) !== state.lifetimeHours;
    const draftChanged = passwordDraftChanged || lifetimeDraftChanged;
    elements.settings.classList.toggle("is-internet-mode", online && roomActive);
    elements.settings.classList.toggle("has-active-internet-room", roomResultAvailable);
    const fullInternetContentVisible = fullMenuOpen && state.internetExpanded;
    const compactRoomPreviewVisible = !fullMenuOpen && roomResultAvailable;
    const internetContentVisible = fullInternetContentVisible || compactRoomPreviewVisible;
    elements.disclosure.tabIndex = fullMenuOpen ? 0 : -1;
    elements.disclosure.setAttribute("aria-expanded", String(fullInternetContentVisible));
    elements.internetContent.classList.toggle("hidden", !internetContentVisible);
    elements.internetContent.inert = !fullInternetContentVisible;
    elements.summary.textContent = tr("internetRemote.localEntry", "本地入口");
    elements.publicMeta.textContent = creationProblem && state.available
      ? tr("internetRemote.environmentUnavailable", "当前页面无法建房")
      : !state.available
      ? tr("internetRemote.unavailableShort", "浏览器不支持")
      : state.busy
      ? roomBusyLabel()
      : state.expired
        ? tr("internetRemote.expiredShort", "已过期")
        : roomActive
          ? tr("internetRemote.createdStatus", "已创建 · 连接 {count}", { count: connectedCount })
          : state.roomFailure
            ? tr("internetRemote.createFailedShort", "创建失败")
            : tr("internetRemote.notCreated", "未创建");
    elements.publicMeta.classList.toggle("is-active", roomActive && !state.busy);
    elements.disclosure.classList.toggle("is-active", roomActive && !state.busy);
    elements.publicConnectionCount.textContent = String(roomActive ? connectedCount : 0);
    elements.publicMeta.classList.toggle(
      "is-error",
      !state.busy && (Boolean(creationProblem) || state.expired || state.roomFailure),
    );
    elements.restart.disabled = state.busy || Boolean(creationProblem);
    elements.stop.disabled = state.busy || !roomActive;
    elements.password.disabled = state.busy;
    elements.duration.disabled = state.busy;
    elements.regenerate.disabled = state.busy;
    if (state.busy && state.roomOperation !== "close") elements.restart.setAttribute("aria-busy", "true");
    else elements.restart.removeAttribute("aria-busy");
    if (state.busy && state.roomOperation === "close") elements.stop.setAttribute("aria-busy", "true");
    else elements.stop.removeAttribute("aria-busy");
    elements.restart.textContent = state.busy && state.roomOperation !== "close"
      ? tr("internetRemote.creating", "创建中…")
      : roomActive && draftChanged
        ? tr("internetRemote.rebuildApply", "重建并应用")
        : state.roomId
          ? tr("internetRemote.rebuild", "重建房间")
        : tr("internetRemote.create", "创建房间");
    elements.stop.textContent = state.roomOperation === "close" ? roomBusyLabel() : tr("internetRemote.stop", "关闭房间");
    elements.stop.classList.toggle("hidden", !roomActive && state.roomOperation !== "close");
    elements.room.classList.toggle("hidden", !roomResultAvailable);
    elements.copy.disabled = !roomResultAvailable;
    if (roomResultAvailable) elements.url.href = state.remoteUrl;
    else elements.url.removeAttribute("href");
    elements.url.setAttribute("aria-disabled", String(!roomResultAvailable));
    elements.url.textContent = "";
    const currentPasswordVisible = roomResultAvailable;
    elements.currentPassword.classList.toggle("hidden", !currentPasswordVisible);
    elements.currentPasswordValue.textContent = currentPasswordVisible
      ? state.password
      : "";
    if (state.qrImage && roomResultAvailable) {
      if (elements.qr.getAttribute("src") !== state.qrImage) elements.qr.src = state.qrImage;
      elements.qr.classList.remove("hidden");
      elements.qrPlaceholder.classList.add("hidden");
    } else {
      elements.qr.classList.add("hidden");
      elements.qr.removeAttribute("src");
      elements.qrPlaceholder.textContent = state.qrError
        ? tr("remote.qrFailed", "二维码生成失败，请稍后重试")
        : tr("remote.qrLoading", "正在生成二维码…");
      elements.qrPlaceholder.classList.toggle("hidden", !roomResultAvailable);
    }
    publishInternetRemoteDisplay();
  }

  async function localPost(path, body, timeoutMs = 15_000) {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), timeoutMs);
    try {
      const response = await fetch(path, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
        signal: controller.signal,
      });
      const payload = await response.json();
      if (!response.ok || !payload.ok) {
        const error = new Error(payload.error || `HTTP ${response.status}`);
        error.code = String(payload.code || `http_${response.status}`);
        error.httpStatus = response.status;
        error.payload = payload;
        throw error;
      }
      return payload.data;
    } finally {
      clearTimeout(timeout);
    }
  }

  function signalUrl() {
    return `${SIGNAL_ORIGIN.replace(/^http/u, "ws")}/v1/rooms/${state.roomId}/socket`;
  }

  async function releaseRoom(roomId, hostToken, strict = false) {
    if (!/^[A-Za-z0-9_-]{27}$/u.test(roomId) || !/^[A-Za-z0-9_-]{43}$/u.test(hostToken)) {
      if (strict) throw new Error("invalid_room");
      return;
    }
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 10000);
    try {
      const response = await fetch(`${SIGNAL_ORIGIN}/v1/rooms/${encodeURIComponent(roomId)}`, {
        method: "DELETE", headers: {Authorization: `Bearer ${hostToken}`},
        keepalive: true, redirect: "error", signal: controller.signal,
      });
      if (strict && !response.ok && ![404, 410].includes(response.status)) throw new Error("room_delete_failed");
    } catch (error) {
      if (strict) throw error;
    } finally { clearTimeout(timeout); }
  }

  // A refused control during a cast recovery: only the recovery's identity and
  // classified stage cross to the peer (never the Host's private snapshot), so
  // a public Remote can explain it against its own public snapshot.
  function sanitizedCastRecovery(value) {
    if (!value || typeof value !== "object") return undefined;
    const id = value.id;
    const remaining = value.remaining_ms;
    if (typeof remaining !== "number" || !Number.isSafeInteger(id) || id < 1 || !["recovering", "waiting_network"].includes(value.phase)
      || !Number.isFinite(remaining) || remaining < 0 || remaining > 86_400_000) return undefined;
    return {id, phase: value.phase, remaining_ms: Math.round(remaining), retry_available: value.retry_available === true};
  }

  function sanitizedManualBinding(value) {
    if (!value || typeof value !== "object" || !Array.isArray(value.pages)) return null;
    const pages = value.pages.slice(0, 256).flatMap((entry) => {
      const page = Number(entry?.page);
      const cid = Number(entry?.cid);
      const duration = Number(entry?.duration);
      if (!Number.isSafeInteger(page) || page <= 0
          || !Number.isSafeInteger(cid) || cid <= 0
          || !Number.isFinite(duration) || duration < 0) {
        return [];
      }
      return [{
        page,
        cid,
        duration,
        part: String(entry?.part || "").slice(0, 512),
      }];
    });
    if (!pages.length) return null;
    const requestedPreferredPage = Number(value.preferred_page);
    const preferredPage = pages.some((entry) => entry.page === requestedPreferredPage)
      ? requestedPreferredPage
      : pages[0].page;
    return {
      title: String(value.title || "").slice(0, 512),
      preferred_page: preferredPage,
      pages,
    };
  }

  function sendSignal(to, type, payload) {
    if (state.socket?.readyState !== WebSocket.OPEN) throw new Error("信令连接未就绪");
    state.socket.send(JSON.stringify({ to, type, payload }));
  }

  function capturePeerDiagnostic(peer, stage, failureCode = "") {
    peer.diagnostic.stage(stage);
    if (failureCode) peer.diagnostic.fail(failureCode);
    void peer.diagnostic.capture().then(() => {
      recordDiagnostic("peer.transport", failureCode ? "failed" : stage, {
        errorCode: failureCode || null,
        transport: peer.diagnostic.snapshot(),
      });
    }).catch(() => {});
  }

  function enqueuePeerLifecycle(peer, action, body) {
    const previous = peerLifecycle.get(peer.id);
    // Close follows any in-flight open and precedes a replacement's open.
    // Bound new work; cleanup remains allowed even at the admission limit.
    if (action === "open" && (previous?.pending || 0) >= 16) {
      return Promise.reject(new Error("Remote 连接更新过于频繁"));
    }
    const entry = { pending: (previous?.pending || 0) + 1, tail: null };
    const operation = (previous?.tail || Promise.resolve()).then(async () => {
      if (action === "open") {
        if (peers.get(peer.id) !== peer) return false;
        peer.admissionStarted = true;
      }
      await localPost(`/api/internet-remote/peer/${action}`, body);
      return true;
    });
    entry.tail = operation.catch(() => {});
    peerLifecycle.set(peer.id, entry);
    void entry.tail.then(() => {
      const current = peerLifecycle.get(peer.id);
      if (current === entry) peerLifecycle.delete(peer.id);
      else if (current) current.pending = Math.max(0, current.pending - 1);
    });
    return operation;
  }

  function setPeerDeadline(peer, stage, milliseconds) {
    clearTimeout(peer.deadlineTimer);
    peer.deadlineTimer = setTimeout(() => {
      if (peers.get(peer.id) !== peer || peer.authorized) return;
      const transportFailure = stage === "transport";
      capturePeerDiagnostic(peer, "failed", transportFailure ? "transport_timeout" : "auth_timeout");
      setStatus(transportFailure
        ? tr("internetRemote.transportFailed", "设备连接失败。请检查网络，或换个网络后重试。")
        : tr("internetRemote.authTimeout", "Remote 房间密码验证超时"), "bad");
      closePeer(peer.id, true, peer);
    }, milliseconds);
  }

  async function createPeer(peerId) {
    closePeer(peerId, false);
    const pc = new RTCPeerConnection(iceProvisioning.configuration());
    const peer = {
      id: peerId,
      pc,
      control: null,
      bulk: null,
      decoders: { control: new transport.Decoder(), bulk: new transport.Decoder() },
      authorized: false,
      admissionStarted: false,
      authenticationStarted: false,
      epoch: "",
      authFailures: [],
      messageTimes: [],
      requestTimes: [],
      catalogRequests: [],
      addRequests: [],
      gatchaNetworkRequests: [],
      queuedMessages: 0,
      deadlineTimer: null,
      queues: { control: Promise.resolve(), bulk: Promise.resolve() },
      outbound: { control: Promise.resolve(), bulk: Promise.resolve() },
      pendingState: null,
      lastState: null,
      stateSending: false,
      stateTooLarge: false,
    };
    peer.diagnostic = transport.createConnectionDiagnostics(pc);
    peer.diagnostic.stage("offer");
    peers.set(peerId, peer);
    peer.ice = transport.createIceCandidateExchange(pc, {
      isCurrent: () => peers.get(peerId) === peer,
      sendCandidate: (candidate) => { if (!peer.authorized) sendSignal(peerId, "candidate", candidate); },
      onError: () => {
        capturePeerDiagnostic(peer, "failed", "candidate_exchange_failed");
        closePeer(peerId, true, peer);
      },
    });
    wireChannel(peer, pc.createDataChannel("bilikara-control", { ordered: true }), "control");
    wireChannel(peer, pc.createDataChannel("bilikara-bulk", { ordered: true }), "bulk");
    peer.diagnostic.channels({ control: peer.control, bulk: peer.bulk });
    pc.addEventListener("connectionstatechange", () => {
      if (peers.get(peerId) !== peer) return;
      if (pc.connectionState === "connected") capturePeerDiagnostic(peer, "transport");
      if (["failed", "closed"].includes(pc.connectionState)) {
        capturePeerDiagnostic(peer, "failed", "transport_failed");
        closePeer(peerId, true, peer);
      }
      render();
    });
    try {
      const offer = await pc.createOffer();
      await pc.setLocalDescription(offer);
      await transport.waitForIceGathering(pc);
      if (peers.get(peerId) !== peer) return;
      sendSignal(peerId, "offer", pc.localDescription);
      peer.ice.descriptionSent();
      peer.diagnostic.stage("transport");
      setPeerDeadline(peer, "transport", 20_000);
      render();
    } catch (error) {
      if (peers.get(peerId) !== peer) return;
      closePeer(peerId, true, peer);
      throw error;
    }
  }

  function wireChannel(peer, channel, lane) {
    peer[lane] = channel;
    if (measureFrame) channel.bilikaraFrameSent = countSent;
    channel.addEventListener("message", (event) => {
      if (peers.get(peer.id) !== peer) return;
      measureFrame?.("down", event.data);
      const now = Date.now();
      peer.messageTimes = recentFailures(peer.messageTimes, now);
      let messages;
      try { messages = peer.decoders[lane].consume(event.data); }
      catch (error) {
        reportPeerError("rejected", error);
        closePeer(peer.id, true, peer);
        return;
      }
      if (peer.messageTimes.length + messages.length > 180 || peer.queuedMessages + messages.length > 64) {
        setStatus(tr("transport.rejected", "已断开一台 Remote：{message}", {message: tr("internetRemote.tooManyOperations", "操作过于频繁，请稍后再试")}), "bad");
        closePeer(peer.id, true, peer);
        return;
      }
      peer.messageTimes.push(...messages.map(() => now));
      const queued = [];
      try {
        for (const message of messages) {
          if (lane === "control" && message?.type === "ping") {
            transport.send(peer.control, { type: "pong", at: message.at });
          } else {
            queued.push(message);
          }
        }
      } catch (error) {
        reportPeerError("rejected", error);
        closePeer(peer.id, true, peer);
        return;
      }
      if (!queued.length) return;
      peer.queuedMessages += queued.length;
      peer.queues[lane] = peer.queues[lane].then(async () => {
        try {
          for (const message of queued) await handlePeerMessage(peer, lane, message);
        } finally {
          peer.queuedMessages -= queued.length;
        }
      }).catch((error) => {
        if (peers.get(peer.id) !== peer) return;
        reportPeerError("rejected", error);
        closePeer(peer.id, true, peer);
      });
    });
    channel.addEventListener("open", () => {
      if (peers.get(peer.id) !== peer) return;
      if (!peer.authenticationStarted && peer.control?.readyState === "open" && peer.bulk?.readyState === "open") {
        peer.authenticationStarted = true;
        capturePeerDiagnostic(peer, "authentication");
        setPeerDeadline(peer, "authentication", 10_000);
        transport.send(peer.control, { type: "auth.required" });
      }
      render();
    });
    channel.addEventListener("close", () => {
      if (peers.get(peer.id) === peer) closePeer(peer.id, true, peer);
    });
  }

  function recentFailures(values, now = Date.now()) {
    return values.filter((value) => now - value < 60_000);
  }

  function sendPeer(peer, lane, message, request) {
    // Bound the public display view before queueing or sending any frame.
    try { message = transport.prepareDisplayMessage(message, request); }
    catch (error) { return Promise.reject(error); }
    const operation = peer.outbound[lane].then(async () => {
      if (peers.get(peer.id) !== peer || peer[lane]?.readyState !== "open") return;
      await transport.waitForBufferedAmount(peer[lane]);
      if (peers.get(peer.id) === peer && peer[lane]?.readyState === "open") {
        await transport.send(peer[lane], message, { buffered: true });
      }
    });
    peer.outbound[lane] = operation.catch(() => {});
    return operation;
  }

  function sizeFailure(envelope = {}, completed = false, code = "internet_remote_message_too_large") {
    return {
      type: "response",
      request_id: String(envelope.id || "").slice(0, 96),
      sequence: Number(envelope.seq || 0),
      accepted: false,
      stale: false,
      code,
      limit_bytes: transport.maxMessageBytes,
      completed,
      error: code === "internet_remote_source_list_incomplete"
        ? "来源目录过长，公网版无法完整编辑。请在 Host 或本地 Remote 操作。"
        : completed
        ? "操作已执行，但返回数据超过公网版 512KiB 上限。请在 Host 或本地 Remote 确认结果，不要重复提交。"
        : "公网版不支持传输超过 512KiB 的数据，请在 Host 或本地 Remote 操作。",
    };
  }

  function readOnlyRequest(kind) {
    return kind.startsWith("catalog.") || [
      "state.get", "session.past_names", "stats.summary", "stats.summary.v2", "ktv.status.get", "ktv.authorization.link.get", "connection.health", "gatcha.search", "gatcha.browse",
      "gatcha.favlist_browse", "gatcha.pool_config_get", "gatcha.candidate",
      "gatcha.uid_preview", "gatcha.favlist_preview",
    ].includes(kind);
  }

  function admitRequest(peer, kind, now = Date.now()) {
    peer.requestTimes = recentFailures(peer.requestTimes, now);
    if (peer.requestTimes.length >= 120) throw new Error("操作过于频繁，请稍后再试");
    peer.requestTimes.push(now);
    if ([
      "catalog.search",
      "catalog.browse",
      "catalog.category_browse",
      "catalog.song_detail",
      "gatcha.search",
      "gatcha.browse",
      "gatcha.favlist_browse",
      "gatcha.pool_config_get",
      "gatcha.candidate",
    ].includes(kind)) {
      peer.catalogRequests = recentFailures(peer.catalogRequests, now);
      state.catalogRequests = recentFailures(state.catalogRequests, now);
      if (peer.catalogRequests.length >= 12 || state.catalogRequests.length >= 60) {
        throw new Error("搜索或浏览过于频繁，请稍后再试");
      }
      peer.catalogRequests.push(now);
      state.catalogRequests.push(now);
    }
    if (kind === "playlist.add") {
      peer.addRequests = recentFailures(peer.addRequests, now);
      if (peer.addRequests.length >= 20) throw new Error("点歌过于频繁，请稍后再试");
      peer.addRequests.push(now);
    }
    if ([
      "gatcha.uid_preview",
      "gatcha.uid_add",
      "gatcha.refresh",
      "gatcha.favlist_preview",
      "gatcha.favlist_refresh",
    ].includes(kind)) {
      peer.gatchaNetworkRequests = peer.gatchaNetworkRequests.filter((value) => now - value < 600_000);
      state.gatchaNetworkRequests = state.gatchaNetworkRequests.filter((value) => now - value < 600_000);
      if (peer.gatchaNetworkRequests.length >= 6 || state.gatchaNetworkRequests.length >= 20) {
        throw new Error("拉取过于频繁，请十分钟后再试");
      }
      peer.gatchaNetworkRequests.push(now);
      state.gatchaNetworkRequests.push(now);
    }
  }

  // Reads can answer out of order. The revision tells which state is later, and
  // within one revision the read that began later does. Each phone keeps its own
  // record, so what one of them was sent or refused says nothing about another.
  let stateReads = 0;
  function queueState(peer, remoteState, read, onlyChanges = false) {
    const last = peer.lastState;
    const revision = Number(remoteState.state_revision || 0);
    if (last && last.epoch === state.stateEpoch) {
      if (revision < last.revision || (revision === last.revision && read < last.read)) return;
      // Play/pause, duration and seek observations leave the core revision
      // unchanged; the phone still needs them for its transport controls.
      if (onlyChanges && revision === last.revision
        && !playbackStatusChanged(remoteState.player_status, last.playback)) {
        last.read = read;
        return;
      }
    }
    peer.lastState = {
      epoch: state.stateEpoch, revision, read, playback: playbackStatusBaseline(remoteState.player_status),
    };
    peer.pendingState = remoteState;
    if (peer.stateSending) return;
    peer.stateSending = true;
    void (async () => {
      try {
        while (peer.pendingState && peers.get(peer.id) === peer && peer.authorized) {
          const next = peer.pendingState;
          peer.pendingState = null;
          try {
            await sendPeer(peer, "bulk", { type: "state", data: next });
            peer.stateTooLarge = false;
          } catch (error) {
            if (error.code !== "internet_remote_message_too_large") throw error;
            // Mandatory playback/identity data cannot be clipped. Keep the
            // last usable snapshot and avoid a warning on every progress tick.
            if (!peer.stateTooLarge) await sendPeer(peer, "bulk", sizeFailure());
            peer.stateTooLarge = true;
          }
        }
      } catch (error) {
        if (peers.get(peer.id) !== peer) return;
        reportPeerError("sendFailed", error);
        closePeer(peer.id, true, peer);
      } finally {
        peer.stateSending = false;
      }
    })();
  }

  async function handlePeerMessage(peer, lane, message) {
    if (peers.get(peer.id) !== peer) return;
    if (!message || typeof message !== "object") throw new Error("消息格式无效");
    if (message.type === "ping") {
      transport.send(peer.control, { type: "pong", at: message.at });
      return;
    }
    if (message.type === "auth") {
      if (lane !== "control" || peer.authorized) throw new Error("认证状态无效");
      const now = Date.now();
      peer.authFailures = recentFailures(peer.authFailures, now);
      state.authFailures = recentFailures(state.authFailures, now);
      if (peer.authFailures.length >= 5 || state.authFailures.length >= 20) {
        transport.send(peer.control, { type: "auth.failed", reason: "too_many_attempts" });
        capturePeerDiagnostic(peer, "failed", "auth_throttled");
        closePeer(peer.id, true, peer);
        return;
      }
      const password = String(message.password || "");
      const epoch = String(message.epoch || "");
      if (!/^[A-Za-z0-9_-]{22}$/u.test(epoch) || !transport.constantTimeTextEqual(password, state.password)) {
        peer.authFailures.push(now);
        state.authFailures.push(now);
        transport.send(peer.control, { type: "auth.failed", reason: "wrong_password" });
        capturePeerDiagnostic(peer, "authentication");
        recordDiagnostic("peer.authentication", "rejected", { errorCode: "wrong_password" });
        return;
      }
      peer.diagnostic.stage("runtime_admission");
      try {
        await enqueuePeerLifecycle(peer, "open", {
          peer_id: peer.id,
          epoch,
          profile: "controller",
        });
      } catch {
        if (peers.get(peer.id) !== peer) return;
        capturePeerDiagnostic(peer, "failed", "runtime_admission_failed");
        transport.send(peer.control, { type: "auth.failed", reason: "runtime_admission_failed" });
        closePeer(peer.id, true, peer);
        return;
      }
      if (peers.get(peer.id) !== peer) return;
      peer.epoch = epoch;
      peer.authorized = true;
      clearTimeout(peer.deadlineTimer);
      peer.deadlineTimer = null;
      await sendPeer(peer, "control", { type: "auth.ok" });
      capturePeerDiagnostic(peer, "initial_state");
      await publishState(peer);
      if (peers.get(peer.id) !== peer) return;
      setStatus(tr("internetRemote.running", "公网房间运行中"), "good");
      render();
      return;
    }
    if (!peer.authorized || message.type !== "request" || message.lane !== lane) {
      throw new Error("Remote 尚未认证或通道不匹配");
    }
    const operation = String(message.envelope?.kind || "unknown");
    const dispatchStartedAt = performance.now();
    recordDiagnostic("request.dispatch", "started", { operation });
    if (peer.stateTooLarge && !readOnlyRequest(operation)) {
      await sendPeer(peer, lane, sizeFailure(message.envelope));
      recordDiagnostic("request.dispatch", "completed", {
        operation, accepted: false, stale: false,
        errorCode: "internet_remote_message_too_large",
        elapsedMs: performance.now() - dispatchStartedAt,
      });
      return;
    }
    try {
      admitRequest(peer, operation);
    } catch (error) {
      recordDiagnostic("request.dispatch", "completed", {
        operation,
        accepted: false,
        stale: false,
        errorCode: "internet_remote_rate_limited",
        elapsedMs: performance.now() - dispatchStartedAt,
      });
      await sendPeer(peer, lane, {
        type: "response",
        request_id: String(message.envelope?.id || ""),
        sequence: Number(message.envelope?.seq || 0),
        accepted: false,
        stale: false,
        code: "internet_remote_rate_limited",
        error: error.message,
      });
      return;
    }
    let result;
    try {
      result = await localPost("/api/internet-remote/dispatch", {
        peer_id: peer.id,
        lane,
        message: JSON.stringify(message.envelope),
      }, 300_000);
    } catch (error) {
      if (isFatalProtocolError(error.code)) {
        recordDiagnostic("request.dispatch", "completed", {
          operation,
          accepted: false,
          stale: false,
          errorCode: String(error.code),
          elapsedMs: performance.now() - dispatchStartedAt,
        });
        throw error;
      }
      recordDiagnostic("request.dispatch", "completed", {
        operation,
        accepted: false,
        stale: false,
        errorCode: String(error.code || "internet_remote_request_failed"),
        elapsedMs: performance.now() - dispatchStartedAt,
      });
      await sendPeer(peer, lane, {
        type: "response",
        request_id: String(message.envelope?.id || ""),
        sequence: Number(message.envelope?.seq || 0),
        accepted: false,
        stale: false,
        code: String(error.code || "internet_remote_request_failed"),
        error: String(error.message || "请求失败").slice(0, 256),
        official_url: globalThis.BilikaraContentNotice?.officialUrl(error.payload?.official_url) || undefined,
        binding: sanitizedManualBinding(error.payload?.binding),
        recovery: error.code === "cast_recovering" ? sanitizedCastRecovery(error.payload?.recovery) : undefined,
      });
      return;
    }
    recordDiagnostic("request.dispatch", "completed", {
      operation,
      accepted: result?.accepted !== false,
      stale: Boolean(result?.stale),
      elapsedMs: performance.now() - dispatchStartedAt,
    });
    try {
      await sendPeer(peer, lane, { type: "response", ...result }, message.envelope);
    } catch (error) {
      if (!["internet_remote_message_too_large", "internet_remote_source_list_incomplete"].includes(error.code)) throw error;
      // A mutation may have committed before its result size is known. Do not
      // report it as unexecuted or retry it; return only a bounded explanation.
      await sendPeer(peer, lane, sizeFailure(message.envelope,
        result?.accepted !== false && !readOnlyRequest(operation), error.code));
      recordDiagnostic("request.dispatch", "completed", {
        operation, accepted: result?.accepted !== false, stale: Boolean(result?.stale),
        errorCode: error.code, elapsedMs: performance.now() - dispatchStartedAt,
      });
    }
    if (result?.data?.revision || result?.data?.state?.revision) void publishState();
  }

  function playbackStatusBaseline(status) {
    return status && typeof status === "object" ? {
      playing: Boolean(status.playing),
      duration: Math.round(Number(status.duration_seconds) || 0),
      position: Math.max(0, Number(status.position_seconds) || 0),
      at: performance.now(),
    } : null;
  }

  // A seek is a jump away from the position predicted from the last push.
  function playbackStatusChanged(status, previous) {
    const next = playbackStatusBaseline(status);
    if (!next || !previous) return Boolean(next) !== Boolean(previous);
    const predicted = previous.position + (previous.playing ? (next.at - previous.at) / 1000 : 0);
    return next.playing !== previous.playing
      || next.duration !== previous.duration
      || Math.abs(next.position - predicted) > 2;
  }

  async function localGetKtvEvents() {
    const response=await fetch("/api/ktv/internet-events",{cache:"no-store"});
    const payload=await response.json();
    return response.ok&&payload.ok&&Array.isArray(payload.data)?payload.data:[];
  }
  async function publishState(target = null) {
    // Permission envelopes are private, exact-peer control messages. They are
    // never part of the public snapshot or the signaling channel.
    const read = stateReads += 1;
    const response = await fetch("/api/internet-remote/state", { cache: "no-store" });
    const payload = await response.json();
    if (!response.ok || !payload.ok) return;
    const remoteState = payload.data;
    if (remoteState.capabilities?.ktv_assistance) {
      for (const event of await localGetKtvEvents()) {
        const peer=peers.get(event.peer_id);
        if (!peer?.authorized || peer.epoch!==event.peer_epoch || peer.control?.readyState!=="open" || (target && target!==peer)) continue;
        const signature=JSON.stringify(event.data);
        if (peer.ktvSignature===signature) continue;
        await sendPeer(peer,"control",{type:"ktv",data:event.data});peer.ktvSignature=signature;
      }
    }
    const nextEpoch = typeof remoteState.state_epoch === "string" ? remoteState.state_epoch : "";
    if (state.retiredStateEpochs?.has(nextEpoch) || (state.stateEpoch && !nextEpoch)) return;
    if (nextEpoch && nextEpoch !== state.stateEpoch) {
      if (!state.retiredStateEpochs) state.retiredStateEpochs = new Set();
      if (state.stateEpoch) state.retiredStateEpochs.add(state.stateEpoch);
      state.stateEpoch = nextEpoch;
    }
    for (const peer of target ? [target] : peers.values()) {
      if (peer.authorized && peer.bulk?.readyState === "open") {
        queueState(peer, remoteState, read, !target);
      }
    }
  }

  function closePeer(peerId, evictSignal = true, expectedPeer = null) {
    const peer = peers.get(peerId);
    if (!peer || (expectedPeer && peer !== expectedPeer)) return;
    peers.delete(peerId);
    clearTimeout(peer.deadlineTimer);
    capturePeerDiagnostic(peer, "closed");
    peer.diagnostic.dispose();
    if (evictSignal && state.socket?.readyState === WebSocket.OPEN) {
      try { sendSignal(peerId, "leave", {}); } catch { /* signaling is best effort */ }
    }
    peer.control?.close();
    peer.bulk?.close();
    peer.pc.close();
    if (peer.authorized || peer.admissionStarted) {
      void enqueuePeerLifecycle(peer, "close", { peer_id: peerId }).catch(() => {});
    }
    render();
  }

  let networkGeneration = null;
  let lastNetworkReconnect = -Infinity;

  function scheduleSignalingReconnect(delay, reconnect) {
    clearTimeout(state.reconnectTimer);
    const timer = setTimeout(() => {
      if (state.reconnectTimer !== timer) return;
      state.reconnectTimer = null;
      reconnect();
    }, delay);
    state.reconnectTimer = timer;
  }

  function reconnectForNetworkChange() {
    if (state.stopped || !state.roomId || state.expired) return;
    if (state.roomDeadline && performance.now() >= state.roomDeadline) {
      expireRoom();
      return;
    }
    lastNetworkReconnect = performance.now();
    connectSignaling();
  }

  function syncNetworkGeneration(generation) {
    if (!Number.isSafeInteger(generation) || generation === networkGeneration) return;
    const previous = networkGeneration;
    networkGeneration = generation;
    if (previous === null || state.stopped || !state.roomId || state.expired) return;
    const delay = 3000 - (performance.now() - lastNetworkReconnect);
    if (delay > 0) {
      scheduleSignalingReconnect(Math.ceil(delay), reconnectForNetworkChange);
    } else {
      clearTimeout(state.reconnectTimer);
      state.reconnectTimer = null;
      reconnectForNetworkChange();
    }
  }

  function connectSignaling() {
    if (state.stopped || !state.roomId) return;
    recordDiagnostic("signaling.connect", "started");
    iceProvisioning.reset();
    const socket = new WebSocket(signalUrl(), [
      "bilikara-v1",
      `host.${state.hostToken}.${state.hostPeerId}`,
    ]);
    const previousSocket = state.socket;
    state.socket = socket;
    previousSocket?.close(1000, "Host signaling replaced");
    socket.addEventListener("open", () => {
      if (state.socket !== socket) return;
      recordDiagnostic("signaling.connect", "connected");
      setStatus(tr("internetRemote.waiting", "等待 Remote 加入"), "good");
    });
    socket.addEventListener("message", (event) => {
      if (state.socket !== socket) return;
      let message;
      try { message = JSON.parse(String(event.data)); } catch { return; }
      if (!message || typeof message !== "object" || Array.isArray(message)) return;
      if (message.type === "ice.config" && !Object.hasOwn(message, "from")) {
        try { iceProvisioning.accept(message.payload); }
        catch (error) {
          recordDiagnostic("ice.provision", "failed", { errorCode: error.code || "internet_remote_ice_invalid" });
          setStatus(tr("internetRemote.relayConfigurationFailed", "公网房间的连接设置无效或已过期，请重建房间。"), "bad");
        }
      } else if (message.type === "peer.join" && typeof message.peer_id === "string") {
        createPeer(message.peer_id).catch((error) => {
          if (state.socket !== socket) return;
          recordDiagnostic("peer.transport", "failed", { errorCode: error.code || "offer_failed" });
          setStatus(error.code?.startsWith("internet_remote_ice_")
            ? tr("internetRemote.relayConfigurationFailed", "公网房间的连接设置无效或已过期，请重建房间。")
            : tr("internetRemote.transportFailed", "设备连接失败。请检查网络，或换个网络后重试。"), "bad");
        });
      } else if (message.type === "answer" && typeof message.from === "string") {
        const peer = peers.get(message.from);
        if (peer) peer.ice.setRemoteDescription(message.payload).catch(() => closePeer(message.from, true, peer));
      } else if (message.type === "candidate" && typeof message.from === "string") {
        const peer = peers.get(message.from);
        if (peer) peer.ice.addCandidate(message.payload).catch(() => closePeer(message.from, true, peer));
      }
    });
    socket.addEventListener("close", (event) => {
      if (state.socket !== socket) return;
      recordDiagnostic("signaling.connect", "closed", {
        errorCode: event.code === 1000 ? null : `websocket_${event.code}`,
      });
      state.socket = null;
      if (!state.stopped && event.code !== 4003) {
        scheduleSignalingReconnect(1500, connectSignaling);
      } else if (!state.stopped) {
        expireRoom();
      }
    });
    socket.addEventListener("error", () => {
      if (state.socket !== socket) return;
      recordDiagnostic("signaling.connect", "error", { errorCode: "websocket_error" });
      setStatus(tr("internetRemote.signalingRetry", "公网房间服务暂时断开，正在重连"), "bad");
    });
  }

  function isFatalProtocolError(code) {
    return [
      "invalid_internet_remote_peer_id",
      "invalid_internet_remote_epoch",
      "unknown_internet_remote_peer",
      "internet_remote_message_too_large",
      "malformed_internet_remote_envelope",
      "unsupported_internet_remote_version",
      "invalid_internet_remote_lane",
      "stale_internet_remote_epoch",
      "invalid_internet_remote_sequence",
      "replayed_internet_remote_sequence",
      "invalid_internet_remote_request_id",
      "unknown_internet_remote_request",
      "invalid_internet_remote_request",
      "internet_remote_capability_denied",
    ].includes(String(code || ""));
  }

  // Returns why the code of the present room could not be drawn, if it could not.
  async function drawRoomQr() {
    const { remoteUrl } = state;
    state.qrError = false;
    state.qrLoading = true;
    render();
    let failure = null;
    try {
      const image = String((await localPost("/api/internet-remote/qr", { url: remoteUrl })).image || "");
      if (!image) throw new Error("empty QR response");
      if (state.remoteUrl === remoteUrl) state.qrImage = image;
    } catch (error) {
      failure = diagnosticError(error);
      recordDiagnostic("room.qr", "failed", failure);
    }
    // Another room, or none, has replaced this one meanwhile.
    if (state.remoteUrl !== remoteUrl) return null;
    state.qrError = Boolean(failure);
    state.qrLoading = false;
    render();
    return failure;
  }

  async function startRoom() {
    if (state.busy || roomCreationProblem()) return;
    state.internetExpanded = true;
    const wasRebuild = Boolean(state.roomId);
    const password = elements.password.value.trim();
    if (password.length < 4 || password.length > 32) {
      const message = tr("internetRemote.passwordInvalid", "房间密码需为 4–32 个字符");
      setStatus(message, "bad");
      notifyAction(message, true);
      return;
    }
    const durationValue = elements.duration.value.trim();
    const lifetimeHours = Number(durationValue);
    if (
      !/^\d+$/u.test(durationValue)
      || !Number.isSafeInteger(lifetimeHours)
      || lifetimeHours < MIN_ROOM_LIFETIME_HOURS
      || lifetimeHours > MAX_ROOM_LIFETIME_HOURS
    ) {
      const message = tr("internetRemote.durationInvalid", "房间有效期需为 1–24 个整数小时");
      setStatus(message, "bad");
      notifyAction(message, true);
      return;
    }
    state.busy = true;
    state.roomOperation = "create";
    state.roomFailure = false;
    setStatus("");
    render();
    const startedAt = performance.now();
    let httpStatus = null;
    recordDiagnostic("room.create", "started");
    try {
      await stopRoom(false);
      state.mode = "internet";
      state.password = password;
      state.hostToken = transport.randomBase64Url(32);
      state.joinToken = transport.randomBase64Url(32);
      state.hostPeerId = transport.randomBase64Url(16);
      const controller = new AbortController();
      const timeout = setTimeout(() => controller.abort(), 15_000);
      let response, payload;
      try {
        response = await fetch(`${SIGNAL_ORIGIN}/v1/rooms`, {
          method: "POST",
          signal: controller.signal,
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            host_token_hash: await transport.sha256(state.hostToken),
            join_token_hash: await transport.sha256(state.joinToken),
            lifetime_hours: lifetimeHours,
          }),
        });
        httpStatus = response.status;
        recordDiagnostic("room.create", "response", {
          httpStatus: response.status,
          elapsedMs: performance.now() - startedAt,
        });
        payload = await response.json();
      } finally {
        clearTimeout(timeout);
      }
      if (!response.ok) {
        throw new Error(payload.error === "room_capacity_reached"
          ? tr("internetRemote.capacityReached", "公网房间已达临时上限（10 间），请稍后再试。")
          : payload.error || `HTTP ${response.status}`);
      }
      const createdAt = Number(payload.created_at);
      const expiresAt = Number(payload.expires_at);
      const workerLifetime = expiresAt - createdAt;
      if (
        !/^[A-Za-z0-9_-]{27}$/u.test(String(payload.room_id || ""))
        || !Number.isSafeInteger(createdAt)
        || !Number.isSafeInteger(expiresAt)
        || workerLifetime < (MIN_ROOM_LIFETIME_HOURS * MILLISECONDS_PER_HOUR) - 5_000
        || workerLifetime > (MAX_ROOM_LIFETIME_HOURS * MILLISECONDS_PER_HOUR) + 5_000
      ) throw new Error("invalid signaling response");
      state.roomId = payload.room_id;
      state.expiresAt = expiresAt;
      state.expired = false;
      state.stopped = false;
      state.password = password;
      state.lifetimeHours = lifetimeHours;
      const remoteUrl = `${SIGNAL_ORIGIN}/remote.html#room=${encodeURIComponent(state.roomId)}&join=${encodeURIComponent(state.joinToken)}&expires=${encodeURIComponent(state.expiresAt)}`;
      state.remoteUrl = remoteUrl;
      state.qrImage = "";
      state.roomDeadline = performance.now() + workerLifetime;
      state.expiryTimer = setTimeout(expireRoom, workerLifetime + 1_000);
      recordDiagnostic("room.create", "created", {
        httpStatus: response.status,
        elapsedMs: performance.now() - startedAt,
      });
      connectSignaling();
      const failure = await drawRoomQr();
      if (failure) {
        notifyAction(tr("internetRemote.qrFailed", "房间已创建，但二维码生成失败：{error}", {
          error: failure.errorMessage,
        }), true);
      } else if (state.remoteUrl === remoteUrl) {
        notifyAction(wasRebuild
          ? tr("internetRemote.rebuilt", "公网房间已重建")
          : tr("internetRemote.created", "公网房间已创建"));
      }
    } catch (error) {
      const failure = diagnosticError(error);
      recordDiagnostic("room.create", "failed", {
        ...failure,
        httpStatus,
        elapsedMs: performance.now() - startedAt,
      });
      await stopRoom(false);
      state.roomFailure = true;
      const message = tr("internetRemote.createFailed", "创建失败：{error}", {
        error: httpStatus ? `HTTP ${httpStatus} · ${failure.errorMessage}`
          : ["TimeoutError", "AbortError"].includes(error.name)
            ? tr("internetRemote.createTimeout", "公网房间服务响应超时，请稍后重试。")
            : error.name === "TypeError"
              ? tr("internetRemote.createNetworkFailed", "无法连接公网房间服务，请检查网络、代理或 DNS。浏览器未提供更具体原因。")
              : failure.errorMessage,
      });
      setStatus(message, "bad");
      notifyAction(message, true);
    } finally {
      state.busy = false;
      state.roomOperation = "";
      render();
    }
  }

  function expireRoom() {
    if (!state.roomId || state.expired) return;
    state.expired = true;
    state.stopped = true;
    iceProvisioning.reset();
    state.roomFailure = false;
    clearTimeout(state.reconnectTimer);
    state.socket?.close(1000, "room expired");
    state.socket = null;
    for (const peerId of [...peers.keys()]) closePeer(peerId);
    setStatus(tr("internetRemote.expired", "公网房间已过期，请重建房间"), "bad");
    render();
  }

  async function stopRoom(resetMode = true, strict = false) {
    const roomId = state.roomId;
    const hostToken = state.hostToken;
    if (strict && roomId) await releaseRoom(roomId, hostToken, true);
    lastNetworkReconnect = -Infinity;
    state.stopped = true;
    iceProvisioning.reset();
    clearTimeout(state.reconnectTimer);
    clearTimeout(state.expiryTimer);
    state.reconnectTimer = null;
    state.expiryTimer = null;
    state.socket?.close(1000, "Host stopped Internet Remote");
    state.socket = null;
    for (const peerId of [...peers.keys()]) closePeer(peerId);
    state.roomId = "";
    state.hostToken = "";
    state.joinToken = "";
    state.hostPeerId = "";
    state.expiresAt = 0;
    state.roomDeadline = 0;
    state.expired = false;
    state.password = "";
    state.lifetimeHours = 0;
    state.remoteUrl = "";
    state.qrImage = "";
    state.qrLoading = false;
    state.qrError = false;
    state.roomFailure = false;
    if (resetMode) state.mode = "local";
    setStatus("");
    render();
    if (!strict) await releaseRoom(roomId, hostToken);
  }

  window.BilikaraInternetRemoteHost = {
    syncNetworkGeneration,
    measureFrames(observer) {
      measureFrame = observer;
      for (const peer of peers.values()) {
        for (const channel of [peer.control, peer.bulk]) {
          if (channel) channel.bilikaraFrameSent = observer ? countSent : null;
        }
      }
    },
    ownsInvitation: url => Boolean(state.roomId && ["/remote", "/remote.html"].some(path =>
      url.startsWith(`${SIGNAL_ORIGIN}${path}#room=${state.roomId}&`))),
    async stop() {
      if (state.busy) throw new Error("room_busy");
      if (!state.roomId) return;
      state.busy = true;
      state.roomOperation = "close";
      try { await stopRoom(true, true); }
      finally { state.busy = false; state.roomOperation = ""; render(); }
    },
  };

  async function stopInternetRoom() {
    if (state.busy || !state.roomId) return;
    state.busy = true;
    state.roomOperation = "close";
    render();
    try {
      await stopRoom(true);
      notifyAction(tr("internetRemote.closed", "公网房间已关闭"));
    } finally {
      state.busy = false;
      state.roomOperation = "";
      render();
    }
  }

  function initialize() {
    elements = {
      settings: document.getElementById("remote-mini-control"),
      toggle: document.getElementById("remote-mini-trigger"),
      panel: document.getElementById("remote-mini-popover"),
      card: document.querySelector("#remote-mini-popover .remote-access-card"),
      disclosureRow: document.getElementById("internet-remote-public-row"),
      disclosure: document.getElementById("internet-remote-disclosure"),
      internetContent: document.getElementById("internet-remote-internet-content"),
      summary: document.getElementById("internet-remote-summary"),
      publicMeta: document.getElementById("internet-remote-public-meta"),
      publicConnectionCount: document.getElementById("internet-remote-public-connection-count"),
      modeDescription: document.getElementById("internet-remote-mode-description"),
      password: document.getElementById("internet-remote-password"),
      duration: document.getElementById("internet-remote-duration"),
      regenerate: document.getElementById("internet-remote-regenerate"),
      restart: document.getElementById("internet-remote-restart"),
      stop: document.getElementById("internet-remote-stop"),
      room: document.getElementById("internet-remote-room"),
      qr: document.getElementById("internet-remote-qr"),
      qrPlaceholder: document.getElementById("internet-remote-qr-placeholder"),
      url: document.getElementById("internet-remote-url"),
      currentPassword: document.getElementById("internet-remote-current-password"),
      currentPasswordValue: document.getElementById("internet-remote-current-password-value"),
      copy: document.getElementById("internet-remote-copy-link"),
      status: document.getElementById("internet-remote-status"),
    };
    if (Object.values(elements).some((element) => !element)) return;
    elements.password.value = String(crypto.getRandomValues(new Uint32Array(1))[0] % 1_000_000).padStart(6, "0");
    elements.duration.value = String(DEFAULT_ROOM_LIFETIME_HOURS);
    elements.disclosureRow.addEventListener("click", (event) => {
      if (
        !elements.settings.classList.contains("is-qr-pinned")
        || event.target.closest(".cache-advanced-info")
      ) return;
      state.internetExpanded = !state.internetExpanded;
      render();
    });
    elements.restart.addEventListener("click", () => void startRoom());
    elements.stop.addEventListener("click", () => void stopInternetRoom());
    elements.regenerate.addEventListener("click", () => {
      elements.password.value = String(crypto.getRandomValues(new Uint32Array(1))[0] % 1_000_000).padStart(6, "0");
      render();
    });
    elements.password.addEventListener("input", render);
    elements.duration.addEventListener("input", render);
    for (const field of [elements.password, elements.duration]) {
      field.addEventListener("keydown", event => {
        if (event.key !== "Enter" || event.isComposing || event.repeat) return;
        event.preventDefault();
        if (!elements.restart.disabled) elements.restart.click();
      });
    }
    const events = new EventSource("/api/events");
    events.addEventListener("state", () => {
      if (state.mode === "internet") void publishState();
    });
    window.addEventListener("beforeunload", () => void stopRoom(false));
    setStatus(state.available
      ? ""
      : tr("internetRemote.unavailable", "当前浏览器不支持公网房间"), state.available ? "" : "bad");
    render();
  }

  document.addEventListener("bilikara:i18n", (event) => {
    if (event.detail?.messages && typeof event.detail.messages === "object") {
      state.messages = event.detail.messages;
      state.language = ["zh", "en", "ja"].includes(event.detail?.language)
        ? event.detail.language
        : "zh";
      if (elements) {
        // Keep a failed request's detailed cause until the next attempt.
        if (!state.roomFailure) {
          setStatus(state.available
            ? state.expired
              ? tr("internetRemote.expired", "公网房间已过期，请重建房间")
              : ""
            : tr("internetRemote.unavailable", "当前浏览器不支持公网房间"), state.available ? "" : "bad");
        }
        render();
      }
    }
  });

  document.addEventListener("bilikara:remote-access-menu", (event) => {
    state.internetExpanded = Boolean(event.detail?.expanded);
    // Opening the menu draws a code again that could not be drawn.
    if (state.internetExpanded && state.qrError && !state.qrLoading && !state.expired) void drawRoomQr();
    if (elements) render();
  });

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", initialize);
  else initialize();
})();
