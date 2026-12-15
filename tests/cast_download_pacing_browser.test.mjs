// Cast download pacing switch against a real Rust Host: the Host-only
// #cast-download-pacing-toggle defaults on, writes with the read version, is
// busy-guarded, persists, recovers from a genuine 409 version conflict and
// restores after a failure. A LAN Remote cannot write it (403). Desktop and
// Android Host layouts, Chromium and WebKit.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {after, before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {openHostDeviceTools} from './browser/host_tool_navigation.mjs';
import {watchStateReload} from './browser_state_reload.mjs';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {HttpClient, RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';

const linux = process.platform === 'linux';
const route = '/api/player/cast-download-pacing';
let alpha;
const cleanup = [];
before(async () => { if (linux) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 600000});
after(async () => { for (const close of cleanup.reverse()) await close(); });

async function startHost() {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-pacing-host-'));
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  cleanup.push(async () => { await host.close(); rmSync(home, {recursive: true, force: true}); });
  return host;
}

async function open(t, browser, host, platform, viewport = platform === 'desktop' ? {width: 1280, height: 800} : {width: 393, height: 844}) {
  const context = await browser.newContext({viewport, hasTouch: platform !== 'desktop', locale: 'zh-CN'});
  t.after(() => context.close());
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async request => {
    const url = new URL(request.request().url());
    if (url.origin !== host.base) return request.abort();
    if (url.pathname === '/' && platform === 'desktop') {
      const response = await request.fetch();
      return request.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return request.continue();
  });
  const page = await context.newPage(), errors = [];
  const reloadWithState = watchStateReload(page, browser.browserType().name(), host.base, error => errors.push(error.message));
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  await showSwitch(page);
  await page.evaluate(() => {
    window.__messages = [];
    const original = setAppMessage;
    setAppMessage = (message, error, ...rest) => { window.__messages.push([String(message || ''), Boolean(error)]); return original(message, error, ...rest); };
  });
  return {page, errors, reloadWithState};
}

async function showSwitch(page) {
  await openHostDeviceTools(page);
  await page.locator(field).waitFor({state: 'visible', timeout: 10000});
  await page.locator(field).scrollIntoViewIfNeeded();
}

const toggle = '#cast-download-pacing-toggle';
const field = 'label[for="cast-download-pacing-toggle"]';
const switchState = page => page.locator(toggle).evaluate(n => ({checked: n.getAttribute('aria-checked'), input: n.checked,
  busy: n.getAttribute('aria-busy'), disabled: n.disabled, label: document.getElementById('cast-download-pacing-label').textContent}));
const settings = async host => {
  const {cast_download_pacing_enabled: enabled, cast_download_pacing_version: version} = (await host.api('/api/state')).player_settings;
  return {enabled, version};
};
const settled = (page, checked) => page.waitForFunction(checked => {
  const n = document.getElementById('cast-download-pacing-toggle');
  return n.getAttribute('aria-checked') === checked && !n.hasAttribute('aria-busy');
}, checked);
const tr = (page, key) => page.evaluate(key => t(key), key);

for (const engine of [chromium, webkit]) for (const platform of ['desktop', 'android']) {
  test(`${engine.name()} ${platform} cast download pacing switch writes the real Host setting`, {skip: !linux, timeout: 180000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const host = await startHost();
    const {page, errors, reloadWithState} = await open(t, browser, host, platform);
    const label = await tr(page, 'cast.downloadPacing.label');
    assert.deepEqual(await settings(host), {enabled: true, version: 0}, 'Rust default');
    assert.deepEqual(await switchState(page), {checked: 'true', input: true, busy: null, disabled: false, label});

    // Turning off: hold the request so the busy state is observable; duplicates are rejected.
    let release; const payloads = [];
    const held = new Promise(resolve => { release = resolve; });
    await page.route(`**${route}`, async request => { payloads.push(request.request().postDataJSON()); await held; await request.continue(); });
    await page.locator(field).click();
    await page.waitForFunction(() => document.getElementById('cast-download-pacing-toggle').getAttribute('aria-busy') === 'true');
    assert.deepEqual(await switchState(page), {checked: 'false', input: false, busy: 'true', disabled: true, label: await tr(page, 'purek.working')});
    await page.locator(toggle).dispatchEvent('change');
    release();
    await settled(page, 'false');
    await page.unroute(`**${route}`);
    assert.deepEqual(payloads, [{enabled: false, expected_version: 0}], 'one request carrying the read version');
    assert.deepEqual(await settings(host), {enabled: false, version: 1});
    assert.deepEqual(await switchState(page), {checked: 'false', input: false, busy: null, disabled: false, label});

    // Persistence across a reload.
    await reloadWithState();
    await showSwitch(page);
    await page.evaluate(() => { window.__messages = []; const original = setAppMessage; setAppMessage = (message, error, ...rest) => { window.__messages.push([String(message || ''), Boolean(error)]); return original(message, error, ...rest); }; });
    assert.equal((await switchState(page)).checked, 'false', 'off survives a reload');

    // A LAN Remote cannot write the Host-only setting.
    const remote = new HttpClient(host.base);
    await remote.request('/remote');
    await host.api('/api/session-users/add', {name: 'Pacing remote'});
    await remote.api('/api/remote-identity/register', {name: 'Pacing remote', claim: true});
    const denied = await remote.request(route, {enabled: true, expected_version: 1});
    assert.equal(denied.status, 403, denied.body);
    assert.deepEqual(await settings(host), {enabled: false, version: 1}, 'a Remote write changes nothing');

    // A real version conflict: hold the page's POST (sent at version 1) at the
    // route, let an independent Host client turn it on and off again (Rust is
    // now off at version 3), then forward the held request unchanged.
    let releasePost, forwarded;
    const heldPost = new Promise(resolve => { releasePost = resolve; });
    const sent = [];
    await page.route(`**${route}`, async request => {
      sent.push(request.request().postDataJSON());
      await heldPost;
      const response = await request.fetch();
      forwarded = {status: response.status(), body: await response.text()};
      await request.fulfill({response});
    });
    await page.locator(field).click();
    await page.waitForFunction(() => document.getElementById('cast-download-pacing-toggle').getAttribute('aria-busy') === 'true');
    await waitFor(() => sent.length === 1, 'the page sends its write');
    assert.deepEqual(sent, [{enabled: true, expected_version: 1}]);
    await host.api(route, {enabled: true, expected_version: 1});
    await host.api(route, {enabled: false, expected_version: 2});
    releasePost();
    await page.waitForFunction(() => window.__messages.length > 0);
    await page.unroute(`**${route}`);
    assert.equal(forwarded.status, 409, forwarded.body);
    assert.equal(JSON.parse(forwarded.body).code, 'cast_download_pacing_changed');
    assert.deepEqual(await page.evaluate(() => window.__messages), [[await tr(page, 'cast.downloadPacing.conflict'), true]]);
    assert.deepEqual(await switchState(page), {checked: 'false', input: false, busy: null, disabled: false, label}, 'the switch follows Rust, not the request');
    assert.deepEqual(await settings(host), {enabled: false, version: 3});
    assert.equal(await page.evaluate(() => state.data.player_settings.cast_download_pacing_version), 3, 'the page holds the refreshed version');

    // Failure: the switch is restored and the error shown; Rust is unchanged.
    await page.route(`**${route}`, request => request.fulfill({status: 500, json: {ok: false, code: 'fixture_failure', error: 'fixture failure'}}));
    await page.locator(field).click();
    await page.waitForFunction(() => window.__messages.length > 1);
    await settled(page, 'false');
    await page.unroute(`**${route}`);
    assert.deepEqual(await page.evaluate(() => window.__messages.slice(1)), [[await tr(page, 'cast.downloadPacing.failed'), true]]);
    assert.deepEqual(await settings(host), {enabled: false, version: 3});

    // The refreshed version writes normally.
    await page.locator(field).click();
    await settled(page, 'true');
    assert.deepEqual(await settings(host), {enabled: true, version: 4});
    assert.deepEqual(errors, []);
  });
}

// AGENTS §5.7: a content-aligned line separates adjacent visible functions in
// the cast card, never above the first one, with the Wi-Fi row shown or hidden.
// Real Host page and stylesheets (host-layout.css, host-desktop.css) at 320px.
const cardRows = (page, wifi) => page.evaluate(wifi => {
  if (wifi !== null) {
    state.data.network = {...state.data.network, switch_capability: wifi ? 'supported' : 'unsupported', settings: {auto_switch_same_ssid: false}};
    render();
  }
  const card = document.querySelector('#purek-settings .settings-section-card'), style = getComputedStyle(card), box = card.getBoundingClientRect();
  const content = {left: box.left + parseFloat(style.borderLeftWidth) + parseFloat(style.paddingLeft),
    right: box.right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight)};
  const probe = card.appendChild(document.createElement('div'));
  probe.style.borderTop = '1px solid var(--line)';
  const line = getComputedStyle(probe).borderTopColor; probe.remove();
  const rows = [...card.children].filter(n => n.matches('#cast-wifi-settings, #cast-download-pacing-settings, [data-media-output="settings"], #purek-output') && n.getClientRects().length)
    .map(n => { const r = n.getBoundingClientRect(), s = getComputedStyle(n);
      return {id: n.id || n.dataset.mediaOutput, left: r.left, right: r.right, width: s.borderTopWidth, style: s.borderTopStyle, color: s.borderTopColor}; });
  const outside = [...card.querySelectorAll('*')].filter(n => n.getClientRects().length && !n.closest('.cache-advanced-tooltip'))
    .map(n => n.getBoundingClientRect()).filter(r => r.width && (r.left < box.left - 0.5 || r.right > box.right + 0.5)).length;
  return {content, line, rows, outside, pageOverflow: document.documentElement.scrollWidth - innerWidth};
}, wifi);

for (const engine of [chromium, webkit]) {
  test(`${engine.name()} cast card separates visible functions at 320px on desktop and Android`, {skip: !linux, timeout: 240000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const host = await startHost();
    for (const platform of ['desktop', 'android']) {
      const {page, errors} = await open(t, browser, host, platform, {width: 320, height: 900});
      for (const language of ['zh', 'en', 'ja']) {
        await page.evaluate(language => setLanguage(language), language);
        for (const wifi of platform === 'desktop' ? [true, false] : [null]) {
          const g = await cardRows(page, wifi), label = `${platform} ${language} wifi=${wifi}`;
          assert.deepEqual(g.rows.map(row => row.id).slice(0, platform === 'desktop' && wifi ? 3 : 2),
            [...(platform === 'desktop' && wifi ? ['cast-wifi-settings'] : []), 'cast-download-pacing-settings', 'settings'], `${label}: ${JSON.stringify(g.rows)}`);
          assert.deepEqual([g.rows[0].width, g.rows[0].style], ['0px', 'none'], `${label}: no line above the first visible function`);
          for (const row of g.rows.slice(1)) {
            assert.deepEqual([row.width, row.style, row.color], ['1px', 'solid', g.line], `${label}: ${row.id} has the theme line`);
            assert.ok(Math.abs(row.left - g.content.left) <= 0.5 && Math.abs(row.right - g.content.right) <= 0.5, `${label}: ${row.id} line aligns with the content ${JSON.stringify(g)}`);
          }
          assert.equal(g.outside, 0, `${label}: nothing leaves the card`);
          assert.ok(g.pageOverflow <= 1, `${label}: no horizontal page overflow ${g.pageOverflow}`);
        }
      }
      assert.deepEqual(errors, []);
      await page.close();
    }
  });
}
