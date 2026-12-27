// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Shared Host/Remote way out of an automatic cast recovery. While a receiver
   reconnects (or the session waits for the network), playback controls cannot
   reach it; Rust refuses them with `cast_recovering` and publishes the stage
   and time left in `media_output.recovery`. This dialog explains that and
   offers the two Rust actions: continue on the Host ("local") or retry the
   network wait at once ("retry"). The page supplies its own dialog markup,
   opening/positioning and snapshot acceptance; times are never computed here. */
(function (global) {
  "use strict";

  var options = null;
  var latest = null;
  var pending = "";
  var opened = false;

  function byId(id) { return global.document.getElementById(id); }
  function t(key, values) { return options.t(key, values); }
  function setText(node, value) { if (node && node.textContent !== value) node.textContent = value; }

  function nodes() {
    return {
      dialog: byId("cast-recovery-dialog"),
      status: byId("cast-recovery-status"),
      note: byId("cast-recovery-note"),
      actions: byId("cast-recovery-actions"),
      retry: byId("cast-recovery-retry"),
      local: byId("cast-recovery-local"),
      close: byId("cast-recovery-close"),
    };
  }

  function valid(recovery) {
    return Boolean(recovery && (recovery.phase === "recovering" || recovery.phase === "waiting_network")
      && Number.isFinite(recovery.remaining_ms) && recovery.remaining_ms >= 0);
  }

  function statusText(recovery) {
    if (recovery.phase === "waiting_network") {
      return t("castRecovery.waiting", { minutes: Math.max(1, Math.ceil(recovery.remaining_ms / 60000)) });
    }
    return t("castRecovery.reconnecting", { seconds: Math.max(1, Math.ceil(recovery.remaining_ms / 1000)) });
  }

  function render() {
    var n = nodes();
    if (!n.dialog) return;
    if (!opened) {
      // Closed (for example after local playback took over): no stale fence.
      n.retry.disabled = n.local.disabled = Boolean(pending);
      return;
    }
    if (!valid(latest)) { close(); return; }
    var actions = !options.actionsAvailable || options.actionsAvailable();
    setText(n.status, statusText(latest));
    var note = latest.phase === "waiting_network" ? "castRecovery.noteWaiting" : "castRecovery.noteRecovering";
    setText(n.note, t(actions ? note + (options.remote ? "Remote" : "") : "castRecovery.noteUnavailable"));
    n.actions.hidden = !actions;
    // One action at a time: either choice fences the other until it settles.
    n.retry.disabled = Boolean(pending) || latest.retry_available !== true;
    n.local.disabled = Boolean(pending);
    setText(n.retry, t(pending === "retry" ? "cast.retryingNow" : "cast.retryNow"));
    setText(n.local, t(pending === "local" ? "castRecovery.switching" : options.remote ? "castRecovery.localRemote" : "castRecovery.local"));
  }

  function open(recovery) {
    var n = nodes();
    if (!n.dialog || !valid(recovery)) return false;
    latest = recovery;
    if (!opened) {
      opened = true;
      options.open(n.dialog);
    }
    render();
    return true;
  }

  function close() {
    var n = nodes();
    if (!opened) return;
    opened = false;
    if (n.dialog && n.dialog.open) options.close(n.dialog);
  }

  // A rejected control. The refusal carries the authoritative snapshot at the
  // time it was made; the page accepts it through its own revision guard (so a
  // late refusal cannot roll back newer state, and a first refusal arriving
  // before any snapshot still shows the recovery). The dialog then opens only
  // for the recovery that is still current and is the one that refused: a
  // refusal from a recovery that has since ended or been replaced is stale.
  // Returns false in that case (the caller keeps its ordinary message).
  function offer(error) {
    if (!options || !error || error.code !== "cast_recovering") return false;
    var payload = error.payload || {};
    if (payload.data && typeof payload.data === "object" && options.accept) options.accept(payload.data);
    var recovery = active();
    var refused = payload.recovery;
    if (!recovery || !refused || refused.id !== recovery.id) return false;
    return open(recovery);
  }

  function current() {
    var data = options && options.getData && options.getData();
    return data && data.media_output ? data.media_output.recovery || null : null;
  }

  // The current recovery while a local control should be held back.
  function active() {
    var recovery = current();
    return valid(recovery) ? recovery : null;
  }

  function sync() {
    if (!options) return;
    latest = current();
    render();
  }

  function act(action) {
    var n = nodes();
    var button = action === "retry" ? n.retry : n.local;
    // Rust checks the action against this recovery under its lock.
    var recoveryId = latest && latest.id;
    if (pending || !button || button.disabled || !Number.isSafeInteger(recoveryId)) return Promise.resolve(false);
    pending = action;
    button.setAttribute("aria-busy", "true");
    render();
    return Promise.resolve().then(function () {
      return options.request("/api/player/cast-recovery", { action: action, recovery_id: recoveryId });
    }).then(function (snapshot) {
      if (snapshot && options.accept) options.accept(snapshot);
      // A late success closes only the explanation of the recovery it ended;
      // a newer recovery shown meanwhile keeps its dialog.
      if (action === "local" && !(latest && latest.id !== recoveryId && valid(latest))) close();
      return true;
    }, function (error) {
      if (options.onError) options.onError(error && error.message ? error.message : t("error.requestFailed"));
      return false;
    }).then(function (result) {
      pending = "";
      button.removeAttribute("aria-busy");
      latest = current() || latest;
      render();
      return result;
    });
  }

  function install(config) {
    options = config;
    var n = nodes();
    if (!n.dialog) return;
    n.retry.addEventListener("click", function () { void act("retry"); });
    n.local.addEventListener("click", function () { void act("local"); });
    if (n.close) n.close.addEventListener("click", function () { close(); });
    global.BilikaraExportGuard.bindBackdropDismiss(n.dialog, function () { return !pending; }, close);
    // The close event is queued: a rapid reopen may already have shown the
    // dialog again, so follow its actual state.
    n.dialog.addEventListener("close", function () { opened = n.dialog.open; });
    n.dialog.addEventListener("cancel", function (event) {
      // Escape closes the explanation; a pending action keeps its own fence.
      if (pending) event.preventDefault();
    });
  }

  global.BilikaraCastRecovery = Object.freeze({
    install: install,
    offer: offer,
    open: open,
    active: active,
    sync: sync,
    close: close,
    isOpen: function () { return opened; },
  });
})(globalThis);
