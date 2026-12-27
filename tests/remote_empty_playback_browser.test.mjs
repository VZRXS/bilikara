// Real native Host and Remote transport; Linux engines do not qualify iOS.
import {watchStateReload} from './browser_state_reload.mjs';
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

// Compile current native fixtures before measuring browser behavior. Cold Cargo
// preparation has its own bound and must not consume the playback deadline.
let alpha;
before(async () => {
  if (process.platform === 'linux') alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
}, {timeout: 300000});

for (const engine of [chromium, webkit]) test(`${engine.name()} empty Remote dock opens without issuing playback commands`, {
  skip:process.platform !== 'linux', timeout:150000,
}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-empty-dock-'));
  let host, browser;
  t.after(async () => { await browser?.close(); await host?.close(); rmSync(home, {recursive:true, force:true}); });
  host = await RunningHost.start(alpha, home,
    [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name:'Empty fixture'});
  browser = await engine.launch();
  const context = await browser.newContext({viewport:{width:393, height:844}, hasTouch:true});
  await context.addInitScript(() => {
    localStorage.setItem('bilikara.update.automatic','false');
    localStorage.setItem('bilikara.ui.playback-restart-seen.remote.v1','true');
  });
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), commands = [], errors = [];
  const reloadWithState = watchStateReload(page, engine.name(), host.base, error => errors.push(error.message));
  page.on('request', request => {
    if (/^\/api\/(?:player\/(?:control|next)|cache\/retry|audio-variant)/.test(new URL(request.url()).pathname)) commands.push(request.url());
  });
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking);
  await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name:'Empty fixture', claim:true})));
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  const dock = page.locator('#playback-dock'), sheet = page.locator('#playback-sheet');
  const verify = async () => {
    assert.equal(await dock.isVisible(), true);
    assert.equal(await dock.getAttribute('aria-hidden'), 'false');
    await dock.click(); await sheet.waitFor({state:'visible'});
    await page.waitForFunction(() => !playbackSheetGesture?.active);
    assert.equal(await page.locator('#current-title').textContent(), await page.evaluate(() => t('remote.noCurrentSong')));
    assert.equal(await page.locator('#player-control-panel').isVisible(), true);
    const controls = page.locator('#player-control-panel button[data-control-action],#playback-sheet-seek');
    assert.ok(await controls.count() >= 4);
    assert.equal(await controls.evaluateAll(nodes => nodes.every(node => node.disabled)), true);
    assert.equal(await page.locator('#audio-variant-bar').isVisible(), false);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
    // Even a direct stale UI invocation must not submit a command for no song.
    await page.evaluate(async () => { await sendPlayerControl('toggle-play'); await sendPlayerNext(); });
    assert.deepEqual(commands, []);
  };
  await verify();
  const evidence = process.env.BILIKARA_EMPTY_REMOTE_EVIDENCE;
  if (evidence) { mkdirSync(evidence, {recursive:true}); await page.screenshot({path:path.join(evidence,`${engine.name()}-empty-remote.png`)}); }
  // A fresh HTTP/SSE connection restores the same empty presentation.
  await reloadWithState();
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking);
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  await verify();
  await page.keyboard.press('Escape'); await sheet.waitFor({state:'hidden'});
  await dock.focus(); await page.keyboard.press('Enter'); await sheet.waitFor({state:'visible'});
  await page.keyboard.press('Escape'); await sheet.waitFor({state:'hidden'});
  // Keyboard focus scrolls a control clear of the fixed dock, never behind it.
  await page.setViewportSize({width:393, height:420});
  const stops = [];
  for (let index = 0; index < 40; index++) {
    await page.keyboard.press('Tab');
    const stop = await page.evaluate(async () => {
      for (let y = -1; y !== scrollY;) { y = scrollY; await new Promise(done => setTimeout(done, 60)); }
      const node = document.activeElement, bar = document.getElementById('playback-dock');
      if (node === document.body) return null;
      return {name:node.id || node.className, inDock:bar.contains(node) || node === bar,
        bottom:node.getBoundingClientRect().bottom, top:bar.getBoundingClientRect().top, y:scrollY};
    });
    if (stop) stops.push(stop);
  }
  assert.ok(stops.some(stop => stop.y > 0), 'the short page scrolls: ' + JSON.stringify(stops));
  assert.deepEqual(stops.filter(stop => !stop.inDock && stop.bottom > stop.top), []);
  // The dock is as wide as the cards, on a phone and in a wide window.
  for (const width of [360, 393, 700, 721, 744, 768, 1180, 1440]) {
    await page.setViewportSize({width, height:844});
    const edges = await page.evaluate(() => ['.playback-dock', '.request-panel, .queue-panel'].map(name => {
      const boxes = [...document.querySelectorAll(name)].map(node => node.getBoundingClientRect());
      return [Math.min(...boxes.map(box => box.left)), Math.max(...boxes.map(box => box.right))];
    }));
    const [[left, right], [cardLeft, cardRight]] = edges;
    const past = [cardLeft - left, right - cardRight];
    assert.ok(past.every(gap => Math.abs(gap) < 1), `${width}: ${JSON.stringify(edges)}`);
  }
  // Held sideways a phone shows the queue beside Request over a low dock, with messages just above it.
  for (const [width, height, beside] of [[844,390,true],[932,430,true],[1180,820,true],[390,844,false],[720,360,false]]) {
    await page.setViewportSize({width, height});
    const view = await page.evaluate(() => {
      const box = name => document.querySelector(name).getBoundingClientRect(), request = box('.request-panel'), queue = box('.queue-panel');
      const dock = box('.playback-dock'), toast = parseFloat(getComputedStyle(document.querySelector('.app-toast')).bottom);
      return {beside: queue.left >= request.right && Math.abs(queue.top - request.top) < 1, dock: dock.height,
        message: Math.round(innerHeight - toast - dock.top), overflow: document.documentElement.scrollWidth - innerWidth};
    });
    assert.deepEqual(view, {beside, dock: beside && height < 480 ? 48 : 68, message: -12, overflow: 0}, `${width}x${height}`);
  }
  assert.deepEqual(errors, []); assert.deepEqual(commands, []);
});
