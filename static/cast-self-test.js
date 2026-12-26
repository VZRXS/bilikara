/* The compatibility test. Rust owns timing, generations and conclusions. */
(() => {
  "use strict";
  /** What a test found out about a receiver, in the names of the options:
      what does not work, or that everything does. Live delivery counts as
      working when any live picture arrived, as in Rust. */
  function findings(translate, receiver) {
    if (!receiver) return "";
    const failed = [
      ...(receiver.composited === false ? ["picture.transitions", "picture.composited"] : []),
      ...(receiver.live === false && receiver.composited !== true ? ["mode.live"] : []),
      ...(receiver.file === false ? ["mode.file"] : []),
    ].map(name => translate(`cast.${name}`));
    if (failed.length) return translate("cast.compatibility.receiver", { list: list(failed) });
    if (receiver.composited === true && (receiver.live === true || receiver.file === true)) return translate("cast.compatibility.all");
    return ["composited", "live", "file", "mp4"].some(name => typeof receiver[name] === "boolean") ? translate("cast.compatibility.unclear") : "";
  }
  const list = names => names.join(/^[ -~]*$/.test(names.join("")) ? ", " : "、");
  /** How fast this machine makes the composited picture, with advice. A phone
      answers with its chip and what its system says about the encoder. */
  function machine(translate, value) {
    if (!value) return translate("cast.machine.none");
    if ("chip" in value) {
      const fps = value.fps60 ? 60 : value.fps30 ? 30 : 0;
      return (value.chip ? translate("cast.machine.phone", { chip: value.chip }) : "")
        + (value.hardware !== false && fps ? translate(`cast.machine.${value.hardware ? "phoneEncoder" : "phoneEncoderUnsaid"}`, { fps }) : "")
        + translate(`cast.machine.${value.speed || "unknown"}`);
    }
    const kind = translate(`cast.machine.${/software/.test(value.encoder) ? "software" : "hardware"}`);
    const speed = (value.speed_milli / 1000).toFixed(1);
    // MPEG-2 has no higher picture rate to offer.
    const verdict = value.speed === "ample" && /mpeg2/.test(value.encoder) ? "enough" : value.speed;
    return `${translate("cast.machine.measured", { kind, height: value.height, fps: value.fps, speed })}${translate(`cast.machine.${verdict}`)}`;
  }
  function create(adapter) {
    const triggers = () => document.querySelectorAll("[data-cast-compatibility-test]");
    const labelText = key => adapter.translate(`cast.test.${key}`);
    const snapshot = () => adapter.snapshot()?.cast || {};
    const current = () => snapshot().self_test || {};
    const dialog = document.createElement("dialog");
    dialog.id = "cast-self-test";
    dialog.className = "selection-modal-card cast-self-test";
    dialog.setAttribute("aria-labelledby", "cast-test-title");
    // Static markup only; device text and diagnostic text use textContent.
    dialog.innerHTML = `<header class="selection-modal-head"><h2 id="cast-test-title" data-test-text="title"></h2><button type="button" class="banner-close" data-test-close data-i18n-aria-label="common.close"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 6 12 12M18 6 6 18" fill="none" stroke="currentColor" stroke-width="2"/></svg></button></header>
      <p data-test-intro data-test-text="intro"></p><label data-test-device-label><span data-test-text="target"></span><select class="confirm-source" data-test-device></select></label>
      <p data-test-retention hidden></p><p data-test-registration hidden></p><p data-test-room hidden></p><p data-test-status role="status" aria-live="polite" tabindex="-1"></p>
      <form id="cast-test-questions" data-test-questions hidden>
        <p data-test-countdown hidden><span data-test-countdown-text aria-hidden="true"></span><span data-test-countdown-live role="status" aria-live="polite" class="cast-test-announcement"></span></p>
        <fieldset data-answer="numbers"><legend data-test-text="numbers"></legend></fieldset>
        <fieldset data-answer="video"><legend data-test-text="video"></legend></fieldset>
        <fieldset data-answer="audio"><legend data-test-text="audio"></legend></fieldset>
        <fieldset data-answer="synchronized"><legend data-test-text="sync"></legend></fieldset>
      </form>
      <p data-test-result></p><p data-test-found hidden></p><p data-test-machine hidden></p><p data-test-platform hidden></p><pre data-test-summary data-copyable hidden></pre>
      <div data-test-handoff hidden><p data-test-text="handoffHint"></p><div class="cast-actions"><button type="button" class="toolbar-button" data-test-finish data-test-text="finish"></button><button type="button" class="next-button" data-test-continue data-test-text="continue"></button></div></div>
      <p data-test-export-status role="status" aria-live="polite"></p>
      <footer><button type="button" class="toolbar-button" data-test-cancel data-test-text="cancel"></button><button type="submit" form="cast-test-questions" class="next-button" data-test-submit data-test-text="submit" hidden></button><button type="button" class="toolbar-button" data-test-copy data-test-text="copy"></button><button type="button" class="toolbar-button" data-test-share data-test-text="share" hidden></button><button type="button" class="next-button" data-test-start data-test-text="start"></button><button type="button" class="next-button" data-test-save data-test-text="save"></button></footer>`;
    document.body.append(dialog);
    const el = selector => dialog.querySelector(selector);
    const buttons = new Set();
    const draft = {};
    let questionKey = "", opener = null;
    // What this page holds of one run; the next generation clears all of it.
    let shownGeneration, report = null, unreadable = false, exportStatus = "";
    let loadingReport = false;
    // What the last accepted start asked for, for a Host that does not say what it tested.
    let started = null;
    // Null is an answer: the search found no receiver, so the result belongs to the search alone.
    function testedDevice(test) {
      if (test.device_key !== undefined) return test.device_key || "";
      return started && started.generation === test.generation ? started.device : undefined;
    }
    // A result stays with its receiver: another one starts from nothing.
    function elsewhere(test) {
      const chosen = el("[data-test-device]").value, tested = testedDevice(test);
      return Boolean(!test.running && chosen && tested !== undefined && chosen !== tested);
    }
    const hasReport = test => Boolean(!test.running && test.report_available && !elsewhere(test));
    let countdownTimer = null, countdownBucket = null, lastRunning = false;
    function countdown() {
      const test = current();
      const active = dialog.open && test.running && test.question && Number.isFinite(test.question_deadline_ms);
      el('[data-test-countdown]').hidden = !active;
      if (!active) { clearInterval(countdownTimer); countdownTimer = null; countdownBucket = null; return; }
      const seconds = Math.max(0, Math.ceil((test.question_deadline_ms - Date.now()) / 1000));
      const text = labelText('remaining').replace('{seconds}', String(seconds));
      el('[data-test-countdown-text]').textContent = text;
      const bucket = seconds <= 5 ? (seconds === 0 ? 0 : 1) : Math.ceil(seconds / 15) + 1;
      if (bucket !== countdownBucket) { countdownBucket = bucket; el('[data-test-countdown-live]').textContent = text; }
      if (countdownTimer === null) countdownTimer = setInterval(countdown, 1000);
    }
    function errorText(error) {
      const key = `cast.error.${error.code || 'unknown'}`;
      const text = adapter.translate(key);
      return text === key ? adapter.translate('cast.error.unknown') : text;
    }
    // The composited picture carries large numbers, the second in another size.
    const seen = { both: ["normal", 2], one: ["normal", 1], broken: ["stuttering", null], none: ["black", null], unsure: ["uncertain", null] };
    const counting = test => test.cell === "composited";
    const asksSync = test => test.ask_sync && ["normal", "stuttering"].includes(draft.video);
    const choices = {
      numbers: Object.keys(seen),
      video: ["normal", "stuttering", "black", "unsupported", "uncertain"],
      audio: ["yes", "no", "uncertain"], synchronized: ["yes", "no", "uncertain"],
    };
    // The two yes-or-no questions answer in their own words.
    const asked = { audio: { yes: "soundYes", no: "soundNo" }, synchronized: { yes: "syncYes", no: "syncNo" } };
    for (const [field, values] of Object.entries(choices)) {
      for (const value of values) {
        const label = document.createElement("label"), input = document.createElement("input"), span = document.createElement("span");
        input.type = "radio"; input.name = `cast-test-${field}`; input.value = value;
        input.addEventListener("change", () => { draft[field] = value; render(); });
        span.dataset.testText = asked[field]?.[value] || value;
        label.append(input, span); el(`[data-answer="${field}"]`).append(label);
      }
    }
    function selectedPayload() {
      const key = el("[data-test-device]").value;
      return key ? { device_key: key } : {};
    }
    async function action(button, work) {
      if (button.disabled || buttons.has(button)) return;
      const disabled = button.disabled;
      buttons.add(button); button.disabled = true; button.setAttribute("aria-busy", "true"); render();
      try { await work(); }
      catch (error) { adapter.error(errorText(error)); }
      finally { buttons.delete(button); button.disabled = disabled; button.removeAttribute("aria-busy"); render(); }
    }
    async function post(actionName, payload = {}) {
      const value = await adapter.post(`/api/cast/self-test/${actionName}`, { generation: current().generation, ...payload });
      await adapter.refresh(); return value;
    }
    function close() { if (!current().running && !buttons.size) {
      dialog.close(); countdown();
      const target = [opener, document.getElementById('cast-close'), document.getElementById('cast-open'),
        document.getElementById('presentation-settings-toggle')]
        .find(node => node?.getClientRects().length && !node.disabled);
      target?.focus();
    } }
    function open(trigger, deviceKey) {
      if (trigger.disabled || adapter.selfTestAvailable?.() === false) return;
      opener = trigger;
      // A report that could not be read is asked for again.
      unreadable = false;
      render();
      if (!current().running && !buttons.size) el("[data-test-device]").value = deviceKey || snapshot().selected || "";
      render();
      dialog.inert = false; dialog.showModal(); countdown();
    }
    el("[data-test-device]").addEventListener("change", () => render());
    el("[data-test-close]").addEventListener("click", close);
    dialog.addEventListener("cancel", event => { event.preventDefault(); close(); });
    window.BilikaraExportGuard?.bindBackdropDismiss(dialog, () => true, close);
    el("[data-test-start]").addEventListener("click", event => action(event.currentTarget, async () => {
      const payload = selectedPayload();
      // Revoke the ordinary session but keep the prepared Pure K room for S2/S3.
      await adapter.closeExternalScreen(); await adapter.disconnect({ retain_room: true });
      // Refused, the last run and its result stay as they are. A start whose reply
      // was lost shows as a new generation, which clears them.
      const { generation } = current();
      exportStatus = "";
      await post("start", payload);
      started = { generation: generation + 1, device: payload.device_key || "" };
    }));
    el("[data-test-cancel]").addEventListener("click", event => action(event.currentTarget, () => post("cancel")));
    for (const [name, keep] of [['continue', true], ['finish', false]]) {
      el(`[data-test-${name}]`).addEventListener('click', event => action(event.currentTarget, () => post('handoff', { start_casting: keep })));
    }
    el("[data-test-questions]").addEventListener("submit", event => {
      event.preventDefault();
      const test = current(), cell = test.cell, question_id = test.question_id;
      const [video, numbers] = counting(test) ? seen[draft.numbers] : [draft.video, null];
      const answers = { video, audio: draft.audio || "unanswered", synchronized: asksSync(test) ? draft.synchronized || "uncertain" : "unanswered" };
      if (numbers !== null) answers.numbers = numbers;
      action(el("[data-test-submit]"), () => post("answer", { cell, question_id, answers }));
    });
    function exportReport(button, failure, work) {
      return action(button, async () => {
        const { generation } = current();
        exportStatus = "";
        render();
        let status = failure;
        try { status = await work(); } catch { /* Reported as the failure. */ }
        if (current().generation === generation) exportStatus = status;
      });
    }
    // The report to hand on, read again when this page holds none.
    async function currentReport() {
      const { generation } = current(), value = shownGeneration === generation && report || await adapter.getReport();
      if (current().generation !== generation || !hasReport(current())) throw new Error("stale");
      return value;
    }
    el("[data-test-copy]").addEventListener("click", event => exportReport(event.currentTarget, "copyFailed", async () => {
      const value = await currentReport();
      const text = `${value.text}\n\n${JSON.stringify({ diagnostics: value.diagnostics }, null, 2)}`;
      if (adapter.copyReport) await adapter.copyReport(text, dialog);
      else await navigator.clipboard.writeText(text);
      return "copied";
    }));
    el("[data-test-save]").addEventListener("click", event => exportReport(event.currentTarget, "saveFailed", async () => {
      const result = await adapter.saveReport();
      if (result === "cancelled") return "";
      if (result === null) {
        const value = await currentReport();
        const url = URL.createObjectURL(new Blob([JSON.stringify({ diagnostics: value.diagnostics, summary: value.text }, null, 2)], { type: "application/json" }));
        const link = document.createElement("a"); link.href = url; link.download = "bilikara-cast-self-test.json";
        dialog.append(link); link.click(); link.remove();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
        return "downloadStarted";
      }
      return "saved";
    }));
    el("[data-test-share]").addEventListener("click", event => exportReport(event.currentTarget, "shareFailed", async () => {
      const result = await adapter.shareReport(event.currentTarget);
      return result === "cancelled" ? "" : "shared";
    }));
    async function loadReport(generation) {
      loadingReport = true;
      try {
        const value = await adapter.getReport();
        if (current().generation === generation && !current().running) report = value;
      } catch (error) { unreadable = current().generation === generation; adapter.error(errorText(error)); }
      finally { loadingReport = false; render(); }
    }
    function render() {
      const test = current(), running = Boolean(test.running);
      if (test.generation !== shownGeneration) { shownGeneration = test.generation; report = null; unreadable = false; exportStatus = ""; }
      for (const trigger of triggers()) {
        trigger.hidden = adapter.selfTestAvailable?.() === false;
        trigger.disabled = Boolean(adapter.castBusy?.() || adapter.externalScreenChanging());
      }
      for (const node of dialog.querySelectorAll("[data-test-text]")) node.textContent = labelText(node.dataset.testText);
      el("[data-test-close]").setAttribute("aria-label", adapter.translate("common.close"));
      el("[data-test-close]").disabled = running || buttons.size > 0;
      const select = el("[data-test-device]");
      if (!running && !buttons.size) {
        const options = [{ device_key: "", label: labelText("discover") }, ...(snapshot().renderers || [])];
        const signature = JSON.stringify(options.map(d => [d.device_key, d.label]));
        if (select.dataset.options !== signature) {
          const old = select.value || snapshot().selected || "";
          select.replaceChildren(...options.map(device => new Option(device.label, device.device_key)));
          select.value = options.some(d => d.device_key === old) ? old : "";
          select.dataset.options = signature;
        }
      }
      select.disabled = running || buttons.size > 0;
      const other = elsewhere(test), available = hasReport(test);
      const shown = available && !buttons.has(el("[data-test-start]")) ? report : null;
      el("[data-test-device-label]").hidden = running;
      // What matters before the start gives its place to the question.
      el("[data-test-intro]").hidden = running;
      const answering = Boolean(running && test.question);
      const device = (snapshot().renderers || []).find(renderer => renderer.device_key === select.value);
      el("[data-test-retention]").textContent = labelText(device?.preferences_persisted === false ? "thisRun" : "retained");
      // Nothing was kept of the test just done: an inconclusive one, or one that could not be saved.
      el("[data-test-retention]").hidden = running || !device
        || available && device.preferences_persisted !== false && test.preferences_persisted === false;
      el("[data-test-registration]").hidden = answering || other || !test.registration_attempted;
      el("[data-test-registration]").textContent = labelText(test.registered ? "registered" : "unregistered");
      // The prepared Pure K room was not the selected device; never imply it was tested.
      el("[data-test-room]").hidden = other || !test.purek_room_unmatched;
      el("[data-test-room]").textContent = test.purek_room_unmatched ? labelText("roomUnmatched") : "";
      // A report without a stage is of a start this machine refused, for every receiver while the error shows.
      const refused = Boolean(!running && test.report_available && test.stage === null && (!other || snapshot().error_code));
      el("[data-test-status]").textContent = running ? `${labelText(`stage.${test.stage || "s0"}`)}${test.cell ? ` · ${labelText(`cell.${test.cell}`)}` : ""}` : labelText(refused ? "notStarted" : available ? "complete" : "ready");
      el("[data-test-status]").hidden = running && test.handoff_available;
      const key = `${test.generation}:${test.cell}:${test.question_id}`;
      if (key !== questionKey) {
        questionKey = key;
        for (const field of Object.keys(choices)) delete draft[field];
        for (const input of dialog.querySelectorAll("input[type=radio]")) input.checked = false;
        countdownBucket = null;
      }
      el("[data-test-questions]").hidden = !answering;
      el('[data-test-handoff]').hidden = !running || !test.handoff_available;
      for (const name of ['continue', 'finish']) el(`[data-test-${name}]`).disabled = buttons.size > 0;
      const counts = counting(test);
      el('[data-answer="numbers"]').hidden = !counts;
      el('[data-answer="video"]').hidden = counts;
      el('[data-answer="audio"]').hidden = counts && test.silent === true;
      // With a single number there is no second one to miss.
      el('[data-answer="numbers"] [value="both"]').parentElement.hidden = !(test.numbers > 1);
      el('[data-answer="synchronized"]').hidden = !asksSync(test);
      const answered = counts ? draft.numbers && (draft.audio || test.silent) : draft.video && draft.audio;
      el("[data-test-submit]").hidden = !running || !test.question;
      el("[data-test-submit]").disabled = !answered || !test.question;
      el("[data-test-cancel]").hidden = !running || test.handoff_available;
      el("footer").hidden = running && test.handoff_available;
      el("[data-test-start]").hidden = running;
      el("[data-test-start]").disabled = running || buttons.size > 0;
      el("[data-test-start]").className = available ? 'toolbar-button' : 'next-button';
      el("[data-test-start]").dataset.testText = available ? 'retest' : 'start';
      el("[data-test-start]").textContent = labelText(available ? 'retest' : 'start');
      for (const name of ["copy", "save", "share"]) { el(`[data-test-${name}]`).hidden = !available || test.handoff_available || (name !== "copy" && typeof adapter[`${name}Report`] !== "function"); el(`[data-test-${name}]`).disabled = running || loadingReport || buttons.size > 0; }
      for (const button of buttons) { button.disabled = true; if (button.dataset.testText) button.textContent = adapter.translate("cast.working"); }
      if (test.report_available && !running && !report && !unreadable && !loadingReport && !buttons.size) void loadReport(test.generation);
      const row = shown?.diagnostics?.cast_self_test?.conclusion?.decision_row;
      el("[data-test-result]").textContent = shown ? labelText(row ? `result.${row}` : "inconclusive") : "";
      const found = findings(adapter.translate, shown?.diagnostics?.cast_self_test?.receiver);
      el("[data-test-found]").textContent = found;
      el("[data-test-found]").hidden = !found;
      const measured = shown?.diagnostics?.cast_self_test?.environment?.machine;
      el("[data-test-machine]").textContent = measured ? machine(adapter.translate, measured) : "";
      el("[data-test-machine]").hidden = !measured;
      const cells = shown?.diagnostics?.cast_self_test?.cells || [];
      const unavailable = cells.filter(cell => cell.skip_reason === 'platform_unavailable');
      const platformMessages = unavailable.map(cell => `${labelText(`cell.${cell.cell}`)}: ${labelText('platformUnavailable')}`);
      if (cells.length && cells.every(cell => ["no_cached_song", "sample_unavailable"].includes(cell.skip_reason))) {
        platformMessages.push(labelText("noTestMedia"));
      }
      const cast = snapshot();
      if (cast.error_code) platformMessages.push(errorText({code: cast.error_code}));
      if (['cellular_default', 'wifi_unvalidated', 'vpn_active', 'multicast_unavailable', 'battery_restricted'].includes(cast.network_hint)) {
        platformMessages.push(adapter.translate(`cast.network.${cast.network_hint}`));
      }
      el('[data-test-platform]').hidden = !platformMessages.length;
      el('[data-test-platform]').textContent = platformMessages.join(' · ');
      el("[data-test-summary]").hidden = !shown;
      el("[data-test-summary]").textContent = shown?.text || "";
      const exportMessage = exportStatus && !other ? labelText(exportStatus) : "";
      const exportNotice = el("[data-test-export-status]");
      if (exportNotice.textContent !== exportMessage) exportNotice.textContent = exportMessage;
      if (running && !lastRunning && dialog.open) {
        el(test.handoff_available ? "[data-test-continue]" : "[data-test-status]").focus();
      }
      lastRunning = running;
      countdown();
    }
    render();
    return { render, open, busy: () => buttons.size > 0 };
  }
  globalThis.BilikaraCastSelfTest = { create, findings, list, machine };
})();
