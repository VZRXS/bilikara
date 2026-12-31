// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Existing measurement owners choose the motion; this helper adds only the
   identical, accessibility-hidden second copy needed for a continuous loop. */
globalThis.BilikaraTextMarquee = {
  reset(container, track) {
    container?.classList.remove("is-text-marquee-loop");
    track?.classList.remove("text-marquee-loop-track");
    container?.querySelector(":scope > .text-marquee-copy")?.remove();
  },
  configure(container, track, availableWidth, naturalWidth) {
    if (!container || !track) return;
    if (availableWidth <= 0 || naturalWidth - availableWidth <= availableWidth) {
      this.reset(container, track);
      return;
    }
    const gap = Math.max(32, Math.round(availableWidth / 4));
    container.classList.add("is-text-marquee-loop");
    track.classList.add("text-marquee-loop-track");
    container.style.setProperty("--text-marquee-copy-left", `${naturalWidth + gap}px`);
    container.style.setProperty("--text-marquee-loop-distance", `${naturalWidth + gap}px`);
    container.style.setProperty("--text-marquee-loop-duration", `${Math.max(6, (naturalWidth + gap) / 28)}s`);
    let copy = container.querySelector(":scope > .text-marquee-copy");
    if (!copy) {
      copy = track.cloneNode(false);
      copy.removeAttribute("id");
      copy.removeAttribute("data-i18n");
      copy.setAttribute("aria-hidden", "true");
      copy.classList.add("text-marquee-copy");
      container.append(copy);
    }
    if (copy.textContent !== track.textContent) copy.textContent = track.textContent;
  },
};

/* Keep cover metadata readable as Host/Remote card widths change. */
(function () {
  "use strict";
  const selector = ".search-result-cover";
  const covers = new Set();
  const pending = new Set();
  let frame = 0;

  function schedule(cover) {
    if (!covers.has(cover)) return;
    pending.add(cover);
    if (!frame) frame = requestAnimationFrame(layout);
  }

  function layout() {
    frame = 0;
    const changes = [];
    // Read all widths before moving badges, so a large Host grid lays out once.
    for (const cover of pending) {
      if (!cover.isConnected || !cover.clientWidth) continue;
      const stats = cover.querySelector(".search-result-cover-stats");
      const rating = cover.querySelector(".search-result-rating-badge");
      if (!stats || !rating) continue;
      const plays = stats.querySelector(".search-result-plays");
      const duration = stats.querySelector(".search-result-duration");
      const style = getComputedStyle(stats);
      const gap = parseFloat(style.columnGap) || 0;
      const available = stats.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      // Measure the full count even if its current flex box is already clipped.
      const playWidth = plays ? plays.querySelector("svg").getBoundingClientRect().width
        + (parseFloat(getComputedStyle(plays).columnGap) || 0) + plays.lastElementChild.scrollWidth : 0;
      const required = playWidth + rating.firstElementChild.getBoundingClientRect().width + (duration?.scrollWidth || 0)
        + gap * (Number(Boolean(plays)) + Number(Boolean(duration)));
      changes.push({ cover, stats, rating, duration, raised: required > available });
    }
    pending.clear();
    for (const { cover, stats, rating, duration, raised } of changes) {
      cover.classList.toggle("is-rating-raised", raised);
      if (raised && rating.parentElement !== cover) cover.appendChild(rating);
      else if (!raised && rating.parentElement !== stats) stats.insertBefore(rating, duration);
    }
  }

  const resize = typeof ResizeObserver === "function" ? new ResizeObserver(entries => {
    for (const { target } of entries) schedule(target.matches(selector) ? target : target.parentElement);
  }) : null;

  function add(cover) {
    if (covers.has(cover) || !cover.querySelector(".search-result-rating-badge")) return;
    covers.add(cover);
    resize?.observe(cover);
    resize?.observe(cover.querySelector(".search-result-cover-stats"));
    schedule(cover);
  }

  function remove(cover) {
    if (cover.isConnected) return;
    covers.delete(cover);
    pending.delete(cover);
    resize?.unobserve(cover);
    const stats = cover.querySelector(".search-result-cover-stats");
    if (stats) resize?.unobserve(stats);
  }

  function visit(node, action) {
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    if (node.matches(selector)) action(node);
    node.querySelectorAll(selector).forEach(action);
  }

  new MutationObserver(records => {
    for (const record of records) {
      record.removedNodes.forEach(node => visit(node, remove));
      record.addedNodes.forEach(node => visit(node, add));
    }
  }).observe(document.body, { childList: true, subtree: true });
  document.querySelectorAll(selector).forEach(add);
  const refresh = () => covers.forEach(schedule);
  window.addEventListener("resize", refresh);
  document.fonts?.ready.then(refresh);
  document.fonts?.addEventListener("loadingdone", refresh);
})();

/* Compact titles share two lines; only the overflowing remainder moves.
   Size/content/font changes trigger measurement, never a polling timer. */
(function () {
  "use strict";
  const selector = ".follow-up-name, .tag-browser-tag-name";
  const titles = new Map();
  const visible = new Set();
  const pending = new Set();
  const measure = document.createElement("canvas").getContext("2d");
  const segmenter = typeof Intl.Segmenter === "function"
    ? new Intl.Segmenter(undefined, {granularity: "grapheme"}) : null;
  const wordSegmenter = segmenter ? new Intl.Segmenter(undefined, {granularity: "word"}) : null;
  let frame = null;
  const toggle = (node, name, enabled) => {
    if (node.classList.contains(name) !== enabled) node.classList.toggle(name, enabled);
  };
  function syncRunning(title) {
    toggle(title, "is-card-title-visible", visible.has(title) && !document.hidden);
  }
  function schedule(title) {
    if (!titles.has(title)) return;
    pending.add(title);
    if (frame === null) frame = requestAnimationFrame(flush);
  }
  function splitTitle(text, width, remainderWidth) {
    const chars = segmenter ? Array.from(segmenter.segment(text), item => item.segment) : Array.from(text);
    let low = 0, high = chars.length;
    while (low < high) {
      const middle = Math.ceil((low + high) / 2);
      if (measure.measureText(chars.slice(0, middle).join("")).width <= width) low = middle;
      else high = middle - 1;
    }
    let first = chars.slice(0, low).join("");
    // Start a Latin word on the second line instead of cutting it, unless that wastes
    // the first line for a word too long to fit; CJK may break between characters.
    const rest = text.slice(first.length);
    const word = /^[\p{Script=Latin}\p{Number}]/u.test(rest) ? /[\p{Script=Latin}\p{Number}'’]+$/u.exec(first) : null;
    const fits = rest => measure.measureText(rest).width <= remainderWidth;
    // A whole word below must not cost a name that fits when it is cut.
    if (word && word.index > 0 && (fits(text.slice(word.index))
      || word.index > first.length / 2 && !fits(rest))) first = first.slice(0, word.index);
    // Japanese and Chinese names break between words where both lines hold them,
    // and never leave one character alone on the second line.
    if (!word && low > 3 && low < chars.length) {
      const words = wordSegmenter ? Array.from(wordSegmenter.segment(text), item => item.index) : [];
      const lone = chars.length - low === 1;
      if (lone || (words.length && !words.includes(first.length))) {
        const start = words.reverse().find(index => index >= first.length / 2 && index < first.length
          && measure.measureText(text.slice(index)).width <= remainderWidth);
        if (start) first = text.slice(0, start);
        else if (lone) first = chars.slice(0, low - 1).join("");
      }
    }
    return [first, text.slice(first.length)];
  }
  function flush() {
    frame = null;
    const changes = [];
    // Batch layout reads before writes to avoid relayout for each card.
    for (const title of pending) {
      const entry = titles.get(title);
      if (!entry || !title.isConnected || !title.clientWidth) continue;
      const style = getComputedStyle(title);
      const font = `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
      const width = title.clientWidth, remainderWidth = entry.second.clientWidth;
      const signature = JSON.stringify([entry.text, width, remainderWidth, font, style.letterSpacing]);
      if (signature === entry.signature) continue;
      measure.font = font;
      if ("letterSpacing" in measure) measure.letterSpacing = style.letterSpacing === "normal" ? "0px" : style.letterSpacing;
      const [first, rest] = splitTitle(entry.text, width, remainderWidth);
      changes.push({title, entry, signature, first, rest, remainderWidth,
        distance: Math.max(0, Math.ceil(measure.measureText(rest).width - remainderWidth))});
    }
    pending.clear();
    for (const {title, entry, signature, first, rest, distance, remainderWidth} of changes) {
      entry.signature = signature;
      if (entry.first.textContent !== first) entry.first.textContent = first;
      if (entry.track.textContent !== rest) entry.track.textContent = rest;
      toggle(title, "is-card-title-overflowing", distance > 1);
      BilikaraTextMarquee.configure(entry.second, entry.track, remainderWidth, remainderWidth + distance);
      for (const [key, value] of [
        ["--request-card-title-distance", `${distance}px`],
        ["--request-card-title-duration", `${Math.max(8, distance / 24 + 4)}s`],
      ]) {
        if (title.style.getPropertyValue(key) !== value) title.style.setProperty(key, value);
      }
    }
  }
  const resize = typeof ResizeObserver === "function" ? new ResizeObserver(entries => {
    entries.forEach(({target}) => schedule(target));
  }) : null;
  const intersection = typeof IntersectionObserver === "function" ? new IntersectionObserver(entries => {
    for (const {target, isIntersecting, intersectionRect} of entries) {
      if (isIntersecting && intersectionRect.width && intersectionRect.height) visible.add(target);
      else visible.delete(target);
      syncRunning(target);
    }
  }) : null;
  function add(title) {
    const existing = titles.get(title);
    const intact = existing && existing.first.parentElement === title
      && existing.second.parentElement === title && existing.track.parentElement === existing.second;
    // Ignore the hidden loop copy when observing our own title measurement.
    const text = intact ? existing.first.textContent + existing.track.textContent : title.textContent;
    if (intact && text === existing.text) return;
    const first = document.createElement("span"), second = document.createElement("span");
    const track = document.createElement("span");
    first.className = "request-card-title-line";
    second.className = "request-card-title-line request-card-title-remainder";
    track.className = "request-card-title-track";
    track.textContent = text;
    second.append(track);
    title.replaceChildren(first, second);
    titles.set(title, {text, first, second, track, signature: null});
    if (!existing) {
      resize?.observe(title);
      intersection?.observe(title);
      if (!intersection) visible.add(title);
      syncRunning(title);
    }
    schedule(title);
  }
  function remove(title) {
    if (title.isConnected) return;
    // A retained page will be measured again from its text, without the loop copy.
    const entry = titles.get(title);
    if (entry) BilikaraTextMarquee.reset(entry.second, entry.track);
    titles.delete(title);
    visible.delete(title);
    pending.delete(title);
    resize?.unobserve(title);
    intersection?.unobserve(title);
  }
  function visit(node, action) {
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    if (node.matches(selector)) action(node);
    node.querySelectorAll(selector).forEach(action);
  }
  new MutationObserver(records => {
    for (const record of records) {
      record.removedNodes.forEach(node => visit(node, remove));
      record.addedNodes.forEach(node => visit(node, add));
      const target = record.target.nodeType === Node.ELEMENT_NODE ? record.target : record.target.parentElement;
      const title = target?.closest(selector);
      if (title?.isConnected) add(title);
      // Adding/removing an avatar changes only the second line's available width.
      if ([...record.addedNodes, ...record.removedNodes].some(node => node.nodeType === Node.ELEMENT_NODE
        && node.matches(".follow-up-avatar"))) target?.querySelectorAll(selector).forEach(schedule);
    }
  }).observe(document.body, {childList: true, characterData: true, subtree: true});
  document.querySelectorAll(selector).forEach(add);
  const refresh = () => {
    for (const [title, entry] of titles) { entry.signature = null; schedule(title); }
  };
  window.addEventListener("resize", refresh);
  document.fonts?.ready.then(refresh);
  document.fonts?.addEventListener("loadingdone", refresh);
  document.addEventListener("visibilitychange", () => titles.forEach((entry, title) => syncRunning(title)));
})();
