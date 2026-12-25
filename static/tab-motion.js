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
  const moving = new Map();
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
  function slide(row, from, tab) {
    settle(row);
    const {block, position, to} = draw(row, tab);
    const animation = block.animate([
      {transform: `translate(${from.left - to.left}px, ${from.top - to.top}px)`, width: `${from.width}px`, height: `${from.height}px`},
      {transform: "none", width: `${to.width}px`, height: `${to.height}px`}], timing);
    moving.set(row, {animation, block, position, tab});
    animation.onfinish = () => settle(row);
  }
  /** The block between two tabs of one row while a finger holds the page. */
  function follow(from, to) {
    const row = from?.closest(ROWS);
    if (!row || row !== to?.closest(ROWS) || from === to || still() || !from.getClientRects().length || !to.getClientRects().length) return null;
    settle(row);
    const start = place(row, from), target = place(row, to), drawn = draw(row, from);
    const at = share => ({left: start.left + (target.left - start.left) * share, top: start.top + (target.top - start.top) * share,
      width: start.width + (target.width - start.width) * share, height: start.height + (target.height - start.height) * share});
    const put = box => Object.assign(drawn.block.style, {left: `${box.left}px`, top: `${box.top}px`, width: `${box.width}px`, height: `${box.height}px`});
    // Known from now on, so that a press on a tab can end it.
    moving.set(row, {animation: null, block: drawn.block, position: drawn.position, tab: from});
    let share = 0;
    const over = () => moving.get(row)?.block !== drawn.block;
    return {
      move(value) { if (!over()) { share = Math.max(0, Math.min(1, value)); put(at(share)); } },
      end(arrived, duration = 0) {
        if (over()) return;
        if (!duration) { settle(row); return; }
        const now = at(share), last = arrived ? target : start;
        put(last);
        const animation = drawn.block.animate([{transform: `translate(${now.left - last.left}px, ${now.top - last.top}px)`, width: `${now.width}px`, height: `${now.height}px`},
          {transform: "none", width: `${last.width}px`, height: `${last.height}px`}], {duration, easing: timing.easing});
        moving.set(row, {animation, block: drawn.block, position: drawn.position, tab: arrived ? to : from});
        animation.onfinish = () => { if (!over()) settle(row); };
      },
    };
  }
  /** A press or a swipe that opened another row of tabs: its tabs come in too. */
  function level(direction, known = null) {
    const shown = [...document.querySelectorAll(ROWS)].find(row => !row.closest("[data-subtab-picture]") && !row.matches(".work-rail") && !known?.has(row) && row.getClientRects().length);
    if (shown && !still()) for (const tab of shown.children) enter(tab, direction);
    return shown;
  }
  const visibleRows = () => new Set([...document.querySelectorAll(ROWS)].filter(row => row.getClientRects().length));
  /** Content that comes in from the side of the chosen tab. */
  function enter(node, direction) {
    return node.animate([{transform: `translateX(${direction * 24}px)`, opacity: 0}, {transform: "none", opacity: 1}], timing);
  }
  function contentOf(row, tab) {
    const nodes = row.dataset.tabContent ? document.querySelectorAll(row.dataset.tabContent) : [document.getElementById(tab.getAttribute("aria-controls"))];
    return [...nodes].find(node => node?.getClientRects().length);
  }
  /** Call before a choice takes effect. `pressed` is the row, or its Back, whose content follows. */
  function remember(pressed = null) {
    if (still()) { before = null; return; }
    const first = !before;
    before = {pressed, rows: new Map()};
    for (const row of document.querySelectorAll(ROWS)) {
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
  window.BilikaraTabMotion = {remember, enter, follow, level, visibleRows};
})();
