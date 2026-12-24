import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { chromium } from 'playwright';
import { HttpClient, RunningHost, isolatedEnvironment } from './native_host_support.mjs';
import { buildNativeAlpha } from './native_runtime_artifacts.mjs';

test('Host network preference, authorized byte counters, warning and toolbar geometry', {timeout: 180000}, async t => {
  const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  const directory = mkdtempSync(path.join(tmpdir(), 'network-diagnostics-'));
  let host, browser;
  try {
    const start = () => RunningHost.start(binary, directory, [directory, path.resolve('static')], isolatedEnvironment(directory), true);
    host = await start();
    const endpoint = '/api/diagnostics/network';
    const initial = await host.api('/api/state');
    assert.equal(initial.network_diagnostics_enabled, false);
    assert.equal(await host.api(endpoint), null);
    const remote = new HttpClient(host.base);
    await remote.request(initial.remote_access.local_url);
    assert.equal((await remote.request(endpoint)).status, 403);
    assert.equal((await remote.request(endpoint, {enabled:true})).status, 403);
    assert.equal((await remote.api('/api/state')).network_diagnostics_enabled, undefined);
    await host.api(endpoint, {enabled:true});
    await remote.api('/api/state');
    await remote.request('/api/diagnostics/network/channel', {up:4000000, down:4000000});
    await delay(1100);
    const measured = await host.api(endpoint);
    assert.ok(measured.remote_up > 0 && measured.remote_down > 0 && measured.remote_up < 4000000);
    assert.equal(measured.cast_up, 0);
    assert.equal(measured.receiver, null);
    await host.close(); host = await start();
    assert.equal((await host.api('/api/state')).network_diagnostics_enabled, true);
    await host.api(endpoint, {enabled:false});
    await host.api('/api/ui-language', {language:'zh'});
    browser = await chromium.launch(process.env.BILIKARA_TEST_BROWSER_EXECUTABLE
      ? { executablePath: process.env.BILIKARA_TEST_BROWSER_EXECUTABLE } : {});
    const context = await browser.newContext({viewport:{width:1440,height:900},hasTouch:true});
    await context.addCookies([...host.cookies].map(([name, value]) => ({ name, value, url: host.base })));
    await context.addInitScript(() => {
      localStorage.setItem('bilikara.update.automatic', 'false');
      window.BilikaraHostWindow = { postMessage(raw) {
        if (['enter','exit'].includes(raw)) return;
        const {id} = JSON.parse(raw);
        queueMicrotask(() => this.onmessage({ data:JSON.stringify({id,ok:true,data:{layout:'auto',orientation:'system'}}) }));
      }};
    });
    let polls = [];
    let poor = true, download = 1048576, desktopShell = true;
    await context.route('**/*', async route => {
      const url = new URL(route.request().url());
      if (url.origin !== host.base) return route.abort();
      if (desktopShell && url.pathname === '/') {
        const response = await route.fetch();
        return route.fulfill({response, body:(await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
      }
      if (url.pathname === endpoint && route.request().method() === 'GET') {
        polls.push(performance.now());
        // No physical receiver in this fixture. Keep the preference/transport real.
        return route.fulfill({json:{ok:true,data:{remote_up:6144,remote_down:256,cast_up:1352663,
          cast_down:128,download,receiver:poor ? {poor:true,rtt_ms:310,lost:2,samples:10,loss_percent:20}
            : {poor:false,rtt_ms:10,lost:0,samples:10,loss_percent:0}}}});
      }
      return route.continue();
    });
    const page = await context.newPage();
    const device = await context.newCDPSession(page);
    await device.send('Emulation.setTouchEmulationEnabled', {enabled:false});
    page.setDefaultTimeout(10000);
    await page.goto(host.base);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.hasValidStateResponse);
    await page.locator('#work-rail-settings').click();
    assert.equal(await page.locator('#network-status').isVisible(), false);
    assert.equal(polls.length, 0);
    const label = page.locator('label[for="network-diagnostics-toggle"]');
    await page.evaluate(() => { document.body.dataset.tauriPlatform = 'windows'; });
    await label.click();
    const button = page.locator('#network-status-button');
    await button.waitFor();
    await page.locator('#network-status.is-pinned').waitFor();
    assert.match(await page.locator('#network-status-advice').innerText(), /Host 的热点/);
    assert.match(await page.locator('#network-status-readings').innerText(), /310 ms/);
    const line = page.locator('#network-status-summary');
    assert.match(await line.textContent(), /^↑1\.3 ↓[\d.]+ MiB\/s$/, 'one line with everything sent and received');
    assert.ok(await line.evaluate(node => node.getBoundingClientRect().height <= 20 && node.scrollWidth <= node.clientWidth));
    const geometry = async () => {
      const result = await button.evaluate(node => {
        const box = node.getBoundingClientRect();
        const others = Array.from(document.querySelectorAll('.topbar button')).filter(other =>
          other !== node && !other.closest('.remote-mini-popover,.status-chip-popover') && other.offsetWidth > 0);
        return {width:box.width,height:box.height,inside:box.left>=0 && box.right<=innerWidth+1 && box.right>=innerWidth*0.85,
          overlaps:others.filter(other => {
            const r = other.getBoundingClientRect();
            return r.width && r.height && box.left<r.right-1 && box.right>r.left+1 && box.top<r.bottom-1 && box.bottom>r.top+1;
          }).map(n=>n.id)};
      });
      assert.ok(result.width>=44 && result.height>=44 && result.inside, JSON.stringify(result));
      assert.deepEqual(result.overlaps, []);
      // Shown only now and then, so the style checks of the page never meet it:
      // the same surface as the menu beside it, and text from the common table.
      const look = await page.evaluate(() => {
        const surface = node => { const {height, borderRadius, borderTopWidth, backgroundColor} = getComputedStyle(node); return {height, borderRadius, borderTopWidth, backgroundColor}; };
        const text = selector => { const {fontSize, fontWeight, color} = getComputedStyle(document.querySelector(selector)); return {fontSize, fontWeight, color}; };
        return {button:surface(document.getElementById('network-status-button')), menu:surface(document.querySelector('.topbar .remote-mini-control')),
          text:text('#network-status-summary'), label:text('.topbar .remote-mini-trigger .control-label')};
      });
      assert.deepEqual(look.button, look.menu);
      // A poor network is red, in the color of every other warning.
      if (poor) look.label.color = await page.evaluate(() => {
        const probe = document.body.appendChild(document.createElement('i')); probe.style.color = 'var(--danger-btn-color)';
        const {color} = getComputedStyle(probe); probe.remove(); return color;
      });
      assert.deepEqual(look.text, look.label);
    };
    const screenshot = async name => {
      const output = process.env.BILIKARA_TEST_NETWORK_SCREENSHOTS;
      await page.waitForFunction(() => getComputedStyle(document.getElementById('network-status-detail')).opacity === '1');
      if (output) await page.screenshot({path:path.join(output,name+'.png'),mask:[page.locator('#remote-mini-qr-image')]});
    };
    await geometry(); await screenshot('network-desktop');
    // It looks like its neighbours, and its line stands inside it.
    const look = await button.evaluate(node => {
      const own = getComputedStyle(node), chip = getComputedStyle(document.getElementById('presentation-settings'));
      const summary = document.getElementById('network-status-summary'), box = node.getBoundingClientRect(), text = summary.getBoundingClientRect();
      return {same: ['borderTopLeftRadius', 'backgroundColor', 'opacity', 'transform'].filter(name => own[name] !== chip[name]),
        rates: (summary.textContent.match(/[↑↓]/g) || []).length, inside: text.top >= box.top && text.bottom <= box.bottom && text.right <= box.right};
    });
    assert.deepEqual(look, {same: [], rates: 2, inside: true});
    await button.click();
    assert.equal(await button.getAttribute('aria-expanded'), 'false');
    await page.setViewportSize({width:700,height:650});
    await geometry();
    assert.equal(await page.locator('#network-status-summary').isVisible(), false);
    await device.send('Emulation.setTouchEmulationEnabled', {enabled:true});
    await page.setViewportSize({width:390,height:844});
    // Each document owns its poll deadline. The Android reload starts a new one.
    const desktopPolls = polls;
    polls = [];
    desktopShell = false;
    await page.reload();
    await page.waitForFunction(() => state.hasValidStateResponse && BilikaraHostLayout.isPortrait());
    await page.evaluate(() => {window.originalMedia = Array.from(document.querySelectorAll('video,audio'));});
    await page.locator('[data-android-page="playback"]').click();
    const access = page.locator('#remote-mini-trigger');
    for (const width of [412,360]) {
      await page.setViewportSize({width,height:844});
      await geometry();
      const layout = await page.evaluate(() => {
        const rect = id => document.getElementById(id).getBoundingClientRect();
        const remote = rect('remote-mini-trigger'), pulse = rect('network-status-button');
        return {touch:matchMedia('(pointer: coarse)').matches, remote:[remote.width,remote.height],
          pulse:[pulse.width,pulse.height], gap:pulse.left-remote.right, inset:innerWidth-pulse.right,
          toolbarInset:parseFloat(getComputedStyle(document.querySelector('.topbar')).paddingRight)};
      });
      assert.ok(layout.touch && layout.remote.concat(layout.pulse).every(size => size >= 44), JSON.stringify(layout));
      assert.ok(layout.gap >= 8 && layout.inset >= 14, JSON.stringify(layout));
      assert.equal(layout.inset,layout.toolbarInset);
      t.diagnostic(`${width}px phone toolbar: access ${layout.remote.join('×')}, diagnostics ${layout.pulse.join('×')}, gap ${layout.gap}px, right inset ${layout.inset}px`);
    }
    await button.click();
    await page.locator('#network-status.is-pinned').waitFor();
    await screenshot('network-android');
    const back = () => page.evaluate(() => window.bilikaraHostBack());
    assert.equal(await back(),true);
    assert.equal(await button.getAttribute('aria-expanded'),'false');
    // Recovery rearms automatic advice. An open menu consumes the next warning without losing telemetry.
    poor = false;
    await page.locator('#network-status[data-poor="false"]').waitFor();
    await access.tap();
    assert.equal(await access.getAttribute('aria-expanded'),'true');
    poor = true;
    await page.locator('#network-status[data-poor="true"]').waitFor();
    assert.equal(await button.getAttribute('aria-expanded'),'false');
    assert.equal(await page.evaluate(() => setCacheAdvancedInfoVisible(document.getElementById('network-status'), {pinned:true})), false);
    assert.equal(await access.getAttribute('aria-expanded'),'true');
    assert.equal(await back(),true);
    assert.equal(await access.getAttribute('aria-expanded'),'false');
    await page.waitForResponse(r => new URL(r.url()).pathname === endpoint && r.request().method() === 'GET');
    assert.equal(await button.getAttribute('aria-expanded'),'false','stale advice stays dismissed');
    await button.tap();
    assert.equal(await button.getAttribute('aria-expanded'),'true');
    await access.tap();
    assert.equal(await button.getAttribute('aria-expanded'),'false');
    assert.equal(await back(),true);
    await button.tap();
    await page.evaluate(() => document.querySelector('#android-remote-dialog').showModal());
    await page.waitForFunction(() => !document.querySelector('#network-status.is-visible'));
    assert.equal(await page.evaluate(() => setCacheAdvancedInfoVisible(document.getElementById('network-status'))),false);
    assert.equal(await page.locator('#android-remote-dialog').isVisible(),true);
    await page.evaluate(() => document.querySelector('#android-remote-dialog').close());
    const help = page.locator('[aria-describedby="host-av-sync-info"]');
    await help.tap();
    assert.equal(await help.getAttribute('aria-expanded'),'true');
    assert.equal(await back(),true);
    assert.equal(await help.getAttribute('aria-expanded'),'false');
    assert.equal(await back(),false,'empty playback page delegates to native navigation');
    await button.click();
    await page.locator('#network-status.is-pinned').waitFor();
    const status = page.locator('#network-status');
    const readings = page.locator('#network-status-readings');
    const original = await readings.elementHandle();
    const detachments = await original.evaluateHandle(node => {
      const removed = [];
      const observer = new MutationObserver(records => {
        for (const record of records) for (const child of record.removedNodes) {
          if (child.contains(node)) removed.push(child.nodeName);
        }
      });
      observer.observe(document.body,{childList:true,subtree:true});
      return {removed,observer};
    });
    const before = await readings.textContent();
    const noToolbar = async () => {
      assert.equal(await status.isVisible(),false);
      assert.equal(await button.getAttribute('aria-expanded'),'false');
      assert.equal(await page.locator('.topbar .top-controls').evaluate(n=>n.getClientRects().length),0);
    };
    for (const name of ['queue','request','users','my']) {
      await page.locator('[data-android-page="'+name+'"]').click();
      await noToolbar();
    }
    await page.locator('#android-open-settings').click();
    // The transition moves Back into a temporary layer. Wait until navigation has
    // restored it to the resident heading before asserting the settled Settings
    // page (Settings is not Playback, so the network toolbar must stay hidden).
    await page.locator('#android-page-heading #android-settings-back').waitFor();
    await noToolbar();
    download = 8192;
    poor = false;
    // Two successive reads guarantee the first sample has completed while hidden.
    const nextRead = () => page.waitForResponse(r => new URL(r.url()).pathname === endpoint && r.request().method() === 'GET');
    await nextRead(); await nextRead();
    assert.equal(await readings.textContent(),before);
    await page.locator('[data-android-page="playback"]').click();
    await geometry();
    assert.ok(await original.evaluate(n=>n===document.getElementById('network-status-readings')));
    assert.deepEqual(await detachments.evaluate(({removed,observer})=>{observer.disconnect();return removed;}),[]);
    assert.match(await readings.textContent(),/8\.0 KiB\/s/);
    assert.equal(await status.getAttribute('data-poor'),'false');
    await button.click();
    assert.equal(await button.getAttribute('aria-expanded'),'true');
    assert.ok(await page.evaluate(() => window.originalMedia.every(node => node.isConnected)));
    await page.locator('[data-android-page="my"]').click();
    await noToolbar();
    await page.setViewportSize({width:844,height:390});
    await page.waitForFunction(() => BilikaraHostLayout.isPortrait());
    await noToolbar();
    await page.setViewportSize({width:1024,height:768});
    await page.waitForFunction(() => !BilikaraHostLayout.isPortrait());
    await button.waitFor();
    await page.setViewportSize({width:360,height:844});
    await page.waitForFunction(() => BilikaraHostLayout.isPortrait());
    await noToolbar();
    await page.locator('#android-open-settings').click();
    await label.click();
    await page.waitForFunction(() => !document.getElementById('network-diagnostics-toggle').checked
      && !document.getElementById('network-diagnostics-toggle').disabled);
    await page.locator('[data-android-page="playback"]').click();
    assert.equal(await status.isVisible(),false);
    const stopped = polls.length;
    await delay(1300);
    assert.equal(polls.length,stopped);
    assert.ok(polls.length>=2);
    for (const samples of [desktopPolls,polls]) {
      for (let i=1;i<samples.length;i++) assert.ok(samples[i]-samples[i-1]>=975);
    }
    assert.equal(JSON.parse(readFileSync(path.join(directory,'native-preferences.json'))).network_diagnostics,false);
  } finally {
    try { await browser?.close(); } finally {
      if (host) await host.close();
      rmSync(directory,{recursive:true,force:true});
    }
  }
});
