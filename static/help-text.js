// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Text of help bubbles, shared by the Host and the Remote. Help that names
   several things ("Name: what it does", one per line) becomes a list with the
   names in bold; any other text stays as it is. */
(function (global) {
  "use strict";
  const NAMED = /^([^：:\n]{1,40})([：:])\s*(\S.*)$/;

  function fill(node, value) {
    const text = String(value ?? "");
    const lines = text.split("\n"), named = lines.map(line => NAMED.exec(line));
    if (named.filter(Boolean).length < 2) {
      if (node.childElementCount || node.textContent !== text) node.textContent = text;
      return;
    }
    if (node.dataset.helpText === text && node.childElementCount) return;
    node.dataset.helpText = text;
    node.replaceChildren(...lines.map((line, index) => {
      const item = document.createElement("span");
      item.className = "help-item";
      if (!named[index]) { item.textContent = line; return item; }
      const name = document.createElement("strong");
      name.textContent = named[index][1] + named[index][2];
      item.append(name, (named[index][2] === ":" ? " " : "") + named[index][3]);
      return item;
    }));
  }

  global.BilikaraHelpText = {fill, isList: text => String(text).split("\n").filter(line => NAMED.test(line)).length > 1};
})(window);
