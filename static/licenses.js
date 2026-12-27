// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The license texts of this copy, from the Host itself: a phone cannot open the files of a package. */
(function () {
  "use strict";
  const byId = id => document.getElementById(id);
  const dialog = byId("licenses-dialog");
  const button = byId("licenses-button");
  if (!dialog || !button) return;

  // The texts are broken at a fixed width. A line that was full goes on in the next one,
  // so that a narrow page breaks them only once.
  function flow(text) {
    return text.replace(/^(?=.{56})(?!.* \| )(.*\S)[ \t]*\n[ \t]*(?=[^\s*=|-])/gm, "$1 ");
  }

  async function load(part) {
    const text = part.querySelector("pre");
    if (!part.open || text.dataset.state === "ready" || text.dataset.state === "loading") return;
    text.dataset.state = "loading";
    text.textContent = t("licenses.loading");
    try {
      const response = await fetch(`/licenses/${part.dataset.license}.txt`, { signal: AbortSignal.timeout?.(15000) });
      if (!response.ok) throw new Error(`licenses ${response.status}`);
      text.textContent = flow(await response.text());
      text.dataset.state = "ready";
    } catch {
      text.textContent = t("licenses.failed");
      text.dataset.state = "failed";
    }
  }

  button.addEventListener("click", () => { if (!dialog.open) dialog.showModal(); });
  byId("licenses-close").addEventListener("click", () => dialog.close());
  BilikaraExportGuard.bindBackdropDismiss(dialog, () => true);
  dialog.addEventListener("close", () => {
    for (const part of dialog.querySelectorAll("details[open]")) part.open = false;
    button.focus({ preventScroll: true });
  });
  for (const part of dialog.querySelectorAll("[data-license]")) part.addEventListener("toggle", () => load(part));
  byId("licenses-link").addEventListener("click", event => {
    event.preventDefault();
    openExternalUrl(event.currentTarget.href);
  });
})();
