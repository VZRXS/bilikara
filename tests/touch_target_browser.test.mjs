// Visible size and touch target are separate: compact controls keep their shape
// while the effective, unobstructed hit area reaches 44px on coarse pointers.
// Selection and danger text is measured against its composited surface.
import assert from 'node:assert/strict';
import test from 'node:test';
import {mkdirSync, mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {r7Item} from './queue_r7_support.mjs';

const measure = () => {
  window.hitArea = node => {
    node.scrollIntoView({block: 'center', inline: 'nearest', behavior: 'instant'});
    const r = node.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
    const own = (dx, dy) => node.contains(document.elementFromPoint(x + dx, y + dy));
    const reach = (dx, dy) => { let n = 0; while (n < 60 && own(dx * (n + 1), dy * (n + 1))) n++; return n; };
    const s = getComputedStyle(node);
    return {id: node.id || node.className, position: s.position, shape: [Math.round(r.width), Math.round(r.height)],
      hit: own(0, 0) ? [reach(-1, 0) + reach(1, 0) + 1, reach(0, -1) + reach(0, 1) + 1] : [0, 0]};
  };
  window.textContrast = node => {
    const context = document.createElement('canvas').getContext('2d', {willReadFrequently: true});
    const rgba = color => { context.clearRect(0, 0, 1, 1); context.fillStyle = color; context.fillRect(0, 0, 1, 1); const [r, g, b, a] = context.getImageData(0, 0, 1, 1).data; return [r, g, b, a / 255]; };
    const over = (below, above) => [0, 1, 2].map(i => above[i] * above[3] + below[i] * (1 - above[3]));
    const layers = []; for (let n = node; n; n = n.parentElement) layers.unshift(rgba(getComputedStyle(n).backgroundColor));
    const surface = layers.reduce(over, rgba(getComputedStyle(document.documentElement).getPropertyValue('--bg').trim() || '#fff'));
    const light = c => c.map(v => v / 255).map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4).reduce((sum, v, i) => sum + v * [.2126, .7152, .0722][i], 0);
    const [a, b] = [light(over(surface, rgba(getComputedStyle(node).color))), light(surface)].sort((x, y) => y - x);
    return (a + .05) / (b + .05);
  };
};

// Circles beside the theme choices; a label that needs more room widens its own.
const circles = async () => {
  const buttons = [...document.querySelectorAll('#language-switch .mode-button')], [first] = buttons, width = n => Math.round(n.getBoundingClientRect().width);
  const settled = () => Promise.allSettled(first.getAnimations().map(a => a.finished));
  const plain = buttons.map(width), label = document.createRange();
  label.selectNodeContents(first);
  first.style.fontSize = '26px'; await settled();
  const enlarged = width(first) > 32 && width(first) >= width(label);
  first.style.fontSize = ''; await settled();
  return {plain, enlarged};
};
// A help button makes its heading 44px high. The room around the text counts,
// not the boxes: from the group's edge or divider, and down to the controls.
const headingRoom = rows => rows.map(selector => {
  const row = document.querySelector(selector), text = document.createRange();
  text.selectNodeContents(row.querySelector('h3, .cache-panel-label, .field-label, p, span, strong, label'));
  let group = row; while (group.parentElement.getBoundingClientRect().height <= row.getBoundingClientRect().height + 2) group = group.parentElement;
  const t = text.getBoundingClientRect(), box = group.parentElement.getBoundingClientRect();
  const next = [...group.parentElement.children].map(n => n.getBoundingClientRect()).filter(r => r.height && r.top >= group.getBoundingClientRect().bottom - 1).sort((a, b) => a.top - b.top)[0];
  return {selector, above: Math.round(t.top - box.top), below: Math.round(next.top - t.bottom), row: Math.round(group.getBoundingClientRect().height)};
});
const balanced = rows => { for (const r of rows) assert.ok(r.row >= 44 && r.above >= 10 && r.above <= 18 && r.below >= 10 && r.below <= 18 && Math.abs(r.above - r.below) <= 3, 'room around a heading: ' + JSON.stringify(r)); };

async function start(t, engine, role) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-touch-')); let browser, host;
  t.after(async () => { await browser?.close(); await host?.close(); rmSync(home, {recursive: true, force: true}); });
  // Layout only: a seeded queue avoids depending on this machine's codecs.
  const parts = {available_pages: [1, 2], available_cids: [2, 3], available_durations: [120, 120], available_parts: ['on vocal', 'off vocal']};
  mkdirSync(home, {recursive: true});
  writeFileSync(path.join(home, 'host-state.json'), JSON.stringify({schema_version: 1, state: {session_started_at: 1, updated_at: 1, session_played_file: 'fixture.json',
    session_users: ['Fixture'], current_item: {...r7Item('A0', 'Fixture'), ...parts}, playlist: [r7Item('Q1', 'Fixture')], history: []}}));
  host = await RunningHost.start(process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  if ((await host.api('/api/state')).session_flags?.startup_choice_pending) await host.api('/api/session/startup-choice', {choice: 'continue'});
  browser = await engine.launch();
  const context = await browser.newContext({viewport: {width: role === 'tablet' ? 1180 : 393, height: role === 'tablet' ? 820 : 844}, hasTouch: true, isMobile: true, reducedMotion: 'reduce'});
  if (role !== 'remote') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.addInitScript(measure);
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = []; page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + (role === 'remote' ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.current_item && !state.remoteIdentityChecking);
  assert.equal(await page.evaluate(() => matchMedia('(pointer: coarse)').matches), true);
  if (role === 'remote') {
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Fixture', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  const settled = () => page.evaluate(() => Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished)));
  const reach = async (selector, shape, width = false) => {
    await settled();
    const nodes = await page.evaluate(selector => [...document.querySelectorAll(selector)].filter(n => n.getClientRects().length && !n.closest('[inert]')).map(hitArea), selector);
    assert.ok(nodes.length, 'visible: ' + selector);
    for (const node of nodes) {
      assert.notEqual(node.position, 'static', 'the target layer cannot escape its control: ' + JSON.stringify(node));
      assert.equal(node.shape[1], shape, 'visible height is unchanged: ' + JSON.stringify(node));
      assert.ok(node.hit[1] >= 43 && node.hit[1] <= 46 && (!width || node.hit[0] >= 43), 'effective target: ' + JSON.stringify(node));
    }
  };
  const readable = async selector => {
    for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(theme => applyTheme(theme), theme);
      await settled();
      const ratios = await page.evaluate(selector => [...document.querySelectorAll(selector)].filter(n => n.getClientRects().length).map(textContrast), selector);
      assert.ok(ratios.length, 'visible: ' + selector);
      // The original Light primary pair is the documented 4.03:1 exception.
      for (const ratio of ratios) assert.ok(ratio >= (theme === 'light' && /variant/.test(selector) ? 4 : 4.5), `${selector} in ${theme}: ${ratio.toFixed(2)}`);
    }
    await page.evaluate(() => applyTheme('light'));
  };
  return {page, reach, readable, errors};
}

for (const engine of [chromium, webkit]) test(`${engine.name()} phone Host compact controls keep 30-32px shapes and 44px targets`, {timeout: 120000, skip: process.platform !== 'linux'}, async t => {
  const {page, reach, readable, errors} = await start(t, engine, 'phone');
  const go = name => page.evaluate(name => document.querySelector(`[data-android-page="${name}"]`).click(), name);
  balanced(await page.evaluate(headingRoom, ['#av-sync-panel', '#volume-panel', '#key-shift-panel'].map(panel => panel + ' .cache-advanced-label-row')));
  await go('queue'); await reach('#next-button', 32); await reach('#open-rating-button', 32); await readable('.android-page-tabs > [aria-pressed="true"]'); await readable('.audio-variant-button.active, .android-page-tabs > [aria-pressed="false"]');
  await go('my'); await reach('#runtime-playback-preferences', 32); await reach('#cache-clear-button', 32); await reach('#bbdown-login-button', 32);
  await go('playback'); await page.locator('#presentation-settings-toggle').tap(); await reach('.cast-menu-tools button', 32);
  await page.locator('#presentation-settings-toggle').tap(); await go('my');
  await page.evaluate(() => document.querySelector('#android-open-settings').click());
  await reach('#language-switch .mode-button', 32, true); await reach('#theme-switch .mode-button', 32, true);
  assert.deepEqual(await page.evaluate(circles), {plain: [32, 32, 32], enlarged: true});
  await page.locator('.diagnostic-heading').scrollIntoViewIfNeeded();
  balanced(await page.evaluate(headingRoom, ['.diagnostic-heading .cache-advanced-label-row']));
  await reach('#update-check-button', 32); await reach('#data-reset-button', 32); await readable('#data-reset-button');
  await page.evaluate(() => openConfirm({type: 'install-app-update', message: 'x', primaryLabel: 'OK', x: 100, y: 100}));
  await reach('#confirm-close', 32, true);
  assert.deepEqual(errors, []);
});

for (const engine of [chromium, webkit]) test(`${engine.name()} tablet Host and Remote compact controls share the 44px target`, {timeout: 120000, skip: process.platform !== 'linux'}, async t => {
  const tablet = await start(t, engine, 'tablet');
  await tablet.page.evaluate(() => document.querySelector('#work-rail-settings').click());
  await tablet.reach('#update-check-button', 32); await tablet.reach('#player-reset-button', 32); await tablet.readable('.work-rail-button[aria-selected="true"]');
  assert.deepEqual(tablet.errors, []);
  const remote = await start(t, engine, 'remote');
  await remote.readable('.remote-request-tabs > [aria-selected="true"]'); await remote.readable('#queue-view-button');
  await remote.page.evaluate(() => { setRemoteMenuOpen(true); for (const id of ['remote-settings-toggle', 'ktv-menu-toggle']) document.getElementById(id).click(); });
  await remote.reach('#ktv-menu-scan', 32); await remote.reach('#language-switch .mode-button', 32, true); await remote.reach('#theme-switch .mode-button', 32, true);
  assert.deepEqual(await remote.page.evaluate(circles), {plain: [32, 32, 32], enlarged: true});
  await remote.page.evaluate(() => { setRemoteMenuOpen(false); openPlaybackSheet({animate: false}); });
  await remote.readable('.audio-variant-button.active'); await remote.readable('#remote-volume-value');
  assert.deepEqual(remote.errors, []);
});
