// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) {
    module.exports = api;
  }
  if (root) {
    root.BilikaraExportGuard = api;
  }
}(typeof globalThis !== "undefined" ? globalThis : this, function () {
  "use strict";

  function createExportGuard(buttons) {
    const guardedButtons = Array.from(buttons || []).filter(Boolean);
    let busy = false;
    let originalDisabledStates = [];

    function setBusy(value) {
      busy = Boolean(value);
      if (busy) {
        originalDisabledStates = guardedButtons.map((button) => Boolean(button.disabled));
      }
      guardedButtons.forEach((button, index) => {
        button.disabled = busy ? true : originalDisabledStates[index];
        if (busy) {
          button.setAttribute("aria-busy", "true");
        } else {
          button.removeAttribute("aria-busy");
        }
      });
      if (!busy) {
        originalDisabledStates = [];
      }
    }

    async function run(task) {
      if (busy) {
        return false;
      }
      if (typeof task !== "function") {
        throw new TypeError("export task must be a function");
      }

      setBusy(true);
      try {
        await task();
        return true;
      } finally {
        setBusy(false);
      }
    }

    return {
      isBusy: () => busy,
      run,
    };
  }

  // Native dialog backdrop events target the dialog itself. Require a
  // stationary primary pointer that both began and ended outside its box.
  function bindBackdropDismiss(dialog, canDismiss, dismiss = () => dialog.close()) {
    let start = null;
    const outside = event => {
      const r = dialog.getBoundingClientRect();
      return event.target === dialog && (event.clientX < r.left || event.clientX > r.right
        || event.clientY < r.top || event.clientY > r.bottom);
    };
    const reset = () => { start = null; };
    dialog.addEventListener("pointerdown", event => {
      start = event.isPrimary && event.button === 0 && outside(event) && canDismiss() ? event : null;
    });
    dialog.addEventListener("pointercancel", reset);
    dialog.addEventListener("close", reset);
    dialog.addEventListener("click", event => {
      const down = start;
      reset();
      if (down && outside(event) && canDismiss()
          && Math.hypot(event.clientX - down.clientX, event.clientY - down.clientY) < 8) dismiss();
    });
  }

  // The keyboard on the screen sends keys too, and its Done submits like a press
  // without a pointer. Whoever types into a field with it looks for no focus line
  // on what opens next; Tab, Escape and the arrows come from real keys.
  const NAVIGATION = ["Tab", "Escape", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown"];
  function typedOnScreen(event) {
    return Boolean(window.matchMedia?.("(pointer: coarse)").matches) && !NAVIGATION.includes(event.key)
      && Boolean(document.activeElement?.matches?.('textarea, [contenteditable="true"], input:not([type="checkbox"], [type="radio"], [type="range"], [type="file"], [type="button"], [type="submit"])'));
  }

  // A waiting label is often shorter than the action it replaces, and disabling
  // the button drops its focus. The button keeps the width it was pressed at,
  // so its neighbors stay where they are. A key press takes an unclaimed focus
  // back, unless a pointer was used since: it would only leave a keyboard line.
  function keepBusyPlace(root) {
    if (typeof MutationObserver === "undefined") return;
    const presses = new WeakMap(), page = document.documentElement.dataset;
    const pointer = () => (page.hostInputModality || page.remoteInputModality) === "pointer";
    root.addEventListener("click", event => {
      const button = event.target.closest?.("button");
      if (button && button.getAttribute("aria-busy") !== "true") {
        presses.set(button, { width: button.getBoundingClientRect().width, focused: event.detail === 0 && document.activeElement === button });
      }
    }, true);
    new MutationObserver(records => {
      for (const { target } of records) {
        const press = presses.get(target);
        if (!press) continue;
        if (target.getAttribute("aria-busy") === "true") { target.style.minWidth = `${press.width}px`; continue; }
        target.style.removeProperty("min-width");
        presses.delete(target);
        if (press.focused && !pointer() && !target.disabled && document.activeElement === document.body) target.focus({ preventScroll: true });
      }
    }).observe(root, { attributes: true, attributeFilter: ["aria-busy"], subtree: true });
  }

  // A page repaints its labels while a button is held. WebKit drops a click whose text
  // node was replaced between press and release, also by the same words: a label
  // that has not changed is left alone, and a new one goes into the node it has.
  function writeLabel(node, value) {
    const text = String(value ?? ""), own = node.firstChild;
    if (node.textContent === text) return;
    if (text && own?.nodeType === 3 && !own.nextSibling) own.data = text;
    else node.textContent = text;
  }

  return { createExportGuard, bindBackdropDismiss, keepBusyPlace, typedOnScreen, writeLabel };
}));
