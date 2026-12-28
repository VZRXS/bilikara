// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* One resolver for genuine sub-tabs inside ONE selected primary section.
   This module has no primary-navigation or media APIs. */
(() => {
  "use strict";
  function flatten(tree, ancestors = []) {
    return (tree || []).flatMap(node => {
      if (!node || node.hidden || node.disabled || typeof node.id !== "string" || !node.id) return [];
      const path = [...ancestors, node.id];
      return Array.isArray(node.children) ? flatten(node.children, path) : [{key: path.join("."), path}];
    });
  }
  function neighbor(tree, current, direction) {
    const leaves = flatten(tree), index = leaves.findIndex(leaf => leaf.key === current);
    return index < 0 || ![-1, 1].includes(direction) ? null : leaves[index + direction] || null;
  }
  function descendant(tree, parent, remembered = "") {
    const leaves = flatten(tree).filter(leaf => leaf.key === parent || leaf.key.startsWith(`${parent}.`));
    return leaves.find(leaf => leaf.key === remembered) || leaves[0] || null;
  }
  // From a control the finger has to go further and straighter than any tap: the
  // systems still count 10 to 15px as one.
  function intent(dx, dy, locked = "", control = false) {
    if (locked) return locked;
    if (Math.abs(dy) >= 10 && Math.abs(dy) > 1.15 * Math.abs(dx)) return "y";
    if (Math.abs(dx) >= (control ? 18 : 12) && Math.abs(dx) >= (control ? 2 : 1.5) * Math.abs(dy)) return "x";
    return "";
  }
  function completed(dx, width, elapsed, locked, control = false) {
    return locked === "x" && (Math.abs(dx) >= Math.max(64, Math.min(96, width * .22))
      || (Math.abs(dx) >= (control ? 48 : 32) && Math.abs(dx) / Math.max(1, elapsed) >= .55));
  }
  // A tap belongs to these, a swipe across them to the page.
  const controls = 'button,input,textarea,select,label,a,[role="button"]';
  const fields = 'input,textarea,select';
  const owners = 'input[type="range"],input[type="checkbox"],input[type="radio"],summary,audio,video,[role="tab"],[role="tablist"],'
    + '[contenteditable="true"],[draggable="true"],[role="slider"],[role="combobox"],[role="textbox"],'
    + '[hidden],[inert],.result-pager,.source-frame-footer,'
    + '.android-host-dock,.work-rail,[data-subtab-swipe-owner]';
  function owned(target, root) {
    if (!(target instanceof Element) || target.closest(owners)) return true;
    for (let node = target; node && node !== root; node = node.parentElement) {
      const style = getComputedStyle(node);
      if (node.scrollWidth > node.clientWidth + 1 && /auto|scroll/.test(style.overflowX)) return true;
    }
    return false;
  }
  // What a person sees decides what a swipe does. With more than one page of cards,
  // or their outlines while they load, the whole page below the controls turns them
  // (result-pagination.js). Else there is nothing to turn: change the tab.
  function turnsPages(node) {
    return [...node.querySelectorAll('.result-page-viewport[data-turns-pages], .search-wait-card')].some(card => card.getClientRects().length > 0);
  }
  const bindings = new Set();
  // A picture of a page: what it shows, without what is hidden in it. It answers
  // nothing, asks nothing and is gone when the finger's motion has ended.
  function picture(node, shows = () => null) {
    const copy = (source, top = false) => {
      if (source.nodeType !== 1) return source.cloneNode(false);
      const shown = top || shows(source);
      // What cannot be seen is left out, and so is what would play or load.
      if (shown === false || !shown && (source.hidden || source.classList.contains('hidden')) || /^(VIDEO|AUDIO|IFRAME|SCRIPT)$/.test(source.tagName)) return document.createComment('');
      const twin = source.cloneNode(false);
      if (shown) { twin.hidden = false; twin.removeAttribute('aria-hidden'); }
      // Without a name: a radio button of the picture must not take the choice from its original.
      twin.removeAttribute('name');
      if (/^(INPUT|SELECT|TEXTAREA)$/.test(source.tagName)) { for (const child of source.childNodes) twin.append(child.cloneNode(true)); twin.value = source.value; }
      else for (const child of source.childNodes) twin.append(copy(child));
      return twin;
    };
    const twin = copy(node, true);
    twin.inert = true;
    twin.setAttribute('aria-hidden', 'true');
    twin.dataset.subtabPicture = '';
    return twin;
  }
  function lay(twin, parent, rect) {
    Object.assign(twin.style, {position: 'absolute', boxSizing: 'border-box', margin: '0', inset: 'auto', left: '0px', top: '0px',
      width: `${rect.width}px`, minHeight: `${rect.height}px`, transform: 'none', transition: 'none', animation: 'none', opacity: '1', pointerEvents: 'none', willChange: 'transform'});
    // Last in its parent: the page itself stays the first one that an id finds.
    parent.append(twin);
    const at = twin.getBoundingClientRect();
    twin.style.left = `${rect.left - at.left}px`;
    twin.style.top = `${rect.top - at.top}px`;
    return twin;
  }
  let composingDocument = false;
  if (typeof document !== "undefined" && document.addEventListener) {
    document.addEventListener("compositionstart", () => { composingDocument = true; }, true);
    document.addEventListener("compositionend", () => { composingDocument = false; }, true);
    window.addEventListener("blur", () => { composingDocument = false; });
  }
  function blockedByOverlay(root) {
    return Boolean(document.fullscreenElement || document.querySelector('.is-tauri-fullscreen'))
      || document.hidden || composingDocument
      || [...document.querySelectorAll('dialog[open], [role="dialog"][aria-modal="true"]')].some(node =>
        !node.contains(root) && node.getClientRects().length && !node.closest('[hidden],[inert]') && getComputedStyle(node).visibility !== 'hidden');
  }
  function blocked(root) {
    return blockedByOverlay(root) || Boolean(document.querySelector('[data-source-editing="true"],.source-editor.is-editing'));
  }
  function bind(root, {scope, tree, current, commit, panel = () => root, content = panel, grip = panel, stage = () => null, fixedZones = () => [], travel, allowed = () => true}) {
    if (!root) return {cancel() {}, destroy() {}};
    let gesture = null, animation = null, animationSignature = '', ticket = 0, suppressUntil = 0, suppressTarget = null, landing = null, committing = false;
    const reduced = () => window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    const signature = () => JSON.stringify([scope(), current(), flatten(tree()).map(leaf => leaf.key)]);
    function stopAnimation() { animation?.cancel(); animation = null; }
    function clear(active) {
      if (!active) return;
      active.node.style.transform = active.transform;
      for (const side of Object.values(active.sides)) { side.twin?.remove(); side.tabs?.end(false); side.release?.(); }
      active.sides = {};
    }
    function cancel() {
      if (committing) return;
      ticket++;
      landing?.();
      clear(gesture);
      gesture = null; stopAnimation(); suppressUntil = 0; suppressTarget = null;
    }
    function valid() { return gesture && !blocked(root) && allowed() && gesture.signature === signature(); }
    // When the finger moved, not when a busy page came round to handling it.
    const time = event => event.timeStamp || performance.now();
    function start(x, y, target, id, event) {
      cancel();
      // Fixed chrome is an exclusion, never an alternate content origin.
      // Reject it before creating a candidate, preview or click guard.
      if (fixedZones().some(node => node?.contains(target)) || x < 24 || x > innerWidth - 24
        || blocked(root) || !allowed() || owned(target, root)) return;
      // Where somebody is typing, the finger moves the cursor.
      const control = target.closest(controls), field = target.closest(fields);
      if (field && field === document.activeElement) return;
      const leaves = flatten(tree()), key = current();
      if (leaves.length < 2 || !leaves.some(leaf => leaf.key === key)) return;
      const area = panel(), node = grip();
      if (!node || !area?.contains(target) || turnsPages(area)) return;
      gesture = {x, y, id, lastX: x, lastY: y, lastAt: time(event), speed: 0, started: time(event), axis: "", node, sides: {},
        control: Boolean(control), field: Boolean(field), clickTarget: control || target,
        transform: node.style.transform, signature: signature(), width: node.getBoundingClientRect().width};
    }
    // A phone shows one row of tabs: the one of another level comes as a picture too.
    function levels(rows, direction) {
      if (!rows || !window.BilikaraTabMotion?.cross) return null;
      const {left, top, width, height} = rows.leave.getBoundingClientRect();
      const twin = lay(rows.picture ? rows.picture(picture) : picture(rows.come), rows.leave.parentElement, {left, top, width, height});
      const tabs = rows.tabs(twin);
      if (tabs.every(Boolean)) return window.BilikaraTabMotion.cross({leave: rows.leave, twin, tabs, direction, shown: () => rows.shown || rows.come});
      twin.remove();
      return null;
    }
    // The neighbor on one side: its picture beside the page, and the selected
    // block between both tabs. Nothing is chosen, read or focused for it.
    function side(active, direction) {
      if (active.sides[direction]) return active.sides[direction];
      const next = neighbor(tree(), current(), direction), scene = next && stage(current().split('.'), next.path);
      const made = active.sides[direction] = {next, stride: active.width};
      if (!scene) return made;
      const release = scene.open?.(), rect = scene.from.getBoundingClientRect();
      if (scene.from !== active.node && active.node.style.transform === active.transform) { active.node = scene.from; active.transform = scene.from.style.transform; }
      const parent = scene.parent || scene.to.parentElement;
      made.release = () => release?.();
      made.stride = scene.stride || rect.width;
      made.twin = lay(picture(scene.to, scene.shows), parent, {left: rect.left, top: rect.top, width: rect.width, height: rect.height});
      made.parent = parent; made.from = scene.from; made.to = scene.to;
      made.tabs = scene.tabs && window.BilikaraTabMotion?.follow(...scene.tabs) || levels(scene.levels, direction);
      return made;
    }
    function move(x, y, event) {
      if (!gesture) return;
      if (!valid()) { cancel(); return; }
      const dx = x - gesture.x, dy = y - gesture.y, now = time(event);
      if (now > gesture.lastAt) gesture.speed = .6 * (x - gesture.lastX) / (now - gesture.lastAt) + .4 * gesture.speed;
      gesture.lastX = x; gesture.lastY = y; gesture.lastAt = now;
      const claimed = Boolean(gesture.axis);
      gesture.axis = intent(dx, dy, gesture.axis, gesture.control);
      // A finger that rests on a field selects its text.
      if (!claimed && gesture.field && now - gesture.started > 400) { cancel(); return; }
      if (gesture.axis === "y") { cancel(); return; }
      if (gesture.axis !== "x") return;
      event.preventDefault();
      if (reduced()) return;
      const direction = dx < 0 ? 1 : -1, beside = side(gesture, direction);
      // The finger holds the page. At the first and last page it only gives way a little.
      const limit = travel ?? 36;
      const at = beside.next && beside.twin ? Math.max(-beside.stride, Math.min(beside.stride, dx)) : Math.max(-limit, Math.min(limit, dx * .2));
      gesture.at = at;
      gesture.node.style.transform = `translateX(${at}px)`;
      for (const [way, other] of Object.entries(gesture.sides)) {
        if (other.twin) other.twin.style.transform = `translateX(${at + way * other.stride}px)`;
        other.tabs?.move(+way === direction ? Math.abs(at) / other.stride : 0);
      }
    }
    const glide = (node, from, to, duration) => node.animate([{transform: `translateX(${from}px)`}, {transform: `translateX(${to}px)`}], {duration, easing: 'cubic-bezier(.2, .7, .2, 1)', fill: 'forwards'});
    function finish(event) {
      if (!gesture) return;
      if (!valid()) { cancel(); return; }
      const active = gesture, dx = active.lastX - active.x, direction = dx < 0 ? 1 : -1, at = active.at || 0;
      // A finger that turned back before it let go keeps the page.
      const back = active.speed * dx < 0 && Math.abs(active.speed) > .25;
      const next = !back && completed(dx, active.width, time(event) - active.started, active.axis, active.control) ? neighbor(tree(), current(), direction) : null;
      gesture = null;
      // A content drag must not also activate its original target, even at
      // a leaf boundary or below the navigation distance. Fixed chrome and
      // controls never create this guard; new taps and keyboard input work.
      if (active.axis === 'x') {suppressUntil = performance.now()+400;suppressTarget = active.clickTarget;}
      const beside = active.sides[direction], pending = ++ticket;
      const rest = distance => Math.max(140, Math.min(260, distance / Math.max(.9, Math.abs(active.speed))));
      if (!next) {
        if (!at || !active.node.animate) { clear(active); return; }
        // Back to where it was, the neighbor with it.
        const duration = rest(Math.abs(at)), moving = [glide(active.node, at, 0, duration)];
        for (const [way, other] of Object.entries(active.sides)) { if (other.twin) moving.push(glide(other.twin, at + way * other.stride, way * other.stride, duration)); other.tabs?.end(false, duration); }
        const settle = () => { landing = null; moving.forEach(animation => animation.cancel()); clear(active); };
        landing = settle;
        moving[0].finished.then(() => { if (landing === settle) settle(); }, () => {});
        return;
      }
      if (!beside?.twin) {
        clear(active);
        choose(next, active);
        present(direction, pending);
        return;
      }
      // The page is chosen at once. What leaves is a picture of it; what comes is
      // the page itself, which can load and answer while it is still moving.
      const rect = beside.from.getBoundingClientRect(), leaving = lay(picture(beside.from), beside.parent, {left: rect.left - at, top: rect.top, width: rect.width, height: rect.height});
      const other = active.sides[-direction];
      if (other) { other.twin?.remove(); other.tabs?.end(false); }
      active.node.style.transform = active.transform;
      const rows = window.BilikaraTabMotion?.visibleRows(), level = beside.tabs?.release?.();
      choose(next, active);
      const seen = beside.to.getClientRects().length > 0, duration = rest(beside.stride - Math.abs(at));
      if (seen) beside.twin.style.display = 'none';
      const moving = [glide(leaving, at, -direction * beside.stride, duration), glide(seen ? beside.to : beside.twin, at + direction * beside.stride, 0, duration)];
      if (beside.tabs?.arrive) beside.tabs.arrive(level, duration);
      else if (!beside.tabs || beside.tabs.end(true, duration)) window.BilikaraTabMotion?.level(direction, rows);
      const settle = () => {
        landing = null;
        moving.forEach(animation => animation.cancel());
        leaving.remove(); beside.twin.remove(); beside.release?.();
      };
      landing = settle;
      moving[0].finished.then(() => { if (landing === settle) settle(); }, () => {});
    }
    function choose(next, active) {
      const focused = active.node.contains(document.activeElement) ? document.activeElement : null;
      // The entire canonical route commits in one synchronous turn. No first
      // frame of an intermediate remembered parent/child is presented.
      if (blocked(root) || !allowed() || signature() !== active.signature) return;
      if (!Object.keys(active.sides).length) window.BilikaraTabMotion?.remember();
      committing = true;
      try { commit(next.path); } finally { committing = false; }
      if (focused && !focused.getClientRects().length) {
        const heading = panel()?.querySelector('h2,h3,[role="heading"]') || panel();
        if (heading) {
          const old = heading.getAttribute('tabindex');heading.tabIndex = -1;heading.focus({preventScroll:true});
          if (old === null) heading.removeAttribute('tabindex'); else heading.setAttribute('tabindex', old);
        }
      }
    }
    // The chosen leaf comes in from its side after a press, and after a swipe
    // that had no picture to follow the finger. The rows of tabs stay.
    function present(direction, pending) {
      const incoming = content();
      if (!incoming?.animate || !window.BilikaraTabMotion || reduced()) return;
      animationSignature = signature();
      animation = window.BilikaraTabMotion.enter(incoming, direction, travel);
      animation.finished.catch(() => {}).finally(() => {if (ticket === pending) animation = null;});
    }
    function enter(row, direction) {
      const node = root.contains(row) && allowed() && !blocked(root) && content();
      if (!node || node.contains(row) || !flatten(tree()).some(leaf => leaf.key === current())) return false;
      cancel();
      present(direction, ++ticket);
      return true;
    }
    const listeners = [];
    const on = (node, type, handler, options) => {node.addEventListener(type, handler, options);listeners.push(() => node.removeEventListener(type, handler, options));};
    on(root,'compositionstart',cancel);
    // Pick one input family. Never process both Touch and Pointer for a drag.
    if ('ontouchstart' in window) {
      const follow = event => {
        if (event.touches.length !== 1) {cancel();return;}
        const touch = event.touches[0];if(gesture?.id === touch.identifier) move(touch.clientX, touch.clientY, event);
      };
      // A list that is drawn again under the finger takes the touched node out of
      // the page. Its events stay with the node then and no longer reach the root.
      let lost = () => {};
      on(root, 'touchstart', event => {
        lost();
        if (event.touches.length !== 1) { cancel(); return; }
        const touch = event.touches[0], node = event.target;start(touch.clientX, touch.clientY, node, touch.identifier, event);
        if (!gesture || !node.addEventListener) return;
        const orphan = handler => event => { if (!root.contains(node)) handler(event); };
        const pairs = [['touchmove', orphan(follow)], ['touchend', orphan(finish)], ['touchcancel', orphan(cancel)]];
        for (const [type, handler] of pairs) node.addEventListener(type, handler, {passive: false});
        lost = () => { for (const [type, handler] of pairs) node.removeEventListener(type, handler); lost = () => {}; };
      }, {passive: true});
      on(root, 'touchmove', follow, {passive: false});
      on(root, 'touchend', finish);on(root, 'touchcancel', cancel);
      on(document, 'touchstart', event => {if(event.touches.length > 1) cancel();}, {passive:true});
    } else {
      on(root, 'pointerdown', event => {
        if (!event.isPrimary || event.button !== 0 || !['touch', 'pen'].includes(event.pointerType)) { cancel(); return; }
        start(event.clientX, event.clientY, event.target, event.pointerId, event);
      });
      on(window, 'pointermove', event => {if(gesture?.id === event.pointerId) move(event.clientX,event.clientY,event);}, {passive:false});
      on(window, 'pointerup', event => {if(gesture?.id === event.pointerId) finish(event);});
      on(window, 'pointercancel', cancel);
    }
    on(root, 'click', event => {
      if(event.detail && performance.now() < suppressUntil && suppressTarget?.contains(event.target)) {
        suppressUntil=0;suppressTarget=null;event.preventDefault();event.stopImmediatePropagation();
      }
    }, true);
    for(const event of ['resize','orientationchange','blur','pagehide','popstate','bilikara:ime']) on(window,event,cancel);
    on(document,'visibilitychange',cancel);
    on(document,'bilikara:subtab-route',cancel);
    const observer = new MutationObserver(() => {
      if ((gesture && !valid()) || (animation && (blocked(root) || animationSignature !== signature()))) cancel();
    });
    observer.observe(document.body,{subtree:true,attributes:true,attributeFilter:['class','hidden','inert','open','disabled','aria-disabled','aria-hidden','aria-selected','aria-modal']});
    const binding = {cancel, enter, destroy() {cancel();bindings.delete(binding);observer.disconnect();listeners.forEach(remove=>remove());}};
    bindings.add(binding);
    return binding;
  }
  // The pinned control inherits the frame's fade, but cancels its horizontal
  // movement during a drag, a rebound and a tab entrance alike.
  const opposite = value => !value || value === "none" ? value : `translateX(${-new DOMMatrix(value).m41}px)`;
  // Several parts of one view that move as one node does.
  const together = (nodes, pin) => !nodes.length || (nodes.length === 1 && !pin) ? nodes[0] : {
    style: {
      get transform() { return nodes[0].style.transform; },
      set transform(value) {
        for (const node of nodes) node.style.transform = value;
        if (pin) pin.style.transform = opposite(value);
      },
    },
    getBoundingClientRect: () => nodes[0].getBoundingClientRect(),
    contains: other => nodes.some(node => node.contains(other)),
    animate(frames, timing) {
      const animations = nodes.map(node => node.animate(frames, timing));
      if (pin) animations.push(pin.animate(frames.map(({transform}) => ({transform: opposite(transform)})), timing));
      return {finished: animations[0].finished, cancel() { animations.forEach(animation => animation.cancel()); }};
    },
  };
  /** A dialog with one row of tabs. Its two views share one place and are drawn
      when they are chosen, so there is no neighbor to show beside: what `moves`
      gives way to the finger, and the swipe presses the tab. */
  function dialog(node, {row, moves, pin, travel, allowed = () => true}) {
    const root = node?.closest('[role="dialog"]') || node?.querySelector('[role="dialog"]') || node;
    if (!root) return {cancel() {}, destroy() {}};
    const tabs = () => [...root.querySelectorAll(`${row} button`)].filter(tab => tab.getClientRects().length);
    const moving = () => together([...root.querySelectorAll(moves)].filter(node => node.getClientRects().length),
      pin && root.querySelector(pin));
    return bind(root, {
      scope: () => row,
      tree: () => tabs().map((tab, index) => ({id: String(index), disabled: tab.disabled})),
      current: () => String(tabs().findIndex(tab => tab.getAttribute('aria-selected') === 'true')),
      commit: ([index]) => tabs()[index].click(),
      content: moving, grip: moving, travel,
      fixedZones: () => [root.querySelector('.selection-modal-head, .binding-sheet-head, .rating-header')],
      allowed: () => root.isConnected && !root.inert && allowed(),
    });
  }
  // A press on a tab of `row`: true when a section of ours moved its content.
  const enter = (row, direction) => [...bindings].some(binding => binding.enter(row, direction));
  const api = {flatten, neighbor, descendant, intent, completed, blockedByOverlay, picture, bind, dialog, enter};
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof window !== 'undefined') window.BilikaraSubTabSwipe = api;
})();
