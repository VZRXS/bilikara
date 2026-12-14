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

  // History and public Remote carry the recorded requester's label. Using the
  // same name key on every surface avoids tint changes when a song moves there.
  function toneForName(name) {
    let hash = 0;
    for (const char of name.normalize("NFC")) {
      hash = (hash * 31 + char.codePointAt(0)) % 2147483647;
    }
    return String(hash % 8);
  }

  function applyNameTone(node, value) {
    if (!node) return;
    const name = String(value || "").trim();
    if (name) node.dataset.requesterTone = toneForName(name);
    else delete node.dataset.requesterTone;
  }

  const rendered = new WeakMap();

  function renderRequester(node, requesterName, translate) {
    if (!node) return;
    const name = String(requesterName || "").trim();
    const pattern = translate("request.requesterBadge", { name: "\uFFFC" });
    const label = pattern.includes("\uFFFC") ? pattern : "Requester \uFFFC";
    const prior = rendered.get(node);
    if (prior?.name === name && prior.label === label) return;
    rendered.set(node, { name, label });
    node.classList.toggle("hidden", !name);
    if (!name) {
      node.replaceChildren();
      node.removeAttribute("title");
      delete node.dataset.requesterTone;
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
    node.title = label.replace("\uFFFC", () => name);
    applyNameTone(node, name);
    node.replaceChildren(before, value, after);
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
    const left = Math.max(viewportLeft + inset, rowBox.left + padding);
    const right = Math.min(anchor.left - gap, rowBox.right - padding,
      viewportLeft + (viewport?.width || innerWidth) - inset);
    const top = Math.max(viewportTop + inset, scrollport?.top ?? -Infinity);
    const bottom = Math.min(viewportTop + (viewport?.height || innerHeight) - inset,
      dock?.height ? dock.top - inset : Infinity, scrollport?.bottom ?? Infinity);

    const set = (name, value) => {
      const next = `${value.toFixed(2)}px`;
      if (menu.style.getPropertyValue(name) !== next) menu.style.setProperty(name, next);
    };
    set("--row-menu-max-width", Math.max(0, right - left));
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
  window.BilikaraMediaList = Object.freeze({ renderRequester, applyNameTone, trackActions, trashIcon });
})();
