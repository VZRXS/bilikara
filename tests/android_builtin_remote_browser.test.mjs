// The Android App's bundled Remote against a real native Host. The App serves
// remote.html itself and inserts remote-builtin.js before remote.js; this test
// applies the same document change (RemoteBuiltin.document) at the route layer.
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

let alpha;
before(async () => {
  if (process.platform === 'linux') alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
}, {timeout: 300000});

const bundle = html => html
  .replace('<html ', '<html data-remote-builtin="android" data-native-host="true" data-theme="dark" data-app-theme="dark" data-app-language="ja" ')
  .replace('<script src="/remote.js" defer></script>', '<script src="/remote-builtin.js" defer></script>\n  <script src="/remote.js" defer></script>');

async function open(t, {api = null} = {}) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-builtin-remote-'));
  let host, browser;
  t.after(async () => { await browser?.close(); await host?.close(); rmSync(home, {recursive: true, force: true}); });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Builtin fixture'});
  browser = await chromium.launch();
  const context = await browser.newContext({viewport: {width: 393, height: 844}, hasTouch: true});
  await context.addInitScript(() => {
    localStorage.setItem('bilikara.update.automatic', 'false');
    localStorage.setItem('bilikara.ui.playback-restart-seen.remote.v1', 'true');
    // The stored choice is replaced by the App's theme and language.
    localStorage.setItem('bilikara.ui.theme', 'light');
    localStorage.setItem('bilikara.ui.language', 'en');
    window.modeMessages = [];
    window.BilikaraRemoteMode = {postMessage: raw => window.modeMessages.push(JSON.parse(raw))};
  });
  const counts = {};
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    counts[url.pathname] = (counts[url.pathname] || 0) + 1;
    if (url.pathname === '/remote' && route.request().isNavigationRequest()) {
      const response = await route.fetch();
      return route.fulfill({response, body: bundle(await response.text())});
    }
    // api() returns false to pass a request through; anything else handled it.
    if (api && await api(url, route, counts[url.pathname]) !== false) return;
    return route.continue();
  });
  const page = await context.newPage();
  await page.goto(host.base + '/remote');
  return {page, host, counts};
}
const fallbacks = page => page.evaluate(() => modeMessages.filter(message => message.action === 'fallback-host-page'));

test('bundled Remote starts the gatcha cover request before showing the result', {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  const coverUrl = 'https://i0.hdslb.com/bilikara-builtin-gatcha.jpg';
  const {page, counts} = await open(t, {api: async (url, route) => {
    if (url.pathname !== '/api/gatcha/candidate') return false;
    await route.fulfill({json: {ok: true, data: {bvid: 'BV1dice000001', title: 'Builtin draw',
      url: 'https://www.bilibili.com/video/BV1dice000001', cover_url: coverUrl}}});
  }});
  await page.waitForFunction(() => typeof state !== "undefined" && state.data?.session_user_entries?.length === 1 && !state.remoteIdentityChecking);
  await page.evaluate(async () => {
    applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Builtin fixture', claim: true}));
    state.eventSource?.close();
    state.data.bbdown = {logged_in: true};
    renderGatchaView();
  });
  await page.locator('#gatcha-dice[data-dice-ready=true]').waitFor();
  let images = 0;
  await page.route(coverUrl, route => {
    images += 1;
    return route.fulfill({path: path.join(root, 'static/pic/cat_2.jpg'), contentType: 'image/jpeg'});
  });
  const prefetch = page.waitForRequest(coverUrl);
  await page.locator('#gatcha-button').click();
  assert.equal((await prefetch).resourceType(), 'image');
  assert.equal(await page.locator('#gatcha-result-view').isVisible(), false);
  const image = page.locator('#gatcha-candidate-cover[data-cover-state=loaded] img');
  await image.waitFor();
  assert.equal(await image.evaluate(node => node.currentSrc), coverUrl);
  assert.equal(await page.locator('#gatcha-candidate-title').textContent(), 'Builtin draw');
  assert.equal(counts['/api/gatcha/candidate'], 1);
  assert.equal(images, 1);
  assert.deepEqual(await fallbacks(page), []);
});

test('the bundled page runs on a current Host without falling back and follows the App appearance', {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  // The native Host checks identity before routing a POST, so the missing
  // action is answered here as a Host without that route would (405).
  const {page} = await open(t, {api: async (url, route) => {
    if (url.pathname !== '/api/definitely-missing-action') return false;
    await route.fulfill({status: 405, contentType: 'application/json', body: '{"ok":false,"code":"method"}'});
  }});
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && state.translationsLoaded, null, {timeout: 30000})
    .catch(async error => {
      throw new Error(error.message + ' ' + JSON.stringify(await page.evaluate(() => ({
        state: typeof state !== 'undefined', data: typeof state !== 'undefined' && Boolean(state.data),
        translations: typeof state !== 'undefined' && state.translationsLoaded, builtin: Boolean(window.BilikaraRemoteBuiltin?.controller),
      }))));
    });
  assert.equal(await page.evaluate(() => document.documentElement.dataset.remoteBuiltin), 'android');
  assert.deepEqual(await page.evaluate(() => [state.theme, state.language, document.documentElement.dataset.theme]), ['dark', 'ja', 'dark']);
  await page.waitForFunction(() => modeMessages.some(message => message.action === 'hello'));
  await page.waitForTimeout(1500);
  assert.deepEqual(await fallbacks(page), []);
  // A missing optional read answers empty; a missing action answers with a
  // localized reply; nothing falls back.
  const reply = await page.evaluate(async () => {
    const read = await fetch('/api/definitely-missing-feature');
    const action = await fetch('/api/definitely-missing-action', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: '{}'});
    return {read: {status: read.status, body: await read.json()}, action: {status: action.status, body: await action.json()}};
  });
  assert.deepEqual(reply.read, {status: 200, body: {ok: true, data: null}});
  assert.equal(reply.action.status, 404);
  assert.equal(reply.action.body.code, 'remote_feature_unavailable');
  assert.equal(reply.action.body.error, await page.evaluate(() => t('remote.featureUnavailable')));
  assert.notEqual(reply.action.body.error, 'remote.featureUnavailable');
  assert.deepEqual(await fallbacks(page), []);
  // The App's own strips, error page and dialogs learn a theme or language
  // chosen inside the Remote, and its primary button uses the page's pair.
  const kotlin = readFileSync(path.join(root,
    'src-tauri/gen/android/app/src/main/java/com/bilikara/app/RemoteBuiltin.kt'), 'utf8');
  const native = (name, theme) => {
    const body = kotlin.slice(kotlin.indexOf(`fun ${name}(theme`)).split(/\n\n|\n  fun /)[0];
    const own = body.match(new RegExp(`"${theme}"(?: ->|\\)) 0xFF([0-9A-F]{6})`));
    return (own || body.match(/else(?: ->)? 0xFF([0-9A-F]{6})/))[1].toLowerCase();
  };
  for (const [theme, language] of [['light', 'zh'], ['blue', 'en'], ['dark', 'ja']]) {
    await page.evaluate(([theme, language]) => {
      document.querySelector(`#theme-switch button[data-theme="${theme}"]`).click();
      document.querySelector(`#language-switch button[data-language="${language}"]`).click();
    }, [theme, language]);
    await page.waitForFunction(value => JSON.stringify(modeMessages.filter(m => m.action === 'appearance').at(-1)) === value,
      JSON.stringify({action: 'appearance', theme, language}), {timeout: 5000});
    const pair = await page.evaluate(() => {
      const probe = document.body.appendChild(document.createElement('i'));
      probe.style.cssText = 'background:var(--primary-action-bg);color:var(--primary-action-color)';
      const hex = value => value.match(/\d+/g).slice(0, 3).map(part => Number(part).toString(16).padStart(2, '0')).join('');
      const style = getComputedStyle(probe), result = [hex(style.backgroundColor), hex(style.color)];
      probe.remove();
      return result;
    });
    assert.deepEqual([native('primary', theme), native('onPrimary', theme)], pair, theme);
  }
  // Only the bundled document speaks for the App; a peer's own page keeps its hands off.
  assert.match(readFileSync(path.join(root, 'src-tauri/gen/android/app/src/main/java/com/bilikara/app/RemoteModeActivity.kt'), 'utf8'),
    /onAppearance = \{ nextTheme, nextLanguage ->\s+(?:\/\/.*\s+)?if \(page === view && !exiting && builtin && documentGate\.bundled &&/);
  assert.deepEqual(await fallbacks(page), []);
});

test('a Host without the core state contract falls back once, after a confirming reply', {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  const {page, counts} = await open(t, {api: async (url, route) => {
    if (url.pathname !== '/api/state') return false;
    await route.fulfill({status: 404, contentType: 'application/json', body: '{"ok":false,"code":"not_found"}'});
  }});
  await page.waitForFunction(() => modeMessages.some(message => message.action === 'fallback-host-page'));
  await page.waitForTimeout(2500);
  assert.deepEqual(await fallbacks(page), [{action: 'fallback-host-page', reason: '/api/state'}]);
  assert.ok(counts['/api/state'] >= 2, 'the failure was confirmed by a second reply');
  assert.equal(await page.locator('#remote-builtin-switching').isVisible(), true);
  assert.equal(await page.locator('#remote-builtin-switching').textContent(), await page.evaluate(() => t('remote.builtinSwitching')));
});

test('an unreachable or busy Host only retries and never falls back', {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  // The first state read loses its connection and the first two event
  // streams are busy (503); the stream probe also only sees transient replies.
  const {page, counts} = await open(t, {api: async (url, route, count) => {
    if (url.pathname === '/api/state' && count === 1) { await route.abort('connectionreset'); return; }
    if (url.pathname === '/api/events' && count <= 2) {
      await route.fulfill({status: 503, contentType: 'application/json', body: '{"ok":false}'});
      return;
    }
    return false;
  }});
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data, null, {timeout: 60000});
  await page.waitForTimeout(3000);
  assert.ok(counts['/api/state'] >= 1 && counts['/api/events'] >= 2, JSON.stringify(counts));
  assert.deepEqual(await fallbacks(page), []);
  assert.equal(await page.locator('#remote-builtin-switching').count(), 0);
});

test('a Host that does not serve the state stream falls back after two probes', {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  const {page, counts} = await open(t, {api: async (url, route) => {
    if (url.pathname !== '/api/events') return false;
    await route.fulfill({status: 404, contentType: 'application/json', body: '{"ok":false}'});
  }});
  await page.waitForFunction(() => modeMessages.some(message => message.action === 'fallback-host-page'), null, {timeout: 30000});
  assert.deepEqual(await fallbacks(page), [{action: 'fallback-host-page', reason: '/api/events'}]);
  assert.ok(counts['/api/events'] >= 3, 'the stream and two probes');
});

test('optional reads answer empty while business 404s and ear-monitor probes keep their replies', {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  const {page, counts} = await open(t, {api: async (url, route, count) => {
    if (url.pathname === '/api/gatcha/browse') {
      await route.fulfill({status: 404, contentType: 'application/json', body: '{"ok":false,"code":"not_found"}'});
      return;
    }
    if (url.pathname === '/api/ear-monitor/tracks') {
      await route.fulfill(count === 1
        ? {status: 404, contentType: 'application/json', body: '{"ok":false,"code":"not_current"}'}
        : {status: 200, contentType: 'application/json', body: '{"ok":true,"data":{"tracks":[]}}'});
      return;
    }
    if (url.pathname === '/api/ear-monitor/audio/probe') { await route.fulfill({status: 200, body: ''}); return; }
    return false;
  }});
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  const result = await page.evaluate(async () => {
    const browse = await (await fetch('/api/gatcha/browse')).json();
    const old = (await fetch('/api/ear-monitor/tracks?item_id=old')).status;
    const next = (await fetch('/api/ear-monitor/tracks?item_id=new')).status;
    const head = (await fetch('/api/ear-monitor/audio/probe', {method: 'HEAD'})).status;
    return {browse, old, next, head};
  });
  assert.deepEqual(result, {browse: {ok: true, data: null}, old: 404, next: 200, head: 200});
  assert.equal(counts['/api/ear-monitor/tracks'], 2, 'the song-change 404 is not cached');
  await page.waitForTimeout(1000);
  assert.deepEqual(await fallbacks(page), []);
});

test('a Host that rejects request submission falls back once its state answers', {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  const {page} = await open(t, {api: async (url, route) => {
    if (url.pathname !== '/api/playlist/add') return false;
    await route.fulfill({status: 404, contentType: 'application/json', body: '{"ok":false,"code":"not_found"}'});
  }});
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  await page.evaluate(() => fetch('/api/playlist/add', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: '{}'}));
  await page.waitForFunction(() => modeMessages.some(message => message.action === 'fallback-host-page'));
  await page.waitForTimeout(1000);
  assert.deepEqual(await fallbacks(page), [{action: 'fallback-host-page', reason: '/api/playlist/add'}]);
});
