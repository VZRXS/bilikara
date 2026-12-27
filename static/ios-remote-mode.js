// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The peer Remote is an isolated native presentation, never a Host navigation.
   Rust's Host-only lease owns command admission and return identity. */
(() => {
  "use strict";
  function available(dataset, platform) {
    return dataset.nativeHost === "true" && dataset.hostPlatform === "ios"
      && platform?.available?.() === true && typeof platform.remoteMode?.open === "function"
      && typeof platform.remoteMode?.waitClosed === "function" && typeof platform.remoteMode?.documentId === "function";
  }
  function returnHold(snapshot) {
    const hold=snapshot?.remote_mode?.return_hold,item=snapshot?.current_item;
    return hold && hold.state_epoch===snapshot.state_epoch && hold.playback_generation===snapshot.playback_generation
      && hold.item_id===item?.id && hold.item_incarnation_id===item?.item_incarnation_id ? hold : null;
  }
  function restoreFrom(checkpoint, snapshot) {
    if(!returnHold(snapshot))return null;
    const item = snapshot?.current_item, program = snapshot?.playback_program;
    if (!checkpoint || checkpoint.state_epoch !== snapshot?.state_epoch
      || checkpoint.playback_generation !== snapshot.playback_generation
      || checkpoint.item_id !== item?.id || checkpoint.item_id !== program?.item_id
      || checkpoint.item_incarnation_id !== item?.item_incarnation_id
      || checkpoint.item_incarnation_id !== program?.item_incarnation_id
      || !checkpoint.variant_id || checkpoint.variant_id !== program?.selected_audio_variant_id
      || !Number.isFinite(checkpoint.current_time) || checkpoint.current_time < 0) return null;
    const duration = snapshot.player_status?.duration;
    return {itemId:item.id, itemIncarnationId:item.item_incarnation_id, variantId:checkpoint.variant_id,
      stateEpoch:snapshot.state_epoch, playbackGeneration:snapshot.playback_generation,
      currentTime:Number.isFinite(duration) && duration > 0 ? Math.min(checkpoint.current_time,duration) : checkpoint.current_time,
      wasPlaying:false};
  }
  const castIdle = value => !value || value.phase === "idle" && value.busy === false
    && value.connected === false && value.owns_playback === false
    && !value.self_test?.running && !value.pipeline_running;
  const outputIdle = value => castIdle(value.cast) && value.media_output?.busy !== true
    && !["cast","native"].includes(value.media_output?.target);
  // A check of this phone or of a receiver is no cast: nothing is there to
  // disconnect, so the switch ends it by itself.
  const checking = value => value.cast?.self_test?.running === true || value.cast?.pipeline_running === true
    || value.media_output?.target === "native";
  const casting = value => !checking(value) && (value.media_output?.target === "cast"
    || value.cast && (value.cast.phase !== "idle" || value.cast.connected === true || value.cast.owns_playback === true));

  // A BFCache restoration keeps this JS object but receives a new native
  // document. Old async work must not clear its presentation-close fence.
  function documentScope(readDocumentId) {
    let epoch=0,live=true;
    return {
      capture:()=>({epoch,documentId:readDocumentId()}),
      current:owner=>live && owner.epoch===epoch && owner.documentId===readDocumentId(),
      retire:()=>{live=false;epoch++;},
      resume:()=>{live=true;epoch++;},
    };
  }
  const aborted = () => new DOMException("Aborted", "AbortError");
  function checkAbort(signal) { if (signal?.aborted) throw aborted(); }
  function abortable(work, signal) {
    if (!signal) return Promise.resolve(work);
    if (signal.aborted) return Promise.reject(aborted());
    return new Promise((resolve,reject) => {
      const cancel = () => {signal.removeEventListener("abort",cancel);reject(aborted());};
      signal.addEventListener("abort",cancel,{once:true});
      Promise.resolve(work).then(value=>{signal.removeEventListener("abort",cancel);resolve(value);},
        error=>{signal.removeEventListener("abort",cancel);reject(error);});
    });
  }
  async function pauseAndEnter(target, {read, post, stopRoom, localPlaying, suspend, open, restore,
    documentId, clientId, attemptId, signal, isCurrent = () => true, now = () => performance.now(), wait = ms => new Promise(resolve => setTimeout(resolve,ms))}) {
    if (!/^[a-f0-9]{32}$/i.test(attemptId) || !clientId) throw Error("state");
    let lease = null, returned = false, beginAttempted = false;
    const check = () => {if(!isCurrent())throw aborted();checkAbort(signal);};
    check();
    const initial = await read();
    check();
    if (typeof initial?.state_epoch !== "string" || !Number.isSafeInteger(initial.playback_generation)) throw Error("state");
    const same = value => value.state_epoch === initial.state_epoch && value.playback_generation === initial.playback_generation
      && (value.current_item?.id || "") === (initial.current_item?.id || "");
    if (!outputIdle(initial) && !checking(initial)) throw Error("cast");
    if (initial.remote_mode?.active) throw Error("state");
    let value = initial;
    // While a check plays the song, this page keeps its own intent to play.
    const paused = value => !value.current_item || value.player_status?.is_paused !== false
      && (value.media_output?.target === "native" || !localPlaying());
    const next = async () => {
      await abortable(wait(120),signal);
      value = await read();
      check();
      if (!same(value)) throw Error("changed");
    };
    const pause = async () => {
      const deadline = now() + 20000;
      // Commands on their way come first: a song that is handed back brings its own pause.
      for (let asked = false; !paused(value) || value.player_control_command; await next()) {
        if (now() >= deadline) throw Error("pause");
        if (asked || value.player_control_command) continue;
        asked = true;
        await post("/api/player/control",{action:"pause",item_id:value.current_item.id,playback_generation:value.playback_generation});
      }
      check();
    };
    const endCheck = async () => {
      const deadline = now() + 20000;
      while (!outputIdle(value)) {
        if (casting(value)) throw Error("cast");
        if (now() >= deadline) throw Error("check");
        const test = value.cast?.self_test, output = value.media_output;
        try {
          if (test?.running) await post("/api/cast/self-test/cancel",{generation:test.generation});
          else if (output?.target === "native" && output.requested_target !== "local" && output.busy !== true) await post("/api/player/output",{target:"local"});
        } catch(error) { if (error?.status !== 409) throw error; }
        check();
        await next();
      }
    };
    // A receiver test holds the song itself; it goes before the pause.
    if (value.cast?.self_test?.running) await endCheck();
    await pause();
    if (!outputIdle(value)) { await endCheck(); await pause(); }
    await stopRoom();
    check();
    value = await read();
    check();
    if (!same(value) || !paused(value) || !outputIdle(value)) throw Error("changed");
    check();
    try {
      beginAttempted = true;
      lease = await post("/api/host/remote-mode",{action:"begin",document_id:documentId,attempt_id:attemptId,
        state_epoch:value.state_epoch,playback_generation:value.playback_generation,item_id:value.current_item?.id || ""});
      if (typeof lease?.lease_id !== "string" || lease.snapshot?.remote_mode?.active !== true) throw Error("state");
      check();
      // No native/legacy media is unloaded until Rust rejects new conflicts.
      // Cancelling stops only this handoff wait, never the existing renderer
      // retirement. Host's ordinary load fence still awaits its real receipt.
      await abortable(suspend(lease.snapshot),signal);
      check();
      const result = await open(target,lease.lease_id,signal);
      if(!isCurrent())throw aborted();
      if (result?.snapshot?.remote_mode?.active === false) {
        await restore(result);
        returned = true;
      }
      check();
      if (result?.status !== "returned") throw Error("handoff");
    } finally {
      if (beginAttempted && !returned && isCurrent()) {
        // A failed transport may hide an already committed begin. Read the
        // authority even when no reply reached this document. The random
        // attempt receipt prevents an older cleanup from ending a newer lease
        // made by this same document/client, not just a different Host page.
        const current = await read(), mode = current.remote_mode;
        const ownAttempt = isCurrent() && mode?.active && mode.document_id === documentId
          && mode.client_id === clientId && mode.attempt_id === attemptId;
        if (ownAttempt && (!lease || mode.lease_id === lease.lease_id)) {
          const result = await post("/api/host/remote-mode",{action:"end",document_id:documentId,lease_id:mode.lease_id});
          if(isCurrent())await restore(result);
        } else if (isCurrent() && lease && !mode?.active) {
          // The native release may have committed before its reply was lost.
          // Rust's exact idempotent receipt determines whether position still
          // belongs to the current paused program; never replay the JS copy.
          const result = await post("/api/host/remote-mode",{action:"end",document_id:documentId,lease_id:lease.lease_id});
          if(isCurrent())await restore(result);
        }
      }
    }
  }
  if (typeof module === "object" && module.exports) { module.exports = {available,restoreFrom,pauseAndEnter,documentScope}; return; }
  const platform = window.BilikaraIosPlatform;
  if (!available(document.documentElement.dataset,platform)) return;
  // A first snapshot may already report the old lease ended although UIKit
  // is still dismissing. Every newly admitted native Host document waits for
  // one explicit presentation-closed receipt before allowing its renderer.
  state.iosRemoteSuspended=true;
  const byId = id => document.getElementById("android-remote-"+id);
  const button=byId("switch"), dialog=byId("dialog"), confirm=byId("enter"), close=byId("close");
  const surface=byId("scanner"), warning=byId("confirmation"), status=byId("status"), force=byId("force");
  const guard=window.BilikaraExportGuard.createExportGuard([confirm]);
  let target="", ticket=0, active=false, recovering=false, initialState=true, attempt=null, presented=false;
  const scope=documentScope(()=>platform.remoteMode.documentId());
  warning.dataset.i18n="remoteMode.ios.warning";
  const heading = key => {const title=byId("title");title.dataset.i18n=key;title.textContent=t(key);};
  const message = key => {if(key)status.dataset.i18n=key;else delete status.dataset.i18n;status.textContent=key?t(key):"";};
  const read = async () => {
    const response=await fetchHostApi("/api/state",{cache:"no-store",headers:clientHeaders()});
    const body=await parseApiResponse(response,"/api/state");
    if(!response.ok||body.ok!==true)throw Error("state");
    return body.data;
  };
  async function restore(result,isCurrent=()=>true) {
    if(!isCurrent())return;
    if(!result?.snapshot || result.snapshot.remote_mode?.active)throw Error("state");
    acceptHostStateSnapshot(result.snapshot);
    const snapshot=state.data;
    // Snapshot order and exact identity win even when a newer SSE arrived
    // before the native close reply. Do not rebind an old item incarnation.
    if(snapshot?.remote_mode?.active)throw Error("changed");
    state.pendingPlaybackRestore=restoreFrom(result.restored ? result.checkpoint : null,snapshot);
    const hold=returnHold(snapshot);
    state.remoteModePausedItem=hold?.item_id || null;
    state.iosRemoteSuspended=false;
    render();
    if(state.hostPlaybackBootstrapRestartPending)await restartHostPlaybackAfterBootstrap();
    if(isCurrent() && state.pageHidePlaybackRestartRequired)await restartHostPlaybackAfterPageRestore();
  }
  async function recover(snapshot) {
    if(recovering || active || !snapshot?.remote_mode?.active && !state.iosRemoteSuspended)return;
    const owner=scope.capture(),isCurrent=()=>scope.current(owner);
    if(!isCurrent())return;
    recovering=true;state.iosRemoteSuspended=true;
    let nativeClosed=false;
    try {
      // A document replacement starts native close asynchronously. Its Runtime
      // lease can end before UIKit dismissal; wait for that separate boundary.
      await platform.remoteMode.waitClosed();
      if(!isCurrent())return;
      nativeClosed=true;
      const current=await read();
      if(!isCurrent())return;
      if(!current.remote_mode?.active){await restore({snapshot:current,restored:false},isCurrent);return;}
      if(current.remote_mode.lease_id!==snapshot?.remote_mode?.lease_id)throw Error("changed");
      const result=await apiPost("/api/host/remote-mode",{action:"recover",document_id:owner.documentId,lease_id:current.remote_mode.lease_id});
      if(isCurrent())await restore(result,isCurrent);
    } catch(error) {
      if(!isCurrent())return;
      const current=nativeClosed ? await read().catch(()=>null) : null;
      if(!isCurrent())return;
      if(current && !current.remote_mode?.active)await restore({snapshot:current,restored:false},isCurrent);
      else setAppMessage(t("remoteMode.ios.recoverFailed"),true);
    } finally {if(isCurrent())recovering=false;}
  }
  Object.defineProperty(window,"BilikaraIosRemoteMode",{value:Object.freeze({reconcile:snapshot=>{
    // Only page bootstrap automatically recovers an abandoned prior native
    // document. Later attempts own their cleanup; an unrelated SSE must not
    // dismiss a newly admitted session. The explicit switch can retry recovery.
    if(!initialState || !snapshot || active || recovering)return;
    initialState=false;
    void recover(snapshot);
  }})});
  function scannerError(error) {if(dialog.open && error?.name!=="AbortError")message("ktv.error."+(error?.code||"qr_read"));}
  function classify(raw) {
    const access=state.data?.remote_access||{};
    return window.BilikaraRemoteTarget?.classify(raw,[access.preferred_url,...(access.lan_urls||[])]);
  }
  async function decode(raw) {
    const current=++ticket, code=classify(raw);
    if(!code?.target){message("remoteMode."+(code?.kind||"invalid"));return;}
    if(window.BilikaraInternetRemoteHost?.ownsInvitation?.(code.target)){message("remoteMode.self");return;}
    if(!dialog.open || current!==ticket)return;
    target=code.target;scanner.stop();surface.hidden=true;confirm.hidden=warning.hidden=false;heading("remoteMode.enter");
    delete status.dataset.i18n;status.textContent=new URL(target).origin;confirm.focus();
  }
  const scanner=window.BilikaraKtvScanner.surface({root:surface,prefix:"remote-mode",translate:t,onDecode:decode,onError:scannerError,
    onCamera:()=>acquire(surface.querySelector(".ktv-scan-capture"),()=>scanner.open()),onFile:file=>acquire(scanner.gallery,()=>scanner.file(file))});
  async function acquire(control,work) {
    if(control.disabled||!dialog.open||target)return;
    ticket++;control.disabled=true;control.setAttribute("aria-busy","true");
    try{message("");await work();}catch(error){scannerError(error);}finally{control.disabled=false;control.removeAttribute("aria-busy");}
  }
  button.hidden=false;
  button.addEventListener("click",()=>{
    if(dialog.open||active||recovering)return;
    if(state.data?.remote_mode?.active || state.iosRemoteSuspended){void recover(state.data);return;}
    target="";heading("remoteMode.scan");surface.hidden=false;warning.hidden=confirm.hidden=force.hidden=true;
    confirm.dataset.i18n="remoteMode.enter";confirm.textContent=t("remoteMode.enter");message("");dialog.showModal();
    if(window.isSecureContext&&navigator.mediaDevices?.getUserMedia)void acquire(surface.querySelector(".ktv-scan-capture"),()=>scanner.open());
  });
  close.addEventListener("click",()=>dialog.close());
  window.BilikaraExportGuard.bindBackdropDismiss(dialog,()=>!active&&!recovering&&!guard.isBusy());
  dialog.addEventListener("close",()=>{if(active&&!presented)attempt?.abort();ticket++;scanner.stop();target="";button.focus();});
  window.addEventListener("bilikara:ios-remote-presented",()=>{presented=true;if(dialog.open)dialog.close();});
  document.addEventListener("visibilitychange",()=>{if(document.hidden)scanner.suspend();});
  window.addEventListener("pagehide",()=>{scope.retire();attempt?.abort();ticket++;scanner.stop();});
  window.addEventListener("pageshow",event=>{
    if(!event.persisted)return;
    state.iosRemoteSuspended=true;
    queueMicrotask(()=>{
      scope.resume();active=false;recovering=false;attempt=null;presented=false;initialState=true;
      confirm.dataset.i18n="remoteMode.enter";confirm.textContent=t("remoteMode.enter");
      window.BilikaraIosRemoteMode.reconcile(state.data);
    });
  },true);
  confirm.addEventListener("click",()=>{
    if(!target||!dialog.open||guard.isBusy())return;
    const destination=target;
    void guard.run(async()=>{
      const owner=scope.capture(),isCurrent=()=>scope.current(owner);
      active=true;presented=false;attempt=new AbortController();confirm.textContent=t("cast.working");delete confirm.dataset.i18n;
      try{
        if(window.BilikaraInternetRemoteHost?.ownsInvitation?.(destination))throw Error("self");
        // The code can expire, and this phone's addresses can change, while the
        // question is open. Native code checks again, but only after the pause.
        const code=classify(destination);
        if(!code?.target)throw Error(code?.kind);
        await pauseAndEnter(destination,{read,post:(path,body)=>apiPost(path,body,{timeoutMs:15000}),
          documentId:owner.documentId,clientId:state.clientId,signal:attempt.signal,isCurrent,
          attemptId:[...crypto.getRandomValues(new Uint8Array(16))].map(value=>value.toString(16).padStart(2,"0")).join(""),stopRoom:()=>window.BilikaraInternetRemoteHost.stop().catch(()=>{throw Error("room");}),
          localPlaying:()=>Boolean(state.hostPlaybackSession?.logicalPlayIntent&&state.hostPlaybackSession?.readyCommitted
            || [...document.querySelectorAll('#player-frame [data-player-role]')].some(media=>!media.paused)),
          suspend:async snapshot=>{
            state.iosRemoteSuspended=true;acceptHostStateSnapshot(snapshot);render();
            if(state.localNativeRetirement)await state.localNativeRetirement;
            if(state.nativeDocumentRetirement)await state.nativeDocumentRetirement;
          },
          open:(url,leaseId,signal)=>platform.remoteMode.open(url,leaseId,state.clientId,state.language,signal,state.theme),
          restore:result=>restore(result,isCurrent)});
      }catch(error){
        if(!isCurrent() || error.name==="AbortError")return;
        const name=error.message;
        const key=name==="cast"?"remoteMode.ios.castActive":["self","expired"].includes(name)?"remoteMode."+name
          :["state","pause","check","room","changed"].includes(name)?"remoteMode.fail."+name:"remoteMode.ios.failed";
        if(dialog.open)message(key);else setAppMessage(t(key),true);
      }finally{if(isCurrent()){active=false;attempt=null;presented=false;confirm.dataset.i18n="remoteMode.enter";confirm.textContent=t("remoteMode.enter");}}
    });
  });
})();
