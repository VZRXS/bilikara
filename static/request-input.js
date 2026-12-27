// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Text entry shared by the Host and the Remote. */
(function () {
  "use strict";
  // On macOS and iPad an input method reports the Escape that dismisses its
  // candidates as an ordinary Escape. It belongs to the text, not to the open layer.
  globalThis.addEventListener?.("keydown", (event) => {
    if (event.key === "Escape" && (event.isComposing || event.keyCode === 229)) event.stopImmediatePropagation();
  }, true);
  // Preserve link boundaries when pasting multiline share text.
  const input = document.getElementById("url-input");
  input?.addEventListener("paste", (event) => {
    if (input.disabled || input.readOnly) return;
    const text = event.clipboardData?.getData("text/plain") || "";
    if (!/[\r\n\t]/u.test(text)) return;
    event.preventDefault();
    input.setRangeText(text.replace(/[\r\n\t]+/gu, " "), input.selectionStart, input.selectionEnd, "end");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
})();
