// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Appearance belongs to the viewer, like language and theme. These values
// never enter queue commands, playback identity or session records.
(() => {
  "use strict";

  const root = document.documentElement;
  const colorKey = "bilikara.requester.colors";
  const styleKey = "bilikara.requester.style";
  const colors = document.getElementById("requester-multicolor");
  const style = document.getElementById("requester-display-style");
  const trashIcon = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 6h18M19 6v14H5V6m4 0V3h6v3M10 10v7M14 10v7"/></svg>';

  function read(key) {
    try { return localStorage.getItem(key); } catch { return null; }
  }

  function apply(color, form) {
    const nextColor = color === "theme" ? "theme" : "identity";
    const nextForm = form === "text" ? "text" : "badge";
    const changed = root.dataset.requesterColors !== nextColor || root.dataset.requesterStyle !== nextForm;
    root.dataset.requesterColors = nextColor;
    root.dataset.requesterStyle = nextForm;
    if (colors) colors.checked = root.dataset.requesterColors === "identity";
    if (style) style.value = root.dataset.requesterStyle;
    if (changed) window.dispatchEvent(new Event("bilikara:requester-appearance"));
  }

  function save(key, value) {
    try { localStorage.setItem(key, value); } catch { /* The open page retains the choice. */ }
  }

  // Session members take tones in the order they joined the session: the Host
  // records a stable join_order per member ID, so a colour survives renames,
  // roster reordering, refreshes and restarts, and every client agrees. The
  // tones are ordered so early joiners differ most (the first two by 163deg of
  // hue, adjacent joiners by at least 63deg); a ninth member starts over.
  const JOIN_TONES = ["0", "5", "2", "3", "6", "4", "1", "7"];
  const memberKey = name => name.normalize("NFC").trim();
  let members = { byId: new Map(), byName: new Map(), away: new Set(), signature: "" };
  // Each toned node remembers whom it names, so a roster change can re-tone it.
  const toneSources = new WeakMap();

  // Requesters outside the roster (and records of former members) keep a tone
  // derived from their recorded label, the same on every surface.
  function toneForName(name) {
    let hash = 0;
    for (const char of name.normalize("NFC")) {
      hash = (hash * 31 + char.codePointAt(0)) % 2147483647;
    }
    return String(hash % 8);
  }

  // Current and queued items name their member by ID; the Host sends null once
  // that member has left or the owner is unknown, and such an item never lends
  // a later namesake's tone. History (and a Host without requester IDs) omits
  // the field and carries only the request-time label, which still matches a
  // current member's name, so a finished song keeps its singer's tone.
  function toneFor(name, userId) {
    const order = typeof userId === "string" && userId ? members.byId.get(userId)
      : userId === undefined ? members.byName.get(memberKey(name)) : undefined;
    return order === undefined ? toneForName(name) : JOIN_TONES[order % JOIN_TONES.length];
  }

  function applyNameTone(node, value, userId) {
    if (!node) return;
    const name = String(value || "").trim();
    // Keep null (owner gone) distinct from an omitted ID (history, older Host).
    const id = typeof userId === "string" || userId === null ? userId : undefined;
    if (name) {
      toneSources.set(node, { name, id });
      const tone = toneFor(name, id);
      if (node.dataset.requesterTone !== tone) node.dataset.requesterTone = tone;
    } else {
      toneSources.delete(node);
      delete node.dataset.requesterTone;
    }
  }

  // Every snapshot carries the roster; only a changed roster re-tones the
  // nodes already on screen.
  function setMembers(entries) {
    const byId = new Map(), byName = new Map(), away = new Set();
    for (const entry of Array.isArray(entries) ? entries : []) {
      const order = entry?.join_order;
      if (typeof entry?.id !== "string" || !Number.isInteger(order) || order < 0) continue;
      byId.set(entry.id, order);
      if (entry.away === true) away.add(entry.id);
      if (typeof entry.name === "string") byName.set(memberKey(entry.name), order);
    }
    const signature = JSON.stringify([[...byId], [...byName], [...away]]);
    if (signature === members.signature) return;
    members = { byId, byName, away, signature };
    for (const node of document.querySelectorAll("[data-requester-tone]")) {
      const source = toneSources.get(node);
      if (source) applyNameTone(node, source.name, source.id);
    }
  }

  const rendered = new WeakMap();

  // Only a member has this state: no older label and no name alone.
  function isAway(userId) {
    return typeof userId === "string" && members.away.has(userId);
  }

  function renderRequester(node, requesterName, translate, requesterUserId, away = false) {
    if (!node) return;
    const name = String(requesterName || "").trim();
    const pattern = translate("request.requesterBadge", { name: "\uFFFC" });
    const label = pattern.includes("\uFFFC") ? pattern : "Requester \uFFFC";
    const state = name && away ? translate("session.away") : "";
    const prior = rendered.get(node);
    if (prior?.name === name && prior.label === label && prior.state === state) {
      // The label is unchanged; the member it names may not be.
      if (name) applyNameTone(node, name, requesterUserId);
      return;
    }
    rendered.set(node, { name, label, state });
    node.classList.toggle("hidden", !name);
    node.classList.toggle("is-away", Boolean(state));
    if (!name) {
      node.replaceChildren();
      node.removeAttribute("title");
      applyNameTone(node, "");
      return;
    }

    const marker = label.indexOf("\uFFFC");
    const before = document.createElement("span");
    const after = document.createElement("span");
    const value = document.createElement("bdi");
    before.className = after.className = "requester-context";
    value.className = "requester-name";
    before.textContent = label.slice(0, marker);
    after.textContent = label.slice(marker + 1);
    value.textContent = name;
    node.title = label.replace("\uFFFC", () => name) + (state && ` · ${state}`);
    applyNameTone(node, name, requesterUserId);
    node.replaceChildren(before, value, after);
    if (state) {
      // A long name ends before this does.
      const note = document.createElement("span");
      note.className = "requester-away";
      note.textContent = ` · ${state}`;
      node.append(note);
    }
  }

  let openMenu = null;
  let geometryFrame = 0;
  let geometryObserver = null;

  function placeActions(menu) {
    const row = menu.closest(".song-item, .queue-item, .history-item");
    const trigger = row?.querySelector(".menu-toggle");
    const fixed = getComputedStyle(menu).position === "fixed";
    const parent = fixed ? null : menu.offsetParent;
    if (!trigger || (!fixed && !parent)) return;

    const viewport = window.visualViewport;
    const viewportLeft = viewport?.offsetLeft || 0;
    const viewportTop = viewport?.offsetTop || 0;
    const rowBox = row.getBoundingClientRect();
    const anchor = trigger.getBoundingClientRect();
    const offset = parent?.getBoundingClientRect();
    const style = getComputedStyle(menu);
    const inset = parseFloat(style.getPropertyValue("--row-menu-inset"));
    const gap = parseFloat(style.getPropertyValue("--row-menu-anchor-gap"));
    const padding = parseFloat(style.paddingLeft);
    const remote = root.dataset.uiClient === "remote";
    const portrait = root.dataset.hostLayout === "portrait";
    const dock = (remote ? document.getElementById("playback-dock")
      : portrait ? document.getElementById("android-host-dock") : null)?.getBoundingClientRect();
    const scrollport = remote ? null : (row.closest(".list-stage.is-whole-list-scrollable")
      || row.closest(".playlist, .history-list"))?.getBoundingClientRect();
    let left = Math.max(viewportLeft + inset, rowBox.left + padding);
    const right = Math.min(anchor.left - gap, rowBox.right - padding,
      viewportLeft + (viewport?.width || innerWidth) - inset);
    const top = Math.max(viewportTop + inset, scrollport?.top ?? -Infinity);
    const bottom = Math.min(viewportTop + (viewport?.height || innerHeight) - inset,
      dock?.height ? dock.top - inset : Infinity, scrollport?.bottom ?? Infinity);

    const set = (name, value) => {
      const next = `${value.toFixed(2)}px`;
      if (menu.style.getPropertyValue(name) !== next) menu.style.setProperty(name, next);
    };
    // Keep one line: start left of the row, inside the list, before wrapping.
    // A line that still cannot fit becomes two whole rows, never a lone action: the
    // ordering pair above the rest or, for wide labels, beside the first of them.
    delete menu.dataset.menuRows;
    // Measured free of the screen's width, which would already wrap it and hide what the rows need.
    menu.style.setProperty("--row-menu-max-width", "none");
    // offsetWidth drops part of a pixel, enough to push the last action down.
    const line = menu.offsetWidth + 1;
    let width = right - left;
    if (line > width) {
      const edge = Math.max(viewportLeft + inset, fixed ? -Infinity : (scrollport?.left ?? -Infinity));
      const ordering = menu.querySelectorAll(".queue-move-button");
      if (line <= right - edge) {
        left = Math.max(edge, right - line);
        width = right - left;
      } else if (ordering.length) {
        const gap = parseFloat(style.columnGap) || 0;
        const secondRow = Array.from(ordering).reduce((rest, button) => rest - button.offsetWidth - gap, line);
        width = Math.min(right - edge, Math.ceil(secondRow));
        menu.dataset.menuRows = secondRow > width ? "shared" : "two";
      }
    }
    set("--row-menu-max-width", Math.max(0, width));
    set("--row-menu-max-height", Math.max(0, bottom - top));
    const x = Math.max(left, right - menu.offsetWidth);
    const y = Math.max(top, Math.min((anchor.top + anchor.bottom - menu.offsetHeight) / 2, bottom - menu.offsetHeight));
    set("--row-menu-x", fixed ? x : x - offset.left - parent.clientLeft + parent.scrollLeft);
    set("--row-menu-y", fixed ? y : y - offset.top - parent.clientTop + parent.scrollTop);
  }

  function scheduleActionGeometry() {
    if (!openMenu || geometryFrame) return;
    geometryFrame = requestAnimationFrame(() => {
      geometryFrame = 0;
      if (openMenu?.isConnected && !openMenu.inert) placeActions(openMenu);
      else if (openMenu) trackActions(openMenu, false);
    });
  }

  function trackActions(menu, visible) {
    if (!visible && menu !== openMenu) return;
    geometryObserver?.disconnect();
    openMenu = visible ? menu : null;
    if (!openMenu) return;
    // A page that still slides in would carry a menu placed on the screen.
    if (getComputedStyle(menu).position === "fixed") for (let page = menu.parentElement; page; page = page.parentElement) {
      for (const motion of page.getAnimations?.() || []) {
        if (Number.isFinite(motion.effect?.getComputedTiming().endTime)) motion.finish();
      }
    }
    placeActions(menu);
    if (typeof ResizeObserver === "function") {
      if (!geometryObserver) geometryObserver = new ResizeObserver(scheduleActionGeometry);
      geometryObserver.observe(menu);
      const row = menu.closest(".song-item, .queue-item, .history-item");
      if (row) geometryObserver.observe(row);
      if (menu.offsetParent) geometryObserver.observe(menu.offsetParent);
    }
  }

  window.addEventListener("resize", scheduleActionGeometry);
  window.visualViewport?.addEventListener("resize", scheduleActionGeometry);
  window.visualViewport?.addEventListener("scroll", scheduleActionGeometry);
  document.fonts?.addEventListener("loadingdone", scheduleActionGeometry);
  document.addEventListener("scroll", scheduleActionGeometry, true);

  document.addEventListener("keydown", event => {
    const button = event.target.closest?.(".media-row-actions button");
    if (!button || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    const enabled = Array.from(button.closest(".media-row-actions").querySelectorAll("button:not(:disabled)"));
    const index = enabled.indexOf(button);
    if (index < 0) return;
    const next = event.key === "Home" ? 0 : event.key === "End" ? enabled.length - 1
      : (index + (event.key === "ArrowRight" ? 1 : enabled.length - 1)) % enabled.length;
    enabled[next].focus({ preventScroll: true });
    event.preventDefault();
    event.stopPropagation();
  });

  const songs = data => [data?.current_item, ...(data?.playlist || [])];
  // The song that a request has just put into the list: new there, and asked for
  // under this name. Others may have asked for songs in the same moment.
  function requestedSong(before, data, requester) {
    const known = new Set(songs(before).map(item => String(item?.id ?? "")));
    const place = songs(data).findIndex(item => item && !known.has(String(item.id)) && item.requester_name === requester);
    return place < 0 ? null : { item: songs(data)[place], place };
  }
  // The message after a request: the song, who sings it, and when.
  function showRequested(toast, text, { item, place }, translate) {
    const title = document.createElement("strong"), line = document.createElement("span"), tag = document.createElement("span");
    title.className = "request-toast-title";
    title.textContent = item.display_title;
    line.className = "request-toast-place";
    tag.className = "requester-meta";
    renderRequester(tag, item.requester_name, translate, item.requester_user_id);
    line.append(tag, " ", place === 0 ? translate("request.placeCurrent") : place === 1 ? translate("request.placeNext") : translate("request.placeNumber", { number: place }));
    text.replaceChildren(title, " ", line);
    toast.classList.add("is-request");
  }

  colors?.addEventListener("change", () => {
    const value = colors.checked ? "identity" : "theme";
    apply(value, root.dataset.requesterStyle);
    save(colorKey, value);
  });
  style?.addEventListener("change", () => {
    apply(root.dataset.requesterColors, style.value);
    save(styleKey, style.value);
  });
  window.addEventListener("storage", event => {
    if (event.key === colorKey || event.key === styleKey || event.key === null) {
      apply(read(colorKey), read(styleKey));
    }
  });
  apply(read(colorKey), read(styleKey));

  for (const template of document.querySelectorAll("#playlist-item-template, #queue-item-template, #history-item-template")) {
    for (const button of template.content.querySelectorAll("[data-trash-icon]")) button.innerHTML = trashIcon;
  }
  // A list title keeps its line. A count that does not fit beside it follows the
  // small line (eyebrow or phone subtitle). Before either line is cut or reaches an
  // action, a phone toolbar gives up its spacing and a desktop one takes its shorter
  // export label and only then narrower buttons; then the count takes the whole small line.
  function fitListCount(heading) {
    const count = heading.querySelector(".queue-count, .list-count"), title = count?.previousElementSibling;
    const tag = heading.parentElement.querySelector(".section-tag, .panel-tag"), phone = heading.closest(".android-page-heading");
    const bar = phone || heading.closest(".queue-card-head");
    if (!title || !tag) return;
    const width = node => { const range = document.createRange(); range.selectNodeContents(node); return range.getBoundingClientRect().width; };
    const size = node => parseFloat(getComputedStyle(node).fontSize);
    const clear = () => { delete heading.dataset.countBelow; delete tag.dataset.listCount; delete tag.dataset.listCountOnly; };
    clear(); if (bar) delete bar.dataset.headingTight;
    if (!heading.clientWidth) return;
    const place = () => {
      clear();
      // English and Japanese phone pages already show the count on the small line.
      if (getComputedStyle(count).position !== "absolute") {
        if (width(title) + 8 + width(count) <= heading.clientWidth + 0.5) return true;
        heading.dataset.countBelow = ""; tag.dataset.listCount = count.textContent;
      }
      // The first action starts 12px after a desktop heading, whose small line runs on above it.
      return title.scrollWidth <= title.clientWidth && width(title) <= heading.clientWidth + 0.5
        && width(tag) + 6 + width(count) * size(tag) / size(count) <= heading.clientWidth + (phone || !bar ? 0.5 : 4);
    };
    if (place()) return;
    if (bar) for (const step of phone ? [""] : ["", "more"]) { bar.dataset.headingTight = step; if (place()) return; }
    if (tag.dataset.listCount) tag.dataset.listCountOnly = "";
  }
  const listHeadings = [...document.querySelectorAll("h2")].filter(node => node.querySelector(".queue-count, .list-count"));
  let fitFrame = 0;
  const fitListCounts = () => { fitFrame = fitFrame || requestAnimationFrame(() => { fitFrame = 0; listHeadings.forEach(fitListCount); }); };
  if (listHeadings.length && typeof ResizeObserver === "function" && typeof MutationObserver === "function") {
    const resized = new ResizeObserver(fitListCounts), changed = new MutationObserver(fitListCounts);
    for (const heading of listHeadings) { resized.observe(heading); changed.observe(heading, { characterData: true, childList: true, subtree: true }); }
    document.fonts?.addEventListener?.("loadingdone", fitListCounts);
  }
  // A song joins at its singer's turn, often in the middle of the queue. Its row
  // is tinted for a moment, so the room sees where it went. The first list, a
  // reorder and more than three songs at once (a restored session) stay plain.
  const ADDED_MS = 2600;
  function additions() {
    let known = null;
    const since = new Map();
    return {
      sync(items) {
        const ids = items.map(item => String(item.id || "")), now = performance.now();
        const fresh = known ? ids.filter(id => id && !known.has(id)) : [];
        known = new Set(ids);
        for (const [id, at] of since) if (now - at >= ADDED_MS || !known.has(id)) since.delete(id);
        if (fresh.length <= 3) for (const id of fresh) since.set(id, now);
      },
      paint(node, id) {
        const elapsed = performance.now() - (since.get(String(id || "")) ?? -Infinity), added = elapsed < ADDED_MS;
        if (added && !node.classList.contains("is-just-added")) {
          node.style.setProperty("--added-elapsed", `-${Math.round(elapsed)}ms`);
          // Also in a list that is hidden meanwhile, where no animation runs.
          setTimeout(() => node.classList.remove("is-just-added"), ADDED_MS - elapsed);
        }
        node.classList.toggle("is-just-added", added);
      },
    };
  }

  window.BilikaraMediaList = Object.freeze({ additions, isAway, renderRequester, requestedSong, showRequested, applyNameTone, setMembers, toneFor, trackActions, trashIcon });
})();
