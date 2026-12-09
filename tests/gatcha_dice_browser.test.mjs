// Rendered Gacha draw with the shared pixel dice on the desktop Host, the
// Android phone Host and the Remote. The candidate route is a fixture so the
// test controls response timing; everything else is the real native Host.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha, buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const hostBinary = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY;
const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !(hostBinary && alphaBinary)
  && 'Set BILIKARA_TEST_NATIVE_HOST_BINARY and BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
let desktop, alpha;
before(async () => {
  if (skip) return;
  desktop = hostBinary || await buildNativeHost();
  alpha = alphaBinary || await buildNativeAlpha();
}, {timeout: 300000});

const CLIENTS = {
  desktop: {alpha: false, viewport: {width: 1440, height: 900}},
  phone: {alpha: true, viewport: {width: 393, height: 736}, touch: true},
  remote: {alpha: true, viewport: {width: 360, height: 740}, touch: true, remote: true},
};
const SONG = {bvid: 'BV1dice000001', title: 'Dice fixture song', url: 'https://www.bilibili.com/video/BV1dice000001', owner_name: 'Fixture UP'};

async function open(t, kind, {theme = 'light', reducedMotion = 'no-preference'} = {}) {
  const client = CLIENTS[kind];
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Gatcha dice 中文 & '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally {
      try { await host?.close(); }
      finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(client.alpha ? alpha : desktop, home, client.alpha
    ? [home, path.join(root, 'static')]
    : ['--headless', '--port', '0', '--data-dir', path.join(home, 'data'), '--static-dir', path.join(root, 'static')],
  isolatedEnvironment(home), client.alpha);
  await host.api('/api/session-users/add', {name: 'Alice'});
  browser = await chromium.launch({headless: true});
  const context = await browser.newContext({viewport: client.viewport, hasTouch: Boolean(client.touch), reducedMotion});
  if (!client.remote) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  if (kind === 'phone') await context.addInitScript(() => {
    window.BilikaraHostWindow = {postMessage(raw) {
      if (['enter', 'exit'].includes(raw)) return;
      const {id} = JSON.parse(raw);
      queueMicrotask(() => this.onmessage({data: JSON.stringify({id, ok: true, data: {layout: 'auto', orientation: 'system'}})}));
    }};
  });
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));

  const draws = {count: 0, gate: null, fail: false};
  await page.route('**/api/gatcha/candidate*', async route => {
    draws.count += 1;
    if (draws.gate) await draws.gate;
    if (draws.fail) return route.fulfill({status: 503, json: {ok: false, error: 'Fixture draw failed'}});
    return route.fulfill({json: {ok: true, data: SONG}});
  });
  draws.hold = () => { let release; draws.gate = new Promise(resolve => { release = resolve; }); return () => { draws.gate = null; release(); }; };

  await page.goto(host.base + (client.remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 1);
  if (client.remote) {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Alice', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  // A logged-in account fixture; the real Host reports a logged-out one.
  if (!client.remote) {
    await page.evaluate(() => { fetchState = async () => false; });
    await page.waitForFunction(() => !state.statePollInFlight);
  }
  await page.evaluate(theme => {
    state.eventSource?.close();
    setLanguage('zh');
    applyTheme(theme);
    state.data.bbdown = {logged_in: true};
    if (typeof renderGatchaWorkspace === 'function') renderGatchaWorkspace();
    else renderGatchaView();
  }, theme);
  if (kind === 'desktop') await page.locator('#work-rail-random').click();
  if (kind === 'phone') {
    await page.locator('[data-android-page="request"]').click();
    await page.locator('#android-request-random').click();
  }
  const draw = page.locator('#gatcha-button');
  await draw.scrollIntoViewIfNeeded();
  await page.waitForFunction(theme => {
    const stage = document.getElementById('gatcha-dice');
    return stage.dataset.diceReady === 'true' && stage.dataset.diceTheme === theme;
  }, theme);
  // Record phases, the busy window and the reveal class as they happen.
  await page.evaluate(() => {
    const stage = document.getElementById('gatcha-dice');
    window.diceLog = {phases: [], reveal: [], clickAt: 0, doneAt: 0};
    new MutationObserver(() => window.diceLog.phases.push(stage.dataset.dicePhase))
      .observe(stage, {attributes: true, attributeFilter: ['data-dice-phase']});
    const copy = document.querySelector('#gatcha-result-view .gatcha-result-copy');
    new MutationObserver(() => window.diceLog.reveal.push(copy.className))
      .observe(copy, {attributes: true, attributeFilter: ['class']});
    for (const button of document.querySelectorAll('#gatcha-button, #gatcha-retry-button')) {
      button.addEventListener('click', () => { if (!window.diceLog.clickAt) window.diceLog.clickAt = performance.now(); }, true);
      new MutationObserver(() => { if (!button.hasAttribute('aria-busy') && window.diceLog.clickAt) window.diceLog.doneAt = performance.now(); })
        .observe(button, {attributes: true, attributeFilter: ['aria-busy']});
    }
  });
  return {page, draws, draw};
}

const log = page => page.evaluate(() => structuredClone(window.diceLog));
const idle = page => page.waitForFunction(() => !state.gatchaDrawBusy);
const spritePixels = page => page.locator('#gatcha-dice canvas').evaluate(canvas => {
  const data = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
  let painted = 0, cyan = 0;
  for (let i = 0; i < data.length; i += 4) {
    if (data[i + 3] === 255) painted += 1;
    if (data[i] === 0 && data[i + 1] === 210 && data[i + 2] === 255 && data[i + 3] === 255) cyan += 1;
  }
  return {painted, cyan, width: canvas.width, height: canvas.height};
});

test('desktop Host plays one complete throw for a fast draw, guards repeats and focuses the confirm action', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'desktop');
  const geometry = await page.locator('#gatcha-dice').evaluate(stage => ({
    height: stage.getBoundingClientRect().height,
    scale: getComputedStyle(stage).getPropertyValue('--gatcha-dice-scale').trim(),
    hidden: stage.getAttribute('aria-hidden'),
  }));
  assert.deepEqual(geometry, {height: 170, scale: '4', hidden: 'true'});
  const pixels = await spritePixels(page);
  assert.ok(pixels.painted > 200, 'the idle die is drawn');
  assert.equal(pixels.width % 4, 0);
  assert.equal(pixels.cyan, 0, 'the light sprite has no blue-theme outline');

  await draw.focus();
  await page.keyboard.press('Enter');
  assert.equal(await draw.getAttribute('aria-busy'), 'true');
  assert.equal(await draw.isDisabled(), true);
  assert.equal(await draw.textContent(), await page.evaluate(() => t('gatcha.drawing')));
  await draw.evaluate(node => { node.click(); node.click(); });
  await idle(page);
  const result = await log(page);
  assert.equal(draws.count, 1, 'repeated activation sends one request');
  assert.deepEqual(result.phases, ['intro', 'settle', 'done']);
  assert.equal(await page.locator('#gatcha-dice').evaluate(stage => stage.getBoundingClientRect().height), 170,
    'the desktop panel keeps the full stage with a result');
  const busy = result.doneAt - result.clickAt;
  assert.ok(busy >= 1100 && busy < 4000, `one full throw before the result (${busy} ms)`);
  assert.ok(result.reveal.some(name => name.includes('is-gatcha-pixel-pop')));
  assert.equal(await page.evaluate(() => state.gatchaView), 'candidate');
  assert.equal(await page.evaluate(() => document.activeElement?.id), 'gatcha-confirm-button');
  assert.equal(await page.locator('#gatcha-retry-button').isVisible(), true);
  assert.equal(await draw.getAttribute('aria-busy'), null);
});

test('phone Host loops in place while a slow draw is pending, then lands from the next bounce', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'phone', {theme: 'dark'});
  assert.deepEqual(await page.locator('#gatcha-dice').evaluate(stage => [
    stage.getBoundingClientRect().height, getComputedStyle(stage).getPropertyValue('--gatcha-dice-scale').trim()]), [138, '3']);
  const release = draws.hold();
  await draw.click();
  await page.waitForFunction(() => Number(document.getElementById('gatcha-dice').dataset.diceLoops || 0) >= 2);
  assert.equal(await draw.getAttribute('aria-busy'), 'true');
  await page.waitForFunction(() => elements.gatchaMessage.textContent === t('gatcha.drawSlow'), null, {timeout: 8000});
  const releasedAt = await page.evaluate(() => performance.now());
  release();
  await idle(page);
  const result = await log(page);
  assert.deepEqual([result.phases[0], result.phases.at(-2), result.phases.at(-1)], ['intro', 'settle', 'done']);
  assert.ok(result.phases.filter(phase => phase === 'hold').length >= 1);
  const tail = result.doneAt - releasedAt;
  assert.ok(tail >= 500 && tail < 3000, `finishes the current bounce, then settles (${tail} ms)`);
  assert.equal(draws.count, 1);
  assert.equal(await page.locator('#gatcha-result-view').isVisible(), true);
  // The landed die yields space so the result actions clear the phone dock.
  await page.waitForTimeout(400);
  const space = await page.evaluate(() => {
    const stage = document.getElementById('gatcha-dice');
    return {height: stage.getBoundingClientRect().height, scale: getComputedStyle(stage).getPropertyValue('--gatcha-dice-scale').trim(),
      confirm: document.getElementById('gatcha-confirm-button').getBoundingClientRect().bottom,
      dock: document.getElementById('android-host-dock').getBoundingClientRect().top};
  });
  assert.deepEqual([space.height, space.scale], [76, '2']);
  assert.ok(space.confirm <= space.dock, JSON.stringify(space));
});

test('a failed draw settles, dims the die and offers retry; a retry restores it', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'desktop', {theme: 'blue'});
  assert.ok((await spritePixels(page)).cyan > 20, 'the blue sprite carries its outline');
  draws.fail = true;
  await draw.click();
  await idle(page);
  const result = await log(page);
  assert.deepEqual(result.phases, ['intro', 'fail', 'failed']);
  assert.equal(await page.evaluate(() => state.gatchaView), 'error');
  assert.equal(await page.locator('#gatcha-error-view .gatcha-desc').isVisible(), true);
  assert.equal(await page.locator('#gatcha-message').evaluate(node => node.classList.contains('is-error')), true);
  assert.equal(await page.locator('#gatcha-dice').evaluate(node => node.classList.contains('is-dimmed')), true);
  const retry = page.locator('#gatcha-retry-button');
  assert.equal(await retry.isVisible(), true);
  assert.equal(await retry.isDisabled(), false);
  draws.fail = false;
  await retry.click();
  assert.equal(await page.locator('#gatcha-dice').evaluate(node => node.classList.contains('is-dimmed')), false);
  await idle(page);
  assert.equal(await page.evaluate(() => state.gatchaView), 'candidate');
});

test('Remote keeps the die still under reduced motion and fades the result in', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'remote', {reducedMotion: 'reduce'});
  const release = draws.hold();
  await draw.focus();
  await page.keyboard.press('Enter');
  assert.equal(await draw.getAttribute('aria-busy'), 'true');
  await page.waitForTimeout(400);
  const releasedAt = await page.evaluate(() => performance.now());
  release();
  await idle(page);
  const result = await log(page);
  assert.deepEqual(result.phases, ['still', 'done']);
  assert.ok(result.doneAt - releasedAt < 1000, 'no artificial wait after the response');
  assert.ok(result.reveal.some(name => name.includes('is-gatcha-fade-in')));
  assert.equal(await page.locator('#gatcha-result-view').isVisible(), true);
  assert.equal(await page.evaluate(() => document.activeElement?.id), 'gatcha-confirm-button');
});

test('Remote failure keeps its toast owner and dims the die', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'remote', {theme: 'dark'});
  draws.fail = true;
  await draw.click();
  await idle(page);
  assert.deepEqual((await log(page)).phases, ['intro', 'fail', 'failed']);
  assert.equal(await page.locator('#gatcha-dice').evaluate(node => node.classList.contains('is-dimmed')), true);
  assert.equal(await draw.isDisabled(), false);
  assert.equal(await draw.getAttribute('aria-busy'), null);
});

test('each theme loads its own sprite without remounting the stage', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, 'desktop');
  const stage = await page.locator('#gatcha-dice').elementHandle();
  for (const theme of ['dark', 'blue', 'light']) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await page.waitForFunction(theme => document.getElementById('gatcha-dice').dataset.diceTheme === theme, theme);
    const pixels = await spritePixels(page);
    assert.ok(pixels.painted > 200, theme);
    assert.equal(pixels.cyan > 0, theme === 'blue', theme);
    assert.equal(await page.locator('#gatcha-dice').evaluate((node, original) => node === original, stage), true);
    assert.equal(await page.locator('#gatcha-dice canvas').count(), 1);
  }
  await stage.dispose();
});

test('a hidden Host workspace pauses the waiting die without looping and lands without animation', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'desktop');
  const release = draws.hold();
  await draw.click();
  await page.waitForFunction(() => document.getElementById('gatcha-dice').dataset.dicePhase === 'hold');
  await page.locator('#work-rail-queue').click();
  await page.waitForFunction(() => document.getElementById('gatcha-dice').dataset.dicePhase === 'paused');
  const loops = await page.evaluate(() => document.getElementById('gatcha-dice').dataset.diceLoops);
  await page.waitForTimeout(1500);
  assert.equal(await page.evaluate(() => document.getElementById('gatcha-dice').dataset.diceLoops), loops, 'no loop while hidden');
  await page.locator('#work-rail-random').click();
  await page.waitForFunction(() => document.getElementById('gatcha-dice').dataset.dicePhase === 'hold');
  await page.locator('#work-rail-queue').click();
  await page.waitForFunction(() => document.getElementById('gatcha-dice').dataset.dicePhase === 'paused');
  const settledFrom = (await log(page)).phases.length;
  release();
  await idle(page);
  assert.deepEqual((await log(page)).phases.slice(settledFrom), ['done']);
  await page.locator('#work-rail-random').click();
  assert.equal(await page.evaluate(() => state.gatchaView), 'candidate');
  assert.equal(draws.count, 1);
});

test('Remote keeps the previous candidate unconfirmable while a redraw rolls', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'remote');
  await draw.click();
  await idle(page);
  const confirm = page.locator('#gatcha-confirm-button');
  assert.equal(await confirm.isDisabled(), false);
  let adds = 0;
  page.on('request', request => { if (request.method() === 'POST' && /\/api\/(?:add|playlist)/.test(new URL(request.url()).pathname)) adds += 1; });
  const release = draws.hold();
  await page.locator('#gatcha-retry-button').click();
  assert.equal(await confirm.isDisabled(), true);
  assert.equal(await confirm.isVisible(), true, 'the previous candidate stays visible');
  assert.equal(await page.evaluate(async () => confirmGatchaCandidate()), false, 'confirmation is guarded while drawing');
  await confirm.evaluate(node => node.click());
  release();
  await idle(page);
  assert.equal(adds, 0);
  assert.equal(await confirm.isDisabled(), false);
  assert.equal(draws.count, 2);
});

test('returning to the idle view after a failed redraw clears the failure dim on both clients', {skip, timeout: 120000}, async t => {
  for (const [kind, clear] of [['desktop', 'clearAcceptedGatchaCandidate'], ['remote', 'clearGatchaCandidate']]) {
    const {page, draws, draw} = await open(t, kind);
    await draw.click();
    await idle(page);
    draws.fail = true;
    await page.locator('#gatcha-retry-button').click();
    await idle(page);
    const dimmed = () => page.locator('#gatcha-dice').evaluate(node => node.classList.contains('is-dimmed'));
    assert.equal(await dimmed(), true, kind);
    // The accepted-candidate path (confirm success) returns to the idle view.
    await page.evaluate(name => window[name](), clear);
    assert.equal(await dimmed(), false, kind);
    assert.equal(await page.locator('#gatcha-dice').getAttribute('data-dice-phase'), 'idle', kind);
  }
});

test('Remote plays one complete throw, then compacts the landed die above the result', {skip, timeout: 90000}, async t => {
  const {page, draws, draw} = await open(t, 'remote', {theme: 'blue'});
  assert.deepEqual(await page.locator('#gatcha-dice').evaluate(stage => [
    stage.getBoundingClientRect().height, getComputedStyle(stage).getPropertyValue('--gatcha-dice-scale').trim()]), [138, '3']);
  await draw.click();
  assert.equal(await draw.getAttribute('aria-busy'), 'true');
  await idle(page);
  const result = await log(page);
  assert.deepEqual(result.phases, ['intro', 'settle', 'done']);
  const busy = result.doneAt - result.clickAt;
  assert.ok(busy >= 1100 && busy < 4000, `one full throw before the result (${busy} ms)`);
  assert.ok(result.reveal.some(name => name.includes('is-gatcha-pixel-pop')));
  assert.equal(draws.count, 1);
  assert.equal(await page.locator('#gatcha-result-view').isVisible(), true);
  assert.deepEqual(await page.locator('#gatcha-dice').evaluate(stage => [
    stage.getBoundingClientRect().height, getComputedStyle(stage).getPropertyValue('--gatcha-dice-scale').trim()]), [76, '2']);
  assert.ok((await spritePixels(page)).cyan > 0, 'the blue sprite is drawn on the Remote');
});
