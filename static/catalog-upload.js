// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// The Host records the first visible notice on this device. Answering it and
// changing the setting are optional, including on upgrade.
(() => {
  const endpoint = "/api/catalog/upload";
  const element = id => document.getElementById(id);
  let value = null;
  let available = false;
  let settingsOpen = false;
  let busy = false;
  let shownHere = false;
  let onScreen = false;
  let sequence = 0;

  const valid = data => typeof data?.enabled === "boolean" && typeof data?.informed === "boolean";

  // The notice stays in this window until it is answered. A background tab or
  // another page has not shown it yet.
  async function rememberNotice() {
    if (shownHere || busy || !available || !value?.enabled || value.informed
      || document.visibilityState !== "visible" || !onScreen) return;
    shownHere = true;
    try {
      // Never write the switch from a stale read. Another window might
      // have just turned uploads off.
      // This background receipt may still be in flight when the page reloads.
      await fetchHostApi(endpoint, {
        method: "POST", headers: clientHeaders({"Content-Type": "application/json"}),
        body: JSON.stringify({informed: true}), keepalive: true,
      });
    } catch { /* A later visit can show it again if saving failed. */ }
  }
  function paint() {
    const group = element("catalog-upload-settings"), toggle = element("catalog-upload-toggle");
    if (!group || !toggle) return;
    group.hidden = !available;
    toggle.disabled = busy || !value;
    if (!busy) toggle.checked = value?.enabled === true;
    for (const button of document.querySelectorAll("[data-catalog-upload-choice]")) button.disabled = busy;
    const notice = element("catalog-upload-notice");
    if (notice) notice.hidden = !(available && value?.enabled && (shownHere || !value.informed));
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
    if (!next?.enabled) shownHere = false;
    report(!next ? "catalogUpload.readFailed" : next.temporary ? "catalogUpload.temporary" : "");
    paint();
  }
  async function save(change, control) {
    if (busy || !value) return false;
    ++sequence;
    busy = true;
    const focused = document.activeElement === control;
    control.setAttribute("aria-busy", "true");
    paint();
    let saved = false;
    try {
      const next = await apiPost(endpoint, change);
      if (!valid(next)) throw new Error();
      value = next;
      shownHere = false;
      saved = true;
      report("");
    } catch {
      await read();
      const temporary = change.enabled === false && value?.temporary;
      setAppMessage(t(temporary ? "catalogUpload.temporary" : "catalogUpload.saveFailed"), true);
    } finally {
      busy = false;
      control.removeAttribute("aria-busy");
      paint();
      if (focused && document.activeElement === document.body && control.getClientRects().length) control.focus({preventScroll: true});
    }
    return saved;
  }

  async function choose(button) {
    const off = button.dataset.catalogUploadChoice === "off";
    const change = off ? {enabled: false, informed: true} : {informed: true};
    if (await save(change, button) && !value.enabled) setAppMessage(t("catalogUpload.turnedOff"));
  }
  // Another window may have answered or switched meanwhile.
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
  function install() {
    const notice = element("catalog-upload-notice"), toggle = element("catalog-upload-toggle");
    if (!notice || !toggle) return;
    const title = element("catalog-upload-notice-title");
    new IntersectionObserver(entries => {
      onScreen = entries[entries.length - 1].isIntersecting;
      if (onScreen) void rememberNotice();
    }).observe(title);
    document.addEventListener("visibilitychange", rememberNotice);
    notice.addEventListener("click", event => {
      const button = event.target.closest("[data-catalog-upload-choice]");
      if (button) void choose(button);
    });
    toggle.addEventListener("change", () => void save({enabled: toggle.checked, informed: true}, toggle));
    window.addEventListener("focus", comeBack);
    document.addEventListener("visibilitychange", comeBack);
  }

  install();
  window.BilikaraCatalogUpload = Object.freeze({sync});
})();
