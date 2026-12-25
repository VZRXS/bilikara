// Real Host and Remote: the selected block slides from tab to tab and the content follows.
// The animations are held at chosen moments, so a slow machine measures the same.
import assert from 'node:assert/strict';
import {mkdtempSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, removeAfterHosts} from './native_host_support.mjs';

const skip = process.platform !== 'linux';
let alpha;
before(async () => { if (!skip) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 300000});

// Presses a tab, holds everything that moves and reads it at 0, 120 and 239 ms, then lets it end.
const press = (page, selector, content) => page.evaluate(async ([selector, content]) => {
  const shown = selector => [...document.querySelectorAll(selector)].find(node => node.getClientRects().length);
  const frame = () => new Promise(done => requestAnimationFrame(done));
  const box = node => { const r = node.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(value => Math.round(value * 10) / 10); };
  const rows = '.work-rail, [role="tablist"], .android-page-tabs', tab = shown(selector), row = tab.closest(rows);
  const chosen = () => [...row.querySelectorAll('button')].find(node => ['aria-selected', 'aria-pressed'].some(name => node.getAttribute(name) === 'true'));
  const bars = () => [document.documentElement, ...document.querySelectorAll('*')].filter(node => node.getClientRects().length
    && /auto|scroll/.test(getComputedStyle(node).overflow) && (node.scrollWidth > node.clientWidth + 1 || node.scrollHeight > node.clientHeight + 1)).map(node => node.id || node.className);
  await Promise.all(row.getAnimations({subtree: true}).map(animation => animation.finished));
  const old = chosen(), out = {from: box(old), look: getComputedStyle(old).backgroundColor, at: [], before: bars()}, videos = [...document.querySelectorAll('video, audio')];
  // Content and block can begin a frame apart: hold each as it starts.
  const moving = new Set(), comes = animation => animation.effect.target.matches?.(content);
  // The desktop ends the change of its page by a timer. It waits as well, or a busy machine ends the motion before it is read.
  const {setTimeout: later, clearTimeout: never} = window, timers = new Map();
  window.setTimeout = (done, ms = 0, ...rest) => { if (ms < 100 || ms > 1000) return later(done, ms, ...rest); const id = later(() => {}, 0); timers.set(id, () => done(...rest)); return id; };
  window.clearTimeout = id => { timers.delete(id); never(id); };
  const hold = () => { for (const animation of document.getAnimations()) if (animation.effect.target.isConnected) { animation.pause(); moving.add(animation); } };
  tab.click(); hold();
  for (let n = 0; n < 10 && !([...moving].some(comes) && row.querySelector('.tab-motion-block')); n++) { await frame(); hold(); }
  for (const time of [0, 120, 239]) {
    moving.forEach(animation => { animation.currentTime = time; });
    const block = row.querySelector('.tab-motion-block'), node = shown(content), style = node && getComputedStyle(node);
    const matrix = style && style.transform !== 'none' ? style.transform.slice(7, -1).split(',').map(Number) : [1, 0, 0, 1, 0, 0];
    out.at.push({block: block && box(block), paint: block && getComputedStyle(block).backgroundColor, tab: getComputedStyle(tab).backgroundColor,
      x: matrix[4], y: matrix[5], opacity: style && Number(style.opacity), bars: bars()});
  }
  Object.assign(window, {setTimeout: later, clearTimeout: never});
  moving.forEach(animation => animation.finish()); timers.forEach(done => done());
  for (let n = 0; n < 60 && (document.querySelector('[data-tab-motion]') || typeof state.hostWorkspaceTransition === 'object' && state.hostWorkspaceTransition); n++) await frame();
  out.to = box(tab); out.selected = chosen() === tab; out.rest = getComputedStyle(tab).backgroundColor; out.bars = bars();
  out.left = document.querySelectorAll('.tab-motion-block, [data-tab-motion], .is-tool-transition-in, .is-tool-transition-out').length;
  out.media = videos.every(node => node.isConnected);
  return out;
}, [selector, content]);

function slides(result, name) {
  const [start, middle, end] = result.at, axis = Math.abs(result.to[0] - result.from[0]) > Math.abs(result.to[1] - result.from[1]) ? 0 : 1;
  const close = (one, other) => one.every((value, index) => Math.abs(value - other[index]) <= 1.5);
  assert.ok(result.selected, `${name}: chosen`);
  assert.ok(close(start.block, result.from), `${name}: starts at the old tab ${JSON.stringify([start.block, result.from])}`);
  assert.ok(close(end.block, result.to), `${name}: ends at the new tab ${JSON.stringify([end.block, result.to])}`);
  const way = (middle.block[axis] - result.from[axis]) / (result.to[axis] - result.from[axis]);
  assert.ok(way > .7 && way < 1, `${name}: most of the way in half of the time (${way})`);
  for (const moment of result.at) {
    assert.equal(moment.paint, result.look, `${name}: the block has the look of the selected tab`);
    assert.equal(moment.tab, 'rgba(0, 0, 0, 0)', `${name}: one selected background at a time`);
    for (const bar of moment.bars) assert.ok(result.bars.includes(bar) || result.before.includes(bar), `${name}: the motion gives ${bar} a scroll bar`);
  }
  assert.equal(result.rest, result.look, `${name}: at rest the tab paints itself`);
  assert.equal(result.left, 0, `${name}: nothing stays behind`);
  assert.ok(result.media, `${name}: media stays mounted`);
}

for (const [client, engine, width] of [['desktop', chromium, 1440], ['desktop', webkit, 1440], ['phone', chromium, 390], ['remote', chromium, 390], ['remote', webkit, 390]]) {
  test(`${engine.name()} ${client}: the selected block slides to the chosen tab and the content follows from its side`, {skip, timeout: 90000}, async t => {
    const home = mkdtempSync(path.join(tmpdir(), 'bilikara-tab-motion-'));
    removeAfterHosts(t, home);
    const media = ['video-reordered-start.mp4', 'audio.m4a'].map(name => path.join(root, 'tests/fixtures/bbdown', name));
    const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), ...media, '3'], isolatedEnvironment(home), true);
    t.after(() => host.close());
    const browser = await engine.launch();
    t.after(() => browser.close());
    const context = await browser.newContext({viewport: {width, height: width > 700 ? 900 : 844}, hasTouch: width < 700});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
    await context.route('**/*', async route => {
      const url = new URL(route.request().url());
      if (url.origin !== host.base) return route.abort();
      if (url.pathname !== '/' || client !== 'phone') return route.continue();
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, 'data-host-platform="android"')});
    });
    const page = await context.newPage(), errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(host.base + (client === 'remote' ? '/remote' : ''));
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    if (client === 'remote') {
      await page.locator('#remote-identity-input').fill('Phone'); await page.locator('#remote-identity-submit').click();
      await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    }
    const sideways = async (selector, content, direction) => {
      const result = await press(page, selector, content);
      slides(result, selector);
      assert.ok(result.at[0].x * direction > 10 && result.at[0].opacity < .1, `${selector}: content starts on its side ${JSON.stringify(result.at[0])}`);
      assert.ok(Math.abs(result.at[2].x) < 1 && Math.abs(result.at[2].y) < 1 && result.at[2].opacity > .95, `${selector}: content arrives`);
    };
    if (client === 'desktop') {
      for (const [name, direction] of [['queue', 0], ['settings', 1], ['request', -1]]) {
        if (!direction) { await page.evaluate(name => activateHostWorkspace(name, {inputOrigin: 'programmatic'}), name); continue; }
        const card = `[data-host-workspace-panel="${name}"]`, result = await press(page, `#work-rail-${name}`, `${card} > *`);
        slides(result, name);
        assert.ok(result.at[0].y * direction > 10 && result.at[0].x === 0, `${name}: content comes along the rail`);
        assert.ok(Math.abs(result.at[2].y) < 1, `${name}: content arrives`);
      }
      await sideways('[data-request-view="discover"]', '[data-discover-panel="categories"]', 1);
      await sideways('[data-discover-mode="artist"]', '[data-discover-panel="artist"]', 1);
      await sideways('[data-request-view="quick"]', '#request-quick-panel', -1);
      // A second press before the first has ended goes on from where the block is.
      const turned = await page.evaluate(async () => {
        const frame = () => new Promise(done => requestAnimationFrame(done)), top = () => document.querySelector('.tab-motion-block').getBoundingClientRect().top;
        const hold = time => document.querySelector('.tab-motion-block').getAnimations().forEach(animation => { animation.pause(); animation.currentTime = time; });
        document.getElementById('work-rail-settings').click(); await frame(); hold(60); const reached = top();
        document.getElementById('work-rail-queue').click(); await frame(); hold(0); const next = top();
        const blocks = document.querySelectorAll('.tab-motion-block').length;
        document.getAnimations().forEach(animation => animation.finish());
        for (let n = 0; n < 60 && document.querySelector('[data-tab-motion]'); n++) await frame();
        return {reached, next, blocks};
      });
      assert.ok(Math.abs(turned.reached - turned.next) <= 1.5, JSON.stringify(turned));
      assert.equal(turned.blocks, 1);
    } else if (client === 'phone') {
      await page.locator('[data-android-page="queue"]').click();
      await sideways('[data-android-workspace="history"]', '[data-host-workspace-panel="history"]', 1);
      await sideways('[data-android-workspace="queue"]', '[data-host-workspace-panel="queue"]', -1);
      await page.locator('[data-android-page="request"]').click();
    } else {
      await sideways('#history-view-button', '#history-list', 1);
      await sideways('#queue-view-button', '#queue-list', -1);
    }
    if (client !== 'desktop') {
      // Phones replace the row: the deeper one comes from the right, Back from the left.
      const deeper = client === 'phone' ? ['[data-request-view="discover"]', '.request-mode-back', '[data-discover-panel="categories"]', '#request-quick-panel']
        : ['[data-remote-request-view="discover"]', '#remote-request-secondary-back', '#remote-request-discover-panel', '#remote-request-quick-panel'];
      const level = (selector, content) => page.evaluate(async ([selector, content]) => {
        const shown = selector => [...document.querySelectorAll(selector)].find(node => node.getClientRects().length);
        shown(selector).click(); await new Promise(done => requestAnimationFrame(done));
        const node = shown(content); node.getAnimations().forEach(animation => { animation.pause(); animation.currentTime = 0; });
        const x = new DOMMatrix(getComputedStyle(node).transform).m41;
        node.getAnimations().forEach(animation => animation.finish());
        return {x, blocks: document.querySelectorAll('.tab-motion-block').length};
      }, [selector, content]);
      const down = await level(deeper[0], deeper[2]), up = await level(deeper[1], deeper[3]);
      assert.ok(down.x > 10 && up.x < -10, JSON.stringify({down, up}));
      assert.equal(down.blocks + up.blocks, 0);
    }
    await page.emulateMedia({reducedMotion: 'reduce'});
    const quiet = await page.evaluate(async client => {
      const tab = [...document.querySelectorAll(client === 'desktop' ? '#work-rail-users' : client === 'phone' ? '[data-request-view="random"], #android-request-random' : '#history-view-button')].find(node => node.getClientRects().length);
      tab.click(); await new Promise(done => requestAnimationFrame(done));
      return document.querySelectorAll('.tab-motion-block, [data-tab-motion]').length;
    }, client);
    assert.equal(quiet, 0, 'reduced motion changes at once');
    assert.deepEqual(errors, []);
  });
}
