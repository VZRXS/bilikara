// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The selected block of a row of tabs slides to the tab somebody chose, and the
   content follows from the same side. All of it exists only while it moves: at
   rest a selected tab paints its own background, as its style says. The module
   chooses nothing; it compares the rows before and after an input. */
(() => {
  "use strict";
  const ROWS = '.work-rail, [role="tablist"], .android-page-tabs, .rating-tabs, #play-stats .seg';
  // Phones show one level of tabs at a time: a tab may open a row below it, and Back returns.
  const BACK = '.request-mode-back, .remote-request-secondary-back';
  const timing = {duration: 240, easing: "cubic-bezier(.2, 0, 0, 1)"};
  const moving = new Map(), arriving = new Set();
  let before = null;
  const still = () => document.hidden || ["(prefers-reduced-motion: reduce)", "(forced-colors: active)"].some(query => window.matchMedia?.(query).matches);
  const chosen = row => [...row.querySelectorAll("button")].find(tab =>
    ["aria-selected", "aria-pressed"].some(name => tab.getAttribute(name) === "true") || tab.classList.contains("active"));
  // Measured inside the row, so that a row that scrolls or moves takes the block along.
  function place(row, node) {
    const outer = row.getBoundingClientRect(), box = node.getBoundingClientRect();
    return {left: box.left - outer.left - row.clientLeft + row.scrollLeft, top: box.top - outer.top - row.clientTop + row.scrollTop,
      width: box.width, height: box.height};
  }
  function settle(row) {
    const active = moving.get(row);
    if (!active) return;
    moving.delete(row);
    if (active.animation) { active.animation.onfinish = null; active.animation.cancel(); }
    row.dataset.tabMotion = "still";
    active.block.remove();
    active.tints?.forEach(tint => tint.clear());
    row.style.position = active.position;
    // The tab takes its background back at once, not through its own transition.
    void getComputedStyle(active.tab).backgroundColor;
    delete row.dataset.tabMotion;
  }
  // The block in the look of the selected tab, which paints no background from now on.
  function draw(row, tab) {
    row.dataset.tabMotion = "still";
    const look = getComputedStyle(tab), block = document.createElement("span"), position = row.style.position;
    block.className = "tab-motion-block";
    block.setAttribute("aria-hidden", "true");
    for (const name of ["backgroundColor", "backgroundClip", "borderRadius", "borderStyle", "borderWidth", "borderColor", "boxShadow"]) block.style[name] = look[name];
    if (getComputedStyle(row).position === "static") row.style.position = "relative";
    const to = place(row, tab);
    Object.assign(block.style, {left: `${to.left}px`, top: `${to.top}px`, width: `${to.width}px`, height: `${to.height}px`});
    row.append(block);
    row.dataset.tabMotion = "sliding";
    return {block, position, to};
  }
  function slide(row, from, tab, duration = timing.duration) {
    settle(row);
    const {block, position, to} = draw(row, tab);
    const animation = block.animate([
      {transform: `translate(${from.left - to.left}px, ${from.top - to.top}px)`, width: `${from.width}px`, height: `${from.height}px`},
      {transform: "none", width: `${to.width}px`, height: `${to.height}px`}], {...timing, duration});
    moving.set(row, {animation, block, position, tab});
    animation.onfinish = () => settle(row);
  }
  // The text of a tab between two colors, for as long as something holds it there.
  function tint(tab, colors) {
    const parts = colors.map(color => /^rgba?\(/.test(color) && color.match(/[\d.]+/g).map(Number));
    const mix = share => `rgba(${[0, 1, 2, 3].map(index => { const [one, other] = parts.map(part => part[index] ?? 1); return +(one + (other - one) * share).toFixed(3); }).join(", ")})`;
    const known = parts.every(Boolean) && colors[0] !== colors[1];
    let now = colors[0], running = null;
    return {
      now: () => now,
      move(share) { if (known) tab.style.color = now = mix(share); },
      end(arrived, duration) { if (!known) return; tab.style.color = ""; running = tab.animate([{color: now}, {color: colors[arrived ? 1 : 0]}], {duration, easing: timing.easing}); },
      clear() { running?.cancel(); if (known) tab.style.color = ""; },
    };
  }
  /** The block between two tabs of one row while a finger holds the page. */
  function follow(from, to) {
    const row = from?.closest(ROWS);
    if (!row || row !== to?.closest(ROWS) || from === to || still() || !from.getClientRects().length || !to.getClientRects().length) return null;
    settle(row);
    const start = place(row, from), target = place(row, to), drawn = draw(row, from);
    const [chosenColor, idleColor] = [from, to].map(tab => getComputedStyle(tab).color);
    const tints = [tint(from, [chosenColor, idleColor]), tint(to, [idleColor, chosenColor])];
    row.dataset.tabMotion = "held";
    const at = share => ({left: start.left + (target.left - start.left) * share, top: start.top + (target.top - start.top) * share,
      width: start.width + (target.width - start.width) * share, height: start.height + (target.height - start.height) * share});
    const put = box => Object.assign(drawn.block.style, {left: `${box.left}px`, top: `${box.top}px`, width: `${box.width}px`, height: `${box.height}px`});
    // Known from now on, so that a press on a tab can end it.
    moving.set(row, {animation: null, block: drawn.block, position: drawn.position, tab: from, tints});
    let share = 0;
    const over = () => moving.get(row)?.block !== drawn.block;
    return {
      now: () => ({box: at(share), colors: tints.map(one => one.now())}),
      move(value) { if (!over()) { share = Math.max(0, Math.min(1, value)); put(at(share)); tints.forEach(one => one.move(share)); } },
      /** True when the chosen tab opened another row in the place of this one. */
      end(arrived, duration = 0) {
        if (over()) return false;
        if (!duration || !row.getClientRects().length) { settle(row); return arrived; }
        const now = at(share), last = arrived ? target : start;
        put(last);
        tints.forEach(one => one.end(arrived, duration));
        const animation = drawn.block.animate([{transform: `translate(${now.left - last.left}px, ${now.top - last.top}px)`, width: `${now.width}px`, height: `${now.height}px`},
          {transform: "none", width: `${last.width}px`, height: `${last.height}px`}], {duration, easing: timing.easing});
        moving.set(row, {animation, block: drawn.block, position: drawn.position, tab: arrived ? to : from, tints});
        animation.onfinish = () => { if (!over()) settle(row); };
        return false;
      },
    };
  }
  /** Between two levels while a finger holds the page. Phones show one row at a
      time: `leave` gives way to `twin`, a picture of the row that comes, and the
      block in it moves on from the tab that stood for the level left behind. */
  function cross({leave, twin, tabs: [from, to], direction, shown}) {
    if (still() || !leave.getClientRects().length) { twin.remove(); return null; }
    // Two rows with a Back of their own have it at one place: it stays.
    const kept = leave.querySelector(BACK) && twin.querySelector(BACK), motion = {easing: timing.easing};
    const parts = row => [...row.querySelectorAll("button, .tab-motion-block")].filter(part => !kept || !part.matches(BACK));
    if (kept) kept.style.visibility = "hidden";
    twin.style.background = "transparent";
    reveal(to.closest(ROWS), to);
    const block = follow(from, to), leaving = parts(leave), coming = parts(twin);
    const portion = (share, begin, end) => Math.max(0, Math.min(1, (share - begin) / (end - begin)));
    const look = (opacity, side) => ({opacity: String(opacity), transform: `translateX(${side * 24 * (1 - opacity)}px)`});
    // One after the other: two rows of words on each other cannot be read.
    const looks = share => [look(1 - portion(share, 0, .28), -direction), look(portion(share, .22, .6), direction)];
    const put = share => [leaving, coming].forEach((nodes, index) => nodes.forEach(node => Object.assign(node.style, looks(share)[index])));
    const rest = {opacity: "1", transform: "none"};
    let share = 0, ended = false, running = [];
    function clear() {
      ended = true;
      running.forEach(animation => animation.cancel());
      block?.end(false);
      twin.remove();
      leaving.forEach(node => { node.style.opacity = node.style.transform = ""; });
    }
    put(0);
    return {
      move(value) { if (!ended) { share = Math.max(0, Math.min(1, value)); put(share); block?.move(share); } },
      /** Before the choice takes effect: the real row carries on from here. */
      release() {
        if (ended) return null;
        const state = {look: looks(share)[1], old: [...to.closest(ROWS).querySelectorAll("button")].indexOf(from), ...block?.now()};
        clear();
        return state;
      },
      arrive(state, duration) {
        const row = shown(), tab = [row, ...row.querySelectorAll(ROWS)].map(node => node.matches(ROWS) && chosen(node)).find(Boolean);
        if (!state || !tab?.getClientRects().length) return;
        row.getAnimations?.().forEach(animation => animation.cancel());
        const tabs = tab.closest(ROWS), old = tabs.querySelectorAll("button")[state.old];
        const animate = (part, frames) => part.animate(frames, {duration, ...motion});
        if (state.box) {
          slide(tabs, {...state.box, left: state.box.left + direction * 24 * (1 - state.look.opacity)}, tab, duration);
          [old, tab].forEach((part, index) => part && animate(part, [{color: state.colors[index]}, {color: getComputedStyle(part).color}]));
        }
        for (const part of parts(row)) animate(part, part.matches("button") ? [state.look, rest] : [{opacity: state.look.opacity}, {opacity: "1"}]);
      },
      end(arrived, duration = 0) {
        if (ended) return;
        if (!duration || arrived) { clear(); return; }
        const [there, here] = looks(share), hidden = looks(0)[1];
        block?.end(false, duration);
        running = [...leaving.map(node => node.animate([there, rest], {duration, ...motion})), ...coming.map(node => node.animate([here, hidden], {duration, ...motion}))];
        put(0);
        running[0].onfinish = () => { if (!ended) clear(); };
      },
    };
  }
  /** Scrolls a row until `tab` is in it. Measured in the layout: a tab that is on
      its way in stands elsewhere, and a row that followed it there would stay. */
  function reveal(row, tab) {
    const style = getComputedStyle(row), start = tab.offsetLeft - (tab.offsetParent === row ? 0 : row.offsetLeft + row.clientLeft) - row.scrollLeft;
    const before = parseFloat(style.paddingLeft) - start, beyond = start + tab.offsetWidth - row.clientWidth + parseFloat(style.paddingRight);
    // Whole pixels are all that the layout tells.
    if (beyond > 1) row.scrollLeft += beyond;
    else if (before > 1) row.scrollLeft -= before;
  }
  /** A press or a swipe that opened another row of tabs: its tabs come in too. */
  function level(direction, known = null) {
    const shown = [...document.querySelectorAll(ROWS)].find(row => !row.closest("[data-subtab-picture]") && !row.matches(".work-rail") && !known?.has(row) && row.getClientRects().length);
    if (shown && !still()) for (const tab of shown.children) arriving.add(enter(tab, direction));
    return shown;
  }
  const visibleRows = () => new Set([...document.querySelectorAll(ROWS)].filter(row => row.getClientRects().length));
  /** Content that comes in from the side of the chosen tab. */
  function enter(node, direction, travel = 24) {
    return node.animate([{transform: `translateX(${direction * travel}px)`, opacity: 0}, {transform: "none", opacity: 1}], timing);
  }
  function contentOf(row, tab) {
    const nodes = row.dataset.tabContent ? document.querySelectorAll(row.dataset.tabContent) : [document.getElementById(tab.getAttribute("aria-controls"))];
    return [...nodes].find(node => node?.getClientRects().length);
  }
  /** Call before a choice takes effect. `pressed` is the row, or its Back, whose content follows. */
  function remember(pressed = null) {
    // Whatever follows measures the tabs where they belong.
    arriving.forEach(animation => animation.cancel());
    arriving.clear();
    if (still()) { before = null; return; }
    const first = !before;
    before = {pressed, rows: new Map()};
    for (const row of document.querySelectorAll(ROWS)) {
      if (row.closest("[data-subtab-picture]")) continue;
      const tab = chosen(row);
      if (tab?.getClientRects().length) before.rows.set(row, {tab, box: place(row, moving.get(row)?.block || tab)});
    }
    // Handlers and their microtasks are done, and nothing has been painted yet.
    if (first) requestAnimationFrame(() => { const known = before; before = null; if (known) compare(known); });
  }
  function compare({pressed, rows}) {
    const way = pressed && !pressed.getClientRects().length ? pressed.matches(BACK) ? -1 : 1 : 0;
    if (way) {
      const shown = level(way, rows);
      if (shown) window.BilikaraSubTabSwipe?.enter(shown, way);
      return;
    }
    for (const [row, old] of rows) {
      const tab = row.isConnected && chosen(row);
      if (!tab || tab === old.tab || !tab.getClientRects().length || !row.contains(old.tab)) continue;
      const tabs = [...row.querySelectorAll("button")], direction = tabs.indexOf(tab) > tabs.indexOf(old.tab) ? 1 : -1;
      slide(row, old.box, tab);
      // The desktop workspace moves its own content (host workspace transition).
      if (row !== pressed || row.classList.contains("work-rail")) continue;
      if (!window.BilikaraSubTabSwipe?.enter(row, direction)) { const content = contentOf(row, tab); if (content) enter(content, direction); }
    }
  }
  const input = event => {
    const row = event.target instanceof Element ? event.target.closest(`${ROWS}, ${BACK}`) : null;
    if (row || event.type === "click") remember(row);
  };
  document.addEventListener("click", input, true);
  document.addEventListener("keydown", input, true);
  window.BilikaraTabMotion = {remember, enter, follow, cross, level, reveal, visibleRows};
})();
