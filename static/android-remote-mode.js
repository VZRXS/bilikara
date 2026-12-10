/* Target admission is repeated by Android before handoff. Only the
   existing Host APIs change playback, casting and room state. */
(() => {
  "use strict";
  function available(dataset, bridge, userAgent) {
    const major = /(?:Chrome|Chromium)\/(\d+)/.exec(userAgent);
    return dataset.nativeHost === "true" && dataset.hostPlatform === "android" &&
      dataset.webviewMode !== "legacy" && dataset.legacyEngine !== "83" &&
      !(major && Number(major[1]) <= 83) && typeof bridge?.postMessage === "function";
  }

  function classify(raw, localUrls = [], now = Date.now()) {
    if (typeof raw !== "string" || raw.length > 512 || /\s/.test(raw)) return {kind: "invalid"};
    const room = /^https:\/\/rtc\.kevinx96\.icu\/remote(?:\.html)?#room=[A-Za-z0-9_-]{27}&join=[A-Za-z0-9_-]{43}&expires=([1-9]\d{0,15})$/.exec(raw);
    if (room && Number.isSafeInteger(Number(room[1]))) {
      return Number(room[1]) > now ? {kind: "public", target: raw.replace("/remote.html#", "/remote#")} : {kind: "expired"};
    }
    const lan = /^http:\/\/(\d{1,3}(?:\.\d{1,3}){3}):([1-9]\d{0,4})\/remote(?:\/|\.html)?$/.exec(raw);
    if (!lan || Number(lan[2]) > 65535) return {kind: "invalid"};
    const parts = lan[1].split(".");
    if (parts.some(s => String(Number(s)) !== s || Number(s) > 255)) return {kind: "invalid"};
    const [a, b] = parts.map(Number);
    if (a === 127 || localUrls.some(value => {
      try { return new URL(value).hostname === lan[1]; } catch { return false; }
    })) return {kind: "self"};
    if (!(a === 10 || a === 172 && b >= 16 && b <= 31 || a === 192 && b === 168 ||
      a === 169 && b === 254 || a === 100 && b >= 64 && b <= 127)) return {kind: "invalid"};
    return {kind: "lan", target: `http://${lan[1]}:${lan[2]}/remote`};
  }

  function castIdle(cast) {
    return cast?.phase === "idle" && cast.busy === false && cast.connected === false &&
      cast.owns_playback === false && !cast.self_test?.running;
  }

  // The worker drains before idle, but receiver Stop and Pure K revocation
  // are best effort. Their individual outcomes live in the existing report.
  function castReceipt(report) {
    const cast = report?.diagnostics?.cast;
    const metadata = report?.diagnostics?.cast_self_test?.metadata;
    if (!metadata?.started_at || !Array.isArray(cast?.stages) || !Number.isSafeInteger(cast.dropped_stages) ||
      cast.dropped_stages < 0 || cast.stages.some(s => !Number.isSafeInteger(s?.sequence) ||
        typeof s.stage !== "string" || typeof s.outcome !== "string")) throw Error("report");
    return {cast, metadata};
  }

  function releaseCursor(report, connected) {
    const {cast, metadata} = castReceipt(report);
    return {started: metadata.started_at, dropped: cast.dropped_stages, purek: connected && metadata.target_kind === "purek",
      sequence: cast.stages.reduce((max, stage) => Math.max(max, stage.sequence), 0)};
  }

  function receiverFailure(cursor, after) {
    if (cursor.started !== after.metadata.started_at) return "receipt";
    const stages = after.cast.stages.filter(stage => stage.sequence > cursor.sequence);
    const failed = stage => stage.outcome !== "ok" || stage.facts?.unconfirmed_response;
    if (stages.some(s => s.stage === "stop_unconfirmed" || s.stage === "Stop" && failed(s))) return "receiverStop";
    if (stages.some(s => (s.stage === "purek_revoke" || s.stage === "purek_announcement" && s.facts?.alive === false) &&
      failed(s))) return "revoke";
    if (cursor.purek && !stages.some(s => s.stage === "purek_revoke")) return "receipt";
    if (cursor.dropped !== after.cast.dropped_stages &&
      !(stages.some(s => s.stage === "Stop") && (!cursor.purek ||
        stages.some(s => s.stage === "purek_announcement" && s.facts?.alive === false)))) return "receipt";
    return null;
  }

  async function step(name, run) {
    try { return await run(); }
    catch (cause) { throw Object.assign(Error(name), {cause}); }
  }

  async function stopAndEnter(target, {read, post, stopRoom, enter, localPlaying, localPosition = () => null, pendingReturn = () => null, release = {}, approvedReceipt,
    now = () => performance.now(), wait = ms => new Promise(r => setTimeout(r, ms))}) {
    const initial = await step("state", read);
    if (initial.state_epoch == null || !Number.isSafeInteger(initial.playback_generation)) throw Error("state");
    if (release.cursor && release.cursor.epoch !== initial.state_epoch) release.cursor = null;
    const item = initial.current_item?.id || "";
    const generation = initial.playback_generation;
    const stillSame = value => value.state_epoch === initial.state_epoch &&
      (value.current_item?.id || "") === item && value.playback_generation === generation;
    const paused = value => value.cast?.owns_playback ? value.cast.is_paused === true :
      value.player_status?.is_paused !== false && !localPlaying();
    async function until(stage, predicate) {
      const deadline = now() + 20000;
      do {
        const value = await step(stage, read);
        if (!stillSame(value)) throw Error("changed");
        if (predicate(value)) return value;
        await wait(180);
      } while (now() < deadline);
      throw Error(stage);
    }
    let value = initial;
    if (item && !paused(value)) {
      await step("pause", () => post("/api/player/control", {action: "pause", item_id: item, playback_generation: generation}));
      value = await until("pause", paused);
    }
    if (!castIdle(value.cast) || value.cast.room_target || value.cast.error_code ||
      (release.cursor && !Number.isSafeInteger(release.cursor.operation))) {
      // An unused native cast session is omitted from /api/state. Ask the
      // Host to disconnect and use the acknowledged operation's terminal state.
      const inspect = value.cast?.connected || value.cast?.owns_playback || value.cast?.phase === "connecting";
      if (inspect) {
        const cursor = await step("cast", async () => releaseCursor(await read("/api/cast/report"), value.cast.connected));
        release.cursor = {...cursor, epoch: initial.state_epoch};
      }
      const ack = await step("cast", () => post("/api/cast/disconnect", {}));
      if (ack?.accepted !== true || !Number.isSafeInteger(ack.operation_id)) throw Error("cast");
      if (release.cursor) release.cursor = {...release.cursor, operation: ack.operation_id};
      value = await until("cast", snapshot => {
        const cast = snapshot.cast;
        if (!cast) return false;
        if (cast.operation_id > ack.operation_id || cast.error_code) throw Error("cast");
        return cast.operation_id === ack.operation_id && castIdle(cast);
      });
    }
    // A failed disconnect can leave an idle snapshot. On retry, still require
    // the outstanding receiver receipt before allowing the process to exit.
    if (release.cursor) {
      const cursor = release.cursor;
      if (!castIdle(value.cast) || value.cast.error_code || value.cast.operation_id !== cursor.operation ||
        value.state_epoch !== cursor.epoch) throw Error("cast");
      if (approvedReceipt !== cursor) {
        const after = await step("report", async () => castReceipt(await read("/api/cast/report")));
        const failure = receiverFailure(cursor, after);
        if (failure) throw Object.assign(Error(failure), {receipt: cursor});
        release.cursor = null;
      }
    }
    const disconnectedOperation = value.cast.operation_id;
    await step("room", stopRoom);
    value = await step("state", read);
    if (!stillSame(value) || !castIdle(value.cast) || value.cast.room_target || value.cast.error_code ||
      value.cast.operation_id !== disconnectedOperation || (item && !paused(value))) throw Error("changed");
    await step("handoff", () => enter(target, item, resumeHint(value, item, localPosition, pendingReturn)));
    release.cursor = null;
  }

  // Rust keeps no player position across the process restart, and the reopened
  // checkpoint gives the same queue item a new incarnation. Carry the final
  // confirmed snapshot's stable queue item, audio variant and position back to
  // this Host page only; it restores them into the restarted program.
  function resumeHint(value, item, localPosition, pendingReturn) {
    if (!item || value.current_item?.id !== item) return undefined;
    const variant = value.playback_program?.selected_audio_variant_id;
    const known = typeof variant === "string" && variant !== "";
    const valid = time => typeof time === "number" && Number.isFinite(time) && time >= 0;
    if (known) {
      const status = value.player_status;
      if (status?.item_id === item && status.playback_generation === value.playback_generation &&
        valid(status.current_time)) return {itemId: item, variantId: variant, currentTime: status.current_time};
      // Rust has no observation of this program yet while a returning Host is
      // still restoring or reporting it. Use this page's position only for the
      // same confirmed program: queue item, generation and audio variant.
      const local = localPosition?.();
      if (local?.itemId === item && local.playbackGeneration === value.playback_generation &&
        local.variantId === variant && valid(local.currentTime)) {
        return {itemId: item, variantId: variant, currentTime: local.currentTime};
      }
    }
    // A reopened checkpoint has no cache or selected variant until it is
    // republished. Carry the still unclaimed hint of the active return for this
    // queue item; the restarted program's claim still checks its variant.
    const carried = pendingReturn?.();
    if (carried?.itemId === item && typeof carried.variantId === "string" && carried.variantId !== "" &&
      (!known || carried.variantId === variant) && valid(carried.currentTime)) {
      return {itemId: item, variantId: carried.variantId, currentTime: carried.currentTime};
    }
    return known ? {itemId: item, variantId: variant, currentTime: null} : undefined;
  }

  if (typeof module === "object" && module.exports) {
    module.exports = {available, classify, stopAndEnter};
    return;
  }
  window.BilikaraRemoteTarget = Object.freeze({classify});
  if (!available(document.documentElement.dataset, window.BilikaraHostPlatform, navigator.userAgent)) return;
  const platform = window.BilikaraAndroidPlatform.remoteMode;
  const byId = id => document.getElementById("android-remote-" + id);
  const button = byId("switch"), dialog = byId("dialog"), confirm = byId("enter"), cancel = byId("cancel");
  const surface = byId("scanner"), warning = byId("confirmation"), status = byId("status");
  const force = byId("force"), close = byId("close");
  const guard = window.BilikaraExportGuard.createExportGuard([confirm, force, cancel, close]);
  let failedReceipt, riskConfirmed = false;
  // Reloading this Host tab must not silently acknowledge a receiver failure.
  // The approval itself lives only in the confirmation dialog.
  const receiptKey = "bilikara.remoteMode.pendingRelease";
  let pendingReceipt;
  try { pendingReceipt = JSON.parse(sessionStorage.getItem(receiptKey)); } catch { /* no saved receipt */ }
  const release = {
    get cursor() { return pendingReceipt; },
    set cursor(value) {
      pendingReceipt = value;
      if (value) sessionStorage.setItem(receiptKey, JSON.stringify(value));
      else sessionStorage.removeItem(receiptKey);
    },
  };
  let target = "", ticket = 0;
  function message(key) {
    if (key) status.dataset.i18n = key;
    else delete status.dataset.i18n;
    status.textContent = key ? t(key) : "";
  }
  function scannerError(error) {
    if (!dialog.open || error?.name === "AbortError") return;
    message("ktv.error." + (error?.code || "qr_read"));
  }
  async function decode(raw) {
    const active = ++ticket;
    const access = state.data?.remote_access || {};
    const code = classify(raw, [access.preferred_url, ...(access.lan_urls || [])]);
    if (!code.target) { message("remoteMode." + code.kind); return; }
    if (code.kind === "public" && window.BilikaraInternetRemoteHost?.ownsInvitation?.(code.target)) {
      message("remoteMode.self"); return;
    }
    let valid;
    try { valid = (await platform.validate(code.target)).valid; }
    catch { if (active === ticket) message("remoteMode.failed"); return; }
    if (!dialog.open || active !== ticket) return;
    if (!valid) { message(code.kind === "public" ? "remoteMode.expired" : "remoteMode.self"); return; }
    target = code.target;
    scanner.stop();
    surface.hidden = true;
    confirm.hidden = warning.hidden = false;
    delete status.dataset.i18n;
    status.textContent = code.kind === "public" ? new URL(target).origin : target;
    confirm.focus();
  }
  const scanner = window.BilikaraKtvScanner.surface({
    root: surface, prefix: "remote-mode", translate: t, onDecode: decode, onError: scannerError,
    onCamera: () => acquire(surface.querySelector(".ktv-scan-capture"), () => scanner.open()),
    onFile: file => acquire(scanner.gallery, () => scanner.file(file)),
  });
  async function acquire(control, work) {
    if (control.disabled || !dialog.open || target) return;
    ticket++;
    control.disabled = true;
    control.setAttribute("aria-busy", "true");
    try { message(""); await work(); } catch (error) { scannerError(error); }
    finally { control.disabled = false; control.removeAttribute("aria-busy"); }
  }
  button.hidden = false;
  button.addEventListener("click", () => {
    if (dialog.open) return;
    target = "";
    surface.hidden = false;
    warning.hidden = confirm.hidden = force.hidden = true;
    riskConfirmed = false;
    failedReceipt = null;
    confirm.dataset.i18n = "remoteMode.enter";
    confirm.textContent = t("remoteMode.enter");
    message("");
    dialog.showModal();
    if (window.isSecureContext && navigator.mediaDevices?.getUserMedia) {
      void acquire(surface.querySelector(".ktv-scan-capture"), () => scanner.open());
    }
  });
  close.addEventListener("click", () => dialog.close());
  force.addEventListener("click", () => {
    if (!failedReceipt || guard.isBusy()) return;
    riskConfirmed = true;
    force.hidden = true;
    message("remoteMode.risk");
    confirm.dataset.i18n = "remoteMode.force";
    confirm.textContent = t("remoteMode.force");
    confirm.focus();
  });
  cancel.addEventListener("click", () => dialog.close());
  dialog.addEventListener("cancel", event => { if (guard.isBusy()) event.preventDefault(); });
  dialog.addEventListener("close", () => { ticket++; scanner.stop(); target = ""; button.focus(); });
  document.addEventListener("visibilitychange", () => {
    if (document.hidden && !scanner.waitingForAndroidPermission()) scanner.stop();
  });
  window.addEventListener("pagehide", () => { ticket++; scanner.stop(); });
  confirm.addEventListener("click", () => {
    if (!target || !dialog.open || guard.isBusy()) return;
    void guard.run(async () => {
      force.hidden = true;
      const approvedReceipt = riskConfirmed ? failedReceipt : undefined;
      riskConfirmed = false;
      failedReceipt = null;
      let nextLabel = "remoteMode.enter";
      confirm.dataset.i18n = "purek.working";
      confirm.textContent = t("purek.working");
      try {
        if (window.BilikaraInternetRemoteHost?.ownsInvitation?.(target)) { message("remoteMode.self"); return; }
        if (!(await platform.validate(target)).valid) { message(target.startsWith("https:") ? "remoteMode.expired" : "remoteMode.self"); return; }
        await stopAndEnter(target, {
          release, approvedReceipt,
          read: async (path = "/api/state") => {
            const controller = new AbortController();
            const timeout = setTimeout(() => controller.abort(), 5000);
            try {
              const response = await fetch(path, {cache: "no-store", headers: clientHeaders(), signal: controller.signal});
              const body = await response.json();
              if (!response.ok || body.ok !== true) throw Error("state");
              return body.data;
            } finally { clearTimeout(timeout); }
          },
          localPosition: () => {
            // The claimed program's pending restore target, else its loaded media position.
            const session = state.hostPlaybackSession, program = session?.playbackProgram, restore = session?.playbackRestore;
            if (!program || !isCurrentHostPlaybackSession(session)) return null;
            const currentTime = restore ? (restore.itemId === program.item_id &&
              restore.variantId === program.selected_audio_variant_id ? restore.currentTime : null)
              : session.video?.readyState >= 1 ? session.video.currentTime : null;
            return {itemId: program.item_id, variantId: program.selected_audio_variant_id,
              playbackGeneration: session.playbackGeneration, currentTime};
          },
          pendingReturn: () => {
            const pending = state.pendingPlaybackRestore;
            return pending?.remoteReturn
              ? {itemId: pending.itemId, variantId: pending.variantId, currentTime: pending.currentTime} : null;
          },
          localPlaying: () => Boolean(state.hostPlaybackSession?.logicalPlayIntent && state.hostPlaybackSession?.readyCommitted ||
            [...document.querySelectorAll('#player-frame [data-player-role]')].some(media => !media.paused)),
          post: (url, body) => apiPost(url, body, {timeoutMs: 15000}),
          stopRoom: () => window.BilikaraInternetRemoteHost.stop(), enter: platform.enter,
        });
        dialog.close();
      } catch (error) {
        nextLabel = "remoteMode.retry";
        failedReceipt = error.receipt;
        force.hidden = !failedReceipt;
        const name = error.message;
        message(["state", "pause", "cast", "receipt", "receiverStop", "revoke", "report", "room", "changed", "handoff"].includes(name)
          ? "remoteMode.fail." + name : "remoteMode.failed");
      } finally {
        confirm.dataset.i18n = nextLabel;
        confirm.textContent = t(nextLabel);
      }
    });
  });
})();
