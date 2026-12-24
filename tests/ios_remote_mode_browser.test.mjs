// Actual Rust AppState/HTTP/native JSON transport, shared QR decoder and media
// renderer. UIKit/WK presentation is the only fixture; not iPhone qualification.
import assert from 'node:assert/strict';
import test,{before} from 'node:test';
import {mkdtempSync,rmSync,readFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {createRequire} from 'node:module';
import {createInterface} from 'node:readline';
import {chromium,webkit} from 'playwright';
import {root,runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost,isolatedEnvironment} from './native_host_support.mjs';
import {watchStateReload} from './browser_state_reload.mjs';
const qr=createRequire(import.meta.url)('../static/qrcode-generator.js');
let alpha;
before(async()=>{if(process.platform==='linux')alpha=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY||await buildNativeAlpha();},{timeout:300000});
for(const engine of [chromium,webkit])for(const scenario of ['handoff and cancelled admission','changed queue and native-close fence','abandoned document recovery','late refusal and named steps'])test(`${engine.name()} iOS Remote ${scenario}`,{
  skip:process.platform!=='linux',timeout:120000,
},async t=>{
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-ios-remote-'));
  let host,browser,lines;const pending=new Map();
  t.after(async()=>{await browser?.close();lines?.close();for(const waiter of pending.values()){clearTimeout(waiter.timer);waiter.reject(Error('closed'));}
    await host?.close();rmSync(home,{recursive:true,force:true});});
  const media=[];
  for(const [source,name]of [['video-reordered-start.mp4','video.mp4'],['audio.m4a','audio.m4a']]){
    const file=path.join(home,name);
    const built=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-y','-stream_loop','-1','-i',path.join(root,'tests/fixtures/bbdown',source),'-t','45','-c','copy','-movflags','+faststart',file],process.env,30000);
    assert.equal(built.status,0,built.stderr);media.push(file);
  }
  host=await RunningHost.start(alpha,home,[home,path.join(root,'static'),...media,'3'],isolatedEnvironment(home),true);
  let sequence=0;
  lines=createInterface({input:host.process.stdout});
  lines.on('line',line=>{if(!line.startsWith('NATIVE_JSON '))return;const value=JSON.parse(line.slice(12)),waiter=pending.get(value.id);
    if(waiter){pending.delete(value.id);clearTimeout(waiter.timer);waiter.resolve(value.reply);}});
  browser=await engine.launch({headless:true,...(engine===chromium?{args:['--autoplay-policy=no-user-gesture-required']}:{})});
  const context=await browser.newContext({viewport:{width:393,height:852},hasTouch:true});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.exposeBinding('remoteNativeJson',(_source,request)=>new Promise((resolve,reject)=>{
    const id=++sequence,timer=setTimeout(()=>{pending.delete(id);reject(Error('native JSON deadline'));},15000);
    pending.set(id,{resolve,reject,timer});host.process.stdin.write(JSON.stringify({operation:'native-json',id,request})+'\n');
  }));
  await context.addInitScript(()=>{
    localStorage.setItem('bilikara.update.automatic','false');window.remoteNativeMessages=[];window.remoteCloseWaiters=[];window.remoteDebug=[];
    window.webkit={messageHandlers:{bilikaraPlatform:{postMessage(raw){const message=JSON.parse(raw);
      remoteDebug.push({send:message.action,id:message.id,document:message.document_id,path:message.json_request?.path,action:message.json_request?.body?.action});
      if(message.action==='request-json')remoteNativeJson(message.json_request).then(reply=>{
        remoteDebug.push({path:message.json_request.path,action:message.json_request.body?.action,status:reply.status,code:reply.body?.code});
        if(window.remoteDropBeginReply && message.json_request.path==='/api/host/remote-mode'
          && message.json_request.body?.action==='begin' && reply.status===200){
          window.remoteDropBeginReply=false;window.remoteLostBeginCommit=reply.body.data;
          // Deliver the actual committed state before failing the transport,
          // reproducing SSE arriving while the handoff still owns its guard.
          acceptHostStateSnapshot(reply.body.data.snapshot);render();
          BilikaraIosPlatform._receive({...message,ok:false});
        }else BilikaraIosPlatform._receive({...message,ok:true,data:reply});
      });
      else if(message.action==='wait-remote-mode-close'){
        remoteDebug.push({action:message.action,delay:sessionStorage.getItem('remote.close-delay')});
        if(sessionStorage.getItem('remote.close-delay')==='true')remoteCloseWaiters.push(message);
        else queueMicrotask(()=>{remoteDebug.push({closedReply:message.id,document:message.document_id,currentDocument:BilikaraIosPlatform.remoteMode.documentId()});BilikaraIosPlatform._receive({...message,ok:true,data:{native_closed:true}});});
      }
      else if(message.action==='sync-dock')queueMicrotask(()=>BilikaraIosPlatform._receive({...message,ok:false}));
      else if(message.action==='native-media')queueMicrotask(()=>BilikaraIosPlatform._receive({...message,ok:true,data:{accepted:false,code:'native-unavailable',retirement_pending:false}}));
      else if(message.action==='open-remote-mode'){
        remoteNativeMessages.push(message);
        remoteNativeJson({method:'POST',path:'/api/host/remote-mode',client_id:message.remote.client_id,
          body:{action:'check',document_id:message.document_id,lease_id:message.remote.lease_id}}).then(reply=>{
            if(reply.status!==200)throw Error('native lease check failed');
            BilikaraIosPlatform._receive({...message,ok:true,data:{status:'presented'}});
          });
      }
    }}}};
    window.closeNativeRemote=async()=>{
      const message=remoteNativeMessages.at(-1);
      const reply=await remoteNativeJson({method:'POST',path:'/api/host/remote-mode',client_id:message.remote.client_id,
        body:{action:'end',document_id:message.document_id,lease_id:message.remote.lease_id}});
      if(reply.status!==200)throw Error('native release failed');
      BilikaraIosPlatform._receive({...message,ok:true,data:{...reply.body.data,status:'returned'}});
      return reply.body.data;
    };
  });
  await context.addInitScript(readFileSync(path.join(root,'static/ios-platform.js'),'utf8')
    .replace('"__BILIKARA_IOS_ORIGIN__"',JSON.stringify(host.base)).replace('"__BILIKARA_IOS_HTTP__"','"enabled"'));
  await context.route('**/*',async route=>{
    const url=new URL(route.request().url());if(url.origin!==host.base)return route.abort();
    if(url.pathname==='/'){const response=await route.fetch();return route.fulfill({response,body:(await response.text()).replace('data-host-platform="android"','data-host-platform="ios"')});}
    return route.continue();
  });
  const page=await context.newPage(),errors=[];page.setDefaultTimeout(20000);
  const reloadWithState=watchStateReload(page,engine.name(),host.base,error=>errors.push(error.message));
  await page.goto(host.base);await page.waitForFunction(()=>state.hostPlaybackSession?.phase==='playing');
  await page.evaluate(async()=>{await apiPost('/api/player/control',{action:'seek-absolute',item_id:state.data.current_item.id,
    playback_generation:state.data.playback_generation,target_seconds:15});});
  await page.waitForFunction(()=>state.hostPlaybackSession?.video.currentTime>=14.5);
  const scanCode=async()=>{
    await page.locator('#android-remote-switch').click();
    const invitation=`https://rtc.kevinx96.icu/remote#room=${'r'.repeat(27)}&join=${'j'.repeat(43)}&expires=${Date.now()+120000}`;
    const code=qr(0,'M');code.addData(invitation);code.make();
    await page.locator('#remote-mode-image-input').setInputFiles({name:'host.svg',mimeType:'image/svg+xml',buffer:Buffer.from(code.createSvgTag({cellSize:4,margin:24,scalable:false}))});
    await page.locator('#android-remote-enter').waitFor({state:'visible'});
  };
  const scan=async()=>{await scanCode();await page.locator('#android-remote-enter').click();};
  const enter=async expected=>{
    await scan();
    await page.waitForFunction(count=>remoteNativeMessages.length===count,expected);
    assert.ok(await page.evaluate(()=>remoteNativeMessages.at(-1).remote.theme===state.theme));
    await page.waitForFunction(()=>state.iosRemoteSuspended&&state.data.remote_mode.active&&state.hostPlaybackSession===null&&!document.getElementById('android-remote-dialog').open);
  };
  if(scenario==='handoff and cancelled admission'){
  await page.evaluate(()=>applyTheme('blue'));
  await enter(1);
  assert.equal(await page.evaluate(()=>remoteNativeMessages.at(-1).remote.theme),'blue');
  const suspended=await host.api('/api/state');
  assert.equal(suspended.remote_mode.active,true);assert.equal(suspended.player_control_command,null);
  const initial={id:suspended.current_item.id,incarnation:suspended.current_item.item_incarnation_id,generation:suspended.playback_generation,
    variant:suspended.playback_program.selected_audio_variant_id,time:suspended.player_status.current_time};
  assert.ok(initial.time>=14.5);
  const rejected=await page.evaluate(async()=>{
    const response=await fetchHostApi('/api/player/control',{method:'POST',headers:clientHeaders({'Content-Type':'application/json'}),
      body:JSON.stringify({action:'play',item_id:state.data.current_item.id,playback_generation:state.data.playback_generation})});
    return {status:response.status,body:await response.json()};
  });
  assert.equal(rejected.status,409);assert.equal(rejected.body.code,'host_remote_mode');
  assert.equal((await host.api('/api/state')).player_control_command,null);
  const returned=await page.evaluate(()=>closeNativeRemote());assert.equal(returned.restored,true);
  await page.waitForFunction(()=>!state.iosRemoteSuspended&&state.hostPlaybackSession?.readyCommitted&&state.hostPlaybackSession.video.paused);
  const after=await page.evaluate(()=>({id:state.data.current_item.id,incarnation:state.data.current_item.item_incarnation_id,generation:state.data.playback_generation,
    variant:state.data.playback_program.selected_audio_variant_id,time:state.hostPlaybackSession.video.currentTime,
    intent:state.hostPlaybackSession.logicalPlayIntent,paused:state.hostPlaybackSession.audio.paused}));
  assert.deepEqual([after.id,after.incarnation,after.generation,after.variant],[initial.id,initial.incarnation,initial.generation,initial.variant]);
  assert.ok(Math.abs(after.time-initial.time)<.5,JSON.stringify({initial,after}));
  assert.equal(after.intent,false);assert.equal(after.paused,true);
  // A committed begin with a lost reply must clean up without requiring the
  // user to close/reopen the scan dialog or wait for a new state revision.
  await page.evaluate(()=>{window.remoteDropBeginReply=true;});await scan();
  await page.waitForFunction(()=>window.remoteLostBeginCommit && !state.data.remote_mode.active
    && !state.iosRemoteSuspended && state.hostPlaybackSession?.readyCommitted
    && !document.getElementById('android-remote-enter').disabled);
  assert.equal((await host.api('/api/state')).remote_mode.active,false);
  assert.equal(await page.evaluate(()=>remoteNativeMessages.length),1);
  assert.equal(await page.evaluate(()=>state.hostPlaybackSession.logicalPlayIntent),false);
  assert.ok(Math.abs(await page.evaluate(()=>state.hostPlaybackSession.video.currentTime)-initial.time)<.5);
  assert.equal(await page.locator('#android-remote-cancel').count(), 0);
  await page.mouse.click(3, 3);
  await page.locator('#android-remote-dialog').waitFor({state:'hidden'});
  await page.waitForFunction(() => document.activeElement.id === 'android-remote-switch');
  // The native retirement confirmation can stall. Cancel must end only the
  // handoff wait, retain the same teardown fence and never open another sink.
  await page.evaluate(()=>{
    window.remoteRetirementPending=new Promise(resolve=>{window.finishRemoteRetirement=()=>{state.localNativeRetirement=null;resolve();};});
    state.localNativeRetirement=remoteRetirementPending;
  });
  await scan();await page.waitForFunction(()=>state.data.remote_mode.active&&state.iosRemoteSuspended);
  await page.mouse.click(3, 3);
  assert.equal(await page.locator('#android-remote-dialog').isVisible(), true);
  await page.locator('#android-remote-close').click();
  await page.waitForFunction(()=>!state.data.remote_mode.active&&!state.iosRemoteSuspended
    &&!document.getElementById('android-remote-enter').disabled);
  assert.equal(await page.evaluate(()=>remoteNativeMessages.length),1);
  await page.waitForFunction(()=>state.hostPlaybackSession?.nativeRetirementWaiting===true,null,{timeout:10000}).catch(async error=>{
    const detail=JSON.stringify(await page.evaluate(()=>({remote:state.data.remote_mode,suspended:state.iosRemoteSuspended,
      pending:state.pendingPlaybackRestore,bootstrap:state.hostPlaybackBootstrapRestartPending,
      session:state.hostPlaybackSession&&{phase:state.hostPlaybackSession.phase,ready:state.hostPlaybackSession.readyCommitted,
        native:state.hostPlaybackSession.native,loading:state.hostPlaybackSession.loadingStarted,waiting:state.hostPlaybackSession.nativeRetirementWaiting},
      sameFence:state.localNativeRetirement===remoteRetirementPending,current:state.data.current_item?.cache_status})));
    throw new Error(error.message+' '+detail,{cause:error});
  });
  const fence=await page.evaluate(()=>({same:state.localNativeRetirement===remoteRetirementPending,
    ready:state.hostPlaybackSession?.readyCommitted,waiting:state.hostPlaybackSession?.nativeRetirementWaiting}));
  assert.equal(fence.same,true);assert.notEqual(fence.ready,true);assert.equal(fence.waiting,true);
  await page.evaluate(()=>finishRemoteRetirement());
  await page.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted&&state.hostPlaybackSession.video.paused);
  assert.equal(await page.evaluate(()=>state.hostPlaybackSession.logicalPlayIntent),false);
  assert.ok(Math.abs(await page.evaluate(()=>state.hostPlaybackSession.video.currentTime)-initial.time)<.5);
  }
  if(scenario==='changed queue and native-close fence'){
  // A second use must not inherit the first ephemeral native session. A real
  // queue mutation while away invalidates the saved program without replaying it.
  await enter(1);
  const before=await host.api('/api/state');
  await host.api('/api/playlist/remove',{item_id:before.current_item.id,expected_queue_version:before.queue_version});
  const stale=await page.evaluate(()=>closeNativeRemote());assert.equal(stale.restored,false);assert.equal(stale.checkpoint,null);
  await page.waitForFunction(()=>!state.iosRemoteSuspended&&!state.data.remote_mode.active);
  assert.notEqual((await host.api('/api/state')).current_item?.id,before.current_item.id);
  await page.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted&&state.hostPlaybackSession.video.paused);
  // End may commit before UIKit dismisses and before the replacement Host
  // obtains its first snapshot. The native close fence must still stop both
  // automatic restart paths, even though Rust already reports inactive.
  await enter(2);const closing=await host.api('/api/state');
  await page.evaluate(async()=>{
    const message=remoteNativeMessages.at(-1);
    const reply=await remoteNativeJson({method:'POST',path:'/api/host/remote-mode',client_id:message.remote.client_id,
      body:{action:'end',document_id:message.document_id,lease_id:message.remote.lease_id}});
    if(reply.status!==200)throw Error('fixture end failed');
    sessionStorage.setItem('remote.close-delay','true');
  });
  await reloadWithState();
  await page.waitForFunction(()=>remoteCloseWaiters.length===1&&state.hasValidStateResponse&&state.iosRemoteSuspended);
  const fenced=await page.evaluate(async()=>({
    bootstrap:await restartHostPlaybackAfterBootstrap(),pageRestore:await restartHostPlaybackAfterPageRestore(),
    ready:state.hostPlaybackSession?.readyCommitted,active:state.data.remote_mode.active,
  }));
  assert.equal(fenced.bootstrap,false);assert.equal(fenced.pageRestore,false);
  assert.notEqual(fenced.ready,true);assert.equal(fenced.active,false);
  assert.equal((await host.api('/api/state')).playback_generation,closing.playback_generation);
  await page.evaluate(()=>{
    sessionStorage.removeItem('remote.close-delay');
    BilikaraIosPlatform._receive({...remoteCloseWaiters[0],ok:true,data:{native_closed:true}});
  });
  await page.waitForFunction(()=>!state.iosRemoteSuspended&&state.hostPlaybackSession?.readyCommitted&&state.hostPlaybackSession.video.paused);
  assert.equal(await page.evaluate(()=>state.hostPlaybackSession.logicalPlayIntent),false);
  }
  if(scenario==='late refusal and named steps'){
  const refused=async key=>{
    await page.locator('#android-remote-enter').click();
    await page.waitForFunction(key=>document.getElementById('android-remote-status').dataset.i18n===key
      &&!document.getElementById('android-remote-enter').disabled,key);
  };
  await scanCode();
  // The invitation runs out while the confirmation is open: nothing may stop.
  await page.evaluate(()=>{
    window.roomStops=0;BilikaraInternetRemoteHost.stop=async()=>{roomStops++;throw Error('HTTP 503');};
    window.remoteRealNow=Date.now;Date.now=()=>remoteRealNow()+180000;
  });
  await refused('remoteMode.expired');
  await page.evaluate(()=>{Date.now=remoteRealNow;});
  assert.equal(await page.evaluate(()=>roomStops),0);
  assert.equal(await page.evaluate(()=>remoteDebug.some(entry=>['pause','begin'].includes(entry.action))),false);
  assert.equal(await page.evaluate(()=>state.hostPlaybackSession.logicalPlayIntent),true);
  // A valid code reaches the room; its failure is named, before any lease.
  await refused('remoteMode.fail.room');
  assert.equal(await page.evaluate(()=>roomStops),1);
  // Another song while the room closes is a change, not a general failure.
  await page.evaluate(()=>{BilikaraInternetRemoteHost.stop=async()=>{
    await apiPost('/api/playlist/remove',{item_id:state.data.current_item.id});
  };});
  await refused('remoteMode.fail.changed');
  assert.equal(await page.evaluate(()=>remoteDebug.some(entry=>entry.action==='begin')),false);
  assert.equal(await page.evaluate(()=>remoteNativeMessages.length),0);
  }
  if(scenario==='abandoned document recovery'){
  // The complementary case has no native end receipt at all. A new admitted
  // document recovers the abandoned authority lease after native-close proof.
  await enter(1);const abandoned=await host.api('/api/state');
  const oldDocument=await page.evaluate(()=>BilikaraIosPlatform.remoteMode.documentId());
  await reloadWithState();
  await page.waitForFunction(()=>state.data?.remote_mode?.active===false
    &&state.hostPlaybackSession?.readyCommitted&&state.hostPlaybackSession.video.paused).catch(async error=>{
    const detail=JSON.stringify(await page.evaluate(()=>({remote:state.data?.remote_mode,suspended:state.iosRemoteSuspended,
      bootstrap:state.hostPlaybackBootstrapRestartPending,pageRestore:state.pageHidePlaybackRestartRequired,hold:state.remoteModePausedItem,
      pending:state.pendingPlaybackRestore,session:state.hostPlaybackSession&&{phase:state.hostPlaybackSession.phase,
        ready:state.hostPlaybackSession.readyCommitted,intent:state.hostPlaybackSession.logicalPlayIntent,
        paused:state.hostPlaybackSession.video?.paused,restore:state.hostPlaybackSession.playbackRestore},
      message:elements.appToast?.textContent,requests:remoteDebug.slice(-25),doc:BilikaraIosPlatform.remoteMode.documentId()})));
    throw new Error(error.message+' '+detail,{cause:error});
  });
  const recovered=await host.api('/api/state');
  assert.notEqual(await page.evaluate(()=>BilikaraIosPlatform.remoteMode.documentId()),oldDocument);
  assert.equal(recovered.remote_mode.active,false);
  assert.equal(recovered.current_item.id,abandoned.current_item.id);
  assert.equal(await page.evaluate(()=>state.hostPlaybackSession.logicalPlayIntent),false);
  }
  assert.deepEqual(errors,[]);
});

test('isolated shell palette follows the effective Remote CSS and reads only known theme names', {skip:process.platform!=='linux'}, async t=>{
  const native=readFileSync(path.join(root,'src-tauri/src/ios_remote.rs'),'utf8');
  const query=native.match(/const READ_THEME: &str = "([^"]+)"/)[1];
  const browser=await webkit.launch();
  t.after(()=>browser.close());
  const page=await browser.newPage();
  // Exercise the shipped single Remote styling cascade, including the later Blue override.
  await page.route('**/*',route=>{
    const name=new URL(route.request().url()).pathname.slice(1);
    if(name==='remote.html'||/^[\w-]+\.css$/.test(name)) return route.fulfill({path:path.join(root,'static',name)});
    return route.abort();
  });
  await page.goto('https://remote.test/remote.html');
  for(const theme of ['light','dark','blue','unknown','']){
    const values=await page.evaluate(theme=>{
      if(theme)document.documentElement.dataset.theme=theme;
      else delete document.documentElement.dataset.theme;
      const s=getComputedStyle(document.documentElement);
      return ['bg-top','bg-bottom','ink','muted','chip-bg','top-control-border'].map(key=>s.getPropertyValue('--'+key).trim());
    },theme);
    const known=['light','dark','blue'].includes(theme);
    assert.equal(await page.evaluate(query),known?theme:'');
    if(!known)continue;
    const literal=native.split('RemoteTheme::'+theme[0].toUpperCase()+theme.slice(1)+' => Palette {')[1].split('}')[0];
    const colors=Object.fromEntries([...literal.matchAll(/(\w+): (0x[\da-f]+|0\.\d+)/g)].map(([,k,v])=>[k,Number(v)]));
    const rgb=hex=>[hex>>16,(hex>>8)&255,hex&255].join(', ');
    assert.deepEqual(values,[...['top','bottom','ink','muted'].map(k=>'#'+colors[k].toString(16).padStart(6,'0')),
      'rgba('+rgb(colors.chip)+', 0.56)','1px solid rgba('+rgb(colors.border)+', '+colors.opacity+')'],theme);
  }
});
