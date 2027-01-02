// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* An optional, inline presentation of the existing browse search forms. */
(function (root) {
  "use strict";
  const controls = new WeakMap();
  const primaryControls = new WeakMap();
  let nextId = 0;
  const searchIcon = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10.5" cy="10.5" r="6.5"/>'
    + '<path d="m15.5 15.5 5 5"/></svg>';
  const closeIcon = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18"/></svg>';
  const busyIcon = '<svg class="browse-search-spinner" viewBox="0 0 24 24" aria-hidden="true">'
    + '<path d="M12 3a9 9 0 1 1-9 9"/></svg>';
  // Every snapshot renders the bar again; an unchanged icon keeps its node, so
  // the spinner turns evenly.
  const icons = new WeakMap();
  function setIcon(button, icon) {
    if (icons.get(button) === icon) return;
    icons.set(button, icon);
    button.innerHTML = icon;
  }

  // What a category search may hold: the public Remote protocol takes 100
  // characters, the Host's own route 120. Both count Unicode characters, which
  // maxlength does not. An emoji of several characters stays whole or goes.
  const categoryQueryLimit = 100;
  function categoryQuery(value) {
    const text = String(value || "").trim();
    if (Array.from(text).length <= categoryQueryLimit) return text;
    const parts = typeof Intl.Segmenter === "function"
      ? Array.from(new Intl.Segmenter().segment(text), part => part.segment) : Array.from(text);
    let kept = "", used = 0;
    for (const part of parts) {
      used += Array.from(part).length;
      if (used > categoryQueryLimit) break;
      kept += part;
    }
    return kept.trim();
  }

  function createField(input, form) {
    const field = document.createElement("div");
    field.className = "search-input-wrap";
    const clear = document.createElement("button");
    clear.type = "button";
    clear.className = "search-clear-button";
    clear.innerHTML = closeIcon;
    input.before(field);
    field.append(input, clear);
    // Titles and names are not dictionary words: no autocorrection or red underline.
    input.spellcheck = false;
    input.setAttribute("autocorrect", "off");
    // Keep a single owner on WebViews without :has(). Clear and submit
    // are independent controls even when they are inside the search shell.
    form.addEventListener("focusin", event => form.classList.toggle("has-focused-action", event.target !== input));
    let options;
    function render() {
      if (!options) return;
      clear.hidden = !input.value || options.available === false;
      clear.disabled = Boolean(options.disabled || input.disabled);
      clear.setAttribute("aria-label", options.translate("search.clearInput"));
      clear.title = clear.getAttribute("aria-label");
      field.classList.toggle("has-value", !clear.hidden);
    }
    input.addEventListener("input", render);
    clear.addEventListener("click", () => {
      if (clear.disabled) return;
      input.value = "";
      // Clearing edits the draft only. The existing submit/cancel actions own
      // fetching and restoring unfiltered results, including quota protection.
      input.dispatchEvent(new Event("input", {bubbles:true}));
      input.focus({preventScroll:true});
    });
    return {sync(value) { options = value; render(); }};
  }

  function createPrimary(form) {
    const input = form.querySelector("input");
    const submit = form.querySelector('button[type="submit"]');
    const field = createField(input, form);
    let translate;
    form.classList.add("icon-search-form");
    form.setAttribute("role", "search");
    input.setAttribute("enterkeyhint", "search");
    submit.removeAttribute("data-i18n");
    submit.innerHTML = searchIcon + busyIcon;
    function render() {
      if (!submit.querySelector("svg")) submit.innerHTML = searchIcon + busyIcon;
      const busy = submit.getAttribute("aria-busy") === "true";
      submit.setAttribute("aria-label", translate(busy ? "search.browseLoading" : "search.submit"));
      submit.title = submit.getAttribute("aria-label");
      input.setAttribute("aria-label", input.placeholder);
      field.sync({translate, disabled:submit.disabled});
    }
    // Observe only the existing owner's busy flags; never replace its handlers
    // or mutate those flags in this presentation adapter.
    new MutationObserver(render).observe(submit, {attributes:true, attributeFilter:["disabled", "aria-busy"]});
    // The Host builds this before its catalog is there, and its language can change.
    document.addEventListener("bilikara:i18n", () => { if (translate) render(); });
    return {sync(value) { translate = value.translate; render(); }};
  }

  function create(form, context) {
    const input = form.querySelector("input");
    const submit = form.querySelector('button[type="submit"]');
    const bar = document.createElement("div");
    bar.className = "browse-search-bar";
    const cancel = document.createElement("button");
    cancel.type = "button";
    cancel.className = "browse-search-cancel";
    cancel.innerHTML = closeIcon;
    context.before(bar);
    bar.append(context, cancel, form);
    context.classList.add("browse-search-context");
    form.classList.add("browse-search-form");
    form.setAttribute("role", "search");
    submit.removeAttribute("data-i18n");
    input.removeAttribute("data-i18n-placeholder");
    if (!input.id) input.id = `browse-search-query-${++nextId}`;
    const field = createField(input, form);
    input.setAttribute("enterkeyhint", "search");
    submit.setAttribute("aria-controls", input.id);
    let options, key, opened = false, clearing = false, forwardingClear = false, draft = input.value;

    function render() {
      const { translate, loading, title, available = true } = options;
      const scope = translate("search.inScope", { scope: title });
      bar.classList.toggle("is-open", opened);
      bar.classList.toggle("has-search", available);
      form.hidden = !available;
      form.inert = !opened;
      context.inert = opened;
      context.setAttribute("aria-hidden", String(opened));
      if (input.value !== draft) input.value = draft;
      input.placeholder = scope;
      input.setAttribute("aria-label", scope);
      input.tabIndex = opened ? 0 : -1;
      form.setAttribute("aria-label", scope);
      form.setAttribute("aria-busy", String(loading));
      setIcon(submit, loading ? busyIcon : searchIcon);
      submit.setAttribute("aria-expanded", String(opened));
      submit.setAttribute("aria-label", loading ? translate("search.browseLoading")
        : opened ? translate("search.submit") : scope);
      submit.title = submit.getAttribute("aria-label");
      setIcon(cancel, opened ? closeIcon : searchIcon);
      cancel.setAttribute("aria-expanded", String(opened));
      cancel.setAttribute("aria-controls", input.id);
      cancel.setAttribute("aria-label", opened ? translate("search.cancelInline") : scope);
      cancel.title = cancel.getAttribute("aria-label");
      cancel.hidden = !available;
      for (const element of [input, submit, cancel]) {
        element.disabled = loading;
        if (loading) element.setAttribute("aria-busy", "true");
        else element.removeAttribute("aria-busy");
      }
      field.sync({translate, disabled:loading, available:opened && available});
    }

    function open() {
      if (options.loading) return;
      opened = true;
      render();
      // Synchronous focus keeps this inside the touch activation on mobile.
      input.focus({ preventScroll: true });
    }

    function close() {
      if (options.loading) return;
      clearing = Boolean(options.query);
      draft = "";
      opened = false;
      input.blur();
      render();
      cancel.focus({ preventScroll: true });
      // Reuse the existing request owner to restore unfiltered results.
      // A draft that was never submitted does not trigger a request.
      if (clearing) {
        if (typeof form.requestSubmit === "function") form.requestSubmit(submit);
        else {
          // Safari before 16 has no requestSubmit. Native button activation
          // retains validation, the submitter and the existing request owner.
          // The folded form is inert, so release only this synchronous clear
          // activation, then restore the current state (the owner may sync it).
          forwardingClear = true;
          form.inert = false;
          try { submit.click(); }
          finally {
            forwardingClear = false;
            form.inert = !opened;
          }
        }
      }
    }

    form.addEventListener("click", event => {
      if (opened || options.loading || (forwardingClear && event.target === submit)) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      open();
    }, true);
    form.addEventListener("submit", event => {
      if (options.loading || (!opened && !clearing)) {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!options.loading) open();
        return;
      }
      // The field shows what is searched for.
      if (options.limitQuery) input.value = options.limitQuery(input.value);
      draft = input.value;
      input.blur();
    }, true);
    input.addEventListener("input", () => { draft = input.value; });
    bar.addEventListener("keydown", event => {
      if (event.key !== "Escape" || !opened || event.isComposing) return;
      event.preventDefault();
      event.stopPropagation();
      close();
    });
    cancel.addEventListener("click", () => opened ? close() : open());

    return {
      sync(value) {
        options = value;
        if (key !== options.key || (clearing && !options.loading)) {
          key = options.key;
          clearing = false;
          draft = options.query || "";
          opened = Boolean(draft);
        }
        // Failed clears must leave the still-active filter visible.
        if (!opened && options.query && !clearing) {
          draft = options.query;
          opened = true;
        }
        render();
      },
      reset() {
        key = undefined;
        draft = "";
        opened = clearing = false;
        options = { ...options, query: "", loading: false };
        render();
      },
    };
  }

  // First-page search wait shared by Host and Remote: card outlines in the
  // results' own grid, after the result owner, which keeps its node.
  const waits = new WeakMap();
  function createWait() {
    const node = document.createElement("div");
    node.className = "search-results search-wait";
    node.setAttribute("aria-hidden", "true");
    for (let index = 0; index < 4; index += 1) {
      const card = document.createElement("div");
      card.className = "search-wait-card";
      const cover = document.createElement("div");
      cover.className = "search-wait-cover";
      if (index === 0) {
        const bars = document.createElement("span");
        bars.className = "search-wait-bars";
        for (let bar = 0; bar < 9; bar += 1) bars.appendChild(document.createElement("i"));
        cover.appendChild(bars);
      }
      card.appendChild(cover);
      for (let line = 0; line < 2; line += 1) {
        const text = document.createElement("i");
        text.className = "search-wait-line";
        card.appendChild(text);
      }
      node.appendChild(card);
    }
    return node;
  }

  root.BilikaraBrowseSearch = {
    categoryQuery,
    // The initial letters stay the same buttons whatever else changes: one drawn
    // again between press and release would swallow the click and lose the focus.
    letters(box, letters, { active, disabled }) {
      if (box.children.length !== letters.length) box.replaceChildren(...letters.map(letter => {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "tag-letter-button";
        button.dataset.letter = button.textContent = letter;
        return button;
      }));
      for (const button of box.children) {
        button.classList.toggle("active", button.dataset.letter === active);
        button.disabled = Boolean(disabled);
      }
    },
    // Shows outlines while the first page is pending. Back, errors and
    // cancellation end it through the same call; appended pages never use it.
    wait(container, active) {
      if (!container) return;
      let node = waits.get(container);
      if (!active) {
        container.removeAttribute("data-search-waiting");
        node?.remove();
        return;
      }
      if (!node) {
        node = createWait();
        waits.set(container, node);
      }
      // A paged grid lives in the pager's viewport, which the pager hides while
      // empty; the outlines sit beside that viewport instead. Insert once per
      // wait: moving the node would restart its delayed reveal.
      const viewport = container.parentElement;
      const anchor = viewport?.classList.contains("result-page-viewport") ? viewport : container;
      if (node.parentElement !== anchor.parentElement) anchor.after(node);
      container.setAttribute("data-search-waiting", "");
    },
    primary(form, options) {
      if (!form) return;
      if (!primaryControls.has(form)) primaryControls.set(form, createPrimary(form));
      primaryControls.get(form).sync(options);
    },
    sync(form, context, options) {
      if (!form || !context) return;
      if (!controls.has(form)) controls.set(form, create(form, context));
      controls.get(form).sync(options);
    },
    reset(form) { controls.get(form)?.reset(); },
    // The line in place of a list. A list that could not be read offers to read it
    // again; what the catalog holds is unknown then.
    empty(text, translate) {
      const node = document.createElement("div");
      node.className = "search-empty";
      node.textContent = text;
      if (text === translate("search.loadFailed")) {
        node.classList.add("is-failed");
        const retry = document.createElement("button");
        retry.type = "button";
        retry.className = `${document.documentElement.dataset.uiClient === "remote" ? "ghost-button" : "toolbar-button"} settings-tool-button`;
        retry.dataset.browseRetry = "";
        retry.textContent = translate("search.retry");
        node.append(retry);
      }
      return node;
    },
    bindRetry(node, load) {
      node?.addEventListener("click", async event => {
        const button = event.target instanceof Element ? event.target.closest("[data-browse-retry]") : null;
        if (!button || button.disabled) return;
        button.disabled = true;
        button.setAttribute("aria-busy", "true");
        try { await load(); }
        finally { button.disabled = false; button.removeAttribute("aria-busy"); }
      });
    },
  };
})(window);
