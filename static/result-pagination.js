// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Shared browse result navigation. This owns only the current read-only UI page. */
(function (root) {
  "use strict";
  // Remote is document-scrolled: these are product page budgets, not panel fit.
  const documentPageSize = Object.freeze({song:6, compact:12});
  const pageSize = documentPageSize.song;
  const measurements = [];
  const maximumPage = Math.floor(100000 / pageSize) + 1;
  const count = value => Number.isSafeInteger(value) && value >= 0 ? value : null;

  // Bounded native panels fit complete rows. A hidden/unmeasured panel keeps
  // its existing page; short panels use their minimum rows in one scroll owner.
  function fittedPageSize({columns, height, itemHeight, gap = 0, padding = 0, minimumRows = 1}) {
    if (![columns,height,itemHeight,gap,padding].every(Number.isFinite)
      || columns < 1 || height <= 0 || itemHeight <= 0 || gap < 0 || padding < 0) return null;
    const cols = Math.min(48, Math.floor(columns));
    const rows = Math.max(Math.max(1, Math.min(48, Math.floor(minimumRows) || 1)), Math.floor((height - padding + gap + .5) / (itemHeight + gap)));
    return cols * Math.min(rows, Math.floor(48 / cols));
  }

  function compactCount(value, language) {
    if (count(value) === null) return "?";
    const units = language === "en"
      ? [[1e12, "T"], [1e9, "B"], [1e6, "M"], [1e3, "k"]]
      : [[1e12, language === "ja" ? "兆" : "万亿"],
        [1e8, language === "ja" ? "億" : "亿"], [1e4, "万"], [1e3, "千"]];
    for (let index = 0; index < units.length; index++) {
      const [scale, suffix] = units[index];
      if (value < scale) continue;
      const rounded = Math.round(value / scale * 10) / 10;
      // Carry a rounded boundary into the next unit (999.95k becomes 1M).
      if (index > 0 && rounded * scale >= units[index - 1][0]) {
        return `1${units[index - 1][1]}`;
      }
      return `${rounded}${suffix}`;
    }
    return String(value);
  }

  class Pages {
    constructor(onChange = () => {}, onError = () => {}) {
      this.onChange = onChange;
      this.onError = onError;
      this.version = 0;
      this.cache = new Map();
      this.page = 1;
      this.direction = 1;
      this.items = [];
      this.busy = false;
      this.externalBusy = false;
      this.total = null;
      this.pageSize = pageSize;
      this.anchorIndex = 0;
      this.anchorKey = undefined;
    }

    update(options) {
      const size = Number.isSafeInteger(options.pageSize) && options.pageSize >= 1 && options.pageSize <= 48 ? options.pageSize : pageSize;
      const sameSource = this.sourceKey === options.key && this.initialItems === options.items;
      // A refreshed read has a new generation (old requests must retire), but
      // it need not be a new browsing destination. Retain only an explicit,
      // matching UP/folder/query identity; never reuse its old page cache.
      const samePosition = options.positionKey !== undefined && options.positionKey === this.positionKey;
      // Capacity changes keep the original record, even when an intermediate
      // wider page starts before it. Only deliberate navigation moves it.
      let firstItem = sameSource || samePosition ? this.anchorIndex : 0;
      if ((sameSource || samePosition) && options.itemKey && this.anchorKey !== undefined) {
        const index = options.items.findIndex(item => options.itemKey(item) === this.anchorKey);
        if (index >= 0) firstItem = index;
      }
      const total = count(options.total);
      if (total !== null) firstItem = Math.min(firstItem, Math.max(0, total - 1));
      const previousItems = this.items;
      const changed = !sameSource || this.pageSize !== size;
      this.pageSize = size;
      this.load = options.load;
      this.readAhead = options.readAhead === 2 ? 2 : 0;
      this.readSize = options.readSize === 72 ? 72 : Math.min(96, size * (1 + this.readAhead));
      this.limited = Boolean(options.limited);
      this.prefetchEnabled = Boolean(options.prefetch);
      this.shouldPrefetch = options.shouldPrefetch;
      this.itemKey = options.itemKey;
      this.anchorIndex = firstItem;
      this.anchorKey = this.itemKey && options.items[firstItem] ? this.itemKey(options.items[firstItem]) : undefined;
      if (changed || (options.loading && !this.externalBusy)) {
        this.version += 1;
        this.busy = false;
        this.prefetchPending = null;
        this.prefetchAttempt = null;
        this.reloadAttempted = false;
      }
      this.externalBusy = Boolean(options.loading);
      if (changed) {
        this.sourceKey = options.key;
        this.initialItems = options.items;
        this.total = count(options.total);
        this.hasMore = Boolean(options.hasMore);
        this.initialHasMore = this.hasMore;
        this.page = sameSource || samePosition ? Math.floor(firstItem / size) + 1 : 1;
        this.page = Math.min(this.page, this.lastPage);
        this.direction = 1;
        const start = (this.page - 1) * size;
        const needsRead = this.page > 1 && typeof this.load === "function"
          && (start >= options.items.length || (start + size > options.items.length && this.hasMore));
        this.items = needsRead ? previousItems : options.items.slice(start, start + size);
        this.cache.clear();
        for (let start = 0; start < options.items.length; start += size) {
          const items = options.items.slice(start, start + size);
          if (items.length === size || !this.hasMore) {
            this.remember(start / size + 1, items);
          }
        }
        // The first page stays available even when a provider returns a short page.
        if (!needsRead) this.remember(this.page, this.items);
      }
      this.positionKey = options.positionKey;
      this.onChange();
      if (!this.loading && !this.cache.has(this.page) && !this.reloadAttempted) {
        this.reloadAttempted = true;
        void this.goTo(this.page, {preserveAnchor:true}).catch(error => this.onError(error));
      } else void this.prefetch();
    }

    remember(page, items) {
      this.cache.delete(page);
      this.cache.set(page, items);
      while (this.cache.size > 12) {
        // A full speculative batch must not evict the adjacent page it just
        // fetched. Keep the nearest navigation window; equal-distance entries
        // retain their insertion order, so the older one is discarded first.
        const keys = Array.from(this.cache.keys());
        const discard = this.prefetchEnabled ? keys.reduce((victim, key) =>
          Math.abs(key - this.page) > Math.abs(victim - this.page) ? key : victim)
          : keys.find(key => key !== this.page);
        this.cache.delete(discard);
      }
    }

    get pageCount() {
      return this.total === null ? null : Math.max(1, Math.ceil(this.total / this.pageSize));
    }

    get loading() { return this.busy || this.externalBusy; }

    get lastPage() { return Math.min(this.pageCount ?? maximumPage, Math.floor(100000 / this.pageSize) + 1); }

    peek(page, {remember = false} = {}) {
      if (this.cache.has(page)) return this.cache.get(page);
      const start = (page - 1) * this.pageSize;
      if (start < 0 || start >= this.initialItems.length
        || (start + this.pageSize > this.initialItems.length && this.initialHasMore)) return null;
      const items = this.initialItems.slice(start, start + this.pageSize);
      if (remember) this.remember(page, items);
      return items;
    }

    get canNext() {
      return this.page < this.lastPage
        && (this.pageCount !== null || this.cache.has(this.page + 1) || this.hasMore);
    }

    validatePage(data, offset, limit) {
      if (!Array.isArray(data?.items) || data.items.length > limit
        || (data.offset !== undefined && data.offset !== offset)
        || (data.has_more && (!Number.isSafeInteger(data.next_offset) || data.next_offset <= offset))) {
        throw new Error("invalid_result_page");
      }
      if (!data.items.length) throw new RangeError("page_out_of_range");
    }

    async prefetch() {
      if (!this.prefetchEnabled || !this.readAhead || this.loading || this.prefetchPending
        || typeof this.load !== "function" || this.shouldPrefetch?.() === false) return;
      const neighbors = [this.direction, -this.direction].flatMap(direction =>
        Array.from({length:this.readAhead}, (_, index) => this.page + direction * (index + 1)));
      const missing = neighbors.find(next => next >= 1 && next <= this.lastPage && this.peek(next) === null
        && (next < this.page || this.total !== null || this.hasMore));
      if (!missing) return;
      // Backward reads include the current/adjacent page so filling the bounded
      // cache cannot evict the very page the next reverse swipe will need.
      const page = missing < this.page
        ? Math.max(1, this.page - Math.max(this.readAhead, Math.ceil(this.readSize / this.pageSize) - 2))
        : missing;
      const originPage = this.page;
      const version = this.version;
      const attempt = `${version}:${this.page}:${page}`;
      if (this.prefetchAttempt === attempt) return;
      this.prefetchAttempt = attempt;
      const offset = (page - 1) * this.pageSize;
      const limit = this.readSize;
      const pending = {page, end:page + Math.ceil(limit / this.pageSize), promise:null};
      this.prefetchPending = pending;
      pending.promise = (async () => {
        try {
          const data = await this.load({offset, limit});
          if (version !== this.version) return;
          this.validatePage(data, offset, limit);
          this.total = count(data.matched_count)
            ?? (data.has_more === false ? offset + data.items.length : this.total);
          this.hasMore = Boolean(data.has_more);
          for (let start = 0; start < data.items.length; start += this.pageSize) {
            const next = page + start / this.pageSize;
            if (this.cache.has(next)) continue;
            const items = data.items.slice(start, start + this.pageSize);
            if (items.length === this.pageSize || !this.hasMore) this.remember(next, items);
          }
          this.onChange();
        } catch (_) {
          // A speculative failure leaves the current page usable. Navigation
          // may retry, but SSE renders must not repeatedly hit the provider.
        } finally {
          if (this.prefetchPending === pending) this.prefetchPending = null;
          if (version !== this.version || this.page !== originPage) void this.prefetch();
        }
      })();
      await pending.promise;
    }

    async goTo(page, {preserveAnchor = false} = {}) {
      const pageSize = this.pageSize;
      if (this.loading || (page === this.page && this.cache.has(page))) return false;
      if (!Number.isSafeInteger(page) || page < 1 || page > this.lastPage) {
        throw new RangeError("page_out_of_range");
      }
      this.direction = page < this.page ? -1 : 1;
      const start = (page - 1) * pageSize;
      let items = this.peek(page);
      const pending = this.prefetchPending;
      if (!items && pending && page >= pending.page && page < pending.end) {
        const version = this.version;
        this.busy = true;
        this.onChange();
        await pending.promise;
        if (version !== this.version) return false;
        this.busy = false;
        items = this.cache.get(page);
      }
      if (items) {
        this.page = page;
        this.items = items;
        if (!this.cache.has(page)) this.remember(page, items);
        if (!preserveAnchor) {
          this.anchorIndex = start;
          this.anchorKey = this.itemKey && this.items[0] ? this.itemKey(this.items[0]) : undefined;
        }
        this.onChange();
        void this.prefetch();
        return true;
      }
      if (typeof this.load !== "function") throw new RangeError("page_out_of_range");
      const version = ++this.version;
      const offset = (page - 1) * pageSize;
      this.busy = true;
      this.onChange();
      try {
        // Search batches fill the twelve-page cache within the 80-item cap.
        // Browse keeps its smaller window. Cached turns never start a read.
        const limit = this.readSize;
        const data = await this.load({ offset, limit });
        if (version !== this.version) return false;
        this.validatePage(data, offset, limit);
        const total = count(data.matched_count);
        this.total = total ?? (data.has_more === false ? offset + data.items.length : this.total);
        this.hasMore = Boolean(data.has_more);
        this.page = page;
        this.items = data.items.slice(0, pageSize);
        if (!preserveAnchor) {
          this.anchorIndex = offset;
          this.anchorKey = this.itemKey && this.items[0] ? this.itemKey(this.items[0]) : undefined;
        }
        for (let start = pageSize; start < data.items.length; start += pageSize) {
          const items = data.items.slice(start, start + pageSize);
          if (items.length === pageSize || !this.hasMore) this.remember(page + start / pageSize, items);
        }
        this.remember(page, this.items);
        this.onChange();
        return true;
      } catch (error) {
        // An abandoned source must not surface its failure in the new view.
        if (version !== this.version) return false;
        throw error;
      } finally {
        if (version === this.version) {
          this.busy = false;
          this.onChange();
          void this.prefetch();
        }
      }
    }
  }

  function swipeDirection(dx, dy, horizontalLocked = false) {
    return Math.abs(dx) >= 64 && (horizontalLocked || Math.abs(dx) > Math.abs(dy) * 1.15)
      ? (dx < 0 ? 1 : -1) : 0;
  }

  // Keep the window still while its three pages remain visible. Shift only at
  // an edge; reversing direction first moves the highlight within that window.
  function dotWindow(page, total, previousStart = 1) {
    const length = Math.min(3, total ?? 3);
    const start = Math.max(1, Math.min(
      Math.max(page - length + 1, Math.min(previousStart, page)),
      total === null ? maximumPage - length + 1 : total - length + 1,
    ));
    return Array.from({ length }, (_, index) => start + index);
  }

  function create(container, { translate, renderItems, renderPending, reportError, rows = 0, ignoreSwipe = "", footer = null, fit = null, minimumRows = 1, minimumFrame = null, retainPages = false, onCommit = () => {}, onTurn = () => {} }) {
    const viewport = document.createElement("div");
    viewport.className = "result-page-viewport";
    container.before(viewport);
    viewport.append(container);
    if (fit === true) fit = viewport;
    const pager = document.createElement("nav");
    pager.className = "result-pager";
    pager.tabIndex = 0;
    // Font chevrons follow the text baseline and appear below the page number.
    // Center actual icon geometry in the same 44px control row instead.
    const arrow = (action, path) => `<button type="button" data-page-action="${action}">`
      + `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="${path}"/></svg></button>`;
    pager.innerHTML = '<span class="result-pager-count"></span>'
      + '<div class="result-pager-controls">'
      + arrow("first", "M11 6 5 12 11 18 M19 6 13 12 19 18") + arrow("previous", "M15 6 9 12 15 18")
      + '<div class="result-pager-position"><span class="result-pager-dots" aria-hidden="true"></span>'
      + '<form class="result-pager-editor"><label class="result-pager-input"><input type="text" inputmode="numeric"'
      + ' pattern="[0-9]*" maxlength="5" enterkeyhint="go" data-page-input></label><span class="result-pager-total">'
      + '<span aria-hidden="true"></span><span class="result-pager-exact"></span></span>'
      + '<button type="submit" data-page-go>✓</button></form></div>'
      + arrow("next", "M9 6 15 12 9 18") + arrow("last", "M5 6 11 12 5 18 M13 6 19 12 13 18") + '</div>'
      + '<span class="result-pager-items-total"><span aria-hidden="true"></span><span class="result-pager-exact"></span></span>'
      + '<span class="result-pager-announcement" role="status" aria-live="polite"></span>';
    if (footer) {
      pager.classList.add("host-result-pager");
      footer.append(pager);
    } else viewport.after(pager);
    container.classList.add("has-result-pages");
    const editor = pager.querySelector("form");
    const submit = pager.querySelector("[data-page-go]");
    const input = pager.querySelector("[data-page-input]");
    const summary = pager.querySelector(".result-pager-count");
    const itemTotal = pager.querySelector(".result-pager-items-total");
    const dots = pager.querySelector(".result-pager-dots");
    const totalLabel = pager.querySelector(".result-pager-total");
    const announcement = pager.querySelector(".result-pager-announcement");
    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
    let options = {}, renderedItems = null, renderedLanguage = "", renderedEmpty = "";
    let drag = null, suppressClick = false, idleTimer = null, preview = null, settling = false;
    let swipeAnimations = [];
    let visibleDots = [], dotPage = 1, dotLanguage = "";
    let navigationVersion = 0;
    let inputDraft = false;
    let viewportWidth = 0;
    let layoutFrame = null, observedItem = null, fittedGeometry = null;
    let capacityReady = !fit;
    // Three rendered pages at most, in addition to the existing bounded data
    // cache. Detached cards can fetch their covers and keep pending-action nodes.
    const paintedPages = new Map();
    let deferPaint = false, livePaint = null, paintSize = 0;

    function discardPaint(entry) {
      for (const node of entry.nodes) if (!node.isConnected) {
        for (const image of node.querySelectorAll?.("img") || []) image.removeAttribute("src");
      }
    }
    function retirePaint(clear = false) {
      deferPaint = false;
      for (const [items, entry] of paintedPages) if (clear || entry !== livePaint) {
        discardPaint(entry); paintedPages.delete(items);
      }
    }
    function preparedPage(items, message) {
      let entry = paintedPages.get(items);
      if (entry && (entry.language !== options.language || entry.message !== message)) {
        discardPaint(entry); paintedPages.delete(items); entry = null;
      }
      if (!entry) {
        const target = container.cloneNode(false);
        target.removeAttribute("id");
        renderItems(items, message, target);
        entry = {items,nodes:Array.from(target.childNodes), language:options.language, message};
        for (const image of target.querySelectorAll("img")) { image.loading = "eager"; image.decoding = "async"; }
      }
      paintedPages.delete(items); paintedPages.set(items, entry);
      while (paintedPages.size > 3) {
        const oldest = Array.from(paintedPages.keys()).find(key => key !== items && paintedPages.get(key) !== livePaint);
        discardPaint(paintedPages.get(oldest)); paintedPages.delete(oldest);
      }
      return entry;
    }
    function publishPageSize() {
      const size = String(model.pageSize);
      if (capacityReady && pager.dataset.pageSize !== size) pager.dataset.pageSize = size;
    }
    function commitPaint(entry) {
      if (livePaint !== entry || entry.nodes.some(node => node.parentNode !== container)) container.replaceChildren(...entry.nodes);
      livePaint = entry;
      container.classList.remove("hidden");
      pager.dataset.page = String(model.page);
      publishPageSize();
      onCommit(model.items, container);
      scheduleLayout();
      warmNeighbors();
    }
    // Prepare neighbouring cards off-DOM while idle. Their cover requests can
    // finish before or after the card is shown.
    // The paint cache holds three pages: the current one and its neighbours.
    let warmScheduled = false;
    function warmNeighbors() {
      if (!retainPages || warmScheduled) return;
      warmScheduled = true;
      const run = () => {
        warmScheduled = false;
        if (drag || settling || paintSize !== model.pageSize || (fit && !fitPanelVisible())) return;
        // Initial batches can exceed the data cache. Retain the array warmed
        // here so goTo() can commit the same card and image nodes.
        for (const next of [model.page + 1, model.page - 1]) {
          const items = model.peek(next, {remember:true});
          if (items) preparedPage(items, options.emptyText);
        }
      };
      if (typeof window.requestIdleCallback === "function") window.requestIdleCallback(run, {timeout: 500});
      else setTimeout(run, 120);
    }
    function prepareModelPaint() {
      if (paintSize !== model.pageSize) { for (const entry of paintedPages.values()) discardPaint(entry); paintedPages.clear(); paintSize = model.pageSize; }
      const entry = preparedPage(model.items, options.emptyText);
      if (!deferPaint) commitPaint(entry);
    }
    const ignoresSwipe = target => typeof ignoreSwipe === "function"
      ? ignoreSwipe(target) : Boolean(ignoreSwipe && target.closest(ignoreSwipe));
    function independentControl(target) {
      if (ignoresSwipe(target) || target.closest('input,select,textarea,label,summary,audio,video,[contenteditable="true"],[role="slider"],[draggable="true"]')) return true;
      const action = target.closest('button,a,[role="button"]');
      // Song/tag cards can themselves be buttons or links. A source editor
      // wraps its card button beside a separate selection checkbox.
      if (action && action.parentElement !== container && !action.matches('.source-removal-card > .follow-up-button')) return true;
      for (let node = target; node && node !== viewport && node !== area; node = node.parentElement) {
        if (node.scrollWidth > node.clientWidth + 1 && /auto|scroll/.test(getComputedStyle(node).overflowX)) return true;
      }
      return false;
    }
    function blockedDrag() {
      return viewport.closest('[hidden],[inert],[aria-hidden="true"]') || !viewport.getClientRects().length
        || window.BilikaraSubTabSwipe?.blockedByOverlay(viewport);
    }

    function scheduleLayout() {
      if (layoutFrame !== null) return;
      layoutFrame = requestAnimationFrame(() => { layoutFrame = null; layout(); });
    }

    function needsScrollInset() {
      const overflowY = getComputedStyle(viewport).overflowY;
      if (overflowY !== "auto" && overflowY !== "scroll") return false;
      if (!viewport.classList.contains("has-scroll-inset")) return viewport.scrollHeight > viewport.clientHeight + 1;
      // Measure at the uninset width: narrowing 16:9 cards also shortens their
      // rows, which otherwise feeds back into the observer's overflow decision.
      // Keep the class intact; restore padding before fitting or painting.
      const padding = viewport.style.getPropertyValue("padding-right");
      const priority = viewport.style.getPropertyPriority("padding-right");
      viewport.style.setProperty("padding-right", "0px", "important");
      try { return viewport.scrollHeight > viewport.clientHeight + 1; }
      finally {
        if (padding) viewport.style.setProperty("padding-right", padding, priority);
        else viewport.style.removeProperty("padding-right");
      }
    }

    function itemBlockSize(style) {
      return parseFloat(style.height) + (style.boxSizing === "border-box" ? 0
        : (parseFloat(style.paddingTop)||0)+(parseFloat(style.paddingBottom)||0)
          +(parseFloat(style.borderTopWidth)||0)+(parseFloat(style.borderBottomWidth)||0));
    }

    function syncPanelScrollOwner(item, probe) {
      const panel = container.closest("#host-workspace-request");
      if (!panel) return;
      const attribute = "data-result-scroll-owner";
      const previous = panel.getAttribute(attribute);
      if (getComputedStyle(panel).getPropertyValue("--result-page-panel-scroll-candidate").trim() !== "1") {
        if (previous !== null) { panel.removeAttribute(attribute); panel.scrollTop = 0; }
        return;
      }
      const offsets = [...new Set([panel, viewport, fit])].map(node => [node, node.scrollTop]);
      const styles = [...new Set([viewport, fit, container])].flatMap(node =>
        ["padding-right", "overflow-x", "overflow-y"].map(property => [node, property,
          node.style.getPropertyValue(property), node.style.getPropertyPriority(property)]));
      const probeWidth = probe?.style.width;
      let panelScroll = previous === "panel";
      try {
        // Always use the bounded layout, even while the whole panel scrolls.
        // Ignore inherited inset classes and content-dependent scrollbars.
        // The actual footer/tools still reserve their full layout slots.
        if (previous !== null) panel.removeAttribute(attribute);
        for (const [node, property] of styles) node.style.setProperty(property, property === "padding-right" ? "0px" : "hidden", "important");
        const style = getComputedStyle(container);
        if (probe) probe.style.width = style.width;
        const rowHeight = itemBlockSize(getComputedStyle(item));
        const required = rowHeight + (parseFloat(style.paddingTop)||0) + (parseFloat(style.paddingBottom)||0);
        if (Number.isFinite(required) && rowHeight > 0) panelScroll = fit.clientHeight + .5 < required;
      } finally {
        for (const [node, property, value, priority] of styles) {
          if (value) node.style.setProperty(property, value, priority);
          else node.style.removeProperty(property);
        }
        if (previous !== null) panel.setAttribute(attribute, previous);
        if (probe) probe.style.width = probeWidth;
        for (const [node, top] of offsets) if (node.scrollTop !== top) node.scrollTop = top;
      }
      if (panelScroll) {
        if (previous !== "panel") panel.setAttribute(attribute, "panel");
      } else if (previous !== null) { panel.removeAttribute(attribute); panel.scrollTop = 0; }
      // A real-card probe must follow the final width, not the temporary one.
      if (probe) probe.style.width = getComputedStyle(container).width;
    }

    function measureCapacity(item, probe = null) {
      if (!item || item.classList.contains("search-empty")) return null;
      syncPanelScrollOwner(item, probe);
      const style = getComputedStyle(container);
      // Use layout dimensions; animated transforms affect painted bounds
      // without changing how many complete grid rows the panel can hold.
      const itemStyle = getComputedStyle(item);
      const borderBox = itemBlockSize(itemStyle);
      const availableHeight = fit.clientHeight;
      const rowFloor = typeof minimumRows === "function" ? minimumRows() : minimumRows;
      const panelScroll = style.getPropertyValue("--result-page-scroll-owner").trim() === "panel";
      // Card identity alone cannot invalidate fit. Actual border-box or frame
      // height changes must, including font scaling, rotation and tool insets.
      const geometryKey = JSON.stringify([container.clientWidth, style.gridTemplateColumns,
        style.rowGap, style.paddingTop, style.paddingBottom, itemStyle.fontFamily,
        itemStyle.fontSize, itemStyle.lineHeight, borderBox, availableHeight, rowFloor, panelScroll]);
      if (fittedGeometry?.key !== geometryKey) fittedGeometry = {key:geometryKey, itemHeight:borderBox};
      const geometry = {columns:style.gridTemplateColumns.split(" ").length,
        height:availableHeight, itemHeight:fittedGeometry.itemHeight,
        minimumRows:rowFloor,
        gap:parseFloat(style.rowGap) || 0,
        padding:(parseFloat(style.paddingTop) || 0) + (parseFloat(style.paddingBottom) || 0)};
      // A containing tool body can scroll its intro and minimum page together
      // while retaining footer controls. Publish the real measured row floor;
      // ordinary result frames do not consume this optional geometry token.
      const minimumSize = fittedPageSize({...geometry, height:1});
      const minimumRowsCount = minimumSize / geometry.columns;
      const minimumBlock = minimumRowsCount * geometry.itemHeight
        + (minimumRowsCount - 1) * geometry.gap + geometry.padding;
      if (Number.isFinite(minimumBlock) && minimumBlock > 0) {
        (minimumFrame || viewport).style.setProperty("--result-page-min-block-size", `${minimumBlock}px`);
      }
      // A visible panel with no measurable height still displays one page.
      // Preserve its actual height in diagnostics; the fit floor selects the
      // configured minimumRows (at least one) rather than a guessed item count.
      // A whole-panel scrollport gives the grid natural content height. It is
      // not a fit budget: feeding it back would grow a page on every paint.
      const size = fittedPageSize({...geometry, height:panelScroll ? 1 : Math.max(1, geometry.height)});
      const measurement = {...geometry, size, width:fit.clientWidth, scrollOwner:panelScroll ? "panel" : "viewport"};
      if (JSON.stringify(measurements.at(-1)) !== JSON.stringify(measurement)) {
        measurements.push(measurement); if (measurements.length > 24) measurements.shift();
      }
      return size;
    }

    function fitPanelVisible() {
      if (!pager.getClientRects().length || !container.getClientRects().length
        || viewport.closest('[hidden], [inert], [aria-hidden="true"]')) return false;
      // The grid's own loading inert flag must not block its first real page.
      const visibility = getComputedStyle(container).visibility;
      return visibility !== "hidden" && visibility !== "collapse";
    }

    function initialCapacity() {
      if (!fitPanelVisible()) return null;
      // Measure one real card at this grid's width without publishing a guessed
      // page or starting page reads. The probe is out of flow and never painted.
      const probe = container.cloneNode(false);
      probe.removeAttribute("id");
      probe.setAttribute("aria-hidden", "true");
      probe.inert = true;
      Object.assign(probe.style, {position:"absolute", visibility:"hidden", pointerEvents:"none",
        width:getComputedStyle(container).width, height:"auto", top:"0", left:"0"});
      renderItems(options.items.slice(0, 1), options.emptyText, probe);
      viewport.append(probe);
      try { return measureCapacity(probe.firstElementChild, probe); }
      finally { probe.remove(); }
    }

    function updateModel(size) {
      model.update({...options, pageSize:size, shouldPrefetch:() => Boolean(viewport.getClientRects().length)});
    }

    function commitInitialCapacity() {
      const size = initialCapacity();
      if (size === null) return;
      capacityReady = true;
      updateModel(size);
    }

    function layout() {
      if (!pager.getClientRects().length || (fit && !fitPanelVisible())) return;
      if (fit && !capacityReady && options.items?.length) {
        commitInitialCapacity();
        return;
      }
      // Only bounded, actually scrolling viewports need the content inset.
      // Remote document flow and short result pages keep their full width.
      const scrollTop = viewport.scrollTop;
      viewport.classList.toggle("has-scroll-inset", needsScrollInset());
      if (viewport.scrollTop !== scrollTop) viewport.scrollTop = scrollTop;
      if (viewportWidth !== viewport.clientWidth) {
        viewportWidth = viewport.clientWidth;
        viewport.style.minHeight = "";
      }
      if (fit && !model.loading && !deferPaint) {
        const item = container.firstElementChild;
        if (!item || item.classList.contains("search-empty")) return;
        if (observedItem !== item) {
          if (observedItem) resizeObserver.unobserve(observedItem);
          observedItem = item; resizeObserver.observe(item);
        }
        const size = measureCapacity(item);
        if (size !== null && model.pageSize !== size) {
          cancelNavigation();
          viewport.style.minHeight = "";
          model.update({...options, pageSize:size});
        }
      } else if (rows) {
        const columns = getComputedStyle(container).gridTemplateColumns.split(" ").length;
        const size = Math.max(1, Math.min(8, columns)) * rows;
        if (model.pageSize !== size) {
          cancelNavigation();
          model.update({...options, pageSize:size});
          return;
        }
      }
    }
    const resizeObserver = new ResizeObserver(scheduleLayout);
    const detach = [];
    resizeObserver.observe(pager);
    resizeObserver.observe(viewport);
    resizeObserver.observe(container);
    if (fit) {
      if (fit !== viewport) resizeObserver.observe(fit);
      const panel = container.closest("#host-workspace-request");
      if (panel) for (const node of [panel, ...panel.children]) resizeObserver.observe(node);
      document.fonts?.ready.then(scheduleLayout);
      const changed = () => {fittedGeometry = null;scheduleLayout();};
      document.fonts?.addEventListener("loadingdone", changed);
      detach.push(() => document.fonts?.removeEventListener("loadingdone", changed));
    }

    function animate(element, frames, duration = 220) {
      if (reducedMotion.matches) return null;
      return element.animate(frames, { duration, easing: "ease-out" });
    }

    function drawDots() {
      const reset = visibleDots.length === 0;
      const pages = dotWindow(model.page, model.pageCount, reset ? 1 : visibleDots[0]);
      if (!reset && dotPage === model.page && dotLanguage === options.language
        && pages.join() === visibleDots.join()) return;
      const oldStart = visibleDots[0] ?? pages[0];
      const oldPage = dotPage;
      const outgoing = Array.from(dots.querySelectorAll("[data-dot-page]"))
        .filter(button => !pages.includes(Number(button.dataset.dotPage)));
      dots.replaceChildren();
      const scale = (page, start, length, current) => page !== current
        && ((page === start && start > 1)
          || (page === start + length - 1 && (model.pageCount === null || page < model.pageCount))) ? .67 : 1;
      for (const page of pages) {
        const indicator = document.createElement("span");
        indicator.className = "result-pager-dot";
        indicator.dataset.dotPage = String(page);
        indicator.setAttribute("aria-hidden", "true");
        if (page === model.page) indicator.setAttribute("aria-current", "page");
        indicator.innerHTML = '<span></span>';
        const x = (3 - pages.length) * 7 + (page - pages[0]) * 14;
        indicator.style.transform = `translateX(${x}px)`;
        const size = scale(page, pages[0], pages.length, model.page);
        indicator.firstChild.style.transform = `scale(${size})`;
        dots.append(indicator);
        if (!reset && visibleDots.length) {
          animate(indicator, [{ transform: `translateX(${(3 - visibleDots.length) * 7 + (page - oldStart) * 14}px)` },
            { transform: `translateX(${x}px)` }]);
          animate(indicator.firstChild, [{ opacity: page === oldPage ? 1 : .28,
            transform: `scale(${scale(page, oldStart, visibleDots.length, oldPage)})` },
          { opacity: page === model.page ? 1 : .28, transform: `scale(${size})` }]);
        }
      }
      if (!reset && !reducedMotion.matches) {
        for (const button of outgoing) {
          const page = Number(button.dataset.dotPage);
          button.setAttribute("aria-hidden", "true");
          button.removeAttribute("data-dot-page");
          dots.append(button);
          const from = button.style.transform;
          const animation = animate(button, [{ transform: from }, {
            transform: `translateX(${(page - pages[0]) * 14}px)`,
            opacity: 0,
          }]);
          animation.finished.then(() => button.remove(), () => button.remove());
        }
      }
      visibleDots = pages;
      dotPage = model.page;
      dotLanguage = options.language;
    }

    function showDots() {
      clearTimeout(idleTimer);
      pager.classList.add("is-interacting");
    }
    function rest() {
      clearTimeout(idleTimer);
      // This only restores the numeric label. Request completion owns all busy guards.
      idleTimer = setTimeout(() => pager.classList.remove("is-interacting"), 850);
    }
    function closeEditor() {
      inputDraft = false;
      editor.classList.remove("is-editing");
      input.value = String(model.page);
      sizeInput();
    }
    function sizeInput() {
      input.style.width = `${Math.min(6, Math.max(4, input.value.length + 1))}ch`;
    }
    function openEditor() {
      clearTimeout(idleTimer);
      pager.classList.remove("is-interacting");
      editor.classList.add("is-editing");
      input.select();
    }

    function setCountLabel(element, text, exact) {
      element.firstChild.textContent = text;
      element.lastChild.textContent = exact;
      element.title = exact;
    }

    const pageErrorMessage = error => error instanceof RangeError
      ? translate("pagination.invalidPage")
      : error.message === "invalid_result_page" ? translate("pagination.invalidResponse") : error.message;
    const model = new Pages(() => {
      if (renderedItems !== model.items || renderedLanguage !== options.language || renderedEmpty !== options.emptyText) {
        renderedItems = model.items;
        renderedLanguage = options.language;
        renderedEmpty = options.emptyText;
        if (retainPages) prepareModelPaint();
        else renderItems(model.items, options.emptyText);
      }
      const busy = model.loading || deferPaint;
      // subtab-swipe.js reads it. A page on its way keeps what the last one said.
      // Cards that all fit on one page leave nothing to turn, as no cards do.
      if (model.items.length && (model.page > 1 || model.canNext)) viewport.setAttribute("data-turns-pages", "");
      else if (!busy) viewport.removeAttribute("data-turns-pages");
      // Prefetched neighbour data arrives here; prepare its cards too.
      if (!busy) warmNeighbors();
      pager.setAttribute("aria-label", translate("pagination.label"));
      pager.setAttribute("aria-busy", String(busy));
      container.setAttribute("aria-busy", String(busy));
      container.inert = busy;
      if(!retainPages){pager.dataset.page = String(model.page);publishPageSize();}
      input.setAttribute("aria-label", translate("pagination.pageInput"));
      submit.setAttribute("aria-label", translate("pagination.go"));
      for (const button of pager.querySelectorAll("[data-page-action]")) {
        const action = button.dataset.pageAction;
        button.setAttribute("aria-label", translate(`pagination.${action}`));
        button.title = translate(`pagination.${action}`);
        button.disabled = busy || !model.items.length || (
          action === "first" || action === "previous" ? model.page === 1
            : action === "last" ? model.pageCount === null || model.page === model.lastPage : !model.canNext);
      }
      // Keep the page number/range paired with the readable outgoing cards
      // until the prepared replacement and any swipe settle commit together.
      if(retainPages&&deferPaint&&livePaint&&livePaint.items!==model.items){
        for(const control of [input,submit]){control.disabled=true;control.setAttribute("aria-busy","true");}
        return;
      }
      const pages = compactCount(model.pageCount, options.language);
      totalLabel.hidden = model.pageCount === null;
      itemTotal.hidden = model.total === null;
      setCountLabel(totalLabel, `/ ${pages}`, translate("pagination.totalPages", { count: model.pageCount ?? "?" }));
      editor.style.setProperty("--page-total-width", `${pages.length + 2}ch`);
      if (!inputDraft || model.loading) {
        input.value = String(model.page);
        inputDraft = false;
      }
      sizeInput();
      const start = model.items.length ? (model.page - 1) * model.pageSize + 1 : 0;
      const end = start ? start + model.items.length - 1 : 0;
      // Keep the input and range exact: compacting both ends could show 10万–10万.
      summary.textContent = `${start}–${end}`;
      summary.setAttribute("aria-label", translate("pagination.range", { start, end }));
      const countKey = model.total === null ? "pagination.countUnknown"
        : model.limited ? "pagination.countReturned" : "pagination.countTotal";
      setCountLabel(itemTotal, translate("pagination.countShort", { count: compactCount(model.total, options.language) }),
        translate(countKey, { count: model.total }));
      drawDots();
      for (const control of [input, submit]) {
        control.disabled = busy || !model.items.length;
        if (busy) control.setAttribute("aria-busy", "true");
        else control.removeAttribute("aria-busy");
      }
      pager.hidden = container.classList.contains("hidden") || !model.items.length;
      scheduleLayout();
    }, error => {
      if (pager.getClientRects().length) reportError(pageErrorMessage(error));
    });

    // Whether a swipe holds or settles the page, which is when a second one shows.
    let announcedTurn = false;
    const turning = () => Boolean(drag?.horizontal && drag.pageable) || settling;
    function announceTurn() {
      if (announcedTurn === turning()) return;
      announcedTurn = turning();
      onTurn(announcedTurn);
    }

    function clearSwipe() {
      swipeAnimations.forEach(animation => animation.cancel());
      swipeAnimations = [];
      preview?.remove();
      preview = null;
      container.style.transform = "";
      container.classList.remove("is-page-dragging");
    }

    function cancelNavigation(keepGesture = false) {
      navigationVersion += 1;
      deferPaint = false;
      // A replacement batch may invalidate the preview under a finger. Keep
      // the start owner and its click guard until release, without turning
      // a different page from the one on which the gesture began.
      if (keepGesture && drag) drag.pageable = false;
      else releaseDrag();
      settling = false;
      clearSwipe();
      announceTurn();
    }

    function pageStride() {
      const gap = parseFloat(getComputedStyle(viewport).getPropertyValue("--result-page-gap")) || 0;
      return container.clientWidth + gap;
    }

    function pendingPage(target, page) {
      // Titles cannot precede the metadata, but a page turn must not leave the
      // old songs on screen while that read finishes. The same cover/title/
      // metadata tracks reserve the final geometry, without stale identities,
      // clickable actions or a loading message that changes the grid height.
      if (!renderPending && !container.classList.contains("search-results")) {
        renderItems([], translate("search.browseLoading"), target);
        return;
      }
      const remaining = model.total === null ? model.pageSize
        : Math.max(1, Math.min(model.pageSize, model.total - (page - 1) * model.pageSize));
      if (renderPending) return renderPending(target, remaining);
      const cards = Array.from({length:remaining}, () => {
        const card = document.createElement("div");
        card.className = "search-result-item result-page-placeholder";
        card.setAttribute("aria-hidden", "true");
        const cover = document.createElement("div");
        cover.className = "search-result-cover";
        const body = document.createElement("div");
        body.className = "search-result-meta search-result-body";
        for (const name of ["search-result-title", "search-result-url"]) {
          const line = document.createElement("div");
          line.className = name;
          const bar = document.createElement("span");
          bar.className = "result-page-placeholder-line";
          line.append(bar); body.append(line);
        }
        card.append(cover, body);
        return card;
      });
      target.replaceChildren(...cards);
    }

    function dragPreview(direction, distance, next = model.page + direction) {
      if (!preview || Number(preview.dataset.previewPage) !== next) {
        preview?.remove();
        preview = container.cloneNode(false);
        preview.removeAttribute("id");
        preview.classList.remove("is-page-dragging", "hidden");
        preview.classList.add("result-page-preview");
        preview.dataset.previewPage = String(next);
        preview.inert = true;
        preview.setAttribute("aria-hidden", "true");
        const items = model.peek(next, {remember:retainPages});
        const cached = retainPages && items ? preparedPage(items, options.emptyText) : null;
        if (cached && cached !== livePaint) preview.replaceChildren(...cached.nodes);
        else if (items) renderItems(items, options.emptyText, preview);
        else pendingPage(preview, next);
        // A scrolling viewport reserves 4px beside its real grid. Absolute
        // width:100% included that inset, so preview cards shrank on commit.
        // Keep the exact same content width and origin throughout the turn.
        preview.style.width = getComputedStyle(container).width;
        preview.style.left = `${container.offsetLeft}px`;
        preview.style.top = `${container.offsetTop}px`;
        viewport.append(preview);
      }
      preview.style.transform = `translateX(${direction * pageStride() + distance}px)`;
    }

    async function settleSwipe(distance, target, ticket, incomingDirection = null) {
      const animations = [animate(container, [{transform:`translateX(${distance}px)`}, {transform:`translateX(${target}px)`}], 180)];
      if (preview) {
        const offset = (incomingDirection ?? Math.sign(Number(preview.dataset.previewPage) - model.page)) * pageStride();
        animations.push(animate(preview, [{transform:`translateX(${offset + distance}px)`}, {transform:`translateX(${offset + target}px)`}], 180));
      }
      swipeAnimations = animations.filter(Boolean);
      await Promise.all(swipeAnimations.map(animation=>animation.finished.catch(()=>{})));
      if (ticket !== navigationVersion) return false;
      swipeAnimations = [];
      container.style.transform = `translateX(${target}px)`;
      if (preview) preview.style.transform = `translateX(${(incomingDirection ?? Math.sign(Number(preview.dataset.previewPage) - model.page)) * pageStride() + target}px)`;
      return true;
    }

    async function navigate(page, distance = null) {
      if (settling || model.loading || page === model.page) return;
      settling = true;
      announceTurn();
      deferPaint = retainPages && distance !== null;
      closeEditor();
      const ticket = ++navigationVersion;
      const direction = Math.sign(page - model.page);
      const outgoing = livePaint;
      let pending = false;
      if (distance !== null) showDots();
      else {
        clearTimeout(idleTimer);
        pager.classList.remove("is-interacting");
      }
      try {
        if (!container.getClientRects().length) return;
        if (distance !== null && !preview) dragPreview(direction, distance, page);
        const swipe = distance !== null && settleSwipe(distance, -direction * pageStride(), ticket, direction);
        if (!retainPages && swipe && !await swipe) return;
        // Preserve document height on shorter pages, including the last page.
        if (!fit) viewport.style.minHeight = `${viewport.getBoundingClientRect().height}px`;
        if (distance === null && retainPages && (renderPending || container.classList.contains("search-results"))
          && Number.isSafeInteger(page) && page >= 1 && page <= model.lastPage
          && !model.peek(page) && typeof model.load === "function") {
          pendingPage(container, page);
          pending = true;
          announcement.textContent = translate("search.browseLoading");
        }
        if (await model.goTo(page) && ticket === navigationVersion) {
          if (retainPages && swipe) {
            const entry = preparedPage(model.items, options.emptyText);
            if (entry.nodes.some(node => node.parentNode !== preview)) preview.replaceChildren(...entry.nodes);
            if (!await swipe) return;
            commitPaint(entry);
          }
          clearSwipe();
          if (!pager.getClientRects().length) return;
          // IOS-09-11: button/number turns commit the rendered target page in
          // place: no container-wide dim or slide, hence no half-transparent or
          // partly uncovered frame. Swipes keep their own settle motion above.
          announcement.textContent = translate("pagination.changed", { page: model.page });
        }
      } catch (error) {
        if (ticket !== navigationVersion) return;
        input.value = String(model.page);
        if (!pager.getClientRects().length) return;
        reportError(pageErrorMessage(error));
      } finally {
        if (ticket === navigationVersion) {
          // A failed read restores the previous real nodes and their handlers;
          // a successful read has already replaced livePaint with the target.
          if (pending && livePaint === outgoing && outgoing) commitPaint(outgoing);
          deferPaint = false;
          clearSwipe();
          settling = false;
          if (retainPages) model.onChange();
          announceTurn();
          rest();
        }
      }
    }
    input.addEventListener("focus", openEditor);
    pager.addEventListener("click", event => {
      const button = event.target.closest("[data-page-action]");
      if (!button || button.disabled) return;
      const target = {first: 1, previous: model.page - 1, next: model.page + 1, last: model.lastPage};
      navigate(target[button.dataset.pageAction]);
    });
    input.addEventListener("input", () => {
      inputDraft = input.value !== String(model.page);
      sizeInput();
    });
    editor.addEventListener("submit", event => {
      event.preventDefault();
      const page = /^[0-9]+$/.test(input.value.trim()) ? Number(input.value) : NaN;
      closeEditor();
      document.activeElement?.blur();
      navigate(page);
    });
    editor.addEventListener("focusout", event => {
      // Focus may move during a browser/layout update. Only submission,
      // cancellation or a source/page change discards an entered number.
      if (!editor.contains(event.relatedTarget)) editor.classList.toggle("is-editing", inputDraft);
    });
    pager.addEventListener("keydown", event => {
      if (event.key === "Escape" && editor.classList.contains("is-editing")) {
        // This Escape is spent on the page number, not on a selection behind it.
        event.preventDefault(); event.stopPropagation(); closeEditor(); input.blur(); return;
      }
      if (event.target === input || event.altKey || event.ctrlKey || event.metaKey) return;
      const target = { ArrowLeft: model.page - 1, ArrowRight: model.page + 1,
        Home: 1, End: model.pageCount === null ? model.page : model.lastPage }[event.key];
      if (target === undefined) return;
      event.preventDefault();
      if (target >= 1 && (target <= model.page || model.canNext)) navigate(target);
    });

    async function restoreDrag(displacement) {
      settling = true;
      announceTurn();
      const ticket = ++navigationVersion;
      try { await settleSwipe(displacement, 0, ticket); }
      finally {
        if (ticket === navigationVersion) {
          clearSwipe();
          settling = false;
          announceTurn();
          rest();
        }
      }
    }

    function releaseDrag() {
      if (!drag) return;
      const {id, cleanup} = drag;
      drag = null;
      cleanup();
      if (typeof id === "number" && viewport.hasPointerCapture(id)) viewport.releasePointerCapture(id);
    }

    function finishDrag(event) {
      if (!drag || drag.id !== event.pointerId) return;
      const {horizontal, pageable, x, y, displacement = 0} = drag;
      releaseDrag();
      if (!horizontal || !pageable) return;
      const direction = swipeDirection(event.clientX - x, event.clientY - y, true);
      if (direction && ((direction > 0 && model.canNext) || (direction < 0 && model.page > 1))) {
        navigate(model.page + direction, displacement);
      } else void restoreDrag(displacement);
      rest();
    }

    function moveDrag(id, x, y) {
      if (drag?.id !== id) return;
      // The editor can claim a long press before horizontal intent locks.
      if (ignoresSwipe(drag.target) || blockedDrag()) { cancelNavigation(); return; }
      const dx = Math.abs(x - drag.x), dy = Math.abs(y - drag.y);
      if (!drag.horizontal && dy >= 8 && dy > dx * 1.15) { releaseDrag(); return; }
      if (!drag.horizontal && dx >= 8 && dx > dy * 1.15) {
        drag.horizontal = true;
        suppressClick = true;
        if (typeof id === "number") viewport.setPointerCapture(id);
        if (drag.pageable) showDots();
      }
      if (!drag.horizontal || !drag.pageable) return;
      announceTurn();
      const distance = x - drag.x;
      const canTurn = distance < 0 ? model.canNext : model.page > 1;
      drag.displacement = canTurn ? Math.sign(distance) * Math.min(Math.abs(distance), pageStride()) : distance * .2;
      if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      container.classList.add("is-page-dragging");
      container.style.transform = `translateX(${drag.displacement}px)`;
      if (canTurn) dragPreview(distance < 0 ? 1 : -1, drag.displacement);
      else { preview?.remove(); preview = null; }
    }

    const touchEvents = "ontouchstart" in window;
    // While there are pages of cards, a finger turns them from every free place of
    // the view: also beside the title, between the controls and below the last row.
    const area = viewport.closest('[role="tabpanel"]') || viewport;
    function listenArea(type, listener, options) {
      area.addEventListener(type, listener, options);
      detach.push(() => area.removeEventListener(type, listener, options));
    }
    function startDrag(id, point, target, edgeNavigation) {
      suppressClick = false;
      if (drag) { cancelNavigation(); return; }
      if ((edgeNavigation && (point.clientX < 24 || point.clientX > innerWidth - 24))
        || independentControl(target) || blockedDrag()) return;
      const listeners = [];
      const listen = (node, type, fn) => {
        node.addEventListener(type, fn, {passive:true});
        listeners.push(() => node.removeEventListener(type, fn));
      };
      const cancel = () => { if (drag) cancelNavigation(); };
      const multiple = event => { if (event.touches.length > 1) cancel(); };
      for (const type of ["resize","orientationchange","blur","pagehide","popstate","bilikara:ime"]) listen(window, type, cancel);
      for (const type of ["visibilitychange","fullscreenchange","compositionstart","bilikara:subtab-route"]) listen(document, type, cancel);
      listen(document, "touchstart", multiple);
      if (id !== "touch") {
        listen(window, "pointermove", event => moveDrag(event.pointerId, event.clientX, event.clientY));
        listen(window, "pointerup", finishDrag);
        listen(window, "pointerdown", event => { if (!event.isPrimary) cancel(); });
        listen(window, "pointercancel", event => { if (event.pointerId === id) cancel(); });
      }
      const observer = new MutationObserver(() => { if (drag && (blockedDrag() || ignoresSwipe(target))) cancel(); });
      observer.observe(document.body,{subtree:true,attributes:true,attributeFilter:["class","hidden","inert","open","aria-hidden","aria-modal"]});
      drag = {id, target, touchId:point.identifier, x:point.clientX, y:point.clientY, horizontal:false,
        pageable:!model.loading && !settling && model.items.length > 0,
        cleanup() { observer.disconnect(); listeners.forEach(remove => remove()); }};
    }
    viewport.addEventListener("pointerdown", event => {
      if (!event.isPrimary || event.button !== 0 || (event.pointerType === "touch" && touchEvents)) return;
      // A mouse changes no tab. On a single page its drag stays here too, so that it does not end as a click.
      if (event.pointerType !== "mouse" && !viewport.hasAttribute("data-turns-pages")) return;
      startDrag(event.pointerId, event, event.target, event.pointerType !== "mouse");
    }, {passive:true});
    if (touchEvents) {
      listenArea("touchstart", event => {
        if (!viewport.hasAttribute("data-turns-pages") || !viewport.contains(event.target) && event.target.closest(".result-pager,.source-frame-footer")) return;
        if (event.touches.length === 1) startDrag("touch", event.touches[0], event.target, true);
      }, {passive:true});
      // Chromium exposes the first small movement before touchmove's slop
      // threshold. Remember only the initial axis; Touch alone drives paging.
      listenArea("pointermove", event => {
        if (event.pointerType !== "touch" || drag?.id !== "touch" || drag.axis || drag.horizontal) return;
        const dx = Math.abs(event.clientX - drag.x), dy = Math.abs(event.clientY - drag.y);
        if (dx >= 8 && dx > dy * 1.15) drag.axis = "x";
        else if (dy >= 8 && dy > dx * 1.15) drag.axis = "y";
      }, {passive:true});
      listenArea("touchmove", event => {
        if (drag?.id !== "touch") return;
        if (!event.cancelable || event.touches.length !== 1 || drag.axis === "y") { cancelNavigation(); return; }
        const point = event.touches[0];
        if (point.identifier !== drag.touchId) return;
        if (drag.axis === "x" && !drag.horizontal) {
          drag.horizontal = true;
          suppressClick = true;
          if (drag.pageable) showDots();
        }
        moveDrag("touch", point.clientX, point.clientY);
        if (drag?.horizontal) event.preventDefault();
      }, {passive:false});
      listenArea("touchend", event => {
        if (drag?.id !== "touch") return;
        const point = [...event.changedTouches].find(point => point.identifier === drag.touchId);
        if (point) finishDrag({pointerId:"touch", clientX:point.clientX, clientY:point.clientY});
      }, {passive:true});
      listenArea("touchcancel", () => { if (drag?.id === "touch") cancelNavigation(); }, {passive:true});
    }
    viewport.addEventListener("lostpointercapture", event => {
      if (event.target === viewport && drag?.id === event.pointerId) cancelNavigation();
    });
    viewport.addEventListener("dragstart", event => { if (drag) event.preventDefault(); });
    viewport.addEventListener("click", event => {
      if (!suppressClick || event.detail === 0) return;
      suppressClick = false;
      event.preventDefault();
      event.stopImmediatePropagation();
    }, true);
    return {
      update(value) {
        if (options.key !== value.key || options.items !== value.items) {
          cancelNavigation(options.key === value.key);
          if (retainPages) retirePaint(true);
          viewport.style.minHeight = "";
          (minimumFrame || viewport).style.removeProperty("--result-page-min-block-size");
          clearTimeout(idleTimer);
          pager.classList.remove("is-interacting");
          closeEditor();
          visibleDots = [];
        }
        options = value;
        if (fit && !capacityReady && value.items.length) {
          // Reserve the final footer before reading available panel height.
          // Hidden/inactive panels wait for the existing layout lifecycle; a
          // visible panel always shows at least its configured minimum rows.
          pager.hidden = container.classList.contains("hidden");
          commitInitialCapacity();
          return;
        }
        const columns = rows ? getComputedStyle(container).gridTemplateColumns.split(" ").length : 1;
        updateModel(fit && capacityReady ? model.pageSize
          : rows ? Math.max(1, Math.min(8, columns)) * rows : value.pageSize);
      },
      localize(language) {
        options.language = language;
        if (!pager.hidden) model.onChange();
      },
      // The page that is on screen, and stays there until a turn has settled.
      page() {
        return {items:(retainPages ? livePaint?.items : model.items) || [], turning:turning()};
      },
      resources() {
        return {pages:paintedPages.size, limit:3, preparing:deferPaint,
          nodes:Array.from(paintedPages.values()).reduce((sum, entry) => sum + entry.nodes.length, 0)};
      },
      // Capability-scoped pages can retire while their parent tab stays mounted.
      dispose() {
        this.hide();
        resizeObserver.disconnect();
        for (const remove of detach) remove();
      },
      hide() {
        if (layoutFrame !== null) { cancelAnimationFrame(layoutFrame); layoutFrame = null; }
        fittedGeometry = null;
        (minimumFrame || viewport).style.removeProperty("--result-page-min-block-size");
        if (observedItem) { resizeObserver.unobserve(observedItem); observedItem = null; }
        model.version += 1;
        cancelNavigation();
        if (retainPages) retirePaint();
        model.busy = false;
        model.reloadAttempted = false;
        renderedItems = null;
        clearTimeout(idleTimer);
        pager.classList.remove("is-interacting");
        closeEditor();
        pager.hidden = true;
        container.inert = false;
        container.removeAttribute("aria-busy");
      },
    };
  }

  const api = { diagnostics: () => measurements.map(value => ({...value})), Pages, pageSize, documentPageSize, maximumPage, compactCount, swipeDirection, dotWindow, fittedPageSize, create };
  if (typeof module === "object" && module.exports) module.exports = api;
  if (root) root.BilikaraResultPager = api;
})(typeof window === "undefined" ? null : window);
