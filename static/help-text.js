// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Text of help bubbles, shared by the Host and the Remote. Help that names
   several things ("Name: what it does", one per line) becomes a list with the
   names in bold; any other text stays as it is. */
(function (global) {
  "use strict";
  const NAMED = /^([^：:\n]{1,40})([：:])\s*(\S.*)$/;
  // The end of a Chinese or Japanese line, kept together so that no line holds a
  // single character. `text-wrap: pretty` does this only outside WebKit.
  const END = /(?:[\u3040-\u30ff\u3400-\u9fff]{3}|[\w.-]+ ?[\u3040-\u30ff\u3400-\u9fff]{1,2})[。！？」』）]*$/;

  function put(node, text) {
    const end = END.exec(text);
    if (!end || !end.index) { node.append(text); return; }
    const last = document.createElement("span");
    last.className = "line-end";
    last.textContent = end[0];
    node.append(text.slice(0, end.index), last);
  }

  function fill(node, value) {
    const text = String(value ?? "");
    const lines = text.split("\n"), named = lines.map(line => NAMED.exec(line));
    if (node.dataset.helpText === text && node.textContent.length >= text.length - lines.length) return;
    node.dataset.helpText = text;
    if (named.filter(Boolean).length < 2) {
      node.replaceChildren();
      put(node, text);
      return;
    }
    node.replaceChildren(...lines.map((line, index) => {
      const item = document.createElement("span");
      item.className = "help-item";
      if (!named[index]) { put(item, line); return item; }
      const name = document.createElement("strong");
      name.textContent = named[index][1] + named[index][2];
      item.append(name, named[index][2] === ":" ? " " : "");
      put(item, named[index][3]);
      return item;
    }));
  }

  global.BilikaraHelpText = {fill, isList: text => String(text).split("\n").filter(line => NAMED.test(line)).length > 1};
})(window);
