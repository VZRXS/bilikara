// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Blocking head script. The page's own scripts are deferred, so without this a
// dark or Japanese client first shows the light page with its Chinese markup.
(function (root) {
  "use strict";
  var page = root.document.documentElement;
  // The Android App writes its own choice on the bundled Remote document
  // (RemoteBuiltin.document); it replaces the page's stored one.
  function saved(name, values) {
    try {
      var value = page.getAttribute("data-app-" + name) || root.localStorage.getItem("bilikara.ui." + name);
      return values.indexOf(value) < 0 ? null : value;
    } catch (_) { return null; }
  }
  function ready() { page.removeAttribute("data-awaiting-language"); }
  var language = saved("language", ["zh", "en", "ja"]);
  page.setAttribute("data-theme", saved("theme", ["dark", "blue"]) || "light");
  if (language && language !== "zh") {
    page.lang = language;
    page.setAttribute("data-awaiting-language", "");
    // The markup's own words are better than none when the page cannot start.
    root.setTimeout(ready, 3000);
  }
  root.BilikaraFirstPaint = { language: language, ready: ready };
})(window);
