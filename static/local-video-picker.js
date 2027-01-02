// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Only the owned Host loads this script. The shell verifies the exact origin,
// window and document again before accepting a selection.
(function (root) {
  "use strict";
  const {location} = root;
  const owned = () => root.top === root && location.protocol === "http:" &&
    ["127.0.0.1", "[::1]"].includes(location.hostname) && !location.search &&
    ["/", "/index.html"].includes(location.pathname);
  if (!owned()) return;
  const android = root.BilikaraHostLocalVideo;
  const pipe = android || root.webkit?.messageHandlers?.bilikaraLocalVideo;
  const invoke = root.__TAURI__?.core?.invoke;
  if (pipe ? typeof pipe.postMessage !== "function" : typeof invoke !== "function") return;

  let sequence = 0, pending = null, active = false;
  function failure(code) {
    const allowed = ["permission", "unavailable", "file_gone", "invalid_file", "busy", "overlap", "too_many_files"];
    return Object.assign(new Error(), {code: allowed.includes(code) ? code : "unavailable"});
  }
  function finish(id, ok, data, code) {
    if (!pending || pending.id !== id) return;
    const {kind, resolve, reject} = pending;
    pending = null;
    if (!active || !owned()) return resolve(null);
    if (ok !== true) return reject(failure(code));
    if (data === null) return resolve(null);
    const {grant, name, size} = data || {};
    if (typeof grant !== "string" || !/^[A-Za-z0-9_-]{1,96}$/.test(grant) ||
        typeof name !== "string" || !name.trim() || /[\\/\x00-\x1f]/.test(name) ||
        (kind === "file" ? !Number.isSafeInteger(size) || size < 0 : size !== undefined)) {
      return reject(failure("invalid_file"));
    }
    resolve(kind === "file" ? {grant, name, size} : {grant, name});
  }
  function reply(text) {
    let answer;
    try { answer = JSON.parse(text); } catch { return; }
    if (answer) finish(answer.id, answer.ok, answer.data, answer.code);
  }
  if (android) android.onmessage = event => reply(event.data);
  else if (pipe) root.addEventListener("bilikara:local-video-reply", event => reply(event.detail));

  function announce() {
    if (!owned()) return;
    try {
      pipe?.postMessage(JSON.stringify({op: "document", id: "document"}));
      active = true;
    } catch { active = false; }
  }
  announce();
  if (!active) return;
  root.addEventListener("pagehide", () => {
    active = false;
    pending?.resolve(null);
    pending = null;
    // iOS retires through the platform channel, desktop on main navigation.
    try { android?.postMessage(JSON.stringify({op: "retire", id: "document"})); } catch { /* gone */ }
  });
  root.addEventListener("pageshow", event => { if (event.persisted) announce(); });

  function pick(kind) {
    if (!active || !owned()) return Promise.reject(failure("permission"));
    if (kind !== "file" && kind !== "folder") return Promise.reject(failure("invalid_file"));
    if (pending) return Promise.reject(failure("busy"));
    return new Promise((resolve, reject) => {
      const id = "video-" + ++sequence;
      pending = {id, kind, resolve, reject};
      const request = {op: "pick", kind};
      try {
        if (pipe) pipe.postMessage(JSON.stringify({...request, id}));
        else invoke("local_video", {request}).then(
          data => finish(id, true, data), code => finish(id, false, null, code));
      } catch { finish(id, false); }
    });
  }
  root.BilikaraLocalVideoPicker = Object.freeze({pick});
})(window);
