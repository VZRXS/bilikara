// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Host-only I/O bridge. Rust owns the enabled preference, rate calculation and warning policy.
(function () {
  "use strict";
  const byId = id => document.getElementById(id);
  const status = byId("network-status");
  const toggle = byId("network-diagnostics-toggle");
  const advice = byId("network-status-advice");
  let encoder;
  let active = false, generation = 0, timer = 0, warned = false;
  let channel = { up: 0, down: 0 };
  let pendingRead = null;
  let latest = null;

  function rate(value) {
    if (!Number.isFinite(value)) return "—";
    if (value < 1024) return value + " B/s";
    if (value < 1048576) return (value / 1024).toFixed(1) + " KiB/s";
    return (value / 1048576).toFixed(1) + " MiB/s";
  }
  // One line beside the other menus: everything sent and received, in one unit so
  // that its width hardly changes. The bubble has the parts.
  const megabytes = value => Number.isFinite(value) ? (value / 1048576).toFixed(value < 104857600 ? 1 : 0) : "—";
  const total = (...values) => values.some(Number.isFinite) ? values.reduce((sum, value) => sum + (Number.isFinite(value) ? value : 0), 0) : null;
  function paint(data) {
    const rows = [
      t("network.remote") + " ↑" + rate(data.remote_up) + " ↓" + rate(data.remote_down),
      t("network.cast") + " ↑" + rate(data.cast_up) + " ↓" + rate(data.cast_down),
      t("network.download") + " ↓" + rate(data.download)
    ];
    const receiver = data.receiver;
    const rtt = receiver && receiver.rtt_ms != null ? receiver.rtt_ms + " ms" : t("network.unavailable");
    const loss = receiver ? receiver.loss_percent + "% (" + receiver.lost + "/" + receiver.samples + ")" : t("network.unavailable");
    const lanRtt = data.lan_rtt_ms == null ? t("network.unavailable") : data.lan_rtt_ms + " ms";
    const update = (id, lines) => {
      const node = byId(id), next = lines.join("\n");
      if (node.textContent !== next) node.textContent = next;
    };
    update("network-status-summary", ["↑" + megabytes(total(data.remote_up, data.cast_up)) + " ↓" + megabytes(total(data.remote_down, data.cast_down, data.download)) + " MiB/s"]);
    update("network-status-readings", rows.concat(
      t("network.lanRtt") + " " + lanRtt,
      t("network.receiver") + " " + rtt,
      t("network.loss") + " " + loss
    ));
    const poor = Boolean(receiver && receiver.poor);
    status.dataset.poor = String(poor);
    advice.hidden = !poor;
    if (poor && !warned && !document.fullscreenElement && status.offsetWidth) {
      // Consume this episode even when another surface owns the screen.
      warned = true;
      if (!document.querySelector(".cache-advanced-info.is-visible")) setCacheAdvancedInfoVisible(status, { pinned: true });
    }
  }
  function syncVisibility() {
    const { hostLayout, hostPage } = document.documentElement.dataset;
    const hidden = !active || (hostLayout === "portrait" && hostPage !== "playback");
    if (status.hidden === hidden) return;
    if (hidden && status.classList.contains("is-visible")) closeCacheAdvancedInfo();
    status.hidden = hidden;
    if (!hidden && latest) paint(latest);
  }
  async function poll(epoch) {
    let result;
    try {
      const bytes = channel;
      channel = { up: 0, down: 0 };
      if (bytes.up || bytes.down) {
        result = await apiPost("/api/diagnostics/network/channel", bytes, { timeoutMs: 5000 });
      } else {
        const path = "/api/diagnostics/network";
        const controller = new AbortController();
        pendingRead = controller;
        const deadline = window.setTimeout(() => controller.abort(), 5000);
        try {
          const response = await fetchHostApi(path, { headers: clientHeaders(), signal: controller.signal });
          if (response.ok) result = (await parseApiResponse(response, path)).data;
        } finally {
          clearTimeout(deadline);
          if (pendingRead === controller) pendingRead = null;
        }
      }
    } catch (_) { /* An unavailable reading does not affect playback. */ }
    if (epoch !== generation) return;
    latest = result || {};
    if (latest.receiver && !latest.receiver.poor) warned = false;
    if (!status.hidden) paint(latest);
    timer = window.setTimeout(() => poll(epoch), 1000);
  }
  function sync(enabled) {
    const row = byId("network-diagnostics-row"), unavailable = typeof enabled !== "boolean";
    if (row.hidden !== unavailable) row.hidden = unavailable;
    if (active === (enabled === true)) return;
    active = enabled === true;
    generation++;
    clearTimeout(timer);
    if (pendingRead) pendingRead.abort();
    channel = { up: 0, down: 0 };
    latest = null;
    warned = false;
    toggle.checked = active;
    syncVisibility();
    if (active && !encoder) encoder = new TextEncoder();
    window.BilikaraInternetRemoteHost?.measureFrames?.(active ? countFrame : null);
    if (active) poll(generation);
  }
  toggle.addEventListener("change", async () => {
    if (toggle.disabled) return;
    toggle.disabled = true;
    toggle.setAttribute("aria-busy", "true");
    try {
      await apiPostStateSnapshot("/api/diagnostics/network", { enabled: toggle.checked }, { timeoutMs: 5000 });
    } catch (_) {
      setAppMessage(t("error.requestFailed"), true);
    } finally {
      toggle.checked = active;
      toggle.disabled = false;
      toggle.removeAttribute("aria-busy");
    }
  });
  function countFrame(direction, frame) {
    if (active && typeof frame === "string") channel[direction] += encoder.encode(frame).length;
  }
  window.BilikaraNetworkDiagnostics = { sync, syncVisibility };
})();
