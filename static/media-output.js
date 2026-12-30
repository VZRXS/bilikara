// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Shared Host/local/public Remote component. Rust owns selection and transport.
(() => {
  "use strict";
  const instances = new WeakMap();
  let pending = false;
  let nextHelpId = 0;
  // What the Host's player page says: the state only when it needs attention.
  // What stopped the output or gave the screen to somebody else, for one toast.
  let trouble = {key:"",text:""};
  const refresh = () => document.querySelectorAll("[data-media-output]").forEach(root => instances.get(root)?.refresh());
  const text = (node, value) => { if (node.textContent !== value) node.textContent = value; };
  const fillHelp = (node, value) => { if (window.BilikaraHelpText) window.BilikaraHelpText.fill(node, value); else text(node, value); };
  const selected = data => ["cast","native"].includes(data?.media_output?.target);
  // Pure K room handoff: present only while output is on. Anything but
  // "active" holds bilikara's playback controls (Rust owns the state).
  const HANDOFF_STATES = ["active","yielding","yielded","foreign","resuming"];
  const handoffOf = data => {
    const handoff = selected(data) ? data?.media_output?.room_handoff : null;
    return handoff && HANDOFF_STATES.includes(handoff.state) ? handoff : null;
  };
  const handoffHeld = data => Boolean(handoffOf(data)) && handoffOf(data).state !== "active";
  // Only L1 (live, or regenerated files) and the composited L2 render pitch,
  // delay and track. Otherwise the receiver gets the sound as it is: says why.
  const dspUnavailable = output => output?.target==="cast"&&!["L1","L2"].includes(output.pipeline_level)
    ? output.pipeline_reason==="long_gop"?"mediaOutput.dspUnavailableSource":"mediaOutput.dspUnavailable" : "";
  const HANDOFF_ERRORS = ["purek_authorization","cast_identity_changed","cast_network","cast_no_media","cast_resume_failed"];
  const HANDOFF_REQUEST_ERRORS = ["cast_handoff_stale","cast_handoff_busy","cast_yielded"];
  const SNAPSHOT_WAIT_MS = 15000;
  function create(root, options) {
    root.classList.add("media-output-card");
    const modeId = `media-output-mode-${++nextHelpId}`;
    const heading = options.host?'<span class="media-output-heading"></span>':'<p class="media-output-heading panel-tag"></p>';
    root.innerHTML = heading+'<span class="media-output-status" role="status"></span><p class="media-output-note"></p><label class="cache-preview-field media-output-targets"><span>DLNA</span><input type="checkbox" role="switch" class="media-output-toggle" /><span class="cache-preview-switch" aria-hidden="true"><span class="cache-preview-switch-thumb"></span></span></label><button type="button" class="toolbar-button cache-retry-current-button settings-tool-button media-output-retry" hidden></button><div class="media-output-mode '+(options.host?"cache":"remote")+'-contextual-info-region"><label for="'+modeId+'"></label><span class="'+(options.host?"cache-advanced-info":"info-trigger-wrap")+'"><button type="button" class="media-output-help '+(options.host?"cache-advanced-info-button":"remote-info-button")+' media-output-mode-help" aria-expanded="false" aria-describedby="'+modeId+'-help"><span class="contextual-info-glyph" aria-hidden="true">i</span></button><span class="media-output-mode-text '+(options.host?"cache-advanced-tooltip":"remote-tooltip-bubble")+'" id="'+modeId+'-help" role="tooltip"'+(options.host?' popover="manual"':"")+'></span></span><span class="runtime-settings-select-shell"><select class="runtime-settings-select" id="'+modeId+'"><option value="splice"></option><option value="gradual"></option></select></span></div><p class="media-output-error" role="alert" hidden></p>';
    const find = s => root.querySelector(s);
    const nodes = {heading:find(".media-output-heading"),status:find(".media-output-status"),note:find(".media-output-note"),targets:find(".media-output-targets"),toggle:find(".media-output-toggle"),retry:find(".media-output-retry"),mode:find(".media-output-mode"),select:find("select"),modeHelp:find(".media-output-mode-help"),modeText:find(".media-output-mode-text"),error:find(".media-output-error")};
    nodes.pipeline=document.createElement("button");nodes.pipeline.type="button";
    nodes.pipeline.className="toolbar-button cache-retry-current-button settings-tool-button media-output-pipeline-test";nodes.pipeline.hidden=true;
    root.append(nodes.pipeline);
    // Yield / resume. Host cast groups get the explicit actions; Remote only
    // describes the state.
    const handoffActions = options.host && ["settings","room"].includes(root.dataset.mediaOutput);
    nodes.handoff=document.createElement("div");nodes.handoff.className="media-output-handoff";nodes.handoff.hidden=true;
    nodes.handoffStatus=document.createElement("span");nodes.handoffStatus.className="media-output-handoff-status";
    nodes.handoffStatus.setAttribute("role","status");
    nodes.handoff.append(nodes.handoffStatus);
    if(handoffActions){
      nodes.handoffError=document.createElement("p");nodes.handoffError.className="media-output-handoff-error";nodes.handoffError.hidden=true;
      const actions=document.createElement("div");actions.className="media-output-handoff-actions";
      const action=(name)=>{const button=document.createElement("button");button.type="button";
        button.className=`toolbar-button cache-retry-current-button settings-tool-button media-output-${name}`;button.hidden=true;actions.append(button);return button;};
      nodes.yield=action("yield");nodes.resume=action("resume");nodes.rescan=action("rescan");nodes.handoffActions=actions;
      nodes.handoff.append(nodes.handoffError,actions);
    }
    const header = document.createElement("div"), help = document.createElement("span");
    const helpId = `media-output-help-${++nextHelpId}`;
    header.className = `media-output-header ${options.host?"cache":"remote"}-contextual-info-region`;
    if(!options.host)header.classList.add("remote-setting-header");
    help.className = options.host?"cache-advanced-info":"info-trigger-wrap";
    help.innerHTML = `<button type="button" class="media-output-help ${options.host?"cache-advanced-info-button":"remote-info-button"}" aria-expanded="false" aria-describedby="${helpId}"><span class="contextual-info-glyph" aria-hidden="true">i</span></button><span class="media-output-details ${options.host?"cache-advanced-tooltip":"remote-tooltip-bubble"}" id="${helpId}" role="tooltip"></span>`;
    nodes.help = help.querySelector("button");
    const details = help.querySelector("[role=tooltip]");
    // Receiver capabilities and a composited fallback, below the note.
    nodes.capabilities=document.createElement("span");nodes.capabilities.className="media-output-capabilities";
    nodes.capabilities.hidden=true;
    details.append(nodes.note,nodes.capabilities,nodes.error);
    nodes.error.removeAttribute("role");
    const title = document.createElement("div");title.className="media-output-title";
    const sharedHelpId = {settings:"cast-info",room:"cast-dialog-info"}[root.dataset.mediaOutput];
    const sharedHelp = options.host && sharedHelpId && document.getElementById(sharedHelpId);
    nodes.sharedHelp=Boolean(sharedHelp);
    if(sharedHelp){
      if(sharedHelp.hasAttribute("data-i18n")){
        const intro=document.createElement("span");intro.dataset.i18n=sharedHelp.dataset.i18n;if(window.BilikaraHelpText)window.BilikaraHelpText.fill(intro,options.t(intro.dataset.i18n));else intro.textContent=sharedHelp.textContent;
        sharedHelp.removeAttribute("data-i18n");sharedHelp.replaceChildren(intro);
      }
      sharedHelp.append(nodes.note,nodes.capabilities,nodes.error);
      nodes.help=sharedHelp.parentElement.querySelector("button");
      title.append(nodes.heading,nodes.status);
    }else title.append(nodes.heading,help,nodes.status);
    root.prepend(header);header.append(title,nodes.retry,nodes.targets);
    if(options.host&&root.dataset.mediaOutput==="settings"){
      // The section around it is already named "Casting".
      nodes.heading.hidden=true;
      nodes.addDevice=document.getElementById("cast-open");
      // The menu's heading holds the switch and the state, as the external
      // screen's does. Checking this machine is a setting.
      document.querySelector("#cast-settings .cast-heading")?.append(nodes.targets);
      // How a delay is applied stands with the connected device's other options.
      nodes.mode.remove();
      nodes.connection=document.getElementById("ktv-host-room-status");
      nodes.connection?.after(nodes.status);
      document.getElementById("cast-pipeline-row")?.append(nodes.pipeline);
    }
    // The menu holds the switch and the settings; the dialog keeps what a room
    // or a failed output needs.
    if(options.host&&root.dataset.mediaOutput==="room")for(const node of [title,nodes.targets,nodes.mode,nodes.pipeline])node.remove();
    // Its own row directly below the header (title, switch and tools).
    root.insertBefore(nodes.handoff,header.nextElementSibling??null);
    options.bindHelp?.(header);
    options.bindHelp?.(nodes.mode);
    let current = null, errorKey = "", errorContext = "", actionEpoch = 0, acting = null, handoffWatch = null, handoffFocus = null;
    // Progress, latency and unrelated snapshot revisions do not retire a failure.
    const context = data => JSON.stringify(["target","requested_target","status","authorized","available","offset_mode","last_error"].map(key=>data?.media_output?.[key]));
    const visible = () => root.getClientRects().length > 0 && getComputedStyle(root).visibility !== "hidden";
    const clearError = () => { errorKey = ""; errorContext = ""; visibilityObserver.disconnect(); };
    // Observe only while an action/error belongs to this visible group. Navigation
    // can hide an ancestor without another state snapshot (including modal close).
    const visibilityObserver = new MutationObserver(() => {
      if (!visible()) { actionEpoch++; clearError(); render(current); }
    });
    function watchVisibility() {
      for (let node=root;node;node=node.parentElement) visibilityObserver.observe(node,{attributes:true,attributeFilter:["hidden","class","style"]});
    }
    async function act(control, work) {
      if (pending || control.disabled) return;
      clearError(); const epoch=++actionEpoch; watchVisibility();
      pending = true; acting = control; control.setAttribute("aria-busy", "true");
      const disabled = control.disabled; control.disabled = true; refresh(); options.onBusy?.();
      try { await work(); clearError(); }
      catch (error) {
        const unavailable = control === nodes.pipeline ? "mediaOutput.standaloneUnavailable" : "mediaOutput.backendUnavailable";
        const key = error?.outputKey || (error?.code==="cast_output_backend_unavailable"?unavailable:"ktv.error.failed");
        if(epoch===actionEpoch&&visible()){errorKey=key;errorContext=context(current);}
        else clearError();
        options.onError?.(options.t(key), key, error?.code);
      }
      finally { pending = false; acting = null; control.disabled = disabled; control.removeAttribute("aria-busy"); refresh(); options.onBusy?.(); }
    }
    const post = async body => {
      const response = await options.request("/api/player/output", body);
      options.accept?.(response);
    };
    const start = async (target=current?.media_output?.authorized?"cast":"native") => {
      if(target==="cast")await options.beforeNetwork?.();
      else if(current?.media_output?.available&&(!window.BilikaraNativeOutput||window.BilikaraNativeOutput.decoderKind()==='unavailable'))throw {outputKey:'mediaOutput.decoderUnavailable'};
      await post({target,experimental:true});
    };
    // After acceptance the state comes from snapshots, not the reply. The wait
    // belongs to this request: it starts before the POST (a snapshot may beat
    // the reply). Progress is a change of this room's handoff state or error,
    // of the handoff binding revision (Rust moves it on acceptance and on each
    // result, so a repeated identical failure still counts even when the
    // resuming frame was never seen), or a different connection/room.
    // Unrelated snapshot or session revisions do not count.
    const handoffMark = data => {
      const handoff = handoffOf(data), binding = data?.cast?.handoff_binding;
      return JSON.stringify([handoff?.state ?? null, handoff?.error_code ?? null, binding?.connection_id ?? null,
        binding?.room_generation ?? null, binding?.revision ?? null]);
    };
    const handoffRequest = async route => {
      const watch = {mark: handoffMark(current), progressed: false, wake: null};
      handoffWatch = watch;
      try {
        let response;
        const sent = JSON.stringify(current?.cast?.handoff_binding ?? null);
        try { response = await options.request(route, current?.cast?.handoff_binding || {}); }
        catch (error) {
          const code = error?.code || "";
          let key = HANDOFF_REQUEST_ERRORS.includes(code) ? `cast.handoff.request.${code}`
            : code === "cast_no_media" ? "cast.handoff.error.cast_no_media"
            : error?.status === 403 ? "cast.handoff.request.forbidden" : "ktv.error.failed";
          if (code === "cast_handoff_stale") {
            // «Refreshed» only once a newer binding was actually accepted.
            try { await options.refresh?.(); } catch { /* Reported below. */ }
            if (JSON.stringify(current?.cast?.handoff_binding ?? null) === sent) key = "cast.handoff.request.stale_failed";
          }
          throw {outputKey: key, code};
        }
        if (response?.accepted !== true) throw {outputKey: "ktv.error.failed"};
        if (!watch.progressed) await new Promise(resolve => { watch.wake = resolve; setTimeout(resolve, SNAPSHOT_WAIT_MS); });
        if (watch.progressed) return;
        // Nothing arrived: reread once, never resubmit the old binding.
        try { await options.refresh?.(); } catch { /* Reported below. */ }
        if (!watch.progressed) throw {outputKey: "cast.handoff.request.unconfirmed"};
      } finally { if (handoffWatch === watch) handoffWatch = null; }
    };
    // Keyboard focus on a handoff action follows the action that replaces it,
    // unless the user has moved elsewhere.
    nodes.handoff.addEventListener("focusin", event => { if (event.target.matches?.("button")) handoffFocus = event.target; });
    document.addEventListener?.("focusin", event => { if (!nodes.handoff.contains(event.target)) handoffFocus = null; });
    document.addEventListener?.("pointerdown", event => { if (!nodes.handoff.contains(event.target)) handoffFocus = null; }, true);
    const restoreHandoffFocus = () => {
      if (!handoffFocus || !nodes.yield || !visible()) return;
      const active = document.activeElement;
      const lost = !active || active === document.body || nodes.handoff.contains(active) && (active.hidden || active.disabled);
      if (!lost) return;
      const next = [nodes.resume, nodes.yield, nodes.rescan].find(node => node !== active && !node.hidden && !node.disabled);
      next?.focus({preventScroll: true});
    };
    nodes.yield?.addEventListener("click", () => act(nodes.yield, () => handoffRequest("/api/cast/yield")));
    nodes.resume?.addEventListener("click", () => act(nodes.resume, () => handoffRequest("/api/cast/resume")));
    // Reuse the existing scan/management dialog; Disconnect lives there.
    nodes.rescan?.addEventListener("click", () => options.openManagement?.());
    nodes.toggle.addEventListener("change", () => {
      const enabled=nodes.toggle.checked;
      if(pending||nodes.toggle.disabled){refresh();return;}
      act(nodes.toggle,()=>enabled?start():post({target:"local"}));
    });
    nodes.retry.addEventListener("click", () => act(nodes.retry,start));
    let decoderBackend, decoderAvailable=false;
    const canDecode = () => {
      // Decoder support is stable for a loaded adapter; avoid creating probe
      // video elements on progress snapshots. Recheck if the adapter is replaced.
      if(decoderBackend!==window.BilikaraNativeOutput){
        decoderBackend=window.BilikaraNativeOutput;
        decoderAvailable=["native","mse"].includes(decoderBackend?.decoderKind?.());
      }
      return decoderAvailable;
    };
    const settingsGroup=options.host&&root.dataset.mediaOutput==="settings";
    const standalone=()=>settingsGroup&&current?.media_output?.target==="native";
    const canTestPipeline = () => settingsGroup&&current?.media_output?.can_manage
      &&current.media_output.available&&!current.media_output.authorized&&!selected(current)&&canDecode();
    nodes.pipeline.addEventListener("click",()=>{
      if(standalone())act(nodes.pipeline,()=>post({target:"local"}));
      else if(canTestPipeline())act(nodes.pipeline,()=>start("native"));
    });
    nodes.select.addEventListener("change", () => {const mode=nodes.select.value;act(nodes.select, () => post({offset_mode:mode}));});
    // "TV capabilities · MPEG-TS ✓ · H.264 ?", what the picture lacks, and
    // why a composited picture fell back to pure media.
    function renderCapabilities(output, network, t) {
      const caps = network ? output.receiver_capabilities : null, lines = [];
      if (network && ["file", "live"].includes(output.delivery_mode)) {
        const fallback = ["auto_fallback_rejected", "auto_fallback_no_request", "auto_fallback_unsupported"].includes(output.delivery_reason);
        lines.push(fallback ? t("cast.deliveryFallback") : `${t("cast.delivery")} · ${t(`cast.mode.${output.delivery_mode}`)}`);
      }
      if (caps?.declared) {
        const mark = value => value === "yes" ? "✓" : value === "no" ? "✗" : "?";
        const names = ["ts","h264","mpeg2","mp4","live"];
        lines.push([t("cast.capability.title"), ...names.map(key => `${t(`cast.capability.${key}`)} ${mark(caps.declared[key])}`)].join(" · "));
        const missing = caps.missing?.[["composited", "transitions"].includes(output.picture) ? "composited" : "pure"] || [];
        if (missing.length) lines.push(t("cast.capability.missing").replace("{list}", missing.map(key => t(`cast.capability.${key}`)).join(" / ")));
      }
      if (network && output.composite_reason) {
        const key = `cast.compositeRefused.${output.composite_reason}`, message = t(key);
        lines.push(message === key ? output.composite_reason : message);
      }
      nodes.capabilities.hidden = !lines.length;
      text(nodes.capabilities, lines.join("\n"));
    }
    const setBusy = (node, busy) => { if (busy) node.setAttribute("aria-busy", "true"); else node.removeAttribute("aria-busy"); };
    function renderHandoff(output, handoff, host, t) {
      const state = handoff?.state, transitioning = ["yielding","resuming"].includes(state);
      const statusKey = !handoff || state === "active" ? ""
        : options.host || ["yielded","foreign"].includes(state) ? `cast.handoff.state.${state}` : "";
      nodes.handoffStatus.hidden = !statusKey;
      text(nodes.handoffStatus, statusKey ? t(statusKey) : "");
      let visible = Boolean(statusKey);
      if (nodes.yield) {
        const code = handoff?.error_code;
        const errorKey = host && code && state !== "active" ? `cast.handoff.error.${HANDOFF_ERRORS.includes(code) ? code : "cast_resume_failed"}` : "";
        nodes.handoffError.hidden = !errorKey;
        text(nodes.handoffError, errorKey ? t(errorKey) : "");
        // Foreign media only pauses bilikara: the Host may confirm the yield
        // or take playback back, each by its own capability.
        nodes.yield.hidden = !host || !["active","yielding","foreign"].includes(state);
        nodes.yield.disabled = pending || output.busy || transitioning || !handoff?.can_yield;
        setBusy(nodes.yield, acting === nodes.yield || state === "yielding");
        text(nodes.yield, t(nodes.yield.hasAttribute("aria-busy") ? "mediaOutput.working" : "cast.handoff.yield"));
        nodes.resume.hidden = !host || !["yielded","foreign","resuming"].includes(state);
        nodes.resume.disabled = pending || output.busy || transitioning || !handoff?.can_resume;
        setBusy(nodes.resume, acting === nodes.resume || state === "resuming");
        text(nodes.resume, t(nodes.resume.hasAttribute("aria-busy") ? "mediaOutput.working" : "cast.handoff.resume"));
        nodes.rescan.hidden = !host || code !== "purek_authorization" || state === "active" || root.dataset.mediaOutput === "room";
        text(nodes.rescan, t("cast.handoff.rescan"));
        nodes.handoffActions.hidden = nodes.yield.hidden && nodes.resume.hidden && nodes.rescan.hidden;
        visible = visible || Boolean(errorKey) || !nodes.handoffActions.hidden;
      }
      nodes.handoff.hidden = !visible;
    }
    function render(data) {
      if (handoffWatch && !handoffWatch.progressed && handoffMark(data) !== handoffWatch.mark) {
        handoffWatch.progressed = true; handoffWatch.wake?.();
      }
      if(errorKey&&errorContext!==context(data))clearError();
      current = data;
      const output = data?.media_output, network = selected(data), t = options.t;
      const waiting = output?.requested_target==="cast" && output.authorized && output.status==="waiting";
      const receiverReconnecting = !options.host && output?.receiver_volume?.reconnecting === true;
      root.hidden = !output || (!network && !waiting && !receiverReconnecting && !options.host && !lossText(data,t,false));
      if (root.hidden) { actionEpoch++; clearError(); if (nodes.connection) trouble = {key:"",text:""}; return; }
      const host = options.host && output.can_manage, noDevice = !output.authorized;
      const handoff = handoffOf(data), held = handoffHeld(data);
      renderHandoff(output, handoff, host, t);
      restoreHandoffFocus();
      if(nodes.addDevice){
        if(noDevice)nodes.addDevice.setAttribute("data-media-output-add-device","");
        else nodes.addDevice.removeAttribute("data-media-output-add-device");
      }
      const phase = network || ["unsupported","error","probing","unverified","waiting"].includes(output.status) ? output.status : noDevice ? "notConnected" : "authorized";
      text(nodes.heading, t("mediaOutput.title"));
      nodes.help.setAttribute("aria-label",t("common.moreInfo"));
      text(nodes.status, t(`mediaOutput.status.${["local","notConnected","authorized","probing","unverified","ready","unsupported","starting","streaming","paused","pausing","stopping","waiting","error","stopped"].includes(phase)?phase:"stopped"}`));
      if(waiting && ["song","cache","cache_failed"].includes(output.waiting_reason))
        text(nodes.status,t(`cast.waiting.${output.waiting_reason}`));
      // File delivery: delay/pitch edits wait for a regenerated file.
      if(network && output.file_regenerating)text(nodes.status,t("mediaOutput.fileRegenerating"));
      // The help of the menu and of the device dialog already says how to connect.
      nodes.note.hidden = nodes.sharedHelp && noDevice && output.available && canDecode();
      fillHelp(nodes.note, t(output.target==="native" ? "mediaOutput.standaloneHint" : network ? (Number.isFinite(output.measured_adjust_latency_ms)?"mediaOutput.experimentalHintMeasured":"mediaOutput.experimentalHint") : !output.available ? "mediaOutput.backendUnavailable" : noDevice ? (canDecode()?"cast.help":"mediaOutput.decoderUnavailable") : phase==="unverified" ? "cast.output.unverified" : "mediaOutput.chooseHint"));
      renderCapabilities(output, network, t);
      const localTest=standalone(), nativePreview=output.target==="native";
      if(localTest && phase==="streaming")text(nodes.status,t("mediaOutput.pipelinePreview"));
      if(nativePreview && phase==="error")text(nodes.status,t("mediaOutput.pipelineInterrupted"));
      nodes.pipeline.hidden=!host||(!localTest&&!canTestPipeline());
      nodes.pipeline.disabled=pending||output.busy;
      nodes.pipeline.title=t("mediaOutput.standaloneHint");
      text(nodes.pipeline,t(nodes.pipeline.hasAttribute("aria-busy")?"mediaOutput.working":localTest?"mediaOutput.pipelineStop":"mediaOutput.pipelineTest"));
      nodes.targets.hidden = !host;
      // A local pipeline preview does not select DLNA, on any mirrored surface.
      nodes.toggle.checked=!nativePreview && (network || waiting);
      nodes.toggle.setAttribute("aria-label",t("mediaOutput.dlna")+(!network&&noDevice?` · ${t("mediaOutput.status.notConnected")}`:""));
      // The DLNA switch keeps its own meaning; a held handoff only disables it.
      nodes.toggle.disabled=pending||output.busy||nativePreview||held||(!network&&noDevice);
      nodes.targets.title=t(nodes.toggle.hasAttribute("aria-busy")?"mediaOutput.working":nativePreview?"mediaOutput.pipelineStop":network?"mediaOutput.local":noDevice?"mediaOutput.status.notConnected":!output.available?"mediaOutput.backendUnavailable":"mediaOutput.dlna");
      const trackError = ["cast_track_prepare_failed", "cast_track_rejected", "cast_track_no_delivery", "cast_track_restore_failed",
        "cast_media_unsupported_codec", "cast_retry_live"].includes(output.last_error)
        ? `cast.error.${output.last_error}` : null;
      nodes.retry.hidden=!host||!network||!output.last_error||Boolean(trackError && phase!=="error");
      text(nodes.retry,t(nodes.retry.hasAttribute("aria-busy")?"mediaOutput.working":nativePreview?"mediaOutput.pipelineRetry":"mediaOutput.retry"));
      nodes.retry.disabled=pending||output.busy||held;
      nodes.mode.hidden = !network;
      text(nodes.mode.firstElementChild,t("mediaOutput.mode"));
      nodes.modeHelp.setAttribute("aria-label",`${t("mediaOutput.mode")} · ${t("common.moreInfo")}`);
      window.BilikaraHelpText?.fill(nodes.modeText,t(dspUnavailable(output)||"mediaOutput.modeHelp"));
      text(nodes.select.options[0],t("mediaOutput.splice"));text(nodes.select.options[1],t("mediaOutput.gradual"));
      if (!nodes.select.hasAttribute("aria-busy")) nodes.select.value=output.offset_mode||"splice";
      nodes.select.setAttribute("aria-label",t("mediaOutput.mode"));nodes.select.disabled = pending || output.busy || held || Boolean(dspUnavailable(output));
      const serverError = output.status==="error" || output.status==="unsupported";
      const deliveryError = ["cast_live_rejected", "cast_live_unsupported"].includes(output.last_error) ? `cast.error.${output.last_error}` : null;
      const specific = deliveryError || {cast_authorization_required:"cast.receiverError.authorization_required",cast_output_backend_unavailable:"mediaOutput.backendUnavailable",cast_output_codec:"mediaOutput.codec",cast_output_foreground_required:"mediaOutput.foreground",cast_output_thermal:"mediaOutput.thermal",cast_output_notification_stop:"mediaOutput.notificationStop",cast_output_no_av_transport:"cast.output.noAvTransport",cast_output_no_video_format:"cast.output.noVideoFormat",cast_output_not_requested:"cast.output.notRequested",cast_output_request_rejected:"cast.output.requestRejected",cast_output_no_delivery:"cast.output.noDelivery"}[output.last_error];
      // Host-only: the step that failed, in words. The code stays in the diagnostics.
      const failure=!trackError&&!errorKey&&options.host&&output.failure?.code===output.last_error&&["media_preparation","media_pipeline","control","before_play","starting","not_requested","request_rejected_or_interrupted","transport_stopped","delivered_unverified"].includes(output.failure?.stage)?output.failure:null;
      nodes.error.hidden = !errorKey && !serverError && !trackError;
      text(nodes.error,failure?t("cast.failedStep",{message:t(specific||"mediaOutput.error"),step:t(`mediaOutput.stage.${failure.stage}`)}):t(errorKey||trackError||specific||"mediaOutput.error"));
      if(errorKey)text(nodes.status,t("mediaOutput.actionFailed"));
      // The Settings/Tools heading owns the connection summary. Keep this
      // row for distinct media activity, recovery and actionable failures.
      nodes.status.hidden=!errorKey&&options.host
        &&(["local","authorized"].includes(phase)||root.dataset.mediaOutput==="settings"&&phase==="notConnected");
      const loss = lossText(data,t,options.host);
      if (loss) {
        nodes.status.hidden=false;
        nodes.error.hidden=true;
        text(nodes.status,loss);
      } else if (receiverReconnecting) {
        nodes.status.hidden=false;
        nodes.error.hidden=true;
        text(nodes.status,t("mediaOutput.volumeReconnecting"));
      } else if (host && (data.cast?.error_code==="cast_reconnect_exhausted" || data.cast?.error_code==="cast_transport_stopped" && output.target!=="cast")) {
        nodes.error.hidden=false;
        text(nodes.error,t(`cast.error.${data.cast.error_code}`));
      }
      if (nodes.connection) {
        // The check of this machine keeps its retry beside its own button.
        const row = nodes.pipeline.parentElement, retryHome = nativePreview ? row : header;
        if (nodes.retry.parentElement !== retryHome) retryHome.insertBefore(nodes.retry, nativePreview ? nodes.pipeline : null);
        // One line for the state: what the output does, or else the connection.
        nodes.connection.hidden = !nodes.status.hidden;
        nodes.status.dataset.tone = loss || errorKey || serverError || trackError ? "error" : phase === "streaming" ? "on" : "";
        header.hidden = nativePreview || nodes.retry.hidden;
        row.hidden = nodes.pipeline.hidden && row.querySelector(".media-output-pipeline-check")?.hidden !== false;
        root.classList.toggle("is-empty", [...root.children].every(node => node.hidden));
        // A failed press is answered where it was made, a failed track under its button.
        const failed = !nodes.error.hidden && !errorKey && !trackError?.includes(".cast_track_"), taken = ["yielded","foreign"].includes(handoff?.state);
        trouble = {key: failed ? [output.status,output.last_error,data.cast?.error_code].join() : taken ? handoff.state : "",
          text: failed ? nodes.error.textContent : nodes.handoffStatus.textContent,
          failed, seen: visible()};
      } else if (root.dataset.mediaOutput === "room") {
        header.hidden = nodes.retry.hidden;
        root.classList.toggle("is-empty", [...root.children].every(node => node.hidden));
      }
    }
    return {render,refresh:()=>render(current)};
  }
  // By the time Rust reconnects or waits for the network it has handed the song
  // back, so say where it plays now. The seconds before that belong to a TV
  // that stopped answering, not to an output that ended.
  function lossText(data, t, host=true) {
    const output=data?.media_output,cast=data?.cast;
    const resume=cast?.resume_pending===true?cast.resume:null;
    const playing=resume?resume.is_paused!==true:data?.player_status?.is_paused===false;
    if(!host)return output?.recovery?t(playing?"cast.lostRemotePlaying":"cast.lostRemotePaused"):"";
    if(cast?.auto_reconnect)return t(playing?"cast.autoReconnect":"cast.autoReconnectPaused",cast.auto_reconnect);
    if(cast?.phase==="waiting_network")return t(playing?"cast.lostPlaying":"cast.lostPaused");
    return cast?.phase==="recovering"&&cast.error_code==="cast_receiver_unreachable"&&output?.target==="cast"?t("cast.receiverSilent"):"";
  }
  // The Remote drawer keeps no output group. It only says, in one line, why its
  // controls are held, still pending or failing; everything else is in the menu.
  function drawerNotice(data, t) {
    const output=data?.media_output;
    if(output?.receiver_volume?.reconnecting===true)return t("mediaOutput.volumeReconnecting");
    const loss=lossText(data,t,false);
    if(loss)return loss;
    if(!selected(data))return "";
    const state=handoffOf(data)?.state;
    if(["yielded","foreign"].includes(state))return t(`cast.handoff.state.${state}`);
    if(["error","unsupported"].includes(output.status))return t(`mediaOutput.status.${output.status}`);
    return output.file_regenerating&&!songGap(data)?t("mediaOutput.fileRegenerating"):"";
  }
  // Between two songs of an early change Rust names the next one and counts.
  const songGap=data=>selected(data)?data?.cast?.song_gap??null:null;
  const gapSong=(data,t)=>data.playlist?.find(item=>item.id===songGap(data).next_item_id)?.display_title||t("player.nextSongLabel");
  const gapSeconds=(data,t)=>{
    const seconds=songGap(data)?.remaining_seconds;
    return Number.isInteger(seconds)&&seconds>0?t("cast.songGap.seconds",{seconds}):"";
  };
  function paintGap(node,data,t){
    let [name,count]=node.children;
    if(!count){
      name=document.createElement("span");count=document.createElement("span");
      // The song is announced once, not again with every second.
      count.setAttribute("aria-hidden","true");node.replaceChildren(name," ",count);
    }
    text(name,t("cast.songGap",{title:gapSong(data,t)}));
    text(count,gapSeconds(data,t));
  }
  const signed=value=>value>0?`+${value}`:`${value}`;
  // Last confirmed settings rebuild ("sequence:item"); undefined before the
  // first snapshot, so an existing rebuild is not announced on page load.
  let appliedSeen, lossSeen, troubleSeen;
  // An iPhone suspends the App that left the screen, and the cast with it. The TV is
  // missed only after the return, so the message then names the reason.
  const RETURNED_MS=60000;
  let leftCasting=false,returnedAt=0;
  document.addEventListener?.("visibilitychange",()=>{
    if(document.documentElement.dataset.hostPlatform!=="ios")return;
    if(document.hidden)leftCasting=casting;
    else returnedAt=Date.now();
  });
  let casting=false;
  const lostAway=()=>leftCasting&&(document.hidden||Date.now()-returnedAt<RETURNED_MS);
  function sync(data, options) {
    // One confirmation per settings rebuild that Rust committed for this
    // connection and item, once the receiver plays the new file.
    const applied=selected(data)?data?.media_output?.file_applied:null;
    const key=applied?`${applied.sequence}:${applied.item_id}`:null;
    if(appliedSeen!==undefined&&key&&key!==appliedSeen&&options.host&&applied.item_id===data?.current_item?.id)
      options.onNotice?.(options.t("mediaOutput.fileApplied",{offset:signed(applied.av_offset_ms),key:signed(applied.key_shift)}));
    if(key||appliedSeen===undefined)appliedSeen=key;
    // The song just came back to this device: say so once, wherever the user is.
    const lost=data?.cast?.auto_reconnect?data.media_output?.recovery?.id??true:null;
    if(lossSeen!==undefined&&lost!==null&&lost!==lossSeen&&options.host){
      options.onNotice?.(lostAway()?options.t("cast.lostAway"):lossText({...data,cast:{...data.cast,auto_reconnect:null,phase:"waiting_network"}},options.t));
      leftCasting=false;
    }
    if(lost!==null||lossSeen===undefined)lossSeen=lost;
    casting=selected(data);
    for (const root of document.querySelectorAll("[data-media-output]")) {
      let instance=instances.get(root);
      if (!instance) {instance=create(root, options);instances.set(root,instance);}
      instance.render(data);
    }
    // The state itself stands in the Cast devices menu only. Nobody has to have
    // it open to learn that the song stopped or plays elsewhere.
    if(options.host){
      if(troubleSeen!==undefined&&trouble.key&&trouble.key!==troubleSeen&&!trouble.seen)options.onNotice?.(trouble.text,trouble.failed);
      troubleSeen=trouble.key;
    }
    for (const node of document.querySelectorAll("[data-media-output-notice]")) {
      const message=drawerNotice(data,options.t);
      const gap=!message&&Boolean(songGap(data));
      node.hidden=!message&&!gap;
      node.classList.toggle("is-song-gap",gap);
      node.classList.toggle("is-error",["error","unsupported"].includes(data?.media_output?.status));
      if(gap)paintGap(node,data,options.t);else text(node,message);
    }
    for (const node of document.querySelectorAll("[data-media-output-latency]")) {
      const value=data?.media_output?.measured_adjust_latency_ms;
      node.hidden=!selected(data)||!Number.isFinite(value)||value<0;
      const args={seconds:(value/1000).toFixed(1)};
      node.setAttribute("aria-label",node.hidden?"":options.t("mediaOutput.latency",args));
      text(node,node.hidden?"":options.t("mediaOutput.latencyShort",args));
    }
  }
  globalThis.BilikaraMediaOutput=Object.freeze({sync,selected,songGap,gapSong,gapSeconds,handoffHeld,dspUnavailable,lossText,busy:()=>pending});
})();
