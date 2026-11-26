/* LAN target admission is repeated by Android before handoff. Only the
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
    const room = /^https:\/\/rtc\.kevinx96\.icu\/remote\.html#room=[A-Za-z0-9_-]{27}&join=[A-Za-z0-9_-]{43}&expires=(\d+)$/.exec(raw);
    if (room && Number.isSafeInteger(Number(room[1]))) return {kind: Number(room[1]) > now ? "public" : "expired"};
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
    if (!metadata?.started_at || !Array.isArray(cast?.stages) || !Number.isSafeInteger(cast.dropped_stages)) throw Error("cast");
    return {cast, metadata};
  }

  function releaseCursor(report, connected) {
    const {cast, metadata} = castReceipt(report);
    return {started: metadata.started_at, dropped: cast.dropped_stages, purek: connected && metadata.target_kind === "purek",
      sequence: cast.stages.reduce((max, stage) => Math.max(max, stage.sequence), 0)};
  }

  function verifyRelease(cursor, after) {
    if (cursor.started !== after.metadata.started_at || cursor.dropped !== after.cast.dropped_stages) throw Error("cast");
    const stages = after.cast.stages.filter(stage => stage.sequence > cursor.sequence);
    if (cursor.purek && !stages.some(s => s.stage === "purek_revoke")) throw Error("cast");
    const cleanup = stages.filter(s => ["Stop", "stop_unconfirmed", "purek_revoke"].includes(s.stage) ||
      s.stage === "purek_announcement" && s.facts?.alive === false);
    if (cleanup.some(s => s.outcome !== "ok" || s.facts?.unconfirmed_response || s.stage === "stop_unconfirmed")) throw Error("cast");
  }

  async function stopAndEnter(target, {read, post, stopRoom, enter, localPlaying, release = {},
    now = () => performance.now(), wait = ms => new Promise(r => setTimeout(r, ms))}) {
    const initial = await read();
    if (!initial.cast) throw Error("cast");
    const item = initial.current_item?.id || "";
    const generation = initial.playback_generation;
    const stillSame = value => value.state_epoch === initial.state_epoch &&
      (value.current_item?.id || "") === item && value.playback_generation === generation;
    const paused = value => value.cast.owns_playback ? value.cast.is_paused === true :
      value.player_status?.is_paused !== false && !localPlaying();
    async function until(stage, predicate) {
      const deadline = now() + 20000;
      do {
        const value = await read();
        if (!stillSame(value)) throw Error(stage);
        if (predicate(value)) return value;
        await wait(180);
      } while (now() < deadline);
      throw Error(stage);
    }
    let value = initial;
    if (item && !paused(value)) {
      await post("/api/player/control", {action: "pause", item_id: item, playback_generation: generation});
      value = await until("pause", paused);
    }
    if (!castIdle(value.cast) || value.cast.room_target) {
      const inspect = value.cast.connected || value.cast.owns_playback || value.cast.phase === "connecting";
      if (inspect) release.cursor = releaseCursor(await read("/api/cast/report"), value.cast.connected);
      const ack = await post("/api/cast/disconnect", {});
      if (ack?.accepted !== true || !Number.isSafeInteger(ack.operation_id)) throw Error("cast");
      await until("cast", snapshot => {
        const cast = snapshot.cast;
        if (cast.operation_id > ack.operation_id || cast.error_code) throw Error("cast");
        return cast.operation_id === ack.operation_id && castIdle(cast);
      });
    }
    // A failed disconnect can leave an idle snapshot. On retry, still require
    // the outstanding receiver receipt before allowing the process to exit.
    if (release.cursor) {
      verifyRelease(release.cursor, castReceipt(await read("/api/cast/report")));
      delete release.cursor;
    }
    await stopRoom();
    value = await read();
    if (!stillSame(value) || !castIdle(value.cast) || (item && !paused(value))) throw Error("changed");
    await enter(target, item);
  }

  if (typeof module === "object" && module.exports) {
    module.exports = {available, classify, stopAndEnter};
    return;
  }
  if (!available(document.documentElement.dataset, window.BilikaraHostPlatform, navigator.userAgent)) return;
  const platform = window.BilikaraAndroidPlatform.remoteMode;
  const byId = id => document.getElementById("android-remote-" + id);
  const button = byId("switch"), dialog = byId("dialog"), confirm = byId("enter"), cancel = byId("cancel");
  const surface = byId("scanner"), warning = byId("confirmation"), status = byId("status");
  const guard = window.BilikaraExportGuard.createExportGuard([confirm, cancel]);
  const release = {};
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
    if (code.kind !== "lan") { message("remoteMode." + code.kind); return; }
    let valid;
    try { valid = (await platform.validate(code.target)).valid; }
    catch { if (active === ticket) message("remoteMode.failed"); return; }
    if (!dialog.open || active !== ticket) return;
    if (!valid) { message("remoteMode.self"); return; }
    target = code.target;
    scanner.stop();
    surface.hidden = true;
    confirm.hidden = warning.hidden = false;
    delete status.dataset.i18n;
    status.textContent = target;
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
    warning.hidden = confirm.hidden = true;
    message("");
    dialog.showModal();
    if (window.isSecureContext && navigator.mediaDevices?.getUserMedia) {
      void acquire(surface.querySelector(".ktv-scan-capture"), () => scanner.open());
    }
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
      confirm.dataset.i18n = "purek.working";
      confirm.textContent = t("purek.working");
      try {
        if (!(await platform.validate(target)).valid) { message("remoteMode.self"); return; }
        await stopAndEnter(target, {
          release,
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
          localPlaying: () => Boolean(state.hostPlaybackSession?.logicalPlayIntent && state.hostPlaybackSession?.readyCommitted ||
            [...document.querySelectorAll('#player-frame [data-player-role]')].some(media => !media.paused)),
          post: (url, body) => apiPost(url, body, {timeoutMs: 15000}),
          stopRoom: () => window.BilikaraInternetRemoteHost.stop(), enter: platform.enter,
        });
        dialog.close();
      } catch { message("remoteMode.failed"); }
      finally {
        confirm.dataset.i18n = "remoteMode.enter";
        confirm.textContent = t("remoteMode.enter");
      }
    });
  });
})();
