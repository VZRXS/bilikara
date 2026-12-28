// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(() => {
  let categories = [];
  let tags = [];
  let fullFields = new Set();
  const tagKey = tag => tag.normalize("NFKC").trim().toLowerCase();
  // Discover's category covers follow the catalog order (pic/cat_1.jpg, ...).
  const coverUrl = index => `/pic/cat_${index + 1}.jpg`;
  const scopeKind = value => {
    const text = String(value || "");
    if (text.startsWith("category:")) return "category";
    if (text.startsWith("tag:")) return "tag";
    return "pool";
  };
  const VIEWS = [["pool", "gatcha.scopePool"], ["category", "gatcha.scopeCategory"], ["tag", "gatcha.scopeTag"]];
  const pickers = new WeakMap();

  async function load(fetchAsset) {
    const response = await fetchAsset("/catalog-categories.json");
    if (!response.ok) throw new Error("catalog-categories.json");
    const definitions = await response.json();
    categories = definitions.categories;
    tags = definitions.gatcha_tags;
    fullFields = new Set(definitions.full_field_tags.map(tagKey));
  }

  function dialogOf(select) {
    return select.closest('[role="dialog"]');
  }

  function updatePoolVisibility(select, scope) {
    const dialog = dialogOf(select);
    const picker = pickers.get(select);
    // The personal pool belongs to the "My pool" view. Browsing categories or
    // tags hides it even before another scope is chosen.
    const view = picker && typeof scope === "string" ? picker.view : "pool";
    for (const section of dialog.querySelectorAll("[data-gatcha-personal-pool]")) {
      section.hidden = Boolean(scope && scope !== "pool") || view !== "pool";
    }
  }

  function resetCatalogScope(select) {
    if (!select?.value || select.value === "pool") {
      // The caller resets the personal pool next; show it rather than leaving
      // the user on a category or tag view where the reset is invisible.
      const picker = select && pickers.get(select);
      if (picker && picker.view !== "pool") {
        picker.view = "pool";
        sync(select);
      }
      return false;
    }
    select.value = "pool";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  }

  function choose(select, value) {
    if (select.disabled || ![...select.options].some(option => option.value === value)) return;
    if (select.value !== value) {
      select.value = value;
      select.dispatchEvent(new Event("change", { bubbles: true }));
    } else {
      sync(select);
    }
  }

  function svgCheck() {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("focusable", "false");
    const path = document.createElementNS(ns, "path");
    path.setAttribute("d", "m5 12.5 4.5 4.5L19 7.5");
    svg.append(path);
    return svg;
  }

  // Built once per dialog. Later renders update state and labels in place, so
  // focus, cover images and scroll positions survive snapshots and saves.
  function ensurePicker(select) {
    let picker = pickers.get(select);
    if (picker) return picker;
    const dialog = dialogOf(select);
    const tabs = dialog?.querySelector("[data-gatcha-scope-tabs]");
    const panel = dialog?.querySelector("[data-gatcha-scope-panel]");
    const summary = dialog?.querySelector("[data-gatcha-scope-summary]");
    if (!tabs || !panel || !summary) return null;
    const idBase = select.id || "gatcha-pool-scope";
    picker = { tabs, panel, summary, view: "pool", lastValue: undefined, buttons: new Map(), tabButtons: new Map(), translate: key => key };

    for (const [view] of VIEWS) {
      const button = document.createElement("button");
      button.type = "button";
      button.id = `${idBase}-tab-${view}`;
      button.setAttribute("role", "tab");
      if (view !== "pool") button.setAttribute("aria-controls", `${idBase}-panel`);
      button.dataset.scopeView = view;
      picker.tabButtons.set(view, button);
      tabs.append(button);
    }
    panel.id = `${idBase}-panel`;
    panel.setAttribute("role", "tabpanel");

    const grid = document.createElement("div");
    grid.className = "gatcha-scope-grid";
    categories.forEach((category, index) => {
      if (!category.gatcha) return;
      const value = `category:${category.key}`;
      const button = document.createElement("button");
      button.type = "button";
      button.className = "category-browser-card gatcha-scope-card";
      button.dataset.scopeValue = value;
      const media = document.createElement("span");
      media.className = "category-browser-card-media";
      const image = document.createElement("img");
      image.src = coverUrl(index);
      image.alt = "";
      image.loading = "lazy";
      image.decoding = "async";
      media.append(image);
      const name = document.createElement("span");
      name.className = "category-browser-card-name";
      const check = document.createElement("span");
      check.className = "gatcha-scope-check";
      check.append(svgCheck());
      button.append(media, name, check);
      picker.buttons.set(value, { button, name, label: () => picker.translate(`search.category.${category.key}`), count: category.count });
      grid.append(button);
    });

    const tagList = document.createElement("div");
    tagList.className = "gatcha-scope-tags";
    for (const entry of tags) {
      const value = `tag:${entry.tag}`;
      const button = document.createElement("button");
      button.type = "button";
      button.className = "gatcha-scope-tag";
      button.dataset.scopeValue = value;
      const name = document.createElement("span");
      name.className = "gatcha-scope-tag-name";
      name.textContent = entry.tag;
      const count = document.createElement("span");
      count.className = "gatcha-scope-tag-count";
      count.textContent = String(entry.count ?? "");
      button.append(name, count);
      picker.buttons.set(value, { button, name: null, label: () => entry.tag, count: entry.count });
      tagList.append(button);
    }
    window.BilikaraSubTabSwipe?.dialog(dialog, {row: "[data-gatcha-scope-tabs]",
      moves: "[data-gatcha-scope-panel], [data-gatcha-personal-pool], [data-gatcha-scope-summary]"});
    panel.append(grid, tagList);
    picker.grid = grid;
    picker.tagList = tagList;

    tabs.addEventListener("click", event => {
      const button = event.target.closest("[data-scope-view]");
      if (!button || button.disabled) return;
      selectView(select, button.dataset.scopeView);
    });
    tabs.addEventListener("keydown", event => {
      const order = VIEWS.map(([view]) => view);
      const index = order.indexOf(event.target.closest("[data-scope-view]")?.dataset.scopeView);
      if (index < 0) return;
      const next = { ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: order.length - 1 }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      const view = order[(next + order.length) % order.length];
      selectView(select, view);
      picker.tabButtons.get(view)?.focus();
    });
    panel.addEventListener("click", event => {
      const button = event.target.closest("[data-scope-value]");
      if (button && !button.disabled) choose(select, button.dataset.scopeValue);
    });
    select.addEventListener("change", () => {
      picker.view = scopeKind(select.value);
      picker.lastValue = select.value;
      sync(select);
    });
    pickers.set(select, picker);
    return picker;
  }

  function selectView(select, view) {
    const picker = pickers.get(select);
    if (!picker) return;
    if (view === "pool") {
      picker.view = "pool";
      choose(select, "pool");
      return;
    }
    picker.view = view;
    sync(select);
  }

  function renderSummary(picker, value) {
    const { summary, translate } = picker;
    const entry = picker.buttons.get(value);
    const name = scopeKind(value) === "pool" ? translate("gatcha.scopePool") : entry?.label() || value;
    const count = Number(entry?.count);
    const template = scopeKind(value) !== "pool" && Number.isFinite(count) && count > 0
      ? translate("gatcha.scopeSummaryCount", { count })
      : translate("gatcha.scopeSummary");
    const [before, after = ""] = template.split("{name}");
    const strong = document.createElement("strong");
    strong.textContent = name;
    summary.replaceChildren(before, strong, after);
  }

  // Choosing a shorter list keeps the dialog's frame, so its tabs, summary and
  // actions stay where they were pressed. The list takes the difference and
  // still gives way when the window gets smaller; each opening starts afresh.
  function holdFrame(picker, change) {
    const card = picker.tabs.parentElement, body = card.querySelector(".pool-config-body"), frame = card.offsetHeight;
    releaseFrame(picker);
    change();
    const list = picker.panel.hidden ? body : picker.panel, missing = frame - card.offsetHeight;
    if (!frame || !list || missing <= 0) return;
    const height = `${list.offsetHeight + missing}px`;
    // A phone held sideways lays the card out as a grid, whose rows know no basis.
    if (getComputedStyle(card).display === "grid") Object.assign(list.style, {height, maxHeight: "100%"});
    else list.style.flexBasis = height;
  }
  function releaseFrame(picker) {
    for (const list of [picker.panel, picker.tabs.parentElement.querySelector(".pool-config-body")]) {
      if (list) Object.assign(list.style, {flexBasis: "", height: "", maxHeight: ""});
    }
  }

  function sync(select) {
    const picker = pickers.get(select);
    if (!picker) return;
    const value = select.value || "pool";
    const disabled = select.disabled;
    for (const [view, button] of picker.tabButtons) {
      const active = picker.view === view;
      button.setAttribute("aria-selected", String(active));
      button.tabIndex = active ? 0 : -1;
      button.disabled = disabled;
    }
    const viewChanged = picker.shownView !== picker.view, changed = viewChanged || picker.shownValue !== value;
    picker.shownView = picker.view;
    picker.shownValue = value;
    const show = () => {
      picker.panel.hidden = picker.view === "pool";
      picker.grid.hidden = picker.view !== "category";
      picker.tagList.hidden = picker.view !== "tag";
      updatePoolVisibility(select, value);
      // A long name takes a second line, which is part of the frame.
      renderSummary(picker, value);
    };
    if (changed) holdFrame(picker, show); else show();
    picker.panel.setAttribute("aria-labelledby", picker.tabButtons.get(picker.view)?.id || "");
    for (const [key, { button }] of picker.buttons) {
      button.setAttribute("aria-pressed", String(key === value));
      button.disabled = disabled;
    }
    // A newly shown list starts at its top, or at the chosen item it contains.
    if (viewChanged && !picker.panel.hidden) {
      picker.panel.scrollTop = 0;
      const chosen = scopeKind(value) === picker.view ? picker.buttons.get(value)?.button : null;
      chosen?.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }

  function renderScope(select, value, disabled, translate) {
    if (!select) return;
    const supported = typeof value === "string";
    const picker = supported && categories.length ? ensurePicker(select) : pickers.get(select);
    // An older or source-mode Host only supports its existing local pool.
    for (const part of picker ? [picker.tabs, picker.summary] : []) part.hidden = !supported;
    if (picker && !supported) picker.panel.hidden = true;
    if (!supported) {
      if (picker) picker.lastValue = undefined;
      updatePoolVisibility(select, value);
      select.replaceChildren();
      select.disabled = true;
      return;
    }
    const option = (label, key) => new Option(label, key);
    const group = (label, options) => {
      const element = document.createElement("optgroup");
      element.label = translate(label);
      element.append(...options);
      return element;
    };
    select.replaceChildren(option(translate("gatcha.scopePool"), "pool"),
      group("gatcha.scopeCategory", categories.filter(c => c.gatcha)
        .map(c => option(translate(`search.category.${c.key}`), `category:${c.key}`))),
      group("gatcha.scopeTag", tags.map(t => option(t.tag, `tag:${t.tag}`))));
    select.value = value || "pool";
    select.disabled = disabled || !categories.length;
    if (!picker) {
      updatePoolVisibility(select, value);
      return;
    }
    picker.translate = translate;
    picker.tabs.setAttribute("aria-label", translate("gatcha.scope"));
    for (const [view, key] of VIEWS) picker.tabButtons.get(view).textContent = translate(key);
    for (const { name, label } of picker.buttons.values()) if (name) name.textContent = label();
    // A newly loaded or externally changed scope opens its own view; an
    // unchanged re-render keeps the view the user is browsing.
    if (picker.lastValue !== select.value) {
      picker.view = scopeKind(select.value);
      picker.lastValue = select.value;
    }
    sync(select);
  }

  // Opening the dialog starts from the saved scope's own view.
  function resetScopeView(select) {
    const picker = select && pickers.get(select);
    if (!picker) return;
    picker.lastValue = undefined;
    releaseFrame(picker);
  }

  // Discover's compact category strip is rebuilt on every render, which
  // restarts it at the first cover. Entering or switching a category brings
  // the selected cover, with a fully readable neighbour when both fit, into
  // view once; any other render restores the reader's own position. Only the
  // strip scrolls horizontally, so paging and swipes keep their owners.
  const strips = new WeakMap();
  // The strip's own scrolling is tracked apart from the reader's: a reveal
  // ends when it reaches its target, after a short idle period or when the
  // reader touches the strip; every ending records where the strip actually
  // stopped. scrollend is not used: engines differ, and the instant writes of
  // a rebuild can deliver one just after a reveal starts.
  function stripMemory(tabs) {
    let memory = strips.get(tabs);
    if (memory) return memory;
    memory = {key: null, left: 0, seen: 0, pending: false, motion: null, hold: null};
    memory.finish = () => {
      const motion = memory.motion;
      if (!motion) return;
      clearTimeout(motion.idle);
      clearTimeout(motion.cap);
      memory.motion = null;
      memory.left = tabs.scrollLeft;
    };
    strips.set(tabs, memory);
    tabs.addEventListener("scroll", () => {
      const previous = memory.seen;
      memory.seen = tabs.scrollLeft;
      if (memory.pending) return;
      const motion = memory.motion;
      if (!motion) {
        memory.left = tabs.scrollLeft;
        return;
      }
      // The reveal only approaches its target; arriving ends it, and moving
      // away from it means someone else moved the strip.
      if (Math.abs(tabs.scrollLeft - motion.target) <= 1) {
        memory.finish();
        return;
      }
      if (Math.abs(motion.target - tabs.scrollLeft) > Math.abs(motion.target - previous) + 1) {
        const here = tabs.scrollLeft;
        memory.finish();
        tabs.scrollTo({left: here, behavior: "auto"});
        return;
      }
      clearTimeout(motion.idle);
      motion.idle = setTimeout(memory.finish, 160);
    }, {passive: true});
    // Direct input hands the strip to the reader at once: the reveal's own
    // smooth scroll is cancelled where it is, and the reader's scroll applies.
    const takeOver = () => {
      if (!memory.motion) return;
      const here = tabs.scrollLeft;
      memory.finish();
      tabs.scrollTo({left: here, behavior: "auto"});
    };
    for (const type of ["wheel", "pointerdown", "touchstart", "keydown"]) {
      tabs.addEventListener(type, takeOver, {passive: true});
    }
    // A strip that is hidden while it is filled is placed once it has width.
    if (typeof ResizeObserver === "function") {
      new ResizeObserver(() => { if (memory.pending && memory.key) placeStrip(tabs, memory, false); }).observe(tabs);
    }
    return memory;
  }
  function placeStrip(tabs, memory, smooth) {
    const active = tabs.querySelector(".category-browser-tab.active");
    if (!active || !tabs.clientWidth) {
      memory.pending = true;
      return;
    }
    memory.pending = false;
    const box = tabs.getBoundingClientRect();
    const span = node => {
      const rect = node.getBoundingClientRect();
      const start = rect.left - box.left - tabs.clientLeft + tabs.scrollLeft;
      return [start, start + rect.width];
    };
    let [from, to] = span(active);
    const next = active.nextElementSibling, previous = active.previousElementSibling;
    const neighbour = next?.matches(".category-browser-tab") ? next
      : previous?.matches(".category-browser-tab") ? previous : null;
    if (neighbour) {
      const [start, end] = span(neighbour);
      if (Math.max(to, end) - Math.min(from, start) <= tabs.clientWidth) {
        from = Math.min(from, start);
        to = Math.max(to, end);
      }
    }
    const max = Math.max(0, tabs.scrollWidth - tabs.clientWidth);
    const left = Math.max(0, Math.min(max, Math.round(from - (tabs.clientWidth - (to - from)) / 2)));
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    memory.finish();
    memory.left = left;
    memory.seen = tabs.scrollLeft;
    if (smooth && !reduce && Math.abs(tabs.scrollLeft - left) > 1) {
      memory.motion = {target: left, idle: 0, cap: setTimeout(memory.finish, 1500)};
      tabs.scrollTo({left, behavior: "smooth"});
    } else {
      tabs.scrollTo({left, behavior: "auto"});
      memory.seen = tabs.scrollLeft;
    }
  }
  // Called just before a render empties the strip: a position that changed
  // since the strip last reported one was moved by someone else, so a reveal
  // in progress gives way and keeps that actual stop.
  function holdStrip(tabs) {
    const memory = tabs && strips.get(tabs);
    if (!memory) return;
    if (memory.motion && Math.abs(tabs.scrollLeft - memory.seen) > 1) memory.finish();
    memory.hold = tabs.scrollLeft;
  }
  function revealStrip(tabs, key) {
    if (!tabs) return;
    const memory = stripMemory(tabs);
    const hold = memory.hold;
    memory.hold = null;
    if (!key) {
      memory.finish();
      memory.key = null;
      memory.pending = false;
      return;
    }
    if (key !== memory.key) {
      const switching = memory.key !== null;
      memory.key = key;
      if (hold !== null) tabs.scrollLeft = hold;
      placeStrip(tabs, memory, switching);
    } else if (memory.pending) {
      placeStrip(tabs, memory, false);
    } else if (memory.motion) {
      // Still moving toward the selected cover: continue from where it was,
      // never jumping to the target.
      tabs.scrollLeft = hold ?? memory.seen;
      memory.seen = tabs.scrollLeft;
      tabs.scrollTo({left: memory.motion.target, behavior: "smooth"});
    } else {
      // The position just before the rebuild is the reader's own; the
      // recorded one only covers renders that did not hold the strip.
      if (hold !== null) memory.left = hold;
      if (Math.abs(tabs.scrollLeft - memory.left) > 1) tabs.scrollLeft = memory.left;
    }
  }

  // The pool dialog shows each source's share on its own end of the slider,
  // above that source's column, and counts the selected sources in each
  // column head. The slider's value and meaning are unchanged; the counts
  // are selection ranges, not playable tracks.
  function syncPoolBalance(root, t) {
    const slider = root?.querySelector("#gatcha-pool-weight-slider");
    if (!slider) return;
    const uid = Math.max(0, Math.min(100, Number(slider.value || 50)));
    const favlist = 100 - uid;
    const sides = {
      uid: t("gatcha.poolWeightUid", {value: uid}),
      favlist: t("gatcha.poolWeightFavlist", {value: favlist}),
    };
    for (const side of root.querySelectorAll("[data-pool-weight-side]")) {
      const text = side.querySelector("[data-pool-weight-text]");
      if (text) text.textContent = sides[side.dataset.poolWeightSide] || "";
    }
    slider.setAttribute("aria-valuetext", t("gatcha.poolWeightValue", {uid, favlist}));
    for (const [kind, list] of [["uid", "#gatcha-pool-uid-options"], ["favlist", "#gatcha-pool-favlist-options"]]) {
      const count = root.querySelector(`[data-pool-count="${kind}"]`);
      if (!count) continue;
      const inputs = [...root.querySelectorAll(`${list} input[type="checkbox"]`)];
      count.hidden = !inputs.length;
      // The word stays for assistive technology when very narrow heads show
      // only the numbers.
      const word = document.createElement("span");
      word.className = "pool-config-count-label";
      word.textContent = t("gatcha.poolSelected");
      count.replaceChildren(...(inputs.length
        ? [word, ` ${inputs.filter(input => input.checked).length} / ${inputs.length}`] : []));
    }
    syncPoolSides(root, t);
  }

  // On a phone two tabs under the slider choose which source list shows, so
  // favorites do not start below every followed uploader. Wider dialogs show
  // both lists and hide this switch.
  function syncPoolSides(root, t) {
    const body = root.querySelector(".pool-config-body");
    if (!body) return;
    let tabs = body.querySelector(".pool-config-sides");
    const show = kind => {
      body.dataset.poolSide = kind;
      for (const tab of tabs.children) {
        const active = tab.dataset.poolSide === kind;
        tab.setAttribute("aria-selected", String(active));
        tab.tabIndex = active ? 0 : -1;
      }
    };
    if (!tabs) {
      tabs = document.createElement("div");
      tabs.className = "gatcha-scope-tabs pool-config-sides";
      tabs.dataset.gatchaPersonalPool = "";
      tabs.hidden = body.firstElementChild.hidden;
      tabs.setAttribute("role", "tablist");
      for (const kind of ["uid", "favlist"]) {
        const tab = document.createElement("button"), list = body.querySelector(`#gatcha-pool-${kind}-options`);
        tab.type = "button";
        tab.dataset.poolSide = kind;
        tab.setAttribute("role", "tab");
        tab.setAttribute("aria-controls", list.id);
        tab.addEventListener("click", () => show(kind));
        list.closest("section").dataset.poolKind = kind;
        tabs.append(tab);
      }
      tabs.addEventListener("keydown", event => {
        if (!["ArrowLeft", "ArrowRight"].includes(event.key)) return;
        event.preventDefault();
        show(body.dataset.poolSide === "uid" ? "favlist" : "uid");
        tabs.querySelector('[aria-selected="true"]').focus();
      });
      body.firstElementChild.after(tabs);
      // A dialog that turns narrow shows the list the keyboard is in.
      body.addEventListener("focusin", event => {
        const kind = event.target.closest("[data-pool-kind]")?.dataset.poolKind;
        if (kind && kind !== body.dataset.poolSide) show(kind);
      });
      show("uid");
    }
    tabs.setAttribute("aria-label", t("gatcha.poolSourceListLabel"));
    tabs.children[0].textContent = "UID";
    tabs.children[1].textContent = t("sources.favorites");
  }

  window.BilikaraCatalogCategories = {
    revealStrip, holdStrip, syncPoolBalance,
    browseError(status, payload, translate, localize) {
      // Public Remote wraps Host errors in HTTP 502 but preserves the code.
      const hostLimit = payload.code === "catalog_category_limit";
      if (hostLimit || status === 400 || ["catalog_parameters", "catalog_invalid_request",
        "invalid_request", "invalid_internet_remote_request"].includes(payload.code)) {
        const key = hostLimit ? "search.categoryHostLimit" : "search.categoryUnsupported";
        return Object.assign(new Error(translate(key)), { categoryErrorKey: key });
      }
      return new Error(localize(payload.error) || translate("error.sharedSearchFailed"));
    },
    shrinkMessage(song, t) {
      switch (song.catalog_reason) {
        case "shrink_rejected": return t("gatcha.shrink_rejected");
        case "shrink_accepted_after_confirm": return t("gatcha.shrink_accepted_after_confirm");
        default: return null;
      }
    },
    load, renderScope, resetScopeView, updatePoolVisibility, resetCatalogScope, get categories() { return categories; },
    usesFullField: tag => fullFields.has(tagKey(tag)),
  };
})();
