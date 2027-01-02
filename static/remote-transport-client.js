// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function installBilikaraRemoteTransport(global) {
  "use strict";

  const nativeFetch = global.fetch.bind(global);
  // Reading the property throws where the browser refuses storage to the page.
  // The room then lives in this document alone.
  let localStorage;
  try { localStorage = global.localStorage; } catch { /* refused */ }
  if (!localStorage) localStorage = { length: 0, key: () => null, getItem: () => null, setItem() {}, removeItem() {} };
  const fragment = new URLSearchParams(global.location.hash.slice(1));
  const roomId = fragment.get("room") || "";
  const joinToken = fragment.get("join") || "";
  const internetMode = Boolean(roomId || joinToken);
  const lowLevel = global.BilikaraInternetTransport;
  const iceProvisioning = lowLevel?.createIceProvisioning();
  const identityStorageKey = "bilikara.internetRemote.identity.v1";
  const identityUserStorageKey = `${identityStorageKey}.${roomId}.userId`;
  const heartbeatIntervalMs = 2_000;
  const heartbeatTimeoutMs = 8_000;
  const FIRST_JOIN_RETRY_LIMIT = 3;
  const RECOVERY_LIMIT_MS = 15 * 60_000;
  const expiresAt = Number(fragment.get("expires"));
  const roomDeadline = Number.isFinite(expiresAt) && fragment.has("expires") ? expiresAt : Infinity;
  const roomPrefix = "bilikara.internetRemote.room.";
  const roomKey = roomPrefix + roomId;
  const maxRoomAge = 24 * 60 * 60_000;
  let savedRoom = null;
  let credentialTimer;
  // Sweep even when the URL has no invitation. A discarded document cannot run its expiry timer.
  for (let i = localStorage.length - 1; i >= 0; i--) {
    const key = localStorage.key(i);
    if (!key?.startsWith(roomPrefix)) continue;
    let entry;
    try { entry = JSON.parse(localStorage.getItem(key)); } catch { /* retire malformed records */ }
    if (!(entry?.expires > Date.now() && entry.expires <= Date.now() + maxRoomAge)
      || typeof entry.password !== "string" || entry.password.length < 4 || entry.password.length > 32) {
      localStorage.removeItem(key);
    } else if (key === roomKey && roomDeadline > Date.now()) {
      savedRoom = entry;
    }
  }
  // Unlike peerRecovering (duplicate close events for one peer), this budget spans offers and sockets.
  let recoveryStartedAt = null;
  let hasBeenReady = false;
  let autoRetryStopped = false;
  let retryOnForeground = false;
  let lastForeground = -Infinity;
  let foregroundDeadline = null;
  let foregroundPing = null;
  const playlistAddRequestTimeoutMs = 60_000;
  const legacyCategoryTagLimit = 10;
  // Statistics errors keep the status the Host's HTTP route gives them.
  const statsErrorStatus = { invalid_stats_query: 400, stats_forbidden: 403, access_changed: 409,
    stats_upgrade_required: 426, account_unavailable: 503, stats_unavailable: 503 };

  function jsonResponse(payload, status = 200) {
    return new Response(JSON.stringify(payload), {
      status,
      headers: { "Content-Type": "application/json; charset=utf-8" },
    });
  }

  function localApi() {
    return Object.freeze({
      mode: "local",
      ready: () => Promise.resolve(),
      fetch: nativeFetch,
      createStateSource: (url) => new global.EventSource(url),
      disconnect: () => {},
      isSupported: () => true,
    });
  }

  if (!internetMode) {
    global.BilikaraRemoteTransport = localApi();
    return;
  }

  const listeners = new Set();
  const peerId = loadPeerId();
  // Independent of the signaling peer id and the user's shared identity.
  // Only an authenticated control channel ever carries this document's proof.
  const ktvPageKey = lowLevel?.randomBase64Url(32);
  let ktvConnection = null, ktvSequence = 0, ktvBound = false;
  let pendingKtvFrame = null, ktvBinding = null;
  const state = {
    socket: null,
    peer: null,
    ice: null,
    control: null,
    bulk: null,
    decoders: null,
    epoch: "",
    sequences: { control: 0, bulk: 0 },
    pending: new Map(),
    limitedNotices: new Map(),
    revisionMutationTail: Promise.resolve(),
    remoteState: null,
    categoryTagLimit: legacyCategoryTagLimit,
    identity: localStorage.getItem(identityStorageKey) || "",
    identityUserId: localStorage.getItem(identityUserStorageKey) || "",
    password: savedRoom?.password || "",
    authorized: false,
    sessionReady: false,
    peerRecovering: false,
    authSent: false,
    handshakeTimer: null,
    signalingCloseTimer: null,
    invitationExpiryTimer: null,
    diagnostic: null,
    lastDiagnostic: null,
    reconnectAttempts: 0,
    reconnectTimer: null,
    disconnectedTimer: null,
    heartbeatTimer: null,
    lastPongAt: 0,
    heartbeatProbeAt: 0,
    heartbeatLastTickAt: 0,
    readyPromise: null,
    readyResolve: null,
    overlay: null,
    identityInput: null,
    passwordInput: null,
    connectButton: null,
    translate: null,
    translateRoot: null,
    connectionMessage: "",
    connectionIsError: false,
  };
  const androidRoom = global.location.origin === "https://rtc.kevinx96.icu"
    && typeof global.BilikaraRemoteMode?.postMessage === "function"
    && document.documentElement.dataset.webviewMode !== "legacy"
    && !/(?:Chrome|Chromium)\/83\./.test(navigator.userAgent);
  const notifyAndroid = action => global.BilikaraRemoteMode.postMessage(JSON.stringify({action}));
  if (androidRoom) global.history.replaceState(global.history.state, "", global.location.pathname);
  const turnBridge = androidRoom && typeof global.BilikaraRoomTurn?.postMessage === "function" && global.BilikaraRoomTurn;
  let turnId = 0, turnInUse = false, turnReply = null;
  if (turnBridge) turnBridge.onmessage = event => {
    let message;
    try { message = JSON.parse(event.data); } catch { return; }
    if (message.id === turnId && turnReply) turnReply(message.ok === true);
  };
  function releaseTurn() {
    if (!turnInUse) return;
    turnReply?.(false);
    turnInUse = false;
    turnBridge.postMessage(JSON.stringify({room:roomId, id:++turnId, urls:[]}));
  }
  function prepareTurn(configuration) {
    if (!turnBridge) return null;
    // configuration() is a defensive copy from the current authenticated
    // service socket. Never send credentials, candidates or peer messages.
    const urls = configuration.iceServers.flatMap(server => [].concat(server.urls))
      .filter(url => url.startsWith("turns:") || url.startsWith("turn:") && url.endsWith("?transport=tcp"));
    if (!urls.length) return null;
    turnInUse = true;
    return new Promise(resolve => {
      const timeout = setTimeout(() => turnReply?.(false), 8000);
      turnReply = ok => { clearTimeout(timeout); turnReply = null; resolve(ok); };
      turnBridge.postMessage(JSON.stringify({room:roomId, id:++turnId, urls}));
    });
  }
  let joinDeadline = null;
  let joining = false;
  function armJoinDeadline() {
    if (!joining || recoveryStartedAt !== null || (androidRoom && document.hidden) || joinDeadline !== null) return;
    const timer = setTimeout(() => {
      if (joinDeadline === timer && withinBudget()) {
        fail(Object.assign(new Error("设备连接超时。网络可能限制直连，请联系房间管理员检查中继配置。"), {code:"transport_timeout"}));
      }
    }, Math.min(65_000, remainingBudget()));
    joinDeadline = timer;
  }
  let leavingRoom = false;

  function forgetRoom() {
    clearTimeout(credentialTimer);
    savedRoom = null;
    localStorage.removeItem(roomKey);
  }

  function expireRoom() {
    forgetRoom();
    state.password = "";
    if (state.passwordInput) state.passwordInput.value = "";
    if (!state.sessionReady) fail(Object.assign(new Error("房间已过期，请向 Host 获取新链接。"), {code:"room_expired"}));
  }

  function armCredentialExpiry() {
    clearTimeout(credentialTimer);
    const record = savedRoom;
    if (record) credentialTimer = setTimeout(() => {
      if (savedRoom === record) expireRoom();
    }, Math.max(0, record.expires - Date.now()));
  }

  function rememberRoom() {
    if (!Number.isFinite(roomDeadline) || !state.password) return;
    const expires = Math.min(roomDeadline, savedRoom?.expires ?? Date.now() + maxRoomAge);
    savedRoom = {password:state.password, expires, generation:state.remoteState?.session_generation ?? 0};
    localStorage.setItem(roomKey, JSON.stringify(savedRoom));
    clearTimeout(credentialTimer);
    if (!state.invitationExpiryTimer || expires < roomDeadline) {
      armCredentialExpiry();
    }
  }

  function clearForegroundWindow() {
    clearTimeout(foregroundDeadline);
    foregroundDeadline = null;
  }

  function startForegroundWindow() {
    if (foregroundDeadline !== null) return;
    foregroundDeadline = setTimeout(() => {
      if (!state.sessionReady) fail(Object.assign(new Error("Host 不在线。"), {code:"host_offline"}));
    }, 30_000);
  }

  function loadPeerId() {
    // Each document/tab is a separate authenticated transport endpoint.
    // Shared username storage must never cause two tabs to replace one peer.
    return lowLevel?.randomBase64Url(16) || "";
  }

  function ensureReadyPromise() {
    if (!state.readyPromise) {
      state.readyPromise = new Promise((resolve) => {
        state.readyResolve = resolve;
      });
    }
    return state.readyPromise;
  }

  // Exact messages owned by this adapter; unknown server/native details remain verbatim.
  const connectionMessageKeys = Object.freeze({
    "请输入用户名和 4–32 位房间密码。": "internetRemote.joinRequired",
    "当前浏览器不支持此公网连接。": "internetRemote.unavailable",
    "房间链接无效，请重新扫描 Host 二维码。": "internetRemote.invalidLink",
    "房间不存在或已关闭，请向 Host 获取新码。": "remoteMode.missingRoom",
    "正在连接…": "remote.connectionConnecting",
    "正在重新连接…": "remote.connectionReconnecting",
    "等待 Host…": "internetRemote.waitingForHost",
    "正在建立设备连接…": "internetRemote.connectingTransport",
    "正在同步状态和身份…": "internetRemote.synchronizing",
    "设备连接超时。网络可能限制直连，请联系房间管理员检查中继配置。": "internetRemote.transportTimeout",
    "设备连接失败。请检查网络和房间中继配置。": "internetRemote.transportFailed",
    "Host 未能接纳此设备，请重新连接。": "internetRemote.admissionFailed",
    "房间已过期，请向 Host 获取新链接。": "internetRemote.roomExpired",
    "连接配置无效，请联系房间管理员。": "internetRemote.iceInvalid",
    "中继凭据已过期，请重新连接。": "internetRemote.iceExpired",
    "房间密码验证超时，请重新连接。": "internetRemote.authStageTimeout",
    "Host 不在线。": "internetRemote.hostOffline",
    "信令暂时不可用。": "internetRemote.signalingUnavailable",
    "正在认证…": "internetRemote.authenticating",
    "尝试过多，请一分钟后再试。": "internetRemote.tooManyAttempts",
    "房间密码错误。": "internetRemote.wrongPassword",
    "Host 已开始新的场次，请重新扫码。": "remote.resumeNewSession",
    "连接失败": "internetRemote.connectionFailed",
    "无法自动恢复连接，请重新连接。": "internetRemote.reconnectFailed",
    "Host 响应超时": "internetRemote.hostTimeout",
    "连接已重置": "internetRemote.connectionReset",
    "尚未连接 Host": "internetRemote.notConnected",
    "信令未连接": "internetRemote.signalingNotConnected",
  });

  function translatedCopy(key, fallback) {
    const translated = state.translate?.(key);
    return translated && translated !== key ? translated : fallback;
  }

  function operationFailure(code, { completed = false, limitBytes = lowLevel.maxMessageBytes } = {}) {
    const key = code === "internet_remote_unavailable" ? "internetRemote.operationUnavailable"
      : code === "internet_remote_source_list_incomplete"
        ? completed ? "internetRemote.sourceResultIncomplete" : "internetRemote.sourceListIncomplete"
      : completed ? "internetRemote.resultTooLarge" : "internetRemote.messageTooLarge";
    const fallback = code === "internet_remote_unavailable" ? "公网版不支持此功能，请在 Host 或本地 Remote 操作。"
      : code === "internet_remote_source_list_incomplete"
        ? completed ? "操作已执行，但公网版无法完整显示来源配置。请在 Host 或本地 Remote 确认，不要重复提交。"
          : "来源目录过长，公网版无法完整编辑。请在 Host 或本地 Remote 操作。"
      : completed ? "操作已执行，但返回数据超过公网版 {limit}KiB 上限。请在 Host 或本地 Remote 确认结果，不要重复提交。"
        : "公网版不支持传输超过 {limit}KiB 的数据，请在 Host 或本地 Remote 操作。";
    return translatedCopy(key, fallback).replaceAll("{limit}", String(limitBytes / 1024));
  }

  function notifyOperation(message, isError = true) {
    global.dispatchEvent(new CustomEvent("remote-operation-message", {
      detail: { message, isError },
    }));
  }

  function notifyListLimits(data, scope, context = "") {
    const labels = {playlist:["internetRemote.queueList", "待播列表"], history:["internetRemote.historyList", "播放历史"],
      items:["internetRemote.resultsList", "浏览结果"]};
    const known = new Set([...Object.keys(labels), "owners", "folders", "uid_options", "favlist_folder_options",
      "tags", "tag45s", "excluded_uids", "excluded_favlist_folders", "selected_folder_ids", "uids"]);
    const rows = Object.entries(data?.public_list_limits || {}).filter(([key, value]) => known.has(key)
      && Number.isSafeInteger(value?.total) && Number.isSafeInteger(value?.shown)
      && value.shown >= 0 && value.shown < value.total && Array.isArray(data[key])
      && data[key].length === value.shown);
    const signature = rows.map(([key]) => key).sort().join(",");
    // Counts/progress change often; notify once for the same incomplete view.
    // Read scopes are bounded by RPC kind, and offsets do not create new toasts.
    const previous = state.limitedNotices.get(scope);
    if (!signature) { state.limitedNotices.delete(scope); return; }
    if (previous?.signature === signature && previous.context === context) return;
    state.limitedNotices.set(scope, {signature,context});
    const page = rows.length === 1 && rows[0][0] === "items" && rows[0][1].paged === true;
    const key = page ? "internetRemote.pageLimited" : "internetRemote.listsLimited";
    const fallback = page ? "本页内容较多，公网版显示 {shown}/{total} 条，可继续翻页。"
      : "公网长列表仅显示部分内容（{lists}）。完整列表请在 Host 或本地 Remote 查看。";
    const lists = rows.map(([name, value]) => {
      const [label, text] = labels[name] || ["internetRemote.sourceList", "来源目录"];
      return `${translatedCopy(label, text)} ${value.shown}/${value.total}`;
    }).join(document.documentElement?.lang === "en" ? ", " : "、");
    notifyOperation(translatedCopy(key, fallback).replaceAll("{lists}", lists)
      .replaceAll("{shown}", String(rows[0][1].shown)).replaceAll("{total}", String(rows[0][1].total)), false);
  }

  function renderConnectionCopy() {
    const raw = state.connectionMessage;
    const key = Object.hasOwn(connectionMessageKeys, raw) ? connectionMessageKeys[raw] : lowLevel?.errorCopyKey?.(raw);
    const message = raw === "remote.waitingHost" ? translatedCopy(raw, "正在等待 Host 恢复…（已等待 {n} 分钟）")
      .replace("{n}", String(Math.floor((Date.now() - recoveryStartedAt) / 60_000))) : key ? translatedCopy(key, raw)
        : global.BilikaraPartSelector?.hostMessage?.(raw) || raw;
    const reason = state.overlay?.querySelector?.("[data-room-error]");
    if (reason) {
      reason.hidden = !state.connectionIsError;
      reason.textContent = state.connectionIsError ? message : "";
      const description = state.overlay.querySelector(".remote-identity-description");
      if (description) description.hidden = state.connectionIsError || hasBeenReady || Boolean(savedRoom);
      if (!androidRoom) {
        const rescan = state.overlay.querySelector("[data-browser-rescan]");
        if (state.connectionIsError && !rescan) {
          const button = document.createElement("button");
          button.type = "button";
          button.className = "ghost-button";
          button.dataset.browserRescan = "";
          button.dataset.i18n = "remoteMode.rescan";
          button.textContent = translatedCopy("remoteMode.rescan", "重新扫码");
          button.addEventListener("click", () => global.dispatchEvent(new Event("remote-rescan")));
          state.connectButton.parentElement.appendChild(button);
        } else if (!state.connectionIsError) rescan?.remove();
      }
    }
    if (message) global.dispatchEvent(new CustomEvent("remote-connection-message", {
      detail: { message, isError: state.connectionIsError, recovering: recoveryStartedAt !== null || autoRetryStopped,
        firstJoin: !hasBeenReady },
    }));
    if (state.connectButton) {
      const busy = state.connectButton.hasAttribute("aria-busy") && !state.connectionIsError;
      state.connectButton.dataset.i18n = busy ? "remote.connectionConnecting"
        : state.connectionIsError && (androidRoom || hasBeenReady) ? "remoteMode.retry" : "internetRemote.connect";
      state.connectButton.textContent = translatedCopy(state.connectButton.dataset.i18n, busy ? "正在连接" : "连接");
    }
  }

  function localize(translate, translateRoot) {
    state.translate = translate;
    state.translateRoot = translateRoot;
    renderConnectionCopy();
  }

  function setConnectionStatus(message, isError = false) {
    state.connectionMessage = String(message || "").replace(/(?:\.{3}|·{3})$/u, "…");
    state.connectionIsError = isError;
    renderConnectionCopy();
  }

  // The join gate is a layer of the Remote modal key dispatcher (registered in
  // remote.js); report its showing and hiding so it ranks by opening order.
  function reportJoinLayer() {
    // Pages without the dispatcher (and transport tests) have nothing to report to.
    if (typeof global.remoteModalOpened !== "function" || typeof global.remoteModalClosed !== "function") return;
    const hidden = !state.overlay || state.overlay.classList.contains("hidden");
    (hidden ? global.remoteModalClosed : global.remoteModalOpened)("internetJoin");
  }

  function ensureJoinOverlay() {
    if (state.overlay) return;
    const overlay = document.createElement("div");
    overlay.className = "internet-remote-join-overlay";
    overlay.setAttribute("role", "dialog");
    overlay.setAttribute("aria-modal", "true");
    overlay.setAttribute("aria-labelledby", "internet-join-title");
    overlay.innerHTML = `
      <div class="remote-identity-backdrop"></div>
      <div class="remote-identity-card internet-remote-join-card">
        <h2 id="internet-join-title" data-i18n="internetRemote.joinTitle">连接 bilikara 房间</h2>
        <p class="remote-identity-description" data-i18n="remoteIdentity.registerDescription">首次使用须填写用户名，登记后本设备将始终使用该身份点歌。</p>
        <form class="remote-identity-form">
          <input id="internet-join-identity" name="identity" type="text" maxlength="24" autocomplete="nickname" autocorrect="off" spellcheck="false" aria-label="用户名" data-i18n-aria-label="remoteIdentity.inputLabel" data-i18n-placeholder="remoteIdentity.inputPlaceholder" placeholder="输入用户名" required>
          <input id="internet-join-password" name="password" type="password" minlength="4" maxlength="32" autocomplete="current-password" aria-label="房间密码" data-i18n-aria-label="internetRemote.password" data-i18n-placeholder="internetRemote.passwordPlaceholder" placeholder="输入房间密码" required>
          <div class="remote-identity-actions"><button type="submit" class="primary-button" data-i18n="internetRemote.connect">连接</button></div>
        </form>
      </div>`;
    document.body.appendChild(overlay);
    state.overlay = overlay;
    reportJoinLayer();
    state.identityInput = overlay.querySelector('input[name="identity"]');
    state.passwordInput = overlay.querySelector('input[name="password"]');
    state.connectButton = overlay.querySelector('button[type="submit"]');
    const error = document.createElement("p");
    error.dataset.roomError = "";
    error.setAttribute("role", "alert");
    error.hidden = true;
    const actions = state.connectButton.parentElement;
    actions.classList.add("android-room-actions");
    actions.before(error);
    if (androidRoom) {
      for (const [key, label, action] of [["remoteMode.rescan", "重新扫码", "rescan-remote-mode"],
        ["remoteMode.exit", "返回 Host", "exit-remote-mode"]]) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "ghost-button";
        button.dataset.i18n = key;
        button.textContent = translatedCopy(key, label);
        button.addEventListener("click", () => notifyAndroid(action));
        actions.appendChild(button);
      }
      notifyAndroid("room-form");
    }
    state.identityInput.value = state.identity;
    state.translateRoot?.(overlay);
    overlay.querySelector("form").addEventListener("submit", (event) => {
      event.preventDefault();
      if (state.connectButton.disabled) return;
      const identity = String(state.identityInput.value || "").trim();
      const password = String(state.passwordInput.value || "");
      if (!identity || password.length < 4 || password.length > 32) {
        setConnectionStatus("请输入用户名和 4–32 位房间密码。", true);
        return;
      }
      if (identity !== state.identity) { state.identityUserId = ""; localStorage.removeItem(identityUserStorageKey); }
      state.identity = identity;
      if (savedRoom && password !== savedRoom.password) forgetRoom();
      state.password = password;
      localStorage.setItem(identityStorageKey, identity);
      state.reconnectAttempts = 0;
      autoRetryStopped = false;
      recoveryStartedAt = null;
      state.connectButton.disabled = true;
      state.connectButton.setAttribute("aria-busy", "true");
      connectSignaling();
    });
  }

  function signalingUrl() {
    return `${global.location.origin.replace(/^http/u, "ws")}/v1/rooms/${roomId}/socket`;
  }

  function sendSignal(type, payload) {
    if (state.socket?.readyState !== WebSocket.OPEN) throw new Error("信令未连接");
    state.socket.send(JSON.stringify({ to: "host", type, payload }));
  }

  function resetPeer({ preserveDiagnostic = false } = {}) {
    releaseTurn();
    if (ktvConnection) global.BilikaraKtvRemote?.transportAway?.();
    else global.dispatchEvent(new Event("bilikara:ktv-disconnected"));
    ktvBound = false;
    ktvBinding = null;
    pendingKtvFrame = null;
    const wasAuthorized = state.authorized;
    clearTimeout(state.disconnectedTimer);
    state.disconnectedTimer = null;
    clearTimeout(state.handshakeTimer);
    clearTimeout(state.signalingCloseTimer);
    state.handshakeTimer = null;
    state.signalingCloseTimer = null;
    clearInvitationExpiry();
    stopHeartbeat();
    state.authorized = false;
    state.categoryTagLimit = legacyCategoryTagLimit;
    state.sessionReady = false;
    state.peerRecovering = false;
    state.authSent = false;
    global.dispatchEvent(new Event("remote-invitation-changed"));
    // A first join can fail while fetching an oversized initial snapshot. Keep
    // its unresolved page-startup waiter across retries; retire only fulfilled
    // readiness so ordinary reconnects can wait for their replacement peer.
    if (wasAuthorized && !state.readyResolve) {
      state.readyPromise = null;
    }
    if (wasAuthorized) {
      for (const listener of [...listeners]) listener({ type: "error" });
    }
    const control = state.control, bulk = state.bulk, peer = state.peer;
    state.peer = null;
    state.ice = null;
    state.control = null;
    state.bulk = null;
    if (state.diagnostic && !preserveDiagnostic) {
      state.lastDiagnostic = state.diagnostic.snapshot();
      state.diagnostic.dispose();
      state.diagnostic = null;
    }
    control?.close();
    bulk?.close();
    peer?.close();
    state.epoch = lowLevel.randomBase64Url(16);
    global.BilikaraPlayStats?.confirm(false);
    state.sequences = { control: 0, bulk: 0 };
    state.decoders = { control: new lowLevel.Decoder(), bulk: new lowLevel.Decoder() };
    for (const pending of state.pending.values()) {
      clearTimeout(pending.timeout);
      pending.abortCleanup?.();
      pending.reject(new Error("连接已重置"));
    }
    state.pending.clear();
  }

  function remainingBudget() {
    return Math.min(roomDeadline, recoveryStartedAt === null ? Infinity : recoveryStartedAt + RECOVERY_LIMIT_MS) - Date.now();
  }

  function withinBudget() {
    if (remainingBudget() > 0) return true;
    const expired = Date.now() >= roomDeadline;
    fail(Object.assign(new Error(expired ? "房间已过期，请向 Host 获取新链接。" : "Host 不在线。"),
      {code: expired ? "room_expired" : "host_offline"}));
    return false;
  }

  function retryAbsentHost() {
    const socket = state.socket;
    state.socket = null;
    resetPeer();
    socket?.close(1000, "Retry signaling");
    scheduleReconnect();
  }

  function stageDeadline(stage, timeoutMs, message, code) {
    clearTimeout(state.handshakeTimer);
    state.diagnostic?.stage(stage);
    const epoch = state.epoch;
    const timer = setTimeout(() => {
      if (state.handshakeTimer !== timer || state.epoch !== epoch || state.sessionReady || !withinBudget()) return;
      if (recoveryStartedAt !== null && (stage === "signaling" || stage === "waiting_offer")) retryAbsentHost();
      else fail(Object.assign(new Error(message), { code }));
    }, Math.min(timeoutMs, remainingBudget()));
    state.handshakeTimer = timer;
  }

  function connectSignaling() {
    if (leavingRoom || autoRetryStopped || !withinBudget()) return;
    if (!lowLevel || typeof RTCPeerConnection !== "function") {
      setConnectionStatus("当前浏览器不支持此公网连接。", true);
      state.connectButton.disabled = !androidRoom;
      if (androidRoom) state.connectButton.removeAttribute("aria-busy");
      return;
    }
    if (!/^[A-Za-z0-9_-]{27}$/u.test(roomId) || !/^[A-Za-z0-9_-]{43}$/u.test(joinToken)) {
      setConnectionStatus("房间链接无效，请重新扫描 Host 二维码。", true);
      state.connectButton.disabled = true;
      showDeadEnd(true);
      return;
    }
    joining = true;
    armJoinDeadline();
    clearTimeout(state.reconnectTimer);
    state.reconnectTimer = null;
    const previousSocket = state.socket;
    state.socket = null;
    previousSocket?.close(1000, "reconnecting");
    resetPeer();
    iceProvisioning.reset();
    state.diagnostic = lowLevel.createConnectionDiagnostics();
    state.diagnostic.stage("signaling");
    setConnectionStatus(recoveryStartedAt !== null ? "remote.waitingHost" : "正在连接…");
    let socket;
    try {
      socket = new WebSocket(signalingUrl(), ["bilikara-v1", `remote.${joinToken}.${peerId}`]);
    } catch (error) {
      if (recoveryStartedAt !== null) retryAbsentHost();
      else fail(Object.assign(new Error("信令暂时不可用。"), {code:"signaling_timeout"}));
      return;
    }
    state.socket = socket;
    stageDeadline("signaling", 20_000, "信令暂时不可用。", "signaling_timeout");
    socket.addEventListener("open", () => {
      if (state.socket !== socket) return;
      setConnectionStatus(recoveryStartedAt !== null ? "remote.waitingHost" : "等待 Host…");
      stageDeadline("waiting_offer", 20_000, "Host 不在线。", "host_offline");
    });
    socket.addEventListener("message", (event) => {
      if (state.socket !== socket) return;
      let message;
      try { message = JSON.parse(String(event.data)); } catch { return; }
      if (!message || typeof message !== "object" || Array.isArray(message)) return;
      if (message.type === "ice.config" && !Object.hasOwn(message, "from")) {
        try { iceProvisioning.accept(message.payload); } catch (error) { fail(error); }
      }
      else if (message.type === "host.join" && !Object.hasOwn(message, "from")
        && recoveryStartedAt !== null && !state.sessionReady && (!state.peer || state.peerRecovering) && navigator.onLine) {
        // The Worker announces existing Remotes to a returning Host only when they rejoin.
        connectSignaling();
      }
      else if (message.type === "offer" && message.from) {
        const operation = acceptOffer(message.payload);
        const epoch = state.epoch;
        operation.catch((error) => { if (state.socket === socket && state.epoch === epoch) fail(error); });
      }
      else if (message.type === "candidate" && message.from && state.ice) {
        const ice = state.ice;
        ice.addCandidate(message.payload).catch((error) => { if (state.ice === ice) fail(error); });
      }
      else if (message.type === "host.leave" && !state.sessionReady && !state.peerRecovering) {
        if (recoveryStartedAt !== null) retryAbsentHost();
        else fail(Object.assign(new Error("Host 不在线。"), { code: "host_offline" }));
      }
    });
    socket.addEventListener("close", (event) => {
      if (state.socket !== socket) return;
      state.socket = null;
      if (event.code === 4002) {
        fail(Object.assign(new Error("连接失败"), {code:"protocol_error"}));
        return;
      }
      if ([4003, 4004].includes(event.code)) {
        forgetRoom();
        fail(Object.assign(new Error(event.code === 4003 ? "房间已过期，请向 Host 获取新链接。" :
          androidRoom ? "房间不存在或已关闭，请向 Host 获取新码。" : "房间链接无效，请重新扫描 Host 二维码。"),
          { code: event.code === 4003 ? "room_expired" : "protocol_error" }));
        return;
      }
      if (state.authorized || !state.password || !withinBudget()) return;
      if (recoveryStartedAt !== null) {
        retryAbsentHost();
      } else if (state.reconnectAttempts >= FIRST_JOIN_RETRY_LIMIT) {
        fail(Object.assign(new Error("信令暂时不可用。"), {code:"signaling_timeout"}));
      } else {
        resetPeer({preserveDiagnostic:true});
        setConnectionStatus("正在重新连接…");
        if (navigator.onLine) scheduleSignalingRetry(state.reconnectAttempts, retryFirstJoinNow);
      }
    });
    socket.addEventListener("error", () => {
      if (state.socket !== socket) return;
      // The following close carries the terminal room/protocol code, if any.
      if (state.authorized) setConnectionStatus("信令暂时不可用。", true);
    });
  }

  async function acceptOffer(description) {
    const retainDiagnostic = !state.peer && Boolean(state.diagnostic);
    resetPeer({ preserveDiagnostic: retainDiagnostic });
    const configuration = iceProvisioning.configuration();
    const turnReady = prepareTurn(configuration);
    const peer = new RTCPeerConnection(turnReady ? {...configuration, iceServers:[]} : configuration);
    state.peer = peer;
    if (!state.diagnostic) state.diagnostic = lowLevel.createConnectionDiagnostics();
    state.diagnostic.attachPeer(peer);
    setConnectionStatus("正在建立设备连接…");
    stageDeadline("transport", 20_000, "设备连接超时。网络可能限制直连，请联系房间管理员检查中继配置。", "transport_timeout");
    const ice = lowLevel.createIceCandidateExchange(peer, {
      isCurrent: () => state.peer === peer,
      sendCandidate: (candidate) => { if (!state.authorized) sendSignal("candidate", candidate); },
      onError: (error) => { if (state.peer === peer) fail(error); },
    });
    state.ice = ice;
    peer.addEventListener("datachannel", (event) => {
      if (state.peer === peer) wireChannel(event.channel, peer);
      else event.channel.close();
    });
    peer.addEventListener("connectionstatechange", () => {
      if (state.peer !== peer) return;
      if (peer.connectionState === "connected") void state.diagnostic?.capture();
      if (["failed", "closed"].includes(peer.connectionState)) {
        handlePeerLoss();
      }
    });
    peer.addEventListener("iceconnectionstatechange", () => {
      if (state.peer !== peer) return;
      clearTimeout(state.disconnectedTimer);
      if (peer.iceConnectionState === "disconnected") {
        state.disconnectedTimer = setTimeout(scheduleReconnect, 5_000);
      }
    });
    // The pool size is zero. Install the exchange now to retain trickle
    // candidates, then wait for Chromium's proxy callback before negotiation.
    if (turnReady) {
      const permitted = await turnReady;
      if (state.peer !== peer) return;
      if (!permitted) throw Object.assign(new Error("连接配置无效，请联系房间管理员。"), {code:"internet_remote_ice_invalid"});
      peer.setConfiguration(configuration);
    }
    await ice.setRemoteDescription(description);
    if (state.peer !== peer) return;
    const answer = await peer.createAnswer();
    if (state.peer !== peer) return;
    await peer.setLocalDescription(answer);
    if (state.peer !== peer) return;
    await lowLevel.waitForIceGathering(peer);
    if (state.peer === peer) {
      sendSignal("answer", peer.localDescription);
      ice.descriptionSent();
    }
  }

  function wireChannel(channel, peer = state.peer) {
    const lane = channel.label === "bilikara-bulk"
      ? "bulk"
      : channel.label === "bilikara-control"
        ? "control"
        : "";
    if (!lane || channel.ordered === false || state.peer !== peer || state[lane]) {
      channel.close();
      return;
    }
    state[lane] = channel;
    state.diagnostic?.channels({ control: state.control, bulk: state.bulk });
    channel.addEventListener("message", (event) => {
      if (state[lane] !== channel || state.peer !== peer) return;
      try {
        for (const message of state.decoders[lane].consume(event.data)) handleDataMessage(message);
      } catch (error) {
        fail(error);
      }
    });
    channel.addEventListener("open", () => {
      if (state[lane] === channel && state.peer === peer) authenticateIfReady();
    });
    channel.addEventListener("close", () => {
      if (state[lane] !== channel || state.peer !== peer) return;
      handlePeerLoss();
    });
  }

  function authenticateIfReady() {
    if (state.authSent || state.control?.readyState !== "open" || state.bulk?.readyState !== "open") return;
    state.authSent = true;
    setConnectionStatus("正在认证…");
    stageDeadline("auth", 10_000, "房间密码验证超时，请重新连接。", "auth_timeout");
    void state.diagnostic?.capture();
    lowLevel.send(state.control, { type: "auth", password: state.password, epoch: state.epoch });
  }

  function handleDataMessage(message) {
    if (!message || typeof message !== "object") return;
    if (state.authorized) state.lastDataAt = Date.now();
    if (message.type === "ktv") {
      if (!state.authorized) return;
      if (!state.sessionReady || (hasKtvPresence() && !ktvBound)) pendingKtvFrame = message.data;
      else if (!hasKtvPresence() || (ktvBound && message.data?.connection_id === ktvConnection)) {
        global.BilikaraKtvRemote?.presence(message.data);
      } else if (ktvBound && !ktvHidden()) {
        // Rust retired a hidden session while the DataChannel remained open.
        // Resolve the old binding before showing the replacement connection.
        void syncKtvPresence().catch(() => {});
      }
      return;
    }
    if (message.type === "pong") {
      const acknowledgedAt = Number(message.at || 0);
      if (Number.isFinite(acknowledgedAt) && acknowledgedAt >= state.heartbeatProbeAt) {
        state.lastPongAt = acknowledgedAt;
      }
      return;
    }
    if (message.type === "auth.failed") {
      const throttled = message.reason === "too_many_attempts";
      const admission = message.reason === "runtime_admission_failed";
      const password = message.reason === "wrong_password";
      fail(Object.assign(new Error(throttled ? "尝试过多，请一分钟后再试。"
        : admission ? "Host 未能接纳此设备，请重新连接。" : password ? "房间密码错误。" : "连接失败"), {
        code: throttled ? "auth_throttled" : admission ? "runtime_admission_failed" : password ? "wrong_password" : "protocol_error",
      }));
      return;
    }
    if (message.type === "auth.ok") {
      if (state.authorized || state.control?.readyState !== "open" || state.bulk?.readyState !== "open") return;
      state.authorized = true;
      armInvitationExpiry();
      global.dispatchEvent(new Event("remote-invitation-changed"));
      const epoch = state.epoch, socket = state.socket;
      setConnectionStatus("正在同步状态和身份…");
      stageDeadline("sync", 20_000, "Host 响应超时", "sync_failed");
      (async () => {
        const resumeUserId = state.identityUserId;
        const initial = await request("state.get", {}, "bulk");
        if (state.epoch !== epoch) return;
        const snapshot = initial?.data?.state || initial?.data;
        if (!snapshot || Array.isArray(snapshot) || typeof snapshot !== "object"
          || !Number.isSafeInteger(snapshot.state_revision ?? snapshot.revision)
          || (snapshot.state_revision ?? snapshot.revision) < 0) {
          throw Object.assign(new Error("Host 响应超时"), { code: "sync_failed" });
        }
        // Read the current peer's own limit, never a previous room's cached state.
        const tagLimit = snapshot.category_browse_tag_limit;
        state.categoryTagLimit = Number.isSafeInteger(tagLimit) && tagLimit > 0
          ? Math.min(24, tagLimit) : legacyCategoryTagLimit;
        publishState(snapshot);
        if (state.epoch !== epoch) return;
        const response = await request(state.remoteState?.session_user_edit_version >= 1 && resumeUserId ? "session.resume" : "session.set_identity",
          state.remoteState?.session_user_edit_version >= 1 && resumeUserId ? { user_id: resumeUserId } : { name: state.identity });
        if (state.epoch !== epoch) return;
        if (typeof response.data?.name !== "string" || !response.data.name.trim()) {
          throw Object.assign(new Error("Host 响应超时"), { code: "sync_failed" });
        }
        state.identity = String(response.data?.name || state.identity);
        if (response?.data?.state) publishState(response.data.state);
        if (state.epoch !== epoch) return;
        rememberIdentity();
        if (!withinBudget()) return;
        rememberRoom();
        clearForegroundWindow();
        recoveryStartedAt = null;
        hasBeenReady = true;
        state.reconnectAttempts = 0;
        state.sessionReady = true;
        joining = false;
        clearTimeout(joinDeadline);
        joinDeadline = null;
        if (hasKtvPresence()) {
          void bindKtvPage().catch(() => {});
        } else if (pendingKtvFrame) {
          global.BilikaraKtvRemote?.presence(pendingKtvFrame);
          pendingKtvFrame = null;
        }
        clearTimeout(state.handshakeTimer);
        state.handshakeTimer = null;
        state.diagnostic?.stage("ready");
        void state.diagnostic?.capture();
        state.overlay.classList.add("hidden");
        reportJoinLayer();
        document.documentElement.dataset.remoteTransport = "internet";
        state.connectButton.disabled = false;
        state.connectButton.removeAttribute("aria-busy");
        state.connectionMessage = "";
        renderConnectionCopy();
        state.readyResolve?.();
        state.readyResolve = null;
        global.dispatchEvent(new Event("remote-connection-ready"));
        state.signalingCloseTimer = setTimeout(() => {
          if (state.epoch === epoch && state.socket === socket) socket?.close(1000, "WebRTC connected");
        }, 1_000);
      })().catch((error) => {
        if (state.epoch !== epoch) return;
        if (error?.phase === "identity") {
          error.code = "identity_conflict";
        }
        fail(error);
      });
      startHeartbeat();
      return;
    }
    if (message.type === "state") {
      if (state.authorized) publishState(message.data);
      return;
    }
    if (message.type === "response") {
      if (!state.authorized) return;
      const sizeError = ["internet_remote_message_too_large", "internet_remote_source_list_incomplete"].includes(message.code);
      const errorMessage = sizeError ? operationFailure(message.code, {
        completed: message.completed === true,
        limitBytes: lowLevel.maxMessageBytes,
      }) : String(message.error || message.message || message.code || "Host 拒绝了请求");
      if (sizeError) notifyOperation(errorMessage);
      const pending = state.pending.get(message.request_id);
      if (pending) {
        state.pending.delete(message.request_id);
        clearTimeout(pending.timeout);
        pending.abortCleanup?.();
        if (message.accepted === false) {
          const error = new Error(errorMessage);
          error.code = String(message.code || "internet_remote_request_rejected");
          if (["session.set_identity", "session.resume"].includes(pending.kind)) error.phase = "identity";
          if (sizeError) error.completed = message.completed === true;
          if (message.binding) error.payload = { binding: message.binding };
          // Only the recovery identity and stage, rebuilt here as well; the page
          // checks the id against its own snapshot.
          const recovery = message.code === "cast_recovering" ? castRecovery(message.recovery) : undefined;
          if (recovery) error.payload = { ...(error.payload || {}), recovery };
          pending.reject(error);
        } else {
          // Record limits after snapshot-order validation. The HTTP/auth owner
          // still publishes to UI listeners, without an extra paint per reply.
          if (message.data?.state) publishState(message.data.state, false);
          else if (Array.isArray(message.data?.playlist)) publishState(message.data, false);
          else {
            notifyListLimits(message.data, pending.kind, pending.listContext);
            if (message.data?.cache) notifyListLimits(message.data.cache, `${pending.kind}.cache`, pending.listContext);
          }
          pending.resolve(message);
        }
      }
      if (message.stale && message.data) publishState(message.data.state || message.data);
    }
  }

  function stopHeartbeat() {
    clearTimeout(foregroundPing);
    foregroundPing = null;
    clearInterval(state.heartbeatTimer);
    state.heartbeatTimer = null;
    state.lastPongAt = 0;
    state.heartbeatProbeAt = 0;
    state.heartbeatLastTickAt = 0;
  }

  function probeHeartbeat({ freshGrace = false } = {}) {
    const now = Date.now();
    const tickGap = state.heartbeatLastTickAt ? now - state.heartbeatLastTickAt : 0;
    state.heartbeatLastTickAt = now;
    if (!state.authorized || state.control?.readyState !== "open") {
      if (state.authorized) scheduleReconnect();
      return;
    }

    const awaitingPong = state.heartbeatProbeAt > state.lastPongAt;
    const timerWasSuspended = tickGap > heartbeatTimeoutMs;
    if (awaitingPong && !freshGrace && !timerWasSuspended) {
      if (now - state.heartbeatProbeAt > heartbeatTimeoutMs) scheduleReconnect();
      return;
    }

    const probeAt = Math.max(now, state.heartbeatProbeAt + 1);
    state.heartbeatProbeAt = probeAt;
    lowLevel.send(state.control, { type: "ping", at: probeAt });
  }

  function startHeartbeat() {
    stopHeartbeat();
    probeHeartbeat({ freshGrace: true });
    state.heartbeatTimer = setInterval(() => {
      if (!document.hidden && Date.now() - state.heartbeatLastTickAt > heartbeatIntervalMs + 5000) {
        refreshHeartbeatAfterForeground();
      } else probeHeartbeat();
    }, heartbeatIntervalMs);
  }

  function refreshHeartbeatAfterForeground(event) {
    if (document.visibilityState === "hidden" || leavingRoom || !state.password || !navigator.onLine) return;
    if (savedRoom && Date.now() >= savedRoom.expires) { expireRoom(); return; }
    if (autoRetryStopped && !retryOnForeground) return;
    if (Date.now() - lastForeground < 1000) return;
    lastForeground = Date.now();
    if (state.authorized && state.control?.readyState === "open") {
      if (foregroundPing !== null || Date.now() - state.lastDataAt < 3000) return;
      probeHeartbeat({ freshGrace: true });
      const probe = state.heartbeatProbeAt;
      foregroundPing = setTimeout(() => {
        foregroundPing = null;
        if (state.lastPongAt >= probe) return;
        if (Date.now() - probe > 9000 && !document.hidden) {
          refreshHeartbeatAfterForeground();
          return;
        }
        startForegroundWindow();
        scheduleReconnect();
      }, 4000);
    } else if (hasBeenReady) {
      startForegroundWindow();
      if (!retryOnForeground && state.handshakeTimer && remainingBudget() > 0 && !state.peerRecovering && event?.type !== "online") return;
      if (remainingBudget() <= 0 && Date.now() < roomDeadline) recoveryStartedAt = Date.now();
      retryOnForeground = false;
      reconnectNow();
    } else if (event?.type === "online") {
      retryFirstJoinNow();
    } else if (!state.handshakeTimer) {
      scheduleReconnect();
    }
  }

  // A peer refusal during a cast recovery: the Host relay already reduces it
  // to these four fields, and this client checks them again independently.
  function castRecovery(value) {
    if (!value || typeof value !== "object") return undefined;
    const id = value.id;
    const remaining = value.remaining_ms;
    if (typeof remaining !== "number" || !Number.isSafeInteger(id) || id < 1
      || !["recovering", "waiting_network"].includes(value.phase)
      || !Number.isFinite(remaining) || remaining < 0 || remaining > 86_400_000) return undefined;
    return {id, phase: value.phase, remaining_ms: Math.round(remaining), retry_available: value.retry_available === true};
  }

  function request(kind, body, lane = "control", timeoutMs = 15_000, signal = null) {
    const aborted=()=>Object.assign(new Error("Request canceled"),{name:"AbortError"});
    if(signal?.aborted)return Promise.reject(aborted());
    if (!state.authorized || state[lane]?.readyState !== "open") {
      return Promise.reject(new Error("尚未连接 Host"));
    }
    const id = crypto.randomUUID();
    const envelope = {
      v: 1,
      lane,
      epoch: state.epoch,
      seq: ++state.sequences[lane],
      id,
      kind,
      body,
    };
    try { lowLevel.checkMessageSize(envelope, lowLevel.maxRequestBytes); }
    catch (error) {
      error.message = operationFailure(error.code, { limitBytes: error.limitBytes });
      notifyOperation(error.message);
      return Promise.reject(error);
    }
    return new Promise((resolve, reject) => {
      const abort=()=>{clearTimeout(timeout);state.pending.delete(id);signal?.removeEventListener("abort",abort);reject(aborted());};
      const timeout = setTimeout(() => {
        state.pending.delete(id);
        signal?.removeEventListener("abort",abort);
        reject(new Error("Host 响应超时"));
      }, timeoutMs);
      const {offset, ...listContext} = body || {};
      state.pending.set(id, { resolve, reject, timeout, kind, listContext: kind.startsWith("ktv.") ? "{}" : JSON.stringify(listContext),abortCleanup:()=>signal?.removeEventListener("abort",abort) });
      signal?.addEventListener("abort",abort,{once:true});
      try {
        lowLevel.send(state[lane], { type: "request", lane, envelope });
      } catch (error) {
        clearTimeout(timeout);
        state.pending.delete(id);
        signal?.removeEventListener("abort",abort);
        reject(error);
      }
    });
  }

  function hasKtvPresence() {
    return Boolean(ktvPageKey && state.remoteState?.capabilities?.ktv_page_presence);
  }

  function ktvHidden() {
    const visibility = global.BilikaraKtvRemote?.presenceSeq?.();
    return visibility ? visibility % 2 === 0 : Boolean(document.hidden);
  }

  function bindKtvPage() {
    if (!ktvBinding) {
      const binding = syncKtvPresence().finally(() => {
        if (ktvBinding === binding) ktvBinding = null;
      });
      ktvBinding = binding;
    }
    return ktvBinding;
  }

  async function syncKtvPresence(leaving = false) {
    if (leavingRoom && !leaving) return;
    const epoch = state.epoch, previous = ktvConnection;
    const hidden = (leavingRoom && leaving) || ktvHidden();
    ktvSequence++;
    if ((ktvSequence % 2 === 0) !== hidden) ktvSequence++;
    const seq = ktvSequence;
    try {
      const response = await request("ktv.presence", {
        connection_id: previous, page_key: ktvPageKey, seq, leaving,
      });
      if (state.epoch !== epoch || !state.authorized || seq !== ktvSequence) {
        throw Object.assign(new Error("Obsolete KTV presence"), {name:"AbortError"});
      }
      if (!leaving) {
        ktvConnection = response.data.connection_id;
        ktvBound = true;
        if (hidden !== ktvHidden()) return syncKtvPresence();
        global.BilikaraKtvRemote?.presence(response.data);
        if (pendingKtvFrame?.connection_id === ktvConnection && pendingKtvFrame.revision > response.data.revision) {
          global.BilikaraKtvRemote?.presence(pendingKtvFrame);
        }
        pendingKtvFrame = null;
      }
      return response;
    } catch (error) {
      if (!previous || leaving || state.epoch !== epoch || !state.authorized || seq !== ktvSequence ||
          !["ktv_offline", "ktv_host_cancelled", "ktv_away_expired"].includes(error.code)) throw error;
      // A live background tab can receive the end before its user returns.
      // Keep the old id so the foreground read can display the private reason.
      if (ktvHidden()) {
        ktvBound = false;
        throw new Error("KTV page is hidden");
      }
      global.BilikaraKtvRemote?.disconnected(error.code);
      ktvConnection = null;
      ktvBound = false;
      return syncKtvPresence();
    }
  }

  const revisionBoundMutationPaths = new Set([
    "/api/playlist/add",
    "/api/playlist/reorder",
    "/api/playlist/resort",
    "/api/playlist/remove",
    "/api/playlist/move-next",
    "/api/playlist/play-now",
    "/api/cache/retry",
    "/api/cache/audio",
    "/api/player/audio-variant",
  ]);

  function isRevisionBoundMutation(method, pathname) {
    return method === "POST" && revisionBoundMutationPaths.has(pathname);
  }

  async function acquireRevisionMutationTurn() {
    const previous = state.revisionMutationTail;
    let release;
    state.revisionMutationTail = new Promise((resolve) => { release = resolve; });
    await previous.catch(() => {});
    return release;
  }

  function expectedRevision() {
    return Number(state.remoteState?.revision || 0);
  }

  function itemUrl(item) {
    const youtubeId = item?.media_source?.provider === "youtube" ? item.media_source.video_id : "";
    if (/^[A-Za-z0-9_-]{11}$/u.test(youtubeId)) return `https://www.youtube.com/watch?v=${youtubeId}`;
    const page = Number(item?.page || 1);
    return item?.bvid ? `https://www.bilibili.com/video/${item.bvid}${page > 1 ? `?p=${page}` : ""}` : "";
  }

  function localAudioVariant(variant, ready) {
    return {
      ...variant,
      audio_url: ready ? `internet-remote://audio/${encodeURIComponent(variant.id || "main")}` : "",
    };
  }

  function localAudioSupplement(task) {
    if (!Array.isArray(task?.ready?.audio_variants)) return task;
    const variants = task.ready.audio_variants.map(variant => localAudioVariant(variant, true));
    return {...task, ready: {...task.ready, audio_variants: variants}};
  }

  function localItem(item) {
    if (!item || typeof item !== "object") return null;
    const projectedVariants = Array.isArray(item.audio_variants) ? item.audio_variants : [];
    const variants = projectedVariants.length ? projectedVariants : [{
      id: String(item.selected_audio_variant_id || "main"),
      label: translatedCopy("player.mainTrack", "主音轨"),
      page: Number(item.page || 1),
    }];
    const fallbackPages = variants.map((variant, index) => Number(
      variant.page || String(variant.id || "").match(/^p(\d+)/u)?.[1] || index + 1,
    ));
    const selectedPages = Array.isArray(item.selected_pages) && item.selected_pages.length
      ? item.selected_pages.map(Number)
      : fallbackPages;
    const availablePages = Array.isArray(item.available_pages) && item.available_pages.length
      ? item.available_pages.map(Number)
      : fallbackPages;
    const selectedParts = Array.isArray(item.selected_parts) && item.selected_parts.length
      ? item.selected_parts.map(String)
      : variants.map((variant) => variant.label);
    const availableParts = Array.isArray(item.available_parts) && item.available_parts.length
      ? item.available_parts.map(String)
      : variants.map((variant) => variant.label);
    return {
      ...item,
      original_url: itemUrl(item),
      resolved_url: itemUrl(item),
      item_incarnation_id: String(item.item_incarnation_id || ""),
      video_media_url: item.cache_status === "ready" ? "internet-remote://video" : "",
      selected_pages: selectedPages.length ? selectedPages : [Number(item.page || 1)],
      selected_durations: Array.isArray(item.selected_durations) ? item.selected_durations.map(Number) : [],
      selected_parts: selectedParts,
      available_pages: availablePages.length ? availablePages : [Number(item.page || 1)],
      available_durations: Array.isArray(item.available_durations) ? item.available_durations.map(Number) : [],
      available_parts: availableParts,
      audio_variants: variants.map(variant => localAudioVariant(variant, item.cache_status === "ready")),
    };
  }

  function localHistoryItem(entry) {
    if (!entry || typeof entry !== "object") return null;
    const url = itemUrl(entry);
    return {
      ...entry,
      original_url: url,
      resolved_url: url,
    };
  }

  function localState(remoteState) {
    if (!remoteState || typeof remoteState !== "object") return remoteState;
    const status = remoteState.player_status;
    const current = localItem(remoteState.current_item);
    return {
      schema_version: 1,
      state_epoch: typeof remoteState.state_epoch === "string" ? remoteState.state_epoch : "",
      state_revision: Number(remoteState.state_revision ?? remoteState.revision ?? 0),
      queue_version: String(remoteState.queue_version || ""),
      queue_mutation_version: Number(remoteState.queue_mutation_version || 0),
      session_generation: Number(remoteState.session_generation || 0),
      playback_generation: Number(remoteState.playback_generation || 0),
      playback_mode: remoteState.playback_mode || "local",
      // This capability describes the Host, not the SSE transport. Do not
      // forward local-only transport capabilities such as event_heartbeat.
      capabilities: {
        past_names: remoteState.capabilities?.past_names,
        stats: remoteState.capabilities?.stats === true,
        // Only the access decision reaches the page, and only when it is complete.
        stats_v2: remoteState.capabilities?.stats_v2?.session === true
          && typeof remoteState.capabilities.stats_v2.account === "boolean"
          && typeof remoteState.capabilities.stats_v2.access_revision === "string" ? {
          session: true,
          account: remoteState.capabilities.stats_v2.account,
          access_revision: remoteState.capabilities.stats_v2.access_revision,
          // A malformed mark stays present as an empty one, which grants nothing.
          ...Object.fromEntries(["session_revision", "account_revision"].filter(key => key in remoteState.capabilities.stats_v2)
            .map(key => [key, typeof remoteState.capabilities.stats_v2[key] === "string" ? remoteState.capabilities.stats_v2[key] : ""])),
        } : undefined,
        source_queue: remoteState.capabilities?.source_queue === true,
        source_queue_titles: remoteState.capabilities?.source_queue_titles === true,
      },
      current_item: current,
      playlist: (remoteState.playlist || []).map(localItem).filter(Boolean),
      history: (remoteState.history || []).map(localHistoryItem).filter(Boolean),
      public_list_limits: remoteState.public_list_limits || {},
      session_history: [],
      session_played: (remoteState.session_played || []).map(localHistoryItem).filter(Boolean),
      song_ratings: remoteState.song_ratings || [],
      session_users: Array.isArray(remoteState.session_users) ? remoteState.session_users : [],
      session_user_entries: remoteState.session_user_entries || [],
      session_user_edit_version: Number(remoteState.session_user_edit_version || 0),
      session_users_version: String(remoteState.session_users_version || ""),
      remote_session_id: identitySessionId(),
      automatic_volume: remoteState.automatic_volume || null,
      audio_supplements: Object.fromEntries(Object.entries(remoteState.audio_supplements || {})
        .map(([id, task]) => [id, localAudioSupplement(task)])),
      media_output: remoteState.media_output || null,
      ktv_room: remoteState.ktv_room || null,
      player_settings: {
        cast_download_pacing_enabled: remoteState.player_settings?.cast_download_pacing_enabled !== false,
        cast_download_pacing_version: Number(remoteState.player_settings?.cast_download_pacing_version ?? 0),
        av_offset_ms: Number(remoteState.player_settings?.effective_av_delay_ms || 0),
        av_delay: {
          effective_delay_ms: Number(remoteState.player_settings?.effective_av_delay_ms || 0),
          locked: Boolean(remoteState.player_settings?.av_delay_locked),
          lock_button_enabled: Boolean(remoteState.player_settings?.av_delay_lock_button_enabled),
          has_local_adjustment: Boolean(remoteState.player_settings?.av_delay_has_local_adjustment),
        },
        volume_percent: Number(remoteState.player_settings?.volume_percent ?? 100),
        is_muted: Boolean(remoteState.player_settings?.is_muted),
        key_shift: Number(remoteState.player_settings?.key_shift || 0),
      },
      player_status: status && current ? {
        item_id: current.id,
        playback_generation: Number(remoteState.playback_generation || 0),
        is_paused: !status.playing,
        // The room sends no phase. A song that plays, or stopped part of the way,
        // has loaded, which is what restarting from the beginning needs to know.
        ...(Number(status.duration_seconds || 0) > 0 && (status.playing || Number(status.position_seconds || 0) > 0) ? { observed_phase: status.playing ? "playing" : "paused" } : {}),
        current_time: Number(status.position_seconds || 0),
        duration: Number(status.duration_seconds || 0),
        updated_at: Date.now() / 1000,
      } : null,
      bbdown: { logged_in: Boolean(remoteState.bilibili_logged_in) },
      gatcha: remoteState.gatcha || state.remoteState?.gatcha || { busy: false },
      gatcha_pool_config: remoteState.gatcha_pool_config || state.remoteState?.gatcha_pool_config || {},
    };
  }

  function identitySessionId() {
    return `internet-${roomId}-${state.remoteState?.state_epoch || ""}-${state.remoteState?.session_generation || 0}`;
  }

  // The reconnect form keeps following the name in use until it is edited.
  function followIdentity(previous) {
    if (state.identityInput && state.identity && String(state.identityInput.value).trim() === previous) {
      state.identityInput.value = state.identity;
    }
  }

  function rememberIdentity() {
    const user = state.remoteState?.session_user_entries?.find(user => user.name === state.identity);
    if (user) state.identityUserId = user.id;
    localStorage.setItem(identityStorageKey, state.identity);
    if (state.identityUserId) localStorage.setItem(identityUserStorageKey, state.identityUserId);
    else localStorage.removeItem(identityUserStorageKey);
  }

  function publishState(next, notifyListeners = true) {
    if (!state.authorized || !next || typeof next !== "object") return;
    const nextEpoch = typeof next.state_epoch === "string" ? next.state_epoch : "";
    const currentEpoch = state.remoteState?.state_epoch || "";
    if (state.retiredStateEpochs?.has(nextEpoch) || (currentEpoch && !nextEpoch)) return;
    const restarted = Boolean(nextEpoch && nextEpoch !== currentEpoch);
    const currentRevision = Number(
      state.remoteState?.state_revision ?? state.remoteState?.revision ?? -1,
    );
    const nextRevision = Number(next.state_revision ?? next.revision ?? -1);
    if (
      state.remoteState
      && !restarted
      && Number.isFinite(currentRevision)
      && Number.isFinite(nextRevision)
      && nextRevision < currentRevision
    ) return;
    if (restarted) {
      if (!state.retiredStateEpochs) state.retiredStateEpochs = new Set();
      if (currentEpoch) state.retiredStateEpochs.add(currentEpoch);
      state.remoteState = null;
      state.limitedNotices.clear();
    }
    if (savedRoom && next.session_generation != null && savedRoom.generation !== next.session_generation) {
      forgetRoom();
      state.password = "";
      state.identityUserId = "";
      localStorage.removeItem(identityUserStorageKey);
      if (state.passwordInput) state.passwordInput.value = "";
      fail(Object.assign(new Error("Host 已开始新的场次，请重新扫码。"), {code:"session_changed"}));
      return;
    }
    notifyListLimits(next, "state");
    state.snapshotEpoch = state.epoch;
    state.remoteState = {
      ...state.remoteState,
      ...next,
      public_list_limits: next.public_list_limits || {},
      gatcha: next.gatcha || state.remoteState?.gatcha,
      gatcha_pool_config: next.gatcha_pool_config || state.remoteState?.gatcha_pool_config,
    };
    if (state.identityUserId && state.remoteState.session_user_edit_version >= 1) {
      const user = state.remoteState.session_user_entries?.find(user => user.id === state.identityUserId);
      const previous = state.identity;
      if (user) state.identity = user.name;
      else {
        state.identity = ""; state.identityUserId = "";
        localStorage.removeItem(identityUserStorageKey);
      }
      followIdentity(previous);
      localStorage.setItem(identityStorageKey, state.identity);
    }
    if (!notifyListeners) return;
    const data = JSON.stringify(localState(state.remoteState));
    for (const listener of listeners) listener({ type: "state", data });
  }

  // Public transport sends a validated catalog identity; Rust remains the
  // authority for source admission. Shared fixtures cover both input parsers.
  function youtubeVideoId(text) {
    const links = /(?:[a-z][a-z0-9+.-]*:\/\/|(?:(?:www|m|music)\.)?(?:youtube\.com|youtu\.be|youtube-nocookie\.com)\/)[A-Za-z0-9:/?&=#.%_+~@!$*\\-]+/giu;
    let selected = null;
    let invalidYoutube = false;
    for (const candidate of text.matchAll(links)) {
      if (candidate.index && /[a-z0-9_\-.@/=?&#%]/iu.test(text[candidate.index - 1])) continue;
      const link = candidate[0].replace(/[.,!;)\]}>"']+$/u, "").split(/[<>"']/u)[0];
      const schemeEnd = link.indexOf("://");
      const scheme = schemeEnd < 0 ? "https" : link.slice(0, schemeEnd).toLowerCase();
      const rest = schemeEnd < 0 ? link : link.slice(schemeEnd + 3);
      const slash = rest.indexOf("/");
      const authority = slash < 0 ? rest : rest.slice(0, slash);
      const tail = slash < 0 ? "" : rest.slice(slash + 1).split("#")[0];
      const host = authority.split("@").at(-1).split(":")[0].toLowerCase();
      if (!["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com", "youtu.be", "www.youtu.be", "youtube-nocookie.com", "www.youtube-nocookie.com"].includes(host)) continue;
      const queryStart = tail.indexOf("?");
      const path = queryStart < 0 ? tail : tail.slice(0, queryStart);
      const query = queryStart < 0 ? "" : tail.slice(queryStart + 1);
      let id = null;
      if (["http", "https"].includes(scheme) && authority.toLowerCase() === host && !link.includes("\\")) {
        if (["youtu.be", "www.youtu.be"].includes(host)) id = path;
        else if (path === "watch" && !host.endsWith("youtube-nocookie.com")) {
          const ids = query.split("&").filter(pair => pair.startsWith("v=")).map(pair => pair.slice(2));
          if (ids.length === 1) [id] = ids;
        } else {
          const parts = path.split("/");
          if (parts.length === 2 && ["shorts", "live", "embed", "v"].includes(parts[0])
              && (!host.endsWith("youtube-nocookie.com") || parts[0] === "embed")) id = parts[1];
        }
      }
      if (!id || !/^[A-Za-z0-9_-]{11}$/u.test(id)) { invalidYoutube = true; continue; }
      if (selected && selected !== id) throw new Error("Multiple YouTube videos found; paste one video link");
      selected = id;
    }
    if (!selected && invalidYoutube) throw new Error("Invalid YouTube video link");
    return selected;
  }

  function catalogId(value, selectedPage) {
    const text = String(value || "").trim();
    const youtubeId = youtubeVideoId(text);
    if (youtubeId) {
      if (selectedPage && Number(selectedPage) !== 1) throw new Error("Invalid YouTube video link");
      return `youtube:${youtubeId}`;
    }
    const match = text.match(/(BV[0-9A-Za-z]{10})/u);
    if (!match) throw new Error("请输入 BV 号、包含 BV 号的 Bilibili 链接或 YouTube 链接；公网版不支持 av 号和 b23.tv 短链接");
    let page = Number(selectedPage || 0);
    if (!page) {
      try { page = Number(new URL(text).searchParams.get("p") || 1); } catch { page = 1; }
    }
    return page > 1 ? `${match[1]}_p${Math.trunc(page)}` : match[1];
  }

  function publicSearchItem(item) {
    const url = itemUrl(item);
    return { ...item, url, original_url: url, resolved_url: url };
  }

  function publicCatalogPayload(payload) {
    const data = payload && typeof payload === "object" ? payload : {};
    return {
      ...data,
      items: (Array.isArray(data.items) ? data.items : []).map(publicSearchItem),
    };
  }

  async function fetchInternet(input, init = {}) {
    const url = new URL(typeof input === "string" ? input : input.url, global.location.href);
    if (url.origin !== global.location.origin || !url.pathname.startsWith("/api/")) {
      return nativeFetch(input, init);
    }
    if(init.signal?.aborted)throw Object.assign(new Error("Request canceled"),{name:"AbortError"});
    // A playback command means the moment it was pressed. Held until the room
    // returns, or sent before its state has, it would reach another song.
    if (hasBeenReady && !state.sessionReady && url.pathname.startsWith("/api/player/") && String(init.method || "GET").toUpperCase() === "POST") {
      return jsonResponse({ ok: false, code: "remote_disconnected", error: translatedCopy("internetRemote.notConnected", "尚未连接 Host") }, 503);
    }
    // The category limit arrives with state.get, after authentication.
    if (!state.authorized || (url.pathname === "/api/d1/category-browse" && !state.sessionReady)) {
      if(!init.signal)await ready();
      else await new Promise((resolve,reject)=>{
        const signal=init.signal,abort=()=>reject(Object.assign(new Error("Request canceled"),{name:"AbortError"}));
        signal.addEventListener("abort",abort,{once:true});
        ready().then(resolve,reject).finally(()=>signal.removeEventListener("abort",abort));
      });
    }
    const method = String(init.method || "GET").toUpperCase();
    let body = {};
    if (init.body) {
      try { body = JSON.parse(String(init.body)); } catch { return jsonResponse({ ok: false, error: "请求格式无效" }, 400); }
    }
    const releaseRevisionMutation = isRevisionBoundMutation(method, url.pathname)
      ? await acquireRevisionMutationTurn()
      : null;
    try {
      let response;
      if (method === "POST" && url.pathname === "/api/ktv/remote") {
        const {operation,...fields}=body.request||{};
        if (!/^ktv\.(status\.get|scan\.(request|accept|decline|submit|cancel)|authorization\.(check|link\.get|resume\.request))$/.test(operation||"")) {
          return jsonResponse({ok:false,code:"ktv_invalid_request",error:"Invalid KTV request"},400);
        }
        if (hasKtvPresence() && !ktvBound && (!state.sessionReady || operation!=="ktv.status.get")) {
          throw new Error("KTV reconnecting");
        }
        response=operation==="ktv.status.get" && hasKtvPresence()
          ? await (ktvBound ? syncKtvPresence() : bindKtvPage())
          : await request(operation,fields,"control",25000,init.signal);
        return jsonResponse({ok:true,data:response.data});
      }
      if (method === "GET" && url.pathname === "/api/remote-identity") {
        return jsonResponse({ ok: true, data: { registered: state.authorized && Boolean(state.identity), name: state.identity, user_id: state.identityUserId, session_id: identitySessionId() } });
      }
      if (method === "GET" && url.pathname === "/api/state") {
        response = await request("state.get", { since_revision: null }, "bulk");
        return jsonResponse({ ok: true, data: localState(response.data) });
      }
      if (method === "GET" && url.pathname === "/api/remote/past-names") {
        response = await request("session.past_names", {}, "bulk");
        return jsonResponse({ ok: true, data: response.data });
      }
      if (method === "GET" && url.pathname === "/api/stats/summary" && url.searchParams.has("scope")) {
        const fields = {};
        for (const key of ["scope", "range", "singer"]) if (url.searchParams.has(key)) fields[key] = url.searchParams.get(key);
        fields.access_revision = String(state.remoteState?.capabilities?.stats_v2?.access_revision ?? "");
        // Aborting also drops the pending entry, which names the selected profile.
        response = await request("stats.summary.v2", fields, "bulk", 15_000, init.signal);
        return jsonResponse({ ok: true, data: response.data });
      }
      if (method === "GET" && url.pathname === "/api/stats/summary") {
        response = await request("stats.summary", { range: url.searchParams.get("range") ?? "all" }, "bulk");
        return jsonResponse({ ok: true, data: response.data });
      }
      if (method === "GET" && (url.pathname === "/api/catalog/search" || url.pathname === "/api/lark/search")) {
        if (url.searchParams.has("table")) {
          return jsonResponse({ ok: false, code: "catalog_table_retired", error: "Feishu table selection has been retired" }, 410);
        }
        response = await request("catalog.search", { query: url.searchParams.get("q") || "", limit: Math.min(80, Number(url.searchParams.get("limit") || 80)), offset: Number(url.searchParams.get("offset") || 0) }, "bulk");
        return jsonResponse({ ok: true, data: publicCatalogPayload(response.data) });
      }
      if (method === "GET" && url.pathname === "/api/gatcha/search") {
        response = await request("gatcha.search", { query: url.searchParams.get("q") || "", limit: Math.min(80, Number(url.searchParams.get("limit") || 80)), offset: Number(url.searchParams.get("offset") || 0) }, "bulk");
        return jsonResponse({ ok: true, data: publicCatalogPayload(response.data) });
      }
      if (method === "GET" && url.pathname === "/api/d1/browse") {
        const offset = Math.max(0, Number(url.searchParams.get("offset") || 0));
        response = await request("catalog.browse", {
          ...(offset ? {offset} : {}),
          kind: url.searchParams.get("kind") === "artist" ? "artist" : "name",
          letter: url.searchParams.get("letter") || "",
          query: url.searchParams.get("q") || "",
          tag: url.searchParams.get("tag") || "",
          locale: url.searchParams.get("locale") || "",
          limit: Math.min(100, Math.max(1, Number(url.searchParams.get("limit") || 100))),
        }, "bulk");
        return jsonResponse({ ok: true, data: publicCatalogPayload(response.data) });
      }
      if (method === "GET" && url.pathname === "/api/d1/category-browse") {
        const tags = url.searchParams.getAll("tag");
        const tag45s = url.searchParams.getAll("tag45");
        // Older Hosts disconnect the peer on an invalid request body.
        if (tags.length > state.categoryTagLimit || tag45s.length > state.categoryTagLimit) {
          return jsonResponse({ ok: false, code: "catalog_category_limit",
            error: translatedCopy("search.categoryHostLimit", "此分类的标签数超过主机上限。请更新主机或选择其他分类。") }, 400);
        }
        response = await request("catalog.category_browse", {
          tags, tag45s,
          query: url.searchParams.get("q") || "",
          offset: Math.max(0, Number(url.searchParams.get("offset") || 0)),
          limit: Math.min(100, Math.max(1, Number(url.searchParams.get("limit") || 100))),
        }, "bulk");
        return jsonResponse({ ok: true, data: publicCatalogPayload(response.data) });
      }
      if (method === "GET" && url.pathname === "/api/gatcha/browse") {
        response = await request("gatcha.browse", {
          uid: url.searchParams.get("uid") || "",
          query: url.searchParams.get("q") || "",
          offset: Math.max(0, Number(url.searchParams.get("offset") || 0)),
          limit: Math.min(100, Math.max(1, Number(url.searchParams.get("limit") || 100))),
        }, "bulk");
        return jsonResponse({ ok: true, data: publicCatalogPayload(response.data) });
      }
      if (method === "GET" && url.pathname === "/api/gatcha/favlist/browse") {
        response = await request("gatcha.favlist_browse", {
          folder_id: url.searchParams.get("folder_id") || "",
          query: url.searchParams.get("q") || "",
          offset: Math.max(0, Number(url.searchParams.get("offset") || 0)),
          limit: Math.min(100, Math.max(1, Number(url.searchParams.get("limit") || 100))),
        }, "bulk");
        return jsonResponse({ ok: true, data: publicCatalogPayload(response.data) });
      }
      if (method === "GET" && url.pathname === "/api/gatcha/pool-config") {
        response = await request("gatcha.pool_config_get", {}, "bulk");
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      if (method === "GET" && url.pathname === "/api/gatcha/candidate") {
        response = await request("gatcha.candidate", {}, "bulk");
        return jsonResponse({ ok: true, data: publicSearchItem(response.data || {}) });
      }
      if (method === "POST" && ["/api/remote-identity/register", "/api/remote-identity/rename"].includes(url.pathname)) {
        const requestedName = String(body.name || "").trim();
        const rename = url.pathname.endsWith("/rename");
        if (rename && !(state.remoteState?.session_user_edit_version >= 1)) {
          return jsonResponse({ ok: false, code: "session_user_edit_unavailable", error: "这台 Host 的版本还不能改名，请先更新 Host" }, 409);
        }
        const previousIdentity = state.identity;
        response = await request(rename ? "session.rename" : "session.set_identity", rename ? {
          name: requestedName, user_id: body.user_id || state.identityUserId,
          expected_name: body.expected_name || state.identity,
        } : { name: requestedName });
        if (response.data?.state) publishState(response.data.state);
        // The state response may have lost to a newer broadcast. Resolve the
        // ID in the latest accepted roster rather than restoring an old name.
        const userId = rename ? body.user_id || state.identityUserId : "";
        const user = state.remoteState?.session_user_entries?.find(user => userId ? user.id === userId : user.name === String(response.data?.name || requestedName));
        state.identity = user?.name || String(response.data?.name || requestedName).trim();
        state.identityUserId = user?.id || userId;
        if (state.remoteState?.session_user_edit_version >= 1 && !user) { state.identity = ""; state.identityUserId = ""; }
        followIdentity(previousIdentity);
        rememberIdentity();
        return jsonResponse({ ok: true, data: { registered: Boolean(state.identity), name: state.identity, user_id: state.identityUserId, session_id: identitySessionId() } });
      }
      if (method === "POST" && url.pathname === "/api/gatcha/pool-config") {
        response = await request("gatcha.pool_config_set", {
          ...(body.scope ? { scope: body.scope } : {}),
          uid_weight: Number(body.uid_weight ?? 50),
          favlist_weight: Number(body.favlist_weight ?? 50),
          excluded_uids: Array.isArray(body.excluded_uids) ? body.excluded_uids.map(String) : [],
          excluded_favlist_folders: Array.isArray(body.excluded_favlist_folders) ? body.excluded_favlist_folders.map(String) : [],
        });
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      if (method === "POST" && url.pathname === "/api/gatcha/uids/preview") {
        response = await request("gatcha.uid_preview", { uid: String(body.uid || "") }, "bulk", 120_000);
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      if (method === "POST" && url.pathname === "/api/gatcha/uids/add") {
        response = await request("gatcha.uid_add", { uid: String(body.uid || "") }, "bulk", 300_000);
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      if (method === "POST" && url.pathname === "/api/gatcha/source/remove") {
        response = await request("gatcha.source_remove", {
          source: String(body.source || ""), id: String(body.id || ""),
        });
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      if (method === "POST" && url.pathname === "/api/gatcha/refresh") {
        response = await request("gatcha.refresh", {}, "bulk", 30_000);
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      if (method === "POST" && url.pathname === "/api/gatcha/favlist/preview") {
        response = await request("gatcha.favlist_preview", { uid: String(body.uid || "") }, "bulk", 120_000);
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      if (method === "POST" && url.pathname === "/api/gatcha/favlist") {
        response = await request("gatcha.favlist_refresh", {
          uid: String(body.uid || ""),
          folder_ids: Array.isArray(body.folder_ids) ? body.folder_ids.map(String) : [],
          ...(body.folder_titles ? {folder_titles: body.folder_titles} : {}),
        }, "bulk", 300_000);
        return jsonResponse({ ok: true, data: response.data || {} });
      }
      // A Host that does not say who is away does not know this request either.
      if (method === "POST" && url.pathname === "/api/session-users/away"
        && state.remoteState?.session_user_entries?.some(user => typeof user.away === "boolean")) {
        response = await request("session.set_away", { away: body.away === true });
      } else if (method === "POST" && url.pathname === "/api/playlist/add") {
        response = await request("playlist.add", {
          catalog_item_id: catalogId(body.url, body.selected_video_page),
          position: body.position === "next" ? "next" : "tail",
          allow_repeat: Boolean(body.allow_repeat),
          selected_video_page: body.selected_video_page,
          selected_audio_pages: body.selected_audio_pages,
          expected_revision: expectedRevision(),
        }, "control", playlistAddRequestTimeoutMs);
      } else if (method === "POST" && url.pathname === "/api/playlist/reorder") {
        response = await request("playlist.move", { item_id: String(body.item_id || ""), target_index: Number(body.index || 0), expected_queue_version: body.expected_queue_version, expected_revision: expectedRevision() });
      } else if (method === "POST" && url.pathname === "/api/playlist/resort") {
        response = await request("playlist.resort", { expected_queue_version: body.expected_queue_version, expected_revision: expectedRevision() });
      } else if (method === "POST" && ["/api/playlist/remove", "/api/playlist/move-next", "/api/playlist/play-now"].includes(url.pathname)) {
        const kinds = {
          "/api/playlist/remove": "playlist.remove",
          "/api/playlist/move-next": "playlist.move_next",
          "/api/playlist/play-now": "playlist.play_now",
        };
        response = await request(kinds[url.pathname], { item_id: String(body.item_id || ""), expected_queue_version: body.expected_queue_version, expected_revision: expectedRevision() });
      } else if (method === "POST" && url.pathname === "/api/cache/retry") {
        response = await request("cache.retry", {
          force: Boolean(body.force),
          item_id: String(body.item_id || ""),
          expected_item_incarnation_id: String(body.expected_item_incarnation_id || ""),
          expected_revision: expectedRevision(),
        });
      } else if (method === "POST" && url.pathname === "/api/cache/audio") {
        if (!Number.isSafeInteger(body.page) || body.page < 1 || body.page > 4294967295) throw new Error("Invalid audio page");
        response = await request("cache.retry", {audio_page:Number(body.page), force:false,
          item_id:String(body.item_id || ""), expected_item_incarnation_id:String(body.expected_item_incarnation_id || ""),expected_revision:expectedRevision()});
      } else if (method === "POST" && url.pathname === "/api/player/control") {
        const action = String(body.action || "");
        const kinds = {
          play: "playback.play",
          pause: "playback.pause",
          "toggle-play": "playback.toggle",
          "seek-relative": "playback.seek_relative",
          "seek-absolute": "playback.seek_absolute",
        };
        const payload = {
          item_id: String(body.item_id || ""),
          playback_generation: Number(body.playback_generation),
        };
        if (action === "seek-relative") payload.delta_seconds = Number(body.delta_seconds || 0);
        if (action === "seek-absolute") payload.target_seconds = Math.max(0, Math.round(Number(body.target_seconds || 0)));
        response = await request(kinds[action] || "playback.toggle", payload);
      } else if (method === "POST" && url.pathname === "/api/player/next") {
        response = await request("playback.next", {
          expected_queue_version: body.expected_queue_version,
          playback_generation: Number(body.playback_generation),
        });
      } else if (method === "POST" && url.pathname === "/api/player/output") {
        if (Object.keys(body).length !== 1 || !["splice", "gradual"].includes(body.offset_mode)) return jsonResponse({ok:false,code:"host_only"},403);
        response = await request("output.set_offset_mode", {offset_mode: body.offset_mode});
      } else if (method === "POST" && url.pathname === "/api/player/key-shift") {
        response = await request("player.set_key_shift", { key_shift: Number(body.key_shift || 0) });
      } else if (method === "POST" && url.pathname === "/api/player/volume") {
        if (body.volume_percent !== undefined) await request("player.set_volume", {
          volume_percent: Number(body.volume_percent),
          ...(body.expected_item_incarnation_id === undefined ? {} : { expected_item_incarnation_id: body.expected_item_incarnation_id }),
          ...(body.expected_receiver_connection === undefined ? {} : { expected_receiver_connection: body.expected_receiver_connection }),
        });
        if (body.is_muted !== undefined) response = await request("player.set_muted", {
          is_muted: Boolean(body.is_muted),
          ...(body.expected_receiver_connection === undefined ? {} : { expected_receiver_connection: body.expected_receiver_connection }),
        });
        else response = await request("state.get", { since_revision: null }, "bulk");
      } else if (method === "POST" && url.pathname === "/api/player/av-delay-action") {
        response = await request("player.av_delay_action", body);
        return jsonResponse({ ok: true, data: localState(response.data).player_settings.av_delay });
      } else if (method === "POST" && url.pathname === "/api/player/audio-variant") {
        response = await request("player.set_audio_variant", {
          item_id: String(body.item_id || ""),
          variant_id: String(body.variant_id || ""),
          expected_item_incarnation_id: String(body.expected_item_incarnation_id || ""),
          expected_revision: expectedRevision(),
        });
      } else if (method === "POST" && url.pathname === "/api/rating/submit") {
        response = await request("rating.submit", { play_id: String(body.play_id || ""), score: Number(body.score || 0) });
        return jsonResponse({ ok: true, data: response.data });
      } else if (method === "POST" && ["/api/rating/log", "/api/client/disconnect"].includes(url.pathname)) {
        return jsonResponse({ ok: true, data: {} });
      } else {
        const error = operationFailure("internet_remote_unavailable");
        notifyOperation(error);
        return jsonResponse({ ok: false, code: "internet_remote_unavailable", error }, 501);
      }
      const next = response?.data?.state || response?.data;
      if (next?.revision !== undefined) publishState(next);
      return jsonResponse({ ok: true, stale: Boolean(response?.stale), data: localState(next) });
    } catch (error) {
      const code = String(error?.code || "internet_remote_request_failed");
      const status = statsErrorStatus[code] || (code === "internet_remote_rate_limited" ? 429
        : code === "internet_remote_message_too_large" ? 413
          : code === "internet_remote_source_list_incomplete" ? 409 : 502);
      const failure = { ok: false, code, error: String(error?.message || error || "请求失败") };
      if (error?.completed === true) failure.completed = true;
      if (code === "manual_binding_required" && error?.payload?.binding) {
        failure.binding = error.payload.binding;
      }
      const recovery = code === "cast_recovering" ? castRecovery(error?.payload?.recovery) : undefined;
      if (recovery) failure.recovery = recovery;
      return jsonResponse(failure, status);
    } finally {
      releaseRevisionMutation?.();
    }
  }

  function createStateSource() {
    const handlers = new Map();
    const source = {
      addEventListener(type, callback) {
        if (!handlers.has(type)) handlers.set(type, new Set());
        handlers.get(type).add(callback);
      },
      removeEventListener(type, callback) {
        handlers.get(type)?.delete(callback);
      },
      close() {
        listeners.delete(dispatch);
        handlers.clear();
      },
    };
    function dispatch(event) {
      for (const callback of handlers.get(event.type) || []) callback(event);
    }
    listeners.add(dispatch);
    queueMicrotask(() => {
      if (state.authorized && state.remoteState) dispatch({ type: "state", data: JSON.stringify(localState(state.remoteState)),
        // Known from an earlier connection; this one has not reported yet.
        ...(state.snapshotEpoch !== state.epoch ? { replayed: true } : {}) });
      else dispatch({ type: "error" });
    });
    return source;
  }

  class InternetStateSource {
    constructor() {
      this.source = createStateSource();
    }

    addEventListener(type, callback) {
      this.source.addEventListener(type, callback);
    }

    removeEventListener(type, callback) {
      this.source.removeEventListener(type, callback);
    }

    close() {
      this.source.close();
    }
  }

  // This link can never work again: only a new code helps, so offer just that.
  function showDeadEnd(ended) {
    const { overlay } = state, page = global.document;
    overlay?.toggleAttribute?.("data-dead-end", ended);
    // The field or button that had the keyboard is gone with the form.
    if (ended && (page?.activeElement === page?.body || overlay?.contains?.(page.activeElement))) {
      overlay?.querySelector?.(".android-room-actions > .ghost-button:nth-child(2)")?.focus?.({preventScroll: true});
    }
  }

  function fail(error) {
    clearForegroundWindow();
    autoRetryStopped = true;
    recoveryStartedAt = null;
    joining = false;
    clearTimeout(joinDeadline);
    joinDeadline = null;
    const code = String(error?.code || (state.authorized ? "sync_failed" : "protocol_error"));
    retryOnForeground = hasBeenReady && ["host_offline", "signaling_timeout", "transport_timeout", "transport_failed", "sync_failed"].includes(code);
    if (["wrong_password", "room_expired", "session_changed"].includes(code)) forgetRoom();
    const configurationMessage = code === "internet_remote_ice_invalid" ? "连接配置无效，请联系房间管理员。"
      : code === "internet_remote_ice_expired" ? "中继凭据已过期，请重新连接。" : "";
    state.diagnostic?.fail(code);
    void state.diagnostic?.capture();
    const socket = state.socket;
    state.socket = null;
    clearTimeout(state.reconnectTimer);
    state.reconnectTimer = null;
    resetPeer();
    socket?.close(1000, "Connection failed");
    state.overlay?.classList.remove("hidden");
    reportJoinLayer();
    state.connectButton && (state.connectButton.disabled = false);
    state.connectButton?.removeAttribute("aria-busy");
    // The first failure in a browser adds the button for a new scan.
    setConnectionStatus(configurationMessage || String(error?.message || error || "连接失败"), true);
    showDeadEnd(code === "room_expired");
    global.dispatchEvent(new Event("remote-connection-failed"));
  }

  function handlePeerLoss() {
    // Both lanes and the peer can report the same loss after readiness has been cleared.
    if (state.peerRecovering) return;
    if (state.sessionReady) scheduleReconnect();
    else fail(Object.assign(new Error("设备连接失败。请检查网络和房间中继配置。"), { code: "transport_failed" }));
  }

  function scheduleReconnect() {
    if (leavingRoom || autoRetryStopped) return;
    if (!withinBudget()) return;
    if (hasBeenReady && recoveryStartedAt === null) recoveryStartedAt = Date.now();
    if (state.sessionReady) {
      state.peerRecovering = true;
      releaseTurn();
    }
    const wasAuthorized = state.authorized;
    state.sessionReady = false;
    stopHeartbeat();
    clearInvitationExpiry();
    if (state.authorized) {
      state.authorized = false;
      global.dispatchEvent(new Event("remote-invitation-changed"));
      if (!state.readyResolve) state.readyPromise = null;
    }
    if (wasAuthorized) {
      for (const listener of [...listeners]) listener({ type: "error" });
    }
    if (!navigator.onLine) {
      clearTimeout(state.reconnectTimer);
      state.reconnectTimer = null;
    }
    if (recoveryStartedAt === null || !state.password || !withinBudget() || !navigator.onLine || state.reconnectTimer) return;
    ensureReadyPromise();
    setConnectionStatus("remote.waitingHost");
    scheduleSignalingRetry(state.reconnectAttempts, connectSignaling);
    state.reconnectAttempts += 1;
  }

  function scheduleSignalingRetry(attempt, retry) {
    const base = Math.min(30_000, 800 * (2 ** Math.min(6, attempt)));
    const delay = Math.round(base * (0.8 + 0.4 * Math.random()));
    const timer = setTimeout(() => {
      if (state.reconnectTimer !== timer) return;
      state.reconnectTimer = null;
      if (navigator.onLine) retry();
    }, Math.min(delay, remainingBudget()));
    state.reconnectTimer = timer;
  }

  function retryFirstJoinNow() {
    if (!joining || state.authorized || state.socket || !state.password || !navigator.onLine) return;
    state.reconnectAttempts += 1;
    connectSignaling();
  }

  function reconnectNow() {
    if (leavingRoom) return false;
    if (!state.password) {
      ensureJoinOverlay();
      state.overlay.classList.remove("hidden");
      reportJoinLayer();
      return false;
    }
    autoRetryStopped = false;
    if (hasBeenReady && recoveryStartedAt === null) recoveryStartedAt = Date.now();
    state.reconnectAttempts = 0;
    clearTimeout(state.reconnectTimer);
    state.reconnectTimer = null;
    if (!withinBudget() || !navigator.onLine) return false;
    connectSignaling();
    return Boolean(state.socket);
  }

  function disconnect() {
    clearForegroundWindow();
    autoRetryStopped = true;
    recoveryStartedAt = null;
    hasBeenReady = false;
    joining = false;
    clearTimeout(joinDeadline);
    joinDeadline = null;
    clearTimeout(state.reconnectTimer);
    state.reconnectTimer = null;
    stopHeartbeat();
    state.password = "";
    state.readyPromise = null;
    state.readyResolve = null;
    const socket = state.socket;
    state.socket = null;
    ktvConnection = null;
    resetPeer();
    clearTimeout(credentialTimer);
    iceProvisioning.reset();
    socket?.close(1000, "Remote closed");
  }

  // Explicit exit retires this document. Ordinary visibility changes
  // continue to use the same page key, away grace and Host approval protocol.
  async function leaveRoom(forFallback = false) {
    if (leavingRoom) return;
    leavingRoom = true;
    if (!forFallback) forgetRoom();
    let timer;
    try {
      const depart = async () => {
        if (ktvBinding) await ktvBinding;
        if (ktvConnection && state.authorized) await syncKtvPresence(true);
      };
      await Promise.race([depart(), new Promise(resolve => { timer = setTimeout(resolve, 2500); })]);
    } catch { /* A broken channel is retired by its Host lease. */ }
    finally {
      clearTimeout(timer);
      disconnect();
      if (androidRoom) notifyAndroid("room-left");
      else global.location.reload();
    }
  }

  async function ready() {
    const firstVisit = !state.overlay;
    ensureJoinOverlay();
    ensureReadyPromise();
    if (firstVisit && savedRoom && state.identity) {
      state.passwordInput.value = state.password;
      state.connectButton.disabled = true;
      state.connectButton.setAttribute("aria-busy", "true");
      hasBeenReady = true;
      recoveryStartedAt = Date.now();
      armCredentialExpiry();
      startForegroundWindow();
      connectSignaling();
    }
    if (state.sessionReady) return;
    return state.readyPromise;
  }

  global.addEventListener("online", refreshHeartbeatAfterForeground);
  global.addEventListener("focus", refreshHeartbeatAfterForeground);
  global.addEventListener("remote-foreground", refreshHeartbeatAfterForeground);
  document.addEventListener("resume", refreshHeartbeatAfterForeground);
  global.addEventListener("offline", scheduleReconnect);
  global.addEventListener("pageshow", refreshHeartbeatAfterForeground);
  document.addEventListener("visibilitychange", refreshHeartbeatAfterForeground);
  if (androidRoom) document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      clearTimeout(joinDeadline);
      joinDeadline = null;
    } else armJoinDeadline();
  });
  document.documentElement.dataset.remoteTransport = "internet-pending";
  // The room carries BV and YouTube IDs only.
  document.getElementById?.("url-input")?.setAttribute("data-i18n-placeholder", "internetRemote.urlPlaceholder");
  global.fetch = fetchInternet;
  global.EventSource = InternetStateSource;
  // Read-only sharing of the invitation already supplied to this client.
  // Never include the password in the URL or send invitation data to a QR service.
  function invitation() {
    const expires = Number(fragment.get("expires"));
    if (!state.authorized || !state.password || !Number.isFinite(expires)
      || expires <= Date.now()) return null;
    const url = new URL("/remote.html", global.location.origin);
    url.hash = new URLSearchParams({ room: roomId, join: joinToken, expires: String(expires) }).toString();
    return { url: url.href, password: state.password };
  }
  function armInvitationExpiry() {
    clearInvitationExpiry();
    const remainingMs = Number(fragment.get("expires")) - Date.now();
    if (!state.authorized || !(remainingMs > 0 && remainingMs <= 2_147_483_647)) return;
    const epoch = state.epoch;
    const timer = setTimeout(() => {
      if (state.invitationExpiryTimer !== timer || state.epoch !== epoch || !state.authorized) return;
      state.invitationExpiryTimer = null;
      expireRoom();
      // Expire the invitation display without disrupting a healthy session.
      global.dispatchEvent(new Event("remote-invitation-changed"));
    }, remainingMs);
    state.invitationExpiryTimer = timer;
  }
  function clearInvitationExpiry() {
    if (state.invitationExpiryTimer && savedRoom) {
      armCredentialExpiry();
    }
    clearTimeout(state.invitationExpiryTimer);
    state.invitationExpiryTimer = null;
  }
  global.BilikaraRemoteTransport = Object.freeze({
    mode: "internet",
    supportsKtvPresence: hasKtvPresence,
    reportKtvAway(leaving) {
      if (ktvBound && state.authorized) void syncKtvPresence(leaving).catch(() => {});
    },
    invitation,
    ready,
    localize,
    fetch: fetchInternet,
    createStateSource,
    disconnect,
    forgetRoom,
    reconnectNow,
    ...(androidRoom ? {leaveAndroidRoom:leaveRoom} : {leaveBrowserRoom:() => leaveRoom()}),
    isSupported: () => Boolean(lowLevel && typeof RTCPeerConnection === "function"),
  });
  global.BilikaraInternetRemoteDiagnostics = Object.freeze({
    getSnapshot: () => state.diagnostic?.snapshot() || state.lastDiagnostic,
  });
})(globalThis);
