// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// The native startup check proceeds even if the bundled catalog cannot be read.
(() => {
  "use strict";
  const valid = language => ["zh", "en", "ja"].includes(language);
  let language;
  try { language = localStorage.getItem("bilikara.ui.language"); } catch { /* Private storage can be unavailable. */ }
  if (!valid(language)) {
    language = (navigator.languages || [navigator.language])
      .map(locale => String(locale).toLowerCase().split(/[-_]/)[0]).find(valid) || "en";
  }
  const status = document.getElementById("bootstrap-status");
  let labels = {}, current;
  function renderStatus() {
    if (!current) return;
    const message = (labels[current.key] || current.fallback) + current.detail;
    status.textContent = current.failed
      ? (labels["startup.failed"] || "启动检查失败：{message}").replace("{message}", () => message)
      : message;
  }
  window.BilikaraStartupCopy = {
    show(key, fallback, failed, detail) {
      current = {key, fallback, failed, detail: detail || ""};
      renderStatus();
    },
  };
  fetch("/i18n.json").then(response => response.ok ? response.json() : null).then(catalog => {
    if (!catalog || !catalog.languages[language]) return;
    labels = catalog.languages[language];
    document.documentElement.lang = language === "zh" ? "zh-CN" : language;
    document.querySelectorAll("[data-i18n]").forEach(node => {
      if (labels[node.dataset.i18n]) node.textContent = labels[node.dataset.i18n];
    });
    renderStatus();
  }).catch(() => {});
})();
