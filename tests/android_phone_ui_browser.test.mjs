import {openHostSettingControl} from './browser/host_tool_navigation.mjs';
import {settledRequests} from './browser/page_requests.mjs';
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {createServer as createHttpsServer} from 'node:https';
import {createServer as createHttpServer} from 'node:http';
import path from 'node:path';
import {chromium, webkit} from 'playwright';
import {createRequire} from 'node:module';
import {root} from './desktop_construction_support.mjs';
import {ownedDirectory} from './libav_prerequisite_support.mjs';
import {buildNativeAlpha,buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';
import {atRest} from './browser/input.mjs';

let alpha,desktopHost;
const nativePhoneAvailable = process.platform === 'linux' || Boolean(process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY);
before(async () => { if (nativePhoneAvailable) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout:300000});
async function open(t, engine, {sessionUser = true,platform = 'android',platformBridge = false,previousSession,pausedItem = '',
  liveFixture = false,restartFixture = false,resumeTime,resumeVariant,startupReplies,slowMediaMs = 0,mediaGate = null,deferPublish = false,viewport = {width:393,height:736}} = {}) {
  const home = ownedDirectory('Android phone UI');
  const desktop=platform==='desktop';
  if(desktop)desktopHost ||= process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
  const media = path.join(home,'offline-fixture');
  const decodable = liveFixture || restartFixture;
  if (previousSession && !decodable) writeFileSync(media,'fixture');
  // An offline restarted fixture has no cached media. liveFixture publishes a
  // decodable program once. restartFixture runs Host A, stops it and reopens
  // the same checkpoint as Host B, whose items receive new incarnations; B then
  // republishes the same offline media so its restarted program is mountable.
  const liveMedia = [path.join(root,'tests/fixtures/bbdown/video-reordered-start.mp4'),path.join(root,'tests/fixtures/bbdown/audio.m4a')];
  let processA = null;
  if (previousSession && !decodable) {
    const first = await RunningHost.start(alpha,home,[home,path.join(root,'static'),media,media],isolatedEnvironment(home),true);
    await first.close();
  }
  if (restartFixture) {
    const first = await RunningHost.start(alpha,home,[home,path.join(root,'static'),...liveMedia],isolatedEnvironment(home),true);
    processA = await first.api('/api/state');
    await first.close();
  }
  const host = await RunningHost.start(desktop?desktopHost:alpha, home,
    desktop?['--headless','--port','0','--data-dir',path.join(home,'data'),'--static-dir',path.join(root,'static')]
      :[home,path.join(root,'static'),...(decodable?liveMedia:[])],
    restartFixture?{...isolatedEnvironment(home),BILIKARA_NATIVE_FIXTURE_REPUBLISH:deferPublish?'deferred':'1'}:isolatedEnvironment(home), !desktop).catch(error => {
      rmSync(home, {recursive:true,force:true,maxRetries:5});
      throw error;
    });
  t.after(async () => {
    try { await host.close(); }
    finally { rmSync(home, {recursive:true,force:true,maxRetries:5}); }
  });
  if (sessionUser) await host.api('/api/session-users/add', {name:'Fixture singer'});
  // Read before the page can continue the session and restart its program.
  const beforePage = await host.api('/api/state');
  let resume = null;
  if (pausedItem && resumeTime !== undefined) {
    // The position is confirmed by the Host that handed off: process A when
    // it was restarted, otherwise this same process.
    const saved = processA || beforePage;
    resume = {itemId:pausedItem, variantId:resumeVariant || saved.playback_program?.selected_audio_variant_id || 'p1_original',
      currentTime:resumeTime};
  }
  const browser = await engine.launch({headless:true}); t.after(() => browser.close());
  const context = await browser.newContext({viewport,hasTouch:!desktop});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(() => {
    localStorage.setItem('bilikara.update.automatic','false');
  });
  if(!desktop)await context.addInitScript(() => {
    window.BilikaraHostWindow = {postMessage(raw) {
      if (['enter','exit'].includes(raw)) return;
      const {id}=JSON.parse(raw);
      queueMicrotask(()=>this.onmessage({data:JSON.stringify({id,ok:true,data:{layout:'auto',orientation:'system'}})}));
    }};
  });
  if (platformBridge) await context.addInitScript(({previousSession,pausedItem,resume,startupReplies}) => {
    window.modeActions = [];
    // Scripted shell replies: 'fail' rejects one startup read; 'return'
    // supplies the active return; any object is sent as the reply data.
    const replies = startupReplies ? [...startupReplies] : null;
    const returnReply = () => ({returnId:'fixture-return', rescan:previousSession==='rescan', pausedItem, resume});
    window.BilikaraHostPlatform = {postMessage(raw) {
      const {id,action,target,pausedItem:handoffItem} = JSON.parse(raw);
      if (action === 'enter-remote-mode') window.modeActions.push([action,target,handoffItem]);
      if (action === 'enter-remote-mode') window.modeResumes = [...(window.modeResumes || []), JSON.parse(raw).resume ?? null];
      if (action === 'remote-mode-startup' && replies) {
        const reply = replies.length > 1 ? replies.shift() : replies[0];
        window.modeActions.push([action, reply === 'fail' ? 'fail' : 'ok']);
        const message = reply === 'fail' ? {id,ok:false,error:'shell unavailable'}
          : {id,ok:true,data:reply === 'return' ? returnReply() : reply};
        queueMicrotask(() => this.onmessage({data:JSON.stringify(message)}));
        return;
      }
      const data = action === 'validate-remote-target' ? {valid:true} :
        action === 'remote-mode-startup' && ['return','rescan'].includes(previousSession) ? returnReply() : {};
      if (action === 'complete-remote-return') window.modeActions.push([action,JSON.parse(raw).returnId]);
      queueMicrotask(() => this.onmessage({data:JSON.stringify({id,ok:true,data})}));
    }};
  },{previousSession,pausedItem,resume,startupReplies});
  await context.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    // Catalog interaction is local: never forward a browse to the deployed service.
    if (/^\/api\/(d1\/|catalog\/)/.test(url.pathname)) return route.fulfill({json:{ok:true,data:{
      kind:url.searchParams.get('kind'),letter:url.searchParams.get('letter'),tags:[],items:[],categories:[],total:0,
    }}});
    return route.continue();
  });
  const page = await context.newPage(), errors=[];
  const choices=[];
  if (previousSession) await page.route('**/api/session/startup-choice', async route => {
    choices.push({
      choice:route.request().postDataJSON().choice,
      banner:await page.locator('#native-session-choice').isVisible(),
      scanner:await page.locator('#android-remote-dialog').isVisible(),
    });
    if (previousSession==='rescan' && choices.length===1) {
      await route.fulfill({status:503,json:{ok:false,error:'temporarily unavailable'}});
    } else await route.continue();
  });
  const quiet = settledRequests(page);
  page.on('pageerror', error => errors.push(error.message));
  if (slowMediaMs || mediaGate) await page.route('**/media/artifacts/**', async route => {
    await (mediaGate || new Promise(resolve => setTimeout(resolve, slowMediaMs)));
    await route.continue();
  });
  await page.goto(host.base);
  // Mobile Hosts expose BilikaraHostLayout. The desktop Host deliberately stops
  // host-layout.js after marking its fixed landscape workspace, so wait for that.
  await page.waitForFunction(desktop=>typeof state!=='undefined'&&state.hasValidStateResponse&&(desktop
    ?document.documentElement.dataset.hostPlatform==='desktop'&&document.documentElement.dataset.hostLayout==='landscape'
    :Boolean(window.BilikaraHostLayout)),desktop);
  await page.evaluate(()=>{setLanguage('zh');window.phoneMedia=[...document.querySelectorAll('video,audio')];});
  t.after(()=>assert.deepEqual(errors,[]));
  return {page,host,choices,processA,beforePage,quiet};
}
// Overlays enter with a short scale/opacity animation, and boundingBox()
// includes transforms. Measure only after the entry animations of the overlay
// and its descendants have finished; fast machines otherwise read mid-transition.
const settledAnimations = locator => locator.evaluate(node => Promise.allSettled(
  [node, ...node.querySelectorAll('*')].flatMap(element => element.getAnimations()).map(animation => animation.finished)));
const settle = page => page.evaluate(()=>Promise.allSettled([...document.querySelectorAll('#android-my-page,#host-workspace-region')]
  .flatMap(n=>n.getAnimations().map(a=>a.finished))));
const go = async (page,name) => {await page.locator(`[data-android-page="${name}"]`).click();await settle(page);};

test('phone Host karaoke stats opens from the resident history heading at 360px', {skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{viewport:{width:360,height:760}});
  await go(page,'queue');
  await page.locator('[data-android-workspace="history"]').click();
  const entry=page.locator('#history-stats-button');
  for (const language of ['zh','en','ja']) {
    await page.evaluate(language=>setLanguage(language),language);
    const button=await entry.boundingBox(), exportButton=await page.locator('#history-export-button').boundingBox();
    assert.ok(button && exportButton && button.x>=0 && exportButton.x+exportButton.width<=361 && button.x+button.width<=exportButton.x+1);
  }
  await page.route('**/api/stats/summary?*',route=>route.fulfill({json:{ok:true,data:{
    scope:'device',range:'all',totals:{plays:0},top_songs:[],top_tags:[],karaoke_king:[],night_owl:null,
  }}}));
  await entry.click();
  const panel=page.locator('#play-stats');
  await panel.locator('[data-card=empty]').waitFor();
  assert.equal(await panel.evaluate(el=>el.matches(':modal')),true);
  assert.equal(await panel.locator('.deck-nav, .deck-hint, .progress:not([hidden])').count(),0);
  assert.equal(await panel.locator('.sr-only[aria-live=polite]').textContent(),'1 / 1');
  await page.keyboard.press('Escape');
  assert.equal(await entry.getAttribute('aria-expanded'),'false');
});

async function assertLabelFits(locator) {
  await locator.waitFor({state:'visible'});
  const measured = await locator.evaluate(node => {
    const label = node.getBoundingClientRect();
    const control = (node.closest('button') || node).getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(node);
    return {label:node.textContent, width:label.width, fits:[...range.getClientRects()].every(rect =>
      rect.left >= control.left - 1 && rect.right <= control.right + 1 &&
      rect.top >= control.top - 1 && rect.bottom <= control.bottom + 1),
      clipped:node.scrollWidth > node.clientWidth + 1 || node.scrollHeight > node.clientHeight + 1};
  });
  assert.ok(measured.width && measured.fits && !measured.clipped, JSON.stringify(measured));
}

for (const [platform, widths] of [['desktop', [1280, 700]], ['android', [360, 320]]]) {
  test(`English audience display controls fit the ${platform} Host`, {
    timeout:90000, skip:platform === 'android' ? !nativePhoneAvailable
      : process.platform !== 'linux' && !process.env.BILIKARA_TEST_NATIVE_HOST_BINARY,
  }, async t => {
    const {page} = await open(t, chromium, {platform, viewport:{width:widths[0],height:800}});
    await page.evaluate(() => {
      setLanguage('en');
      window.BilikaraNativePresentation = {invoke:async command => {
        if (command === 'get_presentation_displays') return {
          monitorCount:2, controllerDisplayId:'host', recommendedDisplayId:'tv',
          displays:[{id:'tv',name:'Living room TV',width:1920,height:1080,scaleFactor:1,selectable:true,identityStable:true}],
        };
      }};
    });
    const toggle = page.locator('#presentation-settings-toggle');
    const control = page.locator('#presentation-output-button');
    const status = page.locator('#presentation-output-status');
    for (const width of widths) {
      await page.setViewportSize({width,height:800});
      if (await toggle.getAttribute('aria-expanded') !== 'true') await toggle.click();
      for (const [phase, action, message] of [
        ['inactive','Start audience display','Will play on Living room TV'],
        ['activating','Stop audience display','Preparing audience display on Living room TV…'],
        ['active','Stop audience display','Audience display active on Living room TV'],
      ]) {
        await page.evaluate(phase => {
          state.presentationSession.phase = phase;
          renderPresentationOutputControl();
        }, phase);
        assert.equal(await control.getAttribute('aria-label'), action);
        assert.equal(await status.innerText(), message);
        await assertLabelFits(status);
        const label = await status.boundingBox(), button = await control.boundingBox();
        assert.ok(label.x >= 0 && label.x + label.width <= button.x && button.x + button.width <= width,
          JSON.stringify({width, phase, label, button}));
      }
    }
  });
}

test('localized Host navigation fits the 80px desktop rail at normal and minimum width', {
  timeout:90000, skip:process.platform !== 'linux' && !process.env.BILIKARA_TEST_NATIVE_HOST_BINARY,
}, async t => {
  const {page} = await open(t, chromium, {platform:'desktop', viewport:{width:1280,height:800}});
  for (const width of [1280,700]) {
    await page.setViewportSize({width,height:800});
    for (const language of ['ja','en']) {
      await page.evaluate(language => setLanguage(language), language);
      assert.equal(Math.round((await page.locator('#work-rail').boundingBox()).width), 80);
      for (const label of await page.locator('#work-rail .work-rail-label:visible').all()) await assertLabelFits(label);
      await assertLabelFits(page.locator('#work-rail-users .work-rail-label'));
    }
  }
});

test('localized Android dock, search, categories, favorites and theme fit at 320 and 360px', {
  timeout:120000, skip:!nativePhoneAvailable,
}, async t => {
  const {page} = await open(t, chromium);
  await page.emulateMedia({reducedMotion:'reduce'});
  for (const width of [320,360]) for (const language of ['ja','en']) {
    await page.setViewportSize({width,height:800});
    await page.evaluate(language => setLanguage(language), language);
    const dock = page.locator('#android-host-dock button:visible > span:visible');
    assert.equal(await dock.count(), 5);
    for (const label of await dock.all()) await assertLabelFits(label);
    await go(page,'request');
    for (const view of ['search','sources','discover']) {
      await page.locator(`[data-request-view="${view}"]:visible`).click();
      if (view === 'search') {
        for (const key of ['search.sharedCatalog','search.localLibrary']) {
          await assertLabelFits(page.locator(`[data-i18n="${key}"]:visible`));
        }
      } else if (view === 'sources') {
        await page.locator('[data-sources-mode="favorites"]:visible').click();
        const button = page.locator('#modal-pull-favlist-button');
        await assertLabelFits(button);
        const input = await page.locator('#modal-favlist-uid-input').boundingBox();
        const action = await button.boundingBox();
        assert.ok(action.x >= input.x + input.width - 1 && Math.abs(input.y - action.y) <= 1);
        assert.equal(action.height,44);
        if (width === 360 && language === 'en') assert.ok(input.width >= 128, String(input.width));
      } else {
        await page.locator('[data-discover-mode="categories"]:visible').click();
        const history = page.locator('.category-browser-card[data-category-id="history"] .category-browser-card-name');
        const first = page.locator('.category-browser-card:visible').first();
        await first.waitFor();
        while (!await history.isVisible()) {
          const previous = await first.getAttribute('data-category-id');
          const next = page.locator('[data-page-action="next"]:visible');
          assert.ok(await next.isEnabled(), 'History is reachable from the category pager');
          await next.click();
          await page.waitForFunction(id => {
            const card = document.querySelector('[data-category-browser-grid] .category-browser-card');
            return card && card.dataset.categoryId !== id;
          }, previous);
        }
        await assertLabelFits(history);
      }
      await page.locator('#android-request-tabs [data-request-back]').click();
    }
    await page.evaluate(() => elements.historyExportButton.click());
    const csv = page.locator('#confirm-secondary'), image = page.locator('#confirm-ok');
    await assertLabelFits(csv);
    await assertLabelFits(image);
    await settledAnimations(page.locator('.confirm-popover:not(.hidden)'));
    const boxes = await Promise.all([csv.boundingBox(),image.boundingBox()]);
    assert.ok(Math.abs(boxes[0].y - boxes[1].y) <= 1 && boxes[0].x + boxes[0].width <= boxes[1].x + 1,
      'Both export actions fit on one row');
    await page.evaluate(() => closeConfirm());
    await go(page,'my');
    await page.locator('#android-open-settings').click();
    const light = page.locator('#theme-switch [data-theme="light"]');
    await light.waitFor({state:'visible'});
    assert.equal(await light.getAttribute('aria-label'), await page.evaluate(() => t('display.themeLight')));
    const theme = await page.locator('#theme-switch').boundingBox();
    assert.ok(theme.x >= 0 && theme.x + theme.width <= width, JSON.stringify({width,language,theme}));
    await page.locator('#android-settings-back').click();
    await settle(page);
  }
});

async function scanLanHost(page, target = 'http://192.168.55.2:8765/remote') {
  const qr = createRequire(import.meta.url)('../static/qrcode-generator.js')(0,'M');
  qr.addData(target); qr.make();
  await page.locator('#remote-mode-image-input').setInputFiles({name:'host.svg',mimeType:'image/svg+xml',buffer:Buffer.from(qr.createSvgTag({cellSize:6,margin:24,scalable:false}))});
  return target;
}

test('Android scans a public invitation without exposing the join credential in the confirmation', {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{platformBridge:true});
  const room='https://rtc.kevinx96.icu/remote.html#room='+'R'.repeat(27)+'&join='+'J'.repeat(43)+'&expires='+(Date.now()+60000);
  await page.evaluate(()=>setLanguage('en'));
  await page.locator('#android-remote-switch').click();
  // Title, text and scanner stay apart even when the translated title wraps.
  const sheet=()=>page.evaluate(()=>{
    const box=id=>{const node=document.getElementById('android-remote-'+id);return node.hidden||!node.textContent&&id==='status'?null:node.getBoundingClientRect();};
    return {title:document.getElementById('android-remote-title').textContent, expected:[t('remoteMode.scan'),t('remoteMode.enter')],
      gaps:[['title','scanner'],['title','confirmation'],['confirmation','status'],['status','enter']].map(([a,b])=>box(a)&&box(b)?box(b).top-box(a).bottom:null)};
  });
  const scanning=await sheet();
  assert.equal(scanning.title,scanning.expected[0]);
  assert.ok(scanning.gaps[0]>=12,JSON.stringify(scanning));
  await scanLanHost(page,room);
  await page.locator('#android-remote-enter').waitFor({state:'visible'});
  const confirming=await sheet();
  assert.equal(confirming.title,confirming.expected[1],'the confirmation step names the switch, not the scan');
  assert.ok(confirming.gaps[1]>=12&&confirming.gaps[2]>=8&&confirming.gaps[3]>=12,JSON.stringify(confirming));
  assert.equal(await page.locator('#android-remote-status').innerText(),'https://rtc.kevinx96.icu');
  await page.evaluate(()=>{BilikaraInternetRemoteHost.ownsInvitation=()=>true;});
  await page.locator('#android-remote-enter').click();
  await page.waitForFunction(()=>document.querySelector('#android-remote-status').dataset.i18n==='remoteMode.self');
  assert.equal(await page.evaluate(()=>{const probe=document.body.appendChild(document.createElement('i'));probe.style.color='var(--danger-text)';
    const same=getComputedStyle(probe).color===getComputedStyle(document.getElementById('android-remote-status')).color;probe.remove();return same;}),true,'a refusal reads as an error');
  assert.deepEqual(await page.evaluate(()=>modeActions),[]);
  await page.evaluate(()=>{BilikaraInternetRemoteHost.ownsInvitation=()=>false;});
  await page.locator('#android-remote-enter').click();
  await page.waitForFunction(()=>modeActions.some(([action])=>action==='enter-remote-mode'));
  assert.equal((await page.evaluate(()=>modeActions.find(([action])=>action==='enter-remote-mode')))[1],room.replace('/remote.html#','/remote#'));
});

for (const previousSession of ['cold','return','rescan']) test('Android saved session on '+previousSession,
  {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
    const {page,host,choices} = await open(t,chromium,{platformBridge:true,sessionUser:false,previousSession});
    if (previousSession==='cold') {
      await page.locator('#native-session-choice').waitFor({state:'visible'});
      assert.equal((await host.api('/api/state')).session_flags.startup_choice_pending,true);
      assert.deepEqual(choices,[]);
      return;
    }
    await page.waitForFunction(()=>modeActions.some(([action])=>action==='complete-remote-return'));
    assert.deepEqual(await page.evaluate(()=>modeActions),[['complete-remote-return','fixture-return']]);
    assert.deepEqual(choices,Array.from({length:previousSession==='rescan'?2:1},()=>({choice:'continue',banner:false,scanner:false})));
    const data = await host.api('/api/state');
    assert.equal(data.session_flags.startup_choice_pending,false);
    assert.deepEqual(data.session_users,['Alice']);
    assert.equal(data.current_item.id,'fixture-first');
    assert.ok(data.playlist.some(item=>item.id==='fixture-second'));
    assert.equal(await page.locator('#android-remote-dialog').isVisible(),previousSession==='rescan');
  });

test('Android LAN mode switch enters from a real idle native Host', {timeout:90000, skip:!nativePhoneAvailable}, async t => {
  const {page, host} = await open(t, chromium, {platformBridge:true});
  const before = await host.api('/api/state');
  assert.equal(before.cast, undefined, 'a pristine native Host omits the unused cast session');
  assert.equal(before.current_item, null);
  await go(page, 'playback');
  await page.locator('#android-remote-switch').click();
  const target = await scanLanHost(page);
  await page.locator('#android-remote-enter').click();
  await page.locator('#android-remote-dialog').waitFor({state:'hidden'});
  assert.deepEqual(await page.evaluate(()=>modeActions), [['enter-remote-mode',target,'']]);
  assert.equal((await host.api('/api/state')).cast.phase, 'idle');
});

test('Android LAN mode switch is app-only, fits the toolbar and awaits cleanup', {timeout:90000,skip:!nativePhoneAvailable}, async t => {
  const {page,host} = await open(t, chromium, {platformBridge:true,viewport:{width:360,height:760}});
  await go(page,'playback');
  await host.api('/api/diagnostics/network',{enabled:true});
  await page.locator('#network-status-button').waitFor();
  const trigger = page.locator('#android-remote-switch');
  for (const lang of ['en','ja','zh']) {
    await page.evaluate(lang=>setLanguage(lang),lang);
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    // The wordmark scales only when its slot is too narrow, never below 3/4 of 28px.
    assert.ok(await page.locator('.host-brand h1').evaluate(n=>parseFloat(getComputedStyle(n).fontSize))>=20.25);
    const box = await trigger.boundingBox(), brand = await page.locator('.host-brand h1').boundingBox();
    const dual = await page.locator('#presentation-settings-toggle').boundingBox();
    assert.ok(brand.x+brand.width <= box.x+1 && box.x+box.width <= dual.x+1, JSON.stringify({lang, brand, box, dual}));
    assert.equal(await trigger.evaluate(el => el.nextElementSibling.id), 'presentation-settings');
    assert.equal(box.height,44);
    assert.ok(dual.x+dual.width <= 360);
    assert.equal(await trigger.getAttribute('aria-label'),await page.evaluate(()=>t('remoteMode.enter')));
  }
  // With room beside the actions the wordmark keeps its full 28px size.
  await page.setViewportSize({width:412,height:760});
  await page.waitForFunction(()=>getComputedStyle(document.querySelector('.host-brand h1')).fontSize==='28px');
  const roomyBrand = await page.locator('.host-brand h1').boundingBox(), roomyBox = await trigger.boundingBox();
  assert.ok(roomyBrand.x+roomyBrand.width <= roomyBox.x+1, JSON.stringify({roomyBrand, roomyBox}));
  await page.setViewportSize({width:360,height:760});
  const back = () => page.evaluate(()=>window.bilikaraHostBack());
  await trigger.click();
  assert.equal(await back(),true);
  await page.locator('#android-remote-dialog').waitFor({state:'hidden'});
  await trigger.click();
  const target = await scanLanHost(page);
  const confirm = page.locator('#android-remote-enter');
  await confirm.waitFor({state:'visible'});
  assert.equal(await page.locator('#android-remote-confirmation').isVisible(),true);
  await page.evaluate(()=>{
    const cast = {phase:'active',busy:false,connected:true,owns_playback:true,is_paused:false,operation_id:1};
    const snapshot = {cast,current_item:{id:'song'},state_epoch:'epoch',playback_generation:7};
    const fetchReal = window.fetch;
    window.fetch = (url, opts) => {
      if(url === '/api/state' && opts?.cache === 'no-store') return Promise.resolve(Response.json({ok:true,data:snapshot}));
      if(url === '/api/cast/report') return Promise.resolve(Response.json({ok:true,data:{diagnostics:{
        cast:{stages:[],dropped_stages:0},cast_self_test:{metadata:{started_at:'fixture',target_kind:'generic'}}
      }}}));
      return fetchReal(url,opts);
    };
    apiPost = async (url, body) => {
      modeActions.push(body.action ? [url, body.action] : [url]);
      if(url === '/api/player/control') cast.is_paused=true;
      if(url === '/api/cast/disconnect') {
        Object.assign(cast,{owns_playback:false,connected:false,phase:'idle',operation_id:2});
        return {accepted:true,operation_id:2};
      }
    };
    BilikaraInternetRemoteHost.stop = () => {
      modeActions.push(['stopRoom']);
      return new Promise(resolve=>{window.finishRoomDelete=resolve;});
    };
  });
  await confirm.click();
  await page.waitForFunction(()=>typeof finishRoomDelete==='function');
  assert.equal(await confirm.getAttribute('aria-busy'),'true');
  assert.equal(await back(),true,'the pending dialog consumes Back through its cancel guard');
  assert.equal(await page.locator('#android-remote-dialog').isVisible(),true);
  assert.equal(await confirm.isDisabled(),true);
  await confirm.evaluate(el=>el.dispatchEvent(new Event('click')));
  assert.equal(await page.locator('#android-remote-close').isDisabled(),true);
  await page.mouse.click(3,3);
  assert.equal(await page.locator('#android-remote-dialog').isVisible(), true);
  await page.evaluate(()=>finishRoomDelete());
  await page.locator('#android-remote-dialog').waitFor({state:'hidden'});
  assert.deepEqual(await page.evaluate(()=>modeActions),[
    ['/api/player/control','pause'],['/api/cast/disconnect'],['stopRoom'],['enter-remote-mode',target,'song']
  ]);
});

test('Back ends selecting users before it leaves the page', {timeout:60000,skip:!nativePhoneAvailable}, async t => {
  const {page} = await open(t,chromium);
  await go(page,'users');
  await page.locator('[data-mode="select"]').click();
  await page.locator('#session-user-list .session-user-badge').click();
  const selecting = () => page.evaluate(()=>[state.sessionUserEditor.mode,state.sessionUserEditor.selected.size]);
  assert.deepEqual(await selecting(),['select',1]);
  assert.equal(await page.evaluate(()=>window.bilikaraHostBack()),true,'Back is taken by the selection');
  assert.deepEqual(await selecting(),['',0]);
  assert.equal(await page.evaluate(()=>window.bilikaraHostBack()),false,'the next one leaves the page');
});

test('an outstanding receiver receipt survives reload and needs explicit risk confirmation', {timeout:90000,skip:!nativePhoneAvailable}, async t => {
  const {page,host} = await open(t,chromium,{platformBridge:true});
  const ack = await host.api('/api/cast/disconnect',{});
  await page.waitForFunction(async id=>{
    const {data} = await (await fetch('/api/state')).json();
    return data.cast?.phase==='idle' && data.cast.operation_id===id;
  },ack.operation_id);
  const snapshot = await host.api('/api/state');
  await page.evaluate(receipt=>sessionStorage.setItem('bilikara.remoteMode.pendingRelease',JSON.stringify(receipt)),
    {epoch:snapshot.state_epoch,operation:ack.operation_id,started:'receiver',sequence:1,dropped:0,purek:true});
  await page.route('**/api/cast/report',route=>route.fulfill({json:{ok:true,data:{diagnostics:{
    cast:{dropped_stages:0,stages:[{sequence:2,stage:'purek_revoke',outcome:'failed'}]},
    cast_self_test:{metadata:{started_at:'receiver',target_kind:'purek'}}
  }}}}));
  await page.reload();
  await page.waitForFunction(()=>typeof state!=='undefined' && state.hasValidStateResponse && window.BilikaraHostLayout);
  await go(page,'playback');
  await page.locator('#android-remote-switch').click();
  const target = await scanLanHost(page);
  const confirm = page.locator('#android-remote-enter'), force = page.locator('#android-remote-force');
  await confirm.click();
  await force.waitFor({state:'visible'});
  assert.equal(await page.locator('#android-remote-status').getAttribute('data-i18n'),'remoteMode.fail.revoke');
  await force.click();
  assert.equal(await page.locator('#android-remote-status').getAttribute('data-i18n'),'remoteMode.risk');
  assert.deepEqual(await page.evaluate(()=>modeActions),[]);
  await confirm.click();
  await page.locator('#android-remote-dialog').waitFor({state:'hidden'});
  assert.deepEqual(await page.evaluate(()=>modeActions),[['enter-remote-mode',target,'']]);
});

test('desktop Host hides the Android LAN mode switch even with a platform bridge', {timeout:90000,skip:process.platform!=='linux' && !process.env.BILIKARA_TEST_NATIVE_HOST_BINARY}, async t => {
  const {page} = await open(t,chromium,{platform:'desktop',platformBridge:true});
  assert.equal(await page.locator('#android-remote-switch').isVisible(),false);
});

test('desktop phone-access menu explains the mobile Remote switch in all three languages', {
  timeout:90000, skip:process.platform!=='linux' && !process.env.BILIKARA_TEST_NATIVE_HOST_BINARY,
}, async t => {
  const {page} = await open(t, chromium, {platform:'desktop', viewport:{width:700,height:760}});
  const trigger = page.locator('#remote-mini-trigger');
  const button = page.locator('#app-remote-hint button');
  const bubble = page.getByRole('tooltip').and(page.locator('#app-remote-help'));
  await trigger.hover();
  await page.locator('#remote-mini-popover').waitFor({state:'visible'});
  assert.equal(await button.isVisible(), false, 'compact preview has no app guidance');
  await trigger.click();
  // Give the copy action a shareable entry even on a loopback-only test machine.
  await page.evaluate(() => {
    state.data.remote_access = {...state.data.remote_access, preferred_url:'http://192.168.1.10:8080/remote',
      qr_image:'data:image/svg+xml;base64,' + btoa('<svg xmlns="http://www.w3.org/2000/svg"/>')};
    renderRemoteAccess(state.data.remote_access);
  });
  const copy = page.locator('#remote-popover-copy-link');
  assert.ok(await copy.isEnabled());
  const hint = page.locator('#app-remote-hint');
  const name = hint.locator('[data-i18n="internetRemote.appConnection"]');
  assert.equal(await hint.locator('button, a, [tabindex]').count(), 1);
  assert.equal(await hint.locator('use').getAttribute('href'), await page.locator('#android-remote-switch use').getAttribute('href'));
  assert.ok(await hint.locator('use').evaluate(icon => icon.getBBox().width > 0));
  for (const theme of ['dark','light','blue']) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await settledAnimations(page.locator('#remote-mini-popover'));
    assert.deepEqual(await hint.evaluate(el => {
      const s = getComputedStyle(el);
      return [s.backgroundColor, s.borderWidth, s.padding, el.tabIndex, el.querySelector('button').offsetHeight];
    }), ['rgba(0, 0, 0, 0)', '0px', '0px', -1, 32]);
    assert.equal(await copy.evaluate(el => el.offsetHeight), 32);
  }
  for (const width of [700,360]) {
    await page.setViewportSize({width,height:760});
    for (const [lang,label,instructions] of [
      ['zh','手机 App 点歌',/「播放」页.*连接 Host 图标.*扫描此二维码.*确认连接/],
      ['en','Request songs with the mobile app',/Player tab.*Connect to Host icon.*scan this QR code.*confirm/],
      ['ja','スマホアプリで曲をリクエスト',/「再生」タブ.*Host に接続.*QR コード.*確認/],
    ]) {
      await page.evaluate(lang => setLanguage(lang), lang);
      assert.equal(await name.innerText(), label);
      assert.equal(await button.locator('.contextual-info-glyph').getAttribute('aria-hidden'),'true');
      assert.equal(await button.and(page.getByRole('button',{name:label,exact:true})).count(),1);
      await name.click();
      await hint.locator('svg').click();
      assert.equal(await button.getAttribute('aria-expanded'), 'false');
      assert.ok(await hint.evaluate(el => {
        const box = selector => document.querySelector(selector).getBoundingClientRect();
        const line = el.getBoundingClientRect(), icon = box('#app-remote-hint svg');
        const above = line.top - box('.internet-remote-primary-actions').bottom;
        // One line after the actions, in the column beside the QR code or in a row of its own.
        return above >= 6 && line.height <= 19 && line.bottom < box('#remote-mini-popover .remote-access-entry--local').bottom - 8 &&
          ['#internet-remote-local-content', '#internet-remote-local-content .remote-access-copy-title']
            .some(selector => Math.abs(box(selector).x - icon.x) <= 1);
      }));
      await button.click();
      await bubble.waitFor();
      assert.equal(await button.getAttribute('aria-expanded'), 'true');
      assert.match(await bubble.innerText(), instructions);
      await settledAnimations(page.locator('#remote-mini-popover'));
      await settledAnimations(bubble);
      for (const element of [page.locator('#remote-mini-popover'),button,bubble]) {
        const bounds = await element.boundingBox();
        assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= width + 1, JSON.stringify({lang,width,bounds}));
        const size = await element.evaluate(el => ({id:el.id, scroll:el.scrollWidth, client:el.clientWidth}));
        assert.ok(size.scroll <= size.client + 1, JSON.stringify({lang,width,size}));
      }
      await page.keyboard.press('Escape');
      await bubble.waitFor({state:'hidden'});
      assert.equal(await button.getAttribute('aria-expanded'), 'false');
    }
  }
  await page.keyboard.press('Shift+Tab');
  assert.equal(await button.evaluate(el => el === document.activeElement), false);
  await page.keyboard.press('Tab');
  assert.equal(await button.evaluate(el => el === document.activeElement), true);
  await page.keyboard.press('Enter');
  assert.ok(await hint.locator('.cache-advanced-info').evaluate(el => el.classList.contains('is-pinned')));
  await page.keyboard.press('Space');
  await bubble.waitFor({state:'hidden'});
});

test('Android full menu alone shows mobile app help and keeps its real scanner separate', {
  timeout:90000, skip:!nativePhoneAvailable,
}, async t => {
  const {page,host} = await open(t, chromium, {platformBridge:true});
  await go(page,'playback');
  const switchIcon = page.locator('#android-remote-switch use');
  await switchIcon.waitFor({state:'visible'});
  assert.equal(await switchIcon.getAttribute('href'), '#android-remote-mode-icon');
  await page.locator('#remote-mini-trigger').tap();
  assert.equal(await page.locator('#remote-mini-trigger').getAttribute('aria-expanded'), 'true');
  const help = page.locator('#app-remote-hint button');
  assert.equal((await help.boundingBox()).width,44);
  for (const dismiss of [help, page.locator('#app-remote-hint svg'), page.locator('#remote-mini-trigger')]) {
    await help.tap();
    assert.equal(await help.getAttribute('aria-expanded'),'true');
    assert.equal(await page.locator('#android-remote-dialog').isVisible(),false);
    await dismiss.tap();
    assert.equal(await help.getAttribute('aria-expanded'),'false');
  }
  await page.goto(host.base+'/remote');
  await page.locator('#remote-header-menu').waitFor({state:'attached'});
  assert.equal(await page.locator('#app-remote-hint').count(), 0);
});

test('LAN Remote header shows the return action only inside the Android Remote WebView', {timeout:90000,skip:!nativePhoneAvailable}, async t => {
  const {page,host} = await open(t,chromium,{viewport:{width:360,height:760}});
  assert.equal(await page.locator('#android-remote-switch').isVisible(),false);
  await page.goto(host.base+'/remote');
  await page.waitForFunction(()=>typeof setLanguage==='function' && typeof modeExit!=='undefined');
  const exit = page.locator('#remote-mode-exit');
  assert.equal(await exit.isVisible(),false);
  const identityExit = page.locator('#remote-identity-mode-exit');
  await page.locator('#remote-identity-modal').waitFor({state:'visible'});
  assert.equal(await identityExit.isVisible(),false,'an ordinary browser registration offers no Host exit');
  const checkHistoryExport = async expected => {
    await page.waitForFunction(() => Boolean(state.data));
    await page.locator('#history-view-button').evaluate(button => button.click());
    await page.waitForFunction(visible =>
      document.getElementById('history-view-button').getAttribute('aria-selected') === 'true' &&
      !document.getElementById('history-export-button').classList.contains('hidden') === visible, expected);
  };
  await checkHistoryExport(true);
  await page.addInitScript(()=>{
    window.remoteModeMessages=[];
    window.BilikaraRemoteMode={postMessage:raw=>remoteModeMessages.push(JSON.parse(raw).action)};
  });
  await page.reload();
  await page.waitForFunction(()=>window.remoteModeMessages?.includes('hello'));
  // The registration modal covers the header exit; it offers its own secondary exit.
  await page.locator('#remote-identity-modal').waitFor({state:'visible'});
  await identityExit.waitFor({state:'visible'});
  // Measure the settled card, not its scale-to-center entry animation.
  await settledAnimations(page.locator('.remote-identity-card'));
  const [exitBox, submitBox] = [await identityExit.boundingBox(), await page.locator('#remote-identity-submit').boundingBox()];
  assert.equal(exitBox.height, submitBox.height);
  const card = await page.locator('.remote-identity-card').boundingBox();
  for (const box of [exitBox, submitBox]) assert.ok(box.x >= card.x && box.x+box.width <= card.x+card.width, 'actions stay inside the 360px card');  assert.ok(await identityExit.evaluate(button=>Boolean(button.compareDocumentPosition(document.getElementById('remote-identity-submit'))
    & Node.DOCUMENT_POSITION_FOLLOWING)), 'the secondary exit precedes the primary registration action');
  await identityExit.click();
  assert.equal(await page.evaluate(()=>remoteModeMessages.at(-1)),'exit-remote-mode');
  await page.locator('#remote-identity-input').fill('Remote mode tester');
  await page.locator('#remote-identity-submit').click();
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  await checkHistoryExport(false);
  await page.locator('#remote-menu-toggle').click();
  assert.equal(await page.evaluate(()=>window.bilikaraRemoteBack()),true);
  assert.equal(await page.locator('#remote-menu-toggle').getAttribute('aria-expanded'),'false');
  await page.evaluate(()=>openPlaybackSheet());
  await page.waitForFunction(()=>playbackSheetIsOpen() && !playbackSheetGesture.active);
  assert.equal(await page.evaluate(()=>playbackSheetIsOpen()),true);
  await page.evaluate(()=>document.querySelector('#history-export-dialog').showModal());
  assert.equal(await page.evaluate(()=>window.bilikaraRemoteBack()),true);
  await page.locator('#history-export-dialog').waitFor({state:'hidden'});
  assert.equal(await page.evaluate(()=>playbackSheetIsOpen()),true);
  assert.equal(await page.evaluate(()=>window.bilikaraRemoteBack()),true);
  await page.waitForFunction(()=>!playbackSheetIsOpen());
  assert.equal(await page.evaluate(()=>window.bilikaraRemoteBack()),false);
  for(const lang of ['zh','en','ja']){
    await page.evaluate(lang=>setLanguage(lang),lang);
    const brand = await page.locator('.remote-brand').boundingBox();
    const menu = await page.locator('#remote-menu-toggle').boundingBox();
    const box = await exit.boundingBox();
    assert.equal(box.height,44);
    assert.ok(brand.x+brand.width <= box.x && box.x+box.width <= menu.x && menu.x+menu.width <= 360);
    assert.ok(Math.abs(menu.y-box.y)<1);
    assert.equal(await exit.innerText(),await page.evaluate(()=>t('remoteMode.exit')));
  }
  await exit.click();
  assert.equal(await page.evaluate(()=>remoteModeMessages.at(-1)),'exit-remote-mode');
});

// Resizing into a compact layout can close the tool sheet. Use the same entry
// as a user, only when it is closed; clicking an already open rail toggles it.
test('Android LAN Remote WebView exports history only through the App save bridge', {timeout:90000,skip:!nativePhoneAvailable}, async t => {
  const {page,host} = await open(t,chromium,{viewport:{width:360,height:760}});
  // The Remote-mode marker plus the App's LAN export bridge (RemoteExports.kt).
  await page.addInitScript(()=>{
    window.exportMessages=[];
    window.BilikaraRemoteMode={postMessage:()=>{}};
    window.BilikaraRemoteExport={postMessage:raw=>exportMessages.push(JSON.parse(raw))};
    window.replyExport=reply=>window.BilikaraRemoteExport.onmessage({data:JSON.stringify(reply)});
  });
  await page.goto(host.base+'/remote');
  await page.locator('#remote-identity-modal').waitFor({state:'visible'});
  await page.locator('#remote-identity-input').fill('Remote export tester');
  await page.locator('#remote-identity-submit').click();
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  await page.evaluate(()=>setLanguage('zh'));
  await page.locator('#history-view-button').evaluate(button => button.click());
  const exportButton = page.locator('#history-export-button');
  await exportButton.waitFor({state:'visible'});
  // An empty range offers no file to save.
  await page.evaluate(()=>{BilikaraExportDownload.exportPreviewModel=()=>({count:1,titles:['曲']});});
  await exportButton.click();
  await page.locator('#history-export-dialog').waitFor({state:'visible'});
  const csv = page.locator('#history-export-csv-button'), image = page.locator('#history-export-image-button');
  await page.locator('#history-export-page-size').selectOption('100');
  await csv.click();
  await page.waitForFunction(()=>exportMessages.length===1);
  const [request] = await page.evaluate(()=>exportMessages);
  assert.deepEqual(Object.keys(request).sort(), ['action','format','id','pageSize','source']);
  assert.equal(request.action,'export');
  assert.match(request.id,/^remote-export-\d+$/);
  assert.equal(request.format,'csv');
  assert.equal(request.pageSize,100);
  assert.equal(request.source, await page.locator('#history-export-source').inputValue());
  // §5.2: both export actions stay busy until the App answers.
  for (const button of [csv,image]) {
    assert.equal(await button.isDisabled(),true);
    assert.equal(await button.getAttribute('aria-busy'),'true');
  }
  await csv.evaluate(button=>button.click());
  assert.equal(await page.evaluate(()=>exportMessages.length),1,'a pending export rejects a second activation');
  await page.evaluate(id=>replyExport({id:'other',status:'saved'}),request.id);
  assert.equal(await csv.getAttribute('aria-busy'),'true','a reply for another id is ignored');
  await page.evaluate(id=>replyExport({id,status:'saved',code:'',errorMessage:''}),request.id);
  await page.waitForFunction(()=>!document.getElementById('history-export-csv-button').disabled);
  assert.equal(await csv.getAttribute('aria-busy'),null);
  await page.waitForFunction(()=>document.getElementById('app-toast').textContent.includes('已保存'));

  // A Host refusal shows the Host's own text; an App failure its localized one.
  await image.click();
  await page.waitForFunction(()=>exportMessages.length===2);
  const second = await page.evaluate(()=>exportMessages[1]);
  assert.equal(second.format,'image');
  await page.evaluate(id=>replyExport({id,status:'failed',code:'host',errorMessage:'请先登记点歌人'}),second.id);
  await page.waitForFunction(()=>document.getElementById('app-toast').textContent.includes('请先登记点歌人'));
  await csv.click();
  await page.waitForFunction(()=>exportMessages.length===3);
  await page.evaluate(id=>replyExport({id,status:'failed',code:'save',errorMessage:''}),(await page.evaluate(()=>exportMessages[2])).id);
  await page.waitForFunction(()=>document.getElementById('app-toast').textContent.includes('无法保存导出文件'));
  // A document that already had content is refused by the App, never overwritten.
  await csv.click();
  await page.waitForFunction(()=>exportMessages.length===4);
  await page.evaluate(id=>replyExport({id,status:'failed',code:'target',errorMessage:''}),(await page.evaluate(()=>exportMessages[3])).id);
  await page.waitForFunction(()=>document.getElementById('app-toast').textContent.includes('为避免覆盖已有文件'));
  // A location whose file cannot be confirmed empty is refused with its own message.
  await csv.click();
  await page.waitForFunction(()=>exportMessages.length===5);
  await page.evaluate(id=>replyExport({id,status:'failed',code:'unverifiable',errorMessage:''}),(await page.evaluate(()=>exportMessages[4])).id);
  await page.waitForFunction(()=>document.getElementById('app-toast').textContent.includes('无法确认这个保存位置的文件是空的'));

  // Closing the dialog while the Host renders cancels that export and frees the actions.
  await csv.click();
  await page.waitForFunction(()=>exportMessages.length===6);
  const pending = await page.evaluate(()=>exportMessages[5]);
  await page.locator('#history-export-close').click();
  await page.locator('#history-export-dialog').waitFor({state:'hidden'});
  assert.deepEqual(await page.evaluate(()=>exportMessages[6]),{action:'cancel',id:pending.id});
  await page.waitForFunction(()=>!document.getElementById('history-export-csv-button').disabled);
  assert.equal(await csv.getAttribute('aria-busy'),null);
  // A late reply for the cancelled export changes nothing and claims no save.
  const toastBefore = await page.locator('#app-toast').textContent();
  assert.ok(!toastBefore.includes('已保存'));
  await page.evaluate(id=>replyExport({id,status:'saved',code:'',errorMessage:''}),pending.id);
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(()=>exportMessages.length),7);
  assert.ok(!(await page.locator('#app-toast').textContent()).includes('已保存'), 'a late reply after cancel claims no save');
  assert.equal(await csv.getAttribute('aria-busy'),null);
});

async function openRequestWorkspace(page) {
  await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
  if(await page.locator('#host-workspace-region').getAttribute('aria-hidden')==='true'||!await page.locator('#host-workspace-request').isVisible()) {
    const dock=page.locator('[data-android-page="request"]');
    await (await dock.isVisible()?dock:page.locator('[data-host-workspace="request"]')).click();
  }
  await page.locator('#host-workspace-request').waitFor({state:'visible'});
  await page.waitForFunction(()=>!document.getElementById('host-workspace-region').inert);
}

async function openRequestMode(page,remote,view,mode) {
  if(!remote)await openRequestWorkspace(page);
  const modeButton=page.locator(`[data-${remote?'remote-':''}${view}-mode="${mode}"]`);
  if(!await modeButton.isVisible()){
    const primary=page.locator(`[data-${remote?'remote-':''}request-view="${view}"]`);
    if(!await primary.isVisible())await page.locator(remote?'#remote-request-secondary-back':'#android-request-tabs [data-request-back]').click();
    await primary.click();
  }
  await modeButton.click();await atRest(page);
}

for(const engine of [chromium,webkit])test(`${engine.name()} touch Host gates hover and keeps the QR action accessible`, {timeout:90000,skip:process.platform!=='linux'}, async t=>{
  const {page}=await open(t,engine);await go(page,'my');
  await page.evaluate(()=>{
    fetchState=async()=>{};state.eventSource?.close();
    state.data.bbdown.login={state:'waiting',logged_in:false,message:'请扫码登录',
      qr_image:'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'};renderBBDownLogin(state.data.bbdown.login);
  });
  const audit=await page.evaluate(()=>{
    const missing=[];let count=0;
    function visit(rules,gated=false){for(const rule of rules){
      const guard=gated||(rule.conditionText?.includes('(hover: hover)')&&rule.conditionText.includes('(pointer: fine)'));
      if(rule.selectorText?.includes(':hover')){count++;if(!guard)missing.push(rule.selectorText);}
      if(rule.cssRules)visit(rule.cssRules,guard);
    }}
    for(const sheet of document.styleSheets)visit(sheet.cssRules);
    return {missing,count,hover:matchMedia('(hover: hover) and (pointer: fine)').matches};
  });
  assert.equal(audit.hover,false);assert.ok(audit.count>40);assert.deepEqual(audit.missing,[],'all loaded Host hover rules require an actual hover-capable fine pointer');
  const button=page.locator('#bbdown-login-refresh');
  for(const theme of ['light','dark','blue']){
    await page.evaluate(theme=>applyTheme(theme),theme);await page.mouse.move(0,0);
    await button.evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
    const normal=await button.evaluate(n=>{const s=getComputedStyle(n),r=n.getBoundingClientRect();return {height:r.height,font:s.fontSize,weight:s.fontWeight,line:s.lineHeight,padding:[s.paddingTop,s.paddingRight,s.paddingBottom,s.paddingLeft],radius:s.borderRadius,background:s.backgroundColor,border:s.border,transform:s.transform}});
    assert.ok(normal.height>=44);assert.equal(normal.transform,'none');
    assert.equal(await button.getAttribute('aria-label'),await page.evaluate(()=>t('service.regenerateQr')));
    assert.equal((await button.innerText()).trim(),'');
    await button.hover();
    assert.deepEqual(await button.evaluate(n=>{const s=getComputedStyle(n);return {background:s.backgroundColor,border:s.border,transform:s.transform}}),{background:normal.background,border:normal.border,transform:normal.transform},'sticky :hover on touch must not recolor or lift the action');
  }
  await page.keyboard.press('Tab');await button.focus();
  assert.equal(await button.evaluate(n=>n.matches(':focus-visible')),true);assert.notEqual(await button.evaluate(n=>getComputedStyle(n).outlineStyle),'none','keyboard focus stays visible');
  const touch=await page.evaluate(()=>{
    window.touchHoverPauses=0;pauseBackupBannerTimer=()=>touchHoverPauses++;
    state.backupDismissHover=false;
    elements.backupBanner.dispatchEvent(new PointerEvent('pointerenter',{pointerType:'touch'}));
    elements.dismissBackupButton.dispatchEvent(new PointerEvent('pointerenter',{pointerType:'touch'}));
    elements.backupBanner.dispatchEvent(new MouseEvent('mouseenter'));
    elements.dismissBackupButton.dispatchEvent(new MouseEvent('mouseenter'));
    return {pauses:touchHoverPauses,dismissHover:state.backupDismissHover};
  });assert.deepEqual(touch,{pauses:0,dismissHover:false});
  await page.setViewportSize({width:700,height:800});
  await page.locator('#remote-mini-trigger').focus();
  assert.equal(await page.locator('#remote-mini-popover').evaluate(n=>getComputedStyle(n).visibility),'hidden','touch focus cannot open the desktop QR hover annotation');
});

for (const engine of [chromium,webkit]) test(`${engine.name()} Android phone keeps chrome, contextual tabs, stage and translations bounded`, {timeout:120000,skip:process.platform!=='linux'}, async t=>{
  const {page}=await open(t,engine);
  // This layout case injects synthetic update states below. Live authoritative
  // snapshots must not overwrite them between the render and DOM assertion.
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};});
  for(const width of [320,393]) for(const language of ['zh','en','ja']) {
    await page.setViewportSize({width,height:736});await page.evaluate(language=>setLanguage(language),language);
    const dock=await page.locator('[data-android-page="users"]').evaluate(n=>{
      const icon=n.querySelector('svg').getBoundingClientRect(),r=n.getBoundingClientRect();
      const text=[...n.querySelectorAll(':scope > span')].filter(s=>getComputedStyle(s).display!=='none');
      return {icon:[icon.width,icon.height],fits:text.every(s=>s.scrollWidth<=s.clientWidth+1),height:r.height};
    });
    assert.deepEqual(dock.icon,[24,24]);assert.ok(dock.fits&&dock.height>=44);
    await go(page,'request');
    for(const view of ['search','discover','sources']) {
      await page.locator(`#android-request-tabs [data-request-view="${view}"]`).click();
      const tabs=page.locator('#android-request-tabs > .request-mode-head');
      assert.equal(await tabs.count(),1);assert.equal(await tabs.isVisible(),true);
      assert.equal(await page.locator('.request-subview-tabs:not(#cast-modal *)').isVisible(),false);
      assert.equal(await page.locator('.request-subview:not([hidden])').evaluate(n=>getComputedStyle(n).gridTemplateRows.split(' ').length),1,'Moving the header releases its grid track instead of shrinking content after resize');
      await tabs.locator('[data-request-back]').click();
      assert.equal(await page.locator('.request-subview-tabs:not(#cast-modal *)').isVisible(),true);
    }
    await go(page,'my');
    assert.equal(await page.locator('#cache-usage-row .cache-panel-label').isVisible(),false);
    assert.equal(await page.locator('#android-open-settings').evaluate(n=>getComputedStyle(n).borderRadius),'14px');
    await page.locator('#android-open-settings').click();await settle(page);
    assert.equal(await page.locator('#android-settings-back').isVisible(),true);
    assert.equal(await page.locator('#android-settings-back').getAttribute('aria-label'),await page.evaluate(()=>t('common.back')));
    await page.evaluate(()=>{
      state.updateAutomaticEnabled=true;state.updateCheckRequestInFlight=false;
      state.data.app_update={state:'up_to_date',supported:true,include_preview:state.updatePreviewEnabled,message:'旧中文消息'};
      renderUpdatePreviewControl();
    });
    assert.equal(await page.locator('#app-update-status').textContent(),await page.evaluate(()=>t('service.noUpdateAvailable')));
    await page.locator('#android-settings-back').click();await settle(page);
  }
  await go(page,'request');await page.locator('[data-request-view="discover"]').click();
  for(const mode of ['name','artist']) {
    await page.locator(`[data-discover-mode="${mode}"]`).click();await atRest(page);
    const view=page.locator(`#request-discover-${mode}`);
    await view.locator('[data-letter="A"]').click();
    assert.equal(await view.locator('[data-d1-browse-alphabet]').isVisible(),false);
    await view.locator('[data-d1-browse-back]').click();
    assert.equal(await view.locator('[data-d1-browse-alphabet]').isVisible(),true);
  }
  await go(page,'playback');await page.setViewportSize({width:393,height:520});
  const frame=await page.locator('#player-frame').boundingBox();
  const scrolled=await page.locator('#stage-control-tray').evaluate(n=>{n.scrollTop=n.scrollHeight;return {top:n.scrollTop,overflow:n.scrollHeight-n.clientHeight,bottom:n.getBoundingClientRect().bottom};});
  assert.ok(scrolled.top>0&&scrolled.overflow>0,'Only the inline playback controls scroll');
  const afterScroll=await page.locator('#player-frame').boundingBox();
  assert.ok(Math.abs(afterScroll.y-frame.y)<1,'Video stays fixed while the controls scroll');
  assert.equal(await page.locator('.left-column').evaluate(n=>n.scrollTop),0);
  const dockTop=await page.locator('#android-host-dock').evaluate(n=>n.getBoundingClientRect().top);
  assert.ok(Math.abs(scrolled.bottom-dockTop)<=1,'The scrolling controls end above the floating dock');
  assert.ok(await page.locator('#stage-control-tray').evaluate(n=>parseFloat(getComputedStyle(n).paddingBottom)===14),
    'Trailing scroll space keeps the final controls reachable above the dock');
  await page.evaluate(()=>{
    const button=document.getElementById('player-fullscreen-button');
    getComputedStyle(button).backgroundColor;
    document.querySelector('.player-panel').classList.add('is-tauri-fullscreen');button.disabled=false;
    getComputedStyle(button).backgroundColor;
    // Exercise a transition that outlives the former 180ms sampling delay,
    // as can happen while the CI WebKit renderer waits for its next frame.
    for(const animation of button.getAnimations())animation.playbackRate=.25;
  });
  await page.mouse.move(0,500);
  await page.evaluate(()=>Promise.all(
    ['player-fullscreen-button','android-fullscreen-remote-button'].flatMap(id=>
      document.getElementById(id).getAnimations().map(animation=>animation.finished)),
  ));
  const fullscreen=await page.evaluate(()=>['player-fullscreen-button','android-fullscreen-remote-button'].map(id=>{
    const n=document.getElementById(id),s=getComputedStyle(n),r=n.getBoundingClientRect();
    return [s.opacity,s.backgroundColor,s.color,s.borderRadius,s.border,s.boxShadow,r.width,r.height];
  }));
  assert.deepEqual(fullscreen[0],fullscreen[1],'Android fullscreen QR/exit actions retain the desktop surface and geometry');
  await page.evaluate(()=>document.querySelector('.player-panel').classList.remove('is-tauri-fullscreen'));
  await go(page,'my');await page.locator('#android-open-settings').click();
  await page.locator('#android-settings-back').click();await settle(page);
  assert.equal(await page.locator('#android-my-page').isVisible(),true);
  assert.equal(await page.locator('#android-my-page').evaluate(n=>n.style.position),'');
  await page.setViewportSize({width:393,height:736});await go(page,'request');
  const dock=await page.locator('#android-host-dock').boundingBox();
  await page.locator('#url-input').focus();
  await page.evaluate(()=>{dispatchEvent(new CustomEvent('bilikara:ime',{detail:{bottom:300*devicePixelRatio}}));setAppMessage('Fixture toast');});
  assert.deepEqual(await page.locator('#android-host-dock').boundingBox(),dock,'Native IME event does not relocate the dock');
  assert.ok((await page.locator('.app-toast').boundingBox()).y+ (await page.locator('.app-toast').boundingBox()).height<=436,
    'Toast clears the keyboard and bottom navigation');
  await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ime',{detail:{bottom:0}})));
  assert.equal(await page.evaluate(()=>phoneMedia.every(n=>n.isConnected&&[...document.querySelectorAll('video,audio')].includes(n))),true);
  if(process.env.BILIKARA_TEST_SCREENSHOT_DIR){mkdirSync(process.env.BILIKARA_TEST_SCREENSHOT_DIR,{recursive:true});await page.screenshot({path:path.join(process.env.BILIKARA_TEST_SCREENSHOT_DIR,engine.name()+'-phone.png')});}
});

test('Android account logout requires two deliberate taps and holds its guard until the real local request finishes',{timeout:60000,skip:process.platform!=='linux'},async t=>{
  const {page}=await open(t,chromium);await go(page,'my');
  let count=0,release;const pending=new Promise(resolve=>{release=resolve;});
  t.after(()=>release());
  await page.route('**/api/bbdown/logout',async route=>{count++;await pending;await route.continue();});
  await page.evaluate(()=>{state.data.bbdown={...state.data.bbdown,login:{state:'logged_in',logged_in:true}};renderBBDownLogin(state.data.bbdown.login);});
  const button=page.locator('#bbdown-login-button');
  assert.equal(await button.locator('.bbdown-login-label').textContent(),await page.evaluate(()=>t('service.loggedIn')));
  await button.click();assert.equal(count,0);
  assert.equal(await button.locator('.bbdown-login-label').textContent(),await page.evaluate(()=>t('service.logout')));
  await button.click();await page.waitForFunction(()=>document.getElementById('bbdown-login-button').getAttribute('aria-busy')==='true');
  assert.equal(count,1);await button.evaluate(n=>n.click());assert.equal(count,1);
  release();await page.waitForFunction(()=>!document.getElementById('bbdown-login-button').disabled);
  assert.equal(await button.locator('.bbdown-login-label').textContent(),await page.evaluate(()=>t('service.notLoggedIn')));
});

test('Android headings, insets, empty guidance and segmented fills share one phone frame', {timeout:120000,skip:process.platform!=='linux'}, async t=>{
  const {page,host}=await open(t,chromium,{sessionUser:false});
  for(const width of [320,360,393])for(const language of ['zh','en','ja']){
    await page.setViewportSize({width,height:844});await page.evaluate(language=>setLanguage(language),language);
    for(const name of ['queue','history','users','my','request']){
      if(name==='history')await page.locator('[data-android-workspace="history"]').click();
      else await go(page,name);
      const title=await page.locator('#android-page-heading > .host-peer-heading').evaluate(n=>({
        width:n.getBoundingClientRect().width,height:n.getBoundingClientRect().height,
        text:n.querySelector('h2').textContent,clip:getComputedStyle(n).clip,
      }));
      assert.ok(title.width>=32,JSON.stringify({width,language,name,...title}));assert.ok(title.height>=24);assert.ok(title.text);assert.equal(title.clip,'auto');
      if(name==='queue'||name==='history'){
        const inset=await page.locator(`#host-workspace-${name}`).evaluate(n=>{const c=n.getBoundingClientRect(),r=n.querySelector('.list-stage').getBoundingClientRect();return [r.top-c.top,r.left-c.left,c.right-r.right];});
        assert.ok(Math.max(...inset)-Math.min(...inset)<1,'List starts with equal top/side card insets: '+JSON.stringify(inset));
        const aligned=await page.locator('#android-page-heading').evaluate(n=>{
          const r=n.getBoundingClientRect(),a=n.querySelector('.queue-toolbar').getBoundingClientRect();return Math.abs(r.top+r.height/2-a.top-a.height/2)<1&&Math.abs(r.right-a.right)<1;
        });assert.equal(aligned,true);
      }
      if(name==='users'){
        assert.equal(await page.locator('[aria-describedby="session-users-help"]').count(),0);
        assert.equal(await page.locator('.session-user-guidance').isVisible(),true);
        const emphasis=await page.locator('.session-user-prerequisite').evaluate(n=>[getComputedStyle(n).color,getComputedStyle(n).fontWeight]);
        assert.deepEqual(emphasis,await page.locator('#gatcha-session-user-notice').evaluate(n=>[getComputedStyle(n).color,getComputedStyle(n).fontWeight]));
      }
    }
    for(const view of ['search','discover','sources']){
      await page.locator(`[data-request-view="${view}"]`).click();
      const frame=await page.locator(`.request-${view}-view > .request-mode-panel:not([hidden])`).first().evaluate(n=>{
        const s=getComputedStyle(n);return [s.paddingTop,s.paddingLeft,s.paddingRight];
      });assert.deepEqual(frame,['0px','0px','0px']);
      const segment=await page.locator('#android-request-tabs > .request-mode-head').evaluate(head=>{
        const selected=head.querySelector('[aria-selected="true"]'),r=head.getBoundingClientRect(),b=selected.getBoundingClientRect(),s=getComputedStyle(selected);
        return {clipped:getComputedStyle(head).overflow,top:b.top+parseFloat(s.borderTopWidth)-r.top,bottom:r.bottom-b.bottom+parseFloat(s.borderBottomWidth)};
      });assert.equal(segment.clipped,'hidden');assert.ok(segment.top>=3.9&&segment.bottom>=3.9,'The painted fill stays inside the segmented track');
      await page.locator('#android-request-tabs [data-request-back]').click();
    }
    const quick=await page.locator('#request-quick-panel').evaluate(n=>{
      // From where its content begins: the panel itself reaches 4px further, for the ring of its fields.
      const panel=n.getBoundingClientRect(),room=getComputedStyle(n),first=n.querySelector('#requester-empty-button').getBoundingClientRect();
      return {left:first.x-panel.x-parseFloat(room.paddingLeft),top:first.y-panel.y-parseFloat(room.paddingTop),height:first.height,duplicate:!!n.querySelector('h3,.section-tag')};
    });
    assert.deepEqual(quick,{left:0,top:0,height:44,duplicate:false});
    await page.locator('#android-request-random').click();
    const random=await page.locator('#gatcha-panel').evaluate(n=>{
      const p=n.getBoundingClientRect(),title=n.querySelector('h2').getBoundingClientRect();const s=getComputedStyle(n.querySelector('h2'));return {position:[title.x-p.x,title.y-p.y],type:[s.fontSize,s.fontWeight,s.lineHeight,s.letterSpacing,s.fontFamily],subtitle:getComputedStyle(n.querySelector('.section-tag')).display};
    });
    assert.equal(random.subtitle,'block');
    assert.ok(random.position.every(v=>v>=0)&&Number.parseFloat(random.type[0])>=16, JSON.stringify(random));
    await go(page,'my');await page.locator('#android-open-settings').click();await settle(page);
    const settingsHead=page.locator('#host-workspace-settings > .settings-workspace-head');
    assert.equal(await settingsHead.count(),1,'Settings retains its own heading independently of Tools');
    assert.equal(await settingsHead.isVisible(),false);
    assert.equal(await page.locator('#android-page-heading #android-settings-back svg').isVisible(),true);
    // Settings has the title of the other pages, with a square Back before it.
    const heading=await page.locator('#android-page-heading').evaluate(n=>{
      const back=n.querySelector('#android-settings-back').getBoundingClientRect(),title=n.querySelector('#workspace-settings-heading').getBoundingClientRect(),subtitle=n.querySelector('.section-tag').getBoundingClientRect();
      return {back:[back.width,back.height,back.left-n.getBoundingClientRect().left],gap:title.left-back.right,title:title.top,below:subtitle.top>=title.bottom-1,center:Math.abs((back.top+back.bottom)/2-(title.top+subtitle.bottom)/2)};
    });
    assert.deepEqual(heading.back,[44,44,0]);assert.equal(heading.gap,12);assert.ok(heading.below&&heading.center<=1,JSON.stringify(heading));
    await page.locator('#android-settings-back').click();await settle(page);
    assert.equal(await page.locator('#android-my-title').evaluate(n=>n.getBoundingClientRect().top),heading.title,'My and Settings share the title axis');
  }
  await host.api('/api/session-users/add',{name:'Visible singer'});await go(page,'users');
  await page.locator('.session-user-badge').waitFor();assert.equal(await page.locator('.session-user-empty').count(),0);
  assert.equal(await page.evaluate(()=>phoneMedia.every(n=>n.isConnected)),true);
});

test('Android audience QR follows Host open/close over ordered envelopes without output buttons', {timeout:60000,skip:process.platform!=='linux'}, async t=>{
  const {page,host}=await open(t,chromium);const context=page.context();
  await context.addInitScript(()=>{
    const session={mode:'localDualScreen',phase:'active',generation:7,hostReady:true,controllerReady:true,playbackAuthority:'host',mediaRendererOwner:'host'};
    window.BilikaraNativePresentation={invoke:async()=>session,listen:async(name,handler)=>{if(name==='master-state')window.receiveMaster=handler;return()=>{};},isForeground:()=>true,reportOutput(){}};
  });
  const output=await context.newPage(),errors=[];output.on('pageerror',e=>errors.push(e.message));
  await output.goto(host.base+'/controller.html?presentationGeneration=7');await output.waitForFunction(()=>typeof receiveMaster==='function');
  let latest;await page.exposeFunction('relayToOutput',async envelope=>{latest=envelope;await output.evaluate(envelope=>receiveMaster({payload:envelope}),envelope);});
  await page.evaluate(()=>{
    window.BilikaraNativePresentation={invoke:async()=>({}),postMaster:envelope=>window.relayToOutput(envelope)};
    state.presentationSession={...state.presentationSession,mode:'localDualScreen',phase:'active',generation:7,hostReady:true,controllerReady:true};
    publishPresentationOutputState();
  });
  assert.equal(await output.locator('#controller-exit').isVisible(),false);
  assert.equal(await output.locator('#controller-remote-popover').isVisible(),false);
  await page.locator('#remote-mini-trigger').tap();
  await output.waitForFunction(()=>document.getElementById('controller-output-control').classList.contains('is-qr-pinned'));
  assert.equal(latest.payload.remoteMenuVisible,true);await output.locator('#controller-remote-popover').waitFor({state:'visible'});
  const stale={...latest,sequence:latest.sequence-1,payload:{...latest.payload,remoteMenuVisible:false}};
  await output.evaluate(envelope=>receiveMaster({payload:envelope}),stale);
  assert.equal(await output.locator('#controller-remote-popover').isVisible(),true,'Stale envelopes do not override the current QR state');
  await page.keyboard.press('Escape');await output.waitForFunction(()=>!document.getElementById('controller-output-control').classList.contains('is-qr-pinned'));
  await output.locator('#controller-remote-popover').waitFor({state:'hidden'});
  assert.equal(latest.payload.remoteMenuVisible,false);assert.deepEqual(errors,[]);
});

for(const engine of [chromium,webkit])test(`${engine.name()} Android My keeps its scroll frame, cache lines, login link and settings animation geometry`, {timeout:90000,skip:process.platform!=='linux'}, async t=>{
  const {page,host}=await open(t,engine);await go(page,'my');
  await page.evaluate(()=>{
    fetchState=async()=>{};state.eventSource?.close();
    state.data.bbdown.login={state:'waiting',logged_in:false,message:'请使用哔哩哔哩 App 扫码登录',login_url:'https://account.bilibili.com/fixture-login?key=synthetic',qr_image:'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxNjgiIGhlaWdodD0iMTY4Ij48cmVjdCB3aWR0aD0iMTY4IiBoZWlnaHQ9IjE2OCIgZmlsbD0id2hpdGUiLz48L3N2Zz4='};
    renderBBDownLogin(state.data.bbdown.login);
  });
  const login=await page.locator('#bbdown-login-panel').evaluate(n=>{
    const image=n.querySelector('img').getBoundingClientRect(),link=n.querySelector('a').getBoundingClientRect(),s=getComputedStyle(n);
    const message=n.querySelector('.bbdown-login-message').getBoundingClientRect();
    return {border:parseFloat(s.borderTopWidth),bg:s.backgroundColor,right:link.left>=image.right,
      aligned:Math.abs(message.left-link.left)<1,below:link.top>=message.bottom};
  });assert.deepEqual(login,{border:0,bg:'rgba(0, 0, 0, 0)',right:true,aligned:true,below:true});
  // A label tap only focuses a select: the 34px pill needs its own 44px target.
  const selectReach=selector=>page.locator(selector).evaluate(select=>{
    select.scrollIntoView({block:'center'});
    const {left,top,width}=select.parentElement.getBoundingClientRect(),x=left+width/2,pill=select.parentElement.offsetHeight;
    return pill===34&&[-4,pill+3].every(dy=>document.elementFromPoint(x,top+dy)===select);
  });
  for(const selector of ['#cache-quality-select','#default-audio-track'])assert.equal(await selectReach(selector),true,selector);
  for(const width of [320,393])for(const language of ['zh','en','ja']){
    await page.setViewportSize({width,height:736});await page.evaluate(language=>setLanguage(language),language);
    const bounds=await page.locator('.bbdown-login-qr').evaluate(n=>{
      const qr=n.querySelector('.bbdown-login-qr-code').getBoundingClientRect(),details=n.querySelector('.bbdown-login-qr-details').getBoundingClientRect();
      return {inside:details.top>=qr.top-1&&details.bottom<=qr.bottom+1,right:details.left>=qr.right,alternative:!n.querySelector('.bbdown-login-alternative').hidden};
    });assert.ok(bounds.inside&&bounds.right,JSON.stringify({width,language,bounds}));assert.equal(bounds.alternative,true);
    await page.evaluate(()=>renderCacheUsageDetail(t('service.cacheUsageDetail',{usage:'12.5 GB',count:9999})));
    const usage=await page.locator('#cache-usage-row').evaluate(row=>{
      const detail=row.querySelector('#cache-usage-detail'),side=row.querySelector('.cache-panel-side');
      const singleLines=[...detail.children].every(n=>{const range=document.createRange();range.selectNodeContents(n);return range.getClientRects().length===1;});
      const a=detail.getBoundingClientRect(),b=side.getBoundingClientRect(),r=row.getBoundingClientRect();
      return {singleLines,separate:a.right<=b.left,inside:a.left>=r.left&&b.right<=r.right+1,overflow:row.scrollWidth>row.clientWidth+1};
    });assert.deepEqual(usage,{singleLines:true,separate:true,inside:true,overflow:false},JSON.stringify({width,language,usage}));
    await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))));
    await openHostSettingControl(page,'cache-download-source-select');
    assert.ok(['stacked','inline'].includes(await page.locator('#cache-source-row').getAttribute('data-layout')));
    const source=await page.locator('#cache-source-row').evaluate(row=>{
      const [download,reset]=row.children,[a,b]=[download,reset].map(n=>n.getBoundingClientRect());
      const labels=[download,reset].map(n=>n.firstElementChild.getBoundingClientRect());
      const controls=[download.querySelector('.runtime-settings-select-shell'),reset.querySelector('.cache-hires-switch')].map(n=>n.getBoundingClientRect());
      const stacked=row.dataset.layout==='stacked';
      return {aligned:stacked?a.bottom<=b.top&&Math.abs(labels[0].left-labels[1].left)<1&&Math.abs(controls[0].right-controls[1].right)<1:
        Math.abs(labels[0].top-labels[1].top)<1&&Math.abs((controls[0].top+controls[0].bottom-controls[1].top-controls[1].bottom)/2)<1,
        separate:labels.every((r,i)=>stacked?r.right<=controls[i].left:r.bottom<=controls[i].top),targets:[a,b].every(r=>r.height>=44),overflow:row.scrollWidth>row.clientWidth+1};
    });
    assert.deepEqual(source,{aligned:true,separate:true,targets:true,overflow:false},JSON.stringify({width,language,source}));
    assert.equal(await selectReach('#cache-download-source-select'),true,JSON.stringify({width,language}));
    await page.locator('#android-settings-back').click();await settle(page);
  }
  await page.setViewportSize({width:393,height:736});await page.evaluate(()=>setLanguage('zh'));
  const lines=await page.locator('#cache-usage-detail').evaluate(n=>{const [size,count]=n.children;return {size:size.getBoundingClientRect().toJSON(),count:count.getBoundingClientRect().toJSON()};});
  assert.ok(lines.count.top>=lines.size.bottom,'Cached song count stays below bytes');
  let calls=0,release;const pending=new Promise(resolve=>{release=resolve;});t.after(()=>release());
  await page.exposeFunction('fixtureLoginOpen',()=>{calls++;return pending;});
  await page.evaluate(()=>{window.BilikaraAndroidPlatform={openLoginLink:url=>fixtureLoginOpen(url)}});
  await page.locator('#bbdown-login-link').click();await page.waitForFunction(()=>document.getElementById('bbdown-login-link').getAttribute('aria-busy')==='true');
  await page.locator('#bbdown-login-link').evaluate(n=>n.click());assert.equal(calls,1);release();
  await page.waitForFunction(()=>!document.getElementById('bbdown-login-link').hasAttribute('aria-busy'));
  assert.equal(new URL(page.url()).origin,host.base,'Opening login never navigates the Host WebView');
  const frame=await page.locator('#android-my-page').evaluate(n=>{
    const scroll=n.querySelector('.android-my-scroll');scroll.scrollTop=scroll.scrollHeight;
    const a=n.getBoundingClientRect(),b=scroll.getBoundingClientRect();return {top:b.top-a.top,left:b.left-a.left,right:a.right-b.right,bottom:a.bottom-b.bottom,scroll:scroll.scrollTop};
  });assert.ok(frame.scroll>0);assert.ok(Math.max(frame.top,frame.left,frame.right,frame.bottom)-Math.min(frame.top,frame.left,frame.right,frame.bottom)<1);
  for(const forward of [true,false]){
    const result=await page.evaluate(async forward=>{
      const outgoing=forward?document.getElementById('android-my-page'):document.getElementById('host-workspace-region');
      const previous=outgoing.getBoundingClientRect();document.getElementById(forward?'android-open-settings':'android-settings-back').click();
      const incoming=forward?document.getElementById('host-workspace-region'):document.getElementById('android-my-page');
      const nodes=document.querySelectorAll('#android-my-page,#host-workspace-region,.mobile-navigation-header');
      const animations=[...nodes].flatMap(node=>node.getAnimations()),duration=animations[0]?.effect.getTiming().duration;
      const tops=[],scrolls=[];
      // Sample the live animation at controlled offsets so a compositor frame
      // arriving late cannot skip the intermediate layouts under test.
      for(const animation of animations)animation.pause();
      if(animations.length)for(const time of [0,duration/2,duration-10]){
        for(const animation of animations)animation.currentTime=time;
        tops.push([outgoing.getBoundingClientRect().top,incoming.getBoundingClientRect().top]);
        scrolls.push(document.querySelector('.android-my-scroll').scrollTop);
      }
      const settled=Promise.allSettled(animations.map(animation=>animation.finished));
      for(const animation of animations)animation.finish();
      await settled;
      return {previous:previous.top,final:incoming.getBoundingClientRect().top,tops,scrolls};
    },forward);
    if(!forward)assert.ok(result.scrolls.every(value=>Math.abs(value-frame.scroll)<1),JSON.stringify(result.scrolls));
    assert.ok(result.tops.length>1);for(const [oldTop,newTop]of result.tops){assert.ok(Math.abs(oldTop-result.previous)<1,JSON.stringify(result));assert.ok(Math.abs(newTop-result.final)<1,JSON.stringify(result));}
  }
  assert.equal(await page.locator('.android-my-scroll').evaluate(n=>n.scrollTop),frame.scroll,'Settings return preserves My scroll position');
  for(const login of [{state:'failed',login_url:'https://account.bilibili.com/fixture'}, {state:'waiting',login_url:'https://account.bilibili.com.evil.test/'},{state:'logged_in',logged_in:true,login_url:'https://account.bilibili.com/fixture'}]){
    await page.evaluate(login=>renderBBDownLogin(login),login);assert.equal(await page.locator('#bbdown-login-link').isVisible(),false);
    assert.equal(await page.locator('#bbdown-login-link').getAttribute('href'),null);
  }
});

// Account sync adds a roster action (and a capacity status) above the form.
// Only the badge stage may take the spare height: the add action follows its
// field and the badges follow the form, with the tools resident below them.
test('phone and landscape Users keep the form, add action and badges together with account sync',{skip:!nativePhoneAvailable,timeout:120000},async t=>{
  const {page,host}=await open(t,chromium,{viewport:{width:360,height:740}});
  await host.api('/api/session-users/add',{name:'Second singer'});await go(page,'users');
  await page.locator('.session-user-badge').nth(1).waitFor();
  for(const viewport of [{width:360,height:740},{width:393,height:844},{width:412,height:915},{width:1180,height:820}]){
    await page.setViewportSize(viewport);await settle(page);
    for(const sync of ['off','roster','capacity']){
      // Toggle and measure in one task so a live snapshot cannot hide the roster in between.
      const g=await page.evaluate(sync=>{
        state.data.user_sync={...(state.data.user_sync||{}),enabled:sync!=='off',status:sync==='off'?'unconfigured':'ready',generation:1,singer_capacity_reached:sync==='capacity'};
        window.BilikaraUserSync.sync();
        const box=s=>{const n=document.querySelector(s);if(!n||!n.getClientRects().length)return null;const r=n.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,height:r.height};};
        return {layout:document.documentElement.dataset.hostLayout,panel:box('#session-users-panel'),roster:box('#user-sync-roster'),capacity:box('#user-sync-roster-capacity'),
          form:box('#session-user-form'),input:box('#session-user-input'),add:box('#session-user-form button'),badge:box('.session-user-badge'),tools:box('.session-user-tools')};
      },sync);
      const label=JSON.stringify({viewport,sync,g});
      assert.equal(Boolean(g.roster),sync!=='off',label);assert.equal(Boolean(g.capacity),sync==='capacity',label);
      if(viewport.width<1000){
        assert.equal(g.layout,'portrait',label);
        assert.ok(Math.abs((g.roster||g.form).top-g.panel.top)<=1,'the first visible control starts the unframed page: '+label);
        assert.ok(Math.abs(g.add.top-g.input.top)<1&&g.add.left-g.input.right>=8,'the phone form keeps its field and action on one row: '+label);
      }else assert.ok(Math.abs(g.add.top-g.input.top)<1,'the wide form keeps its field and action on one row: '+label);
      assert.ok(g.form.height<=g.add.bottom-g.input.top+1,'the form owns no spare height: '+label);
      assert.ok(g.badge.top-g.add.bottom>=8&&g.badge.top-g.add.bottom<=24,'the badges follow the form: '+label);
      if(g.roster){
        const above=g.capacity||g.roster;
        assert.ok(g.form.top-above.bottom>=8&&g.form.top-above.bottom<=12,'the form follows the sync rows: '+label);
        if(g.capacity)assert.ok(g.capacity.top-g.roster.bottom>=4&&g.capacity.top-g.roster.bottom<=8,label);
      }
      assert.ok(g.tools.top>=g.badge.bottom,'tools stay below the badges: '+label);
      assert.ok(g.panel.bottom-g.tools.bottom>=0&&g.panel.bottom-g.tools.bottom<=24,'tools stay resident at the panel bottom: '+label);
    }
  }
});

test('Android user tools fill the unframed page bottom and the dock highlight leaves its full touch slot intact',{timeout:60000,skip:process.platform!=='linux'},async t=>{
  const {page}=await open(t,chromium);await go(page,'users');
  const placement=await page.locator('#session-users-panel').evaluate(n=>{const r=n.getBoundingClientRect(),f=n.querySelector('.session-user-tools').getBoundingClientRect();return {bottom:r.bottom-f.bottom,right:r.right-f.right,dockGap:document.getElementById('android-host-dock').getBoundingClientRect().top-f.bottom};});
  assert.ok(placement.bottom>=0&&placement.bottom<=1,JSON.stringify(placement));assert.ok(Math.abs(placement.bottom-placement.right)<1);assert.ok(placement.dockGap>=12&&placement.dockGap<=16,'resident tools reclaim the former card padding without covering the dock: '+JSON.stringify(placement));
  for(const width of [320,393,650])for(const language of ['zh','en','ja']){
    await page.setViewportSize({width,height:736});await page.evaluate(language=>setLanguage(language),language);
    const geometry=await page.locator('#android-host-dock [aria-current]').evaluate(n=>{const p=getComputedStyle(n,'::before'),r=n.getBoundingClientRect();return {target:r.width,visible:parseFloat(p.width),height:r.height,fits:[...n.querySelectorAll('span')].filter(s=>getComputedStyle(s).display!=='none').every(s=>s.getBoundingClientRect().width<=parseFloat(p.width))};});
    assert.ok(geometry.target>=44&&geometry.height>=44);assert.ok(geometry.visible<=68&&geometry.visible<geometry.target);assert.equal(geometry.fits,true,JSON.stringify({width,language,geometry}));
  }
});

async function assertFittedBrowsePage(grid, viewport, selector, minimumRows=1) {
  await grid.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const cards = await grid.locator(selector).evaluateAll(nodes => nodes.map(n => {const r=n.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,height:r.height};}));
  const bounds=await viewport.boundingBox(),gap=await grid.evaluate(n=>parseFloat(getComputedStyle(n).rowGap)||0);
  const metrics=await viewport.evaluate(n=>({height:n.clientHeight,scrollHeight:n.scrollHeight,overflow:getComputedStyle(n).overflowY}));
  assert.ok(cards.length>0);
  const rows=new Set(cards.map(card=>Math.round(card.top))).size;
  assert.ok(rows>=minimumRows,'the phone song page retains at least three rows');
  const scrolls=metrics.scrollHeight>metrics.height+1;
  for(const card of cards) {
    assert.ok(card.top>=bounds.y-1&&card.bottom<=bounds.y+(scrolls?metrics.scrollHeight:bounds.height)+1,'every card fits its viewport or scrollable content');
    assert.ok(card.left>=bounds.x-1&&card.right<=bounds.x+bounds.width+1,'every card fits horizontally');
  }
  if(scrolls) {
    assert.equal(minimumRows,3,'only the approved minimum song rows use a short-screen scrollport');
    assert.equal(rows,3,'short screens scroll the minimum three rows, without fetching an unbounded list');
    assert.match(metrics.overflow,/auto|scroll/);
    await viewport.evaluate(n=>{n.scrollTop=n.scrollHeight;});
    const last=await grid.locator(selector).last().boundingBox();
    assert.ok(last.y>=bounds.y-1&&last.y+last.height<=bounds.y+bounds.height+1,'the last song row is fully reachable above the pager');
    await viewport.evaluate(n=>{n.scrollTop=0;});
  }
  assert.ok(Math.max(...cards.map(c=>c.bottom))+cards[0].height+gap>bounds.y+bounds.height-1,'another complete row must not fit below the page');
  return cards.length;
}

async function installTopSlotFixtures(page) {
  for(const name of ['folders','search'])await page.route(new RegExp('/api/local-videos/'+name+'(?:\\?|$)'),route=>route.fulfill({path:path.join(root,'tests/fixtures/local_videos',name+'.json')}));
  const items=Array.from({length:60},(_,i)=>({bvid:`BV${String(i+1).padStart(10,'0')}`,title:`Fixture song ${i+1}`,owner_name:'Fixture UP'}));
  const tags=Array.from({length:30},(_,i)=>({tag:`Artist ${i+1}`,count:60}));
  await page.route(/\/api\/(?:catalog\/search|gatcha\/search|d1\/(?:browse|category-browse)|gatcha\/(?:favlist\/)?browse)(?:\?|$)/,route=>{
    const url=new URL(route.request().url()),offset=Number(url.searchParams.get('offset')||0),limit=Number(url.searchParams.get('limit')||100);
    const uid=url.searchParams.get('uid')||'',folder=url.searchParams.get('folder_id')||'';
    return route.fulfill({json:{ok:true,data:{items:items.slice(offset,offset+limit),tags,
      owners:[{uid:'42',name:'Fixture UP',count:60}],folders:[{id:'42:7',folder_id:'7',title:'Fixture favorites',count:60}],
      selected_uid:uid,selected_folder_id:folder,query:url.searchParams.get('q')||'',matched_count:60,
      has_more:offset+limit<60,next_offset:Math.min(60,offset+limit)}}});
  });
}

for(const engine of [chromium,webkit]) for(const [client,width,height] of [
  ['desktop',1440,900],['desktop',700,800],['android',393,844],['android',844,393],
  ['android',1024,768],['android',1180,820],['remote',393,844],['remote',360,740],
]) test(`${engine.name()} ${client} ${width}x${height} Request TopSlots share bounds and first-card spacing`,{
  timeout:120000,
  // B2 step 5 (G9): 844x393 is re-enabled; the whole-panel scroll owner keeps every TopSlot assertion.
  skip:process.platform!=='linux',
},async t=>{
  const {page,host,quiet}=await open(t,engine,{platform:client==='desktop'?'desktop':'android',viewport:{width,height}});
  await installTopSlotFixtures(page);
  const remote=client==='remote';
  if(remote){
    // WebKit reports a request that is cut off by leaving the page as an error.
    await quiet.leave(host.base+'/remote');
    await page.waitForFunction(()=>typeof state!=='undefined'&&state.data?.session_user_entries?.length);
    await page.locator('#remote-identity-input').fill('TopSlot tester');
    await page.locator('#remote-identity-submit').click();
    await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  }else await openRequestWorkspace(page);
  await page.evaluate(()=>setLanguage('zh'));
  const activate=(view,mode)=>openRequestMode(page,remote,view,mode);
  const measurements=[];
  const sample=async(name,topSelector,cardSelector,{separateAlphabet=false,coverStrip=false}={})=>{
    await page.locator(cardSelector).first().waitFor({state:'visible'});
    await page.evaluate(async()=>{
      await document.fonts.ready;
      await Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished));
      window.scrollTo(0,0);
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    });
    const value=await page.evaluate(({topSelector,cardSelector})=>{
      const topNode=document.querySelector(topSelector),top=topNode.getBoundingClientRect(),card=document.querySelector(cardSelector).getBoundingClientRect();
      const alphabet=topNode.closest('.tag-browser')?.querySelector('.tag-browser-alphabet');
      const alphabetRect=alphabet?.getBoundingClientRect();
      return {x:top.x,y:top.y,width:top.width,height:top.height,gap:card.y-top.bottom,
        alphabet:alphabetRect?{height:alphabetRect.height,bottom:alphabetRect.bottom}:null,
        expectedGap:parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--request-top-content-gap'))};
    },{topSelector,cardSelector});
    if(separateAlphabet){
      assert.ok(value.alphabet?.height>0,'desktop alphabet navigation remains visible');
      assert.ok(value.alphabet.bottom<=value.y+1,'desktop alphabet remains above the contextual TopSlot in normal flow');
    }
    assert.ok(Math.abs(value.gap-value.expectedGap)<=1,JSON.stringify({name,...value}));
    for(const key of ['x','y','width','height'])if(measurements.length&&!(key==='y'&&separateAlphabet)&&!(key==='height'&&coverStrip))assert.ok(Math.abs(value[key]-measurements[0][key])<=1,JSON.stringify({name,key,value,reference:measurements[0]}));
    measurements.push({name,...value});
  };
  // The real desktop Host offers local videos, whose page takes the place of the library search.
  const localVideos=!remote&&await page.evaluate(()=>state.data?.capabilities?.local_videos===1);
  assert.equal(localVideos,client==='desktop');
  for(const mode of ['shared','local']){
    await activate('search',mode);
    const form=mode==='shared'?'#shared-search-form':'#search-form',grid=mode==='shared'?'#shared-search-results':'#search-results';
    await page.locator(form+' input').fill('Fixture');
    await page.locator(form+' button[type="submit"]').click();
    await sample(`search-${mode}`,form,mode==='local'&&localVideos?'.local-video-frame:not([hidden]) .local-video-card':grid+' .search-result-item');
  }
  await activate('discover','categories');
  const category=remote?'#remote-discover-categories-panel':'#request-discover-categories';
  await page.locator(category+' [data-category-browser-home] [data-category-id]').first().click();
  await page.locator(category+' .search-result-item').first().waitFor({state:'visible'});
  const phoneStrip=await page.evaluate(()=>document.documentElement.dataset.hostLayout==='portrait');
  const categoryHeight=remote?64:phoneStrip?44:width<=760?64:74;
  const categoryTab=await page.locator(category+' .category-browser-tab').first().boundingBox();
  assert.ok(Math.abs(categoryTab.height-categoryHeight)<=1,'category cover/text track preserves its approved platform height');
  if(client==='desktop')assert.notEqual(await page.locator(category+' .category-browser-tabs').evaluate(n=>getComputedStyle(n).scrollbarWidth),'none','desktop retains its horizontal scrollbar cue');
  await sample('category-results',category+' .browse-search-bar',category+' .search-result-item',{coverStrip:remote||!phoneStrip});
  // Approved desktop exception: the persistent alphabet is separate navigation,
  // excluded from TopSlot height and cross-page y comparisons. Its following
  // TopSlot still participates in the same lower-edge-to-first-card gap check.
  // Native/Remote contextual levels compare all four TopSlot bounds normally.
  for(const kind of ['name','artist']){
    await activate('discover',kind);
    const view=remote?`#remote-discover-${kind}-panel`:`#request-discover-${kind}`;
    await page.locator(view+' [data-letter="A"]').click();
    await sample(`${kind}-tags`,view+' .browse-search-bar',view+' .tag-browser-tag',{separateAlphabet:client==='desktop'});
    await page.locator(view+' .tag-browser-tag').first().click();
    await sample(`${kind}-results`,view+' .browse-search-bar',view+' .search-result-item',{separateAlphabet:client==='desktop'});
  }
  for(const mode of ['uids','favorites']){
    const favorite=mode==='favorites';
    await activate('sources',mode);
    const panel=remote?`#remote-sources-${mode}-panel`:`#request-sources-${mode}`;
    const grid=favorite?'#favlist-grid':remote?'#sources-follow-grid':'#follow-up-grid';
    const results=favorite?'#favlist-song-results':remote?'#sources-follow-results':'#follow-song-results';
    await sample(`${mode}-list`,panel+' .source-uid-form',grid+' .follow-up-button');
    if(!remote){
      const gap=await page.locator(panel).evaluate(n=>n.querySelector('.source-frame-footer').getBoundingClientRect().top-n.querySelector('.source-browse-scroll').getBoundingClientRect().bottom);
      assert.ok(Math.abs(gap-8)<=1,'Sources retain the approved 8px list-to-tools gap');
    }
    await page.locator(grid+' .follow-up-button').first().click();
    await sample(`${mode}-detail`,panel+' .browse-search-bar',results+' .search-result-item');
  }
});

for (const engine of [chromium, webkit]) test(`${engine.name()} Request search fills the frame and landscape tag navigation stays above content`, {timeout:120000,skip:process.platform!=='linux'}, async t=>{
  const {page}=await open(t,engine);
  const items=Array.from({length:60},(_,i)=>({bvid:`BV${String(i+1).padStart(10,'0')}`,title:`Song ${i+1}`,owner_name:'Fixture'}));
  await page.route('**/api/catalog/search?**',route=>route.fulfill({json:{ok:true,data:{items,matched_count:60,has_more:false}}}));
  await page.route('**/api/d1/browse?**',route=>route.fulfill({json:{ok:true,data:{tags:Array.from({length:30},(_,i)=>({tag:`Artist ${i+1}`,count:60})),items,matched_count:60,has_more:false}}}));
  await go(page,'request');
  await page.locator('[data-request-view="search"]').click();
  await page.locator('#shared-search-form input').fill('Fixture');
  await page.locator('#shared-search-form button[type="submit"]').click();
  await page.locator('#shared-search-results .search-result-item').first().waitFor();
  for (const [width,height] of [[393,844],[844,393],[1024,768],[1180,820]]) {
    await page.setViewportSize({width,height});
    await openRequestWorkspace(page);
    await page.locator('#shared-search-form input').waitFor({state:'visible'});
    for (const status of ['', 'Visible status']) for (const notice of [false,true]) {
      await page.locator('#request-search-shared').evaluate((panel,{status,notice})=>{
        panel.querySelector('.search-message').textContent=status;
        panel.querySelector('.request-session-user-notice')?.remove();
        panel.classList.toggle('has-request-session-user-notice',notice);
        if(notice){const n=document.createElement('p');n.className='request-session-user-notice';n.textContent='Visible singer notice';panel.querySelector('form').after(n);}
      },{status,notice});
      // F5: inserting the notice re-fits the pager (ResizeObserver) and may re-decide the short-landscape owner, and
      // the sheet may still be in its entry motion. Two frames can sample mid-change under parallel CI load, so wait
      // for idle pagers and finished sheet animations, then for three identical consecutive frames (bounded).
      const bounds=await page.locator('#request-search-shared').evaluate(async panel=>{
        const frame=()=>new Promise(resolve=>requestAnimationFrame(resolve));
        const sheet=panel.closest('#host-workspace-region')||panel;
        await Promise.allSettled(document.getAnimations().filter(a=>{const target=a.effect?.target;
          return a.effect?.getTiming().iterations!==Infinity&&target&&(sheet.contains(target)||target.contains(sheet));}).map(a=>a.finished));
        const read=()=>{
          const s=getComputedStyle(panel),r=panel.getBoundingClientRect(),frameBox=panel.querySelector('.android-result-frame').getBoundingClientRect();
          const status=panel.querySelector('.search-message').getBoundingClientRect();
          return {contentBottom:r.bottom-parseFloat(s.paddingBottom)-parseFloat(s.borderBottomWidth),frameBottom:frameBox.bottom,statusHeight:status.height};
        };
        let last=null,same=0,frames=0;
        for(;frames<60&&same<3;frames++){
          await frame();
          const busy=[...panel.querySelectorAll('.result-pager')].some(p=>p.getAttribute('aria-busy')==='true');
          const value=read(),key=JSON.stringify(value);
          same=!busy&&key===last?same+1:0;last=key;
        }
        return {...read(),stableFrames:frames};
      });
      assert.ok(Math.abs(bounds.frameBottom-bounds.contentBottom)<=1,JSON.stringify({width,height,status,notice,bounds}));
      if(!status)assert.equal(bounds.statusHeight,0,'empty status contributes neither a track nor a gap');
    }
  }
  await page.setViewportSize({width:393,height:844});
  await openRequestWorkspace(page);
  await page.locator('#android-request-tabs [data-request-back]').click();
  await page.locator('[data-request-view="discover"]').click();
  for(const kind of ['name','artist']) {
    await page.locator(`[data-discover-mode="${kind}"]`).click();await atRest(page);
    await page.locator(`#request-discover-${kind} [data-letter="A"]`).click();
    for(const [width,height] of [[393,844],[844,393],[1024,768],[1180,820]]) {
      await page.setViewportSize({width,height});
      await openRequestWorkspace(page);
      const view=page.locator(`#request-discover-${kind}`);
      await view.locator('[data-d1-browse-tags] button').first().waitFor();
      const top=await view.locator('.browse-search-bar').boundingBox(),grid=await view.locator('[data-d1-browse-tags]').boundingBox();
      assert.ok(top.y+top.height<=grid.y,JSON.stringify({kind,width,height,top,grid}));
    }
    await page.setViewportSize({width:393,height:844});
    await openRequestWorkspace(page);
  }
});

test('Android search and discovery use Remote result pages, swipe, exact jumps and query recovery',{timeout:90000,skip:process.platform!=='linux'},async t=>{
  const {page}=await open(t,chromium),requests=[];
  const items=Array.from({length:120},(_,i)=>({bvid:'BV'+String(i+1).padStart(10,'0'),title:`Fixture song ${i+1}`,owner_name:'Fixture',source_url:'https://www.bilibili.com/video/BV'+String(i+1).padStart(10,'0')}));
  await page.route('**/api/catalog/search?**',route=>{
    const q=new URL(route.request().url()),offset=Number(q.searchParams.get('offset')),limit=Number(q.searchParams.get('limit'));requests.push({offset,limit,q:q.searchParams.get('q')});
    return route.fulfill({json:{ok:true,data:{items:items.slice(offset,offset+limit),matched_count:items.length,has_more:offset+limit<items.length,next_offset:Math.min(items.length,offset+limit)}}});
  });
  await go(page,'request');await page.locator('[data-request-view="search"]').click();
  await page.locator('#shared-search-form input').fill('Fixture');await page.locator('#shared-search-form button[type="submit"]').click();
  const frame=page.locator('#request-search-shared .android-result-frame'),pager=frame.locator('.result-pager'),results=page.locator('#shared-search-results');
  await page.waitForFunction(()=>!document.getElementById('shared-search-button').disabled);
  const pageSize=await assertFittedBrowsePage(results,frame.locator('.result-page-viewport'),'.search-result-item',3);assert.equal(await pager.locator('[data-page-input]').inputValue(),'1');
  assert.equal(await results.locator('.search-result-title').first().textContent(),'Fixture song 1');
  const cdp=await page.context().newCDPSession(page);t.after(()=>cdp.detach().catch(()=>{}));
  const swipe=async locator=>{const r=await locator.boundingBox(),y=r.y+Math.min(40,r.height/2),x=r.x+r.width*.8;
    await cdp.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x,y}]});
    for(const fraction of [.15,.35,.6])await cdp.send('Input.dispatchTouchEvent',{type:'touchMove',touchPoints:[{x:x-r.width*fraction,y:y+2}]});
    await cdp.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});};
  await swipe(frame.locator('.result-page-viewport'));await page.waitForFunction(()=>document.querySelector('#request-search-shared [data-page-input]').value==='2');
  assert.equal(await results.locator('.search-result-title').first().textContent(),`Fixture song ${pageSize+1}`);
  const lastPage=Math.ceil(items.length/pageSize),lastOffset=(lastPage-1)*pageSize;
  await pager.locator('[data-page-action="last"]').click();await page.waitForFunction(last=>document.querySelector('#request-search-shared [data-page-input]').value===String(last),lastPage);
  assert.equal(await results.locator('.search-result-title').first().textContent(),`Fixture song ${lastOffset+1}`);assert.ok(requests.some(r=>r.offset<=lastOffset&&r.offset+r.limit>lastOffset),'the exact last page is covered by an actual direct or prefetched read');
  const viewport=await frame.locator('.result-page-viewport').boundingBox(),footer=await pager.boundingBox();assert.ok(footer.y>=viewport.y+viewport.height-1);assert.ok(footer.y+footer.height<=(await page.locator('#android-host-dock').boundingBox()).y,'Page controls stay above phone navigation');
  await page.locator('#shared-search-form input').fill('Recovery');await page.locator('#shared-search-form button[type="submit"]').click();
  await page.waitForFunction(()=>!document.getElementById('shared-search-button').disabled);assert.equal(await pager.locator('[data-page-input]').inputValue(),'1');
  await page.locator('#android-request-tabs [data-request-back]').click();await page.locator('[data-request-view="discover"]').click();
  const tags=Array.from({length:25},(_,i)=>({tag:`Artist ${i+1}`,count:120}));
  await page.route('**/api/d1/browse?**',route=>{
    const q=new URL(route.request().url()),tag=q.searchParams.get('tag'),offset=Number(q.searchParams.get('offset')||0),limit=Number(q.searchParams.get('limit')||100);
    return route.fulfill({json:{ok:true,data:{tags:tag?[]:tags,items:tag?items.slice(offset,offset+limit):[],matched_count:tag?120:25,has_more:tag&&offset+limit<120,next_offset:Math.min(120,offset+limit)}}});
  });
  await page.locator('[data-discover-mode="artist"]').click();await atRest(page);await page.locator('#request-discover-artist [data-letter="A"]').click();
  const tagGrid=page.locator('#request-discover-artist [data-d1-browse-tags]');await tagGrid.locator('button').first().waitFor();
  const tagsFrame=tagGrid.locator('..').locator('..'),tagPageSize=await assertFittedBrowsePage(tagGrid,tagsFrame.locator('.result-page-viewport'),'button');
  await tagsFrame.locator('[data-page-action="next"]').click();assert.equal(await tagGrid.locator('button').first().getAttribute('data-tag'),`Artist ${tagPageSize+1}`);
  await tagGrid.locator('button').first().click();const songs=page.locator('#request-discover-artist [data-d1-browse-results]');await songs.locator('.search-result-item').first().waitFor();await assertFittedBrowsePage(songs,songs.locator('..'),'.search-result-item',3);
  await page.locator('#request-discover-artist [data-d1-browse-back]').click();assert.equal(await songs.locator('..').locator('..').isVisible(),false,'Returning to tags hides the old result footer too');
});


for(const engine of [chromium,webkit])test(`${engine.name()} Android stage uses shared complete-title wrapping and marquee modes`,{timeout:90000,skip:process.platform!=='linux'},async t=>{
  const {page}=await open(t,engine);await go(page,'playback');
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};});
  const title=page.locator('#current-title');
  const inspect=n=>{const text=n.querySelector('#current-title-text'),s=getComputedStyle(text),r=n.getBoundingClientRect();return {
    two:n.classList.contains('is-two-line'),scrolling:n.classList.contains('is-scrolling'),loop:n.classList.contains('is-text-marquee-loop'),
    animation:s.animationName,width:n.clientWidth,natural:text.scrollWidth,height:r.height,line:parseFloat(s.lineHeight),
    copies:n.querySelectorAll('.text-marquee-copy').length,text:text.textContent,
  };};
  for(const width of [320,393]){
    await page.setViewportSize({width,height:850});
    const samples=await page.evaluate(()=>{
      BilikaraTextMarquee.reset(elements.currentTitle,elements.currentTitleText);
      elements.currentTitleText.textContent='短标题';measurePersistentStage();
      const s=getComputedStyle(elements.currentTitleText),c=document.createElement('canvas').getContext('2d');
      c.font=`${s.fontWeight} ${s.fontSize} ${s.fontFamily}`;
      const w=elements.currentTitle.clientWidth;
      return {two:'春'.repeat(Math.floor(w*1.35/c.measureText('春').width)),
        small:Array(3).fill('W'.repeat(Math.max(1,Math.floor(w*.58/c.measureText('W').width)))).join(' '),
        long:'很长的歌曲标题 gypqj '.repeat(40)};
    });
    for(const [mode,text] of Object.entries(samples)){
      await page.evaluate(text=>{elements.currentTitleText.textContent=text;measurePersistentStage();},text);
      const result=await title.evaluate(inspect);assert.equal(result.text,text);
      if(mode==='two'){
        assert.equal(result.two,true,JSON.stringify(result));assert.equal(result.scrolling,false);assert.equal(result.copies,0);
        assert.ok(result.height>=result.line*2-1&&result.height<=result.line*2+8,JSON.stringify(result));
      }else{
        assert.equal(result.two,false,JSON.stringify(result));assert.equal(result.scrolling,true);
        assert.equal(result.loop,mode==='long');assert.equal(result.copies,mode==='long'?1:0);
        assert.equal(result.animation,mode==='long'?'text-marquee-loop':'host-current-title-marquee');
        assert.ok(result.height<result.line*2,JSON.stringify(result));
        if(mode==='small')assert.ok(result.natural>result.width&&result.natural<result.width*2,JSON.stringify(result));
      }
      if(process.env.BILIKARA_ANDROID_UI_SCREENSHOTS&&engine===chromium){
        const out=path.resolve(process.env.BILIKARA_ANDROID_UI_SCREENSHOTS);mkdirSync(out,{recursive:true});
        await page.screenshot({animations:'disabled',path:path.join(out,`android-${width}-${mode}.png`)});
      }
    }
    const full=page.locator('#player-fullscreen-button');
    assert.deepEqual(await full.evaluate(n=>{const s=getComputedStyle(n),r=n.getBoundingClientRect();return {width:r.width,height:r.height,radius:s.borderRadius};}),{width:44,height:44,radius:'14px'});
    assert.equal(await page.locator('#player-fullscreen-label').isVisible(),false);
    assert.equal(await full.locator('.fullscreen-enter-icon').isVisible(),true);
    assert.ok(await full.getAttribute('aria-label'));
    await page.emulateMedia({reducedMotion:'reduce'});
    assert.equal(await title.evaluate(n=>getComputedStyle(n.firstElementChild).animationName),'none');
    await page.evaluate(()=>{elements.currentTitleText.textContent='短标题';measurePersistentStage();});
    assert.equal(await title.locator('.text-marquee-copy').count(),0);
    await page.emulateMedia({reducedMotion:'no-preference'});
  }
  assert.equal(await page.evaluate(()=>phoneMedia.every(n=>n.isConnected)),true);
});


for(const engine of [chromium,webkit])test(`${engine.name()} Android fullscreen icon shares held hints without activating on release`,{timeout:60000,skip:process.platform!=='linux'},async t=>{
  const {page}=await open(t,engine);await go(page,'playback');
  await page.evaluate(()=>{
    state.eventSource?.close();fetchState=async()=>{};
    state.data.current_item={id:'hint-fixture',display_title:'全屏按钮说明',cache_status:'pending'};
    window.phoneFullscreenTaps=0;togglePlayerFullscreen=async()=>{phoneFullscreenTaps++;};
    renderPlayerFullscreenButton();
  });
  const full=page.locator('#player-fullscreen-button');assert.equal(await full.isEnabled(),true);
  const box=await full.boundingBox(),x=box.x+box.width/2,y=box.y+box.height/2;
  await page.mouse.move(x,y);await page.mouse.down();
  const bubble=page.locator('.playback-control-hint.is-visible');await bubble.waitFor();
  assert.equal(await bubble.textContent(),await full.getAttribute('aria-label'));
  assert.deepEqual(await bubble.evaluate(n=>{const s=getComputedStyle(n);return [s.fontSize,s.fontWeight,s.borderRadius];}),['14px','400','12px']);
  assert.ok((await full.getAttribute('aria-describedby')).includes(await bubble.getAttribute('id')));
  assert.equal(await bubble.evaluate(n=>{const r=n.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight;}),true);
  if(process.env.BILIKARA_ANDROID_UI_SCREENSHOTS&&engine===chromium){
    const out=path.resolve(process.env.BILIKARA_ANDROID_UI_SCREENSHOTS);mkdirSync(out,{recursive:true});
    await page.screenshot({animations:'disabled',path:path.join(out,'android-fullscreen-held-hint.png')});
  }
  await page.mouse.up();await page.locator('.playback-control-hint.is-visible').waitFor({state:'hidden'});
  assert.equal(await page.evaluate(()=>phoneFullscreenTaps),0,'Releasing a held hint must not toggle fullscreen');
  await full.click();assert.equal(await page.evaluate(()=>phoneFullscreenTaps),1,'A fresh deliberate tap still works');
  await full.focus();await page.keyboard.press('Enter');assert.equal(await page.evaluate(()=>phoneFullscreenTaps),2,'Keyboard activation stays available');
});

for(const engine of [chromium,webkit])for(const platform of ['android','ios'])test(`${engine.name()} ${platform} compact queue menu and page-wide request detail backdrop`,{timeout:90000,skip:process.platform!=='linux'},async t=>{
  const {page}=await open(t,engine);
  await page.evaluate(platform=>{fetchState=async()=>{};state.eventSource?.close();document.documentElement.dataset.hostPlatform=platform;state.data.playlist=[{id:'surface-song',display_title:'浮层测试歌曲',requester_name:'Fixture singer',cache_status:'pending'}];state.listView='queue';render();},platform);
  await go(page,'queue');
  await page.locator('.song-actions-wrap .menu-toggle').first().click();
  const menu=page.locator('.song-actions.menu-content:visible').first();
  await menu.evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
  for(const width of [320,393])for(const language of ['zh','en','ja']){
    await page.setViewportSize({width,height:736});await page.evaluate(language=>setLanguage(language),language);
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    const geometry=await menu.evaluate(n=>{
      const r=n.getBoundingClientRect(),buttons=[...n.querySelectorAll('button')].map(b=>b.getBoundingClientRect());
      return {rect:r.toJSON(),height:r.height,inside:r.left>=0&&r.right<=innerWidth,heights:buttons.map(b=>b.height),touches:[...n.querySelectorAll('button')].every(b=>{const r=b.getBoundingClientRect(),s=getComputedStyle(b,'::before');return r.width-parseFloat(s.left)-parseFloat(s.right)>=44&&r.height-parseFloat(s.top)-parseFloat(s.bottom)>=44;}),gaps:buttons.slice(1).filter((b,i)=>Math.abs(b.top-buttons[i].top)<1).map(b=>b.left-buttons[buttons.indexOf(b)-1].right),fits:[...n.querySelectorAll('button')].every(b=>{const r=b.getBoundingClientRect(),range=document.createRange();range.selectNodeContents(b);return [...range.getClientRects()].every(text=>text.top>=r.top-1&&text.bottom<=r.bottom+1&&text.left>=r.left-1&&text.right<=r.right+1);})};
    });
    assert.ok(geometry.height<=94&&geometry.inside&&geometry.fits&&geometry.touches,JSON.stringify(geometry));
    assert.ok(geometry.heights.every(h=>h===36)&&geometry.gaps.every(g=>Math.abs(g-8)<1),JSON.stringify(geometry));
  }
  await page.evaluate(()=>setLanguage('zh'));
  await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
  const rowMenuGeometry=n=>{
    const r=n.getBoundingClientRect(),trigger=n.closest('.song-item,.history-item').querySelector('.menu-toggle').getBoundingClientRect(),s=getComputedStyle(n);
    const containingBlocks=[];
    for(let p=n.parentElement;p;p=p.parentElement){const s=getComputedStyle(p);if(s.transform!=='none'||s.filter!=='none'||(s.backdropFilter&&s.backdropFilter!=='none')||/layout|paint|strict|content/.test(s.contain)||/transform|filter|contain/.test(s.willChange))containingBlocks.push({id:p.id,classes:p.className,transform:s.transform,filter:s.filter,backdrop:s.backdropFilter,contain:s.contain,willChange:s.willChange});}
    return {centerDelta:(r.top+r.bottom-trigger.top-trigger.bottom)/2,radius:s.borderRadius,padding:s.padding,gap:s.gap,shadow:s.boxShadow,
      containingBlocks,actions:[...n.querySelectorAll('button')].map(b=>{const r=b.getBoundingClientRect(),s=getComputedStyle(b);return {height:r.height,font:s.fontSize,radius:s.borderRadius};})};
  };
  const queueGeometry=await menu.evaluate(rowMenuGeometry);
  const menuEvidence=process.env.BILIKARA_MOBILE_SURFACES_EVIDENCE;
  if(menuEvidence){mkdirSync(menuEvidence,{recursive:true});writeFileSync(path.join(menuEvidence,`menu-anchor-${platform}-${engine.name()}.json`),JSON.stringify({queue:queueGeometry},null,2));}
  assert.ok(Math.abs(queueGeometry.centerDelta)<1,'queue menu uses the ellipsis center axis: '+JSON.stringify(queueGeometry));
  for(const theme of ['dark','blue','light']){
    await page.evaluate(theme=>applyTheme(theme),theme);
    assert.equal(await menu.evaluate(n=>{const r=n.getBoundingClientRect();return r.left>=12&&r.right<=innerWidth-12&&r.top>=12&&r.bottom<=document.getElementById('android-host-dock').getBoundingClientRect().top-12;}),true,'all themes keep the menu inside the screen and above the dock');
    if(menuEvidence){
      await page.evaluate(()=>Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished)));
      await page.screenshot({path:path.join(menuEvidence,`queue-menu-${platform}-${engine.name()}-${theme}.png`)});
    }
  }
  assert.equal(await menu.evaluate(n=>getComputedStyle(n).boxShadow),await menu.evaluate(n=>{const probe=document.createElement('div');probe.style.boxShadow='var(--anchored-menu-shadow)';n.append(probe);const value=getComputedStyle(probe).boxShadow;probe.remove();return value;}));
  const evidence=process.env.BILIKARA_MOBILE_SURFACES_EVIDENCE;
  if(evidence){mkdirSync(evidence,{recursive:true});await page.evaluate(()=>Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished)));await page.screenshot({path:path.join(evidence,`queue-${platform}-${engine.name()}.png`)});}
  const closing=await page.evaluate(()=>{
    const menu=document.querySelector('.song-actions.menu-content'),toggle=document.querySelector('.song-actions-wrap .menu-toggle');
    window.originalRowMenu=menu;toggle.click();
    return {hidden:menu.classList.contains('hidden'),inert:menu.inert,animation:menu.getAnimations().length,expanded:toggle.getAttribute('aria-expanded')};
  });
  assert.deepEqual(closing,{hidden:false,inert:true,animation:1,expanded:'false'},'closing retains its node and geometry while blocking actions');
  await page.evaluate(()=>document.querySelector('.song-actions-wrap .menu-toggle').click());
  await menu.evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
  assert.equal(await menu.evaluate(n=>n===originalRowMenu&&!n.inert&&!n.classList.contains('hidden')),true,'rapid reopening retires the closing callback');
  await page.keyboard.press('Escape');await menu.waitFor({state:'hidden'});
  await page.evaluate(()=>{
    const item={id:'axis-current',display_title:'歌曲标题',requester_name:'Fixture singer',cache_status:'ready'};
    renderQueueCurrent(item);
  });
  const axis=await page.evaluate(()=>{
    const r=s=>document.querySelector(s).getBoundingClientRect();
    return {badges:[r('.queue-current-progress-badge').width,r('.song-progress-badge').width],titles:[r('.queue-current-title').left,r('.song-title').left],requesters:[r('.queue-current-requester').left,r('.song-requester').left],pill:r('.song-requester').height,more:r('.song-actions-wrap .menu-toggle').height};
  });
  assert.deepEqual(axis.badges,[48,48]);assert.ok(Math.abs(axis.titles[0]-axis.titles[1])<1&&Math.abs(axis.requesters[0]-axis.requesters[1])<1,JSON.stringify(axis));
  assert.equal(axis.pill,26);assert.equal(axis.more,28);
  const rowInsets=await page.evaluate(()=>[...document.querySelectorAll('.queue-current,.song-item')].filter(n=>n.getClientRects().length).map(n=>{
    // The first song has no padding of its own: the gap below the current song counts.
    const card=n.getBoundingClientRect(),title=n.querySelector('.queue-current-title,.song-title').getBoundingClientRect();
    const above=n.matches('.song-item:first-child')?document.querySelector('.queue-current').getBoundingClientRect().bottom:card.top;
    const last=[...n.querySelectorAll('.queue-current-requester,.queue-current-actions,.song-meta-row')].filter(x=>x.getClientRects().length).map(x=>x.getBoundingClientRect().bottom);
    return {top:title.top-above,bottom:card.bottom-Math.max(...last)};
  }));
  assert.ok(rowInsets.length>=2&&rowInsets.every(r=>Math.abs(r.top-r.bottom)<=1),JSON.stringify(rowInsets));
  if(evidence)await page.screenshot({path:path.join(evidence,`queue-cards-${platform}-${engine.name()}.png`)});
  await page.evaluate(()=>{state.data.history=['BV17x411w7KC','BV1yyjzzCEQn'].map((bvid,index)=>({display_title:'历史歌曲',requester_name:'Fixture singer',requested_at:1700000000-index,request_count:1,original_url:`https://www.bilibili.com/video/${bvid}`}));render();});
  await page.locator('[data-android-workspace="history"]').click();
  // Pressed while the page still slides in, the menu opens at its button and not beside it.
  const hurried=await page.evaluate(async()=>{
    const frame=()=>new Promise(requestAnimationFrame),toggle=document.querySelector('.history-actions-wrap .menu-toggle'),menu=document.querySelector('.history-actions.menu-content');
    await frame();await frame();
    const sliding=getComputedStyle(document.getElementById('host-workspace-history')).transform!=='none';toggle.click();
    const at=()=>{const m=menu.getBoundingClientRect(),t=toggle.getBoundingClientRect();return Math.abs(m.top+m.bottom-t.top-t.bottom)/2;};
    const off=[at()];for(let i=0;i<3;i+=1){await frame();off.push(at());}
    return {sliding,off};
  });
  assert.ok(hurried.sliding&&hurried.off.every(value=>value<1),JSON.stringify(hurried));
  await page.keyboard.press('Escape');await settle(page);
  // The second row: above the first the gap below the tabs takes the place of its padding.
  assert.equal(await page.locator('.history-item').first().evaluate(n=>getComputedStyle(n).paddingTop),'0px');
  const insets=await page.locator('.history-item').nth(1).evaluate(n=>{
    const card=n.getBoundingClientRect(),title=n.querySelector('.history-title').getBoundingClientRect(),meta=n.querySelector('.history-meta-row').getBoundingClientRect();
    return {top:title.top-card.top,bottom:card.bottom-meta.bottom,trigger:n.querySelector('.menu-toggle').getBoundingClientRect().height};
  });
  assert.ok(Math.abs(insets.top-insets.bottom)<1,JSON.stringify(insets));assert.equal(insets.trigger,28);
  const historyToggle=page.locator('.history-actions-wrap .menu-toggle').first();await historyToggle.click();
  const historyMenu=page.locator('.history-actions.menu-content').first();
  await historyMenu.evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
  const historyGeometry=await historyMenu.evaluate(rowMenuGeometry);
  if(menuEvidence)writeFileSync(path.join(menuEvidence,`menu-anchor-${platform}-${engine.name()}.json`),JSON.stringify({queue:queueGeometry,history:historyGeometry},null,2));
  assert.ok(Math.abs(historyGeometry.centerDelta)<1,'history menu uses the same center axis: '+JSON.stringify(historyGeometry));
  for(const key of ['radius','padding','gap','shadow'])assert.equal(historyGeometry[key],queueGeometry[key],'queue/history share their '+key);
  assert.ok([...queueGeometry.actions,...historyGeometry.actions].every(a=>a.height===36&&a.font==='14px'),'both menus share their action surface and typography');
  assert.equal(await historyMenu.evaluate(n=>getComputedStyle(n).gap),'8px');
  assert.equal(await historyMenu.evaluate(n=>[...n.querySelectorAll('button')].every(b=>{const s=getComputedStyle(b,'::before');return b.offsetWidth-parseFloat(s.left)-parseFloat(s.right)>=44&&b.offsetHeight-parseFloat(s.top)-parseFloat(s.bottom)>=44;})),true,'history actions keep the same full hit targets');
  if(evidence)await page.screenshot({path:path.join(evidence,`history-open-${platform}-${engine.name()}.png`)});
  const historyClosing=await page.evaluate(()=>{const n=document.querySelector('.history-actions.menu-content');document.querySelector('.history-actions-wrap .menu-toggle').click();return !n.classList.contains('hidden')&&n.inert&&n.getAnimations().length===1;});assert.equal(historyClosing,true);
  await historyMenu.waitFor({state:'hidden'});
  if(evidence)await page.screenshot({path:path.join(evidence,`history-${platform}-${engine.name()}.png`)});
  await page.emulateMedia({reducedMotion:'reduce'});await historyToggle.click();
  assert.equal(await historyMenu.evaluate(n=>n.getAnimations().length),0);
  await historyToggle.click();assert.equal(await historyMenu.evaluate(n=>n.classList.contains('hidden')),true);
  await page.emulateMedia({reducedMotion:'no-preference'});
  // Real overflowing lists exercise fixed menus escaping their clipping ancestor,
  // following scroll, and clamping above the dock on a short phone viewport.
  await page.setViewportSize({width:320,height:568});
  await page.evaluate(()=>{
    state.data.playlist=Array.from({length:12},(_,i)=>({id:`menu-scroll-${i}`,display_title:`排队歌曲 ${i}`,requester_name:'Fixture singer',cache_status:'pending'}));
    state.data.history=Array.from({length:24},(_,i)=>({display_title:`历史歌曲 ${i}`,requester_name:'Fixture singer',requested_at:1700000000+i,request_count:1,original_url:`https://www.bilibili.com/video/BV17x411w7KC?p=${i+1}`}));
    render();
  });
  for(const kind of ['queue','history']){
    await go(page,'queue');
    await page.locator(`[data-android-workspace="${kind}"]`).click();await settle(page);
    const list=page.locator(kind==='queue'?'#playlist':'#history-list');
    const toggle=list.locator('.menu-toggle').nth(5);
    await toggle.evaluate(n=>{
      const list=n.closest('.playlist,.history-list'),r=n.getBoundingClientRect(),p=list.getBoundingClientRect(),dock=document.getElementById('android-host-dock').getBoundingClientRect();
      list.scrollTop+=(r.top+r.bottom)/2-(p.top+Math.min(p.bottom,dock.top))/2;
    });await toggle.focus();await page.keyboard.press('Enter');
    const popup=list.locator('.menu-content:not(.hidden)').first();
    await settledAnimations(popup);
    const before=await popup.boundingBox();
    const triggerBefore=await toggle.boundingBox();
    const scrollBefore=await list.evaluate(n=>({top:n.scrollTop,range:n.scrollHeight-n.clientHeight,count:n.children.length}));
    assert.ok(scrollBefore.range>48,'the fixture must overflow the expanded viewport before testing scroll-follow');
    await list.evaluate(n=>{n.scrollTop+=24;});
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    const after=await popup.boundingBox();
    assert.ok(Math.abs(before.y-after.y-24)<1,'the open menu follows its row when the list scrolls: '+JSON.stringify({kind,before,after,triggerBefore,triggerAfter:await toggle.boundingBox(),port:await list.boundingBox(),scrollBefore,scrollAfter:await list.evaluate(n=>n.scrollTop)}));
    assert.ok(Math.abs((await popup.evaluate(rowMenuGeometry)).centerDelta)<1,'the scrolled menu retains the shared center axis');
    assert.equal(await popup.evaluate(n=>[...n.querySelectorAll('button')].every(b=>{const r=b.getBoundingClientRect();return b.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));})),true,'list overflow does not clip menu action hit targets');
    await page.keyboard.press('Escape');await popup.waitFor({state:'hidden'});
    assert.equal(await toggle.evaluate(n=>n===document.activeElement),true,'Escape restores focus to the trigger');
    await list.evaluate(n=>{n.scrollTop=n.scrollHeight;});
    const lastTarget=await list.locator('.menu-toggle').last().evaluate(n=>{
      const r=n.getBoundingClientRect(),list=n.closest('.playlist,.history-list'),s=getComputedStyle(list),dock=document.getElementById('android-host-dock').getBoundingClientRect();
      return {hit:n.contains(document.elementFromPoint((r.left+r.right)/2,(r.top+r.bottom)/2)),top:r.top,bottom:r.bottom,dock:dock.top,
        padding:s.paddingBottom,scroll:list.scrollTop,range:list.scrollHeight-list.clientHeight};
    });
    assert.equal(lastTarget.hit,true,kind+' final trigger stays above the dock: '+JSON.stringify(lastTarget));
    await list.locator('.menu-toggle').last().click();
    const lastMenu=list.locator('.menu-content:not(.hidden)').last();
    await lastMenu.evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
    assert.equal(await lastMenu.evaluate(n=>{const r=n.getBoundingClientRect(),dock=document.getElementById('android-host-dock').getBoundingClientRect();return r.left>=12&&r.right<=innerWidth-12&&r.top>=12&&r.bottom<=dock.top-12+.5&&[...n.querySelectorAll('button')].every(b=>{const r=b.getBoundingClientRect();return b.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));});}),true,'all commands on the final row remain visible and actionable above the dock');
    if(evidence)await page.screenshot({path:path.join(evidence,`${kind}-short-bottom-${platform}-${engine.name()}.png`)});
    await page.keyboard.press('Escape');await lastMenu.waitFor({state:'hidden'});
  }
  await page.keyboard.press('Escape');await go(page,'request');
  await page.evaluate(()=>{initSearchDetailController();searchDetailController.open({title:'整页遮罩测试',url:'https://www.bilibili.com/video/BV1xx411c7mD',bvid:'BV1xx411c7mD',owner_name:'示例作者'});});
  const detail=page.locator('.song-detail-view:not(.hidden)');
  assert.deepEqual(await detail.evaluate(n=>{const r=n.getBoundingClientRect(),b=n.querySelector('.song-detail-backdrop').getBoundingClientRect();return [n.parentElement===document.body,r.x,r.y,r.width===innerWidth,r.height===innerHeight,b.width===innerWidth,b.height===innerHeight];}),[true,0,0,true,true,true,true]);
  assert.equal(await detail.getAttribute('role'),'dialog');assert.equal(await detail.getAttribute('aria-modal'),'true');
  assert.equal(await detail.getAttribute('aria-labelledby'),await detail.locator('.song-detail-title').getAttribute('id'));
  await detail.locator('[data-song-detail-close]').focus();await page.keyboard.press('Shift+Tab');
  assert.equal(await detail.locator('[data-song-detail-next]').evaluate(n=>n===document.activeElement),true);
  await page.keyboard.press('Tab');assert.equal(await detail.locator('[data-song-detail-close]').evaluate(n=>n===document.activeElement),true);
  if(evidence){await page.evaluate(()=>Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished)));await page.screenshot({path:path.join(evidence,`detail-${platform}-${engine.name()}.png`)});}
  await page.locator('[data-song-detail-close]').click();await detail.waitFor({state:'hidden'});
  await page.evaluate(()=>{document.documentElement.dataset.hostPlatform='desktop';searchDetailController.open({title:'Desktop contextual detail',url:'https://www.bilibili.com/video/BV1xx411c7mD'});});
  assert.equal(await detail.evaluate(n=>n.parentElement===elements.requestWorkspace),true,'desktop retains its contextual detail parent');
  assert.equal(await detail.getAttribute('aria-modal'),'false');
});

// A returning Host restarts the same program after continuing its session. The
// first snapshot looks like a newly observed song, so the ordinary advance
// countdown used to start it automatically from the beginning. A real Host
// restart also gives the continued queue item a new incarnation.
const playerView = page => page.evaluate(()=>{
  const session=state.hostPlaybackSession;
  return {phase:session?.phase,intent:session?.logicalPlayIntent,shouldPlay:state.localShouldBePlaying,
    paused:Boolean(session?.video?.paused&&session?.audio?.paused),time:session?.video?.currentTime,item:state.data.current_item?.id,
    hold:state.remoteModePausedItem,restore:session?.playbackRestore||null,deferred:state.remoteModeDeferredTransition,
    countdown:Boolean(state.pendingSongTransitionOverlayData)||hasLocalAdvanceDelayOverlay()};
});
async function outlastAdvanceCountdown(page) {
  const seconds = await page.evaluate(()=>manualTransitionOverlaySeconds(state.data));
  assert.ok(seconds>0,'the fixture keeps the ordinary advance countdown enabled');
  await page.waitForTimeout(seconds*1000+2000);
}
async function assertReturnHeldPaused(page, host, beforePage, at) {
  await page.waitForFunction(()=>modeActions.some(([action])=>action==='complete-remote-return'));
  await page.waitForFunction(at=>state.hostPlaybackSession?.phase==='paused'
    && Math.abs(state.hostPlaybackSession.video.currentTime-at)<0.05,at,{timeout:15000});
  await outlastAdvanceCountdown(page);
  const view = await playerView(page);
  assert.equal(view.phase,'paused');
  assert.equal(view.intent,false);
  assert.equal(view.shouldPlay,false);
  assert.equal(view.paused,true);
  assert.equal(view.countdown,false);
  assert.equal(view.item,'fixture-first');
  assert.ok(Math.abs(view.time-at)<0.05,`restored at ${view.time}`);
  const after = await host.api('/api/state');
  assert.ok(after.playback_generation>beforePage.playback_generation,'the bootstrap program restart still runs');
  assert.equal(after.current_item.id,'fixture-first');
  assert.equal(after.player_status.is_paused,true);
  assert.equal(after.player_status.anchor.play_intent,false);
  // The held position is observable in Rust for the next switch to carry.
  assert.equal(after.player_status.playback_generation,after.playback_generation);
  assert.equal(after.player_status.item_id,'fixture-first');
  assert.ok(Math.abs(after.player_status.current_time-at)<0.05,`reported at ${after.player_status.current_time}`);
}
const startsPlaying = page => page.waitForFunction(()=>state.data.current_item?.id==='fixture-first'
  && state.hostPlaybackSession?.phase==='playing' && state.hostPlaybackSession.logicalPlayIntent===true,
null,{timeout:15000});

async function recordPlayAttempts(page) {
  await page.evaluate(()=>{
    window.playCalls=0;
    window.firstPlayTimes={};
    const play=HTMLMediaElement.prototype.play;
    HTMLMediaElement.prototype.play=function(){
      window.playCalls+=1;
      const role=this.dataset.playerRole;
      if (!(role in window.firstPlayTimes)) window.firstPlayTimes[role]=this.currentTime;
      return play.call(this);
    };
  });
}

async function assertFirstPlayAt(page, position) {
  const times=await page.evaluate(()=>window.firstPlayTimes);
  for (const role of ['video','audio']) {
    assert.ok(Math.abs(times[role]-position)<0.05,`${role} first play at ${times[role]}, expected ${position}`);
  }
}

async function hostedRoomPage(t, initialPath, entryStatus, browserOnly = false, {launchArgs = [], permissions = []} = {}) {
    const origin='https://rtc.kevinx96.icu';
    const room='R'.repeat(27);
    const entry=origin+initialPath+'#room='+room+'&join='+'J'.repeat(43)+'&expires='+(Date.now()+300000);
    const assets=path.join(root,'static');
    const tls=path.join(root,'tests/fixtures/video_service');
    const requests=[];
    const redirect=entryStatus!==200;
    const server=createHttpsServer({cert:readFileSync(path.join(tls,'cert.pem')),key:readFileSync(path.join(tls,'key.pem'))},(request,response)=>{
      requests.push(request.url);
      if (request.url==='/remote.html' && redirect) response.writeHead(entryStatus,{Location:'/remote'}).end();
      else if (['/remote','/remote.html'].includes(request.url.split('?')[0])) {
        response.writeHead(200,{'Content-Type':'text/html; charset=utf-8'}).end(readFileSync(path.join(assets,'remote.html')));
      } else response.writeHead(404).end();
    });
    await new Promise((resolve,reject)=>server.once('error',reject).listen(0,'127.0.0.1',resolve));
    let browser;
    t.after(async()=>{
      try { await browser?.close(); }
      finally { server.closeAllConnections(); await new Promise(resolve=>server.close(resolve)); }
    });
    // Keep the TLS site on loopback and allow local ICE's multicast DNS candidates.
    browser=await chromium.launch({args:['--no-proxy-server',
      '--host-resolver-rules=MAP rtc.kevinx96.icu 127.0.0.1:'+server.address().port+
        ', MAP * ~NOTFOUND, EXCLUDE *.local, EXCLUDE localhost, EXCLUDE 127.0.0.1',...launchArgs]});
    const context=await browser.newContext({viewport:{width:360,height:740},hasTouch:browserOnly,serviceWorkers:'block',ignoreHTTPSErrors:true});
    if (permissions.length) await context.grantPermissions(permissions,{origin});
    await context.route('**/*',async route=>{
      const url=new URL(route.request().url());
      if (url.origin===origin && route.request().isNavigationRequest()) return route.continue();
      const file=path.resolve(assets,'.'+url.pathname);
      if(url.origin!==origin || !file.startsWith(assets+path.sep) || !existsSync(file)) return route.abort();
      return route.fulfill({path:file});
    });
    await context.addInitScript(browserOnly=>{
      window.invitationAtLoad=location.hash;
      window.actions=[];
      window.presences=[];
      window.signals=[];
      window.turnRequests=[];
      window.BilikaraRoomTurn={postMessage(raw){
        const request=JSON.parse(raw);
        turnRequests.push(request);
        if(request.urls.length) window.applyTurn=()=>this.onmessage({data:JSON.stringify({id:request.id,ok:true})});
      }};
      window.BilikaraRemoteMode={postMessage(message){
        const {action}=JSON.parse(message);
        actions.push(action);
        if(action==='exit-remote-mode') window.BilikaraRemoteTransport.leaveAndroidRoom();
      }};
      if (browserOnly || location.search==='?browser') delete window.BilikaraRemoteMode;
      // The two real Chromium peers exchange only local host candidates.
      const LocalPeer=window.RTCPeerConnection;
      window.RTCPeerConnection=class extends LocalPeer {
        constructor(config){
          super({iceServers:[]});
          window.remotePeer=this;
          if (window.BilikaraRemoteMode && signals.length===5 && config.iceServers.length) throw Error('premature ICE configuration');
        }
        setConfiguration(config){
          if(window.applyTurn) throw Error('TURN configured before native acknowledgement');
          window.appliedUrls=config.iceServers.flatMap(server=>server.urls);
          super.setConfiguration({iceServers:[]});
        }
        setRemoteDescription(value){
          if (window.applyTurn) throw Error('ICE negotiated before proxy callback');
          return super.setRemoteDescription(value);
        }
      };
      window.WebSocket=class extends EventTarget {
        static OPEN=1;
        constructor(url){
          super(); signals.push(url);
          this.androidAttempt=window.BilikaraRemoteMode ? signals.length : 0;
          this.readyState=1;
          queueMicrotask(async()=>{
            this.dispatchEvent(new Event('open'));
            if (window.hostAbsent) {
              window.returnHost=()=>{
                window.hostAbsent=false;
                this.dispatchEvent(new MessageEvent('message',{data:JSON.stringify({type:'host.join'})}));
              };
              return;
            }
            if(this.androidAttempt===1){this.close(4004);return;}
            if(this.androidAttempt===2){this.dispatchEvent(new Event('error'));this.close(1006);return;}
            const config={expires_at:Date.now()+60000,ice_servers:[{username:'ephemeral',credential:'ephemeral-secret',
              urls:['turn:relay.example.org:3478?transport=udp','turns:relay.example.org:443']}]};
            if(this.androidAttempt===5) this.dispatchEvent(new MessageEvent('message',{data:JSON.stringify({type:'ice.config',payload:config})}));
            this.dispatchEvent(new MessageEvent('message',{data:JSON.stringify({type:'ice.config',from:'a-peer',
              payload:{...config,ice_servers:[{...config.ice_servers[0],urls:['turns:foreign.example.org:443']}]}})}));
            const peer=this.peer=window.hostPeer=new LocalPeer({iceServers:[]});
            window.closeHostPeer=()=>peer.close();
            const wire=window.BilikaraInternetTransport;
            for (const label of ['bilikara-control','bilikara-bulk']) {
              const channel=peer.createDataChannel(label);
              if (label === 'bilikara-control') window.sendRoomState = data => wire.send(channel,{type:'state',data});
              const decoder=new wire.Decoder();
              channel.onmessage=event=>{
                for(const msg of decoder.consume(event.data)){
                  if(msg.type==='auth') wire.send(channel,msg.password==='room-password' && !window.rejectRoomAuth?{type:'auth.ok'}:{type:'auth.failed',reason:'wrong_password'});
                  if(msg.type==='request'){
                    const {id,kind,body}=msg.envelope;
                    if (window.resumeRequests) resumeRequests.push({kind, body});
                    const data=kind==='state.get'?{state_revision:1,playlist:[],capabilities:{ktv_page_presence:true},
                      ...(window.resumeRequests ? {session_generation:Number(sessionStorage.generation || 1),
                        session_user_edit_version:1, session_user_entries:[{id:'original-user',name:'Singer'}]} : {})}:
                      kind==='session.resume'?{name:'Singer'}:
                      kind==='session.set_identity'?{name:body.name}:{connection_id:'fixture-connection'};
                    if(kind==='ktv.presence') presences.push(body);
                      const refusal=kind==='session.set_identity' && window.identityRefusal;
                      const acknowledge=()=>wire.send(channel,{type:'response',request_id:id,...refusal?{accepted:false,error:refusal}:{accepted:true,data}});
                      if(kind==='ktv.presence' && body.leaving) window.acknowledgeDeparture=acknowledge;
                      else acknowledge();
                  }
                  if(msg.type==='ping') wire.send(channel,{type:'pong',at:msg.at});
                }
              };
            }
            await peer.setLocalDescription(await peer.createOffer());
            await wire.waitForIceGathering(peer);
            this.dispatchEvent(new MessageEvent('message',{data:JSON.stringify({type:'offer',from:'host',payload:peer.localDescription})}));
          });
        }
        send(raw){
          const {type,payload}=JSON.parse(raw);
          if(type==='answer' && this.androidAttempt===3) window.unanswered=true;
          else if(type==='answer') this.peer.setRemoteDescription(payload);
        }
        close(code=1000){
          this.readyState=3;
          this.dispatchEvent(new CloseEvent('close',{code}));
        }
      };
    }, browserOnly);
    const page=await context.newPage();
    return {page,entry,origin,room,requests,redirect};
}

// How far the two peers of a hosted room came. No addresses: only the kinds and
// numbers of candidates, the states of the pairs and what the page shows.
async function roomConnection(page) {
  return page.evaluate(async()=>{
    const describe=async peer=>{
      if(!peer) return null;
      const stats=[...(await peer.getStats()).values()];
      const count=type=>stats.filter(entry=>entry.type===type).length;
      return {connection:peer.connectionState,ice:peer.iceConnectionState,gathering:peer.iceGatheringState,signaling:peer.signalingState,
        local:count('local-candidate'),remote:count('remote-candidate'),
        pairs:stats.filter(entry=>entry.type==='candidate-pair').map(({state,requestsSent,responsesReceived})=>({state,requestsSent,responsesReceived})),
        channels:stats.filter(entry=>entry.type==='data-channel').map(entry=>entry.state)};
    };
    return {signals:signals.length,turn:turnRequests.length,presences:presences.length,transport:document.documentElement.dataset.remoteTransport??null,
      error:document.querySelector('[data-room-error]')?.textContent??null,host:await describe(window.hostPeer),remote:await describe(window.remotePeer)};
  });
}

test('public Remote restores one role-specific focus owner after touch in each theme', {timeout:45000}, async t=>{
  const {page,entry}=await hostedRoomPage(t,'/remote.html',200,true);
  await page.goto(entry.replace('#','?browser#'));
  const overlay=page.locator('.internet-remote-join-overlay');
  await overlay.locator('input[name=identity]').fill('Singer');
  await overlay.locator('input[name=password]').fill('room-password');
  await overlay.locator('button[type=submit]').tap();
  await page.waitForFunction(()=>presences.length===1);
  const menu=page.locator('#remote-menu-toggle');
  await menu.tap();
  await page.locator('#remote-settings-toggle').tap();
  assert.equal(await menu.evaluate(n=>getComputedStyle(n).outlineStyle),'none');
  await page.keyboard.press('Tab');
  for(const theme of ['light','dark','blue']){
    await page.evaluate(theme=>applyTheme(theme),theme);
    for(const selector of ['#remote-settings-toggle','#requester-display-style','#requester-multicolor','.theme-switch .mode-button:not(.active)']){
      const target=page.locator(selector).first();
      await target.focus();
      const result=await target.evaluate(async n=>{
        const owner=n.matches('select')?n.parentElement:n.matches('[role=switch]')?n.nextElementSibling:n;
        await Promise.allSettled(owner.getAnimations().map(a=>a.finished));
        const s=getComputedStyle(owner);
        return {keyboard:n===document.activeElement&&n.matches(':focus-visible'),line:[s.outlineStyle,s.outlineWidth,s.outlineOffset],
          shadow:s.boxShadow,duplicate:owner!==n&&(getComputedStyle(n).outlineStyle!=='none'||getComputedStyle(n).boxShadow!=='none')};
      });
      assert.equal(result.keyboard,true,selector);
      assert.equal(result.duplicate,false,selector);
      assert.deepEqual(result.line,['solid','1px','-1px'],selector);
      if(selector==='#requester-display-style') {
        assert.match(result.shadow,/0px 0px 0px 3px/,selector);
        assert.doesNotMatch(result.shadow,/inset/,selector);
      } else assert.doesNotMatch(result.shadow,/0px 0px 0px 3px/,selector);
    }
  }
});

test('public Remote reconnects both RTC lanes on the same favorites draft and stops on auth rejection',
  {timeout:45000}, async t=>{
    const {page,entry}=await hostedRoomPage(t,'/remote.html',200);
    // Timers set before the page's clock is replaced could never be cleared again.
    await page.clock.install();
    await page.goto(entry.replace('#','?browser#'));
    const overlay=page.locator('.internet-remote-join-overlay');
    await overlay.locator('input[name=identity]').fill('Singer');
    await overlay.locator('input[name=password]').fill('room-password');
    await overlay.locator('button[type=submit]').click();
    await page.waitForFunction(()=>presences.length===1);
    await page.locator('#remote-request-sources-tab').click();
    const favorites=page.locator('#remote-sources-favorites-tab');
    await favorites.click();
    const draft=page.locator('#sources-favlist-uid-input');
    await draft.fill('314159');
    await page.evaluate(()=>window.closeHostPeer());
    // A visible join form here means the second close cancelled the automatic retry.
    await page.waitForFunction(()=>presences.length===2 || !document.querySelector('.internet-remote-join-overlay').classList.contains('hidden'));
    assert.equal(await overlay.isVisible(),false);
    const {signalsSeen,bindings}=await page.evaluate(()=>({signalsSeen:signals.length,bindings:presences}));
    assert.equal(signalsSeen,2);
    assert.equal(bindings[1].page_key,bindings[0].page_key);
    assert.equal(bindings[1].connection_id,'fixture-connection');
    assert.ok(bindings[1].seq>bindings[0].seq);
    assert.equal(await favorites.getAttribute('aria-selected'),'true');
    assert.equal(await draft.isVisible(),true);
    assert.equal(await draft.inputValue(),'314159');

    await page.evaluate(()=>{window.rejectRoomAuth=true; window.closeHostPeer();});
    await overlay.waitFor({state:'visible'});
    assert.equal(await page.evaluate(()=>BilikaraInternetRemoteDiagnostics.getSnapshot().failure_code),'wrong_password');
    assert.equal(await page.evaluate(()=>signals.length),3);

    // Retry from the failure UI using the saved identity and password.
    await page.evaluate(()=>{window.rejectRoomAuth=false; window.hostAbsent=true;});
    const retry=page.locator('#remote-issue-reconnect');
    await retry.click();
    assert.equal(await retry.getAttribute('aria-busy'),'true');
    assert.equal(await retry.isDisabled(),true);
    assert.equal(await page.evaluate(()=>signals.length),4);
    await page.locator('#remote-menu-reconnect').evaluate(button=>button.click());
    assert.equal(await page.evaluate(()=>signals.length),4);
    await page.clock.fastForward(18000);
    assert.equal(await retry.isDisabled(),true);
    await page.clock.fastForward(2001);
    await page.waitForFunction(()=>!document.querySelector('#remote-issue-reconnect').disabled);
    assert.equal(await retry.isVisible(),true);
    await page.evaluate(()=>{window.hostAbsent=false;});
    await retry.click();
    await retry.waitFor({state:'hidden'});
    await overlay.waitFor({state:'hidden'});
    assert.equal(await page.evaluate(()=>signals.length),5);
    assert.equal(await draft.inputValue(),'314159');
});

test('public Remote rejoins immediately when the signaling Worker announces the returning Host', async t=>{
  const {page,entry}=await hostedRoomPage(t,'/remote.html',200);
  await page.goto(entry.replace('#','?browser#'));
  const form=page.locator('.internet-remote-join-overlay form');
  await form.locator('input[name=identity]').fill('Singer');
  await form.locator('input[name=password]').fill('room-password');
  await form.locator('button[type=submit]').click();
  await page.waitForFunction(()=>presences.length===1);
  await page.evaluate(()=>{window.hostAbsent=true; window.closeHostPeer();});
  await page.waitForFunction(()=>typeof window.returnHost==='function');
  assert.equal(await page.evaluate(()=>{
    window.returnHost();
    return signals.length;
  }),3,'the Worker sees the replacement socket in the same turn');
  await page.waitForFunction(()=>presences.length===2);
  assert.equal(await form.isVisible(),false);
});

const hostedRoomEntries=[['/remote.html',200],['/remote',200],['/remote.html',307],['/remote.html',308]];
test('public Remote explains a live session change and forgets the room on explicit exit', async t => {
  const {page, entry, room} = await hostedRoomPage(t, '/remote.html', 200, true);
  await page.addInitScript(() => { window.resumeRequests = []; });
  await page.goto(entry);
  const form = page.locator('.internet-remote-join-overlay form');
  const password = form.locator('[name=password]');
  const join = async () => {
    await form.locator('[name=identity]').fill('Singer');
    await password.fill('room-password');
    await form.locator('[type=submit]').click();
    await form.waitFor({state:'hidden'});
  };
  const key = 'bilikara.internetRemote.room.' + room;
  // The Host words a refusal in Chinese; the form gives it in the language of the page.
  await page.evaluate(() => { window.identityRefusal = '请先在 Host 选择继续上一场或开启新一场'; });
  await form.locator('[name=identity]').fill('Singer');
  await password.fill('room-password');
  await form.locator('[type=submit]').click();
  const refused = form.locator('[data-room-error]');
  await refused.waitFor({state:'visible'});
  for (const lang of ['en', 'ja', 'zh']) {
    await page.evaluate(lang => setLanguage(lang), lang);
    assert.equal(await refused.innerText(), await page.evaluate(() => t('hostError.sessionChoicePending')), lang);
  }
  await page.evaluate(() => { window.identityRefusal = ''; });
  await join();
  await page.evaluate(() => sendRoomState({state_revision:2,session_generation:2,playlist:[]}));
  await form.waitFor({state:'visible'});
  assert.equal(await password.inputValue(), '');
  assert.equal(await page.evaluate(key => localStorage.getItem(key), key), null);
  for (const [lang, reason] of Object.entries({
    zh:'Host 已开始新的场次，请重新扫码。',
    en:'The Host started a new session. Scan the QR code again.',
    ja:'Host が新しいセッションを開始しました。QR を再スキャンしてください。',
  })) {
    await page.evaluate(lang => setLanguage(lang), lang);
    assert.equal(await form.locator('[data-room-error]').innerText(), reason);
  }
  assert.equal(await form.locator('[data-room-error]').evaluate(n => getComputedStyle(n).fontSize + '/' + getComputedStyle(n).lineHeight), '14px/20px');
  await join();
  await page.evaluate(key => localStorage.setItem(key + '.other', localStorage.getItem(key)), key);
  await page.locator('#remote-menu-toggle').click();
  const leave = page.locator('#remote-menu-leave');
  await leave.click();
  await page.waitForFunction(() => typeof window.acknowledgeDeparture === 'function');
  assert.equal(await leave.isDisabled(), true);
  assert.equal(await leave.getAttribute('aria-busy'), 'true');
  await leave.evaluate(node => node.click());
  assert.equal(await page.evaluate(()=>presences.filter(p=>p.leaving).length), 1);
  await Promise.all([page.waitForNavigation(), page.evaluate(() => acknowledgeDeparture())]);
  await form.waitFor({state:'visible'});
  assert.equal(await password.inputValue(), '');
  assert.equal(await page.evaluate(key => localStorage.getItem(key), key), null);
  assert.ok(await page.evaluate(key => localStorage.getItem(key + '.other'), key));
  await page.evaluate(() => dispatchEvent(new Event('focus')));
  assert.equal(await page.evaluate(() => signals.length), 0);
});

// The browser re-entry sheet: live camera on secure pages, system capture and
// library on plain HTTP. Room photo decoding keeps its original guarantees.
const roomInvitation = room => 'https://rtc.kevinx96.icu/remote#room='+room+'&join='+'J'.repeat(43)+'&expires='+(Date.now()+300000);
// A Y4M clip whose luma plane draws `text` as a QR code, for Chromium's fake camera.
function qrCameraClip(text, width = 640, height = 480) {
  const qr = createRequire(import.meta.url)('../static/qrcode-generator.js')(0,'M');
  qr.addData(text);
  qr.make();
  const count = qr.getModuleCount(), cell = Math.floor(Math.min(width,height) * 0.85 / (count + 8));
  const size = (count + 8) * cell, left = Math.floor((width - size) / 2), top = Math.floor((height - size) / 2);
  const luma = Buffer.alloc(width * height, 235);
  for (let row = 0; row < count; row++) for (let column = 0; column < count; column++) {
    if (!qr.isDark(row,column)) continue;
    for (let y = 0; y < cell; y++) luma.fill(16, (top + (row + 4) * cell + y) * width + left + (column + 4) * cell,
      (top + (row + 4) * cell + y) * width + left + (column + 5) * cell);
  }
  const frame = Buffer.concat([Buffer.from('FRAME\n'), luma, Buffer.alloc(width * height / 2, 128)]);
  return Buffer.concat([Buffer.from(`YUV4MPEG2 W${width} H${height} F5:1 Ip A1:1 C420jpeg\n`), ...Array(5).fill(frame)]);
}
async function failedRoomForm(page, entry) {
  await page.goto(entry);
  const form = page.locator('.internet-remote-join-overlay form');
  await form.locator('[name=identity]').fill('Singer');
  await form.locator('[name=password]').fill('wrong-password');
  await form.locator('[type=submit]').click();
  const button = form.locator('[data-browser-rescan]');
  await button.waitFor({state:'visible'});
  return {form, button};
}

test('an expired room hands the keyboard to the new scan, the one action left', async t => {
  for (const browserOnly of [true, false]) {
    const {page, entry} = await hostedRoomPage(t, '/remote.html', 200, browserOnly);
    await page.goto(entry);
    const form = page.locator('.internet-remote-join-overlay form');
    await form.locator('[name=identity]').fill('Singer');
    await page.evaluate(() => { window.WebSocket = class extends EventTarget {
      static OPEN = 1;
      constructor() { super(); this.readyState = 1; queueMicrotask(() => { this.dispatchEvent(new Event('open')); this.close(4003); }); }
      send() {}
      close(code) { this.readyState = 3; this.dispatchEvent(new CloseEvent('close', {code})); }
    }; });
    await form.locator('[name=password]').fill('room-password');
    await page.keyboard.press('Enter');
    await page.locator('.internet-remote-join-overlay[data-dead-end]').waitFor();
    await page.waitForTimeout(100); // the focus of a field that is gone is dropped with the next frame
    const seen = await page.evaluate(() => ({focus: document.activeElement.textContent.trim(), scan: t('remoteMode.rescan'),
      fields: [...document.querySelectorAll('.internet-remote-join-overlay :is(input, [type=submit])')].filter(node => node.checkVisibility()).length}));
    assert.deepEqual(seen, {focus: seen.scan, scan: seen.scan, fields: 0}, browserOnly ? 'browser' : 'app');
  }
});

test('the public join form states a failure once, in readable red, with whole action labels', async t => {
  for (const browserOnly of [true, false]) {
    const {page, entry} = await hostedRoomPage(t, '/remote.html', 200, browserOnly);
    await page.goto(entry);
    const form = page.locator('.internet-remote-join-overlay form');
    await form.locator('[name=identity]').fill('Singer');
    await form.locator('[name=password]').fill('wrong-password');
    await form.locator('[type=submit]').click();
    await form.locator('[data-room-error]').waitFor({state: 'visible'});
    await settledAnimations(page.locator('.internet-remote-join-card'));
    for (const theme of ['light', 'dark', 'blue']) for (const language of ['zh', 'en', 'ja']) {
      const view = await page.evaluate(([theme, language]) => {
        setLanguage(language); document.documentElement.dataset.theme = theme;
        const form = document.querySelector('.internet-remote-join-overlay form'), box = node => node.getBoundingClientRect();
        const lines = node => { const range = document.createRange(); range.selectNodeContents(node); return new Set([...range.getClientRects()].map(r => Math.round(r.top))).size; };
        const luminance = color => color.map(c => c / 255).map(c => c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4)
          .reduce((sum, c, i) => sum + c * [.2126, .7152, .0722][i], 0);
        const surface = getComputedStyle(document.documentElement).getPropertyValue('--modal-surface-rgb').split(',').map(Number);
        const error = form.querySelector('[data-room-error]');
        const pair = [luminance(getComputedStyle(error).color.match(/[\d.]+/g).slice(0, 3).map(Number)), luminance(surface)].sort((a, b) => b - a);
        const actions = [...form.querySelectorAll('.remote-identity-actions button')].filter(button => button.getClientRects().length);
        const rows = [...new Set(actions.map(button => box(button).top))].map(top => actions.filter(button => box(button).top === top));
        return {contrast: (pair[0] + .05) / (pair[1] + .05), toast: !document.getElementById('app-toast').classList.contains('hidden'),
          title: box(form).top - box(form.parentElement.querySelector('h2')).bottom, lines: actions.map(lines),
          filled: rows.every(row => Math.abs(box(row[0]).left - box(form).left) < 1 && Math.abs(box(row.at(-1)).right - box(form).right) < 1), count: actions.length};
      }, [theme, language]);
      const label = `${browserOnly ? 'browser' : 'app'} ${theme} ${language}: ${JSON.stringify(view)}`;
      assert.ok(view.contrast >= 4.5 && !view.toast && view.filled && view.title >= 12, label);
      assert.deepEqual(view.lines, Array(browserOnly ? 2 : 3).fill(1), label);
    }
    for (const viewport of [{width: 667, height: 375}, {width: 740, height: 360}]) for (const language of ['zh', 'en', 'ja']) {
      await page.setViewportSize(viewport);
      const view = await page.evaluate(language => {
        setLanguage(language);
        const card = document.querySelector('.internet-remote-join-card'), error = card.querySelector('[data-room-error]');
        error.textContent = t('internetRemote.transportTimeout');
        const box = card.getBoundingClientRect(), actions = [...card.querySelectorAll('.remote-identity-actions button')].filter(n => n.getClientRects().length);
        return {inside: box.top >= 0 && box.bottom <= innerHeight, hidden: card.scrollHeight - card.clientHeight,
          cut: actions.filter(n => n.scrollWidth > n.clientWidth).length, rows: new Set(actions.map(n => Math.round(n.getBoundingClientRect().top))).size};
      }, language);
      assert.deepEqual(view, {inside: true, hidden: 0, cut: 0, rows: 1}, `${browserOnly ? 'browser' : 'app'} ${viewport.width}x${viewport.height} ${language}`);
    }
    assert.equal(await form.isVisible(), true);
  }
});
const trackCameraStreams = page => page.addInitScript(() => {
  window.cameraStreams = [];
  const devices = navigator.mediaDevices;
  if (!devices?.getUserMedia) return;
  const original = devices.getUserMedia.bind(devices);
  devices.getUserMedia = async constraints => { const stream = await original(constraints); cameraStreams.push(stream); return stream; };
});
const liveTracks = page => page.evaluate(() => cameraStreams.flatMap(stream => stream.getTracks()).filter(track => track.readyState === 'live').length);
async function withinPhone(locator, label) {
  const box = await locator.boundingBox();
  assert.ok(box && box.x >= 0 && box.x + box.width <= 360, label);
  // An icon has no text to clip; its touch layer extends past the circle.
  assert.ok(await locator.evaluate(node => !node.innerText.trim() || node.scrollWidth <= node.clientWidth), label);
}
const setHidden = (page, hidden) => page.evaluate(hidden => {
  Object.defineProperty(document, 'hidden', {configurable:true, get:() => hidden});
  Object.defineProperty(document, 'visibilityState', {configurable:true, get:() => hidden ? 'hidden' : 'visible'});
  document.dispatchEvent(new Event('visibilitychange'));
}, hidden);
// Hold each photo decode at its entry until the test releases it.
const holdPhotoDecodes = page => page.addInitScript(() => {
  window.decodedFiles = 0;
  let wrapped;
  Object.defineProperty(window, 'BilikaraKtvScanner', {configurable:true, get:() => wrapped, set(scanner) {
    wrapped = {...scanner, surface(options) {
      const view = scanner.surface(options);
      return {...view, async file(file) {
        window.decodedFiles++;
        if (window.holdDecode) await new Promise(resolve => { window.continueDecode = resolve; });
        return view.file(file);
      }};
    }};
  }});
});
// A photo decode cancelled by hiding the page must not leave "reading" behind.
async function hiddenDuringPhoto(page, idleKey) {
  const gallery = page.locator('#remote-rescan-import'), status = page.locator('#remote-rescan-status');
  await page.evaluate(() => { window.holdDecode = true; });
  const blank = await page.evaluate(() => document.createElement('canvas').toDataURL().split(',')[1]);
  const chooser = page.waitForEvent('filechooser');
  await gallery.tap();
  await (await chooser).setFiles({name:'blank.png', mimeType:'image/png', buffer:Buffer.from(blank, 'base64')});
  await page.waitForFunction(() => document.querySelector('#remote-rescan-status').dataset.i18n === 'remote.photoReading');
  assert.equal(await gallery.getAttribute('aria-busy'), 'true');
  await setHidden(page, true);
  await setHidden(page, false);
  await page.evaluate(() => { window.holdDecode = false; continueDecode(); });
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(() => document.querySelector('#remote-rescan-status').dataset.i18n || ''), idleKey);
  if (idleKey) assert.equal(await status.innerText(), await page.evaluate(key => t(key), idleKey));
  else assert.equal(await status.isVisible(), false);
  for (const control of [gallery, page.locator('#remote-rescan-capture')]) {
    assert.equal(await control.isEnabled(), true);
    assert.equal(await control.getAttribute('aria-busy'), null);
  }
  const again = page.waitForEvent('filechooser');
  await gallery.tap();
  await (await again).setFiles([]);
}
// The sheet keeps its own panel insets: the status line adds no outer margin.
// Measure the settled layout: during the open animation the dialog is scaled
// (e.g. matrix(0.9989…)), which shifts its border box but not clientWidth, so a
// mixed measurement drifts between 16.3 and 16.6 px with animation timing.
async function sheetSpacing(page) {
  const spacing = await page.evaluate(async () => {
    const dialog = document.getElementById('remote-rescan-dialog');
    await Promise.all(dialog.getAnimations({subtree:true}).map(animation => animation.finished));
    // Measure from the dialog's inner (padding) edge, as the panel inset rule does.
    const frame = dialog.getBoundingClientRect();
    const sheet = {top:frame.top + dialog.clientTop, bottom:frame.top + dialog.clientTop + dialog.clientHeight,
      right:frame.left + dialog.clientLeft + dialog.clientWidth};
    const status = document.getElementById('remote-rescan-status');
    const style = getComputedStyle(status), box = status.getBoundingClientRect();
    const close = document.getElementById('remote-rescan-close').getBoundingClientRect();
    return {transform:getComputedStyle(dialog).transform, marginTop:style.marginTop, marginBottom:style.marginBottom,
      bottomInset:sheet.bottom - box.bottom, closeTop:close.top - sheet.top, closeRight:sheet.right - close.right};
  });
  assert.equal(spacing.transform, 'none', JSON.stringify(spacing));
  assert.equal(spacing.marginTop, '0px');
  assert.equal(spacing.marginBottom, '0px');
  assert.ok(spacing.bottomInset <= 24, JSON.stringify(spacing));
  // Unrounded values; half a CSS pixel only absorbs device-pixel snapping.
  assert.ok(Math.abs(spacing.closeTop - 16) < 0.5, JSON.stringify(spacing));
  assert.ok(Math.abs(spacing.closeRight - 16) < 0.5, JSON.stringify(spacing));
}
// A plain-HTTP LAN Remote page (not a secure context) with its static assets.
async function plainHttpRemote(t) {
  const assets = path.join(root, 'static');
  const server = createHttpServer((request, response) => {
    if (['/remote', '/remote.html'].includes(request.url.split('?')[0])) {
      response.writeHead(200, {'Content-Type':'text/html; charset=utf-8'}).end(readFileSync(path.join(assets, 'remote.html')));
    } else response.writeHead(404).end();
  });
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const origin = 'http://bilikara-lan.test:' + server.address().port;
  const browser = await chromium.launch({args:['--no-proxy-server', '--host-resolver-rules=MAP bilikara-lan.test 127.0.0.1, MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1']});
  t.after(async () => { try { await browser.close(); } finally { server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); } });
  const context = await browser.newContext({viewport:{width:360, height:740}, hasTouch:true, serviceWorkers:'block'});
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin === origin && route.request().isNavigationRequest()) return route.continue();
    const file = path.resolve(assets, '.' + url.pathname);
    if (url.origin !== origin || !file.startsWith(assets + path.sep) || !existsSync(file)) return route.abort();
    return route.fulfill({path:file});
  });
  const page = await context.newPage();
  await page.addInitScript(() => {
    window.cameraRequests = 0;
    if (navigator.mediaDevices?.getUserMedia) navigator.mediaDevices.getUserMedia = async () => { window.cameraRequests++; throw new Error('unexpected'); };
  });
  await holdPhotoDecodes(page);
  await page.goto(origin + '/remote');
  await page.waitForFunction(() => typeof window.setLanguage === 'function' && document.getElementById('remote-rescan-dialog'));
  assert.equal(await page.evaluate(() => window.isSecureContext), false);
  return page;
}

test('public Remote scans a room photo, reports decode errors and cancels on a 360px touch screen', async t => {
  const {page, entry, room} = await hostedRoomPage(t, '/remote.html', 200, true);
  // A phone without a usable camera: the live attempt fails at once.
  await page.addInitScript(() => {
    navigator.mediaDevices.getUserMedia = async () => { throw new DOMException('no camera', 'NotFoundError'); };
  });
  const {form, button} = await failedRoomForm(page, entry);
  const originalReason = await form.locator('[data-room-error]').innerText();
  // Hold the actual decoder at its entry so duplicate activation is observable.
  await page.evaluate(() => {
    const scanner = window.BilikaraKtvScanner;
    window.decodedFiles = 0;
    window.BilikaraKtvScanner = {...scanner, surface(options) {
      const view = scanner.surface(options);
      return {...view, async file(file) {
        window.decodedFiles++;
        if (decodedFiles === 1 && window.holdDecode) await new Promise(resolve => { window.continueDecode = resolve; });
        return view.file(file);
      }};
    }};
  });
  await button.tap();
  const sheet = page.locator('#remote-rescan-dialog'), status = page.locator('#remote-rescan-status');
  const gallery = page.locator('#remote-rescan-import');
  await sheet.waitFor({state:'visible'});
  // This browser has no camera: the live attempt reports it and the library stays usable.
  await page.waitForFunction(() => document.querySelector('#remote-rescan-status').dataset.i18n === 'ktv.error.camera_permission');
  const cameraMessage = await status.innerText();
  const pick = async file => {
    const chooser = page.waitForEvent('filechooser');
    await gallery.tap();
    const picker = await chooser;
    assert.equal(await picker.element().evaluate(node => node.hasAttribute('capture')), false);
    await picker.setFiles(file);
  };
  await pick([]);
  assert.equal(await gallery.isEnabled(), true);
  assert.equal(await gallery.getAttribute('aria-busy'), null);
  assert.equal(await status.innerText(), cameraMessage);
  assert.equal(await form.locator('[data-room-error]').innerText(), originalReason);

  await page.evaluate(() => { window.holdDecode = true; });
  const blank = await page.evaluate(() => document.createElement('canvas').toDataURL().split(',')[1]);
  await pick({name:'blank.png', mimeType:'image/png', buffer:Buffer.from(blank,'base64')});
  assert.equal(await gallery.isDisabled(), true);
  assert.equal(await gallery.getAttribute('aria-busy'), 'true');
  assert.equal(await status.innerText(), await page.evaluate(() => t('remote.photoReading')));
  await page.locator('#remote-rescan-image-input').dispatchEvent('change');
  await gallery.evaluate(node => node.click());
  assert.equal(await page.evaluate(() => decodedFiles), 1);
  await page.evaluate(() => continueDecode());
  await page.waitForFunction(() => document.querySelector('#remote-rescan-status').dataset.i18n === 'ktv.error.qr_not_found');
  const checkFeedback = async key => {
    assert.equal(await gallery.isEnabled(), true);
    assert.equal(await gallery.getAttribute('aria-busy'), null);
    for (const lang of ['zh','en','ja']) {
      await page.evaluate(lang => setLanguage(lang),lang);
      assert.equal(await status.innerText(), await page.evaluate(key => t(key),key));
      assert.equal(await gallery.getAttribute('aria-label'), await page.evaluate(() => t('cast.import')));
      for (const control of [status, gallery, sheet]) await withinPhone(control, lang);
    }
  };
  await checkFeedback('ktv.error.qr_not_found');
  const photo = text => {
    const qr = createRequire(import.meta.url)('../static/qrcode-generator.js')(0,'M');
    qr.addData(text);
    qr.make();
    return {name:'room.gif',mimeType:'image/gif',buffer:Buffer.from(qr.createDataURL(5).split(',')[1],'base64')};
  };
  await pick(photo('unrelated QR code'));
  await page.waitForFunction(() => document.querySelector('#remote-rescan-status').dataset.i18n === 'remoteMode.invalid');
  await checkFeedback('remoteMode.invalid');
  const invitation = entry.replace(room,'S'.repeat(27));
  await pick(photo(invitation));
  await page.waitForURL(invitation.replace('/remote.html#','/remote#'));
  await form.locator('[name=password]').fill('room-password');
  await form.locator('[type=submit]').click();
  await form.waitFor({state:'hidden'});
  assert.equal(await page.evaluate(() => document.documentElement.dataset.remoteTransport),'internet');
});

// Live entry must finish the join, and the old document must have released its camera.
for (const initialPath of ['/remote.html', '/remote']) test(`public Remote joins a room scanned live from the camera on HTTPS (${initialPath})`, async t => {
  const directory = mkdtempSync(path.join(tmpdir(), 'bilikara-live-scan-'));
  t.after(() => rmSync(directory, {recursive:true, force:true}));
  const invitation = roomInvitation('S'.repeat(27));
  const clip = path.join(directory, 'room-qr.y4m');
  writeFileSync(clip, qrCameraClip(invitation));
  const {page, entry} = await hostedRoomPage(t, initialPath, 200, true,
    {launchArgs:['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', '--use-file-for-fake-video-capture='+clip]});
  await trackCameraStreams(page);
  // The live track count of each document as it unloads; the store survives the navigation.
  await page.addInitScript(() => addEventListener('pagehide', () => {
    const live = (window.cameraStreams || []).flatMap(stream => stream.getTracks()).filter(track => track.readyState === 'live').length;
    const opened = (window.cameraStreams || []).length;
    localStorage.setItem('test.cameraAtPagehide', JSON.stringify([...JSON.parse(localStorage.getItem('test.cameraAtPagehide') || '[]'), {opened, live}]));
  }));
  const {button} = await failedRoomForm(page, entry);
  // No photo step: the first camera frames carry the invitation. A same-path
  // invitation replaces the URL and reloads; another path navigates.
  const loaded = page.waitForEvent('load', {timeout:20000});
  await button.tap();
  await loaded;
  assert.equal(page.url(), invitation);
  const form = page.locator('.internet-remote-join-overlay form');
  await form.waitFor({state:'visible'});
  assert.equal(await page.evaluate(() => document.querySelector('#remote-rescan-dialog').open), false);
  const unloads = await page.evaluate(() => JSON.parse(localStorage.getItem('test.cameraAtPagehide') || '[]'));
  assert.deepEqual(unloads.at(-1), {opened:1, live:0}, JSON.stringify(unloads));
  await form.locator('[name=identity]').fill('Singer');
  await form.locator('[name=password]').fill('room-password');
  await form.locator('[type=submit]').click();
  await form.waitFor({state:'hidden'});
  assert.equal(await page.evaluate(() => document.documentElement.dataset.remoteTransport), 'internet');
  assert.ok(await page.evaluate(() => presences.length >= 1));
  assert.ok(await page.evaluate(room => localStorage.getItem('bilikara.internetRemote.room.' + room), 'S'.repeat(27)));
});

test('public Remote closes a pending scan when its original room recovers', async t => {
  const {page, entry, room} = await hostedRoomPage(t, '/remote.html', 200, true,
    {launchArgs:['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream']});
  await trackCameraStreams(page);
  // Timers set before the page's clock is replaced could never be cleared again.
  await page.clock.install();
  await page.goto(entry.replace(/expires=\d+$/, 'expires='+(Date.now()+2*3600_000)));
  const form = page.locator('.internet-remote-join-overlay form');
  await form.locator('[name=identity]').fill('Singer');
  await form.locator('[name=password]').fill('room-password');
  await form.locator('[type=submit]').click();
  await form.waitFor({state:'hidden'});
  const roomKey = 'bilikara.internetRemote.room.' + room;
  const savedRoom = await page.evaluate(key => localStorage.getItem(key), roomKey);
  assert.ok(savedRoom);
  await page.evaluate(() => { window.hostAbsent = true; window.closeHostPeer(); });
  await page.waitForFunction(() => typeof window.returnHost === 'function');
  await page.clock.fastForward(16 * 60_000);
  await form.waitFor({state:'visible'});
  await form.locator('[data-browser-rescan]').tap();
  const sheet = page.locator('#remote-rescan-dialog');
  await page.locator('#remote-rescan-camera-preview').waitFor({state:'visible'});
  assert.equal(await liveTracks(page), 1);
  const url = page.url(), before = await page.evaluate(() => signals.length);
  await page.evaluate(() => { window.hostAbsent = false; dispatchEvent(new Event('online')); });
  await form.waitFor({state:'hidden'});
  await sheet.waitFor({state:'hidden'});
  assert.equal(await liveTracks(page), 0);
  assert.equal(await page.evaluate(() => signals.length), before + 1);
  // A decode that arrives after the recovery belongs to a finished round.
  await page.evaluate(invitation => enterScannedRoom(invitation, rescanRound - 1), roomInvitation('T'.repeat(27)));
  await page.clock.fastForward(2000);
  assert.equal(page.url(), url);
  assert.equal(await page.evaluate(key => localStorage.getItem(key), roomKey), savedRoom);
});

test('public Remote stops the live camera when the sheet closes, the page hides or unloads', async t => {
  const {page, entry} = await hostedRoomPage(t, '/remote.html', 200, true,
    {launchArgs:['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream']});
  await trackCameraStreams(page);
  const {button} = await failedRoomForm(page, entry);
  const sheet = page.locator('#remote-rescan-dialog'), preview = page.locator('#remote-rescan-camera-preview');
  await button.tap();
  await preview.waitFor({state:'visible'});
  await page.waitForFunction(() => document.querySelector('#remote-rescan-status').dataset.i18n === 'remote.rescanAim');
  assert.equal(await page.evaluate(() => window.isSecureContext), true);
  assert.equal(await page.locator('#remote-rescan-info-wrap').isVisible(), false);
  assert.equal(await liveTracks(page), 1);
  for (const lang of ['zh','en','ja']) {
    await page.evaluate(lang => setLanguage(lang), lang);
    assert.equal(await page.locator('#remote-rescan-title').innerText(), await page.evaluate(() => t('remote.rescanTitle')));
    assert.equal(await page.locator('#remote-rescan-status').innerText(), await page.evaluate(() => t('remote.rescanAim')));
    for (const control of [sheet, page.locator('#remote-rescan-status'), page.locator('#remote-rescan-close')]) await withinPhone(control, lang);
  }
  await sheetSpacing(page);
  await page.locator('#remote-rescan-close').tap();
  await sheet.waitFor({state:'hidden'});
  assert.equal(await liveTracks(page), 0);
  assert.equal(await button.evaluate(node => node === document.activeElement), true);

  // Escape closes at once; reopening right away keeps the new round's camera.
  await button.tap();
  await preview.waitFor({state:'visible'});
  await page.keyboard.press('Escape');
  assert.equal(await sheet.isVisible(), false);
  assert.equal(await liveTracks(page), 0);
  await button.tap();
  await preview.waitFor({state:'visible'});
  await page.waitForTimeout(300);
  assert.equal(await liveTracks(page), 1);
  await setHidden(page, true);
  assert.equal(await liveTracks(page), 0);
  assert.equal(await preview.isHidden(), true);
  assert.equal(await sheet.isVisible(), true);
  await setHidden(page, false);
  await preview.waitFor({state:'visible'});
  assert.equal(await liveTracks(page), 1);
  assert.equal(await page.evaluate(() => cameraStreams.length), 4);
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide', {persisted:true})));
  assert.equal(await liveTracks(page), 0);
  assert.equal(await sheet.isVisible(), false);
});

test('public Remote falls back to the system camera when camera permission is denied', async t => {
  const {page, entry} = await hostedRoomPage(t, '/remote.html', 200, true);
  await page.addInitScript(() => {
    window.cameraRequests = 0;
    navigator.mediaDevices.getUserMedia = async () => { window.cameraRequests++; throw new DOMException('denied', 'NotAllowedError'); };
  });
  await holdPhotoDecodes(page);
  const {button} = await failedRoomForm(page, entry);
  await button.tap();
  const status = page.locator('#remote-rescan-status'), capture = page.locator('#remote-rescan-capture');
  await page.waitForFunction(() => document.querySelector('#remote-rescan-status').dataset.i18n === 'ktv.error.camera_permission');
  assert.equal(await page.evaluate(() => cameraRequests), 1);
  assert.equal(await capture.isEnabled(), true);
  assert.equal(await capture.getAttribute('aria-busy'), null);
  for (const lang of ['zh','en','ja']) {
    await page.evaluate(lang => setLanguage(lang), lang);
    assert.equal(await status.innerText(), await page.evaluate(() => t('ktv.error.camera_permission')));
    await withinPhone(status, lang);
  }
  await sheetSpacing(page);
  await hiddenDuringPhoto(page, 'ktv.error.camera_permission');
  // A denied camera is not asked again: the capture control opens the system camera.
  const chooser = page.waitForEvent('filechooser');
  await capture.tap();
  const picker = await chooser;
  assert.equal(await picker.element().getAttribute('capture'), 'environment');
  assert.equal(await page.evaluate(() => cameraRequests), 1);
});

test('public Remote explains a browser without a camera API on a secure page', async t => {
  const {page, entry} = await hostedRoomPage(t, '/remote.html', 200, true);
  await page.addInitScript(() => { delete Object.getPrototypeOf(navigator.mediaDevices).getUserMedia; });
  const {button} = await failedRoomForm(page, entry);
  await button.tap();
  await page.locator('#remote-rescan-dialog').waitFor({state:'visible'});
  assert.equal(await page.evaluate(() => window.isSecureContext && typeof navigator.mediaDevices.getUserMedia), 'undefined');
  assert.equal(await page.locator('#remote-rescan-info-wrap').isVisible(), false);
  for (const lang of ['zh','en','ja']) {
    await page.evaluate(lang => setLanguage(lang), lang);
    assert.equal(await page.locator('#remote-rescan-status').innerText(), await page.evaluate(() => t('remote.rescanUnavailable')));
    await withinPhone(page.locator('#remote-rescan-status'), lang);
  }
  const chooser = page.waitForEvent('filechooser');
  await page.locator('#remote-rescan-capture').tap();
  assert.equal(await (await chooser).element().getAttribute('capture'), 'environment');
});

test('LAN Remote over plain HTTP offers system camera capture and the library with an explanation', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => window.dispatchEvent(new Event('remote-rescan')));
  const sheet = page.locator('#remote-rescan-dialog'), info = page.locator('#remote-rescan-info-wrap');
  await sheet.waitFor({state:'visible'});
  assert.equal(await info.isVisible(), true);
  assert.equal(await page.locator('#remote-rescan-camera-preview').isHidden(), true);
  assert.equal(await page.locator('#remote-rescan-status').isVisible(), false);
  for (const lang of ['zh','en','ja']) {
    await page.evaluate(lang => setLanguage(lang), lang);
    // At the end of its fade the bubble is hidden but still laid out, and innerText is empty. It is opened and checked below.
    assert.equal(await page.locator('#remote-rescan-info').textContent(), await page.evaluate(() => t('remote.rescanLanHint')));
    for (const control of [sheet, info, page.locator('#remote-rescan-capture'), page.locator('#remote-rescan-import')]) await withinPhone(control, lang);
  }
  await info.locator('.remote-info-button').tap();
  const bubble = page.locator('#remote-rescan-info');
  await bubble.waitFor({state:'visible'});
  const bubbleBox = await bubble.boundingBox();
  assert.ok(bubbleBox && bubbleBox.x >= 0 && bubbleBox.x + bubbleBox.width <= 360);
  const choose = async control => {
    const chooser = page.waitForEvent('filechooser');
    await page.locator(control).tap();
    const picker = await chooser;
    await picker.setFiles([]);
    return picker.element().evaluate(node => ({capture:node.getAttribute('capture'), accept:node.getAttribute('accept')}));
  };
  assert.deepEqual(await choose('#remote-rescan-capture'), {capture:'environment', accept:'image/*'});
  assert.deepEqual(await choose('#remote-rescan-import'), {capture:null, accept:'image/*'});
  assert.equal(await page.evaluate(() => cameraRequests), 0);
  await hiddenDuringPhoto(page, '');
});

test('LAN scan sheet owns Tab and Escape above the registration panel and keeps its draft', async t => {
  const page = await plainHttpRemote(t);
  const identity = page.locator('#remote-identity-modal'), input = page.locator('#remote-identity-input');
  await identity.waitFor({state:'visible'});
  await input.fill('草稿名字');
  await page.evaluate(() => window.dispatchEvent(new Event('remote-rescan')));
  const sheet = page.locator('#remote-rescan-dialog');
  await sheet.waitFor({state:'visible'});
  const insideSheet = () => page.evaluate(() => document.getElementById('remote-rescan-dialog').contains(document.activeElement));
  for (let i = 0; i < 6; i++) { await page.keyboard.press('Tab'); assert.equal(await insideSheet(), true, 'Tab ' + i); }
  for (let i = 0; i < 6; i++) { await page.keyboard.press('Shift+Tab'); assert.equal(await insideSheet(), true, 'Shift+Tab ' + i); }
  await page.locator('#remote-rescan-info-wrap .remote-info-button').tap();
  await page.locator('#remote-rescan-info').waitFor({state:'visible'});
  await page.keyboard.press('Escape');
  await page.locator('#remote-rescan-info').waitFor({state:'hidden'});
  assert.equal(await sheet.isVisible(), true);
  await page.keyboard.press('Escape');
  await sheet.waitFor({state:'hidden'});
  assert.equal(await identity.isVisible(), true);
  assert.equal(await input.inputValue(), '草稿名字');
});
test('a confirmation opened above the scan sheet keeps its own Tab and Escape', async t => {
  const page = await plainHttpRemote(t);
  // A duplicate-request reply needs a registered requester, so no registration panel is open.
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  await page.evaluate(() => window.dispatchEvent(new Event('remote-rescan')));
  const sheet = page.locator('#remote-rescan-dialog'), confirm = page.locator('#duplicate-request-dialog');
  await sheet.waitFor({state:'visible'});
  // Focus a control inside the sheet; a late duplicate-request reply then opens above it.
  await page.locator('#remote-rescan-import').focus();
  await page.evaluate(() => { confirmDuplicateRequest('late duplicate').then(value => { window.duplicateConfirmed = value; }); });
  await confirm.waitFor({state:'visible'});
  const inside = id => page.evaluate(id => document.getElementById(id).contains(document.activeElement), id);
  assert.equal(await inside('duplicate-request-dialog'), true);
  for (let i = 0; i < 4; i++) { await page.keyboard.press('Tab'); assert.equal(await inside('duplicate-request-dialog'), true, 'Tab ' + i); }
  for (let i = 0; i < 4; i++) { await page.keyboard.press('Shift+Tab'); assert.equal(await inside('duplicate-request-dialog'), true, 'Shift+Tab ' + i); }
  // Escape cancels only the confirmation; the scan sheet below stays open and gets its focus back.
  await page.keyboard.press('Escape');
  await confirm.waitFor({state:'hidden'});
  await page.waitForFunction(() => window.duplicateConfirmed === false);
  assert.equal(await sheet.isVisible(), true);
  // The dialog's close event, which gives the focus back, follows a moment later.
  await page.waitForFunction(() => document.activeElement?.id === 'remote-rescan-import');
  // The sheet owns its keys again once it is the topmost layer.
  for (let i = 0; i < 4; i++) { await page.keyboard.press('Tab'); assert.equal(await inside('remote-rescan-dialog'), true, 'sheet Tab ' + i); }
  // Focus may rest on the info button: its bubble closes first, then the sheet.
  if (await page.evaluate(() => Boolean(document.querySelector('#remote-rescan-dialog .info-trigger-wrap.is-visible')))) {
    await page.keyboard.press('Escape');
    await page.locator('#remote-rescan-info').waitFor({state:'hidden'});
    assert.equal(await sheet.isVisible(), true);
  }
  await page.keyboard.press('Escape');
  await sheet.waitFor({state:'hidden'});
  assert.equal(await confirm.isVisible(), false);
});
// The layer's sequential focus order: its focusable, visible controls in
// document order, with one stop per radio group (the checked radio, else the
// first), as the browser and the dispatcher's focus loop both use it.
async function focusOrder(page, layerId) {
  return page.evaluate(layerId => {
    const root = document.getElementById(layerId);
    const nodes = [...root.querySelectorAll('button, input, select, textarea, a[href], [tabindex]:not([tabindex="-1"])')]
      .filter(node => !node.disabled && !node.hidden && !node.closest('[hidden], .hidden, [inert]')
        && node.getAttribute('aria-hidden') !== 'true' && node.getClientRects().length
        && getComputedStyle(node).visibility !== 'hidden');
    window.keyTrailOrder = nodes.filter(node => {
      if (node.type !== 'radio' || !node.name) return true;
      const group = nodes.filter(other => other.type === 'radio' && other.name === node.name);
      return node === (group.find(other => other.checked) || group[0]);
    });
    return window.keyTrailOrder.map(node => node.id || node.className || node.tagName);
  }, layerId);
}
// Presses Tab (or Shift+Tab) and checks every step against the expected focus
// order: each press moves to the next (previous) control of the layer that owns
// the keys, from outside to its first (last) control, and wraps at the ends.
// It presses max(presses, controls + 1) times.
async function keyTrail(page, layerId, key, presses) {
  const order = await focusOrder(page, layerId);
  assert.ok(order.length > 1, layerId + ' has fewer than two focusable controls: ' + JSON.stringify(order));
  const position = () => page.evaluate(() => window.keyTrailOrder.indexOf(document.activeElement));
  const active = () => page.evaluate(() => { const node = document.activeElement; return node ? node.id || node.className || node.tagName : 'none'; });
  const back = key === 'Shift+Tab';
  let current = await position();
  // At least one full lap plus one press, so every run crosses a wrap boundary.
  const count = Math.max(presses, order.length + 1);
  for (let step = 0; step < count; step++) {
    await page.keyboard.press(key);
    const expected = current < 0 ? (back ? order.length - 1 : 0) : (current + (back ? order.length - 1 : 1)) % order.length;
    const actual = await position();
    assert.equal(actual, expected, `${key} step ${step} in ${layerId}: expected ${order[expected]}, got ${actual < 0 ? await active() : order[actual]} (order ${JSON.stringify(order)})`);
    current = actual;
  }
}
const layerOwnsFocus = (page, layerId) => page.evaluate(id => document.getElementById(id).contains(document.activeElement), layerId);
// Escape until the given layer closes; an open info bubble inside it closes first.
async function escapeLayer(page, locator) {
  for (let i = 0; i < 3 && await locator.isVisible(); i++) await page.keyboard.press('Escape');
  await locator.waitFor({state:'hidden'});
}

test('three stacked layers (rename, scan, confirmation) hand Tab and Escape to the latest one', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  const rename = page.locator('#remote-identity-modal'), sheet = page.locator('#remote-rescan-dialog'), confirm = page.locator('#duplicate-request-dialog');
  await rename.waitFor({state:'hidden'});
  // A registered requester with a pending request opens rename, the connection
  // drops, a rescan starts and then the late duplicate reply arrives.
  await page.evaluate(() => openRemoteIdentityRename());
  await rename.waitFor({state:'visible'});
  await page.locator('#remote-identity-input').fill('新名字草稿');
  await page.evaluate(() => window.dispatchEvent(new Event('remote-rescan')));
  await sheet.waitFor({state:'visible'});
  await page.locator('#remote-rescan-import').focus();
  await page.evaluate(() => { confirmDuplicateRequest('late duplicate').then(value => { window.duplicateConfirmed = value; }); });
  await confirm.waitFor({state:'visible'});

  await keyTrail(page, 'duplicate-request-dialog', 'Tab', 5);
  await keyTrail(page, 'duplicate-request-dialog', 'Shift+Tab', 5);
  await page.keyboard.press('Escape');
  await confirm.waitFor({state:'hidden'});
  await page.waitForFunction(() => window.duplicateConfirmed === false);
  assert.equal(await sheet.isVisible(), true);
  assert.equal(await rename.isVisible(), true);
  assert.equal(await page.evaluate(() => document.activeElement?.id), 'remote-rescan-import');

  await keyTrail(page, 'remote-rescan-dialog', 'Tab', 6);
  await escapeLayer(page, sheet);
  assert.equal(await rename.isVisible(), true);
  assert.equal(await layerOwnsFocus(page, 'remote-identity-modal'), true);

  await keyTrail(page, 'remote-identity-modal', 'Tab', 8);
  assert.equal(await page.locator('#remote-identity-input').inputValue(), '新名字草稿');
  await page.keyboard.press('Escape');
  await rename.waitFor({state:'hidden'});
});

test('a binding sheet arriving during a scan stays below the native scan dialog until it closes', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  const sheet = page.locator('#remote-rescan-dialog');
  await page.evaluate(() => window.dispatchEvent(new Event('remote-rescan')));
  await sheet.waitFor({state:'visible'});
  await page.locator('#remote-rescan-import').focus();
  // A request sent before the scan replies manual_binding_required while the
  // scan dialog, a top-layer native modal, is still open.
  await page.evaluate(() => openBindingSheet({}, {preferred_page:1, pages:[{page:1, part:'主歌', duration:30}, {page:2, part:'副歌', duration:40}]}));
  await page.waitForFunction(() => state.bindingSheetOpen && document.getElementById('binding-sheet').classList.contains('is-open'));
  // The non-native binding sheet opened later but is inert under the dialog:
  // the scan dialog keeps Tab in both directions and the first Escape.
  assert.equal(await layerOwnsFocus(page, 'remote-rescan-dialog'), true);
  await keyTrail(page, 'remote-rescan-dialog', 'Tab', 6);
  await keyTrail(page, 'remote-rescan-dialog', 'Shift+Tab', 6);
  await escapeLayer(page, sheet);
  assert.equal(await page.evaluate(() => state.bindingSheetOpen), true, 'Escape on the scan dialog keeps the binding sheet');
  // Once the scan dialog closes, the binding sheet becomes the top layer.
  await page.waitForFunction(() => document.getElementById('binding-sheet').contains(document.activeElement));
  await keyTrail(page, 'binding-sheet', 'Tab', 8);
  await keyTrail(page, 'binding-sheet', 'Shift+Tab', 8);
  // An info bubble shown for a focused help button closes before the sheet.
  for (let i = 0; i < 3 && await page.evaluate(() => state.bindingSheetOpen); i++) await page.keyboard.press('Escape');
  await page.waitForFunction(() => !state.bindingSheetOpen);
});

test('phone play statistics keep Escape above a binding sheet that arrives later', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  await page.route('**/api/stats/summary?*', route => route.fulfill({json:{ok:true, data:{
    scope:'device', range:'all', totals:{plays:0}, top_songs:[], top_tags:[], karaoke_king:[], night_owl:null,
  }}}));
  // The fixture has no Host snapshot advertising statistics, so show the
  // resident History heading and its entry directly; it must be laid out.
  await page.evaluate(() => { elements.historyViewButton.click(); document.getElementById('history-stats-button').classList.remove('hidden'); });
  const entry = page.locator('#history-stats-button'), stats = page.locator('#play-stats');
  assert.equal(await entry.evaluate(node => node.getClientRects().length > 0), true);
  await entry.click();
  await page.waitForFunction(() => document.getElementById('play-stats')?.matches(':modal'));
  // The range in use is disabled while its figures load, which changes the focus order.
  await page.waitForFunction(() => document.querySelector('#play-stats .stats-body:not([aria-busy])'));
  await page.evaluate(() => openBindingSheet({}, {preferred_page:1, pages:[{page:1, part:'主歌', duration:30}, {page:2, part:'副歌', duration:40}]}));
  await page.waitForFunction(() => state.bindingSheetOpen && document.getElementById('binding-sheet').classList.contains('is-open'));
  // The native statistics sheet stays on top of the later div sheet.
  await keyTrail(page, 'play-stats', 'Tab', 4);
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !document.getElementById('play-stats'));
  assert.equal(await page.evaluate(() => state.bindingSheetOpen), true, 'Escape on the statistics keeps the binding sheet');
  await page.waitForFunction(() => document.getElementById('binding-sheet').contains(document.activeElement));
  await keyTrail(page, 'binding-sheet', 'Tab', 6);
  for (let i = 0; i < 3 && await page.evaluate(() => state.bindingSheetOpen); i++) await page.keyboard.press('Escape');
  await page.waitForFunction(() => !state.bindingSheetOpen);
  assert.equal(await stats.count(), 0);
});

test('a second Escape during the volume editor exit does not reach the layer below', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  const rename = page.locator('#remote-identity-modal'), editor = page.locator('.volume-adjust-popover');
  await rename.waitFor({state:'hidden'});
  await page.evaluate(() => openRemoteIdentityRename());
  await rename.waitFor({state:'visible'});
  await page.evaluate(() => document.getElementById('remote-volume-value').click());
  await page.waitForFunction(() => document.querySelector('.volume-adjust-popover').open);
  await page.evaluate(() => Promise.allSettled(document.querySelector('.volume-adjust-popover').getAnimations().map(animation => animation.finished)));
  // The editor owns Tab in both directions, step by step (test-only id for lookup).
  await page.evaluate(() => { document.querySelector('.volume-adjust-popover').id = 'volume-editor-under-test'; });
  await keyTrail(page, 'volume-editor-under-test', 'Tab', 10);
  await keyTrail(page, 'volume-editor-under-test', 'Shift+Tab', 10);
  // Leave focus on the close button so no keyboard-shown help bubble takes the first Escape.
  await page.evaluate(() => document.querySelector('.volume-adjust-popover [data-volume-close]').focus());
  await page.waitForFunction(() => !document.querySelector('.volume-adjust-popover .info-trigger-wrap.is-visible'));
  // Two quick presses: the first starts the 200 ms exit, the second arrives
  // while the editor is still leaving and must not close the rename below.
  await page.keyboard.press('Escape');
  assert.equal(await editor.evaluate(node => node.open && node.classList.contains('closing')), true, 'the editor is leaving');
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !document.querySelector('.volume-adjust-popover').open);
  assert.equal(await rename.isVisible(), true, 'the rename below the editor stays open');
  assert.equal(await page.evaluate(() => state.remoteIdentityModalMode), 'rename');
  await page.waitForFunction(() => document.getElementById('remote-identity-modal').contains(document.activeElement));
  await keyTrail(page, 'remote-identity-modal', 'Tab', 6);
});

test('every Remote dialog and modal surface is registered with the modal key dispatcher', async t => {
  const page = await plainHttpRemote(t);
  // Create the surfaces that only exist after first use, then compare every
  // <dialog>, [role=dialog] and [aria-modal=true] element with the registered
  // layer roots (a layer root may wrap the dialog element or sit inside it).
  await page.evaluate(() => { initSearchDetailController(); });
  const report = await page.evaluate(() => {
    const layers = [...remoteModalStore().layers.values()];
    const surfaces = [...document.querySelectorAll('dialog, [role="dialog"], [aria-modal="true"]')];
    const describe = node => node.id || node.classList[0] || node.tagName;
    // Each surface is exactly one layer's root; only the playback sheet uses
    // its inner panel as the root (the dialog element wraps it).
    const owner = node => layers.filter(layer => {
      const root = layer.root?.();
      return root === node || (node.id === 'playback-sheet' && root === document.getElementById('playback-sheet-panel'));
    }).map(layer => layer.id);
    return {
      layers: layers.map(layer => layer.id).sort(),
      owners: Object.fromEntries(surfaces.map(node => [describe(node), owner(node)])),
    };
  });
  assert.deepEqual(report.layers, ['binding', 'castRecovery', 'duplicate', 'gatchaFavlist', 'historyExport', 'identity', 'internetJoin', 'ktv',
    'playStats', 'playback', 'poolConfig', 'rating', 'reorderConfirm', 'rescan', 'songDetail', 'volume'].sort());
  assert.deepEqual(report.owners, {
    'history-export-dialog': ['historyExport'], 'binding-sheet': ['binding'], 'gatcha-favlist-sheet': ['gatchaFavlist'],
    'gatcha-pool-config-sheet': ['poolConfig'], 'reorder-confirm-sheet': ['reorderConfirm'], 'playback-sheet': ['playback'],
    'remote-identity-modal': ['identity'], 'remote-rescan-dialog': ['rescan'], 'duplicate-request-dialog': ['duplicate'],
    'ktv-remote-modal': ['ktv'], 'volume-adjust-popover': ['volume'], 'song-detail-view': ['songDetail'],
    'cast-recovery-dialog': ['castRecovery'],
  }, 'each mounted Remote modal surface belongs to exactly its expected layer');
});

// Opens each layer the static Remote page can open on its own, one at a time,
// and checks the layer id, its root and that it is the actual top of the key
// dispatcher; Escape then closes it. Layers that need a Host or a room are
// covered elsewhere: playback and rating (playback_restart_browser,
// automatic_volume and the dispatcher contract), ktv (ktv_assistance_browser),
// internetJoin (public Remote tests).
test('each Remote modal layer becomes the dispatcher top with its own root when opened', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  await page.route('**/api/stats/summary?*', route => route.fulfill({json:{ok:true, data:{
    scope:'device', range:'all', totals:{plays:0}, top_songs:[], top_tags:[], karaoke_king:[], night_owl:null,
  }}}));
  const cases = [
    ['identity', '#remote-identity-modal', () => openRemoteIdentityRename()],
    ['binding', '#binding-sheet', () => openBindingSheet({}, {preferred_page:1, pages:[{page:1, part:'主歌', duration:30}, {page:2, part:'副歌', duration:40}]})],
    ['gatchaFavlist', '#gatcha-favlist-sheet', () => openGatchaFavlistSheet('1', {uid:'1', folders:[{id:7, title:'收藏', media_count:3}]})],
    ['poolConfig', '#gatcha-pool-config-sheet', () => { openPoolConfigSheet(); }],
    ['reorderConfirm', '#reorder-confirm-sheet', () => openReorderConfirmSheet({itemId:'item-1', targetIndex:0, title:'歌', queueVersion:'1'})],
    ['duplicate', '#duplicate-request-dialog', () => { confirmDuplicateRequest('duplicate'); }],
    ['rescan', '#remote-rescan-dialog', () => window.dispatchEvent(new Event('remote-rescan'))],
    ['historyExport', '#history-export-dialog', () => openHistoryExportDialog()],
    ['castRecovery', '#cast-recovery-dialog', () => BilikaraCastRecovery.open({id:1, phase:'waiting_network', remaining_ms:600000, retry_available:true})],
    ['volume', '.volume-adjust-popover', () => document.getElementById('remote-volume-value').click()],
    ['playStats', '#play-stats', () => { elements.historyViewButton.click(); const entry = document.getElementById('history-stats-button'); entry.classList.remove('hidden'); entry.click(); }],
    ['songDetail', '.song-detail-view', () => { initSearchDetailController(); searchDetailController.open({url:'https://www.bilibili.com/video/BV1xx411c7mD', title:'详情'}); }],
  ];
  for (const [id, selector, open] of cases) {
    await page.evaluate(`(${open})()`);
    await page.waitForFunction(id => { const layer = remoteModalStore().layers.get(id); return layer.isOpen() && !layer.closing?.(); }, id);
    await page.evaluate(selector => Promise.allSettled([...document.querySelector(selector).getAnimations({subtree:true})].map(animation => animation.finished)), selector);
    const top = await page.evaluate(selector => {
      const layer = topRemoteModal();
      return {id: layer?.id, root: layer?.root?.() === document.querySelector(selector), open: openRemoteModalLayers().map(entry => entry.id)};
    }, selector);
    assert.deepEqual(top, {id, root:true, open:[id]}, `opening ${id}`);
    for (let i = 0; i < 4 && await page.evaluate(id => remoteModalStore().layers.get(id).isOpen(), id); i++) {
      await page.keyboard.press('Escape');
      await page.waitForTimeout(350);
    }
    await page.waitForFunction(id => !remoteModalStore().layers.get(id).isOpen() && !topRemoteModal(), id);
  }
});

test('the cast recovery dialog keeps the keys above later and earlier layers and hands them back', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  const dialog = page.locator('#cast-recovery-dialog');
  const recovery = {id:3, phase:'waiting_network', remaining_ms:600000, retry_available:true};
  await page.evaluate(recovery => BilikaraCastRecovery.open(recovery), recovery);
  await dialog.waitFor({state:'visible'});
  assert.equal(await page.evaluate(() => topRemoteModal()?.id), 'castRecovery');
  // A binding sheet that arrives later (a late request reply) is a div layer:
  // the native recovery dialog stays above it and keeps Tab and Escape.
  await page.evaluate(() => openBindingSheet({}, {preferred_page:1, pages:[{page:1, part:'主歌', duration:30}, {page:2, part:'副歌', duration:40}]}));
  await page.waitForFunction(() => state.bindingSheetOpen && document.getElementById('binding-sheet').classList.contains('is-open'));
  assert.deepEqual(await page.evaluate(() => openRemoteModalLayers().map(layer => layer.id)), ['binding', 'castRecovery']);
  assert.equal(await page.evaluate(() => topRemoteModal()?.id), 'castRecovery');
  await page.locator('#cast-recovery-close').focus();
  await keyTrail(page, 'cast-recovery-dialog', 'Tab', 4);
  await keyTrail(page, 'cast-recovery-dialog', 'Shift+Tab', 4);
  // While an action is pending, Escape keeps the dialog (and reaches no layer below).
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route('**/api/player/cast-recovery', async route => {
    await held;
    await route.fulfill({status:409, json:{ok:false, code:'cast_not_recovering', error:'not recovering'}});
  });
  await page.locator('#cast-recovery-retry').click();
  await page.waitForFunction(() => document.getElementById('cast-recovery-retry').getAttribute('aria-busy') === 'true');
  await page.keyboard.press('Escape');
  assert.equal(await dialog.isVisible(), true, 'a pending action keeps the dialog');
  assert.equal(await page.evaluate(() => state.bindingSheetOpen), true, 'and the binding sheet below');
  release();
  await page.waitForFunction(() => !document.getElementById('cast-recovery-retry').hasAttribute('aria-busy'));
  // Escape now closes the recovery dialog; the binding sheet takes the keys.
  await page.keyboard.press('Escape');
  await dialog.waitFor({state:'hidden'});
  await page.waitForFunction(() => topRemoteModal()?.id === 'binding' && document.getElementById('binding-sheet').contains(document.activeElement));
  await keyTrail(page, 'binding-sheet', 'Tab', 3);
  for (let i = 0; i < 3 && await page.evaluate(() => state.bindingSheetOpen); i++) await page.keyboard.press('Escape');
  await page.waitForFunction(() => !state.bindingSheetOpen && !topRemoteModal());
  // A refusal arriving while the volume editor (an earlier native layer) is
  // open puts the recovery dialog on top; Escape closes it first.
  await page.evaluate(() => document.getElementById('remote-volume-value').click());
  await page.waitForFunction(() => { const layer = remoteModalStore().layers.get('volume'); return layer.isOpen() && !layer.closing?.(); });
  await page.evaluate(recovery => BilikaraCastRecovery.open(recovery), recovery);
  await dialog.waitFor({state:'visible'});
  assert.deepEqual(await page.evaluate(() => openRemoteModalLayers().map(layer => layer.id)), ['volume', 'castRecovery']);
  assert.equal(await page.evaluate(() => topRemoteModal()?.id), 'castRecovery');
  await page.keyboard.press('Escape');
  await dialog.waitFor({state:'hidden'});
  assert.equal(await page.evaluate(() => topRemoteModal()?.id), 'volume');
  assert.equal(await page.evaluate(() => remoteModalStore().layers.get('volume').isOpen()), true, 'the editor below stays open');
});

test('a binding sheet that arrives during a rename waits under it and takes the keys after it closes', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  const rename = page.locator('#remote-identity-modal');
  await rename.waitFor({state:'hidden'});
  // Hold the request reply until the rename is open.
  let release, entered;
  const reply = new Promise(resolve => { release = resolve; });
  const requested = new Promise(resolve => { entered = resolve; });
  await page.route('**/api/playlist/add', async route => {
    entered();
    await reply;
    await route.fulfill({status:409, json:{ok:false, code:'manual_binding_required', error:'需要选择分 P',
      binding:{preferred_page:1, pages:[{page:1, part:'主歌', duration:30}, {page:2, part:'副歌', duration:40}]}}});
  });
  await page.evaluate(() => { elements.urlInput.value = 'https://www.bilibili.com/video/BV1xx411c7mD'; submitRequest('tail'); });
  await requested;
  await page.evaluate(() => openRemoteIdentityRename());
  await rename.waitFor({state:'visible'});
  await page.locator('#remote-identity-input').fill('改名草稿');
  release();
  await page.waitForFunction(() => state.bindingSheetOpen && state.bindingIntent && document.getElementById('binding-sheet').classList.contains('is-open'));
  // The binding sheet opened last but sits in the inert shell under the rename.
  assert.equal(await page.evaluate(() => topRemoteModal()?.id), 'identity');
  await page.locator('#remote-identity-input').focus();
  await keyTrail(page, 'remote-identity-modal', 'Tab', 4);
  await keyTrail(page, 'remote-identity-modal', 'Shift+Tab', 4);
  // The first Escape ends only the rename; the pending binding intent stays.
  await page.keyboard.press('Escape');
  await rename.waitFor({state:'hidden'});
  assert.equal(await page.evaluate(() => state.remoteIdentityModalMode), 'register');
  assert.equal(await page.evaluate(() => Boolean(state.bindingSheetOpen && state.bindingIntent?.url)), true, 'the binding intent survives');
  // After the rename has left, the binding sheet is the top and holds focus.
  await page.waitForFunction(() => topRemoteModal()?.id === 'binding' && document.getElementById('binding-sheet').contains(document.activeElement));
  await keyTrail(page, 'binding-sheet', 'Tab', 4);
  await keyTrail(page, 'binding-sheet', 'Shift+Tab', 4);
  for (let i = 0; i < 3 && await page.evaluate(() => state.bindingSheetOpen); i++) await page.keyboard.press('Escape');
  await page.waitForFunction(() => !state.bindingSheetOpen);
});

test('a scan sheet opened above a confirmation keeps the keys while a photo read disables its buttons', async t => {
  const page = await plainHttpRemote(t);
  await page.evaluate(() => applyRemoteIdentity({registered:true, name:'Singer', user_id:'u1', session_id:'s1'}));
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  const sheet = page.locator('#remote-rescan-dialog'), confirm = page.locator('#duplicate-request-dialog');
  await page.evaluate(() => { confirmDuplicateRequest('late duplicate').then(value => { window.duplicateConfirmed = value; }); });
  await confirm.waitFor({state:'visible'});
  const confirmFocus = await page.evaluate(() => document.activeElement?.textContent?.trim());
  await page.evaluate(() => window.dispatchEvent(new Event('remote-rescan')));
  await sheet.waitFor({state:'visible'});
  // Reading a photo disables the sheet's buttons, so focus falls to the body.
  await page.evaluate(() => { window.holdDecode = true; });
  const blank = await page.evaluate(() => document.createElement('canvas').toDataURL().split(',')[1]);
  const chooser = page.waitForEvent('filechooser');
  await page.locator('#remote-rescan-import').tap();
  await (await chooser).setFiles({name:'blank.png', mimeType:'image/png', buffer:Buffer.from(blank, 'base64')});
  await page.waitForFunction(() => document.getElementById('remote-rescan-import').disabled);
  await page.evaluate(() => document.activeElement?.blur());
  assert.equal(await page.evaluate(() => document.activeElement === document.body), true);
  // The scan sheet opened last, so it keeps Tab even with focus on the body.
  await page.keyboard.press('Tab');
  assert.equal(await layerOwnsFocus(page, 'remote-rescan-dialog'), true);
  await page.keyboard.press('Shift+Tab');
  assert.equal(await layerOwnsFocus(page, 'remote-rescan-dialog'), true);
  await escapeLayer(page, sheet);
  await page.evaluate(() => { window.holdDecode = false; window.continueDecode?.(); });
  assert.equal(await confirm.isVisible(), true);
  assert.equal(await layerOwnsFocus(page, 'duplicate-request-dialog'), true);
  assert.equal(await page.evaluate(() => document.activeElement?.textContent?.trim()), confirmFocus);
  await keyTrail(page, 'duplicate-request-dialog', 'Tab', 5);
  await page.keyboard.press('Escape');
  await confirm.waitFor({state:'hidden'});
  await page.waitForFunction(() => window.duplicateConfirmed === false);
});

test('foreground recovery after the public budget expires shows actionable localized failure and rejoins once', async t=>{
  const {page,entry}=await hostedRoomPage(t,'/remote.html',200);
  // Timers set before the page's clock is replaced could never be cleared again.
  await page.clock.install();
  await page.goto(entry.replace('#','?browser#').replace(/expires=\d+$/, 'expires='+(Date.now()+2*3600_000)));
  const form=page.locator('.internet-remote-join-overlay form');
  await form.locator('[name=identity]').fill('Singer');
  await form.locator('[name=password]').fill('room-password');
  await form.locator('[type=submit]').click();
  await form.waitFor({state:'hidden'});
  await page.evaluate(()=>{window.hostAbsent=true;window.closeHostPeer();});
  await page.waitForFunction(()=>typeof window.returnHost==='function');
  await page.clock.fastForward(16*60_000);
  await form.waitFor({state:'visible'});
  assert.equal(await page.locator('.internet-remote-join-card .remote-identity-description').isVisible(),false);
  for(const language of ['en','zh','ja']){
    await page.evaluate(language=>setLanguage(language),language);
    for(const [selector,key] of [['[type=submit]','remoteMode.retry'],['[data-browser-rescan]','remoteMode.rescan']]){
      const button=form.locator(selector);
      assert.equal(await button.innerText(),await page.evaluate(key=>t(key),key));
      const box=await button.boundingBox();
      assert.ok(box && box.width>0 && box.x>=0 && box.x+box.width<=360,language);
    }
    assert.equal(await form.locator('[role=alert]').innerText(),await page.evaluate(()=>t('internetRemote.hostOffline')));
  }
  const before=await page.evaluate(()=>signals.length);
  await page.evaluate(()=>{
    window.hostAbsent=false;
    dispatchEvent(new Event('online'));dispatchEvent(new Event('focus'));document.dispatchEvent(new Event('resume'));
  });
  await form.waitFor({state:'hidden'});
  assert.equal(await page.evaluate(()=>signals.length),before+1);
});

test('foreground recovery restores the public identity across page reclamation and refuses a new session', async t=>{
  const {page,entry,room}=await hostedRoomPage(t,'/remote.html',200);
  await page.addInitScript(()=>{window.resumeRequests=[];});
  await page.goto(entry.replace('#','?browser#'));
  const form=page.locator('.internet-remote-join-overlay form');
  await form.locator('[name=identity]').fill('Singer');
  await form.locator('[name=password]').fill('room-password');
  await form.locator('[type=submit]').click();
  await form.waitFor({state:'hidden'});
  const key='bilikara.internetRemote.room.'+room;
  await page.reload();
  await page.waitForFunction(()=>resumeRequests.some(r=>r.kind==='session.resume'),null,{timeout:8000});
  assert.deepEqual(await page.evaluate(()=>resumeRequests.find(r=>r.kind==='session.resume').body),{user_id:'original-user'});
  await form.waitFor({state:'hidden'});
  await page.evaluate(()=>{sessionStorage.generation='2';});
  await page.reload();
  await page.waitForFunction(key=>!localStorage.getItem(key),key,{timeout:8000});
  assert.equal(await form.isVisible(),true);
  assert.deepEqual(await page.evaluate(()=>resumeRequests.filter(r=>r.kind.startsWith('session.'))),[]);
});

for (const [initialPath, entryStatus] of hostedRoomEntries) test(
  `hosted Android room via ${initialPath} (${entryStatus}) retries, joins both RTC lanes and retires presence`,
  {timeout:90000}, async t=>{
    const {page,entry,origin,room,requests,redirect}=await hostedRoomPage(t,initialPath,entryStatus);
    const response=await page.goto(entry);
    assert.equal(response.status(),200);
    assert.deepEqual(requests,redirect?['/remote.html','/remote']:[initialPath]);
    if (redirect) assert.equal((await response.request().redirectedFrom().response()).status(),entryStatus);
    assert.equal(await page.evaluate(()=>invitationAtLoad),new URL(entry).hash);
    assert.equal(page.url(),origin+(redirect?'/remote':initialPath));
    const form=page.locator('.internet-remote-join-overlay form');
    await form.locator('input[name=identity]').fill('Singer');
    await form.locator('input[name=password]').fill('mistyped');
    const submit=form.locator('button[type=submit]');
    await submit.click();
    const error=form.locator('[data-room-error]');
    await error.waitFor({state:'visible'});
    assert.equal(await error.innerText(),await page.evaluate(()=>t('remoteMode.missingRoom')));
    assert.equal(await submit.innerText(),await page.evaluate(()=>t('remoteMode.retry')));
    const rescan=form.locator('[data-i18n="remoteMode.rescan"]');
    // The join card scales in from 0.96 over 200 ms; measure the settled card.
    await settledAnimations(page.locator('.internet-remote-join-card'));
    assert.equal((await rescan.boundingBox()).height,44);
    await rescan.click();
    assert.ok(await page.evaluate(()=>actions.includes('rescan-remote-mode')));
    await page.clock.install();
    await submit.click();
    await page.waitForFunction(()=>window.unanswered);
    assert.equal(await submit.isDisabled(),true);
    assert.equal(await page.evaluate(()=>signals.length),3,'the transient close retries within the same join');
    await page.clock.fastForward(21000);
    await page.waitForFunction(()=>document.querySelector('[data-room-error]').textContent===t('internetRemote.transportTimeout'));
    await submit.click();
    await page.waitForFunction(()=>document.querySelector('[data-room-error]').textContent===t('internetRemote.wrongPassword'));
    assert.deepEqual(await page.evaluate(()=>turnRequests),[]);
    await form.locator('input[name=password]').fill('room-password');
    await submit.click();
    await page.waitForFunction(()=>window.applyTurn);
    const grant=await page.evaluate(()=>turnRequests[0]);
    assert.deepEqual(grant,{room,id:1,urls:['turns:relay.example.org:443']});
    await page.evaluate(()=>{const apply=window.applyTurn; delete window.applyTurn; apply();});
    await page.waitForFunction(()=>document.documentElement.dataset.remoteTransport==='internet' && presences.length===1)
      .catch(async error=>assert.fail(`${error.message} ${JSON.stringify(await roomConnection(page))}`));
    assert.deepEqual(await page.evaluate(()=>appliedUrls),['turn:relay.example.org:3478?transport=udp','turns:relay.example.org:443']);
    assert.deepEqual(await page.evaluate(()=>[...new Set(signals)]),['wss://rtc.kevinx96.icu/v1/rooms/'+room+'/socket']);
    await page.locator('#remote-mode-exit').click();
      await page.waitForFunction(()=>typeof window.acknowledgeDeparture==='function');
      assert.equal(await page.evaluate(()=>actions.includes('room-left')),false);
      await page.evaluate(()=>{window.acknowledgeDeparture();});
    await page.waitForFunction(()=>actions.includes('room-left'));
    assert.deepEqual(await page.evaluate(()=>turnRequests.slice(1)),[{room,id:2,urls:[]}]);
    const [bound,left]=await page.evaluate(()=>presences);
    assert.equal(left.leaving,true);
    assert.equal(left.connection_id,'fixture-connection');
    assert.equal(left.page_key,bound.page_key);
    assert.ok(left.seq>bound.seq);
    await page.goto(entry.replace('#','?browser#'));
    assert.equal(new URL(page.url()).hash,new URL(entry).hash);
    await form.waitFor();
    assert.equal(await rescan.count(),0);
    assert.equal(await page.locator('#remote-mode-exit').isVisible(),false);
    assert.equal(await page.evaluate(()=>typeof BilikaraRemoteTransport.leaveAndroidRoom),'undefined');
  });

test('Android return after a real Host restart keeps the continued song paused at its saved position',
  {timeout:120000,skip:!nativePhoneAvailable}, async t => {
    const {page,host,processA,beforePage} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5});
    // Process B reopened A's checkpoint: same queue item and variant, new incarnation.
    assert.equal(beforePage.current_item.id,processA.current_item.id);
    assert.notEqual(beforePage.current_item.item_incarnation_id,processA.current_item.item_incarnation_id);
    assert.equal(beforePage.playback_program.selected_audio_variant_id,processA.playback_program.selected_audio_variant_id);
    assert.equal(beforePage.session_flags.startup_choice_pending,true);
    await assertReturnHeldPaused(page,host,beforePage,0.5);
  });

test('Android return drops a position for another audio variant but stays paused',
  {timeout:120000,skip:!nativePhoneAvailable}, async t => {
    const {page,beforePage} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5,resumeVariant:'p2_instrumental'});
    assert.equal(beforePage.playback_program.selected_audio_variant_id,'p1_original');
    await page.waitForFunction(()=>modeActions.some(([action])=>action==='complete-remote-return'));
    await page.waitForFunction(()=>['paused','ready-paused'].includes(state.hostPlaybackSession?.phase),null,{timeout:15000});
    await outlastAdvanceCountdown(page);
    const view = await playerView(page);
    assert.equal(view.intent,false);
    assert.equal(view.paused,true);
    assert.equal(view.countdown,false);
    assert.equal(view.restore,null);
    assert.ok(view.time<0.05,`an unmatched position is not applied: ${view.time}`);
  });

test('Android return whose held song is no longer current never moves the current song',
  {timeout:120000,skip:!nativePhoneAvailable}, async t => {
    const {page} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      previousSession:'return',pausedItem:'fixture-second',resumeTime:0.5});
    await page.waitForFunction(()=>modeActions.some(([action])=>action==='complete-remote-return'));
    await startsPlaying(page);
    const view = await playerView(page);
    assert.equal(view.hold,null);
    assert.equal(view.restore,null);
    assert.equal(await page.evaluate(()=>state.pendingPlaybackRestore),null);
  });

test('Android return keeps the song paused when the first startup read fails',
  {timeout:120000,skip:!nativePhoneAvailable}, async t => {
    const {page,host,beforePage} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5,startupReplies:['fail','return']});
    await assertReturnHeldPaused(page,host,beforePage,0.5);
    const reads = await page.evaluate(()=>modeActions.filter(([action])=>action==='remote-mode-startup').map(([,outcome])=>outcome));
    assert.deepEqual(reads.slice(0,2),['fail','ok']);
    assert.equal((await playerView(page)).deferred,null);
  });

test('Android cold start without a Remote return keeps the automatic advance start',
  {timeout:90000,skip:!nativePhoneAvailable}, async t => {
    const {page} = await open(t,chromium,{platformBridge:true,sessionUser:false,liveFixture:true});
    await page.waitForFunction(()=>state.manualTransitionHoldItemId==='fixture-first',null,{timeout:10000});
    assert.equal(await page.evaluate(()=>state.remoteModePausedItem),null);
    await startsPlaying(page);
  });

test('Android cold start ignores a paused item left without an active return',
  {timeout:90000,skip:!nativePhoneAvailable}, async t => {
    // Remote was removed from Recents: no returnId, but stale handoff facts.
    const residue = {returnId:null, rescan:false, pausedItem:'fixture-first',
      resume:{itemId:'fixture-first', variantId:'p1_original', currentTime:0.5}};
    const {page} = await open(t,chromium,{platformBridge:true,sessionUser:false,liveFixture:true,startupReplies:[residue]});
    await page.waitForFunction(()=>state.manualTransitionHoldItemId==='fixture-first',null,{timeout:10000});
    await startsPlaying(page);
    const view = await playerView(page);
    assert.equal(view.hold,null);
    assert.equal(view.restore,null);
  });

test('Android cold start arms one ordinary countdown after a failed startup read',
  {timeout:90000,skip:!nativePhoneAvailable}, async t => {
    const {page} = await open(t,chromium,{platformBridge:true,sessionUser:false,liveFixture:true,startupReplies:['fail',{}]});
    await page.waitForFunction(()=>modeActions.filter(([action])=>action==='remote-mode-startup').length>=2,null,{timeout:15000});
    await startsPlaying(page);
    const view = await playerView(page);
    assert.equal(view.hold,null);
    assert.equal(view.deferred,null);
  });


// A slow device can become ready only after the 3 s startup watchdog failed the
// returning program. The return holds it paused, so the late readiness restores
// and reports its position; switching away again immediately carries it on.
test('Android return whose media is ready only after the startup watchdog keeps and reports its position',
  {timeout:150000,skip:!nativePhoneAvailable}, async t => {
    const {page,host,beforePage} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5,slowMediaMs:5000});
    await page.waitForFunction(()=>state.hostPlaybackSession?.failureStage==='media-readiness',null,{timeout:15000});
    await assertReturnHeldPaused(page,host,beforePage,0.5);
    assert.equal(await page.locator('.split-playback-start-overlay').isVisible(),false);
    // The watchdog cleared the periodic split sync; the recovery resumes it.
    assert.equal(await page.evaluate(()=>state.hostPlaybackSession.syncTimer!==null),true);
    await assertHandoffKeeps(await switchAgain(page),beforePage,0.5);
  });

// Switch away again through the real dialog and return the shell's hint.
async function switchAgain(page) {
  await page.locator('#android-remote-switch').click();
  const target = await scanLanHost(page);
  await page.locator('#android-remote-enter').click();
  await page.waitForFunction(()=>modeActions.some(([action])=>action==='enter-remote-mode'),null,{timeout:30000});
  assert.deepEqual((await page.evaluate(()=>modeActions)).at(-1),['enter-remote-mode',target,'fixture-first']);
  return (await page.evaluate(()=>modeResumes)).at(-1);
}
function assertHandoffKeeps(resume, beforePage, at) {
  assert.equal(resume.itemId,'fixture-first');
  assert.equal(resume.variantId,beforePage.playback_program.selected_audio_variant_id);
  assert.ok(Math.abs(resume.currentTime-at)<0.05,`handed off at ${resume.currentTime}`);
}

test('Android return switched away before Rust observes its restored program still hands off the position',
  {timeout:180000,skip:!nativePhoneAvailable}, async t => {
    // Immediately, while the late media still waits for the pending restore.
    {
      const {page,host,beforePage} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
        previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5,slowMediaMs:15000});
      await page.waitForFunction(()=>modeActions.some(([action])=>action==='complete-remote-return'));
      await page.waitForFunction(()=>state.hostPlaybackSession?.playbackRestore?.currentTime===0.5);
      assert.equal((await host.api('/api/state')).player_status,null);
      await assertHandoffKeeps(await switchAgain(page),beforePage,0.5);
    }
    // After the restore, while its first status report has not reached Rust.
    {
      const {page,host,beforePage} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
        previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5,slowMediaMs:1500});
      // Hold every status report: the media delay keeps the restore behind this route.
      await page.route('**/api/player/status', () => {});
      await page.waitForFunction(()=>state.hostPlaybackSession?.phase==='paused'
        && Math.abs(state.hostPlaybackSession.video.currentTime-0.5)<0.05,null,{timeout:15000});
      assert.equal((await host.api('/api/state')).player_status,null);
      await assertHandoffKeeps(await switchAgain(page),beforePage,0.5);
    }
  });

test('Android return whose play intent changed before its late readiness keeps the gesture path',
  {timeout:150000,skip:!nativePhoneAvailable}, async t => {
    const {page} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5,slowMediaMs:5000});
    await page.waitForFunction(()=>state.hostPlaybackSession?.failureStage==='media-readiness',null,{timeout:15000});
    // A controller play without a Host gesture while the media is still late.
    await page.evaluate(()=>{
      const session=state.hostPlaybackSession;
      setSplitPlaybackIntent(session.video,session.audio,true,{source:'presentation-controller-play'});
      window.playCalls=0;
      const play=HTMLMediaElement.prototype.play;
      HTMLMediaElement.prototype.play=function(){window.playCalls+=1;return play.call(this);};
    });
    await page.waitForFunction(()=>state.hostPlaybackSession.video.readyState>=2,null,{timeout:15000});
    await page.waitForTimeout(3000);
    const view = await page.evaluate(()=>{
      const session=state.hostPlaybackSession;
      return {phase:session.phase,committed:session.readyCommitted,plays:window.playCalls,paused:session.video.paused};
    });
    assert.deepEqual(view,{phase:'failed',committed:false,plays:0,paused:true});
    assert.equal(await page.locator('.split-playback-start-overlay').isVisible(),true);
  });

test('Android cold start whose media is ready only after the startup watchdog starts by itself',
  {timeout:90000,skip:!nativePhoneAvailable}, async t => {
    let release;const mediaGate = new Promise(resolve=>{release=resolve;});
    const {page,host} = await open(t,chromium,{platformBridge:true,sessionUser:false,liveFixture:true,mediaGate});
    await page.waitForFunction(()=>state.hostPlaybackSession?.failureStage==='media-readiness',null,{timeout:15000});
    // The up-next screen or the loading panel stands where the button was, and the same pair starts.
    assert.equal(await page.locator('.split-playback-start-overlay').isVisible(),false);
    assert.equal(await page.evaluate(()=>shouldHoldCurrentItemForTransition()
      ? !playerDelayOverlay().classList.contains('hidden') : !document.querySelector('.presentation-download-status').hidden),true);
    assert.equal((await host.api('/api/state')).player_status,null);
    await page.evaluate(()=>{const {video,audio}=state.hostPlaybackSession;window.latePair={session:state.hostPlaybackSession,video,audio};});
    await recordPlayAttempts(page);
    release();
    await startsPlaying(page);
    await assertFirstPlayAt(page,0);
    assert.deepEqual(await page.evaluate(()=>{const s=state.hostPlaybackSession;return [s===latePair.session&&s.video===latePair.video&&s.audio===latePair.audio,s.readyCommitCount];}),[true,1]);
    assert.equal(await page.locator('.split-playback-start-overlay').isVisible(),false);
  });

test('Android return switched away while its restarted cache is still pending carries the original position',
  {timeout:150000,skip:!nativePhoneAvailable}, async t => {
    const {page,host,processA} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      deferPublish:true,previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5});
    await page.waitForFunction(()=>modeActions.some(([action])=>action==='complete-remote-return'));
    // B reopened A's checkpoint without republishing: no cache, no selected variant, no position.
    const pending = await host.api('/api/state');
    assert.equal(pending.current_item.id,'fixture-first');
    assert.ok(!pending.playback_program?.selected_audio_variant_id,JSON.stringify(pending.playback_program));
    assert.equal(pending.player_status,null);
    assert.deepEqual(await switchAgain(page),
      {itemId:'fixture-first',variantId:processA.playback_program.selected_audio_variant_id,currentTime:0.5});
    // Publishing afterwards restores the same item and variant at that position, still paused.
    host.process.stdin.write(JSON.stringify({operation:'republish'})+'\n');
    await page.waitForFunction(()=>state.hostPlaybackSession?.phase==='paused'
      && Math.abs(state.hostPlaybackSession.video.currentTime-0.5)<0.05,null,{timeout:30000});
    assert.equal(await page.evaluate(()=>state.hostPlaybackSession.logicalPlayIntent),false);
  });

for (const action of ['play','toggle-play']) test(`Android return whose readiness failed waits for a Host tap after a LAN Remote ${action}`,
  {timeout:150000,skip:!nativePhoneAvailable}, async t => {
    const {page,host} = await open(t,chromium,{platformBridge:true,sessionUser:false,restartFixture:true,
      previousSession:'return',pausedItem:'fixture-first',resumeTime:0.5,slowMediaMs:5000});
    await page.waitForFunction(()=>state.hostPlaybackSession?.failureStage==='media-readiness',null,{timeout:15000});
    await recordPlayAttempts(page);
    // The Remote control endpoint of the real Rust Host, delivered to this page over its state stream.
    const {playback_generation} = await host.api('/api/state');
    await host.api('/api/player/control',{action,item_id:'fixture-first',playback_generation});
    await page.waitForFunction(()=>state.hostPlaybackSession.logicalPlayIntent===true,null,{timeout:10000});
    await page.waitForFunction(()=>state.hostPlaybackSession.video.readyState>=2,null,{timeout:15000});
    await page.waitForTimeout(3000);
    const view = await page.evaluate(()=>{
      const session=state.hostPlaybackSession;
      return {phase:session.phase,committed:session.readyCommitted,plays:window.playCalls,paused:session.video.paused};
    });
    assert.deepEqual(view,{phase:'failed',committed:false,plays:0,paused:true});
    // The Host tap then starts it through the existing gesture path.
    await page.locator('.split-playback-start-button').click();
    await startsPlaying(page);
    await assertFirstPlayAt(page,0.5);
    await waitFor(async()=>{
      const {player_status:status}=await host.api('/api/state');
      return status?.playback_generation===playback_generation && status.item_id==='fixture-first'
        && status.observed_phase==='playing' && status.is_paused===false
        && status.anchor.play_intent===true && status.current_time>=0.45;
    },'Rust observes the resumed program playing from the saved position');
  });
// Android Host UI audit (2026-12-08): rendered geometry on the 412px Pixel 6 viewport.
test('Android Settings/My switches keep the page frame still; hidden rows and pills stay consistent', {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{viewport:{width:412,height:842}});
  const frames=()=>page.evaluate(()=>[...document.querySelectorAll('#host-workspace-region,.host-content-region')].map(n=>Math.round(n.scrollTop)));
  // A switch input escaping its label made focus scrolling move an overflow-hidden
  // ancestor the user could not scroll back.
  const checkSwitches=async scope=>{
    for(const label of await page.locator(`${scope} label:is(.cache-preview-field,.cache-hires-field):visible`).all()){
      await label.scrollIntoViewIfNeeded();
      const placement=await label.evaluate(l=>{const i=l.querySelector('input'),a=i.getBoundingClientRect(),b=l.getBoundingClientRect();
        i.focus();return {id:i.id,inside:a.top>=b.top-.5&&a.bottom<=b.bottom+.5&&a.left>=b.left-.5&&a.right<=b.right+.5};});
      assert.ok(placement.inside,`${placement.id} stays inside its switch label`);
      assert.deepEqual(await frames(),[0,0],`focusing ${placement.id} leaves the bounded page frame unscrolled`);
      await page.evaluate(()=>document.activeElement?.blur());
    }
  };
  await go(page,'my');
  await page.locator('#android-account-slot').evaluate(n=>n.querySelector('.bbdown-login-panel')?.classList.remove('hidden'));
  await checkSwitches('#android-my-page');
  await page.locator('#android-open-settings').click();await settle(page);
  await checkSwitches('#host-workspace-settings');
  const view=await page.evaluate(()=>(document.getElementById('network-diagnostics-row').hidden=false,{
    leaked:[...document.querySelectorAll('#host-workspace-settings [hidden], #android-my-page [hidden]')]
      .filter(n=>getComputedStyle(n).display!=='none').map(n=>n.id||n.className),
    performance:getComputedStyle(document.getElementById('performance-diagnostics-row')).display,
    network:getComputedStyle(document.getElementById('network-diagnostics-row')).borderTopWidth,
    pills:['diagnostic-text-button','diagnostic-package-button'].map(id=>{const s=getComputedStyle(document.getElementById(id));return [s.backgroundColor,s.height,s.borderRadius];}),
    fieldTools:[document.getElementById('pool-contributor-key'),document.querySelector('.settings-compact-field'),document.getElementById('pool-contributor-save')].map(n=>n.getBoundingClientRect().height),
    peer:(s=>[s.backgroundColor,s.height,s.borderRadius])(getComputedStyle(document.getElementById('diagnostic-copy-button'))),
  }));
  assert.deepEqual(view.leaked,[],'platform rows hidden by attribute stay hidden');
  assert.equal(view.performance,'none','the desktop-only performance row stays hidden on Android');
  assert.equal(view.network,'0px','network diagnostics continues the Diagnostics group without a group divider');
  for(const pill of view.pills)assert.deepEqual(pill,view.peer,'settings tools share the visible compact pill');
  assert.deepEqual(view.fieldTools,[44,34,32],'the credential input takes the finger in 44px, its shell and its action look like the other compact controls');
});

test('Android playback dock, network-output stage and native window theme', {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{viewport:{width:412,height:842},liveFixture:true});
  await page.waitForFunction(()=>state.data.current_item&&document.querySelector('.split-playback-start-button'),null,{timeout:15000});
  const dock=await page.evaluate(()=>{
    window.auditMedia=[...document.querySelectorAll('#player-frame video, audio')];
    const tray=document.getElementById('stage-control-tray'),d=document.getElementById('android-host-dock').getBoundingClientRect();
    tray.scrollTop=40;
    return {endsAtDock:Math.abs(tray.getBoundingClientRect().bottom-d.top)<=1,
      owner:[[d.left+2,d.top+2],[d.right-2,d.bottom-2],[d.left+d.width/2,d.top+1]].every(([x,y])=>document.getElementById('android-host-dock').contains(document.elementFromPoint(x,y)))};
  });
  assert.ok(dock.endsAtDock,'the scrolling inline controls end at the floating dock (bounded scroll owner)');
  assert.ok(dock.owner,'the dock surface owns its area over the scrolled controls');
  const cast=await page.evaluate(()=>{
    state.data.media_output={...state.data.media_output,target:'native',desired_playing:true,position:1,duration:30};
    renderPresentationHostSurface();
    const frame=document.getElementById('player-frame').getBoundingClientRect(),list=document.getElementById('presentation-host-announcement');
    return {cast:document.body.classList.contains('is-presentation-control-host'),height:frame.height,width:frame.width,
      fits:list.scrollHeight<=list.clientHeight+1,mounted:auditMedia.length>0&&auditMedia.every(n=>n.isConnected)};
  });
  assert.ok(cast.cast);
  assert.ok(cast.height<cast.width*9/16-20,`a short next-song list does not reserve the 16:9 stage (${cast.height}px)`);
  assert.ok(cast.fits,'the next-song list remains complete');
  assert.ok(cast.mounted,'media nodes stay mounted');
  await page.evaluate(()=>{state.data.media_output={...state.data.media_output,target:'local'};renderPresentationHostSurface();});
  assert.equal(await page.locator('.split-playback-start-button').getAttribute('data-i18n'),'player.startPlayback');
  for(const language of ['en','ja']){
    await page.evaluate(language=>setLanguage(language),language);
    assert.equal(await page.locator('.split-playback-start-button').textContent(),await page.evaluate(()=>t('player.startPlayback')));
  }
  const bars=await page.evaluate(()=>{
    const sent=[],expected=[],bridge=window.BilikaraHostWindow,original=bridge.postMessage;
    bridge.postMessage=function(raw){if(String(raw).startsWith('system-bars:'))sent.push(raw);else return original.call(this,raw);};
    for(const theme of ['dark','blue','light']){
      applyTheme(theme);
      expected.push(`system-bars:${getComputedStyle(document.documentElement).getPropertyValue('--bg-middle').trim()}:${theme==='light'?'light':'dark'}`);
    }
    bridge.postMessage=original;
    return {sent,expected};
  });
  assert.deepEqual(bars.sent,bars.expected,'the native system bars follow the page background and contrast');
});

test('Android Remote switch actions and My output group order', {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{viewport:{width:412,height:842}});
  for(const id of ['android-remote-force','android-remote-close','android-remote-enter'])
    assert.notEqual(await page.locator('#'+id).evaluate(n=>getComputedStyle(n).borderTopStyle),'outset',`${id} uses the shared button surface`);
  await go(page,'my');
  const order=await page.evaluate(()=>[...document.getElementById('android-my-scroll').children]
    .filter(node=>node.matches('.android-my-card,.settings-section,#android-open-settings')).map(node=>node.id));
  assert.deepEqual(order,['android-settings-slot','android-account-slot','android-open-settings'],
    'My keeps runtime/account content before its single-row Settings entry');
});
test('Every automatic volume action keeps its label on one line inside its own button',{timeout:90000,skip:!nativePhoneAvailable},async t=>{
  const {page}=await open(t,chromium,{viewport:{width:360,height:740},platform:'android'});
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};});
  const context={item_incarnation_id:'a',artifact_set_id:'b',selected_audio_variant_id:'c',intent_revision:1,calibration_revision:1};
  const show=(language,patch)=>page.evaluate(async([language,patch,context])=>{
    setLanguage(language);
    state.data.automatic_volume={enabled:true,calibrated:true,scanner_available:true,analysis_reason:null,analysis_epoch:1,
      manual_override:false,reference_reason:'',can_reference:false,can_resume:false,host_controls:true,context,...patch};
    BilikaraVolumeControl.refreshAutomatic(document.getElementById('volume-slider'));
    if(!document.querySelector('.volume-adjust-popover[open]'))document.getElementById('volume-value').click();
    await Promise.allSettled(document.querySelector('.volume-adjust-popover').getAnimations().map(a=>a.finished));
    const section=document.querySelector('.volume-adjust-popover .automatic-volume-section');
    return {status:section.querySelector('[data-auto-status]').textContent,base:section.querySelector('[data-auto-base-text]').textContent,buttons:[...section.querySelectorAll('.automatic-volume-line:not([hidden]) > button')].filter(b=>!b.hidden).map(b=>{
      const range=document.createRange();range.selectNodeContents(b);const text=range.getBoundingClientRect(),box=b.getBoundingClientRect();
      return {text:b.textContent,lines:new Set([...range.getClientRects()].map(r=>Math.round(r.top))).size,inside:text.left>=box.left+7&&text.right<=box.right-7,end:Math.abs(box.right-section.getBoundingClientRect().right)<1,height:Math.round(box.height)};})};
  },[language,patch,context]);
  for(const language of ['zh','en','ja'])for(const [patch,count] of [
    [{status:'analyzing',reference_reason:'analyzing'},2],[{status:'manual',manual_override:true,can_reference:true,can_resume:true},2],
    // The very first song can be cancelled as well, before there is a reference.
    [{calibrated:false,status:'waiting_baseline',reference_reason:'analyzing'},2]]){
    const {status,base,buttons}=await show(language,patch);
    assert.equal(buttons.length,count,JSON.stringify({language,patch,buttons}));
    for(const b of buttons)assert.deepEqual({lines:b.lines,inside:b.inside,end:b.end,height:b.height},{lines:1,inside:true,end:true,height:32},JSON.stringify({language,b}));
    // With a reference already set, a new song under analysis does not ask for one.
    if(patch.status==='analyzing')assert.equal(status,await page.evaluate(()=>t('automaticVolume.status.analyzing')),language);
    // Its help names what each button does, one per line.
    assert.equal(await page.evaluate(()=>document.querySelectorAll('.volume-adjust-popover [role="tooltip"] .help-item > strong').length),2,language);
  }
});
test('A row menu goes from one line straight to two whole rows as the phone narrows',{timeout:90000,skip:!nativePhoneAvailable},async t=>{
  const {page}=await open(t,chromium,{viewport:{width:430,height:800},platform:'android'});
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};
    state.data.playlist=['ready','ready'].map((cache_status,i)=>({id:`row-${i}`,item_incarnation_id:`row-${i}`,display_title:`排队歌曲 ${i}`,requester_name:'Leo',cache_status}));
    render();activateHostWorkspace('queue');});
  // Labels are rarely whole pixels wide: 0.3px more than the rounded line must not push the last action down.
  await page.addStyleTag({content:'.song-actions.menu-content [data-action="play-now"]{flex:0 0 75.3px!important;padding:0!important}.song-actions.menu-content [data-action="move-next"]{flex:0 0 80px!important;padding:0!important}'});
  await settle(page);await page.locator('.song-item .menu-toggle').first().click();
  const menu=page.locator('.song-actions.menu-content:not(.hidden)');await menu.waitFor();
  const seen=[];
  for(let width=430;width>=380;width--){
    await page.setViewportSize({width,height:800});
    seen.push([width,await menu.evaluate(async n=>{
      for(let i=0;i<3;i++)await new Promise(requestAnimationFrame);
      const rows=new Map();for(const b of n.children)rows.set(b.offsetTop,(rows.get(b.offsetTop)||0)+1);return [...rows.values()].join('+');
    })]);
  }
  assert.equal(seen[0][1],'5',JSON.stringify(seen));assert.equal(seen.at(-1)[1],'2+3',JSON.stringify(seen));
  assert.deepEqual(seen.filter(([,rows])=>!['5','2+3'].includes(rows)),[],'no action stands alone');
  // A wide font leaves no row for both labels and removal: the first label joins the ordering pair, never a third row.
  await page.addStyleTag({content:'.song-actions.menu-content [data-action="play-now"]{flex-basis:96px!important}.song-actions.menu-content [data-action="move-next"]{flex-basis:104px!important}'});
  const wide=[];
  for(let width=430;width>=320;width-=10){
    await page.setViewportSize({width,height:800});
    wide.push([width,await menu.evaluate(async n=>{
      for(let i=0;i<3;i++)await new Promise(requestAnimationFrame);
      const rows=new Map(),box=n.getBoundingClientRect();for(const b of n.children)rows.set(b.offsetTop,(rows.get(b.offsetTop)||0)+1);
      return [[...rows.values()].join('+'),box.left>=0&&box.right<=innerWidth&&n.scrollWidth<=n.clientWidth];
    })]);
  }
  assert.equal(wide.at(-1)[1][0],'3+2',JSON.stringify(wide));
  assert.deepEqual(wide.filter(([,[rows,inside]])=>!inside||!['5','2+3','3+2'].includes(rows)),[],'wide labels still take two rows');
});
for(const [platform,viewport] of [['android',{width:800,height:1280}],['ios',{width:744,height:1133}]])
test(`a one-column tablet queue shows covers and a phone or two-column list keeps the title width, ${platform}`,{timeout:60000,skip:!nativePhoneAvailable},async t=>{
  const {page}=await open(t,chromium,{viewport,platform});
  await page.evaluate(()=>{
    state.eventSource?.close();fetchState=async()=>{};
    const song=(id,display_title)=>({id,item_incarnation_id:id,display_title,requester_name:'Leo',cache_status:'ready'});
    state.data.current_item=song('now','现在这首');state.data.playlist=[song('a','短歌名'),song('b','一首名字很长很长的歌'.repeat(6))];
    render();activateHostWorkspace('queue');
  });
  const layout=()=>page.evaluate(()=>[document.getElementById('queue-current'),...document.querySelectorAll('.song-item')].map(row=>{
    const box=n=>{const r=n.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height};};
    const cover=row.querySelector('.song-cover,.queue-current-cover'),title=row.querySelector('.song-title,.queue-current-title');
    return {row:box(row),cover:cover.checkVisibility()?box(cover):null,title:box(title)};
  }));
  await settle(page);
  const rows=await layout();
  assert.equal(rows.length,3);
  for(const {row,cover,title} of rows){
    assert.ok(cover,JSON.stringify(rows));
    assert.ok(Math.abs(cover.width-96)<1&&Math.abs(cover.height-54)<1,JSON.stringify(cover));
    assert.ok(cover.top>=row.top&&cover.bottom<=row.bottom&&cover.right<=title.left,JSON.stringify({row,cover,title}));
    assert.ok(Math.abs(cover.left-rows[1].cover.left)<14,'covers share the column of the current card');
  }
  for(const size of [{width:1280,height:800},{width:393,height:852}]){
    await page.setViewportSize(size);await settle(page);await page.evaluate(()=>activateHostWorkspace('queue'));await settle(page);
    assert.deepEqual((await layout()).map(row=>row.cover),[null,null,null],JSON.stringify(size));
  }
});
for(const [platform,viewport] of [['android',{width:360,height:800}],['ios',{width:375,height:812}],['desktop',{width:1024,height:768}]])
test(`Queue and history rows keep their status, metadata and menu actions together, ${platform} ${viewport.width}px`,{timeout:90000,skip:!nativePhoneAvailable},async t=>{
  const {page}=await open(t,chromium,{viewport,platform});
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};});
  for(const language of ['zh','en','ja']){
    await page.evaluate(async language=>{
      await setLanguage(language);
      state.data.playlist=['pending','downloading','failed','ready'].map((cache_status,i)=>({id:`row-${i}`,item_incarnation_id:`row-${i}`,display_title:`排队歌曲 ${i}`,requester_name:'Leo',cache_status}));
      state.data.history=['Leo','Alexandra Montgomery'].map((requester_name,i)=>({display_title:`历史歌曲 ${i}`,requester_name,requested_at:1700000000,request_count:3,original_url:`https://www.bilibili.com/video/BV17x411w7KC?p=${i+1}`}));
      render();activateHostWorkspace('queue');
    },language);
    await settle(page);
    const labels=await page.locator('.song-item').evaluateAll(rows=>rows.map(row=>{
      const label=row.querySelector('.song-size-label'),range=document.createRange();range.selectNodeContents(label);
      const text=range.getBoundingClientRect(),badge=row.querySelector('.song-progress-badge').getBoundingClientRect();
      return {text:label.textContent,right:text.right,main:row.querySelector('.song-main').getBoundingClientRect().left,badge:badge.left};
    }));
    assert.ok(labels.length>=4&&labels.every(l=>l.text&&l.right<=l.main+.5),`status words stay in the badge column: ${language} ${JSON.stringify(labels)}`);
    assert.ok(labels.every(l=>Math.abs(l.badge-labels[0].badge)<.5),`badges share one axis: ${language} ${JSON.stringify(labels)}`);
    await page.locator('.song-item .menu-toggle').first().click();
    const menu=page.locator('.song-actions.menu-content:not(.hidden)');
    await menu.evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
    const rows=await menu.evaluate(n=>{
      const rows=new Map();
      for(const b of n.children){const r=b.getBoundingClientRect(),y=Math.round(r.top+r.height/2);rows.set(y,[...(rows.get(y)||[]),b.dataset.action]);}
      return {rows:[...rows.values()],fits:n.scrollWidth<=n.clientWidth+1&&n.scrollHeight<=n.clientHeight+1};
    });
    const line=['move-up','move-down','play-now','move-next','remove'];
    assert.ok(JSON.stringify(rows.rows)===JSON.stringify([line])||JSON.stringify(rows.rows)===JSON.stringify([line.slice(0,2),line.slice(2)]),`one line or two whole rows: ${language} ${JSON.stringify(rows)}`);
    assert.ok(rows.fits,language+JSON.stringify(rows));
    await page.keyboard.press('Escape');await menu.waitFor({state:'hidden'});
    await page.evaluate(()=>activateHostWorkspace('history'));await settle(page);
    const history=await page.locator('.history-item').evaluateAll(rows=>rows.map(row=>{
      const box=n=>row.querySelector(n).getBoundingClientRect(),toggle=box('.menu-toggle'),time=box('.history-time'),name=box('.history-requester');
      return {right:toggle.right,center:toggle.top+toggle.height/2,top:time.top,bottom:Math.max(time.bottom,name.bottom),clear:name.right<=toggle.left};
    }));
    for(const row of history)assert.ok(row.clear&&row.center>=row.top-.5&&row.center<=row.bottom+.5&&Math.abs(row.right-history[0].right)<.5,`the menu shares the metadata line: ${language} ${JSON.stringify(history)}`);
  }
});
test('Android page title shows the ellipsis alone when one glyph and the ellipsis do not fit', {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{viewport:{width:412,height:842}});
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};});
  await go(page,'queue');await page.locator('[data-android-workspace="history"]').click();await settle(page);
  const view=async (width,language,fit=null,songs=12)=>{
    await page.setViewportSize({width,height:842});
    await page.evaluate(async([language,songs])=>{await setLanguage(language);renderListHeader(Array(12),Array(songs));
      document.getElementById('clear-history-button').classList.remove('hidden');await document.fonts.ready;
      for(let frame=0;frame<4;frame+=1)await new Promise(requestAnimationFrame);},[language,songs]);
    // The coalesced measurement follows the size/content change; wait for its state.
    await page.waitForFunction(fit=>(document.querySelector('#workspace-history-heading > [data-i18n]').dataset.headingFit??null)===fit,fit,{timeout:5000});
    return page.locator('#workspace-history-heading > [data-i18n]').evaluate(n=>({fit:n.dataset.headingFit??null,text:n.textContent,
      fits:n.scrollWidth<=n.clientWidth+.5,mark:getComputedStyle(n,'::after').content,count:document.getElementById('history-count').textContent}));
  };
  // At the ordinary text size a 320px page keeps the whole title: its count goes below it.
  assert.deepEqual(await view(320,'zh',null,120).then(v=>[v.fit,v.fits,v.text]),[null,true,'历史记录'],'320px Chinese keeps the complete title');
  // The system font size scales every size and line height; doubled, it leaves no
  // room for one glyph plus the ellipsis. The shared tokens stand in for it.
  const enlarge=scale=>page.evaluate(scale=>{const root=document.documentElement;
    for(const role of ['caption','help','passage','body','title','song','section','page','page-phone','card-title','list-title'])for(const name of [`--text-${role}`,`--text-${role}-line`]){
      root.style.removeProperty(name);const size=parseFloat(getComputedStyle(root).getPropertyValue(name));
      if(size&&scale!==1)root.style.setProperty(name,`${size*scale}px`);
    }},scale);
  await enlarge(2);
  const narrow=await view(320,'zh','ellipsis',120);
  assert.equal(narrow.fit,'ellipsis','320px Chinese with enlarged text: no room for one glyph plus the ellipsis');
  assert.equal(narrow.text,'历史记录','the DOM keeps the complete title');
  assert.match(narrow.mark,/…/);
  await enlarge(1);
  assert.deepEqual(await view(360,'ja').then(v=>[v.fit,v.fits,v.count]),[null,true,'(12曲)'],'360px Japanese keeps the complete title');
  const wide=await view(412,'ja');
  assert.deepEqual([wide.fit,wide.fits],[null,true],'412px Japanese: the complete title returns');
  assert.deepEqual(await view(393,'ja').then(v=>[v.fit,v.fits]),[null,true],'393px Japanese keeps the complete title');
  assert.deepEqual(await view(360,'zh').then(v=>[v.fit,v.fits]),[null,true],'360px Chinese keeps the complete title');
  assert.equal(await page.locator('#history-export-button').evaluate(n=>[...n.children].filter(c=>getComputedStyle(c).display!=='none').map(c=>c.textContent).join('')),'导出');
  await view(412,'ja');
  assert.equal(await page.locator('#history-export-button').evaluate(n=>[...n.children].filter(c=>getComputedStyle(c).display!=='none').map(c=>c.textContent).join('')),'出力');
  assert.deepEqual(await view(393,'en').then(v=>[v.fit,v.fits]),[null,true],'393px English keeps the complete title');
});
test('Android network-output stage keeps the next-song list inside a tight stage, in fullscreen and after a scene render', {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{viewport:{width:360,height:734},liveFixture:true});
  await page.waitForFunction(()=>state.data.current_item&&state.data.playlist?.length>=1&&document.querySelector('#player-frame video'),null,{timeout:15000});
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};window.stageMedia=[...document.querySelectorAll('#player-frame video, audio')];});
  const cast=pending=>page.evaluate(pending=>{
    const base=state.data.playlist[0];
    state.data.playlist=Array.from({length:pending},(_,i)=>({...base,id:`stage-${i}`,item_incarnation_id:`stage-${i}`,title:`Pending fixture song ${i+1}`}));
    state.data.media_output={...state.data.media_output,target:'native',desired_playing:true,position:1,duration:30};
    renderPresentationHostSurface();
  },pending);
  const geometry=()=>page.evaluate(()=>{
    const frame=document.getElementById('player-frame').getBoundingClientRect(),list=document.getElementById('presentation-host-announcement');
    const box=list.getBoundingClientRect(),heading=list.querySelector('.player-delay-heading')?.getBoundingClientRect();
    return {frame:{top:frame.top,bottom:frame.bottom,height:frame.height,width:frame.width},list:{top:box.top,bottom:box.bottom,height:box.height},
      heading:heading&&{top:heading.top,height:heading.height},scrollable:list.scrollHeight>list.clientHeight+1,overflow:getComputedStyle(list).overflowY,
      mounted:stageMedia.length>0&&stageMedia.every(n=>n.isConnected)};
  });
  // 360x734 as reported; 360x640 forces the flexed (compressed) stage here.
  for(const height of [734,640])for(const pending of [2,5]){
    await page.setViewportSize({width:360,height});
    await cast(pending);
    const g=await geometry();
    assert.ok(g.list.top>=g.frame.top-.5&&g.list.bottom<=g.frame.bottom+.5,`${height}px/${pending} pending: the list stays inside the stage ${JSON.stringify(g)}`);
    assert.ok(g.heading&&g.heading.height>0&&g.heading.top>=g.list.top-.5,`${height}px/${pending} pending: the heading is not cut ${JSON.stringify(g)}`);
    if(g.scrollable)assert.equal(g.overflow,'auto','an overflowing list scrolls within itself');
    assert.ok(g.mounted,'media nodes stay mounted');
  }
  // Fullscreen keeps its own stage layout: no portrait 16:9 cap on the list.
  await page.evaluate(()=>{document.querySelector('.player-panel').classList.add('is-tauri-fullscreen');});
  const full=await geometry();
  assert.ok(full.list.height>=full.frame.height-1,`fullscreen: the list fills the stage ${JSON.stringify(full)}`);
  assert.ok(full.frame.height>full.frame.width*9/16+1,`fullscreen: the stage is not held at the portrait 16:9 cap ${JSON.stringify(full)}`);
  await page.evaluate(()=>{document.querySelector('.player-panel').classList.remove('is-tauri-fullscreen');});
  // After a reload under network output the stage's own overlay does not exist
  // yet when the scene first renders; it must not take over the nested list.
  await page.evaluate(()=>{
    for(const own of [...document.getElementById('player-frame').children].filter(n=>n.matches('.player-delay-overlay')))own.remove();
    renderCurrentPresentationScene();
  });
  const scene=await page.evaluate(()=>{const overlay=document.querySelector('#presentation-host-announcement .presentation-host-next-song-overlay');
    return {compact:overlay.classList.contains('is-compact'),heading:overlay.querySelector('.player-delay-heading').getBoundingClientRect().height,
      own:[...document.getElementById('player-frame').children].filter(n=>n.matches('.player-delay-overlay')).length};});
  assert.equal(scene.compact,false,'the next-song list keeps its content after a scene render');
  assert.ok(scene.heading>0);
  assert.equal(scene.own,1,'the player frame keeps its own direct overlay');
  // The 412px single-pending stage still sizes to its short list.
  await page.setViewportSize({width:412,height:842});await cast(1);
  const wide=await geometry();
  assert.ok(wide.frame.height<wide.frame.width*9/16-20,`412px: a short list does not reserve the 16:9 stage ${JSON.stringify(wide)}`);
});

test('Android phone volume buttons step exactly, merge rapid presses and keep media nodes', {timeout:90000,skip:!nativePhoneAvailable}, async t=>{
  const {page}=await open(t,chromium,{viewport:{width:360,height:734},liveFixture:true});
  await page.waitForFunction(()=>state.data.current_item&&document.querySelector('.split-playback-start-button'),null,{timeout:15000});
  const layout=await page.evaluate(()=>{
    window.auditMedia=[...document.querySelectorAll('#player-frame video, audio')];
    const box=n=>{const r=n.getBoundingClientRect();return {l:r.left,r:r.right,t:r.top,b:r.bottom,w:r.width,h:r.height,cy:r.top+r.height/2};};
    const row=document.querySelector('#volume-panel .volume-controls');
    const steps=[...row.querySelectorAll('[data-volume-inline-step]')];
    const parts=[document.getElementById('volume-mute-button'),...steps,document.getElementById('volume-value')];
    const style=n=>{const c=getComputedStyle(n);return [c.fontSize,c.fontWeight,c.borderRadius,c.borderTopWidth,c.backgroundColor].join('|');};
    return {boxes:parts.map(box),row:box(row),panel:box(document.getElementById('volume-panel')),
      same:steps.every(n=>style(n)===style(document.getElementById('key-shift-dec-button'))),
      font:getComputedStyle(steps[0]).fontSize,text:steps.map(n=>n.textContent),slider:row.querySelector('.volume-range-wrap').getClientRects().length};
  });
  const [mute,...rest]=layout.boxes,value=rest.at(-1),steps=rest.slice(0,-1);
  assert.equal(layout.slider,0,'an Android Host starts with buttons in place of the slider');
  for(const [i,b] of steps.entries())assert.ok(b.w>=44&&Math.abs(b.h-44)<=0.5,`step ${i} is a 44px target ${JSON.stringify(b)}`);
  assert.ok(layout.boxes.every(b=>Math.abs(b.cy-mute.cy)<=1),`one row ${JSON.stringify(layout.boxes)}`);
  assert.ok(layout.boxes.every((b,i)=>!i||layout.boxes[i-1].r<=b.l+0.5),'mute, four steps, value in order without overlap');
  assert.ok(value.r<=layout.panel.r+0.5&&mute.l>=layout.panel.l-0.5,'the row stays inside its panel');
  assert.ok(layout.same,'the steps reuse the key-shift step definition');
  assert.equal(layout.font,'16px');
  assert.deepEqual(layout.text,['-5','-1','+1','+5']);
  // Single presses step, unmute through the shared commit rule and persist.
  const press=async(direction,times=1)=>page.evaluate(({direction,times})=>{
    const button=document.querySelector(`[data-volume-inline-step="${direction}"]`);
    for(let i=0;i<times;i+=1)button.click();
    return {local:Math.round(state.localPlayerVolume*100),muted:state.localPlayerMuted,slider:document.getElementById('volume-slider').value,
      value:document.getElementById('volume-value').textContent,boosted:document.querySelector('#volume-panel .volume-control').classList.contains('is-boosted')};
  },{direction,times});
  const persisted=percent=>page.waitForFunction(p=>state.data.player_settings.volume_percent===p&&!state.playerSettingsWriteActive&&!(state.playerSettingsWrites||[]).length,percent,{timeout:10000});
  await page.evaluate(()=>setLocalPlayerVolumeAndMuted(0.53,true));await persisted(53);
  assert.deepEqual(await press(5),{local:58,muted:false,slider:'58',value:'58%',boosted:false},'muted 53% +5 unmutes to 58%');
  await persisted(58);
  assert.equal(await page.evaluate(()=>state.data.player_settings.is_muted),false);
  assert.equal((await press(-1)).local,57);await persisted(57);
  await page.evaluate(()=>setLocalPlayerVolumeAndMuted(0.9,false));await persisted(90);
  // Rapid presses step from the latest local value and merge their writes.
  await page.evaluate(()=>{window.volumeWrites=0;const f=window.fetch;window.fetch=function(url,...rest){if(String(url).includes('/api/player/volume'))window.volumeWrites+=1;return f.call(this,url,...rest);};});
  assert.deepEqual(await press(5,8),{local:130,muted:false,slider:'100',value:'130%',boosted:true},'eight presses from 90% reach 130% and mark the boost range');
  await persisted(130);
  const writes=await page.evaluate(()=>window.volumeWrites);
  assert.ok(writes>=1&&writes<=2,`eight presses are merged into at most two writes (${writes})`);
  // Bounds disable the step that cannot move.
  await page.evaluate(()=>setLocalPlayerVolumeAndMuted(4.98,false));await persisted(498);
  assert.equal((await press(5)).local,500);await persisted(500);
  assert.equal(await page.locator('[data-volume-inline-step="1"]').isDisabled(),true);
  await page.evaluate(()=>setLocalPlayerVolumeAndMuted(0.05,true));await persisted(5);
  const zero=await press(-5);
  assert.equal(zero.local,0);assert.equal(zero.muted,true,'reaching 0% keeps the existing mute state');
  await persisted(0);
  assert.equal(await page.locator('[data-volume-inline-step="-1"]').isDisabled(),true);
  assert.equal(await page.locator('[data-volume-inline-step="1"]').isDisabled(),false);
  // Localized accessible names follow the language in place.
  for(const [language,labels] of [['zh',['音量减 5%','音量加 1%']],['en',['Volume down 5%','Volume up 1%']],['ja',['音量を 5% 下げる','音量を 1% 上げる']]]){
    await page.evaluate(language=>setLanguage(language),language);
    assert.deepEqual(await page.evaluate(()=>[-5,1].map(d=>{const b=document.querySelector(`[data-volume-inline-step="${d}"]`);return [b.getAttribute('aria-label'),b.title];})),
      labels.map(label=>[label,label]),language);
  }
  assert.ok(await page.evaluate(()=>auditMedia.length>0&&auditMedia.every(n=>n.isConnected)
    &&[...document.querySelectorAll('#player-frame video, audio')].every(n=>auditMedia.includes(n))),'media nodes are neither recreated nor removed');
  // The switch in the volume editor brings the slider back without its former -/+.
  await page.locator('#volume-value').click();
  await page.locator('.volume-adjust-popover[open] .volume-display-row').click();
  assert.deepEqual(await page.evaluate(()=>['.volume-range-wrap','.volume-inline-steps'].map(s=>document.querySelector('#volume-panel '+s).getClientRects().length)),[1,0]);
  assert.equal(await page.evaluate(()=>localStorage.getItem('bilikara.volume.display')),'slider');
});
