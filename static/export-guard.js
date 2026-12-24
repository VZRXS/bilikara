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

  return { createExportGuard, bindBackdropDismiss };
}));
