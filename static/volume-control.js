// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

(() => {
  "use strict";

  const bounded = (value) => Math.max(0, Math.min(500, Math.round(Number(value) || 0)));
  const toPosition = (percent) => Math.min(100, bounded(percent));
  const toPercent = toPosition;
  const statusKeys = {
    off: 'automaticVolume.status.off', waiting_baseline: 'automaticVolume.status.waiting_baseline',
    analyzing: 'automaticVolume.status.analyzing', automatic: 'automaticVolume.status.automatic',
    manual: 'automaticVolume.status.manual', unavailable: 'automaticVolume.status.unavailable',
  };
  const compactStatusKeys = {
    off: 'automaticVolume.compact.off', waiting_baseline: 'automaticVolume.compact.waiting_baseline',
    analyzing: 'automaticVolume.compact.analyzing', automatic: 'automaticVolume.compact.automatic',
    manual: 'automaticVolume.compact.manual', unavailable: 'automaticVolume.compact.unavailable',
  };
  const reasonKeys = {
    off: 'automaticVolume.reason.off', scanner_unavailable: 'automaticVolume.reason.scanner_unavailable',
    no_audio: 'automaticVolume.reason.no_audio', unavailable: 'automaticVolume.reason.unavailable',
    analyzing: 'automaticVolume.reason.analyzing', muted: 'automaticVolume.reason.muted',
    reference_volume: 'automaticVolume.reason.reference_volume', draft: 'automaticVolume.reason.draft',
  };
  // How the inline row adjusts belongs to this client, like the requester style.
  const displayKey = "bilikara.volume.display";
  const inlineSteps = [[-5, "player.volumeDown5"], [-1, "player.volumeDown1"], [1, "player.volumeUp1"], [5, "player.volumeUp5"]];
  function displayMode(isRemote) {
    let stored = null;
    try { stored = localStorage.getItem(displayKey); } catch { /* Use this client's default. */ }
    if (stored === "buttons" || stored === "slider") return stored;
    // Phones and tablets start with the buttons, a desktop Host with the slider.
    return isRemote || ["android", "ios"].includes(document.documentElement.dataset.hostPlatform) ? "buttons" : "slider";
  }
  const songResetHandlers = new WeakMap();
  const inlineStepRenderers = new WeakMap();
  const analysisReasons = new Set(['missing_artifact', 'unsupported_container', 'unsupported_codec_profile',
    'duration_mismatch', 'decoder_failure', 'analysis_timeout', 'silent_signal', 'cancelled']);
  const automaticRenderers = new WeakMap();
  const availabilityRenderers = new WeakMap();
  const automaticEvents = [];
  function refreshAutomatic(slider) { automaticRenderers.get(slider)?.(); }
  function renderAvailability(slider, unavailable, output) {
    return availabilityRenderers.get(slider)?.(unavailable, output);
  }

  function networkVolumeUnavailable(output) {
    return receiverReconnecting(output)
      || (output?.target === "cast" && !["host_gain", "receiver"].includes(output.volume_control));
  }

  function receiverMode(output) {
    return output?.target === "cast" && output.volume_control === "receiver";
  }

  function receiverLevel(output) {
    const volume = output?.receiver_volume;
    if (receiverReconnecting(output)) return volume.level ?? volume.requested_level ?? null;
    return receiverMode(output) ? volume?.requested_level ?? volume?.level ?? null : null;
  }

  function receiverReconnecting(output) {
    return output?.receiver_volume?.reconnecting === true;
  }

  function receiverStatus(output, percent) {
    if (receiverReconnecting(output)) return "mediaOutput.volumeReconnecting";
    if (receiverMode(output) && output.receiver_volume?.unconfirmed) {
      return percent === null ? "mediaOutput.volumeReceiverUnknown" : "mediaOutput.volumeReceiverUnconfirmed";
    }
    return "";
  }

  function receiverConnection(output) {
    return output?.receiver_volume?.connection ?? null;
  }

  function setText(node, text) {
    if (node.textContent === text) return;
    // WebKit can cancel a press if its hit text node is removed before release.
    // Keep that node through live snapshots, including actual value changes.
    const child = node.firstChild;
    if (child?.nodeType === 3 && !child.nextSibling) child.nodeValue = text;
    else node.textContent = text;
  }

  function resetForSong(slider, percent) {
    if (slider) songResetHandlers.get(slider)?.(bounded(percent));
  }

  function render(slider, value, percent, output, t) {
    if (!slider || !value) return;
    const current = bounded(percent);
    slider.value = String(toPosition(current));
    slider.style.setProperty("--range-fill-percent", `${toPosition(current)}%`);
    slider.setAttribute("aria-valuenow", String(toPosition(current)));
    const label = percent === null ? "—" : `${current}%`;
    const status = receiverStatus(output, percent);
    slider.setAttribute("aria-valuetext", status && t ? `${label} · ${t(status)}` : label);
    slider.closest(".volume-control")?.classList.toggle("is-boosted", current > 100);
    setText(value, label + (status === "mediaOutput.volumeReconnecting" ? " ↻"
      : status === "mediaOutput.volumeReceiverUnconfirmed" ? "*" : ""));
    inlineStepRenderers.get(slider)?.(percent);
  }

  function bind({ slider, value, mute, t, getValue, onInput, onCommit, onStep, getAutomatic, onAutomatic, bindInfo, closeInfo, modal }) {
    if (!slider || !value) return;
    const control = slider.parentElement;
    const panel = mute?.closest("#volume-panel, #remote-volume-panel");
    const defaultHelp = panel?.querySelector("[data-volume-default-help]");
    const networkHelp = panel?.querySelector("[data-volume-network-help]");
    let unavailable = false;
    let receiver = false;
    let receiverFailed = false;
    control.classList.add("volume-control");
    const wrap = document.createElement("div");
    wrap.className = "volume-range-wrap";
    slider.before(wrap);
    wrap.append(slider);
    slider.min = "0";
    slider.max = "100";
    slider.step = "1";
    slider.setAttribute("aria-valuemin", "0");
    slider.setAttribute("aria-valuemax", "100");
    slider.setAttribute("data-i18n-aria-label", "player.volumeTag");
    value.classList.add("volume-value-button");
    value.setAttribute("aria-haspopup", "dialog");
    value.setAttribute("aria-expanded", "false");
    value.setAttribute("data-i18n-title", "player.volumeAdjust");
    value.setAttribute("data-i18n-aria-label", "player.volumeAdjust");

    function change(percent) {
      if (unavailable) return;
      if (!receiver) render(slider, value, percent);
      onInput(percent);
    }
    slider.addEventListener("input", () => change(toPercent(slider.value)));
    // Reaching 100 during a drag cannot arm boost. A new drag must start
    // on the end thumb while the existing setting is exactly 100%.
    let gesture = null;
    function beginGesture(x, y) {
      if (receiver || unavailable) return;
      const box = slider.getBoundingClientRect();
      gesture = bounded(getValue()) === 100 && x >= box.right - 24
        ? { x, y, ready: false } : null;
    }
    function moveGesture(x, y) {
      if (!gesture) return;
      const dx = x - gesture.x;
      const dy = Math.abs(y - gesture.y);
      if (dx < -8 || dy > 16) { gesture = null; return; }
      gesture.ready = dx >= 16 && dx > dy * 1.5;
      // Commit the outward gesture while it is still inside this WebView.
      // On a second display the release may land in the output window, where
      // this page cannot receive mouseup/touchend.
      if (gesture.ready) endGesture();
    }
    function endGesture() {
      const open = gesture?.ready;
      gesture = null;
      if (open) openDialog();
    }
    slider.addEventListener("pointerdown", (event) => {
      if (event.isPrimary !== false && event.button === 0) beginGesture(event.clientX, event.clientY);
    });
    window.addEventListener("pointermove", (event) => moveGesture(event.clientX, event.clientY), true);
    window.addEventListener("pointerup", endGesture);
    window.addEventListener("pointercancel", () => { gesture = null; });
    // Keep mouse/touch support for WebViews whose native range drag omits
    // Pointer Events. Opening clears the gesture, so compatibility events
    // cannot open a second editor.
    slider.addEventListener("mousedown", (event) => {
      if (event.button === 0) beginGesture(event.clientX, event.clientY);
    });
    window.addEventListener("mousemove", (event) => moveGesture(event.clientX, event.clientY), true);
    window.addEventListener("mouseup", endGesture);
    slider.addEventListener("touchstart", (event) => {
      gesture = null;
      if (event.touches.length === 1) beginGesture(event.touches[0].clientX, event.touches[0].clientY);
    }, { passive: true });
    window.addEventListener("touchmove", (event) => {
      if (event.touches.length === 1) moveGesture(event.touches[0].clientX, event.touches[0].clientY);
      else gesture = null;
    }, { passive: true, capture: true });
    window.addEventListener("touchend", endGesture);
    window.addEventListener("touchcancel", () => { gesture = null; });
    window.addEventListener("blur", () => { gesture = null; });
    slider.addEventListener("keydown", (event) => {
      const step = event.shiftKey ? 10 : 1;
      const percent = getValue();
      const current = toPosition(percent);
      const next = {
        ArrowLeft: current - step, ArrowDown: current - step,
        ArrowRight: current + step, ArrowUp: current + step,
        PageDown: current - 10, PageUp: current + 10, Home: 0, End: 100,
      }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      if (percent === null && event.key !== "Home" && event.key !== "End") return;
      change(toPercent(next));
    });

    // Each client words a failed browser request itself; the engine's own text is English.
    const failureText = error => (globalThis.browserFailureMessage?.(error?.message) ?? error?.message)
      || t("player.volumeSaveFailed");
    const dialog = document.createElement("dialog");
    dialog.className = "volume-adjust-popover";
    dialog.tabIndex = -1;
    const isRemote = Boolean(slider.closest(".remote-setting-panel"));
    dialog.classList.toggle('is-remote-volume', isRemote);
    const stepClass = isRemote ? "ghost-button remote-step-button" : "toolbar-button ghost av-sync-step-button";
    const resetClass = isRemote ? "ghost-button remote-reset-button" : "toolbar-button ghost av-sync-reset-button";
    const inputClass = isRemote ? "remote-input-wrap" : "av-sync-input-wrap";
    // Four exact steps that take the slider's place in the buttons display.
    // Each press commits through the client's shared setter (onStep, or
    // onCommit), which updates the local value synchronously and merges
    // queued writes, so rapid presses step from the latest value and persist
    // only the final one. Mute follows the shared commit rule: a nonzero
    // result unmutes, 0 keeps the mute state.
    const stepGroup = document.createElement("div");
    stepGroup.className = "volume-inline-steps";
    stepGroup.setAttribute("role", "group");
    stepGroup.dataset.i18nAriaLabel = "player.volumeAdjust";
    wrap.after(stepGroup);
    const stepButtons = inlineSteps.map(([amount, key]) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = stepClass;
      button.dataset.volumeInlineStep = String(amount);
      button.dataset.i18nAriaLabel = key;
      button.dataset.i18nTitle = key;
      button.textContent = amount < 0 ? String(amount) : `+${amount}`;
      stepGroup.append(button);
      button.addEventListener("click", () => {
        const current = getValue();
        if (unavailable || current === null) return;
        const next = Math.max(0, Math.min(receiver ? 100 : 500, bounded(current) + amount));
        if (next === bounded(current)) return;
        if (!receiver) render(slider, value, next);
        Promise.resolve((onStep || onCommit)(next)).catch(() => {
          // The shared setter has rolled back and reported the error.
        }).finally(() => renderInlineSteps(getValue()));
        renderInlineSteps(getValue());
      });
      return button;
    });
    function renderInlineSteps(percent) {
      const limit = receiver ? 100 : 500;
      const current = percent === null || percent === undefined ? null : bounded(percent);
      for (const button of stepButtons) {
        button.disabled = unavailable || current === null
          || (Number(button.dataset.volumeInlineStep) < 0 ? current <= 0 : current >= limit);
      }
    }
    // The boost help names the gesture that this display offers.
    const boostHelp = () => receiver ? "mediaOutput.volumeReceiverHelp"
      : control.dataset.volumeDisplay === "buttons" ? "player.volumeBoostHelpButtons" : "player.volumeBoostHelp";
    function renderHelp() {
      if (!defaultHelp) return;
      defaultHelp.dataset.i18n = boostHelp();
      if (t) setText(defaultHelp, t(defaultHelp.dataset.i18n));
    }
    control.dataset.volumeDisplay = displayMode(isRemote);
    renderHelp();
    inlineStepRenderers.set(slider, renderInlineSteps);
    const statusLine = '<p class="automatic-volume-status" data-auto-status role="status"></p>';
    const pillClass = isRemote ? 'ghost-button settings-tool-button' : 'toolbar-button settings-tool-button cache-retry-current-button';
    dialog.innerHTML = `<form>
      <div class="volume-adjust-heading"><h2></h2><button type="button" class="rating-close" data-volume-close><svg class="close-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="m6 6 12 12M18 6 6 18" /></svg></button></div>
      <div class="volume-adjust-fields">
        <button type="button" class="${stepClass}" data-volume-step="-10">-10</button>
        <label class="${inputClass}"><input type="number" min="0" max="500" step="1" inputmode="numeric" required><span>%</span></label>
        <button type="button" class="${stepClass}" data-volume-step="10">+10</button>
      </div>
      <button type="button" class="${resetClass}" data-volume-reset></button>
      <section class="automatic-volume-section">
        <div class="automatic-volume-row ${isRemote ? 'remote-contextual-info-region' : ''}">
          <span data-auto-label></span>
          <span class="${isRemote ? 'info-trigger-wrap' : 'cache-advanced-info cache-contextual-info-region'}">
            <button type="button" class="${isRemote ? 'remote-info-button' : 'playback-contextual-info-button cache-advanced-info-button'}" data-auto-info aria-expanded="false" aria-describedby="${isRemote ? 'remote' : 'host'}-automatic-volume-help"><span class="contextual-info-glyph" aria-hidden="true">i</span></button>
            <span class="${isRemote ? 'remote-tooltip-bubble' : 'cache-advanced-tooltip'}" id="${isRemote ? 'remote' : 'host'}-automatic-volume-help" role="tooltip"></span>
          </span>
          <label class="automatic-volume-toggle cache-hires-field" hidden>
            <input type="checkbox" role="switch" data-auto-switch>
            <span class="cache-hires-switch" aria-hidden="true"><span class="cache-hires-switch-thumb"></span></span>
          </label>
          ${isRemote ? statusLine : ''}
        </div>
        <div class="automatic-volume-line" data-auto-state hidden>
          ${isRemote ? '' : statusLine}
          <button type="button" class="${pillClass}" data-auto-resume hidden></button>
          <button type="button" class="${pillClass}" data-auto-cancel hidden></button>
        </div>
        <div class="automatic-volume-line" data-auto-base hidden>
          <span data-auto-base-text></span>
          <button type="button" class="${pillClass}" data-auto-reference></button>
        </div>
      </section>
      <section class="volume-display-section">
        <label class="volume-display-row cache-preview-field">
          <span data-i18n="player.volumeButtons"></span>
          <input type="checkbox" role="switch" data-volume-display-switch>
          <span class="cache-preview-switch" aria-hidden="true"><span class="cache-preview-switch-thumb"></span></span>
        </label>
      </section>
      <p class="volume-adjust-error" role="alert" hidden></p>
    </form>`;
    document.body.append(dialog);
    const form = dialog.querySelector("form");
    const input = dialog.querySelector('input[type="number"]');
    const steps = [...dialog.querySelectorAll("[data-volume-step]")];
    const heading = dialog.querySelector("h2");
    const close = dialog.querySelector("[data-volume-close]");
    const reset = dialog.querySelector("[data-volume-reset]");
    const manualControls = [input, ...steps, reset];
    dialog.dataset.i18nAriaLabel = "player.volumeAdjust";
    dialog.querySelector("h2").dataset.i18n = "player.volumeAdjust";
    input.dataset.i18nAriaLabel = "player.volumeTag";
    close.dataset.i18nAriaLabel = "common.close";
    reset.dataset.i18n = "common.resetShort";
    if (isRemote) close.autofocus = true;
    const errorMessage = dialog.querySelector(".volume-adjust-error");
    const automaticSection = dialog.querySelector('.automatic-volume-section');
    const displaySwitch = dialog.querySelector('[data-volume-display-switch]');
    const displayLabel = dialog.querySelector('.volume-display-row [data-i18n]');
    displaySwitch.checked = control.dataset.volumeDisplay === "buttons";
    displaySwitch.addEventListener("change", () => {
      control.dataset.volumeDisplay = displaySwitch.checked ? "buttons" : "slider";
      try { localStorage.setItem(displayKey, control.dataset.volumeDisplay); } catch { /* The open page retains the choice. */ }
      gesture = null;
      renderHelp();
      position();
    });
    const autoSwitch = dialog.querySelector('[data-auto-switch]');
    const autoToggle = dialog.querySelector('.automatic-volume-toggle');
    const reference = dialog.querySelector('[data-auto-reference]');
    const resume = dialog.querySelector('[data-auto-resume]');
    const cancelAnalysis = dialog.querySelector('[data-auto-cancel]');
    const stateLine = dialog.querySelector('[data-auto-state]');
    const baseLine = dialog.querySelector('[data-auto-base]');
    const baseText = dialog.querySelector('[data-auto-base-text]');
    const autoStatus = dialog.querySelector('[data-auto-status]');
    const autoHelp = dialog.querySelector('[role="tooltip"]');
    const autoInfo = dialog.querySelector('[data-auto-info]');
    bindInfo?.(isRemote ? dialog.querySelector('.automatic-volume-row') : autoInfo.closest('.cache-advanced-info'));
    let autoBusy = false;
    let busy = false;
    let draftDirty = false;
    let closing = false;
    let songEpoch = 0;
    let uiLease = 0;
    let cancelBusy = false;
    let openingPosition = 0;
    let volumeStatus = "";
    let unknown = false;
    const inputValue = () => getValue() === null ? "" : String(bounded(getValue()));
    function recordAutomatic(event) {
      const automatic = getAutomatic?.();
      automaticEvents.push({
        at: Date.now(), event, remote: isRemote, checked: autoSwitch.checked,
        disabled: autoSwitch.disabled, busy: busy || autoBusy,
        enabled: automatic?.enabled === true,
        scanner_available: automatic?.scanner_available === true,
      });
      if (automaticEvents.length > 24) automaticEvents.shift();
    }
    dialog.addEventListener('pointerdown', event => {
      if (autoToggle.contains(event.target)) recordAutomatic('pointerdown');
    }, true);
    songResetHandlers.set(slider, (percent) => {
      songEpoch += 1;
      gesture = null;
      input.value = String(percent);
      draftDirty = false;
      reset.disabled = busy || manualResetDisabled(percent);
      refreshAutomatic(slider);
      errorMessage.hidden = true;
      render(slider, value, percent);
    });
    const position = () => {
      if (!dialog.open) return;
      const onSlider = isRemote && control.dataset.volumeDisplay === "slider";
      const anchor = (onSlider ? slider : value).getBoundingClientRect();
      const viewport = window.visualViewport;
      const width = viewport?.width || window.innerWidth;
      const height = viewport?.height || window.innerHeight;
      const left = viewport?.offsetLeft || 0;
      const top = viewport?.offsetTop || 0;
      const box = { width: dialog.offsetWidth, height: dialog.offsetHeight };
      const thumbX = anchor.left + 10 + Math.max(0, anchor.width - 20) * openingPosition / 100;
      const x = (onSlider ? thumbX + 20 : anchor.right) - box.width;
      let y = anchor.top - box.height - 8;
      if (isRemote && y < top + 12 && anchor.bottom + box.height + 8 <= top + height - 12) {
        y = anchor.bottom + 8;
      }
      dialog.style.left = `${Math.max(left + 12, Math.min(x, left + width - box.width - 12))}px`;
      dialog.style.top = `${Math.max(top + 12, Math.min(y, top + height - box.height - 12))}px`;
    };
    function dismiss() {
      if (busy || closing || !dialog.open) return;
      uiLease += 1;
      closeInfo?.();
      closing = true;
      dialog.classList.add("closing");
      const animations = dialog.getAnimations();
      Promise.allSettled(animations.map((animation) => animation.finished)).then(() => {
        dialog.close();
        dialog.classList.remove("closing");
        closing = false;
      });
    }
    function openDialog() {
      if (dialog.open || unavailable) return;
      uiLease += 1;
      openingPosition = toPosition(getValue());
      const phoneHost = ["android", "ios"].includes(document.documentElement.dataset.hostPlatform)
        && document.documentElement.dataset.hostLayout === "portrait";
      close.autofocus = isRemote || phoneHost;
      setText(heading, t("player.volumeAdjust"));
      dialog.setAttribute("aria-label", t("player.volumeAdjust"));
      input.setAttribute("aria-label", t("player.volumeTag"));
      close.setAttribute("aria-label", t("common.close"));
      setText(reset, t("common.resetShort"));
      setText(displayLabel, t("player.volumeButtons"));
      errorMessage.hidden = true;
      input.value = inputValue();
      draftDirty = false;
      reset.disabled = manualResetDisabled(bounded(getValue()));
      renderAutomatic();
      // showModal performs native autofocus before our anchored positioning.
      // Preserve the underlying sheet's scroll offset across that focus step.
      const scrollers = isRemote ? [...document.querySelectorAll('.playback-sheet-body')]
        .map(element => [element, element.scrollTop, element.scrollLeft]) : [];
      dialog.showModal();
      modal?.opened("volume");
      value.setAttribute("aria-expanded", "true");
      position();
      for (const [element, top, left] of scrollers) element.scrollTo({top, left, behavior: "instant"});
      // Opening the mobile editor should not immediately summon its keyboard.
      if (isRemote || phoneHost) close.focus({ preventScroll: true });
      else {
        input.focus({ preventScroll: true });
        input.select();
      }
    }
    value.addEventListener("click", openDialog);
    close.addEventListener("click", async () => {
      if (busy || closing) return;
      if (!unavailable && input.validity.valid && (getValue() === null || bounded(input.value) !== bounded(getValue()))) {
        await applyValue(bounded(input.value), close);
        if (!errorMessage.hidden) return;
      }
      dismiss();
    });
    dialog.addEventListener("keydown", (event) => {
      // Keep the parent playback sheet's Escape/Tab handlers below this dialog.
      event.stopPropagation();
      if (event.key === "Escape") {
        event.preventDefault();
        if (closeInfo?.()) return;
        dismiss();
      } else if (event.key === "Enter" && event.target === input) {
        event.preventDefault();
        applyInput();
      }
    });
    dialog.addEventListener("cancel", (event) => { event.preventDefault(); dismiss(); });
    dialog.addEventListener("close", () => {
      uiLease += 1;
      value.setAttribute("aria-expanded", "false");
      modal?.closed("volume");
    });
    // A page with a modal key dispatcher (Remote) routes Tab and Escape here
    // while this dialog is the top layer; it then runs before the keydown
    // listener above, which stays the owner on pages without one (Host).
    // The editor stays the top layer through its exit animation (closing), so
    // a quick second Escape cannot reach the playback sheet below it.
    modal?.register("volume", {
      rank: 12, native: true, isOpen: () => dialog.open, closing: () => closing,
      root: () => dialog, initialFocus: () => close,
      escape: () => { if (!closeInfo?.()) dismiss(); },
    });
    let backdropPressed = false;
    const trackBackdropPress = (event) => { backdropPressed = event.target === dialog; };
    dialog.addEventListener("mousedown", trackBackdropPress);
    dialog.addEventListener("touchstart", trackBackdropPress, { passive: true });
    dialog.addEventListener("click", (event) => {
      if (event.target !== dialog || !backdropPressed) return;
      backdropPressed = false;
      const box = dialog.getBoundingClientRect();
      if (event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom) dismiss();
    });
    // Keep a button click from first blurring/submitting the numeric draft.
    // The step/reset action applies its final value in one request.
    form.addEventListener("pointerdown", (event) => {
      if ((isRemote || document.activeElement === input) && event.target.closest("button")) event.preventDefault();
    });
    steps.forEach((button) => {
      button.addEventListener("click", () => {
        if (button.disabled || busy || closing) return;
        const current = input.validity.valid ? Number(input.value) : bounded(getValue());
        applyValue(bounded(current + Number(button.dataset.volumeStep)), button);
      });
    });
    reset.addEventListener("click", () => {
      if (!reset.disabled) applyValue(100, reset);
    });
    input.addEventListener("input", () => {
      draftDirty = true;
      renderAutomatic();
      if (!busy && !autoBusy) reset.disabled = unavailable || unknown
        || (input.validity.valid && Number(input.value) === 100 && manualResetDisabled(bounded(getValue())));
    });
    function applyInput() {
      if (!busy && !closing && form.reportValidity()) applyValue(bounded(input.value), input);
    }
    input.addEventListener("change", applyInput);
    form.addEventListener("submit", (event) => { event.preventDefault(); applyInput(); });
    async function applyValue(percent, activeControl) {
      if (unavailable || busy || closing) return;
      if (receiver) percent = Math.min(100, percent);
      input.value = String(percent);
      errorMessage.hidden = true;
      if (getValue() !== null && percent === bounded(getValue()) && (receiver || !(getAutomatic?.()?.enabled && getAutomatic?.()?.calibrated))) {
        // The value stands as it is: nothing is left to hand in on closing.
        draftDirty = false;
        renderAutomatic();
        reset.disabled = manualResetDisabled(percent);
        return;
      }
      busy = true;
      const requestEpoch = songEpoch;
      const controls = [...form.querySelectorAll("button, input")];
      const disabled = controls.map((element) => element.disabled);
      controls.forEach((element) => { element.disabled = true; });
      // Disabling the focused control must not send Escape/Tab to the sheet
      // underneath this modal while the write is in flight.
      dialog.focus({ preventScroll: true });
      activeControl.setAttribute("aria-busy", "true");
      try {
        const result = await onCommit(percent);
        if (result === false && requestEpoch === songEpoch) {
          errorMessage.textContent = t("player.volumeSaveFailed");
          errorMessage.hidden = false;
        }
      } catch (error) {
        // The setter rolls back; keep feedback inside the active modal too.
        if (requestEpoch === songEpoch) {
          errorMessage.textContent = failureText(error);
          errorMessage.hidden = false;
        }
      } finally {
        controls.forEach((element, index) => {
          element.disabled = disabled[index] || (unavailable && manualControls.includes(element));
        });
        activeControl.removeAttribute("aria-busy");
        busy = false;
        input.value = inputValue();
        draftDirty = false;
        renderAutomatic();
        reset.disabled = manualResetDisabled(bounded(getValue()));
        if (dialog.open && (document.activeElement === dialog || !dialog.contains(document.activeElement))) {
          (activeControl.disabled ? close : activeControl).focus({ preventScroll: true });
        }
        position();
      }
    }
    function manualResetDisabled(percent) {
      const automatic = getAutomatic?.();
      return unavailable || (receiver && getValue() === null)
        || (percent === 100 && (receiver || !(automatic?.enabled && automatic?.calibrated)));
    }
    function renderAutomatic() {
      if (dialog.open && !busy && !draftDirty) input.value = inputValue();
      if (!busy) {
        for (const step of steps) step.disabled = unavailable || unknown;
      }
      automaticSection.hidden = receiver;
      const automatic = getAutomatic?.() || { status: 'off', enabled: false, scanner_available: false };
      const host = automatic.host_controls === true && typeof onAutomatic === 'function';
      setText(dialog.querySelector('[data-auto-label]'), t('automaticVolume.title'));
      autoInfo.setAttribute('aria-label', t('automaticVolume.helpLabel'));
      const helpKey = isRemote ? ({off:'automaticVolume.remoteHelpOff', waiting_baseline:'automaticVolume.remoteHelpWaiting', unavailable:'automaticVolume.remoteHelpUnavailable'}[automatic.status] || 'automaticVolume.remoteHelp') : (automatic.scanner_available ? 'automaticVolume.hostHelp' : 'automaticVolume.hostHelpUnavailable');
      if (window.BilikaraHelpText) window.BilikaraHelpText.fill(autoHelp, t(helpKey));
      else setText(autoHelp, t(helpKey));
      autoToggle.hidden = !host;
      autoSwitch.checked = automatic.enabled === true;
      autoSwitch.disabled = unavailable || busy || autoBusy || (!automatic.scanner_available && !automatic.enabled);
      autoSwitch.setAttribute('aria-label', t('automaticVolume.title'));
      const status = automatic.status || 'off';
      autoStatus.dataset.status = status;
      baseLine.hidden = !host || !automatic.enabled;
      setText(reference, t(automatic.calibrated ? 'automaticVolume.update' : 'automaticVolume.reference'));
      const draft = dialog.open && draftDirty && input.value !== String(bounded(getValue()));
      reference.disabled = unavailable || busy || autoBusy || !automatic.can_reference || draft;
      const reason = draft ? "draft" : automatic.reference_reason;
      const explanation = !reason ? '' : reason === 'unavailable' && analysisReasons.has(automatic.analysis_reason)
        ? t(`automaticVolume.analysis.${automatic.analysis_reason}`) : t(reasonKeys[reason] || reasonKeys.unavailable);
      const labels = isRemote ? compactStatusKeys : statusKeys;
      const statusText = t(labels[status] || labels.off);
      reference.title = explanation || t(automatic.calibrated ? 'automaticVolume.updateHint' : 'automaticVolume.referenceHint');
      reference.setAttribute('aria-label', `${reference.textContent} · ${reference.title}`);
      autoStatus.id = `${isRemote ? 'remote' : 'host'}-automatic-volume-status`;
      baseText.id = `${autoStatus.id}-base`;
      reference.setAttribute('aria-describedby', baseText.id);
      // Remote has one line with a short state. On the Host every state stands beside
      // its own action: what this song does with Resume or Cancel, and the reference,
      // or why it cannot be set now, with the button that sets it. The switch already
      // says off and on.
      // Without a song the status is "analyzing" too; only the reason tells them apart.
      const analyzing = automatic.reference_reason === 'analyzing';
      const songState = !automatic.enabled ? '' : status === 'manual' ? statusText
        : analyzing ? t(statusKeys.analyzing) : [status, reason].includes('unavailable') ? explanation || statusText : '';
      const why = analyzing || reason === 'unavailable' ? '' : explanation;
      setText(baseText, why || t(automatic.calibrated ? 'automaticVolume.base' : 'automaticVolume.baseMissing'));
      stateLine.hidden = !host || !songState;
      setText(autoStatus, host ? songState : statusText);
      resume.hidden = !host || !automatic.enabled || !automatic.manual_override || !automatic.calibrated;
      setText(resume, t('automaticVolume.resume'));
      resume.disabled = unavailable || busy || autoBusy || !automatic.can_resume;
      cancelAnalysis.hidden = !host || !automatic.enabled || !analyzing;
      setText(cancelAnalysis, t('common.cancel'));
      cancelAnalysis.disabled = unavailable || busy || cancelBusy || !automatic.context;
      if (!busy && !autoBusy) reset.disabled = manualResetDisabled(bounded(getValue()));
      if (dialog.open) position();
    }
    automaticRenderers.set(slider, renderAutomatic);
    availabilityRenderers.set(slider, (nextUnavailable, output) => {
      const nextReceiver = receiverMode(output) || receiverReconnecting(output);
      const nextFailed = output?.volume_error === "cast_receiver_volume_failed";
      const nextUnknown = nextReceiver && getValue() === null;
      const nextStatus = receiverStatus(output, getValue());
      if (unavailable === nextUnavailable && receiver === nextReceiver && receiverFailed === nextFailed
        && volumeStatus === nextStatus && unknown === nextUnknown) return;
      const newFailure = nextFailed && !receiverFailed;
      const faultHelp = "mediaOutput.volumeReceiverFailed";
      if (newFailure && dialog.open) {
        errorMessage.dataset.i18n = faultHelp;
        setText(errorMessage, t(faultHelp));
        errorMessage.hidden = false;
      } else if (!nextFailed && errorMessage.dataset.i18n === faultHelp) {
        errorMessage.hidden = true;
        delete errorMessage.dataset.i18n;
      }
      unavailable = nextUnavailable;
      receiver = nextReceiver;
      receiverFailed = nextFailed;
      unknown = nextUnknown;
      volumeStatus = nextStatus;
      input.max = receiver ? "100" : "500";
      gesture = null;
      if (defaultHelp) {
        defaultHelp.hidden = unavailable || Boolean(volumeStatus);
        renderHelp();
      }
      if (networkHelp) {
        networkHelp.hidden = !unavailable && !volumeStatus;
        networkHelp.dataset.i18n = volumeStatus || (receiverFailed ? faultHelp : "mediaOutput.volumeUnavailable");
        setText(networkHelp, t(networkHelp.dataset.i18n));
      }
      for (const element of [slider, value, mute, ...stepButtons, ...manualControls].filter(Boolean)) {
        element.disabled = unavailable || (unknown && element === mute) || (dialog.contains(element) && busy);
        if (!networkHelp) continue;
        const ids = new Set((element.getAttribute("aria-describedby") || "").split(/\s+/).filter(Boolean));
        if (unavailable || volumeStatus) ids.add(networkHelp.id);
        else ids.delete(networkHelp.id);
        if (ids.size) element.setAttribute("aria-describedby", [...ids].join(" "));
        else element.removeAttribute("aria-describedby");
      }
      reset.disabled = busy || manualResetDisabled(bounded(getValue()));
      renderInlineSteps(getValue());
      renderAutomatic();
      return newFailure && !dialog.open;
    });
    async function automaticAction(action, control) {
      if (autoBusy || busy || closing || control.disabled) return;
      const automatic = getAutomatic?.();
      if (automatic?.host_controls !== true || !onAutomatic) return;
      const payload = action === 'enable'
        ? { action, enabled: autoSwitch.checked }
        : { action, context: automatic.context };
      if (action === 'enable') recordAutomatic('request');
      autoBusy = true;
      const lease = uiLease;
      const epoch = songEpoch;
      errorMessage.hidden = true;
      control.disabled = true;
      control.setAttribute('aria-busy', 'true');
      renderAutomatic();
      try {
        await onAutomatic(payload);
        if (action === 'enable') recordAutomatic('success');
      } catch (error) {
        if (action === 'enable') recordAutomatic('failure');
        if (dialog.open && !closing && lease === uiLease && epoch === songEpoch) {
          errorMessage.textContent = failureText(error);
          errorMessage.hidden = false;
        }
      } finally {
        control.removeAttribute('aria-busy');
        autoBusy = false;
        renderAutomatic();
        if (dialog.open && !closing && lease === uiLease && epoch === songEpoch
          && (document.activeElement === dialog || document.activeElement === control)) {
          (control.disabled ? close : control).focus({preventScroll:true});
        }
      }
    }
    cancelAnalysis.addEventListener('click', async () => {
      const automatic = getAutomatic?.();
      if (cancelAnalysis.disabled || cancelBusy || busy || closing || !onAutomatic || !automatic?.context) return;
      const lease = ++uiLease;
      cancelBusy = true;
      cancelAnalysis.disabled = true;
      cancelAnalysis.setAttribute('aria-busy', 'true');
      errorMessage.hidden = true;
      try {
        await onAutomatic({action: 'cancel', context: automatic.context, analysis_epoch: automatic.analysis_epoch});
      } catch (error) {
        if (dialog.open && !closing && lease === uiLease) {
          errorMessage.textContent = failureText(error);
          errorMessage.hidden = false;
        }
      } finally {
        cancelBusy = false;
        cancelAnalysis.removeAttribute('aria-busy');
        renderAutomatic();
      }
    });
    autoSwitch.addEventListener('change', () => {
      recordAutomatic('change');
      automaticAction('enable', autoSwitch);
    });
    reference.addEventListener('click', () => automaticAction('reference', reference));
    resume.addEventListener('click', () => automaticAction('resume', resume));
    renderAutomatic();
    window.addEventListener("resize", position);
    document.addEventListener("scroll", position, true);
    window.visualViewport?.addEventListener("resize", position);
    window.visualViewport?.addEventListener("scroll", position);
    render(slider, value, getValue());
  }

  globalThis.BilikaraVolumeControl = {
    bind, render, renderAvailability, networkVolumeUnavailable, receiverMode, receiverLevel, receiverConnection,
    receiverReconnecting,
    resetForSong, refreshAutomatic, toPosition, toPercent,
    getDiagnostics: () => automaticEvents.map(event => ({ ...event })) };
})();
