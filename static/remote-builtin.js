// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Android App built-in Remote. The App serves its own copy of the Remote page
   under the scanned Host (or hosted room) origin and inserts this script before
   remote.js. It classifies Host API replies without version negotiation:
   - ok: any reply that proves the feature exists, including business errors
     (a 404 whose JSON code is a business code such as "not_current");
   - transient: no reply, timeouts, busy/5xx replies and Internet channel
     failures, which existing retries own;
   - absent: the Host itself answered that the route does not exist (404 without
     a business code, 405, 501, or an Internet rejection naming an unknown
     operation), or a success that is not the expected JSON.
   An absent optional read becomes an empty reply and an absent optional action
   a localized "not available" reply. Only a confirmed absent core contract asks
   the App, once per page, to reload the Host-provided page. Media, ear-monitor
   and export requests are never classified. Inert without the App's document
   marker. ES2019 syntax only. */
(function (global) {
  "use strict";

  var CORE_GET = { "/api/state": true, "/api/remote-identity": true };
  var CORE_POST = { "/api/playlist/add": true, "/api/remote-identity/register": true };
  // Background calls whose absence must stay invisible.
  var SILENT = {
    "/api/rating/log": true, "/api/client/disconnect": true,
    "/api/remote/connection-diagnostic": true,
    // An empty access object lets the share card fall back to this page's origin.
    "/api/remote-access": true,
  };
  // Optional reads whose consumers expect an array rather than an object.
  var EMPTY_ARRAY = { "/api/played-sessions": true, "/api/remote/past-names": true };
  // Reads started by a user action (a draw) report "not available" instead.
  var ACTION_GET = { "/api/gatcha/candidate": true };
  // Media, files and ear monitoring keep their own replies and retries.
  var UNCLASSIFIED = /^\/api\/(?:ear-monitor\/|playlist\/export|cache\/audio)/;
  // Codes that mean "no such route or operation", not a business outcome.
  var ROUTE_CODES = {
    "": true, not_found: true, method: true, native_unavailable: true,
    unsupported_operation: true, unsupported_effect: true, internet_remote_unavailable: true,
  };
  var PASSWORD_KEY = "bilikara.builtinRemote.roomPassword";
  var EVENTS_PROBE_INTERVAL_MS = 10000;
  // A sync failure this soon after the Host authenticated is an answer, not a
  // timeout: well below the transport's 15-second request and 20-second stage
  // deadlines, so a single network timeout never lands under it.
  var SYNC_ANSWER_MS = 10000;

  function classifyStatus(status) {
    if (status >= 200 && status < 300) return "ok";
    if (status === 404 || status === 405 || status === 501) return "absent";
    if (status === 408 || status === 425 || status === 429 || status >= 500 || status === 0) return "transient";
    // 400/401/403/409/422: the Host answered and the feature exists. Business
    // and identity errors keep their existing handling.
    return "ok";
  }

  function finiteRevision(value) {
    return typeof value === "number" && isFinite(value) && value >= 0;
  }

  // The Host's state contract inside the {ok, data} envelope. The LAN Host
  // reports `revision`; the Internet transport's local projection reports
  // `state_revision`.
  function isState(payload) {
    var data = payload && payload.ok === true ? payload.data : null;
    return Boolean(data && typeof data === "object" && Array.isArray(data.playlist)
      && data.player_settings && typeof data.player_settings === "object"
      && (finiteRevision(data.state_revision) || finiteRevision(data.revision)));
  }

  function jsonBody(response) {
    return response.clone().text().then(function (text) {
      try { return { parsed: true, value: JSON.parse(text) }; } catch (error) { return { parsed: false, value: null }; }
    }, function () { return { parsed: false, value: null }; });
  }

  // Resolves to "ok", "transient" or "absent" for one reply.
  function classifyReply(path, response, internet) {
    if (!response) return Promise.resolve("transient");
    var outcome = classifyStatus(response.status);
    var success = response.status >= 200 && response.status < 300;
    if (outcome === "transient" && !(internet && response.status === 502)) return Promise.resolve(outcome);
    if (response.status === 405 || response.status === 501 || response.status === 204) return Promise.resolve(outcome);
    if (!success && outcome === "ok") return Promise.resolve("ok");
    return jsonBody(response).then(function (body) {
      var value = body.parsed && body.value && typeof body.value === "object" ? body.value : null;
      if (!success) {
        var code = value ? String(value.code || "") : "";
        // An Internet rejection reaches the page as 502: only a named unknown
        // operation is an answer; every other channel failure is transient.
        if (response.status === 502) return value && ROUTE_CODES[code] && code ? "absent" : "transient";
        // 404: a business code (for example "not_current") keeps the feature.
        return !value || ROUTE_CODES[code] ? "absent" : "ok";
      }
      if (!value) return "absent";
      if (path === "/api/state" && !isState(value)) return "absent";
      return "ok";
    });
  }

  // The page asks for local videos only where the Host offers them. A "not_found"
  // there is a file or a device that has gone, never a missing route.
  function asksForLocalVideo(path, init) {
    return path.indexOf("/api/local-videos/") === 0
      || path === "/api/playlist/add" && Boolean(init) && /"local_video"\s*:/.test(String(init.body || ""));
  }

  function apiPath(input, base) {
    try {
      var url = new URL(typeof input === "string" ? input : input.url, base);
      if (url.origin !== new URL(base).origin || url.pathname.indexOf("/api/") !== 0) return null;
      return url.pathname;
    } catch (error) {
      return null;
    }
  }

  function translate(key, fallback) {
    try {
      if (typeof global.t === "function") {
        var text = global.t(key);
        if (text && text !== key) return text;
      }
    } catch (error) { /* translations not loaded yet */ }
    return fallback;
  }

  function json(value, status) {
    return new Response(JSON.stringify(value), {
      status: status, headers: { "Content-Type": "application/json; charset=utf-8" },
    });
  }

  // An absent optional read answers empty, so its view shows the ordinary
  // empty state; an absent action says it is not available on this Host.
  function unavailable(path, method) {
    if (SILENT[path]) return json({ ok: true, data: {} }, 200);
    if (method === "GET" && !ACTION_GET[path]) return json({ ok: true, data: EMPTY_ARRAY[path] ? [] : null }, 200);
    return json({
      ok: false, code: "remote_feature_unavailable",
      error: translate("remote.featureUnavailable", "当前 Host 不支持此功能"),
    }, 404);
  }

  /* One controller per document. Exposed for tests; install() wires it to the
     page globals when the App's marker is present. */
  function createController(options) {
    var fetchImpl = options.fetch;
    var base = options.base;
    var report = options.report;
    var internet = function () { return Boolean(options.internet && options.internet()); };
    var absent = {};
    var fallbackSent = false;
    var confirming = {};

    function fallback(path) {
      if (fallbackSent) return;
      fallbackSent = true;
      report(path);
    }

    function confirmCore(path, method) {
      // A second, independent observation before falling back: a GET is asked
      // again; a POST is confirmed by any answer from the Host's state (not a
      // channel or network failure), which proves the Host itself replied.
      if (fallbackSent) return Promise.resolve("skipped");
      var key = method + " " + path;
      if (confirming[key]) return confirming[key];
      var probePath = method === "GET" ? path : "/api/state";
      confirming[key] = Promise.resolve().then(function () {
        return fetchImpl(probePath, { headers: { Accept: "application/json" }, cache: "no-store" });
      }).then(function (response) {
        return classifyReply(probePath, response, internet());
      }, function () { return "transient"; }).then(function (outcome) {
        delete confirming[key];
        if (method === "GET" ? outcome === "absent" : outcome !== "transient") fallback(path);
        return outcome;
      });
      return confirming[key];
    }

    function observe(path, method, response) {
      var core = method === "GET" ? CORE_GET[path] : CORE_POST[path];
      return classifyReply(path, response, internet()).then(function (outcome) {
        if (outcome !== "absent") return response;
        if (core) return confirmCore(path, method).then(function () { return response; });
        absent[method + " " + path] = true;
        return unavailable(path, method);
      });
    }

    function wrappedFetch(input, init) {
      var path = apiPath(input, base);
      var method = String((init && init.method) || (input && typeof input !== "string" && input.method) || "GET").toUpperCase();
      if (!path || method === "HEAD" || UNCLASSIFIED.test(path) || asksForLocalVideo(path, init)) return fetchImpl(input, init);
      if (absent[method + " " + path]) return Promise.resolve(unavailable(path, method));
      // A rejected fetch is transient: it propagates unchanged to the existing retry paths.
      return fetchImpl(input, init).then(function (response) { return observe(path, method, response); });
    }

    var lastEventsProbe = 0;
    function eventsFailed(url) {
      var now = Date.now();
      if (fallbackSent || now - lastEventsProbe < EVENTS_PROBE_INTERVAL_MS) return Promise.resolve("skipped");
      lastEventsProbe = now;
      var probe = function () {
        var controller = typeof AbortController === "function" ? new AbortController() : null;
        return fetchImpl(url, { headers: { Accept: "text/event-stream" }, cache: "no-store",
          signal: controller ? controller.signal : undefined }).then(function (response) {
          var status = classifyStatus(response.status);
          // A success that is not an event stream is not this Host's stream.
          if (status === "ok" && response.status < 300
            && String(response.headers.get("content-type") || "").toLowerCase().indexOf("text/event-stream") < 0) status = "absent";
          if (controller) controller.abort();
          return status;
        }, function () { return "transient"; });
      };
      return probe().then(function (first) {
        if (first !== "absent") return first;
        return probe().then(function (second) {
          if (second === "absent") fallback("/api/events");
          return second;
        });
      });
    }

    // Internet handshakes run inside the transport. Only failures after the
    // Host accepted the room password (a recorded "sync" stage) and while both
    // DataChannels are still open are answers from the Host; a dropped lane is a
    // reconnect, never a fallback.
    // - protocol_error: the Host rejected state.get or the identity request with
    //   a code the diagnostics fold (for example not_found) - incompatible;
    // - sync_failed soon after sync: the state or identity contract did not
    //   match - incompatible;
    // - sync_failed later: a timeout; only a second consecutive one counts.
    var syncTimeouts = 0;
    function connectionFailed(snapshot) {
      if (fallbackSent || !snapshot) return "ignored";
      var code = snapshot.failure_code;
      if (code !== "sync_failed" && code !== "protocol_error") {
        if (code) syncTimeouts = 0;
        return "ignored";
      }
      var stages = Array.isArray(snapshot.stages) ? snapshot.stages : [];
      var at = function (name) {
        for (var i = 0; i < stages.length; i += 1) if (stages[i] && stages[i].stage === name) return stages[i].elapsed_ms;
        return null;
      };
      var sync = at("sync"), failed = at("failed");
      if (sync === null || failed === null) return "ignored";
      if (snapshot.control_state !== "open" || snapshot.bulk_state !== "open") return "transient";
      if (code === "protocol_error" || failed - sync < SYNC_ANSWER_MS) { fallback("handshake:sync"); return "absent"; }
      syncTimeouts += 1;
      if (syncTimeouts >= 2) { fallback("handshake:timeout"); return "absent"; }
      return "transient";
    }

    return {
      fetch: wrappedFetch,
      eventsFailed: eventsFailed,
      connectionFailed: connectionFailed,
      isAbsent: function (method, path) { return Boolean(absent[String(method).toUpperCase() + " " + path]); },
      fallbackSent: function () { return fallbackSent; },
    };
  }

  function showSwitching(document) {
    if (!document || !document.body || document.getElementById("remote-builtin-switching")) return;
    var layer = document.createElement("div");
    layer.id = "remote-builtin-switching";
    layer.setAttribute("role", "status");
    layer.setAttribute("aria-live", "polite");
    layer.textContent = translate("remote.builtinSwitching", "正在切换到 Host 提供的页面…");
    layer.style.cssText = "position:fixed;inset:0;z-index:2147483647;display:flex;align-items:center;" +
      "justify-content:center;padding:20px;text-align:center;font-size:16px;background:var(--bg-top,#f7f2ea);color:var(--ink,#2c2620)";
    document.body.appendChild(layer);
  }

  function install(global) {
    var document = global.document;
    var root = document && document.documentElement;
    if (!root || root.getAttribute("data-remote-builtin") !== "android") return null;

    // This phone's App theme and language replace the stored Remote choice on
    // every entry; changes made inside the Remote still apply for the session.
    var theme = root.getAttribute("data-app-theme");
    var language = root.getAttribute("data-app-language");
    try {
      if (theme) global.localStorage.setItem("bilikara.ui.theme", theme);
      if (language) global.localStorage.setItem("bilikara.ui.language", language);
    } catch (error) { /* storage unavailable: remote.js keeps its defaults */ }

    var transport = global.BilikaraRemoteTransport;
    var internet = Boolean(transport && transport.mode === "internet");
    // A public room's submitted password stays in this page's memory. Only a
    // fallback copies it to session storage, for the App to fill into the
    // hosted page once; leaving Remote discards the WebView session.
    var submittedPassword = "";
    if (internet) {
      document.addEventListener("submit", function (event) {
        var input = document.getElementById("internet-join-password");
        if (!input || !event.target || event.target !== input.form) return;
        var value = String(input.value || "");
        if (value.length >= 4 && value.length <= 32) submittedPassword = value;
      }, true);
    }

    var bridge = global.BilikaraRemoteMode;
    // The App's own surfaces around this page (system bar strips, its error page
    // and dialogs) follow a theme or language changed inside the Remote.
    if (bridge && typeof bridge.postMessage === "function" && typeof global.MutationObserver === "function") {
      new global.MutationObserver(function () {
        try {
          bridge.postMessage(JSON.stringify({
            action: "appearance",
            theme: root.getAttribute("data-theme") || "",
            language: String(root.getAttribute("lang") || "").slice(0, 2)
          }));
        } catch (error) { /* the page itself is unaffected */ }
      }).observe(root, { attributes: true, attributeFilter: ["data-theme", "lang"] });
    }
    // Pure K assistance scans in a public room: the shared scanner asks the App for
    // its own camera permission (and, when it is off, its settings page) before
    // the page's camera request, with an id-bound reply on the same channel. The
    // App answers only this bundled public document; LAN pages use the picker.
    if (internet && bridge && typeof bridge.postMessage === "function") {
      var cameraPending = {};
      var cameraSequence = 0;
      var cameraFailure = function (code) { return Object.assign(new Error(code), { code: code }); };
      bridge.onmessage = function (event) {
        var reply;
        try { reply = JSON.parse(event.data); } catch (error) { return; }
        var entry = reply && typeof reply.id === "string" ? cameraPending[reply.id] : null;
        if (!entry) return;
        delete cameraPending[reply.id];
        global.clearTimeout(entry.timer);
        if (reply.ok === true) entry.resolve(reply.data || {});
        else entry.reject(cameraFailure(typeof reply.code === "string" ? reply.code : "permission_unavailable"));
      };
      var cameraCall = function (action, timeoutMs) {
        return new Promise(function (resolve, reject) {
          var id = "camera" + (++cameraSequence);
          var timer = global.setTimeout(function () {
            delete cameraPending[id];
            reject(cameraFailure("timeout"));
          }, timeoutMs);
          cameraPending[id] = { resolve: resolve, reject: reject, timer: timer };
          try { bridge.postMessage(JSON.stringify({ action: action, id: id })); } catch (error) {
            global.clearTimeout(timer);
            delete cameraPending[id];
            reject(cameraFailure("permission_unavailable"));
          }
        });
      };
      global.BilikaraRemoteCamera = Object.freeze({
        requestCameraPermission: function () { return cameraCall("camera-permission", 120000); },
        openAppSettings: function () { return cameraCall("open-app-settings", 30000); },
      });
    }
    var controller = createController({
      fetch: global.fetch.bind(global),
      base: global.location.href,
      internet: function () { return internet; },
      report: function (path) {
        if (internet && submittedPassword) {
          try { global.sessionStorage.setItem(PASSWORD_KEY, submittedPassword); } catch (error) { /* not retained */ }
        }
        showSwitching(document);
        if (bridge && typeof bridge.postMessage === "function") {
          bridge.postMessage(JSON.stringify({ action: "fallback-host-page", reason: String(path).slice(0, 40) }));
        }
      },
    });
    global.fetch = controller.fetch;

    // Native LAN events only; the Internet transport supplies its own source.
    var NativeEventSource = global.EventSource;
    if (!internet && typeof NativeEventSource === "function") {
      var BuiltinEventSource = function (url, config) {
        var source = new NativeEventSource(url, config);
        var opened = false;
        source.addEventListener("open", function () { opened = true; });
        source.addEventListener("error", function () {
          if (!opened) controller.eventsFailed(String(url));
        });
        return source;
      };
      BuiltinEventSource.prototype = NativeEventSource.prototype;
      BuiltinEventSource.CONNECTING = NativeEventSource.CONNECTING;
      BuiltinEventSource.OPEN = NativeEventSource.OPEN;
      BuiltinEventSource.CLOSED = NativeEventSource.CLOSED;
      global.EventSource = BuiltinEventSource;
    }
    if (internet) {
      global.addEventListener("remote-connection-failed", function () {
        var diagnostics = global.BilikaraInternetRemoteDiagnostics;
        try { controller.connectionFailed(diagnostics && diagnostics.getSnapshot()); } catch (error) { /* no snapshot */ }
      });
      global.addEventListener("remote-connection-ready", function () { controller.connectionFailed({ failure_code: "ready" }); });
    }
    return controller;
  }

  global.BilikaraRemoteBuiltin = {
    classifyStatus: classifyStatus,
    isState: isState,
    createController: createController,
    controller: install(global),
  };
})(globalThis);
