// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Host-only control over shared catalog uploads: the setting and its one-time
// notice. Rust owns both values; the notice is recorded as read only when its
// text is really in view as the user chooses. The notice is a toolbar line and
// its full text one more toolbar menu.
(() => {
  const endpoint = "/api/catalog/upload";
  const element = id => document.getElementById(id);
  let value = null;
  let available = false;
  let settingsOpen = false;
  let busy = false;
  let deferred = false;
  let sequence = 0;
  let origin = null;
  let layers = null;

  const valid = data => typeof data?.enabled === "boolean" && typeof data?.informed === "boolean";

  // Only the opened text counts, with every line inside the window and nothing
  // on top of it.
  function noticeOnScreen() {
    const text = element("catalog-upload-notice-text");
    if (!text?.getClientRects().length || document.visibilityState !== "visible") return false;
    const range = document.createRange();
    range.selectNodeContents(text);
    const lines = [...range.getClientRects()].filter(line => line.width > 0 && line.height > 0);
    return lines.length > 0 && lines.every(line => line.top >= -.5 && line.left >= -.5
      && line.bottom <= window.innerHeight + .5 && line.right <= window.innerWidth + .5
      && [line.left + 1, (line.left + line.right) / 2, line.right - 1].every(x => {
        const top = document.elementFromPoint(x, (line.top + line.bottom) / 2);
        return Boolean(top) && (text.contains(top) || top.contains(text) && element("catalog-upload-notice").contains(top));
      }));
  }
  // Like the other toolbar menus: one at a time, and gone as soon as another
  // layer opens, also without a click, or something else takes the focus.
  function setOpen(open, {restoreFocus = false} = {}) {
    if (open === state.uploadNoticeOpen) return;
    const panel = element("catalog-upload-notice-panel"), more = element("catalog-upload-notice-more");
    state.uploadNoticeOpen = open;
    panel.classList.toggle("hidden", !open);
    more.setAttribute("aria-expanded", String(open));
    layers?.disconnect();
    if (open) {
      dismissRemoteQrPreview();
      scheduleTopControlPopoverPositionSync();
      layers = layers || new MutationObserver(() => {
        if (primaryLayerOpen() || !panel.getClientRects().length) setOpen(false);
      });
      layers.observe(document.body, {subtree: true, childList: true, attributes: true, attributeFilter: ["open", "hidden", "class", "aria-modal", "aria-hidden"]});
    } else if (restoreFocus) more.focus({preventScroll: true});
  }
  const outside = target => !target.closest?.("#catalog-upload-notice-panel, #catalog-upload-notice-more");
  // Back to where the notice was entered, or else to the control beside it.
  function returnFocus() {
    const beside = element("remote-mini-trigger");
    const target = [origin, beside].find(node => node?.isConnected && node.getClientRects().length && !node.disabled);
    target?.focus({preventScroll: true});
    // The focus was put there; nobody asked for its preview.
    if (target === beside) dismissRemoteQrPreview();
  }
  function paintNotice() {
    const notice = element("catalog-upload-notice");
    if (!notice) return;
    // The session and restore banners float over this strip; wait for them.
    const covered = Boolean(document.querySelector("#critical-banner-region .is-visible"));
    const visible = available && !covered && !deferred && value?.enabled === true && value.informed === false;
    if (notice.hidden === !visible) return;
    const focused = notice.contains(document.activeElement);
    if (!visible) setOpen(false);
    notice.hidden = !visible;
    element("app-shell")?.classList.toggle("has-catalog-upload-notice", visible);
    if (focused) returnFocus();
  }
  function paint() {
    const group = element("catalog-upload-settings"), toggle = element("catalog-upload-toggle");
    if (!group || !toggle) return;
    group.hidden = !available;
    toggle.disabled = busy || !value;
    if (!busy) toggle.checked = value?.enabled === true;
    for (const button of document.querySelectorAll("[data-catalog-upload-choice]")) button.disabled = busy;
    paintNotice();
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
    report(next ? "" : "catalogUpload.readFailed");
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
      saved = true;
      report("");
    } catch {
      // Ask again next start; what is on disk now decides what the switch shows.
      if (change.informed) deferred = true;
      setAppMessage(t("catalogUpload.saveFailed"), true);
      await read();
    } finally {
      busy = false;
      control.removeAttribute("aria-busy");
      paint();
      // A disabled control loses the focus, so the notice cannot tell that it had it.
      if (focused && document.activeElement === document.body) {
        if (control.getClientRects().length) control.focus({preventScroll: true});
        else if (element("catalog-upload-notice").contains(control)) returnFocus();
      }
    }
    return saved;
  }

  async function choose(button) {
    if (!state.uploadNoticeOpen || !button.getClientRects().length) return;
    const off = button.dataset.catalogUploadChoice === "off", seen = noticeOnScreen();
    // Turning uploads off needs no reading; keeping them does.
    if (!seen && !off) {
      element("catalog-upload-notice-text").scrollIntoView({block: "nearest"});
      return;
    }
    if (await save({...(off ? {enabled: false} : {}), ...(seen ? {informed: true} : {})}, button) && value.enabled === false) setAppMessage(t("catalogUpload.turnedOff"));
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
    notice.addEventListener("click", event => {
      const button = event.target.closest("[data-catalog-upload-choice]");
      if (button) void choose(button);
      else if (event.target.closest("#catalog-upload-notice-more")) setOpen(!state.uploadNoticeOpen);
    });
    notice.addEventListener("focusin", event => {
      if (event.relatedTarget && !notice.contains(event.relatedTarget)) origin = event.relatedTarget;
    });
    // A click outside keeps the focus it moved; on plain page it goes back to View.
    document.addEventListener("click", event => {
      if (!state.uploadNoticeOpen || !outside(event.target)) return;
      const focus = document.activeElement;
      setOpen(false, {restoreFocus: (focus === document.body || notice.contains(focus))
        && !event.target.closest("button, a, input, select, textarea, label, summary, [tabindex]")});
    }, true);
    document.addEventListener("focusin", event => {
      if (state.uploadNoticeOpen && outside(event.target)) setOpen(false);
    });
    document.addEventListener("bilikara:i18n", () => { if (state.uploadNoticeOpen) scheduleTopControlPopoverPositionSync(); });
    toggle.addEventListener("change", () => void save({enabled: toggle.checked}, toggle));
    window.addEventListener("focus", comeBack);
    document.addEventListener("visibilitychange", comeBack);
    const banners = element("critical-banner-region");
    if (banners) new MutationObserver(paintNotice).observe(banners, {subtree: true, attributes: true, attributeFilter: ["class"]});
  }

  install();
  window.BilikaraCatalogUpload = Object.freeze({sync, setOpen});
})();
