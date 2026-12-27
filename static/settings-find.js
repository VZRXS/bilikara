// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Settings finder for the Host Settings workspace. It lists the visible groups
   and locates a visible group or field label in place: the page scrolls to the
   original row, its own control takes focus and the row is briefly marked. It
   never copies, changes or invokes a setting, and reads no field values. */
(function () {
  "use strict";
  let instance = null;

  function install({ root, t }) {
    const find = root?.querySelector("[data-settings-find]");
    const body = root?.querySelector(".settings-workspace-body");
    if (!find || !body) return null;
    const trigger = find.querySelector(".settings-find-trigger");
    const panel = find.querySelector(".settings-find-panel");
    const input = find.querySelector(".settings-find-input");
    const results = find.querySelector(".settings-find-results");
    const reduceMotion = () => Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
    const shown = node => Boolean(node) && !node.closest("[hidden], .hidden, [inert]") && getComputedStyle(node).visibility === "visible" && node.getClientRects().length > 0;
    const fold = text => String(text || "").normalize("NFKC").toLocaleLowerCase().replace(/\s+/g, " ").trim();
    let markTimer = 0, marked = null;

    function groups() {
      return [...body.children].filter(section => section.matches(".settings-section") && shown(section)).flatMap(section => {
        const heading = section.querySelector(".settings-section-heading h3");
        if (!heading) return [];
        // Read localized captions only, never option text, field values or live status.
        const fields = [...section.querySelectorAll(".cache-panel-label, .settings-switch-name > span:first-child, .cast-pipeline-label, label > [data-i18n], label[data-i18n], button[data-i18n], button > [data-i18n], button > .settings-tool-button")]
          .filter(shown).flatMap(label => {
            const action = label.closest("button");
            const row = label.closest(".cache-panel-row, .settings-switch-row, .cast-pipeline-row") || action || label;
            const target = action || controlFor(label, row);
            const text = label.textContent.trim();
            if (!text || !usable(target) || target.type === "password") return [];
            // A short caption can stand for a longer name of its control.
            return [{label, text, row, names: fold(`${text}\n${target.getAttribute("aria-label") || ""}`)}];
          });
        return [{ section, heading, title: heading.textContent.trim(), fields }];
      });
    }

    function result(title, meta, pick) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "settings-find-result";
      const name = document.createElement("span");
      name.className = "settings-find-result-title";
      name.textContent = title;
      button.append(name);
      if (meta) {
        const context = document.createElement("span");
        context.className = "settings-find-result-meta";
        context.textContent = meta;
        button.append(context);
      }
      button.addEventListener("click", pick);
      return button;
    }

    function render() {
      const query = fold(input.value);
      const entries = [];
      for (const group of groups()) {
        const pickGroup = () => locate(group.heading.closest(".settings-section-heading") || group.heading, group.heading, "start");
        if (!query || fold(group.title).includes(query)) entries.push(result(group.title, "", pickGroup));
        if (!query) continue;
        for (const field of group.fields) {
          if (field.names.includes(query)) {
            entries.push(result(field.text, group.title, () => locate(field.row, field.label, "center")));
          }
        }
      }
      if (!entries.length) {
        const empty = document.createElement("p");
        empty.className = "settings-find-empty";
        empty.setAttribute("role", "status");
        empty.textContent = t("settings.findNoMatch");
        entries.push(empty);
      }
      results.replaceChildren(...entries);
    }

    function open() {
      input.value = "";
      render();
      panel.hidden = false;
      trigger.setAttribute("aria-expanded", "true");
      input.focus({ preventScroll: true });
    }

    function close({ restoreFocus = false } = {}) {
      if (panel.hidden) return;
      panel.hidden = true;
      trigger.setAttribute("aria-expanded", "false");
      if (restoreFocus) trigger.focus({ preventScroll: true });
    }

    const CONTROLS = "button, input, select, textarea, a[href]";
    const usable = node => Boolean(node) && shown(node) && !node.disabled && node.getAttribute("aria-hidden") !== "true"
      && !node.closest(".cache-advanced-info");
    // The matched label's own control takes focus: its <label> association or
    // a control named by the label's id. A row with several settings never
    // sends focus to a neighbour; an unavailable own control leaves focus on
    // the label. Only labels without a control of their own fall back to the
    // row's first usable control. Help bubbles are not the setting.
    function controlFor(label, row) {
      const named = label.closest("button") || label.closest("label")?.control
        || (label.id && [...row.querySelectorAll(CONTROLS)].find(node =>
          !node.closest(".cache-advanced-info")
          && (node.getAttribute("aria-labelledby") || "").split(/\s+/).includes(label.id)));
      if (named) return usable(named) ? named : null;
      return [...row.querySelectorAll(CONTROLS)].find(usable) || null;
    }

    function mark(node) {
      clearTimeout(markTimer);
      marked?.classList.remove("is-find-target");
      marked = node;
      node.classList.add("is-find-target");
      markTimer = setTimeout(() => {
        node.classList.remove("is-find-target");
        if (marked === node) marked = null;
      }, 1600);
    }

    function locate(row, label, block) {
      close();
      if (!row.isConnected || !shown(row)) return;
      const target = block === "start" ? label : controlFor(label, row) || label;
      if (!target.matches("button, input, select, textarea, a[href], [tabindex]")) target.tabIndex = -1;
      row.scrollIntoView({ block, behavior: reduceMotion() ? "auto" : "smooth" });
      target.focus({ preventScroll: true });
      mark(row);
    }

    const resultButtons = () => [...results.querySelectorAll(".settings-find-result")];
    trigger.addEventListener("click", () => (panel.hidden ? open() : close({ restoreFocus: true })));
    input.addEventListener("input", render);
    find.addEventListener("keydown", event => {
      if (panel.hidden || event.isComposing) return;
      const buttons = resultButtons();
      const index = buttons.indexOf(document.activeElement);
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        close({ restoreFocus: true });
      } else if (event.key === "Enter" && event.target === input) {
        event.preventDefault();
        buttons[0]?.click();
      } else if (event.key === "ArrowDown" && (event.target === input || index >= 0)) {
        event.preventDefault();
        buttons[Math.min(buttons.length - 1, index + 1)]?.focus();
      } else if (event.key === "ArrowUp" && index >= 0) {
        event.preventDefault();
        (index === 0 ? input : buttons[index - 1]).focus();
      }
    });
    find.addEventListener("focusout", event => {
      if (!panel.hidden && event.relatedTarget && !find.contains(event.relatedTarget)) close();
    });
    document.addEventListener("pointerdown", event => {
      if (!panel.hidden && !find.contains(event.target)) close();
    }, true);

    instance = {
      close,
      refresh() { if (!panel.hidden) render(); },
    };
    return instance;
  }

  window.BilikaraSettingsFind = {
    install,
    refresh() { instance?.refresh(); },
    close() { instance?.close(); },
  };
})();
