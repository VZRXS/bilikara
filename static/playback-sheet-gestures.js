// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Presentation only: existing open/close functions still own focus and modal state.
(() => {
  "use strict";
  const clamp = value => Math.max(0, Math.min(1, value));
  const mix = (a, b, progress) => a + (b - a) * progress;
  const smooth = value => { const p = clamp(value); return p * p * (3 - 2 * p); };

  // When the finger moved, not when a busy page came round to handling it.
  const time = event => event.timeStamp || performance.now();
  function recent(samples, at) {
    const inside = samples.filter(sample => at - sample.at <= 100);
    // A page that paints slowly gets few moves: two are enough for a speed,
    // and after a rest that speed is close to zero anyway.
    return (inside.length > 1 ? inside : samples.slice(-2)).slice(-8);
  }

  function shouldExpand(progress, velocity, travel) {
    // A short, deliberate flick can finish a gesture; old samples do not count.
    return clamp(progress + Math.max(-1800, Math.min(1800, velocity)) * 0.18 / travel) >= 0.5;
  }

  function create({ dock, sheet, panel, header, body, scrollers = [body], collapse, isOpen, canUse,
    getKey, open, close, layout, onFinish, variant = "morph" }) {
    if (!dock || !sheet || !panel || !header || !body || !collapse) return null;
    if (!["morph", "slide"].includes(variant)) throw new Error("Unknown playback sheet gesture");
    const listeners = new AbortController();
    const listen = (target, name, handler, options = {}) => target.addEventListener(name, handler, { ...options, signal: listeners.signal });
    let gesture = null, frame = null, settling = null, ghost = null, suppressUntil = 0, destroyed = false;
    let restoredStyles = [];
    const backdrop = sheet.querySelector(".playback-sheet-backdrop");
    // The style sheet lets the browser pan an area only once it is scrolled: at
    // its top every pull belongs to this file, which closes or scrolls by hand.
    const syncScrolled = () => { for (const node of scrollers) node?.classList.toggle("is-scrolled", node.scrollTop > 0); };
    const headerContent = [...header.querySelectorAll(".playback-sheet-status-label, .playback-sheet-status-actions"), collapse];
    const properties = ["left", "top", "width", "height", "content-width", "body-height", "header-width", "radius", "bottom-radius", "translate"];
    function ownStyle(node, names) {
      if (!node) return;
      for (const name of names) restoredStyles.push([node, name, node.style.getPropertyValue(name), node.style.getPropertyPriority(name)]);
    }
    function writeStyle(node, name, value) {
      if (node && node.style.getPropertyValue(name) !== value) node.style.setProperty(name, value);
    }
    const active = () => Boolean(gesture?.started || settling);
    function clearFrame() { if (frame !== null) window.cancelAnimationFrame(frame); frame = null; }
    function releaseCapture(pointerId) {
      try { if (document.documentElement.hasPointerCapture(pointerId)) document.documentElement.releasePointerCapture(pointerId); } catch { /* Pointer already retired. */ }
    }
    function reset() {
      clearFrame();
      sheet.classList.remove("is-gesturing", "is-dragging", "is-gesture-measuring");
      delete sheet.dataset.gestureVariant;
      sheet.style.removeProperty("--playback-sheet-drag-progress");
      for (const property of properties) panel.style.removeProperty(`--sheet-gesture-${property}`);
      for (const [node, name, value, priority] of restoredStyles) {
        if (value) node.style.setProperty(name, value, priority);
        else node.style.removeProperty(name);
      }
      restoredStyles = [];
      ghost?.remove(); ghost = null;
    }
    function finish(expanded) {
      const owner = gesture || settling;
      gesture = settling = null;
      if (owner) { body.inert = owner.bodyInert; releaseCapture(owner.id); }
      reset();
      if (!expanded) close({ immediate: true, restoreFocus: owner?.restoreFocus ?? false });
      onFinish?.();
    }
    function cancel({ restore = true } = {}) {
      const owner = gesture || settling;
      if (!owner) return;
      suppressUntil = owner.started ? performance.now() + 700 : suppressUntil;
      // A motion that is already on its way ends where it was going: a keyboard
      // that folds away resizes the page and must not undo Close or Escape.
      if (restore && owner.started) finish((owner.expanded ?? owner.wasOpen) && canUse());
      else {
        gesture = settling = null;
        body.inert = owner.bodyInert ?? body.inert;
        releaseCapture(owner.id);
        reset();
      }
    }
    function paint(owner, progress) {
      owner.progress = clamp(progress);
      const p = owner.progress, from = owner.dock, to = owner.panel;
      if (variant === "morph") {
        const left = mix(from.left, to.left, p), top = mix(from.top, to.top, p);
        const width = mix(from.width, to.width, p), height = mix(from.height, to.height, p);
        const radius = mix(owner.dockRadius, owner.radius, p), bottom = mix(owner.dockRadius, owner.bottomRadius, p);
        // Keep the laid-out surface/content fixed. Only its visible rectangle
        // moves/grows, avoiding layout and inherited-variable cascades per frame.
        writeStyle(panel, "transform", `translate3d(${left - to.left}px, ${top - to.top}px, 0)`);
        writeStyle(panel, "clip-path", `inset(0px ${Math.max(0, owner.canvasWidth - width)}px ${Math.max(0, owner.canvasHeight - height)}px 0px round ${radius}px ${radius}px ${bottom}px ${bottom}px)`);
      } else writeStyle(panel, "transform", `translate3d(0, ${(1 - p) * owner.travel}px, 0)`);
      writeStyle(backdrop, "opacity", String(p));
      const opacity = String(variant === "morph" ? smooth((p - 0.12) / 0.58) : 1);
      writeStyle(body, "opacity", opacity);
      for (const node of headerContent) writeStyle(node, "opacity", opacity);
      writeStyle(ghost, "opacity", String(1 - smooth(p / 0.28)));
    }
    function schedulePaint(owner) {
      if (frame !== null) return;
      frame = window.requestAnimationFrame(() => {
        frame = null;
        if (gesture !== owner) return;
        paint(owner, owner.pendingProgress);
      });
    }
    function begin(owner) {
      // Capture outside the shell before open() makes the collapsed dock inert.
      if (owner.pointerDriven) {
        try { document.documentElement.setPointerCapture(owner.id); } catch { /* Document listeners also own cancellation. */ }
      }
      owner.dock = dock.getBoundingClientRect();
      owner.dockRadius = parseFloat(getComputedStyle(dock).borderTopLeftRadius) || 18;
      sheet.classList.add("is-gesture-measuring");
      if (!owner.wasOpen && !open()) { cancel({ restore: false }); return false; }
      layout?.();
      syncScrolled();
      // Read every measurement before the first write below: each read after a
      // write restyles the whole sheet, which a slow phone shows as a late tap.
      owner.panel = panel.getBoundingClientRect();
      const headerBox = header.getBoundingClientRect(), bodyBox = body.getBoundingClientRect();
      const style = getComputedStyle(panel);
      owner.radius = parseFloat(style.borderTopLeftRadius) || 18;
      owner.bottomRadius = parseFloat(style.borderBottomLeftRadius) || 0;
      owner.bodyInert = body.inert;
      owner.canvasWidth = variant === "morph" ? Math.max(owner.dock.width, owner.panel.width) : owner.panel.width;
      owner.canvasHeight = variant === "morph" ? Math.max(owner.dock.height, owner.panel.height) : owner.panel.height;
      owner.travel = Math.max(80, variant === "morph" ? owner.dock.top - owner.panel.top : innerHeight - owner.panel.top);
      owner.catchUp = Math.max(0, innerHeight - owner.y + Math.min(header.offsetHeight / 2, 28));
      owner.started = true;
      body.inert = true;
      sheet.dataset.gestureVariant = variant;
      const surface = {left: owner.panel.left, top: owner.panel.top, width: owner.canvasWidth, height: owner.canvasHeight,
        radius: variant === "morph" ? 0 : owner.radius, "bottom-radius": variant === "morph" ? 0 : owner.bottomRadius, translate: 0};
      for (const [name, value] of Object.entries(surface)) panel.style.setProperty(`--sheet-gesture-${name}`, `${value}px`);
      panel.style.setProperty("--sheet-gesture-header-width", `${headerBox.width}px`);
      panel.style.setProperty("--sheet-gesture-content-width", `${bodyBox.width}px`);
      panel.style.setProperty("--sheet-gesture-body-height", `${bodyBox.height}px`);
      if (variant === "morph") {
        // A passive copy of the existing dock content bridges the two surfaces.
        // It contains no media player, controls, handlers or independent state.
        const content = dock.querySelector(".playback-dock-content");
        if (content) {
          ghost = content.cloneNode(true);
          for (const node of [ghost, ...ghost.querySelectorAll("*")]) node.removeAttribute("id");
          ghost.classList.add("playback-sheet-dock-ghost");
          ghost.style.width = `${owner.dock.width}px`;
          ghost.setAttribute("aria-hidden", "true");
          ghost.inert = true;
          panel.append(ghost);
        }
      }
      sheet.classList.add("is-gesturing");
      ownStyle(panel, ["transform", "clip-path"]);
      ownStyle(body, ["opacity"]);
      ownStyle(backdrop, ["opacity"]);
      for (const node of headerContent) ownStyle(node, ["opacity"]);
      sheet.classList.toggle("is-dragging", owner.pointerDriven);
      sheet.classList.remove("is-gesture-measuring");
      paint(owner, owner.wasOpen ? 1 : 0);
      return true;
    }
    function settle(owner, expanded) {
      clearFrame();
      gesture = null;
      settling = owner;
      owner.expanded = expanded;
      sheet.classList.remove("is-dragging");
      releaseCapture(owner.id);
      const from = owner.progress, to = expanded ? 1 : 0, started = performance.now();
      const duration = matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 220;
      function tick(now) {
        frame = null;
        if (settling !== owner || destroyed) return;
        if (owner.key !== getKey() || !canUse()) { cancel(); return; }
        const time = duration ? clamp((now - started) / duration) : 1;
        paint(owner, mix(from, to, 1 - (1 - time) ** 3));
        if (time >= 1) {
          // Frames can be far apart on a busy device. Commit the final position
          // while the sheet's own transition is still off; otherwise removing
          // the gesture styles slides the panel again from the previous frame.
          if (expanded) void panel.offsetHeight;
          finish(expanded);
        } else frame = requestAnimationFrame(tick);
      }
      tick(started);
    }
    function animateTo(expanded, { restoreFocus = true } = {}) {
      if (destroyed || !canUse()) return false;
      const previous = gesture || settling;
      if (previous?.started && previous.key === getKey()) {
        previous.restoreFocus = restoreFocus;
        // Reverse the same measured surface; never measure a partial sheet as
        // its destination or allow an old animation to finish a replacement.
        settle(previous, expanded);
        return true;
      }
      if (previous) cancel({ restore: false });
      if (isOpen() === expanded) return true;
      const owner = { id: null, pointerDriven: false, wasOpen: isOpen(), key: getKey(), restoreFocus };
      gesture = owner;
      if (!begin(owner)) return false;
      settle(owner, expanded);
      return true;
    }
    function pointerDown(event) {
      if (!event.isPrimary || event.button !== 0 || !["touch", "pen"].includes(event.pointerType) || !canUse() || settling || gesture) return;
      const wasOpen = isOpen();
      let fromControl = false, field = null, scroller = null;
      if (wasOpen) {
        if (!panel.contains(event.target)) return;
        // A slider follows the finger itself, and a field that is being edited
        // keeps it for its text. Another field never closes the sheet. Ordinary
        // buttons stay clickable until a deliberate vertical drag claims the press.
        if (event.target.closest("input[type='range'], [role='slider']")) return;
        field = event.target.closest("input, a, select, textarea, label, [role='spinbutton'], [contenteditable]:not([contenteditable='false'])");
        if (field?.contains(document.activeElement) && document.activeElement.matches("input:not([type='checkbox']):not([type='radio']), textarea, [contenteditable]:not([contenteditable='false'])")) return;
        fromControl = Boolean(field || event.target.closest("button, [role='button']") && !collapse.contains(event.target));
        // A scrolled area owns its whole gesture. Never change an in-flight
        // scroll into a sheet drag: it takes another pull from the top.
        for (let node = event.target; node && node !== panel; node = node.parentElement) {
          if (node.scrollHeight <= node.clientHeight + 1 || !/auto|scroll/.test(getComputedStyle(node).overflowY)) continue;
          if (!scrollers.includes(node) || node.scrollTop > 0) return;
          scroller = node;
          break;
        }
        if (field && !scroller) return;
      } else if (!dock.contains(event.target)) return;
      gesture = { id: event.pointerId, pointerDriven: true, wasOpen, x: event.clientX, y: event.clientY,
        key: getKey(), fromControl, field, scroller, started: false, progress: wasOpen ? 1 : 0, samples: [] };
    }
    function pointerMove(event) {
      const owner = gesture;
      if (!owner || owner.id !== event.pointerId) return;
      if (!event.isPrimary || owner.key !== getKey() || !canUse()) { cancel(); return; }
      const dx = event.clientX - owner.x, dy = event.clientY - owner.y;
      if (owner.scrolling) {
        event.preventDefault();
        owner.scroller.scrollTop = -dy;
        owner.samples = recent([...owner.samples, { at: time(event), y: event.clientY }], time(event));
        return;
      }
      if (!owner.started) {
        if (Math.hypot(dx, dy) < (owner.fromControl ? 12 : 8)) return;
        if (owner.scroller && dy < 0 && -dy >= Math.abs(dx)) {
          // Taken from the button below, which then neither fires nor stays pressed.
          try { document.documentElement.setPointerCapture(owner.id); } catch { /* Document listeners also own cancellation. */ }
          Object.assign(owner, { scrolling: true, y: event.clientY, samples: [{ at: time(event), y: event.clientY }] });
          return;
        }
        if (owner.field) { cancel({ restore: false }); return; }
        if (Math.abs(dx) * (owner.fromControl ? 1.25 : 1) > Math.abs(dy) || (!owner.wasOpen && dy >= 0) || (owner.wasOpen && dy <= 0)) { cancel({ restore: false }); return; }
        if (!begin(owner)) return;
      }
      event.preventDefault();
      const upward = Math.max(0, -dy);
      const distance = variant === "slide" && !owner.wasOpen
        ? upward + Math.min(upward, owner.catchUp) : -dy;
      const progress = clamp((owner.wasOpen ? 1 : 0) + distance / owner.travel);
      const at = time(event);
      owner.samples = recent([...owner.samples, { at, progress }], at);
      owner.pendingProgress = progress;
      schedulePaint(owner);
    }
    function pointerUp(event) {
      const owner = gesture;
      if (!owner || owner.id !== event.pointerId) return;
      if (!owner.started) {
        if (owner.scrolling) {
          // The release is no press, and a flick runs on for a moment.
          suppressUntil = performance.now() + 700;
          const first = owner.samples[0], last = owner.samples.at(-1);
          const speed = last.at > first.at && time(event) - last.at < 100 ? (first.y - last.y) / (last.at - first.at) : 0;
          if (Math.abs(speed) > 0.2 && !matchMedia("(prefers-reduced-motion: reduce)").matches) owner.scroller.scrollBy({ top: speed * 220, behavior: "smooth" });
          releaseCapture(owner.id);
        }
        gesture = null;
        return;
      }
      event.preventDefault();
      suppressUntil = performance.now() + 700;
      paint(owner, owner.pendingProgress ?? owner.progress);
      const first = owner.samples[0], last = owner.samples.at(-1);
      const velocity = first && last && last.at > first.at && time(event) - last.at < 100
        ? (last.progress - first.progress) * owner.travel * 1000 / (last.at - first.at) : 0;
      settle(owner, shouldExpand(owner.progress, velocity, owner.travel));
    }
    for (const node of scrollers) if (node) listen(node, "scroll", syncScrolled, { passive: true });
    listen(dock, "pointerdown", pointerDown);
    listen(panel, "pointerdown", pointerDown);
    listen(document, "pointerdown", event => {
      suppressUntil = 0;
      if (!event.isPrimary && gesture) cancel();
    }, { capture: true });
    listen(document, "pointermove", pointerMove, { capture: true, passive: false });
    // A touch used here must not count as a scroll for the browser as well: it would take
    // the next tap, for more than half a second, as the one that stops its own momentum.
    listen(document, "touchmove", event => {
      if ((gesture?.started || gesture?.scrolling) && event.cancelable) event.preventDefault();
    }, { capture: true, passive: false });
    listen(document, "pointerup", pointerUp, { capture: true, passive: false });
    listen(document, "pointercancel", event => { if (gesture?.id === event.pointerId) cancel(); }, { capture: true });
    listen(document, "lostpointercapture", event => {
      if (event.target === document.documentElement && gesture?.started && gesture.id === event.pointerId) cancel();
    }, { capture: true });
    listen(document, "click", event => {
      if (event.detail !== 0 && performance.now() < suppressUntil && (dock.contains(event.target) || sheet.contains(event.target) || event.target === document.documentElement)) {
        event.preventDefault(); event.stopImmediatePropagation();
      }
    }, { capture: true });
    listen(header, "contextmenu", event => { if (!event.target.closest("input, textarea")) event.preventDefault(); });
    listen(window, "resize", () => cancel());
    if (window.visualViewport) listen(window.visualViewport, "resize", () => cancel());
    listen(window, "blur", () => cancel());
    listen(window, "pagehide", () => cancel());
    listen(document, "visibilitychange", () => { if (document.hidden) cancel(); });
    return {
      get active() { return active(); }, cancel, animateTo,
      refresh() { syncScrolled(); if ((gesture || settling) && ((gesture || settling).key !== getKey() || !canUse())) cancel(); },
      destroy() { cancel(); destroyed = true; listeners.abort(); },
    };
  }
  globalThis.BilikaraPlaybackSheetGestures = Object.freeze({ create, shouldExpand });
})();
