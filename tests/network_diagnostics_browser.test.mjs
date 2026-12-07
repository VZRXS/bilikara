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
    const polls = [];
    let poor = true;
    await context.route('**/*', route => {
      const url = new URL(route.request().url());
      if (url.origin !== host.base) return route.abort();
      if (url.pathname === endpoint && route.request().method() === 'GET') {
        polls.push(performance.now());
        // No physical receiver in this fixture. Keep the preference/transport real.
        return route.fulfill({json:{ok:true,data:{remote_up:6144,remote_down:256,cast_up:1352663,
          cast_down:128,download:1048576,receiver:poor ? {poor:true,rtt_ms:310,lost:2,samples:10,loss_percent:20}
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
    await page.evaluate(() => {window.originalMedia = Array.from(document.querySelectorAll('video,audio'));});
    await page.locator('#work-rail-settings').click();
    assert.equal(await page.locator('#network-status').isVisible(), false);
    assert.equal(polls.length, 0);
    const label = page.locator('label[for="network-diagnostics-toggle"]');
    await page.evaluate(() => { document.body.dataset.tauriPlatform = 'windows'; });
    await label.click();
    const button = page.locator('#network-status-button');
    await button.waitFor();
    await page.locator('#network-status.is-pinned').waitFor();
    assert.match(await page.locator('#network-status-advice').innerText(), /Host 热点/);
    assert.match(await page.locator('#network-status-readings').innerText(), /310 ms/);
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
    };
    const screenshot = async name => {
      const output = process.env.BILIKARA_TEST_NETWORK_SCREENSHOTS;
      await page.waitForFunction(() => getComputedStyle(document.getElementById('network-status-detail')).opacity === '1');
      if (output) await page.screenshot({path:path.join(output,name+'.png'),mask:[page.locator('#remote-mini-qr-image')]});
    };
    await geometry(); await screenshot('network-desktop');
    await button.click();
    assert.equal(await button.getAttribute('aria-expanded'), 'false');
    await page.setViewportSize({width:700,height:650});
    await geometry();
    assert.equal(await page.locator('#network-status-summary').isVisible(), false);
    await page.evaluate(() => { delete document.body.dataset.tauriPlatform; });
    await device.send('Emulation.setTouchEmulationEnabled', {enabled:true});
    await page.setViewportSize({width:390,height:844});
    await page.waitForFunction(() => BilikaraHostLayout.isPortrait());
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
    // Recovery rearms the automatic advice; the next poor sample opens it over the menu.
    poor = false;
    await page.locator('#network-status[data-poor="false"]').waitFor();
    await access.tap();
    assert.equal(await access.getAttribute('aria-expanded'),'true');
    poor = true;
    await page.locator('#network-status.is-pinned').waitFor();
    assert.equal(await back(),true);
    assert.equal(await button.getAttribute('aria-expanded'),'false');
    assert.equal(await access.getAttribute('aria-expanded'),'true');
    assert.equal(await back(),true);
    assert.equal(await access.getAttribute('aria-expanded'),'false');
    const help = page.locator('[aria-describedby="host-av-sync-info"]');
    await help.tap();
    assert.equal(await help.getAttribute('aria-expanded'),'true');
    assert.equal(await back(),true);
    assert.equal(await help.getAttribute('aria-expanded'),'false');
    assert.equal(await back(),false,'empty playback page delegates to native navigation');
    for (const name of ['queue','request','users','my']) {
      await page.locator('[data-android-page="'+name+'"]').click();
      await geometry();
    }
    await page.locator('#android-open-settings').click();
    // The transition moves Back into a temporary layer. Measure the settled
    // toolbar once navigation has restored it to the resident heading.
    await page.locator('#android-page-heading #android-settings-back').waitFor();
    await geometry();
    assert.ok(await page.evaluate(() => window.originalMedia.every(node => node.isConnected)));
    await label.click();
    await page.locator('#network-status').waitFor({state:'hidden'});
    const stopped = polls.length;
    await delay(1300);
    assert.equal(polls.length,stopped);
    assert.ok(polls.length>=2);
    for (let i=1;i<polls.length;i++) assert.ok(polls[i]-polls[i-1]>=975);
    assert.equal(JSON.parse(readFileSync(path.join(directory,'native-preferences.json'))).network_diagnostics,false);
  } finally {
    try { await browser?.close(); } finally {
      if (host) await host.close();
      rmSync(directory,{recursive:true,force:true});
    }
  }
});
