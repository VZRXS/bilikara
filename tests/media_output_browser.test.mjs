import {openCastMenu} from './browser/host_tool_navigation.mjs';
// Browser plugin is unavailable. Use the repository's pinned Playwright engines.
// Native controller/renderer integration is separately required by test:cast-controller.
import assert from 'node:assert/strict';
import test,{before} from 'node:test';
import {mkdtempSync,mkdirSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {chromium,webkit} from 'playwright';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {HttpClient,RunningHost,isolatedEnvironment,removeAfterHosts} from './native_host_support.mjs';
import {outputTransportFixture} from './media_output_transport_support.mjs';
import {root,runNative} from './desktop_construction_support.mjs';

let alpha;
before(async()=>{alpha=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY||await buildNativeAlpha();},{timeout:300000});
async function checkOutputHelp(page,card) {
  const sharedHelpId={settings:'cast-info',room:'cast-dialog-info'}[await card.evaluate(n=>n.id==='cast-settings'?'settings':n.dataset.mediaOutput)];
  const button=sharedHelpId?page.locator(`[aria-describedby="${sharedHelpId}"]`):card.locator('.media-output-help:not(.media-output-mode-help)');
  const bubble=page.locator('#'+await button.getAttribute('aria-describedby'));
  assert.equal(await bubble.isVisible(),false,'long output guidance is collapsed');
  await button.click();await bubble.waitFor({state:'visible'});
  assert.ok((await bubble.textContent()).length>40);
  assert.equal(await bubble.evaluate(n=>{const r=n.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth+1&&r.top>=0&&r.bottom<=innerHeight+1;}),true,'shared help stays inside viewport');
  await page.keyboard.press('Escape');await bubble.waitFor({state:'hidden'});
  await button.evaluate(n=>n.blur());
  await button.focus();await bubble.waitFor({state:'visible'});
  await page.keyboard.press('Escape');await bubble.waitFor({state:'hidden'});
  await button.evaluate(n=>n.blur());
}
for(const [engine,android] of [[chromium,false],[webkit,false],[chromium,true],[webkit,true]]) {
  test(`${engine.name()} ${android?'Android phone':'desktop 700px'} shared output and media identity`,{timeout:120000},async t=>{
    const home=mkdtempSync(path.join(tmpdir(),'bilikara-output-ui-'));removeAfterHosts(t, home);
    const video=path.join(home,'video.mp4'),audio=path.join(home,'audio.m4a');
    for(const [file,args] of [[video,['-f','lavfi','-i','color=c=blue:s=320x180:r=15:d=120','-c:v','libx264','-preset','ultrafast','-g','15','-pix_fmt','yuv420p']],
      [audio,['-f','lavfi','-i','sine=frequency=440:sample_rate=48000:duration=120','-c:a','aac']]]) {
      const result=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-y',...args,file],process.env,30000);assert.equal(result.status,0,result.stderr);
    }
    const host=await RunningHost.start(alpha,home,[home,path.join(root,'static'),video,audio,'3'],isolatedEnvironment(home),true);t.after(()=>host.close());
    const browser=await engine.launch({headless:true,args:engine===chromium?['--autoplay-policy=no-user-gesture-required']:[]});t.after(()=>browser.close());
    const context=await browser.newContext({viewport:android?{width:393,height:852}:{width:1280,height:800},hasTouch:android});
    await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    await context.addInitScript(android=>{
      localStorage.setItem('bilikara.update.automatic','false');
      if(android)window.BilikaraHostWindow={postMessage(raw){if(['enter','exit'].includes(raw))return;const{id}=JSON.parse(raw);queueMicrotask(()=>this.onmessage({data:JSON.stringify({id,ok:true,data:{layout:'auto',orientation:'system'}})}));}};
    },android);
    const errors=[],commands=[];let release,gate=null,failOutput=false;
    await context.route('**/*',async route=>{
      const url=new URL(route.request().url());if(url.origin!==host.base)return route.abort();
      if(!android && ['/', '/index.html'].includes(url.pathname)) {
        const response=await route.fetch();
        return route.fulfill({response,body:(await response.text()).replace('data-host-platform="android"','data-host-platform="desktop"')});
      }
      if(/^\/api\/(catalog\/|d1\/)/.test(url.pathname))return route.fulfill({json:{ok:true,data:{items:[],categories:[],total:0}}});
      if(['/api/player/output','/api/player/control'].includes(url.pathname)) {
        if(failOutput&&url.pathname==='/api/player/output')return route.fulfill({json:{ok:false,error:'synthetic output failure',code:'purek_output_backend_unavailable'}});
        const body=route.request().postDataJSON();commands.push({path:url.pathname,body});if(gate)await gate;
        const data=await page.evaluate(({body,path})=>{
          const data=structuredClone(state.data);data.state_revision++;
          if(body.target)Object.assign(data.media_output,{target:body.target,requested_target:body.target,status:body.target==='purek'?'streaming':'stopped',desired_playing:true,busy:false});
          if(body.offset_mode)data.media_output.offset_mode=body.offset_mode;
          if(path==='/api/player/control'){
            if(body.action==='toggle-play')data.media_output.desired_playing=!data.media_output.desired_playing;
            if(body.action==='play')data.media_output.desired_playing=true;
            if(body.action==='seek-absolute')data.media_output.position=body.target_seconds;
            if(body.action==='seek-relative')data.media_output.position=Math.max(0,Math.min(120,data.media_output.position+body.delta_seconds));
            data.media_output.status=data.media_output.desired_playing?'streaming':'paused';
          }
          return data;
        },{body,path:url.pathname});
        return route.fulfill({json:{ok:true,data}});
      }
      return route.continue();
    });
    const page=await context.newPage();page.on('pageerror',e=>errors.push(e.message));
    const consoleIssues=[];page.on('console',message=>{if(['warning','error'].includes(message.type()))consoleIssues.push({type:message.type(),text:message.text()});});
    await page.goto(host.base);assert.match(await page.title(),/^bilikara(?: host)?$/);assert.equal(new URL(page.url()).origin,host.base);
    await page.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted);
    await page.evaluate(android=>{
      state.eventSource?.close();fetchState=async()=>{};
      const session=state.hostPlaybackSession;ensureAudioPitchSource(session.audio);
      window.outputIdentity={video:session.video,audio:session.audio,pitch:session.audio.bilikaraPitch,gain:session.audio.bilikaraVolumeGain,source:session.audio.bilikaraPitchSource,controls:elements.presentationHostControls,announcement:elements.presentationHostAnnouncement,progress:elements.presentationHostProgress};
      state.data.media_output={schema_version:1,target:'local',requested_target:'local',status:'authorized',authorized:true,available:true,can_manage:true,qualified:false,offset_mode:'splice',position:3,duration:120,busy:false,desired_playing:true,measured_adjust_latency_ms:null};
      render();
    },android);
    const goSettings=async()=>{await openCastMenu(page);await page.locator('#cast-settings').scrollIntoViewIfNeeded();};
    await goSettings();const settings=page.locator('#cast-settings');
    assert.equal(await settings.locator('.media-output-status').isVisible(),false,'ordinary local/authorized state does not add a redundant caption row');
    await page.evaluate(()=>{state.data.media_output.status='unverified';state.data.media_output.last_error='purek_protocol_info';render();});
    for(const [language,label] of [['zh','媒体能力待验证'],['en','Media support unverified'],['ja','メディア対応は未検証']]){
      await page.evaluate(language=>setLanguage(language),language);
      assert.equal(await settings.locator('.media-output-status').innerText(),label);
      assert.equal(await settings.locator('.media-output-toggle').isEnabled(),true,'unknown capability permits an explicit trial');
      assert.equal(await settings.locator('.media-output-error').isVisible(),false,'a query failure is not a playback interruption');
    }
    await page.evaluate(()=>{setLanguage('zh');state.data.media_output.status='authorized';state.data.media_output.last_error=null;render();});
    // IOS-R2-04b: actual navigation hides ancestors without requiring a snapshot.
    failOutput=true;
    await settings.locator('.media-output-targets').click();
    await page.waitForFunction(()=>document.querySelector('#cast-settings .media-output-status').textContent===t('mediaOutput.actionFailed'));
    const previousPosition=await page.evaluate(()=>{const position=state.data.media_output.position;state.data.state_revision++;state.data.media_output.position++;render();return position;});
    assert.equal(await settings.locator('.media-output-status').innerText(),await page.evaluate(()=>t('mediaOutput.actionFailed')));
    await page.evaluate(position=>{state.data.media_output.position=position;render();},previousPosition);
    await page.locator(android?'[data-android-page="playback"]':'#work-rail-request').click();
    await settings.waitFor({state:'hidden'});await goSettings();
    assert.equal(await settings.locator('.media-output-status').isVisible(),false,'re-entering clears temporary action failure');
    assert.equal(await page.locator('#cast-info .media-output-error').evaluate(n=>n.hidden),true);
    failOutput=false;
    const switchAtRight=n=>{n=n.querySelector('.cast-heading');const target=n.querySelector('.media-output-targets').getBoundingClientRect(),box=n.getBoundingClientRect(),s=getComputedStyle(n);return Math.abs(target.right-(box.right-parseFloat(s.borderRightWidth)-parseFloat(s.paddingRight)))<1;};
    assert.equal(await settings.evaluate(switchAtRight),true,'settings switch aligns with the right content edge');
    if(process.env.BILIKARA_OUTPUT_EVIDENCE){mkdirSync(process.env.BILIKARA_OUTPUT_EVIDENCE,{recursive:true});await page.screenshot({path:path.join(process.env.BILIKARA_OUTPUT_EVIDENCE,`${engine.name()}-${android?'android':'desktop'}-output-settings.png`),animations:'disabled'});}
    assert.doesNotMatch(await page.locator('#cast-settings').innerText(),/实验|xperimental|実験/,'casting carries no trial marker');
    await checkOutputHelp(page,settings);
    await page.evaluate(()=>{state.presentationSession.phase='active';});
    await settings.locator('.media-output-targets').click();
    await page.waitForFunction(()=>document.getElementById('app-toast').textContent===t('mediaOutput.closeDisplay'));
    assert.equal(commands.length,0,'blocked target changes stay local and show their actionable toast');
    assert.equal(await settings.locator('.media-output-toggle').isChecked(),false);
    await page.evaluate(()=>{state.presentationSession.phase='inactive';setAppMessage('');});
    gate=new Promise(resolve=>release=resolve);
    const toggle=settings.locator('.media-output-toggle');
    assert.equal(await toggle.getAttribute('role'),'switch');assert.equal(await toggle.isChecked(),false);
    await settings.locator('.media-output-targets').click();
    assert.equal(await toggle.isDisabled(),true);assert.equal(await toggle.getAttribute('aria-busy'),'true');
    // The switch is busy at once; its request reaches this process a moment later.
    for(let i=0;i<200&&!commands.length;i++)await page.waitForTimeout(10);
    await toggle.dispatchEvent('change');assert.equal(commands.length,1);
    release();gate=null;
    await page.waitForFunction(()=>state.data.media_output.target==='purek');
    assert.equal(commands[0].body.experimental,true);
    assert.equal(await toggle.isChecked(),true);
    const switchGeometry=n=>{const s=getComputedStyle(n);return Object.fromEntries(['width','height','borderRadius'].map(k=>[k,s[k]]));};
    assert.deepEqual(await settings.locator('.cache-preview-switch').evaluate(switchGeometry),await page.locator('label[for="update-automatic-checkbox"] .cache-preview-switch').evaluate(switchGeometry),'DLNA uses the existing settings switch geometry');
    assert.ok(await settings.locator('.media-output-targets').evaluate(n=>n.getBoundingClientRect().height>=44));
    const runtimeSelectStyle=n=>{const s=getComputedStyle(n);return [s.height,s.minHeight,s.borderRadius,s.fontSize,s.fontWeight,s.appearance];};
    assert.deepEqual(await settings.locator('select').evaluate(runtimeSelectStyle),await page.locator('#cache-quality-select').evaluate(runtimeSelectStyle),'inline output choice shares the runtime select definition');
    assert.deepEqual(await settings.locator('select').evaluate(runtimeSelectStyle),android?['44px','44px','999px','12px','700','none']:['34px','34px','999px','12px','700','none']);
    assert.equal(await settings.locator('.runtime-settings-select-shell').evaluate(n=>{const s=getComputedStyle(n),a=n.getBoundingClientRect(),b=n.firstElementChild.getBoundingClientRect();return s.overflow+' '+s.borderRadius+' '+a.height+' '+(Math.abs(a.width-b.width)<1);}),(android?'visible':'hidden')+' 999px 34 true','the visible pill is 34px high; a phone keeps the native select around it as the touch target');
    assert.equal(await settings.locator('.media-output-mode').evaluate(n=>{const a=n.firstElementChild.getBoundingClientRect(),b=n.lastElementChild.getBoundingClientRect();return Math.abs((a.top+a.bottom-b.top-b.bottom)/2)<1;}),true,'delay mode label and select share one row');
    await page.locator(android?'[data-android-page="playback"]':'#work-rail-playback').count().then(async count=>{if(count)await page.locator(android?'[data-android-page="playback"]':'#work-rail-playback').click();});
    await page.locator('#presentation-host-announcement').waitFor({state:'visible'});
    assert.equal(await page.evaluate(()=>window.outputIdentity.controls===elements.presentationHostControls&&window.outputIdentity.announcement===elements.presentationHostAnnouncement&&window.outputIdentity.progress===elements.presentationHostProgress),true,'DLNA reuses the original dual-screen console nodes');
    assert.equal(await page.evaluate(()=>{const{video,audio,pitch,gain}=window.outputIdentity;return video===state.hostPlaybackSession.video&&audio===state.hostPlaybackSession.audio&&audio.bilikaraPitch===pitch&&audio.bilikaraVolumeGain===gain&&gain&&audio.bilikaraPitchSource===window.outputIdentity.source&&video.paused&&audio.paused;}),true);
    const stage=page.locator('#presentation-host-controls');
    // The player page has no switch; one line appears only while output needs attention.
    const notice=page.locator('[data-media-output-notice]');
    assert.equal(await notice.isVisible(),false);
    await page.evaluate(()=>{state.data.media_output.file_regenerating=true;render();});
    assert.equal(await notice.innerText(),await page.evaluate(()=>t('mediaOutput.fileRegenerating')));
    const spansHeading=n=>{
      const row=n.getBoundingClientRect(),heading=n.closest('.panel-head').getBoundingClientRect();
      return Math.abs(row.left-heading.left)<1 && Math.abs(row.right-heading.right)<1;
    };
    assert.equal(await notice.evaluate(spansHeading),true,'the notice spans both Host heading columns');
    const color=(node,value)=>node.evaluate((n,value)=>{n.style.color=value;const color=getComputedStyle(n).color;n.style.color='';return color;},value);
    assert.equal(await color(notice,''),await color(notice,'var(--accent-text)'));
    await page.evaluate(()=>{window.regenerating=state.data.media_output;state.data.media_output={...regenerating,status:'error',last_error:'cast_failed'};render();});
    assert.equal(await color(notice,''),await color(notice,'var(--danger-text)'),'a failure uses the error color');
    await page.evaluate(()=>{state.data.media_output=regenerating;render();});
    const pause=stage.locator('#presentation-host-play'),beforePause=commands.length;
    gate=new Promise(resolve=>release=resolve);
    await pause.click();assert.equal(await pause.isDisabled(),true);assert.equal(await pause.getAttribute('aria-busy'),'true');
    await pause.dispatchEvent('click');assert.equal(commands.length,beforePause+1);
    release();gate=null;
    await page.waitForFunction(()=>!state.data.media_output.desired_playing);
    assert.equal(commands.at(-1).body.action,'toggle-play');
    await stage.locator('#presentation-host-forward').click();await page.waitForFunction(()=>state.data.media_output.position===18);
    assert.equal(commands.at(-1).body.action,'seek-relative');
    await stage.locator('#presentation-host-progress').fill('45');await stage.locator('#presentation-host-progress').dispatchEvent('change');
    await page.waitForFunction(()=>state.data.media_output.position===45);
    assert.equal(commands.at(-1).body.action,'seek-absolute');
    await stage.locator('.playback-restart-action:visible').click();
    await page.waitForFunction(()=>state.data.media_output.position===0&&state.data.media_output.desired_playing&&!state.presentationHostControlBusy);
    assert.deepEqual(commands.slice(-2).map(c=>c.body.action),['seek-absolute','play']);
    // In-flight old media events cannot resume the retained local pair.
    await page.evaluate(()=>{state.hostPlaybackSession.video.dispatchEvent(new Event('playing'));state.hostPlaybackSession.audio.dispatchEvent(new Event('playing'));});
    assert.equal(await page.evaluate(()=>state.hostPlaybackSession.video.paused&&state.hostPlaybackSession.audio.paused),true);
    for(const language of ['zh','en','ja']) {
      await page.evaluate(language=>setLanguage(language),language);
      assert.match(await stage.locator('#presentation-host-progress').getAttribute('aria-label'),/估计|estimate|推定/);
      for(const theme of ['light','dark','blue']) {
        await page.evaluate(theme=>applyTheme(theme),theme);
        if(!android)await page.setViewportSize({width:700,height:700});
        assert.equal(await notice.evaluate(spansHeading),true,'the notice keeps both heading edges in a narrow window');
        assert.equal(await stage.evaluate(n=>n.scrollWidth<=n.clientWidth+1),true);
        for(const button of await stage.locator('button:visible').all())assert.ok(await button.evaluate(n=>n.getBoundingClientRect().height>=44));
      }
    }
    assert.equal(await stage.evaluate(n=>{
      n.scrollTop=0;const box=n.getBoundingClientRect();
      return [...n.querySelectorAll('button:not([role=menuitem]),input[type="range"]')].filter(c=>c.getClientRects().length).every(c=>{const r=c.getBoundingClientRect();return r.top>=box.top&&r.bottom<=box.bottom+1&&r.left>=box.left&&r.right<=box.right+1;});
    }),true,'shared dual-screen transport targets fit the console');
    const evidence=process.env.BILIKARA_OUTPUT_EVIDENCE;
    if(evidence){mkdirSync(evidence,{recursive:true});await page.screenshot({path:path.join(evidence,`${engine.name()}-${android?'android':'desktop'}-network.png`),animations:'disabled'});}
    await page.evaluate(()=>{state.data.media_output.file_regenerating=false;render();});assert.equal(await notice.isVisible(),false);
    await goSettings();await settings.locator('.media-output-toggle').focus();await page.keyboard.press('Space');await page.waitForFunction(()=>state.data.media_output.target==='local');
    assert.equal(await stage.isVisible(),false);assert.equal(await notice.isVisible(),false);
    assert.equal(await page.locator('#presentation-host-announcement').isVisible(),false);
    assert.equal(await page.evaluate(()=>window.outputIdentity.video===state.hostPlaybackSession.video&&window.outputIdentity.audio===state.hostPlaybackSession.audio&&window.outputIdentity.gain===state.hostPlaybackSession.audio.bilikaraVolumeGain),true,'return to local preserves media and DSP graph');
    if(!android) {
      await host.api('/api/session-users/add',{name:'Output visitor'});
      const remoteContext=await browser.newContext({viewport:{width:320,height:780},hasTouch:true});
      const remoteClient=new HttpClient(host.base);await remoteClient.request('/remote');
      await remoteContext.addCookies([...remoteClient.cookies].map(([name,value])=>({name,value,url:host.base})));
      const remoteCalls=[];
      await remoteContext.route('**/*',async route=>{
        const url=new URL(route.request().url());if(url.origin!==host.base)return route.abort();
        if(url.pathname==='/api/player/output') {
          const body=route.request().postDataJSON();remoteCalls.push(body);
          const data=await remote.evaluate(mode=>{const data=structuredClone(state.data);data.state_revision++;data.media_output.offset_mode=mode;return data;},body.offset_mode);
          return route.fulfill({json:{ok:true,data}});
        }
        return route.continue();
      });
      const remote=await remoteContext.newPage();remote.on('pageerror',e=>errors.push(e.message));
      await remote.goto(host.base+'/remote');await remote.waitForFunction(()=>document.title.includes('bilikara'));assert.match(await remote.title(),/bilikara/);
      await remote.waitForFunction(()=>typeof state!=='undefined'&&state.data&&!state.remoteIdentityChecking&&state.eventSource);
      await remote.evaluate(async()=>{
        applyRemoteIdentity(await apiPost('/api/remote-identity/register',{name:'Output visitor',claim:true}));
        // The rest of the test supplies snapshots. Clear pending reconnects as well as the stream.
        closeEventStream();clearStateFallbackTimer();fetchState=async()=>{};
      });
      await remote.waitForFunction(()=>!state.stateFallbackFetchInFlight);
      await remote.locator('#remote-identity-modal').waitFor({state:'hidden'});
      const projected=JSON.parse(JSON.stringify(outputTransportFixture().localState(await host.api('/api/internet-remote/state'))));
      for(const source of ['local','public']) {
        const accepted=await remote.evaluate(({source,projected})=>{
          const next=structuredClone(source==='public'?projected:state.data);
          next.state_revision=Math.max(currentStateRevision(),currentStateRevision(next))+1;
          next.media_output={...next.media_output,schema_version:1,target:'purek',status:'streaming',pipeline_level:'L1',can_manage:false,authorized:true,qualified:false,offset_mode:'splice',desired_playing:true,position:4,duration:120,busy:false,measured_adjust_latency_ms:450};
          next.player_status={item_id:next.current_item.id,playback_generation:next.playback_generation,is_paused:false,current_time:4,duration:120};
          const accepted=applyStateSnapshot(next);
          render();
          return accepted;
        },{source,projected});
        assert.equal(accepted,true,`${source} snapshot is accepted`);
        assert.equal(await remote.locator('#remote-ear-monitor').getAttribute('hidden')!==null,source==='public',`${source} snapshot applies ear-monitor visibility before any command response`);
        // Casting settings belong to the menu's casting group and take no drawer space.
        const openCasting=()=>remote.evaluate(()=>{setRemoteMenuOpen(true);const toggle=document.getElementById('ktv-menu-toggle');if(toggle.getAttribute('aria-expanded')!=='true')toggle.click();});
        await openCasting();
        const card=remote.locator('[data-media-output="remote"]');await card.scrollIntoViewIfNeeded();
        assert.equal(await card.evaluate(n=>n.parentElement.id),'ktv-menu-content','output is one section of the menu casting group');
        assert.equal(await card.evaluate(n=>{const s=getComputedStyle(n);return s.borderRadius==='0px'&&s.backgroundColor==='rgba(0, 0, 0, 0)'&&s.borderTopWidth==='1px';}),true,'output has a section rule and no separate card surface');
        assert.equal(await card.locator('.media-output-targets').isVisible(),false,'Remote never offers room target management');
        await checkOutputHelp(remote,card);
        await card.locator('select').selectOption('gradual');await remote.waitForFunction(()=>state.data.media_output.offset_mode==='gradual');
        assert.deepEqual(remoteCalls.at(-1),{offset_mode:'gradual'});
        const headingStyle=n=>{const s=getComputedStyle(n);return Object.fromEntries(['fontSize','fontWeight','lineHeight','letterSpacing','color','textTransform'].map(k=>[k,s[k]]));};
        const useTheme=theme=>remote.evaluate(async theme=>{applyTheme(theme);await new Promise(requestAnimationFrame);
          await Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished));},theme);
        const outputHeadings={};
        for(const language of ['zh','en','ja']) {
          await remote.evaluate(language=>setLanguage(language),language);
          assert.equal(await card.evaluate(n=>n.scrollWidth<=n.clientWidth+1),true);
          assert.equal(await remote.locator('[data-media-output-latency]').evaluate(n=>n.closest('.remote-setting-header')!=null),true,'measured latency stays beside the delay heading');
          for(const theme of ['light','dark','blue']) {
            await useTheme(theme);
            outputHeadings[language+theme]=await card.locator('.media-output-heading').evaluate(headingStyle);
            assert.doesNotMatch(await card.innerText(),/实验|xperimental|実験/);
            assert.equal(await card.locator('.media-output-status').textContent(),await remote.evaluate(()=>t('mediaOutput.status.streaming')));
            assert.doesNotMatch(await card.locator('.media-output-status').textContent(),/[()（）]/);
            assert.deepEqual(await card.locator('select').evaluate(n=>{const s=getComputedStyle(n);return [s.height,s.borderRadius,s.fontSize,s.fontWeight,s.appearance];}),['44px','999px','12px','700','none']);
            assert.equal(await card.locator('.runtime-settings-select-shell').evaluate(n=>{const s=getComputedStyle(n),a=n.getBoundingClientRect(),b=n.firstElementChild.getBoundingClientRect();return s.overflow+' '+s.borderRadius+' '+a.height+' '+(Math.abs(a.width-b.width)<1);}),'visible 999px 34 true','Remote keeps the 44px native select around the same 34px pill');
            assert.equal(await card.evaluate(n=>n.scrollWidth<=n.clientWidth+1),true);
          }
        }
        if(evidence)await remote.screenshot({path:path.join(evidence,`${engine.name()}-remote-${source}.png`),animations:'disabled'});
        await remote.evaluate(()=>setRemoteMenuOpen(false));
        await remote.evaluate(()=>{if(!openPlaybackSheet())throw Error('Playback sheet unavailable: '+JSON.stringify({modal:anotherRemoteModalIsOpen(),item:!!state.data.current_item}));});
        await remote.locator('.playback-sheet-body:not([inert])').waitFor({state:'visible'});
        // Compare rendered labels only: WebKit can report an outdated style for one inside the closed drawer.
        for(const language of ['zh','en','ja'])for(const theme of ['light','dark','blue']) {
          await remote.evaluate(language=>setLanguage(language),language);await useTheme(theme);
          assert.deepEqual(outputHeadings[language+theme],await remote.locator('#remote-av-sync-panel .panel-tag').evaluate(headingStyle),'output heading reuses the existing settings label');
        }
        const notice=remote.locator('#playback-sheet-output-notice');
        assert.equal(await notice.isVisible(),false,'ordinary casting adds nothing to the drawer');
        assert.equal(await remote.locator('#playback-sheet [data-media-output="remote"]').count(),0);
        assert.equal(await remote.locator('#remote-av-sync-panel').evaluate(n=>getComputedStyle(n).borderTopWidth),'0px','AV delay stays the first drawer section while casting');
        for(const [patch,key] of [[{file_regenerating:true},'mediaOutput.fileRegenerating'],[{room_handoff:{state:'yielded',can_yield:false,can_resume:false,error_code:null}},'cast.handoff.state.yielded'],[{status:'error',last_error:'cast_failed'},'mediaOutput.status.error'],[{status:'unsupported'},'mediaOutput.status.unsupported']]) {
          const message=await remote.evaluate(({patch,key})=>{window.ordinaryOutput=state.data.media_output;state.data.media_output={...ordinaryOutput,...patch};render();return t(key);},{patch,key});
          assert.equal(await notice.textContent(),message,'the drawer explains held, pending or failed output in one line');
          assert.equal(await notice.isVisible(),true);
          assert.equal(await notice.evaluate(n=>getComputedStyle(n).color===getComputedStyle(document.documentElement.appendChild(Object.assign(document.createElement('i'),{id:'danger-probe',style:'color:var(--danger-text)'}))).color),Boolean(patch.status),'only a failure uses the error color');
          await remote.evaluate(()=>{document.getElementById('danger-probe').remove();state.data.media_output=ordinaryOutput;render();});
          assert.equal(await notice.isVisible(),false);
        }
        await remote.setViewportSize({width:812,height:375});
        await remote.waitForFunction(()=>!state.playbackMetadataLayoutFrame&&getComputedStyle(document.querySelector('.playback-sheet-body')).gridTemplateColumns.split(' ').length===2);
        assert.equal(await remote.locator('.playback-sheet-secondary').evaluate(n=>n.scrollWidth<=n.clientWidth+1),true,'settings fit the independent landscape scroll owner');
        if(evidence)await remote.screenshot({path:path.join(evidence,`${engine.name()}-remote-${source}-landscape.png`),animations:'disabled'});
        await remote.setViewportSize({width:320,height:780});
        await remote.evaluate(()=>{state.data.media_output.target='local';render();});
        assert.equal(await card.isVisible(),false);
        // AGENTS §5.7: rules separate visible sections only. With output hidden, AV sync stays first and rule-free.
        // D2 keeps ordinary settings in order and moves the LAN ear-monitor section to the end, with its own rule.
        const dividers=()=>remote.evaluate(()=>{
          const visible=[...document.querySelectorAll('.playback-sheet-secondary .remote-setting-panel')].filter(n=>!n.hidden&&!n.classList.contains('hidden')&&n.getClientRects().length);
          return {ear:visible.some(n=>n.id==='remote-ear-monitor'),first:visible[0]?.id,firstRule:visible[0]&&getComputedStyle(visible[0]).borderTopWidth,
            order:visible.map(n=>n.id),
            ordinaryRules:['remote-volume-panel','remote-key-shift-panel'].map(id=>getComputedStyle(document.getElementById(id)).borderTopWidth),
            earRule:getComputedStyle(document.getElementById('remote-ear-monitor')).borderTopWidth,
            avSync:getComputedStyle(document.getElementById('remote-av-sync-panel')).borderTopWidth};
        });
        let rules=await dividers();
        // The LAN snapshot publishes the ear-monitor capability (Q5 on by default); the public projection never does.
        assert.equal(rules.ear,source==='local','ear-monitor section visibility follows the snapshot: '+JSON.stringify(rules));
        assert.equal(rules.firstRule,'0px','no divider before the first visible section: '+JSON.stringify(rules));
        const ordinaryOrder=['remote-av-sync-panel','remote-volume-panel','remote-key-shift-panel'];
        assert.deepEqual(rules.order,[...ordinaryOrder,...(source==='local'?['remote-ear-monitor']:[])],'ordinary settings retain their order and ear monitor is last: '+JSON.stringify(rules));
        assert.equal(rules.avSync,'0px','hidden output leaves AV sync first without a divider: '+JSON.stringify(rules));
        assert.deepEqual(rules.ordinaryRules,['1px','1px'],'volume and key shift retain their section dividers: '+JSON.stringify(rules));
        if(rules.ear)assert.equal(rules.earRule,'1px','the final visible ear-monitor section has its divider: '+JSON.stringify(rules));
        if(source==='local'){
          // Host Q5 off withdraws the capability: the final ear-monitor section hides; ordinary settings stay in place.
          await remote.evaluate(()=>{const next=structuredClone(state.data);next.state_revision++;next.revision=(next.revision||0)+1;
            next.capabilities={...next.capabilities,ear_monitor:false};applyStateSnapshot(next);render();});
          rules=await dividers();
          assert.deepEqual([rules.ear,rules.first,rules.firstRule,rules.avSync],[false,'remote-av-sync-panel','0px','0px'],'ear monitor off leaves no divider: '+JSON.stringify(rules));
          assert.deepEqual(rules.order,ordinaryOrder,'withdrawing ear-monitor capability preserves ordinary settings order');
          assert.deepEqual(rules.ordinaryRules,['1px','1px'],'withdrawing ear-monitor capability preserves the remaining dividers');
          await remote.evaluate(()=>{const next=structuredClone(state.data);next.state_revision++;
            next.capabilities={...next.capabilities,ear_monitor:true};applyStateSnapshot(next);render();});
          assert.equal((await dividers()).ear,true,'restoring the LAN capability shows the ear-monitor section again');
        }
        await remote.waitForFunction(()=>!state.playbackMetadataLayoutFrame&&!playbackSheetGesture?.active&&JSON.parse(state.playbackMetadataLayoutSignature||'{}').viewportHeight===780);
        await remote.locator('#playback-sheet-collapse').click();
        await remote.locator('#playback-sheet').waitFor({state:"hidden"});
      }
      await remoteContext.close();
    }
    if(evidence)writeFileSync(path.join(evidence,`${engine.name()}-${android?'android':'desktop'}-console.json`),JSON.stringify({errors,consoleIssues},null,2));
    assert.deepEqual(errors,[]);
    assert.deepEqual(consoleIssues,[]);
  });
}
