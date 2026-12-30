// Real Chromium touch input, native Rust Host and synthetic local media.
import assert from 'node:assert/strict';
import {cpSync,mkdirSync,mkdtempSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {chromium} from 'playwright';
import visibleBounds from './browser/playback_visible_bounds.cjs';
import {root,runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost,isolatedEnvironment} from './native_host_support.mjs';
import {historySettled} from './remote_history_support.mjs';

for (const variant of ['morph','slide']) test(`real Remote first-use and ${variant} sheet gestures`,{timeout:100000},async()=>{
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-sheet-'));
  const evidence=path.join(process.env.BILIKARA_RESTART_SCREENSHOTS || mkdtempSync(path.join(tmpdir(),'bilikara-sheet-evidence-')),variant);
  mkdirSync(evidence,{recursive:true});
  let browser,host,passed=false,identityReady=false,phase='setup';
  const errors=[],external=[],commands=[],httpFailures=[],warnings=[],geometry=[];
  const failureDetails=[];
  try {
    const video=path.join(home,'video.mp4'),audio=path.join(home,'audio.m4a');
    if (process.env.BILIKARA_TEST_MEDIA_VIDEO || process.env.BILIKARA_TEST_MEDIA_AUDIO) {
      assert.ok(process.env.BILIKARA_TEST_MEDIA_VIDEO && process.env.BILIKARA_TEST_MEDIA_AUDIO, 'Both cached synthetic fixtures are required');
      cpSync(process.env.BILIKARA_TEST_MEDIA_VIDEO,video); cpSync(process.env.BILIKARA_TEST_MEDIA_AUDIO,audio);
    } else for (const [file,args] of [[video,['-f','lavfi','-i','color=c=0x224466:s=640x360:r=10:d=120','-c:v','libx264','-preset','ultrafast','-pix_fmt','yuv420p']],
      [audio,['-f','lavfi','-i','sine=frequency=220:sample_rate=48000:duration=120','-af','volume=0.01','-c:a','aac']]]) {
      const result=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-y',...args,file],process.env,30000);
      assert.equal(result.status,0,result.stderr);
    }
    const assets=path.join(home,'static');cpSync(path.join(root,'static'),assets,{recursive:true});
    // An owned, trusted comparison build selects the alternate constructor.
    // The product defaults to morph; no URL/storage setting or live DOM changes.
    if (variant==='slide') {
      const file=path.join(assets,'remote.js'),source=readFileSync(file,'utf8');
      const anchor='layout: () => applyPlaybackSheetAdaptiveLayout(),';
      assert.equal(source.split(anchor).length,2);
      writeFileSync(file,source.replace(anchor,anchor+'\n    variant: "slide",'),'utf8');
    }
    host=await RunningHost.start(process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(),home,
      [home,assets,video,audio,'3'],isolatedEnvironment(home),true);
    browser=await chromium.launch({headless:process.env.BILIKARA_RESTART_HEADED!=='1',args:['--autoplay-policy=no-user-gesture-required']});
    const playerContext=await browser.newContext({viewport:{width:1000,height:800}});
    await playerContext.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    const context=await browser.newContext({viewport:{width:375,height:812},hasTouch:true,isMobile:true,
      recordVideo:{dir:path.join(evidence,'video'),size:{width:375,height:812}}});
    for (const c of [playerContext,context]) {
      await c.addInitScript(()=>{localStorage.setItem('bilikara.update.automatic','false');localStorage.setItem('bilikara.ui.language','zh');});
      await c.route('**/*',route=>{
        if(new URL(route.request().url()).origin===host.base)return route.continue();
        external.push(new URL(route.request().url()).origin);return route.abort();
      });
    }
    const player=await playerContext.newPage(),remote=await context.newPage();
    for(const p of [player,remote]) {
      p.setDefaultTimeout(12000);
      p.on('pageerror',error=>errors.push(error.message));
      p.on('console',message=>{if(['error','warning'].includes(message.type()))warnings.push({text:message.text(),url:message.location().url});});
      p.on('response',response=>{
        if(response.status()<400)return;
        const failure={path:new URL(response.url()).pathname,status:response.status(),beforeIdentity:!identityReady,phase};
        httpFailures.push(failure);
        if(p===player && response.status()===409 && failure.path==='/api/player/status' && response.request().method()==='POST'){
          const report=response.request().postDataJSON();
          failure.item=report.item_id;
          failure.generation=report.playback_generation;
          failureDetails.push(response.json().then(reply=>{failure.code=reply.code;}).catch(()=>{}));
        }
      });
      p.on('request',request=>{if(['/api/player/control','/api/player/next'].includes(new URL(request.url()).pathname))commands.push(request.postDataJSON());});
    }
    await player.goto(host.base);
    await player.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted);
    await remote.goto(host.base+'/remote');
    await remote.locator('#remote-identity-input').fill('Gesture fixture');
    await remote.locator('#remote-identity-submit').click();
    await remote.locator('#remote-identity-modal').waitFor({state:'hidden'});identityReady=true;
    assert.equal(await remote.title(),'bilikara remote');
    const sheet=remote.locator('#playback-sheet'),dock=remote.locator('#playback-dock');
    const menu=remote.locator('.playback-restart-popover'),header=remote.locator('.playback-sheet-status-header');
    const collapse=remote.locator('#playback-sheet-collapse');
    const cdp=await context.newCDPSession(remote);
    await remote.evaluate(fn=>{window.playbackVisibleBounds=(0,eval)('('+fn+')');},visibleBounds.toString());
    const touch=async(type,x=0,y=0,at)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints:type==='touchEnd'||type==='touchCancel'?[]:[{x,y}],...(at?{timestamp:at/1000}:{})});
    const screen=async(name)=>{
      const metrics=await remote.evaluate(()=>({width:innerWidth,height:innerHeight,overflow:document.documentElement.scrollWidth>innerWidth,selection:String(getSelection()),open:state.playbackSheetOpen,active:!!playbackSheetGesture?.active,
        panel:playbackVisibleBounds(document.querySelector('#playback-sheet-panel'))}));
      assert.equal(metrics.overflow,false);assert.equal(metrics.selection,'');
      geometry.push({name,...metrics});await remote.screenshot({path:path.join(evidence,name+'.png')});
    };
    const idle=()=>remote.waitForFunction(()=>!playbackSheetGesture?.active);
    // Visibility begins before the morph finishes; its body remains inert and
    // controls can still be outside the viewport until the actual owner settles.
    const openByClick=async()=>{await dock.tap();await sheet.waitFor({state:'visible'});await idle();};
    const closeByClick=async()=>{await collapse.tap();await sheet.waitFor({state:'hidden'});};
    const clickMotion=async(expanded)=>{
      // Read actual rendered frames around the click, without modifying UI.
      const observed=remote.evaluate(async()=>{
        const frames=[];let seen=false;
        for(const until=performance.now()+10000;performance.now()<until&&frames.length<100;) {
          await new Promise(resolve=>requestAnimationFrame(resolve));
          const active=!!playbackSheetGesture?.active;
          if(active) {
            seen=true;
            const panel=document.querySelector('#playback-sheet-panel'),handle=document.querySelector('#playback-sheet-collapse');
            const rect=playbackVisibleBounds(panel);
            frames.push({width:rect.width,height:rect.height,dragging:document.querySelector('#playback-sheet').classList.contains('is-dragging'),bar:getComputedStyle(handle,'::after').content});
          } else if(seen) return frames;
        }
        return frames;
      });
      await (expanded?dock:collapse).tap();
      const frames=await observed;
      assert.ok(frames.length>=2,'Click has real intermediate frames');
      assert.ok(frames.every(frame=>!frame.dragging&&frame.bar==='""'),'Click and drag use the same visible handle');
      if(variant==='morph') {
        assert.ok(Math.max(...frames.map(frame=>frame.width))-Math.min(...frames.map(frame=>frame.width))>4,'Click morphs width, rather than sliding a full-width panel');
        assert.ok(Math.max(...frames.map(frame=>frame.height))-Math.min(...frames.map(frame=>frame.height))>30,'Click morphs the surface height');
      }
      await idle();assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),expanded);
      geometry.push({name:expanded?'click-open-frames':'click-close-frames',frames});
    };
    phase='first-use';
    await openByClick();
    await remote.waitForFunction(()=>document.querySelector('.playback-restart-popover').classList.contains('is-hint-open'));
    await delay(220);
    assert.equal(await menu.getAttribute('aria-hidden'),'true');
    assert.equal(await menu.locator('.playback-restart-action').isDisabled(),true);
    assert.equal(await remote.locator('[data-control-action="next-track"]').evaluate(node=>node.tabIndex),0,'Passive preview keeps the original Next keyboard accessible');
    assert.equal(await remote.locator('.playback-restart-next').count(),0,'Preview owns no duplicate Next target');
    assert.equal(await remote.locator('[data-control-action="next-track"]').getAttribute('aria-expanded'),'false');
    await screen('first-use-expanded');
    await remote.waitForFunction(()=>localStorage.getItem('bilikara.ui.playback-restart-seen.remote.v1')==='true');
    await menu.waitFor({state:'hidden'});assert.deepEqual(commands,[]);
    // A separate owned profile has not seen the hint. A touch on its passive
    // extra icon must not click the progress control underneath it.
    const storage=await context.storageState();
    for(const origin of storage.origins) origin.localStorage=origin.localStorage.filter(entry=>entry.name!=='bilikara.ui.playback-restart-seen.remote.v1');
    const hintContext=await browser.newContext({viewport:{width:375,height:812},hasTouch:true,isMobile:true,storageState:storage});
    await hintContext.route('**/*',route=>{
      if(new URL(route.request().url()).origin===host.base)return route.continue();
      external.push(new URL(route.request().url()).origin);return route.abort();
    });
    const hintPage=await hintContext.newPage();
    hintPage.on('pageerror',error=>errors.push(error.message));
    hintPage.on('request',request=>{if(new URL(request.url()).pathname==='/api/player/control')commands.push(request.postDataJSON());});
    await hintPage.goto(host.base+'/remote');
    await hintPage.locator('#remote-identity-modal').waitFor({state:'hidden'});
    await hintPage.locator('#playback-dock').tap();
    await hintPage.waitForFunction(()=>{const hint=document.querySelector('.playback-restart-popover');
      return hint.classList.contains('is-hint-open')&&!hint.getAnimations({subtree:true}).some(motion=>motion.playState==='running'&&Number.isFinite(motion.effect.getComputedTiming().endTime));});
    const preview=await hintPage.locator('.playback-restart-popover .playback-restart-action').boundingBox();
    await hintPage.touchscreen.tap(preview.x+preview.width/2,preview.y+preview.height/2);await delay(200);
    assert.equal(await hintPage.locator('.playback-restart-popover').isVisible(),false);
    assert.notEqual(await hintPage.evaluate(()=>localStorage.getItem('bilikara.ui.playback-restart-seen.remote.v1')),'true','An interrupted hint was not completed');
    assert.deepEqual(commands,[],'Passive hint touch cannot seek underneath it');await hintPage.close();
    // The volume editor above the sheet covers the place of the hint. The hint waits
    // for it, or it would be shown to nobody and take the first press on +10.
    const editorPage=await hintContext.newPage();await editorPage.setViewportSize({width:440,height:956});
    editorPage.on('pageerror',error=>errors.push(error.message));
    const volumes=[];
    editorPage.on('request',request=>{if(request.method()==='POST'&&new URL(request.url()).pathname==='/api/player/volume')volumes.push(request.postDataJSON().volume_percent);});
    await editorPage.goto(host.base+'/remote');
    await editorPage.locator('#remote-identity-modal').waitFor({state:'hidden'});
    await editorPage.locator('#playback-dock').tap();
    await editorPage.waitForFunction(()=>state.playbackSheetOpen&&!playbackSheetGesture.active);
    await editorPage.locator('#remote-volume-value').tap();
    const editor=editorPage.locator('.volume-adjust-popover');await editor.waitFor({state:'visible'});
    // Without the editor the hint is up from 0.9 s after the last touch for 1.4 s.
    await delay(1500);
    const volume=Number(await editor.locator('input[type=number]').inputValue());
    const hintUnderEditor=await editorPage.evaluate(()=>document.querySelector('.playback-restart-popover').classList.contains('is-hint-open'));
    await editor.locator('[data-volume-step="10"]').tap();await delay(300);
    assert.deepEqual({hintUnderEditor,volumes},{hintUnderEditor:false,volumes:[volume+10]},'The first press in the volume editor counts');
    await editor.locator('[data-volume-step="-10"]').tap();
    await editorPage.waitForFunction(value=>state.data.player_settings.volume_percent===value&&!document.querySelector('.volume-adjust-popover [aria-busy="true"]'),volume);
    await editor.locator('[data-volume-close]').tap();await editor.waitFor({state:'hidden'});
    await editorPage.waitForFunction(()=>document.querySelector('.playback-restart-popover').classList.contains('is-hint-open'));
    await editorPage.close();
    await closeByClick();await openByClick();await delay(950);
    assert.equal(await menu.isVisible(),false,'Completed hint never repeats');await closeByClick();
    phase='click-morph';
    await clickMotion(true);await clickMotion(false);
    // A keyboard that folds away, or an address bar, resizes the page while the sheet
    // moves. The press that started the motion still decides where it ends.
    for(const expanded of [true,false]) {
      const moving=await remote.evaluate(async expanded=>{
        document.querySelector(expanded?'#playback-dock':'#playback-sheet-collapse').click();
        await new Promise(resolve=>requestAnimationFrame(resolve));
        const moving=playbackSheetGesture.active;
        visualViewport.dispatchEvent(new Event('resize'));
        return moving;
      },expanded);
      assert.equal(moving,true,'the resize comes during the motion');
      await idle();assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),expanded,'A resize does not undo the press');
      await sheet.waitFor({state:expanded?'visible':'hidden'});
    }
    // Escape while click-opening reverses from its current position. A fresh
    // click after settling must own a new animation, not an old callback.
    await dock.tap();await delay(45);await remote.keyboard.press('Escape');
    await idle();await sheet.waitFor({state:'hidden'});
    assert.equal(await remote.locator('.playback-sheet-dock-ghost').count(),0);
    assert.equal(await remote.evaluate(()=>document.querySelector('.remote-shell').inert),false);
    await openByClick();await closeByClick();
    phase='gestures';
    // The hidden seek thumb is a reveal-only first gesture, including its
    // native range default. Only a second real tap submits a seek command.
    await openByClick();
    const seek=remote.locator('#playback-sheet-seek');
    const seekBox=await seek.boundingBox(),seekBefore=commands.length,previousPosition=Number(await seek.inputValue());
    await remote.touchscreen.tap(seekBox.x+seekBox.width*.6,seekBox.y+seekBox.height/2);
    assert.equal(await seek.evaluate(node=>node.classList.contains('is-engaged')),true);
    assert.equal(commands.length,seekBefore,'First tap reveals without a native track jump');
    assert.ok(Math.abs(Number(await seek.inputValue())-previousPosition)<=2,'Reveal keeps the real playback position');
    const seekRequest=remote.waitForRequest(request=>new URL(request.url()).pathname==='/api/player/control');
    await remote.touchscreen.tap(seekBox.x+seekBox.width*.25,seekBox.y+seekBox.height/2);await seekRequest;
    await remote.waitForFunction(()=>!state.playerControlPendingAction);
    assert.equal(commands.length,seekBefore+1); assert.equal(commands.at(-1).action,'seek-absolute');
    commands.splice(seekBefore);
    await closeByClick();
    // Spacious content: the non-control body surface can collapse the sheet.
    await remote.setViewportSize({width:1000,height:700});await openByClick();await idle();
    const body=remote.locator('.playback-sheet-body');
    assert.equal(await body.evaluate(node=>node.scrollHeight>node.clientHeight+1),false);
    let base=await body.boundingBox(),baseX=base.x+3,baseY=base.y+20;
    // Cross the measured slide midpoint, which also closes the shorter morph
    // path. A fixed 300px drag may stop on the expanded side; taking the
    // evidence screenshot before release must not require a recent flick.
    const panelBox=await remote.locator('#playback-sheet-panel').boundingBox();
    const bodyCloseDistance=.65*(remote.viewportSize().height-panelBox.y);
    assert.ok(baseY+bodyCloseDistance<remote.viewportSize().height,'the body close stays within the touch viewport');
    await touch('touchStart',baseX,baseY);
    for(const fraction of [.1,.3,.6,1]){await touch('touchMove',baseX,baseY+bodyCloseDistance*fraction);await delay(30);}
    assert.equal(await remote.evaluate(()=>playbackSheetGesture.active),true);
    await screen('body-swipe-closing');
    assert.ok(await sheet.locator('.playback-sheet-backdrop').evaluate(node=>parseFloat(getComputedStyle(node).opacity)<.5),'body close passes the position midpoint without depending on release velocity');
    await touch('touchEnd');await idle();await sheet.waitFor({state:'hidden'});
    await openByClick();
    // An ordinary control keeps its tap/jitter behavior. A deliberate vertical
    // drag from that same real target closes without dispatching its action.
    const play=remote.locator('[data-control-action="toggle-play"]');
    const controlPoint=async(name)=>{
      await play.tap({trial:true});
      const point=await play.evaluate(button=>{
        const box=button.getBoundingClientRect(),x=box.x+box.width/2,y=box.y+box.height/2;
        return {x,y,box:{x:box.x,y:box.y,width:box.width,height:box.height},
          active:!!playbackSheetGesture?.active,bodyInert:document.querySelector('.playback-sheet-body').inert,
          disabled:button.disabled,hit:button.contains(document.elementFromPoint(x,y)),
          jitterHit:button.contains(document.elementFromPoint(x+2,y+3))};
      });
      geometry.push({name,...point});
      assert.equal(point.active,false,'control input waits for the real sheet motion owner');
      assert.equal(point.bodyInert,false,'the control body is interactive');
      assert.equal(point.disabled,false,'the real control is enabled');
      assert.ok(point.hit&&point.jitterHit,'fresh control coordinates hit its actual touch target');
      return point;
    };
    const beforeTap=commands.length;
    for(let i=0;i<2;i++){
      const {x,y}=await controlPoint(`control-tap-before-${i}`);
      const reply=remote.waitForResponse(r=>new URL(r.url()).pathname==='/api/player/control');
      await touch('touchStart',x,y);
      await touch('touchMove',x+2,y+3);
      await touch('touchEnd');await reply;await remote.waitForFunction(()=>!state.playerControlPendingAction);
      assert.equal(commands.length,beforeTap+i+1,'small pointer jitter retains a single ordinary activation');
      assert.equal(await remote.evaluate(()=>state.playbackSheetOpen&&!playbackSheetGesture.active),true);
    }
    commands.splice(beforeTap);
    const beforeDrag=commands.length;
    const {x:dragX,y:dragY}=await controlPoint('control-drag-before');
    await touch('touchStart',dragX,dragY);
    for(const dy of [16,60,130,220]){await touch('touchMove',dragX,dragY+dy);await delay(25);}
    assert.equal(await remote.evaluate(()=>playbackSheetGesture.active),true,'vertical intent can start on an ordinary button');
    await screen('button-drag-active');await touch('touchEnd');await idle();
    assert.equal(commands.length,beforeDrag,'releasing a claimed button gesture must not play/pause');
    // This short movement straddles slide's halfway point; its velocity may
    // settle either way. A top-row button permits a position-based close that
    // is independent of dispatch speed on a loaded browser runner.
    if(await remote.evaluate(()=>state.playbackSheetOpen))await closeByClick();
    await openByClick();
    const ratingBox=await remote.locator('#open-rating-button').boundingBox();assert.ok(ratingBox);
    const distance=await remote.evaluate(()=>.65*(innerHeight-document.querySelector('#playback-sheet-panel').getBoundingClientRect().top));
    const ratingX=ratingBox.x+ratingBox.width/2,ratingY=ratingBox.y+ratingBox.height/2;
    assert.ok(ratingY+distance<700,'the deliberate close stays within the touch viewport');
    await touch('touchStart',ratingX,ratingY);
    for(const fraction of [.1,.3,.6,1]){await touch('touchMove',ratingX,ratingY+distance*fraction);await delay(25);}
    await screen('button-swipe-closing');await touch('touchEnd');await idle();await sheet.waitFor({state:'hidden'});
    assert.equal(await remote.locator('.rating-modal').count(),0,'the claimed release cannot open a rating dialog');
    await openByClick();
    for(const id of ['current-requester','current-meta','current-cache-state'])assert.equal(await remote.locator(`#${id}`).evaluate(n=>getComputedStyle(n).userSelect),'none');
    const prose=await remote.locator('#current-requester').boundingBox();
    await touch('touchStart',prose.x+prose.width/2,prose.y+prose.height/2);await delay(550);await touch('touchEnd');
    assert.equal(await remote.evaluate(()=>String(getSelection())),'','holding playback metadata cannot select text');
    const field=await remote.locator('#remote-av-offset-input').boundingBox();
    await touch('touchStart',field.x+field.width/2,field.y+field.height/2);
    await touch('touchMove',field.x+field.width/2,field.y+field.height/2+120);await touch('touchEnd');
    assert.equal(await remote.evaluate(()=>playbackSheetGesture.active),false,'Inputs retain their own gestures');
    assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),true);await closeByClick();
    // Short content viewport: pushed up, the overflowing body scrolls from every place.
    await remote.setViewportSize({width:640,height:320});await openByClick();await idle();
    assert.equal(await body.evaluate(node=>node.scrollHeight>node.clientHeight+1),true);
    base=await body.boundingBox();baseX=base.x+3;baseY=base.y+Math.min(200,base.height-20);
    await touch('touchStart',baseX,baseY);
    for(const dy of [20,60,100,150]){await touch('touchMove',baseX,baseY-dy);await delay(30);}
    await touch('touchEnd');
    // A tap during native momentum scrolling can stop the scroll without clicking.
    const atRest=()=>remote.evaluate(()=>new Promise(resolve=>{const node=document.querySelector('.playback-sheet-body');let top=node.scrollTop,since=performance.now();
      const tick=()=>{if(node.scrollTop!==top){top=node.scrollTop;since=performance.now();}if(performance.now()-since>200)resolve(top);else requestAnimationFrame(tick);};tick();}));
    await atRest();
    assert.ok(await body.evaluate(node=>node.scrollTop)>0,'Scrolling wins over closing');
    assert.equal(await remote.evaluate(()=>state.playbackSheetOpen&&!playbackSheetGesture.active),true);
    await screen('short-body-scroll-priority');await closeByClick();
    // The browser must not take such a scroll for one of its own: it would use up the
    // next tap to stop a momentum that is not there.
    for(const flick of [true,false]){
      await openByClick();await body.evaluate(node=>{node.scrollTop=0;});
      await remote.waitForFunction(()=>!document.querySelector('.playback-sheet-body').classList.contains('is-scrolled'));
      await touch('touchStart',baseX,baseY);
      for(const dy of [20,60,100,150]){await touch('touchMove',baseX,baseY-dy);await delay(30);}
      if(!flick)await delay(150);
      await touch('touchEnd');assert.ok(await atRest()>0);
      await collapse.tap();await sheet.waitFor({state:'hidden',timeout:2000});
    }
    // Where its content has to scroll, the whole sheet is still its own handle: from every
    // place a pull at the top closes it and any other one scrolls. Nothing is pressed or selected.
    await remote.setViewportSize({width:393,height:560});await openByClick();await idle();
    const scrolled=()=>body.evaluate(node=>node.scrollTop),open=()=>remote.evaluate(()=>state.playbackSheetOpen&&!playbackSheetGesture.active);
    const toTop=async()=>{await body.evaluate(node=>{node.scrollTop=0;});await remote.waitForFunction(()=>!document.querySelector('.playback-sheet-body').classList.contains('is-scrolled'));};
    await toTop();await atRest();
    assert.equal(await body.evaluate(node=>node.scrollHeight>node.clientHeight+60),true);
    for(const id of ['#current-title','.playback-sheet-cover','#remote-volume-panel .panel-tag'])assert.equal(await remote.locator(id).evaluate(n=>getComputedStyle(n).userSelect),'none');
    assert.equal(await remote.locator('#remote-av-offset-input').evaluate(n=>getComputedStyle(n).userSelect),'text');
    const places={
      'the gap under the header':()=>remote.evaluate(()=>{const h=document.querySelector('.playback-sheet-status-header').getBoundingClientRect(),c=document.querySelector('.playback-sheet-cover').getBoundingClientRect();return [c.left+30,(h.bottom+c.top)/2];}),
      'the cover':()=>remote.evaluate(()=>{const r=document.querySelector('.playback-sheet-cover').getBoundingClientRect();return [r.left+r.width/2,r.bottom-6];}),
      'beside the song':()=>remote.evaluate(()=>{const r=document.querySelector('.playback-sheet-summary').getBoundingClientRect();return [r.right+8,r.top+20];}),
      'the play button':()=>remote.evaluate(()=>{const r=document.querySelector('[data-control-action="toggle-play"]').getBoundingClientRect();return [r.left+r.width/2,r.top+r.height/2];}),
      'a delay step':()=>remote.evaluate(()=>{const r=document.querySelector('[data-av-step="50"]').getBoundingClientRect();return [r.left+r.width/2,r.top+r.height/2];}),
      'the label of the delay':()=>remote.evaluate(()=>{const r=document.querySelector('#remote-av-sync-panel .panel-tag').getBoundingClientRect();return [r.left+10,r.top+r.height/2];}),
    };
    const quiet=commands.length;
    for(const [place,point] of Object.entries(places)){
      if(!await remote.evaluate(()=>state.playbackSheetOpen))await openByClick();await idle();await toTop();
      let [px,py]=await point();
      await touch('touchStart',px,py);
      for(const dy of [14,24,34]){await touch('touchMove',px,py-dy);await delay(30);}
      await delay(130);await touch('touchEnd');
      assert.ok(Math.abs(await scrolled()-20)<=2,`${place}: pushed up, the content follows the finger (${await scrolled()})`);
      assert.equal(await open(),true,place);
      await toTop();[px,py]=await point();
      const down=.65*(560-(await remote.locator('#playback-sheet-panel').boundingBox()).y);
      await touch('touchStart',px,py);
      for(const fraction of [.1,.4,.7,1]){await touch('touchMove',px,Math.min(py+down*fraction,556));await delay(30);}
      assert.equal(await remote.evaluate(()=>playbackSheetGesture.active),true,`${place}: pulled down, the sheet follows`);
      if(place==='the cover')await screen('song-swipe-closing');
      await touch('touchEnd');await idle();
      if(await remote.evaluate(()=>state.playbackSheetOpen))await closeByClick();else await sheet.waitFor({state:'hidden'});
    }
    assert.equal(commands.length,quiet,'no button on the way was pressed');assert.equal(await remote.evaluate(()=>String(getSelection())),'');
    // Once scrolled, the browser pans it and a pull only returns to the top.
    await openByClick();await idle();await body.evaluate(node=>{node.scrollTop=50;});
    await remote.waitForFunction(()=>document.querySelector('.playback-sheet-body').classList.contains('is-scrolled'));
    let [sx,sy]=await places['a delay step']();
    await touch('touchStart',sx,sy);for(const dy of [20,60,120,180]){await touch('touchMove',sx,sy+dy);await delay(30);}await touch('touchEnd');
    await remote.waitForFunction(()=>document.querySelector('.playback-sheet-body').scrollTop===0);await atRest();
    assert.equal(await open(),true,'a pull on scrolled content first returns to the top');
    // A field scrolls and never closes; a flick runs on.
    const offset=await remote.locator('#remote-av-offset-input').boundingBox();[sx,sy]=[offset.x+offset.width/2,offset.y+offset.height/2];
    await touch('touchStart',sx,sy);await touch('touchMove',sx,sy+40);await touch('touchMove',sx,sy+90);await touch('touchEnd');
    assert.equal(await open(),true,'a field does not close the sheet');await toTop();
    // With times of its own and the place in the moment of the release: neither depends on how soon a step is handled.
    await remote.evaluate(()=>addEventListener('touchend',()=>{window.sheetReleasedAt=document.querySelector('.playback-sheet-body').scrollTop;},{once:true,capture:true,passive:true}));
    await delay(150);const flicked=Date.now()-60;
    await touch('touchStart',sx,sy,flicked);for(const [step,dy] of [14,30,50].entries())await touch('touchMove',sx,sy-dy,flicked+16*(step+1));await touch('touchEnd',0,0,flicked+60);
    await remote.waitForFunction(()=>window.sheetReleasedAt!==undefined);const released=await remote.evaluate(()=>window.sheetReleasedAt);const rest=await atRest();assert.ok(rest>Math.max(released,50)+4,`a flick of 50 runs on (${released} to ${rest})`);
    assert.equal(await remote.evaluate(()=>document.activeElement?.id==='remote-av-offset-input'),false,'and the field is not entered');
    await closeByClick();
    await remote.setViewportSize({width:375,height:812});
    // Preserve the rendered input node across presentation only.
    await openByClick();
    const input=remote.locator('#remote-av-offset-input');
    const inputHandle=await input.elementHandle();
    await closeByClick();
    let box=await dock.boundingBox(),x=box.x+box.width/2,y=box.y+box.height/2;
    await touch('touchStart',x,y);
    for(const dy of [12,30,60,100,160,230]) {
      await touch('touchMove',x,y-dy);await delay(35);
      if(dy===12&&variant==='morph') {
        const initial=await remote.evaluate(()=>({body:parseFloat(getComputedStyle(document.querySelector('.playback-sheet-body')).opacity),handle:parseFloat(getComputedStyle(document.querySelector('#playback-sheet-collapse')).opacity)}));
        assert.equal(initial.body,0);assert.equal(initial.handle,0,'Drag bar stays hidden while dock content is shown');
      }
    }
    assert.equal(await remote.evaluate(()=>playbackSheetGesture.active),true);
    await screen('opening-half');
    assert.equal(await remote.evaluate(()=>document.querySelector('#playback-sheet').classList.contains('is-dragging')),true);
    const handleFade=await remote.evaluate(()=>({body:parseFloat(getComputedStyle(document.querySelector('.playback-sheet-body')).opacity),handle:parseFloat(getComputedStyle(document.querySelector('#playback-sheet-collapse')).opacity)}));
    assert.ok(Math.abs(handleFade.body-handleFade.handle)<.001,'Drag handle follows the content crossfade');
    const half=await sheet.locator('.playback-sheet-backdrop').evaluate(node=>parseFloat(getComputedStyle(node).opacity));
    assert.ok(half>0&&half<1,`Intermediate progress ${half}`);
    const first=geometry.at(-1);
    if(variant==='morph') {
      assert.ok(first.panel.width>box.width,'Surface expands horizontally');
      assert.ok(first.panel.height>box.height,'Surface expands vertically');
    }
    for(const dy of [300,380,450,520]) {await touch('touchMove',x,Math.max(15,y-dy));await delay(30);}
    await touch('touchEnd');await idle();await delay(50);
    assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),true);await screen('opened');
    assert.equal(await inputHandle.evaluate(node=>node===document.querySelector('#remote-av-offset-input')),true);
    // Long press on the header selects no text; a tap still closes it.
    box=await header.boundingBox();x=box.x+25;y=box.y+box.height/2;
    await touch('touchStart',x,y);await delay(750);await touch('touchEnd');
    assert.equal(await remote.evaluate(()=>String(getSelection())), '');
    // A short, slow down-drag rebounds. Scrollable content keeps its gesture.
    await touch('touchStart',x,y);
    for(const dy of [12,28,45]) {await touch('touchMove',x,y+dy);await delay(75);}
    await delay(130);await touch('touchEnd');await idle();
    assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),true);
    // Downwards motion follows the header until the same midpoint and closes.
    box=await header.boundingBox();x=box.x+25;y=box.y+box.height/2;
    await touch('touchStart',x,y);
    for(const dy of [15,50,100,160,230]) {await touch('touchMove',x,y+dy);await delay(40);}
    await screen('closing-half');
    for(const dy of [300,400,510,600]) {await touch('touchMove',x,Math.min(790,y+dy));await delay(30);}
    await touch('touchEnd');await idle();await sheet.waitFor({state:'hidden'});
    assert.equal(await remote.evaluate(()=>document.querySelector('.remote-shell').inert),false);
    // Cancellation rolls back to the original endpoint and leaves no capture/ghost.
    box=await dock.boundingBox();x=box.x+box.width/2;y=box.y+box.height/2;
    await touch('touchStart',x,y);await touch('touchMove',x,y-100);await touch('touchCancel');await idle();await sheet.waitFor({state:'hidden'});
    assert.equal(await remote.locator('.playback-sheet-dock-ghost').count(),0);
    // Short opening must close; horizontal dragging must retain document gestures.
    await touch('touchStart',x,y);await touch('touchMove',x,y-25);await delay(150);await touch('touchEnd');await idle();await sheet.waitFor({state:'hidden'});
    await touch('touchStart',x,y);await touch('touchMove',x+70,y-4);await touch('touchCancel');
    assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),false);
    // The speed of a flick is when the finger moved. The times are therefore
    // part of the gesture, as they are on a real screen, and do not depend on
    // how soon a loaded runner handles each move. A stamp is never later than
    // the clock. `handling` keeps the page busy with every move, as on a slow
    // phone. The log listens ahead of the sheet's document listeners.
    await remote.evaluate(()=>{window.sheetPointerLog=[];window.sheetPointerBusy=0;for(const type of ['pointermove','pointerup'])
      window.addEventListener(type,event=>{const until=performance.now()+(type==='pointermove'?window.sheetPointerBusy:0);while(performance.now()<until);
        window.sheetPointerLog.push({type,moved:event.timeStamp,handled:performance.now()});},{capture:true,passive:true});});
    const settled=()=>remote.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    const timedGesture=async(name,{startOpen,ends,handling=0,begin,steps})=>{
      if(await remote.evaluate(()=>state.playbackSheetOpen)!==startOpen) {
        await delay(750);await (startOpen?openByClick:closeByClick)(); // after the 700ms post-gesture click guard
      }
      await idle();await begin();await settled();
      await remote.evaluate(busy=>{window.sheetPointerLog.length=0;window.sheetPointerBusy=busy;},handling);
      const span=steps.at(-1)[0];await delay(150+span);const first=Date.now()-span;
      for(const [offset,type,dx,dy] of steps) await touch(type,dx,dy,first+offset);
      await idle();
      const log=await remote.evaluate(()=>{window.sheetPointerBusy=0;return window.sheetPointerLog;});
      const expected=steps.map(([offset])=>offset),moved=log.map(entry=>Math.round(entry.moved-log[0].moved));
      assert.equal(log.length,steps.length,`${name}: the page saw every step`);
      assert.ok(moved.every((at,index)=>Math.abs(at-expected[index])<=2),`${name}: the page saw when the finger moved ${JSON.stringify(moved)}`);
      if(handling) assert.ok(log[1].handled-log[0].handled>=handling,`${name}: the page handled the moves late`);
      assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),ends,name);
      if(!ends) await sheet.waitFor({state:'hidden'});
      return log;
    };
    const fromDock=async()=>{box=await dock.boundingBox();x=box.x+box.width/2;y=box.y+box.height/2;await touch('touchStart',x,y);await touch('touchMove',x,y-12);};
    const fromHeader=async()=>{box=await header.boundingBox();x=box.x+25;y=box.y+box.height/2;await touch('touchStart',x,y);await touch('touchMove',x,y+12);};
    const at=(offset,dy)=>[offset,'touchMove',0,dy];
    const flick=async(name,options,moves,release)=>{
      // The start position is known only after `begin` has read the layout.
      const steps=[...moves.map(([offset,dy])=>at(offset,dy)),[release,'touchEnd',0,0]];
      const begin=async()=>{await options.begin();for(const step of steps) if(step[1]==='touchMove') {step[2]=x;step[3]+=y;}};
      return timedGesture(name,{...options,begin,steps});
    };
    // Real quick flicks decide by recent velocity, before passing halfway,
    // also when the page needs 180ms for every move.
    for(const handling of [0,180]) {
      const slow=handling?' on a slow page':'';
      await flick('Upward flick expands'+slow,{startOpen:false,ends:true,handling,begin:fromDock},[[0,-24],[20,-150]],30);
      await flick('Downward flick closes'+slow,{startOpen:true,ends:false,handling,begin:fromHeader},[[0,24],[20,150]],30);
    }
    // A page that paints every 120ms gets two moves out of a flick: enough.
    await flick('Two moves far apart close',{startOpen:true,ends:false,begin:async()=>{
      box=await header.boundingBox();x=box.x+25;y=box.y+box.height/2;await touch('touchStart',x,y);
    }},[[0,12],[120,190]],125);
    // A slow drag stays slow when its moves are handled in one burst.
    const burst=await flick('Slow short drag rebounds',{startOpen:true,ends:true,begin:fromHeader},[[0,20],[200,32],[400,45]],420);
    assert.ok(burst.at(-1).handled-burst[0].handled<420,'The moves were handled faster than the finger made them');
    // Reverse direction shortly before release: use recent movement, not the
    // full gesture average or a previous animation's velocity.
    await flick('Reversed release closes',{startOpen:false,ends:false,begin:async()=>{
      box=await dock.boundingBox();x=box.x+box.width/2;y=box.y+box.height/2;
      await touch('touchStart',x,y);
      for(const dy of [12,120,300,400]) {await touch('touchMove',x,y-dy);await delay(35);}
    }},[[0,-380],[20,-260]],30);
    for(const [width,height] of [[320,640],[360,640],[360,1000],[812,375]]) {
      await remote.setViewportSize({width,height});await openByClick();
      await remote.waitForFunction(()=>!state.playbackMetadataLayoutFrame);
      const hit=await collapse.evaluate(node=>{
        const rect=node.getBoundingClientRect(),points=[rect.left+22,rect.right-22];
        return {width:rect.width,blankTargets:points.map(x=>node.contains(document.elementFromPoint(x,rect.top+22))),
          actions:[...document.querySelectorAll('.playback-sheet-status-actions button')].map(button=>{
            const b=button.getBoundingClientRect();return button.contains(document.elementFromPoint(b.left+b.width/2,b.top+b.height/2));
          })};
      });
      assert.equal(hit.width,132,'Transparent handle target expands equally on both sides');
      assert.ok(hit.actions.every(Boolean),'Rating and refresh retain their own targets');
      assert.ok(hit.blankTargets.some(Boolean),'At least one extended blank area is usable');
      await screen(`opened-${width}x${height}`);await closeByClick();
    }
    await remote.setViewportSize({width:375,height:812});await remote.emulateMedia({reducedMotion:'reduce'});
    await openByClick();box=await header.boundingBox();x=box.x+20;y=box.y+box.height/2;
    await touch('touchStart',x,y);await touch('touchMove',x,y+60);
    await remote.setViewportSize({width:360,height:800});await idle();
    assert.equal(await remote.evaluate(()=>state.playbackSheetOpen),true);await touch('touchCancel');await closeByClick();
    await cdp.detach();
    assert.deepEqual(commands,[],'Hints and gestures never invoke playback commands');
    // Receipt survives a document reload; landscape does not redisplay it.
    await historySettled(remote);
    await remote.reload();await dock.waitFor({state:'visible'});
    await remote.locator('#remote-identity-modal').waitFor({state:'hidden'});
    await openByClick();await delay(950);assert.equal(await menu.isVisible(),false);await closeByClick();
    // A real Restart traverses the existing native FIFO and decoder, then
    // renders one dedicated playback notice on the actual fullscreen surface.
    phase='confirmed-restart';
    await player.locator('#player-fullscreen-button').click();
    await player.waitForFunction(()=>document.fullscreenElement===elements.playerPanel);
    await remote.setViewportSize({width:812,height:375});await openByClick();
    await remote.locator('.playback-song-actions > .playback-restart-action').tap();
    await player.waitForFunction(()=>document.querySelector('#presentation-feedback [data-feedback-category="playback"].is-visible .presentation-feedback-label')?.textContent==='重唱');
    assert.equal(await player.locator('#presentation-feedback [data-feedback-category="playback"]').count(),1);
    assert.deepEqual(commands.slice(-2).map(command=>command.action),['seek-absolute','play']);
    assert.equal(commands.at(-2).target_seconds,0);
    assert.ok(await player.locator('#player-frame video').evaluate(video=>video.currentTime<3&&!video.paused));
    await player.screenshot({path:path.join(evidence,'fullscreen-restart-feedback.png')});
    await remote.screenshot({path:path.join(evidence,'remote-restart-completed.png')});await closeByClick();
    // Existing Next remains deliberate and usable during the passive preview.
    const nextPage=await hintContext.newPage(),explicitCommands=[];
    nextPage.on('pageerror',error=>errors.push(error.message));
    nextPage.on('request',request=>{
      const pathname=new URL(request.url()).pathname;
      if(['/api/player/control','/api/player/next'].includes(pathname))explicitCommands.push(pathname);
    });
    await nextPage.goto(host.base+'/remote');
    await nextPage.locator('#remote-identity-modal').waitFor({state:'hidden'});
    await nextPage.locator('#playback-dock').tap();
    await nextPage.waitForFunction(()=>document.querySelector('.playback-restart-popover').classList.contains('is-hint-open'));
    const original=await nextPage.evaluate(()=>({item:state.data.current_item.id,generation:state.data.playback_generation}));
    const nextResponse=nextPage.waitForResponse(response=>response.url()===host.base+'/api/player/next' && response.request().method()==='POST');
    phase='explicit-next';
    await nextPage.locator('[data-control-action="next-track"]').tap();
    const advanced=await nextResponse;
    assert.ok(advanced.ok(),`Next failed with HTTP ${advanced.status()}`);
    await nextPage.waitForFunction(old=>state.data.current_item?.id && state.data.current_item.id!==old.item && state.data.playback_generation>old.generation,original);
    assert.deepEqual(explicitCommands,['/api/player/next']);await hintContext.close();
    // The song changes, or the last one is removed, while the sheet is closing. The
    // sheet goes on to its end: it neither stays half open nor opens again. The Host
    // page is closed first, for it may still load the media of a song that goes.
    await Promise.all(failureDetails);await player.close();
    // After two more songs the Remote rates the first one by itself. The rating service is
    // out of reach here, and the refusal of the Host may arrive before this test ends.
    await remote.route('**/api/rating/submit',route=>route.fulfill({json:{ok:true,data:{success:true}}}));
    let previous=original.item;
    await remote.emulateMedia({reducedMotion:'no-preference'});
    for(const [name,change] of [
      ['next-while-closing',song=>host.api('/api/player/next',{playback_generation:song.generation})],
      ['removed-while-closing',song=>host.api('/api/playlist/remove',{item_id:song.item})],
    ]) {
      phase=name;
      await remote.waitForFunction(old=>state.data.current_item?.id&&state.data.current_item.id!==old,previous);
      await openByClick();
      const song=await remote.evaluate(()=>({item:state.data.current_item.id,generation:state.data.playback_generation}));
      previous=song.item;
      // Hold the page's own snapshot of the change until the closing motion runs.
      await remote.evaluate(item=>{window.duringMotion=new Promise(resolve=>{
        const apply=applyStateSnapshot,held=[];
        applyStateSnapshot=(...snapshot)=>{
          if(!held.length&&snapshot[0].current_item?.id===item)return apply(...snapshot);
          if(held.push(snapshot)>1)return false;
          document.querySelector('#playback-sheet-collapse').click();
          requestAnimationFrame(()=>requestAnimationFrame(()=>{
            applyStateSnapshot=apply;
            const moving=playbackSheetGesture.active;
            for(const each of held)apply(...each);
            render();
            resolve({moving,item:state.data.current_item?.id??null});
          }));
          return false;
        };
      });},song.item);
      await change(song);
      const seen=await remote.evaluate(()=>duringMotion);
      assert.equal(seen.moving,true,`${name}: the song changes during the motion`);
      assert.notEqual(seen.item,song.item,name);
      await idle();await delay(300);
      assert.deepEqual(await sheet.evaluate(node=>{
        const panel=node.querySelector('.playback-sheet-panel');
        return {open:state.playbackSheetOpen,hidden:node.classList.contains('hidden'),moving:/is-(gesturing|dragging|closing|open)/.test(node.className),
          transform:panel.style.transform,clip:panel.style.clipPath,page:document.querySelector('.remote-shell').inert};
      }),{open:false,hidden:true,moving:false,transform:'',clip:'',page:false},name);
    }
    assert.deepEqual(errors,[]);assert.deepEqual(external,[]);
    await Promise.all(failureDetails);
    // Next can retire an in-flight Host observation before it reaches Rust.
    const retired=f=>f.phase==='explicit-next' && f.path==='/api/player/status' && f.status===409
      && f.code==='stale_player' && f.item===original.item && f.generation===original.generation;
    assert.ok(httpFailures.every(f=>retired(f)||(f.path==='/api/remote/connection-diagnostic'&&f.status===403&&f.beforeIdentity)),JSON.stringify(httpFailures));
    assert.ok(warnings.every(w=>httpFailures.some(f=>w.url===host.base+f.path &&
      w.text==='Failed to load resource: the server responded with a status of '+(f.status===403?'403 (Forbidden)':'409 (Conflict)'))),JSON.stringify(warnings));
    writeFileSync(path.join(evidence,'result.json'),JSON.stringify({passed:true,variant,geometry,commands,explicitCommands,errors,external,warnings,httpFailures},null,2)+'\n','utf8');passed=true;
  } catch(error) {
    writeFileSync(path.join(evidence,'failure.json'),JSON.stringify({phase,error:String(error.stack),errors,external,commands,httpFailures,warnings,geometry},null,2)+'\n','utf8');
    for (const [i,page] of (browser?.contexts().flatMap(c=>c.pages())||[]).entries())try{await page.screenshot({path:path.join(evidence,`failure-${i}.png`)});}catch{}
    throw error;
  } finally {await browser?.close();await host?.close();if(passed)rmSync(home,{recursive:true,force:true});}
});
