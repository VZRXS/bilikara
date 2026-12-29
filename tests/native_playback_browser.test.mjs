// Host-page integration of the native GStreamer session against the real Rust
// Host (AppState, claims, queue, history) with a deterministic engine bridge.
// The real engine/pipeline is covered by media-engine live tests and the
// Linux desktop acceptance; this file proves the page never owns Next.
import test from 'node:test';
import assert from 'node:assert/strict';
import {chromium} from 'playwright';
import {mkdtempSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {root,runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost,isolatedEnvironment} from './native_host_support.mjs';
import {installFakeEngine} from './native_engine_fake.mjs';

let alpha;
const fixtureHost = () => alpha ??= process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || buildNativeAlpha();

async function media(home) {
  const video=path.join(home,'video.mp4'),audio=path.join(home,'audio.m4a');
  for(const [file,source,codec]of [[video,'testsrc2=s=320x180:r=30:d=6','libx264'],[audio,'sine=frequency=440:sample_rate=48000:duration=6','aac']]) {
    const result=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-y','-f','lavfi','-i',source,'-c:'+(file===video?'v':'a'),codec,
      ...(file===video?['-preset','ultrafast','-pix_fmt','yuv420p']:[]),'-threads','2',file],process.env,30000);
    assert.equal(result.status,0,result.stderr);
  }
  return {video,audio};
}

test('native session executes claimed programs while Rust AppState owns every transition',{timeout:240000},async()=>{
  const home=mkdtempSync(path.join(tmpdir(),'native-playback-')),{video,audio}=await media(home);
  const host=await RunningHost.start(await fixtureHost(),home,[home,path.join(root,'static'),video,audio,'3'],isolatedEnvironment(home),true);
  let browser;
  try {
    browser=await chromium.launch({headless:true});
    const context=await browser.newContext({viewport:{width:1280,height:800},deviceScaleFactor:1.25});
    await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    await context.route('**/*',route=>new URL(route.request().url()).origin===host.base?route.continue():route.abort());
    await context.addInitScript(installFakeEngine);
    const page=await context.newPage(),errors=[];page.on('pageerror',error=>errors.push(error.message));
    await page.goto(host.base);
    await page.waitForFunction(()=>state.hostPlaybackSession?.engine==='gstreamer'&&state.hostPlaybackSession.phase==='playing',null,{timeout:30000});
    await page.evaluate(()=>{window.__firstProgram=state.hostPlaybackSession.mediaBackend.program;});
    const first=await page.evaluate(()=>({
      generation:state.hostPlaybackSession.playbackGeneration,item:state.data.current_item.id,
      noMediaElements:!document.querySelector('#player-frame video,#player-frame audio'),
      stage:Boolean(document.querySelector('#player-frame .native-video-stage')),
      nativeVideo:document.documentElement.dataset.nativeVideo,
      engineStatus:document.getElementById('playback-engine-status').textContent,
      load:__fakeEngine.log.find(e=>e.command==='load'),
    }));
    assert.equal(first.noMediaElements,true,'no WebView media pair is created for a native session');
    assert.equal(first.stage,true);assert.equal(first.nativeVideo,'active');
    // The shell composites frames beneath pixels the page leaves transparent:
    // the stage must be a real hole through every page layer (including the
    // root's own gradient), while the surrounding page stays opaque.
    const {pngRgba}=await import('../scripts/png-rgba.mjs');
    await page.waitForTimeout(300);
    const frameBox=await page.locator('#player-frame').boundingBox();
    const alpha=async(x,y)=>pngRgba(await page.screenshot({omitBackground:true,scale:'css',clip:{x:Math.floor(x),y:Math.floor(y),width:1,height:1}})).pixels[3];
    assert.equal(await alpha(frameBox.x+frameBox.width/2,frameBox.y+frameBox.height/2),0,'native stage is transparent');
    assert.equal(await alpha(10,10),255,'page outside the stage stays opaque');
    // The Linux shell's own app-shell colour must not cover the stage either.
    const platform=await page.evaluate(()=>{const old=document.body.dataset.tauriPlatform;document.body.dataset.tauriPlatform='linux';return old;});
    await page.waitForTimeout(100);
    assert.equal(await alpha(frameBox.x+frameBox.width/2,frameBox.y+frameBox.height/2),0,'Linux shell stage is transparent');
    assert.equal(await alpha(10,10),255,'Linux shell page stays opaque');
    await page.evaluate(()=>{document.body.dataset.tauriPlatform='windows';});
    assert.equal(await alpha(frameBox.x+frameBox.width/2,frameBox.y+frameBox.height/2),0,'Windows shell stage is transparent');
    assert.equal(await alpha(10,10),255,'Windows shell page stays opaque');
    const surfaceCount=await page.evaluate(()=>{
      const count=__fakeEngine.log.filter(e=>e.surface).length;
      Object.defineProperty(window,'devicePixelRatio',{configurable:true,value:1.75});
      window.dispatchEvent(new Event('resize'));
      return count;
    });
    await page.waitForFunction(count=>__fakeEngine.log.filter(e=>e.surface).length>count,surfaceCount);

    await page.setViewportSize({width:1100,height:720});
    await page.evaluate(()=>{
      document.body.classList.add('is-tauri-fullscreen-active');
      elements.playerPanel.classList.add('is-tauri-fullscreen');
    });
    const fullscreen=await page.waitForFunction(()=>{
      const panel=elements.playerPanel.getBoundingClientRect();
      const stage=state.hostPlaybackSession.nativeStage.getBoundingClientRect();
      const surface=__fakeEngine.log.filter(e=>e.surface).at(-1)?.rect;
      const fields=['x','y','width','height'];
      return surface && fields.every(key=>Math.abs(surface[key]-stage[key])<.02)
        && panel.width===innerWidth && panel.height===innerHeight
        && {stageWidth:stage.width,stageHeight:stage.height, frame:elements.playerFrame.getBoundingClientRect().toJSON()};
    },null,{timeout:5000});
    const {stageWidth,stageHeight,frame}=await fullscreen.jsonValue();
    assert.ok(stageWidth>=1098 && stageHeight>=718, `fullscreen stage fills the viewport inside its own border (${stageWidth}×${stageHeight}, frame ${JSON.stringify(frame)})`);
    const fullscreenFrame=await page.locator('#player-frame').boundingBox();
    const middle={x:fullscreenFrame.x+fullscreenFrame.width/2,y:fullscreenFrame.y+fullscreenFrame.height/2};
    assert.equal(await alpha(middle.x,middle.y),0,'resized fullscreen stage is transparent');
    await page.evaluate(()=>{
      const overlay=document.createElement('button');
      overlay.id='native-stage-overlay-fixture';
      overlay.style='position:absolute;left:calc(50% - 20px);top:calc(50% - 20px);width:40px;height:40px;z-index:10;background:red';
      overlay.onclick=()=>overlay.dataset.clicked='true';
      elements.playerFrame.append(overlay);
    });
    assert.equal(await alpha(middle.x,middle.y),255,'DOM overlay paints over the native stage hole');
    const overlay=page.locator('#native-stage-overlay-fixture');
    await overlay.click();
    assert.equal(await overlay.getAttribute('data-clicked'),'true');
    await overlay.evaluate(node=>node.remove());

    // Only keyboard focus keeps the hidden fullscreen transport shown; a
    // focus without a visible indicator (a clicked button) does not pin it.
    const transport=()=>page.evaluate(()=>({opacity:getComputedStyle(elements.presentationHostControls).opacity,
      focused:elements.playerPanel.classList.contains('is-native-transport-focused'),
      visible:document.activeElement?.matches(':focus-visible')??false,id:document.activeElement?.id}));
    await page.evaluate(()=>elements.playerPanel.classList.remove('is-native-transport-revealed'));
    await page.waitForFunction(()=>getComputedStyle(elements.presentationHostControls).opacity==='0');
    await page.evaluate(()=>document.getElementById('presentation-host-play').focus({focusVisible:false}));
    await page.waitForTimeout(200);
    assert.deepEqual(await transport(),{opacity:'0',focused:false,visible:false,id:'presentation-host-play'});
    await page.evaluate(()=>{document.activeElement.blur();document.getElementById('presentation-host-play').focus({focusVisible:true});});
    await page.waitForFunction(()=>getComputedStyle(elements.presentationHostControls).opacity==='1');
    assert.deepEqual(await transport(),{opacity:'1',focused:true,visible:true,id:'presentation-host-play'});
    await page.evaluate(()=>document.activeElement.blur());
    await page.waitForFunction(()=>getComputedStyle(elements.presentationHostControls).opacity==='0');
    assert.equal((await transport()).focused,false);

    await page.evaluate(old=>{
      document.body.classList.remove('is-tauri-fullscreen-active');
      elements.playerPanel.classList.remove('is-tauri-fullscreen');
      if(old===undefined)delete document.body.dataset.tauriPlatform;
      else document.body.dataset.tauriPlatform=old;
      delete window.devicePixelRatio;
    },platform);
    await page.setViewportSize({width:1280,height:800});
    await page.waitForFunction(width=>Math.abs(elements.playerFrame.getBoundingClientRect().width-width)<1,frameBox.width);
    // A layout change without a window resize moves the stage: the holes follow
    // the surface tracker, so the old hole region is opaque again.
    await page.evaluate(()=>{document.querySelector('#player-frame').style.marginTop='60px';});
    await page.waitForTimeout(800);
    const moved=await page.locator('#player-frame').boundingBox();
    assert.ok(moved.y>=frameBox.y+50,'stage moved by layout');
    assert.equal(await alpha(moved.x+moved.width/2,moved.y+moved.height/2),0,'moved stage is transparent');
    assert.equal(await alpha(moved.x+moved.width/2,moved.y-20),255,'stale hole region is opaque again');
    await page.evaluate(()=>{document.querySelector('#player-frame').style.marginTop='';});
    assert.equal(first.load.generation,first.generation);
    // The program was claimed before execution: Rust accepts its status.
    const claimed=await host.api('/api/state');
    assert.equal(claimed.current_item.id,first.item);

    // Remote/Host transport commands reach the engine through the Host queue.
    await host.api('/api/player/control',{action:'pause',item_id:first.item,playback_generation:first.generation});
    await page.waitForFunction(()=>__fakeEngine.log.some(e=>e.command==='pause')&&state.hostPlaybackSession.logicalPlayIntent===false);
    await host.api('/api/player/control',{action:'seek-absolute',item_id:first.item,playback_generation:first.generation,target_seconds:1.2});
    await page.waitForFunction(()=>__fakeEngine.log.some(e=>e.command==='seek'&&Math.abs(e.seconds-1.2)<.01&&e.play===false));
    await host.api('/api/player/control',{action:'play',item_id:first.item,playback_generation:first.generation});
    await page.waitForFunction(()=>state.hostPlaybackSession.phase==='playing');

    // A delay change reaches the engine only as a setting, also under a WebKit
    // user agent (iOS, macOS, WebKitGTK): the program facade is never seeked,
    // paused or captured for Web Audio, and no gain failure is reported.
    await page.evaluate(()=>{
      Object.defineProperty(navigator,'userAgent',{configurable:true,
        get:()=>'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148'});
      window.__delayMark=__fakeEngine.log.length;
    });
    assert.equal(await page.evaluate(()=>isWebKitPlaybackRuntime()),true);
    const delayTarget=(await page.evaluate(()=>currentAvOffsetMs()))+120;
    await page.evaluate(ms=>setAvOffset(ms),delayTarget);
    await page.waitForFunction(ms=>__fakeEngine.log.slice(__delayMark).some(e=>e.command==='settings'&&e.delay===ms),delayTarget);
    await page.waitForTimeout(400);
    const afterDelay=await page.evaluate(()=>({commands:__fakeEngine.log.slice(__delayMark).filter(e=>e.command).map(e=>e.command),
      playing:state.hostPlaybackSession.phase==='playing'&&state.hostPlaybackSession.logicalPlayIntent!==false,
      held:Boolean(state.localVideoHeldForAudio),captured:Boolean(state.hostPlaybackSession.audio.bilikaraPitchSource),
      toast:elements.appToast?.textContent||'',gain:t('player.volumeUnavailable')}));
    await page.evaluate(()=>{delete navigator.userAgent;});
    assert.deepEqual(afterDelay.commands.filter(c=>c!=='settings'),[],'a delay change issues no seek/pause/play');
    assert.equal(afterDelay.playing,true);assert.equal(afterDelay.held,false);assert.equal(afterDelay.captured,false);
    assert.ok(!afterDelay.toast.includes(afterDelay.gain),afterDelay.toast);

    // Natural end: one drained EOS advances exactly once through AppState. The
    // first program is long enough for the checks above on a loaded machine;
    // a seek near its end ends it. Later programs run long enough for the
    // switching checks below.
    await page.evaluate(()=>{window.__fakeEngineDuration=5;});
    await host.api('/api/player/control',{action:'seek-absolute',item_id:first.item,playback_generation:first.generation,target_seconds:59.5});
    await page.waitForFunction(g=>state.data.playback_generation>g&&state.hostPlaybackSession?.engine==='gstreamer'
      &&state.hostPlaybackSession.playbackGeneration===state.data.playback_generation,first.generation,{timeout:30000});
    const advanced=await host.api('/api/state');
    assert.equal(advanced.history.length,1,'one history entry for one completion');
    assert.notEqual(advanced.current_item.id,first.item);
    // Replayed and stale observations of the retired program are ignored.
    const before=advanced.playback_generation;
    await page.evaluate(()=>{const stale=window.__firstProgram;
      __fakeEngine.emit(stale,'eos',{drained:true,watchdog:false});__fakeEngine.emit(stale,'eos',{drained:true,watchdog:false});
      __fakeEngine.emit(stale,'error',{code:'stale',fatal:true});});
    await page.waitForTimeout(800);
    const afterStale=await host.api('/api/state');
    assert.equal(afterStale.playback_generation,before,'stale EOS cannot select Next');
    assert.equal(afterStale.history.length,1);
    assert.equal(await page.evaluate(()=>state.mediaEngineFallback),null,'stale fatal error cannot trigger fallback');

    // Deliberate switch to Legacy reloads the same claimed program at its
    // logical position; no Next, no history, no queue change.
    // Wait until the configured inter-song transition released the new song.
    await page.waitForFunction(()=>state.hostPlaybackSession?.phase==='playing'
      &&!shouldHoldCurrentItemForTransition(state.data.current_item),null,{timeout:30000});
    const second=await host.api('/api/state');
    await host.api('/api/player/control',{action:'pause',item_id:second.current_item.id,playback_generation:second.playback_generation});
    await host.api('/api/player/control',{action:'seek-absolute',item_id:second.current_item.id,playback_generation:second.playback_generation,target_seconds:1.5});
    await page.waitForFunction(()=>Math.abs(state.hostPlaybackSession.video.currentTime-1.5)<.3&&state.hostPlaybackSession.logicalPlayIntent===false
      &&!state.hostPlaybackSession.seekSettling&&!state.data.player_control_command);
    const queueBefore=(await host.api('/api/state')).playlist.map(i=>i.id);
    // Exercise the real settings listener (the popover need not be open).
    await page.evaluate(()=>{const select=document.getElementById('playback-engine-select');
      select.value='legacy';select.dispatchEvent(new Event('change'));});
    await page.waitForFunction(g=>state.hostPlaybackSession?.engine!=='gstreamer'&&state.hostPlaybackSession?.playbackGeneration===g
      &&state.hostPlaybackSession.readyCommitted,before,{timeout:30000});
    const legacy=await page.evaluate(()=>({paused:state.hostPlaybackSession.video.paused,time:state.hostPlaybackSession.video.currentTime,
      intent:state.hostPlaybackSession.logicalPlayIntent,phase:state.hostPlaybackSession.phase,should:state.localShouldBePlaying,
      restore:state.pendingPlaybackRestore,
      nativeVideo:document.documentElement.dataset.nativeVideo||null,element:state.hostPlaybackSession.video instanceof HTMLVideoElement,
      stopped:__fakeEngine.log.filter(e=>e.command==='stop').length}));
    assert.equal(legacy.element,true);assert.equal(legacy.nativeVideo,null);assert.equal(legacy.paused,true,'pause intent preserved '+JSON.stringify(legacy));
    assert.ok(Math.abs(legacy.time-1.5)<.6,`position preserved: ${legacy.time}`);assert.ok(legacy.stopped>=1,'native engine retired');
    const afterSwitch=await host.api('/api/state');
    assert.equal(afterSwitch.playback_generation,before);assert.equal(afterSwitch.history.length,1);
    assert.deepEqual(afterSwitch.playlist.map(i=>i.id),queueBefore);

    // Switch back, then an unrecoverable native failure falls back once.
    await page.evaluate(()=>changeMediaEnginePreference('gstreamer'));
    await page.waitForFunction(g=>state.hostPlaybackSession?.engine==='gstreamer'&&state.hostPlaybackSession.playbackGeneration===g&&state.hostPlaybackSession.readyCommitted,before,{timeout:30000});
    // An engine chosen while a TV plays takes over when the song comes back, not
    // only with the next one. Meanwhile no engine plays, and the setting names none.
    await page.evaluate(()=>changeMediaEnginePreference('legacy'));
    await page.waitForFunction(()=>state.hostPlaybackSession?.video instanceof HTMLVideoElement&&state.hostPlaybackSession.readyCommitted);
    await page.evaluate(async()=>{const real=networkOutputOwnsPlayback;window.__casting=true;networkOutputOwnsPlayback=()=>window.__casting||real();render();
      await changeMediaEnginePreference('gstreamer');});
    const casting=await page.evaluate(()=>({engine:activeMediaEngine(),text:document.getElementById('playback-engine-status').textContent}));
    assert.deepEqual(casting,{engine:'legacy',text:''});
    await page.evaluate(()=>{window.__casting=false;render();});
    await page.waitForFunction(g=>state.hostPlaybackSession?.engine==='gstreamer'&&state.hostPlaybackSession.playbackGeneration===g&&state.hostPlaybackSession.readyCommitted,before,{timeout:30000});
    await page.evaluate(()=>__fakeEngine.setFailLoad(true));
    await page.evaluate(()=>{const s=state.hostPlaybackSession;__fakeEngine.emit(s.mediaBackend.program,'error',{code:'pipeline-error',fatal:true,detail:'test'});});
    await page.waitForFunction(g=>state.mediaEngineFallback&&state.hostPlaybackSession?.engine!=='gstreamer'&&state.hostPlaybackSession?.playbackGeneration===g,before,{timeout:30000});
    const fallback=await page.evaluate(()=>({reason:state.mediaEngineFallback.reason,row:document.getElementById('playback-engine-row').dataset.fallback,
      code:document.getElementById('playback-engine-row').dataset.engineReason,text:document.getElementById('playback-engine-status').textContent,loads:__fakeEngine.log.filter(e=>e.command==='load').length}));
    assert.equal(fallback.reason,'pipeline-error');assert.equal(fallback.row,'true');assert.equal(fallback.code,'pipeline-error');assert.doesNotMatch(fallback.text,/pipeline-error/);
    for(const [language,words] of [['en',/\(internal error\)/],['zh',/（内部错误）/]]){
      await page.evaluate(language=>setLanguage(language),language);
      assert.match(await page.locator('#playback-engine-status').textContent(),words,language);
    }
    await page.waitForTimeout(1500);
    const loadsLater=await page.evaluate(()=>__fakeEngine.log.filter(e=>e.command==='load').length);
    assert.equal(loadsLater,fallback.loads,'fallback never retries the native engine by itself');
    const afterFallback=await host.api('/api/state');
    assert.equal(afterFallback.playback_generation,before);assert.equal(afterFallback.history.length,1);
    assert.deepEqual(errors,[]);
  } finally {await browser?.close();await host.close();}
});

test('Android opt-in uses the shared claim and Legacy waits for native retirement',{timeout:240000},async()=>{
  const home=mkdtempSync(path.join(tmpdir(),'android-native-playback-')),{video,audio}=await media(home);
  const host=await RunningHost.start(await fixtureHost(),home,[home,path.join(root,'static'),video,audio,'2'],isolatedEnvironment(home),true);
  let browser;
  try {
    browser=await chromium.launch({headless:true});
    const context=await browser.newContext({viewport:{width:412,height:850},hasTouch:true});
    await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    await context.route('**/*',route=>new URL(route.request().url()).origin===host.base?route.continue():route.abort());
    await context.addInitScript(installFakeEngine,'android');
    const page=await context.newPage();
    await page.goto(host.base);
    await page.waitForFunction(()=>state.mediaEngineStatus?.configured==='legacy'
      &&state.hostPlaybackSession?.video instanceof HTMLVideoElement);
    const first=await host.api('/api/state');
    await page.evaluate(()=>changeMediaEnginePreference('android'));
    try {
      await page.waitForFunction(()=>state.hostPlaybackSession?.engine==='android'&&state.hostPlaybackSession.phase==='playing');
    } catch (error) {
      const debug = await page.evaluate(()=>({
        status:state.mediaEngineStatus, fallback:state.mediaEngineFallback,
        phase:state.hostPlaybackSession?.phase, engine:state.hostPlaybackSession?.engine,
        intent:state.hostPlaybackSession?.logicalPlayIntent, commands:__fakeEngine.log,
      }));
      throw new Error(JSON.stringify(debug), {cause:error});
    }
    assert.equal(await page.locator('#player-frame video,#player-frame audio').count(),0);
    assert.equal(await page.locator('.player-panel').evaluate(panel=>getComputedStyle(panel,'::after').content),'none',
      'the Android phone stage also uses the borderless mobile page background');
    // Dual-screen keeps the selected Android engine: its one decoder stays
    // loaded, the Audience scene carries the native picture and the Host
    // stage yields it. Leaving dual-screen returns the picture.
    const composition=async(page,dual)=>{
      await page.evaluate(dual=>{
        window.__dualSession=state.hostPlaybackSession;
        window.__dualLoads=__fakeEngine.log.filter(e=>e.command==='load').length;
        state.presentationSession={...state.presentationSession,mode:dual?'localDualScreen':'singleScreen',phase:dual?'active':'inactive'};
        applyPresentationCompositionDom(state.presentationSession.generation,dual?'stageOnly':'combined');
      },dual);
      // The stage report crosses the asynchronous shell transport.
      await page.waitForFunction(dual=>__fakeEngine.log.filter(e=>'surface' in e).at(-1)?.surface===!dual,dual,{timeout:5000})
        .catch(()=>{});
      return page.evaluate(()=>({same:state.hostPlaybackSession===window.__dualSession,engine:state.hostPlaybackSession.engine,
        reloaded:__fakeEngine.log.filter(e=>e.command==='load').length!==window.__dualLoads,
        scene:currentPresentationScene().nativeSurface,
        hostStage:__fakeEngine.log.filter(e=>'surface' in e).at(-1)?.surface}));
    };
    assert.deepEqual(await composition(page,true),{same:true,engine:'android',reloaded:false,scene:true,hostStage:false});
    assert.deepEqual(await composition(page,false),{same:true,engine:'android',reloaded:false,scene:true,hostStage:true});
    await page.evaluate(()=>{
      window.__holdNativeStop=true;
      __fakeEngine.emit(state.hostPlaybackSession.mediaBackend.program,'error',{code:'android-test-backend',fatal:true});
    });
    await page.waitForFunction(()=>window.__releaseNativeStop&&state.mediaEngineFallback);
    assert.equal(await page.locator('#player-frame video[src],#player-frame audio[src]').count(),0,
      'Legacy cannot load a source until native teardown acknowledges');
    await page.evaluate(()=>window.__releaseNativeStop());
    await page.waitForFunction(()=>state.hostPlaybackSession?.video instanceof HTMLVideoElement
      &&state.hostPlaybackSession.loadingStarted);
    const after=await host.api('/api/state');
    assert.equal(after.playback_generation,first.playback_generation);
    assert.equal(after.current_item.id,first.current_item.id);
    assert.deepEqual(after.history,first.history);
  } finally {
    await browser?.close();
    await host.close();
  }
});

test('iOS native stage taps toggle the overlay and playback; swipe commits only on release',{timeout:90000},async t=>{
  const {rmSync}=await import('node:fs');
  const home=mkdtempSync(path.join(tmpdir(),'ios-native-gestures-'));
  t.after(()=>rmSync(home,{recursive:true,force:true}));
  const {video,audio}=await media(home);
  const host=await RunningHost.start(await fixtureHost(),home,[home,path.join(root,'static'),video,audio,'2'],isolatedEnvironment(home),true);
  const browser=await chromium.launch({headless:true});
  try {
    const context=await browser.newContext({viewport:{width:393,height:844},hasTouch:true});
    await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    await context.addInitScript(installFakeEngine,'ios');
    await context.route('**/*',async route=>{
      const url=new URL(route.request().url());
      if(url.origin!==host.base)return route.abort();
      if(url.pathname!=='/')return route.continue();
      const response=await route.fetch();
      return route.fulfill({response,body:(await response.text()).replace('data-host-platform="android"','data-host-platform="ios"')});
    });
    const page=await context.newPage();
    await page.goto(host.base);
    await page.waitForFunction(()=>state.hostPlaybackSession?.engine==='ios'&&state.hostPlaybackSession.phase==='playing');
    const controls=page.locator('#presentation-host-controls');
    assert.equal(await controls.isVisible(),false);
    assert.equal(await page.locator('.player-panel').evaluate(panel=>getComputedStyle(panel,'::after').content),'none');
    const audience=await context.newPage();
    await audience.route('**/controller.js', route=>route.fulfill({body:'',contentType:'application/javascript'}));
    await audience.goto(host.base+'/controller.html?presentationGeneration=42');
    await audience.evaluate(()=>{document.documentElement.dataset.nativeVideo='active';});
    assert.equal(await audience.locator('body').evaluate(body=>getComputedStyle(body,'::before').content),'none',
      'the shared Host gradient must not mask the native audience surface');
    await audience.close();
    let box=await page.locator('#player-frame').boundingBox();
    const point=()=>({x:box.x+box.width/2,y:box.y+box.height/3});
    const commands=name=>page.evaluate(name=>__fakeEngine.log.filter(row=>row.command===name),name);
    const pausesBefore=(await commands('pause')).length;
    let {x,y}=point();
    await page.touchscreen.tap(x,y);
    await controls.waitFor({state:'visible'});
    assert.equal((await commands('pause')).length,pausesBefore);
    await page.touchscreen.tap(x,y);
    await controls.waitFor({state:'hidden'});
    await page.touchscreen.tap(x,y);
    await page.touchscreen.tap(x,y);
    await page.waitForFunction(()=>state.hostPlaybackSession.phase==='paused');
    assert.equal((await commands('pause')).length,pausesBefore+1);

    await page.mouse.move(x,y);await page.mouse.down();await page.mouse.move(x+85,y);
    assert.equal((await commands('seek')).length,0,'no seek before release');
    await page.mouse.move(x+6,y);await page.mouse.up();
    assert.equal((await commands('seek')).length,0,'dragging back cancels');
    await page.mouse.move(x,y);await page.mouse.down();await page.mouse.move(x+85,y);await page.mouse.up();
    await page.waitForFunction(()=>__fakeEngine.log.some(row=>row.command==='seek'));
    const [seek]=await commands('seek');
    assert.ok(seek.seconds>=15&&seek.seconds<20);
    assert.equal(seek.play,false,'seeking retains pause intent');

    await page.evaluate(()=>{
      document.body.classList.add('is-tauri-fullscreen-active');
      elements.playerPanel.classList.add('is-tauri-fullscreen');
      renderPresentationHostSurface();
    });
    await controls.waitFor({state:'hidden'});
    box=await page.locator('#player-frame').boundingBox();({x,y}=point());
    await page.touchscreen.tap(x,y);
    await controls.waitFor({state:'visible'});
    await page.waitForTimeout(2200);
    assert.equal(await controls.isVisible(),true,'the former 1.8s cursor timer cannot hide the iOS transport');
    await controls.waitFor({state:'hidden',timeout:5000});
    assert.equal((await commands('pause')).length,pausesBefore+1);
    assert.equal((await commands('seek')).length,1);

    await page.evaluate(()=>{
      document.body.classList.remove('is-tauri-fullscreen-active');
      elements.playerPanel.classList.remove('is-tauri-fullscreen');
      renderPresentationHostSurface();
    });
    // The transport lies inside the picture in every arrangement, not beside it.
    for(const [width,height] of [[393,844],[844,390],[1024,768]]) {
      await page.setViewportSize({width,height});
      await page.waitForFunction(([width,height])=>innerWidth===width&&innerHeight===height,[width,height]);
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      box=await page.locator('#player-frame').boundingBox();({x,y}=point());
      await page.touchscreen.tap(x,y);
      await controls.waitFor({state:'visible'});
      await page.waitForFunction(()=>{
        const row=elements.presentationHostControls,r=row.getBoundingClientRect(),f=elements.playerFrame.getBoundingClientRect(),p=elements.playerPanel.getBoundingClientRect();
        // A picture too narrow for the buttons and the progress bar lets it reach past its sides.
        const across=f.width>=376||p.width<=376?Math.abs(r.left-f.left-8)<=1&&Math.abs(f.right-r.right-8)<=1:Math.abs(r.width-360)<=1&&r.left>=p.left+7&&r.right<=p.right-7;
        return across&&Math.abs(f.bottom-r.bottom-8)<=1&&r.top>=f.top
          &&row.scrollWidth<=row.clientWidth+1&&elements.presentationHostProgress.getBoundingClientRect().width>50;
      },null,{timeout:4000}).catch(async error=>{throw new Error(`${width}x${height}: ${error.message} ${JSON.stringify(await page.evaluate(()=>{
        const rect=n=>{const r=n.getBoundingClientRect();return [r.left,r.top,r.right,r.bottom].map(Math.round);},row=elements.presentationHostControls;
        return {row:rect(row),frame:rect(elements.playerFrame),panel:rect(elements.playerPanel),wide:[row.scrollWidth,row.clientWidth],progress:rect(elements.presentationHostProgress),
          columns:document.documentElement.dataset.hostColumns,style:elements.playerPanel.getAttribute('style')};}))}`);});
      await page.touchscreen.tap(x,y);
      await controls.waitFor({state:'hidden'});
    }
    // A low phone page scrolls as a whole: the hole ends with the page and does
    // not show the native picture behind the toolbar.
    await page.setViewportSize({width:667,height:375});
    await page.waitForFunction(()=>elements.playerPanel.classList.contains('is-whole-stage-scrollable'));
    const holeAt=owner=>page.waitForFunction(owner=>{
      const top=Number(document.documentElement.style.getPropertyValue('--native-video-hole').match(/Z M[\d.]+ ([\d.]+)H/)?.[1]);
      const frame=elements.playerFrame.getBoundingClientRect().top,panel=elements.playerPanel.getBoundingClientRect().top;
      return owner==='panel'?frame<panel-1&&Math.abs(top-panel)<1:Math.abs(top-frame)<1;
    },owner);
    await holeAt('frame');
    await page.evaluate(()=>{elements.playerPanel.scrollTop=100;});
    await holeAt('panel');
  } finally {await browser.close();await host.close();}
});
