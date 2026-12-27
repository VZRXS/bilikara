// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The browser's Back on the Remote closes what is open, then goes up one level,
   and only then leaves the page. Every open level has one entry in the history,
   made while a person opens it; closing it on the page takes the entry back.
   The App has its own Back (window.bilikaraRemoteBack) and does not install this. */
(() => {
  "use strict";
  /** depth(): how many levels are open now. close(): closes the top one, or returns false. */
  function install({depth, close, watch = document.body}) {
    const saved = () => Number(history.state?.remoteDepth) || 0;
    let queued = false, travelling = 0, stopped = false;
    function sync() {
      queued = false;
      if (travelling || stopped) return;
      const open = depth(), entries = saved();
      if (open > entries) {
        // The page restores its own positions; the browser's would fight them.
        history.scrollRestoration = "manual";
        for (let level = entries + 1; level <= open; level++) history.pushState({...history.state, remoteDepth: level}, "");
      } else if (open < entries) {
        travelling = setTimeout(arrived, 1000);
        history.go(open - entries);
      } else if (!open) history.scrollRestoration = "auto";
    }
    function arrived() { clearTimeout(travelling); travelling = 0; schedule(); }
    function schedule() {
      if (queued || stopped) return;
      queued = true;
      requestAnimationFrame(sync);
    }
    function travelled(event) {
      if (stopped) return;
      if (travelling) {
        // Our own step after something was closed on the page: nobody else's concern.
        event.stopImmediatePropagation();
        arrived();
        return;
      }
      for (let tries = 8; tries && depth() > saved(); tries--) if (!close()) break;
      schedule();
    }
    window.addEventListener("popstate", travelled, true);
    const observer = new MutationObserver(schedule);
    observer.observe(watch, {subtree: true, childList: true, attributes: true, attributeFilter: ["class", "hidden", "open", "aria-modal", "aria-expanded"]});
    schedule();
    return {sync, stop() { stopped = true; clearTimeout(travelling); observer.disconnect(); window.removeEventListener("popstate", travelled, true); }};
  }
  window.BilikaraRemoteBack = {install};
})();
