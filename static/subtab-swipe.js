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
  function intent(dx, dy, locked = "") {
    if (locked) return locked;
    if (Math.abs(dy) >= 10 && Math.abs(dy) > 1.15 * Math.abs(dx)) return "y";
    if (Math.abs(dx) >= 12 && Math.abs(dx) >= 1.5 * Math.abs(dy)) return "x";
    return "";
  }
  function completed(dx, width, elapsed, locked) {
    return locked === "x" && (Math.abs(dx) >= Math.max(64, Math.min(96, width * .22))
      || (Math.abs(dx) >= 32 && Math.abs(dx) / Math.max(1, elapsed) >= .55));
  }
  const owners = 'button,input,textarea,select,label,a,summary,audio,video,[role="button"],[role="tab"],[role="tablist"],'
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
  // What a person sees decides what a swipe does. With cards, or their outlines
  // while they load, the whole page below the controls turns the page of cards
  // (result-pagination.js). Without any there is nothing to turn: change the tab.
  function showsCards(node) {
    return [...node.querySelectorAll('.result-page-viewport[data-has-cards], .search-wait-card')].some(card => card.getClientRects().length > 0);
  }
  const bindings = new Set();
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
  function bind(root, {scope, tree, current, commit, panel = () => root, content = panel, fixedZones = () => [], motion = () => null, allowed = () => true}) {
    if (!root) return {cancel() {}, destroy() {}};
    let gesture = null, animation = null, animationSignature = '', ticket = 0, suppressUntil = 0, suppressTarget = null;
    const reduced = () => window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    const signature = () => JSON.stringify([scope(), current(), flatten(tree()).map(leaf => leaf.key)]);
    function stopAnimation() { animation?.cancel(); animation = null; }
    function cancel() {
      ticket++;
      if (gesture?.node) gesture.node.style.transform = gesture.transform;
      gesture?.release?.();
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
      const leaves = flatten(tree()), key = current();
      if (leaves.length < 2 || !leaves.some(leaf => leaf.key === key)) return;
      const node = panel();
      if (!node || !node.contains(target) || showsCards(node)) return;
      gesture = {x, y, id, lastX: x, lastY: y, started: time(event), axis: "", node,
        clickTarget: target.closest('button,input,textarea,a') || target,
        transform: node.style.transform, signature: signature(), width: node.getBoundingClientRect().width};
    }
    function move(x, y, event) {
      if (!gesture) return;
      if (!valid()) { cancel(); return; }
      const dx = x - gesture.x, dy = y - gesture.y;
      gesture.lastX = x; gesture.lastY = y;
      gesture.axis = intent(dx, dy, gesture.axis);
      if (gesture.axis === "y") { cancel(); return; }
      if (gesture.axis !== "x") return;
      event.preventDefault();
      if (!gesture.motionStarted) {gesture.motionStarted = true;gesture.release = motion(gesture.node);}
      const next = neighbor(tree(), current(), dx < 0 ? 1 : -1);
      // Only present the current panel. No cloned media/cards, background
      // requests, route changes or selected-pill changes during preview.
      if (!reduced()) gesture.node.style.transform = `translateX(${Math.max(-28, Math.min(28, dx * (next ? .12 : .035)))}px)`;
    }
    function finish(event) {
      if (!gesture) return;
      if (!valid()) { cancel(); return; }
      const active = gesture, dx = active.lastX - active.x;
      const next = completed(dx, active.width, time(event) - active.started, active.axis)
        ? neighbor(tree(), current(), dx < 0 ? 1 : -1) : null;
      active.node.style.transform = active.transform;
      active.release?.();
      gesture = null;
      // A content drag must not also activate its original target, even at
      // a leaf boundary or below the navigation distance. Fixed chrome and
      // controls never create this guard; new taps and keyboard input work.
      if (active.axis === 'x') {suppressUntil = performance.now()+400;suppressTarget = active.clickTarget;}
      if (!next) return;
      const focused = active.node.contains(document.activeElement) ? document.activeElement : null;
      const unchanged = signature(), pending = ++ticket;
      // The entire canonical route commits in one synchronous turn. No first
      // frame of an intermediate remembered parent/child is presented.
      if (blocked(root) || !allowed() || unchanged !== active.signature) { cancel(); return; }
      window.BilikaraTabMotion?.remember();
      commit(next.path);
      if (focused && !focused.getClientRects().length) {
        const heading = panel()?.querySelector('h2,h3,[role="heading"]') || panel();
        if (heading) {
          const old = heading.getAttribute('tabindex');heading.tabIndex = -1;heading.focus({preventScroll:true});
          if (old === null) heading.removeAttribute('tabindex'); else heading.setAttribute('tabindex', old);
        }
      }
      present(dx < 0 ? 1 : -1, pending);
    }
    // The chosen leaf comes in from its side, after a swipe as after a press.
    // The rows of tabs stay: `content` is what stands below them.
    function present(direction, pending) {
      const incoming = content();
      if (!incoming?.animate || !window.BilikaraTabMotion || reduced()) return;
      animationSignature = signature();
      animation = window.BilikaraTabMotion.enter(incoming, direction);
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
      on(root, 'touchstart', event => {
        if (event.touches.length !== 1) { cancel(); return; }
        const touch = event.touches[0];start(touch.clientX, touch.clientY, event.target, touch.identifier, event);
      }, {passive: true});
      on(root, 'touchmove', event => {
        if (event.touches.length !== 1) {cancel();return;}
        const touch = event.touches[0];if(gesture?.id === touch.identifier) move(touch.clientX, touch.clientY, event);
      }, {passive: false});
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
  // A press on a tab of `row`: true when a section of ours moved its content.
  const enter = (row, direction) => [...bindings].some(binding => binding.enter(row, direction));
  const api = {flatten, neighbor, descendant, intent, completed, blockedByOverlay, bind, enter};
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (typeof window !== 'undefined') window.BilikaraSubTabSwipe = api;
})();
