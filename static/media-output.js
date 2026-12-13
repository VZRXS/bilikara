// Shared Host/local/public Remote component. Rust owns selection and transport.
(() => {
  "use strict";
  const instances = new WeakMap();
  let pending = false;
  let nextHelpId = 0;
  const refresh = () => document.querySelectorAll("[data-media-output]").forEach(root => instances.get(root)?.refresh());
  const text = (node, value) => { if (node.textContent !== value) node.textContent = value; };
  const selected = data => ["purek","native"].includes(data?.media_output?.target);
  function create(root, options) {
    root.classList.add("media-output-card");
    const heading = options.host?'<span class="media-output-heading"></span>':'<p class="media-output-heading panel-tag"></p>';
    root.innerHTML = heading+'<span class="media-output-status" role="status"></span><p class="media-output-note"></p><label class="cache-preview-field media-output-targets"><span>DLNA</span><input type="checkbox" role="switch" class="media-output-toggle" /><span class="cache-preview-switch" aria-hidden="true"><span class="cache-preview-switch-thumb"></span></span></label><button type="button" class="toolbar-button cache-retry-current-button settings-tool-button media-output-retry" hidden></button><label class="media-output-mode"><span></span><span class="runtime-settings-select-shell"><select class="runtime-settings-select"><option value="splice"></option><option value="gradual"></option></select></span></label><p class="media-output-error" role="alert" hidden></p>';
    const find = s => root.querySelector(s);
    const nodes = {heading:find(".media-output-heading"),status:find(".media-output-status"),note:find(".media-output-note"),targets:find(".media-output-targets"),toggle:find(".media-output-toggle"),retry:find(".media-output-retry"),mode:find(".media-output-mode"),select:find("select"),error:find(".media-output-error")};
    nodes.pipeline=document.createElement("button");nodes.pipeline.type="button";
    nodes.pipeline.className="toolbar-button cache-retry-current-button settings-tool-button media-output-pipeline-test";nodes.pipeline.hidden=true;
    root.append(nodes.pipeline);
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
    nodes.experimental = document.createElement("span");nodes.experimental.className="experimental-label";
    nodes.experimental.hidden=root.dataset.mediaOutput==="settings";
    const sharedHelpId = {settings:"purek-info",room:"purek-dialog-info"}[root.dataset.mediaOutput];
    const sharedHelp = options.host && sharedHelpId && document.getElementById(sharedHelpId);
    if(sharedHelp){
      if(sharedHelp.hasAttribute("data-i18n")){
        const intro=document.createElement("span");intro.dataset.i18n=sharedHelp.dataset.i18n;intro.textContent=sharedHelp.textContent;
        sharedHelp.removeAttribute("data-i18n");sharedHelp.replaceChildren(intro);
      }
      sharedHelp.append(nodes.note,nodes.capabilities,nodes.error);
      nodes.help=sharedHelp.parentElement.querySelector("button");
      title.append(nodes.heading,nodes.experimental,nodes.status);
    }else title.append(nodes.heading,help,nodes.experimental,nodes.status);
    root.prepend(header);header.append(title,nodes.retry,nodes.targets);
    if(options.host&&root.dataset.mediaOutput==="settings"){
      // Reuse the existing scan/authorization action, including its platform
      // labels, pending guard and connected Manage/Disconnect behavior.
      nodes.addDevice=document.getElementById("purek-open");
      const scanTool=nodes.addDevice?.closest(".purek-scan-tool");
      if(scanTool){
        header.prepend(scanTool);
        // This is a sibling action, never part of the DLNA label.
        header.insertBefore(nodes.pipeline,nodes.targets);
      }
      header.classList.add("purek-settings-controls");
    }
    options.bindHelp?.(header);
    let current = null, errorKey = "", errorContext = "", actionEpoch = 0;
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
      pending = true; control.setAttribute("aria-busy", "true");
      const disabled = control.disabled; control.disabled = true; refresh(); options.onBusy?.();
      try { await work(); clearError(); }
      catch (error) {
        const unavailable = control === nodes.pipeline ? "mediaOutput.standaloneUnavailable" : "mediaOutput.backendUnavailable";
        const key = error?.outputKey || (error?.code==="purek_output_backend_unavailable"?unavailable:"mediaOutput.error");
        if(epoch===actionEpoch&&visible()){errorKey=key;errorContext=context(current);}
        else clearError();
        options.onError?.(options.t(key), key, error?.code);
      }
      finally { pending = false; control.disabled = disabled; control.removeAttribute("aria-busy"); refresh(); options.onBusy?.(); }
    }
    const post = async body => {
      const response = await options.request("/api/player/output", body);
      options.accept?.(response);
    };
    const start = async (target=current?.media_output?.authorized?"purek":"native") => {
      if(target==="purek")await options.beforeNetwork?.();
      else if(current?.media_output?.available&&(!window.BilikaraNativeOutput||window.BilikaraNativeOutput.decoderKind()==='unavailable'))throw {outputKey:'mediaOutput.decoderUnavailable'};
      await post({target,experimental:true});
    };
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
        const missing = caps.missing?.[output.picture === "composited" ? "composited" : "pure"] || [];
        if (missing.length) lines.push(t("cast.capability.missing").replace("{list}", missing.map(key => t(`cast.capability.${key}`)).join(" / ")));
      }
      if (network && output.composite_reason) {
        const key = `cast.compositeRefused.${output.composite_reason}`, message = t(key);
        lines.push(message === key ? output.composite_reason : message);
      }
      nodes.capabilities.hidden = !lines.length;
      text(nodes.capabilities, lines.join("\n"));
    }
    function render(data) {
      if(errorKey&&errorContext!==context(data))clearError();
      current = data;
      const output = data?.media_output, network = selected(data), t = options.t;
      const waiting = output?.requested_target==="purek" && output.authorized && output.status==="waiting";
      const receiverReconnecting = !options.host && output?.receiver_volume?.reconnecting === true;
      root.hidden = !output || (!network && !waiting && !receiverReconnecting && (!options.host || root.dataset.mediaOutput === "console"));
      if (root.hidden) { actionEpoch++; clearError(); return; }
      const host = options.host && output.can_manage, noDevice = !output.authorized;
      if(nodes.addDevice){
        if(noDevice)nodes.addDevice.setAttribute("data-media-output-add-device","");
        else nodes.addDevice.removeAttribute("data-media-output-add-device");
      }
      const phase = network || ["unsupported","error","probing","unverified","waiting"].includes(output.status) ? output.status : noDevice ? "notConnected" : "authorized";
      text(nodes.heading, t("mediaOutput.title"));
      text(nodes.experimental,t("purek.experimental"));
      nodes.help.setAttribute("aria-label",t("common.moreInfo"));
      text(nodes.status, t(`mediaOutput.status.${["local","notConnected","authorized","probing","unverified","ready","unsupported","starting","streaming","paused","pausing","stopping","waiting","error","stopped"].includes(phase)?phase:"stopped"}`));
      if(waiting && ["song","cache","cache_failed"].includes(output.waiting_reason))
        text(nodes.status,t(`cast.waiting.${output.waiting_reason}`));
      // File delivery: delay/pitch edits wait for a regenerated file.
      if(network && output.file_regenerating)text(nodes.status,t("mediaOutput.fileRegenerating"));
      text(nodes.note, t(output.target==="native" ? "mediaOutput.standaloneHint" : network ? (Number.isFinite(output.measured_adjust_latency_ms)?"mediaOutput.experimentalHintMeasured":"mediaOutput.experimentalHint") : !output.available ? "mediaOutput.backendUnavailable" : noDevice ? (canDecode()?"purek.help":"mediaOutput.decoderUnavailable") : phase==="unverified" ? "purek.output.unverified" : "mediaOutput.chooseHint"));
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
      nodes.toggle.disabled=pending||output.busy||nativePreview||(!network&&noDevice);
      nodes.targets.title=t(nodes.toggle.hasAttribute("aria-busy")?"mediaOutput.working":nativePreview?"mediaOutput.pipelineStop":network?"mediaOutput.local":noDevice?"mediaOutput.status.notConnected":!output.available?"mediaOutput.backendUnavailable":"mediaOutput.dlna");
      const trackError = ["cast_track_prepare_failed", "cast_track_rejected", "cast_track_no_delivery", "cast_track_restore_failed"].includes(output.last_error)
        ? `cast.error.${output.last_error}` : null;
      nodes.retry.hidden=!host||!network||!output.last_error||Boolean(trackError && phase!=="error");
      text(nodes.retry,t(nodes.retry.hasAttribute("aria-busy")?"mediaOutput.working":nativePreview?"mediaOutput.pipelineRetry":"mediaOutput.retry"));
      nodes.retry.disabled=pending||output.busy;
      nodes.mode.hidden = !network || root.dataset.mediaOutput === "console";
      text(nodes.mode.firstElementChild,t("mediaOutput.mode"));
      text(nodes.select.options[0],t("mediaOutput.splice"));text(nodes.select.options[1],t("mediaOutput.gradual"));
      if (!nodes.select.hasAttribute("aria-busy")) nodes.select.value=output.offset_mode||"splice";
      nodes.select.setAttribute("aria-label",t("mediaOutput.mode"));nodes.select.disabled = pending || output.busy;
      const serverError = output.status==="error" || output.status==="unsupported";
      const deliveryError = ["cast_live_rejected", "cast_live_unsupported"].includes(output.last_error) ? `cast.error.${output.last_error}` : null;
      const specific = deliveryError || {purek_authorization_required:"purek.error.authorization_required",purek_output_backend_unavailable:"mediaOutput.backendUnavailable",purek_output_codec:"mediaOutput.codec",purek_output_foreground_required:"mediaOutput.foreground",purek_output_thermal:"mediaOutput.thermal",purek_output_notification_stop:"mediaOutput.notificationStop",purek_output_no_av_transport:"purek.output.noAvTransport",purek_output_no_video_format:"purek.output.noVideoFormat",purek_output_not_requested:"purek.output.notRequested",purek_output_request_rejected:"purek.output.requestRejected",purek_output_no_delivery:"purek.output.noDelivery"}[output.last_error];
      // Host-only stable stage and code for reports; Remote never receives them.
      const failure=!trackError&&!errorKey&&options.host&&output.failure?.code===output.last_error&&["media_preparation","media_pipeline","control","before_play","starting","not_requested","request_rejected_or_interrupted","transport_stopped","delivered_unverified"].includes(output.failure?.stage)?output.failure:null;
      nodes.error.hidden = !errorKey && !serverError && !trackError;
      text(nodes.error,t(errorKey||trackError||specific||"mediaOutput.error")+(failure?` (${t(`mediaOutput.stage.${failure.stage}`)} · ${failure.code})`:""));
      if(errorKey)text(nodes.status,t("mediaOutput.actionFailed"));
      // The Settings/Tools heading owns the connection summary. Keep this
      // row for distinct media activity, recovery and actionable failures.
      nodes.status.hidden=!errorKey&&options.host&&root.dataset.mediaOutput!=="console"
        &&(["local","authorized"].includes(phase)||root.dataset.mediaOutput==="settings"&&phase==="notConnected");
      if (host && data.cast?.auto_reconnect) {
        nodes.status.hidden=false;
        nodes.error.hidden=true;
        text(nodes.status,t("cast.autoReconnect",data.cast.auto_reconnect));
      } else if (receiverReconnecting) {
        nodes.status.hidden=false;
        nodes.error.hidden=true;
        text(nodes.status,t("mediaOutput.volumeReconnecting"));
      } else if (host && data.cast?.error_code==="cast_reconnect_exhausted") {
        nodes.error.hidden=false;
        text(nodes.error,t("cast.error.cast_reconnect_exhausted"));
      }
    }
    return {render,refresh:()=>render(current)};
  }
  const signed=value=>value>0?`+${value}`:`${value}`;
  // Last confirmed settings rebuild ("sequence:item"); undefined before the
  // first snapshot, so an existing rebuild is not announced on page load.
  let appliedSeen;
  function sync(data, options) {
    // One confirmation per settings rebuild that Rust committed for this
    // connection and item, once the receiver plays the new file.
    const applied=selected(data)?data?.media_output?.file_applied:null;
    const key=applied?`${applied.sequence}:${applied.item_id}`:null;
    if(appliedSeen!==undefined&&key&&key!==appliedSeen&&options.host&&applied.item_id===data?.current_item?.id)
      options.onNotice?.(options.t("mediaOutput.fileApplied",{offset:signed(applied.av_offset_ms),key:signed(applied.key_shift)}));
    if(key||appliedSeen===undefined)appliedSeen=key;
    for (const root of document.querySelectorAll("[data-media-output]")) {
      let instance=instances.get(root);
      if (!instance) {instance=create(root, options);instances.set(root,instance);}
      instance.render(data);
    }
    for (const node of document.querySelectorAll("[data-media-output-latency]")) {
      const value=data?.media_output?.measured_adjust_latency_ms;
      node.hidden=!selected(data)||!Number.isFinite(value)||value<0;
      const args={seconds:(value/1000).toFixed(1)};
      node.setAttribute("aria-label",node.hidden?"":options.t("mediaOutput.latency",args));
      text(node,node.hidden?"":options.t("mediaOutput.latencyShort",args));
    }
  }
  globalThis.BilikaraMediaOutput=Object.freeze({sync,selected,busy:()=>pending});
})();
