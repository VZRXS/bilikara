// Shared Host UI on real Chromium/WebKit. Release status and the UIKit reply
// are fixtures; the native Rust policy and physical Safari handoff have their
// own gates. No GitHub traffic or installation is performed by this test.
import assert from 'node:assert/strict';
import {test,before} from 'node:test';
import {readFileSync,rmSync} from 'node:fs';
import path from 'node:path';
import {chromium,webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {ownedDirectory} from './libav_prerequisite_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost,isolatedEnvironment} from './native_host_support.mjs';

let alpha;
before(async()=>{if(process.platform==='linux')alpha=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY||await buildNativeAlpha();},{timeout:300000});
for(const engine of [chromium,webkit])test(`${engine.name()} iOS update opens the release page once without offering installation`,
 {skip:process.platform!=='linux',timeout:90000},async t=>{
  const directory=ownedDirectory('ios release update');t.after(()=>rmSync(directory,{recursive:true,force:true}));
  const host=await RunningHost.start(alpha,directory,[directory,path.join(root,'static')],isolatedEnvironment(directory),true);t.after(()=>host.close());
  const browser=await engine.launch();t.after(()=>browser.close());
  const context=await browser.newContext({viewport:{width:393,height:844},hasTouch:true});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(()=>{
    localStorage.setItem('bilikara.update.automatic','false');window.iosReleaseRequests=[];
    window.webkit={messageHandlers:{bilikaraPlatform:{postMessage(raw){const request=JSON.parse(raw);
      if(request.action==='wait-remote-mode-close'){queueMicrotask(()=>BilikaraIosPlatform._receive({...request,ok:true,data:{native_closed:true}}));return;}
      if(request.action==='sync-dock')queueMicrotask(()=>BilikaraIosPlatform._receive({...request,ok:false}));
      if(request.action==='native-media')queueMicrotask(()=>BilikaraIosPlatform._receive({...request,ok:true,data:{accepted:false,code:'native-unavailable',retirement_pending:false}}));
      if(request.action==='open-release-page')iosReleaseRequests.push(request);
    }}}};
  });
  const bridge=readFileSync(new URL('../static/ios-platform.js',import.meta.url),'utf8');
  await context.addInitScript(bridge.replace('"__BILIKARA_IOS_ORIGIN__"',JSON.stringify(host.base)));
  const installs=[];
  await context.route('**/*',async route=>{
    const url=new URL(route.request().url());if(url.origin!==host.base)return route.abort();
    if(url.pathname==='/api/app/update/install'){installs.push(url.pathname);return route.abort();}
    if(['/', '/index.html'].includes(url.pathname)){
      const response=await route.fetch();return route.fulfill({response,body:(await response.text()).replace('data-host-platform="android"','data-host-platform="ios"')});
    }
    return route.continue();
  });
  const page=await context.newPage(),errors=[];page.on('pageerror',error=>errors.push(error.message));
  await page.goto(host.base);await page.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse
    &&state.iosRemoteSuspended===false&&!state.hostPlaybackBootstrapRestartPending);
  await page.evaluate(()=>{
    state.eventSource?.close();pollHostState=async()=>{};fetchState=async()=>{};
    state.updateAutomaticEnabled=false;state.updateManualVisibleChannel='stable';state.updatePreviewEnabled=false;
    state.data.app_update={state:'available',supported:true,include_preview:false,updated_at:Date.now()/1000,
      current_version:'0.9.0',latest_version:'v0.9.1',update_action:'normal_upgrade',eligible_update:true,
      auto_update_supported:false,manual_download_only:true,release_url:'https://github.com/VZRXS/bilikara/releases/tag/v0.9.1'};
    window.releaseMediaNodes=[...document.querySelectorAll('video,audio')];renderUpdatePreviewControl();
  });
  await page.locator('[data-android-page="my"]').click();await page.locator('#android-open-settings').click();
  const button=page.locator('#update-check-button');await button.scrollIntoViewIfNeeded();
  for(const language of ['zh','en','ja']){
    await page.evaluate(language=>{setLanguage(language);renderUpdatePreviewControl();},language);
    assert.equal(await button.innerText(),await page.evaluate(()=>t('service.openReleasePage')));
    assert.equal(await page.locator('#app-update-status').innerText(),await page.evaluate(()=>t('service.iosUpdateManualHint')));
    assert.match(await page.locator('#update-version-badge').innerText(),/v0\.9\.1/);
  }
  await button.click();await page.waitForFunction(()=>iosReleaseRequests.length===1);
  assert.equal(await button.isDisabled(),true);assert.equal(await button.getAttribute('aria-busy'),'true');
  await page.evaluate(()=>document.getElementById('update-check-button').click());
  assert.equal(await page.evaluate(()=>iosReleaseRequests.length),1);
  assert.equal(await page.evaluate(()=>iosReleaseRequests[0].url),'https://github.com/VZRXS/bilikara/releases/tag/v0.9.1');
  await page.evaluate(()=>BilikaraIosPlatform._receive({...iosReleaseRequests[0],document_id:'b'.repeat(32),ok:true,data:{opened:true}}));
  assert.equal(await button.isDisabled(),true);
  await page.evaluate(()=>BilikaraIosPlatform._receive({...iosReleaseRequests[0],ok:true,data:{opened:true}}));
  await page.waitForFunction(()=>!document.getElementById('update-check-button').disabled);
  assert.equal(new URL(page.url()).origin,host.base);
  assert.equal(await page.evaluate(()=>releaseMediaNodes.every((node,index)=>node===document.querySelectorAll('video,audio')[index])),true);
  assert.deepEqual(installs,[]);assert.equal(await page.locator('#confirm-popover').isVisible(),false);assert.deepEqual(errors,[]);
 });
