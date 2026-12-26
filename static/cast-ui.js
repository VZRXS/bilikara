// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Host presentation and local acquisition. Room validation, official
// authorization, permissions, registration and output remain in Rust.
(() => {
  "use strict";
  const byId=id=>document.getElementById(id), section=byId("cast-settings"),modal=byId("cast-modal");
  if(!section||!modal)return;
  const discoverButton=byId("cast-discover");
  let snapshot=null, assistance={devices:[],session:null},pending=false,opened=false,previousFocus=null,inert=[],menuWaits=false;
  const retiredEpochs=new Set();
  // Keyed receiver rows,
  // authoritative operation completion and one bounded preference retry.
  const rows=new Map(),waiters=new Set(),actions=new Set();
  // Receivers that refused their description to this unpaired Host. Scanning
  // their code is the only way forward; nothing here sends authorization.
  const gatedRows=new Map();let gatedTarget="",hintIds=0;
  const cast=()=>state.data?.cast||{};
  const discovering=()=>cast().phase==="discovering";
  const waitingForNetwork = () => cast().phase === "waiting_network";
  const canRetryNow = () => waitingForNetwork() && !cast().connected;
  let takeoverEpoch = 0;
  const canReconnectFresh = () => cast().phase === "recovering" && !cast().connected && !cast().busy &&
    ["cast_receiver_unreachable", "cast_reconnect_exhausted", "cast_receiver_stalled", "cast_transport_stopped",
      "cast_network_wait_expired"].includes(cast().error_code);
  const switching = () => ["scanning","connecting","searching","restoring"].includes(state.data?.network?.switch?.phase);
  const castWorking=()=>Boolean(cast().busy||["connecting","discovering"].includes(cast().phase)||cast().phase==="recovering"&&!canReconnectFresh());
  // A receiver that could not be reached is tried again on another network.
  const retriesLater=()=>snapshot?.network_retry===true;
  // Whether the list ends with Cancel. The wait for a network has its own
  // Disconnect, and an assisted check ends with its session.
  const listCancels=()=>!waitingForNetwork()&&assistance.session?.status!=="connecting"&&
    (switching()||!canReconnectFresh()&&["discovering","connecting","recovering"].includes(cast().phase));
  // Single cast error code -> catalog key mapping shared by status text, toasts and diagnostics.
  const castErrorKey=code=>{
    const receiver=/^cast_(network|http|protocol|renderer|identity_changed|native_output_active|authorization_required)$/.exec(code);
    if(receiver)return `cast.receiverError.${receiver[1]}`;
    if(code==="authorization_required")return "cast.receiverError.authorization_required";
    const key=`cast.error.${code||"unknown"}`;
    return t(key)===key?"cast.error.unknown":key;
  };
  const castError=code=>t(castErrorKey(code));
  const text=(node,value)=>{if(node.textContent!==value)node.textContent=value;};
  let selfTest=null,nativeTransition=null,networkRequestPending=false;
  // Discovery keeps its own button busy while QR acquisition remains available.
  const foregroundPending=()=>networkRequestPending||[...actions].some(button=>button!==discoverButton);
  function wake(){for(const check of waiters)check();}
  function waitUntil(predicate){
    if(predicate())return Promise.resolve();
    return new Promise(resolve=>{const check=()=>{if(predicate()){waiters.delete(check);resolve();}};waiters.add(check);});
  }
  async function refresh(){
    const value=await readState();
    if(acceptHostStateSnapshot(value))render();
    else if(value.cast_connection?.revision===snapshot?.revision)applyAssistance(value.ktv_assistance);
  }
  // Only one big screen at a time: the external one is off before casting starts.
  async function closeExternalScreen(){
    const off=()=>state.presentationSession.phase==="inactive";
    if(state.presentationSession?.mode!=="localDualScreen"||off())return;
    // A recovering screen is closing already.
    if(state.presentationSession.phase!=="recovering")await deactivateLocalPresentation();
    await waitUntil(off);
  }
  // While it opens, closes or recovers, nothing can be cast.
  const externalScreenChanging=()=>state.presentationControlBusy===true||
    ["activating","recovering"].includes(state.presentationSession?.phase);
  async function networkPresentation(active){
    if(nativeTransition)await nativeTransition;
    const invoke=tauriInvoke("presentation");
    if(!invoke||window.BilikaraNativePresentation)return;
    if((state.presentationSession?.mode==="networkRenderer")===active)return;
    nativeTransition=(async()=>{
      if(active)await closeExternalScreen();
      await handlePresentationSession(await invoke("set_network_presentation",{active,generation:state.presentationSession.generation}));
    })();
    try{await nativeTransition;}finally{nativeTransition=null;}
  }
  function syncPresentation(){
    // The test buttons follow the external screen, also between two snapshots.
    selfTest?.render();wake();
    if(nativeTransition)return;
    const desired=networkRequestPending||state.data?.media_output?.target==="cast";
    if((state.presentationSession?.mode==="networkRenderer")===desired)return;
    void networkPresentation(desired).catch(()=>setAppMessage(t("mediaOutput.error"),true)).finally(()=>{
      if(desired!==(networkRequestPending||state.data?.media_output?.target==="cast"))syncPresentation();
    });
  }
  // Connection/authorization alone keeps the local output. Reserve the native
  // renderer only when next's output group actually requests network playback.
  async function requestOutput(route,body,options){
    // A takeover starts from Rust's last accepted local intent; settle it first.
    const takeover=Boolean(body.target&&body.target!=="local");
    const settled=takeover?await globalThis.settleLocalStatusBeforeTakeover?.():null;
    if(body.target==="cast"){networkRequestPending=true;pending=true;paint();}
    try{
      if(networkRequestPending){
        await networkPresentation(true);
        // The native switch can take a while: recheck the same player and generation
        // and settle a pause made meanwhile before the request; failure rolls back.
        if(takeover)await globalThis.settleLocalStatusBeforeTakeover?.(settled);
      }
      return await apiPost(route,body,options);
    }catch(error){settleOutput();throw error;}
  }
  function settleOutput(){networkRequestPending=false;pending=foregroundPending();paint();syncPresentation();}
  const request=(route,body={})=>apiPost(route,body,{timeoutMs:25000});
  // On an iPhone the page's own connections do not survive a stay in the background;
  // the App's channel to the Host does.
  const read=path=>(globalThis.fetchHostApi||fetch)(path,{cache:"no-store"});
  async function readState(){
    const response=await read("/api/state"),payload=await response.json();
    if(!response.ok||payload.ok!==true)throw Error();
    return payload.data;
  }
  // Cast commands acknowledge admission; completion and errors arrive through
  // the authoritative snapshot. Preserve the existing snapshot ordering guard.
  async function castAction(operation,payload={}){
    // A Disconnect voids a takeover still waiting for the local status below.
    if(operation==="disconnect")takeoverEpoch+=1;
    if(operation==="connect"||operation==="retry-now"){
      const ticket=takeoverEpoch,operationId=cast().operation_id;
      await globalThis.settleLocalStatusBeforeTakeover?.();
      // Abandon a takeover overtaken while it waited (Disconnect, or for Retry
      // now an automatic reconnect or another operation); the control's own
      // finally restores it.
      if(ticket!==takeoverEpoch)return;
      if(operation==="retry-now"&&(!canRetryNow()||cast().operation_id!==operationId))return;
    }
    const epoch=snapshot?.state_epoch;
    const accepted=await request(`/api/cast/${operation}`,payload);
    // The Host has accepted it: a state that cannot be read now comes with the next snapshot.
    await refresh().catch(()=>{});
    if(accepted.superseded===true&&payload.discovery_operation_id!==undefined)return;
    await waitUntil(()=>snapshot?.state_epoch!==epoch||
      operation==="discover"&&Number(cast().operation_id)>accepted.operation_id||
      !castWorking()&&Number(cast().operation_id)>=accepted.operation_id);
    if(operation==="discover" && opened && snapshot?.state_epoch===epoch && cast().operation_id===accepted.operation_id){
      const outcome=cast().discovery_outcome;
      const count=(cast().renderers?.length||0)+(cast().authorization_required?.length||0);
      if(outcome==="empty")setAppMessage(t("cast.empty"));
      else if(count && ["found","gated_only"].includes(outcome))setAppMessage(t("cast.foundCount",{count}));
    }
    if(operation==="disconnect"&&payload.discovery_operation_id===undefined)await networkPresentation(false);
  }
  // Rust's per-device projection: a composited picture fixes the delivery.
  const deliveryLocked=device_key=>["composited","transitions"].includes(cast().devices?.[device_key]?.delivery_locked);
  // After "something is wrong": less work for the receiver and this machine.
  // The offer ends with the output that it was made for.
  let safer=null;
  const saferContext=()=>JSON.stringify([cast().selected,cast().connected===true,cast().picture,cast().effective_mode]);
  function offerSafer(choice){
    safer=choice&&cast().selected?{choice,device_key:cast().selected,context:saferContext()}:null;
    paintSafer();
  }
  function paintSafer(){
    if(safer&&safer.context!==saferContext())safer=null;
    const apply=byId("cast-safer-apply"),name=safer?.choice.frame_rate?t("cast.frames.each",{count:safer.choice.frame_rate}):t(safer?.choice.picture?"cast.picture.pure":"cast.mode.file");
    byId("cast-safer").hidden=!safer;byId("cast-mark-problem").hidden=Boolean(safer);
    text(byId("cast-safer-text"),safer?t("cast.safer.text",{name}):"");
    text(apply,safer?t(actions.has(apply)?"cast.working":"cast.safer.apply",{name}):"");
    apply.disabled=pending||actions.has(apply)||Boolean(cast().busy);
  }
  async function setDeviceMode(device_key,mode,command="cast.set_device_mode",field="mode",extra={}){
    const post=()=>request("/api/cast/command",{command,device_key,[field]:mode,revision:state.data.revision,...extra});
    let value;
    try{value=await post();}catch(error){
      if(error?.code!=="cast_revision_conflict")throw error;
      await refresh();
      if(!cast().renderers?.some(device=>device.device_key===device_key))throw {code:"cast_device_preferences_unavailable"};
      if(castWorking())throw {code:"cast_busy"};
      // A delivery choice that the refreshed picture now fixes is dropped:
      // the refreshed snapshot is shown, nothing is written.
      if(command==="cast.set_device_mode"&&deliveryLocked(device_key)){render();return;}
      value=await post();
    }
    if(acceptHostStateSnapshot(value))render();
  }
  let waitSample = null, waitDeadline = 0, waitTimer = null;
  function paintWaitingStatus() {
    const remaining = cast().waiting_network?.remaining_ms;
    if (!waitingForNetwork() || !Number.isFinite(remaining)) {
      clearInterval(waitTimer);
      waitSample = waitTimer = null;
      return;
    }
    if (remaining !== waitSample) {
      waitSample = remaining;
      waitDeadline = performance.now() + remaining;
    }
    const minutes = Math.ceil(Math.max(0, waitDeadline - performance.now()) / 60000);
    text(byId("cast-status"), t("cast.waitingNetworkHint", {minutes}));
    if (opened && waitTimer === null) waitTimer = setInterval(paintWaitingStatus, 1000);
  }

  const androidHost = () => document.documentElement.dataset.hostPlatform === "android";
  let wifiAction = null, settingsUnavailable = false, detectionUnavailable = false;
  let permissionHint = "";
  const unavailableAndroidActions = new Set();
  const hasAndroidAction = name => typeof window.BilikaraAndroidPlatform?.[name] === "function" && !unavailableAndroidActions.has(name);

  async function androidAction(name) {
    try {
      return await window.BilikaraAndroidPlatform[name]();
    } catch (error) {
      if (!error?.code) unavailableAndroidActions.add(name);
      throw error;
    }
  }

  async function detectSameSsid() {
    const status = state.data?.network?.same_ssid?.status;
    permissionHint = "";
    if (!status || status === "needs_permission") {
      const permission = await androidAction("requestWifiDetectionPermission");
      if (!permission?.granted) {
        permissionHint = permission?.can_ask_again === false ? "permissionSettings" : "needsPermission";
        return;
      }
      if (!permission.location_enabled) {
        permissionHint = "locationOff";
        return;
      }
    }
    try {
      await request("/api/network/same-ssid/detect");
      await refresh();
    } catch (error) {
      if (error.status === 404 || error.code === "network_switch_unsupported") detectionUnavailable = true;
      throw error;
    }
  }

  function paintWifi() {
    const network = state.data?.network || {};
    const android = androidHost(), capability = network.switch_capability;
    const desktop = document.documentElement.dataset.hostPlatform === "desktop";
    const available = desktop && !settingsUnavailable && ["supported","needs_permission"].includes(capability);
    const needsPermission = capability === "needs_permission";
    byId("cast-wifi-settings").hidden = !available;
    const toggle = byId("cast-wifi-toggle"), enabled = network.settings?.auto_switch_same_ssid === true;
    toggle.checked = enabled;
    toggle.disabled = wifiAction !== null;
    const label = wifiAction === toggle ? "cast.working" : "cast.autoSwitch.label";
    text(byId("cast-wifi-label"), t(label));
    const help = [t("cast.autoSwitch.help")];
    if (needsPermission) help.push(t("cast.autoSwitch.needsPermission"));
    text(byId("cast-wifi-help"), help.join(" "));
    const location = byId("cast-location-settings");
    location.hidden = !desktop || !(needsPermission || network.same_ssid?.status === "needs_permission");
    byId("cast-location-row").hidden = location.hidden;
    location.disabled = wifiAction !== null;
    text(location, t(wifiAction === location ? "cast.working" : "network.openLocationSettings"));
    paintSwitchProgress(network, android, enabled);
    paintDiscoveryHint(android, available, enabled);
  }

  // Cast download pacing is a Host-only Rust setting. The snapshot owns the
  // value; the switch only reflects it and submits the version it was read at.
  let pacingSaving = false, pacingRequested = null;
  function pacingSettings() {
    const settings = state.data?.player_settings || {};
    const version = settings.cast_download_pacing_version;
    return {enabled: settings.cast_download_pacing_enabled !== false,
      version: Number.isSafeInteger(version) && version >= 0 ? version : 0};
  }
  function paintPacing() {
    const row = byId("cast-download-pacing-settings"), toggle = byId("cast-download-pacing-toggle");
    if (!row || !toggle) return;
    row.hidden = state.data?.capabilities?.native_host !== true;
    // While a write is pending the switch keeps the requested value; the
    // returned (or refreshed) snapshot decides the final state.
    const enabled = pacingSaving && pacingRequested !== null ? pacingRequested : pacingSettings().enabled;
    toggle.checked = enabled;
    toggle.setAttribute("aria-checked", String(enabled));
    toggle.disabled = pacingSaving;
    if (pacingSaving) toggle.setAttribute("aria-busy", "true");
    else toggle.removeAttribute("aria-busy");
    text(byId("cast-download-pacing-label"), t(pacingSaving ? "cast.working" : "cast.downloadPacing.label"));
  }
  async function setPacing(toggle) {
    // A duplicate activation while saving repaints the pending state rather
    // than leaving the visual and assistive values apart.
    if (pacingSaving) { paintPacing(); return; }
    const committed = pacingSettings();
    const enabled = toggle.checked;
    pacingSaving = true;
    pacingRequested = enabled;
    paintPacing();
    let notice = null;
    try {
      await apiPostStateSnapshot("/api/player/cast-download-pacing", {enabled, expected_version: committed.version});
    } catch (error) {
      notice = {key: "cast.downloadPacing.failed", code: error?.code};
      // Only Rust's version conflict means the setting changed elsewhere. Say
      // it was refreshed only once a newer settings version has been adopted,
      // by this read or by a pushed snapshot; never resend the write.
      if (error?.code === "cast_download_pacing_changed") {
        try { await refresh(); } catch {}
        if (pacingSettings().version > committed.version) notice.key = "cast.downloadPacing.conflict";
      }
    } finally {
      pacingSaving = false;
      pacingRequested = null;
      paintPacing();
    }
    if (notice) setAppMessage(t(notice.key), true, notice.key, notice.code);
  }
  function paintSwitchProgress(network, android, enabled) {
    const result = network.switch;
    const resultKeys = {found:"found", restored:"restored", restore_failed:"restoreFailed", cancelled:"cancelled", failed:"failed"};
    let message = "";
    if (switching()) {
      message = t(result.phase === "restoring" ? "cast.autoSwitch.restoring" :
        result.phase === "scanning" ? "cast.autoSwitch.scanning" : "cast.autoSwitch.progress", result);
    } else if (resultKeys[result?.result]) {
      message = t(`cast.autoSwitch.${resultKeys[result.result]}`);
      if (result.error === "network_switch_permission") message += " " + t("cast.autoSwitch.needsPermission");
      if (result.error === "network_switch_location_off") message += " " + t("cast.autoSwitch.locationOff");
    }
    const status = byId("cast-switch-status");
    text(status, message);
    status.hidden = !message;
    const warning = byId("cast-switch-warning"), count = state.data?.remote_access?.connected_count || 0;
    warning.hidden = !(enabled && !android && network.switch_capability === "supported" && count > 0 && !cast().connected && !waitingForNetwork());
    if (!warning.hidden) text(warning, t("cast.autoSwitch.remoteWarning", {count}));
  }

  function paintDiscoveryHint(android, available, enabled) {
    const value = cast();
    const empty = value.discovery_outcome === "empty" && !value.renderers?.length &&
      !value.authorization_required?.length && value.phase !== "discovering" && !waitingForNetwork();
    const network = state.data?.network, scan = network?.same_ssid;
    const count = scan?.status === "ok" && Number.isInteger(scan.ap_count) ? scan.ap_count : null;
    const band = scan?.status === "ok" && ["2.4","5","6"].includes(scan.strongest_band) ? scan.strongest_band : "";
    const same = value.discovery_hint === "same_ssid_multi_ap";
    const hint = byId("cast-empty-hint");
    hint.hidden = !empty;
    if (empty) {
      const lines = [];
      if (same) {
        lines.push(count >= 2 ? t("cast.emptyHint.sameSsid", {count}) : t("cast.emptyHint.multiple"));
        if (available && !enabled) lines.push(t("cast.emptyHint.enable"));
      } else lines.push(t("cast.emptyHint.generic"));
      lines.push(t("cast.emptyHint.cast_connection"));
      text(hint, lines.join(" "));
    }

    const detection = android && empty && Boolean(network) && scan?.status !== "unsupported" && !detectionUnavailable;
    if (!detection || (scan && scan.status !== "needs_permission")) permissionHint = "";
    const needsPrompt = !scan || scan.status === "needs_permission";
    const detect = byId("cast-detect-wifi");
    detect.hidden = !detection || (needsPrompt && !hasAndroidAction("requestWifiDetectionPermission"));
    detect.disabled = wifiAction !== null;
    text(detect,t(wifiAction === detect ? "network.sameSsid.detecting" : "network.sameSsid.detect"));

    const status = permissionHint || {needs_permission:"needsPermission",location_off:"locationOff",throttled:"throttled",failed:"failed"}[scan?.status];
    const location = byId("cast-open-location"), wifi = byId("cast-open-wifi");
    location.hidden = !detection || status !== "locationOff" || !hasAndroidAction("openLocationSettings");
    wifi.hidden = !detection || scan?.status !== "ok" || !hasAndroidAction("openWifiSettings");
    for (const [button,key] of [[location,"network.openLocationSettings"],[wifi,"network.openWifiSettings"]]) {
      button.disabled = wifiAction !== null;
      text(button,t(wifiAction === button ? "cast.working" : key));
    }
    const note = byId("cast-detection-status");
    let message = "";
    if (detection && status) message = t(`network.sameSsid.${status}`);
    else if (detection && count !== null) {
      const summary = same && count >= 2
        ? (band ? t("cast.emptyHint.band",{band}) : "")
        : t(band ? "network.sameSsid.result" : "network.sameSsid.resultCount",{count,band});
      message = [summary,t("cast.autoSwitch.androidHelp")].filter(Boolean).join(" ");
    }
    text(note,message);
    note.hidden = !message;
  }

  async function wifiActionClick(button, work) {
    if (wifiAction || button.disabled) return;
    wifiAction = button;
    button.setAttribute("aria-busy", "true");
    paintWifi();
    try { await work(); }
    catch (error) {
      if (button === byId("cast-wifi-toggle") && (error?.status === 404 || ["unsupported","network_switch_unsupported"].includes(error?.code)))
        settingsUnavailable = true;
      const key = error?.code === "network_switch_permission" ? "cast.autoSwitch.needsPermission" : "cast.autoSwitch.failed";
      setAppMessage(t(key), true, key, error?.code);
    } finally {
      wifiAction = null;
      button.removeAttribute("aria-busy");
      paintWifi();
    }
  }

  // A sentence and the help at its end leave together. One such help is enough: the error has it where there is one.
  const showSentence=(id,shown)=>{
    const node=byId(id),error=byId("cast-error");node.hidden=node.parentElement.hidden=!shown;
    byId("cast-empty").nextElementSibling.hidden=document.documentElement.dataset.hostPlatform!=="ios"||!error.hidden&&!error.nextElementSibling.hidden;
  };
  const fillHelp=(node,value)=>{if(window.BilikaraHelpText)window.BilikaraHelpText.fill(node,value);else text(node,value);};
  const helpButton=help=>`<span class="cache-advanced-info"><button type="button" class="cache-advanced-info-button" aria-expanded="false" data-cast-help="${help}"><span class="contextual-info-glyph" aria-hidden="true">i</span></button><span class="cache-advanced-tooltip" role="tooltip" popover="manual"></span></span>`;
  // A labelled choice of a device, with its help beside the label.
  const field=(name,help="")=>`<div class="cast-field" data-cast-field="${name}"><div class="cast-field-head${help?" cache-contextual-info-region":""}"><span class="cast-mode-label"></span>${help?helpButton(help):""}</div><span class="runtime-settings-select-shell"><select class="runtime-settings-select" data-cast-choice="${name}"></select></span></div>`;
  const CHOICES={
    picture:{label:"cast.picture",command:"cast.set_device_picture",field:"picture"},
    mode:{label:"cast.delivery",command:"cast.set_device_mode",field:"mode"},
    size:{label:"cast.size",command:"cast.set_device_height",field:"height"},
    rate:{label:"cast.rate",command:"cast.set_device_bit_rate",field:"bit_rate"},
    frames:{label:"cast.frames",command:"cast.set_device_frame_rate",field:"frame_rate"},
    // Belongs to the output that runs, so only the connected device has it.
    offset:{label:"mediaOutput.mode",field:"offset_mode"},
  };
  // What was picked although it does not work here, by device.
  const wanted=new Map();
  // Arrow keys change a closed list step by step; only where they stop counts.
  let stepping=null,keyed=null;
  // Repaints one choice; unchanged options keep their nodes and an open list.
  function paintChoice(row,name,options,chosen,disabled){
    const box=row.querySelector(`[data-cast-field="${name}"]`),select=box.querySelector("select"),label=t(CHOICES[name].label);
    text(box.querySelector(".cast-mode-label"),label);
    select.setAttribute("aria-label",label);
    const key=JSON.stringify(options);
    if(select.dataset.options!==key){
      const kept=select.value;select.dataset.options=key;
      // An option that does not work here can still be picked: that says why
      // and offers it anyway.
      select.replaceChildren(...options.map(({value,name,refused})=>{const option=new Option(name,value);if(refused){option.dataset.refused=refused;option.className="is-refused";}return option;}));
      select.value=kept;
    }
    if(!actions.has(select)&&stepping?.select!==select&&select.value!==String(chosen))select.value=String(chosen);
    select.disabled=Boolean(disabled||actions.has(select));
    box.classList.toggle("is-disabled",select.disabled);
  }
  // One line under the choices, only when something needs an answer: a pick
  // that does not work here, or what the running output had to give up.
  function paintNotice(row,{selected,picture,preference,barred,automatic}){
    const key=row.dataset.castDevice,output=selected?state.data?.media_output:null,box=row.querySelector(".cast-notice"),button=box.querySelector("button");
    const pick=wanted.get(key);
    if(pick&&!barred(pick.value))wanted.delete(key);
    const reason=output?.composite_reason,lacking=output?.receiver_capabilities?.missing?.composited||[];
    const stored=preference.picture_automatic===false?barred(picture):"";
    let message="",act="";
    if(wanted.has(key)){
      const names={picture:"cast.picture.",mode:"cast.mode."}[pick.name];
      message=t(`cast.refused${barred(pick.value)}`,{value:names?t(names+pick.value):t("cast.frames.value",{count:pick.value})});act="anyway";
    }
    else if(reason){message=t(`cast.compositeRefused.${reason}`);act=reason==="receiver_tested"?"anyway":["composite_unavailable","l1_unavailable"].includes(reason)?"":"retry";}
    else if(lacking.length)message=t("cast.capability.missingComposited").replace("{list}",lacking.map(name=>t(`cast.capability.${name}`)).join(" / "));
    else if(output?.composite_slower){message=t("cast.frames.slower");act=automatic.frame_rate?"":"retry-frames";}
    else if(stored){message=t(`cast.refused${stored}`,{value:t(`cast.picture.${picture}`)});act="anyway";}
    text(box.firstElementChild,message);box.hidden=!message;
    button.hidden=!act;button.dataset.castNotice=act;
    button.disabled=Boolean(row.querySelector('[data-cast-choice="picture"]').disabled);
    text(button,t(actions.has(button)?"cast.working":act==="anyway"?"cast.useAnyway":"cast.retryChoice"));
  }
  function answerNotice(button,row){
    const key=row.dataset.castDevice,pick=wanted.get(key),profile=cast().profiles?.[key],preference=cast().devices?.[key]||{};
    if(button.dataset.castNotice==="retry-frames")return setDeviceMode(key,profile?.frame_rate,CHOICES.frames.command,"frame_rate");
    if(button.dataset.castNotice==="retry")return setDeviceMode(key,preference.picture_automatic===false?preference.picture:"auto",CHOICES.picture.command,"picture");
    if(!pick)return setDeviceMode(key,true,"cast.use_anyway","anyway");
    return setChoice(key,pick.name,pick.value,{anyway:true}).then(()=>{wanted.delete(key);});
  }
  async function setChoice(key,name,value,extra){
    if(name==="offset"){
      const next=await request("/api/player/output",{offset_mode:value});
      if(acceptHostStateSnapshot(next))render();
      return;
    }
    const {command,field}=CHOICES[name],number=["size","rate","frames"].includes(name),before=deliveryLocked(key);
    await setDeviceMode(key,number&&value!=="auto"?Number(value):value,command,field,extra);
    // The picture just took over how it is sent.
    if(!before&&deliveryLocked(key))lockedMessage(key);
  }
  const lockedMessage=key=>setAppMessage(t(cast().devices?.[key]?.picture==="transitions"?"cast.deliveryLockedTransitions":"cast.deliveryLockedComposited"));
  function choose(select){
    const row=select.closest("[data-cast-device]"),key=row?.dataset.castDevice,name=select.dataset.castChoice,option=select.selectedOptions[0];
    if(!row||select.disabled||!option)return;
    if(option.dataset.refused){
      wanted.set(key,{name,value:select.value});
      paint();return;
    }
    wanted.delete(key);
    void action(select,()=>setChoice(key,name,select.value));
  }
  // Ends a song before the receiver does. While it is on, what Rust says about it
  // stands below: a picture that has no use for it, or a receiver that cannot do it.
  function paintEarlySwitch(row,preference,picture,disabled){
    const box=row.querySelector(".cast-early"),toggle=box.querySelector("input"),note=box.querySelector(".cast-early-note");
    box.hidden=typeof preference.early_switch_enabled!=="boolean";
    text(box.querySelector(".settings-switch-name > span"),t("cast.earlySwitch"));
    // The switch keeps what was asked for until the write has its answer.
    if(!actions.has(toggle))toggle.checked=preference.early_switch_enabled===true;
    toggle.disabled=Boolean(disabled||actions.has(toggle));
    const reason=preference.early_switch_last?.reason;
    const unusable=preference.early_switch_fallbacks>=2&&["position_untrusted","duration_unavailable","duration_mismatch"].includes(reason);
    text(note,preference.early_switch_enabled!==true?"":preference.early_switch_applicable===false?t("cast.earlySwitch.unneeded",{value:t(`cast.picture.${preference.early_switch_reason||picture}`)}):
      unusable?t(`cast.earlySwitch.${reason}`):"");
    note.hidden=!note.textContent;
  }
  // One device at a time is open; null leaves that to the connection.
  let openDevice=null;
  function paintReceivers(){
    const value=cast(),devices=Array.isArray(value.renderers)?value.renderers:[];
    const unavailable=pending||switching()||selfTest?.busy()||value.self_test?.running||active();
    // A receiver found during discovery is usable at once: Connect replaces the
    // discovery operation in Rust (the scan stops, found rows stay).
    const rowBlocked=unavailable||castWorking()&&!discovering();
    // A manual connection can replace a network wait. Device settings cannot.
    const preferencesBlocked=rowBlocked||waitingForNetwork();
    const discover=discoverButton,cancel=byId("cast-cancel-operation"),focused=document.activeElement;
    // Whoever moved on keeps their place.
    if(resting&&focused!==document.body&&focused!==resting)resting=null;
    const held=rowActions().find(node=>node===focused||node===resting);
    discover.disabled=Boolean(actions.has(discover)||unavailable||castWorking()||snapshot?.connected);
    discover.dataset.i18n=actions.has(discover)||discovering()?"cast.searching":
      value.discovery_outcome==="failed"?"cast.searchRetry":"cast.discover";
    text(discover,t(discover.dataset.i18n));
    const mark=byId("cast-mark-problem");
    const trouble=byId("cast-trouble");
    trouble.hidden=view!=="devices"||!(value.generation>0&&(value.connected||value.phase==="recovering"||waitingForNetwork()))||Boolean(value.self_test?.running);
    if(trouble.hidden)trouble.open=false;
    mark.disabled=pending||actions.has(mark);
    text(mark,t(actions.has(mark)?"cast.working":"cast.markProblem"));
    paintSafer();
    cancel.hidden=!listCancels();
    cancel.disabled=actions.has(cancel)||(value.phase==="recovering"&&!value.auto_reconnect);
    text(cancel,t(actions.has(cancel)?"cast.working":"common.cancel"));
    const hint=["cellular_default","wifi_unvalidated","vpn_active","multicast_unavailable","battery_restricted"].includes(value.network_hint)?t(`cast.network.${value.network_hint}`):"";
    const status=byId("cast-status");
    // An active connection can stay authorized while next plays locally.
    const casting=state.data?.media_output?.target==="cast"&&value.output_enabled!==false;
    const output=state.data?.media_output;
    const waitKey=["song","cache","cache_failed"].includes(output?.waiting_reason)?`cast.waiting.${output.waiting_reason}`:"mediaOutput.status.waiting";
    const phaseKey=output?.status==="waiting"?waitKey:value.phase!=="active"?`cast.phase.${value.phase}`:!casting?"cast.connected":output.status==="paused"?"mediaOutput.status.paused":"cast.phase.active";
    const statusText=globalThis.BilikaraMediaOutput?.lossText?.({...state.data,cast:value},t)||(value.error_code?castError(value.error_code):value.phase&&value.phase!=="idle"?t(phaseKey):"");
    if (!waitingForNetwork() || !Number.isFinite(value.waiting_network?.remaining_ms))
      text(status,waitingForNetwork()?t("cast.phase.waiting_network"):[statusText,hint].filter(Boolean).join(" · "));
    paintWaitingStatus();
    paintWifi();
    paintPacing();
    byId("cast-wait-actions").hidden = !waitingForNetwork();
    const retry = byId("cast-wait-reconnect"), disconnect = byId("cast-wait-disconnect");
    retry.disabled = pending || !canRetryNow();
    disconnect.disabled = actions.has(disconnect);
    text(retry,t(actions.has(retry)?"cast.retryingNow":"cast.retryNow"));
    text(disconnect,t(actions.has(disconnect)?"cast.working":"cast.disconnect"));
    status.hidden=!status.textContent;
    // One line says how the list stands: progress or an error, else the count.
    const listTitle=byId("cast-devices-title"),gated=Array.isArray(value.authorization_required)?value.authorization_required:[];
    const found=devices.length+gated.length;
    text(listTitle,found?t("cast.foundCount",{count:found}):t("cast.devices"));
    listTitle.hidden=!found||!status.hidden;
    // The row has one action: while something can be cancelled it is Cancel, and
    // keyboard focus stays on whichever of the two is shown.
    discover.hidden=Boolean(snapshot?.connected)||!cancel.hidden;
    if(opened&&held){
      // The one shown can still be waiting for its own request: it gets the keyboard when it is back.
      const next=rowActions().find(node=>node.getClientRects().length)||held===focused&&byId("cast-close");
      if(next.disabled)resting=next;
      else if(next&&next!==focused){resting=null;next.focus({preventScroll:true});}
    }
    const keys=new Set(devices.map(device=>device.device_key));
    for(const [key,row]of rows)if(!keys.has(key)){row.remove();rows.delete(key);}
    for(const device of devices){
      let row=rows.get(device.device_key);
      if(!row){
        row=document.createElement("section");row.className="cast-device";row.dataset.castDevice=device.device_key;
        // One line per device; what is rarely changed opens below its name.
        row.innerHTML='<div class="cast-device-head"><span class="presentation-device-icon" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="3.5" width="20" height="14" rx="2.4"/><path d="M8 21h8M6.1 10.8a2.6 2.6 0 0 1 2.6 2.6M6.1 7.5a5.9 5.9 0 0 1 5.9 5.9"/></svg></span>'
          +'<div class="cast-device-copy"><h4><button type="button" class="cast-device-toggle" aria-expanded="false"></button></h4><p class="cast-device-summary"><span></span> <span class="cast-device-more" aria-hidden="true"><span></span><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg></span></p></div>'
          +'<button type="button" class="toolbar-button panel-header-pill" data-cast-connect></button></div><div class="cast-device-options" hidden>'
          +`<div class="cast-fields">${field("picture","cast.picture.help")}${field("mode","cast.delivery.help")}${field("size","cast.size.help")}${field("rate")}${field("frames")}${field("offset","mediaOutput.modeHelp")}</div>`
          +'<div class="cast-notice" role="status" hidden><p class="cast-mode-label"></p><button type="button" class="toolbar-button panel-header-pill" data-cast-notice></button></div>'
          +`<div class="cast-early" hidden><div class="settings-switch-row"><div class="settings-switch-name help-label cache-contextual-info-region"><span></span>${helpButton("cast.earlySwitch.help")}</div><label class="cache-preview-field"><input type="checkbox" role="switch" data-cast-early><span class="cache-preview-switch" aria-hidden="true"><span class="cache-preview-switch-thumb"></span></span></label></div><p class="cast-mode-label cast-early-note" role="status" hidden></p></div>`
          +'<div class="cast-compatibility"><div><p class="cast-field-title"></p><p class="cast-mode-label cast-found"></p></div><button type="button" class="toolbar-button panel-header-pill" data-cast-compatibility-test hidden></button></div>'
          +'<p class="cast-mode-label cast-this-run" hidden></p></div>';
        row.querySelector(".cast-device-options").id=`cast-device-options-${++hintIds}`;
        row.querySelector(".cast-device-toggle").setAttribute("aria-controls",row.querySelector(".cast-device-options").id);
        for(const head of row.querySelectorAll(".cache-contextual-info-region")){
          const button=head.querySelector("button"),bubble=head.querySelector("[role=tooltip]");
          bubble.id=`cast-choice-help-${++hintIds}`;button.setAttribute("aria-describedby",bubble.id);
          window.bindHostContextualInfo?.(head);
        }
        const early=row.querySelector("[data-cast-early]"),earlyName=row.querySelector(".cast-early .settings-switch-name");
        earlyName.firstElementChild.id=`cast-early-name-${++hintIds}`;
        early.setAttribute("aria-labelledby",earlyName.firstElementChild.id);
        early.setAttribute("aria-describedby",earlyName.querySelector("[role=tooltip]").id);
        row.querySelector("[data-cast-connect]").dataset.castConnect=device.device_key;
        rows.set(device.device_key,row);byId("cast-devices").append(row);
      }
      const toggle=row.querySelector(".cast-device-toggle");
      text(toggle,device.label);
      const selected=value.connected&&value.selected===device.device_key,connect=row.querySelector("[data-cast-connect]");
      // The connected device ends its connection where the others begin theirs.
      connect.disabled=Boolean(selected?pending||snapshot?.busy===true||actions.has(connect):rowBlocked);
      // Retry now stands above the list for the device whose network is gone.
      connect.hidden=waitingForNetwork()&&value.selected===device.device_key;
      text(connect,t(actions.has(connect)?"cast.working":selected?"cast.disconnect":"cast.connectShort"));
      connect.classList.toggle("action-destructive",Boolean(selected));
      // Rust projects whether the picture fixes the delivery (a composited
      // picture is always live; a refused composite is not locked). While
      // fixed, the choice shows the delivery in use; the stored choice applies
      // again when the picture returns to pure media.
      const preference=value.devices?.[device.device_key]||{},picture=preference.picture||"pure";
      const locked=deliveryLocked(device.device_key);
      // The connected device is here to be managed, so it starts open.
      const open=openDevice===null?selected:openDevice===device.device_key;
      toggle.setAttribute("aria-expanded",String(open));row.classList.toggle("is-open",open);row.querySelector(".cast-device-options").hidden=!open;
      const output=selected?state.data?.media_output:null,noDelay=output&&window.BilikaraMediaOutput?.dspUnavailable(output)||"";
      for(const button of row.querySelectorAll("[data-cast-help]")){
        const name=t(button.dataset.castHelp.replace(/\.?help$/i,""));
        button.setAttribute("aria-label",`${name} · ${t("common.moreInfo")}`);
        // An iPhone stops the App that left the screen, whatever the picture is.
        const away=button.dataset.castHelp==="cast.picture.help"&&document.documentElement.dataset.hostPlatform==="ios"?`\n${t("cast.picture.helpAway")}`:"";
        fillHelp(row.querySelector("#"+button.getAttribute("aria-describedby")),t(button.dataset.castHelp==="mediaOutput.modeHelp"&&noDelay||button.dataset.castHelp)+away);
      }
      const effective=["file","live"].includes(preference.effective_mode)?preference.effective_mode:preference.mode||"auto";
      const summary=row.querySelector(".cast-device-summary");
      text(summary.firstElementChild,`${t(`cast.mode.${effective}`)} · ${t(`cast.picture.${picture}`)}`);
      text(summary.querySelector(".cast-device-more > span"),t("cast.options"));
      // Rust names what did not play in this receiver's test and what this
      // machine cannot make. Insisting lifts both.
      const profile=value.profiles?.[device.device_key],machine=profile?.anyway?[]:value.machine?.refused||[],refusedHere=profile?.refused||[];
      const barred=value=>refusedHere.includes(value)?"Receiver":machine.includes(value)?"Machine":"";
      const option=(value,name)=>{const refused=barred(value);return {value,refused,name:refused?t(`cast.option.refused${refused}`,{value:name}):name};};
      const auto=name=>({value:"auto",name:name?t("cast.auto.with",{value:name}):t("cast.mode.auto")});
      paintChoice(row,"picture",[auto(),...["pure","transitions","composited"].map(name=>option(name,t(`cast.picture.${name}`)))],
        preference.picture_automatic===false?picture:"auto",preferencesBlocked);
      paintChoice(row,"mode",[auto(),...["live","file"].map(name=>option(name,t(`cast.mode.${name}`)))],
        locked?effective:preference.mode||"auto",preferencesBlocked||locked);
      // Rates belong to a picture that is composited throughout.
      const rates=[...value.bit_rates||[]].sort((a,b)=>a-b),frames=value.frame_rates||[],composited=picture==="composited";
      const heights=value.heights||[],height=profile?.height||heights[0],size=row.querySelector('[data-cast-field="size"]');
      size.hidden=!composited||!heights.length;
      if(heights.length)paintChoice(row,"size",[auto(`${heights[0]}p`),...heights.map(lines=>({value:lines,name:`${lines}p`}))],profile?.automatic?.height===false?height:"auto",preferencesBlocked);
      const mbps=rate=>`${rate/1000} Mbps`,fps=count=>t("cast.frames.value",{count});
      const automatic=profile?.automatic||{bit_rate:true,frame_rate:true},bitRate=profile?.bit_rate||value.bit_rates?.[0],frameRate=profile?.frame_rate||frames[0];
      row.querySelector('[data-cast-field="rate"]').hidden=!composited||!rates.length;
      row.querySelector('[data-cast-field="frames"]').hidden=!composited||!frames.length;
      const onlyRate=frames.length===1;
      if(rates.length)paintChoice(row,"rate",[auto(automatic.bit_rate?mbps(bitRate):""),...rates.map(rate=>({value:rate,name:mbps(rate)}))],automatic.bit_rate?"auto":bitRate,preferencesBlocked);
      if(frames.length)paintChoice(row,"frames",[...onlyRate?[]:[auto(automatic.frame_rate?fps(frameRate):"")],...frames.map(rate=>option(String(rate),fps(rate)))],onlyRate?frames[0]:automatic.frame_rate?"auto":frameRate,preferencesBlocked||onlyRate);
      // A whole song is made again with another delay, so that nothing is spliced there.
      const offset=row.querySelector('[data-cast-field="offset"]');
      offset.hidden=output?.target!=="cast"||output.delivery_mode==="file";
      if(!offset.hidden){
        paintChoice(row,"offset",["splice","gradual"].map(value=>({value,name:t(`mediaOutput.${value}`)})),output.offset_mode||"splice",preferencesBlocked||output.busy||Boolean(noDelay));
      }
      paintNotice(row,{selected,picture,preference,barred,automatic});
      paintEarlySwitch(row,preference,picture,preferencesBlocked);
      const tested=window.BilikaraCastSelfTest?.findings(t,profile?.tested)||"",test=row.querySelector("[data-cast-compatibility-test]");
      // What this machine is too slow for, as far as it is on offer.
      const slow=["transitions","composited","60"].filter(name=>value.machine?.refused?.includes(name)&&(name!=="60"||composited&&frames.includes(60))).map(name=>name==="60"?fps(60):t(`cast.picture.${name}`));
      const tooSlow=slow.length?t("cast.compatibility.machine",{list:window.BilikaraCastSelfTest?.list(slow)||slow.join()}):"";
      text(row.querySelector(".cast-field-title"),t("cast.compatibility"));
      const usable=tested===t("cast.compatibility.all"),invite=usable&&!composited&&!barred("composited");
      text(row.querySelector(".cast-found"),[tooSlow&&usable?"":tested||t("cast.compatibility.untested"),tooSlow,invite?t("cast.compatibility.tryComposited"):""].filter(Boolean).join("\n"));
      // The test itself shows, hides and disables its button.
      text(test,t(tested?"cast.compatibility.again":"cast.compatibility.start"));
      row.querySelector(".cast-compatibility").hidden=!tested&&!value.self_test;
      const thisRun=row.querySelector(".cast-this-run");
      text(thisRun,t("cast.optionsThisRun"));thisRun.hidden=device.preferences_persisted!==false;
    }
    const gatedKeys=new Set(gated.map(device=>device.device_key));
    for(const [key,row]of gatedRows)if(!gatedKeys.has(key)){row.remove();gatedRows.delete(key);}
    for(const device of gated){
      let row=gatedRows.get(device.device_key);
      if(!row){
        row=document.createElement("section");row.className="cast-device cast-gated";row.dataset.castGated=device.device_key;
        row.innerHTML='<div class="cast-room-line"><h4></h4><button type="button" class="toolbar-button panel-header-pill" data-cast-gated-scan></button></div><p class="cast-mode-label cast-gated-address"></p><p class="cast-mode-label cast-gated-hint" hidden></p>';
        row.querySelector("[data-cast-gated-scan]").addEventListener("click",event=>scanGated(row.dataset.address,event.currentTarget));
        gatedRows.set(device.device_key,row);byId("cast-devices").append(row);
      }
      row.dataset.address=device.address;
      text(row.querySelector("h4"),t("cast.gated.title"));
      text(row.querySelector(".cast-gated-address"),device.address);
      const scan=row.querySelector("[data-cast-gated-scan]");
      scan.disabled=Boolean(rowBlocked||snapshot?.connected);
      text(scan,t(actions.has(scan)?"cast.working":"cast.gated.scan"));
      const hint=row.querySelector(".cast-gated-hint"),hintText=!mobile&&gatedTarget===device.address&&!value.room_target?t("cast.gated.hint"):"";
      text(hint,hintText);hint.hidden=!hintText;
    }
    // The scanned code decides the receiver; say so when it is not the row chosen.
    const mismatch=byId("cast-gated-mismatch"),other=gatedTarget&&value.room_target&&value.room_target!==gatedTarget?value.room_target:"";
    text(mismatch,other?t("cast.gated.mismatch").replace("{address}",other):"");mismatch.hidden=!other;
    if(value.room_target&&value.room_target===gatedTarget)gatedTarget="";
    // The row never holds a button alone: after a search that was cancelled or found nothing as well.
    showSentence("cast-empty",!found&&!discovering()&&status.hidden);text(byId("cast-empty"),t("cast.empty"));
    for(const info of modal.querySelectorAll("[data-cast-network-info]")){
      const button=info.firstElementChild;
      button.setAttribute("aria-label",`Wi-Fi · ${t("common.moreInfo")}`);
      fillHelp(info.lastElementChild,t("cast.iosNetworkHelp"));
    }
    selfTest?.render();wake();
  }
  const mobile = ["android","ios"].includes(document.documentElement.dataset.hostPlatform);
  // The picture that fills the screen has the whole finger to itself.
  window.BilikaraSubTabSwipe?.dialog(modal,{row:".cast-views",moves:"#cast-body",allowed:()=>!modal.querySelector(".ktv-scan-view[popover]")});
  // The dialog either scans a code or lists devices; both lead to one connection.
  let view="scan",wasConnecting=false;
  let officialUrl="", officialOwner="", localLife=0, localAcquisition=false, localPrepare=false, qrResult=null;
  const scanner=window.BilikaraKtvScanner.surface({root:byId("ktv-host-scan-view"),prefix:"ktv-host",translate:t,
    onCamera:event=>void openScanner(event.currentTarget),
    onFile:(file,input)=>void action(scanner.gallery,async()=>{localAcquisition=true;setQrResult(null);try{await scanner.file(file);}finally{localAcquisition=false;input.value="";}}),
    onDecode:raw=>pending?(localAcquisition?handleQr(raw):stopScan()):action(scanner.gallery,()=>handleQr(raw)),
    onError:showError});
  function setQrResult(result) {
    qrResult = result;
    byId('ktv-host-qr-result').hidden = result === null;
    byId('ktv-host-qr-open').hidden = result?.kind !== 'web';
    byId('ktv-host-qr-copy').hidden = !['text','unsupported'].includes(result?.kind);
    byId('ktv-host-qr-hint').hidden = result?.vendor !== 'lebo';
    const preview = result?.preview ?? result?.value?.replace(/[\u202a-\u202e\u2066-\u2069]/g, '').slice(0,240) ?? '';
    byId('ktv-host-qr-preview').textContent = result ? t(`qr.${result.kind}`, {preview}) : '';
  }
  // The person confirms one address: another one asks again.
  let confirmedAddress="";
  // The room that is prepared, and the address it was typed as.
  let prepared={room:"",address:""};
  function addressConfirmed(){
    const typed=byId("cast-dlna-url").value.trim();
    return byId("cast-address-confirmed").checked&&(!typed||prepared.room===snapshot?.room_name&&prepared.address===typed);
  }
  function forgetConfirmation(){confirmedAddress="";byId("cast-address-confirmed").checked=false;}
  byId("cast-address-confirmed").addEventListener("change",event=>{confirmedAddress=event.target.checked?byId("cast-dlna-url").value.trim():"";});
  byId("cast-dlna-url").addEventListener("input",event=>{if(event.target.value.trim()!==confirmedAddress)forgetConfirmation();});
  async function handleQr(raw) {
    if (!opened || !mobile) return;
    const result = window.BilikaraKtvScanner.classify(raw);
    if (result.kind === 'purek') {
      if (active() || snapshot?.connected) setQrResult({kind:'roomBusy'});
      else await prepareLocal(result.value);
      return;
    }
    // Ordinary http(s) links, including LeBo's H5 casting page, keep the
    // open-link result. Vendor guidance is only for codes neither the Pure K
    // pairing nor the web handoff can use (third-party app schemes).
    if (result.kind === 'unsupported') {
      setQrResult(null);
      const ticket = localLife;
      const origin = result.preview || result.value.split(':', 1)[0] + ':';
      const classification = await request('/api/cast/classify-qr', {origin});
      if (ticket !== localLife || !opened) return;
      if (window.BilikaraKtvScanner.vendorHint(classification.code)) {
        throw Object.assign(new Error(), {code:classification.code});
      }
    }
    setQrResult(result);
  }
  function stopScan(){localLife++;scanner.stop();setQrResult(null);paint();}
  async function prepareLocal(raw,{manual=false}={}){
    if(!opened||(!mobile&&!manual)||active()||snapshot?.connected)return;
    const ticket=localLife;
    // A scanned code is another address than the typed one.
    if(!manual)forgetConfirmation();
    localPrepare=true;paint();
    try{
      const result=await request("/api/purek/prepare",{url:raw});
      if(ticket!==localLife||!opened)return;
      officialOwner="";officialUrl=window.BilikaraKtvScanner.validOfficial(result.authorization_url)?result.authorization_url:"";
      const value=await readState();
      if(ticket!==localLife||!opened){officialUrl="";return;}
      apply(value.cast_connection);applyAssistance(value.ktv_assistance);
      prepared={room:snapshot?.room_name,address:manual?raw:""};
      // The scanned room replaces an address typed before.
      if(!manual)byId("cast-dlna-url").value="";
      return result;
    }finally{localPrepare=false;paint();}
  }
  function stale(value){return retiredEpochs.has(value?.state_epoch)||(value?.state_epoch===snapshot?.state_epoch&&Number.isSafeInteger(value?.revision)&&value.revision<snapshot?.revision);}
  function apply(value){
    if(stale(value))return;
    if(snapshot?.connected!==value?.connected||snapshot?.room_name!==value?.room_name||snapshot?.state_epoch!==value?.state_epoch){actionError="";storedShown=false;showSentence("cast-error",false);}
    // A Remote can prepare another room: the address typed for the last one says nothing about it.
    const typed=byId("cast-dlna-url");
    if(!localPrepare&&value?.room_name&&prepared.address&&value.room_name!==prepared.room&&typed.value.trim()===prepared.address){typed.value="";forgetConfirmation();}
    // Without a typed address the tick is for the room shown.
    if(!confirmedAddress&&snapshot?.room_name!==value?.room_name)forgetConfirmation();
    if(snapshot?.state_epoch&&value?.state_epoch&&snapshot.state_epoch!==value.state_epoch){officialUrl="";officialOwner="";assistance={devices:[],session:null};retiredEpochs.add(snapshot.state_epoch);while(retiredEpochs.size>16)retiredEpochs.delete(retiredEpochs.values().next().value);}
    snapshot=value;if(state.data)state.data.cast_connection=value;
  }
  function applyAssistance(value){
    if(!value||value.host_epoch!==snapshot?.state_epoch||!Number.isSafeInteger(value.revision)||!Array.isArray(value.devices))return;
    if(value.revision<snapshot.revision||(value.host_epoch===assistance.host_epoch&&value.revision<assistance.revision))return;
    assistance=value;
  }
  const active=()=>["pending","approval_pending","accepted","authorization_pending","connecting","error"].includes(assistance.session?.status);
  const candidateKey=()=>assistance.candidate_owned===true&&assistance.authorization_link_available===true&&assistance.session?`${assistance.host_epoch}:${assistance.session.request_id}`:"";
  // Bind feedback to the program and receiver associated with the run. The
  // Rust result is retained in diagnostics even after its on-page context changes.
  let pipelineContext="", pipelineResultKey="", pipelineWasRunning=false;
  function paintPipelineCheck(){
    const row=byId("cast-pipeline-row"),button=row?.querySelector(".media-output-pipeline-test");
    if(!button)return;
    let line=row.querySelector(".media-output-pipeline-check");
    if(!line){line=document.createElement("p");line.className="media-output-pipeline-check";line.setAttribute("role","status");button.after(line);}
    const running=cast().pipeline_running===true,result=cast().pipeline_result;
    const data=state.data,item=data?.current_item;
    const context=JSON.stringify([data?.state_epoch,item?.id,item?.item_incarnation_id,
      data?.playback_generation,cast().selected,data?.media_output?.authorized]);
    if(running&&!pipelineWasRunning || !running&&!result){
      pipelineContext=context;
      pipelineResultKey="";
    }else if(pipelineContext!==context)pipelineContext="";
    pipelineWasRunning=running;
    let value="";
    let failure=false;
    if(running)value=t("mediaOutput.pipelineCheck.running");
    else if(result&&pipelineContext===context){
      if(result.ok===true){
        // How fast this machine is stays readable; that the link works does not.
        if("machine" in result)value=window.BilikaraCastSelfTest?.machine(t,result.machine)||"";
        const key=JSON.stringify(result);
        if(key!==pipelineResultKey)setAppMessage(t(result.sample_b==="verified"?"mediaOutput.pipelineCheck.passed":"mediaOutput.pipelineCheck.passedNoSample"));
        pipelineResultKey=key;
      }else if(result.code==="cast_no_media")value=castError(result.code);
      else if(result.code!=="cast_cancelled"){
        failure=true;
        value=t("mediaOutput.pipelineCheck.failed",{reason:castError(result.code)});
      }
    }
    line.classList.toggle("is-error",failure);
    line.hidden=!value;text(line,value);
    row.hidden=button.hidden&&line.hidden;
  }
  function paint(){
    paintPipelineCheck();
    const connected=snapshot?.connected===true,output=snapshot?.output,home=snapshot?.room_kind==="home";
    if(connected||officialOwner&&officialOwner!==candidateKey()){officialUrl="";officialOwner="";}
    const outputName = byId("cast-output-name");
    outputName.hidden = !snapshot?.room_name;
    text(outputName, snapshot?.room_name || "");
    const recovery=assistance.recovery?.available===true;
    byId("ktv-host-room-status").textContent=t(connected?"cast.connected":recovery?"ktv.recoveryAvailable":home?"purek.homeReady":snapshot?.room_name?"ktv.room.authorization_pending":"mediaOutput.status.notConnected");
    const reconnecting=Boolean(cast().auto_reconnect);
    const waiting=waitingForNetwork();
    if (waiting || reconnecting) text(byId("ktv-host-room-status"), t(waiting ? "cast.phase.waiting_network" : "cast.phase.recovering"));
    byId("ktv-host-room-status").dataset.tone = waiting ? "error" : connected && !reconnecting ? "on" : "";
    const entryKey=reconnecting?"cast.menuManage":canRetryNow()||canReconnectFresh()?"cast.reconnect":connected||mobile&&snapshot?.room_name?"cast.menuManage":"cast.connect";
    byId("cast-open").dataset.i18n=entryKey;byId("cast-open").textContent=t(entryKey);byId("cast-open").disabled=pending||(!reconnecting&&!discovering()&&snapshot?.busy===true);
    const scanning=view==="scan";
    const dialogKey=waiting||connected||snapshot?.room_name?"cast.manage":"cast.title";
    byId("cast-device-list").hidden=scanning;
    for(const tab of modal.querySelectorAll("[data-cast-view]")){
      const active=tab.dataset.castView===view;
      tab.setAttribute("aria-selected",String(active));tab.tabIndex=active?0:-1;tab.disabled=localPrepare;
      if(active)byId("cast-body").setAttribute("aria-labelledby",tab.id);
    }
    byId("cast-dialog-title").dataset.i18n=dialogKey;byId("cast-dialog-title").textContent=t(dialogKey);
    const help=byId("cast-dialog-acquisition-help");help.dataset.i18n=home?"purek.homeHelp":!scanning?"cast.devicesHelp":mobile?"ktv.hostLocalHelp":"ktv.hostHelp";fillHelp(help,t(help.dataset.i18n));
    const listed = connected && cast().renderers?.some(device => device.device_key === cast().selected);
    byId("cast-authorization-step").hidden=!snapshot?.room_name;
    byId("cast-room-name").parentElement.hidden=listed;
    byId("cast-room-name").textContent=snapshot?.room_name||"";
    const reason={cast_output_no_av_transport:"noAvTransport",cast_output_no_video_format:"noVideoFormat",cast_output_validation_required:"validationRequired",cast_output_context_changed:"contextChanged",cast_output_interrupted:"interrupted",cast_output_not_requested:"notRequested",cast_output_request_rejected:"requestRejected",cast_output_no_delivery:"noDelivery"}[output?.last_error];
    const label=reason||(["starting","streaming","paused","stopped","probing","unverified"].includes(output?.status)?output.status:output?.status==="error"?(output.last_error?.startsWith("cast_output_")?"pipelineFailed":"probeFailed"):"authorized");
    const brief={noAvTransport:"cast.outputBrief.noAvTransport",noVideoFormat:"cast.outputBrief.noVideoFormat",contextChanged:"mediaOutput.status.stopped",interrupted:"mediaOutput.status.error",notRequested:"mediaOutput.status.error",requestRejected:"mediaOutput.status.error",noDelivery:"mediaOutput.status.error",pipelineFailed:"mediaOutput.status.error",probeFailed:"mediaOutput.status.unverified",validationRequired:"mediaOutput.status.authorized"}[label]||`mediaOutput.status.${label}`;
    byId("cast-output-status").hidden=!connected||listed;
    byId("cast-output-status").textContent=t(snapshot?.connection_type==="dlna"&&["authorized","validationRequired"].includes(label)?"cast.connected":brief);
    byId("cast-output-details").hidden=!connected;byId("cast-output-details").textContent=t(
      connected&&state.data?.media_output?.available===false&&output?.status!=="error"
        ?"mediaOutput.backendUnavailable":`cast.output.${label}`);
    byId("cast-output-hint").hidden=!connected;byId("cast-media-controls").hidden=!connected;
    const probe=byId("cast-probe");probe.hidden=!connected;probe.disabled=pending||snapshot?.busy===true||output?.pipeline_level!=null;
    // Its own run and other actions only disable it; the row stays in its place.
    const probeable=connected&&output?.pipeline_level==null&&(snapshot.busy!==true||probe.hasAttribute("aria-busy"));
    probe.parentElement.hidden=listed && !probeable;
    // Its row in the list says everything about a listed device; the rest is
    // for a room that wants its screen back and for an output that failed.
    if(probe.parentElement.hidden&&!state.data?.media_output?.room_handoff&&!output?.last_error)byId("cast-authorization-step").hidden=true;
    probe.textContent=t(probe.hasAttribute("aria-busy")?"cast.working":"cast.output.probe");
    const waitBlocked=waiting&&(switching()||castWorking()||selfTest?.busy()||cast().self_test?.running);
    const submit=byId("cast-submit");submit.hidden=!snapshot?.room_name||(!connected&&recovery)||listed||waiting&&!scanning;
    submit.disabled=pending||waitBlocked||reconnecting||(cast().phase==="recovering"&&!canReconnectFresh())||snapshot?.busy===true&&!discovering()||assistance.session?.status==="connecting";
    submit.textContent=t(pending?"cast.working":canReconnectFresh()?"cast.reconnect":connected?"cast.disconnect":"ktv.check");submit.classList.toggle("cast-primary",!connected);submit.classList.toggle("action-destructive",connected&&!canReconnectFresh());
    // A name without a state or an action says nothing: the list names the device.
    if(!connected&&submit.hidden)byId("cast-authorization-step").hidden=true;
    // Beside Disconnect a Cancel would only repeat the close button, and beside
    // the one that ends an operation it would be a second Cancel.
    // A room that is kept but not connected is in no list: here it can be let go.
    const remove=byId("cast-remove");remove.hidden=submit.hidden||(connected&&!canReconnectFresh())||active()||!scanning&&listCancels();
    remove.disabled=submit.disabled&&!actions.has(submit);text(remove,t(actions.has(remove)?"cast.working":"common.remove"));
    byId("cast-remove").parentElement.hidden=submit.hidden;
    modal.classList.toggle("is-actions-empty",submit.hidden);
    // A local receiver prepare must finish before dismissal. Discovery and
    // camera permission keep their independent cancellation behavior.
    byId("cast-close").disabled=localPrepare||selfTest?.busy()||cast().self_test?.running===true;
    placeError();
    // A Remote-assisted check fails on the Host worker; show its stage here too.
    const stored=!connected&&!pending&&ofConnection(String(snapshot?.error_code||""))&&snapshot?.error_stage?snapshot.error_code:"";
    if(actionError||stored){
      const code=actionError||stored,key=messageKey(code),value=errorText(code,key),node=byId("cast-error");
      if(!actionError&&opened&&(node.hidden||!storedShown||node.textContent!==value)) recordHostDiagnosticError(key,code);
      paintError(code,value);
      showSentence("cast-error",opened);storedShown=!actionError;
    }
    else if(storedShown){showSentence("cast-error",false);storedShown=false;}
    // Its Cancel stands beside it: searching stays one press away.
    const later=byId("cast-network-retry"),gives=byId("cast-network-retry-cancel"),waits=retriesLater()&&(!pending||actions.has(gives));
    later.parentElement.hidden=!waits;text(later,waits?t("cast.networkRetry"):"");
    gives.disabled=actions.has(gives);text(gives,t(gives.disabled?"cast.working":"common.cancel"));
    byId("ktv-host-local-scan").hidden=!mobile||!scanning;
    scanner.setDisabled(pending||waitBlocked);
    byId("ktv-host-authorization").hidden=connected||home||!officialUrl&&!candidateKey();
    byId("ktv-host-load-authorization").hidden=!!officialUrl||!candidateKey();
    byId("ktv-host-load-authorization").disabled=pending||snapshot?.busy===true;
    byId("ktv-host-copy-authorization").hidden=!officialUrl;
    byId("ktv-host-copy-authorization").disabled=pending;
    byId("ktv-host-authorization-url").hidden=!officialUrl;
    byId("ktv-host-authorization-url").value=officialUrl;
    byId("cast-dlna-entry").hidden=connected;
    byId("cast-dlna-url").disabled=pending||waitBlocked||active();
    byId("cast-dlna-connect").disabled=pending||waitBlocked||active();
    byId("cast-address-confirmed").disabled=pending||waitBlocked||active();
    const s=assistance.session;
    // Rust keeps a backgrounded Remote's session through a bounded grace; say so
    // instead of reporting a disconnect, and name the reason when it expires.
    const sessionKey=s?.kind==="resume"&&s.status==="approval_pending"?"ktv.resumeApprovalPending"
      :s?.status==="disconnected"&&s.end_reason==="remote_away_timeout"?"ktv.session.awayExpired"
      :active()&&s?.remote_presence==="away"?"ktv.session.remoteAway"
      :home&&s?.status==="authorization_pending"?"purek.homeHelp":`ktv.session.${s?.status}`;
    byId("ktv-host-assistance").hidden=(mobile||!scanning)&&!s&&!recovery;
    byId("ktv-host-session").textContent=s?t(sessionKey):recovery?t("ktv.recoveryAvailable"):"";
    // Same-QR suppression keeps the session as is; only its error_code says so.
    const sameQr=s?.error_code==="purek_qr_unchanged";
    byId("ktv-host-session-error").hidden=!sameQr;
    text(byId("ktv-host-session-error"),sameQr?t("cast.receiverError.qr_unchanged"):"");
    for(const [id,visible]of[["ktv-host-approve",s?.status==="approval_pending"],["ktv-host-reject",s?.status==="approval_pending"],["ktv-host-cancel",active()&&s?.status!=="approval_pending"]]){byId(id).hidden=!visible;byId(id).disabled=pending;}
    byId("ktv-host-cancel").parentElement.hidden=!active();
    // Allowing a scan while a receiver is connected ends that connection.
    const replaces=s?.kind!=="resume"&&(connected||state.data?.media_output?.target==="cast"),approve=byId("ktv-host-approve");
    approve.textContent=t(s?.kind==="resume"?"ktv.approveResume":replaces?"ktv.approveReplace":"ktv.approve");approve.classList.toggle("cast-primary",!replaces);approve.classList.toggle("action-destructive",replaces);
    byId("ktv-host-empty").hidden=mobile||assistance.devices.some(device=>device.scan_eligible===true)||active();
    const list=byId("ktv-host-devices"),existing=new Map([...list.children].map(n=>[n.dataset.connectionId,n]));list.hidden=mobile;
    for(const device of mobile?[]:assistance.devices){
      let button=existing.get(device.connection_id);
      if(!button){button=document.createElement("button");button.type="button";button.className="toolbar-button cast-action";button.dataset.connectionId=device.connection_id;list.append(button);
        button.addEventListener("click",()=>void action(button,async()=>{applyAssistance(await request("/api/ktv/host",{operation:"invite",connection_id:device.connection_id}));}));}
      existing.delete(device.connection_id);
      const text=`${device.name} · ${t(device.transport==="internet"?"ktv.internetConnection":"ktv.localConnection")}`;
      const label=text+" · "+t(device.scan_eligible===true?"ktv.ask":"ktv.ineligible");
      if(button.textContent!==label)button.textContent=label;
      button.disabled=pending||active()||device.scan_eligible!==true;
    }
    for(const node of existing.values())node.remove();
    paintReceivers();
  }
  const errorKey=code=>["camera_secure","camera_permission","camera_denied","camera_blocked","camera_unavailable","camera_settings","camera_busy","camera_granted","qr_image","qr_too_large","qr_read","qr_not_found","qr_multiple","qr_timeout","qr_encoding","clipboard"].includes(code)?`ktv.error.${code}`
      :code.startsWith("purek_")&&["qr_invalid","qr_required","authorization"].includes(code.slice(6))?`cast.receiverError.${code.slice(6)}`:`ktv.error.${code.startsWith("ktv_")&&["busy","offline","stale","confirmation_required","secure_transport_required","scan_required","check_not_ready","resume_unavailable","receiver_connected"].includes(code.slice(4))?code.slice(4):"failed"}`;
  // The step that failed, in words. The code stays in the diagnostics.
  const messageKey=code=>{
    const hint=window.BilikaraKtvScanner.vendorHint(code);
    if(hint)return hint;
    if(code==="qr_open_failed")return "qr.openFailed";
    // Same-QR suppression after an explicit authorization failure; no code suffix.
    if(code==="purek_qr_unchanged")return "cast.receiverError.qr_unchanged";
    if(snapshot?.room_kind==="home"&&["purek_authorization","cast_purek_authorization_rejected"].includes(code))return "purek.homeAuthorizationFailed";
    if(code.startsWith("cast_")||["authorization_required","persistence_error"].includes(code))return castErrorKey(code);
    return errorKey(code);
  };
  // Nothing answered: which step waited for it says nothing more. No app may look at the Wi-Fi around an
  // iPhone, so there the reader has to know what can be wrong.
  const UNREACHED=["cast_network","cast_receiver_unreachable","cast_renderer_unavailable"];
  // Codes of a connection, whose snapshot names the step that failed.
  const ofConnection=code=>/^(?:purek_|cast_(?:output_|(?:network|http|protocol|protocol_info|renderer|receiver_fault|stopped|unavailable|identity_changed|not_authorized|busy|native_output_active|authorization_required|cancelled)$))/.test(code);
  const errorText=(code,key=messageKey(code))=>{
    if(UNREACHED.includes(code))return t(key);
    if(!ofConnection(code)||code.startsWith("purek_")&&key!==errorKey(code))return t(key);
    const stage=snapshot?.error_code===code&&["route","description","connection_manager","authorization","revalidation"].includes(snapshot?.error_stage)?snapshot.error_stage:"";
    return stage?t("cast.failedStep",{message:t(key),step:t(`cast.stage.${stage}`)}):t(key);
  };
  const paintError=(code,value)=>{
    const node=byId("cast-error");text(node,value);
    node.nextElementSibling.hidden=document.documentElement.dataset.hostPlatform!=="ios"||!UNREACHED.includes(code);
  };
  let actionError="",storedShown=false,atForm=false;
  // What went wrong stands with the state of the list and its buttons. Only a typed
  // address is answered at its form, and a scan under its picture.
  function placeError(){
    const line=byId("cast-error").parentElement,retry=byId("cast-network-retry").parentElement;
    const actions=byId("cast-wait-actions"),entry=byId("cast-dlna-entry");
    if(view==="devices"&&!atForm){if(line.previousElementSibling!==actions)actions.after(line,retry);}
    else if(retry.nextElementSibling!==entry)entry.before(line,retry);
  }
  // The wait had already gone on to its next attempt: that is what was asked for.
  const OVERTAKEN=["cast_not_waiting","cast_not_recovering"];
  function showError(error){
    if(error?.name==="AbortError")return;
    const code=String(error?.code||"");
    if(["camera_secure","camera_permission","qr_image","qr_too_large","qr_read","qr_not_found","qr_multiple","qr_timeout","qr_encoding"].includes(code)){scanner.stop();}
    if(!code&&!active()&&!snapshot?.busy&&!castWorking()){
      setAppMessage(errorText(code),true);
      return;
    }
    actionError=code;
    const key=messageKey(code);
    recordHostDiagnosticError(key,code);
    paintError(code,errorText(code,key));showSentence("cast-error",true);
  }
  const rowActions=()=>[discoverButton,byId("cast-cancel-operation")];
  // The button whose action runs. Disabled, it no longer holds the keyboard.
  let resting=null;
  async function action(button,work,{cancel=false}={}){
    if(button.disabled||actions.has(button)||pending&&!cancel)return;
    actions.add(button);pending=foregroundPending();actionError="";atForm=byId("cast-dlna-entry").contains(button);showSentence("cast-error",false);
    // On iOS a list that gets the focus opens its picker again, right after the choice.
    const picker=button.localName==="select"&&document.documentElement.dataset.hostPlatform==="ios";
    const wasOpen=opened,focused=!picker&&document.activeElement===button;
    if(focused)resting=button;
    const disabled=button.disabled;button.disabled=true;button.setAttribute("aria-busy","true");paint();
    try{await work();}catch(error){
      const overtaken=OVERTAKEN.includes(error?.code);
      if(overtaken||error?.code==="cast_revision_conflict")try{await refresh();}catch{/* Retain the original actionable error. */}
      if(!overtaken&&(!wasOpen||opened))showError(error);
    }
    finally{actions.delete(button);pending=foregroundPending();button.disabled=disabled;button.removeAttribute("aria-busy");paint();if(resting===button)resting=null;syncPresentation();
      // A button that is gone can hold the focus until the next frame.
      if(focused&&opened&&(document.activeElement===document.body||!document.activeElement?.getClientRects().length))
        [button,...([...rowActions(),byId("cast-network-retry-cancel")].includes(button)?rowActions():[])].find(node=>node.getClientRects().length&&!node.disabled)?.focus({preventScroll:true});}
  }
  // The dialog opens where a device was looked for last time.
  const VIEW_KEY="bilikara.cast.view";
  const lastView=()=>{try{return localStorage.getItem(VIEW_KEY)==="scan"?"scan":"devices";}catch{return "devices";}};
  function setView(next){
    if(view===next)return;
    view=next;if(next!=="scan"){stopScan();setQrResult(null);}
    if(opened)paint();
  }
  const startScan=()=>{
    setView("scan");
    if(mobile){void openScanner(scanner.capture);return;}
    void action(byId("cast-open"),async()=>{const r=await read("/api/ktv/host");const p=await r.json();if(!r.ok||!p.ok)throw Error();applyAssistance(p.data);});
  };
  const startDiscovery=()=>{if(!snapshot?.connected&&!discovering()&&!discoverButton.disabled)discoverButton.click();};
  function show(next=snapshot?.connected||snapshot?.room_name||waitingForNetwork()?"devices":"scan"){
    if(opened||!snapshot)return;setView(next);opened=true;previousFocus=document.activeElement;
    // The menu makes room for the dialog and comes back when it closes.
    menuWaits=state.presentationSettingsOpen===true;
    if(menuWaits){state.presentationSettingsOpen=false;syncPresentationPanelVisibility();}
    // The critical banner region (e.g. the startup session choice) paints above
    // dialogs and must stay operable. An inert ancestor cannot be undone below
    // it, so inert the app shell's other children instead of the whole shell.
    const banner=document.getElementById("critical-banner-region"),shell=banner?.parentElement;
    inert=[...document.body.children].filter(n=>n!==modal&&n.id!=="app-toast"&&!["SCRIPT","STYLE","LINK"].includes(n.tagName))
      .flatMap(n=>n===shell?[...n.children].filter(child=>child!==banner):[n]).map(n=>[n,n.inert]);inert.forEach(([n])=>{n.inert=true;});
    modal.classList.remove("hidden");paint();byId("cast-close").focus({preventScroll:true});window.BilikaraHostWindow?.postMessage("cast-open");
  }
  function close({force=false}={}){if(!opened||(localPrepare||selfTest?.busy()||cast().self_test?.running)&&!force)return;
    if (switching() && !force) void cancelCastOperation();
    stopScan();
    clearInterval(waitTimer);
    waitTimer = null;
    gatedTarget="";officialUrl="";officialOwner="";forgetConfirmation();byId("ktv-host-authorization-url").value="";actionError="";storedShown=false;resting=null;showSentence("cast-error",false);closeCacheAdvancedInfo();opened=false;modal.classList.add("hidden");inert.forEach(([n,v])=>{n.inert=v;});inert=[];
    if(menuWaits&&!force){state.presentationSettingsOpen=true;syncPresentationPanelVisibility();}
    menuWaits=false;
    // What opened the dialog may be gone once a device is connected.
    const target=[previousFocus,byId("cast-open"),byId("presentation-settings-toggle")].find(node=>node?.getClientRects().length&&!node.disabled);
    target?.focus({preventScroll:true});window.BilikaraHostWindow?.postMessage("cast-close");}
  // Opens the existing acquisition: the local scanner on a mobile Host, the
  // Remote assistance chooser on desktop. Pairing still waits for a scan.
  function scanGated(address,button){
    gatedTarget=address||"";setView("scan");paint();
    if(mobile){void openScanner(button);return;}
    const chooser=byId("ktv-host-devices");chooser.scrollIntoView?.({block:"nearest"});
    (chooser.querySelector("button:not([disabled])")||byId("ktv-host-pair"))?.focus({preventScroll:true});
  }
  async function openScanner(button){
    if(!opened||!mobile||pending)return;
    setQrResult(null);
    await action(button,()=>scanner.open());
  }
  // Keep a successfully prepared room in memory for an explicit reconnect.
  // The worker still revokes its receiver registration before disconnect settles.
  const disconnectConnected = () => castAction("disconnect",
    snapshot?.connection_type==="purek"?{retain_room:true}:{});
  byId("cast-open").addEventListener("click",()=>{
    if(cast().auto_reconnect||waitingForNetwork()){show("devices");return;}
    if(snapshot?.connected||mobile&&snapshot?.room_name){show("devices");return;}
    if(lastView()==="scan"){show("scan");startScan();return;}
    show("devices");startDiscovery();
  });
  const chooseView=next=>{
    if(next===view)return;
    try{localStorage.setItem(VIEW_KEY,next);}catch{/* The next visit starts with the list. */}
    if(next==="scan"){startScan();return;}
    setView("devices");if(!cast().renderers?.length)startDiscovery();
  };
  const viewTabs=modal.querySelector(".cast-views");
  viewTabs.addEventListener("click",event=>{const tab=event.target.closest("[data-cast-view]");if(tab)chooseView(tab.dataset.castView);});
  viewTabs.addEventListener("keydown",event=>{
    if(!["ArrowLeft","ArrowRight","Home","End"].includes(event.key))return;
    event.preventDefault();
    const tabs=[...viewTabs.children],at=tabs.indexOf(event.target.closest("[data-cast-view]"));
    const next=event.key==="Home"?0:event.key==="End"?tabs.length-1:(at+1)%tabs.length;
    chooseView(tabs[next].dataset.castView);tabs[next].focus();
  });
  byId("cast-close").addEventListener("click",close);
  byId("cast-remove").addEventListener("click",()=>void action(byId("cast-remove"),()=>castAction("disconnect")));
  let backdrop=false;
  // The dimmed Android/iOS backdrop node and the bare modal edge are one click-away target.
  const awayTarget=target=>target===modal||target===byId("cast-modal-backdrop");
  modal.addEventListener("pointerdown",event=>{backdrop=awayTarget(event.target);});
  modal.addEventListener("pointercancel",()=>{backdrop=false;});
  modal.addEventListener("click",event=>{if(backdrop&&awayTarget(event.target)&&!pending&&assistance.session?.status!=="approval_pending"&&!(officialUrl&&!snapshot?.connected))close();backdrop=false;});
  byId("ktv-host-load-authorization").addEventListener("click",()=>void action(byId("ktv-host-load-authorization"),async()=>{
    const owner=candidateKey(),ticket=localLife,s=assistance.session;
    if(!opened||!owner||!s)return;
    const result=await request("/api/ktv/host",{operation:"authorization_link",request_id:s.request_id,host_epoch:assistance.host_epoch});
    if(ticket!==localLife||!opened||candidateKey()!==owner)return;
    if(!window.BilikaraKtvScanner.validOfficial(result.authorization_url))throw Object.assign(new Error(),{code:"ktv_scan_required"});
    officialUrl=result.authorization_url;officialOwner=owner;
  }));
  byId("ktv-host-copy-authorization").addEventListener("click",()=>void action(byId("ktv-host-copy-authorization"),async()=>{
    if(!officialUrl)return;
    try{if(navigator.clipboard&&window.isSecureContext)await navigator.clipboard.writeText(officialUrl);
      else{const input=byId("ktv-host-authorization-url");input.focus();input.select();if(!document.execCommand("copy"))throw Error();}setAppMessage(t("purek.authorizationCopied"));}
    catch{throw Object.assign(new Error(),{code:"clipboard"});}
  }));
  byId('ktv-host-qr-open').addEventListener('click', () => void action(byId('ktv-host-qr-open'), async () => {
    if (!opened || qrResult?.kind !== 'web') return;
    const url = qrResult.value;
    scanner.stop();
    try {
      if (document.documentElement.dataset.hostPlatform === 'desktop' && window.BilikaraDesktopPlatform) {
        // Desktop shell's validated system-browser boundary (http(s) only).
        await window.BilikaraDesktopPlatform.openExternal(url);
      } else if (document.documentElement.dataset.nativeHost === 'true') {
        const bridge = document.documentElement.dataset.hostPlatform === 'android'
          ? window.BilikaraAndroidPlatform : window.BilikaraIosPlatform;
        if ((await bridge?.openQrWebLink?.(url))?.opened !== true) throw new Error();
      } else {
        window.open(url, '_blank', 'noopener,noreferrer');
      }
      setQrResult(null);
    } catch {
      throw Object.assign(new Error(), {code:'qr_open_failed'});
    }
  }));
  byId('ktv-host-qr-copy').addEventListener('click', () => void action(byId('ktv-host-qr-copy'), async () => {
    if (!opened || !['text','unsupported'].includes(qrResult?.kind)) return;
    await window.BilikaraDiagnosticsCopy.copyText(qrResult.value, {fallbackMessage:t('qr.copyFailed')});
  }));
  // A background exit pauses the camera; the scan view takes it back on return.
  document.addEventListener("visibilitychange",()=>{if(document.hidden&&!scanner.waitingForAndroidPermission()){localLife++;scanner.suspend();setQrResult(null);paint();}});
  window.addEventListener("pagehide",()=>{localLife++;scanner.stop();setQrResult(null);officialUrl="";officialOwner="";byId("ktv-host-authorization-url").value="";});
  byId("ktv-host-pair").addEventListener("click",event=>{event.stopPropagation();close();window.BilikaraHostLayout?.selectPage?.("playback");document.querySelector('[data-android-page="playback"]')?.click();setRemoteQrPinned(true);});
  for(const [id,operation]of[["ktv-host-approve","approve"],["ktv-host-reject","decline"],["ktv-host-cancel","cancel"]])byId(id).addEventListener("click",()=>void action(byId(id),async()=>{
    const s=assistance.session;if(!s)return;
    const command=operation==="approve"&&s.kind==="resume"?"approve_resume":operation;
    applyAssistance(await request("/api/ktv/host",{operation:command,request_id:s.request_id,host_epoch:snapshot.state_epoch,...(command==="approve"?{replace_connected:snapshot.connected===true||state.data?.media_output?.target==="cast"}:{})}));
  }));
  byId("cast-submit").addEventListener("click",()=>void action(byId("cast-submit"),async()=>{
    const s=assistance.session,epoch=assistance.host_epoch;
    if(snapshot?.connected||!active()){
      if(snapshot?.connected)await disconnectConnected();
      else await castAction("connect",{address_confirmed:addressConfirmed()});
      return;
    }
    const owner=`${epoch}:${s.request_id}`;
    try{
      if(epoch!==snapshot?.state_epoch)throw {code:"ktv_stale"};
      if(!["authorization_pending","error"].includes(s.status))throw {code:"ktv_check_not_ready"};
      if(assistance.candidate_owned!==true)throw {code:"ktv_scan_required"};
      applyAssistance(await request("/api/ktv/host",{operation:"check",request_id:s.request_id,host_epoch:epoch}));
    }catch(error){
      if(["ktv_stale","ktv_check_not_ready","ktv_scan_required","ktv_receiver_connected"].includes(error?.code)){
        if(officialOwner===owner){officialUrl="";officialOwner="";}
        try{await refresh();}catch{/* Keep the original action error. */}
      }
      throw error;
    }
  }));
  byId("cast-probe").addEventListener("click",()=>void action(byId("cast-probe"),()=>castAction("probe")));
  // Normalize the scanner's bare official URL before running native URL validation.
  const dlnaForm=byId("cast-dlna-form");
  dlnaForm.noValidate=true;
  dlnaForm.addEventListener("submit",event=>{
    event.preventDefault();
    if(pending||!opened||snapshot?.connected||active())return;
    const input=byId("cast-dlna-url");
    const result=window.BilikaraKtvScanner.classify(input.value);
    if(result.kind==="purek")input.value=result.value;
    if(!input.reportValidity())return;
    void action(byId("cast-dlna-connect"),async()=>{
      stopScan();
      const ticket=localLife,raw=input.value.trim();
      // A recognized casting web page (LeBo's H5 page) opens in the browser;
      // every other input keeps Rust's Pure K / DLNA validation.
      const web=window.BilikaraKtvScanner.webHandoff(raw);
      if(web){setQrResult(web);return;}
      const prepared=await prepareLocal(raw,{manual:true});
      // Rust classifies and validates the address; official Pure K flows keep
      // their existing authorization step and never take this direct path.
      if(ticket===localLife&&opened&&prepared?.connection_type==="dlna")await castAction("connect");
    });
  });
  discoverButton.addEventListener("click",event=>void action(event.currentTarget,()=>castAction("discover")));
  byId("cast-mark-problem").addEventListener("click",event=>void action(event.currentTarget,async()=>{
    const value=await request("/api/cast/mark-problem");
    setAppMessage(t("cast.problemMarked"));
    offerSafer(value?.safer);
  }).then(()=>{if(safer&&[document.body,byId("cast-mark-problem")].includes(document.activeElement))byId("cast-safer-apply").focus({preventScroll:true});}));
  byId("cast-safer-apply").addEventListener("click",event=>void action(event.currentTarget,async()=>{
    const {device_key,choice}=safer;
    if(choice.picture)await setDeviceMode(device_key,choice.picture,"cast.set_device_picture","picture");
    else if(choice.frame_rate)await setDeviceMode(device_key,choice.frame_rate,"cast.set_device_frame_rate","frame_rate");
    else await setDeviceMode(device_key,choice.mode);
    offerSafer(null);
  }).then(()=>{if(!safer&&[document.body,byId("cast-safer-apply")].includes(document.activeElement))byId("cast-mark-problem").focus({preventScroll:true});}));
  function cancelCastOperation(button=byId("cast-cancel-operation")) {
    const scan=discovering()||switching()&&cast().phase==="idle";
    return action(button, () => castAction("disconnect",
      scan?{discovery_operation_id:cast().operation_id}:{}), {cancel:true});
  }
  byId("cast-cancel-operation").addEventListener("click", () => void cancelCastOperation());
  byId("cast-network-retry-cancel").addEventListener("click", event => void cancelCastOperation(event.currentTarget));
  byId("cast-wait-reconnect").addEventListener("click", event => void action(event.currentTarget, () => castAction("retry-now")));
  byId("cast-wait-disconnect").addEventListener("click", event => void action(event.currentTarget, () => castAction("disconnect"), {cancel:true}));
  byId("cast-download-pacing-toggle").addEventListener("change", event => void setPacing(event.currentTarget));
  byId("cast-wifi-toggle").addEventListener("change", event => {
    const toggle = event.currentTarget, enabled = toggle.checked;
    void wifiActionClick(toggle, async () => {
      await request("/api/network/settings", {auto_switch_same_ssid: enabled});
      await refresh();
    });
  });
  byId("cast-detect-wifi").addEventListener("click", event => void wifiActionClick(event.currentTarget, detectSameSsid));
  byId("cast-open-wifi").addEventListener("click", event => void wifiActionClick(event.currentTarget,
    () => androidAction("openWifiSettings")));
  byId("cast-open-location").addEventListener("click", event => void wifiActionClick(event.currentTarget,
    () => androidAction("openLocationSettings")));
  byId("cast-location-settings").addEventListener("click", event => void wifiActionClick(event.currentTarget,
    () => window.BilikaraDesktopPlatform.openLocationSettings()));
  byId("cast-devices").addEventListener("click",event=>{
    const fixed=event.target.closest('[data-cast-field="mode"] > .runtime-settings-select-shell')?.closest("[data-cast-device]")?.dataset.castDevice;
    if(fixed&&deliveryLocked(fixed)){lockedMessage(fixed);return;}
    const oneRate=event.target.closest('[data-cast-field="frames"] > .runtime-settings-select-shell');
    if(oneRate&&cast().frame_rates?.length===1){setAppMessage(t("cast.frames.only",{count:cast().frame_rates[0]}));return;}
    const button=event.target.closest("button"),row=button?.closest("[data-cast-device]");
    if(!row||button.disabled||button.hasAttribute("data-cast-help"))return;
    if(button.matches(".cast-device-toggle")){openDevice=button.getAttribute("aria-expanded")==="true"?"":row.dataset.castDevice;paintReceivers();return;}
    if(button.hasAttribute("data-cast-compatibility-test")){selfTest?.open(button,row.dataset.castDevice);return;}
    const here=cast().connected&&cast().selected===row.dataset.castDevice;
    void action(button,()=>button.hasAttribute("data-cast-notice")?answerNotice(button,row)
      :here?disconnectConnected():castAction("connect",{device_key:row.dataset.castDevice}));
  });
  const choiceOf=event=>event.target.closest?.("[data-cast-choice]");
  const settleStep=()=>{if(!stepping)return;const {select,timer}=stepping;clearTimeout(timer);stepping=null;choose(select);};
  byId("cast-devices").addEventListener("change",event=>{
    const early=event.target.closest?.("[data-cast-early]");
    if(early){
      const key=early.closest("[data-cast-device]").dataset.castDevice,enabled=early.checked;
      void action(early,()=>setDeviceMode(key,enabled,"cast.set_device_early_switch","enabled"));
      return;
    }
    const select=choiceOf(event);
    if(!select)return;
    if(keyed!==select){choose(select);return;}
    clearTimeout(stepping?.timer);stepping={select,timer:setTimeout(settleStep,600)};
  });
  byId("cast-devices").addEventListener("keydown",event=>{
    const select=choiceOf(event);
    if(!select)return;
    keyed=["Enter"," ","Tab"].includes(event.key)?null:select;
    if(!keyed)settleStep();
  });
  byId("cast-devices").addEventListener("pointerdown",()=>{keyed=null;});
  byId("cast-devices").addEventListener("focusout",settleStep);
  document.addEventListener("keydown",event=>{
    if(!opened)return;
    if(document.getElementById("cast-self-test")?.open)return;
    if(event.key==="Escape"){event.preventDefault();event.stopPropagation();if(modal.querySelector(".cache-advanced-info.is-visible"))closeCacheAdvancedInfo();else close();return;}
    if(event.key!=="Tab")return;
    const nodes=[...modal.querySelectorAll("button,input,select,[tabindex='0']")].filter(n=>!n.disabled&&n.getClientRects().length),first=nodes[0],last=nodes[nodes.length-1];
    if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}
    else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}
    else if(!modal.contains(document.activeElement)){event.preventDefault();(event.shiftKey?last:first)?.focus();}
  },true);
  const hostPlatform=()=>document.documentElement.dataset.nativeHost==="true"?document.documentElement.dataset.hostPlatform:"";
  selfTest=window.BilikaraCastSelfTest?.create({snapshot:()=>state.data,translate:t,post:request,refresh,
    closeExternalScreen,externalScreenChanging,disconnect:payload=>castAction("disconnect",payload),castBusy:()=>pending||castWorking(),
    selfTestAvailable:()=>Boolean(cast().self_test),error:message=>setAppMessage(message,true),
    getReport:async()=>{const response=await read("/api/cast/self-test/report"),value=await response.json();if(!response.ok||!value.ok)throw value;return value.data;},
    // Phones hand the file to the system: iOS saves or shares it, the Android
    // App only shares it, because its page cannot download.
    saveReport:hostPlatform()==="android"?null:()=>hostPlatform()==="ios"
      ? window.BilikaraIosPlatform.saveCastReport()
      : saveTauriBackendDownload("/api/cast/self-test/download"),
    shareReport:hostPlatform()==="ios"&&window.BilikaraIosPlatform?.available?.()&&typeof window.BilikaraIosPlatform.shareCastReport==="function"
      ? anchor=>window.BilikaraIosPlatform.shareCastReport(anchor)
      : hostPlatform()==="android"&&typeof window.BilikaraAndroidPlatform?.shareCastReport==="function"
        ? ()=>window.BilikaraAndroidPlatform.shareCastReport():null,
    copyReport:(value,container)=>window.BilikaraDiagnosticsCopy.copyText(value,{container,fallbackMessage:t("service.diagnosticsFailed")})});
  // host-layout.js alone places these live controls in desktop Tools or phone
  // Settings. This module owns receiver actions and their presentation only.
  document.addEventListener("bilikara:i18n",paint);
  window.BilikaraCast={close,show,syncPresentation,requestOutput,settleOutput,sync(value){if(stale(value)){if(state.data)state.data.cast_connection=snapshot;return;}apply(value||null);section.hidden=!snapshot;if(!snapshot){close({force:true});wake();return;}
    applyAssistance(state.data?.ktv_assistance);
    // A connection that begins or waits is managed in the list, with its own options open.
    const connecting=snapshot.connected===true||waitingForNetwork()||["connecting","recovering"].includes(cast().phase);
    if(connecting&&!wasConnecting){openDevice=null;setView("devices");}
    wasConnecting=connecting;
    paint();syncCastPreferences();syncPresentation();if(assistance.session?.status==="approval_pending")show();}};
})();
