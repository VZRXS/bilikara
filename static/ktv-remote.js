// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Remote presentation and local acquisition. Rust owns invitations, permissions,
// room credentials and all receiver I/O. Nothing here persists a QR/auth URL.
(() => {
  "use strict";
  const byId=id=>document.getElementById(id),dialog=byId("ktv-remote-modal");if(!dialog)return;
  const {writeLabel}=window.BilikaraExportGuard;
  // The shared Remote modal key dispatcher (remote.js); absent when this file loads alone.
  const modalLayers=typeof registerRemoteModal==="function"?{register:registerRemoteModal,opened:remoteModalOpened,closed:remoteModalClosed}:{register(){},opened(){},closed(){}};
  let view=null,room={status:"disconnected"},output=null,officialUrl="",notice="",wantScanner=false,busy=false,requesting=false,restoring=false,reconnecting=false,presenceSeq=document.hidden?2:1,life=0,expiry=null,previousFocus=null,scrollY=0,closing=false,ignoredCloses=0;
  const retiredEpochs=new Set(),retiredConnections=new Set(),closedRequests=new Set(),controllers=new Set();
  function remember(set,key,limit=32){set.add(key);while(set.size>limit)set.delete(set.values().next().value);}
  const active=status=>["pending","approval_pending","accepted","authorization_pending","connecting","error"].includes(status);
  const roomStates=new Set(["disconnected","authorization_pending","connecting","connected","capability_unverified","unsupported","error"]);
  const phases=new Set(["pending","approval_pending","accepted","authorization_pending","connecting","error","completed","declined","canceled","expired","disconnected"]);
  const scanner=window.BilikaraKtvScanner.surface({root:byId("ktv-scan-view"),prefix:"ktv",translate:t,
    onCamera:()=>void startScanner(),
    onFile:(file,input)=>{const ticket=life;void action(scanner.gallery,()=>scanner.file(file)).finally(()=>{if(ticket===life)input.value="";});},
    onDecode:raw=>busy?submit(raw,true):action(scanner.capture,()=>submit(raw,true)),onError:showError});
  const lan=()=>window.BilikaraRemoteTransport?.mode!=="internet";
  function binding(){return view?.session?{request_id:view.session.request_id,host_epoch:view.host_epoch}:null;}
  const canScan=()=>view?.capabilities?.scan===true&&room?.connected!==true;
  const ownsCandidate=()=>view?.candidate_owned===true&&["authorization_pending","error"].includes(view?.session?.status);
  function message(code){
    const hint=window.BilikaraKtvScanner.vendorHint(code);
    if(hint)return t(hint);
    if(room?.room_kind==="home"&&code==="purek_authorization")return t("purek.homeAuthorizationFailed");
    if(code==="purek_qr_unchanged")return t("cast.receiverError.qr_unchanged");
    const receiver=/^(?:purek_(qr_invalid|authorization)|cast_(description_invalid|network|http|identity_changed|busy|native_output_active|protocol|renderer))$/.exec(code||"");
    if(receiver)return t(`cast.receiverError.${receiver[1]||receiver[2]}`);
    const key=String(code||"").replace(/^ktv_/,"");return t(`ktv.error.${["busy","offline","stale","scan_required","resume_unavailable","secure_transport_required","camera_secure","camera_permission","camera_denied","camera_blocked","camera_unavailable","camera_settings","camera_busy","camera_granted","qr_image","qr_too_large","qr_read","qr_not_found","qr_multiple","qr_timeout","qr_encoding","clipboard","receiver_connected","away_expired","host_cancelled","session_ended","cancel"].includes(key)?key:"failed"}`);
  }
  function showError(error){if(error?.name==="AbortError")return;const text=message(error?.code);byId("ktv-remote-error").textContent=text;byId("ktv-remote-error").hidden=false;if(!dialog.open)setFormMessage(text,true);}
  function clearPrivate(){officialUrl="";byId("ktv-authorization-url").value="";byId("ktv-open-wechat").removeAttribute("href");byId("ktv-room-url").value="";scanner.stop();}
  const validOfficial = window.BilikaraKtvScanner.validOfficial;
  // Match the Room::dlna wire shape after classify() has validated the HTTP(S)
  // URL: RFC 1918 IPv4, optional port, and no credentials, query or fragment.
  function isLanDescription(raw, normalized){
    const address=new URL(normalized).hostname;
    if(!/^(?:\d{1,3}\.){3}\d{1,3}$/.test(address)||/[?#]/.test(normalized))return false;
    const [a,b]=address.split('.').map(Number);
    const privateAddress=a===10||(a===172&&b>=16&&b<=31)||(a===192&&b===168);
    return privateAddress&&!/[\u0000-\u001f\u007f-\u009f]/.test(raw)&&new TextEncoder().encode(raw).length<=4096;
  }
  let webResult=null;
  function showWeb(result){
    webResult=result;byId("ktv-qr-web").hidden=!result;byId("ktv-qr-web-hint").hidden=result?.vendor!=="lebo";
    byId("ktv-qr-web-preview").textContent=result?t("qr.web",{preview:result.preview}):"";
    if(result)byId("ktv-qr-web-open").href=result.value;else byId("ktv-qr-web-open").removeAttribute("href");
  }
  // A session error (for example same-QR suppression) is shown once per
  // request and code, whether it first arrives as the submission's own reply
  // or as a private frame. A later attempt owns the message: late or repeated
  // frames of the same request never paint a code already shown back over it.
  // `seen` records that a frame carried a code, so only Rust clearing it (not
  // a not-yet-updated view) retires the message.
  let sessionErrors={request:"",codes:new Set(),seen:false};
  function noteSessionError(request,code){
    if(sessionErrors.request!==request)sessionErrors={request,codes:new Set(),seen:false};
    sessionErrors.codes.add(code);
  }
  function paint(){
    const s=view?.session,status=s?.status,home=room?.room_kind==="home";
    const label=view?.connection_id?` · ${t(view.transport==="internet"||(!view.transport&&view.confidential)?"ktv.internet":"ktv.lan")}`:"";
    byId("ktv-room-status").textContent=t(view?(home&&room.status==="authorization_pending"?"purek.homeReady":`ktv.room.${room?.status||"disconnected"}`):"ktv.room.unavailable")+label;
    const locked=busy||restoring||reconnecting,owned=ownsCandidate();
    byId("ktv-session-status").textContent=notice?t(notice):reconnecting&&active(status)?t("ktv.session.reconnecting")
      :home&&status==="authorization_pending"?t("purek.homeHelp")
      :(["pending","accepted"].includes(status)?"":s?t(status==="completed"?`ktv.room.${room?.status||"disconnected"}`:status==="approval_pending"&&s.kind==="resume"?"ktv.resumeApprovalPending":`ktv.session.${status}`):"");
    byId("ktv-invitation").hidden=status!=="pending";
    byId("ktv-scanner").hidden=status!=="accepted"||!canScan();
    // A camera or a pending permission request belongs to this accepted scan only.
    if(byId("ktv-scanner").hidden&&(scanner.waitingForAndroidPermission()||!scanner.video.hidden))scanner.stop();
    byId("ktv-authorization").hidden=!owned||home||room?.connection_type!=="purek";
    byId("ktv-authorization-url").hidden=!officialUrl;
    byId("ktv-copy-authorization").hidden=!officialUrl;
    byId("ktv-load-authorization").hidden=Boolean(officialUrl);
    byId("ktv-check").hidden=!owned;
    writeLabel(byId("ktv-check"),t(byId("ktv-check").hasAttribute("aria-busy")?"cast.working":"ktv.check"));
    byId("ktv-cancel-session").hidden=!active(status)||status==="pending";
    byId("ktv-secure-fallback").hidden=view?.confidential!==false||!canScan();
    byId("ktv-menu-scan").hidden=room?.connected===true;
    const casting=room?.connected===true&&output?.target==="cast";
    writeLabel(byId("ktv-menu-state"),t(casting?"cast.phase.active":room?.connected===true?"cast.connected"
      :room?.status==="connecting"?"cast.phase.connecting":room?.status==="error"?"ktv.state.error":"ktv.state.none"));
    byId("ktv-menu-state").dataset.phase=room?.connected===true?"connected":room?.status||"";
    byId("ktv-menu-toggle").classList.toggle("is-active",room?.connected===true);
    // The state line already says when there is no room to read.
    byId("ktv-menu-help").hidden=!view;
    byId("ktv-menu-guidance").textContent=t(room?.connected===true?"ktv.deviceConnected":"ktv.remoteGuide");
    byId("ktv-menu-recovery").hidden=!view?.recovery_available||room?.connected===true;
    writeLabel(byId("ktv-menu-scan"),t(owned?(home?"purek.continuePairing":"ktv.continueAuthorization"):"ktv.scan"));
    byId("ktv-menu-resume").hidden=view?.capabilities?.resume!==true||!view?.recovery_available||active(status);
    byId("ktv-rescan").hidden=active(status)||!canScan();
    byId("ktv-photo-fallback").hidden=scanner.live();
    scanner.setDisabled(locked||!canScan()||status!=="accepted");
    byId("ktv-open-wechat").hidden=!officialUrl||!/MicroMessenger/i.test(navigator.userAgent);
    byId("ktv-share-authorization").hidden=!officialUrl||!window.isSecureContext||typeof navigator.share!=="function";
    for(const id of ["ktv-menu-scan","ktv-menu-resume","ktv-accept","ktv-rescan","ktv-import","ktv-submit-url","ktv-copy-authorization","ktv-load-authorization","ktv-share-authorization","ktv-check"])byId(id).disabled=locked||!canScan();
    byId("ktv-decline").disabled=locked;
    const footer=dialog.querySelector(":scope > .ktv-actions");footer.hidden=[...footer.children].every(node=>node.hidden);
    const later=byId("ktv-network-retry");later.hidden=s?.network_retry!==true;later.textContent=later.hidden?"":t("cast.networkRetry");
    const request=s?.request_id||"",code=s?.error_code||"";
    if(sessionErrors.request!==request)sessionErrors={request,codes:new Set(),seen:false};
    if(code){
      sessionErrors.seen=true;
      if(!sessionErrors.codes.has(code)&&!locked&&dialog.open){sessionErrors.codes.add(code);showError({code});}
    }else if(sessionErrors.seen){
      // Rust cleared the code (a new code succeeded): retire only its message.
      const node=byId("ktv-remote-error");
      if([...sessionErrors.codes].some(shown=>node.textContent===message(shown)))node.hidden=true;
      sessionErrors.codes.clear();sessionErrors.seen=false;
    }
  }
  function open(){
    if(dialog.open)return;
    previousFocus=document.activeElement;scrollY=window.scrollY;
    setRemoteMenuOpen(false);
    document.documentElement.classList.add("ktv-modal-open");dialog.showModal();modalLayers.opened("ktv");byId("ktv-remote-close").focus({preventScroll:true});
  }
  function retireActions(){
    life++;wantScanner=false;busy=false;requesting=false;
    for(const node of [byId("ktv-menu-scan"),byId("ktv-menu-resume"),...dialog.querySelectorAll("button")])if(node.__ktvAction){delete node.__ktvAction;node.removeAttribute("aria-busy");}
    for(const controller of controllers)controller.abort();controllers.clear();
  }
  function cleanupModal(restore){
    closeRemoteContextualInfo();
    clearTimeout(expiry);expiry=null;notice="";
    retireActions();clearPrivate();showWeb(null);
    document.documentElement.classList.remove("ktv-modal-open");
    modalLayers.closed("ktv");
    if(restore){
      window.scrollTo({top:scrollY,behavior:"instant"});
      const canReturn=previousFocus!==document.body&&previousFocus?.getClientRects().length&&!previousFocus.closest("[inert]")&&!previousFocus.matches(":disabled");
      const target=canReturn?previousFocus:byId("remote-menu-toggle");
      target?.focus({preventScroll:true});
    }
    paint();
  }
  async function post(operation,fields={},signal,connection=view?.connection_id){
    const controller=signal?null:new AbortController();if(controller)controllers.add(controller);
    let late=false;const timer=controller?setTimeout(()=>{late=true;controller.abort();},25000):null;
    try{
      const response=await fetch("/api/ktv/remote",{method:"POST",credentials:"same-origin",cache:"no-store",headers:clientHeaders({"Content-Type":"application/json"}),
        body:JSON.stringify({connection_id:connection||"",request:{operation,...fields},...(lan()?{presence_seq:presenceSeq}:{})}),signal:signal||controller.signal});
      const payload=await response.json();if(!response.ok||!payload.ok)throw Object.assign(new Error("KTV request failed"),{code:payload.code});
      return payload.data;
      // Closing the page abandons a request; a Host that never answers has failed it.
    }catch(error){throw late?Object.assign(new Error("KTV request timed out"),{code:"ktv_timeout"}):error;
    }finally{if(controller)controllers.delete(controller);clearTimeout(timer);}
  }
  function exit(notify=true){
    if(closing)return;closing=true;
    const bound=binding(),status=view?.session?.status;
    if(notify&&bound&&active(status))remember(closedRequests,bound.request_id);
    const wasOpen=dialog.open;if(wasOpen){ignoredCloses++;dialog.close();}cleanupModal(wasOpen);closing=false;
    if(notify&&bound&&active(status))void post(status==="pending"?"ktv.scan.decline":"ktv.scan.cancel",bound).then(presence).catch(error=>{
      // The Host may still hold this assistance: follow it again, so it can be ended here.
      if(endings[error?.code]||error?.code==="ktv_stale")return;
      closedRequests.delete(bound.request_id);
      if(error?.name!=="AbortError"&&binding()?.request_id===bound.request_id&&active(view.session.status))showError({code:"ktv_cancel"});
    });
  }
  // Rust's explicit answers that a LAN page's connection is gone, and the
  // reason shown for an active assistance. Nothing else retires a LAN view.
  const endings={ktv_away_expired:"ktv_away_expired",ktv_host_cancelled:"ktv_host_cancelled",ktv_offline:"ktv_session_ended"};
  function disconnected(code=null){
    if(view?.connection_id)remember(retiredConnections,view.connection_id);
    const lost=Boolean(endings[code])&&active(view?.session?.status);
    restoring=false;reconnecting=false;
    view=null;if(dialog.open)exit(false);else cleanupModal(false);
    paint();
    if(lost)showError({code:endings[code]});
  }
  // A new connection replaced the one this page lost while away. Ask Rust, as
  // the same page, why the old one ended instead of guessing.
  function explainReplaced(connection){
    const signal=typeof AbortSignal?.timeout==="function"?AbortSignal.timeout(25000):new AbortController().signal;
    void post("ktv.status.get",{},signal,connection).catch(error=>{if(endings[error?.code])showError({code:endings[error.code]});});
  }
  // The event stream dropped (typically a phone moving the page to another App).
  // Rust keeps this presence and its session through a bounded grace; keep the
  // view, dialog and private link until the stream rebinds or the grace expires.
  // A dropped stream stops the camera for good, unlike a background pause
  // (suspend): the rebound session may be revoked or replaced, so only a new
  // tap on the capture action opens it again.
  function away(){
    if(!view)return;
    reconnecting=true;scanner.stop();paint();
  }
  // Tell Rust the page is leaving the foreground. This is not a disconnect and
  // revokes nothing; the Host only shows the Remote as temporarily away.
  // An unloading document (non-persisted pagehide) can never rebind: leaving.
  // The page key and visibility sequence prove the same page and order the
  // report against a newer return; sendBeacon cannot carry the client header.
  function reportAway(leaving=false){
    if(!view?.connection_id)return;
    if(!lan()){window.BilikaraRemoteTransport.reportKtvAway?.(leaving);return;}
    const body=JSON.stringify({connection_id:view.connection_id,client_id:state.clientId,seq:presenceSeq,...(leaving?{leaving:true}:{})});
    try{if(navigator.sendBeacon?.("/api/ktv/away",new Blob([body],{type:"application/json"})))return;}catch{/* fall back */}
    fetch("/api/ktv/away",{method:"POST",credentials:"same-origin",keepalive:true,headers:clientHeaders({"Content-Type":"application/json"}),body}).catch(()=>{});
  }
  // fromStream: a frame of the current private stream (SSE or DataChannel).
  // Only such a frame ends the reconnecting state; an HTTP reply does not.
  function presence(next,fromStream=false){
    if(!next||!(/^[a-f0-9]{64}$/).test(next.connection_id)||!(/^[a-zA-Z0-9_-]{1,128}$/).test(next.host_epoch)||!Number.isSafeInteger(next.revision)||next.revision<0||!roomStates.has(next.room?.status))return;
    if(next.session&&(!(/^[a-f0-9]{64}$/).test(next.session.request_id)||next.session.connection_id!==next.connection_id||!phases.has(next.session.status)||!Number.isInteger(next.session.remaining_seconds)||next.session.remaining_seconds<0||next.session.remaining_seconds>300))return;
    if(retiredEpochs.has(next.host_epoch)||retiredConnections.has(next.connection_id))return;
    if(closedRequests.has(next.session?.request_id)&&active(next.session?.status))return;
    if(view&&next.host_epoch===view.host_epoch&&next.connection_id===view.connection_id&&next.revision<view.revision)return;
    const connectionChanged=view&&(view.connection_id!==next.connection_id||view.host_epoch!==next.host_epoch);
    if(view&&next.host_epoch!==view.host_epoch)remember(retiredEpochs,view.host_epoch,16);
    const changed=view?.session?.request_id!==next.session?.request_id||connectionChanged;
    // A Host restart or Internet reset needs no explanation; a LAN page that
    // lost an active assistance asks Rust for the actual reason.
    const replaced=connectionChanged&&reconnecting&&lan()&&next.host_epoch===view?.host_epoch&&active(view?.session?.status)?view.connection_id:null;
    if(fromStream||connectionChanged)reconnecting=false;
    if(connectionChanged){remember(retiredConnections,view.connection_id);if(dialog.open)exit(false);else cleanupModal(false);}
    else if(changed){clearPrivate();showWeb(null);if(view&&!requesting){if(dialog.open)exit(false);else cleanupModal(false);}}
    if(changed||view?.session?.status!==next.session?.status){notice="";byId("ktv-remote-error").hidden=true;}
    const {authorization_url,...safe}=next;view=safe;room=next.room||room;restoring=false;
    clearTimeout(expiry);expiry=null;
    if(active(next.session?.status)){
      const id=next.session.request_id;
      expiry=setTimeout(()=>{expiry=null;if(view?.session?.request_id===id)void refreshView();},Math.max(1000,((Number(next.session.remaining_seconds)||0)+1)*1000));
    }else if(next.session){clearPrivate();}
    if(next.session?.status==="pending")open();
    else if(wantScanner&&next.session?.status==="accepted")openScanner();
    paint();
    if(replaced)explainReplaced(replaced);
  }
  function openScanner(){wantScanner=false;byId("ktv-remote-error").hidden=true;open();paint();}
  async function action(button,work){
    if(busy)return;busy=true;const ticket=life,wasDisabled=button.disabled;
    notice="";
    const owner={};button.__ktvAction=owner;
    byId("ktv-remote-error").hidden=true;button.disabled=true;button.setAttribute("aria-busy","true");paint();
    try{await work();}catch(error){if(ticket===life)showError(error);}
    finally{if(ticket===life)busy=false;if(button.__ktvAction===owner){delete button.__ktvAction;button.removeAttribute("aria-busy");button.disabled=wasDisabled;}paint();}
  }
  async function submit(raw,scanned=false){
    scanner.stop();
    const {classify,webHandoff}=window.BilikaraKtvScanner;
    const result=scanned?classify(raw):webHandoff(raw);
    // Pure K stays on the Host path. LeBo takes precedence over DLNA, and
    // only other scanned web URLs open locally without ending assistance.
    const web=result?.kind==="web"&&(result.vendor==="lebo"||!isLanDescription(raw,result.value))?result:null;
    if(web&&web.vendor!=="lebo"){byId("ktv-room-url").value="";showWeb(web);return;}
    showWeb(null);
    if(view?.session?.status!=="accepted")throw Object.assign(new Error(),{code:"ktv_stale"});
    if(!canScan()||view?.capabilities?.submit!==true){scanner.stop();byId("ktv-room-url").value="";throw Object.assign(new Error(),{code:"ktv_stale"});}
    const ticket=life,bound=binding();
    if(web){
      byId("ktv-room-url").value="";showWeb(web);
      // The scan-stage handoff ends this assistance (bound cancel, no URL) so
      // the Host can use Find devices once the LeBo page has connected the TV.
      // Only Rust's confirmed end closes the request; a failed cancel keeps
      // following its later states and says how to end it on the Host.
      try{
        const result=await post("ktv.scan.cancel",bound);
        if(ticket!==life||binding()?.request_id!==bound.request_id)return;
        presence(result);
        if(binding()?.request_id===bound.request_id&&!active(view.session.status))remember(closedRequests,bound.request_id);
      }catch(error){
        if(error?.name==="AbortError"||ticket!==life||binding()?.request_id!==bound.request_id)return;
        byId("ktv-remote-error").textContent=t("ktv.error.handoff_cancel");byId("ktv-remote-error").hidden=false;
      }
      return;
    }
    // Never call the transport with pixels, filenames, blobs or image data.
    let response;
    // The Host's answer for this request counts as shown for its later frames.
    try{response=await post("ktv.scan.submit",{...bound,url:raw});}
    catch(error){if(error?.code)noteSessionError(bound.request_id,error.code);throw error;}
    if(ticket!==life||binding()?.request_id!==bound.request_id)return;presence(response);
    if(binding()?.request_id!==bound.request_id)return;
    officialUrl=validOfficial(response.authorization_url)?response.authorization_url:"";
    byId("ktv-authorization-url").value=officialUrl;
    if(officialUrl)byId("ktv-open-wechat").href=officialUrl;
    byId("ktv-room-url").value="";paint();
  }
  byId("ktv-menu-toggle").addEventListener("click",()=>{
    const toggle=byId("ktv-menu-toggle"),expanded=toggle.getAttribute("aria-expanded")!=="true";
    toggle.setAttribute("aria-expanded",String(expanded));toggle.classList.toggle("is-expanded",expanded);byId("ktv-menu-content").classList.toggle("hidden",!expanded);syncRemoteMenuBounds();
    if(expanded)void refreshView();
  });
  async function beginAssistance(resume=false){
    if(!canScan())throw Object.assign(new Error(),{code:"ktv_stale"});
    if(resume&&view?.capabilities?.resume!==true)throw Object.assign(new Error(),{code:"ktv_resume_unavailable"});
    const ticket=life,connection=view?.connection_id;
    if(!resume&&active(view?.session?.status)){await refreshView();if(ticket===life&&connection===view?.connection_id){open();paint();}return;}
    wantScanner=!resume;requesting=true;
    try{const next=await post(resume?"ktv.authorization.resume.request":"ktv.scan.request");if(ticket!==life||connection!==view?.connection_id)return;presence(next);open();}
    finally{if(ticket===life)requesting=false;}
  }
  for(const id of["ktv-menu-scan","ktv-rescan"])byId(id).addEventListener("click",()=>void action(byId(id),()=>beginAssistance()));
  byId("ktv-menu-resume").addEventListener("click",()=>void action(byId("ktv-menu-resume"),()=>beginAssistance(true)));
  byId("ktv-accept").addEventListener("click",()=>void action(byId("ktv-accept"),async()=>{const ticket=life,bound=binding();wantScanner=true;const result=await post("ktv.scan.accept",bound);if(ticket!==life||binding()?.request_id!==bound?.request_id)return;presence(result);if(view?.session?.status==="accepted")openScanner();}));
  byId("ktv-decline").addEventListener("click",()=>exit(true));byId("ktv-remote-close").addEventListener("click",()=>exit(true));byId("ktv-cancel-session").addEventListener("click",()=>exit(true));
  // An authorization under way ends only by its own buttons, not by a stray tap.
  window.BilikaraExportGuard?.bindBackdropDismiss(dialog,()=>!["approval_pending","authorization_pending","connecting"].includes(view?.session?.status),()=>exit(true));
  dialog.addEventListener("cancel",event=>{event.preventDefault();exit(true);});dialog.addEventListener("close",()=>{if(ignoredCloses){ignoredCloses--;return;}exit(true);});
  // Native dialogs can stack above an existing export/rating modal: the shared
  // Remote modal dispatcher gives Tab and Escape to the most recently opened
  // layer (an open info bubble closes first).
  modalLayers.register("ktv",{rank:8,native:true,isOpen:()=>dialog.open,root:()=>dialog,initialFocus:()=>byId("ktv-remote-close"),escape:()=>exit(true)});
  async function startScanner(){
    if(!canScan()||view?.session?.status!=="accepted")return;
    await action(scanner.capture,()=>scanner.open());
  }
  byId("ktv-submit-url").addEventListener("click",()=>void action(byId("ktv-submit-url"),()=>submit(byId("ktv-room-url").value.trim())));
  byId("ktv-room-url").addEventListener("keydown",event=>{if(event.key==="Enter"){event.preventDefault();byId("ktv-submit-url").click();}});
  byId("ktv-check").addEventListener("click",()=>void action(byId("ktv-check"),async()=>presence(await post("ktv.authorization.check",binding()))));
  byId("ktv-load-authorization").addEventListener("click",()=>void action(byId("ktv-load-authorization"),async()=>{
    const ticket=life,bound=binding(),result=await post("ktv.authorization.link.get",bound);
    if(ticket!==life||binding()?.request_id!==bound?.request_id||!ownsCandidate())return;
    officialUrl=validOfficial(result.authorization_url)?result.authorization_url:"";
    byId("ktv-authorization-url").value=officialUrl;
    if(officialUrl)byId("ktv-open-wechat").href=officialUrl;
  }));
  byId("ktv-copy-authorization").addEventListener("click",()=>void action(byId("ktv-copy-authorization"),async()=>{
    if(!officialUrl)return;
    try{if(navigator.clipboard&&window.isSecureContext)await navigator.clipboard.writeText(officialUrl);
      else{const input=byId("ktv-authorization-url");input.focus();input.select();if(!document.execCommand("copy"))throw Error();}}
    catch{throw Object.assign(new Error(),{code:"clipboard"});}
    notice="purek.authorizationCopied";
  }));
  byId("ktv-share-authorization").addEventListener("click",()=>void action(byId("ktv-share-authorization"),async()=>{if(officialUrl)await navigator.share({url:officialUrl});}));
  new MutationObserver(()=>{if(byId("remote-menu-panel").classList.contains("hidden")){byId("ktv-menu-toggle").setAttribute("aria-expanded","false");byId("ktv-menu-toggle").classList.remove("is-expanded");byId("ktv-menu-content").classList.add("hidden");}}).observe(byId("remote-menu-panel"),{attributes:true,attributeFilter:["class"]});
  document.addEventListener("bilikara:i18n",()=>{if(webResult)showWeb(webResult);paint();});
  window.addEventListener("bilikara:ktv-disconnected",()=>disconnected());
  async function refreshView(){
    if(!view&&window.BilikaraRemoteTransport?.mode!=="internet")return;
    const ticket=life,connection=view?.connection_id;
    try{const next=await post("ktv.status.get");if(ticket===life)presence(next);}
    catch(error){
      if(error?.name==="AbortError"||error?.code==="ktv_timeout"||ticket!==life||view?.connection_id!==connection)return;
      if(!lan()&&!window.BilikaraRemoteTransport?.supportsKtvPresence?.()){disconnected();return;}
      // LAN: a network error, 503 or bad reply never retires the connection, in
      // any order with the stream; the private stream remains the authority.
      // Only Rust's explicit answer that this page's connection is gone does.
      if(!endings[error?.code])return;
      disconnected(error.code==="ktv_offline"&&!reconnecting?null:error.code);
    }
  }
  function suspendPage(persisted=true){
    advance(true);reportAway(!persisted);
    suspendView();
  }
  function suspendView(){
    restoring=true;
    const wasOpen=dialog.open;if(wasOpen){ignoredCloses++;dialog.close();}
    cleanupModal(wasOpen);
  }
  // Odd sequences are foreground, even ones background, and they only grow.
  // The window capture listener runs before any document listener, so the
  // reconnecting stream and the first read already carry the new sequence.
  function advance(hidden){presenceSeq++;if((presenceSeq%2===0)!==hidden)presenceSeq++;}
  window.addEventListener("visibilitychange",()=>{advance(document.hidden);if(document.hidden)reportAway();},true);
  // The App's own camera permission request may briefly hide the page; that
  // pending request is kept (it holds no camera) within the same scan.
  document.addEventListener("visibilitychange",()=>{if(document.hidden){if(!scanner.waitingForAndroidPermission())scanner.suspend();}else void refreshView();});
  function restorePage(){advance(false);return refreshView();}
  window.BilikaraKtvRemote=Object.freeze({presence:next=>presence(next,true),disconnected,away,transportAway(){retireActions();away();},suspendPage,restorePage,presenceSeq:()=>presenceSeq,room(value,media=null){if(roomStates.has(value?.status))room=value;output=media;paint();}});paint();
})();
