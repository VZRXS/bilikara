// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// The switch in Settings. The Host uploads unless it is off, and asks nobody.
(() => {
  const endpoint = "/api/catalog/upload";
  const element = id => document.getElementById(id);
  let value = null;
  let available = false;
  let settingsOpen = false;
  let busy = false;
  let sequence = 0;

  const valid = data => typeof data?.enabled === "boolean";

  function paint() {
    const group = element("catalog-upload-settings"), toggle = element("catalog-upload-toggle");
    if (!group || !toggle) return;
    group.hidden = !available;
    toggle.disabled = busy || !value;
    if (!busy) toggle.checked = value?.enabled === true;
  }
  function report(key) {
    const message = element("catalog-upload-message");
    if (!message) return;
    if (key) message.dataset.i18n = key;
    else delete message.dataset.i18n;
    message.textContent = key ? t(key) : "";
  }

  // A quiet read keeps the last known value when the Host cannot answer.
  async function read(quiet = false) {
    const request = ++sequence;
    let next = null;
    try {
      const response = await fetchHostApi(endpoint, {headers: clientHeaders()});
      const result = await parseApiResponse(response, endpoint);
      if (response.ok && result.ok && valid(result.data)) next = result.data;
    } catch { /* Reported below; opening Settings reads again. */ }
    if (request !== sequence || (quiet && !next)) return;
    value = next;
    report(!next ? "catalogUpload.readFailed" : next.temporary ? "catalogUpload.temporary" : "");
    paint();
  }
  async function save(toggle) {
    if (busy || !value) return;
    const enabled = toggle.checked;
    ++sequence;
    busy = true;
    const focused = document.activeElement === toggle;
    toggle.setAttribute("aria-busy", "true");
    paint();
    try {
      const next = await apiPost(endpoint, {enabled});
      if (!valid(next)) throw new Error();
      value = next;
      report("");
    } catch {
      await read();
      setAppMessage(t(!enabled && value?.temporary ? "catalogUpload.temporary" : "catalogUpload.saveFailed"), true);
    } finally {
      busy = false;
      toggle.removeAttribute("aria-busy");
      paint();
      if (focused && document.activeElement === document.body && toggle.getClientRects().length) toggle.focus({preventScroll: true});
    }
  }

  // Another window may have switched it meanwhile.
  function comeBack() {
    if (available && !busy && document.visibilityState === "visible") void read(true);
  }

  function sync(next = {}) {
    const opened = next.settingsOpen === true && !settingsOpen;
    if (next.settingsOpen !== undefined) settingsOpen = next.settingsOpen;
    const started = next.available === true && !available;
    if (next.available !== undefined) available = next.available === true;
    if ((started || (opened && available)) && !busy) void read();
    if (started || next.available === false) paint();
  }

  const toggle = element("catalog-upload-toggle");
  if (toggle) {
    toggle.addEventListener("change", () => void save(toggle));
    window.addEventListener("focus", comeBack);
    document.addEventListener("visibilitychange", comeBack);
  }
  window.BilikaraCatalogUpload = Object.freeze({sync});
})();
