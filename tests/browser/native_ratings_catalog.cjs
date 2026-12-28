"use strict";
// Real desktop HTTP + typed Internet dispatch + rendered shared Host/LAN Remote.
// Played records are trusted synthetic storage, never evidence of media playback.
const assert = require("node:assert/strict"), fs = require("node:fs/promises"), path = require("node:path"), os = require("node:os");
const {spawn} = require("node:child_process"), {once} = require("node:events"), {createInterface} = require("node:readline");
const {randomUUID} = require("node:crypto"), {chromium, request} = require("playwright");
const evidence=path.resolve(process.argv[2]), control=process.env.CATALOG_FIXTURE_CONTROL;
const bvid="BV1xx411c7mD", url=`https://www.bilibili.com/video/${bvid}`;
const shutdown="synthetic-rating-shutdown";
const pause=ms=>new Promise(r=>setTimeout(r,ms));
async function fixture(query) {return (await fetch(control+"/fixture/"+query)).json();}
async function stats() {return fixture("stats");}
async function until(fn, label, timeout=5000) {const deadline=performance.now()+timeout;do{if(await fn())return;await pause(25);}while(performance.now()<deadline);throw Error("Timed out: "+label);}
(async()=>{
 const temporary=await fs.mkdtemp(path.join(os.tmpdir(),"native-ratings-catalog-"));
 const home=path.join(temporary,"native"),legacy=path.join(temporary,"legacy");
 let child, lines, browser, ready, stderr="";
 const played=Array.from({length:10},(_,i)=>({key:`played-${i}`,item_id:`played-${i}`,bvid,title:"Trusted played fixture",display_title:"Trusted played fixture",part_title:"on vocal",original_url:url,resolved_url:url,aid:123,cid:456,page:1,played_at:i+1,threshold_reached:i!==8}));
 await fs.mkdir(path.join(legacy,"data/played_sessions"),{recursive:true});
 await fs.writeFile(path.join(legacy,"data/session_users.json"),JSON.stringify({session_users:["Alice","Bob"]}));
 await fs.writeFile(path.join(legacy,"data/gatcha_uids.json"),JSON.stringify({schema_version:2,uids:[],profiles:{}}));
 await fs.writeFile(path.join(legacy,"data/played_sessions/played-synthetic.json"),JSON.stringify({session_started_at:1,items:played}));
 await fs.writeFile(path.join(legacy,"data/playlist_backup.json"),JSON.stringify({current_item:null,playlist:[],played_session:{file:"played-synthetic.json",session_started_at:1},updated_at:12}));
 const http=await request.newContext();
 const api=async(route,body,cookie,method)=>{
  const r=await http.fetch(ready.baseUrl+route,{method:method||(body===undefined?"GET":"POST"),headers:{Cookie:cookie||""},...(body===undefined?{}:{data:body})});
  return {status:r.status(),body:await r.json()};
 };
 const okay=async(route,body,cookie)=>{const r=await api(route,body,cookie);assert.equal(r.status,200,route+": "+JSON.stringify(r.body));return r.body.data;};
 let hostCookie,remoteCookie;
 const rating=(id=0,user="Alice",score=4)=>({session_user_name:user,play_id:`played-${id}`,bvid,score});
 const postRating=(body,cookie=hostCookie)=>api("/api/rating/submit",body,cookie);
 const add=(body={},cookie=hostCookie)=>api("/api/playlist/add",{url,requester_name:"Alice",...body},cookie);
 let seq=0;const peer="rating-peer",epoch="abcdefghijklmnopqrstuv";
 const send=(kind,body={},profilePeer=peer)=>api("/api/internet-remote/dispatch",{peer_id:profilePeer,lane:"control",message:JSON.stringify({v:1,lane:"control",epoch,seq:++seq,id:randomUUID(),kind,body})},hostCookie);
 try {
  assert.ok(path.isAbsolute(process.env.BILIKARA_TEST_NATIVE_HOST || ""), "current Cargo artifact from run_native_ratings_catalog.mjs is required");
  child=spawn(process.env.BILIKARA_TEST_NATIVE_HOST,["--import-from",legacy,"--data-dir",home,"--static-dir",path.resolve("static"),"--port","0"],{env:{...process.env,BILIKARA_SHUTDOWN_TOKEN:shutdown},stdio:["ignore","pipe","pipe"]});
  child.stderr.on("data",d=>{stderr=(stderr+d).slice(-12000);});lines=createInterface({input:child.stdout});
  ready=JSON.parse(await Promise.race([once(lines,"line").then(v=>v[0]),once(child,"exit").then(()=>{throw Error(stderr);})]));
  assert.equal(ready.backend,"rust");
  const {HttpClient}=await import("../native_host_support.mjs");
  const bootstrapClient=new HttpClient(ready.baseUrl);
  assert.equal((await bootstrapClient.request(ready.bootstrapUrl)).status,200);
  hostCookie=[...bootstrapClient.cookies].map(([key,value])=>`${key}=${value}`).join("; ");
  await okay("/api/session/startup-choice",{choice:"continue"},hostCookie);
  let state=await okay("/api/state",undefined,hostCookie);
  // Current native capabilities describe operations; authorization is checked below.
  assert.equal(state.capabilities.song_rating,true);assert.equal(state.capabilities.catalog_write,true);assert.equal(state.capabilities.maintenance,true);
  assert.equal((await stats()).calls.length,0,"startup/imported played records must not upload");
  const remoteClient=new HttpClient(ready.baseUrl);
  assert.equal((await remoteClient.request(state.remote_access.lan_urls[0].replace(/http:\/\/[^/]+/,ready.baseUrl))).status,200);
  remoteCookie=[...remoteClient.cookies].map(([key,value])=>`${key}=${value}`).join("; ");
  assert.equal((await postRating(rating(),remoteCookie)).status,403);
  await okay("/api/remote-identity/register",{name:"Remote"},remoteCookie);
  assert.equal((await postRating(rating(),"forged=cookie")).status,403);
  assert.equal((await postRating(rating(),"")).status,403);
  for(const patch of [{score:0},{score:6},{score:1.5},{play_id:"forged"},{bvid:"BV1xx411c7mE"},{session_user_name:"forged"}])assert.notEqual((await postRating({...rating(),...patch})).status,200);
  assert.equal((await postRating(rating(8))).body.code,"rating_not_eligible");
  for(const [route,method] of [["/api/rating/submit","GET"],["/api/rating/submit","PUT"],["/api/rating/admin","POST"],["/api/app/update/finish","POST"],["/api/app/execute","POST"],["/api/admin-maintenance/trigger","POST"],["/api/bilikara-secret/verify","POST"]])assert.notEqual((await api(route,method==="GET"?undefined:{},hostCookie,method)).status,200,route);
  for(const route of ["/api/app/update/check","/api/cache-downloader/prepare","/api/internet-remote/peer/open"])assert.equal((await api(route,{download_source:"downkyi"},remoteCookie)).status,403,route);
  assert.equal((await stats()).calls.length,0);
  await fixture("control?rating=hold");
  let settled=false,pendingResult;const pending=postRating(rating()).then(r=>{settled=true;pendingResult=r;return r;});
  await until(async()=>{assert.equal(settled,false,JSON.stringify(pendingResult));return (await stats()).calls.length===1;},"rating reaches TLS fixture");
  assert.equal(settled,false,"no acceptance before service result");
  assert.equal((await postRating(rating())).body.code,"rating_pending");
  await okay("/api/state",undefined,hostCookie); // Network I/O releases AppState.
  await fixture("control?rating=release");assert.equal((await pending).body.data.success,true);
  assert.equal((await postRating(rating())).body.data.duplicate,true);assert.equal((await stats()).calls.length,1);
  for(const mode of ["http_failure","body_failure"]){
   await fixture(`control?rating_mode=${mode}`);
   const failed=await postRating(rating(1));assert.equal(failed.status,503);assert.equal(failed.body.code,"rating_unavailable");assert.ok(!JSON.stringify(failed).includes("fixture-private"));
  }
  await fixture("control?rating_mode=success");assert.equal((await postRating(rating(1))).body.data.success,true);
  assert.equal((await postRating(rating(2,"Alice"),remoteCookie)).status,200);
  assert.equal((await stats()).calls.at(-1).body.session_user_name,"Remote","Remote cannot select Alice");
  await okay("/api/remote-identity/rename",{name:"Renamed"},remoteCookie);
  assert.equal((await postRating(rating(2,"Bob"),remoteCookie)).body.data.duplicate,true);
  await okay("/api/internet-remote/peer/open",{peer_id:peer,epoch,profile:"controller"},hostCookie);
  assert.notEqual((await send("rating.submit",{play_id:"played-3",score:4})).status,200);
  assert.equal((await send("session.set_identity",{name:"Internet"})).status,200);
  assert.equal((await send("session.set_identity",{name:"Alice"})).status,200);
  const sharedBefore=(await stats()).calls.length;
  assert.equal((await send("rating.submit",{play_id:"played-0",score:5})).body.data.data.duplicate,true);
  assert.equal((await stats()).calls.length,sharedBefore,"HTTP and typed Remote share one ledger");
  assert.equal((await send("session.set_identity",{name:"Internet"})).status,200);
  const typed=await send("rating.submit",{play_id:"played-3",score:4});assert.equal(typed.body.data.data.success,true,JSON.stringify(typed));
  assert.equal((await send("rating.submit",{play_id:"played-3",score:2})).body.data.data.duplicate,true);
  for(const body of [{play_id:"forged",score:4},{play_id:"played-3",score:0},{play_id:"played-3",score:4,session_user_name:"Alice"}])assert.notEqual((await send("rating.submit",body)).status,200);
  await okay("/api/internet-remote/peer/open",{peer_id:"audience",epoch,profile:"viewer"},hostCookie);
  assert.notEqual((await send("rating.submit",{play_id:"played-3",score:4},"audience")).status,200);
  await fixture("control?rating_mode=http_failure");assert.equal((await send("rating.submit",{play_id:"played-4",score:4})).status,503);
  await fixture("control?rating_mode=success");assert.equal((await send("rating.submit",{play_id:"played-4",score:4})).body.data.data.success,true);
  // Login remains independent of Catalog publication.
  const beforeLogin=(await stats()).calls.length;
  await okay("/api/bbdown/login/start",{},hostCookie);
  await until(async()=>JSON.stringify((await okay("/api/state",undefined,hostCookie)).bbdown).includes('"logged_in":true'),"synthetic login");
  assert.equal((await stats()).calls.length,beforeLogin,"login must not upload libraries");
  const appends=async()=>(await stats()).calls.filter(c=>c.path==="/batch-add").map(c=>c.body);
  const appendCount=async()=>(await appends()).length;
  // One request carries one whole record, with these values and nothing else.
  const contribution=id=>({records:[{mid:"42",bvid:id,title:`Catalog fixture ${id.at(-1)}`,url:`https://www.bilibili.com/video/${id}?p=1`,
    owner_name:"Fixture UP",owner_url:"https://space.bilibili.com/42",cover_url:`https://i0.hdslb.com/bfs/fixture/${id}.jpg`}]});
  const playlistState=()=>okay("/api/state",undefined,hostCookie);
  await okay("/api/cache-policy",{max_cache_items:5},hostCookie);
  // A song whose media fails the check is accepted but never contributes. It
  // stays current, leaving four slots in the download window.
  await fixture("control?duration_mode=too_long");
  const refused=await add();assert.equal(refused.status,200,JSON.stringify(refused));
  await until(async()=>(await playlistState()).current_item.cache_status==="failed","short media fails its check");
  assert.equal((await playlistState()).current_item.cache_message,"content_duration_mismatch");
  assert.equal(await appendCount(),0,"a failed check never contributes");
  // Accepted and downloading, but not checked yet: nothing is contributed.
  await fixture("control?duration_mode=success&media=hold");const downloads=(await stats()).counts.media;
  const first=await add({title:"untrusted client title",cookie:"synthetic-client-secret",video_media_url:"private/media.mp4",allow_repeat:true});assert.equal(first.status,200,JSON.stringify(first));
  const accepted=first.body.data.playlist.at(-1);assert.equal(accepted.requester_name,"Alice");
  await until(async()=>(await stats()).counts.media>downloads,"accepted song downloads");
  assert.notEqual((await playlistState()).playlist[0].cache_status,"ready");
  assert.equal(await appendCount(),0,"an unchecked song does not contribute");
  await fixture("control?media=release");
  await until(async()=>await appendCount()===1,"checked song contributes");
  assert.deepEqual([accepted.bvid,accepted.title],[bvid,"Catalog fixture D"]);
  assert.deepEqual(await appends(),[contribution(bvid)]);
  assert.notEqual((await add()).status,200);assert.notEqual((await add({position:"bad",allow_repeat:true})).status,200);assert.equal(await appendCount(),1);
  await fixture("control?append_mode=http_failure");assert.equal((await add({allow_repeat:true},remoteCookie)).status,200);
  await until(async()=>await appendCount()===2,"Remote accepted add contributes despite refusal");
  assert.equal((await playlistState()).playlist.filter(item=>item.requester_name==="Renamed").length,1);
  await fixture("control?append_mode=success");
  let revision=(await okay("/api/internet-remote/state",undefined,hostCookie)).revision;
  const internetAdd=()=>send("playlist.add",{catalog_item_id:"BV1xx411c7mE_p1",position:"tail",allow_repeat:true,expected_revision:revision});
  const added=await internetAdd();assert.equal(added.body.data.accepted,true,JSON.stringify(added));
  await until(async()=>await appendCount()===3,"typed accepted add contributes");
  assert.deepEqual(await appends(),[bvid,bvid,"BV1xx411c7mE"].map(contribution));
  await fixture("control?metadata=hold");let metadata=(await stats()).counts.metadata;
  const late=internetAdd();await until(async()=>(await stats()).counts.metadata>metadata,"pending peer add");
  await okay("/api/internet-remote/peer/close",{peer_id:peer},hostCookie);
  await fixture("control?metadata=release");assert.notEqual((await late).status,200);assert.equal(await appendCount(),3);
  console.log("Desktop HTTP/typed ratings, identity, duplicates, retry, accepted-add and closed-peer checks: PASS");

  browser=await chromium.launch({headless:true,env:Object.fromEntries(Object.entries(process.env).filter(([k])=>!k.toLowerCase().includes("proxy"))),...(process.env.BILIKARA_BROWSER_EXECUTABLE?{executablePath:process.env.BILIKARA_BROWSER_EXECUTABLE}:{}),args:["--disable-background-networking"]});
  const errors=[],summaries=[],consoleEvidence=[];
  for(const [role,cookie] of [["host",hostCookie],["remote",remoteCookie]]){
   const ctx=await browser.newContext({viewport:{width:1440,height:1000}});
   await ctx.addCookies([{name:cookie.split("=")[0],value:cookie.slice(cookie.indexOf("=")+1),url:ready.baseUrl}]);
   await ctx.addInitScript(()=>localStorage.setItem("bilikara.update.automatic","false"));
   await ctx.route("**/*",r=>new URL(r.request().url()).hostname==="127.0.0.1"?r.continue():r.abort());
   const page=await ctx.newPage();page.on("pageerror",e=>errors.push(e.message));
   const logs=[];page.on("console",m=>{if(["error","warning"].includes(m.type()))logs.push(m.text());});
   await page.goto(ready.baseUrl+(role==="host"?"/":"/remote"));
   await page.waitForFunction(()=>!!state.data?.current_item);
   assert.equal(await page.title(),role==="host"?"bilikara host":"bilikara remote");
   if(role==="host") {
    await page.locator("#work-rail-request").click();
    // Use the actual selected requester control; no playback fixture needed.
    await page.selectOption("#requester-select","Bob");
    await page.locator("#work-rail-queue").click();
   }
   for(const width of [1440,412]){
    await page.setViewportSize({width,height:900});
    if(role==="host") {
     if(!await page.locator("#open-rating-button").isVisible())await page.locator("#work-rail-queue").click();
    } else if(!await page.locator("#open-rating-button").isVisible())await page.locator("#playback-dock").click();
    await page.locator("#open-rating-button").click();
    await page.waitForFunction(()=>document.activeElement?.matches(".rating-modal:not(.closing) .rating-close"));
    await page.keyboard.press("Shift+Tab");
    assert.equal(await page.evaluate(()=>Boolean(document.activeElement?.closest(".rating-card"))),true,`${role} keeps Tab inside the rating dialog`);
    await page.locator('.rating-modal:not(.closing) [data-rating-tab="previous"]').click();
    assert.equal(await page.evaluate(()=>activeRatingPromptItem().play_id),"played-9");
    await page.locator('.rating-modal:not(.closing) [data-rating-score="4"]').click();
    await page.locator('.rating-modal:not(.closing)').evaluate(async el=>{
      await Promise.all(el.getAnimations({subtree:true}).filter(a=>a.effect.getTiming().iterations!==Infinity).map(a=>a.finished.catch(()=>{})));
    });
    await page.screenshot({path:path.join(evidence,`${role}-${width}-dialog.png`),mask:[page.locator(".remote-mini-control")]});
    await fixture("control?rating_mode=http_failure");
    const before=(await stats()).calls.filter(c=>c.path==="/rate-song").length;
    await page.locator('.rating-modal:not(.closing) .rating-actions [data-rating-submit]').click();
    await until(async()=>(await stats()).calls.filter(c=>c.path==="/rate-song").length===before+1,"rendered submit");
    await page.waitForFunction(()=>!hasSubmittedSongRating({play_id:"played-9",bvid:"BV1xx411c7mD"}) && !state.ratingPendingKeys.has(ratingSubmissionKey({play_id:"played-9",bvid:"BV1xx411c7mD"})));
    assert.equal(await page.locator("#open-rating-button").isEnabled(),true);
    await page.waitForFunction(()=>!document.querySelector(".rating-modal"));
    await page.screenshot({path:path.join(evidence,`${role}-${width}-retry.png`),mask:[page.locator(".remote-mini-control")]});
    summaries.push({role,width,failureRetry:true});
   }
   await fixture("control?rating_mode=success&rating=hold");
   await page.locator("#open-rating-button").click();
   await page.locator('.rating-modal:not(.closing) [data-rating-tab="previous"]').click();
   await page.locator('.rating-modal:not(.closing) [data-rating-score="3"]').click();
   const before=(await stats()).calls.filter(c=>c.path==="/rate-song").length;
   const button=await page.locator('.rating-modal:not(.closing) .rating-actions [data-rating-submit]').elementHandle();
   await button.click();assert.equal(await button.getAttribute("aria-busy"),"true");
   await until(async()=>(await stats()).calls.filter(c=>c.path==="/rate-song").length===before+1,"pending UI rating");
   const submittedPayload=(await stats()).calls.filter(c=>c.path==="/rate-song").at(-1).body;
   assert.equal(submittedPayload.session_user_name,role==="host"?"Bob":"Renamed");
   assert.equal(submittedPayload.score,3);
   assert.equal(submittedPayload.play_id,"played-9");
   assert.equal(await page.evaluate(()=>hasSubmittedSongRating({play_id:"played-9",bvid:"BV1xx411c7mD"})),false,"pending UI is not rated");
   for(const width of [1440,412,1440,412]){await page.setViewportSize({width,height:900});await page.evaluate(()=>render());}
   assert.equal(await page.evaluate(()=>submitSongRating({play_id:"played-9",bvid:"BV1xx411c7mD"},5)),false);
   assert.equal((await stats()).calls.filter(c=>c.path==="/rate-song").length,before+1);
   await fixture("control?rating=release");await until(async()=>await button.getAttribute("aria-busy")===null,"busy restored");
   assert.equal(await page.evaluate(()=>hasSubmittedSongRating({play_id:"played-9",bvid:"BV1xx411c7mD"})),true);
   await page.screenshot({path:path.join(evidence,`${role}-accepted.png`),mask:[page.locator(".remote-mini-control")]});
   // Expected network failures are deliberately exercised; any script error fails.
   const unexpected=logs.filter(s=>!/(503|Rating submit failed|评分提交失败|video|media|Media|音频|缓存|ERR_FAILED)/.test(s));
   assert.deepEqual(unexpected,[],JSON.stringify(logs));
   consoleEvidence.push({role,expected:logs,unexpected});
   await ctx.close();
  }
  assert.deepEqual(errors,[]);
  await fs.writeFile(path.join(evidence,"browser-summary.json"),JSON.stringify({passed:true,summaries,pageErrors:errors,consoleEvidence,playbackEvidence:false},null,2));
  // With the fourth waiting song checked the five-slot cache window is full.
  // The native queue test holds the same first request and submits ready records
  // directly, so its 64-slot bound is independent of download and playback speed.
  const beforeQueue=await appendCount();await fixture("control?append=hold");
  assert.equal((await add({allow_repeat:true})).status,200);
  await until(async()=>await appendCount()===beforeQueue+1,"held append starts");
  const batchStarted=performance.now();
  for(let offset=0;offset<69;offset+=8)for(const result of await Promise.all(Array.from({length:Math.min(8,69-offset)},()=>add({allow_repeat:true}))))assert.equal(result.status,200);
  const windowState=await playlistState();
  assert.equal(windowState.playlist.length,73);
  assert.ok(windowState.playlist.slice(0,4).every(item=>item.cache_status==="ready"));
  assert.ok(windowState.playlist.slice(4).every(item=>item.cache_status!=="ready"));
  assert.equal(await appendCount(),beforeQueue+1,`the first held append must remain pending throughout the burst (${Math.round(performance.now()-batchStarted)}ms)`);
  assert.equal((await stats()).calls.at(-1).accepted,false);
  await fixture("control?append=release");
  await until(async()=>(await stats()).calls.at(-1).accepted,"held append completes");
  assert.deepEqual((await appends()).slice(beforeQueue),[contribution(bvid)]);
  console.log("Rendered Host/Remote desktop + phone controls and checked catalog contributions: PASS");
  const stableAppends=await appendCount();
  // Cache progress continues independently after the request burst.
  // Compare every request field/order, excluding only its seven live progress fields.
  const cacheProgressFields=new Set(["cache_status","cache_progress","cache_activity_at","cache_download_current_bytes","cache_download_total_bytes","cache_download_tracks","cache_message"]);
  const requestSnapshot=playlist=>playlist.map(item=>Object.fromEntries(Object.entries(item).filter(([key])=>!cacheProgressFields.has(key))));
  const beforeRemoval=await okay("/api/state",undefined,hostCookie);
  const removedId=beforeRemoval.session_user_entries.find(user=>user.name==="Renamed")?.id;
  assert.match(removedId||"",/^[0-9a-f]{64}$/,"Renamed is a present member before removal");
  const queuedPlaylist=requestSnapshot(beforeRemoval.playlist);
  await fixture("control?metadata=hold");metadata=(await stats()).counts.metadata;
  const removedOwner=add({allow_repeat:true},remoteCookie);
  await until(async()=>(await stats()).counts.metadata>metadata,"owner's delayed add");
  await okay("/api/session-users/remove",{name:"Renamed"},hostCookie);
  // A departed member keeps the request-time label on already queued songs;
  // the public member ID names present members only, so it becomes null.
  // Nothing else about those songs, or any other song, changes.
  const stablePlaylist=requestSnapshot((await okay("/api/state",undefined,hostCookie)).playlist);
  assert.ok(queuedPlaylist.filter(item=>item.requester_user_id===removedId).length>0,"Renamed has queued songs");
  assert.deepEqual(stablePlaylist,queuedPlaylist.map(item=>item.requester_user_id===removedId?{...item,requester_user_id:null}:item),
    "removing a member clears only the member ID of their queued songs");
  await fixture("control?metadata=release");
  const removedResult=await removedOwner;
  assert.equal(removedResult.status,409);
  assert.equal(removedResult.body.code,"identity_required","removed stable identity cannot authorize a late add");
  // The rejected late add leaves the post-removal queue exactly as it was.
  assert.deepEqual(requestSnapshot((await okay("/api/state",undefined,hostCookie)).playlist),stablePlaylist);
  assert.equal(await appendCount(),stableAppends);
  await fixture("control?metadata=hold&rating=hold");metadata=(await stats()).counts.metadata;
  const changedSessionAdd=add({allow_repeat:true});
  const priorRatings=(await stats()).calls.length;
  const changedSessionRating=postRating(rating(5));
  await until(async()=>(await stats()).counts.metadata>metadata && (await stats()).calls.length>priorRatings,"session-bound pending I/O");
  await okay("/api/data/reset",{},hostCookie);
  await fixture("control?metadata=release&rating=release");
  assert.equal((await changedSessionAdd).body.code,"session_changed");
  assert.equal((await changedSessionRating).body.data.success,true,"already submitted Catalog work retains its result");
  assert.equal(await appendCount(),stableAppends);
  assert.equal((await postRating(rating(5),remoteCookie)).status,403);
  await okay("/api/session-users/add",{name:"Alice"},hostCookie);
  assert.equal((await postRating(rating(5))).body.data.success,true,"data reset preserves eligible played records");
  assert.equal((await add({allow_repeat:true})).status,200);
  await until(async()=>await appendCount()===stableAppends+1,"new current item contributes once");
  await okay("/api/backup/discard",{},hostCookie);
  assert.equal((await postRating(rating(5))).body.code,"rating_stale");
  const stoppedAppends=await appendCount();
  await fixture("control?metadata=hold");metadata=(await stats()).counts.metadata;
  const stoppedAdd=add();await until(async()=>(await stats()).counts.metadata>metadata,"stopped delayed add");
  const shutdownResponse=await fetch(ready.baseUrl+"/api/app/shutdown",{method:"POST",headers:{"x-bilikara-shutdown-token":shutdown}});
  assert.equal(shutdownResponse.status,200);await fixture("control?metadata=release");
  assert.equal((await stoppedAdd).body.code,"stopped");assert.equal(await appendCount(),stoppedAppends);
  if(child.exitCode===null)await once(child,"exit");
  console.log("Removed owner, changed session and stopped Host reject late adds without contributions: PASS");
 } finally {
  await fixture("control?rating=release&append=release&metadata=release");
  if(browser)await browser.close();
  if(child && child.exitCode===null){await fetch(ready.baseUrl+"/api/app/shutdown",{method:"POST",headers:{"x-bilikara-shutdown-token":shutdown}});await once(child,"exit");}
  if(child)assert.equal(child.exitCode,0,stderr);
  lines?.close();await http.dispose();await fs.rm(temporary,{recursive:true,force:true});
 }
})().catch(e=>{console.error(e);process.exitCode=1;});
