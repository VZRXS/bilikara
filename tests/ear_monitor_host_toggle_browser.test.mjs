// Host LAN ear-monitor permission (E2, plan Q5) against a real Rust Host: the Settings switch
// #ear-monitor-host-toggle defaults on, persists, drives capabilities.ear_monitor and closes the ear-monitor API
// (403 ear_monitor_disabled) while off. Desktop and Android Host layouts, Chromium and WebKit.
import {watchStateReload} from './browser_state_reload.mjs';
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {after, before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {HttpClient, RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const linux = process.platform === 'linux';
let alpha;
const cleanup = [];
before(async () => { if (linux) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 600000});
after(async () => { for (const close of cleanup.reverse()) await close(); });

test('only the exact local WebKit state error during reload is tolerated', async () => {
  const base = 'http://127.0.0.1:22367';
  const stateError = {name: 'Fetch API cannot load http', message: '//127.0.0.1:22367/api/state due to access control checks.'};
  const singleSlash = {...stateError, message: stateError.message.slice(1)};
  const otherPath = {...stateError, message: stateError.message.replace('/api/state', '/api/events')};
  const otherHost = {...stateError, message: stateError.message.replace('22367', '22368')};
  // Unsplit text keeps the whole message; its name does not take part.
  const unsplit = {name: 'TypeError', message: `Fetch API cannot load ${base}/api/state due to access control checks.`};
  const otherName = {...stateError, name: 'Fetch API cannot load https'};
  const query = {...stateError, message: stateError.message.replace('/api/state', '/api/state?x=1')};
  const unsplitQuery = {...unsplit, message: unsplit.message.replace('/api/state', '/api/state?x=1')};
  const rejected = [otherPath, otherHost, otherName, query, unsplitQuery];
  for (const engine of ['webkit', 'chromium']) {
    const errors = [];
    let emit;
    const page = {
      on(event, listener) { assert.equal(event, 'pageerror'); emit = listener; },
      async reload() { for (const error of [stateError, singleSlash, unsplit, ...rejected]) emit(error); },
      async waitForFunction() { emit(stateError); },
    };
    const reload = watchStateReload(page, engine, base, error => errors.push(error));
    emit(stateError);
    await reload();
    emit(stateError);
    assert.deepEqual(errors, engine === 'webkit'
      ? [stateError, ...rejected, stateError]
      : [stateError, stateError, singleSlash, unsplit, ...rejected, stateError, stateError]);
    page.waitForFunction = async () => { throw new Error('state never arrived'); };
    await assert.rejects(reload, /state never arrived/);
    // A failed reload closes the window: every accepted form is reported again.
    for (const error of [stateError, singleSlash, unsplit]) {
      emit(error);
      assert.equal(errors.pop(), error);
    }
  }
});

// A fresh Host per test keeps the persisted permission independent between cases.
async function startHost() {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-host-'));
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  cleanup.push(async () => { await host.close(); rmSync(home, {recursive: true, force: true}); });
  return host;
}

async function open(t, browser, host, platform, viewport) {
  const context = await browser.newContext({viewport: {width: viewport[0], height: viewport[1]}, hasTouch: platform !== 'desktop', locale: 'zh-CN'});
  t.after(() => context.close());
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (url.pathname === '/' && platform === 'desktop') {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  const reloadWithState = watchStateReload(page, browser.browserType().name(), host.base, error => errors.push(error.message));
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  await openSettings(page, platform);
  return {page, errors, reloadWithState};
}

async function openSettings(page, platform) {
  if (platform === 'desktop') {
    const workspace = await page.locator(toggle).evaluate(n => n.closest('[data-host-workspace-panel]').dataset.hostWorkspacePanel);
    if (!await page.locator(toggleField).isVisible()) await page.locator('#work-rail-' + workspace).click();
  } else {
    await page.locator('[data-android-page="my"]').click();
    await page.locator('#android-open-settings').click();
    await page.locator('#host-workspace-settings').waitFor({state: 'visible'});
  }
  await page.locator(toggleField).waitFor({state: 'visible', timeout: 10000});
  await page.locator(toggleField).scrollIntoViewIfNeeded();
  await page.evaluate(async () => { await document.fonts.ready; await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))); });
}

const toggle = '#ear-monitor-host-toggle';
const toggleField = 'label[for="ear-monitor-host-toggle"]';
const tr = (page, key) => page.evaluate(key => t(key), key);
const switchState = page => page.locator(toggle).evaluate(n => ({checked: n.getAttribute('aria-checked'), inputChecked: n.checked, busy: n.getAttribute('aria-busy'), disabled: n.disabled,
  role: n.getAttribute('role'), label: document.getElementById('ear-monitor-host-state').textContent,
  statusHidden: document.getElementById('ear-monitor-host-state').hidden,
  labelledBy: n.getAttribute('aria-labelledby')}));
async function focusSwitchByKeyboard(page) {
  // Enter through the preceding real, visible control in the active workspace.
  // The diagnostic tools may now belong to a different workspace.
  await page.locator(toggle).evaluate(n => {
    const controls = [...n.closest('[data-host-workspace-panel]').querySelectorAll('button,input,select,textarea,a[href],[tabindex]')]
      .filter(control => control.tabIndex >= 0 && !control.disabled && !control.closest('[inert]')
        && control.getClientRects().length && getComputedStyle(control).visibility !== 'hidden');
    const previous = controls[controls.indexOf(n) - 1];
    if (!previous) throw Error('No preceding focusable workspace control');
    previous.focus();
  });
  await page.keyboard.press('Tab');
  assert.equal(await page.evaluate(() => document.activeElement?.id), 'ear-monitor-host-toggle', 'keyboard Tab focuses the ear-monitor switch');
}
const capability = page => page.evaluate(() => state.data?.capabilities?.ear_monitor);
// A LAN Remote registered in the current session: ear-monitor audio routes first require a current-session device
// (otherwise 403 ear_monitor_unavailable) and only then check the Host switch.
let remotes = 0;
const remoteClient = async host => {
  const remote = new HttpClient(host.base), name = `Ear remote ${++remotes}`;
  await remote.request('/remote');
  await host.api('/api/session-users/add', {name});
  await remote.api('/api/remote-identity/register', {name, claim: true});
  return remote;
};
const errorCode = response => { try { return JSON.parse(response.body).code; } catch { return null; } };
const pageClock = page => page.evaluate(async () => { const r = await fetch('/api/ear-monitor/clock', {cache: 'no-store'}); let body = {}; try { body = await r.json(); } catch {} return {status: r.status, code: body.code, ok: body.ok, mono: body.data?.host_mono_ms}; });

const layouts = [
  {platform: 'desktop', viewport: [1280, 800]}, {platform: 'desktop', viewport: [700, 700]},
  {platform: 'android', viewport: [393, 844]}, {platform: 'android', viewport: [360, 740]},
];
const engines = [chromium, webkit];

// ---------- geometry and languages ----------
for (const engine of engines) {
  test(`${engine.name()} Host ear-monitor switch keeps a 44px target in three languages on desktop and Android widths [E2]`, {skip: !linux, timeout: 240000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const host = await startHost();
    for (const {platform, viewport} of layouts) {
      const {page, errors} = await open(t, browser, host, platform, viewport);
      for (const language of ['zh', 'en', 'ja']) {
        await page.evaluate(language => setLanguage(language), language);
        await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        const label = `${platform} ${viewport.join('x')} ${language}`;
        const s = await switchState(page);
        assert.deepEqual([s.role, s.checked, s.inputChecked, s.busy, s.disabled], ['switch', 'true', true, null, false], `${label}: default on, idle ${JSON.stringify(s)}`);
        assert.equal(s.label, await tr(page, 'earMonitor.hostOn'), label);
        assert.equal(s.statusHidden, true, `${label}: idle state is conveyed by the switch without duplicate text`);
        assert.equal(s.labelledBy, 'ear-monitor-host-label', `${label}: stable accessible switch label`);
        assert.equal(await page.locator(`${toggleField} [data-i18n="earMonitor.hostAllow"]`).innerText(), await tr(page, 'earMonitor.hostAllow'), label);
        const switchGeometry = n => { const st = getComputedStyle(n); return {width: st.width, height: st.height, borderRadius: st.borderRadius}; };
        assert.deepEqual(
          await page.locator(`${toggleField} .cache-preview-switch`).evaluate(switchGeometry),
          await page.locator('label[for="update-automatic-checkbox"] .cache-preview-switch').evaluate(switchGeometry),
          `${label}: ear-monitor switch reuses settings switch geometry`,
        );
        const g = await page.locator('#ear-monitor-host-settings').evaluate(section => {
          const box = section.getBoundingClientRect();
          const field = section.querySelector('label[for="ear-monitor-host-toggle"]').getBoundingClientRect();
          const labelBox = section.querySelector('[data-i18n="earMonitor.hostAllow"]').getBoundingClientRect();
          const pill = section.querySelector('.cache-preview-switch').getBoundingClientRect();
          const beyond = [...section.querySelectorAll('*')].filter(n => n.getClientRects().length).map(n => n.getBoundingClientRect())
            .filter(r => r.left < box.left - 0.5 || r.right > box.right + 0.5).length;
          const clipped = [...section.querySelectorAll('h3,button,span,label')].filter(n => n.getClientRects().length && n.scrollWidth > n.clientWidth + 1).map(n => n.id || n.textContent);
          return {height: field.height, labelLeftOfSwitch: labelBox.right <= pill.left + 0.5, inViewport: field.left >= 0 && field.right <= innerWidth + 0.5, beyond, clipped,
            pageOverflow: document.documentElement.scrollWidth - innerWidth};
        });
        assert.ok(g.height >= 44 - 0.5, `${label}: 44px switch target ${JSON.stringify(g)}`);
        assert.equal(g.labelLeftOfSwitch, true, `${label}: label on left, toggle switch on right ${JSON.stringify(g)}`);
        assert.equal(g.inViewport, true, `${label}: switch inside the viewport ${JSON.stringify(g)}`);
        assert.equal(g.beyond, 0, `${label}: nothing leaves the settings section ${JSON.stringify(g)}`);
        assert.deepEqual(g.clipped, [], `${label}: no clipped text ${JSON.stringify(g)}`);
        assert.ok(g.pageOverflow <= 1, `${label}: no horizontal page overflow ${JSON.stringify(g)}`);
      }
      assert.deepEqual(errors, []);
      await page.close();
    }
  });
}

// ---------- busy guard, capability, API gate and persistence ----------
for (const engine of engines) for (const platform of ['desktop', 'android']) {
  test(`${engine.name()} ${platform} Host ear-monitor switch is busy-guarded, closes the ear-monitor API and persists [E2]`, {skip: !linux, timeout: 180000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const host = await startHost();
    const {page, errors, reloadWithState} = await open(t, browser, host, platform, platform === 'desktop' ? [1280, 800] : [393, 844]);
    const remote = await remoteClient(host);
    // Defaults: on, capability published, clock open for the Host and a LAN Remote.
    assert.equal(await capability(page), true);
    assert.equal((await host.api('/api/state')).capabilities.ear_monitor, true);
    const openClock = await pageClock(page);
    assert.equal(openClock.status, 200, JSON.stringify(openClock)); assert.ok(Number.isFinite(openClock.mono));
    assert.equal((await remote.request('/api/ear-monitor/clock')).status, 200);
    // Turning off: the request is held so the busy state is observable; duplicate activation is rejected.
    let release, requests = 0;
    const held = new Promise(resolve => { release = resolve; });
    await page.route('**/api/ear-monitor/settings', async route => { requests++; await held; await route.continue(); });
    await page.locator(toggleField).click();
    await page.waitForFunction(() => document.getElementById('ear-monitor-host-toggle').getAttribute('aria-busy') === 'true');
    let s = await switchState(page);
    assert.deepEqual([s.busy, s.disabled, s.checked, s.inputChecked], ['true', true, 'true', true], JSON.stringify(s));
    assert.equal(s.label, await tr(page, 'earMonitor.hostSaving'));
    assert.equal(s.statusHidden, false, 'the in-flight saving status remains visible');
    await page.locator(toggle).dispatchEvent('change'); await page.locator(toggle).dispatchEvent('change');
    release();
    await page.waitForFunction(() => document.getElementById('ear-monitor-host-toggle').getAttribute('aria-checked') === 'false'
      && !document.getElementById('ear-monitor-host-toggle').hasAttribute('aria-busy'));
    assert.equal(requests, 1, 'one settings request while busy');
    s = await switchState(page);
    assert.deepEqual([s.busy, s.disabled, s.checked, s.inputChecked], [null, false, 'false', false], JSON.stringify(s));
    assert.equal(s.label, await tr(page, 'earMonitor.hostOff'));
    assert.equal(s.statusHidden, true, 'the settled off state does not reserve a duplicate status slot');
    await page.unroute('**/api/ear-monitor/settings');
    // Off: capability withdrawn in the page and on the Host, and the ear-monitor API refuses with ear_monitor_disabled.
    assert.equal(await capability(page), false);
    const hostState = await host.api('/api/state');
    assert.equal(hostState.capabilities.ear_monitor, false); assert.equal(hostState.player_settings.ear_monitor_enabled, false);
    const closedClock = await pageClock(page);
    assert.deepEqual([closedClock.status, closedClock.code], [403, 'ear_monitor_disabled'], 'Host clock while off');
    for (const route of ['/api/ear-monitor/clock', '/api/ear-monitor/tracks']) {
      const response = await remote.request(route);
      assert.deepEqual([response.status, errorCode(response)], [403, 'ear_monitor_disabled'], `Remote ${route} while off`);
    }
    // Persistence across a reload.
    await reloadWithState();
    await openSettings(page, platform);
    s = await switchState(page);
    assert.equal(s.checked, 'false', 'the switch stays off after reloading'); assert.equal(s.inputChecked, false); assert.equal(s.label, await tr(page, 'earMonitor.hostOff'));
    assert.equal(await capability(page), false);
    // Failure: the switch is restored (still off, idle) and the error is shown; no state change.
    await page.route('**/api/ear-monitor/settings', route => route.fulfill({status: 500, json: {ok: false, code: 'fixture_failure', error: 'fixture failure'}}));
    await page.evaluate(() => { window.__messages = []; const original = setAppMessage; setAppMessage = (message, error) => { window.__messages.push([String(message || ''), Boolean(error)]); return original(message, error); }; });
    await page.locator(toggleField).click();
    await page.waitForFunction(() => !document.getElementById('ear-monitor-host-toggle').hasAttribute('aria-busy'));
    s = await switchState(page);
    assert.deepEqual([s.busy, s.disabled, s.checked, s.inputChecked], [null, false, 'false', false], 'failure restores the idle switch: ' + JSON.stringify(s));
    assert.equal(s.label, await tr(page, 'earMonitor.hostOff'));
    assert.equal((await host.api('/api/state')).player_settings.ear_monitor_enabled, false, 'a failed request changes nothing');
    assert.ok(await page.evaluate(() => window.__messages.some(([message, error]) => error && message.length > 0)), 'the failure is reported through the app message: ' + JSON.stringify(await page.evaluate(() => window.__messages)));
    await page.unroute('**/api/ear-monitor/settings');
    // Turning back on reopens the API and republishes the capability.
    await page.locator(toggleField).click();
    await page.waitForFunction(() => document.getElementById('ear-monitor-host-toggle').getAttribute('aria-checked') === 'true'
      && !document.getElementById('ear-monitor-host-toggle').hasAttribute('aria-busy'));
    assert.equal(await capability(page), true);
    assert.equal((await host.api('/api/state')).capabilities.ear_monitor, true);
    assert.equal((await pageClock(page)).status, 200);
    assert.equal((await remote.request('/api/ear-monitor/clock')).status, 200);
    // Keyboard focus ring across light, dark and blue themes, plus Enter and Space activation with busy guards.
    for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(theme => applyTheme(theme), theme);
      await focusSwitchByKeyboard(page);
      const focusStyle = await page.evaluate(async () => {
        const input = document.getElementById('ear-monitor-host-toggle');
        const pill = document.querySelector('label[for="ear-monitor-host-toggle"] .cache-preview-switch');
        await Promise.all(pill.getAnimations().map(a => a.finished.catch(() => {})));
        const style = getComputedStyle(pill);
        return {active: document.activeElement === input, focusVisible: input.matches(':focus-visible'), boxShadow: style.boxShadow, outlineStyle: style.outlineStyle};
      });
      assert.equal(focusStyle.active, true, `${platform} ${theme}: switch is focused`);
      assert.equal(focusStyle.focusVisible, true, `${platform} ${theme}: switch matches :focus-visible`);
      assert.ok((focusStyle.boxShadow !== 'none' && /[1-9]\d*px/.test(focusStyle.boxShadow)) || focusStyle.outlineStyle !== 'none',
        `${platform} ${theme}: visible keyboard focus ring on switch track ${JSON.stringify(focusStyle)}`);
    }
    await page.evaluate(() => applyTheme('light'));
    for (const [key, expectedChecked, expectedStateKey] of [['Enter', 'false', 'earMonitor.hostOff'], ['Space', 'true', 'earMonitor.hostOn']]) {
      let releaseKey, keyRequests = 0;
      const heldKey = new Promise(resolve => { releaseKey = resolve; });
      await page.route('**/api/ear-monitor/settings', async route => { keyRequests++; await heldKey; await route.continue(); });
      await focusSwitchByKeyboard(page);
      await page.keyboard.press(key);
      await page.waitForFunction(() => document.getElementById('ear-monitor-host-toggle').getAttribute('aria-busy') === 'true');
      await page.locator(toggle).dispatchEvent('keydown', {key});
      await page.locator(toggle).dispatchEvent('change');
      releaseKey();
      await page.waitForFunction(expected => document.getElementById('ear-monitor-host-toggle').getAttribute('aria-checked') === expected
        && !document.getElementById('ear-monitor-host-toggle').hasAttribute('aria-busy'), expectedChecked);
      await page.unroute('**/api/ear-monitor/settings');
      assert.equal(keyRequests, 1, `${platform} ${key}: submits exactly once and guards duplicates while busy`);
      s = await switchState(page);
      assert.deepEqual([s.busy, s.disabled, s.checked, s.inputChecked], [null, false, expectedChecked, expectedChecked === 'true'], `${platform} ${key}: ${JSON.stringify(s)}`);
      assert.equal(s.label, await tr(page, expectedStateKey), `${platform} ${key}`);
    }
    assert.deepEqual(errors, []);
  });
}
