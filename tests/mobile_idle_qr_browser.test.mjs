// Real Host web presentation; platform markers exercise the shipped shared
// layout. Linux WebKit is not an iPhone/iPad or a UIKit device qualification.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {createRequire} from 'node:module';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const qrcode = createRequire(import.meta.url)('../static/qrcode-generator.js');

const skip = process.platform !== 'linux' && !process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY
  && 'Requires the real native Host fixture';
let alpha;
before(async () => { if (!skip) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout:300000});

async function open(t, engine, platform) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-idle-qr-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive:true, force:true}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name:'QR fixture'});
  browser = await engine.launch();
  const context = await browser.newContext({viewport:platform==='desktop'?{width:1366,height:900}:{width:393,height:844}, hasTouch:platform!=='desktop'});
  await context.addCookies([...host.cookies].map(([name,value]) => ({name,value,url:host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body:(await response.text()).replace('data-host-platform="android"', `data-host-platform="${platform}"`)});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.setDefaultTimeout(12000);
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.hasValidStateResponse);
  // The sandbox has no physical LAN. Supply only the same routed-address/QR
  // presentation snapshot as the existing desktop idle-QR browser contract.
  const code = qrcode(0,'M');
  code.addData('http://192.168.20.4:22367/remote'); code.make();
  const qr = 'data:image/svg+xml;base64,' + Buffer.from(code.createSvgTag({cellSize:4,margin:16,scalable:false})).toString('base64');
  await page.evaluate(qr => {
    state.eventSource?.close(); fetchState = async () => false;
    state.data.remote_access = {preferred_url:'http://192.168.20.4:22367/remote',local_url:'http://192.168.20.4:22367/remote',qr_image:qr,connected_count:0};
    renderRemoteAccess(state.data.remote_access);
    renderEmptyHostPlaybackState();
  }, qr);
  await page.waitForFunction(() => document.getElementById('stage-invite-qr-image')?.dataset.qrState === 'loaded');
  await page.evaluate(() => {
    window.__idleQrNode = elements.stageInviteQrImage;
    window.__idleQrSource = elements.stageInviteQrImage.src;
  });
  t.after(() => assert.deepEqual(errors, []));
  return page;
}

const settled = page => page.evaluate(async () => {
  await document.fonts.ready;
  await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getComputedTiming().iterations !== Infinity).map(a => a.finished));
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
});

for (const platform of ['android','desktop']) test(platform+' idle QR opens its existing fullscreen menu and restores the windowed entry on exit', {skip,timeout:60000}, async t => {
  const page = await open(t, chromium, platform);
  await page.emulateMedia({reducedMotion:'reduce'});
  // The last playing/caching item can finish while the real player panel stays
  // in DOM fullscreen. Its menu must remain inside that fullscreen subtree.
  await page.evaluate(() => {
    state.data.current_item = {id:'fullscreen-qr-item',cache_status:'downloading'};
    renderPlayerFullscreenButton();
  });
  await page.locator('#player-fullscreen-button').click();
  await page.waitForFunction(() => document.fullscreenElement === elements.playerPanel);
  await page.evaluate(() => {
    state.data.current_item = null; state.data.playlist = [];
    renderEmptyHostPlaybackState(); renderPlayerFullscreenButton();
  });
  const invite = page.locator('#stage-invite-remote');
  assert.deepEqual(await invite.evaluate(n => [n.getBoundingClientRect().height, getComputedStyle(n).borderRadius]), [44, '14px']);
  await invite.press('Enter');
  const trigger = page.locator(platform==='desktop'?'#player-fullscreen-button':'#android-fullscreen-remote-button');
  assert.ok(await trigger.isVisible());
  assert.deepEqual(await trigger.evaluate(node=>node.getAnimations().filter(a=>a.id==='phone-access-emphasis')
    .map(a=>new Set(a.effect.getKeyframes().map(k=>k.backgroundColor)).size)),[1]);
  await settled(page);
  assert.deepEqual(await page.evaluate(() => {
    const popup = elements.playerFullscreenRemotePopover, bounds = popup.getBoundingClientRect();
    return {controls:elements.stageInviteRemoteButton.getAttribute('aria-controls'),
      expanded:elements.stageInviteRemoteButton.getAttribute('aria-expanded'),
      inside:document.fullscreenElement.contains(popup),
      hittable:popup.contains(document.elementFromPoint(bounds.left+20,bounds.top+20)),
      fullscreenPinned:state.playerFullscreenRemotePinned,windowedPinned:state.remoteQrPinned,
      focus:document.activeElement.id};
  }), {controls:'player-fullscreen-remote-popover',expanded:'true',inside:true,hittable:true,
    fullscreenPinned:true,windowedPinned:false,focus:'player-fullscreen-remote-popover'});
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !state.playerFullscreenRemotePinned);
  assert.equal(await page.locator('#stage-invite-remote').getAttribute('aria-expanded'),'false');
  if (await page.evaluate(() => Boolean(document.fullscreenElement))) await page.evaluate(() => document.exitFullscreen());
  await page.waitForFunction(() => !document.fullscreenElement);
  await settled(page);
  await page.locator('#stage-invite-remote').click();
  assert.equal(await page.locator('#stage-invite-remote').getAttribute('aria-controls'),'remote-mini-popover');
  assert.equal(await page.locator('#stage-invite-remote').getAttribute('aria-expanded'),'true');
  assert.equal(await page.locator('#remote-mini-popover').isVisible(),true);
  assert.equal(await page.evaluate(() => document.activeElement.id),'remote-mini-popover');
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#stage-invite-remote').getAttribute('aria-expanded'),'false');
});

for (const [engine, platform] of [[chromium,'android'], [webkit,'ios'], [chromium,'desktop']]) {
  test(`${platform} idle stage reuses its QR and phone menu without hiding cache preparation`, {skip,timeout:90000}, async t => {
    const page = await open(t, engine, platform);
    const viewports = platform === 'desktop' ? [{width:1366,height:900}]
      : [{width:320,height:568},{width:393,height:844},{width:768,height:1024},{width:1366,height:900}];
    for (const viewport of viewports) {
      await page.setViewportSize(viewport);
      await settled(page);
      for (const language of ['zh','en','ja']) {
        await page.evaluate(language => setLanguage(language), language);
        await settled(page);
        const geometry = await page.evaluate(() => {
          const bounds = node => { const r=node.getBoundingClientRect(); return {left:r.left,top:r.top,right:r.right,bottom:r.bottom,width:r.width,height:r.height}; };
          return {portrait:document.documentElement.dataset.hostLayout === 'portrait', frame:bounds(elements.playerFrame),
            qr:bounds(elements.stageInviteQrImage), invite:bounds(elements.stageInvite), button:bounds(elements.stageInviteRemoteButton),
            radius:getComputedStyle(elements.stageInviteRemoteButton).borderRadius,
            link:bounds(elements.stageInviteUrl), loaded:elements.stageInviteQrImage.dataset.qrState,
            identity:elements.stageInviteQrImage === window.__idleQrNode && elements.stageInviteQrImage.src === window.__idleQrSource};
        });
        assert.equal(geometry.loaded,'loaded');
        assert.equal(geometry.identity,true,'the same QR/image and native source survive layout/language changes');
        for (const key of ['qr','link','button']) {
          const box=geometry[key], frame=geometry.frame;
          assert.ok(box.width>0 && box.height>0, `${platform} ${viewport.width} ${language}: ${key} visible`);
          assert.ok(box.left>=frame.left && box.right<=frame.right+1 && box.top>=frame.top && box.bottom<=frame.bottom+1,
            `${platform} ${viewport.width} ${language}: ${key} fits stage ${JSON.stringify(geometry)}`);
        }
        {
          assert.deepEqual([geometry.button.height,geometry.radius],[44,'14px'],'ordinary phone-access button');
          const original = await page.locator('#remote-mini-trigger').boundingBox();
          await page.locator('#stage-invite-remote').click();
          assert.equal(await page.locator('#remote-mini-trigger').getAttribute('aria-expanded'),'true');
          assert.deepEqual(await page.locator('#remote-mini-trigger').boundingBox(),original,'the cue keeps the menu anchor fixed');
          assert.equal(await page.locator('#stage-invite-remote').getAttribute('aria-expanded'),'true');
          assert.equal(await page.locator('#remote-mini-trigger').evaluate(n=>n.getAnimations().filter(a=>a.id==='phone-access-emphasis').length),1);
          await page.keyboard.press('Escape');
          assert.equal(await page.locator('#remote-mini-trigger').getAttribute('aria-expanded'),'false');
          assert.equal(await page.evaluate(()=>document.activeElement.id),'stage-invite-remote');
        }
      }
      if (process.env.BILIKARA_IDLE_QR_EVIDENCE) {
        mkdirSync(process.env.BILIKARA_IDLE_QR_EVIDENCE,{recursive:true});
        await page.screenshot({path:path.join(process.env.BILIKARA_IDLE_QR_EVIDENCE,`${platform}-${viewport.width}.png`)});
      }
    }
    await page.evaluate(() => {
      // Inspect authorized presentation snapshots without starting a download.
      state.eventSource?.close(); fetchState = async () => false;
      state.data.current_item = {id:'qr-cache-fixture',cache_status:'downloading'};
      state.data.playlist = [];
      renderEmptyHostPlaybackState();
    });
    assert.equal(await page.locator('#player-frame #stage-invite').count(),0,'a current cache item without a published program cannot show the empty-queue invitation');
    await page.evaluate(() => renderPreparingHostPlaybackState(state.data.current_item));
    assert.equal(await page.locator('#player-frame .empty-state:not(.is-idle) .empty-hint').isVisible(),true,'cache preparation keeps its own compact log');
    await page.evaluate(() => {state.data.current_item=null;state.data.playlist=[{id:'queued'}];renderEmptyHostPlaybackState();});
    assert.equal(await page.locator('#player-frame #stage-invite').count(),0,'a pending queue is not the idle invitation');
    await page.evaluate(() => {state.data.playlist=[];renderEmptyHostPlaybackState();});
    assert.equal(await page.evaluate(() => elements.stageInviteQrImage === window.__idleQrNode && elements.stageInviteQrImage.src === window.__idleQrSource),true);
    assert.equal(await page.locator('#player-frame #stage-invite').isVisible(),true);
    await page.evaluate(() => {state.data.remote_access={};renderRemoteAccess({});});
    assert.equal(await page.locator('#stage-invite').isVisible(),false,'an unavailable address retains the existing idle guidance');
    assert.equal(await page.locator('#player-frame .empty-state > p').isVisible(),true);
  });
}
