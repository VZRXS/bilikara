// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Native playback engine bridge for the Host (GStreamer, Android, iOS,
 * macOS and Windows).
 *
 * Rust AppState remains the business authority. The Host page binds one
 * already-claimed program to the native engine through this module; the
 * engine executes it and reports identity-bound observations. Completion is an
 * observation only: the existing generation-checked Host transition requests
 * Next. Video frames are composited by the shell beneath the transparent
 * stage and never cross JavaScript IPC.
 *
 * Retirement contract: a stopped execution (or a replaced document) counts as
 * retired only when its backend confirms that the audio sink is gone. A lost
 * reply, a timeout or an unconfirmed close never resolves the retirement as
 * failed: the bridge keeps re-confirming (idempotent stop, status query) so a
 * delayed acknowledgement releases the fence. A backend that is unavailable
 * never started an execution and does not fence Legacy playback.
 */
(() => {
  "use strict";
  const OBSERVATION_EVENT = "media-engine://observation";
  const fields = ["playback_generation", "item_id", "item_incarnation_id",
    "selected_audio_variant_id", "artifact_set_id"];
  const EXECUTION_ENGINES = ["android", "ios", "macos", "windows"];
  const COMMAND_TIMEOUT_MS = 12000;
  const SEEK_SETTLE_TIMEOUT_MS = 15000;
  // Consecutive poll failures for this long during playback are a lost
  // transport, reported like a fatal engine error.
  const TRANSPORT_LOSS_MS = 4000;
  // Every engine reports position at least every 250 ms while playing and
  // reports its own stalls after 5 s; silence this long is a lost engine.
  const OBSERVATION_SILENCE_MS = 15000;
  const RETRY_MIN_MS = 60;
  const RETRY_MAX_MS = 1000;
  const RESTOP_EVERY = 6;

  function same(left, right) {
    return Boolean(left && right && fields.every(key => left[key] === right[key]));
  }

  function failure(code) {
    return Object.assign(new Error(code), { name: "NativePlaybackError", code });
  }

  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

  // A deadline counts only the time in which the page ran. iOS freezes the page with
  // the App that left the screen, and a plain timer is overdue at the return, before
  // the player could report anything. Hidden there, it plays nothing to wait for.
  const DEADLINE_STEP_MS = 500;
  const FROZEN_GAP_MS = 2500;
  const resting = () => globalThis.document?.hidden === true
    && globalThis.document.documentElement?.dataset?.hostPlatform === "ios";
  const ran = gap => resting() ? 0 : Math.min(Math.max(0, gap), FROZEN_GAP_MS);
  function deadline(late, ms) {
    let left = ms, at = Date.now(), timer = null;
    const step = () => {
      timer = setTimeout(() => {
        const now = Date.now();
        left -= ran(now - at);
        at = now;
        if (left > 0) step();
        else late();
      }, Math.min(DEADLINE_STEP_MS, left));
    };
    step();
    return () => clearTimeout(timer);
  }

  function newDocumentId() {
    return globalThis.crypto?.randomUUID?.() || (Date.now() + "-" + Math.random());
  }

  /* Status bodies of every native transport share `retirement_pending` and,
   * for executions, `active_execution`. Anything else is not a confirmation. */
  function retiredIn(status, execution = null) {
    if (!status || typeof status !== "object" || status.retirement_pending !== false) return false;
    return !execution || status.active_execution !== execution;
  }

  /* Polls `check(attempt)` until it confirms retirement. Never settles false:
   * replacement playback stays fenced while the backend cannot confirm, and a
   * later confirmation (delayed reply, recovered device) releases it. */
  function untilRetired(check) {
    return (async () => {
      let delay = RETRY_MIN_MS;
      for (let attempt = 0; ; attempt += 1) {
        let confirmed = false;
        try { confirmed = await check(attempt); } catch { confirmed = false; }
        if (confirmed === true) return true;
        await sleep(delay);
        delay = Math.min(delay * 2, RETRY_MAX_MS);
      }
    })();
  }

  const transportObservers = new Set();
  function onTransportLost(observer) {
    transportObservers.add(observer);
    return () => transportObservers.delete(observer);
  }
  function transportLost(code) {
    for (const observer of [...transportObservers]) {
      try { observer(code); } catch { /* Observers own failures. */ }
    }
  }

  // Browser tests may install a deterministic engine bridge before the page
  // loads; production pages only ever use the shell bridges.
  function testBridge() {
    const bridge = globalThis.__BILIKARA_MEDIA_ENGINE_TEST_BRIDGE__;
    return bridge && typeof bridge.invoke === "function" && typeof bridge.listen === "function"
      ? bridge : null;
  }

  let androidBridge = null;
  let executionSequence = 0;
  function androidTransport() {
    const port = globalThis.BilikaraAndroidLocal;
    if (!port?.postMessage) return null;
    if (androidBridge?.port === port) return androidBridge;
    let sequence = 0;
    const pending = new Map();
    // Every request names this document; the activity retires an execution
    // owned by an earlier document of the same WebView before serving it.
    const document = newDocumentId();
    port.onmessage = ({ data }) => {
      let message;
      try { message = JSON.parse(data); } catch { return; }
      if (message.observation) {
        for (const listener of [...observers]) {
          try { listener(message.observation); } catch { /* Observers own failures. */ }
        }
      }
      pending.get(message.id)?.(message.result);
    };
    const call = (method, body) => new Promise((resolve, reject) => {
      const id = ++sequence;
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(failure("native-command-timeout"));
      }, method === "command" || method === "document" ? COMMAND_TIMEOUT_MS : 2500);
      pending.set(id, result => {
        clearTimeout(timer);
        pending.delete(id);
        resolve(result);
      });
      try { port.postMessage(JSON.stringify({ id, method, body, document })); }
      catch (error) { clearTimeout(timer); pending.delete(id); reject(error); }
    });
    androidBridge = { port, call, status: () => call("status") };
    void call("document", null).catch(() => {});
    return androidBridge;
  }

  let iosBridge = null;
  let desktopMediaPlatform = null;
  function desktopNativeTransport() {
    const invoke = globalThis.__TAURI__?.core?.invoke;
    if (typeof invoke !== "function"
      || globalThis.document?.documentElement?.dataset?.hostPlatform !== "desktop"
      || !/Macintosh|Mac OS X|Windows/i.test(String(globalThis.navigator?.userAgent || ""))) return null;
    if (desktopMediaPlatform) return desktopMediaPlatform;
    const document = newDocumentId();
    const send = (method, body) => invoke("apple_native_media_request", { document, request: {method, body} });
    // Document admission waits while a previous document's sink is not yet
    // confirmed retired, and retries transport failures. It settles only as
    // admitted or as an explicitly unavailable backend (nothing to retire).
    const admission = (async () => {
      let delay = RETRY_MIN_MS;
      for (;;) {
        let result = null;
        try { result = await send("document", null); } catch { result = null; }
        if (result?.accepted === true) return result;
        if (result && result.retirement_pending === false) return result;
        await sleep(delay);
        delay = Math.min(delay * 2, RETRY_MAX_MS);
      }
    })();
    globalThis.addEventListener?.("pagehide", () => { void send("retire", null).catch(() => {}); }, {once:true});
    let surfaceSequence = 0;
    desktopMediaPlatform = {
      available: () => true,
      async nativeMedia(method, body) {
        if (method === "surface") body = { ...body, sequence: ++surfaceSequence };
        const admitted = await admission;
        if (admitted?.accepted !== true) {
          if (method === "status") return { ...admitted };
          throw failure(admitted?.code || "native-unavailable");
        }
        return send(method, body);
      }
    };
    return desktopMediaPlatform;
  }
  function iosTransport() {
    const platform = globalThis.BilikaraIosPlatform || desktopNativeTransport();
    if (!platform?.available?.() || typeof platform.nativeMedia !== "function") return null;
    if (iosBridge?.platform === platform) return iosBridge;
    const pending = new Map();
    const early = new Map();
    let timer = null, polling = false, admission = Promise.resolve(), failedAt = 0, failingFor = 0;
    const schedule = () => {
      if (timer !== null || polling || (!pending.size && !observers.size)) return;
      timer = setTimeout(poll, 60);
    };
    async function poll() {
      timer = null;
      if (polling) return;
      polling = true;
      try {
        const response = await platform.nativeMedia("poll", null);
        if (!Array.isArray(response?.messages)) throw failure("native-invalid-poll");
        failedAt = 0;
        for (const message of response.messages) {
          if (message.observation) {
            for (const listener of [...observers]) {
              try { listener(message.observation); } catch { /* Observers own failures. */ }
            }
          } else if (Number.isSafeInteger(message.ticket)) {
            const request = pending.get(message.ticket);
            if (request) {
              pending.delete(message.ticket);
              request.cancel();
              request.resolve(message.result);
            } else {
              if (early.size >= 32) early.delete(early.keys().next().value);
              early.set(message.ticket, message.result);
            }
          }
        }
      } catch {
        // Commands own their deadlines; a sustained failure while observers
        // depend on the poll is a lost engine for the active execution.
        const now = Date.now();
        failingFor = failedAt ? failingFor + ran(now - failedAt) : 0;
        failedAt = now;
        if (failingFor >= TRANSPORT_LOSS_MS) {
          failingFor = 0;
          transportLost("native-transport-lost");
        }
      }
      finally {
        polling = false;
        schedule();
      }
    }
    iosBridge = {
      platform, schedule,
      status: () => platform.nativeMedia("status", null),
      async call(method, body) {
        // Desktop IPC can schedule independent invokes on different threads.
        // Serialize admission in UI order; release the fence once a ticket
        // arrives, without waiting for the worker's asynchronous completion.
        const request = method === "command"
          ? admission.then(() => platform.nativeMedia(method, body))
          : platform.nativeMedia(method, body);
        if (method === "command") admission = request.then(() => {}, () => {});
        const result = await request;
        if (method === "surface" && result?.accepted === false) throw failure(result.code || "native-surface-unavailable");
        if (method !== "command" || !Number.isSafeInteger(result?.ticket)) return result;
        const ticket = result.ticket;
        if (early.has(ticket)) {
          const reply = early.get(ticket);
          early.delete(ticket);
          return reply;
        }
        return new Promise((resolve, reject) => {
          const cancel = deadline(() => {
            pending.delete(ticket);
            reject(failure("native-command-timeout"));
          }, COMMAND_TIMEOUT_MS);
          pending.set(ticket, {resolve, cancel});
          schedule();
        });
      },
    };
    return iosBridge;
  }

  // GStreamer commands run off the shell's UI thread. Issue them one at a
  // time so the engine sees them in the page's order.
  let gstreamerCommands = Promise.resolve();
  function tauriInvoke() {
    const bridge = testBridge();
    if (bridge) return bridge.invoke;
    const android = androidTransport();
    if (android) return (command, args = {}) => {
      switch (command) {
        case "get_media_engine_status": return android.call("status");
        case "set_media_engine_preference": return android.call("preference", args);
        case "set_media_engine_surface": return android.call("surface", args.surface);
        case "media_engine_command": return android.call("command", args.command);
        default: return Promise.resolve(null);
      }
    };
    const ios = iosTransport();
    if (ios) return (command, args = {}) => {
      switch (command) {
        case "get_media_engine_status": return ios.call("status", null);
        case "set_media_engine_preference": return ios.call("preference", args);
        case "set_media_engine_surface": return ios.call("surface", args.surface);
        case "media_engine_command": return ios.call("command", args.command);
        case "get_media_engine_snapshot": return ios.call("snapshot", null);
        default: return Promise.resolve(null);
      }
    };
    const invoke = globalThis.__TAURI__?.core?.invoke;
    if (typeof invoke !== "function") return null;
    return (command, args) => {
      if (command !== "media_engine_command") return invoke(command, args);
      const result = gstreamerCommands.then(() => invoke(command, args));
      gstreamerCommands = result.then(() => {}, () => {});
      return result;
    };
  }

  function tauriListen() {
    const bridge = testBridge();
    if (bridge) return bridge.listen;
    const listen = globalThis.__TAURI__?.event?.listen;
    return typeof listen === "function" ? listen : null;
  }

  async function status() {
    const invoke = tauriInvoke();
    if (!invoke) return null;
    try {
      return await invoke("get_media_engine_status");
    } catch {
      return null;
    }
  }

  /* Status reader of the transport that reports document retirement. */
  function documentStatus() {
    if (testBridge()) return null;
    const android = androidTransport();
    if (android) return () => android.status();
    const ios = iosTransport();
    if (ios) return () => ios.status();
    const invoke = globalThis.__TAURI__?.core?.invoke;
    return typeof invoke === "function" ? () => invoke("get_media_engine_status") : null;
  }

  /* Resolves true once no execution of an earlier document can still own an
   * audio sink. It never resolves false (see the retirement contract). */
  function confirmDocumentRetired() {
    const read = documentStatus();
    if (!read) return null;
    return untilRetired(async () => retiredIn(await read()));
  }

  async function setPreference(engine) {
    const invoke = tauriInvoke();
    if (!invoke) throw failure("unavailable");
    const result = await invoke("set_media_engine_preference", { engine });
    if (result?.accepted === false) throw failure(String(result.code || "preference-rejected"));
    return result;
  }

  async function command(payload) {
    const invoke = tauriInvoke();
    if (!invoke) return { accepted: false, code: "unavailable" };
    try {
      const result = await invoke("media_engine_command", { command: payload });
      return result && typeof result === "object" ? result : { accepted: false, code: "invalid-response" };
    } catch (error) {
      return { accepted: false, code: String(error?.code || error?.message || error || "invoke-failed") };
    }
  }

  async function snapshot() {
    const invoke = tauriInvoke();
    if (!invoke) return null;
    try {
      return await invoke("get_media_engine_snapshot");
    } catch {
      return null;
    }
  }

  let listenerPromise = null;
  const observers = new Set();
  function ensureListener() {
    if (listenerPromise) return listenerPromise;
    if (androidTransport() && !testBridge()) return Promise.resolve(true);
    const ios = !testBridge() && iosTransport();
    if (ios) {
      ios.schedule();
      return Promise.resolve(true);
    }
    const listen = tauriListen();
    if (!listen) return Promise.resolve(false);
    listenerPromise = Promise.resolve(listen(OBSERVATION_EVENT, (event) => {
      const observation = event?.payload;
      if (!observation || typeof observation !== "object") return;
      for (const observer of [...observers]) {
        try { observer(observation); } catch { /* Observer owns its failure. */ }
      }
    })).then(() => true, () => { listenerPromise = null; return false; });
    return listenerPromise;
  }

  function subscribe(observer) {
    observers.add(observer);
    void ensureListener();
    return () => observers.delete(observer);
  }

  /* Stage geometry for the shell compositor. Rectangles are CSS pixels of the
   * WebView; the shell applies the page zoom. Updates are coalesced per frame
   * and sent only when the visible rectangle changes. */
  function createSurfaceTracker(element, { label = "stage", onMeasure = null, onError = null, shown = null } = {}) {
    const invoke = tauriInvoke();
    let frame = null, lastKey = "", disposed = false, observer = null;
    const send = (surface) => {
      if (!invoke) return;
      // A monitor move or WebView zoom can change device pixels with the
      // same CSS rectangle. The shell still needs to recalculate the native bounds.
      const key = JSON.stringify([surface, window.devicePixelRatio]);
      if (key === lastKey) return;
      lastKey = key;
      invoke("set_media_engine_surface", { surface }).catch(error => {
        lastKey = "";
        if (!disposed) onError?.(error);
      });
    };
    const measure = () => {
      frame = null;
      if (disposed) return;
      if (!element?.isConnected) {
        send({ visible: false, x: 0, y: 0, width: 0, height: 0 });
        return;
      }
      const rect = element.getBoundingClientRect();
      // `shown` lets the owner yield the picture to another window (the
      // dual-screen Audience) without retiring the stage or its decoder.
      const visible = rect.width >= 2 && rect.height >= 2 && document.visibilityState !== "hidden"
        && (typeof shown !== "function" || shown() !== false);
      // Layout can move the stage without a window resize (window manager,
      // fonts, workspace changes); page-side holes follow every measurement.
      try { onMeasure?.(rect); } catch { /* the owner handles its own failure */ }
      send({ visible, x: Math.round(rect.x * 100) / 100, y: Math.round(rect.y * 100) / 100,
        width: Math.round(rect.width * 100) / 100, height: Math.round(rect.height * 100) / 100 });
    };
    const schedule = () => {
      if (disposed || frame !== null) return;
      frame = window.requestAnimationFrame(measure);
    };
    if (typeof ResizeObserver === "function") {
      observer = new ResizeObserver(schedule);
      observer.observe(element);
      observer.observe(document.documentElement);
    }
    window.addEventListener("resize", schedule);
    document.addEventListener("scroll", schedule, true);
    document.addEventListener("visibilitychange", schedule);
    // Transitions and fullscreen changes can move the stage without resizing it.
    const settle = window.setInterval(schedule, 500);
    schedule();
    return Object.freeze({
      element,
      label,
      refresh: schedule,
      dispose() {
        if (disposed) return;
        disposed = true;
        observer?.disconnect();
        window.removeEventListener("resize", schedule);
        document.removeEventListener("scroll", schedule, true);
        document.removeEventListener("visibilitychange", schedule);
        window.clearInterval(settle);
        if (frame !== null) window.cancelAnimationFrame(frame);
        lastKey = "";
        send({ visible: false, x: 0, y: 0, width: 0, height: 0 });
      },
    });
  }

  /* Media-element shaped read model over one native program. Existing Host
   * bookkeeping (status reports, presentation publication, Remote progress)
   * reads currentTime/duration/paused exactly as from the Legacy pair; every
   * write is routed to the engine for this exact program. */
  function createFacade(controller, role) {
    const target = new EventTarget();
    const dataset = { playerRole: role };
    Object.defineProperties(target, {
      bilikaraNative: { value: true },
      bilikaraNativeController: { value: controller },
      dataset: { value: dataset },
      currentTime: {
        get: () => controller.position(),
        set: (value) => { void controller.seek(Number(value), null).catch(() => {}); },
      },
      duration: { get: () => controller.duration() },
      paused: { get: () => !controller.intentPlaying() },
      ended: { get: () => controller.ended() },
      seeking: { get: () => controller.seeking() },
      readyState: { get: () => (controller.ready() ? 4 : 0) },
      error: { get: () => (controller.failure() ? { code: 4, message: controller.failure() } : null) },
      networkState: { get: () => (controller.ready() ? 1 : 2) },
      buffered: { get: () => ({ length: 0, start: () => 0, end: () => 0 }) },
      currentSrc: { get: () => "" },
      src: { get: () => "", set: () => {} },
      isConnected: { get: () => false },
      playbackRate: { get: () => 1, set: () => {} },
      defaultPlaybackRate: { get: () => 1, set: () => {} },
      controls: { get: () => false, set: () => {} },
      volume: { get: () => controller.volume(), set: () => {} },
      muted: { get: () => controller.muted(), set: () => {} },
      videoWidth: { get: () => 0 },
      videoHeight: { get: () => 0 },
    });
    target.play = () => controller.play();
    target.pause = () => { void controller.pause(); };
    target.load = () => {};
    target.focus = () => {};
    target.setAttribute = () => {};
    target.getAttribute = () => null;
    target.removeAttribute = () => {};
    target.hasAttribute = () => false;
    target.getVideoPlaybackQuality = () => ({
      droppedVideoFrames: 0,
      totalVideoFrames: controller.framesRendered(),
    });
    return target;
  }

  /* Wire settings (absolute values, clamped like the engines). */
  function mergeSettings(target, { volume, muted, keyShift, avDelayMs } = {}) {
    if (Number.isFinite(volume)) target.volume = Math.max(0, Math.min(4, volume));
    if (typeof muted === "boolean") target.muted = muted;
    if (Number.isFinite(keyShift)) target.key_shift = Math.max(-12, Math.min(12, keyShift));
    if (Number.isFinite(avDelayMs)) target.av_delay_ms = Math.max(-5000, Math.min(5000, Math.round(avDelayMs)));
    return target;
  }
  function settingsEqual(requested, acknowledged) {
    return Boolean(acknowledged)
      && Object.keys(requested).every(key => requested[key] === acknowledged[key]);
  }

  /* One controller per claimed program. All commands carry the full identity;
   * observations for any other identity are ignored. */
  function createController({ program, settings, engine = "gstreamer", clientId, onObservation = () => {} }) {
    const execution = EXECUTION_ENGINES.includes(engine) ? `${Date.now()}-${++executionSequence}` : null;
    const binding = execution ? { execution_id: execution } : {};
    const bound = Object.freeze(Object.fromEntries(fields.map(key => [key, program[key]])));
    const now = () => performance.now();
    const state = {
      ready: false, intent: false, playing: false, ended: false, failure: null,
      position: 0, positionAt: now(), duration: NaN, seq: 0, disposed: false,
      lastSeekId: 0, settledSeekId: 0, waiters: [], frames: 0,
      loadRequested: false, loadAccepted: false,
    };
    // Requested settings are what the Host wants; acknowledged ones are what
    // the engine accepted. A failed update keeps the request for a retry.
    const tuning = {
      requested: mergeSettings({}, settings || {}),
      acknowledged: null,
      failure: null,
      chain: Promise.resolve(true),
    };
    let unsubscribe = null, transportUnsubscribe = null, silence = null;
    const facades = {};

    const dispatch = (type) => {
      for (const facade of [facades.video, facades.audio]) {
        try { facade?.dispatchEvent(new Event(type)); } catch { /* ignore */ }
      }
    };

    const position = () => {
      let value = state.position;
      if (state.playing && !state.ended) value += (now() - state.positionAt) / 1000;
      if (Number.isFinite(state.duration) && state.duration > 0) value = Math.min(value, state.duration);
      return Math.max(0, value);
    };

    // A seek settles true only for its own id; an older seek superseded by a
    // later settlement resolves false, like a cancelled Legacy seek.
    const resolveWaiters = () => {
      const remaining = [];
      for (const waiter of state.waiters) {
        if (state.settledSeekId >= waiter.id) waiter.resolve(state.settledSeekId === waiter.id);
        else remaining.push(waiter);
      }
      state.waiters = remaining;
    };

    const rejectWaiters = () => {
      const waiters = state.waiters;
      state.waiters = [];
      for (const waiter of waiters) waiter.resolve(false);
    };

    const quiet = () => {
      silence?.();
      silence = null;
    };
    // Report a lost engine or transport exactly like a fatal engine error;
    // the Host's bounded fallback still waits for confirmed retirement.
    function lost(code) {
      if (state.disposed || state.failure || !state.loadRequested) return;
      quiet();
      state.failure = code;
      const wasPlaying = state.playing;
      state.playing = false;
      state.intent = false;
      rejectWaiters();
      if (wasPlaying) dispatch("pause");
      dispatch("error");
      try {
        onObservation(Object.freeze({
          type: "error", fatal: true, code, program: bound, synthetic: true,
          ...(execution ? { execution_id: execution } : {}),
        }));
      } catch { /* ignore */ }
    }
    const watch = () => {
      quiet();
      if (state.disposed || !state.playing || state.settledSeekId < state.lastSeekId) return;
      silence = deadline(() => lost("native-observation-timeout"), OBSERVATION_SILENCE_MS);
    };

    function accept(observation) {
      if (state.disposed || !same(observation?.program, bound)
        || (execution && observation.execution_id !== execution)) return false;
      const seq = Number(observation.seq);
      if (!Number.isSafeInteger(seq) || seq <= state.seq) return false;
      state.seq = seq;
      if (Number.isSafeInteger(observation.frames_rendered)) state.frames = observation.frames_rendered;
      const type = String(observation.type || "");
      const previousPlaying = state.playing;
      if (Number.isFinite(observation.position)) {
        state.position = Math.max(0, Number(observation.position));
        state.positionAt = now();
      }
      if (Number.isFinite(observation.duration) && observation.duration > 0) {
        const changed = state.duration !== Number(observation.duration);
        state.duration = Number(observation.duration);
        if (changed) dispatch("durationchange");
      }
      switch (type) {
        case "ready":
          state.ready = true;
          dispatch("loadedmetadata");
          dispatch("canplay");
          break;
        case "playing":
          state.playing = true;
          state.ended = false;
          state.intent = true;
          break;
        case "paused":
          state.playing = false;
          if (observation.intent === false) state.intent = false;
          break;
        case "seek-settled":
          state.settledSeekId = Math.max(state.settledSeekId, Number(observation.seek_id) || 0);
          resolveWaiters();
          dispatch("seeked");
          break;
        case "eos":
          state.playing = false;
          state.ended = true;
          state.intent = false;
          break;
        case "error":
          if (observation.fatal) {
            state.failure = String(observation.code || "native-error");
            state.playing = false;
            state.intent = false;
            rejectWaiters();
          }
          break;
        case "stopped":
          state.playing = false;
          break;
        default:
          break;
      }
      watch();
      if (previousPlaying !== state.playing) dispatch(state.playing ? "play" : "pause");
      if (type === "position" || type === "seek-settled") dispatch("timeupdate");
      if (type === "eos") dispatch("ended");
      if (type === "error" && observation.fatal) dispatch("error");
      try { onObservation(Object.freeze({ ...observation, program: bound })); } catch { /* ignore */ }
      return true;
    }

    const send = async (payload) => {
      if (state.disposed) return { accepted: false, code: "disposed" };
      return command({ ...payload, ...binding });
    };

    // Serialized: each update carries the complete requested values, so an
    // older reply can never overwrite a newer acknowledgement.
    function pushSettings() {
      const run = async () => {
        for (;;) {
          if (state.disposed) return false;
          // An execution's load carries its settings atomically.
          if (execution && !state.loadAccepted) return true;
          const snapshot = { ...tuning.requested };
          if (settingsEqual(snapshot, tuning.acknowledged)) return true;
          const result = await send({ op: "settings", ...(execution ? { program: bound } : {}), ...snapshot });
          if (state.disposed) return false;
          if (!result.accepted) {
            tuning.failure = String(result.code || "settings-rejected");
            return false;
          }
          tuning.acknowledged = snapshot;
          tuning.failure = null;
        }
      };
      tuning.chain = tuning.chain.then(run, run);
      return tuning.chain;
    }

    // Stop is idempotent on every engine. Retirement is confirmed by the stop
    // reply or by backend status; a lost reply re-stops periodically.
    async function retire() {
      const payload = { op: "stop", program: bound, ...binding };
      const stopped = await command(payload);
      if (stopped.accepted) return true;
      // A repeated stop must not hold the status checks behind its own
      // deadline: at most one is in flight and its acceptance also confirms.
      let restopping = false, restopped = false;
      return untilRetired(async (attempt) => {
        if (restopped) return true;
        if (execution) {
          const transport = androidTransport() || iosTransport();
          if (retiredIn(await transport?.status?.(), execution)) return true;
        } else {
          // GStreamer executes one program; a newer load already retired it.
          const current = await snapshot();
          if (current && typeof current === "object" && !same(current.engine?.program, bound)) return true;
        }
        if (!restopping && attempt % RESTOP_EVERY === RESTOP_EVERY - 1) {
          restopping = true;
          void command(payload).then((again) => {
            restopping = false;
            if (again.accepted) restopped = true;
          });
        }
        return restopped;
      });
    }

    let stopping = null;
    const controller = {
      program: bound,
      execution,
      position,
      duration: () => state.duration,
      intentPlaying: () => state.intent,
      observedPlaying: () => state.playing,
      ended: () => state.ended,
      ready: () => state.ready,
      failure: () => state.failure,
      seeking: () => state.settledSeekId < state.lastSeekId,
      volume: () => Math.min(1, (tuning.acknowledged ?? tuning.requested).volume ?? 1),
      muted: () => Boolean((tuning.acknowledged ?? tuning.requested).muted),
      settingsFailure: () => tuning.failure,
      settingsAcknowledged: () => settingsEqual(tuning.requested, tuning.acknowledged),
      framesRendered: () => state.frames,
      accept,
      async load({ videoUrl, audioUrl, startSeconds = 0, play = false }) {
        if (state.loadRequested) return false;
        state.loadRequested = true;
        state.intent = Boolean(play);
        unsubscribe = subscribe(accept);
        transportUnsubscribe = onTransportLost(lost);
        await ensureListener();
        if (state.disposed) return false;
        // GStreamer settings are engine-wide: they must be acknowledged before
        // the program starts, never silently dropped.
        if (!execution && Object.keys(tuning.requested).length && !(await pushSettings())) {
          if (!state.disposed) state.failure = tuning.failure || "native-settings-rejected";
          return false;
        }
        if (state.disposed) return false;
        const applied = { ...tuning.requested };
        const observed = state.seq;
        const result = await send({
          op: "load", program: bound, video_url: videoUrl, audio_url: audioUrl,
          start_seconds: Math.max(0, Number(startSeconds) || 0), play: Boolean(play),
          ...(execution ? { client_id: clientId, settings: applied } : {}),
        });
        if (state.disposed) return false;
        if (!result.accepted) {
          state.failure = String(result.code || "load-rejected");
          return false;
        }
        if (execution) {
          state.loadAccepted = true;
          tuning.acknowledged = applied;
          if (!settingsEqual(tuning.requested, applied)) void pushSettings();
        }
        if (Number.isSafeInteger(result.seek_id)) state.lastSeekId = Math.max(state.lastSeekId, result.seek_id);
        // A reply delivered after newer observations must not rewind them.
        if (state.seq === observed) {
          state.position = Math.max(0, Number(startSeconds) || 0);
          state.positionAt = now();
        }
        return true;
      },
      async play() {
        state.intent = true;
        const result = await send({ op: "play", program: bound });
        if (!result.accepted) {
          throw failure(String(result.code || "play-rejected"));
        }
        return undefined;
      },
      async pause() {
        state.intent = false;
        const result = await send({ op: "pause", program: bound });
        return Boolean(result.accepted);
      },
      /* Accurate seek; `play` (when boolean) atomically sets the resulting
       * intent. Resolves true once this seek settled, false when it was
       * rejected, superseded, unsettled within the deadline or disposed. */
      seek(seconds, play = null) {
        if (state.disposed || !Number.isFinite(seconds) || seconds < 0) return Promise.resolve(false);
        if (typeof play === "boolean") state.intent = play;
        state.position = seconds;
        state.positionAt = now();
        state.ended = false;
        dispatch("seeking");
        return send({ op: "seek", program: bound, seconds, play: typeof play === "boolean" ? play : null })
          .then((result) => {
            if (state.disposed || !result.accepted || !Number.isSafeInteger(result.seek_id)) return false;
            state.lastSeekId = Math.max(state.lastSeekId, result.seek_id);
            if (state.settledSeekId >= result.seek_id) return state.settledSeekId === result.seek_id;
            return new Promise((resolve) => {
              const waiter = { id: result.seek_id };
              const cancel = deadline(() => {
                state.waiters = state.waiters.filter(entry => entry !== waiter);
                resolve(false);
              }, SEEK_SETTLE_TIMEOUT_MS);
              waiter.resolve = (value) => { cancel(); resolve(value); };
              state.waiters.push(waiter);
            });
          });
      },
      /* Resolves true once the engine acknowledged these values. */
      applySettings(patch) {
        if (state.disposed) return Promise.resolve(false);
        mergeSettings(tuning.requested, patch || {});
        return pushSettings();
      },
      /* Resolves true once the backend confirmed retirement (see contract). */
      stop() {
        if (stopping) return stopping;
        controller.dispose();
        stopping = state.loadRequested ? retire() : Promise.resolve(true);
        return stopping;
      },
      dispose() {
        if (state.disposed) return;
        state.disposed = true;
        quiet();
        unsubscribe?.();
        transportUnsubscribe?.();
        rejectWaiters();
      },
      get disposed() { return state.disposed; },
    };
    facades.video = createFacade(controller, "video");
    facades.audio = createFacade(controller, "audio");
    controller.video = facades.video;
    controller.audio = facades.audio;
    return controller;
  }

  /* Same domain contract as the Legacy adapter (docs/media-backend.md). */
  function createNativePlaybackAdapter({ program, current, controller, engine = "gstreamer", capabilities = {} }) {
    const backend = globalThis.BilikaraMediaBackend;
    return backend.createLegacyPlaybackAdapter({
      program,
      current,
      capabilities: { independentAudio: true, pitch: true, signedAvDelay: true,
        output: "native-composited", ...capabilities, engine },
      ports: {
        load: () => controller.loadPort?.() ?? false,
        play: () => controller.play(),
        pause: () => controller.pause(),
        seek: seconds => controller.seek(seconds),
        setVolume: (volume, muted) => controller.applySettings({ volume, muted }),
        setKeyShift: keyShift => controller.applySettings({ keyShift }),
        setAvDelay: avDelayMs => controller.applySettings({ avDelayMs }),
        snapshot: () => ({ program: controller.program, ready: controller.ready(),
          playing: controller.observedPlaying(), timeSeconds: controller.position(),
          audioTimeSeconds: controller.position(), audioTimeBasis: "native-pipeline",
          durationSeconds: controller.duration() }),
        stop: () => controller.stop(),
      },
    });
  }

  globalThis.BilikaraNativePlayback = Object.freeze({
    OBSERVATION_EVENT,
    available: () => Boolean(tauriInvoke()),
    status,
    confirmDocumentRetired,
    setPreference,
    command,
    snapshot,
    subscribe,
    createSurfaceTracker,
    createController,
    createNativePlaybackAdapter,
    createGStreamerPlaybackAdapter: createNativePlaybackAdapter,
    same,
  });
})();
