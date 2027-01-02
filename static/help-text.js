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

  /* The name of a button that shows only an icon, as a bubble: by the mouse on
     the Host, and by holding the button on every phone. A press that opens the
     bubble does nothing else. The playback row has hints of its own. */
  const HOVER_MS = 400, HOLD_MS = 500, SLACK = 10;
  const OWN_HINT = ".player-control-row, .presentation-host-transport-row, .playback-song-actions, .window-controls, .rating-modal, [data-drag-handle], [draggable='true'], [role='switch'], [role='tab']";
  function showsText(button) {
    const texts = document.createTreeWalker(button, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      const text = texts.currentNode, parent = text.parentElement;
      // The text of a bubble and of a picture is no label; one for screen readers is 1px wide.
      if (!/[\p{L}\p{N}]/u.test(text.data) || parent.closest("svg, [role='tooltip']")) continue;
      if (parent.getClientRects().length && parent.offsetWidth > 1 && parseFloat(getComputedStyle(parent).fontSize)) return true;
    }
    return false;
  }
  function installIconHints() {
    const remote = document.documentElement.dataset.uiClient === "remote";
    const mouse = window.matchMedia("(any-hover: hover) and (any-pointer: fine)");
    const bubble = document.createElement("div");
    bubble.className = "remote-tooltip-bubble icon-hint";
    bubble.setAttribute("aria-hidden", "true"); // It repeats the name of the button.
    bubble.setAttribute("popover", "manual");
    bubble.hidden = true;
    document.body.append(bubble);
    let target = null, hovered = null, title = null, timer = 0, watch = 0, hold = null, swallow = false, showing = 0;

    const button = node => {
      const found = node?.closest?.("button");
      if (!found || found.closest(OWN_HINT) || showsText(found)) return null;
      // Help that stands on its button already opens by the mouse; only a finger misses it.
      const help = found.closest(".cache-advanced-info, .info-trigger-wrap");
      return help && !help.classList.contains("editing-tool-help") ? null : found;
    };
    const own = node => node.closest(".editing-tool-help")?.querySelector("[role='tooltip']")?.dataset.helpText;
    const words = node => own(node) || (node === hovered && title) || node.title || node.getAttribute("aria-label")
      || node.textContent.trim();

    function place() {
      const inset = 8, gap = 7, anchor = target.getBoundingClientRect();
      bubble.style.maxWidth = `${Math.min(320, innerWidth - 2 * inset)}px`;
      const {width, height} = bubble.getBoundingClientRect(), center = anchor.left + anchor.width / 2;
      const left = Math.max(inset, Math.min(center - width / 2, innerWidth - inset - width));
      const up = anchor.top - gap - inset >= height;
      bubble.dataset.tooltipDirection = up ? "up" : "down";
      bubble.style.left = `${left}px`;
      bubble.style.top = `${up ? anchor.top - gap - height : anchor.bottom + gap}px`;
      bubble.style.setProperty("--remote-tooltip-arrow-left", `${Math.max(10, Math.min(width - 10, center - left)) - 6}px`);
    }
    function hide() {
      window.clearTimeout(timer); window.clearInterval(watch);
      if (!target) return;
      const closing = ++showing;
      target = null;
      bubble.classList.remove("is-visible");
      Promise.allSettled((bubble.getAnimations?.() || []).map(animation => animation.finished)).then(() => {
        if (closing !== showing) return;
        if (bubble.hidePopover && bubble.matches(":popover-open")) bubble.hidePopover();
        bubble.hidden = true;
      });
    }
    function show(node) {
      const text = node.isConnected && node.getClientRects().length ? words(node) : "";
      if (!text) return false;
      ++showing;
      target = node;
      fill(bubble, text);
      // An engine without popovers draws it in the dialog that lies on top.
      if (!bubble.showPopover) (node.closest("dialog[open]") || document.body).append(bubble);
      bubble.hidden = false;
      if (bubble.showPopover && !bubble.matches(":popover-open")) bubble.showPopover();
      place();
      void getComputedStyle(bubble).opacity;
      bubble.classList.add("is-visible");
      // The button may go or be renamed without any event from the pointer.
      watch = window.setInterval(() => {
        if (!target?.isConnected || !target.getClientRects().length) hide();
        else if (words(target) !== text) { const again = target; hide(); show(again); }
      }, 500);
      return true;
    }
    // The browser would show a title beside the bubble, so it waits until the mouse has left.
    function leave() {
      if (hovered && title && !hovered.title) hovered.title = title;
      hovered = title = null;
      hide();
    }
    if (!remote) {
      document.addEventListener("pointerover", event => {
        if (event.pointerType !== "mouse" || !mouse.matches || hovered?.contains(event.target)) return;
        leave();
        const node = button(event.target);
        if (!node || own(node)) return;
        hovered = node; title = node.title;
        if (title) node.removeAttribute("title");
        timer = window.setTimeout(() => show(node), HOVER_MS);
      });
      document.addEventListener("pointerout", event => {
        if (hovered && !hovered.contains(event.relatedTarget)) leave();
      });
    }

    window.addEventListener("pointerdown", event => {
      swallow = false; hold = null;
      hide();
      if (event.pointerType === "mouse" || !event.isPrimary) return;
      const node = button(event.target);
      if (!node) return;
      const press = hold = {id: event.pointerId, x: event.clientX, y: event.clientY};
      timer = window.setTimeout(() => { if (hold === press && show(node)) swallow = press.shown = true; }, HOLD_MS);
    }, true);
    const release = event => {
      if (hold?.id !== event.pointerId) return;
      hold = null;
      hide();
    };
    window.addEventListener("pointermove", event => {
      if (hold?.id === event.pointerId && Math.hypot(event.clientX - hold.x, event.clientY - hold.y) > SLACK) release(event);
    }, true);
    for (const type of ["pointerup", "pointercancel"]) window.addEventListener(type, release, true);
    // Nor does it put the focus on the button, which would open help that stays.
    for (const type of ["mousedown", "click"]) window.addEventListener(type, event => {
      if (!swallow || !event.detail) return;
      if (type === "click") swallow = false;
      event.preventDefault(); event.stopImmediatePropagation();
    }, true);
    window.addEventListener("contextmenu", event => { if (hold) event.preventDefault(); }, true);
    for (const type of ["scroll", "keydown"]) window.addEventListener(type, hide, true);
    for (const type of ["blur", "resize"]) window.addEventListener(type, hide);
  }
  if (global.document?.body) installIconHints();

  global.BilikaraHelpText = {fill, isList: text => String(text).split("\n").filter(line => NAMED.test(line)).length > 1};
})(window);
